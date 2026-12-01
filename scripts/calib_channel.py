#!/usr/bin/env python3
"""采集链的**通道层**：四个动作，来源无关。

## 为什么要把这层抽出来（2026-12-01）

`kin_calib_sample.py` 里**编排纪律**和**数据通道**是混着的：六个坑的纪律
（静止判定 / 回零位容差 / 限位不重试 / 续跑 / 身份校验 / cfg 口径）写在
同一个文件里，而它们底下的 `r.CurPosition.Group(1,0)` / `r.KCL(...)` /
`invoke_method(r.Programs.Item(...))` 是**直接贴着 COM 对象**的。
后果有两个，都不是小事：

1. **搬迁无从下手**：想切到 `roboguide-mcp`，得在 1743 行里逐个把 COM 调用
   挑出来 —— 而"挑"的过程里很容易把编排纪律一起改掉（那才是真正贵的部分）。
2. **换实现要先理解 COM**：任何新调用方（mcp 侧、其他工具）想看"采集到底要
   通道提供什么"，必须读懂 `IXyzWpr` / `Formats(9)` / `_oleobj_.Invoke` 这些
   COM 细节。而这些细节**本来就不该泄漏到编排层**。

⇒ 本模块定义四个动作的**抽象接口**（[`Channel`]）与一份 **COM 实现**
（[`ComChannel`]）：
`connect` / `readback` / `run` / `abort`。

## 接口为什么是这四个（不是更多也不是更少）

按"编排层到底用了什么"反推出来的，不是按 COM API 套的：

| 动作 | 编排层拿它做什么 | 为什么必须是独立动作 |
|---|---|---|
| `connect()` | 拿一个会话；失败就报不可采 | 连接的**生命周期**（复用 / 重建 / 释放）是通道的事，编排只关心"能不能连上" |
| `readback()` | 判静止、判到位、取最终读数 | 一次读的**原子性**是通道的事（见下） |
| `run(prog, prev)` | 摆一个姿态 | 里面有一整套 COM/KCL 顺序（ABORT→DELETE→COPY→RESET→SET VAR→Run），编排不该知道 |
| `abort(names)` | 释放运动组 / 开局清扫 | 释放是通道能力，编排查不到"任务表里有什么" |

**刻意不放进接口的**：`DELETE` / `COPY` / `RESET` / `SET VAR $RMT_MASTER` ——
它们是 `run()` 的**内部步骤**。让编排能单独调它们，就等于把 COM 顺序泄漏回去，
将来换实现时这些调用无处安放。（实测教训：这几个顺序弄错的症状全都
"看起来像控制器坏了"——`INTP-313` / `PROG-040` / "Program does not exist"。）

## `readback()` 的原子性：接口**不承诺**原子

这一条必须写在接口上，因为它是本仓踩过的坑（`docs/six-pitfalls-coverage.md` 坑 1a）：
一次读里关节与笛卡尔**分两次取**，机器人微动时两者来自不同时刻
（实测：关节回读差 0.003° × 2100mm 半径 ⇒ 假残差 0.11mm，正好顶穿 0.05mm 门）。

⇒ **接口只保证"给你一次读的结果"，不保证"这六个关节和六个笛卡尔是同一瞬间的"**。
补这一点是**编排层**的事（"连续两帧一致"才取最终值）。把原子性写进接口，
会让每份实现都被迫实现快照语义——而 COM 通道根本做不到（实测）。

## 本模块**没有**做的事（本轮边界）

- 不接 `roboguide-mcp`：本模块只有 COM 实现。
- 不改任何采集语义：`ComChannel` 里的逻辑是**从 `kin_calib_sample.py` 原样搬过来的**，
  逐行对照过（`run()` 的 KCL 顺序、`readback()` 的字段口径、`abort()` 的内置任务名单）。
"""

from __future__ import annotations

import re
import time
from typing import Protocol, runtime_checkable

# ---------------------------------------------------------------------------
# 接口
# ---------------------------------------------------------------------------


