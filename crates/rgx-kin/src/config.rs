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

    /// 从控制器打包的 `config_data` 整数解码构型（2026-12-15 E553/E2a 实测位域）。
    ///
    /// 位域口径（与 KAREL `CONFIG` / `POS(...).config_data` 实测一致）：
    ///
    /// - 高字节：`bit31 = F/N`（F=1、N=0）、`bit29 = U/D`（U=1、D=0）、`bit28 = T/B`（T=1、B=0）；
    /// - turn 槽：J1/J4/J6 各占 8 位有符号补码槽 `bits0..7`、`bits8..15`、`bits16..23`
    ///   （+1 = `0x0000_0001/0x0000_0100/0x0001_0000`，−1 = `0x0000_00ff/0x0000_ff00/0x00ff_0000`）；
    /// - 其余位（bit30、bits24..27）当前实测恒 0，按保留位 fail-closed 报错。
    ///
    /// 文本 `parse` 行为不变；本方法只负责整数打包表示 ↔ [`RobotConfig`]。
    pub fn from_config_data(data: i32) -> Result<RobotConfig, ConfigError> {
        let bits = data as u32;
        const KNOWN_MASK: u32 = 0xB0FF_FFFF;
        let reserved = bits & !KNOWN_MASK;
        if reserved != 0 {
            return Err(ConfigError::BadConfigData(format!(
                "config_data 0x{data:08X} has reserved/unexpected bits 0x{reserved:08X}"
            )));
        }
        let turn = |shift: u32| -> i32 { (((bits >> shift) & 0xFF) as u8 as i8) as i32 };
        Ok(RobotConfig {
            front: bits & (1 << 31) != 0,
            up: bits & (1 << 29) != 0,
            top: bits & (1 << 28) != 0,
            turn_j1: turn(0),
            turn_j4: turn(8),
            turn_j6: turn(16),
        })
    }

    /// 打包成控制器 `config_data` 整数（与 [`RobotConfig::from_config_data`] 互逆）。
    ///
    /// turn 超出有符号 8 位槽范围 `-128..=127` ⇒ `BadConfigData`（不截断/不回绕）。
    pub fn to_config_data(&self) -> Result<i32, ConfigError> {
        let enc = |value: i32, name: &str| -> Result<u32, ConfigError> {
            let signed = i8::try_from(value).map_err(|_| {
                ConfigError::BadConfigData(format!(
                    "{name} turn {value} out of signed 8-bit range (-128..=127)"
                ))
            })?;
            Ok((signed as u8) as u32)
        };
        let mut bits: u32 = 0;
        if self.front {
            bits |= 1 << 31;
        }
        if self.up {
            bits |= 1 << 29;
        }
        if self.top {
            bits |= 1 << 28;
        }
        bits |= enc(self.turn_j1, "J1")?;
        bits |= enc(self.turn_j4, "J4")? << 8;
        bits |= enc(self.turn_j6, "J6")? << 16;
        Ok(bits as i32)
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
    /// `config_data` 整数位域不合法（保留位非 0 / turn 超出有符号 8 位槽）。
    BadConfigData(String),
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
            ConfigError::BadConfigData(msg) => write!(f, "bad config_data: {msg}"),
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
    /// **几何量名**（可选）：这条规则不是「关节角的线性组合 > 阈值」，
    /// 而是「模型提供的某个**机构量** > 阈值」（如 U/D 的 `elbow_angle_deg`）。
    ///
    /// 为什么需要：FANUC 的 U/D 在这台机器上本质是**机构**决定的（有效肘角朝哪边），
    /// 用关节角的线性组合 + 拟合阈值表达 ⇒ 阈值是从 3 个 D 样本拟合的 ⇒ 留出验证只过 11/13；
    /// 换成机构量后阈值是**结构零**（两向量共线）⇒ **零拟合参数** ⇒ 留出天然成立。
    ///
    /// `None` = 线性形式（默认，行为不变）。
    pub quantity: Option<Quantity>,
    /// **死区半宽**（度）：`|值 − 阈值| ≤ deadband_deg` ⇒ 这个字母**不确定**。
    ///
    /// 为什么需要：真机上「阈值正好在 0」的字母（如 F/N ← `J5 > 0`）在 `J5 ≈ 0`
    /// 处是**刀锋**——教点的 `J5 = 0` 与 IK 解的 `J5 = +0.0001°` 会分到两支，
    /// 真解被**支过滤**扔掉（真机 51 姿：8 行栽在这）。
    /// 死区把这个刀锋变成「不确定 ⇒ 两支都收」，让择一/IK 去处理。
    pub deadband_deg: f64,
}

/// 构型约定可以引用的**机构量**（几何量名 ⇒ 枚举；不认识的名字一律报错，不猜）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    /// 有效肘角（度）：臂平面内「上臂向量（基座原点 → 肘）」与「前臂向量（肘 → 腕心）」
    /// 的有符号夹角（逆时针为正）。用于 FANUC 的 **U/D**（腕朝上/朝下）。
    ElbowAngleDeg,
    /// 腕心的**径向 x**（mm，臂架系 = 去掉 J1 回转）。用于 FANUC 的 **T/B**：
    /// 2026-12-12 真机 12 点 + 边界：`>0 ⇒ T`、`<0 ⇒ B`（零点 = 腕心穿过 J1 轴平面）。
    WristXmm,
}

