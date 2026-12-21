//! IK 逆解（P3，第一版：数值阻尼最小二乘 + 多种子枚举）。
//!
//! ## 为什么先做数值解
//!
//! 解析解依赖「哪一型机器人是球腕、DH 怎么排」，而当前 FK 的模型来源
//! （`*-3d.def`）在 M-900iB 上已被实测证伪（见 `docs/kin-model.md` §3.5）。
//! 数值解只依赖 [`crate::fk::KinematicModel`]，模型换一台/换一套参数都不用改这里，
//! 所以先立数值解把「多解 / 构型选择 / 不可达」这套接口与判据钉死，
//! 等 FK 校准好了再按机型补解析解（届时与本模块共用 [`IkSolution`]）。
//!
//! ## 判据（写死在代码里，不随调用方漂）
//!
//! - 收敛：位置残差 ≤ `pos_tol_mm`（默认 1e-4 mm）且姿态残差 ≤ `ori_tol_deg`（默认 1e-4°）；
//! - **返回所有收敛解**（多解不是错误），按残差从小到大排序；
//! - 解的去重阈值 `dedupe_deg`（默认 0.5°）：关节空间太近的解视为同一个；
//! - 不可达 = 所有种子都收敛不了 → [`IkError::Unreachable`]，带上最好残差，
//!   不返回「勉强接近」的假解；
//! - 奇异/病态：阻尼项 λ² 保证不炸，但如果迭代步长始终压不住残差，
//!   按 `NotConverged` 报，不吞。
//!
//! ## 种子与构型（可复现，不靠随机）
//!
//! 默认种子是**确定性网格**：零位 + `seed_step_deg`（默认 60°）在每根轴上的一圈偏移，
//! 取前 `max_seeds` 个。构型（FANUC 的 N/F、U/D、T/B）暂时**不映射**——那需要
//! 与 ROBOGUIDE 对拍定符号；现在只按「关节空间距离最近」给出排序建议。

use std::fmt;

use crate::fk::{FkError, KinematicModel, PreparedModel};
use crate::model::WristTopology;
use crate::pose::{self, Pose};

/// IK 求解选项。
#[derive(Debug, Clone, PartialEq)]
pub struct IkOptions {
    pub max_iterations: usize,
    pub pos_tol_mm: f64,
    pub ori_tol_deg: f64,
    /// 阻尼最小二乘的 λ² 基数（无量纲化前），越大越稳、越慢。
    pub damping: f64,
    /// 姿态残差的长度权重（mm/rad）：让 1 rad 的姿态误差与多少 mm 位置误差等价。
    pub ori_weight_mm: f64,
    /// 生成多少个种子（确定性网格，不含随机）。
    ///
    /// 默认 28 = 完整网格（零位 + 12 单轴 + 15 成对偏移）。8 个太少：真机（M-900iB）
    /// 51 姿里有 14 行「无种子收敛」——网格被截断，多解支够不到。
    pub max_seeds: usize,
    /// 种子网格步长（度）。
    pub seed_step_deg: f64,
    /// 种子网格的**层数**：单轴种子取 `±k·seed_step_deg`（k = 1..=seed_levels）。
    ///
    /// 为什么要多层：28 颗种子（零位 + 12 单轴 + 15 成对）够不到某些支——真机 51 姿里
    /// 有 5 行是「种子没搜到真解」（不是择一问题）。加密后单轴种子覆盖到 ±150°。
    pub seed_levels: usize,
    /// 解去重阈值（度，关节空间）。
    pub dedupe_deg: f64,
    /// 关节限位（度），`None` = 不限。
    pub limits: Option<[[f64; 2]; 6]>,
    /// **额外种子**（度）：优先于网格种子尝试。
    ///
    /// 用途：按构型选解时，把「落在请求那一支」的关节向量当种子，IK 就不用靠网格碰
    /// 运气——网格只有 `max_seeds` 个（默认 8），多解机器上常够不到目标支。
    pub extra_seeds: Vec<[f64; 6]>,
    /// Legacy fallback: true = 7x numeric finite-difference Jacobian (old path).
    pub numeric_jacobian: bool,
}

impl Default for IkOptions {
    fn default() -> Self {
        IkOptions {
            max_iterations: 200,
            pos_tol_mm: 1e-4,
            ori_tol_deg: 1e-4,
            damping: 1e-3,
            ori_weight_mm: 500.0,
            max_seeds: 76,
            seed_step_deg: 30.0,
            seed_levels: 5,
            dedupe_deg: 0.5,
            limits: None,
            extra_seeds: Vec::new(),
            numeric_jacobian: std::env::var_os("RGX_IK_NUMERIC_JACOBIAN").is_some(),
        }
    }
}

/// **奇异面分类**（借鉴 `rs-opw-kinematics` 的 `singularity/` 分法，2026-12-01）。
///
/// ## 为什么需要它
///
/// 现在的失败桶只有 `Unreachable` / `NotConverged` / `OutsideLimits`，**说不清
/// 「为什么不收敛」**。而「离奇异面多近」是决定性信息：
///
/// - 在**腕部奇异**（J5 ≈ 0 或 ±180°）上，目标姿态只固定 **J4 + J6** 或 **J4 − J6**
///   ⇒ 剩下一个自由度 ⇒ 阻尼最小二乘会在这个方向上「漂」，残差压不下去；
/// - 在**肩奇异**（腕心落在 J1 轴上）上，J1 可自由转；
/// - 在**肘奇异**（臂完全伸直/折叠）上，J2/J3 出现无穷多解。
///
/// ⇒ 不分类就只能报「不收敛」，分类之后调用方知道**该往哪个方向放开自由度**。
///
/// ## 判据是几何的，不是数值的
///
/// opw 的做法值得抄：它用**姿态矩阵的上左块**（`R_arm^T · R_target`）在
/// `atan2` 对失效时仍然良态的和/差项来恢复腕部相位。我们这里只做**分类**
/// （不做恢复），所以用更直接的判据：
///
/// | 面 | 判据 |
/// |---|---|
/// | 腕部 `J5 ≈ 0` | `\|sin(J5)\| < tol` 且 `cos(J5) > 0` ⇒ J4+J6 固定 |
/// | 腕部 `J5 ≈ ±180°` | `\|sin(J5)\| < tol` 且 `cos(J5) < 0` ⇒ J4−J6 固定 |
/// | 肘部 | 有效肘角 `\|elbow\| < tol`（完全伸展）或 `\|elbow\| > 180−tol`（完全折叠） |
///
/// ⚠ **腕部两行只在球形腕上成立**：`J5≈0 ⇒ J4+J6 固定` 的前提是「J5=0 时 J4 与
/// J6 共线」。offset 腕（CRX 系列，J6 轴侧偏）上不共线 ⇒ 这两行**不许报**，
/// 由 [`classify_singular_faces_for`] 按 [`WristTopology`] 门控（K2）。
///
/// ⚠ **肘奇异的判据必须用实测肘角量**（`geometry("elbow_angle_deg")`），不能用
/// 「J3 ≈ 0」这种关节角近似：M-900iB 的 J2 是四杆，J3=0 时手臂未必直（实测差 163mm）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SingularFace {
    /// 腕部奇异：J5 ≈ 0（J4 与 J6 同向）⇒ 只有 `J4 + J6` 被位姿固定。
    ///
    /// **仅球形腕**：见 [`classify_singular_faces_for`] 的拓扑门控。
    WristPoleZero,
    /// 腕部奇异：J5 ≈ ±180°（J4 与 J6 反向）⇒ 只有 `J4 − J6` 被位姿固定。
    WristPolePi,
    /// 肘部奇异：手臂**完全伸展**（有效肘角 ≈ 0）。
    ElbowExtended,
    /// 肘部奇异：手臂**完全折叠**（有效肘角 ≈ ±180°）。
    ElbowFolded,
}

impl SingularFace {
    /// 人读名字（写进 JSON / 报告）。
    pub fn as_str(self) -> &'static str {
        match self {
            SingularFace::WristPoleZero => "wrist_pole_j5_zero",
            SingularFace::WristPolePi => "wrist_pole_j5_pi",
            SingularFace::ElbowExtended => "elbow_extended",
            SingularFace::ElbowFolded => "elbow_folded",
        }
    }

    /// 这个面上**被位姿固定住的那一组关节**（其余自由度可自由动）。
    ///
    /// 腕部 `J5≈0` ⇒ `[3,5]`（J4、J6 只定下和）；`J5≈±180°` 同理只定下差。
    /// 肘部奇异不产生「关节组合」歧义，而是 J2/J3 沿臂方向连续解 ⇒ 返回 `None`。
    pub fn coupled_joints(self) -> Option<[usize; 2]> {
        match self {
            SingularFace::WristPoleZero | SingularFace::WristPolePi => Some([3, 5]),
            _ => None,
        }
    }

    /// 同 [`SingularFace::coupled_joints`]，但**按腕部拓扑**给（推荐入口）。
    ///
    /// `[3,5]` 是**球形腕**的性质（`J5≈0/±180` 时 J4 与 J6 共线 ⇒ 位姿只定下和/差）。
    /// offset 腕上 J4/J6 不共线 ⇒ 这两根轴**不是**可互换的一对 ⇒ 返回 `None`
    /// （不猜一组假耦合）。`wrist = None` = 拓扑未知 ⇒ 沿用球形腕口径。
    pub fn coupled_joints_for(self, wrist: Option<WristTopology>) -> Option<[usize; 2]> {
        match self {
            SingularFace::WristPoleZero | SingularFace::WristPolePi => {
                if matches!(wrist, Some(WristTopology::OffsetWrist)) {
                    None
                } else {
                    Some([3, 5])
                }
            }
            _ => None,
        }
    }

    /// 该面上需要**放开几个自由度**才能定出唯一解。
    pub fn lost_dof(self) -> usize {
        match self {
            SingularFace::WristPoleZero | SingularFace::WristPolePi => 1,
            _ => 1,
        }
    }
}

