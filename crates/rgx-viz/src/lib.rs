//! rgx-viz — 可视化（B3 / M3，P2 交付）。
//!
//! 交付物：机器人动画、轨迹幽灵线、碰撞高亮、可达性云图。
//! 性能判据 G2.3：50 万三角形场景 ≥30 fps。

/// 视口目标帧率（门 2 判据 G2.3）。
pub const TARGET_FPS: u32 = 30;

#[cfg(feature = "replay")]
pub mod replay;

/// G2.3 后半判据工具（issue #6）：50 万三角形 ≥30fps 测量与判定。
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
