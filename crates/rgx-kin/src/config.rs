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

/// 一个字母（F/N、U/D、T/B）的判定规则。
///
/// 形状是**数据拟合出来的**（2026-11-27 用 S4 的 51 姿实测数据反解）：
/// `gain·j[axis] (+ gain2·j[axis2]) > threshold` ⇒ 正支（F/U/T），否则反支（N/D/B）。
///
/// - **决定字母的轴不固定**：实测那台的 F/N 跟 **J5** 走（不是 J1）。
/// - **可能要两个轴一起看**：实测那台的 U/D 是 `j2 + j3 ≥ 90 ⇒ D`——平行连杆机器人的
///   J3 不等于肘角，U/D 是「有效肘角」的复合量，单轴规则解释不了（KC48 的 J3=0 却是 D）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LetterRule {
    /// 主项轴（0 = J1 … 5 = J6）。
    pub axis: usize,
    /// 主项增益（默认 1.0；−1 表示取负号）。
    pub gain: f64,
    /// 第二项轴（可选）。
    pub axis2: Option<usize>,
    /// 第二项增益。
    pub gain2: f64,
    /// 阈值：左端 > 阈值 ⇒ 正支。
    pub threshold: f64,
}

impl LetterRule {
    /// 单轴规则（`j[axis] > threshold`）。
    pub fn new(axis: usize, threshold: f64) -> LetterRule {
        LetterRule {
            axis,
            gain: 1.0,
            axis2: None,
            gain2: 0.0,
            threshold,
        }
    }

    /// 规则的左端值。
    pub fn value(&self, joints: &[f64; 6]) -> f64 {
        let mut v = self.gain * joints.get(self.axis).copied().unwrap_or(0.0);
        if let Some(a2) = self.axis2 {
            v += self.gain2 * joints.get(a2).copied().unwrap_or(0.0);
        }
        v
    }

    /// 这组关节角落在正支（F/U/T）吗？
    pub fn is_positive(&self, joints: &[f64; 6]) -> bool {
        self.value(joints) > self.threshold
    }

    /// 人读描述：`J5 > 0` / `(+ J2 + J3) > 90`。
    pub fn describe(&self) -> String {
        match self.axis2 {
            None => format!("J{} > {}", self.axis + 1, self.threshold),
            Some(a2) => {
                let main = if self.gain >= 0.0 {
                    format!("+ J{}", self.axis + 1)
                } else {
                    format!("- J{}", self.axis + 1)
                };
                let second = if self.gain2 >= 0.0 {
                    format!("+ J{}", a2 + 1)
                } else {
                    format!("- J{}", a2 + 1)
                };
                format!("({} {}) > {}", main, second, self.threshold)
            }
        }
    }
}

/// 推导构型所需的**机型约定**（全部显式，不给就报错）。
///
/// 每一项都对应一个「必须与 ROBOGUIDE 对拍」的自由度。`synthetic_default` 只用于
/// 合成夹具与单元测试。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfigConvention {
    /// F/N 的判定规则；`None` = **该字母未辨识**（数据不够）⇒ 不参与支比较。
    pub front: Option<LetterRule>,
    /// U/D 的判定规则；`None` = 未辨识 ⇒ 不参与支比较。
    pub up: Option<LetterRule>,
    /// T/B 的判定规则；`None` = 未辨识 ⇒ 不参与支比较。
    pub top: Option<LetterRule>,
    /// 每个关节角的 turn 零点（度）。
    pub turn_zero_deg: [f64; 6],
    /// turn 符号（FANUC 是右手系；这里显式给，避免和关节方向混在一起）。
    pub turn_sign: f64,
    /// 这套约定是**合成值**（`false` = 已与 ROBOGUIDE 对拍）。
    pub synthetic: bool,
}

impl ConfigConvention {
    /// **只给合成夹具/单测用**：`synthetic = true`，三个字母各按「对应轴的正负」
    /// 占位（**真实机型不一定是这个轴**——实测那台的 F/N 跟 J5 走，见拟合脚本）。
    pub fn synthetic_default() -> ConfigConvention {
        ConfigConvention {
            front: Some(LetterRule::new(0, 0.0)),
            up: Some(LetterRule::new(2, 0.0)),
            top: Some(LetterRule::new(4, 0.0)),
            turn_zero_deg: [0.0; 6],
            turn_sign: 1.0,
            synthetic: true,
        }
    }

