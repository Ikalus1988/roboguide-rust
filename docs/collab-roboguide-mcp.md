# rgx ⇄ roboguide-mcp 交接面（跨仓互通）

> 两边共用的**单一事实源在本文**（rgx 侧）。`roboguide-mcp` 侧对应
> `docs/collab-protocol.md` §六的会师回执区。
> 每次跨仓交付后按 §四 的模板补一行；结论带三要素（日期 + 证据级 + 改判道）。

## 一、边界（ADR-001，不是建议）

| 谁 | 管什么 |
|---|---|
| **roboguide-mcp** | 一切**在线**动作：让控制器/虚拟机器人真的动起来、编译 `.tp`、读 `$PR`/`$MNUFRAME`、采 Profiler/L10 遥测、KCL/COM 通道 |
| **rgx** | 一切**离线、确定性、毫秒级**动作：`.ls`/`.tp`/`.sv` 解析、FK/IK、碰撞、轨迹插补、差分对拍、节拍估算 |

⇒ 判据：**能不能在离线机上重跑**（ADR-005 也是按这条分类的）。

## 二、边界上的三件事（2026-12-01 两轮复核后订正）

> ⚠ **本节标题原写「rgx 侧已就绪，等 mcp 侧的能力」——那是误判。**
> 逐条实测后：#1（`$PR[n]`）与 #3（帧表）的缺口**都在本仓**（消费代码各 0 行），
> 两轮都已由 rgx 侧自己收完；**只剩 #2（采集链搬迁）真的等 mcp**。

### 1. `J PR[n]` 的取值 —— ✅ **已闭合（2026-12-01，rgx 侧自己收的）**

- **症状**：`PICK_MP01F.LS`（M-900iB/280L，`FE001R01_MX11_PICK`）的 `/MN` 第 16 行是
  `J PR[10:PICK_MP01] 100% FINE`。位置寄存器的值在控制器（`$PR[10]`），`.ls` 里没有数字。
- **原先的判断（错）**：「需要 mcp 给一个已解码的结构化返回值，rgx 侧已就绪只等它」。
  2026-12-01 逐条实测：

| 原说法 | 实测 |
|---|---|
| 「mcp 只给 KCL 原文，缺已解码形态」 | ❌ 本仓 `rg_rpc.read_reg(n,'PR')` 返回的就是可解析的 `.va` 块（`Group/Config` + 分量行） |
| 「rgx 侧已就绪」 | ❌ rgx 侧**消费 PR 的代码是 0 行**（`grep -r posreg crates/` = 0）：`moves_from_ls` 见到 `reg` 直接跳过，**从来没有输入入口** |

- **正解（已落地，rgx `d1d33ef`）**：rgx 侧自建收端 —— `rgx-fmt::va` 把 `.va` 文本
  （控制器 `read_reg` 原样回读）转成 `PrTable`，`rgx check --pr-table <file>` 把它接进
  运动链 ⇒ `J PR[n]` 与 `P[n]` **完全等价**。**本仓不需要改任何一行**：
  把 `read_reg(n,'PR')` 的输出重定向进一个文件就够了。
- **本仓可选的（不是阻塞项）**：若想更省事，`read_reg` 可以顺带把多行 `.va` 块
  压成一行或直接落文件；不压也能用（rgx 两种形态都吃）。
- **验收判据（仍在采集机上待验）**：`rgx check ... --pr-table <真值>` 的 `unresolved`
  从 2 条降到 1 条（只剩 `P[6]` 真不可达）、`reach.points` 覆盖 14 条。
  ⚠ **本机没有真 PR 值**：2026-12-01 实读本机 15 个工位，`$POSREG[1,n]`（n=1..20）
  全是 `'' Uninitialized` ⇒ 端到端只验到合成夹具，真值落卷待采集机。

### 2. 采集链的搬迁（ADR-005 的已知违例，**尚未迁**）

- `kin_calib_sample.py`（1743 行）是 G3.1①② 数据的唯一真源，**当前自己在 rgx 侧连 COM**
  （违反 ADR-001）。2026-12-01 已把全仓 **59 处 COM 调用点收口到 1 处**
  （`scripts/rgx_com.py`），但**能力仍在 rgx 侧**。
- **为什么没迁**：`roboguide-mcp` 现有工具面有 `get_position` / `run_program` / `read_var` /
  `read_cf`，但**没有**「批量摆姿 + 到位回读 + 续跑」这套编排；而 `kin_calib_sample.py` 内含
  G13X 实测出来的**六个坑**（静止后取值 / 回零位容差 / 限位跳过 / 续跑 / 机型身份读
  `$FEATURE` / cfg 带三段 turn），每条都对应一个真 bug 的修复 ⇒ 整文件迁移会把六个坑重踩。
- **✅ 2026-12-01 已逐条查完**，报告在 rgx 仓
  [`docs/six-pitfalls-coverage.md`](six-pitfalls-coverage.md)。结论摘要：

  | 坑 | 本仓覆盖 | 归属 |
  |---|---|---|
  | 1a 一次读里关节/笛卡尔分两次取 | ❌ `get_position` 内部**12 次独立读** | 通道缺口（编排层可兜住） |
  | 1b 程序跑完 ≠ 机器人到了 | ❌ 不校验位姿（`run_program` 只状态/握手） | 编排层 |
  | 2 回零位容差 | ❌ 无此概念 | 编排层 |
  | 3 限位跳过（MOTN-017 确定性） | 🟡 `read_alarms` 读得到（带 DPREAD 文案），不判该不该重试 | 编排层 |
  | 4 续跑 | ❌ 无作业/断点抽象 | 编排层 |
  | 5 机型身份 | 🟡 `robot_info` 同源读 `$FEATURE` 但**当选项计数用、不解析机型**；`connect` 不校验工位身份 | **双方共有** |
  | 6 cfg 三段 turn | ❌ **通道读不到 cfg**（`$MOR_GRP[1].$CURRENT_CFG`/`$SCR_GRP[1].$CFG`/`$MOR_GRP[1].$CFG` 全 `0x100007`，实测） | 通道缺口 |

  ⇒ **本仓可选的补强（不阻塞搬迁）**：
  ① `robot_info` 把 `$FEATURE` 解析成机型 + `connect` 校验工位 pid（坑 5）；
  ② 给一个能读出 cfg 的位置接口（坑 6；或搬迁后这一项继续走 COM）。

  ⚠ **搬迁本身不减少这六个坑的代码** —— 4 条编排纪律搬不搬都要留在 rgx 侧。
  搬迁前该先做的是**把 `kin_calib_sample.py` 切成"通道层 / 编排层"**
  （现在两层混着：`rgx_com.connect()` 只收了 COM 入口，`readback`/静止判定还贴在 COM 对象上）。

