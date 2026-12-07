# 产品定义重梳：我们要做的是一个「代替 ROBOGUIDE 的 Rust 软件」

> **本文是 [docs/requirements.md](requirements.md) 的展开与论证；需求真源在后者。**
> 日期：2026-12-07｜角色：规划者（产品定义层；不覆盖执行层 `docs/prd-2026-12-07.md`）
> 背景：上一版 PRD 把交付物偷换成了「CLI + MCP 工具面 + 跨平台打包」，偏离了用户真正的需求——**用户要的不是一堆没有实体的命令行和 MCP 接口，而是一个用 Rust 重写、能代替 ROBOGUIDE 的真实软件产品，现阶段只把一小部分核心能力继续依托 ROBOGUIDE。**

### 一页骨架（6 句话先看主干，v5 重定重心：3D 仿真 + 编辑器是主体）
- **这是什么软件**：一个**开源、可二次开发**（`LICENSE-MIT` + `LICENSE-APACHE`，纯函数 Rust 内核）、有真实可双击打开原生窗口（像 RoboDK）的 **3D 机器人仿真与离线编程编辑器**；能载入机器人模型、驱动它动起来并在 3D 里看到实时位置，**生成 `.ls`/`.pc` 只是输出功能之一（不是主体）**，MCP 只是给 AI 留的侧门。
- **人怎么用**：双击打开纯 Rust 原生窗口 → 载入机器人模型与工位场景 → 在 3D 里驱动机器人按程序运动、看清空间位置与真实 TCP 轨迹 → 编辑点位与源码并导出 `.ls` → 点按钮秒级查可达/限位/碰撞红黄绿体检。
- **Agent 怎么用**：走同一 Rust 内核暴露的 CLI/MCP 侧门，与人共享同一份工程和同一套判据，做起草/批扫/对拍副驾驶。
- **哪一小部分仍借 RG**：① 官方编译与原生 `.TP` 真运动执行（F90③）；② 权威节拍 Profiler 与 125 Hz 伺服遥测；③ `.frw` 工位镜像与选项；④ TP 屏专有交互（伺服使能/重生成）；⑤ 厂商机型 CAD（`*.csb`）与限位资产（引擎开源、资产用户自带）。
- **第一个里程碑（`M1-Software`，v5 重排）**：不懂命令行的工程师双击可开 → **载入机器人模型并看到它在 3D 空间中的位置** → **机器人按程序 FK 驱动动起来（+ 时间轴与真实 TCP 轨迹）** → 编辑点位并导出合规 `.ls` → 一键红黄绿体检 → 3D 预览与 Agent 侧门同源一致。
- **决策分流**：产品实体与边界问题（Q1–Q4）归口 [docs/requirements.md](requirements.md) §1.6（Q1=C、Q2=A 已答；Q3 提出随包带依赖待签许可边界；Q4 待答），本文不替用户选；纯仓内文档/排期纠偏在附录标明裁定状态。

---

## 一、ROBOGUIDE（RGCore）到底是干什么的？（先把「被替代对象」说透）

