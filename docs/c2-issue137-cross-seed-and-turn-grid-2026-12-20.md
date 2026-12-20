# #137 C2 后续：跨 seed 复验 acceptance 端点（R147/R193）+ 全量 859 点含 turn 位重探（2026-12-20）

> 范围：只做 **C2 可达性对拍（G2.2）** 这一项。**单项对拍 ≠ C1 闭合**——C1 仍因本体碰撞/刀尖碰撞
> 无非 GUI 参照而 `fully_compared=false`（`docs/c2-reach-protocol.md` §4.1）。本文所有结论只对
> 下方列明的快照四元组有效，不外推到其它机型/控制器版本/点集。
>
> 本轮**只读/只写**：未改冻结点集、未改 `limits_cr14.json`、未改任何阈值/标定、未改任何工位
> （只在 `RGXCRX02HandlingPRO1` 上跑 `CHECK_EPOS` 静态探针，零运动）；所有新产出只落
> `D:\roboguide-rust-data\c2-reach\analysis_20261219_issue137\`。

---

## 0. 结论摘要

| # | issue #137 的两件事 | 判定 | 关键证据 |
|---|---|---|---|
| 1 | **跨 seed 复验 acceptance 端点 R147/R193** | ✅ **通过（一致性口径）**，但**「物理边界」措辞不成立** | 独立新 seed（20261221，859 点）门禁 `gate_g22_pass=true`、random `798/800=99.75%`、excluded=0、**FN=0**；R193 在新样本上被真实触发（RG 拒/rgx 收的点 wrist_x=826.14mm）；R147 在新样本上 0 误拒。**但**：控制器实际接受的位姿里，rgx 解的 J2+J3 低到 **-188.5°**（新 seed）/ **-197.6°**（参考 seed），远低于 R147 的 -45.527° ⇒ R147 **不是「每支解的不等式」**，而是**解集带通**（见 §3.4） |
| 2 | **全量 859 点含 turn 位定义重探（turn_grid_72）** | ✅ **通过** | 冻结 859 点用 72 构型（8 基型 × turns=(0,t5,t6)，t5/t6∈{-1,0,1}）重探：**61,848 次 CHECK_EPOS / 35 批全 PASS**；与冻结 truth 逐点比对：**接受集完全相同（146 = 146）**，唯一差异是 **E553 由 15018 变 0**（即原 truth 补丁由实测取代）；用同一 rgx 侧 + 原归因重跑门禁：**`gate_g22_pass=true`、random 99.25%、全批 99.302%，与 `report_859_final` 逐点一致（859/859 match 相同）** |

⇒ 口径可按下列措辞升级（**不是** issue 文案里的「跨 seed 物理边界」）：

- acceptance 端点：**「跨 seed 复验一致（2 个独立 seed）的解集带通」**——不是控制器接受面的物理边界。
- `any_standard_config`：**「turn_grid_72 全量 859 点实测口径」**——不再是「turns=0 + E553 有界补丁」的混合口径；
  E553 truth 旁车补丁**退场**（实测已覆盖）。

**遗留边界（不得抹掉）**：① `turn_grid_72` 固定 `turn1=0`，**turn1≠0 的构型空间本轮未验证**；
② 隐藏包络 FP 族（R151/R288/R721 参考批 + R464/R587 新批）未建模，仍是 `model_side` backlog；
③ `J3` 下限口径分歧（`J_IN_RANGE=0` vs `CHECK_EPOS=0`）未决；
④ 单项对拍≠C1 闭合（碰撞分项仍无非 GUI 参照）。

---

## 1. 快照与环境

| 项 | 值 |
|---|---|
| RG 版本 | `V9.40179`（Registry `HKLM\SOFTWARE\WOW6432Node\FANUC\ROBOGUIDE`，BuildID 9.40179.00.04） |
| ROBOGUIDE 安装 | `D:\program\fanuc roboguide\ROBOGUIDE`（本轮由 `roboguide-mcp tools/restart_workcell.py RGXCRX02HandlingPRO1 --relaunch` 起，`RELAUNCH-OK HTTP-READY port=80 status=0x0 rpc=31`，日志 `logs/launch_crx02.log`） |
| 工位 / 机型 | `RGXCRX02HandlingPRO1` / CR-14iA/L（**只用于静态 `CHECK_EPOS`，零运动**；未动 `M4_R558_TP01` clone 与原 7 工位） |
| rgx 侧 | 复用参考快照**同一二进制** `/mnt/d/rgx-target/release/rgx`（2026-12-15 构建，参考报告 `rgx_commit 9ff9c6c`）⇒ 与 `report_859_final` 同 rgx 口径，避免把 rgx 侧变更混进变量 |
| 限位源 | 冻结 `D:\roboguide-rust-data\c2-reach\limits_cr14.json`（sha `3ea2a806…`，acceptance 块已 apply，未动） |
| 控制器租约 | `D:\roboguide-rust-data\controller_lease.json`，owner `cindy-issue137` / mode=motion（跑批前 `take`，收尾 `release`） |
| 新产出根 | `D:\roboguide-rust-data\c2-reach\analysis_20261219_issue137\`（Phase 0 工具链 `ensure_output_allowed` 强制落在此目录内） |

### 1.1 守卫（每次跑批都执行，证据在 `logs/` 与各 `probe*/snapshots/`）

- 起跑前置：租约归属校验、`ERRACT.LS` 为空、`CURPOS` 六轴归零；
- 每批：`STOR MD:<prog>.PC` + `STOR UD1:<tp>.LS` → `RESET` → `COPY` → `ABORT` → `RUN` → 轮询 `RETR FR:<prog>.TXT`
  （等 `end <prog>` 标记）→ 校验 `cfg` 行 72 条齐全、`p i c j s` 行 = 点数×构型数且 `(i,j)` 全覆盖；
- 每批前后抓 `$VERSION/$RMT_MASTER/$KAREL_ENB/$MRR_GRP[1].*/$PARAM_GROUP[1].*/$SOFT_LIM` + `CURPOS` 快照，
  **diff 非空即判该批失败**；批后复查 `ERRACT` 仍为空；
- 收尾：恢复 `[HTTPKCL] CMDS` review 表、恢复 `$RMT_MASTER`（2）与 `$KAREL_ENB`（1）并**回读校验**、
  释放租约。**本轮 3 次跑批（35 批 ×3）全部 `global diff changed_count: 0`、`readback RMT/KAREL: 2 1`。**

---

## 2. Phase 1：独立新 seed 跨 seed 复验

### 2.1 点集：同生成器、同包络、只换 seed（可复现性已验证）

- 生成命令（WSL，rgx 二进制同上）：

  ```bash
  rgx reach dataset --out dataset_c2_cr14_s20261221.json --model "CR-14iA_L" \
    --limits limits_gen_cr14_coupling.json --seed 20261221 --counts 800,27,20,12 \
    --anchor-tcp 550,0,475 --max-reach-mm 1000 --random-scale 1.35 \
    --dataset-id c2_cr14_20261221_s20261221
  ```

- **先验证生成器口径与参考集同源**：用 `--seed 20261215 --counts 500,27,20,12` + 耦合窗
  `J2+J3 ∈ [-61.8, 65.82]` 重生成，得 `points_sha256 = 5ad6792936fb00dd…`，
  **与冻结 559 点集 `c2_cr14_s20261215.json` 逐字节同哈希** ⇒ 生成器参数（seed/包络/族构造）一致，
  参考集与新集只差 **random 桶**：新集 800 个 random 点全是新种子抽的，
  `grid/boundary/extreme` 三桶是确定性构造 ⇒ 两集**无随机点重叠**（无数据泄漏）。
- 新点集：`dataset_id = c2_cr14_20261221_s20261221`，859 点，
  `points_sha256 = 56bf040fe996c0d1d87597f9c24266f698edbe7495d97a02763038b948ba50c0`
  （random 800 / grid 27 / boundary 20 / extreme 12）。

### 2.2 RG 侧探针（新 seed，两种定义各跑一遍）

| 定义 | 批次 | CHECK_EPOS | 结果 |
|---|---|---|---|
| `any_standard_config`（8 基型，turns=0） | 35 批 × 25 点 | 6,872 | 全 PASS；RG 接受 **135** / 拒 724 / 缺失 0 |
| `turn_grid_72`（8 基型 × turns=(0,t5,t6)） | 35 批 × 25 点 | 30,888 | 全 PASS；RG 接受 **136** / 拒 723 / 缺失 0 |

两种定义在新 seed 上只差 **E853**（extreme 桶 `offset` 族）——与参考批 **E553** 同一点、同一现象。

### 2.3 rgx 侧：两种跑法（这是本轮最关键的口径修正）

| 跑法 | 限位文件 | 用途 |
|---|---|---|
| **raw** | `phase1/limits_raw_cr14.json`（= 冻结 `limits_cr14.json` 去掉 `acceptance` 块） | 取**未经接受面筛选**的原始解，用来量端点漂移与被控制器拒绝的那些点的几何 |
| **acc** | 冻结 `limits_cr14.json`（带 `acceptance` 块） | 与参考快照同口径，跑门禁 |

> ⚠ **一个必须写进真源的机制事实**：`rgx reach` 的 acceptance 面是**解集筛选**（`sols.retain(…)`），
> 不是逐支不等式。同一 TCP 点在 raw 跑与 acc 跑下**报告的关节分支可能不同**：
> 例 R147：raw 首个分支 `J2+J3 = -158.951`，acc 跑保留下来的是另一支 `-45.527`。
> ⇒ 「端点漂移」只能在 **raw 跑**上量；「门禁一致率」只能在 **acc 跑**上量，两者不可混用。

### 2.4 门禁结果（独立新 seed）

| 口径 | random 一致率 | 全批 | excluded | TP/TN/FP/FN | `gate_g22_pass` |
|---|---|---|---|---|---|
| acc + `any_standard_config` truth | 798/800 = **99.75%** | 859 点 99.651% | 0 | 135/721/3/0 | false（极端桶 FP=E853 + 3 条未归因） |
| acc + `turn_grid_72` truth + 归因 | 798/800 = **99.75%** | 859 点 **99.767%** | 0 | 136/721/2/0 | ✅ **true**（`gate_fail_reasons=[]`，`coverage_ok=true`） |

残留 2 条不一致（`R464`、`R587`）已按 §3.3 的静态探针证据归 `model_side`。

### 2.5 端点一致性：R147 / R193 各自的证据

**R193（extended 上界 `max_wrist_x_mm = 817.363113`）—— 在新样本上被真实触发，且无误拒：**

- 新 seed 上 RG 拒 / rgx 收的点里，`G021` 的 `wrist_x_mm = 826.135`（比上界高 8.77mm）⇒
  上界**正确地把它排除**（与参考批同型的 `R203`=907.89mm 一致）。
- 新 seed 上 RG 接受且 rgx 有解的点里，`wrist_x_mm` 最大值 = **810.319mm**（点 R351），
  比上界低 7.04mm ⇒ **没有 RG 实际接受却被上界误拒的点**。
- ⇒ R193 在独立 seed 上**复现且无副作用**。

**R147（folded 下界 `min_j2_plus_j3 = -45.527401`）—— 新样本上 0 误拒，但它不是逐支不等式：**

- 新 seed 上，应用该带通后 **FN = 0**（没有出现「RG 接受、rgx 因带通而拒」的点）；参考 seed 上有 3 条
  （R356/R428/R662，控制器接受、rgx 所有分支都落在带外）⇒ 该带在参考样本上就偏紧过。
- 带通**确实被触发**：新样本上带内最靠近边界的点是 `R671`（`J2+J3 = -44.599`，距下界 0.93°）。
- **但**：同一批 RG 接受的点里，raw 首个分支的 `J2+J3` 低到 **-188.478°**（R422）、-181.6°（R079）、
  -167.5°、-163.8°、-161.1°（共 5 条）；参考 seed 上更低到 **-197.612°**（R708，共 8 条）。
  ⇒ 控制器**接受**的位姿里存在 J2+J3 远低于 -45.527° 的解支；
  R147 之所以在这些点上没造成误拒，是因为**另有一支落在带内的解**。
  ⇒ **R147 的真实语义是「解集带通（只保留落在带内的 IK 分支）」，不是「控制器接受面的物理下界」。**

---

## 3. Phase 1 附：端点语义与残差归因

### 3.1 端点审计表（脚本 `endpoint_audit.py`，输入 = RG 真相 + rgx **raw** 跑）

| 批次 | RG 接受且 raw 有解的点里最小 `J2+J3` | RG 接受且 raw 有解的点里最大 `wrist_x_mm` | 越下界点数 | 越上界点数 | FP 数 |
|---|---|---|---|---|---|
| 参考 859（seed 20261215+20261216） | **-197.612°**（R708） | 817.363mm（R193，= 上界本身） | 8（R013/R085/R147/R437/R696/R708/R714/R766） | 0 | 40 |
| 新 859（seed 20261221） | **-188.478°**（R422） | 810.319mm（R351） | 5（R079/R422/R512/R617/R646） | 0 | 30 |

⇒ **两个独立 seed 上「RG 接受点的 raw J2+J3 下探深度」量级一致（-188° vs -198°）**
⇒ 进一步证明 R147 不是控制器侧的物理下界。

### 3.2 跨 seed 的不一致结构一致（不是样本噪声）

| 族 | 参考 859（acc 口径） | 新 859（acc + turn72 口径） | 判定 |
|---|---|---|---|
| 极端桶 turn 构型覆盖缺口 | E553（FP → 被 truth 补丁改 0/AGREE） | E853（FP → turn72 真相下变 0/AGREE） | 同点同现象，**已被 turn_grid_72 实测覆盖** |
| 「过伸展」隐藏包络族 | R151/R288/R721（FP，`J2+J3`=192.9/182.3/224.0） | R464/R587（FP，`J2+J3`=181.9/184.8） | 同族，`model_side` backlog |
| 折叠带过紧族 | R356/R428/R662（FN） | （无） | 参考样本 3 条，新样本 0 条 ⇒ 偶发、样本相关 |

### 3.3 新批 2 条 FP 的静态探针归因（`fp_probe/C2FP137.kl`，零运动）

```
begin C2FP137
fp p=1 id=R464 cnv= 0 inr= 0 s= 15017
fp p=2 id=R587 cnv= 0 inr= 0 s= 15017
end C2FP137
```

⇒ 对 rgx 判可达的关节向量，控制器自己 `J_IN_RANGE=0` 且 `CHECK_EPOS(JOINTPOS)=15017`
（**控制器拒绝该支**）⇒ 真 FP（rgx 侧未建模的隐藏包络），归 `model_side`，
与参考批 `C2FP17` 对 R151/R288/R721 的证据同型。

### 3.4 端点口径的正确措辞（建议写进真源）

- ❌ 「acceptance 端点 R147/R193 是跨 seed 物理边界」——数据不支持：控制器接受 `J2+J3 ≈ -188°` 的解支。
- ✅ 「acceptance 端点 R147/R193 是**跨 seed 复验一致**（参考 seed + 独立新 seed 20261221 两批）的
  **解集带通**：R193 触发且无误拒；R147 在新样本上 0 误拒、在参考样本上 3 条边界个案（已归档 model_side）。
  其作用是**把 rgx 的解集收敛到与控制器一致的分支带**，不是描述控制器接受面的物理不等式。」

---

## 4. Phase 2：全量 859 点 × `turn_grid_72` 重探

### 4.1 规模与执行

- 点集：**冻结 859 点**（`c2_cr14_20261215_s20261215_u20261216`，sha `cb407a13…`），逐点复用、未改一个坐标。
- 定义：8 基型 `{N,F}×{U,D}×{T,B}` × `turns = (0, t5, t6)`，`t5/t6 ∈ {-1,0,1}` ⇒ **72 构型/点**
  （`scripts/rg-probe/C2CHK_TURN.kl`，`CNV_STR_CONF` + `POS(..., cfg)` + `CHECK_EPOS`）。
- 规模：35 批 × 25 点 × 72 构型 = **61,848 次 CHECK_EPOS**；`ktrans.exe` 离线编译 35/35 成功。
- 结果：**35/35 批 PASS**，每批快照 diff=0，全局 diff=0；RG 接受 **146** / 拒 713 / 缺失 0。

### 4.2 与冻结 truth 的逐点比对（关键结论）

| 比对对象 | 接受集 | 差异 |
|---|---|---|
| turn72（实测） vs 冻结 truth（8 构型 + E553 补丁） | 146 vs 146 | **完全相同**（无一条增减）；另有 6 条**被拒**点的错误码从 15018 变 15017（B530/B533/B544/B545/B546/B547，判定不变、原因码变） |
| turn72（实测） vs 未打补丁的 8 构型原始探针 | 146 vs 145 | **唯一差异 = E553：15018 → 0** |

⇒ **E553 的 truth 旁车补丁被全量实测取代**：turn72 探针在 E553 上命中的 8 个构型
（`N U T,0,0,±1`；`F U T,0,±1,±1` 六种）与 2026-12-15 C2ST553 受控静态探针的 8 个命中**逐个一致**
⇒ 原「有界探索口径」的补丁，现在有**全量 859 点实测**背书。

### 4.3 门禁复跑（同一 rgx 侧 + 原归因，逐点一致）

| 报告 | random 一致率 | 全批 | excluded | TP/TN/FP/FN | `gate_g22_pass` |
|---|---|---|---|---|---|
| `report_859_final.json`（2026-12-15 冻结） | 794/800 = 99.25% | 99.302% | 0 | 143/710/3/3 | true |
| `report_turn72_acc_attrib.json`（本轮 turn72 真值） | 794/800 = 99.25% | 99.302% | 0 | 143/710/3/3 | ✅ true |

⇒ **859 个点的 `match` 标签逐点相同（0 处差异）**；快照差异只有 `rg_config_mode`
（`any_standard_config` → `turn_grid_72`）与 `limits_source` 写法。
⇒ **含 turn 位定义在全量 859 点上复现冻结结论 ⇒ 该定义可从「有界探索口径」升为「全量实测口径」。**

---

## 5. 遗留边界（不得抹掉）

1. `turn_grid_72` 固定 `turn1 = 0`：**turn1 ≠ 0 的构型空间本轮未验证**（E553 的 8 个命中构型 turn1 均为 0）。
   要谈「全构型空间权威」仍需 turn1≠0 的网格。
2. 隐藏包络 FP 族未建模：参考批 R151/R288/R721 + 新批 R464/R587（`J_IN_RANGE=0`、`CHECK_EPOS=15017`）
   ⇒ `model_side` backlog，待隐藏包络建模后复核。
3. `J3` 下限口径分歧未决：`J_IN_RANGE=0` vs `CHECK_EPOS(JOINTPOS)=0` 的分歧点（R356/R428/R662 同族）仍在。
4. 单项对拍 ≠ C1 闭合：本体/刀尖碰撞仍无非 GUI 参照，`fully_compared=false` 不变。
5. 快照纪律：本文结论只对 §1 的四元组有效；换机型/换 RG 版本/换 rgx 提交/换点集必须重跑。

---

## 6. 交接：复跑命令（全部在 `D:\roboguide-rust-data\c2-reach\analysis_20261219_issue137\`）

```bash
# 0) 起控制器（只开目标工位，不动其它工位）
cd C:/Users/Eric Jia/roboguide-mcp
python tools/restart_workcell.py RGXCRX02HandlingPRO1 --relaunch

