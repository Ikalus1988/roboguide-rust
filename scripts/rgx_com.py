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
  （handoff-2026-11-28 §二十.6 踩过）⇒ [`require_identity`] 用 **FK 对拍**核对
  （读 KCL 名字这条路在本 VRC 走不通，2026-12-02 实测，见该函数的说明）。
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

import math
import os
import sys
from pathlib import Path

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
        "② 该工位是不是你要的那台（机型身份见 require_identity，FK 对拍）；"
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


def require_identity(  # noqa: ANN001 - 故意的：不引 COM 类型
    def_path: str,
    expect_model: str | None = None,
    robot=None,
    pos_tol_mm: float = 1.0,
    rgx_bin: str | None = None,
) -> str:
    """核对「我连的是哪台机器人」——用 **FK 对拍**，不读 KCL 名字。

    ## 为什么不读名字（2026-12-02 实测）

    原实现读 `PRINT TASK 1;SHOW VAR $FEATURE`。两件事都不成立：
    ① 那段代码调的是 `r.Execute(cmd)`，而本机 FRRobot **没有 `Execute` 成员**
       ⇒ 它一直在抛 `AttributeError`（见 [`kcl`] 的说明）；
    ② 修好调用后暴露第二层：这条 KCL 串被本 VRC 拒（`Undefined parse syntax error`），
       `SHOW VAR $FEATURE` 单独返回空 ⇒ **机型核对没有可用的 KCL 形式**。

    ## 现在怎么核（只读、不需要运动、不需要租约）

    同一个工位上，「控制器自报的 XYZ」与「我们 FK(该机型 def) 用同一组关节角算出的 XYZ」
    必须对得上。对不上 ⇒ 要么不是这台机器人，要么工具/用户帧不是零。

    实测（本机 330L 工位，2026-12-02）：控制器 `XYZ=(2071.74, 0.0, 2205.705)`
    vs `rgx kin fk M-900iB_330L-3d.def --j 0,0,30.000001,0,0,0` = `(2071.7399, 0.0, 2205.7051)`
    ⇒ 差 **0.0001mm**；同一台机器上 `B2_BOL010R3` 的读数与 330L def **差几百 mm** ⇒ 能摘开。

    ⚠ **前提**：`$UTOOL` / `$MNUFRAME` 必须为零（本工位成立）。非零时这里会报「不符」，
    那不是连错工位，而是**工具/用户帧没算进去**——先把帧归零，或把帧也喂进对拍。

    ⚠ **只比位置**（不姿态）：`Formats(2)` 的 `W`/`R` 与仓库口径**正好互换**
    （见 `calib_channel` 的注释），拿它比姿态只会制造假失败。

    返回一句人读的结论（含实测差与容差）；不符时抛 `RuntimeError`，错误里**同时**带
    期望机型、def 文件名、实测差、当前关节角与 XYZ（排障不需要再问一遍）。
    """
    r = robot or connect()
    g = r.CurPosition.Group(1, 0)
    try:
        g.Refresh()
    except Exception:  # noqa: BLE001
        pass
    f = g.Formats(9)
    joints = [float(f.Item(i)) for i in range(1, 7)]
    xy = g.Formats(2)
    got = [float(xy.X), float(xy.Y), float(xy.Z)]

    want = fk_tcp(def_path, joints, rgx_bin=rgx_bin)
    diff = math.dist(got, want)
    label = expect_model or Path(def_path).stem
    if diff > pos_tol_mm:
        raise RuntimeError(
            f"身份对拍不符：期望 '{label}'（def={Path(def_path).name}）应给出 "
            f"XYZ≈{_fmt3(want)}，控制器自报 XYZ={_fmt3(got)}（差 {diff:.3f}mm > 容差 {pos_tol_mm}mm），"
            f"当前关节 {_fmt6(joints)}。可能是①连到了另一台工位；②$UTOOL/$MNUFRAME 不为零；"
            f"③def 与机型不是同一代。 {_troubleshoot()}"
        )
    return (
        f"身份对拍通过：{label}（def={Path(def_path).name}）"
        f"位置差 {diff:.4f}mm ≤ {pos_tol_mm}mm"
    )


