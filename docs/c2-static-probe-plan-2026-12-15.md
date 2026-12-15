# C2 静态探针计划（config / R356 / CR-14 耦合窗）— 待 planner 拍板

> **状态（2026-12-15 更新）：Probe A / Probe B 已获 planner 批准并执行完毕（结果见 §4）；
> Probe C 暂缓，待离线复核后再批准。未跑 Probe C；未 power-cycle/relaunch。**
> 所有控制器动作须先经 planner 批准；本文件列出要问的问题、判据、止损与收尾动作。
> 背景：[`docs/c2-fp-triage-2026-12-15.md`](c2-fp-triage-2026-12-15.md)、
> [`docs/c2-reach-protocol.md`](c2-reach-protocol.md)。

## 0. 三个待定问题（一次静态时段解决）

1. **config 口径**：确认 `any_standard_config` 的 8 组标准构型能在控制器上被正确构造
   （`CNV_STR_CONF` 对 8 条 config 串均 `status==0`，`POS(...).config_data` 8 值互异），
   并把 `config_data` 整数表落盘备查；
2. **R356 / R428 为什么是 FN**：同一位姿在 8 组标准构型下的 `CHECK_EPOS` 状态；
   `CHECK_EPOS(JOINTPOS)` 与 `J_IN_RANGE` 对 J1=-172.9/-178.1 及替代支的判定；
3. **CR-14 真实 J2/J3 耦合/干扰边界**：用静态 `CHECK_EPOS` 只算点位有效性，扫出
   `(J2,J3)` 合法区域；确认 G13X 的 `J2+J3 ∈ [-61.8, 65.82]` 不适用于 CR-14 并撤掉
   provisional 耦合条目。

## 1. 离线已具备（本 PR，不需要控制器）

- `scripts/c2_probe_any_config.py` + `scripts/rg-probe/C2CHK.kl` 模板：把点集展开成
  `any_standard_config` 批次；KAREL 直接用 **config 字符串**（`{N,F}×{U,D}×{T,B}`，
  turns=0）经 `CNV_STR_CONF` + `POS(..., cfg)` 调 `CHECK_EPOS`，不再猜 `config_data`
  整数、不再出现旧 `base,0,256,512,...` 候选。
- 已离线用本地 `ktrans.exe` 编译通过生成的样本（`KTrans completed`）；这只证明语法/类型，
  **不代表控制器上的 `CNV_STR_CONF`/`POS` 运行语义已验证**，故仍需 §2 Probe A。
- 离线已知事实：T03 34 个真机样本 FK 最大差 0.0083mm / 0.00029°；
  `rgx kin ik` 对 R356/R428 各 8 解，无任何解同时满足 6 轴单轴限位；G13X 和窗对 4 条 FN
  （B539/R133/R297/R415）不成立（J2+J3 = 65.82 / 77.75 / 93.35 / 102.49 仍被 RG 判 0）。

## 2. 探针程序与判据（全部静态、零运动）

**通用护栏**（动控制器前必须核）：

- planner 明确批准本次时段；`scripts/rg_lease.py status` 空闲并认领租约（按 SOP）；
- 用 `services.txt` + `MD:CURPOS.DG` Hostname 双确认当前在线是 `RGXCRX02HandlingPRO1`
  （不要按端口猜；不要顺带切别的工位）；只读记录 `$VERSION`、当前 `CURPOS(0,1)` /
  `config_data`、`$MRR_GRP[1].$LOWERLIMS/UPPERLIMS`（与 12-14 读数核对）、`$KAREL_ENB`、
  `$RMT_MASTER` 原值；
- 只用本文件列出的静态 KAREL 程序（`CHECK_EPOS` / `J_IN_RANGE` / `CNV_STR_CONF` /
  `CNV_REL_JPOS` / `POS` / `JOINT2POS`），**不写 MOVE/TO 等运动指令**、不 power-cycle、
  不 relaunch、不删 MD/UD1 既有文件；程序名用独立前缀 `C2ST*`（防 `COPY OVERWRITE`
  幽灵缓存）；`FR:` 追加写、FTP 取回；
- 运行前后成对恢复 `[HTTPKCL]CMDS[]`（`unprotect`/`restore`）、`$RMT_MASTER`（1→原值）、
  `$KAREL_ENB`（按原值恢复）；出现意外报警/移动立即停手并回传。

### Probe A — config 口径封板（先做，最短）

目的：确认 `CNV_STR_CONF` / `POS` 在 V9.40179 上的运行语义，产出 8 组标准构型的
`config_data` 整数值供审计/报告。

