//! FK 关节输入边界：任何非有限关节角（NaN/±Inf）必须在计算前被拒绝，
//! 所有公开 FK 入口统一返回可读 `FkError::NonFiniteJoint { axis }`（1 基轴号），
//! 不产出 NaN 位姿 / 雅可比 / 几何量。
//!
//! 夹具全部是仓库自带合成 XML（`tests/fixtures/synth6-3d.def`）或本文件内联合成链；
//! 不读厂商真源、不连控制器。

use rgx_kin::fk::{FkError, KinematicModel, PreparedModel, forward, forward_tcp, tcp_deviation};
use rgx_kin::model::{Link, ParallelLink, PxyzRxyz, RobotModel, parse_robot_def};

const SYNTH6: &str = include_str!("../../../tests/fixtures/synth6-3d.def");

fn synth6() -> RobotModel {
    let model = parse_robot_def(SYNTH6).expect("synthetic 6-axis def fixture");
    assert_eq!(model.joint_count(), 6);
    model
}

fn bad_values() -> [f64; 4] {
    // `1e999` 在 ASCII 文本里是溢出成 +Inf 的常见坏输入；用 parse 构造避免字面量编译错误。
    let overflow: f64 = "1e999"
        .parse()
        .expect("Rust parses overflowing decimal float to inf");
    assert!(overflow.is_infinite(), "{overflow:?}");
    [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, overflow]
}

fn with_axis(base: &[f64; 6], axis: usize, value: f64) -> Vec<f64> {
    let mut q = base.to_vec();
    q[axis] = value;
    q
}

fn expect_non_finite(entry: &str, result: Result<impl std::fmt::Debug, FkError>, axis: usize) {
    let err = match result {
        Ok(v) => panic!("{entry}: 非有限关节 J{axis} 必须 Err，实得 Ok({v:?})"),
        Err(e) => e,
    };
    assert_eq!(
        err,
        FkError::NonFiniteJoint { axis },
        "{entry}: 错轴号或错误类型不对"
    );
}

#[test]
fn all_public_fk_entries_reject_every_non_finite_axis() {
    let model = synth6();
    let prepared = PreparedModel::new(&model);
    let base = [0.0; 6];

    for (axis, _) in base.iter().enumerate() {
        for value in bad_values() {
            let q = with_axis(&base, axis, value);
            let expect_axis = axis + 1;

            expect_non_finite("forward", forward(&model, &q), expect_axis);
            expect_non_finite("forward_tcp", forward_tcp(&model, &q), expect_axis);
            expect_non_finite(
                "tcp_pose",
                KinematicModel::tcp_pose(&model, &q),
                expect_axis,
            );
            expect_non_finite("PreparedModel::tcp", prepared.tcp(&q), expect_axis);
            expect_non_finite(
                "PreparedModel::tcp_with_jacobian",
                prepared.tcp_with_jacobian(&q),
                expect_axis,
            );

            // geometry 经 `forward().ok()?` ⇒ 错误路径必须返回 None，不能 Some(NaN)。
            let g = model.geometry("elbow_angle_deg", &q);
            assert_eq!(
                g, None,
                "geometry: 非有限 J{expect_axis} 必须 None，实得 {g:?}"
            );
        }
    }
}

#[test]
fn non_finite_joint_label_is_one_based_and_readable() {
    for axis in 1..=6 {
        let err = FkError::NonFiniteJoint { axis };
        let msg = err.to_string();
        assert!(msg.contains(&format!("J{axis}")), "{msg}");
        assert!(msg.contains("finite"), "{msg}");
        assert!(!msg.contains("J0"), "{msg}");
    }
    // 保持 FkError: PartialEq + Eq（新变体只含 usize）。
    assert_eq!(
        FkError::NonFiniteJoint { axis: 2 },
        FkError::NonFiniteJoint { axis: 2 }
    );
    assert_ne!(
        FkError::NonFiniteJoint { axis: 2 },
        FkError::NonFiniteJoint { axis: 3 }
    );
}

#[test]
fn joint_count_mismatch_takes_priority_over_non_finite_values() {
    let model = synth6();
    let prepared = PreparedModel::new(&model);

    for (q, got) in [
        (vec![f64::NAN], 1usize),
        (vec![0.0, f64::NAN, 0.0, 0.0, 0.0], 5),
        (vec![0.0; 7], 7),
        (vec![], 0),
    ] {
        let expected = Err(FkError::JointCountMismatch { need: 6, got });
        assert_eq!(
            forward(&model, &q).map(|_| ()),
            expected,
            "forward len={got}"
        );
        assert_eq!(
            forward_tcp(&model, &q).map(|_| ()),
            expected,
            "forward_tcp len={got}"
        );
        assert_eq!(
            KinematicModel::tcp_pose(&model, &q).map(|_| ()),
            expected,
            "tcp_pose len={got}"
        );
        assert_eq!(
            prepared.tcp(&q).map(|_| ()),
            expected,
            "PreparedModel::tcp len={got}"
        );
        assert_eq!(
            prepared.tcp_with_jacobian(&q).map(|_| ()),
            expected,
            "tcp_with_jacobian len={got}"
        );
        assert_eq!(
            model.geometry("elbow_angle_deg", &q),
            None,
            "geometry len={got}"
        );
    }
}

