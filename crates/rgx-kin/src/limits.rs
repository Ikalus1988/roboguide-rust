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

/// 机型限位表。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LimitTable {
    models: BTreeMap<String, JointLimits>,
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
        for (name, entry) in obj {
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
            let source = entry
                .get("source")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let limits = JointLimits {
                joints: out,
                source,
            };
            limits.validate()?;
            models.insert(name.clone(), limits);
        }
        if models.is_empty() {
            return Err(LimitError::BadShape("table has no models".into()));
        }
        Ok(LimitTable { models })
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
}
