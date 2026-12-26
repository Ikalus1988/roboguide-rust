//! 转角混合几何（v0 占位模型）：CNT 转角半径 → 圆弧几何 → 过渡时长。
//!
//! ## 误差带与免责（v0）
//!
//! - [`LinearCntBlend`] 的半径是**占位**（`radius = max_radius_mm · cnt/100`），
//!   **未校准**（`calibrated = false`），只做机制演示，不可当真值；
//! - 纯几何时长是**恒速**近似，忽略加/减速，实际 ≥ 此值；
//! - 本模块的所有数字都**不得**计入 G3.3 / G3.2 的通过计数。
//!
//! 纯离线、纯计算，只用合成常量，不读厂商真源。

use std::fmt;

/// 转角混合模型：给定 `CNT` 百分比与进给，返回混合半径（mm）。
pub trait CornerBlendModel {
    /// 混合半径（mm）。`cnt` 是 CNT 百分比（0–100），`feed` 是进给（mm/s）。
    fn blend_radius_mm(&self, cnt: u8, feed: f64) -> f64;
}

/// 线性 CNT 半径占位模型：`radius = max_radius_mm · min(cnt,100)/100`。
///
/// **uncalibrated**：半径与 CNT 的真实关系需逐机型标定，这里只是占位曲线。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearCntBlend {
    /// CNT=100% 时的半径上限（mm）。
    pub max_radius_mm: f64,
}

impl LinearCntBlend {
    /// 构造占位模型（不带任何标定证据）。
    pub fn uncalibrated(max_radius_mm: f64) -> Self {
        LinearCntBlend { max_radius_mm }
    }

    /// 恒为 `false`——占位模型没有标定证据。
    pub fn is_calibrated(&self) -> bool {
        false
    }
}

impl CornerBlendModel for LinearCntBlend {
    fn blend_radius_mm(&self, cnt: u8, feed: f64) -> f64 {
        let _ = feed; // v0 占位：半径与进给无关
        let c = cnt.min(100) as f64;
        self.max_radius_mm * (c / 100.0)
    }
}

/// 一个转角处的混合几何。`turn_angle_rad` 是外角（转向偏折角，直线时=0，直角=π/2）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerGeometry {
    /// 转向偏折角（弧度）。
    pub turn_angle_rad: f64,
    /// 切线长（mm）：`r · tan(θ/2)`。
    pub tangent_mm: f64,
    /// 圆弧长（mm）：`r · θ`。
    pub arc_len_mm: f64,
}

/// 转角混合错误。
#[derive(Debug, Clone, PartialEq)]
pub enum BlendError {
    /// 三点退化（重合点，或共线/反向，构不出有效转角）。
    DegeneratePoint,
    /// 直线腿长必须为正。
    ZeroLengthLeg {
        /// 给出的腿长（mm）。
        leg_mm: f64,
    },
    /// 直线腿短于切线长：圆弧放不进直线段（混合路径长为负）。
    LegShorterThanTangent {
        /// 给出的腿长（mm）。
        leg_mm: f64,
        /// 该转角所需的切线长（mm）。
        tangent_mm: f64,
    },
    /// 半径必须为正。
    BadRadius {
        /// 给出的半径（mm）。
        radius_mm: f64,
    },
    /// 输入/中间结果非有限（NaN / ±Inf）。
    NonFinite {
        /// 出问题的量。
        what: &'static str,
        /// 该量的值。
        value: f64,
    },
}

impl fmt::Display for BlendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlendError::DegeneratePoint => {
                write!(f, "degenerate corner: coincident or collinear points")
            }
            BlendError::ZeroLengthLeg { leg_mm } => {
                write!(f, "straight leg length must be > 0, got {leg_mm}")
            }
            BlendError::LegShorterThanTangent { leg_mm, tangent_mm } => write!(
                f,
                "straight leg {leg_mm} is shorter than corner tangent {tangent_mm}"
            ),
            BlendError::BadRadius { radius_mm } => {
                write!(f, "blend radius must be > 0, got {radius_mm}")
            }
            BlendError::NonFinite { what, value } => {
                write!(f, "non-finite blend input: {what} = {value}")
            }
        }
    }
}

