//! 链式正运动学（FK）。
//!
//! ## 口径状态（先读这段）
//!
//! 实测 `*-3d.def` 里每节 `PxyzRxyzToZeroMul`（固定节用 `PxyzRxyzByPostMul`）给的是该节
//! **在机器人基座系、零位时的放置**，不是相对父节的偏移。按相对偏移直接连乘会得到物理
//! 不可能的结果——M-10iA/12 零位 TCP 会落到 `y = -3880 mm`（reach 只有 1.42 m），
//! 归因与证据挂在 issue #2。所以本模块按「绝对零位放置 + 相对化」的读法实现：
//!
//! ```text
//! Z_i = 第 i 节零位放置（Link::zero_placement）
//! T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R(axis_i, ±θ_i)        T_{-1} = I
//! ```
//!
//! 由此得到一条**全库可验的恒等式**：`θ = 0 ⇒ T_i = Z_i`（零位自洽），见
//! `tests/robot_library.rs`。这条只是「与 CAD 数据自洽」，**不是**与 ROBOGUIDE 动起来的
//! 一致性——那需要 S4 的控制器时段采样校准。
//!
//! ## 口径：`PxyzRxyzIndex` 不是旋转轴（2026-12-01 查清）
//!
//! 它表示「这一节的零位摆放用哪些字段」：
//!
//! - `5` = 只有 `Pz`（纯 Z 平移）—— 绝大多数直立机型；
//! - `1`/`2`/`4` = 完整 3D 摆放（`Px/Pz/Rx/Ry/Rz`）—— 底座带姿态的机型（MT/行走轴系列）；
//! - `-1` = 非关节节。
//!
//! **旋转始终绕该节局部 Z**；`index≠5` 只是 `ToZeroMul` 里带了旋转，把局部 Z 摆到了
//! 别的方向。实测 M-710iC/50T 的 Axis1（`Rz(0)·Ry(−90)·Rx(180)`）把局部 Z 映射到
//! 世界 **+X** ⇒ 它转起来像「绕 X 转」，但它本来就是个翻转/行走轴。
//!
//! 早期版本把 `index≠5` 判成「未校准」是**过度保守**，白挡掉 3 个机型
//! （M-710iC_50T / M20iA_20MT / M20iA_35MT）。撤掉后泛化门 114 → **117**。
//!
//! ## 明确未校准的部分
//!
//! - **平行连杆**：J3↔J2 机械耦合按未建模处理，在 [`Chain::unmodeled`] 逐条点名，
//!   调用方无法视而不见。

use std::cell::Cell;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::model::{Link, RobotModel};
use crate::pose::{self, Mat4, Pose};

/// FK 结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    /// 逐节累积变换（与 [`RobotModel::links`] 同序），末节含 FacePlate/法兰。
    pub frames: Vec<Mat4>,
    /// 法兰/TCP 位姿（链末累积变换）。
    pub tcp: Mat4,
    /// 未建模、需 S4 校准的项（平行连杆等），逐条点名。
    pub unmodeled: Vec<String>,
    /// **机构量**（名字 → 值）：构型约定与采样计划要用的几何量（如 `elbow_angle_deg`）。
    /// 串联链（def）没有 ⇒ 空。
    pub geometry: Vec<(String, f64)>,
}

impl Chain {
    /// TCP 位姿（`XYZWPR`，位置 mm / 姿态 deg）。
    pub fn tcp_pose(&self) -> Pose {
        Pose::from_mat4(&self.tcp)
    }

    /// TCP 位置（mm）。
    pub fn tcp_position(&self) -> [f64; 3] {
        pose::translation(&self.tcp)
    }
}

/// FK 错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FkError {
    /// 关节角数量与模型关节数不符。
    JointCountMismatch { need: usize, got: usize },
    /// `PxyzRxyzIndex` 取值未校准，拒绝猜测。
    UnsupportedRotationIndex { link: String, index: i32 },
    /// def 里有平行连杆耦合，但**没有四杆曲柄向量**（`LowerArmOffset`）⇒ 算不出 FK。
    MissingParallelCrank { link: String },
    /// 关节角不是有限数（`NaN`/`±Inf`），拒绝继续计算以免产出 NaN 位姿/雅可比。
    /// `axis` 为 **1 基**轴号（`1` = J1）。
    NonFiniteJoint { axis: usize },
}

impl fmt::Display for FkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FkError::JointCountMismatch { need, got } => {
                write!(f, "model needs {need} joint angles, got {got}")
            }
            FkError::UnsupportedRotationIndex { link, index } => write!(
                f,
                "link {link}: PxyzRxyzIndex={index} is not calibrated yet (only 5 = Z is, see issue #2 S4)"
            ),
            FkError::MissingParallelCrank { link } => write!(
                f,
                "link {link}: parallel link needs the four-bar crank (def WorkEnvelope/LowerArmOffset)"
            ),
            FkError::NonFiniteJoint { axis } => {
                write!(f, "joint J{axis} is not finite (NaN or ±Inf)")
            }
        }
    }
}

impl std::error::Error for FkError {}

/// 任何能算 TCP 位姿的运动学模型（串联链 [`RobotModel`]、等效模型
/// [`crate::equiv::EquivModel`]……）。
///
/// IK 只依赖这个接口：**换模型不用改 IK**（厂商 def 链不可信时，换等效模型即可）。
pub trait KinematicModel {
    /// 关节数。
    fn joint_count(&self) -> usize;
    /// 关节角 → TCP 位姿。
    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, FkError>;
    /// **机构几何量**（给构型约定用）：名字 → 值（度 / mm，量的定义见各实现）。
    ///
    /// 为什么需要：有些构型字母（FANUC 的 U/D）本质上是**机构**决定的
    /// （「有效肘角朝上还是朝下」），不是关节角的线性组合 ⇒ 阈值拟合出来的规则
    /// 在留出验证上过不去（真机 51 姿：旧规则 11/13，几何规则 3/3 且零拟合参数）。
    /// 实现不了就返回 `None` ⇒ 调用方把该字母判成**不确定**（不参与支比较）。
    fn geometry(&self, _name: &str, _joints: &[f64]) -> Option<f64> {
        None
    }
    /// **腕部拓扑**（J4/J5/J6 三条旋转轴是否交于一点）。
    ///
    /// 用途：IK 失败分诊的腕部面门控（[`crate::ik::classify_singular_faces_for`]）。
    /// `None` = 不知道 ⇒ 调用方按**球形腕**的旧口径分诊（既有行为不变）。
    fn wrist_topology(&self) -> Option<crate::model::WristTopology> {
        None
    }
    /// **位姿分辨不出的关节组**（机器自带的歧义，如 J4/J6 共轴）。
    ///
    /// 为什么需要：这类机器上「位姿只定下两根轴的**和**」⇒ 支里混着一整条
    /// 「拆分流形」⇒ 严格关节值是**约定**不是事实 ⇒ 门禁要按「等价类口径」比。
    ///
    /// 默认实现：不知道 ⇒ 空（调用方退化成严格口径，**必须**在输出里说明）。
    fn indistinguishable_joint_groups(&self) -> Vec<Vec<usize>> {
        Vec::new()
    }
    /// Return the def-chain model when the fast precompiled path applies.
    fn prepared_robot(&self) -> Option<&RobotModel> {
        None
    }
}

impl KinematicModel for RobotModel {
    fn joint_count(&self) -> usize {
        RobotModel::joint_count(self)
    }

    fn prepared_robot(&self) -> Option<&RobotModel> {
        Some(self)
    }

    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, FkError> {
        // IK 残差热路径只需 TCP 位姿，不需要逐节 frames / geometry 堆分配。
        Ok(Pose::from_mat4(&forward_tcp(self, joints)?))
    }

