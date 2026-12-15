# 数据补丁 apply 重验 + 计划 A（300 random）+ E2a（E553 config_data）结果（2026-12-15）

## 1. 数据补丁 apply 与 559 重验（PASS）

- 实际 `D:\roboguide-rust-data\c2-reach\limits_cr14.json` 已按 #68 补丁 apply：
  - 前 sha256 `a5e83ee8a416679e482c6fcfc09361ca0a6e3eaf6d5835e8051b57ca5144c23b`
  - 后 sha256 `3ea2a806a32b06fc48dc26141d7025ea48fdd785411b8c582297d6b9f9561009`
  - 原文件备份：`analysis_20261215/review/pre_acceptance/limits_cr14.json`
- 用实际 limits 重跑 559 点（`rgx_after_apply_acceptance_actual.json`）：
  - **reachable 129→104**；`limits_applied=true, acceptance_applied=true, couplings_applied=false`；
  - 新增 `outside_limits` **25 条**，ID 与预期完全一致（17 旧残留 + Probe①8：B530,B531,B533,B534,B538,R018,R203,R441）；
  - 与临时副本预跑结果**逐点 verdict/joints 一致**；104 个原可达保持点全部仍在（101 TP + E553/R151/R288）；
  - 无对不上、无需回滚。验证记录：`analysis_20261215/review/limits_cr14.acceptance_apply_verify.json`。

## 2. 计划 A：补采 random 300 点 RG any_standard_config（PASS）

- 固定 seed **20261216**（不预过滤、不挑点），300 点随机桶（映射 ID R501..R800）；
  `c2_probe_any_config.py` batch=20 ⇒ **15 批**，程序前缀 `C2X16B01..15` / `C2X16T01..15`；
  目录 `D:\roboguide-rust-data\rg-probes\2026-12-15\c2_extra_any\`。
- **15/15 批 PASS，148.21s**；300×8=**2400 CHECK_EPOS**，每批 160 行、状态仅 0/15017/15018；
  FR：`c2_extra_any\raw\C2X16B01.txt` … `C2X16B15.txt`；日志 `logs\run_extra_guard.log`。
- 快照：15 个批次 diff + global diff 共 **16 个 `changed_count=0`**；`$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、
  review/限位变量一致、ERRACT 空、CURPOS 0、lease `cindy-c2-extra` guard finally 释放；零运动、无异常/无重试。
- RG 结果：`c2_extra_any\c2_rg.json`：total **300**，**ok=42**，non_zero=258，missing=0；
  非 0 状态：15018=1792、15017=272。
- 与 rgx 侧（acceptance 生效）对比：rgx reachable 同为 42，但并非同一集合：
  - **FN R662**（RG NDB/FDB status=0，rgx outside_limits）；
  - **FP R721**（RG 全非0，rgx reachable）。
- 覆盖（旧 500 + 新 300 离线 rgx 解）：随机可达 121 点，**J1 33/36 箱**（缺 10,17,18，≥29）；
  J2 负/正、J5 near/far、姿态 P/R/W 四象限全通过；其它 859 点新冻结集/完整报告待下一步合并生成。

## 3. E2a：E553 config_data 位域 + XYZWPR 映射（PASS；E2b 不跑）

- 探针 `C2E2A/C2E2AT` 一次静态 RUN，16 配置项（8 标准基串 turns=0 + FUT/NUT turn 变体），
  FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\e2\raw\C2E2A.txt`；结果 `e2a_results.json`。
- 16/16 `cnv=0`、`dmax=0`；标准 8 构型 data 值与 Probe A 完全一致，且 E553 pose 全 15018。
- **turn 变体读出的 config_data 位域**（相对 turns=0 基值增量）：
  - `F U T, 1, 0, 0`：+`0x00000001`，chk=15018；
  - `F U T, 0, 1, 0`：+`0x00000100`，**chk=0**；
  - `F U T, 0, 0, 1`：+`0x00010000`，chk=15018；
  - `F U T, 1, 1, 1`：+`0x00010101`，chk=15017；
  - `N U T` 同四组变体：+`0x1`/`+0x100`/`+0x10000`/`+0x10101`，其中 `N U T, 0, 0, 1` **chk=0**，`1,1,1` chk=15017，其余 15018。
- 位域结论：高字节 `bit31=F/N(F=1)`、`bit29=U/D(U=1)`、`bit28=T/B(T=1)`；turn1/turn2/turn3 分别为
  低端 8 位槽 `bit0/bit8/bit16`（本测 0/1 值增量 `1/0x100/0x10000`，叠加 `0x10101`）。
- **命中**：E553 pose 被 `F U T, 0, 1, 0`（`0xB0000100`）与 `N U T, 0, 0, 1`（`0x30010000`）接受（status=0）。
  ⇒ E553 根因是 **XYZWPR 配置串的 turn 位缺失**（8 标准构型只测 turns=0），不是包络/不可达。
  与 E1 两个 JOINT 支对应：S1(FUT,J4=180 疑 turn2=1) / S2(NUT,J6=180 疑 turn3=1)。
- 因 E2a 已找到 status=0，按批准条件 **E2b 不跑**（无需 JOINT2POS）。
- 状态：`C2E2A` 16/16、snapshot diff=0、RMT 2/KAREL1/review/限位一致、ERRACT 空、CURPOS 0、
  lease `cindy-c2-e2a` 已释放；零运动。
