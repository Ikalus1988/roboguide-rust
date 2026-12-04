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

- 不改任何采集语义：`ComChannel` 里的逻辑是**从 `kin_calib_sample.py` 原样搬过来的**，
  逐行对照过（`run()` 的 KCL 顺序、`readback()` 的字段口径、`abort()` 的内置任务名单）。

## 三个实现与它们各自的状态（2026-12-01）

| 实现 | 读 | 写（run/abort） | 判据 |
|---|---|---|---|
| `ComChannel` | ✅ 现行真源 | ✅ 已跑过上千点采集 | 76 点对拍逐位不变（`test_extraction_parity.py`） |
| `McpChannel` | ✅ **与 COM 对拍通过**（关节 1.2e-5°、cfg 一致、位置差在报表 2 位小数内） | ✅ **已做运动验证**（2026-12-01 T-01：4/5 姿 arrived、abort 清挂尸无 PROG-040） | `test_mcp_channel.py`（16 条离线）+ `t01_dynamic_parity.py` |
| 假通道（测试用） | — | — | `test_channel_iface.py` |

⚠ **`McpChannel` 的读半边比 COM 多一样东西**：`frame_ctx`。COM 侧本机实测读不到
（`None`），而控制器的 `/MD/CURPOS.DG` 直接写 `Frame # / Tool #` ⇒ 这是搬迁后**净增**的能力。
⚠ **但少一样精度**：报表直角坐标只有两位小数（0.005mm 量化），而 COM 给到 1e-13
⇒ **FK/残差一律用 `j_deg`**（mcp 侧来自 RPC，高精度），`xyzwpr_*` 只当记录与旁证。
"""

from __future__ import annotations

import re
import time
from pathlib import Path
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
    """`.pc` 文件名 → 控制器注册名（FANUC TP 不允许下划线，≤12 字符）。

    `sem_arm_down_0000` → `SEMARMDO0000`（截断 12 字符，与 ktrans 口径一致）。
    逻辑与 `kin_calib_sample.tp_name` 相同——那边保留一份是因为它还要给
    生成/编译用；这里去掉对它的依赖，让通道层自成一体。

    ⚠ **这是回退规则，不是权威名**（2026-12-01 T-01 实测）：权威名来自生成时
    批量清单的 `prog` 字段。对**已经躺在控制器上**的旧程序，拿本函数反推会算错
    （`axis_j4_p90_0070` → `AXISJ4P90007`，而控制器注册的是 `AXISJ4P90070`，
    `.pc` 二进制声明名印着 `J4P90070`）⇒ `Programs.Item(...)` 报
    "Program does not exist"、机器人纹丝不动而 COPY 回 ok（**假成功**）。
    要跑已存在的程序：先查控制器程序表拿真名（COM `Programs` 枚举 /
    mcp `list_programs`），或显式传 `run_name=`。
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
        # 让机器人动之前先拿运动租约（同机多会话的唯一闸门；拿不到就抛）
        ensure_motion_lease(purpose=f"ComChannel.run({prog_name})")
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
        # ABORT 也是执行类动作（会中止正在跑的任务）⇒ 同样要有运动租约
        ensure_motion_lease(purpose="ComChannel.abort")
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
    """按名称调 COM 方法（`Run` 是 dispinterface 方法，不是属性）。

    ⚠ **`pythoncom` 只在 Windows 有**（2026-12-02 实录的真坑）：
    原实现无条件 `import pythoncom` ⇒ 在 **Linux CI 上直接 ModuleNotFoundError**
    ⇒ 连**假通道**的 `GetIDsOfNames`/`Invoke` 都到不了 ⇒ 判据
    「**Run 用注册名（不是文件名）**」在 CI 上**恒红**（`_calls` 拿到空列表）
    ⇒ **main 从 12-01 09:54 起每一次 push 的 CI 都红，主因就是这一条**
    （不是 preflight 那条；那条是第二道，我已单独修）。
    ⇒ 改成「取不到 pythoncom 就用 0 当 dispid」：
    **真 COM 路径（Windows）一行不变**；**离线判据（CI 的假通道）照常工作**。
    """
    try:
        import pythoncom

        method = pythoncom.DISPATCH_METHOD
    except ImportError:
        # 非 Windows（CI / 纯离线判据）：假通道的 `Invoke` 只看 fdesc 与 args
        method = 0
    fdesc = obj._oleobj_.GetIDsOfNames(name)
    return obj._oleobj_.Invoke(fdesc, 0, method, *args)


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

