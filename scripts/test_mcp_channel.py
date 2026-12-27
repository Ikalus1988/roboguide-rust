#!/usr/bin/env python3
"""`McpChannel` 的离线判据（2026-12-01）。

## 为什么单独一个文件

`McpChannel` 是通道层的**第三个实现**，它有两个"不能靠肉眼保证"的部分：

1. **字段映射**：mcp 的 `get_pose` 给的是 JSON（报表口径），而采集数据行是固定键名的线格式
   （`j_deg` / `xyzwpr_f2` / `xyzwpr_f2_config` …）。映射错了，`selrate` 那边是**硬拒收**，
   不是警告。三条口径必须钉住：

   - cfg 取不到 ⇒ `None` + `_err`（**不许**填 `N U T` 这种占位串）；
   - 关节少一个就少一个（**不许**补 0）；
   - 精度必须随行带出去（报表两位小数 ≠ FK 输入）。

2. **KCL 六步顺序**：`run()` 里那六条命令每一条都对应一个"看起来像控制器坏了"的实测坑
   （见 `calib_channel.ComChannel.run` 的 docstring）。换实现时顺序错了不会报错，
   只会**静默跑旧版本 / 占着运动组**。

⇒ 用**假 transport**（只要 `call(tool, **args) -> str`）把这两件事钉住。
真通道的行为（robot 真的动）不在本文件的判据里；本文件**不连控制器**。

跑法::

    python scripts/test_mcp_channel.py
    python -m pytest scripts/test_mcp_channel.py -q
"""
from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
# 运动租约：本文件不测租约本身（另有 test_channel_lease.py）⇒ 关掉闸门，
# 免得单元测试去动本机真实租约文件（`D:\roboguide-rust-data\controller_lease.json`）。
import os  # noqa: E402
os.environ.setdefault("RGX_LEASE", "off")
import calib_channel as cc  # noqa: E402


POSE_OK = {
    "workcell": "RGX330L_HT01",
    "j_deg": [0.0, -39.83999, 0.0, 0.0, 57.159989, 0.0],
    "j_rpc_raw": [0, -0.695339, 0, 0, 0.99763, 0],
    "j_unit_detected": "rad",
    "j_source": "RPC $CURRENT_ANG（原值单位=rad，已换算成 deg，高精度）",
    "j_precision_deg": 1e-5,
    "xyzwpr": [1643.32, 0.0, 1224.68, -0.0, -32.84, 180.0],
    "cfg": "F U T, 0, 0, 0",
    "cfg_state": "ok",
    "source": "MD/CURPOS.DG",
    "atomic": "unverified",
    "generated": "01-DEC-26 11:04",
    "user_frame": {"frame": 0, "tool": 1, "cfg": "F U T, 0, 0, 0",
                   "cfg_parts": {"turn": "F", "arm": "U", "wrist": "T", "turns": [0, 0, 0]},
                   "xyz": [1643.32, 0.0, 1224.68, -0.0, -32.84, 180.0]},
    "world": {"frame": None, "tool": 1, "cfg": "F U T, 0, 0, 0",
              "cfg_parts": {"turn": "F", "arm": "U", "wrist": "T", "turns": [0, 0, 0]},
              "xyz": [1643.32, 0.0, 1224.68, -0.0, -32.84, 180.0]},
}


class FakeTransport:
    """记录每次调用，按工具名回放固定文本（或抛异常）。"""

    def __init__(self, poses=None, errors=None):
        self.calls: list[tuple[str, dict]] = []
        self.poses = poses or [POSE_OK]
        self.errors = errors or {}
        self._i = 0

    def call(self, tool, **args):
        self.calls.append((tool, args))
        if tool in self.errors:
            raise RuntimeError(self.errors[tool])
        if tool == "get_pose":
            p = self.poses[min(self._i, len(self.poses) - 1)]
            self._i += 1
            return json.dumps(p, ensure_ascii=False)
        return f"{tool} ok"

    def close(self):
        self.calls.append(("__close__", {}))

    # 便捷断言
    def tools(self):
        return [t for t, _ in self.calls]

    def args_of(self, tool):
        return [a for t, a in self.calls if t == tool]


class TestProtocol(unittest.TestCase):
    def test_is_a_channel(self):
        ch = cc.McpChannel(transport=FakeTransport(), workcell="W")
        self.assertIsInstance(ch, cc.Channel)

    def test_connect_is_按名字连且只连一次(self):
        t = FakeTransport()
        ch = cc.McpChannel(transport=t, workcell="RGX330L_HT01")
        ch.connect()
        ch.connect()
        self.assertEqual(t.args_of("connect"), [{"workcell_name": "RGX330L_HT01"}])

    def test_没有工位名就不猜(self):
        ch = cc.McpChannel(transport=FakeTransport(), workcell=None)
        with self.assertRaises(RuntimeError):
            ch.connect()


