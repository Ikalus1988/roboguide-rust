//! 快 IK 实时检查的输入边界契约：坏 options / current_joints / limits 必须返回
//! 可读 `Err`，不得静默修正（.max(1)）或让 NaN 阈值把奇异/构型提醒静默关掉。
//! 合法默认与边界值保持既有 verdict 语义。

use rgx_kin::fk::{PreparedModel, forward};
use rgx_kin::model::RobotModel;
use rgx_kin::pose::Pose;
use rgx_viz::studio::{
    CollisionState, LiveIkOptions, LiveIkReport, LiveIkVerdict, LivePreparedModel, ObstacleModel,
    evaluate_live_ik, evaluate_live_ik_with_prepared,
};

const CUR: [f64; 6] = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
const SOLVED: [f64; 6] = [36.0, 18.5, -20.0, 2.0, 42.0, 1.0];

fn synth_model() -> RobotModel {
    let p =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth6-3d.def");
    let text = std::fs::read_to_string(&p).expect("读 synth def");
    rgx_kin::model::parse_robot_def(&text).expect("解析 synth def")
}

struct Fixture {
    model: RobotModel,
    live: LivePreparedModel,
    target: Pose,
    far: ObstacleModel,
}

impl Fixture {
    fn new() -> Self {
        let model = synth_model();
        let target = forward(&model, &SOLVED).expect("fk").tcp_pose();
        let far = ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 40.0).expect("far box");
        let live = LivePreparedModel::new(&model);
        Self {
            model,
            live,
            target,
            far,
        }
    }

    fn eval(
        &self,
        obstacle: Option<&ObstacleModel>,
        target: &Pose,
        current_joints: [f64; 6],
        options: &LiveIkOptions,
    ) -> (Result<LiveIkReport, String>, Result<LiveIkReport, String>) {
        let a = evaluate_live_ik(&self.model, obstacle, target, current_joints, options);
        let obstacles: &[ObstacleModel] = match obstacle {
            Some(ob) => std::slice::from_ref(ob),
            None => &[],
        };
        let b = evaluate_live_ik_with_prepared(
            self.live.model(),
            self.live.prepared(),
            obstacles,
            target,
            current_joints,
            options,
        );
        (a, b)
    }

    fn eval_with_far(
        &self,
        options: &LiveIkOptions,
    ) -> (Result<LiveIkReport, String>, Result<LiveIkReport, String>) {
        self.eval(Some(&self.far), &self.target, CUR, options)
    }

    fn assert_both_ok(&self, options: &LiveIkOptions) -> LiveIkReport {
        let (a, b) = self.eval_with_far(options);
        let ra = a.expect("evaluate_live_ik 应返回 Ok");
        let rb = b.expect("evaluate_live_ik_with_prepared 应返回 Ok");
        assert_eq!(ra.verdict, rb.verdict, "两入口 verdict 必须一致");
        assert_eq!(ra.collision, rb.collision, "两入口 collision 必须一致");
        ra
    }

    fn assert_both_err_contains(
        &self,
        options: &LiveIkOptions,
        current_joints: [f64; 6],
        needle: &str,
    ) -> (String, String) {
        let (a, b) = self.eval(Some(&self.far), &self.target, current_joints, options);
        let ea = match a {
            Ok(r) => panic!("evaluate_live_ik 不应返回 Ok（got {:?}）", r.verdict),
            Err(e) => e,
        };
        let eb = match b {
            Ok(r) => panic!(
                "evaluate_live_ik_with_prepared 不应返回 Ok（got {:?}）",
                r.verdict
            ),
            Err(e) => e,
        };
        assert!(
            ea.contains(needle),
            "evaluate_live_ik 错误信息应含 {needle:?}，实际: {ea}"
        );
        assert!(
            eb.contains(needle),
            "evaluate_live_ik_with_prepared 错误信息应含 {needle:?}，实际: {eb}"
        );
        (ea, eb)
    }
}