**一句人话**：ROBOGUIDE 是 FANUC 官方的**工业机器人离线编程与仿真桌面软件**（Windows 程序，[roboguide-mcp/README.md](file:///C:/Users/Eric%20Jia/roboguide-mcp/README.md#L18)），平时工程师靠它不用碰真机器人，在电脑上建虚拟车间、写/改程序、检查会不会撞、算大概节拍，最后把程序下发给产线真机。

### 1.1 ROBOGUIDE 实际上包含 6 块能力

| 模块 | 工程师拿它干什么（人话） |
|---|---|
| **1. 工位（Workcell）** | 建一个虚拟车间：放一台虚拟机器人、工装夹具、障碍物，管理机器人备份还原 |
| **2. 程序（TP / KAREL）** | 查看、编写、修改机器人的运动与逻辑程序（`.LS` 文本源码 / `.TP` 二进制 / `.PC` KAREL） |
| **3. 示教器（TP 虚拟面板）** | 仿真手持示教器屏幕与按键，用于菜单设置、伺服使能、手动点动、单步试跑 |
| **4. 编译与下载** | 把文本源码编译成控制器能跑的格式，灌入虚拟控制器或下发到现场真机 |
| **5. 离线检查与仿真** | 检查点位够不够得着（可达性）、有没有超轴限位、会不会撞夹具/撞自己（碰撞）、估算单圈节拍（Profiler） |
| **6. 虚拟控制器运行与联调** | 真正启动一套 FANUC 虚拟控制器内核（`frvirtual.exe`），跑程序、看报警、查变量、接 I/O 信号 |

### 1.2 正面回答用户追问：「有没有编译器的界面？怎么写代码？纯自然语言吗？」

- **FANUC 世界本来就没有 C/C++ 那种 IDE 编译器**。工程师平时「写代码」只有两种方式：① 在示教器屏上逐行点选指令和示教点位；② 直接编辑 **TP ASCII 源码（`.LS` 文本）**。所谓「编译」，是控制器（或 WinOLPC 的 `ktrans`）把文本转成控制器内部可执行格式。
- **这对新软件意味着什么**：
  - 人类用户**不能也不该**被逼着只靠自然语言跟 Agent 盲聊来改机器人程序；
  - 新软件**必须给人类一个看得见、打得开的界面**：能打开备份或 `.LS` 程序、像编辑器一样查看/修改点位与指令、点按钮做体检与碰撞检查、直观看到 3D 轨迹；
  - **自然语言（Agent）是副驾驶，不是唯一驾驶舱**——人既可以自己点界面改，也可以让 Agent 在旁边帮忙起草程序、批量修改、跑校验，然后人直接在界面里复核结果。
- **仓内已有边界事实**（[docs/architecture-decisions.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L6-L21) ADR-001）：
  - `rgx`（本仓 Rust）负责**离线、确定性、毫秒级**的计算引擎（解析 `.ls/.tp/.sv`、生成 `.ls`、FK/IK 运动学、碰撞检测、轨迹采样、差分对拍、节拍估算）；
  - `roboguide-mcp`（邻仓 Python，实查已有 5 条通道、57 个 MCP 工具、329+ 提交，[roboguide-mcp/docs/prd.md](file:///C:/Users/Eric%20Jia/roboguide-mcp/docs/prd.md#L3-L48)）负责**与本机 ROBOGUIDE 虚拟控制器通信**（真跑程序、编译/灌入、读 `$PR`/帧表/报警、采 125 Hz 伺服与 Profiler 遥测）。

---

## 二、这个软件对人类和 Agent 分别是什么形态？（实体优先）

**一句人话**：**软件本体是一个能双击打开的桌面程序（Windows `.exe` / macOS `.app`）**。人类直接打开软件干活；Agent 通过同一套 Rust 内核暴露的 CLI/MCP 侧门介入。**MCP 只是软件给 AI 留的接口，绝不是软件本身。**

### 2.1 双受众产品形态矩阵

| 维度 | 人类工程师（主形态：软件实体） | Agent / 自动化脚本（侧门：接口） |
|---|---|---|
| **打开什么** | 双击桌面软件实体（如 `rgx-studio.exe` 或单文件 `rgx.exe` 自动打开界面） | 调用同一个内核提供的 `rgx` CLI / `rgx mcp`（stdio 或本地 HTTP 桥） |
| **看到什么** | 左侧工程/备份树、中间 `.LS` 源码与点位表 + 3D 机械臂/轨迹/碰撞高亮视口、右侧体检报告（红/黄/绿，清清楚楚标出哪一行超限或碰撞） | 结构化 JSON 载荷（状态、错误码、逐点误差、碰撞采样点、合规 `.ls` 文本） |
| **怎么写/改程序** | ① 直接在界面编辑 `.LS` 文本或修改点位坐标/关节角；② 或在内置对话/外部 Agent 下达意图生成草稿，人一眼审完再保存 | 调 `emit_ls` 生成 `.ls` 草稿，或改点位 JSON 交内核重算 |
| **怎么知道能不能用** | 点一下「体检」按钮，秒级出结论（可达/限位/碰撞/缺失项）+ 3D 红标定位问题点；需要真控制器复核时点「送去 RG 复验」 | 调 `check_program` / `validate_chunk` 拿机器判据（`PASS`/`FAIL`/`INCOMPLETE`） |
| **二者关系** | **人类拍板、看实体、做最终交付** | **Agent 干脏活累活（批扫、起草、对拍），与人看的是同一份工程与同一套判据** |

### 2.2 与现有 ADR-002 的核对（是否仍成立、要不要修订）

- **结论**：ADR-002 的**内核纪律成立**（人类界面、CLI、MCP **必须共享同一套 Rust 纯函数内核**，禁止写两套解析/计算逻辑），但**定位表述必须修订**。
- **为什么必须修订**：原 [ADR-002](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L23-L38) 标题写「`rgx mcp` 是一等公民入口」，在本会话执行中直接导致团队把「扩充 MCP 工具」当成了产品主体、而把人类软件实体边缘化。
- **修订建议**：改为 **「Rust 内核为唯一真源；桌面软件界面是人类的主实体，CLI/MCP 是 Agent 与脚本的同源接口——无实体的接口不构成完整产品交付」**。

### 2.3 正面回答「软件界面怎么做？」（Q1 已拍板 = C：纯 Rust 原生窗口 + ALSA 订正）

> **正式决定（2026-12-07）**：用户已拍板 **Q1 = C（纯 Rust 原生窗口）**，原 A/B/C 三选一已收口，不再推进 Web/Tauri 壳。
>
> **⚠ ALSA 障碍订正（诚实修正，同记 [docs/requirements.md](requirements.md) §1.8）**：Lead 此前把 C 的代价说重了，此处订正。2026-12-07 在 WSL 实测 `cargo build -p rgx-viz --features workbench --bin rgx-gui` 耗时 254s 失败于 `alsa-sys-0.3.1`（`pkg-config --libs --cflags alsa`，`Permission denied os error 13`），经实查**并非 C 路线的硬障碍**：
> 1. **`bevy 0.20.1` 的 `default` features 含 `"audio"`**（Lead 实查 `~/.cargo/registry/src/*/bevy-0.20.1/Cargo.toml`）⇒ ALSA 来自可选的 `bevy_audio`，改 `default-features = false` + 按需开功能即可彻底关掉；
> 2. **`eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2` 已经在本机依赖树里**（由 `rerun = "=0.43.2"` 带入），且**三者都不依赖 `alsa`**（Lead 实查）⇒ `egui/eframe` 路线**零音频税**。

在 **Q1 = C** 下，纯 Rust 原生窗口拆为两条子路线：

| 子路线 | 技术栈 | 优势 | 已知代价 / 短板 | 决策状态 |
|---|---|---|---|---|
| **C1（首站）** | **`egui 0.36.2` / `eframe 0.37.0` + `wgpu 30.0.2`** | 依赖已在本机依赖树里；**零音频税**；**零 Bevy 大版本升级税**；编译与包体显著轻于 Bevy | 3D 场景管线需自建；egui 的 Windows 中文 IME 是已知短板（见 [p2-workbench-charter.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/p2-workbench-charter.md) §六） | **Lead 裁定：先走 C1**（依赖已在树里、零音频税、无 Bevy 升级税） |
| **C2（备选）** | **`Bevy 0.20.1`（`default-features = false`，关掉 `audio`）** | 3D 渲染与场景管线上限最高（大场景高帧率） | 每次大版本升级代价 **2–4 人周**（见 [p2-workbench-charter.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/p2-workbench-charter.md) §六） | **备选**：仅当 C1 后续 3D 场景管线代价过高时再评估切入 C2 |

*(原候选 A Tauri、B 单文件内嵌本地 Web 未选用；D 纯 CLI+`.rrd`+MCP 已被用户否决。深度时序回放仍可一键导出 `.rrd` 借用 `rgx-replay` / Rerun Viewer，13.45s 已编通。)*

#### ⚠ 与现有 ADR-003 的关系（由「直接封死」改为「需修订措辞」）

1. **仓内历史打架**：[docs/p2-workbench-charter.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/p2-workbench-charter.md)（11-24）立项了纯 Rust 桌面工作台，而 2 天后的 [ADR-003](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L40-L54)（11-26）把 `rgx-viz` 冻结为只读预览并禁做表单/IME/报表。
2. **ADR-003 修订口径（需修订措辞）**：
   - **放开**：允许**纯 Rust 原生桌面窗口作为人类主实体**（承载工程浏览、`.LS` 查看/编辑、体检/碰撞报告与 3D 预览，先走 C1 `egui/eframe`）；
   - **继续禁止**：继续禁止在纯 Rust 里**手搓中文 IME**（正视 egui 历史短板，不在 Rust 里造输入法轮子）与**禁止再开报表工作站**。

---

## 三、用户原话逐句拆解为可验收的产品定义

> 原话：**「用户需要的是重构一个软件，这个软件是 Rust 写的，然后代替 RG，然后就是在现有情况下，有一小部分核心依赖还是用 RG 的，这么一个需求。你得有个软件呀。」**

### 3.1 「一个软件」——它的实体长什么样？

一个给工程师发出去就能直接打开干活的安装包/绿色目录（**不要求用户装 Rust、不要求用户配 Python 环境、不要求用户背命令**）：

```text
RGX-Studio/                          # 软件交付目录（或安装包）
├── rgx-studio.exe  (Mac: .app)      # 软件实体入口：双击打开图形界面（同时内置 CLI/MCP 能力）
├── rgx.exe         (可选合并为单文件) # 命令行与 Agent（MCP）入口，与界面共享 100% 同一 Rust 内核
├── models/         (用户自配目录)    # 机型定义（-3d.def）/ 限位表 / 连杆网格（厂商资产不随公网包分发）
└── README.md / LICENSE-*            # 使用说明与开源许可
```

- **双击打开第一屏看到什么**：不是黑框闪退，也不是让用户手输 JSON——是一个**三栏工作台**：① 左栏打开备份目录 / `.LS` / `.TP` 文件列表；② 中间看 `.LS` 源码 + 点位表 + 3D 机械臂轨迹预览；③ 右栏一键点「体检 / 查碰撞 / 导出 `.LS`」，结果用中文红黄绿卡片展示。

### 3.2 「Rust 写的」——哪些必须是 Rust，哪些允许借用？

| 层级 | 语言 / 技术归属 | 为什么 |
|---|---|---|
| **核心 OLP 引擎（必须 100% Rust）** | `rgx-fmt`（格式解析与 `.ls` 生成）、`rgx-kin`（FK/IK/构型/插补/节拍估算）、`rgx-geom`（BVH 与碰撞窄相）、`rgx-drive`（金标准差分） | 决定软件的速度（毫秒级）、确定性、零运行时依赖与跨平台（Win/Mac/Linux）能力，是替代 RG 的核心资产 |
| **软件原生窗口层（纯 Rust，Q1 已拍板 C）** | **Lead 裁定先走 C1：`egui 0.36.2` / `eframe 0.37.0` + `wgpu 30.0.2`**（备选 C2：`Bevy 0.20.1` 关 `audio`）；深度时序回放可一键导出 `.rrd` 调用 Rerun Viewer | 展示层不碰核心算法，全部调 Rust 内核；C1 依赖已在本机树里、零音频税、零 Bevy 升级税（若后续 3D 管线代价过高再评估 C2） |
| **在线 RG 联动桥（允许借用现有 Python 桥）** | 外部调用已有 `roboguide-mcp`（或后续按协议通信，引用不合并） | `roboguide-mcp` 已踩平 5 条通道与 57 个工具（ADR-001）；Rust 内核保持零 Windows COM 污染，没装 RG 的电脑照样能用全部离线功能 |

### 3.3 「代替 RG」——分能力替代矩阵（标清怎么算替掉了）

| ROBOGUIDE 能力 | 归属决策 | 怎么算「替掉了」（可验收判据） | 当前进度（已核实） |
|---|---|---|---|
| **1. 打开/扫描备份与程序（`.ls/.tp/.sv`）** | **✅ `rgx` 替代** | 任意备份目录秒级解析零丢失；`.ls` 1162 对 / `.tp` 527 件对拍 mismatch=0（G1.1/G1.2） | **内核已过门**；缺图形界面浏览 |
| **2. 查看与编辑点位/TP 源码（`.ls`，输出功能之一，非主体）** | **✅ `rgx` 替代** | 界面可看/改点位与 `.ls` 并联动 3D，导出满足 7 条字节/语义硬约束且零点位丢失 | **未完成**（`emit ls` 待落 + 界面未建；`.ls` 生成器用户已有，只作编辑器输出项） |
| **3. 可达性 / 关节限位 / 奇异面检查** | **✅ `rgx` 替代** | 单程序一页体检（含 `$PR` 表与帧表），与 RG reach 对拍一致率 ≥98%（G2.2）；330L FK 1226/1226、280L 留出选解 100%（G3.1①②） | **内核已可用**（缺真机型限位表数据与 G2.2 RG 100 点对拍） |
| **4. 轨迹回放 / 3D 仿真可视化与碰撞检测（主体核心，R7）** | **✅ `rgx` 替代** | 载入机器人模型 + FK 驱动按程序运动 + 真实 3D TCP 轨迹 + 碰撞 20/20（G2.1）高亮；真实连杆由用户合法导入（公网仓用合成臂） | **FK/真实 TCP 已有**（`rgx-kin::fk::forward` 330L 1226/1226 过门）；**渲染层待建**（可嵌 `rerun 0.43.2` `native_viewer`）；**glTF 导入待补**（`rgx-geom/src/import.rs` 当前仅 STL/OBJ，并行 worker 补齐中） |
| **5. 离线节拍估算** | **🟡 `rgx` 替代（估算级）+ 暂借 RG（权威级）** | 离线输出带误差带的估算值（目标 G3.3 ≤7%）；最终交付级权威节拍仍以 RG Profiler 为准 | **未建模**（缺速度包络与 CNT 混合模型，当前只能假定时长） |
| **6. 备份管理与漂移审计** | **🟡 暂不重复造轮子（复用 checker / `roboguide-mcp`）** | 按 `repo-boundaries.md` 归 `ai-robot-backup-checker`（管理型 UI）与 `roboguide-mcp` | 邻仓已成熟 |
| **7. 控制器编译（`.ls → .tp/.pc`）与可执行运行** | **🔗 暂借 RG（经 `roboguide-mcp`）** | 送入虚拟控制器 `COPY`/`LOAD` 编译并在 `PRGSTATE.DG` 验真动（注：F90③ 实证只有原生 `.TP` 能跑运动） | 邻仓已打通通道（本机需装 RG） |
| **8. 备份建虚拟工位 / 示教器 TP 屏 / 模拟 DI 信号 / 录屏** | **🔗 暂借 RG（经 `roboguide-mcp`）** | 仅在装有 ROBOGUIDE 的 Windows 机上作为可选「在线联动」能力调用；离线机明确置灰不可用 | 邻仓部分可用（缺镜像样本/SNPX 未验/无录屏） |
| **9. 真机直连控制与安全配置（DCS/Mastering）** | **⛔ 暂不碰** | 安全红线：不做 DCS/Mastering 写、不绕过授权、无物理安全护栏不直控真机 | 明确红线（[roboguide-mcp/README.md](file:///C:/Users/Eric%20Jia/roboguide-mcp/README.md#L254)） |

### 3.4 「有一小部分核心依赖还是用 RG」——具体是哪 5 块，为什么不自己写？

| # | 仍依赖 RG 的核心模块 | 为什么现在不自己写（具体可讨论理由，不是一句“太难”） | 未来有没有可能替换？ |
|---|---|---|---|
| **1** | **官方程序编译与真运动执行（`.tp` 二进制生成 / `ktrans` / `frvirtual.exe`）** | **无替代品 + 控制器硬边界**：F90③ 3 次实测证实经 ASCII 注册的程序 `RUN` 即 `ABORTED`，只有原生 `.TP` 能真跑运动；`ktrans.exe` 是 FANUC 闭源 Win32 工具 | `.kl → .pc` 固定模板子集未来可自研 `kl2pc`（远期）；原生 `.tp` 写入与控制器运行期只能靠 RG/控制器 |
| **2** | **权威节拍（Profiler）与 125 Hz 伺服/减速机寿命数据** | **专有算法**：FANUC 内部加减速、前瞻队列、CNT 转角混合与伺服动力学完全闭源；本仓红线已钉死「不与 FANUC 争节拍权威性」 | 自研只能做到「带误差带的估算」；想追平权威唯一路径是商业采购 FANUC RCS（RRS-1，报价未核实） |
| **3** | **虚拟工位镜像创建与运行（`.frw` / `fromimg.bin`）** | **闭源校验 + 许可绑定**：`.frw` 校验和 48 种常见算法全证伪，外改必被 RG 判负；虚拟控制器镜像与软件选项受 FANUC 授权体系管控，本仓明确不破解许可 | 不可绕过；离线侧走「自有工位格式 + 导入 STL/glTF」自建离线场景（G2.4），不伪造 `.frw` |
| **4** | **示教器 TP 屏专有交互（如伺服使能开关 / 选项重生成向导）** | **协议层无入口**：实测控制器变量与 KCL 层无伺服使能入口、无重生成 API，只能靠 RG 界面触发 | 在离线软件里不需要“仿真示教器”；只有真要调虚拟控制器时才借 `roboguide-mcp` |
| **5** | **厂商机型 CAD 与官方限位资产（`-3d.def` / `.csb` / 真实连杆模型）** | **版权与数据合规**：属于 FANUC 厂商数据，公网仓绝不可内置分发 | 软件提供开放导入接口，由用户从自己合法安装的 ROBOGUIDE 目录读取或导入 STL/OBJ |

### 3.5 「你得有个软件呀」——第一个让人说「这是软件了」的里程碑（`M1-Software`，v5 按 3D 仿真主体重排）

> 判据：拿给一位**不懂命令行、不懂 MCP 的 FANUC 机器人工程师**，把软件拷到 Windows 电脑上，按「3D 仿真 + 编辑器为主体、程序导出为输出之一」的优先级跑完下面 **6 件事**，才算「有了第一个软件」：

| # | 里程碑验收项（v5 重排顺序） | 怎么验（机器/人工可判定） |
|---|---|---|
| **1. 双击可开** | 双击纯 Rust 原生窗口入口（先走 C1 `egui/eframe`）直接打开界面，**无需敲任何命令行、无需先装 Python/Rust、窗口不闪退** | 干净 Windows 机器双击启动成功，3 秒内出现主界面 |
| **2. 载入机器人模型并看到空间位置（3D）** | 在原生窗口内嵌 3D 视口（可嵌 `rerun 0.43.2` `native_viewer`）载入连杆网格与场景，看到机器人当前姿态与 TCP 所在空间位置 | 载入合成臂（glTF/GLB 补齐后）或用户导入网格，3D 相机可旋转缩放且 TCP 坐标与 `rgx-kin::fk::forward` 一致 |
| **3. 机器人按程序动起来（FK 驱动 + 时间轴）** | 打开 `.ls` / 备份程序，由 `rgx-kin::fk::forward` 驱动机器人连杆沿程序运动、绘制**真实 3D TCP 轨迹**并支持时间轴播放/拖动 | 打开 `tests/fixtures/program_synth.ls` 与真实备份均正常解析（零点位丢失），时间轴拖动时连杆位姿与真实 TCP 实时同步 |
| **4. 编辑点位并导出 `.ls`** | 在编辑器修改点位或指令（3D 实时反映变化），点「导出 `.ls`」保存满足 7 条离线硬约束的文件（含 `--positions-to-pr` 逃生口） | 导出文件通过 `emit` 全部离线断言（CRLF / 无关节 CONFIG / `UT≥1` / 关节角误差 ≤`1e-3°` / `pos_blocks_seen == positions.len()`） |
| **5. 一键体检（红黄绿）** | 选定机型（`.def`）和可选夹具，点「开始体检」，界面出中文红/黄/绿报告（可达/限位/碰撞/缺失项），明确标出问题行与点位 | 与 CLI `rgx check --json` 同源一致，缺输入时诚实标 `INCOMPLETE` 不谎报通过 |
| **6. 3D 预览与 Agent 侧门同源** | 同一个开源纯函数 Rust 内核同时服务原生窗口与 CLI / `rgx mcp`，人与 Agent 读到逐字段一致的轨迹与体检结论 | `rgx mcp` 冒烟与窗口内展示的 TCP / 体检结论逐字段一致（R6 二次开发纯函数 API 成立） |

---

## 四、在这个新定义下：本会话已做的活哪些成立、哪些要重排？

| 事项 | 判定 | 理由与处理建议 |
|---|---|---|
| **已闭合的 Rust 内核（`rgx-fmt`/`rgx-kin`/`rgx-geom`/`rgx check`）** | **✅ 完全成立（继续当核心地基）** | 这些正是代替 RG 的「引擎」，不是白干；只是缺了一个壳让人类直接用上 |
| **A0 修复 `gate_core.py`（`CARGO_TARGET_DIR`）** | **✅ 完全成立（立刻收完）** | 无论软件实体长什么样，门禁不能在正确构建用法下假红；麦尖 ds 正在收口，完成后 Lead 复跑留证 |
| **A2 `rgx-fmt::emit`（离线 `.ls` 生成纯库）** | **✅ 核心成立（降级 CLI 花活，保留纯库）** | 软件要能「写/导出程序」，底层必用 `rgx-fmt::emit`（7 条硬约束 + `--positions-to-pr` + 单位度断言全部有效） |
| **PR #17（跨平台可移植与 `RGX_CORPUS_DIR`）** | **🟡 地基成立，合并时机听用户拍板** | 跨平台不坏事，但在用户明确「先做 Windows 软件实体还是 Win+Mac 同步」前，不必继续往 Mac 独立发版细节投入精力 |
| **`rgx mcp` 扩充至 10 工具（原 B 轨）** | **⚠ 定位降级，本会话暂缓大扩** | MCP 是软件的**Agent 侧门**（现有 7 工具已够演示侧门存在），在「软件实体（界面）」连技术栈都还没拍板前，把本会话主力全砸去扩 MCP 属于**方向错配** |
| **原 `prd-2026-12-07.md` §B.5「人腿 = CLI + .rrd + MCP 桥」** | **❌ 偏题，由本文取代定调** | 那节回答的是「没界面怎么凑合」，不是「怎么做出一个软件」；保留其中实测证据（Rerun 13.45s / Bevy WSL 254s ALSA 失败），但产品定调以本文为准 |
| **A4 `scripts/package-release.sh`（纯 CLI 跨平台发包）** | **⏸ 暂停** | 软件主体还没定，打一个只有 CLI 的 zip/tar.gz 发给用户只会再次印证「这不是软件」 |
| **issue #18 的 7 条细项拍板** | **🔄 重写降维（见 §五）** | 原 7 条过于工程细节（CF Worker / REA / ktrans 宿主），用户明确反馈「太细了，不是主要的」；需先回答主干问题，细节由团队内部消化 |

---

## 五、把 issue #18 的 7 条改写成「用户视角」的 4 个拍板问题

> **说明**：以下 4 个问题全部用人话、**不预设答案**，覆盖了软件主体 + 原 issue #18 的真实产品分歧；至于 `ktrans` 放哪台机、用不用 REA 辅助查编码、门禁脚本怎么写这类内部工程细节，待下面 4 题拍定后由团队按红线自行落定，不再拿细枝末节消耗用户精力。

### 问题 1（最核心）：这个「代替 RG 的 Rust 软件」，第一版实体你要哪种形态？
- **✅ 已答（2026-12-07）：C（纯 Rust 原生桌面窗口）**。
  - 用户原话：「C：纯 Rust 原生窗口（egui/Bevy）—— 周期最长，且本机实测编译卡在系统音频库」。
  - **ALSA 订正与子路线**：实查 `bevy 0.20.1` default features 含 `"audio"`（可 `default-features = false` 关闭），而 `eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2` 已在本机依赖树且无 `alsa`——系统音频库并非障碍。C 拆为 **C1（`egui/eframe + wgpu`）** 与 **C2（Bevy 关 `audio`）**。
  - **Lead 裁定：先走 C1（`egui/eframe`）**（依赖已在树里、零音频税、无 Bevy 升级税；若后续 3D 场景管线代价过高再评估 C2）。详见 [docs/requirements.md](requirements.md) §1.5 / §1.8。

### 问题 2（平台节奏）：先集中做出 Windows 主力软件，还是从第一版就 Windows + Mac 同步发版？
- **✅ 已答（2026-12-07）：A（Windows 优先）**。
  - 用户原话：「A（推荐）：先把 Windows 主力版做出来（可顺带联动本机 RG），Mac 只保能编译不坏，暂不单独打 Mac 发版包」。
  - **工程后果**：原生窗口实现只保证 Windows（Win32 / `egui-winit`）；**Mac 只保「能编译不坏」仍是硬要求**（严禁把 Win-only API 进内核）；issue #18（Mac 独立发版）降级为后续阶段，PR #17 已合并的跨平台地基保留；Windows 版可顺带联动本机 `roboguide-mcp`（形态待 Q4 拍定）。详见 [docs/requirements.md](requirements.md) §1.9。

### 问题 3（离线输出边界，对应原 #18 A1/B4/B5）：没装 RG 的电脑上，软件导出 `.ls` 文本程序够不够，还是必须离线自己编出 `.pc`？
- **🟡 用户提出第三种做法（待签许可边界）**：
  - 用户原话：「你可以发包的时候把相关的依赖打包进去，不就行了吗？」。
  - **Lead 评估**：
    1. **技术上可行**：`ktrans.exe` 是独立 Win32 工具（`D:\program\roboguide\WinOLPC\bin\ktrans.exe`），随包带上即可在没装 ROBOGUIDE 的 Windows 机编 `.pc`。
    2. **两条硬约束（Lead 不能替用户决定，必须待用户签字）**：
       - **① 许可**：`ktrans` 是 FANUC 闭源专有二进制，在**公网包**里再分发等于分发厂商专有软件，违反本仓「公网口径、不绕授权」红线（issue #18 非目标亦明确不破解/绕过 FANUC 许可）⇒ **建议拆两条线**：**公网包**只带开源 `rgx` 自己（不含任何 FANUC 二进制）；**公司内部包**（内网构建/共享）在公司具备 ROBOGUIDE 席位许可的前提下可带 `ktrans` ⇒ **⏳ 待用户明确一句：公司内部包带 `ktrans` 是否在许可范围内**。
       - **② 平台**：`ktrans` 是 Win32 PE，Mac 用不了 ⇒ 与 Q2=A（Windows 优先）一致，不构成矛盾。
    3. **概念澄清**：用户真正要的「运行一个机器人模型、看到它在哪」**不需要 `ktrans`**——`ktrans` 只管把程序编成控制器能跑的形式，**3D 仿真全在 `rgx` 内核里做**（FK/IK/碰撞/轨迹）；真正需要「随包附带或用户导入」的是 **3D 资产（连杆网格 + 工位模型）**，不是编译器。详见 [docs/requirements.md](requirements.md) §1.6 / §1.10。

### 问题 4（与 RG 的衔接方式）：那「一小部分仍用 RG 的能力」，在新软件里怎么联动？
- **选项 A（软件内一键联动）**：在 Windows 版新软件里直接放「送去本机 RG 跑一圈 / 查真机状态」按钮，后台自动调现有的 `roboguide-mcp`；没装 RG 的电脑上这几个按钮自动置灰，其余离线功能照常可用。
- **选项 B（两套工具文件接力）**：新软件保持 100% 纯离线（不连任何外部服务），只导入/导出 `.ls` 和报告文件；需要动 RG 时另开 `roboguide-mcp` 或 ROBOGUIDE 处理。
- **不拍会怎样**：决定新软件主界面要不要设计「在线控制器连接栏」，以及是否需要微调 ADR-001 的跨仓调用形态。

---

## 六、给 Lead 的「下一步该干什么」与「立刻该停什么」

### 一句话产品下一步
**继续暂停纯 CLI/MCP 侧门扩张与 Mac 独立发包；Q1=C（纯 Rust 原生窗口，Lead 裁定先走 C1 `egui/eframe`）与 Q2=A（Windows 优先、Mac 保编译不坏）已拍定，待用户逐条答完 Q3/Q4 并签字 §七 ADR-003 修订稿后，即刻落盘 ADR 修订并启动 Windows 版 `M1-Software` 实体研发。**

### 现有排期处置清单（避免继续在错方向沉没工时）

| 动作 | 具体工程项 | 原因 |
|---|---|---|
| **🛑 立刻暂停** | **B 轨大扩 `rgx mcp`（从 7 工具扩到 10 工具、精修描述、做 Cindy HTTP 桥）** | 用户已明确否决“没实体的 MCP 交付”；主体未成型前继续打磨侧门是方向错配 |
| **🛑 降级后续阶段** | **A4 `scripts/package-release.sh`（纯 CLI 跨平台发包）与 issue #18（Mac 独立发版）** | Q2 已拍板 **A（Windows 优先）**；PR #17 已合并、跨平台地基成立（硬守 Mac 编译不坏），暂不单独打 Mac 发版包 |
| **🟢 已厘清（改走 C1）** | **先前把 `rgx-gui`（Bevy）在 WSL 的 ALSA 失败当成硬障碍** | 实查 Bevy 关掉 `audio` feature 即可避免 ALSA，且 Q1 已定 C、**Lead 裁定先走零音频税的 C1（`egui/eframe`）**，不再硬啃 ALSA |
| **✅ 仅做最小收尾（不白干的纯底座）** | **① A0 修完 `scripts/gate_core.py::_rgx_release_bin()`（麦尖 ds 在收口，修完由 Lead 复跑取证）**<br>**② 若有余力只落 `rgx-fmt::emit` 纯函数库（不堆 CLI/打包外壳）** | 门禁不能在 `CARGO_TARGET_DIR` 下假红；`.ls` 写出内核是所有软件实体形态的必用底层，零浪费 |

---

## 七、ADR-003 修订稿（待用户签字）

> **说明**：本节为可直接替换 [docs/architecture-decisions.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L40-L54) 中原 ADR-003 正文的完整修订草案；**当前不直接修改 `docs/architecture-decisions.md`**，待用户签字后由 Lead 统一落卷提交。

```markdown
## ADR-003：原生桌面窗口作为**人类主实体**（2026-12-07 修订：用户拍板 Q1=C 纯 Rust 原生窗口、Q2=A Windows 优先）

> 取代原 2026-11-26 版「`rgx-viz` 范围收敛为极简 3D 预览」。

**背景**：原 ADR-003（2026-11-26）冻结 `rgx-viz` 范围时，产品主体形态尚未定论，
「禁做表单/编辑器」顺手把**人类操作实体**一并封死，导致仓库长期只剩命令行与 MCP，
与用户真正要的「一个用 Rust 写的、能双击打开代替 ROBOGUIDE 离线能力的软件」直接冲突。
2026-12-07 用户逐条拍板 **Q1 = C（纯 Rust 原生窗口）**、**Q2 = A（Windows 优先）**；
同时依赖实查证实先前 WSL 编 `rgx-gui` 卡在 `alsa-sys` 源于 `bevy 0.20.1` 默认开启
`"audio"` feature（Lead 实查 `~/.cargo/registry/src/*/bevy-0.20.1/Cargo.toml`），
而 `eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2` 已在本机依赖树中且零 `alsa` 依赖，
纯 Rust 原生窗口不存在音频库硬障碍，因此修订本决策的边界与判据。

**决策（修订后）**：
1. **允许建立纯 Rust 原生桌面窗口作为人类主实体**：采用 `egui/eframe + wgpu`（用户拍板 Q1=C；
   Lead 裁定先走 **C1 = `egui/eframe + wgpu`**，零音频税且无 Bevy 每次大升级 2–4 人周的维护税，
   若后续 3D 场景管线代价过高再评估 **C2 = Bevy 关掉 `audio` feature**），承载工程/备份浏览、
   `.LS` 查看与编辑、体检/碰撞报告展示及 3D 预览。
2. **继续禁止在纯 Rust 里手搓 IME / 输入法**：`egui` 的 Windows 中文输入法为已知历史短板
   （原文出处：`docs/p2-workbench-charter.md` §六「Windows 中文输入（IME）｜egui IME 历史短板」；
   注意该历史短板指 `egui` 而非 `Bevy`），窗口侧只使用系统 IME 或在初期交互中回避，
   禁止在纯 Rust 中自研输入法组件。
3. **继续禁止再开一个报表工作站**：面向多备份管理与审计的报表工作站归
   `ai-robot-backup-checker` 的管理型 UI 领地（见 `docs/repo-boundaries.md`），本仓不重复造轮子。
4. **继续允许并保留 `rgx-viz` 只读 3D 预览与既有回放**：保留机械臂姿态、轨迹幽灵线、
   碰撞高亮的只读 3D 预览及 `rgx-replay`（rerun）回放能力（G2.3 判据仍在用）。
5. **三端同源约束（落实 ADR-002 修订）**：人类主实体（原生窗口）、Agent 侧门（CLI / `rgx mcp`）、
   离线内核（Rust 纯函数）**必须三端同源**——任何离线能力先在 Rust 内核写成可单测纯函数，
   再分别被原生窗口与 CLI/MCP 调用，严禁在 UI 层另写一套解析或计算逻辑。
6. **平台节奏约束（落实 Q2=A Windows 优先）**：原生桌面窗口的交付与交互只保证 **Windows**
   （Win32 / `egui-winit`）；**Mac 侧只保证「能编译不坏」**（暂不做 Mac UI 适配与独立发版），
   但「Mac 能编译不坏」是硬要求——**严禁将 Windows-only API 引入 Rust 离线内核**。

**怎么判**：
- **内核零 Win-only 污染**：离线内核 crate（`rgx-fmt` / `rgx-kin` / `rgx-geom` / `rgx-drive` 等）
  不得出现 Windows-only API，跨平台编译检查（CI / `cargo check` 与 PR 审查清单）必须保持通过。
- **三端结果逐字段一致**：原生窗口与 CLI / `rgx mcp` 对同一工程与点位输入产出**逐字段一致**的
  校验与导出结论（复用既有 JSON 对拍机制）。
- **IME 不自研**：窗口 crate 内不得引入自研输入法/候选窗组件（PR 人工审查把关）。
- **可双击实体门槛**：Windows 产物可**双击打开、3 秒内出主界面**，无需敲命令行或安装
  Rust/Python（对应 `M1-Software` 判据 1）。

**回滚方式**：
- 若原生窗口路线（C1 `egui/eframe`）研发成本超预期（超过 **2 人周**仍无法产出可用主窗口），
  回退到「原生窗口只做只读预览 + CLI/MCP 为主」并重新评估实现方案；
  但**不得回退到「完全没有人类界面」**（用户已明确否决纯 CLI/MCP 无实体交付）。
```

---

## 附录：与现有仓库文档的冲突清单（按拍板权分流）

### A. 与用户拍板题关联的冲突（已归口 [docs/requirements.md](requirements.md) §1.6 / §1.7）

| 现有文档 / 条款 | 与用户新定义的关系与处置 | 关联拍板题（见 `requirements.md` §1.6） |
|---|---|---|
| **[ADR-003](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L40-L54)**（`rgx-viz` 冻结为只读预览，禁做表单/IME/报表） | **需修订措辞**（不再是直接封死）：允许**原生桌面窗口作为人类主实体**（Windows 优先、三端同源）；**继续禁止**在纯 Rust 里手搓 IME 与禁止再开报表工作站；**完整修订稿见本文 §七（待用户签字）** | **Q1 已答 = C、Q2 已答 = A** |
| **[p2-workbench-charter.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/p2-workbench-charter.md)**（11-24，押注 Bevy+egui M1–M4） | 方向与 Q1=C 一致；ALSA 已证非障碍（`bevy` 关 `audio` 即可），但首站栈按 **Lead 裁定**切为先走 **C1（`egui/eframe + wgpu`）**，C2（Bevy 关 `audio`）作 3D 管线代价过高时的备选 | **Q1 已答 = C**（§1.8 已订正 ALSA 代价） |
| **GitHub issue #18**（Mac 独立发版 7 条细项） | **已降级为后续阶段**：Q2 拍板 Windows 优先，PR #17 已合并的跨平台地基保留且硬守 Mac 编译不坏；离线 `.pc` 边界仍待 Q3 | **Q2 已答 = A**（见 `requirements.md` §1.9）+ **Q3**（待答：离线交 `.ls` 还是也要编 `.pc`） |
| **[ADR-001](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L6-L21)** 的软件内联动形态 | 原则不冲突（仍不重写控制器通信）；Windows 优先使就近调本机 `roboguide-mcp` 成为可行选项，具体联动形态待 Q4 拍定 | **Q4**（待答：软件内一键联动 RG vs 两套工具文件接力） |

### B. 仓内纠偏裁定（不阻塞用户，可立即执行）

| 现有文档 / 排期项 | 问题 | **裁定 / 状态** |
|---|---|---|
| **[ADR-002](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/architecture-decisions.md#L23-L38)**（`rgx mcp` 是一等公民入口） | 措辞易误导团队把 MCP 当产品本身，淡化软件实体 | 修订措辞为「Rust 内核为唯一真源；原生桌面软件界面是人类主实体，CLI/MCP 是 Agent 侧门，三端同源」——**措辞修订已随 Q1 落地** |
| **[prd-2026-12-07.md](file:///C:/Users/Eric%20Jia/roboguide-rust/.cindy-worktrees/keen-hawking/docs/prd-2026-12-07.md)** 本会话排期 | 按旧口径把主力排给 B 轨大扩 MCP 工具与 A4 纯 CLI 跨平台打包 | **建议 Lead 裁定**：保留该文档作技术资产参考（不覆写）；本会话立即暂停 B 轨大扩 MCP、A4 纯 CLI 发包与硬修 Bevy ALSA，仅收口 A0 `gate_core.py`（及可选 `rgx-fmt::emit` 纯库） |
| **ADR-001 补注**（若 Q4 选软件内联动） | 需明确「桌面壳可调 `roboguide-mcp`，但 Rust 离线内核仍零 COM」 | **建议 Lead 裁定**：待 Q4 拍定后在 ADR-001 补一句话，不破离线内核零依赖红线 |
