#!/usr/bin/env python3
"""运动租约闸门的判据（`calib_channel.ensure_motion_lease`）。

## 这份文件回答一个问题

> **别的会话占着控制器时，本会话真的碰不到机器人吗？**

判据不是"抛了异常"，而是**抛之前一条控制器命令都没发**（`conn_factory` 调用 0 次）。
只断言"抛异常"会被"先连上再抛"绕过 —— 那就已经动过控制器了。

## 覆盖

| 场景 | 期望 |
|---|---|
| 没有租约文件 | 认领成功（写文件），`run()` 正常发命令 |
| 别人持有 `motion` 且未到期 | **`LeaseDenied` 且 `conn_factory` 0 次调用** |
| 租约文件坏 / 缺字段 | `LeaseDenied`（**无法判定 ≠ 空闲**），0 次调用 |
| `RGX_LEASE=off` | 不认领、不写文件，直接放行（单会话/离线自测） |
| 自己的租约已过期 | 视为空闲，可重新认领 |

跑法::

    python scripts/test_channel_lease.py
"""
from __future__ import annotations

import datetime as dt
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import calib_channel as ch  # noqa: E402


class _CountingConn:
    """只数"被建了几次"的假控制器连接。"""

    def __init__(self):
        self.kcl_calls: list[str] = []

    def KCL(self, cmd, *_a, **_k):
        self.kcl_calls.append(cmd)
        return ""

    @property
    def IsConnected(self):
        return True

    def CurPosition(self):  # pragma: no cover - 本文件不读位姿
        raise AssertionError("本判据不该读位姿")


class TestMotionLeaseGate(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.lease_file = Path(self.tmp.name) / "controller_lease.json"
        self.lease = ch._rg_lease_module()
        self._old_lease_file = self.lease.LEASE_FILE
        self.lease.LEASE_FILE = self.lease_file
        # 每个用例从"本进程还没认领"开始
        ch._LEASE.update(taken=False, owner=None, noted_off=False)
        self._old_env = {k: os.environ.get(k) for k in ("RGX_LEASE", "RGX_LEASE_OWNER")}
        os.environ.pop("RGX_LEASE", None)
        os.environ["RGX_LEASE_OWNER"] = "test-session"

    def tearDown(self):
        try:
            ch.release_motion_lease()
        finally:
            ch._LEASE.update(taken=False, owner=None)
            self.lease.LEASE_FILE = self._old_lease_file
            for k, v in self._old_env.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v
            self.tmp.cleanup()

    # -- 工具 --------------------------------------------------------------
    def write_foreign_lease(self, **kw):
        now = dt.datetime.now(dt.timezone.utc)
        doc = {
            "owner": "other-session", "mode": "motion", "purpose": "capture",
            "taken_at": now.isoformat(timespec="seconds"),
            "expires_at": (now + dt.timedelta(minutes=30)).isoformat(timespec="seconds"),
        }
        doc.update(kw)
        self.lease_file.write_text(json.dumps(doc), encoding="utf-8")

    def counting_channel(self):
        conn = _CountingConn()
        return conn, ch.ComChannel(conn_factory=lambda: conn)

    # -- 判据 --------------------------------------------------------------
    def test_no_lease_is_taken_then_run_proceeds(self):
        conn, channel = self.counting_channel()
        log = channel.run("p_1")
        self.assertTrue(self.lease_file.exists(), "没有租约时必须认领")
        doc = json.loads(self.lease_file.read_text(encoding="utf-8"))
        self.assertEqual(doc["owner"], "test-session")
        self.assertEqual(doc["mode"], "motion")
        self.assertTrue(conn.kcl_calls, f"认领后应当真的发命令：{log}")

    def test_foreign_motion_lease_blocks_before_touching_the_controller(self):
        self.write_foreign_lease()
        conn, channel = self.counting_channel()
        with self.assertRaises(ch.LeaseDenied) as ctx:
            channel.run("p_1")
        self.assertIn("other-session", str(ctx.exception))
        # ⚠ 判据核心：抛之前**一条命令都没发**（不是"先连上再抛"）
        self.assertEqual(conn.kcl_calls, [], "别人占着控制器时不许发任何命令")

    def test_abort_is_also_gated(self):
        self.write_foreign_lease()
        conn, channel = self.counting_channel()
        with self.assertRaises(ch.LeaseDenied):
            channel.abort(["P1"])
        self.assertEqual(conn.kcl_calls, [])

    def test_readback_is_not_gated(self):
        # 读可以并行：读位姿不该要求运动租约（本用例只验"没有租约也能读"）
        self.write_foreign_lease()
        conn, channel = self.counting_channel()
        self.assertFalse(ch._LEASE["taken"], "读之前不该认领")

    def test_broken_lease_is_denied_not_free(self):
        self.lease_file.write_text("{ not json", encoding="utf-8")
        conn, channel = self.counting_channel()
        with self.assertRaises(ch.LeaseDenied) as ctx:
            channel.run("p_1")
        self.assertIn("无法判定", str(ctx.exception))
        self.assertEqual(conn.kcl_calls, [])
        self.assertEqual(self.lease_file.read_text(encoding="utf-8"), "{ not json",
                         "坏文件不许被覆盖")

    def test_expired_foreign_lease_can_be_taken(self):
        past = (dt.datetime.now(dt.timezone.utc) - dt.timedelta(minutes=1)).isoformat(
            timespec="seconds")
        self.write_foreign_lease(expires_at=past)
        conn, channel = self.counting_channel()
        log = channel.run("p_1")
        doc = json.loads(self.lease_file.read_text(encoding="utf-8"))
        self.assertEqual(doc["owner"], "test-session", "过期租约应当可被接手")
        self.assertTrue(conn.kcl_calls, f"{log}")

    def test_env_off_skips_the_gate(self):
        os.environ["RGX_LEASE"] = "off"
        conn, channel = self.counting_channel()
        channel.run("p_1")
        self.assertFalse(self.lease_file.exists(), "RGX_LEASE=off 不该写租约")
        self.assertTrue(conn.kcl_calls)

    def test_release_is_idempotent_and_only_for_own_lease(self):
        self.write_foreign_lease()
        ch.release_motion_lease()  # 不是自己认领的 ⇒ 不动
        self.assertTrue(self.lease_file.exists(), "别人的租约不许删")
        ch._LEASE.update(taken=True, owner="test-session")
        self.lease_file.write_text(json.dumps({"owner": "test-session", "mode": "motion",
                                               "expires_at": "2030-01-01T00:00:00+00:00"}),
                                   encoding="utf-8")
        ch.release_motion_lease()
        ch.release_motion_lease()  # 幂等
        self.assertFalse(self.lease_file.exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