@runtime_checkable
class Channel(Protocol):
    """采集链对"数据通道"的全部要求（四个动作）。

    实现方可以是 COM（本文件的 [`ComChannel`]）、将来的 mcp 调用、
    或测试用的假通道（`scripts/test_channel_iface.py`）。
    """

    def connect(self):
        """拿一个会话。失败抛异常（编排层据此判"不可采"）。"""

    def readback(self) -> dict:
        """读一次当前位姿。

        返回字段（与采集数据行的线格式一致，**别改键名**）：

        - `j_deg`: `[j1..j6]`（**度**）
        - `xyzwpr_f2`: `[X, Y, Z, W, P, R]` 或 `None`（COM 属性序）
        - `xyzwpr_f2_config`: `str`（**带三段 turn**，如 `N U T, 0, 0, 0`）
        - `xyzwpr_f6` / `xyzwpr_f6_config`: 同上，另一种表示
        - `frame_ctx`: `dict | None`（`$UTOOL/$MNUFRAME` 号，读不到就是 `None`）

        ⚠ **不承诺原子**：关节与笛卡尔可能来自不同时刻（见模块 docstring）。
        """

    def run(self, prog_name: str, prev_prog: str | None = None,
            run_name: str | None = None) -> list[str]:
        """让机器人跑到 `prog_name` 对应的姿态。

        `prog_name` = **.pc 文件名**（COPY 用）；`run_name` = **控制器注册名**
        （Run 用）。两者不同，混用会得到 "Program does not exist"（实测）。
        `prev_prog` 非空时先 ABORT 它（不杀会占运动组 ⇒ 后续 INTP-313）。

        返回执行日志（**降级信息也带出来**：KCL 失败是"note"不是异常，
        编排层要能看到）。异常只在"整个动作做不下去"时抛。
        """

    def abort(self, names: list[str]) -> int:
        """按**注册名** ABORT 掉给定任务，返回成功条数。

        ⚠ 名字必须是控制器注册名（无下划线），传 .pc 文件名会回
        "Task is not found" 而**静默不生效** ⇒ 运动组仍被占。
        """

    # ⚠ **刻意不把 RESET 放进协议**（下面实现侧的 `reset()` 是可选能力）：
    # 「清错误态」在编排层是**固定前置**（`controller_reset`），在 `run()` 内部
    # 又是**步骤之一**。把它升格成第五个协议动作，会让每个实现都被迫实现它，
    # 而 mcp 侧的等价物是 `reset_faults`（语义相同但不叫这个名）⇒
    # 现在写进协议，将来接 mcp 时就得为名字对不上做适配。
    # ⇒ 协议保持四个动作；RESET 由实现侧按需提供，编排层已有 `getattr` 兜底。

    def close(self) -> None:
        """释放会话（收尾用）。幂等。"""


# ---------------------------------------------------------------------------
# COM 实现（逻辑从 kin_calib_sample.py 原样搬来，语义未改）
# ---------------------------------------------------------------------------


def _tp_registered_name(name: str) -> str:
    """`.pc` 文件名 → 控制器注册名（FANUC TP 不允许下划线）。

    `sem_arm_down_0000` → `SEMARMDO0000`（截断 12 字符，与 ktrans 口径一致）。
    逻辑与 `kin_calib_sample.tp_name` 相同——那边保留一份是因为它还要给
    生成/编译用；这里去掉对它的依赖，让通道层自成一体。
    """
    return name.upper().replace("_", "")[:12]


