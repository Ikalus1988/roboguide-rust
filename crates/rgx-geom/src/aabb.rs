//! 轴对齐包围盒（BVH 节点 / 宽相剪枝的基础类型）。

use crate::transform::Transform;

/// 轴对齐包围盒。坐标可为任意一致单位（本库单位无关）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// 刚体变换 8 角点求盒时的浮点安全余量（相对量级）。
///
/// 顶点经同一变换后的舍入结果可能落在 8 角点盒外 ~1 ulp；按量级放大
/// 1e-9 相对余量把变换盒**外扩**，保证宽相保守（宁可多测候选，绝不漏）。
const TRANSFORM_FP_PAD_REL: f64 = 1e-9;

impl Aabb {
    /// 点是否在盒内（含边界）。
    pub fn contains(&self, p: [f64; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }

    /// 由一组点构造最小包围盒。点集为空返回 `None`。
    pub fn from_points(pts: &[[f64; 3]]) -> Option<Aabb> {
        let mut it = pts.iter();
        let first = *it.next()?;
        let mut b = Aabb {
            min: first,
            max: first,
        };
        for p in it {
            b.extend_point(*p);
        }
        Some(b)
    }

    /// 扩容以包含该点。
    pub fn extend_point(&mut self, p: [f64; 3]) {
        for ((mn, mx), v) in self.min.iter_mut().zip(self.max.iter_mut()).zip(p) {
            *mn = mn.min(v);
            *mx = mx.max(v);
        }
    }

    /// 各轴向外扩 `m`（`m >= 0`）。
    pub fn expanded(&self, m: f64) -> Aabb {
        Aabb {
            min: [self.min[0] - m, self.min[1] - m, self.min[2] - m],
            max: [self.max[0] + m, self.max[1] + m, self.max[2] + m],
        }
    }

    /// 闭区间相交（相触算相交）。
    pub fn intersects(&self, o: &Aabb) -> bool {
        (0..3).all(|i| self.min[i] <= o.max[i] && o.min[i] <= self.max[i])
    }

    /// 两盒分离距离：相交/相触为 0，否则为最近点对的欧氏距离。
    ///
    /// 是盒内任意两点距离的**下界**，用于宽相 gap 剪枝。
    pub fn separation(&self, o: &Aabb) -> f64 {
        let mut sq = 0.0;
        for i in 0..3 {
            let g = if self.min[i] > o.max[i] {
                self.min[i] - o.max[i]
            } else if o.min[i] > self.max[i] {
                o.min[i] - self.max[i]
            } else {
                0.0
            };
            sq += g * g;
        }
        sq.sqrt()
    }

    /// 经刚体变换后的保守包围盒：8 角点变换求 min/max，再按
    /// [`TRANSFORM_FP_PAD_REL`] 外扩（浮点安全余量，只多不少）。
    pub fn transformed(&self, t: &Transform) -> Aabb {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for corner in self.corners() {
            let p = t.apply_point(corner);
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        let scale = (0..3)
            .map(|i| lo[i].abs().max(hi[i].abs()))
            .fold(0.0, f64::max);
        let pad = TRANSFORM_FP_PAD_REL * (1.0 + scale);
        Aabb {
            min: [lo[0] - pad, lo[1] - pad, lo[2] - pad],
            max: [hi[0] + pad, hi[1] + pad, hi[2] + pad],
        }
    }

    fn corners(&self) -> [[f64; 3]; 8] {
        let mut c = [[0.0; 3]; 8];
        let mut k = 0;
        for &x in &[self.min[0], self.max[0]] {
            for &y in &[self.min[1], self.max[1]] {
                for &z in &[self.min[2], self.max[2]] {
                    c[k] = [x, y, z];
                    k += 1;
                }
            }
        }
        c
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

    #[test]
    fn separation_is_distance_lower_bound() {
        let a = Aabb {
            min: [0.0, 0.0, 0.0],
            max: [1.0, 1.0, 1.0],
        };
        let b = Aabb {
            min: [2.0, 0.0, 0.0],
            max: [3.0, 1.0, 1.0],
        };
        // x 轴分离 1.0
        assert_eq!(a.separation(&b), 1.0);
        // 相触 → 0
        let c = Aabb {
            min: [1.0, 0.0, 0.0],
            max: [2.0, 1.0, 1.0],
        };
        assert_eq!(a.separation(&c), 0.0);
        // 对角分离 3-4-5：x 轴分离 3、y 轴分离 4
        let d = Aabb {
            min: [4.0, 5.0, 0.0],
            max: [5.0, 6.0, 1.0],
        };
        assert_eq!(a.separation(&d), 5.0);
    }

    #[test]
    fn transformed_contains_all_transformed_corners() {
        let b = Aabb {
            min: [-1.0, 2.0, -3.0],
            max: [4.0, 5.0, 6.0],
        };
        // 90° 绕 z + 平移
        let t = Transform {
            rotation: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [10.0, -20.0, 0.5],
        };
        let tb = b.transformed(&t);
        for corner in b.corners() {
            let p = t.apply_point(corner);
            assert!(tb.contains(p), "corner {p:?} escaped transformed box");
        }
    }
}
