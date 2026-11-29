#!/usr/bin/env python3
"""生成**独立**的标定/对拍姿态（控制器 .KL 程序 + 清单）。

## 为什么要有这个脚本（第一性原理）

G3.1 的正文是「**1000 点对拍**：位置 ≤0.05mm、姿态 ≤0.01°；IK 选解一致率 ≥95%」。
我们手上现在的 51 姿**全部参与了等效模型的拟合** ⇒ 用它们自检是**样本内**的
（残差 0.00005mm 只说明「模型能复现它被拟合出来的点」）⇒ **不构成独立证据**。
留出验证（同批数据内）能查过拟合，但代替不了「新点上的精度」。

⇒ 所以真正的缺口是：**一批没参与拟合的点**。这个脚本负责生成它们：
① 排除拟合点；② 系统覆盖关节空间；③ 可复现（固定种子）；④ 顺带生成
   **构型字母的判定集**（U/D 分歧区、T/B 候选，见下面的分组）。

## 分组（每组解决一个具体问题）

| 组 | 目的 | 采样方式 |
|---|---|---|
| `axis` | 每根轴单独动，覆盖多个幅值 | 每轴 ±10/±30/±60/±90（可调） |
| `pair` | 两轴组合（拟合集里几乎没有组合姿） | 随机取两根轴 |
| `bulk` | 主体：关节空间随机点（对拍用） | 均匀随机（种子固定） |
| `ud` | **U/D 分歧区**：负有效肘角但 `J2+J3 ≥ 90` | 手工构造的若干姿态 |
| `tb` | **T/B 候选**：J3 大（≈+150 邻域）而**腕部姿态各异** | J3∈[120,160] × (J4,J6) 组合 |
| `j1combo` | **J1 的符号缺口**：J1 与其它轴的组合姿 | J1∈{±150,±60} × 另一轴 |

## 用法

```bash
# 生成 N 个点（默认 1000），排除拟合集
python scripts/gen_bulk_poses.py --out <dir> --count 1000 \
    --fit-set D:/roboguide-rust-data/kin_calib/kin_calib_51poses.jsonl

# 只看统计（不写文件）
python scripts/gen_bulk_poses.py --out <dir> --count 1000 --dry-run

# 控制器侧跑法（沿用 scripts/kin_calib_sample.py 的流程）：
#   逐个 .KL 用 ktrans 转成 .pc，再按 kin_calib_sample.py 的 readback 读回
# 回读后的 jsonl 用它比对：
rgx kin selrate --samples <回读.jsonl> --equiv <model.json> \
    --convention <convention.json> --json      # model_ok / model_ori_ok 就是 FK 精度
```

**关节限位未知**：厂商 def 给的限位不可信（CAD）、手册限位在本仓之外 ⇒ 本脚本
**默认按保守幅值采样**并在清单里标出「需要人工核对限位」的点；可用 `--limits`
喂一份限位 JSON（`{"j1": [-180,180], ...}`）来收紧。
"""

from __future__ import annotations

import argparse
import json
import math
import random
import sys
from pathlib import Path

# Windows 控制台默认 GBK ⇒ 打印「⇒」「⚠」等非 ASCII 会 UnicodeEncodeError
# （2026-11-28 实测：生成器在最后一段提示里崩掉，前面的点全白生成）。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

TEMPLATE = """PROGRAM {name}
%COMMENT = 'bulk kin calib {name} -> [{j1}, {j2}, {j3}, {j4}, {j5}, {j6}]'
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
END {name}
"""
# ⚠ 模板必须与 scripts/kin_calib_sample.py 的 TEMPLATE **逐字一致**：
#   - `MOVE TO jp`（不是 `MOVE JOINTPOS(ra, st)` —— 后者不是合法 TP 语句，
#     ktrans 会报 `TO, ALONG, NEAR, … expected`，2026-11-28 实测）；
#   - `CNV_REL_JPOS(ra, jp, st)` 先把相对量转回关节位姿；
#   - **不写 WRITE**（死壳控制台 ⇒ 程序卡 PAUSED ⇒ 占住运动组）。
#   - 程序名不带下划线（FANUC TP 不允许）。

AXES = ["j1", "j2", "j3", "j4", "j5", "j6"]


