//! 轨迹层：把运动指令变成采样点（P3 交付物之二：关节 / 直线 / 圆弧插补）。
//!
//! ## 口径
//!
//! - **关节运动（J）**：关节空间线性插值，TCP 由 [`crate::fk`] 顺带算出（给模型时）。
//!   FANUC 侧 J 运动的速度是 `%` 口径，本模块只接受「秒」；`mm/s` 对 J 运动无定义，
//!   直接报错而不是编一个换算。
//! - **直线（L）/ 圆弧（C）**：笛卡尔插值（位置线性、姿态沿测地线），**不需要 IK**；
//!   关节角留空（`Sample::joints = None`），要关节角需 IK（P3 下一片）。
//! - **终止类型**：`FINE` 精确到点；`CNT` 的转角混合需要速度包络与混合模型，本模块
//!   **不猜**——默认 [`CntPolicy::Reject`] 报错，显式传 [`CntPolicy::StopAtTarget`]
//!   才按 FINE 处理（此时每个样本带 `blend_ignored = true`，落卷时必须写明）。
//!
//! 采样口径：`dt` 固定步长，样本数 `ceil(T/dt) + 1`，末点 `s = 1` 精确到点。

use std::fmt;

use crate::envelope::SpeedEnvelope;
use crate::fk;
use crate::model::RobotModel;
use crate::pose::{self, Pose};

/// 运动段。
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    /// 关节运动：关节空间线性插值。
    Joint { from: [f64; 6], to: [f64; 6] },
    /// 直线运动：TCP 位置线性、姿态测地线插值。
    Linear { from: Pose, to: Pose },
    /// 圆弧运动：过 `via` 的圆弧。
    Circular { from: Pose, via: Pose, to: Pose },
}

/// 速度口径。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    /// 整段耗时（秒）。
    Seconds(f64),
    /// 线速度 mm/s（仅 L / C）。
    MmPerSec(f64),
    /// FANUC 关节速度百分比（仅 J）。需配合 [`SpeedEnvelope`] 才换算成时长，
    /// 见 [`Move::duration_with_envelope`]。
    Percent(f64),
}

impl fmt::Display for Speed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Speed::Seconds(v) => write!(f, "{v}sec"),
            Speed::MmPerSec(v) => write!(f, "{v}mm/sec"),
            Speed::Percent(v) => write!(f, "{v}%"),
        }
    }
}

/// 终止类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// 精确到点。
    Fine,
    /// 转角混合（`CNT` 百分比）。
    Cnt(u8),
}

/// `CNT` 的处理策略（默认拒绝，见模块注释）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CntPolicy {
    /// 报错（需要混合模型）。
    Reject,
    /// 按 FINE 处理，但每个样本标记 `blend_ignored = true`。
    StopAtTarget,
    /// 真正的转角混合采样（需要转角混合 + 速度包络模型）。当前未建模，采样时报
    /// [`TrajError::BlendNeedsModel`]。
    Blend,
}

impl fmt::Display for CntPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CntPolicy::Reject => write!(f, "reject"),
            CntPolicy::StopAtTarget => write!(f, "stop-at-target"),
            CntPolicy::Blend => write!(f, "blend"),
        }
    }
}

/// 一条运动指令。
#[derive(Debug, Clone, PartialEq)]
pub struct Move {
    pub segment: Segment,
    pub speed: Speed,
    pub termination: Termination,
}

/// 一个采样点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// 段内相对时间（秒）。
    pub t_s: f64,
    /// 归一化进度 `[0, 1]`。
    pub s: f64,
    /// TCP 位姿（J 运动需要模型；L/C 恒有）。
    pub tcp: Option<Pose>,
    /// 关节角（L/C 需要 IK，当前恒 `None`）。
    pub joints: Option<[f64; 6]>,
    /// 该点是否因「CNT 按 FINE 处理」而忽略转角混合。
    pub blend_ignored: bool,
}

