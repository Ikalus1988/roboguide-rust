//! `PreparedModel` 热路径复用防回归：构造次数 / 构造期 FK 调用计数。
//!
//! 单独一个集成测试进程（本文件只有一个测试）避免其他测试共享全局计数器；
//! `cargo test --workspace` 下每个测试二进制是独立进程。

use rgx_kin::fk::{
    PreparedModel, forward, prepared_model_test_counters, reset_prepared_model_test_counters,
};
use rgx_kin::ik::{self, IkOptions};
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::pose::Pose;
use rgx_kin::reach::{ReachOptions, check_points};

const OFFSET: &str = include_str!("../../../tests/fixtures/wrist_offset-3d.def");

fn load() -> RobotModel {
    parse_robot_def(OFFSET).expect("synthetic offset wrist def")
}

#[test]
fn reach_batch_and_prepared_ik_construct_prepared_model_once() {
    let model = load();
    let target_q = [12.0, 8.0, -6.0, 4.0, 5.0, 9.0];
    let target = forward(&model, &target_q).unwrap().tcp_pose();
    let zero_pose = forward(&model, &[0.0; 6]).unwrap().tcp_pose();

    // 基准：一次 PreparedModel::new = 1 次构造 + 一次构造期 FK 探测。
    reset_prepared_model_test_counters();
    let prepared = PreparedModel::new(&model);
    let (one_construct, one_probe_fk) = prepared_model_test_counters();
    assert_eq!(one_construct, 1);
    assert!(
        one_probe_fk > 0,
        "PreparedModel::new 必须做 FK 探测（否则计数断言没牙）"
    );

    // 预构造入口不重复构造，也不重跑歧义/球壳 FK 探测。
    reset_prepared_model_test_counters();
    let opts = IkOptions::default();
    let full = ik::solve_with_prepared(&model, &prepared, &target, &opts).unwrap();
    let early =
        ik::solve_early_with_prepared(&model, &prepared, &target, &opts, 1, &|_| true).unwrap();
    let from = ik::solve_from_with_prepared(&model, &prepared, &target, &target_q, &opts).unwrap();
    let (c_reuse, fk_reuse) = prepared_model_test_counters();
    assert_eq!(
        (c_reuse, fk_reuse),
        (0, 0),
        "solve_with_prepared / solve_early_with_prepared / solve_from_with_prepared 不得重复构造"
    );
    assert!(!full.is_empty());
    assert!(!early.is_empty());
    assert!(from.is_some());

    // 旧公开 API 兼容且语义逐字段一致：每次调用只构造一次。
    reset_prepared_model_test_counters();
    let legacy = ik::solve(&model, &target, &opts).unwrap();
    let (c_legacy, fk_legacy) = prepared_model_test_counters();
    assert_eq!(c_legacy, 1);
    assert_eq!(fk_legacy, one_probe_fk);
    assert_eq!(full, legacy, "预构造入口与旧入口必须给出相同解集");

    // reach 批量（并行路径）：12 点只构造一次、只做一次构造期 FK 探测。
    let points: Vec<(String, Pose)> = (0..12).map(|i| (format!("P[{i}]"), zero_pose)).collect();
    let reach_opts = ReachOptions {
        max_threads: Some(2),
        ik: IkOptions {
            max_seeds: 1,
            max_iterations: 20,
            ..IkOptions::default()
        },
        ..ReachOptions::default()
    };
    reset_prepared_model_test_counters();
    let report = check_points(&model, &points, &reach_opts);
    let (c_batch, fk_batch) = prepared_model_test_counters();
    assert_eq!(report.points.len(), 12);
    assert_eq!(c_batch, 1, "12 点批量只能构造一次 PreparedModel");
    assert_eq!(fk_batch, one_probe_fk, "批量不能逐点重复构造期 FK 探测");
    assert_eq!(report.reachable(), 12);

    // reach 单点（串行路径）同样只构造一次。
    reset_prepared_model_test_counters();
    let one = check_points(&model, &points[..1], &reach_opts);
    let (c_one, fk_one) = prepared_model_test_counters();
    assert_eq!(one.reachable(), 1);
    assert_eq!(c_one, 1);
    assert_eq!(fk_one, one_probe_fk);

    // 空输入不浪费构造。
    reset_prepared_model_test_counters();
    let empty = check_points(&model, &[], &reach_opts);
    assert_eq!(empty.points.len(), 0);
    assert_eq!(prepared_model_test_counters(), (0, 0));
}
