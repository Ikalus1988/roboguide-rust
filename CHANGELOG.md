# CHANGELOG — rgx（roboguide-rust）

> 本仓按 [Keep a Changelog](https://keepachangelog.com/) 口径记录变更；
> 版本发布说明另见 `docs/release-notes/`。每条变更尽量附可复跑的验证证据。

## [Unreleased]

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
