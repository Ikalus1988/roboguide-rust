//! `rgx-kin::traj` 输入/采样边界：非有限 speed、段端点/位姿、Arc 守卫与溢出采样
//! 必须显式 Err，不再进入 `Vec::with_capacity` 巨量分配或产出 NaN 采样。
//!
//! 纯离线库测试，不读厂商真源、不连控制器。

use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};

use rgx_kin::pose::Pose;
use rgx_kin::traj::{CntPolicy, Move, Sample, Segment, Speed, Termination, TrajError};

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

fn joint_move(from: [f64; 6], to: [f64; 6], speed: Speed, termination: Termination) -> Move {
    Move {
        segment: Segment::Joint { from, to },
        speed,
        termination,
    }
}

fn linear_move(from: Pose, to: Pose, speed: Speed, termination: Termination) -> Move {
    Move {
        segment: Segment::Linear { from, to },
        speed,
        termination,
    }
}

fn circular_move(from: Pose, via: Pose, to: Pose, speed: Speed) -> Move {
    Move {
        segment: Segment::Circular { from, via, to },
        speed,
        termination: Termination::Fine,
    }
}

fn assert_nonfinite_err<T: Debug>(res: Result<T, TrajError>, context: &str) -> TrajError {
    let err = match res {
        Err(e) => e,
        Ok(v) => panic!("{context}: 必须 Err，实得 Ok({v:?})"),
    };
    assert!(
        matches!(err, TrajError::NonFiniteInput { .. }),
        "{context}: 期待 NonFiniteInput，实得 {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains("non-finite"),
        "{context}: 文案需含 non-finite：{msg}"
    );
    assert!(
        msg.contains("trajectory"),
        "{context}: 文案需含 trajectory：{msg}"
    );
    err
}

fn bad_tokens() -> [&'static str; 4] {
    ["NaN", "inf", "-inf", "1e999"]
}

/// 正控：`demo_moves`（rgx-viz app 同款 4 条纯关节段）时长/采样数/首末点/时间轴不变。
fn demo_moves() -> Vec<Move> {
    let j = |from: [f64; 6], to: [f64; 6], secs: f64| Move {
        segment: Segment::Joint { from, to },
        speed: Speed::Seconds(secs),
        termination: Termination::Fine,
    };
    vec![
        j([0.0; 6], [35.0, 18.0, -20.0, 0.0, 42.0, 0.0], 1.8),
        j(
            [35.0, 18.0, -20.0, 0.0, 42.0, 0.0],
            [35.0, 18.0, -20.0, 120.0, 42.0, 0.0],
            1.2,
        ),
        j(
            [35.0, 18.0, -20.0, 120.0, 42.0, 0.0],
            [-30.0, 30.0, -10.0, -120.0, -30.0, 60.0],
            2.0,
        ),
        j([-30.0, 30.0, -10.0, -120.0, -30.0, 60.0], [0.0; 6], 1.8),
    ]
}

