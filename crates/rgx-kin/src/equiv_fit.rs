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
///
/// **2026-12-12 字母订正后**（`Pose` 的 `w` 改回绕 X、`r` 改回绕 Z，与 FANUC 同字母，
/// 见 [`crate::pose`] 模块文档）：S4 回读 `xyzwpr_f2` 的真内容已经是**标准**
/// `(W, P, R)` —— 当年叫它「`(R, P, W)`」用的是仓库把 W/R 反着当字母名的旧口径，
/// 同一个数组在 FANUC 字母下就是标准序。⇒ 拟合器选中的读法从 `Rpw` 变成 `Wpr`，
/// **残差与参数一个字节不变**（数组没变，只是名字正过来了）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WprOrder {
    /// 采样给的是 `(R, P, W)`（首位是绕 Z 的角）—— 与 FANUC 标准序相反。
    Rpw,
    /// 标准 `(W, P, R)`（首位是绕 X 的角）。**S4 回读的真口径**。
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
    /// **教点**关节角（`target_j_deg`）。与 `j`（实际回读）不是同一刻的读数，
    /// 两者的差就是「标签同刻性」证据（T-11）。
    pub target_j: Option<[f64; 6]>,
    /// **实际回读**关节角（`j_deg` 字段本身）。当 `arrived==true` 时 `j` 取的是
    /// `target_j`（教点），回读值另存这里 ⇒ 两者的差才是「同刻性」证据。
    pub j_readback: Option<[f64; 6]>,
    /// 行里的 `arrived` 旗标（`None` = 老文件没这个字段）。
    /// 只有 `Some(true)` 的行才用 `target_j` 当标签 ⇒ 也才是同刻性可判定的分母。
    pub arrived: Option<bool>,
}

/// 「标签同刻性」阈值（度）：`j_deg` 与 `target_j_deg` 差超过它，说明这一行的关节读数
/// 与笛卡尔位姿**不来自同一刻**（T-11）。
///
/// 1e-4° 在 330L 的 J2/J3 曲柄（1050mm）上是 1.8µm，比实测残差 p95（0.0005mm 量级）
/// 小一个数量级 ⇒ 只标记真错位，不吃正常读数噪声。
pub const ARRIVAL_GAP_DEG: f64 = 1e-4;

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
    /// 样本 JSONL 坏行（1-based 行号 + 字段/JSON 语义）。
    ///
    /// 与 [`FitError::NoSamples`] 不同：`NoSamples` 是「全是缺 `xyzwpr_f2` 的合法行」，
    /// 本变体是「非空行本身坏了」（坏 JSON / 顶层非对象 / 字段错形 / 非数字 / 非有限）。
    BadSamples(String),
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
            FitError::BadSamples(m) => write!(f, "bad samples: {m}"),
        }
    }
}

impl std::error::Error for FitError {}

/// 从 JSONL 文本读采样（逐行 1-based 行号；坏行报 `Err`，不再静默丢弃）。
///
/// ## 输入契约
///
/// - 空行（`trim` 后为空）跳过；
/// - 非空行必须是合法 JSON **对象**，否则 `Err(FitError::BadSamples(..))`
///   （消息含 `line N` 与 JSON 语义 + 截断原文摘要，不打印超长整行）；
/// - `xyzwpr_f2` **缺省或为 `null`** = 无监督姿态的合法行，跳过（**不是**错误）；
///   全部行都因此跳过 ⇒ `Err(FitError::NoSamples)`；
/// - `xyzwpr_f2` **存在**时必须是数组、长度 ≥ 6、前 6 项都是有限数字
///   （非数组 / 长度不足 / 含非数字 / 非有限 ⇒ 报行号+字段 `Err`）；
/// - `j_deg` / `target_j_deg` 只要出现就必须是长度 6 的有限数字数组
///   （`target_j_deg` 缺省允许；出现坏类型/长度/非数字/非有限 ⇒ 报 `Err`）；
/// - `arrived` 缺省或 `null` ⇒ `None`；bool ⇒ `Some(b)`；其它类型报 `Err`；
/// - `id` 缺省/非字符串延续旧口径记 `"?"`。
///
/// ## 关节标签口径（2026-12-01 定，保持不变）
///
/// 与 selrate 同款——`j_deg`=与笛卡尔同刻回读（成对默认；失败站的滞留对是合法
/// 零位样本），`target_j_deg`=教点（只在 `arrived==true` 时当标签用，那时
/// 笛卡尔≈教点位姿、教点无伺服抖动）。
pub fn load_samples(text: &str) -> Result<Vec<Sample>, FitError> {
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let lineno = idx + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line).map_err(|e| {
            FitError::BadSamples(format!(
                "line {lineno}: not JSON: {e}; source: \"{}\"",
                line_snippet(line)
            ))
        })?;
        if !v.is_object() {
            return Err(FitError::BadSamples(format!(
                "line {lineno}: top-level JSON must be an object, got {}; source: \"{}\"",
                json_type(&v),
                line_snippet(line)
            )));
        }
        let id = v.get("id").and_then(|x| x.as_str());
        let arrived = match v.get("arrived") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Bool(b)) => Some(*b),
            Some(other) => {
                return Err(bad_line(
                    lineno,
                    id,
                    format!("arrived must be a bool (or null), got {}", json_type(other)),
                ));
            }
        };
        let j_deg = match v.get("j_deg") {
            None => None,
            Some(x) => Some(parse_j6(x, lineno, id, "j_deg")?),
        };
        let target_j = match v.get("target_j_deg") {
            None => None,
            Some(x) => Some(parse_j6(x, lineno, id, "target_j_deg")?),
        };
        // 缺 / null `xyzwpr_f2` = 无监督姿态的合法行 ⇒ 跳过（不是坏行）。
        let pose = match v.get("xyzwpr_f2") {
            None | Some(serde_json::Value::Null) => continue,
            Some(x) => x,
        };
        let parr = pose.as_array().ok_or_else(|| {
            bad_line(
                lineno,
                id,
                format!(
                    "xyzwpr_f2 must be an array of >= 6 finite numbers, got {}",
                    json_type(pose)
                ),
            )
        })?;
        if parr.len() < 6 {
            return Err(bad_line(
                lineno,
                id,
                format!("xyzwpr_f2 must have at least 6 numbers, got {}", parr.len()),
            ));
        }
        let mut pos = [0.0f64; 3];
        let mut wpr = [0.0f64; 3];
        for (i, x) in parr.iter().take(6).enumerate() {
            let f = x.as_f64().ok_or_else(|| {
                bad_line(
                    lineno,
                    id,
                    format!("xyzwpr_f2[{i}] is not a number ({})", json_type(x)),
                )
            })?;
            if !f.is_finite() {
                return Err(bad_line(
                    lineno,
                    id,
                    format!("xyzwpr_f2[{i}] is not finite"),
                ));
            }
            if i < 3 {
                pos[i] = f;
            } else {
                wpr[i - 3] = f;
            }
        }
        // 标签关节：arrived==true 用教点（缺省回落 j_deg），否则用同刻回读 j_deg。
        let j = if arrived == Some(true) {
            target_j
                .or(j_deg)
                .ok_or_else(|| bad_line(lineno, id, "missing j_deg (and target_j_deg)"))?
        } else {
            j_deg.ok_or_else(|| bad_line(lineno, id, "missing j_deg"))?
        };
        // 标签同刻性证据（T-11）：教点关节角与 arrived 旗标都留着，别只留标签。
        out.push(Sample {
            id: id.unwrap_or("?").to_string(),
            j,
            pos,
            wpr,
            target_j,
            j_readback: j_deg,
            arrived,
        });
    }
    if out.is_empty() {
        return Err(FitError::NoSamples);
    }
    Ok(out)
}