    /// 关节角 → 构型。`synthetic` 为真时调用方必须把 `calibrated: false` 一起往外带。
    pub fn derive(&self, joints: &[f64; 6]) -> RobotConfig {
        let turn = |axis: usize| -> i32 {
            let rel = joints[axis] - self.turn_zero_deg[axis];
            // 整圈数取**最近整数**：关节角已归一化到 (−180,180]，用 floor 会把 −30° 算成
            // −1 圈（2026-11-27 用 S4 的实测数据抓到：控制器对 −30° 给的 turn 是 0）。
            let raw = (rel / 360.0).round() as i32;
            if self.turn_sign >= 0.0 { raw } else { -raw }
        };
        let (f, u, t) = self.derive_letters(joints);
        RobotConfig {
            front: f.unwrap_or(false),
            up: u.unwrap_or(false),
            top: t.unwrap_or(false),
            turn_j1: turn(0),
            turn_j4: turn(3),
            turn_j6: turn(5),
        }
    }

    /// 从 JSON 载入约定（约定文件格式见 `docs/config.md` §3）。
    ///
    /// ```json
    /// {
    ///   "front": {"axis": 5, "threshold": 0.0},
    ///   "up":    {"axis": 3, "threshold": 0.0},
    ///   "top":   {"axis": 5, "threshold": 0.0},
    ///   "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    ///   "turn_sign": 1.0,
    ///   "calibrated": false
    /// }
    /// ```
    ///
    /// - `axis` 是**关节号（1..6）**，不是下标（1 = J1）。
    /// - 缺字段就报错并点名（不默默用默认值）。
    ///
    /// **缺 `calibrated` 或 `calibrated: false` ⇒ 载入的约定仍标记 synthetic**
    /// （未与 ROBOGUIDE 对拍）。只有显式写 `"calibrated": true` 才解除标记——
    /// 「解除了」是一个需要证据的断言，不是默认值。
    pub fn from_json(text: &str) -> Result<ConfigConvention, ConfigError> {
        let doc: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ConfigError::BadConvention(e.to_string()))?;
        let bad = |m: String| ConfigError::BadConvention(m);
        // 每个字母一条规则。两种写法：
        //   扁平： {"axis": 5, "threshold": 0.0, "gain": 1.0, "axis2": 3, "gain2": 1.0}
        //   复合： {"terms": [[5, 1], [3, 1]], "threshold": 90.0}
        let rule = |name: &str| -> Result<Option<LetterRule>, ConfigError> {
            let Some(obj) = doc.get(name) else {
                return Err(bad(format!("missing '{name}' rule")));
            };
            if obj.is_null() {
                // null = 该字母未辨识（数据不够）⇒ 不参与支比较
                return Ok(None);
            }
            let threshold = obj
                .get("threshold")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| bad(format!("'{name}.threshold' must be a number")))?;
            let check_axis = |axis: usize| -> Result<usize, ConfigError> {
                if !(1..=6).contains(&axis) {
                    return Err(bad(format!("'{name}' axis must be 1..6, got {axis}")));
                }
                Ok(axis - 1)
            };
            if let Some(terms) = obj.get("terms").and_then(|v| v.as_array()) {
                if terms.is_empty() || terms.len() > 2 {
                    return Err(bad(format!(
                        "'{name}.terms' must have 1 or 2 [axis, gain] pairs"
                    )));
                }
                let mut parsed: Vec<(usize, f64)> = Vec::new();
                for t in terms {
                    let pair = t.as_array().ok_or_else(|| {
                        bad(format!("'{name}.terms' entries must be [axis, gain]"))
                    })?;
                    if pair.len() != 2 {
                        return Err(bad(format!("'{name}.terms' entries must be [axis, gain]")));
                    }
                    let axis = pair[0]
                        .as_u64()
                        .ok_or_else(|| bad(format!("'{name}.terms' axis must be 1..6")))?
                        as usize;
                    let gain = pair[1]
                        .as_f64()
                        .ok_or_else(|| bad(format!("'{name}.terms' gain must be a number")))?;
                    parsed.push((check_axis(axis)?, gain));
                }
                let (axis, gain) = parsed[0];
                let (axis2, gain2) = parsed.get(1).copied().unwrap_or((0, 0.0));
                return Ok(Some(LetterRule {
                    axis,
                    gain,
                    axis2: if parsed.len() > 1 { Some(axis2) } else { None },
                    gain2,
                    threshold,
                }));
            }
            let axis = obj
                .get("axis")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| bad(format!("'{name}.axis' must be a joint number 1..6")))?
                as usize;
            let gain = obj.get("gain").and_then(|v| v.as_f64()).unwrap_or(1.0);
            let axis2 = obj
                .get("axis2")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize);
            let gain2 = obj.get("gain2").and_then(|v| v.as_f64()).unwrap_or(1.0);
            Ok(Some(LetterRule {
                axis: check_axis(axis)?,
                gain,
                axis2: match axis2 {
                    Some(a) => Some(check_axis(a)?),
                    None => None,
                },
                gain2,
                threshold,
            }))
        };
        let front = rule("front")?;
        let up = rule("up")?;
        let top = rule("top")?;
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
        let turn_sign = doc
            .get("turn_sign")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| bad("'turn_sign' must be a number".to_string()))?;
        let calibrated = doc
            .get("calibrated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(ConfigConvention {
            front,
            up,
            top,
            turn_zero_deg,
            turn_sign,
            synthetic: !calibrated,
        })
    }

    /// 关节角 → 三个字母（每个字母 `None` = 该字母未辨识/无规则）。
    pub fn derive_letters(&self, joints: &[f64; 6]) -> (Option<bool>, Option<bool>, Option<bool>) {
        (
            self.front.map(|r| r.is_positive(joints)),
            self.up.map(|r| r.is_positive(joints)),
            self.top.map(|r| r.is_positive(joints)),
        )
    }

    /// 哪些字母是**已知**的（参与支比较）。
    pub fn known_letters(&self) -> [bool; 3] {
        [self.front.is_some(), self.up.is_some(), self.top.is_some()]
    }

    /// 支比较：**只比已知的字母**（未辨识的字母不参与，也不算不匹配）。
    pub fn branch_matches(&self, requested: &RobotConfig, joints: &[f64; 6]) -> bool {
        let got = self.derive_letters(joints);
        let want = (requested.front, requested.up, requested.top);
        let pairs = [(got.0, want.0), (got.1, want.1), (got.2, want.2)];
        for (g, w) in pairs {
            if let Some(g) = g
                && g != w
            {
                return false;
            }
        }
        true
    }

    /// 为「请求的这一支」造一颗**种子关节角**（度）。
    ///
    /// 用途：IK 的确定性网格种子只有 `max_seeds` 个（默认 8），在多解机器上常够不到
    /// 目标支；先按支造一颗种子，IK 就从目标支附近起步。
    ///
    /// - 每条规则只动它的**主项轴**（两轴规则用第一项近似）。
    /// - 请求的 turn（J1/J4/J6 整圈）会加到对应轴上。
    /// - 两条规则抢同一个轴且方向相反 ⇒ 后写的赢，并在 notes 里点名。
    pub fn seed_for_branch(&self, requested: &RobotConfig) -> ([f64; 6], Vec<String>) {
        let mut joints = [0.0f64; 6];
        let mut notes = Vec::new();
        let rules = [
            ("F/N", self.front.as_ref(), requested.front),
            ("U/D", self.up.as_ref(), requested.up),
            ("T/B", self.top.as_ref(), requested.top),
        ];
        for (name, rule, want_positive) in rules {
            let Some(rule) = rule else { continue };
            let delta = 30.0_f64; // 离阈值 30°：够 DLS 起步，又不至于太远
            let want_value = if want_positive {
                rule.threshold + delta
            } else {
                rule.threshold - delta
            };
            let gain = if rule.gain.abs() > 1e-9 {
                rule.gain
            } else {
                1.0
            };
            let value = want_value / gain;
            if joints[rule.axis].abs() > 1e-9 && (joints[rule.axis] > 0.0) != (value > 0.0) {
                notes.push(format!(
                    "{name} 与另一条规则争 J{}（后者赢）",
                    rule.axis + 1
                ));
            }
            joints[rule.axis] = value;
        }
        for (axis, turn) in [
            (0usize, requested.turn_j1),
            (3usize, requested.turn_j4),
            (5usize, requested.turn_j6),
        ] {
            if turn != 0 {
                joints[axis] += turn as f64 * 360.0;
            }
        }
        (joints, notes)
    }

    /// 人读一行（CLI 与日志用）：`F/N ← J5 > 0` 这种。
    pub fn describe(&self) -> String {
        let one = |r: &Option<LetterRule>| match r {
            Some(rule) => rule.describe(),
            None => "未辨识".to_string(),
        };
        format!(
            "F/N ← {}；U/D ← {}；T/B ← {}",
            one(&self.front),
            one(&self.up),
            one(&self.top)
        )
    }
}

