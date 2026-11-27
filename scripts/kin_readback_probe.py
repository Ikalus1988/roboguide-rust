#!/usr/bin/env python3
"""回读口径探针（issue #2 / G3.1 前置）：一姿多口径回读，定性「位置与姿态旋转方向相反」。

背景：S4 数据集里 J3/J5 单轴姿态的**位置**与**姿态**旋转方向相反，差值恰为 2×关节角。
同一刚体不可能出现这种组合 ⇒ 至少有一个读数不是同一帧/同一口径（典型：姿态取的是
教点寄存器、位置取的是当前位姿；或 WPR 在工具/用户帧下报）。本脚本在 5 个姿态上把
COM 能读到的口径**全抓一遍**（`Formats(0..10)` 全量 + 关节 + 重复读 + 帧上下文），
一趟就能定性，不用重采 42 姿。

配方沿用 `scripts/kin_calib_sample.py` 已验证链条（FRRobot COM、memid 直调 Run、
ABORT 前置链、无 DELAY 姿态程序、一姿一写）；本脚本**只读**：不改控制器设置、
不写/删程序（只在需要走位时复用已在 UD1 里的 KCxx.pc）。

Usage:
  python scripts/kin_readback_probe.py --plan          # 只打印计划（无需控制器，任何机器可跑）
  python scripts/kin_readback_probe.py --selftest      # 零位锚点容差复现测试（离线）
  python scripts/kin_readback_probe.py                 # 5 姿 + 全口径回读 -> jsonl
  python scripts/kin_readback_probe.py --read-only     # 不动，只把当前态连读 3 次
  python scripts/kin_readback_probe.py --only KC11      # 只跑一姿
  python scripts/kin_readback_probe.py --out D:\\x.jsonl

输出真源目录 `D:\\roboguide-rust-data\\kin_calib\\`（数据不入库，数据政策）。
"""

import argparse
import json
import math
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

OUT_DIR = Path(r"D:\roboguide-rust-data\kin_calib")

# 与 S4 数据集同一批 id（kin_calib_sample.py 的 POSES 子集），覆盖：
# 零位锚点 / J2 单轴 / J3 单轴（矛盾现场）/ J4 过 TCP / J2×J3 耦合。
POSES = [
    ("KC01", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("KC08", [0.0, 30.0, 0.0, 0.0, 0.0, 0.0]),
    ("KC11", [0.0, 0.0, -30.0, 0.0, 0.0, 0.0]),
    ("KC15", [0.0, 0.0, 0.0, -30.0, 0.0, 0.0]),
    ("KC26", [0.0, 20.0, 20.0, 0.0, 0.0, 0.0]),
]

FORMAT_IDS = list(range(0, 11))  # 全量探测：不知道哪个 id 是哪个帧，就别只读 2 和 6

# 到点/零位/单轴判定统一容差（|Δj|≤0.005°，与 arrived 判据同）。
# 起因：到点回读 j3=-1.7e-05 ≠ 精确 0，旧 1e-9 精确匹配把 KC01 判不成零位样本，
# diagnose 直接跳过自洽性判别（2026-11-27 实测，issue #2）。
J_EPS_DEG = 0.005


# ---------- 纯离线部分（--plan 可跑） ----------

def plan() -> int:
    print("kin_readback_probe 计划（只读探针，不改控制器设置）")
    print(f"输出目录: {OUT_DIR}")
    print("前置: UD1 里已有 kin_calib_sample.py 生成的 KCxx.pc（否则先 --gen/--compile/拷入）")
    print()
    for pid, j in POSES:
        print(f"  {pid}: 目标 j = {j}")
        print(f"          ABORT {pid} -> DELETE MD:{pid.lower()}.pc -> "
              f"COPY UD1:{pid.lower()}.pc MD: OVERWRITE -> SET VAR $RMT_MASTER=1 -> Run(-1,1,0)")
        print(f"          到点后回读: IJoint(Formats(9)) + Formats({FORMAT_IDS[0]}..{FORMAT_IDS[-1]}) 全量 "
              f"+ 0.4s 后重读一次 + 帧上下文属性")
    print()
    print("判定（脚本自动打印）：")
    print("  对每个「只差一根轴」的姿态对，用姿态增量算出世界系旋转 R，")
    print("  再解 (R - I)(p0 - c) = Δp 得圆心 c 与残差；残差小 ⇒ 位置与姿态自洽，")
    print("  残差大（≈2·sin(θ/2)·半径）⇒ 两路读数不同口径/不同帧。")
    return 0


# ---------- 数学 ----------

def _rot(wpr):
    """FANUC XYZWPR -> 3x3，R = Rz(W)·Ry(P)·Rx(R)。"""
    w, p, r = (math.radians(v) for v in wpr)
    cw, sw = math.cos(w), math.sin(w)
    cp, sp = math.cos(p), math.sin(p)
    cr, sr = math.cos(r), math.sin(r)
    rz = [[cw, -sw, 0.0], [sw, cw, 0.0], [0.0, 0.0, 1.0]]
    ry = [[cp, 0.0, sp], [0.0, 1.0, 0.0], [-sp, 0.0, cp]]
    rx = [[1.0, 0.0, 0.0], [0.0, cr, -sr], [0.0, sr, cr]]

    def mul(a, b):
        return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]

    return mul(mul(rz, ry), rx)


