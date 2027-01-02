# PROGRESS — rgx（roboguide-rust）

> 进度记忆单一真相源，由 **progress-memory 外挂**（`.agents/skills/progress-memory-1.0.0/`）维护。
> 约定：**会话启动读本文件恢复进度；会话收尾用 `scripts/progress_memory.py checkpoint` 追加时间线。**

## 当前任务

- **任务**: rgx（roboguide-rust）—— FANUC OLP 内核重构；本阶段 **Windows 主力版 + 与 RG 对拍**
  （requirements **v92**：含 #319 golden-samples 轨迹输入与 #318 python budget 固定余量口径；Mac 发版暂缓 v8）
- **当前进度（2027-01-02 与下方时间线同步；关键大节点 2026-12-10/11/12/13 场 + 2026-12-25/#318/#319）**：
  - **T-03 构型字母已收口（2026-12-12，需求 v30–v34；`39336d2` / `113859d`）**：`F/N = J5>0` 腕解支、
    `U/D = def 四杆链 elbow_angle_deg <0`、`T/B = wrist_x_mm >0`，真机 **27/27**，边界 J3 25/26 与 71/72
    实测翻转点 = 模型结构零；`rgx kin cfg` 直接产真 cfg（含 turn），`kin ik --config`/MCP 选支与报串走
    `derive_with_model`（`G-90A` 与真机逐位一致）；12-13 探针清零、软限位入账（v33/v34）。
  - **WPR 字母归位 + G3.1①/②**：需求 v22（`d7d1753`）修 `Pose.w/r` 轴口径；2026-12-11 补跑 G3.1①
    闭合（def 链 **1226/1226**、WPR 归位对残差零影响）；G3.1② 独立留出 **32/32 = 100%**；
    G1.5 `golden selfcheck` 合成夹具 OK（真金标准语料仍在采集机）。
  - **K4 CR-14iA/L 真机核 `<ParallelLink>` 已完成（需求 v21；`docs/k4-cr14-result.md`）**：三个姿态
    （含 J2=30° 曲柄、J6=30° 腕部）与 `rgx kin fk` 逐位相同；K4 已收口，不再作为挂账待办。
  - **P0/全库冒烟**：`P350iA_45` 自闭合 `<UnitLink/>` 与 `P-700iA-15P` 变体选择已修，全库
    `pass=118 / fail=0 / skip=38`；WPR 修正后 6 组姿态与控制器逐位一致。
  - **窗口/工具链/IK/VLA 线（时间线 2026-12-13 起）**：`rgx mcp` 工具扩至 15（14 只读 + `emit_ls` 可选落盘）；
    G1.4 虚拟腿回执（Δpos 0.0031mm / Δori 0.0072°）；G2.4 工具链/换算链闭环（#49/#287，几何真源仍挂 #51
    data-gate）；Studio 实时 TCP 拖动 + selftest 13/13；IK 性能优化（#87 等）；#265 python budget 固定余量
    口径已合入（#318，`346d7de`，预算 `ceil(py_prod*1.03)`）；#8 Mimic 离线核心 + golden-samples 轨迹输入
    已合入（v72 + #319 `5e66096`；判据①真实仿真侧回摆仍待实机/仿真器）。
  - **装载器规则 1–13**：规则 1–12 真机矩阵 + 规则 13（缺尾部分号 `LBL/JMP` 拒收）已落；161 份语料重扫零假拒收。
- **C1 现状**: **未闭合**（碰撞两项无非 GUI 取数路径），`fully_compared` 恒 `false`、退出码 `3`；**不得写成已验**
- **下一步（按 `docs/pending-todos.md` 2027-01-02 表头）**：
  - 开放待办只剩：T-10（BULK `.pc` 注册，需控制器时段）、T-11 第 2/3 件（运动窗口同刻性）。
  - issue 级：**#51** R558LAB 几何真源（data-gate；拿到即可用现有 scene frames/g24 merge/g24 interop）、
    **#8** 判据①仿真回读（需实机/仿真器）、**#18** Mac 独立发版已按 Q2=A/v8 暂缓（只保跨平台编译不坏）、
    **#265** 已由 #318 修复（固定余量口径）、**#49** 工具链关单证据已落（门本体转 #51）。
  - **P2/P3** 常见机型 C2 ≥100 点对拍（需工位）/ Windows 真屏验窗口（需真显示器）。
  - **已拍板不做**：备份只读体检与扩 `.va` 三类 ⇒ 用户定「先搁置」，不派卡。
- **卡点**: GitHub Actions 已按 #95 移除/不依赖云端 runner ⇒ 验收以本地门禁 `scripts/gate_core.py` /
  `release-gate.ps1` 为准；真屏窗口与常见机型 C2 需外部条件。
- **工位状态**: `M4_R558_TEST` 真机探针已清零（12-13），`$RMT_MASTER=2`（已复原）、`$KAREL_ENB=1`（按用户指示保留）。
- **上次更新**: 2027-01-02（文档真源收敛；此前 2026-12-13 场 T-03 收口 + G2.4 工具链）
- **交接文档**: `docs/handoff-2027-01-02.md` + `docs/handoff-2026-12-27.md`（历史归档）+ `docs/handoff-2026-12-13.md` + `docs/next-round-plan.md`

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
- [x] **T-06（P2，依赖数据）本地等效模型重拟** —— ✅ **hp 侧 12-01 已收**：预设被数据推翻（干净族拟合参数不变、补适用域块）；本机 76 点集缺零位/J5 单轴族是当时的限制记录，不再挂待办
- [x] **T-08（P3）`branch_flip_rows`（def 链）来源** —— ✅ **12-02 两线合流**：不是阈值 ⇒ 是 **P=±90° 万向锁**
      （65/1226 到位 · 85/1283 全量，**必须带分母**；「70」是陈旧数字）⇒ **不得收紧阈值**
