# 门禁数字复现清单与复现率报告（2026-12-05）

> 生成：2026-12-05T03:23:27+08:00（Asia/Shanghai）  
> 执行器：`scripts/repro_gate.py`（清单 v1，共 27 条）  
> 数据真源：`D:\roboguide-rust-data`（RGX_CORPUS_DIR，产线数据不入库）

## 一、复现率总览

**复现率 = 21/22 (95.5%)**（口径：PASS/(PASS+FAIL)；SKIP 单列不进分母）  
**目标 ≥95%：命中**  
另：SKIP 5 条（环境缺真源，单列）；全口径 PASS/(PASS+FAIL+SKIP) = 21/27 (77.8%)

## 二、清单总表

| id | 判据 | 文档数字 | 复跑数字 | 状态 | 归因 | 耗时s |
|---|---|---|---|---|---|---|
| R01 | cargo fmt --check（G0.1 零告警） | 零告警（exit 0） | 零告警 | **PASS** | - | 0.7 |
| R02 | cargo clippy -D warnings（G0.1 零告警） | 零告警（exit 0） | 零告警 | **PASS** | - | 4.1 |
| R03 | cargo test --workspace 全绿 | 386 passed（0 failed） | 386 passed / 0 failed（文档 386 passed） | **PASS** | - | 75.8 |
| R04 | G1.1 crosscheck（release-gate 路：登记 JSONL） | pairs=1162 deferred=290 mismatch=0 | pairs=1162 ok=1162 deferred=290 mismatch=0 | **PASS** | - | 1.0 |
| R05 | G1.1 crosscheck 全链（acceptance 一键复跑原文链） | pairs=1162 deferred=290 mismatch=0（node 再生后） | pairs=1162 ok=1162 deferred=290 mismatch=0（node 产出 pairs=1162 emitted=1162） | **PASS** | - | 2.5 |
| R06 | G1.1 roundtrip 字节往返 | files=4122 programs=2928 skipped=1194 motions=36114 positions=34199 + ROUNDTRIP OK | files=4122 programs=2928 skipped=1194 motions=36114 positions=34199 | **PASS** | - | 4.7 |
| R07 | G1.2 tpcheck（release-gate 路：登记 JSONL） | tp-pairs=527 mismatch=0 | tp-pairs=527 ok=527 deferred=98 blank=0 mismatch=0 | **PASS** | - | 0.3 |
| R08 | G1.2 tpcheck 全链（acceptance 一键复跑原文链，按登记 20 源目录再生） | tp-pairs=527 mismatch=0（node 再生后） | tp-pairs=527 ok=527 deferred=98 blank=0 mismatch=0 / tpbytes files=527 positions=1368 bad=0 | **PASS** | - | 2.5 |
| R09 | G1.2 tpbytes 字节回环（.tp 语料） | 527 文件 1368 位置 bad=0 | tp-files=527 positions=1368 bad=0 blank=0 | **PASS** | - | 0.2 |
| R10 | G1.2 tpbytes 字节回环（.ls/.tp 对语料） | 1162 文件 8474 位置 bad=0 | tp-files=1162 positions=8474 bad=0 blank=0 | **PASS** | - | 0.6 |
| R11 | G1.5 golden selfcheck 0 宣证 | reports=5 ok=5 bad=0（max_joint_dev=0） | reports=5 ok=5 invalid=0 bad=0 | **PASS** | - | 0.0 |
| R12 | G1.6 svcheck sysmast | match 率 100% | oracle-leaves=3983 match=3982 diff=0 missing=0 records=5 => 100.0% | **PASS** | - | 0.0 |
| R13 | G1.6 svcheck sysservo | match 率 100% | oracle-leaves=38473 match=38472 diff=0 missing=0 records=4 => 100.0% | **PASS** | - | 0.1 |
| R14 | G1.6 svcheck sysspot | match 率 100% | oracle-leaves=3723 match=3722 diff=0 missing=0 records=18 => 100.0% | **PASS** | - | 0.0 |
| R15 | G1.6 svcheck syspress | match 率 100% | oracle-leaves=8555 match=8554 diff=0 missing=0 records=6 => 100.0% | **PASS** | - | 0.0 |
| R16 | G1.6 svcheck sysvars | match 率 97.7%（oracle-leaves 95777 / match 93361 口径，handoff-2026-11-20） | oracle-leaves=95777 match=93360 diff=51 missing=738 records=842 => 97.5%（文档 97.7%，请订正） | **FAIL** | 文档陈旧 | 0.5 |
| R17 | G2.1 碰撞构造用例 20/20 | 20/20 穷举 + 实时无漏报（g21_constructed_cases_20_of_20） | 3 passed / 0 failed（文档：构造用例 20/20 + 实时无漏报） | **PASS** | - | 1.0 |
| R18 | syntax-coverage 词根覆盖（T-04 终值） | 34/39 = 87.2% | 34/39 = 87.2% | **PASS** | - | 0.0 |
| R19 | 泛化门 def_coverage（多机型零位 FK） | 117 通过 / 156 总数 / 0 未归类（38 按轴数拒绝 + 1 结构缺失） | 117/156 通过、未归类=0、按轴数拒绝=38、结构缺失=1 | **PASS** | - | 12.4 |
| R20 | G3.1① FK 1226/1226（330L def 链独立点） | 1226/1226 过门（位置最差 0.03174mm / 姿态最差 0.001151°） |  | **SKIP** | 环境缺真源 | 0.0 |
| R21 | G3.1② 独立留出等价类 32/32 | train 44 / test 32，test 等价类 32/32 = 100%（pass=true；严格 24/32） |  | **SKIP** | 环境缺真源 | 0.0 |
| R22 | G13X selrate 156/156（模型自检 + branch_flip） | model_ok=model_ori_ok=156/156；branch_flip_rows=23/156（--require-arrived） | model_known=156 model_ok=156 model_ori_ok=156 branch_flip_rows=23 gate_pass=True | **PASS** | - | 0.0 |
| R23 | 330L 51 姿 selrate 49/49 | model_ok=model_ori_ok=49/49（51 姿中 2 行 arrived:false） | 旧模型 samples=49 model_ok=49/49 ori=49 bf=15 ood=0；新 j4fix model_ok=44/44 ood=5 | **PASS** | - | 0.0 |
| R24 | T-07 efit 尾巴归因数字（0/1283 超门） | worst 0.014177mm、超门行 0/1283（剔 3 行不同刻后 max 0.001182mm） |  | **SKIP** | 环境缺真源 | 0.0 |
| R25 | T-08 branch_flip 65/1226（万向锁归因） | branch_flip_rows=65/1226（到位）/ 85/1283（全量）；65/65 落 /P/=90.00 |  | **SKIP** | 环境缺真源 | 0.0 |
| R26 | T-11 到位不同刻计数 15/1226 | arrival_gap_rows=15/1226、max Δj 0.00093° |  | **SKIP** | 环境缺真源 | 0.0 |
| R27 | release-gate 9/9（-RequireCorpus） | 9/9 全 PASS（0 SKIP） | PASS=9 FAIL=0 SKIP=0（文档 9/9） | **PASS** | - | 105.4 |

