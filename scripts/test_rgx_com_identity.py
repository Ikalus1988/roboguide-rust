#!/usr/bin/env python3
"""`rgx_com` 的**离线**回归：KCL 调用形状 + 身份核对（不接控制器、不需要 pywin32）。

## 为什么钉这两条（2026-12-02 实测）

`rgx_com` 是 ADR-005 裁定的「唯一 COM 入口」。它曾经有两个连着的毛病：

1. **`kcl()` 调 `r.Execute(cmd)`** —— 本机 FRRobot（V9.40 R-30iB Plus 系）**没有 `Execute` 成员**
   ⇒ 真实调用抛 `AttributeError`。采集主链各自直接写 `r.KCL(cmd, timeout)`、
   **没有一条走 `rgx_com.kcl()`** ⇒ 「单入口」在 KCL 上早破了，而唯一走它的是
   `require_identity()`（防「连错工位」的唯一闸门）⇒ **机型核对一直是坏的**。
2. 修好调用后暴露第二层：`require_identity()` 的 KCL 串
   `PRINT TASK 1;SHOW VAR $FEATURE` 被本 VRC 拒（`Undefined parse syntax error`），
   `SHOW VAR $FEATURE` 单独返回空 ⇒ **机型核对没有可用的 KCL 形式**。
   ⇒ 改成 **FK 对拍**：同一工位上「控制器自报 XYZ」必须与「FK(该机型 def) 用同一组关节算出的 XYZ」吻合。

## 判据（全部离线；用假 robot + 假 FK，不碰控制器）

1. `kcl()` 必须调 `.KCL(cmd, timeout)`，**不能**调 `.Execute`（旧写法），且命令/返回原文原样过手；
2. 控制器报错必须冒泡（不吞成"成功"）；
3. `require_identity_kcl()` 走 `kcl()`，错误带期望值与实得值；
4. `require_identity()`（FK 对拍）：吻合时返回人读结论；不吻合时抛错，错误里**同时**有
   期望机型、def 文件名、实测差、当前关节角（排障不用再问一遍）；
5. `fk_tcp()` 必须走 `rgx kin fk <def> --j ... --json`（**不**在 Python 里再写一份 FK ——
   那会变成"两份几何"，两边永远可以同时"对"）。

跑法：`python3 scripts/test_rgx_com_identity.py`（退出码 0 = 全过）
"""
import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")


import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass

import rgx_com  # noqa: E402


class FakeRobot:
    """只实现 `KCL(cmd, timeout)` 的假控制器（形状与实测一致）。"""

    def __init__(self, out="", raise_on=None):
        self.calls = []
        self.out = out
        self.raise_on = raise_on

    def KCL(self, cmd, timeout):  # noqa: N802 - COM 成员名大小写照抄
        self.calls.append((cmd, timeout))
        if self.raise_on is not None:
            raise self.raise_on
        return self.out

    def __getattr__(self, name):
        # 旧实现用的方法名。故意**不**实现 —— 谁回退到 `Execute` 就会 AttributeError，
        # 测试当场炸，而不是等到某天要核对机型时才发现。
        if name == "Execute":
            raise AttributeError("FRRobot.FRCRobot.Execute")
        raise AttributeError(name)


def _fk(expect_model=None, **kwargs):
    """固定 FK：330L 零位族的一条`已知答案`，供身份对拍用。"""
    def _f(def_path, joints, rgx_bin=None):
        return [2071.7399, 0.0, 2205.7051]

    return _f


class FakeGroup:
    """`robot.CurPosition.Group(1, 0)` 的最小形状：Formats(2)/Formats(9) + Refresh。"""

    def __init__(self, joints, xyz):
        self._joints = joints
        self._xyz = xyz

    def Refresh(self):  # noqa: N802
        return None

    def Formats(self, n):  # noqa: N802
        if n == 9:
            outer = self

            class _J:
                def Item(self, i):  # noqa: N802
                    return outer._joints[i - 1]

            return _J()
        x, y, z = self._xyz

        class _XY:
            X, Y, Z = x, y, z
            W, P, R = 180.0, -60.0, 0.0

        return _XY()


