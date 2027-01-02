# Agent 协作 SOP 手册（rgx 仓）

> 适用：在 roboguide-rust 上并行开发的所有 agent / 会话（含人机混合）。
> 硬规则入口在 [../CLAUDE.md](../CLAUDE.md)；本手册是流程与细则。
> 修订原则：每条 SOP 都来自一次实测教训，附出处（handoff/issue）。

## 0. 角色与分工轴

| 轴 | 内容 | 可并行 | 主判据 |
|---|---|---|---|
| rgx-kin | FK/IK/插补/节拍（P3 关键路径） | ✅ 首选外派 | 金标准差分 |
| rgx-viz（bin `rgx-gui`，feature `workbench`） | P2 工作台（Bevy+egui） | ✅ | gate 11/11 + 截图验收 |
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

### 3.1 机器化：租约（2026-12-01 加，可跑出 PASS/FAIL）

上面五条全是"记得做"的事 ⇒ 2026-12-01 起加一个**可执行检查点**：
`scripts/rg_lease.py`（租约文件在数据目录，不入库）。

```
python scripts/rg_lease.py status                                   # 0=空闲/已过期；1=别人占着；2=无法判定
python scripts/rg_lease.py take --owner cindy --mode motion --minutes 30 --purpose "T-01 动态对拍"
python scripts/rg_lease.py release --owner cindy
```

**三态纪律**（与 preflight 同源）：租约文件缺失=空闲、`mode=read` 不独占、
`motion` 未到期=独占、**文件坏了/缺字段=「无法判定」**（不许当空闲）。
**到期不等于对方停了** ⇒ 接手前必须重扫 `services.txt` mtime 与进程（`status` 会一并打印）。

### 3.1.1 闸门不是"约定"，是**强制**（2026-12-01 落地）

`calib_channel.run()` / `abort()`（COM 与 mcp 两个实现）在**碰控制器之前**先
`ensure_motion_lease()`：

- 别人占着 ⇒ 抛 `LeaseDenied`，**一条命令都不发**（判据见下）；
- 租约文件坏 / 无法判定 ⇒ 同样抛（**无法判定 ≠ 空闲**）；
- 空闲/已过期 ⇒ 认领（进程内幂等，`atexit` 释放），并把租约写进数据目录；
- 读（`readback()`）**不设闸门** —— 多会话同时读是安全的。

显式退出：`RGX_LEASE=off`（单会话/离线自测；日志会写"租约已关闭"）。

**实测证据（2026-12-01，本机）**：

| 判据 | 结果 |
|---|---|
| 两个会话**同时读**（COM + mcp 并行线程） | 都成功；关节差 **1.2e-5°**、cfg 一致、`frame_ctx` mcp 有而 COM 无 |
| 伪造他人 `motion` 租约后跑 `ComChannel.run()` | `LeaseDenied`，且 **`win32com` 全程未被导入** ⇒ 连 COM 连接都没建 |
| 第二个会话 `rg_lease take` | 拒绝（rc=1），`status` 报 `held` |
| 清理后 `status` | 空闲（rc=0） |
| 回归 | `test_channel_lease.py` 8 条（把闸门换成 no-op ⇒ **5 条立刻红**） |
| `preflight` ⑪ | 每次开工/收尾都打印租约状态（空闲/被占/无法判定 三态） |

### 3.2 什么时候**不用**租约（读与离线）

| 动作 | 要独占吗 | 为什么 |
|---|---|---|
| `cargo build/test`、`rgx` 跑夹具、写文档、改 mcp 代码 | ❌ | 完全不碰控制器 |
| mcp `connect` / `get_pose` / `read_var` / `read_alarms` | ❌（`mode=read` 声明即可） | 只读；多进程读同一台控制器基本无害 |
| `run_program` / `run_kcl` 执行类 / `RESET` / `SET VAR $RMT_MASTER` | ✅ | 改控制器全局状态（会中止别人的运动） |
| `unprotect_http_kcl`（清 `[HTTPKCL] CMDS`） | ✅ | 控制器**全局**审查表被改，别人的执行类命令行为会跟着变 |
| `restart_workcell` / `kill_controllers` / ROBOGUIDE GUI 自动化 | ✅✅ | 直接杀别人的控制器进程 |
| 开 TP 客户端（`tbnPendant`） | ✅ | 会拿控制权 ⇒ 别人的远程运动被 `MCTL-001` 拒 |

**跨机不抢**：hp 线与本线在**两台机器**上（各自的 ROBOGUIDE 实例）⇒ 真正的并发冲突
只发生在**同一台机器的多个会话**之间（含人类手动开 ROBOGUIDE）。

## 4. 开发与验证底线

- **每次落卷全绿**：`cargo fmt --check` + `cargo clippy --workspace -- -D warnings`
  + 全量测试 + `release-gate.ps1` 11/11（打包面改动时）。
