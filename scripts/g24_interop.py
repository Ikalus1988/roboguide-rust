#!/usr/bin/env python3
"""G2.4 位姿互导比较器：两份位姿 JSON 按门限判定（≤0.5mm / ≤0.1°）。

判据原文（docs/acceptance-gates.md G2.4）：自研复建工位与 RG 位姿**互导误差
≤0.5mm / 0.1°**。本工具管判定层：按 Name 匹配帧，逐帧算
位置差（欧氏，mm）+ 姿态差（测地角，度），超门即 FAIL（逐帧报告，不平均稀释）。

口径：XYZWPR → `R = Rz(R)·Ry(P)·Rx(W)`（`W` 绕 X、`R` 绕 Z；与 `rgx-kin::pose /
rg_pose.wpr_to_matrix` 同款，不再自带一份公式）。

三态判定（2026-12-13 补）：`PASS` / `FAIL` / `INCOMPLETE`。
⚠ `INCOMPLETE` 是**必需**的：RG 侧 `.frw` 的 `UserFrame` 有半值记录（只填了
`FrameX..FrameR` 的一部分）。旧口径把半值当「不参与判定」⇒「7 帧里只有 1 帧可比」
也会报 PASS（假绿）。现在：**有帧不可比 ⇒ INCOMPLETE**（退出码 2），不算过。
Rust 侧同名工具 `rgx g24 interop` 是**另一份独立实现**（口径唯一实现在
`rgx-kin::pose`），两份实现必须给出同一个结论（`scripts/g24_scene_gate.sh` 会对拍）。

用法：
  python scripts/g24_interop.py <ours.json> <rg.json> [--gate-mm 0.5] [--gate-deg 0.1] [--json out.jsonl]
  python scripts/g24_interop.py --selftest
退出码：0 = PASS，1 = FAIL，2 = INCOMPLETE。
"""
import argparse
import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rg_pose import wpr_to_matrix  # noqa: E402  口径唯一实现

if hasattr(sys.stdout, "reconfigure"):  # Windows 控制台默认 GBK ⇒ 箭头等字符会抛 UnicodeEncodeError
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")


def rot(wpr):
    """`(w, p, r)` → 3×3（口径唯一实现在 `rg_pose.wpr_to_matrix`）。"""
    return wpr_to_matrix(*wpr)


def geodesic_deg(wpr_a, wpr_b):
    ra, rb = rot(wpr_a), rot(wpr_b)
    # tr(Raᵀ·Rb) = 1 + 2cosθ
    tr = sum(ra[k][i] * rb[k][i] for i in range(3) for k in range(3))
    c = max(-1.0, min(1.0, (tr - 1.0) / 2.0))
    return math.degrees(math.acos(c))


def compare(a_doc, b_doc, gate_mm, gate_deg):
    a = {f["name"]: f for f in a_doc["frames"]}
    b = {f["name"]: f for f in b_doc["frames"]}
    rows, worst_mm, worst_deg = [], 0.0, 0.0
    for name in sorted(set(a) | set(b)):
        if name not in a or name not in b:
            rows.append({"name": name, "status": "UNMATCHED", "detail": "只在一侧出现"})
            continue
        va, vb = a[name]["xyzwpr"], b[name]["xyzwpr"]
        if any(math.isnan(x) for x in va + vb):
            # 半值记录（.frw 里只填了部分 Frame 属性）：不可比，如实标 PARTIAL
            rows.append({"name": name, "status": "PARTIAL", "detail": "记录含 NaN，不可比"})
            continue
        pa, pb = va[:3], vb[:3]
        dmm = math.dist(pa, pb)
        ddeg = geodesic_deg(va[3:6], vb[3:6])
        ok = dmm <= gate_mm and ddeg <= gate_deg
        worst_mm, worst_deg = max(worst_mm, dmm), max(worst_deg, ddeg)
        rows.append({
            "name": name, "status": "OK" if ok else "OVER",
            "d_mm": round(dmm, 4), "d_deg": round(ddeg, 4),
        })
    matched = [r for r in rows if r["status"] in ("OK", "OVER")]
    has_over = any(r["status"] == "OVER" for r in rows)
    has_unmatched = any(r["status"] == "UNMATCHED" for r in rows)
    has_partial = any(r["status"] == "PARTIAL" for r in rows)
    if has_over or has_unmatched:
        verdict = "FAIL"
    elif has_partial or not matched:
        # 半值帧不可比 ⇒ **不算过**（旧口径会在这里报 PASS ⇒ 假绿）。
        verdict = "INCOMPLETE"
    else:
        verdict = "PASS"
    return {
        "schema": "rgx/g24-interop/v0.1",
        "gate_mm": gate_mm, "gate_deg": gate_deg,
        "frames": rows,
        "worst_mm": round(worst_mm, 4), "worst_deg": round(worst_deg, 4),
        "verdict": verdict,
    }