- [x] **T-12（P3）`pair`/`bulk` 各 5 条原始行** —— ✅ **hp 侧 12-01 已收**（数据就在采集机，无需再送 5+5；原误编 T-02，2026-12-02 改号防撞）
- [x] **T-04 ADR-004③** —— ✅ **12-02 正式收在 34/39**：剩 5 根（`CTVI`/`CRY`/`RAMPTO`/`UPDET_OFS`/`SIGNAL`）
      **不发明形态**、不注册（逐根成色见 `docs/pending-todos.md` T-04 节；登记在 `crates/rgx-fmt/src/coverage.rs`）
- [x] **T-05 凸包穿透深度** —— ✅ **12-02 已关闭（不实现）**：深度非门 + 真实连杆网格不存在 + 误差单向
      ⇒ 保持 `OverlappingNoDepth`（适用边界与失效条件见 `docs/error-bands.md` D10）
- [x] **T-03 构型字母真机语义** —— ✅ **2026-12-12 收口（需求 v30–v34；`39336d2` / `113859d`）**：F/N=`J5>0` 腕解支、U/D=`elbow_angle_deg<0`、T/B=`wrist_x_mm>0`，真机 **27/27**；`rgx kin cfg`/`kin ik --config` 直接产/选真 cfg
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
- 2026-12-11 12:44: 2026-12-11 收口：规则10→12（真机 ASBN-031）、现建 CR-14iA/L 工位做 K4、WPR 字母按 FANUC 归位（需求 v22/v23，PR #47/#48）；待补 G3.1① 金标准差分
- 2026-12-11 13:20: 2026-12-11 晚场：G3.1① 补跑闭合（1226/1226；「比基线更紧」已由 00:04 条撤回——那是换了数据集）+ WPR 口径残留清扫（rgx-geom + 5 份脚本副本 + 3 处文档，收成 rg_pose 唯一实现）+ 新判据 test_wpr_convention.py（需求 v24）
- 2026-12-11 17:37: 晚场续：在线通道(custom_roboguide MCP)不可用 ⇒ K4/真机半边挂账；补两处钉子（emit ls /POS 字母序 + efit 默认读法，负控验过会红）；口径残留审计无第二处
- 2026-12-12 00:04: 深夜场：MCP 通道修好（HTTP 8765 服务没起）→ 读侧闭环（get_pose+MINUTOOL 与 kin fk --tool 逐位相同）；K4 第三批靶子离线备好；G3.1 数字改可复跑口径并撤回「更紧」（同文件跑旧二进制逐位相同）
- 2026-12-12 10:16: 补通上传通道：roboguide-mcp 新增 put_file（L1, dbbe769），实测 UPLOAD-OK 46B 并清理；K4 的 .LS 投放不再无路，只剩写开关
- 2026-12-12 10:53: K4 第三批真机实测：万向锁分支闭合（G-90A/G+90A/G-8999 位置≤0.0071mm、姿态≤0.0091°），并证实三数逐位比会记假红；现场已还原、服务回只读
- 2026-12-12 12:39: 多 CONFIG 第一轮：受控探针证伪 cfg 符号启发式（8 观测中 1，翻 J1/J3 符号不变）⇒ synthetic_default 禁入判据；需求 v25，现场已还原
- 2026-12-12 14:35: 12-12 场收口：--loop 落地+真机验证（首版缺分号被拒收，compat 有洞）、PRD 对照入仓、handoff-2026-12-12 落卷
- 2026-12-12 15:15: 规则 13 落地：`compat ls` 对缺尾部分号的 `LBL/JMP` 判拒收（错因码 `lbl_jmp_without_semicolon`），夹具 FA_M5/M6 + 变异矩阵 13 条 + 161 份语料 66/95 逐份不变；需求 v27、handoff §1.8；**下一棒第一优先 = T-03 构型字母几何采样（k4 §12.2）**
- 2026-12-12 18:06: T-03 第一轮（20 点真机）：`CURPOS.DG` 的 cfg = 控制器按解支推导（同 TCP 两腕解给出 F/N）；**第一字母 F/N = 腕解支**，本姿态族 `J5>0 ⇒ F`、`J5≤0 ⇒ N`（20/20）；订正 §12「T/B←J5」是读错字母；U/D 待补 CR-14iA/L 的 elbow 几何量，T/B 未翻出；现场已回 home，MD: 探针待删、MCP 服务当前可写（需求 v28、k4 §14、handoff §1.9）
- 2026-12-12 19:31: T-03 第二轮（12 点）：**T/B = 腕心相对 J1 轴平面（腕心 x>0⇒T、x<0⇒B，边界 0）**；J1=120 证明用臂架坐标；U/D 待补四杆肘角（朴素代理是按阈值拟合，不许当判据）；现场已回 home；MD: 探针累计 RGXS/RGXT/RGXU/RGV 待删（需求 v29、k4 §14.2/14.3、handoff §1.9）
- 2026-12-12 20:37: T-03 收口：`rgx kin fk --json` 新增 `geometry`（`elbow_angle_deg` + `wrist_x_mm`，def 四杆链）；判据 U/D=`elbow<0→U`、T/B=`wrist_x>0→T`、F/N=`J5>0→F`，真机 **27/27**；`fmt`/`clippy`/全量测试 + 机器人库 6 例全绿（需求 v30、k4 §14.3b、kin-model §3.9）
- 2026-12-12 21:08: T-03 边界对拍（7 点）：J3=25/26 肘角 −0.24°/+0.76° ⇒ U/D 翻转；J3=71/72 腕心 +3.16/−3.99mm ⇒ T/B 翻转 ⇒ 控制器翻转点 = 模型结构零；测试补到 15 个代表姿态（需求 v31、k4 §14.3b）
- 2026-12-13 10:21: 构型约定接进产品：`Quantity::WristXmm` + 几何量 `gain`；def 链 `geometry()` 暴露两量；`kin cfg --joints --model --convention` 直接产真 cfg（含 turn，腕翻转 (0,1,1) 对上）；`kin ik --config` 走带模型支选择；单测 + 真机 6 串回归（需求 v32、config.md §3、k4 §14.3c）
- 2026-12-13 11:11: 现场收尾：探针全清（FTP DELE，MD 297→193、UD1 空、0 残留）+ 软限位读到（J1±170 / J2 −66..100 / J3 −139.789..244 / J4±190 / J5±120 / J6±360）；MOTN-017 与限位对不上，已入账（需求 v33）
- 2026-12-13 11:36: IK 报面修：`selected_config`/`in_branch.config` 改用 `derive_with_model`（原先无模型 derive 把几何字母报成反支，选支对但显示 F D B）；真机 G-90A 端到端选支与真机关节逐位一致；回归 `cr14_ik_*`（需求 v34）
- 2026-12-13 12:08: G1.4 虚拟腿回执：emit→compat→put_file→run_program→get_pose→kin fk --tool 对拍 Δpos 0.0031mm/Δori 0.0072°；`rg_run_cycles` 同程序回「没动」而 run_program 动了 25° ⇒ Profiler 段未过；真机下载缺硬件 ⇒ 门未闭（需求 v35、docs/g14-b1-receipt-2026-12-13.md）
- 2026-12-13 12:54: PRD 人腿半边：新增 `rgx-plan-rrd`（plan JSONL→.rrd，142 样本/60860B/RRF2）；G2.4 工具链验证（FEW_M7 7 帧自比 PASS、+1mm FAIL、NaN PARTIAL），但无自研场景/工位帧表为空 ⇒ 门未闭（需求 v36）
- 2026-12-13 13:01: roboguide-mcp 工具数对账（README 63→64）；selftest 17/17 PASS、gate_mcp_eval tools=64；TP 包装本体按「加工具要重采路由夹具」的规则留给专门一轮（提交 0f7cea3）
- 2026-12-13 17:10: G2.4 真两源对照：FEW_M7 的 .frw vs $MNUFRAME **6/6 逐位相同**（0.0000mm/0.000°）；roboguide-mcp 新增 `tp_menu_open`（L2，第 65 工具，落屏断言 + 默认不点叶子），selftest 17/17、gate tools=65（f7bc46f）