- **工具链随仓走**：`rust-toolchain.toml` 钉 channel，各机 `rustup update` 对齐；
  低于 pin 会在依赖解析阶段失败（rgx-viz 锁 rerun 0.43.2 = rustc 1.98，见 issue #1）。
- **11/11 得是真 11/11**：11 门 = 固定 6 门（fmt / clippy / test / release build /
  artifact smoke / python budget）+ 5 条 corpus 门（含 compat 假拒收回归）；corpus 门要 `RGX_CORPUS_DIR` 有真源。
  无真源的机器上脚本会打印 `PASSED (PARTIAL) - 6/11 gates ran, 5 SKIPPED`，落卷写
  「6 门绿 + 5 门 SKIP」；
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
- **跨平台路径 API 要有 POSIX 判据**（2026-12-02 实测踩到）：`.drive` / `.anchor` /
  `os.path.splitdrive` 这类**Windows 上有值、POSIX 上退化或换语义**的 API，要么不用，
  要么在同一行写 `# posix-ok: <为什么 POSIX 也没问题>`。
  判据是机器跑的：`python scripts/test_path_portability.py`（在 POSIX 环境（WSL/Linux/macOS）本地跑，
  **用 tokenize 只看代码位**——写进 docstring 不算命中，免得被人 `# noqa` 关掉）。
  ⚠ 教训的形状是「本地 Windows 全过、POSIX 才红」：**改完的脚本要在 POSIX 环境亲跑**
  （本仓 = WSL `python3`），别只在本机验。（GitHub Actions CI 已移除（#95），不再依赖 ubuntu runner 代跑。）

### 4.1 离线脚本测试清单（发版必跑 / 开发自测 / 需控制器 SKIP）

`scripts/gate_core.py` 在固定 6 门后追加**离线脚本测试组**（`OFFLINE_SCRIPTS`，
发版必跑；逐脚本打印完整输出 + `PASS/FAIL/SKIP scripts/<name> rc=<n>` 与末段汇总，
任一 FAIL ⇒ 门禁 FAIL；**不计入原 11 门计数**，原固定 6 门/语料 5 门的判据不变）。
本地调试可单独跑 `python3 scripts/gate_core.py --offline-tests-only`（不得替代发版 11 门）。
脚本统一把 stdout/stderr 设为 `UTF-8/errors=replace`，`subprocess` 显式
`encoding="utf-8", errors="replace"`（防 Windows GBK 控制台/管道 `UnicodeEncodeError`/`UnicodeDecodeError`）。

| 分类 | 脚本 | 说明 |
|---|---|---|
| **发版必跑（18）** | `test_gate_compat.py`、`test_gate_python_budget.py`、`test_package_release.py`、`test_package_release_ps.py`、`test_sweep_same_disease.py`、`test_path_portability.py`、`test_channel_iface.py`、`test_channel_lease.py`、`test_com_conn_reuse.py`、`test_lease.py`、`test_mcp_channel.py`、`test_rgx_com_identity.py`、`test_wpr_convention.py`、`test_c2_cross_seed_verify.py`、`test_c2_probe_any_config.py`、`test_c2_rg_from_probe.py`、`test_preflight_degradation.py`、`test_preflight_false_green.py` | 纯离线、无控制器/真机/网络依赖；由 `gate_core.py` 默认执行并逐脚本留痕。`test_package_release_ps.py` 需要原生 `pwsh`：Windows 有 `pwsh` 必跑，非 Windows/无原生 pwsh 时脚本明确打印 `SKIP:`（rc=0，门禁记 SKIP 并列出原因；不是 PASS）。 |
| **开发自测（1）** | `test_answer3_anchor.py` | 纯离线但依赖 Windows 屏幕 API（`ctypes.windll`），不进跨平台发版固定组；Windows 上可手动跑，WSL/Linux 不可用（缺 `windll`）。 |
| **需控制器/语料/租约 SKIP（1）** | `test_extraction_parity.py` | 需要 `kin_calib/bulk280l_all_clean.jsonl`（真源不入库）与运动租约；**不进离线固定组**。无租约或外部租约占时只跑只读对拍（readback/字段/注册名）并明确 `SKIP:` 运动段、rc=0；**不自动申请/释放真实控制器租约**。确需离线假机器人 KCL 对拍时显式 `RGX_LEASE=off python3 scripts/test_extraction_parity.py --before-ref <抽层前提交>`（`RGX_LEASE=off` 不读写真实租约）。 |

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

### 6.1 PR 的「请人看一眼」怎么写（**跨仓差异，别混用**）

两个仓的机制**不一样**，写错就等于没写：

