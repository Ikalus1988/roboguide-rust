# 运动学模型口径（rgx-kin）

> 判据真源 [acceptance-gates.md](acceptance-gates.md)（G3.1–G3.3）；挂载点 issue #2。
> 本文只写**口径与复跑命令**，不写进度。

## 1. 真源：ROBOGUIDE 机器人库（厂商数据，不入库）

```
%ProgramData%\FANUC\ROBOGUIDE\Robot Library\   # Windows 默认
  <MODEL>-3d.def    # 连杆链定义（XML，本模块读的就是它）
  <MODEL>-3d.csb    # 对应 3D 实体（自定义二进制，暂不读）
```

- 覆盖：本机实测 **156 个** `*-3d.def`，其中 117 个是 6 轴本体。
- 覆盖口径：环境变量 `RGX_ROBOT_LIB` 优先，否则 `%ProgramData%\FANUC\ROBOGUIDE\Robot Library`。
- **数据政策**：`.def` / `.csb` 是厂商数据，`.gitignore` 已兜底（`*-3d.def`、`*.csb`），
  仓库只放解析器与合成夹具。

金标准里 `robot_model` 是**采集 CLI 标签**（非真机名），文件名对照按
[g23-sampling.md](g23-sampling.md) 一类协议文档；当前金标准用 `M-10iA/12`
↔ `M10iA_12-3d.def`。

## 2. 字段语义（实测）

| XML 字段 | 含义 | 备注 |
|---|---|---|
| `RobotCadFile/@Name` | 机型显示名（如 `M-10iA 12`） | 多 `RobotCadFile` 的 def 只取**第一个**（RH/LH 变体另议） |
| `UnitLink/@JointAxisIndex` | 驱动本节的轴号（0 基），`-1` = 固定节 | `FacePlate` 恒为 `-1` |
| `UnitLink/@NegDirection` | 该轴正转是否对应关节角减小 | `True` ⇒ 关节角取负 |
| `UnitLink/@PxyzRxyzIndex` | 关节旋转轴口径 | 本体机型实测恒为 `5`；`1` 见于 `M20iA_*MT`、`M-710iC_50T` 的 Axis1，**未校准** |
| `PxyzRxyzToZeroMul` | 该节**基座系零位放置**（mm/deg） | 不是相对父节偏移，见下节 |
| `PxyzRxyzByPreMul` / `ByPostMul` | 同上的前置/后置附加变换 | 固定节（FacePlate）用 `ByPostMul` |
| `ParallelLink` | 平行连杆耦合（`JointAxisIndex` + `OffsetAngle`） | M-10iA 系列 J3↔J2 耦合，**未建模** |
| `UnitLink/@ParentName` | 该节挂在父节上（推杆/连杆，**闭链**） | M-900iB 的 `PLink1`(parent=Axis1) / `PLink1x2`(parent=PLink1)：**不进串联链**，见 `RobotModel::rods` |

> **修正（11-26）**：早期版本把 `ParentName` 节也追加进串联链，导致 M-900iB/330L 的零位
> TCP 变成推杆端点 `(70, 0, 850)`；修好后是法兰 `(2435, 0, 2100)`。

## 3. 零位放置是「绝对」不是「相对」（实测归因）

按相对偏移连乘会在 M-10iA/12 上给出物理不可能的零位 TCP（`y = -3880 mm`，臂展只有
1.42 m）。按**绝对零位放置 + 相对化**读法：

```
Z_i = 第 i 节零位放置
T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R(axis_i, ±θ_i)     T_{-1} = I
```

- 恒等式：`θ = 0 ⇒ T_i = Z_i`（零位自洽），全库 117 台 6 轴模型均满足；
- M-10iA/12 零位 TCP = `(890.000, 0.000, 1250.000)`，`WPR = (180, -90, 0)`，
  到基座原点 **1534.5 mm** —— 与 1.42 m 级臂展 + 法兰偏置同量级（合理性弱校验）。

