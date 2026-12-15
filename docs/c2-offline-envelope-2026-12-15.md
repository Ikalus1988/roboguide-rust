# C2 离线包络 / 候选窗表 / 待审数据 diff（2026-12-15）

> 状态（2026-12-15 晚更新）：**Planner 已批准，两份 proposed diff 已 apply**（备份在
> `analysis_20261215/review/pre_apply/`；apply 后复算见 §5；原分析中的「待审」字样按当时状态保留）。
> Probe C 已按限定只读范围执行（仅控制点 R147/R315/R193/R402 + 计时，无二分/无网格/无运动），
> 结果见 [`docs/c2-static-probe-plan-2026-12-15.md`](c2-static-probe-plan-2026-12-15.md) §5。
> 门仍未闭：17 条新 FP 未归因、R356/R428 的 J3 口径未对齐。

## 0. 产物路径

- 108 点包络：`D:\roboguide-rust-data\c2-reach\analysis_20261215\envelope_108.json` / `.csv` / `envelope_108_stats.json`
- 候选窗表：`D:\roboguide-rust-data\c2-reach\analysis_20261215\candidate_windows.json`
- 待审数据 diff：`analysis_20261215\review\`
  - `limits_cr14.remove_g13x_provisional.diff`（proposed: `limits_cr14.proposed_no_provisional.json`）
  - `attributions_cr14_20261215_r2.diff`（proposed: `attributions_cr14_20261215_r2.proposed.json`）

## 1. 108 点包络（range: 报告首解几何量，不是全解并集/不是全包络）

范围：`c2_cr14_s20261215` 里 `rgx reachable=108` 的点（86 与 RG 一致可达 + 14 条 base=15017 FP
+ 8 条 base=15018 FP）；列含 `j1..j6 / J2+J3 / elbow_angle_deg / wrist_x_mm / pose / group`。

| 组 | 点数 | J2+J3 range (°) | elbow_angle_deg range (°) | wrist_x_mm range (mm) |
|---|---:|---|---|---|
| AGREE_REACHABLE | 86 | −45.527 … 58.231 | −130.764 … −27.005 | −351.751 … 817.363 |
| FP_15017 | 14 | −58.692 … 51.534 | −143.928 … −33.702 | −59.266 … 874.403 |
| FP_15018 | 8 | −60.000 … 60.000 | −145.236 … −25.236 | 88.949 … 851.051 |

- 校验出一条恒等式（108 点残差最大 7.1e-14）：`elbow_angle_deg = J2 + J3 − 85.236358309...`
  ⇒ 「肘角下界」候选项在关节空间就是 **J2+J3 的下界**，不是 G13X 的对称和窗。
- 边界缺口（仅观测间隙，未实测）：
  - 一致集 elbow 最小 −130.764（R147）；最近的肘部 FP_15017 是 R315 −131.740（差 0.977°）；
  - 一致集 wrist_x 最大 817.363（R193）；最近的伸展 FP_15017 是 826.135（G020/G021，差 8.772 mm）。
- 注意：R356/R428 不在 108 内（它们在旧报告是 outside_limits FN）；它们涉及的 J3=-166/−170 分支
  按本文件 §3 的「口径分歧」**不作有效模型解入库，也不进包络外推**。

## 2. 候选窗表（只列可检验假设，不等于已实测限位）

| 候选 | 规则 | 在 86 一致点 | 在 14 FP15017 | 在 8 FP15018 | 在 4 耦合 FN（B539/R133/R297/R415） | 判定 |
|---|---|---:|---:|---:|---:|---|
| W0 | G13X 和窗 `−61.8 ≤ J2+J3 ≤ 65.82` | 0 误拒 | 0 命中 | 0 命中 | **4/4 误拒** | 撤：不分离 FP 且误拒 4 条 RG 可达 |
| W1 | `elbow_angle_deg ≥ t`，t ∈ (−131.740, −130.764) ⇔ `J2+J3 ≥ t+85.236 ∈ (−46.504, −45.527)` | 0 误拒 | 7 命中（folded） | 2 命中 | 0 误拒 | 待实测；贴近 def 肘角 −130 边 |
| W2 | `wrist_x_mm ≤ t`，t ∈ (817.363, 826.135) | 0 误拒 | 6 命中（extended） | 2 命中 | 0 误拒 | 待实测；需查是否真实机械/腕心包络 |
| W3 | W1 ∧ W2 | 0 误拒 | 13 命中（只漏 R027） | 4 命中 | 0 误拒 | 待实测；仍有 R027 + A 组 4 条不能解释 |

- 这四列只说明在 108+6 个**首解样本**上的区分度；不得写成「CR-14 真实限位就是这些值」。
- Probe C 建议先用控制点验证（`CHECK_EPOS(JOINTPOS)`）：
  - 已知好 `[0,20,20,0,30,0]`（T03 真机到位；J2+J3=40, elbow=−45.24, wrist_x=583.19）；
  - 下界两侧：R147（接受；elbow −130.764 / J2+J3 −45.527）vs R315（拒绝；−131.740 / −46.504）；
  - 伸展两侧：R193（接受；wrist_x 817.363）vs R402（拒绝；874.403，另有 G020/G021 826.135）；
  - 计时试点先度量单次 `CHECK_EPOS(JOINTPOS)` 耗时，再决定每 J2 二分找 J3 边界（不跑 4032 网格）。
- Probe C 的每个被接受支需一并输出：该支的 `$PARAM_GROUP[1].$LOWERLIMS/UPPERLIMS`、
  `$LOWERLIMSDF/UPPERLIMSDF`、`$MRR_GRP[1].$LOWERLIMS/UPPERLIMS`（存在则读）及是否读取 $SOFT_LIM。
  > 备注：本机 sysvar_catalog（840 个变量）里**没有 $SOFT_LIM**；`$LOWERLIMSDF/$UPPERLIMSDF`
  > 只出现于 UI JS 引用、无释义；CHECK_EPOS/J_IN_RANGE 在本地目录无描述，故必须在控制器实读确认。

## 3. J3 口径分歧（Probe B 观察，暂定未对齐）

- Probe A（PR #58 之前的静态探针）：8 组标准构型 `CNV_STR_CONF` 全 `cnv=0`、`CNV_CONF_STR` 逐字回环；
  `config_data` 八值互异：NUT=805306368、NUB=536870912、NDT=268435456、NDB=0、
  FUT=−1342177280、FUB=−1610612736、FDT=−1879048192、FDB=−2147483648。
  （只证明编码/构造与互异；B540 只说明至少一组返回 0，**不外推全包络**。）
- Probe B（`raw\C2STRB2.txt`）：
  - R356/R428 两姿态在标准 8 构型下：NDB=0、FDB=0，其余 6 组=15017；
    旧 base=NUT(805306368)=15017，旧 zero=0=NDB=0。
  - J1 sweep `-169,-169.5,-169.9,-170.0` → `J_IN_RANGE=1` 且 `CHECK_EPOS(JOINTPOS)=0`；
    `-170.1,-170.5,-171` → `J_IN_RANGE=0` 且 `CHECK_EPOS(JOINTPOS)=15017`。
  - NDB/FDB 的 FDB 支（R356 J3=−166.1671，R428 J3=−170.3135）被 `CHECK_EPOS(JOINTPOS)` 判 0，
    但 `J_IN_RANGE=0`；当前 `$MRR_GRP[1].$LOWERLIMS[3]` 与 `$PARAM_GROUP[1].$LOWERLIMS[3]`
    实读都为 −2.439795 rad = **−139.79°**（snapshot_pre.json）。**两者真相源不同，未对齐前
    R356/R428 不得当有效模型解入库/不外推包络**；需 Probe C 读检查各限位变量组。
- 归因改写（proposed diff）：R356/R428 从旧「单轴限位/IK 分支差异（model_side）」改为
  **旧 candidate_set 覆盖/前处理漏解（sample_side）**：旧 candidate 表含 base=NUT/zero=NDB但漏 FDB，
  实测标准 8 构型中 NDB/FDB 均可达；修复是 any_standard_config 覆盖 NDB/FDB。J3 口径分歧作为
  待对齐附注，不当作有效解。

### 3.1 待审 diff 1：撤 G13X provisional（未 apply）

```diff
--- limits_cr14.json
+++ limits_cr14.proposed_no_provisional.json
@@ -26,17 +26,6 @@
         360.0003
       ]
     ],