impl Quantity {
    /// 人读/JSON 用的名字。
    pub fn as_str(self) -> &'static str {
        match self {
            Quantity::ElbowAngleDeg => "elbow_angle_deg",
            Quantity::WristXmm => "wrist_x_mm",
        }
    }

    /// 从名字解析（不认识 ⇒ `None` ⇒ 调用方报错，不猜）。
    pub fn parse(name: &str) -> Option<Quantity> {
        match name.trim().to_ascii_lowercase().as_str() {
            "elbow_angle_deg" | "elbow-angle-deg" | "elbowangle" => Some(Quantity::ElbowAngleDeg),
            "wrist_x_mm" | "wrist-x-mm" | "wristx" => Some(Quantity::WristXmm),
            _ => None,
        }
    }
}

/// 一个字母的判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LetterVerdict {
    /// 正支（F / U / T）。
    Positive,
    /// 反支（N / D / B）。
    Negative,
    /// **死区内**：不确定（不参与支比较 ⇒ 两支都收）。
    Indeterminate,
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
            quantity: None,
            deadband_deg: 0.0,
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
    ///
    /// 死区内（`Indeterminate`）算**反支**——这是「非支比较」用途下的保守取值；
    /// 支比较请走 [`LetterRule::judge`]（死区内不判不匹配）。
    pub fn is_positive(&self, joints: &[f64; 6]) -> bool {
        self.judge(joints) == LetterVerdict::Positive
    }

    /// 三态判定：正支 / 反支 / **死区内（不确定）**。
    pub fn judge(&self, joints: &[f64; 6]) -> LetterVerdict {
        self.judge_with(joints, None)
    }

    /// 三态判定（带模型）：几何量形式的规则需要模型给量。
    ///
    /// 模型给不出这个量（没实现 / 名字不认识）⇒ 判成**不确定**（不参与支比较），
    /// 而不是猜一个方向 —— 猜错会把真解过滤掉。
    pub fn judge_with(
        &self,
        joints: &[f64; 6],
        model: Option<&dyn crate::fk::KinematicModel>,
    ) -> LetterVerdict {
        let v = match &self.quantity {
            None => self.value(joints),
            Some(name) => {
                let Some(m) = model else {
                    return LetterVerdict::Indeterminate;
                };
                let Some(value) = m.geometry(name.as_str(), joints) else {
                    return LetterVerdict::Indeterminate;
                };
                // 几何量也可以取负：如 U/D 的 `elbow_angle_deg < 0 ⇒ U`，
                // 用 `gain = -1` 把「小于阈值」折成判断器的「> 阈值」形态。
                self.gain * value
            }
        };
        if v > self.threshold + self.deadband_deg {
            LetterVerdict::Positive
        } else if v < self.threshold - self.deadband_deg {
            LetterVerdict::Negative
        } else {
            LetterVerdict::Indeterminate
        }
    }

    /// 人读描述：`J5 > 0` / `(+ J2 + J3) > 90` / `elbow_angle_deg > 0`（带死区时补 `±ε`）。
    pub fn describe(&self) -> String {
        if let Some(q) = self.quantity {
            let base = if (self.gain + 1.0).abs() < f64::EPSILON {
                format!("-{} > {}", q.as_str(), self.threshold)
            } else if (self.gain - 1.0).abs() < f64::EPSILON {
                format!("{} > {}", q.as_str(), self.threshold)
            } else {
                format!("{}·{} > {}", self.gain, q.as_str(), self.threshold)
            };
            return if self.deadband_deg > 0.0 {
                format!("{base} ±{}°", self.deadband_deg)
            } else {
                base
            };
        }
        let base = match self.axis2 {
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
        };
        if self.deadband_deg > 0.0 {
            format!("{base} ±{}°", self.deadband_deg)
        } else {
            base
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
    /// 这套约定**未与 ROBOGUIDE 对拍**（`false` = 已对拍）。
    ///
    /// ⚠ 语义是「没验过」，**不是**「编造的」：从真实数据拟合但证据不足的约定
    /// 也是 `synthetic = true`，同时 `source = Fitted`。两者别混。
    pub synthetic: bool,
    /// 这套约定**从哪来**（`Synthetic` = 代码里的占位默认值；`Fitted` = 从样本拟合；
    /// `Calibrated` = 拟合且证据充分、已对拍）。
    ///
    /// 为什么需要单独的字段：`synthetic` 只有两态，而「来源」有三态——
    /// 把「拟合出来但没对拍」显示成「合成」是**误导**（2026-12-01 在
    /// `rgx kin cfit` 的端到端测试里抓到）。
    pub source: ConventionSource,
}

/// 约定的来源（三态；见 [`ConfigConvention::source`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConventionSource {
    /// 代码里的占位默认值（[`ConfigConvention::synthetic_default`]）——**不是**数据。
    Synthetic,
    /// 从 `(关节角, 构型串)` 样本拟合出来的（可能证据不足 ⇒ `calibrated: false`）。
    Fitted,
    /// 拟合 + 证据充分 + 留出过关 ⇒ 已与控制器对拍。
    Calibrated,
}

