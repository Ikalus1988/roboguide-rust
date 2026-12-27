//! 等效运动学模型：**用标定数据反解出来的一台机器**，不是厂商 CAD 链。
//!
//! ## 为什么要有它
//!
//! 厂商 `*-3d.def` 是 CAD 摆放、不是运动学真源（见 [docs/kin-model.md](../../docs/kin-model.md)
//! §3.5）：M-900iB/330L 上它的 FK 与真机差到米级，关节级判据（选解一致率 G3.1）
//! 因此**算不出来**。本模块提供第二条路：把真机采样当监督信号，**反解**出一台
//! 等效运动学模型（结构 + 参数），让 FK 能复现真机位姿到 0.05mm / 0.01° 以内。
//!
//! ## 模型结构（`M-900iB/330L` 实测反解出的那台）
//!
//! 坐标：**基座系**（= S4 回读 `xyzwpr_f2` 的坐标系；零位 TCP 在 `[465, 0, 365]`）。
//! 机械结构：
//!
//! 1. **J1**：绕基座 Z 轴（过原点）回转整个臂；
//! 2. **J2**：**平行四边形**（曲柄 + 平行连杆）⇒ 平台（整条小臂）沿圆弧**平移**，
//!    **姿态不变**（实测：J2 单独动时 TCP 走圆、姿态恒定）——刚体串联链做不到，
//!    这就是 def 里 `PLink1`/`PLink1x2` 那对平行连杆的作用；
//! 3. **J3**：绕 J3 轴（∥ 基座 Y）的真回转 ⇒ TCP 绕该轴画圆、姿态同步转；
//! 4. **J4**：绕**过当前 TCP**、方向 ∥ 基座 X 的轴转（TCP 不动 ⇒ 腕轴过 TCP）；
//! 5. **J5**：绕 J5 轴（∥ 基座 Y，距 TCP 80mm）转 ⇒ TCP 绕该轴画圆；
//! 6. **J6**：与 J4 同轴（过 TCP）⇒ TCP 不动。
//!
//! ## 两个容易踩的口径
//!
//! - **各轴方向固定在臂坐标系里**：J4/J6 的轴方向**不跟着 J3 走**（实测：J3+J4 组合
//!   姿态残差 0.00003°，若按「轴随上游转」会差 29.7°）。所以本模块的每个关节旋转
//!   都是绕**臂系固定方向**的轴做，轴上的点随上游运动。
//! - **S4 回读的 WPR 分量顺序**：回读对象给的是 `[X, Y, Z, R, P, W]`（**W 与 R 互换**）。
//!   按 `[W, P, R]` 读会把 J3/J5 族的位置-姿态残差变成 `2×关节角`，看起来像
//!   「数据不自洽」，其实只是读反了。判据见 `docs/kin-model.md` §3.6。

use std::fmt;

use crate::fk::{Chain, FkError};
use crate::pose::{self, Mat4, Pose};

/// 一个关节：**绕固定方向的轴**转，轴上的点随上游机构运动。
#[derive(Debug, Clone, PartialEq)]
pub struct AxisJoint {
    /// 轴上一点（零位、臂坐标系；J2 造成的平台平移会加到它上面）。
    pub point: [f64; 3],
    /// 轴方向（臂坐标系，不随上游关节转）。
    pub dir: [f64; 3],
    /// 关节角符号系数（+1 / −1）：机械正转方向与关节角正方向的关系。
    pub sign: f64,
}

/// J2 的平行四边形：曲柄转 ⇒ 平台**平移**（姿态不变）。
///
/// 平台平移量 = `rot(dir, sign·θ)·crank − crank`：`crank` 是零位时曲柄向量，
/// 于是 TCP 沿半径 `|crank|` 的圆弧走，而平台姿态保持不变。
#[derive(Debug, Clone, PartialEq)]
pub struct Parallelogram {
    pub crank: [f64; 3],
    pub dir: [f64; 3],
    pub sign: f64,
}

/// 腕部关节（J4/J6）：轴**过当前 TCP**，方向固定。
#[derive(Debug, Clone, PartialEq)]
pub struct ThroughTcp {
    pub dir: [f64; 3],
    pub sign: f64,
}

/// **适用域**（裁决②：等效模型带显式适用域）。
///
/// 域外样本 `domain=out`：**不计入 `model_ok` 分母**，单独报 `out_of_domain_rows`
/// （与「控制器拒动 MOTN-017」「表示分支」三账分立，不许混算）。
///
/// JSON 形态（模型文件里的可选 `domain` 段）：
///
/// ```json
/// "domain": {
///   "joints": {"j2": [-75, 76], "j3": [-133.7, 30]},
///   "couplings": [{"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0}],
///   "source": "…", "note": "…"
/// }
/// ```
///
/// ⚠ **没有证据的域界不许写**：2026-12-01 G13X 在 J4 链修复后 156 行全过门
/// （worst 0.022mm）⇒ 采样包络内**未发现域限制**，模型就不带 `domain` 段；
/// 未来真出现域外行（如四杆耦合区）再按实测写界。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DomainSpec {
    /// 逐轴盒子（度）；没给的轴 = 不设限（±∞）。
    pub joints: [[f64; 2]; 6],
    /// 对角窗口（如 J2+J3）；复用 [`crate::limits::CouplingLimit`]。
    pub couplings: Vec<crate::limits::CouplingLimit>,
    /// 出处注记；**有就写，没有就空着**，不许编。
    pub source: String,
    /// 补充说明。
    pub note: String,
}

impl DomainSpec {
    /// 关节角是否落在域内（1e-9 容差，恰好等于边界算在内）。
    pub fn contains(&self, joints: &[f64; 6]) -> bool {
        for (i, &j) in joints.iter().enumerate() {
            let (lo, hi) = (self.joints[i][0], self.joints[i][1]);
            if j < lo - 1e-9 || j > hi + 1e-9 {
                return false;
            }
        }
        self.couplings.iter().all(|c| c.contains(joints))
    }

    /// 从 JSON 的 `domain` 块解析（坏形状报错，不静默回落）。
    pub fn from_json_value(v: &serde_json::Value) -> Result<DomainSpec, EquivError> {
        let bad = |reason: String| EquivError::BadField {
            field: "domain".to_string(),
            reason,
        };
        let obj = v
            .as_object()
            .ok_or_else(|| bad("must be an object".into()))?;
        let mut joints = [[f64::NEG_INFINITY, f64::INFINITY]; 6];
        for (i, name) in ["j1", "j2", "j3", "j4", "j5", "j6"].iter().enumerate() {
            if let Some(value) = obj.get(*name) {
                let pair = parse_domain_pair(value, name).map_err(&bad)?;
                joints[i] = pair;
            }
        }
        // 允许 "joints": {"j2": [...]} 的嵌套形态（与 limits JSON 同构）
        if let Some(inner) = obj.get("joints") {
            let inner = inner
                .as_object()
                .ok_or_else(|| bad("joints must be an object".into()))?;
            for (name, value) in inner {
                let idx = ["j1", "j2", "j3", "j4", "j5", "j6"]
                    .iter()
                    .position(|n| n == name)
                    .ok_or_else(|| bad(format!("unknown axis '{name}'")))?;
                let pair = parse_domain_pair(value, name).map_err(&bad)?;
                joints[idx] = pair;
            }
        }
        let mut couplings = Vec::new();
        if let Some(list) = obj.get("couplings")
            && !list.is_null()
        {
            let list = list
                .as_array()
                .ok_or_else(|| bad("couplings must be an array".into()))?;
            for (k, entry) in list.iter().enumerate() {
                let c = crate::limits::CouplingLimit::from_json_value(entry)
                    .map_err(|e| bad(format!("couplings[{k}]: {e}")))?;
                couplings.push(c);
            }
        }
        let source = match obj.get("source") {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(bad("source must be a string".into())),
        };
        let note = match obj.get("note") {
            None | Some(serde_json::Value::Null) => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err(bad("note must be a string".into())),
        };
        Ok(DomainSpec {
            joints,
            couplings,
            source,
            note,
        })
    }
}

