# #87 歧义机型（J4/J6 共轴）解析雅可比提速 benchmark（2026-12-17）

> 挂载：Issue #87（Refs #2）。分支 `cindy/ik-ambiguous-analytic`（原自 `origin/main 44d5c24`，已 rebase 到 `origin/main b407cb2`；PR #99）。
> 范围：只动 `crates/rgx-kin/src/{ik.rs,fk.rs}` + 本记录/交接/记忆；**不做 P3 Pieper 解析解**，
> 不碰控制器/实机/发版/标定数据/厂商 def 入库。

## 一、改动要点

- `ik.rs`：去掉 `ik::solve` / `solve_from_with_residual` 对
  `PreparedModel::has_ambiguous_joints()` 的**整函数级**旧数值差分回退（原 `:386` / `:499`）。
  歧义机型（330L/280L J4/J6 共轴）默认走解析几何雅可比；保留
  `RGX_IK_NUMERIC_JACOBIAN=1`（`IkOptions::numeric_jacobian`）旧 7× 前向差分回退。
- `fk.rs`：`PreparedModel` 保存 `indistinguishable_joint_groups` 结果（暴露 `ambiguous_groups()`；
  `has_ambiguous_joints()` 仍可用），为理解歧义组留出元数据；不改变 FK 算术。
- `ik.rs` 混合快路径：
  - 解析路径每个迭代只做一次 `Pose → Mat4`（`residual_from_pose_with_mat`），残差算术顺序不变；
  - 歧义机型某个种子解析迭代 `NotConverged`（通常近奇异/未收敛）时，同一颗种子用旧数值差分重试一次
    （`solve_seed_with_fallback`）；成功则采纳，失败保留原误差信息；
  - 其余情况（包括 J4/J6 列相关的奇异面本身）解析雅可比照常使用：`JᵀJ + λ²I` 阻尼可逆，
    解析列与中心差分在奇异列上同样 <1e-6 相对误差（见下）。

## 二、歧义机型解析雅可比 vs 数值差分的定量定位

- 在 330L 等效/def 零位，J4/J6 共线 ⇒ 位姿只定下 `J4+J6`（或 `J4−J6`），
  J4/J6 雅可比列相关（J5=0/±180 时共线）。旧 `solve_seed` 在 J4/J6 共轴奇异面上
  用 0.01° 前向差分（截断误差 ~3.5e-4）代替精确解析列；对一般位姿两者都能收敛，
  但沿 `J4+J6=const` 的零空间，**任意拆分（J4 多少 / J6 多少）都是同一个物理位姿**，
  数值差分与解析雅可比在残余容差内到达的拆分可以差 0.05°–0.3°（等价类口径不变）。
- 新单测 `ik::jac_verify_tests::analytic_jacobian_matches_central_diff_on_ambiguous_wrist_1000_poses`
  在仓内合成球腕夹具 `tests/fixtures/wrist_spherical-3d.def`（无厂商数据，J4/J6 共线，
  `has_ambiguous_joints()==true`）上随机 1000 组关节角（每 10 个显式含 J5=0 / 180 / 0.2° 奇异面），
  解析几何雅可比 vs 中心差分逐项 `<1e-6`（绝对值小时 `<1e-5`）。
- 等价性实测（本机有真源，非跳过）：
  - `bulk330l_all.jsonl --require-arrived` 1226 点，`--model M-900iB_330L`：
    `found_in_branch=1226` 不变；**等价类口径 `rate_equiv=0.9371941272430668` 逐位不变、
    `matched_equiv=1149` 不变**；`pass=false` 口径不变（330L 本机 U/D 恒 U 的已知上限）。
    严格口径因零空间拆分约定漂移：`matched 808→813`、`selection_hits 853→847`
    （仅影响 J4/J6 任意拆分下的 oracle/诊断统计，不影响可达性/选支门禁口径）。
  - `bulk330l_all.jsonl --equiv model_m900ib330l_local.json`（`EquivModel` 仍走旧路径）：
    **与基线逐字节相同**（`cmp` 过）。
  - `280L` 留出 `scripts/g31_2_holdout.sh`（`--equiv model_m900ib280l.json`）：
    **test 32/32 = 100.0% PASS**（等价类门 ≥95%；严格 23/32，机器歧义 23）。
  - `reach --poses` 1226 点（bulk330l 到位目标）：新默认与旧数值路径
    **verdict 1226/1226 全 same（reachable 1226 vs 1226，verdict_diff=0）**。
  - 双跑 JSON：同命令双跑 `cmp` 逐字节一致（无计时字段、无随机性）。

