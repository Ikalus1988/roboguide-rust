//! **Mimic 式示教扩增（离线几何核心，issue #8）**。
//!
//! 目标（`docs/rfc-vla-bridge.md` §三.2）：拿少量教点/轨迹，在任务空间施加**刚体变换族**
//! 批量生成空间变体，再逐变体过滤并给结构化拒绝原因。本模块只做离线确定性几何：
//!
//! 1. **输入**：kin_calib JSONL（每行至少有 `j_deg`〔6〕；`id` / `xyzwpr_f2` / `cfg` 可带），
//!    或 golden-samples 级轨迹行（`rgx-golden/v0.1` 形态：一行含非空 `samples[{t_ms,j_deg}]`，
//!    `id`/`program` 可带；`t_ms` 必须为 `rgx-golden/v0.1` 的非负整数 u64 且严格递增）。两者均可混排；展开后的样本序即
//!    轨迹帧序（0 基 `frame` 随拒绝原因一起报出，`line` 保留原始物理行号）。
//! 2. **变换**：在基座 / 用户帧 / 工具帧下施加平移+旋转刚体变换（`TransformSpec`）。
//!    - `base`: `Δ ∘ P`
//!    - `user`: `UF ∘ Δ ∘ UF⁻¹ ∘ P`
//!    - `tool`: `P ∘ Δ`
//!
//!    教点关节角先用 [`crate::fk::forward`] 算零拟合参数 FK（位置/姿态口径与 G3.1 一致）。
//! 3. **过滤**（逐变体，结构化原因「哪个判据、哪一帧」）：
//!    `reachability`（IK 无收敛解）→ `joint_limits`（全部解超单轴限位）→
//!    `coupling`（全部解超 J2/J3 等耦合包络）→ `acceptance_surface`（可选接受面）→
//!    `self_collision`（全部候选解本体自碰，由调用方注入网格检查闭包）。
//!    过滤顺序固定，且**选解优先离教点关节角最近**（Mimic 的构型连续性口径）。
//! 4. **输出**：沿用 kin_calib JSONL schema（`id/j_deg/xyzwpr_f2/cfg`；`arrived=true` 表示
//!    **离线 FK/IK 回读过门**，不是实机到位——同时写 `pending_real_readback=true` 与
//!    `verification="offline_fk_ik_roundtrip"`），附扩增前后覆盖分布直方图（关节空间 +
//!    TCP 位置 + TCP 姿态）。
//!
//! 口径边界：
//! - FK/IK 仍是未与 ROBOGUIDE 校准的 def 链（issue #2 S4）⇒ 结论只在这套运动学下成立；
//! - 判据 1「仿真侧摆姿回读到位」需要真实控制器/仿真器执行，本模块只做离线等价替代，
//!   在输出与报告里显式写 `pending_real_readback`。

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::config::ConfigConvention;
use crate::fk::{self, KinematicModel, PreparedModel};
use crate::ik::{IkError, IkOptions, IkSolution, solve_early_with_prepared};
use crate::limits::{AcceptanceSurface, CouplingLimit};
use crate::model::RobotModel;
use crate::pose::{self, Mat4, Pose, mat4_mul};

/// G3.1① 的位姿门（位置 mm / 姿态 deg）：变体 FK 回读必须过这道门才算接受。
pub const GATE_POS_MM: f64 = 0.05;
/// 姿态门（度）。
pub const GATE_ORI_DEG: f64 = 0.01;

/// 刚体变换施加的参考帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformFrame {
    /// 基座/世界帧：`Δ ∘ P`。
    Base,
    /// 用户帧：`UF ∘ Δ ∘ UF⁻¹ ∘ P`。
    User,
    /// 工具/TCP 帧：`P ∘ Δ`（变换随工具姿态走）。
    Tool,
}

impl TransformFrame {
    pub fn as_str(self) -> &'static str {
        match self {
            TransformFrame::Base => "base",
            TransformFrame::User => "user",
            TransformFrame::Tool => "tool",
        }
    }

    pub fn parse(s: &str) -> Result<TransformFrame, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "base" | "world" | "base_frame" => Ok(TransformFrame::Base),
            "user" | "user_frame" | "uf" => Ok(TransformFrame::User),
            "tool" | "tool_frame" | "tcp" | "ut" => Ok(TransformFrame::Tool),
            other => Err(format!(
                "unknown transform frame '{other}' (expected base | user | tool)"
            )),
        }
    }
}

/// 一个刚体变换项：`id` + 平移(mm)/旋转(WPR deg)。零值 = 恒等变换。
#[derive(Debug, Clone, PartialEq)]
pub struct TransformItem {
    pub id: String,
    pub delta: Pose,
}

/// 变换族规格（来自 `--transforms` JSON）。
#[derive(Debug, Clone, PartialEq)]
pub struct TransformSpec {
    pub frame: TransformFrame,
    /// 仅在 `frame=user` 时生效；缺省 = 单位用户帧。
    pub user_frame: Pose,
    pub transforms: Vec<TransformItem>,
}

impl TransformSpec {
    /// 解析 JSON：
    ///
    /// ```json
    /// {
    ///   "frame": "user",
    ///   "user_frame": [100, 0, 0, 0, 0, 90],
    ///   "transforms": [
    ///     {"id": "shift_x10", "translate": [10, 0, 0]},
    ///     {"id": "yaw5", "rotate_wpr_deg": [0, 0, 5]}
    ///   ]
    /// }
    /// ```
    ///
    /// - `frame` 缺省 `base`；也只认 `base | user | tool`（别名 world/uf/ut/tcp）。
    /// - `user_frame` 也接受 `{"xyz": [3], "wpr": [3]}`。
    /// - 每项 `translate`（或 `xyz`）与 `rotate_wpr_deg`（或 `wpr` / `rotate`）可省，
    ///   省 = 0；数值必须有限；id 重复直接报错（不静默覆盖）。
    pub fn from_json(text: &str) -> Result<TransformSpec, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
        let obj = doc
            .as_object()
            .ok_or_else(|| "transform spec must be a JSON object".to_string())?;
        let frame = match obj.get("frame") {
            None | Some(Value::Null) => TransformFrame::Base,
            Some(Value::String(s)) => TransformFrame::parse(s)?,
            Some(other) => {
                return Err(format!(
                    "frame must be a string (got {})",
                    json_type_name(other)
                ));
            }
        };
        let user_frame = match obj.get("user_frame") {
            None | Some(Value::Null) => Pose::ZERO,
            Some(v) => parse_pose_value(v).map_err(|e| format!("user_frame: {e}"))?,
        };
        let list = obj
            .get("transforms")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "transform spec needs 'transforms' array".to_string())?;
        if list.is_empty() {
            return Err("'transforms' array is empty".to_string());
        }
        let mut out = Vec::with_capacity(list.len());
        let mut seen = HashSet::new();
        for (i, item) in list.iter().enumerate() {
            let it = item
                .as_object()
                .ok_or_else(|| format!("transforms[{i}] must be an object"))?;
            let id = match it.get("id") {
                None | Some(Value::Null) => format!("tf_{i:03}"),
                Some(Value::String(s)) if s.trim().is_empty() => {
                    return Err(format!("transforms[{i}].id is empty"));
                }
                Some(Value::String(s)) => s.trim().to_string(),
                Some(other) => {
                    return Err(format!(
                        "transforms[{i}].id must be a string (got {})",
                        json_type_name(other)
                    ));
                }
            };
            if !seen.insert(id.clone()) {
                return Err(format!("duplicate transform id '{id}'"));
            }
            let translate = first_present(it, &["translate", "xyz"])
                .map(|v| parse_vec3_f64(v, &format!("transforms[{i}].translate")))
                .transpose()?
                .unwrap_or([0.0; 3]);
            let rotate = first_present(it, &["rotate_wpr_deg", "rotate", "wpr"])
                .map(|v| parse_vec3_f64(v, &format!("transforms[{i}].rotate_wpr_deg")))
                .transpose()?
                .unwrap_or([0.0; 3]);
            let delta = Pose::new(
                translate[0],
                translate[1],
                translate[2],
                rotate[0],
                rotate[1],
                rotate[2],
            );
            out.push(TransformItem { id, delta });
        }
        Ok(TransformSpec {
            frame,
            user_frame,
            transforms: out,
        })
    }

    /// `user_frame` / 变换摘要（报告用）。
    pub fn summary_json(&self) -> Value {
        json!({
            "frame": self.frame.as_str(),
            "user_frame": pose_json(self.user_frame),
            "transforms": self.transforms.iter().map(|t| json!({
                "id": t.id,
                "translate": [t.delta.x, t.delta.y, t.delta.z],
                "rotate_wpr_deg": [t.delta.w, t.delta.p, t.delta.r],
            })).collect::<Vec<_>>(),
        })
    }
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn first_present<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| obj.get(*k))
}

fn parse_vec3_f64(v: &Value, what: &str) -> Result<[f64; 3], String> {
    let arr = v
        .as_array()
        .ok_or_else(|| format!("{what} must be [3 numbers]"))?;
    if arr.len() != 3 {
        return Err(format!("{what} must have 3 numbers, got {}", arr.len()));
    }
    let mut out = [0.0f64; 3];
    for (i, x) in arr.iter().enumerate() {
        let f = x
            .as_f64()
            .ok_or_else(|| format!("{what}[{i}] must be a number"))?;
        if !f.is_finite() {
            return Err(format!("{what}[{i}] must be finite"));
        }
        out[i] = f;
    }
    Ok(out)
}