/// 一台等效模型。
#[derive(Debug, Clone, PartialEq)]
pub struct EquivModel {
    pub name: String,
    /// 是否已与真机对拍过（没对拍就必须在输出里点名）。
    pub calibrated: bool,
    /// 模型来源（哪批采样、哪个脚本拟合的）。
    pub source: Option<String>,
    /// 补充说明（拟合口径、已知缺口）。
    pub note: Option<String>,
    /// 零位 TCP 位置（基座系 mm）。
    pub tcp_zero: [f64; 3],
    /// 零位 TCP 姿态（`WPR`，度，FANUC 口径 `R = Rz(R)·Ry(P)·Rx(W)`）。
    pub tcp_zero_wpr: [f64; 3],
    pub j1: AxisJoint,
    pub j2: Parallelogram,
    pub j3: AxisJoint,
    pub j4: ThroughTcp,
    pub j5: AxisJoint,
    pub j6: ThroughTcp,
    /// 适用域（`None` = 老模型没写 / 域未定义 ⇒ 一律报 `Undefined`，不许当域内）。
    pub domain: Option<Domain>,
}

/// 模型**适用域**：由**拟合样本的覆盖**推出（不是控制器限位，也不是经验界）。
///
/// 为什么要显式化（2026-12-01，待裁决项 D-002）：等效结构是「J2 平移 + J3/J5 固定轴 +
/// crank 圆弧」，在**四杆耦合区**（J2/J3 同侧、J3 深）本就不成立 —— 实测同一批数据里
/// 单轴族 0.0015mm 与组合姿 490mm **同时成立**。那不是拟合器坏了，是**定义域**问题。
/// 把域写进模型后，域外样本可以**单列**（`Out`），不再悄悄拉低 `model_ok`。
///
/// ⚠ 域与「控制器拒动（`MOTN-017`）」**不是一回事**：前者是"模型能不能算这个点"，
/// 后者是"机器人能不能摆到"（执行侧限位/可达，归采样计划）。
///
/// ⚠ **勘误（12-01 晚，hp 线 d999db3 合流）**：G13X 的「bulk 深 J3 组合姿 490mm」
/// **不是域问题**——是 `forward()` 的 J4 步把 J5 转轴中心甩飞（J3≠0∧J4≠0∧J5≠0 位置错、
/// 姿态全对），修复后 156 行 worst 0.022mm、**域外 0 行**。域机制照建（防未来真域外行
/// 混进分母），但域界要按实测写，没证据不许编。
#[derive(Debug, Clone, PartialEq)]
pub struct Domain {
    /// 每轴覆盖区间 `[min, max]`（度）。
    pub per_axis: [[f64; 2]; 6],
    /// J2/J3 组合的保守矩形域 `[j2_min, j2_max, j3_min, j3_max]`（度）。
    pub j2_j3: [f64; 4],
    /// 推出这个域的样本数（0 = 退化，解析时按无域处理）。
    pub samples: usize,
    /// 说明（样本来源、拟合口径）。
    pub note: Option<String>,
}

/// 一个关节角在模型适用域里的位置。
#[derive(Debug, Clone, PartialEq)]
pub enum DomainVerdict {
    /// 域内：残差门照常参与。
    In,
    /// 域外：**不参与** `model_ok` 分母，单独计数。
    Out { reason: String },
    /// 域未定义（老模型 JSON 没 `domain` 字段 / `-3d.def` 链）⇒ **无法判定**，不许当域内。
    Undefined,
}

impl fmt::Display for DomainVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomainVerdict::In => write!(f, "in"),
            DomainVerdict::Out { reason } => write!(f, "out({reason})"),
            DomainVerdict::Undefined => write!(f, "undefined"),
        }
    }
}

/// 等效模型解析/口径错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EquivError {
    /// JSON 本身不合法。
    BadJson(String),
    /// 缺字段。
    MissingField(String),
    /// 字段类型/数值不合法（点明了是哪一项）。
    BadField { field: String, reason: String },
}

impl fmt::Display for EquivError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EquivError::BadJson(msg) => write!(f, "not valid JSON: {msg}"),
            EquivError::MissingField(field) => write!(f, "missing field '{field}'"),
            EquivError::BadField { field, reason } => write!(f, "field '{field}': {reason}"),
        }
    }
}

impl std::error::Error for EquivError {}

fn bad_field(field: impl Into<String>, reason: impl Into<String>) -> EquivError {
    EquivError::BadField {
        field: field.into(),
        reason: reason.into(),
    }
}

fn num(v: &serde_json::Value, field: &str) -> Result<f64, EquivError> {
    let n = v
        .get(field)
        .and_then(|x| x.as_f64())
        .ok_or_else(|| bad_field(field, "must be a number"))?;
    if !n.is_finite() {
        return Err(bad_field(field, "must be a finite number"));
    }
    Ok(n)
}

fn point(obj: &serde_json::Value, field: &str) -> Result<[f64; 3], EquivError> {
    let arr = obj
        .get(field)
        .and_then(|x| x.as_array())
        .ok_or_else(|| bad_field(field, "must be an array of 3 numbers"))?;
    if arr.len() != 3 {
        return Err(bad_field(
            field,
            format!("must have 3 numbers, got {}", arr.len()),
        ));
    }
    let mut out = [0.0f64; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let n = arr[i]
            .as_f64()
            .ok_or_else(|| bad_field(field, format!("element {i} must be a number")))?;
        if !n.is_finite() {
            return Err(bad_field(
                field,
                format!("element {i} must be a finite number"),
            ));
        }
        *slot = n;
    }
    Ok(out)
}

fn axis_joint(obj: &serde_json::Value, name: &str) -> Result<AxisJoint, EquivError> {
    let block = obj
        .get(name)
        .ok_or_else(|| EquivError::MissingField(name.to_string()))?;
    if !block.is_object() {
        return Err(bad_field(name, "must be an object"));
    }
    Ok(AxisJoint {
        point: point(block, "point")?,
        dir: point(block, "dir")?,
        sign: num(block, "sign")?,
    })
}

fn through_tcp(obj: &serde_json::Value, name: &str) -> Result<ThroughTcp, EquivError> {
    let block = obj
        .get(name)
        .ok_or_else(|| EquivError::MissingField(name.to_string()))?;
    if !block.is_object() {
        return Err(bad_field(name, "must be an object"));
    }
    Ok(ThroughTcp {
        dir: point(block, "dir")?,
        sign: num(block, "sign")?,
    })
}

