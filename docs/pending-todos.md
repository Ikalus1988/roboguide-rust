# 待办（按优先级）

> 只记「**需要动作**、且现在做不了/没做」的事，每条写清：为什么、卡在谁、怎么算做完。
> 已完成的不在这里（去 `PROGRESS.md` 与 handoff 看）。裁定类问题在 `docs/decision-queue.md`。
> 最后更新：2026-12-02（T-07/T-08/T-09 全收 + 报数带分母约定）

## 优先级总表

| 级 | 编号 | 一句话 | 卡在谁 | 预估 |
|---|---|---|---|---|
| ~~P1~~ | ~~T-01~~ | ~~采集链 `run`/`abort` 动态对拍 + `CURPOS.DG` 原子性~~ | ✅ **12-01/02 已收（四判据全过，见 handoff §五）** | — |
| ~~P2~~ | ~~T-07~~ | ~~330L 复核 J4 修复后等效结构残差 0.104mm 归因~~ | ✅ **12-02 已收：结构等价（差恒定 10mm 工具偏置），非结构性** | — |
| ~~P2~~ | ~~T-06~~ | ~~本地 `model_*.json` 按 J4 链修复重拟~~ | ✅ **hp 侧 12-01 已收**：预设被数据推翻（参数不变、补域块） | — |
| ~~P3~~ | ~~T-08~~ | ~~`branch_flip_rows` 来源~~ | ✅ **12-02 已收：(A) 数据导出分支**（万向锁 W/R 拆分，非阈值；40/196 vs 23/156=分母不同） | — |
| ~~P3~~ | ~~T-09~~ | ~~`efit` 的 `NoZeroPose` 误导性报错~~ | ✅ **12-02 已收**：拆出 `AllCandidatesFailed`，`NoZeroPose` 只剩真缺零位（`dde6688`） | — |
| ~~P3~~ | ~~T-02~~ | ~~域/分支计数换真样本口径~~ | ✅ **hp 侧 12-01 已收**（`out_of_domain_rows=0`、`branch_flip_rows`=23/156（=40/196，分母不同）；E1→E2 已写回 decision-queue） | — |
| P3 | T-03 | 构型字母的 FANUC 语义（U/D、T/B） | 真机手册或真机样本 | — |
| P3 | T-04 | ADR-004 条款③ `rgx fmt syntax-coverage` | 无阻塞，优先级最低 | 1 天 |
| P3 | T-05 | 凸包穿透深度（`ConvexPolyhedron` 近似） | 先评估凹面误差 | 待评估 |

> 并发前提：T-01 要独占控制器（`calib_channel.run()` 会强制取运动租约）；其余**全部离线可做**。
> 规则见 [`docs/agent-sop.md` §3.1/§3.1.1](agent-sop.md) 与 `scripts/rg_lease.py`。

---

## T-01（P1）采集链动态对拍：`run`/`abort` + `CURPOS.DG` 原子性

**为什么是 P1**：跨仓欠账的最后 1 件。不验就切通道层 ＝ 把六个坑重踩一遍。

**现在做到哪**：读半边已验（`McpChannel.readback()` vs COM：关节 1.2e-5°、cfg 一致、`frame_ctx` 反而 mcp 有）；
执行半边只有代码：`run()` 走 mcp 的 `run_kcl`（HTTP KCL），本工位执行类默认被审查，需 `unlock_http_kcl()`。

**卡在哪**：要机器人真的动（同机只有一台活控制器）。

**怎么算做完**（缺一不可）：
1. 同一批姿态（≥5 个，含腕部大角 + J2/J3 组合）过 COM 与 mcp 两通道，逐点比 `j_deg`/`xyzwpr`/`cfg`：
   关节 ≤0.01°、位置 ≤0.05mm、cfg 字符串一致；
