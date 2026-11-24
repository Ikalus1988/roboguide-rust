# rgx UI 调研：要不要 UI、对标谁、用什么方案（2026-11-24）

问题原文：rgx 是否应具备 UI，类似 RoboDK / ROBOGUIDE / ERBU 这种，调研最成熟方案。
调研渠道：Exa 搜索 + GitHub + 网页全文（agent-reach），证据 URL 附各节。

## 〇、结论（TL;DR）

1. **rgx 应具备的是「引擎级 3D 可视化/回放工作台」**（P2 已排期，rgx-viz/G2.3 判据），
   **不做 ERBU 型管理 GUI**——那是 checker 的应用层领地（边界协议「引擎 vs 整车」不变）。
2. **最成熟路线（推荐）**：轨迹回放先用 **Rerun SDK** 打通（G2.3 最低成本闭环）；
   3D 工作台基座选 **Bevy + egui**（Nominal Connect 2026-03 一周年生产实证，
   与 rgx 同为 Rust；egui 是 Rerun 验证过的最成熟 Rust 原生 UI）。
3. 管理型界面若要升级，走 checker 既有 **Tauri/Web** 栈（house stack），与 rgx 引擎解耦。

## 一、三类 UI 形态辨析（先把「像谁」拆开）

| 形态 | 代表 | 是什么 | rgx 该不该做 |
|---|---|---|---|
| 管理型桌面 GUI | **ERBU**（Eric's Robot Backer Upper, ericlabs.com） | FANUC 机器人备份管理：项目/机器人列表、网络 ping 状态灯、一键备份、悬停提示 | **不做**——checker 领地（checker 同域且已有 UI） |
| 3D OLP 工作台 | **RoboDK / ROBOGUIDE / RobotStudio** | 工位 3D、轨迹回放、程序编辑、碰撞/可达检查 | **做**——P2/P3 的 rgx-viz + geom + kin 就是这个，G2.3 已立判据 |
| 引擎可视化面板 | **Rerun / Foxglove** | 数据回放、时序对拍、面板化 | **借力**——先满足回放/对拍判据，不重造 |

ERBU 查明（https://ericlabs.com/summary.aspx + 用户手册）：商业备份工具，FANUC 网络自动发现、
项目化管理、备份/恢复进度窗——和 ai-robot-backup-checker 同域，是「产品层 UX」参考，不是引擎 UI。

## 二、成熟产品的 UI 技术栈（实证对照）

| 产品 | 技术栈 | 证据 |
|---|---|---|
| RoboDK | **C++/Qt + OpenGL**（插件必须 Qt Creator/Qt Plugin Framework，3D 视图 OpenGL 可定制） | github.com/RoboDK/Plug-In-Interface |
| ROBOGUIDE | Windows COM/ATL + DirectX，示教器是 IE 网页（本项目 G2 战役实测） | roboguide-g2-2026-11-16 记忆 / docs/handoff-2026-11-16.md |
| RobotStudio | **.NET/C#**（VS 模板、WPF/WinForms Add-In） | developercenter.robotstudio.com |
| Foxglove Studio | **TypeScript/React + WebGL**（monorepo，web 优先） | deepwiki.com/tier4/foxglove-studio |
| RosieOS OLP（开源） | **浏览器 UI + Linux/WSL2 服务端 + MCP**（Apache 2.0，AI agent 可编程） | advancedmetalresearch.com/offline-programming |
| **Nominal Connect**（2026-03 发布一周年复盘） | **Rust + Bevy（3D）+ egui（面板）**，桌面件，拒用 webview | nominal.io/blog/nominal-connect-... |

关键取舍原话（Nominal）：Electron/Tauri/Dioxus「不想付 Rust↔webview 通信开销与 DOM 更新成本」；
egui 是「当时最成熟、经 Rerun 战斗验证的 Rust 原生 UI」；Bevy 负责全部 3D + 资产管理 + 插件化；
实测 340 万数据点/秒，tracy 剖析可用。

## 三、Rust 配套 UI 方案对比（2026-11 生态快照）

生态活跃度（2026-11-24 实测）：bevy 49,968★（当日有推送）、egui 32,460★、rerun 11,859★。

| 方案 | 成熟度 | 优势 | 代价/风险 | 判定 |
|---|---|---|---|---|
| **A. Bevy + egui**（Nominal 同款） | ★★★★☆（生产实证 1 年+） | 单语言 Rust；3D 强（50 万三角形 30fps 无压力）；ECS 插件化贴合 rgx-crate 结构；性能有大量案例 | **版本 churn 是真实代价**：商业用户实测大升级 2–4 人周（滞后 1 版策略）；独立游戏有整项目迁离案例（API thrash）；编译时间长 | **P2 工作台基座（推荐）**，锁版本节奏 |
| **B. egui/eframe + wgpu 轻 3D**（rerun 本体路线） | ★★★★☆ | 比 Bevy 轻；面板生态熟 | 3D 场景/资产管线自己搭，工位级场景会越写越像 Bevy | 备选（面板为主时） |
| **C. Tauri + three.js**（house stack 延伸） | ★★★★★（团队熟） | checker 团队直接复用；WebGL/three.js 生态最大；UI 迭代快 | Nominal 明确否掉的桥接开销；Tauri WebView 有 WebGL context 丢失坑（tauri#6559）；双语言 | 仅管理型 UI（归 checker） |
| **D. Rerun 嵌入**（re_viewer + 自定义面板） | ★★★☆☆ | 轨迹/点云/时间轴回放一步到位；golden 数据直接 log；可嵌 egui 面板 | 官方警告扩展接口不稳定（每版可能破坏）；不是 OLP 编辑器 | **G2.3 回放判据的最快闭环（推荐先用）** |
| **E. WASM + 浏览器**（RosieOS 路线） | ★★☆☆☆（对我们） | 分发轻；MCP/agent 友好 | 本地大文件/备份数据出浏览器不合数据政策；性能与离线性弱 | 不选（保持 CLI/agent 面） |

## 四、建议（分阶段，与门禁对齐）

1. **现在**：CLI 双击扫描已覆盖免安装日常（11-24 已发）；不加管理 GUI。
2. **P2 前置 spike（1–2 天）**（已立项：[p2-workbench-charter.md](p2-workbench-charter.md) M0）：rgx-drive golden 轨迹 → Rerun log → 时间轴回放
   「幽灵线」，对 RG 截图抽样——直接服务 G2.3 判据，先验证回放口径再谈工作台。
3. **P2 工作台立项**：**Bevy + egui** 为基座（rgx-viz 单 crate 演进为应用壳），
   版本策略=滞后 Bevy 1 个小版本、升级单独排期（Reddit r/rust 商业实证）；
   场景资产走 glTF（工位/机器人模型），渲染判据 G2.3（50 万三角形 ≥30fps）进门禁。
4. **管理型界面**：不动——checker 继续 Tauri/Web；如需联动，checker 调 rgx CLI/ffi
   （边界协议「引用不合并」继续有效）。
5. **AI 面**：**agent 接入控制是 rgx 正面设计目标**（CLI 机器可读/门禁一键/未来 MCP，
   RosieOS 同向）；工作台 GUI 不承载 agent 交互，agent 与人共用同一引擎、双受众并重。

## 五、未决问题（立项时拍板）

- Bevy 编译时间在 CI 的预算（gate 全跑 <2min 是现在的体验优势，加 Bevy 后会涨）；
- 工位模型来源（.frw 校验和未破，3D 复建走 G2.4「自研复建 R558LAB 子工位」路线）；
- egui 中文输入/IME 在 Windows 的体验（工艺员用户）——spike 时顺手验。