## 三、性能门（Release，WSL2 6 逻辑核，5 次中位）

机器指纹：`WSL2`，`Intel(R) Core(TM) i9-13900H`（3 核 × 2 HT = 6 逻辑 CPU），`rustc 1.98.0`，
`CARGO_TARGET_DIR=/mnt/e/rgx-target-pk`，`--release`，CLI wall（含进程启动）。

命令（330L def 模型，歧义模型解析雅可比路径）：

```bash
RGX_BIN=/mnt/e/rgx-target-pk/release/rgx
D=/mnt/d/roboguide-rust-data/kin_calib
# 新路径（默认解析/混合）
"$RGX_BIN" kin selrate --samples "$D/bulk330l_all.jsonl" --model M-900iB_330L \
  --convention "$D/config_convention_local.json" --require-arrived --json > new.json
# 基线 = origin/main 在该歧义机型的旧数值路径（同一二进制 RGX_IK_NUMERIC_JACOBIAN=1，
# 已核对与旧基线 JSON 逐字节一致）
RGX_IK_NUMERIC_JACOBIAN=1 "$RGX_BIN" kin selrate --samples "$D/bulk330l_all.jsonl" \
  --model M-900iB_330L --convention "$D/config_convention_local.json" \
  --require-arrived --json > base.json
```

| 轮次 | 新默认（ms） | 旧数值基线（ms） |
|---|---:|---:|
| 1 | 608 | 2100 |
| 2 | 645 | 2073 |
| 3 | 780 | 2452 |
| 4 | 612 | 2099 |
| 5 | 595 | 2259 |
| **中位** | **612** | **2100** |

- 加速：**2100 / 612 = 3.43×**（要求较 origin/main ≥2.5×，目标 ≤1.0s；中位 0.612s）。
- CPU user 中位也约 4×（~2.7s vs ~11.4s），说明不是靠并行调度偶然；
- 等价类/可达性口径零退化见 §二；严格诊断统计差异仅来自 J4/J6 零空间任意拆分。

## 四、回退与边界

- `RGX_IK_NUMERIC_JACOBIAN=1`：旧 7× 数值差分，本机 `cmp` 与旧基线 JSON 逐字节一致（保留）。
- `RGX_IK_NO_EARLY_STOP=1`：`reach` 全扫回退路径不变。
- `EquivModel`（`--equiv`）没有 `prepared_robot()` 预编译快核，仍走旧数值路径（本次未改
  `equiv.rs`，避免 280L 留出/等效模型口径扰动）；本 benchmark 的提速对象是 def 链
  `PreparedModel`（330L/280L 歧义机型的解析雅可比天花板）。
- 真值语料可得性：本机 `/mnt/d/roboguide-rust-data/kin_calib/` 有
  `bulk330l_all.jsonl`（1283 行，到位 1226）、`bulk280l_all_clean.jsonl`（76 行）、
  `model_m900ib330l_local.json` / `model_m900ib280l.json` / `config_convention_local.json`；
  `golden` 真源目录本机不存在 ⇒ `rgx golden selfcheck` 语料门 SKIP（不算 PASS，按仓规如实标注）。
- 合成兜底测试：`tests/fixtures/wrist_spherical-3d.def`（球腕 J4/J6 共线）用于 1000 位姿
  解析 vs 中心差分单测；`wrist_offset-3d.def` 用于无歧义新旧路径收敛单测。

