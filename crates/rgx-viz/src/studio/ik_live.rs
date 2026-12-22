//! 实时快 IK 反馈：把 #94 的快核（`PreparedModel` + `ik::solve_early` + 球壳预拒）
//! 接到 Studio 的 TCP 拖动上。
//!
//! ## 口径
//!
//! - **外接球预拒**：目标 `|TCP| > PreparedModel::outer_radius_mm() + pos_tol_mm` 时
//!   不做任何迭代，直接红 FAIL（Release 单次 ≤1ms）。
//! - **就近选支**：把当前关节角放进 `IkOptions::extra_seeds` 首位，`solve_early`
//!   拿到首个合法解即停；多解机不会随机甩到另一支。若解与当前关节角的最大单轴
//!   变化 > `config_change_deg`，标黄 WARN 提醒构型可能变了；落在奇异面附近
//!   （`ik::classify_singular_faces_for`）同样标黄。
//! - **碰撞**：给 `ObstacleModel` 的三角网格与 TCP 标记球（半径 20mm）做
//!   `rgx_geom::interference`（与教学场景同一碰撞内核）。没有障碍模型时
//!   **绝不冒充 PASS**：黄灯 INCOMPLETE，`is_pass() == false`。
//! - **红/黄/绿**：`Pass`（绿）只给「可达 + 无障碍碰撞 + 不在奇异/构型变化」；
//!   `Warn` / `Incomplete` 是黄灯且不算通过；`Fail` 是红。

use std::time::Instant;

use rgx_geom::{Bvh, Interference, PlacedMesh, Transform, TriMesh, interference};
use rgx_kin::fk::{KinematicModel, PreparedModel};
use rgx_kin::ik::{self, IkError, IkOptions};
use rgx_kin::model::RobotModel;
use rgx_kin::pose::{self, Pose};

/// 实时反馈选项。
#[derive(Debug, Clone, PartialEq)]
pub struct LiveIkOptions {
    /// 关节限位（度）；`None` = 不限（解已归一到 (-180,180]）。
    pub limits: Option<[[f64; 2]; 6]>,
    /// 奇异面判定阈值（度）。落在这些面附近标黄提醒。
    pub singular_tol_deg: f64,
    /// 当前关节角到解的最大单轴变化超过它 ⇒ 构型变化提醒（黄）。
    pub config_change_deg: f64,
    /// 最多尝试的种子数（至少 1；当前关节角种子永远排在最前）。
    pub max_seeds: usize,
}

impl Default for LiveIkOptions {
    fn default() -> Self {
        Self {
            limits: None,
            singular_tol_deg: 5.0,
            config_change_deg: 90.0,
            max_seeds: 76,
        }
    }
}

/// 实时反馈结论（红/黄/绿；黄灯绝不冒充 PASS）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveIkVerdict {
    /// 绿 · PASS：可达、无障碍碰撞、不在奇异面附近且未发生构型变化。
    Pass,
    /// 黄 · WARN：可达但构型变化大或靠近奇异面（不算 PASS）。
    Warn,
    /// 黄 · INCOMPLETE：缺障碍模型，碰撞未查（不算 PASS）。
    Incomplete,
    /// 红 · FAIL：不可达 / 球壳外 / 障碍碰撞 / 判定失败。
    Fail,
}

impl LiveIkVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "绿 · PASS",
            Self::Warn => "黄 · WARN（构型变化/近奇异，不算 PASS）",
            Self::Incomplete => "黄 · INCOMPLETE（缺障碍模型，碰撞未查，不等于 PASS）",
            Self::Fail => "红 · FAIL",
        }
    }

    /// 只有真正的绿灯 PASS 才算通过；黄灯 WARN/INCOMPLETE 绝不冒充 PASS。
    pub fn is_pass(self) -> bool {
        matches!(self, Self::Pass)
    }
}

/// TCP 与障碍模型的碰撞检查状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollisionState {
    /// 障碍模型已提供且未碰撞。
    Clear,
    /// 障碍模型已提供且 TCP 标记与障碍干涉。
    Hit,
    /// 没提供障碍模型，碰撞没查（黄灯 INCOMPLETE 的来源）。
    MissingModel,
    /// 可达性已失败/球壳外预拒，碰撞没查。
    NotChecked,
    /// 障碍干涉判定报错（红）。
    Error(String),
}