# ---------------------------------------------------------------------------
# MCP 实现（roboguide-mcp）—— 第三个实现，**读半边已验证、写半边待动态验证**
# ---------------------------------------------------------------------------
#
# 为什么它和 ComChannel 长得不一样（不是"顺手重写"，是两条通道的能力本来就不同）：
#
# | 项 | COM（现用） | roboguide-mcp |
# |---|---|---|
# | 关节角 | `Formats(9)` 高精度 | RPC `$CURRENT_ANG`（**原值是弧度**，靠对账换算）高精度 |
# | 直角坐标 | `Formats(2/6)` 高精度 | `/MD/CURPOS.DG`（**两位小数**）× 用户系/世界系两套 |
# | cfg | `IXyzWpr.Config` | 同一份报表里的 `CFG: N U T, 0, 0, 0` |
# | 坐标系号 | 常读不到（本机实测 `None`） | 报表给 `Frame # / Tool #` ⇒ **mcp 这边反而有** |
# | 执行 | `FRRobot.KCL` + `Programs.Item().Run()` | `run_kcl`（HTTP KCL，免凭据，但**执行类默认被审查**） |
#
# ⇒ **精度口径必须记牢**：报表 2 位小数（0.01° × 2100mm 臂展 ≈ 0.37mm）
#   ⇒ `xyzwpr_f2` 当"记录/旁证"可以，当 FK 输入不行；FK 用 `j_deg`（RPC 高精度）。
#
# ⚠ **本实现的状态（2026-12-01 T-01 已收，动态对拍实测）**：
#   * `connect` / `readback` / `frame_ctx`：**已实测**（与 COM 对拍：关节差 1.7e-6°、
#     cfg 字符串一致、位置差在报表精度内）。
#   * `run` / `abort`：**已做运动验证**（2026-12-01，`scripts/t01_dynamic_parity.py`）：
#     5 姿过 COM 与 mcp 两通道，4/5 `arrived`（偏差 ≤2.7e-4°，第 5 个是目标关节表
#     映射不匹配、非通道问题），`abort` 清掉挂尸、下一站无 `PROG-040`。
#     前置：执行类命令要先 `unlock_http_kcl()`（= mcp 的 `unprotect_http_kcl`，
#     会清 `[HTTPKCL] CMDS`），且必须**先 `connect()`** 否则报「尚未连接」。
#     ⇒ `run()` 在没解锁时会**明确报错指向这个动作**，不静默降级。
#   * **`CURPOS.DG` 原子性：同一瞬间（same_instant）** —— 静止时用 `rgx kin fk`
#     从报表关节算 TCP，与报表 XYZ 差 **0.0033mm**（门 0.05mm）⇒ 一次读里的
#     关节与笛卡尔是同一瞬间的快照，**编排层不必为原子性连读两次**。
#     （接口层面仍**不承诺**原子 —— 这是 COM 侧的历史口径；mcp 侧的 CURPOS.DG
#     实测是原子的，结论如上，见 `t01_dynamic_parity_20261201_234715.json`。）


# ---------------------------------------------------------------------------
# 运动租约（多会话并发协调）—— 2026-12-01
# ---------------------------------------------------------------------------
#
# 为什么放在**通道层**：`run()` 是唯一"让机器人动"的动作；把闸门放在这里，
# 任何调用方（`kin_calib_sample.py` / 新脚本 / mcp 通道）都绕不过去。
#
# 规则（`docs/agent-sop.md` §3.1）：**读到可以并行，动必须独占**。
# 同机只有一台活控制器（`ConnectEx("localhost")` 连的就是它），两个会话同时发运动
# ⇒ 互相中止、到位判据失效（看起来像"姿态不可达"）。
#
# 拿不到租约就**不许发运动**（抛 `LeaseDenied`）；"无法判定"（租约文件坏）同样不许发
# —— 与 preflight 的三态纪律同源：默认分支绝不能是"放行"。
#
# 显式退出：`RGX_LEASE=off`（单会话/离线自测用；会在日志里说清"租约已关闭"）。
# 租约文件路径见 `rg_lease.py`（`$RGX_LEASE_FILE`，缺省在数据目录，不入库）。


class LeaseDenied(RuntimeError):
    """运动租约拿不到（别人占着 / 无法判定 / 文件坏）⇒ 不许发运动。"""