/// 行内原文摘要（最多 120 字符；超长行截断加省略号）。
fn line_snippet(line: &str) -> String {
    const MAX_CHARS: usize = 120;
    let mut out: String = line.chars().take(MAX_CHARS).collect();
    if line.chars().count() > MAX_CHARS {
        out.push('…');
    }
    out
}

fn json_type(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "bool",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

fn bad_line(lineno: usize, id: Option<&str>, why: impl fmt::Display) -> FitError {
    match id.filter(|s| !s.is_empty()) {
        Some(id) => {
            let short: String = id.chars().take(64).collect();
            FitError::BadSamples(format!("line {lineno} (id={short:?}): {why}"))
        }
        None => FitError::BadSamples(format!("line {lineno}: {why}")),
    }
}

fn parse_j6(
    v: &serde_json::Value,
    lineno: usize,
    id: Option<&str>,
    field: &str,
) -> Result<[f64; 6], FitError> {
    let arr = v.as_array().ok_or_else(|| {
        bad_line(
            lineno,
            id,
            format!(
                "{field} must be an array of 6 finite numbers, got {}",
                json_type(v)
            ),
        )
    })?;
    if arr.len() != 6 {
        return Err(bad_line(
            lineno,
            id,
            format!("{field} must have exactly 6 numbers, got {}", arr.len()),
        ));
    }
    let mut out = [0.0f64; 6];
    for (i, x) in arr.iter().enumerate() {
        let f = x.as_f64().ok_or_else(|| {
            bad_line(
                lineno,
                id,
                format!("{field}[{i}] is not a number ({})", json_type(x)),
            )
        })?;
        if !f.is_finite() {
            return Err(bad_line(lineno, id, format!("{field}[{i}] is not finite")));
        }
        out[i] = f;
    }
    Ok(out)
}

/// 把采样姿态按 `order` 解成 `Pose`（FANUC 口径 `R = Rz(R)·Ry(P)·Rx(W)`：`order`
/// 描述的是数据里三个分量的**字母顺序**）。
fn pose_of(s: &Sample, order: WprOrder) -> crate::pose::Pose {
    let (w, p, r) = match order {
        WprOrder::Rpw => (s.wpr[2], s.wpr[1], s.wpr[0]),
        WprOrder::Wpr => (s.wpr[0], s.wpr[1], s.wpr[2]),
    };
    crate::pose::Pose::new(s.pos[0], s.pos[1], s.pos[2], w, p, r)
}

/// 「只动一根轴」的样本族（其余轴视为 0）。
///
/// ## 容差为什么不能只看角度（2026-12-01 T-07 根因）
///
/// 旧版用固定 `|j[k]| < 0.1°` 判「这根轴没动」。对**大杠杆**轴这是错的：
/// 330L 的 J2 在平行四边形上 crank = 1050mm ⇒ `J2 = −0.02°` 就是
/// `1050 × 0.02 × π/180 = 0.366mm` 的径向位移，而模型门只有 0.05mm。
/// 实测（`bulk330l_all.jsonl`）：行 `m_pair_0832`（靶值 J2 = −0.02°）被当成
/// 「J1 单轴族」混进拟圆 ⇒ 圆心偏移 0.0466mm ⇒ **J1=180° 处残差 0.104mm（门 0.05）**。
///
/// ⇒ 判据改成**位移预算**：其余轴的角 × 该轴杠杆（拟合出的轨迹半径）必须 < `ZERO_DISP_MM`。
/// 杠杆为 0（J4/J6 不过 TCP、或该轴无家族）时退回角度容差。
/// 实测：加上这条后 J1 族从 18 行变 17 行，**只丢掉 `m_pair_0832`**，其他三族一行不动。
fn family<'a>(samples: &'a [Sample], axis: usize, levers: &[f64; 6]) -> Vec<&'a Sample> {
    samples
        .iter()
        .filter(|s| {
            s.j[axis].abs() > ZERO_TOL_DEG
                && (0..6).all(|k| k == axis || zero_like(s.j[k], levers[k]))
        })
        .collect()
}

/// 位移预算（mm）：一根「算不算零」的轴最多允许把 TCP 挪多远。
///
/// 取模型门（0.05mm）的一半：拟合用的样本自身的定位误差必须明显小于模型门，
/// 否则「拟合出的参数」里就埋了样本的脏量，门禁再严也没意义。
const ZERO_DISP_MM: f64 = 0.025;

/// `j_deg` 是否可以算作「这根轴在零位」。
///
/// 有杠杆（该轴确实会移动 TCP）时用**位移**判，否则用角度。
fn zero_like(j_deg: f64, lever_mm: f64) -> bool {
    if lever_mm > 1.0 {
        j_deg.to_radians().abs() * lever_mm < ZERO_DISP_MM
    } else {
        j_deg.abs() < ZERO_TOL_DEG
    }
}