fn parse_pose_value(v: &Value) -> Result<Pose, String> {
    if let Some(arr) = v.as_array() {
        if arr.len() != 6 {
            return Err(format!("pose array must have 6 numbers, got {}", arr.len()));
        }
        let mut n = [0.0f64; 6];
        for (i, x) in arr.iter().enumerate() {
            n[i] = x
                .as_f64()
                .ok_or_else(|| format!("pose[{i}] must be a number"))?;
            if !n[i].is_finite() {
                return Err(format!("pose[{i}] must be finite"));
            }
        }
        return Ok(Pose::new(n[0], n[1], n[2], n[3], n[4], n[5]));
    }
    if let Some(obj) = v.as_object() {
        let xyz = obj
            .get("xyz")
            .map(|x| parse_vec3_f64(x, "xyz"))
            .transpose()?
            .unwrap_or([0.0; 3]);
        let wpr = obj
            .get("wpr")
            .map(|x| parse_vec3_f64(x, "wpr"))
            .transpose()?
            .unwrap_or([0.0; 3]);
        Ok(Pose::new(xyz[0], xyz[1], xyz[2], wpr[0], wpr[1], wpr[2]))
    } else {
        Err("pose must be [x,y,z,w,p,r] or {\"xyz\":[...], \"wpr\":[...]}".to_string())
    }
}

/// 输入样本（kin_calib JSONL 的一行）。
#[derive(Debug, Clone, PartialEq)]
pub struct KinCalibSample {
    pub id: String,
    /// 0 基样本/轨迹帧序号（展开后的非空样本计数：普通单帧行=非空行计数）。
    pub frame: usize,
    /// 1 基原始文件行号（含空行；golden 多帧行展开后各帧共享同一物理行号）。
    pub line: usize,
    pub j_deg: [f64; 6],
    /// 输入里的 `xyzwpr_f2`（可缺；扩增用 FK 重新算，不拿它当真源）。
    pub xyzwpr_f2: Option<Pose>,
    pub cfg: Option<String>,
}

fn parse_jdeg6(j: &Value, line_no: usize, label: &str) -> Result<[f64; 6], String> {
    let j = j
        .as_array()
        .ok_or_else(|| format!("line {line_no}: {label} must be [6 numbers]"))?;
    if j.len() != 6 {
        return Err(format!(
            "line {line_no}: {label} must have 6 numbers, got {}",
            j.len()
        ));
    }
    let mut joints = [0.0f64; 6];
    for (i, x) in j.iter().enumerate() {
        let f = x
            .as_f64()
            .ok_or_else(|| format!("line {line_no}: {label}[{i}] must be a number"))?;
        if !f.is_finite() {
            return Err(format!("line {line_no}: {label}[{i}] must be finite"));
        }
        joints[i] = f;
    }
    Ok(joints)
}

/// 解析 kin_calib / golden-samples JSONL。
///
/// - 普通行：至少 `j_deg`（6 个有限数）；缺 `j_deg` 时回落 `target_j_deg`（到位采集行的教点值）。
/// - golden-samples 行（`rgx-golden/v0.1` 形态，无顶层 `j_deg`/`target_j_deg`）：`samples` 必须为非空
///   数组，每项 `{t_ms, j_deg}`；`t_ms` 必须为 u64 非负整数（拒绝负数/小数/非整数）且在同一行内严格递增；`id` 缺省回落非空
///   `program`，再缺省回落 `lineN`。一行内按 `samples` 顺序展开为多帧（共享物理行号）。
///
/// 空行跳过但保留原始行号。
pub fn parse_kin_calib_jsonl(text: &str) -> Result<Vec<KinCalibSample>, String> {
    let mut out = Vec::new();
    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let line_no = lineno + 1;
        let v: Value =
            serde_json::from_str(line).map_err(|e| format!("line {line_no}: not JSON: {e}"))?;
        let obj = v.as_object().ok_or_else(|| {
            format!(
                "line {line_no}: expected JSON object, got {}",
                json_type_name(&v)
            )
        })?;
        let flat = obj.get("j_deg").or_else(|| obj.get("target_j_deg"));
        if let Some(j) = flat {
            let joints = parse_jdeg6(j, line_no, "j_deg").map_err(|e| {
                if j.as_array().is_none() {
                    format!("line {line_no}: needs j_deg (6 numbers)")
                } else {
                    e
                }
            })?;
            let id = match obj.get("id") {
                None | Some(Value::Null) => format!("line{line_no}"),
                Some(Value::String(s)) => s.to_string(),
                Some(other) => {
                    return Err(format!(
                        "line {line_no}: id must be a string (got {})",
                        json_type_name(other)
                    ));
                }
            };
            let xyzwpr_f2 = match obj.get("xyzwpr_f2") {
                None | Some(Value::Null) => None,
                Some(x) => Some(
                    parse_pose_value(x).map_err(|e| format!("line {line_no}: xyzwpr_f2: {e}"))?,
                ),
            };
            let cfg = match obj.get("cfg") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.to_string()),
                Some(other) => {
                    return Err(format!(
                        "line {line_no}: cfg must be a string (got {})",
                        json_type_name(other)
                    ));
                }
            };
            out.push(KinCalibSample {
                id,
                frame: out.len(),
                line: line_no,
                j_deg: joints,
                xyzwpr_f2,
                cfg,
            });
            continue;
        }
        let Some(samples_value) = obj.get("samples") else {
            return Err(format!("line {line_no}: needs j_deg (6 numbers)"));
        };
        let samples_arr = samples_value
            .as_array()
            .ok_or_else(|| format!("line {line_no}: samples must be an array"))?;
        if samples_arr.is_empty() {
            return Err(format!("line {line_no}: samples is empty"));
        }
        let explicit_id = match obj.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.to_string()),
            Some(other) => {
                return Err(format!(
                    "line {line_no}: id must be a string (got {})",
                    json_type_name(other)
                ));
            }
        };
        let program_id = match obj.get("program") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.to_string()),
            Some(Value::String(_)) => None,
            Some(other) => {
                return Err(format!(
                    "line {line_no}: program must be a string (got {})",
                    json_type_name(other)
                ));
            }
        };
        let id = explicit_id
            .or(program_id)
            .unwrap_or_else(|| format!("line{line_no}"));
        let cfg = match obj.get("cfg") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.to_string()),
            Some(other) => {
                return Err(format!(
                    "line {line_no}: cfg must be a string (got {})",
                    json_type_name(other)
                ));
            }
        };
        let mut prev_t: Option<u64> = None;
        for (i, item) in samples_arr.iter().enumerate() {
            let sobj = item
                .as_object()
                .ok_or_else(|| format!("line {line_no}: samples[{i}] must be an object"))?;
            // `rgx-golden/v0.1` 的 t_ms 是 u64 毫秒：严格按非负整数解析，
            // 不经 as_f64（否则 >2^53 的相邻整数会精度塌缩，且负数/小数会被接收）。
            let t = match sobj.get("t_ms") {
                Some(t) => t.as_u64().ok_or_else(|| {
                    format!(
                        "line {line_no}: samples[{i}].t_ms must be a non-negative integer (u64), got {t}"
                    )
                })?,
                None => {
                    return Err(format!("line {line_no}: samples[{i}].t_ms is required"));
                }
            };
            if let Some(prev) = prev_t
                && t <= prev
            {
                return Err(format!(
                    "line {line_no}: samples[{i}].t_ms must be strictly increasing ({prev} then {t})"
                ));
            }
            prev_t = Some(t);
            let j = sobj
                .get("j_deg")
                .ok_or_else(|| format!("line {line_no}: samples[{i}] needs j_deg (6 numbers)"))?;
            let joints = parse_jdeg6(j, line_no, &format!("samples[{i}].j_deg"))?;
            out.push(KinCalibSample {
                id: id.clone(),
                frame: out.len(),
                line: line_no,
                j_deg: joints,
                xyzwpr_f2: None,
                cfg: cfg.clone(),
            });
        }
    }
    if out.is_empty() {
        return Err("no samples in JSONL".to_string());
    }
    Ok(out)
}

/// 在指定参考帧下把刚体变换 `delta` 作用到基座系 TCP 位姿 `base`。
pub fn apply_delta(frame: TransformFrame, user_frame: &Pose, base: &Pose, delta: &Pose) -> Pose {
    let base_m = base.to_mat4();
    let delta_m = delta.to_mat4();
    let out_m: Mat4 = match frame {
        TransformFrame::Base => mat4_mul(delta_m, base_m),
        TransformFrame::Tool => mat4_mul(base_m, delta_m),
        TransformFrame::User => {
            let uf = user_frame.to_mat4();
            let uf_inv = pose::inverse_rigid(&uf);
            mat4_mul(mat4_mul(mat4_mul(uf, delta_m), uf_inv), base_m)
        }
    };
    Pose::from_mat4(&out_m)
}

/// 过滤判据（结构化拒绝原因的 `criterion` 字段）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Criterion {
    /// 目标位姿 IK 没有任何收敛解（够不着/模型病态）。
    Reachability,
    /// 收敛解全部超出单轴关节限位。
    JointLimits,
    /// 收敛解全部落在耦合包络（如 J2+J3 窗口）外。
    Coupling,
    /// 收敛解全部落在接受面包络（folded/extended）外。
    AcceptanceSurface,
    /// 位姿可达且满足限位/耦合，但全部候选解本体自碰。
    SelfCollision,
}

impl Criterion {
    pub fn as_str(self) -> &'static str {
        match self {
            Criterion::Reachability => "reachability",
            Criterion::JointLimits => "joint_limits",
            Criterion::Coupling => "coupling",
            Criterion::AcceptanceSurface => "acceptance_surface",
            Criterion::SelfCollision => "self_collision",
        }
    }

    /// 候选解阶段的进度排序：数字越大 = 通过的前置判据越多（选最深失败原因）。
    fn stage_rank(self) -> u8 {
        match self {
            Criterion::Reachability => 0,
            Criterion::JointLimits => 1,
            Criterion::Coupling => 2,
            Criterion::AcceptanceSurface => 3,
            Criterion::SelfCollision => 4,
        }
    }
}

