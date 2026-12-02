#!/usr/bin/env python3
"""**在线采集的唯一 COM 入口**（ADR-001 / ADR-005 的减债落点）。

## 这个文件为什么存在

rgx 是**离线内核**。任何需要「让控制器真的动起来 / 读控制器状态」的活儿，
按 ADR-001 应归 `roboguide-mcp`；本仓的 `scripts/` 里只**临时**保留采集脚本，
因为 `roboguide-mcp` 还没有「批量摆姿 + 到位回读 + 续跑」这套编排（见 ADR-005
的「已知违例」）。

在迁移完成之前，把这些脚本的 COM 样板**收拢到一个文件**，好处是三件具体的事：

1. **COM 调用点可数**：`grep -c 'Dispatch(' scripts/rgx_com.py` 就是全仓的 COM
   入口数（当前 **1**）。ADR-005 说「COM 调用点数只能降」，那就必须有**一个数**可减。
2. **连接口径只有一份**：`ConnectEx("localhost", False, 5, 2.0)` 的超时/重试参数
   曾经每个脚本各写一遍，改一次要改六处；现在只有一处。
3. **迁移有单一替换点**：`roboguide-mcp` 长出等价能力后，只需把这个文件里的
   `connect()` 换成 MCP 调用，六个脚本一行都不用动。

## 显式声明（不许静默）

`COM_OWNER = "rgx/scripts（临时，待迁 roboguide-mcp）"` —— 任何脚本 import 它时，
迁移债务在代码里可见，而不是只躺在文档里。

## 口径（与采集侧实测教训一致，别改）

- **`ConnectEx("localhost", False, 5, 2.0)`**：`False` = 非阻塞等待；
  `5` 秒超时 × `2.0` 重试倍率是 G13X 实测能稳连的值。
- **同机只能跑一台虚拟机器人**：连接前不检查的话，会连到「另一台」工位而不自知
  （handoff-2026-11-28 §二十.6 踩过）⇒ [`require_identity`] 用它读控制器自报机型核对。
- **COM 在多线程下必须先 `CoInitialize`**：后台线程（采集循环/看门狗）各要一次，
  否则报 `CoInitialize has not been called`（11-28 实测）。

## 用法

    from rgx_com import connect, CoInit, kcl

    with CoInit():
        robot = connect()
        print(robot.IsConnected)
        kcl("SET VAR $RMT_MASTER=1")
"""

from __future__ import annotations

import os
import sys

#: 迁移债务的显式标记（见模块 docstring）。改动这个值等于改 ADR-005 的口径。
COM_OWNER = "rgx/scripts（临时，待迁 roboguide-mcp）"

#: 连接参数（G13X 实测能稳连的值；别各脚本各写一遍）。
CONNECT_HOST = os.environ.get("RGX_RG_HOST", "localhost")
CONNECT_WAIT = False
CONNECT_TIMEOUT_S = float(os.environ.get("RGX_RG_TIMEOUT_S", "5"))
CONNECT_RETRY = float(os.environ.get("RGX_RG_RETRY", "2.0"))

#: KCL 单条命令超时（秒）。`KCL(cmd, timeout)` 的第二参**必填**（不传是本机实测的 TypeError/无响应面）。
KCL_TIMEOUT_S = float(os.environ.get("RGX_RG_KCL_TIMEOUT_S", "5"))


class CoInit:
    """`with CoInit():` —— 自动 `CoInitialize` / `CoUninitialize`。

    为什么需要上下文管理器：COM 在多线程下必须每线程初始化一次，
    漏掉就报 `CoInitialize has not been called`；写成 `try/finally` 又容易漏
    `CoUninitialize`（进程退出时才报，很难查）。
    """

    def __enter__(self) -> "CoInit":
        import pythoncom

        self._pythoncom = pythoncom
        pythoncom.CoInitialize()
        return self

    def __exit__(self, *exc: object) -> None:
        self._pythoncom.CoUninitialize()


#: 进程内"已 enter 过几次"（`init()`/`fini()` 配对用；见 `init`/`fini`）。
_INIT_DEPTH = 0