    /// def 链的机构量（`elbow_angle_deg` / `wrist_x_mm`）：直接复用 [`forward`] 算出的
    /// [`Chain::geometry`]，保证「构型约定」与「FK 输出」是**同一份数**，不另写一套。
    fn geometry(&self, name: &str, joints: &[f64]) -> Option<f64> {
        let chain = forward(self, joints).ok()?;
        chain
            .geometry
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| *v)
    }

    fn wrist_topology(&self) -> Option<crate::model::WristTopology> {
        RobotModel::wrist_topology(self)
    }

    fn indistinguishable_joint_groups(&self) -> Vec<Vec<usize>> {
        indistinguishable_joint_groups_probe(self).0
    }
}

/// 歧义关节组的数值探测，同时返回探测中用掉的 FK 调用次数（供构造计数/回归测试）。
fn indistinguishable_joint_groups_probe(model: &RobotModel) -> (Vec<Vec<usize>>, usize) {
    // **数值判据**（通用，不靠机型硬编码）：在一组参考姿态下，把 δ 从一根轴
    // **换到**另一根轴（两种符号组合都试），若 TCP 位姿不变 ⇒ 这两根轴
    // **可互换** ⇒ 机器自带歧义。
    // ⇒ M-900iB 的 J4/J6 共轴 ⇒ 命中 [3,5]（实测）。
    // ⇒ `neg_direction` 相反 / 局部 Z 反向时两根共轴轴的方向相反，抵消条件
    //   是 `q[i]+δ, q[j]+δ`（而不是 `+δ,-δ`）；两种符号都试才不会漏。
    // ⇒ 球腕零位若 J4/J6 不共线（例如零位下互相垂直），J5=±90° 才会让两轴
    //   共线 ⇒ 参考姿态除了零位还要覆盖 J5=±90°。
    // ⚠ J2/J3 虽然**轴向平行**，但不**共线** ⇒ 换 δ 会改变位姿 ⇒ 不命中 ✓。
    let n = model.joint_count();
    if n == 0 {
        return (Vec::new(), 0);
    }
    let mut bases = vec![vec![0.0f64; n]];
    if n > 4 {
        for angle in [90.0f64, -90.0] {
            let mut q = vec![0.0f64; n];
            q[4] = angle;
            bases.push(q);
        }
    }
    let mut base_poses = Vec::new();
    let mut fk_calls = 0usize;
    for base in &bases {
        fk_calls += 1;
        let Ok(tcp) = forward_tcp(model, base) else {
            continue;
        };
        base_poses.push((base.clone(), tcp));
    }
    if base_poses.is_empty() {
        return (Vec::new(), fk_calls);
    }
    let delta = 1.0f64;
    let mut groups = Vec::new();
    for i in 0..n {
        for j in (i + 1)..n {
            let mut ambiguous = false;
            'pair: for (base, zero_tcp) in &base_poses {
                // (+, -) cancels same-direction axes; (+, +) cancels opposite-direction axes.
                for (si, sj) in [(1.0f64, -1.0f64), (1.0f64, 1.0f64)] {
                    let mut q = base.clone();
                    q[i] += si * delta;
                    q[j] += sj * delta;
                    fk_calls += 1;
                    let Ok(p) = forward_tcp(model, &q) else {
                        continue;
                    };
                    let dp = pose::translation(&p)
                        .iter()
                        .zip(pose::translation(zero_tcp).iter())
                        .map(|(a, b)| (a - b).abs())
                        .fold(0.0f64, f64::max);
                    let da = pose::rotation_angle_deg_mat(&p, zero_tcp);
                    if dp < 1e-6 && da < 1e-6 {
                        ambiguous = true;
                        break 'pair;
                    }
                }
            }
            if ambiguous {
                groups.push(vec![i, j]);
            }
        }
    }
    (groups, fk_calls)
}

thread_local! {
    static PREPARED_MODEL_CONSTRUCTIONS: Cell<usize> = const { Cell::new(0) };
    static PREPARED_MODEL_PROBE_FK_CALLS: Cell<usize> = const { Cell::new(0) };
}

/// 跨线程可观测的进程级计数（仅测试使用）：worker 线程里重建 `PreparedModel`
/// 时线程局部计数看不到，全局原子计数才能暴露这类盲区。
static PREPARED_MODEL_CONSTRUCTIONS_GLOBAL: AtomicUsize = AtomicUsize::new(0);
static PREPARED_MODEL_PROBE_FK_CALLS_GLOBAL: AtomicUsize = AtomicUsize::new(0);

/// 测试/基准用计数器：(PreparedModel::new 构造次数, 构造期 FK 调用次数)。
///
/// 计数按线程隔离（`thread_local`）：`cargo test` 会并行跑同一测试二进制里的其它
/// 单元测试，全局原子计数会被并发用例污染（2026-12-18 实测 selrate 基线 1→3 假失败）；
/// 构造方与断言方都在同一调用线程（批量热路径在起 worker 前构造一次），线程局部即真实口径。
/// 生产路径只做两次 `Cell` 加（不按 FK 逐次加），不改变求解语义；
/// 供防回归测试断言热路径复用（`reach` 批量 / `ik_live` 单帧）没有重复构造。
///
/// 需要观测 worker 线程是否重建时，用 [`prepared_model_test_global_counters`]。
#[doc(hidden)]
pub fn prepared_model_test_counters() -> (usize, usize) {
    (
        PREPARED_MODEL_CONSTRUCTIONS.with(Cell::get),
        PREPARED_MODEL_PROBE_FK_CALLS.with(Cell::get),
    )
}

/// 重置测试/基准计数器（仅测试使用；只重置调用线程的线程局部计数）。
#[doc(hidden)]
pub fn reset_prepared_model_test_counters() {
    PREPARED_MODEL_CONSTRUCTIONS.with(|c| c.set(0));
    PREPARED_MODEL_PROBE_FK_CALLS.with(|c| c.set(0));
}

/// 跨线程可观测的测试/基准计数器：(全局 `PreparedModel::new` 构造次数,
/// 全局构造期 FK 调用次数)。语义与 [`prepared_model_test_counters`] 相同，但覆盖
/// 所有线程（含 `std::thread::scope` 的 worker）。测试并发共享该全局计数时，
/// 调用方需自行串行化或按 delta 断言。
#[doc(hidden)]
pub fn prepared_model_test_global_counters() -> (usize, usize) {
    (
        PREPARED_MODEL_CONSTRUCTIONS_GLOBAL.load(Ordering::Relaxed),
        PREPARED_MODEL_PROBE_FK_CALLS_GLOBAL.load(Ordering::Relaxed),
    )
}

/// 重置跨线程全局测试/基准计数器（仅测试使用）。
#[doc(hidden)]
pub fn reset_prepared_model_test_global_counters() {
    PREPARED_MODEL_CONSTRUCTIONS_GLOBAL.store(0, Ordering::Relaxed);
    PREPARED_MODEL_PROBE_FK_CALLS_GLOBAL.store(0, Ordering::Relaxed);
}

/// 关节旋转（**待 S4 校准**：只认实测本体机型出现的 `5` = 绕该节 Z 轴）。
/// 平移阵（只改平移列）。
fn translation_mat4(t: [f64; 3]) -> Mat4 {
    let mut m = pose::IDENTITY;
    m[0][3] = t[0];
    m[1][3] = t[1];
    m[2][3] = t[2];
    m
}

/// 取 4x4 的**旋转部分**（3x3）。
fn zero_rotation(m: &Mat4) -> [[f64; 3]; 3] {
    let mut r = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = m[i][j];
        }
    }
    r
}

/// 旋转向量（3x3 阵 × 向量）。
fn rot_apply(r: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
        r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
        r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
    ]
}