## 三、FAIL 逐条归因与建议

### R16 G1.6 svcheck sysvars
- 文档位置：acceptance-gates.md G1.6（当前 97.7%，门 ≥95%）
- 文档数字：match 率 97.7%（oracle-leaves 95777 / match 93361 口径，handoff-2026-11-20）
- 复跑数字：oracle-leaves=95777 match=93360 diff=51 missing=738 records=842 => 97.5%（文档 97.7%，请订正）
- 归因：**文档陈旧**
- 建议：数字按复跑结果订正文档（acceptance-gates 判据数字由 Lead 裁定后改）

## 四、SKIP 逐条归因（环境缺真源）

- **R20 G3.1① FK 1226/1226（330L def 链独立点）**：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl
- **R21 G3.1② 独立留出等价类 32/32**：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk280l_all_clean.jsonl; D:\roboguide-rust-data\kin_calib\model_m900ib280l.json
- **R24 T-07 efit 尾巴归因数字（0/1283 超门）**：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl
- **R25 T-08 branch_flip 65/1226（万向锁归因）**：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl
- **R26 T-11 到位不同刻计数 15/1226**：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl

## 五、文档订正清单（请 Lead 裁定，本文档不擅改 acceptance-gates）

- R16（acceptance-gates.md G1.6（当前 97.7%，门 ≥95%））：文档「match 率 97.7%（oracle-leaves 95777 / match 93361 口径，handoff-2026-11-20）」→ 建议改为「oracle-leaves=95777 match=93360 diff=51 missing=738 records=842 => 97.5%（文档 97.7%，请订正）」
- acceptance-gates G1.1 一键复跑命令缺 `--limit`：crosscheck_tpls.mjs 默认 limit=300，按原文跑只能出 300 对；复现 1162 需 `--limit 1200+`（R05 已按修正命令跑）
- fmt-residual.md §四 写「sysvars 97.5%」、acceptance-gates G1.6 写「97.7%」——两处不一致，以本次复跑数字为准请 Lead 统一
- pending-todos T-07 表「新 49/49」（model_m900ib330l_j4fix.json）按 `selrate --require-arrived --model-only` 实测 **44/44**（5 行 domain_out 不进分母；不加 --require-arrived 为 46/46）；「旧 49/49」（model_m900ib330l.json）可复现。请 Lead 订正该格或补口径说明
- PROGRESS.md「恢复指引」的 WSL 路径（/mnt/c/Users/Eric Jia/...、WSL cargo）与本机实况不符：本机 Windows 侧 cargo/node 可用（D:/cargo/bin、ai-tools node），WSL 侧反而没有 cargo/node
- PROGRESS.md 称「bulk330l_all.jsonl 就在采集机」、handoff-2026-12-02-hp 称「在对方机器」——本机（hp）RGX_CORPUS_DIR 与全盘检索均无此文件；G3.1①/②、T-07/08/11 数字今天无法复跑（R20/R21/R24-R26 SKIP）

