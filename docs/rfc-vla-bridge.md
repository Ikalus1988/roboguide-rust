# RFC：VLA 对接架构——VLA 建议器 → rgx 裁判 → 仿真验收

- **状态**：提案（2026-12-01）
- **挂载**：issue #7（validate_chunk 裁判侧）、issue #8（Mimic 式扩增数据侧）；
  交叉仓：roboguide-mcp #31（policy 工具组）/#32（观测通道）/#33（数据链）
- **边界前提**：ADR-001 不动——rgx 仍是纯离线确定性内核，控制器通信继续走 roboguide-mcp

## 一、定位

VLA（Vision-Language-Action）模型把图像 + 语言指令映射为机器人动作块，2026 年开源生态
已成熟（π0 系 / GR00T N1.7 / OpenVLA-OFT / SmolVLA 等，部署形态清一色 **policy server +
action chunking**）。但工业界的共识同样清晰：VLA 输出是**概率性**的，产线执行必须走
**确定性程序**（OLP/TP）并配安全校验（业界 OLP 对比文章的原话级论点：OLP 可重复、可
校验、可预测，VLA 是前向传播出的随机结果）。

因此本仓的对接定位不是「让 VLA 控制机器人」，而是三段式：

```
VLA policy server（建议器，可换后端）
      │  action chunk（关节角/位姿序列，10~50 步）
      ▼
rgx validate_chunk（确定性裁判：FK/IK/碰撞/限位/可达/平滑度）
      │  PASS chunk + 结构化判据
      ▼
rgx 编译 .ls → roboguide-mcp 仿真执行回读（验收）→ 确定性 TP 交付
```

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
| 数据格式 | LeRobot v3.0（lerobot >= 0.4.0） | 机器人学习数据事实交换标准；导出器已按其源码 schema 对齐 |
| 示教扩增 | Isaac Lab Mimic | 子任务分段 + 刚体变换生成空间变体 + 仿真验收打分；关节空间先 FK 转 task space |

## 三、rgx 侧改动面

1. **`validate_chunk`（issue #7）**：`rgx mcp` 新工具 + CLI 同函数（ADR-002）。入参 =
   机型 + 关节角 chunk + 可选构型/帧上下文；出参 = 逐帧判据 + PASS/FAIL + 首失败帧/原因。
   平滑度只记不拦（同 G3.3 分段节拍先例），跳变阈值可配。
2. **Mimic 式扩增（issue #8）**：`rgx-kin` 刚体变换生成姿态/轨迹变体，过滤复用
   耦合包络 + 限位 + 自碰 + 可达，拒绝原因结构化；输出沿用 kin_calib JSONL schema。
3. **不动的**：rgx-drive（golden/差分）维持冻结；不新增控制器通信（ADR-001）；
   运行时护栏的执行侧组件放 roboguide-mcp 通道层。

## 四、阶段与判据

| 阶段 | 内容 | 判据 |
|---|---|---|
| P0 spike | LeRobot 导出（mcp 仓已落地）+ SmolVLA 级 policy server 冒烟 + MCP→chunk→校验链路 | 一条「指令→chunk→validate_chunk→LS→仿真回放」全链走通 |
| P1 MVP | validate_chunk 进门禁 + policy 工具组 + 观测通道 | 注入越限/碰撞 chunk 必 FAIL（帧号/原因准）；正常 chunk 必 PASS；换后端工具面 diff 为零 |
| P2 数据工厂 | Mimic 扩增 + 窄域微调（SmolVLA/GR00T N1.7） | 扩增样本 100% 过裁判；微调模型在窄域任务上有可量化成功率 |

## 五、风险与边界

- **域 gap**：屏幕截图不是机器人观测；VLA 训练观测必须是场景内渲染视角（见 mcp 仓 #32）。
- **VLA 输出不直上真机**：至少到 P2 后仍保留 rgx + 仿真双验收；执行侧护栏独立于模型。
- **算力/环境**：SmolVLA（450M，Apache 2.0）消费级 GPU 可跑；openpi 仅支持 Ubuntu 22.04
  （WSL2 路线）；π0 权重受 Gemma 系许可约束、GR00T N1.7 权重可商用——产品化选型注意。
- **裁判精度是命门**（lookahead filter 论文结论）：validate_chunk 的 FK/碰撞口径必须沿用
  现有门禁等级，不得为速度放水。