/// 每根轴的**杠杆**：只动该轴时 TCP 的轨迹半径（mm）。
///
/// 先算这个才能判「别的轴是否真在零位」（见 [`family`]）。
/// 拿不到的轴（无家族样本、或虽有家族但点太少拟合不出圆）给 0 ⇒ 退回角度容差。
fn axis_levers(samples: &[Sample], zero: &Sample) -> [f64; 6] {
    let mut levers = [0.0f64; 6];
    for (axis, lever) in levers.iter_mut().enumerate() {
        // 用纯角度口径先选族（此时还没杠杆可用），拟合圆拿半径当杠杆
        let pts: Vec<(f64, f64)> = samples
            .iter()
            .filter(|s| {
                s.j[axis].abs() > ZERO_TOL_DEG
                    && (0..6).all(|k| k == axis || s.j[k].abs() < ZERO_TOL_DEG)
            })
            .map(|s| {
                if axis == 0 {
                    (s.pos[0], s.pos[1])
                } else {
                    (s.pos[0], s.pos[2])
                }
            })
            .collect();
        if pts.len() < 2 {
            continue; // 无家族 ⇒ 杠杆未知 ⇒ 0（退回角度容差）
        }
        let mut all = pts;
        if axis == 0 {
            all.push((zero.pos[0], zero.pos[1]));
        } else {
            all.push((zero.pos[0], zero.pos[2]));
        }
        // 这里**不抗差**：杠杆只需要量级（判断 0.02° 是否算零），精度无关。
        if let Ok((_c, r)) = least_squares_circle(&all, axis) {
            *lever = r;
        }
    }
    levers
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
/// 拟圆结果（含**剔除记录**）。
///
/// 为什么不能只返回圆心：抗差拟合会**丢弃样本**，而“静默丢数据”是另一条红线
/// （与「计数器为 0 当没有问题」同型）。剔了哪些行、为啥剔，必须能报出来。
#[derive(Debug, Clone)]
pub struct CircleFit {
    /// 圆心 `(cx, cz)`（在传入的二维平面里）。
    pub center: [f64; 2],
    /// 半径。
    pub radius: f64,
    /// 被剔除的点数（0 = 全部合格）。
    pub rejected: usize,
    /// 被剔除点的人读描述（索引 + 径向偏差 + 稳健 z）。
    pub rejected_rows: Vec<String>,
    /// 稳健尺度（MAD 归一到 σ 的估计，mm）。
    pub robust_sigma: f64,
}

/// 抗差阈值：径向残差的**稳健 z 分数**超过它就当离群点。
///
/// 选 8 的依据（330L 真数据实测）：干净行的稳健 z 最大 2.2，
/// 脏行 `m_pair_0832` 是 **30.3** ⇒ 中间有整整一个数量级的空地，8 落在空地里。
/// 阈值取 8（而不是 3）是为了**不误删正常伺服抖动**：真数据的半径残差
/// 本身就到 0.03mm 量级，用 3σ 会在抖动尖上稳不住。
const CIRCLE_ROBUST_Z: f64 = 8.0;

/// 最小二乘拟合圆（`(x, z)` 平面上的点）→ `(圆心 xz, 半径)`。**不做抗差**。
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
    let fit = circle_fit_report(points, axis)?;
    Ok((fit.center, fit.radius))
}

/// **抗差**拟圆：先最小二乘，再用 `MAD` 稳健尺度剔离群点、重拟。
///
/// ## 为什么必须抗差（2026-12-01 T-07 实测，330L）
///
/// 普通最小二乘既不抗差也没法从残差里区分「抖动」与「脏点」：
/// `bulk330l_all.jsonl` 的 J1 单轴族 19 个点里有 1 行（`m_pair_0832`）径向偏 **0.346mm**
/// （稳健 z = 30.3，其余行 ≤ 2.2）⇒ 圆心从 `(0,0)` 拖到 `|c| = 0.023mm`
/// ⇒ **J1=180° 处残差翻倍到 0.104mm（门 0.05）**；只剔这一行就是 **0.014mm**。
///
/// 那个脏点本身是**合法采样**（它是 pair 行，靶值 J2 = −0.02°）——
/// 锅不在数据，在 [`family`] 用 0.1° 容差把它算进了「J1 单轴族」，
/// 而 1050mm 曲柄上 0.02° = **0.3665mm 径向位移**（实测半径偏差 −0.338mm，量级对上）。
/// 两件事一起修：① 这里抗差；② [`family`] 不再把大曲柄上的小角度当“零”（见 `zero_like_tol`）。
fn circle_fit_report(points: &[(f64, f64)], axis: usize) -> Result<CircleFit, FitError> {
    let mut idx: Vec<usize> = (0..points.len()).collect();
    let mut rejected_rows: Vec<String> = Vec::new();
    let mut robust_sigma = 0.0f64;

    // 两轮：第一轮定尺度，第二轮剔完重拟。足够——离群点不会“反弹”（剔完尺度只会变小）。
    let mut center;
    let mut radius;
    for _round in 0..2 {
        let kept: Vec<(f64, f64)> = idx.iter().map(|&i| points[i]).collect();
        let (c, r) = least_squares_circle(&kept, axis)?;
        center = c;
        radius = r;
        if kept.len() < 4 {
            // 点太少时没有统计意义（也剔不动了）：直接收工
            break;
        }
        // 径向残差 → MAD 稳健尺度
        let mut dev: Vec<f64> = kept
            .iter()
            .map(|(x, z)| ((x - center[0]).hypot(z - center[1]) - radius).abs())
            .collect();
        let mut sorted = dev.clone();
        sorted.sort_by(f64::total_cmp);
        let mad = median_sorted(&sorted);
        // MAD → σ 的常用归一常数（正态下一致）
        robust_sigma = 1.4826 * mad;
        if robust_sigma <= 0.0 {
            // 完美圆（合成数据）：没有可剔的东西
            break;
        }
        let mut drop_new = false;
        for (pos, &i) in idx.clone().iter().enumerate() {
            let z = dev[pos] / robust_sigma;
            if z > CIRCLE_ROBUST_Z {
                rejected_rows.push(format!(
                    "#{i} 径向偏差 {:.6}mm（稳健 z={z:.1} > {CIRCLE_ROBUST_Z}）",
                    dev[pos]
                ));
                idx.remove(pos);
                drop_new = true;
                break; // idx 已变，重扫
            }
        }
        dev.clear();
        if !drop_new {
            break;
        }
    }
    let kept: Vec<(f64, f64)> = idx.iter().map(|&i| points[i]).collect();
    let (c, r) = least_squares_circle(&kept, axis)?;
    Ok(CircleFit {
        center: c,
        radius: r,
        rejected: rejected_rows.len(),
        rejected_rows,
        robust_sigma,
    })
}

/// 已排序切片的中间值。
fn median_sorted(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        0.5 * (sorted[n / 2 - 1] + sorted[n / 2])
    }
}

/// 纯最小二乘拟圆（无抗差）。见 [`fit_circle`] 的公式推导。
fn least_squares_circle(points: &[(f64, f64)], axis: usize) -> Result<([f64; 2], f64), FitError> {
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
    /// **超门行数**（T-07）：`max(pos/GATE_POS_MM, ori/GATE_ORI_DEG) > 1` 的行数。
    ///
    /// 过门时它必为 0，但**仍要报出来**：「超门行 0 行」与「没统计」是两回事
    /// （本仓踩过：计数器为 0 当成「没有问题」的证据，被推翻过两次）。
    pub outlier_rows: usize,
    /// 位置残差分位数（mm）：`p50 / p95 / p99 / max`。
    ///
    /// 用来判「最差值是几个离群点撑起来的，还是整片系统性偏差」（T-07）。
    pub pos_quantiles: [f64; 4],
    /// **标签同刻性**（T-11）：标签取自 `target_j_deg` 且 `Δj > ` [`ARRIVAL_GAP_DEG`] 的行数。
    /// 这类行的关节读数与笛卡尔位姿不是同一刻 ⇒ 残差里混着采样侧错位。
    pub arrival_gap_rows: usize,
    /// 上述行里最大的 `Δj`（度）。
    pub arrival_gap_max_deg: f64,
    /// 同刻性可判定的**分母**：标签取自 `target_j_deg` 的行数（`arrived==true` 且带 `target_j_deg`）。
    pub target_labelled_rows: usize,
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
    // ⚠ **单一实现**：逐行残差只算一遍（[`row_residuals`]），本函数只是它的汇总。
    // 两份实现 = 「拟合说 0.05mm、门禁说 0.104mm」可以同时成立（血债 ④的同型）。
    let rows = row_residuals(model, samples, order)?;
    let worst_pos = rows.iter().map(|r| r.pos_mm).fold(0.0f64, f64::max);
    let worst_ori = rows.iter().map(|r| r.ori_deg).fold(0.0f64, f64::max);
    let alias_rows = rows.iter().filter(|r| r.branch_alias).count();
    Ok((worst_pos, worst_ori, alias_rows))
}