_LEASE = {"taken": False, "owner": None, "minutes": 60}


def _rg_lease_module():
    """按文件路径加载 `rg_lease.py`（不假设当前工作目录）。"""
    import importlib.util
    import sys

    mod_path = Path(__file__).resolve().with_name("rg_lease.py")
    if "rg_lease" in sys.modules:
        return sys.modules["rg_lease"]
    spec = importlib.util.spec_from_file_location("rg_lease", mod_path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)  # type: ignore[union-attr]
    sys.modules["rg_lease"] = mod
    return mod


def ensure_motion_lease(owner: str | None = None, purpose: str = "channel.run",
                        minutes: int | None = None) -> bool:
    """拿运动租约。返回 True=本次真正认领了；False=已持有/显式关闭。

    **幂等**：同一进程只认领一次（`run()` 会被调很多次）。
    """
    import atexit
    import os

    if (os.environ.get("RGX_LEASE") or "").strip().lower() in ("off", "0", "no"):
        if not _LEASE.get("noted_off"):
            print("note: RGX_LEASE=off => 不取运动租约（只在确认没有别的会话动控制器时用）",
                  flush=True)
            _LEASE["noted_off"] = True
        return False
    if _LEASE["taken"]:
        return False

    lease = _rg_lease_module()
    owner = owner or os.environ.get("RGX_LEASE_OWNER") or "rgx-channel"
    minutes = int(minutes or os.environ.get("RGX_LEASE_MINUTES") or _LEASE["minutes"])
    doc, err = lease.read_lease()
    if err:
        raise LeaseDenied(f"租约文件读不出来（{err}）=> **无法判定**，不许发运动；"
                          f"先人工确认控制器没人在用（改 {lease.LEASE_FILE}）")
    state, why = lease.lease_state(doc)
    if state == "held":
        raise LeaseDenied(f"控制器被别的会话占着：{why} => 不许发运动。"
                          "确认对方已收工后 `python scripts/rg_lease.py status` 再看；"
                          "或等租约到期（**到期不等于对方真停了**，接手前要重扫进程）")
    if state == "bad":
        raise LeaseDenied(f"租约状态无法判定：{why} => 不许发运动")
    now = lease._utcnow()
    lease.write_lease({
        "owner": owner,
        "mode": "motion",
        "purpose": purpose,
        "taken_at": lease._iso(now),
        "expires_at": lease._iso(now + __import__("datetime").timedelta(minutes=minutes)),
        "host": __import__("socket").gethostname(),
        "note": "通道层 run() 自动认领（多会话并发协调）；到期视为空闲",
    })
    _LEASE.update(taken=True, owner=owner, minutes=minutes)
    atexit.register(release_motion_lease)
    print(f"controller lease: taken by {owner} for {minutes} min（别人此时不能动控制器）",
          flush=True)
    return True


def release_motion_lease() -> None:
    """释放本进程认领的租约（幂等；不是自己认领的就不动）。"""
    if not _LEASE.get("taken"):
        return
    try:
        lease = _rg_lease_module()
        doc, err = lease.read_lease()
        if not err and doc and doc.get("owner") == _LEASE.get("owner"):
            lease.LEASE_FILE.unlink()
            print(f"controller lease: released（{_LEASE.get('owner')}）", flush=True)
    except Exception:  # noqa: BLE001
        pass
    _LEASE["taken"] = False


class McpTransport(Protocol):
    """一次 MCP 工具调用（同步）。返回该工具输出的文本。"""

    def call(self, tool: str, **args) -> str: ...

    def close(self) -> None: ...