# 1) 认领控制器租约（独占运动位）
cd C:/Users/Eric Jia/roboguide-rust/.cindy-worktrees/vibrant-fermi
python scripts/rg_lease.py take --owner cindy-issue137 --mode motion --minutes 240 \
  --purpose "#137 C2 phase1/phase2"

# 2) 生成批次（Phase1 = 新 seed；Phase2 = 冻结 859 点 + turn_grid_72）
python scripts/c2_probe_any_config.py \
  --dataset <...>/phase1/dataset_c2_cr14_s20261221.json \
  --out <...>/phase1/probe_turn72 --batch 25 --prefix C2P3B --tp-prefix C2P3T \
  --config-mode turn_grid_72
#   编译（每批一个 .pc，落在 kl/ 目录）
cd <...>/phase1/probe_turn72/kl && for f in *.kl; do ktrans.exe "$f"; done

# 3) 跑探针（带守卫 + 断点续跑；已完整的批会 SKIP）
cd <...>/analysis_20261219_issue137
python run_probe.py --probe-dir phase1/probe_turn72 --n-configs 72
python run_probe.py --probe-dir phase2/probe --n-configs 72

# 4) 汇总 + 门禁 + 端点审计
cd C:/Users/Eric Jia/roboguide-rust/.cindy-worktrees/vibrant-fermi
python scripts/c2_rg_from_probe.py --manifest <probe>/batches.json --raw-dir <probe>/raw \
  --points <probe>/c2_points.json --out <probe>/c2_rg.json