#[test]
fn positive_controls_preserve_default_semantics() {
    let fx = Fixture::new();

    // 默认 options + 远障碍 → Pass / Clear，两入口一致。
    let pass = fx.assert_both_ok(&LiveIkOptions::default());
    assert_eq!(pass.verdict, LiveIkVerdict::Pass);
    assert_eq!(pass.collision, CollisionState::Clear);
    assert!(pass.is_pass());

    // 直接 PreparedModel::new 路径同样合法。
    let prepared = PreparedModel::new(&fx.model);
    let direct = evaluate_live_ik_with_prepared(
        &fx.model,
        &prepared,
        std::slice::from_ref(&fx.far),
        &fx.target,
        CUR,
        &LiveIkOptions::default(),
    )
    .expect("PreparedModel::new 路径合法");
    assert_eq!(direct.verdict, LiveIkVerdict::Pass);

    // 缺障碍 → Incomplete，绝不冒充 PASS。
    let (a, b) = fx.eval(None, &fx.target, CUR, &LiveIkOptions::default());
    let ia = a.expect("缺障碍报告");
    let ib = b.expect("缺障碍报告");
    assert_eq!(ia.verdict, LiveIkVerdict::Incomplete);
    assert_eq!(ib.verdict, LiveIkVerdict::Incomplete);
    assert_eq!(ia.collision, CollisionState::MissingModel);
    assert!(!ia.is_pass());
    assert!(!ib.is_pass());

    // 目标处障碍 → Fail / Hit。
    let at = ObstacleModel::box_at([fx.target.x, fx.target.y, fx.target.z], 40.0).expect("at box");
    let (a, b) = fx.eval(Some(&at), &fx.target, CUR, &LiveIkOptions::default());
    let ha = a.expect("命中报告");
    let hb = b.expect("命中报告");
    assert_eq!(ha.verdict, LiveIkVerdict::Fail);
    assert_eq!(hb.verdict, LiveIkVerdict::Fail);
    assert_eq!(ha.collision, CollisionState::Hit);
    assert_eq!(hb.collision, CollisionState::Hit);
    assert!(!ha.is_pass());

    // 构型阈值 0.0001 → Warn / config_changed。
    let opts = LiveIkOptions {
        config_change_deg: 0.0001,
        ..LiveIkOptions::default()
    };
    let warn = fx.assert_both_ok(&opts);
    assert_eq!(warn.verdict, LiveIkVerdict::Warn);
    assert!(warn.config_changed);
    assert!(!warn.is_pass());

    // 球壳外预拒仍为 Fail 报告（不是 Err）。
    let far_pose = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let (a, b) = fx.eval(Some(&fx.far), &far_pose, CUR, &LiveIkOptions::default());
    for r in [a.expect("shell report"), b.expect("shell report")] {
        assert_eq!(r.verdict, LiveIkVerdict::Fail);
        assert!(r.outside_shell);
        assert!(r.joints.is_none());
        assert!(r.summary_line().contains("球壳外"));
    }
}

#[test]
fn boundary_valid_options_are_accepted() {
    let fx = Fixture::new();
    let cases = [
        LiveIkOptions {
            singular_tol_deg: 0.0,
            ..LiveIkOptions::default()
        },
        LiveIkOptions {
            config_change_deg: 0.0,
            ..LiveIkOptions::default()
        },
        LiveIkOptions {
            max_seeds: 1,
            ..LiveIkOptions::default()
        },
        LiveIkOptions {
            limits: Some([[-180.0, 180.0]; 6]),
            ..LiveIkOptions::default()
        },
        LiveIkOptions {
            limits: Some([[0.0, 0.0]; 6]),
            ..LiveIkOptions::default()
        },
        LiveIkOptions {
            limits: Some([[-180.0, 180.0]; 6]),
            singular_tol_deg: 0.0,
            config_change_deg: 0.0,
            max_seeds: 1,
        },
    ];
    for opts in &cases {
        let rep = fx.assert_both_ok(opts);
        assert!(
            matches!(
                rep.verdict,
                LiveIkVerdict::Pass | LiveIkVerdict::Warn | LiveIkVerdict::Fail
            ),
            "合法边界 options 只应产出报告，实际 {:?}",
            rep.verdict
        );
    }
    // singular_tol_deg=0 且无奇异：默认附近解仍 Pass。合法 limits 全范围也 Pass。
    let full_limits = LiveIkOptions {
        limits: Some([[-180.0, 180.0]; 6]),
        ..LiveIkOptions::default()
    };
    let rep = fx.assert_both_ok(&full_limits);
    assert_eq!(rep.verdict, LiveIkVerdict::Pass);
    assert!(rep.is_pass());
}