## 五、证据补全（2026-12-18）：330L `selection_hits 853→847` 的逐行溯源
> 挂载审计 `AUDIT-GEMINI-2026-12-17-2305.md` [RUST-P3-3]。数据真源为采集机库存的 `D:\roboguide-rust-data\kin_calib\bulk330l_all.jsonl`（1283 行，`--require-arrived` 取 1226 行）；模型为 ROBOGUIDE 本机库 `M-900iB_330L-3d.def`，约定 `config_convention_local.json`（真源/模型不入库）。本节所有数字由实跑 JSON 对拍产生，不估算、不编造。
### 5.1 复跑命令（#99 提交 `7870b9c`）
```bash
# 用 #99 原提交建临时 worktree 并编译（不污染工作分支）
git worktree add --detach <tmp> 7870b9c
(cd <tmp> && cargo build -p rgx-cli)
D=/mnt/d/roboguide-rust-data/kin_calib
DEF="/mnt/c/ProgramData/FANUC/ROBOGUIDE/Robot Library/M-900iB_330L-3d.def"
RGX=<tmp>/target/debug/rgx
# 新默认（解析雅可比）
"$RGX" kin selrate --samples "$D/bulk330l_all.jsonl" --model "$DEF" \
  --convention "$D/config_convention_local.json" --require-arrived --json > new99.json
# 旧数值基线（同一二进制）
RGX_IK_NUMERIC_JACOBIAN=1 "$RGX" kin selrate --samples "$D/bulk330l_all.jsonl" \
  --model "$DEF" --convention "$D/config_convention_local.json" \
  --require-arrived --json > base99.json
```
| 输出（#99，`7870b9c`） | `found_in_branch` | `matched` | `selection_hits` | `tiebreak_hits` | `rate_equiv` | `matched_equiv` |
|---|---:|---:|---:|---:|---:|---:|
| 旧数值基线（`RGX_IK_NUMERIC_JACOBIAN=1`） | 1226 | 808 | 853 | 853 | 0.9371941272430668 | 1149 |
| 新默认（解析雅可比） | 1226 | 813 | 847 | 847 | 0.9371941272430668 | 1149 |

### 5.2 逐行对拍（`selected_is_oracle` 翻转 36 行）
- `selection_hits` 的 **净值** 是 `853 → 847`（**−6**）：逐行对拍实际是 **36 行** `selected_is_oracle` 翻转 = **21 行 T→F（失去 oracle）+ 15 行 F→T（获得 oracle）**，`21 − 15 = 6`。审计意见里的「6 个样本」是净值；下表把全部 36 行（含 1-based 原始数据行号）列出，避免只挑净值行造成选择性列账。
- 共同不变量：36 行的 `|Δ(J4+J6)| = |(J4+J6)_旧 − (J4+J6)_新|` **最大仅 `1.722e-06°`**（全部 < 2e-6°），而单轴 `J4`/`J6` 拆分最大移动 `168.689191°` / `168.689191°`；等价类口径 `joint_err_equiv_deg` 全部 ≤ `2.321e-05°`（`matched_equiv=1149` 逐位不变，`rate_equiv=0.9371941272430668` 逐位不变）。⇒ 差异来自 J4/J6 共轴零空间的任意拆分（同一物理位姿），不是轨迹/选支退化。
- 附带口径：严格 `matched`（默认 `joint_tol_deg=1.0`、`pos_tol_mm=1.0`）从 `808→813`（+5），逐行是 17 行 F→T / 12 行 T→F（29 行翻转；`matched_equiv` 不变 1149）。`selected_is_oracle` 与 `matched` 是两把尺，不可混算。

