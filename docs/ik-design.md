# IK 逆解设计（v1：数值解）

> 判据真源仍是 [acceptance-gates.md](acceptance-gates.md)（G3.1 FK/IK 精度、G2.2 可达性）；
> 本文只写**我们怎么解、判什么、还缺什么**。代码：`crates/rgx-kin/src/ik.rs`。

## 1. 为什么先做数值解

解析解要先钉死「哪型机器人是球腕、DH 怎么排」。而当前 FK 的模型来源 `*-3d.def`
在 M-900iB 上已被实测证伪（[kin-model.md](kin-model.md) §3.5：J4/J6 都过 TCP，
def 里却相距 1705mm）。数值解只依赖 `fk::forward`，换机型/换参数不用改求解器，
因此先把**接口与判据**钉死，等 FK 校准后再按机型补解析解（共用 `IkSolution`）。

## 2. 判据（写在代码里）

| 项 | 值 | 说明 |
|---|---|---|
| 位置容差 | `pos_tol_mm = 1e-4` | 收敛判据 |
| 姿态容差 | `ori_tol_deg = 1e-4` | 收敛判据（测地角） |
| 阻尼 | `damping = 1e-3` | `(JᵀJ + λ²I)Δq = -Jᵀr`，λ 保证奇异附近不炸 |
| 姿态权重 | `ori_weight_mm = 500` | 让 1 rad 姿态误差与 500mm 位置误差同量纲（同一个 λ 才能同时管两路） |
| 去重 | `dedupe_deg = 0.5` | 关节空间太近的解算同一个 |
| 种子 | 确定性网格（零位 + 单轴 ±`seed_step_deg` + 成对偏移），**默认 `max_seeds = 28`（= 完整网格）** | **不用随机**，结果可复现；默认 8 太少——真机（M-900iB）51 姿里 14 行「无种子收敛」就是被截断出来的 |
| 额外种子 | `IkOptions.extra_seeds`（优先于网格） | 按构型选解时把「落在请求那一支」的姿态当种子（`--branch-seed` 开关） |
| 关节限位 | 可选 `[[lo,hi];6]` | 每步夹紧 |

**返回全部收敛解**（按位置残差升序），多解不是错误。

## 3. 失败模式（都不许吞）

| 错误 | 含义 |
|---|---|
| `Unreachable { seeds_tried, best_pos_mm, best_ori_deg }` | 所有种子都收敛不了；带「最好到什么程度」，便于分清「真不可达」与「模型错」 |
| `NotConverged { iterations, pos_err_mm, ori_err_deg }` | 迭代没把残差压下去（病态/奇异附近） |
| `Kinematics(msg)` | `fk::forward` 本身失败（例如机型轴口径未校准） |

## 4. 构型（N/F · U/D · T/B）——**机制已就位，真实约定仍缺一块**

FANUC 的 Config 串靠与 ROBOGUIDE 对拍定符号（S4 采样已带 Config 列）。现状：

- **推导走显式约定**（`rgx-kin::config::ConfigConvention`）：每个字母一条规则
  `gain·j[axis] (+ gain2·j[axis2]) > threshold ⇒ 正支`——**轴可以有两个**（平行连杆机器人的
  U/D 是「有效肘角」的复合量），也可以是 `null`（**未辨识 ⇒ 不参与支比较**）。
- **真机实测结论（M-900iB 330L，51 姿）**：`F/N ← J5 > 0 ⇒ F`（51/51）；`U/D ← J2 + J3 ≥ 90 ⇒ D`
  （51/51，余量 30°）；**T/B 未辨识**（只有 1 个 B 样本）⇒ 约定里写 `null`。
  口径与拟合器见 [config.md](config.md)。
- **未辨识的字母不许用占位规则代替**：真机基线分里约 24/51 行就死于「占位把解误标成 B，
  而请求支是 T」⇒ 支永远不命中。
- **同支多解的择一**（不看教点）：残差差过 1e-4 mm/deg ⇒ 残差小的赢；容差内 ⇒ 离零位更近的赢；
  再一样 ⇒ 逐轴比。
- **一致率的量法**：`rgx kin selrate` 报两个数——「支命中」与「解一致」（G3.1 按后者）。

## 5. 已知限制

1. **性能**：每步 7 次 FK、最多 200 步、最多 `max_seeds` 颗种子 ⇒ 单次求解可能上百次 FK。
   实时轨迹规划里要换解析解或加缓存（`rgx plan` 暂时不用 IK）。
2. **模型即真理**：IK 只保证「喂回 FK 落在目标上」。模型错（M-900iB 现在就是）
   时 IK 会收敛到**错模型的位姿**，所以输出一律带 `calibrated: false`。
3. **种子预算是真实约束**：真机 51 姿在 `max_seeds = 8` 时有 14 行「无种子收敛」；
   默认已提到 28（完整网格），仍不够时用 `--max-seeds n` / `--branch-seed` 做 A/B。
4. **一致率还没算过**：真机分母待采集侧重跑（`rgx kin selrate` 或
   `scripts/selection_report.py` 一条命令）；门槛 95%（docs/config.md §4）。
3. **不处理奇异分支切换**：奇异点附近给出的是「离种子最近」的解，不保证连续。
4. **不支持外部轴**（E1/E2），`.ls` 里的外部轴位置目前忽略。

## 6. 落地位置

- 库：`rgx_kin::ik::{solve, solve_from, IkOptions, IkSolution, IkError}`
- CLI：`rgx kin ik <model> --pose x,y,z,w,p,r [--seed ..] [--max-seeds n] [--json]`
- MCP：工具 `ik`（同参数，`solutions` 数组 + `calibrated: false`）
- 测试：合成 6 轴臂上的 FK→IK 往返（1e-2mm 内）、不可达、关节限位、种子确定性、6×6 求解器

## 7. 下一步

1. ~~IK 接进 `.ls` 指令层~~ ✅（2026-11-26）：跨形态（J 到 XYZWPR / L 到关节表示）自动用
   FK/IK 转换，**解的选择口径**＝「先以上一段末端为种子迭代，失败再走多种子网格并取关节空间
   最近者」（关节连续优先）；没给 `--model` 时仍然报错并指明怎么给；每次转换写进 notes。
   判据：转换后 FK 回到目标 ≤1e-3mm（`rgx-cli` 的两个用例钉死）；
2. 构型映射：用 S4 的 Config 串做监督，把「N/F·U/D·T/B」映射成解的分支判据（G3.1 姿态侧）；
3. G2.2 可达性对拍：`rgx kin reach` 采样 + 与 RG reach 检查比一致率（≥98% 是门）。
