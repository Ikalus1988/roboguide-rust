#!/usr/bin/env python3
"""G3.1 对拍：`rgx kin fk` 输出 ↔ S4 标定读数（issue #2 S4 后半 / handoff 11-26 §三.3）。

判据（docs/acceptance-gates.md G3.1）：位置 ≤0.05 mm、姿态 ≤0.01°。
口径：
- FK 输出 = 法兰在基座假定（帧上下文 COM/RPC 读通道全堵，几何反证定案，
  handoff §四；**先跑零位锚点** FK(零位) vs 实测——不合则报 offset 矢量）。
- 姿态比较走旋转矩阵测地角（FANUC 约定 R = Rz(W)·Ry(P)·Rx(R)，与
  rgx-kin pose 模块同口径），不吃 WPR 数值差（分支翻转会误报）。
- 读数侧 Config 串 FK 不输出，只列不比。

用法：
  python scripts/g31_diff.py                    # 全量 42 点 + 零位锚点
  python scripts/g31_diff.py --ids KC01,KC06    # 抽样
  python scripts/g31_diff.py --selftest         # 读数 f2 vs f6 过同一比对管线（应全零）
  python scripts/g31_diff.py --model M-900iB_330L --bin target/release/rgx.exe
"""

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import math
import subprocess
import sys
from pathlib import Path

DATA = corpus("kin_calib/kin_calib.jsonl")
DEFAULT_BIN = Path(r"D:\roboguide-rust\target\release\rgx.exe")

POS_GATE_MM = 0.05
ORI_GATE_DEG = 0.01


def wpr_to_R(w_deg: float, p_deg: float, r_deg: float) -> list[list[float]]:
    """FANUC XYZWPR 姿态 → 旋转矩阵，R = Rz(W)·Ry(P)·Rx(R)（rgx-kin pose 同口径）。"""
    w, p, r = (math.radians(v) for v in (w_deg, p_deg, r_deg))
    cw, sw = math.cos(w), math.sin(w)
    cp, sp = math.cos(p), math.sin(p)
    cr, sr = math.cos(r), math.sin(r)
    rz = [[cw, -sw, 0], [sw, cw, 0], [0, 0, 1]]
    ry = [[cp, 0, sp], [0, 1, 0], [-sp, 0, cp]]
    rx = [[1, 0, 0], [0, cr, -sr], [0, sr, cr]]

    def mmul(a, b):
        return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)]
                for i in range(3)]

    return mmul(mmul(rz, ry), rx)


def geodesic_deg(r1: list[list[float]], r2: list[list[float]]) -> float:
    """两旋转矩阵测地角（度）= acos((tr(R1ᵀR2)-1)/2)，数值夹紧防 acos 域外。"""
    tr = sum(r1[k][i] * r2[k][i] for i in range(3) for k in range(3))
    c = max(-1.0, min(1.0, (tr - 1.0) / 2.0))
    return math.degrees(math.acos(c))


def run_fk(bin_path: Path, model: str, j: list[float]) -> dict | None:
    cmd = [str(bin_path), "kin", "fk", model,
           "--j", ",".join(f"{v:.6f}" for v in j), "--json"]
    try:
        out = subprocess.run(cmd, capture_output=True, text=True,
                             encoding="utf-8", errors="replace", timeout=30)
    except Exception as e:  # noqa: BLE001
        print(f"  fk FAIL {e}", file=sys.stderr)
        return None
    line = out.stdout.strip().splitlines()
    if not line:
        print(f"  fk no output rc={out.returncode}: {out.stderr[:120]}", file=sys.stderr)
        return None
    try:
        return json.loads(line[-1])
    except json.JSONDecodeError:
        print(f"  fk bad json: {line[-1][:120]}", file=sys.stderr)
        return None


def _pose_of(pose6) -> dict:
    """S4 回读 `[X, Y, Z, R, P, W]` → 仓库口径的 x/y/z/w/p/r 字典。"""
    x, y, z, r, p, w = pose6[:6]
    return {"x": x, "y": y, "z": z, "w": w, "p": p, "r": r}