/// 一条样本在最终模型下的残差（T-07 诊断用）。
///
/// 为什么需要它：`fit()` 过不了门就只返回一个 `worst`，而 **`worst` 不告诉你它是
/// 1~2 个离群点撑起来的、还是整片系统性偏差**——这两种情况的处置完全相反
/// （前者写 outlier 规则，后者判「这台机型不用等效模型」）。
#[derive(Debug, Clone)]
pub struct RowResidual {
    pub id: String,
    pub j: [f64; 6],
    /// 位置残差（mm）。
    pub pos_mm: f64,
    /// 姿态残差（度，矩阵测地角）。
    pub ori_deg: f64,
    /// 门归一分 `max(pos/GATE_POS_MM, ori/GATE_ORI_DEG)`；>1 即超门。
    pub gate_ratio: f64,
    /// 这条样本是否属于某根轴的**单轴族**（0 基轴号）。
    /// 单轴族的残差直接反映「拟合圆」的质量，与其他行不是同一类证据。
    pub family_axis: Option<usize>,
    /// 表示分支行（矩阵一致、仅 WPR 分量落在另一分支）⇒ 不算误差。
    pub branch_alias: bool,
    /// 标签同刻性：`max|j - target_j|`（度）。**只有**用 `target_j` 当标签的行
    /// （`arrived == true` 且行里有 `target_j_deg`）才是可判定的差值；其余行记 0。
    pub label_gap_deg: f64,
    /// 本行的标签是否取自 `target_j_deg`（= 同刻性可判定的分母成员）。
    pub target_labelled: bool,
}

/// 诊断结果：**拟合出的模型 + 逐行残差（不判门）**。
///
/// `fit()` = 本结构 + 门检查 + 适用域 + 分支计数。分开是为了让
/// 「过不了门」也能拿到分位数证据（T-07），而不是只剩一个 `worst`。
pub struct FitRun {
    pub model: EquivModel,
    pub order: WprOrder,
    pub candidates: Vec<(WprOrder, f64, f64)>,
    pub rows: Vec<RowResidual>,
}

/// 逐行残差（口径与 [`residuals`] 相同：同一份 `forward`）。
pub fn row_residuals(
    model: &EquivModel,
    samples: &[Sample],
    order: WprOrder,
) -> Result<Vec<RowResidual>, FitError> {
    let mut rows = Vec::with_capacity(samples.len());
    for s in samples {
        let chain = model
            .forward(&s.j)
            .map_err(|e| FitError::Serialize(format!("forward failed: {e}")))?;
        let p = chain.tcp_position();
        let pos_mm =
            ((p[0] - s.pos[0]).powi(2) + (p[1] - s.pos[1]).powi(2) + (p[2] - s.pos[2]).powi(2))
                .sqrt();
        let meas = pose_of(s, order);
        let ori_deg = rotation_angle_deg_mat(&meas.to_mat4(), &chain.tcp);
        let predicted = Pose::from_mat4(&chain.tcp);
        let family_axis = (0..6).find(|&axis| {
            s.j[axis].abs() > ZERO_TOL_DEG
                && (0..6).all(|k| k == axis || s.j[k].abs() < ZERO_TOL_DEG)
        });
        // 标签取自 `target_j` 时，`s.j` 就是教点 ⇒ 同刻性要拿**回读**比教点
        // （拿 `s.j` 比 target 恒等于 0，那个计数器会永远报 0 —— 自己踩过）。
        let target_labelled =
            s.arrived == Some(true) && s.target_j.is_some() && s.j_readback.is_some();
        let label_gap_deg = match (target_labelled, s.target_j, s.j_readback) {
            (true, Some(t), Some(r)) => (0..6).map(|i| (r[i] - t[i]).abs()).fold(0.0f64, f64::max),
            _ => 0.0,
        };
        rows.push(RowResidual {
            id: s.id.clone(),
            j: s.j,
            pos_mm,
            ori_deg,
            gate_ratio: (pos_mm / GATE_POS_MM).max(ori_deg / GATE_ORI_DEG),
            family_axis,
            branch_alias: pose::is_wpr_branch_alias(&meas, &predicted, 0.01, 1.0),
            label_gap_deg,
            target_labelled,
        });
    }
    Ok(rows)
}

impl FitRun {
    pub fn worst_pos(&self) -> f64 {
        self.rows.iter().map(|r| r.pos_mm).fold(0.0, f64::max)
    }

    pub fn worst_ori(&self) -> f64 {
        self.rows.iter().map(|r| r.ori_deg).fold(0.0, f64::max)
    }

    pub fn gate_ok(&self) -> bool {
        self.worst_pos() <= GATE_POS_MM && self.worst_ori() <= GATE_ORI_DEG
    }

    /// 超门行（`gate_ratio > 1`）的条数。
    pub fn outlier_rows(&self) -> usize {
        self.rows.iter().filter(|r| r.gate_ratio > 1.0).count()
    }

    /// 标签同刻性可判定的**分母**：标签取自 `target_j_deg` 的行数。
    pub fn target_labelled_rows(&self) -> usize {
        self.rows.iter().filter(|r| r.target_labelled).count()
    }

