//! T50: every public IK entry must reject non-finite target poses with a
//! readable `IkError` before touching seeds, prepared geometry, or FK.
//! Legitimate targets and existing failure semantics stay unchanged.

use rgx_kin::fk::{PreparedModel, forward};
use rgx_kin::ik::{self, IkError, IkOptions};
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::pose::Pose;

const SYNTH6_DEF: &str = include_str!("../../../tests/fixtures/synth6-3d.def");

fn load_model() -> RobotModel {
    parse_robot_def(SYNTH6_DEF).expect("synthetic 6-axis def fixture must parse")
}

fn reachable_target(model: &RobotModel) -> Pose {
    forward(model, &[12.0, 8.0, -6.0, 4.0, 5.0, 9.0])
        .expect("valid joint vector must FK")
        .tcp_pose()
}

fn with_component(base: Pose, index: usize, value: f64) -> Pose {
    let mut v = [base.x, base.y, base.z, base.w, base.p, base.r];
    v[index] = value;
    Pose::new(v[0], v[1], v[2], v[3], v[4], v[5])
}

const COMPONENTS: [&str; 6] = ["x", "y", "z", "w", "p", "r"];
const NON_FINITE: [(&str, f64); 3] = [
    ("NaN", f64::NAN),
    ("+Inf", f64::INFINITY),
    ("-Inf", f64::NEG_INFINITY),
];

fn is_non_finite_target_error(err: &IkError, component: &str) -> bool {
    match err {
        IkError::Kinematics(msg) => {
            msg.contains("non-finite")
                && msg.contains("target")
                && msg.contains(component)
                && err.to_string().contains("non-finite target pose")
        }
        _ => false,
    }
}

fn assert_rejected<T: std::fmt::Debug>(entry: &str, component: &str, result: Result<T, IkError>) {
    match result {
        Err(err) if is_non_finite_target_error(&err, component) => {}
        Err(err) => panic!(
            "{entry}: component {component}: expected readable non-finite target error, got {err:?} ({err})"
        ),
        Ok(value) => {
            panic!("{entry}: component {component}: bad target must be rejected, got Ok({value:?})")
        }
    }
}

#[test]
fn all_public_entries_reject_every_non_finite_target_component() {
    let model = load_model();
    let prepared = PreparedModel::new(&model);
    let base = reachable_target(&model);
    let opts = IkOptions::default();
    let seed = [0.0; 6];
    let accept = |_: &ik::IkSolution| true;

    for (index, component) in COMPONENTS.iter().enumerate() {
        for (tag, value) in NON_FINITE {
            let target = with_component(base, index, value);
            let suffix = format!("{component}={tag}");

            assert_rejected(
                &format!("solve ({suffix})"),
                component,
                ik::solve(&model, &target, &opts),
            );
            assert_rejected(
                &format!("solve_with_prepared ({suffix})"),
                component,
                ik::solve_with_prepared(&model, &prepared, &target, &opts),
            );
            assert_rejected(
                &format!("solve_early ({suffix})"),
                component,
                ik::solve_early(&model, &target, &opts, 1, &accept),
            );
            assert_rejected(
                &format!("solve_early_with_prepared ({suffix})"),
                component,
                ik::solve_early_with_prepared(&model, &prepared, &target, &opts, 1, &accept),
            );
            assert_rejected(
                &format!("solve_from ({suffix})"),
                component,
                ik::solve_from(&model, &target, &seed, &opts),
            );
            assert_rejected(
                &format!("solve_from_with_prepared ({suffix})"),
                component,
                ik::solve_from_with_prepared(&model, &prepared, &target, &seed, &opts),
            );
            assert_rejected(
                &format!("solve_from_with_residual ({suffix})"),
                component,
                ik::solve_from_with_residual(&model, &target, &seed, &opts),
            );
        }
    }
}

#[test]
fn target_finiteness_is_checked_before_seed_limits_and_prepared_mismatch() {
    let model = load_model();
    let prepared = PreparedModel::new(&model);
    let other = load_model();
    let base = reachable_target(&model);
    let bad_target = with_component(base, 0, f64::NAN);

    let opts = IkOptions::default();

    // Bad target + NaN seed: target error must win, never a NaN residual or seed-driven failure.
    let bad_seed = [f64::NAN; 6];
    assert_rejected(
        "solve_from bad target + NaN seed",
        "x",
        ik::solve_from(&model, &bad_target, &bad_seed, &opts),
    );
    assert_rejected(
        "solve_from_with_residual bad target + NaN seed",
        "x",
        ik::solve_from_with_residual(&model, &bad_target, &bad_seed, &opts),
    );

    // Bad target + nonsensical/inverted limits: still the target error, not OutsideLimits.
    let bad_limits = IkOptions {
        limits: Some([[100.0, -100.0]; 6]),
        ..IkOptions::default()
    };
    assert_rejected(
        "solve bad target + inverted limits",
        "x",
        ik::solve(&model, &bad_target, &bad_limits),
    );
    assert_rejected(
        "solve_early bad target + inverted limits",
        "x",
        ik::solve_early(&model, &bad_target, &bad_limits, 1, &|_| true),
    );

    // Bad target + mismatched prepared model: target error wins (documented order).
    assert_rejected(
        "solve_with_prepared bad target + mismatch",
        "x",
        ik::solve_with_prepared(&other, &prepared, &bad_target, &opts),
    );
    assert_rejected(
        "solve_early_with_prepared bad target + mismatch",
        "x",
        ik::solve_early_with_prepared(&other, &prepared, &bad_target, &opts, 1, &|_| true),
    );
    assert_rejected(
        "solve_from_with_prepared bad target + mismatch",
        "x",
        ik::solve_from_with_prepared(&other, &prepared, &bad_target, &[0.0; 6], &opts),
    );
}