## 3.5 「def 是 CAD 模型，不是运动学真源」（M-900iB/330L 实测反证）

M-900iB/330L 的标定读数（S4，42 姿）把这条钉死了：

| 事实 | 数据 | 与 def 的冲突 |
|---|---|---|
| J4/J6 轴穿过 TCP | `KC15/KC17`（J4=∓30/60）、`KC23/KC25`（J6）TCP 逐位不变 `(465, 0, 365)` | def 里 Axis4 在 `x=470`、Axis5/Axis6 在 `x=2175`：**相距 1705mm**，刚体不可能既如此又都穿过同一点 |
| J5 轴离 TCP 只有 80mm | `KC19/KC21` 拟合圆 r=79.96mm，圆心 (385.04, 364.96) | def 把它排在 Axis4 后面 1705mm 处 |
| J2 是「姿态不变、位置走圆」 | 4 个 J2 单轴姿态：姿态变化恒 **0°**，TCP 圆 r=330.02mm、圆心 (465, 35) | 任何刚性串联链的 J2 都会同时改姿态；这是平行连杆/四杆的运动 |
| ~~J3/J5 的位置与姿态不自洽~~ | **11-28 晚撤销**：这条是用 `kin_probe.py` 的**预测模型**比出来的，而拟合圆的旋转方向带符号歧义 ⇒ 残差恰好 = 2×关节角。**直接实测**（零位 → 各样本互比）给出的比值：J1/J3/J4/J5/J6 全部 = **1.000**（姿态变化恰好 = 关节角），J2 = **0.000** | ⇒ **数据自洽**；J3/J5 无需单独核。原「整族拟合 45.6/88.0mm」同样出自这条预测路径，需按直接实测重做 |

复核口径升级（11-26 晚）：上面第 4 条原先按「两姿差 2×关节角」写，**两姿不足以判别**
（任意两姿总能被某个 (R, c) 解释）。改成整族拟合后结论更精确：J1/J4/J6 自洽到 0.00mm，
**J3（45.6/88.0mm）与 J5（8.8/16.9mm）在同一 c 下拟合不出** —— 这两根轴的读数/机构要单独核。
判别工具：`scripts/kin_readback_probe.py`（真机跑）与 `scripts/kin_probe.py`（离线读标定 jsonl）。

结论：**M-900iB 的「组合规则」不是符号/顺序问题，def 本身给不出运动学**。要么把 4-bar 机构
按杆件几何建出来（需要 rod 铰点，def 只给 CAD 摆放），要么用标定数据反解一台等效模型
（`scripts/kin_probe.py` 已把单轴事实量出来：J1 r=465.0、J2 r=330.0 中心 (465,35)、
J3 r=416.4 中心 (50.05,329.98)、J5 r=80.0，J4/J6 过 TCP）。

**定量版（11-28）**：把 51 姿的教点关节角喂进我们从 def 解析出来的 FK，与教点笛卡尔位姿
逐条比：**0/51 行过门（≤0.05mm），位置误差中位 2625mm**（最小 1373mm、最大 3152mm）。
零位姿（KC01）上我们的 FK 给 TCP `(2435, 0, 2100)`，实测是 `(465, 0, 365)`；J1 转 30° 时
实测半径仍是 465mm（我们的 2435mm），而实测 J2 ±60° 的半径关于 465mm 对称、我们自己的
FK 却不对称 ⇒ 这不是「整体差一个平移」，是 def 的连杆几何与真机不是一台机器人。

**两次纠偏（11-28 晚，同一批数据）**：上面的「米级错」是**两个坑叠加**出来的假象——

1. **我们自己的 bug**：`Pose::from_mat4` 的**万向锁分支（P = −90°）符号写反**，
   把所有 `P = ±90°` 姿态的 `W` 翻 180°。M-900iB 零位就是 `P = −90°` ⇒
   **J1 整族的姿态都被我们报反**（我们报 `W=150`，真机是 `W=−150`）。已修（`crates/rgx-kin/src/pose.rs`），
   补了两个 P=−90° 的回归测试。修完 J1 族的姿态**与真机逐位一致**。
