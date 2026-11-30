#!/usr/bin/env python3
"""S4 kinematic calibration sampling (issue #2, G3.1 前置).

Cindy 线的 rgx-kin FK 只有「零位不变量」一条真判据；docs/kin-model.md 里
PxyzRxyzIndex / NegDirection / PreMul·PostMul 语义全是未校准假设。本脚本
产出标定数据集：把 VRC 摆到已知关节状态，回读 (关节角, 笛卡尔回读 XYZWPR)
配对 —— 每个样本锚一节符号/轴向。J2/J3 联动点补平行连杆耦合项。

配方 = 11-25 G2.3 已验证链（handoff §七）：FRRobot.FRCRobot COM
ConnectEx('localhost')、Run(-1,1,0) memid 直调、同码重发重试锤、
KAREL 单姿态程序无 DELAY 返回依赖（程序挂住不影响回读）。
坑（全部绕开）：零位移 MOVE 挂起 → 目标间强制 ≥20° 跳变；
运动指令风暴式被吞 → 重试锤 + --only 一站一命；COM 跨线程 → 每次
fire 自建连接（CoInitialize）；**KAREL DELAY 永不返回且挂死任务会占住
运动组**（后续程序 MOVE TO 报 INTP-313 Motion statement failed，2026-11-26
实测 KC01 一站后 28 站全灭）→ 姿态程序**无 DELAY，WRITE 完即 END**。

数据真源 D:\\roboguide-rust-data\\kin_calib\\（语料，永不入库）。

Usage:
  python scripts/kin_calib_sample.py --gen          # write pose .kl -> build/kincalib/
  python scripts/kin_calib_sample.py --compile      # ktrans -> .pc
  python scripts/kin_calib_sample.py --smoke        # connect + readback only (no motion)
  python scripts/kin_calib_sample.py --run          # fire every pose + readback -> JSONL
  python scripts/kin_calib_sample.py --run --only KC03
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

# Windows 控制台默认 GBK ⇒ 打印非 ASCII 会 UnicodeEncodeError（2026-11-28 实测，
# 脚本里一个「⚠」就让 preflight 崩在最后一行）。其它脚本早就 reconfigure 过，
# 这里漏了 ⇒ 补上（errors="replace" 保证任何字符都不会把采集链打断）。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")


def _find_ktrans() -> Path:
    """ktrans 路径**不写死**（2026-11-28 修正）。

    原先把 `D:\\program\\roboguide\\WinOLPC\\bin\\ktrans.exe` 写死 —— 那只是
    某台机器的安装布局；换机/换装路径就直接 `FAIL ktrans not found`，
    采集链整条废掉（而人只会以为「控制器坏了」）。现在按优先级探测：

      1. 环境变量 `RGX_KTRANS`（显式覆盖，最优先）
      2. `D:\\program\\fanuc roboguide\\WinOLPC\\bin\\ktrans.exe`（本机布局）
      3. `D:\\program\\roboguide\\WinOLPC\\bin\\ktrans.exe`（旧布局，留兼容）
      4. 注册表 / 常见安装根下递归找 `ktrans.exe`

    找谁都一样：ktrans 只做 .KL → .pc 编译，与机型无关。
    """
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
        if not root.exists():
            continue
        for p in root.glob("**/WinOLPC/bin/ktrans.exe"):
            return p
    # 全都找不到 ⇒ 回落到首选路径，让报错信息指向它（compile_all 会判 FAIL）
    return Path(r"D:\program\fanuc roboguide\WinOLPC\bin\ktrans.exe")


def _default_out_dir() -> Path:
    env = os.environ.get("RGX_KIN_DATA")
    if env:
        return Path(env)
    for cand in (Path(r"D:\roboguide-rust-data\kin_calib"),
                 Path("D:/roboguide-rust-data/kin_calib")):
        if cand.parent.exists():
            return cand
    return Path("kin_calib")


def _default_build_dir() -> Path:
    env = os.environ.get("RGX_KIN_BUILD")
    if env:
        return Path(env)
    for cand in (Path(r"D:\roboguide-rust\build\kincalib"),
                 Path("D:/roboguide-rust/build/kincalib")):
        if cand.parent.exists():
            return cand
    # 仓根旁边的 build/（本机仓在 C:\Users\Eric Jia\roboguide-rust）
    here = Path.cwd()
    for up in (here, *here.parents):
        cand = up / "build" / "kincalib"
        if (up / ".git").exists() or (up / "Cargo.toml").exists():
            return cand
    return Path("build/kincalib")


KTRANS = _find_ktrans()
OUT_DIR = _default_out_dir()
BUILD_DIR = _default_build_dir()

# 目标取自 Cindy 的标定规格（issue #2 评论）：零位 + 单轴 ±30/±60 +
# J2/J3 联动点。相邻目标位移全部 >=20°（零位移死区 >=0.01°，G23 教训
# 用 >=10°，这里余量加倍）。顺序即执行顺序，勿重排到出现小跳变。
POSES = [
    ("KC01", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),          # 零位
    ("KC02", [30.0, 0.0, 0.0, 0.0, 0.0, 0.0]),          # J1 +30
    ("KC03", [-30.0, 0.0, 0.0, 0.0, 0.0, 0.0]),         # J1 -30
    ("KC04", [60.0, 0.0, 0.0, 0.0, 0.0, 0.0]),          # J1 +60
    ("KC05", [-60.0, 0.0, 0.0, 0.0, 0.0, 0.0]),         # J1 -60
    ("KC06", [0.0, 60.0, 0.0, 0.0, 0.0, 0.0]),          # J2 +60
    ("KC07", [0.0, -60.0, 0.0, 0.0, 0.0, 0.0]),         # J2 -60
    ("KC08", [0.0, 30.0, 0.0, 0.0, 0.0, 0.0]),          # J2 +30
    ("KC09", [0.0, -30.0, 0.0, 0.0, 0.0, 0.0]),         # J2 -30
    ("KC10", [0.0, -30.0, 30.0, 0.0, 0.0, 0.0]),        # J3 +30（带 J2 位移防小跳）
    ("KC11", [0.0, 0.0, -30.0, 0.0, 0.0, 0.0]),         # J3 -30
    ("KC12", [0.0, 30.0, 60.0, 0.0, 0.0, 0.0]),         # J3 +60
    ("KC13", [0.0, 0.0, -60.0, 0.0, 0.0, 0.0]),         # J3 -60
    ("KC14", [0.0, 0.0, -60.0, 30.0, 0.0, 0.0]),        # J4 +30
    ("KC15", [0.0, 0.0, 0.0, -30.0, 0.0, 0.0]),         # J4 -30
    ("KC16", [0.0, 0.0, 30.0, 60.0, 0.0, 0.0]),         # J4 +60
    ("KC17", [0.0, 0.0, 0.0, -60.0, 0.0, 0.0]),         # J4 -60
    ("KC18", [0.0, 0.0, -30.0, 0.0, 30.0, 0.0]),        # J5 +30
    ("KC19", [0.0, 0.0, 0.0, 0.0, -30.0, 0.0]),         # J5 -30
    ("KC20", [0.0, 0.0, 30.0, 0.0, 60.0, 0.0]),         # J5 +60
    ("KC21", [0.0, 0.0, 0.0, 0.0, -60.0, 0.0]),         # J5 -60
    ("KC22", [0.0, 0.0, -30.0, 0.0, 0.0, 30.0]),        # J6 +30
    ("KC23", [0.0, 0.0, 0.0, 0.0, 0.0, -30.0]),         # J6 -30
    ("KC24", [0.0, 0.0, 30.0, 0.0, 0.0, 60.0]),         # J6 +60
    ("KC25", [0.0, 0.0, 0.0, 0.0, 0.0, -60.0]),         # J6 -60
    ("KC26", [0.0, 20.0, 20.0, 0.0, 0.0, 0.0]),         # 平行连杆 J2+J3+
    ("KC27", [0.0, -20.0, -20.0, 0.0, 0.0, 0.0]),       # 平行连杆 J2-J3-
    ("KC28", [0.0, 20.0, -20.0, 0.0, 0.0, 0.0]),        # 平行连杆 J2+J3-
    ("KC29", [0.0, -20.0, 20.0, 0.0, 0.0, 0.0]),        # 平行连杆 J2-J3+
    # ---- 批次 2（S4 增量规格：|P|>90 WPR 分支 + J2×J3 网格 + 零位回环）----
    ("KC30", [0.0, 0.0, -30.0, 0.0, 60.0, 0.0]),        # J3/J5 复合推 |P|>90（KC18 同族）
    ("KC31", [0.0, 0.0, 30.0, 0.0, -60.0, 0.0]),        # 反号 |P|>90
    ("KC32", [0.0, 0.0, 0.0, 0.0, 110.0, 0.0]),         # J5 大角 WPR 分支
    ("KC33", [0.0, 0.0, 0.0, 0.0, -110.0, 0.0]),        # J5 大角反号
    ("KC34", [0.0, 30.0, -30.0, 0.0, 0.0, 0.0]),        # J2×J3 网格蛇形起点
    ("KC35", [0.0, 30.0, 0.0, 0.0, 0.0, 0.0]),
    ("KC36", [0.0, 30.0, 30.0, 0.0, 0.0, 0.0]),
    ("KC37", [0.0, 0.0, 30.0, 0.0, 0.0, 0.0]),
    ("KC38", [0.0, -30.0, 30.0, 0.0, 0.0, 0.0]),
    ("KC39", [0.0, -30.0, 0.0, 0.0, 0.0, 0.0]),
    ("KC40", [0.0, -30.0, -30.0, 0.0, 0.0, 0.0]),
    ("KC41", [0.0, 0.0, -30.0, 0.0, 0.0, 0.0]),
    ("KC42", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),           # 零位回环（与 KC01 对撞测漂移）
    # ---- 批次 3（Config 补采，2026-11-27）：真实虚拟限位内（g13w_virtual_limits.json：
    # J1±170 J2[-100,145] J3[-140.21,280] J4±190 J5±125 J6±360）的分支/turn 探测 ----
    ("KC43", [150.0, 0.0, 0.0, 0.0, 0.0, 0.0]),         # J1 大角（F/N 分界）
    ("KC44", [0.0, 0.0, 0.0, 0.0, 0.0, 359.0]),         # J6 近 +360 边缘（turn 探测）
    ("KC45", [0.0, 0.0, 150.0, 0.0, 0.0, 0.0]),         # J3 大角 +（U/D 加固）
    ("KC46", [0.0, 0.0, 0.0, 0.0, -125.0, 0.0]),        # J5 下缘（B 支探测）
    ("KC47", [-150.0, 0.0, 0.0, 0.0, 0.0, 0.0]),        # J1 大角反侧（F/N）
    ("KC48", [0.0, 145.0, 0.0, 0.0, 0.0, 0.0]),         # J2 上缘（arm config）
    ("KC49", [0.0, 0.0, 0.0, -190.0, 0.0, 0.0]),        # J4 下缘
    ("KC50", [0.0, -100.0, -135.0, 0.0, 0.0, 0.0]),     # J2/J3 下缘复合
    ("KC51", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),           # 零位回环
    # ---- 批次 4（B 样本，2026-11-28）：T/B 拟合——j3=+150 邻域、(j3,j4,j6) 组合各异
    #（Cindy 规格：≥3 个 B 样本；KC45 已算第 1 个）----
    ("KC52", [0.0, 0.0, 150.0, 30.0, 0.0, 0.0]),         # j4=+30
    ("KC53", [0.0, 0.0, 150.0, -60.0, 0.0, 0.0]),        # j4=-60
    ("KC54", [0.0, 0.0, 150.0, 0.0, 0.0, 60.0]),         # j6=+60
    ("KC55", [0.0, 0.0, 150.0, 0.0, 0.0, -60.0]),        # j6=-60
    # ---- 批次 5（J1 组合姿缺口 + D 样本异组合，2026-11-28，handoff §十一.6）----
    # J1 单轴姿 ±30/±60/±150 已有（KC02-05/43/47），缺的是**组合姿**（J1 符号
    # 在 51 姿里没有组合姿可测，留出验证只能靠先验钉 +1）：
    ("KC56", [30.0, 30.0, 0.0, 0.0, 0.0, 0.0]),          # J1×J2 组合
    ("KC57", [30.0, 0.0, -30.0, 0.0, 0.0, 0.0]),         # J1×J3 组合
    # D 样本（U/D 留出门要求 ≥5~8 且组合不同；补 (J2,J3) 异值、J2+J3 ≥ 90 ⇒ D 侧）：
    ("KC58", [0.0, 60.0, 60.0, 0.0, 0.0, 0.0]),          # J2+J3=120
    ("KC59", [0.0, 90.0, 30.0, 0.0, 0.0, 0.0]),          # J2+J3=120 异组合
    ("KC60", [0.0, 30.0, 90.0, 0.0, 0.0, 0.0]),          # J2+J3=120 异组合
]

TEMPLATE = """PROGRAM {prog}
%COMMENT = 'S4 kin calib {name} -> [{j1}, {j2}, {j3}, {j4}, {j5}, {j6}]'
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
# ⚠ **不要加 WRITE**：2026-11-28 本机实测（L10SIM_PNS02）——
# 控制台是**死壳**（从未配 KCL/CRT ⇒ `SHOW PROGRAM` 无回显）⇒ `WRITE` 把程序
# 卡在 **PAUSED**（PRGSTATE 实锤：`[1] KC01 PAUSED ← KC01:23`，而第 23 行正是
# WRITE）⇒ 任务不 END ⇒ **占住运动组** ⇒ 之后每个程序都
# `INTP-313 (…, 22) Motion statement failed` + `PROG-040 Already locked by other task`。
# 到位判据用**回读关节角**（readback）而不是程序自报 ⇒ 删掉 WRITE 无损失。
# （另一台机器控制台是活的，加 WRITE 也不坏；但两边统一不加更稳。）