    /// `Δj = max|j - target| > ` [`ARRIVAL_GAP_DEG`] 的行数（T-11）。
    ///
    /// 这类行的关节读数与笛卡尔位姿不是同一刻 ⇒ 它的残差里混着**采样侧错位**，
    /// 不能算到模型头上。**必须带分母**（`target_labelled_rows()`）报。
    pub fn arrival_gap_rows(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.target_labelled && r.label_gap_deg > ARRIVAL_GAP_DEG)
            .count()
    }

    /// 上述行里最大的 `Δj`（度）。
    pub fn arrival_gap_max_deg(&self) -> f64 {
        self.rows
            .iter()
            .filter(|r| r.target_labelled)
            .map(|r| r.label_gap_deg)
            .fold(0.0f64, f64::max)
    }

    /// 诊断正文：分位数 + 按单轴族 / 按 J3 区段分组 + 最差若干行。
    ///
    /// 「0.104mm 是离群还是系统性」只能靠这三个视角同时看：
    /// - **分位数**：p50 与 p99 差距大 ⇒ 少数点撑起来的；p50 本身就近门 ⇒ 系统性。
    /// - **按轴族**：只有某一族差 ⇒ 那根轴的拟合圆有问题，不是整台机器。
    /// - **按 J3 区段**：只在深 J3 差 ⇒ 结构（平行四边形/前臂）在该区段不成立。
    pub fn diagnosis_text(&self, top: usize) -> String {
        let mut s = String::new();
        s.push_str(&format!(
            "模型参数：j1.point=[{:.6},{:.6},{:.6}]（|xy|={:.6}mm） tcp_zero=[{:.4},{:.4},{:.4}]\n",
            self.model.j1.point[0],
            self.model.j1.point[1],
            self.model.j1.point[2],
            self.model.j1.point[0].hypot(self.model.j1.point[1]),
            self.model.tcp_zero[0],
            self.model.tcp_zero[1],
            self.model.tcp_zero[2]
        ));
        s.push_str(&format!(
            "  j2.crank=[{:.4},{:.4},{:.4}] |{:.4}|mm  j3.point=[{:.4},{:.4},{:.4}]  j5.point=[{:.4},{:.4},{:.4}]\n",
            self.model.j2.crank[0],
            self.model.j2.crank[1],
            self.model.j2.crank[2],
            self.model.j2.crank[0].hypot(self.model.j2.crank[2]),
            self.model.j3.point[0],
            self.model.j3.point[1],
            self.model.j3.point[2],
            self.model.j5.point[0],
            self.model.j5.point[1],
            self.model.j5.point[2]
        ));
        let mut pos: Vec<f64> = self.rows.iter().map(|r| r.pos_mm).collect();
        let mut ori: Vec<f64> = self.rows.iter().map(|r| r.ori_deg).collect();
        pos.sort_by(f64::total_cmp);
        ori.sort_by(f64::total_cmp);
        s.push_str(&format!(
            "残差分位（{} 行）：位置 p50 {:.6} / p95 {:.6} / p99 {:.6} / max {:.6} mm\n",
            pos.len(),
            pct(&pos, 0.50),
            pct(&pos, 0.95),
            pct(&pos, 0.99),
            pct(&pos, 1.0)
        ));
        s.push_str(&format!(
            "{}姿态 p50 {:.6} / p95 {:.6} / p99 {:.6} / max {:.6} deg\n",
            " ".repeat(0),
            pct(&ori, 0.50),
            pct(&ori, 0.95),
            pct(&ori, 0.99),
            pct(&ori, 1.0)
        ));
        s.push_str(&format!(
            "超门行（gate_ratio>1）：{} / {}（{:.1}%）；表示分支行：{}（不算误差）\n",
            self.outlier_rows(),
            self.rows.len(),
            100.0 * self.outlier_rows() as f64 / self.rows.len().max(1) as f64,
            self.rows.iter().filter(|r| r.branch_alias).count()
        ));
        if self.target_labelled_rows() > 0 {
            s.push_str(&format!(
                "标签同刻性（arrived==true 且 Δj > {}°）：{} / {} 行，max Δj {:.5}°",
                ARRIVAL_GAP_DEG,
                self.arrival_gap_rows(),
                self.target_labelled_rows(),
                self.arrival_gap_max_deg()
            ));
            s.push_str(
                "（带 Δj 的最差行 = 同刻性可疑行：关节标签与笛卡尔不是同一刻，残差不是模型误差）",
            );
            s.push('\n');
        }

        // 按单轴族
        s.push_str("按单轴族（只动一根轴的行）：\n");
        for axis in 0..6 {
            let mut v: Vec<f64> = self
                .rows
                .iter()
                .filter(|r| r.family_axis == Some(axis))
                .map(|r| r.pos_mm)
                .collect();
            if v.is_empty() {
                s.push_str(&format!("  J{}: 0 行\n", axis + 1));
                continue;
            }
            v.sort_by(f64::total_cmp);
            s.push_str(&format!(
                "  J{}: {} 行，位置 p50 {:.6} / max {:.6} mm；超门 {} 行\n",
                axis + 1,
                v.len(),
                pct(&v, 0.50),
                v[v.len() - 1],
                v.iter().filter(|x| **x > GATE_POS_MM).count()
            ));
        }

        // 按 J3 区段
        s.push_str("按 J3 区段（全部行）：\n");
        const BUCKETS: [(f64, f64); 6] = [
            (-180.0, -90.0),
            (-90.0, -45.0),
            (-45.0, -15.0),
            (-15.0, 15.0),
            (15.0, 45.0),
            (45.0, 180.0),
        ];
        for (lo, hi) in BUCKETS {
            let mut v: Vec<f64> = self
                .rows
                .iter()
                .filter(|r| r.j[2] > lo && r.j[2] <= hi)
                .map(|r| r.pos_mm)
                .collect();
            if v.is_empty() {
                continue;
            }
            v.sort_by(f64::total_cmp);
            s.push_str(&format!(
                "  J3∈({lo:.0},{hi:.0}]: {} 行，位置 p50 {:.6} / p95 {:.6} / max {:.6} mm\n",
                v.len(),
                pct(&v, 0.50),
                pct(&v, 0.95),
                v[v.len() - 1]
            ));
        }

        // 最差若干行
        let mut worst: Vec<&RowResidual> = self.rows.iter().collect();
        worst.sort_by(|a, b| b.gate_ratio.total_cmp(&a.gate_ratio));
        s.push_str(&format!("最差 {} 行：\n", top.min(worst.len())));
        for r in worst.iter().take(top) {
            s.push_str(&format!(
                "  {} pos {:.6}mm ori {:.6}° ratio {:.2} Δj {:.5}° family={} j=[{:.1},{:.1},{:.1},{:.1},{:.1},{:.1}]\n",
                r.id,
                r.pos_mm,
                r.ori_deg,
                r.gate_ratio,
                r.label_gap_deg,
                r.family_axis.map(|a| format!("J{}", a + 1)).unwrap_or_else(|| "-".into()),
                r.j[0], r.j[1], r.j[2], r.j[3], r.j[4], r.j[5]
            ));
        }
        s
    }
}