/// 无穷（+Inf/-Inf/溢出 1e999）与 NaN 的 `Speed::Seconds` 必须 Err；`duration_s`
/// 与 `sample_with` 都不得 panic/OOM/返回 Ok。
#[test]
fn seconds_speed_rejects_non_finite_and_overflowing_duration() {
    let base = joint_move([0.0; 6], [10.0; 6], Speed::Seconds(1.0), Termination::Fine);

    let inf_token: f64 = "1e999".parse().expect("1e999 parses to inf");
    assert!(inf_token.is_infinite());
    for (label, bad) in [
        ("NaN", f64::NAN),
        ("+Inf", f64::INFINITY),
        ("-Inf", f64::NEG_INFINITY),
        ("1e999", inf_token),
        ("-1e999", "-1e999".parse::<f64>().unwrap()),
    ] {
        let mv = Move {
            speed: Speed::Seconds(bad),
            ..base.clone()
        };
        let err = assert_nonfinite_err(mv.duration_s(), &format!("Seconds({label}) duration_s"));
        assert!(
            err.to_string().contains("speed Seconds"),
            "Seconds({label}) 错误需定位 speed: {err}"
        );
        // 先 duration_s 确认坏 speed 被识别，再确认 sample_with 在分配前 Err（不 panic）。
        let sampled = catch_unwind(AssertUnwindSafe(|| {
            mv.sample_with(None, 0.05, CntPolicy::StopAtTarget)
        }));
        let err = match sampled {
            Ok(Err(e)) => e,
            Ok(Ok(samples)) => panic!(
                "Seconds({label}) sample_with 必须 Err，实得 {} 点",
                samples.len()
            ),
            Err(_) => panic!("Seconds({label}) sample_with 不得 panic（含巨量分配/溢出）"),
        };
        assert!(
            matches!(err, TrajError::NonFiniteInput { .. }),
            "Seconds({label}) sample_with 期待 NonFiniteInput，实得 {err:?}"
        );
    }

    // NaN 走非有限错误；有限非正数仍保持 NonPositiveSpeed。
    let nan_err = Move {
        speed: Speed::Seconds(f64::NAN),
        ..base.clone()
    }
    .duration_s()
    .expect_err("NaN");
    assert!(matches!(nan_err, TrajError::NonFiniteInput { .. }));
    for bad in [0.0, -0.0, -1.0, -1e300] {
        let err = Move {
            speed: Speed::Seconds(bad),
            ..base.clone()
        }
        .duration_s()
        .expect_err("non-positive Seconds");
        assert_eq!(err, TrajError::NonPositiveSpeed { value: bad });
    }
    // 1e308 是有限正数：duration_s 本身合法，但 sample_with 绝不能尝试巨量分配。
    let huge = Move {
        speed: Speed::Seconds(1e308),
        ..base.clone()
    };
    assert_eq!(huge.duration_s().expect("finite duration"), 1e308);
    let sampled = catch_unwind(AssertUnwindSafe(|| {
        huge.sample_with(None, 0.05, CntPolicy::StopAtTarget)
    }));
    match sampled {
        Ok(Err(err)) => {
            let msg = err.to_string();
            assert!(
                msg.contains("non-finite") || msg.contains("too large"),
                "Seconds(1e308) 错误需可读：{msg}"
            );
        }
        Ok(Ok(samples)) => panic!("Seconds(1e308) 不得成功分配 {} 点", samples.len()),
        Err(_) => panic!("Seconds(1e308) sample_with 不得 panic"),
    }
    // 有限但超过安全上限（非 Inf 的 steps）也必须 Err。
    let err = Move {
        speed: Speed::Seconds(1e12),
        ..base
    }
    .sample_with(None, 0.001, CntPolicy::StopAtTarget)
    .expect_err("too many samples");
    assert!(
        matches!(err, TrajError::SampleCountTooLarge { .. }),
        "期待 SampleCountTooLarge，实得 {err:?}"
    );
}

/// `Speed::MmPerSec` 仍要求正有限；path_length 或 path_length/v 非有限必须 Err。
#[test]
fn mm_per_sec_rejects_non_finite_and_non_finite_length_or_duration() {
    let from = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let to = Pose::new(100.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -0.0, -1.0] {
        let mv = linear_move(from, to, Speed::MmPerSec(bad), Termination::Fine);
        let err = mv.duration_s().expect_err("bad MmPerSec");
        if !bad.is_finite() {
            assert!(
                matches!(err, TrajError::NonFiniteInput { .. }),
                "{bad}: {err:?}"
            );
        } else {
            assert_eq!(err, TrajError::NonPositiveSpeed { value: bad });
        }
    }

    // path_length/v 溢出为 Inf：长度有限 + 极小正速度 ⇒ duration 非有限 Err。
    let tiny = f64::MIN_POSITIVE;
    let mv = linear_move(
        Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        Pose::new(1e308, 0.0, 0.0, 0.0, 0.0, 0.0),
        Speed::MmPerSec(tiny),
        Termination::Fine,
    );
    assert_nonfinite_err(mv.duration_s(), "path_length/v overflow");

    // 端点本身有限，但距离平方和溢出为 Inf：path_length 结果非有限必须 Err。
    let overflow = linear_move(
        Pose::new(-1e308, 0.0, 0.0, 0.0, 0.0, 0.0),
        Pose::new(1e308, 0.0, 0.0, 0.0, 0.0, 0.0),
        Speed::MmPerSec(10.0),
        Termination::Fine,
    );
    assert_nonfinite_err(overflow.duration_s(), "linear path_length overflow");

    // 有限端点但插值差值溢出为 Inf：point_at/sample 也不得返回非有限采样。
    let overflow_joint = joint_move(
        [-1e308, 0.0, 0.0, 0.0, 0.0, 0.0],
        [1e308, 0.0, 0.0, 0.0, 0.0, 0.0],
        Speed::Seconds(1.0),
        Termination::Fine,
    );
    assert_nonfinite_err(
        overflow_joint.point_at(0.5, None),
        "joint interpolation overflow",
    );
    assert_nonfinite_err(overflow_joint.sample(None, 0.1), "joint sample overflow");
}