def load_poses(path: Path) -> list[tuple[str, list[float]]]:
    """从 JSONL 读姿态表（`scripts/gen_bulk_poses.py` 产的 index.jsonl 即可）。

    格式：每行至少有 `id` 与 `j_deg`（6 个数）。批量对拍用：1000+ 个点，
    硬编码在 POSES 表里不现实 ⇒ 走文件。
    """
    out: list[tuple[str, list[float]]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        obj = json.loads(line)
        j = obj.get("j_deg")
        if not j or len(j) != 6:
            continue
        out.append((str(obj.get("id", f"P{len(out):04d}")), [float(x) for x in j]))
    return out


def load_poses_full(path: Path) -> list[dict]:
    """读姿态表（保留 `kl` / `prog` 字段）。

    ⚠ **唯一程序名**（2026-11-28 实测）：同名程序的 `COPY ... OVERWRITE`
    **不一定替换控制器里的旧版本** ⇒ 实测发「零位」却跑到 J2=51.32
    （跑的是别的程序）⇒ 生成器给每站发唯一名（`kl`/`prog` 字段），
    采集侧必须用它们（而不是 id）去 COPY/Run。
    """
    rows: list[dict] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        obj = json.loads(line)
        j = obj.get("j_deg")
        if not j or len(j) != 6:
            continue
        obj["j_deg"] = [float(x) for x in j]
        obj.setdefault("id", f"P{len(rows):04d}")
        rows.append(obj)
    return rows


# 「回零位」用的姿态（每站前的中转点）——零位永远可达。
_HOME_POSE = "HOME"
# 回零位程序要几个唯一名（每站轮换 ⇒ 永不撞名）
_HOME_COPIES = 8

POSES_OVERRIDE: list | None = None


def pose_ids(todo) -> list[str]:
    """姿态表里的 id 列表（元素可能是 dict 或二元组 ⇒ 两种都认）。"""
    out = []
    for it in todo:
        if isinstance(it, dict):
            out.append(str(it.get("id", "")))
        else:
            out.append(str(it[0]))
    return out


def poses() -> list:
    """当前姿态表（`--poses` 可覆盖内置 POSES）。

    ⚠ 元素可能是 `(id, j_deg)` 二元组（内置表）也可能是 dict（外部清单，
    带 `kl`/`prog` 唯一程序名）⇒ 发射时按 dict 取唯一名。
    """
    return POSES_OVERRIDE if POSES_OVERRIDE is not None else POSES


def fmt(v: float) -> str:
    return f"{v:.2f}"


def invoke_method(obj, name, *args):
    """vtable-only 方法（IProgram.Run）按 memid 直调（handoff §七.2）。"""
    import pythoncom
    tinfo = obj._oleobj_.GetTypeInfo()
    count = tinfo.GetTypeAttr().cFuncs
    for i in range(count):
        fdesc = tinfo.GetFuncDesc(i)
        names = tinfo.GetNames(fdesc.memid)
        if names and names[0] == name:
            # lcid 是字面量 0 —— pythoncom.LCID 并不存在（2026-11-26 实测
            # AttributeError，害整场 Run 从未发射；g23 配方原样用 0）。
            return obj._oleobj_.Invoke(fdesc.memid, 0, pythoncom.DISPATCH_METHOD, *args)
    raise AttributeError(f"{name} not found in typelib")


def gen(out: Path) -> None:
    out.mkdir(parents=True, exist_ok=True)
    # **零位程序必备**：批量模式下姿态表来自外部文件（不含 KC01），
    # 但每站前要回零位 ⇒ 这里无条件额外生成零位程序。
    # ⚠ **唯一名**（2026-11-28 实测）：回零位用固定名 KC01 ⇒ 同名 COPY 不替换
    # ⇒ 控制器跑的是旧版本（带 WRITE）⇒ 卡在 PAUSED @ 23 ⇒ **占住运动组**
    # ⇒ 之后每一站都 INTP-313（症状：整批 0 到位）。
    for i in range(_HOME_COPIES):
        name = f"{_HOME_POSE}{i:03d}"
        src = out / f"{name}.KL"
        src.write_text(
            TEMPLATE.format(name=name, prog=tp_name(name), j1="0.00", j2="0.00", j3="0.00",
                            j4="0.00", j5="0.00", j6="0.00"),
            encoding="ascii")
        print(f"wrote {src} (home pose)")
    for it in poses():
        # 元素可能是二元组 (id, j_deg)，也可能是 dict（批量清单：{"id","j_deg"}）
        # ⇒ dict 必须走 dict 分支（2026-11-30 实测：批量模式直接崩在这里，
        #    表现为 `ValueError: too many values to unpack`）。
        if isinstance(it, dict):
            name = str(it.get("kl") or it.get("id"))
            j = it.get("j_deg") or it.get("target_j_deg")
            # ⚠⚠ **PROGRAM 行用「注册名」，不是文件名**（2026-11-30 实测）：
            # 批量清单的 `kl`（文件名）是 `axis_j1_m10_0000`（**带下划线、15 字符**）
            # ⇒ 把它写进 `PROGRAM` 行 ⇒ 控制器注册出来的程序名与 `prog`
            # （AXISJ1M10000）对不上 ⇒ `Programs.Item(...)` 报
            # **"Program does not exist"** ⇒ 机器人**纹丝不动**、无报警
            # （ktrans 仍然 rc=0！⇒ 不看控制器侧根本发现不了）。
            # ⇒ PROGRAM 行必须用 `prog` 字段（tp 规则：无下划线、≤12 字符）。
            prog = tp_name(str(it.get("prog") or name))
        else:
            name = str(it[0])
            j = it[1]
            prog = tp_name(name)
        src = out / f"{name}.KL"
        src.write_text(
            TEMPLATE.format(
                name=name,
                prog=prog,
                j1=fmt(j[0]), j2=fmt(j[1]), j3=fmt(j[2]),
                j4=fmt(j[3]), j5=fmt(j[4]), j6=fmt(j[5]),
            ),
            encoding="ascii",
        )
        print(f"wrote {src}")


def tp_name(name: str) -> str:
    """FANUC TP 程序名规则：**不允许下划线**，≤12 字符（大写）。

    2026-11-28 实测：ktrans 对 `BOUNDARY_001` / `B_001` / `BOUNDARY001` 一律报
    `Id expected.`，纯字母数字才过。生成器、编译器、发射器三处必须用同一条规则，
    否则 COPY 找不到件（表现为「程序发了但没动」）。
    """
    return name.upper().replace("_", "")[:12]


def compile_all(out: Path) -> int:
    if not KTRANS.exists():
        print(f"FAIL ktrans not found: {KTRANS}", file=sys.stderr)
        return 1
    todo = list(poses())
    if _HOME_POSE not in pose_ids(todo):
        todo += [(f"{_HOME_POSE}{i:03d}", [0.0] * 6) for i in range(_HOME_COPIES)]
    for it in todo:
        if isinstance(it, dict):
            name = str(it.get("kl") or it.get("id"))
        else:
            name = str(it[0])
        kl = out / f"{name}.KL"
        if not kl.exists():
            print(f"skip {name}: {kl} 不存在（批量模式由生成器编译）", flush=True)
            continue
        r = subprocess.run([str(KTRANS), str(kl)], capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=60, cwd=out)
        # .pc 文件名 = **.KL 文件名**（ktrans 按文件名落盘，不按程序名）
        # ⇒ 与 fire_run 的 COPY 名一致
        pc = out / f"{name.lower()}.pc"
        ok = pc.exists() and r.returncode == 0 and "successful" in r.stdout.lower()
        print(f"ktrans {name}: rc={r.returncode} pc={'OK' if pc.exists() else 'MISSING'}")
        if not ok:
            print(r.stdout[-400:], r.stderr[-400:], file=sys.stderr)
            return 1
    return 0


def stage_ud1(build: Path | None = None, poses_file: Path | None = None) -> int:
    """把编译好的 `.pc` 拷进工位 UD1（= 控制器 `COPY UD1:… MD:` 的来源）。

    ⚠ 必须在采集前做（2026-11-28 实测）：UD1 缺件 ⇒ COPY 失败 ⇒
    **回零位程序没跑** ⇒ 起点姿态随机 ⇒ 运动被拒 ⇒ 整批间歇性失败。
    """
    build = build or BUILD_DIR
    ident = controller_identity()
    wc = ident.get("workcell")
    if not wc:
        print("FAIL 认领不到工位 ⇒ 不知道 UD1 在哪（先看 --identity）", file=sys.stderr)
        return 1
    ud1 = Path(wc) / "Robot_1" / "UD1"
    ud1.mkdir(parents=True, exist_ok=True)
    n = 0
    for pc in build.glob("*.pc"):
        shutil.copy2(pc, ud1 / pc.name)
        n += 1
    if poses_file:
        for pc in poses_file.parent.glob("*.pc"):
            shutil.copy2(pc, ud1 / pc.name)
            n += 1
    print(f"staged {n} .pc -> {ud1}")
    return n


def controller_identity() -> dict:
    """当前连着的控制器**是谁**：机型 / 工位 / 控制器 PID。

    为什么必须有（2026-11-28 实测踩出来的）：
    `ConnectEx("localhost")` 连的是**本机此刻活着的那个虚拟控制器**，而本机
    可以同时躺着多台不同机型的工位（实测：`L10SIM_PNS02` = M-900iB/**280L**，
    而 330L 的工位在另一台机器上）。一旦在这台机上采了数据却当 330L 用，
    后面所有 FK/IK 数字都会「看起来很对但全错」——**最坏的一类错**：
    不报错，只是错。所以每次采集都必须把身份写进数据行，让证据自带出处，
    并且在采集前就能拒跑。

    身份来源（都不写死）：
      - 工位目录：按 `Robot_1/services.txt` 的 `ROBOGUIDE (pid)` 认领
        ⇒ pid 与运行中的 RGCore 对上 ⇒ 那个工位就是当前控制器的主人。
      - 机型：**控制器自己的 `$FEATURE`**（`/MD/ERRHIST.LS` 里那行 `M-900iB/330L`）
        为**权威**（它就是这台控制器装着的选项 ⇒ 就是这台机器的机型）；
        工位的 `*.frw` 里 `ModelName="..."` 作为**交叉记录**（两者不一致时说明
        工位元数据过期 ⇒ **记进数据行**，不静默取一个）。

    读不到就如实标 None（**不猜**），由闸门决定放不放行。
    """
    ident: dict = {"workcell": None, "model_name": None, "controller_pid": None,
                   "services": None, "model_frw": None, "model_source": None}
    pid = None
    try:
        out = subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq RGCore.exe", "/FO", "CSV", "/NH"],
            capture_output=True, text=True, timeout=10).stdout
        m = re.search(r'"RGCore\.exe","(\d+)"', out)
        if m:
            pid = int(m.group(1))
    except Exception:  # noqa: BLE001
        pid = None
    ident["controller_pid"] = pid
    # 工位根目录**不写死用户名**（2026-11-30 修正：原先硬编码某台机器的
    # `C:\Users\Eric Jia\...`，换机就「认领不到工位」）。顺序：显式环境变量
    # > 各用户标准位置 > D:\Documents\My Workcells。
    roots: list[Path] = []
    wc_env = os.environ.get("RGX_WORKCELLS")
    if wc_env:
        roots.append(Path(wc_env))
    _users = Path(r"C:\Users")
    if _users.exists():
        roots += sorted(p / "Documents" / "My Workcells"
                        for p in _users.iterdir() if p.is_dir())
    roots.append(Path(r"D:\Documents\My Workcells"))
    for root in roots:
        if not root.exists():
            continue
        try:
            cells = sorted(p for p in root.iterdir() if p.is_dir())
        except Exception:  # noqa: BLE001
            continue
        for cell in cells:
            svc = cell / "Robot_1" / "services.txt"
            if not svc.exists():
                continue
            try:
                txt = svc.read_text(encoding="utf-8", errors="replace")
            except Exception:  # noqa: BLE001
                continue
            m = re.search(r"ROBOGUIDE \(pid\)\s*:\s*(\d+)", txt)
            if not m:
                continue
            if pid is not None and int(m.group(1)) != pid:
                continue
            ident["workcell"] = str(cell)
            ident["services"] = str(svc)
            for frw in cell.glob("*.frw"):
                try:
                    raw = frw.read_bytes()
                except Exception:  # noqa: BLE001
                    continue
                mm = re.search(rb'ModelName="([^"]+)"', raw)
                if mm:
                    ident["model_frw"] = mm.group(1).decode("utf-8", "replace")
            break
        if ident["workcell"]:
            break
    # **机型（权威）= 控制器自己的 $FEATURE**；`.frw` 只是交叉记录。
    feat = controller_feature_model(ident.get("services"))
    if feat:
        ident["model_name"] = feat
        ident["model_source"] = "controller $FEATURE"
    elif ident.get("model_frw"):
        ident["model_name"] = ident["model_frw"]
        ident["model_source"] = "workcell .frw"
    if ident.get("model_frw") and ident.get("model_name") and \
            ident["model_frw"] != ident["model_name"]:
        print(f"  ⚠ 工位元数据过期：.frw 说 {ident['model_frw']}，"
              f"控制器说 {ident['model_name']} ⇒ 以**控制器**为准，差异记进数据行",
              flush=True)
    return ident


