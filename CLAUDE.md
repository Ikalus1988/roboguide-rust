# rgx 仓库规则（agent 必读入口）

> 多 agent / 多会话协作细则见 **[docs/agent-sop.md](docs/agent-sop.md)**（SOP 手册）。
> 本文件只放硬规则；细则、流程、速查表都在 SOP 里。

## 动手前必读（顺序固定）—— **跑一遍 `scripts/preflight.sh`，不要只靠读**

```bash
bash scripts/preflight.sh              # 开工：三件套/最新 handoff/git 状态/issue 认领/记忆约定
bash scripts/preflight.sh --closing    # 收尾：多查「改了 crates ⇒ 该跑哪道门」+ handoff 日期 + Refs
```

> **为什么写成一个脚本**（2026-12-01 自曝）：这些约定原先只写在文档里，结果那一轮会话
> 连续漏了五件——14 笔提交 0 次带 issue 号、改了 13 个 `rgx-kin` 文件一次没跑运动学门、
> `memory/YYYY-MM-DD.md` 与 `PROGRESS.md` 都不存在、MisakaNet 遇错一次没查。
> 根因不是记性，是**没有任何机器检查**：光读文档，人和 agent 都会在第一个具体技术问题
> 出现后把它挤到背景里。⇒ 凡是要"记得做"的事，必须有能跑出 PASS/FAIL 的检查点。

1. [docs/plan.md](docs/plan.md) —— P0-P3 时间线与里程碑
2. [docs/acceptance-gates.md](docs/acceptance-gates.md) —— 门禁判据（G0-G3）真源
3. [docs/repo-boundaries.md](docs/repo-boundaries.md) —— 边界协议（真源唯一）：
   pc2kl3 / tp_sm / tpLs.js 均为**引用不合并**，各有归属仓库

**提交要挂载 issue**：改 `crates/` 的提交在 body 末尾带 `Refs: #2`
（[docs/commit-convention.md](docs/commit-convention.md)）。`preflight.sh --closing` 第 ⑨ 项会查。

## 红线（违者回滚）

- **数据政策**：本仓按**公网对外**口径管（即便当前 GitHub 上是 private，也当公开面
  对待，不许靠权限兜底）。只放代码与合成夹具。产线备份、金标准、语料、workcell
  二进制真源在 `D:\roboguide-rust-data\`（.gitignore 兜底），**永不入库**。
  合成夹具确需入库放 `tests/fixtures/` 并在提交说明中声明。
  **公网开源示例资产白名单**：仅公网开源许可（BSD/MIT/Apache-2.0 等，须带完整
  `LICENSE` 文本与来源说明）的示例网格可入 `examples/`，且须非门禁依赖、单包
  ≤1MB；厂商私有 `.csb`/`.def`/产线数据/金标准/语料一律禁入。
- **未推历史不乱推**：push 前过一遍横扫（无数据文件/无密钥/无绝对路径泄漏
  到不该去的地方），外发动作（push/Release）按 SOP §6 拍板口径。
- **不许悬空**：验收项不一致必须归因归档（采集口径 or 实现 bug），不许留
  「待观察」。

## 门禁底线（每次落卷全绿）

- **工具链随仓走**：`rust-toolchain.toml` 是唯一真源，各机 `rustup update` 对齐；
  低于该 channel 会在依赖解析阶段失败（rgx-viz 锁 rerun 0.43.2 = rustc 1.98，
  见 issue #1）。改工具链 = 同时改 `rust-toolchain.toml` + `Cargo.toml` 的
  `rust-version`。
- `cargo fmt --check`、`cargo clippy --workspace -- -D warnings`、
  全量测试套件绿；打包面 `release-gate.ps1` 11/11。
- **11/11 有前提**：固定 6 门（fmt / clippy / test / release build / artifact smoke /
  python budget）+ 5 条 corpus 门（tpcheck / tpbytes / crosscheck / golden selfcheck /
  compat 假拒收回归）共 11 门；corpus 门需要 `RGX_CORPUS_DIR`（默认 `D:\roboguide-rust-data`）里有真源。
  无真源的机器上脚本会打印 `PASSED (PARTIAL) - 6/11 gates ran, 5 SKIPPED`，**这不叫 11/11**，
  落卷必须写清是「6 门绿 + 5 门 SKIP」；发版/签收必须在采集机上跑 `-RequireCorpus` 让 SKIP 判 FAIL。
- **改 rgx-fmt** → 必跑 tpLs.js 对拍（G1.1 零丢失口径）。
- **改运动学** → 必跑金标准差分（`rgx golden selfcheck` 基线在）。
- 修 bug 先根因后改测试；不 hack 测试/夹具/mock 换绿。

## ☁️ 云端大脑（网页版 AI 当外部算力）

长文档、长代码、疑难推敲这类**超出本地模型单步深度上限**的活，**先加载技能 `gwb-cloud-brain`**
（装在 `~/.agents/skills/gwb-cloud-brain/`，本机已就绪），**不要自己手写浏览器脚本**去驱动网页版 AI。

- **四步**（`~/ego/gwb-toolkit/gwb.py`）：
  `switch on` → `ask --file <brief> --slug <slug>` → 把 `gwb-ask.payload.mjs` 作为 `ego-card`
  插件 `ego_run` 的 script 传入（末段带 `final:true`）→ `reclaim`。
- **数据政策不变**：本仓按**公网对外**口径管。外发前必须过 `gwb.py guard`（总闸 + 密钥/手机号/
  绝对路径扫描）；**产线真源、金标准、语料、workcell 产物一律不许进 brief**。
- **不许绕过闸**：脚本侧是 fail-closed 的（无凭证 / 正文被改 / 命中红线 ⇒ 页面都不开）；
  绕过去等于没有安检。ego 脚本走 `ego_run`，输出在 **stderr**（stdout 恒为空）。
- **每个 ego 空间必 `task.finish({keep:[]})`**：残留空间 ≈150MB 且**永不自动回收**。
- **短问短答**走 `gas-bridge` 插件（ChatGPT 临时聊天，面板一键关闭外发）。两个额度池互为备份，都留着。
- 细则见技能 `references/pitfalls.md`（9 条网页端实测陷阱：任务模式开关只在首页、发送后 URL 滞后、
  0 宽隐藏框吞输入、evaluate 15s 超时、CSP 挡 evaluate……）。

## 多 agent 协作（细则在 SOP）

- 软件轴按 crate 分线并行；**控制器/GUI 远征永远单线程专场**。
- 用 ROBOGUIDE/控制器前：跨会话发消息申请时段（一问一答），并扫
  各工位 `services.txt` mtime 确认无人在写。
- 每条工作线挂一个 issue 编号当挂载点；战报挂 issue，handoff 留结论。
- 交接/落卷写 `docs/handoff-YYYY-MM-DD.md`（三段式：战报+判据+待办）。

## 命名与口径

- 金标准 robot_model 字段是采集 CLI 标签（非真机名），对拍口径以
  `docs/g23-sampling.md` 一类协议文档为准。
- 节拍输出一律标注估算口径与误差带（不与 FANUC 争 cycle time 权威性）。
