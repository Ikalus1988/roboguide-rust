//! FANUC 构型（Config）串：`"N U T, 0, 0, 0"` 的解析、比较与**参数化**推导。
//!
//! ## 为什么是「参数化推导」而不是硬规则
//!
//! 构型三个字母（F/N、U/D、T/B）是**机械臂落在哪个解支**的标签，背后的判据是各机型的
//! 几何约定（J1 在基座前后、肘部朝上/下、腕部翻转）。这套约定**必须与 ROBOGUIDE 对拍**
//! 才能定（S4 的 `xyzwpr_f2_config` 列就是那份监督信号）。
//!
//! 所以在对拍完成之前，本模块只做两件确定的事：
//!
//! 1. **解析/规范化/比较**（字符串 → 结构体）：这是纯语法，不依赖机型；
//! 2. **推导**走 [`ConfigConvention`]：所有约定**显式写成参数**（哪个关节区间算 F、
//!    肘部取哪个符号算 U…），调用方必须自己给，不给就报错。
//!    [`ConfigConvention::synthetic_default`] 提供一套**只用于合成夹具**的默认值，
//!    名字里就写着 `synthetic`——不许拿它当 FANUC 口径。
//!
//! ## 语法（FANUC 输出形态）
//!
//! ```text
//! "N U T, 0, 0, 0"     // Front/Near, Up/Down, Top/Bottom + J1/J4/J6 的 turn 数
//! "F D B, -1, 0, 2"
//! ```
//!
//! 三个字母分别取 `{F, N}` / `{U, D}` / `{T, B}`；turn 是有符号整数（`±k`）。

use std::fmt;

use crate::ik::IkSolution;

/// 解析后的构型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RobotConfig {
    /// `true` = F（front），`false` = N（near）。
    pub front: bool,
    /// `true` = U（up），`false` = D（down）。
    pub up: bool,
    /// `true` = T（top），`false` = B（bottom）。
    pub top: bool,
    /// J1 的 turn 数（整圈偏移）。
    pub turn_j1: i32,
    /// J4 的 turn 数。
    pub turn_j4: i32,
    /// J6 的 turn 数。
    pub turn_j6: i32,
}

impl RobotConfig {
    /// 解析 FANUC 构型串。
    pub fn parse(text: &str) -> Result<RobotConfig, ConfigError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ConfigError::Empty);
        }
        let mut parts = text.split(',');
        let arms = parts.next().unwrap_or("").trim();
        let mut letters = arms.split_whitespace();
        let (Some(a), Some(b), Some(c)) = (letters.next(), letters.next(), letters.next()) else {
            return Err(ConfigError::BadArm(format!(
                "expected three letters (F/N U/D T/B), got '{arms}'"
            )));
        };
        let front = match a {
            "F" | "f" => true,
            "N" | "n" => false,
            other => {
                return Err(ConfigError::BadArm(format!(
                    "arm letter 1 must be F or N, got '{other}'"
                )));
            }
        };
        let up = match b {
            "U" | "u" => true,
            "D" | "d" => false,
            other => {
                return Err(ConfigError::BadArm(format!(
                    "arm letter 2 must be U or D, got '{other}'"
                )));
            }
        };
        let top = match c {
            "T" | "t" => true,
            "B" | "b" => false,
            other => {
                return Err(ConfigError::BadArm(format!(
                    "arm letter 3 must be T or B, got '{other}'"
                )));
            }
        };

        let mut turns = [0i32; 3];
        for (i, slot) in turns.iter_mut().enumerate() {
            match parts.next() {
                Some(raw) => {
                    let raw = raw.trim();
                    *slot = raw.parse::<i32>().map_err(|_| {
                        ConfigError::BadTurn(format!(
                            "turn {} must be an integer, got '{raw}'",
                            i + 1
                        ))
                    })?;
                }
                None => {
                    return Err(ConfigError::BadTurn(format!(
                        "missing turn {} (expected three: J1/J4/J6)",
                        i + 1
                    )));
                }
            }
        }
        if parts.next().is_some() {
            return Err(ConfigError::BadTurn(
                "too many fields (expected 3 letters + 3 turns)".into(),
            ));
        }
        Ok(RobotConfig {
            front,
            up,
            top,
            turn_j1: turns[0],
            turn_j4: turns[1],
            turn_j6: turns[2],
        })
    }

    /// 规范化输出（与 FANUC 一致的大写形态）。
    pub fn to_string_canonical(&self) -> String {
        format!(
            "{} {} {}, {}, {}, {}",
            if self.front { "F" } else { "N" },
            if self.up { "U" } else { "D" },
            if self.top { "T" } else { "B" },
            self.turn_j1,
            self.turn_j4,
            self.turn_j6
        )
    }

    /// 解支（三个字母）是否相同——turn 数不同仍算同一支。
    pub fn same_branch(&self, other: &RobotConfig) -> bool {
        self.front == other.front && self.up == other.up && self.top == other.top
    }

    /// turn 数逐个比较（返回 J1/J4/J6 的差）。
    pub fn turn_deltas(&self, other: &RobotConfig) -> [i32; 3] {
        [
            self.turn_j1 - other.turn_j1,
            self.turn_j4 - other.turn_j4,
            self.turn_j6 - other.turn_j6,
        ]
    }

    /// 完全相等（字母 + turn）。
    pub fn same_all(&self, other: &RobotConfig) -> bool {
        self.same_branch(other) && self.turn_deltas(other) == [0, 0, 0]
    }
}

