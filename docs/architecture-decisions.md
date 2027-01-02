# 架构决策记录（ADR）

> 每条决策 = 「为什么」+「边界」+「怎么判」。评审结论（2026-11-26）落成可执行条款，
> 避免下次对话又从零讨论。改这些条款要连同受影响的门禁一起改。

## ADR-001：roboguide-mcp 是**执行后端**，rgx 不重写控制器通信

**背景**：roboguide-mcp 已有 329 次提交、44 个 MCP 工具、四条控制器通道
（HTTP RPC / HTTP KCL / 控制台 KCL / FTP）全部跑通并踩平；在 rgx 里用 Rust 重写
这四条通道不增加任何新能力，只消耗核心内核的进度。

**决策**：
- rgx **只做离线、确定性、毫秒级**的部分：格式解析（.ls/.tp/.sv）、运动学（FK/IK）、
  碰撞（BVH/tri-tri）、轨迹/插补、差分对拍、节拍估算。
- 需要「让机器人/虚拟控制器真的动起来、编译 .tp、采 Profiler/L10 遥测」时，
  **通过协议调 roboguide-mcp**，不另起一套 COM/KCL 客户端。
- `rgx-drive` **冻结**在「`golden` schema + 差分」这一块（那是判据工具，不是通信层）。
  新增 `Protocol`/`Endpoint` 之外的传输实现需要在 issue 里给出「mcp 做不到」的理由。

**怎么判**：`rgx-drive` 的 LOC 不再增长；任何 PR 若新增控制器通信代码，先问
「roboguide-mcp 是否已有等价工具」。

## ADR-002：桌面窗口是**人类主实体**，CLI / MCP 是 **Agent 侧门**（2026-12-07 修订）

**背景**：原 ADR-002（核心痛点是「老软件不适配 Agent 接入」）把 `rgx mcp` 抬成
「一等公民入口」，措辞上容易让团队把**接口**当成**产品**。2026-12-07 用户逐条拍板
**Q1 = C（纯 Rust 原生窗口）**、**Q2 = A（Windows 优先）**，并明确指出
「不能只有 MCP 这种没实体的形态，至少要有个软件」⇒ 产品形态修正为**三条腿同源**：
人类主实体（原生桌面窗口）/ Agent 侧门（CLI 与 `rgx mcp`）/ 离线内核（Rust 纯函数）。

**决策**：
- `rgx mcp`：stdio JSON-RPC 2.0（MCP 工具协议），单文件分发、零额外依赖。
- 工具表（按需扩）：`list_models` / `fk` / `ik` / `parse_ls` / `sample_program` /
  `check_collision` / `diff_golden` / `check_program` / `emit_ls` / `validate_chunk`。
- **三端同源铁律**：任何离线能力**先在 Rust 内核写成可单测的纯函数**，再分别被
  原生窗口与 CLI/MCP 调用；**禁止任何一端另写一套解析或计算逻辑**。
- **实现纪律**：一个新能力先在 CLI 里写成纯函数（可单测），再在 `mcp.rs` 里
  包一层工具壳；**禁止两套实现**（CLI 与 MCP 必须走同一个函数）。
- 工具输出必须是**结构化 JSON**，且把「未校准/未建模」这类限定一并返回
  （如 `calibrated: false`、`blend_ignored`），不许让调用方靠猜。
  ⚠ **JSON 键序不保证稳定**（`serde_json` 的 `preserve_order` feature 被 workspace
  某条链打开）⇒ 跨实现比对必须**解析后按字段比**，不得比原始字节。

**怎么判**：`crates/rgx-cli/src/mcp.rs` 的每个工具函数都只调 `crate::` 里已有的
函数；新增工具的 PR 必须同时给一条「从 CLI 复跑」的等价命令；
且**原生窗口与 CLI/MCP 对同一输入产出逐字段一致的结论**（复用既有 JSON 对拍机制）。

## ADR-003：原生桌面窗口作为**人类主实体**（2026-12-07 修订）

> 取代原 2026-11-26 版「`rgx-viz` 范围收敛为极简 3D 预览」。

**背景**：原 ADR-003（2026-11-26）冻结 `rgx-viz` 范围时，**产品主体形态尚未定论**，
「不再新增表单/编辑器」顺手把**人类操作实体**一并封死 ⇒ 仓库长期只剩命令行与 MCP，
与用户真正要的「一个用 Rust 写的、能双击打开、代替 ROBOGUIDE 离线能力的软件」直接冲突。
2026-12-07 用户逐条拍板 **Q1 = C（纯 Rust 原生窗口）**、**Q2 = A（Windows 优先）**。
同期依赖实查证实：先前 WSL 编 `rgx-gui` 卡在 `alsa-sys` 源于 `bevy 0.20.1` 默认开启
`"audio"` feature（可选，可关），而 `eframe 0.37.0` / `egui 0.36.2` / `wgpu 30.0.2`
已在本机依赖树中且零 `alsa` 依赖 ⇒ **纯 Rust 原生窗口不存在音频库硬障碍**。