impl CollisionState {
    /// 是否「障碍模型存在且碰撞检查通过」。
    pub fn is_clear(&self) -> bool {
        matches!(self, Self::Clear)
    }
}

/// 障碍模型：一个三角网格 + BVH + TCP 标记网格（半径 20mm）。
///
/// 克隆只是为了放进 `Studio` 状态；BVH 与网格一起克隆。
/// `Studio` 持有 `Vec<ObstacleModel>`（多障碍）；单个模型仍是不可变的 BVH 包装。
#[derive(Debug, Clone)]
pub struct ObstacleModel {
    label: String,
    mesh: TriMesh,
    bvh: Bvh,
    marker: TriMesh,
    marker_bvh: Bvh,
}

impl ObstacleModel {
    /// TCP 标记球半径（mm）：与教学场景 `tcp_marker(20.0)` 同口径。
    pub const TCP_MARKER_RADIUS_MM: f64 = 20.0;

    /// 用任意三角网格建障碍模型。
    pub fn from_mesh(label: impl Into<String>, mesh: TriMesh) -> Result<Self, String> {
        let bvh = Bvh::build(&mesh);
        let marker = tcp_marker(Self::TCP_MARKER_RADIUS_MM)?;
        let marker_bvh = Bvh::build(&marker);
        Ok(Self {
            label: label.into(),
            mesh,
            bvh,
            marker,
            marker_bvh,
        })
    }

    /// 轴对齐立方体障碍（中心 + 半边长 mm）。
    pub fn box_at(center: [f64; 3], half_mm: f64) -> Result<Self, String> {
        if !center.iter().all(|v| v.is_finite()) {
            return Err(format!("障碍盒中心必须是有限值：{center:?}"));
        }
        if !half_mm.is_finite() || half_mm <= 0.0 {
            return Err(format!("障碍盒半边长必须 > 0 且有限，实得 {half_mm}"));
        }
        let mesh = box_mesh(center, half_mm)?;
        Self::from_mesh(format!("box@{center:?}±{half_mm}mm"), mesh)
    }

