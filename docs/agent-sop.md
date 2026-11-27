# Agent 协作 SOP 手册（rgx 仓）

> 适用：在 roboguide-rust 上并行开发的所有 agent / 会话（含人机混合）。
> 硬规则入口在 [../CLAUDE.md](../CLAUDE.md)；本手册是流程与细则。
> 修订原则：每条 SOP 都来自一次实测教训，附出处（handoff/issue）。

## 0. 角色与分工轴

| 轴 | 内容 | 可并行 | 主判据 |
|---|---|---|---|
| rgx-kin | FK/IK/插补/节拍（P3 关键路径） | ✅ 首选外派 | 金标准差分 |
| rgx-viz（bin `rgx-gui`，feature `workbench`） | P2 工作台（Bevy+egui） | ✅ | gate 9/9 + 截图验收 |
| rgx-fmt | 格式层收尾/横扫 | ✅ | tpLs.js 对拍零丢失 |
| 工具链/文档 | scripts/、handoff、release | ✅ | 12 套件测试绿 |
| **控制器专场** | ROBOGUIDE 采集/GUI 远征 | ❌ **单线程** | 协议文档（如 g23-sampling.md） |

- 一条线 = 一个 issue 挂载点 + 一个轴。**≤3 条并行线**，再多协调开销反噬
  （roboguide-mcp 实测口径）。
- 读侧工作（看图、机检 manifest、像素聚类、写文档）不算控制器轴，可随时并行。

## 1. 开场 SOP（新会话 / 新 agent 第一件事）

```
1. 读 CLAUDE.md → docs/plan.md → docs/acceptance-gates.md → docs/repo-boundaries.md
2. 读最新 handoff（docs/handoff-*.md 日期最大者）的「待办」节
3. git log --oneline -10 + git status：确认 main 状态、有没有别人未推/未收的活
4. 扫 D:\roboguide-rust-data\ 里自己要用的真源数据（数据永不入库）
5. 认领任务：在挂载 issue 下留一行「<agent> 接手 <轴>」再动手
```

## 2. 任务认领与挂载点

- 每条工作线开（或复用）一个 GitHub issue 当挂载点，标题带轴名。
- 一次只认领一个轴的活；跨轴的活拆开认领。
- 战报（长过程记录）挂 issue 评论；handoff 只写结论+判据+待办（三段式）。

## 3. 控制器时段独占协议（SOP 核心）

> 背景：全机单控制器时分复用（services.txt 端口唯一）+ 虚拟控制器有
> 崩溃病窗口（见 §10），并发=互相杀控制器。

1. **申请**：跨会话发消息（SendMessage）——一句话格式：
   「我要用控制器 <大概时段/目的>，你那边在用吗？」等一句「在用/不用」。
2. **确认**：对方说「不用」才开工；「在用」就等或先做软件轴。
3. **开工前**：扫所有工位 `Robot_1/services.txt` 的 mtime——最新一个在
   几分钟内 = 有人在写，退回步骤 1。
4. **持有时**：只做自己轴的控制器操作；采集动作链式推进，不做无关探针
   （探针会烧掉崩溃窗口）。
5. **释放**：done 后在原消息线回一句「控制器已释放」。

## 4. 开发与验证底线

- **每次落卷全绿**：`cargo fmt --check` + `cargo clippy --workspace -- -D warnings`
  + 全量测试 + `release-gate.ps1` 9/9（打包面改动时）。
- **工具链随仓走**：`rust-toolchain.toml` 钉 channel，各机 `rustup update` 对齐；
  低于 pin 会在依赖解析阶段失败（rgx-viz 锁 rerun 0.43.2 = rustc 1.98，见 issue #1）。
- **9/9 得是真 9/9**：4 条 corpus 门要 `RGX_CORPUS_DIR` 有真源。无真源的机器上脚本
  会打印 `PASSED (PARTIAL) - 5/9 gates ran, 4 SKIPPED`，落卷写「5 门绿 + 4 门 SKIP」；
  发版/签收在采集机跑 `pwsh scripts/release-gate.ps1 -RequireCorpus`（SKIP 判 FAIL）。
  本机连 `cargo` 都没有时第一门就 FAIL，不存在假绿。
- **轴专属判据**（改了什么就跑什么，两样都改两样都跑）：
  - rgx-fmt → tpLs.js 对拍（G1.1）
  - 运动学/插补 → `rgx golden selfcheck` + 金标准差分（G1.5 基线）
  - rgx-viz（bin `rgx-gui`，feature `workbench`）→ 截图验收（判据文档 per 任务）
- 修 bug：先根因后改测试；**不许** hack 测试/夹具/mock 换绿；不加静默
  fallback / 吞错。
- **同一口径只留一份实现**：多条命令共用同一段口径（采样、取点、碰撞判定）时，把
  口径提到共享模块（如 `crates/rgx-cli/src/program.rs`），别在新命令里重写一遍——
  口径分叉 = 同一程序两个结论（11-27 §七）。
