#!/usr/bin/env python3
"""WPR 口径的脚本侧回归（纯离线，不接控制器）。

## 为什么需要它（2026-12-11）

`Pose` 的 `w`/`r` 字母曾与 FANUC 反着用（`w` 存绕 Z 的角、`r` 存绕 X 的角），
`R = Rz(W)·Ry(P)·Rx(R)` 这个**写错的式子**被抄进了 5 个脚本。根因在 Rust 侧修掉后
（需求 v22 / `d7d1753`），脚本侧还留着 5 份副本 ⇒ 同一个根因要改六处，而且
**下一次谁再"顺手修一下"就会改出一半对一半错**。

判据（每条都对应一次真实踩坑）：

1. **字母与轴绑定**：`W` 绕 X、`P` 绕 Y、`R` 绕 Z ⇒ `R = Rz(R)·Ry(P)·Rx(W)`。
   旧式子对同一个三元组给的是**另一个矩阵**（W=90/ R=0 时把 +Y 转成 −X）。
2. **回读数组是标准序**：`xyzwpr_f2 = [X,Y,Z,W,P,R]`，后三位不互换。
3. **脚本镜像只有一份公式**：`g24_interop.rot` / `t08.wpr_to_mat` / `g31_diff.wpr_to_R` /
   `kin_readback_probe._rot` 必须与 `rg_pose.wpr_to_matrix` **逐元素相同**（1e-12）。
4. **矩阵↔WPR 往返自洽**，且万向锁（`|P|=90`）时口径约定 `R = 0`、合并量记到 `W`
   （与控制器零位 `W=180 P=−90 R=0` 同口径）。
5. **合成夹具可复现**：`gen_equiv_fixture.py` 重新生成的文件与
   `tests/fixtures/equiv_synth.jsonl` **逐字节相同**（字母订正不改变输出）。

用法：`python3 scripts/test_wpr_convention.py`（退出码 0 = 全过）
"""

from __future__ import annotations

import importlib
import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
sys.path.insert(0, str(HERE))

if hasattr(sys.stdout, "reconfigure"):  # Windows 控制台默认 GBK，中文用例会拖 UnicodeEncodeError
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

import rg_pose  # noqa: E402

TOL = 1e-12

# 覆盖三类：只有 W、只有 R、一般姿态；再加 K4 真机 `SHOW CURPOS` 的四组读数
# （`docs/k4-cr14-result.md` §七/§八，`CR-14iA/L`）。
CASES = [
    (0.0, 0.0, 0.0),
    (90.0, 0.0, 0.0),
    (0.0, 0.0, 90.0),
    (30.0, 20.0, 10.0),
    (180.0, -90.0, 0.0),
    (67.204, -28.024, 101.170),
    (0.0, -65.0, -165.0),
    (77.791, -64.697, 169.012),
    (0.0, -45.0, 180.0),
]


def old_formula(w_deg: float, p_deg: float, r_deg: float) -> list[list[float]]:
    """2026-12-11 之前那份**错的**式子：`Rz(W)·Ry(P)·Rx(R)`（用来自证「判据有区分力」）。"""
    w, p, r = (math.radians(v) for v in (w_deg, p_deg, r_deg))
    cw, sw = math.cos(w), math.sin(w)
    cp, sp = math.cos(p), math.sin(p)
    cr, sr = math.cos(r), math.sin(r)
    rz = [[cw, -sw, 0.0], [sw, cw, 0.0], [0.0, 0.0, 1.0]]
    ry = [[cp, 0.0, sp], [0.0, 1.0, 0.0], [-sp, 0.0, cp]]
    rx = [[1.0, 0.0, 0.0], [0.0, cr, -sr], [0.0, sr, cr]]

    def mul(a, b):
        return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)]
                for i in range(3)]

    return mul(mul(rz, ry), rx)


def max_abs_diff(a, b) -> float:
    return max(abs(a[i][j] - b[i][j]) for i in range(3) for j in range(3))


def apply(m, v):
    return [sum(m[i][k] * v[k] for k in range(3)) for i in range(3)]


def check(cond: bool, label: str, detail: str = "") -> bool:
    print(("  ok  " if cond else "  FAIL") + f"  {label}" + (f" — {detail}" if detail else ""))
    return cond