class ComChannel:
    """COM 实现。⚠ 这是**唯一**还允许碰 COM 对象的地方（通道层之内）。

    为什么 `run()` 里每次发射都新建连接（而不是复用 `self._conn`）：
    `fire_run` 原先的注释 —— `fresh COM connection per attempt
    (main-thread object is apartment-bound)`；后台线程里复用主线程对象会
    `CoInitialize has not been called` / 跨 apartment 失效（11-28 实测）。
    ⇒ 读复用一条（`ControllerConn` 的活），**发**每次新建。这个区别是实测来的，
    不要为了"统一"把它抹平。
    """

    def __init__(self, conn_factory=None, kcl_timeout: float = 3.0, factory=None):
        # ⚠ 参数名兼容：原 `ControllerConn(factory=...)` 是既有测试
        # （`scripts/test_com_conn_reuse.py`）用的注入点。抽出通道层时若改名，
        # 那条测试会直接 TypeError —— 抽层的判据之一是"既有测试不改也能过"，
        # 所以两个名字都收（`factory` 优先保留历史语义）。
        self._conn_factory = factory or conn_factory or _default_factory
        self._kcl_timeout = kcl_timeout
        self._conn = None
        self.created = 0

    # -- connect ----------------------------------------------------------

    def connect(self):
        """建/复用一条 COM 连接。"""
        if self._conn is None:
            self._conn = self._conn_factory()
            self.created += 1
        return self._conn

    # `get()` / `invalidate()` 是原 `ControllerConn` 的 API，保留是为了
    # `readback_safe()` 与既有测试（test_com_conn_reuse.py）不用改 ——
    # 抽层的判据之一是"既有调用点一行不动"。
    def get(self):
        """当前连接（没有就建一条）。语义同 `connect()`。"""
        return self.connect()

    def invalidate(self):
        """丢弃当前连接（下次 get 会重建）。"""
        conn, self._conn = self._conn, None
        _release(conn)

    # -- readback ---------------------------------------------------------

    def readback(self) -> dict:
        """读一次位姿（字段口径见 [`Channel.readback`]）。

        逐字搬自 `kin_calib_sample.readback()`：`Formats(9)` 取关节、
        `Formats(2/6)` 取两种笛卡尔口径、`frame_ctx` best-effort。
        """
        r = self.connect()
        g = r.CurPosition.Group(1, 0)
        try:
            g.Refresh()
        except Exception:  # noqa: BLE001
            pass
        out: dict = {}
        # 关节：IJoint 下标容器 Item(1..6)。
        f = g.Formats(9)
        out["j_deg"] = [float(f.Item(i)) for i in range(1, 7)]
        # 笛卡尔：Formats(2/6) 返回 IXyzWpr —— 属性对象（X/Y/Z/W/P/R + Config），
        # **没有 .Item**（2026-11-26 实测 AttributeError；别再猜下标容器）。
        for tag, fid in (("xyzwpr_f2", 2), ("xyzwpr_f6", 6)):
            try:
                c = g.Formats(fid)
                out[tag] = [float(getattr(c, a)) for a in ("X", "Y", "Z", "W", "P", "R")]
                out[tag + "_config"] = str(c.Config)
            except Exception as e:  # noqa: BLE001
                out[tag] = None
                out[tag + "_err"] = str(e)[:80]
        # 帧上下文 best-effort（读不到就记 None，不造假）。
        fx: dict = {}
        for obj_name, obj in (("group", g), ("robot", r)):
            for attr in ("UToolNum", "UFrameNum", "ToolNum", "FrameNum"):
                try:
                    fx[f"{obj_name}.{attr}"] = int(getattr(obj, attr))
                except Exception:  # noqa: BLE001
                    pass
        out["frame_ctx"] = fx or None
        return out

    # -- run --------------------------------------------------------------

    def run(self, prog_name: str, prev_prog: str | None = None,
            run_name: str | None = None) -> list[str]:
        """摆一个姿态。KCL 顺序逐字搬自 `kin_calib_sample.fire_run()`。

        为什么必须是这**六步**（每一步都对应一个"看起来像控制器坏了"的实测坑）：

        1. `ABORT <文件名>` / `ABORT <prev>` —— 不杀则占运动组 ⇒ 后续 INTP-313
        2. `ABORT <注册名>` —— 控制器注册的是**注册名**，文件名 ABORT 会
           "Task is not found" ⇒ 上一个程序永远停在 PAUSED（2026-11-30 实测）
        3. `DELETE FILE MD:<x>.pc` —— **`DELETE` 后必须带 `FILE`**，
           否则 "Undefined parse syntax error" ⇒ 旧程序没删 ⇒ 一直跑旧版本
        4. `COPY UD1:<x>.pc MD: OVERWRITE`
        5. `RESET` —— 清 `MCTL-003`，否则 MOVE 直接 `INTP-313`
        6. `SET VAR $RMT_MASTER=1` —— 否则 RUN 被 UOP/NETWORK 挡
        → 等 3.0s（**1.5s 实测不够**，间歇性 `PROG-040`）→ `Run(-1,1,0)`
        """
        log: list[str] = []
        r2 = self._conn_factory()          # ← 每次新建（见类 docstring）
        try:
            cmds = [f"ABORT {prog_name}"]
            if prev_prog and prev_prog != prog_name:
                cmds.append(f"ABORT {prev_prog}")
                # ⚠ prev 必须补**注册名**形态（2026-12-01 实录）：文件名 ABORT 恒
                # "Task is not found" 静默无效 ⇒ 上一站 PAUSED@MOVE 挂尸杀不掉 ⇒
                # 下一站 MOVE 恒 "PROG-040 Already locked"（整批连坐）。
                ptp = _tp_registered_name(prev_prog)
                if ptp != prev_prog:
                    cmds.append(f"ABORT {ptp}")
            cmds.append(f"ABORT {_tp_registered_name(run_name or prog_name)}")
            pc_file = prog_name.lower()
            cmds += [f"DELETE FILE MD:{pc_file}.pc",
                     f"COPY UD1:{pc_file}.pc MD: OVERWRITE",
                     "RESET",
                     "SET VAR $RMT_MASTER=1"]
            for cmd in cmds:
                try:
                    r2.KCL(cmd, self._kcl_timeout)
                    log.append(f"KCL {cmd!r} ok")
                except Exception as e:  # noqa: BLE001
                    # KCL 失败多是"常态回包"（ABORT 不存在的东西就是
                    # "Task is not found"）⇒ 记 note，不抛。
                    log.append(f"KCL {cmd!r} note {str(e)[:60]}")
            time.sleep(3.0)                # ← COPY 后等一拍：1.5s 实测不够
            try:
                _invoke(r2.Programs.Item(_tp_registered_name(run_name or prog_name)),
                        "Run", -1, 1, 0)
                log.append(f"Run {run_name or prog_name} fired")
            except Exception as e:  # noqa: BLE001
                log.append(f"Run {prog_name} FAIL {str(e)[:80]}")
        finally:
            _release(r2)
        return log

    # -- abort ------------------------------------------------------------

    def abort(self, names: list[str]) -> int:
        """按注册名 ABORT（一条连接做完；每站新建既慢又容易失败）。"""
        if not names:
            return 0
        r = self.connect()
        n = 0
        for name in dict.fromkeys(names):
            try:
                r.KCL(f"ABORT {name}", self._kcl_timeout)
                n += 1
            except Exception:  # noqa: BLE001
                pass
        return n

    def is_connected(self) -> bool:
        """会话是否真的连上了。

        为什么它是**实现侧**而不是协议动作：编排层只需要判"能不能采"，
        而"怎么判"（COM 的 `IsConnected`、mcp 的一次试探读）是通道细节。
        """
        try:
            return bool(self.connect().IsConnected)
        except Exception:  # noqa: BLE001
            return False

    # -- reset（非协议动作，见协议里的说明）--------------------------------

    def reset(self, times: int = 2) -> bool:
        """清控制器错误态（`MCTL-003`）——**固定前置**，不是"出错了再补救"。

        为什么 `times=2`：`controller_reset()` 原本就发两次 RESET（2026-11-28
        实测一次有时不够清干净），那条经验原样保留。
        """
        r = self.connect()
        ok = True
        for _ in range(times):
            try:
                r.KCL("RESET", self._kcl_timeout)
            except Exception as e:  # noqa: BLE001
                ok = False
                print(f"KCL RESET ERR {str(e)[:80]}", flush=True)
        time.sleep(0.5)
        return ok

    # -- close ------------------------------------------------------------

    def close(self) -> None:
        conn, self._conn = self._conn, None
        _release(conn)