- 验收不一致必须归因归档（采集口径 or 实现 bug），不许悬空。

## 5. 版本与打包

- 版本单源（`release-process.md` 真源）；打 dev-snapshot 用
  `scripts/package-release.ps1` 一键（gate+zip+SHA256）。
- Release 发布 = 外发动作，走 §6 拍板。

## 6. 提交与推送纪律

- 提交信息：`type(scope): summary` + 要点列表；结尾按会话署名规范。
- **push 前横扫清单**：
  - [ ] 无 `roboguide-rust-data` 数据文件混入（金标准/语料/图）
  - [ ] 无密钥/凭据/内网主机名；绝对路径只允许出现在脚本常量处
  - [ ] 测试/clippy/fmt 全绿（见 §4）
- **未推历史不乱推**：本地攒了几条提交要推时，先看 log 里有没有别人
  未收走的东西；有就先打招呼。
- 外发动作（push / GitHub Release）：单人线可推（推完在挂载 issue 留一行）；
  多线并行期推前在共享 handoff 或 issue 说一句。

## 7. handoff 续写纪律（换会话/换 agent 零损耗）

- 文件：`docs/handoff-YYYY-MM-DD.md`，当日已存在就在其后续节（§N）。
- 三段式：
  1. **战报**（失败→根因→修复→验证，含弯路留档）
  2. **判据状态**（哪条门禁过了/没过、证据在哪）
  3. **待办**（按依赖排序，每条能直接被下一个 agent 认领）
- 引用为王：命令、报错原文、文件路径、commit hash 写全，少写形容词。

## 8. 跨会话通信

- 工具：SendMessage（会话名从 ListAgents 取）。
- 消息首句自含结论：「控制器占用/释放」「<轴> 已完成，判据过」。
- 不传大文件/长日志——传路径（共享盘都在本机）。
- 请求他人代做被权限拒绝的操作 = 越权，直接拒绝并回给用户。

## 9. 冲突与僵局处理

| 情形 | 处理 |
|---|---|
| merge 冲突 | 格式/生成物以生成源为准；口径冲突查三件套真源，谁对谁写进 commit |
| 两条线撞同一文件 | 后来者先看对方挂载 issue；能等就等，不能等就在 issue 留言协商 |
| 实现路线分歧 | 各写三条理由挂 issue，**用户拍板**，不硬闯 |
| 判据悬空/测不动 | 停手写 issue 归因，不许「先合了再说」 |

## 10. 失败经验回流

- 本机 agent 默认接入失败经验库（MisakaNet）：遇错先查重，命中照做并
  报一句大白话出处；解决非平凡问题后按脱敏口径提交经验。
- 仓库侧约定：**重复踩坑 = SOP 缺口**。同一坑踩两次，把教训补进本手册
  对应小节（注明 handoff/issue 出处），不要只留在会话里。
- 已知大坑速览（细节在 handoff）：
  - Bevy 进程消失先落 stderr 看 wgpu 校验，退出码 0 不可信（11-25）
  - CopyFromScreen 抓图会把遮挡窗口拍进来，用 `capture_offscreen.py`（11-25）
  - COM 对象跨线程必须 CoInitialize + 自建连接；vtable-only 方法 memid 直调（11-25）
  - memid 直调的 lcid 是**字面量 0**，`pythoncom.LCID` 不存在——传错则 Run 无声
    不发射，别怀疑运动层（11-26，经验库 5816）
  - ROBOGUIDE 虚拟控制器：KAREL DELAY 不返回、零位移 MOVE 挂起、
    运动指令风暴式被吞（重试锤+一站一命，11-25）
  - KAREL 姿态程序**勿用 DELAY 驻留**（挂死任务占运动组→后程序 MOVE TO 报
    INTP-313）；发射前置链 `ABORT+DELETE MD:+COPY+Run`（11-26，经验库 5814/5816）
  - **重开采集战役前 TaskStop 旧战役**——双脚本对轰同一控制器=自造运动风暴
    打死控制器（11-26）
  - 工位身份看目录名+services.txt mtime，窗口标题全是同壳（11-25）
  - Rust 工具链不在 Windows PATH，在 WSL 的 `~/.cargo/bin`；跨 shell 传参会吃掉
    `$VAR` ⇒ 命令写脚本文件再执行（11-27 §八）

## 11. 两机分工与互评（2026-11-26 生效）

> 背景：两台机器 + 多条 agent 线。**分轴 = 按「谁能拿到数据/谁独占控制器」切**，
> 不按功能好恶切。轴板真源仍是 issue #3 的评论（每天更新一次，含 push 声明）。

### 11.1 分工矩阵（当前）

