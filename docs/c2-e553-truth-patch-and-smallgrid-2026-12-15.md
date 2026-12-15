# E553 受控静态探针 + RG 真值补丁（proposed）+ R151/R288/R721 离线小网格分析（2026-12-15）

> 本轮仅执行已批的静态探针（零运动）；其余全离线。未覆盖旧 RG 真值、未改数据/`$SOFT_LIM`/`limits_cr14.json`/标定/阈值。

> **APPLIED & VERIFIED（2026-12-15，经监工批准后 apply）**：实际 `c2_rg_859.json` sha `fc38e904...` → **`49518bdd...`**；`rg_859_for_report.json` 已由 applied truth 重生成；`report_859_final.json` 重跑 **gate_g22_pass=true / fail=[] / TP143 FP3 FN3 TN710 / random99.25% / coverage_ok=true**，与 proposed 一致；verify `e553_truth_patch_verify.json` 已标 `applied=true`；备份/旁车保留，旧冻结 dataset 与 `limits_cr14.json` 未动。

## 1. E553 受控静态探针（C2ST553，已执行）

- 批准边界执行情况：
  - 4 点（≤8）：`E553` 目标 + 3 个 extreme 对照 `E557,E558,E559`；
  - 构型：E553 跑 8 基串 × turns 各∈{−1,0,1} 全 27 变体 =216；3 对照跑 8 基串 × turns{(0,0,0),(0,1,0),(0,0,1)} =24/点；
  - 合计 **288 次 CHECK_EPOS**（≤300）；仅使用 `CNV_STR_CONF`/`POS`/`CHECK_EPOS`（未用运动/位置类 builtin）；
  - 程序 `C2ST553/C2ST553T`；FR `D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\e553grid\raw\C2ST553.txt`；
    结果 `snapshots/C2ST553_results.json`；manifest `e553_probe_manifest.json`；
  - 护栏记录 `snapshots/C2ST553_guard_record.json`：services.txt 工位 `RGXCRX02HandlingPRO1/Robot_1`、ROBOGUIDE pid 12008 与运行工位一致；
    HTTP `/MD/CURPOS.DG` 响应 `Hostname: ROBOT` / RobotNo F00000 / CURPOS joints0；$VERSION V9.40179；
    pre/post snapshot diff=0；RMT 2→1→2 读回、KAREL_ENB=1、review 成对恢复、ERRACT 空、CURPOS 0、lease 已释放。
- 结果摘要：216 配置全部 `CNV_STR_CONF=0`（data 位域表完整）；288 次结果状态仅 `{0,15017,15018}`；
  - **E553**：8 个 turn 变体命中 `status=0`：
    `N U T, 0, 0, -1`(0x30ff0000)、`N U T, 0, 0, 1`(0x30010000)、
    `F U T, 0, -1, -1`(0xb0ffff00)、`F U T, 0, -1, 0`(0xb000ff00)、`F U T, 0, -1, 1`(0xb001ff00)、
    `F U T, 0, 1, -1`(0xb0ff0100)、`F U T, 0, 1, 0`(0xb0000100)、`F U T, 0, 1, 1`(0xb0010100)；
    标准 `turns=(0,0,0)` 8 构型仍全 15018。
  - 对照：`E557` 8 次 0（NUT/NDT/FUT turn3=0/1 等 + NDB turn2=1、FDB turn3=1 新增观察）；
    `E558` 0 次 0（全非0）；`E559` 4 次 0（NUT/NDT/FUT turns0 + FDT turn2=1 新增观察）。
- **turn 位域**：高字节 `bit31=F/N(F=1)`、`bit29=U/D(U=1)`、`bit28=T/B(T=1)`；
  turn 字段为 bits0/8/16 的 8 位槽：值 1→0x01/0x100/0x10000，值 −1→0xff/0xff00/0xff0000（本测 data 证实有符号）；
  `turns=(0,0,0)` 时低 24 位为0。
- 结论：E553 的 standard-turns0 15018 是 **RG truth 采样口径缺口**（config turn 位），不是包络/不可达；保持 rgx reachable。

## 2. RG 真值旁车 + 数据补丁（已 APPLIED & VERIFIED）

- 新 RG 真值旁车（带来源/标签）：`analysis_20261215\merged_859_20261215\rg_truth_e553_turngrid_sidecar.json`；
  记录 probe FR/manifest/results/guard、E553/E557/E558/E559 的 turn hits & config_data，label=`extreme_turn_config_coverage_gap`、来源 `C2ST553 2026-12-15`。
