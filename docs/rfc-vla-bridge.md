# RFC：VLA 对接架构——VLA 建议器 → rgx 裁判 → 仿真验收

- **状态**：提案（2026-12-01）；**2026-12-03 修订**（评审 3 处硬伤 + 4 条建议，架构未动）
- **挂载**：issue #7（`validate_chunk` 裁判侧）、issue #8（Mimic 式扩增数据侧）；
  交叉仓：roboguide-mcp #31（policy 工具组）/#32（观测通道）/#33（数据链）/
  **#34（LeRobot 导出器，在途未合并）**
- **边界前提**：ADR-001 不动——rgx 仍是纯离线确定性内核，控制器通信继续走 roboguide-mcp
- **命名约定**：本 RFC 的阶段标签是 **V0 / V1 / V2**，**与 `plan.md` 的 P0–P3 主线阶段
  不是同一序列**，也不占用门 0–3 的判据（`plan.md` 的 P0 基线与地基 / P1 格式层+B1 /
  P2 可视化+碰撞+工具链 / P3 运动学内核渐进替换照旧）。跨仓仍按
  `repo-boundaries.md`「引用不合并」：数据链、导出器、训练都留在 mcp 仓，rgx 只供
  变体生成与过滤。

## 术语（解释一次，后文直接用）

- **action chunk**：一次推理吐出的**多步动作序列**（10–50 步），不是逐步闭环。
- **policy server**：把 VLA 模型包成独立服务、以动作块为单位应答的部署形态，便于换后端。
- **零拟合 FK**：直接由 `-3d.def` 的运动学链算正解，**不含任何拟合/标定参数**（对照拟合模型）。
- **窄相（narrow phase）**：碰撞检测第二段——在粗筛候选对上算精确距离/接触。
- **窄域（narrow-domain）**：先限定任务与姿态范围做微调，再逐步扩域。

## 一、定位

VLA（Vision-Language-Action）模型把图像 + 语言指令映射为机器人动作块。2026 年开源
生态已较成熟（π0 系 / GR00T N1.7 / OpenVLA-OFT / SmolVLA 等），**主流部署形态是
policy server + action chunking**。工业界的判断同样清晰：VLA 输出是**概率性**的，
产线执行要走**确定性程序**（OLP/TP）并配安全校验——OLP 可重复、可校验、可预测，
端到端学习则给出前向传播的随机结果。（**转述性论点**：这是业界选型评述的常见对比，
本文未逐字引用具体文章；若要在正式文档里引用，须点名来源。）

因此本仓的对接定位不是「让 VLA 控制机器人」，而是三段式：

```
VLA policy server（建议器，可换后端）
      │  action chunk（关节角/位姿序列，10~50 步）
      ▼
rgx validate_chunk（确定性裁判：FK/IK/碰撞/限位/可达/平滑度）
      │  PASS chunk + 结构化判据
      ▼
rgx 产出 .ls 源码 → roboguide-mcp 仿真执行回读（验收）→ 控制器编译成 .tp 交付
```

⚠ 口径：rgx **产出 `.ls` 源码**；把 `.ls` 编译成控制器可执行的 `.tp` 是控制器 /
ROBOGUIDE 侧的动作，不是 rgx 的产物。

rgx 的差异化恰在中间那段：零拟合 FK（0.05mm/0.01° 门）、自研碰撞窄相（判对 20/20）、
J2/J3 耦合包络、可达性——**别人做 VLA 集成最缺的就是这层精确裁判**。

## 二、借鉴的成熟方案

| 方案 | 出处 | 借什么 |
|---|---|---|
| 稳定推理边界 | RoboNeuron（arXiv 2512.10394） | 控制面/数据面分离；VLA 后端藏在统一推理接口后，换后端（OpenVLA↔π0↔GR00T）不动外围接线 |
| 三层编排 | RoboClaw（Agibot） | LLM agent 经 MCP 工具（start/stop/switch policy）编排策略；语言指令由 agent 调用时动态生成 |
| 部署频率口径 | GR00T `real_world_deployment` | 执行/采集 30FPS、推理 ~10Hz + action chunking 异步；数据采集时间戳同步第一、窄域起步 |
| lookahead safety filter | arXiv 2611.29553 | 用精确 world model 预演候选 chunk 再执行；裁判状态精度是收益的命门（3.18mm 误差抹掉 70% 收益）——rgx 零拟合 FK 正合此位 |
| 运行时护栏 | ActFovea（arXiv 2607.29169） | 动作包络 + 有界安全失败（bounded safe-fail），免重训练即插即用 |
| 数据格式 | LeRobot v3.0（lerobot >= 0.4.0） | 机器人学习数据的事实交换标准；导出器（**mcp 仓 PR #34，在途未合并，截至 2026-12 核对为 OPEN**）按其源码 schema 设计，**待合并** |
| 示教扩增 | Isaac Lab Mimic | 子任务分段 + 刚体变换生成空间变体 + 仿真验收打分；关节空间先 FK 转 task space |