2. **实测读数是工具点不是法兰**：把 51 姿的
   `T_i = FK_i⁻¹ · 实测_i` 算出来，J1 族里它**完全恒定**（族内散布 0.000024mm）：
   法兰系里的固定变换 `xyz = (−1735, 0, −1970) mm`、旋转 0 ⇒ 实测读数 = 法兰 + 一个大工具偏置。
   管线现已支持 `--tool`（见 [config.md](config.md) §4）。

⇒ 修完这两条：**J1 族 + 零位共 8/51 行模型自检逐位对上（残差 ≤0.000024mm）**，
支命中 34→46、关节一致 0→5。**剩下的硬骨头只有两个**（都是 def 与真机的几何差异）：

| 病灶 | 证据 | 影响 |
|---|---|---|
| **J2/J3 平行连杆（四杆）** | 实测 J2 单独动：TCP 走圆、**姿态完全不变**（KC06/07/08/48 的 `wpr` 恒为 `(−180,−90,0)`）——刚体串联链做不到 | J2/J3 族位置与姿态都错 |
| **腕部几何** | 实测 J4/J6 转动时 **TCP 逐位不变**（KC15/17/23/25/49-51 全是 `(465,0,365)`）⇒ TCP 在腕轴上；def 的腕轴在 `x=470/2175`、法兰 `x=2435` ⇒ 腕长对不上 | J4/J6 族姿态对、位置错 |

⇒ **不要再说「def 整体给不出运动学」**：J1 与腕部姿态是可信的；真正没建的是
**J2/J3 的四杆耦合**与**腕长/腕心位置**。下一步：按 def 的 `ParallelLink` 元素
（`PLink1`/`PLink1x2`，平行杆长度 400mm）把四杆建出来，再用实测标定四杆的铰点。

### 单轴事实表（11-28 晚，直接实测；`scripts/kin_probe.py` + 零位互比复核）

| 轴 | 样本 | TCP 轨迹圆半径 mm | 姿态变化 / 关节角 | 类型 | 建模含义 |
|---|---|---|---|---|---|
| **J1** | 6 | 465.000（圆心 = 基座 Z 轴） | **1.000**（spread 0） | 纯回转 | 串联链可复现 ✓（已对上，残差 0.000024mm） |
| **J2** | 7 | 330.000（xz 圆心 (465, 35)） | **0.000** | **平移型** | **四杆/平行连杆**：刚体串联链必然复现不了 |
| **J3** | 5 | 416.473（xz 圆心 (50, 330)） | **1.000** | 纯回转 | 串联链可复现 ✓ |
| **J4** | 3 | **0**（过 TCP） | 1.000 | 过 TCP 的腕轴 | 腕心 = TCP |
| **J5** | 5 | 80.000（xz 圆心 (385, 365)） | **1.000** | 纯回转 | J5 轴离 TCP 80mm |
| **J6** | 3 | **0**（过 TCP） | 1.000 | 过 TCP 的腕轴 | 腕心 = TCP |

⇒ **等效模型的规格已经收敛**：串联链负责 J1/J3/J5（纯回转）+ J4/J6（过 TCP 的腕轴），
**唯一需要单独建的是 J2 的四杆**（def 里 `ParallelLink`/`PLink1`/`PLink1x2` 给了拓扑与
400mm 平行杆，缺的是铰点标定）+ **腕心位置/腕长**。


复现命令：

```bash
rgx kin selrate --samples kin_calib_51poses.jsonl --model M-900iB_330L-3d.def \
    --convention config_convention.json --tool tool.json --json   # 看 model_ok / model_gate_pass
```

⇒ 任何**关节级**判据（选解一致率、支内择一好坏）在四杆与腕部建好之前仍有残差；
但现在已经**有了可解释的分层**：哪些族对、哪些族错，一目了然。