/// 绕任意轴的旋转阵（Rodrigues，角度制）。
fn rodrigues3(axis: [f64; 3], deg: f64) -> [[f64; 3]; 3] {
    let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if n < 1e-12 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let (x, y, z) = (axis[0] / n, axis[1] / n, axis[2] / n);
    let a = deg.to_radians();
    let (s, c) = a.sin_cos();
    let k = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let mut out = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let k2 = k[i][0] * k[0][j] + k[i][1] * k[1][j] + k[i][2] * k[2][j];
            out[i][j] = if i == j { 1.0 } else { 0.0 } + s * k[i][j] + (1.0 - c) * k2;
        }
    }
    out
}

/// 一个关节的旋转：**绕该节局部 Z 轴**，角度按 `NegDirection` 取符号。
///
/// ## `PxyzRxyzIndex` 到底是什么（2026-12-01 查清，此前误以为是「绕哪个轴」）
///
/// 它**不是**旋转轴的选择器，而是**这一节的零位摆放用哪些字段描述**：
///
/// | 取值 | 含义 | 例子 |
/// |---|---|---|
/// | `5` | 只有 `Pz`（纯 Z 平移）—— 绝大多数直立机型 | M-900iB/330L 的 Axis1 = `Pz=850` |
/// | `1`/`2`/`4` | 完整 3D 摆放（`Px/Pz/Rx/Ry/Rz`）—— 底座带姿态的机型 | M-710iC/50T 的 Axis1 = `Rx=180 Ry=−90` |
/// | `-1` | 非关节节（Base/FacePlate/推杆） | — |
///
/// 关键：**旋转始终绕局部 Z**，`index≠5` 只是说明该节的 `ToZeroMul` 带旋转，
/// 把局部 Z 摆到了别的方向。实测 M-710iC/50T 的 Axis1：`Rz(0)·Ry(−90)·Rx(180)`
/// 把局部 Z 映射到世界 **+X**（行走/翻转轴）—— 所以它转起来像「绕 X 转」，
/// 但代码里仍然是 `rot_z`，只是**坐标系已经被摆过去了**。
///
/// ⇒ 早期版本把 `index≠5` 直接判成「未校准」是**过度保守**：白白挡掉 3 个机型
/// （M-710iC_50T / M20iA_20MT / M20iA_35MT），而它们的几何其实完全能算。
/// `zero_placement` 早就正确组合了完整的 `ToZero`，只是这里多了一道没必要的门。
fn joint_rotation(link: &Link, joints_deg: &[f64]) -> Result<Mat4, FkError> {
    let raw = joints_deg[link.joint_axis_index as usize];
    let signed = if link.neg_direction { -raw } else { raw };
    Ok(pose::rot_z(signed.to_radians()))
}

/// 输入守卫：关节数检查通过后、任何计算前逐轴拒绝非有限角（轴向 1 基）。
fn check_finite_joints(joints_deg: &[f64]) -> Result<(), FkError> {
    for (i, &q) in joints_deg.iter().enumerate() {
        if !q.is_finite() {
            return Err(FkError::NonFiniteJoint { axis: i + 1 });
        }
    }
    Ok(())
}

/// 跑一条链的正运动学。
///
/// **平行连杆（四杆）耦合**（2026-11-30 实测补上）：M-900iB 系列的 J2 是平行四边形 ⇒
/// J2 转 θ 时平台**平移**（曲柄弧）而不是旋转 ⇒ 不能当普通串联链算。
/// def 里用 `<ParallelLink JointAxisIndex="1"/>` 标出「本节坐标系由 J2 的四杆决定」，
/// 曲柄长在 `WorkEnvelope/JointFrame[@Name="LowerArmOffset"]`（M-900iB = 1050mm）。
///
/// 公式：普通串联 `T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R_i`；
/// 四杆耦合时**把父关节的旋转换成平移**：
/// `T_i = T_{i-1} · R_{i-1}^-1 · Z_{i-1}^-1 · Trans(d) · Z_i · R_i`，
/// `d` = 曲柄端点位移（在父关节的父系里）`d = Rot(axis, sign·θ)·c − c`。
///
/// **基座偏置**：def 的坐标系原点 = 机器人底座安装面，而**控制器基座系**把 J1 轴放在原点
/// ⇒ 整条链左乘 `Translate(−J1 轴在 def 系里的位置)` ⇒ 输出的 TCP 落在控制器口径
/// （实测本机 330L：零位 TCP `(2435, 0, 1250)`，def 链给 `(2435, 0, 2100)`，差 `(0,0,850)`）。
/// 链式正运动学公共实现：`keep_frames=false` 时跳过逐节 `frames` 收集（TCP-only
/// 热路径）；数学顺序与 `keep_frames=true` 逐位相同。
fn forward_impl(
    model: &RobotModel,
    joints_deg: &[f64],
    keep_frames: bool,
) -> Result<(Mat4, Vec<Mat4>), FkError> {
    let need = model.joint_count();
    if joints_deg.len() != need {
        return Err(FkError::JointCountMismatch {
            need,
            got: joints_deg.len(),
        });
    }
    check_finite_joints(joints_deg)?;

    let mut acc = pose::IDENTITY;
    let mut prev_zero = pose::IDENTITY;
    let mut frames = if keep_frames {
        Vec::with_capacity(model.links.len())
    } else {
        Vec::new()
    };

    // 基座偏置：J1 轴在 def 系里的位置（控制器基座系把 J1 轴放在原点）。
    let j1_zero = model
        .links
        .iter()
        .find(|l| l.joint_axis_index == 0)
        .map(|l| pose::translation(&l.zero_placement()))
        .unwrap_or([0.0; 3]);
    acc = pose::mat4_mul(
        acc,
        translation_mat4([-j1_zero[0], -j1_zero[1], -j1_zero[2]]),
    );

    // 上一节的**关节**（轴号、旋转阵、角度符号）—— 四杆耦合要用。
    let mut prev_joint: Option<(usize, Mat4, f64)> = None;

    for link in &model.links {
        let zero = link.zero_placement();
        // 四杆耦合：本节坐标系由**四杆**决定 ⇒ 父关节的旋转换成平移。
        let mut parallel: Option<([f64; 3], Mat4)> = None;
        if let Some(pl) = link.parallel_link
            && pl.joint_axis_index >= 0
            && let Some((k, r_prev, sign)) = prev_joint
            && k as i32 == pl.joint_axis_index
        {
            let crank = model
                .parallel_crank
                .ok_or_else(|| FkError::MissingParallelCrank {
                    link: link.name.clone(),
                })?;
            // 曲柄在**被耦合关节的坐标系**里 ⇒ 转到「父关节的父系」（Axis1 系）
            let rz = zero_rotation(&prev_zero);
            let c1 = rot_apply(&rz, crank);
            let axis = rot_apply(&rz, [0.0, 0.0, 1.0]);
            let theta = sign * joints_deg[pl.joint_axis_index as usize];
            let d = rot_apply(&rodrigues3(axis, theta), c1);
            parallel = Some(([d[0] - c1[0], d[1] - c1[1], d[2] - c1[2]], r_prev));
        }
        // T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R
        if let Some((_, r_prev)) = parallel {
            // 先把父关节的旋转摘掉（它会被平移取代）
            acc = pose::mat4_mul(acc, pose::inverse_rigid(&r_prev));
        }
        acc = pose::mat4_mul(acc, pose::inverse_rigid(&prev_zero));
        if let Some((d, _)) = parallel {
            acc = pose::mat4_mul(acc, translation_mat4(d));
        }
        acc = pose::mat4_mul(acc, zero);
        if link.is_joint() {
            let r = joint_rotation(link, joints_deg)?;
            acc = pose::mat4_mul(acc, r);
            prev_joint = Some((
                link.joint_axis_index as usize,
                r,
                if link.neg_direction { -1.0 } else { 1.0 },
            ));
        } else {
            prev_joint = None;
        }
        prev_zero = zero;

        if keep_frames {
            frames.push(acc);
        }
    }

    Ok((acc, frames))
}