def selftest() -> int:
    mk = lambda name, x, w: {"frames": [{"name": name, "xyzwpr": [x, 0.0, 0.0, w, 0.0, 0.0]}]}
    mk6 = lambda name, pose: {"frames": [{"name": name, "xyzwpr": list(pose)}]}
    cases = [
        ("0.4mm 同姿态", mk("F", 0.4, 0.0), mk("F", 0.0, 0.0), "PASS"),
        ("0.6mm 超位置门", mk("F", 0.6, 0.0), mk("F", 0.0, 0.0), "FAIL"),
        ("0.05° 超不过角度门", mk("F", 0.0, 0.05), mk("F", 0.0, 0.0), "PASS"),
        ("0.2° 超角度门", mk("F", 0.0, 0.2), mk("F", 0.0, 0.0), "FAIL"),
        ("缺帧", mk("A", 0.0, 0.0), mk("B", 0.0, 0.0), "FAIL"),
        # 半值（NaN）帧不可比 ⇒ INCOMPLETE（旧口径在这里会报 PASS ⇒ 假绿）。
        ("半值帧 ⇒ INCOMPLETE",
         mk6("F", (0.0, 0.0, 0.0, 0.0, float("nan"), 0.0)), mk("F", 0.0, 0.0), "INCOMPLETE"),
        # 口径区分力：W/R 写反（(30,20,10) vs (10,20,30)）⇒ 两个矩阵差 32.71° ⇒ FAIL。
        ("W/R 互换 ⇒ FAIL",
         mk6("F", (0.0, 0.0, 0.0, 30.0, 20.0, 10.0)),
         mk6("F", (0.0, 0.0, 0.0, 10.0, 20.0, 30.0)), "FAIL"),
    ]
    for label, a, b, want in cases:
        got = compare(a, b, 0.5, 0.1)["verdict"]
        assert got == want, f"{label}: want {want} got {got}"
        print(f"  ok  {label} -> {got}")
    # 口径区分力的那个数也要钉住（Rust 侧 `swapped_wpr_convention_is_detected` 同款）。
    # ⚠ 本实现把 worst_deg 四舍五入到 4 位小数 ⇒ 比到 1e-4（Rust 侧报未取整的数）。
    d = compare(mk6("F", (0.0, 0.0, 0.0, 30.0, 20.0, 10.0)),
                mk6("F", (0.0, 0.0, 0.0, 10.0, 20.0, 30.0)), 0.5, 0.1)
    assert abs(d["worst_deg"] - 32.71093106335815) < 1e-4, d["worst_deg"]
    print("  ok  W/R 互换的姿态差 = 32.710931°（与 Rust 侧同数）")
    print("selftest OK（7 例：位置门×2 / 角度门×2 / 缺帧 / 半值 / 口径区分力）")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("ours", nargs="?", help="我方场景位姿 JSON")
    ap.add_argument("rg", nargs="?", help="RG 侧抽取位姿 JSON（frw_frames_extract.py 输出）")
    ap.add_argument("--gate-mm", type=float, default=0.5)
    ap.add_argument("--gate-deg", type=float, default=0.1)
    ap.add_argument("--json", default=None, help="追加一行 JSONL 报告")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()
    if args.selftest:
        return selftest()
    if not (args.ours and args.rg):
        ap.error("需要 <ours.json> <rg.json> 或 --selftest")
    load = lambda p: json.loads(open(p, encoding="utf-8").read())
    rep = compare(load(args.ours), load(args.rg), args.gate_mm, args.gate_deg)
    for r in rep["frames"]:
        print(f"  {r['status']:9s} {r['name']}", r.get("d_mm", ""), r.get("d_deg", ""))
    print(f"worst: {rep['worst_mm']}mm / {rep['worst_deg']}°  "
          f"gate: {rep['gate_mm']}mm / {rep['gate_deg']}°  verdict: {rep['verdict']}")
    if args.json:
        with open(args.json, "a", encoding="utf-8") as f:
            f.write(json.dumps(rep, ensure_ascii=False) + "\n")
    return {"PASS": 0, "FAIL": 1, "INCOMPLETE": 2}[rep["verdict"]]


if __name__ == "__main__":
    sys.exit(main())