/// Joint 的 12 个关节角任一非有限：duration_s / point_at / sample 都 Err。
#[test]
fn joint_endpoints_reject_non_finite_angles() {
    for tok in bad_tokens() {
        let bad: f64 = tok.parse().expect("bad f64 token");
        for slot in 0..6 {
            let mut from = [0.0; 6];
            from[slot] = bad;
            let mv = joint_move(from, [10.0; 6], Speed::Seconds(1.0), Termination::Fine);
            let err = assert_nonfinite_err(mv.duration_s(), &format!("Joint.from[{slot}]={tok}"));
            assert!(
                err.to_string().contains("Joint.from"),
                "错误需定位 Joint.from：{err}"
            );
            assert_nonfinite_err(
                mv.point_at(0.5, None),
                &format!("Joint.from[{slot}]={tok} point_at"),
            );
            assert_nonfinite_err(
                mv.sample(None, 0.1),
                &format!("Joint.from[{slot}]={tok} sample"),
            );

            let mut to = [10.0; 6];
            to[slot] = bad;
            let mv = joint_move([0.0; 6], to, Speed::Seconds(1.0), Termination::Fine);
            let err = assert_nonfinite_err(mv.duration_s(), &format!("Joint.to[{slot}]={tok}"));
            assert!(
                err.to_string().contains("Joint.to"),
                "错误需定位 Joint.to：{err}"
            );
            assert_nonfinite_err(
                mv.point_at(0.5, None),
                &format!("Joint.to[{slot}]={tok} point_at"),
            );
            assert_nonfinite_err(
                mv.sample(None, 0.1),
                &format!("Joint.to[{slot}]={tok} sample"),
            );
        }
    }
}

fn pose_with_component(base: Pose, slot: usize, value: f64) -> Pose {
    let mut p = base;
    match slot {
        0 => p.x = value,
        1 => p.y = value,
        2 => p.z = value,
        3 => p.w = value,
        4 => p.p = value,
        5 => p.r = value,
        _ => unreachable!("pose has 6 components"),
    }
    p
}

/// Linear 的 from/to Pose 六分量任一非有限：duration_s / point_at / sample 都 Err。
#[test]
fn linear_poses_reject_non_finite_components() {
    let base_from = Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    let base_to = Pose::new(11.0, 12.0, 13.0, 14.0, 15.0, 16.0);
    for tok in bad_tokens() {
        let bad: f64 = tok.parse().expect("bad f64 token");
        for slot in 0..6 {
            let from = pose_with_component(base_from, slot, bad);
            let mv = linear_move(from, base_to, Speed::MmPerSec(10.0), Termination::Fine);
            let err = assert_nonfinite_err(
                mv.duration_s(),
                &format!("Linear.from[{slot}]={tok} duration_s"),
            );
            assert!(
                err.to_string().contains("Linear.from"),
                "错误需定位 Linear.from：{err}"
            );
            assert_nonfinite_err(
                mv.point_at(0.5, None),
                &format!("Linear.from[{slot}]={tok} point_at"),
            );
            assert_nonfinite_err(
                mv.sample(None, 0.1),
                &format!("Linear.from[{slot}]={tok} sample"),
            );

            let to = pose_with_component(base_to, slot, bad);
            let mv = linear_move(base_from, to, Speed::MmPerSec(10.0), Termination::Fine);
            let err = assert_nonfinite_err(
                mv.duration_s(),
                &format!("Linear.to[{slot}]={tok} duration_s"),
            );
            assert!(
                err.to_string().contains("Linear.to"),
                "错误需定位 Linear.to：{err}"
            );
            assert_nonfinite_err(
                mv.point_at(0.5, None),
                &format!("Linear.to[{slot}]={tok} point_at"),
            );
            assert_nonfinite_err(
                mv.sample(None, 0.1),
                &format!("Linear.to[{slot}]={tok} sample"),
            );
        }
    }
}

