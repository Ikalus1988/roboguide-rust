# 验收判据（门 0–门 3）

验收纪律（沿用既有铁律）：**独立 ground truth、改后即测、修复必附规则+横扫、
门禁脚本入库一键复跑、每门留判据表**。所有判据可机器判定的必须有门禁命令。

## 门 0 · 基线与地基（P0）

| # | 判据 | 度量 |
|---|---|---|
| G0.1 | 骨架可构建、CI 绿 | cargo test/clippy/fmt 零告警 |
| G0.2 | 金标准集建立 | ≥5 程序 × ≥2 机型，含关节角时间序列 + Profiler 分段节拍 |
| G0.3 | 差分框架跑通 | 金标准集一轮出报告（逐点偏差 + 节拍 %），两次重跑结果一致 |
| G0.4 | 环境关键路径在动 | ESET 白名单工单已提且有回音（进度判据） |

## 门 1 · 格式层 + B1 首闭环（P1）

| # | 判据 | 度量 |
|---|---|---|
| G1.1 | .ls 往返零丢失 | 语料 ≥200 个 .ls 读→写→控制器加载成功，语句级字段 100% 对拍 tpLs.js。**11-24 可比面已收口**：全量 1162 对（ROBOGUIDE_重装前备份语料）`fmt crosscheck` **mismatch=0**（deferred=271：tpLs 占位/跨形态/PULSE 渲染天花板）；残留 22 对全部归因 FRES_PED_TIPCHANG_GUN1（跨形态 joint-vs-xyz，FK 前不可比）；`fmt roundtrip` 4122 文件字节往返 OK。一键复跑：`node scripts/crosscheck_tpls.mjs --corpus <dir> --out p.jsonl && cargo run -p rgx-cli -- fmt crosscheck p.jsonl`。余下=控制器加载腿（需 RG，G1.4 侧） |
| G1.2 | .tp 解析正确 | ✅ 已收口（11-24）：工位语料 527 个 .tp 全量对拍 tpLs.js，**可比面一致率 100%**（tp-pairs=527 ok=527 mismatch=0）；98 件含关节/扩展形态位置记录，tpLs.js 渲染为占位符（oracle 天花板，代码注释在案），rgx 侧 44/52 双形态已解析入库。**11-24 占位符第二验证补上**：40 字节无 E1 形态布局勘定（=XYZ-WPR@12+config@36，18/18 .ls 孪生值对撞全中，tpLs「关节表示」系误标）并已解析入库；`fmt tpbytes` 字节往返门禁一键复跑（527 文件 1368 位置 + 1162 文件 8474 位置全过，bad=0）。一键复跑：`node scripts/crosscheck_tp.mjs --corpus <dir> --out t.jsonl && cargo run -p rgx-cli -- fmt tpcheck t.jsonl && cargo run -p rgx-cli -- fmt tpbytes t.jsonl` |
| G1.3 | workcell 字段表 v0 | ✅ 已收口（11-24）：位姿真源=控制器 `$MNUFRAME[组,帧]`，定位+改写+回读生效实证（KCL `SET VAR` 写 111/222/333/10/20/30 全中，`docs/workcell-fields.md` §2.1）；`.frw` UserFrames=工位布局层、与控制器帧表双向解耦证伪；`.frw` 外改被内嵌校验和判负（§4.3，A/B 实锤） |
| G1.4 | B1 全链演示 | 自研 CLI → RG 验证 → Profiler → 真机下载 1 次成功 |
| G1.5 | 差分管道可信 | B1 模式轨迹差分恒等于 0；不为 0 先修管道。**11-24 0 宣证成立**：`rgx golden selfcheck` 双判据（自差分+中点加密自差分）5/5 报告恰好零偏差；同程序双跑脏判据全部归因采集口径天花板（窗口截断+转移带相位，共线性取证），非管道偏差——详见 [g15-verdict.md](g15-verdict.md)。余下=采集器升级（≥20Hz/整窗）后复验严格 0，G1.4 前置 |
| G1.6 | .sv 解析对拍 | `rgx fmt svcheck` 对 kconvars 逐叶一致：sysmast/sysservo/sysspot/syspress 100%；sysvars ≥95%（当前 97.7%，余量见 docs/sv-format.md §4）；门禁一键复跑 |

## 门 2 · 可视化 + 碰撞 + 工具链（P2）

| # | 判据 | 度量 |
|---|---|---|
| G2.1 | 碰撞判对 | 20 组构造用例（含 1mm 间隙边界）穷举模式 20/20；实时模式无漏报 |
| G2.2 | 可达性对拍 | 与 RG reach 检查 ≥100 随机点位，一致率 ≥98%，不一致项裁定归档 |
| G2.3 | 可视化达标 | 金标准集回放幽灵线与 RG 截图抽样 10 条对拍；50 万三角形 ≥30fps。**11-24 抽样启动**：协议 [g23-sampling.md](g23-sampling.md)（精确采样点 2×5 报告），我方 10 条出图就绪（`scripts/g23_shots.py`，`--track/--t` 定格），RG 侧截图待采集器专场 |
| G2.4 | 工位互导 | 自研复建 R558LAB 子工位，位姿互导误差 ≤0.5mm / 0.1° |
| G2.5 | 工具链可用 | 编辑器改金标准程序→控制器加载零错；批量检查对号 5/5 口径一致 |

## 门 3 · 运动学内核 + 节拍收敛（P3，终局）

| # | 判据 | 度量 |
|---|---|---|
| G3.1 | FK/IK 精度 | 1000 点对拍：位置 ≤0.05mm、姿态 ≤0.01°；IK 选解一致率 ≥95%。**11-28 现状**：选解链路已就位（`rgx kin ik --config` + `rgx kin selrate` + `scripts/selection_report.py`），但真机分母**未算**：构型约定只支撑住 F/N（J5>0，51 姿留出 13/13），U/D 留出 11/13 不泛化、T/B 只有 1 个 B 样本 ⇒ 差 **D 样本 ≥5~8** 与 **B 样本 ≥3**（采集侧），FK 仍未与 ROBOGUIDE 校准 |
| G3.2 | 轨迹精度 | 金标准集关节角 ≤0.1° / TCP ≤1mm（CNT 混合段单列误差带） |
| G3.3 | 节拍收敛 | 逐程序偏差 ≤7%（搬运类目标 ≤3%），连续 3 个语料集达标 |
| G3.4 | 语料横扫 | 118 台语料解析+FK 全通过，修复必附规则入横扫规则库 |
| G3.5 | 交付文档 | 判据表 + 误差带说明 + 已知偏差清单（选项矩阵/MEMO 边界） |

## Kill / 降级判据

见 [plan.md](plan.md) 末节：任一触发退回 B1 形态。