class StdioMcpTransport:
    """`roboguide-mcp` 的 stdio 会话（后台线程里跑一个事件循环）。

    为什么是**常驻会话**而不是"每次调用起一个进程"：
    `connect` 之后工位状态（`S["wc"]`）活在服务器进程里；每读一次起一次进程既要
    重连工位（~1-2s）又会丢掉这台工位的连接状态 ⇒ 采集链单站 8~11s 会被拖成 15s+。

    依赖 `mcp` 包（roboguide-mcp 的依赖）。**没有包时构造就报错**，不静默降级到
    "直接读 HTTP" —— 那就又变成一条新的 COM 式耦合，搬迁就白做了。

    ⚠ **超时按 240s 设**（不是随手给个大数）：本机实测 mcp 的 `connect` 在**死壳工位**
    上要 **112.9s** —— 它为控制台 KCL 逐个试 4 个设备登录、每个都要等超时。
    连上之后 `get_pose` 只要 **0.11s**。⇒ 慢的只有 connect 一次，而
    `McpChannel` 会把会话留着（`self._connected`），采集循环里不会再付这笔钱。
    """

    def __init__(self, server_py: str, python: str | None = None,
                 workdir: str | None = None, call_timeout: float = 240.0):
        import asyncio  # noqa: F401  （构造期即检查依赖，缺了就报）
        import queue
        import sys
        import threading

        try:
            from mcp import ClientSession  # noqa: F401
            from mcp.client.stdio import StdioServerParameters  # noqa: F401
        except ImportError as e:  # pragma: no cover - 环境问题
            raise RuntimeError(
                "缺 `mcp` 包 ⇒ 装 roboguide-mcp 的依赖（`pip install mcp`）；"
                f"本实现不降级到直接读 HTTP（那又是一条新的通道耦合）：{e}") from e

        self.server_py = str(server_py)
        self.python = python or sys.executable
        self.workdir = workdir
        self.call_timeout = call_timeout
        self._queue: queue.Queue = queue.Queue()
        self._ready = threading.Event()
        self._error: BaseException | None = None
        self._thread = threading.Thread(target=self._thread_main, name="mcp-stdio", daemon=True)
        self._thread.start()
        if not self._ready.wait(30.0):
            raise RuntimeError("roboguide-mcp 会话 30s 未就绪"
                               + (f"（{self._error}）" if self._error else ""))

    # -- 线程侧 ------------------------------------------------------------
    def _thread_main(self) -> None:
        import asyncio

        try:
            asyncio.run(self._serve())
        except BaseException as e:  # noqa: BLE001
            self._error = e
            self._ready.set()

    async def _serve(self) -> None:
        import asyncio
        from mcp import ClientSession
        from mcp.client.stdio import StdioServerParameters, stdio_client

        params = StdioServerParameters(command=self.python, args=[self.server_py],
                                       cwd=self.workdir)
        async with stdio_client(params) as (read, write):
            async with ClientSession(read, write) as session:
                await session.initialize()
                self._ready.set()
                loop = asyncio.get_running_loop()
                while True:
                    item = await loop.run_in_executor(None, self._queue.get)
                    if item is None:
                        return
                    tool, args, fut = item
                    try:
                        res = await session.call_tool(tool, args)
                        text = "\n".join(getattr(c, "text", "") for c in (res.content or []))
                        if getattr(res, "isError", False):
                            raise RuntimeError(text or f"{tool} 报错")
                        fut.set_result(text)
                    except BaseException as e:  # noqa: BLE001
                        fut.set_exception(e)

    # -- 调用侧 ------------------------------------------------------------
    def call(self, tool: str, **args) -> str:
        import concurrent.futures

        fut: concurrent.futures.Future = concurrent.futures.Future()
        self._queue.put((tool, args, fut))
        return fut.result(timeout=self.call_timeout)

    def close(self) -> None:
        try:
            self._queue.put(None)
        except Exception:  # noqa: BLE001
            pass


def _mcp_pose_fields(pose: dict) -> dict:
    """`get_pose` 的 JSON → 采集数据行的线格式（**键名别改**）。

    三条口径（都是"不许猜"那一类）：
      * 报表没有某个分量就**少给**，不补 0；
      * cfg 取不到 ⇒ `None` + `_err`（rgx `selrate` 对缺 turn 的行是硬拒收，
        所以宁可空着，也不能填 `N U T` 这种占位串）；
      * `xyzwpr_f2` 是**报表口径（两位小数）** ⇒ 精度说明挂在 `_precision` 上，
        谁要拿它当 FK 输入得先看见这句话。
    """
    out: dict = {}
    out["j_deg"] = [float(v) for v in (pose.get("j_deg") or [])]
    if len(out["j_deg"]) != 6:
        out["j_deg_err"] = f"关节只读到 {len(out['j_deg'])} 个（不补 0）"
    cfg = pose.get("cfg")
    uf = pose.get("user_frame") or {}
    world = pose.get("world") or {}
    out["xyzwpr_f2"] = [float(v) for v in (uf.get("xyz") or [])] or None
    out["xyzwpr_f2_config"] = cfg
    out["xyzwpr_f6"] = [float(v) for v in (world.get("xyz") or [])] or None
    out["xyzwpr_f6_config"] = world.get("cfg") or cfg
    if cfg is None:
        out["xyzwpr_f2_err"] = ("cfg 读不到（cfg_state=" + str(pose.get("cfg_state"))
                               + "）⇒ 这行不能喂 selrate")
    fx: dict = {}
    if uf.get("frame") is not None:
        fx["group.UFrameNum"] = int(uf["frame"])
    if uf.get("tool") is not None:
        fx["group.UToolNum"] = int(uf["tool"])
    out["frame_ctx"] = fx or None
    out["_source"] = pose.get("source")
    out["_cfg_state"] = pose.get("cfg_state")
    out["_precision"] = {"j_deg": pose.get("j_precision_deg"), "xyzwpr": 0.01,
                         "note": "报表两位小数；FK 用 j_deg，别用 xyzwpr"}
    out["_generated"] = pose.get("generated")
    out["_atomic"] = pose.get("atomic")
    return out