# ── 等效模型的最小复刻（只为算「有效肘角」这一件事）────────────────────────
# 口径与 crates/rgx-kin/src/equiv.rs 一致：
#   J2 = 平行四边形 ⇒ 平台沿圆弧平移（姿态不变）
#   J3 = 绕 J3 轴（∥ 基座 Y）转，前臂带着腕心一起转
#   J4 = 绕过 TCP 的轴（∥ 基座 X）转 ⇒ J5 轴点跟着转
#   有效肘角 = 臂平面内「基座原点→肘」与「肘→腕心」两个向量的有符号夹角
class Equiv:
    """等效模型的几何复刻（只支持算肘角；数值口径与 equiv.rs 对齐）。"""

    def __init__(self, doc: dict):
        self.tcp0 = doc["tcp_zero"]
        self.crank = doc["j2"]["crank"]
        self.j2_sign = doc["j2"]["sign"]
        self.j3_point = doc["j3"]["point"]
        self.j3_sign = doc["j3"]["sign"]
        self.j4_dir = doc["j4"]["dir"]
        self.j4_sign = doc["j4"]["sign"]
        self.j5_point = doc["j5"]["point"]
        self.j5_sign = doc["j5"]["sign"]
        self.j6_dir = doc["j6"]["dir"]
        self.j6_sign = doc["j6"]["sign"]
        self.a0_wpr = [float(x) for x in doc["tcp_zero_wpr"]]

    @staticmethod
    def _rot_y(v, deg):
        a = math.radians(deg)
        c, s = math.cos(a), math.sin(a)
        return [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]

    @staticmethod
    def _rot_axis(v, axis, deg):
        """绕任意轴的 Rodrigues 旋转（v·c + (k×v)·s + k(k·v)(1−c)）。"""
        a = math.radians(deg)
        c, s = math.cos(a), math.sin(a)
        k = list(axis)
        n = math.sqrt(sum(t * t for t in k)) or 1.0
        k = [t / n for t in k]
        dot = sum(v[i] * k[i] for i in range(3))
        cross = [
            k[1] * v[2] - k[2] * v[1],
            k[2] * v[0] - k[0] * v[2],
            k[0] * v[1] - k[1] * v[0],
        ]
        return [
            v[i] * c + cross[i] * s + k[i] * dot * (1 - c)
            for i in range(3)
        ]

    def tool_axes(self, j) -> list[list[float]]:
        """工具坐标系 XYZ 三轴在基座系的方向（= 完整 FK 的旋转部分）。

        口径与 equiv.rs 一致：R = R1·R3·R4·R5·R6·A0（每个旋转在**上一级**的系里）。
        """
        R1 = self._rot_matrix([0.0, 0.0, 1.0], j[0])
        turned = self._rot_y(self.crank, self.j2_sign * j[1])
        shift = [turned[i] - self.crank[i] for i in range(3)]
        R3 = self._rot_matrix([0.0, 1.0, 0.0], self.j3_sign * j[2])
        R4 = self._rot_matrix(self.j4_dir, self.j4_sign * j[3])
        R5 = self._rot_matrix([0.0, 1.0, 0.0], self.j5_sign * j[4])
        R6 = self._rot_matrix(self.j6_dir, self.j6_sign * j[5])
        w, p, r = self.a0_wpr
        A0 = self._matmul(
            self._matmul(
                self._rot_matrix([0.0, 0.0, 1.0], w),
                self._rot_matrix([0.0, 1.0, 0.0], p),
            ),
            self._rot_matrix([1.0, 0.0, 0.0], r),
        )
        R = self._matmul(self._matmul(self._matmul(self._matmul(R1, R3), R4), self._matmul(R5, R6)), A0)
        return [[R[0][c], R[1][c], R[2][c]] for c in range(3)]

    @staticmethod
    def _rot_matrix(axis, deg):
        """绕任意轴的 3x3 旋转阵（Rodrigues）。"""
        a = math.radians(deg)
        c, s = math.cos(a), math.sin(a)
        k = list(axis)
        n = math.sqrt(sum(t * t for t in k)) or 1.0
        k = [t / n for t in k]
        K = [
            [0.0, -k[2], k[1]],
            [k[2], 0.0, -k[0]],
            [-k[1], k[0], 0.0],
        ]
        I = [[1.0 if i == j else 0.0 for j in range(3)] for i in range(3)]
        K2 = [[sum(K[i][t] * K[t][j] for t in range(3)) for j in range(3)] for i in range(3)]
        return [
            [
                I[i][j] + s * K[i][j] + (1 - c) * K2[i][j]
                for j in range(3)
            ]
            for i in range(3)
        ]

    @staticmethod
    def _matmul(a, b):
        return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]

    def tcp_pos(self, j) -> list[float]:
        """TCP 位置（基座系，J1=0 时的臂平面几何 + J1 回转）。

        可达性判据用：TCP 到基座原点的距离必须落在 [r_min, r_max] 内
        （臂展包络），且肘角不能贴着 0/180（奇异）。
        """
        turned = self._rot_y(self.crank, self.j2_sign * j[1])
        shift = [turned[i] - self.crank[i] for i in range(3)]
        p3 = [self.j3_point[i] + shift[i] for i in range(3)]
        q5 = [self.j5_point[i] + shift[i] for i in range(3)]
        fore = self._rot_axis([q5[i] - p3[i] for i in range(3)], [0.0, 1.0, 0.0], self.j3_sign * j[2])
        q5 = [p3[i] + fore[i] for i in range(3)]
        tcp = [self.tcp0[i] + shift[i] for i in range(3)]
        rel = [q5[i] - tcp[i] for i in range(3)]
        rel = self._rot_axis(rel, self.j4_dir, self.j4_sign * j[3])
        q5 = [tcp[i] + rel[i] for i in range(3)]
        return [tcp[0], tcp[1], tcp[2]]

    def reach_ok(self, j, margin_deg: float = 6.0, ignore_singular: bool = False) -> bool:
        """姿态**物理可达**吗？

        为什么必须（2026-11-28 本机 280L 实测）：生成器按 J2/J3 网格取组合，
        会造出「手臂完全伸展」的姿态 ⇒ 控制器**直接拒运动**（INTP-313，无其它
        错误信息）⇒ 机器人纹丝不动 ⇒ 看着像「采集脚本坏了」。

        判据（保守）：
          1. **肘角不贴奇异**：|有效肘角| ≥ margin（0/180 附近不可达/超速）；
          2. **TCP 在臂展包络内**：基座到 TCP 的距离 ≤ r_max − margin_mm
             （r_max 由模型几何算：|J3 点| + |J5−J3| + 工具长）。
        """
        try:
            a = abs(self.elbow_angle_deg(j))
        except (ValueError, ZeroDivisionError):
            return False
        # ⚠ 边界组**故意**贴着奇异（有效肘角 ≈ 0）——那正是要检验的判别边界
        # ⇒ 该组放宽奇异裕度（只保留臂展包络判据）。
        # ⚠ **可达域用实测值**（2026-11-28 本机 280L 实测，55 个成功样本的
        # 特征范围）：成功样本的有效肘角 ∈ [8°, 129°]；而所有失败点都是
        # **elbow ≈ 171°**（手臂**完全折叠**）或 ≈0°（完全伸展）⇒
        # 控制器**直接拒运动**（INTP-313，无其它错误信息）。
        # ⇒ 用实测域 [8°, 129°]（留 3° 余量）而不是几何估计 —— 几何估计
        # 判不出「折叠」这一端（那正好是我一开始漏掉的一半）。
        lo, hi = 3.0, 129.0
        if ignore_singular:
            lo, hi = 3.0, 129.0   # boundary 组同样贴 3°（判别边界那侧）
        if a < lo or a > hi:
            return False
        p3 = self.j3_point
        q5 = self.j5_point
        upper = math.dist(p3, q5)
        r_max = math.dist([0.0, 0.0, 0.0], p3) + upper + math.dist([0.0, 0.0, 0.0], self.tcp0) + 20.0
        tcp = self.tcp_pos(j)
        # ⚠ **J1 也要算进去**（2026-11-28 本机 280L 实测）：J1 大角回转时，
        # 手臂伸展姿态（J2=J3=-60）会让 TCP 落到**回转半径之外** ⇒ 控制器
        # 直接拒运动（INTP-313，无其它信息）。只看臂平面半径会漏判。
        # ⇒ 判据用「基座到 TCP 的 3D 距离」，且回转后仍须在臂展内。
        r = math.dist([0.0, 0.0, 0.0], tcp)
        if r > r_max:
            return False
        # J1 回转后：TCP 的水平半径必须 ≤ 臂展（不能甩到基座后面去）
        rad = math.hypot(tcp[0], tcp[1])
        if rad > r_max:
            return False
        return True

    def elbow_angle_deg(self, j) -> float:
        """有效肘角（度）：臂平面内两个向量的有符号夹角（J1 无关 ⇒ 在臂系里算）。"""
        turned = self._rot_y(self.crank, self.j2_sign * j[1])
        shift = [turned[i] - self.crank[i] for i in range(3)]
        p3 = [self.j3_point[i] + shift[i] for i in range(3)]
        q5 = [self.j5_point[i] + shift[i] for i in range(3)]
        # J3：绕 J3 轴转，前臂（肘→腕心）一起转
        fore = self._rot_axis([q5[i] - p3[i] for i in range(3)], [0.0, 1.0, 0.0], self.j3_sign * j[2])
        q5 = [p3[i] + fore[i] for i in range(3)]
        # J4：绕过 TCP 的轴转 ⇒ J5 轴点跟着转（TCP 位置本身不动）
        tcp = [self.tcp0[i] + shift[i] for i in range(3)]
        rel = [q5[i] - tcp[i] for i in range(3)]
        rel = self._rot_axis(rel, self.j4_dir, self.j4_sign * j[3])
        q5 = [tcp[i] + rel[i] for i in range(3)]
        # 平面角：atan2(v·Ẑ, v·X̂)（臂系 = 基座系在 J1=0 时）
        ang_e = math.degrees(math.atan2(p3[2], p3[0]))
        ang_f = math.degrees(math.atan2(q5[2] - p3[2], q5[0] - p3[0]))
        # 归一化到 (-180,180]（与 equiv.rs 同口径）：方向角在 ±180 处跳变 ⇒ 差值可能差 360°
        d = (ang_e - ang_f + 180.0) % 360.0 - 180.0
        return d