- 2026-12-14 03:45: 2026-12-14 夜班：P0 把 G1.4 Profiler 段的假阴性修掉（roboguide-mcp 8cc6784：短程序快照口径 + 6 轴采样 + 控制台死壳假回显降级 HTTP + 两工具共用起跑入口；实机复核「没动」→「真的动了 1/1 圈」moved_deg=25.0）；TP 菜单扫描 OCR 代价 150s→3.7s（roboguide-mcp 86284ad）；G2.2 可达性对拍协议冻结为 v1.0（docs/c2-reach-protocol.md：采样四桶+§1.4 J组合/姿态族必含清单、一致率三式的分子分母字面定义、§3.0 逐点三态命中/未命中/无信息 + 失败分层，§6 前置1/2 标已修）。⚠ 现场：本机 CRX 虚拟控制器卡在假活态。**订正（2026-12-14 10:3x 复探）：不是 ESET**——本机=小爱同学无 ESET（ESET 在 hp 机），原「加 ESET 排除项」是跨机误套；真因是控制器运行时设备内存/spool 通道耗尽（`[dvnewmd] Fail to create PIP kerrno 0x20002` + `[dvmemdev]read open FAILED`，与 handoff-2026-11-25 §2 同链），`--relaunch`/服务重启都清不掉，需整机重启。三个外部依赖归档：roboguide-mcp#55/#56、roboguide-rust#51。PR #50 待主人合。