/// Precompiled def chain: zero placements, inverse matrices, and four-bar crank
/// vectors are computed once at build time.
///
/// `tcp` keeps the same multiplication order as `forward` (bitwise identical).
#[derive(Clone)]
pub struct PreparedModel<'a> {
    model: &'a RobotModel,
    links: Vec<PreparedLink>,
    base_offset: Mat4,
    joint_count: usize,
    ambiguous_groups: Vec<Vec<usize>>,
    outer_radius_mm: f64,
}

#[derive(Clone, Copy)]
struct PreparedLink {
    zero: Mat4,
    prev_inv_zero: Mat4,
    parallel: Option<PreparedParallel>,
}

#[derive(Clone, Copy)]
struct PreparedParallel {
    /// (c1, axis); None = missing LowerArmOffset (report error at call time).
    precomp: Option<([f64; 3], [f64; 3])>,
}

#[derive(Clone, Copy)]
enum JointContribution {
    None,
    Revolute { origin: [f64; 3], axis: [f64; 3] },
    Parallel { linear: [f64; 3] },
}

fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn max_circle_shift(u: [f64; 3], c1: [f64; 3], axis: [f64; 3]) -> f64 {
    let n = norm3(axis);
    if n < 1e-12 {
        return norm3(u);
    }
    let ax = [axis[0] / n, axis[1] / n, axis[2] / n];
    let w = [u[0] - c1[0], u[1] - c1[1], u[2] - c1[2]];
    let w_par_scalar = dot3(w, ax);
    let w_par = [
        w_par_scalar * ax[0],
        w_par_scalar * ax[1],
        w_par_scalar * ax[2],
    ];
    let w_perp = [w[0] - w_par[0], w[1] - w_par[1], w[2] - w_par[2]];
    let c_par_scalar = dot3(c1, ax);
    let c_par = [
        c_par_scalar * ax[0],
        c_par_scalar * ax[1],
        c_par_scalar * ax[2],
    ];
    let c_perp = [c1[0] - c_par[0], c1[1] - c_par[1], c1[2] - c_par[2]];
    let const_par = [
        w_par[0] + c_par[0],
        w_par[1] + c_par[1],
        w_par[2] + c_par[2],
    ];
    let par = norm3(const_par);
    let perp = norm3(w_perp) + norm3(c_perp);
    (par * par + perp * perp).sqrt()
}

fn outer_radius_bound(model: &RobotModel, links: &[PreparedLink], base_offset: Mat4) -> f64 {
    let Some(fj) = model.links.iter().position(|l| l.is_joint()) else {
        return f64::INFINITY;
    };
    // Fail closed: any index left uninitialised must not look like a zero-radius bound.
    let mut bounds = vec![f64::INFINITY; links.len()];
    let mut acc = base_offset;
    for (idx, pl) in links.iter().take(fj + 1).enumerate() {
        acc = pose::mat4_mul(acc, pl.prev_inv_zero);
        acc = pose::mat4_mul(acc, pl.zero);
        // Populate every prefix link (not only the first joint): a parallel link can
        // reference `i - 2` below `fj` when the def has non-joint prefix links.
        bounds[idx] = norm3(pose::translation(&acc));
    }
    for i in (fj + 1)..links.len() {
        if let Some(prep) = links[i].parallel {
            let Some((c1, axis)) = prep.precomp else {
                bounds[i] = f64::INFINITY;
                continue;
            };
            let ti = pose::translation(&links[i].zero);
            let tp = pose::translation(&links[i - 1].zero);
            if i >= 2 && links[i - 1].parallel.is_none() {
                let tref = pose::translation(&links[i - 2].zero);
                let u = [ti[0] - tref[0], ti[1] - tref[1], ti[2] - tref[2]];
                bounds[i] = bounds[i - 2] + max_circle_shift(u, c1, axis);
            } else {
                // Fail closed (A-1): `i == 1` has no `i - 2` bound (first joint at
                // index 0); consecutive parallel links must not drop `d_{i-1}` via
                // `bounds[i-2]`. `2|c1|` is the max four-bar crank chord displacement.
                let d = [ti[0] - tp[0], ti[1] - tp[1], ti[2] - tp[2]];
                bounds[i] = bounds[i - 1] + norm3(d) + 2.0 * norm3(c1);
            }
        } else {
            let ti = pose::translation(&links[i].zero);
            let tp = pose::translation(&links[i - 1].zero);
            let d = [ti[0] - tp[0], ti[1] - tp[1], ti[2] - tp[2]];
            bounds[i] = bounds[i - 1] + norm3(d);
        }
    }
    bounds.last().copied().unwrap_or(f64::INFINITY)
}

pub type TcpJacobian = (Mat4, [[f64; 3]; 6], [[f64; 3]; 6]);

impl<'a> PreparedModel<'a> {
    /// 这份预编译链是否属于**同一个** `RobotModel` 实例（指针同一性，不是值相等）。
    ///
    /// 安全校验用：把 A 模型的 `PreparedModel` 配给 B 模型会静默混算两套几何，
    /// 必须由带 `*_with_prepared` 的入口先核对再算。
    pub fn matches(&self, model: &RobotModel) -> bool {
        std::ptr::eq(self.model, model)
    }

    /// Precompile a def model. Hot loops should build it once and reuse it via
    /// [`crate::ik::solve_with_prepared`] / [`crate::ik::solve_early_with_prepared`].
    pub fn new(model: &'a RobotModel) -> Self {
        PREPARED_MODEL_CONSTRUCTIONS.with(|c| c.set(c.get() + 1));
        PREPARED_MODEL_CONSTRUCTIONS_GLOBAL.fetch_add(1, Ordering::Relaxed);
        let mut links = Vec::with_capacity(model.links.len());
        let mut prev_zero = pose::IDENTITY;
        let mut prev_joint: Option<usize> = None;
        for link in &model.links {
            let zero = link.zero_placement();
            let mut parallel = None;
            if let Some(pl) = link.parallel_link
                && pl.joint_axis_index >= 0
                && let Some(k) = prev_joint
                && k as i32 == pl.joint_axis_index
            {
                let precomp = model.parallel_crank.map(|crank| {
                    let rz = zero_rotation(&prev_zero);
                    (rot_apply(&rz, crank), rot_apply(&rz, [0.0, 0.0, 1.0]))
                });
                parallel = Some(PreparedParallel { precomp });
            }
            links.push(PreparedLink {
                zero,
                prev_inv_zero: pose::inverse_rigid(&prev_zero),
                parallel,
            });
            prev_zero = zero;
            prev_joint = if link.is_joint() {
                Some(link.joint_axis_index as usize)
            } else {
                None
            };
        }
        let j1_zero = model
            .links
            .iter()
            .find(|l| l.joint_axis_index == 0)
            .map(|l| pose::translation(&l.zero_placement()))
            .unwrap_or([0.0; 3]);
        let base_offset = translation_mat4([-j1_zero[0], -j1_zero[1], -j1_zero[2]]);
        let (ambiguous_groups, probe_fk_calls) = indistinguishable_joint_groups_probe(model);
        PREPARED_MODEL_PROBE_FK_CALLS.with(|c| c.set(c.get() + probe_fk_calls));
        PREPARED_MODEL_PROBE_FK_CALLS_GLOBAL.fetch_add(probe_fk_calls, Ordering::Relaxed);
        let outer_radius_mm = outer_radius_bound(model, &links, base_offset);
        PreparedModel {
            model,
            links,
            base_offset,
            joint_count: model.joint_count(),
            ambiguous_groups,
            outer_radius_mm,
        }
    }