def _mat_to_list(m):
    return [[float(v) for v in row] for row in m]


def _family_check(zero, family, k, fid):
    """整族判别：位置与姿态是否来自同一刚体。

    两姿永远能被某个 (R, c) 解释，所以必须**整族**（该轴所有样本）一起拟合：
    姿态给出每样本的世界系旋转 R_i = R_i·R0ᵀ，位置要求**同一个** c 满足
    Δp_i = (R_i - I)(p0 - c)。堆叠最小二乘求 c，残差大 ⇒ 两路读数不同口径/不同帧。

    返回 (ok, per_sample=[(id, j, resid_mm)], slope_deg_per_deg)。
    """
    import numpy as np

    zval = zero["formats"].get(fid, {})
    if not zval.get("xyzwpr"):
        return None, [], None
    p0 = np.array(zval["xyzwpr"][:3], dtype=float)
    r0 = np.array(_rot(zval["xyzwpr"][3:6]), dtype=float)

    rows, rhs, meta = [], [], []
    for rec in family:
        v = rec.get("formats", {}).get(fid, {})
        if not v.get("xyzwpr"):
            continue
        p1 = np.array(v["xyzwpr"][:3], dtype=float)
        rot = np.array(_rot(v["xyzwpr"][3:6]), dtype=float) @ r0.T  # 世界系增量
        a = rot - np.eye(3)
        rows.append(a)
        rhs.append(a @ p0 - (p1 - p0))
        meta.append((rec["id"], float(rec["j_deg"][k]), p1 - p0, rot))
    if len(rows) < 2:
        return None, [], None

    c, *_ = np.linalg.lstsq(np.vstack(rows), np.concatenate(rhs), rcond=None)
    out, worst = [], 0.0
    for rid, jval, dp, rot in meta:
        resid = float(np.linalg.norm((rot - np.eye(3)) @ (p0 - c) - dp))
        worst = max(worst, resid)
        out.append((rid, jval, resid))

    # 姿态每度转角（用于对照关节角，|slope|≈1 才是刚性回转）
    slope = None
    for rid, jval, dp, rot in meta:
        ang = math.degrees(math.acos(max(-1.0, min(1.0, (float(np.trace(rot)) - 1.0) / 2.0))))
        if abs(jval) >= J_EPS_DEG:
            slope = ang / abs(jval)
            break
    return worst <= 0.5, out, slope