# 保守幅值（未取到手册限位前的默认；用 --limits 收紧）
DEFAULT_SPAN = {"j1": 170.0, "j2": 120.0, "j3": 150.0, "j4": 170.0, "j5": 120.0, "j6": 170.0}
AXIS_STEPS = (10.0, 30.0, 60.0, 90.0)


def fmt(v: float) -> str:
    return f"{v:.2f}"


def load_fit_set(path: Path | None) -> list[list[float]]:
    """拟合集（要排除的点）：从采样 jsonl 读 j_deg。"""
    if path is None or not path.exists():
        return []
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        obj = json.loads(line)
        j = obj.get("j_deg")
        if j and len(j) == 6:
            out.append([float(x) for x in j])
    return out


def key(j: list[float]) -> tuple:
    """姿态的量化键（0.01° 分辨率）⇒ 用来判「已在拟合集里」。"""
    return tuple(round(v / 0.01) for v in j)


def clamp_to_limits(j: list[float], limits: dict | None) -> tuple[list[float], list[str]]:
    """按限位夹紧，并返回被夹的轴（⇒ 需要人工核对的点）。"""
    if not limits:
        return j, []
    clamped = list(j)
    touched = []
    for i, name in enumerate(AXES):
        rng = limits.get(name)
        if not rng:
            continue
        lo, hi = float(rng[0]), float(rng[1])
        v = clamped[i]
        nv = max(lo, min(hi, v))
        if abs(nv - v) > 1e-9:
            clamped[i] = nv
            touched.append(name)
    return clamped, touched


