#!/usr/bin/env python3
"""T-01 采集链动态对拍：COM vs mcp 两通道 + abort 残留 + CURPOS.DG 原子性。

三条判据（缺一不可，见 `docs/pending-todos.md` T-01）：

① **执行侧能动**：`McpChannel.run()` 发 KCL ⇒ 机器人到位（关节回读逐轴 ≤0.005°）
   ⇒ 静止后 COM 与 mcp **各读一次**，逐点比
   `j_deg`（≤0.01°）、位置（≤0.05mm）、`cfg` 字符串（完全一致）。
② **abort 不残留**：释放后下一站**不得**出现 `PROG-040 Already locked by other task`
   / `INTP-313 Motion statement failed`。
   ⚠ 判据要有**负对照**：不释放就跑下一站 ⇒ 必须**能复现** PROG-040。
   只有「正对照绿」而没有「负对照红」，等于没测（这正是本仓反复踩的坑：
   「计数器为 0」不等于「没有问题」）。
③ **CURPOS.DG 原子性**：静止时用 `rgx kin fk --equiv` 从**报表里的关节**算位姿，
   与**同一份报表里的 XYZ** 比：差 ≤0.05mm ⇒「同一瞬间」；
   否则 ⇒「非原子，编排层必须连读两次」。
   **两种结论都要写进 docstring**（现在 mcp 侧写的是 `atomic: unverified`）。

⚠ **为什么必须现在做**：跨仓欠账的最后 1 件。不验就切通道层 ＝ 把六个坑重踩一遍。
读半边此前已验（COM+mcp 并行读：关节 1.2e-5°、cfg 一致）；**执行半边只有代码，从没让机器人动过**。

⚠ **前置条件**（本工位实测，2026-12-01）：
  * 控制台 KCL 是**死壳**（`$TEL_LIST` 无可用设备）⇒ 执行类只能走 **HTTP KCL 兜底**
    ⇒ 必须先 `unprotect_http_kcl()`（= `McpChannel.unlock_http_kcl()`）；
  * 每个程序跑完**停在 PAUSED**（MOVE 那行）⇒ 运动组一直被占 ⇒ 下一站必 PROG-040
    ⇒ **每站到位后必须 ABORT 释放**；
  * 运动动作要**独占控制器** ⇒ 走 `calib_channel.ensure_motion_lease()` 闸门。

用法：
    python scripts/t01_channel_dynamic.py --workcell RGX330L_HT01 \
        --equiv-model D:/roboguide-rust-data/kin_calib/model_m900ib330l_t07.json \
        --rgx-bin /path/to/rgx --out D:/.../t01_report.json
"""
from __future__ import annotations

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

# ── 判据常量（都写出来，不埋在代码里）────────────────────────────────────
JOINT_TOL_DEG = 0.01        # ① 两通道关节差
POS_TOL_MM = 0.05           # ① 两通道位置差
CFG_MUST_MATCH = True       # ① cfg 字符串必须完全一致
ARRIVE_TOL_DEG = 0.005      # 到位判据：逐轴关节差（与采集脚本同口径）
SETTLE_TOL_DEG = 2e-4       # 静止判据：连续两帧逐轴差
ATOMIC_TOL_MM = 0.05        # ③ FK(报表关节) vs 报表 XYZ
ARRIVE_TIMEOUT_S = 45.0
SETTLE_TIMEOUT_S = 6.0
RELEASE_TIMEOUT_S = 8.0

#: 测试姿态：全部取自 `bulk330l_all.jsonl` 里 **arrived=true** 的历史安全点
#: （⇒ 不会撞限位），覆盖 T-01 要求的「腕部大角 + J2/J3 组合」。
POSES: list[dict] = [
    {"id": "t01home", "j_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
     "why": "回零位（起点确定 ⇒ 后面几站的失败不会被误归因）"},
    {"id": "t01p1", "j_deg": [0.0, 0.0, 30.0, 0.0, 0.0, 0.0],
     "why": "J3 单轴（J3 区段基准）"},
    {"id": "t01p2", "j_deg": [0.0, 0.0, 0.0, 0.0, 90.0, 0.0],
     "why": "腕部大角（J5 = 90°）"},
    {"id": "t01p3", "j_deg": [140.32, -4.23, -35.34, 171.91, -52.07, 63.41],
     "why": "腕部大角（J4=171.91）+ J2/J3 组合"},
    {"id": "t01p4", "j_deg": [-62.59, 45.93, 8.15, -124.88, 76.23, 63.9],
     "why": "J2/J3 组合（J2=45.93）+ 腕部大角（J4=-124.88）"},
    {"id": "t01p5", "j_deg": [-114.26, 60.05, -43.08, 98.64, -56.48, 56.84],
     "why": "J2/J3 都大（J2=60.05, J3=-43.08）+ 腕部大角（J4=98.64）"},
]