    /// Model has an indistinguishable joint group (e.g. coaxial J4/J6 on 330L).
    /// The analytic Jacobian is still used on these models. Locally it switches
    /// to numeric FD only when the orientation residual rotation angle is
    /// ≈0° or ≈180° (`sin(angle) < 1e-9`, where the axis-angle log Jacobian
    /// degenerates) — not at mechanism singularities such as J5≈0°. Separately,
    /// a seed that exhausts its iteration budget without converging retries once
    /// on the numeric Jacobian (`ik::solve_seed_with_fallback`).
    pub fn has_ambiguous_joints(&self) -> bool {
        !self.ambiguous_groups.is_empty()
    }

    /// Joint groups that a pose cannot distinguish (e.g. `[3, 5]`).
    pub fn ambiguous_groups(&self) -> &[Vec<usize>] {
        &self.ambiguous_groups
    }

    /// Safe outer-sphere radius (mm): every reachable TCP satisfies |p| <= this.
    pub fn outer_radius_mm(&self) -> f64 {
        self.outer_radius_mm
    }

    /// TCP matrix (zero allocation, precompiled; same order as `forward`).
    pub fn tcp(&self, joints_deg: &[f64]) -> Result<Mat4, FkError> {
        self.forward_inner(joints_deg, false).map(|(t, _, _)| t)
    }

    /// TCP matrix + geometric Jacobian in the base frame, columns per radian:
    /// linear[col] = dp_tcp/dq_col (mm/rad), angular[col] = omega/dq_col (rad/rad).
    /// Four-bar coupled joints (e.g. 330L J2) contribute translation only.
    pub fn tcp_with_jacobian(&self, joints_deg: &[f64]) -> Result<TcpJacobian, FkError> {
        self.forward_inner(joints_deg, true)
    }

    fn forward_inner(&self, joints_deg: &[f64], want_jac: bool) -> Result<TcpJacobian, FkError> {
        if joints_deg.len() != self.joint_count {
            return Err(FkError::JointCountMismatch {
                need: self.joint_count,
                got: joints_deg.len(),
            });
        }
        check_finite_joints(joints_deg)?;
        let mut acc = self.base_offset;
        let mut prev_joint: Option<(usize, Mat4, f64)> = None;
        let mut contrib = [JointContribution::None; 6];

        for (idx, pl) in self.links.iter().enumerate() {
            let link = &self.model.links[idx];
            let mut parallel: Option<([f64; 3], Mat4, PreparedParallel, usize, f64)> = None;
            if let Some(plink) = link.parallel_link
                && plink.joint_axis_index >= 0
                && let Some((k, r_prev, sign)) = prev_joint
                && k as i32 == plink.joint_axis_index
            {
                let prep = pl.parallel.ok_or_else(|| FkError::MissingParallelCrank {
                    link: link.name.clone(),
                })?;
                let Some((c1, axis)) = prep.precomp else {
                    return Err(FkError::MissingParallelCrank {
                        link: link.name.clone(),
                    });
                };
                let theta = sign * joints_deg[plink.joint_axis_index as usize];
                let rotated = rot_apply(&rodrigues3(axis, theta), c1);
                let d = [rotated[0] - c1[0], rotated[1] - c1[1], rotated[2] - c1[2]];
                parallel = Some((d, r_prev, prep, k, sign));
            }
            if let Some((_, r_prev, _, _, _)) = parallel {
                acc = pose::mat4_mul(acc, pose::inverse_rigid(&r_prev));
            }
            acc = pose::mat4_mul(acc, pl.prev_inv_zero);
            let acc_prefix = acc;
            if let Some((d, _, _, _, _)) = parallel {
                acc = pose::mat4_mul(acc, translation_mat4(d));
            }
            acc = pose::mat4_mul(acc, pl.zero);

            if want_jac
                && let Some((d, _, prep, parent_axis, sign)) = parallel
                && let Some((c1, axis)) = prep.precomp
            {
                let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
                let (ux, uy, uz) = if n < 1e-12 {
                    (0.0, 0.0, 0.0)
                } else {
                    (axis[0] / n, axis[1] / n, axis[2] / n)
                };
                let rx = [d[0] + c1[0], d[1] + c1[1], d[2] + c1[2]];
                let cross = [
                    uy * rx[2] - uz * rx[1],
                    uz * rx[0] - ux * rx[2],
                    ux * rx[1] - uy * rx[0],
                ];
                let dd_rad = [sign * cross[0], sign * cross[1], sign * cross[2]];
                let prefix_rot = zero_rotation(&acc_prefix);
                let linear = rot_apply(&prefix_rot, dd_rad);
                if parent_axis < 6 {
                    contrib[parent_axis] = JointContribution::Parallel { linear };
                }
            }

            if link.is_joint() {
                let r = joint_rotation(link, joints_deg)?;
                if want_jac {
                    let j = link.joint_axis_index as usize;
                    if j < 6 {
                        let origin = pose::translation(&acc);
                        let rr = zero_rotation(&acc);
                        let sign = if link.neg_direction { -1.0 } else { 1.0 };
                        let axis = rot_apply(&rr, [0.0, 0.0, sign]);
                        contrib[j] = JointContribution::Revolute { origin, axis };
                    }
                }
                acc = pose::mat4_mul(acc, r);
                prev_joint = Some((
                    link.joint_axis_index as usize,
                    r,
                    if link.neg_direction { -1.0 } else { 1.0 },
                ));
            } else {
                prev_joint = None;
            }
        }

        let mut linear = [[0.0f64; 3]; 6];
        let mut angular = [[0.0f64; 3]; 6];
        if want_jac {
            let p_end = pose::translation(&acc);
            for (j, c) in contrib.iter().enumerate() {
                match c {
                    JointContribution::Revolute { origin, axis } => {
                        let d = [
                            p_end[0] - origin[0],
                            p_end[1] - origin[1],
                            p_end[2] - origin[2],
                        ];
                        linear[j] = [
                            axis[1] * d[2] - axis[2] * d[1],
                            axis[2] * d[0] - axis[0] * d[2],
                            axis[0] * d[1] - axis[1] * d[0],
                        ];
                        angular[j] = *axis;
                    }
                    JointContribution::Parallel { linear: v } => {
                        linear[j] = *v;
                        angular[j] = [0.0; 3];
                    }
                    JointContribution::None => {}
                }
            }
        }
        Ok((acc, linear, angular))
    }
}

/// TCP-only 正运动学（无 frames / geometry 堆分配；供 IK 残差等热路径用）。
pub fn forward_tcp(model: &RobotModel, joints_deg: &[f64]) -> Result<Mat4, FkError> {
    Ok(forward_impl(model, joints_deg, false)?.0)
}

pub fn forward(model: &RobotModel, joints_deg: &[f64]) -> Result<Chain, FkError> {
    let (tcp, frames) = forward_impl(model, joints_deg, true)?;
    let geometry = geometry_map(model, &frames, joints_deg);
    Ok(Chain {
        frames,
        tcp,
        unmodeled: Vec::new(),
        geometry,
    })
}