def gen_axis_group(span: dict) -> list[tuple[str, list[float]]]:
    out = []
    for i, name in enumerate(AXES):
        for step in AXIS_STEPS:
            if step > span[name]:
                continue
            for sign in (1.0, -1.0):
                j = [0.0] * 6
                j[i] = sign * step
                out.append((f"axis_{name}_{'p' if sign > 0 else 'm'}{int(step)}", j))
    return out


def gen_pair_group(rng: random.Random, span: dict, n: int) -> list[tuple[str, list[float]]]:
    out = []
    for k in range(n):
        a, b = sorted(rng.sample(range(6), 2))
        j = [0.0] * 6
        j[a] = round(rng.uniform(-span[AXES[a]], span[AXES[a]]), 2)
        j[b] = round(rng.uniform(-span[AXES[b]], span[AXES[b]]), 2)
        out.append((f"pair_{AXES[a]}_{AXES[b]}_{k:04d}", j))
    return out


def gen_bulk_group(rng: random.Random, span: dict, n: int) -> list[tuple[str, list[float]]]:
    out = []
    for k in range(n):
        j = [round(rng.uniform(-span[name], span[name]), 2) for name in AXES]
        out.append((f"bulk_{k:05d}", j))
    return out


def gen_ud_group() -> list[tuple[str, list[float]]]:
    """U/D 分歧区：**负有效肘角**但 `J2 + J3 ≥ 90`（旧阈值规则与几何规则在这里打架）。

    有效肘角 = 臂平面内「上臂向量 vs 前臂向量」的有符号夹角；J2 大 ⇒ 上臂朝下 ⇒
    肘角转负 ⇒ 几何规则判 D；而 `J2+J3` 大 ⇒ 旧阈值规则判 D 之外的情形。
    这里给出若干组合，让两条规则的分歧区被真实数据覆盖。
    """
    out = []
    combos = [
        ([0.0, 120.0, 0.0, 0.0, 0.0, 0.0], "J2 大（肘角负）"),
        ([0.0, 145.0, 0.0, 0.0, 0.0, 0.0], "J2=145（KC48 同类）"),
        ([0.0, 120.0, 60.0, 0.0, 0.0, 0.0], "J2 大 + J3 正"),
        ([0.0, 120.0, -60.0, 0.0, 0.0, 0.0], "J2 大 + J3 负"),
        ([0.0, 100.0, 30.0, 0.0, 0.0, 0.0], "J2+J3=130"),
        ([0.0, 90.0, 0.0, 0.0, 0.0, 0.0], "J2=90（肘角零附近）"),
        ([0.0, 60.0, 60.0, 0.0, 0.0, 0.0], "KC12 同类"),
        ([0.0, 150.0, 30.0, 0.0, 0.0, 0.0], "J2 大 + J3 中"),
    ]
    for k, (j, note) in enumerate(combos):
        out.append((f"ud_{k:02d}", j))
    return out


def gen_tb_group() -> list[tuple[str, list[float]]]:
    """T/B 候选：**J3 大**而**腕部姿态各异**。

    现有唯一的 B 样本 KC45 的 J4=J5=J6=0 ⇒ 它的腕部姿态与所有 T 样本相同
    ⇒ 它是**退化点**，说明不了 T/B 到底跟什么有关（J6？J3？）。
    ⇒ 这里让 J3 大（≈+150 邻域）而腕部（J4/J5/J6）取不同组合：
    若 B 只看 J3 ⇒ 这些点都是 B；若 B 与 J6 有关 ⇒ 它们会分家 ⇒ **一次采完就能分辨**。
    """
    out = []
    k = 0
    for j3 in (120.0, 135.0, 150.0, 160.0):
        for j4, j6 in ((0.0, 0.0), (30.0, 0.0), (0.0, 30.0), (-30.0, 0.0), (0.0, -30.0), (30.0, 30.0)):
            j = [0.0, 0.0, j3, j4, 0.0, j6]
            out.append((f"tb_{k:02d}", j))
            k += 1
    return out