**决策（修订后）**：
1. **允许建立纯 Rust 原生桌面窗口作为人类主实体**：采用 `egui/eframe + wgpu`
   （Lead 裁定先走 **C1**；若后续 3D 场景管线代价过高再评估 **C2 = Bevy 关 `audio`**），
   承载工程/备份浏览、`.LS` 查看与编辑、体检/碰撞报告展示与 3D 仿真预览。
   ⚠ **3D 仿真是主体功能，不是加分项**：用户明确要求「能运行一个机器人模型、
   **看得到机器人所在的位置**、像 RoboDK」⇒ 窗口必须能**载入连杆网格 + 由 FK 驱动 +
   真实 TCP 轨迹**（FK 已过门：330L 独立点 1226/1226，G3.1①）。
   ⇒ **「只生成 `.ls`/`.pc`」是输出功能之一，不是产品主体**（用户原话：那类工具其已有了）。
2. **继续禁止在纯 Rust 里手搓 IME / 输入法**，但**不得**据此宣称「中文输入做不了」：
   `docs/p2-workbench-charter.md` 附录 C（2026-11-24 M1 迭代二）实测记录
   **「微软拼音真机组合全链通」**——预编辑下划线渲染 + 候选窗正确定位 + 「zhongwen」→空格提交
   「中文」全部正确（驱动 `scripts/win_input_probe.py` 走 VK 键 + `TranslateMessage` 配对；
   `KEYEVENTF_UNICODE` 与裸 `WM_CHAR` **不达** winit ⇒ **程序化文本注入要走 VK 键**，不是窗口的缺陷）。
   ⇒ 结论：**用系统 IME 即可**；不自研输入法组件；程序化注入按上述实测路径。
3. **继续禁止再开一个报表工作站**：面向多备份管理与审计的报表工作站归
   `ai-robot-backup-checker` 的管理型 UI 领地（见 `docs/repo-boundaries.md`）。
4. **继续允许并保留 `rgx-viz` 只读 3D 预览与既有回放**（G2.3 判据仍在用），
   并允许它作为窗口的 3D 渲染层被复用（`rerun 0.43.2` 带 `native_viewer` feature，
   可嵌原生 3D viewer）。
5. **三端同源约束（落实 ADR-002 修订）**：人类主实体（原生窗口）、Agent 侧门
   （CLI / `rgx mcp`）、离线内核（Rust 纯函数）**必须三端同源**——任何离线能力先在
   Rust 内核写成可单测纯函数，再分别被原生窗口与 CLI/MCP 调用；严禁在 UI 层另写一套逻辑。
6. **平台节奏约束（落实 Q2=A）**：原生窗口的交付与交互只保证 **Windows**
   （Win32 / `egui-winit`）；**Mac 侧只保证「能编译不坏」**（暂不做 Mac UI 适配与独立发版），
   但「Mac 能编译不坏」是硬要求——**严禁将 Windows-only API 引入 Rust 离线内核**。
7. **资产边界**：厂商连杆网格属 FANUC 版权数据（`Robot Library\*.csb` 为私有格式，
   本仓读不了）⇒ **不入仓**；开源仓只放引擎与合成夹具，真实机型由用户从自己合法安装的
   ROBOGUIDE 目录导入 ⇒ **引擎开源、资产用户自带**。
8. **编译组件（`ktrans`）双轨与适配层边界（落实 Q3 双轨决议）**：
   - **公网开源包零 FANUC 专有二进制**（不打包、不随包分发 `ktrans.exe`）；
   - **内部/公司包**是否随包带 `ktrans.exe` **取决于许可**（须在 ROBOGUIDE 席位许可范围内确认），
     组件仍不入本仓、不入 git；
   - 本仓只做「**发现并调用本机已有 ktrans**」适配层（`crates/rgx-cli/src/ktrans.rs`：
     `RGX_KTRANS_BIN` → 同目录随包组件 → 常见 WinOLPC 路径；直接 `Command::new` argv 传参、
     禁 shell）；**无 ktrans 时优雅降级，明确返回「未发现 ktrans，离线只能交付 .ls」**，
     不 panic、不依赖专有二进制。

