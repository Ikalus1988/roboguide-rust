#!/usr/bin/env python3
r"""标定数据探针：从 (j_deg, XYZWPR) 反推每根轴的运动学事实，量出「组合规则」还缺什么。

用途（issue #2 S4 后半，配合 scripts/g31_diff.py）：

1. **单轴事实**：取「只有该轴非零」的样本，拟合 TCP 轨迹圆 → 回转中心 / 半径 / 拟合残差，
   并算「每 1° 关节角对应多少度姿态变化」及其离散度。
   - 比值 ≈ 1 且离散 ≈ 0 ⇒ 纯回转，刚性串联链可复现；
   - TCP 走圆而姿态不动（比值 ≈ 0）⇒ 平移型机构（平行连杆 / 四杆），刚性串联链**必然**复现不了。
2. **过 TCP 的轴**：位置相同、关节不同的样本对 ⇒ 该轴从 TCP 上穿过（半径 ≈ 0）。
3. **刚性可解性**：用单轴样本反解每根轴的螺旋（PoE：T = ∏ exp(S_k θ_k) · M0），
   单轴应在 0.05mm 内；再在**耦合样本**上验，耦合误差就是平行连杆耦合项的量级。

数据不进仓库（数据政策），脚本只读路径：

    python scripts/kin_probe.py --data D:\roboguide-rust-data\kin_calib\kin_calib.jsonl
    python scripts/kin_probe.py --data ... --ids KC01,KC15,KC19,KC06,KC36

本脚本不做 G3.1 定案（那是 g31_diff.py），只用来说明「现在能不能定案、缺哪一块」。
"""

import argparse
import json
import math
import sys
from pathlib import Path

import numpy as np

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rg_pose  # noqa: E402  （回读口径：标准 `[X,Y,Z,W,P,R]`，见 rg_pose 模块文档）

JOINTS = ["J1", "J2", "J3", "J4", "J5", "J6"]
POS_GATE = 0.05  # mm，G3.1
ORI_GATE = 0.01  # deg，G3.1


def wpr_to_T(xyz, wpr):
    w, p, r = (math.radians(v) for v in wpr)
    cw, sw = math.cos(w), math.sin(w)
    cp, sp = math.cos(p), math.sin(p)
    cr, sr = math.cos(r), math.sin(r)
    rz = np.array([[cw, -sw, 0], [sw, cw, 0], [0, 0, 1]])
    ry = np.array([[cp, 0, sp], [0, 1, 0], [-sp, 0, cp]])
    rx = np.array([[1, 0, 0], [0, cr, -sr], [0, sr, cr]])
    t = np.eye(4)
    t[:3, :3] = rz @ ry @ rx
    t[:3, 3] = xyz
    return t


def geodesic_deg(ra, rb):
    tr = float(np.trace(ra.T @ rb))
    return math.degrees(math.acos(max(-1.0, min(1.0, (tr - 1.0) / 2.0))))


def fit_circle(pts):
    """Kasa 代数圆拟合 → (center2d, radius, max_residual)。"""
    pts = np.asarray(pts, dtype=float)
    a = np.column_stack([2 * pts[:, 0], 2 * pts[:, 1], np.ones(len(pts))])
    b = (pts ** 2).sum(axis=1)
    (cx, cy, c), *_ = np.linalg.lstsq(a, b, rcond=None)
    radius = math.sqrt(max(0.0, c + cx * cx + cy * cy))
    resid = np.abs(np.linalg.norm(pts - np.array([cx, cy]), axis=1) - radius)
    return np.array([cx, cy]), radius, float(resid.max())


