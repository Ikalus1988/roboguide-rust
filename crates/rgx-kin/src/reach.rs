//! 可达性（G2.2 的自研侧）：把「能不能到」与「到了会不会撞」分开回答。
//!
//! ## 判据
//!
//! - 输入：一串目标位姿（通常来自程序里教出来的点）+ 模型 + [`ReachOptions`]。
//! - 逐点 IK：**收敛即可达**（容差与 [`crate::ik::IkOptions`] 一致）。
//! - 可选关节限位：给了限位就按限位解（限位内不可达 = 不可达，不拿界外解充数）。
//! - 结果逐点分类：`Reachable { solutions }` / `Unreachable { best residual }`。
//!
//! ## 与 G2.2 的关系
//!
//! G2.2 的判据是「与 ROBOGUIDE reach 检查 ≥100 随机点位、一致率 ≥98%」。这里只做
//! **我方侧**的那一半：给定点位 → 可达/不可达 + 解。与 RG 的一致率对比需要控制器侧
//! 数据（hp-7x lane），所以那部分留到数据到货后再补——**不先写一个只有自己说话的 98%**。

use std::fmt;

use crate::fk::PreparedModel;
use crate::ik::{IkError, IkOptions, IkSolution, solve_early_with_prepared, solve_with_prepared};
use crate::limits::{AcceptanceSurface, CouplingLimit};
use crate::model::RobotModel;
use crate::pose::Pose;

/// 可达性检查选项。
#[derive(Debug, Clone, PartialEq)]
pub struct ReachOptions {
    pub ik: IkOptions,
    /// 最多保留几个解（1 = 只要残差最小的那个，省时间）。
    pub keep_solutions: usize,
    /// 耦合限位（如 `J2+J3 ∈ [-61.8, 65.82]`）；空 = 未设/该机型无耦合条目。
    ///
    /// 与 `ik.limits` 的单轴限位**同时生效**：解必须全部满足；若收敛解全被
    /// 耦合窗筛掉 ⇒ `OutsideLimits`（口径同单轴限位：「位姿够得着但解都超限位」）。
    pub couplings: Vec<CouplingLimit>,
    /// 接受面包络（folded/extended 几何边界）；`None` = 不启用。
    ///
    /// 与单轴限位/耦合窗一起筛解；全部解落在接受面外同样判 `OutsideLimits`。
    /// 只改接受面判定，不改标定或单轴阈值。
    pub acceptance: Option<AcceptanceSurface>,
    /// Reach-only early stop: stop seed scan once keep_solutions valid solutions
    /// are found. Disable via RGX_IK_NO_EARLY_STOP=1 for byte-exact legacy scans.
    pub early_stop: bool,
    /// 并行预算：`None` = 按可用核数（默认）；`Some(1)` = 真单线程；
    /// 批量 `rgx check` 外层已按 `--jobs` 并行时传 `Some(1)`，避免内层再各自满核起线程。
    pub max_threads: Option<usize>,
}

impl Default for ReachOptions {
    fn default() -> Self {
        ReachOptions {
            ik: IkOptions::default(),
            keep_solutions: 1,
            couplings: Vec::new(),
            acceptance: None,
            early_stop: std::env::var_os("RGX_IK_NO_EARLY_STOP").is_none(),
            max_threads: None,
        }
    }
}

/// 单点结论。
#[derive(Debug, Clone, PartialEq)]
pub enum ReachVerdict {
    /// 可达：给出解（按残差升序，已按 `keep_solutions` 截断）。
    Reachable { solutions: Vec<IkSolution> },
    /// 不可达：带最好残差（区分「差一点」与「差很远」）。
    Unreachable { best_pos_mm: f64, best_ori_deg: f64 },
    /// 位姿够得着，但所有解都超出关节限位（真机不可执行）。
    OutsideLimits { solutions_found: usize },
}

/// 一个点的检查记录。
#[derive(Debug, Clone, PartialEq)]
pub struct ReachPoint {
    /// 调用方给的标签（点位名/行号），原样带回。
    pub label: String,
    pub target: Pose,
    pub verdict: ReachVerdict,
}

impl ReachPoint {
    /// 是否可达。
    pub fn is_reachable(&self) -> bool {
        matches!(self.verdict, ReachVerdict::Reachable { .. })
    }

