//! 速度包络（v0 恒速）边界：单调性、uniform 闭式逐位相等、非法输入报错。
//!
//! 纯合成常量，不读真源、不触网。

use rgx_kin::envelope::{EnvelopeError, SpeedEnvelope};

/// 六轴统一最大速度（deg/s），方便写闭式。
const V: f64 = 120.0;

fn from() -> [f64; 6] {
    [10.0, -20.0, 30.0, 0.0, 45.0, -60.0]
}

fn to() -> [f64; 6] {
    [40.0, 10.0, -15.0, 90.0, -5.0, 0.0]
}

/// 最大单轴行程 |Δj|max。
fn max_abs_delta() -> f64 {
    let (a, b) = (from(), to());
    let mut m = 0.0f64;
    for i in 0..6 {
        let d = (b[i] - a[i]).abs();
        if d > m {
            m = d;
        }
    }
    m
}

#[test]
fn uniform_closed_form_is_bit_exact() {
    let env = SpeedEnvelope::from_uniform(V).expect("uniform envelope");
    let m = max_abs_delta();
    for pct in [5.0f64, 10.0, 25.0, 50.0, 75.0, 100.0] {
        let got = env.joint_move_seconds(&from(), &to(), pct).expect("ok");
        let expected = m / ((pct / 100.0) * V);
        assert_eq!(
            got.to_bits(),
            expected.to_bits(),
            "pct={pct}: got={got} expected={expected} (must be bit-identical)"
        );
    }
}

#[test]
fn percent_up_duration_down_strictly() {
    let env = SpeedEnvelope::from_uniform(V).unwrap();
    let mut prev = f64::INFINITY;
    for pct in [10.0f64, 20.0, 40.0, 60.0, 80.0, 100.0] {
        let d = env.joint_move_seconds(&from(), &to(), pct).unwrap();
        assert!(d > 0.0, "duration must be positive");
        assert!(
            d < prev,
            "duration must strictly decrease as pct rises (pct={pct})"
        );
        prev = d;
    }
}

#[test]
fn from_uniform_all_axes_equal() {
    let env = SpeedEnvelope::from_uniform(V).unwrap();
    for i in 0..6 {
        assert_eq!(env.max_deg_s[i], V);
        assert_eq!(env.axis_speed_deg_s(100.0, i).unwrap(), V);
        assert_eq!(env.axis_speed_deg_s(50.0, i).unwrap(), V * 0.5);
    }
}

#[test]
fn new_rejects_non_positive_or_non_finite_axis() {
    for bad in [0.0f64, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut v = [100.0f64; 6];
        v[3] = bad;
        assert!(
            matches!(
                SpeedEnvelope::new(v),
                Err(EnvelopeError::NonPositiveAxisSpeed { axis: 3, .. })
            ),
            "axis 3 = {bad} must be rejected as NonPositiveAxisSpeed"
        );
    }
    assert!(SpeedEnvelope::from_uniform(0.0).is_err());
    assert!(SpeedEnvelope::from_uniform(-5.0).is_err());
    assert!(SpeedEnvelope::from_uniform(f64::NAN).is_err());
}

#[test]
fn axis_speed_percent_out_of_range() {
    let env = SpeedEnvelope::from_uniform(V).unwrap();
    for bad in [0.0f64, -1.0, 100.0001, f64::NAN, f64::INFINITY] {
        assert!(
            matches!(
                env.axis_speed_deg_s(bad, 0),
                Err(EnvelopeError::PercentOutOfRange { .. })
            ),
            "pct = {bad} must be out of range"
        );
        assert!(matches!(
            env.joint_move_seconds(&from(), &to(), bad),
            Err(EnvelopeError::PercentOutOfRange { .. })
        ));
    }
}

#[test]
fn joint_move_seconds_rejects_non_finite_angles() {
    let env = SpeedEnvelope::from_uniform(V).unwrap();
    let mut a = from();
    a[2] = f64::NAN;
    assert!(matches!(
        env.joint_move_seconds(&a, &to(), 50.0),
        Err(EnvelopeError::NonFinite { .. })
    ));
    let mut b = to();
    b[5] = f64::INFINITY;
    assert!(matches!(
        env.joint_move_seconds(&from(), &b, 50.0),
        Err(EnvelopeError::NonFinite { .. })
    ));
}

#[test]
fn axis_speed_rejects_out_of_range_axis() {
    let env = SpeedEnvelope::from_uniform(V).unwrap();
    assert_eq!(
        env.axis_speed_deg_s(50.0, 6),
        Err(EnvelopeError::AxisOutOfRange { axis: 6 })
    );
    assert_eq!(
        env.axis_speed_deg_s(50.0, usize::MAX),
        Err(EnvelopeError::AxisOutOfRange { axis: usize::MAX })
    );
    // 合法边界 0..=5 仍正常。
    assert!(env.axis_speed_deg_s(50.0, 5).is_ok());
    assert!(env.axis_speed_deg_s(50.0, 0).is_ok());
}
