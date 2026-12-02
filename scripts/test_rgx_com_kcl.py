#!/usr/bin/env python3
"""`rgx_com.kcl()` 的**离线**回归（不接控制器、不需要 pywin32）。

## 为什么钉这条（2026-12-02 实测）

`rgx_com` 是 ADR-005 裁定的「唯一 COM 入口」。它的 `kcl()` 写的是
`r.Execute(command)` —— 而本机 FRRobot（`D:/program/fanuc roboguide`，
V9.40 R-30iB Plus 系）**没有 `Execute` 成员**，真实调用抛
`AttributeError: FRRobot.FRCRobot.Execute`。

为什么长期没被发现：采集主链（`calib_channel` / `kin_readback_probe` / `t01_*`）
各自直接写 `r.KCL(cmd, timeout)`，**没有一条走 `rgx_com.kcl()`**；
唯一走它的是 `require_identity()`（核对控制器自报机型）——
也就是说「机型核对」这条路一直是坏的，而它恰好是防「连到另一台工位不自知」的唯一闸门。

修法：`KCL(command, KCL_TIMEOUT_S)`；第二参 timeout 必填。

## 判据（三条，全部离线）

1. `kcl()` 必须调 `.KCL(cmd, timeout)`，且**不能**调 `.Execute`（旧写法）；
2. `kcl()` 必须把命令原文**原样**传下去、把返回原文**原样**带回来（不解析、不吞）；
3. `require_identity()` 必须走 `kcl()`（用假 robot 证明：KCL 被调过、型号比对生效，
   不符时抛错且错误文本里带**期望值**与**实得值**）。

跑法：`python3 scripts/test_rgx_com_kcl.py`（退出码 0 = 全过）
"""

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

    #: 旧实现用的方法名。故意**不**实现它 —— 谁回退到 `Execute` 就会 AttributeError，
    #: 测试当场炸，而不是等到某天要核对机型时才发现。
    def __getattr__(self, name):
        if name == "Execute":
            raise AttributeError("FRRobot.FRCRobot.Execute")
        raise AttributeError(name)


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


def test_require_identity_goes_through_kcl_and_reports_both_sides() -> None:
    # ① 匹配：返回原文里含期望机型 ⇒ 不抛，且把原文交回
    ok = FakeRobot(out="M-900iB/330L")
    got = rgx_com.require_identity("M-900iB/330L", ok)
    assert "330L" in got, f"要把控制器自报原文交回，实得 {got!r}"
    assert len(ok.calls) == 1, "机型核对必须走 kcl()（这就是被 Execute bug 打断的那条路）"

    # ② 不匹配：错误文本里必须**同时**有期望值与实得值（否则排障时只知道「不符」）
    bad = FakeRobot(out="M-900iB/200iD")
    try:
        rgx_com.require_identity("M-900iB/330L", bad)
    except RuntimeError as e:
        msg = str(e)
        assert "M-900iB/330L" in msg and "200iD" in msg, (
            f"机型不符的错误必须带期望值与实得值，实得：{msg}"
        )
    else:
        raise AssertionError("机型不符必须抛错（连错工位是 11-28 踩过的真事故）")


def main() -> int:
    tests = [
        test_kcl_calls_KCL_with_timeout_and_does_not_use_Execute,
        test_kcl_does_not_swallow_controller_errors,
        test_require_identity_goes_through_kcl_and_reports_both_sides,
    ]
    for t in tests:
        t()
        print(f"  ✓ {t.__name__}")
    print(f"OK：{len(tests)} 条判据全过（离线，未接控制器）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
