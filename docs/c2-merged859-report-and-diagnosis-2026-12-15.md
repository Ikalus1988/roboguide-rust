# 859 点合并冻结集 + 完整 C2 report + 计划 A 两条不一致诊断（2026-12-15）

> 本轮全离线：未跑控制器探针、零运动、未改其他数据/`$SOFT_LIM`/标定/单轴阈值；旧 559 冻结文件未原地改。

## 1. 新 859 点冻结 dataset（旧 559 原样 + 新 random 300）

- 新目录：`D:\roboguide-rust-data\c2-reach\analysis_20261215\merged_859_20261215\`
- 文件：`c2_cr14_merged859_20261215.json`；`dataset_id = c2_cr14_20261215_s20261215_u20261216`；
  `points_sha256 = cb407a13ca651698e20c13f9beceb83365d2f826b326a78584985889051bbb38`；
  counts：random 800 / grid 27 / boundary 20 / extreme 12 / total **859**。
- 旧 559 点逐点原样（含 family/sentinel/config）；新 random 300 来自 seed 20261216（映射 R501..R800）；
  旧 `datasets/c2_cr14_s20261215.json` 未改（其 `points_sha256` 仍 5ad679...）。
- 合并 RG 真值：旧 `c2_r2_any/c2_rg.json` + `c2_extra_any/c2_rg.json` ⇒ `c2_rg_859.json`：
  total 859，**ok=145**（旧103+新42），non_zero=714，missing=0；15018:5091 / 15017:621。
- rgx 侧：旧 559 用实际 limits 重跑结果（104 可达）+ 新 300 用实际 limits 重跑（`rgx_extra300_actual.json`，42 可达，acceptance_applied=true）
  ⇒ `rgx_859_report_input.json`：reachable 146，outside_limits 96，unreachable 617。
- 验证记录：`merged_859_verify.json`（旧559逐点一致、hash复算一致、limits sha=3ea2a806...）。

## 2. 完整 C2 report（859 点；实际 limits_cr14 acceptance applied）

- 报告：`merged_859_20261215\report_859_final.json`（归因 `attributions_859.json`；无归因中间版 `report_859_no_attrib.json`）。
- **三式一致率**：random **794/800 = 99.25%**（≥98 ✓）；全批 **99.19%**（852/859）；保守 99.19%；excluded=0。
- 混淆：TP **142** / FP **4** / FN **3** / TN **710**。
- **覆盖自检：`coverage_ok=true`**；J1 覆盖 **33/36**（仅缺 10,17,18，≥29 ✓），J2/J5/姿态覆盖全过。
- 不一致归因：7 条全部 `model_side`（4 FP + 3 FN）；`boundary_tolerance/sample_side/rg_side_anomaly=0`。
- **gate_g22_pass=false**；fail reason 仅 **1 条：极端桶假可达 1 个（E553）**。

## 3. 计划 A 两条不一致离线诊断

### 3.1 FN `R662`（RG NDB/FDB status=0，rgx outside_limits）
- 8 个 IK 解全部违反显示单轴限位；最近支 `[-2.73,-32.82,-165.45,-64.82,-89.92,91.28]` 只超 **J3=-165.45°**
  （低于下界 −139.79° 达 25.66°）；FK 残差 ~2.2e-8mm，无标定信号。
- 与 **R356/R428 同型**：RG 以 NDB/FDB 判可达，唯一近支落在 J3 显示下界外；
  离线归 `model_side` 观察（不作有效解，不补标定/不调阈值）；无需新控制器探针。

### 3.2 FP `R721`（RG 全8构型 15017，rgx reachable）
- rgx accepted 解 `[-150.24,86.84,137.14,89.74,-25.94,-53.24]` 全在单轴限位内；config 夹具 `N D T,0,0,0`；
  几何 `J2+J3=223.98°`、`elbow_angle=138.74°`、`wrist_x=157.66mm`，在现有 folded/extended 接受面内。
- 但 `(J2,J3)=(86.84,137.14)` 正落在 ②b 网格**高 J2/高 J3 的 REJECT 瓣**（J2≈85/100, J3≈120/160）；
  与 R151/R288 同类：未建模隐藏包络（等小网格公式，禁止硬编码或 W1/W2 压）。
- 归 `model_side`（真 FP）；不改数据/阈值。诊断产物：`planA_mismatch_diag.json`、`diag/R662_ik.json`、`diag/R721_ik.json`、`diag/R721_fk.json`、`diag/R721_cfg.json`。

## 4. E553 turn 位问题：仅记录事实与后续建议（本次不改代码）
- 事实（E1/E2a，FR `c2_static/e2/raw/C2E2A.txt`）：标准 8 构型只测 turns=(0,0,0)，E553 pose 全15018；
  E553 两 JOINT 支 `J_IN_RANGE=1,CHECK_EPOS(JOINTPOS)=0`；E2a 发现 turn 位：`F U T,0,1,0`→data `0xB0000100` status0；
  `N U T,0,0,1`→data `0x30010000` status0；turn1/2/3 位 = bit0/bit8/bit16（增量 0x1/0x100/0x10000）。
- 当前报告影响：E553 仍是唯一 extreme FP，gate 因此未过；E553 保持 reachable，不放进包络判定。
- 后续建议（未实现）：① `any_standard_config` RG 真值探针应对每个整流/候选支用 `JOINT2POS` 生成含 turn 的完整 config_data
  （或对 8 基串×turn 位做受控枚举），不再只用 turns=0；② rgx 构型映射应把 J1/J4/J6 的 turn 位写成 config_data 映射规则
  并对齐 `CNV_STR_CONF`（turn1/turn2/turn3 = bit0/bit8/bit16），但须另立代码 PR/测试，不在本轮；
  ③ 在新规则落地前，E553 归档为 `model_side`/config turn 映射缺口，不硬编码特判。