数据自洽前，`g31_diff.py` 的 FAIL 不代表 FK 错，也不代表机器人错——先钉读数口径。

## 4. 未校准清单（S4 目标，需控制器时段）

1. **关节轴向**：`PxyzRxyzIndex = 5` 按「绕该节 Z 轴」实现；`1` 等取值一律
   `FkError::UnsupportedRotationIndex`，不猜。
2. **平行连杆**：`ParallelLink` 只在 `Chain::unmodeled` 里点名，未进合成。
3. **姿态分支**：`Pose::from_mat4` 现按 `|P| ≤ 90` 分支出 `WPR`，`|P| > 90` 的另一支
   是否与 RG 显示口径一致未验。

校准方法（S4）：在 ROBOGUIDE 里给若干「零位 + 单轴 ±30°/±60°」样本，读 `$SCR_GRP`
关节角与 TCP `XYZWPR`，对 `rgx kin fk` 输出做 G3.1 判据（位置 ≤0.05 mm、姿态 ≤0.01°）。

## 5. 复跑命令

```bash
# 列机器人库里的机型（过滤串大小写不敏感），带关节数/平行连杆标记
rgx kin models            # 全部 156 台
rgx kin models m10ia_12   # 只看法子串匹配的

# 一句话算 TCP（不给 --j 默认全零位；--json 便于脚本对拍）
rgx kin fk M10iA_12
rgx kin fk M10iA_12 --j 30,0,0,0,0,0 --json
rgx kin fk "/mnt/c/.../M10iA_12-3d.def" --j 0,0,0,0,0,0

# 金标准关节角序列 → TCP 序列（S4 对拍的前半段）
rgx kin trace <golden.json>                       # robot_model 标签自动解析
rgx kin trace <golden.json> --model M10iA_12 --out tcp.jsonl

# 单测（不需要真源，合成夹具）
cargo test -p rgx-kin

# 真机库冒烟（需真源；默认 #[ignore]，不静默跳过）
RGX_ROBOT_LIB="/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library" \
  cargo test -p rgx-kin --test robot_library -- --include-ignored --nocapture
```

标定数据探针（数据不入库，只读路径）：

```bash
python scripts/kin_probe.py --data <kin_calib.jsonl>            # 全量
python scripts/kin_probe.py --data <kin_calib.jsonl> --ids KC01,KC15,KC19,KC06,KC36
```

输出：单轴事实表（回转中心/半径/每度姿态比/类型）、过 TCP 的轴对、单轴自洽性、姿态依赖一致性。

真机回读口径探针（只在 ROBOGUIDE/控制器机上跑；`--plan` 任何机器可跑）：

```bash
python scripts/kin_readback_probe.py --plan        # 打印计划，不碰控制器
python scripts/kin_readback_probe.py               # 5 姿：一姿全口径回读 Formats(0..10)
python scripts/kin_readback_probe.py --read-only   # 不动机器人，连读 3 次看是否陈旧
```

输出 `kin_readback_probe_<ts>.jsonl`（写数据目录，不入库）+ 逐关节族的「位置/姿态自洽性」判别。

冒烟判据：金标准机型 `M10iA_12` 必须解析 + FK 通过；全库解析率 ≥ 80% 且 6 轴本体
占多数；零位自洽恒等式逐台核对；失败清单逐条打印（不静默）。

**标签解析口径**（`kin trace` 不给 `--model` 时）：金标准 `robot_model` 是采集 CLI 标签，
归一成「小写 + 只留 ASCII 字母数字」后与库文件名（去掉 `-3d`）比对，例如
`M-10iA/12` → `m10ia12` ↔ `M10iA_12`。命中多台/零台都报错并列出候选，不猜。

**未校准的机器化标记**：`kin fk --json` 与 `kin trace` 都带 `"calibrated": false`
+ `calibration_note`，S4 的差分脚本据此拒绝把输出当 G3.1 证据。