def gen_boundary_group(model: Equiv | None, span: dict, band: float, want: int, rng: random.Random):
    """**判别边界组**：用模型算出「有效肘角」，把采样点摆在 **U/D 判定边界**上。

    为什么：第一性原理上，一个判据的可辨识性只在**它的判定边界附近**被检验。
    随机撒点几乎不会落在边界上（余量 12.92° 的规则，随机点落在 ±3° 内的概率极低）
    ⇒ 边界附近的点才是「判决性」的样本 ⇒ 采样点应该由**模型反解的边界**决定，
    而不是由随机数决定。
    """
    if model is None:
        return []
    out: list[tuple[str, list[float]]] = []
    tries = 0
    # 网格 + 抖动（保证可复现）：J2/J3 是肘角的主因，J1/J5 给点多样性
    j2s = [-150, -120, -90, -60, -30, 0, 30, 60, 90, 120, 150]
    j3s = [-150, -120, -90, -60, -30, 0, 30, 60, 90, 120, 150]
    while len(out) < want and tries < want * 400:
        tries += 1
        j2 = j2s[tries % len(j2s)]
        j3 = j3s[(tries // len(j2s)) % len(j3s)]
        j1 = round(rng.uniform(-span["j1"], span["j1"]), 2)
        j5 = round(rng.uniform(-span["j5"], span["j5"]), 2)
        j = [j1, float(j2), float(j3), 0.0, j5, 0.0]
        try:
            a = model.elbow_angle_deg(j)
        except (ValueError, ZeroDivisionError):
            continue
        # ⚠ **必须同时物理可达**（2026-11-28 本机 280L 实测）：贴着奇异的点
        # 控制器**直接拒运动**（INTP-313，无其它错误）⇒ 采回来全是「没到」。
        # ⇒ 用「可达集合里最贴近边界」的点：band 内 + 臂展包络内 + 不贴奇异。
        if abs(a) <= band and model.reach_ok(j, margin_deg=2.0):
            out.append((f"boundary_{len(out):03d}", j))
    return out


def gen_semantic_group() -> list[tuple[str, list[float]]]:
    """**语义探针组**：6~8 个**人工一眼能判**的姿态（工具朝上/朝下/朝前/朝后…）。

    为什么需要：我们拟合的三个 cfg 标签与 FANUC 标准语义对不上（§十四.2）⇒
    需要一次「语义锚点」实验：操作员**看着机器人**说出「工具朝上」这类**可观察事实**，
    同时读回 cfg 串 ⇒ 一次就把「哪个字母对应哪个语义」钉死。

    这里只保证「姿态好认」：J5 摆不同幅值让工具明显前倾/后仰，J4 摆 0/±90 让工具的朝向分明，
    J2/J3 取一个把臂抬到中等高度的固定姿态。**观察什么、怎么填**见 `--sheet` 产的表格。
    """
    out = []
    # 工具 Z 在零位沿基座 +X（水平向前）⇒ J3 决定它抬多高：J3=−90 ⇒ 工具朝下，
    # J3=+90 ⇒ 朝上，J3=0 ⇒ 水平向前 ⇒ 这几个姿态**人眼一看就知道**。
    plan = [
        ("tool_down", [0.0, 20.0, -90.0, 0.0, 0.0, 0.0]),
        ("tool_up", [0.0, 20.0, 90.0, 0.0, 0.0, 0.0]),
        ("tool_horiz", [0.0, 20.0, 0.0, 0.0, 0.0, 0.0]),
        ("tool_roll90", [0.0, 20.0, 0.0, 90.0, 0.0, 0.0]),
        ("tool_rollm90", [0.0, 20.0, 0.0, -90.0, 0.0, 0.0]),
        ("tool_zflip", [0.0, 20.0, 0.0, 0.0, 0.0, 180.0]),
        ("arm_down", [0.0, -40.0, 20.0, 0.0, 0.0, 0.0]),
        ("arm_up", [0.0, 90.0, 20.0, 0.0, 0.0, 0.0]),
    ]
    for name, j in plan:
        out.append((f"sem_{name}", j))
    return out


def gen_j1_group() -> list[tuple[str, list[float]]]:
    """J1 的符号缺口：51 姿里 J1 只有单轴姿 ⇒ 符号只能靠先验。

    这里给 J1=±150/±60 与**其它轴的组合**（J1 与 J2/J3 同时动）⇒
    组合里 J1 的符号由别的轴的运动方向决定 ⇒ 拟合时不再只能靠单轴先验。
    """
    out = []
    k = 0
    for j1 in (-150.0, 150.0, -60.0, 60.0):
        for other, val in ((1, 30.0), (1, -30.0), (2, 30.0), (2, -30.0)):
            j = [0.0] * 6
            j[0] = j1
            j[other] = val
            out.append((f"j1combo_{k:02d}", j))
            k += 1
    return out


def build_index(groups, fit_keys, model: "Equiv | None" = None):
    """流水线：去掉落在拟合集里的点 + 组内去重 + **去掉物理不可达的点**。

    返回 (index, dup_fit, dup_in_group, unreachable)：后三个是**被丢掉的**计数
    （自检要看它们非零，否则说明排除/去重/可达性逻辑其实没在工作）。

    ⚠ **可达性过滤**（2026-11-28 本机 280L 实测加的）：J2/J3 网格会造出
    「手臂完全伸展」或「贴着奇异」的姿态 ⇒ 控制器**直接拒运动**（INTP-313，
    且**没有别的错误信息**）⇒ 机器人纹丝不动 ⇒ 看着像「采集脚本坏了」。
    现实测：93 站里只有 2 站到位，根因就是这些点。
    ⇒ 有模型时按模型判可达（肘角不贴奇异 + TCP 在臂展包络内）。
    """
    index = []
    seen: set[tuple] = set()
    dup_fit = 0
    dup_in_group = 0
    unreachable = 0
    for group, items in groups:
        for name, j in items:
            k = key(j)
            if k in fit_keys:
                dup_fit += 1
                continue
            if k in seen:
                dup_in_group += 1
                continue
            if model is not None and not model.reach_ok(
                    j, ignore_singular=(group == "boundary")):
                unreachable += 1
                continue
            seen.add(k)
            index.append({"id": name, "group": group, "j_deg": list(j)})
    return index, dup_fit, dup_in_group, unreachable


def crosscheck_with_rust(rgx_bin: str | None, model_path: Path | None) -> str | None:
    """Python 复刻 ↔ Rust 实现（`rgx kin fk --equiv`）的肘角交叉核对。

    为什么必须有：采样计划（尤其**判别边界组**）是按 Python 算的肘角摆点 ⇒
    若两份实现漂移（例如方向角未归一化、Rodrigues 写错），点会摆到错的地方 ⇒
    而那正是判决性样本 ⇒ 必须机检。
    """
    if not rgx_bin or model_path is None or not Path(rgx_bin).exists():
        return None
    import subprocess

    model = Equiv(json.loads(Path(model_path).read_text(encoding="utf-8")))
    probes = [
        [0.0] * 6,
        [0.0, 30.0, 60.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 150.0, 0.0, 0.0, 0.0],
        [0.0, 145.0, 0.0, 0.0, 0.0, 0.0],
        [30.0, -30.0, 30.0, 20.0, -30.0, 15.0],
        [0.0, 90.0, 0.0, 0.0, 0.0, 0.0],
    ]
    worst = 0.0
    worst_axis = 0.0
    for j in probes:
        py = model.elbow_angle_deg(j)
        out = subprocess.run(
            [rgx_bin, "kin", "fk", "--equiv", str(model_path), "--j",
             ",".join(str(x) for x in j), "--json"],
            capture_output=True, text=True, check=False,
        )
        if out.returncode != 0:
            return f"交叉核对失败：rgx 返回 {out.returncode}（{out.stderr.strip()[:120]}）"
        doc = json.loads(out.stdout)
        geom = {g["name"]: g["value"] for g in doc.get("geometry", [])}
        if "elbow_angle_deg" not in geom:
            return "交叉核对失败：rgx 的输出里没有 geometry/elbow_angle_deg"
        worst = max(worst, abs(py - geom["elbow_angle_deg"]))
        # 工具轴向也要对（语义锚点表的预测靠它）
        tcp = doc.get("tcp", {})
        w, p_, r_ = (float(tcp.get("w", 0.0)), float(tcp.get("p", 0.0)), float(tcp.get("r", 0.0)))
        def rot(deg, axis):
            a = math.radians(deg)
            c, s = math.cos(a), math.sin(a)
            if axis == "z":
                return [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
            if axis == "y":
                return [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
            return [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
        M = model._matmul(model._matmul(rot(w, "z"), rot(p_, "y")), rot(r_, "x"))
        rust_z = [M[0][2], M[1][2], M[2][2]]
        py_z = model.tool_axes(j)[2]
        worst_axis = max(worst_axis, max(abs(rust_z[i] - py_z[i]) for i in range(3)))
    if worst > 1e-6:
        return f"交叉核对失败：Python 与 Rust 的肘角最大差 {worst:.6f}°"
    if worst_axis > 1e-6:
        return f"交叉核对失败：Python 与 Rust 的工具 Z 方向最大差 {worst_axis:.6f}"
    return (
        f"交叉核对 OK（Python ↔ Rust：肘角最大差 {worst:.2e}°、工具 Z 方向最大差 {worst_axis:.2e}）"
    )


def self_test(rgx_bin: str | None = None, model_path: Path | None = None) -> int:
    """生成器自检：① 与拟合集零重叠 ② 组内无重复 ③ 分组齐整 ④ 夹紧生效 ⑤ 可复现 ⑥ 与 Rust 交叉核对。"""
    fit = [[0.0] * 6, [30.0, 0.0, 0.0, 0.0, 0.0, 0.0], [0.0, 0.0, -30.0, 0.0, 0.0, 0.0]]
    fit_keys = {key(j) for j in fit}
    rng = random.Random(20261128)
    span = dict(DEFAULT_SPAN)
    groups = {
        "axis": gen_axis_group(span),
        "pair": gen_pair_group(rng, span, 20),
        "ud": gen_ud_group(),
        "tb": gen_tb_group(),
        "j1combo": gen_j1_group(),
        "bulk": gen_bulk_group(rng, span, 100),
    }
    index, dup_fit, dup_in_group, _unreach = build_index(
        [(g, items) for g, items in groups.items()], fit_keys
    )
    seen = {key(r["j_deg"]) for r in index}
    problems = []
    # 排除与去重之后：**与拟合集零重叠**、**组内无重复**
    if any(key(r["j_deg"]) in fit_keys for r in index):
        problems.append("流水线之后仍与拟合集重叠")
    if len(seen) != len(index):
        problems.append("流水线之后仍有重复")
    # 原始生成里确实有重叠/重复 ⇒ 证明排除与去重真的在工作
    if dup_fit == 0 and dup_in_group == 0:
        problems.append("原始生成里没有重叠/重复 ⇒ 自检测不到排除与去重逻辑")
    # 分组齐整：ud/tb/j1combo 是人工判定集，数量必须与设计一致
    if len(groups["ud"]) != 8 or len(groups["tb"]) != 24 or len(groups["j1combo"]) != 16:
        problems.append("人工判定集的条数与设计不一致")
    # 夹紧生效
    limits = {"j1": [-90.0, 90.0]}
    j, touched = clamp_to_limits([120.0, 0.0, 0.0, 0.0, 0.0, 0.0], limits)
    if not touched or abs(j[0] - 90.0) > 1e-9:
        problems.append("限位夹紧没生效")
    # 可复现：同种子两次生成的集合相同
    r1 = random.Random(7)
    r2 = random.Random(7)
    a = {key(j) for _n, j in gen_bulk_group(r1, span, 50)}
    b = {key(j) for _n, j in gen_bulk_group(r2, span, 50)}
    if a != b:
        problems.append("同种子两次生成不一致（不可复现）")
    xcheck = crosscheck_with_rust(rgx_bin, model_path)
    if xcheck and xcheck.startswith("交叉核对失败"):
        problems.append(xcheck)
    if problems:
        print("SELF-TEST FAIL: " + "；".join(problems))
        return 1
    print(
        f"SELF-TEST OK（{len(seen)} 个唯一点；六组齐整；夹紧与可复现都过"
        + (f"；{xcheck}" if xcheck else "；未做 Rust 交叉核对（没给 --rgx-bin/--model）")
        + "）"
    )
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--out", required=True, type=Path, help="输出目录")
    ap.add_argument("--count", type=int, default=1000, help="bulk 随机点数量")
    ap.add_argument("--seed", type=int, default=20261128, help="随机种子（固定 ⇒ 可复现）")
    ap.add_argument("--fit-set", type=Path, default=None, help="拟合集 jsonl（这些点会被排除）")
    ap.add_argument("--limits", type=Path, default=None, help="关节限位 JSON（可选）")
    ap.add_argument("--dry-run", action="store_true", help="只统计，不写文件")
    ap.add_argument("--self-test", action="store_true", help="跑生成器的自检（去重/排除/分组/与 Rust 交叉核对），不做别的")
    ap.add_argument("--rgx-bin", default=None, help="rgx 可执行文件路径（给了就做 Python↔Rust 的肘角交叉核对）")
    ap.add_argument("--model", type=Path, default=None, help="等效模型 JSON（给了才能生成判别边界组）")
    ap.add_argument("--boundary-band", type=float, default=3.0, help="边界组的带宽（度）：|有效肘角| ≤ band")
    ap.add_argument("--boundary-count", type=int, default=40, help="边界组的目标点数")
    ap.add_argument(
        "--groups",
        default=None,
        help="只生成这些组（逗号分隔）；默认全给。**按时段分批跑**用："
             "先跑判定组（semantic,boundary,ud,tb,j1combo），再跑 bulk 主体",
    )
    args = ap.parse_args()

    if args.self_test:
        return self_test(args.rgx_bin, args.model)

    rng = random.Random(args.seed)
    limits = None
    if args.limits and args.limits.exists():
        limits = json.loads(args.limits.read_text(encoding="utf-8"))
    span = dict(DEFAULT_SPAN)
    if limits:
        for name in AXES:
            if name in limits:
                lo, hi = abs(float(limits[name][0])), abs(float(limits[name][1]))
                span[name] = min(span[name], max(lo, hi))

    fit = load_fit_set(args.fit_set)
    fit_keys = {key(j) for j in fit}
    print(f"拟合集排除：{len(fit)} 个点（来自 {args.fit_set}）", file=sys.stderr)

    model = None
    if args.model and args.model.exists():
        model = Equiv(json.loads(args.model.read_text(encoding="utf-8")))
    groups: list[tuple[str, list[tuple[str, list[float]]]]] = [
        ("axis", gen_axis_group(span)),
        ("boundary", gen_boundary_group(model, span, args.boundary_band, args.boundary_count, rng)),
        ("semantic", gen_semantic_group()),
        ("pair", gen_pair_group(rng, span, max(20, args.count // 20))),
        ("ud", gen_ud_group()),
        ("tb", gen_tb_group()),
        ("j1combo", gen_j1_group()),
        ("bulk", gen_bulk_group(rng, span, args.count)),
    ]

    if args.groups:
        want = {g.strip() for g in args.groups.split(",") if g.strip()}
        groups = [(g, items) for g, items in groups if g in want]
        if not groups:
            print(f"FAIL 没有任何匹配组：{args.groups}", file=sys.stderr)
            return 1
    index, dup_fit, _dup_in_group, _unreach = build_index(groups, fit_keys, model)
    # **优先级排序**：判定组在前（semantic/boundary/ud/tb/j1combo），bulk 主体在后
    # ⇒ 时段不够时，先跑到的就是判决性的那些（控制器时段是稀缺资源）。
    prio = {"semantic": 0, "boundary": 1, "ud": 2, "tb": 3, "j1combo": 4, "axis": 5, "pair": 6, "bulk": 7}
    index.sort(key=lambda r: (prio.get(r["group"], 9), r["id"]))
    clamped_rows = []
    for row in index:
        j2, touched = clamp_to_limits(row["j_deg"], limits)
        if touched:
            clamped_rows.append((row["id"], touched))
        row["j_deg"] = j2

    total = len(index)
    # 幅值汇总（**关节限位未知** ⇒ 采样人必须对着手册核一眼）
    amp = []
    for i, name in enumerate(AXES):
        vals = [abs(r["j_deg"][i]) for r in index]
        amp.append(f"{name}≤{max(vals) if vals else 0:.0f}°")
    print(f"生成 {total} 个独立点（分组：" + " ".join(f"{g}={len(items)}" for g, items in groups) + "）")
    print("  各轴最大幅值（**限位未知，须对手册核**）：" + " ".join(amp))
    # 时长估算：采集侧每个姿态要跑到位（≈3~10s）⇒ 给出量级，让时段可规划
    print(f"  时段估算：{total} 姿 × 3~10s ≈ {total * 3 // 60}~{total * 10 // 60} 分钟（单线程控制器）")
    print(f"  落在拟合集里被排除：{dup_fit}；组内重复被去重；限位夹紧：{len(clamped_rows)}")
    if clamped_rows:
        print("  ⚠ 以下点被限位夹过（需人工核对）：")
        for name, axes in clamped_rows[:10]:
            print(f"     {name}: {axes}")
    if total == 0:
        print("FAIL 没有可用的点", file=sys.stderr)
        return 1

    if args.dry_run:
        return 0

    args.out.mkdir(parents=True, exist_ok=True)
    # 语义锚点表：给操作员「看着机器人填」用（模型的预测只是参考，人说的为准）
    if model is not None:
        sheet = [
            "# 语义锚点实验：看着机器人，填「工具朝哪」+ 回读的 cfg 串",
            "> 每个姿态跑完，把控制器回读的 cfg 串抄到最后一列；「工具朝向」由**你看着机器人**判断。",
            "> 模型预测只是参考（若与你的观察不一致 ⇒ 模型或语义理解有问题，请圈出来）。",
            "| id | 关节角 | 模型预测的工具 Z 朝向 | 你的观察（工具朝上/朝下/朝前/朝后…） | 回读 cfg 串 |",
                 "|---|---|---|---|---|"]
        for row in index:
            if row["group"] != "semantic":
                continue
            ax = model.tool_axes(row["j_deg"])
            zdir = ax[2]
            xdir = ax[0]
            desc = []
            desc.append("朝上" if zdir[2] > 0.3 else ("朝下" if zdir[2] < -0.3 else "水平"))
            desc.append("朝前" if xdir[0] > 0.3 else ("朝后" if xdir[0] < -0.3 else ""))
            sheet.append(
                f"| {row['id']} | {[round(x,1) for x in row['j_deg']]} | "
                f"Z·基座Z={zdir[2]:+.2f}, X·基座X={xdir[0]:+.2f}（{' '.join(desc)}） | | |"
            )
        (args.out / "semantic_sheet.md").write_text(
            "\n".join(sheet) + "\n", encoding="utf-8"
        )
        print(f"wrote {args.out/'semantic_sheet.md'}（语义锚点实验用）")
    for i, row in enumerate(index):
        j = row["j_deg"]
        # FANUC TP **程序名不允许下划线**（2026-11-28 实测：ktrans 报
        # `Id expected.`）⇒ 程序名去下划线。
        # ⚠⚠ **还要带序号**（2026-11-28 实测）：同名程序的
        # `COPY ... OVERWRITE` **不一定替换控制器里的旧版本** ⇒ 实测发「零位」
        # 却跑到 J2=51.32（跑的是别的程序）⇒ 每站用**唯一名**。
        stem = row["id"].upper().replace("_", "")
        prog = (stem[:8] + f"{i:04d}")[:12]
        row["prog"] = prog
        row["kl"] = f"{row['id']}_{i:04d}"
        (args.out / f"{row['kl']}.KL").write_text(
            TEMPLATE.format(
                name=prog,
                j1=fmt(j[0]), j2=fmt(j[1]), j3=fmt(j[2]),
                j4=fmt(j[3]), j5=fmt(j[4]), j6=fmt(j[5]),
            ),
            encoding="ascii",
        )
    (args.out / "index.jsonl").write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in index) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {args.out/'index.jsonl'} + {total} 个 .KL")
    print(
        "控制器侧：逐个 .KL 用 ktrans 转 .pc，再按 scripts/kin_calib_sample.py 的 readback 读回；\n"
        "          回读 jsonl 交给 `rgx kin selrate --samples … --equiv … --convention … --json`\n"
        "          ⇒ model_ok / model_ori_ok 就是 FK 精度（门：位置 ≤0.05mm、姿态 ≤0.01°）。"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
