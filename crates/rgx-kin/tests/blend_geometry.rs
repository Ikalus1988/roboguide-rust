//! 转角混合几何边界：直角切点/弧长闭式、退化/非有限报错、混合时长 < 两段 FINE 之和、
//! 线性 CNT 半径占位模型。
//!
//! 纯合成常量，不读真源、不触网。

use rgx_kin::blend::{
    BlendError, CornerBlendModel, LinearCntBlend, blended_transit_seconds, corner_geometry,
};

const PI: f64 = std::f64::consts::PI;

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + b.abs())
}

#[test]
fn right_angle_geometry_closed_form() {
    // prev 在 -x，转角在原点，next 在 +y ⇒ 直角（θ = π/2）。
    let r = 5.0;
    let geo = corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], r)
        .expect("right-angle corner");
    assert!(
        approx(geo.turn_angle_rad, PI / 2.0),
        "θ={}",
        geo.turn_angle_rad
    );
    assert!(
        approx(geo.tangent_mm, r * (PI / 4.0).tan()),
        "tangent={}",
        geo.tangent_mm
    );
    assert!(
        approx(geo.arc_len_mm, r * (PI / 2.0)),
        "arc={}",
        geo.arc_len_mm
    );
    // 直角：tan(θ/2)=1 ⇒ tangent = r；arc = r·π/2。
    assert!(approx(geo.tangent_mm, r));
    assert!(approx(geo.arc_len_mm, r * PI / 2.0));
}

#[test]
fn collinear_and_coincident_are_degenerate() {
    // 共线（同向）→ 退化
    assert!(matches!(
        corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 5.0),
        Err(BlendError::DegeneratePoint)
    ));
    // 反向（θ≈π）→ 退化
    assert!(matches!(
        corner_geometry([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 5.0),
        Err(BlendError::DegeneratePoint)
    ));
    // prev 与 at 重合 → 退化
    assert!(matches!(
        corner_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 5.0),
        Err(BlendError::DegeneratePoint)
    ));
    // at 与 next 重合 → 退化
    assert!(matches!(
        corner_geometry([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 5.0),
        Err(BlendError::DegeneratePoint)
    ));
}

#[test]
fn geometry_rejects_non_finite_and_bad_radius() {
    // 非有限坐标
    assert!(matches!(
        corner_geometry([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 5.0),
        Err(BlendError::NonFinite { .. })
    ));
    // 负半径
    assert!(matches!(
        corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], -5.0),
        Err(BlendError::BadRadius { .. })
    ));
    // 非有限半径
    assert!(matches!(
        corner_geometry(
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            f64::INFINITY
        ),
        Err(BlendError::NonFinite { .. })
    ));
}

#[test]
fn blended_transit_less_than_two_fine_legs() {
    let r = 8.0;
    let leg = 60.0;
    let feed = 100.0;
    let geo = corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], r).unwrap();

    let blended = blended_transit_seconds(feed, &geo, leg).expect("blended time");
    let fine_two_legs = 2.0 * leg / feed; // 两段直腿各到转角、各自到点（恒速）
    assert!(
        blended < fine_two_legs,
        "blended={blended} must be < two FINE legs={fine_two_legs}"
    );
    // 闭式：2·(leg − tangent) + arc，除以 feed。
    let expected = (2.0 * (leg - geo.tangent_mm) + geo.arc_len_mm) / feed;
    assert!(
        approx(blended, expected),
        "blended={blended} expected={expected}"
    );
}

#[test]
fn blended_transit_rejects_bad_inputs() {
    let geo = corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 5.0).unwrap();
    // 非正腿长
    assert!(matches!(
        blended_transit_seconds(100.0, &geo, 0.0),
        Err(BlendError::ZeroLengthLeg { .. })
    ));
    assert!(matches!(
        blended_transit_seconds(100.0, &geo, -10.0),
        Err(BlendError::ZeroLengthLeg { .. })
    ));
    // 非有限进给
    assert!(matches!(
        blended_transit_seconds(f64::NAN, &geo, 50.0),
        Err(BlendError::NonFinite { .. })
    ));
    assert!(matches!(
        blended_transit_seconds(f64::INFINITY, &geo, 50.0),
        Err(BlendError::NonFinite { .. })
    ));
}

#[test]
fn blended_transit_rejects_leg_shorter_than_tangent() {
    // 直角 r=5 ⇒ tangent=5；腿长 < 5 时混合路径长为负，必须报错而不是 Ok(负秒)。
    let geo = corner_geometry([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 5.0).unwrap();
    assert!(geo.tangent_mm > 0.0);
    let err = blended_transit_seconds(100.0, &geo, geo.tangent_mm - 0.5).unwrap_err();
    assert_eq!(
        err,
        BlendError::LegShorterThanTangent {
            leg_mm: geo.tangent_mm - 0.5,
            tangent_mm: geo.tangent_mm,
        }
    );
    // 腿长恰等于 tangent 时路径长 = arc > 0，合法。
    let ok = blended_transit_seconds(100.0, &geo, geo.tangent_mm).expect("leg == tangent ok");
    assert!(approx(ok, geo.arc_len_mm / 100.0), "ok={ok}");
    // 腿长 > tangent 仍合法且与闭式一致。
    let leg = geo.tangent_mm + 2.0;
    let ok = blended_transit_seconds(100.0, &geo, leg).expect("leg > tangent ok");
    let expected = (2.0 * (leg - geo.tangent_mm) + geo.arc_len_mm) / 100.0;
    assert!(approx(ok, expected), "ok={ok} expected={expected}");
}

#[test]
fn linear_cnt_blend_is_uncalibrated_placeholder() {
    let model = LinearCntBlend::uncalibrated(20.0);
    assert!(!model.is_calibrated(), "v0 占位模型不得声称已校准");
    assert_eq!(model.blend_radius_mm(0, 100.0), 0.0);
    assert_eq!(model.blend_radius_mm(50, 100.0), 10.0);
    assert_eq!(model.blend_radius_mm(100, 100.0), 20.0);
    // 超过 100% 钳到上限。
    assert_eq!(model.blend_radius_mm(150, 100.0), 20.0);
}