impl std::error::Error for BlendError {}

/// 共线/反向判定容差（弧度）。
const ANGLE_EPS: f64 = 1e-9;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// 由三点（`prev` → `at`（转角）→ `next`）与混合半径算转角几何。
///
/// - `turn_angle_rad = angle(dir_in, dir_out)`；
/// - `tangent_mm = radius · tan(θ/2)`；
/// - `arc_len_mm = radius · θ`。
///
/// 重合点、共线（θ≈0）、反向（θ≈π）都算退化，报 [`BlendError::DegeneratePoint`]。
pub fn corner_geometry(
    prev: [f64; 3],
    at: [f64; 3],
    next: [f64; 3],
    radius: f64,
) -> Result<CornerGeometry, BlendError> {
    for p in [prev, at, next] {
        for c in p {
            if !c.is_finite() {
                return Err(BlendError::NonFinite {
                    what: "corner point coordinate",
                    value: c,
                });
            }
        }
    }
    if !radius.is_finite() {
        return Err(BlendError::NonFinite {
            what: "blend radius",
            value: radius,
        });
    }
    if radius <= 0.0 {
        return Err(BlendError::BadRadius { radius_mm: radius });
    }

    let d_in = sub(at, prev);
    let d_out = sub(next, at);
    let len_in = norm(d_in);
    let len_out = norm(d_out);
    if len_in <= ANGLE_EPS || len_out <= ANGLE_EPS {
        return Err(BlendError::DegeneratePoint);
    }

    let dot = (d_in[0] * d_out[0] + d_in[1] * d_out[1] + d_in[2] * d_out[2]) / (len_in * len_out);
    let dot = dot.clamp(-1.0, 1.0);
    let theta = dot.acos();
    if theta <= ANGLE_EPS || theta >= std::f64::consts::PI - ANGLE_EPS {
        // 共线（θ≈0）或反向（θ≈π）都不能用一个切圆弧平滑带过。
        return Err(BlendError::DegeneratePoint);
    }

    let tangent_mm = radius * (theta / 2.0).tan();
    let arc_len_mm = radius * theta;
    if !(tangent_mm.is_finite() && arc_len_mm.is_finite()) {
        return Err(BlendError::NonFinite {
            what: "corner geometry",
            value: if tangent_mm.is_finite() {
                arc_len_mm
            } else {
                tangent_mm
            },
        });
    }
    Ok(CornerGeometry {
        turn_angle_rad: theta,
        tangent_mm,
        arc_len_mm,
    })
}

