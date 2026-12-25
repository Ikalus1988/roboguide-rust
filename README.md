# roboguide-rust（rgx）

FANUC 专用现代 OLP 内核 —— **绞杀式替代 ROBOGUIDE（路线 B3）**。

定位：自研格式层 / 运动学 / 几何碰撞 / 可视化 / 工具链，ROBOGUIDE 在验收期降级为
**保真裁判**（golden oracle），终局目标是搬运场景的离线编程自研侧独立交付。
不与 FANUC 争 cycle time 权威性：节拍输出一律标注估算口径与误差带。

- 启动：2026-11-17（P0）
- 版本状态：`v0.2.1` 为最近已发布包（`rgx-v0.2.1-win-x64.zip`，`Cargo.toml = 0.2.1`）；相对 v0.2.0 的新增见「Windows 桌面版」与 `docs/release-notes/v0.2.1.md`。

> ⚠ **已知回归提示（v0.2.1 Latest）**：`v0.2.1` Latest 二进制（tag `v0.2.1`）的 `rgx compat` 含 #275 回归（`prog_name_underscore` 误拒 796 份真实 `.ls`）；修复 `a6fa6c7`（#277）已在 `main`，尚未进入 tag。需要 `rgx compat` 的用户请从 `main` 构建或等待 v0.2.2（发布由 owner 决定）。详见 [docs/release-notes/v0.2.1.md](docs/release-notes/v0.2.1.md)。
- 计划与验收：[docs/plan.md](docs/plan.md) · [docs/acceptance-gates.md](docs/acceptance-gates.md)
- 需求真源与变更历史（要什么）：[docs/requirements.md](docs/requirements.md)
- 仓库边界协议（真源唯一）：[docs/repo-boundaries.md](docs/repo-boundaries.md)
- 仓库规则（agent 入口）：[CLAUDE.md](CLAUDE.md) · 多 agent 协作 SOP：[docs/agent-sop.md](docs/agent-sop.md)
- 架构决策（执行后端/MCP 入口/viz 范围）：[docs/architecture-decisions.md](docs/architecture-decisions.md)
- 误差带与已知偏差（G3.5 草稿）：[docs/error-bands.md](docs/error-bands.md)
- 本体自碰撞口径：[docs/self-collision.md](docs/self-collision.md)
- 可达性检查：[docs/reach.md](docs/reach.md)
- 构型串（Config）口径：[docs/config.md](docs/config.md)
- 使用与接入（人话版：双击批扫 / `emit ls` / 工作台 `rgx-gui` / `.rrd` 回放 / MCP 接入）：[docs/mcp-guide.md](docs/mcp-guide.md)

## 仓库结构

```
crates/
  rgx-fmt/    文件格式层：.ls 读写 / .tp 解析 / .sv 六种 / 备份目录契约   (P1)
  rgx-kin/    运动学内核：DH 参数库 / FK / IK / 插补 / 节拍估算        (P3 渐进替换)
  rgx-geom/   几何与碰撞：连杆网格 / BVH / 接触+穷举双模式            (P2)
  rgx-drive/  golden schema + 差分（控制器通信**冻结**，走 roboguide-mcp） (P1)
  rgx-viz/    可视化与工作台：rgx-gui（Bevy+egui）/ Studio 无头业务层 / rerun 回放 (P2)
  rgx-cli/    命令行入口：门禁复跑 / 差分对拍 / 工具链                (P0 起)
docs/         计划、验收判据、边界协议、运动学模型口径（kin-model.md）
```

## 能力边界（跨平台）

`rgx` 是**纯离线内核**：Windows / Linux / macOS 单一二进制，**零 ROBOGUIDE 许可、零 COM、零 `ktrans.exe` 依赖**。

| 能力 | rgx（离线） | roboguide-mcp（在线，Windows）|
|---|---|---|
| `.ls`/`.tp`/`.sv` 解析、批量扫备份 | ✅ | — |
| FK/IK/可达/限位/碰撞/差分 | ✅（未对拍机型自带 `calibrated=false`）| — |
| 生成 `.ls`（`rgx emit ls`） | ✅ 可编译+可注册+可离线校验 | — |
| 程序体检一页结论（`rgx check`） | ✅ 三态 PASS/FAIL/INCOMPLETE | — |
| `.rrd` 回放（Rerun Viewer） | ✅（golden 报告；`rgx-replay` 写真实 TCP 轨迹 `tcp_space`/`tcp_cursor` + `joint_space` 对照） | — |
| 桌面 3D 工作台 `rgx-gui`（Studio） | ✅（`--features workbench`；占位线框 3D：教学场景 / `.ls` 直读回放 / 点位 Undo+导出前 diff / TCP 拖动快 IK 红黄绿反馈） | — |
| 建工位/灌程序/起停/读状态/TP/DI 信号/录屏 | ❌ 不进离线包 | ✅ |

> **交付顶格不是「能跑」**：ASCII 装载器注册的程序跑到 `END` 即 `ABORTED`（实测），只有原生 `.TP` 能跑运动。
> 边界协议的单一真源：[docs/repo-boundaries.md](docs/repo-boundaries.md)；用法与自救：[docs/mcp-guide.md](docs/mcp-guide.md)。

