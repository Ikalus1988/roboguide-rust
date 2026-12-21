//! 关节限位表（per-model），供 IK / 可达性把「多圈解」收敛成「合法解」。
//!
//! ## 为什么单独一份表
//!
//! 限位是**机型数据**（FANUC 手册 / `$PARAM_GROUP` 的 `$LOWER`/`$UPPER`），不是算出来的。
//! 所以本模块只提供**加载/查询机制**，不内置任何「看起来像真的」的数值——
//! 硬编码一份猜的限位，等于把「可达性」结论污染成不可信。
//!
//! 表格式（JSON，可放在数据目录，不入库）：
//!
//! ```json
//! {
//!   "M10iA_12": { "joints": [[-170,170],[-100,260],[-180,180],[-190,190],[-125,125],[-360,360]] },
//!   "M-900iB_330L": { "joints": [[-180,180],[-90,90],[-90,90],[-180,180],[-125,125],[-360,360]],
//!                     "source": "FANUC manual B-83184EN/03" }
//! }
//! ```
//!
//! `source` 是可选的出处注记——**有就写，没有就空着**，不许编。

use std::collections::BTreeMap;
use std::fmt;

/// 一台机型的六轴限位（度，含端点）。
#[derive(Debug, Clone, PartialEq)]
pub struct JointLimits {
    pub joints: [[f64; 2]; 6],
    /// 出处（手册号 / 参数文件），无则空串。
    pub source: String,
}

impl JointLimits {
    /// 六轴同限位（测试/占位用；真机不会这样）。
    pub fn symmetric(lo: f64, hi: f64) -> JointLimits {
        JointLimits {
            joints: [[lo, hi]; 6],
            source: String::new(),
        }
    }

    /// 关节角是否在限位内（1e-9 容差：恰好等于边界算在内）。
    pub fn contains(&self, joints: &[f64; 6]) -> bool {
        (0..6)
            .all(|i| joints[i] >= self.joints[i][0] - 1e-9 && joints[i] <= self.joints[i][1] + 1e-9)
    }

    /// 转成 `ik::IkOptions::limits` 需要的形状。
    pub fn as_ik_limits(&self) -> [[f64; 2]; 6] {
        self.joints
    }

    /// 是否看起来合理（`lo <= hi`）；不合理要在加载时报错，不留到求解时。
    fn validate(&self) -> Result<(), LimitError> {
        for (i, pair) in self.joints.iter().enumerate() {
            if !(pair[0].is_finite() && pair[1].is_finite()) {
                return Err(LimitError::NotFinite { joint: i + 1 });
            }
            if pair[0] > pair[1] {
                return Err(LimitError::Inverted {
                    joint: i + 1,
                    lo: pair[0],
                    hi: pair[1],
                });
            }
        }
        Ok(())
    }
}

/// **耦合限位**（对角约束）：`min ≤ Σ coeff_i · J_i ≤ max`。
///
/// ## 为什么单轴盒子限位不够
///
/// MOTN-017 `(G:1, A:2,3)` 是 **J2/J3 耦合**限位：J2、J3 各自都在轴限位内，
/// 组合起来仍会被控制器直接拒运动。盒子限位（`JointLimits`）表达不了对角边界，
/// 硬塞进单轴上下界会把窗口外但实测可到的点（如 J2=76,J3=-60）误杀。
///
/// ## 数值从哪来（实测，不许编）
///
/// 2026-12-01 G13X 批采 196 点（156 到位 / 40 拒，**被拒全部是 MOTN-017 A:2,3**）
/// 给出干净的**和窗口**：`J2+J3` 到位点 ∈ [-61.8, 65.82]，被拒点全在窗外
/// ⇒ 真边界 ∈ (-68.0, -61.8) 与 (65.8, 67.8)，窗口规则对 196 点**零误差全分隔**。
/// 生成器取实测到位区内收 0.8° 的 **[-61, +65]**（见 `posegen` 的用法）。
///
/// JSON 形态（扁平限位文件里的 `couplings` 数组元素）：
///
/// ```json
/// { "coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0,
///   "source": "G13X 实测 2026-12-01（156 到位/40 MOTN-017，J2+J3 窗口全分隔）" }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct CouplingLimit {
    /// 六轴系数（`J1..J6` 顺序；0 = 不参与）。
    pub coeffs: [f64; 6],
    /// 下界（`None` = 无下界）。
    pub min: Option<f64>,
    /// 上界（`None` = 无上界）。
    pub max: Option<f64>,
    /// 出处注记；**有就写，没有就空着**，不许编。
    pub source: String,
}