#### 2.1 **改判（2026-12-01 晚，mcp 侧已落地）**：坑 5 补完、坑 6 **不是通道缺口**

> 上面那张表是**当时状态**的准确记录；本节按「改判是常规动作」订正两条。
> mcp 落地提交 `a4d0a62`（已推 main），真源同步更新在其
> `docs/collab-protocol.md` §四·六「2026-12-01 晚：坑 5 / 坑 6 两条改判」。

| 坑 | 原判 | **改判后** | 证据 |
|---|---|---|---|
| 5 机型身份 | 🟡 读得到但不解析、不校验 | ✅ **mcp 半边补完**：`robot_identity(expect_model=…)` + `connect()` 自带机型行；`$FEATURE` 正则解析 + `.frw` 交叉 + `services.txt` pid 存活对账 | E2：`RGX330L_HT01` 控制器自报 `M-900iB/330L`、`.frw` 写 `M-900iB/280L` ⇒ 报「元数据过期，以控制器为准，两边都记」 |
| 6 cfg 三段 turn | ❌ **通道硬缺口** | ✅ **不是通道缺口，是 RPC 缺口**：`/MD/CURPOS.DG` 一次给 6 关节 + `Frame#/Tool#` + **`CFG: F U T, 0, 0, 0`** + 用户系/世界系 XYZWPR | E2：8 个 RPC 候选变量仍全 `0x100007`（复核成立），但报表拿得到；mcp `get_pose()` 已吃它 |

**跨仓接口口径（搬迁时照这个切）**：

| 要的数 | 走哪条 | 为什么 |
|---|---|---|
| 关节角（FK/残差输入） | **RPC** `$MOR_GRP[1].$CURRENT_ANG[n]` | 高精度（~1e-6）。**单位实测是弧度**（`-.695339` ↔ 报表 `-39.84`），mcp 侧靠两路对账判单位，不写死 |
| cfg（三段 turn）+ 坐标系号 | **`/MD/CURPOS.DG`** | 两位小数（0.01° ≈ 0.37mm 臂展误差）⇒ **不能当 FK 输入**，但 cfg 与 `Frame#/Tool#` 只有它有 |
| 直角坐标 | CURPOS.DG（2 位小数）/ COM `Formats(2)`（本仓现用） | 精度需求按用途分 |

**静态双通道对拍（同一静止姿态，2026-12-01）**：

| 项 | COM（本仓现用） | mcp `/MD/CURPOS.DG` | 差 |
|---|---|---|---|
| J2 / J5 | −39.84000165° / 57.15999876° | −39.84° / 57.16° | **1.7e-6°** |
| 用户系 X/Y/Z | 1643.31848 / 0 / 1224.67725 | 1643.32 / 0 / 1224.68 | ≤0.005mm（报表 2 位小数） |
| cfg | `F U T, 0, 0, 0` | `F U T, 0, 0, 0` | **字符串一致** |
| R | −179.99998° | 180.00° | 360°（等价表示） |

⇒ **通道可用**。剩下没验的只有「报表是不是同一瞬间的快照」（原子性）与 `run/abort`
在 mcp 侧的行为 —— 两者都要机器人真的动，因此仍待采集时段。

- **验收判据**：`grep -c 'Dispatch("FRRobot' scripts/*.py` 从 1 变成 0。

### 3. `$MNUFRAME`/`$MNUTOOL` 帧数据 —— ✅ **已闭合（2026-12-01，rgx 侧自己收的）**

- **症状**：`.ls` 里位置记录带 `UF:0, UT:1` 时，rgx 原先按**原始 XYZWPR** 采样、
  只打一句「未应用用户/工具帧」。
- **原先的判断（不完整）**：「需要 mcp 侧导出帧矩阵」。实测同 §二.1：
  rgx 侧消费帧表的代码是 **0 行**、输入入口 **0 个** ⇒ 缺的仍是本仓这半边。
- **正解（已落地，rgx `c410015`）**：`rgx check --frames <file>`。
  **本仓只需把 `read_var('$MNUFRAME[1,n]')` / `$MNUTOOL[1,n]` 的输出重定向进文件**：
  ```text
  $MNUFRAME[1]  X: 0.000 Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
  $MNUTOOL[1]   X: 10.000 Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
  ```
  （也吃 JSON：`{"user":{"1":[x,y,z,w,p,r]}, "tool":{"1":[...]}}`）**无需改 mcp 代码**。
- ⚠ **语义是控制器 A/B 实测出来的**，本仓若要复用实现请照抄结论：
  **`位姿_用户系 = UF⁻¹ ∘ 位姿_基座系`**，且 **`.va` 块里 `W:`/`R:` 的前缀名与轴序相反**
  （`W:` 喂 `Rx`、`R:` 喂 `Rz`）。详见 rgx 的 `crates/rgx-cli/src/frames.rs` 模块文档
  与实测表（`X:100`/`W:90`/`P:90`/`R:90` 四组）。
- **验收判据**：`PICK_MP01F.LS` 的 `notes` 从「未应用用户/工具帧」变成
  「已按 --frames 表换算到基座系」。
- ⚠ **本机帧值全 0**（15 个工位的 `$MNUFRAME`/`$MNUTOOL` 全零）⇒ 非零帧的真值落卷待采集机。

## 三、rgx 侧已经交付、mcp 侧可以直接用的东西