## 六、条目明细（命令与留痕）

### R01 — PASS
- 判据：cargo fmt --check（G0.1 零告警）
- 复跑命令：`cargo fmt --all -- --check`
- 复跑数字：零告警
- note：exit=0

### R02 — PASS
- 判据：cargo clippy -D warnings（G0.1 零告警）
- 复跑命令：`cargo clippy --workspace --all-targets -- -D warnings`
- 复跑数字：零告警
- note：exit=0

### R03 — PASS
- 判据：cargo test --workspace 全绿
- 复跑命令：`cargo test --workspace`
- 复跑数字：386 passed / 0 failed（文档 386 passed）
- note：exit=0

### R04 — PASS
- 判据：G1.1 crosscheck（release-gate 路：登记 JSONL）
- 复跑命令：`rgx fmt crosscheck D:\roboguide-rust-data\ls_pairs_rg_all.jsonl`
- 复跑数字：pairs=1162 ok=1162 deferred=290 mismatch=0
- note：exit=0

### R05 — PASS
- 判据：G1.1 crosscheck 全链（acceptance 一键复跑原文链）
- 复跑命令：`node scripts/crosscheck_tpls.mjs --corpus <备份语料> --limit 2000 --out p.jsonl && rgx fmt crosscheck p.jsonl`
- 复跑数字：pairs=1162 ok=1162 deferred=290 mismatch=0（node 产出 pairs=1162 emitted=1162）
- note：exit=0

### R06 — PASS
- 判据：G1.1 roundtrip 字节往返
- 复跑命令：`rgx fmt roundtrip <备份语料>`
- 复跑数字：files=4122 programs=2928 skipped=1194 motions=36114 positions=34199
- note：exit=0

### R07 — PASS
- 判据：G1.2 tpcheck（release-gate 路：登记 JSONL）
- 复跑命令：`rgx fmt tpcheck D:\roboguide-rust-data\tpcheck_corpus.jsonl`
- 复跑数字：tp-pairs=527 ok=527 deferred=98 blank=0 mismatch=0
- note：exit=0

### R08 — PASS
- 判据：G1.2 tpcheck 全链（acceptance 一键复跑原文链，按登记 20 源目录再生）
- 复跑命令：`node scripts/crosscheck_tp.mjs（对 tpcheck_corpus.jsonl 的 20 个源目录逐一再生并合并） && rgx fmt tpcheck t.jsonl && rgx fmt tpbytes t.jsonl`
- 复跑数字：tp-pairs=527 ok=527 deferred=98 blank=0 mismatch=0 | tpbytes files=527 positions=1368 bad=0
- note：exit=0

### R09 — PASS
- 判据：G1.2 tpbytes 字节回环（.tp 语料）
- 复跑命令：`rgx fmt tpbytes D:\roboguide-rust-data\tpcheck_corpus.jsonl`
- 复跑数字：tp-files=527 positions=1368 bad=0 blank=0
- note：exit=0

### R10 — PASS
- 判据：G1.2 tpbytes 字节回环（.ls/.tp 对语料）
- 复跑命令：`rgx fmt tpbytes D:\roboguide-rust-data\ls_pairs_rg_all.jsonl`
- 复跑数字：tp-files=1162 positions=8474 bad=0 blank=0
- note：exit=0

### R11 — PASS
- 判据：G1.5 golden selfcheck 0 宣证
- 复跑命令：`rgx golden selfcheck D:\roboguide-rust-data\golden`
- 复跑数字：reports=5 ok=5 invalid=0 bad=0
- note：exit=0

### R12 — PASS
- 判据：G1.6 svcheck sysmast
- 复跑命令：`rgx fmt svcheck sysmast.sv sysmast.kconvars.txt`
- 复跑数字：oracle-leaves=3983 match=3982 diff=0 missing=0 records=5 => 100.0%
- note：exit=0