2. `McpChannel.run()` 真能把机器人摆到目标（`arrived=true`），`abort()` 不残留（下一站无 `PROG-040`）；
3. `CURPOS.DG` **原子性**有结论：静止时用 `rgx kin fk` 从报表关节算位姿、与报表 XYZ 比，
   差 ≤0.05mm ⇒「同一瞬间」；否则「非原子，编排层必须连读两次」——**两种结论都要写进 docstring**（现在写 `atomic: unverified`）；
4. 落卷：collab 回执 + mcp `status.md`，`McpChannel` 的"未做运动验证"改成实测日期。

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

⇒ 干净族拟合（J3≠0∧J4≠0∧J5≠0 覆盖不到）从没被 J4 bug 污染；组合姿是用**修复后的 forward**
才第一次进得了 fit。规范版 = `*_j4fix.json`（全量样本 + 适用域块）。

**顺带两个真发现**：
1. **同病漏扫**：`equiv.rs::arm_frame_joints`（供 `elbow_angle_deg` / U-D 判据）仍在用旧 J4 步甩飞腕心
   —— J3=30/J4=45 时肘角被挪 **3.06°**（回归 `elbow_angle_is_invariant_under_wrist_joints` 先红后绿）。
   修复后 U/D 结论**不变**（51/51、48U/3D、留出 13/13）。
2. **混装数据污染**：`kin_calib.jsonl` 尾部混入 G13X 行（零位 2445,0,1250）与 KC01-51 的 M4 行
   （零位 465,0,365）**两台机器人同文件** ⇒ 全文件 efit 炸门 2168mm；用纯净 `kin_calib_51poses.jsonl`
   即 0.00014mm。⇒ **拟合前先核 `identity.model_name` / 零位**，混装文件别直接喂 `efit`。

**Cindy 侧核过（为什么本机当时"做不了"）**：`efit` 需要 ①一条零位样本（全轴 |j|<0.1°）
②J2/J3/J5 单轴族。本机样本实测：

| 文件 | 行数 | 零位行 | J2/J3/J5 单轴族 |
|---|---|---|---|
| `bulk280l_all_clean.jsonl` | 76 | **0** | J2 有 4、J3 有 3、**J5 0** |
| `bulk280l_final.jsonl` | 52 | 15 | J2 5、J3 2、**J5 0** |
| `bulk330l_all.jsonl` | 1283 | 21 | **六轴都有** |

⇒ 280L 侧缺零位与 J5 单轴族，**本机确实跑不了**（所以这条本来就该由 hp 收口，不是我这边的活）。

---

## T-07（✅ 12-02 已收）330L 复核 J4 修复：worst 0.104mm 的归因

**背景（Cindy 侧本轮实测）**：J4 链修复（`ff34751`）前，`rgx kin efit --samples bulk330l_all.jsonl`
因 722mm 直接炸；修后同一命令 **worst = 0.104mm / 0.000762°**（门 0.05mm / 0.01°）——
大幅改善但仍过不了门。原二选一：「少数离群点」还是「等效结构在 330L 上本来就不适用」。

**判决（12-02，hp 线机制法；`bulk330l_all.jsonl` 不在本机，改用 def 链当真源自造网格）**：

> **两个都不是——等效结构与 def 链完全等价，只差一个恒定的 10mm 工具系偏置。**
> 「结构不适用」假说**排除**；0.104mm 是**数据侧/拟合侧**的事。

**证据（432 点关节网格，J1×J2×J3×J4×J5×J6 覆盖组合姿）**：

| 量 | 值 |
|---|---|
| def 链 vs 等效模型（`model_g13x_1201_j4fix.json`）位置差 | **恒 10.000mm**（min 9.9999 / p50 10.0000 / max 10.0001） |
| 偏置向量 | 随法兰转，**工具系恒定** `d_tool = (0, 0, 10.0)` |
| 用 `d_tool` 预测各姿态的偏置 vs 实测 | **误差 0.0000mm**（6 个抽检姿态全中） |

⇒ 两套运动学**逐点等价**，唯一差是 `$UTOOL` 的 Z 向 10mm（def 文件 TCP 比拟合 TCP 沿工具 Z 远 10mm）。
⇒ 等效结构在 330L 上**成立**（与 G13X 真数据拟合 worst 0.022mm 一致）；0.104mm 不是结构性的。

