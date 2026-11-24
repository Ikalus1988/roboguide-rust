# P2 工作台立项书：rgx Workbench（Bevy + egui）

日期 2026-11-24。上游：[plan.md](plan.md) P2 节、[ui-landscape.md](ui-landscape.md)
（选型调研真源）、[acceptance-gates.md](acceptance-gates.md) 门 2 判据、
[repo-boundaries.md](repo-boundaries.md) 边界协议。

## 一、立项一句话

给 rgx 引擎配一个 **3D OLP 工作台**（RoboDK/ROBOGUIDE 形态的引擎级可视化与编辑壳），
技术基座 **Bevy + egui**；管理型 GUI 不做（checker 领地）。**双受众设计目标（贯穿 rgx
全局，非本立项独有）：适配 agent 接入控制 + 人类方便使用**——agent 走 CLI 机器可读
接口/未来 MCP，人走免安装双击与工作台，两端共用同一引擎。

## 二、目标 / 非目标

**目标**（对应门 2）：

1. 金标准轨迹**回放**：动画 + 幽灵线，与 RG 截图抽样 10 条对拍（G2.3 前半）
2. 渲染达标：50 万三角形 ≥30fps，门禁一键复跑（G2.3 后半）
3. 工位三维：自研复建 R558LAB 子工位的 3D 面，位姿互导误差 ≤0.5mm/0.1°（G2.4）
4. 碰撞/可达可视化呈现面：碰撞高亮、可达性云图（判定逻辑在 rgx-geom，G2.1/G2.2）
5. 工具链壳：TP 编辑器（.ls 读写已由 rgx-fmt 保真）+ 批量检查入口对接 checker 口径（G2.5）
6. **双受众不变量**：每个新能力同时验收两条腿——agent 腿=机器可读输出/可脚本化/门禁可复跑
   （CLI JSONL、exit code、未来 MCP 同源），人腿=免安装直接可用（双击/工作台/中文提示）

**非目标**（写死，防范围蔓延）：

- 机器人/工位备份管理 GUI（ERBU 型）——checker 的产品面
- 示教器仿真、真机下载 UI——B3 路线之外（G1.4 是 CLI 全链）
- Web/浏览器版、云端协作——数据政策（产线数据不出本机）
- 碰撞/运动学算法本身——属 rgx-geom / rgx-kin（P2/P3 引擎件），本立项只做呈现与交互
- agent 的**交互面**不是 GUI——agent 接入控制是正面目标（见目标 6），但走 CLI/MCP
  结构化通道（RosieOS 同向：agent 经 MCP 用同一引擎编程）；工作台 GUI 服务人

## 三、技术决策（ADR 摘要，依据见 ui-landscape.md §三）

| 决策 | 选择 | 依据 / 对策 |
|---|---|---|
| UI 框架 | **egui**（面板/编辑器） | Rerun 战斗验证的最成熟 Rust 原生 UI；即时模式贴合遥测/回放面板（Nominal 实证） |
| 3D 引擎 | **Bevy** | 生产实证（Nominal Connect 1 年+，340 万点/秒）；资产管线/插件化贴合 crate 结构 |
| 版本策略 | **滞后 Bevy 1 个小版本**，升级单独排期 | 商业实证：大升级 2–4 人周（r/rust）；迁离案例根因=API thrash（Dead Money） |
| 场景资产 | **glTF**（工位/机器人/工具） | Bevy 一等公民；公仓只放合成夹具，真工位模型留本地（数据政策） |
| 轨迹回放先行 | **Rerun spike（M0）** | G2.3 幽灵线判据的最低成本闭环，先定回放口径再落工作台 |
| CI 预算 | Bevy 构建隔离到 viz 相关 crate | 现有 gate 全跑 <2min 的体验不被拖垮（见 §六风险） |

## 四、里程碑（验收挂门 2，门禁一键复跑）