### R13 — PASS
- 判据：G1.6 svcheck sysservo
- 复跑命令：`rgx fmt svcheck sysservo.sv sysservo.kconvars.txt`
- 复跑数字：oracle-leaves=38473 match=38472 diff=0 missing=0 records=4 => 100.0%
- note：exit=0

### R14 — PASS
- 判据：G1.6 svcheck sysspot
- 复跑命令：`rgx fmt svcheck sysspot.sv sysspot.kconvars.txt`
- 复跑数字：oracle-leaves=3723 match=3722 diff=0 missing=0 records=18 => 100.0%
- note：exit=0

### R15 — PASS
- 判据：G1.6 svcheck syspress
- 复跑命令：`rgx fmt svcheck syspress.sv syspress.kconvars.txt`
- 复跑数字：oracle-leaves=8555 match=8554 diff=0 missing=0 records=6 => 100.0%
- note：exit=0

### R16 — FAIL
- 判据：G1.6 svcheck sysvars
- 复跑命令：`rgx fmt svcheck sysvars.sv sysvars.kconvars.txt`
- 复跑数字：oracle-leaves=95777 match=93360 diff=51 missing=738 records=842 => 97.5%（文档 97.7%，请订正）
- note：exit=1

### R17 — PASS
- 判据：G2.1 碰撞构造用例 20/20
- 复跑命令：`cargo test -p rgx-geom --test collision_cases`
- 复跑数字：3 passed / 0 failed（文档：构造用例 20/20 + 实时无漏报）
- note：exit=0

### R18 — PASS
- 判据：syntax-coverage 词根覆盖（T-04 终值）
- 复跑命令：`rgx fmt syntax-coverage`
- 复跑数字：34/39 = 87.2%
- note：exit=0

### R19 — PASS
- 判据：泛化门 def_coverage（多机型零位 FK）
- 复跑命令：`bash scripts/def_coverage_gate.sh`
- 复跑数字：117/156 通过、未归类=0、按轴数拒绝=38、结构缺失=1
- note：exit=0

### R20 — SKIP
- 判据：G3.1① FK 1226/1226（330L def 链独立点）
- 复跑命令：`rgx kin selrate --samples <bulk330l_all.jsonl> --model M-900iB_330L-3d.def --model-only --require-arrived --json`
- 复跑数字：-
- note：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl

### R21 — SKIP
- 判据：G3.1② 独立留出等价类 32/32
- 复跑命令：`bash scripts/g31_2_holdout.sh`
- 复跑数字：-
- note：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk280l_all_clean.jsonl; D:\roboguide-rust-data\kin_calib\model_m900ib280l.json

### R22 — PASS
- 判据：G13X selrate 156/156（模型自检 + branch_flip）
- 复跑命令：`rgx kin selrate --samples g13x_fit_input.jsonl --equiv model_g13x_1201_j4fix.json --model-only --require-arrived --json`
- 复跑数字：model_known=156 model_ok=156 model_ori_ok=156 branch_flip_rows=23 gate_pass=True
- note：exit=0

### R23 — PASS
- 判据：330L 51 姿 selrate 49/49
- 复跑命令：`rgx kin selrate --samples selrate_samples.jsonl --equiv model_m900ib330l_j4fix.json --model-only --require-arrived --json`
- 复跑数字：旧模型 samples=49 model_ok=49/49 ori=49 bf=15 ood=0；新 j4fix model_ok=44/44 ood=5
- note：exit=0

### R24 — SKIP
- 判据：T-07 efit 尾巴归因数字（0/1283 超门）
- 复跑命令：`rgx kin efit --samples <bulk330l_all.jsonl> --diagnose（或 scripts/t07_residual_attribution.py）`
- 复跑数字：-
- note：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl

### R25 — SKIP
- 判据：T-08 branch_flip 65/1226（万向锁归因）
- 复跑命令：`rgx kin selrate --samples <bulk330l_all.jsonl> --model M-900iB_330L-3d.def --model-only --require-arrived --json`
- 复跑数字：-
- note：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl

### R26 — SKIP
- 判据：T-11 到位不同刻计数 15/1226
- 复跑命令：`rgx kin selrate --samples <bulk330l_all.jsonl> --model ... --model-only --require-arrived --json（读 arrival_gap_*）`
- 复跑数字：-
- note：环境缺真源：D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl

### R27 — PASS
- 判据：release-gate 9/9（-RequireCorpus）
- 复跑命令：`pwsh scripts/release-gate.ps1 -RequireCorpus`
- 复跑数字：PASS=9 FAIL=0 SKIP=0（文档 9/9）
- note：exit=0