def init() -> None:
    """显式 `CoInitialize`（给「主体太长、`with` 不好套」的场景）。

    ⚠ 必须与 [`fini`] **配对**调用（`try/finally`），否则线程退不干净。
    能用 `with CoInit():` 就优先用它——这对函数只是逃生口。
    """
    global _INIT_DEPTH
    import pythoncom

    pythoncom.CoInitialize()
    _INIT_DEPTH += 1


def fini() -> None:
    """与 [`init`] 配对：`CoUninitialize`。多调一次是空操作（幂等）。"""
    global _INIT_DEPTH
    if _INIT_DEPTH <= 0:
        return
    import pythoncom

    pythoncom.CoUninitialize()
    _INIT_DEPTH -= 1


def connect(host: str | None = None, require: bool = True):
    """连本机/指定主机的虚拟（或真实）控制器。

    `require=True` 时连不上就抛 `RuntimeError`（带「怎么修」），不返回半个对象：
    采集脚本拿到 `None` 后继续跑是 11-28 那次「采了一整晚空数据」的根因。
    """
    import win32com.client

    r = win32com.client.Dispatch("FRRobot.FRCRobot")
    r.ConnectEx(host or CONNECT_HOST, CONNECT_WAIT, CONNECT_TIMEOUT_S, CONNECT_RETRY)
    if require and not bool(r.IsConnected):
        raise RuntimeError(
            f"连不上控制器（{host or CONNECT_HOST}）：{_troubleshoot()}"
        )
    return r


def _troubleshoot() -> str:
    return (
        "检查 ① ROBOGUIDE 工位是否在跑（同机只能跑一台虚拟机器人）；"
        "② 该工位是不是你要的那台（机型身份见 require_identity）；"
        "③ tp_sm/TP 客户端是不是占着（MCTL-001 ⇒ 运动被静默拒）。"
    )


def kcl(command: str, robot=None) -> str:  # noqa: ANN001 - 故意的：不引 COM 类型
    """执行一条 KCL 命令并返回原文（不解析、不吞错）。

    ⚠ **方法名是 `KCL(cmd, timeout)`，不是 `Execute(cmd)`**（2026-12-02 实测）：
    本机 FRRobot（`D:/program/fanuc roboguide`，V9.40 R-30iB Plus 系）**没有 `Execute` 成员**
    ⇒ 旧实现 `r.Execute(command)` 抛 `AttributeError: FRRobot.FRCRobot.Execute`。
    这个 bug 一直没被发现，是因为**只有 `require_identity()` 走这条路**，而采集主链
    （`calib_channel` / `kin_readback_probe` / `t01_*`）各自直接写 `r.KCL(...)` ⇒
    「单入口」在 KCL 这一项上早就破了，且破在最该用的地方（核对机型）。

    离线回归：`scripts/test_rgx_com_kcl.py`（假 robot，不接控制器）。
    """
    r = robot or connect()
    return r.KCL(command, KCL_TIMEOUT_S)


def require_identity(expect_model: str, robot=None) -> str:  # noqa: ANN001
    """核对控制器**自报**的机型（`$FEATURE`），不符就报错。

    为什么不用 `.frw`：`.frw` 是工位元数据、会过期（handoff-2026-11-28 §二十.5 实测
    存的是 280L 而实际跑的是 330L）⇒ 机型权威来源是控制器自报。
    """
    r = robot or connect()
    # $FEATURE 在 /MD/ERRHIST.LS 的头部；这里只取机型名那一行
    raw = kcl("PRINT TASK 1;SHOW VAR $FEATURE", r)
    got = (raw or "").strip()
    if expect_model and expect_model not in got:
        raise RuntimeError(
            f"机型不符：期望 '{expect_model}'，控制器自报 '{got[:120]}'。"
            f" {_troubleshoot()}"
        )
    return got


def report_debt() -> str:
    """把迁移债务变成一行可打印的事实（便于采集日志留痕）。"""
    return f"COM owner = {COM_OWNER}（ADR-005 减债指标：本仓 COM 入口数应为 1）"


if __name__ == "__main__":
    print(report_debt())
    sys.exit(0)
