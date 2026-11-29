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
import subprocess
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

KTRANS = Path(r"D:\program\roboguide\WinOLPC\bin\ktrans.exe")
OUT_DIR = Path(r"D:\roboguide-rust-data\kin_calib")
BUILD_DIR = Path(r"D:\roboguide-rust\build\kincalib")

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

TEMPLATE = """PROGRAM {name}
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
  WRITE('{name}-AT-POSE', CR)
END {name}
"""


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


POSES_OVERRIDE: list[tuple[str, list[float]]] | None = None


def poses() -> list[tuple[str, list[float]]]:
    """当前姿态表（`--poses` 可覆盖内置 POSES）。"""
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
    for name, j in poses():
        src = out / f"{name}.KL"
        src.write_text(
            TEMPLATE.format(
                name=name,
                j1=fmt(j[0]), j2=fmt(j[1]), j3=fmt(j[2]),
                j4=fmt(j[3]), j5=fmt(j[4]), j6=fmt(j[5]),
            ),
            encoding="ascii",
        )
        print(f"wrote {src}")


def compile_all(out: Path) -> int:
    if not KTRANS.exists():
        print(f"FAIL ktrans not found: {KTRANS}", file=sys.stderr)
        return 1
    for name, _ in poses():
        kl = out / f"{name}.KL"
        r = subprocess.run([str(KTRANS), str(kl)], capture_output=True, text=True,
                           encoding="utf-8", errors="replace", timeout=60, cwd=out)
        pc = out / f"{name.lower()}.pc"
        ok = pc.exists() and r.returncode == 0 and "successful" in r.stdout.lower()
        print(f"ktrans {name}: rc={r.returncode} pc={'OK' if pc.exists() else 'MISSING'}")
        if not ok:
            print(r.stdout[-400:], r.stderr[-400:], file=sys.stderr)
            return 1
    return 0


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


def fire_run(prog_name: str, log: list[str], prev_prog: str | None = None) -> None:
    """fresh COM connection per attempt (main-thread object is apartment-bound).

    配方 = g23_com_run.py 原方：ABORT 前任务（不杀则占运动组 → 后续 MOVE TO
    报 INTP-313）→ DELETE MD: 旧件 → COPY → Run。"Task is not found" 是
    ABORT 的常态回包，不是错误。
    """
    import pythoncom
    pythoncom.CoInitialize()
    try:
        r2 = __import__("win32com.client", fromlist=["Dispatch"]).Dispatch("FRRobot.FRCRobot")
        r2.ConnectEx("localhost", False, 5, 2.0)
        cmds = [f"ABORT {prog_name}"]
        if prev_prog and prev_prog != prog_name:
            cmds.append(f"ABORT {prev_prog}")
        cmds += [f"DELETE MD:{prog_name.lower()}.pc",
                 f"COPY UD1:{prog_name.lower()}.pc MD: OVERWRITE",
                 "SET VAR $RMT_MASTER=1"]
        for cmd in cmds:
            try:
                r2.KCL(cmd, 3.0)
                log.append(f"KCL {cmd!r} ok")
            except Exception as e:  # noqa: BLE001
                log.append(f"KCL {cmd!r} note {str(e)[:60]}")
        try:
            invoke_method(r2.Programs.Item(prog_name), "Run", -1, 1, 0)
            log.append(f"Run {prog_name} fired")
        except Exception as e:  # noqa: BLE001
            log.append(f"Run {prog_name} FAIL {str(e)[:80]}")
    except Exception as e:  # noqa: BLE001
        log.append(f"fire FAIL {type(e).__name__} {str(e)[:80]}")
    finally:
        pythoncom.CoUninitialize()


def smoke(r) -> int:
    rb = readback(r)
    print(json.dumps(rb, indent=2))
    ok = len(rb.get("j_deg", [])) == 6 and (
        rb.get("xyzwpr_f2") or rb.get("xyzwpr_f6"))
    print("SMOKE", "OK" if ok else "INCOMPLETE")
    return 0 if ok else 1


def run_all(r, only: str | None, dataset: Path | None = None, max_n: int | None = None) -> int:
    import win32com.client  # noqa: F401  (parent already imported via Dispatch)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    dataset = dataset or (OUT_DIR / "kin_calib.jsonl")
    results: dict[str, dict] = {}

    only_set = {s.strip() for s in only.split(",")} if only else None
    prev_prog: str | None = None
    todo = poses()
    if max_n is not None and max_n >= 0:
        todo = todo[:max_n]
    for prog_name, target in todo:
        if only_set and prog_name not in only_set:
            continue
        arrived, rb = False, None
        for attempt in range(1, 5):
            log: list[str] = []
            th = threading.Thread(target=fire_run, args=(prog_name, log, prev_prog), daemon=True)
            th.start()
            th.join(timeout=30)
            for ln in log:
                print("  ", ln, flush=True)
            t0 = time.time()
            while time.time() - t0 < 10:
                try:
                    rb = readback(r)
                except Exception:  # noqa: BLE001
                    rb = None
                if rb and rb.get("j_deg") and all(
                        abs(a - b) <= 0.005 for a, b in zip(rb["j_deg"], target)):
                    arrived = True
                    break
                time.sleep(1.0)
            print(f"[{prog_name}] attempt {attempt}: arrived={arrived} "
                  f"j={rb.get('j_deg') if rb else None} ({time.time()-t0:.1f}s)", flush=True)
            if arrived:
                break

        if rb:
            rec = {
                "id": prog_name,
                "target_j_deg": target,
                "j_deg": rb.get("j_deg"),
                "xyzwpr_f2": rb.get("xyzwpr_f2"),
                "xyzwpr_f2_config": rb.get("xyzwpr_f2_config"),
                "xyzwpr_f6": rb.get("xyzwpr_f6"),
                "xyzwpr_f6_config": rb.get("xyzwpr_f6_config"),
                "arrived": arrived,
                "frame_ctx": rb.get("frame_ctx"),
                "ts": datetime.now(timezone.utc).isoformat(timespec="seconds"),
                "source": "FRRobot.FRCRobot COM CurPosition.Group(1)",
            }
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
        prev_prog = prog_name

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
    args = ap.parse_args()

    global POSES_OVERRIDE
    if args.poses:
        p = Path(args.poses)
        if not p.exists():
            print(f"FAIL poses file not found: {p}", file=sys.stderr)
            return 1
        POSES_OVERRIDE = load_poses(p)
        print(f"poses: {len(POSES_OVERRIDE)} 个（来自 {p}）")

    if args.gen:
        gen(BUILD_DIR)
    if args.compile:
        if compile_all(BUILD_DIR) != 0:
            return 1
    if args.smoke or args.run:
        import win32com.client
        r = win32com.client.Dispatch("FRRobot.FRCRobot")
        r.ConnectEx("localhost", False, 5, 2.0)
        print("connected:", bool(r.IsConnected), flush=True)
        if args.smoke:
            return smoke(r)
        ds = Path(args.out) if args.out else None
        return run_all(r, args.only, ds, args.max)
    return 0


if __name__ == "__main__":
    sys.exit(main())