- 2026-12-14 04:47: 2026-12-14 04:5x 夜班续：G2.2 两项离线前置落地并推 #52（bcc94a8）—— 前置5 点集生成器 rgx reach dataset（crates/rgx-cli/src/reach_dataset.rs：四桶 100/27/20/12=159 点、1.35x 包络、SplitMix64+seed 确定性、3 位小数、仓内自带 SHA-256 冻结哈希、生成期不预过滤、§1.4 七族 J 组合+四族姿态自检不过即拒）；前置4 结果归集器 rgx c2 report（crates/rgx-cli/src/c2_report.rs：§3.0 逐点三态 EXCLUDED 必带 reason 且「控制器没答」永不判不可达、§3.2 四类归因无兜底+boundary 硬数值门、§3.1 三式分子分母+过门五条+覆盖自检）；连带修 LimitTable 不留存耦合条目的内核缺口（新增 couplings()）。判据 cargo test --workspace 630 passed / clippy 0 / fmt OK，新增 18 条（生成器6+归集器7+端到端4+limits1）。G2.2 门仍未闭：只剩前置3读 $MRR_GRP[1] + 现场跑一轮。不碰控制器/ESET/#50。
- 2026-12-14 11:0x: 离线件 **[issue #7] `validate-chunk` 判据 1 补齐** —— `tests/validate_chunk_cli.rs` 新增两条注入测试：`rig_synth_hit.json` ⇒ 自碰 FAIL/首帧 0/kind=self_collision（同时证 FAIL 压过缺输入的 INCOMPLETE）、`obstacle_box_synth.json` + IK 箱内位姿 ⇒ 刀尖碰撞 FAIL/kind=tool_collision；整套 9/9 绿、fmt/clippy 0。裁判实现早于 PR #21 落地并已接 CLI/MCP、文档（mcp-guide）已同步，本轮只补「注入必 FAIL」的留出样本。⚠ **G2.2 前置 3 仍等控制器**：小爱同学控制器运行时设备内存/spool 耗尽需整机重启（非 ESET，ESET 在 hp 机）；RG 已由主人关闭，待其重启后接（c2-reach-protocol §6）

- 2026-12-16 01:40: v0.2.0 Windows EXE+UI 冲刺：四机型快捷选机+保存弹窗+一键体检红黄绿+占位线框3D；ktrans/BUNDLED/SHA256 打包；本地门禁 6 绿+4 语料门 SKIP；四机型真屏烟雾 PASS；产出 dist/rgx-v0.2.0-win-x64.zip 待监工复核

- 2026-12-16 10:13: v0.2.0 首测 UX 硬短板 PR：P0 OrbitCam 纯函数+rgx-gui 相机交互（仅 !wants_pointer_input，重置视角）真屏 PASS；P1 导出 .ls 自动 rgx compat ls 校验绿/红+错因码（正/负控单测）+ ci.yml 仅 workflow_dispatch；门禁 6 绿+4 SKIP

- 2026-12-16 12:05: R1 #77 解析健壮性硬化（ParseError typed error + 32 畸形夹具 0-panic + 4 panic 修复 + CLI malformed 回归，无 repro_gate.py）；R2 #78 C2 方法学口径降级（acceptance 同批样本端点 + E553 有界探索）写入 handoff/requirements；门禁 6 绿+4 SKIP；只开 PR

- 2026-12-16 22:xx: #89 网格导入单位启发式（cindy/issue89-mesh-units）：rgx-geom normalize_suspected_metre（最长边 <5 判米制 ×1000）+ viz import_mesh/load_rig_json 接入并给 note；单测 STL/rig.json/边界全绿；需求 v64、self-collision §4 注记；PR #91 OPEN 待复核

- 2026-12-17 10:xx: T5 rgx-viz Studio（cindy/t5-studio-templates）：3 套零依赖教学场景（绿 PASS/红 FAIL/黄 WARN+FAIL；INCOMPLETE != PASS）；.ls 进程内直读→FK 回放（3 段/83 帧/端点 465→565，复杂特性 CLI 回退）；点位 Undo/Redo + 导出前 .ls diff + 程序名规范拦并建议 RGXDEMO01；selftest 12 步全绿；需求 v65，handoff-2026-12-17；PR #92 OPEN 待复核
- 2026-12-16 16:58: 推进 #87 IK 性能第一刀 PR #88（cindy/ik-perf-p1 @ ba28496）：zero_placement 零分配 + forward_tcp + residual 去重复矩阵往返；170 kin tests pass，门禁 6 绿+4 SKIP；handoff/memory 更新，P1 解析雅可比/早停 + P2 并行待续

- 2026-12-16 17:1x: #87 P2 跨核批量并行（PR #88 续推）：check_points + selrate 动态分片并行按原序归位；等价门 4 组 JSON 逐字节相同；20 核 Release 中位数 reach100 1.546→0.224s、selrate 18.834→2.467s；需求 v65，P1 解析雅可比/早停/PreparedModel 待续

- 2026-12-17 12:xx: #87 IK P1 完整核（cindy/ik-fast-core，基于 rebase 后 PR#88 + T5 main e22521b）：PreparedModel + 解析几何雅可比 + 球壳界 + reach keep_solutions 早停 + 歧义模型旧数值路径回退；单点库核 1.21ms、远点 14.46ms、reach100 2.15ms、330L selrate 5.26→2.70s（JSON 逐字节同旧）；330L/280L/CR14 等价门；需求 v68、handoff-2026-12-17 §四；#81 PR #93
- 2026-12-17 20:xx: #87 歧义机型解析雅可比提速（cindy/ik-ambiguous-analytic 自 origin/main 44d5c24）：去掉 has_ambiguous_joints 整函数级数值回退，330L def selrate 5 次中位 2100→612ms（3.43×）；合成球腕 1000 位姿解析 vs 中心差分 <1e-6；rate_equiv/matched_equiv 逐位不变、280L 留出 32/32、reach verdict 0 差异、equiv/旧数值开关 JSON 逐字节一致；需求 v70（rebase 主线后顺延）、bench-ik-ambiguous-2026-12-17；PR #99 只开 PR。

- 2026-12-17 23:xx: Issue #8 Mimic 式示教扩增离线核心（cindy/issue8-mimic-augment 自 origin/main c2a60a0）：rgx-kin::mimic（三参考帧刚体变换族 + 零拟合 FK/IK 0.05mm/0.01° 回读门 + 可达/限位/耦合/自碰结构化拒绝 + 覆盖直方图 before/added/after）+ CLI `rgx kin augment` + 合成夹具与 5 单测/4 端到端（输出可被 selrate --model-only 读取）；判据1 标待实机；需求 v72，只开 PR。
- 2026-12-17 23:5x: 审计 P0-1/P0-2 修复（fix/studio-check-p0-20261217，只开 PR）：#96 Studio TCP 拖动不可达不写/可达 3D 同步/滑杆 FK 回写/拖拽 1 步 Undo；#100 批量 check 共享资源预校验一次加载 + 内层 max_threads=1（jobs1 真单线程）+ exit2 契约；check_batch 11 条、selftest 13/13、model_smoke --sim 7/7、fmt/clippy/workspace test 全绿；需求 v73、handoff §七。

- 2026-12-18 00:xx: 审计 RUST-P1-3 收口（fix/check-batch-p1-3-20261218，只开 PR）：批量 check 非UTF8路径显式转义+canonical键（含Windows小写）、冗余路径/大小写去重、batch内嵌context路径与limits_source正斜杠归一、symlink统一跟随+环/断链notes显式输出；check_batch_cli 13 条；E盘target门禁 fmt/clippy/workspace test/model_smoke --sim 7/7/preflight --closing 全 PASS；需求 v74、handoff-2026-12-18。

- 2026-12-18 01:xx: 审计 RUST-P1-1 收口（fix/ik-numeric-fallback-p1-1-20261218，只开 PR）：rgx-kin ik.rs 显式 SeedResult 返回约定（迭代耗尽/solve6/球壳外平台均 NotConverged），solve_seed_with_fallback 对歧义机型非球壳外非收敛种子重试数值差分一次并择优，正常解析收敛路径原样返回；fk.rs 注释订正为 sin(姿态残差角)<1e-9 局部退化；新增球腕回归种子与收敛路径不变测试；E 盘 target fmt/clippy/workspace test（rgx-kin 184）/preflight --closing PASS；需求 v75、handoff-2026-12-18 §四。

- 2026-12-18 02:xx: 审计 RUST-P1-2 收口（fix/ik-ambiguity-p1-2-20261218，只开 PR）：fk.rs 歧义检测增 J5=±90° 参考姿态与 (+δ,+δ) 反向共轴符号（覆盖 neg_direction 相反/局部 Z 反向、球腕零位垂直；J2/J3 平行不共线不误判）；ik.rs 恢复 wrist_offset 全 76 种子 solve() 逐根等价并新增 neg_direction+四杆平行+近180°/腕肘肩翻转的 J4+J6 等价类与 FK 残差断言；wrist_topology/fk 增检测边界测试；E 盘 fmt/clippy/workspace test（rgx-kin 186）全 PASS；需求 v76、handoff-2026-12-18 §五。

- 2026-12-18 03:xx: 审计 RUST-P1-4 收口（fix/prepared-model-reuse-p1-4-20261218，只开 PR）：ik.rs 新增 solve/solve_early/solve_from 的预构造 PreparedModel 入口（旧 API 兼容）；reach 批量构造一次共享（100 点不再逐点构造/FK 探测）；ik_live 单帧复用自己那份（2→1）；mimic/traj 同模式复用；fk.rs 暴露测试构造/探测 FK 计数并新增 rgx-kin/rgx-viz prepared_reuse 集成测试；E 盘 fmt/clippy/workspace test 全 PASS；需求 v77、handoff-2026-12-18 §六。
- 2026-12-18 04:xx: 审计 RUST-P2/P3 收口（cindy/rust-p2-closure 自 origin/main e1824dd，只开 PR）：RUST-P2-1 outer_radius_bound 前缀界+INFINITY fail-closed；RUST-P2-2 Studio 教学场景接入内置障碍盒（碰障碍 TCP 红 FAIL/Hit、clear 后黄 INCOMPLETE）+ GUI 文案注明仅 TCP r=20mm 球；RUST-P3-1 PRD 绝对 worktree/用户路径去敏 0 残留；新增/更新单测，fmt/clippy/test/model_smoke --sim 7/7/preflight --closing PASS；需求 v77、handoff-2026-12-18 §六。

- 2026-12-18 05:xx: NW-4b 文档口径收口（cindy/nw4b-doc-closure 自 origin/main 84f0f21，只开 PR）：统一 10 门禁计数（CLAUDE/agent-sop/gate_core/release-gate 头注）；清 acceptance-gates/g24 文档 CI 残留并同步 selftest 13/13；requirements 补 v79（PR #96）与 v80、Q4 对齐 §1.14；program-check 同步 #100 批量入口与 schema；main.rs usage 补 --pr-table/--frames；handoff-2026-12-18 增 §八（含 #78 仍 OPEN 仅记原因留主人）；fmt/clippy/workspace test/preflight --closing PASS。

- 2026-12-18 06:xx: NW-4b 文档残漏收口（fix/doc-residuals-nw4b-20261218 自 origin/main 899871f，只开 PR）：mcp-guide rgx check 改为单文件三态 vs CLI 批量 ERROR/优先级/--jobs/--pr-table/--frames 分工；gate_core.py 头注统一固定 6 门+语料 4 门=10 门；PRD 422 改现行 10/10（标历史快照）；fmt-residual/t04 两处 9/9→10/10；仅文档/注释，preflight --closing/doc 一致性 PASS；需求 v81、handoff §九。
- 2026-12-18 07:xx: 审计 RUST-P3-3 + PRD 缺口核对（cindy/p3-evidence-prd-audit 自 origin/main 899871f，已 rebase 到 2556187，只开 PR）：bench-ik-ambiguous §五补 330L selection_hits 853→847 逐行溯源（#99 7870b9c 实跑；净值 −6=21失/15得共36行全表，|Δ(J4+J6)|≤1.722e-06°，等价类不变；现行 main 复跑 853→848，1 行差异归 #104 m_pair_0431）；RUST-P3-1 PRD 绝对路径 grep 0 命中；PRD A2 posegen UT:0→UT:1 补漏（单测+genpose_cli 契约）并同步 PRD/prd-gap；需求 v82、handoff §十。
- 2026-12-18 04:xx: N1 常驻 rgx mcp 模型 LRU 缓存 + 批量 check --compat（cindy/n1-mcp-cache-compat 自 origin/main 5031f53（原基于 899871f），只开 PR）：mcp.rs 容量 8 键(path,mtime,len)缓存 RobotModel/PreparedModel 供 validate_chunk/check_program 复用（reach 新增 check_points_with_prepared 纯加法 API；fk.rs 测试计数改 thread_local 消除 selrate 并行单测假失败）；check.rs 批量 --compat 默认关、.ls 联检结果入确定性 JSON、FAIL(1)>INCOMPLETE(3)>PASS(0)；mcp_cache 2 条（50+5 次仅 1 次 PreparedModel、Release 中位 87.748µs、mtime 失效、LRU 淘汰）+ check_batch 15 条；独立 target CARGO_TARGET_DIR=/mnt/e/rgx-target-n1 下 fmt/clippy workspace all-targets/clippy rgx-viz workbench/cargo test --workspace/model_smoke --sim 7/7/preflight --closing 全 PASS；需求 v83、handoff §十一。

- 2026-12-18 08:xx: PLANNER-NEXT N4 Studio 缓存 + docs 去敏（cindy/n4-studio-cache-desens 自 origin/main 7c4903a，只开 PR）：Studio::load_model/load_template 缓存 LivePreparedModel（Box<RobotModel>+PreparedModel<'static>）；live_check/edit_point_tcp 复用缓存，20 帧拖拽 0 次新构造，旧 evaluate_live_ik 保留；历史 12 份 docs + 2 份本轮文档本机用户名/绝对路径/工作区路径去敏；新增 docs_desensitize 防回流单测（101 份，>=90 防假绿）；独立 E target fmt/clippy(workspace+workbench)/test -p rgx-viz(87/93+1)/release selftest 13 PASS/workspace tests 全绿；需求 v84、handoff §十二。

- 2026-12-20 19:45: Issue #6 G2.3 后半：新增独立门禁 rgx-bench-gate（零 Bevy 判定层，PASS/FAIL/SKIP+机型指纹比对），本机 Windows/RTX 4060 实测 500k tris 209.85~216.42fps（vsync）/449.56fps（no-vsync）全 PASS；WSL 无 GPU 记 SKIP；口径落卷 docs/g23-bench.md §四之二/§八/§九

- 2026-12-20 21:5x: Issue #137 C2 两项缺口补齐（cindy/vibrant-fermi，只开 PR #141）：① 跨 seed 复验 acceptance 端点——独立新 seed c2_cr14_20261221_s20261221（859 点，sha 56bf040f；生成器口径已反验越之冻结 559 点集 sha 5ad67929 ⇒ 无 random 点重叠）；RG 侧 8 构型 35 批 + turn_grid_72 35 批全 PASS（快照 diff=0、零运动）；门禁 gate_g22_pass=true、random 798/800=99.75%、全批 99.767%、excluded=0、FN=0、TP136/TN721/FP2/FN0，残留 R464/R587 经静态探针 C2FP137（J_IN_RANGE=0+CHECK_EPOS=15017）归 model_side；**措辞按实测改**：端点非物理边界（两 seed 上 RG 接受点 rgx 解 J2+J3 低到 -188.5°/-197.6°）⇒ 口径=「跨 seed 复验一致的解集带通」；② 全量 859 点 × turn_grid_72 重探 61,848 次 CHECK_EPOS/35 批全 PASS，接受集与冻结 truth 完全相同（146=146），唯一差异 E553 由 15018 变 0 ⇒ E553 truth 旁车补丁由实测取代；同 rgx 侧 + 原归因复跑门禁与 report_859_final 逐点一致（859/859）⇒ any_standard_config 升为「turn_grid_72 全量实测口径」；产出只落 D:\roboguide-rust-data\c2-reach\analysis_20261219_issue137\，未改冻结集/limits/阈值、未动工位；需求 v86、docs/c2-issue137-cross-seed-and-turn-grid-2026-12-20.md。

- 2026-12-20 23:1x: Issue #6 G2.3 待办 1 尖刺归因（cindy/calm-ritchie，自 origin/main fd46d5c，只开 PR）：`rgx-bench` v0.2 加原始墙钟 `Time<Real>` + `spike_frame_idx`/焦点遮挡（Win32）+ `raw_frame_ms_*`；确认 `max=250.00` 是 `Time<Virtual>` 250ms 截断（600ms 暂停对照 v0.1=250.00/v0.2 raw=614.93）；受控对照否定「遮挡/失焦 4Hz 节流」（遮挡/失焦 ~240fps、0 停顿；最小化 661fps）；原 ~4 个 >250ms 停顿未复现、根因未归因（v0.2 已埋真值探测）。gate 兼容 v0.1/v0.2；WSL fmt/clippy/test（除已知 rgx-fmt WSL worktree 指针失败）全绿、Windows 侧该测试 4/4 绿；`docs/g23-bench.md` §八.3/§九 + `docs/requirements.md` v87 + `handoff-2026-12-20` §3。

- 2026-12-25 10:xx: Issue #5（G2.1 碰撞判对—穷举+实时双模式）离线随机 fuzz 强化（feat/g5-realtime-fuzz 自 origin/main a85712c，只开 draft PR，不改生产代码 collide.rs）：新增 `crates/rgx-geom/tests/realtime_fuzz.rs`，固定 seed 0xC0FFEE 的 splitmix64 生成 N=256 组（随机小网格对 × 随机 gap × 随机平移+旋转相对摆位），逐组断言 `colliding_pairs_exhaustive == colliding_pairs_realtime`（无漏报/不多报），实测 131 组发生碰撞、累计 1499 对（反空转阈值≥20）；反假绿负控：临时把 `bvh::candidate_pairs` 剪枝 `sep>0.0 && sep>=gap` 改成 `sep>0.0`（丢 gap 条件→过度剪枝/漏剪）新测试立即变红（case#0 漏报 (1,0) gap=1.5），还原后全绿；`cargo test -p rgx-geom`（全部）+ `--test realtime_fuzz` 全绿，fmt/clippy 干净。**边界未变**：真连杆网格（`.csb` 本体 / 连杆 STL↔关节绑定）仍属 D6（docs/error-bands.md D6，owner/data-gate，缺真机连杆网格资产），本 fuzz 只强化合成夹具下双模式一致性、不改判据口径。文档同批：新增 `CHANGELOG.md`（Unreleased/Tests 条目）+ 本 PROGRESS 时间线 + `memory/2026-12-25.md`。

- 2026-12-25 12:xx: Issue #49（G2.4 自研场景帧表）关单证据映射（docs/g24-issue49-closeout 自 origin/main b66a9a4，只开 draft PR，纯文档不改代码）：新增 `docs/g24-issue49-closeout.md`，把 #49 每条判据 → 命令/文件(`main.rs:94-96`/`scene.rs:172`/`gltf.rs:359,366`/`g24.rs:462,837`)/测试名(`crates/rgx-cli/tests/scene_cli.rs` 三测) → 实测输出逐一映射；实跑 `cargo test -p rgx-cli --test scene_cli`（3 passed）与 `bash scripts/g24_scene_gate.sh --selftest`（EXIT=0，①→⑤全绿，④两套实现对拍 verdict=PASS，⑤ 1mm 负控 FAIL），另手工复现 1mm 扰动 `verdict: FAIL` EXIT=1。**诚实边界**：G2.4 **工具链闭环**可关 #49，但 R558LAB 几何真源(#51)属 data-gate，**不得宣称 G2.4 真源已闭**（量到的是重建残差非 CAD 保真度）。文档同批。
- 2027-01-02 15:xx: Issue #265 python budget 门零余量 → 固定余量 +3%（fix/265-python-budget-margin 自 origin/main e1676e349342，只开 PR）：budget.lines 由 ceil 实测 14598 改按公式 ceil(实测 py_prod × 1.03)=15037（py_prod=14599，余量 438）；gate_core.py / preflight.sh 文案改固定余量，新增 scripts/test_gate_python_budget.py 正负控（14/14，纳入 OFFLINE_SCRIPTS 17→18），test_preflight_degradation 同步；验收真源 acceptance-gates + requirements v91 + CHANGELOG + handoff-2027-01-02。
- 2027-01-02 16:xx: Issue #8 Mimic 扩增补 golden-samples 示教轨迹输入缺口（feat/mimic-posegen-8 自 origin/main 346d7de，只开 PR）：`parse_kin_calib_jsonl` 支持 `rgx-golden/v0.1` 行 `samples[{t_ms,j_deg}]` 展开多帧（t_ms 有限严格递增、id 回落 program/lineN、帧序连续/行号保留、坏形态带行号 fail-closed）；`--factory-out` variants.jsonl 可回喂 --samples；rgx-kin 单测 +2、mimic_cli 端到端新增（2 帧×5 变换=10 尝试/8 接受/2 拒绝）；fmt/clippy rc=0、cargo test rgx-kin + mimic_cli 9 passed；requirements v92、rfc-vla-bridge、CHANGELOG、handoff-2027-01-02。
- 2027-01-02 15:5x: 任务 C 文档真源收敛 + 防漂移门（fix/docs-truth-drift-gate 自 origin/main 5e66096，只开 PR）：acceptance-gates G3.1 改 T-03 已收（v30–v34/39336d2/113859d/27/27/kin cfg），PROGRESS 顶部同步 12-10..13 且 T-06/T-03 勾选，pending-todos 表头收录 #8/#18/#49/#51/#265，plan.md T-03 挂账清零，handoff-2026-12-27 标历史归档 + PR #309–#317 已合 main + Refs:#5 属挂载串号；新增 docs_truth_drift.rs 正负控（临时副本注入 6 类旧句必须红）+ docs_claims 同步英文 README/v0.2.1 notes；fmt/clippy rc=0、docs_truth_drift 2 passed/docs_claims 6/docs_desensitize 1；requirements v93。
- 2027-01-02 16:1x: 任务 D Issue #49 G2.4 收口 ⚠ 项（fix/g24-merge-cli-evidence-49 自 origin/main 2c0bf69，只开 PR）：补 g24 merge 4 份合成夹具 + scene_cli CLI 测（等值保留/缺 P 补齐/布局层独有帧保留；冲突 exit1 不落盘；重复帧 exit3 不落盘；无残留），docs/g24-issue49-closeout.md §2.3/§3 判据 5 由 ⚠ 收口为 ✅；fmt/clippy rc=0、scene_cli 4 passed；requirements v94、CHANGELOG Tests。
- 2027-01-02 16:3x: 任务 E Issue #8 Mimic 扩增契约固定 seed 属性/确定性回归（test/mimic-augment-contract-8 自 origin/main afde03f，只开 PR）：mimic.rs 固定 seed 6 样本×6 变换=36 尝试属性测试 + 独立契约复核器（accepted FK/IK/限位/耦合/接受面/自碰/cfg/JSON诚实；rejected 结构化 criterion/frame/variant_id 自洽；覆盖 attempted；双跑逐字节一致；负控 NaN/越限位/必碰/重复/缺 id/越界 frame/删行必红）；mimic_cli 固定 seed 全产物双跑逐字节一致 + factory 交叉映射 + 负控错层/坏变量/非有限/非法 criterion/缺映射/pending=false 必红；pending_real_readback 保持 true；fmt/clippy rc=0、mimic 11 passed/mimic_strict 7/mimic_cli 10；requirements v95。
- 2027-01-02 16:5x: 任务 F 离线剩余项裁定 + rgx-cli JSON 输入边界 fail-closed 审计（feat/offline-boundary-audit 自 origin/main 0c43d61，只开 PR）：T-10 需控制器时段、T-11 第2/3件需运动窗口（均无离线切片保持 OPEN）；修 parse_tool_transform 严格3有限数、parse_pose 可选w/p/r错类型/非有限报错、parse_joints 有限数、parse_moves term/seconds/mm_per_s 错类型/非有限 fail-closed；新增 input_boundary_audit.rs（tool 11类+traj 23类+正控，注入旧实现两处实测测试红）；fmt/clippy rc=0、rgx-cli 全量/定向回归全绿；requirements v96、CHANGELOG、handoff。
- 2027-01-02 17:0x: 任务 G 二轮离线边界审计（fix/offline-boundary-audit-round2 自 origin/main 28cfa6d，只开 PR）：找到并修 g24 merge 控制器层 JSON fail-open（顶层 array/scalar/null、空对象、坏帧号、缺分量、错类型、NaN/Infinity/null/1e400 静默当缺失）；validate_controller_layer 要求非空对象+非负帧号+六分量有限数字，15 类坏控制器 exit3 保留旧输出，注入破坏实测测试红；g24_bounds 9 passed、scene_cli 4 passed；requirements v97、CHANGELOG/handoff 同步。
- 2027-01-02 17:4x: 任务 H 三轮离线健壮性审计（audit/offline-boundary-round3 自 origin/main 789f321，只开 PR）：修 rgx-fmt emit render_speed/render Speed 数值非有限/非正/Percent越界 fail-open（19类坏速度返回 BadSpeedSpec，注入跳过 Percent 校验实测红）；修 rgx-drive golden refine_with_midpoints 超大 t_ms 加法溢出 panic/乱序减下溢 panic（checked_sub+a+delta/2，注入旧实现 panic 红）；rgx-kin/rgx-fmt 读面既有 strict/bounds 复核无新增缺口；fmt/clippy rc=0，emit_bounds 9、rgx-drive 22、emit_cli 24、golden_diff_validation 4、selfcheck_bounds 2、input_boundary_audit 5 passed；WSL malformed_inputs git ls-files 环境性失败（worktree .git Windows 路径）；requirements v98。
- 2027-01-02 18:0x: 任务 I 四轮离线健壮性审计（audit/offline-boundary-round4 自 origin/main 82d2acb，只开 PR）：修 golden diff extra/no-model/--tcp-gate Err skipped 静默假绿（exit2 / DIFF DIRTY exit1）；修 rgx-viz::replay log_report 缺 GoldenReport::validate + t_ms i64 溢出、parse_plan_jsonl 畸形 tcp 吞成 None + 超范围 t_s、log_plan 未校验手工 NaN 样本；新增 replay 3 单测+replay_cli_bounds 2 CLI 测+golden_diff_validation 新测，注入旧实现实测红；fmt/clippy rc=0，rgx-viz lib 179、replay_cli_bounds 2、studio_traj_contract 8、golden_diff_validation 5、selfcheck_bounds 2、input_boundary_audit 5 passed；requirements v99。
- 2027-01-02 17:xx: 任务 H v0.2.2 发布准备（docs/release-v0.2.2-prep 自 origin/main 4880347（merge #328 后），只开 PR；不 tag/不发布/不改 main）：CHANGELOG 归并 Unreleased→[v0.2.2]（含 #318–#328，清 #265 重复行/标题，保留空 Unreleased 占位）；重写 release-notes/v0.2.2.md（含 #275/#277 + #318–#328、验证摘要、BvhMeshMismatchHost 等公开 API semver 需 owner 确认）；同步 README/README.zh-CN v0.2.2 候选与 v0.2.1 Latest 口径，新建 release-checklist-v0.2.2.md，同步 rgx --help 指针与 docs_claims/cli_help 正负控；最新 main 主工作树实跑 gate.sh --require-corpus：固定 6 门全绿/离线脚本 17 passed+1 skipped/语料 5 门缺真源全 SKIP ⇒ 6/11 passed+5 skipped rc=1（不假写 11/11）；requirements v101（任务 K 保留 v100）。
- 2027-01-02 17:4x: 任务 K 残余风险清扫（fix/residual-risk-cleanup 自 origin/main 60bbe74，只开 PR）：G2.1 摘要文档四件套对齐 20 表面 20/20 + 第21组整体包含（docs_truth_drift+4断言+4旧句注入负控）；mimic golden t_ms 改 as_u64 严格 u64（拒负/小数/非整数，>2^53 不塌缩；夹具/ writer 0.0→0；注入 as_f64 实测红）；render_speed 微小正数提升到15位小数/1e-300 拒 BadSpeedSpec（注入旧 emit 实测红）；rgx-kin mimic 12、emit_bounds 9、docs_truth_drift 2、mimic_cli 10 passed；requirements v100。
- 2027-01-02 18:0x: 任务 L 设备/数据验收准备包（docs/device-data-acceptance-prep 自 origin/main 4880347，只开 PR，纯离线）：#8 判据① harness+合成 mock accepted/readback 夹具+14类负控+缺数据显式SKIP（docs/issue8-criterion1-readback-prep.md）；#51 data-gate 请求文档+scripts/r558lab_data_gate.sh（缺/空 SKIP exit3、坏/冲突/门FAIL/INCOMPLETE FAIL exit1、完整且既有门 PASS 才 exit0）+acceptance_prep 3 测（合成正控/1mm负控）；fmt/clippy rc=0、issue8 3、acceptance_prep 3 passed；requirements v102（撞号修复后编号）；#8/#51 仍未宣称通过。
- 2027-01-02 20:5x: 任务 P2 v0.2.2 阻断解除准备（fix/v022-corpus-precheck 自 origin/main 026438640a2f，只开 PR）：requirements v101 撞号修复（保留最早 v101 #329，任务 L 顺延 v102；并修历史重复 v17→P1 顺延 v103 同步 handoff-2026-12-09）+ docs_truth_drift 版本号唯一性断言（checks 9→10、负控注入重复 v101 必红）；新增只读预检 scripts/corpus_precheck.py（缺根/空根 SKIP exit3 列 5 项缺失、坏/缺/空 FAIL exit1、5/5 齐备 PASS exit0；不伪造不替代正式门）+ corpus_precheck.rs 6 项正负控（合成完整正控/缺项/空/坏目录/坏 JSONL/坏 baseline/类型不符）；本机 D:/roboguide-rust-data 实测 exit1 列 5 项 MISSING；python budget 固定余量重算 py_prod=14855 budget=15301（余量 446）；docs 同步 + requirements v104；v0.2.2 仍 6/11+5 skipped 非 11/11。