/// 扩增过滤选项。
#[derive(Debug, Clone)]
pub struct AugmentOptions {
    /// 单轴关节限位（度，含端点）；`None` = 不限位（不推荐，报告会点名）。
    pub limits: Option<[[f64; 2]; 6]>,
    /// 耦合包络（如 J2+J3）。
    pub couplings: Vec<CouplingLimit>,
    /// 可选接受面包络（需要 def 模型的几何量）。
    pub acceptance: Option<AcceptanceSurface>,
    /// 输出 `cfg` 的推导约定（默认 synthesis；输出自带来源标记）。
    pub convention: ConfigConvention,
    /// IK 种子数上限（None = 默认 76）。
    pub max_seeds: Option<usize>,
    /// FK 回读门（mm）。
    pub position_tolerance_mm: f64,
    /// FK 回读门（deg）。
    pub orientation_tolerance_deg: f64,
}

impl Default for AugmentOptions {
    fn default() -> Self {
        AugmentOptions {
            limits: None,
            couplings: Vec::new(),
            acceptance: None,
            convention: ConfigConvention::synthetic_default(),
            max_seeds: None,
            position_tolerance_mm: GATE_POS_MM,
            orientation_tolerance_deg: GATE_ORI_DEG,
        }
    }
}

/// 被接受的变体（kin_calib JSONL 行 + 溯源字段）。
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedVariant {
    pub id: String,
    pub source_id: String,
    pub source_frame: usize,
    pub transform_id: String,
    pub j_deg: [f64; 6],
    pub target_pose: Pose,
    pub xyzwpr_f2: Pose,
    pub cfg: String,
    pub pos_err_mm: f64,
    pub ori_err_deg: f64,
}

impl AcceptedVariant {
    /// kin_calib JSONL 行（既有 `rgx kin selrate` 可读：`j_deg` + `cfg` 必备）。
    pub fn to_json(&self, convention_synthetic: bool) -> Value {
        json!({
            "id": self.id,
            "j_deg": self.j_deg,
            "xyzwpr_f2": pose_array(self.xyzwpr_f2),
            "cfg": self.cfg,
            // 离线语义：过的是 FK/IK 回读门，不是实机到位；真实回读仍待实机/仿真器。
            "arrived": true,
            "verification": "offline_fk_ik_roundtrip",
            "pending_real_readback": true,
            "source_id": self.source_id,
            "source_frame": self.source_frame,
            "transform_id": self.transform_id,
            "target_xyzwpr_f2": pose_array(self.target_pose),
            "pos_err_mm": self.pos_err_mm,
            "ori_err_deg": self.ori_err_deg,
            "cfg_convention_synthetic": convention_synthetic,
        })
    }
}

/// 被拒绝的变体（结构化原因：判据 + 源帧 + 变换 + 细节）。
#[derive(Debug, Clone, PartialEq)]
pub struct RejectedVariant {
    pub variant_id: String,
    pub source_id: String,
    pub source_frame: usize,
    pub source_line: usize,
    pub transform_id: String,
    pub criterion: Criterion,
    pub detail: String,
    pub target_pose: Pose,
    /// 失败阶段最深的候选解关节角（可达性失败时无候选解）。
    pub candidate_joints: Option<[f64; 6]>,
}

impl RejectedVariant {
    pub fn to_json(&self) -> Value {
        json!({
            "variant_id": self.variant_id,
            "source_id": self.source_id,
            "frame": self.source_frame,
            "source_line": self.source_line,
            "transform_id": self.transform_id,
            "criterion": self.criterion.as_str(),
            "detail": self.detail,
            "target_xyzwpr_f2": pose_array(self.target_pose),
            "candidate_joints": self.candidate_joints,
        })
    }
}

/// 单个轴（或姿态分量）的直方图对照。
#[derive(Debug, Clone, PartialEq)]
pub struct AxisCoverage {
    pub axis: String,
    pub edges: Vec<f64>,
    pub before: Vec<usize>,
    pub added: Vec<usize>,
    pub after: Vec<usize>,
}

impl AxisCoverage {
    pub fn to_json(&self) -> Value {
        json!({
            "axis": self.axis,
            "edges": self.edges,
            "before": self.before,
            "added": self.added,
            "after": self.after,
        })
    }
}

/// 扩增前后覆盖分布（姿态空间采样直方图级）。
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageReport {
    pub samples_before: usize,
    pub samples_added: usize,
    pub samples_after: usize,
    /// 6 轴关节角直方图（12 桶 × 30°，归一化到 (-180,180]）。
    pub joint_deg: Vec<AxisCoverage>,
    /// TCP 位置 X/Y/Z 直方图（10 桶，边沿按合并样本范围自适应并随报告固定）。
    pub tcp_position_mm: Vec<AxisCoverage>,
    /// TCP 姿态 W/P/R 直方图（12 桶 × 30°，规范 WPR）。
    pub tcp_orientation_deg: Vec<AxisCoverage>,
}

impl CoverageReport {
    pub fn to_json(&self) -> Value {
        json!({
            "definition": "before = input samples; added = accepted variants; after = before + added",
            "samples_before": self.samples_before,
            "samples_added": self.samples_added,
            "samples_after": self.samples_after,
            "joint_deg": self.joint_deg.iter().map(AxisCoverage::to_json).collect::<Vec<_>>(),
            "tcp_position_mm": self.tcp_position_mm.iter().map(AxisCoverage::to_json).collect::<Vec<_>>(),
            "tcp_orientation_deg": self.tcp_orientation_deg.iter().map(AxisCoverage::to_json).collect::<Vec<_>>(),
        })
    }
}

/// 扩增结果。
#[derive(Debug, Clone, PartialEq)]
pub struct AugmentResult {
    pub variants: Vec<AcceptedVariant>,
    pub rejections: Vec<RejectedVariant>,
    pub coverage: CoverageReport,
    pub attempted: usize,
}

impl AugmentResult {
    pub fn accepted(&self) -> usize {
        self.variants.len()
    }

    pub fn rejected(&self) -> usize {
        self.rejections.len()
    }

    pub fn rejected_by(&self, criterion: Criterion) -> usize {
        self.rejections
            .iter()
            .filter(|r| r.criterion == criterion)
            .count()
    }

    /// 接受变体的 kin_calib JSONL（每行一个对象，末尾换行）。
    pub fn accepted_jsonl(&self, convention_synthetic: bool) -> String {
        let mut out = String::new();
        for v in &self.variants {
            out.push_str(&v.to_json(convention_synthetic).to_string());
            out.push('\n');
        }
        out
    }
}

/// 本体自碰检查闭包：返回 `Some(detail)` = 撞了（`None` = 无碰撞）。
pub type SelfCollisionFn<'a> = dyn Fn(&[f64; 6]) -> Option<String> + 'a;

fn candidate_rejection(
    model: &RobotModel,
    joints: &[f64; 6],
    opts: &AugmentOptions,
    self_collision: Option<&SelfCollisionFn<'_>>,
) -> Option<(Criterion, String)> {
    if let Some(limits) = opts.limits {
        let mut bad = Vec::new();
        for (i, v) in joints.iter().enumerate() {
            let [lo, hi] = limits[i];
            if *v < lo - 1e-9 || *v > hi + 1e-9 {
                bad.push(format!("J{}={:.3}° 超出 [{:.3}, {:.3}]", i + 1, v, lo, hi));
            }
        }
        if !bad.is_empty() {
            return Some((Criterion::JointLimits, bad.join("; ")));
        }
    }
    for c in &opts.couplings {
        if !c.contains(joints) {
            return Some((
                Criterion::Coupling,
                format!("{}（候选值 {:.3}）", c.describe(), c.evaluate(joints)),
            ));
        }
    }
    if let Some(a) = &opts.acceptance {
        if let Some(lo) = a.min_j2_plus_j3 {
            let sum = joints[1] + joints[2];
            if sum < lo - 1e-9 {
                return Some((
                    Criterion::AcceptanceSurface,
                    format!("min_j2_plus_j3={lo:.3}：J2+J3={sum:.3}"),
                ));
            }
        }
        if let Some(hi) = a.max_wrist_x_mm {
            match model.geometry("wrist_x_mm", joints) {
                Some(wx) if wx <= hi + 1e-9 => {}
                Some(wx) => {
                    return Some((
                        Criterion::AcceptanceSurface,
                        format!("max_wrist_x_mm={hi:.3}：wrist_x={wx:.3}mm"),
                    ));
                }
                None => {
                    return Some((
                        Criterion::AcceptanceSurface,
                        "max_wrist_x_mm：模型给不出 wrist_x_mm（按不在接受面内处理）".to_string(),
                    ));
                }
            }
        }
    }
    if let Some(check) = self_collision
        && let Some(detail) = check(joints)
    {
        return Some((Criterion::SelfCollision, detail));
    }
    None
}

fn pose_distance_mm(a: &Pose, b: &Pose) -> f64 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    let dz = a.z - b.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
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

