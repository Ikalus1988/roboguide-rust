//! 速度包络（v0 恒速模型）：把 FANUC 的 `%` 速度口径换算成关节运动时长。
//!
//! ## 口径与误差带（v0）
//!
//! 本模块只给**恒速**下界：`duration = max_i |Δj_i| / (pct/100 · vmax_i)`。
//! 真实控制器有加/减速（梯形速度曲线），**实际时长 ≥ 此下界**，所以这里算出的
//! 关节运动时长必须标注为 `assumed`（下界假设），不得当成 G3.3 的真实节拍证据。
//! 速度值 `vmax_i` 也属机型数据（FANUC 手册 / 参数），仓库只做机制，不内置猜的数值。
//!
//! 纯离线、纯计算，不触网、不读真源。

use std::fmt;

/// 六轴最大关节速度（度/秒）的包络，`max_deg_s[0..6]` 对应 `J1..J6`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpeedEnvelope {
    /// 各轴最大关节速度（deg/s），`J1..J6` 顺序。
    pub max_deg_s: [f64; 6],
}

/// 速度包络错误。
#[derive(Debug, Clone, PartialEq)]
pub enum EnvelopeError {
    /// 某轴最大速度非正（或非有限）。
    NonPositiveAxisSpeed {
        /// 轴下标（0 = J1）。
        axis: usize,
        /// 该轴给的值。
        value: f64,
    },
    /// 百分比不在 `(0, 100]`。
    PercentOutOfRange {
        /// 越界的百分比。
        percent: f64,
    },
    /// 轴下标越界（合法范围 `0..6`，即 `J1..J6`）。
    AxisOutOfRange {
        /// 越界的轴下标。
        axis: usize,
    },
    /// 输入/中间结果非有限（NaN / ±Inf / 溢出为 Inf）。
    NonFinite {
        /// 出问题的量。
        what: &'static str,
        /// 该量的值。
        value: f64,
    },
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnvelopeError::NonPositiveAxisSpeed { axis, value } => write!(
                f,
                "axis {} max speed must be finite and > 0, got {value}",
                axis + 1
            ),
            EnvelopeError::PercentOutOfRange { percent } => {
                write!(f, "speed percent must be in (0, 100], got {percent}")
            }
            EnvelopeError::AxisOutOfRange { axis } => {
                write!(f, "axis index must be in 0..6, got {axis}")
            }
            EnvelopeError::NonFinite { what, value } => {
                write!(f, "non-finite speed-envelope input: {what} = {value}")
            }
        }
    }
}

impl std::error::Error for EnvelopeError {}

impl SpeedEnvelope {
    /// 六轴各自的最大关节速度（deg/s）。任何一轴非正或非有限都报
    /// [`EnvelopeError::NonPositiveAxisSpeed`]。
    pub fn new(max_deg_s: [f64; 6]) -> Result<Self, EnvelopeError> {
        for (i, &v) in max_deg_s.iter().enumerate() {
            if !(v.is_finite() && v > 0.0) {
                return Err(EnvelopeError::NonPositiveAxisSpeed { axis: i, value: v });
            }
        }
        Ok(SpeedEnvelope { max_deg_s })
    }

    /// 六轴同速（占位/测试用）。
    pub fn from_uniform(deg_s: f64) -> Result<Self, EnvelopeError> {
        Self::new([deg_s; 6])
    }

    /// 把百分比换成 `(0, 1]` 的缩放因子；越界报 [`EnvelopeError::PercentOutOfRange`]。
    fn percent_scale(pct: f64) -> Result<f64, EnvelopeError> {
        if !(pct > 0.0 && pct <= 100.0) {
            return Err(EnvelopeError::PercentOutOfRange { percent: pct });
        }
        Ok(pct / 100.0)
    }

    /// `pct`% 下某轴的等效速度（deg/s）。`axis` 取值 `0..6`（`J1..J6`）；
    /// 越界报 [`EnvelopeError::AxisOutOfRange`]。
    pub fn axis_speed_deg_s(&self, pct: f64, axis: usize) -> Result<f64, EnvelopeError> {
        if axis >= self.max_deg_s.len() {
            return Err(EnvelopeError::AxisOutOfRange { axis });
        }
        let scale = Self::percent_scale(pct)?;
        Ok(scale * self.max_deg_s[axis])
    }