**怎么判（可机器判）**：
- **内核零 Win-only 污染**：离线内核 crate 不得出现 Windows-only API（Win32/COM/注册表/盘符路径）；
  跨平台编译检查（本地 `cargo check` / workspace 编译检查与 PR 审查清单）必须保持通过。
  **GitHub Actions CI 已按主人决定移除（#95 / `d5a14c2`），不再以 `ci.yml` / `macos-portability` 当机器判据**；
  Mac 线仍只保留「代码可跨平台编译不坏」要求，以本地检查与 PR 审查为准。
- **三端结果逐字段一致**：原生窗口与 CLI / `rgx mcp` 对同一输入产出逐字段一致的结论
  （复用既有 JSON 对拍机制；⚠ **JSON 键序不保证稳定** ⇒ 必须**解析后按字段比**，不得比原始字节）。
- **IME 不自研**：窗口 crate 内不得引入自研输入法/候选窗/预编辑组件（PR 人工审查把关）。
- **ktrans 边界**：公网开源包不含任何 FANUC 专有二进制；适配层只直接 argv 调用本机已有 ktrans，
  缺 ktrans 时返回明确降级态「未发现 ktrans，离线只能交付 .ls」（回归见
  `crates/rgx-cli/tests/ktrans_adapter.rs`）。
- **可双击实体门槛**：Windows 产物可**双击打开、3 秒内出主界面**，无需敲命令行或安装
  Rust/Python（对应 `M1-Software` 判据 1）。
- 新增 viz/窗口代码仍需说明「为什么不能由 `traj.jsonl` + 一个现成查看器承担」（旧判据保留），
  但**不再**要求「禁止新增任何窗口功能」。

**回滚方式**：
- 若原生窗口路线（C1 `egui/eframe`）研发成本超预期（超过 **2 人周**仍无法产出可用主窗口），
  回退到「原生窗口只做只读预览 + CLI/MCP 为主」并重新评估实现方案；
  但**不得回退到「完全没有人类界面」**（用户已明确否决纯 CLI/MCP 的无实体交付）。

## ADR-004：外部开源轮子**只借能力、不借运动学真源**（2026-11-30 评审落卷）

**背景**：外部评审建议三条——① 用 `rs-opw-kinematics` 做多机型泛化 + 碰撞 + 奇异平滑；
② 对照 `RUKUS-Robotic-Extensions` 补 `.ls` 边缘语法；③ 对照
`fanuc_motion_program_exec` 验证 J/L/CNT 插补边界。三条都实测核对过，结论分三类。

**决策**：

### ① `parry3d`（碰撞几何）：**可以借，但要先过三道门**

- 现状：`rgx-geom` 是自研的（BVH median-split + Möller tri-tri + 最近元距离，2785 行），
  G2.1 的 20 表面用例 20/20（另第21组整体包含用例已补，见 acceptance-gates）。**自研的理由是「判据要可解释」**（1mm 间隙边界三连钉死在三态：
  0.999 撞 / 1.000 不撞 / 1.001 不撞，全靠我们自己控制浮点口径），这条不能丢。
- 缺口：**没有穿透深度**（EPA/GJK）、没有 `min_distance` 的连续场、没有凸体快路径。
  `parry3d 0.31`（Apache-2.0，2026-11 仍活跃）三样都有。
- ⇒ **借法**：`parry3d` 作为 `rgx-geom` 的**可选特性**（`--features parry-backend`），
  用它出「最小距离/穿透深度/连续净空」，**G2.1 的 20 表面用例 20/20 + 第21组整体包含判据仍跑自研路径**。
  两条路径在同批夹具上对拍（自研 = ground truth），差异必须归档不许静默。
- ⇒ **不许**用 parry 替换自研窄相：判据口径会被第三方版本的浮点行为绑架（见「怎么判」）。

**落地时的实测结论（2026-12-01，比原评估更具体）**：

1. **`parry 0.31` 用的是 glam 不是 nalgebra**（`Pose3 { rotation: Rot3(=Quat), translation: Vec3 }`）。
   网上很多示例还是 0.27 的 `Isometry/Point` 写法，照抄会编译不过。
2. **`TriMesh × TriMesh` 拿不到穿透深度**：`contact()` 恒返回 `dist = 0`
   （它只做三角对相交测试、不做 EPA）。同样位姿换成 `Cuboid × Cuboid`（凸体）
   就给 `-0.5 / -2.0` ⇒ 是**网格形态的限制**。
   ⇒ 实现里单列 `Separation::OverlappingNoDepth`，**不给 0.0**
   ——`0.0` 会被读成「刚好相触」（可以走），而真相是「撞了」（不能走），
   两者对规划的含义完全相反。