**剩余（要 `bulk330l_all.jsonl` 才能分「离群 vs 数据质量」）**：该文件在对方机器。本机已排除结构因，
剩下的归因（离群点 / 采样噪声 / 混装帧）留给有数据的一侧。若对方能给文件，1h 可出分位数表。

**副产物（顺手抓到的两个真问题）**：
1. **`efit` 的 `NoZeroPose` 是误导性报错** —— 除「样本里没零位」外，**两个 WPR 序的拟合都失败**
   时也报同一句（`equiv_fit.rs:627` 的 `best else` 分支）。改报 `FitFailed` 更准。
2. **两个 TCP 族并存**：def 链/G13X = (2435/2445, 0, 1250)；S4/M4_BKTEST = (465, 0, 365)。
   `kin_calib_51poses.jsonl` 与 def 链**不可混拟**（零位都对不上）。

**722mm → 0.104mm 是 J4 修复有效的旁证**（独立证据，已落此处）。

---

## T-02（✅ hp 侧 12-01 已收）域/分支计数换真样本口径 —— E1→E2

**原要什么**：`decision-queue.md` 的 D-001/D-002 曾是 **E1**（对方结论 + 我方机制推断），
曾以为要对方向「另一台机器」再要 `pair`/`bulk` 各 5 条原始行。**该前提有误**：数据就在
本机（采集机）`D:\roboguide-rust-data\kin_calib\g13x_fit_input.jsonl`（196 行，含 bulk/wide），
T-06 重拟时已直接跑出读数，无需对方再送 5+5。

**已收读数（E2，真样本，2026-12-01）**：

| 集 | 样本 | 模型 | `out_of_domain_rows` | `branch_flip_rows` | `model_ok` |
|---|---|---|---|---|---|
| G13X | `g13x_fit_input.jsonl`（196 行 / 156 到位） | `model_g13x_1201_j4fix.json` | **0** | **23**（selrate）/ **40**（efit 表示分支行） | **156/156**（`model_ori_ok=156/156`） |
| 330L S4 | `kin_calib_51poses.jsonl`（51 姿） | T-06 规范版（`*_j4fix.json`） | —（未单列） | **16** | **49/49**（2 行 `arrived:false`） |

**怎么算做完**（对照原四条）：
1. ✅ `rgx kin efit` 已用真样本跑过（T-06：全量 196 进 fit 过门落盘）；
2. ✅ 域分账真样本口径：`out_of_domain_rows=0` —— J4 修复后**没有域外行**，
   原「域内 5 全 In / 域外 5 全 Out」的人工对照口径作废；
3. ✅ `branch_flip_rows` 已有真读数 = **23/156（到位）/ 40/196（全量）**（不是原预期的 0；两数同计数器不同分母）——
   「预期 0 / 表示分支行不存在」被读数推翻，计数器定位为**诊断**（与 D-001 改判一致）；
4. ✅ `decision-queue.md` 两条证据级已升 **E2** 并写明数据文件（D-001/D-002 节首证据落卷）。

**为什么曾从 P2 降到 P3**：`ff34751` 之后"490mm=域外"的假设已被推翻（真因是 J4 链），
样本价值只剩复核计数器读数 —— 复核已完成，本条收口。

---

## T-08（✅ 12-02 已收）`branch_flip_rows=70` 的来源 —— **(A) 数据导出分支**

**判决：数据导出的万向锁表示分支，不是检测器阈值。**

**决定性证据**（42 个真样本集上的全部标记行 + def 链本地复现）：
每个标记行都精确落在 **|P|=90°**（WPR 万向锁奇异点，表示不唯一），且每个标记都是
**矩阵等价**的表示差——**导出把合成偏航写进 R（W=0），我们的规范化写进 W（R=0）**。
标记行的 WPR 分量差 ∈ [30°, 180°]，非标记行 ≤0.002°，**差 4 个数量级** ⇒ 任何阈值
（mat_tol 0.001–1°、comp_tol 0.01–29°）都给出**完全相同**的计数 ⇒ (B) 排除。
反证：同样在 |P|=90 但拆分与规范一致的行（bulk_00009 / sem_arm_up / sem_tool_zflip）
**不被标记** ⇒ 不是归一化边界伪影。