def _zero_and_families(recs, eps=J_EPS_DEG):
    """零位锚点 + 单轴家族分组。

    |j| < eps 视为不动：到点回读有 1e-5 级伺服噪声（KC01 实测 j3=-1.7e-05），
    用精确等于 0 匹配会丢零位锚点。
    """
    zero = next((r for r in recs
                 if r.get("j_deg") and all(abs(v) < eps for v in r["j_deg"])), None)
    by_joint = {}
    for r in recs:
        nz = [i for i, v in enumerate(r.get("j_deg") or []) if abs(v) >= eps]
        if len(nz) == 1:
            by_joint.setdefault(nz[0], []).append(r)
    return zero, by_joint


def diagnose(recs, fid="2"):
    """对整份回读结果做「位置/姿态自洽性」判别并打印。"""
    zero, by_joint = _zero_and_families(recs)
    if not zero:
        print("  没有零位样本，跳过自洽性判别")
        return
    print(f"== 位置/姿态自洽性（口径 Formats({fid})，按关节族整族拟合） ==")
    if not by_joint:
        print("  没有「只动一根轴」的样本，无法整族判别")
    for k in sorted(by_joint):
        family = by_joint[k]
        ok, rows, slope = _family_check(zero, family, k, fid)
        if ok is None:
            print(f"  J{k + 1}: 样本不足或口径 {fid} 无数据（{len(family)} 姿）")
            continue
        worst = max(res for _, _, res in rows)
        slope_txt = f"{slope:.3f}" if slope is not None else "-"
        if slope is not None and slope < 0.5:
            verdict = ("平移型机构（平行连杆/四杆）：位置走圆、姿态不动 ⇒ "
                       "不是读数问题，刚性串联链建不出来，要按四杆建模")
        elif ok:
            verdict = "位置与姿态自洽（同一刚体，刚性回转）"
        else:
            verdict = (f"**不自洽**：同一 c 拟合不出位置（worst {worst:.1f}mm）⇒ "
                       "两路读数不同口径/不同帧，先核读回属性")
        print(f"  J{k + 1}: n={len(family)} 姿态每度转角={slope_txt} "
              f"位置残差 worst={worst:.2f}mm ⇒ {verdict}")
        for rid, jval, resid in rows:
            print(f"      {rid} j={jval:+.1f}° 残差 {resid:.2f}mm")
    print("  判读：|每度转角|≈1 且残差≈0 ⇒ 刚性回转，位置与姿态同口径；")
    print("        残差大（mm 级到百 mm 级）⇒ 姿态读数不是当前位姿（教点/寄存器/别的帧）。")


# ---------- COM 部分（只有真跑时才 import） ----------

def invoke_method(obj, name, *args):
    """vtable-only 方法（IProgram.Run）按 memid 直调，lcid 用字面量 0。"""
    import pythoncom

    tinfo = obj._oleobj_.GetTypeInfo()
    for i in range(tinfo.GetTypeAttr().cFuncs):
        fdesc = tinfo.GetFuncDesc(i)
        names = tinfo.GetNames(fdesc.memid)
        if names and names[0] == name:
            return obj._oleobj_.Invoke(fdesc.memid, 0, pythoncom.DISPATCH_METHOD, *args)
    raise AttributeError(f"{name} not found in typelib")


def probe_one_format(group, fid):
    """抓一个 Formats(id)：先试属性对象（X/Y/Z/W/P/R + Config），再试下标容器。"""
    try:
        obj = group.Formats(fid)
    except Exception as e:  # noqa: BLE001
        return {"err": f"{type(e).__name__}: {str(e)[:80]}"}
    out = {}
    try:
        out["xyzwpr"] = [float(getattr(obj, a)) for a in ("X", "Y", "Z", "W", "P", "R")]
        try:
            out["config"] = str(obj.Config)
        except Exception:  # noqa: BLE001
            pass
        out["kind"] = "attrs"
        return out
    except Exception:  # noqa: BLE001
        pass
    try:
        out["items"] = [float(obj.Item(i)) for i in range(1, 7)]
        out["kind"] = "items"
        return out
    except Exception as e:  # noqa: BLE001
        out["err"] = f"neither attrs nor items: {type(e).__name__}: {str(e)[:60]}"
        return out