/// 同支多解的**择一规则**（只在残差同族、即数值噪声量级时才起作用）。
///
/// 规则都是「不看教点」的确定性规则——真机上我们不知道教点的关节角，
/// 只能靠**物理上说得通的偏好**来选。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TieBreak {
    /// 离零位更近（欧氏距离，360 周期取最短）：零位是中立姿态，控制器教的解通常离它更近。
    Neutral,
    /// 各轴绝对值之和最小：另一种「靠近零位」的写法（逐轴和，不是欧氏距离）。
    MinAbsSum,
}

impl TieBreak {
    /// CLI/脚本用的名字（`neutral` / `min-abs`）。
    pub fn as_str(self) -> &'static str {
        match self {
            TieBreak::Neutral => "neutral",
            TieBreak::MinAbsSum => "min-abs",
        }
    }

    /// 从名字解析（大小写不敏感）。
    pub fn parse(text: &str) -> Option<TieBreak> {
        match text.trim().to_ascii_lowercase().as_str() {
            "neutral" => Some(TieBreak::Neutral),
            "min-abs" | "min_abs" | "minabs" => Some(TieBreak::MinAbsSum),
            _ => None,
        }
    }

    /// 择一用的「离中性姿态有多近」（越小越近）。
    fn score(self, joints: &[f64; 6]) -> f64 {
        match self {
            TieBreak::Neutral => neutral_distance(joints),
            TieBreak::MinAbsSum => joints.iter().map(|j| j.abs()).sum(),
        }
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

/// 关节角到零位的距离（度，360 周期取最短）。
fn neutral_distance(joints: &[f64; 6]) -> f64 {
    joints
        .iter()
        .map(|j| {
            let d = j.rem_euclid(360.0);
            if d > 180.0 { 360.0 - d } else { d }
        })
        .map(|d| d * d)
        .sum::<f64>()
        .sqrt()
}

/// 同支多解时的确定性择一。
///
/// 1. **残差差得超过容差**（1e-4 mm / 1e-4 deg）⇒ 残差小的赢；
/// 2. 残差在容差内（同一族解的数值噪声）⇒ **按择一规则**（默认：离零位更近）：零位是
///    中立姿态，控制器教的解通常离它更近（同支多解的肩肘换边就是靠这条区分）；
/// 3. 还一样 ⇒ 逐轴比关节角（保证完全确定的次序）。
fn cmp_solutions(a: &IkSolution, b: &IkSolution, tie: TieBreak) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if (a.pos_err_mm - b.pos_err_mm).abs() > 1e-4 {
        return a
            .pos_err_mm
            .partial_cmp(&b.pos_err_mm)
            .unwrap_or(Ordering::Equal);
    }
    if (a.ori_err_deg - b.ori_err_deg).abs() > 1e-4 {
        return a
            .ori_err_deg
            .partial_cmp(&b.ori_err_deg)
            .unwrap_or(Ordering::Equal);
    }
    tie.score(&a.joints)
        .partial_cmp(&tie.score(&b.joints))
        .unwrap_or(Ordering::Equal)
        .then_with(|| {
            for i in 0..6 {
                let c = a.joints[i]
                    .partial_cmp(&b.joints[i])
                    .unwrap_or(Ordering::Equal);
                if c != Ordering::Equal {
                    return c;
                }
            }
            Ordering::Equal
        })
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
    select_by_branch_with(solutions, requested, convention, TieBreak::Neutral)
}