| 能力 | 入口 | 说明 |
|---|---|---|
| **`.ls` 体检（离线）** | `rgx check <prog.ls> --model <def>` | 可达性 + 限位 + 碰撞；`verdict` = `PASS`/`FAIL`/`INCOMPLETE`；`unresolved` 逐条列 |
| 轨迹采样 | `rgx plan` / `rgx kin traj` | CNT 默认 `reject`（不猜混合几何） |
| FK/IK | `rgx kin fk` / `rgx kin ik` | IK 不可达会带「最好残差」当证据 |
| 选解一致率 | `rgx kin selrate` | **门禁口径 = 等价类**（`rate_equiv` / `pass`），严格口径单列（`rate` / `pass_strict`） |
| **构型约定拟合** | `rgx kin cfit`（2026-12-01 新） | 原 `scripts/config_fit.py` 已下沉；产出的 JSON 就是 `ConfigConvention` |
| 多机型泛化门 | `scripts/def_coverage_gate.sh` | 156 个 `*-3d.def` 全扫；当前 **114 通过 / 0 未归类失败** |
| MCP 服务 | `rgx mcp`（stdio JSON-RPC） | 7 个工具；`sample_program` 现在也带 `unresolved` |
| **等效模型反解** | `rgx kin efit`（2026-12-01 新） | 原 `scripts/fit_equiv_model.py` 已下沉；**复用 `equiv::forward` 算残差**（此前拟合与门禁是两份几何） |
| **对拍姿态生成** | `rgx gen poses`（2026-12-01 新） | 原 `scripts/gen_bulk_poses.py` 已下沉；含实测采样域过滤（肘角 [3°,129°]、臂展包络） |
| **奇异面分类** | `rgx kin ik` 的失败输出 | 报 `wrist_pole_j5_zero/pi`、`elbow_extended/folded` + 处方（放开哪个 DOF） |
| **parry3d 可选后端** | `--features parry-backend` | 只补「分离时连续最小距离」；**TriMesh×TriMesh 拿不到穿透深度**（单列 `OverlappingNoDepth`） |
| **PR 表入口**（2026-12-01 新） | `rgx check --pr-table <file>` | `.va` 文本或 JSON；`J PR[n]` 从此与 `P[n]` 等价。本仓把 `read_reg(n,'PR')` 输出重定向进文件即可，**不需要改 mcp 代码** |
| **帧表入口**（2026-12-01 新） | `rgx check --frames <file>` | `$MNUFRAME`/`$MNUTOOL` 回读原文或 JSON；非零 UF/UT 换算到基座系。缺表**不当零帧**，逐条点名 |

## 四、回执模板（每次跨仓交付后补一行）

```
- **[YYYY-MM-DD 会师]** ①收了：<对方提交/结论>；②代改：<我改了什么、为什么>；
  ③还欠：<我方未交付项>；④口径变更：<改判，带三要素>
```

## 五、回执记录