- 程序 `C2STCFG`：声明 `cfgstr : ARRAY[8] OF STRING[32]`，依次赋值
  `'N U T, 0, 0, 0'`、`'N U B, 0, 0, 0'`、`'N D T, 0, 0, 0'`、`'N D B, 0, 0, 0'`、
  `'F U T, 0, 0, 0'`、`'F U B, 0, 0, 0'`、`'F D T, 0, 0, 0'`、`'F D B, 0, 0, 0'`；
  对每个 `j` 调 `CNV_STR_CONF(cfgstr[j], cfg[j], cst)`，再
  `ep = POS(0,0,0,0,0,0,cfg[j])`，写 `cfg j cnv= <cst> config_data= <ep.config_data>`；
  另用 `CNV_CONF_STR(cfg[j], s)` 写回字符串核对。
- **判据 PASS**：8 条 `cnv == 0`；写回的 config 串与输入规范一致（大小写/空格按 KAREL
  实际回显归档，不猜）；8 个 `config_data` 互异（落盘 `config_data` 表）；
  `config_data` 还能喂 `CHECK_EPOS` 验证：用一个已知可达的中间位姿，8 组 cfg 中至少
  一组返回 0。
- **止损**：若 `CNV_STR_CONF` 拒绝规范串或 `POS` 结果为空，先记下 `cst` 与程序原文，
  只读调试 1 轮（不超过 30 分钟）；仍不行则把本分支记为「需破 config_data 编码」，
  由 planner 决定是否改用手工 32 位位域标定（不再猜 pow2）。
- 产出：更新/确认 `any_standard_config` 模板实跑可用；`config_data` 表写进数据目录
  旁车（不进仓；报告只留来源/标签）。

### Probe B — R356 / R428（J1 软限 vs 构型/解支）

目标：回答「RG CHECK_EPOS 是否执行 J1 ±170 软限」与「同目标换 config_data 从 15017
变 0 是什么行为」，不预设答案。

- 输入：R356/R428 两个目标位姿（3 位小数，已冻结）+ 8 组标准构型（Probe A 已确认）。
- 程序 `C2STRB`：
  1. 对每个位姿、每组标准构型 `POS(pose, cfg[j])` → `CHECK_EPOS(ep, uf, ut, st, 1)`，
     写 `rb p id c j s st`；记录命中构型。
  2. 对 J1 软限单独取证：用 `CNV_REL_JPOS` 构造关节向量
     `[-165,20,20,0,30,0]`、`[-169,20,20,0,30,0]`、`[-171,20,20,0,30,0]`、
     `[-175,20,20,0,30,0]`、`[-180,20,20,0,30,0]`（其余轴固定可控）：
     - `ib = J_IN_RANGE(jp, 1)` 记布尔（看控制器自己的单轴限位判定）；
     - `CHECK_EPOS(jp, uf, ut, st, 1)` 记状态（看 JOINTPOS 入口是否执行软限）；
  3. 对 R356/R428 的 `rgx` 主解（J1=-172.9 / -178.1）和替代支（J1=+7.06 / +1.87，
     J2=-107.23 或 J3=-166.17）用 `JOINTPOS` 各调一次 `CHECK_EPOS`，看返回码。
- **判据/分支**：
  - 若 `J_IN_RANGE(J1=-171)` 为 FALSE 而 `CHECK_EPOS(JOINTPOS, J1=-171)` 为 0
    ⇒ `CHECK_EPOS` 的 JOINTPOS 路径不执行 J1 软限（或软限表不是 $MRR_GRP 这组）；
  - 若 `CHECK_EPOS(XYZWPR, 8 标准构型)` 对 R356/R428 某构型返回 0
    ⇒ 之前 `config_data=0` 的 0 是真实可达，需要查与该构型对应的模型解是否被我们的 IK 漏了；
  - 若两者都非 0 ⇒ 旧 `[15017, 0, ...]` 的 0 来自旧 candidate_set 的特殊 config 值，按
    旧探测噪声归档；`outside_limits` 维持。
- **止损**：只读静态调用；若 JOINTPOS 版 `CHECK_EPOS` 编译失败（本机 ktrans 已编译通过
  仅验证语法，控制器侧可能不同），不反复试错，记「该入口不可用」改用 `JOINT2POS` 把
  关节转成 XYZWPR 再走 Probe A 构型循环。

### Probe C — CR-14 真实 J2/J3 耦合/干扰窗

目标：撤掉 G13X provisional `J2+J3 ∈ [-61.8, 65.82]`，给出 CR-14iA/L 自己可复现的
J2/J3 合法边界（可能不是简单和窗，可能是弯边界/干扰）。**不靠运动，只靠静态
`CHECK_EPOS` 的点位有效性**。