/// 轨迹错误。
#[derive(Debug, Clone, PartialEq)]
pub enum TrajError {
    /// 速度/时长必须为正。
    NonPositiveSpeed { value: f64 },
    /// 采样步长必须为正。
    NonPositiveDt { value: f64 },
    /// 关节运动不支持 mm/s（FANUC 侧是 % 口径）。
    SpeedUndefinedForJointMotion,
    /// `Speed::Percent` 需要速度包络（vmax）才能换算成时长。
    PercentNeedsEnvelope { percent: f64 },
    /// `CntPolicy::Blend` 需要真转角混合模型。
    BlendNeedsModel,
    /// 速度包络换算失败（包络本身或换算中间量非法）。
    Envelope(String),
    /// `CNT` 混合未建模。
    CntNeedsBlendModel(u8),
    /// 圆弧三点共线/重合，构不出圆。
    DegenerateArc { reason: &'static str },
    /// 关节运动给了模型但 FK 失败（比如该机型轴口径未校准）。
    Kinematics(String),
    /// 轨迹输入/输出非有限（NaN / ±Inf / 溢出为 Inf）。
    NonFiniteInput { what: &'static str, value: f64 },
    /// 采样点数超过安全上限（避免极大时长触发巨量分配/OOM）。
    SampleCountTooLarge { steps: f64, max: usize },
    /// 采样缓冲预留失败（内存不足）。
    SampleBufferAllocation { samples: usize },
}

impl fmt::Display for TrajError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrajError::NonPositiveSpeed { value } => write!(f, "speed must be > 0, got {value}"),
            TrajError::NonPositiveDt { value } => write!(f, "dt must be > 0, got {value}"),
            TrajError::SpeedUndefinedForJointMotion => write!(
                f,
                "joint motion has no mm/s meaning (FANUC uses % speed); pass Speed::Seconds"
            ),
            TrajError::PercentNeedsEnvelope { percent } => write!(
                f,
                "speed {percent}% needs a speed envelope to convert to seconds; call \
                 Move::duration_with_envelope(&SpeedEnvelope)"
            ),
            TrajError::BlendNeedsModel => write!(
                f,
                "CNT blending sampling needs a corner-blend model; pass \
                 CntPolicy::StopAtTarget to sample it as FINE and record blend_ignored"
            ),
            TrajError::Envelope(msg) => write!(f, "speed-envelope error: {msg}"),
            TrajError::CntNeedsBlendModel(pct) => write!(
                f,
                "CNT {pct}% corner blending is not modelled yet (needs a speed-envelope \
                 + blend model); pass CntPolicy::StopAtTarget to sample it as FINE and \
                 record blend_ignored"
            ),
            TrajError::DegenerateArc { reason } => write!(f, "degenerate circular arc: {reason}"),
            TrajError::Kinematics(msg) => write!(f, "forward kinematics failed: {msg}"),
            TrajError::NonFiniteInput { what, value } => {
                write!(f, "non-finite trajectory input: {what} = {value}")
            }
            TrajError::SampleCountTooLarge { steps, max } => write!(
                f,
                "trajectory sample count too large: ceil(total/dt) = {steps} (limit {max})"
            ),
            TrajError::SampleBufferAllocation { samples } => write!(
                f,
                "failed to allocate buffer for {samples} trajectory samples"
            ),
        }
    }
}

impl std::error::Error for TrajError {}

/// 安全采样点数上限（远高于正常轨迹，防止极大时长触发巨量分配）。
const MAX_SAMPLES: usize = 1_000_000;

/// 非有限值统一拒绝。
fn ensure_finite(what: &'static str, value: f64) -> Result<f64, TrajError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(TrajError::NonFiniteInput { what, value })
    }
}

fn ensure_vec3_finite(what: &'static str, v: [f64; 3]) -> Result<[f64; 3], TrajError> {
    for c in v {
        ensure_finite(what, c)?;
    }
    Ok(v)
}

fn validate_joint_input(what: &'static str, joints: &[f64; 6]) -> Result<(), TrajError> {
    for &v in joints {
        ensure_finite(what, v)?;
    }
    Ok(())
}

fn validate_pose_input(what: &'static str, pose: &Pose) -> Result<(), TrajError> {
    for v in [pose.x, pose.y, pose.z, pose.w, pose.p, pose.r] {
        ensure_finite(what, v)?;
    }
    Ok(())
}

impl Segment {
    /// 段端点/位姿的全部数值必须 finite。
    fn validate_finite(&self) -> Result<(), TrajError> {
        match self {
            Segment::Joint { from, to } => {
                validate_joint_input("segment Joint.from joint angle", from)?;
                validate_joint_input("segment Joint.to joint angle", to)?;
            }
            Segment::Linear { from, to } => {
                validate_pose_input("segment Linear.from pose", from)?;
                validate_pose_input("segment Linear.to pose", to)?;
            }
            Segment::Circular { from, via, to } => {
                validate_pose_input("segment Circular.from pose", from)?;
                validate_pose_input("segment Circular.via pose", via)?;
                validate_pose_input("segment Circular.to pose", to)?;
            }
        }
        Ok(())
    }
}

impl Move {
    /// 用默认策略（`CNT` 报错）采样。
    pub fn sample(&self, model: Option<&RobotModel>, dt_s: f64) -> Result<Vec<Sample>, TrajError> {
        self.sample_with(model, dt_s, CntPolicy::Reject)
    }