    /// 轴对齐圆柱体障碍（中心 + 半径 + 高度 mm，轴向沿 Z）。
    ///
    /// 与盒体一样生成标准封闭三角网格（24 段侧面 + 上下盖）再走现有 `rgx-geom`
    /// BVH/干涉判定；不做对方那种 40mm 采样球近似。
    pub fn cylinder_at(center: [f64; 3], radius_mm: f64, height_mm: f64) -> Result<Self, String> {
        if !center.iter().all(|v| v.is_finite()) {
            return Err(format!("障碍圆柱中心必须是有限值：{center:?}"));
        }
        if !radius_mm.is_finite() || radius_mm <= 0.0 {
            return Err(format!("障碍圆柱半径必须 > 0 且有限，实得 {radius_mm}"));
        }
        if !height_mm.is_finite() || height_mm <= 0.0 {
            return Err(format!("障碍圆柱高度必须 > 0 且有限，实得 {height_mm}"));
        }
        let mesh = cylinder_mesh(center, radius_mm, height_mm, 24)?;
        Self::from_mesh(
            format!("cylinder@{center:?}r{radius_mm}h{height_mm}mm"),
            mesh,
        )
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn mesh(&self) -> &TriMesh {
        &self.mesh
    }

    /// TCP 点处的标记球是否与障碍网格干涉。
    pub fn tcp_hits(&self, tcp: [f64; 3]) -> Result<bool, String> {
        if !tcp.iter().all(|v| v.is_finite()) {
            return Err(format!("TCP 坐标必须是有限值：{tcp:?}"));
        }
        let transform =
            Transform::from_translation(tcp).map_err(|e| format!("TCP 平移变换非法：{e}"))?;
        let placed_marker = PlacedMesh::new(&self.marker, &self.marker_bvh, transform);
        let placed_obstacle = PlacedMesh::new(&self.mesh, &self.bvh, Transform::identity());
        let hit = matches!(
            interference(&placed_marker, &placed_obstacle, 0.0)
                .map_err(|e| format!("障碍干涉判定失败：{e}"))?,
            Interference::Surface(_) | Interference::Containment { .. }
        );
        Ok(hit)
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

fn cylinder_mesh(
    center: [f64; 3],
    radius: f64,
    height: f64,
    segments: usize,
) -> Result<TriMesh, String> {
    let seg = segments.max(3);
    let (cx, cy, cz) = (center[0], center[1], center[2]);
    let z0 = cz - height * 0.5;
    let z1 = cz + height * 0.5;
    let mut verts: Vec<[f64; 3]> = Vec::with_capacity(seg * 2 + 2);
    for k in 0..seg {
        let th = std::f64::consts::TAU * (k as f64) / (seg as f64);
        let (c, s) = (th.cos(), th.sin());
        verts.push([cx + radius * c, cy + radius * s, z0]);
        verts.push([cx + radius * c, cy + radius * s, z1]);
    }
    let cap_bottom = verts.len() as u32;
    verts.push([cx, cy, z0]);
    let cap_top = verts.len() as u32;
    verts.push([cx, cy, z1]);
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(seg * 4);
    for k in 0..seg {
        let k2 = (k + 1) % seg;
        let lo = (2 * k) as u32;
        let hi = (2 * k + 1) as u32;
        let lo2 = (2 * k2) as u32;
        let hi2 = (2 * k2 + 1) as u32;
        tris.push([lo, lo2, hi2]);
        tris.push([lo, hi2, hi]);
        tris.push([cap_bottom, lo2, lo]);
        tris.push([cap_top, hi, hi2]);
    }
    TriMesh::new(verts, tris).map_err(|e| format!("障碍圆柱网格非法：{e}"))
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

/// 一次 TCP 实时检查/调姿的完整反馈（无头可断言，UI 只负责着色展示）。
#[derive(Debug, Clone, PartialEq)]
pub struct LiveIkReport {
    pub verdict: LiveIkVerdict,
    pub target: Pose,
    /// 解出的关节角（不可达/球壳外时 None；不保留旧的假解）。
    pub joints: Option<[f64; 6]>,
    /// IK 收敛残差（mm / deg）——不可达时是最好残差（若有）。
    pub ik_pos_err_mm: Option<f64>,
    pub ik_ori_err_deg: Option<f64>,
    /// 用 `PreparedModel::tcp` 对解回代的 FK 残差（mm / deg）。
    pub fk_pos_err_mm: Option<f64>,
    pub fk_ori_err_deg: Option<f64>,
    pub outer_radius_mm: f64,
    pub outside_shell: bool,
    pub near_singular: bool,
    pub singular_faces: Vec<String>,
    pub joint_delta_deg: f64,
    pub config_changed: bool,
    pub collision: CollisionState,
    /// 本次调用耗时（毫秒）；性能门直接读这个数。
    pub elapsed_ms: f64,
    pub notes: Vec<String>,
}

impl LiveIkReport {
    /// 是否绿灯 PASS。
    pub fn is_pass(&self) -> bool {
        self.verdict.is_pass()
    }

    /// 一行摘要（日志/界面共用）。
    pub fn summary_line(&self) -> String {
        let mut s = format!(
            "{} — 目标 ({:.1}, {:.1}, {:.1}) WPR ({:.1}, {:.1}, {:.1}) · {:.3}ms",
            self.verdict.label(),
            self.target.x,
            self.target.y,
            self.target.z,
            self.target.w,
            self.target.p,
            self.target.r,
            self.elapsed_ms
        );
        if let Some(d) = self.fk_pos_err_mm {
            s.push_str(&format!(" · FK 残差 {d:.4}mm"));
        }
        if self.outside_shell {
            s.push_str(&format!(
                " · 球壳外（外半径 {:.1}mm）",
                self.outer_radius_mm
            ));
        }
        if !self.singular_faces.is_empty() {
            s.push_str(&format!(" · 近奇异:{}", self.singular_faces.join("/")));
        }
        if self.config_changed {
            s.push_str(&format!(" · 关节变化 {:.1}°", self.joint_delta_deg));
        }
        s
    }
}

fn angle_delta_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).rem_euclid(360.0);
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

fn max_joint_delta_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| angle_delta_deg(a[i], b[i]))
        .fold(0.0, f64::max)
}

fn joint_distance_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| {
            let d = angle_delta_deg(a[i], b[i]);
            d * d
        })
        .sum::<f64>()
        .sqrt()
}