/// 奇异面的判定阈值（度）：`|sin(J5)|` 或 `|肘角|` 小于它就认为「在这个面上」。
///
/// 为什么是 0.5°：真机伺服回读本身就有 ±0.03° 级抖动（G13X 实测），
/// 取太小会把「正常姿态」误判成奇异；取太大又会漏掉真正的奇异。
/// 0.5° 对应 `sin` 值 0.0087，比伺服噪声高两个量级。
pub const SINGULAR_TOL_DEG: f64 = 0.5;

/// 判定一个关节姿态落在哪些奇异面上（可能同时落多个，如肩+腕同时奇异）。
///
/// `elbow_deg` 由调用方从模型取（`geometry("elbow_angle_deg")`）；
/// 给 `None` 就只判腕部（不猜肘部）。
///
/// ⚠ **本函数假定球形腕**（`wrist = None`）。offset 腕要传拓扑，用
/// [`classify_singular_faces_for`]。
pub fn classify_singular_faces(
    joints: &[f64],
    elbow_deg: Option<f64>,
    tol_deg: f64,
) -> Vec<SingularFace> {
    classify_singular_faces_for(None, joints, elbow_deg, tol_deg)
}

/// 判定奇异面，**腕部面按模型拓扑门控**（推荐入口，K2）。
///
/// 门控的原因（2026-12-09，见 `docs/external-borrows-2026-12-09.md` §3.3）：
/// `|sin J5| < tol` 只有在 **J4 与 J6 在 `J5=0` 时共线**（球形腕）时才等价于
/// 「位姿丢了一个自由度」。CRX 是 **offset wrist**（J6 轴侧偏 130–185mm）⇒
/// `J5=0` 时两根轴仍不共线，位姿**仍然分辨得出** `J4` 与 `J6` ⇒ 报
/// `WristPoleZero` / `WristPolePi` 是**假警报**（会误导调用方去放开一个没丢的自由度）。
///
/// - `wrist = Some(`[`WristTopology::OffsetWrist`]`)` ⇒ 腕部面**一律不报**
///   （offset 腕真正的腕部奇异判据**尚未建模**，宁可报不到也不许报错）；
/// - `SphericalWrist` / `None`（拓扑未知）⇒ 行为与 [`classify_singular_faces`] 完全一致；
/// - 肘部面与拓扑无关，判据不变。
pub fn classify_singular_faces_for(
    wrist: Option<WristTopology>,
    joints: &[f64],
    elbow_deg: Option<f64>,
    tol_deg: f64,
) -> Vec<SingularFace> {
    let mut out = Vec::new();
    let spherical = !matches!(wrist, Some(WristTopology::OffsetWrist));
    if spherical && joints.len() >= 5 {
        // 归一化到 (-180,180] 后再取 sin：J5=180 与 J5=-180 是同一个面
        let j5 = crate::normalize_deg(joints[4]);
        let s = j5.to_radians().sin().abs();
        if s < (tol_deg.to_radians().sin()) {
            // sin≈0 ⇒ J5 在 0 或 ±180；用 cos 的符号区分这两个面
            if j5.to_radians().cos() > 0.0 {
                out.push(SingularFace::WristPoleZero);
            } else {
                out.push(SingularFace::WristPolePi);
            }
        }
    }
    if let Some(e) = elbow_deg {
        let e = crate::normalize_deg(e).abs();
        if e < tol_deg {
            out.push(SingularFace::ElbowExtended);
        } else if e > 180.0 - tol_deg {
            out.push(SingularFace::ElbowFolded);
        }
    }
    out
}

/// 一个收敛解。
#[derive(Debug, Clone, PartialEq)]
pub struct IkSolution {
    pub joints: [f64; 6],
    pub pos_err_mm: f64,
    pub ori_err_deg: f64,
    pub iterations: usize,
}

/// IK 失败原因（带「最好到什么程度」，便于判断是模型错还是真不可达）。
#[derive(Debug, Clone, PartialEq)]
pub enum IkError {
    /// 所有种子都收敛不到容差内。
    Unreachable {
        seeds_tried: usize,
        best_pos_mm: f64,
        best_ori_deg: f64,
        /// **残差最小的那颗种子落在哪些奇异面上**（空 = 不在任何面上）。
        ///
        /// 与 [`IkError::NotConverged::faces`] 同一口径。为什么 `Unreachable` 也要：
        /// 这是**实际最常出现的失败**（全部种子都炸），不带面信息的话调用方仍然
        /// 只知道「不可达」，分不出「真够不着」与「够得着但卡在奇异上」。
        faces: Vec<SingularFace>,
    },
    /// 迭代没有把残差压下去（多半是模型病态/奇异附近）。
    NotConverged {
        iterations: usize,
        pos_err_mm: f64,
        ori_err_deg: f64,
        /// **最近的种子落在哪些奇异面上**（空 = 不在任何面上，那就是真的病态）。
        ///
        /// 为什么带出来：不同奇异面要**放开不同自由度**才对——腕部奇异只固定
        /// `J4±J6`，肘奇异是 J2/J3 沿臂方向连续。不分类就只能报「不收敛」。
        faces: Vec<SingularFace>,
    },
    /// 收敛了，但**每个解都超出关节限位**（真机上不可用）。
    ///
    /// 与 `Unreachable` 区分：这里位姿是够得着的，是「够得着但没有合法关节解」。
    OutsideLimits { found: usize },
    /// FK 本身失败（例如该机型轴口径未校准）。
    Kinematics(String),
}

impl fmt::Display for IkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IkError::Unreachable {
                seeds_tried,
                best_pos_mm,
                best_ori_deg,
                faces,
            } => {
                write!(
                    f,
                    "no seed converged ({seeds_tried} tried); best residual {best_pos_mm:.3}mm / {best_ori_deg:.3}deg"
                )?;
                if faces.is_empty() {
                    Ok(())
                } else {
                    let names: Vec<&str> = faces.iter().map(|x| x.as_str()).collect();
                    write!(
                        f,
                        " (best seed sits on singular face(s): {})",
                        names.join(", ")
                    )
                }
            }
            IkError::NotConverged {
                iterations,
                pos_err_mm,
                ori_err_deg,
                faces,
            } => {
                write!(
                    f,
                    "not converged after {iterations} iterations; residual {pos_err_mm:.3}mm / {ori_err_deg:.3}deg"
                )?;
                if faces.is_empty() {
                    write!(f, " (no singular face — ill-conditioned model)")
                } else {
                    let names: Vec<&str> = faces.iter().map(|x| x.as_str()).collect();
                    write!(
                        f,
                        " (on singular face(s): {} — release the DOF these faces lose)",
                        names.join(", ")
                    )
                }
            }
            IkError::OutsideLimits { found } => write!(
                f,
                "{found} solution(s) converged but all violate the joint limits"
            ),
            IkError::Kinematics(msg) => write!(f, "forward kinematics failed: {msg}"),
        }
    }
}

impl std::error::Error for IkError {}

impl From<FkError> for IkError {
    fn from(e: FkError) -> Self {
        IkError::Kinematics(e.to_string())
    }
}

/// Reject a target pose with any non-finite component (NaN / ±Inf) before
/// touching seeds, prepared geometry, or FK. Reuses `IkError::Kinematics` so
/// existing exhaustive matches outside this crate keep compiling while still
/// surfacing a distinct, readable non-finite-target error.
fn validate_finite_target(target: &Pose) -> Result<(), IkError> {
    for (component, value) in [
        ("x", target.x),
        ("y", target.y),
        ("z", target.z),
        ("w", target.w),
        ("p", target.p),
        ("r", target.r),
    ] {
        if !value.is_finite() {
            return Err(IkError::Kinematics(format!(
                "non-finite target pose: component '{component}' = {value}"
            )));
        }
    }
    Ok(())
}

/// 求解并返回**全部**收敛解（按残差升序）。
///
/// 兼容旧公开入口：每次调用会为 def 模型构造一次 [`PreparedModel`]；
/// 批量/逐帧热路径请构造一次后改用 [`solve_with_prepared`]。
pub fn solve(
    model: &dyn KinematicModel,
    target: &Pose,
    options: &IkOptions,
) -> Result<Vec<IkSolution>, IkError> {
    validate_finite_target(target)?;
    let prepared = model.prepared_robot().map(PreparedModel::new);
    solve_impl(model, prepared.as_ref(), target, options, 0, None)
}

/// 校验 `prepared` 与 `model` 是同一份模型实例（`PreparedModel::matches`，指针同一性）。
///
/// 错配直接报 `IkError::Kinematics`，绝不静默拿 A 模型的预编译几何去算 B 模型。
fn ensure_prepared_matches(
    model: &dyn KinematicModel,
    prepared: &PreparedModel<'_>,
) -> Result<(), IkError> {
    match model.prepared_robot() {
        Some(m) if prepared.matches(m) => Ok(()),
        _ => Err(IkError::Kinematics(
            "PreparedModel does not belong to this model instance (rebuild it with PreparedModel::new on the same model)".to_string(),
        )),
    }
}

/// 带预构造 [`PreparedModel`] 的全解入口（热路径复用，语义与 [`solve`] 相同）。
pub fn solve_with_prepared(
    model: &dyn KinematicModel,
    prepared: &PreparedModel<'_>,
    target: &Pose,
    options: &IkOptions,
) -> Result<Vec<IkSolution>, IkError> {
    validate_finite_target(target)?;
    ensure_prepared_matches(model, prepared)?;
    solve_impl(model, Some(prepared), target, options, 0, None)
}

/// Reach-only early-stop entry: stop scanning seeds once `stop_after` distinct
/// solutions satisfy `accept` (plus options.limits). `stop_after == 0` = full scan.
pub fn solve_early(
    model: &dyn KinematicModel,
    target: &Pose,
    options: &IkOptions,
    stop_after: usize,
    accept: &dyn Fn(&IkSolution) -> bool,
) -> Result<Vec<IkSolution>, IkError> {
    validate_finite_target(target)?;
    let prepared = model.prepared_robot().map(PreparedModel::new);
    solve_impl(
        model,
        prepared.as_ref(),
        target,
        options,
        stop_after,
        Some(accept),
    )
}