#: FANUC TP 程序的 .KL 模板（**不要加 WRITE**）：
#: 控制台是死壳 ⇒ WRITE 会把程序卡在 PAUSED ⇒ 占住运动组 ⇒ 后续每站 INTP-313+PROG-040。
TEMPLATE = """PROGRAM {prog}
%COMMENT = 'T-01 channel dynamic check {name}'
%NOBUSYLAMP
%NOLOCKGROUP
%NOPAUSE = COMMAND + TPENABLE + ERROR
%NOABORT = ERROR + COMMAND
%ENVIRONMENT uif
VAR
  jp : JOINTPOS
  ra : ARRAY[9] OF REAL
  st : INTEGER
BEGIN
  jp = CURJPOS(0, 0)
  CNV_JPOS_REL(jp, ra, st)
  ra[1] = {j1}
  ra[2] = {j2}
  ra[3] = {j3}
  ra[4] = {j4}
  ra[5] = {j5}
  ra[6] = {j6}
  CNV_REL_JPOS(ra, jp, st)
  MOVE TO jp
END {prog}
"""


def tp_registered_name(name: str) -> str:
    """历史回退注册名：去下划线 + 大写 + 截 12（团队约定；#276 已证伪「不允许下划线」）。"""
    return name.upper().replace("_", "")[:12]


def find_ktrans() -> Path:
    """ktrans 路径**不写死**（换机/换装路径就废掉整条采集链）。"""
    env = os.environ.get("RGX_KTRANS")
    if env:
        return Path(env)
    for cand in (
        r"D:\program\fanuc roboguide\WinOLPC\bin\ktrans.exe",
        r"D:\program\roboguide\WinOLPC\bin\ktrans.exe",
        r"C:\Program Files\FANUC\Roboguide\WinOLPC\bin\ktrans.exe",
    ):
        p = Path(cand)
        if p.exists():
            return p
    for root in (Path("D:/program"), Path("C:/Program Files/FANUC")):
        if root.exists():
            for p in root.glob("**/WinOLPC/bin/ktrans.exe"):
                return p
    raise FileNotFoundError("找不到 ktrans.exe（设 RGX_KTRANS 或装 ROBOGUIDE）")