    /// 带 `CNT` 策略采样。
    pub fn sample_with(
        &self,
        model: Option<&RobotModel>,
        dt_s: f64,
        cnt: CntPolicy,
    ) -> Result<Vec<Sample>, TrajError> {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return Err(TrajError::NonPositiveDt { value: dt_s });
        }
        let blend_ignored = match self.termination {
            Termination::Fine => false,
            Termination::Cnt(pct) => match cnt {
                CntPolicy::Reject => return Err(TrajError::CntNeedsBlendModel(pct)),
                CntPolicy::StopAtTarget => true,
                CntPolicy::Blend => return Err(TrajError::BlendNeedsModel),
            },
        };
        let total = ensure_finite("segment duration", self.duration_s()?)?;
        let steps_f = (total / dt_s).ceil();
        if !steps_f.is_finite() {
            return Err(TrajError::NonFiniteInput {
                what: "sampling step count",
                value: steps_f,
            });
        }
        if steps_f > (usize::MAX as f64) - 1.0 || steps_f > MAX_SAMPLES as f64 {
            return Err(TrajError::SampleCountTooLarge {
                steps: steps_f,
                max: MAX_SAMPLES,
            });
        }
        let steps = (steps_f as usize).max(1);
        let sample_count = steps.checked_add(1).ok_or(TrajError::SampleCountTooLarge {
            steps: steps_f,
            max: MAX_SAMPLES,
        })?;
        let mut out = Vec::new();
        out.try_reserve_exact(sample_count)
            .map_err(|_| TrajError::SampleBufferAllocation {
                samples: sample_count,
            })?;
        for k in 0..=steps {
            let s = if k == steps {
                1.0
            } else {
                k as f64 / steps as f64
            };
            let mut sample = self.point_at(s, model)?;
            sample.t_s = total * s;
            sample.blend_ignored = blend_ignored;
            out.push(sample);
        }
        Ok(out)
    }

    /// 段总时长（秒）。路径长度除以速度，或直接给时长。
    pub fn duration_s(&self) -> Result<f64, TrajError> {
        self.segment.validate_finite()?;
        match (self.speed, &self.segment) {
            (Speed::Seconds(d), _) => {
                if !d.is_finite() {
                    return Err(TrajError::NonFiniteInput {
                        what: "speed Seconds",
                        value: d,
                    });
                }
                if d > 0.0 {
                    Ok(d)
                } else {
                    Err(TrajError::NonPositiveSpeed { value: d })
                }
            }
            (Speed::MmPerSec(v), Segment::Joint { .. }) => {
                let _ = v;
                Err(TrajError::SpeedUndefinedForJointMotion)
            }
            (Speed::Percent(p), _) => Err(TrajError::PercentNeedsEnvelope { percent: p }),
            (Speed::MmPerSec(v), seg) => {
                if !v.is_finite() {
                    return Err(TrajError::NonFiniteInput {
                        what: "speed MmPerSec",
                        value: v,
                    });
                }
                if v <= 0.0 {
                    return Err(TrajError::NonPositiveSpeed { value: v });
                }
                let duration = path_length(seg)? / v;
                ensure_finite("segment duration", duration)
            }
        }
    }

    /// 带速度包络的段时长（秒）——opt-in，不改变 [`Move::duration_s`] / [`Move::sample_with`]
    /// 的现有签名与行为。
    ///
    /// - `Speed::Seconds` / `Speed::MmPerSec` 直接委托 [`Move::duration_s`]（逐位不变）；
    /// - `Speed::Percent(p)`（仅 J 运动有意义）经 [`SpeedEnvelope::joint_move_seconds`]
    ///   换算：`max_i |Δj_i| / (p/100 · vmax_i)`（恒速下界，真实 ≥ 此值）。
    ///   J 以外段给 `Percent` 仍报 [`TrajError::PercentNeedsEnvelope`]。
    pub fn duration_with_envelope(&self, envelope: &SpeedEnvelope) -> Result<f64, TrajError> {
        if let Speed::Percent(p) = self.speed {
            self.segment.validate_finite()?;
            return match &self.segment {
                Segment::Joint { from, to } => {
                    let secs = envelope
                        .joint_move_seconds(from, to, p)
                        .map_err(|e| TrajError::Envelope(e.to_string()))?;
                    ensure_finite("segment duration", secs)
                }
                _ => Err(TrajError::PercentNeedsEnvelope { percent: p }),
            };
        }
        self.duration_s()
    }

    /// 进度 `s ∈ [0, 1]` 处的采样点（`t_s` 未填）。
    pub fn point_at(&self, s: f64, model: Option<&RobotModel>) -> Result<Sample, TrajError> {
        self.segment.validate_finite()?;
        let s = ensure_finite("progress s", s)?.clamp(0.0, 1.0);
        let (tcp, joints) = match &self.segment {
            Segment::Joint { from, to } => {
                let mut j = [0.0; 6];
                for i in 0..6 {
                    j[i] = from[i] + (to[i] - from[i]) * s;
                }
                let tcp = match model {
                    Some(m) => Some(
                        fk::forward(m, &j)
                            .map_err(|e| TrajError::Kinematics(e.to_string()))?
                            .tcp_pose(),
                    ),
                    None => None,
                };
                (tcp, Some(j))
            }
            Segment::Linear { from, to } => (Some(pose::slerp_pose(from, to, s)), None),
            Segment::Circular { from, via, to } => {
                let arc = Arc::build(from, via, to)?;
                (Some(arc.point_at(from, to, s)), None)
            }
        };
        if let Some(j) = joints {
            validate_joint_input("sample joints", &j)?;
        }
        if let Some(p) = tcp {
            validate_pose_input("sample tcp", &p)?;
        }
        Ok(Sample {
            t_s: 0.0,
            s,
            tcp,
            joints,
            blend_ignored: false,
        })
    }
}