/// 对输入样本 × 变换族做离线 Mimic 式扩增。
///
/// - `self_collision`：可选本体自碰检查闭包（`None` = 无碰撞结论；返回 `Some(detail)` = 撞了）。
///   rgx-kin 不依赖 rgx-geom，CLI 层把 `RobotMesh::check` 注入进来（同一口径只有一份实现）。
pub fn augment(
    model: &RobotModel,
    samples: &[KinCalibSample],
    spec: &TransformSpec,
    opts: &AugmentOptions,
    self_collision: Option<&SelfCollisionFn<'_>>,
) -> Result<AugmentResult, String> {
    if samples.is_empty() {
        return Err("no samples to augment".to_string());
    }
    if spec.transforms.is_empty() {
        return Err("transform list is empty".to_string());
    }
    if !opts.position_tolerance_mm.is_finite() || opts.position_tolerance_mm < 0.0 {
        return Err("position_tolerance_mm must be finite and >= 0".to_string());
    }
    if !opts.orientation_tolerance_deg.is_finite() || opts.orientation_tolerance_deg < 0.0 {
        return Err("orientation_tolerance_deg must be finite and >= 0".to_string());
    }

    // 先算源样本 FK 位姿（覆盖分布的 before 也要它）。
    let mut source_poses = Vec::with_capacity(samples.len());
    for s in samples {
        if s.j_deg.iter().any(|v| !v.is_finite()) {
            return Err(format!("sample '{}' has non-finite joints", s.id));
        }
        let chain = fk::forward(model, &s.j_deg)
            .map_err(|e| format!("sample '{}' ({}) FK failed: {e}", s.id, s.line))?;
        source_poses.push(chain.tcp_pose());
    }

    let mut variants: Vec<AcceptedVariant> = Vec::new();
    let mut rejections: Vec<RejectedVariant> = Vec::new();
    let attempted = samples.len() * spec.transforms.len();

    let mut ik_opts = IkOptions::default();
    if let Some(n) = opts.max_seeds {
        ik_opts.max_seeds = n.max(1);
    }
    // 单轴限位不交给 IK：这里要区分「不可达」与「够得着但全超限位」两种拒绝原因。
    ik_opts.limits = None;
    // 整个扩增循环复用同一份预编译模型（样本×变换不再逐次构造）。
    let prepared = PreparedModel::new(model);

    for (s, source_pose) in samples.iter().zip(source_poses.iter()) {
        let mut sample_ik = ik_opts.clone();
        // 先用教点关节角当种子（Mimic 的构型连续性），IK 仍会枚举其余种子。
        sample_ik.extra_seeds = vec![s.j_deg];
        for (tf_idx, tf) in spec.transforms.iter().enumerate() {
            let variant_id = format!("AUG_{:04}_{:03}", s.frame, tf_idx);
            let delta = Pose::new(
                tf.delta.x, tf.delta.y, tf.delta.z, tf.delta.w, tf.delta.p, tf.delta.r,
            );
            if !tf.delta.x.is_finite()
                || !tf.delta.y.is_finite()
                || !tf.delta.z.is_finite()
                || !tf.delta.w.is_finite()
                || !tf.delta.p.is_finite()
                || !tf.delta.r.is_finite()
            {
                return Err(format!("transform '{}' has non-finite numbers", tf.id));
            }
            let target_pose = apply_delta(spec.frame, &spec.user_frame, source_pose, &delta);
            let target_mat = target_pose.to_mat4();
            let accept = |sol: &IkSolution| {
                candidate_rejection(model, &sol.joints, opts, self_collision).is_none()
            };
            let solved = solve_early_with_prepared(
                model as &dyn KinematicModel,
                &prepared,
                &target_pose,
                &sample_ik,
                1,
                &accept,
            );
            match solved {
                Err(IkError::Kinematics(msg)) => {
                    return Err(format!(
                        "sample '{}' transform '{}' FK/IK model failure: {msg}",
                        s.id, tf.id
                    ));
                }
                Err(e) => {
                    rejections.push(RejectedVariant {
                        variant_id,
                        source_id: s.id.clone(),
                        source_frame: s.frame,
                        source_line: s.line,
                        transform_id: tf.id.clone(),
                        criterion: Criterion::Reachability,
                        detail: e.to_string(),
                        target_pose,
                        candidate_joints: None,
                    });
                }
                Ok(solutions) => {
                    let accepted: Vec<&IkSolution> = solutions
                        .iter()
                        .filter(|sol| {
                            candidate_rejection(model, &sol.joints, opts, self_collision).is_none()
                        })
                        .collect();
                    if accepted.is_empty() {
                        // 没有候选通过全部判据：选「走得最深」的失败原因（同深度取残差小的）。
                        let mut best: Option<(Criterion, String, [f64; 6])> = None;
                        for sol in &solutions {
                            let Some((crit, detail)) =
                                candidate_rejection(model, &sol.joints, opts, self_collision)
                            else {
                                continue;
                            };
                            let replace = match &best {
                                None => true,
                                Some((bc, _, _)) => crit.stage_rank() > bc.stage_rank(),
                            };
                            if replace {
                                best = Some((crit, detail, sol.joints));
                            }
                        }
                        let (criterion, detail, joints) = best.unwrap_or((
                            Criterion::Reachability,
                            "no candidate solution passed filters".to_string(),
                            [0.0; 6],
                        ));
                        rejections.push(RejectedVariant {
                            variant_id,
                            source_id: s.id.clone(),
                            source_frame: s.frame,
                            source_line: s.line,
                            transform_id: tf.id.clone(),
                            criterion,
                            detail,
                            target_pose,
                            candidate_joints: Some(joints),
                        });
                        continue;
                    }
                    // 多解时选离教点关节角最近的（构型连续性），并列按残差/关节字典序。
                    let picked = accepted
                        .iter()
                        .min_by(|a, b| {
                            joint_distance_deg(&a.joints, &s.j_deg)
                                .partial_cmp(&joint_distance_deg(&b.joints, &s.j_deg))
                                .unwrap_or(std::cmp::Ordering::Equal)
                                .then(
                                    a.pos_err_mm
                                        .partial_cmp(&b.pos_err_mm)
                                        .unwrap_or(std::cmp::Ordering::Equal),
                                )
                                .then(
                                    a.ori_err_deg
                                        .partial_cmp(&b.ori_err_deg)
                                        .unwrap_or(std::cmp::Ordering::Equal),
                                )
                                .then_with(|| {
                                    a.joints
                                        .iter()
                                        .zip(b.joints.iter())
                                        .find_map(|(x, y)| x.partial_cmp(y))
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                })
                        })
                        .copied()
                        .expect("accepted is non-empty");
                    let joints = picked.joints;
                    let fk = match fk::forward(model, &joints) {
                        Ok(c) => c,
                        Err(e) => {
                            return Err(format!("variant {variant_id}: FK failed after IK: {e}"));
                        }
                    };
                    let feedback_pose = Pose::from_mat4(&fk.tcp);
                    let target_canonical = Pose::from_mat4(&target_mat);
                    let pos_err_mm = pose_distance_mm(&feedback_pose, &target_canonical);
                    let ori_err_deg = pose::rotation_angle_deg_mat(&fk.tcp, &target_mat);
                    if pos_err_mm > opts.position_tolerance_mm
                        || ori_err_deg > opts.orientation_tolerance_deg
                    {
                        rejections.push(RejectedVariant {
                            variant_id,
                            source_id: s.id.clone(),
                            source_frame: s.frame,
                            source_line: s.line,
                            transform_id: tf.id.clone(),
                            criterion: Criterion::Reachability,
                            detail: format!(
                                "FK 回读超过 {:.3}mm/{:.3}° 门：实测 {:.4}mm/{:.4}°",
                                opts.position_tolerance_mm,
                                opts.orientation_tolerance_deg,
                                pos_err_mm,
                                ori_err_deg
                            ),
                            target_pose,
                            candidate_joints: Some(joints),
                        });
                        continue;
                    }
                    let cfg = opts
                        .convention
                        .derive_with_model(&joints, Some(model as &dyn KinematicModel))
                        .to_string();
                    variants.push(AcceptedVariant {
                        id: variant_id,
                        source_id: s.id.clone(),
                        source_frame: s.frame,
                        transform_id: tf.id.clone(),
                        j_deg: joints,
                        target_pose,
                        xyzwpr_f2: feedback_pose,
                        cfg,
                        pos_err_mm,
                        ori_err_deg,
                    });
                }
            }
        }
    }

    let accepted_poses: Vec<Pose> = variants.iter().map(|v| v.xyzwpr_f2).collect();
    let coverage = build_coverage(samples, &source_poses, &variants, &accepted_poses)?;
    Ok(AugmentResult {
        variants,
        rejections,
        coverage,
        attempted,
    })
}

fn pose_array(p: Pose) -> [f64; 6] {
    [p.x, p.y, p.z, p.w, p.p, p.r]
}

fn pose_json(p: Pose) -> [f64; 6] {
    pose_array(p)
}

fn fixed_edges(lo: f64, hi: f64, bins: usize) -> Vec<f64> {
    // bins==0 时 `i as f64 / bins as f64` 是 0/0=NaN，会造出 `[NaN]`；明确返回空（无桶即无边）。
    if bins == 0 {
        return Vec::new();
    }
    (0..=bins)
        .map(|i| lo + (hi - lo) * (i as f64 / bins as f64))
        .collect()
}

fn bin_counts(values: &[f64], edges: &[f64]) -> Vec<usize> {
    // 边少于 2 条（空 / 单元素）没有可用桶：直接返回空，避免 `len()-1` 下溢与 `edges[0]/edges[bins]` 越界。
    if edges.len() < 2 {
        return Vec::new();
    }
    let bins = (edges.len() - 1).max(1);
    let mut out = vec![0usize; bins];
    let lo = edges[0];
    let hi = edges[bins];
    for &v in values {
        if !v.is_finite() {
            continue;
        }
        let v = v.clamp(lo, hi);
        let mut idx = 0usize;
        // edges 升序；落在最后一个边界（含）归最后一桶。
        if v >= hi {
            idx = bins - 1;
        } else {
            while idx + 1 < bins && v >= edges[idx + 1] {
                idx += 1;
            }
        }
        out[idx] += 1;
    }
    out
}