/// 轴名 → 下标（`j1`..`j6`，大小写不敏感）。
fn axis_index(name: &str) -> Option<usize> {
    match name.trim().to_ascii_lowercase().as_str() {
        "j1" => Some(0),
        "j2" => Some(1),
        "j3" => Some(2),
        "j4" => Some(3),
        "j5" => Some(4),
        "j6" => Some(5),
        _ => None,
    }
}

/// 解析可选数值字段：缺省或 `null` ⇒ `None`；存在非 `null` 必须是有限 JSON number，
/// 否则返回含字段名的错误消息（由调用方包成对应错误变体）。
fn optional_f64_strict(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<Option<f64>, String> {
    match obj.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(f) if f.is_finite() => Ok(Some(f)),
            _ => Err(format!("'{field}' must be a finite number")),
        },
    }
}

/// 解析可选字符串字段：缺省或 `null` ⇒ `""`；存在非 `null` 必须是字符串。
fn optional_string_strict(
    obj: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<String, String> {
    match obj.get(field) {
        None | Some(serde_json::Value::Null) => Ok(String::new()),
        Some(serde_json::Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("'{field}' must be a string")),
    }
}

impl CouplingLimit {
    /// `Σ coeff_i · J_i`。
    pub fn evaluate(&self, joints: &[f64; 6]) -> f64 {
        (0..6).map(|i| self.coeffs[i] * joints[i]).sum()
    }

    /// 关节角是否落在窗口内（1e-9 容差，恰好等于边界算在内）。
    pub fn contains(&self, joints: &[f64; 6]) -> bool {
        let v = self.evaluate(joints);
        if let Some(lo) = self.min
            && v < lo - 1e-9
        {
            return false;
        }
        if let Some(hi) = self.max
            && v > hi + 1e-9
        {
            return false;
        }
        true
    }

    /// 人读形态（报告用）：`J2+J3 ∈ [-61, 65]`。
    pub fn describe(&self) -> String {
        let mut terms: Vec<String> = Vec::new();
        for (i, name) in ["J1", "J2", "J3", "J4", "J5", "J6"].iter().enumerate() {
            let c = self.coeffs[i];
            if c == 0.0 {
                continue;
            }
            let t = if c == 1.0 {
                (*name).to_string()
            } else if c == -1.0 {
                format!("−{name}")
            } else {
                format!("{c}·{name}")
            };
            terms.push(t);
        }
        let body = if terms.is_empty() {
            "0".to_string()
        } else {
            terms.join("+").replace("+-", "−")
        };
        match (self.min, self.max) {
            (Some(lo), Some(hi)) => format!("{body} ∈ [{lo}, {hi}]"),
            (Some(lo), None) => format!("{body} ≥ {lo}"),
            (None, Some(hi)) => format!("{body} ≤ {hi}"),
            (None, None) => format!("{body}（无界？）"),
        }
    }

    /// 从 JSON 值解析（`{"coeffs":{"j2":1,"j3":1},"min":..,"max":..,"source":..}`）。
    pub fn from_json_value(v: &serde_json::Value) -> Result<CouplingLimit, LimitError> {
        let obj = v
            .as_object()
            .ok_or_else(|| LimitError::BadCoupling("coupling entry must be an object".into()))?;
        let coeffs_obj = obj
            .get("coeffs")
            .and_then(|c| c.as_object())
            .ok_or_else(|| {
                LimitError::BadCoupling(r#"coupling needs "coeffs": {"j2":1,"j3":1}"#.into())
            })?;
        let mut coeffs = [0.0f64; 6];
        let mut n = 0usize;
        for (name, val) in coeffs_obj {
            let i = axis_index(name)
                .ok_or_else(|| LimitError::BadCoupling(format!("unknown axis '{name}'")))?;
            let f = val.as_f64().filter(|f| f.is_finite()).ok_or_else(|| {
                LimitError::BadCoupling(format!("coeff for {name} must be a finite number"))
            })?;
            coeffs[i] = f;
            n += 1;
        }
        if n == 0 {
            return Err(LimitError::BadCoupling("coupling coeffs is empty".into()));
        }
        // 缺失/显式 null 都算「无此界」；存在但非 number（或非有限）必须报错，
        // 不能静默当作无界。
        let min = optional_f64_strict(obj, "min")
            .map_err(|msg| LimitError::BadCoupling(format!("coupling {msg}")))?;
        let max = optional_f64_strict(obj, "max")
            .map_err(|msg| LimitError::BadCoupling(format!("coupling {msg}")))?;
        if min.is_none() && max.is_none() {
            return Err(LimitError::BadCoupling(
                "coupling needs at least one of min/max".into(),
            ));
        }
        if let (Some(a), Some(b)) = (min, max)
            && a > b
        {
            return Err(LimitError::BadCoupling(format!(
                "coupling min {a} > max {b}"
            )));
        }
        let source = optional_string_strict(obj, "source")
            .map_err(|msg| LimitError::BadCoupling(format!("coupling {msg}")))?;
        Ok(CouplingLimit {
            coeffs,
            min,
            max,
            source,
        })
    }
}

/// **接受面包络**（folded / extended 几何边界）。
///
/// 2026-12-15 C2 实测：控制器接受面除了单轴盒子与 J2/J3 耦合窗外，还存在两条
/// 几何边界（均由实测点给出，不参与 FK/构型标定）：
///
/// - **folded 下界**：`J2 + J3 >= min_j2_plus_j3`（度；R147 接受端点 −45.527°）；
/// - **extended 上界**：`wrist_x_mm <= max_wrist_x_mm`（mm；R193 接受端点 817.363mm，
///   由模型 FK 的 `geometry("wrist_x_mm")` 给出）。
///
/// 边界字段都是可选的；至少给一个。值由 `limits` 数据文件提供，代码不内置机型数字。
/// `contains` 只做**解接受面**筛选（全被筛掉按 `OutsideLimits` 处理），不改标定/单轴阈值。
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptanceSurface {
    pub min_j2_plus_j3: Option<f64>,
    pub max_wrist_x_mm: Option<f64>,
    pub source: String,
}

impl AcceptanceSurface {
    pub fn from_json_value(v: &serde_json::Value) -> Result<AcceptanceSurface, LimitError> {
        let obj = v
            .as_object()
            .ok_or_else(|| LimitError::BadAcceptance("acceptance must be an object".into()))?;
        let min = optional_f64_strict(obj, "min_j2_plus_j3")
            .map_err(|msg| LimitError::BadAcceptance(format!("acceptance {msg}")))?;
        let max = optional_f64_strict(obj, "max_wrist_x_mm")
            .map_err(|msg| LimitError::BadAcceptance(format!("acceptance {msg}")))?;
        if min.is_none() && max.is_none() {
            return Err(LimitError::BadAcceptance(
                "acceptance needs at least one of min_j2_plus_j3 / max_wrist_x_mm".into(),
            ));
        }
        let source = optional_string_strict(obj, "source")
            .map_err(|msg| LimitError::BadAcceptance(format!("acceptance {msg}")))?;
        Ok(AcceptanceSurface {
            min_j2_plus_j3: min,
            max_wrist_x_mm: max,
            source,
        })
    }

    /// 单条关节解是否落在接受面内（端点含 1e-9 容差）。
    /// `wrist_x_mm` 需要模型 FK 几何量；给不出时按不在接受面内处理（不静默放过）。
    pub fn contains(&self, model: &crate::model::RobotModel, joints: &[f64; 6]) -> bool {
        if let Some(lo) = self.min_j2_plus_j3
            && joints[1] + joints[2] < lo - 1e-9
        {
            return false;
        }
        if let Some(hi) = self.max_wrist_x_mm {
            use crate::fk::KinematicModel;
            let Some(wx) = model.geometry("wrist_x_mm", joints) else {
                return false;
            };
            if wx > hi + 1e-9 {
                return false;
            }
        }
        true
    }
}

/// 机型限位表。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LimitTable {
    models: BTreeMap<String, JointLimits>,
    /// 每机型的**耦合限位**条目（如 `J2+J3 ∈ [-61.8, 65.82]`）。
    ///
    /// 2026-12-14 加：耦合条目此前只被**校验**（`CouplingLimit::from_json_value`）却没被
    /// **留存** ⇒ 外面拿不到窗口（`get()` 只给单轴）。G2.2 点集生成器要贴着耦合边界布点
    /// ⇒ 这里把条目按机型存下来并提供查询（`couplings()`）。
    couplings: BTreeMap<String, Vec<CouplingLimit>>,
    /// 每机型的**接受面包络**（folded/extended 几何边界）；无条目 = 不启用。
    acceptances: BTreeMap<String, AcceptanceSurface>,
}

/// 加载/查询错误。
#[derive(Debug, Clone, PartialEq)]
pub enum LimitError {
    /// 限位上下界反了。
    Inverted { joint: usize, lo: f64, hi: f64 },
    /// 限位非有限。
    NotFinite { joint: usize },
    /// JSON 里缺 `joints` 或形状不对。
    BadShape(String),
    /// 表里没有这个机型（**不回落成全通**，否则「没查」会被当成「能到」）。
    UnknownModel(String),
    /// 耦合限位条目形状不对（缺 coeffs / min、max 都缺 / 轴名不认）。
    BadCoupling(String),
    /// 接受面包络条目形状不对（非对象 / 两界都缺 / 非有限）。
    BadAcceptance(String),
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LimitError::Inverted { joint, lo, hi } => {
                write!(f, "J{joint} limits inverted: lo={lo} > hi={hi}")
            }
            LimitError::NotFinite { joint } => write!(f, "J{joint} limit is not finite"),
            LimitError::BadShape(msg) => write!(f, "bad limit table: {msg}"),
            LimitError::UnknownModel(name) => {
                write!(f, "no joint limits for model '{name}' in the table")
            }
            LimitError::BadCoupling(msg) => write!(f, "bad coupling limit: {msg}"),
            LimitError::BadAcceptance(msg) => write!(f, "bad acceptance surface: {msg}"),
        }
    }
}