/// 段路径长度（mm）：关节运动按关节空间欧氏距离（度）给出，仅用于诊断。
fn path_length(seg: &Segment) -> Result<f64, TrajError> {
    seg.validate_finite()?;
    let len = match seg {
        Segment::Joint { from, to } => {
            let mut sum = 0.0;
            for i in 0..6 {
                let d = to[i] - from[i];
                sum += d * d;
            }
            sum.sqrt()
        }
        Segment::Linear { from, to } => {
            let d = [to.x - from.x, to.y - from.y, to.z - from.z];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        }
        Segment::Circular { from, via, to } => Arc::build(from, via, to)?.length_mm,
    };
    if !len.is_finite() || len < 0.0 {
        return Err(TrajError::NonFiniteInput {
            what: "segment path length",
            value: len,
        });
    }
    Ok(len)
}

/// 三点圆弧的几何（圆心、平面基、起始角、总转角）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Arc {
    center: [f64; 3],
    u: [f64; 3],
    w: [f64; 3],
    radius_mm: f64,
    phi0: f64,
    delta: f64,
    dir: f64,
    length_mm: f64,
}

impl Arc {
    fn build(from: &Pose, via: &Pose, to: &Pose) -> Result<Arc, TrajError> {
        validate_pose_input("arc input from pose", from)?;
        validate_pose_input("arc input via pose", via)?;
        validate_pose_input("arc input to pose", to)?;
        let p0 = [from.x, from.y, from.z];
        let p1 = [via.x, via.y, via.z];
        let p2 = [to.x, to.y, to.z];
        let a = ensure_vec3_finite("arc input difference", sub(p1, p0))?;
        let b = ensure_vec3_finite("arc input difference", sub(p2, p0))?;
        let na = ensure_finite("arc basis a norm", norm(a))?;
        let nb = ensure_finite("arc basis b norm", norm(b))?;
        // 零向量边界保守拒绝（相对容差的分母不能为 0）。
        if na == 0.0 || nb == 0.0 {
            return Err(TrajError::DegenerateArc {
                reason: "from/via/to are coincident or zero-length",
            });
        }
        let n = ensure_vec3_finite("arc normal", cross(a, b))?;
        // 相对容差（sin 夹角）：绝对阈值 1e-9 对 mm 级坐标太松，
        // 近乎共线的三点会被接受并算出 ~1e12 的荒谬半径。
        if ensure_finite("arc normal norm", norm(n))? <= 1e-9 * na * nb {
            return Err(TrajError::DegenerateArc {
                reason: "from/via/to are collinear or coincident",
            });
        }
        let u = ensure_vec3_finite("arc basis u", normalize(a))?;
        let b_perp = ensure_vec3_finite("arc basis w", sub(b, scale(u, dot(b, u))))?;
        if ensure_finite("arc basis w norm", norm(b_perp))? <= 1e-6 * nb {
            return Err(TrajError::DegenerateArc {
                reason: "to lies on the from-via line",
            });
        }
        let w = ensure_vec3_finite("arc basis w", normalize(b_perp))?;
        // 二维坐标：p0=(0,0)，p1=(d,0)，p2=(x2,y2)
        let d = na;
        let x2 = ensure_finite("arc plane x2", dot(b, u))?;
        let y2 = ensure_finite("arc plane y2", dot(b, w))?;
        if y2.abs() <= 1e-6 * nb {
            return Err(TrajError::DegenerateArc {
                reason: "to is collinear with from/via in the arc plane",
            });
        }
        let cx = ensure_finite("arc center cx", d / 2.0)?;
        let cy = ensure_finite("arc center cy", (x2 * x2 + y2 * y2 - d * x2) / (2.0 * y2))?;
        let center = ensure_vec3_finite("arc center", add(p0, add(scale(u, cx), scale(w, cy))))?;
        let radius = ensure_finite("arc radius", (cx * cx + cy * cy).sqrt())?;
        let phi0 = ensure_finite("arc phi0", (-cy).atan2(-cx))?;
        let phi1 = ensure_finite("arc phi1", normalize_angle((0.0 - cy).atan2(d - cx)))?;
        let phi2 = ensure_finite("arc phi2", normalize_angle((y2 - cy).atan2(x2 - cx)))?;
        let d1 = ensure_finite("arc sweep d1", wrap_pos(phi1 - phi0))?;
        let d2 = ensure_finite("arc sweep d2", wrap_pos(phi2 - phi0))?;
        let (dir, delta) = if d1 < d2 {
            (1.0, d2)
        } else {
            (-1.0, std::f64::consts::TAU - d2)
        };
        let delta = ensure_finite("arc sweep delta", delta)?;
        let length_mm = ensure_finite("arc length_mm", radius * delta)?;
        if length_mm < 0.0 {
            return Err(TrajError::NonFiniteInput {
                what: "arc length_mm",
                value: length_mm,
            });
        }
        Ok(Arc {
            center,
            u,
            w,
            radius_mm: radius,
            phi0,
            delta,
            dir,
            length_mm,
        })
    }