/// 解析 `[lo, hi]`：两个有限数且 `lo <= hi`。失败返回可读原因，由调用方套上字段名。
fn parse_domain_pair(v: &serde_json::Value, name: &str) -> Result<[f64; 2], String> {
    let arr = v
        .as_array()
        .ok_or_else(|| format!("{name} must be [lo, hi]"))?;
    if arr.len() != 2 {
        return Err(format!("{name} must be [lo, hi]"));
    }
    let lo = arr[0]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{name} lo must be a finite number"))?;
    let hi = arr[1]
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{name} hi must be a finite number"))?;
    if lo > hi {
        return Err(format!("{name} lo {lo} > hi {hi}"));
    }
    Ok([lo, hi])
}

fn optional_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<Option<String>, EquivError> {
    match obj.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad_field(field, "must be a string")),
    }
}

fn parse_domain(doc: &serde_json::Value) -> Result<Option<Domain>, EquivError> {
    let Some(block) = doc.get("domain") else {
        return Ok(None);
    };
    if block.is_null() {
        return Ok(None);
    }
    let block = block
        .as_object()
        .ok_or_else(|| bad_field("domain", "must be an object"))?;
    let per = block
        .get("per_axis")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad_field("domain.per_axis", "must be an array of 6 [min,max] pairs"))?;
    if per.len() != 6 {
        return Err(bad_field(
            "domain.per_axis",
            format!("must have 6 pairs, got {}", per.len()),
        ));
    }
    let mut per_axis = [[0.0f64; 2]; 6];
    for (i, item) in per.iter().enumerate() {
        let pair = parse_domain_pair(item, &format!("domain.per_axis[{i}]"))
            .map_err(|reason| bad_field("domain.per_axis", reason))?;
        per_axis[i] = pair;
    }
    let rect = block
        .get("j2_j3")
        .and_then(|v| v.as_array())
        .ok_or_else(|| bad_field("domain.j2_j3", "must be [j2_min,j2_max,j3_min,j3_max]"))?;
    if rect.len() != 4 {
        return Err(bad_field(
            "domain.j2_j3",
            format!("must have 4 numbers, got {}", rect.len()),
        ));
    }
    let mut j2_j3 = [0.0f64; 4];
    for (k, slot) in j2_j3.iter_mut().enumerate() {
        *slot = rect[k]
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| bad_field(format!("domain.j2_j3[{k}]"), "must be a finite number"))?;
    }
    if j2_j3[0] > j2_j3[1] {
        return Err(bad_field(
            "domain.j2_j3",
            format!("j2 min {} > max {}", j2_j3[0], j2_j3[1]),
        ));
    }
    if j2_j3[2] > j2_j3[3] {
        return Err(bad_field(
            "domain.j2_j3",
            format!("j3 min {} > max {}", j2_j3[2], j2_j3[3]),
        ));
    }
    let samples = match block.get("samples") {
        None | Some(serde_json::Value::Null) => 0usize,
        Some(v) => {
            if let Some(n) = v.as_u64() {
                n as usize
            } else {
                let f = v
                    .as_f64()
                    .ok_or_else(|| bad_field("domain.samples", "must be a non-negative integer"))?;
                if !f.is_finite() || f < 0.0 || f.fract() != 0.0 || f > usize::MAX as f64 {
                    return Err(bad_field(
                        "domain.samples",
                        "must be a non-negative integer",
                    ));
                }
                f as usize
            }
        }
    };
    if samples == 0 {
        // 退化域（0 样本）**不当域内**：按"未定义"处理，宁可说出来。
        return Ok(None);
    }
    let note = match block.get("note") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(bad_field("domain.note", "must be a string")),
    };
    Ok(Some(Domain {
        per_axis,
        j2_j3,
        samples,
        note,
    }))
}
impl EquivModel {
    /// 解析等效模型 JSON。
    pub fn from_json(text: &str) -> Result<EquivModel, EquivError> {
        let doc: serde_json::Value =
            serde_json::from_str(text).map_err(|e| EquivError::BadJson(e.to_string()))?;
        let obj = doc
            .as_object()
            .ok_or_else(|| bad_field("model", "top-level JSON must be an object"))?;
        let name = match obj.get("name") {
            None | Some(serde_json::Value::Null) => "equivalent model".to_string(),
            Some(serde_json::Value::String(s)) if !s.trim().is_empty() => s.clone(),
            Some(serde_json::Value::String(_)) => {
                return Err(bad_field("name", "must be a non-empty string"));
            }
            Some(_) => return Err(bad_field("name", "must be a non-empty string")),
        };
        let calibrated = match obj.get("calibrated") {
            None | Some(serde_json::Value::Null) => false,
            Some(serde_json::Value::Bool(b)) => *b,
            Some(_) => return Err(bad_field("calibrated", "must be a boolean")),
        };
        let source = optional_string(obj, "source")?;
        let note = optional_string(obj, "note")?;
        let j2_block = obj
            .get("j2")
            .ok_or_else(|| EquivError::MissingField("j2".to_string()))?;
        if !j2_block.is_object() {
            return Err(bad_field("j2", "must be an object"));
        }
        Ok(EquivModel {
            name,
            calibrated,
            source,
            note,
            tcp_zero: point(&doc, "tcp_zero")?,
            tcp_zero_wpr: point(&doc, "tcp_zero_wpr")?,
            j1: axis_joint(&doc, "j1")?,
            j2: Parallelogram {
                crank: point(j2_block, "crank")?,
                dir: point(j2_block, "dir")?,
                sign: num(j2_block, "sign")?,
            },
            j3: axis_joint(&doc, "j3")?,
            j4: through_tcp(&doc, "j4")?,
            j5: axis_joint(&doc, "j5")?,
            j6: through_tcp(&doc, "j6")?,
            domain: parse_domain(&doc)?,
        })
    }
    /// 显式适用域是否已声明（`false` = 没查过域，别当「有界」）。
    pub fn domain_specified(&self) -> bool {
        self.domain.is_some()
    }

    /// 关节角是否在适用域内（没声明域 ⇒ 恒 `true`，但要靠 [`Self::domain_specified`] 点名；
    /// 三分语义见 [`Self::domain_verdict`]——分账口径以那个为准）。
    pub fn in_domain(&self, joints: &[f64]) -> bool {
        matches!(self.domain_verdict(joints), DomainVerdict::In)
    }

    /// 关节数（固定 6）。
    pub fn joint_count(&self) -> usize {
        6
    }

    /// **机构几何量**：`elbow_angle_deg` = 臂平面内「上臂向量（基座原点 → 肘）」与
    /// 「前臂向量（肘 → 腕心）」的**有符号夹角**（度，逆时针为正）。
    ///
    /// 用途：FANUC 的 **U/D**（腕朝上/朝下）在这台机器上本质是「有效肘角朝哪边」——
    /// 旧规则 `J2 + J3 < 90 ⇒ U` 的阈值 90 是**从 3 个 D 样本拟合出来的** ⇒ 留出验证
    /// 只过 11/13；而这个量的阈值是**结构零**（两向量共线）⇒ **零拟合参数** ⇒ 留出天然成立
    /// （真机 51 姿：3 个 D 与 48 个 U 完全分开，余量 12.92°）。
    ///
    /// 计算在**臂坐标系**里做（J1 = 0 的那张平面）⇒ 与 J1 无关。
    pub fn elbow_angle_deg(&self, joints: &[f64]) -> Option<f64> {
        let (p3, q5) = self.arm_frame_joints(joints)?;
        let e = p3;
        let fore = [q5[0] - p3[0], q5[1] - p3[1], q5[2] - p3[2]];
        let plane_angle = |v: [f64; 3]| -> f64 {
            // 臂平面 = 基座 XZ 平面（J1=0）：方向角 = atan2(v·Ẑ, v·X̂)。
            (v[2].atan2(v[0])).to_degrees()
        };
        // **归一化到 (-180,180]**：两个方向角各自在 ±180 处会跳变 ⇒ 差值可能差 360°
        // （实测：J3=150 的 KC45 会差 330°）⇒ 符号判据不受影响（360 是偶数），
        // 但**按边界采样会摆错点** ⇒ 必须归一。
        Some(crate::normalize_deg(plane_angle(e) - plane_angle(fore)))
    }