impl std::error::Error for LimitError {}

impl LimitTable {
    /// 从 JSON 文本加载（顶层是 `模型名 -> {joints, source?}` 的映射）。
    pub fn from_json(text: &str) -> Result<LimitTable, LimitError> {
        let doc: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| LimitError::BadShape(format!("invalid JSON: {e}")))?;
        let obj = doc
            .as_object()
            .ok_or_else(|| LimitError::BadShape("top level must be an object".into()))?;
        let mut models = BTreeMap::new();
        let mut couplings: BTreeMap<String, Vec<CouplingLimit>> = BTreeMap::new();
        let mut acceptances: BTreeMap<String, AcceptanceSurface> = BTreeMap::new();
        for (name, entry) in obj {
            let entry_obj = entry
                .as_object()
                .ok_or_else(|| LimitError::BadShape(format!("'{name}' must be an object")))?;
            let joints = entry
                .get("joints")
                .and_then(|j| j.as_array())
                .ok_or_else(|| LimitError::BadShape(format!("'{name}': missing 'joints'")))?;
            if joints.len() != 6 {
                return Err(LimitError::BadShape(format!(
                    "'{name}': 'joints' needs 6 pairs, got {}",
                    joints.len()
                )));
            }
            let mut out = [[0.0f64; 2]; 6];
            for (i, pair) in joints.iter().enumerate() {
                let arr = pair.as_array().ok_or_else(|| {
                    LimitError::BadShape(format!("'{name}': J{} must be [lo, hi]", i + 1))
                })?;
                if arr.len() != 2 {
                    return Err(LimitError::BadShape(format!(
                        "'{name}': J{} needs exactly 2 numbers",
                        i + 1
                    )));
                }
                out[i][0] = arr[0]
                    .as_f64()
                    .ok_or(LimitError::NotFinite { joint: i + 1 })?;
                out[i][1] = arr[1]
                    .as_f64()
                    .ok_or(LimitError::NotFinite { joint: i + 1 })?;
            }
            let source = optional_string_strict(entry_obj, "source")
                .map_err(|msg| LimitError::BadShape(format!("'{name}': {msg}")))?;
            let limits = JointLimits {
                joints: out,
                source,
            };
            limits.validate()?;
            // 耦合条目（可选）：`"couplings": [{coeffs,min,max,source}, ...]`
            // 缺省/null = 无耦合；存在则必须是数组，坏形必须报错（不能静默忽略整组）。
            let mut coupling_list: Vec<CouplingLimit> = Vec::new();
            if let Some(v) = entry.get("couplings")
                && !v.is_null()
            {
                let arr = v.as_array().ok_or_else(|| {
                    LimitError::BadShape(format!("'{name}': 'couplings' must be an array"))
                })?;
                for item in arr {
                    coupling_list.push(CouplingLimit::from_json_value(item)?);
                }
            }
            models.insert(name.clone(), limits);
            if !coupling_list.is_empty() {
                couplings.insert(name.clone(), coupling_list);
            }
            // 接受面包络（可选）：`"acceptance": {min_j2_plus_j3?, max_wrist_x_mm?, source?}`
            if let Some(v) = entry.get("acceptance")
                && !v.is_null()
            {
                acceptances.insert(name.clone(), AcceptanceSurface::from_json_value(v)?);
            }
        }
        if models.is_empty() {
            return Err(LimitError::BadShape("table has no models".into()));
        }
        Ok(LimitTable {
            models,
            couplings,
            acceptances,
        })
    }

    /// 按机型名查**耦合限位条目**（无条目 ⇒ 空切片，不是错误）。
    ///
    /// 归一化口径与 [`Self::get`] 一致（去 `-3d` 后缀、大小写不敏感、忽略 `-` `_` `.` `/` 空格）。
    pub fn couplings(&self, model: &str) -> Result<&[CouplingLimit], LimitError> {
        let want = normalize(model);
        let mut hits: Vec<&Vec<CouplingLimit>> = Vec::new();
        for (name, list) in &self.couplings {
            if normalize(name) == want {
                hits.push(list);
            }
        }
        match hits.as_slice() {
            [] => Ok(&[]),
            [one] => Ok(one.as_slice()),
            _ => Err(LimitError::UnknownModel(model.to_string())),
        }
    }

    /// 按机型名查**接受面包络**（无条目 ⇒ `None`，不是错误）。
    ///
    /// 归一化口径与 [`Self::get`] / [`Self::couplings`] 一致；归一撞名仍报错。
    pub fn acceptance(&self, model: &str) -> Result<Option<&AcceptanceSurface>, LimitError> {
        let want = normalize(model);
        let mut hits: Vec<&AcceptanceSurface> = Vec::new();
        for (name, surface) in &self.acceptances {
            if normalize(name) == want {
                hits.push(surface);
            }
        }
        match hits.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(*one)),
            _ => Err(LimitError::UnknownModel(model.to_string())),
        }
    }

    /// 按机型名/`.def` 名查限位。
    ///
    /// 归一化：去掉 `-3d` 后缀、大小写不敏感、忽略 `-` `_` `.` `/` 空格。
    /// 命中不唯一（归一后撞名）也报错，不随便挑一个。
    pub fn get(&self, model: &str) -> Result<&JointLimits, LimitError> {
        let want = normalize(model);
        let mut hits: Vec<&JointLimits> = Vec::new();
        for (name, limits) in &self.models {
            if normalize(name) == want {
                hits.push(limits);
            }
        }
        match hits.as_slice() {
            [one] => Ok(one),
            [] => Err(LimitError::UnknownModel(model.to_string())),
            many => Err(LimitError::BadShape(format!(
                "'{model}' is ambiguous: {} entries normalize to the same name ({})",
                many.len(),
                many.len()
            ))),
        }
    }

    /// 表里有哪些机型（排序）。
    pub fn model_names(&self) -> Vec<&str> {
        self.models.keys().map(|s| s.as_str()).collect()
    }
}