/// 带预构造 [`PreparedModel`] 的早停入口（热路径复用，语义与 [`solve_early`] 相同）。
pub fn solve_early_with_prepared(
    model: &dyn KinematicModel,
    prepared: &PreparedModel<'_>,
    target: &Pose,
    options: &IkOptions,
    stop_after: usize,
    accept: &dyn Fn(&IkSolution) -> bool,
) -> Result<Vec<IkSolution>, IkError> {
    validate_finite_target(target)?;
    ensure_prepared_matches(model, prepared)?;
    solve_impl(
        model,
        Some(prepared),
        target,
        options,
        stop_after,
        Some(accept),
    )
}

fn solve_impl(
    model: &dyn KinematicModel,
    prepared: Option<&PreparedModel<'_>>,
    target: &Pose,
    options: &IkOptions,
    stop_after: usize,
    accept: Option<&dyn Fn(&IkSolution) -> bool>,
) -> Result<Vec<IkSolution>, IkError> {
    validate_finite_target(target)?;
    let seeds = seed_grid(options);
    // Analytic geometric Jacobian is the default for every prepared model,
    // including ambiguous J4/J6-coaxial models. Seeds that fail to converge on
    // the analytic path retry once on the numeric path in `solve_seed_with_fallback`;
    // RGX_IK_NUMERIC_JACOBIAN=1 (or `IkOptions::numeric_jacobian`) still selects
    // the legacy 7x FD path for the whole solve.
    let use_analytic = !options.numeric_jacobian;
    let outside_shell = prepared.is_some_and(|p| {
        let d = (target.x * target.x + target.y * target.y + target.z * target.z).sqrt();
        d > p.outer_radius_mm() + options.pos_tol_mm
    });
    let target_mat = target.to_mat4();
    let mut solutions: Vec<IkSolution> = Vec::new();
    let mut accepted = 0usize;
    let mut best = (f64::INFINITY, f64::INFINITY);
    let mut best_faces: Vec<SingularFace> = Vec::new();

    for seed in &seeds {
        let outcome = solve_seed_with_fallback(
            model,
            prepared,
            target,
            &target_mat,
            seed,
            options,
            SolveMode {
                use_analytic,
                outside_shell,
            },
        )?;
        match outcome {
            SeedResult::NotConverged {
                residual, faces, ..
            } => {
                if residual.0 < best.0 {
                    best = residual;
                    best_faces = faces;
                }
            }
            SeedResult::Converged {
                solution: sol,
                residual,
            } => {
                if residual.0 < best.0 {
                    best = residual;
                    best_faces = Vec::new();
                }
                let near = solutions
                    .iter()
                    .any(|s| joint_distance_deg(&s.joints, &sol.joints) < options.dedupe_deg);
                if !near {
                    let ok = accept.is_none_or(|f| f(&sol))
                        && options.limits.is_none_or(|l| within_limits(&sol.joints, l));
                    solutions.push(sol);
                    if ok {
                        accepted += 1;
                        if stop_after > 0 && accepted >= stop_after {
                            break;
                        }
                    }
                }
            }
        }
    }

    if solutions.is_empty() {
        return Err(IkError::Unreachable {
            seeds_tried: seeds.len(),
            best_pos_mm: best.0,
            best_ori_deg: best.1,
            faces: best_faces,
        });
    }
    if let Some(limits) = options.limits {
        let converged = solutions.len();
        solutions.retain(|s| within_limits(&s.joints, limits));
        if solutions.is_empty() {
            return Err(IkError::OutsideLimits { found: converged });
        }
    }
    solutions.sort_by(|a, b| {
        a.pos_err_mm
            .partial_cmp(&b.pos_err_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.ori_err_deg
                    .partial_cmp(&b.ori_err_deg)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    Ok(solutions)
}

/// 从指定种子做一次阻尼最小二乘迭代。
///
/// 返回约定：收敛返回 `Ok(Some(solution))`；未收敛返回 `Err(NotConverged)` 且带上
/// 这次尝试达到的最好残差/奇异面；FK 本身失败返回 `Err(Kinematics)`。需要同时拿
/// 结果与最好残差时用 [`solve_from_with_residual`]。
pub fn solve_from(
    model: &dyn KinematicModel,
    target: &Pose,
    seed: &[f64; 6],
    options: &IkOptions,
) -> Result<Option<IkSolution>, IkError> {
    solve_from_with_residual(model, target, seed, options).map(|(sol, _)| sol)
}

/// 带预构造 [`PreparedModel`] 的单种子入口（语义与 [`solve_from`] 相同）。
pub fn solve_from_with_prepared(
    model: &dyn KinematicModel,
    prepared: &PreparedModel<'_>,
    target: &Pose,
    seed: &[f64; 6],
    options: &IkOptions,
) -> Result<Option<IkSolution>, IkError> {
    validate_finite_target(target)?;
    ensure_prepared_matches(model, prepared)?;
    solve_from_with_residual_impl(model, Some(prepared), target, seed, options).map(|(sol, _)| sol)
}

/// 同 [`solve_from`]，但额外回报这次尝试达到的最好残差 `(pos_mm, ori_deg)`。
pub fn solve_from_with_residual(
    model: &dyn KinematicModel,
    target: &Pose,
    seed: &[f64; 6],
    options: &IkOptions,
) -> Result<(Option<IkSolution>, (f64, f64)), IkError> {
    validate_finite_target(target)?;
    let prepared = model.prepared_robot().map(PreparedModel::new);
    solve_from_with_residual_impl(model, prepared.as_ref(), target, seed, options)
}

fn solve_from_with_residual_impl(
    model: &dyn KinematicModel,
    prepared: Option<&PreparedModel<'_>>,
    target: &Pose,
    seed: &[f64; 6],
    options: &IkOptions,
) -> Result<(Option<IkSolution>, (f64, f64)), IkError> {
    validate_finite_target(target)?;
    let target_mat = target.to_mat4();
    let use_analytic = !options.numeric_jacobian;
    let outside_shell = prepared.is_some_and(|p| {
        let d = (target.x * target.x + target.y * target.y + target.z * target.z).sqrt();
        d > p.outer_radius_mm() + options.pos_tol_mm
    });
    let outcome = solve_seed_with_fallback(
        model,
        prepared,
        target,
        &target_mat,
        seed,
        options,
        SolveMode {
            use_analytic,
            outside_shell,
        },
    )?;
    match outcome {
        SeedResult::Converged { solution, residual } => Ok((Some(solution), residual)),
        SeedResult::NotConverged {
            iterations,
            residual,
            faces,
        } => Err(IkError::NotConverged {
            iterations,
            pos_err_mm: residual.0,
            ori_err_deg: residual.1,
            faces,
        }),
    }
}

/// Analytic fast path with a local hybrid fallback for ambiguous models:
/// any seed that finishes without converging on the analytic path retries once
/// on the legacy numeric finite-difference Jacobian. Targets outside the
/// provably-unreachable outer sphere (`mode.outside_shell`) skip the retry:
/// no Jacobian can make such a target reachable.
fn solve_seed_with_fallback(
    model: &dyn KinematicModel,
    prepared: Option<&PreparedModel<'_>>,
    target: &Pose,
    target_mat: &pose::Mat4,
    seed: &[f64; 6],
    options: &IkOptions,
    mode: SolveMode,
) -> Result<SeedResult, IkError> {
    let first = solve_seed(model, prepared, target, target_mat, seed, options, mode)?;
    let retry_numeric = mode.use_analytic
        && !mode.outside_shell
        && prepared.is_some_and(|p| p.has_ambiguous_joints())
        && matches!(first, SeedResult::NotConverged { .. });
    if !retry_numeric {
        return Ok(first);
    }
    let retry = solve_seed(
        model,
        prepared,
        target,
        target_mat,
        seed,
        options,
        SolveMode {
            use_analytic: false,
            ..mode
        },
    );
    let Ok(retry) = retry else {
        // Numeric retry hit a kinematics error; keep the analytic outcome.
        return Ok(first);
    };
    if matches!(retry, SeedResult::Converged { .. }) {
        return Ok(retry);
    }
    if let (
        SeedResult::NotConverged {
            residual: first_res,
            ..
        },
        SeedResult::NotConverged {
            residual: retry_res,
            ..
        },
    ) = (&first, &retry)
        && residual_is_better(*retry_res, *first_res)
    {
        return Ok(retry);
    }
    Ok(first)
}

fn residual_is_better(a: (f64, f64), b: (f64, f64)) -> bool {
    a.0 < b.0 || (a.0 == b.0 && a.1 < b.1)
}

/// Outcome of one seed's damped-least-squares run.
///
/// Convention: iteration exhaustion / singular damping system / outer-shell
/// plateau are all explicitly `NotConverged`; only FK failures surface as
/// `Err(IkError)` (currently `Kinematics`). The fallback layer keys off this
/// enum rather than inspecting residual magnitude.
#[derive(Debug, Clone, PartialEq)]
enum SeedResult {
    Converged {
        solution: IkSolution,
        residual: (f64, f64),
    },
    NotConverged {
        iterations: usize,
        residual: (f64, f64),
        faces: Vec<SingularFace>,
    },
}

#[derive(Clone, Copy)]
struct SolveMode {
    use_analytic: bool,
    outside_shell: bool,
}

/// Only used to short-circuit an outside-shell plateau: a target already proven
/// beyond the safe outer sphere whose residual stops changing for two
/// iterations is unreachable. This factor is **not** a convergence or fallback
/// criterion (non-convergence is represented explicitly by [`SeedResult`]).
const OUTSIDE_SHELL_PLATEAU_FACTOR: f64 = 10.0;

fn solve_seed(
    model: &dyn KinematicModel,
    prepared: Option<&PreparedModel<'_>>,
    target: &Pose,
    target_mat: &pose::Mat4,
    seed: &[f64; 6],
    options: &IkOptions,
    mode: SolveMode,
) -> Result<SeedResult, IkError> {
    let mut q = *seed;
    let mut last = (f64::INFINITY, f64::INFINITY);
    let mut prev_resid: Option<(f64, f64)> = None;
    let mut plateau_count = 0usize;
    for iteration in 0..options.max_iterations {
        let (r, pos_err, ori_err, jac) = if let Some(prep) = prepared
            && mode.use_analytic
        {
            let (tcp, linear, angular) = prep.tcp_with_jacobian(&q)?;
            let current = Pose::from_mat4(&tcp);
            let (info, rc) =
                residual_from_pose_with_mat(&current, target, target_mat, options.ori_weight_mm);
            let jac = if info.degenerate {
                numeric_jacobian(model, prepared, target, target_mat, &q, options, &info.r)?
            } else {
                analytic_jacobian(&rc, info.phi, &linear, &angular, options.ori_weight_mm)
            };
            (info.r, info.pos_err, info.ori_err, jac)
        } else {
            let current = if let Some(prep) = prepared {
                let tcp = prep.tcp(&q)?;
                Pose::from_mat4(&tcp)
            } else {
                model.tcp_pose(&q)?
            };
            let info = residual_from_pose(&current, target, target_mat, options.ori_weight_mm);
            let jac = numeric_jacobian(model, prepared, target, target_mat, &q, options, &info.r)?;
            (info.r, info.pos_err, info.ori_err, jac)
        };
        last = (pos_err, ori_err);
        if mode.outside_shell && pos_err > options.pos_tol_mm * OUTSIDE_SHELL_PLATEAU_FACTOR {
            let same = prev_resid.is_some_and(|(pp, po)| {
                (pos_err - pp).abs() <= 1e-12 * pos_err.abs().max(1.0)
                    && (ori_err - po).abs() <= 1e-12 * ori_err.abs().max(1.0)
            });
            if same {
                plateau_count += 1;
                if plateau_count >= 2 {
                    return Ok(SeedResult::NotConverged {
                        iterations: iteration,
                        residual: (pos_err, ori_err),
                        faces: classify_singular_faces_for(
                            model.wrist_topology(),
                            &q,
                            model.geometry("elbow_angle_deg", &q),
                            SINGULAR_TOL_DEG,
                        ),
                    });
                }
            } else {
                plateau_count = 0;
            }
            prev_resid = Some((pos_err, ori_err));
        }
        if pos_err <= options.pos_tol_mm && ori_err <= options.ori_tol_deg {
            // 收敛后先归一化到 (-180, 180]：多圈解（±360k）在真机上与单圈解等价，
            // 不归一化会让「11858°」这类解污染去重、限位判断与输出。
            let mut joints = q;
            for v in joints.iter_mut() {
                *v = crate::normalize_deg(*v);
            }
            return Ok(SeedResult::Converged {
                solution: IkSolution {
                    joints,
                    pos_err_mm: pos_err,
                    ori_err_deg: ori_err,
                    iterations: iteration,
                },
                residual: (pos_err, ori_err),
            });
        }
        // 阻尼最小二乘：(JᵀJ + λ²I) Δq = -Jᵀ r
        let mut a = [[0.0f64; 6]; 6];
        let mut b = [0.0f64; 6];
        for i in 0..6 {
            for j in 0..6 {
                a[i][j] = (0..6).map(|k| jac[k][i] * jac[k][j]).sum();
            }
            a[i][i] += options.damping * options.damping;
            b[i] = -(0..6).map(|k| jac[k][i] * r[k]).sum::<f64>();
        }
        let Some(dq) = solve6(a, b) else {
            return Ok(SeedResult::NotConverged {
                iterations: iteration,
                residual: (pos_err, ori_err),
                faces: Vec::new(),
            });
        };
        for i in 0..6 {
            q[i] += dq[i];
        }
    }
    Ok(SeedResult::NotConverged {
        iterations: options.max_iterations,
        residual: last,
        faces: classify_singular_faces_for(
            model.wrist_topology(),
            &q,
            model.geometry("elbow_angle_deg", &q),
            SINGULAR_TOL_DEG,
        ),
    })
}

/// 残差向量 `[dx, dy, dz, wx, wy, wz]` (position mm; orientation = axis-angle * ori_weight_mm).
fn residual(
    model: &dyn KinematicModel,
    target: &Pose,
    target_mat: &pose::Mat4,
    q: &[f64; 6],
    options: &IkOptions,
) -> Result<([f64; 6], f64, f64), IkError> {
    let current = model.tcp_pose(q)?;
    let info = residual_from_pose(&current, target, target_mat, options.ori_weight_mm);
    Ok((info.r, info.pos_err, info.ori_err))
}

struct ResidualInfo {
    r: [f64; 6],
    pos_err: f64,
    ori_err: f64,
    phi: [f64; 3],
    degenerate: bool,
}

fn residual_from_pose(
    current: &Pose,
    target: &Pose,
    target_mat: &pose::Mat4,
    ori_weight: f64,
) -> ResidualInfo {
    residual_from_pose_with_mat(current, target, target_mat, ori_weight).0
}

/// Same residual plus the WPR→Mat4 result, so the analytic path converts the
/// pose to a matrix only once per iteration (the residual itself is unchanged).
fn residual_from_pose_with_mat(
    current: &Pose,
    target: &Pose,
    target_mat: &pose::Mat4,
    ori_weight: f64,
) -> (ResidualInfo, pose::Mat4) {
    let pos_err = ((current.x - target.x).powi(2)
        + (current.y - target.y).powi(2)
        + (current.z - target.z).powi(2))
    .sqrt();
    let rc = current.to_mat4();
    let ori_err = pose::rotation_angle_deg_mat(&rc, target_mat);
    let rel = pose::mat4_mul(pose::inverse_rigid(&rc), *target_mat);
    let ax = [
        rel[2][1] - rel[1][2],
        rel[0][2] - rel[2][0],
        rel[1][0] - rel[0][1],
    ];
    let sin = 0.5 * (ax[0] * ax[0] + ax[1] * ax[1] + ax[2] * ax[2]).sqrt();
    let cos = ((rel[0][0] + rel[1][1] + rel[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let angle = sin.atan2(cos);
    let degenerate = sin.abs() < 1e-9;
    let (k0, k1, k2) = if sin.abs() < 1e-12 {
        (0.0, 0.0, 0.0)
    } else {
        (
            ax[0] / (2.0 * sin),
            ax[1] / (2.0 * sin),
            ax[2] / (2.0 * sin),
        )
    };
    let r = [
        current.x - target.x,
        current.y - target.y,
        current.z - target.z,
        ori_weight * k0 * angle,
        ori_weight * k1 * angle,
        ori_weight * k2 * angle,
    ];
    (
        ResidualInfo {
            r,
            pos_err,
            ori_err,
            phi: [k0 * angle, k1 * angle, k2 * angle],
            degenerate,
        },
        rc,
    )
}

fn numeric_jacobian(
    model: &dyn KinematicModel,
    prepared: Option<&PreparedModel<'_>>,
    target: &Pose,
    target_mat: &pose::Mat4,
    q: &[f64; 6],
    options: &IkOptions,
    r: &[f64; 6],
) -> Result<[[f64; 6]; 6], IkError> {
    let h = 0.01;
    let mut jac = [[0.0f64; 6]; 6];
    for col in 0..6 {
        let mut probe = *q;
        probe[col] += h;
        let r_probe = if let Some(prep) = prepared {
            let tcp = prep.tcp(&probe)?;
            let current = Pose::from_mat4(&tcp);
            residual_from_pose(&current, target, target_mat, options.ori_weight_mm).r
        } else {
            residual(model, target, target_mat, &probe, options)?.0
        };
        for row in 0..6 {
            jac[row][col] = (r_probe[row] - r[row]) / h;
        }
    }
    Ok(jac)
}

fn analytic_jacobian(
    rc: &pose::Mat4,
    phi: [f64; 3],
    linear_base: &[[f64; 3]; 6],
    angular_base: &[[f64; 3]; 6],
    ori_weight: f64,
) -> [[f64; 6]; 6] {
    const DEG_PER_RAD: f64 = std::f64::consts::PI / 180.0;
    let theta2 = phi[0] * phi[0] + phi[1] * phi[1] + phi[2] * phi[2];
    let theta = theta2.sqrt();
    let c2 = if theta < 1e-4 {
        1.0 / 12.0 + theta2 / 720.0
    } else {
        let half = 0.5 * theta;
        let cot_half = half.cos() / half.sin();
        1.0 / theta2 - cot_half / (2.0 * theta)
    };
    let cross = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let mut jac = [[0.0f64; 6]; 6];
    for col in 0..6 {
        let lin = linear_base[col];
        jac[0][col] = lin[0] * DEG_PER_RAD;
        jac[1][col] = lin[1] * DEG_PER_RAD;
        jac[2][col] = lin[2] * DEG_PER_RAD;
        let ang = angular_base[col];
        let w_local = [
            rc[0][0] * ang[0] + rc[1][0] * ang[1] + rc[2][0] * ang[2],
            rc[0][1] * ang[0] + rc[1][1] * ang[1] + rc[2][1] * ang[2],
            rc[0][2] * ang[0] + rc[1][2] * ang[1] + rc[2][2] * ang[2],
        ];
        let pxw = cross(phi, w_local);
        let pxpxw = cross(phi, pxw);
        let dlog = [
            w_local[0] - 0.5 * pxw[0] + c2 * pxpxw[0],
            w_local[1] - 0.5 * pxw[1] + c2 * pxpxw[1],
            w_local[2] - 0.5 * pxw[2] + c2 * pxpxw[2],
        ];
        let scale = -ori_weight * DEG_PER_RAD;
        jac[3][col] = scale * dlog[0];
        jac[4][col] = scale * dlog[1];
        jac[5][col] = scale * dlog[2];
    }
    jac
}

/// 确定性种子网格：零位 + 每根轴一圈 `seed_step_deg` 偏移，取前 `max_seeds` 个。
pub fn seed_grid(options: &IkOptions) -> Vec<[f64; 6]> {
    let mut seeds: Vec<[f64; 6]> = Vec::new();
    // 额外种子优先（按构型选解时用）
    seeds.extend(options.extra_seeds.iter().copied());
    seeds.push([0.0; 6]);
    let step = options.seed_step_deg;
    if step.abs() > 1e-9 {
        // 单轴种子：按「离零位的层数」由近到远排（k = 1..=seed_levels）。
        // 先近后远 ⇒ 小 `max_seeds` 也先拿到最该试的种子。
        for level in 1..=options.seed_levels.max(1) {
            let offset = step * level as f64;
            if offset.abs() > 180.0 {
                break; // 超过半圈与「−offset 等价」，不再加新点
            }
            for axis in 0..6 {
                for sign in [1.0, -1.0] {
                    let mut s = [0.0; 6];
                    s[axis] = sign * offset;
                    seeds.push(s);
                }
            }
        }
        // 成对偏移（对付需要两根轴同时离开零位才收敛的构型）
        for a in 0..6 {
            for b in (a + 1)..6 {
                let mut s = [0.0; 6];
                s[a] = step;
                s[b] = -step;
                seeds.push(s);
            }
        }
    }
    seeds.truncate(options.max_seeds.max(1));
    seeds
}

/// 关节角是否落在限位内（带 1e-9 容差，避免恰好等于边界被判出界）。
fn within_limits(joints: &[f64; 6], limits: [[f64; 2]; 6]) -> bool {
    (0..6).all(|i| joints[i] >= limits[i][0] - 1e-9 && joints[i] <= limits[i][1] + 1e-9)
}

fn joint_distance_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| {
            let d = (a[i] - b[i]).rem_euclid(360.0);
            let d = if d > 180.0 { 360.0 - d } else { d };
            d * d
        })
        .sum::<f64>()
        .sqrt()
}

/// 6×6 线性方程组（部分主元高斯消元）。奇异返回 `None`。
fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> Option<[f64; 6]> {
    for col in 0..6 {
        let mut pivot = col;
        for row in (col + 1)..6 {
            if a[row][col].abs() > a[pivot][col].abs() {
                pivot = row;
            }
        }
        if a[pivot][col].abs() < 1e-14 {
            return None;
        }
        a.swap(col, pivot);
        b.swap(col, pivot);
        let d = a[col][col];
        for cell in a[col].iter_mut().skip(col) {
            *cell /= d;
        }
        b[col] /= d;
        let pivot_row = a[col];
        for row in 0..6 {
            if row == col {
                continue;
            }
            let f = a[row][col];
            if f == 0.0 {
                continue;
            }
            for (dst, src) in a[row].iter_mut().zip(pivot_row.iter()).skip(col) {
                *dst -= f * src;
            }
            b[row] -= f * b[col];
        }
    }
    Some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fk;
    use crate::model::{Link, PxyzRxyz, RobotModel};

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

    /// 6 轴合成臂：J1 绕基座 Z，其余 5 轴同一点堆叠（纯粹为了验证求解器）。
    /// 零位放置是**绝对**的，所以后续轴沿用同一放置，避免把位移抵消掉。
    fn synth6() -> RobotModel {
        let at = |px: f64, pz: f64| PxyzRxyz {
            px,
            pz,
            ..PxyzRxyz::default()
        };
        RobotModel {
            name: "SYNTH6".into(),
            cad_file: "synth6-3d.csb".into(),
            parallel_crank: None,
            links: vec![
                link("LinkBase", -1, PxyzRxyz::default()),
                link("Axis1", 0, PxyzRxyz::default()),
                link("Axis2", 1, at(800.0, 0.0)),
                link("Axis3", 2, at(800.0, 400.0)),
                // 腕部三轴共点但轴向不同（rx/rz 改局部 z 方向），否则轴间冗余、
                // 锁死一根轴也能用另一根补上（第一版测试就是这么被发现的）。
                link(
                    "Axis4",
                    3,
                    PxyzRxyz {
                        px: 1200.0,
                        pz: 400.0,
                        ..PxyzRxyz::default()
                    },
                ),
                link(
                    "Axis5",
                    4,
                    PxyzRxyz {
                        px: 1200.0,
                        pz: 400.0,
                        rx: 90.0,
                        ..PxyzRxyz::default()
                    },
                ),
                link(
                    "Axis6",
                    5,
                    PxyzRxyz {
                        px: 1200.0,
                        pz: 400.0,
                        rx: 90.0,
                        rz: 90.0,
                        ..PxyzRxyz::default()
                    },
                ),
            ],
            rods: vec![],
        }
    }
    /// **P350iA_45「假不可达」的回归钉**（2026-12-09）。
    ///
    /// 现象：长臂 6 轴机型从 `kin fk` 拿到的**保留 3 位小数的位姿**，反解残差卡在
    /// 4.4e-4 mm（判据 `pos_tol_mm = 1e-4`）⇒ 冒烟门报 `unreachable`。
    /// 根因不在求解器：def 的 `LinkBase` 写成自闭合 `<UnitLink ... />`，解析器把它后面
    /// 第一个 `</UnitLink>`（`Axis1` 的）当成它的闭合 ⇒ `Axis1` 被吞掉、J1 不参与 FK，
    /// 模型实际只有 5 自由度 ⇒ 任何一般位姿都**真的**够不着。
    ///
    /// 本测试用**合成** def（数值自造，不含厂商数据）钉住三件事：
    /// 1. 自闭合 `LinkBase` + 6 个关节节 ⇒ 7 个节全在、`joint_count()==6`、J1 真的动位姿；
    /// 2. 同一 pose（FK 出、按 3 位小数取整，与冒烟门同口径）必须解出解；
    /// 3. 解出的解 `pos_err_mm <= pos_tol_mm` 且 `ori_err_deg <= ori_tol_deg`——
    ///    **判据阈值一个都没有放宽**（这里用的是 `IkOptions::default()`）。
    const SELF_CLOSING_6R: &str = r#"<RobotCadFolder>
  <RobotCadFile CadFileName="SC6R-3d.csb" Name="SC 6R SYNTH">
    <RobotUnit>
      <UnitLink Name="LinkBase" CadUnitIndex="0" PxyzRxyzIndex="-1" JointAxisIndex="-1" NegDirection="False" CollisionGroup="True" />
      <UnitLink Name="Axis1" CadUnitIndex="1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzByPreMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPreMul>
        <PxyzRxyzByPostMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPostMul>
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Rz="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" CadUnitIndex="2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="1300" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis3" CadUnitIndex="3" PxyzRxyzIndex="5" JointAxisIndex="2" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="1300" Pz="700" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis4" CadUnitIndex="4" PxyzRxyzIndex="5" JointAxisIndex="3" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2200" Pz="700" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis5" CadUnitIndex="5" PxyzRxyzIndex="5" JointAxisIndex="4" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2200" Pz="700" Rx="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis6" CadUnitIndex="6" PxyzRxyzIndex="5" JointAxisIndex="5" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2200" Pz="700" Rx="90" Rz="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>"#;

    #[test]
    fn def_written_long_arm_solves_a_three_decimal_pose_within_tolerance() {
        let model = crate::model::parse_robot_def(SELF_CLOSING_6R).expect("synthetic 6R def");
        assert_eq!(model.links.len(), 7, "自闭合 LinkBase + 6 关节节 ⇒ 7 个节");
        assert_eq!(model.joint_count(), 6);
        let moved = {
            let a = fk::forward(&model, &[10.0, 20.0, 30.0, 40.0, 50.0, 60.0])
                .expect("fk")
                .tcp_pose();
            let b = fk::forward(&model, &[40.0, 20.0, 30.0, 40.0, 50.0, 60.0])
                .expect("fk")
                .tcp_pose();
            ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
        };
        assert!(moved > 100.0, "J1 转 30° 只动了 {moved:.3} mm ⇒ J1 没进链");

        let raw = fk::forward(&model, &[10.0, 20.0, 30.0, 40.0, 50.0, 60.0])
            .expect("fk")
            .tcp_pose();
        // 与 `scripts/model_smoke.sh` 同口径：`kin fk` 打印后按 3 位小数回灌
        let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
        let target = Pose::new(
            r3(raw.x),
            r3(raw.y),
            r3(raw.z),
            r3(raw.w),
            r3(raw.p),
            r3(raw.r),
        );
        let opts = IkOptions::default();
        let sols = solve(&model, &target, &opts).unwrap_or_else(|e| {
            panic!("3 位小数的位姿必须可解（旧 bug 下这里是 Unreachable）：{e}")
        });
        assert!(!sols.is_empty(), "必须至少一个解");
        let best = &sols[0];
        assert!(
            best.pos_err_mm <= opts.pos_tol_mm,
            "pos_err={:.3e} 超过判据 {:.3e} mm",
            best.pos_err_mm,
            opts.pos_tol_mm
        );
        assert!(
            best.ori_err_deg <= opts.ori_tol_deg,
            "ori_err={:.3e} 超过判据 {:.3e} deg",
            best.ori_err_deg,
            opts.ori_tol_deg
        );
        // 解出来的关节角喂回 FK，必须真的落在目标上（不靠残差自证）
        let back = fk::forward(&model, &best.joints).expect("fk").tcp_pose();
        let d = ((back.x - target.x).powi(2)
            + (back.y - target.y).powi(2)
            + (back.z - target.z).powi(2))
        .sqrt();
        assert!(d <= opts.pos_tol_mm, "FK 回代偏差 {d:.3e} mm 超判据");
    }

    #[test]
    fn seed_grid_covers_multiple_levels_and_respects_max_seeds() {
        let mut opts = IkOptions::default();
        // 默认：零位 + 5 层单轴（±30..±150）+ 成对 ⇒ 76 颗
        let seeds = seed_grid(&opts);
        assert!(
            seeds.len() > 28,
            "种子网格必须比旧的 28 颗密：{}",
            seeds.len()
        );
        assert!(seeds.contains(&[0.0; 6]), "零位种子必须在");
        // 单轴层：±30 / ±60 / ±90 / ±120 / ±150 各 6 根轴 ⇒ 60 颗
        for level in 1..=5 {
            let offset = 30.0 * level as f64;
            assert!(
                seeds.iter().any(|s| s[2] == offset),
                "缺第 {level} 层单轴种子（{offset}°）"
            );
        }
        // max_seeds 真正生效（截断）
        opts.max_seeds = 5;
        assert_eq!(seed_grid(&opts).len(), 5);
        opts.max_seeds = 200;
        assert_eq!(
            seed_grid(&opts).len(),
            seeds.len(),
            "网格就这么多，调大上限不该变多"
        );
    }

    #[test]
    fn roundtrip_recovers_the_joint_angles_it_generated() {
        let model = synth6();
        let target_j = [10.0, 12.0, -8.0, 5.0, -6.0, 20.0];
        let target = fk::forward(&model, &target_j).expect("fk").tcp_pose();
        let opts = IkOptions {
            max_seeds: 12,
            ..IkOptions::default()
        };
        let sols = solve(&model, &target, &opts).expect("must find a solution");
        assert!(!sols.is_empty());
        let best = &sols[0];
        assert!(best.pos_err_mm <= opts.pos_tol_mm * 10.0, "{best:?}");
        assert!(best.ori_err_deg <= opts.ori_tol_deg * 10.0, "{best:?}");
        // 解出来的关节角喂回 FK，必须落在目标上（不要求与种子角度逐位相同）
        let back = fk::forward(&model, &best.joints).expect("fk").tcp_pose();
        assert!((back.x - target.x).abs() < 1e-2, "{back:?} vs {target:?}");
        assert!((back.y - target.y).abs() < 1e-2);
        assert!((back.z - target.z).abs() < 1e-2);
    }

    #[test]
    fn unreachable_target_reports_best_residual_not_a_fake_solution() {
        let model = synth6();
        let far = Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let err = solve(&model, &far, &IkOptions::default()).expect_err("must fail");
        match err {
            IkError::Unreachable { best_pos_mm, .. } => assert!(best_pos_mm > 100.0),
            other => panic!("expected Unreachable, got {other:?}"),
        }
    }

    #[test]
    fn joint_limits_are_respected() {
        let model = synth6();
        let target_j = [0.0, 0.0, 0.0, 0.0, 0.0, 30.0];
        let target = fk::forward(&model, &target_j).expect("fk").tcp_pose();
        let opts = IkOptions {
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
        // J1/J6 被锁死在 0，目标却要 J6=30° → 不可能收敛，不许返回假解
        assert!(solve(&model, &target, &opts).is_err());
    }

    #[test]
    fn seeds_are_deterministic_and_bounded() {
        let opts = IkOptions {
            max_seeds: 5,
            ..IkOptions::default()
        };
        let a = seed_grid(&opts);
        let b = seed_grid(&opts);
        assert_eq!(a, b, "种子必须可复现");
        assert_eq!(a.len(), 5);
        assert_eq!(a[0], [0.0; 6], "第一个种子永远是零位");
    }

    #[test]
    fn solve6_solves_a_known_system() {
        let mut a = [[0.0f64; 6]; 6];
        for (i, row) in a.iter_mut().enumerate() {
            row[i] = (i + 1) as f64;
        }
        let b = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let x = solve6(a, b).expect("diagonal system");
        for i in 0..6 {
            assert!((x[i] - b[i] / (i as f64 + 1.0)).abs() < 1e-12);
        }
        // 奇异矩阵
        assert!(solve6([[0.0; 6]; 6], b).is_none());
    }
}

#[cfg(test)]
mod singular_tests {
    use super::*;

    /// 判据必须**用几何量**分开两个腕部奇异面：J5≈0 定 `J4+J6`、J5≈±180 定 `J4−J6`。
    ///
    /// 这两个面在数值求解器里表现一样（都压不下残差），只有几何判据能区分——
    /// 而它们要**放开的方向不同**（和 vs 差）⇒ 分类错了就等于给错处方。
    #[test]
    fn wrist_poles_are_split_by_the_sign_of_cos_j5() {
        // J5 = 0 ⇒ J4/J6 同向 ⇒ 只有和固定
        let f =
            classify_singular_faces(&[0.0, 30.0, 20.0, 10.0, 0.0, 40.0], None, SINGULAR_TOL_DEG);
        assert!(f.contains(&SingularFace::WristPoleZero), "{f:?}");
        assert!(!f.contains(&SingularFace::WristPolePi), "{f:?}");

        // J5 = 180（-180 是同一个面）⇒ J4/J6 反向 ⇒ 只有差固定
        for j5 in [180.0, -180.0, 179.8] {
            let f =
                classify_singular_faces(&[0.0, 30.0, 20.0, 10.0, j5, 40.0], None, SINGULAR_TOL_DEG);
            assert!(
                f.contains(&SingularFace::WristPolePi),
                "J5={j5} 必须判成 pi 面：{f:?}"
            );
            assert!(!f.contains(&SingularFace::WristPoleZero), "{f:?}");
        }

        // 远离奇异 ⇒ 一个面都不该命中
        let f =
            classify_singular_faces(&[0.0, 30.0, 20.0, 10.0, 45.0, 40.0], None, SINGULAR_TOL_DEG);
        assert!(f.is_empty(), "J5=45 不该判成奇异：{f:?}");
    }

    /// 腕部奇异的两个面都**只丢一个自由度**，且耦合的是 [J4, J6]。
    #[test]
    fn wrist_pole_faces_couple_j4_and_j6() {
        for face in [SingularFace::WristPoleZero, SingularFace::WristPolePi] {
            assert_eq!(face.coupled_joints(), Some([3, 5]), "{face:?}");
            assert_eq!(face.lost_dof(), 1, "{face:?}");
        }
        // 肘部奇异不是「关节组合」歧义，而是沿臂方向的连续解
        assert_eq!(SingularFace::ElbowExtended.coupled_joints(), None);
        assert_eq!(SingularFace::ElbowFolded.coupled_joints(), None);
    }

    /// 肘奇异必须**用模型给的肘角**判，不能只看 J3≈0。
    ///
    /// M-900iB 的 J2 是四杆：J3=0 时手臂未必伸直（实测 def 链差 163mm）。
    #[test]
    fn elbow_faces_use_the_model_quantity_not_a_joint_angle_proxy() {
        // J3=0 但模型说肘角 90°（臂是弯的）⇒ 不该判成肘奇异
        let f = classify_singular_faces(
            &[0.0, 0.0, 0.0, 0.0, 45.0, 0.0],
            Some(90.0),
            SINGULAR_TOL_DEG,
        );
        assert!(f.is_empty(), "肘角 90° 不是奇异：{f:?}");

        // 模型说肘角 ≈0（完全伸展）⇒ 判伸展
        let f = classify_singular_faces(
            &[0.0, 0.0, 0.0, 0.0, 45.0, 0.0],
            Some(0.2),
            SINGULAR_TOL_DEG,
        );
        assert!(f.contains(&SingularFace::ElbowExtended), "{f:?}");

        // 模型说肘角 ≈180（完全折叠）⇒ 判折叠
        let f = classify_singular_faces(
            &[0.0, 0.0, 0.0, 0.0, 45.0, 0.0],
            Some(-179.8),
            SINGULAR_TOL_DEG,
        );
        assert!(f.contains(&SingularFace::ElbowFolded), "{f:?}");

        // 不给肘角 ⇒ 只判腕部，**不猜**肘部
        let f = classify_singular_faces(&[0.0, 0.0, 0.0, 0.0, 45.0, 0.0], None, SINGULAR_TOL_DEG);
        assert!(f.is_empty(), "没给肘角时不许猜肘奇异：{f:?}");
    }

    /// 多个面可以同时命中（肩/腕同时奇异是真实存在的姿态）。
    #[test]
    fn several_faces_can_apply_at_once() {
        let f =
            classify_singular_faces(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0], Some(0.1), SINGULAR_TOL_DEG);
        assert!(f.contains(&SingularFace::WristPoleZero), "{f:?}");
        assert!(f.contains(&SingularFace::ElbowExtended), "{f:?}");
        assert_eq!(f.len(), 2, "{f:?}");
    }

    /// `NotConverged` 的 Display 必须把面写出来（否则「不收敛」还是糊涂账）。
    #[test]
    fn the_not_converged_message_names_the_face() {
        let e = IkError::NotConverged {
            iterations: 200,
            pos_err_mm: 12.0,
            ori_err_deg: 3.0,
            faces: vec![SingularFace::WristPoleZero],
        };
        let msg = e.to_string();
        assert!(msg.contains("wrist_pole_j5_zero"), "{msg}");
        assert!(msg.contains("release the DOF"), "{msg}");

        // 不在任何面上 ⇒ 必须说「病态」而不是甩锅给奇异
        let e2 = IkError::NotConverged {
            iterations: 200,
            pos_err_mm: 12.0,
            ori_err_deg: 3.0,
            faces: Vec::new(),
        };
        assert!(e2.to_string().contains("ill-conditioned"), "{e2}");
    }
}

#[cfg(test)]
mod jac_verify_tests {
    use super::*;
    use crate::fk::{self, PreparedModel};
    use crate::model::{Link, ParallelLink, PxyzRxyz, RobotModel};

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

    fn synth(parallel: bool) -> RobotModel {
        let at = |px: f64, pz: f64| PxyzRxyz {
            px,
            pz,
            ..PxyzRxyz::default()
        };
        let mut links = vec![
            link("LinkBase", -1, PxyzRxyz::default()),
            link("Axis1", 0, PxyzRxyz::default()),
            link("Axis2", 1, at(800.0, 0.0)),
            link("Axis3", 2, at(800.0, 400.0)),
            link("Axis4", 3, at(1200.0, 400.0)),
            link(
                "Axis5",
                4,
                PxyzRxyz {
                    px: 1200.0,
                    pz: 400.0,
                    rx: 90.0,
                    ..PxyzRxyz::default()
                },
            ),
            link(
                "Axis6",
                5,
                PxyzRxyz {
                    px: 1200.0,
                    pz: 400.0,
                    rx: 90.0,
                    rz: 90.0,
                    ..PxyzRxyz::default()
                },
            ),
        ];
        if parallel {
            links[3].parallel_link = Some(ParallelLink {
                joint_axis_index: 1,
                neg_direction: false,
                offset_angle_deg: 0.0,
            });
        }
        RobotModel {
            name: "J".into(),
            cad_file: "j.csb".into(),
            parallel_crank: if parallel {
                Some([1000.0, 0.0, 0.0])
            } else {
                None
            },
            links,
            rods: vec![],
        }
    }

    fn check_jac(model: &RobotModel) {
        let q = [11.0, 22.0, -13.0, 31.0, -27.0, 19.0];
        let target_q = [18.0, 9.0, 7.0, -15.0, 12.0, 33.0];
        let target = fk::forward(model, &target_q).unwrap().tcp_pose();
        let target_mat = target.to_mat4();
        let prep = PreparedModel::new(model);
        let (tcp, lin, ang) = prep.tcp_with_jacobian(&q).unwrap();
        assert_eq!(tcp, fk::forward_tcp(model, &q).unwrap());
        let current = Pose::from_mat4(&tcp);
        let info = residual_from_pose(&current, &target, &target_mat, 500.0);
        let analytic = analytic_jacobian(&current.to_mat4(), info.phi, &lin, &ang, 500.0);
        let mut central = [[0.0f64; 6]; 6];
        let h = 1e-5;
        for col in 0..6 {
            let mut qp = q;
            qp[col] += h;
            let mut qm = q;
            qm[col] -= h;
            let tp = prep.tcp(&qp).unwrap();
            let tm = prep.tcp(&qm).unwrap();
            let rp = residual_from_pose(&Pose::from_mat4(&tp), &target, &target_mat, 500.0).r;
            let rm = residual_from_pose(&Pose::from_mat4(&tm), &target, &target_mat, 500.0).r;
            for row in 0..6 {
                central[row][col] = (rp[row] - rm[row]) / (2.0 * h);
            }
        }
        for r in 0..6 {
            for c in 0..6 {
                let diff = (analytic[r][c] - central[r][c]).abs();
                let cabs = central[r][c].abs();
                if cabs >= 1.0 {
                    assert!(
                        diff / cabs < 1e-6,
                        "r={r} c={c} central={} ana={}",
                        central[r][c],
                        analytic[r][c]
                    );
                } else {
                    assert!(
                        diff < 1e-5,
                        "r={r} c={c} central={} ana={}",
                        central[r][c],
                        analytic[r][c]
                    );
                }
            }
        }
    }

    #[test]
    fn analytic_jacobian_matches_central_diff() {
        check_jac(&synth(false));
        check_jac(&synth(true));
    }

    #[test]
    fn analytic_jacobian_matches_central_diff_on_ambiguous_wrist_1000_poses() {
        // 合成球形腕（仓库夹具，无厂商数据）：J4/J6 共线，`has_ambiguous_joints` 为真。
        let m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_spherical-3d.def"
        ))
        .expect("synthetic spherical wrist def");
        let prep = PreparedModel::new(&m);
        assert!(
            prep.has_ambiguous_joints(),
            "球腕夹具 J4/J6 共线，必须被标成歧义机型"
        );
        assert!(
            prep.ambiguous_groups()
                .iter()
                .any(|g| g == &vec![3usize, 5usize]),
            "歧义组应为 [3, 5]"
        );
        let target_q = [12.0, 23.0, -14.0, 31.0, 27.0, 19.0];
        let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
        let target_mat = target.to_mat4();
        let mut state = 0x9e3779b97f4a7c15u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 11) as f64 / ((1u64 << 53) as f64)) * 2.0 - 1.0
        };
        let h = 1e-5;
        for pose_idx in 0..1000u32 {
            let mut q = [0.0f64; 6];
            for v in &mut q {
                *v = next() * 170.0;
            }
            // 显式覆盖奇异面本身（J5=0 / ±180）与近奇异区。
            match pose_idx % 10 {
                0 => q[4] = 0.0,
                1 => q[4] = 180.0,
                2 => q[4] = 0.2,
                _ => {}
            }
            let (tcp, lin, ang) = prep.tcp_with_jacobian(&q).unwrap();
            let current = Pose::from_mat4(&tcp);
            let info = residual_from_pose(&current, &target, &target_mat, 500.0);
            let analytic = analytic_jacobian(&current.to_mat4(), info.phi, &lin, &ang, 500.0);
            let mut central = [[0.0f64; 6]; 6];
            for col in 0..6 {
                let mut qp = q;
                qp[col] += h;
                let mut qm = q;
                qm[col] -= h;
                let tp = prep.tcp(&qp).unwrap();
                let tm = prep.tcp(&qm).unwrap();
                let rp = residual_from_pose(&Pose::from_mat4(&tp), &target, &target_mat, 500.0).r;
                let rm = residual_from_pose(&Pose::from_mat4(&tm), &target, &target_mat, 500.0).r;
                for row in 0..6 {
                    central[row][col] = (rp[row] - rm[row]) / (2.0 * h);
                }
            }
            for r in 0..6 {
                for c in 0..6 {
                    let diff = (analytic[r][c] - central[r][c]).abs();
                    let cabs = central[r][c].abs();
                    if cabs >= 1.0 {
                        assert!(
                            diff / cabs < 1e-6,
                            "pose {pose_idx} r={r} c={c} central={} ana={}",
                            central[r][c],
                            analytic[r][c]
                        );
                    } else {
                        assert!(
                            diff < 1e-5,
                            "pose {pose_idx} r={r} c={c} central={} ana={}",
                            central[r][c],
                            analytic[r][c]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ambiguous_wrist_solves_with_analytic_and_numeric_paths() {
        let m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_spherical-3d.def"
        ))
        .expect("synthetic spherical wrist def");
        for target_q in [
            [10.0, 20.0, -15.0, 30.0, 0.0, 40.0],
            [20.0, 15.0, -10.0, 12.0, 45.0, 33.0],
        ] {
            let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
            let analytic = solve(&m, &target, &IkOptions::default()).unwrap();
            let numeric = solve(
                &m,
                &target,
                &IkOptions {
                    numeric_jacobian: true,
                    ..IkOptions::default()
                },
            )
            .unwrap();
            assert!(
                !analytic.is_empty(),
                "analytic path must solve {target_q:?}"
            );
            assert!(!numeric.is_empty(), "numeric path must solve {target_q:?}");
        }
    }

    #[test]
    fn outer_radius_bound_contains_all_sampled_tcp() {
        let m = synth(true);
        let prep = PreparedModel::new(&m);
        let bound = prep.outer_radius_mm();
        assert!(bound.is_finite() && bound > 0.0);
        let mut max_r = 0.0f64;
        for i in 0..200u32 {
            let q = [
                (i as f64) * 17.0,
                (i as f64) * 29.0,
                (i as f64) * 37.0,
                (i as f64) * 41.0,
                (i as f64) * 43.0,
                (i as f64) * 47.0,
            ];
            let t = fk::forward_tcp(&m, &q).unwrap();
            let p = crate::pose::translation(&t);
            let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            max_r = max_r.max(r);
        }
        assert!(max_r <= bound, "max_r={max_r} > bound={bound}");
    }

    fn max_axis_diff_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
        (0..6)
            .map(|i| {
                let d = (a[i] - b[i]).rem_euclid(360.0);
                if d > 180.0 { 360.0 - d } else { d }
            })
            .fold(0.0f64, f64::max)
    }

    #[test]
    fn legacy_numeric_and_analytic_solve_agree_on_unique_synthetic_roots() {
        // 用无歧义的 offset-wrist 合成夹具（J4/J6 平行但不共线 ⇒ 解集唯一可比）。
        // 恢复为**全 76 种子网格 `solve()` 逐根比对**，不再用共轴的 `synth(false)`
        // 假绿，也不再降级成单颗近邻种子 `solve_from`。
        let m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_offset-3d.def"
        ))
        .expect("synthetic offset wrist def");
        assert!(!PreparedModel::new(&m).has_ambiguous_joints());
        let opts = IkOptions::default();
        assert_eq!(seed_grid(&opts).len(), 76, "默认网格必须是 76 颗");
        let legacy = IkOptions {
            numeric_jacobian: true,
            ..IkOptions::default()
        };
        // 覆盖普通姿态与近 180° / 大关节角翻转姿态。
        let targets = [
            [12.0, 8.0, -6.0, 4.0, 5.0, 9.0],
            [-170.0, 35.0, 40.0, -150.0, -45.0, -160.0],
        ];
        const ROOT_TOL_DEG: f64 = 1e-3;
        for target_q in targets {
            let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
            let a = solve(&m, &target, &opts).unwrap();
            let b = solve(&m, &target, &legacy).unwrap();
            assert!(
                a.len() >= 4,
                "target {target_q:?} roots too few: {}",
                a.len()
            );
            assert_eq!(
                a.len(),
                b.len(),
                "target {target_q:?} root count mismatch analytic={} numeric={}",
                a.len(),
                b.len()
            );
            for sol in a.iter().chain(b.iter()) {
                assert!(sol.pos_err_mm <= opts.pos_tol_mm, "{target_q:?} {sol:?}");
                assert!(sol.ori_err_deg <= opts.ori_tol_deg, "{target_q:?} {sol:?}");
                let back = fk::forward(&m, &sol.joints).unwrap().tcp_pose();
                let dp = ((back.x - target.x).powi(2)
                    + (back.y - target.y).powi(2)
                    + (back.z - target.z).powi(2))
                .sqrt();
                let da = pose::rotation_angle_deg(&back, &target);
                assert!(dp <= opts.pos_tol_mm, "target {target_q:?} FK pos {dp}");
                assert!(da <= opts.ori_tol_deg, "target {target_q:?} FK ori {da}");
            }
            for sa in &a {
                let best = b
                    .iter()
                    .map(|sb| max_axis_diff_deg(&sa.joints, &sb.joints))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    best <= ROOT_TOL_DEG,
                    "target {target_q:?} analytic root {:?} drifts {best} deg from numeric roots",
                    sa.joints
                );
            }
            for sb in &b {
                let best = a
                    .iter()
                    .map(|sa| max_axis_diff_deg(&sa.joints, &sb.joints))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    best <= ROOT_TOL_DEG,
                    "target {target_q:?} numeric root {:?} drifts {best} deg from analytic roots",
                    sb.joints
                );
            }
        }
    }

    #[test]
    fn analytic_nonconvergence_seed_retries_numeric_on_ambiguous_model() {
        // 合成球腕夹具：J4/J6 共线（has_ambiguous_joints=true）。
        let m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_spherical-3d.def"
        ))
        .expect("synthetic spherical wrist def");
        let prep = PreparedModel::new(&m);
        assert!(prep.has_ambiguous_joints());
        let target_q = [
            -153.07993476690947,
            -31.039453679485575,
            122.9002193423499,
            153.93740418928977,
            0.2,
            115.88299400560501,
        ];
        let seed = [
            -63.50332352115155,
            28.125016714772755,
            83.69266541426897,
            17.129143397891802,
            0.0,
            69.90353798866796,
        ];
        let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
        let opts = IkOptions::default();
        let radius = (target.x * target.x + target.y * target.y + target.z * target.z).sqrt();
        assert!(
            radius < prep.outer_radius_mm() + opts.pos_tol_mm,
            "regression target must be inside the outer shell"
        );

        // Before the fix, this analytic attempt ended with pos_err > 10*pos_tol
        // and returned Ok((None, ...)) — bypassing solve_seed_with_fallback's
        // `Err(NotConverged)` retry condition.
        let direct = solve_seed(
            &m,
            Some(&prep),
            &target,
            &target.to_mat4(),
            &seed,
            &opts,
            SolveMode {
                use_analytic: true,
                outside_shell: false,
            },
        )
        .expect("analytic seed attempt must not hard-error");
        match &direct {
            SeedResult::NotConverged { residual, .. } => {
                assert!(
                    residual.0 > opts.pos_tol_mm * 10.0,
                    "this regression seed must hit the far-exhaustion branch: {residual:?}"
                );
            }
            other => panic!("regression seed must not converge analytically: {other:?}"),
        }

        // Fallback must retry numeric and produce a solution within tolerance.
        let via = solve_seed_with_fallback(
            &m,
            Some(&prep),
            &target,
            &target.to_mat4(),
            &seed,
            &opts,
            SolveMode {
                use_analytic: true,
                outside_shell: false,
            },
        )
        .expect("fallback attempt must not hard-error");
        let sol = match via {
            SeedResult::Converged { solution, residual } => {
                assert!(
                    residual.0 <= opts.pos_tol_mm && residual.1 <= opts.ori_tol_deg,
                    "fallback must satisfy tolerances: {residual:?}"
                );
                solution
            }
            other => panic!("numeric fallback should converge: {other:?}"),
        };
        assert!(sol.pos_err_mm <= opts.pos_tol_mm, "{sol:?}");
        assert!(sol.ori_err_deg <= opts.ori_tol_deg, "{sol:?}");
        let back = fk::forward(&m, &sol.joints).unwrap().tcp_pose();
        let d = ((back.x - target.x).powi(2)
            + (back.y - target.y).powi(2)
            + (back.z - target.z).powi(2))
        .sqrt();
        assert!(d <= opts.pos_tol_mm, "FK roundtrip residual {d}");

        // Public single-seed entry must now return a solution (was Ok(None)).
        let (public_sol, residual) =
            solve_from_with_residual(&m, &target, &seed, &opts).expect("public fallback");
        let public_sol = public_sol.expect("public single-seed fallback must return a solution");
        assert!(public_sol.pos_err_mm <= opts.pos_tol_mm, "{residual:?}");
        assert!(public_sol.ori_err_deg <= opts.ori_tol_deg, "{residual:?}");
    }

    #[test]
    fn converged_analytic_seed_does_not_run_numeric_fallback() {
        let m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_spherical-3d.def"
        ))
        .expect("synthetic spherical wrist def");
        let prep = PreparedModel::new(&m);
        assert!(prep.has_ambiguous_joints());
        let target_q = [12.0, 23.0, -14.0, 31.0, 27.0, 19.0];
        let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
        let opts = IkOptions::default();
        let mode = SolveMode {
            use_analytic: true,
            outside_shell: false,
        };
        let direct = solve_seed(
            &m,
            Some(&prep),
            &target,
            &target.to_mat4(),
            &target_q,
            &opts,
            mode,
        )
        .unwrap();
        assert!(matches!(direct, SeedResult::Converged { .. }), "{direct:?}");
        let via = solve_seed_with_fallback(
            &m,
            Some(&prep),
            &target,
            &target.to_mat4(),
            &target_q,
            &opts,
            mode,
        )
        .unwrap();
        assert_eq!(
            direct, via,
            "converged analytic path must be returned unchanged (no numeric retry)"
        );
    }

    fn equiv_j4_j6_diff_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
        let ang = |x: f64| {
            let z = x.rem_euclid(360.0);
            if z > 180.0 { 360.0 - z } else { z }
        };
        let mut worst = 0.0f64;
        for i in [0usize, 1, 2, 4] {
            worst = worst.max(ang(a[i] - b[i]));
        }
        worst.max(ang((a[3] + a[5]) - (b[3] + b[5])))
    }

    fn ambiguous_neg_direction_four_bar_model() -> RobotModel {
        let mut m = crate::model::parse_robot_def(include_str!(
            "../../../tests/fixtures/wrist_spherical-3d.def"
        ))
        .expect("synthetic spherical wrist def");
        // neg_direction 与四杆平行同时存在：J2 反向 + J3 由 J2 的四杆驱动。
        let axis2 = m.links.iter().position(|l| l.name == "Axis2").unwrap();
        m.links[axis2].neg_direction = true;
        let axis3 = m.links.iter().position(|l| l.name == "Axis3").unwrap();
        m.links[axis3].parallel_link = Some(ParallelLink {
            joint_axis_index: 1,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        m.parallel_crank = Some([300.0, 0.0, 0.0]);
        m
    }

    #[test]
    fn ambiguous_neg_direction_four_bar_flips_match_on_j4_j6_equivalence_class() {
        let m = ambiguous_neg_direction_four_bar_model();
        assert!(
            m.links.iter().any(|l| l.neg_direction),
            "neg_direction 必须真的打开"
        );
        assert!(
            m.links.iter().any(|l| l.parallel_link.is_some()) && m.parallel_crank.is_some(),
            "四杆平行必须真的接入"
        );
        let prep = PreparedModel::new(&m);
        assert_eq!(
            prep.ambiguous_groups(),
            &[vec![3usize, 5usize]],
            "球腕 J4/J6 本体歧义必须被检出"
        );
        let opts = IkOptions::default();
        let legacy = IkOptions {
            numeric_jacobian: true,
            ..IkOptions::default()
        };
        let targets = [
            // 常规可达姿态
            [12.0, 8.0, -6.0, 4.0, 30.0, 9.0],
            // 姿态相对零位转动约 173.5°（近 180°）
            [170.0, 170.0, -170.0, 170.0, 60.0, 170.0],
            // 腕翻转（J5 取反）
            [170.0, 35.0, 40.0, -150.0, 120.0, -160.0],
            // 肘翻转（J2/J3 换到另一支）
            [-170.0, 35.0, 40.0, -150.0, -60.0, -160.0],
            // 肩翻转（J1/J2/J3 同步换支）
            [-170.0, -35.0, -40.0, 150.0, -120.0, 160.0],
            [170.0, -35.0, -40.0, 150.0, 60.0, 160.0],
        ];
        let zero = fk::forward(&m, &[0.0; 6]).unwrap().tcp_pose();
        let mut saw_near_180 = false;
        const EQUIV_TOL_DEG: f64 = 1e-2;
        for target_q in targets {
            let target = fk::forward(&m, &target_q).unwrap().tcp_pose();
            if pose::rotation_angle_deg(&target, &zero) > 170.0 {
                saw_near_180 = true;
            }
            let a = solve(&m, &target, &opts).unwrap();
            let b = solve(&m, &target, &legacy).unwrap();
            assert!(
                a.len() >= 4,
                "target {target_q:?} roots too few: {}",
                a.len()
            );
            assert_eq!(
                a.len(),
                b.len(),
                "target {target_q:?} root count mismatch analytic={} numeric={}",
                a.len(),
                b.len()
            );
            let min_equiv_to_truth = a
                .iter()
                .map(|s| equiv_j4_j6_diff_deg(&s.joints, &target_q))
                .fold(f64::INFINITY, f64::min);
            assert!(
                min_equiv_to_truth <= EQUIV_TOL_DEG,
                "target {target_q:?} missing its J4+J6 equivalence class: {min_equiv_to_truth}"
            );
            for sol in a.iter().chain(b.iter()) {
                assert!(sol.pos_err_mm <= opts.pos_tol_mm, "{target_q:?} {sol:?}");
                assert!(sol.ori_err_deg <= opts.ori_tol_deg, "{target_q:?} {sol:?}");
                let back = fk::forward(&m, &sol.joints).unwrap().tcp_pose();
                let dp = ((back.x - target.x).powi(2)
                    + (back.y - target.y).powi(2)
                    + (back.z - target.z).powi(2))
                .sqrt();
                let da = pose::rotation_angle_deg(&back, &target);
                assert!(dp <= opts.pos_tol_mm, "target {target_q:?} FK pos {dp}");
                assert!(da <= opts.ori_tol_deg, "target {target_q:?} FK ori {da}");
            }
            for sa in &a {
                let best = b
                    .iter()
                    .map(|sb| equiv_j4_j6_diff_deg(&sa.joints, &sb.joints))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    best <= EQUIV_TOL_DEG,
                    "target {target_q:?} analytic root {:?} drifts {best} deg on J4+J6 class",
                    sa.joints
                );
            }
            for sb in &b {
                let best = a
                    .iter()
                    .map(|sa| equiv_j4_j6_diff_deg(&sa.joints, &sb.joints))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    best <= EQUIV_TOL_DEG,
                    "target {target_q:?} numeric root {:?} drifts {best} deg on J4+J6 class",
                    sb.joints
                );
            }
        }
        assert!(saw_near_180, "用例必须覆盖近 180° 姿态");
    }
}