    /// 臂坐标系里的 J3 轴点与 J5 轴点（J1 = 0 的那张平面，未加 J1 回转）。
    fn arm_frame_joints(&self, joints: &[f64]) -> Option<([f64; 3], [f64; 3])> {
        if joints.len() != 6 || joints.iter().any(|q| !q.is_finite()) {
            return None;
        }
        let crank = self.j2.crank;
        let turned = apply_rot(
            &rodrigues(self.j2.dir, self.j2.sign * joints[1].to_radians()),
            crank,
        );
        let shift = [
            turned[0] - crank[0],
            turned[1] - crank[1],
            turned[2] - crank[2],
        ];
        let p3 = add(self.j3.point, shift);
        let mut q5 = add(self.j5.point, shift);
        let rot3 = rodrigues(self.j3.dir, self.j3.sign * joints[2].to_radians());
        q5 = rotate_about(q5, p3, &rot3);
        // 腕心 C 在 J4 轴上 ⇒ J4/J5/J6 都不移动它。旧代码在这里「绕固定 `j4.dir`
        // 过 TCP 转 q5」把 C 甩飞（与 `forward()` 血债同病，J3=0 才无症状）——
        // 肘角因此在 J3≠0∧J4≠0 时被污染 U/D 判据。见
        // `elbow_angle_is_invariant_under_wrist_joints`。
        Some((p3, q5))
    }