def main() -> int:
    ok = True

    print("① 字母与轴绑定：W 绕 X、P 绕 Y、R 绕 Z")
    m = rg_pose.wpr_to_matrix(90.0, 0.0, 0.0)
    y_to_z = apply(m, [0.0, 1.0, 0.0])
    ok &= check(abs(y_to_z[1]) < TOL and abs(y_to_z[2] - 1.0) < TOL,
                "W=90° 把 +Y 转到 +Z", f"got {[round(v, 9) for v in y_to_z]}")
    m = rg_pose.wpr_to_matrix(0.0, 0.0, 90.0)
    x_to_y = apply(m, [1.0, 0.0, 0.0])
    ok &= check(abs(x_to_y[0]) < TOL and abs(x_to_y[1] - 1.0) < TOL,
                "R=90° 把 +X 转到 +Y", f"got {[round(v, 9) for v in x_to_y]}")
    m = rg_pose.wpr_to_matrix(0.0, -90.0, 0.0)
    z_to_mx = apply(m, [0.0, 0.0, 1.0])
    ok &= check(abs(z_to_mx[0] + 1.0) < TOL, "P=−90° 把 +Z 转到 −X（导出件轴系翻转）")

    print("② 旧式子必须给不同矩阵（判据有区分力，不是恒真断言）")
    bad = 0
    for w, p, r in CASES:
        if w == 0.0 and r == 0.0:
            continue  # 只有 P 时新旧一致（正是当年看不出来的原因之一）
        d = max_abs_diff(rg_pose.wpr_to_matrix(w, p, r), old_formula(w, p, r))
        if d > 1e-6:
            bad += 1
    ok &= check(bad >= 6, f"旧式子在 {bad} 组姿态上与真口径不同", "（只动 P 时新旧一致，那是历史坑）")

    print("③ 回读数组是标准序 `[X,Y,Z,W,P,R]`")
    wpr = rg_pose.xyzwpr_f2_to_wpr([100.0, 200.0, 300.0, 10.0, 20.0, 30.0])
    ok &= check(wpr == (10.0, 20.0, 30.0), "xyzwpr_f2_to_wpr 直取后三位", f"got {wpr}")

    print("④ 脚本镜像与 rg_pose 逐元素相同")
    mirrors = [
        ("g24_interop.rot", lambda t: importlib.import_module("g24_interop").rot(t)),
        ("t08_branch_analysis.wpr_to_mat",
         lambda t: importlib.import_module("t08_branch_analysis").wpr_to_mat(*t)),
        ("g31_diff.wpr_to_R", lambda t: importlib.import_module("g31_diff").wpr_to_R(*t)),
        ("kin_readback_probe._rot",
         lambda t: importlib.import_module("kin_readback_probe")._rot(t)),
    ]
    for name, fn in mirrors:
        worst = 0.0
        try:
            for t in CASES:
                worst = max(worst, max_abs_diff(fn(t), rg_pose.wpr_to_matrix(*t)))
        except Exception as e:  # noqa: BLE001
            ok &= check(False, f"{name} 可用", f"{type(e).__name__}: {e}")
            continue
        ok &= check(worst < TOL, f"{name} == rg_pose.wpr_to_matrix", f"max |Δ| = {worst:.3e}")

    print("⑤ 矩阵 ↔ WPR 往返 + 万向锁约定")
    worst = 0.0
    for t in CASES:
        back = rg_pose.matrix_to_wpr(rg_pose.wpr_to_matrix(*t))
        d = max_abs_diff(rg_pose.wpr_to_matrix(*back), rg_pose.wpr_to_matrix(*t))
        worst = max(worst, d)
    ok &= check(worst < 1e-9, "重建矩阵一致（等价分支也允许）", f"max |Δ| = {worst:.3e}")
    w, p, r = rg_pose.matrix_to_wpr(rg_pose.wpr_to_matrix(123.0, -90.0, 45.0))
    ok &= check(abs(p + 90.0) < 1e-9 and r == 0.0,
                "P=−90 时 R=0、合并量记到 W", f"got W={w:.6f} P={p:.6f} R={r:.6f}")
    ctrl_zero = rg_pose.matrix_to_wpr(rg_pose.wpr_to_matrix(180.0, -90.0, 0.0))
    ok &= check(all(abs(a - b) < 1e-9 for a, b in zip(ctrl_zero, (180.0, -90.0, 0.0))),
                "控制器零位 W=180 P=−90 R=0 原样回来", f"got {[round(v, 6) for v in ctrl_zero]}")

    print("⑥ 合成夹具可复现（字母订正不改变输出）")
    fixture = REPO / "tests" / "fixtures" / "equiv_synth.jsonl"
    gen = importlib.import_module("gen_equiv_fixture")
    rows = []
    for pid, j, cfg in gen.POSES:
        pos, rot = gen.forward(j)
        w, p, r = gen.matrix_to_wpr(rot)
        rows.append({"id": pid, "j_deg": list(j),
                     "xyzwpr_f2": [pos[0], pos[1], pos[2], w, p, r],
                     "cfg": cfg, "arrived": True})
    got = "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows).encode("utf-8")
    want = fixture.read_bytes().replace(b"\r\n", b"\n")
    ok &= check(got == want, "重新生成的夹具与入库文件逐字节相同",
                f"{len(got)}B vs {len(want)}B")

    print()
    print("PASS：WPR 口径脚本侧 6 组判据全过" if ok else "FAIL：见上面 FAIL 行")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
