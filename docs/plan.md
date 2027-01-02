# B3 分阶段计划（roboguide-rust）

路线 B3 = 混合绞杀：B1（ROBOGUIDE VRC 当解算后端）先出闭环，B2（自研运动学内核）
并行渐进，收敛一项切换一项。口径：1 人 + AI 流水线，环境税（ESET/控制器救援）已计。

```
P0 基线与地基（0–3 周）──门0──▶ P1 格式层+B1首闭环（3–8 周）──门1──▶
P2 可视化+碰撞+工具链（8–20 周）──门2──▶ P3 运动学内核渐进替换（20–45 周）──门3
```

## 现状与分工（2026-12-05 更新；2027-01-02 同步 T-03/预算口径；原 2026-11-26）

> 判据真源仍是 [acceptance-gates.md](acceptance-gates.md)；本节只写**谁在做、做到哪、
> 下一刀切哪里**。轴板见 issue #3，细则见 [agent-sop.md](agent-sop.md) §11。

| 线 | 归属 | 现状 |
|---|---|---|
| 离线内核（kin/fmt/CLI/mcp） | Cindy 线 | FK/IK 已闭合（G3.1① def 链 **1226/1226** 零拟合参数、G3.1② 独立留出 **32/32**；2026-12-11 补跑口径）+ 轨迹插补 + `.ls`→轨迹 + `rgx plan` + `rgx mcp`；**T-03 构型字母已收口（2026-12-12，需求 v30–v34；`39336d2` / `113859d`：真机 27/27，`rgx kin cfg` 产真 cfg、`kin ik --config`/MCP 选支与报串走几何规则）**；python budget 固定余量口径 #318（2027-01-02） |
| 采集与执行（S4/语料/控制器） | hp-71 线 | S4 42 姿已采（口径待钉）、语料侧扫描已合、执行腿走 roboguide-mcp（ADR-001） |
| 几何与碰撞 | 共享（hp-71 开线） | 内核 v0 已收口（20 表面用例 20/20 + 无漏报 + 第21组整体包含）；**整体包含假阴性**已补 `interference`（11-26） |
| 可视化 | 冻结范围（ADR-003） | 只读预览 + 回放/截图；不新增报表/表单 |
| 驱动层 | **冻结**（ADR-001） | 仅保留 golden schema + 差分 |

**下一刀的顺序（离线线可独立推进）**：~~①`golden diff` 接 FK~~ ✅（`a4c1a88`）→
~~②IK v1 数值解~~ ✅（`rgx-kin::ik`，含多解/失败模式；构型映射已由 T-03/v30–v34 零参数几何判据收口）→
③~~IK 接进 `.ls` 跨形态转换~~ ✅ → ④~~STL/OBJ 网格导入~~ ✅（`rgx-geom::import`，障碍物已可直接吃 STL/OBJ）
→ ⑤连杆网格 ↔ 关节绑定（本体自碰撞）~~机制已落~~ ✅（`rgx selfcheck`；真连杆 STL 待 hp 线导出）
→ ⑥`rgx check` 程序体检一条命令 ✅（可达 + 本体碰撞 + 刀尖碰撞一页结论，口径见
[program-check.md](program-check.md)）→ ⑦~~IK 按 Config 选解~~ ✅（机制就位：`rgx kin ik --config`
+ MCP `ik.config`；T-03 已收口（v30–v34，`39336d2`/`113859d`）⇒ F/N=腕解支、U/D=def 四杆肘角、T/B=腕心 x，真机 27/27；`rgx kin cfg` 产真 cfg）→ ⑧`rgx kin selrate`
选解一致率一条命令 ✅（G3.1 分母；`scripts/selection_report.py` 采集侧一条命令）→ ⑨`.csb` 私有格式（可选）。
**采集线**：⑥五姿口径判定 → ⑦42 姿全量交接 → ⑧G3.1 定案。

相关设计：`docs/ik-design.md`（IK 判据/失败模式/构型未映射的边界）。

## P0 · 基线与地基（第 0–3 周）

1. 本仓库 workspace 骨架 + CI（cargo fmt/clippy/test）✅ 2026-11-17 启动
2. INC 金标准 v0：≥5 个代表程序 × ≥2 机型，tp_sm 驱动 RG Profiler + 关节角序列导出，
   固化为带 `schema_version` 的基线 JSON（存 `D:\roboguide-rust-data\golden\`，不入库）
3. 差分对拍框架 v0：同一 TP 程序产出 {RG 轨迹, RG 分段节拍} vs 自研输出，出偏差报告，幂等
4. ESET 白名单工单推进（关键路径）

## P1 · 格式层收尾 + B1 首闭环（第 3–8 周）

1. `rgx-fmt`：.ls 全语法读写（字段对照 tpLs.js + kl-TPE t_MOTIONSTAT）、.tp 二进制读
   （写 = 控制器/RG 编译回环 oracle）、6 种 .sv（✅ 对拍门禁 `rgx fmt svcheck` 上线，
   见 docs/sv-format.md；sysvars **97.5%**（93360/95777，2026-12-05 复测；旧文 97.7% 系算术误差）余量归档）、备份目录契约
2. workcell 格式侦察：克隆 R558LAB 工位二进制 diff，定位机器人基座/工具/工件位姿存储
3. `rgx-drive`：CGTP/Telnet/HTTP KCL Rust 客户端 + tp_sm 驱动封装（golden oracle 接口）
4. B1 全链：自研 CLI 建/改程序 → RG 工位加载验证 → Profiler → 真机下载

## P2 · 可视化 + 工位 + 碰撞 + 工具链（第 8–20 周）

> 工作台 UI 立项书见 [p2-workbench-charter.md](p2-workbench-charter.md)（Bevy+egui 基座、
> 里程碑 M0–M4、门 2 挂接；选型依据 [ui-landscape.md](ui-landscape.md)）。

1. `rgx-geom`：连杆网格库（主力机型 ≥10 款）、BVH、碰撞双模式（实时接触/穷举+间隙体）
2. `rgx-viz`：动画、轨迹幽灵线、碰撞高亮、可达性云图
3. 工位编辑：STEP/STL/IGES 导入（IGES 走分件管线）、夹具摆放、自有工位格式
4. 工具链：TP 编辑器 + 批量检查项对接 ai-robot-backup-checker 口径

## P3 · 运动学内核渐进替换 + 节拍收敛（第 20–45 周）

1. `rgx-kin`：DH 参数库、FK/IK、关节/直线/圆弧插补、FINE/CNT 混合估算模型、速度包络
2. 差分收敛战役：金标准扩到 ≥30 程序 × 3 机型，逐周对拍迭代
3. （并行可选）RCS 采购落地 → 接 RRS-1 通道，`rgx-kin` 降为 fallback
4. 节拍估算器 + 误差带报告输出

## Kill / 降级判据

任一触发 → 退回 B1 形态，不做内核替换：

- G3.3 节拍偏差 >15% 且两轮调参不收敛
- 环境问题 3 个月无解，对拍数据不可靠
- 主力投入 <50% 超 6 周

验收判据全文见 [acceptance-gates.md](acceptance-gates.md)。
