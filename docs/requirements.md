# rgx 需求真源与变更历史

> **本文件是「用户到底要什么」的唯一真源。**
> 需求沟通一旦澄清、范围一旦变化，**必须落到本文件并在此追加一条变更历史**——
> 不许只留在会话、聊天记录或本地笔记里。
> 关联：产品定义展开与论证见 [product-definition-2026-12-07.md](product-definition-2026-12-07.md)；
> 执行层计划见 [prd-2026-12-07.md](prd-2026-12-07.md)；
> 架构决策见 [architecture-decisions.md](architecture-decisions.md)；边界见 [repo-boundaries.md](repo-boundaries.md)；
> 与 RG 对拍协议见 [rg-diff-protocol.md](rg-diff-protocol.md)；
> 每日战报见 `docs/handoff-YYYY-MM-DD.md`；可分发快照见 [release-notes/](release-notes/)。

---

## 一、产品定义（v24，2026-12-11）

### 1.1 用户原话（**逐字，不要改写**）

> 「用户需要的是重构一个软件，这个软件是 Rust 写的，然后代替 RG，然后就是在现有情况下，
> 有��小部分核心依赖还是用 RG 的，这么一个需求。你得有个软件呀。」

> **2026-12-07 追加原话（重定产品主体）**：
> 「我希望这个替代版是一个开源的，然后我可以在上面做二次开发。不仅仅是能生成 LS 或者 PC，
> 你至少有个编辑器，让人类用户能够**运行一个机器人模型**，就像窗口一样的那种，
> **能看得到机器人所在的位置**，就像 RoboDK 这样的。这个需求考虑到了吗？
> 不会说是只是最后只生成了一个什么 LS 文件生成器啊、PC 文件生成器啊，
> **这个我现成已经有了，我不需要这个东西啊。**」

### 1.2 拆成七件要定的事（R1–R7；v5 重定主体：3D 仿真 + 编辑器是主体）

> **核心纠偏（v5）**：**产品主体 = 一个能载入机器人模型、驱动它动起来、在 3D 里看到它所在位置、还能编辑点位的开源软件（像 RoboDK）**；**程序生成器（`.ls` / `.pc`）只是软件的输出功能之一，不是主体**（用户已有现成的 `.ls` 生成器，不需要再做一个纯文件生成器）。

| # | 需求要素 | 含义 | 状态 |
|---|---|---|---|
| R1 | **「一个能载入机器人模型并运行 3D 仿真的软件」** | 交付物是**能双击打开、可载入机器人模型并做 3D 仿真与点位编辑的原生桌面软件实体**（像 RoboDK），不是无实体 CLI/MCP，也不是纯 `.ls`/`.pc` 文件生成器 | ✅ 形态已拍板 **C（纯 Rust 原生窗口）**，Lead 裁定先走 **C1（`egui/eframe`）**；**平台节奏 = Windows 优先**（Q2=A，见 §1.5 / §1.8 / §1.9） |
| R2 | **「Rust 写的」** | 离线内核、运动学/碰撞/仿真、程序生成、校验裁判必须是 Rust（跨平台 / 确定性 / 零许可）；**在线与控制器侧继续用 RG** | ✅ 与 [ADR-001](architecture-decisions.md) 一致 |
| R3 | **「代替 RG」** | 逐项能力矩阵：rgx 替代 / 暂借 RG / 暂不碰，每格带判据（以 3D 仿真 + 编辑器为主体） | 🟡 矩阵已补齐，待确认（见 §1.4） |
| R4 | **「一小部分仍用 RG」** | 明确是哪几块，每条给「为什么不自己写」的可讨论理由 | 🟡 5 块清单已补齐，待确认（见 §1.4） |
| R5 | **「你得有个软件呀」** | 有一个人能说「这是软件了」的里程碑 `M1-Software`，以 3D 载入/驱动为主线 | 🟡 判据已按 3D 仿真主体重排为 6 条（见 §1.5），形态 **C1** + **Windows 优先** |
| **R6** | **「开源 + 可二次开发」**（v5 新增） | 仓根已采用 **`LICENSE-MIT` + `LICENSE-APACHE` 双许可**（许可侧已满足）；**可二次开发**要求 Rust 内核 API 干净可复用（纯函数、零隐藏副作用、引擎开源、厂商资产用户自带导入） | 🟢 许可已具备；内核纯函数 API 纪律并入需求层与 ADR 审查 |
| **R7** | **「3D 仿真能力」**（v5 升为主体核心） | 「运行一个机器人模型 + 看得到机器人所在的位置」= **载入连杆网格 + FK 驱动 + 真实 TCP 轨迹 + 3D 相机视口 + 点位编辑** | 🟡 FK/真实 TCP 已有且过门；渲染层（`rerun native_viewer`）待接；glTF/GLB 导入缺口正补齐（见 §1.10） |

### 1.3 已核实的事实（讨论的地基，不是猜测）

**ROBOGUIDE（RGCore）是什么**：FANUC 的离线编程/仿真软件（Windows 桌面程序）。包含
工位（workcell＝虚拟机器人+场景）、程序（TP）、示教器 TP 面板、编译与下载、
碰撞/节拍/干涉检查、真机下载。
出处：`roboguide-mcp/README.md:18,44-46`。

**「有没有编译器界面」——这条可能颠覆直觉**：
**FANUC 自己就没有 IDE。** FANUC 世界的「写代码」＝写 **TP ASCII 源码**（`.LS`/`.TP` 文本）或在示教器屏上点；
「编译」＝控制器（或 `ktrans`）把 ASCII 源码编成可执行程序。
⇒ **「编译界面」这个形态本身就是 FANUC 的形态**；`rgx emit ls` 生成的正是同一种东西。
⇒ **rgx 该替代的是「离线编程与校验」这一段**，不是去替代「控制器侧的编译 / 下载 / 真机」。
⇒ 这与 [ADR-001](architecture-decisions.md)（rgx 只做离线确定性部分，控制器通信走 roboguide-mcp）一致。

**仓内既有边界**：
- [ADR-001](architecture-decisions.md)：`rgx` 只做离线、确定性、毫秒级；让机器人真动 / 编 `.tp` / 采 Profiler
  ⇒ 走 `roboguide-mcp`（已有 5 条通道、57 个工具、329 次提交）。
- [ADR-002](architecture-decisions.md)：`rgx mcp` 是一等公民入口（人类与 Agent 共用同一内核）。
- [ADR-003](architecture-decisions.md)：`rgx-viz` 冻结为只读预览；**报表 / 参数编辑 / 日志筛选交给
  终端、Web 前端或 Agent**；不新增表单工作站与 IME 类功能。

### 1.4 R3 / R4：能力矩阵（v2 已补齐判据与理由；展开论证见 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) §三）

> 每格带「判据」（怎么算替掉了 / 怎么算借 RG）。本会话已拍板全离线、不占控制器，涉及控制器实测的验证项排入后续控制器窗口。

| RG 的能力 | rgx 替代 | 暂借 RG | 暂不碰 | 判据 |
|---|---|---|---|---|
| 备份与程序解析/批扫（`.ls/.tp/.sv`） | **✓ `rgx-fmt` / `rgx scan`** | | | 任意备份目录秒级解析零丢失；`.ls` 1162 对 / `.tp` 527 件对拍 mismatch=0（G1.1/G1.2） |
| 工位（workcell）建模与镜像创建 | 🟡 自有离线场景（G2.4） | **✓ `.frw`/镜像** | | 离线侧用 STL/OBJ/glTF 自建场景（G2.4 位姿互导 ≤0.5mm/0.1°）；`.frw` 校验和 48 种算法全证伪，外改判负，虚拟工位镜像创建暂借 RG |
| 程序编辑与导出（TP ASCII 源码 `.ls`，**输出功能之一，非主体**） | **✓ `rgx emit ls` + 界面编辑** | | | 在 3D/点位编辑器修改后导出 `.ls`，满足 7 条字节/语义约束 + 正向关节角数值断言（容差 ≤`1e-3°`）+ `pos_blocks_seen == positions.len()`，附 `--positions-to-pr` 逃生口 |
| 程序校验（可达/限位/奇异/碰撞） | **✓ `rgx check`** | | | 三态结论 `PASS`/`FAIL`/`INCOMPLETE`（缺输入标 `SKIPPED` 不谎报）；碰撞 20/20（G2.1）；FK 1226/1226 & 留出选解 100%（G3.1①②）；待补真机型限位表与连杆 STL |
| **3D 仿真 / 机器人模型驱动与轨迹可视化（主体核心，R7）** | **✓ 原生窗口 3D（`rerun native_viewer`）+ `rgx-kin` FK** | | | **FK/真实 TCP 已有**（`rgx-kin::fk::forward`，330L 1226/1226 过门）；**渲染层待建**（可嵌 `rerun 0.43.2` `native_viewer`）；**glTF/GLB 导入待补**（见 §1.10）；目标为载入机器人模型、FK 驱动运动、真实 3D TCP 轨迹 + 碰撞高亮（G2.3） |
| 编译（ASCII → 可执行）与真运动执行 | | **✓ 控制器 / `ktrans`** | | F90③ 3 次实测证实 ASCII 注册的程序 `RUN` 即 `ABORTED`，只有原生 `.TP` 能跑运动；`rgx emit ls` 顶格是「可离线校验 + 可编译 + 可注册」；`kl2pc` 见 Q3 |
| 下载到控制器 / 模拟 DI / 录屏 | | **✓ `roboguide-mcp`** | | 仅在装有 RG 的 Windows 机经 `roboguide-mcp` 联动；离线机置灰不可用 |
| 示教器 TP 屏交互 | | **✓ `roboguide-mcp`** | | 协议层无伺服使能与重生成入口；经典 TP 自动化在 `roboguide-mcp`（26 态状态机，iHMI 已放弃） |
| 虚拟控制器运行时（VRC） | | **✓ `frvirtual.exe`** | | 许可绑定 + FANUC 闭源实时系统，不自研 |
| Profiler / 伺服遥测（L10） | | **✓ `roboguide-mcp`** | | 125 Hz 伺服/减速机寿命采集链已在 `roboguide-mcp` 踩平 |
| 节拍估算 | **✓（带误差带估算）** | **✓（权威级）** | | 离线输出带误差带估算（目标 G3.3 ≤7%）；**不与 FANUC 争 cycle time 权威性** |
| 真机直控 / DCS / Mastering 写 | | | **✗ 暂不碰** | 安全与合规红线：不做 DCS/Mastering 写、不绕过授权、无物理安全护栏不直控真机 |

**「一小部分仍用 RG」的 5 块清单与理由**（R4，逐条给可讨论理由）：

| # | 借用的块 | 为什么现在不自己写（具体理由） |
|---|---|---|
| 1 | **官方编译与原生 `.TP` 真运动执行** | **无替代品 + 控制器硬边界**：F90③ 3 次实测只有原生 `.TP` 能跑运动；`ktrans.exe` 为闭源 Win32 工具；`kl2pc` 全量自研收益与节奏待 Q3 拍板 |
| 2 | **权威节拍（Profiler）与 125 Hz 伺服遥测** | **专有算法**：FANUC 加减速/前瞻/CNT 混合与伺服动力学闭源，本仓红线不争节拍权威（追平权威唯一路径是商采 RCS）；采集链已在 `roboguide-mcp` 踩平 |
| 3 | **虚拟工位镜像与运行（`.frw` / VRC）** | **闭源校验 + 许可绑定**：`.frw` 校验和 48 种算法全证伪；虚拟控制器与选项受 FANUC 授权管控，不破解许可 |
| 4 | **示教器 TP 屏专有交互** | **协议层无入口**：伺服使能开关、选项重生成无变量/KCL 接口；GUI 自动化已有 `roboguide-mcp` 26 态状态机，重写不增能力 |
| 5 | **厂商机型 CAD 与官方限位资产** | **版权与数据合规**：`-3d.def`/`.csb`/真实连杆属厂商资产，公网仓绝不内置分发，由用户从合法本地目录导入 |

### 1.5 R1 / R5：软件形态与第一个里程碑

**形态候选（用户已于 2026-12-07 拍板 Q1 = C）**：

| 候选 | 实体形态 | 能覆盖 | 代价与事实（已订正，见 §1.8） | 与 ADR-003 关系 |
|---|---|---|---|---|
| **A. 独立桌面壳（Tauri + Web UI + Three.js）** | 标准 `.exe` / `.app` 原生独立窗口 | 全覆盖（文件树/编辑/中文 IME/体检/3D/可选联动 RG） | 2–4 人周；需 WebView2/WebKit + 前端构建 | 未选用 |
| **B. 单文件 `rgx.exe` + 内嵌本地网页 GUI**（`127.0.0.1` 弹浏览器） | 单文件 EXE，双击即开浏览器工作台 | 看结果 / 跑流程 / 改 `.ls` / 轻 3D / 导 `.rrd` | 1–2 人周；零系统图形库税 | 未选用 |
| **C. 纯 Rust 原生桌面窗口（`egui/eframe` 或 Bevy）—— ✅ 已拍板（2026-12-07）** | 独立原生 `.exe`（零 Web） | 全覆盖离线软件实体；分两条子路线：<br>• **C1 = `egui/eframe + wgpu`**：依赖 `eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2` 已在本机依赖树里、**零音频税、无 Bevy 升级税**；3D 场景管线需自建，egui 中文 IME 为已知短板（见 [p2-workbench-charter.md](p2-workbench-charter.md) §六）<br>• **C2 = Bevy 关掉 `audio` feature**（`default-features = false` + 按需开功能）：3D 能力最强，但大版本升级代价 2–4 人周 | ALSA 已核实**非障碍**（见 §1.8 订正）；<br>**Lead 裁定：先走 C1（`egui/eframe`）**，理由 = 依赖已在树里、零音频税、无 Bevy 升级税；**若后续 3D 场景管线代价过高再评估 C2** | **需修订措辞**（允许原生桌面窗口作为人类主实体；继续禁止纯 Rust 手搓 IME 与新报表工作站，见 §1.7） |
| **D. 纯 CLI + `.rrd` + MCP** | 无独立软件实体 | 命令行批扫/脚本/Agent 接口 | 最省 | 不冲突，但**已被用户否定**（无实体 ⇒ 不满足 R1） |

**第一个里程碑 `M1-Software`（让人说「这是软件了」，v5 按「3D 仿真 + 编辑器为主体」重排的 6 条可验收判据）**：
> ⚠ **主体重申**：**程序生成器（`.ls`/`.pc`）只是输出功能之一，不是主体**；给一位不懂命令行/MCP 的 FANUC 工程师拷贝后，应按下面优先级独立跑完 6 件事（把 3D 载入/驱动提至第 2–3 条，体检移至第 5 条）：
1. **双击可开**：3 秒内打开纯 Rust 原生图形界面（先走 C1 `egui/eframe`），无需装 Rust/Python、无需敲命令、不闪退；
   ⚠ **2026-12-08 降级为非阻塞**：用户定的验收钣钉是「**与 RG 一致**」（§1.11）⇒ 本条属 **UX 验证**，
   **不在主判据上**；但仍应做（不做的代价是用户第一次双击就劝退）。
2. **载入机器人模型并看到它在空间中的位置（3D）**：在原生窗口 3D 视口中载入连杆网格与场景，看到机器人当前姿态与空间 TCP 位置（可嵌入 `rerun 0.43.2` `native_viewer` / `re_viewer`）；
3. **机器人按程序动起来（FK 驱动 + 时间轴）**：读取 `.ls` / 备份程序，由 `rgx-kin::fk::forward` 驱动机器人模型按程序运动、绘制**真实 TCP 轨迹**，支持时间轴播放与拖动；
4. **编辑点位并导出 `.ls`**：在编辑器里修改点位或指令并实时看 3D 联动，导出满足 7 条离线硬约束的 `.ls`（含 `--positions-to-pr` 逃生口）；
5. **一键体检（红黄绿）**：选机型与可选夹具，点一下出中文红黄绿体检报告（可达/限位/碰撞，与 `rgx check` 同源，`INCOMPLETE` 不谎报）；
6. **3D 预览与 Agent 侧门同源**：后台 CLI / `rgx mcp` 与原生窗口对同一工程产出逐字段一致的轨迹与体检结论（同时满足 R6 开源纯函数内核可二次开发）。

*(当前最接近的既有碎片：`rgx-kin::fk::forward` 真实 TCP 已过门 + `rerun 0.43.2` `native_viewer` 与 `eframe 0.37.0`/`egui 0.36.2`/`wgpu 30.0.2` 已在依赖树 + `rgx check` + 并行补齐中的 glTF/GLB 导入；缺的是把它们接进 C1 原生窗口 3D 仿真与点位编辑器，详见 §1.10。)*

### 1.6 待用户拍板区（**Q1–Q4 全部已答**，2026-12-08）

| # | 问题 | **用户答案（逐字）** | 落点 |
|---|---|---|---|
| Q1 | 第一版实体形态 | 「C：纯 Rust 原生窗口（egui/Bevy）」 | §1.5；Lead 裁定先走 C1（egui/eframe） |
| Q2 | 平台节奏 | 「A：先把 Windows 主力版做出来（可顺带联动本机 RG），Mac 只保能编译不坏」 | §1.9 |
| **Q3** | 离线输出边界 / 能否随包带编译依赖 | 「**发版能带依赖**」 | §1.11 + `scripts/package-release.sh --with-compiler` |
| **Q4** | 与 RG 的衔接方式 | 「**不需要 RG 本身，组件即可**」 | §1.14（新增：借的是组件不是 RG 本体） |

> ℹ️ 验收口径已在 **§1.11** 定为「与 RG 一致」（2026-12-08 用户定）；本区保留 Q3/Q4 两个待拍项。

### 1.11 验收口径：**与 RG 一致**（2026-12-08 用户定，不需真机器人）

**用户原话（逐字）**：
> 「不需要真机，跟RG一致就行」

⇒ **验收的钣钉是「与 ROBOGUIDE 的结论一致」，而不是「在真机上跑一遍」。**
这同时把两件事定死了：
- **不需要真机器人（physical robot）** —— 一贯如此，本项目是 OLP/仿真侧；
- **「必须有一台带显示器的 Windows 验窗口」不再是阻塞项**（那是 **UX 验证**，不是正确性验证）
  ⇒ 降级为 **非阻塞的可选验收**（见 §1.5 判据 1 的注解）。

**由此得到的新硬判据（正确性主判据，全部可机器判）**：

| # | 「与 RG 一致」的具体化 | 现有工具 | 备注 |
|---|---|---|---|
| C1 | **同一 `.ls`，rgx 与 RG 的体检结论逐字段一致**（`verdict` + 各分项） | `rgx diff-rg`（`rgx check --json` ↔ RG 现场报告；协议真源 [`docs/rg-diff-protocol.md`](rg-diff-protocol.md)） | 这是「软件替代 RG」最硬的判据；2026-12-08 已打通前半段（装载器接受/拒收 99/99，见 §1.15）并落地对拍工具 `rgx diff-rg`；体检三项中**可达性**已有非 GUI 通道（见 C2），但**本体碰撞/刀尖碰撞**位于 PC 侧 CHUIWorld、当前无非 GUI 取数路径（[`docs/rg-check-probe-plan.md`](rg-check-probe-plan.md) §P1-B 结论）⇒ `fully_compared` 仍恒为 `false`（退出码 `3`），**未闭合，不得写成已验** |
| C2 | **可达性对拍**：rgx 判可到的点，RG 也判可到 | `rgx reach` ↔ RG KAREL `CHECK_EPOS`（G2.2 ≥100 随机点 / ≥98% 一致率；协议真源 [`docs/c2-reach-protocol.md`](c2-reach-protocol.md)） | RG 侧非 GUI 零运动通道已实测打通（KAREL `CHECK_EPOS`，手册 Ver.6.31 §A.3.7 p. A-50 `status==0` 即可达）；**2026-12-15 G2.2 单项过门**（固定快照：工位 `RGXCRX02HandlingPRO1` / 机型 CR-14iA/L / RG `V9.40179` / `rgx_commit 9ff9c6c` / 冻结点集 `c2_cr14_20261215_s20261215_u20261216`、`points_sha256=cb407a13...`）：`gate_g22_pass=true`、`gate_fail_reasons=[]`、random `794/800=99.25%`、全批 99.302%、excluded=0、coverage_ok=true、TP143/FP3/FN3/TN710；6 条不一致（FP R151/R288/R721，FN R356/R428/R662）全 `model_side` 已归档为遗留 backlog（收口见 [`docs/handoff-2026-12-15-g22.md`](handoff-2026-12-15-g22.md)）——**单项对拍≠C1 闭合**：C1 仍因本体/刀尖碰撞无非 GUI 参照而 `fully_compared=false`，且本结论仅对上述固定快照四元组有效，不外推；⚠ **方法学边界降级（2026-12-16，#78）**：① acceptance 端点 R147/R193 取自同批 859 点（同一冻结集/同一 random 桶），属**同批样本端点**、非独立新 seed 复验的跨 seed 物理边界，apply 后 25 条 FP 改判属样本内标定——独立 seed 复验未做（C2 冻结，严禁重跑控制器）前不得当跨 seed 物理包络权威；② E553 truth 补丁是把 `any_standard_config` 从 `turns=0` 局部扩至含 turn 位的**有界探索口径**（仅 C2ST553 4 点 + E2a 16 配置受控探针验证，未对全部 859 点重跑扩定义），`gate_g22_pass=true` 仅对固定快照+上述有界口径有效、不外推为跨 seed/全构型权威 |
| C3 | **轨迹/位姿差分**：rgx 轨迹 ↔ RG Profiler/真机采样 | `rgx golden diff`（G1.5/G3.2） | 已有判据；RG 侧数据入口草案见 [`docs/rg-diff-protocol.md`](rg-diff-protocol.md) §4.2 |
| C4 | **FK 精度**：厂商 `def` 链 vs RG/控制器真值 | G3.1①（330L 独立点 1226/1226） | 已有判据 |
| C5 | **碰撞/干涉判对**：rgx 判碰的，RG 也判碰 | G2.1（20/20 边界用例） | 已有判据 |
| C6 | **节拍**：rgx 估算带误差带 vs Profiler 权威 | G3.3（≤7%） | 已有判据（**不争权威**） |