impl ConventionSource {
    /// JSON/人读用的名字。
    pub fn as_str(self) -> &'static str {
        match self {
            ConventionSource::Synthetic => "synthetic_default",
            ConventionSource::Fitted => "fitted_from_samples",
            ConventionSource::Calibrated => "calibrated",
        }
    }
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
            source: ConventionSource::Synthetic,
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

    /// 同 [`ConfigConvention::derive`]，但**带模型**（几何量规则用得上）。
    ///
    /// `model = None` 时几何量字母判成**不确定 ⇒ 反支**（与 [`Self::derive`] 一致），
    /// 不会静默给出错误字母：调用方应当准备好模型，或接受「该字母未辨识」的语义。
    pub fn derive_with_model(
        &self,
        joints: &[f64; 6],
        model: Option<&dyn crate::fk::KinematicModel>,
    ) -> RobotConfig {
        let turn = |axis: usize| -> i32 {
            let rel = joints[axis] - self.turn_zero_deg[axis];
            let raw = (rel / 360.0).round() as i32;
            if self.turn_sign >= 0.0 { raw } else { -raw }
        };
        let (f, u, t) = self.derive_letters_with_model(joints, model);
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
    /// **缺 `calibrated` 或 `calibrated: false` ⇒ 载入的约定仍标记 `synthetic`**
    /// （语义 = **未与 ROBOGUIDE 对拍**，不是「人工编造」）。只有显式写
    /// `"calibrated": true` 才解除标记——「解除了」是需要证据的断言，不是默认值。
    ///
    /// ⚠ **`synthetic` 与「这条约定是不是拟合出来的」是两件事**（2026-12-01 修）：
    /// 从真实数据拟合出来、但证据不够的约定（`calibrated: false`）**仍然是拟合产物**，
    /// 把它显示成 `synthetic` 会让人误以为那些规则是占位编的。区分用 [`ConfigConvention::source`]。
    pub fn from_json(text: &str) -> Result<ConfigConvention, ConfigError> {
        let doc: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ConfigError::BadConvention(e.to_string()))?;
        let bad = |m: String| ConfigError::BadConvention(m);
        if !doc.is_object() {
            return Err(bad(
                "convention JSON must be an object at the top level".to_string()
            ));
        }
        // 每个字母一条规则。三种写法：
        //   扁平： {"axis": 5, "threshold": 0.0, "gain": 1.0, "axis2": 3, "gain2": 1.0}
        //   复合： {"terms": [[5, 1], [3, 1]], "threshold": 90.0}
        //   几何量：{"quantity": "elbow_angle_deg", "gain": -1.0, "threshold": 0.0}
        let rule = |name: &str| -> Result<Option<LetterRule>, ConfigError> {
            let Some(obj) = doc.get(name) else {
                return Err(bad(format!("missing '{name}' rule")));
            };
            if obj.is_null() {
                // null = 该字母未辨识（数据不够）⇒ 不参与支比较
                return Ok(None);
            }
            if !obj.is_object() {
                return Err(bad(format!("'{name}' rule must be an object or null")));
            }
            // 严格的有限数值：错类型/非有限都报错并点名字段，绝不用 unwrap_or 猜。
            let finite_num = |field: &str, v: &serde_json::Value| -> Result<f64, ConfigError> {
                let x = v
                    .as_f64()
                    .ok_or_else(|| bad(format!("'{field}' must be a number")))?;
                if !x.is_finite() {
                    return Err(bad(format!("'{field}' must be a finite number")));
                }
                Ok(x)
            };
            // 可选字段：缺省或 null ⇒ 旧默认；存在非 null 必须是对应类型且有限。
            let opt_num = |field: &str, default: f64| -> Result<f64, ConfigError> {
                match obj.get(field) {
                    None | Some(serde_json::Value::Null) => Ok(default),
                    Some(v) => finite_num(&format!("{name}.{field}"), v),
                }
            };
            let threshold = match obj.get("threshold") {
                Some(v) => finite_num(&format!("{name}.threshold"), v)?,
                None => return Err(bad(format!("'{name}.threshold' must be a number"))),
            };
            // 几何量名（可选）：有它就是「模型给的机构量 > 阈值」这条规则。
            let quantity = match obj.get("quantity") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => {
                    let q = v
                        .as_str()
                        .ok_or_else(|| bad(format!("'{name}.quantity' must be a string")))?;
                    Some(Quantity::parse(q).ok_or_else(|| {
                        bad(format!(
                            "'{name}.quantity' = '{q}' is not a known quantity \
                             (known: elbow_angle_deg, wrist_x_mm)"
                        ))
                    })?)
                }
            };
            // 死区是可选的（缺省 0 = 无死区，保持旧语义）。
            let deadband_deg = opt_num("deadband_deg", 0.0)?;
            if deadband_deg < 0.0 {
                return Err(bad(format!("'{name}.deadband_deg' must be >= 0")));
            }
            // 几何量形式：有 `quantity` ⇒ 不需要 axis/terms（量由模型给）。
            if quantity.is_some() {
                // 几何量规则也允许 `gain`（默认 1；-1 = 取负，比如 elbow<0 ⇒ U）。
                let gain = opt_num("gain", 1.0)?;
                return Ok(Some(LetterRule {
                    axis: 0,
                    gain,
                    axis2: None,
                    gain2: 0.0,
                    threshold,
                    quantity,
                    deadband_deg,
                }));
            }
            let check_axis = |axis: usize| -> Result<usize, ConfigError> {
                if !(1..=6).contains(&axis) {
                    return Err(bad(format!("'{name}' axis must be 1..6, got {axis}")));
                }
                Ok(axis - 1)
            };
            // `terms` 缺省或 null ⇒ 走扁平 axis 分支；存在非 null 非数组 ⇒ Err。
            if let Some(terms_val) = obj.get("terms")
                && !terms_val.is_null()
            {
                let terms = terms_val.as_array().ok_or_else(|| {
                    bad(format!(
                        "'{name}.terms' must be an array of [axis, gain] pairs"
                    ))
                })?;
                if terms.is_empty() || terms.len() > 2 {
                    return Err(bad(format!(
                        "'{name}.terms' must have 1 or 2 [axis, gain] pairs"
                    )));
                }
                let mut parsed: Vec<(usize, f64)> = Vec::new();
                for (i, t) in terms.iter().enumerate() {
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
                    if !(1..=6).contains(&axis) {
                        return Err(bad(format!("'{name}.terms' axis must be 1..6, got {axis}")));
                    }
                    let gain = finite_num(&format!("{name}.terms[{i}].gain"), &pair[1])?;
                    parsed.push((axis - 1, gain));
                }
                let (axis, gain) = parsed[0];
                let (axis2, gain2) = parsed.get(1).copied().unwrap_or((0, 0.0));
                return Ok(Some(LetterRule {
                    axis,
                    gain,
                    axis2: if parsed.len() > 1 { Some(axis2) } else { None },
                    gain2,
                    threshold,
                    quantity,
                    deadband_deg,
                }));
            }
            let axis = obj
                .get("axis")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| bad(format!("'{name}.axis' must be a joint number 1..6")))?
                as usize;
            let gain = opt_num("gain", 1.0)?;
            let axis2 = match obj.get("axis2") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => {
                    let a2 = v
                        .as_u64()
                        .ok_or_else(|| bad(format!("'{name}.axis2' must be a joint number 1..6")))?
                        as usize;
                    if !(1..=6).contains(&a2) {
                        return Err(bad(format!(
                            "'{name}.axis2' must be a joint number 1..6, got {a2}"
                        )));
                    }
                    Some(a2 - 1)
                }
            };
            let gain2 = opt_num("gain2", 1.0)?;
            Ok(Some(LetterRule {
                axis: check_axis(axis)?,
                gain,
                axis2,
                gain2,
                threshold,
                quantity,
                deadband_deg,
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
            let x = v
                .as_f64()
                .ok_or_else(|| bad(format!("'turn_zero_deg[{i}]' must be a number")))?;
            if !x.is_finite() {
                return Err(bad(format!("'turn_zero_deg[{i}]' must be a finite number")));
            }
            turn_zero_deg[i] = x;
        }
        let turn_sign = doc
            .get("turn_sign")
            .and_then(|v| v.as_f64())
            .ok_or_else(|| bad("'turn_sign' must be a number".to_string()))?;
        if !turn_sign.is_finite() {
            return Err(bad("'turn_sign' must be a finite number".to_string()));
        }
        let calibrated = match doc.get("calibrated") {
            None | Some(serde_json::Value::Null) => false,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| bad("'calibrated' must be a boolean (true or false)".to_string()))?,
        };
        Ok(ConfigConvention {
            front,
            up,
            top,
            turn_zero_deg,
            turn_sign,
            synthetic: !calibrated,
            // 从 JSON 载入 = 一定是**拟合/对拍产物**（不是代码里的占位默认值）。
            // 证据够不够由 `calibrated` 决定，与「来源」是两件事。
            source: if calibrated {
                ConventionSource::Calibrated
            } else {
                ConventionSource::Fitted
            },
        })
    }

    /// 关节角 → 三个字母（每个字母 `None` = 该字母未辨识/无规则）。
    /// 三个字母的**三态**判定（每个 `None` = 该字母未辨识；`Some(Indeterminate)` = 死区内）。
    ///
    /// 支比较用这个（死区 ⇒ 两支都收）；人读派生用 [`ConfigConvention::derive_letters`]。
    pub fn judge_letters(
        &self,
        joints: &[f64; 6],
    ) -> (
        Option<LetterVerdict>,
        Option<LetterVerdict>,
        Option<LetterVerdict>,
    ) {
        self.judge_letters_with(joints, None)
    }

    /// 三个字母的**三态**判定（带模型）：几何量形式的规则需要模型给量。
    pub fn judge_letters_with(
        &self,
        joints: &[f64; 6],
        model: Option<&dyn crate::fk::KinematicModel>,
    ) -> (
        Option<LetterVerdict>,
        Option<LetterVerdict>,
        Option<LetterVerdict>,
    ) {
        (
            self.front.map(|r| r.judge_with(joints, model)),
            self.up.map(|r| r.judge_with(joints, model)),
            self.top.map(|r| r.judge_with(joints, model)),
        )
    }

    /// 三个字母的判定（每个 `None` = 该字母未辨识）。
    pub fn derive_letters(&self, joints: &[f64; 6]) -> (Option<bool>, Option<bool>, Option<bool>) {
        (
            self.front.map(|r| r.is_positive(joints)),
            self.up.map(|r| r.is_positive(joints)),
            self.top.map(|r| r.is_positive(joints)),
        )
    }

    /// 同 [`ConfigConvention::derive_letters`]，但**带模型**：几何量形式的字母规则
    /// （`elbow_angle_deg` / `wrist_x_mm`）需要模型给量；给不出 ⇒ 该字母按反支
    /// （与 [`LetterRule::is_positive`] 的「死区算反支」同口径）。
    pub fn derive_letters_with_model(
        &self,
        joints: &[f64; 6],
        model: Option<&dyn crate::fk::KinematicModel>,
    ) -> (Option<bool>, Option<bool>, Option<bool>) {
        let (f, u, t) = self.judge_letters_with(joints, model);
        let map = |v: Option<LetterVerdict>| v.map(|x| x == LetterVerdict::Positive);
        (map(f), map(u), map(t))
    }

    /// 哪些字母是**已知**的（参与支比较）。
    pub fn known_letters(&self) -> [bool; 3] {
        [self.front.is_some(), self.up.is_some(), self.top.is_some()]
    }

    /// 支比较：**只比已知的字母**（未辨识的字母不参与，也不算不匹配）。
    pub fn branch_matches(&self, requested: &RobotConfig, joints: &[f64; 6]) -> bool {
        self.branch_matches_with(requested, joints, None)
    }

    /// 支比较（带模型）：几何量形式的字母规则需要模型给量。
    pub fn branch_matches_with(
        &self,
        requested: &RobotConfig,
        joints: &[f64; 6],
        model: Option<&dyn crate::fk::KinematicModel>,
    ) -> bool {
        let got = self.judge_letters_with(joints, model);
        let want = (requested.front, requested.up, requested.top);
        let pairs = [(got.0, want.0), (got.1, want.1), (got.2, want.2)];
        for (g, w) in pairs {
            // 死区内（Indeterminate）⇒ **不判不匹配**（两支都收）。
            if let Some(g) = g
                && g != LetterVerdict::Indeterminate
                && (g == LetterVerdict::Positive) != w
            {
                return false;
            }
        }
        // **turn 也是构型的一部分**：控制器给的构型串带整圈数（J1/J4/J6），
        // 它能分开「姿态一样、整圈数不同」的解（真机 51 姿：KC44 的 J6=359 → turn 1、
        // KC49-51 的 J4=−190 → turn −1）。只比「请求的 turn ≠ 0」的轴：
        // turn=0 的轴上，零点的取值区间有宽度（见 docs/config.md §5），
        // 在半圈边界上比整圈数会误伤。
        let derived = self.derive(joints);
        for (got_turn, want_turn) in [
            (derived.turn_j1, requested.turn_j1),
            (derived.turn_j4, requested.turn_j4),
            (derived.turn_j6, requested.turn_j6),
        ] {
            if want_turn != 0 && got_turn != want_turn {
                return false;
            }
        }
        true
    }

    /// 把候选解的关节角**对齐到请求的 turn**（位姿不变、整圈数对上）。
    ///
    /// 为什么必须做：机器的位姿只定下关节角**模 360°** 的值；「转了几圈」是构型的
    /// 一部分（真机 51 姿：KC44 的 J6=359 ⇒ turn 1、KC49 的 J4=−190 ⇒ turn −1）。
    /// IK 在 (−180,180] 里搜 ⇒ 它找到的是 `J4 = +170` 而不是 `−190`
    /// ⇒ 不对齐的话，支比较会把**真解**判成「不在这个支里」（KC44/49-51 四行）。
    ///
    /// 只有**请求的 turn ≠ 0** 的轴才动：turn=0 的轴上零点的取值区间有宽度
    /// （docs/config.md §5），无脑对齐会误伤。
    pub fn align_turns(&self, requested: &RobotConfig, joints: &[f64; 6]) -> [f64; 6] {
        let mut out = *joints;
        let derived = self.derive(joints);
        for (axis, want, got) in [
            (0usize, requested.turn_j1, derived.turn_j1),
            (3usize, requested.turn_j4, derived.turn_j4),
            (5usize, requested.turn_j6, derived.turn_j6),
        ] {
            if want != 0 && want != got {
                out[axis] += (want - got) as f64 * 360.0;
            }
        }
        out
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
            // 死区内的字母**定向不了**（阈值两侧都可能是它）⇒ 用中性种子，让 IK 自己找。
            if rule.deadband_deg > 0.0
                && (rule.threshold - rule.deadband_deg..=rule.threshold + rule.deadband_deg)
                    .contains(&0.0)
            {
                notes.push(format!(
                    "{name} 阈值落在死区内（±{}°）⇒ 种子保持中性",
                    rule.deadband_deg
                ));
                continue;
            }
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
    /// **腕部集中**：腕部两轴（J4/J6）同轴时，优先挑「旋转集中在一根轴上」的解
    /// （`min(|J4|,|J6|)` 最小的那条），再按离零位近近。
    ///
    /// 动机（M-900iB/330L 与 280L 实测）：这台机器 J4/J6 共轴 ⇒ 位姿只定下两轴的
    /// **和** ⇒ 解集里混进一整条「拆分流形」（同一根轴上转 30° 可以记在 J4、
    /// 记在 J6、或各记 15°，位姿完全一样）。控制器教的解**从不拆开**
    /// （真机 51 姿与 280L 独立 76 点里，腕部旋转要么记在 J4、要么记在 J6）
    /// ⇒ 拆开的那条是模型退化造出来的假解。
    ///
    /// ⚠ **失效条件（必读）**：这条规则**判不出「记在哪根轴上」**——同一姿态下
    /// 「J4=30、J6=0」与「J4=0、J6=30」位姿完全相同，而真机教点两种都有
    /// （330L 拟合集 3 组、280L 独立集 6 组「位姿完全相同、真值不同」⇒ 物理歧义，
    /// 不是我们解错）。⇒ 它只把「拆开」换成「不拆开」，**不能**把严格一致率
    /// 提到 100%，也不能替我们猜「老师当时拧的是哪根轴」。
    WristSingle,
}