- 数据补丁（proposed only；旧 truth 未覆盖）：
  - 目录 `analysis_20261215\merged_859_20261215\review\e553_truth_patch\`
  - 备份旧 truth：`backup_c2_rg_859.json`（sha `fc38e904...`）
  - proposed：`c2_rg_859.proposed_e553.json`（sha `49518bdd...`）：
    E553 `status 15018→0`、`ok false→true`、加 hit_config_labels/data/truth_source/label；summary ok145→146、non_zero714→713、15018 5091→5083；
  - diff：`c2_rg_859.proposed_e553.diff`；verify：`e553_truth_patch_verify.json`；
  - 转换后 report 输入：`rg_859_e553_proposed_for_report.json`。
- **用 proposed truth 重跑 859 report**：`review/e553_truth_patch/report_859_e553_truth_patched.proposed.json`：
  - TP **143** / FP **3**（R151,R288,R721）/ FN **3**（R356,R428,R662）/ TN 710；
  - **gate_g22_pass=true**；random 794/800=99.25%、全批 **99.302%**、excluded0、coverage_ok=true；fail reasons=[]；
    mismatches 6 条全 model_side（R151/R288/R721/R356/R428/R662）。
- **已 apply（2026-12-15，经监工批准）**：
  - apply 前核对 `c2_rg_859.json` sha=`fc38e904...` 且与 `backup_c2_rg_859.json` 一致；proposed sha=`49518bdd...`；
  - 将 proposed 落为实际 `c2_rg_859.json`，新 sha=`49518bdd...`；diff 核对仅 E553 + summary 变更；
  - 由 applied truth 重新生成 `rg_859_for_report.json` 并重跑 `report_859_final.json`：**gate_g22_pass=true / fail=[] / TP143 FP3 FN3 TN710 / random99.25% / 全批99.302% / coverage_ok=true**，与 proposed report 逐点一致；
  - applied 前旧 `rg_859_for_report.json` / `report_859_final.json` 备份在 `review/e553_truth_patch/pre_apply_derived/`；旧 RG truth 备份与旁车保留；
  - `e553_truth_patch_verify.json` 已更新 `applied=true`、applied sha、applied report 路径/summary 与 `applied_report_matches_proposed=true`；
  - **旧冻结 dataset 文件、`limits_cr14.json`（sha 3ea2a806...）、其他数据/`$SOFT_LIM`/标定/阈值均未动。**

## 3. R151/R288/R721 离线小网格分析（无控制器）

- 可复现脚本：`D:\roboguide-rust-data\c2-reach\analysis_20261215\smallgrid_r151_r288_r721\analyze_smallgrid.py`；
  结果：`result.json`（同目录；输入为 ②b 99 点网格 + merged859 的 rgx accepted joints）。
- 网格统计：ACCEPT 46 / REJECT 45 / DIVERGE 2 / STATUS_15018 6。
- 三条目标点（都是真 FP）与 ②b 网格关系：
  - **R151** (J2,J3)=(83.88,109.07)：所在网格 4 角 **3 REJECT / 1 ACCEPT**；最近 ACCEPT 距离16.58°，最近 REJECT 距离9.13°；
  - **R288** (77.43,104.91)：4 角 **3 REJECT / 1 ACCEPT**；最近 ACCEPT8.90°，最近 REJECT9.02°；
  - **R721** (86.84,137.14)：4 角 **4/4 REJECT**；最近 ACCEPT40.63°，最近 REJECT17.24°。
- 统一公式检验（在 91 个 ACCEPT/REJECT 网格点上）：
  - 最优线性 `a·J2 + J3 ≥ t`（扫 a∈[0,2]）：最高准确率仅 **70.33%**（64/91，`J2+J3≥185` 时 0 误拒但漏 27 条 REJECT）；
  - 最优合取 `J2≥a 且 J3≥b`：最高 **62.64%**（57/91，4 误拒/漏30）。
  - ⇒ **不存在能统一解释整张 ②b 网格的单一简单线性/合取公式**；三条 FP 虽都落在高 J2/高 J3 的局部 REJECT 瓣（R151/R288近边界 3/4，R721 内部4/4），但不能据此硬编码或 W1/W2 压；需更细/其它轴切片网格。
- 本轮未改 R151/R288/R721；R356/R428/R662 未处理。
