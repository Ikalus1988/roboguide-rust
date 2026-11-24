# G2.3 前半：金标准回放 × RG 截图十条对拍抽样协议

> 状态：**启动**（2026-11-24）。我方出图已可一键生成；RG 侧截图待采集器专场
> （需 RG 整块现场时间）。判据真源=[acceptance-gates.md](acceptance-gates.md) G2.3。

## 一、对拍验证的是什么

金标准集（`roboguide-rust-data/golden/`）本身就采自 ROBOGUIDE（tp_sm+http-kcl），
所以本对拍**不是**验证数据来源，而是验证 **rgx 回放链（装载→插值→幽灵线渲染→
J 读数面板）对 RG 真值的忠实度**：同一程序同一时刻，rgx 工作台呈现的关节状态
与 ROBOGUIDE 呈现的关节状态一致，且轨迹形态与 RG 3D 视图里的运动形态对应。

## 二、抽样口径（10 条）

- **抽样单元** = `(报告, t_ms)`，t 必须取该报告的**精确采样点时刻**（golden
  样本的 `t_ms` 原值）——这样我方读数有硬判据（逐值相等，无插值歧义）。
- **分配**：金标准集每个报告抽 2 条，共 5 报告 = 10 条；
  位置取样本序列的 `n/4` 与 `3n/4`（整除向下），覆盖中段运动段，避开首尾驻留。
- **清单**：`roboguide-rust-data/g23/manifest.jsonl`，每行：

  ```json
  {"id": "G23-01", "report": "RGXMOVE2_LR-Mate-clone_r1.json", "track_index": 0,
   "t_ms": 735, "j_deg": [40.0, 5.063, 0, 0, -90.0, 0],
   "our_shot": "G23-01_ours.png", "rg_shot": null, "verdict": "pending"}
  ```

## 三、出图口径

| 侧 | 内容 | 工具 | 状态 |
|---|---|---|---|
| 我方 | rgx-gui 定格 t（`--track i --t ms`，暂停态）整窗截图，底栏 J 读数入画 | `scripts/g23_shots.py`（内部调 `scripts/capture_window.ps1`） | ✅ 可用 |
| RG 侧 | 同程序跑/暂停在同程序时刻，截 ROBOGUIDE 3D 视图 + 关节读数面板 | 待采集器专场（tp_sm+http-kcl） | ⏳ pending |

固定条件（两侧一致才算数）：rgx-gui 分辨率 1200×700 逻辑（程序内钉死）；
RG 侧截整窗。时刻对齐以**程序内相对时间**为准（golden `t_ms`），RG 侧用
Profiler/采样时钟对表。

## 四、判据（每条一票）

1. **J 读数逐值一致**：我方面板 6 轴 vs RG 关节读数，|Δ| ≤ 0.001°
   （golden 存储精度；RG 显示 3 位小数）。
2. **轨迹形态对应**：我方幽灵线游标位置与 RG 机器人姿态在同 t 的运动相位一致
   （方向/进退对应；直线段 vs 弧线段形态不判错——我方是关节空间线，空间形态
   对应待 P3 FK 后升级为叠图判据）。
3. 无渲染事故（缺线/错帧/J 读数面板与游标脱节）即判负。

10 条全过 = G2.3 前半成立；不一致项必须归因归档（采集口径 or 回放 bug），不许
悬空。

## 五、RG 侧待采（采集器专场清单）

1. 载入金标准同款工位/程序（G13W / M4_BKTEST 镜像在 roboguide-rust-data）。
2. 按 manifest 的 (program, t_ms) 逐条：跑到/暂停在该时刻，截 3D 视图 + 关节读数。
3. 命名 `G23-XX_rg.png` 放同目录，manifest 补 `rg_shot` + `verdict`。
4. 复验工具：`scripts/g23_shots.py --verify`（读 manifest 校验两侧文件齐套、
   判据 1 可机检的部分——我方读数 vs golden `j_deg`——先行全量机检）。