    fn point_at(&self, from: &Pose, to: &Pose, s: f64) -> Pose {
        let phi = self.phi0 + self.dir * self.delta * s;
        let (sin_phi, cos_phi) = phi.sin_cos();
        let pos = add(
            self.center,
            add(
                scale(self.u, self.radius_mm * cos_phi),
                scale(self.w, self.radius_mm * sin_phi),
            ),
        );
        let mut pose = pose::slerp_pose(from, to, s);
        pose.x = pos[0];
        pose.y = pos[1];
        pose.z = pos[2];
        pose
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn normalize(a: [f64; 3]) -> [f64; 3] {
    let n = norm(a);
    if n == 0.0 { a } else { scale(a, 1.0 / n) }
}

fn normalize_angle(a: f64) -> f64 {
    let mut x = a % std::f64::consts::TAU;
    if x <= -std::f64::consts::PI {
        x += std::f64::consts::TAU;
    } else if x > std::f64::consts::PI {
        x -= std::f64::consts::TAU;
    }
    x
}

/// 归一化到 `(0, 2π]`。
fn wrap_pos(a: f64) -> f64 {
    let mut x = a % std::f64::consts::TAU;
    if x <= 0.0 {
        x += std::f64::consts::TAU;
    }
    x
}

/// 给笛卡尔采样（L/C 段）补关节角：逐点 IK，种子取上一点，保证关节连续。
///
/// - 返回值 = 补出关节角的采样数；已经有 `joints` 的直接沿用（J 段不会被改）。
/// - **一点失败即整体失败**：返回 `(已补数量, 失败原因)`，调用方必须把它当失败处理
///   （「部分补上」在轨迹里是没有意义的，跳过某点会静默改变碰撞结论）。
/// - `seed` 是起始关节角（通常取上一段的末端）。
pub fn attach_joints(
    model: &RobotModel,
    samples: &mut [Sample],
    seed: [f64; 6],
) -> Result<usize, (usize, String)> {
    // 纯 J 段（所有采样已有 joints）根本不需要 IK ⇒ 不付 PreparedModel 构造/探测成本。
    if samples.iter().all(|s| s.joints.is_some()) {
        return Ok(0);
    }
    let prepared = crate::fk::PreparedModel::new(model);
    attach_joints_with_prepared(model, &prepared, samples, seed)
}

/// 与 [`attach_joints`] 同一判据，但复用调用方已构造的 [`PreparedModel`]
/// （批量程序逐 Move 补关节时只构造一次，不再每段重建）。
///
/// `prepared` 必须由同一个 `model` 实例构造（[`PreparedModel::matches`]）；
/// 错配返回 `Err((0, ...))`，不静默混算。
pub fn attach_joints_with_prepared(
    model: &RobotModel,
    prepared: &crate::fk::PreparedModel<'_>,
    samples: &mut [Sample],
    seed: [f64; 6],
) -> Result<usize, (usize, String)> {
    if !prepared.matches(model) {
        return Err((
            0,
            "PreparedModel does not belong to this model instance (rebuild it with PreparedModel::new on the same model)"
                .to_string(),
        ));
    }
    let mut prev = seed;
    let mut filled = 0usize;
    for (idx, s) in samples.iter_mut().enumerate() {
        if let Some(j) = s.joints {
            prev = j;
            continue;
        }
        let Some(pose) = s.tcp else {
            // 既无关节也无位姿：这不是「补不补」的问题，是采样本身坏了。
            return Err((filled, format!("sample {idx} has neither joints nor tcp")));
        };
        let opts = crate::ik::IkOptions::default();
        let joints = match crate::ik::solve_from_with_prepared(model, prepared, &pose, &prev, &opts)
        {
            Ok(Some(sol)) => sol.joints,
            _ => {
                // 上一颗种子失败 ⇒ 退到确定性多种子，取关节空间最近
                match crate::ik::solve_with_prepared(model, prepared, &pose, &opts) {
                    Ok(sols) => {
                        let best = sols
                            .into_iter()
                            .min_by(|a, bb| {
                                joint_gap(&a.joints, &prev)
                                    .partial_cmp(&joint_gap(&bb.joints, &prev))
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            })
                            .map(|s| s.joints);
                        match best {
                            Some(j) => j,
                            None => {
                                return Err((
                                    filled,
                                    format!("sample {idx}: IK found no solution for this pose"),
                                ));
                            }
                        }
                    }
                    Err(e) => return Err((filled, format!("sample {idx}: {e}"))),
                }
            }
        };
        s.joints = Some(joints);
        prev = joints;
        filled += 1;
    }
    Ok(filled)
}

/// 关节空间距离（度，360 周期取最短）。
fn joint_gap(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| {
            let d = (a[i] - b[i]).rem_euclid(360.0);
            let d = if d > 180.0 { 360.0 - d } else { d };
            d * d
        })
        .sum::<f64>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Link, PxyzRxyz, RobotModel};

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// 供 attach_joints 用的 6 轴合成链（每节零位放置沿 x 递增）。
    fn test_model() -> RobotModel {
        let mk = |name: &str, joint: i32, px: f64| Link {
            name: name.to_string(),
            parent: None,
            joint_axis_index: joint,
            neg_direction: false,
            pxyz_rxyz_index: if joint >= 0 { 5 } else { -1 },
            to_zero: if px == 0.0 {
                vec![]
            } else {
                vec![PxyzRxyz {
                    px,
                    ..PxyzRxyz::default()
                }]
            },
            pre_mul: vec![],
            post_mul: vec![],
            parallel_link: None,
        };
        RobotModel {
            name: "TRAJ6".into(),
            cad_file: "traj6-3d.csb".into(),
            parallel_crank: None,
            links: vec![
                mk("LinkBase", -1, 0.0),
                mk("Axis1", 0, 0.0),
                mk("Axis2", 1, 300.0),
                mk("Axis3", 2, 600.0),
                mk("Axis4", 3, 900.0),
                mk("Axis5", 4, 1100.0),
                mk("Axis6", 5, 1200.0),
            ],
            rods: vec![],
        }
    }