/// def 链的**机构几何量**（构型判据用；坐标一律是**臂架系** = 把 J1 回转去掉后的 x–z 平面）。
///
/// - `elbow_angle_deg`：有符号肘角 = 「肩（Axis2 原点）→ 肘（Axis3 原点）」到
///   「肘 → 腕心（Axis5 原点）」的夹角，`atan2(u.x·f.z − u.z·f.x, u·f)`。
///   **零 = 上臂与前臂共线**（结构零，不拟合）；U/D 的候选判据就是它的符号。
/// - `wrist_x_mm`：腕心的径向 x。T/B 的候选判据是它的符号（2026-12-12 真机 12 点：
///   `x>0 ⇒ T`、`x<0 ⇒ B`，边界 0）。
///
/// 为什么放在 FK 结果里：这两个量都只由**关节 + 连杆几何**决定，不该由调用方
/// 各自从 TCP 反算（各写一套必然漂）。缺轴（非 6 轴模型）⇒ 返回空表，不猜。
fn geometry_map(model: &RobotModel, frames: &[Mat4], joints_deg: &[f64]) -> Vec<(String, f64)> {
    let point = |axis: i32| -> Option<[f64; 3]> {
        let idx = model
            .links
            .iter()
            .position(|l| l.joint_axis_index == axis)?;
        Some(pose::translation(&frames[idx]))
    };
    let (Some(shoulder), Some(elbow), Some(wrist)) = (point(1), point(2), point(4)) else {
        return Vec::new();
    };
    let Some(j1) = model.links.iter().find(|l| l.joint_axis_index == 0) else {
        return Vec::new();
    };
    // 臂架系：绕 Z 反向转掉 J1（含 NegDirection 的符号）。
    let theta = (if j1.neg_direction {
        -joints_deg[0]
    } else {
        joints_deg[0]
    })
    .to_radians();
    let (c, s) = (theta.cos(), theta.sin());
    let unrot = |p: [f64; 3]| [p[0] * c + p[1] * s, -p[0] * s + p[1] * c, p[2]];
    let (sh, el, wr) = (unrot(shoulder), unrot(elbow), unrot(wrist));
    let u = [el[0] - sh[0], el[2] - sh[2]];
    let f = [wr[0] - el[0], wr[2] - el[2]];
    let cross = u[0] * f[1] - u[1] * f[0];
    let dot = u[0] * f[0] + u[1] * f[1];
    vec![
        ("elbow_angle_deg".to_string(), cross.atan2(dot).to_degrees()),
        ("wrist_x_mm".to_string(), wr[0]),
    ]
}

/// 两条关节序列在同一模型下的 TCP 偏差签名（G3.2 的 TCP 口径）。
#[derive(Debug, Clone, PartialEq)]
pub struct TcpDeviation {
    pub samples: usize,
    /// 最大位置偏差（mm）。
    pub max_pos_mm: f64,
    /// 位置偏差中位数（mm）。
    pub median_pos_mm: f64,
    /// 最大姿态偏差（度）。
    pub max_ori_deg: f64,
    /// 位置偏差最大的样本下标（便于回查原始数据）。
    pub worst_index: usize,
}