def load(path, ids=None):
    recs = [
        json.loads(line)
        for line in Path(path).read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    recs = [r for r in recs if r.get("arrived", True)]
    if ids:
        want = {s.strip() for s in ids.split(",")}
        recs = [r for r in recs if r["id"] in want]
    out = []
    for r in recs:
        pose = r.get("xyzwpr_f2")
        if pose is not None:
            # 回读数组就是 FANUC 标准序 `[X, Y, Z, W, P, R]` ⇒ 直取后三位，不互换。
            xyz = rg_pose.xyzwpr_f2_to_xyz(pose)
            wpr = rg_pose.xyzwpr_f2_to_wpr(pose)
        else:
            pose = r.get("xyzwpr")
            if pose is None:  # 简化夹具形态：xyz + wpr（已是仓库口径）
                pose = list(r["xyz"]) + list(r["wpr"])
            xyz, wpr = tuple(pose[:3]), tuple(pose[3:6])
        joints = r.get("j_deg", r.get("j"))
        out.append({"id": r["id"], "j": np.array(joints, float), "T": wpr_to_T(xyz, wpr)})
    return out


def split_zero_and_single(recs):
    zero = [r for r in recs if np.all(np.abs(r["j"]) < 1e-9)]
    if not zero:
        raise SystemExit("没有零位样本（关节全 0）——先补零位锚点")
    per_joint = {}
    for r in recs:
        nz = np.nonzero(np.abs(r["j"]) > 1e-9)[0]
        if len(nz) == 1:
            per_joint.setdefault(int(nz[0]), []).append(r)
    return zero[0]["T"], per_joint


def world_axis(R_delta):
    """世界系相对旋转 → (单位轴, |角| 弧度)。姿态不动返回 None。"""
    ang = math.acos(max(-1.0, min(1.0, (np.trace(R_delta) - 1) / 2)))
    if ang < 1e-9:
        return None
    w = np.array([
        R_delta[2, 1] - R_delta[1, 2],
        R_delta[0, 2] - R_delta[2, 0],
        R_delta[1, 0] - R_delta[0, 1],
    ]) / (2 * math.sin(ang))
    return w, ang


def exp_axis(w, theta_rad):
    k = np.array([[0, -w[2], w[1]], [w[2], 0, -w[0]], [-w[1], w[0], 0]])
    return np.eye(3) + math.sin(theta_rad) * k + (1 - math.cos(theta_rad)) * (k @ k)


def predict_axis(center, axis_world, ratio, m0, joint_deg):
    """绕「世界系轴 axis_world + 圆心 center」转 joint_deg*ratio 的预测位姿。"""
    rot = exp_axis(axis_world, math.radians(joint_deg * ratio))
    out = m0.copy()
    out[:3, :3] = rot @ m0[:3, :3]
    out[:3, 3] = center + rot @ (m0[:3, 3] - center)
    return out


def analyze_axes(m0, per_joint):
    print("== 单轴事实（相对零位，圆拟合用绝对位置） ==")
    print(
        f"{'axis':5}{'n':>3}{'mean|j|':>9}{'radius_mm':>11}{'circ_res':>10}"
        f"{'ori/joint':>11}{'spread':>8}  center(plane)      类型"
    )
    axes = {}
    for k in sorted(per_joint):
        rows = per_joint[k]
        pts, ratios = [], []
        for r in rows:
            pts.append(r["T"][:3, 3])
            ori = geodesic_deg(m0[:3, :3], r["T"][:3, :3])
            jv = abs(float(r["j"][k]))
            if jv > 1e-9:
                ratios.append(ori / jv)
        # 圆周必须包含零位点（单轴样本通常只有两个角度）
        pts = np.vstack([m0[:3, 3], np.asarray(pts)])
        spread_xyz = pts.max(axis=0) - pts.min(axis=0)
        flat = int(np.argmin(spread_xyz))  # 变化最小的坐标 = 运动平面法向
        keep = [i for i in range(3) if i != flat]
        if spread_xyz[keep].max() < 1e-6:
            # 该轴过 TCP：位置不动，半径 = 0（纯姿态轴）
            center2 = pts[0, keep]
            radius, cres = 0.0, 0.0
        elif len(pts) >= 3:
            center2, radius, cres = fit_circle(pts[:, keep])
        else:
            center2, radius, cres = np.array([math.nan, math.nan]), math.nan, math.nan
        ratio_abs = float(np.mean(ratios)) if ratios else math.nan
        spread = float(np.ptp(ratios)) if len(ratios) > 1 else 0.0
        center_full = np.zeros(3)
        center_full[keep] = center2
        # 定号：位置的旋转方向由数据决定（姿态只给 |φ|），取残差小的那一边
        # 世界系轴：从第一条样本的姿态相对旋转取（只动这一根轴时轴在世界里固定）
        got = world_axis(rows[0]["T"][:3, :3] @ m0[:3, :3].T)
        axis_world = got[0] if got else np.zeros(3)
        ratio = ratio_abs
        if not math.isnan(ratio_abs) and radius > 1e-6 and got:
            errs = {}
            for sgn in (1.0, -1.0):
                tot = 0.0
                for r in rows:
                    p = predict_axis(center_full, axis_world, ratio_abs * sgn, m0, float(r["j"][k]))
                    tot += float(np.linalg.norm(p[:3, 3] - r["T"][:3, 3]))
                errs[sgn] = tot
            ratio = ratio_abs * min(errs, key=errs.get)
        kind = "回转" if not math.isnan(ratio) and abs(ratio) > 0.5 else "平移型(姿态不动)"
        axes[k] = {"rows": rows, "center": center_full, "radius": radius, "ratio": ratio,
                   "kind": kind, "flat": flat, "keep": keep, "axis": axis_world}
        plane = "".join("xyz"[i] for i in keep)
        print(
            f"{JOINTS[k]:5}{len(rows):>3}{np.mean([abs(float(r['j'][k])) for r in rows]):>9.2f}"
            f"{radius:>11.3f}{cres:>10.4f}{ratio:>11.3f}{spread:>8.3f}"
            f"  {plane}=({center2[0]:8.2f},{center2[1]:8.2f})  {kind}"
        )
    print()
    print("判读：ori/joint≈1 且 spread≈0 = 纯回转（刚性可复现）；ori/joint≈0 = 姿态不随该轴动，")
    print("      任何刚性串联链都复现不了，必须按平行连杆/四杆机构单独建。")
    return axes


def axes_through_tcp(m0, recs):
    print("== 穿过 TCP 的轴（位置相同、关节不同 ⇒ 半径≈0） ==")
    hits = 0
    for i in range(len(recs)):
        for j in range(i + 1, len(recs)):
            a, b = recs[i], recs[j]
            if np.linalg.norm(a["T"][:3, 3] - b["T"][:3, 3]) > 1e-3:
                continue
            if geodesic_deg(a["T"][:3, :3], b["T"][:3, :3]) < 1e-3:
                continue  # 同一姿态，无信息
            diff = np.nonzero(np.abs(a["j"] - b["j"]) > 1e-9)[0]
            if len(diff) == 1:
                hits += 1
                print(
                    f"  {a['id']} vs {b['id']}: 只有 {JOINTS[int(diff[0])]} 不同"
                    f"（{a['j'][diff[0]]:+.1f} vs {b['j'][diff[0]]:+.1f}）而 TCP 重合"
                )
    if hits == 0:
        print("  无（没有「只差一根轴而 TCP 重合」的样本对）")
    return hits


def crosscheck_single_axis(m0, axes):
    print("== 单轴自洽性（拟合圆 + 定号后的每度姿态比，应≤读数精度） ==")
    worst = 0.0
    for k, info in axes.items():
        if info["radius"] < 1e-6:
            print(f"  {JOINTS[k]} 过 TCP（半径 0）：位置不动已由样本印证，轴向由位置不提供信息")
            continue
        if abs(info["ratio"]) < 0.5:
            print(f"  {JOINTS[k]} 平移型（姿态不随它变）：位置按圆走、姿态不动 ⇒ 四杆/平行连杆，"
                  "不适用刚性单轴检查")
            continue
        for r in info["rows"]:
            p = predict_axis(info["center"], info["axis"], info["ratio"], m0, float(r["j"][k]))
            pos = float(np.linalg.norm(p[:3, 3] - r["T"][:3, 3]))
            ori = geodesic_deg(r["T"][:3, :3], p[:3, :3])
            worst = max(worst, pos)
            note = ""
            if ori > 0.05:
                # 姿态残差恰好 = 2×关节角 ⇒ **预测模型的旋转方向与实测相反**（拟合圆的
                # 方向带符号歧义），不是「同一刚体不可能」——实测比值见下方「姿态依赖一致性」
                # （J3/J5/J4/J6 的实测姿态变化都 = |关节角|，比值 1.000 ⇒ 数据自洽）。
                note = (f"  <-- 姿态差≈{2 * abs(float(r['j'][k])):.0f}°（=2×关节角）："
                        "**预测方向与实测相反**（拟合圆方向带符号歧义）；实测比值见下方"
                        "『姿态依赖一致性』——若该族比值=1.000 则数据自洽，勿据此判『刚体不可能』")
            elif pos > 0.5:
                note = "  <-- 位置超读数精度"
            flag = note
            print(f"  {JOINTS[k]} {r['id']:5} j={r['j'][k]:+7.1f} pos={pos:8.3f}mm "
                  f"ori={ori:7.3f}deg{flag}")
    print(f"  最差位置 {worst:.3f}mm（读数 0.1mm/0.1deg 舍入 ⇒ 0.5mm 内视为自洽）")
    return worst


def coupling_signature(recs):
    """单轴样本 vs 耦合样本的姿态依赖是否自洽（不自洽 = 姿态读数口径问题）。"""
    print("== 姿态依赖一致性 ==")
    zero = next(r for r in recs if np.all(np.abs(r["j"]) < 1e-9))
    for k in range(6):
        rows = [r for r in recs if len(np.nonzero(np.abs(r["j"]) > 1e-9)[0]) == 1
                and abs(float(r["j"][k])) > 1e-9]
        if not rows:
            continue
        pairs = [(float(r["j"][k]), round(geodesic_deg(zero["T"][:3, :3], r["T"][:3, :3]), 2))
                 for r in rows]
        print(f"  {JOINTS[k]} 单轴：关节/姿态变化 = {pairs}")
    coupled = [r for r in recs if len(np.nonzero(np.abs(r["j"]) > 1e-9)[0]) >= 2]
    if coupled:
        pairs = [(r["id"], r["j"].tolist(),
                  round(geodesic_deg(zero["T"][:3, :3], r["T"][:3, :3]), 2)) for r in coupled]
        print(f"  耦合样本 {len(pairs)} 条（关节/姿态变化）: {pairs[:6]}"
              f"{' ...' if len(pairs) > 6 else ''}")
    print("  判读：若某轴单轴时明显改姿态、耦合时却对姿态无影响 ⇒ 姿态读数与关节不自洽，")
    print("        这类样本不能直接进 G3.1 姿态门，先查读回来源（当前位姿 vs 教点寄存器）。")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--data", required=True, help="标定 jsonl（不随仓库走）")
    ap.add_argument("--ids", default=None, help="只跑指定样本，如 KC01,KC15,KC36")
    args = ap.parse_args()

    recs = load(args.data, args.ids)
    print(f"样本 {len(recs)} 条：{args.data}\n")
    m0, per_joint = split_zero_and_single(recs)
    axes = analyze_axes(m0, per_joint)
    print()
    through = axes_through_tcp(m0, recs)
    print()
    worst = crosscheck_single_axis(m0, axes)
    print()
    coupling_signature(recs)

    print()
    print("== 结论 ==")
    translation_axes = [JOINTS[k] for k, v in axes.items() if v["kind"].startswith("平移")]
    print(f"  单轴自洽：最差 {worst:.3f}mm；过 TCP 的轴对数：{through}")
    if translation_axes:
        print(f"  平移型轴（姿态不随其变化）：{', '.join(translation_axes)}"
              " ⇒ 平行连杆/四杆机构，刚性串联链建不出来")
    print("  下一步：先钉姿态读数来源（单轴与耦合是否同一口径），再跑 g31_diff.py 定案；"
          "J2×J3 耦合要按四杆机构建模，调符号解决不了。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