    fn planar_model() -> RobotModel {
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
        RobotModel {
            name: "PLANAR".into(),
            cad_file: "planar-3d.csb".into(),
            parallel_crank: None,
            links: vec![
                mk("LinkBase", -1, PxyzRxyz::default()),
                mk("Axis1", 0, PxyzRxyz::default()),
                mk(
                    "Axis2",
                    1,
                    PxyzRxyz {
                        px: 1000.0,
                        ..PxyzRxyz::default()
                    },
                ),
                // 补齐到 6 轴：J 运动按模型关节数校验，后续轴给零位叠加（只为跑通采样）
                mk("Axis3", 2, PxyzRxyz::default()),
                mk("Axis4", 3, PxyzRxyz::default()),
                mk("Axis5", 4, PxyzRxyz::default()),
                mk("Axis6", 5, PxyzRxyz::default()),
            ],
            rods: vec![],
        }
    }

    #[test]
    fn joint_move_interpolates_joints_and_fk_tcp() {
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [0.0, 0.0, 0.0, 0.0, 0.0, 90.0],
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };
        let samples = mv
            .sample(Some(&planar_model()), 0.25)
            .expect("joint move must sample");
        assert_eq!(samples.len(), 5);
        assert!(close(samples[2].s, 0.5, 1e-12));
        assert!(close(samples[2].joints.unwrap()[5], 45.0, 1e-12));
        assert!(samples[0].tcp.is_some(), "有模型时 J 运动也要给 TCP");
        assert_eq!(samples.last().unwrap().s, 1.0);
        assert!(close(samples[4].t_s, 1.0, 1e-12));
    }

    #[test]
    fn joint_move_without_model_has_no_tcp() {
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [30.0; 6],
            },
            speed: Speed::Seconds(0.5),
            termination: Termination::Fine,
        };
        let samples = mv.sample(None, 0.25).expect("sample");
        assert!(samples.iter().all(|s| s.tcp.is_none()));
        assert!(close(
            samples.last().unwrap().joints.unwrap()[0],
            30.0,
            1e-12
        ));
    }

    #[test]
    fn joint_move_rejects_mm_per_sec() {
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0; 6],
            },
            speed: Speed::MmPerSec(100.0),
            termination: Termination::Fine,
        };
        assert_eq!(
            mv.duration_s(),
            Err(TrajError::SpeedUndefinedForJointMotion)
        );
    }

    #[test]
    fn linear_move_uses_path_length_and_lerps_orientation() {
        let from = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let to = Pose::new(100.0, 0.0, 0.0, 90.0, 0.0, 0.0);
        let mv = Move {
            segment: Segment::Linear { from, to },
            speed: Speed::MmPerSec(50.0),
            termination: Termination::Fine,
        };
        assert!(close(mv.duration_s().unwrap(), 2.0, 1e-12));
        let samples = mv.sample(None, 0.5).expect("linear move must sample");
        assert_eq!(samples.len(), 5);
        let mid = samples[2].tcp.unwrap();
        assert!(close(mid.x, 50.0, 1e-9), "{mid:?}");
        assert!(close(mid.w, 45.0, 1e-9), "姿态应走测地线中点：{mid:?}");
        assert!(samples.iter().all(|s| s.joints.is_none()));
    }

    #[test]
    fn circular_move_passes_through_via_at_half_way() {
        let from = Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let via = Pose::new(0.0, 1.0, 0.0, 0.0, 0.0, 0.0);
        let to = Pose::new(-1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mv = Move {
            segment: Segment::Circular { from, via, to },
            speed: Speed::MmPerSec(1.0),
            termination: Termination::Fine,
        };
        // 半径 1 的半圆：长度 π
        assert!(close(mv.duration_s().unwrap(), std::f64::consts::PI, 1e-9));
        let samples = mv.sample(None, 0.2).expect("arc must sample");
        for s in &samples {
            let p = s.tcp.unwrap();
            let r = (p.x * p.x + p.y * p.y).sqrt();
            assert!(close(r, 1.0, 1e-9), "半径应为 1：{p:?}");
            assert!(close(p.z, 0.0, 1e-12));
        }
        let mid = samples[samples.len() / 2].tcp.unwrap();
        assert!(
            close(mid.x, 0.0, 1e-9) && close(mid.y, 1.0, 1e-9),
            "{mid:?}"
        );
        let last = samples.last().unwrap().tcp.unwrap();
        assert!(
            close(last.x, -1.0, 1e-9) && close(last.y, 0.0, 1e-9),
            "{last:?}"
        );
    }

    #[test]
    fn nearly_collinear_arc_with_mm_scale_coordinates_is_rejected() {
        // 绝对阈值 1e-9 会放过这组点（之前算出 ~1e12 mm 半径）。
        let from = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let via = Pose::new(1000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let to = Pose::new(2000.0, 1e-6, 0.0, 0.0, 0.0, 0.0);
        let mv = Move {
            segment: Segment::Circular { from, via, to },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };
        assert!(matches!(
            mv.sample(None, 0.1),
            Err(TrajError::DegenerateArc { .. })
        ));
    }

    #[test]
    fn degenerate_arc_is_rejected() {
        let from = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let via = Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let to = Pose::new(2.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mv = Move {
            segment: Segment::Circular { from, via, to },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };
        assert!(matches!(
            mv.sample(None, 0.1),
            Err(TrajError::DegenerateArc { .. })
        ));
    }

    #[test]
    fn cnt_defaults_to_error_and_can_be_sampled_as_fine() {
        let mv = Move {
            segment: Segment::Linear {
                from: Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                to: Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Cnt(50),
        };
        assert_eq!(mv.sample(None, 0.5), Err(TrajError::CntNeedsBlendModel(50)));
        let samples = mv
            .sample_with(None, 0.5, CntPolicy::StopAtTarget)
            .expect("explicit policy must sample");
        assert!(samples.iter().all(|s| s.blend_ignored));
    }

    #[test]
    fn percent_speed_needs_envelope_then_converts() {
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0; 6],
            },
            speed: Speed::Percent(50.0),
            termination: Termination::Fine,
        };
        // duration_s 不带包络：无法换算，显式报错而不是猜测。
        assert_eq!(
            mv.duration_s(),
            Err(TrajError::PercentNeedsEnvelope { percent: 50.0 })
        );
        // vmax=100 deg/s, 50% ⇒ 50 deg/s 每轴，10 deg ⇒ 0.2 s。
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        assert!(close(mv.duration_with_envelope(&env).unwrap(), 0.2, 1e-12));
    }

    #[test]
    fn percent_on_cartesian_segment_is_rejected() {
        let mv = Move {
            segment: Segment::Linear {
                from: Pose::ZERO,
                to: Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            },
            speed: Speed::Percent(50.0),
            termination: Termination::Fine,
        };
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        assert_eq!(
            mv.duration_with_envelope(&env),
            Err(TrajError::PercentNeedsEnvelope { percent: 50.0 })
        );
    }

    #[test]
    fn percent_with_bad_envelope_percent_is_an_envelope_error() {
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0; 6],
            },
            speed: Speed::Percent(0.0),
            termination: Termination::Fine,
        };
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        assert!(matches!(
            mv.duration_with_envelope(&env),
            Err(TrajError::Envelope(_))
        ));
    }

    #[test]
    fn seconds_and_mm_per_sec_duration_bit_for_bit_under_envelope() {
        let env = SpeedEnvelope::from_uniform(100.0).expect("envelope");
        let sec = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0; 6],
            },
            speed: Speed::Seconds(1.25),
            termination: Termination::Fine,
        };
        assert_eq!(
            sec.duration_with_envelope(&env).unwrap().to_bits(),
            sec.duration_s().unwrap().to_bits()
        );
        let lin = Move {
            segment: Segment::Linear {
                from: Pose::ZERO,
                to: Pose::new(100.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            },
            speed: Speed::MmPerSec(50.0),
            termination: Termination::Fine,
        };
        assert_eq!(
            lin.duration_with_envelope(&env).unwrap().to_bits(),
            lin.duration_s().unwrap().to_bits()
        );
    }

    #[test]
    fn blend_policy_reports_needs_model() {
        let mv = Move {
            segment: Segment::Linear {
                from: Pose::ZERO,
                to: Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Cnt(50),
        };
        assert_eq!(
            mv.sample_with(None, 0.5, CntPolicy::Blend),
            Err(TrajError::BlendNeedsModel)
        );
    }

    #[test]
    fn speed_and_cnt_policy_display() {
        assert_eq!(Speed::Seconds(0.5).to_string(), "0.5sec");
        assert_eq!(Speed::MmPerSec(200.0).to_string(), "200mm/sec");
        assert_eq!(Speed::Percent(100.0).to_string(), "100%");
        assert_eq!(CntPolicy::Reject.to_string(), "reject");
        assert_eq!(CntPolicy::StopAtTarget.to_string(), "stop-at-target");
        assert_eq!(CntPolicy::Blend.to_string(), "blend");
    }

    #[test]
    fn attach_joints_recovers_joints_from_reachable_poses() {
        // 先由 J 运动造出「位姿一定可达」的采样（joints + tcp 都有），
        // 再把 joints 抹掉，看 attach_joints 能不能用 IK 把它们补回来。
        let model = test_model();
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0, 10.0, -5.0, 3.0, -2.0, 8.0],
                to: [20.0, -10.0, 5.0, -3.0, 4.0, -8.0],
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };
        let mut samples = mv.sample(Some(&model), 0.25).expect("sample");
        let poses: Vec<Pose> = samples.iter().map(|s| s.tcp.expect("tcp")).collect();
        for s in samples.iter_mut() {
            s.joints = None;
        }
        let filled = attach_joints(&model, &mut samples, [0.0; 6]).expect("ik fill");
        assert_eq!(filled, samples.len());
        for (s, p) in samples.iter().zip(poses.iter()) {
            let j = s.joints.expect("filled");
            let back = crate::fk::forward(&model, &j).expect("fk").tcp_pose();
            let d =
                ((back.x - p.x).powi(2) + (back.y - p.y).powi(2) + (back.z - p.z).powi(2)).sqrt();
            assert!(d < 1e-2, "sample residual {d}mm (pose {p:?}, joints {j:?})");
        }
    }

    #[test]
    fn attach_joints_reports_the_sample_index_when_ik_fails() {
        let model = test_model();
        // 远到不可达的位姿：必须带下标报错，不许静默留下 joints=None
        let mut samples = vec![Sample {
            t_s: 0.0,
            s: 0.0,
            tcp: Some(Pose::new(9000.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
            joints: None,
            blend_ignored: false,
        }];
        let err = attach_joints(&model, &mut samples, [0.0; 6]).expect_err("unreachable");
        assert_eq!(err.0, 0);
        assert!(err.1.contains("sample 0"), "{err:?}");
    }

    #[test]
    fn attach_joints_keeps_joint_samples_untouched() {
        let model = test_model();
        let mv = Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            },
            speed: Speed::Seconds(0.5),
            termination: Termination::Fine,
        };
        let mut samples = mv.sample(Some(&model), 0.25).expect("sample");
        let before: Vec<Option<[f64; 6]>> = samples.iter().map(|s| s.joints).collect();
        let filled = attach_joints(&model, &mut samples, [0.0; 6]).expect("no-op");
        assert_eq!(filled, 0, "J 段已有 joints，不该重算");
        let after: Vec<Option<[f64; 6]>> = samples.iter().map(|s| s.joints).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn non_positive_dt_or_speed_is_an_error() {
        let mv = Move {
            segment: Segment::Linear {
                from: Pose::ZERO,
                to: Pose::new(1.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };
        assert!(mv.sample(None, 0.0).is_err());
        let bad = Move {
            speed: Speed::Seconds(0.0),
            ..mv
        };
        assert!(bad.sample(None, 0.1).is_err());
    }
}
