#!/usr/bin/env python3
"""从 S4 标定采样**反解**一台等效运动学模型（写 JSON）。

背景：厂商 `*-3d.def` 是 CAD 摆放、不是运动学真源（docs/kin-model.md §3.5）。
M-900iB/330L 上它的 FK 与真机差到米级 ⇒ 关节级判据（G3.1 选解一致率）算不出来。
本脚本走第二条路：把采样当监督信号，反解出**一台等效模型**（结构 + 参数），
让 FK 能复现真机位姿（验收口径：位置 ≤ 0.05mm、姿态 ≤ 0.01°）。

模型结构（与 crates/rgx-kin/src/equiv.rs 同构）：

  J1  绕基座 Z 轴（过原点）回转整条臂
  J2  平行四边形：平台沿圆弧**平移**、姿态不变（曲柄向量 = TCP零位 − 弧心）
  J3  绕 J3 轴（∥ 基座 Y）真回转
  J4  绕**过当前 TCP**、方向 ∥ 基座 X 的轴转（腕轴过 TCP ⇒ TCP 不动）
  J5  绕 J5 轴（∥ 基座 Y，距 TCP 80mm）转
  J6  与 J4 同轴

用法：

  python scripts/fit_equiv_model.py --samples <jsonl> --out <model.json>

数据不入库：输入在数据目录，输出也写到数据目录（仓库只留脚本与合成夹具）。
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

import numpy as np


# ── 位姿口径 ────────────────────────────────────────────────────────────────
def rot_x(deg: float) -> np.ndarray:
    a = math.radians(deg)
    return np.array([[1, 0, 0], [0, math.cos(a), -math.sin(a)], [0, math.sin(a), math.cos(a)]])


def rot_y(deg: float) -> np.ndarray:
    a = math.radians(deg)
    return np.array([[math.cos(a), 0, math.sin(a)], [0, 1, 0], [-math.sin(a), 0, math.cos(a)]])


def rot_z(deg: float) -> np.ndarray:
    a = math.radians(deg)
    return np.array([[math.cos(a), -math.sin(a), 0], [math.sin(a), math.cos(a), 0], [0, 0, 1]])


def rot_axis(axis, deg: float) -> np.ndarray:
    a = np.array(axis, dtype=float)
    a /= np.linalg.norm(a)
    t = math.radians(deg)
    c, s = math.cos(t), math.sin(t)
    k = np.array([[0, -a[2], a[1]], [a[2], 0, -a[0]], [-a[1], a[0], 0]])
    return np.eye(3) + s * k + (1 - c) * k @ k


def rot_about(p: np.ndarray, origin: np.ndarray, r: np.ndarray) -> np.ndarray:
    return origin + r @ (p - origin)


def pose_matrix(wpr, order: str) -> np.ndarray:
    """位姿 → 旋转阵。`order='r-p-w'`：采样给的是 (R,P,W)；`order='w-p-r'`：标准。"""
    if order == "r-p-w":
        r, p, w = wpr
    else:
        w, p, r = wpr
    return rot_z(w) @ rot_y(p) @ rot_x(r)


def angle_between(a: np.ndarray, b: np.ndarray) -> float:
    return math.degrees(
        math.acos(max(-1.0, min(1.0, (np.trace(a.T @ b) - 1.0) / 2.0)))
    )


# ── 采样 ────────────────────────────────────────────────────────────────────
def load(path: Path, order: str):
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        rec = json.loads(line)
        j = np.array(rec["j_deg"], dtype=float)
        xyzwpr = rec.get("xyzwpr_f2")
        if xyzwpr is None:
            continue
        pos = np.array(xyzwpr[:3], dtype=float)
        wpr = np.array(xyzwpr[3:6], dtype=float)
        out.append({"id": rec.get("id", "?"), "j": j, "pos": pos, "wpr": wpr})
    return out


def family(samples, axis: int):
    """只动一根轴的样本族（其余轴视为 0）。

    容差 0.1°（2026-11-30 修正）：真实控制器回读带伺服残差——J4/J6 共轴
    漂移 ±0.03°、引导残差 ~0.04° 是常态（G13X 实测），1e-9 的理想过滤会把
    **全部样本**滤光。拟合数学仍用真实回读 j，只有「算不算 0」放宽。
    """
    return [
        s
        for s in samples
        if abs(s["j"][axis]) > 0.1
        and all(abs(s["j"][k]) < 0.1 for k in range(6) if k != axis)
    ]


def fit_circle(points):
    """最小二乘拟合圆（xz 平面上的点）。"""
    a = np.array([[p[0], p[1], 1.0] for p in points])
    b = np.array([p[0] ** 2 + p[1] ** 2 for p in points])
    sol, *_ = np.linalg.lstsq(a, b, rcond=None)
    cx, cy = sol[0] / 2.0, sol[1] / 2.0
    r = math.sqrt(max(0.0, sol[2] + cx * cx + cy * cy))
    return np.array([cx, cy]), r


def arc_sign(center, p0, p1, theta0, theta1) -> float:
    """由两个样本定出「绕 +Y 转多少度」的符号（+1/-1）。"""
    v0 = np.array([p0[0] - center[0], p0[2] - center[1]])
    v1 = np.array([p1[0] - center[0], p1[2] - center[1]])
    a0 = math.atan2(v0[1], v0[0])
    a1 = math.atan2(v1[1], v1[0])
    delta = math.degrees(a1 - a0)
    while delta > 180:
        delta -= 360
    while delta < -180:
        delta += 360
    # 绕 +Y 转 φ ⇒ xz 平面极角变化 −φ
    return 1.0 if abs(delta + (theta1 - theta0)) < abs(delta - (theta1 - theta0)) else -1.0


# ── 模型 ────────────────────────────────────────────────────────────────────
def evaluate(samples, params, order):
    """按模型算残差（位置 mm / 姿态 deg）。返回 (max_pos, max_ori, rows)。"""
    tcp0 = np.array(params["tcp_zero"], dtype=float)
    a0 = params["tcp_zero_wpr_matrix"]
    j1 = params["j1"]
    j2 = params["j2"]
    j3 = params["j3"]
    j4 = params["j4"]
    j5 = params["j5"]
    j6 = params["j6"]
    worst_pos = 0.0
    worst_ori = 0.0
    rows = []
    for s in samples:
        t1, t2, t3, t4, t5, t6 = s["j"]
        # J2：平行四边形 → 平台平移
        crank = np.array(j2["crank"], dtype=float)
        shift = rot_axis(j2["dir"], j2["sign"] * t2) @ crank - crank
        tcp = tcp0 + shift
        p3 = np.array(j3["point"], dtype=float) + shift
        q5 = np.array(j5["point"], dtype=float) + shift
        # J3
        r3 = rot_axis(j3["dir"], j3["sign"] * t3)
        tcp = rot_about(tcp, p3, r3)
        q5 = rot_about(q5, p3, r3)
        # J4：轴过当前 TCP
        r4 = rot_axis(j4["dir"], j4["sign"] * t4)
        q5 = rot_about(q5, tcp, r4)
        # J5：轴过当前 J5 点
        # ⚠⚠ **位置链里 J5 轴方向要随上游转**（2026-11-30 修正，与
        # crates/rgx-kin/src/equiv.rs 的 forward() 同步）：
        # 腕俯仰轴**长在前臂上** ⇒ J3/J4 转了以后它也跟着转 ⇒ 臂系里的方向是
        # R3·R4·j5.dir ⇒ 绕**固定**的 j5.dir 转会把 J4≠0 ∧ J5≠0 的姿态位置
        # 算错最多 ~0.5m（实测本机 499.8mm），而姿态仍然对 ⇒ 极隐蔽。
        r5 = rot_axis(j5["dir"], j5["sign"] * t5)
        j5_axis = r3 @ r4 @ np.array(j5["dir"], dtype=float)
        r5_arm = rot_axis(j5_axis, j5["sign"] * t5)
        tcp = rot_about(tcp, q5, r5_arm)
        # J6：轴过当前 TCP（TCP 不动）
        r6 = rot_axis(j6["dir"], j6["sign"] * t6)
        rot = rot_axis([0, 0, 1], j1["sign"] * t1) @ r3 @ r4 @ r5 @ r6 @ a0
        pos = rot_axis([0, 0, 1], j1["sign"] * t1) @ tcp
        meas = pose_matrix(s["wpr"], order)
        dp = float(np.linalg.norm(pos - s["pos"]))
        do = angle_between(meas, rot)
        worst_pos = max(worst_pos, dp)
        worst_ori = max(worst_ori, do)
        rows.append({"id": s["id"], "pos_mm": dp, "ori_deg": do})
    return worst_pos, worst_ori, rows


def build_params(samples, order):
    """从采样反解参数（结构固定，数值由单轴族拟合）。"""
    zero = [s for s in samples if np.abs(s["j"]).max() < 0.1]  # 见 family() 容差说明
    if not zero:
        raise SystemExit("no zero pose in the samples")
    z = zero[0]
    tcp0 = z["pos"].copy()
    a0 = pose_matrix(z["wpr"], order)

    # J1：轨迹圆的圆心 = 轴上点（平面 xy），方向 = Z
    j1_family = family(samples, 0)
    if j1_family:
        c1, _ = fit_circle([(s["pos"][0], s["pos"][1]) for s in j1_family] + [(z["pos"][0], z["pos"][1])])
        j1_point = [float(c1[0]), float(c1[1]), 0.0]
    else:
        j1_point = [0.0, 0.0, 0.0]

    # J2：轨迹圆（xz 平面）→ 曲柄向量 = TCP零位 − 弧心；符号由两点定
    j2_family = family(samples, 1)
    if not j2_family:
        raise SystemExit("no single-axis J2 samples")
    c2, _ = fit_circle([(s["pos"][0], s["pos"][2]) for s in j2_family] + [(z["pos"][0], z["pos"][2])])
    crank = np.array([tcp0[0] - c2[0], 0.0, tcp0[2] - c2[1]])
    j2_sign = arc_sign(c2, z["pos"], j2_family[0]["pos"], 0.0, j2_family[0]["j"][1])

    # J3：轨迹圆（xz 平面）→ J3 轴上的点
    j3_family = family(samples, 2)
    if not j3_family:
        raise SystemExit("no single-axis J3 samples")
    c3, _ = fit_circle([(s["pos"][0], s["pos"][2]) for s in j3_family] + [(z["pos"][0], z["pos"][2])])
    j3_point = [float(c3[0]), 0.0, float(c3[1])]
    j3_sign = arc_sign(c3, z["pos"], j3_family[0]["pos"], 0.0, j3_family[0]["j"][2])

    # J5：轨迹圆（xz 平面）→ J5 轴上的点
    j5_family = family(samples, 4)
    if not j5_family:
        raise SystemExit("no single-axis J5 samples")
    c5, _ = fit_circle([(s["pos"][0], s["pos"][2]) for s in j5_family] + [(z["pos"][0], z["pos"][2])])
    j5_point = [float(c5[0]), 0.0, float(c5[1])]
    j5_sign = arc_sign(c5, z["pos"], j5_family[0]["pos"], 0.0, j5_family[0]["j"][4])

    params = {
        "tcp_zero": [float(v) for v in tcp0],
        "tcp_zero_wpr_matrix": a0,
        "j1": {"point": j1_point, "dir": [0.0, 0.0, 1.0], "sign": 1.0},
        "j2": {"crank": [float(v) for v in crank], "dir": [0.0, 1.0, 0.0], "sign": j2_sign},
        "j3": {"point": j3_point, "dir": [0.0, 1.0, 0.0], "sign": j3_sign},
        "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
        "j5": {"point": j5_point, "dir": [0.0, 1.0, 0.0], "sign": j5_sign},
        "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
    }
    return params


def search_signs(samples, params, order):
    """腕部（J4/J6）符号：相对姿态里轴向 ∥X，符号在两个族之间一致。"""
    best = None
    for s4 in (1.0, -1.0):
        for s6 in (1.0, -1.0):
            trial = dict(params)
            trial["j4"] = dict(params["j4"], sign=s4)
            trial["j6"] = dict(params["j6"], sign=s6)
            wp, wo, _ = evaluate(samples, trial, order)
            if best is None or (wp, wo) < best[0]:
                best = ((wp, wo), trial)
    return best[1], best[0]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--samples", required=True, type=Path)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument(
        "--name",
        default="M-900iB/330L (S4 等效模型)",
        help="模型名（写进 JSON）",
    )
    args = ap.parse_args()

    # 两种 WPR 读法都试：哪一读法能让**一台刚体机构**解释全部样本，就用哪一读法。
    # （S4 回读给的是 (R,P,W)；按 (W,P,R) 读会把 J3/J5 族残差变成 2×关节角。）
    results = []
    for order in ("r-p-w", "w-p-r"):
        samples = load(args.samples, order)
        if not samples:
            print(f"FAIL no usable samples in {args.samples}", file=sys.stderr)
            return 1
        params = build_params(samples, order)
        params, (wp, wo) = search_signs(samples, params, order)
        results.append((wp, wo, order, params, samples))
        print(f"order={order}: worst pos {wp:.6f} mm, worst ori {wo:.6f} deg")
    wp, wo, order, params, samples = min(results, key=lambda r: (r[0], r[1]))
    print(f"\nchosen WPR order: {order}")
    print(f"model self-check: worst position {wp:.6f} mm, worst orientation {wo:.6f} deg")
    if wp > 0.05 or wo > 0.01:
        print("FAIL model does not meet the 0.05mm / 0.01deg gate", file=sys.stderr)
        return 1

    # 写 JSON（矩阵部分转回仓库口径的 WPR）
    a0 = params["tcp_zero_wpr_matrix"]
    sin_p = max(-1.0, min(1.0, -a0[2][0]))
    p = math.degrees(math.asin(sin_p))
    cos_p = math.cos(math.radians(p))
    if cos_p < 1e-9:
        combined = math.atan2(a0[0][1], a0[1][1]) if sin_p > 0 else math.atan2(-a0[0][1], a0[1][1])
        w = math.degrees(-combined if sin_p > 0 else combined)
        r = 0.0
    else:
        w = math.degrees(math.atan2(a0[1][0], a0[0][0]))
        r = math.degrees(math.atan2(a0[2][1], a0[2][2]))
    out = {
        "name": args.name,
        "calibrated": True,
        "source": f"S4 标定采样 {args.samples.name}（scripts/fit_equiv_model.py 反解）",
        "note": (
            "等效模型：J2 是平行四边形（平台平移、姿态不变），J4/J6 轴过 TCP；"
            "各关节轴方向固定在臂坐标系（不随上游转）。"
            f"采样 WPR 分量顺序按 {order} 读。"
        ),
        "tcp_zero": params["tcp_zero"],
        "tcp_zero_wpr": [w, p, r],
        "j1": params["j1"],
        "j2": params["j2"],
        "j3": params["j3"],
        "j4": params["j4"],
        "j5": params["j5"],
        "j6": params["j6"],
    }
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(out, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"wrote {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