**判据谓词**：`pose.rs::is_wpr_branch_alias` = `rotation_angle_deg ≤ mat_tol(0.01°)`
**且** `wpr_component_gap_deg > comp_tol(1.0°)`（双条件，12-01 起）。

**两个家族**（同一现象）：`std_flip` (W+180, 180−P, R+180) 与 `gimbal_WR_split`
（W+R=c 的单参数退化）。标记行 `model_ori_err_deg` ≤ 2.3e-5°。

### efit 40 vs selrate 23 —— **不是工具打架，是分母不同**（已实测复核）

| 跑法 | branch_flip | 分母 |
|---|---|---|
| `efit` | **40** | 196（`load_samples` **不滤 arrived**） |
| `selrate --model-only` | **40** | 196（与 efit **同一行集**，对称差为空） |
| `selrate --model-only --require-arrived` | **23** | 156（到位行） |

23（到位）+ 17（未到位行里的翻转）= 40。**两个数都对**。
⇒ 引用时**必须带分母**：与 `model_ok=156/156` 对齐就引 **23/156**；数据质量总量引 **40/196**。
**已落地**：efit/selrate 输出现在都打印「计数/分母」；docs 里 6 处「23/40」误导表述已改。

### 建议处置（T-08 三条）

1. **阈值不改** —— 诊断计数器按设计工作；按 D-001 它**不许**被拿来把真误差归一掉。
2. **已知坑已记**（本文即真源）：`branch_flip_rows` = P=±90 万向锁处导出拆分与规范不一致的行；
   矩阵等价、不是误差；计数 ≈ 万向锁且合成偏航≠0 的行数（G13X 40/196、51 姿 16、def 链 70/1226）。
3. **报数约定已改**：计数器带分母。

**逐行核验（12-02 hp 自跑先行）**：本地两套真数据**全部落万向锁两族、零个 "other"**：
- G13X 196 行：`std_flip` 21 + `gimbal_WR_split(P=-90)` 18 + `(P=+90)` 1 = **40/40**
- 330L 51 姿：`std_flip` 10 + `gimbal_WR_split(P=-90)` 6 = **16/16**
⇒ 与判定同源、独立复跑吻合。**def 链 70** 的 1226 点文件在对方机器，仍是机制推断
（本地导出风格合成样本已复现同形状）——**独立复核待白班对方跑同一脚本**。
复现：`PYTHONIOENCODING=utf-8 python scripts/t08_branch_analysis.py <samples> <selrate.json> --rgx target/release/rgx.exe --model <model.json>`。

**复现**：`scripts/t08_branch_analysis.py`（已入库）+ 上文 selrate/efit 命令。

---

## T-02（P3，已降级）`pair`/`bulk` 各 5 条原始行

J4 修复后"490mm＝域外"的假设已被推翻（真因是 J4 链），域外行应为 0 ⇒ 这 10 条只剩"用真数据复核两个计数器"的价值。
**判据**：域内 5 全 `In`、域外 5 全 `Out`；`branch_flip_rows` 与 `model_ori_ok=156/156` 对齐（预期 0）。

**12-01 hp 补注**：采集机侧这批数据**在**`g13x_fit_input.jsonl`（196 行，含 bulk/wide），
T-06 已用它跑过 efit/selrate：`out_of_domain_rows=0`、`branch_flip_rows=23`（selrate 诊断）
/ 40（efit 表示分支行）—— 两个计数器已有真样本读数，待写回 `decision-queue`。

---

## T-10（P2，12-02 夜登记）BULK00006/013 新世代 `.pc` 注册 —— **卡控制器，转白班**

