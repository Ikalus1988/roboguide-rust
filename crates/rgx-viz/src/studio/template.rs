//! 三套零依赖教学场景（内置合成模型 + 内置轨迹 + 内置障碍/限位）。
//!
//! 为什么「零依赖」：不读外部 `.def`/`.ls`、不起 `rgx` 子进程、不碰实机。模型用
//! 编译期内嵌的合成 6 轴 def，几何用占位网格，轨迹用内置关节段，判定只用
//! `rgx-kin` 的 FK 与 `rgx-geom` 的干涉检查。
//!
//! 三态口径（红/黄/绿，**黄灯永不冒充 PASS**）：
//! - `Pass`（绿）：限位内 + 无障碍碰撞 = 正常搬运教学场景；
//! - `Fail`（红）：轨迹穿过障碍盒 = 碰障碍教学场景；
//! - `Warn`（黄 · WARN+FAIL）：关节超出教学限位 = 越界教学场景（黄灯预警且不算通过）。

use rgx_geom::{Bvh, Interference, PlacedMesh, Transform, TriMesh, interference};
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::traj::{Move, Segment, Speed, Termination};

use super::model::{StudioModel, placeholder_links};
use super::traj::Traj;

/// 编译期内嵌的合成 6 轴 def（不依赖运行时文件；非厂商数据）。
pub const TUTORIAL_DEF: &str = include_str!("../../../../tests/fixtures/synth6-3d.def");

/// 教学场景标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeachingTemplateId {
    /// 正常搬运（绿 · PASS）
    SafeHandling,
    /// 碰障碍（红 · FAIL）
    ObstacleCollision,
    /// 越界（黄 · WARN+FAIL，不算 PASS）
    OutOfLimits,
}

impl TeachingTemplateId {
    pub const ALL: [TeachingTemplateId; 3] = [
        TeachingTemplateId::SafeHandling,
        TeachingTemplateId::ObstacleCollision,
        TeachingTemplateId::OutOfLimits,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::SafeHandling => "safe_handling",
            Self::ObstacleCollision => "obstacle_collision",
            Self::OutOfLimits => "out_of_limits",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::SafeHandling => "正常搬运",
            Self::ObstacleCollision => "碰障碍",
            Self::OutOfLimits => "越界",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::SafeHandling => "关节在限位内、路径避开障碍物 ⇒ 绿灯 PASS",
            Self::ObstacleCollision => "路径穿过教学障碍盒 ⇒ 红灯 FAIL",
            Self::OutOfLimits => "教学限位收紧后路径越界 ⇒ 黄灯 WARN+FAIL（不算 PASS）",
        }
    }

    pub fn description(self) -> String {
        match self {
            Self::SafeHandling => {
                "正常搬运：内置合成 6 轴模型 + 限位内关节段 + 远离路径的障碍盒。".to_string()
            }
            Self::ObstacleCollision => {
                "碰障碍：同一路径上放入教学障碍盒，采样 TCP 与障碍发生干涉。".to_string()
            }
            Self::OutOfLimits => {
                "越界：J1 教学限位设为 ±20°，路径中 J1 到 25° ⇒ 黄灯预警且不算通过。".to_string()
            }
        }
    }
}

/// 教学场景三态（红/黄/绿）；`Warn` 是黄灯且**不等于 PASS**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateVerdict {
    Pass,
    Warn,
    Fail,
}

impl TemplateVerdict {
    pub fn raw(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Warn => "WARN+FAIL",
            Self::Fail => "FAIL",
        }
    }

    /// 颜色 + 状态文案（黄灯显式写「不算 PASS」）。
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "绿 · PASS",
            Self::Warn => "黄 · WARN+FAIL（越界，不算 PASS）",
            Self::Fail => "红 · FAIL",
        }
    }

    /// 只有绿灯 PASS 算通过；黄灯 WARN/INCOMPLETE 绝不冒充 PASS。
    pub fn is_pass(self) -> bool {
        matches!(self, Self::Pass)
    }
}

/// 场景内单项检查结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateCheck {
    pub key: &'static str,
    pub name: &'static str,
    pub status: &'static str,
    pub detail: String,
}

impl TemplateCheck {
    pub fn passed(&self) -> bool {
        self.status == "PASS"
    }
}

/// 一次教学场景的判定报告（无头可断言，UI 只着色展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateReport {
    pub id: TeachingTemplateId,
    pub title: &'static str,
    pub verdict: TemplateVerdict,
    pub checks: Vec<TemplateCheck>,
    pub samples: usize,
    pub notes: Vec<String>,
}

impl TemplateReport {
    pub fn summary_line(&self) -> String {
        format!(
            "{} · {} — {}",
            self.title,
            self.verdict.label(),
            self.id.summary()
        )
    }
}

/// 构造内置合成模型（编译期内嵌 def + 占位几何；`def_path=None` 表明不走 CLI）。
pub fn builtin_model() -> Result<StudioModel, String> {
    let model = parse_robot_def(TUTORIAL_DEF).map_err(|e| format!("内置合成 def 解析失败：{e}"))?;
    if model.joint_count() != 6 {
        return Err(format!(
            "内置教学模型应为 6 轴，实得 {}",
            model.joint_count()
        ));
    }
    let links = placeholder_links(&model);
    Ok(StudioModel {
        model,
        def_path: None,
        links,
        notes: vec![
            "教学场景使用编译期内嵌合成模型（非厂商 CAD；零外部文件/rgx 依赖）".to_string(),
        ],
    })
}