/// 线性插值分位数（`p ∈ [0,1]`，输入必须已排序）。
fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = (p * (sorted.len() - 1) as f64).clamp(0.0, (sorted.len() - 1) as f64);
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    let t = idx - lo as f64;
    sorted[lo] * (1.0 - t) + sorted[hi] * t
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

    // 每根轴的杠杆（只动该轴时 TCP 的轨迹半径）。先算它，才能判「其他轴是否真在零位」
    // —— 角度容差对大杠杆轴是错的（见 [`family`] 的 T-07 根因）。
    let levers = axis_levers(samples, zero);

    // J1：轨迹圆的圆心 = 轴上的点（在 xy 平面里拟合）
    //
    // ⚠ **不能硬编码成原点**（2026-12-01 实测）：真实机器的底座偏置会让 J1 弧心
    // 离原点几十毫米；硬编码原点时姿态全对、位置却差到 1.5m
    // （因为 J1 是整条臂的平移枢轴）。没有 J1 单轴族时才退回原点。
    let j1_family = family(samples, 0, &levers);
    let j1_point = if j1_family.is_empty() {
        [0.0, 0.0, 0.0]
    } else {
        let mut pts1: Vec<(f64, f64)> = j1_family.iter().map(|s| (s.pos[0], s.pos[1])).collect();
        pts1.push((zero.pos[0], zero.pos[1]));
        let (c1, _r1) = fit_circle(&pts1, 0)?;
        [c1[0], c1[1], 0.0]
    };

    // J2：轨迹圆（xz 平面）→ 曲柄 = TCP零位 − 弧心
    let j2_family = family(samples, 1, &levers);
    if j2_family.is_empty() {
        return Err(FitError::NoAxisFamily { axis: 1 });
    }
    let mut pts2: Vec<(f64, f64)> = j2_family.iter().map(|s| (s.pos[0], s.pos[2])).collect();
    pts2.push((zero.pos[0], zero.pos[2]));
    let (c2, _r2) = fit_circle(&pts2, 1)?;
    let crank = [tcp_zero[0] - c2[0], 0.0, tcp_zero[2] - c2[1]];
    let j2_sign = arc_sign(c2, zero.pos, j2_family[0].pos, 0.0, j2_family[0].j[1]);

    // J3：同法
    let j3_family = family(samples, 2, &levers);
    if j3_family.is_empty() {
        return Err(FitError::NoAxisFamily { axis: 2 });
    }
    let mut pts3: Vec<(f64, f64)> = j3_family.iter().map(|s| (s.pos[0], s.pos[2])).collect();
    pts3.push((zero.pos[0], zero.pos[2]));
    let (c3, _r3) = fit_circle(&pts3, 2)?;
    let j3_sign = arc_sign(c3, zero.pos, j3_family[0].pos, 0.0, j3_family[0].j[2]);

    // J5：同法
    let j5_family = family(samples, 4, &levers);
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
    let run = fit_diagnostic(samples, name)?;
    let wp = run.worst_pos();
    let wo = run.worst_ori();
    if wp > GATE_POS_MM || wo > GATE_ORI_DEG {
        return Err(FitError::GateFailed {
            worst_pos_mm: wp,
            worst_ori_deg: wo,
        });
    }
    // 标签同刻性（T-11）：分母必须一起带走，否则「15 行」是一句没法核对的话。
    // ⚠ 必须在 `run.model` 被 move 之前取（`run` 的字段一被移走就借不到 `rows` 了）。
    let arrival_gap_rows = run.arrival_gap_rows();
    let arrival_gap_max_deg = run.arrival_gap_max_deg();
    let target_labelled_rows = run.target_labelled_rows();
    let mut model = run.model;
    model.calibrated = true;
    // 适用域：**由拟合样本覆盖推出**（D-002）。写进模型 JSON，消费者据此分账。
    model.domain = domain_from_samples(samples);
    // 表示分支计数（D-001）：与逐行残差同一份 `forward`（口径一致）。
    let branch_alias_rows = run.rows.iter().filter(|r| r.branch_alias).count();
    // 超门行数（T-07）：过门时必为 0，但仍要报（“超门 0 行” ≠ “没统计”）。
    let outlier_rows = run.rows.iter().filter(|r| r.gate_ratio > 1.0).count();
    let mut pos: Vec<f64> = run.rows.iter().map(|r| r.pos_mm).collect();
    pos.sort_by(f64::total_cmp);
    let pos_quantiles = [
        pct(&pos, 0.50),
        pct(&pos, 0.95),
        pct(&pos, 0.99),
        pct(&pos, 1.0),
    ];
    Ok(FitOutcome {
        model,
        order: run.order,
        worst_pos_mm: wp,
        worst_ori_deg: wo,
        samples: samples.len(),
        candidates: run.candidates,
        branch_alias_rows,
        outlier_rows,
        pos_quantiles,
        arrival_gap_rows,
        arrival_gap_max_deg,
        target_labelled_rows,
    })
}