def mcp_repo_dir() -> Path:
    """`roboguide-mcp` 仓位置：env > 扫已知位，**不写死某台机器的用户目录**。

    同病口径（2026-12-05 W5 横扫）：`rg_lease._default_workcells` /
    `kin_calib_sample` 已修过「硬编码 Eric Jia 路径换机即坏」，这里是同款。
    顺序：`RGX_MCP_REPO`（仓根）> `RGX_MCP_SERVER`（server.py 路径，取其父目录）
    > D:/roboguide-mcp 两处 > C:/Users/*/roboguide-mcp。
    """
    import os
    env = os.environ.get("RGX_MCP_REPO")
    if env:
        return Path(env)
    srv = os.environ.get("RGX_MCP_SERVER")
    if srv:
        return Path(srv).resolve().parent
    cands = [Path(r"D:\roboguide-mcp"), Path(r"D:\roboguide-mcp\roboguide-mcp-t01")]
    users = Path(r"C:\Users")
    if users.is_dir():
        cands += sorted(p / "roboguide-mcp" for p in users.iterdir() if p.is_dir())
    for c in cands:
        if (c / "server.py").is_file():
            return c
    return Path(r"D:\roboguide-mcp")


def default_mcp_server() -> Path:
    """`server.py` 的默认位置（`mcp_repo_dir` / `RGX_MCP_SERVER`）。"""
    return mcp_repo_dir() / "server.py"