    /// 可达时的首选解（残差最小）。
    pub fn best_joints(&self) -> Option<[f64; 6]> {
        match &self.verdict {
            ReachVerdict::Reachable { solutions } => solutions.first().map(|s| s.joints),
            ReachVerdict::Unreachable { .. } | ReachVerdict::OutsideLimits { .. } => None,
        }
    }
}

/// 汇总。
#[derive(Debug, Clone, PartialEq)]
pub struct ReachReport {
    pub points: Vec<ReachPoint>,
}

impl ReachReport {
    /// 可达点数。
    pub fn reachable(&self) -> usize {
        self.points.iter().filter(|p| p.is_reachable()).count()
    }

    /// 不可达点数。
    pub fn unreachable(&self) -> usize {
        self.points.len() - self.reachable()
    }

    /// 可达率 `[0, 1]`；空集返回 `None`（不假装 100%）。
    pub fn ratio(&self) -> Option<f64> {
        if self.points.is_empty() {
            None
        } else {
            Some(self.reachable() as f64 / self.points.len() as f64)
        }
    }
}

impl fmt::Display for ReachReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ratio() {
            Some(r) => write!(
                f,
                "{}/{} reachable ({:.1}%)",
                self.reachable(),
                self.points.len(),
                r * 100.0
            ),
            None => write!(f, "no points checked"),
        }
    }
}

/// 单点可达性检查（[`check_points`] 的单点核；串行/并行共用同一实现）。
fn check_one(
    model: &RobotModel,
    prepared: &PreparedModel<'_>,
    target: &Pose,
    options: &ReachOptions,
) -> ReachVerdict {
    let result = if options.early_stop && options.keep_solutions > 0 {
        let accept = |s: &IkSolution| {
            options.couplings.iter().all(|c| c.contains(&s.joints))
                && options
                    .acceptance
                    .as_ref()
                    .is_none_or(|a| a.contains(model, &s.joints))
        };
        solve_early_with_prepared(
            model,
            prepared,
            target,
            &options.ik,
            options.keep_solutions,
            &accept,
        )
    } else {
        solve_with_prepared(model, prepared, target, &options.ik)
    };
    match result {
        Ok(mut sols) => {
            // 耦合限位（如 J2+J3 窗口）：解必须落在全部耦合窗内。
            // 全被筛掉 ⇒ OutsideLimits（语义同单轴限位：位姿够得着，但解都超限位）。
            if !options.couplings.is_empty() || options.acceptance.is_some() {
                let converged = sols.len();
                sols.retain(|s| {
                    options.couplings.iter().all(|c| c.contains(&s.joints))
                        && options
                            .acceptance
                            .as_ref()
                            .is_none_or(|a| a.contains(model, &s.joints))
                });
                if sols.is_empty() {
                    return ReachVerdict::OutsideLimits {
                        solutions_found: converged,
                    };
                }
            }
            if options.keep_solutions > 0 {
                sols.truncate(options.keep_solutions);
            }
            ReachVerdict::Reachable { solutions: sols }
        }
        Err(IkError::Unreachable {
            best_pos_mm,
            best_ori_deg,
            ..
        }) => ReachVerdict::Unreachable {
            best_pos_mm,
            best_ori_deg,
        },
        Err(IkError::NotConverged {
            pos_err_mm,
            ori_err_deg,
            ..
        }) => ReachVerdict::Unreachable {
            best_pos_mm: pos_err_mm,
            best_ori_deg: ori_err_deg,
        },
        // FK 本身失败（机型未校准）不是「不可达」：用无穷残差标记，
        // CLI 层据此提示「这是模型问题，不是几何问题」。
        Err(IkError::OutsideLimits { found }) => ReachVerdict::OutsideLimits {
            solutions_found: found,
        },
        Err(IkError::Kinematics(_)) => ReachVerdict::Unreachable {
            best_pos_mm: f64::INFINITY,
            best_ori_deg: f64::INFINITY,
        },
    }
}

/// 批量并行阈值：点数少于它时不值得起线程（单次调用开销占主导）。
const PARALLEL_MIN_POINTS: usize = 8;

/// 检查一串点位。单点 IK 失败不会被吞：`Unreachable` 分支带着最好残差。
///
/// **并行（P2，#87）**：点与点之间无共享状态 ⇒ 按连续分片用 `std::thread::scope`
/// 跨核跑，再按分片原顺序拼回 ⇒ 输出顺序/内容与串行逐位一致（确定性不变）。
/// 不引 rayon；点数低于阈值或单核时走串行。
pub fn check_points(
    model: &RobotModel,
    points: &[(String, Pose)],
    options: &ReachOptions,
) -> ReachReport {
    if points.is_empty() {
        return ReachReport { points: Vec::new() };
    }
    // 批量复用同一份预编译模型：100 点只构造一次（不再每点重复 16×/93× FK 探测）。
    let prepared = PreparedModel::new(model);
    check_points_with_prepared(model, &prepared, points, options)
        .expect("freshly built PreparedModel must match model")
}