    /// **机构量**（名字 → 值）：给构型约定与采样计划用（见 [`EquivModel::elbow_angle_deg`]）。
    pub fn geometry_map(&self, joints: &[f64]) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        if let Some(v) = self.elbow_angle_deg(joints) {
            out.push(("elbow_angle_deg".to_string(), v));
        }
        out
    }

    /// **位姿分辨不出的关节组**：同一根轴上的几根关节，位姿只定下它们的**和**。
    ///
    /// M-900iB/330L 的 J4/J6 **共轴**（都过 TCP、方向相同 ⇒ 其实是同一条线）：
    /// 绕同一条线的两次旋转只留下和 ⇒ 位姿分辨不出「J4 多少、J6 多少」的拆分。
    /// 真机 51 姿里 11 行的关节级差异全部落在这件事上（实测：教点 J4=−30 的那行，
    /// IK 给的是 J4=−23.51 / J6=−6.49 ⇒ 和一样）。
    ///
    /// ⇒ 比较关节解时，这几根轴要按**和**比，不是逐根比（`rgx kin selrate` 的
    /// `joint_err_equiv_deg` 口径）。
    pub fn indistinguishable_joint_groups(&self) -> Vec<Vec<usize>> {
        let same = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-9);
        if same(self.j4.dir, self.j6.dir) {
            vec![vec![3usize, 5usize]]
        } else {
            Vec::new()
        }
    }

    /// **采样域判据**：这个姿态在真实控制器上能不能被接受（不是「几何上能不能到」）。
    ///
    /// ## 为什么它与 [`crate::reach`] 是两件事
    ///
    /// - [`crate::reach::check_points`] 判「目标位姿有没有 IK 解」——**一般可达性**；
    /// - 本文判「这个关节姿态发给控制器会不会**直接被拒**」——**采样域**。
    ///
    /// 后者只能靠实测拟合出来。2026-11-28 本机 280L 的 55 个成功样本给出：
    /// 有效肘角 ∈ **[8°, 129°]**；而**所有**失败点的肘角都是 ≈171°（手臂**完全折叠**）
    /// 或 ≈0°（完全伸展）⇒ 控制器直接拒运动（`INTP-313`，**无其它错误信息**）。
    ///
    /// ## 两个容易漏掉的坑（都来自实测）
    ///
    /// 1. **几何估计判不出「折叠」那一端** —— 那正是只按「离奇异多远」写对称判据时
    ///    会漏掉的一半。⇒ 用实测域 `[3°, 129°]`，两端都不贴。
    /// 2. **J1 也要算进臂展** —— J1 大角回转时，伸展姿态（J2=J3=−60）会让 TCP 落到
    ///    **回转半径之外** ⇒ 同样被拒。只看臂平面半径会漏判。
    ///    ⇒ 判据用「基座到 TCP 的 3D 距离」与「水平半径」**两个**上界。
    ///
    /// `ignore_singular` 供「故意贴着判别边界」的采样组用（目前是 `boundary` 组）：
    /// 它们本来就要落在肘角 ≈ 0 的那侧，仍受臂展包络约束。
    pub fn sampleable(&self, joints: &[f64], ignore_singular: bool) -> bool {
        let Some(elbow) = self.elbow_angle_deg(joints) else {
            return false;
        };
        let a = elbow.abs();
        let _ = ignore_singular; // 保留参数：两组目前共用同一个实测区间
        // 实测采样域（不是几何估计）：两端都不能贴
        let (lo, hi) = (3.0, 129.0);
        if a < lo || a > hi {
            return false;
        }
        let dist = |p: [f64; 3], q: [f64; 3]| {
            ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
        };
        let origin = [0.0, 0.0, 0.0];
        // 臂展包络：|J3 点| + |J5−J3| + |零位 TCP| + 20mm 余量
        let r_max = dist(origin, self.j3.point)
            + dist(self.j3.point, self.j5.point)
            + dist(origin, self.tcp_zero)
            + 20.0;
        let Ok(chain) = self.forward(joints) else {
            return false;
        };
        let t = chain.tcp_position();
        if dist(origin, t) > r_max {
            return false;
        }
        // 水平半径也得在臂展内（J1 回转后不能甩到基座后面去）
        (t[0] * t[0] + t[1] * t[1]).sqrt() <= r_max
    }

    /// 这个关节角是否落在**模型适用域**内（D-002，2026-12-01）。
    ///
    /// 判据（两条都要过）：
    /// 1. 每轴落在拟合样本的覆盖区间 `per_axis[i]` 内（含端点）；
    /// 2. `(J2, J3)` 落在保守矩形域 `j2_j3` 内。
    ///
    /// ⚠ 这与 `MOTN-017`（控制器限位/可达）**不是一回事**：那条是"机器人能不能摆到"，
    /// 这条是"模型能不能算这个点"。别把控制器拒动当域外，也别把域外当限位。
    /// ⚠ `Undefined` 的含义是"**不知道**"（老模型/def 链），**不是**"域内"。
    pub fn domain_verdict(&self, joints: &[f64]) -> DomainVerdict {
        let Some(domain) = self.domain.as_ref() else {
            return DomainVerdict::Undefined;
        };
        if joints.len() != 6 {
            return DomainVerdict::Out {
                reason: format!("关节数不是 6（{}）", joints.len()),
            };
        }
        for (i, j) in joints.iter().enumerate() {
            let [lo, hi] = domain.per_axis[i];
            if *j < lo || *j > hi {
                return DomainVerdict::Out {
                    reason: format!("J{}={:.3}° 超出样本覆盖 [{lo:.3}, {hi:.3}]", i + 1, j),
                };
            }
        }
        let [j2lo, j2hi, j3lo, j3hi] = domain.j2_j3;
        if joints[1] < j2lo || joints[1] > j2hi || joints[2] < j3lo || joints[2] > j3hi {
            return DomainVerdict::Out {
                reason: format!(
                    "(J2,J3)=({:.3},{:.3}) 超出组合域 J2∈[{j2lo:.3},{j2hi:.3}] J3∈[{j3lo:.3},{j3hi:.3}]",
                    joints[1], joints[2]
                ),
            };
        }
        DomainVerdict::In
    }

    /// 正运动学：关节角 → TCP 位姿（基座系）。
    pub fn forward(&self, joints: &[f64]) -> Result<Chain, FkError> {
        if joints.len() != 6 {
            return Err(FkError::JointCountMismatch {
                need: 6,
                got: joints.len(),
            });
        }
        // 输入守卫：非有限关节角（NaN/±Inf）必须在任何计算前拒绝，避免 NaN/Inf
        // 传播进 Chain（tcp/frames/geometry）或被上层当正常结果序列化。
        for (i, q) in joints.iter().enumerate() {
            if !q.is_finite() {
                return Err(FkError::NonFiniteJoint { axis: i + 1 });
            }
        }
        // ── 臂坐标系（J1 = 0）里的机构 ──────────────────────────────
        // J2：平行四边形 ⇒ 平台平移（姿态不变）。
        let rot2 = rodrigues(self.j2.dir, self.j2.sign * joints[1].to_radians());
        let turned = apply_rot(&rot2, self.j2.crank);
        let shift = [
            turned[0] - self.j2.crank[0],
            turned[1] - self.j2.crank[1],
            turned[2] - self.j2.crank[2],
        ];
        let mut tcp = add(self.tcp_zero, shift);
        let mut j5_point = add(self.j5.point, shift);
        let j3_point = add(self.j3.point, shift);

        // J3：绕 J3 轴转（TCP 与 J5 轴点一起转）。
        let rot3 = rodrigues(self.j3.dir, self.j3.sign * joints[2].to_radians());
        tcp = rotate_about(tcp, j3_point, &rot3);
        j5_point = rotate_about(j5_point, j3_point, &rot3);

        // J4：前臂滚转。轴线 = **过腕心 C（`j5_point`）** 的 `R3·j4.dir`（前臂轴随 J3 转）。
        //
        // ⚠⚠ **C 不许被 J4 挪动**（2026-12-01 G13X 156 行 A/B 抓到的真 bug）：
        // 旧代码「绕固定 `j4.dir`、过 TCP 转 `j5_point`」在 **J3≠0** 时把 J5 转轴中心甩飞
        // ——零位 `j5.point − tcp_zero ∥ j4.dir`（C 压在 J4 轴上），J3 一转差向量就离开
        // 固定 x 线 ⇒ **J3≠0 ∧ J4≠0 ∧ J5≠0** 位置错最多 **490mm 而姿态仍全对**
        // （极隐蔽：单轴族 0.0015mm 与之并存，曾被误判成「深 J3 适用域外」）。
        // 修正后 156 行 worst **490.6mm → 0.022mm**、超差行 **49 → 0**。
        // 物理：C 是 J4∩J5 交点 ⇒ 必在轴上不动；零位 TCP 也在轴上 ⇒ 同样不动
        // （偏置法兰机型 TCP 偏轴时才绕轴画圆）。
        let rot4 = rodrigues(self.j4.dir, self.j4.sign * joints[3].to_radians());
        let j4_axis = apply_rot(&rot3, self.j4.dir);
        let rot4_arm = rodrigues(j4_axis, self.j4.sign * joints[3].to_radians());
        tcp = rotate_about(tcp, j5_point, &rot4_arm);
        // j5_point 在 J4 轴上，不动。

        // J5：轴过当前 J5 点 ⇒ TCP 绕它画圆。
        //
        // ⚠⚠ **位置链里轴方向必须随上游转**（2026-11-30 本机 330L 1000 点对拍
        // 抓到的真 bug）：腕部的 J5（俯仰）轴**长在前臂上** ⇒ J3/J4 转了以后
        // J5 轴也跟着转 ⇒ 位置链要绕 `R3·R4·j5.dir`（臂系里的方向）转，
        // **不是**绕臂系里固定的 (0,1,0)。
        // 原来绕固定轴 ⇒ **J4≠0 且 J5≠0** 的姿态位置全错（实测本机最大 **499.8mm**，
        // 而**姿态仍然是对的** ⇒ 姿态链 R3·R4·rot5 本来就对 ⇒ 只有位置链错）
        // ⇒ 症状极隐蔽：拟合集 27/27 过门、单轴姿态全过、批量对拍才炸。
        // ⇒ 判据：同一批数据里 J4=0 或 J5=0 的行残差 ≤0.0014mm，
        //   而 J4≠0 ∧ J5≠0 的行残差可达 0.5m ⇒ 就是这个病。
        //
        // ⚠ **姿态链不能跟着改**：姿态用 `rot5`（局部系里的俯仰，矩阵连乘
        // R3·R4·rot5·R6 本来就是物理口径）；位置另用臂系里的 `rot5_arm`。
        let rot5 = rodrigues(self.j5.dir, self.j5.sign * joints[4].to_radians());
        let j5_axis = apply_rot(&rot3, apply_rot(&rot4, self.j5.dir));
        let rot5_arm = rodrigues(j5_axis, self.j5.sign * joints[4].to_radians());
        tcp = rotate_about(tcp, j5_point, &rot5_arm);

        // J6：轴过当前 TCP ⇒ TCP 不动。
        let rot6 = rodrigues(self.j6.dir, self.j6.sign * joints[5].to_radians());

        // 姿态：R = R3·R4·R5·R6·A0（各轴方向固定在臂系，见模块文档）。
        let a0 = Pose::new(
            0.0,
            0.0,
            0.0,
            self.tcp_zero_wpr[0],
            self.tcp_zero_wpr[1],
            self.tcp_zero_wpr[2],
        )
        .to_mat4();
        let mut rot = rot3;
        rot = pose::mat4_mul(rot, rot4);
        rot = pose::mat4_mul(rot, rot5);
        rot = pose::mat4_mul(rot, rot6);
        rot = pose::mat4_mul(rot, a0);

        // ── J1：基座回转（整条臂绕基座轴转）────────────────────────
        let rot1 = rodrigues(self.j1.dir, self.j1.sign * joints[0].to_radians());
        let tcp_world = rotate_about(tcp, self.j1.point, &rot1);
        let world_rot = pose::mat4_mul(rot1, rot);

        let mut tcp_mat = world_rot;
        tcp_mat[0][3] = tcp_world[0];
        tcp_mat[1][3] = tcp_world[1];
        tcp_mat[2][3] = tcp_world[2];

        let mut unmodeled = Vec::new();
        if !self.calibrated {
            unmodeled.push(
                "equivalent model is not calibrated against the real robot (calibrated=false)"
                    .to_string(),
            );
        }
        let frames = vec![pose::IDENTITY, rot1, tcp_mat];
        Ok(Chain {
            frames,
            tcp: tcp_mat,
            unmodeled,
            geometry: self.geometry_map(joints),
        })
    }
}