    /// 关节运动（J）的**恒速下界**时长（秒）：
    /// `max_i |to_i − from_i| / (pct/100 · vmax_i)`。
    ///
    /// 恒速模型忽略加/减速 ⇒ 真实梯形时长 ≥ 此值 ⇒ 调用方须标注为 `assumed`。
    pub fn joint_move_seconds(
        &self,
        from: &[f64; 6],
        to: &[f64; 6],
        pct: f64,
    ) -> Result<f64, EnvelopeError> {
        let scale = Self::percent_scale(pct)?;
        let mut max_seconds = 0.0f64;
        for i in 0..6 {
            if !(from[i].is_finite() && to[i].is_finite()) {
                return Err(EnvelopeError::NonFinite {
                    what: "joint angle",
                    value: if from[i].is_finite() { to[i] } else { from[i] },
                });
            }
            let delta = (to[i] - from[i]).abs();
            let speed = scale * self.max_deg_s[i];
            let seconds = delta / speed;
            if !seconds.is_finite() {
                return Err(EnvelopeError::NonFinite {
                    what: "joint move duration",
                    value: seconds,
                });
            }
            if seconds > max_seconds {
                max_seconds = seconds;
            }
        }
        Ok(max_seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn new_rejects_non_positive_and_non_finite_axis_speeds() {
        assert_eq!(
            SpeedEnvelope::new([100.0, 0.0, 100.0, 100.0, 100.0, 100.0]),
            Err(EnvelopeError::NonPositiveAxisSpeed {
                axis: 1,
                value: 0.0
            })
        );
        assert_eq!(
            SpeedEnvelope::new([100.0, 100.0, -5.0, 100.0, 100.0, 100.0]),
            Err(EnvelopeError::NonPositiveAxisSpeed {
                axis: 2,
                value: -5.0
            })
        );
        assert!(matches!(
            SpeedEnvelope::new([100.0, 100.0, 100.0, f64::NAN, 100.0, 100.0]),
            Err(EnvelopeError::NonPositiveAxisSpeed { axis: 3, .. })
        ));
        assert!(SpeedEnvelope::new([100.0; 6]).is_ok());
    }

    #[test]
    fn percent_scale_range_boundaries() {
        let env = SpeedEnvelope::from_uniform(200.0).expect("envelope");
        // 100% 合法（闭区间上界）；50% 得一半速度。
        assert!(close(env.axis_speed_deg_s(100.0, 0).unwrap(), 200.0, 1e-12));
        assert!(close(env.axis_speed_deg_s(50.0, 0).unwrap(), 100.0, 1e-12));
        assert_eq!(
            env.axis_speed_deg_s(0.0, 0),
            Err(EnvelopeError::PercentOutOfRange { percent: 0.0 })
        );
        assert_eq!(
            env.axis_speed_deg_s(100.0001, 0),
            Err(EnvelopeError::PercentOutOfRange { percent: 100.0001 })
        );
        assert_eq!(
            env.axis_speed_deg_s(-1.0, 0),
            Err(EnvelopeError::PercentOutOfRange { percent: -1.0 })
        );
    }

    #[test]
    fn joint_move_seconds_uses_slowest_axis_constant_velocity_lower_bound() {
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        // 每轴 10 deg @ 50% (=50 deg/s) ⇒ 0.2 s。
        let secs = env.joint_move_seconds(&[0.0; 6], &[10.0; 6], 50.0).unwrap();
        assert!(close(secs, 0.2, 1e-12), "{secs}");
        // 某轴移动更大 ⇒ 取该轴的最长时长。J1 移动 10deg@50deg/s=0.2s，J3 移动 30deg ⇒ 0.6s。
        let mut to = [0.0; 6];
        to[0] = 10.0;
        to[2] = 30.0;
        let secs = env.joint_move_seconds(&[0.0; 6], &to, 50.0).unwrap();
        assert!(close(secs, 0.6, 1e-12), "{secs}");
    }

    #[test]
    fn joint_move_seconds_rejects_bad_inputs() {
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        assert_eq!(
            env.joint_move_seconds(&[0.0; 6], &[1.0; 6], 0.0),
            Err(EnvelopeError::PercentOutOfRange { percent: 0.0 })
        );
        let mut bad = [0.0; 6];
        bad[4] = f64::NAN;
        assert!(matches!(
            env.joint_move_seconds(&[0.0; 6], &bad, 50.0),
            Err(EnvelopeError::NonFinite { .. })
        ));
    }
}