# ---------------------------------------------------------------------------
# COM 小工具（也只在通道层内使用）
# ---------------------------------------------------------------------------


def _default_factory():
    """默认工厂：连本机虚拟控制器（COM 入口仍是 scripts/rgx_com.py）。"""
    import rgx_com

    return rgx_com.connect()


def _invoke(obj, name: str, *args):
    """按名称调 COM 方法（`Run` 是 dispinterface 方法，不是属性）。"""
    import pythoncom

    fdesc = obj._oleobj_.GetIDsOfNames(name)
    return obj._oleobj_.Invoke(fdesc, 0, pythoncom.DISPATCH_METHOD, *args)


def _release(conn) -> None:
    """尽最大努力释放一条 COM 连接（best-effort，不抛）。"""
    if conn is None:
        return
    try:
        ole = getattr(conn, "_oleobj_", None)
        if ole is not None:
            ole.Release()
    except Exception:  # noqa: BLE001
        pass


def builtin_tasks() -> set[str]:
    """控制器**内置**任务名（清扫时不许碰——停掉等于拆工位）。

    出处：`kin_calib_sample.sweep_abort()` 的实测名单（2026-11-28）。
    放在通道层是因为"哪些任务不能停"是**通道的知识**，不是编排策略。
    """
    return {"USR_EVT2", "PSCOLD", "SYRSRUTL", "ATSHELL", "SWIMSET", "SYSTEM"}


_DIAG_RE = re.compile(r"(MOTN-\d+|INTP-\d+|DIAG-\d+|SRVO-\d+|MCTL-\d+|MCR-\d+)")


def diag_codes(lines: list[str]) -> list[str]:
    """从日志行里抽出诊断码（编排层判"限位 ⇒ 不重试"用）。

    为什么放在通道层：它解析的是**控制器日志的格式**（`MOTN-017` 这类码），
    属于"通道吐出来的东西怎么读"，换实现时格式可能变（mcp 的 `read_alarms`
    给的是结构化条目），解析逻辑要跟着通道走。
    """
    out: list[str] = []
    for line in lines:
        for m in _DIAG_RE.finditer(line or ""):
            if m.group(1) not in out:
                out.append(m.group(1))
    return out