python scripts/c2_rg_from_probe.py --probe <probe>/c2_rg.json --out <probe>/rg_points.json
wsl -e bash -lc '/mnt/d/rgx-target/release/rgx c2 report --rgx <rgx>.json --rg <rg>.json \
  --attrib <attrib>.json --limits /mnt/d/roboguide-rust-data/c2-reach/limits_cr14.json \
  --out <report>.json'
#   端点审计（raw 跑 + RG 真相）
wsl -e bash -lc 'python3 <root>/endpoint_audit.py --dataset <ds>.json --rg <rg>.json \
  --rgx <rgx_raw>.json --out <audit>.json'

# 5) 收尾
python scripts/rg_lease.py release --owner cindy-issue137
```

**本轮用到的仓内工具**（Phase 0 已合入 `ce71d87`）：`scripts/c2_probe_any_config.py`
（`--config-mode turn_grid_72`）、`scripts/c2_rg_from_probe.py`（批次汇总 + 续跑）、
`scripts/c2_cross_seed_verify.py`（跨 seed 端点复验）、`scripts/rg-probe/C2CHK_TURN.kl`（72 构型模板）、
`scripts/rg_lease.py`（控制器租约）。仓外新增的小工具（探针运行器、rgx 分块跑、端点审计、FP 探针）
都在本目录：`run_probe.py` / `run_rgx_reach.py` / `endpoint_audit.py` / `merge_sample.py` / `fp_probe/`。

---

## 7. 产出清单

| 路径 | 内容 |
|---|---|
| `phase1/dataset_c2_cr14_s20261221.json` | 独立新 seed 点集（sha `56bf040f…`） |
| `phase1/probe/`、`phase1/probe_turn72/` | 8 构型 / 72 构型两轮探针（`raw/`、`snapshots/`、`parsed/`、`logs/`、`c2_rg.json`） |
| `phase1/rgx_raw_points.json` / `rgx_acc_points.json` | 新 seed 的 rgx 两次跑（raw / acc） |
| `phase1/rg_points.json` / `rg_points_turn72.json` | 新 seed 的 RG 真相（8 / 72 构型） |
| `phase1/verify_cross_seed.json` | `c2_cross_seed_verify.py` 的端点漂移报告 |
| `phase1/report_seed20261221_turn72.json` | **独立新 seed 门禁报告（`gate_g22_pass=true`）** |
| `phase1/attributions_seed20261221.json` | 新 seed 2 条 FP 的 `model_side` 归因（含 C2FP137 探针证据） |
| `phase2/probe/` | 冻结 859 点 × 72 构型探针（35 批 / 61,848 次 CHECK_EPOS） |
| `phase2/report_turn72_acc_attrib.json` | **Phase 2 门禁报告（`gate_g22_pass=true`，与 `report_859_final` 逐点一致）** |
| `phase2/rgx_raw_859_points.json` / `rgx_acc_859_points.json` | 冻结 859 点的 rgx raw / acc 跑 |
| `phase2/endpoint_audit_reference859.json` | 参考批端点审计表 |
| `fp_probe/C2FP137.kl` / `.txt` / `fp_probe_run.py` | 新批 2 条 FP 的静态探针（零运动） |
| `logs/launch_crx02.log`、`logs/phase*_probe.log` | 起控制器与三轮跑批日志 |