# 机型名在 $FEATURE 里的形态：`M-900iB/330L` / `R-2000iC/165F` / `ARC Mate 100iD` …
_MODEL_FEATURE_RE = re.compile(r"^[A-Z]{1,2}-\d{3,4}[A-Za-z]+(/[A-Za-z0-9]+)?$")


def controller_feature_model(services_path) -> str | None:
    """读控制器 `$FEATURE` 里的机型行（**控制器自报** ⇒ 机型权威来源）。

    为什么要它（2026-11-30 实测）：
    - `.frw` 的 `ModelName` 是**工位元数据**（厂商签发，但会被旧工位带着走）：
      本机克隆体 `.frw` 写 280L、控制器实际是 330L ⇒ 只信 `.frw` 会把数据贴错机型。
    - `$FEATURE` 是**这台控制器装着的选项**（`/MD/ERRHIST.LS` 里 `$FEATURE[104]: M-900iB/330L`）
      ⇒ 它就是这台机器的机型。

    读不到就返回 None（**不猜**）⇒ 退到 `.frw`。
    """
    if not services_path:
        return None
    try:
        svc = Path(services_path)
        txt = svc.read_text(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        return None
    port = 80
    for ln in txt.splitlines():
        if ln.lower().startswith("web server"):
            mm = re.search(r":\s*(\d+)", ln)
            if mm:
                port = int(mm.group(1))
            break
    try:
        import urllib.request
        url = f"http://127.0.0.1:{port}/MD/ERRHIST.LS"
        with urllib.request.urlopen(
                urllib.request.Request(url, headers={"User-Agent": "x"}), timeout=20) as r:
            body = r.read().decode("latin-1", "replace")
    except Exception:  # noqa: BLE001
        return None
    body = re.sub(r"(?s)<script.*?</script>", " ", body)
    text = re.sub(r"<[^>]+>", " ", body)
    for m in re.finditer(r"\$FEATURE\[\d+\]:\s*(.+)$", text, re.M):
        val = m.group(1).strip()
        if _MODEL_FEATURE_RE.match(val):
            return val
    return None


def check_model_gate(expect: str | None, ident: dict) -> bool:
    """机型闸门：期望机型与当前控制器机型不符 ⇒ 拒跑（除非显式 --force）。

    口径（2026-11-30 改）：机型以**控制器自报的 `$FEATURE`** 为准（`model_name`），
    `.frw` 的 `ModelName` 只作交叉记录（`model_frw`）⇒ 工位元数据过期时不会把
    数据贴错机型。`expect` 形如 `M-900iB/330L`；与机型名做**子串双向匹配**
    （`M-900iB/280L` 这种带机型族前缀的形式也能匹配上）。
    """
    if not expect:
        return True
    got = ident.get("model_name") or ""
    ok = expect.lower() in got.lower() or (got and got.lower() in expect.lower())
    if ok:
        src = ident.get("model_source") or "?"
        print(f"MODEL-GATE OK: 当前控制器机型 = {got}（期望 {expect}；来源={src}）")
        if ident.get("model_frw") and ident["model_frw"] != got:
            print(f"  note: 工位 .frw 写的是 {ident['model_frw']}（过期元数据）"
                  f"⇒ 以控制器为准，两者都写进数据行")
        return True
    print(f"MODEL-GATE FAIL: 当前控制器机型 = {got or '(未识别)'}，期望 {expect}",
          file=sys.stderr)
    print("  ⇒ 采到的数据会被当成期望机型的证据用（最坏的一类错：不报错、只是错）。",
          file=sys.stderr)
    print(f"  ⇒ 工位 = {ident.get('workcell')}，控制器 pid = {ident.get('controller_pid')}",
          file=sys.stderr)
    print(f"  ⇒ 工位 .frw 写的是 {ident.get('model_frw')}（若与控制器不同 ⇒ 以控制器为准）",
          file=sys.stderr)
    print("  ⇒ 要么换到正确机型的工位，要么显式 --force（并在文档里写明用的是哪台）。",
          file=sys.stderr)
    return False


def controller_reset(r) -> bool:
    """清控制器错误态（MCTL-003）——**跑之前必做**。

    2026-11-28 本机实测：`Run` 发射成功但**机器人纹丝不动**，logfile 实锤
    ```
    INTP-313 (KC01, 22) Motion statement failed
    MCTL-003 system is in error status
    ```
    根因：控制器停在**错误态**⇒ 运动语句直接被拒。执行 `RESET` 后**同一个
    程序立刻跑通**（3 秒到位、logfile 干净）。

    ⚠ 这一条很容易被误读成「控制器坏了 / 机型不对 / 程序不对」—— 实际
    只是「上次留下的错误态没清」。所以它必须是采集链的**固定前置**，
    而不是「出错了再补救」。
    """
    ok = True
    for cmd in ("RESET", "RESET"):
        try:
            r.KCL(cmd, 3.0)
        except Exception as e:  # noqa: BLE001
            ok = False
            print(f"KCL {cmd} ERR {str(e)[:80]}", flush=True)
    time.sleep(0.5)
    print("controller RESET done", flush=True)
    return ok


def preflight(r) -> int:
    """采集前体检（一条命令回答「这台机器能不能采」）：

      1. 身份（机型/工位/pid）
      2. ktrans 可用（.KL → .pc）
      3. COM 连得上 + 读得到位姿
      4. 错误态清零（RESET）
      5. 报「结论」：可采 / 不可采（不可采要说清为什么）

    换机器、换机型、换工位之后**先跑这个**——比直接开跑失败再猜快得多。
    """
    print("== 1 身份"); ident = controller_identity()
    print("  ", json.dumps(ident, ensure_ascii=False))
    print("== 2 ktrans")
    print("   path:", KTRANS, "exists:", KTRANS.exists())
    print("== 3 COM + 回读")
    try:
        g = r.CurPosition.Group(1, 0)
        try:
            g.Refresh()
        except Exception:  # noqa: BLE001
            pass
        f = g.Formats(9)
        j = [round(float(f.Item(i)), 4) for i in range(1, 7)]
        c = g.Formats(2)
        xyz = [round(float(getattr(c, a)), 4) for a in ("X", "Y", "Z")]
        wpr = [round(float(getattr(c, a)), 4) for a in ("W", "P", "R")]
        print(f"    j={j}  xyz={xyz} wpr={wpr} cfg={str(c.Config)!r}")
    except Exception as e:  # noqa: BLE001
        print("    READ FAIL:", str(e)[:120])
        print("PREFLIGHT: NOT-READY（读不到位姿 ⇒ 不能采）")
        return 1
    print("== 4 RESET")
    controller_reset(r)
    print("== 5 结论")
    print(f"PREFLIGHT: READY  机型={ident.get('model_name')} "
          f"工位={ident.get('workcell')} ktrans={'OK' if KTRANS.exists() else 'MISSING'}")
    print("  ⚠ 采集前请确认：期望机型 == 实际机型（--expect-model 会在不符时拒跑）。")
    return 0


_RB_ERR_SHOWN: list = []


class ControllerConn:
    """COM 连接**复用器**（2026-11-30 修进程泄漏）。

    为什么要有它：旧写法每次回读都 `Dispatch` 一条新连接
    （`readback(_reconnect())`）⇒ 每站（到位窗口 30s、1s 一次回读 + 等静止
    窗口 40s）能攒出几十条连接，跑 1000 点就是几万条 ⇒ 机器上会留下一堆
    `frrobot.exe`（实测跑完剩 9 个，handoff §十八 已记为待修）。

    口径：
      - **一条连接跑完整批**，回读直接复用；
      - 读失败（连接被后台线程的 CoUninitialize 弄失效是已知情形）才**重建**
        一次再读 ⇒ 既不复用死连接，也不每次都新建；
      - `close()` 显式释放（收尾时调用，别让进程留在机器上）。

    工厂可注入（`factory=`）⇒ 能在**不接控制器**的情况下测（见
    `scripts/test_com_conn_reuse.py`）。
    """

    def __init__(self, factory=None):
        self._factory = factory or _default_conn_factory
        self._conn = None
        self.created = 0

    def get(self):
        """当前连接（没有就建一条）。"""
        if self._conn is None:
            self._conn = self._factory()
            self.created += 1
        return self._conn

    def invalidate(self):
        """丢弃当前连接（下次 get 会重建）。"""
        conn, self._conn = self._conn, None
        release_conn(conn)

    def close(self):
        """显式释放（收尾用）。"""
        self.invalidate()


def _default_conn_factory():
    """默认连接工厂：连本机虚拟控制器。"""
    import win32com.client
    r = win32com.client.Dispatch("FRRobot.FRCRobot")
    r.ConnectEx("localhost", False, 5, 2.0)
    return r


def release_conn(conn) -> None:
    """尽最大努力释放一条 COM 连接（best-effort，不抛）。"""
    if conn is None:
        return
    try:
        ole = getattr(conn, "_oleobj_", None)
        if ole is not None:
            ole.Release()
    except Exception:  # noqa: BLE001
        pass


# 批内共享的一条连接（run_all 用它；测试里另建自己的实例）。
CONN = ControllerConn()


def _reconnect():
    """新建一条 COM 连接（主线程那条可能已被后台线程的 CoUninitialize 弄失效）。

    ⚠ **新代码请用 `readback_safe(CONN)`**：这个函数每次都新建连接，
    反复调用会漏进程（见 `ControllerConn` 的说明）。它只留给「确实要一条
    全新连接」的场景。
    """
    return _default_conn_factory()


def readback_safe(conn, retries: int = 1) -> dict | None:
    """回读；连接失效就重建一次再读（不复用死连接，也不每次新建）。

    返回 `None` 表示这次没读到（调用方按「姿态没到」处理）。
    """
    for attempt in range(retries + 1):
        try:
            return readback(conn.get())
        except Exception:  # noqa: BLE001
            if attempt >= retries:
                return None
            conn.invalidate()
    return None


def readback(r) -> dict:
    """关节 + 两种笛卡尔口径全记（Formats(2/6) 具体语义差异留给差分侧）。

    ⚠ xyzwpr 数组口径（2026-11-28 确认，issue #2 §十.5.4）：写出顺序 = COM 属性序
    `[X, Y, Z, W, P, R]`，但仓库 `rgx kin selrate` 按 `--sample-wpr r-p-w` 读
    （array[3]→仓库 R、array[5]→仓库 W）——**两侧数据咬合**（等效模型自检
    51/51 过 0.05mm/0.01° 门，按 w-p-r 读腕部族差 180°）。字段名的历史歧义
    （谁叫 W 谁叫 R）已由 scripts/rg_pose.py 单点解释；**线格式不动**，
    采集侧/仓库侧勿单边改序（改则两边同步改）。
    """
    g = r.CurPosition.Group(1, 0)
    try:
        g.Refresh()
    except Exception:  # noqa: BLE001
        pass
    out: dict = {}
    # 关节：IJoint 下标容器 Item(1..6)。
    f = g.Formats(9)
    out["j_deg"] = [float(f.Item(i)) for i in range(1, 7)]
    # 笛卡尔：Formats(2/6) 返回 IXyzWpr —— 是属性对象（X/Y/Z/W/P/R + Config），
    # 没有 .Item（2026-11-26 实测 AttributeError；别再猜下标容器）。
    for tag, fid in (("xyzwpr_f2", 2), ("xyzwpr_f6", 6)):
        try:
            c = g.Formats(fid)
            out[tag] = [float(getattr(c, a)) for a in ("X", "Y", "Z", "W", "P", "R")]
            out[tag + "_config"] = str(c.Config)
        except Exception as e:  # noqa: BLE001
            out[tag] = None
            out[tag + "_err"] = str(e)[:80]
    # 帧上下文 best-effort（$UTOOL/$MNUFRAME 读通道在 VRC 有盲区前科，
    # COM 属性名以实测为准；读不到就记 None，不造假）。
    fx: dict = {}
    for obj_name, obj in (("group", g), ("robot", r)):
        for attr in ("UToolNum", "UFrameNum", "ToolNum", "FrameNum"):
            try:
                fx[f"{obj_name}.{attr}"] = int(getattr(obj, attr))
            except Exception:  # noqa: BLE001
                pass
    out["frame_ctx"] = fx or None
    return out


_WEB_PORT_CACHE: int | None = None


def _web_port() -> int:
    """当前工位的 Web Server 端口（从 services.txt 取，不写死）。

    ⚠ **要缓存**（2026-11-30 实测的性能坑）：原来每次调用都重新
    `controller_identity()`（读 services.txt + 一次 HTTP）⇒ **0.6s**；
    而回读窗口**每秒**调一次 `active_tasks()` ⇒ 每站白花好几秒
    ⇒ 1000 点要额外几小时。⇒ 端口在一次运行里**不会变** ⇒ 缓存。
    """
    global _WEB_PORT_CACHE
    if _WEB_PORT_CACHE is not None:
        return _WEB_PORT_CACHE
    try:
        ident = controller_identity()
        svc = ident.get("services")
        if svc and Path(svc).exists():
            txt = Path(svc).read_text(encoding="utf-8", errors="replace")
            m = re.search(r"Web Server\s*:\s*(\d+)", txt)
            if m:
                _WEB_PORT_CACHE = int(m.group(1))
                return _WEB_PORT_CACHE
    except Exception:  # noqa: BLE001
        pass
    _WEB_PORT_CACHE = 80
    return _WEB_PORT_CACHE


def _http_prgstate(host: str, port: int, timeout: float = 8.0) -> str:
    """读 `GET /MD/PRGSTATE.DG`（HTTP，免凭据）并剥掉网页外壳。

    端口从工位的 `services.txt` 取（不写死：端口按工位动态分配）。
    """
    import urllib.request
    url = f"http://{host}:{port}/MD/PRGSTATE.DG"
    req = urllib.request.Request(url, headers={"User-Agent": "rgx-kin"})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        body = r.read().decode("latin-1", "replace")
    body = re.sub(r"(?s)<script.*?</script>|<style.*?</style>", " ", body)
    return re.sub(r"<[^>]+>", " ", body)


def sweep_abort(prog_names: list[str], log: list[str] | None = None) -> int:
    """开局清扫：**读 PRGSTATE → ABORT 一切非内置的活跃任务**。

    为什么必须（2026-11-28 本机实测，两次踩坑）：
    一个跑完（或卡住）的程序会以 `PAUSED ← KCxx:23` / `RUNNING` 的形态**留在
    任务表里** ⇒ 它**持着运动组** ⇒ 之后任何程序的 MOVE 都
    `INTP-313 Motion statement failed` + `PROG-040 Already locked by other task`。

    ⚠ **光枚举「本批要跑的程序名」不够**：上一轮/上一次会话的残留（KC29、KC60…）
    不在本批名单里 ⇒ 清不到 ⇒ 整批全灭（2026-11-28 实测：93 个点全 INTP-313，
    看着像「控制器坏了」）。
    ⇒ 改成**读 PRGSTATE 拿活跃任务真名单**再 ABORT。

    内置任务（USR_EVT2 / PSCOLD / SYRSRUTL / ATSHELL / SWIMSET …）**不停** ——
    停掉等于拆工位；只清「我们自己的标定程序」。

    判据：清完后 PRGSTATE 里不应再有非内置任务处于 PAUSED/RUNNING。
    """
    # 1) 读 PRGSTATE 拿活跃任务
    tasks: list[str] = []
    try:
        ident = controller_identity()
        svc = ident.get("services")
        if svc and Path(svc).exists():
            txt = Path(svc).read_text(encoding="utf-8", errors="replace")
            m = re.search(r"Web Server\s*:\s*(\d+)", txt)
            port = int(m.group(1)) if m else 80
            body = _http_prgstate("127.0.0.1", port)
            # 形如 `KC01  PAUSED` / `KC02  RUNNING`
            pat = chr(92) + "b([A-Za-z][A-Za-z0-9_]{1,15})" + chr(92) + "s+(PAUSED|RUNNING)" + chr(92) + "b"
            for mm in re.finditer(pat, body):
                tasks.append(mm.group(1))
    except Exception as e:  # noqa: BLE001
        if log is not None:
            log.append(f"prgstate read ERR {str(e)[:80]}")
    # 2) 内置任务不碰
    builtin = {"USR_EVT2", "PSCOLD", "SYRSRUTL", "ATSHELL", "SWIMSET", "SYSTEM"}
    targets = [t for t in dict.fromkeys(tasks) if t.upper() not in builtin]
    # 3) 名单兜底：把本批程序名也带上（PRGSTATE 读不到时至少清本批）
    targets += [p for p in prog_names if p not in targets]
    # 4) 逐个 ABORT + RESET（**一条连接**搞定：每站新建连接既慢又容易失败）
    n = 0
    try:
        import pythoncom
        import win32com.client
        pythoncom.CoInitialize()
        try:
            r = win32com.client.Dispatch("FRRobot.FRCRobot")
            r.ConnectEx("localhost", False, 5, 2.0)
            for name in dict.fromkeys(targets):
                try:
                    r.KCL(f"ABORT {name}", 3.0)
                    n += 1
                except Exception:  # noqa: BLE001
                    pass
            try:
                r.KCL("RESET", 3.0)
            except Exception:  # noqa: BLE001
                pass
        finally:
            pythoncom.CoUninitialize()
    except Exception as e:  # noqa: BLE001
        if log is not None:
            log.append(f"sweep ERR {str(e)[:60]}")
    if log is not None:
        log.append(f"swept {n} tasks (prgstate active: {tasks})")
    print(f"sweep: aborted {n} stale tasks（PRGSTATE 活跃任务 {tasks}）", flush=True)
    return n


_DIAG_RE = re.compile(r"(MOTN-\d+|INTP-\d+|DIAG-\d+|SRVO-\d+|MCTL-\d+|MCR-\d+)")


def _pid_alive(pid: int) -> bool:
    """进程还在吗（**Windows 安全版**）。

    ⚠ 不用 `os.kill(pid, 0)`：Windows 上那会**真的发信号/杀进程**。
    """
    if pid <= 0:
        return False
    if os.name == "nt":
        import ctypes

        PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
        STILL_ACTIVE = 259
        kernel32 = ctypes.windll.kernel32
        handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
        if not handle:
            return False
        try:
            code = ctypes.c_ulong()
            if kernel32.GetExitCodeProcess(handle, ctypes.byref(code)):
                return code.value == STILL_ACTIVE
            return False
        finally:
            kernel32.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except OSError:
        return False
    return True


def _lock_file() -> Path:
    return OUT_DIR / "kin_calib.lock"


def _acquire_lock(tag: str) -> bool:
    """**单实例锁**：同一台控制器同时只能有**一个**采集进程。

    为什么必须（2026-11-30 本机实测踩到）：两个采集进程同时跑 ⇒
    一个的运动组被另一个占住 ⇒ 症状是 `INTP-313 Motion statement failed`
    ⇒ 看着像「这个姿态不可达」⇒ 其实只是**两个进程在打架**
    ⇒ 会把整个批次判成失败，浪费几小时。

    ⇒ 锁文件存 pid；pid 还活着就**拒跑**（并告诉你是哪个 pid）。
    """
    lock = _lock_file()
    if lock.exists():
        pid = 0
        old_tag = "?"
        try:
            old = json.loads(lock.read_text(encoding="utf-8"))
            pid = int(old.get("pid", 0))
            old_tag = str(old.get("tag", "?"))
        except Exception:  # noqa: BLE001
            pid = 0
        if pid and pid != os.getpid() and _pid_alive(pid):
            print(
                f"FAIL 已有采集进程在跑（pid={pid}，标签={old_tag}）"
                f" ⇒ 同一台控制器**只能有一个**采集进程（否则 INTP-313）",
                file=sys.stderr,
            )
            return False
    lock.parent.mkdir(parents=True, exist_ok=True)
    lock.write_text(
        json.dumps(
            {
                "pid": os.getpid(),
                "tag": tag,
                "ts": datetime.now().isoformat(timespec="seconds"),
            }
        ),
        encoding="utf-8",
    )
    return True


def _release_lock() -> None:
    lock = _lock_file()
    try:
        old = json.loads(lock.read_text(encoding="utf-8"))
        if int(old.get("pid", 0)) == os.getpid():
            lock.unlink()
    except Exception:  # noqa: BLE001
        pass



def _log_path(ident: dict | None) -> Path | None:
    """控制器日志（`<工位>/Robot_1/logfile.txt`）—— 失败归因的**一手证据**。

    为什么需要它（2026-11-30 本机 330L 实测）：`arrived=false` 本身**不说明
    为什么**。控制器日志里写着

        MOTN-017 Limit error (G:1, A:2,3)

    ⇒ 是**限位**（不是脚本坏了）⇒ 而限位是**确定性**的 ⇒ 重试没有意义
    ⇒ 每次重试白花 ~40s。⇒ 先看日志再决定要不要重试。

    ⚠ 日志是**全工位共享**的 ⇒ 只能读「本次尝试之后新增的部分」⇒
    用字节偏移量取增量（`_log_size` / `_log_diag`）。
    """
    if not ident:
        return None
    wc = ident.get("workcell")
    if not wc:
        return None
    p = Path(wc) / "Robot_1" / "logfile.txt"
    try:
        return p if p.exists() else None
    except OSError:
        return None


def _log_size(p: Path | None) -> int:
    try:
        return p.stat().st_size if p else 0
    except OSError:
        return 0


def _log_diag(p: Path | None, offset: int) -> list[str]:
    """读日志增量里带错误码的行（去重、限长）⇒ 失败归因。

    ⚠ **DIAG-xxx 不是失败**（2026-11-30 实测）：`DIAG-005 Reducer load excess`
    在**成功到位**的站也会出现（旁路负载偏高）⇒ 不能拿它判失败。
    """
    if not p:
        return []
    try:
        size = p.stat().st_size
        if size < offset:          # 日志被截断/重建 ⇒ 从头读
            offset = 0
        with p.open("rb") as f:
            f.seek(offset)
            data = f.read(200_000).decode("utf-8", "replace")
    except OSError:
        return []
    out: list[str] = []
    for line in data.splitlines():
        s = line.strip()
        if s and _DIAG_RE.search(s) and s not in out:
            out.append(s)
    return out[-12:]


def _log_fatal(diag: list[str]) -> list[str]:
    """从诊断行里挑出**真失败**的那些（`INTP-` / `MOTN-` / `SRVO-` / `MCTL-`）。

    `DIAG-xxx` 是**警告**（如减速机负载偏高）⇒ 成功到位时也会出现 ⇒ 不算失败。
    """
    return [d for d in diag if re.search(r"(INTP-\d+|MOTN-\d+|SRVO-\d+|MCTL-\d+)", d)]


def fire_run(prog_name: str, log: list[str], prev_prog: str | None = None,
             run_name: str | None = None) -> None:
    """fresh COM connection per attempt (main-thread object is apartment-bound).

    配方 = g23_com_run.py 原方：ABORT 前任务（不杀则占运动组 → 后续 MOVE TO
    报 INTP-313）→ DELETE MD: 旧件 → COPY → Run。"Task is not found" 是
    ABORT 的常态回包，不是错误。

    ⚠ **2026-11-28 本机实测补的三条**（都是“看起来像控制器坏了”的坑）：
      1. **RESET 必须在每次 Run 之前**：控制器一旦进 `MCTL-003 system is in
         error status`，运动语句被直接拒（`INTP-313`），且不会自愈。
      2. **COPY 之后不能立刻 Run**：新注册的 .pc 还没装载完，立刻 Run 会
         `PROG-040 Already locked by other task` ⇒ 需要等一拍（~1.5s）。
      3. **不能有 PAUSED 的残留任务**：任务 PAUSED 就占着运动组 ⇒ 下一个
         程序必 INTP-313。（PAUSED 的成因：程序里的 `WRITE` 打在死壳控制台
         上 ⇒ 程序不 END。TEMPLATE 已去掉 WRITE。）
    """
    import pythoncom
    t_entry = time.time()
    log.append(f"[entry@{t_entry:.3f}]")
    pythoncom.CoInitialize()
    t_step = time.time()

    def _mark(msg: str) -> None:
        nonlocal t_step
        now = time.time()
        log.append(f"[{now - t_step:5.2f}s] {msg}")
        t_step = now

    try:
        r2 = __import__("win32com.client", fromlist=["Dispatch"]).Dispatch("FRRobot.FRCRobot")
        _mark("dispatch")
        r2.ConnectEx("localhost", False, 5, 2.0)
        _mark("connect")
        cmds = [f"ABORT {prog_name}"]
        if prev_prog and prev_prog != prog_name:
            cmds.append(f"ABORT {prev_prog}")
        # ⚠ **必须按「注册名」ABORT**（2026-11-30 实测）：控制器注册的是
        # `PROGRAM` 行里的名字（无下划线），而 `prog_name` 是 **.pc 文件名**
        # ⇒ `ABORT <文件名>` 回 “Task is not found” ⇒ **上一个程序永远停在
        # PAUSED** ⇒ 运动组一直被占 ⇒ 下一站随时 INTP-313。
        cmds.append(f"ABORT {tp_name(run_name or prog_name)}")
        # ⚠ **三个名字必须解耦**（2026-11-28 实测踩出来的）：
        #   - 清单 id（可读、带下划线）：boundary_001
        #   - **.pc 文件名**：跟 .KL 同名 ⇒ boundary_001.pc（ktrans 按**文件名**落盘，
        #     不按程序名！）⇒ COPY 用它
        #   - **控制器注册名**：程序内部名 ⇒ BOUNDARY001（FANUC TP 不允许下划线，
        #     ktrans 遇到下划线直接报 `Id expected.`）⇒ Programs.Item 用它
        # 之前把后两者混成一个 ⇒ COPY 报 "File not found" + Run 报
        # "Program does not exist"，看着像「控制器不认程序」。
        # ⚠ **两个名字**（2026-11-28 实测）：
        #   - `prog_name` = **.pc 文件名**（COPY 用它，来自 .KL 文件名）
        #   - `run_name`  = **控制器注册名**（= .pc 内部程序名，来自 .KL 的
        #     `PROGRAM` 行）⇒ 两者不同！实测：文件 sem_arm_down_0000.pc 的
        #     内部程序名是 SEMARMDO0000 ⇒ 用文件名去 Run ⇒
        #     "Program does not exist"。
        pc_file = prog_name.lower()
        run_name = run_name or prog_name
        # ⚠ KCL 语法：`DELETE FILE MD:<x>.pc`（**不是** `DELETE MD:<x>.pc` ——
        # 后者是 "Undefined parse syntax error." ⇒ 旧程序没被删 ⇒
        # `COPY ... OVERWRITE` 也不替换 ⇒ 控制器**一直跑旧程序** ⇒
        # 症状是「程序发了但不动 / 动到别处 / 参数不生效」。
        # 2026-11-28 本机实测：控制器里 KC01 的 size=236 字节，而 UD1 的
        # kc01.pc=247 字节 ⇒ 跑的是旧版本（差的 11 字节正是去掉 WRITE）。
        cmds += [f"DELETE FILE MD:{pc_file}.pc",
                 f"COPY UD1:{pc_file}.pc MD: OVERWRITE",
                 "RESET",            # ← 清 MCTL-003，否则 MOVE 直接 INTP-313
                 "SET VAR $RMT_MASTER=1"]
        for cmd in cmds:
            try:
                r2.KCL(cmd, 3.0)
                log.append(f"KCL {cmd!r} ok")
            except Exception as e:  # noqa: BLE001
                log.append(f"KCL {cmd!r} note {str(e)[:60]}")
        _mark("kcl-batch")
        time.sleep(3.0)  # ← COPY 后等一拍：否则 PROG-040（.pc 未装载完）
        #   ⚠ 1.5s 实测不够（间歇性失败：同一目标有时成有时败）⇒ 3.0s
        _mark("sleep3")
        try:
            invoke_method(r2.Programs.Item(tp_name(run_name)), "Run", -1, 1, 0)
            log.append(f"Run {run_name} fired")
        except Exception as e:  # noqa: BLE001
            log.append(f"Run {prog_name} FAIL {str(e)[:80]}")
        _mark("run")
    except Exception as e:  # noqa: BLE001
        log.append(f"fire FAIL {type(e).__name__} {str(e)[:80]}")
    finally:
        # 释放这条连接（每次发射一条 ⇒ 跑 1000 点就是 1000 条 ⇒ 会漏进程）
        release_conn(locals().get("r2"))
        pythoncom.CoUninitialize()


def smoke(r) -> int:
    rb = readback(r)
    print(json.dumps(rb, indent=2))
    ok = len(rb.get("j_deg", [])) == 6 and (
        rb.get("xyzwpr_f2") or rb.get("xyzwpr_f6"))
    print("SMOKE", "OK" if ok else "INCOMPLETE")
    return 0 if ok else 1


def run_all(r, only: str | None, dataset: Path | None = None, max_n: int | None = None,
            ident: dict | None = None, skip_existing: bool = False,
            home_each: bool = False) -> int:
    import win32com.client  # noqa: F401  (parent already imported via Dispatch)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    dataset = dataset or (OUT_DIR / "kin_calib.jsonl")
    results: dict[str, dict] = {}

    only_set = {s.strip() for s in only.split(",")} if only else None
    prev_prog: str | None = None
    log_path = _log_path(ident)
    # ⚠ **续跑**：已采到（arrived=true）的点**直接跳过**（2026-11-30 新增）。
    # 为什么必须：采集是**长时段**作业 ⇒ 中途控制器要重启（TP 使能 / 断电）
    # ⇒ 续跑若重采已有点 ⇒ 每个点 ~10s ⇒ 白花几小时。
    done_ids: set[str] = set()
    limit_ids: set[str] = set()
    if skip_existing and dataset and dataset.exists():
        for ln in dataset.read_text(encoding="utf-8").splitlines():
            try:
                it = json.loads(ln)
            except Exception:  # noqa: BLE001
                continue
            if it.get("arrived"):
                done_ids.add(str(it.get("id")))
            elif any("MOTN-017" in d for d in (it.get("diag") or [])):
                # ⚠ **限位失败是确定性的**（2026-11-30 新增）：`MOTN-017 Limit error`
                # ⇒ 这个姿态**到不了** ⇒ 重试只是白花时间（实测每个 ~22s：
                # 回零位 + 一次失败尝试）⇒ 续跑时**直接跳过**。
                limit_ids.add(str(it.get("id")))
        print(f"续跑：已到位 {len(done_ids)} 个点、限位到不了 {len(limit_ids)} 个点将被跳过",
              flush=True)
    todo = poses()
    if max_n is not None and max_n >= 0:
        todo = todo[:max_n]
    # 开局清扫：上一轮/上一次会话残留的 PAUSED 任务会**占住运动组**
    # ⇒ 不清的话，后面每一站都会 INTP-313 + PROG-040（看着像控制器坏了）。
    sweep_log: list[str] = []
    sweep_abort(pose_ids(todo), sweep_log)
    def active_tasks() -> list[str]:
        """PRGSTATE 里处于 PAUSED/RUNNING 的任务名（不含内置任务）。"""
        builtin = {"USR_EVT2", "PSCOLD", "SYRSRUTL", "ATSHELL", "SWIMSET", "SYSTEM"}
        try:
            body = _http_prgstate("127.0.0.1", _web_port())
        except Exception:  # noqa: BLE001
            return []
        out = []
        pat = chr(92) + "b([A-Za-z][A-Za-z0-9_]{1,15})" + chr(92) + "s+(PAUSED|RUNNING)" + chr(92) + "b"
        for mm in re.finditer(pat, body):
            if mm.group(1).upper() not in builtin:
                out.append(mm.group(1))
        return out

    def release_program(reg_name: str, max_s: float = 5.0) -> bool:
        """**释放运动组**：按**注册名** ABORT 掉刚跑完的程序，并等它真的消失。

        为什么必须（2026-11-30 本机实测）：
        控制器上**每个程序跑完都停在 PAUSED**（`… PAUSED @ 23`，即 MOVE 那一行）
        ⇒ 程序不 END ⇒ **运动组一直被占** ⇒ 控制器随即进入「TP 已使能」状态
        ⇒ 下一站的运动被拒：`INTP-313 Motion statement failed` +
        **`MCTL-001 TP is enabled`** ⇒ 看着像「姿态不可达」，其实是**上一站没释放**。

        ⇒ 每站到位后立刻：ABORT（按注册名）→ 等 PRGSTATE 里不再有它。
        """
        if not reg_name:
            return False
        try:
            conn = CONN.get()
        except Exception:  # noqa: BLE001
            return False
        for cand in (reg_name, tp_name(reg_name)):
            try:
                conn.KCL(f"ABORT {cand}", 3.0)
            except Exception:  # noqa: BLE001
                pass
        want = tp_name(reg_name)
        t0 = time.time()
        while time.time() - t0 < max_s:
            tasks = tasks_or_none()
            if tasks is None or not any(t.upper() == want for t in tasks):
                return True
            time.sleep(0.3)
        return False

    def tasks_or_none() -> list[str] | None:

        """PRGSTATE 里的活跃任务；**读不到时返回 None**（≠「没有任务」）。

        为什么必须区分（2026-11-30 新增）：「快速失败」判据靠
        「目标程序已经不在跑 ⇒ 控制器拒了这次运动」⇒ 若把「PRGSTATE 读失败」
        当成「没有任务」⇒ 会把**正在运动**的站误判成失败 ⇒ 白白重试。
        """
        builtin = {"USR_EVT2", "PSCOLD", "SYRSRUTL", "ATSHELL", "SWIMSET", "SYSTEM"}
        try:
            body = _http_prgstate("127.0.0.1", _web_port())
        except Exception:  # noqa: BLE001
            return None
        out = []
        pat = chr(92) + "b([A-Za-z][A-Za-z0-9_]{1,15})" + chr(92) + "s+(PAUSED|RUNNING)" + chr(92) + "b"
        for mm in re.finditer(pat, body):
            if mm.group(1).upper() not in builtin:
                out.append(mm.group(1))
        return out

    def wait_still(max_s: float = 40.0) -> bool:
        """等**机器人静止**（连续两帧回读一致，容差 1e-3°）。

        ⚠ **不要再等「PRGSTATE 里没有活跃任务」**（2026-11-30 本机实测）：
        控制器上**每个程序跑完都停在 PAUSED**（`… PAUSED @ 23`，即 MOVE 那一行）
        ⇒ PRGSTATE 里**永远**有上一个程序 ⇒ 旧判据**每站都等满 40s 超时**
        ⇒ 1176 站光这一项就多花 **13 小时**。
        ⇒ 权威判据 = **机器人不动了**（回读稳定）；
        运动组由 `ABORT <注册名>` 释放（见 fire_run）。
        """
        t0 = time.time()
        last = None
        stable = 0
        while time.time() - t0 < max_s:
            try:
                j = (readback_safe(CONN) or {}).get("j_deg")
            except Exception:  # noqa: BLE001
                j = None
            # ⚠ **比容差，不比相等**：回读带噪声（0.0 与 -4.4e-06 交替）
            # ⇒ `j == last` 永远为假。
            if j and last is not None and len(j) == len(last) and all(
                    abs(a - b) <= 1e-3 for a, b in zip(j, last)):
                stable += 1
                if stable >= 2:
                    return True
            else:
                stable = 0
            if j:
                last = j
            time.sleep(0.5)
        return False

    home_seq = 0
    t_run = time.time()
    # ⚠ **这两个标志要跨站保持**（2026-11-30 实测的性能坑）：
    # 原来它们在**站循环里面**被重新初始化成 True ⇒ **每站都回零位**
    # ⇒ 每站多 ~4.5s（零位程序一次发射）⇒ 1176 站多花 **1.5 小时**；
    # 而且回零位会把起点姿态改掉（多一个变量）。
    # ⇒ 语义按注释来：首站回一次；之后**只在上一站没到位时**回。
    need_home = True
    prev_failed = True   # 首站先清一次
    for item in todo:
        if isinstance(item, dict):
            prog_name = str(item["id"])
            target = item["j_deg"]
            kl_name = str(item.get("kl") or prog_name)
            run_name = str(item.get("prog") or prog_name)
        else:
            prog_name, target = item
            kl_name = prog_name
            run_name = prog_name
        if only_set and prog_name not in only_set:
            continue
        if prog_name in done_ids:
            continue
        if prog_name in limit_ids:
            continue
        # 换站守卫：先确认机器人已静止
        t_pre = time.time()
        wait_still()
        t_wait = time.time() - t_pre
        arrived, rb, good_rb = False, None, None
        tp_enabled = False
        for attempt in range(1, 5):
            # **每站前都清扫**：上一站若卡在 PAUSED（占着运动组），后面全灭。
            # 只在开局清一次是不够的（2026-11-28 实测：93 站里只有 2 站到位，
            # 全卡在第一个 PAUSED 之后）。这里只清「非内置的活跃任务」。
            # ⚠ 清扫要 ~8s ⇒ 只在**上一站没到位**时清（正常连拍时运动组是空的）。
            if attempt == 1 and prev_failed:
                sweep_abort([], None)
            # **每站前先回零位**：从「伸展/奇异」姿态出发，控制器会拒绝运动
            # （INTP-313，无其它错误信息）⇒ 看着像「程序不对」，实际是
            # 「起点姿态走不通」。零位永远可达 ⇒ 先回零位再进目标。
            # 2026-11-28 实测：从 J2=60/J3=-60 的伸展姿态出发，J1+30 直接
            # INTP-313；先回零位后同一程序 5.9s 到位。
            #
            # ⚠ 但**每站都回零位太慢**（每站多 ~12s，93 站多 20 分钟）⇒
            # 只在「上一站没到位 / 上一站异常」时才回（那才是运动组被占、
            # 起点姿态可疑的情形）。正常连拍时，上一站本身就是合法起点。
            # ⚠ **每站都回零位**（2026-11-28 定案）：上一站的终点姿态**可能**
            # 让下一站走不通（控制器直接拒运动，INTP-313 无其它信息）⇒
            # 「只在失败时回零位」会导致连拍大面积失败（实测 10 站 0 到位）。
            # 每站多 ~12s，换来可靠。
            # ⚠ **只在「上一站没到位」时回零位**（2026-11-28 定案）：
            # 每站都回零位会多花 ~15s/站，且回零位本身可能因起点姿态被拒
            # ⇒ 反而更容易失败。正常连拍时上一站的终点就是合法起点。
            if attempt == 1 and target != [0.0] * 6 and (need_home or home_each):
                home = [0.0] * 6
                home_name = f"{_HOME_POSE}{home_seq % _HOME_COPIES:03d}"
                home_seq += 1
                th2 = threading.Thread(target=fire_run, args=(home_name, [], prev_prog, home_name),
                                       daemon=True)
                th2.start()
                th2.join(timeout=30)
                # ⚠ **回零位必须确认到位**：没到位就发下一指令 ⇒ 起点不对 ⇒
                # 运动被拒（INTP-313，无其它信息）⇒ 表现为「间歇性失败」。
                home_ok = False
                for _try in range(2):
                    t_home = time.time()
                    while time.time() - t_home < 15:
                        try:
                            rb_h = readback_safe(CONN)
                        except Exception:  # noqa: BLE001
                            rb_h = None
                        # ⚠ **回零位的容差要宽**（2026-11-30 实测）：这台机器的**零位本身
                        # 就有 ~0.005° 的偏移**（回读零位：J1=-0.003°、J5=-0.0045°…）
                        # ⇒ 用 0.005° 判「已回零」⇒ 常常**永远不满足** ⇒
                        # 每站白等 2×15s（回零位确认超时）⇒ 单站从 10s 涨到 23s。
                        # ⇒ 回零位的目的是「到一个已知起点」，不是「精确到 0」⇒ 容差 0.05°。
                        if rb_h and rb_h.get("j_deg") and all(
                                abs(a - b) <= 0.05 for a, b in zip(rb_h["j_deg"], home)):
                            home_ok = True
                            break
                        time.sleep(0.8)
                    else:
                        continue
                    # ⚠⚠ **回零位程序跑完/卡住后必须 ABORT 它**（2026-11-28 实测）：
                    # HOME 程序常卡在 `PAUSED`（第 23 行 = MOVE）⇒ 机器人虽已到零位，
                    # 但**任务仍占着运动组** ⇒ 紧接着的目标程序被 `PROG-040` 拒
                    # ⇒ 整批 0 到位。⇒ 到位后立刻 ABORT 释放。
                    try:
                        import win32com.client
                        rr = win32com.client.Dispatch("FRRobot.FRCRobot")
                        rr.ConnectEx("localhost", False, 5, 2.0)
                        for nm in (home_name, tp_name(home_name)):
                            try:
                                rr.KCL(f"ABORT {nm}", 3.0)
                            except Exception:  # noqa: BLE001
                                pass
                    except Exception:  # noqa: BLE001
                        pass
                    break
                if not home_ok:
                    # ⚠ **回零位没成功 ⇒ 这一站不能做**（2026-11-30 新增）：
                    # 起点不确定 ⇒ 这一站的失败会被**误归因**（看着像「姿态不可达」，
                    # 其实是起点不对）⇒ 实测把 J3 的负向限位探歪了。
                    # ⇒ 直接跳过本站（记下来），不猜。
                    print(f"  [skip] {prog_name}: 回零位未确认（起点不可信）⇒ 跳过本站", flush=True)
                    break
            t_home_done = time.time() - t_pre
            # 记下**尝试前**的姿态 ⇒ 之后能判「纹丝不动」
            try:
                last_j = (readback_safe(CONN) or {}).get("j_deg")
            except Exception:  # noqa: BLE001
                last_j = None
            log: list[str] = []
            log_off = _log_size(log_path)
            th = threading.Thread(target=fire_run, args=(kl_name, log, prev_prog, run_name),
                                  daemon=True)
            t_launch = time.time()
            th.start()
            th.join(timeout=30)
            t_fire = time.time() - t_pre
            print(f"    launch->join {time.time()-t_launch:.2f}s", flush=True)
            for ln in log:
                print("  ", ln, flush=True)
            t0 = time.time()
            last_j = None
            idle = 0           # 连续「目标程序不在跑」的次数
            fail_fast = False  # 控制器**拒了这次运动**（快速失败）
            diag: list[str] = []
            # ⚠ **回读窗口要够长**（2026-11-28 实测）：10 秒不够 —— 慢速大角
            # 运动未完成就判「没到位」⇒ 重试又打断它 ⇒ 永远到不了（症状：停在
            # 中途姿态）。⇒ 30s。
            while time.time() - t0 < 30:
                try:
                    # ⚠ **连接复用，失败才重建**（2026-11-30 修进程泄漏）：
                    # 旧写法每次回读都新建一条 COM 连接 ⇒ 一站能攒几十条
                    # ⇒ 跑 1000 点会漏几百个 `frrobot.exe`。现在复用批内那条
                    # 连接；读不到就重建一次（后台线程反复 CoInitialize/
                    # CoUninitialize 会把主线程那条连接弄失效，这是已知情形）
                    # ⇒ 别把「连接死了」误读成「姿态没到」。
                    rb = readback_safe(CONN)
                except Exception as e:  # noqa: BLE001
                    rb = None
                    print(f"  [readback err] {type(e).__name__}: {str(e)[:200]}", flush=True)
                if rb and rb.get("j_deg"):
                    last_j = rb["j_deg"]
                if rb and rb.get("j_deg") and len(rb["j_deg"]) == 6 and all(
                        abs(a - b) <= 0.005 for a, b in zip(rb["j_deg"], target)):
                    arrived = True
                    # ⚠⚠ **到位后先等机器人「静止」再取最终读数**（2026-11-30 实测）：
                    # 一次 `readback()` 里**关节先读、笛卡尔后读** ⇒ 机器人还在微动时
                    # 两者来自**不同时刻** ⇒ 位置残差假大（本机实测：关节回读差 0.003°
                    # × 2100mm 半径 ⇒ 假残差 0.11mm，直接把 0.05mm 门顶穿）。
                    # ⇒ 判据：连续两次回读的关节**逐轴差 ≤2e-4°**（已静止）才取最终值。
                    settled = None
                    t_settle = time.time()
                    while time.time() - t_settle < 3.0:
                        time.sleep(0.25)
                        rb2 = readback_safe(CONN)
                        j2 = (rb2 or {}).get("j_deg")
                        if not j2 or len(j2) != 6:
                            continue
                        if all(abs(a - b) <= 2e-4 for a, b in zip(j2, rb["j_deg"])):
                            settled = rb2
                            break
                    good_rb = settled or rb     # ← 最终读数（静止优先）
                    break
                # ⚠ **快速失败**（2026-11-30 新增）：控制器**拒运动**时
                # （限位 MOTN-017 / 路径 INTP-313），日志里会**当场**出现错误行
                # ⇒ 看到就停 ⇒ 不必把 30s 窗口等满（一个不可达姿态重试 4 次
                # 要 ~2.5 分钟 ⇒ 跑 1000 点会浪费几小时）。
                # ⚠ **只看 INTP-/MOTN-/SRVO-/MCTL-**：`DIAG-xxx`（减速机负载偏高）
                # 在**成功到位**时也会出现 ⇒ 不能当失败判据。
                diag = _log_diag(log_path, log_off)
                if _log_fatal(diag):
                    fail_fast = True
                    break
                tasks = tasks_or_none()
                if tasks is not None and not tasks and (time.time() - t0) > 8:
                    idle += 1
                    if idle >= 3:
                        fail_fast = True
                        break
                else:
                    idle = 0
                time.sleep(1.0)
            # ⚠ **不要在这里判「不可达」**：2026-11-28 实测，这个判据会**误杀**
            # 正在运动的站（回读恰好与尝试前一致的一瞬 ⇒ 被判成「没动」⇒ 放弃）。
            # ⇒ 不可达只由**离线**判据（生成器的 reach_ok）负责；采集端老老实实
            # 重试到位。
            if not diag:
                diag = _log_diag(log_path, log_off)
            t_win = time.time() - t0
            print(f"    窗口 {t_win:.1f}s（回零位+前置 {t_home_done:.1f}s）", flush=True)
            print(f"[{prog_name}] attempt {attempt}: arrived={arrived} "
                  f"j={rb.get('j_deg') if rb else None} ({time.time()-t0:.1f}s) "
                  f"fail_fast={fail_fast} diag={diag[-2:] if diag else []}", flush=True)
            if arrived:
                release_program(run_name)
                break
            # ⚠ **限位错误不重试**（2026-11-30 新增）：MOTN-017 = 关节限位 ⇒
            # **确定性** ⇒ 重试 4 次也是同一个结果 ⇒ 每次白花 ~40s。
            # ⇒ 记下证据、跳过剩余重试（姿态进「不可达名单」）。
            if any("MOTN-017" in d for d in diag):
                print(f"  [skip-retry] {prog_name}: 限位错误（MOTN-017）⇒ 不重试", flush=True)
                break
            # ⚠ **TP 使能（MCTL-001）⇒ 整批停**（2026-11-30 新增）：
            # 控制器进了「TP 已使能」⇒ **所有**远程运动都被拒 ⇒ 再跑下去
            # 每一站都是同样的失败（实测：整个批次全灭）。
            # ⇒ 这种状态**只能重启工位**才能清（关 IE 面板/杀 GUI 都不够）
            # ⇒ 这里停下、留好现场（已采到的行已落盘）⇒ 重启后 `--skip-existing` 续跑。
            if any("MCTL-001" in d for d in diag):
                print(f"  [FATAL] {prog_name}: MCTL-001 TP is enabled ⇒ 控制器进入 TP 使能态，"
                      f"远程运动全被拒 ⇒ **停批**（已采到的已落盘；重启工位后用 --skip-existing 续跑）",
                      flush=True)
                tp_enabled = True
                break
            # ⚠ **等上一站真正停下**：控制器是异步的 ⇒ 本站发指令时上一站
            # 还在运动 ⇒ 表现为「停在别的姿态」（2026-11-28 实测：停在
            # [122.8, 58.8, -58.8, …] 这种上一站的中途姿态）。
            # ⇒ 换站前连续两次回读一致（= 已静止）才继续。

        # ⚠ **TP 使能 ⇒ 停批**（见上）：剩下每一站都会被同样地拒 ⇒ 不再浪费时段
        if tp_enabled:
            break

        # 下一站是否需要回零位：这一站没到位 ⇒ 起点可疑 ⇒ 先回零位
        need_home = not arrived
        prev_failed = not arrived

        # ⚠ **用判定成功那一刻的读数**（不是最后一次）：控制器异步 ⇒ 判定后
        # 机器人可能继续动 ⇒ 存最后一帧会得到「关节≠目标却 arrived=True」的
        # 行 ⇒ 事后对拍会出现莫名其妙的 12mm 残差（2026-11-28 实测）。
        if good_rb:
            rb = good_rb
        if rb or not arrived:
            # ⚠ **没到位的站也要留记录**（2026-11-30 新增）：不留 ⇒ 事后看不出
            # 「这个点试过、失败了、为什么失败」⇒ 不悬空。
            # （`j_deg` 取最后一次读数；到位判据看 `arrived`，门禁用 `--require-arrived` 过滤。）
            rb = rb or {}
            rec = {
                "id": prog_name,
                "target_j_deg": target,
                "j_deg": rb.get("j_deg"),
                "xyzwpr_f2": rb.get("xyzwpr_f2"),
                "xyzwpr_f2_config": rb.get("xyzwpr_f2_config"),
                "xyzwpr_f6": rb.get("xyzwpr_f6"),
                "xyzwpr_f6_config": rb.get("xyzwpr_f6_config"),
                # `cfg` 别名：仓库侧 `rgx kin selrate` 读 `cfg` 字段（字符串）。
                # ⚠ 口径：**要带完整的三段 turn**（`N U T, 0, 0, 0`）——
                #   只截前三段字母会让 selrate 直接拒收
                #   （`bad config turns: missing turn 1`）⇒ 采集出来的文件喂不进选解判据。
                "cfg": (str(rb.get("xyzwpr_f2_config") or "").strip() or None),
                "arrived": arrived,
                "diag": diag if not arrived else [],
                "fail_fast": bool(fail_fast),
                "frame_ctx": rb.get("frame_ctx"),
                "ts": datetime.now(timezone.utc).isoformat(timespec="seconds"),
                "source": "FRRobot.FRCRobot COM CurPosition.Group(1)",
            }
            # **身份随行**：证据自带出处（哪台控制器、哪个机型、哪个工位）。
            # 缺了它，采错机型的数据会「看起来很对但全错」——
            # 事后没人能分辨那份数据是哪台机器采的。
            if ident:
                rec["identity"] = ident
            results[prog_name] = rec
            print(f"  {prog_name} -> j={rec['j_deg']} "
                  f"f2={rec['xyzwpr_f2']} f6={rec['xyzwpr_f6']}", flush=True)

        # 增量落盘：控制器随时会死（ESET 死亡钟），一姿一写不丢已采。
        old: dict[str, dict] = {}
        if dataset.exists():
            for ln in dataset.read_text(encoding="utf-8").splitlines():
                try:
                    it = json.loads(ln)
                    old.setdefault(it["id"], it)
                except Exception:  # noqa: BLE001
                    pass
        # 到点记录优先：后写的失败记录不冲掉先前 arrived 记录。
        merged = dict(old)
        for k, v in results.items():
            if v.get("arrived") or k not in merged or not merged[k].get("arrived"):
                merged[k] = v
        dataset.write_text(
            "\n".join(json.dumps(merged[k], ensure_ascii=False) for k in sorted(merged)) + "\n",
            encoding="utf-8")
        prev_prog = run_name   # ⚠ 要**注册名**（不是清单 id）⇒ 下一站才能 ABORT 掉它
        print(f"  [{len(results)}/{len(todo)}] {prog_name} 用时 {time.time()-t_run:.1f}s"
              f"（累计 {time.time()-t_run:.0f}s，均 {((time.time()-t_run)/max(1,len(results))):.1f}s/站；"
              f"等静止 {t_wait:.1f}s + 发射 {t_fire:.1f}s）",
              flush=True)

    # 合并进数据集（已有 id 保留旧记录，append-only 另存本次）
    old: dict[str, dict] = {}
    if dataset.exists():
        for ln in dataset.read_text(encoding="utf-8").splitlines():
            try:
                it = json.loads(ln)
                old.setdefault(it["id"], it)
            except Exception:  # noqa: BLE001
                pass
    run_log = OUT_DIR / f"kin_calib_run_{datetime.now().strftime('%Y%m%d_%H%M%S')}.jsonl"
    run_log.write_text(
        "\n".join(json.dumps(v, ensure_ascii=False) for v in results.values()) + "\n",
        encoding="utf-8")
    merged = dict(old)
    for k, v in results.items():
        if v.get("arrived") or k not in merged or not merged[k].get("arrived"):
            merged[k] = v
    dataset.write_text(
        "\n".join(json.dumps(merged[k], ensure_ascii=False) for k in sorted(merged)) + "\n",
        encoding="utf-8")

    ok = sum(1 for v in results.values() if v.get("arrived"))
    print(f"\ndataset: {dataset}  merged={len(merged)}  "
          f"this-run={len(results)}  arrival-verified={ok}")
    # 收尾：释放批内那条 COM 连接（别把 `frrobot.exe` 留在机器上）。
    CONN.close()
    print(f"COM 连接：整批复用 {CONN.created} 条（复用器计数），已释放", flush=True)
    return 0 if (results and ok == len(results)) else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--gen", action="store_true")
    ap.add_argument("--compile", action="store_true")
    ap.add_argument("--smoke", action="store_true")
    ap.add_argument("--run", action="store_true")
    ap.add_argument("--only", default=None, help="pose id(s), comma-separated: KC03 or KC01,KC02")
    ap.add_argument(
        "--out",
        default=None,
        help="回读结果写哪（默认 OUT_DIR/kin_calib.jsonl）；批量对拍建议另写一个文件，别覆盖既有数据集",
    )
    ap.add_argument(
        "--max",
        type=int,
        default=None,
        help="只跑前 N 个姿态（时段不够时按优先级分批：判定组在前）",
    )
    ap.add_argument(
        "--poses",
        default=None,
        help="姿态表 JSONL（每行 id + j_deg[6]）；给了就用文件替掉内置 POSES 表 —— "
             "批量对拍点用 scripts/gen_bulk_poses.py 产的 index.jsonl",
    )
    ap.add_argument(
        "--home-each",
        action="store_true",
        help="每站前都**回零位并确认**（限位探针用：起点必须确定，否则失败会误归因）",
    )
    ap.add_argument(
        "--skip-existing",
        action="store_true",
        help="续跑：已采到（arrived=true）的点直接跳过（长时段作业重启后用）",
    )
    ap.add_argument(
        "--expect-model",
        default=None,
        help="期望机型（如 M-900iB/330L）：与当前控制器的实际机型不符就**拒跑**。"
             "采错机型不报错、只是错 ⇒ 用闸门把它挡在采集之前。",
    )
    ap.add_argument(
        "--force",
        action="store_true",
        help="机型不符仍然采集（须在文档里写明用的是哪台机器）",
    )
    ap.add_argument(
        "--identity",
        action="store_true",
        help="只打印当前控制器的身份（机型/工位/pid）就退出 —— 采集前的体检",
    )
    ap.add_argument(
        "--preflight",
        action="store_true",
        help="采集前体检：身份 + ktrans + COM 回读 + RESET ⇒ 可采/不可采",
    )
    ap.add_argument(
        "--stage-ud1",
        action="store_true",
        help="把编译好的 .pc 拷进工位的 UD1（= 控制器 COPY 的来源）",
    )
    args = ap.parse_args()

    global POSES_OVERRIDE
    if args.poses:
        p = Path(args.poses)
        if not p.exists():
            print(f"FAIL poses file not found: {p}", file=sys.stderr)
            return 1
        POSES_OVERRIDE = load_poses_full(p)
        print(f"poses: {len(POSES_OVERRIDE)} 个（来自 {p}）")

    if args.gen:
        gen(BUILD_DIR)
    if args.compile:
        if compile_all(BUILD_DIR) != 0:
            return 1
    if args.stage_ud1:
        ident0 = controller_identity()
        wc = ident0.get("workcell")
        if not wc:
            print("FAIL 认领不到工位 ⇒ 不知道 UD1 在哪（先看 --identity）", file=sys.stderr)
            return 1
        ud1 = Path(wc) / "Robot_1" / "UD1"
        ud1.mkdir(parents=True, exist_ok=True)
        n = 0
        for pc in BUILD_DIR.glob("*.pc"):
            shutil.copy2(pc, ud1 / pc.name)
            n += 1
        print(f"staged {n} .pc -> {ud1}")
    if args.stage_ud1 and not (args.smoke or args.run):
        return 0
    if args.smoke or args.run or args.identity or args.preflight:
        ident = controller_identity()
        print("controller identity:", json.dumps(ident, ensure_ascii=False), flush=True)
        if args.identity:
            return 0
        if not check_model_gate(args.expect_model, ident) and not args.force:
            return 2
    if args.preflight:
        import win32com.client
        r = win32com.client.Dispatch("FRRobot.FRCRobot")
        r.ConnectEx("localhost", False, 5, 2.0)
        print("connected:", bool(r.IsConnected), flush=True)
        return preflight(r)
    if args.smoke or args.run:
        # ⚠ **单实例锁**（2026-11-30 新增）：同一台控制器同时只能有一个采集进程
        # ⇒ 否则两个进程抢运动组 ⇒ INTP-313 ⇒ 整个批次假失败。
        if not _acquire_lock("run" if args.run else "smoke"):
            return 3
        try:
            # ⚠ **采集前自动 stage .pc 进 UD1**：UD1 缺件 ⇒ `COPY UD1:…` 报
            # `File not found` ⇒ **回零位程序根本没跑** ⇒ 起点随机 ⇒ 整批失败。
            stage_ud1(poses_file=(Path(args.poses) if args.poses else None))
            import win32com.client
            r = win32com.client.Dispatch("FRRobot.FRCRobot")
            r.ConnectEx("localhost", False, 5, 2.0)
            print("connected:", bool(r.IsConnected), flush=True)
            if args.smoke:
                return smoke(r)
            ds = Path(args.out) if args.out else None
            return run_all(r, args.only, ds, args.max, ident, skip_existing=args.skip_existing,
                           home_each=args.home_each)
        finally:
            _release_lock()
    return 0


if __name__ == "__main__":
    sys.exit(main())