#[test]
fn valid_finite_values_still_succeed_and_stay_bitwise_consistent() {
    let model = synth6();
    let prepared = PreparedModel::new(&model);

    let cases: [&[f64; 6]; 7] = [
        &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        &[-0.0, -0.0, -0.0, -0.0, -0.0, -0.0],
        &[12.5, -7.25, 33.0, -0.5, 89.0, 180.0],
        &[-360.0, 360.0, -180.0, 90.0, -90.0, 0.0],
        &[1.0e-3, -1.0e-3, 2.5e-2, -3.75e-2, 1.0e-1, -2.0e-1],
        &[1.0e4, -1.0e4, 5.0e3, -5.0e3, 1.0e2, -1.0e2],
        &[1.0e308, -1.0e308, 0.0, 0.0, 0.0, 0.0],
    ];

    for q in cases {
        let full = forward(&model, q).unwrap_or_else(|e| panic!("合法有限关节 {q:?} 被拒: {e}"));
        let fast = forward_tcp(&model, q).expect("forward_tcp 合法有限关节必须 Ok");
        assert_eq!(
            fast, full.tcp,
            "forward_tcp 必须与 forward.tcp 逐位相同 {q:?}"
        );
        assert_eq!(
            KinematicModel::tcp_pose(&model, q).expect("tcp_pose"),
            full.tcp_pose(),
            "tcp_pose 与 forward.tcp_pose 一致 {q:?}"
        );
        let ptcp = prepared.tcp(q).expect("PreparedModel::tcp");
        assert_eq!(
            ptcp, fast,
            "PreparedModel::tcp 与 forward_tcp 逐位一致 {q:?}"
        );
        let (jtcp, linear, angular) = prepared.tcp_with_jacobian(q).expect("jacobian");
        assert_eq!(jtcp, fast, "雅可比入口 TCP 一致 {q:?}");
        assert!(
            linear.iter().flatten().all(|v| v.is_finite()),
            "{q:?}: {linear:?}"
        );
        assert!(
            angular.iter().flatten().all(|v| v.is_finite()),
            "{q:?}: {angular:?}"
        );

        assert!(!full.frames.is_empty(), "合法正控不能是空链");
        assert!(
            full.frames
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.is_finite()),
            "合法有限关节 {q:?} 的 frames 必须全有限"
        );
        if let Some(g) = model.geometry("elbow_angle_deg", q) {
            assert!(g.is_finite(), "合法有限关节 geometry 必须有限: {g}");
        }
    }
}

#[test]
fn tcp_deviation_propagates_non_finite_joint_error() {
    let model = synth6();
    let good = [[0.0; 6], [10.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
    let bad = [[0.0, 0.0, f64::NAN, 0.0, 0.0, 0.0]];
    let err = tcp_deviation(&model, &bad, &good).expect_err("非有限关节必须冒泡 FkError");
    assert_eq!(err, FkError::NonFiniteJoint { axis: 3 });
}

fn link(name: &str, joint: i32, zero: PxyzRxyz) -> Link {
    Link {
        name: name.to_string(),
        parent: None,
        joint_axis_index: joint,
        neg_direction: false,
        pxyz_rxyz_index: if joint >= 0 { 5 } else { -1 },
        to_zero: if zero.is_identity() {
            vec![]
        } else {
            vec![zero]
        },
        pre_mul: vec![],
        post_mul: vec![],
        parallel_link: None,
    }
}

#[test]
fn missing_parallel_crank_still_reported_for_valid_joints_and_non_finite_priority() {
    let mut model = RobotModel {
        name: "PLANAR-PARALLEL".to_string(),
        cad_file: "planar-parallel-3d.csb".to_string(),
        rods: vec![],
        parallel_crank: None,
        links: vec![
            link("LinkBase", -1, PxyzRxyz::default()),
            link("Axis1", 0, PxyzRxyz::default()),
            link(
                "Axis2",
                1,
                PxyzRxyz {
                    px: 1000.0,
                    ..PxyzRxyz::default()
                },
            ),
        ],
    };
    model.links[2].parallel_link = Some(ParallelLink {
        joint_axis_index: 0,
        neg_direction: false,
        offset_angle_deg: 0.0,
    });
    let prepared = PreparedModel::new(&model);

    // 合法关节仍按既有语义报缺曲柄。
    assert!(
        matches!(
            forward(&model, &[0.0, 0.0]),
            Err(FkError::MissingParallelCrank { .. })
        ),
        "合法关节缺曲柄必须保持 MissingParallelCrank"
    );
    assert!(
        matches!(
            prepared.tcp(&[0.0, 0.0]),
            Err(FkError::MissingParallelCrank { .. })
        ),
        "PreparedModel 合法关节缺曲柄必须保持 MissingParallelCrank"
    );

    // 关节非有限优先于缺曲柄（输入守卫在一切计算/机构分支之前）。
    let bad = [0.0, f64::NAN];
    assert_eq!(
        forward(&model, &bad),
        Err(FkError::NonFiniteJoint { axis: 2 })
    );
    assert_eq!(
        forward_tcp(&model, &bad),
        Err(FkError::NonFiniteJoint { axis: 2 })
    );
    assert_eq!(prepared.tcp(&bad), Err(FkError::NonFiniteJoint { axis: 2 }));
    assert_eq!(
        prepared.tcp_with_jacobian(&bad),
        Err(FkError::NonFiniteJoint { axis: 2 })
    );
}