/// 通过一个混合转角的**恒速下界**时长（秒）。
///
/// 模型：两条直线腿各长 `straight_leg_mm`，被切掉 `tangent_mm` 后由转角圆弧连接，
/// 混合路径长 `2·(straight_leg − tangent) + arc_len`，除以 `feed`（mm/s）。
/// 对任意 `0 < θ < π` 有 `arc_len < 2·tangent` ⇒ 结果严格小于两条 FINE 腿之和
/// （`2·straight_leg / feed`）。恒速近似忽略加减速，真实 ≥ 此值（`assumed`）。
pub fn blended_transit_seconds(
    feed_mm_s: f64,
    geo: &CornerGeometry,
    straight_leg_mm: f64,
) -> Result<f64, BlendError> {
    if !feed_mm_s.is_finite() || feed_mm_s <= 0.0 {
        return Err(BlendError::NonFinite {
            what: "feed (mm/s, must be > 0)",
            value: feed_mm_s,
        });
    }
    if !straight_leg_mm.is_finite() || straight_leg_mm <= 0.0 {
        return Err(BlendError::ZeroLengthLeg {
            leg_mm: straight_leg_mm,
        });
    }
    for v in [geo.turn_angle_rad, geo.tangent_mm, geo.arc_len_mm] {
        if !v.is_finite() {
            return Err(BlendError::NonFinite {
                what: "corner geometry",
                value: v,
            });
        }
    }

    if straight_leg_mm < geo.tangent_mm {
        return Err(BlendError::LegShorterThanTangent {
            leg_mm: straight_leg_mm,
            tangent_mm: geo.tangent_mm,
        });
    }

    let blended_len_mm = 2.0 * (straight_leg_mm - geo.tangent_mm) + geo.arc_len_mm;
    let seconds = blended_len_mm / feed_mm_s;
    if !seconds.is_finite() {
        return Err(BlendError::NonFinite {
            what: "blended transit seconds",
            value: seconds,
        });
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn linear_cnt_blend_is_uncalibrated_and_linear_in_cnt() {
        let m = LinearCntBlend::uncalibrated(10.0);
        assert!(!m.is_calibrated());
        assert!(close(m.blend_radius_mm(0, 100.0), 0.0, 1e-12));
        assert!(close(m.blend_radius_mm(50, 100.0), 5.0, 1e-12));
        assert!(close(m.blend_radius_mm(100, 100.0), 10.0, 1e-12));
        // 超过 100 被 clamp 到 100%。
        assert!(close(m.blend_radius_mm(255, 100.0), 10.0, 1e-12));
    }

    #[test]
    fn corner_geometry_right_angle() {
        // 直角：切线长 = r·tan(π/4) = r，弧长 = r·π/2。
        let geo = corner_geometry([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], 2.0)
            .expect("right angle");
        assert!(close(
            geo.turn_angle_rad,
            std::f64::consts::FRAC_PI_2,
            1e-12
        ));
        assert!(close(geo.tangent_mm, 2.0, 1e-12));
        assert!(close(
            geo.arc_len_mm,
            2.0 * std::f64::consts::FRAC_PI_2,
            1e-12
        ));
    }

    #[test]
    fn corner_geometry_rejects_degenerate_and_bad_inputs() {
        // 重合点。
        assert_eq!(
            corner_geometry([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], 1.0),
            Err(BlendError::DegeneratePoint)
        );
        // 共线（θ≈0）。
        assert_eq!(
            corner_geometry([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], 1.0),
            Err(BlendError::DegeneratePoint)
        );
        // 反向（θ≈π）。
        assert_eq!(
            corner_geometry([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1.0),
            Err(BlendError::DegeneratePoint)
        );
        // 半径非法。
        assert_eq!(
            corner_geometry([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], 0.0),
            Err(BlendError::BadRadius { radius_mm: 0.0 })
        );
        // 非有限点。
        assert!(matches!(
            corner_geometry(
                [0.0, 0.0, 0.0],
                [f64::NAN, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                1.0
            ),
            Err(BlendError::NonFinite { .. })
        ));
    }

    #[test]
    fn blended_transit_is_shorter_than_two_fine_legs() {
        let geo = corner_geometry([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], 2.0)
            .expect("right angle");
        let leg = 10.0;
        let secs = blended_transit_seconds(100.0, &geo, leg).unwrap();
        // 混合路径 = 2·(leg − tangent) + arc_len。
        let expect = (2.0 * (leg - geo.tangent_mm) + geo.arc_len_mm) / 100.0;
        assert!(close(secs, expect, 1e-12));
        // 严格短于两条 FINE 腿之和（arc_len < 2·tangent）。
        assert!(secs < 2.0 * leg / 100.0);
    }

    #[test]
    fn blended_transit_rejects_bad_inputs() {
        let geo = corner_geometry([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 10.0, 0.0], 2.0)
            .expect("right angle");
        assert!(matches!(
            blended_transit_seconds(0.0, &geo, 10.0),
            Err(BlendError::NonFinite { .. })
        ));
        assert_eq!(
            blended_transit_seconds(100.0, &geo, 0.0),
            Err(BlendError::ZeroLengthLeg { leg_mm: 0.0 })
        );
    }
}