3. **`closest_points` 的第 4 个参数是 `max_dist` 不是 margin**：给 `0.0` 时连重叠的网格
   都返回 `None`，`Intersecting` 出不来。而且它的 `WithinMargin` 点距**不是表面距离**
   （实测真实间距 3.0 时它给 2.0）⇒ **只用它的枚举分支，不用它的数值**。
4. **`distance()` 只在分离时有效**（重叠时返回 0）；穿透深度只能从 `contact().dist`
   的负值取反，而那条路受第 2 点限制。
5. **精度**：parry 默认 `f32`，与自研的 `f64` 全程不同口径 ⇒ 这**正是**它不能当判据的原因。

**因此这个后端的实际可用面比原评估窄**：它能给「分离时的连续最小距离」（这是自研确实没有的），
但**给不了网格对网格的穿透深度**。要深度就得把连杆网格当凸包近似（`ConvexPolyhedron`），
那是另一件事（会引入「凸包包住了凹面」的误差），本轮不做、已记账。

### ② `rs-opw-kinematics`（运动学）：**只借「奇异点族」的清单，不借它的耦合模型**

- **不能直接用**（实测，本机 330L）：它的平行连杆（`parallelogram.rs`）是**线性缩放**
  `joints[coupled] -= scaling * joints[driven]`，而 FANUC M-900iB 的 J2 四杆是**曲柄圆弧**
  ⇒ 位移 `|Δ| = 2R·sin(θ/2)`。按 J2=66° 标定后：

  | J2 | 真值（圆弧，R=1050mm） | 线性模型 | 误差 |
  |---|---|---|---|
  | 30° | 543.520 mm | 519.883 mm | **23.637 mm** |
  | 66° | 1143.742 mm | 1143.742 mm | 0（标定点） |

  ⇒ G3.1① 的门是 **0.05mm**，线性模型在 J2=30° 就超门 **473 倍**。
  我们已过门的 def 链（1226/1226 零拟合参数）**比它准**，换过去是纯倒退。
- **能借的**：它的**奇异点分类**（`singularity/` 下 6 个模块：`j1free` / `j2free` /
  `j1j2free` / `wrist_pole` / `continuum`）是**几何分类**、不是数值解法，可以直接
  译成我们的 `IkError` 分诊（当前只有 `Unreachable` / `NotConverged` 两桶，贵在不可归因）。
  许可证 BSD-3-Clause，**译概念不抄码**，注释里标出处即可。
- ⇒ 多机型泛化**不靠它**：我们的 def 链（机器人库自带 `*-3d.def`，逐位对拍过）
  已经是**机型无关**的加载路径，`Robot Library` 里有 244 行机型总表。

### ③ `RUKUS-Robotic-Extensions`（`.ls` 语法）：**借它的「已验证清单」当覆盖度尺子**

- 它的 `data/tp-syntax-verified.json`（MIT，V9.40 R-30iB Plus 实测）有 **532 条**
  已验证条目（459 confirmed / 31 option / 28 respelled / 14 setup），其中
  **motion-option 45 条**。
- 交叉结果：我们的 `rgx-fmt` 源码里出现其中 **8/41 个关键词**（按词根去重后）⇒
  **33 个运动选项我们连名字都没写进代码**（`COORD` / `SKIP` / `SEARCH[DIR]` /
  `CTV N` / `RTCP` / `WJNT` / `WV[N]` / `SPOT` / `DB` / `EV` / `INC` / `PSPDXXX` …）。
- **但这不构成缺陷**：未识别语句我们**不丢**——`StatementKind::Other` 连原文带过，
  G1.1 往返零丢失已 1162 对 mismatch=0。⇒ 覆盖度**不是正确性问题，是结构化深度问题**。
- ⇒ **借法**：把它的 45 条运动选项当成 **G1.1 的「结构化覆盖度尺子」**（新增一条
  非门禁的进度指标：`rgx fmt syntax-coverage`）。**优先级最低**，
  因为判据已过门、补它不改变任何门禁结论。
- **裁定（2026-12-02，主人电话裁定）**：
  1. **`CTVI` 永不注册** —— 它与 `CTV` 共用存储拼写 `CTV<n>`（`Ctv(i16)` 已覆盖），
     注册独立词根只会得到一个解析器永远见不到的名字（幻影命中）。
  2. **T-04 就地收在 34/39**（`syntax-coverage` 报 34/39 = 87.2%）：**这是终值，不是进度**；
     「RUKUS 45 条全覆盖」不是目标。剩 5 根逐根归档原因（幻影 1 / 另一套契约 1 /
     要扩对拍面 1 / 缺证据 2）见 [`t04-remaining-five.md`](t04-remaining-five.md) ——
     **缺 example 就是不补的正当理由，不许现编例子凑覆盖**。
