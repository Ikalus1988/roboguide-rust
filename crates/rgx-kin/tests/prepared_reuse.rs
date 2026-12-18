//! `PreparedModel` 热路径复用防回归：构造次数 / 构造期 FK 调用计数。
//!
//! 单独一个集成测试进程（本文件只有一个测试）避免其他测试共享全局计数器；
//! `cargo test --workspace` 下每个测试二进制是独立进程。

use rgx_kin::fk::{
    PreparedModel, forward, prepared_model_test_counters, prepared_model_test_global_counters,
    reset_prepared_model_test_counters, reset_prepared_model_test_global_counters,
};
use rgx_kin::ik::{self, IkOptions};
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::pose::Pose;
use rgx_kin::reach::{ReachOptions, check_points, check_points_with_prepared};

const OFFSET: &str = include_str!("../../../tests/fixtures/wrist_offset-3d.def");

/// 文件级互斥：本文件内多个 `#[test]` 共享跨线程全局计数器，必须串行执行，
/// 否则并发用例的 `PreparedModel::new` 会污染全局 delta 断言。
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn load() -> RobotModel {
    parse_robot_def(OFFSET).expect("synthetic offset wrist def")
}

#[test]
fn reach_batch_and_prepared_ik_construct_prepared_model_once() {
    let _guard = test_lock();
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

/// `EquivModel`（`KinematicModel::prepared_robot() == None`）传给三条
/// `*_with_prepared` 入口必须 fail-closed 返回 `Err(IkError::Kinematics)`。
#[test]
fn equiv_model_is_rejected_by_all_prepared_ik_entries() {
    let _guard = test_lock();
    let model = load();
    let prepared = PreparedModel::new(&model);
    let equiv = rgx_kin::equiv::EquivModel::from_json(include_str!(
        "../../../tests/fixtures/equiv_synth_model.json"
    ))
    .expect("synthetic equiv model fixture must parse");
    let target = forward(&model, &[12.0, 8.0, -6.0, 4.0, 5.0, 9.0])
        .unwrap()
        .tcp_pose();
    let opts = IkOptions::default();
    for (label, res) in [
        (
            "solve_with_prepared",
            ik::solve_with_prepared(&equiv, &prepared, &target, &opts).map(|_| ()),
        ),
        (
            "solve_early_with_prepared",
            ik::solve_early_with_prepared(&equiv, &prepared, &target, &opts, 1, &|_| true)
                .map(|_| ()),
        ),
        (
            "solve_from_with_prepared",
            ik::solve_from_with_prepared(&equiv, &prepared, &target, &[0.0; 6], &opts).map(|_| ()),
        ),
    ] {
        match res {
            Err(rgx_kin::ik::IkError::Kinematics(msg)) => {
                assert!(
                    msg.contains("PreparedModel") && msg.contains("model instance"),
                    "{label}: unexpected message {msg}"
                );
            }
            other => panic!("{label}: EquivModel must be rejected fail-closed, got {other:?}"),
        }
    }
}

/// `check_points_with_prepared` 多线程 worker 分支：汇总点数/标签顺序与串行逐位一致，
/// 且不一致的 worker 计数不得丢点或重排。
#[test]
fn reach_parallel_workers_aggregate_counts_and_keep_serial_order() {
    let _guard = test_lock();
    let model = load();
    let prepared = PreparedModel::new(&model);
    let zero_pose = forward(&model, &[0.0; 6]).unwrap().tcp_pose();
    // 16 点 >= PARALLEL_MIN_POINTS(8)，max_threads=4 会走多 worker 分支；
    // 偶数可达 / 奇数远点不可达，逐点 verdict 可预测。
    let points: Vec<(String, Pose)> = (0..16)
        .map(|i| {
            if i % 2 == 0 {
                (format!("OK[{i}]"), zero_pose)
            } else {
                (
                    format!("FAR[{i}]"),
                    Pose::new(9000.0 + i as f64, 0.0, 0.0, 0.0, 0.0, 0.0),
                )
            }
        })
        .collect();
    let base = ReachOptions {
        ik: IkOptions {
            max_seeds: 1,
            max_iterations: 20,
            ..IkOptions::default()
        },
        ..ReachOptions::default()
    };
    let serial_opts = ReachOptions {
        max_threads: Some(1),
        ..base.clone()
    };
    let parallel_opts = ReachOptions {
        max_threads: Some(4),
        ..base
    };

    reset_prepared_model_test_counters();
    reset_prepared_model_test_global_counters();
    let serial = check_points_with_prepared(&model, &prepared, &points, &serial_opts)
        .expect("serial reach with matching prepared");
    let parallel = check_points_with_prepared(&model, &prepared, &points, &parallel_opts)
        .expect("parallel reach with matching prepared");
    assert_eq!(serial.points.len(), 16);
    assert_eq!(
        parallel, serial,
        "多线程 worker 汇总必须与串行逐点/顺序/计数完全一致"
    );
    assert_eq!(parallel.reachable(), 8, "可达 worker 计数汇总");
    assert_eq!(parallel.unreachable(), 8, "不可达 worker 计数汇总");
    assert_eq!(
        parallel.reachable() + parallel.unreachable(),
        points.len(),
        "汇总计数必须覆盖全部点位"
    );
    for ((label, _), got) in points.iter().zip(parallel.points.iter()) {
        assert_eq!(&got.label, label, "worker 输出必须按原索引归位");
    }
    assert_eq!(
        prepared_model_test_counters(),
        (0, 0),
        "复用的 prepared 不得在调用线程重建"
    );
    assert_eq!(
        prepared_model_test_global_counters(),
        (0, 0),
        "复用的 prepared 不得在任何 worker 线程重建"
    );
}

#[test]
fn prepared_model_mismatch_is_rejected_and_attach_joints_reuses_prepared() {
    let _guard = test_lock();
    let model = load();
    let other = load();
    let prepared = PreparedModel::new(&model);
    assert!(prepared.matches(&model), "same instance must match");
    assert!(
        !prepared.matches(&other),
        "distinct RobotModel instance must not match"
    );

    // IK 三个 *_with_prepared 入口：错配必须返回 Err(IkError::Kinematics)，不许静默混算。
    let target = forward(&model, &[12.0, 8.0, -6.0, 4.0, 5.0, 9.0])
        .unwrap()
        .tcp_pose();
    let opts = IkOptions::default();
    for (label, res) in [
        (
            "solve_with_prepared",
            ik::solve_with_prepared(&other, &prepared, &target, &opts).map(|_| ()),
        ),
        (
            "solve_early_with_prepared",
            ik::solve_early_with_prepared(&other, &prepared, &target, &opts, 1, &|_| true)
                .map(|_| ()),
        ),
        (
            "solve_from_with_prepared",
            ik::solve_from_with_prepared(&other, &prepared, &target, &[0.0; 6], &opts).map(|_| ()),
        ),
    ] {
        match res {
            Err(rgx_kin::ik::IkError::Kinematics(msg)) => {
                assert!(
                    msg.contains("PreparedModel") && msg.contains("model instance"),
                    "{label}: unexpected message {msg}"
                );
            }
            other_err => panic!("{label}: mismatch must be rejected, got {other_err:?}"),
        }
    }

    // reach 复用入口同样拒绝错配。
    let points: Vec<(String, Pose)> = vec![("P[0]".to_string(), target)];
    let err = rgx_kin::reach::check_points_with_prepared(
        &other,
        &prepared,
        &points,
        &ReachOptions::default(),
    )
    .expect_err("reach mismatch must be rejected");
    assert!(err.contains("PreparedModel"), "{err}");

    // traj：L/C 补关节复用 prepared 时 0 构造；旧 attach_joints 仍自动构造 1 次且结果一致。
    let pose = forward(&model, &[0.0; 6]).unwrap().tcp_pose();
    let mk_samples = || {
        vec![
            rgx_kin::traj::Sample {
                t_s: 0.0,
                s: 0.0,
                tcp: Some(pose),
                joints: None,
                blend_ignored: false,
            },
            rgx_kin::traj::Sample {
                t_s: 1.0,
                s: 1.0,
                tcp: Some(pose),
                joints: None,
                blend_ignored: false,
            },
        ]
    };

    reset_prepared_model_test_counters();
    let mut reused = mk_samples();
    let filled =
        rgx_kin::traj::attach_joints_with_prepared(&model, &prepared, &mut reused, [0.0; 6])
            .expect("attach_joints_with_prepared must work");
    assert_eq!(filled, 2);
    assert_eq!(
        prepared_model_test_counters(),
        (0, 0),
        "attach_joints_with_prepared 不得重复构造 PreparedModel"
    );

    reset_prepared_model_test_counters();
    let mut legacy_samples = mk_samples();
    let legacy_filled = rgx_kin::traj::attach_joints(&model, &mut legacy_samples, [0.0; 6])
        .expect("legacy attach_joints must still work");
    assert_eq!(legacy_filled, 2);
    assert_eq!(
        prepared_model_test_counters().0,
        1,
        "旧 attach_joints 仍自行构造 1 次（兼容入口）"
    );
    for (a, b) in reused.iter().zip(legacy_samples.iter()) {
        assert_eq!(a.joints, b.joints, "预构造与旧入口补出的关节角必须一致");
    }

    // 错配给 attach_joints_with_prepared 必须显式 Err（不静默补错模型）。
    let mut mismatched = mk_samples();
    let (done, why) =
        rgx_kin::traj::attach_joints_with_prepared(&other, &prepared, &mut mismatched, [0.0; 6])
            .expect_err("attach_joints_with_prepared mismatch must be rejected");
    assert_eq!(done, 0);
    assert!(why.contains("PreparedModel"), "{why}");

    // 纯 J 采样（全部已有 joints）不构造 PreparedModel。
    reset_prepared_model_test_counters();
    let mut j_only = vec![rgx_kin::traj::Sample {
        t_s: 0.0,
        s: 0.0,
        tcp: Some(pose),
        joints: Some([0.0; 6]),
        blend_ignored: false,
    }];
    assert_eq!(
        rgx_kin::traj::attach_joints(&model, &mut j_only, [0.0; 6]).unwrap(),
        0
    );
    assert_eq!(
        prepared_model_test_counters(),
        (0, 0),
        "纯 J 段（已有 joints）不得构造 PreparedModel"
    );
}

/// 自证探针 + 跨线程盲区回归：
/// 1) 子线程里 `PreparedModel::new` 只增加全局计数，调用线程线程局部仍为 0
///    （证明旧线程局部断言对 worker 重建天然盲视）；
/// 2) `check_points_with_prepared` 多线程 worker 跑完后全局增量精确为 (0, 0)
///    （证明复用路径没有任何 worker 重建 `PreparedModel`）。
#[test]
fn global_counter_sees_worker_threads_and_parallel_reuse_stays_zero() {
    let _guard = test_lock();
    let model = load();
    let zero_pose = forward(&model, &[0.0; 6]).unwrap().tcp_pose();

    // 探针：在子线程构造 1 次 PreparedModel。
    reset_prepared_model_test_counters();
    reset_prepared_model_test_global_counters();
    std::thread::spawn(|| {
        let model = load();
        let _prepared = PreparedModel::new(&model);
    })
    .join()
    .expect("probe thread must not panic");
    assert_eq!(
        prepared_model_test_counters(),
        (0, 0),
        "调用线程线程局部计数对子线程构造天然盲视（旧断言盲区自证）"
    );
    let (probe_construct, probe_fk) = prepared_model_test_global_counters();
    assert!(
        probe_construct >= 1,
        "跨线程全局计数必须观测到子线程的 PreparedModel::new（实得 {probe_construct}），否则测试没牙"
    );
    assert!(
        probe_fk > 0,
        "跨线程全局计数必须观测到子线程构造期 FK 探测（实得 {probe_fk}）"
    );

    // 多线程 reach 复用预构造 PreparedModel：所有 worker 均不得重建。
    let prepared = PreparedModel::new(&model);
    let points: Vec<(String, Pose)> = (0..16).map(|i| (format!("P[{i}]"), zero_pose)).collect();
    let opts = ReachOptions {
        max_threads: Some(4),
        ik: IkOptions {
            max_seeds: 1,
            max_iterations: 20,
            ..IkOptions::default()
        },
        ..ReachOptions::default()
    };
    reset_prepared_model_test_counters();
    reset_prepared_model_test_global_counters();
    let report = check_points_with_prepared(&model, &prepared, &points, &opts)
        .expect("parallel reach with matching prepared");
    assert_eq!(report.points.len(), 16);
    assert_eq!(
        prepared_model_test_global_counters(),
        (0, 0),
        "多线程 worker 复用 prepared 时全局构造/FK 探测增量必须精确为 0"
    );
    assert_eq!(prepared_model_test_counters(), (0, 0));
}
