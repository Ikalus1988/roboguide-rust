#!/usr/bin/env python3
"""生成**合成夹具** `tests/fixtures/equiv_synth.jsonl`（等效模型的 FK 自检样本）。

为什么要有这个脚本（2026-11-30）：夹具里的 `xyzwpr_f2` 是**按 FK 口径算出来的**
⇒ FK 一改（这次是**腕部链**修正：J5 轴随上游转），夹具必须重算 ⇒ 否则
CLI 测试会拿旧口径的数据判新口径的模型 ⇒ 假失败。

⚠ **数据政策**：这里全是**自造的玩具机**参数与自算的位姿 ⇒ 可以入库；
真机参数与真机采样**一律不入库**。

口径必须与 `crates/rgx-kin/src/equiv.rs::forward()` 一致：
  位置：J2 平行四边形平移 → J3 绕 J3 轴 → J4 绕 J4 轴（轴过 TCP）→
        **J5 绕 R3·R4·j5.dir（轴过 J5 点）** → J6 绕 J6 轴（轴过 TCP）→ J1 基座回转
  姿态：R = R1·R3·R4·R5·R6·A0（R5 在局部系里做 ⇒ 矩阵连乘 R3·R4·R5·R6）
"""
import json
import math
from pathlib import Path

MODEL = {
    "name": "SYNTH equivalent arm",
    "tcp_zero": [100.0, 0.0, 50.0],
    "tcp_zero_wpr": [0.0, -90.0, 0.0],
    "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
    "j2": {"crank": [0.0, 0.0, 30.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
    "j3": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
    "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
    "j5": {"point": [80.0, 0.0, 50.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
    "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
}

# (id, 关节角, 构型串)
POSES = [
    ("EQ01", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ02", [30.0, 0.0, 0.0, 0.0, 0.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ03", [0.0, 45.0, 0.0, 0.0, 0.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ04", [0.0, 0.0, -30.0, 0.0, 0.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ05", [0.0, 0.0, 0.0, 25.0, 0.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ06", [0.0, 0.0, 0.0, 0.0, 40.0, 0.0], "N U T, 0, 0, 0"),
    ("EQ07", [0.0, 0.0, 0.0, 0.0, 0.0, 35.0], "N U T, 0, 0, 0"),
    # J4∧J5 复合姿：**腕俯仰轴随前臂翻滚**（2026-11-30 修的 bug 就是这一类姿态）
    ("EQ08", [15.0, 20.0, -25.0, 10.0, -30.0, 15.0], "N U T, 0, 0, 0"),
]


def rot_axis(axis, deg):
    a = [x / math.sqrt(sum(v * v for v in axis)) for x in axis]
    x, y, z = a
    t = math.radians(deg)
    c, s = math.cos(t), math.sin(t)
    k = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]]
    km = [[sum(k[i][t] * k[t][j] for t in range(3)) for j in range(3)] for i in range(3)]
    return [
        [
            (1.0 if i == j else 0.0) + s * k[i][j] + (1.0 - c) * km[i][j]
            for j in range(3)
        ]
        for i in range(3)
    ]


def matmul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


def matvec(m, v):
    return [sum(m[i][k] * v[k] for k in range(3)) for i in range(3)]


def rot_about(p, origin, r):
    v = [p[i] - origin[i] for i in range(3)]
    w = matvec(r, v)
    return [w[i] + origin[i] for i in range(3)]


def rot_z(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]


def rot_y(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]


def rot_x(deg):
    a = math.radians(deg)
    c, s = math.cos(a), math.sin(a)
    return [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]


def forward(j):
    m = MODEL
    tcp = list(m["tcp_zero"])
    j5p = list(m["j5"]["point"])
    j3p = list(m["j3"]["point"])
    crank = list(m["j2"]["crank"])
    r2 = rot_axis(m["j2"]["dir"], m["j2"]["sign"] * j[1])
    turned = matvec(r2, crank)
    shift = [turned[i] - crank[i] for i in range(3)]
    tcp = [tcp[i] + shift[i] for i in range(3)]
    j5p = [j5p[i] + shift[i] for i in range(3)]
    j3p = [j3p[i] + shift[i] for i in range(3)]
    r3 = rot_axis(m["j3"]["dir"], m["j3"]["sign"] * j[2])
    tcp = rot_about(tcp, j3p, r3)
    j5p = rot_about(j5p, j3p, r3)
    r4 = rot_axis(m["j4"]["dir"], m["j4"]["sign"] * j[3])
    # J4：前臂滚转轴 = 过腕心 C（j5p）的 R3·j4.dir（C 是 J4∩J5 交点 ⇒ 在轴上不动）。
    # ⚠ 不许「绕固定 j4.dir 过 TCP 转 j5p」——J3≠0 时会把 J5 转轴中心甩飞
    #   （2026-12-01 与 equiv.rs 同步修正；旧口径只在 J3≠0∧J4≠0∧J5≠0 行上有差）。
    j4_axis = matvec(r3, m["j4"]["dir"])
    r4_arm = rot_axis(j4_axis, m["j4"]["sign"] * j[3])
    tcp = rot_about(tcp, j5p, r4_arm)
    # J5：轴方向随上游转（R3·R4·j5.dir）—— 与 equiv.rs 一致
    j5_axis = matvec(r3, matvec(r4, m["j5"]["dir"]))
    r5_arm = rot_axis(j5_axis, m["j5"]["sign"] * j[4])
    tcp = rot_about(tcp, j5p, r5_arm)
    r5 = rot_axis(m["j5"]["dir"], m["j5"]["sign"] * j[4])
    r6 = rot_axis(m["j6"]["dir"], m["j6"]["sign"] * j[5])
    a0 = matmul(matmul(rot_z(m["tcp_zero_wpr"][0]), rot_y(m["tcp_zero_wpr"][1])),
                rot_x(m["tcp_zero_wpr"][2]))
    rot = matmul(matmul(matmul(matmul(r3, r4), r5), r6), a0)
    r1 = rot_axis(m["j1"]["dir"], m["j1"]["sign"] * j[0])
    world = rot_about(tcp, m["j1"]["point"], r1)
    rot = matmul(r1, rot)
    return world, rot


def matrix_to_wpr(m):
    """矩阵 → (W, P, R)（与 `rgx_kin::pose::Pose::from_mat4` 同口径：
    |P| ≤ 90；万向锁（P = ±90）时 R = 0、偏航全记到 W）。"""
    sin_p = max(-1.0, min(1.0, -m[2][0]))
    p = math.asin(sin_p)
    cos_p = math.sqrt(max(0.0, 1.0 - sin_p * sin_p))
    if cos_p < 1e-9:
        combined = (math.atan2(m[0][1], m[1][1]) if sin_p > 0
                    else math.atan2(-m[0][1], m[1][1]))
        w = -combined if sin_p > 0 else combined
        r = 0.0
    else:
        w = math.atan2(m[1][0], m[0][0])
        r = math.atan2(m[2][1], m[2][2])
    return math.degrees(w), math.degrees(p), math.degrees(r)


def main() -> int:
    out = Path(__file__).resolve().parents[1] / "tests" / "fixtures" / "equiv_synth.jsonl"
    rows = []
    for pid, j, cfg in POSES:
        pos, rot = forward(j)
        w, p, r = matrix_to_wpr(rot)
        rows.append({
            "id": pid,
            "j_deg": list(j),
            "xyzwpr_f2": [pos[0], pos[1], pos[2], r, p, w],
            "cfg": cfg,
            "arrived": True,
        })
    out.write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n", encoding="utf-8"
    )
    print(f"wrote {len(rows)} rows -> {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
