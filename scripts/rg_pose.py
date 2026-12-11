"""S4 回读位姿的口径helper（脚本共用）——**脚本侧唯一口径实现**。

## 口径

仓库内部一律用 **FANUC 标准 `R = Rz(R)·Ry(P)·Rx(W)`**——`W` 绕 **X**、`P` 绕
**Y**、`R` 绕 **Z**，与 `crates/rgx-kin/src/pose.rs` 同一套字母。

FANUC COM 回读对象的 `IXyzWpr` / `Formats(2)` 给的六个数是**标准序
`[X, Y, Z, W, P, R]`**（`W` 在索引 3、`R` 在索引 5），不需要互换。

## 一段被推翻的历史（2026-12-11 真机对拍后订正）

2026-11-28 这里认定「回读是 `[X, Y, Z, R, P, W]`、W 与 R 互换」，并给出
「只有按 `(R, P, W)` 读，51 姿才能被一台刚体机构解释」的判据。那条判据**本身成立**，
但它是在「`Pose` 的 `w` 字段存的是 **Z** 角、`r` 存的是 **X** 角」的旧标签下做的：
旧口径 `Rz(w)·Ry(p)·Rx(r)` 配 `(R,P,W)` 读法，与真口径 `Rz(r)·Ry(p)·Rx(w)` 配
`(W,P,R)` 读法给出**同一个矩阵**⇒ 两套说法是同一件事的两种命名。

真机 `SHOW CURPOS` 与 `CR-14iA/L` 六组关节角逐位对拍（`docs/k4-cr14-result.md`）
确认了后者：标签按 FANUC 归位、数组读标准序。所以：

- 回读 **不换**（`xyzwpr_f2_to_wpr` 直取后三位）；
- `selrate --sample-wpr` 默认已是 `w-p-r`（`r-p-w` 只留作复现旧结论的开关）；
- 各脚本不要再自带一份公式——模块里漂了 5 份副本，就是这次「同一个根因要在六处改」的由来。
"""

from __future__ import annotations
import math


def xyzwpr_f2_to_wpr(pose6) -> tuple[float, float, float]:
    """`[X, Y, Z, W, P, R]` → 仓库口径 `(W, P, R)`（度）。

    回读数组就是 FANUC 标准序，直接取后三位；`W` 是绕 X 的角、`R` 是绕 Z 的角。
    """
    if len(pose6) < 6:
        raise ValueError(f"xyzwpr_f2 needs 6 numbers, got {len(pose6)}")
    x, y, z, w, p, r = pose6[:6]
    return (float(w), float(p), float(r))


def xyzwpr_f2_to_xyz(pose6) -> tuple[float, float, float]:
    """`[X, Y, Z, W, P, R]` → `(X, Y, Z)`（mm）。"""
    if len(pose6) < 3:
        raise ValueError(f"xyzwpr_f2 needs at least 3 numbers, got {len(pose6)}")
    return (float(pose6[0]), float(pose6[1]), float(pose6[2]))


def wpr_to_matrix(w_deg: float, p_deg: float, r_deg: float) -> list[list[float]]:
    """FANUC `XYZWPR` → 3×3 旋转阵：**`R = Rz(R)·Ry(P)·Rx(W)`**。

    脚本侧的唯一口径实现（`crates/rgx-kin/src/pose.rs::to_mat4` 同款）；
    各脚本不要再自己抄一份公式——同一个根因已经在 `rgx-geom`/`selrate`/`frames`
    里各复制过一次，抄一份就多一个漂移点。
    """
    w, p, r = (math.radians(v) for v in (w_deg, p_deg, r_deg))
    cw, sw = math.cos(w), math.sin(w)
    cp, sp = math.cos(p), math.sin(p)
    cr, sr = math.cos(r), math.sin(r)
    rz = [[cr, -sr, 0.0], [sr, cr, 0.0], [0.0, 0.0, 1.0]]
    ry = [[cp, 0.0, sp], [0.0, 1.0, 0.0], [-sp, 0.0, cp]]
    rx = [[1.0, 0.0, 0.0], [0.0, cw, -sw], [0.0, sw, cw]]

    def mul(a, b):
        return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)]
                for i in range(3)]

    return mul(mul(rz, ry), rx)


def _normalize_deg(angle_deg: float) -> float:
    """`rgx_kin::normalize_deg` 同口径（折到 `(-180, 180]`）。"""
    a = math.fmod(angle_deg, 360.0)
    if a > 180.0:
        a -= 360.0
    elif a <= -180.0:
        a += 360.0
    return a


def _snap_zero(v: float) -> float:
    """浮点残差收成 `0.0`（`Pose::from_mat4` 的 `snap_zero` 同口径）。"""
    return 0.0 if abs(v) < 1e-12 else v


def matrix_to_wpr(m) -> tuple[float, float, float]:
    """3×3 旋转阵 → `(W, P, R)`（度），`Pose::from_mat4` 同口径。

    `P ∈ [-90, 90]`；万向锁（`|P| = 90`）时约定 `R = 0`、合并量全部记到 `W`。
    """
    sin_p = max(-1.0, min(1.0, -m[2][0]))
    p = math.asin(sin_p)
    cos_p = math.sqrt(max(0.0, 1.0 - sin_p * sin_p))
    if cos_p < 1e-9:
        combined = (math.atan2(m[0][1], m[1][1]) if sin_p > 0.0
                    else math.atan2(-m[0][1], m[1][1]))
        w, r = combined, 0.0
    else:
        w = math.atan2(m[2][1], m[2][2])
        r = math.atan2(m[1][0], m[0][0])
    return (_snap_zero(_normalize_deg(math.degrees(w))),
            _snap_zero(math.degrees(p)),
            _snap_zero(_normalize_deg(math.degrees(r))))