| 仓 | 有无 Auto-Merge Gate | 「不勾 AC」的效果 | 怎么写「请人看一眼」 |
|---|---|---|---|
| **roboguide-rust（本仓）** | **没有**（`origin/main` 已无 `.github/` 目录：无 PR 模板、无 `pr-checks.yml`、CI workflow 已移除（#95 `d5a14c2`）） | **没有任何效果**——不勾也照合 | PR 正文**顶部**写一行 `REVIEW-WANTED: <一句话说该看什么>`。这是**信号**，不是闸门；合之前搜这个名字 |
| **MisakaNet** | 有（`pr-checks.yml` 的 `gh pr merge --squash --auto`） | 真能拦住 | 留一条不勾的 AC 即可 |

⚠ MisakaNet 那道闸的触发条件是**字面**匹配：不碰 `lessons/`、不碰 `workflows/`、
不是 release PR、且 body 里 `grep -c "\[ \]"` 为 **0** ⇒ body **任何位置**出现 `[ ]`
（哪怕是说明文字里的例子）都会让自动合并跳过。所以写例子时要避开那两个字符。

⚠ 也别用 `mergedBy` 反推「谁干的」：两仓的这个字段都只显示**凭据账号**
（人、各 agent 用同一套凭据跑出来同名）。能判的只有 state / merge commit / pipeline 结果；
要判断有没有人手动跑过命令，得看 timeline 里有没有 `auto_squash_enabled` 之类事件。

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
  - **issue 贴文/带反引号的长文本一律 `--body-file`**：`--body "..."` 双引号里的反引号
    会被 bash 当命令替换执行（会去执行 markdown 文件、内容被吞）——本会话踩三次（11-27）
  - Rust 工具链不在 Windows PATH，在 WSL 的 `~/.cargo/bin`；跨 shell 传参会吃掉
    `$VAR` ⇒ 命令写脚本文件再执行（11-27 §八）

## 11. 两机分工与互评（2026-11-26 生效）

> 背景：两台机器 + 多条 agent 线。**分轴 = 按「谁能拿到数据/谁独占控制器」切**，
> 不按功能好恶切。轴板真源仍是 issue #3 的评论（每天更新一次，含 push 声明）。

### 11.1 分工矩阵（当前）

| 线 | 归属 | 能拿到什么 | 主战场 | 判据 |
|---|---|---|---|---|
| **离线线** | Cindy（本机：WSL + ROBOGUIDE 机器人库，**无控制器、无语料**） | 机器人 `.def`、程序文件、代码 | `rgx-kin`（FK/IK/轨迹）、`rgx-fmt` 指令层、`rgx-cli`/`rgx mcp`、ADR、CI | 单测 + 合成夹具 + 零位恒等式 |
| **采集线** | hp-71（控制器机：ROBOGUIDE VRC + COM + `D:\roboguide-rust-data`） | 控制器、语料、Profiler、标定读数 | S4 标定采样、语料侧验证、采集器维护、工具链/文档 | 金标准差分、到达即采 |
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
- 数据只走两条路：issue 正文（小样本）或数据目录（`D:\roboguide-rust-data`）。
  **永不入库**（CLAUDE.md 红线）。
- 每次交接写清「谁在等谁」：等数据 / 等时段 / 等评审，三选一。

## 12. group / 协同模式：什么时候开、怎么切、怎么收（2026-12-01）

> §11.4 只说了「子代理只派文件隔离的活」。本节回答更上层的问：**要不要开组（多 worker
> 并行）**、**怎么切才不互相踩**、**怎么收才算真的合流**。每条都对应本仓实测过的摩擦。

### 12.1 三种形态，按性价比排

| 形态 | 组成 | 适合 | 不适合 | 成本 |
|---|---|---|---|---|
| **A. 审查扇出**（首选） | 1 个 scout（只读扫）+ N 个 reviewer（各认一条判据） | 横扫、门禁复核、发布前签收、口径过期排查 | 需要连续判断的裁决 | 低（只读、不写文件、无合并） |
| **B. 所有权分片** | lead 切目录 + 每片 1 个 worker（自带 worktree） | 文档同步、测试补齐、单 crate 内的实现 | 跨多个 crate 的重构、动内核语义 | 中（合并、rebase、门禁由 lead 扛） |
| **C. 跨仓双写** | rgx worker + mcp worker，**各写自己的仓** | 接口背书、搬迁、跨仓对拍 | 一边要改另一边的代码 | 中（协议成本高：必须走 collab 文档） |

**实测参照**（本仓 2026-12-01）：
- 两轮 preflight 横扫是**串行**做的（约 4h）；同一个活按 **A** 切成 4 条判据（假绿/口径过期/
  行尾/悬空）后，是可并行的 —— 且**互相不写同一个文件**，天然无冲突。
- `scripts/calib_channel.py` 这一天被**两条线各改一次**（hp 线补 `prev` 注册名 ABORT、本线加
  `McpChannel`）⇒ 若按 **B** 并行，必须在开工前就写清"这个文件归谁"。