fn axis_coverage(
    axis: &str,
    edges: Vec<f64>,
    before_vals: &[f64],
    added_vals: &[f64],
) -> AxisCoverage {
    let before = bin_counts(before_vals, &edges);
    let added = bin_counts(added_vals, &edges);
    let after = before
        .iter()
        .zip(added.iter())
        .map(|(a, b)| a + b)
        .collect();
    AxisCoverage {
        axis: axis.to_string(),
        edges,
        before,
        added,
        after,
    }
}

fn adaptive_edges(before_vals: &[f64], added_vals: &[f64], bins: usize) -> Vec<f64> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for &v in before_vals.iter().chain(added_vals.iter()) {
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        lo = -1.0;
        hi = 1.0;
    }
    if (hi - lo).abs() < 1e-9 {
        // 全部重合：给 ±0.5 的窄窗，避免除零。
        lo -= 0.5;
        hi += 0.5;
    }
    fixed_edges(lo, hi, bins)
}

fn build_coverage(
    samples: &[KinCalibSample],
    source_poses: &[Pose],
    variants: &[AcceptedVariant],
    accepted_poses: &[Pose],
) -> Result<CoverageReport, String> {
    if source_poses.len() != samples.len() || accepted_poses.len() != variants.len() {
        return Err("internal coverage length mismatch".to_string());
    }
    // 关节空间：固定 [-180,180] 12 桶，归一化到 (-180,180]。
    let joint_edges = fixed_edges(-180.0, 180.0, 12);
    let mut joint = Vec::with_capacity(6);
    for axis in 0..6 {
        let before_vals: Vec<f64> = samples
            .iter()
            .map(|s| crate::normalize_deg(s.j_deg[axis]))
            .collect();
        let added_vals: Vec<f64> = variants
            .iter()
            .map(|v| crate::normalize_deg(v.j_deg[axis]))
            .collect();
        joint.push(axis_coverage(
            &format!("J{}", axis + 1),
            joint_edges.clone(),
            &before_vals,
            &added_vals,
        ));
    }
    // TCP 位置：自适应 10 桶（边沿写进报告 ⇒ 可复现）。
    let before_pos: [Vec<f64>; 3] = [
        source_poses.iter().map(|p| p.x).collect(),
        source_poses.iter().map(|p| p.y).collect(),
        source_poses.iter().map(|p| p.z).collect(),
    ];
    let added_pos: [Vec<f64>; 3] = [
        accepted_poses.iter().map(|p| p.x).collect(),
        accepted_poses.iter().map(|p| p.y).collect(),
        accepted_poses.iter().map(|p| p.z).collect(),
    ];
    let mut pos = Vec::with_capacity(3);
    for (i, name) in ["X", "Y", "Z"].iter().enumerate() {
        let edges = adaptive_edges(&before_pos[i], &added_pos[i], 10);
        pos.push(axis_coverage(name, edges, &before_pos[i], &added_pos[i]));
    }
    // TCP 姿态：固定 [-180,180] 12 桶（规范 WPR）。
    let ori_edges = fixed_edges(-180.0, 180.0, 12);
    let mut ori = Vec::with_capacity(3);
    let comp = |p: &Pose| -> [f64; 3] {
        let c = pose::canonical_wpr(p);
        [
            crate::normalize_deg(c.w),
            crate::normalize_deg(c.p),
            crate::normalize_deg(c.r),
        ]
    };
    let before_ori: Vec<[f64; 3]> = source_poses.iter().map(comp).collect();
    let added_ori: Vec<[f64; 3]> = accepted_poses.iter().map(comp).collect();
    for (i, name) in ["W", "P", "R"].iter().enumerate() {
        let b: Vec<f64> = before_ori.iter().map(|a| a[i]).collect();
        let a: Vec<f64> = added_ori.iter().map(|x| x[i]).collect();
        ori.push(axis_coverage(name, ori_edges.clone(), &b, &a));
    }
    Ok(CoverageReport {
        samples_before: samples.len(),
        samples_added: variants.len(),
        samples_after: samples.len() + variants.len(),
        joint_deg: joint,
        tcp_position_mm: pos,
        tcp_orientation_deg: ori,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::CouplingLimit;

    fn synth6() -> RobotModel {
        crate::model::parse_robot_def(include_str!("../../../tests/fixtures/synth6-3d.def"))
            .expect("synth6 fixture")
    }

    fn samples() -> Vec<KinCalibSample> {
        vec![
            KinCalibSample {
                id: "A".into(),
                frame: 0,
                line: 1,
                j_deg: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                xyzwpr_f2: None,
                cfg: None,
            },
            KinCalibSample {
                id: "B".into(),
                frame: 1,
                line: 2,
                j_deg: [0.0, 20.0, 20.0, 0.0, 10.0, 0.0],
                xyzwpr_f2: None,
                cfg: None,
            },
        ]
    }

    fn spec(frame: TransformFrame, deltas: Vec<(&str, Pose)>) -> TransformSpec {
        TransformSpec {
            frame,
            user_frame: Pose::ZERO,
            transforms: deltas
                .into_iter()
                .map(|(id, delta)| TransformItem {
                    id: id.to_string(),
                    delta,
                })
                .collect(),
        }
    }

    #[test]
    fn transforms_apply_in_base_user_and_tool_frames() {
        let base = Pose::new(100.0, 0.0, 50.0, 0.0, 0.0, 0.0);
        let shift_x = Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        // base：直接 +X
        let b = apply_delta(TransformFrame::Base, &Pose::ZERO, &base, &shift_x);
        assert!((b.x - 110.0).abs() < 1e-9 && b.y.abs() < 1e-9, "{b:?}");

        // tool：base 姿态绕 Z 转 90° ⇒ 工具系 +X 落到基座 +Y
        let rotated = Pose::new(100.0, 0.0, 50.0, 0.0, 0.0, 90.0);
        let t = apply_delta(TransformFrame::Tool, &Pose::ZERO, &rotated, &shift_x);
        assert!((t.x - 100.0).abs() < 1e-9, "{t:?}");
        assert!((t.y - 10.0).abs() < 1e-9, "{t:?}");

        // user：UF 绕 Z 转 90° ⇒ 用户系 +X 也落在基座 +Y（带 UF 平移）
        let uf = Pose::new(200.0, 0.0, 50.0, 0.0, 0.0, 90.0);
        let u = apply_delta(TransformFrame::User, &uf, &base, &shift_x);
        assert!((u.x - 100.0).abs() < 1e-9, "{u:?}");
        assert!((u.y - 10.0).abs() < 1e-9, "{u:?}");
    }

    #[test]
    fn transform_spec_json_parses_and_rejects_bad_shapes() {
        let ok = TransformSpec::from_json(
            r#"{
              "frame": "user",
              "user_frame": [100, 0, 0, 0, 0, 90],
              "transforms": [
                {"id": "a", "translate": [10, 0, 0]},
                {"id": "b", "rotate_wpr_deg": [0, 0, 5]}
              ]
            }"#,
        )
        .expect("valid spec");
        assert_eq!(ok.frame, TransformFrame::User);
        assert_eq!(ok.transforms.len(), 2);
        assert_eq!(ok.transforms[0].delta.x, 10.0);
        assert_eq!(ok.transforms[1].delta.r, 5.0);

        assert!(TransformSpec::from_json(r#"{"frame":"nope","transforms":[{}]}"#).is_err());
        assert!(TransformSpec::from_json(r#"{"transforms":[]}"#).is_err());
        assert!(
            TransformSpec::from_json(r#"{"transforms":[{"id":"a","translate":[1,2]} ]}"#).is_err()
        );
        assert!(TransformSpec::from_json(r#"{"transforms":[{"id":"a"},{"id":"a"}]}"#).is_err());
    }

    #[test]
    fn parses_kin_calib_jsonl_with_frames_and_target_fallback() {
        let text = "\n{\"id\":\"S0\",\"j_deg\":[0,0,0,0,0,0],\"cfg\":\"N D B, 0, 0, 0\"}\n\n{\"target_j_deg\":[1,2,3,4,5,6],\"xyzwpr_f2\":[1,2,3,4,5,6]}\n";
        let got = parse_kin_calib_jsonl(text).expect("parse");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].frame, 0);
        assert_eq!(got[0].line, 2);
        assert_eq!(got[1].id, "line4");
        assert_eq!(got[1].frame, 1);
        assert_eq!(got[1].line, 4);
        assert_eq!(got[1].j_deg, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert!(parse_kin_calib_jsonl("{\"id\":\"x\"}").is_err());
        assert!(parse_kin_calib_jsonl("{\"j_deg\":[1,2,3]}").is_err());
    }

    #[test]
    fn parses_golden_samples_rows_and_expands_frames() {
        let text = concat!(
            "\n",
            r#"{"schema_version":"rgx-golden/v0.1","program":"TRAJ_A","robot_model":"SYNTH 6AX","samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,0]},{"t_ms":100,"j_deg":[10,20,20,0,10,0]}]}"#,
            "\n\n",
            r#"{"id":"EXPLICIT","program":"IGNORED","samples":[{"t_ms":0,"j_deg":[1,2,3,4,5,6]}]}"#,
            "\n",
            r#"{"samples":[{"t_ms":5,"j_deg":[0,0,0,0,0,0]}]}"#,
            "\n",
        );
        let got = parse_kin_calib_jsonl(text).expect("golden samples parse");
        assert_eq!(got.len(), 4);
        assert_eq!(got[0].id, "TRAJ_A");
        assert_eq!(got[0].frame, 0);
        assert_eq!(got[0].line, 2);
        assert_eq!(got[0].j_deg, [0.0; 6]);
        assert_eq!(got[1].id, "TRAJ_A");
        assert_eq!(got[1].frame, 1);
        assert_eq!(got[1].line, 2);
        assert_eq!(got[1].j_deg, [10.0, 20.0, 20.0, 0.0, 10.0, 0.0]);
        assert_eq!(got[2].id, "EXPLICIT");
        assert_eq!(got[2].frame, 2);
        assert_eq!(got[2].line, 4);
        assert_eq!(got[3].id, "line5");
        assert_eq!(got[3].frame, 3);
        assert_eq!(got[3].line, 5);
    }

    #[test]
    fn golden_samples_row_rejects_malformed_contract() {
        let cases: &[(&str, &[&str])] = &[
            (r#"{"samples":{}}"#, &["line 1", "samples must be an array"]),
            (r#"{"samples":[]}"#, &["line 1", "samples is empty"]),
            (
                r#"{"samples":[1]}"#,
                &["line 1", "samples[0]", "must be an object"],
            ),
            (
                r#"{"samples":[{"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms is required"],
            ),
            (
                r#"{"samples":[{"t_ms":"0","j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms", "non-negative integer (u64)"],
            ),
            (
                r#"{"samples":[{"t_ms":-1,"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms", "non-negative integer (u64)"],
            ),
            (
                r#"{"samples":[{"t_ms":0.5,"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms", "non-negative integer (u64)"],
            ),
            (
                r#"{"samples":[{"t_ms":100.0,"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms", "non-negative integer (u64)"],
            ),
            (
                r#"{"samples":[{"t_ms":1e3,"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "samples[0].t_ms", "non-negative integer (u64)"],
            ),
            (
                r#"{"samples":[{"t_ms":0}]}"#,
                &["line 1", "samples[0]", "needs j_deg"],
            ),
            (
                r#"{"samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,0]},{"t_ms":0,"j_deg":[1,2,3,4,5,6]}]}"#,
                &["line 1", "samples[1].t_ms", "strictly increasing"],
            ),
            (
                r#"{"samples":[{"t_ms":10,"j_deg":[0,0,0,0,0,0]},{"t_ms":5,"j_deg":[1,2,3,4,5,6]}]}"#,
                &["line 1", "samples[1].t_ms", "strictly increasing"],
            ),
            (
                r#"{"program":123,"samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,0]}]}"#,
                &["line 1", "program must be a string"],
            ),
            (
                r#"{"samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,"x"]}]}"#,
                &["line 1", "samples[0].j_deg[5]", "must be a number"],
            ),
        ];
        for (text, needles) in cases {
            let err = parse_kin_calib_jsonl(text)
                .expect_err(&format!("malformed golden row must fail: {text}"));
            for needle in *needles {
                assert!(err.contains(needle), "err={err:?} missing {needle:?}");
            }
        }
    }

    #[test]
    fn golden_samples_u64_t_ms_preserve_precision_and_strict_order() {
        // 2^53 以上相邻 u64：旧 as_f64 会塌缩成相等被误判非递增；严格 u64 必须接受。
        let text = concat!(
            r#"{"program":"BIG","samples":[{"t_ms":9007199254740992,"j_deg":[0,0,0,0,0,0]},"#,
            r#"{"t_ms":9007199254740993,"j_deg":[1,2,3,4,5,6]}]}"#,
            "\n"
        );
        let got = parse_kin_calib_jsonl(text).expect("相邻大 u64 t_ms 必须可解析且严格递增");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].frame, 0);
        assert_eq!(got[1].frame, 1);
        assert_eq!(got[0].id, "BIG");

        // 反向顺序仍拒绝（严格递增是 u64 比较，不因精度丢失放行）。
        let rev = text
            .replace("9007199254740992", "TEMP")
            .replace("9007199254740993", "9007199254740992")
            .replace("TEMP", "9007199254740993");
        let err = parse_kin_calib_jsonl(&rev).expect_err("大 u64 逆序必须拒绝");
        assert!(err.contains("strictly increasing"), "{err}");
    }

    #[test]
    fn augments_identity_and_small_shift_with_offline_verification() {
        let model = synth6();
        let samples = samples();
        let spec = spec(
            TransformFrame::Base,
            vec![
                ("identity", Pose::ZERO),
                ("dx10", Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
            ],
        );
        let opts = AugmentOptions {
            limits: Some([[-180.0, 180.0]; 6]),
            ..AugmentOptions::default()
        };
        let res = augment(&model, &samples, &spec, &opts, None).expect("augment");
        assert_eq!(res.attempted, 4);
        assert_eq!(res.accepted(), 4, "rejections: {:?}", res.rejections);
        for v in &res.variants {
            assert!(v.pos_err_mm <= GATE_POS_MM, "{v:?}");
            assert!(v.ori_err_deg <= GATE_ORI_DEG, "{v:?}");
            let row = v.to_json(true);
            assert_eq!(row["j_deg"].as_array().map(|a| a.len()), Some(6));
            assert_eq!(row["cfg"].as_str().map(|s| s.contains(',')), Some(true));
            assert_eq!(row["pending_real_readback"], true);
        }
        // 覆盖分布：after = before + added，桶计数守恒。
        let cov = &res.coverage;
        assert_eq!(cov.samples_before, 2);
        assert_eq!(cov.samples_added, 4);
        assert_eq!(cov.samples_after, 6);
        for ax in cov
            .joint_deg
            .iter()
            .chain(cov.tcp_position_mm.iter())
            .chain(cov.tcp_orientation_deg.iter())
        {
            assert_eq!(ax.before.iter().sum::<usize>(), 2, "{}", ax.axis);
            assert_eq!(ax.added.iter().sum::<usize>(), 4, "{}", ax.axis);
            assert_eq!(ax.after.iter().sum::<usize>(), 6, "{}", ax.axis);
        }
    }

    #[test]
    fn rejections_are_classified_by_criterion_with_frame_and_transform() {
        let model = synth6();
        let samples = samples();
        // 1) 不可达：极大的平移
        let far = spec(
            TransformFrame::Base,
            vec![("far", Pose::new(100_000.0, 0.0, 0.0, 0.0, 0.0, 0.0))],
        );
        let mut opts = AugmentOptions {
            limits: Some([[-180.0, 180.0]; 6]),
            max_seeds: Some(4),
            ..AugmentOptions::default()
        };
        let r = augment(&model, &samples, &far, &opts, None).expect("augment far");
        assert_eq!(r.accepted(), 0);
        assert_eq!(r.rejected(), 2);
        for rej in &r.rejections {
            assert_eq!(rej.criterion, Criterion::Reachability, "{rej:?}");
            assert_eq!(rej.transform_id, "far");
            assert!(rej.detail.contains("no seed") || rej.detail.contains("residual"));
        }
        assert_eq!(r.rejections[0].source_frame, 0);
        assert_eq!(r.rejections[1].source_frame, 1);

        // 2) 耦合包络：窗口整体设到不可能区间
        let identity = spec(TransformFrame::Base, vec![("id", Pose::ZERO)]);
        opts.couplings = vec![CouplingLimit {
            coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            min: Some(1000.0),
            max: Some(1001.0),
            source: "synthetic impossible window".into(),
        }];
        let r = augment(&model, &samples, &identity, &opts, None).expect("augment coupling");
        assert_eq!(r.accepted(), 0);
        assert!(
            r.rejections
                .iter()
                .all(|x| { x.criterion == Criterion::Coupling && x.detail.contains("J2+J3") })
        );

        // 3) 单轴限位：J1 只允许 0 附近，sample B 的 J1=... 等原姿态全在界外时
        let lim_opts = AugmentOptions {
            limits: Some([[0.0, 0.001]; 6]),
            max_seeds: Some(8),
            ..AugmentOptions::default()
        };
        let r = augment(&model, &samples, &identity, &lim_opts, None).expect("augment limits");
        // sample A 零位在限位内会被接受；至少 sample B 的等价位姿必有超限位被拒。
        assert!(r.rejected_by(Criterion::JointLimits) >= 1, "{r:?}");

        // 4) 自碰：可达/限位/耦合全过，但闭包说撞
        let c_opts = AugmentOptions {
            limits: Some([[-180.0, 180.0]; 6]),
            max_seeds: Some(8),
            ..AugmentOptions::default()
        };
        let hit = |_: &[f64; 6]| Some("link 1 ↔ 5: Surface(12) @ sample 0".to_string());
        let r = augment(&model, &samples, &identity, &c_opts, Some(&hit)).expect("augment hit");
        assert_eq!(r.accepted(), 0);
        assert_eq!(r.rejected_by(Criterion::SelfCollision), 2);
        assert!(r.rejections.iter().all(|x| x.detail.contains("link 1 ↔ 5")));
    }

    struct SeedRng(u64);

    impl SeedRng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            let u = (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
            lo + (hi - lo) * u
        }
    }

    fn seed_inputs() -> (
        RobotModel,
        Vec<KinCalibSample>,
        TransformSpec,
        AugmentOptions,
    ) {
        let model = synth6();
        let mut rng = SeedRng(0x2027_0102_0008_0001);
        let mut samples = vec![KinCalibSample {
            id: "SEED_ZERO".into(),
            frame: 0,
            line: 1,
            j_deg: [0.0; 6],
            xyzwpr_f2: None,
            cfg: None,
        }];
        for i in 1..6usize {
            let mut j = [0.0f64; 6];
            for (k, v) in j.iter_mut().enumerate() {
                // J2+J3 有正有负，便于覆盖 coupling 拒绝；其余轴也在合成模型可达区。
                *v = if k == 1 || k == 2 {
                    rng.range(-22.0, 22.0)
                } else {
                    rng.range(-30.0, 30.0)
                };
            }
            samples.push(KinCalibSample {
                id: format!("SEED_{i:02}"),
                frame: i,
                line: i + 1,
                j_deg: j,
                xyzwpr_f2: None,
                cfg: None,
            });
        }
        let spec = spec(
            TransformFrame::Base,
            vec![
                ("identity", Pose::ZERO),
                ("dx10", Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
                ("dy5", Pose::new(0.0, 5.0, 0.0, 0.0, 0.0, 0.0)),
                ("dz_m5", Pose::new(0.0, 0.0, -5.0, 0.0, 0.0, 0.0)),
                ("yaw10", Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 10.0)),
                ("far", Pose::new(100_000.0, 0.0, 0.0, 0.0, 0.0, 0.0)),
            ],
        );
        let opts = AugmentOptions {
            limits: Some([[-60.0, 60.0]; 6]),
            couplings: vec![CouplingLimit {
                coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
                min: Some(-15.0),
                max: Some(15.0),
                source: "fixed-seed synthetic coupling".into(),
            }],
            acceptance: Some(AcceptanceSurface {
                min_j2_plus_j3: Some(-120.0),
                max_wrist_x_mm: Some(5000.0),
                source: "fixed-seed synthetic acceptance".into(),
            }),
            max_seeds: Some(8),
            ..AugmentOptions::default()
        };
        (model, samples, spec, opts)
    }

    fn seed_collision(joints: &[f64; 6]) -> Option<String> {
        if joints[4].abs() > 30.0 {
            Some("fixed-seed synthetic self collision".to_string())
        } else {
            None
        }
    }

    fn pose_close(a: &Pose, b: &Pose, pos_tol: f64, ori_tol: f64) -> bool {
        pose_distance_mm(a, b) <= pos_tol
            && pose::rotation_angle_deg_mat(&a.to_mat4(), &b.to_mat4()) <= ori_tol
    }

    fn finite_pose(p: &Pose) -> bool {
        [p.x, p.y, p.z, p.w, p.p, p.r].iter().all(|v| v.is_finite())
    }

    /// 契约复核（测试专用；与生产实现独立重算/复核）：
    /// - accepted：逐条 FK 回读门 + target 重算 + 限位/耦合/接受面/自碰 + IK 可达+过滤复核 + JSON 诚实标记；
    /// - rejected：结构化字段（criterion/frame/variant_id/source_line/transform/detail）+ 判据自洽；
    /// - 分区：accepted/rejected 的 variant_id 恰好覆盖 attempted 且不重叠/不缺失。
    fn verify_augment_contract(
        model: &RobotModel,
        samples: &[KinCalibSample],
        spec: &TransformSpec,
        opts: &AugmentOptions,
        collision: Option<&SelfCollisionFn<'_>>,
        res: &AugmentResult,
    ) -> Result<(), String> {
        use crate::ik::solve_with_prepared;
        let expected_attempted = samples.len() * spec.transforms.len();
        if res.attempted != expected_attempted {
            return Err(format!(
                "attempted={} 与 samples({})×transforms({})={} 不符",
                res.attempted,
                samples.len(),
                spec.transforms.len(),
                expected_attempted
            ));
        }
        if res.accepted() + res.rejected() != res.attempted {
            return Err(format!(
                "accepted({})+rejected({}) != attempted({})",
                res.accepted(),
                res.rejected(),
                res.attempted
            ));
        }
        if res.coverage.samples_before != samples.len()
            || res.coverage.samples_added != res.accepted()
            || res.coverage.samples_after != samples.len() + res.accepted()
        {
            return Err("coverage 计数与 accepted/samples 不符".to_string());
        }
        for ax in res
            .coverage
            .joint_deg
            .iter()
            .chain(res.coverage.tcp_position_mm.iter())
            .chain(res.coverage.tcp_orientation_deg.iter())
        {
            if ax.before.iter().sum::<usize>() != samples.len()
                || ax.added.iter().sum::<usize>() != res.accepted()
                || ax.after.iter().sum::<usize>() != samples.len() + res.accepted()
            {
                return Err(format!("coverage 桶守恒失败：{}", ax.axis));
            }
        }

        let mut expected_ids = std::collections::BTreeSet::new();
        for s in samples {
            for tf_idx in 0..spec.transforms.len() {
                expected_ids.insert(format!("AUG_{:04}_{:03}", s.frame, tf_idx));
            }
        }
        let mut seen_ids = std::collections::BTreeSet::new();
        let prepared = PreparedModel::new(model);

        for v in &res.variants {
            if !seen_ids.insert(v.id.clone()) {
                return Err(format!("accepted variant_id 重复：{}", v.id));
            }
            if !expected_ids.contains(&v.id) {
                return Err(format!("accepted variant_id 不在期望集合：{}", v.id));
            }
            let Some(s) = samples.iter().find(|s| s.frame == v.source_frame) else {
                return Err(format!(
                    "accepted {} source_frame={} 越界",
                    v.id, v.source_frame
                ));
            };
            let Some(tf_idx) = spec.transforms.iter().position(|t| t.id == v.transform_id) else {
                return Err(format!(
                    "accepted {} transform_id 未知：{}",
                    v.id, v.transform_id
                ));
            };
            let want_id = format!("AUG_{:04}_{:03}", s.frame, tf_idx);
            if v.id != want_id {
                return Err(format!("accepted variant_id={} 期望 {}", v.id, want_id));
            }
            if v.source_id != s.id {
                return Err(format!(
                    "accepted {} source_id={} 与样本 {} 不符",
                    v.id, v.source_id, s.id
                ));
            }
            if !v.j_deg.iter().all(|x| x.is_finite())
                || !finite_pose(&v.target_pose)
                || !finite_pose(&v.xyzwpr_f2)
                || !v.pos_err_mm.is_finite()
                || !v.ori_err_deg.is_finite()
                || v.pos_err_mm < 0.0
                || v.ori_err_deg < 0.0
            {
                return Err(format!("accepted {} 含非有限变量/数值", v.id));
            }
            if v.pos_err_mm > opts.position_tolerance_mm + 1e-9
                || v.ori_err_deg > opts.orientation_tolerance_deg + 1e-9
            {
                return Err(format!(
                    "accepted {} 超离线 FK 回读门 {:.4}mm/{:.4}°",
                    v.id, v.pos_err_mm, v.ori_err_deg
                ));
            }
            if let Some(detail) = candidate_rejection(model, &v.j_deg, opts, collision) {
                return Err(format!(
                    "accepted {} 未过过滤复核（{:?}: {}）",
                    v.id, detail.0, detail.1
                ));
            }
            let chain = fk::forward(model, &v.j_deg)
                .map_err(|e| format!("accepted {} FK 失败: {e}", v.id))?;
            let fk_pose = Pose::from_mat4(&chain.tcp);
            if !pose_close(&fk_pose, &v.xyzwpr_f2, 1e-9, 1e-9) {
                return Err(format!("accepted {} xyzwpr_f2 与 FK 回读不一致", v.id));
            }
            let source_pose = fk::forward(model, &s.j_deg)
                .map_err(|e| format!("sample {} FK 失败: {e}", s.id))?
                .tcp_pose();
            let tf = &spec.transforms[tf_idx];
            let expected_target =
                apply_delta(spec.frame, &spec.user_frame, &source_pose, &tf.delta);
            if !pose_close(&expected_target, &v.target_pose, 1e-9, 1e-9) {
                return Err(format!("accepted {} target_pose 与变换族重算不一致", v.id));
            }
            let re_pos = pose_distance_mm(&fk_pose, &v.target_pose);
            let re_ori = pose::rotation_angle_deg_mat(&chain.tcp, &v.target_pose.to_mat4());
            if (re_pos - v.pos_err_mm).abs() > 1e-6 || (re_ori - v.ori_err_deg).abs() > 1e-6 {
                return Err(format!(
                    "accepted {} 回读误差字段与重算不符（{:?}/{:?}）",
                    v.id, re_pos, re_ori
                ));
            }
            if re_pos > opts.position_tolerance_mm + 1e-9
                || re_ori > opts.orientation_tolerance_deg + 1e-9
            {
                return Err(format!("accepted {} 重算 FK 回读超门", v.id));
            }
            let mut ik_opts = IkOptions::default();
            if let Some(n) = opts.max_seeds {
                ik_opts.max_seeds = n.max(1);
            }
            ik_opts.extra_seeds = vec![s.j_deg];
            ik_opts.limits = None;
            let solutions = solve_with_prepared(model, &prepared, &v.target_pose, &ik_opts)
                .map_err(|e| format!("accepted {} 可达复核 IK 失败: {e}", v.id))?;
            if !solutions
                .iter()
                .any(|sol| candidate_rejection(model, &sol.joints, opts, collision).is_none())
            {
                return Err(format!("accepted {} IK 解全部未过过滤复核", v.id));
            }
            let want_cfg = opts
                .convention
                .derive_with_model(&v.j_deg, Some(model as &dyn KinematicModel))
                .to_string();
            if want_cfg != v.cfg {
                return Err(format!("accepted {} cfg 与 convention 重算不符", v.id));
            }
            let row = v.to_json(opts.convention.synthetic);
            if row["arrived"] != true
                || row["pending_real_readback"] != true
                || row["verification"] != "offline_fk_ik_roundtrip"
                || row["id"] != v.id
                || row.get("criterion").is_some()
            {
                return Err(format!("accepted {} JSON 契约/诚实标记不符：{row}", v.id));
            }
        }

        let allowed = [
            Criterion::Reachability,
            Criterion::JointLimits,
            Criterion::Coupling,
            Criterion::AcceptanceSurface,
            Criterion::SelfCollision,
        ];
        for r in &res.rejections {
            if r.variant_id.trim().is_empty() {
                return Err("rejected variant_id 为空".to_string());
            }
            if !seen_ids.insert(r.variant_id.clone()) {
                return Err(format!(
                    "rejected variant_id 与 accepted/其它 rejected 重复：{}",
                    r.variant_id
                ));
            }
            if !expected_ids.contains(&r.variant_id) {
                return Err(format!(
                    "rejected variant_id 不在期望集合：{}",
                    r.variant_id
                ));
            }
            let Some(s) = samples.iter().find(|s| s.frame == r.source_frame) else {
                return Err(format!(
                    "rejected {} frame={} 越界",
                    r.variant_id, r.source_frame
                ));
            };
            let Some(tf_idx) = spec.transforms.iter().position(|t| t.id == r.transform_id) else {
                return Err(format!("rejected {} transform_id 未知", r.variant_id));
            };
            let want_id = format!("AUG_{:04}_{:03}", s.frame, tf_idx);
            if r.variant_id != want_id {
                return Err(format!(
                    "rejected variant_id={} 期望 {}",
                    r.variant_id, want_id
                ));
            }
            if r.source_id != s.id || r.source_line != s.line {
                return Err(format!(
                    "rejected {} 源样本绑定不符（{}@{} vs {}@{}）",
                    r.variant_id, r.source_id, r.source_line, s.id, s.line
                ));
            }
            if !allowed.contains(&r.criterion) {
                return Err(format!("rejected {} 非法 criterion", r.variant_id));
            }
            if r.detail.trim().is_empty() {
                return Err(format!("rejected {} detail 为空", r.variant_id));
            }
            if !finite_pose(&r.target_pose)
                || r.candidate_joints
                    .is_some_and(|j| !j.iter().all(|x| x.is_finite()))
            {
                return Err(format!("rejected {} 含非有限目标/变量", r.variant_id));
            }
            match r.criterion {
                Criterion::Reachability => {
                    let mut ik_opts = IkOptions::default();
                    if let Some(n) = opts.max_seeds {
                        ik_opts.max_seeds = n.max(1);
                    }
                    ik_opts.extra_seeds = vec![s.j_deg];
                    ik_opts.limits = None;
                    if let Some(joints) = r.candidate_joints {
                        let chain = fk::forward(model, &joints)
                            .map_err(|e| format!("rejected {} 候选 FK 失败: {e}", r.variant_id))?;
                        let pos = pose_distance_mm(&Pose::from_mat4(&chain.tcp), &r.target_pose);
                        let ori =
                            pose::rotation_angle_deg_mat(&chain.tcp, &r.target_pose.to_mat4());
                        if pos <= opts.position_tolerance_mm + 1e-9
                            && ori <= opts.orientation_tolerance_deg + 1e-9
                        {
                            return Err(format!(
                                "rejected {} 判 reachability 但候选在回读门内",
                                r.variant_id
                            ));
                        }
                    } else if solve_with_prepared(model, &prepared, &r.target_pose, &ik_opts)
                        .is_ok()
                    {
                        return Err(format!(
                            "rejected {} 判 reachability 但 IK 可达复核成功",
                            r.variant_id
                        ));
                    }
                }
                other => {
                    let Some(joints) = r.candidate_joints else {
                        return Err(format!(
                            "rejected {} criterion={} 缺 candidate_joints",
                            r.variant_id,
                            other.as_str()
                        ));
                    };
                    match candidate_rejection(model, &joints, opts, collision) {
                        Some((crit, _)) if crit == other => {}
                        got => {
                            return Err(format!(
                                "rejected {} criterion={} 与候选复核不一致：{:?}",
                                r.variant_id,
                                other.as_str(),
                                got
                            ));
                        }
                    }
                }
            }
            let row = r.to_json();
            if row["variant_id"] != r.variant_id
                || row["frame"] != r.source_frame
                || row["source_line"] != r.source_line
                || row["transform_id"] != r.transform_id
                || row["criterion"] != r.criterion.as_str()
                || row["detail"].as_str().is_none_or(|d| d.trim().is_empty())
                || row["target_xyzwpr_f2"]
                    .as_array()
                    .is_none_or(|a| a.len() != 6)
            {
                return Err(format!(
                    "rejected {} JSON 结构化字段缺失/错配：{row}",
                    r.variant_id
                ));
            }
        }
        if seen_ids != expected_ids {
            let missing: Vec<_> = expected_ids.difference(&seen_ids).collect();
            let extra: Vec<_> = seen_ids.difference(&expected_ids).collect();
            return Err(format!(
                "accepted+rejected 未恰好覆盖 attempted：缺={missing:?} 多={extra:?}"
            ));
        }
        Ok(())
    }

    fn run_seed_augment() -> (
        RobotModel,
        Vec<KinCalibSample>,
        TransformSpec,
        AugmentOptions,
        AugmentResult,
    ) {
        let (model, samples, spec, opts) = seed_inputs();
        let collision: &SelfCollisionFn = &seed_collision;
        let res = augment(&model, &samples, &spec, &opts, Some(collision)).expect("seed augment");
        (model, samples, spec, opts, res)
    }

    #[test]
    fn fixed_seed_augment_property_rechecks_filters_and_is_deterministic() {
        let (model, samples, spec, opts, res1) = run_seed_augment();
        let collision: &SelfCollisionFn = &seed_collision;
        verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &res1)
            .expect("固定 seed 正控必须满足完整契约");
        assert!(
            res1.accepted() > 0,
            "固定 seed 需覆盖 accepted 路径：{res1:?}"
        );
        assert!(res1.rejected() > 0, "far 变换必须覆盖 rejected 路径");
        assert!(
            res1.rejected_by(Criterion::Reachability) >= samples.len(),
            "far 变换每个样本都应 rejected（reachability）：{res1:?}"
        );

        // 同输入重复运行：结果结构与 accepted_jsonl 逐字节一致。
        let (_, _, _, _, res2) = run_seed_augment();
        assert_eq!(res1, res2, "同 seed 重复运行结果必须完全一致");
        assert_eq!(
            res1.accepted_jsonl(opts.convention.synthetic),
            res2.accepted_jsonl(opts.convention.synthetic),
            "accepted JSONL 双跑必须逐字节一致"
        );
    }

    #[test]
    fn augment_contract_checker_fails_on_injected_accept_reject_and_nonfinite_faults() {
        let (model, samples, spec, opts, valid) = run_seed_augment();
        let collision: &SelfCollisionFn = &seed_collision;
        verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &valid)
            .expect("valid baseline");

        // 负控 1（非有限值）：accepted 变体关节注入 NaN。
        let mut bad = valid.clone();
        bad.variants[0].j_deg[0] = f64::NAN;
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("accepted 非有限关节必须红");
        assert!(err.contains("非有限"), "{err}");

        // 负控 2（坏变量/错当 accepted）：把 accepted 关节挪出单轴限位。
        let mut bad = valid.clone();
        bad.variants[0].j_deg[0] = opts.limits.unwrap()[0][1] + 30.0;
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("accepted 越限位必须红");
        assert!(err.contains("过滤复核"), "{err}");

        // 负控 3（错当 accepted）：把 accepted 变体交给「必撞」闭包 ⇒ 必须红。
        let always_hit: &SelfCollisionFn = &|_: &[f64; 6]| Some("injected collision".to_string());
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(always_hit), &valid)
            .expect_err("accepted 实际自碰必须红");
        assert!(err.contains("过滤复核"), "{err}");

        // 负控 4（错层/重复）：把同一 accepted 变体重复放入 accepted 层。
        let mut bad = valid.clone();
        let dup = bad.variants[0].clone();
        bad.variants.push(dup);
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("accepted 重复/错层必须红");
        assert!(err.contains("attempted") || err.contains("重复"), "{err}");

        // 负控 5（拒绝行缺字段/缺映射）：清空 variant_id / 越界 frame / 删掉一条拒绝。
        let mut bad = valid.clone();
        bad.rejections[0].variant_id.clear();
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("rejected 缺 variant_id 必须红");
        assert!(err.contains("variant_id"), "{err}");

        let mut bad = valid.clone();
        bad.rejections[0].source_frame = samples.len() + 7;
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("rejected frame 越界必须红");
        assert!(err.contains("frame"), "{err}");

        let mut bad = valid.clone();
        bad.rejections.remove(0);
        let err = verify_augment_contract(&model, &samples, &spec, &opts, Some(collision), &bad)
            .expect_err("删除拒绝行（缺映射/覆盖不全）必须红");
        assert!(
            err.contains("attempted") || err.contains("未恰好覆盖"),
            "{err}"
        );
    }

    #[test]
    fn bin_counts_handles_empty_and_single_edge_without_panic() {
        // 空边：无桶，返回空（曾因 `edges.len()-1` 下溢 panic）。
        assert!(bin_counts(&[1.0, 2.0], &[]).is_empty());
        // 单元素边：无可分桶，返回空（曾因 `edges[0]`/`bins-1` 越界/下溢 panic）。
        assert!(bin_counts(&[1.0, 2.0], &[0.0]).is_empty());
        // 空输入值 + 正常边：返回与桶数等长的全零计数（不 panic）。
        let edges = fixed_edges(0.0, 1.0, 4);
        let counts = bin_counts(&[], &edges);
        assert_eq!(counts.len(), 4);
        assert!(counts.iter().all(|&c| c == 0));
    }

    #[test]
    fn fixed_edges_zero_bins_is_empty_and_never_nan() {
        // count==0 明确返回空，不造出 `[NaN]`。
        let e = fixed_edges(-180.0, 180.0, 0);
        assert!(e.is_empty(), "{e:?}");
        // 既有常量调用（12/10）行为不变：边数 = bins+1，且均有限、升序。
        for bins in [12usize, 10] {
            let e = fixed_edges(-180.0, 180.0, bins);
            assert_eq!(e.len(), bins + 1);
            assert!(e.iter().all(|v| v.is_finite()), "{e:?}");
            assert!(e.windows(2).all(|w| w[0] <= w[1]), "{e:?}");
        }
    }
}