- 它的 `.ls` **解析器本身**（TypeScript）**不借**：我们是 Rust 重写、且已对拍过 tpLs oracle。

### ④ `fanuc_motion_program_exec`（J/L/CNT 边界）：**借不到我们要的东西**

- 它是**执行器**（生成 `.ls` 文本 → 下载到控制器 → 等寄存器），不是**插补模型**。
  `CNT<n>` 在它那里只是 `mo += 'CNT'+str(zone)` 一个字符串拼接（3 处，`zone ∈ [0,100]`，
  负值→`FINE`），**没有任何混合几何**。
- ⇒ 我们的 `rgx-kin::traj` 的 `CntPolicy::Reject`（默认报错、不猜混合）**它证不了也证不伪**。
  真正需要的「CNT 转角混合几何」仍得自己采（`error-bands.md` D4 解锁项）。
- **唯一可用**：它的 `.ls` 生成口径与我们一致（`J P[1] 100% CNT100`），可作为
  **格式互证**的第二来源（不是 oracle）。

**怎么判**：

| 条 | 判据 |
|---|---|
| ① parry 后端 | 只在 `--features parry-backend` 下编；G2.1 的 20 表面用例 20/20 + 第21组整体包含**必须走自研路径**且照旧全绿；两条路径同夹具对拍差异归档 |
| ② 奇异分诊 | 新增分诊桶必须带「哪根轴到了哪个奇异面」的证据，不许只换个错误名 |
| ③ 语法覆盖度 | 只作进度指标、**不进门禁**；补一个关键词必须同时补一条往返测试（G1.1 零丢失不许退） |
| ④ CNT | `CntPolicy::Reject` 保持不变，直到有实测混合几何数据（D4） |
| 通用 | 任何新增三方依赖：许可证必须 MIT/Apache-2.0/BSD 系（公网仓口径）、`cargo deny` 可过、**不许出现在运动学真源链路上** |

---

### 附：ADR-004 的**落地进度**（2026-12-01 复核，含一次自曝）

ADR-004 写的是「该借什么 / 不该借什么」。**写完之后有一条都没落地长达若干会话** ——
用户追问「有没有真的借鉴」时才核对出来。如实记账：

| 条款 | 2026-12-01 前 | 现在 |
|---|---|---|
| ② 借 `singularity/` 的几何分类当 `IkError` 分诊 | **没做**（0 处） | ✅ **已落地**：`ik::SingularFace` + `classify_singular_faces`（腕部 J5≈0/±180 按 `cos` 符号分开、肘部用模型的 `elbow_angle_deg` 而非 `J3≈0` 代理）；`NotConverged`/`Unreachable` 都带 `faces`；CLI 输出具体处方（commit `23d1781`） |
| ① `parry3d` 可选后端 | **没做** | ✅ **已落地**（`2026-12-01`）：`rgx-geom/parry_backend.rs` + `--features parry-backend`。**G2.1 的 20 表面用例 20/20 + 第21组整体包含在两种配置下都仍走自研**（默认 45 测试 / 开 parry 49 测试，判据不变）。**实测发现一条真限制**：`TriMesh × TriMesh` 上 parry 恒报 `dist = 0`（只做三角对相交、不做 EPA）⇒ 单列 `OverlappingNoDepth` 态，不给 0.0 |
| ③ RUKUS 语法清单当尺子（`rgx fmt syntax-coverage`） | **没做** | ✅ **已落地（2026-12-02，上半段）**：尺子=RUKUS `tp-syntax-verified.json` 派生最小件（45 条 motion-option → 39 词根，MIT，`@8ecc0bb`）；`rgx fmt syntax-coverage` 报 **2/39**（CNT、FINE），**非门禁**（0% 也 exit 0）。⚠ 两个数字都对但量的是不同东西：ADR 原「8/41」=源码里**提到**的词；「2/39」=解析器**结构化**进 typed 字段的词。RUKUS 的 `id` 有误导（`motion-option:J` 实为 MROT、`motion-option:SPOT` 实为 ANTIC）⇒ 词根取 catalog `keyword` 而非 id。**「逐条补 33 项」未做**（另计）。**裁定（2026-12-02，主人电话）**：**收在 34/39（87.2%），终值**；`CTVI` **永不注册**（幻影）；剩 5 根逐根归档原因、最小改法与风险见 `t04-remaining-five.md` |
| ④ `fanuc_motion_program_exec` 验 CNT | 结论（借不到）仍成立 | ✅ 不变（它是执行器不是插补模型） |

