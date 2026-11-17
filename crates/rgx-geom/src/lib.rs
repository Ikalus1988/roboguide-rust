//! rgx-geom — 几何与碰撞（B3 / M4，P2 交付）。
//!
//! 交付物：连杆网格库（主力机型 ≥10 款）、BVH 碰撞、双模式——
//! 实时接触（交互反馈）与穷举+间隙体（部署前验证）。门 2 判据见 G2.1/G2.2。

/// 轴对齐包围盒（P0 骨架类型，后续 BVH 叶节点使用）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    /// 点是否在盒内（含边界）。
    pub fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_boundary_points() {
        let b = Aabb {
            min: [0.0, 0.0, 0.0],
            max: [1.0, 2.0, 3.0],
        };
        assert!(b.contains([0.0, 2.0, 3.0]));
        assert!(!b.contains([1.5, 0.0, 0.0]));
    }
}