- **2026-12-01（rgx → mcp，T-02 证据级写回 E1→E2，本侧收口）**：
  ①**收了**：无新增。
  ②**代改**：无（本仓只动文档）。
  ③**还欠**：仍 1 件（T-01 采集链动态对拍）。**T-02 不再要你们送 5+5 原始行** ——
  采集机侧（hp 线）已用真样本跑出两个计数器读数，T-02 的实质在本侧收口；
  若要独立复现仍可自跑（命令见下），那不是欠账。
  ④**口径变更 + 证据落卷（E2，真样本）**：

  | 集 | 样本 | `out_of_domain_rows` | `branch_flip_rows` | `model_ok` |
  |---|---|---|---|---|
  | G13X | `g13x_fit_input.jsonl`（196 行 / 156 到位） | **0** | **23**（selrate）/ **40**（efit 表示分支行） | **156/156**（`model_ori_ok=156/156`） |
  | 330L S4 | `kin_calib_51poses.jsonl`（51 姿） | —（未单列） | **16** | **49/49**（2 行 `arrived:false`） |

  **可复现命令**（数据与模型都在 `D:\roboguide-rust-data\kin_calib\`）：
  ```
  rgx kin efit --samples D:\roboguide-rust-data\kin_calib\g13x_fit_input.jsonl --out D:\roboguide-rust-data\kin_calib\model_g13x_1201_j4fix.json
  rgx kin selrate --samples D:\roboguide-rust-data\kin_calib\g13x_fit_input.jsonl --equiv D:\roboguide-rust-data\kin_calib\model_g13x_1201_j4fix.json --model-only --require-arrived --json
  ```
  ⚠ E2 只背书**计数器读数**；D-001「表示分支」/ D-002「适用域外」两条原建议口径仍被
  `6f27762` / `ff34751` 推翻（选择伪影 / J4 链 bug）。且「`branch_flip_rows` 预期 0 /
  数据里没有表示分支行」也被这批读数推翻（23/156 或 40/196 ≠ 0）。详见
  [`docs/decision-queue.md`](decision-queue.md) 各节 ⚠ 与证据落卷。

- **2026-12-01 深夜（rgx → mcp，T-01 动态对拍**收口** ⇒ 边界接口的**最后 1 件**闭合）**：
  ①**收了**：无新增提交；rgx 侧把 **T-01** 做完并落卷（判据脚本
  `scripts/t01_channel_dynamic.py`，报告落 `D:/roboguide-rust-data/kin_calib/t01_report.json`）。
  ②**代改**：**mcp 仓 `server.py` 的 `get_pose` docstring**（记原子性实测判决）+
  **`docs/status.md` 新增 `F104`** + **`docs/collab-protocol.md` §四·六 回执**
  （mcp 仓提交 `8de3c2e`）。**代码逻辑一行没动** —— `atomic` 字段仍报 `unverified`
  （**故意保守**：原子性逐工位/逐机型，不该由 mcp 工具替所有工位背书）。
  ③**还欠**：**无**（§四·六 那条边界接口已闭合）。
  ④**口径变更（三要素）**：

  | 项 | 原口径 | 改判 | 证据级 |
  |---|---|---|---|
  | `CURPOS.DG` 原子性 | 未定，不要假定 | **RGX330L_HT01 上 = 原子**（worst **0.0047mm** ≤ 0.05mm） | E2 实测（rgx T-01） |
  | 坑 1b「程序跑完 ≠ 机器人到了」 | 通道缺口 | **本工位不成立**（6/6 站到位，关节回读逐轴 ≤0.005°） | E2 实测 |
  | 「每站停在 PAUSED ⇒ 下一站 PROG-040」 | 采集链既定前提 | **本工位不成立**（真实格式 `N NAME status = ABORTED`，**无 `PAUSED` 字样**） | E2 实测 |

  **硬数**：6 站（回零位 / J3 单轴 / J5=90° / J4=171.91 ∧ J2∧J3 / J2=60.05 ∧ J3=−43.08 /
  J4=−124.88 ∧ J2=45.93）**全部到位**；COM vs mcp 逐点比：**关节差 ≤2.7e-4°**、
  **位置差 ≤0.0049mm**、`cfg` **全一致**；释放 6/6 干净。

  **给 mcp 侧的一条教训**（本轮实地踩到）：跨进程工具的「失败」与「没生效」在**读侧看不出来**
  —— `unprotect_http_kcl` 报错 ⇒ 执行类没解锁 ⇒ 机器人**根本没动**，
  而两通道读侧对比**仍然全绿**（读的是同一个没动的姿态）⇒ **一份漂亮的假绿**。
  ⇒ **调用方必须独立复核状态**（rgx 侧现在直接读 `[HTTPKCL] CMDS[]` 复核审查表 +
  **首站没到位就立即停**）。


- **2026-12-01（rgx → mcp，租约**落地为闸门** + 实测「抢不到 RGCore」）**：
  ①**收了**：无新增。
  ②**代改**：无（本仓只动 `calib_channel.py` / 文档 / CI）。
  ③**欠账**：仍 1 件（T-01 动态对拍，要采集时段）。
  ④**并发规则已从"约定"变成"闸门"**，并已实测：

  | 实验（本机，E2） | 结果 |
  |---|---|
  | 两个会话**同时读**（COM + mcp 并行线程，同一姿态） | 都成功；关节差 **1.2e-5°**、cfg 一致 ⇒ 读可并行 |
  | 伪造他人 `motion` 租约后跑 `ComChannel.run()` | `LeaseDenied`，且 **`win32com` 全程未被导入** ⇒ 连 COM 连接都没建 |
  | 第二会话 `rg_lease take` | **拒绝**（rc=1）；`status` 报 `held` |
  | 清理后 `status` | 空闲（rc=0） |

  **落地位置**：`calib_channel.run()/abort()`（COM 与 mcp 两个实现）先 `ensure_motion_lease()`；
  `preflight` ⑪ 每次开工/收尾打印租约状态（空闲/被占/无法判定 三态）；
  CI 跑 `scripts/test_channel_lease.py`（8 条；把闸门换成 no-op ⇒ **5 条立刻红**）。

  **对你们的实际影响**：**不需要改任何调用方式** —— 你们那台机上租约文件不存在 ⇒ 自动认领；
  唯一的例外是"两个会话共用同一台控制器"（远端连过来或同机双会话）时，
  第二个会话会在 `run()` 第一行被拒。**发 `unprotect_http_kcl` 前务必先 `rg_lease status`**：
  它清的是控制器全局 `[HTTPKCL] CMDS`，别人的执行类命令行为会跟着变。

- **2026-12-01（rgx → mcp，收 `ff34751` 改判二 + 待办重排）**：
  ①**收了**：`ff34751`（J4 链根因）—— **接受**，并已按它的 A/B 改掉我的结论：
  490mm **不是**适用域外，是 `forward()` 的 J4 步把 J5 转轴中心甩飞（`J3≠0∧J4≠0∧J5≠0` 时最多
  490.6mm、姿态仍全对）。修后 worst **490.575 → 0.022mm**、超差行 **49 → 0**、全量 196 过门落盘。
  ②**代改**：无（本仓只动文档与脚本）。
  ③**待办重排**（[`docs/pending-todos.md`](pending-todos.md)）：

  | 级 | 编号 | 内容 | 卡在谁 |
  |---|---|---|---|
  | **P1** | T-01 | 采集链 `run`/`abort` 动态对拍 + `CURPOS.DG` 原子性 | 要采集时段（同机独占）|
  | **P2** | T-06 | **本地 `model_*.json` 按新 J4 重拟** —— 旧模型是旧几何拟的，继续用会像新 bug | 本机可做（76 点 280L）；G13X 侧等你们重拟 |
  | P3 | T-02 | `pair`/`bulk` 各 5 条原始行（**已降级**：J4 修复后域外=0，只剩计数器复核）| 你们（采集机数据）→ **12-01 已由采集机侧收，不再欠** |

  ④**口径变更**：
  - 我方 `Domain` 机制**保留但改定位**：它是**分账工具**（"这批点是否超出样本覆盖"），
    不再是 490mm 的解释；`branch_alias` 仍是**诊断计数**；
  - **提醒（对你们有用）**：`D:\roboguide-rust-data\kin_calib\model_*.json` 如果还是旧 forward
    拟的，喂进新的 `selrate --equiv` 会出现"模型与实现不同代"的残差 —— 先重拟再比。

  **合流后本机复核**：G3.1① **1226/1226**、G3.1② **32/32**、工作区 **327 passed**、fmt/clippy 绿。

- **2026-12-01（rgx → mcp，两条口子进待办 + 并发规则）**：
  ①**收了**：`gen poses --limits`（**实际落地 `22aff69`**；对方回执写的 `b488b82` 是本仓不存在的预告哈希，按新纪律核过）(「`J2/J3 包络，口径标「限位/可达」）—— 已按裁决表
  与模型域分列消费，我们这边不再欠这一项。
  ②**代改**：无。
  ③**还欠 2 条，已按优先级写进 [`docs/pending-todos.md`](pending-todos.md)**：

  | 级 | 编号 | 内容 | 卡在谁 | 怎么算做完 |
  |---|---|---|---|---|
  | **P1** | T-01 | 采集链 `run`/`abort` **动态对拍** + `CURPOS.DG` 原子性 | **要采集时段**（同机控制器独占） | 同一批 ≥5 姿态过两通道：关节 ≤0.01°、位置 ≤0.05mm、cfg 一致；`run` 能真到位、`abort` 不残留；原子性用 FK 自洽出结论并写进 docstring |
  | **P2** | T-02 | `pair`/`bulk` 各 **5 条原始行**（E1→E2） | **hp 线**（采集机数据，本机没有）→ **12-01 勘误：数据就在采集机本机，已跑出读数收口** | `efit` 用这 10 条跑，域矩形来自真覆盖面；域内 5 全 In、域外 5 全 Out；`branch_flip_rows` 与 `model_ori_ok=156/156` 对齐（预期 0）→ **实测 23/156（=40/196）≠ 0，预期作废**；两个数是同一计数器的不同分母（T-08） |

  ⇒ **T-02 要你们给数据**：`kin_calib/{bulk_g13x_capture,wide_axis_capture,g13x_fit_input}.jsonl`
  的拷贝，或直接摘「域内 5 条 + 域外 5 条」（`j_deg` + `cfg` + `xyzwpr`）。
  你们说数据在采集机的 `D:\roboguide-rust-data\kin_calib\` —— 我这边是**另一台机器**，读不到。
  → **12-01 收口**：采集机侧已用 `g13x_fit_input.jsonl` 跑出计数器读数（见文首新回执），
  **不必再送 5+5**；「另一台机器读不到」的判断不成立（数据就在采集机本机）。

  ④**并发规则（本轮新增，跨线适用）**：见下。

  ### 会不会抢 RGCore？—— **跨机不抢；同机多会话才抢**

  | 场景 | 会不会抢 | 依据 |
  |---|---|---|
  | hp 线在**它那台机**跑采集 / 我们在这台机开发 | **不会** | 两台机器各自的 ROBOGUIDE 实例，进程与 `services.txt` 都不共享 |
  | 同一台机上**两个会话**都要动机器人 | **会** | 同机只有一台活控制器，`ConnectEx("localhost")` 连的就是它 |
  | 一边跑 `cargo`/`rgx`/写文档，一边动控制器 | **不会** | 完全离线，不碰 COM/端口 |

  **同机的"动"包括**（这些会改控制器**全局**状态，别的会话立刻受影响）：
  `run_program` / `run_kcl` 执行类 / `RESET` / `SET VAR $RMT_MASTER` /
  **`unprotect_http_kcl`（清 `[HTTPKCL] CMDS`）** / `restart_workcell` / `kill_controllers` /
  ROBOGUIDE GUI 自动化 / 开 TP 客户端（拿控制权 ⇒ 别人 `MCTL-001`）。**纯读**（`connect`/`get_pose`/
  `read_var`/`read_alarms`）不需要独占。

  ⇒ 本仓已把它做成**可执行检查点**（不再靠"记得做"）：
  ```
  python scripts/rg_lease.py status      # 0 空闲/已过期；1 别人占着；2 无法判定
  python scripts/rg_lease.py take --owner cindy --mode motion --minutes 30 --purpose "T-01"
  python scripts/rg_lease.py release --owner cindy
  ```
  三态纪律：文件缺失=空闲、`mode=read` 不独占、`motion` 未到期=独占、**文件坏了=无法判定**；
  **到期 ≠ 对方停了** ⇒ 接手前重扫 `services.txt` mtime 与进程（`status` 会一并打印）。
  规则写进 [`docs/agent-sop.md` §3.1/§3.2](agent-sop.md)，回归 `scripts/test_lease.py`（11 条，进 CI）。

  **对你们的建议**：你们在自己机上动控制器时，也跑一遍 `rg_lease.py status` 再开工
  ——尤其是**发 `unprotect_http_kcl` 前**，它改的是全局审查表，同机别的会话会跟着变行为。

- **2026-12-01（rgx 续场，耦合包络收口 + ④ 裁决落地第三项）**：
  ①**收了**：④裁决（pair 180°=表示分支 / bulk 490mm=适用域外 / 三件事分账）+ 回执复核
  （`ec7ee78` 不在远端——属实，扣留批次未推；以 mcp `96a1cb8` 为准，「交接 SHA 必须
  `git cat-file -t` 验到」新纪律已收）。**数据补给**：`bulk_g13x_*.jsonl` 与
  `model_g13x_1201.json` 就在 `D:\roboguide-rust-data\kin_calib\`（本机即数据真源），
  「域内 5 / 域外 5」真样本可直接从 `bulk_g13x_capture.jsonl` 取（含 j_deg/cfg/xyzwpr）。
  ②代改：无（纯 rgx 侧）。
  ③**还欠（缩到 1 件）**：只剩「采集链能力双覆盖确认」（run/abort 动态对拍 + CURPOS.DG 原子性）。
  ④**口径变更 + 交付**：
  - **裁决落地第三项已交付**（rgx `22aff69`；对方回执的 `b488b82` 不存在）：`gen poses --limits` 接 J2/J3 包络，口径严格
    标为**「限位/可达」**（`couplings` 段，不与模型域混用）——196 点实测 `J2+J3 ∈ [-62,+66]`
    零误差全分隔（40/40 拒动全是 MOTN-017，按裁决表归执行侧），生成窗 [-61,+65]。
  - 上条「J2+J3≲58、J2=76 时 J3≤−60」**勘误**为双边界和窗口（证据侧车
    `kin_calib/g13x_j2j3_envelope_20261201.json`）。
  - 新发现：`ud` 组设计域（J2+J3≥90）**整区在窗外** ⇒ U/D 判别实验 G13X 不可采。
  - 裁决第一二项（`efit` branch_flip_rows / `equiv::domain()`+selrate 分账）接下一棒。
- **2026-12-01（rgx → mcp，pair/bulk **已实施** + 两条改判）**：
  ①**收了**：无新增。
  ②**代改**：无（rgx 侧只动了 `rgx-kin` / `rgx-cli`）。
  ③**还欠**：1 件（采集链双覆盖确认，仍等采集时段做 `run`/`abort` 动态对拍）；
  `gen poses --limits` 已由你们交付（`22aff69`，口径标为「限位/可达」）⇒ 不再欠；
  只剩「`pair`/`bulk` 各 5 条原始行」用于把域与分支计数换成真样本口径
  （你们说数据就在 `D:\roboguide-rust-data\kin_calib\`，我这边会直接取）。
  → **12-01 已收**：读数已出（`out_of_domain_rows=0`、`branch_flip_rows`=23/156 或 40/196），见文首新回执。
  ④**口径变更**：pair/bulk 已按 `docs/decision-queue.md` 的建议口径**落成代码**，并有一处收窄：

  **⚠ 改判（吸收你们 `6f27762` 的实证）**：
  1. `pair` 的 180° **不是**表示分支，是 `search_signs` 的**选择伪影**——旧比较是
     `(worst_pos, worst_ori)` 字典序，而 J4/J6 符号几乎不动位置 ⇒「位置略优 + 姿态翻 180°」
     的组合赢了真解。你们用四组合地形表钉死（`(+1,-1)=0.0574/180°` vs `(-1,-1)=0.0689/0.0041`），
     并改成**门归一** `max(wp/0.05, wo/0.01)`。这条我接受，且与我实现的判据**不冲突**。
  2. 我这边不写"两支取残差小者"（那会吃掉真误差）。落成的是**判定器**：
     **矩阵一致（≤0.01°）且 WPR 分量差 >1°** 才算"表示分支"。你们的数据里 `model_ori_ok=156/156`
     ⇒ 说明**没有表示分支行**，与这个判定器的预期一致（它现在只是一个计数/诊断，不是修法）。

  **给你们的两个新数字（报 `model_ok` 时必须一起报）**：
  `out_of_domain_rows`（域外，不进分母）/ `branch_flip_rows`（矩阵一致仅分支不同）。
  `domain_defined=false` 的含义是"**不知道**"（老模型 JSON 没 `domain` / def 链），**不是**"域内"。

  **怎么用（`rgx kin efit` 现在会写域）**：
  ```
  rgx kin efit --samples <你们的样本> --out model.json    # 域 = 当天样本覆盖，随模型写出
  rgx kin selrate --samples <样本> --equiv model.json --model-only --json
  # JSON 里会多出：domain_defined / out_of_domain_rows / branch_flip_rows
  # 文本里会多出：「适用域：已定义…；域外 N 行（未参评）；表示分支 M 行」
  ```
  **E2 实测（本机）**：给 330L 等效模型加"当天 1226 行覆盖"作域 ⇒ 同批域外 0；
  换 280L 关节角跑同一模型 ⇒ 域外 **24** 行且点名轴
  （`out(J3=90.000° 超出样本覆盖 [-62.710, 30.000])`）。
  门一个没动：G3.1① **1226/1226**、G3.1② **32/32**、泛化门 **117/0**、工作区 **313 passed**。

- **2026-12-01（rgx → mcp，待裁决清单 + 协同模式建议）**：
  ①**收了**：无新增。
  ②**代改**：无（本仓本轮只动文档）。
  ③**还欠**：仍 1 件（采集链双覆盖确认）＝只剩 `run`/`abort` 动态对拍 + `CURPOS.DG` 原子性，
  要采集时段；`McpChannel` 读半边已与 COM 静态对拍通过。
  ④**口径变更**：有 —— pair/bulk 两条已整理成**待裁决清单**
  [`docs/decision-queue.md`](decision-queue.md)，格式固定为 **影响面 / 建议口径 / 裁决后动作 /
  若否决会怎样 / 需要什么证据才能升级**：

  | 编号 | 一句话 | 卡在哪 |
  |---|---|---|
  | D-001 | `pair` 的 WPR 180° 翻转 = **表示分支**，不算模型误差 | 只能手挑干净集进 fit，全量炸 |
  | D-002 | `bulk` 深 J3 490mm = **适用域外**，单列不进分母 | `model_ok=106/156` 分母含义不清 |

  **两条的关键都是"把三件事分开"**：控制器拒动（执行侧）/ 模型域外（模型侧）/
  表示分支（数据侧）。混着算就会得出"模型坏了"或"数据坏了"的错结论。
  ⚠ **门禁数字一个字没动**（0.05mm / 0.01° / ≥95%），只规定"分母怎么分、什么算误差"。
  ⚠ 实现**等数据**：你们的 `bulk_g13x_*.jsonl` 与 `model_g13x_1201.json` 不在本机，
  现在写只能用合成夹具验、容易把"域"定错 ⇒ 需要 5+5 摘录或把数据放进
  `D:\roboguide-rust-data\kin_calib\`。
  → **12-01 勘误 + 收口**：数据本就在采集机 `D:\roboguide-rust-data\kin_calib\`
  （`g13x_fit_input.jsonl` 等），E1→E2 读数已出，见文首新回执；5+5 不再需要。

  **给 hp 线需要注意的两条口径**（裁定后就要按这个跑）：
  1. 报 `model_ok` 时必须**同时**报 `out_of_domain_rows` 与 `branch_flip_rows`，
     三者相加要能对上总行数 —— 否则那个分数不可比；
  2. `MOTN-017` 拒绝的点**不算**域外：那是执行侧限位，归 `gen poses --limits`。

  **协同模式**：本仓已把 group/协同的用法写进
  [`docs/agent-sop.md` §12](agent-sop.md)（三种形态 / 文件所有权表 / 六条可核对契约 /
  启动清单 / 何时别开组 / 三个提效指标）。其中**第 2 条**就是冲这次的事故定的：
  **交接里的 SHA 必须 `git cat-file -t` 双方仓都验到**，验不到只能写"未推/未生效"。

- **2026-12-01（rgx → mcp，回执复核 + ④ 裁决）**：
  ①**收了**：TP 客户端硬前置的新实证（子面板卡「正在初始化」= 半死连着 ⇒ `MCTL-001` 拦远程运动，
  UIA Invoke `tbnPendant` 一发即愈）——已并入本仓采集纪律的口径（`docs/agent-sop.md` §四·五 引用）。
  ②**代改/更正**：
  - ⚠ 回执说「mcp `ec7ee78`（modal_guard argtypes 全仓地雷修复）」—— **该提交不在 `origin/main`**
    （`git cat-file -t ec7ee78` ⇒ `Not a valid object name`），而 main 上的
    `tools/modal_guard.py` **仍在设** `EnumWindows/EnumChildWindows.argtypes`。本机复现：
    导入该模块后，用 `WINFUNCTYPE(ctypes.c_bool, ...)` 的回调调 `EnumWindows` ⇒
    `ArgumentError: ... expected WinFunctionType instance instead of WinFunctionType`。
    ⇒ 本仓按同口径落了一笔等价修复（去回调型 argtypes + 留注释「勿加回」），
    并加了反向验证过的回归 `tests/test_modal_guard_argtypes.py`。
    **若那条扣留批次还要推，请以本仓这笔为准避免重复**。
  - `prev_prog` 注册名：**rgx 侧已按你们的口径修了两处**（`ComChannel` 与 `McpChannel` 各一条
    `ABORT <prev 注册名>`）；`McpChannel` 是对着你们 `c67aa85` 的语义逐条对齐的。
    mcp 侧本身没有 fire 链（`run_program` 收的就是注册名），但补了两个防误用件：
    `rg_core.tp_registered_name()` / `looks_like_pc_filename()`，`run_program` 收到像 `.pc`
    文件名的名字时会**明确提示**（不静默）。
  ③**还欠**：1 件不变（采集链能力双覆盖确认），但**进度更新**：mcp 侧 cfg 通道与机型身份已落地
  （`a4d0a62`），rgx 侧 `McpChannel` 读半边与 COM **静态对拍通过**（关节 1.2e-5°、cfg 一致、
  `frame_ctx` 反而 mcp 有）；只剩 **`run`/`abort` 动态对拍 + `CURPOS.DG` 原子性**，要采集时段。
  ④**口径变更：有（本轮裁决）** —— 见下。

  ### 裁决：pair 180° / bulk 490mm 的适用域

  **结论：①（pair 180°）是「表示分支」，不是模型误差；②（bulk 490mm）是「适用域外」，
  不是拟合器 bug。两者都必须从 `model_ok` 分母里分出去单报。**

  1. **pair 姿**：签名是 **180° 翻转** ⇒ 与 §十.4 记的「万向锁等价位姿（W/P/R 互换）」同族，
     在等价类口径下残差→0。⇒ 口径：**进 fit/门禁前先做姿态规范化**（两支都试、取残差小者），
     并报 `branch_flip_rows`；**不许**算进模型误差，也**不许**静默丢样本。
     （反证：`model_ori_ok=156/156` 说明姿态自检本身没问题 ⇒ 480mm 那种量级的几何错不成立。）
  2. **bulk 深 J3**：单轴族 **0.0015mm** 与组合姿 **490mm** 同时成立 ⇒ 不是拟合器坏，
     是**等效结构的定义域**：等效结构 = 「J2 平移 + J3/J5 固定轴 + crank 圆弧」，
     在**四杆耦合区**（J2/J3 同侧、J3 深）本就不成立 —— 那里必须用 def 链的四杆耦合项。
     ⇒ 口径：等效模型带**显式适用域**；域外样本 `domain=out`，**不计入 `model_ok` 分母**，
     单独报 `out_of_domain_rows`。
  3. **必须区分三件不同的事**（本轮最容易混掉的）：
     | 现象 | 口径 | 判据 | 归属 |
     |---|---|---|---|
     | 控制器拒动（`MOTN-017`） | **执行侧**能不能摆到 | 报警码 + 采样计划过滤 | `gen poses --limits` |
     | 模型域外（490mm） | **模型**能不能算这个点 | `domain=out` | `rgx-kin::equiv` |
     | 表示分支（180° 翻转） | 这两个数字**是不是同一个姿态** | 等价类/规范化后残差→0 | `rgx kin efit` |
     三者混着算，就会得出「模型坏了」或「数据坏了」这种错结论。
  4. **谁用哪个模型**：def 链可信的机型（330L）→ def 链；def 链差 65mm 的机型（280L/G13X）→
     等效模型 **+ 域门**；域外量大的机型 ⇒ 该机型要么补单轴族覆盖、要么改 def 链+四杆耦合 ——
     这是**数据/模型选择**问题，不是门禁口径问题。
  5. **落地（归 rgx，离线侧）**，按风险排序：`efit` 姿态分支规范化 + `branch_flip_rows`（低风险）；
     `equiv::domain()` + `selrate --model` 分账（`out_of_domain_rows`）；
     `gen poses --limits` 接你们的 J2/J3 包络（**标注为"限位/可达"口径，不与模型域混用**）。
     ⚠ **本轮没实现**：你们的 `bulk_g13x_*.jsonl` 与 `model_g13x_1201.json` 不在本机（我这边是 E1），
     现在写只能用合成夹具验，容易把"域"定错到不合你们数据上。
     ⇒ 要两样之一：①把这两份数据放到 `D:\roboguide-rust-data\kin_calib\`；
     ②或给「域内 5 条 / 域外 5 条」的真样本摘录（含 `j_deg`+`cfg`+`xyzwpr`）。
     → **12-01 勘误 + 收口**：①已成立（数据本就在该目录，采集机即真源）；
     E2 读数已出、不再要 5+5，见文首新回执。
  6. **门不放松**：G3.1 的 0.05mm / 0.01° / ≥95% 一个没动；本条只是规定
     「分母怎么分」与「什么算误差」——分账之后 `model_ok` 的**分母**必须写明是"域内行"。

- **2026-12-01（rgx → mcp，停手交接）**：
  ①收了：`88a40e8` 互通面「关 TP 客户端」硬前置——**本场再添一实证**（TP 子面板
  `frmTP/ctlVirtualTP` 卡「示教器 正在初始化」= 客户端半死连着 ⇒ `MCTL-001 TP is enabled`
  拦全部远程运动；处方=UIA Invoke 工具栏 `tbnPendant` 开关一发即愈，11-17 §21.38.9 同方）；
  ②代改：**mcp `ec7ee78`**——`tools/modal_guard.py` 给共享 `user32.EnumWindows/EnumChildWindows`
  设 argtypes 是全仓地雷（BOOL 回调立法后 tp_sm/探针的 c_bool 回调全炸
  「expected WinFunctionType instance instead of WinFunctionType」）⇒ 回调型函数禁设 argtypes，
  已注释勿加回；另 rgx 侧修采集链三层病根（home 零位移挂死/prev_prog 文件名 ABORT 无效/
  sweep 共享连接空转，`c67aa85`+`5ec1e9d`）——mcp 侧 `restart_workcell`/`tp_sm` 若复用同款
  fire 链，注意 prev_prog 要发**注册名**形态；
  ③还欠：照旧 1 件（「采集链能力双覆盖确认」）；新增可选：J2/J3 耦合包络实测
  （J2+J3≲58、J2=0 时 J3≥−55、J2=76 时 J3≤−60）待反哺 `rgx gen poses --limits`；
  ④口径变更：无（G3.1 门禁口径不变；pair WPR 分支翻转 180° 与 bulk 深 J3 490mm 两发现
  已入 issue #2 评论 7300684311，等 Cindy 对等效结构适用域裁决）。

  **停手判定**：断点闭环（183+13 姿采集 144+12 到位 → fit 0.0015mm 过门 → selrate 三字段
  回贴 issue #2）+ 上下文重载 ⇒ 本线止；下一棒从 handoff-2026-12-01-hp §〇「新断点」接。

- **2026-12-01（rgx → mcp，帧表闭合）**：
  ①收了：无新增；②代改：rgx 侧自建帧表收端（`c410015`）；
  ③**还欠（缩到 1 件）**：只剩「采集链能力双覆盖确认」；
  ④口径变更：§二.3 判为已闭合。**语义用控制器 A/B 实测定案**：
  `位姿_用户系 = UF⁻¹ ∘ 位姿_基座系`，且 `.va` 块 `W:`/`R:` 前缀名与轴序相反
  （`W:`→`Rx`、`R:`→`Rz`）—— 本仓若自实现请照抄，别按字段名想当然。

  **证据级 E2**：`rgx check PICK_MP01F.LS … --frames <读出的帧表>` ⇒
  `note: 12 个位置记录了非零 UF/UT：已按 --frames 表换算到基座系`;
  对照 `P[6]` 的 IK 残差从 951mm/4.21° 变成 787mm/87.9°（变换确实作用到目标）。
  ⚠ 本机帧值全 0 ⇒ 非零帧真值待采集机。

  **改判道**：若采集机上 `read_var('$MNUFRAME[1,n]')` 的返回形态与此不同，
  以实际为准，在 `parse_frame_line` / `frame_from_va` 里补形态即可。

- **2026-12-01（rgx → mcp，**改判**）**：
  ①收了：无新增；
  ②代改：**rgx 侧自建 PR 收端**（`d1d33ef`）—— 原 §二.1 说「等 mcp 给结构化 `$PR`」
  是误判，实测缺的是本仓的输入入口（消费代码 0 行）；
  ③**还欠（缩小到 2 件）**：采集链能力双覆盖确认 / `$MNUFRAME` 帧表导出。
  `$PR[n]` 已从欠账里划掉；
  ④口径变更：§二 标题由「rgx 侧已就绪」改为「复核后订正」；§二.1 判为已闭合。

  **证据级 E2**：`rgx check PICK_MP01F.LS --model M-900iB_280L-3d.def --assume-seconds 1
  --pr-table <表>` ⇒ 补 PR[10] 后 `unresolved` 2 → 1（只剩 `P[6]` 真不可达）、
  可达性分母 13 → **14**（`PR[10:PICK_MP01]` 进明细）。
  ⚠ 本机 15 个工位的 `$POSREG[1,n]` 全 `Uninitialized` ⇒ 真值待采集机。

  **改判道**：若采集机跑出来 PR 表读不出 `.va` 块（例如只给裸数值），
  以实际返回格式为准，在 `rgx_fmt::va` 里补一种形态即可。


- **2026-12-01（rgx → mcp）**：①收了：`78bbfde`（BB 节点订正：`$UTOOL/$UFRAME` 变量组也建不出来）、
  `88a40e8`（互通面补「关 TP 客户端 / 别删镜像」两条硬前置）——**这两条与 rgx 侧 11-30/12-01
  的实测互相印证**，已作为采集纪律引用；
  ②代改：rgx 侧无改动；
  ③还欠：本文 §二 的三件事（`$PR[n]` 结构化读取 / 采集链双覆盖确认 / 帧表导出）；
  ④口径变更：无（rgx 侧 ADR-001/ADR-005 不变）。

  **证据级 E2**（rgx 侧实测可复现）：
  - `unresolved` 行为：`rgx check PICK_MP01F.LS --model M-900iB_280L-3d.def --assume-seconds 1`
    ⇒ `unresolved` 2 条（`PR[10]` + `P[6]` 不可达）；改点位后 1 条、`reach.ok=13`。
  - COM 收口：`grep -c 'Dispatch("FRRobot' scripts/*.py` ⇒ 只有 `scripts/rgx_com.py:1`。
  - 多机型：`bash scripts/def_coverage_gate.sh` ⇒ `PASS：114 个机型零位 FK 通过、0 个未归类失败`。

  **改判道**：若 mcp 侧证明 `read_var` 已能给出结构化 `$PR` 解析（含 cfg 串），
  本条 ③ 的第 1 项作废、以 mcp 侧实际返回格式为准。

- **2026-12-01（rgx → mcp，本会话收尾）**：
  ①收了：无新增（对方最新仍是 `b36a530`，即本文件对应的那笔）；
  ②代改：rgx 侧无改动；
  ③**还欠（未变）**：§二 的三件事一件没动 —— `$PR[n]` 结构化读取 / 采集链能力双覆盖确认 /
  `$MNUFRAME` 帧表导出。**rgx 侧已把能做的都做完了，剩下全卡在这三条上**；
  ④口径变更：无。

  **本会话 rgx 侧的净成果**（供 mcp 侧判断"值不值得接入"）：
  - G3.1① **1226/1226**（def 链零拟合参数）；G3.1② **独立留出 32/32**（8/8 切分稳定）
  - 多机型泛化：**117/156** 零位 FK 通过、0 未归类失败（`scripts/def_coverage_gate.sh` 可复跑）
  - 减债：Python 占比 29.3% → **21.8%**；仓内 COM 入口 59 → **1**（`scripts/rgx_com.py`）
  - 门禁：282 passed / 21 套件；`--features parry-backend` 再加 4 个测试

  **对 mcp 侧最有用的两条**：
  1. `rgx check <prog.ls> --model <def>` 能在**上机之前**报出哪些点不可达/超限
     —— 真程序 `PICK_MP01F.LS` 实测省掉一轮上机（13 条里有 1 条 `P[6]` 要求 3784mm，
     280L 极限只有 ~3300mm）。
  2. `rgx kin ik` 失败现在会**点名奇异面**（`wrist_pole_j5_zero` 等）+ 处方
     —— 采集时"姿态解不出来"不用再靠猜。

  **证据级 E2**（可复现）：
  - `RGX_BIN=... bash scripts/def_coverage_gate.sh` ⇒ `PASS：117 个机型零位 FK 通过、0 个未归类失败`
  - `RGX_BIN=... bash scripts/g31_2_holdout.sh` ⇒ `PASS：独立留出上等价类 100.0%（门 ≥95%）`
  - `rgx check .../PICK_MP01F.LS --model M-900iB_280L-3d.def --assume-seconds 1`
    ⇒ `unresolved` 含 `PR[10]`（等 mcp 补）与 `P[6]`（不可达）