impl fmt::Display for RobotConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_string_canonical())
    }
}

/// 解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// 空串。
    Empty,
    /// 三个字母那段不合法。
    BadArm(String),
    /// turn 数那段不合法/数量不对。
    BadTurn(String),
    /// 推导时缺约定参数。
    MissingConvention,
    /// 约定文件（JSON）不合法或缺字段。
    BadConvention(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Empty => write!(f, "empty config string"),
            ConfigError::BadArm(msg) => write!(f, "bad config arms: {msg}"),
            ConfigError::BadTurn(msg) => write!(f, "bad config turns: {msg}"),
            ConfigError::MissingConvention => write!(
                f,
                "no config convention given (the F/N U/D T/B rules are machine-specific \
                 and must be calibrated against ROBOGUIDE before use)"
            ),
            ConfigError::BadConvention(msg) => {
                write!(f, "bad config convention: {msg}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// 推导构型所需的**机型约定**（全部显式，不给就报错）。
///
/// 每一项都对应一个「必须与 ROBOGUIDE 对拍」的自由度。`synthetic_default` 只用于
/// 合成夹具与单元测试。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfigConvention {
    /// J1 落在什么区间算 F（front）；落在补区间算 N。
    pub front_j1_range: (f64, f64),
    /// 肘部：J3 取什么符号算 U（`+1.0` = J3 ≥ 0 算 U）。
    pub up_j3_sign: f64,
    /// 腕部：J5 取什么符号算 T（`+1.0` = J5 ≥ 0 算 T）。
    pub top_j5_sign: f64,
    /// 每个关节角的 turn 零点（度）：`turn = floor((j - zero)/360)` 之后再按 `turn_sign` 取符号。
    pub turn_zero_deg: [f64; 6],
    /// turn 符号（FANUC 是右手系；这里显式给，避免和关节方向混在一起）。
    pub turn_sign: f64,
    /// 这套约定是**合成值**（`false` = 已与 ROBOGUIDE 对拍）。
    pub synthetic: bool,
}

impl ConfigConvention {
    /// **只给合成夹具/单测用**：`synthetic = true`，界线随便划。
    pub fn synthetic_default() -> ConfigConvention {
        ConfigConvention {
            front_j1_range: (-90.0, 90.0),
            up_j3_sign: 1.0,
            top_j5_sign: 1.0,
            turn_zero_deg: [0.0; 6],
            turn_sign: 1.0,
            synthetic: true,
        }
    }

    /// 关节角 → 构型。`synthetic` 为真时调用方必须把 `calibrated: false` 一起往外带。
    pub fn derive(&self, joints: &[f64; 6]) -> RobotConfig {
        let front = self.front_j1_range.0 <= joints[0] && joints[0] <= self.front_j1_range.1;
        let up = if self.up_j3_sign >= 0.0 {
            joints[2] >= 0.0
        } else {
            joints[2] <= 0.0
        };
        let top = if self.top_j5_sign >= 0.0 {
            joints[4] >= 0.0
        } else {
            joints[4] <= 0.0
        };
        let turn = |axis: usize| -> i32 {
            let rel = joints[axis] - self.turn_zero_deg[axis];
            let raw = (rel / 360.0).floor() as i32;
            if self.turn_sign >= 0.0 { raw } else { -raw }
        };
        RobotConfig {
            front,
            up,
            top,
            turn_j1: turn(0),
            turn_j4: turn(3),
            turn_j6: turn(5),
        }
    }

    /// 从 JSON 载入约定（约定文件格式见 `docs/config.md` §4）。
    ///
    /// ```json
    /// {
    ///   "front_j1_range": [-90.0, 90.0],
    ///   "up_j3_sign": 1.0,
    ///   "top_j5_sign": 1.0,
    ///   "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ///   "turn_sign": 1.0,
    ///   "calibrated": false
    /// }
    /// ```
    ///
    /// **缺 `calibrated` 或 `calibrated: false` ⇒ 载入的约定仍标记 synthetic**
    /// （未与 ROBOGUIDE 对拍）。只有显式写 `"calibrated": true` 才解除标记——
    /// 「解除了」是一个需要证据的断言，不是默认值。
    pub fn from_json(text: &str) -> Result<ConfigConvention, ConfigError> {
        let doc: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ConfigError::BadConvention(e.to_string()))?;
        let bad = |m: String| ConfigError::BadConvention(m);
        let num = |key: &str| -> Result<f64, ConfigError> {
            doc.get(key)
                .and_then(|v| v.as_f64())
                .ok_or_else(|| bad(format!("missing or non-numeric '{key}'")))
        };
        let front = doc
            .get("front_j1_range")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 2)
            .ok_or_else(|| bad("'front_j1_range' must be [lo, hi]".to_string()))?;
        let lo = front[0]
            .as_f64()
            .ok_or_else(|| bad("'front_j1_range[0]' must be a number".to_string()))?;
        let hi = front[1]
            .as_f64()
            .ok_or_else(|| bad("'front_j1_range[1]' must be a number".to_string()))?;
        let zeros = doc
            .get("turn_zero_deg")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 6)
            .ok_or_else(|| bad("'turn_zero_deg' must have 6 numbers".to_string()))?;
        let mut turn_zero_deg = [0.0f64; 6];
        for (i, v) in zeros.iter().enumerate() {
            turn_zero_deg[i] = v
                .as_f64()
                .ok_or_else(|| bad(format!("'turn_zero_deg[{i}]' must be a number")))?;
        }
        let calibrated = doc
            .get("calibrated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(ConfigConvention {
            front_j1_range: (lo, hi),
            up_j3_sign: num("up_j3_sign")?,
            top_j5_sign: num("top_j5_sign")?,
            turn_zero_deg,
            turn_sign: num("turn_sign")?,
            synthetic: !calibrated,
        })
    }
}

