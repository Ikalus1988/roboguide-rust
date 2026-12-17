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