**流程缺口（已改进）**：ADR 里写了「该借什么」不等于借了。以后 ADR 里的可执行条款
必须挂一个**可核对的落地标记**（`✅ 已落地：<commit/符号>` / `⏳ 未做` / `❌ 判定不采纳`），
否则一份 ADR 会静默地变成「写过的愿望清单」。

**回滚方式**：`parry-backend` 是可选特性 ⇒ 去掉 feature 即回到纯自研；其余三条是「不采纳」
条款，若后续实测证据推翻（例如拿到 M-900iB 真机的 CNT 混合数据），按 SOP §6 提 PR 改本节
并在 issue #2 写清「哪条判据因此变化」。

## ADR-005：Python 占比的**硬规则**（在线 vs 离线）+ 已知违例清单

**背景**：`scripts/*.py` 曾长到 **9347 行** vs `crates/*.rs` **22531 行**（**29.3%**）。
**2026-12-01 三轮减债后**：**7709 行 vs 27209 行（22.1%）**——`config_fit.py`（682）
下沉为 `rgx-kin::config_fit` + `rgx kin cfit`，`gen_bulk_poses.py`（786）下沉为
`rgx-kin::posegen` + `rgx gen poses`；仓内 COM 调用点 **59 → 1**（唯一入口
`scripts/rgx_com.py`）。**三轮之后**（含 `fit_equiv_model.py` 325 → `rgx-kin::equiv_fit`
+ `rgx kin efit`）：**见下方指标表**；剩余大头只有 `kin_calib_sample.py`（待 mcp）。
外部评审提醒：`config_fit.py` / `selection_report.py` 这类拟合/分析脚本再长下去，
双仓边界会重新模糊。

**规则（按「能不能在离线机上重跑」分，不按语言分）**：

| 类别 | 定义 | 归哪里 | 允许增长？ |
|---|---|---|---|
| **在线采集** | 必须连控制器（COM / KCL / 端口）才能出数据的。**例：`kin_calib_sample.py`（1753 行，22 处 `Dispatch("FRRobot.FRCRobot")`）** | `roboguide-mcp`（ADR-001） | ❌ rgx 侧**不许再新建** |
| **离线拟合/分析** | 输入是已落盘 jsonl/json，不需要控制器（`kin_calib_sample.py` / `selection_report.py`（其余已下沉）） | `rgx/scripts/` | ✅ 但**只降不升** |
| **离线判据** | 一命令一结论、要进 CI/门禁的 | **`rgx` CLI（Rust）** | ✅ 唯一的正确方向 |

**下沉路线（「只降不升」的具象化）**：任何 `scripts/*.py` 一旦满足下面两条，就必须搬进 Rust：

1. 输入输出是**稳定 schema**（jsonl/json），不依赖 numpy 的模糊数值优化；
2. 被**不止一个** session 或门禁脚本用到。

已满足但待搬（按价值排）：

| ~~`config_fit.py`（682）~~ | — | ✅ **2026-12-01 已完成**：下沉为 `rgx-kin::config_fit` + `rgx kin cfit`；`selection_report.py` 改调 CLI；Python 版已删除 |
| ~~`gen_bulk_poses.py`（786）~~ | — | ✅ **2026-12-01 已完成**：下沉为 `rgx-kin::posegen` + `rgx gen poses`；顺带把它的 `Equiv` 几何复刻（`tool_axes`/`tcp_pos`/`reach_ok`/`elbow_angle_deg`）**合并**到 `equiv::sampleable`（此前同一套几何写了两份）；69 个确定性点与 Python 版**逐点对拍 0 差异**，`sampleable` 与 `reach_ok` 在 418 个点上 **0 分歧** |

| ~~`fit_equiv_model.py`（325）~~ | — | ✅ **2026-12-01 已完成**：下沉为 `rgx-kin::equiv_fit` + `rgx kin efit`；**复用 `equiv::forward` 算残差**（此前 Python 版自己实现前向链 ⇒ 「拟合说 0.001mm」与「门禁说 1mm」可同时成立）；与 Python 版逐位对拍（0.001396mm / 0.000031°，46 字段中 44 个全同、2 个是万向锁等价位姿） |
| `selection_report.py` | ~200 | 只是把 `rgx kin selrate --json` 渲染成人读 ⇒ 纯展示层 |

