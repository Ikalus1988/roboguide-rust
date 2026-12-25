# CHANGELOG — rgx（roboguide-rust）

> 本仓按 [Keep a Changelog](https://keepachangelog.com/) 口径记录变更；
> 版本发布说明另见 `docs/release-notes/`。每条变更尽量附可复跑的验证证据。

## [Unreleased]

### Added

- **`rgx-kin::traj` 类型加性切片：`Speed::Percent` / `CntPolicy::Blend` 变体（#R1）**
  `traj::Speed` 新增 `Percent(f64)`（J 运动 FANUC `%` 口径，`duration_s` 报
  `TrajError::PercentNeedsEnvelope`，需 opt-in `Move::duration_with_envelope(&SpeedEnvelope)`
  经包络换算）；`traj::CntPolicy` 新增 `Blend`（`sample_with` 报 `TrajError::BlendNeedsModel`，
  真混合采样待模型）。给二者补 `Display`。`Seconds`/`MmPerSec` 的时长/采样逐位不变，`sample_with`
  签名不变。**对外 semver 提示**：给 public `traj::Speed`/`CntPolicy` 加变体属 breaking change
  （下游 exhaustive `match` 需补 arm；内部可控）。
- **`rgx compat scan --baseline` 回归判定 + release-gate 第 11 门（#284）**
  `rgx compat scan` 新增 `--baseline <json>`：与登记基线（schema `rgx/compat-baseline/v0.1`）
  逐份比对，新增拒收（基线 `loadable=true` → 现状 `false`）> 0 即 `exit 1`；`--json` 追加
  `baseline_diff`（`added` / `missing` / `new_rejects` / `resolved_rejects` / `changed` / `summary`）。
  坏基线 / 全缺失不假绿。`scripts/gate_core.py` 第 11 门改调 `rgx compat scan --baseline --json`
  （Python 只编排/呈现，判据在 Rust 侧单一实现），语料/基线缺仍 SKIP（`--require-corpus` 判 FAIL）。
- **`rgx reach --frames`：非零 UF/UT 的 C2 对拍（#285）**
  `rgx reach` 接入 `--frames <file>`，与 `rgx check` 共用同一 `load_frames` 解析器与
  `program::ls_targets_with_prs_and_frames` 取点口径（先 UF 后 UT，再对笛卡尔目标求解）；
  帧表缺失/坏文件按输入错 `exit 2`（fail-closed，不静默按 UF=0 算）；`--json` 时帧表说明走
  stderr，stdout 仍是单个纯 JSON。

### Tests

- **issue #5（G2.1 碰撞判对 — 穷举 + 实时双模式）：新增离线随机 fuzz 回归**
  `crates/rgx-geom/tests/realtime_fuzz.rs`（仅新增测试，不改生产代码 `collide.rs`）。
  - 固定 seed `0xC0FFEE` 的确定性 splitmix64 生成 **N = 256** 组用例
    （≥ 200）；每组 = 随机小网格对（z=0 平面 2..=3 顶点栅格，2/4/8 个三角形）×
    随机间距 gap（`0.0/0.05/0.2/0.5/1.0/1.5/2.0`）× 随机相对摆位（平移 + 随机轴角旋转）。
  - 每组同时跑 `colliding_pairs_exhaustive` 与 `colliding_pairs_realtime`，断言返回的
    碰撞对集合**完全相等**（realtime 不得漏报、不得多报）。
  - 反空转断言：256 组中实测 **131 组发生碰撞、累计 1499 个碰撞对**（阈值 ≥ 20）。
  - **反假绿负控（红→绿）**：临时把 `bvh::candidate_pairs` 的剪枝条件
    `sep > 0.0 && sep >= gap` 改成 `sep > 0.0`（丢掉 gap 条件 ⇒ 过度剪枝/漏剪），
    新测试立即变红（`case#0: realtime 漏报 (1, 0)（gap=1.5…）`）；还原后全绿。
  - 验证：`cargo test -p rgx-geom`（全部）与
    `cargo test -p rgx-geom --test realtime_fuzz` 全绿；`cargo fmt -p rgx-geom --check`、
    `cargo clippy -p rgx-geom --tests -- -D warnings` 干净。
  - **边界（未变）**：真连杆网格（`.csb` 本体 / 连杆 STL ↔ 关节绑定）仍受 **D6**
    约束（`docs/error-bands.md` D6：owner/data-gate —— 缺真机连杆网格资产），本 fuzz
    只强化**合成夹具**下的双模式一致性，不改变判据口径，也不代表真机本体无干涉。

## [v0.2.2] - 2026-12-26

### Fixed

- **撤销 `rgx compat` 的 `prog_name_underscore` 误拒（#275 / #277，提交 `a6fa6c7`）**
  v0.2.1 的 `rgx compat` 曾把 `/PROG` 名含下划线的 `.ls` 判为不可装载，依据不成立。
  修复提交 `a6fa6c7`（#277）已并入 `main`，移除该规则，`rgx compat ls/scan` 恢复接受含下划线的
  `/PROG` 名（采集机 796 份真实 `.ls` 误拒由此消除）；生成期 `emit ls --name` 程序名规则另见 #276。

### Changed

- **README / release-notes 标注 v0.2.1 已知 #275 回归（#283）**
  README 顶部与 Windows 桌面版两处新增「已知回归提示（v0.2.1 Latest）」：`v0.2.1` tag 二进制
  `rgx compat` 含 #275 回归（`prog_name_underscore` 误拒 796 份真实 `.ls`），修复 `a6fa6c7`（#277）
  仅在 `main`、尚未入 tag；同步更新 v0.2.1 下载资产名/大小/SHA256SUMS/sha256，v0.2.0 降为历史版本，
  `docs/release-notes/v0.2.1.md` 同步回归提示。
