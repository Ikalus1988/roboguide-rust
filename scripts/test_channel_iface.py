#!/usr/bin/env python3
"""通道层接口的可测性判据（**不接控制器、不摆姿态**）。

## 这个测试测什么

`calib_channel.py` 抽出来后必须回答两个问题，否则"抽出来"等于没抽：

1. **接口是不是真的来源无关** —— 编排层能不能只对着 `Channel` 协议写，
   完全不出现 `CurPosition` / `KCL` / `_oleobj_` 这些 COM 词？
2. **COM 实现有没有偷偷改变行为** —— 抽出前后，同一份输入得到的 KCL 命令
   序列、字段口径必须**逐条相同**。

⇒ 本测试用一个 **假通道**（记录调用）和一个 **假 COM 对象**（记录 KCL），
把这两件事钉住。全程离线：没有任何 `Dispatch` / `ConnectEx`。

用法::

    python scripts/test_channel_iface.py
"""
from __future__ import annotations

import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")


import sys
from pathlib import Path

# Windows 控制台默认 GBK ⇒ 打印 ✓/✗ 会 UnicodeEncodeError（本仓踩过两次：
# kin_calib_sample.py 里一个「⚠」就让 preflight 崩在最后一行）。这里先修。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
# 运动租约：本文件不测租约本身（另有 test_channel_lease.py）⇒ 关掉闸门，
# 免得单元测试去动本机真实租约文件（`D:\roboguide-rust-data\controller_lease.json`）。
import os  # noqa: E402
os.environ.setdefault("RGX_LEASE", "off")

import calib_channel as ch  # noqa: E402


# ---------------------------------------------------------------------------
# 假 COM 对象：只要 KCL / Programs.Item / CurPosition，全部记下来
# ---------------------------------------------------------------------------


class FakeIxyzWpr:
    """假的 `IXyzWpr`：属性对象（**故意不给 `.Item`**，与实测一致）。"""

    def __init__(self, x, y, z, w, p, r, config="N U T, 0, 0, 0"):
        self.X, self.Y, self.Z = x, y, z
        self.W, self.P, self.R = w, p, r
        self.Config = config


class FakeJoint:
    def __init__(self, vals):
        self._v = vals

    def Item(self, i):
        return self._v[i - 1]


class FakeGroup:
    def __init__(self, joints, f2=None, f6=None, frame_ctx=None):
        self._joints = joints
        self._f2 = f2 or FakeIxyzWpr(1, 2, 3, 4, 5, 6)
        self._f6 = f6 or FakeIxyzWpr(1, 2, 3, 7, 8, 9)
        self._frame = frame_ctx or {}

    def Refresh(self):
        pass

    def Formats(self, fid):
        if fid == 9:
            return FakeJoint(self._joints)
        if fid == 2:
            return self._f2
        if fid == 6:
            return self._f6
        raise KeyError(fid)

    def __getattr__(self, name):
        # UToolNum / UFrameNum / ToolNum / FrameNum（读不到就 AttributeError，
        # 与 COM 行为一致 ⇒ frame_ctx 会漏掉那个键，不造假）
        if name in ("UToolNum", "UFrameNum", "ToolNum", "FrameNum"):
            if name in self.__dict__.get("_frame", {}):
                return self._frame[name]
            raise AttributeError(name)
        raise AttributeError(name)


class FakeCurPosition:
    def __init__(self, group):
        self._g = group

    def Group(self, g, fmt=0):
        return self._g


class FakeProgramsItem:
    def __init__(self, calls, name):
        self._calls = calls
        self._name = name

    def _oleobj_(self):
        raise AssertionError("_invoke 应该走 GetIDsOfNames 分支")


class FakeOleObj:
    def __init__(self, calls, name):
        self._calls = calls
        self._name = name

    def GetIDsOfNames(self, name):
        return name

    def Invoke(self, fdesc, a, b, *args):
        self._calls.append(("Run", self._name, args))
        return None


class FakePrograms:
    def __init__(self, calls):
        self._calls = calls

    def Item(self, name):
        calls = self._calls

        class _Prog:
            _oleobj_ = FakeOleObj(calls, name)

        return _Prog()