- 先做 3 条控制点验证 `CHECK_EPOS(JOINTPOS)`（或回退 `JOINT2POS` + XYZWPR）：
  - 已知好：`[0,20,20,0,30,0]`（T03 真机到位）预期 0；若这里非 0，停止本探针。
  - 已知坏：`[0,-60,-20,0,30,0]`（12-12 实测 MOTN-017 `A:2,3`）预期非 0；
    另加单轴超限 `[171,20,20,0,30,0]`（或 J1=-171）预期非 0（若为 0 说明该入口不查限位，
    则回退 XYZWPR 路径并在报告里写明）。
- 粗扫：固定 J1/J4/J5/J6 为 `[0,0,0,30,0]`（避开腕奇异），J2 取 `[-66,100]` 步进 4°、
  J3 取 `[-139.79,244]` 步进 4° 全组合（约 42×96 ≈ 4032 次静态 `CHECK_EPOS`，纯计算，
  不动机器人）；KAREL 只写非零/边界摘要或压缩行（避免 `FR:` 文件过大；按批拆成
  `C2STJC01..` 唯一程序名）。若单次不是毫秒级则改每 J2 二分找最大/最小合法 J3
  （≈42×2×8 ≈ 672 次），先粗后细。
- 细扫：在粗扫 0/非 0 边界附近以 1° 步长补扫，拟合法/分段表核对 J2/J3 边界；
  同时打印少数已知 C2 点的 `(J2,J3)` 判据复核（如 R277、B544、B547、R058、R105 附近的
  已采样解）。
- **判据/产出**：
  - 画出/导出 `(J2,J3)` 合法区域表 + 边界点；确认是否能被现有 `CouplingLimit` 线性
    `min ≤ Σ coeff·J ≤ max` 表达；
    - 若是线性窗：更新 `D:\roboguide-rust-data\c2-reach\limits_cr14.json` 的 `couplings`
      并写实测来源；
    - 若是否线性/多条件/干扰：**不要硬塞进单一 `CouplingLimit`**，记录为 `model_side`
      未建模限制或新增限位表达需求（交 planner 拍是否改 Rust 模型），同时先把 G13X
      provisional 条目撤下（留备份）避免继续误拒合法点；
  - `limits_cr14.json` 改前备份（如 `limits_cr14.nocoupling.json` 已存在，再另存
    `limits_cr14.pre_c2st.bak.json`），`source` 写明工作位/工位/日期，不入库。
- **止损**：若控制点验证不过或 `CHECK_EPOS` 对 JOINTPOS/XYZWPR 都不可靠，停手回传，
  不以运动探针替代（运动需另交 planner 且风险更高）。最多一次粗扫 + 一次细扫。

## 3. 执行顺序与回传

1. 先把本 PR 的离线脚本/文档合入（无控制器动作）；确认 `preflight` ⑦ 已清（Py 预算登记）。
2. 向 planner 交本计划（含三段探针代码草稿/程序名/预计 20–40 min 静态时段）→ **等拍板**。
3. 批准后按 A → B → C 顺序跑，每段结束先回传原始 FR 文本与本表判据；全部结束后恢复
   `[HTTPKCL]CMDS[]` / `$RMT_MASTER=2` / `$KAREL_ENB` 原值，回传最终程序名/结果路径。
4. 之后才做第四件事：按 `any_standard_config` + CR-14 实测限位/耦合表重跑 G2.2 第二轮
   （先离线准备，需控制器时段另批）；重跑前不要宣称 gate 闭合。


## 4. Probe A / Probe B 已完成（2026-12-15）与 Planner 限制