## 三、rgx 侧改动面

1. **`validate_chunk`（issue #7）**：`rgx mcp` 新工具 + CLI 同函数（ADR-002）。入参 =
   机型 + 关节角 chunk + 可选构型/帧上下文；出参 = 逐帧判据 + PASS/FAIL + 首失败帧/原因。
   平滑度**只记不拦**——先例引 `golden-schema.md`「分段节拍只记 `max_segment_delta_pct`
   供参考、不设门」；⚠ **不要引 G3.3**：G3.3 是**硬门**（逐程序偏差 ≤7%），拿它当
   「只记不拦」的先例会误导。跳变阈值可配。
2. **Mimic 式扩增（issue #8）**：`rgx-kin` 刚体变换生成姿态/轨迹变体，过滤复用
   耦合包络 + 限位 + 自碰 + 可达，拒绝原因结构化；输出沿用 kin_calib JSONL schema。
   输入同时接受 kin_calib JSONL 与 `rgx-golden/v0.1` golden-samples 轨迹行（一行 `samples[{t_ms,j_deg}]`
   展开为多帧，`t_ms` 为 `rgx-golden/v0.1` 的非负整数 u64（拒绝负数/小数/非整数）且严格递增；`--factory-out` 的 `variants.jsonl` 可回喂作 `--samples`）。
   **归属划清**：变体生成 + 过滤在 rgx；**LeRobot 导出、数据工厂、模型训练留在
   roboguide-mcp（#33 / #34）**，rgx 不吞数据链（`repo-boundaries.md`：引用不合并）。
3. **不动的**：`rgx-drive`（golden/差分）维持冻结；不新增控制器通信（ADR-001）；
   运行时护栏的执行侧组件放 roboguide-mcp 通道层。

## 四、阶段与判据

| 阶段 | 内容 | 判据 |
|---|---|---|
| **V0** spike | LeRobot 导出（**mcp 仓 PR #34 在途，未合并**）+ SmolVLA 级 policy server 冒烟 + MCP→chunk→校验链路 | 一条「指令→chunk→validate_chunk→.ls→仿真回放」全链走通 |
| **V1** MVP | `validate_chunk` 进门禁 + policy 工具组 + 观测通道 | 注入越限/碰撞 chunk 必 FAIL（帧号/原因准）；正常 chunk 必 PASS；换后端工具面 diff 为零 |
| **V2** 数据工厂 | Mimic 扩增 + 窄域微调（SmolVLA/GR00T N1.7） | ①变体集在仿真侧摆姿回读到位；②被过滤样本有结构化拒绝原因（哪个判据、哪一帧）；③扩增前后覆盖分布有统计对照（姿态空间采样直方图级）——三条即 issue #8 的判据；**微调成功率阈值待 V1 定门后给数字**（「有可量化成功率」不是判据；「扩增样本 100% 过裁判」若扩增器自己会过滤则恒真，故取 ①②③） |

## 五、风险与边界

- **域 gap**：屏幕截图不是机器人观测；VLA 训练观测必须是场景内渲染视角（见 mcp 仓 #32）。
- **VLA 输出不直上真机**：至少到 V2 后仍保留 rgx + 仿真双验收；执行侧护栏独立于模型。
- **算力 / 环境 / 许可**（每条的来源与「须复核」标注都写上，条款随版本变）：
  - SmolVLA（450M）：权重标注 **Apache 2.0** —— 来源：HuggingFace 上 lerobot 组织的
    SmolVLA 模型卡（**选型时按模型卡复核具体条目**）；消费级 GPU 可跑。
  - `openpi`：安装说明限定 **Ubuntu 22.04**（WSL2 路线）—— 来源：`openpi` 仓 README。
  - π0 权重：模型基于 **PaliGemma**，因此受 **Gemma 系许可**约束 —— 来源：`openpi`
    仓 README / 模型卡。**具体条款（含商用限制）截至 2026-12 选型时须复核**。
  - GR00T N1.7 权重：NVIDIA 模型页/模型卡声明**可商用**。**同上须复核**（同一许可族
    随版本改过口径）。
  - ⇒ 产品化选型时逐条打开上述页面对条款，不要把本文当许可结论。
- **裁判精度是命门**（lookahead filter 论文结论）：`validate_chunk` 的 FK/碰撞口径必须
  沿用现有门禁等级，不得为速度放水。