**目标**：让 UD1 里 4 位序号的新世代姿态 `.pc`（`bulk_00006_0109.pc` 等）在控制器上可 `RUN`。

**已查明的事实（12-02 夜，自上而下）**：
1. **`COPY` 不注册程序** —— `COPY UD1:x.pc MD: OVERWRITE`（下划线名）与
   `COPY UD1:x.pc MD:REGNAME.PC`（注册名形态）都成功，但 `Programs.Count` 恒 **286** 不变。
   ⇒「COPY 即注册」的假说排除。
2. **KCL `LOAD` 不是合法动词** —— `Undefined parse syntax error`（4 种形态都试过）。
3. **FRRobot COM 有 `Controller.Load`**，doc="Loads a file from a controller device into memory"。
   签名=`Load(<device>:<file>, <int>)`：
   - `Load('UD1:', 0)` → **`File not found`**（签名对了，在找文件）
   - `Load('MD:', 0)` → **`Call timed out`** ⇒ **这一次把 COM 会话打坏**
4. **二进制内部名**：`axis_j4_p90_0070.pc` 头部印着 `AXISÿJ4P90070` ⇒ 内部名
   **`AXISJ4P90070`**（= 首 9 + 尾 3，不是 `[:12]` 截断）。bulk 件同理应为
   `BULK00006109` / `BULK00013116`。老程序注册表里是 `BULK00000103`…（同一形态）。
5. **当前阻塞（具体原因）**：COM `ConnectEx` 报 `All Robot Object connection attempts failed`，
   而进程全活着（RGCore / FRVIRT~1 / frrobot×2）= **假活**。logfile 尾部实锤：
   ```
   SMON(main)> copy frs:orderfil.dat virt:	mpback\=>…
   SMON(main)> copy mdb:*.* virt:	mpback\=>…
   ```
   控制器正做 **FRVRC 备份写盘**（会改写 fromimg），外加 `[PMON] Connecting/Disconnecting`
   风暴（memory 里的死亡钟签名）⇒ COM 挂在备份窗口里。

**为什么今晚不硬试**：备份写盘期 + PMON 风暴是「敲后短暂中毒→恢复窗 30-90s」的模型，
持续敲只会延长；`Load('MD:', 0)` 的超时已经证明硬敲会**打坏 COM 会话**。
按「登记具体阻塞原因转白班、不做破坏性绕法」收手。

**12-02 夜「一次尝试」结果（按约定封顶，不重试）**：
- 前置诊断修正：`fromimg.bin`/`cmosimg.bin` mtime 停在引导时刻（22:02）⇒ **镜像没在被写**，
  铁律一不受威胁；`TmpBack/` 只有 `ORDERFIL.DAT` ⇒ 备份中断在第一件，是**楔死**不是忙。
- 重启 G13X 后 COM 恢复（`boot=True`，但 `elapsed=0.0` 仍是已知假阳性签名）。
- 发 `Load('UD1:bulk_00006_0109.pc', 0)` 与 `Load('UD1:bulk_00013_0116.pc', 0)`：
  **返回 `None`、无异常、0.0s**；`Programs.Count` 恒 **286**（delta 0）；
  `Programs.Item('BULK00006109'/'BULK00013116')` 全 miss。
- ⇒ **第二参 `<int>` 的语义仍不明**（`Load('UD1:', 0)`→`File not found` 证明它在看路径；
  但 `Load('<file>', 0)` 静默 no-op）。**不再试 `Load('MD:', 0)`**（已证会打坏 COM 会话）。
- 脚本=`scripts/t10_try_register.py`（可复跑，但**约定不重试**，要改参数需先弄清形参语义）。

**白班怎么接着做（按代价从小到大）**：
1. **等恢复窗**：SMON 备份写完（logfile 不再刷 `copy mdb:*.*`）后重连，
   用 `Load('UD1:bulk_00006_0109.pc', 0)` 逐个 LOAD，验 `Programs.Count` 增量 + `Programs.Item` 命中。