> 原始 FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\raw\C2STCG2.txt`（A）、
> `raw\C2STRB2.txt`（B）；快照 `snapshot_pre.json` / `snapshot_post.json`。

### 4.1 已接受事实（带边界）

- **Probe A（config 封板）**：8 条 `CNV_STR_CONF` 均 `cnv=0`，`CNV_CONF_STR` 逐字回环；
  config_data 八值互异：NUT=805306368、NUB=536870912、NDT=268435456、NDB=0、
  FUT=−1342177280、FUB=−1610612736、FDT=−1879048192、FDB=−2147483648。
  **只证明编码/构造/互异**；B540 已知可达位姿上 NUT/NDT/FUT=0、其余=15018，只用来说明至少一组可喂通
  CHECK_EPOS，不外推全包络。
- **Probe B（R356/R428 + J1）**：
  - R356/R428 两姿态在标准 8 构型下：NDB=0、FDB=0，其余 6 组=15017；旧 base=NUT=15017、zero=0=NDB=0。
    **只证明这两个位姿在 NDB/FDB 落 status 0，不外推全包络**。
  - J1 sweep（J2=20,J3=20,J4=0,J5=30,J6=0，JOINTPOS）：
    `-169.0/-169.5/-169.9/-170.0` ⇒ J_IN_RANGE=1 & CHECK_EPOS=0；
    `-170.1/-170.5/-171.0` ⇒ J_IN_RANGE=0 & CHECK_EPOS=15017。
  - R356/R428 主解 J1=−172.94/−178.13 为 15017；FDB 支 J3=−166.17/−170.31 为 CHECK_EPOS=0
    但 `J_IN_RANGE=0`（见 §4.2）。
- 初跑 INTP-322（`ra: ARRAY[6]` 应 `ARRAY[9]`）已记噪声：RESET 后以 `C2STRB2/C2STRBT2` 重跑通过，
  不进结论。

### 4.2 J3 口径分歧（暂定，未对齐前不得当有效解入库）

- `$MRR_GRP[1].$LOWERLIMS[3]` 与 `$PARAM_GROUP[1].$LOWERLIMS[3]` 实读都为 −2.439795 rad
  = −139.79°（J1 ±170 / J2 −66..100 / J3 −139.79..244 / J4 ±190 / J5 ±120 / J6 ±360）。
- ⚠ **2026-12-15 晚 Probe C 修正**：`J_IN_RANGE` **不只按这组单轴限位判断**——R315/R402 六轴都在
  显示限位内却 `J_IN_RANGE=0`（见 §5）；J1 sweep 的 ±170 边界一致只是单轴场景的观察。
  R356/R428 的 FDB 支 J3=−166.17/−170.31 则是 `J_IN_RANGE=0` 而 `CHECK_EPOS(JOINTPOS)=0`
  ⇒ CHECK_EPOS 与 J_IN_RANGE 口径分歧仍未解释（这两个点仍不作有效模型解入库）。
- **决定**：R356/R428 的 NDB/FDB 解在限位口径对齐前**不作有效模型解入库、不用于包络外推**；
  归因改写为旧 candidate_set 覆盖/前处理漏解（`sample_side`），修正 any_standard_config 覆盖 8 构型。
  Probe C 需顺带输出被 CHECK_EPOS 接受的支各自读到的限位值（含上述变量组与 `$SOFT_LIM` 存在性）。

### 4.3 Probe C 修订（原计划；实际执行见 §5）

- **不先跑 4032 网格**：先 3 条控制点（已知好/已知坏/单轴超限）验证 `CHECK_EPOS(JOINTPOS)`；
  再做单次计时试点，最后按离线候选窗表做控制点 + 二分边界。
- 离线候选窗/preimage 表见 [`docs/c2-offline-envelope-2026-12-15.md`](c2-offline-envelope-2026-12-15.md)：
  W0 G13X 和窗撤（4/4 耦合 FN 误拒）；W1 elbow≥t（⇔ J2+J3≥t+85.236，t∈(−131.740,−130.764)）；
  W2 wrist_x≤t（t∈(817.363,826.135)）；W3 组合（仍漏 R027 + A组4）。
- 撤 G13X provisional 的 proposed diff 与归因 proposed diff 已在离线目录 review/ 待审，
  **本轮不改 limits_cr14.json / attributions_*.json**；planner 复核后再 apply + 重跑 report。


## 5. Probe C 已执行（2026-12-15 晚，限定只读）

> 授权范围：只跑控制点 R147/R315/R193/R402 + 计时；**二分暂缓**；不跑 4032 网格；不改 `$SOFT_LIM`；
> 零运动。FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\raw\C2STPC.txt`；
> 运行日志 `probeC_run.log`；限位快照 `raw\C2STPC_pre_limits.json` / `raw\C2STPC_post_limits.json`。

### 5.1 控制点结果（`CHECK_EPOS(JOINTPOS)` + `J_IN_RANGE`）

| 控制点 | 角色（离线候选窗） | J_IN_RANGE | CHECK_EPOS | 单次 dt_us |
|---|---|---|---:|---:|
| R147 | accepted lower boundary（elbow −130.764, wrist_x 403.348） | 1 | 0 | 109 |
| R315 | rejected folded nearest（elbow −131.740, wrist_x 388.976） | 0 | 15017 | 23 |
| R193 | accepted wrist boundary（elbow −50.659, wrist_x 817.363） | 1 | 0 | 22 |
| R402 | rejected extended nearest（elbow −33.702, wrist_x 874.403） | 0 | 15017 | 20 |

