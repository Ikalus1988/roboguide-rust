# 验收判据（门 0–门 3）

验收纪律（沿用既有铁律）：**独立 ground truth、改后即测、修复必附规则+横扫、
门禁脚本入库一键复跑、每门留判据表**。所有判据可机器判定的必须有门禁命令。

## 门 0 · 基线与地基（P0）

| # | 判据 | 度量 |
|---|---|---|
| G0.1 | 骨架可构建、本地门禁绿（GitHub Actions CI 已按 #95 移除） | cargo test/clippy/fmt 零告警（本地 `scripts/gate.sh` / `release-gate.ps1` 复跑） |
| G0.2 | 金标准集建立 | ≥5 程序 × ≥2 机型，含关节角时间序列 + Profiler 分段节拍 |
| G0.3 | 差分框架跑通 | 金标准集一轮出报告（逐点偏差 + 节拍 %），两次重跑结果一致 |
| G0.4 | 环境关键路径在动 | ESET 白名单工单已提且有回音（进度判据） |

## 门 1 · 格式层 + B1 首闭环（P1）

| # | 判据 | 度量 |
|---|---|---|
| G1.1 | .ls 往返零丢失 | 语料 ≥200 个 .ls 读→写→控制器加载成功，语句级字段 100% 对拍 tpLs.js。**11-24 可比面已收口**：全量 1162 对（ROBOGUIDE_重装前备份语料）`fmt crosscheck` **mismatch=0**（deferred=290（2026-12-02：+5 行新增 deferred 选项差异（tpLs oracle 整条吞 DB 尾巴，退化侧无任何占位 token；签名锚在原生侧 DB 尾巴形态，见 ls.rs::options_swallow_db_tail）——**5 行本已因跨形态位置差异在 deferred 桶内，桶计数不变 290**，mismatch 仍 0。PTH 已 typed（21 行真实语料）。⚠ 教训：桶计数不等于影响行数——「+N 归 deferred」这类判据要按**逐行 diff** 判，不能按桶数判（issue-6107）。）：tpLs 占位/跨形态/PULSE 渲染天花板 + tpLs 吞 search 尾巴后的选项。2026-12-02：+19 行归 deferred（tpLs oracle 吞 search 尾巴后的选项，退化侧无占位 token）；mismatch 仍 0。RTCP 已 typed（14,056 行真实语料）。）；残留 22 对全部归因 FRES_PED_TIPCHANG_GUN1（跨形态 joint-vs-xyz，FK 前不可比）；`fmt roundtrip` 4122 文件字节往返 OK。一键复跑：`node scripts/crosscheck_tpls.mjs --corpus <dir> --out p.jsonl && cargo run -p rgx-cli -- fmt crosscheck p.jsonl`。余下=控制器加载腿（需 RG，G1.4 侧） |
| G1.2 | .tp 解析正确 | ✅ 已收口（11-24）：工位语料 527 个 .tp 全量对拍 tpLs.js，**可比面一致率 100%**（tp-pairs=527 ok=527 mismatch=0）；98 件含关节/扩展形态位置记录，tpLs.js 渲染为占位符（oracle 天花板，代码注释在案），rgx 侧 44/52 双形态已解析入库。**11-24 占位符第二验证补上**：40 字节无 E1 形态布局勘定（=XYZ-WPR@12+config@36，18/18 .ls 孪生值对撞全中，tpLs「关节表示」系误标）并已解析入库；`fmt tpbytes` 字节往返门禁一键复跑（527 文件 1368 位置 + 1162 文件 8474 位置全过，bad=0）。一键复跑：`node scripts/crosscheck_tp.mjs --corpus <dir> --out t.jsonl && cargo run -p rgx-cli -- fmt tpcheck t.jsonl && cargo run -p rgx-cli -- fmt tpbytes t.jsonl` |
| G1.3 | workcell 字段表 v0 | ✅ 已收口（11-24）：位姿真源=控制器 `$MNUFRAME[组,帧]`，定位+改写+回读生效实证（KCL `SET VAR` 写 111/222/333/10/20/30 全中，`docs/workcell-fields.md` §2.1）；`.frw` UserFrames=工位布局层、与控制器帧表双向解耦证伪；`.frw` 外改被内嵌校验和判负（§4.3，A/B 实锤） |
| G1.4 | B1 全链演示 | 自研 CLI → RG 验证 → Profiler → 真机下载 1 次成功。**2026-12-13 虚拟腿回执**：`rgx emit` → `compat` → `put_file` → `run_program` → `get_pose` → `kin fk --tool` 对拍 **Δpos 0.0031mm / Δori 0.0072°**（见 [g14-b1-receipt-2026-12-13.md](g14-b1-receipt-2026-12-13.md)）；**2026-12-13 晚场：Profiler 段的工具缺陷已定案并修掉** —— `rg_run_cycles` 的「没动」是**假阴性**：实测机器人**真动了 25°** 而工具报 `moved_deg=0.0`（早场「run_program 说动了 25°、rg_run_cycles 说没动」的缺口）⇒ 根因是三个叠加：① 短程序窗口 < 轮询间隔（只看到 ABORTED ⇒ 2026-12-03「位移必须在 RUNNING 之后才累加」让位移恒 0）② 采样只覆盖 J1..J3（纯腕部轨迹恒判没动）③ 控制台死壳的**假回显**（`Ignoring RPC 256, connection already closed`＝命令根本没执行）被当成命令结果。已在 roboguide-mcp `8cc6784` 修掉（快照口径 + 6 轴采样 + 死壳回显降级 HTTP + 两工具共用起跑入口）；**实测复核**：`rg_run_cycles` 由「没动」变成 **「真的动了（1/1 圈）」**（`moved_deg=25.0`、`moved_by=snapshot(短程序…)`）；⚠ **真机下载段仍缺硬件** ⇒ **门仍未闭**（只剩这一段） |
| G1.5 | 差分管道可信 | B1 模式轨迹差分恒等于 0；不为 0 先修管道。**11-24 0 宣证成立**：`rgx golden selfcheck` 双判据（自差分+中点加密自差分）5/5 报告恰好零偏差；同程序双跑脏判据全部归因采集口径天花板（窗口截断+转移带相位，共线性取证），非管道偏差——详见 [g15-verdict.md](g15-verdict.md)。余下=采集器升级（≥20Hz/整窗）后复验严格 0，G1.4 前置 |
| G1.6 | .sv 解析对拍 | `rgx fmt svcheck` 对 kconvars 逐叶一致：sysmast/sysservo/sysspot/syspress 100%；sysvars ≥95%（当前 97.5% = 93360/95777，2026-12-05 实测订正——旧括注 97.7% 系算术陈旧；门槛 ≥95% 不变；余量见 docs/sv-format.md §4）；门禁一键复跑 |