class McpChannel:
    """通道层的 `roboguide-mcp` 实现（四个动作 + 两个可选能力）。

    用法::

        ch = McpChannel(workcell="RGX330L_HT01")          # transport 缺省 = stdio 起 server.py
        ch.connect()
        row = ch.readback()                               # 字段口径与 ComChannel 一致
        ch.close()

    测试时可注入假 transport：`McpChannel(transport=my_fake)`（只要实现
    `call(tool, **args) -> str`）。
    """

    #: roboguide-mcp 的 server.py 默认位置：走 `default_mcp_server()`（env+扫已知位）。
    #: 属性保留给老调用方；值是**发现结果**，不再写死任何机器的用户目录。
    DEFAULT_SERVER = None  # 运行时由 default_mcp_server() 发现（见 __init__）

    def __init__(self, transport: McpTransport | None = None, workcell: str | None = None,
                 server_py: str | None = None, call_timeout: float = 240.0):
        import os

        self._t = transport
        self._workcell = workcell
        self._call_timeout = call_timeout
        self._server_py = (server_py or os.environ.get("RGX_MCP_SERVER")
                           or str(default_mcp_server()))
        self._connected = False
        self.kcl_unlocked = False

    # -- 传输 --------------------------------------------------------------
    def transport(self) -> McpTransport:
        if self._t is None:
            import os
            self._t = StdioMcpTransport(self._server_py,
                                        workdir=os.path.dirname(self._server_py),
                                        call_timeout=self._call_timeout)
        return self._t

    def _call(self, tool: str, **args) -> str:
        return self.transport().call(tool, **args)

    # -- connect -----------------------------------------------------------
    def connect(self):
        """建会话（`connect(workcell_name)`）。返回本通道自己（和 COM 侧一致的用法）。"""
        if self._connected:
            return self
        name = self._workcell
        if not name:
            raise RuntimeError("McpChannel 需要 workcell 名（mcp 的 connect 是按名字连的）")
        self._call("connect", workcell_name=name)
        self._connected = True
        return self

    def is_connected(self) -> bool:
        """能不能读（一次试探读；mcp 没有 `IsConnected` 这种属性）。"""
        try:
            self.readback()
            return True
        except Exception:  # noqa: BLE001
            return False

    # -- readback ----------------------------------------------------------
    def readback(self) -> dict:
        """读一次位姿（字段口径见 [`Channel.readback`]，映射见 [`_mcp_pose_fields`]）。

        ⚠ 与 COM 的**精度差异**写在返回值的 `_precision` 里：
        关节角来自 RPC（高精度），直角坐标来自报表（**两位小数**）。

        ✅ **`CURPOS.DG` 的原子性已实测**（2026-12-01，本机 RGX330L_HT01，静止时）：
        拿**报表里的关节**算 FK（等效模型，本机 330L 真源口径）与**同一份报表里的 XYZ** 比：
        **worst 0.0047mm ≤ 0.05mm** ⇒ **`CURPOS.DG` 是「同一瞬间」的快照** ⇒
        编排层**不需要**为它连读两次。
        ⚠ 这条**只在本工位/本机型实测过**；别的工位若拿到同一份报表，
        可用 `scripts/t01_channel_dynamic.py` 的原子性判据复跑一次。
        ⚠ 另注：mcp 服务端 `get_pose` 仍把 `atomic` 字段报成 `unverified`
        （**故意保守**：它是逐工位的，不该由 rgx 侧代答）。
        """
        import json

        self.connect()
        pose = json.loads(self._call("get_pose"))
        return _mcp_pose_fields(pose)

    # -- run ---------------------------------------------------------------
    def run(self, prog_name: str, prev_prog: str | None = None,
            run_name: str | None = None) -> list[str]:
        """摆一个姿态。KCL 六步与 [`ComChannel.run`] 逐条对应，只是改走 mcp 的 `run_kcl`。

        ✅ **已做运动验证**（2026-12-01/02，**两条线各做了一遍**，结论一致）：
        * **hp 线**（`scripts/t01_dynamic_parity.py`）：5 姿过 COM 与 mcp 两通道，4/5 `arrived`
          （偏差 ≤2.7e-4°），`abort` 清挂尸、下一站无 `PROG-040`。
        * **我方**（`scripts/t01_channel_dynamic.py`，本机 `RGX330L_HT01`）：6 站
          （回零位 + J3 单轴 + J5=90° 腕部大角 + J4=171.91/J2∧J3 组合 +
          J2=60.05/J3=−43.08 + J4=−124.88/J2=45.93）**全部到位**（关节回读逐轴 ≤0.005°），
          且**同一瞬间** COM 与 mcp 逐点比：关节差 **≤2.7e-4°**、位置差 **≤0.0049mm**、
          `cfg` 字符串**全一致**。落卷：handoff 2026-12-02 §一。

        ⚠ **前置条件（两边实测一致，本工位）**：
        * 控制台 KCL 是**死壳**（`$TEL_LIST` 无可用设备）⇒ 执行类只能走 **HTTP KCL 兜底**
          ⇒ 必须先 `unlock_http_kcl()`（它清 `[HTTPKCL] CMDS` 审查表）；
        * **必须先 `connect()`**（2026-12-01 实录的真 bug，本仓已修）：否则服务端 `_conn()` 抛
          「尚未连接」⇒ `UnexpectedToolError` ⇒ **执行类没解锁 ⇒ 机器人纹丝不动**，
          而两通道读侧对比**仍然全绿** ⇒ **一份漂亮的假绿**；
        * `run()` **自带** `ABORT <目标>` / `ABORT <注册名>` / `RESET` ⇒ 上一站的残留会被顺手清掉
          ⇒ 实测**下一站不会**出现 `PROG-040`（**负对照也复现不出** ⇒ 本工位当前配置下
          **没有残留源** ⇒ ⚠ 这不等于「残留机制不存在」，别据此删掉 `release_program` 的 ABORT）。
        """
        ensure_motion_lease(purpose=f"McpChannel.run({prog_name})")
        # ⚠ **必须先 connect()**：mcp 服务的每个工具都要求「已连接」的会话状态，
        # 而 `run()` 可能是一个进程的**第一次调用** ⇒ 不连就发 ⇒ 服务端抛
        # 「尚未连接：先调 connect(workcell_name)」⇒ 表现为 `UnexpectedToolError`
        # （2026-12-01 实录：`unprotect_http_kcl` 栽在这上面，整个 T-01 第一轮全是假绿）。
        self.connect()
        log: list[str] = []
        reg = _tp_registered_name(run_name or prog_name)
        cmds = [f"ABORT {prog_name}"]
        if prev_prog and prev_prog != prog_name:
            cmds.append(f"ABORT {prev_prog}")
            # ⚠ 必须与 ComChannel.run 同步（2026-12-01 实录）：prev 要补**注册名**形态，
            # 文件名 ABORT 恒 "Task is not found" 静默无效 ⇒ 上一站 PAUSED@MOVE 挂尸杀不掉
            # ⇒ 下一站 MOVE 恒 "PROG-040 Already locked"（整批连坐）。
            ptp = _tp_registered_name(prev_prog)
            if ptp != prev_prog:
                cmds.append(f"ABORT {ptp}")
        cmds.append(f"ABORT {reg}")
        pc_file = prog_name.lower()
        cmds += [f"DELETE FILE MD:{pc_file}.pc",
                 f"COPY UD1:{pc_file}.pc MD: OVERWRITE",
                 "RESET",
                 "SET VAR $RMT_MASTER=1"]
        for cmd in cmds:
            try:
                out = self._call("run_kcl", command=cmd)
                log.append(f"KCL {cmd!r} ok {out.strip()[:40]}".rstrip())
            except Exception as e:  # noqa: BLE001
                msg = str(e)
                if "审查" in msg or "protect" in msg.lower():
                    msg += ("\n  ⇒ 执行类命令被控制器审查：先调 mcp 的 unprotect_http_kcl()"
                            "（或本通道的 unlock_http_kcl()），再重试；"
                            "它清的是 [HTTPKCL] CMDS，可 restore 复原")
                log.append(f"KCL {cmd!r} note {msg[:120]}")
        time.sleep(3.0)                   # ← COPY 后等一拍（1.5s 实测不够，与 COM 侧同一结论）
        try:
            out = self._call("run_kcl", command=f"RUN {reg}")
            log.append(f"RUN {reg} fired {out.strip()[:40]}".rstrip())
        except Exception as e:  # noqa: BLE001
            log.append(f"RUN {prog_name} FAIL {str(e)[:80]}")
        return log

    # -- abort -------------------------------------------------------------
    def abort(self, names: list[str]) -> int:
        """按注册名 ABORT（与 COM 侧同口径：异常不抛，只数成功条数）。"""
        if not names:
            return 0
        ensure_motion_lease(purpose="McpChannel.abort")
        self.connect()
        n = 0
        for name in dict.fromkeys(names):
            try:
                self._call("run_kcl", command=f"ABORT {name}")
                n += 1
            except Exception:  # noqa: BLE001
                pass
        return n

    # -- 可选能力 ----------------------------------------------------------
    def reset(self, times: int = 2) -> bool:
        """清错误态（非协议动作，见协议里的说明；`times=2` 与 COM 侧同一实测结论）。"""
        self.connect()
        ok = True
        for _ in range(times):
            try:
                self._call("reset_faults")
            except Exception as e:  # noqa: BLE001
                ok = False
                print(f"mcp reset_faults ERR {str(e)[:80]}", flush=True)
        time.sleep(0.5)
        return ok

    def unlock_http_kcl(self) -> str:
        """解锁 HTTP KCL 执行类命令（= mcp 的 `unprotect_http_kcl`）。

        ⚠ 这是**改控制器状态**的动作（清 `[HTTPKCL] CMDS` 审查表），所以**不自动做**：
        由编排层显式调用并记录日志。mcp 侧可 `unprotect_http_kcl(restore=True)` 复原。

        ⚠ **必须先 `connect()`**（2026-12-01 实录的真 bug）：mcp 服务的工具要求
        「已连接」的会话状态；`unlock_http_kcl()` 若作为进程第一次调用就会抛
        `UnexpectedToolError` ⇒ **执行类没解锁 ⇒ `RUN`/`ABORT` 全被拒 ⇒ 机器人不动**
        ⇒ 而读侧对比仍然「全绿」⇒ **一份漂亮的假绿**。
        """
        self.connect()
        out = self._call("unprotect_http_kcl")
        self.kcl_unlocked = True
        return out

    # -- close -------------------------------------------------------------
    def close(self) -> None:
        if self._t is not None:
            try:
                self._t.close()
            except Exception:  # noqa: BLE001
                pass
            self._t = None
        self._connected = False