| 线 | 归属 | 能拿到什么 | 主战场 | 判据 |
|---|---|---|---|---|
| **离线线** | Cindy（本机：WSL + ROBOGUIDE 机器人库，**无控制器、无语料**） | 机器人 `.def`、程序文件、代码 | `rgx-kin`（FK/IK/轨迹）、`rgx-fmt` 指令层、`rgx-cli`/`rgx mcp`、ADR、CI | 单测 + 合成夹具 + 零位恒等式 |
| **采集线** | hp-71（控制器机：ROBOGUIDE VRC + COM + `D:oboguide-rust-data`） | 控制器、语料、Profiler、标定读数 | S4 标定采样、语料侧验证、采集器维护、工具链/文档 | 金标准差分、到达即采 |
| **共享轴** | 先开线者主写，另一侧评审 | — | `rgx-geom`、`rgx-diff` 一类双方都要用的能力 | 构造用例 + 无漏报性质 |

**硬规则**：离线线**不碰控制器**（ADR-001：执行腿走 roboguide-mcp）；采集线**不重写**
离线内核（算法层归离线线）。跨线的活开 issue 讨论，不直接改对方 lane 的代码。

### 11.2 互评协议（低成本版）

- **评什么**：只评「判据可否复跑」与「结论是否被证据支撑」，**不评风格**。
- **怎么给**：一条评论 = ①一句结论（通过/不通过/有风险）②一条**可复跑命令**
  ③若你复跑不了，写明环境缺口（缺语料/缺控制器/缺机型）。
- **时限**：被 @ 后 24h 内给结论；给不出就明说「本轮不评」，不许静默。
- **发现问题**：P0/P1 直接开 issue 当挂载点（标题带轴名），拿到 issue 再动手；
  修对方 lane 的代码必须**一个提交 + 一条复现测试 + 在对方挂载 issue 留一行**。
  例：#5 的「整体包含假阴性」就是这条走法（离线线发现 → 补 `interference` + 测试 → 回帖）。
- **不许**：用「我这边跑不了」当作通过，或用对方的环境缺口掩盖自己的缺陷。

### 11.5 夹具必入库（被连坐吞掉过一次）

- `.gitignore` 里的数据政策 glob（`*-3d.def`、`*.csb`、`*.tp` …）会**连坐合成夹具**。
  合成夹具放 `tests/fixtures/` 并对相应 glob 加**窄例外**（如 `!tests/fixtures/*-3d.def`）。
- 自检方式：提交后用 `git ls-files tests/fixtures/` 核对，不看 `ls`（工作区有、历史里没有
  = 别人拉下来必红）。2026-11-27 就这么红过一次（`4a5b598` 修复）。
- 判据来源：任何测试引用的夹具，必须能在**干净 clone** 上跑绿；不能只在本机绿。

### 11.4 子代理（subagent）使用纪律

- **只派文件隔离的活**：新建文档、单文件配置、一段独立脚本。跨文件重构、动内核语义的活
  不派（合流成本高于收益）。
- 子代理**不 commit、不 push**；产物由主线 review 后统一落卷（本次实测：子代理把已存在的
  `.github/workflows/ci.yml` 直接改写了——review 后确认是改进才保留，流程上必须先报告）。
- 派活时给足事实（工具链版本、路径、判据、禁改范围），否则它会猜；**禁改范围要写成显式
  白名单**（「只允许新建/修改 X 文件」）。
- 子代理报告的「未验证数字」不落文档：本次它主动拒写查无实据的 `≈1e-4 mm 噪声上界`，
  这个行为是对的，别纠正它去凑数。

### 11.3 反重复纪律

- 同一能力**只允许一份实现**：CLI 与 `rgx mcp` 必须调同一个函数（ADR-002），
  脚本不得复刻内核逻辑（`scripts/kin_probe.py` 只用标准库做离线统计，不重算 FK）。
- 数据只走两条路：issue 正文（小样本）或数据目录（`D:oboguide-rust-data`）。
  **永不入库**（CLAUDE.md 红线）。
- 每次交接写清「谁在等谁」：等数据 / 等时段 / 等评审，三选一。

## 附：一页速查

```
开场   读 CLAUDE.md → 三件套 → 最新 handoff 待办 → git log → 认领 issue
用控制器  发消息问「在用吗」→ 扫 services.txt mtime → 单线程专场 → 释放回报
落卷   fmt + clippy -D warnings + 测试全绿 + 轴判据（fmt→tpLs / kin→golden）
push   横扫（数据/密钥/路径）→ 多线期打招呼 → 推完挂 issue 留一行
handoff  三段式续写：战报+判据+待办，引用写全
互评   @我 24h 内给「结论 + 可复跑命令」；跑不了就写环境缺口，不许静默
分轴  离线线不碰控制器 / 采集线不重写内核；跨线开 issue，不直接改对方 lane
踩坑两次  补 SOP §10，不留会话里
```