class TestReadbackMapping(unittest.TestCase):
    def setUp(self):
        self.t = FakeTransport()
        self.ch = cc.McpChannel(transport=self.t, workcell="W")

    def test_fields_map_to_the_wire_format(self):
        row = self.ch.readback()
        self.assertEqual(row["j_deg"], POSE_OK["j_deg"])
        self.assertEqual(row["xyzwpr_f2"], POSE_OK["user_frame"]["xyz"])
        self.assertEqual(row["xyzwpr_f2_config"], "F U T, 0, 0, 0")
        self.assertEqual(row["xyzwpr_f6_config"], "F U T, 0, 0, 0")
        self.assertEqual(row["frame_ctx"], {"group.UFrameNum": 0, "group.UToolNum": 1})

    def test_precision_travels_with_the_row(self):
        row = self.ch.readback()
        self.assertEqual(row["_precision"]["j_deg"], 1e-5)
        self.assertEqual(row["_precision"]["xyzwpr"], 0.01)
        self.assertIn("FK", row["_precision"]["note"])
        self.assertEqual(row["_atomic"], "unverified")

    def test_missing_cfg_is_none_with_reason_not_a_placeholder(self):
        pose = json.loads(json.dumps(POSE_OK))
        pose["cfg"] = None
        pose["cfg_state"] = "unavailable"
        pose["user_frame"]["cfg"] = None
        pose["world"]["cfg"] = None
        self.t.poses = [pose]
        row = self.ch.readback()
        self.assertIsNone(row["xyzwpr_f2_config"])
        self.assertIn("selrate", row["xyzwpr_f2_err"])
        self.assertNotIn("N U T", str(row))          # 占位串比空着更坑

    def test_short_joint_list_is_not_zero_filled(self):
        pose = json.loads(json.dumps(POSE_OK))
        pose["j_deg"] = [0.0, -39.83, 0.0, 0.0]
        self.t.poses = [pose]
        row = self.ch.readback()
        self.assertEqual(len(row["j_deg"]), 4)
        self.assertIn("不补 0", row["j_deg_err"])

    def test_missing_frame_numbers_are_not_invented(self):
        pose = json.loads(json.dumps(POSE_OK))
        pose["user_frame"]["frame"] = None
        self.t.poses = [pose]
        row = self.ch.readback()
        self.assertEqual(row["frame_ctx"], {"group.UToolNum": 1})


class TestRunSequence(unittest.TestCase):
    """六步 KCL 顺序 + 注册名转换，不连控制器。"""

    def setUp(self):
        self.t = FakeTransport()
        self.ch = cc.McpChannel(transport=self.t, workcell="W")
        # `run()` 里 sleep(3.0) 是实机结论（COPY 后等一拍），测试里不必真等
        self._sleep, cc.time.sleep = cc.time.sleep, lambda *_a, **_k: None

    def tearDown(self):
        cc.time.sleep = self._sleep

    def test_six_step_sequence_and_registered_name(self):
        log = self.ch.run("sem_arm_down_0000", prev_prog="sem_arm_up_0001",
                          run_name="sem_arm_down_0000")
        cmds = [a["command"] for a in self.t.args_of("run_kcl")]
        self.assertEqual(cmds[:9], [
            "ABORT sem_arm_down_0000",
            "ABORT sem_arm_up_0001",
            "ABORT SEMARMUP0001",             # prev 的**注册名**形态（挂尸杀不掉=整批连坐）
            "ABORT SEMARMDOWN00",             # 去下划线后截 12 字符
            "DELETE FILE MD:sem_arm_down_0000.pc",
            "COPY UD1:sem_arm_down_0000.pc MD: OVERWRITE",
            "RESET",
            "SET VAR $RMT_MASTER=1",
            "RUN SEMARMDOWN00",
        ])
        self.assertEqual(len(cmds), 9)
        self.assertTrue(any("RUN SEMARMDOWN00 fired" in x for x in log))

    def test_prev_same_as_prog_is_not_aborted_twice(self):
        self.ch.run("p_1", prev_prog="p_1")
        cmds = [a["command"] for a in self.t.args_of("run_kcl")]
        self.assertEqual(cmds.count("ABORT p_1"), 1)

    def test_kcl_failure_is_a_note_not_a_crash(self):
        self.t.errors = {"run_kcl": "Task is not found"}
        log = self.ch.run("p_1")
        self.assertTrue(all("note" in x for x in log if x.startswith("KCL")), log)

    def test_审查错误要指向_unlock_http_kcl(self):
        self.t.errors = {"run_kcl": "执行类被审查（15 条）"}
        log = self.ch.run("p_1")
        joined = "\n".join(log)
        self.assertIn("unprotect_http_kcl", joined)
        self.assertIn("[HTTPKCL] CMDS", joined)

    def test_run_failure_is_reported_not_swallowed(self):
        self.t.errors = {"run_kcl": "boom"}
        log = self.ch.run("p_1")
        self.assertTrue(any(x.startswith("RUN p_1 FAIL") for x in log), log)


class TestAbortAndReset(unittest.TestCase):
    def test_abort_counts_only_what_worked_and_dedups(self):
        t = FakeTransport()
        ch = cc.McpChannel(transport=t, workcell="W")
        # 用一张"哪些名字会失败"的表：call 侧按参数判断
        def call(tool, **args):
            t.calls.append((tool, args))
            if args.get("command") == "ABORT BAD":
                raise RuntimeError("Task is not found")
            return "ok"
        t.call = call
        n = ch.abort(["GOOD", "BAD", "GOOD"])
        self.assertEqual(n, 1)
        self.assertEqual([a["command"] for a in t.args_of("run_kcl")], ["ABORT GOOD", "ABORT BAD"])

    def test_abort_empty_list_is_zero(self):
        ch = cc.McpChannel(transport=FakeTransport(), workcell="W")
        self.assertEqual(ch.abort([]), 0)

    def test_unlock_http_kcl_is_explicit(self):
        t = FakeTransport()
        ch = cc.McpChannel(transport=t, workcell="W")
        ch.unlock_http_kcl()
        self.assertIn("unprotect_http_kcl", t.tools())
        self.assertTrue(ch.kcl_unlocked)


if __name__ == "__main__":
    unittest.main(verbosity=2)