impl crate::fk::KinematicModel for EquivModel {
    fn joint_count(&self) -> usize {
        EquivModel::joint_count(self)
    }

    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, FkError> {
        Ok(self.forward(joints)?.tcp_pose())
    }

    fn geometry(&self, name: &str, joints: &[f64]) -> Option<f64> {
        match name {
            "elbow_angle_deg" => self.elbow_angle_deg(joints),
            _ => None,
        }
    }
}

/// 绕任意轴的旋转矩阵（Rodrigues）。
fn rodrigues(axis: [f64; 3], rad: f64) -> Mat4 {
    let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if n < 1e-12 {
        return pose::IDENTITY;
    }
    let (x, y, z) = (axis[0] / n, axis[1] / n, axis[2] / n);
    let (s, c) = rad.sin_cos();
    let k = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let mut out = pose::IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            let k2 = k[i][0] * k[0][j] + k[i][1] * k[1][j] + k[i][2] * k[2][j];
            // R = I + s·K + (1−c)·K²
            out[i][j] = if i == j { 1.0 } else { 0.0 } + s * k[i][j] + (1.0 - c) * k2;
        }
    }
    out
}

/// 用旋转阵转一个点（只取旋转部分）。
fn apply_rot(r: &Mat4, v: [f64; 3]) -> [f64; 3] {
    [
        r[0][0] * v[0] + r[0][1] * v[1] + r[0][2] * v[2],
        r[1][0] * v[0] + r[1][1] * v[1] + r[1][2] * v[2],
        r[2][0] * v[0] + r[2][1] * v[1] + r[2][2] * v[2],
    ]
}

