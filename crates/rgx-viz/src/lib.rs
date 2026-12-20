//! rgx-viz — 可视化（B3 / M3，P2 交付）。
//!
//! 交付物：机器人动画、轨迹幽灵线、碰撞高亮、可达性云图。
//! 性能判据 G2.3：50 万三角形场景 ≥30 fps。

/// 视口目标帧率（门 2 判据 G2.3）。
pub const TARGET_FPS: u32 = 30;

/// 工作台业务层（机器人模型 / 程序回放 / 点位表）：**不依赖窗口，可无头单测**。
///
/// 为什么放在无 feature 门的 lib 里：本机 WSL 没有显示器，而且 `workbench`（Bevy）
/// 在 Linux 上被 ALSA 挡着编不了 ⇒ 如果业务逻辑住在 `--features workbench` 的 bin 里，
/// 这台机器上就**一条都验不了**。放在这里 ⇒ `cargo test --workspace` 就能跑，
/// `rgx-studio-selftest` 也能在 WSL 上跑（默认 feature 不拉 Bevy）。
pub mod studio;

#[cfg(feature = "replay")]
pub mod replay;

/// G2.3 后半判据工具的零 Bevy 契约层（issue #6）：场景生成/CLI/统计/JSONL/退出码。
/// 无 feature 门 ⇒ 默认 `cargo test` 真跑 9 条离线契约测试。
pub mod bench_core;

/// G2.3 后半的**独立门禁层**（issue #6）：读 `rgx-bench` 的 JSONL 报告 →
/// 判 PASS/FAIL/SKIP（口径漂移、零帧、fps 不足、软件渲染、机型指纹不同）。
/// 零 Bevy、零 feature 门 ⇒ 判定逻辑可在**无显示**机器上单测，
/// 且门禁快层照旧不拉 Bevy（本 bin 属慢层/独立门）。
pub mod bench_gate;

/// G2.3 后半判据工具的 Bevy 渲染循环（`workbench` feature）；`pub use crate::bench_core::*;`
/// 保持原 `rgx_viz::bench::*` 公开 API 不变。
#[cfg(feature = "workbench")]
pub mod bench;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_fps_matches_gate_g2_3() {
        assert_eq!(TARGET_FPS, 30);
    }
}