-    "couplings": [
-      {
-        "coeffs": {
-          "j2": 1.0,
-          "j3": 1.0
-        },
-        "min": -61.8,
-        "max": 65.82,
-        "source": "provisional: G13X 实测窗口(2026-12-01)，CR-14iA/L 同为 parallel_link 但未单独实测，首轮基线暂用"
-      }
-    ],
     "source": "RGXCRX01HandlingPRO1:$MRR_GRP[1].$LOWERLIMS/$UPPERLIMS (rad->deg, read 2026-12-14)"
   }
 }
```

### 3.2 待审 diff 2：R356/R428 归因改写（未 apply）

```diff
--- attributions_cr14_20261215_r2.json
+++ attributions_cr14_20261215_r2.proposed.json
@@ -275,8 +275,8 @@
    "best_ori_deg": 0.0
   },
   "R356": {
-   "category": "model_side",
-   "evidence": "rgx=none? outside_limits（单轴限位拒收）但 RG=0：无任何限位时的解 J1=-172.9° 超出 J1 软限 ±170° ⇒ 两侧对单轴限位/IK 分支口径差异（model_side），joints=[-172.9, 37.9, -33.5, 28.9, -53.4, 17.6]",
+   "category": "sample_side",
+   "evidence": "旧 candidate_set_scan 口径造成候选生成/前处理漏解（不是 IK 漏支）：旧 base=NUT(805306368)、zero=0=NDB，FDB(-2147483648) 未在旧候选表内；Probe A 实测标准 8 构型 config_data 中 NDB/FDB 均在；Probe B 实测 R356 位姿在标准 8 构型下 NDB=0、FDB=0（其余 6 组=15017；旧 base=NUT=15017、旧 zero=NDB=0） ⇒ RG 真值可达；修法=any_standard_config 覆盖全部 8 标准构型（替代 candidate_set_scan）。⚠ 口径分歧待对齐：CHECK_EPOS 接受的 NDB/FDB 支 J3 约为 -166.17/-170.31，而 J_IN_RANGE=0（$PARAM_GROUP[1].$LOWERLIMS[3]=-139.79）；对齐前该两点不作有效模型解入库，也不外推包络。旧首解 joints=[-172.9378, 37.923, -33.5162, 28.9133, -53.4185, 17.6216] 仍仅作旧主支记录（J1 超 ±170）。",
    "joints_deg": [
     -172.9378,
     37.923,
@@ -369,8 +369,8 @@
    "best_ori_deg": 0.0
   },
   "R428": {
-   "category": "model_side",
-   "evidence": "rgx=none? outside_limits（单轴限位拒收）但 RG=0：无任何限位时的解 J1=-178.1° 超出 J1 软限 ±170° ⇒ 两侧对单轴限位/IK 分支口径差异（model_side），joints=[-178.1, 25.0, -26.5, 88.3, 89.4, 127.0]",
+   "category": "sample_side",
+   "evidence": "旧 candidate_set_scan 口径造成候选生成/前处理漏解（不是 IK 漏支）：旧 base=NUT(805306368)、zero=0=NDB，FDB(-2147483648) 未在旧候选表内；Probe A 实测标准 8 构型 config_data 中 NDB/FDB 均在；Probe B 实测 R428 位姿在标准 8 构型下 NDB=0、FDB=0（其余 6 组=15017；旧 base=NUT=15017、旧 zero=NDB=0） ⇒ RG 真值可达；修法=any_standard_config 覆盖全部 8 标准构型（替代 candidate_set_scan）。⚠ 口径分歧待对齐：CHECK_EPOS 接受的 NDB/FDB 支 J3 约为 -166.17/-170.31，而 J_IN_RANGE=0（$PARAM_GROUP[1].$LOWERLIMS[3]=-139.79）；对齐前该两点不作有效模型解入库，也不外推包络。旧首解 joints=[-178.1313, 25.025, -26.5014, 88.2696, 89.3912, 127.0338] 仍仅作旧主支记录（J1 超 ±170）。",
    "joints_deg": [
     -178.1313,
     25.025,
```

## 4. 下一步（原计划；复核与执行结果见 §5）

1. planner 复核 §3.1 的 G13X 移除 diff 与 §3.2 归因 diff；批准后 apply 到数据目录并重跑
   `rgx c2 report` 归档（当前不动原文件）。
2. Probe C 按 §2 控制点/计时试点/二分跑，顺带输出接受支限位值；随后才重跑 G2.2 第二轮。


## 5. Planner 批准后 apply 与复算（2026-12-15 晚）

### 5.1 已 apply 的数据文件（原文件备份在 `review/pre_apply/`）

- `limits_cr14.json`：删除 CR-14iA/L 的 G13X provisional `couplings` 块；其余 joints/source 未动；
  与既有 `limits_cr14_nocoupling.json` 的 joints 语义一致。sha256 = `a5e83ee8a416679e482c6fcfc09361ca0a6e3eaf6d5835e8051b57ca5144c23b`。
- `attributions_cr14_20261215_r2.json`：R356/R428 由 `model_side` 改为 `sample_side`（保留 J3 口径
  分歧附注、旧首解 joints 仍只作记录）。sha256 = `74bf79fc548d0d425aff06530a79f21c7955e5e27c165b1ccfc35552ab64154c`。
- 原文件备份：`analysis_20261215/review/pre_apply/{limits_cr14.json,attributions_cr14_20261215_r2.json}`。

### 5.2 apply 后复算（559 点，`rgx` release @2dc06eb）

- 输入：冻结集 559 点 + apply 后 `limits_cr14.json`（`limits_applied=true`, `couplings_applied=false`）。
- 计数变化：
  - 旧（带 G13X 耦合）：TP 86 / FP 22 / FN 6 / TN 445；
  - 新（无耦合窗）：TP 90 / FP 39 / FN 2 / TN 428。
- **零新增误拒 / 耦合误拒清零**：86 个原一致可达点全部仍 `reachable`；
  原 4 条耦合误拒（B539/R133/R297/R415）转为 TP；剩 2 条 FN 仅 R356/R428（J3 口径未对齐，未决）。
- 负向变化：FP 22→39 —— 17 条原 `outside_limits` 且 RG 非 0 的点在无耦合窗后变成 `reachable`；
  它们是待归因的新 FP，不是误拒。`rgx c2 report` 因此仍 gate-fail（并缺 17 条归因），
  报告仅作复算记录：`reports/c2_cr14_20261215_nocoupling_after_apply.json`；不得宣称门已闭。
