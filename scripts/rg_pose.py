"""S4 回读位姿的口径helper（脚本共用）。

## 为什么需要它

FANUC COM 回读对象的 `IXyzWpr` 给的六个数是 **`[X, Y, Z, R, P, W]`**——
**W 与 R 是互换的**。按 `[W, P, R]` 读，J3/J5 族（绕基座 Y 的轴）的
「位置-姿态残差」会恰好变成 `2×关节角`，看着像「采样数据不自洽」，
其实只是读反了。

判据（`docs/kin-model.md` §3.6）：只有按 `(R, P, W)` 读，51 姿才能被**一台刚体机构**
解释（残差 ≤ 0.05mm / 0.01°）；按 `(W, P, R)` 读，腕部族残差是 180°。

仓库内部一律用 **FANUC 标准 `R = Rz(W)·Ry(P)·Rx(R)`** 口径，所以读进来时要换一下。
"""

from __future__ import annotations


def xyzwpr_f2_to_wpr(pose6) -> tuple[float, float, float]:
    """`[X, Y, Z, R, P, W]` → 仓库口径 `(W, P, R)`（度）。"""
    if len(pose6) < 6:
        raise ValueError(f"xyzwpr_f2 needs 6 numbers, got {len(pose6)}")
    x, y, z, r, p, w = pose6[:6]
    return (float(w), float(p), float(r))


def xyzwpr_f2_to_xyz(pose6) -> tuple[float, float, float]:
    """`[X, Y, Z, R, P, W]` → `(X, Y, Z)`（mm）。"""
    if len(pose6) < 3:
        raise ValueError(f"xyzwpr_f2 needs at least 3 numbers, got {len(pose6)}")
    return (float(pose6[0]), float(pose6[1]), float(pose6[2]))