- 计时循环（R147 × 1000 次）：`dt_us=28003`（t1=108320846, t2=108348849）⇒ 约 **28.0 µs/次**
  （含 KAREL 循环开销；单次 109/23/22/20 µs，首条含冷启动）。
- 判读：
  - W1 下界两侧 R147(0) vs R315(15017)、W2 上界两侧 R193(0) vs R402(15017) 与旧 RG 标签及候选窗
    方向一致；仍只是控制点验证，**不是全包络**。
  - **重要修正**：R315/R402 的六个关节角都落在 `$PARAM_GROUP/$MRR_GRP` 显示单轴限位内
    （R315: −116.52, 42.85, −89.35, −146.31, −69.12, 15.99；R402: 99.81, 74.32, −22.79, 51.78,
    112.38, −169.98），却 `J_IN_RANGE=0` 且 `CHECK_EPOS=15017` ⇒ `J_IN_RANGE` 不只读六轴显示限位
    （存在额外约束/隐藏来源，具体公式未知，未猜）；这 4 个控制点上 `J_IN_RANGE` 与
    `CHECK_EPOS` 同判（接受/拒绝一致）。
  - R356/R428 的 J3 口径异常（CHECK_EPOS=0 但 J_IN_RANGE=0）未在这 4 个点复现/解释；仍不作有效解。

### 5.2 限位变量只读快照（pre == post 全等；没有任何写入）

- `$MRR_GRP[1].$LOWERLIMS`（rad）：−2.967060, −1.151917, −2.439795, −3.316125, −2.094395, −6.283185
- `$MRR_GRP[1].$UPPERLIMS`（rad）：2.967060, 1.745329, 4.258603, 3.316125, 2.094395, 6.283185
- `$MRR_GRP[1].$LOWERLIMSDF/$UPPERLIMSDF`、`$PARAM_GROUP[1].$LOWERLIMSDF/$UPPERLIMSDF`、
  `$PARAM_GROUP[1].$LOWERLIMS/$UPPERLIMS`：均为 degrees
  `[-170, -66, -139.79, -190, -120, -360]` / `[170, 100, 244, 190, 120, 360]`（前 6 轴，后 3 项 0）。
- `$SOFT_LIM` 未定义：`$SOFT_LIM` / `$SOFT_LIM[1]` → `Variable not defined`；
  `$PARAM_GROUP[1].$SOFT_LIM` / `$MRR_GRP[1].$SOFT_LIM` → `Id type is not a field in a STRUCTURE`。
  **未修改任何变量/限位**。

### 5.3 状态恢复与边界

- `$RMT_MASTER`：快照 2 → 运行设 1 → 恢复并读回 **2**；`$KAREL_ENB`=1；review table 恢复；
  限位变量 pre/post 逐字相等；lease `cindy-c2-probec` 已 release；控制器进程 pid 12008 保持运行。
- 动作边界：仅上传/运行 `C2STPC`（静态 KAREL `CHECK_EPOS`/`J_IN_RANGE`/计时循环），**无运动、无二分、
  无 4032 网格、无 `$SOFT_LIM` 写操作**。


## 6. Probe ①：17 条新 FP 静态双判表（2026-12-15 晚，完成）

- FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\raw\C2FP17.txt`；完整表与判读见
  [`docs/c2-fp17-attribution-2026-12-15.md`](c2-fp17-attribution-2026-12-15.md)。
- 17/17 `J_IN_RANGE` 与 `CHECK_EPOS(JOINTPOS)` 同判（`CNV_REL_JPOS` 全 0）：
  - **7 条真可达**（显式 accepted 关节向量 `J_IN_RANGE=1` + `CHECK_EPOS=0`）：
    `B529,R041,R071,R183,R251,R291,R371`；accepted 构型均标准单圈（turns=0），旧 RG 状态非 0
    属旧 `candidate_set` 配置覆盖假阴性；预期 `any_standard_config` 真值重测后为 AGREE/TP。
  - **10 条 accepted 支被拒**（`J_IN_RANGE=0` + `CHECK_EPOS=15017`）：
    `B530,B531,B533,B534,B538,R018,R151,R203,R288,R441`；保留为真 FP，不用 W1/W2 压。
- R356/R428 的 `J_IN_RANGE=0 / CHECK_EPOS=0` 分歧在本表 17 条中未出现，仍留 FN 待 ③ 复现。
- 本轮仅静态 17 点双判 + 计时（前一 Probe C）；**未跑 ② 小网格 / ③ FDB 复现**，也未改数据或限位变量。