| 里程碑 | 内容 | 验收判据 | 预算 |
|---|---|---|---|
| **M0** Rerun 回放 spike | rgx-drive golden → Rerun log，时间轴幽灵线 | RGXMOVE 5 程序回放可见；口径写进本文件附录 | 1–2 天 |
| **M1** 工作台壳 + 回放 | Bevy+egui 应用壳；golden 动画+幽灵线；时间轴/相机 | G2.3 前半：10 条对拍记录归档（roboguide-rust-data） | 2–3 周 |
| **M2** 工位场景 | glTF 管线、工位装载、位姿互导 | G2.4：R558LAB 子工位复建，互导 ≤0.5mm/0.1°；`rgx viz bench` ≥30fps@50 万三角形 | 3–4 周 |
| **M3** 碰撞/可达呈现 | 碰撞高亮、间隙体、可达云图 | G2.1/G2.2 呈现面对应（判定归 rgx-geom 门禁） | 2–3 周 |
| **M4** 工具链壳 | TP 编辑器（改 .ls→保存→RG 加载零错）、批量检查入口 | G2.5：编辑器改金标准程序→控制器加载零错；对号 5/5 | 2–3 周 |

节奏：M0 即刻可开（不阻塞 G1.4 现场腿）；M1 起按 P2 窗口（plan.md 第 8–20 周）滚动，
每里程碑收口即更新 acceptance-gates 判据表。

## 五、架构（crate 规划）

```
rgx-viz（本立项主crate）           ├ app shell: eframe/Bevy 应用、egui 面板布局、项目/场景状态
                                   ├ playback: golden 轨迹→插值动画、幽灵线、时间轴
                                   ├ scene: glTF 装载、工位树、坐标系手柄
                                   └ present: 碰撞高亮/可达云图渲染（数据来自 rgx-geom/kin）
rgx-geom（P2 引擎件，不改定位）     — BVH/碰撞判定/间隙体，CLI 门禁照旧
rgx-kin（P3 引擎件，不改定位）      — FK/IK 供 M2 后的姿态校验显示
rgx-cli（不动）                     — scan/gate/tpcheck/tpbytes 是引擎门禁面，工作台不替代
```

复用纪律：字段/格式解析只走 rgx-fmt（单一事实源）；工作台不做第二套解析器。

## 六、风险与对策

| 风险 | 实证 | 对策 |
|---|---|---|
| Bevy API churn | 商业升级 2–4 人周；独立项目整建制迁离 | 滞后 1 版；升级独立分支+排期；渲染层薄封装 |
| CI 构建时间膨胀 | Bevy 依赖树大 | viz crate 隔离 feature；CI 分层（gate 快层 / viz 慢层） |
| Windows 中文输入（IME） | egui IME 历史短板 | M1 spike 时顺手验收（工艺员注释/命名必用中文） |
| 工位模型来源 | .frw 校验和未破，外改判负（§4.3） | 走 G2.4 自研复建路线；模型只入本地数据区 |
| 50 万三角形性能 | 判据硬 | M2 起 `rgx viz bench` 进门禁，回归可见 |

## 七、边界与数据政策（不变量）

- checker=应用层、rgx=引擎层：**引用不合并**；工具链壳的「批量检查入口」只做跳转/调用
  checker 口径，不复制其实现（repo-boundaries.md 继续有效）