def compare(pose: dict, fk_tcp: dict) -> tuple[float, float]:
    """返回 (位置误差 mm, 姿态测地角 deg)。"""
    dx = [pose["x"] - fk_tcp["x"], pose["y"] - fk_tcp["y"], pose["z"] - fk_tcp["z"]]
    pos = math.sqrt(sum(v * v for v in dx))
    r_fk = wpr_to_R(fk_tcp["w"], fk_tcp["p"], fk_tcp["r"])
    r_rb = wpr_to_R(pose["w"], pose["p"], pose["r"])
    return pos, geodesic_deg(r_rb, r_fk)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bin", default=str(DEFAULT_BIN))
    ap.add_argument("--model", default="M-900iB_330L")
    ap.add_argument("--data", default=str(DATA))
    ap.add_argument("--ids", default=None)
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()

    recs = [json.loads(l) for l in Path(args.data).read_text(encoding="utf-8").splitlines()]
    recs = [r for r in recs if r.get("arrived")]
    if args.ids:
        want = {s.strip() for s in args.ids.split(",")}
        recs = [r for r in recs if r["id"] in want]
    if not recs:
        print("no arrived records"); return 1

    if args.selftest:
        # 读数 f2 vs f6 过同一比对管线：应全零（管线数学自检）。
        bad = 0
        for r in recs:
            f2, f6 = r.get("xyzwpr_f2"), r.get("xyzwpr_f6")
            if not (f2 and f6):
                continue
            a = _pose_of(f2); b = _pose_of(f6)
            pos, ori = compare(a, b)
            if pos > 1e-6 or ori > 1e-4:
                bad += 1
                print(f"  SELFTEST FAIL {r['id']}: pos={pos} ori={ori}")
        print(f"SELFTEST {'OK' if bad == 0 else 'FAIL'} ({len(recs)} poses, expect 0/0)")
        return 0 if bad == 0 else 1

    bin_path = Path(args.bin)
    if not bin_path.exists():
        print(f"rgx bin not found: {bin_path}", file=sys.stderr)
        return 1

    # 零位锚点：FK(零位) vs KC01 实测——帧口径定案/工具偏置嫌疑在此一举。
    zero = next((r for r in recs if all(abs(v) < 1e-9 for v in r["j_deg"])), None)
    if zero:
        fk = run_fk(bin_path, args.model, zero["j_deg"])
        if fk:
            rb = _pose_of(zero["xyzwpr_f2"])
            off = [rb[k] - fk["tcp"][k] for k in "xyz"]
            pos, ori = compare(rb, fk["tcp"])
            print(f"零位锚点 {zero['id']}: FK=({fk['tcp']['x']:.1f},{fk['tcp']['y']:.1f},"
                  f"{fk['tcp']['z']:.1f}) 实测=({rb['x']:.1f},{rb['y']:.1f},{rb['z']:.1f})")
            print(f"  offset矢量 = ({off[0]:.3f}, {off[1]:.3f}, {off[2]:.3f}) mm | "
                  f"pos_err={pos:.3f}mm ori_err={ori:.4f}deg")
            print("  verdict:", "[OK] frame=flange-in-base" if pos <= POS_GATE_MM else
                  "[NG] offset over gate: FK broken or tool-offset (reporting full errors anyway)")
            if not fk.get("calibrated", True):
                print(f"  注意: FK calibrated=false —— {fk.get('calibration_note','')}")
    print()

    rows, pos_list, ori_list = [], [], []
    for r in recs:
        fk = run_fk(bin_path, args.model, r["j_deg"])
        if not fk:
            rows.append((r["id"], None, None, "fk-fail"))
            continue
        rb = _pose_of(r["xyzwpr_f2"])
        pos, ori = compare(rb, fk["tcp"])
        pos_list.append(pos); ori_list.append(ori)
        verdict = "PASS" if (pos <= POS_GATE_MM and ori <= ORI_GATE_DEG) else "FAIL"
        rows.append((r["id"], pos, ori, verdict))

    print(f"{'id':6} {'pos_mm':>12} {'ori_deg':>12}  verdict")
    for rid, pos, ori, v in rows:
        p = f"{pos:.4f}" if pos is not None else "-"
        o = f"{ori:.5f}" if ori is not None else "-"
        print(f"{rid:6} {p:>12} {o:>12}  {v}")

    if pos_list:
        print(f"\nmax  pos={max(pos_list):.4f}mm (门 {POS_GATE_MM}) | "
              f"ori={max(ori_list):.5f}deg (门 {ORI_GATE_DEG})")
        print(f"median pos={sorted(pos_list)[len(pos_list)//2]:.4f}mm | "
              f"ori={sorted(ori_list)[len(ori_list)//2]:.5f}deg")
        ok = max(pos_list) <= POS_GATE_MM and max(ori_list) <= ORI_GATE_DEG
        print("G3.1:", "PASS" if ok else "FAIL",
              "" if ok else "——FK calibrated:false 时 FAIL 是预期（组合规则未修），"
                           "本工具的意义是修好后一键定案")
        return 0 if ok else 1
    return 1


if __name__ == "__main__":
    sys.exit(main())
