# 待办（按优先级）

> 只记「**需要动作**、且现在做不了/没做」的事，每条写清：为什么、卡在谁、怎么算做完。
> 已完成的不在这里（去 `PROGRESS.md` 与 handoff 看）。裁定类问题在 `docs/decision-queue.md`。
> 最后更新：2026-12-01（T-06 hp 侧收口 + 同病漏扫修复）

## 优先级总表

| 级 | 编号 | 一句话 | 卡在谁 | 预估 |
|---|---|---|---|---|
| **P1** | T-01 | 采集链 `run`/`abort` 动态对拍 + `CURPOS.DG` 原子性 | **要采集时段**（同机控制器独占） | 半天（含准备） |
| ~~P2~~ | ~~T-06~~ | ~~本地 `model_*.json` 按 J4 链修复重拟~~ | ✅ **hp 侧 12-01 已收（预设被数据推翻）** | — |
| P3 | T-02 | `pair`/`bulk` 各 5 条原始行 → 域/分支计数换真样本口径（**已降级**：J4 修复后域外=0） | hp 线（采集机数据）**已在本机跑过，见 T-06 判决** | 1h（写回 decision-queue 证据级） |
| P3 | T-03 | 构型字母的 FANUC 语义确认（U/D、T/B） | 真机手册或真机样本 | — |
| P3 | T-04 | ADR-004 条款③ `rgx fmt syntax-coverage`（RUKUS 45 选项当尺子） | 无阻塞，优先级最低 | 1 天 |
| P3 | T-05 | 凸包穿透深度（`ConvexPolyhedron` 近似） | 先评估「凹面被凸包住」误差是否可接受 | 待评估 |

> 并发前提：T-01 要独占控制器；其余全部**离线可做**，可与 roboguide-mcp 的会话并行。
> **规则已落地为闸门**（不再是约定）：`calib_channel.run()/abort()` 会先要运动租约，
> 拿不到就抛 `LeaseDenied`；`preflight` ⑪ 每次开工/收尾打印租约状态。
> 见 [`docs/agent-sop.md` §3.1/§3.1.1](agent-sop.md) 与 `scripts/rg_lease.py`。

---

## T-01（P1）采集链动态对拍：`run`/`abort` + `CURPOS.DG` 原子性

**为什么是 P1**：这是**跨仓欠账的最后 1 件**（采集链双覆盖确认）。不验就切通道层 =
把六个坑重踩一遍；而 `McpChannel.run()` 目前**只有代码、没有运动验证**。

**现在做到哪**：
- 读半边已验（`McpChannel.readback()` vs COM：关节 1.2e-5°、cfg 一致、`frame_ctx` 反而 mcp 有）；
- 执行半边未验：`run()` 走 mcp 的 `run_kcl`（HTTP KCL），本工位执行类默认被审查，需
  `unlock_http_kcl()`（清 `[HTTPKCL] CMDS`，可 restore）。

**卡在哪**：要机器人真的动。同机只有一台活着的虚拟控制器（`ConnectEx("localhost")` 连的就是它）
⇒ **必须独占**：开工前扫 `services.txt` mtime，然后**直接开跑**即可 ——
`run()` 会自动认领运动租约（别人占着就抛 `LeaseDenied`，一条命令都不发）。

**怎么算做完**（四条，缺一不可）：
1. **同一批姿态**（≥5 个，含一个腕部大角、一个 J2/J3 组合）过 COM 通道与 mcp 通道，
   逐点比 `j_deg` / `xyzwpr` / `cfg`：关节 ≤0.01°、位置 ≤0.05mm、cfg 字符串一致；
2. `McpChannel.run()` 能真的把机器人摆到目标姿态（`arrived=true`），且
   `abort()` 能把挂尸任务清掉（下一站不出现 `PROG-040`）；
3. `CURPOS.DG` 的**原子性**有结论：静止时用 `rgx kin fk` 从报表里的关节算位姿，
   与报表里的 XYZ 比 —— 差 ≤0.05mm ⇒ 记「同一瞬间」；否则记「非原子，编排层必须连读两次」；
   **两种结论都要写进 `McpChannel` 的 docstring**（现在写的是 `atomic: unverified`）；
4. 落卷：`docs/collab-roboguide-mcp.md` 回执 + mcp 侧 `status.md`，并把 `McpChannel` 的
   "未做运动验证"标记改成实测日期。

**风险**：`unprotect_http_kcl` / `RESET` / `$RMT_MASTER` 都是**控制器全局状态**，
执行期间别的会话不能同时发运动指令（租约就是为这个存在的）。

---

## T-06（✅ hp 侧 12-01 已收）本地模型按 J4 链重拟 —— **预设被数据推翻**

