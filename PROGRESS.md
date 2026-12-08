# PROGRESS — rgx（roboguide-rust）

> 进度记忆单一真相源，由 **progress-memory 外挂**（`.agents/skills/progress-memory-1.0.0/`）维护。
> 约定：**会话启动读本文件恢复进度；会话收尾用 `scripts/progress_memory.py checkpoint` 追加时间线。**

## 当前任务

- **任务**: rgx（roboguide-rust）—— FANUC OLP 内核重构；本阶段 **Windows 主力版 + 与 RG 对拍**
  （requirements **v14**；Mac 发版暂缓 v8）
- **进度（2026-12-08 夜场收口）**：
  - **装载器规则 1–10**：工位 UD1 全量 **99 份真实 `.ls` 逐份对拍 ⇒ tp=50 / tn=49 / 假接受 0 / 假拒收 0**
    （一次性快照，纪律见 requirements v12）；
  - **C1 后半场工具**：`rgx diff-rg`（`fields`/`gaps` 两层、五态含 `coarse`、退出码 0/1/2/3）
    + `docs/rg-diff-protocol.md` + `check --json` 的 `context` 指纹；
  - **C2 RG 真值已采**：165F 160 点（`status==0` 28 点）存档 `D:\roboguide-rust-data\rg-probes\2026-12-08\c2\`；
    **用户拍板 165F 不适配可接受** ⇒ 对拍暂停，待换常见机型；
  - **机型冒烟门** `scripts/model_smoke.sh`：全库 156 def ⇒ **pass=116 / fail=2 / skip=38**；
    点名四款 210F/280/360/400L 四判据 + 3D 无头自检均 9/9。
- **C1 现状**: **未闭合**（碰撞两项无非 GUI 取数路径），`fully_compared` 恒 `false`、退出码 `3`；**不得写成已验**
- **下一步（`docs/next-round-plan.md`）**：
  - **P0（≤1h，无阻塞，第一刀）** 修 `P350iA_45` 假不可达：`crates/rgx-kin/src/ik.rs` 单边前向差分雅可比
    （`h=0.01°` + 固定阻尼）把 0.44 µm 卡在 1e-4 mm 容差外 ⇒ 误判不可达。**不许放宽容差**；
    过门 = 330L/280L 零退化 + 全库变 `117/1/38`；
  - **P1（2–4h）** 「能仿真」无头半场：`model_smoke.sh --sim` 接 `studio-selftest`、Bevy 关 `audio`、
    `rgx-replay` 接 FK 出真实 TCP；
  - **P2/P3** 换常见机型重启 C2 ≥100 点对拍（需工位）/ Windows 真屏验窗口（需真显示器）；
  - **P4 延后** `P-700iA-15P` 的 DH-only def、C3/C6（需 Profiler）。
- **卡点**: GitHub Actions 因账户账单 **job 未启动**（非代码失败）⇒ 验收以本地门禁为准；
  真屏窗口与常见机型 C2 需外部条件。
- **工位状态**: `M4_R558_TEST` 的 `$RMT_MASTER=2`（已复原）、`$KAREL_ENB=1`（按用户指示保留）。
- **上次更新**: 2026-12-08 夜场（续崩溃会话的收口）
- **交接文档**: `docs/handoff-2026-12-08.md`（含「夜场收口」节）+ `docs/next-round-plan.md`

## 里程碑

### 已完成 ✅

- ✅ G1.1/G1.2 格式层（1162 对 .ls、527 个 .tp 对拍零丢失）
- ✅ G2.1 碰撞判对 20/20（自研窄相）
- ✅ **G3.1① FK 精度**：def 链零拟合参数，1226 个独立点 **1226/1226** 过门
- ✅ **G3.1② 选解一致率**：**独立留出** train 44 拟合 → test 32 验，**32/32 = 100%**（8/8 切分稳定）
- ✅ 多机型泛化门：**117/156** 零位 FK 通过、0 未归类失败（基线脚本 `scripts/def_coverage_gate.sh`）
- ✅ ADR-005 减债三轮：`config_fit` / `gen_bulk_poses` / `fit_equiv_model` 下沉 Rust；
  Python 占比 29.3% → **22.1%**；仓内 COM 入口 59 → **1**
- ✅ **ADR-005 裁定（2026-12-01）**：不开豁免 ⇒ 改「绝对行数预算 + 归类登记」
  （`docs/python-debt-budget.json`：`py_prod` 8513 ≤ 预算；每个 product `.py` 必须登记；
  `duplicate` 必须写 `repaid_by`）。比例降级为记录：py_all/rs 25.0%、py_prod/rs 22.3%
- ✅ ADR-004 条款②落地：`ik::SingularFace` 奇异面分类
- ✅ **ADR-004 条款①落地**：`rgx-geom/parry_backend.rs` + `--features parry-backend`
  —— 只补「分离时连续最小距离」；**TriMesh×TriMesh 拿不到穿透深度**
  （单列 `OverlappingNoDepth`，不给 0.0）；G2.1 20/20 两配置下都走自研

### 待办

> 逐条判据与"卡在谁"在 [`docs/pending-todos.md`](docs/pending-todos.md)（2026-12-01 复核过一遍）。

- [x] **T-01（P1）采集链动态对拍 + `CURPOS.DG` 原子性** —— ✅ **12-02 两线各做一遍并合流**：6/6 到位、
      COM vs mcp 关节差 ≤2.7e-4°/位置差 ≤0.0049mm/cfg 一致、**CURPOS.DG 原子**（worst 0.0047mm）
- [x] **T-07（P2）330L 复核 J4 修复**：✅ **12-02 两线合流收口** —— 根因 = 单轴族「零位」判据按角度而非按位移
      ⇒ 修后 worst **0.014177mm**（超门行 0/1283）；结构侧（hp）= 与 def 链等价、差恒定 10mm 工具偏置 ⇒ 非结构性
- [ ] **T-06（P2，依赖数据）本地等效模型重拟** —— ⚠ 实测**本机做不了**：76 点集缺零位与 J5 单轴族；
      要么补采样（控制器时段），要么等 hp 重拟
- [x] **T-08（P3）`branch_flip_rows`（def 链）来源** —— ✅ **12-02 两线合流**：不是阈值 ⇒ 是 **P=±90° 万向锁**
      （65/1226 到位 · 85/1283 全量，**必须带分母**；「70」是陈旧数字）⇒ **不得收紧阈值**
- [x] **T-12（P3）`pair`/`bulk` 各 5 条原始行** —— ✅ **hp 侧 12-01 已收**（数据就在采集机，无需再送 5+5；原误编 T-02，2026-12-02 改号防撞）
- [x] **T-04 ADR-004③** —— ✅ **12-02 正式收在 34/39**：剩 5 根（`CTVI`/`CRY`/`RAMPTO`/`UPDET_OFS`/`SIGNAL`）
      **不发明形态**、不注册（逐根成色见 `docs/pending-todos.md` T-04 节；登记在 `crates/rgx-fmt/src/coverage.rs`）
- [x] **T-05 凸包穿透深度** —— ✅ **12-02 已关闭（不实现）**：深度非门 + 真实连杆网格不存在 + 误差单向
      ⇒ 保持 `OverlappingNoDepth`（适用边界与失效条件见 `docs/error-bands.md` D10）
- [ ] T-03 构型字母真机语义（需真机手册/样本）
- [ ] `kin_calib_sample.py` 迁移 roboguide-mcp（**已知违例**）：
      ✅ 覆盖确认（`docs/six-pitfalls-coverage.md`）✅ 分层（`123fd32`）
      ✅ mcp 侧 cfg 通道 + 机型身份（`a4d0a62`）✅ `McpChannel` 读半边对拍（`cbce352`）
      ⏳ **只剩 T-01 的动态对拍** + 搬迁时机待主人定

## 关键状态快照（2026-12-01）

- **2026-12-01 并发闸门落地**：`calib_channel.run()/abort()`（COM + mcp）先要**运动租约**，
  拿不到抛 `LeaseDenied`（实测：伪造他人 motion 租约后 **`win32com` 全程未导入** ⇒ 连 COM 都没建）；
  `preflight` ⑪ 打印租约三态；CI 跑 `test_channel_lease.py`（8 条，闸门换 no-op ⇒ 5 红）。
  **读可并行**实测：COM + mcp 并行读同一姿态，关节差 1.2e-5°、cfg 一致。
  `RGX_LEASE=off` 可显式退出；规则见 `docs/agent-sop.md` §3.1/§3.1.1。

- **2026-12-01 改判二（`ff34751`）**：490mm **不是**适用域外，是 `forward()` 的 **J4 链 bug**
  （J3≠0∧J4≠0∧J5≠0 时 J5 转轴中心被甩飞 490.6mm、姿态全对）。修后 490.575→**0.022mm**、
  超差行 49→0、全量 196 过门。⇒ `Domain` 保留为**分账工具**（不再是 490mm 的解释）；
  新增待办 T-06（本地 `model_*.json` 按新 J4 重拟，否则像新 bug）。
- **2026-12-01 pair/bulk 已实施 + 一条改判**：`pair` 的 180° 经 hp 线实测（四组合地形表）
  判为 **`search_signs` 选择伪影**（`6f27762` 改门归一比较），**不是**表示分支
  ⇒ 我实现的 `branch_alias/branch_flip` 降级为**诊断计数**（不是修法）；bulk 域分账照旧。
- **2026-12-01 pair/bulk 实施细节**（按 decision-queue 的建议口径）：
  `pose::{canonical_wpr, is_wpr_branch_alias}`（矩阵一致 + 分量差双条件，真误差不许被归一化）
  + `efit` 的 `branch_alias_rows` + `equiv::Domain/DomainVerdict` + `selrate` 分账
  （`out_of_domain_rows` / `branch_flip_rows` / `domain_defined`，域外不进 model_ok 分母）。
  实测：G3.1① **1226/1226**（branch_flip 70、域未定义）、G3.1② **32/32**、golden selfcheck OK、
  泛化门 117/0、**313 passed**。未做：`gen poses --limits`（等 hp 的包络）、真 5+5 样本。

- **2026-12-01 待裁决清单 + 协同模式**：`docs/decision-queue.md`（D-001 pair 180° 翻转 =
  表示分支；D-002 bulk 深 J3 490mm = 适用域外；每条＝影响面/建议口径/裁决后动作/若否决/
  证据升级）。`docs/agent-sop.md` §12 新写 group/协同模式（三种形态、文件所有权表、
  六条可核对契约、启动清单、何时别开组、三个提效指标）。已同步 mcp 仓与 issue #2。

- **2026-12-01 复核跨仓回执**：对方写的 mcp `ec7ee78`（argtypes 地雷修复）**在远端不存在**
  （`git cat-file -t` ⇒ Not a valid object name），main 上地雷仍在 ⇒ 本仓落等价修复（mcp `96a1cb8`）
  + 4 条回归（反向验证过）。新增纪律：**回执里的 SHA 必须能 cat-file 验到**。
- **2026-12-01 ④ 裁决（pair 180° / bulk 490mm）**：①pair = **表示分支**（不算模型误差，
  进 fit 前规范化并报 `branch_flip_rows`）；②bulk 深 J3 = **适用域外**（`domain=out`，
  排除出 `model_ok` 分母，单报 `out_of_domain_rows`）。**三件事必须分开**：控制器拒动（执行侧）/
  模型域外（模型侧）/ 表示分支（数据侧）。门没松（0.05mm / 0.01° / 95%）。
  ⚠ 实现待数据：对方的 `bulk_g13x_*` 与 `model_g13x_1201.json` 不在本机。

- **2026-12-01 采集链 ②③**：mcp 侧落地 `a4d0a62` ——
  **坑 6 改判：cfg 不是通道缺口**（`/MD/CURPOS.DG` 一次给 6 关节 + `CFG: F U T, 0, 0, 0`
  + 坐标系号；RPC 8 个候选仍全 `0x100007`）；坑 5 补完（`robot_identity` 三态对账）。
  **跨仓接口口径**：关节角走 RPC（高精度 ~1e-6，**单位实测是弧度**）、cfg/坐标系走 CURPOS.DG
  （两位小数 ⇒ 0.01° × 2100mm ≈ 0.37mm，**不能当 FK 输入**）。
  静态双通道对拍：关节差 **1.7e-6°**、cfg 一致、位置在报表精度内。
  顺带修掉 mcp 两个**静默错**（`$CURRENT_ANG` 被当度报、`$MCH_POS_*` 全 0 被当原点位姿）。
- **2026-12-01 preflight 假绿（第五处）**：worktree 的 `.git` 存 Windows 绝对路径 ⇒
  WSL 的 git 全 fatal ⇒ ③ 报「✓ 工作区干净」。已加探针（GIT_OK=0 时一律报「无法判定」）
  + 3 条回归（反向验证：旧版 2/13 红）。

- **2026-12-01 横扫（三）· 全仓**：`selrate_local330l*.sh` 三个**判据脚本退出码恒 0**
  （都以 `echo "EXIT=$?"` 结尾 + 写死的构建路径早已不存在）⇒ 修成探测路径 + 原样传码；
  顺带查出其中两个的**口径已被取代**（`selrate_local330l.sh` 用等效模型、`_ik.sh` 在
  330L 上算 ② ），已加「跑出非 0 是预期」头注。回归第 6 节用「假 rgx `exit 7`」验证传码。
  ⚠ 该回归第一版是**假的**（用不存在路径只能测到守卫，测不到尾部）—— 反向验证时才发现。
  门禁脚本（def_coverage / g31 / release-gate.ps1）均无假绿；G3.1① **1226/1226 复验通过**。
- **2026-12-01 上下文健康度：不健康，本轮后停手**。本会话 24 笔提交里只有 2 笔动
  `crates/`（产品占比 8%），最近 3 轮无产品代码；且**同一类自伤错误出现 5 次**
  （2 次把文件写成 CRLF、3 次字符串/锚点替换出错）。下一棒见 handoff §二十二.7，
  **留给新会话**。
- **2026-12-01 横扫（二）**：`preflight` 逐项按「依据何时失去信息量」重审，
  又修 **3 处假绿**（⑥ 数文件而非调用点 / ⑨ 的 base_hint 未校验 / g31 的 n==0）
  + **1 处环境级**（脚本被写成 CRLF：git-bash 能跑、WSL 不能，**CI 看不见**）。
  新增 `scripts/test_preflight_false_green.py`（8 条判据，进 CI）；
  在**干净浅克隆**里验证 8/8（浅克隆还暴露了测试自身的两个缺陷，已修）。
- **2026-12-01 结构投资单列 → 同日裁定**：采集链拆两层使 Python **22.1% → 22.5%**
  （kin_calib 1743→1604 −139、`calib_channel` +375、两个测试 +635，合计 **+871**；
  不含测试净代码 **+236**）。性质 = 搬迁前置的结构投资，**不是** Python 重复实现 Rust 能力
  （与 ADR-005 针对的问题不同类）。**基线 / ADR-005 原文 / preflight 口径一字未改**，
  报红就让红。**同日裁定：不开豁免，改「预算 + 归类」**（见 ADR-005 裁定节）。
  台账：`docs/structural-investment-ledger.md`（单列，不改 ADR-005 原文）
  支撑"不是减债"的是两条判据（不是声明）：76 点对拍逐位不变 + 编排职责 1170→1162。
- **2026-12-01 复核**：`cargo test --workspace` **303 passed**（基线 282 + PR 轮 +9 + 帧表轮 +12）；
  fmt + clippy `-D warnings` 全绿
- **2026-12-01**：`$PR[n]` 收端落地 —— `rgx-fmt::va`（零依赖）+ `--pr-table`；
  真实程序 `PICK_MP01F.LS` 上 `unresolved` 2→1（只剩 `P[6]` 真不可达）、可达性分母 13→14
- **2026-12-01**：帧表收端落地 —— `rgx-cli/src/frames.rs` + `--frames`。
  **语义用控制器 A/B 实测定案**（`X:100`/`W:90`/`P:90`/`R:90` 四组）：
  `位姿_用户系 = UF⁻¹ ∘ 位姿_基座系`，且 `.va` 块的 `W:`/`R:` 前缀名**与轴序相反**
- **2026-12-01 复核**：G3.1① 真数据 **1226/1226**（def 链，`kin selrate --model-only`）；
  G3.1② 独立留出 **32/32**
- **2026-12-01 复核**：泛化门 **117 通过 / 38 按轴数拒绝 / 1 结构缺失 / 0 未归类失败**
- **2026-12-01 复核**：`scripts/*.py` 7709 行 vs `crates/*.rs` 27650 行（**21.8%**）；
  COM 入口 = 1（`scripts/rgx_com.py`）
- ⚠ ~~真金标准 `D:\roboguide-rust-data\golden` 本机不存在~~ **2026-12-05 复测已更正**：
  `golden/` **在本机**（5 份报告：RGXMOVE__HandlingPRO1_r1 + RGXMOVE2 r1/r2 + RGXMOVE4 r1/r2），
  `rgx golden selfcheck D:\roboguide-rust-data\golden` = **reports=5 ok=5 SELFCHECK OK**。
  （12-01 当时的「本机不存在」是过时陈述；「真金标准差分」的采集器升级复验仍待 ≥20Hz/整窗。）

## 关键文件与备份

- 数据真源（**永不入库**）：`D:\roboguide-rust-data\`
  - `kin_calib/`：330L 1226 点到位集、280L 76 点、等效模型 JSON
  - `workcells_backup/`：ROBOGUIDE 工位备份与真产线 `.LS`
- 机器人库（厂商数据，不入库）：`C:\ProgramData\FANUC\ROBOGUIDE\Robot Library\`（156 个 def）
- 构建缓存：`CARGO_TARGET_DIR=/mnt/d/rgx-target`（**C 盘紧张，别建在仓内**）

## 恢复指引（快速回到工作状态）

```bash
# ① 开工自检（SOP §1 + AGENTS.md 三条记忆约定，可执行）
bash scripts/preflight.sh

# ② 两道真数据门（改 rgx-kin 后必跑）
RGX_BIN=/mnt/d/rgx-target/debug/rgx bash scripts/def_coverage_gate.sh   # 泛化门 117
RGX_BIN=/mnt/d/rgx-target/debug/rgx bash scripts/g31_2_holdout.sh        # G3.1② 独立留出

# ③ 全量门禁
cd /mnt/c/Users/Eric\ Jia/roboguide-rust
export CARGO_TARGET_DIR=/mnt/d/rgx-target
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings   && cargo test --workspace

# ④ 收尾
bash scripts/preflight.sh --closing
python3 "C:/Users/Eric Jia/scripts/progress_memory.py" checkpoint -m "<一行摘要>"
```

## 环境与坑（踩过的，必读）

- **Rust 工具链只在 WSL**（Windows 侧没有 cargo）⇒ 跨 shell 传参会被吃掉，
  命令一律写进脚本文件再跑，别用 `$VAR` 穿过两层 shell
- **WSL 的 git 会误报 133 个文件"已修改"**（纯 CRLF↔LF）⇒ 已在 2026-12-01 加
  `.gitattributes`（`* text=auto eol=lf`）固定为 LF；`preflight.sh` 已按此口检验
- **`cargo build` 别用仓内 `target/`**：一次全量构建 4.3G，C 盘曾因此只剩 3G
  ⇒ 用 `CARGO_TARGET_DIR=/mnt/d/rgx-target`
- **假失败与假通过一样危险**：`#[ignore]` 的真源测试若断言写错，会长期报假失败
  ⇒ 那道门等于一直空转（2026-12-01 修了两条 zero-pose 断言，全库失败 114 → 1）

## 进度时间线
- 2026-12-02 16:00: **T-04 裁定落卷**（主人电话）：`CTVI` **永不注册**（幻影）+ **收在 34/39（终值）**；
  ADR-004③ 与条款表补裁定句、pending-todos 摘牌、台账加裁定头 ⇒ 零代码/零测试/零门禁影响。
  **T-11 第 2 件前置确认（只读）**：无人在占（services.txt 停在引导时刻、logfile 静默 15h）、租约 free、
  COM 可连、静止连读 5 次关节与笛卡尔**逐位相同**、FK(330L.def) 与控制器自报 XYZ 一致 ⇒ 确认是 330L 工位；
  结论「同刻性只在运动/落位时可见」⇒ 必须占运动窗口（协议已写进 pending-todos，等时段）。
  顺带修真 bug：`rgx_com.kcl()` 调不存在的 `r.Execute`（`require_identity` 一直坏）→ `r.KCL(cmd, timeout)`
  + 离线回归 `test_rgx_com_kcl.py`（进 CI，反向验证过）；另一层 KCL 串被本 VRC 拒 ⇒ 记未修不猜。
- 2026-12-02 16:10: **T-04 剩余 5 根立台账** `docs/t04-remaining-five.md`（只写不练）：
  五根成色（`CTVI` 幻影 / `CRY` 终止位要另一套契约 / `SIGNAL` 会扩大对拍面 / `RAMPTO`+`UPDET_OFS` 无 example）、
  「收在 34/39」**零代码/零测试/零门禁**影响（只需三处文字同步）、逐根最小改法与风险、本机无语料的测量命令。
  ⇒ **裁定权在主人**，pending-todos 已挂「T-04 余量」一行。
- 2026-12-02 15:20: **T-11 第 1 件已收** —— `Sample` 保留教点+回读两路，`FitOutcome` 报 `arrival_gap_rows / max_deg / target_labelled_rows`；`efit` 报告行 + 诊断表 Δj 列，`selrate` JSON 三字段 + 文本行；老文件打「判定不了」而非 `0/N`。
  实测 330L：**15 / 1226 行、max Δj 0.00093°**，拟合数字逐位未变；workspace **386 passed**（+4）、fmt/clippy 绿、泛化门 117/0、G3.1② 32/32、selfcheck OK。
  自曝：第一版 Δj 拿标签比标签 ⇒ 恒 0（报告 0/1226 看着像没问题），已改回读比教点 + 单测钉住 + 反向验证。
- 2026-12-02 14:10: **T-07 细分归因收口** —— `bulk330l_all.jsonl`（1283 行）就在采集机 ⇒ 表已出：
  尾巴是 **3 行采样侧「不同刻」**（`b2_pair_0028` 0.014177mm / `b2_pair_0040` 0.002050 / `m_pair_0337` 0.001052；
  `Δj` 0.00089°~0.00043° 且换成回读标签后残差**更大**）；剔除后 max **0.001182mm（12×）**。
  轴族 / J3 区段 / 批次**零信号** ⇒ 非模型。杠杆自证：0.000762°×1050mm=0.0140mm。
  工具：`efit --diagnose` **过门也打**（+诊断/门禁同几何一致性检查，反向验证过）+ `scripts/t07_residual_attribution.py`。
  判据：workspace **382 passed**、fmt/clippy 绿、泛化门 117/0、G3.1② 32/32、selfcheck OK。新登记 T-11。
- 2026-12-01 18:52: 待办复核（T-06 改判为依赖数据、新增 T-07 330L efit 0.104mm 归因、b488b82→22aff69）+ 上下文判定不健康停手；交接见 handoff §二十九
- 2026-12-01 深夜: T-07 收口 —— 330L `efit` worst 0.104153 → **0.014177mm**（超门行 460/1283 → 0/1283）；
  真因 = 单轴族「零位」判据按角度而非按位移（J2 crank=1050mm ⇒ 0.02°=0.366mm）；
  18 次 leave-one-out 只有剔 `m_pair_0832` 能过门；修法含**抗差拟圆 + 必报剔除行 + `efit --diagnose`**；
  991 到位行 selrate 991/991；workspace 334 passed、fmt/clippy 绿。详见 handoff §三十。
- 2026-12-01 深夜（续）: T-08 收口 —— `branch_flip_rows=65`（330L 1226 到位点、def 链）
  **既不是数据导出分支、也不是阈值太松** ⇒ 是 **`P=±90°` 万向锁**（65/65 落在 |P|=90.00°、
  W+R 守恒 65/65、姿态残差 ≤1.5e-5°）；**不得收紧阈值**。已加 `pose::AliasKind` +
  `classify_alias_kind` + selrate `alias_kind_counts`；workspace 337 passed、fmt/clippy 绿。
  同时自曝并修复：上一笔提交误删了 T-08 详情节（区间替换跨界）。
- 2026-12-02 00:20: T-01 收口 —— 采集链动态对拍**三条判据全过**：6/6 到位、COM vs mcp
  关节差 ≤2.7e-4° / 位置差 ≤0.0049mm / cfg 全一致、无残留、**CURPOS.DG 原子**（worst 0.0047mm）；
  修两个真 bug（`McpChannel.run/unlock_http_kcl` 缺 `self.connect()` ⇒ 假绿；判据脚本三处）；
  订正三条口径（PRGSTATE 真实格式 `status = ABORTED`、坑 1b 本工位不成立、原子性=原子）；
  roboguide-mcp 仓回执 `8de3c2e`。详见 handoff §三十二。