/// Circular 的 from/via/to Pose 六分量任一非有限：不得被 Arc::build 当合法圆。
#[test]
fn circular_poses_reject_non_finite_components() {
    let from = Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let via = Pose::new(0.0, 1.0, 0.0, 0.0, 0.0, 0.0);
    let to = Pose::new(-1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for tok in bad_tokens() {
        let bad: f64 = tok.parse().expect("bad f64 token");
        for slot in 0..6 {
            for which in 0..3 {
                let (label, f, v, t) = match which {
                    0 => (
                        "Circular.from",
                        pose_with_component(from, slot, bad),
                        via,
                        to,
                    ),
                    1 => (
                        "Circular.via",
                        from,
                        pose_with_component(via, slot, bad),
                        to,
                    ),
                    _ => ("Circular.to", from, via, pose_with_component(to, slot, bad)),
                };
                let mv = circular_move(f, v, t, Speed::MmPerSec(5.0));
                let err = assert_nonfinite_err(
                    mv.duration_s(),
                    &format!("{label}[{slot}]={tok} duration_s"),
                );
                assert!(err.to_string().contains(label), "错误需定位 {label}：{err}");
                assert_nonfinite_err(
                    mv.point_at(0.5, None),
                    &format!("{label}[{slot}]={tok} point_at"),
                );
                assert_nonfinite_err(
                    mv.sample(None, 0.1),
                    &format!("{label}[{slot}]={tok} sample"),
                );
            }
        }
    }
}

/// 有限但共线/重合的圆弧仍返回 DegenerateArc（不得被新守卫误改成 NonFiniteInput）。
#[test]
fn finite_degenerate_arcs_still_report_degenerate() {
    let collinear = circular_move(
        Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        Pose::new(2.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        Speed::MmPerSec(10.0),
    );
    assert!(matches!(
        collinear.duration_s(),
        Err(TrajError::DegenerateArc { .. })
    ));
    assert!(matches!(
        collinear.point_at(0.5, None),
        Err(TrajError::DegenerateArc { .. })
    ));

    let coincident = circular_move(
        Pose::new(1.0, 2.0, 3.0, 0.0, 0.0, 0.0),
        Pose::new(1.0, 2.0, 3.0, 0.0, 0.0, 0.0),
        Pose::new(1.0, 2.0, 3.0, 0.0, 0.0, 0.0),
        Speed::MmPerSec(10.0),
    );
    assert!(matches!(
        coincident.duration_s(),
        Err(TrajError::DegenerateArc { .. })
    ));
}

/// 正控：合法三点圆弧的时长/采样点逐值保持既有语义（半径 1 半圆）。
#[test]
fn legal_circular_move_keeps_exact_geometry_and_timeline() {
    let from = Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let via = Pose::new(0.0, 1.0, 0.0, 0.0, 0.0, 0.0);
    let to = Pose::new(-1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mv = circular_move(from, via, to, Speed::MmPerSec(1.0));
    let duration = mv.duration_s().expect("legal arc duration");
    assert!(close(duration, std::f64::consts::PI, 1e-9), "{duration}");

    let samples = mv.sample(None, 0.2).expect("legal arc samples");
    assert_eq!(samples.len(), 17, "ceil(pi/0.2)=16 ⇒ 17 点");
    for (k, s) in samples.iter().enumerate() {
        let p = s.tcp.expect("arc tcp");
        let r = (p.x * p.x + p.y * p.y).sqrt();
        assert!(close(r, 1.0, 1e-9), "k={k} 半径应为 1：{p:?}");
        assert!(close(p.z, 0.0, 1e-12), "k={k} z 应为 0：{p:?}");
        assert_eq!(s.s, if k == 16 { 1.0 } else { k as f64 / 16.0 });
        assert!(close(s.t_s, duration * s.s, 1e-12), "k={k} t_s");
        assert!(!s.blend_ignored);
        assert!(s.joints.is_none());
    }
    let mid = samples[8].tcp.unwrap();
    assert!(
        close(mid.x, 0.0, 1e-9) && close(mid.y, 1.0, 1e-9),
        "中点应过 via：{mid:?}"
    );
    let last = samples.last().unwrap().tcp.unwrap();
    assert!(
        close(last.x, -1.0, 1e-9) && close(last.y, 0.0, 1e-9),
        "末点应为 to：{last:?}"
    );

    // 另一平面：端点 s=0/1 精确落在 from/to 位置，全点 finite。
    let mv2 = circular_move(
        Pose::new(0.0, 0.0, 1.0, 10.0, 20.0, 30.0),
        Pose::new(1.0, 0.0, 2.0, 15.0, 25.0, 35.0),
        Pose::new(0.0, 0.0, 3.0, 20.0, 30.0, 40.0),
        Speed::MmPerSec(10.0),
    );
    let start = mv2.point_at(0.0, None).expect("start").tcp.unwrap();
    let end = mv2.point_at(1.0, None).expect("end").tcp.unwrap();
    assert!(close(start.x, 0.0, 1e-9) && close(start.z, 1.0, 1e-9));
    assert!(close(end.x, 0.0, 1e-9) && close(end.z, 3.0, 1e-9));
    for s in mv2.sample(None, 0.1).expect("legal tilted arc") {
        let p = s.tcp.unwrap();
        assert!(p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        assert!(p.w.is_finite() && p.p.is_finite() && p.r.is_finite());
        assert!(s.t_s.is_finite() && s.s.is_finite());
    }
}

/// 正控：既有 inline traj 测试的线性/关节插值、CNT、point_at clamp 语义逐值不变。
#[test]
fn legal_moves_and_policies_keep_existing_semantics() {
    let from = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let to = Pose::new(100.0, 0.0, 0.0, 90.0, 0.0, 0.0);
    let mv = linear_move(from, to, Speed::MmPerSec(50.0), Termination::Fine);
    assert!(close(mv.duration_s().unwrap(), 2.0, 1e-12));
    let samples = mv.sample(None, 0.5).expect("linear samples");
    assert_eq!(samples.len(), 5);
    let mid = samples[2].tcp.unwrap();
    assert!(close(mid.x, 50.0, 1e-9), "{mid:?}");
    assert!(close(mid.w, 45.0, 1e-9), "姿态测地线中点：{mid:?}");
    assert!(samples.iter().all(|s| s.joints.is_none()));
    assert!(close(samples[4].t_s, 2.0, 1e-12));
    assert_eq!(samples[4].s, 1.0);

    // point_at clamp 0..1 语义不变。
    let p0 = mv.point_at(-1.0, None).expect("clamp low");
    assert_eq!(p0.s, 0.0);
    assert!(close(p0.tcp.unwrap().x, 0.0, 1e-12));
    let p1 = mv.point_at(2.5, None).expect("clamp high");
    assert_eq!(p1.s, 1.0);
    assert!(close(p1.tcp.unwrap().x, 100.0, 1e-12));
    let ph = mv.point_at(0.5, None).expect("half");
    assert_eq!(ph.s, 0.5);
    assert!(close(ph.tcp.unwrap().x, 50.0, 1e-12));

    // 非有限 s 不得产出 NaN 采样。
    assert_nonfinite_err(mv.point_at(f64::NAN, None), "point_at NaN s");
    assert_nonfinite_err(mv.point_at(f64::INFINITY, None), "point_at Inf s");

    // dt 非正/非有限仍 Err。
    for dt in [0.0, -0.1, f64::INFINITY, f64::NEG_INFINITY] {
        let err = mv.sample(None, dt).expect_err("bad dt");
        assert_eq!(err, TrajError::NonPositiveDt { value: dt });
    }
    let nan_dt_err = mv.sample(None, f64::NAN).expect_err("NaN dt");
    match nan_dt_err {
        TrajError::NonPositiveDt { value } => assert!(value.is_nan()),
        other => panic!("NaN dt 期待 NonPositiveDt，实得 {other:?}"),
    }

    // CNT 默认 Reject / StopAtTarget 逐值保持。
    let cnt = Move {
        termination: Termination::Cnt(50),
        ..mv.clone()
    };
    assert_eq!(
        cnt.sample(None, 0.5),
        Err(TrajError::CntNeedsBlendModel(50))
    );
    let fine = Move {
        termination: Termination::Fine,
        ..mv.clone()
    };
    let fine_samples = fine.sample(None, 0.5).expect("fine");
    let cnt_samples = cnt
        .sample_with(None, 0.5, CntPolicy::StopAtTarget)
        .expect("cnt stop at target");
    assert_eq!(cnt_samples.len(), fine_samples.len());
    for (a, b) in cnt_samples.iter().zip(fine_samples.iter()) {
        assert!(a.blend_ignored);
        assert!(!b.blend_ignored);
        assert_eq!(a.t_s, b.t_s);
        assert_eq!(a.s, b.s);
        assert_eq!(a.tcp, b.tcp);
        assert_eq!(a.joints, b.joints);
    }

    // demo_moves：时长 6.8s，四段采样点 37/25/41/37，首末点与时间轴精确。
    let moves = demo_moves();
    let dts = [1.8, 1.2, 2.0, 1.8];
    let expected_lens = [37usize, 25, 41, 37];
    let mut total = 0.0;
    let mut points = 0usize;
    for (idx, (mv, &dt)) in moves.iter().zip(dts.iter()).enumerate() {
        assert_eq!(mv.duration_s().unwrap(), dt, "move {idx} duration");
        let samples: Vec<Sample> = mv.sample(None, 0.05).expect("demo move samples");
        assert_eq!(samples.len(), expected_lens[idx], "move {idx} count");
        points += samples.len();
        assert_eq!(samples[0].t_s, 0.0);
        assert_eq!(samples[0].s, 0.0);
        assert_eq!(samples.last().unwrap().s, 1.0);
        assert!(close(samples.last().unwrap().t_s, dt, 1e-12));
        if let Segment::Joint { from, to } = &mv.segment {
            let first = samples[0].joints.unwrap();
            let last = samples.last().unwrap().joints.unwrap();
            for i in 0..6 {
                assert!(close(first[i], from[i], 1e-12), "move {idx} first[{i}]");
                assert!(close(last[i], to[i], 1e-12), "move {idx} last[{i}]");
            }
            // 中点线性插值。
            let mid_k = samples.len() / 2;
            let s_mid = samples[mid_k].s;
            let mid_j = samples[mid_k].joints.unwrap();
            for i in 0..6 {
                let expect = from[i] + (to[i] - from[i]) * s_mid;
                assert!(close(mid_j[i], expect, 1e-12), "move {idx} mid[{i}]");
            }
        }
        assert!(samples.iter().all(|s| !s.blend_ignored && !s.t_s.is_nan()));
        total += samples.last().unwrap().t_s;
    }
    assert_eq!(points, 140);
    assert!(close(total, 6.8, 1e-12), "total {total}");
}

/// 合法 Seconds 采样点数 `ceil(T/dt).max(1)+1` 与 t_s/s 语义正控。
#[test]
fn legal_seconds_sampling_count_and_timeline() {
    let mv = joint_move([0.0; 6], [10.0; 6], Speed::Seconds(1.0), Termination::Fine);
    let samples = mv.sample(None, 0.3).expect("sample");
    assert_eq!(samples.len(), 5, "ceil(1/0.3)=4 ⇒ 5 点");
    for (k, s) in samples.iter().enumerate() {
        assert_eq!(s.s, if k == 4 { 1.0 } else { k as f64 / 4.0 });
        assert!(close(s.t_s, s.s, 1e-12));
        assert!(close(s.joints.unwrap()[0], 10.0 * s.s, 1e-12));
    }
    // 总时长为 0 时仍至少 1 个步长（2 点），与旧行为一致。
    let zero = joint_move([0.0; 6], [0.0; 6], Speed::Seconds(0.0), Termination::Fine);
    assert_eq!(
        zero.duration_s(),
        Err(TrajError::NonPositiveSpeed { value: 0.0 })
    );
    let tiny = joint_move([0.0; 6], [0.0; 6], Speed::Seconds(0.1), Termination::Fine);
    // total/dt < 1 ⇒ ceil=1 ⇒ steps=1 ⇒ 2 点。
    let samples = tiny.sample(None, 0.5).expect("tiny");
    assert_eq!(samples.len(), 2);
    assert_eq!(samples[0].s, 0.0);
    assert_eq!(samples[1].s, 1.0);
    assert!(close(samples[1].t_s, 0.1, 1e-12));
}