impl TieBreak {
    /// CLI/脚本用的名字（`neutral` / `min-abs` / `wrist-single`）。
    pub fn as_str(self) -> &'static str {
        match self {
            TieBreak::Neutral => "neutral",
            TieBreak::MinAbsSum => "min-abs",
            TieBreak::WristSingle => "wrist-single",
        }
    }

    /// 从名字解析（大小写不敏感）。
    pub fn parse(text: &str) -> Option<TieBreak> {
        match text.trim().to_ascii_lowercase().as_str() {
            "neutral" => Some(TieBreak::Neutral),
            "min-abs" | "min_abs" | "minabs" => Some(TieBreak::MinAbsSum),
            "wrist-single" | "wrist_single" | "wristsingle" => Some(TieBreak::WristSingle),
            _ => None,
        }
    }

    /// 择一用的「离中性姿态有多近」（越小越近）。
    fn score(self, joints: &[f64; 6]) -> f64 {
        match self {
            TieBreak::Neutral => neutral_distance(joints),
            TieBreak::MinAbsSum => joints.iter().map(|j| j.abs()).sum(),
            TieBreak::WristSingle => neutral_distance(joints),
        }
    }

    /// 择一的**字典序键**（先比第一个分量，相等才比下一个）。
    ///
    /// - `Neutral` / `MinAbsSum`：只有一个分量 ⇒ 行为与旧版逐字一致；
    /// - `WristSingle`：先比「腕部两轴里更小的那根」（越小越好 = 旋转越集中），
    ///   再比离零位远近。
    fn key(self, joints: &[f64; 6]) -> Vec<f64> {
        match self {
            TieBreak::Neutral => vec![self.score(joints)],
            TieBreak::MinAbsSum => vec![self.score(joints)],
            TieBreak::WristSingle => {
                let j4 = joints[3].abs();
                let j6 = joints[5].abs();
                vec![j4.min(j6), self.score(joints)]
            }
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
    tie.key(&a.joints)
        .iter()
        .zip(tie.key(&b.joints).iter())
        .find_map(|(x, y)| {
            let ord = x.partial_cmp(y).unwrap_or(Ordering::Equal);
            if ord == Ordering::Equal {
                None
            } else {
                Some(ord)
            }
        })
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
    select_by_branch_with_model(solutions, requested, convention, tie, None)
}

/// 同 [`select_by_branch_with`]，但带运动学模型：几何量形式的字母规则（U/D 的有效肘角）
/// 需要模型给量 ⇒ 没有模型时那些字母判成**不确定**（两支都收，不误杀真解）。
pub fn select_by_branch_with_model(
    solutions: &[IkSolution],
    requested: &RobotConfig,
    convention: &ConfigConvention,
    tie: TieBreak,
    model: Option<&dyn crate::fk::KinematicModel>,
) -> ConfigSelection {
    let mut in_branch: Vec<IkSolution> = Vec::new();
    let mut other_branches: Vec<(IkSolution, RobotConfig)> = Vec::new();
    for sol in solutions {
        // 先按请求的 turn 对齐（位姿只定下模 360° 的角 ⇒ 不对齐会误判「不在支里」）。
        let mut aligned = sol.clone();
        aligned.joints = convention.align_turns(requested, &sol.joints);
        let cfg = convention.derive_with_model(&aligned.joints, model);
        if convention.branch_matches_with(requested, &aligned.joints, model) {
            in_branch.push(aligned);
        } else {
            other_branches.push((aligned, cfg));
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
    fn the_wrist_single_tie_break_prefers_the_unsplit_wrist() {
        // J4/J6 共轴 ⇒ 位姿只定两轴的和 ⇒ 解集里混着「拆开」的假解
        // （30/0、15/15、0/30 位姿完全相同）。控制器教的解从不拆开。
        let conv = ConfigConvention::synthetic_default();
        let requested = RobotConfig::parse("N U T, 0, 0, 0").expect("cfg");
        let mk = |j4: f64, j6: f64, err: f64| IkSolution {
            joints: [0.0, 0.0, 0.0, j4, 0.0, j6],
            pos_err_mm: err,
            ori_err_deg: 0.0,
            iterations: 1,
        };
        let sols = vec![mk(15.0, 15.0, 1e-6), mk(30.0, 0.0, 1e-6)];
        let sel = select_by_branch_with(&sols, &requested, &conv, TieBreak::WristSingle);
        let picked = sel.selected().expect("选中解");
        assert!(
            (picked.joints[3] - 30.0).abs() < 1e-9 && picked.joints[5].abs() < 1e-9,
            "腕部集中规则应选「不拆开」的那条：{:?}",
            picked.joints
        );
        // 旧规则不受影响：min-abs / neutral 的行为保持原样（单分量键）。
        assert_eq!(TieBreak::Neutral.key(&[0.0; 6]).len(), 1);
        assert_eq!(TieBreak::MinAbsSum.key(&[0.0; 6]).len(), 1);
        assert_eq!(TieBreak::WristSingle.key(&[0.0; 6]).len(), 2);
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

    /// 只给一个几何量的假模型（测「几何量形式的字母规则」）。
    struct StubGeom;

    impl crate::fk::KinematicModel for StubGeom {
        fn joint_count(&self) -> usize {
            6
        }
        fn tcp_pose(&self, _j: &[f64]) -> Result<crate::pose::Pose, crate::fk::FkError> {
            Ok(crate::pose::Pose::ZERO)
        }
        fn geometry(&self, name: &str, _j: &[f64]) -> Option<f64> {
            match name {
                "elbow_angle_deg" => Some(30.0),
                _ => None,
            }
        }
    }

    /// 几何量规则要能取负（U/D = `elbow<0`）、也要能读 `wrist_x_mm`（T/B）。
    #[test]
    fn geometric_rules_honour_gain_and_wrist_x() {
        struct DualGeom;
        impl crate::fk::KinematicModel for DualGeom {
            fn joint_count(&self) -> usize {
                6
            }
            fn tcp_pose(&self, _j: &[f64]) -> Result<crate::pose::Pose, crate::fk::FkError> {
                Ok(crate::pose::Pose::ZERO)
            }
            fn geometry(&self, name: &str, _j: &[f64]) -> Option<f64> {
                match name {
                    "elbow_angle_deg" => Some(-12.5),
                    "wrist_x_mm" => Some(-3.0),
                    _ => None,
                }
            }
        }
        let joints = [0.0; 6];
        // elbow < 0 ⇒ U：用 gain = -1 折成判断器的「> 阈值」形态。
        let up = LetterRule {
            axis: 0,
            gain: -1.0,
            axis2: None,
            gain2: 0.0,
            threshold: 0.0,
            quantity: Some(Quantity::ElbowAngleDeg),
            deadband_deg: 0.0,
        };
        assert_eq!(
            up.judge_with(&joints, Some(&DualGeom)),
            LetterVerdict::Positive
        );
        assert_eq!(up.describe(), "-elbow_angle_deg > 0");
        // wrist_x = -3 ⇒ B。
        let top = LetterRule {
            axis: 0,
            gain: 1.0,
            axis2: None,
            gain2: 0.0,
            threshold: 0.0,
            quantity: Some(Quantity::WristXmm),
            deadband_deg: 0.0,
        };
        assert_eq!(
            top.judge_with(&joints, Some(&DualGeom)),
            LetterVerdict::Negative
        );
        assert_eq!(top.describe(), "wrist_x_mm > 0");
        assert_eq!(Quantity::parse("wrist_x_mm"), Some(Quantity::WristXmm));

        // JSON 路径同样要读到 gain：U/D 用 `gain: -1` 写出来。
        let json = r#"{
            "front": {"axis": 5, "threshold": 0.0},
            "up":    {"quantity": "elbow_angle_deg", "gain": -1.0, "threshold": 0.0},
            "top":   {"quantity": "wrist_x_mm", "threshold": 0.0},
            "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            "turn_sign": 1.0,
            "calibrated": true
        }"#;
        let conv = ConfigConvention::from_json(json).expect("convention json");
        let (f, u, t) = conv.derive_letters_with_model(&joints, Some(&DualGeom));
        assert_eq!((f, u, t), (Some(false), Some(true), Some(false)));
        assert!(!conv.synthetic);
    }

    #[test]
    fn a_geometric_rule_reads_the_quantity_from_the_model() {
        // U/D 这类字母本质是**机构**决定的（有效肘角朝哪边）⇒ 阈值是结构零（0），
        // 不是从样本拟合出来的 ⇒ 留出天然成立。
        let mut conv = ConfigConvention::synthetic_default();
        conv.up = Some(LetterRule {
            axis: 0,
            gain: 1.0,
            axis2: None,
            gain2: 0.0,
            threshold: 0.0,
            quantity: Some(Quantity::ElbowAngleDeg),
            deadband_deg: 0.0,
        });
        let want_u = RobotConfig::parse("N U T, 0, 0, 0").unwrap();
        let want_d = RobotConfig::parse("N D T, 0, 0, 0").unwrap();
        // 模型给出 elbow_angle_deg = 30（> 0）⇒ 判 U
        let joints = [0.0; 6];
        assert_eq!(
            conv.up
                .as_ref()
                .unwrap()
                .judge_with(&joints, Some(&StubGeom)),
            LetterVerdict::Positive
        );
        assert!(conv.branch_matches_with(&want_u, &joints, Some(&StubGeom)));
        assert!(!conv.branch_matches_with(&want_d, &joints, Some(&StubGeom)));
        // **模型给不出这个量 ⇒ 判「不确定」**（不判不匹配 ⇒ 不误杀真解）
        assert_eq!(
            conv.up.as_ref().unwrap().judge_with(&joints, None),
            LetterVerdict::Indeterminate
        );
        assert!(conv.branch_matches_with(&want_u, &joints, None));
        assert!(conv.branch_matches_with(&want_d, &joints, None));
        // 人读串要写得出几何量名
        assert!(
            conv.describe().contains("elbow_angle_deg"),
            "{}",
            conv.describe()
        );
    }

    #[test]
    fn a_deadband_makes_the_letter_indeterminate_instead_of_guessing() {
        // 真机 51 姿的坑：F/N ← `J5 > 0` 在 J5 ≈ 0 处是刀锋 ⇒ 真解被支过滤扔掉。
        let mut conv = ConfigConvention::synthetic_default();
        conv.front = Some(LetterRule {
            axis: 4,
            gain: 1.0,
            axis2: None,
            gain2: 0.0,
            threshold: 0.0,
            quantity: None,
            deadband_deg: 0.05,
        });
        let want_n = RobotConfig::parse("N U T, 0, 0, 0").unwrap();
        let want_f = RobotConfig::parse("F U T, 0, 0, 0").unwrap();
        // J5 = +0.0001（教点是 0）：死区内 ⇒ **两支都收**
        let knife = [0.0, 0.0, 0.0, 0.0, 0.0001, 0.0];
        assert_eq!(
            conv.front.as_ref().unwrap().judge(&knife),
            LetterVerdict::Indeterminate
        );
        assert!(conv.branch_matches(&want_n, &knife), "死区内不应判不匹配");
        assert!(conv.branch_matches(&want_f, &knife), "死区内不应判不匹配");
        // 出了死区：照旧分两支
        let above = [0.0, 0.0, 0.0, 0.0, 10.0, 0.0];
        assert_eq!(
            conv.front.as_ref().unwrap().judge(&above),
            LetterVerdict::Positive
        );
        assert!(!conv.branch_matches(&want_n, &above));
        assert!(conv.branch_matches(&want_f, &above));
        // 人读串要带上死区
        assert!(conv.describe().contains("±0.05°"), "{}", conv.describe());
    }

    #[test]
    fn candidates_are_aligned_to_the_requested_turn() {
        // 位姿只定下关节角模 360° 的值；「转了几圈」是构型的一部分。
        // 真机 51 姿：KC49 的教点 J4=−190（turn −1），IK 找到的是 +170（turn 0）。
        let conv = ConfigConvention::synthetic_default();
        let want = RobotConfig::parse("N U T, 0, -1, 0").unwrap();
        let aligned = conv.align_turns(&want, &[0.0, 0.0, 0.0, 170.0, 0.0, 0.0]);
        assert!((aligned[3] + 190.0).abs() < 1e-9, "{aligned:?}");
        // 对齐之后支比较（含 turn）才通过
        assert!(conv.branch_matches(&want, &aligned));
        // 未对齐的那个会被判成不在支里
        assert!(!conv.branch_matches(&want, &[0.0, 0.0, 0.0, 170.0, 0.0, 0.0]));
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
            quantity: None,
            deadband_deg: 0.0,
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
    #[test]
    fn config_data_standard_eight_roundtrip() {
        let cases = [
            ("N U T, 0, 0, 0", 0x3000_0000u32),
            ("N U B, 0, 0, 0", 0x2000_0000u32),
            ("N D T, 0, 0, 0", 0x1000_0000u32),
            ("N D B, 0, 0, 0", 0x0000_0000u32),
            ("F U T, 0, 0, 0", 0xB000_0000u32),
            ("F U B, 0, 0, 0", 0xA000_0000u32),
            ("F D T, 0, 0, 0", 0x9000_0000u32),
            ("F D B, 0, 0, 0", 0x8000_0000u32),
        ];
        for (text, want_bits) in cases {
            let cfg = RobotConfig::parse(text).expect("parse");
            assert_eq!(
                cfg.to_config_data().expect("encode") as u32,
                want_bits,
                "{text}"
            );
            let decoded = RobotConfig::from_config_data(want_bits as i32).expect("decode");
            assert_eq!(decoded, cfg, "{text}");
            assert_eq!(decoded.to_string_canonical(), text, "{text}");
        }
    }

    #[test]
    fn config_data_signed_turn_slots_roundtrip_and_boundaries() {
        // J1=+1, J4=-1, J6=127 → bits0/8/16 三个有符号 8 位槽
        let c = RobotConfig::parse("N U T, 1, -1, 127").unwrap();
        let bits = c.to_config_data().unwrap();
        assert_eq!(bits as u32, 0x307F_FF01);
        assert_eq!(RobotConfig::from_config_data(bits).unwrap(), c);

        // 负号/上界向量：F D B, -1, -128, 127
        let c = RobotConfig::parse("F D B, -1, -128, 127").unwrap();
        let bits = c.to_config_data().unwrap();
        assert_eq!(bits as u32, 0x807F_80FF);
        assert_eq!(RobotConfig::from_config_data(bits).unwrap(), c);
        // 下界向量：N D B, -128, 127, -128
        let c = RobotConfig::parse("N D B, -128, 127, -128").unwrap();
        let bits = c.to_config_data().unwrap();
        assert_eq!(bits as u32, 0x0080_7F80);
        assert_eq!(RobotConfig::from_config_data(bits).unwrap(), c);
    }

    #[test]
    fn config_data_rejects_turn_out_of_range_and_reserved_bits() {
        // 文本 parse 仍旧行为不变（允许任意 i32）；写 config_data 才按 8 位槽 fail-closed
        let c = RobotConfig::parse("N U T, 128, -129, 2").unwrap();
        assert_eq!(c.to_string_canonical(), "N U T, 128, -129, 2");
        for (j1, j4, j6) in [
            (128, 0, 0),
            (-129, 0, 0),
            (0, 128, 0),
            (0, -129, 0),
            (0, 0, 128),
            (0, 0, -129),
        ] {
            let bad = RobotConfig {
                front: true,
                up: true,
                top: true,
                turn_j1: j1,
                turn_j4: j4,
                turn_j6: j6,
            };
            assert!(
                matches!(bad.to_config_data(), Err(ConfigError::BadConfigData(_))),
                "turns=({j1},{j4},{j6}) 应拒绝"
            );
        }
        // 保留位（bit30、bits24..27）非 0 ⇒ 解码报错
        for raw in [0x4000_0000u32, 0x0100_0000u32, 0x0F00_0000u32] {
            assert!(
                matches!(
                    RobotConfig::from_config_data(raw as i32),
                    Err(ConfigError::BadConfigData(_))
                ),
                "raw=0x{raw:08X} 应拒绝"
            );
        }
    }
}