def http_prgstate(host: str, port: int, timeout: float = 8.0) -> str:
    """读 `GET /MD/PRGSTATE.DG` 并剥掉网页外壳（端口按工位动态分配 ⇒ 从 services.txt 取）。"""
    url = f"http://{host}:{port}/MD/PRGSTATE.DG"
    req = urllib.request.Request(url, headers={"User-Agent": "rgx-kin"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        body = r.read().decode("latin-1", "replace")
    body = re.sub(r"(?s)<script.*?</script>|<style.*?</style>", " ", body)
    return re.sub(r"<[^>]+>", " ", body)


def active_tasks(body: str) -> list[str]:
    """PRGSTATE 里**占着运动组**的任务名（即 PAUSED / RUNNING 的非内置任务）。

    ⚠ **格式实测（2026-12-01，RGX330L_HT01）**：
        `1        T01P1 status = ABORTED`
        `6      ATSHELL RUNNING @ 1069 in ATSHELL of ATSHELL`
    ⇒ 结束态写的是 **`status = ABORTED`**（**没有 "PAUSED" 字样**）⇒
    「结束态任务」不占运动组 ⇒ **不该**被算成活跃任务。
    ⇒ 只有 `PAUSED` / `RUNNING` 才占运动组（这才是要清扫的对象）。
    """
    builtin = {"USR_EVT2", "PSCOLD", "SYRSRUTL", "ATSHELL", "SWIMSET", "SYSTEM",
               "SWAXTSK1", "SGUIFTSK"}
    pat = r"\b([A-Za-z][A-Za-z0-9_]{1,15})\s+(PAUSED|RUNNING)\b"
    return [m.group(1).upper() for m in re.finditer(pat, body) if m.group(1).upper() not in builtin]


def task_states(body: str) -> list[tuple[str, str]]:
    """PRGSTATE 的**全部**任务与状态 ⇒ `[(任务名, 状态)]`（含内置、含结束态）。

    为什么要有它：「活跃任务 = 0」可能是**真的没有**，也可能是**没解析出来**
    ⇒ 必须能报出**每个任务的状态**才能区分（本仓反复踩的坑）。
    """
    out: list[tuple[str, str]] = []
    started = False
    for raw in body.splitlines():
        s = raw.strip()
        if s.startswith("TASK STATES"):
            started = True
            continue
        if not started or not s or "History Data" in s or s.startswith("Routine depth"):
            continue
        m = re.match(r"^\d+\s+([A-Za-z][A-Za-z0-9_]*)\s+(?:status\s*=\s*)?([A-Z]+)", s)
        if m:
            out.append((m.group(1).upper(), m.group(2)))
    return out


def max_abs_diff(a, b) -> float:
    if not a or not b:
        return float("inf")
    n = min(len(a), len(b))
    if n == 0:
        return float("inf")
    return max(abs(float(a[i]) - float(b[i])) for i in range(n))


def pos_diff_mm(p1, p2) -> float:
    if not p1 or not p2:
        return float("inf")
    return max(abs(float(p1[i]) - float(p2[i])) for i in range(3))


class Runner:
    """T-01 的执行器：两条通道 + TP 程序准备 + 到位/静止/释放的判定。"""

    def __init__(self, workcell: str, build_dir: Path, rgx_bin: str, equiv_model: str,
                 lease_owner: str = "rgx-channel", lease_minutes: int = 60,
                 rgx_wsl_bin: str = "", rgx_wsl_model: str = ""):
        from calib_channel import ComChannel, McpChannel, ensure_motion_lease

        self.workcell = workcell
        self.build_dir = build_dir
        self.rgx_bin = rgx_bin
        self.rgx_wsl_bin = rgx_wsl_bin
        self.rgx_wsl_model = rgx_wsl_model
        self.equiv_model = equiv_model
        # 独占闸门：整段测试都在 motion 租约内（run/abort 各自也会再查一次）。
        # ⚠ owner 要**显式给**：默认是 "rgx-channel"，租约文件里看不出是谁
        # ⇒ 别的会话没法判断「是不是自己人」而停下来。
        ensure_motion_lease(owner=lease_owner, purpose="T-01 采集链动态对拍",
                            minutes=lease_minutes)
        self.com = ComChannel()
        self.mcp = McpChannel(workcell=workcell, call_timeout=300.0)
        self.web_port = 80
        self.robot_dir: Path | None = None
        #: FK 失败时的**原因**（不许静默返回 None ⇒ 那是哑数）
        self.fk_last_error: str | None = None

    # -- 执行类解锁（必须**验证**，不信工具自报）----------------------------
    def unlock_execution(self) -> dict:
        """解锁执行类命令，并**独立复核**审查表真的空了。

        ⚠ **为什么必须复核**（2026-12-01 本机实录）：`unprotect_http_kcl` 这个 mcp
        工具在首次调用时抛了 `UnexpectedToolError`，而**工具自报的 OK 更不能信** ——
        实录：工具报错后 6 站 `RUN` 全部回 `krlerr5 ERROR: Protected KCL command`
        ⇒ **机器人根本没动**，但读侧对比仍然「全绿」（两条通道读的是同一个没动的姿态）
        ⇒ **一个不看 KCL 日志的判据脚本会给出「6/6 通过」的假绿**。
        ⇒ 所以：① 解锁后**直接读** `[HTTPKCL]CMDS[]` 复核；② 第一站若没到位就**立即停**。
        """
        out: dict = {"tool": None, "tool_err": None, "still_protected": None,
                     "verified": False, "verify_err": None}
        try:
            out["tool"] = str(self.mcp.unlock_http_kcl())[:300]
        except Exception as e:  # noqa: BLE001
            out["tool_err"] = f"{type(e).__name__}: {str(e)[:200]}"
        # 独立复核（不经 mcp 工具）：直接读审查表
        try:
            sys.path.insert(0, os.environ.get("RGX_MCP_DIR", r"C:\Users\Eric Jia\roboguide-mcp"))
            import rg_core as rg

            wc = rg.find_workcell(self.workcell)
            hk = rg.HttpKcl(port=wc.services.web, host="127.0.0.1")
            left = [v for v in hk.protected_commands(workcell=wc) if v]
            out["still_protected"] = left
            out["verified"] = not left
            if not left:
                # 兜底：工具失败时**自己清**（纯 HTTP，不依赖工具）
                for i, val in enumerate(hk.protected_commands(workcell=wc), start=1):
                    if val:
                        hk.run(f"set var [HTTPKCL]CMDS[{i}]=''")
                left = [v for v in hk.protected_commands(workcell=wc) if v]
                out["still_protected"] = left
                out["verified"] = not left
        except Exception as e:  # noqa: BLE001
            out["verify_err"] = f"{type(e).__name__}: {str(e)[:160]}"
        return out

    # -- 工位信息 ----------------------------------------------------------
    def bind_workcell(self) -> None:
        """从 roboguide-mcp 取工位路径与 Web 端口（不写死端口）。"""
        sys.path.insert(0, os.environ.get("RGX_MCP_DIR", r"C:\Users\Eric Jia\roboguide-mcp"))
        import rg_core as rg

        wc = rg.find_workcell(self.workcell)
        if not wc.is_running():
            raise RuntimeError(f"工位 {self.workcell} 未在运行 ⇒ 先起工位")
        self.robot_dir = Path(wc.robot_dir)
        self.web_port = int(wc.services.ports.get("Web Server", 80))

    # -- TP 程序 -----------------------------------------------------------
    def prepare_tp(self) -> list[str]:
        """生成 + 编译 .pc + 拷进工位 UD1。返回每个姿态的 .pc 基名。"""
        ktrans = find_ktrans()
        self.build_dir.mkdir(parents=True, exist_ok=True)
        names: list[str] = []
        for pose in POSES:
            name = pose["id"]
            prog = tp_registered_name(name)
            j = pose["j_deg"]
            kl = self.build_dir / f"{name}.KL"
            kl.write_text(
                TEMPLATE.format(name=name, prog=prog,
                                j1=f"{j[0]:.2f}", j2=f"{j[1]:.2f}", j3=f"{j[2]:.2f}",
                                j4=f"{j[3]:.2f}", j5=f"{j[4]:.2f}", j6=f"{j[5]:.2f}"),
                encoding="ascii")
            r = subprocess.run([str(ktrans), str(kl)], capture_output=True, text=True,
                               encoding="utf-8", errors="replace", timeout=60, cwd=self.build_dir)
            pc = self.build_dir / (name.lower() + ".pc")
            if not (pc.exists() and r.returncode == 0):
                raise RuntimeError(f"ktrans 编译失败 {name}: {r.stdout[-300:]} {r.stderr[-200:]}")
            names.append(pc.name)
        # UD1 = 控制器 `COPY UD1:….pc MD:` 的来源
        ud1 = self.robot_dir / "UD1"
        ud1.mkdir(parents=True, exist_ok=True)
        for n in names:
            shutil.copy2(self.build_dir / n, ud1 / n)
        print(f"[tp] 编译并暂存 {len(names)} 个 .pc -> {ud1}", flush=True)
        return names

    # -- 读 ---------------------------------------------------------------
    def read_com(self) -> dict | None:
        try:
            return self.com.readback()
        except Exception as e:  # noqa: BLE001
            print(f"  [com read err] {type(e).__name__}: {str(e)[:120]}", flush=True)
            return None

    def read_mcp(self) -> dict | None:
        try:
            return self.mcp.readback()
        except Exception as e:  # noqa: BLE001
            print(f"  [mcp read err] {type(e).__name__}: {str(e)[:120]}", flush=True)
            return None

    def tasks(self) -> list[str] | None:
        try:
            return active_tasks(http_prgstate("127.0.0.1", self.web_port))
        except Exception:  # noqa: BLE001
            return None

    def task_state_table(self) -> list[list[str]] | None:
        """PRGSTATE 里**每个**任务的状态 ⇒ `[[名, 状态], ...]`（含内置与结束态）。

        为什么要有：「活跃任务 = 0」必须能区分「真的没有」与「没解析出来」
        ⇒ 判据② 的结论必须建立在**看得见的任务表**上。
        """
        try:
            return [list(t) for t in task_states(http_prgstate("127.0.0.1", self.web_port))]
        except Exception:  # noqa: BLE001
            return None

    # -- 控制器日志（残留证据）--------------------------------------------
    def log_delta(self, since: int) -> str:
        """读控制器 `logfile.txt` 的新增部分（字节偏移量取增量）。

        ⚠ 日志是**全工位共享**的 ⇒ 只能读「本次尝试之后新增的部分」。
        PROG-040 / INTP-313 这类**运行时错误在 HTTP KCL 的响应里不一定出现**
        （响应可能只是 `krlerr5` 或干脆成功）⇒ 必须回日志取证据。
        """
        if self.robot_dir is None:
            return ""
        p = self.robot_dir / "logfile.txt"
        try:
            size = p.stat().st_size
            if size < since:
                since = 0
            with p.open("rb") as f:
                f.seek(since)
                return f.read(400_000).decode("utf-8", "replace")
        except OSError:
            return ""

    def log_size(self) -> int:
        if self.robot_dir is None:
            return 0
        p = self.robot_dir / "logfile.txt"
        try:
            return p.stat().st_size
        except OSError:
            return 0

    # -- 到位 / 静止 / 释放 --------------------------------------------------
    def wait_arrived(self, target: list[float]) -> tuple[bool, dict | None]:
        """等到「关节回读逐轴 ≤ARRIVE_TOL_DEG」。

        ⚠ **到位后还要等静止**才取最终读数：一次 readback 里关节先读、笛卡尔后读
        ⇒ 机器人还在微动时两者来自不同时刻 ⇒ 位置残差假大
        （本机实测：0.003° × 2100mm 半径 = 0.11mm，直接顶穿 0.05mm 门）。
        """
        t0 = time.time()
        rb = None
        while time.time() - t0 < ARRIVE_TIMEOUT_S:
            rb = self.read_mcp()
            if rb and rb.get("j_deg") and len(rb["j_deg"]) == 6:
                if max_abs_diff(rb["j_deg"], target) <= ARRIVE_TOL_DEG:
                    return True, self.wait_settled()
            time.sleep(1.0)
        return False, rb

    def wait_settled(self) -> dict | None:
        """连续两帧回读逐轴差 ≤SETTLE_TOL_DEG（已静止）才返回。"""
        t0 = time.time()
        prev = None
        while time.time() - t0 < SETTLE_TIMEOUT_S:
            time.sleep(0.25)
            cur = self.read_mcp()
            j = (cur or {}).get("j_deg")
            if j and len(j) == 6:
                if prev is not None and max_abs_diff(j, prev) <= SETTLE_TOL_DEG:
                    return cur
                prev = j
        return None

    def release(self, reg: str) -> dict:
        """ABORT 释放运动组，并等它真的从 PRGSTATE 消失。"""
        out: dict = {"reg": reg, "aborted": 0, "cleared": False, "tasks_after": None}
        try:
            out["aborted"] = self.mcp.abort([reg])
        except Exception as e:  # noqa: BLE001
            out["abort_err"] = f"{type(e).__name__}: {str(e)[:120]}"
        t0 = time.time()
        while time.time() - t0 < RELEASE_TIMEOUT_S:
            tasks = self.tasks()
            out["tasks_after"] = tasks
            if tasks is not None and not any(t.upper() == reg.upper() for t in tasks):
                out["cleared"] = True
                break
            time.sleep(0.3)
        return out

    # -- ③ 原子性 ---------------------------------------------------------
    def atomicity(self) -> dict:
        """CURPOS.DG 是不是「同一瞬间」的快照。

        判据：静止时 FK(**报表里的关节**) 与 **同一份报表里的 XYZ** 比。
        用**等效模型**（本机 330L 的真源口径，FK 复现真机到 0.014mm），
        **不用厂商 def 链**（它是 CAD 摆放、不是运动学真源 ⇒ 差到米级）。
        """
        out: dict = {"model": self.equiv_model, "samples": []}
        for _ in range(3):
            rb = self.read_mcp()
            if not rb or not rb.get("j_deg") or len(rb["j_deg"]) != 6:
                out["error"] = "读不到 mcp 位姿"
                return out
            xyz = rb.get("xyzwpr_f2")
            if not xyz:
                out["error"] = "报表没有 xyzwpr_f2"
                return out
            fk = self.fk(rb["j_deg"])
            if fk is None:
                out["error"] = f"FK 失败：{self.fk_last_error}"
                return out
            d = pos_diff_mm(xyz[:3], fk[:3])
            out["samples"].append({
                "j_deg": rb["j_deg"], "report_xyz": xyz[:3], "fk_xyz": fk[:3],
                "diff_mm": d, "source": rb.get("_source"), "generated": rb.get("_generated"),
                "atomic_flag": rb.get("_atomic"),
            })
            time.sleep(0.5)
        worst = max(s["diff_mm"] for s in out["samples"])
        out["worst_mm"] = worst
        out["atomic"] = worst <= ATOMIC_TOL_MM
        out["verdict"] = ("原子（同一瞬间的快照）" if out["atomic"]
                          else "非原子（编排层必须连读两次）")
        return out

    def fk(self, joints: list[float]) -> list[float] | None:
        """`rgx kin fk --equiv` ⇒ TCP XYZ。

        ⚠ **不在本脚本里重写前向链**（两份实现 = 「拟合说 0.05mm、门禁说 0.104mm」
        可以同时成立）。本机的 rgx 是 **WSL 里的 Linux ELF** ⇒ Windows 侧只能
        经 `wsl.exe` 调它。
        """
        args = ["kin", "fk", "--equiv", self.equiv_model,
                "--j", ",".join(str(v) for v in joints), "--json"]
        if self.rgx_wsl_bin:
            cmd = ["wsl.exe", "-e", "bash", "-c",
                   " ".join([self.rgx_wsl_bin] + [self._wsl_path(a) for a in args])]
        elif self.rgx_bin and Path(self.rgx_bin).exists():
            cmd = [self.rgx_bin] + args
        else:
            return None
        try:
            # ⚠ **必须显式 encoding="utf-8"**：`text=True` 会用**系统 locale 编码**
            # （本机 Windows 是 GBK）⇒ rgx 输出里含 UTF-8 中文（模型 note）
            # ⇒ UnicodeDecodeError ⇒ stdout 变 None ⇒ 静默当成「FK 不可用」。
            # （2026-12-01 实录：这就是原子性判据一直报 `worst=None` 的原因。）
            #
            # ⚠ **必须 MSYS_NO_PATHCONV=1**：从 **Git Bash** 起的进程会把参数里的
            # `/home/...` 改写成 `C:/Program Files/Git/home/...` ⇒ bash 报
            # `C:/Program: No such file`（rc=127）⇒ FK 静默失败。
            # 这正是 `docs/agent-sop.md` §八.3 记的那个坑。
            env = dict(os.environ)
            env["MSYS_NO_PATHCONV"] = "1"
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=90,
                               encoding="utf-8", errors="replace", env=env)
        except Exception as e:  # noqa: BLE001
            self.fk_last_error = f"{type(e).__name__}: {str(e)[:200]}"
            return None
        if r.returncode != 0:
            self.fk_last_error = f"rc={r.returncode} stderr={str(r.stderr)[:200]}"
            return None
        try:
            d = json.loads(r.stdout)
        except json.JSONDecodeError as e:
            self.fk_last_error = f"JSON 解析失败: {e}（stdout 头 {str(r.stdout)[:120]}）"
            return None
        tcp = d.get("tcp") or {}
        if not tcp:
            self.fk_last_error = f"输出里没有 tcp（stdout 头 {str(r.stdout)[:120]}）"
            return None
        self.fk_last_error = None
        return [float(tcp.get("x", 0.0)), float(tcp.get("y", 0.0)), float(tcp.get("z", 0.0))]

    @staticmethod
    def _wsl_path(p: str) -> str:
        """Windows 路径 → WSL 路径（`D:/x` → `/mnt/d/x`）。"""
        if len(p) > 2 and p[1] == ":" and p[2] in "/\\":
            return f"/mnt/{p[0].lower()}/{p[3:].replace(chr(92), '/')}"
        return p


def compare_pair(com_rb: dict, mcp_rb: dict) -> dict:
    """① 两通道逐点比。"""
    dj = max_abs_diff(com_rb.get("j_deg"), mcp_rb.get("j_deg"))
    dp = pos_diff_mm(com_rb.get("xyzwpr_f2"), mcp_rb.get("xyzwpr_f2"))
    cfg_c = com_rb.get("xyzwpr_f2_config")
    cfg_m = mcp_rb.get("xyzwpr_f2_config")
    ok_j = dj <= JOINT_TOL_DEG
    ok_p = dp <= POS_TOL_MM
    ok_c = (cfg_c == cfg_m) if CFG_MUST_MATCH else True
    return {
        "joint_diff_deg": dj, "joint_ok": ok_j,
        "pos_diff_mm": dp, "pos_ok": ok_p,
        "cfg_com": cfg_c, "cfg_mcp": cfg_m, "cfg_ok": ok_c,
        "com_j": com_rb.get("j_deg"), "mcp_j": mcp_rb.get("j_deg"),
        "com_xyz": (com_rb.get("xyzwpr_f2") or [])[:3],
        "mcp_xyz": (mcp_rb.get("xyzwpr_f2") or [])[:3],
        "all_ok": ok_j and ok_p and ok_c,
    }


def residue_in(log: list[str] | str) -> dict:
    """② 从 KCL 日志里找「残留」征兆。"""
    blob = "\n".join(log) if isinstance(log, list) else log
    hits = [pat for pat in ("PROG-040", "INTP-313", "MCTL-001", "Already locked")
            if pat in blob]
    return {"hits": hits, "clean": not hits}


def _dump(report: dict, out_path: str) -> None:
    """把报告落盘（异常路径也要落 ⇒ 不许「跑了一半没记录」）。"""
    p = Path(out_path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"报告：{p}", flush=True)


def main() -> int:
    from calib_channel import release_motion_lease

    try:
        return _main()
    finally:
        # ⚠ **显式释放**：atexit 也会注册一个，但那次在本进程里**实测没跑**
        # （2026-12-01：T-01 跑完后租约文件仍在 ⇒ 进程死了却还占着运动位
        # ⇒ 别的会话会被挡 60 分钟 ⇒ 「占着运动位」的一族隐患）。
        # ⇒ 不依赖 atexit，finally 里显式做。
        try:
            release_motion_lease()
        except Exception:  # noqa: BLE001
            pass


def _main() -> int:
    ap = argparse.ArgumentParser(description="T-01 采集链动态对拍")
    ap.add_argument("--workcell", default="RGX330L_HT01")
    ap.add_argument("--equiv-model", required=True,
                    help="等效模型 JSON（FK 用；厂商 def 链是 CAD 摆放，不能用）")
    ap.add_argument("--rgx-bin", default=os.environ.get("RGX_BIN", ""),
                    help="rgx 可执行文件（原子性判据要跑 rgx kin fk）")
    ap.add_argument("--rgx-wsl-bin", default=os.environ.get("RGX_WSL_BIN", ""),
                    help="WSL 里的 rgx（如 /home/<u>/.cache/rgx-target-sharp/release/rgx）"
                         "⇒ 本机的 rgx 是 Linux ELF，Windows 侧只能经 wsl.exe 调")
    ap.add_argument("--build-dir", default=str(corpus("kin_calib/t01_build")))
    ap.add_argument("--out", default=str(corpus("kin_calib/t01_report.json")))
    ap.add_argument("--lease-owner", default=os.environ.get("RGX_LEASE_OWNER", "cindy-t01"),
                    help="租约 owner（写进租约文件，别的会话才认得出是自己人）")
    ap.add_argument("--lease-minutes", type=int, default=60)
    args = ap.parse_args()

    report: dict = {"workcell": args.workcell, "started": time.strftime("%Y-%m-%d %H:%M:%S"),
                    "lease_owner": args.lease_owner,
                    "criteria": {"joint_tol_deg": JOINT_TOL_DEG, "pos_tol_mm": POS_TOL_MM,
                                 "arrive_tol_deg": ARRIVE_TOL_DEG, "atomic_tol_mm": ATOMIC_TOL_MM},
                    "stations": [], "residue": {}, "atomicity": {}}

    runner = Runner(args.workcell, Path(args.build_dir), args.rgx_bin, args.equiv_model,
                    lease_owner=args.lease_owner, lease_minutes=args.lease_minutes,
                    rgx_wsl_bin=args.rgx_wsl_bin)
    runner.bind_workcell()
    print(f"[setup] 工位 {args.workcell} 已绑；Web 端口 {runner.web_port}", flush=True)

    # 执行类解锁（控制台是死壳 ⇒ 必须走 HTTP KCL 兜底）
    print("[setup] unprotect_http_kcl …", flush=True)
    unlock = runner.unlock_execution()
    report["unlock"] = unlock
    print(f"  工具返回：{str(unlock.get('tool'))[:200]}", flush=True)
    if unlock.get("tool_err"):
        print(f"  ⚠ 工具报错：{unlock['tool_err']}", flush=True)
    print(f"  复核：仍被审查的命令 {unlock.get('still_protected')}", flush=True)
    if not unlock.get("verified"):
        # ⚠ **不许带着审查表往下跑**：RUN/ABORT 会被拒 ⇒ 机器人不动 ⇒
        # 读侧对比仍然「全绿」⇒ 假绿。必须停。
        print("[FATAL] 执行类没解锁 ⇒ 停（继续跑只会产出「机器人没动但全绿」的假绿）",
              flush=True)
        report["fatal"] = "执行类未解锁"
        _dump(report, args.out)
        return 2

    runner.prepare_tp()

    # 开局清扫：上一轮残留的 PAUSED 任务会占住运动组
    print("[setup] 开局清扫 …", flush=True)
    runner.mcp.abort([tp_registered_name(p["id"]) for p in POSES])
    time.sleep(1.0)
    print(f"  清扫后活跃任务：{runner.tasks()}", flush=True)

    # ── ① 执行侧 + 两通道逐点比 ───────────────────────────────────────
    prev_reg = None
    for i, pose in enumerate(POSES):
        reg = tp_registered_name(pose["id"])
        print(f"\n[station {i}] {reg} {pose['why']}", flush=True)
        log = runner.mcp.run(pose["id"], prev_prog=prev_reg)
        arrived, rb = runner.wait_arrived(pose["j_deg"])
        com_rb = runner.read_com()
        mcp_rb = runner.read_mcp()
        cmp_res = compare_pair(com_rb, mcp_rb) if (com_rb and mcp_rb) else {"all_ok": False,
                                                                             "error": "读不到"}
        rel = runner.release(reg)
        report["stations"].append({
            "id": pose["id"], "why": pose["why"], "target": pose["j_deg"],
            "arrived": arrived, "kcl_log": log, "compare": cmp_res, "release": rel,
            "residue_in_own_log": residue_in(log),
        })
        print(f"  arrived={arrived} 关节差={cmp_res.get('joint_diff_deg')} "
              f"位置差={cmp_res.get('pos_diff_mm')} cfg一致={cmp_res.get('cfg_ok')} "
              f"释放={rel.get('cleared')}", flush=True)
        prev_reg = reg
        if i == 0 and not arrived:
            # ⚠ **首站没到位就停**：机器人没动 ⇒ 后面 5 站读的是同一个姿态，
            # 对比依然「全绿」⇒ 只看对比会拿到一份漂亮的假绿。
            print("[FATAL] 第一站没到位 ⇒ 机器人没动 ⇒ 停（KCL 日志：", flush=True)
            for ln in log[-4:]:
                print(f"    {ln[:160]}", flush=True)
            report["fatal"] = "第一站没到位（机器人没动）"
            _dump(report, args.out)
            return 2

    # ── ② 残留：负对照（不释放 ⇒ 应当复现 PROG-040）+ 正对照（释放后干净）──
    #
    # ⚠ **负对照必须用「另一个程序」**（2026-12-01 实录踩到）：
    # `McpChannel.run()` 自己就会 `ABORT prev_prog`（还有 `ABORT <目标>` 与
    # `ABORT <注册名>`）⇒ 用**同一个**程序名做残留源会被它自己清掉
    # ⇒ 负对照永远「复现不出来」⇒ 判据变成恒真的噪音。
    # ⇒ 残留源 = 程序 A（不释放），受试程序 = 程序 B（≠A）⇒ B 的 MOVE 应当被拒。
    print("\n[residue] 负对照：A 不释放就跑 B（≠A）⇒ 应当复现 PROG-040/INTP-313", flush=True)
    a_pose = next(p for p in POSES if p["id"] == "t01p4")
    b_pose = next(p for p in POSES if p["id"] == "t01p1")
    a_reg = tp_registered_name(a_pose["id"])
    log_off = runner.log_size()
    runner.mcp.run(a_pose["id"], prev_prog=None)
    runner.wait_arrived(a_pose["j_deg"])
    states_after_a = runner.task_state_table()
    log_nc = runner.mcp.run(b_pose["id"], prev_prog=None)   # **故意不释放 A**
    neg_log = runner.log_delta(log_off)
    neg = residue_in("\n".join(log_nc) + "\n" + neg_log)
    print(f"  A 跑完不释放时的任务表：{states_after_a}", flush=True)
    print(f"  负对照：残留征兆 {neg['hits'] or '（没复现！）'}", flush=True)
    runner.release(a_reg)
    time.sleep(1.0)
    log_off2 = runner.log_size()
    log_pc = runner.mcp.run(b_pose["id"], prev_prog=None)   # 释放过 ⇒ 应当干净
    pos_log = runner.log_delta(log_off2)
    pos = residue_in("\n".join(log_pc) + "\n" + pos_log)
    print(f"  正对照：残留征兆 {pos['hits'] or '（干净）'}", flush=True)
    report["residue"] = {"negative_control": neg, "positive_control": pos,
                         "negative_log": log_nc, "positive_log": log_pc,
                         "task_states_after_a_not_released": states_after_a,
                         "negative_controller_log": neg_log[-3000:],
                         "positive_controller_log": pos_log[-3000:]}

    # ── ③ CURPOS.DG 原子性 ────────────────────────────────────────────
    print("\n[atomicity] CURPOS.DG 同一瞬间？", flush=True)
    report["atomicity"] = runner.atomicity()
    print(f"  worst={report['atomicity'].get('worst_mm')} mm ⇒ "
          f"{report['atomicity'].get('verdict')}", flush=True)

    # -- 汇总 ------------------------------------------------------------
    st = report["stations"]
    report["summary"] = {
        "stations": len(st),
        "arrived": sum(1 for s in st if s.get("arrived")),
        "compare_ok": sum(1 for s in st if s.get("compare", {}).get("all_ok")),
        "release_ok": sum(1 for s in st if s.get("release", {}).get("cleared")),
        "residue_clean_all": all(s.get("residue_in_own_log", {}).get("clean") for s in st),
        "atomic": report["atomicity"].get("atomic"),
    }
    report["finished"] = time.strftime("%Y-%m-%d %H:%M:%S")
    _dump(report, args.out)
    print("\n=== 汇总 ===")
    print(json.dumps(report["summary"], ensure_ascii=False, indent=2))
    s = report["summary"]
    ok = (s["arrived"] == s["stations"] and s["compare_ok"] == s["stations"]
          and s["release_ok"] == s["stations"] and s["residue_clean_all"]
          and s["atomic"] is True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