#[test]
fn valid_targets_keep_solution_sets_and_entry_point_equivalence() {
    let model = load_model();
    let prepared = PreparedModel::new(&model);
    let target_j = [12.0, 8.0, -6.0, 4.0, 5.0, 9.0];
    let target = reachable_target(&model);
    let opts = IkOptions::default();

    let full = ik::solve(&model, &target, &opts).expect("valid target must solve");
    let prepared_full =
        ik::solve_with_prepared(&model, &prepared, &target, &opts).expect("prepared solve");
    assert_eq!(
        full, prepared_full,
        "prepared entry must match legacy solve exactly"
    );
    assert!(
        !full.is_empty(),
        "valid target must yield at least one solution"
    );
    for sol in &full {
        assert!(
            sol.pos_err_mm <= opts.pos_tol_mm && sol.ori_err_deg <= opts.ori_tol_deg,
            "solution exceeds IK tolerance: {sol:?}"
        );
        let back = forward(&model, &sol.joints)
            .expect("FK of solution")
            .tcp_pose();
        let d = ((back.x - target.x).powi(2)
            + (back.y - target.y).powi(2)
            + (back.z - target.z).powi(2))
        .sqrt();
        assert!(d <= 1e-2, "FK roundtrip deviates by {d:.3e} mm");
    }
    for pair in full.windows(2) {
        assert!(
            pair[0].pos_err_mm <= pair[1].pos_err_mm,
            "not sorted by pos_err"
        );
        if pair[0].pos_err_mm == pair[1].pos_err_mm {
            assert!(
                pair[0].ori_err_deg <= pair[1].ori_err_deg,
                "tie not sorted by ori_err"
            );
        }
    }

    let early = ik::solve_early(&model, &target, &opts, 1, &|_| true).expect("early solve");
    let early_prepared =
        ik::solve_early_with_prepared(&model, &prepared, &target, &opts, 1, &|_| true)
            .expect("prepared early solve");
    assert!(!early.is_empty());
    assert_eq!(
        early, early_prepared,
        "prepared early entry must match legacy early solve"
    );

    let from = ik::solve_from(&model, &target, &target_j, &opts)
        .expect("seed solve")
        .expect("seed on the solution branch must converge");
    let from_prepared = ik::solve_from_with_prepared(&model, &prepared, &target, &target_j, &opts)
        .expect("prepared seed solve")
        .expect("prepared seed solve must converge");
    assert_eq!(from, from_prepared);
    assert!(from.pos_err_mm <= opts.pos_tol_mm);
    assert!(from.ori_err_deg <= opts.ori_tol_deg);

    let (residual_sol, residual) =
        ik::solve_from_with_residual(&model, &target, &target_j, &opts).expect("residual solve");
    let residual_sol = residual_sol.expect("converged residual solve must return solution");
    assert_eq!(residual_sol, from);
    assert!(residual.0.is_finite() && residual.1.is_finite());
    assert!(residual.0 <= opts.pos_tol_mm && residual.1 <= opts.ori_tol_deg);
}

#[test]
fn legacy_failure_semantics_and_non_rejected_finite_extremes_are_preserved() {
    let model = load_model();
    let first = PreparedModel::new(&model);
    let other = load_model();
    let opts = IkOptions::default();

    // Legitimately unreachable but finite target still reports Unreachable, not target error.
    let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    match ik::solve(&model, &far, &opts) {
        Err(IkError::Unreachable { best_pos_mm, .. }) => {
            assert!(best_pos_mm.is_finite() && best_pos_mm > 100.0)
        }
        other => panic!("far finite target must stay Unreachable, got {other:?}"),
    }

    // Prepared mismatch with a valid target still reports the original Kinematics message.
    let target = reachable_target(&model);
    match ik::solve_with_prepared(&other, &first, &target, &opts) {
        Err(IkError::Kinematics(msg)) => {
            assert!(msg.contains("PreparedModel") && msg.contains("model instance"));
        }
        other => panic!("mismatched prepared model must stay Kinematics, got {other:?}"),
    }

    // OutsideLimits semantics stay intact: reachable pose, impossible joint limits.
    let target_j = [0.0, 0.0, 0.0, 0.0, 0.0, 30.0];
    let target = forward(&model, &target_j).expect("FK").tcp_pose();
    let locked = IkOptions {
        limits: Some([
            [0.0, 0.0],
            [-90.0, 90.0],
            [-90.0, 90.0],
            [-90.0, 90.0],
            [-90.0, 90.0],
            [0.0, 0.0],
        ]),
        ..IkOptions::default()
    };
    match ik::solve(&model, &target, &locked) {
        Err(IkError::OutsideLimits { found }) => assert!(found > 0),
        other => panic!("impossible limits must stay OutsideLimits, got {other:?}"),
    }

    // Signed zero and very large finite targets must not be misclassified as non-finite.
    let signed_zero = Pose::new(-0.0, -0.0, -0.0, -0.0, -0.0, -0.0);
    if let Err(err) = ik::solve(&model, &signed_zero, &opts) {
        assert!(
            !is_non_finite_target_error(&err, "x"),
            "signed zero must not be rejected as non-finite: {err}"
        );
    }
    let huge_finite = Pose::new(1.0e300, 0.0, 0.0, 0.0, 0.0, 0.0);
    match ik::solve(&model, &huge_finite, &opts) {
        Err(IkError::Kinematics(msg)) => assert!(
            !msg.contains("non-finite target"),
            "finite 1e300 target must not be rejected by finiteness guard: {msg}"
        ),
        Err(IkError::Unreachable { .. }) | Err(IkError::NotConverged { .. }) => {}
        other => {
            panic!("finite huge target must keep normal failure/solution semantics, got {other:?}")
        }
    }
}