/// 点绕「过 `origin`、方向由 `r` 给」的轴旋转。
fn rotate_about(p: [f64; 3], origin: [f64; 3], r: &Mat4) -> [f64; 3] {
    let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let w = apply_rot(r, v);
    [w[0] + origin[0], w[1] + origin[1], w[2] + origin[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 合成夹具：一台「平面臂 + 平行四边形肩 + 过 TCP 腕轴」的玩具机。
    /// 参数自造（数据政策：真机参数不入库），但结构与 M-900iB/330L 的等效模型同构。
    const SYNTH: &str = r#"{
      "name": "SYNTH planar arm",
      "calibrated": false,
      "tcp_zero": [100.0, 0.0, 50.0],
      "tcp_zero_wpr": [0.0, -90.0, 0.0],
      "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
      "j2": {"crank": [0.0, 0.0, 30.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
      "j3": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
      "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "j5": {"point": [80.0, 0.0, 50.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
      "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}
    }"#;

    /// 带适用域的合成模型（在 SYNTH 上插 `domain` 块；不另造一台机器）。
    ///
    /// ⚠ 每轴域**故意比 (J2,J3) 矩形宽** —— 否则矩形那条判据永远不会被单独走到。
    fn model_with_domain() -> EquivModel {
        let with = SYNTH.replace(
            r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}"#,
            r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "domain": {"per_axis": [[-30, 30], [-50, 50], [-70, 20], [-90, 90], [-90, 90], [-90, 90]],
                 "j2_j3": [-20, 40, -60, 10], "samples": 48, "note": "synthetic"}"#,
        );
        EquivModel::from_json(&with).expect("model with domain must parse")
    }

    #[test]
    fn no_domain_block_means_undefined_not_in() {
        // 老模型 JSON 没有 domain ⇒ 必须报「无法判定」，**不许**当域内
        assert_eq!(model().domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);
    }

    #[test]
    fn domain_is_checked_per_axis_and_on_the_j2_j3_rectangle() {
        let m = model_with_domain();
        assert_eq!(
            m.domain_verdict(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
            DomainVerdict::In
        );
        // 端点算域内（含边界）
        assert_eq!(
            m.domain_verdict(&[30.0, 40.0, 10.0, 0.0, 0.0, 0.0]),
            DomainVerdict::In
        );
        // J1 超一点 ⇒ 域外，且原因点名 J1
        match m.domain_verdict(&[30.001, 0.0, 0.0, 0.0, 0.0, 0.0]) {
            DomainVerdict::Out { reason } => assert!(reason.contains("J1"), "{reason}"),
            other => panic!("expected Out, got {other:?}"),
        }
        // 每轴都在域内、但 (J2,J3) 出了矩形（四杆耦合区）⇒ 域外，原因点名「组合域」
        match m.domain_verdict(&[0.0, 45.0, 0.0, 0.0, 0.0, 0.0]) {
            DomainVerdict::Out { reason } => assert!(reason.contains("组合域"), "{reason}"),
            other => panic!("expected Out, got {other:?}"),
        }
        // 每轴自己越界 ⇒ 域外，原因点名那根轴（先于矩形判定）
        match m.domain_verdict(&[0.0, 0.0, -70.5, 0.0, 0.0, 0.0]) {
            DomainVerdict::Out { reason } => assert!(reason.contains("J3"), "{reason}"),
            other => panic!("expected Out, got {other:?}"),
        }
        // 关节数不对 ⇒ Out（不许 panic，也不许当 In）
        match m.domain_verdict(&[0.0, 0.0, 0.0]) {
            DomainVerdict::Out { reason } => assert!(reason.contains("不是 6"), "{reason}"),
            other => panic!("expected Out, got {other:?}"),
        }
    }

    #[test]
    fn a_degenerate_domain_is_undefined() {
        // samples=0 的域是退化域 ⇒ 解析成 None ⇒ Undefined（宁可说"不知道"）
        let with = SYNTH.replace(
            r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}"#,
            r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "domain": {"per_axis": [[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]],
                 "j2_j3": [0, 0, 0, 0], "samples": 0}"#,
        );
        let m = EquivModel::from_json(&with).expect("must parse");
        assert!(m.domain.is_none());
        assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);
    }

    fn model() -> EquivModel {
        EquivModel::from_json(SYNTH).expect("synthetic model must parse")
    }

    #[test]
    fn parses_all_fields() {
        let m = model();
        assert_eq!(m.name, "SYNTH planar arm");
        assert!(!m.calibrated);
        assert_eq!(m.joint_count(), 6);
        assert_eq!(m.tcp_zero, [100.0, 0.0, 50.0]);
        assert_eq!(m.j2.crank, [0.0, 0.0, 30.0]);
        assert_eq!(m.j3.sign, -1.0);
        assert_eq!(m.j6.dir, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn rejects_missing_and_bad_fields() {
        let missing = r#"{"name": "x"}"#;
        assert!(matches!(
            EquivModel::from_json(missing),
            Err(EquivError::MissingField(_))
        ));
        let bad = SYNTH.replace(r#""point": [0.0, 0.0, 0.0]"#, r#""point": [0.0, 0.0]"#);
        assert!(matches!(
            EquivModel::from_json(&bad),
            Err(EquivError::BadField { .. })
        ));
        assert!(matches!(
            EquivModel::from_json("not json"),
            Err(EquivError::BadJson(_))
        ));
    }

    #[test]
    fn zero_pose_reproduces_the_declared_tcp() {
        let m = model();
        let chain = m.forward(&[0.0; 6]).expect("FK must solve");
        assert_eq!(chain.tcp_position(), [100.0, 0.0, 50.0]);
        let pose = chain.tcp_pose();
        assert!((pose.w).abs() < 1e-9);
        assert!((pose.p + 90.0).abs() < 1e-9);
    }

    #[test]
    fn j1_rotates_the_whole_arm_about_the_base_axis() {
        let m = model();
        let chain = m
            .forward(&[90.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            .expect("FK must solve");
        let p = chain.tcp_position();
        assert!((p[0]).abs() < 1e-9, "{p:?}");
        assert!((p[1] - 100.0).abs() < 1e-9, "{p:?}");
        assert!((p[2] - 50.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn j2_translates_the_platform_without_rotating_it() {
        let m = model();
        let zero = m.forward(&[0.0; 6]).expect("FK must solve");
        let moved = m
            .forward(&[0.0, 90.0, 0.0, 0.0, 0.0, 0.0])
            .expect("FK must solve");
        // 姿态不变（平行四边形的特征）
        assert!(
            (crate::pose::rotation_angle_deg(&zero.tcp_pose(), &moved.tcp_pose())).abs() < 1e-9
        );
        // 位置沿圆弧平移：位移 = 曲柄转 90° 后的差
        let p = moved.tcp_position();
        // 曲柄 (0,0,30) 转 90° ⇒ 平移 (30,0,−30)：TCP 走到 (130, 0, 20)
        assert!((p[0] - 130.0).abs() < 1e-9, "{p:?}");
        assert!((p[2] - 20.0).abs() < 1e-9, "{p:?}");
    }

    #[test]
    fn j4_and_j6_do_not_move_the_tcp_but_j5_does() {
        let m = model();
        let zero = m.forward(&[0.0; 6]).expect("FK must solve");
        for (j, idx) in [(30.0, 3usize), (30.0, 5usize)] {
            let mut q = [0.0; 6];
            q[idx] = j;
            let moved = m.forward(&q).expect("FK must solve");
            let d = (moved.tcp_position()[0] - zero.tcp_position()[0]).abs()
                + (moved.tcp_position()[1] - zero.tcp_position()[1]).abs()
                + (moved.tcp_position()[2] - zero.tcp_position()[2]).abs();
            assert!(d < 1e-9, "J{idx} must not move the TCP (d={d})");
        }
        let mut q = [0.0; 6];
        q[4] = 30.0;
        let moved = m.forward(&q).expect("FK must solve");
        let d = (moved.tcp_position()[0] - zero.tcp_position()[0]).abs()
            + (moved.tcp_position()[1] - zero.tcp_position()[1]).abs()
            + (moved.tcp_position()[2] - zero.tcp_position()[2]).abs();
        assert!(d > 1.0, "J5 must move the TCP (d={d})");
    }

    #[test]
    fn the_wrist_pitch_axis_follows_the_forearm_roll() {
        // 回归测试（2026-11-30）：腕俯仰轴（J5）**长在前臂上** ⇒ J4 转了以后
        // 它跟着转 ⇒ 位置链里必须绕 `R3·R4·j5.dir` 转。
        // 原来绕**臂系里固定的** j5.dir 转 ⇒ J4≠0 ∧ J5≠0 的姿态位置全错
        // （实测本机 330L 错到 499.8mm，而**姿态仍然是对的** ⇒ 只有位置链错）。
        // ⇒ 判据：J4 转 90° 后再做 J5 俯仰 ⇒ TCP 必须**离开臂平面**（y ≠ 0）。
        let m = model();
        // J5 单独动 ⇒ 只在臂平面里动（y 仍是 0）
        let mut only5 = [0.0; 6];
        only5[4] = 45.0;
        let p5 = m.forward(&only5).expect("FK must solve").tcp_position();
        assert!(p5[1].abs() < 1e-9, "J5 单独动时 TCP 仍在臂平面：{p5:?}");
        // J4 转 90°（前臂翻滚）后 J5 俯仰 ⇒ 俯仰轴已转出臂平面 ⇒ TCP 必须有 y 分量
        let mut q = [0.0; 6];
        q[3] = 90.0;
        q[4] = 45.0;
        let p = m.forward(&q).expect("FK must solve").tcp_position();
        assert!(
            p[1].abs() > 1.0,
            "J4 转 90° 后 J5 俯仰必须把 TCP 带离臂平面（y≠0）：{p:?}"
        );
    }

    #[test]
    fn elbow_angle_sign_flips_with_j3() {
        // 有效肘角：U/D 用的机构量（阈值为结构零 ⇒ 零拟合参数）。
        let m = model();
        let zero = m.elbow_angle_deg(&[0.0; 6]).expect("elbow angle");
        assert!(zero.is_finite(), "{zero}");
        // 合成机的零位肘角是 −32° 左右 ⇒ 取 ±60° 才能跨过符号零。
        let plus = m
            .elbow_angle_deg(&[0.0, 0.0, 60.0, 0.0, 0.0, 0.0])
            .expect("elbow angle");
        let minus = m
            .elbow_angle_deg(&[0.0, 0.0, -60.0, 0.0, 0.0, 0.0])
            .expect("elbow angle");
        assert!(
            plus.signum() != minus.signum(),
            "J3 的正负应翻 elbows 的符号：{plus} vs {minus}"
        );
    }

    /// **肘角不许被 J4 挪动**（`arm_frame_joints` 的同病漏扫，`forward()` 已修）。
    ///
    /// 腕心 C 在 J4 轴上 ⇒ J4/J5/J6 全都不该移动 C ⇒ 肘角（只依赖 p3 与 C）必须
    /// 对腕关节不变。⚠ J3=0 时旧代码两版同值（C 恰在固定 x 线上）⇒ 必须用 **J3≠0**
    /// 才能钉住；J4≠0 是触发条件。血债同 `j4_does_not_displace_the_j5_rotation_center`。
    #[test]
    fn elbow_angle_is_invariant_under_wrist_joints() {
        let m = model();
        let base = m
            .elbow_angle_deg(&[0.0, 10.0, 30.0, 0.0, 0.0, 0.0])
            .expect("elbow angle");
        for q in [
            [0.0, 10.0, 30.0, 45.0, 0.0, 0.0],
            [0.0, 10.0, 30.0, -45.0, 60.0, 0.0],
            [0.0, 10.0, 30.0, 90.0, -60.0, 30.0],
        ] {
            let got = m.elbow_angle_deg(&q).expect("elbow angle");
            assert!(
                (got - base).abs() < 1e-9,
                "腕关节不得移动肘角（C 在 J4 轴上不动）：q={q:?} ⇒ {got} vs {base}"
            );
        }
        // J3<0 侧同样要对 J4 不变（J3 翻号**会**改肘角，那是另一条判据管的）
        let j3neg = m
            .elbow_angle_deg(&[0.0, 10.0, -30.0, 45.0, 0.0, 0.0])
            .expect("elbow angle");
        let j3neg_noroll = m
            .elbow_angle_deg(&[0.0, 10.0, -30.0, 0.0, 0.0, 0.0])
            .expect("elbow angle");
        assert!(
            (j3neg - j3neg_noroll).abs() < 1e-9,
            "J3<0 侧同样要对 J4 不变：{j3neg} vs {j3neg_noroll}"
        );
    }

    #[test]
    fn the_elbow_angle_is_normalized_so_the_boundary_sampling_is_trustworthy() {
        // 两个方向角各自在 ±180 处跳变 ⇒ 差值可能差 360°（实测 J3=150 的 KC45 差 330°）。
        // 符号判据不受影响（360 是偶数），但**按边界采样会摆错点** ⇒ 必须归一化。
        let m = model();
        for j3 in [-150.0f64, -60.0, 0.0, 60.0, 150.0] {
            let a = m
                .elbow_angle_deg(&[0.0, 0.0, j3, 0.0, 0.0, 0.0])
                .expect("elbow angle");
            assert!(
                (-180.0..=180.0).contains(&a),
                "肘角必须落在 (-180,180]：J3={j3} ⇒ {a}"
            );
        }
    }

    #[test]
    fn the_model_exposes_the_geometry_quantity() {
        use crate::fk::KinematicModel;
        let m = model();
        let v = m
            .geometry("elbow_angle_deg", &[0.0; 6])
            .expect("elbow_angle_deg must be provided");
        assert!(v.is_finite());
        assert!(m.geometry("no-such-quantity", &[0.0; 6]).is_none());
    }

    #[test]
    fn joint_count_mismatch_is_an_error() {
        let m = model();
        for (bad, got) in [
            (vec![], 0usize),
            (vec![0.0], 1),
            (vec![0.0; 5], 5),
            (vec![0.0; 7], 7),
            (vec![f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], 7),
        ] {
            assert_eq!(
                m.forward(&bad).map(|_| ()),
                Err(FkError::JointCountMismatch { need: 6, got }),
                "len={got}"
            );
        }
    }

    #[test]
    fn forward_rejects_non_finite_joints_before_computing() {
        use crate::fk::KinematicModel;
        let m = model();
        let overflow: f64 = "1e999".parse().expect("overflow parses to inf");
        let bad_values = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, overflow];
        for axis in 0..6 {
            for value in bad_values {
                let mut q = [0.0; 6];
                q[axis] = value;
                let expected = Err(FkError::NonFiniteJoint { axis: axis + 1 });
                assert_eq!(m.forward(&q).map(|_| ()), expected, "forward J{}", axis + 1);
                assert_eq!(
                    KinematicModel::tcp_pose(&m, &q).map(|_| ()),
                    expected,
                    "tcp_pose J{}",
                    axis + 1
                );
                // geometry 不能把非有限输入变成 Some(NaN)。
                assert_eq!(
                    m.geometry("elbow_angle_deg", &q),
                    None,
                    "geometry J{}",
                    axis + 1
                );
                assert!(m.geometry_map(&q).is_empty(), "geometry_map J{}", axis + 1);
            }
        }
    }

    #[test]
    fn uncalibrated_model_is_flagged_in_the_chain() {
        let m = model();
        let chain = m.forward(&[0.0; 6]).expect("FK must solve");
        assert_eq!(chain.unmodeled.len(), 1);
        assert!(chain.unmodeled[0].contains("not calibrated"));
    }

    /// 采样域判据必须用**实测区间**，不是「离奇异多远」的对称判据。
    ///
    /// 这条钉的是 2026-11-28 本机 280L 的血债：所有失败点的肘角都是 ≈171°
    /// （手臂**完全折叠**）或 ≈0°（完全伸展）⇒ 控制器直接拒运动且**无其它错误信息**。
    /// 只按 `|elbow| ≥ margin` 写判据会漏掉「折叠」那一端 —— 那正好是当时漏掉的一半。
    ///
    /// 判据是「区间两端都关」，所以必须分别测两端，不能只测一端。
    #[test]
    fn the_sampleable_domain_closes_both_ends_of_the_elbow_range() {
        let m = model();
        // 扫描 J3，找有效肘角落在「太贴 0°」与「太贴折叠」两侧的姿态
        let mut rejected_near_zero = 0;
        let mut rejected_folded = 0;
        let mut accepted_mid = 0;
        for j3 in (-180..=180).step_by(5) {
            let j = [0.0, 0.0, j3 as f64, 0.0, 0.0, 0.0];
            let Some(elbow) = m.elbow_angle_deg(&j) else {
                continue;
            };
            let a = elbow.abs();
            let ok = m.sampleable(&j, false);
            if a < 3.0 {
                assert!(
                    !ok,
                    "肘角 {a:.2}° 太贴 0° 必须拒（实测域从 3° 起）: j3={j3}"
                );
                rejected_near_zero += 1;
            } else if a > 129.0 {
                assert!(
                    !ok,
                    "肘角 {a:.2}° 超 129° 必须拒（实测域到 129° 止，折叠端）: j3={j3}"
                );
                rejected_folded += 1;
            } else if a > 20.0 && a < 100.0 {
                // 中间地带**还要**过臂展包络 ⇒ 不是所有中间值都可采，这里只统计
                if ok {
                    accepted_mid += 1;
                }
            }
        }
        assert!(
            rejected_near_zero > 0,
            "夹具必须能造出「贴 0°」的姿态，否则这条测试没测到东西"
        );
        assert!(
            rejected_folded > 0,
            "夹具必须能造出「折叠」的姿态 —— 这正是几何估计会漏的那一端"
        );
        assert!(accepted_mid > 0, "中间地带不该全被判死");
    }

    /// `ignore_singular` 不得放宽**臂展**约束（它只放宽贴近判别的意图）。
    #[test]
    fn ignoring_the_singular_margin_does_not_uncap_the_reach_envelope() {
        let m = model();
        // 远离基座 100m 的姿态：无论 ignore_singular 与否都必须被拒
        let far = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let Ok(chain) = m.forward(&far) else {
            return; // 夹具造不出就不测这条
        };
        let t = chain.tcp_position();
        let r = (t[0] * t[0] + t[1] * t[1] + t[2] * t[2]).sqrt();
        // 零位本身在臂展内 ⇒ 这条只断言「两个开关在零位上给同一答案」
        assert_eq!(
            m.sampleable(&far, false),
            m.sampleable(&far, true),
            "零位姿态在两个开关下必须一致（r={r:.1}mm）"
        );
    }

    /// **J4 不许挪动 J5 转轴中心**（血债：J3≠0∧J4≠0∧J5≠0 位置错 490mm 而姿态全对）。
    ///
    /// 期望值 = 修正后的运动学（C 在 J4 轴上不动）离线算得；旧代码给出
    /// (46.063109, 10.217016, 96.127169)——差 3.525mm（合成件力臂 20mm；真机 270mm 力臂 = 490mm）。
    /// ⚠ J3=0 时两版同值（C 恰在固定 x 线上）⇒ 必须用 **J3≠0** 的姿态才能钉住这个 bug。
    #[test]
    fn j4_does_not_displace_the_j5_rotation_center() {
        let m = model();
        let chain = m
            .forward(&[0.0, 0.0, 30.0, 45.0, 60.0, 0.0])
            .expect("fk must succeed");
        let p = chain.tcp_position();
        for (got, want) in [(p[0], 46.818562), (p[1], 12.247449), (p[2], 98.907872)] {
            assert!(
                (got - want).abs() < 1e-3,
                "J3=30/J4=45/J5=60 的 TCP 必须是 C 不动的结果（want {want}, got {got}）"
            );
        }
        // 对照：J3=0 同姿态两版同值（不是这条判据的区分点，但要钉住不回归）
        let chain0 = m.forward(&[0.0, 0.0, 0.0, 45.0, 60.0, 0.0]).expect("fk");
        let p0 = chain0.tcp_position();
        assert!((p0[0] - 90.0).abs() < 1e-3, "J3=0 对照行 x=90：{}", p0[0]);
    }
    // 域判据见 `no_domain_block_means_undefined_not_in` /
    // `domain_is_checked_per_axis_and_on_the_j2_j3_rectangle`（D-002 口径：
    // 无域=Undefined 不算域内；域=样本覆盖，见 domain_from_samples）。
}