#[test]
fn bad_singular_tol_is_rejected_by_both_entries() {
    let fx = Fixture::new();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.5] {
        let opts = LiveIkOptions {
            singular_tol_deg: bad,
            ..LiveIkOptions::default()
        };
        fx.assert_both_err_contains(&opts, CUR, "singular_tol_deg");
    }
}

#[test]
fn bad_config_change_is_rejected_by_both_entries() {
    let fx = Fixture::new();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.0001] {
        let opts = LiveIkOptions {
            config_change_deg: bad,
            ..LiveIkOptions::default()
        };
        fx.assert_both_err_contains(&opts, CUR, "config_change_deg");
    }
}

#[test]
fn zero_max_seeds_is_rejected_not_silently_clamped() {
    let fx = Fixture::new();
    let opts = LiveIkOptions {
        max_seeds: 0,
        ..LiveIkOptions::default()
    };
    let (ea, eb) = fx.assert_both_err_contains(&opts, CUR, "max_seeds");
    assert!(!ea.is_empty() && !eb.is_empty());
}

#[test]
fn bad_limits_are_rejected_with_axis_and_value() {
    let fx = Fixture::new();
    let bad_ranges: [([f64; 2], &str); 7] = [
        ([f64::NAN, 10.0], "lo=NaN"),
        ([0.0, f64::INFINITY], "hi=inf"),
        ([f64::NEG_INFINITY, 0.0], "lo=-inf"),
        ([0.0, f64::NAN], "hi=NaN"),
        ([f64::INFINITY, 10.0], "lo=inf"),
        ([0.0, f64::NEG_INFINITY], "hi=-inf"),
        ([10.0, -10.0], "lo=10"),
    ];
    for (r, expected_fragment) in bad_ranges {
        let mut limits = [[-180.0, 180.0]; 6];
        limits[2] = r; // 第 3 轴
        let opts = LiveIkOptions {
            limits: Some(limits),
            ..LiveIkOptions::default()
        };
        let (ea, eb) = fx.assert_both_err_contains(&opts, CUR, "limits");
        for e in [&ea, &eb] {
            assert!(e.contains("第 3 轴"), "错误信息应含轴号: {e}");
            assert!(
                e.contains(expected_fragment)
                    || (expected_fragment == "hi=NaN" && e.contains("NaN")),
                "错误信息应含坏值 {expected_fragment}: {e}"
            );
        }
    }
}

#[test]
fn bad_current_joints_are_rejected_for_every_axis() {
    let fx = Fixture::new();
    for axis in 0..6 {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut cur = CUR;
            cur[axis] = bad;
            let (ea, eb) =
                fx.assert_both_err_contains(&LiveIkOptions::default(), cur, "current_joints");
            for e in [&ea, &eb] {
                assert!(
                    e.contains(&format!("第 {} 轴", axis + 1)),
                    "错误信息应含坏轴号: {e}"
                );
            }
        }
    }
}

#[test]
fn bad_target_still_rejected_with_existing_error() {
    let fx = Fixture::new();
    let bad_target = Pose::new(f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0);
    let (a, b) = fx.eval(Some(&fx.far), &bad_target, CUR, &LiveIkOptions::default());
    for r in [a, b] {
        let e = match r {
            Ok(rep) => panic!("坏 target 不应返回 Ok（{:?}）", rep.verdict),
            Err(e) => e,
        };
        assert!(e.contains("目标位姿"), "现有 target 错误语义保持: {e}");
    }
}