/// Studio 模型装载期缓存的 `PreparedModel`（借用 `Box<RobotModel>` 的稳定堆地址）。
///
/// 字段声明顺序即析构顺序：`prepared` 先于 `model` 析构，保证借用引用不悬空。
/// 模型 clone 一份专供快 IK 使用（热路径 20 帧拖拽复用同一份预编译链）。
pub struct LivePreparedModel {
    prepared: PreparedModel<'static>,
    model: Box<RobotModel>,
}

impl LivePreparedModel {
    /// 从 Studio 模型构造一次预编译链（只调用一次 `PreparedModel::new`）。
    pub fn new(model: &RobotModel) -> LivePreparedModel {
        let model = Box::new(model.clone());
        let borrowed: &RobotModel = &model;
        let prepared = PreparedModel::new(borrowed);
        // SAFETY: `model` lives in a `Box`, so its heap address never changes while
        // `LivePreparedModel` is alive (even if the struct itself moves). `prepared`
        // is declared before `model` so it is dropped first; it never outlives the
        // borrowed model.
        let prepared =
            unsafe { std::mem::transmute::<PreparedModel<'_>, PreparedModel<'static>>(prepared) };
        LivePreparedModel { prepared, model }
    }

    /// 缓存对应的模型（与 `prepared()` 同一份）。
    pub fn model(&self) -> &RobotModel {
        &self.model
    }

    /// 预编译链（热路径直接复用，不再调用 `PreparedModel::new`）。
    pub fn prepared(&self) -> &PreparedModel<'_> {
        &self.prepared
    }
}

fn validate_live_inputs(model: &RobotModel, target: &Pose) -> Result<(), String> {
    if model.joint_count() != 6 {
        return Err(format!(
            "快 IK 实时反馈只支持 6 轴模型（该模型 {} 轴）",
            model.joint_count()
        ));
    }
    if ![target.x, target.y, target.z, target.w, target.p, target.r]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(format!("目标位姿必须是有限值：{target:?}"));
    }
    Ok(())
}

fn validate_live_options(options: &LiveIkOptions) -> Result<(), String> {
    if !options.singular_tol_deg.is_finite() || options.singular_tol_deg < 0.0 {
        return Err(format!(
            "singular_tol_deg 必须是有限且非负的角度（收到 {}）",
            options.singular_tol_deg
        ));
    }
    if !options.config_change_deg.is_finite() || options.config_change_deg < 0.0 {
        return Err(format!(
            "config_change_deg 必须是有限且非负的角度（收到 {}）",
            options.config_change_deg
        ));
    }
    if options.max_seeds == 0 {
        return Err("max_seeds 必须 >= 1（收到 0）".to_string());
    }
    if let Some(limits) = options.limits {
        for (i, [lo, hi]) in limits.iter().enumerate() {
            if !lo.is_finite() || !hi.is_finite() || lo > hi {
                return Err(format!(
                    "limits 第 {} 轴非法：lo={} hi={}（须有限且 lo <= hi）",
                    i + 1,
                    lo,
                    hi
                ));
            }
        }
    }
    Ok(())
}

fn validate_current_joints(current_joints: [f64; 6]) -> Result<(), String> {
    for (i, v) in current_joints.iter().enumerate() {
        if !v.is_finite() {
            return Err(format!(
                "current_joints 第 {} 轴必须是有限值（收到 {v}）",
                i + 1
            ));
        }
    }
    Ok(())
}

/// 单次 TCP 实时检查（不修改任何状态）。
///
/// `current_joints` 作为最近邻选支的种子；`obstacle` 为 `None` 时碰撞项
/// 是 `MissingModel`（黄灯 INCOMPLETE），绝不当成 PASS。
///
/// 本入口兼容旧调用：每次调用构造一次 `PreparedModel`。Studio 热路径用
/// [`LivePreparedModel`] + [`evaluate_live_ik_with_prepared`] 在装载模型时缓存一次。
pub fn evaluate_live_ik(
    model: &RobotModel,
    obstacle: Option<&ObstacleModel>,
    target: &Pose,
    current_joints: [f64; 6],
    options: &LiveIkOptions,
) -> Result<LiveIkReport, String> {
    validate_live_inputs(model, target)?;
    validate_live_options(options)?;
    validate_current_joints(current_joints)?;
    let prepared = PreparedModel::new(model);
    let obstacles: &[ObstacleModel] = match obstacle {
        Some(ob) => std::slice::from_ref(ob),
        None => &[],
    };
    evaluate_live_ik_with_prepared(model, &prepared, obstacles, target, current_joints, options)
}