/// 同 [`select_by_branch`]，但择一规则可指定（真机上做 A/B 用）。
pub fn select_by_branch_with(
    solutions: &[IkSolution],
    requested: &RobotConfig,
    convention: &ConfigConvention,
    tie: TieBreak,
) -> ConfigSelection {
    let mut in_branch: Vec<IkSolution> = Vec::new();
    let mut other_branches: Vec<(IkSolution, RobotConfig)> = Vec::new();
    for sol in solutions {
        let cfg = convention.derive(&sol.joints);
        if convention.branch_matches(requested, &sol.joints) {
            in_branch.push(sol.clone());
        } else {
            other_branches.push((sol.clone(), cfg));
        }
    }
    in_branch.sort_by(|a, b| cmp_solutions(a, b, tie));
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

        // 合成占位：F/N ← J1>0；U/D ← J3>0；T/B ← J5>0
        let c = conv.derive(&[10.0, 0.0, 10.0, 0.0, 20.0, 0.0]);
        assert!(c.front && c.up && c.top, "{c}");

        // J1=0 ⇒ N（阈值是「>」不是「>=」）；J3<0 ⇒ D；J5<0 ⇒ B
        let c = conv.derive(&[0.0, 0.0, -10.0, 0.0, -20.0, 0.0]);
        assert!(!c.front && !c.up && !c.top, "{c}");
    }

    #[test]
    fn turns_come_from_angle_multiples() {
        let conv = ConfigConvention::synthetic_default();
        let c = conv.derive(&[360.0, 0.0, 0.0, 720.0, 0.0, -360.0]);
        assert_eq!((c.turn_j1, c.turn_j4, c.turn_j6), (1, 2, -1));
        // 负角度：取**最近整数**（−1° ⇒ turn 0，不是 floor 的 −1）
        // （S4 的 42 姿实测：控制器对 −30° 给的 turn 就是 0，floor 会错报 −1）
        let c = conv.derive(&[-1.0, 0.0, 0.0, -1.0, 0.0, -1.0]);
        assert_eq!((c.turn_j1, c.turn_j4, c.turn_j6), (0, 0, 0));
        let c = conv.derive(&[-30.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(c.turn_j1, 0, "−30° 不是 −1 圈");
    }

    #[test]
    fn convention_parameters_actually_change_the_answer() {
        let mut conv = ConfigConvention::synthetic_default();
        let j = [30.0, 0.0, 5.0, 0.0, 5.0, 0.0];
        assert!(conv.derive(&j).front);
        // 把阈值挪到 50：同一个角度就该变成 N
        conv.front = Some(LetterRule::new(0, 50.0));
        assert!(!conv.derive(&j).front);
        // 换轴：F/N 改由 J5 决定（实测那台机器就是这样）
        conv.front = Some(LetterRule::new(4, 0.0));
        assert!(conv.derive(&j).front, "J5=5 > 0 ⇒ F");
        // 反向阈值
        conv.up = Some(LetterRule::new(2, 10.0));
        conv.top = Some(LetterRule::new(4, 10.0));
        let c = conv.derive(&j);
        assert!(!c.up && !c.top, "{c}");
    }

    #[test]
    fn two_axis_rules_capture_composite_letters() {
        // 实测那台的 U/D：j2 + j3 ≥ 90 ⇒ D ⇒ 「U」这一支是 -(j2+j3) > -90
        let mut conv = ConfigConvention::synthetic_default();
        conv.up = Some(LetterRule {
            axis: 1,
            gain: -1.0,
            axis2: Some(2),
            gain2: -1.0,
            threshold: -90.0,
        });
        // j2=+30, j3=+60 ⇒ 90 ⇒ D
        let c = conv.derive(&[0.0, 30.0, 60.0, 0.0, 0.0, 0.0]);
        assert!(!c.up, "{c}");
        // j2=+30, j3=+30 ⇒ 60 ⇒ U
        let c = conv.derive(&[0.0, 30.0, 30.0, 0.0, 0.0, 0.0]);
        assert!(c.up, "{c}");
        // j2=+145, j3=0 ⇒ 145 ⇒ D（单轴 j3 规则会判成 U）
        let c = conv.derive(&[0.0, 145.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(!c.up, "{c}");
    }

    #[test]
    fn convention_json_accepts_the_terms_form() {
        // 拟合脚本对「两轴带符号和」的输出形态：{"terms": [[axis, gain], ...], "threshold": t}
        let json = r#"{
            "front": {"axis": 5, "threshold": 0.0},
            "up": {"terms": [[2, -1], [3, -1]], "threshold": -90.0},
            "top": {"axis": 5, "threshold": 0.0},
            "turn_zero_deg": [0,0,0,0,0,0],
            "turn_sign": 1.0
        }"#;
        let conv = ConfigConvention::from_json(json).expect("parse");
        let up = conv.up.expect("up rule");
        assert_eq!(up.axis, 1);
        assert_eq!(up.gain, -1.0);
        assert_eq!(up.axis2, Some(2));
        assert_eq!(up.gain2, -1.0);
        // j2=+30, j3=+60 ⇒ -(90) > -90 为假 ⇒ D
        assert!(!conv.derive(&[0.0, 30.0, 60.0, 0.0, 0.0, 0.0]).up);
        // j2=+30, j3=+30 ⇒ -(60) > -90 ⇒ U
        assert!(conv.derive(&[0.0, 30.0, 30.0, 0.0, 0.0, 0.0]).up);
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
        // 合成约定下：J1>0 ⇒ F、J3>0 ⇒ U、J5>0 ⇒ T
        let a = sol([0.0, 0.0, 10.0, 0.0, 20.0, 0.0], 0.5); // → N U T
        let b = sol([120.0, 0.0, -10.0, 0.0, -20.0, 0.0], 0.2); // → F D B
        let sols = vec![a.clone(), b.clone()];

        let want = RobotConfig::parse("N U T, 0, 0, 0").unwrap();
        let sel = select_by_branch(&sols, &want, &conv);
        assert!(sel.found(), "N U T 支里应当有解");
        assert_eq!(sel.in_branch.len(), 1);
        assert_eq!(sel.selected().unwrap().joints, a.joints);
        assert_eq!(sel.other_branches.len(), 1, "被过滤的解要一并报出来，不藏");
        assert_eq!(
            sel.other_branches[0].1,
            RobotConfig::parse("F D B, 0, 0, 0").unwrap()
        );
        assert!(sel.convention_synthetic, "合成约定必须自带未对拍标记");

        // 换一支：选中的应该是另一个解
        let want2 = RobotConfig::parse("F D B, 0, 0, 0").unwrap();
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
            "front": {"axis": 5, "threshold": 0.0},
            "up": {"axis": 3, "threshold": 0.0},
            "top": {"axis": 5, "threshold": 0.0},
            "turn_zero_deg": [0,0,0,0,0,0],
            "turn_sign": 1.0
        }"#;
        let conv = ConfigConvention::from_json(json).expect("parse");
        assert!(conv.synthetic, "没写 calibrated ⇒ 仍然是未对拍");
        // axis 是**关节号**（1..6）：5 ⇒ J5
        assert_eq!(conv.front.expect("front rule").axis, 4);
        assert_eq!(conv.up.expect("up rule").axis, 2);
        assert!(
            conv.describe().contains("F/N ← J5 > 0"),
            "{}",
            conv.describe()
        );

        let calibrated = json.replace(
            "\"turn_sign\": 1.0",
            "\"turn_sign\": 1.0, \"calibrated\": true",
        );
        let conv2 = ConfigConvention::from_json(&calibrated).expect("parse");
        assert!(!conv2.synthetic, "显式 calibrated=true 才解除标记");

        // 缺字段必须点名，而不是默默用默认值
        let broken = r#"{"front": {"axis": 5, "threshold": 0.0}, "up": {"axis": 3, "threshold": 0.0}, "top": {"axis": 5, "threshold": 0.0}, "turn_zero_deg": [0,0,0,0,0,0], "turn_sign": 1.0}"#
            .replace("\"top\": {\"axis\": 5, \"threshold\": 0.0}, ", "");
        match ConfigConvention::from_json(&broken) {
            Err(ConfigError::BadConvention(msg)) => {
                assert!(msg.contains("'top'"), "报错要点名缺哪个字段：{msg}")
            }
            other => panic!("expected BadConvention, got {other:?}"),
        }
    }
}