**常见机型基本功能基线门（2026-12-08 用户定）**：用户原话「165F 不适配可以接受，但 210F/280/270/360/400L 这些常见机型要保证能用、能仿真、能运动」。已落地可复跑冒烟脚本 [`scripts/model_smoke.sh`](../scripts/model_smoke.sh)（全库 156 def 实测 **`pass=118 / fail=0 / skip=38`**，2026-12-09 复跑；12-08 首测为 `116/2/38`，两处失败先后由 `a1fedbe`（`P350iA_45` 自闭合 `<UnitLink/>`）与 `e6a6b56`（`P-700iA-15P` 多变体选择）清掉；点名四款 210F/280/360/400L 的四条判据 + `rgx-studio-selftest` 无头 3D 自检均 **9/9**）。「能仿真」的完整机器可验判据与真显示器边界见 [`docs/next-round-plan.md`](next-round-plan.md) §2。

⚠ **需要分清两类前提**：
- **不需要**：真机器人（physical robot）、真实工位备份。
- **仍需要（但不是「真机」）**：一台 **装了 ROBOGUIDE 的 Windows**（虚拟控制器）
  ⇒ C1/C2/C3/C6 的 RG 侧参照数据来自那里（已有 `roboguide-mcp` 的 5 条通道 + 采集机）。
  ⇒ 若这一步暂时排不上，**C4/C5/C6 的 rgx 侧可先自证**（已有门禁与合成自检），
  但 **C1/C2/C3 属于「待与 RG 对拍」状态，不许写成已验**。

### 1.15 C1 的第一条实测结论：**`.ls` 通道已打通装载器**（2026-12-08）