/// 与 [`evaluate_live_ik`] 同判据，但复用调用方预构造的 [`PreparedModel`]
/// （Studio 模型装载期缓存 ⇒ 连续拖拽 0 次 `PreparedModel::new`）。
///
/// `obstacles` 为多障碍列表（空 = 缺障碍模型 ⇒ 黄灯 INCOMPLETE）；任一障碍与
/// TCP 标记球干涉即 `Hit`。
pub fn evaluate_live_ik_with_prepared(
    model: &RobotModel,
    prepared: &PreparedModel<'_>,
    obstacles: &[ObstacleModel],
    target: &Pose,
    current_joints: [f64; 6],
    options: &LiveIkOptions,
) -> Result<LiveIkReport, String> {
    validate_live_inputs(model, target)?;
    validate_live_options(options)?;
    validate_current_joints(current_joints)?;
    let started = Instant::now();
    let outer_radius_mm = prepared.outer_radius_mm();
    let ik_options = IkOptions {
        limits: options.limits,
        max_seeds: options.max_seeds,
        extra_seeds: vec![current_joints],
        ..IkOptions::default()
    };
    let pos_tol_mm = ik_options.pos_tol_mm;

    let target_radius = (target.x * target.x + target.y * target.y + target.z * target.z).sqrt();
    let outside_shell = target_radius > outer_radius_mm + pos_tol_mm;
    if outside_shell {
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let notes = vec![
            format!(
                "球壳外预拒：|TCP|={:.1}mm > 外接球半径 {:.1}mm + 容差 {:.1}mm，未做任何 IK 迭代",
                target_radius, outer_radius_mm, pos_tol_mm
            ),
            "红 · FAIL：目标在安全球壳外，必然不可达".to_string(),
        ];
        return Ok(LiveIkReport {
            verdict: LiveIkVerdict::Fail,
            target: *target,
            joints: None,
            ik_pos_err_mm: None,
            ik_ori_err_deg: None,
            fk_pos_err_mm: None,
            fk_ori_err_deg: None,
            outer_radius_mm,
            outside_shell: true,
            near_singular: false,
            singular_faces: Vec::new(),
            joint_delta_deg: 0.0,
            config_changed: false,
            collision: CollisionState::NotChecked,
            elapsed_ms,
            notes,
        });
    }

    let solved = ik::solve_early_with_prepared(model, prepared, target, &ik_options, 1, &|_| true);
    let (sol, mut notes) = match solved {
        Ok(mut sols) => {
            // 若早停前拿到多个（理论上 1 个），仍按距当前关节角的关节空间距离就近选。
            sols.sort_by(|a, b| {
                let da = joint_distance_deg(&a.joints, &current_joints);
                let db = joint_distance_deg(&b.joints, &current_joints);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            });
            let Some(sol) = sols.into_iter().next() else {
                return Err("solve_early 返回空解（不应发生）".to_string());
            };
            (sol, Vec::<String>::new())
        }
        Err(IkError::OutsideLimits { found }) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let notes = vec![format!(
                "关节限位：{found} 个解收敛但全部超限位（不可执行）"
            )];
            return Ok(LiveIkReport {
                verdict: LiveIkVerdict::Fail,
                target: *target,
                joints: None,
                ik_pos_err_mm: None,
                ik_ori_err_deg: None,
                fk_pos_err_mm: None,
                fk_ori_err_deg: None,
                outer_radius_mm,
                outside_shell: false,
                near_singular: false,
                singular_faces: Vec::new(),
                joint_delta_deg: 0.0,
                config_changed: false,
                collision: CollisionState::NotChecked,
                elapsed_ms,
                notes,
            });
        }
        Err(IkError::Unreachable {
            best_pos_mm,
            best_ori_deg,
            faces,
            ..
        }) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let mut notes = vec![format!(
                "不可达：全部种子未收敛（最好残差 {best_pos_mm:.3}mm / {best_ori_deg:.3}°）"
            )];
            if !faces.is_empty() {
                let names: Vec<&str> = faces.iter().map(|f| f.as_str()).collect();
                notes.push(format!("最好种子落在奇异面：{}", names.join(", ")));
            }
            return Ok(LiveIkReport {
                verdict: LiveIkVerdict::Fail,
                target: *target,
                joints: None,
                ik_pos_err_mm: Some(best_pos_mm),
                ik_ori_err_deg: Some(best_ori_deg),
                fk_pos_err_mm: None,
                fk_ori_err_deg: None,
                outer_radius_mm,
                outside_shell: false,
                near_singular: false,
                singular_faces: Vec::new(),
                joint_delta_deg: 0.0,
                config_changed: false,
                collision: CollisionState::NotChecked,
                elapsed_ms,
                notes,
            });
        }
        Err(IkError::NotConverged {
            pos_err_mm,
            ori_err_deg,
            ..
        }) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let notes = vec![format!(
                "未收敛（迭代平台/病态）：残差 {pos_err_mm:.3}mm / {ori_err_deg:.3}°"
            )];
            return Ok(LiveIkReport {
                verdict: LiveIkVerdict::Fail,
                target: *target,
                joints: None,
                ik_pos_err_mm: Some(pos_err_mm),
                ik_ori_err_deg: Some(ori_err_deg),
                fk_pos_err_mm: None,
                fk_ori_err_deg: None,
                outer_radius_mm,
                outside_shell: false,
                near_singular: false,
                singular_faces: Vec::new(),
                joint_delta_deg: 0.0,
                config_changed: false,
                collision: CollisionState::NotChecked,
                elapsed_ms,
                notes,
            });
        }
        Err(IkError::Kinematics(msg)) => {
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            let notes = vec![format!("FK 失败（模型未校准？）：{msg}")];
            return Ok(LiveIkReport {
                verdict: LiveIkVerdict::Fail,
                target: *target,
                joints: None,
                ik_pos_err_mm: None,
                ik_ori_err_deg: None,
                fk_pos_err_mm: None,
                fk_ori_err_deg: None,
                outer_radius_mm,
                outside_shell: false,
                near_singular: false,
                singular_faces: Vec::new(),
                joint_delta_deg: 0.0,
                config_changed: false,
                collision: CollisionState::NotChecked,
                elapsed_ms,
                notes,
            });
        }
    };

    let joints = sol.joints;
    // FK 回代：用同一个 PreparedModel 的口径，验证解确实落到目标上。
    let fk_mat = prepared
        .tcp(&joints)
        .map_err(|e| format!("FK 回代失败：{e}"))?;
    let target_mat = target.to_mat4();
    let fk_tcp = [fk_mat[0][3], fk_mat[1][3], fk_mat[2][3]];
    let fk_pos_err_mm = ((fk_tcp[0] - target.x).powi(2)
        + (fk_tcp[1] - target.y).powi(2)
        + (fk_tcp[2] - target.z).powi(2))
    .sqrt();
    let fk_ori_err_deg = pose::rotation_angle_deg_mat(&fk_mat, &target_mat);

    let face_enums = ik::classify_singular_faces_for(
        model.wrist_topology(),
        &joints,
        model.geometry("elbow_angle_deg", &joints),
        options.singular_tol_deg,
    );
    let singular_faces: Vec<String> = face_enums.iter().map(|f| f.as_str().to_string()).collect();
    let near_singular = !singular_faces.is_empty();
    let joint_delta_deg = max_joint_delta_deg(&current_joints, &joints);
    let config_changed = joint_delta_deg > options.config_change_deg;

    let collision = if obstacles.is_empty() {
        CollisionState::MissingModel
    } else {
        let mut hit = false;
        let mut first_error: Option<String> = None;
        for ob in obstacles {
            match ob.tcp_hits([target.x, target.y, target.z]) {
                Ok(true) => hit = true,
                Ok(false) => {}
                Err(e) => {
                    if first_error.is_none() {
                        first_error = Some(e);
                    }
                }
            }
        }
        match (hit, first_error) {
            (_, Some(e)) => CollisionState::Error(e),
            (true, None) => CollisionState::Hit,
            (false, None) => CollisionState::Clear,
        }
    };

    if near_singular {
        notes.push(format!("近奇异面：{}", singular_faces.join(" / ")));
    }
    if config_changed {
        notes.push(format!(
            "构型变化提醒：解距当前关节角最大单轴变化 {:.1}°（> {:.1}°）",
            joint_delta_deg, options.config_change_deg
        ));
    }
    match &collision {
        CollisionState::Clear => notes.push(format!(
            "障碍碰撞：未命中（检查 {} 个障碍模型）",
            obstacles.len()
        )),
        CollisionState::Hit => notes.push(format!(
            "障碍碰撞：TCP 标记球（r={:.0}mm）与 {} 个障碍模型之一干涉",
            ObstacleModel::TCP_MARKER_RADIUS_MM,
            obstacles.len()
        )),
        CollisionState::MissingModel => {
            notes.push("缺障碍模型：碰撞未查（黄灯 INCOMPLETE，不等于 PASS）".to_string())
        }
        CollisionState::Error(e) => notes.push(format!("障碍碰撞判定失败：{e}")),
        CollisionState::NotChecked => {}
    }

    let verdict = match collision {
        CollisionState::Hit | CollisionState::Error(_) => LiveIkVerdict::Fail,
        CollisionState::MissingModel => LiveIkVerdict::Incomplete,
        CollisionState::Clear => {
            if near_singular || config_changed {
                LiveIkVerdict::Warn
            } else {
                LiveIkVerdict::Pass
            }
        }
        CollisionState::NotChecked => LiveIkVerdict::Fail,
    };

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(LiveIkReport {
        verdict,
        target: *target,
        joints: Some(joints),
        ik_pos_err_mm: Some(sol.pos_err_mm),
        ik_ori_err_deg: Some(sol.ori_err_deg),
        fk_pos_err_mm: Some(fk_pos_err_mm),
        fk_ori_err_deg: Some(fk_ori_err_deg),
        outer_radius_mm,
        outside_shell: false,
        near_singular,
        singular_faces,
        joint_delta_deg,
        config_changed,
        collision,
        elapsed_ms,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_model() -> RobotModel {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/synth6-3d.def");
        let text = std::fs::read_to_string(&p).expect("读 synth def");
        rgx_kin::model::parse_robot_def(&text).expect("解析 synth def")
    }

    #[test]
    fn obstacle_cylinder_detects_containment_and_rejects_bad_dims() {
        let ob = ObstacleModel::cylinder_at([0.0, 0.0, 100.0], 30.0, 120.0).expect("cylinder");
        assert!(ob.tcp_hits([0.0, 0.0, 100.0]).unwrap(), "圆柱中心必命中");
        assert!(
            !ob.tcp_hits([500.0, 0.0, 100.0]).unwrap(),
            "径向远处必不命中"
        );
        assert!(ObstacleModel::cylinder_at([0.0, 0.0, 0.0], 0.0, 10.0).is_err());
        assert!(ObstacleModel::cylinder_at([0.0, 0.0, 0.0], 10.0, f64::NAN).is_err());
        assert!(ObstacleModel::cylinder_at([f64::INFINITY, 0.0, 0.0], 10.0, 10.0).is_err());
    }

    #[test]
    fn multi_obstacle_eval_hits_either_and_reports_missing_only_when_empty() {
        let model = synth_model();
        let cur = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
        let pose = rgx_kin::fk::forward(&model, &[36.0, 18.5, -20.0, 2.0, 42.0, 1.0])
            .expect("fk")
            .tcp_pose();
        let far = ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 40.0).unwrap();
        let at = ObstacleModel::cylinder_at([pose.x, pose.y, pose.z], 25.0, 80.0).unwrap();
        let prepared = PreparedModel::new(&model);
        let empty = evaluate_live_ik_with_prepared(
            &model,
            &prepared,
            &[],
            &pose,
            cur,
            &LiveIkOptions::default(),
        )
        .expect("empty");
        assert_eq!(empty.collision, CollisionState::MissingModel);
        assert_eq!(empty.verdict, LiveIkVerdict::Incomplete);
        let clear = evaluate_live_ik_with_prepared(
            &model,
            &prepared,
            std::slice::from_ref(&far),
            &pose,
            cur,
            &LiveIkOptions::default(),
        )
        .expect("clear");
        assert_eq!(clear.collision, CollisionState::Clear);
        assert_eq!(clear.verdict, LiveIkVerdict::Pass);
        let hit = evaluate_live_ik_with_prepared(
            &model,
            &prepared,
            &[far, at],
            &pose,
            cur,
            &LiveIkOptions::default(),
        )
        .expect("hit");
        assert_eq!(hit.collision, CollisionState::Hit);
        assert_eq!(hit.verdict, LiveIkVerdict::Fail);
    }

    #[test]
    fn obstacle_box_detects_containment_and_clear_far_away() {
        let ob = ObstacleModel::box_at([100.0, 0.0, 0.0], 40.0).expect("box");

        assert!(ob.tcp_hits([100.0, 0.0, 0.0]).unwrap(), "中心必命中");
        assert!(
            !ob.tcp_hits([2400.0, 2400.0, 1500.0]).unwrap(),
            "远处必不命中"
        );
    }

    #[test]
    fn far_point_is_pre_rejected_outside_shell() {
        let model = synth_model();
        let cur = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
        let far = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let ob = ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 40.0).unwrap();
        let rep = evaluate_live_ik(&model, Some(&ob), &far, cur, &LiveIkOptions::default())
            .expect("report");
        assert_eq!(rep.verdict, LiveIkVerdict::Fail);
        assert!(rep.outside_shell);
        assert!(rep.joints.is_none());
        assert!(!rep.is_pass());
        assert!(rep.summary_line().contains("球壳外"));
    }

    #[test]
    fn missing_obstacle_is_incomplete_never_pass() {
        let model = synth_model();
        let cur = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
        let pose = rgx_kin::fk::forward(&model, &[36.0, 18.5, -20.0, 2.0, 42.0, 1.0])
            .expect("fk")
            .tcp_pose();
        let rep =
            evaluate_live_ik(&model, None, &pose, cur, &LiveIkOptions::default()).expect("report");
        assert_eq!(rep.verdict, LiveIkVerdict::Incomplete);
        assert!(!rep.is_pass(), "黄灯 INCOMPLETE 绝不冒充 PASS");
        assert_eq!(rep.collision, CollisionState::MissingModel);
        assert!(rep.verdict.label().starts_with("黄"));
        assert!(rep.verdict.label().contains("不等于 PASS"));
    }

    #[test]
    fn config_change_is_yellow_warn_not_pass() {
        let model = synth_model();
        let cur = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
        let pose = rgx_kin::fk::forward(&model, &[36.0, 18.5, -20.0, 2.0, 42.0, 1.0])
            .expect("fk")
            .tcp_pose();
        let ob = ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 40.0).unwrap();
        let opts = LiveIkOptions {
            config_change_deg: 0.0001,
            ..LiveIkOptions::default()
        };
        let rep = evaluate_live_ik(&model, Some(&ob), &pose, cur, &opts).expect("report");
        assert_eq!(rep.verdict, LiveIkVerdict::Warn);
        assert!(!rep.is_pass(), "黄灯 WARN 绝不冒充 PASS");
        assert!(rep.config_changed);
        assert!(rep.verdict.label().starts_with("黄"));
        assert!(rep.verdict.label().contains("不算 PASS"));
    }

    #[test]
    fn obstacle_at_target_is_red_fail() {
        let model = synth_model();
        let cur = [35.0, 18.0, -20.0, 0.0, 42.0, 0.0];
        let pose = rgx_kin::fk::forward(&model, &[36.0, 18.5, -20.0, 2.0, 42.0, 1.0])
            .expect("fk")
            .tcp_pose();
        let ob = ObstacleModel::box_at([pose.x, pose.y, pose.z], 40.0).unwrap();
        let rep = evaluate_live_ik(&model, Some(&ob), &pose, cur, &LiveIkOptions::default())
            .expect("report");
        assert_eq!(rep.verdict, LiveIkVerdict::Fail);
        assert!(!rep.is_pass());
        assert_eq!(rep.collision, CollisionState::Hit);
        assert!(rep.joints.is_some(), "碰撞反馈不掩盖 IK 解");
    }
}
