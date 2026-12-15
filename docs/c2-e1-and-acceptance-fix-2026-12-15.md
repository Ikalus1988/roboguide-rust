# E1（E553）+ 接受面包络修复（2026-12-15）

> 代码/测试 PR **先不合入**，等 E1 结果确认 E553 是否需要改包络后再合并。
> 本轮：E1 一次静态 RUN；包络修复只改 **接受面判定**（folded/extended 边界），**不动标定、不改单轴阈值**。

## 1. E1 结果（E553 两支 + R291 对照）

- 探针 `C2E1/C2E1T`（3 点，静态零运动）：E553 可行支1、E553 可行支2、已知好 R291。
- FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\e1\raw\C2E1.txt`；
  结果 `e1_results.json`；每点快照 diff `snapshots/C2E1_points.json`；批次 diff `C2E1_diff.json`。
- **结果：3/3 均 `cnv=0, J_IN_RANGE=1, CHECK_EPOS(JOINTPOS)=0, dmax=0`**：
  - `E553_S1` `[0,12.85,12.63,180,102.63,0]`：inr=1,s=0；
  - `E553_S2` `[0,12.85,12.63,0,-102.63,180]`：inr=1,s=0；
  - `R291_CTRL`：inr=1,s=0（对照通过）。
- **判读**：E553 的两个可行关节向量均被控制器 `J_IN_RANGE` + `CHECK_EPOS(JOINTPOS)` 接受，但 XYZWPR 位姿在 8 组标准构型下全 15018
  ⇒ **E553 是 XYZWPR/config 构型映射/位姿匹配问题，不是全关节隐藏包络拒绝**；
  因而 **17 条 folded/extended 包络修复不需要为 E553 改包络**（E553 仍保持 reachable，单独处理）。
- 状态：`$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、review/限位变量 pre=post、lease guard finally 释放；
  ERRACT 空、CURPOS `[0,0,0,0,0,0]`、PRGSTATE `C2E1T` ABORTED；零运动、无异常。

## 2. 接受面包络修复（代码/测试；未动标定阈值）

- `crates/rgx-kin/src/limits.rs`：新增可选 `AcceptanceSurface`，从 limits JSON 的 `acceptance` 读取：
  - `min_j2_plus_j3`（folded 下界，raw J2+J3 度）；
  - `max_wrist_x_mm`（extended 上界，FK `geometry("wrist_x_mm")`）；
  - `source`；至少一界，非有限/缺界报 `BadAcceptance`；`LimitTable::acceptance()` 查询（归一撞名硬失败）。
- `crates/rgx-kin/src/reach.rs`：`ReachOptions.acceptance: Option<AcceptanceSurface>`；与 couplings 同一阶段筛解，
  任一解同时满足单轴限位 + couplings + acceptance 才保留；全被筛掉仍判 `OutsideLimits`（协议 §3.0 口径）。
- `crates/rgx-cli/src/reach.rs`：`apply_limits` 读取该字段并注入 `ReachOptions`；`reach --json` 增 `acceptance_applied`。
- **不动**：FK/构型标定、单轴限位、旧 J2+J3 耦合逻辑、gate 98% 阈值；无硬编码机型数字；
  本轮**未改** `D:\roboguide-rust-data\c2-reach\limits_cr14.json`（数据值与边界值都不动）。
- 边界值来源（仅用于本地验证的临时副本 `analysis_20261215/limits_cr14_with_acceptance.json`，不 apply）：
  `min_j2_plus_j3=-45.527401036153265`（R147 接受端点）、`max_wrist_x_mm=817.3631132126839`（R193 接受端点）。

## 3. 本地测试与 559 点预验证

- 新增测试：
  - `rgx-kin`：`limits::acceptance_surface_is_parsed_retained_and_validated`、
    `reach::acceptance_surface_filters_folded_and_extended_solutions`（folded/extended 两侧 + check_points 接线）；
  - `rgx-cli`：`reach_cli::acceptance_surface_inside_keeps_point_reachable`、
    `acceptance_surface_outside_is_outside_limits_not_reachable`（inside/outside + `acceptance_applied`）。
- 本地门禁：`cargo fmt --all --check` EXIT 0；`cargo clippy --workspace --all-targets -- -D warnings` EXIT 0；
  `cargo test --workspace` EXIT 0（全绿）。
- 用临时 limits+acceptance 重算 559 点（未改数据）：reachable 129→**104**；新增 `outside_limits` 25 条 =
  **17 条目标残留 FP 全部命中** + Probe①10 中的 8 条（B530,B531,B533,B534,B538,R018,R203,R441）；
  **101 个 TP 全部保持 reachable**；剩 FP 3：E553（extreme）、R151/R288（Probe①剩余两条 random）。
- 对应报告 `report_with_acceptance.json`：TP101/FP3/FN2/TN453；random 496/500=**99.20%**（≥98）；全批99.106%；
  gate 仍 false，fail 原因两条：①extreme FP=1（E553）；②覆盖自检 J1 仅 27/36 箱<80%（过滤后冻结集 J1 覆盖下降，需重采样/复核，不是新阈值问题）。
  FN 仍 R356/R428（按 planner 记 model_side 观察，不改标定/阈值）。

## 4. 待审/合并条件

- E1 已确认 E553 不需要改包络（两支 JOINT accepted，问题在 XYZWPR/config 匹配）；
- 本 PR 仅 code/tests/docs；**不 apply limits 数据、不合入**，等 planner/监工复核后再决定合并与数据补丁。