def readback_full(robot):
    """关节 + Formats 全量 + 帧上下文。"""
    rec = {"ts": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    g = robot.CurPosition.Group(1, 0)
    try:
        g.Refresh()
    except Exception:  # noqa: BLE001
        pass
    try:
        jf = g.Formats(9)
        rec["j_deg"] = [float(jf.Item(i)) for i in range(1, 7)]
    except Exception as e:  # noqa: BLE001
        rec["j_err"] = str(e)[:80]
    rec["formats"] = {str(fid): probe_one_format(g, fid) for fid in FORMAT_IDS}
    ctx = {}
    for obj_name, obj in (("group", g), ("robot", robot)):
        for attr in ("UToolNum", "UFrameNum", "ToolNum", "FrameNum", "XyzWpr", "Joint"):
            try:
                val = getattr(obj, attr)
                ctx[f"{obj_name}.{attr}"] = (val if isinstance(val, (int, float, str)) else "<obj>")
            except Exception:  # noqa: BLE001
                pass
    rec["frame_ctx"] = ctx or None
    return rec


def fire_run(prog_name, log, prev_prog=None):
    """一姿一连接（apartment-bound）＋ ABORT 前置链（原方照搬，勿改顺序）。"""
    import pythoncom
    import win32com.client

    pythoncom.CoInitialize()
    try:
        r2 = win32com.client.Dispatch("FRRobot.FRCRobot")
        r2.ConnectEx("localhost", False, 5, 2.0)
        cmds = [f"ABORT {prog_name}"]
        if prev_prog and prev_prog != prog_name:
            cmds.append(f"ABORT {prev_prog}")
        cmds += [
            f"DELETE MD:{prog_name.lower()}.pc",
            f"COPY UD1:{prog_name.lower()}.pc MD: OVERWRITE",
            "SET VAR $RMT_MASTER=1",
        ]
        for cmd in cmds:
            try:
                r2.KCL(cmd, 3.0)
                log.append(f"KCL {cmd!r} ok")
            except Exception as e:  # noqa: BLE001
                log.append(f"KCL {cmd!r} note {str(e)[:60]}")
        invoke_method(r2.Programs.Item(prog_name), "Run", -1, 1, 0)
        log.append(f"Run {prog_name} fired")
    except Exception as e:  # noqa: BLE001
        log.append(f"fire FAIL {type(e).__name__} {str(e)[:100]}")
    finally:
        pythoncom.CoUninitialize()


def run_probe(robot, ids, out_path):
    only = {s.strip() for s in ids.split(",")} if ids else None
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    recs = []
    prev = None
    for pid, target in POSES:
        if only and pid not in only:
            continue
        log = []
        th = threading.Thread(target=fire_run, args=(pid, log, prev), daemon=True)
        th.start()
        th.join(timeout=30)
        for ln in log:
            print("   ", ln, flush=True)
        prev = pid
        arrived = False
        rec = None
        t0 = time.time()
        while time.time() - t0 < 10:
            try:
                rec = readback_full(robot)
            except Exception as e:  # noqa: BLE001
                rec = {"err": str(e)[:120]}
            j = rec.get("j_deg")
            if j and all(abs(a - b) <= J_EPS_DEG for a, b in zip(j, target)):
                arrived = True
                break
            time.sleep(1.0)
        if rec is not None:
            rec["id"] = pid
            rec["target_j_deg"] = target
            rec["arrived"] = arrived
            time.sleep(0.4)
            try:
                rec["reread"] = readback_full(robot)  # 抓「陈旧/教点值」：两读应一致
            except Exception as e:  # noqa: BLE001
                rec["reread"] = {"err": str(e)[:120]}
            recs.append(rec)
            print(f"  [{pid}] arrived={arrived} j={rec.get('j_deg')}", flush=True)
            f2 = rec["formats"].get("2", {})
            print(f"        f2={f2.get('xyzwpr')} cfg={f2.get('config')}", flush=True)

    if not recs:
        print("没有采到任何姿态", file=sys.stderr)
        return 1

    print()
    diagnose(recs)

    stamp = datetime.now().strftime("%Y%m%d_%H%M%S")
    out = Path(out_path) if out_path else OUT_DIR / f"kin_readback_probe_{stamp}.jsonl"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in recs) + "\n",
                   encoding="utf-8")
    print(f"\n写入 {out}（{len(recs)} 条，数据不入库）")
    return 0