## 门 2 · 可视化 + 碰撞 + 工具链（P2）

| # | 判据 | 度量 |
|---|---|---|
| G2.1 | 碰撞判对 | 20 组**表面**构造用例（含 1mm 间隙边界：0.999 撞 / 1.000 不撞 / 1.001 不撞）穷举模式 20/20；实时模式无漏报；**另 1 组（第 21 组）显式整体包含用例**：嵌套盒→`interference=Containment`、错位盒→`Surface`、远离→`None`；旧 `colliding_pairs_*` 表面口径在嵌套盒仍返回 0 对（语义不变）。`point_inside` 走 BVH 保守射线候选加速，与全量扫描的 N≥256 随机点逐点一致、大网格候选/耗时显著小于全量；BVH/网格三角形数错配 fail-closed（`BvhMeshMismatchHost`/`BvhMeshMismatch`，不 panic） |
| G2.2 | 可达性对拍 | 与 RG reach 检查 ≥100 随机点位，一致率 ≥98%，不一致项裁定归档。**2026-12-14：协议已冻结为 v1.0「可执行细则」**（`docs/c2-reach-protocol.md`）：采样四桶 + `random`≥100 点、**J 组合/姿态族必含清单**（§1.4）、两侧口径（rgx 四态词表 + RG `CHECK_EPOS` `status==0/≠0/无status`）、**一致率分子/分母字面定义**（§3.1）、**逐点三态**（命中/未命中/无信息，`EXCLUDED` 必带 `excluded_reason`）+ **失败分层**（通道/前提整批 → 样本/模型/边界单点，§3.0）⇒ **规则齐了、不用再设计**；**前置 4/5 已落地**（2026-12-14）：点集生成器 `rgx reach dataset`（四桶下限 + §1.4 七族 J 组合/四族姿态自检 + 冻结哈希 + 3 位小数，**生成期不预过滤**）、结果归集器 `rgx c2 report`（逐点三态 + 四类归因**无兜底**+ 三式一致率 + 过门五条 + 覆盖自检）；**只剩前置 3（读 `$MRR_GRP[1]` 限位）与现场跑一轮**。⚠ **门仍未闭**：无现场点集与两侧读数 ⇒ 不得声称已对拍 |
| G2.3 | 可视化达标 | 金标准集回放幽灵线与 RG 截图抽样 10 条对拍；50 万三角形 ≥30fps。**11-24 抽样启动**：协议 [g23-sampling.md](g23-sampling.md)（精确采样点 2×5 报告），我方 10 条出图就绪（`scripts/g23_shots.py`，`--track/--t` 定格），RG 侧截图待采集器专场。**2026-12-20：50 万三角形后半（issue #6）机器判据已成立**——测量器 `rgx-bench`（rgx-viz，feature `workbench` 隔离）+ **独立门禁 `rgx-bench-gate`**（零 Bevy⇒门禁快层不拉 Bevy；属慢层/独立门，**不进 11 门计数**）；口径真源 [g23-bench.md](g23-bench.md)（fps=稳态帧数÷实测时长、warmup 剔除、p50/p95/max、vsync 口径、**机型指纹必带**防两机两数）。**实测（两台机，指纹不同不可直接比）**：hp RTX A500 Laptop ~120fps（vsync 120Hz 封顶）/ 本机 RTX 4060 Laptop **209.85 / 215.98 / 216.42 fps（vsync Fifo）+ 449.56fps（--no-vsync Raw）**，500,000 tris 全 PASS，门限余量 6.4~15 倍。**边界**：WSL2 无 GPU（无 `/dev/dri`、无 NVIDIA Vulkan ICD、WSLg 未起）⇒ 门禁机上跑只得到「开不出窗口」⇒ 判 **SKIP（≠PASS）**，签收机用 `--require-gpu` 判 FAIL ⇒ 软件渲染数字不会写成 PASS |
| G2.4 | 工位互导 | 自研复建 R558LAB 子工位，位姿互导误差 ≤0.5mm / 0.1°。**2026-12-13（晚场）**：我方**自研场景帧表**落地（`rgx scene frames`：glTF 场景 → FANUC 帧表，`UF:` 命名 + 层级合成 + 刚体校验）、两层合并器（`rgx g24 merge`：布局层 ⇄ 控制器层，**先比后补**）、判定器（`rgx g24 interop`，三态 PASS/FAIL/**INCOMPLETE**，与 Python 独立实现逐帧对拍）；实测 `FEW_M7` 子工位（12 节点 3 层场景，**按物理重建、取整到 0.1mm/0.01°**）⇄ `.frw` 布局层 ⇄ `$MNUFRAME`：**7 帧全部可比**（12-13 早场只有 1 帧可比）、两层重叠 30 分量**逐位相同**、互导 **worst 0.0490mm / 0.0000° ⇒ PASS**（门 0.5mm/0.1°）、1mm 负控 FAIL。**门仍未闭**：门原文的「独立复建 R558LAB 子工位」缺**几何真源**（`.frw` 的 Fixtures/Parts 全空、`layout/*.layout` 无对象、R558LAB 本机那份连布局层帧表都没有）⇒ 本轮闭的是**工具链 + 换算链口径 + 三方对齐**，量到的是**重建残差**，不是 CAD 保真度（见 g24-scene-frames-2026-12-13.md §6） |
| G2.5 | 工具链可用 | 编辑器改金标准程序→控制器加载零错；批量检查对号 5/5 口径一致 |

## 门 3 · 运动学内核 + 节拍收敛（P3，终局）

| # | 判据 | 度量 |
|---|---|---|
| G3.1 | FK/IK 精度 | **① 1000 点对拍**：位置 ≤0.05mm、姿态 ≤0.01°（**独立点**，不得用拟合点自证）；**② IK 选解一致率 ≥95%**，按**等价类口径**（位姿分辨不出的关节组按和比）计，同时报出**严格口径**与**机器歧义上限**（支内最优解率）。**现状（2026-12-11 复跑，可复跑口径见行末）**：`rgx kin selrate --samples <kin_calib>/bulk330l_all.jsonl --model <M-900iB_330L-3d.def> --model-only --require-arrived` ⇒ **samples=1226 / 位置 1226/1226 / 姿态 1226/1226**，位置中位 **0.000118mm**、最差 **0.014257mm**，姿态中位 **0.00000895°**、最差 **0.000755°**（比判据 0.05mm / 0.01° 低 3 个数量级以上）。**⚠ 记录口径订正（2026-12-11 夜）**：11-30 记的「中位 0.000072 / 最差 0.03174mm、姿态 0.0000059 / 0.001151」在本机**已复现不出来**——把 `kin_calib/` 下 8 个 ≥80 行的采样集逐个跑过，没有一个给出 0.03174；所以先前写的「修后更紧」不成立（那是**换了数据集**，不是代码变好）。能给的证据是另一条：用**同一个文件**跑**修复前**的二进制（`1cd9b18` = `074159e^`）得到**逐位相同**的数字 ⇒ WPR 字母归位对残差**零影响**（它只动标签），红线没有变松也没有变紧。**历史（2026-11-30 傍晚，本机 330L）**：**① 闭合** —— 换**厂商 def 链**当运动学真源（等效模型在 J2∧J4∧J5 复合姿态上错到 0.67m，def 链 + **平行连杆（四杆）耦合** + **基座偏置**才是真运动学）⇒ **1226 个与拟合集零重叠的独立点**逐点过门 **1226/1226**（位置中位 0.000072mm、最差 0.03174mm；姿态中位 0.0000059°、最差 0.001151°）⇒ **零拟合参数**过门。**② 差 1.2 个点**：等价类 **1150/1226 = 93.8%**（严格口径 65.7%、支内最优 oracle 等价类误差中位 4.7e-06°）⇒ **IK 找得到真解**。**差距的归因（同日 21:00 逐行拆开、已定案）**：**1153 行只是 J4/J6 拆分不同（等价类口径已吸收）**，真正的 **76 行是「支翻转」**（肘部 J2/J3 换边 / 腕部翻转，`joint_err_equiv` ≈ 88°~180°）⇒ **要 U/D、T/B 字母才能分辨** ⇒ 本机 cfg 的 U/D、T/B **恒为 U/T** ⇒ **93.8% 是本机的数据上限、不是规则缺陷** ⇒ **② 改在字母会变的 280L 那侧跑**（那边同一口径已实测 **76/76 = 100%**）。**口径与证据**：等价类口径系 **11-29 owner 拍板**，严格口径与歧义上限**必须同时报出**（[handoff-2026-11-28.md](handoff-2026-11-28.md) §十四/§十九、[config.md](config.md) §4；战报见同文件 §二十五）。**② 已闭合（独立留出，2026-12-01）**：280L 侧用**分层留出**重跑——约定只用 train 拟合、一致率**只在未参与拟合的 test 上算**（判据脚本 `scripts/g31_2_holdout.sh`，可复跑）⇒ **train 44 / test 32**，test 上**等价类 32/32 = 100%**（`pass=true`）、严格口径 24/32 = 75.0%、机器歧义行 23。**稳健性**：再做 8 个独立随机切分（seed 0–7，train 41~43 / test 33~35）⇒ **8/8 全过门、每次都是 100%**。⇒ 这与原先的「76/76 样本内」是两件事：样本内只说明规则能背下训练集，**独立留出才说明约定泛化**；两者都做过了。**注**：G3.1② 的判据行原文只写「≥95%」、没有要求独立点（G3.1① 才要求），但同一批点拟合又验是同一个漏洞 ⇒ 本行按**更严口径**落卷。**T-03 已收（2026-12-12，需求 v30–v34；提交 `39336d2` / `113859d`）**：构型三字母已落成零参数结构判据——**F/N = 腕解支（`J5>0`）**、**U/D = def 四杆链 `elbow_angle_deg` 符号**、**T/B = `wrist_x_mm` 符号**（`rgx kin fk --json` 的 `geometry` 可读），真机 27 个姿态 **27/27**，边界探针 J3 25/26 与 71/72 实测翻转点 = 模型结构零；`rgx kin cfg` 直接产真 cfg（含 turn），`kin ik --config`/MCP 选支与报串走 `derive_with_model`（`G-90A` 与真机逐位一致）；12-12/12-13 真机探针已清零、关节软限位已入账。 |
| G3.2 | 轨迹精度 | 金标准集关节角 ≤0.1° / TCP ≤1mm（CNT 混合段单列误差带） |
| G3.3 | 节拍收敛 | 逐程序偏差 ≤7%（搬运类目标 ≤3%），连续 3 个语料集达标 |
| G3.4 | 语料横扫 | 118 台语料解析+FK 全通过，修复必附规则入横扫规则库 |
| G3.5 | 交付文档 | 判据表 + 误差带说明 + 已知偏差清单（选项矩阵/MEMO 边界） |

## 发版门禁（`scripts/gate_core.py` / `release-gate.ps1` / `gate.sh`）

发版/签收门禁 = **固定 6 门 + 语料 5 门 = 11 门**（`SKIP ≠ PASS`；跑 `--require-corpus` 时 SKIP 判 FAIL）。
固定 6 门：fmt / clippy / test / release build / artifact smoke / python budget。
语料 5 门：tpcheck / tpbytes / crosscheck / golden selfcheck / **compat 假拒收回归**。
另在固定 6 门后追加**离线脚本测试组**（`gate_core.py::OFFLINE_SCRIPTS`，18 个纯离线
`scripts/test_*.py`；逐脚本打印输出与 PASS/FAIL/SKIP，任一 FAIL ⇒ 门禁 FAIL；
**不计入原 11 门计数**，原 6+5 口径/判据不变）。需语料+运动租约的
`test_extraction_parity.py` 不在本组（无租约明确 SKIP，不自动申请/释放租约）；
完整清单与「发版必跑/开发自测/需控制器 SKIP」分类见 [agent-sop.md](agent-sop.md) §4.1。

### 语料 5 项只读预检（2027-01-02 任务 P2，不替代正式门）

正式 11 门口径不变；为在缺语料机器或 `hp-71` 语料恢复后先做只读就绪检查，新增
`scripts/corpus_precheck.py`（只读、不跑 `rgx`、不伪造数据）：

```bash
RGX_CORPUS_DIR=/path/to/corpus python3 scripts/corpus_precheck.py
# 或：python3 scripts/corpus_precheck.py --corpus-dir /path/to/corpus
```

逐项检查发布清单 5 项：`tpcheck_corpus.jsonl`（`tpcheck`/`tpbytes` 共用，非空合法 JSONL 对象行）、
`ls_pairs_rg_all.jsonl`（`crosscheck` 同上）、`golden/`（至少一个非空 `.json` 报告）、
`compat_scan/`（递归至少一个 `.ls`/`.LS`）、`compat_scan_baseline.json`（非空合法 JSON 且
`schema="rgx/compat-baseline/v0.1"`、`scan_root` 非空、`files` 非空对象）。路径口径与
`gate_core.py` 一致：`RGX_CORPUS_DIR` 优先（默认 `D:\roboguide-rust-data`），
`RGX_COMPAT_SCAN_DIR`/`RGX_COMPAT_BASELINE` 可覆盖兼容项。退出码：5/5 齐备且结构通过 →
`PASS (corpus precheck)` **0**；语料根未提供/不存在/为空 → `SKIP (corpus precheck)` **3**
（列出全部 5 项缺失，绝不 PASS）；根是文件/缺任一项/空文件/坏目录/结构不完整 → `FAIL` **1**；
用法/环境错 → **2**。本预检只做缺项与结构就绪检查，**不等于 11/11**，也不改变正式门判据；
最终签收仍须在最终发布 commit 上跑 `gate_core.py --require-corpus`
（`RELEASE GATE PASSED - ok to ship (11/11 gates)`）。正/负控测试：
`crates/rgx-cli/tests/corpus_precheck.rs`（完整合成正控/缺根空根 SKIP/逐项缺失/空/坏目录/坏 JSONL/非对象行/
坏 baseline/类型不符均非 0 不假绿）。

### compat 真机语料假拒收回归门（issue #275 P1 下半程，2026-12-24）

**判据**：对 `RGX_CORPUS_DIR` 下的真机 `.ls` 跑 `rgx compat scan <dir> --baseline <baseline.json> --json`，由 Rust 侧逐份比对登记基线；
**基线 `loadable=true` 的文件现在变成 `loadable=false`（新增拒收）> 0 即 exit 1 / 门 FAIL**。这补的是 #275 的空档：
v0.2.1 的 `prog_name_underscore` 把 796 份真实产线 `.ls` 判成不可装载，而旧 10 门门禁全绿——因为没有任何一门碰 `rg_compat` 的 loadable 面。

- **判据唯一实现**：装载判定只由 `rgx_fmt` 的 `rg_compat_bytes_named` 给；基线对比由 Rust `rgx compat scan --baseline` 给（`crates/rgx-cli/src/compat.rs`），`gate_core.py` 只编排/呈现，不重复实现比对逻辑。
- **CLI 契约**：`rgx compat scan <dir|file> [--baseline <json>] [--json]`。带 `--baseline` 时退出码 `0`=无新增拒收（基线已有的拒收不判 1）、`1`=有新增拒收或全缺失、`2`=用法/读文件/基线非法/空扫描（无结论）；`--json` 顶层追加 `baseline_diff{baseline,ok,all_missing,baseline_files,added,missing,new_rejects,resolved_rejects,changed,summary}`（`new_rejects` 逐项带 `path/program/codes`）。
- **基线 schema**：`rgx/compat-baseline/v0.1`（`schema`/`scan_root`/`loadable`/`not_loadable`/`files{相对路径:{loadable,codes}}`）；schema 不符、`scan_root` 空、`files` 空、计数不符 ⇒ exit 2（不假绿）；部分缺失可容忍并记账，**全缺失判 FAIL**（判据自己失灵）。
- **语料/基线位置**：默认 `<RGX_CORPUS_DIR>/compat_scan`（扫目录）与 `<RGX_CORPUS_DIR>/compat_scan_baseline.json`（基线）；可用 `RGX_COMPAT_SCAN_DIR` / `RGX_COMPAT_BASELINE` 覆盖。语料或基线缺 ⇒ **SKIP（≠PASS）**；`--require-corpus` 时判 FAIL。
- **基线生成**：`python scripts/gate_core.py --write-compat-baseline <out.json>`（对同一扫描根跑一遍 `rgx compat scan` 落盘；键为相对扫描根的路径，跨机可复跑）。
- **正/负控回归测试**：`scripts/test_gate_compat.py`（离线，假 `rgx` 注入，覆盖正控/负控/红后恢复绿/全缺失/坏 JSON/缺 baseline_diff/SKIP 语义）+ `crates/rgx-cli/tests/compat_cli.rs`（真二进制跑 `--baseline` 红→恢复绿、坏基线 exit 2、部分缺失/新增文件记账）。

### Python 债务预算门的固定余量口径（issue #265，2026-12-24 提出 / 2027-01-02 落定）

ADR-005 的预算门是 **绝对行数预算**：`py_prod`（`scripts/*.py` 非 `test_*` 行数）不得超过 `docs/python-debt-budget.json` 的 `budget.lines`。
现行口径为**固定余量（+3%，issue #265 Lead 裁定）**：

- **`budget.lines = ceil(实测 py_prod × 1.03)`**（+3% 向上取整）——预算公式、日期与每次登记来源写在 `docs/python-debt-budget.json` 的 `metric.fixed_margin_policy` 与 `budget.note`。
- 门禁判据**仍是** `py_prod > budget.lines ⇒ FAIL`；`py_prod ≤ budget.lines`（含预算内 +3% 余量）⇒ **PASS**（`gate_core.py` 打印 `headroom=N lines`；`preflight.sh` ⑥ 同样报 ✓ 余量）。
- ⇒ **任何给 `scripts/*.py`（非 `test_*`）新增/删除行数的改动，必须在同一提交里按同一公式重算 `budget.lines`**（用实测 `py_prod`，不是把 budget 同步成实测、否则会把 +3% 余量吃掉）并写清来源；超预算会直接转红。
- **为什么留固定余量**：零余量口径下任何一行非空新增都必红（issue #265 现象 `py_prod=14292 budget=14292`）；+3% 向上取整兜住零散小改，同时预算仍随实测滚动、每次变更都须重新登记归类。
- **正/负控自检**：`scripts/test_gate_python_budget.py`（离线，进发版离线测试组）覆盖 `py_prod < / == / > budget`、`test_*.py` 不计入、预算表缺失/坏 JSON、真仓按 `ceil(py_prod*1.03)` 登记且有余量。
- **当前登记**：`py_prod = 14855`，`budget.lines = ceil(14855 × 1.03) = 15301`（余量 446 行；2027-01-02 任务 P2 新增 `scripts/corpus_precheck.py` 256 行后按同一公式重算；此前 #265 登记 14599/15037 及离线组 17→18 不变）。

## Kill / 降级判据

见 [plan.md](plan.md) 末节：任一触发退回 B1 形态。

---

## 机型冒烟门（`scripts/model_smoke.sh`，2026-12-08 加）

**用户拍板**（2026-12-08）：「165F 不适配可以接受；但 **210F、280、270、360、400L** 这些常见机型
要保证能用、能仿真、能运动。」

⇒ 把它做成可复跑的 PASS/FAIL 表，而不是某次会话里手敲一遍就算数：

```bash
RGX_ROBOT_LIB="C:/ProgramData/FANUC/ROBOGUIDE/Robot Library" bash scripts/model_smoke.sh
bash scripts/model_smoke.sh --all      # 扫全部可解析机型
bash scripts/model_smoke.sh --sim      # 再加「能仿真」半场（2026-12-10 加）
```

退出码：`0` 全过 / `1` 有 FAIL / `2` 用法或环境错（非法参数、缺二进制、缺 `RGX_ROBOT_LIB`）。
不带 `--sim` 时表格与 2026-12-08 版**逐字节相同**（不多跑任何东西）。

每机型四条判据（任一失败即 FAIL）：**FK** 出 tcp / **IK** 至少 1 解 / **可达** `reachable` /
**运动** `kin traj` 出采样。默认机型表就是用户点名的那批（加 `M-900iB_330L` 对照）。

**实测（2026-12-08，本机 Robot Library 157 个模型）**：默认 7 个机型 **7/7 PASS**
（`R2000iC_210F`、`R2000iC_270F`、`R2000iC_270R`、`M-900iB_280`、`M-900iB_360`、
`M-900iB_400L`、`M-900iB_330L`）。

**全库扫（2026-12-09 复跑，156 个可解析 def）**：`--all` 结果 **pass=118 / fail=0 / skip=38**（12-08 首测 `116/2/38`；两处失败先后由 `a1fedbe`（`P350iA_45` 自闭合 `<UnitLink/>`）与 `e6a6b56`（`P-700iA-15P` 多变体选择）清掉）。

- **真失败 0 个（6 轴全部 PASS）**：
  - ~~`P-700iA-15P`~~ **已修（2026-12-09，`e6a6b56`）**：原先记的「只有 `<DhParameter>`、缺 `<UnitLink>`，
    需要 DH 参数化分支」**是错误归因**——该 def 有 5 个 `<RobotCadFile>`，前 4 个只带
    `<DhParameter KinematicCode="181/182"/>` 标记，第 5 个才有 8 个 `<UnitLink>`。解析改为取
    **第一个能建出串联关节链的变体**，`kin models` 输出 `variant=<Name> (k/n)`。
    ⚠ 只建模了这一个变体，其余 4 个未建模未验；
  - ~~`P350iA_45`~~ **已修（2026-12-09，`a1fedbe`）**：原先记的「IK 收敛边界（best 残差 4.4e-4 mm）」
    归因**是错的**——真因是该 def 第一节写成自闭合 `<UnitLink ... />`，旧解析器往后找第一个
    `</UnitLink>` 时把它与 Axis1 的闭合成对，`LinkBase` 拿走 Axis1 的 `ToZero`、Axis1 消失
    （`joint_count()` 按最大轴号算仍是 6 ⇒ 不报错，但 FK 实际少一个自由度，一般位姿真够不着）。
    修后 `kin ik` 出 4 解、best `pos_err = 1.5e-7 mm`；**IK 求解器与容差一字未改**。
    附带订正：「单边前向差分 `h=0.01°` 截断误差是暗雷」在本机型上**被实测证伪**（前向/中心差分与
    自适应 LM 三种实现都停在 4.45e-4 mm）——该隐患仍无实测证据，不写成已修复。
- **38 个 SKIP 不是 PASS**：3/4/5/7/8 轴机型不适用「6 轴 FK/IK/可达/运动」四条判据，
  脚本按 `joints=N` 显式报 `SKIP(non-6axis:N)`。
- **3D 抽查（用户点名四款）**：`rgx-studio-selftest` 对 `R2000iC_210F` / `M-900iB_280` /
  `M-900iB_360` / `M-900iB_400L` 均 **14 PASS / 0 FAIL**（现行 14 步口径；该抽查首测
  2026-12-08/09 时为 9 步版 selftest 的历史快照，当时 9 步全部通过）。
  ⚠ `M-900iB_400L` 用仓内 `moves_synth.json` **会 FAIL**——那套夹具是给 ~0.9 m 级小机造的，
  400L 是 2.9 m 级，点落在近基座不可达区；换 400L 可达轨迹后 14/14 PASS。
  ⇒ **一套夹具通吃所有机型不成立**，扩机型时要按机型生成可达轨迹。

⚠ 边界：这条门证的是**运动学层**（FK/IK/可达/轨迹采样）+ 无头 3D 变换链，不等于：
厂商 CAD 外形/碰撞与真机一致（studio 的连杆是程序生成占位棱柱）、Bevy 窗口层已在真显示器验证
（WSL 受 ALSA 限制）、FK 已与 ROBOGUIDE 校准（issue #2 S4）。

### `--sim`：把「能仿真」半场并入冒烟门（2026-12-10）

`[docs/next-round-plan.md](next-round-plan.md)` §2.1 的 **S6–S11** 由「工具已存在、待接入冒烟」改为
**已接入**：每机型额外两条判据（任一失败即该机型 FAIL、整表 exit 1）：

| 判据 | 命令 | 过门条件 |
|---|---|---|
| ⑤ 无头 3D（S6–S10） | `rgx-studio-selftest --def <库>/<m>-3d.def --fixtures <临时目录> --rgx <rgx>` | **14 PASS / 0 FAIL**（14 步；NOTE 不算失败） |
| ⑥ `.rrd` 导出（S11） | `rgx-replay <临时>.rrd tests/fixtures/golden_synth.json` | 退出码 `0` 且字节 `> 0` |

**实测（2026-12-10，本机 Robot Library）**：默认 7 机型 `--sim` **7/7 PASS**，逐机型
`SIM=13/13`、`.rrd` 29.8–29.9 KB（`R2000iC_210F/270F/270R`、`M-900iB_280/360/400L/330L`）。

- ⑤ 的轨迹程序由脚本在临时目录**现生成一份纯 J 段**程序（按构造对任何 6 轴机型可达），不走仓内
  `moves_synth.json`——那份是给 ~0.9 m 级小机造的笛卡尔夹具，2.9 m 级的 `M-900iB_400L` 目标点落在
  近基座不可达区（IK 残差 1977 mm）⇒ 原 9 步版 selftest 会挂（历史快照）；这不是 3D 链的缺陷，
  现行 14 步版已按「换可达轨迹」处理。
- ⑥ 的 `.rrd` 已不再只有关节空间占位线：`/traj/{label}/tcp_space` + `tcp_cursor` 由
  `rgx_kin::fk::forward` 逐 sample 算出（`6a9a96a`）；`.rrd` 是不可解码的二进制，内容判据放在
  `crates/rgx-viz` 的纯函数单测（与 `fk::forward` 差 < 0.01 mm），实体路径可在字节流里比对。

⚠ **无头口径**（不许拿这条冒充真显示器验过）：⑤ 是软光栅 + 无窗口业务链，**不等于**真窗口画对了
（`next-round-plan.md` §2.2 的 V1–V4：Swapchain、相机/深度、高 DPI 中文、视觉连续性）；⑥ 只证写出
合法 `.rrd`，**不等于** Rerun Viewer 真打开能渲染（V5）。