/// 归一化：小写 + 去掉非字母数字（`M-10iA/12` → `m10ia12`）。
fn normalize(name: &str) -> String {
    let trimmed = name
        .trim_end_matches("-3d")
        .trim_end_matches("-3D")
        .to_ascii_lowercase();
    trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"{
      "M10iA_12": {"joints": [[-170,170],[-100,260],[-180,180],[-190,190],[-125,125],[-360,360]],
                    "source": "synthetic fixture"},
      "M-900iB/330L": {"joints": [[-180,180],[-90,90],[-90,90],[-180,180],[-125,125],[-360,360]]}
    }"#;

    #[test]
    fn couplings_are_retained_and_queryable() {
        // 2026-12-14：耦合条目此前只被**校验**、没被**留存** ⇒ `get()` 只给单轴，
        // 外面拿不到 `J2+J3` 窗口（G2.2 点集生成器要贴着耦合边界布点）。
        let table = LimitTable::from_json(
            r#"{
              "SYNTH 6AX": {
                "joints": [[-170,170],[-66,100],[-139.789,244],[-190,190],[-120,120],[-360,360]],
                "couplings": [{"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.8, "max": 65.82,
                               "source": "synthetic"}],
                "source": "synthetic fixture"
              },
              "NO COUPLING": {"joints": [[-1,1],[-1,1],[-1,1],[-1,1],[-1,1],[-1,1]]}
            }"#,
        )
        .expect("table");
        let list = table.couplings("SYNTH 6AX-3d").expect("couplings");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].min, Some(-61.8));
        assert_eq!(list[0].max, Some(65.82));
        assert_eq!(list[0].coeffs[1], 1.0);
        assert_eq!(list[0].coeffs[2], 1.0);
        // 窗口判定：窗口内 true / 窗口外 false
        assert!(list[0].contains(&[0.0, 30.0, 20.0, 0.0, 0.0, 0.0]));
        assert!(!list[0].contains(&[0.0, 60.0, 30.0, 0.0, 0.0, 0.0]));
        // 没有耦合条目的机型 ⇒ 空切片（不是错误）
        assert!(table.couplings("NO COUPLING").expect("empty").is_empty());
        // 表里没有的机型 ⇒ 空切片（`get()` 仍然拒 —— 两种口径分开）
        assert!(table.couplings("NOT IN TABLE").expect("empty").is_empty());
        assert!(table.get("NOT IN TABLE").is_err());
    }

    #[test]
    fn loads_and_normalizes_model_names() {
        let table = LimitTable::from_json(TABLE).expect("table");
        for probe in [
            "M10iA_12",
            "M10iA_12-3d",
            "m10ia12",
            "M-10iA/12",
            " M10iA 12 ",
        ] {
            let l = table.get(probe).unwrap_or_else(|e| panic!("{probe}: {e}"));
            assert_eq!(l.joints[0], [-170.0, 170.0], "{probe}");
        }
        let m900 = table.get("M-900iB_330L").expect("m900");
        assert_eq!(m900.joints[1], [-90.0, 90.0]);
        assert_eq!(m900.source, "");
    }

    #[test]
    fn unknown_model_is_an_error_not_a_wide_open_default() {
        let table = LimitTable::from_json(TABLE).expect("table");
        assert!(matches!(
            table.get("R-2000iC/165F"),
            Err(LimitError::UnknownModel(_))
        ));
    }

    #[test]
    fn rejects_inverted_and_bad_shapes() {
        let inverted = r#"{"X": {"joints": [[10,-10],[0,0],[0,0],[0,0],[0,0],[0,0]]}}"#;
        assert!(matches!(
            LimitTable::from_json(inverted),
            Err(LimitError::Inverted { joint: 1, .. })
        ));

        let five = r#"{"X": {"joints": [[0,1],[0,1],[0,1],[0,1],[0,1]]}}"#;
        assert!(matches!(
            LimitTable::from_json(five),
            Err(LimitError::BadShape(_))
        ));

        let empty = "{}";
        assert!(matches!(
            LimitTable::from_json(empty),
            Err(LimitError::BadShape(_))
        ));
    }

    #[test]
    fn contains_uses_inclusive_bounds() {
        let l = JointLimits::symmetric(-10.0, 10.0);
        assert!(l.contains(&[0.0; 6]));
        assert!(l.contains(&[10.0, -10.0, 10.0, -10.0, 10.0, -10.0]));
        assert!(!l.contains(&[10.001, 0.0, 0.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn model_names_are_sorted() {
        let table = LimitTable::from_json(TABLE).expect("table");
        assert_eq!(table.model_names(), vec!["M-900iB/330L", "M10iA_12"]);
    }

    // ── CouplingLimit ──────────────────────────────────────────────

    /// G13X 实测窗口（2026-12-01）：196 点（156 到位 / 40 MOTN-017）零误差全分隔。
    /// 生成器取到位区内收 0.8° 的 [-61, 65]。
    const J2J3_WINDOW: &str = r#"{
      "coeffs": {"j2": 1.0, "j3": 1.0},
      "min": -61.0, "max": 65.0,
      "source": "G13X 实测 2026-12-01（156 到位/40 MOTN-017，J2+J3 窗口全分隔）"
    }"#;

    #[test]
    fn a_coupling_window_keeps_interior_and_boundary_points() {
        let c = CouplingLimit::from_json_value(&serde_json::from_str(J2J3_WINDOW).unwrap())
            .expect("coupling");
        // 窗内 / 边界（1e-9 容差含端点）
        for (j2, j3) in [(0.0, 0.0), (76.0, -60.0), (0.0, -61.0), (65.0, 0.0)] {
            let mut j = [0.0; 6];
            j[1] = j2;
            j[2] = j3;
            assert!(c.contains(&j), "窗内必须保留：J2={j2} J3={j3}");
        }
    }

    #[test]
    fn a_coupling_window_drops_the_measured_reject_side() {
        let c = CouplingLimit::from_json_value(&serde_json::from_str(J2J3_WINDOW).unwrap())
            .expect("coupling");
        // 实测被拒点（MOTN-017）与边界带外侧
        for (j2, j3) in [
            (76.0, 0.0),     // sum=76 拒（ud_00 实测）
            (0.0, -70.0),    // sum=-70 拒（waxis_j3_m070 实测）
            (47.4, -116.93), // sum=-69.53 拒（bulk_00009 实测）
            (60.53, 30.0),   // sum=90.53 拒（bulk_00001 实测）
        ] {
            let mut j = [0.0; 6];
            j[1] = j2;
            j[2] = j3;
            assert!(!c.contains(&j), "窗外必须丢弃：J2={j2} J3={j3}");
        }
    }

    #[test]
    fn coupling_json_needs_coeffs_and_at_least_one_bound() {
        let no_coeffs = serde_json::from_str(r#"{"min": 0.0}"#).unwrap();
        assert!(matches!(
            CouplingLimit::from_json_value(&no_coeffs),
            Err(LimitError::BadCoupling(_))
        ));
        let no_bound = serde_json::from_str(r#"{"coeffs": {"j2": 1.0}}"#).unwrap();
        assert!(matches!(
            CouplingLimit::from_json_value(&no_bound),
            Err(LimitError::BadCoupling(_))
        ));
        let bad_axis = serde_json::from_str(r#"{"coeffs": {"jj": 1.0}, "max": 1.0}"#).unwrap();
        assert!(matches!(
            CouplingLimit::from_json_value(&bad_axis),
            Err(LimitError::BadCoupling(_))
        ));
        let inverted =
            serde_json::from_str(r#"{"coeffs": {"j2": 1.0}, "min": 5.0, "max": 1.0}"#).unwrap();
        assert!(matches!(
            CouplingLimit::from_json_value(&inverted),
            Err(LimitError::BadCoupling(_))
        ));
    }

    #[test]
    fn acceptance_surface_is_parsed_retained_and_validated() {
        let table = LimitTable::from_json(
            r#"{
              "SYNTH 6AX": {
                "joints": [[-170,170],[-66,100],[-139.789,244],[-190,190],[-120,120],[-360,360]],
                "acceptance": {"min_j2_plus_j3": -45.5274, "max_wrist_x_mm": 817.3631,
                               "source": "measured acceptance edge"},
                "source": "synthetic fixture"
              },
              "NO SURFACE": {"joints": [[-1,1],[-1,1],[-1,1],[-1,1],[-1,1],[-1,1]]}
            }"#,
        )
        .expect("table");
        let a = table
            .acceptance("SYNTH 6AX-3d")
            .expect("acceptance")
            .expect("some");
        assert_eq!(a.min_j2_plus_j3, Some(-45.5274));
        assert_eq!(a.max_wrist_x_mm, Some(817.3631));
        assert_eq!(a.source, "measured acceptance edge");
        assert!(table.acceptance("NO SURFACE").expect("none").is_none());
        // 两界至少一个；缺界/非对象报错
        let empty = serde_json::from_str(r#"{}"#).unwrap();
        assert!(matches!(
            AcceptanceSurface::from_json_value(&empty),
            Err(LimitError::BadAcceptance(_))
        ));
        let not_obj = serde_json::from_str(r#"[]"#).unwrap();
        assert!(matches!(
            AcceptanceSurface::from_json_value(&not_obj),
            Err(LimitError::BadAcceptance(_))
        ));
    }

    #[test]
    fn coupling_describe_is_human_readable() {
        let c = CouplingLimit::from_json_value(&serde_json::from_str(J2J3_WINDOW).unwrap())
            .expect("coupling");
        assert_eq!(c.describe(), "J2+J3 ∈ [-61, 65]");
    }
}