| 行号 | 样本 id | `selected_is_oracle` | 旧 J4 / J6 (°) | 新 J4 / J6 (°) | `\|Δ(J4+J6)\|` (°) | `joint_err_deg` 旧→新 (°) | `joint_err_equiv_deg` 旧→新 (°) | `diagnosis` 旧→新 |
|---:|---|---|---:|---:|---:|---:|---:|---|
| 270 | `m_axis_0004` | T→F | 0.535386 / 29.864608 | 5.946863 / 24.453130 | 6.821e-12 | 0.535392 → 5.946870 | 1.025e-05 → 1.024e-05 | ok → selection |
| 273 | `m_axis_0007` | F→T | 18.391339 / 6.758655 | 22.055214 / 3.094780 | 6.139e-12 | 6.758661 → 3.094786 | 1.165e-05 → 1.165e-05 | selection → mismatch |
| 297 | `m_axis_0101` | T→F | -46.546767 / -3.603231 | -46.524395 / -3.625602 | 6.399e-11 | 3.603233 → 3.625605 | 2.290e-06 → 2.290e-06 | mismatch → selection |
| 301 | `m_axis_0105` | T→F | 34.323089 / 2.646904 | 24.494715 / 12.475278 | 5.195e-08 | 2.646911 → 12.475285 | 8.410e-06 → 7.751e-06 | mismatch → selection |
| 303 | `m_axis_0107` | F→T | 60.247578 / 33.302421 | 91.775000 / 1.775000 | 1.033e-06 | 33.302422 → 1.775000 | 3.812e-06 → 3.916e-06 | selection → mismatch |
| 331 | `m_axis_0205` | F→T | -2.316749 / -2.033249 | -0.012352 / -4.337646 | 4.722e-08 | 2.316751 → 0.012354 | 1.573e-06 → 2.176e-06 | selection → ok |
| 338 | `m_axis_0212` | T→F | 3.283283 / 2.076718 | 0.110571 / 5.249430 | 1.005e-09 | 2.076718 → 5.249430 | 6.531e-06 → 6.728e-06 | mismatch → selection |
| 356 | `m_axis_0300` | F→T | -9.057654 / -16.942346 | -0.330450 / -25.669550 | 1.059e-08 | 9.057654 → 0.330450 | 3.504e-06 → 3.504e-06 | selection → ok |
| 390 | `m_axis_0404` | F→T | 4.877202 / 22.802798 | 0.288579 / 27.391421 | 5.643e-08 | 4.877202 → 0.288579 | 2.746e-06 → 3.806e-06 | selection → ok |
| 392 | `m_axis_0406` | F→T | 0.874216 / 0.525786 | 0.694648 / 0.705353 | 1.819e-12 | 0.874216 → 0.694648 | 1.974e-06 → 1.926e-06 | selection → ok |
| 400 | `m_axis_0414` | F→T | -5.438263 / -2.161743 | -7.509811 / -0.090195 | 1.696e-08 | 2.161743 → 0.090195 | 6.472e-06 → 6.455e-06 | selection → ok |
| 420 | `m_axis_0504` | T→F | -11.909410 / -1.200590 | -10.839962 / -2.270038 | 1.952e-11 | 1.200590 → 2.270038 | 1.528e-06 → 1.568e-06 | mismatch → selection |
| 424 | `m_axis_0508` | F→T | 20.748302 / 1.671696 | 21.909643 / 0.510355 | 2.487e-14 | 1.671698 → 0.510357 | 1.831e-06 → 1.831e-06 | selection → ok |
| 435 | `m_axis_0519` | F→T | 13.171424 / 103.248576 | 0.435580 / 115.984420 | 5.834e-09 | 13.171424 → 0.435580 | 4.923e-06 → 4.702e-06 | selection → ok |
| 436 | `m_axis_0520` | T→F | -53.197259 / -0.612758 | -45.990719 / -7.819298 | 1.369e-08 | 0.612758 → 7.819298 | 1.662e-05 → 1.663e-05 | ok → selection |
| 459 | `m_axis_0613` | T→F | -36.026542 / -2.173462 | -22.278343 / -15.921662 | 1.318e-06 | 2.173462 → 15.921662 | 6.321e-06 → 7.390e-06 | mismatch → selection |
| 468 | `m_axis_0622` | F→T | -46.081817 / -45.008181 | -0.000004 / -91.089994 | 1.432e-08 | 46.081819 → 0.000006 | 2.259e-06 → 1.808e-06 | selection → ok |
| 540 | `m_axis_0904` | T→F | 72.181238 / 0.258767 | 43.582684 / 28.857320 | 5.359e-08 | 0.258767 → 28.857320 | 4.354e-06 → 4.300e-06 | ok → selection |
| 861 | `m_pair_0052` | T→F | 2.133801 / 1.156200 | 1.579410 / 1.710591 | 5.093e-09 | 1.156200 → 1.710591 | 3.947e-06 → 3.539e-06 | mismatch → selection |
| 873 | `m_pair_0064` | F→T | -49.618964 / -40.461039 | -0.374871 / -89.705134 | 1.722e-06 | 49.618964 → 0.374871 | 6.474e-06 → 5.341e-06 | selection → ok |
| 910 | `m_pair_0161` | F→T | -45.396232 / -19.703770 | -1.576468 / -63.523537 | 1.449e-06 | 45.396232 → 1.576468 | 2.747e-06 → 4.196e-06 | selection → mismatch |
| 954 | `m_pair_0265` | T→F | -140.681024 / -0.658978 | -6.960505 / -134.379496 | 5.078e-08 | 0.658978 → 134.379496 | 2.019e-06 → 2.732e-06 | ok → selection |
| 1007 | `m_pair_0438` | T→F | 140.703697 / 0.266296 | 128.735978 / 12.234015 | 2.553e-08 | 0.266303 → 12.234022 | 7.198e-06 → 7.223e-06 | ok → selection |
| 1025 | `m_pair_0456` | T→F | 77.486700 / 2.403304 | 72.571123 / 7.318881 | 1.211e-07 | 2.403304 → 7.318881 | 4.067e-06 → 4.188e-06 | mismatch → selection |
| 1029 | `m_pair_0460` | F→T | 173.180404 / 0.849573 | 173.489289 / 0.540688 | 1.015e-09 | 0.849596 → 0.540711 | 2.321e-05 → 2.321e-05 | selection → ok |
| 1031 | `m_pair_0462` | T→F | 6.813504 / 101.236497 | 7.434296 / 100.615705 | 2.147e-08 | 6.813504 → 7.434296 | 3.341e-06 → 3.723e-06 | mismatch → selection |
| 1045 | `m_pair_0536` | T→F | -42.551218 / -1.468783 | -36.864611 / -7.155390 | 1.489e-08 | 1.468783 → 7.155390 | 1.414e-06 → 1.215e-06 | mismatch → selection |
| 1057 | `m_pair_0548` | T→F | 1.264331 / 126.825661 | 23.727814 / 104.362178 | 3.183e-12 | 1.264339 → 23.727822 | 9.168e-06 → 9.116e-06 | mismatch → selection |
| 1059 | `m_pair_0550` | T→F | 2.916513 / 79.723489 | 31.085864 / 51.554138 | 2.207e-09 | 2.916513 → 31.085864 | 4.461e-06 → 4.762e-06 | mismatch → selection |
| 1066 | `m_pair_0557` | T→F | 1.292981 / 119.307012 | 6.379002 / 114.220991 | 4.104e-11 | 1.292988 → 6.379009 | 7.248e-06 → 7.248e-06 | mismatch → selection |
| 1130 | `m_pair_0741` | T→F | -3.492145 / -102.667859 | -8.430652 / -97.729352 | 3.162e-09 | 3.492145 → 8.430652 | 5.497e-06 → 5.793e-06 | mismatch → selection |
| 1138 | `m_pair_0749` | F→T | -5.807399 / -169.202603 | -174.496591 / -0.513412 | 2.507e-10 | 169.202603 → 0.513412 | 5.957e-06 → 5.956e-06 | selection → ok |
| 1139 | `m_pair_0750` | F→T | -47.947189 / -39.212814 | -63.028608 / -24.131395 | 7.029e-07 | 39.212814 → 24.131395 | 5.976e-06 → 3.156e-06 | selection → mismatch |
| 1170 | `m_pair_0841` | T→F | -0.199370 / -89.240625 | -0.484508 / -88.955487 | 2.664e-08 | 0.199375 → 0.484513 | 5.213e-06 → 5.240e-06 | ok → selection |
| 1181 | `m_pair_0852` | T→F | 1.711753 / 160.798241 | 154.971648 / 7.538346 | 2.451e-07 | 1.711759 → 154.971654 | 5.493e-06 → 5.248e-06 | mismatch → selection |
| 1230 | `m_pair_0961` | T→F | 1.568544 / 70.441456 | 45.856738 / 26.153262 | 7.928e-08 | 1.568544 → 45.856738 | 6.491e-06 → 6.105e-06 | mismatch → selection |