**实测环境**：本机 ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST`（R558）。
**手段**：`rgx emit ls` 产出 → FTP `STOR UD1:` → KCL `COPY FILE … TO MD: … OVERWRITE` → `SHOW PROG`。

**结论（逐字可查）**：

| 项 | 结果 |
|---|---|
| rgx 产出的 `.ls`（J + L，无弧） | **`COPY` 回 `Copied`，`SHOW PROG` 回 `registered | Lines: 2`** ⇒ **装载器接受** |
| 同一份 `.ls` 含**圆弧 `C`** | **`Error occurred during load`**（ASBN-009 / ASBN-092 / ASBN-002）⇒ **装不进去** |

**⇒ 本阶段新增两条硬要求**：

1. **R8：生成的 `.ls` 必须能被 RG 装载器接受** —— 不是「像 `.ls`」，是**实测能 COPY 进 MD: 并注册**。
   判据真源：**[`docs/rg-accept-rules.md`](rg-accept-rules.md)**（每条规则带实测证据）；
   代码真源：`rgx_fmt::emit::rg_compat_bytes()`（唯一实现）；回归测试：`crates/rgx-cli/tests/rg_compat.rs`。
2. **R9：不能产出 RG 装不进去的文件** —— 装载器拒收的形态（实测硬规则见 [`docs/rg-accept-rules.md`](rg-accept-rules.md) §1，含 **圆弧 `C`、缺 `CONFIG` 的笛卡尔块、空位置块、`END` 带参数、`/POS` `!` 注释**等 10 条）
   必须在产物里**机器可判**：`rgx emit ls --json` 的 `rg_loadable` 字段 + `warn[]`；
   加 `--require-rg-loadable` 则**落盘前直接拒绝**（退出码非 0、不留文件）。

**⇒ 顺带订正一处既有说法**：`emit ls` 的 notes 原写「可编译 + 可注册 + 可离线校验」——
该说法**只对 J/L 成立**，含圆弧不成立 ⇒ notes 已改写为「J/L 实测可注册，圆弧见 `rg_loadable`」。

**⇒ 后半段对拍工具、协议真源与 `check --json` 契约已就位（仍未闭合，2026-12-08 v10）**：

- **对拍工具（`rgx diff-rg`）**：`crates/rgx-cli/src/diff_rg.rs`（commits `9f5ce13`、`d4d367d`、`e8b9f1b`）。两层口径：`fields` 比对两侧共有的字段并决定 `verdict`；`gaps` 单列「rgx 有、RG 报告无」的未比对项。只要 `gaps` 非空，`fully_compared` 恒为 `false`（＝C1 未闭合）。
- **四态退出码（对齐 `rgx check`）**：`0` ＝`fields` 全一致**且** `fully_compared == true`（C1 真闭合）/ `1` 有不一致 / `2` 用法或输入错 / `3` 无不一致但有待对拍或 `gaps` 非空（C1 未闭合）。**只看退出码的 CI 不得把 `3` 当成功**。
- **协议真源**：[`docs/rg-diff-protocol.md`](rg-diff-protocol.md)（commits `c0300ee`、`37e84fc`、`a0cb40a`、`5259d6a`）冻结 RG 报告最小 schema（§1）、**五态**覆盖矩阵与**凭据排他性**（§2）、C1 闭合清单（§3）、C2/C3 入口草案（§4）、`diff_rg.rs` 口径审计（§5）与 `check --json` 段级契约（§6）。
- **`rgx check --json` 破坏性契约变更**：`sections` 由「按段命名的对象」改为有序数组 `[{"key","name","status","reason","detail"}]`，`failed_sections` / `skipped_sections` 改由 `sections[]` 单源派生（commit `e0b2f40`）；旧路径 `sections.reach.status` 失效——经复核**仓内无破坏性消费面**（`mcp.rs` / `scripts/**` 不读它；`validate_chunk.rs` 的 `sections` 是独立结构）。

**⇒ 第二轮真机实测与误拒修复（PR #27，2026-12-08 v11，见 `docs/handoff-2026-12-08.md` §4.2）**：

- **`Lines` 口径实测闭合**：`SHOW PROG` 的 `Lines: N` = `/MN` 语句数且**含 `END ;`**（2 运动+`END ;` ⇒ `3`；3 运动 ⇒ `3`）；`rgx diff-rg` 已将 `registered_lines` 纳入 `fields`（commit `a0cb40a`）。
- **规则 7 实证化 + 标尺订正**：`R2NOCFG1.LS`（删去笛卡尔 `CONFIG`）实测被拒（`ASBN-009 on line 53, column 9` + `ASBN-082`）⇒ 写入 [`docs/rg-accept-rules.md`](rg-accept-rules.md) §1 规则 7；`T2MOT.LS`（`GP2`）实测报 **`ASBN-038 Invalid group number`**（订正此前误记的 `ASBN-092`）；未实测的 `UT : 0`（`ASBN-022`）仅留 §1 前注与 §6，**不写「实测」**。
- **凭据排他性上限**：`ASBN-082` 被两类错共享 ⇒ 排他凭据为空集，拒收理由最多到 `coarse`（退出码 `3`，边界见 §1.12）。
- **误拒修复与独立入口**：修复 `rg_compat_bytes()` 三处会误拒合法 `.ls` 的判据（`COMMENT` 含 `DEFAULT_GROUP` / `ut_value` 词边界与注释首行 / `has_j` 空白与 `} ;` 块尾，commits `a423a64`/`5259d6a`），补齐双 CR/孤立 CR 判定（`4d69b02`），并新增独立入口 `rgx compat ls`（单份）与 `rgx compat scan <dir>`（批扫）。

**⇒ 第三轮真机实测：99 份真实备份全量矩阵 0 误判 + 规则 8/9/10（2026-12-08 v12，`168897c`，见 `docs/rg-accept-rules.md` §1.5 与 `docs/handoff-2026-12-08.md` §五）**：

- **方法与初轮暴露**：将工位 `M4_R558_TEST/Robot_1/UD1` 全量 **99 份真实 `.ls`** 逐份 `COPY` + `SHOW PROG` 对拍 `rgx compat scan`，初轮抓出 **3 处假接受 / 0 假拒收**。
- **受控实验定出规则 8/9/10**：逐项单变量实验定位三条新硬规则——**规则 8 空位置块**（`P[2]{ GP1: };` ⇒ `ASBN-009 line 41` + `082`）、**规则 9 `END` 带参数**（`END(0) ;` ⇒ `ASBN-009 line 27 col 12` + `092`）、**规则 10 `/POS` 段 `!` 注释行**（⇒ `ASBN-009 line 28` + `082`）；并获反例：**空 `/POS`（只有段头）可装载**（`R3NOPOS1.LS` 注册成功）。
- **修完复测结果**：**`tp=50 / tn=49 / 假接受 0 / 假拒收 0` ⇒ 99/99 与 RG 装载器一致**（同时 `b86048b` 收紧 `has_cfg`，块内注释不再误判）。此为 R8/R9 装载器层面的规模实证快照，**不是 C1 体检对拍闭合，也不是跨版本永久保证**（边界见 §1.12）。

**⚠ 边界（不许夸大）**：上面证的是**装载器接受**，**不是「程序能跑」**。
ASCII 装载器注册的程序 RUN 即 ABORTED（F90③）⇒ 真要跑运动仍需原生 `.TP`（本阶段尚无 `.TP` 写入路径）。

### 1.12 「与 RG 一致」的边界（**不许夸大**）

- rgx 只替代**离线编程与校验**；**控制器侧编译 / 下载 / 权威节拍 / 工位镜像 / TP 屏专有交互**仍借 RG（见 §1.4）。
- **ASCII 注册的程序 `RUN` 即 ABORTED** ⇒ 生成的 `.ls` 顶格是「可编译 + 可注册 + 可离线校验」，**不是「机器人能直接跑」**。
- 「与 RG 一致」指**结论一致**，不等于**渲染一致**：软光栅出图 ≠ 真窗口渲染（无材质/阴影/抗锯齿）。
  ⇒ **一致性判据走数字（C1–C6），不走出图截图的比对**。

- **拒收理由对拍当前上限为「粗粒度吻合（`coarse`）」**：2026-12-08 第二轮实测证实 `ASBN-082` 被「关节块带 `CONFIG`」与「笛卡尔缺 `CONFIG`」共享、`ASBN-092/009/002/008` 本身即多因共享、`UT : 0`（`ASBN-022`）本轮未测 ⇒ **在单凭 ASBN 子串匹配的当前形态下，排他凭据为空集**（[`docs/rg-diff-protocol.md`](rg-diff-protocol.md) §2.4）。⇒ 双方都判拒收时，`rgx diff-rg` 的拒收理由最多只能到 `coarse`（退出码 `3`），**不许宣称「已确认同因」**；突破该上限须依赖排他 ASBN 实测，或结合 `ASBN-009 on line N` 行号落区的联合凭据判据。

- **`rgx compat ls` 是离线预检，不是与 RG 对拍**：`rgx compat ls` / `rgx compat scan` 仅按已知规则（[`docs/rg-accept-rules.md`](rg-accept-rules.md)）离线预测「装载器是否可能接受」，其 `loadable=true`（退出码 `0`）**只代表未命中已知拒收规则，绝不等于「已与 RG 对拍通过」**；宣称与 RG 一致必须拿 RG 现场报告走 `rgx diff-rg`（且只有退出码 `0`、`fully_compared=true` 才算 C1 闭合）。

- **规模矩阵证据是有界快照，不是永久保证**：2026-12-08 第三轮 99/99（`tp=50 / tn=49 / 0 假接受 / 0 假拒收`，`168897c`）仅证明当前 10 条离线规则在**固定三元组（ROBOGUIDE V9.40179 × 工位 `M4_R558_TEST` × 该目录 99 份真实 `.ls`）**的**装载器层面**零误判——它可作为回归基线与 R8/R9 的强实证，但**不得外推为跨控制器版本、跨应用软件选项（如 SpotTool+ vs HandlingTool）或跨未知语料的永久保证，更不代表 C1 体检对拍已闭合**；任一条件变化（升级 RG 版本、换工位选项或引入新失败样本）必须重跑 `rgx compat scan` ↔ RG 装载器矩阵并更新快照日期与分母。

- **C2 可达性对拍是单项对拍，不是 C1 闭合，同样受快照纪律约束**：[`docs/c2-reach-protocol.md`](c2-reach-protocol.md) 定义的 `rgx reach` ↔ RG KAREL `CHECK_EPOS` 对拍只覆盖**可达性与限位**单项（不含本体自碰撞与障碍物碰撞，也不改变 F90③「ASCII 装载程序不可 `RUN`」的边界）；即便 C2 达到 ≥98% 过门，C1 仍因碰撞分项缺非 GUI 参照而未闭合（`fully_compared=false`）。每次 C2 结论仅对固定四元组（**RG 版本 × 工位/机型与限位帧快照 × `rgx` 提交 × 冻结点集 `points_sha256`**）有效，任一条件变化必须重跑，不得外推为跨版本/跨机型永久保证。

- **「无头能仿真（9/9）」≠「真显示器窗口已验」且 ≠「厂商真实 CAD 网格」**：`rgx-studio-selftest` 用的是**程序生成的占位棱柱连杆**与 480×360 软光栅出图，只证明 FK/轨迹/逐帧连杆世界变换/时间轴/导出链路闭环；Bevy 窗口层（`rgx-gui`）自 2026-12-09 起**在 WSL 能编过**（`bevy` 改 `default-features=false` + 显式 feature，同时关 `audio` 与 `bevy_gilrs`，见 §1.8 第 4 条），但**只证编得过、不证画得对**，也**没在 Windows 真显示器验过**；`rgx-replay` 导出的 `.rrd` **同时含** `joint_space`（对照用）与 `tcp_space` / `tcp_cursor`（**真实 TCP**，数据源是 `rgx_kin::fk::forward`，同一 crate 不另写一套 FK；2026-12-09 起）；且一套夹具不能通吃所有机型。
- **IK 腕部极点分诊按腕部拓扑门控（CRX offset wrist 不再误报）**：`crates/rgx-kin/src/model.rs` 新增 `wrist_topology()`（轴 4/5/6 零位旋转轴线两两最近距离取最大 `d_wrist`，`> 1e-3 mm ⇒ OffsetWrist`）；`ik.rs` 的 `classify_singular_faces_for()` 与 `coupled_joints_for()` 对 offset 腕**不再仅凭 `|sin J5|` 报** `WristPoleZero`/`WristPolePi`、也不套 `[3,5]`（offset 腕真正的腕部奇异判据尚未建模 ⇒ 宁可不报也不报错）；球形腕与未知拓扑行为**一律不变**，IK 数值迭代未动。实测：真库 210F/330L `d_wrist≈1e-13 mm`；CRX 5 台 130/150/150/150/185 mm；`J5=0°` 面上球腕报 `[WristPoleZero]`、CRX 报 `[]`（`14d0e25`）。
- **全库 156 def 冒烟门：所有 6 轴机型已无失败**（2026-12-09 复跑 `pass=118 / fail=0 / skip=38`）。原以为 `P-700iA-15P` 是「只有 `<DhParameter>`、缺几何 ⇒ 需要外部 DH 表」，实测**不是**：该 def 有 5 个 `<RobotCadFile>`，前 4 个只带 `<DhParameter KinematicCode="181/182" ArmType="0/16" ArmPrefer="Right/Left Offset"/>` 这类**标记**，第 5 个才有 8 个 `<UnitLink>`；解析改为按文档顺序取**第一个能建出串联关节链**的变体（`e6a6b56`），`kin models` 现输出 `variant=<Name> (k/n)`。**诚实边界**：本仓目前只建模这**一个**变体（`P-700iA-New Righty Arm Right Offset`），其余 4 个标记变体未建模也未验，不得暗示四个变体都已支持。**归因订正**：`P350iA_45` 的「假不可达」不是 IK 数值精度问题——真因是该 def 第一节写成自闭合 `<UnitLink ... />`，旧解析器往后找第一个 `</UnitLink>` 时把它与 Axis1 的闭合成对，`LinkBase` 拿走了 Axis1 的 `ToZero`、Axis1 整个消失（`joint_count()` 按最大轴号算仍是 6 ⇒ 不报错，但 FK 实际只有 5 个自由度，一般位姿真够不着）；已修（`a1fedbe`，`crates/rgx-kin/src/model.rs` 识别自闭合节），修后 `kin ik` 出 4 解、best `pos_err = 1.5e-7 mm`，**IK 求解器与容差一字未改**。原「单边差分雅可比 `h=0.01°` 的截断误差是根因」的假设**在本机型上被实测证伪**（前向差分/中心差分/自适应 LM 三种实现都停在 4.45e-4 mm），故只保留为「无实测证据的潜在隐患」，不写成已修复结论。`skip=38` 是非 6 轴机型，既不算 PASS 也不算 FAIL。
- **C3 / C6（轨迹差分与节拍）仍未闭环**：离线轨迹采样缺速度包络与 CNT 混合模型，RG 侧仍需 Profiler 采样链对拍，不争节拍权威。

### 1.13 待用户拍板区（Q1–Q2 已答；Q3 待签许可边界；Q4 仍待答）

| # | 要拍板的问题 | 状态 / 选项 | 不拍会怎样 |
|---|---|---|---|
| **Q1** | **软件第一版实体选哪种形态？** | **✅ 已答（2026-12-07）：C（纯 Rust 原生窗口）**。用户原话：「C：纯 Rust 原生窗口（egui/Bevy）—— 周期最长，且本机实测编译卡在系统音频库」。子路线 **C1（`egui/eframe + wgpu`）/ C2（Bevy 关 `audio`）**，**Lead 裁定先走 C1**，ALSA 障碍订正见 §1.8 | 已落定，进入 C1 实体设计 |
| **Q2** | **平台节奏：Windows 优先还是 Win + Mac 同步？**（对应 issue #18） | **✅ 已答（2026-12-07）：A（Windows 优先）**。用户原话：「A（推荐）：先把 Windows 主力版做出来（可顺带联动本机 RG），Mac 只保能编译不坏，暂不单独打 Mac 发版包」。结论：**Windows 优先，Mac 只保能编译不坏、暂不单独发版**（工程后果见 §1.9） | 已落定，issue #18 降级为后续阶段 |
| **Q3** | **离线输出边界：无 RG 电脑交 `.ls` 够不够，还是必须离线编 `.pc`？**（对应 #18 A1/B4/B5） | **🟡 用户提出第三种做法（待签许可边界）**。用户原话：「你可以发包的时候把相关的依赖打包进去，不就行了吗？」。<br>**Lead 评估**：<br>① **技术可行**：`ktrans.exe` 是独立 Win32 工具（`D:\program\roboguide\WinOLPC\bin\ktrans.exe`），随包带上即可在无 RG 的 Windows 机编 `.pc`；<br>② **两条硬约束（Lead 不能替用户决定，待用户签字）**：<br>　• **许可**：`ktrans` 为 FANUC 闭源专有二进制，公网包再分发违反「公网口径、不绕授权」红线 ⇒ **建议拆两条线**：**公网包**只带开源 `rgx`（零 FANUC 二进制）；**公司内部包**（内网构建/共享）在公司拥有 ROBOGUIDE 席位许可前提下可带 `ktrans` ⇒ **⏳ 待用户明确一句：内部包带 `ktrans` 是否在许可范围内**；<br>　• **平台**：`ktrans` 为 Win32 PE，Mac 用不了 ⇒ 与 Q2=A（Windows 优先）一致，不冲突；<br>③ **概念澄清**：用户要的「运行机器人模型、看到它在哪」**不需要 `ktrans`**——`ktrans` 只做控制器编译，**3D 仿真全在 `rgx` 内核完成**；真正需随包附带或用户导入的是 **3D 资产（连杆网格 + 工位模型）**，不是编译器 | 决定公司内部发包清单是否允许打入 `ktrans.exe`（公网开源包明确不带） |
| **Q4** | **「一小部分仍用 RG」在新软件里怎么联动？**（影响界面与 ADR-001 细则） | **⏳ 待答**：**A.** Windows 版软件内嵌一键按钮，后台自动调本机 `roboguide-mcp`（无 RG 电脑置灰） / **B.** 新软件 100% 纯离线，靠导入/导出文件与 `roboguide-mcp` 接力 | 决定主界面是否设计在线控制器栏与跨仓调用方式 |

### 1.7 与现有 ADR / 文档的冲突清单

| 现有文档 / 条款 | 与当前需求定义的关系与处置 | 关联项 |
|---|---|---|
| **[ADR-003](architecture-decisions.md)**（`rgx-viz` 冻结为只读预览，禁在 Rust 里手搓表单/IME/报表） | **需修订措辞**（不再是「直接封死」）：允许**纯 Rust 原生桌面窗口作为人类主实体**（Windows 优先、三端同源）；**继续禁止**在纯 Rust 里手搓 IME（egui 历史短板）与禁止再开报表工作站；**修订稿已起草待用户签字**（见 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) §七） | Q1=C、Q2=A 已定 |
| **[ADR-002](architecture-decisions.md)**（`rgx mcp` 是一等公民入口） | 内核同源纪律不变，定位改述为「Rust 内核为唯一真源；原生桌面软件是人类主实体，CLI/MCP 是 Agent 侧门，三端同源」——**措辞修订已随 Q1 落地** | Q1=C 已定 |
| **[p2-workbench-charter.md](p2-workbench-charter.md)**（11-24，押注 Bevy+egui M1–M4） | 方向与 Q1=C 一致（纯 Rust 原生窗口）；但首站技术栈按 **Lead 裁定**调整为先走 **C1（`egui/eframe + wgpu`）**，C2（Bevy 关 `audio`）仅在 3D 场景管线代价过高时再评估 | Q1=C / §1.8 |
| **GitHub issue #18**（Mac 独立发版） | **降级为后续阶段**（Q2=A Windows 优先）；PR #17 已合并、跨平台地基成立，但 Mac 现阶段只保能编译不坏、不单独发版（见 §1.9） | Q2=A 已定；`.pc` 边界仍待 Q3 |
| **[ADR-001](architecture-decisions.md)**（控制器联动形态） | 离线内核零 COM 原则不变；Windows 版如何联动本机 `roboguide-mcp` 待 Q4 拍板 | Q4（待答） |

### 1.8 ALSA 障碍的真相与订正

> **Lead 此前把 C 的代价说重了，此处订正。** 先前 WSL 实测 `cargo build -p rgx-viz --features workbench --bin rgx-gui` 耗时 254s 后因 `alsa-sys-0.3.1` 调 `pkg-config --libs --cflags alsa` 报 `Permission denied (os error 13)`，由此把「编译卡在系统音频库」写成了 C 路线的硬障碍；经重新核实依赖树，**系统音频库不是 C 路线的障碍**：

1. **Bevy 侧可一键关闭音频依赖**：`bevy 0.20.1` 的 `default` features 包含 `"audio"`（出处：Lead 实查 `~/.cargo/registry/src/*/bevy-0.20.1/Cargo.toml`），`alsa` 是由 `bevy_audio` 引入的可选依赖 ⇒ 改 `bevy` 依赖为 `default-features = false` 并仅启用所需功能即可彻底绕开 ALSA。
2. **`egui/eframe` 侧零音频税且依赖已在树里**：`eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2` **已经在本机依赖树里**（由 `rerun = "=0.43.2"` 带入），且**三者均不依赖 `alsa`**（出处：Lead 实查本机依赖树）。
3. **结论与子路线取舍**：C 完全走得通，分为 **C1（`egui/eframe + wgpu`）** 与 **C2（Bevy 关 `audio` feature）**。**Lead 裁定先走 C1（`egui/eframe`）**——依赖已在树里、零音频税、无 Bevy 大版本升级税（Bevy 每次大升级 2–4 人周，见 [p2-workbench-charter.md](p2-workbench-charter.md) §六）；其 3D 场景管线需自建、中文 IME 为已知短板（同见 §六），若后续 3D 场景管线代价过高再评估 C2。

4. **实测落地（2026-12-09，C2 的 ALSA 障碍已在 WSL 拆除）**：`crates/rgx-viz/Cargo.toml`
   里 `bevy` 改为 `default-features = false` + 显式 feature 清单（清单与逐项理由写在
   该文件的注释里，升级 Bevy 时必须重核），实测 `cargo build -p rgx-viz --features
   workbench --bin rgx-gui` **退出码 0**（7m36s，日志**零 ALSA、零 pkg-config 失败**）。
   两条必须一起关的雷：
   - `audio` → `bevy_audio` → `cpal` → **`alsa-sys`**（build script 跑 `pkg-config alsa`）；
   - `default_platform` 里的 `bevy_gilrs`（手柄）→ `gilrs-core` → **`libudev-sys`**
     （同样跑 `pkg-config libudev`）——**只关 `audio` 不够**，手柄也要关。
   ⚠ 本项只证「**编得过**」，不证「画得对」：建窗 / 渲染 / 相机取景仍需 Windows 真显示器
   验收（`docs/next-round-plan.md` §2.2 与 P3）。同时实测暴露出 `rgx-gui.rs` 一处**与
   feature 无关的既有编译错误**（`trail` 是 `[f64;3]` 却传给 `v3([f32;3])`，已改走 `v3f`）——
   即窗口层此前**从未真正编过**，不能把「有多少 feature」当成唯一成因。

### 1.9 平台节奏的工程后果（Q2 = A：Windows 优先；**2026-12-08 Mac 发版暂缓**）

> ⚠ **2026-12-08 用户定：「Mac 发版暂缓，后期再考虑」** ⇒
> - **Mac 独立发版不再是本阶段主线**（issue #18 的 Mac 发版面整体后移）；
> - **Mac 线要做的只剩一件事**：保证**代码仍可跨平台编译且不坏**（GitHub Actions CI workflow 已按主人决定移除（#95 / `d5a14c2`），不再要求 GitHub Actions；Mac 线以本地 `cargo check` / 跨平台编译检查与 PR 审查清单为准），
>   **不做 Mac 发版、不做 Mac UI 适配、不打包 Mac 版**；
> - 「Mac 发版是否随包带编译组件」⇒ **随 Mac 发版一起暂缓**（组件需 macOS 可跑版本，后期一并考虑）；
> - ⇒ **本阶段只剩一条线**：Windows 主力版 + **与 RG 对拍**（§1.11 的 C1/C2/C3）。

### 1.9b 平台节奏的工程后果（Q2 = A：Windows 优先）

1. **窗口实现只保证 Windows**：原生窗口（Win32 / `egui-winit`）的交互、打包与验收只围绕 Windows 主力版；**Mac 侧只保证「能编译不坏」**，不做 UI 适配，暂不单独打 Mac 发版包。
2. **Mac 编译不坏是一条硬要求**：暂缓 Mac 发版绝不等于可以把 Mac 编坏 ⇒ 任何新增依赖与核心代码必须保持跨平台可编译，**严禁把 Windows-only API 引入 Rust 离线内核**。
3. **issue #18 降级，PR #17 地基保留**：issue #18（Mac 独立发版）**降级为后续阶段**，不再分散 Windows 主力软件实体的精力；但 **PR #17 已合并、跨平台地基成立**，不是白做——它正是守住「Mac 编译不坏」的底座。
4. **Windows 版可顺带联动本机 RG**：因为主力软件实体跑在 Windows 上，后续具备就近调用本机 `roboguide-mcp` 的条件（Rust 离线内核仍零 COM）；具体做成「软件内一键按钮」还是「文件接力」**等 Q4 拍板定形态**。

### 1.10 3D 仿真的资产与依赖现状（设计前提与已知缺口，Lead 实查 2026-12-07）

1. **真实 TCP 变换已有且已过门（不需等 P3）**：`crates/rgx-kin/src/fk.rs` 已实现 `forward(model, joints_deg) -> Chain` 以及 `Chain::tcp_pose()` / `tcp_position()`，并在 330L 独立点 1226/1226 通过 G3.1① ⇒ **「机器人在哪」今天就能真算**。此前 `replay.rs` 里 meta 注释写「TCP ghost line lands with rgx-kin FK (P3)」**已经过时**，FK 早已落地，缺的只是 3D/replay 侧接线。
2. **3D 渲染不用从零写渲染器**：`rerun 0.43.2` 带 **`native_viewer` feature** 且公开 `pub use re_viewer;` ⇒ 可直接把 Rerun 的原生 3D viewer（相机 / 时间轴 / 网格 / 刚体变换）**嵌进我们的原生窗口**。
3. **窗口与图形栈零新增依赖**：`eframe 0.37.0` / `egui 0.36.2` / `egui-wgpu` / `egui-winit` / `wgpu 30.0.2` / `glam 0.33.12` / `re_ui` **已在本机依赖树里**（由 `rerun` 带入），且无 `alsa` 依赖。
4. **⚠ 资产硬缺口（glTF/GLB 导入待补）**：`crates/rgx-geom/src/import.rs` 目前**只支持 STL/OBJ，不支持 glTF**（测试明确 `UnsupportedFormat("gltf")`），而仓内唯一的合成机器人臂是 `tests/fixtures/synth_arm.glb` ⇒ 存在「有模型读不了、能读的格式没有机器人臂模型」的硬缺口。已并行派 worker 在 `crates/rgx-geom/**` 补齐 glTF/GLB 导入与合成臂按关节驱动。
5. **⚠ 厂商资产合规边界（与 R6 开源不矛盾）**：真实厂商连杆网格位于 `C:\ProgramData\FANUC\ROBOGUIDE\Robot Library\*.csb`（FANUC 私有格式，本仓读不了且不可入公网仓）⇒ **公网开源仓（`LICENSE-MIT` + `LICENSE-APACHE`）只放引擎与合成夹具**，真实机型由用户从合法本地 ROBOGUIDE 目录或开放网格格式自行导入——**引擎开源、资产用户自带**，正是「开源 + 可二次开发」的正确形态。
6. **中文字体与 IME 约束**：egui 显示中文需加载系统字体；Windows 中文输入法（IME）为 `egui` 已知历史短板（见 [p2-workbench-charter.md](p2-workbench-charter.md) §六），继续坚持**不自研 IME**（复用系统 IME 或初期交互回避）。

---

## 二、变更历史（**每次需求澄清 / 范围变化都追加一行**）

> 格式：`版本 | 日期 | 改了什么 | 为什么 | 谁提的`
> 版本号用 `v1`、`v2`… 递增（与 [release-notes/](release-notes/) 的版本号**不是一套**，那边是软件快照号）。

| 版本 | 日期 | 改了什么 | 为什么 | 来源 |
|---|---|---|---|---|
| **v1** | 2026-12-07 | **建立本文件**，写入 R1–R5 产品定义、产品事实、能力矩阵骨架、形态候选、第一个里程碑候选 | 用户指出：需求不能只存在本地/会话里，要进仓并留版本记录；并给出需求原话 | 用户原话（本会话） |
| v1 | 2026-12-07 | 需求要素 R2 与 [ADR-001](architecture-decisions.md) 对齐；R4 的借用理由成形 | 让需求与既有架构决策不打架 | Lead 核实 ADR-001 原文 |
| v1 | 2026-12-07 | 形态候选表加入「与 ADR-003 是否冲突」一列 | ADR-003 明确把表单/报表交给终端/Web/Agent，不许自研桌面 GUI | Lead 核实 ADR-003 原文 |
| v1 | 2026-12-07 | 记录「FANUC 自己就没有 IDE，写程序＝写 TP ASCII 源码」这条事实 | 回答用户「是不是得有编译器界面、怎么写代码」；并据此确定 rgx 替代的是「离线编程与校验」 | Lead 核实 roboguide-mcp README + 仓内 ADR |
| **v2** | 2026-12-07 | 补齐 §1.4 能力矩阵判据与 R4 5 块借用理由（含 F90③ 原生 `.TP` 边界与厂商 CAD 版权边界）；补齐 §1.5 四选形态候选（加入 Tauri 独立桌面壳）、`M1-Software` 5 条验收判据，以及收敛原 #18 7 条细项后的 **4 个待用户拍板问题（Q1–Q4）**；链接展开文档 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) | 吸收用户对「无实体 MCP/CLI 交付」的否决与「#18 太细」的反馈，消除文档间各说一套，把拍板项收敛成用户可答的 4 题 | Planner 梳理（[product-definition-2026-12-07.md](product-definition-2026-12-07.md)） |
| **v3** | 2026-12-07 | **Q1 正式拍板为 C（纯 Rust 原生窗口）**：§1.5 标定 C 已拍板并拆分 C1（`egui/eframe + wgpu`）/ C2（Bevy 关 `audio`）与 **Lead 裁定先走 C1**；§1.6 将 Q1 标为已答、保留 Q2–Q4 待答；§1.7 将 ADR-003 冲突改为「需修订措辞（允许原生桌面窗口作为人类主实体；继续禁止纯 Rust 手搓 IME 与新报表工作站）」、ADR-002 补「措辞修订已随 Q1 落地」；新增 **§1.8 ALSA 障碍的真相与订正**（`bevy 0.20.1` default features 含 `audio` 可关、`eframe 0.37.0`/`egui 0.36.2`/`wgpu 30.0.2` 已在树里且无 `alsa`，并诚实订正此前把 C 代价说重）；同步打补丁更新 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) §2.3/§五/附录 | 用户逐条拍板先定软件主体形态为 C，同时 Lead 依赖树实查证实 ALSA 非 C 路线障碍，需立刻把决策、子路线裁定与代价订正落入需求真源 | 用户原话拍板 Q1=C + Lead 实查 `~/.cargo/registry/src/*/bevy-0.20.1/Cargo.toml` 与本机依赖树 |
| **v4** | 2026-12-07 | **Q2 正式拍板为 A（Windows 优先）**：§1.2 R1/R5 状态补「平台节奏 = Windows 优先」；§1.6 将 Q2 标为已答（附用户原话）、保留 Q3/Q4 待答；新增 **§1.9 平台节奏的工程后果**（窗口只保 Windows、Mac 编译不坏为硬要求禁 Win-only API 进内核、issue #18 降级后续阶段而 PR #17 跨平台地基成立、Windows 版可顺带联动本机 RG 待 Q4 定形态）；同步更新 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) §五/§六/附录并新增 **§七 ADR-003 修订稿（待用户签字）** | 用户逐条拍板 Q2=A，给 issue #18（Mac 独立发版）定调并明确 Windows 主力版 + Mac 编译不坏硬红线，同时为 Q1=C / Q2=A 准备可供用户签字的 ADR-003 修订正文 | 用户原话拍板 Q2=A + Planner 起草 ADR-003 修订稿（[product-definition-2026-12-07.md](product-definition-2026-12-07.md) §七） |
| **v5** | 2026-12-07 | **重大需求重定主体（3D 仿真 + 编辑器为主体，像 RoboDK；`.ls`/`.pc` 生成器只是输出功能之一）**：§1.1 补入用户追加原话；§1.2 细化 R1 为「能载入机器人模型并运行 3D 仿真的软件」，**新增 R6（开源 `MIT/Apache-2.0` + 可二次开发纯函数内核）与 R7（3D 仿真：载入连杆网格 / FK 驱动 / 真实 TCP 轨迹 / 可编辑点位）**；§1.4 能力矩阵如实更新 3D 仿真现状；§1.5 **重排 `M1-Software` 为 6 条判据**（①双击可开 → ②3D 载入模型看位置 → ③FK 驱动按程序动起来 + 时间轴 → ④编辑点位导 `.ls` → ⑤体检红黄绿 → ⑥3D 与 Agent 同源）；§1.6 **重写 Q3**（记录用户「发包带依赖」原话 + Lead 评估：技术可行、公网包/内部包分线、待用户确认内部包带 `ktrans` 许可边界、澄清 3D 仿真无需 `ktrans`）；新增 **§1.10 3D 仿真的资产与依赖现状**（FK/真实 TCP 已有、`rerun 0.43.2 native_viewer` 可嵌、eframe/egui/wgpu 已在树、glTF 导入硬缺口、`*.csb` 合规边界、egui 中文字体/不自研 IME）；同步更新 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) | 用户明确否定「只做 `.ls`/`.pc` 文件生成器」，提出开源可二次开发 + 类似 RoboDK 的 3D 机器人运行与点位编辑核心诉求，同时针对 Q3 提出「随包打包依赖」新做法，需立刻纠偏产品主体并落入需求真源 | 用户追加原话（3D 仿真/开源二次开发/Q3 新做法）+ Lead 实查 `rgx-kin::fk` / `rerun native_viewer` / `rgx-geom::import` / `Robot Library/*.csb` 与 `ktrans.exe` 评估 |
| **v6** | 2026-12-08 | **验收口径定为「与 RG 一致」（用户原话：「不需要真机，跟RG一致就行」）**：新增 **§1.11 验收口径**（6 条一致性硬判据 C1-C6：C1 同一 `.ls` 的 rgx<->RG 体检结论逐字段一致【新增，当前无】/C2 可达性对拍 G2.2 / C3 轨迹差分 G1.5+G3.2 / C4 FK 精度 G3.1① / C5 碰撞判对 G2.1 / C6 节拍 G3.3）+ **§1.12 边界**（一致指结论一致 != 渲染一致；`.ls` 顶格仍是「可编译+可注册+可离线校验」）；**§1.5 判据 1「双击可开」降级为非阻塞**（属 UX 验证，不在主判据）；区分两类前提：**不需要真机器人**，但 C1/C2/C3 仍需一台**装了 ROBOGUIDE 的 Windows** 取参照数据（未排上时标「待与 RG 对拍」，不许写成已验） | 用户明确「不需要真机，跟 RG 一致就行」=> 验收锚钉从「在真机上跑一遍」改为「与 ROBOGUIDE 结论一致」，并据此把窗口真机验证降级、给一致性判据编号与边界 | 用户原话 + Lead 核实 G1.5/G2.1/G2.2/G3.1/G3.2/G3.3 既有判据 |
| **v7** | 2026-12-08 | **Q3/Q4 全部拍板**（用户原话：「发版能带依赖，Q4不需要RG本身，组件即可」）：§1.6 拍板区四题全答；**新增 §1.14「借组件、不借 RG 本体」**（编译器组件随包带 ⇒ 没装 RG 的机器也能离线编 `.pc`；控制器侧组件只需装在那台 Windows 上，**不需要开 RG 的 GUI**；⇒ **不把「必须装 ROBOGUIDE」当软件前置条件**）；组件边界：不入仓、随包必写 BUNDLED.txt（来源/字节/sha256/许可提醒）、缺组件发包直接失败 | 用户一句话定了发版策略与依赖边界，把「仍用 RG 那一小部分」从「RG 应用」收缩到「组件」 | 用户原话 + Lead 落地 `package-release.sh --with-compiler` |
| **v8** | 2026-12-08 | **Mac 发版暂缓**（用户原话：「Mac 发版暂缓，后期再考虑」）：§1.9 明确 Mac 独立发版**不再是本阶段主线**（issue #18 的 Mac 发版面整体后移）；Mac 线只保留**跨平台编译不坏**（`macos-portability` job 继续跑），不做 UI 适配/不打 Mac 包；「Mac 是否随包带编译组件」随 Mac 发版一并暂缓 ⇒ **本阶段只剩一条线：Windows 主力版 + 与 RG 对拍**（§1.11 的 C1/C2/C3） | 用户把 Mac 独立发版整体后移，本轮资源集中到 Windows 与「与 RG 一致」的验证上 | 用户原话 |
| **v9** | 2026-12-08 | **C1 打通「rgx 产出 → RG 装载器接受」前半段**（真机实测，非推断）：本机 ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST` 上，`rgx emit ls` 产出的 J/L 程序 **COPY 成功、`SHOW PROG` 回 registered（Lines: 2）**；同时实测**圆弧 `C` 被装载器拒收**（ASBN-092）。⇒ 新增 **§1.15** 与两条要求：**R8**（生成的 `.ls` 必须实测能被 RG 装载器接受）、**R9**（不能产出 RG 装不进去的文件 ⇒ `rg_loadable` 字段 + `--require-rg-loadable` 落盘前拒绝）；**新增** [`docs/rg-accept-rules.md`](rg-accept-rules.md) 作为接受规则真源（含每条规则的实测证据）；**订正** `emit ls` notes 里「可编译+可注册」的说法（J/L 成立、圆弧不成立） | 用户定的验收口径「与 RG 一致」第一次落到**真机实测**上：不是写代码自称合规，而是把产物投给 RG 看它收不收 | 真机实测记录（COPY/SHOW PROG 回执 + logfile ASBN 码） |
| **v10** | 2026-12-08 | **C1 后半段对拍工具、协议真源与 `check --json` 段级契约落地（C1 仍未闭合）**：① 落地 `rgx diff-rg`（commits `9f5ce13`/`d4d367d`/`e8b9f1b`）：两层口径（`fields` 决定 `verdict`，`gaps` 单列未比对项）+ 四态退出码对齐 `rgx check`（`0` 全一致且 `fully_compared`；`1` 不一致；`2` 用法错；`3` 待对拍或有缺口即未闭合）；`--check` 读逐段明细并在程序名对不上时拒混比（退 2）；`fully_compared` 在 RG 报告补齐体检分项前恒为 `false`。② 新增对拍协议真源 [`docs/rg-diff-protocol.md`](rg-diff-protocol.md)（commits `c0300ee`/`37e84fc`）：RG 报告最小 schema、三态覆盖矩阵与退出码、C1 闭合清单、C2/C3 入口草案、`diff_rg.rs` 口径审计、`check --json` 段级契约。③ **破坏性 JSON 契约变更**：`rgx check --json`（及同源 MCP `check_program`）的 `sections` 由对象改为有序数组 `[{key,name,status,reason,detail}]`，`failed_sections`/`skipped_sections` 改由 `sections[]` 单源派生（commit `e0b2f40`）；旧路径 `sections.reach.status` 失效——经复核**仓内无破坏性消费面**。④ `rg_compat_bytes()` 补齐已实测装载器硬规则（`/PROG`名=文件名、`/ATTR` 字段齐、关节块每 J 一行、`GP2:`、`UT:0`）+ 结构化错因码 `codes[]` | 把 C1 后半段从口头目标落成**机器可判工具与单一协议真源**，并用退出码 `3` + `fully_compared=false` 封死「用局部覆盖冒充 C1 闭合」的漏洞；同时统一段级对拍的 JSON 契约 | 本轮提交 `9f5ce13`/`d4d367d`/`c0300ee`/`37e84fc`/`e0b2f40`/`e8b9f1b` + Lead 消费面复核 |
| **v11** | 2026-12-08 | **C1 第二轮真机实测落卷、规则 7 实证化与 `rg_compat` 三处误拒修复（PR #27，C1 仍未闭合）**：① **实测 `Lines` 口径**（`/MN` 语句数，**`END ;` 也计入**：2 运动+`END ;` ⇒ `3`；3 运动 ⇒ `3`），`registered_lines` 升格进 `diff-rg` 的 `fields`（`a0cb40a`）；② **规则 7（笛卡尔块必须带 `CONFIG`）实测确认**（`R2NOCFG1.LS` 拒收：`ASBN-009 on line 53, column 9` + `ASBN-082`），不再是保守猜测；未实测的 `UT : 0` 标「历史记录」不写「实测」；③ **标尺订正**：`T3A` 注册（`Lines: 2`）、`REFTEST` 报 `ASBN-082`、**`T2MOT` 报 `ASBN-038 Invalid group number`**（订正误记的 `ASBN-092`）；④ **新增能力边界（§1.12）**：`ASBN-082` 被两类错共享 ⇒ 排他凭据为空集 ⇒ 拒收理由最多 `coarse`（退出码 `3`），不许读成「同因已确认」；⑤ **修复 `rg_compat_bytes()` 三处会误拒合法文件的判据**（`COMMENT` 含 `DEFAULT_GROUP` / `ut_value` 无词边界与点位注释首行 / `has_j` 空白敏感与 `} ;` 块尾，`a423a64`/`5259d6a`），并新增 `rgx compat ls` 与 `rgx compat scan <dir>` | 用第二轮真机回执把「猜测 / 待实测」逐条钉成实证或诚实降级，并消除离线判据对合法 `.ls` 的误拒 | 第二轮真机实测（`docs/handoff-2026-12-08.md` §4.2）+ PR #27 提交 `1b9a036`/`4d69b02`/`a0cb40a`/`a423a64`/`5259d6a` |
| **v12** | 2026-12-08 | **第三轮真机实测：99 份真实备份全量矩阵 0 误判 + 规则 8/9/10（装载器层面规模实证，C1 仍未闭合）**：① 在 `M4_R558_TEST/Robot_1/UD1` 全量 99 份真实 `.ls` 上逐份对拍 `rgx compat scan` ↔ RG 装载器，初轮抓出 3 处假接受 / 0 假拒收；② 经单变量受控实验定位并落地三条新硬规则（[`docs/rg-accept-rules.md`](rg-accept-rules.md) §1 规则 8–10，commit `168897c`）：**空位置块**（`ASBN-082`）、**`END` 带参数**（`ASBN-092`）、**`/POS` 段 `!` 注释行**（`ASBN-082`），并证实反例**空 `/POS` 段头可装载**（`R3NOPOS1.LS`）；同步收紧 `has_cfg` 防块内注释误判（`b86048b`）；③ 修完复测达成 **`tp=50 / tn=49 / 0 假接受 / 0 假拒收`（99/99 一致）**，写入 §1.15 并同步 R9 规则数为 10 条；④ §1.12 新增**快照硬规则**：明确 99/99 是固定版本/工位/语料的有界快照，可作回归基线但不得外推为永久保证或 C1 闭合 | 把 R8/R9 离线判据从零散标尺样本推进到真实备份全量目录级实证，同时在需求真源里钉死「规模快照 ≠ 永久保证 / ≠ C1 闭合」的纪律边界 | 第三轮 99 份真备份矩阵与受控实验（`docs/handoff-2026-12-08.md` §五、`docs/rg-accept-rules.md` §1.5）+ commits `b86048b`/`a6c0a61`/`168897c`/`9616ab7` |
| **v13** | 2026-12-08 | **固化 C2 可达性对拍可执行协议（`docs/c2-reach-protocol.md`）并同步 C1/C2 边界**：① 新增 [`docs/c2-reach-protocol.md`](c2-reach-protocol.md) 为 C2 协议真源，定死 4 桶点集（`random ≥100` + `grid ≥20` + `boundary ≥20` + `extreme ≥10`，含可复现 `seed` 与 `points_sha256`）、两侧判定口径（`rgx reach` 显式 `verdict` 四态与 `limits_applied` 前提 ↔ RG KAREL `CHECK_EPOS` 手册 Ver.6.31 §A.3.7 p. A-50 `status==0` 即可达 + `config_data` 模式）、G2.2 一致率分母与 4 类不一致归因桶，以及机器可读报告 schema（`rgx-c2-reach-report/v0.1`）；② 更新 §1.11 C1/C2 行：登记 RG 侧 `CHECK_EPOS` 非 GUI 通道已打通（`b3401f3`，尚未跑 ≥100 点正式批采）与碰撞两项仍无非 GUI 路径（C1 未闭合）；③ §1.12 新增 C2 单项边界与四元组快照纪律；④ 修 `rgx reach --json` 两个机器可读坑（人读 `limits:` 行曾污染 stdout、缺显式 `verdict` 导致「超限位」与「FK 失败」都是 null） | 把 P1-B 打通的 RG 侧 `CHECK_EPOS` 能力沉淀为跨会话可复跑的 C2 协议真源，同时堵死「用 C2 可达性冒充 C1 闭合」与「删不一致点凑 98%」两类口径漏洞 | Lead 实测 `b3401f3` + Planner 起草 [`docs/c2-reach-protocol.md`](c2-reach-protocol.md) |
| **v14** | 2026-12-08 | **记录用户范围拍板（放弃 165F、保常见机型能用/能仿真/能运动）与全库 156 def 冒烟基线及仿真边界**：① §1.11 更新 C2 行（165F 160 点 RG 真值归档 `D:\roboguide-rust-data\rg-probes\2026-12-08\c2\`，`status==0` 共 28 点；因用户拍板 165F 不适配可接受，对拍暂停，待换常见机型重启）并增补**常见机型基线门**（`scripts/model_smoke.sh` 全库 `pass=116 / fail=2 / skip=38`，点名四款 210F/280/360/400L 四判据 + 3D 无头自检均 9/9）；② §1.12 写清三条现存边界：无头 9/9 仅是占位棱柱 + 软光栅（Bevy 窗口未真屏验、`rgx-replay` 仍关节空间）、全库 2 处失败公开在账（`P350iA_45` 0.44 µm 假不可达 + `P-700iA-15P` DH-only def）、C3/C6 仍待 Profiler；③ 关联 [`docs/next-round-plan.md`](next-round-plan.md) 固化下一轮优先级与 14+5 条「能仿真」分级判据 | 用户拍板属正式范围与验收口径变更，必须进真源；同时把无头仿真与真屏窗口、占位棱柱与真实 CAD、以及 2 处已知 def 失败明账化，防止夸大「已可仿真」 | 用户原话拍板 + Lead 实跑 `scripts/model_smoke.sh` / `rgx-studio-selftest` + Planner 梳理 [`docs/next-round-plan.md`](next-round-plan.md) |

| **v15** | 2026-12-09 | **`P350iA_45`「假不可达」归因订正并修复（def 解析缺陷，非 IK 数值精度）+ 冒烟基线 `116/2/38` → `117/1/38`**：① `crates/rgx-kin/src/model.rs` 识别自闭合 `<UnitLink ... />`（原解析器会把下一节首吞掉，导致 `LinkBase` 拿走 Axis1 的 `ToZero`、FK 少一个自由度）；IK 求解器零改动、`pos_tol_mm`/`ori_tol_deg` 未放宽（`a1fedbe`）；② 修后 `MODELS="P350iA_45"` 四判据 `PASS`、`kin ik` 4 解 best `pos_err = 1.5e-7 mm`，全库 `--all` 达 `pass=117 / fail=1 / skip=38`（唯一失败 `P-700iA-15P` DH-only），330L/280 逐项零退化；③ §1.12 把原「单边前向差分雅可比是根因」的表述订正为**被实测证伪的假设**并保留为潜在隐患；④ 同轮新增 `rgx mcp` 两个只读工具 `compat_ls`/`diff_rg`（工具面 10 → 12，与 `rgx compat ls --json`、`rgx diff-rg --json` 逐字段同源，`fully_compared=false` 时不许报一致）、装载器规则 1–10 的**变异测试**门（10/10 单点变异命中具体 `codes[]`、基线 0 误报）与外部借鉴评估 [`docs/external-borrows-2026-12-09.md`](external-borrows-2026-12-09.md) | 归因错了修法就错——本条是「不把没有实测证据的数值假设写进需求真源」的反向证据；同时把新增的 MCP 只读工具与规则自验门纳入验收基线 | Lead 独立复跑四条判据（`cargo test -p rgx-kin` 158 passed、单机型 `PASS`、`--all` `117/1/38`、330L/280 零退化）+ worker `a1fedbe`（P0）、`9fabee4`/`df7d87a`（规则自验与 mcp） |

| **v16** | 2026-12-09 | **IK 腕部极点分诊改为按腕部拓扑门控（CRX offset wrist 暗雷拆除，K2/K3 落地）**：① `crates/rgx-kin/src/model.rs` 新增 `wrist_topology()`（轴 4/5/6 零位旋转轴线两两最近距离取最大 `d_wrist`，`> 1e-3 mm ⇒ OffsetWrist`）；② `ik.rs` 新增 `classify_singular_faces_for()` / `coupled_joints_for()`，offset 腕不再仅凭 `|sin J5|` 报 `WristPoleZero`/`WristPolePi`、不套 `[3,5]`（真正的 offset 腕奇异判据尚未建模，宁可不报），球形腕与未知拓扑行为不变，IK 数值迭代未动；③ 新增合成夹具 `tests/fixtures/wrist_{spherical,offset}-3d.def`（无厂商数据，只差 Axis6 `Py`）与 `tests/wrist_topology.rs`（含 red 验证）；④ 真库实测 `d_wrist`：`R2000iC_210F` 1.1e-13mm / `M-900iB_330L` 1.5e-13mm ⇒ Spherical，`CRX-5iA/10iA/10iA_L/20iA_L/25iA` 130/150/150/150/185mm ⇒ Offset；同一 `J5=0°` 下球腕报 `[WristPoleZero]`、CRX 报 `[]`（`14d0e25`） | 这是经码读确认的**真实球形腕硬编码**（原 `classify_singular_faces` 无条件按 `|sin J5|` 判），不改会让 CRX 的诊断结果撒谎；同时把「外部借鉴只借口径、不引求解器」的红线（ADR-004）落到可执行检查项上 | Lead 独立复跑：`cargo test -p rgx-kin` 全绿（3 新例）、真库 `#[ignore]` 用例打印 7 台拓扑、8 机型冒烟全 PASS、`fmt`/`clippy` 0 |
| **v17** | 2026-12-09 | **C2（Bevy）的 ALSA 障碍在 WSL 实测拆除（仅证编得过）**：① `crates/rgx-viz/Cargo.toml` 把 `bevy` 改 `default-features = false` 并显式列出窗口/3D 渲染/glTF-场景 feature（清单与「为什么不需要音频、不需要手柄、不需要 bevy 伞包的 `ui`」逐项写在文件注释里）；② 实测两条 pkg-config 雷都要关：`audio`→`alsa-sys`、`bevy_gilrs`→`libudev-sys`；③ 同时修掉 `rgx-gui.rs` 一处既有类型错（`[f64;3]` 传 `v3([f32;3])`），⇒ 该窗口层此前从未编过；④ 门禁：build 退出码 0、`cargo test --workspace` 31 binary 全绿、fmt/clippy 0；**不**声明渲染/建窗已验证。§1.8 第 4 条同步实测结论 | 把「ALSA 是硬障碍」这条从推断变成实测结论，并给下一次 Bevy 升级留下可复跑的清单与核对方法 | P1b（Orca worker，2026-12-09） |

| **v17** | 2026-12-09 | **P1 「能仿真」无头半场落地：`rgx-replay` 写真实 TCP + `model_smoke.sh --sim` 接入 selftest/rrd**：① `crates/rgx-viz/src/replay.rs` 按 golden 的 `robot_model` 走 `rgx_kin::fk::forward` 逐 sample 算 TCP，写 `/traj/{label}/tcp_space`（线路）与 `/traj/{label}/tcp_cursor`（随时间轴动），**保留** `joint_space` 作对照；模型名解析失败清晰报错不 panic（`6a9a96a`）；② `scripts/model_smoke.sh` 增 `--sim`：每 6 轴机型额外跑 `rgx-studio-selftest`（9 PASS/0 FAIL）与 `rgx-replay` 导 `.rrd`（>0 字节），**不带 `--sim` 时输出与改前逐字节相同**；退出码 0/1/2（`4099a49`）；③ 冒烟从「四判据」扩为「六判据」（+9/9 无头自检 + `.rrd` 导出），默认 7 机型全 PASS，`.rrd` 约 29.9KB | 把「能仿真」从口头承诺变成**可复跑的自动门**；同时订正 §1.12 原「`.rrd` 仍是关节空间」的陈述为「已含真实 TCP」 | Lead 独立复跑：`cargo test -p rgx-viz` 38 passed、`rgx-replay --` 导出 29904 字节且打印 `tcp=fk:M-10iA 12`、`--sim` 7/7 PASS、新旧默认输出 `diff` 为空、`fmt`/`clippy` 0 |

| **v18** | 2026-12-09 | **C2（Bevy）的 ALSA 障碍在 WSL 拆除：`rgx-gui` 能编过（只证编得过，不证渲染对）**：`crates/rgx-viz/Cargo.toml` 的 `bevy` 改 `default-features = false` + 22 项显式 feature（清单与逐项理由写在该文件注释里，升级 Bevy 时必须重核）；关键发现：**只关 `audio` 不够**，`default_platform` 里的 `bevy_gilrs` → `gilrs-core` → `libudev-sys` 也会跑 `pkg-config libudev`，两条必须一起关；`Cargo.lock` 因此减 534 行（alsa-sys/libudev-sys 整支消失）。实测 `cargo build -p rgx-viz --features workbench --bin rgx-gui` 退出码 `0`、依赖树 `grep alsa|libudev|gilrs` = 0；默认 feature 构建与 `cargo test -p rgx-viz` 33 passed 不受影响。附带修 `rgx-gui.rs` 一处既有 `f64`/`f32` 类型错（与 feature 无关）| 用户点名的「能仿真」路线需要窗口层可构建；同时把 §1.8「ALSA 是障碍」的旧陈述改成「已在 WSL 拆除，真屏仍未验」，防止下一棒把「编得过」当「画得对」 | Lead 独立复跑：`cargo build --features workbench --bin rgx-gui` 退出 0、`cargo tree` 无 alsa/libudev/gilrs、`cargo build -p rgx-viz`（默认）与 `cargo test -p rgx-viz` 均绿 |

| **v19** | 2026-12-09 | **全库冒烟门首次 `fail=0`：`P-700iA-15P` 归因订正为「多变体选择」而非「缺 DH 数据」**：该 def 有 5 个 `<RobotCadFile>`，前 4 个的 `<RobotUnit>` 只带 `<DhParameter KinematicCode="181/182" ArmType="0/16" ArmPrefer="Right/Left Offset"/>` 标记、无 `<UnitLink>`，第 5 个才有 8 个 `<UnitLink>`；解析改为按文档顺序取**第一个能建出串联关节链**的变体（`e6a6b56`），`kin models` 增 `variant=<Name> (k/n)` 列，全无几何时报错逐条列候选。实测 `--all` = **`pass=118 / fail=0 / skip=38`**；四台常见机型 FK 数值与改前**逐字节相同**；**诚实边界**：只建模 `P-700iA-New Righty Arm Right Offset` 这一个变体，其余 4 个未建模未验 | 这是本仓第一次「全库 6 轴机型无失败」，且订正了一条会被当成「需要外部 DH 表」而搁置的误判；同时把「多变体 def 怎么选」变成可复跑的判据 | Lead 独立复跑：单机型冒烟 `PASS`、`--all 118/0/38`、四机型 FK 与旧二进制逐字段相同、`cargo test --workspace` 32 个 test binary 全绿、fmt/clippy 0 |

| **v20** | 2026-12-09 | **装载器规则 10 → 12 条（真机实测新增），并订正「4 处假接受」实为 2 处**：① **规则 11**：出现位置块 `P[n]{` 但全文**没有 `/POS` 段头** ⇒ 拒收（实测 `ASBN-009 line 27 col 2` + **`ASBN-031 Expecting ':'`** + `ASBN-008`）；② **规则 12**：`/MN` 段语句行**缺 `n:` 行号前缀** ⇒ 拒收（`ASBN-009 line 27 col 5` + `ASBN-031`）；两条均由 Lead 在 `M4_R558_TEST`（V9.40179）投探针实测，探针副本入库 `tests/fixtures/rg_accept/FA_*.LS`（合成，无厂商数据）；③ **订正**：此前 worker 报的「未结算位置块 + CONFIG / + 空块 ⇒ codes=[] 假接受」在本次构造下**未复现**（离线用 `joint_config` / `empty_position_block` 抓住，RG 同样拒收）；④ **零假拒收**：对 161 份真实语料重扫，`66 可装载 → 66`，逐份无变化；⑤ **残存盲区（已入账）**：缺 `};` 的**最后一个**位置块仍不被判，未投真机探针 | 把此前只能「离线推测」的两类拒收变成了**真机回执**，同时把一个「4 处漏报」的夸大结论收回到「2 处真漏报 + 1 处残存盲区」；新码 `ASBN-031` 也首次进台账（此前台账只有 `009/082/092/038`） | Lead 真机探针（`COPY FILE` + `SHOW PROG` + logfile ASBN）+ 独立复跑（5 份夹具判定、161 份语料零假拒收、32 个 test binary、fmt/clippy 0） |

| **v21** | 2026-12-11 | **K4 第一轮：`<ParallelLink>` 四杆分支在 `CR-14iA/L` 上与 ROBOGUIDE 逐位相同（协作臂首次有真值）**：① 本机原本没有 CR 系工位，Lead 用 GUI 自动化现建 `RGXCRX01HandlingPRO1`（`CR-14iA/L`，V9.40，HandlingTool）；② 三个姿态（`0,0,0,0,0,0` / `0,30,0,0,0,0` 打 J2 曲柄 / `0,0,0,0,0,30` 打腕部）与 `rgx kin fk CR-14iA_L` **逐位相同**（位置与 W/P/R 全同，非容差内）；③ 方法落卷 [`docs/k4-cr14-result.md`](k4-cr14-result.md)：`RUN` 是受保护 KCL，须 `unprotect()` 清 `[HTTPKCL]CMDS[]` 再 `restore()` 写回；④ **坑**：第四组姿态出现「位置一致、W/R 互换」，第二轮 4 姿态复现：位置全对、**W 与 R 系统性互换**（`0,20,20,30,0,30` 等），而 `0,0,0` 与 `J6=30` 两条因互换下对称**不算姿态证据** ⇒ **姿态一致性仍属未验，且已按缺陷挂账**（未归因：emit 写反 / 打印标签错 / CR 机型帧约定差异，三者尚未区分，因 `$MCH_ANG` 是只读影子变量拿不到真实关节角）；回读 `$SCR_GRP[1].$MCH_ANG[i]` 才发现控制器停在另一组腕解（`10,20,30,-45,60,10`）——`emit ls` 的 `J` 移动落成笛卡尔形态、控制器自行 IK ⇒ **对拍前必须回读实际关节角**，不得拿下发值当已知量 | 协作臂（CR/CRX）此前从未有真值，四杆分支属于「写了但没被验过」；本轮把它变成有实测回执的结论，同时把「比对前提」这条方法论坑写进真源，避免下一棒把不同关节解误判成 FK 缺陷 | Lead 真机实测（建工位 + 三条程序 + `SHOW CURPOS` 回执）+ 离线 `rgx kin fk` 对照 |

| **v22** | 2026-12-11 | **位姿 WPR 字母按 FANUC 归位（W 绕 X、P 绕 Y、R 绕 Z，`R = Rz(R)·Ry(P)·Rx(W)`）——修「W/R 系统性互换」**：① 真机对照 `CR-14iA/L` 四组姿态发现位置逐位相同、**W 与 R 系统性互换**（`0,20,20,30,0,30` 等，P 均在 −28…−65，**不是万向锁**）；② 根因：`Pose` 的 `w` 字段实际存绕 **Z** 角、`r` 存绕 **X** 角，与 FANUC 定义相反（此前 `pose.rs` 文档写的就是反的）；③ 修法波及 `pose.rs`/`fk.rs`/`model.rs`/`equiv*`/`selrate`/`frames` 共 12 个文件（`d7d1753`）；④ 复验：6 组姿态与控制器**逐位一致**（含 J2 曲柄 `0,30,0,0,0,0`），`cargo test --workspace` 32 binary 全绿、`fmt`/`clippy` 0、全库冒烟仍 `118/0/38`；⑤ **未复跑 G3.1① 金标准差分**（本机无 golden 语料）⇒ 该门仍属待复验，不得写成已验 | 这是一条**口径级**缺陷：`W/P/R` 会被写进 `.ls` 的笛卡尔点、也会进 `get_pose`/`diff-rg`，标签反了会让「我们以为对」一直自洽而真机不一致；同时它解释了 K4 第一轮「三条全对」里两条其实是互换下的对称巧合 | Lead 真机实测（`CR-14iA/L` 六组姿态 × `SHOW CURPOS`）+ 修后独立复跑门禁 |
| **v23** | 2026-12-11 | **装载器规则 10 → 12（真机实测）+ 全库冒烟首次 `118/0/38`**：规则 11（缺 `/POS` 段头 ⇒ `ASBN-031`）、规则 12（`/MN` 语句缺行号前缀 ⇒ `ASBN-031`）落地，探针入库 `tests/fixtures/rg_accept/`；订正「4 处假接受」为 **2 处真漏报**（另两条离线本来就能抓、RG 也拒收）；161 份真实语料重扫**零假拒收** | 装载器判据是「我们的离线解码器与控制器同不同意」的唯一管理面，假接受会让坏程序在仿真里过、上真机才炸；同时把上一轮的夸大结论收回 | Lead 真机探针（`M4_R558_TEST`）+ 161 份语料重扫 |
| **v24** | 2026-12-11 | **WPR 口径残留清扫 + G3.1① 复跑（待办 #1 闭合）**：① **G3.1① 重跑**（修 WPR 后的二进制，330L def 链，`bulk330l_all.jsonl` 1226 个独立到位点）⇒ **位置 1226/1226、姿态 1226/1226**，位置中位 0.000118mm / 最差 0.014257mm，姿态中位 0.000009° / 最差 0.000755°；**11-30 记的 0.03174mm / 0.001151° 在本机已复现不出来**（`kin_calib/` 8 个 ≥80 行采样集逐个跑过），所以「更紧」这个说法撤回；可核实的证据是：同一个文件跑**修复前**二进制（`1cd9b18`）得到**逐位相同**的数字 ⇒ WPR 归位对残差零影响 ⇒ v22 的「未复跑」一项关掉；② **G3.1② 独立留出**（280L，train 44 / test 32）等价类 **32/32 = 100%**；③ **泛化门** `118 通过 / 38 按轴数拒绝 / 0 未归类失败`；④ **残留清扫**（v22 只扫了 Rust 一半）：`rgx-geom::Transform::from_wpr_deg` 仍按旧式 `Rz(W)·Ry(P)·Rx(R)`（`selfcheck --robot-mesh` 的 `wpr_deg` 走它）⇒ 按 FANUC 归位；**脚本侧 5 份重复公式删掉**，收成 `scripts/rg_pose.py::wpr_to_matrix/matrix_to_wpr` 一份（`g24_interop` / `t08` / `g31_diff` / `kin_readback_probe` / `gen_equiv_fixture` 改成 import）；`tests/fixtures/equiv_synth.jsonl` 重生成**只差 `-0.0 → 0.0` 两行**（数值全同）；doc `kin-model.md §3.6.1/§3.8.1` 与 `self-collision.md` 的口径订正；⑤ **新增判据** `scripts/test_wpr_convention.py`（6 组：字母-轴绑定 / 旧式必须不同 / 回读标准序 / 4 个镜像逐元素相同 / 矩阵↔WPR 往返与万向锁约定 / 夹具逐字节可复现），已进 CI；另补两处**链路钉子**：`emit ls` 的 `/POS` 字母序（`cartesian_pos_writes_wpr_in_fanuc_letter_order`，断言标签顺序 X→Y→Z→W→P→R 递增且各归其位，**负控验过会红**）、`efit` 默认读法（夹具从反序改成标准序 + 断言 `chosen WPR order: w-p-r`，原来测的其实是反序回退分支）；⑥ 门禁：`fmt`/`clippy` 0、`cargo test --workspace` 32 binary 全绿、冒烟 `118/0/38`、python 预算登记 `11440`（净 +27，已入 `items`） | v22 是**口径级**改动，散落的实现副本只要有一份没改就会「一半对一半错」，而那种错**不会报错、只会静默给另一个矩阵**；G3.1① 是这条改动唯一的回归证据面，不复跑就等于把 `1226/1226` 当口头发票。另：脚本侧 5 份副本正是「一个根因要改六处」的由来 ⇒ 收成一份 + 判据，比再改第六次便宜 | Lead 复跑（WSL 构建 + `rgx kin selrate` / `g31_2_holdout.sh` / `def_coverage_gate.sh` / `model_smoke.sh --all`）+ 新判据脚本。⚠ K4/真机的另一半（多 CONFIG、P≈±90 分支、笛卡尔 L 真机回读）被堵：`custom_roboguide` MCP `initialize` 报错 ⇒ 在线动作无可用通道，按边界协议不绕裸 COM |
| **v25** | 2026-12-12 | **K4 第三/四批：万向锁分支闭合 + 多 CONFIG 的符号启发式被证伪**：① 三个 |P|≈90 的靶子（`G-90A`/`G+90A`/`G-8999`）在 RG 上跑通，位置 ≤0.0071mm、姿态测地角 ≤0.0091°（门 0.05mm/0.01°）⇒ **万向锁分支闭合**；② 并证实「W/P/R 三数逐位比」会记**假红**（分量差最大 2.786°，矩阵只差 0.0052°，不变量 `W±R` 守到 0.01°）⇒ 判据必须用矩阵测地角或 `W∓R`；③ 受控探针（只翻符号、不动几何）证明 `synthetic_default` 的 F/N←J1>0、U/D←J3>0、T/B←J5>0 **全假**：8 个观测只碰巧中 1 个，且翻 J1/J3 符号 cfg 一个字母都不变、J3=+20 报 U 而 +64 报 D ⇒ **cfg 是几何量不是符号**；④ 因此 `synthetic_default` **不得写进任何判据或对外输出**（G3.1② 用的是 280L 上 `cfit` 拟合的约定，不受影响，但也说明约定是逐机拟合的）；⑤ 现场已还原（回位 `[0,0,0,0,45,0]`、探针删净、KCL 审查表 restore、服务回只读） | 万向锁是字母订正后唯一没真机验过的分支，验了才发现「三数比」这条判据本身会骗人；而 cfg 字母长期以「合成约定」顶着用，受控实验一翻就露——两条都是「判据面本身有缺陷」而不是模型算错 | Lead 真机（MCP 全链：`put_file`→`COPY`→`run_program`→`get_pose`）+ 受控探针 4 点 |
| **v26** | 2026-12-12 | **`emit ls --loop` 落地并在控制器上验证（PRD 第 3 档 ② 循环半边）**：① 离线：`/MN` 写 `LBL[1]` 开头、`JMP LBL[1]` 收尾，单程形态不变，`LINE_COUNT` +2，`warnings` 明写「连续 RUNNING 必须在控制器窗口实测」，MCP `emit_ls` 同步开 `loop` 参数；② **第一版被控制器拒收**（`COPY FILE` 回 `Error occurred during load`）：少了**尾部分号** —— 真实控制器程序 `PLOOP.LS` 写的是 `   1:  LBL[1] ;`；改成带 `;` 后一次通过；③ **抓到一个离线判据的洞**：`rgx compat ls` 当时对缺 `;` 的 LBL/JMP 判 `loadable=true, codes=[]`，而控制器拒收 ⇒ 「离线全绿、实机错」的又一实例，规则待补（见待办）；④ 验证：装载成功 → `RUN` 后每 3s 读关节角，`20.0/10.0/10.0/0/30.0/0` 到位后**继续往回走**（`JMP` 生效）、不自己结束，`abort_program` 可中止 ⇒ 循环形态可用；⑤ 附带解释了「单程程序必 ABORTED」不是失败而是 `END` 语义 | 量节拍/看连续 RUNNING 必须循环，而这条形态离线实现不算数（本仓吃过「离线绿实机错」多次）；结果一次就把这个规律又验了一遍：连「少一个分号」这种细节，离线判据都会放过去 | Lead 离线实现 + 真机（MCP：`put_file`→`COPY`→`run_program(wait=False)`→`get_status`→`abort_program`）|
| **v27** | 2026-12-12 | **装载器规则 13：`LBL`/`JMP` 缺尾部分号 ⇒ 拒收（真机成对观察）**：`emit ls --loop` 首版 `   1:  LBL[1]` / `   4:  JMP LBL[1]`（无 `;`）被 `COPY FILE` 拒收（`Error occurred during load`，程序不注册），而旧 `rgx compat ls` 判 `loadable=true, codes=[]` —— 又一处假接受；补成 `LBL[1] ;` / `JMP LBL[1] ;` 后一次通过（真实程序 `PLOOP.LS` 同形）。落地：新错因码 `lbl_jmp_without_semicolon`、夹具 `FA_M5/FA_M6.LS`、单点变异 + 正控回归；161 份真实语料重扫 `161/161` 判定不变（66 loadable / 95 not）。**诚实边界**：首版 LBL 与 JMP 同时缺分号，各自单独缺分号的单点探针没做（判据保守从严） |「离线全绿、实机错」的又一条：连标签行少个分号，装载器都拒；规则必须从真机回执反推，不能从「能编译的骨架」推广 | Lead 真机观察（`--loop` 投递）+ 离线规则/夹具/变异测试 + 161 份语料零假拒收 |
| **v28** | 2026-12-12 | **T-03 第一轮：构型 cfg 的来源与第一字母规则**：① 证实 `/MD/CURPOS.DG` 的 cfg 是控制器按**当前解支**推导，不是示教点字符串（J 程序无 CONFIG 可继承；同一 TCP 位姿的两个腕解分别报 `F U T` / `N U T`）；② 20 点真机采样（J1 扫 ±90、J5 扫 ±60、腕翻转、臂后摆）⇒ **第一字母 F/N = 腕解支**，本姿态族等价 `J5>0 ⇒ F`、`J5≤0 ⇒ N`（20/20）；③ **订正** k4 §12 的「T/B ← J5>0 假」——那条观测是 `N` U T，J5 翻的是第一字母；④ U/D 仍按肘部几何（CR-14iA/L 四杆，J3≠肘角，待补 `elbow_angle_deg`）；T/B 本轮未翻出（全 T）；⑤ 软限位/任务挂死现场已入账（MOTN-017、PROG-040 的 abort+RESET 恢复法） |「cfg 是几何量不是关节符号」这句被收窄成「至少第一字母是解支量」——下一步不再靠猜符号，而是按解支/几何两类量分头验 | Lead 20 点真机采样（`rgx emit` → `put_file` → `run_program` → `get_pose`，链闸按 30s 窗口）+ 同一 TCP 两解对照 |
| **v29** | 2026-12-12 | **T-03 续：第三字母 T/B 落成零参数几何判据**：12 点真机扫描（让腕心越过 J1 轴平面）⇒ **`腕心 x > 0 ⇒ T`、`x < 0 ⇒ B`**（臂架坐标；边界 0 由 +10.3→T / −4.0→B 夹住）；J1=120 的对照证明用**臂架坐标**而不是世界坐标（世界 x=−317 仍 T）；`J2=60,J3=−45`（z 低于基座）仍 T，排除「tool 高低」解释。腕心按 `flange − 80mm·tool_z` 反算（def 的 FacePlate 550 vs Axis5 470 ⇒ d6=80mm）。于是三个字母：**F/N = 腕解支（J5 符号）、U/D = 肘角（四杆量待补）、T/B = 腕心前后**，三分之二已可零参数复算 | 构型字母从「8 个观测中 1 个」变成三分之二有可复算规则；同时把「cfg 是几何量不是关节符号」精确化为「一关节解支量 + 两几何量」 | Lead 32 点真机（`rgx emit` → `put_file` → `run_program` → `get_pose`）+ FK 反算腕心 |
| **v30** | 2026-12-12 | **T-03 收口：U/D 落成 def 链的零参数几何量**：`rgx-kin` 的 def 四杆链新增 `geometry`（`rgx kin fk --json` 可读）——`elbow_angle_deg`（肩→肘 vs 肘→腕心的有符号夹角，零=共线） 与 `wrist_x_mm`（腕心径向 x，臂架系）；判据 **`elbow_angle_deg<0 ⇒ U`、`>0 ⇒ D`**、 **`wrist_x_mm>0 ⇒ T`、`<0 ⇒ B`**，加上 **`J5>0 ⇒ F`**，在 27 个真机姿态上 **27/27** 全对。关键事实：四杆让 `J3≠肘角`（J3=+20 在 J2=+20/+60 下肘角 −45.24°/−5.24°；G-90A 为 +38.26°）。不变性有测试（J4..J6 不动臂架量、J1 回转不动）；全量门禁 + 机器人库 6 例全绿 | 构型三字母从「符号启发式 8 中 1」变成**三分之二几何零 + 一条腕解支**，且可由模型复算（不再靠真机采样猜） | Lead 实现 + 27 姿真机留出 + `cr14_config_geometry_*` 回归（`#[ignore]`） |
| **v31** | 2026-12-12 | **T-03 边界对拍：构型翻转点 = 模型结构零**：在 `J2=60` 扫 J3 25/26 —— 模型肘角 −0.24°/+0.76°，真机 **U/D 正好在这两点翻转**；在 `J2=−20` 扫 71/72 —— 腕心 +3.16/−3.99mm，真机 **T/B 同样翻转**。⇒ 三条判据的零点不是拟合阈值（边界误差 ≤0.5° / ≤4mm），测试补进 `cr14_config_geometry_*`（15 个代表姿态） | 把「零参数」从口头变成**边界实测**：边界附近用也不会踩在拟合残差上 | Lead 7 点边界探针（真机 `run_program` + `get_pose`）+ 模型预测对照 |
| **v32** | 2026-12-12 | **构型约定接进产品：`kin cfg` 直接产真 cfg**：① `LetterRule` 的几何量规则支持 `gain`（`-1` 表达「小于阈值」，U/D 的 `elbow<0`）、新增 `Quantity::WristXmm`；② `RobotModel`（def 四杆链）的 `KinematicModel::geometry` 暴露 `elbow_angle_deg`/`wrist_x_mm`（与 `kin fk --json` 同一份数）；③ `rgx kin cfg --joints … --model … --convention … [--json]` 直接产 cfg（含 turn），`kin ik --config`/MCP `ik` 的支选择改走 `select_by_branch_with_model`（几何量规则不再退化成「不确定」）；④ CR-14iA/L 约定（三条结构零）在真机 6 条 cfg 串上逐条对上，含腕翻转的 `(0,1,1)` | `synthetic_default` 在 CR-14iA/L 上可以彻底退场：工具自己就能产与控制器一致的构型串 | Lead 实现 + `cr14_convention_derives_real_config_strings`（`#[ignore]`）+ 单测 `geometric_rules_honour_gain_and_wrist_x` |
| **v34** | 2026-12-13 | **IK 选支的报面也走几何约定（并逮到一处报错）**：`kin ik --config` / MCP `ik` 的 `selected_config` 与 `in_branch.config` 原先用无模型的 `conv.derive()` ⇒ 几何量字母判成反支，出现「选支正确、显示 F D B」的矛盾；改为 `derive_with_model`（CLI + MCP 两侧）。端到端验证：拿真机 `G-90A` 的 TCP，选 `F D T` 得到 `1.644,59.370,…`（与真机逐位一致）且报串为 `F D T`；回归 `cr14_ik_by_geometric_config_picks_the_real_g90a_solution`（`#[ignore]`） | 避免「机器选对了、人看到的字母是错的」这类最难查的假象 | Lead 实现 + 真机位姿端到端 |
| **v35** | 2026-12-13 | **G1.4 虚拟腿回执 + 两处现场事实**：① 全链 `rgx emit` → `compat ls` → `put_file` → `run_program` → `get_pose` → `kin fk --tool` 对拍，工具 `UT1=(0,0,415,−180,0,0)`（`$MNUTOOL[1,1]` 读回），**Δpos 0.0031mm / Δori 0.0072°**（门 0.05/0.01）；② `rg_run_cycles` 对同一程序回「没动」（1.1s/ABORTED），而 `run_program` 紧接着动了 25° ⇒ Profiler 段未过、疑工具通道不一致（roboguide-mcp 侧）；③ 真机下载段缺硬件 ⇒ **G1.4 门未闭**，回执与缺口写进 `docs/g14-b1-receipt-2026-12-13.md` | 把「全链能跑」从口头变成可复跑的数字回执，同时把两段真缺口钉在门表上（不许拿虚拟腿冒充闭门） | Lead 真机（虚拟控制器）执行 + FK/工具对拍 |
| **v36** | 2026-12-13 | **PRD 第 2 档 ① 人腿半边（`.rrd`）+ G2.4 工具链**：① 新增 `rgx-plan-rrd`（`rgx-viz`，rerun 依赖不进 `rgx-cli`）把 `rgx plan --out` 的 JSONL 记成 `.rrd`（142 样本 → 60,860B、magic `RRF2`；实体名与 `rgx-replay` 同一套），用法两段：`rgx plan … --out p.jsonl && rgx-plan-rrd p.jsonl p.rrd`；② G2.4 的抽取器 + 判定器在 `FEW_M7` 7 条帧上自比 PASS、+1mm 负控 FAIL、NaN 记 PARTIAL，但本机工位 `.frw` 无帧表（`$MNUFRAME` 亦全 0）、自研场景未建 ⇒ **G2.4 门未闭**，只到工具链 | 规划回放有了 Viewer 文件，「看」的人腿可走；G2.4 的缺口从「不知道缺什么」变成「缺场景」 | Lead 实现 + 实测（`FEW_M7` 帧表、CR-14iA/L 规划）+ 单测 3 条 |
| **v37** | 2026-12-13 | **G2.4 补真两源对照 + TP 包装第一件**：① 起 `FEW_M7` 读 `$MNUFRAME[1,1..6]`，与 `.frw` 布局层逐条比 ⇒ **6/6 逐位相同**（ΔXYZ 0.0000mm、ΔW/ΔR 0.000°；第 7 条只在 `.frw`）⇒ 门缺口只剩「自研重建场景」；② `roboguide-mcp` 新增 `tp_menu_open`（L2，第 65 工具）：`'A > B'` 菜单导航 + 落屏断言 + 默认不点叶子；实机面板 788×692 被模式闸拒绝（护栏生效）；README/knowledge-map/mcp-setup/CHANGELOG 与 guard 分级同步，`selftest --offline` 17/17、`gate_mcp_eval` tools=65；`test_recollect_h5` 3 条按规则仍红（等打包重采） | 工位互导的数据侧已过门，只剩场景侧；TP 从「只有只读菜单树」进到「受控导航 + 判据」 | Lead：open_workcell/read_var 实测 + MCP 工具实现与门禁（`f7bc46f`） |
| **v33** | 2026-12-13 | **T-03 现场收尾：探针清零 + 软限位入账**：① `MD:`/`UD1:` 上 12-12 的采样程序（RGXS/RGXT/RGXU/RGV/RGW 共 48 个）与 K4 期 `CR14K4D..G` 全部删除，复核 0 残留（`MD:` 297→193 文件、`UD1:` 空）；② 读通关节软限位 `$PARAM_GROUP[1].$LOWERLIMS/$UPPERLIMS`：J1 ±170、J2 −66..100、J3 −139.789..244、J4 ±190、J5 ±120、J6 ±360；③ 诚实缺口：`J2=−60,J3=−20` 的 MOTN-017 落在这组限位以内，`robot_identity` 又读不到控制器机械单元 ⇒ 下次激进姿态前先小步长探针验 | 工位回干净状态、下次采样不用再从零摸限位 | owner 同意后走控制器 FTP DELE（逐条，55 删/51 随 `.ls` 消失）+ `read_var` 读 `$PARAM_GROUP` |
| **v38** | 2026-12-13 | **G2.4 自研场景帧表：我方场景表示 + 帧表引擎 + 三方对齐（7 帧全可比）**：① 我方场景 = **glTF**（节点层级 + 摆放变换；帧节点名带 `UF:` 前缀；FANUC 世界系，不做 Y-up 转换；帧节点必须刚体否则报错）⇒ 新工具 `rgx scene frames --scene <scene.gltf>` 出帧表（schema `rgx/g24-frames/v0.1`）；`rgx-geom` 新增 `import_gltf_nodes_path/bytes`（**只读节点层级**，没网格的场景不再被 `Empty` 判死）；② **两层合并器** `rgx g24 merge`（布局层 ⇄ 控制器 `$MNUFRAME`，**先比后补**：两侧都有的分量必须一致，只有一侧有的才补；不一致直接 FAIL）——补齐了 `.frw` 里 6 条 `UserFrame` 的半值 `FrameP` ⇒ **7 帧从「只有 1 帧可比」变成「全部可比」**；③ **判定器进 Rust** `rgx g24 interop`（逐帧、三态 `PASS`/`FAIL`/**`INCOMPLETE`**）——**修掉一处假绿**：旧口径把半值帧当「不参与判定」，于是「7 帧只比 1 帧且那帧在门内」也报 PASS；Python 侧 `scripts/g24_interop.py` 同步改三态并加口径区分力用例（32.710931°），两套**独立实现**逐帧对拍（`scripts/g24_scene_gate.sh`，CI 也跑合成夹具那条）；④ 实测 `FEW_M7` 子工位（12 节点 3 层场景，**按物理重建、局部变换取整到 0.1mm/0.01°**）⇄ `.frw` 布局层 ⇄ `$MNUFRAME`：两层重叠 30 分量**逐位相同**，互导 **worst 0.0490mm / 0.0000° ⇒ PASS**（门 0.5mm/0.1°），1mm 负控 FAIL。**门仍未闭**：门原文的「独立复建 **R558LAB** 子工位」缺**几何真源**（`.frw` 的 Fixtures/Parts 全空、`layout/*.layout` 无对象、R558LAB 本机那份连布局层帧表都没有）⇒ 本轮闭的是**工具链 + 换算链口径 + 三方对齐**，量到的是**重建残差**，不是 CAD 保真度 |
| **v39** | 2026-12-13 | **G1.4 Profiler 段的工具缺陷定案并修掉：`rg_run_cycles` 的「没动」是**假阴性**（机器人真动 25°，工具报 `moved_deg=0.0`）**：三个叠加根因 —— ① 短程序窗口 < 轮询间隔（只看到 ABORTED ⇒2026-12-03 的「位移必须在 RUNNING 之后才累加」让位移恒 0）② 采样只覆盖 J1..J3（纯腕部轨迹恒判没动）③ 控制台死壳的**假回显**（`Ignoring RPC 256, connection already closed`＝命令根本没执行）被当成命令结果。修（roboguide-mcp `8cc6784`）：快照口径（与 `run_program` 同款）+ 6 轴采样 + 死壳回显降级 HTTP + `rg_run_cycles`/`run_program` 共用**同一个起跑入口** `_run_with_recovery`（`$RMT_MASTER` → RMI 释放 → RUN → 按 ERRACT 补救 MCTL-003/PROG-040）+ 回包区分「**没起来**」与「**没动**」。**实测复核**：`rg_run_cycles` 由「没动」变成「**真的动了（1/1 圈）**」（`moved_deg=25.0`、`moved_by=snapshot(短程序…)`）；护栏 4 条旧实现必红。**G1.4 仍未闭**：只剩**真机下载段**（缺硬件） |
| **v40** | 2026-12-14 | **G2.2 可达性对拍协议冻结为 v1.0（可执行细则）**：①**采样点生成规则**：四桶（`random`≥100 / `grid`≥20 / `boundary`≥20 / `extreme`≥10，合计≥150）、`random` 落 1.35× 最大臂展外接包络（**严禁生成期用 rgx 预过滤**）、`grid` 三径向层×三高度层×三方位角、`boundary` 贴四类判别边界、`extreme` **必含不可达哨兵**；**新增 §1.4 必含清单**：J 组合族（最大臂展/基座盲区/单轴软限位/**J2+J3 耦合窗口 [-61.8°,65.82°]**/腕奇异 |J5|≤3°/万向锁 |P|∈[87°,89.9°]/J1J2 同向反向）× 姿态族（水平前伸/竖直向下/侧向±90°/大滚转±135°）+ `random` 解算出的 J 组合分布硬要求（J1 覆盖≥80% 区间、J2 正负各≥15%、J5 近零与 ≥60° 各有）⇒ **覆盖不足即 `INVALID` 补采**；②**对照口径与阈值**：rgx 侧按 `--json` 的 `verdict` 四态（`reachable`/`outside_limits`/`unreachable`/`fk_error`，⚠ **不是**草案写的 OK/LIMIT/FAIL/ERR）+ RG 侧 `CHECK_EPOS` `status==0`⇒可达、`status!=0`⇒不可达（**整数码原样留档**）、**无 status ⇒ 没答**；一致率**三式**（`agreement_random_pct` / `agreement_all_pct` / `conservative_all_pct`）**分子=AGREE 数、分母=可比点数**，`EXCLUDED` 不进前两式分母、**进保守式分母**；**过门五条**（随机可比面≥100 点、**零排除红线**、前提一致（`limits_applied`+UF/UT 逐位）、`agreement_random_pct≥98%` **且** `extreme` 桶 FP=0 **且** 随机桶含非空不可达点、不一致项 100% 归档）；③**三态与失败分层**：逐点 **命中/未命中/无信息**（`match` 四值 + `tri_state` 三值视图，「控制器没答」与「真的不可达」**硬区分**：RG 无 status、rgx `fk_error` ⇒ 一律 `EXCLUDED` 且必填 `excluded_reason`；失败**自上而下先命中先归层**：①通道/环境、②前提（**两层=整批作废/INVALID**）→ ③样本 ④模型 ⑤边界（单点归因）⇒ **规则齐了、不必再设计**；⚠ **门未闭**：点集生成器/采集脚本三态映射待写，**现场点集与两侧读数待控制器恢复** |
| **v41** | 2026-12-14 | **G2.2 两项「不需要控制器」的前置落地：点集生成器 + 结果归集器（纯离线、带自测）**：① **点集生成器** `rgx reach dataset`（`crates/rgx-cli/src/reach_dataset.rs`）：按 §1.1–§1.4 产出四桶点集（`random`≥100 / `grid` 3径向×3高度×3方位=27 / `boundary` 七族=20 / `extreme` 四类=12；合计 159）；1.35× 外接包络 + SplitMix64 + `seed`（**同 seed 逐点相同**）、坐标统一 **3 位小数**、`points_sha256` 用**仓内自带 SHA-256**（NIST 三向量自测，**零新依赖**）；**生成期不做可达性预过滤**（端到端用例断言点集里必有落在包络外的点）；§1.4 七个 J 组合族（最大臂展/基座盲区/单轴软限位/**J2+J3 耦合窗口**/腕奇异/万向锁/J1J2 同向反向）与四个姿态族（水平前伸/竖直向下/侧向/大滚转）**生成器自检不过即拒跑**；`--counts` 低于协议下限直接报错。② **结果归集器** `rgx c2 report`（`crates/rgx-cli/src/c2_report.rs`）：把 rgx 四态 × RG `CHECK_EPOS`（`status==0`/`≠0`/**无 status**）映射成 §3.0 的 `match`(四值)+`tri_state`(三值)，**`EXCLUDED` 必带 `excluded_reason`**（枚举 6 值，未知即拒）、**「控制器没答」永不判不可达**；§3.2 四类归因**无兜底**（写别的名字 ⇒ 退出码 3），`boundary_tolerance` 须过三条硬数值门其一；§3.1 三式一致率的分子(=AGREE)/分母(=可比点)字面实现 + 过门五条（随机≥100、零排除、前提、≥98% 且 extreme FP=0 且随机桶含不可达、不一致 100% 归因）+ §1.4C/D 覆盖自检。③ 连带修一处内核缺口：`LimitTable` 此前**只校验不留存**耦合条目 ⇒ 新增 `couplings()` 访问器（生成器要贴耦合边界布点）。**判据**：`cargo test --workspace` 全绿（新增 17 条：生成器 6 + 归集器 7 + 端到端 4，另 limits 1）；`fmt`/`clippy -D warnings` 0。⚠ **G2.2 门仍未闭**：缺**现场点集与两侧读数**（待控制器恢复后的前置 3） |
| **v42** | 2026-12-15 | **C2 探针口径改 `any_standard_config`（撤 candidate_set_scan）+ Py 预算补登**：① 按 `docs/c2-fp-triage-2026-12-15.md` 的离线复核（22 FP 分 8×15018 config 缺覆盖 + 14×15017 未建模包络；R356/R428 无 IK 漏支；`rgx_calibrated=false` 是写死字段不是 FK 偏移证据），把探针口径从「8 个 pow2 候选」改成协议推荐的 `any_standard_config`：新增 `scripts/c2_probe_any_config.py`（点集→批次；KAREL 侧直接以 8 组标准非多圈构型字符串经 `CNV_STR_CONF` + `POS(..., cfg)` 构造 XYZWPR 再 `CHECK_EPOS`，不猜 config_data 整数；离线 `ktrans` 编译通过，单测 `scripts/test_c2_probe_any_config.py` 7/7）；模板 `scripts/rg-probe/C2CHK.kl` 不再含 base/0/256/512 候选；`c2_rg_from_probe.py` 更新元数据透传（`any_standard_config` 口径；旧 `candidate_set_scan` 报告只算探索读数）；② 协议 `docs/c2-reach-protocol.md` 明确 `any_standard_config` 为唯一可过门口径、`candidate_set_scan` 禁用、`model_side` 不得仅凭 `rgx_calibrated=false` 归因 FK 偏移；③ 起草 `docs/c2-static-probe-plan-2026-12-15.md`（Probe A config 封板 / Probe B R356-R428 J1 软限与构型 / Probe C CR-14 J2/J3 耦合窗，撤 G13X provisional；待 planner 拍板后才动控制器）；④ 补登 `docs/python-debt-budget.json`：补注册 #54 漏账的 `c2_rg_from_probe.py` + 新增 `c2_probe_any_config.py`，py_prod=11761 与预算齐（清掉 handoff §0 的 preflight ⑦ FAIL） | 让 C2 第二轮对拍不再被旧候选 scan 的假 FP/FN 污染；预算账与 CI 同步，preflight 从 FAIL 回到 PASS | #57 复核 + LOCAL ktrans 离线编译 + `test_c2_rg_from_probe.py` 17/17 / `test_c2_probe_any_config.py` 7/7 + `preflight.sh` PASS |
| **v43** | 2026-12-15 | **C2 离线 108 点包络 + 候选窗表 + A/B 实测定界（数据 diff 待审）**：① Probe A/B 已执行并复核：A 仅证 8 组 config_data 互异+CNV 一致（NUT=805306368/NUB=536870912/NDT=268435456/NDB=0/FUT=−1342177280/FUB=−1610612736/FDT=−1879048192/FDB=−2147483648）；B 仅证 R356/R428 在标准 8 构型下 NDB/FDB=0、其余=15017、旧 base=NUT 15017/zero=NDB 0，J1 −170 边界 CHECK_EPOS 与 J_IN_RANGE 一致（−169.0..−170.0 0 / −170.1..−171.0 15017）；**不外推全包络**；② 发现 J3 限位口径分歧：CHECK_EPOS(JOINTPOS)=0 接受 J3≈−166.17/−170.31，而 J_IN_RANGE=0/轴下界 −139.79（`$MRR_GRP`/`$PARAM_GROUP` 实读一致；本地 sysvar catalog 无 `$SOFT_LIM`）⇒ 对齐前 R356/R428 分支不作有效解入库；③ 离线产出 108 点包络（`analysis_20261215/envelope_108.{json,csv}`；身份式 elbow=J2+J3−85.236）+ 候选窗表（W0 G13X 误拒 4 耦合 FN；W1 elbow/J2+J3 下界 t∈(−131.740,−130.764)；W2 wrist_x 上界 t∈(817.363,826.135)；W3 组合仍漏 R027+A组4）；④ **拟议数据 diff 未 apply**：撤 `limits_cr14.json` G13X provisional couplings、R356/R428 归因 `model_side`→`sample_side`，review/ 下 diff 等 planner 复核；Probe C 改为控制点/计时/二分（不跑 4032 网格）待离线回传后批准 | 把数据侧候选窗与归因改写留成可复核 diff，避免把未实测候选窗/未对齐 J3 口径当有效限位；为 Probe C 给出控制点和候选窗输入 | Probe A/B FR（`c2_static/raw/C2STCG2.txt`/`C2STRB2.txt`）+ `analysis_20261215/*` + `review/*.diff` |
| **v44** | 2026-12-15 | **C2 数据 diff 已 apply + 零新增误拒复算；Probe C 限定只读控制点/计时完成**：① 按 planner 批准 apply `limits_cr14.json`（删 CR-14 G13X provisional couplings；joints 与 nocoupling 一致）与 `attributions_cr14_20261215_r2.json`（R356/R428→sample_side），原文件备份 `analysis_20261215/review/pre_apply/`；② 559 点复算（`rgx` release @2dc06eb，`couplings_applied=false`）：TP 86→90、FN 6→2（原 4 耦合误拒 B539/R133/R297/R415 转 TP；剩 R356/R428 未决 J3）；原 86 一致可达点全部仍可达（零新增误拒）；FP 22→39（17 条原 outside_limits+RG 非0 点变 reachable，待归因，gate 仍失败，报告 `reports/c2_cr14_20261215_nocoupling_after_apply.json`）；③ Probe C（FR `D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\raw\C2STPC.txt`）：R147 inr=1/s=0，R315 inr=0/s=15017，R193 inr=1/s=0，R402 inr=0/s=15017；R147×1000 次 CHECK_EPOS 共 28003µs（≈28µs/次）；R315/R402 六轴都在显示单轴限位内却 J_IN_RANGE=0 ⇒ J_IN_RANGE 不只读单轴限位，四点 CHECK_EPOS 与 J_IN_RANGE 同判；R356/R428 J3 口径异常仍未解；④ 限位变量只读快照 pre=post：`$MRR_GRP.$LOWERLIMS/$UPPERLIMS` rad；`$MRR_GRP/$PARAM_GROUP.$LOWERLIMSDF/$UPPERLIMSDF` 与 `$PARAM_GROUP.$LOWERLIMS/$UPPERLIMS` degrees [-170,-66,-139.79,-190,-120,-360]/[170,100,244,190,120,360]；`$SOFT_LIM` 未定义；⑤ `$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB`=1、review/限位变量恢复、lease 释放；零运动/无二分/无网格/无 `$SOFT_LIM` 写 | 固定已批准的数据侧修正并用控制点/计时实测为后续 Probe C 二分与限位模型提供依据；同时记录 J_IN_RANGE 额外约束这一反证，防止把单轴限位当全部来源 | `analysis_20261215/review/pre_apply/*`、`reports/c2_cr14_20261215_nocoupling_after_apply.json`、`c2_static/raw/C2STPC*.json|txt`、`probeC_run.log` |
| **v45** | 2026-12-15 | **17 条新 FP 离线逐条归因 + 静态双判完成（Probe ①）**：① 用 rgx accepted 关节角（limits 无耦合，release @2dc06eb）生成 `C2FP17` 静态探针（只 `J_IN_RANGE`+`CHECK_EPOS(JOINTPOS)`，零运动/无网格/无二分；FR `c2_static/raw/C2FP17.txt`）；② 17/17 双判一致（cnv 全 0）：**7 条真可达**（B529/R041/R071/R183/R251/R291/R371：`inr=1,s=0`，accepted 构型标准单圈 turns=0；旧 RG `candidate_set` 配置假阴性，旧 outside_limits 才是误拒，预期 any_standard_config 重测后 AGREE/TP），**10 条 accepted 支被拒**（B530/B531/B533/B534/B538/R018/R151/R203/R288/R441：`inr=0,s=15017`，保留真 FP，不用 W1/W2 压）；③ R356/R428 的 `inr=0,s=0` 分歧仍未在 17 条中复现，维持不作为有效解；④ `$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、review/限位变量 pre=post、lease 释放；未改任何数据/`$SOFT_LIM` | 完成 Planner 优先的 ①：区分真可达（旧 RG 假阴性）与真 FP（隐藏包络），避免用错误窗口压测；保留离线证据供 ② 小网格公式反推 | `docs/c2-fp17-attribution-2026-12-15.md`、`analysis_20261215/fp17_attribution.{json,csv}`、`ik17/*`、`probe_fp17_run.log`、`raw/C2FP17*.json|txt` |
| **v46** | 2026-12-15 | **7 条 ACCEPT 的 RG any_standard_config 重测 PASS + ②③ 探针计划待审**：① 用 `scripts/c2_probe_any_config.py` 生成 `C7ANY01/C7ANYT01`（8 组标准单圈构型）对 B529/R041/R071/R183/R251/R291/R371 重测，FR `c2_static/raw/C7ANY01.txt`：**7/7 由旧 15017/15018 翻为 status=0**（B529 命中 FDB；其余 6 条命中 NDT/FDT），确认旧 candidate_set 假阴性、改判可达/预期 AGREE/TP；② ②（单轴饱和 45 点 + J2×J3 9×11=99 点小网格，≤144 点/≤2 RUN）与 ③（R356/R428 FDB J3 扫描 18 点 + 可选 ③b ≤8 点，≤26 点/≤2 RUN）计划写入 `docs/c2-accept7-retest-and-grid3-plan-2026-12-15.md`，含零运动/租约超时回收/不碰文件/失败即止/停止判据，**本轮未执行 ②③**；③ `$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、review/限位变量 pre=post、lease 释放 | 先验证 ① 解释（旧 RG 假阴性）是否被 any_standard_config 翻案，再为 ②③ 控制点/网格/FDB 探针设定有限次数与护栏，供审核后执行 | `retest7_any_config.json`、`retest7/*`、`raw/C7ANY01*.json|txt`、`docs/c2-accept7-retest-and-grid3-plan-2026-12-15.md` |
| **v47** | 2026-12-15 | **Probe ②a/②b 执行：②a 单轴饱和 + J2×J3 99 点网格完成，②b2 出现 6 点 15018 后按护栏停手（未跑 ③）**：① 首次 C2G2A 因 KL 第375行 `jp`/`cst_ok` 未初始化 INTP-311 无 FR；修复后 `C2G2A2` 45 点全有效（cnv=0,dmax=0,状态 0/15017），基线 B0/B1/B2 均 ACCEPT；单轴 J1/J4/J5/J6 全显示限位 ACCEPT，J2 在 (44.7,72.3) 间拒，J3 下界在 (−75.84,−11.89)、上界在 (116.03,179.99) 间拒；②②b `C2G2B11`(33 点) PASS、`C2G2B21`(66 点) FR 完整/dmax=0/快照 diff=0 但 6 点 `15018`（(50,244),(70,244),(85,200),(85,244),(100,200),(100,244)），guard 按“状态非0/15017即停”判 FAIL；③ 99 点网格共 ACCEPT85/REJECT51/**DIVERGE2**（(-66,-139.79),(-45,-139.79) 出现 inr=0/s=0 与 R356/R428 同类）/**15018 6**；三批每点 dmax=0、批次快照 diff=0，RMT 2/KAREL1/lease 释放/ERRACT 空/CURPOS 0；**未跑 ③a/③b、未重试** | 记录 ② 实测隐藏包络形状与分歧/15018 异常，按护栏停手等复核前不扩大探针 | `docs/c2-grid2-results-2026-12-15.md`、`grid2/analysis/grid2_results.{json,csv}`、`grid2_matrix.txt`、`grid2/raw/C2G2A2.txt|C2G2B11.txt|C2G2B21.txt`、`grid2/snapshots/*` |
| **v48** | 2026-12-15 | **②b 离线图/分界判读 + ③a 两 DIVERGE 点 J3 邻域一次 RUN（阈值未达，不升 ③b）**：① ②b 结果图画在 `grid2/analysis/j2_j3_outcome_map.png`（9×11 矩阵；ACCEPT 85/REJECT 51/DIVERGE 2/15018 6）；分界非单一直线（多瓣/缺口）；6 个 15018 按 planner 定性为未判定边界/高角禁区，不计入通过率；② ③a `C2DV3C` 24 点（J2=-66/-45 × J3 -150..-130）：24/24 cnv=0、dmax=0、inr=0；J2=-66 全 12 点 DIVERGE（无翻转）；J2=-45 前 10 点 DIVERGE、J3=-134/-130 两点 REJECT；③ 预登记清晰翻转需两侧各≥3连续同状态且迁移间隔>0.1°：J2=-66 无迁移、J2=-45 REJECT侧2<3 ⇒ threshold_met=false，按指示不升 ③b、回传未决；④ RMT 2/KAREL1/review 恢复并读回、lease 释放、ERRACT 空、CURPOS 0；未改数据/`$SOFT_LIM` | 记录 ②b 离线图/边界事实与 ③a 收窄结果，并用预登记阈值避免无证据升级 ③b | `docs/c2-grid2-chart-and-3a-results-2026-12-15.md`、`grid2/analysis/{j2_j3_outcome_map.png,boundary_analysis.md,div3a_results.json,div3a_criteria.json}`、`grid2/raw/C2DV3C.txt`、`grid2/snapshots/C2DV3C_*` |
| **v49** | 2026-12-15 | **G2.2 any_standard_config 全量重跑（559×8=4472 CHECK_EPOS，28 批）+ 报告；gate 仍失败**：① 新目录 `c2_r2_any`，28/28 批 PASS（275.29s），FR `raw/C2D15Y01..28.txt`，29 个快照 diff 全 0，RMT 2/KAREL1/review/ERRACT 空/CURPOS 0/lease 释放；② RG ok=103（旧 candidate_set 92→+11：7 条 ACCEPT + B536/B542/B543/R027），非0状态 15018:3299/15017:349；③ 报告 `report_final.json`：TP101/FP28/FN2/TN428，random 482/500=**96.4% <98%**，全批94.633%，excluded0，extreme FP=1(E553)，gate_g22_pass=false；30 条不一致全归 model_side（28 FP：①确认10 + 旧残留18；2 FN R356/R428 留待查）；④ 边界残留清单写入 `docs/c2-boundary-residuals-2026-12-15.md`（DIVERGE=标准配置求解不可行，停止追隐藏 J_IN_RANGE；6 个 15018 未判定边界不计通过率）；⑤ 未碰旧数据/`$SOFT_LIM` | 用正确 any_standard_config 真值收官 G2.2 实验并记录准确 gate 结果/剩余差异，不把扩大真值误报为过门 | `docs/c2-g22-any-config-report-2026-12-15.md`、`docs/c2-boundary-residuals-2026-12-15.md`、`c2_r2_any/{c2_rg.json,report_final.json,summary.json,raw/*,snapshots/*,logs/*}` |
| **v50** | 2026-12-15 | **18 条残留 FP 离线分析（含 E553）与 R356/R428 判定；未改阈值/标定**：① 逐条读 accepted 关节/config(cr14夹具)/几何并校验全部可行 IK 支：**17/18 全部可行支落在旧86接受包络外**（folded 9：B545/B547+R058/R104/R117/R127/R315/R410/R421，J2+J3<−45.527；extended 8：B544/B546+G020/G021/R084/R365/R380/R402，wrist_x>817.363）；15017/15018 非两条独立机制（B544–547 mixed 含15017；仅 E553 全构型纯15018）；② **E553 离群**：两支可行解都在界内（sum25.48/wrist550/elbow−59.76），②b (J2,J3) 落在 ACCEPT 域，却8/8构型纯15018 ⇒ 共用包络修复最多清17/18，extreme FP 仍失败；提出 E1 静态探针计划（≤4点，E553两支+对照，待批未跑）；③ **R356/R428**：RG any 命中 NDB/FDB，8解均违6轴显示限位（FDB J3 −166.17/−170.31 低于下界26/30°），FK残差~1e-7mm无标定信号；Probe B CHECK_EPOS=0/J_IN_RANGE=0分歧 ⇒ 记 model_side 解释/观察，不补标定不调阈值，FN 保留非有效解；④ 本轮纯离线、未动控制器；产物 `fp18_offline/*`、图 `fp18_envelope_map.png` | 先分清 18 FP 的共同包络机制与 E553/ R356/R428 特例，避免用统一阈值或重标定过拟合；为是否/如何修提供可复核证据 | `docs/c2-fp18-offline-analysis-2026-12-15.md`、`c2_r2_any/fp18_offline/{fp18_analysis.json,csv,fp18_envelope_map.png,all_feasible_ik.json,r356_r428/*}` |
| **v51** | 2026-12-15 | **E1（E553 静态探针）PASS + 接受面包络修复代码/测试（PR 待审未合）**：① E1 `C2E1` 3 点（E553 两支 + R291 对照）全部 `cnv=0,J_IN_RANGE=1,CHECK_EPOS(JOINTPOS)=0,dmax=0`，FR `c2_static/e1/raw/C2E1.txt`；E553 两可行支 JOINT 均被接受而 XYZWPR 8 构型纯15018 ⇒ XYZWPR/config 映射问题，非包络拒绝；RMT 2/KAREL1/review/限位 pre=post、lease 释放；② 代码：`AcceptanceSurface`（`min_j2_plus_j3`/`max_wrist_x_mm`/source）进 `limits.rs`、`ReachOptions.acceptance` 在 `reach.rs` 筛解全拒→`OutsideLimits`、`apply_limits` 注入并输出 `acceptance_applied`；**不动标定/单轴阈值、不改 limits_cr14.json**；③ 测试：rgx-kin 2 新单测 + rgx-cli 2 新 reach_cli 测试；fmt/clippy/workspace test 全绿；临时 limits 验证 559：reachable 129→104（17目标FP全命中+Probe①8条），101 TP 全保；报告 random 99.20% (496/500) 过随机门，仍 extreme FP E553 + J1覆盖27/36 fail；④ E1 已确认 E553 不需要改包络，但本 PR 先不合入待复核 | 用最小机制修复 17 条折叠/伸展残留 FP，不重标定/不调阈值不过拟合；E1 证明 E553 是独立 config/pose 问题 | `docs/c2-e1-and-acceptance-fix-2026-12-15.md`、`crates/rgx-kin/src/{limits.rs,reach.rs}`、`crates/rgx-cli/src/reach.rs`、`crates/rgx-cli/tests/reach_cli.rs`、`c2_static/e1/*`、`analysis_20261215/limits_cr14_with_acceptance.json` |
| **v52** | 2026-12-15 | **数据补丁待审 + J1 覆盖口径复核（选 B 补采 random）+ 控制器探针计划待批**：① 数据补丁另行 PR #68（未改实际 limits_cr14.json；diff/proposed/备份见 data review；临时副本 559 预验证 reachable129→104、25 FP→outside_limits=17旧残留+Probe①8、101 TP全保；报告 random99.20% 过随机门但 extreme FP E553+J1覆盖27/36 fail）；② 覆盖复核：预过滤旧129仓30/36，接受面过滤后79可达27/36（丢箱5,9,27）；协议§1.4C按解算J分布且80%门槛不放宽 ⇒ 不选预过滤重算，选B补采；固定seed20261216新增random300离线合并121可达33/36（缺10,17,18），其它覆盖全过，新dataset计划859点（旧559+新random R501..R800）；③ 控制器计划待批：A `C2X16B/T` 15批2400 CHECK_EPOS补采300 random（预计~2.5min）；B E553 E2a config_data turn位域+XYZWPR映射（1 RUN≤24 cfg，E2b JOINT2POS最多2点，接口先核）；④ 本轮未跑新控制器探针、R151/R288保持待小网格禁止硬编码 | 固定覆盖口径结论并拆出可审数据补丁/探针计划，避免用预过滤放宽或直接改数据/盲调控制器 | `docs/c2-coverage-j1-and-controller-plans-2026-12-15.md`、`docs/c2-limits-acceptance-data-patch-2026-12-15.md`、`analysis_20261215/coverage/*`、`review/limits_cr14.*` |
| **v53** | 2026-12-15 | **数据补丁 apply 重验 PASS + 计划 A（300 random）PASS + E2a（E553 config_data）PASS**：① `limits_cr14.json` sha a5e83ee8→3ea2a806 已 apply；559 重跑 reachable129→104、25 FP→outside_limits 与预期逐点一致、101 TP+E553/R151/R288 保持可达，匹配临时预跑、无需回滚；② `c2_extra_any` 15批/2400 CHECK_EPOS 全 PASS（148.21s），16个快照diff全0，RG ok=42/nonzero=258/missing0（15018:1792/15017:272）；与 rgx 对比 FN R662、FP R721；合并覆盖 J1 33/36 等全过；③ E2a `C2E2A` 16配置全 cnv0/dmax0；turn位域 bit0/bit8/bit16=1/0x100/0x10000（高字节bit31/29/28=F/U/T）；E553 pose被 `F U T,0,1,0`(0xB0000100) 与 `N U T,0,0,1`(0x30010000) 接受=>根因是 turn位缺失，E2b按条件不跑；④ 状态全部恢复/lease释放/零运动；未改其他数据/$SOFT_LIM | 验证数据补丁正确应用、补齐 random 覆盖、钉死 E553 config_data/XYZWPR 位域根因 | `docs/c2-apply-verify-plan-a-e2a-2026-12-15.md`、`limits_cr14.acceptance_apply_verify.json`、`c2_extra_any/{c2_rg.json,raw/*,snapshots/*,logs/*}`、`c2_static/e2/{raw/C2E2A.txt,e2a_results.json}` |
| **v54** | 2026-12-15 | **859 点合并冻结集 + 完整 C2 report（coverage 通过，gate 仅剩 E553 extreme FP）+ 计划A两条不一致离线诊断**：① 新 `dataset_id=c2_cr14_20261215_s20261215_u20261216` / sha `cb407a13...` / 859点（旧559逐点原样+新 random300 R501..R800），旧文件未改；RG ok145/nonzero714/missing0；rgx reachable146/outside_limits96/unreachable617；② report_859_final：TP142/FP4/FN3/TN710；random 794/800=99.25%，全批99.19%，excluded0；**coverage_ok=true（J1 33/36）**；7条不一致全归 model_side；gate fail 仅 extreme FP=1(E553)；③ 诊断：FN R662 同 R356/R428（8 IK 全超单轴，近支 J3=-165.45 低于下界25.66，FK残差~2e-8无标定信号，model_side观察）；FP R721 与 R151/R288 同型（accepted解单轴内/J2+J3=223.98/elbow138.74/wrist157.66，但(J2,J3)在高J2高J3 REJECT瓣，未建模隐藏包络待小网格）；④ E553 turn位仅文档记录+后续建议（config_data bit0/8/16 turn，当前不改代码）；⑤ 修 docs data patch stale标题/sha；不动其他数据/$SOFT_LIM/阈值/标定 | 完成 859 全量报告与覆盖修复验证，诊断两条新不一致并固定 E553 后续方案边界 | `docs/c2-merged859-report-and-diagnosis-2026-12-15.md`、`analysis_20261215/merged_859_20261215/*` |
| **v55** | 2026-12-15 | **E553 受控静态探针 PASS + RG truth 补丁 proposed（gate=true）+ R151/R288/R721 离线小网格分析**：① `C2ST553/C2ST553T` 4点（E553+E557/E558/E559）288 CHECK_EPOS（E553 216=8×27 turns，对照24/点），仅 CNV_STR_CONF/POS/CHECK_EPOS；FR `c2_static/e553grid/raw/C2ST553.txt`；services.txt pid12008 + HTTP CURPOS Hostname=ROBOT 确认；RMT2/KAREL1/review恢复、diff0、ERRACT空、CURPOS0、lease释放；② E553 8 turn 变体 status0（NUT 0,0,±1；FUT turn2=±1 全部 turn3），standard turns0 仍全15018；turn位=bits0/8/16 有符号8位槽，高字节 bit31/29/28=F/U/T；E557 8 hits/E558 0/E559 4；③ 旁车 `rg_truth_e553_turngrid_sidecar.json`+proposed truth diff/verify（旧 c2_rg_859 未覆盖）；proposed truth重跑859 report：TP143/FP3/FN3/TN710、random99.25%、全批99.302%、coverage_ok=true、gate_g22_pass=true、fail reasons=[]；等PR/复核后apply；④ 小网格离线脚本 `smallgrid_r151_r288_r721/analyze_smallgrid.py`+result：R151/R288所在格3/4 REJECT，R7214/4 REJECT；最优线性仅70.33%、最优合取62.64% ⇒ 无统一简单公式，禁硬编码/W1W2，R356/R428/R662 未处理 | 补齐 extreme 桶 config turn 采样缺口以合法过 gate，并把三条隐藏包络 FP 的小网格边界证据固定可复现 | `docs/c2-e553-truth-patch-and-smallgrid-2026-12-15.md`、`c2_static/e553grid/*`、`merged_859_20261215/rg_truth_e553_turngrid_sidecar.json`、`merged_859_20261215/review/e553_truth_patch/*`、`smallgrid_r151_r288_r721/*` |
| **v56** | 2026-12-15 | **E553 RG truth 补丁已 APPLIED & VERIFIED**：① apply 前核验旧 `c2_rg_859.json` sha fc38e904=backup、proposed sha 49518bdd；落盘后实际 sha=49518bdd，diff 仅 E553+summary（E553 15018→0/ok true，summary ok145→146、non_zero714→713、15018 5091→5083）；② 由 applied truth 重新生成 `rg_859_for_report.json` 并重跑 `report_859_final.json`：gate_g22_pass=true/fail=[]/TP143 FP3 FN3 TN710/random99.25%/全批99.302%/coverage_ok=true/excluded0，与 proposed report 逐点一致；③ verify `e553_truth_patch_verify.json` applied=true，旧 derived/report 备份 `pre_apply_derived/`，旁车/旧truth备份保留；旧冻结 dataset、limits_cr14（sha 3ea2a806...）及其他数据/$SOFT_LIM/标定/阈值未动；无控制器调用 | 将批准的 E553 truth 补丁正式落盘并复跑报告确认 gate 合法通过，保持可追溯备份 | `docs/c2-e553-truth-patch-and-smallgrid-2026-12-15.md`、`merged_859_20261215/{c2_rg_859.json,rg_859_for_report.json,report_859_final.json,review/e553_truth_patch/*}` |
| **v57** | 2026-12-15 | **G2.2 单项过门收口（C2 可达性，单项对拍≠C1 闭合）**：① 报告 `report_859_final.json` 快照补全为 RG V9.40179 / 工位 RGXCRX02HandlingPRO1 / CR-14iA/L / `rgx_commit 9ff9c6c` / dataset `c2_cr14_20261215_s20261215_u20261216` + `points_sha256 cb407a13...`（并补 report_id/captured_at/dataset/rg_probe；points/summary 未变，旧版备份 `review/snapshot_finalize/`）；② 结果 `gate_g22_pass=true`、fail=[]、TP143/FP3/FN3/TN710、random 794/800=99.25%、全批99.302%、excluded0、coverage_ok=true；6 条 mismatch 全 model_side 归档为遗留 backlog（FP R151/R288/R721，FN R356/R428/R662）；③ limits_cr14 sha 3ea2a806、RG truth sha 49518bdd（备份 fc38e904 + 旁车）；④ 收口/handoff 文档 `docs/handoff-2026-12-15-g22.md`；C2 单项边界/四元组/回滚/backlog 全记录；C1 碰撞分项仍缺非GUI参照；未改冻结集/阈值/控制器 | 固定 G2.2 结论快照、补全报告元数据并如实标注单项边界与遗留项 | `docs/handoff-2026-12-15-g22.md`、`report_859_final.json`、`docs/requirements.md` §1.11 C2 |
| **v58** | 2026-12-16 | **v0.2.0 Windows EXE+UI 冲刺（范围冻结）**：① 用户/监工拍板 8–10 天冲刺交付 **可双击的 Windows EXE + UI**（`rgx.exe` + `rgx-gui.exe`），固定 zip `rgx-v0.2.0-win-x64.zip`；② UI 用现有 `crates/rgx-viz/src/bin/rgx-gui.rs` 骨架扩展、**不重写 GUI**：常用四机型 210F/280/360/400L 快捷选机（自动扫本地 Robot Library）、保存弹窗（`.ls` / `moves.json`，默认路径、FANUC 文件名提示）、一键体检（调 `rgx check --json` 同源，红/黄/绿：PASS/INCOMPLETE/FAIL/错误，含过期提示）、占位线框 3D（**不做真模型着色渲染**）；③ 内网包默认带 `ktrans.exe`（`-NoKtrans` 可关），随包 `BUNDLED.txt`（来源/字节/sha256/许可提醒）+ SHA256SUMS；`rgx-gui` 子进程隐藏黑窗、同目录自动找 `rgx.exe`；④ **冻结后置**：C2 残留 6 点/C1/C3/C6/Rerun 嵌入/Mac 发版不并入本冲刺；⑤ 已知边界：对拍逐步完善，当前仅占位线框；本地门禁 6 绿 + 4 语料门 SKIP（本机无语料真源）；四机型真屏载入/播放/改点/导 `.ls` 冒烟 PASS | 把已有 `rgx` 内核包装成主人可双击验收的 Windows 桌面交付，同时锁死范围不继续打磨 99.x 残留 | `docs/handoff-2026-12-16.md`、`docs/release-notes/v0.2.0.md`、`crates/rgx-viz/src/{studio/presets.rs,studio/health.rs,bin/rgx-gui.rs}`、`scripts/package-release.ps1` |
| **v59** | 2026-12-16 | **v0.2.0 首测 UX 硬短板补强（Planner 核对，只开 PR 不发 Release/tag）**：① **P0 3D 鼠标相机交互**：`studio::camera::OrbitCam` 纯函数（左/右键轨道旋转、中键平移、滚轮缩放、`reset` 回原生取景；俯仰限幅 ±89°、缩放倍率下限 0.15/上限 6.0，补 4 条单测）；`rgx-gui` 新增 `camera_controls` 系统，**仅当 `!egui_wants.wants_pointer_input()` 时响应**（拖左侧滑杆不串动）；顶栏加「一键重置视角」；② **P1 导出`.ls`联动校验**：`Studio::export_points_ls` 导出成功后自动调 `rgx compat ls --json`，`studio/compat.rs` 解析 `loadable/codes/reasons`（正控/负控/坏 JSON 3 条单测），面板用绿/红显示 `rg_loadable = true/false` + 错因码；③ `.github/workflows/ci.yml` 删除 push/pull_request 触发，仅留 `workflow_dispatch`；④ 冻结：继续后置 rust #51/#49/#18/#8/#7/#6/#5/#2（不动） | 修 v0.2.0 首测两项 UX 硬短板：3D 相机不能转/缩与导出 `.ls` 无装载器回执；同时按 Planner 要求停止 push/PR 自动 CI 消费 | `crates/rgx-viz/src/{studio/camera.rs,studio/compat.rs,studio/app.rs,bin/rgx-gui.rs}`、`.github/workflows/ci.yml`、`docs/handoff-2026-12-16.md` |
| **v60** | 2026-12-16 | **R1 解析健壮性硬化 + R2 C2 方法学口径降级（只开 PR，不发 Release/tag，不碰冻结区）**：① **R1（issue #77）**：`rgx-fmt/src/error.rs` 新增 `ParseError` typed error（`ParseErrorKind` 分类 + Display/Error/Deref/From<String>，旧消息文本不变以保 CLI/GUI JSON 契约）并接入 `.ls/.tp/.sv/.va` 公开解析入口；新增 `tests/fixtures/malformed/` **32 份畸形夹具**与 `crates/rgx-fmt/tests/malformed_inputs.rs`（32 份全部喂四解析器 + compat/split fail 0-panic），修 4 处输入可控 panic（LS 倒序花括号切片、TP 段1/属性区越界、SV 记录 off 越过 body、SV cstr/parse_instance 越界）；新增 `crates/rgx-cli/tests/malformed_cli.rs`（scan/fmt roundtrip/compat ls 全 32 份无 panic）；**未并入 1262 行 repro_gate.py**；② **R2（issue #78）**：在 `docs/handoff-2026-12-15-g22.md` 新增 §0 方法学边界降级标注并同步 §1.11 C2——acceptance 端点 R147/R193 明确为同批 859 点样本端点（非独立新 seed 跨 seed 物理边界，25 条 FP 改判属样本内标定，独立复验未做）；E553 truth 补丁明确为 any_standard_config 从 turns=0 局部扩至含 turn 位的有界探索口径（仅 C2ST553 4 点 + E2a 16 配置受控探针，未全量重跑 859 点）；C2 继续冻结，未重跑控制器/未动数据阈值 | 按 Planner 只合引擎健壮性并诚实降级 #78 两点方法学口径 | `crates/rgx-fmt/src/error.rs`、`crates/rgx-fmt/tests/malformed_inputs.rs`、`crates/rgx-cli/tests/malformed_cli.rs`、`tests/fixtures/malformed/*`、`docs/handoff-2026-12-15-g22.md`、`docs/requirements.md` §1.11 C2 |
| **v61** | 2026-12-16 | **#83 畸形夹具漏交止血 + #82 注释乱码清扫（只开 PR）**：① `.gitignore` 仅放行 `tests/fixtures/malformed/` 下纯合成 `*.tp`/`*.sv`，补齐 #80 漏交的 09–25 共 17 份（合计 32/32 入 git）；`malformed_inputs.rs` 增防漏交断言 `git ls-files tests/fixtures/malformed` = 32 且与磁盘逐名一致；② 修 `studio/camera.rs::view_proj` 乱码注释并横扫 `crates/` 同类损坏（另修 `rgx-kin/src/config_fit.rs` 注释 `构型信息`）；③ 无真实产线数据入库；验证干净检出 cargo test/clippy/fmt（含 workbench）+ release-gate | 修复 #80 提交态仅 15/32 夹具导致 clean checkout 必红 | `.gitignore`、`tests/fixtures/malformed/*`、`crates/rgx-fmt/tests/malformed_inputs.rs`、`crates/rgx-viz/src/studio/camera.rs`、`crates/rgx-kin/src/config_fit.rs` |
| **v62** | 2026-12-16 | **v0.2.1 候选：rgx-gui 原生文件对话框 + 打包自检加固（只开 PR，不发 Release/tag）**：① `rgx-viz` 仅在 `workbench` feature 引入 `rfd 0.17`，离线内核默认 feature 零新增外部 crate；`rgx-gui` 在模型 `.def`/程序 `.ls`/`traj.jsonl`/网格 STL/OBJ/`rig.json` 载入区加「浏览…」，保存弹窗加「选择位置…」，手填框与既有按钮保留兜底；② `package-release.ps1` 自检加固：ktrans 暂存字节一致、`BUNDLED.txt` 覆盖 `rgx.exe`/`rgx-gui.exe`/`ktrans.exe` 哈希或 `-NoKtrans` 标记、zip 包内 `BUNDLED.txt` 与暂存一致、`rgx-gui.exe --version` 冒烟；③ workspace 版本升 `0.2.1`，产出 `dist/rgx-v0.2.1-win-x64.zip`（7 entries，含 ktrans 与 BUNDLED.txt）；④ 真屏实测 Browse `.def`/`.ls` 载入、手填兜底、导出「选择位置…」落盘；fmt/clippy（含 workbench）/workspace tests/release-gate（6 门绿+4 语料门 SKIP）/package-release 全 PASS；未发 tag/Release、未碰冻结 issue | 补齐 Windows GUI 原生文件选择/保存路径短板并把 v0.2.1 打包自检链验到位 | `crates/rgx-viz/src/bin/rgx-gui.rs`、`crates/rgx-viz/Cargo.toml`、`scripts/package-release.ps1`、`Cargo.toml`、`Cargo.lock`、`docs/requirements.md` |
| **v63** | 2026-12-16 | **独立评审 P2 三处小收尾（只开 PR）**：① `studio/traj.rs::rgx_command` 改为 `#[cfg(windows)]` / `#[cfg(not(windows))]` 双分支，消掉非 Windows `let mut` unused_mut；② `rgx-fmt::error::ParseError` 删除未兑现的公开 `offset` 字段与 `at` 构造（全仓无调用、恒 None），保留 kind/message/Display/Deref/From 契约；③ C2 方法学口径措辞改准为「C2ST553 4 点 + E2a 16 配置」（requirements §1.11 C2、v60、handoff-2026-12-15-g22.md 同步） | 独立评审发现的三处真实小瑕疵收口 | `crates/rgx-viz/src/studio/traj.rs`、`crates/rgx-fmt/src/error.rs`、`docs/requirements.md`、`docs/handoff-2026-12-15-g22.md` |
| **v64** | 2026-12-16 | **#89 网格导入单位启发式（只开 PR）**：`rgx-geom::mesh` 新增纯函数 `normalize_suspected_metre` + `mesh_bbox_max_extent` + 阈值常量 `SUSPECTED_METRE_MAX_EXTENT=5.0`/`METRE_TO_MM=1000.0`：**仅当包围盒最长边 < 5（mm 口径）** 判疑似米制并 ×1000，正常 mm 网格零改动；`rgx-viz` 两个入口接入：`studio::model::import_mesh`（STL/OBJ）与 `StudioModel::load_rig_json`（triangle_soup，逐节判断）并分别返回单位说明 `Option<String>`/`Vec<String>`，`Studio` 写入面板日志让用户看见（`检测到疑似米制网格（包围盒最长边 X < 5，mm 口径），已 ×1000 转毫米`）；单测：geom 3 条（换算/mm 不动/边界 5.0 不换算）+ viz STL 与 rig.json 路径各 1 条 + Studio note 可见性 1 条；`docs/self-collision.md` §4 注明 mm 约定与启发式；fmt/clippy(geom+viz，含 workbench)/test 全绿（无语料依赖） | 修 #89：ROS/URDF STL 顶点为米、rgx 期望毫米，直接导入 1000 倍错位不可见 | `crates/rgx-geom/src/{mesh.rs,lib.rs}`、`crates/rgx-viz/src/studio/{model.rs,app.rs}`、`docs/self-collision.md`、`docs/requirements.md` |
| **v65** | 2026-12-17 | **T5 rgx-viz 零门槛模板 + `.ls` 3D 轨迹回放 + 点位 Undo（只开 PR）**：① 三套**零依赖教学场景** `studio/template.rs`（编译期内嵌合成 def/轨迹/障碍盒/限位，不起 `rgx` 子进程）：正常搬运→绿 PASS（限位+障碍均过）、碰障碍→红 FAIL（TCP 与障碍盒 `interference` 命中）、越界→黄 WARN+FAIL（J1 超 ±20° 教学限位，**不算 PASS**）；`HealthVerdict::Incomplete` 黄灯文案改为「黄 · INCOMPLETE（缺输入项未查，不等于 PASS）」并新增 `is_pass()`（仅 PASS 为真）；GUI 左栏三按钮 + 彩色分项展示；② `.ls` 导入→FK 轨迹回放：`rgx-viz` 新增 `rgx-fmt` 依赖，`Traj::from_ls_file/from_ls_bytes` 进程内直读简单 J/L/C `.ls`（共享 `rgx-fmt` 解析器，零外部子进程；PR/偏移/帧表/% 速度等复杂特性报错并回退 `rgx kin traj` 子进程）；`Studio::prepare_program` 对 `.ls` 先直读后 CLI 回退，`program_synth.ls` 实测 3 段/83 帧/端点 465→565；③ 点位编辑：`PointTable` UndoStack（快照含程序名/行/脏标记，undo/redo 逐字段还原；GUI Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z + 按钮）、导出前 `.ls` diff（相对载入基线的 `-`/`+` 行，GUI 保存弹窗预览）、`validate_program_name` 实时提示（下划线/>12 字符/纯字母自动拦并建议 `RGXDEMO01`，导出按钮禁用且导出 API 返回带建议的错误）；④ selftest 扩为 12 步全 PASS（模板红/黄/绿 + INCOMPLETE != PASS、`.ls` 帧数/端点、Undo/Redo/ diff、非法名拦截）；单测覆盖全部断言；`cargo test -p rgx-viz`/`rgx-studio-selftest`/fmt/clippy workspace all-targets/test workspace 全绿 | 补齐零门槛教学模板、`.ls` 回放闭环与点位编辑撤销/导出前 diff/程序名规范提示 | `crates/rgx-viz/src/studio/{template.rs,app.rs,edit.rs,traj.rs,health.rs,selftest.rs,mod.rs}`、`crates/rgx-viz/src/bin/rgx-gui.rs`、`crates/rgx-viz/Cargo.toml`、`Cargo.lock`、`docs/requirements.md` |
| **v66** | 2026-12-16 | **#87 IK 吞吐优化第一刀（P1 子集，只开 PR）**：① `Link::zero_placement` 改零分配 fold（同乘法顺序）；② 新增 `fk::forward_tcp`（TCP-only，共享 `forward_impl` 跳过 frames/geometry 分配）+ `RobotModel::tcp_pose` 走它，单测对 3 份夹具 900 组随机关节断言 `forward_tcp == forward.tcp` 逐位相等；③ IK `residual` 预计算 target 矩阵、`current.to_mat4()` 只算一次，消掉每轮重复 Pose↔Mat4 往返；`cargo test -p rgx-kin --lib` 170 passed、debug 套件 15.44s→12.85s（同机粗测）；语义/判据不变，后续 P1 解析雅可比与 P2 并行仍待做 | 推进 #87 性能待办 | `crates/rgx-kin/src/{model.rs,fk.rs,ik.rs}` |
| **v67** | 2026-12-16 | **#87 IK 吞吐第二刀（P2 跨核批量并行，只开 PR）**：① `rgx_kin::reach::check_points` 抽出单点核 `check_one`，点数 ≥8 且多核时用 `std::thread::scope` + 原子动态领任务并行（不引 rayon），结果按原索引排序拼回（与串行逐位一致，新增并行=串行单测 + 双跑确定性）；② `rgx-cli::selrate` 新增 `evaluate_all`，同法并行批量评估（≥8 行启用），输出顺序/JSON 与串行逐字节一致；③ 本机 20 逻辑核 Release 实测（≥5 次中位数）：`reach` 100 点 1.546s→0.224s（6.9×）、`kin selrate` 1226 点 18.834s→2.467s（7.6×）、单远点 0.134s→0.127s（1.06×，单点不走并行）；等价门：bulk330l 1226 点 selrate JSON + reach 100 点 JSON + 单远点 + 280L 留出集 selrate JSON 与基线二进制逐字节一致；语义/判据不变 | 推进 #87 性能待办（P2 批量并行，预期 100–200× 中的跨核部分落地） | `crates/rgx-kin/src/reach.rs`、`crates/rgx-cli/src/selrate.rs` |
| **v68** | 2026-12-17 | **#87 IK 吞吐 P1 完整核（解析几何雅可比 + PreparedModel + 球壳/早停，只开 PR）**：① `fk::PreparedModel` 预编译 zero/逆矩阵/四杆曲柄与安全球壳外半径，`tcp` 与 `forward` 同乘法顺序（逐位等价由单测钉住），`tcp_with_jacobian` 给基座系几何雅可比（四杆 J2 平移列 + 角速度 0）；② `ik` 新增 `ResidualInfo` 与解析几何雅可比（位置 `J_geo` + 姿态 `-J_l^{-1}(phi)·Rc^T·omega`，中心差分相对误差 <1e-6 单测），`solve_seed` 按选项/模式走解析或旧 7× 数值差分，`RGX_IK_NUMERIC_JACOBIAN=1` 旧路径回退；带 `indistinguishable_joint_groups` 的歧义模型（330L/280L J4/J6 共轴）全解扫描自动走旧数值路径，保持 `selrate/kin ik` 解集逐字节不变；③ `reach` 新增 `ReachOptions.early_stop`（`RGX_IK_NO_EARLY_STOP=1` 回退全扫）与 `solve_early`：按 `keep_solutions` 在满足限位/耦合/接受面后早停，解析快路径；球壳外（`outer_radius_mm`）目标允许迭代平台短停并保留 best residual；④ 保留 PR #88 的零分配 FK + P2 `std::thread::scope` 并行；**不追 Pieper P3**；本机 WSL2 6 逻辑核 Release 5 次中位：reach100 CLI 0.484s→0.027s、单点 0.115s→0.029s（库核 1.21ms）、远点 0.154s→0.037s（库核 14.46ms）、330L selrate 5.26s→2.70s（origin/main 27.9s→2.70s）；330L selrate 1226/280L 76 留出/CR-14 559 reach/远点 JSON 与旧实现逐字节一致；早期解的奇异连续/歧义点单列，回退开关可取全量逐字节 | 完成 #87 P1+P2 低风险性能核（不改正确性口径；回退路径齐全） | `crates/rgx-kin/src/{fk.rs,ik.rs,reach.rs}`、`crates/rgx-cli/src/selrate.rs`（PR #88 rebase） |
| **v69** | 2026-12-17 | **文档同步 GitHub Actions CI 移除（#95 / `d5a14c2`，仅文档、不改代码/版本/不发布）**：① §1.9 Mac 线现行判据从已删除的 `ci.yml` `macos-portability` job 改为本地 `cargo check` / 跨平台编译检查与 PR 审查清单；明确 GitHub Actions CI workflow 已按主人决定移除、不再要求 GitHub Actions；② 同步 `docs/architecture-decisions.md` ADR-003 现行判据（注明 CI 已移除，只改现行判据不动历史决策记录）、`docs/agent-sop.md` §6.1 本仓 `.github/` 现状（无 PR 模板 / 无 `pr-checks.yml` / CI workflow 已移除；`REVIEW-WANTED` 仅为信号非闸门）与 `docs/handoff-2026-12-17.md` CI 后续补记 | 主人已决定 rust 仓库不需要 GitHub Actions CI，PR #95 已合入移除 `.github/workflows/ci.yml`；现行文档仍引用已删 job 需对齐，后续验收以本地门禁为准（Billing 阻塞不再作为待办） | 主人决定（#95 `d5a14c2`）+ 监工派单 |
### 1.14 与 RG 的衔接：**借组件，不借 RG 本体**（2026-12-08 用户定）

**用户原话（逐字）**：
> 「发版能带依赖，Q4不需要RG本身，组件即可」

⇒ 「仍用 RG 的那一小部分」要**收缩到组件级**，不是依赖整个 ROBOGUIDE 应用：

| 借什么 | 具体是什么 | 怎么随包/随机器拿到 |
|---|---|---|
| **编译器组件** | `ktrans.exe`（WinOLPC）：把 `.KL` 编成控制器可加载的 `.pc` | **随发版包带**（`package-release.sh --with-compiler <path>`）⇒ 没装 RG 的机器也能离线编 `.pc` |
| **控制器侧组件** | 虚拟控制器 `frvirtual.exe`、ASCII 装载器等 | 装在**装了 ROBOGUIDE 的 Windows** 上即可（不需要开 RG 的 GUI） |
| **RG 现场报告**（对拍参照） | 可达/轨迹/节拍/碰撞的参照结论 | 同样取自那台机器；**若只需要编译，不需要 RG 本体在运行** |

⇒ **因此软件形态定为**：**离线内核 + 随包组件**（编译）+ **可选的控制器组件联动**（下载/遥测），
**不把「必须装 ROBOGUIDE」当成前置条件**。

⚠ **组件的边界**：组件是**厂商专有二进制** ⇒
- **不入本仓、不入 git**（只随构建产物分发）；
- 随包时必写 `BUNDLED.txt`（来源路径 / 字节数 / sha256 / 一句许可提醒）⇒ **再分发前请确认你的许可范围**；
- 组件缺失 ⇒ 发包脚本**直接失败**，不许悄悄少带。

### 2.1 已发生但**尚未反映到本文件**的变更（待补）

- （**Q1 = C**、**Q2 = A（Windows 优先）**、**3D 仿真 + 编辑器重定主体（R6/R7 新增、M1 重排、§1.10 资产现状）** 以及 **Q3 用户新做法与 Lead 评估**——**均已吸收进本文件 v5**。）
- 当前待决：
  1. **Q3 许可边界待用户明确一句**：公司内部包随包带 `ktrans.exe` 是否在用户/公司的 ROBOGUIDE 席位许可范围内（公网开源包明确不带任何 FANUC 二进制）；
  2. **Q4 待用户拍板**：Windows 主力版与本机 `roboguide-mcp` 的联动形态（软件内一键按钮 vs 文件接力）；
  3. **ADR-003 修订稿待用户签字**：审阅 [product-definition-2026-12-07.md](product-definition-2026-12-07.md) §七后，由 Lead 统一落入 [architecture-decisions.md](architecture-decisions.md)（并同步更新 [p2-workbench-charter.md](p2-workbench-charter.md) 为 C1 先行）。

---

## 三、怎么用这份文件（给未来的自己 / 下一棒）

1. **需求变了** → 改 §1 的对应条目 ＋ **在 §2 追加一行**（版本号 + 日期 + 改了什么 + 为什么）⇒ 同一次提交里做。
2. **不要另开新文档讲需求** ⇒ 需求只有一个真源，就是本文件；PRD 讲**怎么执行**，本文件讲**要什么**。
3. **README / PRD 每澄清一次都要能被追溯** ⇒ README 链到本文件；PRD 的变更要在本文件 §2 有对应行。
4. **本文件与 PRD 冲突时** ⇒ 以本文件为准（需求层高于执行层），并同步修 PRD。