def require_identity_kcl(expect_model: str, robot=None) -> str:  # noqa: ANN001
    """**遗留路径**：读控制器自报的 `$FEATURE` 文本。

    ⚠ 本机 VRC **拒绝**这条 KCL 串（`Undefined parse syntax error`），且
    `SHOW VAR $FEATURE` 单独返回空 ⇒ **不要依赖它**；保留是为了别的控制器版本或有
    正确串时再用。新代码请用 [`require_identity`]（FK 对拍）。
    """
    r = robot or connect()
    raw = kcl("PRINT TASK 1;SHOW VAR $FEATURE", r)
    got = (raw or "").strip()
    if expect_model and expect_model not in got:
        raise RuntimeError(
            f"机型不符：期望 '{expect_model}'，控制器自报 '{got[:120]}'。"
            f" {_troubleshoot()}"
        )
    return got


def fk_tcp(def_path: str, joints, rgx_bin: str | None = None) -> list[float]:  # noqa: ANN001
    """用离线内核算 TCP 位置：`rgx kin fk <def> --j ... --json`。

    为什么走子进程而不是在 Python 里再写一份 FK：**离线内核是唯一真源**
    （ADR-005 / `rgx-kin`）。再写一份就等于「两份几何」，两边永远可以同时"对"。
    测试里用 `monkeypatch` 换掉本函数，不需要真二进制。
    """
    import json
    import os
    import shlex
    import shutil
    import subprocess

    # `RGX_BIN` 可以是**命令前缀**（含空格）：本机 Rust 工具链只在 WSL 里，
    # Windows 侧脚本得写 `RGX_BIN="wsl.exe -e /mnt/d/rgx-target/debug/rgx"`。
    # 这不是为了方便而加的口子——不加的话，Windows 侧根本调不到离线内核
    # （仓里那个 `rgx` 是 Linux ELF，双击/直接 exec 会 WinError 2）。
    raw = rgx_bin or os.environ.get("RGX_BIN") or shutil.which("rgx")
    if not raw:
        raise RuntimeError(
            "找不到 rgx 可执行文件：设 RGX_BIN=<path>/rgx（或把 rgx 放进 PATH；"
            '命令前缀也行，例如 RGX_BIN="wsl.exe -e /mnt/d/rgx-target/debug/rgx"）'
        )
    prefix = shlex.split(raw) if isinstance(raw, str) else list(raw)
    jstr = ",".join(f"{v:.12g}" for v in joints)
    out = subprocess.run(
        [*prefix, "kin", "fk", path_for_rgx(def_path, prefix), "--j", jstr, "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if out.returncode != 0:
        raise RuntimeError(f"rgx kin fk 失败（{out.returncode}）：{(out.stderr or out.stdout)[:300]}")
    tcp = json.loads(out.stdout)["tcp"]
    return [float(tcp["x"]), float(tcp["y"]), float(tcp["z"])]


def path_for_rgx(path, prefix):  # noqa: ANN001
    """把 Windows 路径翻成「喂给 rgx 的那个环境」认得的路径。

    只在 `RGX_BIN` 是 `wsl.exe ...` 前缀时动手（本机 Rust 工具链只在 WSL 里，
    Windows 侧脚本必须 `wsl.exe -e /mnt/d/.../rgx` 才能调到离线内核）：
    `C:/ProgramData/x.def` -> `/mnt/c/ProgramData/x.def`。

    ⚠ **纯字符串判断，不碰 `pathlib` 的 `drive`**：CI 跑在 Linux 上，
    `Path("C:/x").drive` 在 POSIX 里是空串 ⇒ 拿 `drive` 判盘符会在 CI 静默不翻译
    （第一版就是这么红的：本地 Windows 全过、CI 里直接断言失败）。

    这是**环境税**，不是设计：等 rgx 有 Windows 构建（或有货真价实的 mcp 通道）就该删。
    非 wsl 前缀时**原样返回**（不做任何猜测）。
    """
    text = str(path)
    if not prefix:
        return text
    head = str(prefix[0]).replace('\\', "/").rsplit("/", 1)[-1].lower()
    if head not in ("wsl", "wsl.exe"):
        return text
    norm = text.replace('\\', "/")
    if len(norm) > 3 and norm[1] == ":" and norm[2] == "/" and norm[0].isalpha():
        return f"/mnt/{norm[0].lower()}/{norm[3:]}"
    return text


def _fmt3(v) -> str:  # noqa: ANN001
    return "(" + ", ".join(f"{x:.3f}" for x in v) + ")"


def _fmt6(v) -> str:  # noqa: ANN001
    return "[" + ", ".join(f"{x:.6f}" for x in v) + "]"


def report_debt() -> str:
    """把迁移债务变成一行可打印的事实（便于采集日志留痕）。"""
    return f"COM owner = {COM_OWNER}（ADR-005 减债指标：本仓 COM 入口数应为 1）"


if __name__ == "__main__":
    print(report_debt())
    sys.exit(0)
