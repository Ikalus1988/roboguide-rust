# C2 / G2.2 any_standard_config 全量重跑报告（2026-12-15）

> 范围：559 点 × 8 标准单圈构型 = **4472 次 CHECK_EPOS**（`any_standard_config`，不是 4032 网格）。
> 状态：数据采集完成、报告已生成；**gate 仍失败**（主一致率 96.40% < 98% 且极端桶假可达 1 个），不宣称过门。

## 1. 运行与护栏

- 探针：`scripts/c2_probe_any_config.py` 生成 28 批（20 点/批，末批 19 点），前缀 `C2D15Y01..28` / `C2D15Z01..28`；
  `ktrans` 28/28 编译过；新目录 `D:\roboguide-rust-data\rg-probes\2026-12-15\c2_r2_any\`（未改旧 c2_r2 / c2-reach 数据、未改 `$SOFT_LIM`）。
- FR：`c2_r2_any\raw\C2D15Y01.txt` … `C2D15Y28.txt`；运行日志 `c2_r2_any\logs\run_any_guard.log`（28/28 PASS，耗时 **275.29s**）。
- 每批：零运动静态 KAREL；`cnv=0` 8 条；`p i c j s` 161/161 等完整；状态码仅 `0/15017/15018`；
  pre/post 快照（vars + `CURPOS.DG`）diff 存 `c2_r2_any\snapshots`；28 批批次 diff + global diff 共 **29 个 changed_count=0**，均未改变。
- 状态恢复：`$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、review table 恢复、ERRACT 空、CURPOS `[0,0,0,0,0,0]`、
  lease `cindy-c2-g22` 已由 guard finally 释放；无异常、无自动重试。

## 2. RG any_standard_config 读数

- `c2_rg.json`：total 559，**ok (任一标准构型 status=0) = 103**，non_zero = 456，missing = 0；
  非 0 状态计数：15018 出现 3299 次，15017 出现 349 次。
- 相比旧 `candidate_set_scan`（ok=92）：**+11 点改判可达**：
  - ① 的 7 条 ACCEPT：`B529,R041,R071,R183,R251,R291,R371`；
  - 旧 FP 纠正：`B536,B542,B543,R027`。
- 转换后的报告输入：`c2_r2_any\rg_any_for_report.json`（`rgx c2 report` 直接消费）；
  新归因文件：`c2_r2_any\attributions_any_20261215.json`（30 条不一致全部有归因，避免“缺归因”假性 fail 原因）。

## 3. G2.2 gate 结果（559 点）

- 总：comparable=559，excluded=0，coverage_ok=true；TP=101 / FP=28 / FN=2 / TN=428。
- 随机桶：comparable=500，agree=482，**agreement_random_pct=96.4% (<98%)**。
- 全批一致率：94.633%；extreme_tn_recall_pct=75.0%。
- 不一致归因：model_side=30 / sample_side=0 / boundary_tolerance=0 / rg_side_anomaly=0。
- **gate_g22_pass = False**；fail reasons：
  - 主一致率 96.40% < 98%（协议 §3.1 条件 4）
  - 极端桶假可达 1 个（须为 0，协议 §3.1 条件 4 的负对照）
- 完整报告：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_r2_any\report_final.json`。

## 4. 仍存 FP 清单（28 条，全部归 model_side）

- **Probe ① 已确认 rejected accepted-branch 10 条**：`B530,B531,B533,B534,B538,R018,R151,R203,R288,R441`。
- **旧 FP 残留 18 条**：`B544,B545,B546,B547,E553,G020,G021,R058,R084,R104,R117,R127,R315,R365,R380,R402,R410,R421`。
- 按 RG 状态：15017 共 20 条；15018 共 8 条（B530,B533,B534,B544,B545,B546,B547,E553）。
- 极端桶 FP 1 条：**E553**（status 15018）⇒ 触发 extreme FP 门失败。

## 5. 仍存 FN 清单（2 条，全部归 model_side 待查）

- `R356`、`R428`：RG `any_standard_config` status=0（命中 NDB/FDB）；rgx 无耦合限位仍 `outside_limits`；
  Probe B 中 FDB 支 `CHECK_EPOS(JOINTPOS)=0` 但 `J_IN_RANGE=0`（J3≈−166/−170 低于显示下界 −139.79），
  **J_IN_RANGE 与 CHECK_EPOS 口径分歧未决，非有效解入库**；按 planner 记为不可复现观察、留 FN 待查。

## 6. 产物路径

- 汇总：`c2_r2_any\summary.json`、`c2_rg.json`、`logs\run_summary.json`、`logs\run_any_guard.log`；
- 报告：`c2_r2_any\report_final.json`（无归因版 `report_no_attrib.json` 仅中间产物）；
- 快照：`c2_r2_any\snapshots\C2D15Y01..28_{pre,post,diff}.json` + `global_{pre,post,diff}.json`；
- 边界残留清单：[`docs/c2-boundary-residuals-2026-12-15.md`](c2-boundary-residuals-2026-12-15.md)。