/// 逐点比较两条关节序列的 TCP（位置 + 姿态）。
///
/// - 长度不齐时按较短的一段比较（`samples` 返回实际比较数），不报错——
///   长度问题属于差分报告层（`rgx golden diff`）的判断；
/// - 某点 FK 失败直接冒泡 [`FkError`]（例如机型轴口径未校准），不跳过、不填零。
pub fn tcp_deviation(
    model: &RobotModel,
    a: &[[f64; 6]],
    b: &[[f64; 6]],
) -> Result<TcpDeviation, FkError> {
    let n = a.len().min(b.len());
    let mut pos = Vec::with_capacity(n);
    let mut max_ori = 0.0_f64;
    let mut worst_index = 0usize;
    let mut max_pos = 0.0_f64;
    for i in 0..n {
        let ta = forward(model, &a[i])?.tcp_pose();
        let tb = forward(model, &b[i])?.tcp_pose();
        let dx = ta.x - tb.x;
        let dy = ta.y - tb.y;
        let dz = ta.z - tb.z;
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        if d > max_pos {
            max_pos = d;
            worst_index = i;
        }
        pos.push(d);
        let ori = crate::pose::rotation_angle_deg(&ta, &tb);
        if ori > max_ori {
            max_ori = ori;
        }
    }
    let median = if pos.is_empty() {
        0.0
    } else {
        let mut sorted = pos.clone();
        sorted.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        sorted[sorted.len() / 2]
    };
    Ok(TcpDeviation {
        samples: n,
        max_pos_mm: max_pos,
        median_pos_mm: median,
        max_ori_deg: max_ori,
        worst_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 真机 def 链的交叉核对（**本机有 ROBOGUIDE 时才跑**）：
    /// 零位 TCP 必须是法兰 `(2435, 0, 1250)`（控制器基座系），J2 转 66° 时平台
    /// **平移**（四杆）而不是旋转 ⇒ 零位 TCP 不动、但 TCP 高度/半径变。
    #[test]
    fn real_def_chain_matches_the_330l_flange() {
        let Ok(_lib) = std::env::var("RGX_ROBOT_LIB") else {
            eprintln!("skip: 没设 RGX_ROBOT_LIB（本机没装 ROBOGUIDE）");
            return;
        };
        let m = match crate::model::load_robot_def("M-900iB_330L") {
            Ok(m) => m,
            Err(e) => {
                eprintln!("skip: 读不到 M-900iB_330L def（{e}）");
                return;
            }
        };
        assert_eq!(m.base_offset(), [0.0, 0.0, 850.0]);
        assert_eq!(m.parallel_crank, Some([1050.0, 0.0, 0.0]));
        let zero = forward(&m, &[0.0; 6]).expect("fk");
        let p0 = zero.tcp_position();
        assert!((p0[0] - 2435.0).abs() < 1e-6, "{p0:?}");
        assert!((p0[1]).abs() < 1e-6, "{p0:?}");
        assert!((p0[2] - 1250.0).abs() < 1e-6, "{p0:?}");
        // J2 转 66°：四杆 ⇒ 平台平移（曲柄弧）⇒ TCP 高度下降、X 增大
        let turned = forward(&m, &[0.0, 66.0, 0.0, 0.0, 0.0, 0.0]).expect("fk");
        let pt = turned.tcp_position();
        assert!((pt[0] - 3394.2227305247307).abs() < 1e-6, "{pt:?}");
        assert!((pt[2] - 627.0734752295898).abs() < 1e-6, "{pt:?}");
    }

    /// def 链也要能报出**机器自带的歧义**（M-900iB 的 J4/J6 共轴 ⇒ [3,5]）
    /// ⇒ 否则「等价类口径」的选解一致率会退化成严格口径（说不清是模型好还是口径松）。
    #[test]
    fn the_def_chain_reports_the_j4_j6_ambiguity() {
        let Ok(_lib) = std::env::var("RGX_ROBOT_LIB") else {
            eprintln!("skip: 没设 RGX_ROBOT_LIB");
            return;
        };
        let Ok(m) = crate::model::load_robot_def("M-900iB_330L") else {
            eprintln!("skip: 读不到 def");
            return;
        };
        let groups = KinematicModel::indistinguishable_joint_groups(&m);
        assert!(
            groups.iter().any(|g| g == &vec![3usize, 5usize]),
            "J4/J6 共轴必须被报出来：{groups:?}"
        );
    }

    use crate::model::{Link, ParallelLink, PxyzRxyz, RobotModel};

    fn link(name: &str, joint: i32, neg: bool, zero: PxyzRxyz) -> Link {
        Link {
            name: name.to_string(),
            parent: None,
            joint_axis_index: joint,
            neg_direction: neg,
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

    fn at(px: f64, pz: f64) -> PxyzRxyz {
        PxyzRxyz {
            px,
            pz,
            ..PxyzRxyz::default()
        }
    }

    /// 两节平面链（零位放置照 def 口径给成基座系绝对位置）：
    /// J1 在基座原点绕 Z，第二节零位在 X=1000 处。
    fn planar_chain() -> RobotModel {
        RobotModel {
            name: "PLANAR".to_string(),
            cad_file: "planar-3d.csb".to_string(),
            rods: vec![],
            parallel_crank: None,
            links: vec![
                link("LinkBase", -1, false, PxyzRxyz::default()),
                link("Axis1", 0, false, PxyzRxyz::default()),
                link("Axis2", 1, false, at(1000.0, 0.0)),
            ],
        }
    }

    fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
    }

    #[test]
    fn zero_pose_is_the_cad_zero_placement() {
        let model = planar_chain();
        let chain = forward(&model, &[0.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [1000.0, 0.0, 0.0], 1e-9));
        assert_eq!(chain.frames.len(), 3);
        assert!(chain.unmodeled.is_empty());
        // 恒等式：θ=0 ⇒ T_i = Z_i
        assert!(close(
            pose::translation(&chain.frames[2]),
            pose::translation(&model.links[2].zero_placement()),
            1e-12
        ));
    }

    #[test]
    fn j1_quarter_turn_swings_the_arm_around_the_base_axis() {
        let chain = forward(&planar_chain(), &[90.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [0.0, 1000.0, 0.0], 1e-9));
    }

    #[test]
    fn neg_direction_flips_the_joint_sign() {
        let mut model = planar_chain();
        model.links[1].neg_direction = true;
        let chain = forward(&model, &[90.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [0.0, -1000.0, 0.0], 1e-9));
    }

    #[test]
    fn elevated_j1_keeps_the_height_and_the_radius() {
        // 真实机型形态：J1 垫高 450（def 系），臂展仍在基座系里绕 Z 转。
        // ⚠ **FK 输出在控制器基座系**（J1 轴在原点）⇒ 垫高体现在 `base_offset()` 里。
        let mut model = planar_chain();
        model.links[1] = link("Axis1", 0, false, at(0.0, 450.0));
        model.links[2] = link("Axis2", 1, false, at(1000.0, 450.0));
        assert_eq!(model.base_offset(), [0.0, 0.0, 450.0]);
        let zero = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert!(close(zero.tcp_position(), [1000.0, 0.0, 0.0], 1e-9));

        let turned = forward(&model, &[90.0, 0.0]).expect("chain must solve");
        let p = turned.tcp_position();
        assert!(close(p, [0.0, 1000.0, 0.0], 1e-9), "{p:?}");
    }

    #[test]
    fn fixed_flange_link_is_applied() {
        let mut model = planar_chain();
        model
            .links
            .push(link("FacePlate", -1, false, at(1100.0, 0.0)));
        let chain = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert!(close(chain.tcp_position(), [1100.0, 0.0, 0.0], 1e-9));
        assert_eq!(model.joint_count(), 2);
    }

    #[test]
    fn joint_count_mismatch_is_an_error() {
        assert_eq!(
            forward(&planar_chain(), &[0.0]),
            Err(FkError::JointCountMismatch { need: 2, got: 1 })
        );
    }

    /// `PxyzRxyzIndex ≠ 5` **不该被拒绝**（2026-12-01 查清语义后撤掉了这道门）。
    ///
    /// 它表示「这一节的零位摆放用完整 3D 字段（Px/Pz/Rx/Ry/Rz）」而不是只 `Pz`，
    /// **不是**「绕哪个轴转」——旋转永远绕该节**局部 Z**，只是 `ToZeroMul` 的旋转
    /// 把局部 Z 摆到了别的方向（实测 M-710iC/50T 的 Axis1：局部 Z → 世界 +X）。
    ///
    /// 早期把 `index≠5` 判成「未校准」是过度保守：白挡掉 3 个机型
    /// （M-710iC_50T / M20iA_20MT / M20iA_35MT），而它们的几何完全能算。
    #[test]
    fn a_non_z_placement_index_is_computed_not_refused() {
        let mut model = planar_chain();
        // 给轴 1 一个 index≠5（真实机型里这是 Axis1，对应 MT 系列的翻转/行走轴）
        model.links[1].pxyz_rxyz_index = 1;
        // 不再报错：零位几何照算（这道门撤掉后 index 不参与 joint_rotation）
        let chain = forward(&model, &[0.0, 0.0]).expect("index≠5 不该拒绝");
        assert!(chain.tcp_position().iter().all(|v| v.is_finite()));
        // 而且关节仍然真的会动（转轴 1：它带动后面 1000mm 处的轴 2）
        let a = forward(&model, &[0.0, 0.0]).expect("fk").tcp_position();
        let b = forward(&model, &[30.0, 0.0]).expect("fk").tcp_position();
        assert!(
            (0..3).any(|i| (a[i] - b[i]).abs() > 1.0),
            "关节必须真的改变位姿：{a:?} vs {b:?}"
        );
    }

    #[test]
    fn parallel_link_is_modeled_with_the_four_bar_crank() {
        // 2026-11-30：平行连杆（四杆）**不再是「未建模」** ⇒ FK 要算它
        // （M-900iB 系列的 J2 是平行四边形：不建模 ⇒ J2 族错到 2.8m）。
        let mut model = planar_chain();
        model.links[2].parallel_link = Some(ParallelLink {
            joint_axis_index: 0,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        // 没有曲柄向量 ⇒ 拒绝猜（红线）
        assert!(matches!(
            forward(&model, &[0.0, 0.0]),
            Err(FkError::MissingParallelCrank { .. })
        ));
        // 有了曲柄 ⇒ 算得出来，且**不再**报「未建模」
        model.parallel_crank = Some([1000.0, 0.0, 0.0]);
        let chain = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert!(chain.unmodeled.is_empty(), "{:?}", chain.unmodeled);
        // J1 转 90° ⇒ 平台**平移**（曲柄弧）而不是绕基座旋转
        let turned = forward(&model, &[90.0, 0.0]).expect("chain must solve");
        let p = turned.tcp_position();
        assert!(close(p, [0.0, 1000.0, 0.0], 1e-9), "{p:?}");
    }

    #[test]
    fn tcp_deviation_is_zero_for_identical_joint_series() {
        let model = planar_chain_6();
        let a = vec![
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ];
        let d = tcp_deviation(&model, &a, &a).expect("same series must compare");
        assert_eq!(d.samples, 2);
        assert!(d.max_pos_mm < 1e-9);
        assert!(d.max_ori_deg < 1e-9);
    }

    #[test]
    fn tcp_deviation_grows_with_joint_error() {
        let model = planar_chain_6();
        let a = vec![[0.0; 6], [0.0; 6]];
        // J1 差 1°：JK 位置差 ≈ 2·r·sin(0.5°) ≈ 17.45mm（r=1000）
        let b = vec![[0.0; 6], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
        let d = tcp_deviation(&model, &a, &b).expect("compare");
        assert_eq!(d.samples, 2);
        assert!((d.max_pos_mm - 17.45).abs() < 0.05, "{d:?}");
        assert_eq!(d.worst_index, 1);
        assert!((d.max_ori_deg - 1.0).abs() < 1e-6, "{d:?}");
    }

    #[test]
    fn tcp_deviation_uses_the_shorter_series() {
        let model = planar_chain_6();
        let a = vec![[0.0; 6]; 3];
        let b = vec![[0.0; 6]; 1];
        assert_eq!(tcp_deviation(&model, &a, &b).expect("ok").samples, 1);
    }

    /// 6 轴合成模型（tcp_deviation 按模型关节数校验）。
    fn planar_chain_6() -> RobotModel {
        let mut m = planar_chain();
        // 零位放置是**绝对**的：后续轴若写 identity 会被当成「回到基座原点」，
        // 把上一节的位移抵消掉（T_i = T_{i-1}·Z_{i-1}^-1·Z_i）。所以沿用同一放置。
        for (i, name) in [(2, "Axis3"), (3, "Axis4"), (4, "Axis5"), (5, "Axis6")] {
            m.links.push(link(
                name,
                i,
                false,
                PxyzRxyz {
                    px: 1000.0,
                    ..PxyzRxyz::default()
                },
            ));
        }
        m
    }

    #[test]
    fn forward_tcp_matches_full_forward_exactly() {
        let fixtures = [
            include_str!("../../../tests/fixtures/synth6-3d.def"),
            include_str!("../../../tests/fixtures/wrist_offset-3d.def"),
            include_str!("../../../tests/fixtures/wrist_spherical-3d.def"),
        ];
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s as f64 / u64::MAX as f64) * 360.0 - 180.0
        };
        for xml in fixtures {
            let model = crate::model::parse_robot_def(xml).expect("fixture def");
            let n = model.joint_count();
            for _ in 0..300 {
                let q: Vec<f64> = (0..n).map(|_| next()).collect();
                let full = forward(&model, &q).expect("forward").tcp;
                let fast = forward_tcp(&model, &q).expect("forward_tcp");
                assert_eq!(fast, full, "forward_tcp 必须与 forward.tcp 逐位相同");
            }
            let bad = forward_tcp(&model, &[0.0; 1]).unwrap_err();
            assert!(matches!(bad, FkError::JointCountMismatch { .. }));
        }
    }

    #[test]
    fn tcp_pose_reports_wpr_of_the_chain() {
        // 平面链只绕 Z 转（J1）：FANUC 口径下绕 Z 的是 `R`（`W` 绕 X、`P` 绕 Y）。
        let chain = forward(&planar_chain(), &[90.0, 0.0]).expect("planar chain must solve");
        let tcp = chain.tcp_pose();
        assert!((tcp.x - 0.0).abs() < 1e-9);
        assert!((tcp.y - 1000.0).abs() < 1e-9);
        assert!((tcp.r - 90.0).abs() < 1e-9, "{tcp:?}");
        assert!(tcp.w.abs() < 1e-9, "{tcp:?}");
    }

    #[test]
    fn outer_radius_bound_is_not_underestimated_for_parallel_link_with_prefix_links() {
        // Audit RUST-P2-1: a parallel link at `i` references bound `i - 2`.  When the def
        // has non-joint prefix links, `i - 2 < fj`; the old zero-initialised bounds returned
        // 2mm for a TCP that is actually 1000mm from the base.  Populate prefix bounds.
        let mut links = vec![
            link("LinkBase", -1, false, PxyzRxyz::default()),
            link(
                "Pedestal",
                -1,
                false,
                PxyzRxyz {
                    px: 1000.0,
                    pz: 500.0,
                    ..PxyzRxyz::default()
                },
            ),
            link(
                "Axis1",
                0,
                false,
                PxyzRxyz {
                    pz: 500.0,
                    ..PxyzRxyz::default()
                },
            ),
            link(
                "Axis2",
                1,
                false,
                PxyzRxyz {
                    px: 1000.0,
                    pz: 500.0,
                    ..PxyzRxyz::default()
                },
            ),
        ];
        links[3].parallel_link = Some(ParallelLink {
            joint_axis_index: 0,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        let model = RobotModel {
            name: "PREFIX-PARALLEL".to_string(),
            cad_file: "prefix-parallel-3d.csb".to_string(),
            rods: vec![],
            parallel_crank: Some([1.0, 0.0, 0.0]),
            links,
        };
        let prepared = PreparedModel::new(&model);
        let radius = prepared.outer_radius_mm();
        let zero_tcp = pose::translation(&forward_tcp(&model, &[0.0, 0.0]).expect("fk"));
        let zero_norm = norm3(zero_tcp);
        assert!(
            (zero_norm - 1000.0).abs() < 1e-6,
            "fixture geometry: zero TCP should be 1000mm from base, got {zero_norm}"
        );
        assert!(
            radius >= zero_norm - 1e-9,
            "outer radius {radius} must not underestimate reachable TCP radius {zero_norm}"
        );
        // Also verify sampled configurations stay inside the bound.
        for j1 in [-180.0, -90.0, 0.0, 90.0, 180.0] {
            let p = pose::translation(&forward_tcp(&model, &[j1, 0.0]).expect("fk"));
            assert!(
                norm3(p) <= radius + 1e-9,
                "|TCP|={} > bound {radius}",
                norm3(p)
            );
        }
    }

    #[test]
    fn outer_radius_bound_parallel_link_at_i1_includes_crank_shift() {
        // Audit A-1a: first joint at index 0 (`fj == 0`) + parallel link at i == 1
        // had no `i - 2` reference and silently fell into the additive branch,
        // dropping the four-bar crank displacement (old bound = 0 for a 2000mm TCP).
        let mut links = vec![
            link("Axis1", 0, false, PxyzRxyz::default()),
            link("Axis2", 1, false, PxyzRxyz::default()),
        ];
        links[1].parallel_link = Some(ParallelLink {
            joint_axis_index: 0,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        let model = RobotModel {
            name: "I1-PARALLEL".to_string(),
            cad_file: "i1-parallel-3d.csb".to_string(),
            rods: vec![],
            parallel_crank: Some([1000.0, 0.0, 0.0]),
            links,
        };
        let prepared = PreparedModel::new(&model);
        let radius = prepared.outer_radius_mm();
        let p = pose::translation(&forward_tcp(&model, &[180.0, 0.0]).expect("fk"));
        assert!(
            (norm3(p) - 2000.0).abs() < 1e-6,
            "fixture geometry: crank 2*1000 should reach 2000mm, got {:?} (|p|={})",
            p,
            norm3(p)
        );
        assert!(
            radius >= norm3(p) - 1e-9,
            "outer radius {radius} must cover four-bar crank shift |p|={}",
            norm3(p)
        );
    }

    #[test]
    fn outer_radius_bound_consecutive_parallel_links_include_previous_bound() {
        // Audit A-1b: a second consecutive parallel link used `bounds[i-2]`
        // directly, dropping `d_{i-1}` from the previous parallel link
        // (old bound = 2000mm while the two cranks reach 4000mm).
        let mut links = vec![
            link("Axis1", 0, false, PxyzRxyz::default()),
            link("Axis2", 1, false, PxyzRxyz::default()),
            link("Axis3", 2, false, PxyzRxyz::default()),
        ];
        links[1].parallel_link = Some(ParallelLink {
            joint_axis_index: 0,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        links[2].parallel_link = Some(ParallelLink {
            joint_axis_index: 1,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        let model = RobotModel {
            name: "CONSECUTIVE-PARALLEL".to_string(),
            cad_file: "consecutive-parallel-3d.csb".to_string(),
            rods: vec![],
            parallel_crank: Some([1000.0, 0.0, 0.0]),
            links,
        };
        let prepared = PreparedModel::new(&model);
        let radius = prepared.outer_radius_mm();
        let p = pose::translation(&forward_tcp(&model, &[180.0, 180.0, 0.0]).expect("fk"));
        assert!(
            (norm3(p) - 4000.0).abs() < 1e-6,
            "fixture geometry: two crank chords should reach 4000mm, got {:?} (|p|={})",
            p,
            norm3(p)
        );
        assert!(
            radius >= norm3(p) - 1e-9,
            "outer radius {radius} must include previous parallel link bound (|p|={})",
            norm3(p)
        );
        for q in [
            [0.0, 0.0, 0.0],
            [90.0, 0.0, 0.0],
            [-90.0, 180.0, 0.0],
            [180.0, -180.0, 0.0],
            [45.0, 135.0, 0.0],
        ] {
            let p = pose::translation(&forward_tcp(&model, &q).expect("fk"));
            assert!(
                norm3(p) <= radius + 1e-9,
                "|TCP(q={q:?})|={} > bound {radius}",
                norm3(p)
            );
        }
    }

    #[test]
    fn parallel_offset_axes_are_not_reported_as_coaxial() {
        // J1 在原点、J2 在 x=1000：两根轴平行但**不共线** ⇒ 换 δ 会改变 TCP 位置。
        let model = planar_chain();
        let groups = KinematicModel::indistinguishable_joint_groups(&model);
        assert!(
            groups.is_empty(),
            "平行不共线不能误判成可互换歧义组：{groups:?}"
        );
    }
}