def read_only(robot):
    print("只读模式：不动机器人，连读 3 次（间隔 0.4s），看读数是否随动/是否陈旧")
    recs = []
    for i in range(3):
        rec = readback_full(robot)
        recs.append(rec)
        f2 = rec["formats"].get("2", {})
        print(f"  [{i + 1}] j={rec.get('j_deg')} f2={f2.get('xyzwpr')} cfg={f2.get('config')}")
        if i < 2:
            time.sleep(0.4)
    same_j = all(r.get("j_deg") == recs[0].get("j_deg") for r in recs)
    same_f2 = all(r["formats"].get("2") == recs[0]["formats"].get("2") for r in recs)
    print(f"  关节三次一致={same_j}；Formats(2) 三次一致={same_f2}")
    return 0


def selftest() -> int:
    """复现测试：零位锚点容差修复的回归抓手（离线，无需控制器）。

    覆盖三例：①近零噪声样本须被认作零位锚点；②带噪声的单轴样本须入族；
    ③双轴样本须被排除。另用旧 1e-9 判据复现「跳过判别」的行为，证明修的是真问题。
    """
    near_zero = {"id": "KC01", "j_deg": [0.0, 0.0, -1.7166136543636323e-05, 0.0, 0.0, 0.0]}
    noisy_single = {"id": "KC08", "j_deg": [0.0, 30.00000424830674, 0.0, 0.0, 0.0, 0.0]}
    two_axes = {"id": "KC26", "j_deg": [0.0, 20.0, 20.0, 0.0, 0.0, 0.0]}

    zero, fam = _zero_and_families([near_zero, noisy_single, two_axes])
    assert zero is near_zero, "近零样本（j3=-1.7e-05）必须被认作零位锚点"
    assert list(fam) == [1] and fam[1] == [noisy_single], \
        "带噪声单轴样本须入族、双轴样本须排除"

    zero_old, _ = _zero_and_families([near_zero], eps=1e-9)
    assert zero_old is None, "旧 1e-9 判据应复现「没有零位样本」的跳过行为"

    print("selftest OK：J_EPS_DEG=0.005° 零位锚点容差生效（近零/噪声单轴/双轴三例）")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--plan", action="store_true", help="只打印计划（无需控制器）")
    ap.add_argument("--selftest", action="store_true", help="零位锚点容差的复现测试（离线）")
    ap.add_argument("--read-only", action="store_true", help="不动，只回读当前态 3 次")
    ap.add_argument("--only", default=None, help="姿态 id，逗号分隔：KC11 或 KC01,KC11")
    ap.add_argument("--out", default=None, help="输出 jsonl 路径（默认写数据目录）")
    args = ap.parse_args()

    if args.selftest:
        return selftest()
    if args.plan:
        return plan()

    import win32com.client  # 只有真跑才需要（Windows + ROBOGUIDE）

    robot = win32com.client.Dispatch("FRRobot.FRCRobot")
    robot.ConnectEx("localhost", False, 5, 2.0)
    print("connected:", bool(robot.IsConnected), flush=True)
    if args.read_only:
        return read_only(robot)
    return run_probe(robot, args.only, args.out)


if __name__ == "__main__":
    sys.exit(main())