**已知违例（不假称已还，但已把入口收拢）**：`kin_calib_sample.py`（1743 行）仍是采集链的
唯一真源（G3.1①② 的数据都从它出），它需要的 COM 能力还没有等价的 mcp 工具
（`roboguide-mcp` 现有 `get_position` / `run_program` / `read_var` / `read_cf` 但**没有**
「批量摆姿 + 到位回读 + 续跑」这套编排），且它内含 G13X 实测出来的六个坑
（静止后取值 / 回零位容差 / 限位跳过 / 续跑 / 机型身份读 `$FEATURE` / cfg 带三段 turn），
每条都对应一个真 bug 的修复 ⇒ 整文件迁移会把六个坑重踩一遍。

⇒ **2026-12-01 做的是「收口」而不是「假称已迁」**：全仓 **6 个脚本的 59 处 COM 调用点**
收敛到唯一入口 **`scripts/rgx_com.py`（1 处 `Dispatch`）**，其余脚本一律
`rgx_com.connect()`。这样三件事成立：
① COM 入口数**可数、可减**（现在就是 1）；② 连接口径（`ConnectEx` 参数 / CoInitialize
配对 / 连不上的排障文案）只有一份；③ 将来 mcp 长出等价能力时，
**只改 `rgx_com.connect()` 一个函数**，六个脚本一行都不用动。
`rgx_com.py` 里显式写着 `COM_OWNER = "rgx/scripts（临时，待迁 roboguide-mcp）"`
⇒ 迁移债务在代码里可见，不只在文档里。
期间**禁止**在任何脚本里新增 `Dispatch(`（只能走 `rgx_com`）。

**怎么判**：

- CI **不卡 LOC**（会诱发拆文件凑数），改为卡**位置与方向**：新增 `scripts/*.py`
  必须在提交说明里写清属于上表哪一类；在线采集类一律在 review 里退回。
- 每次落卷报一次比值（`scripts/*.py` 行数 / `crates/*.rs` 行数）；**连续两次上升**要解释。
- **全仓 COM 入口数作为减债指标**（当前 **1**，全部在 `scripts/rgx_com.py`），只能降；
  `grep -c 'Dispatch("FRRobot' scripts/*.py` 就是这个数。

> **旁注（2026-12-01，非本条正文，不构成例外）**：有些改动会**增加**代码行数而
> **不减少任何能力重复** —— 典型是把混合职责的大文件切成两层结构（为将来的跨仓
> 搬迁铺路）。它和本条针对的「Python 重复实现 Rust 能力」**不同类**，却会拨动同一个指标。
> ⇒ 这类改动单列在 [`structural-investment-ledger.md`](structural-investment-ledger.md) 里
> 逐次记账（含数字与强制判据）。**本条基线（22.1%）、判定口径、白名单规则均未改动**；
> 是否给「结构性前置投资」开豁免口径，**待裁**。

## ADR-005 裁定（2026-12-01，主人授权按实现方口径定）：**不开豁免，改成「预算 + 归类」**

> 这一节**取代**上面那条「是否开豁免口径，待裁」的旁注结论；上面的历史数字与规则原文
> 不改，作为演进记录保留。
>
> **主人 2026-12-02 确认成立**（本会话用户直接确认，非转述）——此项即日从「待主人裁定」
> 摘牌。执行要点不变：净增必须同一提交改预算并写 `reason` + `repaid_by`；product `.py`
> 全登记；`duplicate` 必写 `repaid_by` 且文件存在。

### 决定

**不开「结构性前置投资」豁免**（豁免没有到期日，等于把「只降不升」改成「想涨就涨」；
本仓吃过一次这个亏 —— ADR-004 写过「该借什么」之后一条没落地，变成愿望清单）。
**改成两条硬机制**：

1. **绝对行数预算**：主判据从「比例」换成 `py_prod`（`scripts/*.py` 去掉 `test_*.py`）
   的**行数** ≤ `docs/python-debt-budget.json` 的 `budget.lines`。
   预算不是常量，是**每次净增必须同一提交编辑**的文件（改动本身要写 `reason` + `repaid_by`）。
2. **归类登记**：`scripts/` 下每个 product `.py` 必须在预算表里登记（新文件不登记 ⇒ 红）；
   登记为 `duplicate`（重复实现 Rust 已有能力）的必须写 `repaid_by`，且文件必须存在（不许悬空）。

> **2027-01-02 预算口径补充（issue #265）**：预算登记由 2026-12-24 的「零余量（budget=实测）」改为
> **固定余量 `budget.lines = ceil(实测 py_prod × 1.03)`**（+3% 向上取整）。判据不变：
> `py_prod > budget.lines ⇒ FAIL`；`py_prod ≤ budget.lines` 通过。每次增删 product `.py` 行数须按
> 同公式重算并在 `docs/python-debt-budget.json` 的 `note` 写明实测值与公式，不得“同步至实测”吃掉余量。
> 详见 `docs/acceptance-gates.md`「Python 债务预算门的固定余量口径」。