fn safe_moves() -> Vec<Move> {
    let j = |from: [f64; 6], to: [f64; 6], secs: f64| Move {
        segment: Segment::Joint { from, to },
        speed: Speed::Seconds(secs),
        termination: Termination::Fine,
    };
    vec![
        j([0.0; 6], [25.0, 15.0, -10.0, 0.0, 30.0, 0.0], 1.0),
        j(
            [25.0, 15.0, -10.0, 0.0, 30.0, 0.0],
            [25.0, 15.0, -10.0, 60.0, 30.0, 0.0],
            1.0,
        ),
        j(
            [25.0, 15.0, -10.0, 60.0, 30.0, 0.0],
            [-15.0, 10.0, 0.0, -45.0, 20.0, 30.0],
            1.0,
        ),
    ]
}

pub(crate) fn template_traj(id: TeachingTemplateId, model: &RobotModel) -> Result<Traj, String> {
    Traj::from_moves(
        Some(model),
        &safe_moves(),
        0.05,
        format!("<教学场景：{}>", id.title()),
    )
    .map_err(|e| format!("教学场景轨迹采样失败：{e}"))
}

fn limits_for(id: TeachingTemplateId) -> [[f64; 2]; 6] {
    match id {
        TeachingTemplateId::OutOfLimits => [
            [-20.0, 20.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
            [-180.0, 180.0],
        ],
        _ => [[-180.0, 180.0]; 6],
    }
}

/// 教学场景障碍盒半径（mm）。
pub(crate) const TEMPLATE_OBSTACLE_HALF_MM: f64 = 40.0;

/// 教学场景内置障碍盒中心（与 `evaluate_template` 判定用的是同一个几何）。
///
/// 碰障碍场景把障碍盒放在轨迹中点 TCP；其余场景放在远处以确保轨迹避开。
pub(crate) fn template_obstacle_center(id: TeachingTemplateId, traj: &Traj) -> [f64; 3] {
    match id {
        TeachingTemplateId::SafeHandling | TeachingTemplateId::OutOfLimits => {
            [2500.0, 2500.0, 1500.0]
        }
        TeachingTemplateId::ObstacleCollision => {
            let mid = &traj.points[traj.points.len() / 2];
            mid.tcp.unwrap_or([0.0, 0.0, 0.0])
        }
    }
}

fn box_mesh(center: [f64; 3], half: f64) -> Result<TriMesh, String> {
    let (x0, x1) = (center[0] - half, center[0] + half);
    let (y0, y1) = (center[1] - half, center[1] + half);
    let (z0, z1) = (center[2] - half, center[2] + half);
    let verts = vec![
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    let tris = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    TriMesh::new(verts, tris).map_err(|e| format!("障碍盒网格非法：{e}"))
}

fn tcp_marker(radius: f64) -> Result<TriMesh, String> {
    let r = radius;
    let verts = vec![
        [r, 0.0, 0.0],
        [-r, 0.0, 0.0],
        [0.0, r, 0.0],
        [0.0, -r, 0.0],
        [0.0, 0.0, r],
        [0.0, 0.0, -r],
    ];
    let tris = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    TriMesh::new(verts, tris).map_err(|e| format!("TCP 标记网格非法：{e}"))
}

/// 运行一套教学场景并给出可断言的三态报告（不依赖外部文件/子进程）。
pub fn evaluate_template(id: TeachingTemplateId) -> Result<TemplateReport, String> {
    let model = builtin_model()?;
    let traj = template_traj(id, &model.model)?;
    let limits = limits_for(id);

    // 1) 限位检查（逐采样、逐轴）
    let mut violations = 0usize;
    let mut max_excess = 0.0f64;
    let mut first_detail: Option<String> = None;
    for (si, p) in traj.points.iter().enumerate() {
        let Some(j) = p.joints else { continue };
        for axis in 0..6 {
            let [lo, hi] = limits[axis];
            let excess = if j[axis] < lo {
                lo - j[axis]
            } else if j[axis] > hi {
                j[axis] - hi
            } else {
                0.0
            };
            if excess > 0.0 {
                violations += 1;
                max_excess = max_excess.max(excess);
                if first_detail.is_none() {
                    first_detail = Some(format!(
                        "采样 #{si}（t={:.2}s）J{}={:.1}° 超出 [{lo:.1}, {hi:.1}]°",
                        p.t_s,
                        axis + 1,
                        j[axis]
                    ));
                }
            }
        }
    }
    let limit_check = if violations == 0 {
        TemplateCheck {
            key: "limits",
            name: "关节限位",
            status: "PASS",
            detail: format!("{} 个采样全部在限位内", traj.points.len()),
        }
    } else {
        TemplateCheck {
            key: "limits",
            name: "关节限位",
            status: "FAIL",
            detail: format!(
                "{violations} 个轴次越界（最大超限 {max_excess:.1}°）：{}",
                first_detail.unwrap_or_default()
            ),
        }
    };

    // 2) 刀尖（TCP）障碍碰撞检查
    let obstacle_center = template_obstacle_center(id, &traj);
    let obstacle = box_mesh(obstacle_center, TEMPLATE_OBSTACLE_HALF_MM)?;
    let obstacle_bvh = Bvh::build(&obstacle);
    let marker = tcp_marker(20.0)?;
    let marker_bvh = Bvh::build(&marker);
    let mut collision_hits = 0usize;
    let mut first_hit: Option<String> = None;
    for (si, p) in traj.points.iter().enumerate() {
        let Some(tcp) = p.tcp else { continue };
        let transform =
            Transform::from_translation(tcp).map_err(|e| format!("TCP 平移变换非法：{e}"))?;
        let placed_marker = PlacedMesh::new(&marker, &marker_bvh, transform);
        let placed_obstacle = PlacedMesh::new(&obstacle, &obstacle_bvh, Transform::identity());
        let hit = matches!(
            interference(&placed_marker, &placed_obstacle, 0.0)
                .map_err(|e| format!("障碍干涉判定失败：{e}"))?,
            Interference::Surface(_) | Interference::Containment { .. }
        );
        if hit {
            collision_hits += 1;
            if first_hit.is_none() {
                first_hit = Some(format!("采样 #{si}（t={:.2}s）TCP={:?}", p.t_s, tcp));
            }
        }
    }
    let collision_check = if collision_hits == 0 {
        TemplateCheck {
            key: "obstacle_collision",
            name: "刀尖障碍碰撞",
            status: "PASS",
            detail: format!(
                "{} 个 TCP 采样均未碰障碍盒（中心 {:?}，±40mm）",
                traj.points.len(),
                obstacle_center
            ),
        }
    } else {
        TemplateCheck {
            key: "obstacle_collision",
            name: "刀尖障碍碰撞",
            status: "FAIL",
            detail: format!(
                "{collision_hits} 个采样与障碍盒干涉；首次：{}",
                first_hit.unwrap_or_default()
            ),
        }
    };

    let failed = !limit_check.passed() || !collision_check.passed();
    let verdict = if !failed {
        TemplateVerdict::Pass
    } else {
        match id {
            TeachingTemplateId::OutOfLimits => TemplateVerdict::Warn,
            _ => TemplateVerdict::Fail,
        }
    };

    let mut notes = vec![
        "零依赖教学场景：编译期内嵌合成模型/轨迹/障碍盒/限位，不起 rgx 子进程".to_string(),
        format!(
            "判定口径：限位={}，障碍碰撞={}",
            limit_check.status, collision_check.status
        ),
    ];
    if verdict == TemplateVerdict::Warn {
        notes.push("黄灯 WARN+FAIL：越界不是 PASS，也不算通过".to_string());
    }
    Ok(TemplateReport {
        id,
        title: id.title(),
        verdict,
        checks: vec![limit_check, collision_check],
        samples: traj.points.len(),
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_templates_cover_green_red_yellow_states() {
        let safe = evaluate_template(TeachingTemplateId::SafeHandling).expect("safe");
        assert_eq!(safe.verdict, TemplateVerdict::Pass);
        assert!(safe.verdict.is_pass());
        assert!(safe.verdict.label().starts_with("绿"));
        assert!(safe.checks.iter().all(|c| c.passed()), "{:?}", safe.checks);
        assert!(safe.samples > 20);

        let obstacle = evaluate_template(TeachingTemplateId::ObstacleCollision).expect("obstacle");
        assert_eq!(obstacle.verdict, TemplateVerdict::Fail);
        assert!(!obstacle.verdict.is_pass());
        assert!(obstacle.verdict.label().starts_with("红"));
        assert!(
            obstacle
                .checks
                .iter()
                .any(|c| c.key == "obstacle_collision" && !c.passed())
        );
        assert!(
            obstacle
                .checks
                .iter()
                .any(|c| c.key == "limits" && c.passed())
        );

        let out = evaluate_template(TeachingTemplateId::OutOfLimits).expect("out");
        assert_eq!(out.verdict, TemplateVerdict::Warn);
        assert!(!out.verdict.is_pass(), "黄灯 WARN 绝不冒充 PASS");
        assert!(out.verdict.label().starts_with("黄"));
        assert!(out.verdict.label().contains("WARN"));
        assert!(out.verdict.label().contains("不算 PASS"));
        assert!(out.checks.iter().any(|c| c.key == "limits" && !c.passed()));
        assert!(
            out.checks
                .iter()
                .any(|c| c.key == "obstacle_collision" && c.passed())
        );
    }

    #[test]
    fn builtin_model_is_embedded_and_zero_dependency() {
        let m = builtin_model().expect("builtin synth def");
        assert_eq!(m.model.joint_count(), 6);
        assert!(m.def_path.is_none(), "教学模型不依赖外部 .def 路径");
        assert!(m.links.len() == m.model.links.len());
        assert!(!TUTORIAL_DEF.is_empty());
    }
}