/// **不判门**的拟合：只要结构定得出来就返回模型 + 逐行残差。
///
/// 给 `rgx kin efit --diagnose` 用（T-07）：残差不合格时 `fit()` 只会吐一个 `worst`，
/// 看不出「离群还是系统性」。两条路径共用同一份 `forward`，不会出现
/// 「诊断说 0.05、门禁说 0.104」的分家。
pub fn fit_diagnostic(samples: &[Sample], name: &str) -> Result<FitRun, FitError> {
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

    let Some((mut model, order, _wp, _wo)) = best else {
        // 两种读法都没产出模型 —— **不是**缺零位（缺零位在 build_model 第一步
        // 就会以 NoZeroPose 提前 return，走不到这里）
        return Err(FitError::AllCandidatesFailed { reasons: failures });
    };
    // 诊断路径**不判门**：模型照样带上适用域（否则「域内/域外」的分解做不了）。
    model.calibrated = true;
    model.domain = domain_from_samples(samples);
    let rows = row_residuals(&model, samples, order)?;
    Ok(FitRun {
        model,
        order,
        candidates,
        rows,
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
        // T-07：超门行数与分位数**过门时也要报**——
        // “超门 0 行”必须能区分于“没统计”。（本仓踩过：计数器为 0 当成“没问题”的证据，被推翻过两次。）
        s.push_str(&format!(
            "超门行（gate_ratio>1）：{} / {} 行\n",
            self.outlier_rows, self.samples
        ));
        s.push_str(&format!(
            "位置残差分位：p50 {:.6} / p95 {:.6} / p99 {:.6} / max {:.6} mm\n",
            self.pos_quantiles[0],
            self.pos_quantiles[1],
            self.pos_quantiles[2],
            self.pos_quantiles[3]
        ));
        // T-11：尾巴是模型还是**采样侧不同刻**，产物里要自证（不靠事后手算）。
        // 分母 = 标签取自 `target_j_deg` 的行数；老文件没有 `target_j_deg` ⇒ 分母 0，照实说。
        if self.target_labelled_rows > 0 {
            s.push_str(&format!(
                "标签同刻性（arrived==true 且 Δj = max|j_deg − target_j_deg| > {}°）：{} / {} 行，max Δj {:.5}°（T-11：这类行是采样侧不同刻，worst 不该算到模型头上）\n",
                ARRIVAL_GAP_DEG, self.arrival_gap_rows, self.target_labelled_rows, self.arrival_gap_max_deg
            ));
        } else {
            s.push_str(
                "标签同刻性：**判定不了**（样本里没有 target_j_deg/arrived 字段 ⇒ 无从比较标签与回读）\n",
            );
        }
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
                    // 标准 FANUC `(W, P, R)` 序（`w` 绕 X、`r` 绕 Z）
                    wpr: [pose.w, pose.p, pose.r],
                    // 合成采样没有「教点 vs 回读」之分 ⇒ 同刻性判定不了（分母 0）
                    target_j: None,
                    j_readback: None,
                    arrived: None,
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
        // 采样是按标准 FANUC `(W, P, R)` 造的；按 `(R, P, W)` 读会把 J3/J5 族残差
        // 变成 2×关节角 ⇒ 拟合器必须挑对那一读法。
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "ORDER").expect("fit");
        assert_eq!(
            outcome.order,
            WprOrder::Wpr,
            "采样是按 (W,P,R) 造的 ⇒ 必须选 w-p-r 读法；候选 {:?}",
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
        let levers = [0.0f64; 6];
        let f3 = family(&samples, 3, &levers);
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
        let f3b = family(&samples2, 3, &levers);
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
        // 表示分支」(W,P,R) ≡ (W+180, 180−P, R+180) 在口径 R=Rz(R)·Ry(P)·Rx(W)
        // 下是**同一个旋转矩阵** ⇒ 拟合/门禁比的是矩阵 ⇒ 分支免疫，「两支都试」是恒等操作。
        // 这条判据把这个事实钉死：谁再报「180° 表示分支」，先看是不是选择伪影（血债 ③）。
        let a = crate::pose::Pose::new(0.0, 0.0, 0.0, 30.0, 20.0, -40.0).to_mat4();
        let b = crate::pose::Pose::new(0.0, 0.0, 0.0, 210.0, 160.0, 140.0).to_mat4();
        let ang = crate::pose::rotation_angle_deg_mat(&a, &b);
        assert!(ang < 1e-9, "万向锁等价支必须是同一矩阵（实测角度 {ang}）");
    }

    // ── T-07（2026-12-01）：330L efit worst 0.104mm 的根因回归 ────────────

    #[test]
    fn circle_fit_rejects_a_single_high_leverage_row() {
        // 根因（2026-12-01 T-07 实测，`bulk330l_all.jsonl` 1283 行）：
        // 普通最小二乘**不抗差**，19 个点里有 1 个脏点就把圆心拖偏 0.023mm ⇒
        // J1=180° 处残差翻倍到 0.104mm（门 0.05）。干净数据下同一命令是 0.014mm。
        // 本测试：圆周上铺 16 个精确点 + 1 个径向偏 0.35mm 的点 ⇒
        // 圆心必须仍在 (±0.002, ±0.002)，脏点必须被识别并报出。
        let mut pts: Vec<(f64, f64)> = (0..16)
            .map(|i| {
                let th = std::f64::consts::TAU * i as f64 / 16.0;
                (2435.0 * th.cos(), 2435.0 * th.sin())
            })
            .collect();
        // 脏点：半径短 0.35mm（实测 `m_pair_0832` 的偏差量级）
        let th = std::f64::consts::TAU * 0.31;
        pts.push((2434.65 * th.cos(), 2434.65 * th.sin()));

        let (c, _r) = fit_circle(&pts, 0).expect("circle");
        assert!(
            c[0].hypot(c[1]) < 0.002,
            "单个脏点不许把圆心拖偏：实测 |c| = {:.6}mm（门 0.002）",
            c[0].hypot(c[1])
        );

        // 必须**报出**剔除行数（静默丢数据是另一条红线）
        let report = circle_fit_report(&pts, 0).expect("report");
        assert_eq!(report.rejected, 1, "刚好 1 行该被剔除");
        assert!(
            report.rejected_rows[0].contains("16"),
            "剔除行要能指认是哪一个（索引 16）：{:?}",
            report.rejected_rows
        );
    }

    #[test]
    fn circle_fit_keeps_all_clean_points() {
        // 反向判据：数据干净时**一行都不许剔**（防止抗差机制变成「动不动丢数据」）。
        let pts: Vec<(f64, f64)> = (0..16)
            .map(|i| {
                let th = std::f64::consts::TAU * i as f64 / 16.0;
                (2435.0 * th.cos(), 2435.0 * th.sin())
            })
            .collect();
        let report = circle_fit_report(&pts, 0).expect("report");
        assert_eq!(report.rejected, 0, "干净数据不许剔行");
        assert!(report.center[0].hypot(report.center[1]) < 1e-9);
    }

    #[test]
    fn circle_fit_tolerates_real_servo_jitter() {
        // 真数据不是精确圆：G13X/330L 实测半径残差 ≤0.03mm 是正常伺服抖动。
        // 抗差阈值必须比它宽（否则会把整族都剔掉 ⇒ TooFewPoints）。
        let mut pts: Vec<(f64, f64)> = Vec::new();
        for i in 0..16 {
            let th = std::f64::consts::TAU * i as f64 / 16.0;
            // 确定性抖动（不引 rand）：±0.028mm 交替
            let r = 2435.0 + if i % 2 == 0 { 0.028 } else { -0.028 };
            pts.push((r * th.cos(), r * th.sin()));
        }
        let report = circle_fit_report(&pts, 0).expect("report");
        assert_eq!(report.rejected, 0, "±0.028mm 抖动属于合格样本，不许剔");
        assert!(report.center[0].hypot(report.center[1]) < 0.02);
    }

    #[test]
    fn zero_like_uses_displacement_not_raw_angle_on_big_levers() {
        // T-07 根因的**根源**：判「某轴在零位」必须看它能把 TCP 挪多远，不能只看角度。
        // 实测：J2 杠杆 1050mm ⇒ 0.02° = 0.366mm 径向位移（模型门才 0.05mm）；
        // 旧的角度容差（0.1°）把它当“零” ⇒ 脏行混进 J1 单轴族 ⇒ 圆心偏 0.0466mm。
        const LEVER_J2: f64 = 1050.0;
        assert!(
            !zero_like(0.02, LEVER_J2),
            "1050mm 杠杆上 0.02° = 0.366mm，不许算零位（否则拟圆被拖偏）"
        );
        // 同一角度在小杠杆上确实是零（J5 杠杆 260mm ⇒ 0.02° = 0.09mm —— 仍超预算，
        // 所以用 0.005° 验“小角度真的算零”，避免把机制测成“什么都不算零”）
        assert!(zero_like(0.005, 260.0), "0.005° 在小杠杆上应算零位");
        // 无杠杆（J4/J6 不过 TCP、或该轴无家族）⇒ 退回角度容差
        assert!(zero_like(0.05, 0.0), "无杠杆轴用角度容差（伺服残差算零）");
        assert!(!zero_like(1.0, 0.0), "1° 的真动作不算零");
    }

    #[test]
    fn fit_report_states_outlier_count_and_quantiles_even_when_it_passes() {
        // T-07 判据第 2 条：`efit` 报告必须打印 `outlier_rows`。
        // 关键在“**过门时也要打**”：过门时它必为 0，但「超门 0 行」必须能区分于
        // 「没统计」——本仓踩过「计数器为 0 当成没有问题」的坑，被推翻过两次。
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "OUTLIER-REPORT").expect("fit");
        assert_eq!(outcome.outlier_rows, 0, "合成数据全过门");
        let report = outcome.report_text(samples.len());
        assert!(report.contains("超门行"), "{report}");
        assert!(report.contains("位置残差分位"), "{report}");
        // 分位数必须单调（p50 ≤ p95 ≤ p99 ≤ max）且 max = worst
        let q = outcome.pos_quantiles;
        assert!(
            q[0] <= q[1] && q[1] <= q[2] && q[2] <= q[3],
            "分位数必须单调：{q:?}"
        );
        assert!(
            (q[3] - outcome.worst_pos_mm).abs() < 1e-9,
            "max 必须等于 worst"
        );
    }

    #[test]
    fn arrival_gap_counts_only_rows_labelled_by_target_and_reports_its_denominator() {
        // T-11 第 1 件：尾巴是模型还是**采样侧不同刻**，产物要自证，不靠事后手算。
        // 口径：分母 = 标签取自 `target_j_deg` 的行（`arrived==true` 且带该字段）；
        // 分子 = 其中 `Δj = max|j_deg − target_j_deg| > ARRIVAL_GAP_DEG` 的行。
        let truth = synth_model();
        let mut samples = synth_samples(&truth);
        // 全部行都补上「教点 = 当前关节」「回读 = 教点」，缺一行故意错位 8e-4°
        for s in samples.iter_mut() {
            s.target_j = Some(s.j);
            s.j_readback = Some(s.j);
            s.arrived = Some(true);
        }
        let dirty = samples.len() / 2;
        let mut rb = samples[dirty].j;
        rb[2] += 8e-4; // J3 曲柄 1050mm ⇒ 约 0.015mm 位置差
        samples[dirty].j_readback = Some(rb);

        let outcome = fit(&samples, "ARRIVAL-GAP").expect("fit");
        assert_eq!(
            outcome.target_labelled_rows,
            samples.len(),
            "分母 = 标签取自 target_j_deg 的行数（一行为一，不许漏）"
        );
        assert_eq!(outcome.arrival_gap_rows, 1, "只有那一行超阈");
        assert!(
            (outcome.arrival_gap_max_deg - 8e-4).abs() < 1e-9,
            "max Δj 要等于注入的 8e-4°，实际 {}",
            outcome.arrival_gap_max_deg
        );
        let report = outcome.report_text(samples.len());
        assert!(report.contains("标签同刻性"), "报告必须打同刻性：{report}");
        assert!(
            report.contains(&format!("1 / {}", samples.len())),
            "必须**带分母**报：{report}"
        );
    }

    #[test]
    fn arrival_gap_says_unjudgeable_instead_of_zero_when_the_file_has_no_target() {
        // 「计数器为 0」与「判定不了」是两回事（本仓踩过：0 被当成“没问题”的证据）。
        // 老文件只有 `j_deg`、没有 `target_j_deg` ⇒ 必须明说**判定不了**，不许报 0/N。
        let truth = synth_model();
        let samples = synth_samples(&truth);
        let outcome = fit(&samples, "NO-TARGET").expect("fit");
        assert_eq!(outcome.target_labelled_rows, 0);
        assert_eq!(outcome.arrival_gap_rows, 0);
        let report = outcome.report_text(samples.len());
        assert!(
            report.contains("判定不了"),
            "没有教点字段时必须说“判定不了”：{report}"
        );
    }

    #[test]
    fn load_samples_keeps_both_the_teaching_point_and_the_readback() {
        // 同刻性的原始证据是「教点 vs 回读」两个数；只留标签就再也算不出 Δj
        // （第一版就写成拿 `s.j` 比 `target_j` ⇒ 恒等于 0，计数器永远报 0）。
        let text = [
            r#"{"id":"pair","arrived":true,"j_deg":[1.0,2.0,3.0,4.0,5.0,6.0],"target_j_deg":[1.0,2.0,3.0008,4.0,5.0,6.0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            r#"{"id":"failed","arrived":false,"j_deg":[0,0,0,0,0,0],"target_j_deg":[5,5,5,5,5,5],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            r#"{"id":"old","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
        ]
        .join("\n");
        let rows = load_samples(&text).expect("load");
        assert_eq!(rows[0].j_readback.expect("回读")[2], 3.0, "回读要留原值");
        assert_eq!(rows[0].target_j.expect("教点")[2], 3.0008, "教点要留原值");
        assert_eq!(rows[0].arrived, Some(true));
        assert_eq!(rows[1].arrived, Some(false));
        assert_eq!(
            rows[2].arrived, None,
            "老文件没有 arrived ⇒ None（不是 false）"
        );
    }

    #[test]
    fn a_small_off_zero_angle_on_a_big_lever_cannot_poison_the_circle_fit() {
        // **T-07 端到端重现**（合成夹具，不依赖真数据）：
        // 造一台 J2 大杠杆（1050mm）的机器，把 J1 单轴族里的**一行**改成 J2 = −0.02°。
        // 修复前：这行被当成「J1 单轴族」混进拟圆 ⇒ 圆心偏 ⇒ J1=180° 残差翻倍。
        // 修复后：它不算零位、被排除在 J1 族外 ⇒ 圆心仍精确、拟合仍过门。
        let truth = synth_model();
        let mut samples = synth_samples(&truth);
        // 找一个 J1 大幅值的单轴行，给它掺上 J2 = −0.02°
        let target = samples
            .iter_mut()
            .find(|s| s.j[0].abs() > 60.0 && s.j.iter().skip(1).all(|v| v.abs() < 1e-9))
            .expect("synth 里应有 J1 单轴族");
        target.j[1] = -0.02;
        // 位姿按真实机构重算（脏的不是位姿，是“把这行算进 J1 族”这个分类）
        let chain = truth.forward(&target.j).expect("fk");
        target.pos = chain.tcp_position();

        let outcome = fit(&samples, "BIG-LEVER")
            .expect("大杠杆轴上的 0.02° 不许把拟圆搞炸（它根本不进 J1 族）");
        assert!(
            outcome.model.j1.point[0].abs() < 0.01 && outcome.model.j1.point[1].abs() < 0.01,
            "J1 弧心必须仍在原点附近，实测 {:?}",
            outcome.model.j1.point
        );
        assert!(
            outcome.worst_pos_mm <= GATE_POS_MM,
            "过门：实测 {:.6}mm",
            outcome.worst_pos_mm
        );
    }
}