## 数据政策（重要）

本仓库在 **GitHub（当前 private，一律按公网口径管）**，只放代码与合成夹具。产线备份语料、INC 金标准、
workcell 二进制样本一律存本地真源 `D:\roboguide-rust-data\`，不入库（.gitignore
已兜底）。合成夹具确需入库时放 `tests/fixtures/` 并在 PR 说明。

## 快速开始

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

发版门禁（**同一条判据，两个入口**，避免双份脚本漂移）：

```bash
bash scripts/gate.sh                  # Linux / macOS / WSL（与 pwsh 版同一份 gate_core.py）
pwsh scripts/release-gate.ps1         # Windows
bash scripts/gate.sh --require-corpus # 采集机签收：语料门 SKIP 判 FAIL
```

发包：Windows 用 `pwsh scripts/package-release.ps1`（默认打入本机 `ktrans.exe` + `BUNDLED.txt`；
公网/无 ktrans 用 `-NoKtrans`）；Unix/WSL 用 `bash scripts/package-release.sh`
（产物集合差异是**已知未对齐**，见发包流程）。

## Windows 桌面版

> ⚠ **已知回归提示（v0.2.1 Latest）**：`v0.2.1` Latest 二进制（tag `v0.2.1`）的 `rgx compat` 含 #275 回归（`prog_name_underscore` 误拒 796 份真实 `.ls`）；修复 `a6fa6c7`（#277）已在 `main`，尚未进入 tag。需要 `rgx compat` 的用户请从 `main` 构建或等待 v0.2.2（发布由 owner 决定）。

### 已发布 v0.2.1（`rgx-v0.2.1-win-x64.zip`）

下载资产与校验：
- `rgx-v0.2.1-win-x64.zip` — 28,244,333 B — sha256 `09791931d18dea90edc925d7daa85704d97e923667324228ee6a2c733149d9c9`
- `SHA256SUMS` — 同时列出包内 `rgx.exe` / `rgx-gui.exe` / `ktrans.exe` 的 sha256
- 版本说明：[docs/release-notes/v0.2.1.md](docs/release-notes/v0.2.1.md)

解压后双击 **`rgx-gui.exe`**（与 `rgx.exe` 同目录即可）：

- 常用四机型 **210F / 280 / 360 / 400L** 快捷选机（自动扫本机 `Robot Library`）；
- 载入 `.def` / `.ls` / moves.json 或内置演示，占位线框 3D 播放；
- 点位滑杆改点 → 保存弹窗导出 `.ls` / `moves.json`；
- 一键体检（调 `rgx check` 同源，红/黄/绿 = FAIL/INCOMPLETE/PASS）；
- `rgx-gui.exe --version` / `--help` 可用于无头冒烟。

> 发包流程与检查单：[docs/release-process.md](docs/release-process.md) · 版本说明：[docs/release-notes/v0.2.1.md](docs/release-notes/v0.2.1.md)

### v0.2.1 新增（相对 v0.2.0）

`v0.2.1`（`Cargo.toml = 0.2.1`）在 v0.2.0 之上新增以下能力：

- **原生文件选择/保存对话框**（`rfd`，仅 `workbench` feature）：模型 `.def` / 程序 / `traj.jsonl` / 网格 / rig 载入与保存位置选择，保留手填框兜底；
- **三套零依赖教学场景**：正常搬运（绿 · PASS）/ 碰障碍（红 · FAIL）/ 越界（黄 · WARN+FAIL，不算 PASS）；`INCOMPLETE` 黄灯同样绝不冒充 `PASS`；
- **`.ls` 直读 → FK 3D 轨迹回放**：进程内走共享 `rgx-fmt` 解析器 + `rgx-kin` FK（J/L/C 常见语法；PR/偏移/帧表/% 速度等复杂语法报错并回退 `rgx` CLI 子进程）；
- **点位编辑**：Undo/Redo（Ctrl+Z / Ctrl+Y 或 Ctrl+Shift+Z）、导出前 `.ls` diff 预览、程序名实时规范提示与导出拦截（建议 `RGXDEMO01`）；
- **实时 TCP 拖动**：拖动 `X/Y/Z/W/P/R` 触发快 IK（`PreparedModel` + `solve_early` + 球壳预拒），毫秒级红/黄/绿可达与障碍碰撞反馈；以当前关节角为种子就近选支，近奇异/构型变化标黄；障碍模型走 `rgx-geom` BVH + TCP 标记球，缺障碍模型显示黄 `INCOMPLETE` 而非 PASS；
- **无头冒烟**：`cargo run -p rgx-viz --bin rgx-studio-selftest` 扩为 13 步（不需要显示器和 Bevy）。

> v0.2.1 边界：仍是**占位线框**（不做真模型着色渲染/厂商 CAD）；无头 selftest 与 Release 性能门为本地证据，真显示器窗口手感仍需实机复核。旧条目中 C2 残留 / C1 / C3 / C6 / Rerun 嵌入 / Mac 发版仍后置。

### 历史版本 v0.2.0（`rgx-v0.2.0-win-x64.zip`）

> v0.2.0 已发包范围冻结：占位线框（不做真模型着色渲染）；C2 残留 6 点 / C1 / C3 / C6 /
> Rerun 嵌入 / Mac 发版均后置。内网包随包带 `ktrans.exe`（许可提醒见包内 `BUNDLED.txt`）。
> 历史发布说明：[docs/release-notes/v0.2.0.md](docs/release-notes/v0.2.0.md)

⚠ 本机无真源语料时脚本会打 `RELEASE GATE PASSED (PARTIAL) - N/11 gates ran, M SKIPPED`
——**SKIP ≠ PASS**，落卷只能写「N 门绿 + M 门 SKIP」；签收机跑 `--require-corpus` / `-RequireCorpus` 让 SKIP 判 FAIL。

常用命令：

```bash
cargo run -p rgx-viz --bin rgx-studio-selftest   # Studio 无头冒烟（13 步；无需显示器与 Bevy）
cargo run -p rgx-viz --features workbench --bin rgx-gui -- [--model <def>] [--program <ls|moves.json>] [--traj <jsonl>] [report.json|dir]...
rgx mcp                             # MCP 工具服务（stdio；当前 15 个离线 MCP 工具（其中 14 个只读、emit_ls 可选落盘），表见 docs/mcp-guide.md）
rgx emit ls <moves.json> --name RGXDEMO01 --joint-speed 100% --config "N U T, 0, 0, 0" --out <file.ls>   # 生成 .ls（写法见 docs/mcp-guide.md）
rgx plan <program.ls> --obstacle <mesh.json>   # 程序 → 轨迹采样 → 刀尖碰撞（CLEAR/COLLIDING）
rgx selfcheck <program.ls> --model <M> --robot-mesh <rig.json>   # 本体自碰撞（CONTINUOUS / 干涉对）
rgx kin cfg "N U T, 0, 0, 0"                     # 构型串解析/比较（推导走显式约定）
rgx reach <program.ls> --model <M>              # 可达性（OK / WARN 多圈解 / FAIL 不可达）
rgx kin ik <model> --pose x,y,z,w,p,r --config 'N U T, 0, 0, 0'   # 按解支选解（约定未对拍时自带标记）
rgx kin augment --samples <kin_calib.jsonl> --model <M> --transforms <transforms.json> \
  --limits-file <limits.json> --robot-mesh <rig.json> --out <variants.jsonl> --report <report.json> --json
  # Mimic 式示教扩增（issue #8）：刚体变换族生成空间变体；逐变体过滤可达/限位/J2+J3 耦合/自碰，
  # 拒绝原因结构化（判据+帧）；输出沿用 kin_calib JSONL 并附扩增前后覆盖直方图对照；
  # 判据1「仿真侧摆姿回读」本轮为离线 FK/IK 等价替代（pending_real_readback=true，待实机/仿真确认）