**为什么不是「继续让 22.1% 报红」**：那个比例同时被三件**不同类**的事拨动 ——
① 迁移前置的结构投资（`calib_channel` 分层）；② 另一条线的战役型运维工具；③ **测试**。
ADR-005 真正针对的是「Python 里重复实现 Rust 能力」，①②③ 都不属于它。
继续用这个代理指标卡的代价是：**逼人少写测试**，且长期报红会训练人忽略真信号
（本仓 §二十/§二十一 用两轮横扫专门修过这个毛病）。

### 现在的数字（2026-12-01，`wc -l` 口径）

| 口径 | 值 | 说明 |
|---|---|---|
| `py_all`（`scripts/**/*.py`） | 9843 | 历史口径，继续打印 |
| **`py_prod`（去掉 `test_*.py`）** | **8513** | **主判据**（≤ 预算） |
| 其中测试 | 1330 | **单列、不算债**（把测试算进债会逼人少写测试） |
| `rs`（`crates/**/*.rs`） | 29598 | — |
| 比例（仅记录） | py_all/rs **25.0%**、py_prod/rs **22.3%** | 不再是判据 |

**+674 行的逐条归因**（相对 `1c163ff`，全部写进预算表的 `items`）：

| 来源 | 行数 | 性质 | 偿还条件 |
|---|---|---|---|
| `calib_channel.py`（通道层 + McpChannel） | +353 | channel-adapter | 搬迁完成后删掉 `ComChannel` 与 `rgx_com.py` |
| hp 线战役工具（`fix_frvirt_paths`/`g13x_startcold`/`g13x_storm_guard`） | +257 | one-off | 战役收口后归档（或并入 mcp 工位工具） |
| `kin_calib_sample.py` 等修复 | +64 | orchestration | 迁移到 mcp 通道（读半边已验证） |

⇒ **`duplicate` 类当前 0 条**：三轮减债之后，"重复实现 Rust 能力"这条债已经还完了；
剩下的大头是 ADR-001 的**在线采集违例**（`kin_calib_sample.py`），它由搬迁偿还，不属本条。

### 怎么判（全部可机器检查）

| 判据 | 位置 | 失效时说什么 |
|---|---|---|
| `py_prod` > 预算 | `preflight.sh` ⑦ | **✗**（超 N 行；净增必须同提交改预算并写理由+偿还条件） |
| product `.py` 未登记 | `preflight.sh` ⑦ | **✗**（点名文件） |
| `duplicate` 缺 `repaid_by` / 文件不存在 | `preflight.sh` ⑦ | **✗**（不许只写"以后再说"，不许悬空） |
| `py_prod` < 预算 | `preflight.sh` ⑦ | 提醒「预算偏松」（防预算只涨不落） |
| 预算表缺失/写坏、`crates/` 为空 | `preflight.sh` ⑦ | **无法判定**（绝不当作"0 行通过"） |

退化分支由 `scripts/test_preflight_degradation.py`（16 条，建迷你仓逐类造退化）钉住，
并进 CI。**反向验证**：换回裁定前的 `preflight`，同一脚本红 **9/16**。

### 改判道（防止这条被当成免罪符）

若出现「`duplicate` 类长期为 0，而 `py_prod` 仍靠"结构投资"持续上涨」——
说明预算被当成了"想涨就涨"的许可证 ⇒ 那时把预算改成**只降不升**（每次提交只许下调），
并按每条 `repaid_by` 逐条结清后再谈增长。

## 受影响的判据（不放松）

| 门 | 影响 |
|---|---|
| G0.1 骨架/CI | `rgx mcp` 加进 CI 快层（`initialize`+`tools/list` 冒烟） |
| G1.4 B1 全链 | 执行腿明确走 roboguide-mcp（ADR-001），rgx 只负责离线侧 |
| G2.3 可视化 | 能力保留（回放/截图），范围收敛（ADR-003） |
| G2.1 碰撞判对 | **不受影响**：20 表面用例 20/20 + 第21组整体包含必须走自研窄相；`parry-backend` 只在可选特性下出最小距离/穿透深度（ADR-004 ①） |
| G3.x 运动学 | 不受影响：仍是 P3 主线，判据不变；**外部运动学库一律不当真源**（ADR-004 ②） |
| G1.1 .ls 往返 | 不受影响：零丢失是硬门；外部语法清单只当**进度指标**（ADR-004 ③） |

## 回滚方式

每条 ADR 是独立条款：若后续证明某条错了，提 PR 只改对应小节并在 issue 里
写清「哪条判据因此变化」，不要悄悄改口径。