/// 按解支（三个字母）挑解的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigSelection {
    /// 请求的构型。
    pub requested: RobotConfig,
    /// 落在同一支的解（按残差升序）。
    pub in_branch: Vec<IkSolution>,
    /// 不在同一支的解 + 各自推导出的构型（让人看见「被过滤掉了什么」）。
    pub other_branches: Vec<(IkSolution, RobotConfig)>,
    /// 这套约定是不是合成值（`true` = 未与 ROBOGUIDE 对拍）。
    pub convention_synthetic: bool,
}

impl ConfigSelection {
    /// 请求的支里是否找到了解。
    pub fn found(&self) -> bool {
        !self.in_branch.is_empty()
    }

    /// 首选解（同一支里残差最小的那个）。
    pub fn selected(&self) -> Option<&IkSolution> {
        self.in_branch.first()
    }
}

/// 按解支挑解：**只比三个字母**（F/N·U/D·T/B）。
///
/// - turn 数（J1/J4/J6 的整圈偏移）不参与筛选：IK 解的关节角已归一化到 (−180,180]，
///   turn 是控制器侧的整圈标签，不是解的区分维度。
/// - 筛选依赖 [`ConfigConvention`]——**它必须显式给**；`synthetic = true` 时调用方
///   必须把「未对拍」一起往外带（本函数把标记带在 [`ConfigSelection::convention_synthetic`]）。
/// - 被过滤掉的解也会一并返回（带各自构型）：不藏。
pub fn select_by_branch(
    solutions: &[IkSolution],
    requested: &RobotConfig,
    convention: &ConfigConvention,
) -> ConfigSelection {
    let mut in_branch: Vec<IkSolution> = Vec::new();
    let mut other_branches: Vec<(IkSolution, RobotConfig)> = Vec::new();
    for sol in solutions {
        let cfg = convention.derive(&sol.joints);
        if requested.same_branch(&cfg) {
            in_branch.push(sol.clone());
        } else {
            other_branches.push((sol.clone(), cfg));
        }
    }
    in_branch.sort_by(|a, b| {
        a.pos_err_mm
            .partial_cmp(&b.pos_err_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                a.ori_err_deg
                    .partial_cmp(&b.ori_err_deg)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });
    other_branches.sort_by(|a, b| {
        a.0.pos_err_mm
            .partial_cmp(&b.0.pos_err_mm)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    ConfigSelection {
        requested: *requested,
        in_branch,
        other_branches,
        convention_synthetic: convention.synthetic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_and_lowercase_forms() {
        let a = RobotConfig::parse("N U T, 0, 0, 0").expect("canonical");
        assert!(!a.front && a.up && a.top);
        assert_eq!((a.turn_j1, a.turn_j4, a.turn_j6), (0, 0, 0));
        assert_eq!(a.to_string_canonical(), "N U T, 0, 0, 0");

        let b = RobotConfig::parse("f d b, -1, 0, 2").expect("lowercase + negatives");
        assert!(b.front && !b.up && !b.top);
        assert_eq!(b.turn_deltas(&a), [-1, 0, 2]);
        assert_eq!(b.to_string_canonical(), "F D B, -1, 0, 2");
    }

    #[test]
    fn rejects_malformed_strings_with_reasons() {
        assert!(matches!(RobotConfig::parse(""), Err(ConfigError::Empty)));
        assert!(matches!(
            RobotConfig::parse("X U T, 0, 0, 0"),
            Err(ConfigError::BadArm(_))
        ));
        assert!(matches!(
            RobotConfig::parse("N U, 0, 0, 0"),
            Err(ConfigError::BadArm(_))
        ));
        assert!(matches!(
            RobotConfig::parse("N U T, 0, 0"),
            Err(ConfigError::BadTurn(_))
        ));
        assert!(matches!(
            RobotConfig::parse("N U T, 0, 0, 0, 0"),
            Err(ConfigError::BadTurn(_))
        ));
        assert!(matches!(
            RobotConfig::parse("N U T, a, 0, 0"),
            Err(ConfigError::BadTurn(_))
        ));
    }

    #[test]
    fn branch_and_turns_are_compared_separately() {
        let a = RobotConfig::parse("N U T, 0, 0, 0").unwrap();
        let b = RobotConfig::parse("N U T, 1, 0, 0").unwrap();
        let c = RobotConfig::parse("F U T, 0, 0, 0").unwrap();
        assert!(a.same_branch(&b), "turn 不同仍是同一支");
        assert!(!a.same_all(&b));
        assert!(!a.same_branch(&c));
        assert_eq!(b.turn_deltas(&a), [1, 0, 0]);
        assert!(a.same_all(&RobotConfig::parse("n u t, 0, 0, 0").unwrap()));
    }

    #[test]
    fn synthetic_convention_derives_and_is_marked_synthetic() {
        let conv = ConfigConvention::synthetic_default();
        assert!(conv.synthetic, "默认约定必须自带「未校准」标记");

        // J1=0（在 -90..90 内）⇒ F；J3≥0 ⇒ U；J5≥0 ⇒ T
        let c = conv.derive(&[0.0, 0.0, 10.0, 0.0, 20.0, 0.0]);
        assert!(c.front && c.up && c.top, "{c}");

        // J1=120 ⇒ N；J3<0 ⇒ D；J5<0 ⇒ B
        let c = conv.derive(&[120.0, 0.0, -10.0, 0.0, -20.0, 0.0]);
        assert!(!c.front && !c.up && !c.top, "{c}");
    }

    #[test]
    fn turns_come_from_angle_multiples() {
        let conv = ConfigConvention::synthetic_default();
        let c = conv.derive(&[360.0, 0.0, 0.0, 720.0, 0.0, -360.0]);
        assert_eq!((c.turn_j1, c.turn_j4, c.turn_j6), (1, 2, -1));
        // 负角度：floor 到更小的整数（-1° ⇒ turn -1）
        let c = conv.derive(&[-1.0, 0.0, 0.0, -1.0, 0.0, -1.0]);
        assert_eq!((c.turn_j1, c.turn_j4, c.turn_j6), (-1, -1, -1));
    }

    #[test]
    fn convention_parameters_actually_change_the_answer() {
        let mut conv = ConfigConvention::synthetic_default();
        let j = [30.0, 0.0, 5.0, 0.0, 5.0, 0.0];
        assert!(conv.derive(&j).front);
        // 把「F 区间」挪到 (100, 200)，同一个角度就该变成 N
        conv.front_j1_range = (100.0, 200.0);
        assert!(!conv.derive(&j).front);
        // 反向符号
        conv.up_j3_sign = -1.0;
        conv.top_j5_sign = -1.0;
        let c = conv.derive(&j);
        assert!(!c.up && !c.top, "{c}");
    }

    fn sol(joints: [f64; 6], pos_err: f64) -> IkSolution {
        IkSolution {
            joints,
            pos_err_mm: pos_err,
            ori_err_deg: pos_err / 10.0,
            iterations: 1,
        }
    }

    #[test]
    fn select_by_branch_keeps_only_the_requested_branch() {
        let conv = ConfigConvention::synthetic_default();
        // 合成约定下：J1=0/J3≥0/J5≥0 ⇒ F U T；J1=120/J3<0/J5<0 ⇒ N D B
        let a = sol([0.0, 0.0, 10.0, 0.0, 20.0, 0.0], 0.5);
        let b = sol([120.0, 0.0, -10.0, 0.0, -20.0, 0.0], 0.2);
        let sols = vec![a.clone(), b.clone()];

        let want = RobotConfig::parse("F U T, 0, 0, 0").unwrap();
        let sel = select_by_branch(&sols, &want, &conv);
        assert!(sel.found(), "F U T 支里应当有解");
        assert_eq!(sel.in_branch.len(), 1);
        assert_eq!(sel.selected().unwrap().joints, a.joints);
        assert_eq!(sel.other_branches.len(), 1, "被过滤的解要一并报出来，不藏");
        assert_eq!(
            sel.other_branches[0].1,
            RobotConfig::parse("N D B, 0, 0, 0").unwrap()
        );
        assert!(sel.convention_synthetic, "合成约定必须自带未对拍标记");

        // 换一支：选中的应该是另一个解
        let want2 = RobotConfig::parse("N D B, 0, 0, 0").unwrap();
        let sel2 = select_by_branch(&sols, &want2, &conv);
        assert_eq!(sel2.selected().unwrap().joints, b.joints);
    }

    #[test]
    fn select_by_branch_reports_no_solution_in_branch() {
        let conv = ConfigConvention::synthetic_default();
        let sols = vec![sol([0.0, 0.0, 10.0, 0.0, 20.0, 0.0], 0.5)];
        // 请求一个不存在的支：不能报「可达」，要报「这一支里没有解」
        let want = RobotConfig::parse("F D B, 0, 0, 0").unwrap();
        let sel = select_by_branch(&sols, &want, &conv);
        assert!(!sel.found(), "F D B 支里没有解");
        assert!(sel.selected().is_none());
        assert_eq!(sel.other_branches.len(), 1, "被过滤的解仍然要报出来");
    }

    #[test]
    fn convention_json_needs_explicit_calibration() {
        let json = r#"{
            "front_j1_range": [-90.0, 90.0],
            "up_j3_sign": 1.0,
            "top_j5_sign": 1.0,
            "turn_zero_deg": [0,0,0,0,0,0],
            "turn_sign": 1.0
        }"#;
        let conv = ConfigConvention::from_json(json).expect("parse");
        assert!(conv.synthetic, "没写 calibrated ⇒ 仍然是未对拍");

        let calibrated = json.replace(
            "\"turn_sign\": 1.0",
            "\"turn_sign\": 1.0, \"calibrated\": true",
        );
        let conv2 = ConfigConvention::from_json(&calibrated).expect("parse");
        assert!(!conv2.synthetic, "显式 calibrated=true 才解除标记");

        // 缺字段必须点名，而不是默默用默认值
        let broken = r#"{"front_j1_range": [-90, 90], "up_j3_sign": 1.0, "top_j5_sign": 1.0, "turn_zero_deg": [0,0,0,0,0,0], "turn_sign": 1.0}"#
            .replace("\"top_j5_sign\": 1.0, ", "");
        match ConfigConvention::from_json(&broken) {
            Err(ConfigError::BadConvention(msg)) => {
                assert!(msg.contains("top_j5_sign"), "报错要点名缺哪个字段：{msg}")
            }
            other => panic!("expected BadConvention, got {other:?}"),
        }
    }
}
