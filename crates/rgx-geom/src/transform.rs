//! 刚体变换（旋转 + 平移），f64。
//!
//! 与 rgx-kin 位姿数学同为 f64；本 round 不引 workspace 依赖，
//! 类型就地定义（后续可换共享类型，接口不动）。

use crate::GeomError;

/// 刚体变换：`world = R * local + t`。
///
/// 约定：`rotation` 为行主序 3×3 正交矩阵（右手系），由调用方保证刚性；
/// 本库内部只做有限性校验，不逐次验证正交性（见 [`Transform::inverse`] 的前提）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// 行主序旋转矩阵 R（`rotation[i]` 为第 i 行）。
    pub rotation: [[f64; 3]; 3],
    /// 平移 t。
    pub translation: [f64; 3],
}

impl Transform {
    /// 单位变换。
    pub fn identity() -> Transform {
        Transform {
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0; 3],
        }
    }

    /// 纯平移。
    pub fn from_translation(t: [f64; 3]) -> Result<Transform, GeomError> {
        let tr = Transform {
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: t,
        };
        tr.check_finite()?;
        Ok(tr)
    }

    /// 绕 `axis`（右手，任意非零长度）旋转 `angle_rad` 的纯旋转。
    pub fn from_axis_angle(axis: [f64; 3], angle_rad: f64) -> Result<Transform, GeomError> {
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        if n <= 0.0 || !n.is_finite() || !angle_rad.is_finite() {
            return Err(GeomError::DegenerateAxis);
        }
        let (x, y, z) = (axis[0] / n, axis[1] / n, axis[2] / n);
        let (s, c) = (angle_rad.sin(), angle_rad.cos());
        let t = 1.0 - c;
        let rotation = [
            [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
        ];
        let tr = Transform {
            rotation,
            translation: [0.0; 3],
        };
        tr.check_finite()?;
        Ok(tr)
    }

    /// FANUC `XYZWPR` 口径的纯旋转：`R = Rz(R)·Ry(P)·Rx(W)`
    /// （`W` 绕 **X**、`P` 绕 **Y**、`R` 绕 **Z**，与 `rgx-kin::pose` 同口径）。
    ///
    /// 导出件常见的「-90° 轴系翻转」用它表达，不必手算矩阵；那种翻转只动 `P`
    /// （`[0,-90,0]`），新旧两种写法给同一个矩阵。
    ///
    /// **2026-12-11 订正**：此前实现/文档写的是 `Rz(W)·Ry(P)·Rx(R)`（把 `W` 当 Z 角），
    /// 与 `rgx-kin::pose` 同一处标签缺陷；真机 `SHOW CURPOS` 对拍后按 FANUC 归位。
    pub fn from_wpr_deg(w_deg: f64, p_deg: f64, r_deg: f64) -> Result<Transform, GeomError> {
        if !(w_deg.is_finite() && p_deg.is_finite() && r_deg.is_finite()) {
            return Err(GeomError::NonFiniteTransform);
        }
        let (w, p, r) = (w_deg.to_radians(), p_deg.to_radians(), r_deg.to_radians());
        let (cw, sw) = (w.cos(), w.sin());
        let (cp, sp) = (p.cos(), p.sin());
        let (cr, sr) = (r.cos(), r.sin());
        // Rz(R)·Ry(P)
        let rz_ry = [
            [cr * cp, -sr, cr * sp],
            [sr * cp, cr, sr * sp],
            [-sp, 0.0, cp],
        ];
        // (Rz·Ry)·Rx(W)
        let rotation = [
            [
                rz_ry[0][0],
                rz_ry[0][1] * cw + rz_ry[0][2] * sw,
                -rz_ry[0][1] * sw + rz_ry[0][2] * cw,
            ],
            [
                rz_ry[1][0],
                rz_ry[1][1] * cw + rz_ry[1][2] * sw,
                -rz_ry[1][1] * sw + rz_ry[1][2] * cw,
            ],
            [
                rz_ry[2][0],
                rz_ry[2][1] * cw + rz_ry[2][2] * sw,
                -rz_ry[2][1] * sw + rz_ry[2][2] * cw,
            ],
        ];
        Transform::from_parts(rotation, [0.0; 3])
    }

    /// 变换点。
    pub fn apply_point(&self, p: [f64; 3]) -> [f64; 3] {
        let r = &self.rotation;
        [
            r[0][0] * p[0] + r[0][1] * p[1] + r[0][2] * p[2] + self.translation[0],
            r[1][0] * p[0] + r[1][1] * p[1] + r[1][2] * p[2] + self.translation[1],
            r[2][0] * p[0] + r[2][1] * p[1] + r[2][2] * p[2] + self.translation[2],
        ]
    }

    /// 变换方向向量（不含平移）。
    pub fn apply_vector(&self, v: [f64; 3]) -> [f64; 3] {
        let r = &self.rotation;
        [
            r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
            r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
            r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
        ]
    }

    /// 逆变换（前提：`rotation` 正交——刚体）。R⁻¹ = Rᵀ，t⁻¹ = -Rᵀ t。
    pub fn inverse(&self) -> Transform {
        let r = &self.rotation;
        let rotation = [
            [r[0][0], r[1][0], r[2][0]],
            [r[0][1], r[1][1], r[2][1]],
            [r[0][2], r[1][2], r[2][2]],
        ];
        let t = self.translation;
        let translation = [
            -(rotation[0][0] * t[0] + rotation[0][1] * t[1] + rotation[0][2] * t[2]),
            -(rotation[1][0] * t[0] + rotation[1][1] * t[1] + rotation[1][2] * t[2]),
            -(rotation[2][0] * t[0] + rotation[2][1] * t[1] + rotation[2][2] * t[2]),
        ];
        Transform {
            rotation,
            translation,
        }
    }

    /// 行列式口径（`rgx-kin` 的 4×4 行主序）→ 刚体变换；非有限分量报错。
    ///
    /// 只取旋转 3×3 与平移列，**不校验正交性**（`rgx-kin::fk` 的帧理论上是刚体，
    /// 但这里不做额外算术以免掩盖上游 bug）。
    pub fn from_parts(
        rotation: [[f64; 3]; 3],
        translation: [f64; 3],
    ) -> Result<Transform, GeomError> {
        let t = Transform {
            rotation,
            translation,
        };
        if !t.is_finite() {
            return Err(GeomError::NonFiniteTransform);
        }
        Ok(t)
    }

    /// 复合 `self ∘ other`（先施加 `other`，再施加 `self`）。
    pub fn compose(&self, other: &Transform) -> Transform {
        let (a, b) = (&self.rotation, &other.rotation);
        let rotation = [
            [
                a[0][0] * b[0][0] + a[0][1] * b[1][0] + a[0][2] * b[2][0],
                a[0][0] * b[0][1] + a[0][1] * b[1][1] + a[0][2] * b[2][1],
                a[0][0] * b[0][2] + a[0][1] * b[1][2] + a[0][2] * b[2][2],
            ],
            [
                a[1][0] * b[0][0] + a[1][1] * b[1][0] + a[1][2] * b[2][0],
                a[1][0] * b[0][1] + a[1][1] * b[1][1] + a[1][2] * b[2][1],
                a[1][0] * b[0][2] + a[1][1] * b[1][2] + a[1][2] * b[2][2],
            ],
            [
                a[2][0] * b[0][0] + a[2][1] * b[1][0] + a[2][2] * b[2][0],
                a[2][0] * b[0][1] + a[2][1] * b[1][1] + a[2][2] * b[2][1],
                a[2][0] * b[0][2] + a[2][1] * b[1][2] + a[2][2] * b[2][2],
            ],
        ];
        let t = self.apply_point(other.translation);
        Transform {
            rotation,
            translation: t,
        }
    }

    /// 全部分量有限。
    pub fn is_finite(&self) -> bool {
        self.rotation
            .iter()
            .flatten()
            .chain(self.translation.iter())
            .all(|v| v.is_finite())
    }

    fn check_finite(&self) -> Result<(), GeomError> {
        if self.is_finite() {
            Ok(())
        } else {
            Err(GeomError::NonFiniteTransform)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_translation() {
        let t = Transform::from_translation([1.0, 2.0, 3.0]).unwrap();
        assert_eq!(t.apply_point([0.0, 0.0, 0.0]), [1.0, 2.0, 3.0]);
        assert_eq!(t.apply_vector([1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(Transform::identity().apply_point([5.0; 3]), [5.0; 3]);
    }

    #[test]
    fn from_wpr_deg_matches_rz_ry_rx() {
        // W 绕 X：W=90° 把 +Y 转到 +Z（旧写法把 W 当 Z 角，这条会立刻红）
        let t = Transform::from_wpr_deg(90.0, 0.0, 0.0).expect("wpr");
        let p = t.apply_point([0.0, 1.0, 0.0]);
        assert!((p[1]).abs() < 1e-12 && (p[2] - 1.0).abs() < 1e-12, "{p:?}");
        // X 轴在自己轴上不动
        let p = t.apply_point([1.0, 0.0, 0.0]);
        assert!((p[0] - 1.0).abs() < 1e-12, "{p:?}");

        // R 绕 Z：R=90° 把 +X 转到 +Y（旧写法把 R 当 X 角，这条会立刻红）
        let t = Transform::from_wpr_deg(0.0, 0.0, 90.0).expect("wpr");
        let p = t.apply_point([1.0, 0.0, 0.0]);
        assert!((p[0]).abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12, "{p:?}");

        // P=-90°：Ry(-90) 把 Z 轴转到 −X（导出件常见的轴系翻转）
        let t = Transform::from_wpr_deg(0.0, -90.0, 0.0).expect("wpr");
        let p = t.apply_point([0.0, 0.0, 1.0]);
        assert!((p[0] + 1.0).abs() < 1e-12, "{p:?}");
        // 对称地 P=+90° → +X
        let t = Transform::from_wpr_deg(0.0, 90.0, 0.0).expect("wpr");
        let p = t.apply_point([0.0, 0.0, 1.0]);
        assert!((p[0] - 1.0).abs() < 1e-12, "{p:?}");

        // 零角 = 单位阵
        let id = Transform::from_wpr_deg(0.0, 0.0, 0.0).expect("wpr");
        assert_eq!(id, Transform::identity());

        // 非有限输入报错
        assert!(Transform::from_wpr_deg(f64::NAN, 0.0, 0.0).is_err());
    }

    #[test]
    fn from_wpr_deg_compose_equals_manual_rotation() {
        // R = Rz(R)·Ry(P)·Rx(W)：先转 W（绕 X），再 P（绕 Y），最后 R（绕 Z）
        // —— 用点的连续变换验证
        let (w, p, r) = (30.0, 20.0, 10.0);
        let combined = Transform::from_wpr_deg(w, p, r).expect("wpr");
        let rx = Transform::from_axis_angle([1.0, 0.0, 0.0], w.to_radians()).expect("rx");
        let ry = Transform::from_axis_angle([0.0, 1.0, 0.0], p.to_radians()).expect("ry");
        let rz = Transform::from_axis_angle([0.0, 0.0, 1.0], r.to_radians()).expect("rz");
        let stepwise = rz.compose(&ry).compose(&rx);
        for p0 in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 2.0, 3.0],
        ] {
            let a = combined.apply_point(p0);
            let b = stepwise.apply_point(p0);
            for i in 0..3 {
                assert!((a[i] - b[i]).abs() < 1e-12, "{p0:?}: {a:?} vs {b:?}");
            }
        }
    }

    #[test]
    fn inverse_roundtrip() {
        let r = Transform::from_axis_angle([0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).unwrap();
        let t = Transform::from_translation([10.0, -5.0, 2.5]).unwrap();
        let x = t.compose(&r); // 先转后移
        let p = [1.0, 2.0, 3.0];
        let q = x.inverse().apply_point(x.apply_point(p));
        for i in 0..3 {
            assert!(
                (q[i] - p[i]).abs() < 1e-12,
                "axis {i}: {} vs {}",
                q[i],
                p[i]
            );
        }
    }

    #[test]
    fn axis_angle_quarter_turn() {
        let r = Transform::from_axis_angle([0.0, 0.0, 2.0], std::f64::consts::FRAC_PI_2).unwrap();
        let v = r.apply_vector([1.0, 0.0, 0.0]);
        assert!(v[0].abs() < 1e-15 && (v[1] - 1.0).abs() < 1e-15 && v[2].abs() < 1e-15);
    }

    #[test]
    fn zero_axis_is_error() {
        assert_eq!(
            Transform::from_axis_angle([0.0, 0.0, 0.0], 1.0),
            Err(GeomError::DegenerateAxis)
        );
    }

    #[test]
    fn non_finite_translation_is_error() {
        assert_eq!(
            Transform::from_translation([f64::NAN, 0.0, 0.0]),
            Err(GeomError::NonFiniteTransform)
        );
    }
}