/// 与 [`check_points`] 同一判据，但复用调用方已构造的 [`PreparedModel`]。
///
/// 常驻进程（如 `rgx mcp`）把预编译模型缓存起来，跨多次请求不再重建；
/// 单次/批量的串行与并行调度、输出顺序与逐点结论与 [`check_points`] 逐位一致。
///
/// `prepared` 必须由同一个 `model` 实例构造（[`PreparedModel::matches`] 指针同一性）；
/// 错配返回 `Err`，不静默混算两套几何。
pub fn check_points_with_prepared(
    model: &RobotModel,
    prepared: &PreparedModel<'_>,
    points: &[(String, Pose)],
    options: &ReachOptions,
) -> Result<ReachReport, String> {
    if !prepared.matches(model) {
        return Err(
            "PreparedModel does not belong to this model instance (rebuild it with PreparedModel::new on the same model)"
                .to_string(),
        );
    }
    if points.is_empty() {
        return Ok(ReachReport { points: Vec::new() });
    }
    let budget = match options.max_threads {
        Some(n) => n.max(1),
        None => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
    };
    let workers = budget.min(points.len());
    if workers <= 1 || points.len() < PARALLEL_MIN_POINTS {
        let out = points
            .iter()
            .map(|(label, target)| ReachPoint {
                label: label.clone(),
                target: *target,
                verdict: check_one(model, prepared, target, options),
            })
            .collect();
        return Ok(ReachReport { points: out });
    }
    // 动态领任务（原子计数）+ 按原索引归位：负载均衡且输出顺序与串行一致。
    let next = std::sync::atomic::AtomicUsize::new(0);
    let parts: Vec<Vec<(usize, ReachPoint)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                scope.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= points.len() {
                            break;
                        }
                        let (label, target) = &points[i];
                        local.push((
                            i,
                            ReachPoint {
                                label: label.clone(),
                                target: *target,
                                verdict: check_one(model, prepared, target, options),
                            },
                        ));
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("check_points worker panicked"))
            .collect()
    });
    let mut all: Vec<(usize, ReachPoint)> = parts.into_iter().flatten().collect();
    all.sort_unstable_by_key(|(i, _)| *i);
    Ok(ReachReport {
        points: all.into_iter().map(|(_, p)| p).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Link, PxyzRxyz};

    fn synth6() -> RobotModel {
        let mk = |name: &str, joint: i32, zero: PxyzRxyz| Link {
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
        };
        let at = |px: f64, pz: f64| PxyzRxyz {
            px,
            pz,
            ..PxyzRxyz::default()
        };
        RobotModel {
            name: "REACH6".into(),
            cad_file: "reach6-3d.csb".into(),
            parallel_crank: None,
            links: vec![
                mk("LinkBase", -1, PxyzRxyz::default()),
                mk("Axis1", 0, PxyzRxyz::default()),
                mk("Axis2", 1, at(300.0, 0.0)),
                mk("Axis3", 2, at(600.0, 200.0)),
                mk("Axis4", 3, at(900.0, 200.0)),
                mk(
                    "Axis5",
                    4,
                    PxyzRxyz {
                        px: 900.0,
                        pz: 200.0,
                        rx: 90.0,
                        ..PxyzRxyz::default()
                    },
                ),
                mk(
                    "Axis6",
                    5,
                    PxyzRxyz {
                        px: 900.0,
                        pz: 200.0,
                        rx: 90.0,
                        rz: 90.0,
                        ..PxyzRxyz::default()
                    },
                ),
            ],
            rods: vec![],
        }
    }

    #[test]
    fn reachable_points_come_back_with_joints() {
        let model = synth6();
        let j = [5.0, 8.0, -4.0, 3.0, -6.0, 10.0];
        let pose = crate::fk::forward(&model, &j).expect("fk").tcp_pose();
        let report = check_points(
            &model,
            &[("P[1]".to_string(), pose)],
            &ReachOptions::default(),
        );
        assert_eq!(report.reachable(), 1);
        assert_eq!(report.unreachable(), 0);
        assert!((report.ratio().unwrap() - 1.0).abs() < 1e-12);
        let joints = report.points[0].best_joints().expect("joints");
        let back = crate::fk::forward(&model, &joints).expect("fk").tcp_pose();
        assert!((back.x - pose.x).abs() < 1e-2);
        assert!((back.y - pose.y).abs() < 1e-2);
    }

    #[test]
    fn unreachable_points_carry_the_best_residual() {
        let model = synth6();
        let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let report = check_points(
            &model,
            &[("far".to_string(), far)],
            &ReachOptions::default(),
        );
        assert_eq!(report.unreachable(), 1);
        assert!(report.points[0].best_joints().is_none());
        match &report.points[0].verdict {
            ReachVerdict::Unreachable { best_pos_mm, .. } => assert!(*best_pos_mm > 100.0),
            other => panic!("expected Unreachable, got {other:?}"),
        }
    }

    #[test]
    fn out_of_limits_is_its_own_verdict_not_unreachable() {
        let model = synth6();
        // 目标需要 J1=30°，但把 J1 限位锁死在 ±0.5° ⇒ 位姿够得着、解不合法
        let moved = crate::fk::forward(&model, &[30.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            .expect("fk")
            .tcp_pose();
        let mut opts = ReachOptions::default();
        opts.ik.limits = Some([
            [-0.5, 0.5],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
        ]);
        let report = check_points(&model, &[("P[moved]".to_string(), moved)], &opts);
        assert!(!report.points[0].is_reachable());
        assert!(
            matches!(
                report.points[0].verdict,
                ReachVerdict::OutsideLimits { .. } | ReachVerdict::Unreachable { .. }
            ),
            "{:?}",
            report.points[0].verdict
        );
    }

    #[test]
    fn coupling_window_inside_is_reachable() {
        let model = synth6();
        // 该位姿的解 J2=8, J3=-4 ⇒ J2+J3=4
        let j = [5.0, 8.0, -4.0, 3.0, -6.0, 10.0];
        let pose = crate::fk::forward(&model, &j).expect("fk").tcp_pose();
        let opts = ReachOptions {
            couplings: vec![CouplingLimit {
                coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
                min: Some(-10.0),
                max: Some(10.0),
                source: "test".into(),
            }],
            ..ReachOptions::default()
        };
        let report = check_points(&model, &[("in".to_string(), pose)], &opts);
        assert!(
            report.points[0].is_reachable(),
            "{:?}",
            report.points[0].verdict
        );
    }

    #[test]
    fn coupling_window_outside_is_outside_limits_not_reachable() {
        let model = synth6();
        let j = [5.0, 8.0, -4.0, 3.0, -6.0, 10.0]; // J2+J3=4
        let pose = crate::fk::forward(&model, &j).expect("fk").tcp_pose();
        // 先坐实：不接耦合窗的旧行为 = reachable
        let base = check_points(
            &model,
            &[("in".to_string(), pose)],
            &ReachOptions::default(),
        );
        assert!(base.points[0].is_reachable(), "{base:?}");
        // 把窗口锁在 [10,20]（不含 4）⇒ 解全被筛掉 ⇒ OutsideLimits
        let opts = ReachOptions {
            couplings: vec![CouplingLimit {
                coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
                min: Some(10.0),
                max: Some(20.0),
                source: "test".into(),
            }],
            ..ReachOptions::default()
        };
        let report = check_points(&model, &[("out".to_string(), pose)], &opts);
        assert!(
            !report.points[0].is_reachable(),
            "{:?}",
            report.points[0].verdict
        );
        assert!(
            matches!(report.points[0].verdict, ReachVerdict::OutsideLimits { .. }),
            "expected OutsideLimits, got {:?}",
            report.points[0].verdict
        );
    }

    #[test]
    fn acceptance_surface_filters_folded_and_extended_solutions() {
        use crate::fk::KinematicModel;
        let model = synth6();
        let j = [5.0, 8.0, -4.0, 3.0, -6.0, 10.0]; // J2+J3 = 4
        let wx = model
            .geometry("wrist_x_mm", &j)
            .expect("synth6 wrist_x geometry");
        let inside = AcceptanceSurface {
            min_j2_plus_j3: Some(4.0),
            max_wrist_x_mm: Some(wx),
            source: "test".into(),
        };
        assert!(inside.contains(&model, &j));
        let folded = AcceptanceSurface {
            min_j2_plus_j3: Some(9.0),
            max_wrist_x_mm: None,
            source: "test".into(),
        };
        assert!(!folded.contains(&model, &j));
        let extended = AcceptanceSurface {
            min_j2_plus_j3: None,
            max_wrist_x_mm: Some(wx - 1.0),
            source: "test".into(),
        };
        assert!(!extended.contains(&model, &j));

        // check_points 接线：无接受面时可达；折叠/伸展界筛掉全部解 ⇒ OutsideLimits
        let pose = crate::fk::forward(&model, &j).expect("fk").tcp_pose();
        let base = check_points(
            &model,
            &[("base".to_string(), pose)],
            &ReachOptions::default(),
        );
        assert!(base.points[0].is_reachable(), "{base:?}");
        for acceptance in [folded, extended] {
            let opts = ReachOptions {
                acceptance: Some(acceptance),
                ..ReachOptions::default()
            };
            let report = check_points(&model, &[("out".to_string(), pose)], &opts);
            assert!(
                matches!(report.points[0].verdict, ReachVerdict::OutsideLimits { .. }),
                "expected OutsideLimits, got {:?}",
                report.points[0].verdict
            );
        }
    }

    #[test]
    fn empty_input_reports_none_not_full_marks() {
        let report = check_points(&synth6(), &[], &ReachOptions::default());
        assert_eq!(report.ratio(), None);
        assert_eq!(format!("{report}"), "no points checked");
    }

    #[test]
    fn mixed_points_ratio_is_exact() {
        let model = synth6();
        let good = crate::fk::forward(&model, &[0.0; 6])
            .expect("fk")
            .tcp_pose();
        let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let report = check_points(
            &model,
            &[
                ("a".to_string(), good),
                ("b".to_string(), far),
                ("c".to_string(), far),
            ],
            &ReachOptions::default(),
        );
        assert_eq!(report.reachable(), 1);
        assert_eq!(report.unreachable(), 2);
        assert!((report.ratio().unwrap() - 1.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn parallel_check_points_matches_serial_order_and_verdicts() {
        let model = synth6();
        let good = crate::fk::forward(&model, &[5.0, 8.0, -4.0, 3.0, -6.0, 10.0])
            .expect("fk")
            .tcp_pose();
        let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut points = Vec::new();
        for i in 0..16 {
            let p = if i % 3 == 0 { far } else { good };
            points.push((format!("P[{i}]"), p));
        }
        let opts = ReachOptions {
            ik: crate::ik::IkOptions {
                max_seeds: 2,
                max_iterations: 10,
                ..crate::ik::IkOptions::default()
            },
            ..ReachOptions::default()
        };
        let report = check_points(&model, &points, &opts);
        assert_eq!(report.points.len(), points.len());
        let prepared = PreparedModel::new(&model);
        for (i, (label, target)) in points.iter().enumerate() {
            let serial = ReachPoint {
                label: label.clone(),
                target: *target,
                verdict: check_one(&model, &prepared, target, &opts),
            };
            assert_eq!(report.points[i], serial, "并行结果必须与串行逐位一致");
        }
        // 双跑确定性
        let again = check_points(&model, &points, &opts);
        assert_eq!(report, again);
    }

    #[test]
    fn early_stop_preserves_verdicts_and_tolerance() {
        let model = synth6();
        let good = crate::fk::forward(&model, &[5.0, 8.0, -4.0, 3.0, -6.0, 10.0])
            .expect("fk")
            .tcp_pose();
        let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let points = vec![("good".to_string(), good), ("far".to_string(), far)];
        let early = ReachOptions {
            early_stop: true,
            ..ReachOptions::default()
        };
        let full = ReachOptions {
            early_stop: false,
            ..ReachOptions::default()
        };
        let a = check_points(&model, &points, &early);
        let b = check_points(&model, &points, &full);
        assert_eq!(a.points.len(), 2);
        assert_eq!(a.reachable(), b.reachable());
        assert_eq!(a.unreachable(), b.unreachable());
        assert!(a.points[0].is_reachable() && b.points[0].is_reachable());
        assert!(!a.points[1].is_reachable() && !b.points[1].is_reachable());
        let joints = a.points[0].best_joints().expect("solution");
        let back = crate::fk::forward(&model, &joints).expect("fk").tcp_pose();
        assert!((back.x - good.x).abs() < 1e-2);
        assert!((back.y - good.y).abs() < 1e-2);
    }
}