**原预设**（Cindy 侧提出）：`model_*.json` 都是旧几何拟的 ⇒ 跑 `--equiv` 会得到
"模型与实现不同代"的残差。

**实测判决（hp 采集机，2026-12-01）：预设不成立。** 病根在 `forward()` 的**计算**，
不在拟合出的**轴几何参数**里：

| 模型 | 重拟样本 | worst | 旧参数 vs 新参数 | selrate `model_ok` |
|---|---|---|---|---|
| G13X（`model_g13x_1201*.json`） | 全量 196 | 0.022mm / 0.0013° | **1e-5mm 噪声级**（几何同一台） | 旧 156/156、新 156/156 |
| 330L S4（`model_m900ib330l*.json`） | 51 姿 | 0.00014mm / 0.00003° | 仅 `tcp_zero_wpr` 的 W/R 分支表示差 | 旧 49/49、新 49/49 |

⇒ 干净族拟合（J3≠0∧J4≠0∧J5≠0 覆盖不到）从没被 J4 bug 污染；组合姿是用**修复后的
forward** 才第一次进得了 fit。规范版=`*_j4fix.json`（全量样本+适用域块），
旧件保留作历史拟合记录、note 已勘误指向规范版。

**顺带两个真发现**：
1. **同病漏扫**：`equiv.rs::arm_frame_joints`（供 `elbow_angle_deg`/U-D 判据）仍在用旧 J4
   步甩飞腕心 —— J3=30/J4=45 时肘角被挪 **3.06°**（回归测试 `elbow_angle_is_invariant_under_wrist_joints`
   先红后绿）。修复后 U/D 结论**不变**（51/51、48U/3D、留出 13/13），隐患已消。
2. **混装数据污染**：`kin_calib.jsonl` 尾部混入 G13X 行（`sem_arm_down`/`bulk_00042`/
   `sem_tool_zflip`，零位 2445,0,1250）与 KC01-51 的 M4 行（零位 465,0,365）**两台机器人
   同文件** ⇒ 全文件 efit 炸门 2168mm。用纯净 `kin_calib_51poses.jsonl` 即 0.00014mm。
   ⇒ 拟合前先核 `identity.model_name`/零位；混装文件别直接喂 efit。

**Cindy 侧剩余**（若有 280L 76 点 / 330L 1226 点的旧模型）：同法重拟复核一遍；
按本机两台的证据，预期也是"参数不变、补域块"。

---

## T-02（P3，已降级）`pair`/`bulk` 各 5 条原始行 → E1 升 E2

**为什么要**：`decision-queue.md` 的 D-001/D-002 目前是 **E1**（对方的结论 + 我方机制推断）。
域矩形（`per_axis` / `j2_j3`）与 `branch_alias` 判定都需要**真样本**才敢说是"实测口径"。

**要什么**：5 条域内 + 5 条域外（含 `j_deg` + `cfg` + `xyzwpr`），或直接给
`kin_calib/{bulk_g13x_capture,wide_axis_capture,g13x_fit_input}.jsonl` 的拷贝
（对方说在采集机 `D:\roboguide-rust-data\kin_calib\`，本机没有 —— 两台机器不同）。
**12-01 hp 补注**：采集机侧这批数据**在**`g13x_fit_input.jsonl`（196 行，含 bulk/wide），
T-06 已用它跑过 efit/selrate：`out_of_domain_rows=0`、`branch_flip_rows=23`
（selrate 诊断）/40（efit 表示分支行）—— 两个计数器已有真样本读数，待写回 decision-queue。

**怎么算做完**：
1. `rgx kin efit` 用这 10 条跑一遍，域矩形来自真覆盖面而不是"当天那批"；
2. `rgx kin selrate --equiv` 的分账里 `out_of_domain_rows` 与人工标注一致（域内 5 条全 In、域外 5 条全 Out）；
3. `branch_flip_rows` 与对方 `model_ori_ok=156/156` 的结论对齐（预期 0 —— 表示分支行不存在）；
4. 把 `decision-queue.md` 两条的"证据级"从 E1 改成 E2，并写清数据来自哪个文件。

**为什么从 P2 降到 P3**：`ff34751` 之后"490mm=域外"的假设已被推翻（真因是 J4 链），
域外行现在应该是 0 ⇒ 这 10 条样本的价值只剩"用真数据复核两个计数器的读数"，
不再影响任何结论。仍值得做，但排在模型重拟（T-06）之后。

---

## 关联但不在本表

- **口径/门禁类**：`docs/decision-queue.md`（D-001/D-002 已有结论，等实施细节收尾）。
- **减债类**：`docs/python-debt-budget.json`（预算 8513 = 当前值；增量必须同提交改预算）。
- **跨仓接口**：`docs/collab-roboguide-mcp.md`（欠账只剩 T-01）。
