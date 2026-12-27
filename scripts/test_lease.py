#!/usr/bin/env python3
"""`scripts/rg_lease.py` 的离线判据（多会话并发协调）。

只测**判定逻辑**（三态 + 到期 + 坏文件 + 认领/释放的所有权），不碰控制器：
`running_workcell()` / `live_controllers()` 依赖本机进程，属于 `status` 的输出面，
不在这里断言（它们读不到时只打印，不参与退出码）。

跑法::

    python scripts/test_lease.py
    python -m pytest scripts/test_lease.py -q
"""
from __future__ import annotations

import datetime as dt
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rg_lease as L  # noqa: E402

NOW = dt.datetime(2026, 12, 1, 12, 0, tzinfo=dt.timezone.utc)


def lease(**kw) -> dict:
    base = {"owner": "hp", "mode": "motion", "purpose": "capture",
            "taken_at": "2026-12-01T11:00:00+00:00",
            "expires_at": "2026-12-01T13:00:00+00:00"}
    base.update(kw)
    return base


class TestLeaseStateMachine(unittest.TestCase):
    def test_no_file_is_free(self):
        self.assertEqual(L.lease_state(None, NOW)[0], "free")

    def test_read_mode_does_not_exclude(self):
        self.assertEqual(L.lease_state(lease(mode="read"), NOW)[0], "free")

    def test_motion_mode_within_window_is_held(self):
        state, why = L.lease_state(lease(), NOW)
        self.assertEqual(state, "held")
        self.assertIn("hp", why)

    def test_expired_is_not_held_but_says_so(self):
        state, why = L.lease_state(lease(expires_at="2026-12-01T11:59:00+00:00"), NOW)
        self.assertEqual(state, "expired")
        self.assertIn("已过期", why)

    def test_broken_lease_is_bad_not_free(self):
        # 三态纪律：文件坏/缺字段 ⇒ **无法判定**，绝不落进"空闲"
        for doc in ({"owner": "hp"}, {"owner": "hp", "mode": "motion"},
                    lease(expires_at="not-a-date"), ["not", "an", "object"]):
            self.assertEqual(L.lease_state(doc, NOW)[0], "bad", f"{doc}")

    def test_naive_datetime_is_treated_as_utc(self):
        state, _ = L.lease_state(lease(expires_at="2026-12-01T13:00:00"), NOW)
        self.assertEqual(state, "held", "不带时区应当按 UTC 解释，而不是当本地时间")


class TestTakeRelease(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.lease = Path(self.tmp.name) / "controller_lease.json"
        self._old = L.LEASE_FILE
        L.LEASE_FILE = self.lease

    def tearDown(self):
        L.LEASE_FILE = self._old
        self.tmp.cleanup()

    def run_cli(self, *args) -> int:
        return L.main(list(args))

    def test_take_then_status_blocks_then_release_frees(self):
        self.assertEqual(self.run_cli("take", "--owner", "cindy", "--minutes", "5"), 0)
        doc = json.loads(self.lease.read_text(encoding="utf-8"))
        self.assertEqual(doc["owner"], "cindy")
        self.assertEqual(doc["mode"], "motion")
        # 现在应当被占：status 退出码 1（"held"），且 take 被拒绝
        self.assertEqual(self.run_cli("status"), 1)
        self.assertEqual(self.run_cli("take", "--owner", "hp"), 1)
        # 释放后回到空闲
        self.assertEqual(self.run_cli("release", "--owner", "cindy"), 0)
        self.assertFalse(self.lease.exists())
        self.assertEqual(self.run_cli("status"), 0)

    def test_release_by_wrong_owner_is_refused(self):
        self.run_cli("take", "--owner", "cindy", "--minutes", "5")
        self.assertEqual(self.run_cli("release", "--owner", "hp"), 1)
        self.assertTrue(self.lease.exists(), "别人的租约不许被删")

    def test_read_mode_lease_allows_others_to_take(self):
        self.run_cli("take", "--owner", "cindy", "--mode", "read", "--minutes", "5")
        self.assertEqual(self.run_cli("status"), 0, "read 模式不该挡别人")
        self.assertEqual(self.run_cli("take", "--owner", "hp", "--minutes", "5"), 0)

    def test_broken_file_refuses_to_be_overwritten(self):
        self.lease.write_text("{ not json", encoding="utf-8")
        self.assertEqual(self.run_cli("take", "--owner", "cindy"), 2)
        self.assertEqual(self.lease.read_text(encoding="utf-8"), "{ not json",
                         "坏文件不许被悄悄覆盖")


class TestMachineFactsSmoke(unittest.TestCase):
    def test_status_runs_without_crashing(self):
        # 只验"跑得动、不抛栈"（进程/工位读不到时也只打印）
        r = subprocess.run([sys.executable, "scripts/rg_lease.py", "status"],
                           capture_output=True, cwd=str(Path(__file__).resolve().parent.parent),
                           env={**os.environ, "PYTHONIOENCODING": "utf-8"})
        self.assertIn(r.returncode, (0, 1, 2))
        out = (r.stdout + r.stderr).decode("utf-8", "replace")
        self.assertIn("租约状态", out)


if __name__ == "__main__":
    unittest.main(verbosity=2)