rgx kin selrate --samples <jsonl> --model <label|def>   # IK 选解一致率（G3.1 分母；支命中/解一致分开报）
rgx check <program.ls> --model <M> [--robot-mesh <rig.json>] [--obstacle <mesh.json>]  # 程序体检一页结论（PASS/FAIL/INCOMPLETE）
rgx check <dir|files...> --model <M> [--robot-mesh <rig.json>] [--obstacle <mesh.json>] [--jobs <N|auto>] [--json]  # 目录/多文件并行全检表（FAIL > INCOMPLETE > PASS；INCOMPLETE 不计入 PASS）
rgx check <dir> --model <M> --compat --json     # 批量体检并附带 RG 装载器兼容判据（任一份不可装载压成 FAIL）
rgx compat ls <program.ls> [--name <PROG>] --json   # 单文件 RG 装载器兼容判据（与 rgx mcp compat_ls 同源）
rgx compat scan <dir|file> [--baseline <json>] --json   # 批量兼容扫描；--baseline 对比登记基线，新增拒收即 exit 1（机器可读 baseline_diff）
rgx scan <dir|file> --json                      # 备份保真扫描（.ls/.tp/.sv 解析保真/字节验证/全量 issues；与 rgx mcp scan 同源性逐字段一致）
rgx studio apply --ops <file|-> [--project <file>] --out-project <file> --emit-ls <file> [--json]   # 受控 StudioOp 事务补丁（与 rgx mcp studio_apply_ops 同源）
rgx golden validate <file>          # 金标准校验（rgx-golden/v0.1）
rgx golden diff <a> <b> [jt] [ct]   # 轨迹差分（默认运动起始对齐，P0 口径 0.5°/15%）
rgx fmt roundtrip <file-or-dir>     # .ls 解析+逐字节往返横扫（语料级）
rgx kin cfit --in <kin_calib.jsonl>                     # 从 (关节角,构型串) 反解构型约定（留出验证把门）
python scripts/selection_report.py --samples <jsonl> --model <def>   # 约定+一致率一条命令（采集侧用）
```