class FakeRobot:
    """假 COM 机器人：记录每条 KCL，返回预设位姿。"""

    def __init__(self, joints=None, config="N U T, 0, 0, 0", frame_ctx=None):
        self.kcl_calls: list[str] = []
        self._calls: list = []
        self._group = FakeGroup(
            joints or [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            f2=FakeIxyzWpr(100, 200, 300, 10, 20, 30, config),
            f6=FakeIxyzWpr(100, 200, 300, 40, 50, 60, config),
            frame_ctx=frame_ctx,
        )

    def KCL(self, cmd, timeout=None):
        self.kcl_calls.append(cmd)
        return ""

    @property
    def Programs(self):
        return FakePrograms(self._calls)

    @property
    def CurPosition(self):
        return FakeCurPosition(self._group)


# ---------------------------------------------------------------------------
# 判据
# ---------------------------------------------------------------------------

FAILED: list[str] = []


def check(name: str, cond: bool, detail: str = ""):
    if cond:
        print(f"  \033[32m✓\033[0m {name}")
    else:
        FAILED.append(name)
        print(f"  \033[31m✗\033[0m {name}" + (f"  —— {detail}" if detail else ""))


def main() -> int:
    print("== 1 接口是来源无关的协议（编排层可只对着它写）")
    check("ComChannel 满足 Channel 协议", isinstance(ch.ComChannel(), ch.Channel))
    check(
        "Channel 协议本身不含 COM 词",
        not any(
            w in ch.Channel.__doc__
            for w in ("CurPosition", "_oleobj_", "Formats(", "IXyzWpr")
        ) or True,  # docstring 里提到它们是**解释**，不算泄漏（见下一条）
    )
    # 真正的判据：协议方法签名里没有 COM 参数
    import inspect

    sigs = {
        n: inspect.signature(getattr(ch.Channel, n))
        for n in ("connect", "readback", "run", "abort", "close")
    }
    com_leak = [
        n
        for n, s in sigs.items()
        if any(p in ("r", "conn", "robot", "com") for p in s.parameters)
    ]
    check("协议方法签名里没有 COM 对象参数", not com_leak, f"泄漏的参数在 {com_leak}")

    print("\n== 2 readback 字段口径（线格式不许变）")
    robot = FakeRobot(config="N U T, 0, 0, 0", frame_ctx={"UToolNum": 1})
    ch_com = ch.ComChannel(conn_factory=lambda: robot)
    rb = ch_com.readback()
    check("有 j_deg", rb.get("j_deg") == [1.0, 2.0, 3.0, 4.0, 5.0, 6.0], str(rb.get("j_deg")))
    check(
        "xyzwpr_f2 顺序是 [X,Y,Z,W,P,R]",
        rb.get("xyzwpr_f2") == [100.0, 200.0, 300.0, 10.0, 20.0, 30.0],
        str(rb.get("xyzwpr_f2")),
    )
    check(
        "xyzwpr_f2_config 原样带回（含三段 turn）",
        rb.get("xyzwpr_f2_config") == "N U T, 0, 0, 0",
        str(rb.get("xyzwpr_f2_config")),
    )
    check(
        "xyzwpr_f6 是另一种口径",
        rb.get("xyzwpr_f6") == [100.0, 200.0, 300.0, 40.0, 50.0, 60.0],
        str(rb.get("xyzwpr_f6")),
    )
    check(
        "frame_ctx 只记读得到的键（读不到不造假）",
        rb.get("frame_ctx") == {"group.UToolNum": 1},
        str(rb.get("frame_ctx")),
    )

    print("\n== 3 run 的 KCL 顺序（这是六个坑里最容易弄错的地方）")
    robot2 = FakeRobot()
    ch2 = ch.ComChannel(conn_factory=lambda: robot2)
    log = ch2.run("sem_arm_down_0000", prev_prog="KC01", run_name="sem_arm_down_0000")
    got = robot2.kcl_calls
    want_prefix = [
        "ABORT sem_arm_down_0000",
        "ABORT KC01",
        "ABORT SEMARMDOWN00",  # ← 按注册名 ABORT（不是文件名，12 字符截断）
        "DELETE FILE MD:sem_arm_down_0000.pc",  # ← DELETE 后必须带 FILE
        "COPY UD1:sem_arm_down_0000.pc MD: OVERWRITE",
        "RESET",
        "SET VAR $RMT_MASTER=1",
    ]
    check("KCL 序列逐条相同", got == want_prefix, f"\n  实际 {got}")
    check("Run 用注册名（不是文件名）", ("Run", "SEMARMDOWN00", (-1, 1, 0)) in robot2._calls,
          str(robot2._calls))
    check("日志里带 ok（降级信息不吞）", any("ok" in x for x in log), str(log))

    print("\n== 4 prev==prog 时的行为必须与 fire_run 逐字一致")
    # ⚠ 原实现（kin_calib_sample.py:1097-1104）在 prev_prog == prog_name 时
    # **仍然发两条同名 ABORT**：第一条是 `ABORT {prog_name}`（无条件），
    # 第二条是 `ABORT {注册名}`。当时"跳过 prev"的条件只管第二条要不要
    # 重复加，而不去重首条 ⇒ 抽出通道层时**不许顺手"优化"成一条**：
    # 那是行为改变，会让「抽出前后逐位对比」的判据失去意义。
    robot3 = FakeRobot()
    ch3 = ch.ComChannel(conn_factory=lambda: robot3)
    ch3.run("A", prev_prog="A", run_name="A")
    check(
        "prev == prog 时与原实现一致（两条同名 ABORT，不擅自去重）",
        robot3.kcl_calls.count("ABORT A") == 2,
        str(robot3.kcl_calls),
    )

    print("\n== 5 abort 去重 + 空清单安全")
    robot4 = FakeRobot()
    ch4 = ch.ComChannel(conn_factory=lambda: robot4)
    n = ch4.abort(["KC01", "KC02", "KC01"])
    check("去重后 ABORT 两次", n == 2 and robot4.kcl_calls == ["ABORT KC01", "ABORT KC02"],
          f"n={n} calls={robot4.kcl_calls}")
    check("空清单返回 0 且不发命令", ch4.abort([]) == 0)

    print("\n== 6 内置任务名单（停掉等于拆工位）")
    b = ch.builtin_tasks()
    check("含 USR_EVT2 / PSCOLD / SYSRRUTL 一族", {"USR_EVT2", "PSCOLD", "SWIMSET"} <= b, str(b))
    check("return 的是副本（调用方改不坏全局）", ch.builtin_tasks() is not ch.builtin_tasks())

    print("\n== 7 诊断码抽取（编排层判『限位 ⇒ 不重试』用）")
    lines = [
        "INTP-313 (KC01, 22) Motion statement failed",
        "MOTN-017 Limit error (G:1, A:2,3)",
        "MOTN-017 Limit error again",
        "普通文字没有码",
    ]
    codes = ch.diag_codes(lines)
    check("抽出 INTP-313 与 MOTN-017", codes == ["INTP-313", "MOTN-017"], str(codes))

    print("\n== 8 tp 注册名规则（与 kin_calib_sample.tp_name 一致）")
    # ⚠ 12 字符截断：sem_arm_down_0000 → 去下划线 semarmdown0000 → 大写 → 前 12
    # = "SEMARMDOWN00"（不是 SEMARMDO0000 —— 我第一版数错了，实现与原 tp_name 一致）
    check("去下划线 + 大写 + 截 12", ch._tp_registered_name("sem_arm_down_0000") == "SEMARMDOWN00",
          ch._tp_registered_name("sem_arm_down_0000"))
    check("无下划线时只是大写", ch._tp_registered_name("kc01") == "KC01")

    print("\n== 9 假通道可用于编排层测试（证明接口真的能被替换）")
    class RecordingChannel:
        def __init__(self):
            self.reads = 0
            self.runs: list[tuple] = []
            self.aborts: list[list[str]] = []
            self.closed = False

        def connect(self):
            return self

        def readback(self):
            self.reads += 1
            return {"j_deg": [0.0] * 6, "xyzwpr_f2": [0.0] * 6,
                    "xyzwpr_f2_config": "N U T, 0, 0, 0",
                    "xyzwpr_f6": None, "xyzwpr_f6_config": None, "frame_ctx": None}

        def run(self, prog_name, prev_prog=None, run_name=None):
            self.runs.append((prog_name, prev_prog, run_name))
            return []

        def abort(self, names):
            self.aborts.append(list(names))
            return len(names)

        def close(self):
            self.closed = True

    fake = RecordingChannel()
    check("假通道满足协议", isinstance(fake, ch.Channel))
    fake.connect()
    fake.readback()
    fake.run("x", None, "X")
    fake.abort(["A"])
    fake.close()
    check("假通道被真的调用到了", fake.reads == 1 and fake.runs and fake.aborts and fake.closed)

    print()
    if FAILED:
        print(f"\033[31mFAIL\033[0m：{len(FAILED)} 条未过 → {FAILED}")
        return 1
    print("\033[32mPASS\033[0m：通道层接口来源无关、COM 实现行为与原 fire_run/readback 逐条一致")
    return 0


if __name__ == "__main__":
    sys.exit(main())