2. **若 `Load` 的文件规格仍对不上**：反查 FRRobot 类型库的 `IRobot.Load` 形参
   （`Load('UD1:', 0)` 已证第二参是 int，第一参是 device:file 串）。
3. **兜底=引导期注册**：把新件先 COPY 到 MD: 再**重启工位**（沙箱口径「坏了重建」），
   让控制器在 boot 扫 MD: 时注册——老程序很可能就是这么进的注册表
   （boot 时已在 MD: ⇒ Count 286 里那些）。**注意**：重启前确认 SMON 备份已停，
   否则会打断写盘（`fromimg` 配对铁律，见 11-29 三件套）。
4. **若 3 也不行**：登记「KAREL .pc 注册链路在本 VRC 版本不可用」，改为**按需生成+即时 COPY+COM 直 Run**
   绕过注册表（`Programs.Item` 不可用时改 KCL `RUN <注册名>`——需先确认注册名可被 RUN 解析）。

**顺带结论（可复用）**：`.pc` 内部注册名 = 文件名去下划线后**首 9 + 尾 3**（不是 `[:12]`）。
`_tp_registered_name`/`tp_name` 的 `[:12]` 是**回退**规则，对已存在程序必错（见 T-01 教训）。

---

## T-03 / T-04 / T-05

- **T-03 构型字母真机语义**：`U/D`、`T/B` 的反类样本来自虚拟控制器，不是真机手册口径。要真机手册或真机样本。
- **T-04 ADR-004 ③** `rgx fmt syntax-coverage`（RUKUS 45 条运动选项当尺子）：判据已过门（G1.1 零丢失），补它不改变任何门禁结论。
- **T-05 凸包穿透深度** → ✅ **12-02 已评估（第一问收口）**：
  **ACCEPTABLE ONLY FOR NARROW USE** —— 凸包穿透深度**只**能当「标注清楚的、
  仅报告用的上界」（且必须在真网格二值判定已说「碰撞」之后才报）；
  **不许**进门禁、PASS/FAIL、或定量严重度/安全裕度。
  **决定性事实**：①**深度根本不是门** —— G2.1 纯二值「碰撞判对」，
  `acceptance-gates.md`/`error-bands.md` **零处**提穿透/深度（已 grep 复核）；
  ADR-004① 明确「自研给判据，parry 给连续量」。②**真实连杆网格不存在** ——
  `robot_lib/` 只有 `M-900iB_330L-3d.def`（CAD 摆放，无几何）；现有碰撞夹具全是
  合成凸体（盒/圆柱），20/20 套件对凹度**零证据**。③**误差单向**：mesh ⊆ hull ⇒
  MTD(hull) ≥ MTD(mesh)，且会**凭空造出**穿透（障碍物合法地待在凹腔里，如叉形耳之间）。
  ④量级：凹腔深 ~10-50mm（浅槽）到数百 mm（叉/轭），是 1mm gap 容差的 **10^1–10^3 倍**。
  **处置**：G2.1 路径**不动**（真网格二值判定，已是 ADR-004 规则）；
  若要做深度，三硬条件=真网格二值命中后才算、输出标「凸包上界」、绝不进门禁/validate_chunk；
  若将来要定量（VLA lookahead 排序）⇒ 回退 **V-HACD 逐连杆凸分解**。
  **今天最便宜且可能最对**：保持 `OverlappingNoDepth`，**关闭 T-05**——
  「没有门也没有消费者需要穿透深度」，诚实的「深度不可用」比错的数字好。
  ⚠ 不确定性：真实连杆凹度**未测量**（网格不存在），10-50mm/数百 mm 是
  六轴机器人连杆结构的**域推断**，不是实测数据。

---

## 已知缺陷（不在计划内，别拿它当待办）

- `docs/handoff-2026-11-25.md`：整篇 CRLF（`.gitattributes` 声明 `eol=lf`）+ 一处 `D:` + CR 的路径断裂。
  任何编辑都会产生 297 行纯行尾噪音 ⇒ **明确不动**（修也是行内字节替换，不重排）。
