//! **等效运动学模型拟合器**（`scripts/fit_equiv_model.py` 的 Rust 下沉，ADR-005）。
//!
//! ## 它解决什么问题
//!
//! 厂商 `*-3d.def` 是 **CAD 摆放**、不是运动学真源（`docs/kin-model.md` §3.5）。
//! 而有些机型上它与真机差到米级 ⇒ 关节级判据（G3.1 选解一致率）算不出来。
//! 本模块走第二条路：把 S4 标定采样当**监督信号**，反解出**一台等效模型**（结构 + 参数），
//! 让 FK 能复现真机位姿（验收口径：位置 ≤ 0.05mm、姿态 ≤ 0.01°）。
//!
//! ## 结构（与 [`crate::equiv::EquivModel`] 同构）
//!
//! ```text
//! J1  绕基座 Z 轴（过原点）回转整条臂
//! J2  平行四边形：平台沿圆弧平移、姿态不变（曲柄 = TCP零位 − 弧心）
//! J3  绕 J3 轴（∥ 基座 Y）真回转
//! J4  绕过**当前 TCP**、方向 ∥ 基座 X 的轴转（腕轴过 TCP ⇒ TCP 不动）
//! J5  绕 J5 轴（∥ 基座 Y）转
//! J6  与 J4 同轴
//! ```
//!
//! ## 为什么它在 Rust 里（ADR-005）
//!
//! 它产出的 JSON 就是 [`crate::equiv::EquivModel::from_json`] 的输入，而
//! 「等效模型」的**前向链**已经在 `equiv.rs` 里实现了一遍。拟合器留在 Python 等于：
//! ① 前向链写两份（拟合时验残差用的是 Python 那份，门禁用的是 Rust 那份
//!    ⇒ 「拟合认为残差 0.001mm」与「门禁算出 1mm」可以同时成立）；
//! ② numpy 的最小二乘在 Rust 里只需要十几行「解 3×3 正规方程」。
//!
//! ⇒ 本模块**复用 [`crate::equiv::EquivModel`] 的 `forward`** 来算残差，
//! 保证「拟合时算残差」与「门禁算残差」是**同一份几何**。
//!
//! ## 两条实测血债（都写在代码里）
//!
//! 1. **单轴族的「算不算 0」容差是 0.1°**：真实控制器回读带伺服残差——J4/J6 共轴漂移
//!    ±0.03°、引导残差 ~0.04° 是常态（G13X 实测）；用 1e-9 的理想过滤会把**全部样本**
//!    滤光。拟合数学仍用真实回读值，只有「算不算 0」放宽。
//! 2. **位置链里 J5 轴方向要随上游转**：腕俯仰轴**长在前臂上** ⇒ J3/J4 转了以后它也跟着转。
//!    绕**固定**的 `j5.dir` 转会把 `J4≠0 ∧ J5≠0` 的姿态位置算错最多 ~0.5m
//!    （实测本机 499.8mm），**而姿态仍然对** ⇒ 极隐蔽。这条已在 `equiv::forward` 里改对，
//!    本模块直接复用它，因此不会再犯。
//! 3. **选符号/选读法的比较不许「位置优先」字典序**：J4/J6 符号几乎不动位置、只动姿态
//!    ⇒「worst pos 0.0574 < 0.0689、姿态却翻 180°」的组合会在 `(pos, ori)` 字典序里赢过
//!    真解 `(0.0689, 0.0041)`（2026-12-01 G13X `bisect_pair` 四组合地形实测）⇒ gate 随后
//!    报 180°——**那是选择伪影，不是数据的表示分支**（156 到位行 model_ori_ok=156/156 佐证：
//!    数据里没有任何 180° 翻转行）。判据 = 门归一 `max(wp/GATE_POS_MM, wo/GATE_ORI_DEG)`，
//!    两个门同权，见 [`residuals_win`]。

use std::fmt;

use crate::equiv::{AxisJoint, Domain, EquivModel, Parallelogram, ThroughTcp};
use crate::pose::{self, Pose, rotation_angle_deg_mat};

/// 单轴族「其余轴算不算 0」的容差（度）。见模块文档的血债 ①。
const ZERO_TOL_DEG: f64 = 0.1;

/// 模型自检门：位置（mm）。
pub const GATE_POS_MM: f64 = 0.05;
/// 模型自检门：姿态（度）。
pub const GATE_ORI_DEG: f64 = 0.01;

/// 采样 WPR 三个分量的读法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WprOrder {
    /// 采样给的是 `(R, P, W)`（S4 回读的真口径；`W` 与 `R` 互换）。
    Rpw,
    /// 标准 `(W, P, R)`。
    Wpr,
}

impl WprOrder {
    pub fn as_str(self) -> &'static str {
        match self {
            WprOrder::Rpw => "r-p-w",
            WprOrder::Wpr => "w-p-r",
        }
    }

    fn parse(name: &str) -> Option<WprOrder> {
        match name {
            "r-p-w" => Some(WprOrder::Rpw),
            "w-p-r" => Some(WprOrder::Wpr),
            _ => None,
        }
    }
}

/// 一条标定采样。
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub id: String,
    pub j: [f64; 6],
    /// 实测位置（mm）。
    pub pos: [f64; 3],
    /// 实测姿态三个角（度，**按 [`WprOrder`] 解释**）。
    pub wpr: [f64; 3],
}

/// 拟合失败的「常见原因」提示（[`FitError::AllCandidatesFailed`] 的 Display 与
/// `rgx kin efit` 的 FAIL 块共用**同一份**文本，防两处漂移）。
pub const FIT_COMMON_CAUSES: &str = "常见原因：① 单轴族覆盖的幅值太小（拟合圆的弧太短 ⇒ crank 反解不准）；\
② 采样里用了两种 WPR 读法混着；③ 位姿与关节角不同源（时间戳错位）。";

/// 拟合失败的原因。
#[derive(Debug, Clone, PartialEq)]
pub enum FitError {
    /// 没读到任何可用采样（缺 `xyzwpr_f2` 的行被跳过）。
    NoSamples,
    /// 缺零位姿态。
    NoZeroPose,
    /// 某根轴没有单轴族样本（结构参数定不出来）。
    NoAxisFamily { axis: usize },
    /// 单轴族点数不足以拟合圆（< 2 个非零样本）。
    TooFewPoints { axis: usize, got: usize },
    /// 最小二乘的系统退化（点共线等）。
    DegenerateCircle { axis: usize },
    /// 自检没过门。
    GateFailed {
        worst_pos_mm: f64,
        worst_ori_deg: f64,
    },
    /// **每个被试 WPR 读法都没能产出模型**（缺单轴族 / 点不够 / 圆退化 / forward 失败）。
    ///
    /// ⚠ **不是**「样本里没零位」——那是 [`FitError::NoZeroPose`]。此前这个 case
    /// 误报 "no zero pose in the samples"（`fit()` 的 `best else` 分支），
    /// 把读者引向错误方向（样本里明明有零位），T-09 修。
    AllCandidatesFailed {
        /// 每个被试读法各自的失败原因（人读排障用：真根因在这里面）。
        reasons: Vec<(WprOrder, FitError)>,
    },
    /// 序列化失败。
    Serialize(String),
}