class FakePoseRobot:
    """带位姿读数的假控制器（只读：`CurPosition.Group(1,0)`）。"""

    def __init__(self, joints, xyz):
        self._g = FakeGroup(joints, xyz)

        class _CP:
            def __init__(self, g):
                self._g = g

            def Group(self, i, j):  # noqa: N802
                return self._g

        self.CurPosition = _CP(self._g)


def test_kcl_calls_KCL_with_timeout_and_does_not_use_Execute() -> None:
    r = FakeRobot(out="SHOW OK")
    got = rgx_com.kcl("SHOW VAR $X", r)
    assert got == "SHOW OK", f"返回原文必须原样带回，实得 {got!r}"
    assert len(r.calls) == 1, f"只该调一次 KCL，实得 {len(r.calls)} 次"
    cmd, timeout = r.calls[0]
    assert cmd == "SHOW VAR $X", f"命令要原样传（不解析不改写），实得 {cmd!r}"
    assert timeout == rgx_com.KCL_TIMEOUT_S, (
        f"第二参 timeout 必须传（本机实测必填），实得 {timeout!r}"
    )


def test_kcl_does_not_swallow_controller_errors() -> None:
    boom = RuntimeError("Undefined parse syntax error.")
    r = FakeRobot(raise_on=boom)
    try:
        rgx_com.kcl("BAD KCL", r)
    except RuntimeError as e:
        assert "parse syntax" in str(e), f"异常要原样冒泡（不吞错），实得 {e}"
    else:
        raise AssertionError("控制器报错必须冒泡，不许吞掉当成成功")


def test_legacy_kcl_identity_goes_through_kcl_and_reports_both_sides() -> None:
    ok = FakeRobot(out="M-900iB/330L")
    got = rgx_com.require_identity_kcl("M-900iB/330L", ok)
    assert "330L" in got, f"要把控制器自报原文交回，实得 {got!r}"
    assert len(ok.calls) == 1, "遗留路径也必须走 kcl()"

    bad = FakeRobot(out="M-900iB/200iD")
    try:
        rgx_com.require_identity_kcl("M-900iB/330L", bad)
    except RuntimeError as e:
        msg = str(e)
        assert "M-900iB/330L" in msg and "200iD" in msg, (
            f"机型不符的错误必须带期望值与实得值，实得：{msg}"
        )
    else:
        raise AssertionError("机型不符必须抛错（连错工位是 11-28 踩过的真事故）")


def test_require_identity_passes_when_fk_matches_the_controller(monkeypatch=None) -> None:
    real = rgx_com.fk_tcp
    rgx_com.fk_tcp = _fk()
    try:
        # 与 330L def 的 FK 一致（差 < 0.001mm）
        r = FakePoseRobot([0.0, 0.0, 30.000001, 0.0, 0.0, 0.0], [2071.74, 0.0, 2205.705])
        msg = rgx_com.require_identity("M-900iB_330L-3d.def", "M-900iB/330L", r)
        assert "通过" in msg and "330L" in msg, f"吻合时必须给可核对的结论，实得 {msg}"
        assert "mm" in msg, f"结论里要带实测差（不然「通过」没法复核），实得 {msg}"
    finally:
        rgx_com.fk_tcp = real


def test_require_identity_rejects_a_different_robot_and_says_why() -> None:
    real = rgx_com.fk_tcp
    rgx_com.fk_tcp = _fk()
    try:
        # 另一台工位（B2_BOL010R3）的读数位置差几百 mm
        r = FakePoseRobot([0.0, 0.0, 30.0, 0.0, 0.0, 0.0], [465.0, 0.0, 365.0])
        try:
            rgx_com.require_identity("M-900iB_330L-3d.def", "M-900iB/330L", r)
        except RuntimeError as e:
            msg = str(e)
            for needle in ("M-900iB/330L", "M-900iB_330L-3d.def", "关节", "UTOOL"):
                assert needle in msg, f"错误里缺「{needle}」，排障还得再问一遍：{msg}"
        else:
            raise AssertionError("位置差几百 mm 必须判身份不符")
    finally:
        rgx_com.fk_tcp = real