### 5.3 现行 `origin/main`（`899871f`；含 #104/#105/#106，其后 #109 仅文档/头注、代码不变）复跑对照
- 旧数值基线（`RGX_IK_NUMERIC_JACOBIAN=1`）与 #99 完全相同：`matched=808`、`selection_hits=853`、`tiebreak_hits=853`、`rate_equiv=0.9371941272430668`、`matched_equiv=1149`。
- 新默认在现行 main 上：`matched=814`（+1）、`selection_hits=848`（比 #99 的 847 +1）、`matched_equiv=1149`、`rate_equiv=0.9371941272430668`；与 #99 新默认相比仅 **1 行** `selected_is_oracle` 翻转：第 1000 行 `m_pair_0431`（False→True，`joint_err_deg` 5.206487→0.518500）。
- 该 1 行差异来自 #104（RUST-P1-1 非收敛种子数值回退），其余 #104/#105/#106 未改 `rate_equiv`/`matched_equiv`。⇒ 引用本文 §二「853→847」时应以 `7870b9c` 快照为准；在现行 main 直接复跑是 **853→848**（净值 −5，方向与机制相同）。
- 可复现性：JSON 双跑逐字节一致（无计时/随机字段）；上表行号按原始 `bulk330l_all.jsonl` 1-based（含空行也计入行号），id 与 JSON `rows[].id` 一致。