- mcp 侧一笔"已修"（`ec7ee78`）**不在任何 ref 里**，而 main 上地雷还在 ⇒ 这是 **C** 缺契约的
  直接后果（见 12.3 第 2 条）。

### 12.2 文件所有权表（B 形态开工前必须先写）

样例（照抄改轴名即可，**贴进 issue 或 handoff**）：

| 归属 | 允许写 | 只读 | 备注 |
|---|---|---|---|
| worker-1（离线内核） | `crates/rgx-kin/**` | 其余全部 | 收尾必须跑 G3.1①② 两道门 |
| worker-2（CLI/格式） | `crates/rgx-cli/**`、`crates/rgx-fmt/**` | 其余全部 | 改 fmt 必须跑 tpLs 对拍 |
| worker-3（脚本/判据） | `scripts/**`、`docs/decision-queue.md` | `crates/**` | 不许动预算表数字（除结构性新增） |
| worker-4（采集/控制器） | **不并行**（单实例） | — | 开工前扫 `services.txt` mtime |

**硬规则**：一个文件**只能有一个 writer**；lead 自己也不许顺手改 worker 的片
（本仓实测：lead 顺手改最容易把"逐位对拍"的基准搞错）。

### 12.3 协作契约（六条，都可核对）

1. **一个文件一个 owner**，跨片修改必须先在挂载 issue 里说"我要动 X"；改前 `git fetch` + rebase。
2. **交接必须给可验证 SHA**：`git cat-file -t <sha>` 在**双方仓**都要过。
   （2026-12-01 教训：回执写"mcp `ec7ee78` 已修"，该提交不存在于任何 ref，而 main 上 bug 还在。）
3. **每个 worker 收尾跑自己的门**：`preflight.sh --closing` + 改动对应的门
   （改 `rgx-kin` ⇒ 金标准 + 真数据 FK；改 `rgx-fmt` ⇒ tpLs 对拍；改脚本 ⇒ 对应回归）。
   门没跑就不许说"完成"，只能写"未验证"。
4. **依赖控制器/工位的活不并行**，且开工前扫各工位 `services.txt` mtime；结束要回报释放。
5. **口径/ADR 只能单点裁**（lead 或主人）；worker 只提证据（`结论 + 可复跑命令 + 环境缺口`）。
6. **冲突处理**：谁先推谁占；后来者 rebase 之后要**验兼容性**（不是"没冲突"就算过）——
   至少确认三条：对方有没有新增带 `Dispatch(` 的脚本、有没有把文件写成 CRLF、有没有改你的判据基线。

### 12.4 启动清单（开组前照着念一遍）

```
1. 这活能切成互不写同一文件的片吗？不能 ⇒ 不开组（单会话做）
2. 每片有单独可复跑的判据吗？没有 ⇒ 先补判据，再开组
3. 文件所有权表写了吗？（12.2 的表贴进 issue）
4. 每个 worker 的"事实包"准备好了吗？（见下）
5. 收尾由谁做？（lead 做 rebase + 全量门禁 + 预算表/台账，worker 不做）
```

**事实包**（不给就会猜）：Rust 工具链**只在 WSL**、`CARGO_TARGET_DIR=/mnt/d/rgx-target`、
数据在 `D:\roboguide-rust-data\` 永不入库、`preflight.sh` 必跑、
禁改范围写成显式白名单、汇报格式 = `结论 / 复跑命令 / 期望输出 / 没验的部分`。

### 12.5 什么时候**别**开组

- **需要一句话口径的裁决**（ADR、分母怎么分、门松不松）⇒ 单点，开组只会分叉。
- **控制器 / GUI 专场**（单实例、状态机敏感）⇒ 串行，§3 说了。
- **< 30 分钟的小改** ⇒ 合流成本 > 收益（每次 rebase + 门禁都要重跑）。
- **同一份真源数据的分析**（同相减、同拟合）⇒ 并行只会互相抢文件；要并行就**先切数据**。

### 12.6 怎么判断 group 真的提效了（三个可数指标）

| 指标 | 现在的痛点 | 目标 |
|---|---|---|
| **交接返工次数** | 本日 2 次 rebase 冲突 + 1 次同文件双写 + 1 次"回执 SHA 不存在" | 每轮 ≤1 |
| **每笔落卷跑了几道门** | 有过"14 笔提交 0 次跑运动学门" | 100% 跑对应门（`preflight --closing` 会点名） |
| **等待时间** | 串行等控制器时段 / 等数据 | 明写"等什么、谁能解"（§11.3 三选一），不静默等 |

⚠ 反指标：**文档增量**。开组后 handoff/评论条数会涨，但那**不是**产出；
用「每轮落卷的产品代码笔数 / 总笔数」看（2026-12-01 那次是 2/24，被判不健康）。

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