def test_fk_tcp_shells_out_to_the_offline_kernel() -> None:
    import subprocess

    seen = {}
    real_run = subprocess.run

    def fake_run(cmd, **kw):
        seen["cmd"] = cmd
        seen["kw"] = kw

        class R:
            returncode = 0
            stdout = '{"tcp": {"x": 1.5, "y": 2.5, "z": 3.5}}'
            stderr = ""

        return R()

    subprocess.run = fake_run
    try:
        out = rgx_com.fk_tcp("X.def", [0.0, 0.0, 30.0, 0.0, 0.0, 0.0], rgx_bin="rgx")
    finally:
        subprocess.run = real_run

    cmd = seen["cmd"]
    assert cmd[1:4] == ["kin", "fk", "X.def"], f"必须走离线内核的 kin fk：{cmd}"
    assert "--j" in cmd and "--json" in cmd, f"必须按 JSON 口径要结果：{cmd}"
    assert out == [1.5, 2.5, 3.5], f"tcp 的 x/y/z 要原样取回，实得 {out}"


def test_rgx_bin_may_be_a_command_prefix_and_paths_are_translated_for_wsl() -> None:
    r"""本机 Rust 工具链只在 WSL 里 ⇒ Windows 侧脚本必须能写 `RGX_BIN="wsl.exe -e .../rgx"`。

    两条都要钉：①前缀原样进 argv；②`C:\...` 路径在 wsl 前缀下翻成 `/mnt/c/...`
    （不翻的话 WSL 里的 rgx 读不到 def —— 实测就是这么炸的），非 wsl 前缀**原样不动**。
    """
    import subprocess

    seen = {}
    real_run = subprocess.run

    def fake_run(cmd, **kw):
        seen["cmd"] = cmd

        class R:
            returncode = 0
            stdout = '{"tcp": {"x": 0, "y": 0, "z": 0}}'
            stderr = ""

        return R()

    subprocess.run = fake_run
    try:
        rgx_com.fk_tcp(
            r"C:\ProgramData\FANUC\Robot Library\M-900iB_330L-3d.def",
            [0.0, 0.0, 30.0, 0.0, 0.0, 0.0],
            rgx_bin="wsl.exe -e /mnt/d/rgx-target/debug/rgx",
        )
    finally:
        subprocess.run = real_run

    cmd = seen["cmd"]
    assert cmd[:3] == ["wsl.exe", "-e", "/mnt/d/rgx-target/debug/rgx"], f"前缀要原样进 argv：{cmd}"
    assert cmd[3:5] == ["kin", "fk"], f"前缀之后仍是 kin fk：{cmd}"
    assert cmd[5] == "/mnt/c/ProgramData/FANUC/Robot Library/M-900iB_330L-3d.def", (
        f"wsl 前缀下 C: 盘路径必须翻成 /mnt/c/...：{cmd[5]}"
    )
    # 非 wsl 前缀：路径原样（不做任何猜测）
    assert rgx_com.path_for_rgx(r"C:.def", ["rgx"]) == r"C:.def"


def main() -> int:
    tests = [
        test_kcl_calls_KCL_with_timeout_and_does_not_use_Execute,
        test_kcl_does_not_swallow_controller_errors,
        test_legacy_kcl_identity_goes_through_kcl_and_reports_both_sides,
        test_require_identity_passes_when_fk_matches_the_controller,
        test_require_identity_rejects_a_different_robot_and_says_why,
        test_fk_tcp_shells_out_to_the_offline_kernel,
        test_rgx_bin_may_be_a_command_prefix_and_paths_are_translated_for_wsl,
    ]
    for t in tests:
        t()
        print(f"  ✓ {t.__name__}")
    print(f"OK：{len(tests)} 条判据全过（离线，未接控制器）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