- 公网仓只放代码+**合成夹具场景**；真工位/产线模型、金标准留
  `D:\roboguide-rust-data\`（.gitignore 兜底）
- `result.json`/门禁一键复跑纪律照旧；每里程碑判据必须可机器判定的部分有命令

## 八、拍板记录（原待拍板项）

1. ~~M0 spike 现在开？~~ **已开并完成**（2026-11-24，附录 A；顺手起了 M1 切片，见附录 B）
2. ~~Bevy 版本锁~~ **锁 bevy =0.20.1 + bevy_egui =0.43.1**（bevy_egui 0.43 只认 ^0.20，
   生态位约束了「滞后 1 版」落点；精确版本钉死，下个 minor 按滞后策略单独排期）
3. ~~产品名~~ **独立 `rgx-gui` 二进制**（feature `workbench` 启用；免安装双击形态与
   CLI 分发一致，M1 打包时进 zip）

---

## 附录 A：M0 Rerun 回放口径与验收（2026-11-24 完成）

**交付**：`rgx-viz` 的 `replay` 模块 + `rgx-replay` 二进制（agent 腿），
`rgx-replay <out.rrd> <report.json>...` 一键生成回放文件；Rerun Viewer 打开即看
（人类腿）。依赖：rerun SDK 0.43.2（本机 viewer 0.43.2 预编译 exe 在
`D:\roboguide-rust-data\tools\rerun.exe`，已关遥测）。

**口径（M0 幽灵线定义）**：

| 项 | 定义 | M1+ 升级 |
|---|---|---|
| 幽灵线 | **关节空间轨迹线**（J1/J2/J3 作 XYZ，`/traj/{label}/joint_space`，static） | TCP 空间线：等 rgx-kin（P3）FK 落地，log 接口不变只换数据源 |
| 游标 | 逐时刻红点（`/traj/{label}/cursor`，Points3D） | 机器人模型随动（M2 glTF） |
| 时间轴 | golden 采样 `t_ms`（整数毫秒，timeline 名 `t_ms`） | 保持 |
| 逐关节序列 | `/joints/{label}/J1..J6`（Scalars） | 保持 |
| 标签 | 文件名干（`meta.program_run` 实测 r1/r2 重复为 cycle_1，不可用） | 保持 |
| 出处 | `/meta` TextLog（口径一句 + 每报告 provenance） | 保持 |

**验收（2026-11-24）**：5 份报告入 `.rrd`（109KB）——RGXMOVE__HandlingPRO1_r1
（FULL，117 样本 24.9s）、RGXMOVE2/4 各 r1/r2（6-7 样本）；viewer 实测截图
（`roboguide-rust-data/golden/m0_replay_shot2.png`）：3D 视口幽灵线可见、
J 序列数值与 golden 一致（RGXMOVE4 J3 10→5 等）、`t_ms` 时间轴可回放。
一键复跑：`cargo run -p rgx-viz --bin rgx-replay -- <out.rrd> <golden.json>...`。

**已知缺口（不隐瞒）**：RGXMOVE/3/5 无采样（采集侧空窗，attempt/ 亦全空）——
回放面只有 3 程序 5 报告；viewer 自动布局的 3D 相机取景需手调（M1 蓝图预置
Spatial3DView 解决）；防火墙弹窗不给权限不影响本地 .rrd 回放（实测）。

**M0 顺手沉淀**：crates.io 直连在国内网络会挂起（cargo add 实测），本机
`~/.cargo/config.toml` 已配 rsproxy 稀疏镜像；rerun 0.43 API 位移实录
（`log_timeless`→`log_static`，`set_time_sequence` 保留）。

---

## 附录 B：M1 竖切首验（2026-11-24，接 M0 同日）

**交付**：`rgx-gui`（feature `workbench`，Bevy 0.20.1 + egui/bevy_egui 0.43.1）——
窗口 + egui 控制台（标签/程序/机型/样本、播放/倍速/时间轴滑杆、J1..J6 实时读数、
中文备注输入）+ 3D 关节空间幽灵线 + 游标球 + 坐标轴参考线 + 轨迹包围盒自动取景。

**验收截图**（roboguide-rust-data/golden/）：`m1_workbench_shot4.png`——RGXMOVE4_r1
青色幽灵线全程可见、游标沿线走（t=689ms）、J 读数与 golden 逐值一致
（J1=50/J2=-10/J3=10）；中文渲染正常（雅黑注入）；轨迹呈直线与 G1.5 共线性
分析（方向 (1,-1,1)）互证。`m1_workbench_shot3.png` 为中文修复后形态。
一键复跑：`cargo run -p rgx-viz --features workbench --bin rgx-gui -- <report.json>`。

**M1 中沉淀的坑（API 位移实录）**：
- egui 0.36 面板重构：`SidePanel` 删除、统一 `Panel` 且只作用于 Ui（Context 直挂
  已废弃）→ M1 切片用固定 `Window` 当控制台，面板化留后续
- `Camera3d` 是带字段结构体（`::default()`），`Camera2d` 是单元结构体
- `FontDefinitions.font_data` 现为 `Arc<FontData>`（`FontData::from_owned`）；
  egui 默认字体无 CJK，系统 `msyh.ttc` 运行时注入（不入仓，无字体授权问题）
- cargo 管道 `| tail` 会吞退出码（一次假阴性教训）：构建判活用 `test -x` 兜底

**特征隔离已生效**：`workbench` 非默认 feature，门禁快层
（cargo build/test --workspace）不拉 Bevy（全量测试 12 套件含 replay 不含 bevy）。

**M1 剩余（后续迭代）**：多报告工程树、面板化布局、时间轴编辑、TCP 幽灵线
（待 P3 FK）、IME 输入实测（中文显示已验，输入探针控件已放）、`rgx-gui` 进
发包 zip（M1 收口时）。

---

## 附录 C：M1 迭代二（2026-11-24 夜场二，多报告 + 面板化 + IME 实测 + 打包）

**交付**（对附录 B「M1 剩余」逐项）：

| 项 | 状态 | 判据 |
|---|---|---|
| 多报告工程树 | ✅ | 左栏工程树 5 报告可点选；`--track N` 亦可初始选中；切换即重构相机取景/游标球缩放/窗口标题，J 读数跟着换（截图 `roboguide-rust-data/golden/m1_iter_shot_switch.png`） |
| 面板化布局 | ✅ | egui 0.36 Panel：左栏=工程树+报告信息+中文备注，顶栏=播放/倍速/时间轴，底栏=J 读数，中央留 3D（根 Ui 铺 `LayerId::background()` 后挂面板，CentralPanel 不占） |
| IME 输入实测 | ✅ | **微软拼音真机组合全链通**：预编辑「a」下划线渲染 + 候选窗正确定位 + 「zhongwen」→空格提交「中文」落备注框（截图 `m1_iter_ime_ascii.png`/`m1_iter_ime_pinyin.png`）。驱动=`scripts/win_input_probe.py`（SendInput VK 键；KEYEVENTF_UNICODE 与裸 WM_CHAR 均不达 winit，VK 键走 TranslateMessage 配对才通） |
| rgx-gui 进发包 zip | ✅ | `package-release.ps1` 构建 `--features workbench` 的 rgx-gui.exe 入 zip/dist/SHA256SUMS，冒烟=无参打 `usage: rgx-gui` 退出码 2 |
| G2.3 十条对拍抽样启动 | ✅ | 协议=[g23-sampling.md](g23-sampling.md)（抽样=精确采样点，n/4 与 3n/4，2×5 报告）；生成器=`scripts/g23_shots.py`（`--track/--t` 定格出图 + manifest + `--verify` 机检）；RG 侧截图待采集器专场 |

**顺手修掉的实测缺陷**：游标球固定半径把小轨迹整屏吞掉 → 随取景半径 5% 缩放
（十字线同）；窗口 800 逻辑高超出工作区被任务栏压住底栏 → 钉 1200×700；
抓图 `GetWindowRect` 含 DWM 阴影边距 → `DwmGetWindowAttribute` 可见边界。

**M1 仍在后续**：时间轴编辑、TCP 幽灵线（待 P3 FK）、G2.3 RG 侧出图与终判
（需 RG 现场腿）、50 万三角形 ≥30fps（M2 判据）。
