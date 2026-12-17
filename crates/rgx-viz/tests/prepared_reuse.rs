//! `evaluate_live_ik` 单帧拖动只构造一次 `PreparedModel`（防回归：旧路径 2 次）。

use rgx_kin::fk::{
    PreparedModel, forward, prepared_model_test_counters, reset_prepared_model_test_counters,
};
use rgx_kin::model::parse_robot_def;
use rgx_viz::studio::ik_live::{LiveIkOptions, evaluate_live_ik};

const OFFSET: &str = include_str!("../../../tests/fixtures/wrist_offset-3d.def");

#[test]
fn live_ik_single_frame_constructs_prepared_model_once() {
    let model = parse_robot_def(OFFSET).expect("synthetic offset wrist def");
    let joints = [12.0, 8.0, -6.0, 4.0, 5.0, 9.0];
    let target = forward(&model, &joints).unwrap().tcp_pose();

    reset_prepared_model_test_counters();
    let _baseline = PreparedModel::new(&model);
    let (one_construct, one_probe_fk) = prepared_model_test_counters();
    assert_eq!(one_construct, 1);
    assert!(one_probe_fk > 0);

    reset_prepared_model_test_counters();
    let report = evaluate_live_ik(&model, None, &target, joints, &LiveIkOptions::default())
        .expect("live IK must succeed on a reachable synthetic pose");
    let (constructs, probe_fk) = prepared_model_test_counters();
    assert_eq!(
        constructs, 1,
        "单帧拖动只允许构造一次 PreparedModel（旧路径会再构造一次）"
    );
    assert_eq!(
        probe_fk, one_probe_fk,
        "单帧拖动只允许做一次 PreparedModel 构造期 FK 探测"
    );
    assert!(report.joints.is_some(), "可达目标必须给出关节解");
}