impl fmt::Display for FitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FitError::NoSamples => write!(f, "no usable samples (all rows lack xyzwpr_f2)"),
            FitError::NoZeroPose => write!(f, "no zero pose in the samples"),
            FitError::NoAxisFamily { axis } => {
                write!(
                    f,
                    "no single-axis J{} samples (needed for structure)",
                    axis + 1
                )
            }
            FitError::TooFewPoints { axis, got } => write!(
                f,
                "J{} needs >= 2 single-axis samples to fit a circle, got {got}",
                axis + 1
            ),
            FitError::DegenerateCircle { axis } => write!(
                f,
                "J{} single-axis points are degenerate (collinear) — circle not identifiable",
                axis + 1
            ),
            FitError::GateFailed {
                worst_pos_mm,
                worst_ori_deg,
            } => write!(
                f,
                "model does not meet the gate: worst {worst_pos_mm:.6}mm / {worst_ori_deg:.6}deg \
                 (gate {GATE_POS_MM}mm / {GATE_ORI_DEG}deg)"
            ),
            FitError::AllCandidatesFailed { reasons } => {
                write!(
                    f,
                    "no WPR-order candidate produced a model (this is NOT a missing-zero-pose error)"
                )?;
                for (order, e) in reasons {
                    write!(f, "; {}: {e}", order.as_str())?;
                }
                write!(f, " {FIT_COMMON_CAUSES}")
            }
            FitError::Serialize(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for FitError {}

/// 从 JSONL 文本读采样（`xyzwpr_f2` 缺失的行被跳过——那些行没法当监督信号）。
pub fn load_samples(text: &str) -> Result<Vec<Sample>, FitError> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        // **关节字段口径（2026-12-01 定）**：与 selrate 同款——`j_deg`=与笛卡尔同刻回读
        // （成对默认；失败站的滞留对是合法零位样本），`target_j_deg`=教点（只在
        // arrived==true 时当标签用，那时笛卡尔≈教点位姿、教点无伺服抖动）。
        let arrived_ok = matches!(v.get("arrived"), Some(serde_json::Value::Bool(true)));
        let jsrc = if arrived_ok {
            v.get("target_j_deg").or_else(|| v.get("j_deg"))
        } else {
            v.get("j_deg")
        };
        let Some(jarr) = jsrc.and_then(|x| x.as_array()) else {
            continue;
        };
        if jarr.len() != 6 {
            continue;
        }
        let Some(pose) = v.get("xyzwpr_f2").and_then(|x| x.as_array()) else {
            continue;
        };
        if pose.len() < 6 {
            continue;
        }
        let mut j = [0.0f64; 6];
        let mut pos = [0.0f64; 3];
        let mut wpr = [0.0f64; 3];
        let mut ok = true;
        for (i, x) in jarr.iter().enumerate() {
            match x.as_f64() {
                Some(f) => j[i] = f,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        for i in 0..3 {
            match pose[i].as_f64() {
                Some(f) => pos[i] = f,
                None => ok = false,
            }
            match pose[i + 3].as_f64() {
                Some(f) => wpr[i] = f,
                None => ok = false,
            }
        }
        if !ok {
            continue;
        }
        out.push(Sample {
            id: v
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("?")
                .to_string(),
            j,
            pos,
            wpr,
        });
    }
    if out.is_empty() {
        return Err(FitError::NoSamples);
    }
    Ok(out)
}

/// 把采样姿态按 `order` 解成 `Pose`（仓库口径 `R = Rz(W)·Ry(P)·Rx(R)`）。
fn pose_of(s: &Sample, order: WprOrder) -> crate::pose::Pose {
    let (w, p, r) = match order {
        WprOrder::Rpw => (s.wpr[2], s.wpr[1], s.wpr[0]),
        WprOrder::Wpr => (s.wpr[0], s.wpr[1], s.wpr[2]),
    };
    crate::pose::Pose::new(s.pos[0], s.pos[1], s.pos[2], w, p, r)
}

/// 「只动一根轴」的样本族（其余轴按 [`ZERO_TOL_DEG`] 视为 0）。
fn family(samples: &[Sample], axis: usize) -> Vec<&Sample> {
    samples
        .iter()
        .filter(|s| {
            s.j[axis].abs() > ZERO_TOL_DEG
                && (0..6).all(|k| k == axis || s.j[k].abs() < ZERO_TOL_DEG)
        })
        .collect()
}

/// 最小二乘拟合圆（在 `(x, z)` 平面上的点）→ `(圆心 xz, 半径)`。
///
/// 圆方程：`(x−cx)² + (z−cz)² = r²`
/// 展开成**线性**形式：`x² + z² = 2·cx·x + 2·cz·z + (r² − cx² − cz²)`
/// ⇒ 令 `A` 的行是 `[2x, 2z, 1]`、`b = x²+z²`，解 `A·β = b` 得
/// `β = (cx, cz, r²−cx²−cz²)`。
///
/// ⚠ **`β[0]` 直接就是 `cx`，不是 `2cx`**（2026-12-01 抓到的换算错）：
/// 因为 `A` 的第一列已经是 `2x`，乘出来的就是 `2x·cx`。
/// 多除一个 2 会让圆心落在一半处 ⇒ `crank` 长度从 1050 变成 1675
/// ⇒ 残差从 0.0014mm 变成 1549mm（姿态却仍然对，因为位置链才受 crank 影响）。
fn fit_circle(points: &[(f64, f64)], axis: usize) -> Result<([f64; 2], f64), FitError> {
    if points.len() < 3 {
        return Err(FitError::TooFewPoints {
            axis,
            got: points.len(),
        });
    }
    // 正规方程 AᵀA·β = Aᵀb，A 的行是 [2x, 2z, 1]
    let mut ata = [[0.0f64; 3]; 3];
    let mut atb = [0.0f64; 3];
    for (x, z) in points {
        let row = [2.0 * x, 2.0 * z, 1.0];
        let b = x * x + z * z;
        for i in 0..3 {
            for k in 0..3 {
                ata[i][k] += row[i] * row[k];
            }
            atb[i] += row[i] * b;
        }
    }
    let Some(beta) = solve3(&ata, &atb) else {
        return Err(FitError::DegenerateCircle { axis });
    };
    let cx = beta[0];
    let cz = beta[1];
    let r2 = beta[2] + cx * cx + cz * cz;
    Ok(([cx, cz], r2.max(0.0).sqrt()))
}

/// 3×3 线性方程组（列主元高斯消元）。奇异返回 `None`。
fn solve3(a: &[[f64; 3]; 3], b: &[f64; 3]) -> Option<[f64; 3]> {
    let mut m = [[0.0f64; 4]; 3];
    for i in 0..3 {
        for k in 0..3 {
            m[i][k] = a[i][k];
        }
        m[i][3] = b[i];
    }
    for col in 0..3 {
        // 列主元
        let mut piv = col;
        for row in (col + 1)..3 {
            if m[row][col].abs() > m[piv][col].abs() {
                piv = row;
            }
        }
        if m[piv][col].abs() < 1e-12 {
            return None;
        }
        m.swap(col, piv);
        let d = m[col][col];
        for cell in m[col][col..4].iter_mut() {
            *cell /= d;
        }
        let pivot_row = m[col];
        for (row, row_cells) in m.iter_mut().enumerate() {
            if row == col {
                continue;
            }
            let f = row_cells[col];
            if f == 0.0 {
                continue;
            }
            for (k, cell) in row_cells.iter_mut().enumerate().skip(col) {
                *cell -= f * pivot_row[k];
            }
        }
    }
    Some([m[0][3], m[1][3], m[2][3]])
}

/// 由两个样本定出「绕 +Y 转多少度」的符号（`+1`/`-1`）。
///
/// 绕 `+Y` 转 φ ⇒ `xz` 平面极角变化 `−φ`。
fn arc_sign(center: [f64; 2], p0: [f64; 3], p1: [f64; 3], theta0: f64, theta1: f64) -> f64 {
    let v0 = [p0[0] - center[0], p0[2] - center[1]];
    let v1 = [p1[0] - center[0], p1[2] - center[1]];
    let a0 = v0[1].atan2(v0[0]);
    let a1 = v1[1].atan2(v1[0]);
    let mut delta = (a1 - a0).to_degrees();
    while delta > 180.0 {
        delta -= 360.0;
    }
    while delta < -180.0 {
        delta += 360.0;
    }
    let expected = theta1 - theta0;
    if (delta + expected).abs() < (delta - expected).abs() {
        1.0
    } else {
        -1.0
    }
}

/// 拟合结果：模型 + 自检数字。
#[derive(Debug, Clone)]
pub struct FitOutcome {
    pub model: EquivModel,
    /// 采用的 WPR 读法。
    pub order: WprOrder,
    /// 自检最差位置残差（mm）。
    pub worst_pos_mm: f64,
    /// 自检最差姿态残差（度）。
    pub worst_ori_deg: f64,
    /// 参评样本数。
    pub samples: usize,
    /// 两种读法各自的残差（供人读「为什么选这个」）。
    pub candidates: Vec<(WprOrder, f64, f64)>,
    /// **表示分支行数**（D-001）：矩阵对得上、但 `WPR` 分量落在另一分支的行。
    /// 这类行不是误差；计数必须报出来（不许静默）。
    pub branch_alias_rows: usize,
}

/// 从**拟合样本的覆盖**推出适用域（D-002）：每轴 `[min,max]` + `(J2,J3)` 保守矩形。
///
/// ⚠ 刻意**不用**控制器限位做域：限位是"机器人能不能摆到"（`MOTN-017`），
/// 域是"模型能不能算这个点"。两者混用会把执行侧失败错记成模型误差。
pub fn domain_from_samples(samples: &[Sample]) -> Option<Domain> {
    if samples.is_empty() {
        return None;
    }
    let mut per_axis = [[f64::INFINITY, f64::NEG_INFINITY]; 6];
    let (mut j2lo, mut j2hi) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut j3lo, mut j3hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for s in samples {
        for (i, pair) in per_axis.iter_mut().enumerate() {
            pair[0] = pair[0].min(s.j[i]);
            pair[1] = pair[1].max(s.j[i]);
        }
        j2lo = j2lo.min(s.j[1]);
        j2hi = j2hi.max(s.j[1]);
        j3lo = j3lo.min(s.j[2]);
        j3hi = j3hi.max(s.j[2]);
    }
    Some(Domain {
        per_axis,
        j2_j3: [j2lo, j2hi, j3lo, j3hi],
        samples: samples.len(),
        note: Some("由拟合样本覆盖推出（不是控制器限位）；域外样本不进 model_ok 分母".to_string()),
    })
}

/// 按模型算全部样本的残差 → `(最差位置 mm, 最差姿态 deg)`。
///
/// **复用 [`EquivModel::forward`]**：拟合时算残差与门禁算残差必须是同一份几何
/// （否则「拟合说 0.001mm」与「门禁说 1mm」可以同时成立）。
fn residuals(
    model: &EquivModel,
    samples: &[Sample],
    order: WprOrder,
) -> Result<(f64, f64, usize), FitError> {
    let mut worst_pos = 0.0f64;
    let mut worst_ori = 0.0f64;
    let mut alias_rows = 0usize;
    for s in samples {
        let chain = model
            .forward(&s.j)
            .map_err(|e| FitError::Serialize(format!("forward failed: {e}")))?;
        let p = chain.tcp_position();
        let dp =
            ((p[0] - s.pos[0]).powi(2) + (p[1] - s.pos[1]).powi(2) + (p[2] - s.pos[2]).powi(2))
                .sqrt();
        // 姿态：把实测位姿转成矩阵，与模型的 TCP 姿态比测地角
        let meas = pose_of(s, order).to_mat4();
        let do_ = rotation_angle_deg_mat(&meas, &chain.tcp);
        worst_pos = worst_pos.max(dp);
        worst_ori = worst_ori.max(do_);
        // 表示分支（D-001）：**矩阵对得上**但 WPR 分量落在另一分支 ⇒ 计数，不当误差。
        // 判据用 `is_wpr_branch_alias`（双条件）：只靠"分量差大"会把真误差也数进来。
        let predicted = Pose::from_mat4(&chain.tcp);
        if pose::is_wpr_branch_alias(&pose_of(s, order), &predicted, 0.01, 1.0) {
            alias_rows += 1;
        }
    }
    Ok((worst_pos, worst_ori, alias_rows))
}

/// 两组残差谁胜：**门归一**比较 `max(wp/GATE_POS_MM, wo/GATE_ORI_DEG)`，同分再比姿态、位置。
///
/// 为什么不用 `(wp, wo)` 字典序（血债 ③）：J4/J6 符号几乎不动位置 ⇒「位置略优、姿态翻 180°」
/// 的组合会在字典序里赢过真解，把 180° 的**选择伪影**伪装成「数据表示分支」。
/// 实测地形（2026-12-01 G13X bisect_pair，60 行）：
/// `(s4,s6)=(+1,−1) → (0.0574mm, 179.999995°)` 曾胜出；真解 `(−1,−1) → (0.0689mm, 0.0041°)`。
fn residuals_win(wp: f64, wo: f64, bp: f64, bo: f64) -> bool {
    let score = |p: f64, o: f64| (p / GATE_POS_MM).max(o / GATE_ORI_DEG);
    score(wp, wo)
        .total_cmp(&score(bp, bo))
        .then_with(|| wo.total_cmp(&bo))
        .then_with(|| wp.total_cmp(&bp))
        == std::cmp::Ordering::Less
}

/// 从采样反解结构参数（**结构固定，数值由单轴族拟合**）。
pub(crate) fn build_model(
    samples: &[Sample],
    order: WprOrder,
    name: &str,
) -> Result<EquivModel, FitError> {
    // 零位姿态（其余轴按容差视为 0）
    let zero = samples
        .iter()
        .find(|s| s.j.iter().all(|v| v.abs() < ZERO_TOL_DEG))
        .ok_or(FitError::NoZeroPose)?;
    let tcp_zero = zero.pos;
    let zero_pose = pose_of(zero, order);
    let tcp_zero_wpr = [zero_pose.w, zero_pose.p, zero_pose.r];

    // J1：轨迹圆的圆心 = 轴上的点（在 xy 平面里拟合）
    //
    // ⚠ **不能硬编码成原点**（2026-12-01 实测）：真实机器的底座偏置会让 J1 弧心
    // 离原点几十毫米；硬编码原点时姿态全对、位置却差到 1.5m
    // （因为 J1 是整条臂的平移枢轴）。没有 J1 单轴族时才退回原点。
    let j1_family = family(samples, 0);
    let j1_point = if j1_family.is_empty() {
        [0.0, 0.0, 0.0]
    } else {
        let mut pts1: Vec<(f64, f64)> = j1_family.iter().map(|s| (s.pos[0], s.pos[1])).collect();
        pts1.push((zero.pos[0], zero.pos[1]));
        let (c1, _r1) = fit_circle(&pts1, 0)?;
        [c1[0], c1[1], 0.0]
    };

    // J2：轨迹圆（xz 平面）→ 曲柄 = TCP零位 − 弧心
    let j2_family = family(samples, 1);
    if j2_family.is_empty() {
        return Err(FitError::NoAxisFamily { axis: 1 });
    }
    let mut pts2: Vec<(f64, f64)> = j2_family.iter().map(|s| (s.pos[0], s.pos[2])).collect();
    pts2.push((zero.pos[0], zero.pos[2]));
    let (c2, _r2) = fit_circle(&pts2, 1)?;
    let crank = [tcp_zero[0] - c2[0], 0.0, tcp_zero[2] - c2[1]];
    let j2_sign = arc_sign(c2, zero.pos, j2_family[0].pos, 0.0, j2_family[0].j[1]);

    // J3：同法
    let j3_family = family(samples, 2);
    if j3_family.is_empty() {
        return Err(FitError::NoAxisFamily { axis: 2 });
    }
    let mut pts3: Vec<(f64, f64)> = j3_family.iter().map(|s| (s.pos[0], s.pos[2])).collect();
    pts3.push((zero.pos[0], zero.pos[2]));
    let (c3, _r3) = fit_circle(&pts3, 2)?;
    let j3_sign = arc_sign(c3, zero.pos, j3_family[0].pos, 0.0, j3_family[0].j[2]);

    // J5：同法
    let j5_family = family(samples, 4);
    if j5_family.is_empty() {
        return Err(FitError::NoAxisFamily { axis: 4 });
    }
    let mut pts5: Vec<(f64, f64)> = j5_family.iter().map(|s| (s.pos[0], s.pos[2])).collect();
    pts5.push((zero.pos[0], zero.pos[2]));
    let (c5, _r5) = fit_circle(&pts5, 4)?;
    let j5_sign = arc_sign(c5, zero.pos, j5_family[0].pos, 0.0, j5_family[0].j[4]);

    Ok(EquivModel {
        name: name.to_string(),
        domain: None,      // 由 `fit()` 用样本覆盖填（见 domain_from_samples）
        calibrated: false, // 由调用方在过门后置 true
        source: None,
        note: Some(format!(
            "等效模型：J2 是平行四边形（平台平移、姿态不变），J4/J6 轴过 TCP。\
             `dir` 字段存的是臂坐标系（J1=0）里的**基准**方向；姿态链按 R3·R4·R5·R6 复合，\
             位置链则绕**被上游带转**的实际轴（J4 = 过腕心 C 的 R3·j4.dir、J5 = 过 C 的 R3·R4·j5.dir）\
             ——腕心 C 压在 J4 轴上，J4/J5/J6 不移动 C。\
             ⚠ 别把「dir 固定在臂系」读成「转轴不随上游转」（那是 ff34751 修掉的 490mm 病根）。\
             采样 WPR 分量顺序按 {} 读。",
            order.as_str()
        )),
        tcp_zero,
        tcp_zero_wpr,
        j1: AxisJoint {
            point: j1_point,
            dir: [0.0, 0.0, 1.0],
            sign: 1.0,
        },
        j2: Parallelogram {
            crank,
            dir: [0.0, 1.0, 0.0],
            sign: j2_sign,
        },
        j3: AxisJoint {
            point: [c3[0], 0.0, c3[1]],
            dir: [0.0, 1.0, 0.0],
            sign: j3_sign,
        },
        j4: ThroughTcp {
            dir: [1.0, 0.0, 0.0],
            sign: -1.0,
        },
        j5: AxisJoint {
            point: [c5[0], 0.0, c5[1]],
            dir: [0.0, 1.0, 0.0],
            sign: j5_sign,
        },
        j6: ThroughTcp {
            dir: [1.0, 0.0, 0.0],
            sign: -1.0,
        },
    })
}

/// 腕部（J4/J6）符号：4 种组合里挑**门归一分**最小的（[`residuals_win`]，血债 ③）。
fn search_signs(
    model: &EquivModel,
    samples: &[Sample],
    order: WprOrder,
) -> Result<(EquivModel, f64, f64), FitError> {
    let mut best: Option<(EquivModel, f64, f64)> = None;
    for s4 in [1.0f64, -1.0] {
        for s6 in [1.0f64, -1.0] {
            let mut trial = model.clone();
            trial.j4.sign = s4;
            trial.j6.sign = s6;
            let (wp, wo, _alias) = residuals(&trial, samples, order)?;
            let better = match &best {
                None => true,
                Some((_, bp, bo)) => residuals_win(wp, wo, *bp, *bo),
            };
            if better {
                best = Some((trial, wp, wo));
            }
        }
    }
    // `residuals` 的错误都用 `?` 直接冒泡 ⇒ 走到这里说明四个符号组合一个都没评出来
    // （当前不可达，但真到这儿也不能谎报 "no usable samples"——那是 [`FitError::NoSamples`]）
    best.ok_or(FitError::AllCandidatesFailed {
        reasons: vec![(
            order,
            FitError::Serialize("internal: sign search evaluated no candidate".to_string()),
        )],
    })
}

/// 拟合一台等效模型。
///
/// 两种 WPR 读法都试：哪一读法能让**一台刚体机构**解释全部样本，就用哪一读法。
/// （S4 回读给的是 `(R,P,W)`；按 `(W,P,R)` 读会把 J3/J5 族残差变成 `2×关节角`。）
pub fn fit(samples: &[Sample], name: &str) -> Result<FitOutcome, FitError> {
    let mut candidates = Vec::new();
    // 每个被试读法的失败原因：两种读法都失败时要**如实**报出来（T-09：
    // 此前 `best else` 一律误报 NoZeroPose，样本里有零位也照报，误导排障方向）
    let mut failures: Vec<(WprOrder, FitError)> = Vec::new();
    let mut best: Option<(EquivModel, WprOrder, f64, f64)> = None;
    for order in [WprOrder::Rpw, WprOrder::Wpr] {
        let base = match build_model(samples, order, name) {
            Ok(m) => m,
            Err(e) => {
                // 一种读法定不出结构 ⇒ 记下来继续试另一种（两种都失败才算失败）
                candidates.push((order, f64::INFINITY, f64::INFINITY));
                if matches!(e, FitError::NoZeroPose | FitError::NoSamples) {
                    return Err(e);
                }
                failures.push((order, e));
                continue;
            }
        };
        let (model, wp, wo) = match search_signs(&base, samples, order) {
            Ok(v) => v,
            Err(e) => {
                candidates.push((order, f64::INFINITY, f64::INFINITY));
                if matches!(e, FitError::NoSamples) {
                    return Err(e);
                }
                failures.push((order, e));
                continue;
            }
        };
        candidates.push((order, wp, wo));
        let better = match &best {
            None => true,
            Some((_, _, bp, bo)) => residuals_win(wp, wo, *bp, *bo),
        };
        if better {
            best = Some((model, order, wp, wo));
        }
    }
    let Some((mut model, order, wp, wo)) = best else {
        // 两种读法都没产出模型 —— **不是**缺零位（缺零位在 build_model 第一步
        // 就会以 NoZeroPose 提前 return，走不到这里）
        return Err(FitError::AllCandidatesFailed { reasons: failures });
    };
    if wp > GATE_POS_MM || wo > GATE_ORI_DEG {
        return Err(FitError::GateFailed {
            worst_pos_mm: wp,
            worst_ori_deg: wo,
        });
    }
    model.calibrated = true;
    // 适用域：**由拟合样本覆盖推出**（D-002）。写进模型 JSON，消费者据此分账。
    model.domain = domain_from_samples(samples);
    // 表示分支计数（D-001）：用最终模型再算一遍（`wp/wo` 来自同一次搜索，口径一致）。
    let (_wp, _wo, alias_rows) = residuals(&model, samples, order)?;
    Ok(FitOutcome {
        model,
        order,
        worst_pos_mm: wp,
        worst_ori_deg: wo,
        samples: samples.len(),
        candidates,
        branch_alias_rows: alias_rows,
    })
}

impl FitOutcome {
    /// 产出的模型 JSON（就是 [`EquivModel::from_json`] 的输入）。
    ///
    /// ⚠ 写之前自检能读回：否则错在拟合器却报在消费者（`selrate --equiv`）。
    pub fn model_json(&self, source: &str) -> Result<String, FitError> {
        let mut m = self.model.clone();
        m.source = Some(source.to_string());
        let mut v = serde_json::json!({
            "name": m.name,
            "calibrated": m.calibrated,
            "source": m.source,
            "note": m.note,
            "tcp_zero": m.tcp_zero,
            "tcp_zero_wpr": m.tcp_zero_wpr,
            "j1": {"point": m.j1.point, "dir": m.j1.dir, "sign": m.j1.sign},
            "j2": {"crank": m.j2.crank, "dir": m.j2.dir, "sign": m.j2.sign},
            "j3": {"point": m.j3.point, "dir": m.j3.dir, "sign": m.j3.sign},
            "j4": {"dir": m.j4.dir, "sign": m.j4.sign},
            "j5": {"point": m.j5.point, "dir": m.j5.dir, "sign": m.j5.sign},
            "j6": {"dir": m.j6.dir, "sign": m.j6.sign},
        });
        // 适用域（D-002）：有就写，没有就**不写**（消费者看到没有会报 Undefined，不许当域内）
        if let Some(d) = m.domain.as_ref() {
            v["domain"] = serde_json::json!({
                "per_axis": d.per_axis,
                "j2_j3": d.j2_j3,
                "samples": d.samples,
                "note": d.note,
            });
        }
        // 自检：产出的 JSON 必须能被读回来
        let text =
            serde_json::to_string_pretty(&v).map_err(|e| FitError::Serialize(e.to_string()))?;
        EquivModel::from_json(&text).map_err(|e| {
            FitError::Serialize(format!(
                "internal: emitted model cannot be parsed back ({e})"
            ))
        })?;
        v.as_object_mut()
            .ok_or_else(|| FitError::Serialize("internal: model is not an object".into()))?;
        Ok(format!("{text}\n"))
    }

    /// 人读报告。
    pub fn report_text(&self, samples: usize) -> String {
        let mut s = String::new();
        for (order, wp, wo) in &self.candidates {
            if wp.is_finite() {
                s.push_str(&format!(
                    "order={}: worst pos {wp:.6} mm, worst ori {wo:.6} deg\n",
                    order.as_str()
                ));
            } else {
                s.push_str(&format!("order={}: 结构定不出来（跳过）\n", order.as_str()));
            }
        }
        s.push_str(&format!("\nchosen WPR order: {}\n", self.order.as_str()));
        s.push_str(&format!(
            "model self-check: worst position {:.6} mm, worst orientation {:.6} deg\n",
            self.worst_pos_mm, self.worst_ori_deg
        ));
        s.push_str(&format!(
            "samples: {samples}（门：位置 ≤{GATE_POS_MM}mm、姿态 ≤{GATE_ORI_DEG}°）\n"
        ));
        // 分账（D-001 / D-002）：两个数都要打印，否则「分母是多少」没法核对。
        if let Some(d) = self.model.domain.as_ref() {
            s.push_str(&format!(
                "适用域（样本覆盖，非限位）：{} 个样本；J2∈[{:.3},{:.3}] J3∈[{:.3},{:.3}]\n",
                d.samples, d.j2_j3[0], d.j2_j3[1], d.j2_j3[2], d.j2_j3[3]
            ));
        } else {
            s.push_str("适用域：**未定义**（消费者会报 undefined，不许当域内）\n");
        }
        s.push_str(&format!(
            "表示分支行（矩阵一致、仅 WPR 落在另一分支）：{}/{} 行（不算误差；分母=加载行数，含 arrived:false）\n",
            self.branch_alias_rows, self.samples
        ));
        s
    }
}

/// 从名字解析 WPR 读法（公开给 CLI 用）。
pub fn parse_wpr_order(name: &str) -> Option<WprOrder> {
    WprOrder::parse(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equiv::DomainVerdict;

    /// 造一台合成等效模型，再用它生成采样 ⇒ 拟合器必须能反解回同一台机器。
    ///
    /// 这是「拟合器正确性」的唯一可信判据：**已知真值 → 造样本 → 反解 → 比对**。
    fn synth_model() -> EquivModel {
        EquivModel::from_json(
            r#"{
          "name": "SYNTH fit target",
          "calibrated": true,
          "tcp_zero": [300.0, 0.0, 120.0],
          "tcp_zero_wpr": [0.0, 0.0, 0.0],
          "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
          "j2": {"crank": [300.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
          "j3": {"point": [100.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
          "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
          "j5": {"point": [250.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
          "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}
        }"#,
        )
        .expect("synth model")
    }

    /// 由模型造采样（模拟 S4 回读：(x,y,z, R, P, W) 顺序）。
    ///
    /// ⚠ **单轴族必须覆盖大幅值**（±10/±30/±60/±90，与 `posegen` 的 `AXIS_STEPS`
    /// 同口径）：拟合圆的精度取决于弧长，只取 `+15/+30` 两个小角会让三点挤在同一象限
    /// ⇒ 正规方程病态 ⇒ `crank` 反解出几厘米的偏差。真实采样也不会只有两个小角。
    fn synth_samples(m: &EquivModel) -> Vec<Sample> {
        let mut js: Vec<[f64; 6]> = vec![[0.0; 6]];
        for axis in 0..6 {
            for v in [10.0, 30.0, 60.0, 90.0, -10.0, -30.0, -60.0, -90.0] {
                let mut j = [0.0f64; 6];
                j[axis] = v;
                js.push(j);
            }
        }
        // 几个复合姿态（验残差用）
        for j in [
            [10.0, 20.0, 15.0, 5.0, -10.0, 8.0],
            [-20.0, 35.0, -25.0, 12.0, 20.0, -15.0],
        ] {
            js.push(j);
        }
        js.into_iter()
            .map(|j| {
                let chain = m.forward(&j).expect("fk");
                let p = chain.tcp_position();
                let pose = crate::pose::Pose::from_mat4(&chain.tcp);
                Sample {
                    id: format!("s{:?}", j.map(|v| v as i32)),
                    j,
                    pos: p,
                    // Rpw 读法：(R, P, W)
                    wpr: [pose.r, pose.p, pose.w],
                }
            })
            .collect()
    }

    #[test]
    fn domain_is_derived_from_the_fitting_samples_and_written_to_json() {
        // D-002：适用域必须是**样本覆盖**推出来的，并且随模型 JSON 一起走
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "DOMAIN").expect("fit");
        let d = outcome
            .model
            .domain
            .as_ref()
            .expect("domain must be derived");
        assert_eq!(d.samples, samples.len(), "域必须记下用了多少样本");
        for (i, s) in samples.iter().enumerate() {
            for axis in 0..6 {
                assert!(
                    d.per_axis[axis][0] <= s.j[axis] + 1e-12
                        && d.per_axis[axis][1] >= s.j[axis] - 1e-12,
                    "sample {i} axis {} outside domain",
                    axis + 1
                );
            }
        }
        // 覆盖内的点 = In；覆盖外的点 = Out（且原因里点名轴）
        assert_eq!(
            outcome.model.domain_verdict(&samples[3].j),
            DomainVerdict::In
        );
        match outcome
            .model
            .domain_verdict(&[180.0, 0.0, 0.0, 0.0, 0.0, 0.0])
        {
            DomainVerdict::Out { reason } => assert!(reason.contains("J1"), "{reason}"),
            other => panic!("expected Out, got {other:?}"),
        }
        // JSON 往返：写进去、读回来还在
        let json = outcome.model_json("synth").expect("json");
        assert!(json.contains("\"domain\""), "模型 JSON 必须带 domain");
        // 人读报告也必须带两个分账数（否则"分母是多少"没法核对）
        let report = outcome.report_text(samples.len());
        assert!(report.contains("适用域"), "{report}");
        assert!(report.contains("表示分支行"), "{report}");
        let back = EquivModel::from_json(&json).expect("read back");
        assert!(back.domain.is_some(), "读回来的模型必须仍有域");
        assert!(matches!(
            back.domain_verdict(&[180.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            DomainVerdict::Out { .. }
        ));
    }

    #[test]
    fn branch_alias_rows_count_representation_only_not_real_error() {
        // D-001：把样本的 WPR 全部换成**等价分支** `(W+180, 180−P, R+180)`
        // ⇒ 物理姿态不变 ⇒ 残差仍过门、且每一行都要被记成「表示分支」。
        let truth = synth_model();
        let mut flipped = synth_samples(&truth);
        for s in flipped.iter_mut() {
            // Sample.wpr 是 Rpw 顺序：(R, P, W)
            let (r, p, w) = (s.wpr[0], s.wpr[1], s.wpr[2]);
            s.wpr = [r + 180.0, 180.0 - p, w + 180.0];
        }
        let outcome = fit(&flipped, "FLIPPED").expect("等价分支不许把拟合搞炸");
        assert!(
            outcome.worst_ori_deg <= GATE_ORI_DEG,
            "换分支后姿态残差必须仍过门，实测 {:.6}°",
            outcome.worst_ori_deg
        );
        assert_eq!(
            outcome.branch_alias_rows,
            flipped.len(),
            "每一行都应被记成表示分支（不是误差）"
        );

        // 反向控制：**真**转 5° 的行不许被记成"分支"（残差要如实变大）。
        // 直接在残差函数上验：整批 fit 会因为门不过而报错，那本身也是对的。
        let mut with_real_error = synth_samples(&truth);
        let bad = with_real_error.last_mut().expect("non-empty");
        bad.wpr[2] += 5.0;
        let (_p, wo, alias) =
            residuals(&outcome.model, &with_real_error, WprOrder::Rpw).expect("residuals must run");
        assert!(wo >= 4.9, "真误差必须体现在姿态残差里，实测 {wo:.3}°");
        assert!(
            alias < with_real_error.len(),
            "真误差行不许被算成表示分支（否则会掩盖模型错误）"
        );
    }

    #[test]
    fn the_fitter_recovers_a_known_synthetic_model() {
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "RECOVERED").expect("fit must succeed on clean synthetic data");
        // 门必须过（这是「反解出来了」的定义）
        assert!(
            outcome.worst_pos_mm <= GATE_POS_MM,
            "位置残差 {:.6}mm 超门",
            outcome.worst_pos_mm
        );
        assert!(
            outcome.worst_ori_deg <= GATE_ORI_DEG,
            "姿态残差 {:.6}° 超门",
            outcome.worst_ori_deg
        );
        // 结构参数必须对上真值（允许 1e-6 的数值误差）
        assert!(
            (outcome.model.tcp_zero[0] - truth.tcp_zero[0]).abs() < 1e-6,
            "tcp_zero.x: {} vs {}",
            outcome.model.tcp_zero[0],
            truth.tcp_zero[0]
        );
        assert!(
            (outcome.model.j2.crank[0] - truth.j2.crank[0]).abs() < 1e-5,
            "j2.crank.x: {} vs {}",
            outcome.model.j2.crank[0],
            truth.j2.crank[0]
        );
        assert!(
            (outcome.model.j3.point[0] - truth.j3.point[0]).abs() < 1e-5,
            "j3.point.x: {} vs {}",
            outcome.model.j3.point[0],
            truth.j3.point[0]
        );
        // 符号也要对上（反了会让残差爆炸，但那是因为门把它拦住了；这里显式断言）
        assert_eq!(outcome.model.j3.sign, truth.j3.sign, "J3 符号必须对上");
        assert_eq!(outcome.model.j5.sign, truth.j5.sign, "J5 符号必须对上");
    }

    #[test]
    fn the_fitter_picks_the_wpr_order_that_a_rigid_body_can_explain() {
        // S4 回读是 (R,P,W)；按 (W,P,R) 读会把 J3/J5 族残差变成 2×关节角
        // ⇒ 拟合器必须挑对那一读法
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "ORDER").expect("fit");
        assert_eq!(
            outcome.order,
            WprOrder::Rpw,
            "采样是按 (R,P,W) 造的 ⇒ 必须选 r-p-w 读法；候选 {:?}",
            outcome.candidates
        );
        // 候选里必须有两条（两种读法都试过）
        assert_eq!(outcome.candidates.len(), 2, "两种读法都要试并报出来");
    }

    /// **整体平移是等价的**：给所有采样加同一个偏移，拟合器应当把 `tcp_zero` 与
    /// 各轴圆心**一起平移**，残差仍为 0（这不是缺陷，是刚体变换的规范自由）。
    ///
    /// 这条与下一条合起来说明「过不了门」的判据是**残差**，不是参数值：
    /// 参数可以落在任意等价类里，只要能复现位姿。
    #[test]
    fn a_global_translation_is_absorbed_not_treated_as_an_error() {
        let truth = synth_model();
        let mut samples = synth_samples(&truth);
        for s in samples.iter_mut() {
            s.pos[0] += 100.0;
        }
        let o = fit(&samples, "SHIFTED").expect("整体平移必须能被吸收");
        assert!(
            (o.model.tcp_zero[0] - (truth.tcp_zero[0] + 100.0)).abs() < 1e-6,
            "tcp_zero 必须跟着平移 100mm：{} vs {}",
            o.model.tcp_zero[0],
            truth.tcp_zero[0] + 100.0
        );
        assert!(o.worst_pos_mm <= GATE_POS_MM, "残差仍应过门");
    }

    /// 真正「过不了门」的情形：采样**互相矛盾**（不同样本被加不同偏移）。
    #[test]
    fn contradictory_samples_fail_the_gate_instead_of_producing_a_bad_model() {
        let truth = synth_model();
        let mut samples = synth_samples(&truth);
        for (k, s) in samples.iter_mut().enumerate() {
            // 每个样本偏不同的量 ⇒ 没有任何单台刚体机构能解释全部
            s.pos[0] += (k as f64) * 5.0;
        }
        let r = fit(&samples, "CONTRADICTORY");
        assert!(r.is_err(), "互相矛盾的采样不该拟合出过门模型：{r:?}");
    }

    #[test]
    fn a_missing_single_axis_family_is_named_not_silently_skipped() {
        // 只有零位 + 复合姿态、没有任何 J2 单轴样本 ⇒ 必须点名 J2
        let truth = synth_model();
        let samples: Vec<Sample> = synth_samples(&truth)
            .into_iter()
            .filter(|s| s.j.iter().all(|v| v.abs() < ZERO_TOL_DEG) || s.j[0].abs() > 0.0)
            .filter(|s| s.j[1].abs() < ZERO_TOL_DEG)
            .collect();
        let err = fit(&samples, "NOJ2").expect_err("缺 J2 族必须报错");
        let msg = err.to_string();
        assert!(
            msg.contains("J2"),
            "错误信息要点名缺哪根轴（T-09 后 `zero pose` 逃生口已随误导报错一起删掉）：{msg}"
        );
    }

    /// 回归（T-09）：**有零位**、但两种 WPR 读法都定不出结构（缺 J2 单轴族）⇒ 必须报
    /// [`FitError::AllCandidatesFailed`] 并点名真根因；**不许**再报 "no zero pose"
    /// （样本里明明有零位，那句会把读者引向错误方向）。
    #[test]
    fn both_candidate_orders_failing_reports_all_candidates_failed_not_no_zero_pose() {
        let truth = synth_model();
        let samples: Vec<Sample> = synth_samples(&truth)
            .into_iter()
            .filter(|s| s.j.iter().all(|v| v.abs() < ZERO_TOL_DEG) || s.j[0].abs() > 0.0)
            .filter(|s| s.j[1].abs() < ZERO_TOL_DEG)
            .collect();
        // 前提：样本里确实有零位（否则测的就不是这个 bug）
        assert!(
            samples
                .iter()
                .any(|s| s.j.iter().all(|v| v.abs() < ZERO_TOL_DEG)),
            "测试前提：样本集必须含零位"
        );
        let err = fit(&samples, "NOJ2").expect_err("缺 J2 单轴族必须报错");
        assert!(
            matches!(err, FitError::AllCandidatesFailed { .. }),
            "两种读法都失败必须报 AllCandidatesFailed，实得 {err:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains("J2"),
            "错误信息必须点名真根因（缺 J2 族）：{msg}"
        );
        assert!(
            msg.contains("r-p-w") && msg.contains("w-p-r"),
            "逐读法的失败原因都要报出来：{msg}"
        );
    }

    /// 回归（T-09）：**真**缺零位 ⇒ 仍报 [`FitError::NoZeroPose`]（新变体不许抢这个 case）。
    #[test]
    fn a_genuinely_missing_zero_pose_still_reports_no_zero_pose() {
        let truth = synth_model();
        let samples: Vec<Sample> = synth_samples(&truth)
            .into_iter()
            .filter(|s| !s.j.iter().all(|v| v.abs() < ZERO_TOL_DEG))
            .collect();
        assert!(!samples.is_empty(), "测试前提：样本集非空");
        let err = fit(&samples, "NOZERO").expect_err("缺零位必须报错");
        assert_eq!(
            err,
            FitError::NoZeroPose,
            "真缺零位只许报 NoZeroPose，实得 {err:?}"
        );
    }

    #[test]
    fn the_emitted_json_round_trips_through_equiv_from_json() {
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "ROUNDTRIP").expect("fit");
        let json = outcome.model_json("unit test").expect("json");
        let back = EquivModel::from_json(&json).expect("emitted json must parse back");
        assert!(back.calibrated, "过门的模型必须标 calibrated");
        assert_eq!(back.name, "ROUNDTRIP");
        assert_eq!(back.source.as_deref(), Some("unit test"));
        // 读回后的 FK 必须与拟合器算出来的一致（同一份几何）
        let chain = back
            .forward(&[10.0, 20.0, 15.0, 5.0, -10.0, 8.0])
            .expect("fk");
        let p = chain.tcp_position();
        assert!(p[0].is_finite() && p[0] > 0.0, "FK 要给有限值：{p:?}");
    }

    /// 单轴族的「算不算 0」容差是 0.1°：实测 J4/J6 共轴漂移 ±0.03°、
    /// 引导残差 ~0.04° 是常态 ⇒ 5e-2 度必须算零位；但 1° 的真动作必须算进单轴族。
    ///
    /// ⚠ 这里只测**容差分类**，不测「拟合能过门」：脏零位会让姿态残差正好等于
    /// 那 0.05°（大于门 0.01°）⇒ 拟合器**应该**拒绝——那是正确行为，不是容差失效。
    #[test]
    fn zero_tolerance_admits_servo_residuals_but_still_excludes_real_motion() {
        let truth = synth_model();
        let mut samples = synth_samples(&truth);
        for s in samples.iter_mut() {
            if s.j.iter().all(|v| v.abs() < 1e-9) {
                s.j[3] = 0.05; // 0.05° ⇒ 仍算零位
            }
        }
        // 0.05° 仍被「算零位」的逻辑接受（family(axis=3) 里不该出现它）
        let f3 = family(&samples, 3);
        assert!(
            !f3.iter().any(|s| (s.j[3] - 0.05).abs() < 1e-9),
            "0.05° 的伺服残差必须被视为 0（不算单轴动作）"
        );
        // 但 1° 的真动作必须算进单轴族
        let mut samples2 = synth_samples(&truth);
        for s in samples2.iter_mut() {
            if s.j.iter().all(|v| v.abs() < 1e-9) {
                s.j[3] = 1.0;
            }
        }
        let f3b = family(&samples2, 3);
        assert!(
            f3b.iter().any(|s| (s.j[3] - 1.0).abs() < 1e-9),
            "1° 的真动作必须算进单轴族（否则结构会少一根轴）"
        );
    }

    #[test]
    fn samples_without_a_pose_are_skipped_not_fatal() {
        let text = r#"{"id":"a","j_deg":[0,0,0,0,0,0]}
{"id":"b","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[100,0,0,0,0,0]}"#;
        let s = load_samples(text).expect("load");
        assert_eq!(s.len(), 1, "缺 xyzwpr_f2 的行必须被跳过");
        assert_eq!(s[0].id, "b");
        // 一条都没有 ⇒ 报 NoSamples（不是空 Ok）
        assert_eq!(
            load_samples(r#"{"id":"a","j_deg":[0,0,0,0,0,0]}"#),
            Err(FitError::NoSamples)
        );
    }

    #[test]
    fn taught_joints_win_only_on_arrived_rows() {
        // 口径（2026-12-01）：j_deg=与笛卡尔**同刻回读**（成对默认；失败站的滞留对
        // 是合法零位样本）；target_j_deg=教点（只在 arrived==true 时当标签）。
        let arrived = r#"{"id":"a","arrived":true,"j_deg":[9,9,9,9,9,9],"target_j_deg":[1,2,3,4,5,6],"xyzwpr_f2":[0,0,0,0,0,0]}"#;
        assert_eq!(
            load_samples(arrived).expect("arrived")[0].j,
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            "到位行用教点（无伺服抖动的干净标签）"
        );
        let failed = r#"{"id":"b","arrived":false,"j_deg":[1,2,3,4,5,6],"target_j_deg":[9,9,9,9,9,9],"xyzwpr_f2":[0,0,0,0,0,0]}"#;
        assert_eq!(
            load_samples(failed).expect("failed")[0].j,
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            "失败站必须用同刻回读对（滞留对=合法零位样本，教点没到过）"
        );
        let old = r#"{"id":"c","j_deg":[1,2,3,4,5,6],"xyzwpr_f2":[0,0,0,0,0,0]}"#;
        assert_eq!(
            load_samples(old).expect("old")[0].j,
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
        );
    }

    #[test]
    fn sign_selection_cannot_let_a_flipped_orientation_win_on_position() {
        // 血债 ③ 的实测地形（2026-12-01 G13X bisect_pair 四组合）：
        // (s4,s6)=(+1,−1) 的 (0.0574mm, 179.999995°) 曾在 (pos,ori) 字典序里赢过
        // 真解 (−1,−1) 的 (0.0689mm, 0.0041°) ⇒ gate 报 180°（选择伪影）。
        assert!(
            residuals_win(0.068945, 0.004145, 0.057425, 179.999995),
            "真解（姿态对、位置略差 0.01mm）必须胜过「位置略优、姿态翻 180°」"
        );
        assert!(
            !residuals_win(0.057425, 179.999995, 0.068945, 0.004145),
            "翻转组合不许反超"
        );
        // 位置与姿态都不劣的仍然赢（不矫枉过正）
        assert!(residuals_win(0.05, 0.004, 0.068945, 0.004145));
        // 全面劣化的不许赢
        assert!(!residuals_win(0.09, 0.0041, 0.068945, 0.004145));
    }

    #[test]
    fn wpr_gimbal_branch_is_a_no_op_for_matrix_residuals() {
        // 「表示分支」(W,P,R) ≡ (W+180, 180−P, R+180) 在仓库口径 R=Rz(W)·Ry(P)·Rx(R)
        // 下是**同一个旋转矩阵** ⇒ 拟合/门禁比的是矩阵 ⇒ 分支免疫，「两支都试」是恒等操作。
        // 这条判据把这个事实钉死：谁再报「180° 表示分支」，先看是不是选择伪影（血债 ③）。
        let a = crate::pose::Pose::new(0.0, 0.0, 0.0, 30.0, 20.0, -40.0).to_mat4();
        let b = crate::pose::Pose::new(0.0, 0.0, 0.0, 210.0, 160.0, 140.0).to_mat4();
        let ang = crate::pose::rotation_angle_deg_mat(&a, &b);
        assert!(ang < 1e-9, "万向锁等价支必须是同一矩阵（实测角度 {ang}）");
    }
}
