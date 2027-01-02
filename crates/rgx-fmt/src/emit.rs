//! `.ls` 写面：结构化程序 → 控制器文本契约的字节序列（纯函数，零依赖）。
//!
//! 为什么要有这一层（issue #18 P0）
//! --------------------------------
//! `crate::ls` 只负责**读**（`LsFile::parse_bytes` + 逐字节 round-trip），
//! 生成 `.ls` 的能力一直散在别处（`rgx-kin::posegen` 里那段 `.KL` 模板、
//! `rgx-cli` 的 kin/selrate 命令里没有任何写出路径）。要把「离线内核」变成
//! 「能产出可交付程序的内核」，写面必须是**一个有测试的纯函数库**，而不是
//! 某条命令里的 `format!`。
//!
//! ## 零依赖（不许破）
//! `crates/rgx-fmt/Cargo.toml` 的 `[dependencies]` 是空的（ADR-002 单文件分发、
//! 零依赖解析）。JSON 解析/序列化一律留在 `rgx-cli`（那边才有 `serde_json`）。
//!
//! ## 为什么不复用 `rgx_kin::traj::Move`
//! `traj::Move` 是**插补计算**口径（`Speed` 只有 `Seconds` / `MmPerSec`），
//! 而 `.ls` 的**文件写法**口径有 `%` / `deg/sec` / `Other`（见 `crate::ls::Speed`）。
//! 两者语义不同；且 `rgx-kin` **不依赖** `rgx-fmt`，硬引会造出依赖环风险。
//! ⇒ 写面直接复用**同 crate** 的 `ls::{MotionType, Speed, Termination, PosRef, MotionStmt}`。
//!
//! ## 写面口径真源（每条都能回查）
//! - **CRLF**：`roboguide-mcp/docs/handoff-2026-12-03.md` / `docs/status.md` F99（LF 版控制器
//!   `Error occurred during load`）。
//! - **关节形 `/POS` 不写 `CONFIG`**：`docs/status.md` F102 / `knowledge-map.md` CA
//!   （`ASBN-082 Syntax error in position data`）；`CONFIG` 是 XYZWPR 形的字段。
//!   ⚠ `ASBN-082` **不是这一条的专属码**：笛卡尔块**缺** `CONFIG` 也报 082（2026-12-08 实测）。
//! - **`UT` 从 1 起**：同上 CA（`UT : 0` ⇒ `ASBN-022 Out of range`）。
//!   ⚠ `ASBN-022` 是**历史记录，待实测验证**（2026-12-08 真机那轮没测这条）。
//! - **`DEFAULT_GROUP = 1,*,*,*,*`**：F99（`1,1,*,*,*` 会被拒）。
//! - **不出现 `GP2:`**：F99/BP（龙门/变位机的组块必须剥掉）。
//! - **`/PROG` 名 = 文件名**：`docs/issues/issue-30.md`（实测）。
//! - **关节角单位是度**：本仓 `ls::PosRecord::joints` 的字段注释 + `va::PrEntry::joints`。
//!
//! ## 本轮明确不做
//! `--loop`（`LBL[]/JMP` 连续循环）排第 3 档：连续 RUNNING 的语义要靠控制器窗口验证，
//! 而本轮不占控制器 —— 离线全绿、实机是错的，正是本仓反复吃亏的形态。
//! ⇒ 默认**单程**，以 `/END` 收尾。

use crate::ls::{MotionStmt, MotionType, PosRef, Speed, Termination};

/// 默认用户坐标系号（`UF : 0`）。
pub const DEFAULT_UF: u32 = 0;
/// 默认工具坐标系号。**必须是 1**：`UT : 0` 会被控制器判 `ASBN-022 Out of range`
/// （`roboguide-mcp/docs/knowledge-map.md` CA，2026-12-03 探针矩阵；⚠ 该码是历史记录，
/// **待实测验证**——2026-12-08 真机那轮没测这条）。
pub const DEFAULT_UT: u32 = 1;
/// rgx 团队约定的“严格”程序名长度上限（**旧团队约定，opt-in 保留**）。
///
/// **注意：这不是默认上限，也不是 FANUC 厂商规则**。默认入口已改用
/// [`MAX_PROG_NAME_HARD_LEN`]（36）；本常量（12）只由 [`ProgramNamePolicy::strict`]
/// 显式选回（向后兼容旧团队约定）。采集机 2928 个真实 `/PROG` 名里 42.1% 超 12、
/// 最长 35（issue #276），所以 12 会拒掉大量真机名，故不再作默认。
///
/// 历史记录：**中间下划线合法**（ktrans V9.40 `PROGRAM my_prog` exit 0；ROBOGUIDE
/// `FA_CTRL`），只拒首字符非法（`_prog` ⇒ `Character found is unexpected. Character: _`）。
pub const MAX_PROG_NAME_LEN: usize = 12;

/// rgx 写面程序名的**硬长度上限**（issue #276 新规则：`len 1..=36`）。
///
/// 采集机 2928 个真实 `/PROG` 名最长 35，「必须含数字」被证伪；36 = 35 + 1 留一格
/// （真机边界仍标注待实测）。超 36 一律硬拒（进 `hard_errors`），与团队约定的
/// [`MAX_PROG_NAME_LEN`]（12，opt-in）分层。
pub const MAX_PROG_NAME_HARD_LEN: usize = 36;
/// `/POS` 数值小数位（0.001 mm / 0.001 deg，与 `make_tp_ls.py::joint_point` 一致）。
pub const POS_DECIMALS: usize = 3;
/// COMMENT 上限（ASCII 可见字符数）。
pub const MAX_COMMENT_LEN: usize = 128;
/// CONFIG 上限（ASCII 可见单行字符数）。
pub const MAX_CONFIG_LEN: usize = 64;

/// 写面错误。**一条都不许静默兜底**：要么产出完整 `.ls`，要么带原因的 `Err`。
#[derive(Debug, Clone, PartialEq)]
pub enum EmitError {
    /// `/ATTR` 的 COMMENT（或程序名）里出现非 ASCII 字节。
    /// 控制器按 latin-1 解释这些字节；写 UTF-8 会「编码炸裂」成乱码/拒收。
    NonAscii { field: &'static str, value: String },
    /// 程序名不合 rgx 写面规则（空 / 首字符或字符非法 / 超硬长度上限 36 / 超团队长度约定）；
    /// 长度上限与“必须含数字”都不是 FANUC 合法性（后者仅 advisory，不入此错）。
    BadProgramName { name: String, why: String },
    /// `--out` 的文件名（去 `.ls`）与 `/PROG` 名不一致 ⇒ 控制器拒收
    /// （`docs/issues/issue-30.md`：`/PROG` 名须与文件名一致）。
    NameFileMismatch { name: String, file: String },
    /// `UT == 0`（历史记录：`ASBN-022 Out of range`，**待实测验证**）。
    BadUt(u32),
    /// 既没有点也没有运动语句。
    EmptyProgram,
    /// 有运动语句但没有位置点 ⇒ 引用无处落地。
    MissingPositions,
    /// `/POS` 索引从 1 开始；`0` 非法。
    BadPosIndex(u32),
    /// 两个点用了同一个 `/POS` 索引。
    DuplicatePosIndex(u32),
    /// 运动语句引用了不存在的 `/POS` 索引。
    UnknownPosIndex { motion: usize, index: u32 },
    /// J 运动没有速度。**不凭空造 `%`**（从秒推不出百分比）。
    MissingJointSpeed { motion: usize },
    /// 速度形态无法渲染（`Speed::Other(s)` 且 `s` 非空）。
    UnrenderableSpeed(Speed),
    /// 终止形态无法渲染（`Termination::Other(s)` 且 `s` 非空）。
    UnrenderableTermination(Termination),
    /// `MotionStmt::rest` 非空 ⇒ 写面没实现那个尾巴，静默丢弃等于造假。
    UnrenderedMotionTail { motion: usize },
    /// `MotionStmt::options` 非空 ⇒ 同上（motion-option 写面未实现）。
    UnrenderedMotionOption { motion: usize },
    /// 本轮不生成 `A`（Arc）运动。
    UnsupportedMotionType {
        motion: usize,
        motion_type: MotionType,
    },
    /// J 运动指向笛卡尔点，或 L/C 运动指向关节表示点（控制器不接受混用）。
    MotionTypeMismatch { motion: usize, index: u32 },
    /// 关节表示的点不许带 `CONFIG`（`ASBN-082`）。
    ConfigOnJointPoint { index: u32 },
    /// 运动语句一个位置引用都没有。
    NoMotionRefs { motion: usize },
    /// 速度串不在三种合法形态里（`100%` / `200mm/sec` / `0.5sec`）。
    BadSpeedSpec { spec: String, why: &'static str },
    /// 点位数值不是有限数（NaN / ±Inf）；拒绝写入 `.ls` / `.va`。
    NonFinite {
        index: u32,
        field: &'static str,
        value: f64,
    },
    /// COMMENT 含非法字符（引号/反斜杠/控制字符/DEL）或超长。
    BadComment {
        field: &'static str,
        index: Option<u32>,
        value: String,
        why: &'static str,
    },
    /// CONFIG 含非法字符（引号/控制字符/DEL/非 ASCII）或为空/超长。
    BadConfig {
        index: u32,
        value: String,
        why: &'static str,
    },
    /// 写面自检失败：产出的字节读不回来（内部一致性 bug，不是用户输入问题）。
    InternalRoundTrip(&'static str),
}

impl std::fmt::Display for EmitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EmitError::NonAscii { field, value } => write!(
                f,
                "{field} 含非 ASCII 字符（{value:?}）：控制器按 latin-1 解释，请改成 ASCII"
            ),
            EmitError::BadProgramName { name, why } => {
                write!(f, "程序名 {name:?} 不合规：{why}")
            }
            EmitError::NameFileMismatch { name, file } => write!(
                f,
                "文件名 {file:?} 必须等于程序名 {name:?}（/PROG 名与文件名不一致控制器拒收）"
            ),
            EmitError::BadUt(ut) => write!(
                f,
                "UT 从 1 起，收到 {ut}；UT:0 会触发 ASBN-022 Out of range\
                 （历史记录，待实测验证）"
            ),
            EmitError::EmptyProgram => write!(f, "既没有位置点也没有运动语句，拒绝生成空程序"),
            EmitError::MissingPositions => {
                write!(f, "有运动语句但没有任何位置点：运动引用无处落地")
            }
            EmitError::BadPosIndex(i) => write!(f, "/POS 索引从 1 开始，收到 {i}"),
            EmitError::DuplicatePosIndex(i) => write!(f, "/POS 索引 {i} 重复"),
            EmitError::UnknownPosIndex { motion, index } => write!(
                f,
                "第 {motion} 条运动引用 P[{index}]，但位置表里没有这个索引"
            ),
            EmitError::MissingJointSpeed { motion } => write!(
                f,
                "第 {motion} 条 J 运动需要 speed（100% / 200mm/sec / 0.5sec 三选一）；\
                 本工具不凭空造百分比"
            ),
            EmitError::UnrenderableSpeed(s) => {
                write!(f, "速度形态无法写入 .ls（未识别的原文 {s:?}）")
            }
            EmitError::UnrenderableTermination(t) => {
                write!(f, "终止形态无法写入 .ls（未识别的原文 {t:?}）")
            }
            EmitError::UnrenderedMotionTail { motion } => write!(
                f,
                "第 {motion} 条运动的 rest 尾巴非空：写面未实现，拒绝静默丢弃"
            ),
            EmitError::UnrenderedMotionOption { motion } => write!(
                f,
                "第 {motion} 条运动带 motion-option：写面未实现，拒绝静默丢弃"
            ),
            EmitError::UnsupportedMotionType {
                motion,
                motion_type,
            } => write!(
                f,
                "第 {motion} 条运动类型 {motion_type:?} 本轮不生成（只支持 J/L/C）"
            ),
            EmitError::MotionTypeMismatch { motion, index } => write!(
                f,
                "第 {motion} 条运动与 P[{index}] 的表示形式不匹配（J 要关节点，L/C 要笛卡尔点）"
            ),
            EmitError::ConfigOnJointPoint { index } => write!(
                f,
                "P[{index}] 是关节表示，不许写 CONFIG（ASBN-082 Syntax error in position data）"
            ),
            EmitError::NoMotionRefs { motion } => {
                write!(f, "第 {motion} 条运动没有任何位置引用")
            }
            EmitError::BadSpeedSpec { spec, why } => write!(
                f,
                "速度 {spec:?} 不合口径：{why}（需要 100% / 200mm/sec / 0.5sec 三选一）"
            ),
            EmitError::NonFinite {
                index,
                field,
                value,
            } => write!(
                f,
                "P[{index}] 的 {field} 不是有限数（{value}）；拒绝写入 NaN / ±Inf"
            ),
            EmitError::BadComment {
                field,
                index,
                value,
                why,
            } => match index {
                Some(index) => write!(f, "P[{index}] 的 {field} {value:?} 不合口径：{why}"),
                None => write!(f, "{field} {value:?} 不合口径：{why}"),
            },
            EmitError::BadConfig { index, value, why } => {
                write!(f, "P[{index}] 的 CONFIG {value:?} 不合口径：{why}")
            }
            EmitError::InternalRoundTrip(what) => {
                write!(f, "写面自检失败：{what}（这是实现 bug，不是输入问题）")
            }
        }
    }
}

impl std::error::Error for EmitError {}

/// 一个 `/POS` 块的表示形式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointKind {
    /// 关节表示：`J1..J6`（**度**）。不许写 `CONFIG`。
    Joint([f64; 6]),
    /// 直角表示：`X Y Z`（mm）+ `W P R`（**度**）。可以带 `CONFIG`。
    Cartesian([f64; 6]),
}

/// `/POS` 里的一个点。
///
/// `index` 是 `.ls` 里的 `P[n]` 编号（**从 1 起**，显式给出，不做隐式推断）。
#[derive(Debug, Clone, PartialEq)]
pub struct EmitPoint {
    pub index: u32,
    pub kind: PointKind,
    pub uf: u32,
    pub ut: u32,
    pub comment: Option<String>,
    /// `CONFIG : '...'` 原样文本。**只有笛卡尔点允许**；关节点给了 ⇒ `ConfigOnJointPoint`。
    ///
    /// 为什么不让写面自己算：`CONFIG`（`F/N`·`U/D`·`T/B`）是 IK 解支语义，
    /// 写面没有运动学（零依赖）⇒ 编不出正确值，编错就是「能装载但跑到别的姿态」。
    /// ⇒ 口径是「**给了就原样写；没给就不写且返回 warning**」，不代编。
    pub config: Option<String>,
}

impl EmitPoint {
    /// 关节点（默认 `UF:0` / `UT:1`）。
    pub fn joint(index: u32, j_deg: [f64; 6]) -> Self {
        Self {
            index,
            kind: PointKind::Joint(j_deg),
            uf: DEFAULT_UF,
            ut: DEFAULT_UT,
            comment: None,
            config: None,
        }
    }

    /// 笛卡尔点（默认 `UF:0` / `UT:1`，不带 `CONFIG`）。
    pub fn cartesian(index: u32, xyzwpr: [f64; 6]) -> Self {
        Self {
            index,
            kind: PointKind::Cartesian(xyzwpr),
            uf: DEFAULT_UF,
            ut: DEFAULT_UT,
            comment: None,
            config: None,
        }
    }

    fn is_joint(&self) -> bool {
        matches!(self.kind, PointKind::Joint(_))
    }
}

/// 一次生成请求。
#[derive(Debug, Clone, PartialEq)]
pub struct EmitRequest {
    /// `/PROG <name>`；同时用于 `/ATTR` 的 `FILE_NAME`。
    pub name: String,
    /// `/ATTR` 的 `COMMENT`（ASCII only）。
    pub comment: Option<String>,
    /// 运动语句缺省帧（点自己的 `uf/ut` 优先）。
    pub uf: u32,
    pub ut: u32,
    pub points: Vec<EmitPoint>,
    /// 运动语句。**复用解析侧的 [`MotionStmt`]**：写面与读面必须同一套字段口径，
    /// 否则「写出来的自己读不回」这类 bug 会只在别处炸。
    ///
    /// 约束：`rest` / `options` 必须为空（写面没实现，非空即 `Err`，不静默丢弃）；
    /// `MotionType::Arc` 本轮不支持。
    pub motions: Vec<MotionStmt>,
    /// `true` ⇒ 运动行引用 `PR[n]`（`PosRef::reg = true`），并额外产出 PR 灌入表；
    /// `/POS` 段留空。这就是「`/POS` 不被控制器接受」时唯一的逃生口（BP/F100 记录）。
    pub positions_to_pr: bool,
    /// `true` ⇒ 循环形态：`/MN` 里写 `LBL[1]` 开头、`JMP LBL[1]` 收尾（不写程序 `END`）。
    ///
    /// 为什么单列一个开关（2026-12-12）：单程程序在控制器上跑完必然 `ABORTED`
    /// （`END` 收尾的语义），而「量节拍 / 看连续 RUNNING」要的是循环。
    /// ⚠ 连续 `RUNNING` 的语义**必须在控制器窗口验**（本仓吃过「离线全绿、实机错」的亏）；
    /// 在真机验过之前，`--loop` 的产物只能当「待验证形态」，不能当交付物。
    pub loop_forever: bool,
}

/// 生成结果。
#[derive(Debug, Clone, PartialEq)]
pub struct EmitOutput {
    /// `.ls` 全文（**CRLF**，latin-1 可写的 ASCII）。
    pub ls: Vec<u8>,
    /// `positions_to_pr` 时产出的 PR 灌入表（`.va` 文本，可被
    /// [`crate::va::parse_table_text`] 读回）。
    pub pr_table: Option<String>,
    /// 「成功但有口径缺口」的说明（例：笛卡尔点没给 CONFIG）。**不许塞错误**。
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------- 名字与引用校验

/// 程序名规则的团队约定策略（**不是 FANUC 合法性**）。
///
/// 真机证实的硬合法性（非空、ASCII、首字符 ASCII 字母、其余字母/数字/下划线、
/// 长度 1..=36）不在这里配置，始终生效。这里只配置可选的 rgx 团队约定：
/// - `max_len`：`Some(n)` 表示再叠加一层“≤n”的团队长度提醒；`None` 表示不叠加。
///   默认 `Some(MAX_PROG_NAME_HARD_LEN)`（即不再比硬上限更严）；`strict()` 用 `Some(12)`。
/// - `require_digit`：是否把“必须含数字”作为团队提醒；默认 `false`。
///
/// 注意：**“必须含数字”只产生 advisory 提醒，绝不 Err**（见 [`lint_program_name`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramNamePolicy {
    /// 团队约定的最大字符数；`None` 表示不检查长度。
    pub max_len: Option<usize>,
    /// 是否把“必须含 ASCII 数字”作为团队提醒（advisory，绝不 Err）。
    pub require_digit: bool,
}

impl Default for ProgramNamePolicy {
    fn default() -> Self {
        // #276：默认放宽到硬上限 36，不要求数字（真机 41.8% 程序名不含数字）。
        Self {
            max_len: Some(MAX_PROG_NAME_HARD_LEN),
            require_digit: false,
        }
    }
}

impl ProgramNamePolicy {
    /// 旧团队约定的**严格**策略（opt-in）：长度 ≤12、必须含数字。
    ///
    /// 供仍想沿用旧“≤12 + 带序号”团队约定的调用方显式选回；默认入口不再用。
    pub fn strict() -> Self {
        Self {
            max_len: Some(MAX_PROG_NAME_LEN),
            require_digit: true,
        }
    }

    /// 只按真机证实的硬合法性判定（不叠加任何团队约定）。
    ///
    /// 与 `default()` 的区别：`default()` 的 `max_len` 也等于硬上限 36，行为等价，
    /// 但语义上这里显式声明“不叠加团队约定”。
    pub fn hard_legality_only() -> Self {
        Self {
            max_len: None,
            require_digit: false,
        }
    }
}

/// 程序名单条问题（硬合法性错误或团队约定提醒）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProgramNameIssue {
    /// 空名（硬错）。
    Empty,
    /// 非 ASCII 字符（硬错；控制器按 latin-1 解释）。
    NonAscii,
    /// 首字符是下划线（硬错；ktrans 报 `Character found is unexpected. Character: _`）。
    LeadingUnderscore,
    /// 首字符不是 ASCII 字母（硬错；含首字符为数字/符号/非 ASCII 的情形）。
    FirstNotAsciiLetter(char),
    /// 出现 ASCII 字母、数字、下划线以外的字符（硬错）。
    InvalidChar(char),
    /// 超过团队约定长度上限（团队约定；真机长度上限待实测）。
    TooLong { len: usize, max: usize },
    /// 不含 ASCII 数字（团队防御约定，非 FANUC 合法性）。
    MissingDigit,
}

impl ProgramNameIssue {
    /// 稳定机器码（脚本/对拍用；文案可改，码是判据身份）。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::NonAscii => "non_ascii",
            Self::LeadingUnderscore => "leading_underscore",
            Self::FirstNotAsciiLetter(_) => "first_not_ascii_letter",
            Self::InvalidChar(_) => "invalid_char",
            Self::TooLong { .. } => "too_long",
            Self::MissingDigit => "missing_digit",
        }
    }

    /// 是否真机证实的硬合法性错误。
    ///
    /// 超过硬长度上限 [`MAX_PROG_NAME_HARD_LEN`] 的 `TooLong` 也算硬错；只有
    /// 低于/等于硬上限的 `TooLong`（如 `strict()` 的 12）才算团队提醒。
    pub fn is_hard(&self) -> bool {
        match self {
            Self::Empty
            | Self::NonAscii
            | Self::LeadingUnderscore
            | Self::FirstNotAsciiLetter(_)
            | Self::InvalidChar(_) => true,
            Self::TooLong { max, .. } => *max >= MAX_PROG_NAME_HARD_LEN,
            Self::MissingDigit => false,
        }
    }

    /// 是否 rgx 团队约定（非 FANUC 合法性）。
    pub fn is_team(&self) -> bool {
        match self {
            Self::TooLong { max, .. } => *max < MAX_PROG_NAME_HARD_LEN,
            Self::MissingDigit => true,
            _ => false,
        }
    }

    /// 人读原因（文案如实标注依据类别）。
    pub fn message(&self) -> String {
        match self {
            Self::Empty => "不能为空".to_string(),
            Self::NonAscii => "只能 ASCII 字符（控制器按 latin-1 解释，请改成 ASCII）".to_string(),
            Self::LeadingUnderscore => {
                "首字符不能是下划线（ktrans 报 Character found is unexpected. Character: _）"
                    .to_string()
            }
            Self::FirstNotAsciiLetter(_) => {
                "首字符必须是 ASCII 字母（ktrans 拒 1prog 等非法开头）".to_string()
            }
            Self::InvalidChar(_) => "只能用 ASCII 字母、数字与下划线".to_string(),
            Self::TooLong { max, .. } => {
                if *max >= MAX_PROG_NAME_HARD_LEN {
                    format!("超过 {max} 字符上限（真机最长 35，36 为 +1 边界仍待实测）")
                } else {
                    format!("超过 {max} 字符（团队约定，真机长度上限待实测）")
                }
            }
            Self::MissingDigit => {
                "必须含数字（团队防御约定：同名 COPY OVERWRITE 不可靠，会跑到别的程序）".to_string()
            }
        }
    }
}

impl std::fmt::Display for ProgramNameIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// 程序名分类结果：**真机证实的合法性**与**团队约定**分开，便于分别断言/解释。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProgramNameClassification {
    /// 真机证实的合法性硬错（空名、非 ASCII、首字符不是 ASCII 字母、出现非法字符）。
    pub hard_errors: Vec<ProgramNameIssue>,
    /// rgx 团队约定（超长、缺数字）——非 FANUC 合法性，按 [`ProgramNamePolicy`] 配置。
    pub team_warnings: Vec<ProgramNameIssue>,
}

impl ProgramNameClassification {
    /// 是否满足真机证实的硬合法性（忽略团队约定）。
    pub fn is_legal(&self) -> bool {
        self.hard_errors.is_empty()
    }

    /// 是否同时满足硬合法性与当前策略下的团队约定（默认入口口径）。
    pub fn is_valid(&self) -> bool {
        self.hard_errors.is_empty() && self.team_warnings.is_empty()
    }

    /// 全部原因（硬错在前、团队约定在后；兼容旧 `issues` 展示顺序）。
    pub fn messages(&self) -> Vec<String> {
        self.hard_errors
            .iter()
            .chain(self.team_warnings.iter())
            .map(ProgramNameIssue::message)
            .collect()
    }
}

/// 按默认策略（#276：长度≤36、不要求数字）分类程序名。
pub fn classify_program_name(name: &str) -> ProgramNameClassification {
    classify_program_name_with_policy(name, &ProgramNamePolicy::default())
}

/// Advisory lint（**永不报错**）：把“必须含数字”等团队防御性提醒列出，供 UI/CLI 提示。
///
/// 只返回 advisory 项（当前仅 `missing_digit`），不返回 `hard_errors`；调用方决定如何展示。
/// 判据与“是否合法”无关：合法名也可能缺数字（真机 41.8% 如此）。
pub fn lint_program_name(name: &str) -> Vec<ProgramNameIssue> {
    let mut out = Vec::new();
    if !name.is_empty() && !name.chars().any(|c| c.is_ascii_digit()) {
        out.push(ProgramNameIssue::MissingDigit);
    }
    out
}

/// 按给定策略分类程序名：硬合法性始终生效，团队约定由 `policy` 控制。
pub fn classify_program_name_with_policy(
    name: &str,
    policy: &ProgramNamePolicy,
) -> ProgramNameClassification {
    let mut out = ProgramNameClassification::default();
    if name.is_empty() {
        out.hard_errors.push(ProgramNameIssue::Empty);
        return out;
    }
    if !name.is_ascii() {
        out.hard_errors.push(ProgramNameIssue::NonAscii);
    }
    let first = name.chars().next().expect("non-empty checked above");
    if first == '_' {
        out.hard_errors.push(ProgramNameIssue::LeadingUnderscore);
    } else if !first.is_ascii_alphabetic() {
        out.hard_errors
            .push(ProgramNameIssue::FirstNotAsciiLetter(first));
    }
    if let Some(ch) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '_'))
    {
        out.hard_errors.push(ProgramNameIssue::InvalidChar(ch));
    }
    // 硬长度上限（#276 新规则 len 1..=36）：超 36 一律硬错。
    let len = name.chars().count();
    if len > MAX_PROG_NAME_HARD_LEN {
        out.hard_errors.push(ProgramNameIssue::TooLong {
            len,
            max: MAX_PROG_NAME_HARD_LEN,
        });
    }
    // 团队长度约定（opt-in，如 strict() 的 12）：只在未触发硬长度上限时补一条提醒，
    // 避免对已硬拒的超长名重复报两条 TooLong。
    let team_max = policy
        .max_len
        .filter(|max| *max < MAX_PROG_NAME_HARD_LEN && len > *max);
    if let Some(max) = team_max {
        out.team_warnings
            .push(ProgramNameIssue::TooLong { len, max });
    }
    if policy.require_digit && !name.chars().any(|c| c.is_ascii_digit()) {
        out.team_warnings.push(ProgramNameIssue::MissingDigit);
    }
    out
}

fn program_name_issue_to_error(name: &str, issue: &ProgramNameIssue) -> EmitError {
    match issue {
        ProgramNameIssue::NonAscii => EmitError::NonAscii {
            field: "程序名",
            value: name.to_string(),
        },
        other => EmitError::BadProgramName {
            name: name.to_string(),
            why: other.message(),
        },
    }
}

/// 校验 rgx 写面程序名（`emit ls --name` / MCP `emit_ls` / GUI 导出共用口径）。
///
/// 规则分两类，文案与文档不许混写（分类结果见 [`ProgramNameClassification`]）：
/// - **真机实测依据（硬合法性，始终拒绝）**：非空、只收 ASCII、**中间下划线合法**
///   （KTRANS V9.40 `PROGRAM my_prog` exit 0；ROBOGUIDE `FA_CTRL`）；只拒首字符非法
///   （`_prog` 报 `Character found is unexpected. Character: _`、`1prog` 报错）；
///   其余字符只能是字母/数字/下划线；长度 `1..=36`（[`MAX_PROG_NAME_HARD_LEN`]）。
/// - **rgx 团队约定（不是 FANUC 合法性，advisory，按 [`ProgramNamePolicy`] 可配置）**：
///   “必须含数字”：防同名 `COPY OVERWRITE` 不可靠（实测发「零位」却跑到 `J2=51.32`）。
///   **只提示、绝不 Err**（见 [`lint_program_name`]）。
///
/// 默认入口 [`check_program_name`] 使用 [`ProgramNamePolicy::default`]（#276 已放宽：
/// 长度至 36、不要求数字），因此真机名（`CAP_PRESSURE` 等）默认即通过；仍要旧团队
/// 严格约定时用 [`check_program_name_with_policy`] + [`ProgramNamePolicy::strict`]。
pub fn check_program_name(name: &str) -> Result<(), EmitError> {
    check_program_name_with_policy(name, &ProgramNamePolicy::default())
}

/// 按给定策略校验程序名：硬合法性始终拒绝；团队约定按 `policy` 决定是否拒绝。
///
/// **只拦硬错与团队长度（`TooLong`）**；“必须含数字”(`MissingDigit`) 降为 advisory，绝不 Err。
pub fn check_program_name_with_policy(
    name: &str,
    policy: &ProgramNamePolicy,
) -> Result<(), EmitError> {
    let classification = classify_program_name_with_policy(name, policy);
    // 报错优先级（非 ASCII → 超长 → 首字符 → 非法字符）。**只拦硬错与团队长度(TooLong)**；
    // “必须含数字”(MissingDigit) 降为 advisory，绝不 Err。
    fn issue_rank(issue: &ProgramNameIssue) -> u8 {
        match issue {
            ProgramNameIssue::Empty => 0,
            ProgramNameIssue::NonAscii => 1,
            ProgramNameIssue::TooLong { .. } => 2,
            ProgramNameIssue::LeadingUnderscore => 3,
            ProgramNameIssue::FirstNotAsciiLetter(_) => 4,
            ProgramNameIssue::InvalidChar(_) => 5,
            ProgramNameIssue::MissingDigit => 6,
        }
    }
    let blocking = classification.hard_errors.iter().chain(
        classification
            .team_warnings
            .iter()
            .filter(|i| matches!(i, ProgramNameIssue::TooLong { .. })),
    );
    if let Some(issue) = blocking.min_by_key(|issue| issue_rank(issue)) {
        return Err(program_name_issue_to_error(name, issue));
    }
    Ok(())
}

/// 校验 `--out` 的文件名与程序名一致（`/PROG` 名 = 文件名，控制器实测要求）。
///
/// `file` 传文件名（可带 `.ls` 后缀、可带目录）；比较时忽略目录与后缀大小写。
pub fn check_out_name(name: &str, file: &str) -> Result<(), EmitError> {
    let stem = std::path::Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file);
    let stem = stem
        .strip_suffix(".ls")
        .or_else(|| stem.strip_suffix(".LS"))
        .unwrap_or(stem);
    if stem == name {
        return Ok(());
    }
    Err(EmitError::NameFileMismatch {
        name: name.to_string(),
        file: stem.to_string(),
    })
}

// ---------------------------------------------------------------- 速度/终止渲染

/// 解析速度串（`100%` / `200mm/sec` / `90deg/sec` / `0.5sec`）。
///
/// 这是「三选一」的唯一实现：CLI 的 `--joint-speed` 与未来的 MCP 入参都走这里
/// （口径只留一份）。**空串不做默认值** —— 从秒推不出百分比，那正是「凭空造 %」。
pub fn parse_speed_spec(spec: &str) -> Result<Speed, EmitError> {
    let t = spec.trim();
    if t.is_empty() {
        return Err(EmitError::BadSpeedSpec {
            spec: spec.to_string(),
            why: "空串没有默认值",
        });
    }
    let lower = t.to_ascii_lowercase();
    let bad = |why: &'static str| EmitError::BadSpeedSpec {
        spec: spec.to_string(),
        why,
    };
    let positive = |v: f64| v.is_finite() && v > 0.0;
    if let Some(num) = lower.strip_suffix("mm/sec") {
        let v: f64 = num.trim().parse().map_err(|_| bad("数值部分解析失败"))?;
        if !positive(v) {
            return Err(bad("速度必须为正"));
        }
        return Ok(Speed::MmPerSec(v));
    }
    if let Some(num) = lower.strip_suffix("deg/sec") {
        let v: f64 = num.trim().parse().map_err(|_| bad("数值部分解析失败"))?;
        if !positive(v) {
            return Err(bad("速度必须为正"));
        }
        return Ok(Speed::DegPerSec(v));
    }
    if let Some(num) = lower.strip_suffix("sec") {
        let v: f64 = num.trim().parse().map_err(|_| bad("数值部分解析失败"))?;
        if !positive(v) {
            return Err(bad("时长必须为正"));
        }
        return Ok(Speed::Sec(v));
    }
    if let Some(num) = t.strip_suffix('%') {
        let v: f64 = num.trim().parse().map_err(|_| bad("百分比数值解析失败"))?;
        if !(v > 0.0 && v <= 100.0) {
            return Err(bad("百分比必须在 (0, 100] 内"));
        }
        return Ok(Speed::Percent(v));
    }
    Err(bad("只认 % / mm/sec / deg/sec / sec 后缀"))
}

/// 速度 → `.ls` 片段。`Speed::Other("")` 返回空串（只用于圆弧中点行）。
///
/// `Percent` 是本仓 `ls::Speed` 的 **`f64`**（不是 u8），小数位按需保留。
pub fn render_speed(s: &Speed) -> Result<String, EmitError> {
    let bad = |spec: String, why: &'static str| EmitError::BadSpeedSpec { spec, why };
    let finite_positive = |v: f64, spec: String, why: &'static str| -> Result<(), EmitError> {
        if !v.is_finite() {
            return Err(bad(spec, "必须是有限数（拒绝 NaN / ±Inf / 溢出）"));
        }
        if v <= 0.0 {
            return Err(bad(spec, why));
        }
        Ok(())
    };
    Ok(match s {
        Speed::Percent(v) => {
            if !v.is_finite() {
                return Err(bad(
                    format!("{v}%"),
                    "百分比必须是有限数（拒绝 NaN / ±Inf）",
                ));
            }
            if *v <= 0.0 || *v > 100.0 {
                return Err(bad(format!("{v}%"), "百分比必须在 (0, 100] 内"));
            }
            let base = if (v.fract()).abs() < f64::EPSILON {
                format!("{v:.0}%")
            } else {
                format!("{v:.1}%")
            };
            if rendered_positive(base.trim_end_matches('%')) {
                base
            } else {
                let precise = format!("{}%", trim_fixed(*v, 15));
                if rendered_positive(precise.trim_end_matches('%')) {
                    precise
                } else {
                    return Err(bad(
                        format!("{v}%"),
                        "数值过小：按 15 位小数渲染后仍为 0（拒绝写出 0 速度）",
                    ));
                }
            }
        }
        Speed::MmPerSec(v) => {
            finite_positive(*v, format!("{v}mm/sec"), "线速度必须为正")?;
            let token = render_nonzero_num(*v, "mm/sec")?;
            format!("{token}mm/sec")
        }
        Speed::DegPerSec(v) => {
            finite_positive(*v, format!("{v}deg/sec"), "角速度必须为正")?;
            let token = render_nonzero_num(*v, "deg/sec")?;
            format!("{token}deg/sec")
        }
        Speed::Sec(v) => {
            finite_positive(*v, format!("{v}sec"), "时长必须为正")?;
            let token = render_nonzero_num(*v, "sec")?;
            format!("{token}sec")
        }
        Speed::Other(s) if s.is_empty() => String::new(),
        Speed::Other(s) => return Err(EmitError::UnrenderableSpeed(Speed::Other(s.clone()))),
    })
}

/// 终止 → `.ls` 片段。`Termination::Other("")` 返回空串（只用于圆弧中点行）。
pub fn render_termination(t: &Termination) -> Result<String, EmitError> {
    Ok(match t {
        Termination::Fine => "FINE".to_string(),
        Termination::Cnt(n) if *n <= 100 => format!("CNT{n}"),
        Termination::Cnt(n) => {
            return Err(EmitError::UnrenderableTermination(Termination::Cnt(*n)));
        }
        Termination::Other(s) if s.is_empty() => String::new(),
        Termination::Other(s) => {
            return Err(EmitError::UnrenderableTermination(Termination::Other(
                s.clone(),
            )));
        }
    })
}

/// 数值渲染：最多 3 位小数，去掉多余的零（`200.000` → `200`，`30.5` → `30.5`）。
fn trim_fixed(v: f64, decimals: usize) -> String {
    let mut s = format!("{v:.decimals$}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".to_string() } else { s }
}

fn rendered_positive(token: &str) -> bool {
    token.parse::<f64>().is_ok_and(|v| v > 0.0)
}

/// 速度标量渲染：常规 3 位小数；仅当正数会被舍成 `0` 时提升精度到 15 位，
/// 仍无法渲染为正数则报错，绝不写出 `0mm/sec`/`0sec` 假速度。
fn render_nonzero_num(v: f64, unit: &str) -> Result<String, EmitError> {
    let base = trim_fixed(v, 3);
    if rendered_positive(&base) {
        return Ok(base);
    }
    let precise = trim_fixed(v, 15);
    if rendered_positive(&precise) {
        return Ok(precise);
    }
    Err(EmitError::BadSpeedSpec {
        spec: format!("{v}{unit}"),
        why: "数值过小：按 15 位小数渲染后仍为 0（拒绝写出 0 速度）",
    })
}

// ---------------------------------------------------------------- 集中输入校验

const JOINT_AXES: [&str; 6] = ["J1", "J2", "J3", "J4", "J5", "J6"];
const CARTESIAN_AXES: [&str; 6] = ["X", "Y", "Z", "W", "P", "R"];

/// COMMENT / CONFIG 只允许 ASCII 可见字符（0x20..=0x7E），控制字符与 DEL 全拒。
fn is_visible_ascii(c: char) -> bool {
    c.is_ascii_graphic() || c == ' '
}

fn validate_comment(field: &'static str, index: Option<u32>, value: &str) -> Result<(), EmitError> {
    if !value.is_ascii() {
        return Err(EmitError::NonAscii {
            field,
            value: value.to_string(),
        });
    }
    let bad = |why: &'static str| EmitError::BadComment {
        field,
        index,
        value: value.to_string(),
        why,
    };
    if value.len() > MAX_COMMENT_LEN {
        return Err(bad("长度超过 128 字符"));
    }
    if value.contains('"') || value.contains('\'') || value.contains('\\') {
        return Err(bad(
            "不能含引号或反斜杠（双引号包裹 /ATTR 与 /POS 注释，单引号包裹 PR 表注释）",
        ));
    }
    if value.chars().any(|c| !is_visible_ascii(c)) {
        return Err(bad("含控制字符或 DEL（只允许 ASCII 可见字符）"));
    }
    Ok(())
}

fn validate_config(index: u32, value: &str) -> Result<(), EmitError> {
    let bad = |why: &'static str| EmitError::BadConfig {
        index,
        value: value.to_string(),
        why,
    };
    if value.is_empty() {
        return Err(bad("不能为空"));
    }
    if !value.is_ascii() {
        return Err(bad("含非 ASCII 字符"));
    }
    if value.len() > MAX_CONFIG_LEN {
        return Err(bad("长度超过 64 字符"));
    }
    if value.contains('\'') || value.contains('"') {
        return Err(bad("不能含引号"));
    }
    if value.chars().any(|c| !is_visible_ascii(c)) {
        return Err(bad("含控制字符或 DEL（只允许 ASCII 可见单行字符）"));
    }
    Ok(())
}

/// 集中校验一个点：6 个数值有限、COMMENT / CONFIG 合法、关节点不带 CONFIG。
///
/// `render`、[`render_position_block`] 与 [`render_pr_table_va`] 共用这一入口，
/// 保证不存在绕过校验的 public 写出路径。
fn validate_point(p: &EmitPoint) -> Result<(), EmitError> {
    match p.kind {
        PointKind::Joint(v) => {
            for (i, val) in v.iter().enumerate() {
                if !val.is_finite() {
                    return Err(EmitError::NonFinite {
                        index: p.index,
                        field: JOINT_AXES[i],
                        value: *val,
                    });
                }
            }
        }
        PointKind::Cartesian(v) => {
            for (i, val) in v.iter().enumerate() {
                if !val.is_finite() {
                    return Err(EmitError::NonFinite {
                        index: p.index,
                        field: CARTESIAN_AXES[i],
                        value: *val,
                    });
                }
            }
        }
    }
    if p.is_joint() && p.config.is_some() {
        return Err(EmitError::ConfigOnJointPoint { index: p.index });
    }
    if let Some(c) = &p.comment {
        validate_comment("点位 COMMENT", Some(p.index), c)?;
    }
    if let Some(cfg) = &p.config {
        validate_config(p.index, cfg)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 渲染

/// 生成 `.ls`（默认策略薄包装）。
///
/// 程序名按 [`ProgramNamePolicy::default`] 校验（#276 已放宽：硬合法性 + 长度≤36；
/// “必须含数字”仅 advisory）。仍要旧团队严格约定（≤12 + 含数字）时用 [`render_with_policy`]
/// 传 [`ProgramNamePolicy::strict`]。
pub fn render(req: &EmitRequest) -> Result<EmitOutput, EmitError> {
    render_with_policy(req, &ProgramNamePolicy::default())
}

/// 生成 `.ls`，程序名的**团队约定**由 `policy` 决定（硬合法性始终生效）。
///
/// 步骤（顺序即契约）：校验名字/注释/UT → 校验点与运动的引用关系 → 渲染
/// `/PROG` `/ATTR` `/MN` `/POS` `/END`（**全文 CRLF**）→ **自检**（把产物用
/// [`crate::ls::LsFile::parse_bytes`] 读回来，核对程序名与位置块数）。
///
/// `policy` 只放宽**团队约定**（`max_len` / `require_digit`）；真机证实的硬合法性
/// （非空、ASCII、首字符 ASCII 字母、其余字母/数字/下划线、长度≤36）**始终拒绝**，
/// 不会被 `policy` 放行（`require_digit` 只影响 advisory 提醒，不入 `Err`）。
/// 自检不是装饰：它把「写出来的自己读不回」挡在函数内，而不是留给调用方去猜。
pub fn render_with_policy(
    req: &EmitRequest,
    policy: &ProgramNamePolicy,
) -> Result<EmitOutput, EmitError> {
    check_program_name_with_policy(&req.name, policy)?;
    if let Some(c) = &req.comment {
        validate_comment("COMMENT", None, c)?;
    }
    if req.ut == 0 {
        return Err(EmitError::BadUt(req.ut));
    }
    if req.points.is_empty() && req.motions.is_empty() {
        return Err(EmitError::EmptyProgram);
    }
    if !req.motions.is_empty() && req.points.is_empty() {
        return Err(EmitError::MissingPositions);
    }

    let mut warnings = Vec::new();
    if req.loop_forever {
        warnings.push(
            "loop 形态：`LBL[1]` + `JMP LBL[1]`，不写程序 `END` ⇒ 「连续 RUNNING」的语义\
             必须在控制器窗口实测（本仓离线实现不作数）"
                .to_string(),
        );
    }

    // 点表：索引唯一、从 1 起、帧号合法、关节点不带 CONFIG。
    let mut by_index: Vec<(u32, &EmitPoint)> = Vec::with_capacity(req.points.len());
    for p in &req.points {
        if p.index == 0 {
            return Err(EmitError::BadPosIndex(p.index));
        }
        if by_index.iter().any(|(i, _)| *i == p.index) {
            return Err(EmitError::DuplicatePosIndex(p.index));
        }
        if p.ut == 0 {
            return Err(EmitError::BadUt(p.ut));
        }
        if p.is_joint() && p.config.is_some() {
            return Err(EmitError::ConfigOnJointPoint { index: p.index });
        }
        validate_point(p)?;
        if matches!(p.kind, PointKind::Cartesian(_)) && p.config.is_none() {
            warnings.push(format!(
                "P[{}] 是笛卡尔点但没有 CONFIG：离线可往返，控制器装载行为未核实（FANUC 的 CONFIG 属解支语义，本层无运动学，不代编）",
                p.index
            ));
        }
        by_index.push((p.index, p));
    }
    let find = |index: u32| by_index.iter().find(|(i, _)| *i == index).map(|(_, p)| *p);

    // 运动语句：形态与引用一致性。
    for (mi, m) in req.motions.iter().enumerate() {
        if !m.rest.trim().is_empty() {
            return Err(EmitError::UnrenderedMotionTail { motion: mi });
        }
        if !m.options.is_empty() {
            return Err(EmitError::UnrenderedMotionOption { motion: mi });
        }
        if m.motion == MotionType::Arc {
            return Err(EmitError::UnsupportedMotionType {
                motion: mi,
                motion_type: m.motion,
            });
        }
        if m.pos_refs.is_empty() {
            return Err(EmitError::NoMotionRefs { motion: mi });
        }
        for r in &m.pos_refs {
            let Some(p) = find(r.index) else {
                return Err(EmitError::UnknownPosIndex {
                    motion: mi,
                    index: r.index,
                });
            };
            let ok = match m.motion {
                MotionType::Joint => p.is_joint(),
                _ => !p.is_joint(),
            };
            if !ok {
                return Err(EmitError::MotionTypeMismatch {
                    motion: mi,
                    index: r.index,
                });
            }
        }
        if m.motion == MotionType::Joint && matches!(&m.speed, Speed::Other(s) if s.is_empty()) {
            return Err(EmitError::MissingJointSpeed { motion: mi });
        }
    }

    let mut out = String::with_capacity(1024);
    out.push_str(&format!("/PROG  {}\r\n", req.name));
    // ⚠ **头字段形态来自 2026-12-08 的真机对拍（C1）**：本机 ROBOGUIDE V9.40179 的
    // ASCII 装载器**拒收**只有 OWNER/FILE_NAME/DEFAULT_GROUP 的简化头 ⇒ 回
    // `ASBN-009 on line 10, column 5` + `ASBN-092 Undefined instruction` + `ASBN-002`。
    // ⇒ 头字段按**实测被接受**的形态写全。
    // ⚠ 仓内 `tests/fixtures/program_synth.ls` **只是格式像 .ls 的合成件**，
    // **从未被 RG 装载器验证过** ⇒ 不可当「RG 接受形态」的依据。
    out.push_str("/ATTR\r\n");
    out.push_str("OWNER\t\t= MNEDITOR;\r\n");
    let comment = req.comment.as_deref().unwrap_or(req.name.as_str());
    out.push_str(&format!("COMMENT\t\t= \"{comment}\";\r\n"));
    out.push_str("PROG_SIZE\t= 0;\r\n");
    out.push_str("CREATE\t\t= DATE 26-12-08  TIME 00:00:00;\r\n");
    out.push_str("MODIFIED\t= DATE 26-12-08  TIME 00:00:00;\r\n");
    // 实测被接受的形态里 `FILE_NAME` 是**空的**（由装载器自己填）。
    out.push_str("FILE_NAME\t= ;\r\n");
    out.push_str("VERSION\t\t= 0;\r\n");
    out.push_str(&format!(
        "LINE_COUNT\t= {};\r\n",
        req.motions.len() + if req.loop_forever { 2 } else { 0 }
    ));
    out.push_str("MEMORY_SIZE\t= 0;\r\n");
    out.push_str("PROTECT\t\t= READ_WRITE;\r\n");
    out.push_str("TCD:  STACK_SIZE\t= 0,\r\n");
    out.push_str("      TASK_PRIORITY\t= 50,\r\n");
    out.push_str("      TIME_SLICE\t= 0,\r\n");
    out.push_str("      BUSY_LAMP_OFF\t= 0,\r\n");
    out.push_str("      ABORT_REQUEST\t= 0,\r\n");
    out.push_str("      PAUSE_REQUEST\t= 0;\r\n");
    // F99：`DEFAULT_GROUP` 不能写 `1,1,*,*,*`；`1,*,*,*,*` 实测可过。
    out.push_str("DEFAULT_GROUP\t= 1,*,*,*,*;\r\n");
    out.push_str("CONTROL_CODE\t= 00000000 00000000;\r\n");
    // `/APPL` 段：实测被接受的形态里有（缺它装载器也拒）。
    out.push_str("/APPL\r\n");
    out.push_str("  SPOT : TRUE ; \r\n");
    out.push_str("  SPOT Welding Equipment Number : 1 ; \r\n");
    out.push_str("/MN\r\n");

    // 循环形态：`LBL[1]` 占第 1 行，运动行顺延，`JMP LBL[1]` 收尾。
    // 单程形态保持原样（第 1 行就是第 1 条运动）。
    let line_offset = if req.loop_forever {
        // 尾部分号不能省：控制器真实程序（`L10SIM_PNS02/UD1/PLOOP.LS`）
        // 写的是 `   1:  LBL[1] ;`。不带 `;` 的形态 2026-12-12 实测被装载器拒收
        // （`COPY FILE` 回 `Error occurred during load`），而本仓 `compat ls` 当时判可装载
        // ⇒ 那条离线判据对 LBL/JMP 有洞，见 docs/k4-cr14-result.md §十三。
        out.push_str("   1:  LBL[1] ;\r\n");
        1usize
    } else {
        0usize
    };

    for (mi, m) in req.motions.iter().enumerate() {
        let line = render_motion_line(mi + line_offset, m, req)?;
        out.push_str(&line);
        out.push_str("\r\n");
    }

    if req.loop_forever {
        let n = req.motions.len() + 2;
        out.push_str(&format!("{n:>4}:  JMP LBL[1] ;\r\n"));
    }

    out.push_str("/POS\r\n");
    if !req.positions_to_pr {
        for p in &req.points {
            out.push_str(&render_position_block(p)?);
            // 每个 `/POS` 块后面跟一个空行（与实测能被装载器接受的参照文件同形）。
            // ⚠ **空行本身不是要求**（2026-12-08 实测：有空行/没空行都收，工位真实程序
            // `T3A.LS` 也没有空行）——这里跟参照同形只是为了少一次意外。
            out.push_str("\r\n\r\n");
        }
    }
    out.push_str("/END\r\n");

    // 自检：产物必须能被读面读回（程序名 + 位置块数）。
    let parsed = crate::ls::LsFile::parse_bytes(out.as_bytes())
        .map_err(|_| EmitError::InternalRoundTrip("生成的 .ls 读不回来"))?;
    if parsed.program_name != req.name {
        return Err(EmitError::InternalRoundTrip("/PROG 名与请求不一致"));
    }
    let want_blocks = if req.positions_to_pr {
        0
    } else {
        req.points.len()
    };
    if parsed.positions.len() != want_blocks || parsed.pos_blocks_seen != want_blocks {
        return Err(EmitError::InternalRoundTrip("位置块数与请求不一致"));
    }

    let pr_table = if req.positions_to_pr {
        // PR 号 = 点索引（引用关系一一对应，不重新编号）。
        Some(render_pr_table_va(&req.points)?)
    } else {
        None
    };

    Ok(EmitOutput {
        ls: out.into_bytes(),
        pr_table,
        warnings,
    })
}

/// 一条运动语句的文本（不含换行）。
///
/// 行号右对齐到 4 列（与 `tests/fixtures/program_synth.ls` 同款 `   1:  `）。
/// 圆弧「中点行」形态：`C` 只有一个引用且速度/终止都为空 ⇒ 尾部不写速度与终止
/// （FANUC 的 `C P[via]` + `C P[to] 100mm/sec FINE` 成对写法）。
fn render_motion_line(mi: usize, m: &MotionStmt, req: &EmitRequest) -> Result<String, EmitError> {
    let tag = match m.motion {
        MotionType::Joint => "J",
        MotionType::Linear => "L",
        MotionType::Circle => "C",
        MotionType::Arc => {
            return Err(EmitError::UnsupportedMotionType {
                motion: mi,
                motion_type: m.motion,
            });
        }
    };
    let refs = m
        .pos_refs
        .iter()
        .map(|r: &PosRef| {
            let reg = r.reg || req.positions_to_pr;
            if reg {
                format!("PR[{}]", r.index)
            } else {
                format!("P[{}]", r.index)
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let speed = render_speed(&m.speed)?;
    let term = render_termination(&m.termination)?;
    let via_line = m.motion == MotionType::Circle
        && m.pos_refs.len() == 1
        && speed.is_empty()
        && term.is_empty();
    let mut body = format!("{tag} {refs}");
    if !via_line {
        if speed.is_empty() {
            // 只有圆弧中点行允许没有速度；其它形态缺速度就是缺信息。
            return Err(EmitError::UnrenderableSpeed(m.speed.clone()));
        }
        body.push(' ');
        body.push_str(&speed);
        if !term.is_empty() {
            body.push(' ');
            body.push_str(&term);
        }
    }
    // 帧号（运动行的 UF/UT 由 /POS 记录承载；这里只记录引用）。
    // 圆弧中点行（`C P[via]`）**不能带尾部 `    ;`**：读面把「速度/终止都空」当圆弧
    // 中点的识别条件，尾部冒号会让速度变成 `Other(";")`，于是 `rgx check` 判
    // 「未识别的终止类型」（实测）。`tests/fixtures/program_synth.ls:3` 就是无 `;` 的写法。
    if via_line {
        return Ok(format!("{:>4}:  {body}", mi + 1));
    }
    Ok(format!("{:>4}:  {body}    ;", mi + 1))
}

/// 一个 `/POS` 块的文本（不含结尾换行）。
///
/// 关节块：`GP1:` + `UF/UT` + `J1..J6`（**度**、3 位小数、`J1 = ` 带空格），
/// **绝不写 `CONFIG`**（`ASBN-082`）。
///
/// 笛卡尔块：`GP1:` + `UF/UT` + 可选 `CONFIG` + `X/Y/Z/W/P/R`；口径是
/// 「**给了 CONFIG 就原样写；没给就不写且必须带 warning**」——写面无运动学，
/// 代编解支会把机器人送到同一姿态的另一个关节解上。
pub fn render_position_block(p: &EmitPoint) -> Result<String, EmitError> {
    validate_point(p)?;
    let mut s = String::new();
    let name = p
        .comment
        .as_deref()
        .map(|c| format!("P[{}:\"{c}\"]", p.index))
        .unwrap_or_else(|| format!("P[{}]", p.index));
    s.push_str(&format!("{name}{{\r\n   GP1:\r\n"));
    match p.kind {
        PointKind::Joint(j) => {
            s.push_str(&format!("\tUF : {}, UT : {},\r\n", p.uf, p.ut));
            // ⚠ **每个 J 独占一行**（2026-12-08 真机对拍实测形态）：RG 装载器不收
            // 「一行塞多个 J」的写法 ⇒ 那会被读成未定义指令（ASBN-092）。
            for (i, v) in j.iter().enumerate() {
                s.push_str(&format!("\tJ{} = {:>9.3} deg", i + 1, v));
                if i + 1 < j.len() {
                    s.push_str(",\r\n");
                } else {
                    s.push_str("\r\n");
                }
            }
        }
        PointKind::Cartesian(x) => {
            if let Some(cfg) = &p.config {
                s.push_str(&format!(
                    "\tUF : {}, UT : {},\t\tCONFIG : '{cfg}',\r\n",
                    p.uf, p.ut
                ));
            } else {
                s.push_str(&format!("\tUF : {}, UT : {},\r\n", p.uf, p.ut));
            }
            s.push_str(&format!(
                "\tX = {:>9.3}  mm,\tY = {:>9.3}  mm,\tZ = {:>9.3}  mm,\r\n",
                x[0], x[1], x[2]
            ));
            s.push_str(&format!(
                "\tW = {:>9.3} deg,\tP = {:>9.3} deg,\tR = {:>9.3} deg\r\n",
                x[3], x[4], x[5]
            ));
        }
    }
    s.push('}');
    s.push(';');
    Ok(s)
}

/// ROBOGUIDE ASCII `.LS` 装载器的**兼容判定**（2026-12-08 真机实测规则）。
///
/// 规则来源：本机 ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST`，用「已知能被装载器
/// 接受的文件」做对照，逐项替换后定位。完整证据见 `docs/rg-accept-rules.md`。
///
/// 已知会**被拒**的形态：
/// - **圆弧 `C` 指令**：在实测能编译的骨架（T3A）上加圆弧仍被拒
///   ⇒ `ASBN-009 on line N, column M` + `ASBN-092 Undefined instruction`
///   + `ASBN-002 Error occurred during load`。⇒ 含弧的 `.ls` **装不进控制器**。
/// - **关节位置块带 `CONFIG`**：`ASBN-082`（Syntax error in position data）。
///   ⚠ **082 不是这条的专属码**：笛卡尔块**缺** `CONFIG` 也报 082
///   （2026-12-08 实测，见下条）⇒ 不能拿「有 082」反推是哪一条。
/// - **笛卡尔位置块缺 `CONFIG`**：实测拒收（2026-12-08：删掉
///   `CONFIG : 'N U T, 0, 0, 0',` 后报 `ASBN-009 on line 53, column 9` + `ASBN-082`）。
/// - **`GP2:`（外部轴）块**：实测拒收，控制器报 `ASBN-038 Invalid group number`
///   （2026-12-08 `T2MOT.LS`；可能伴随 `ASBN-009`/`092` 行）。
/// - **有位置块 `P[n]{` 却缺 `/POS` 段头**：实测拒收（2026-12-12，探针 `FA_M3`）
///   ⇒ `ASBN-009 on line 27, column 2` + `ASBN-031 Expecting ':'`。
/// - **`/MN` 里的语句行没有 `n:` 行号前缀**：实测拒收（2026-12-12，探针 `FA_M4`）
///   ⇒ `ASBN-009 on line 27, column 5` + `ASBN-031 Expecting ':'`。
///   空行与 `!` / `//` 注释行不算语句行。
/// - **`LBL[n]` / `JMP LBL[n]` 语句行缺尾部分号**：实测拒收（2026-12-12，`--loop` 首投）
///   ⇒ `COPY FILE` 回 `Error occurred during load`、程序未注册；补成 `LBL[1] ;` /
///   `JMP LBL[1] ;` 后一次通过（真实程序 `PLOOP.LS` 同形）。
///
/// 已知**不构成**问题的（实测别踩坑）：
/// - `/APPL` 段可有可无；`/POS` 块后要不要空行都行；行号后的空格数无关。
///
/// 这份判定是**唯一的兼容判据来源**：CLI 的 `rg_loadable` 字段、
/// `--require-rg-loadable` 开关、MCP 工具都调它，别处不许另写一套。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RgCompat {
    /// 能否被 RG 的 ASCII `.LS` 装载器接受。
    pub loadable: bool,
    /// 不满足的原因（中文，人看）。
    pub reasons: Vec<String>,
    /// 与 [`RgCompat::reasons`] **一一对应**（同序同长）的稳定错因码，给脚本/对拍用。
    ///
    /// 为什么要有码：原因是人话，会改措辞；码是判据的身份。对拍与门禁只认码：
    /// `arc_c`（圆弧）/ `bare_lf`（裸 LF）/ `lone_cr`（孤立 CR）/ `double_cr`（双 CR
    /// `\r\r\n`）/ `joint_config`（关节块带 CONFIG）/
    /// `attr_incomplete`（`/ATTR` 缺字段或 `DEFAULT_GROUP` 写错）/ `prog_file_mismatch`
    /// （`/PROG` 名 ≠ 文件名）/
    /// `gp2_unsupported`（外部轴 `GP2`）/ `ut_zero`（`UT : 0`）/
    /// `joint_multi_per_line`（一行多个 J）/ `cartesian_no_config`（笛卡尔块缺 CONFIG）/
    /// `pos_section_comment`（`/POS` 里的 `!` 注释行）/ `pos_section_missing`
    /// （有位置块但缺 `/POS` 段头）/ `mn_line_without_number`（`/MN` 语句行缺 `n:` 行号）/
    /// `lbl_jmp_without_semicolon`（`LBL`/`JMP` 语句行缺尾部分号）。
    pub codes: Vec<&'static str>,
}

/// 行尾异常的错因码（[`RgCompat::crlf_only`] 认这三个）。
pub const LINE_ENDING_CODES: [&str; 3] = ["bare_lf", "lone_cr", "double_cr"];

impl RgCompat {
    /// 行尾是否**只有单 CRLF**（没有裸 LF / 孤立 CR / 双 CR）。
    ///
    /// 只回答「行尾」这一维：`crlf_only() == true` **不代表**可装载（可能还有圆弧
    /// 或块形态问题）；反过来 `loadable == false` 也不一定是行尾问题。
    pub fn crlf_only(&self) -> bool {
        !self.codes.iter().any(|c| LINE_ENDING_CODES.contains(c))
    }
}

/// 判定一份 **`.ls` 字节** 是否满足 RG 装载器的接受条件。
///
/// 这是兼容判定的**唯一实现**：CLI 的 `--require-rg-loadable`、`rg_loadable` 字段、
/// 后续的 `rgx check` / MCP 工具都调它，别处不许另写一套。
///
/// 判据来自 2026-12-08 的真机实测（本机 ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST`）：
/// 用「已知能被装载器接受的文件」做对照，逐项替换后定位。证据见
/// `docs/rg-accept-rules.md`。
pub fn rg_compat_bytes(bytes: &[u8]) -> RgCompat {
    // 旧入口：不知道文件名 ⇒ 「/PROG 名 == 文件名」这条不查（其余判据完全一致）。
    rg_compat_bytes_named(bytes, None)
}

/// 同上，但**带上文件名（去扩展名）**，才能查「`/PROG` 名 == 文件名」。
///
/// 为什么需要这个名字：实测同一份字节内容，文件名叫 `RGXREF01.LS` 就注册、改名
/// `RGXM11.LS` 就拒收（`Error occurred during load`）⇒ 这一条判据缺文件名就根本判不了。
/// 调用方（`rgx diff-rg` 等）从实际写盘/待装载的文件名里取 stem 传进来；
/// `None` ⇒ 这条不查（旧入口 [`rg_compat_bytes`] 的语义，向后兼容）。
pub fn rg_compat_bytes_named(bytes: &[u8], file_stem: Option<&str>) -> RgCompat {
    let mut reasons: Vec<String> = Vec::new();
    let mut codes: Vec<&'static str> = Vec::new();
    // 原因与码必须同序同长地成对入账，否则「码→原因」映射会错位。
    macro_rules! fail {
        ($code:expr, $reason:expr) => {{
            codes.push($code);
            reasons.push($reason);
        }};
    }

    // ① 行尾必须全是**单 CRLF**（规则 1）：LF 版控制器直接回 `Error occurred during load`。
    //
    // 三种异常要分得开（旧实现只数「`\n` 数 == `\r\n` 数」，对 `\r\r\n` 判不出来；
    // 2026-12-08 探针实测过行尾双 CR：能解析、但装载行为异常）：
    // - 裸 LF（`\n` 前面不是 `\r`）；
    // - 孤立 CR（`\r` 后面不是 `\n`，典型是旧 Mac 行尾）；
    // - 双 CR（`\r\r\n`，一行尾巴多一个 CR）。
    // 三者互斥地数：`\r\n` 校成一双就被吞掉，不会被重复计账。
    let mut crlf = 0usize;
    let mut bare_lf = 0usize;
    let mut lone_cr = 0usize;
    let mut double_cr = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                crlf += 1;
                i += 2;
            }
            b'\r' if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') => {
                double_cr += 1;
                i += 3;
            }
            b'\r' => {
                lone_cr += 1;
                i += 1;
            }
            b'\n' => {
                bare_lf += 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if bare_lf > 0 {
        fail!(
            "bare_lf",
            format!(
                "行尾混了裸 LF（{bare_lf} 处裸 LF、{crlf} 处 CRLF）：RG 装载器只收 CRLF，\
                 LF 版直接回 Error occurred during load"
            )
        );
    }
    if lone_cr > 0 {
        fail!(
            "lone_cr",
            format!(
                "行尾有 {lone_cr} 处孤立 CR（`\\r` 后面不是 `\\n`）：装载器只认 `\\r\\n`，\
                 孤立 CR 不是行尾 ⇒ 整文件会被当成一行读"
            )
        );
    }
    if double_cr > 0 {
        fail!(
            "double_cr",
            format!(
                "行尾有 {double_cr} 处双 CR（`\\r\\r\\n`）：能解析但装载行为异常\
                 （2026-12-08 探针实测形态）⇒ 行尾只允许单个 `\\r\\n`"
            )
        );
    }

    let text = String::from_utf8_lossy(bytes);
    // 行拆分：**CRLF / LF / 孤立 CR 都当行尾**。旧实现直接 `split("\r\n")`，遇裸 LF 会把
    // 两行黏成一个 `&str` ⇒ `/MN`、`/POS` 与块尾 `};` 的逐行检测全漏报。
    // 行尾**异常本身**由规则 ① 单独报（bare_lf / lone_cr / double_cr）；这里的逐行结构
    // 检查必须照样切得开——否则行尾一坏，就会把「/ATTR 明明在」误报成「缺 /ATTR 段」
    // （归因错，对拍时比漏报更误导）。行号仍按真实行算（先归一再切）。
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();

    // ② `/PROG` 名 == 文件名去扩展名（规则 2）：同一份字节，改名即拒收。
    if let Some(stem) = file_stem {
        let prog = lines
            .iter()
            .find_map(|l| l.trim().strip_prefix("/PROG"))
            .map(|r| r.split_whitespace().next().unwrap_or(""));
        match prog {
            Some(name) if name.eq_ignore_ascii_case(stem) => {}
            Some(name) if !name.is_empty() => fail!(
                "prog_file_mismatch",
                format!(
                    "/PROG 名是 `{name}`、文件名是 `{stem}`：装载器要求两者相等\
                     （实测同一份字节改文件名即拒收，Error occurred during load）"
                )
            ),
            _ => fail!(
                "prog_file_mismatch",
                format!(
                    "缺 /PROG 行（或名字为空），无法与文件名 `{stem}` 对齐：装载器要 \
                     /PROG 名 == 文件名去扩展名"
                )
            ),
        }
    }

    // ③ `/ATTR` 头字段必须齐（规则 3）：实测只写 3 个字段 ⇒ ASBN-009 + ASBN-092
    //    （错误行号还落在 `/MN` 里，容易当成运动行的问题）。
    match lines.iter().position(|l| l.trim() == "/ATTR") {
        None => fail!(
            "attr_incomplete",
            "缺 /ATTR 头段：装载器回 ASBN-009 / ASBN-092（实测头字段不齐即拒收）".to_string()
        ),
        Some(start) => {
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.trim().starts_with('/'))
                .map(|o| start + 1 + o)
                .unwrap_or(lines.len());
            let attr = lines[start..end].join("\n");
            let mut missing: Vec<&str> = Vec::new();
            for field in ATTR_REQUIRED_FIELDS {
                if !attr.contains(field) {
                    missing.push(field);
                }
            }
            if !missing.is_empty() {
                fail!(
                    "attr_incomplete",
                    format!(
                        "/ATTR 头缺字段：{}（实测头字段不齐 ⇒ ASBN-009 + ASBN-092）",
                        missing.join("、")
                    )
                );
            }
            // `DEFAULT_GROUP` 的**值**也有硬要求：写 `1,1,*,*,*` 被拒（F99），必须是 `1,*,*,*,*`。
            //
            // ⚠ 两个实查过的陷阱：
            // - 不能用 `l.contains("DEFAULT_GROUP")`：/ATTR 里 `COMMENT` 在前面，
            //   `COMMENT = "DEFAULT_GROUP ok";` 会被误命中 ⇒ 误拒一个 RG 收得下的文件。
            // - 空白归一必须连 `\t` 一起去掉（`replace(' ',"")` 漏 tab）。
            // - **不许**给空值留豁免：`DEFAULT_GROUP = ;` 现在也必须判错。
            if let Some(line) = lines[start..end]
                .iter()
                .find(|l| l.trim_start().starts_with("DEFAULT_GROUP"))
            {
                let value = line
                    .split_once('=')
                    .map(|(_, r)| r.trim().trim_end_matches(';').trim().to_string())
                    .unwrap_or_default();
                let norm: String = value.chars().filter(|c| !c.is_whitespace()).collect();
                if norm != "1,*,*,*,*" {
                    fail!(
                        "attr_incomplete",
                        format!(
                            "DEFAULT_GROUP 写成了 `{value}`：必须是 `1,*,*,*,*`\
                             （实测写 1,1,*,*,* 被拒，F99）"
                        )
                    );
                }
            }
        }
    }

    // ② /MN 里的运动行：圆弧（C）实测一律被拒。
    let mut in_mn = false;
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim();
        if t.starts_with("/MN") {
            in_mn = true;
            continue;
        }
        if t.starts_with('/') {
            in_mn = false;
            continue;
        }
        if !in_mn {
            continue;
        }
        // 位置块起始行**不是 `/MN` 语句**。`/POS` 段头缺失时（规则 11）块体会紧跟在 `/MN` 里，
        // 不在这里截断就会把块里每一行（`UF : 0, UT : 1,` / `GP1:` …）误报成「缺行号」
        // （探针 `FA_M3` 实测：35 条噪声）。块/段头的缺席由规则 11 单独报。
        if is_position_block_start(t) {
            in_mn = false;
            continue;
        }
        // 空行、`!` / `//` 注释行不是语句行（规则 12 的豁免口径，下面所有语句规则都适用）。
        // 先整体跳过，免得注释里恰好带 `:` 时被当成语句（161 份真实语料里没有这种行）。
        if t.is_empty() || t.starts_with('!') || t.starts_with("//") {
            continue;
        }
        // 规则 12（2026-12-12 实测）：`/MN` 里的**语句行**必须带 `n:` 行号前缀。
        //   漏写行号的语句（探针 `FA_M4` 的圆弧行 `   C P[1] P[2] 200mm/sec FINE ;`）实测拒收：
        //   `ASBN-009 on line 27, column 5` + `ASBN-031 Expecting ':'`。
        if !has_line_number(t) {
            fail!(
                "mn_line_without_number",
                format!(
                    "/MN 第 {} 行的语句没有 `n:` 行号前缀（`{}`）：实测装载器拒收\
                     （ASBN-009 + ASBN-031 Expecting ':'）⇒ /MN 里每条语句都要带行号",
                    n + 1,
                    t
                )
            );
            continue;
        }
        // 形态： `   1:  J P[1] 100% FINE ;`
        let Some(rest) = t.split_once(':').map(|(_, r)| r.trim()) else {
            continue;
        };
        let mnemonic = rest.split_whitespace().next().unwrap_or("");
        // 规则 13（2026-12-12 实测）：`LBL[n]` / `JMP LBL[n]` 语句行**必须以 `;` 收尾**。
        //   证据：`emit ls --loop` 首版写 `   1:  LBL[1]` / `   4:  JMP LBL[1]`（无 `;`），
        //   控制器 `COPY FILE` 回 `Error occurred during load`、程序未注册；同一份字节补成
        //   `LBL[1] ;` / `JMP LBL[1] ;` 后一次通过。真实控制器程序 `PLOOP.LS` 同样是
        //   `   1:  LBL[1] ;` / `   3:  JMP LBL[1] ;`。
        //   ⚠ 首版是 LBL 与 JMP **同时**缺分号 ⇒ 本规则对两者一起判；哪一条单独也足以
        //   拒收**尚未**分别做单点探针，按「保守从严」记账（docs/rg-accept-rules.md 规则 13）。
        let is_lbl = rest
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("LBL["));
        let is_jmp = mnemonic.eq_ignore_ascii_case("JMP");
        if (is_lbl || is_jmp) && !rest.trim_end().ends_with(';') {
            fail!(
                "lbl_jmp_without_semicolon",
                format!(
                    "第 {} 行的 `{}` 没有尾部分号：实测装载器拒收\
                     （Error occurred during load）⇒ LBL/JMP 语句行也要以 `;` 收尾\
                     （真实程序写 `LBL[1] ;` / `JMP LBL[1] ;`）",
                    n + 1,
                    rest.trim()
                )
            );
        }
        // 规则 9（2026-12-08 第三轮实测）：`END` **不带参数**。写成 `END(0)` 会被装载器
        //   读成未定义指令（ASBN-009 on line 27, column 12 + ASBN-092）。
        let end_with_args = rest
            .trim_start()
            .strip_prefix("END")
            .map(|r| r.trim_start().starts_with('('))
            .unwrap_or(false);
        if end_with_args {
            fail!(
                "end_with_args",
                format!(
                    "第 {} 行的 END 带了参数（`{}`）：装载器读成未定义指令                     （实测 ASBN-092 Undefined instruction）⇒ 结尾只能写 `END ;`",
                    n + 1,
                    rest.trim()
                )
            );
        }
        if mnemonic == "C" {
            fail!(
                "arc_c",
                format!(
                    "第 {} 行是圆弧（C）指令：ROBOGUIDE 的 ASCII .LS 装载器实测拒收 \
                     （2026-12-08 实测：ASBN-009/ASBN-092/ASBN-002，连「已知能编译」的骨架加弧也挂）\
                     ⇒ 这份 .ls 装不进控制器；圆弧必须走原生 .TP 或展开为 L 序列。",
                    n + 1
                )
            );
            break;
        }
    }

    // ⑦ 出现位置块就必须有 `/POS` 段头（规则 11，2026-12-12 实测，探针 `FA_M3`）。
    //   为什么旧实现漏了：下面的块形态检查只认 `/POS` 段里的块；段头一缺，整段块就
    //   “看不见” ⇒ 关节块带 CONFIG / 空块都检查不到，判成可装载（假接受）。
    //   实测控制器报 `ASBN-009 on line 27, column 2` + `ASBN-031 Expecting ':'`。
    let has_pos_header = lines.iter().any(|l| l.trim().starts_with("/POS"));
    if !has_pos_header
        && let Some((n, line)) = lines
            .iter()
            .enumerate()
            .find(|(_, l)| is_position_block_start(l.trim()))
    {
        fail!(
            "pos_section_missing",
            format!(
                "第 {} 行出现了位置块 `{}`，但全文没有 `/POS` 段头：实测装载器拒收\
                 （ASBN-009 + ASBN-031 Expecting ':'）⇒ 位置块必须放在 `/POS` 段里",
                n + 1,
                line.trim()
            )
        );
    }

    // ④–⑥ /POS 块形态（逐块 + **逐行**）：
    //    规则 4 关节块每个 J 必须独占一行（一行多 J ⇒ ASBN-092 未定义指令）；
    //    规则 5 关节块带 CONFIG ⇒ ASBN-082；`GP2:` 外部轴写法非标准形（§4）⇒ 拒，
    //           实测控制器报 `ASBN-038 Invalid group number`（2026-12-08 T2MOT.LS）；
    //    规则 6 `UT : 0` ⇒ 不许写（历史记录 ASBN-022，**待实测验证**）；
    //    笛卡尔块缺 CONFIG ⇒ 实测拒收（ASBN-009 + ASBN-082）⇒ 硬拒。
    //    ⚠ ASBN-082 不专属任何一条：关节块带 CONFIG 与笛卡尔块缺 CONFIG 都报它。
    let mut in_pos = false;
    let mut in_block = false;
    let mut label = String::from("?");
    let mut buf = String::new();
    let mut gp2_blocks: Vec<String> = Vec::new();
    let mut ut_zero_blocks: Vec<String> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim();
        // 段头：位置块**只在 `/POS` 段里**认（否则 /MN 或别处的 `P[...]` 会被当成位置块）。
        // 段头也必然结束任何未结算的块（文件坏了也不许把块内容跨段累加）。
        if t.starts_with('/') {
            in_pos = t.starts_with("/POS");
            in_block = false;
            continue;
        }
        if !in_pos {
            continue;
        }
        // 规则 10（2026-12-08 第三轮实测）：`/POS` 段里出现 `!` 注释行 ⇒ 拒收
        //   （`!comment` 放进去，装载器报 ASBN-009 line 28 col 2 + ASBN-082）。
        if t.starts_with('!') {
            fail!(
                "pos_section_comment",
                format!(
                    "/POS 段第 {} 行是注释 `{}`：实测装载器拒收（ASBN-082 Syntax error in \
                     position data）⇒ /POS 里只许放位置块",
                    n + 1,
                    t
                )
            );
        }
        // 块首行 `P[1]{` / `P[1:"OUT:0"]{`：**只用来定块，不做内容检查**。
        // 注释里的 `OUT:0` 不是 UT、`GP2_PICK` 不是外部轴（实查踩过：两者都会被误判）。
        if let Some(rest) = t.strip_prefix("P[") {
            in_block = true;
            label = pos_label(rest);
            buf.clear();
            continue;
        }
        if !in_block {
            continue;
        }
        buf.push_str(line);
        buf.push('\n');

        // 规则 4：一行多个 J ⇒ 装载器把它读成未定义指令（ASBN-092）。
        let j_count = count_joint_assignments(t);
        if j_count > 1 {
            fail!(
                "joint_multi_per_line",
                format!(
                    "P[{label}] 第 {} 行一行写了 {j_count} 个 J：装载器读成未定义指令（ASBN-092）\
                     ⇒ 每个 J 必须独占一行",
                    n + 1
                )
            );
        }
        // 规则 5（§4）：`GP2:` 是外部轴写法，不是 RG 的 ASCII 标准形，实测拒收。
        // 控制器报的码是 `ASBN-038 Invalid group number`（2026-12-08 T2MOT.LS 实测），
        // **不是** 092——092 最多是伴随行，别当主码。
        if t.contains("GP2") {
            gp2_blocks.push(label.clone());
        }
        // 规则 6：`UT : 0` 不许写（历史记录：`ASBN-022 Out of range`，**待实测验证**）。
        if ut_value(t) == Some(0) {
            ut_zero_blocks.push(label.clone());
        }

        // 块尾：`};` 与 `} ;` 都算（旧实现只认 `};` ⇒ 带空格的块永不结算、整块漏查）。
        if is_block_end(t) {
            // ⚠ 关节赋值必须空白不敏感（真实语料里有 `J1= 140.000 mm`）：
            // 旧实现 `buf.contains("J1 =")` 在 `J1=` / `J1\t=` 时会得 false ⇒ 带 CONFIG 的
            // 关节块**漏报**。这里直接复用“一行几个 J”的那个计数器。
            let has_j = count_joint_assignments(&buf) > 0;
            let has_xyz = has_assignment(&buf, "X");
            // 规则 8（2026-12-08 第三轮实测）：位置块里**必须有坐标**。
            //   `P[2]{ GP1: };` 这种空块被装载器拒收（ASBN-082 Syntax error in position data，
            //   实测报两遍：line 41 column 2 / column 3）。
            if !has_j && !has_xyz {
                fail!(
                    "empty_position_block",
                    format!(
                        "P[{label}] 里没有任何坐标（既无 J 也无 X/Y/Z）：实测装载器报 \
                         ASBN-082 Syntax error in position data ⇒ 空位置块会被拒"
                    )
                );
            }
            // ⚠ 只认 **字段形式** 的 `CONFIG`（`UF : 3, UT : 3,\t\tCONFIG : 'N U T, 0, 0, 0',`）：
            // 旧实现用 `buf.contains("CONFIG")`，块内注释里写一个 CONFIG 就会被当成
            // 「关节块带 CONFIG」⇒ 又一条误拒路径（planner 实查）。
            let has_cfg = has_config_field(&buf);
            if has_j && has_cfg {
                fail!(
                    "joint_config",
                    format!(
                        "P[{label}] 是关节位置块却带 CONFIG：RG 装载器回 ASBN-082（Syntax error in \
                         position data；注意 082 不专属本条，笛卡尔块缺 CONFIG 也报它）"
                    )
                );
            }
            if has_xyz && !has_cfg {
                // **已实测**（2026-12-08 第二轮，M4_R558_TEST / V9.40179）：删掉
                // `CONFIG : 'N U T, 0, 0, 0',` 后控制器报
                // `ASBN-009 on line 53, column 9` + `ASBN-082 Syntax error in position data`
                // ⇒ 硬拒有据（docs/rg-accept-rules.md 规则 7），**不许改成 warning**。
                fail!(
                    "cartesian_no_config",
                    format!(
                        "P[{label}] 是笛卡尔位置块却没有 CONFIG：实测会被拒收\
                         （ASBN-009 + ASBN-082 on position data）⇒ 笛卡尔块必须写 CONFIG"
                    )
                );
            }
            in_block = false;
        }
    }
    // 外部轴 / UT=0 聚合到一条原因里（否则一份程序会被同一现象刷屏）。
    if !gp2_blocks.is_empty() {
        fail!(
            "gp2_unsupported",
            format!(
                "{} 里出现 GP2（外部轴）：那不是 RG 的 ASCII 标准形；实测拒收，控制器报 \
                 `ASBN-038 Invalid group number`（2026-12-08 T2MOT.LS；可能伴随 ASBN-009/092）",
                index_list(&gp2_blocks)
            )
        );
    }
    if !ut_zero_blocks.is_empty() {
        fail!(
            "ut_zero",
            format!(
                "{} 的位置块写了 `UT : 0`：UT 必须 ≥ 1（历史记录：控制器报 `ASBN-022 Out of \
                 range`，**待实测验证**——2026-12-08 真机那轮没测这条）",
                index_list(&ut_zero_blocks)
            )
        );
    }

    RgCompat {
        loadable: reasons.is_empty(),
        reasons,
        codes,
    }
}

/// `/ATTR` 头的必需字段（`docs/rg-accept-rules.md` §2 的实测形态）。
const ATTR_REQUIRED_FIELDS: [&str; 13] = [
    "OWNER",
    "COMMENT",
    "PROG_SIZE",
    "CREATE",
    "MODIFIED",
    "FILE_NAME",
    "VERSION",
    "LINE_COUNT",
    "MEMORY_SIZE",
    "PROTECT",
    "TCD:",
    "DEFAULT_GROUP",
    "CONTROL_CODE",
];

/// 从 `P[` 之后的文本取块编号：`1]{` / `1:\"HOME\"]{` ⇒ `1`；取不出来给 `?`（不静默跳过）。
fn pos_label(rest: &str) -> String {
    let num: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if num.is_empty() { "?".to_string() } else { num }
}

/// 一行里有几个 `J<n> =` 形式的关节赋值（缩进/空白不敏感；不算 `J P[1]` 这种指令）。
fn count_joint_assignments(line: &str) -> usize {
    let b = line.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < b.len() {
        let starts_word = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        if b[i] == b'J' && starts_word {
            let digits_from = i + 1;
            let mut j = digits_from;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let mut k = j;
            while k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
                k += 1;
            }
            if j > digits_from && k < b.len() && b[k] == b'=' {
                count += 1;
                i = k;
            }
        }
        i += 1;
    }
    count
}

/// 一行里的 `UT` 值（`UT : 3,` / `UT: 0`）；找不到就 `None`。
///
/// ⚠ 必须带**词边界**：`OUT:0` / `CUT:0` 里的 `UT` 不是字段（实查踩过：点位注释
/// 含 `OUT:0` 被误读成 `UT : 0` ⇒ 误报 `ut_zero`）。
fn ut_value(line: &str) -> Option<i64> {
    let b = line.as_bytes();
    let mut from = 0usize;
    while let Some(pos) = line[from..].find("UT") {
        let abs = from + pos;
        from = abs + 2;
        if abs > 0 && (b[abs - 1].is_ascii_alphanumeric() || b[abs - 1] == b'_') {
            continue;
        }
        let Some(rest) = line[abs + 2..].trim_start().strip_prefix(':') else {
            continue;
        };
        let digits: String = rest
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if !digits.is_empty() {
            return digits.parse::<i64>().ok();
        }
    }
    None
}

/// 行是否带 `<数字>:` 行号前缀（`   1:  J P[1] 100% FINE ;`；缩进与冒号前空白不敏感）。
fn has_line_number(t: &str) -> bool {
    let rest = t.trim_start();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && rest[digits..].trim_start().starts_with(':')
}

/// 行是否位置块起始（`P[1]{` / `P[1:"HOME"]{`；容忍 `P[1] {`）。
/// 只认块首行本身，不做内容判断（内容由块内逐行检查负责）。
fn is_position_block_start(t: &str) -> bool {
    let Some(rest) = t.strip_prefix("P[") else {
        return false;
    };
    match rest.find(']') {
        Some(close) => rest[close + 1..].trim_start().starts_with('{'),
        None => false,
    }
}

/// 块尾是否形如 `};`（容忍 `} ;` / `}  ;` / `}\t;`）。
///
/// 旧实现只认 `t == "};"` ⇒ 块尾写 `} ;` 时块**永不结算**，该块的 CONFIG 检查全被吐掉。
fn is_block_end(t: &str) -> bool {
    t.starts_with('}') && t.chars().filter(|c| !c.is_whitespace()).eq("};".chars())
}

/// 块里是否真有 `CONFIG` **字段**（`UF : 3, UT : 3,\t\tCONFIG : 'N U T, 0, 0, 0',`）。
///
/// 不用 `text.contains("CONFIG")`：块内注释（如 `; CONFIG removed on purpose`）或
/// `CONFIG_NOTE` 这类标识符会被当成字段 ⇒ 误判「关节块带 CONFIG」= 误拒。
/// 判据：`CONFIG` 后面接可选空白 + `:`（字段赋值形式），且前面不是标识符字符。
fn has_config_field(text: &str) -> bool {
    for line in text.lines() {
        let b = line.as_bytes();
        let mut from = 0usize;
        while let Some(pos) = line[from..].find("CONFIG") {
            let abs = from + pos;
            from = abs + "CONFIG".len();
            // 标识符边界：`CONFIG_NOTE` / `CONFIGS` 都不是字段。
            let starts_word =
                abs == 0 || !(b[abs - 1].is_ascii_alphanumeric() || b[abs - 1] == b'_');
            let ends_word = !matches!(b.get(abs + "CONFIG".len()), Some(c) if c.is_ascii_alphanumeric() || *c == b'_');
            if !(starts_word && ends_word) {
                continue;
            }
            let mut k = abs + "CONFIG".len();
            while k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
                k += 1;
            }
            if k < b.len() && b[k] == b':' {
                return true;
            }
        }
    }
    false
}

/// 文本里是否有 `<name> =` 形式的赋值（`X =`、`X=`、`X\t=` 都算；不算 `MAX =`）。
fn has_assignment(text: &str, name: &str) -> bool {
    let b = text.as_bytes();
    let target = name.as_bytes();
    let mut i = 0usize;
    while i + target.len() <= b.len() {
        if &b[i..i + target.len()] == target {
            let starts_word = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
            let mut k = i + target.len();
            while k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
                k += 1;
            }
            if starts_word && k < b.len() && b[k] == b'=' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// 把重复的块编号去重后写成 `P[1]、P[2]`（超过 5 个折叠成「等 N 个」）。
fn index_list(labels: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for l in labels {
        if !seen.contains(&l.as_str()) {
            seen.push(l.as_str());
        }
    }
    let shown = seen
        .iter()
        .take(5)
        .map(|l| format!("P[{l}]"))
        .collect::<Vec<_>>()
        .join("、");
    if seen.len() > 5 {
        format!("{shown} 等 {} 个位置块", seen.len())
    } else {
        shown
    }
}

/// PR 灌入表（`.va` 文本）。**判据：产物必须能被 [`crate::va::parse_table_text`] 读回**。
///
/// 形态对齐控制器 `read_reg(n,'PR')` 原样回读（见 `va` 模块文档）：
/// 直角块 `Group/Config/X/Y/Z/W/P/R`；关节块 `Group/J1..J6 deg` 且不带 `Config`。
/// 名字取点的 `comment`（小写化成 ASCII 安全形式），没有就省略名字行前缀。
pub fn render_pr_table_va(points: &[EmitPoint]) -> Result<String, EmitError> {
    for p in points {
        validate_point(p)?;
    }
    let mut out = String::new();
    for p in points {
        out.push_str(&format!("PR[{}]\r\n", p.index));
        let name = p
            .comment
            .as_deref()
            .map(|c| format!("'{c}'  "))
            .unwrap_or_default();
        match &p.kind {
            PointKind::Joint(j) => {
                out.push_str(&format!("{name}Group: 1"));
                for (i, v) in j.iter().enumerate() {
                    out.push_str(&format!("  J{} = {:.3} deg", i + 1, v));
                }
                out.push_str("\r\n");
            }
            PointKind::Cartesian(x) => {
                out.push_str(&format!("{name}Group: 1"));
                if let Some(cfg) = &p.config {
                    out.push_str(&format!("  Config: {cfg}"));
                }
                out.push_str("\r\n");
                out.push_str(&format!(
                    "X: {:.3}   Y: {:.3}   Z: {:.3}\r\n",
                    x[0], x[1], x[2]
                ));
                out.push_str(&format!(
                    "W: {:.3}   P: {:.3}   R: {:.3}\r\n",
                    x[3], x[4], x[5]
                ));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(motion: MotionType, index: u32, speed: Speed, term: Termination) -> MotionStmt {
        MotionStmt {
            motion,
            pos_refs: vec![PosRef { reg: false, index }],
            speed,
            termination: term,
            options: Vec::new(),
            rest: String::new(),
        }
    }

    fn joint_req() -> EmitRequest {
        EmitRequest {
            name: "RGXDEMO01".to_string(),
            comment: Some("rgx emit".to_string()),
            uf: DEFAULT_UF,
            ut: DEFAULT_UT,
            points: vec![
                EmitPoint::joint(1, [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                EmitPoint::joint(2, [30.0, -10.5, 20.25, 0.0, 45.0, -15.0]),
            ],
            motions: vec![motion(
                MotionType::Joint,
                2,
                Speed::Percent(100.0),
                Termination::Fine,
            )],
            positions_to_pr: false,
            loop_forever: false,
        }
    }

    fn cartesian_req() -> EmitRequest {
        EmitRequest {
            name: "RGXCART01".to_string(),
            comment: None,
            uf: 0,
            ut: 1,
            points: vec![EmitPoint::cartesian(
                1,
                [465.0, 0.0, 115.0, -180.0, -90.0, 0.0],
            )],
            motions: vec![motion(
                MotionType::Linear,
                1,
                Speed::MmPerSec(200.0),
                Termination::Cnt(50),
            )],
            positions_to_pr: false,
            loop_forever: false,
        }
    }

    #[test]
    fn loop_forever_wraps_mn_with_lbl_and_jmp() {
        // 2026-12-12：`--loop` = `LBL[1]` 开头 + `JMP LBL[1]` 收尾。
        // 为什么单独一条：单程程序在控制器上跑完必然 ABORTED，量节拍/看连续 RUNNING 要循环；
        // 而「行号顺延」「/MN 里不该出现程序 END」「读面还能读回」这三件都容易写漏。
        let mut req = joint_req();
        req.loop_forever = true;
        let out = render(&req).expect("loop render");
        let text = String::from_utf8(out.ls).expect("ascii");

        let mn: Vec<&str> = text
            .split("/MN\r\n")
            .nth(1)
            .expect("/MN")
            .split("/POS")
            .next()
            .expect("/MN 段")
            .lines()
            .collect();
        assert_eq!(mn[0].trim(), "1:  LBL[1] ;", "{text}");
        assert_eq!(mn[1].trim(), "2:  J P[2] 100% FINE    ;", "{text}");
        assert_eq!(mn[2].trim(), "3:  JMP LBL[1] ;", "{text}");

        // 程序 END 不能出现（`/END` 是文件段，不算）
        assert!(!text.contains("  END"), "loop 形态不许写程序 END：{text}");
        // 行数与 /POS 块数仍要自洽（读面已经自检过一次，这里再钉 LINE_COUNT）
        assert!(
            text.contains("LINE_COUNT\t= 3"),
            "motions(1) + LBL + JMP = 3：{text}"
        );
        assert!(
            out.warnings.iter().any(|w| w.contains("控制器窗口实测")),
            "{:?}",
            out.warnings
        );

        // 读面必须仍然读得回（LBL/JMP 不得把解析器弄崩）
        let parsed = crate::ls::LsFile::parse_bytes(text.as_bytes()).expect("loop 产物要能读回");
        assert_eq!(parsed.positions.len(), req.points.len());
    }

    #[test]
    fn single_shot_stays_single_shot() {
        // 反向判据：不开 --loop 时**不许**出现 LBL/JMP（否则默认形态被污染）。
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        assert!(!text.contains("LBL["), "{text}");
        assert!(!text.contains("JMP"), "{text}");
    }

    #[test]
    fn render_uses_crlf_and_has_no_bare_lf() {
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        let lf = text.matches('\n').count();
        let crlf = text.matches("\r\n").count();
        assert_eq!(lf, crlf, "每一处 \\n 都必须有 \\r：{text}");
        assert!(!text.contains("\n\n"), "不许出现空行裸 LF 组合");
        assert!(text.starts_with("/PROG  RGXDEMO01\r\n"), "{text}");
        assert!(text.ends_with("/END\r\n"), "{text}");
    }

    #[test]
    fn joint_block_never_writes_config() {
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        let pos = text.split("/POS").nth(1).expect("/POS");
        assert!(!pos.contains("CONFIG"), "关节块不许带 CONFIG：{pos}");
        assert!(pos.contains("GP1:"), "{pos}");
    }

    #[test]
    fn cartesian_block_carries_config_when_given() {
        let mut req = cartesian_req();
        req.points[0].config = Some("N U T, 0, 0, 0".to_string());
        let out = render(&req).expect("render");
        let text = String::from_utf8(out.ls.clone()).expect("ascii");
        // 真的断言输出里有那一行（不是只断言「请求里填了」）。
        assert!(text.contains("CONFIG : 'N U T, 0, 0, 0',"), "{text}");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        assert_eq!(
            parsed.positions[0].config, "N U T, 0, 0, 0",
            "CONFIG 必须能被读回"
        );
    }

    #[test]
    fn cartesian_without_config_warns_but_still_renders() {
        let out = render(&cartesian_req()).expect("render");
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(out.warnings[0].contains("CONFIG"), "{:?}", out.warnings);
    }

    #[test]
    fn config_on_joint_point_is_rejected() {
        let mut req = joint_req();
        req.points[0].config = Some("N U T, 0, 0, 0".to_string());
        assert_eq!(
            render(&req),
            Err(EmitError::ConfigOnJointPoint { index: 1 })
        );
    }

    #[test]
    fn default_ut_is_one() {
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        assert!(text.contains("UT : 1,"), "{text}");
    }

    #[test]
    fn ut_zero_is_rejected() {
        let mut req = joint_req();
        req.ut = 0;
        assert_eq!(render(&req), Err(EmitError::BadUt(0)));
        let mut req2 = joint_req();
        req2.points[0].ut = 0;
        assert_eq!(render(&req2), Err(EmitError::BadUt(0)));
    }

    #[test]
    fn no_gp2_marker() {
        let out = render(&cartesian_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        assert!(!text.contains("GP2"), "{text}");
    }

    #[test]
    fn default_group_is_star_form() {
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls).expect("ascii");
        let line = text
            .lines()
            .find(|l| l.starts_with("DEFAULT_GROUP"))
            .expect("DEFAULT_GROUP");
        assert!(line.contains("1,*,*,*,*"), "{line}");
        assert!(!line.contains("1,1,"), "{line}");
    }

    #[test]
    fn program_name_rules() {
        // 硬合法性负控（#276 默认宽规则）：空 / 首字符非法 / 非法字符。
        for bad in ["", "_prog1", "1prog", "R01-SWH01", "RGX DEMO1", "R01 SWH01"] {
            assert!(
                check_program_name(bad).is_err(),
                "{bad:?} 应当被拒（空/首字符非法/非法字符）"
            );
        }
        // 超硬长度上限 36：37 字符一律硬拒。
        let too_long_name = "A".repeat(37);
        assert!(check_program_name(&too_long_name).is_err(), "37 字符必须拒");
        // 正控：真机名（中间下划线、无数字、≤36）默认即通过。
        for good in [
            "RGXDEMO01",
            "A1",
            "XYZ123456789",
            "R01_SWH_XX",
            "my_prog1",
            "A_B01",
            "RGXDEMO",
            "RGXDEMOABCDE1",
            "CAP_PRESSURE",
            "TIMER_START",
            "FRES_PED_TIPCHANG_GUN1",
            "my_prog",
            "FA_CTRL",
        ] {
            assert!(check_program_name(good).is_ok(), "{good:?} 默认应当通过");
        }
        // “必须含数字”降为 advisory lint：lint 提示，check 不拦。
        let lint = lint_program_name("RGXDEMO");
        assert!(lint.iter().any(|i| i.code() == "missing_digit"), "{lint:?}");
        assert!(check_program_name("RGXDEMO").is_ok(), "缺数字不应 Err");
        // 文案不许再引用已证伪的 ktrans `Id expected`。
        for issue in &lint {
            assert!(!issue.message().contains("Id expected"), "{issue:?}");
        }
        // 超长报错文案如实标注 36 上限/待实测。
        let too_long = check_program_name(&too_long_name).unwrap_err().to_string();
        assert!(too_long.contains("超过 36"), "{too_long}");
        assert!(too_long.contains("待实测"), "{too_long}");
        let lead_underscore = check_program_name("_prog1").unwrap_err().to_string();
        assert!(
            lead_underscore.contains("首字符不能是下划线"),
            "{lead_underscore}"
        );
    }

    #[test]
    fn program_name_classification_separates_hard_and_team_layers() {
        // 硬合法性负控：hard_errors 非空；团队约定另行分类（不混写）。
        let cases = [
            ("", "empty"),
            ("_prog1", "leading_underscore"),
            ("1prog", "first_not_ascii_letter"),
            ("my-prog", "invalid_char"),
            ("my prog", "invalid_char"),
            ("RGX程序1", "non_ascii"),
        ];
        for (name, want_code) in cases {
            let c = classify_program_name(name);
            assert!(
                c.hard_errors.iter().any(|i| i.code() == want_code),
                "{name:?} 应命中硬错 {want_code}：{:?}",
                c.hard_errors
            );
            assert!(
                c.hard_errors.iter().all(ProgramNameIssue::is_hard),
                "{name:?} hard_errors 必须全是硬错"
            );
            assert!(!c.is_legal(), "{name:?} 不是硬合法");
        }
        // 超 36 进 hard_errors（硬长度上限），且算硬错。
        let c = classify_program_name(&"A".repeat(37));
        assert!(
            c.hard_errors
                .iter()
                .any(|i| i.code() == "too_long" && i.is_hard()),
            "37 字符应是硬错 too_long：{:?}",
            c.hard_errors
        );
        assert!(!c.is_valid());

        // 真机产线名（含中间下划线、无数字、≤36）：默认策略两层都空。
        for name in [
            "RGXDEMO",
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
            "FRES_PED_TIPCHANG_GUN1",
            "A_B01",
            "RGXDEMO01",
            "my_prog1",
            "R01_SWH_XX",
        ] {
            let c = classify_program_name(name);
            assert!(
                c.hard_errors.is_empty() && c.team_warnings.is_empty(),
                "{name:?} 默认应满足：{c:?}"
            );
            assert!(c.is_legal() && c.is_valid(), "{name:?}");
            assert!(check_program_name(name).is_ok(), "{name:?}");
            let lint = lint_program_name(name);
            assert_eq!(
                lint.iter().any(|i| i.code() == "missing_digit"),
                !name.chars().any(|ch| ch.is_ascii_digit()),
                "{name:?} lint 应与是否含数字一致"
            );
        }

        // strict() 策略：缺数字只进 team_warnings 不 Err；超 12 进 team_warnings 且拒绝。
        let strict = ProgramNamePolicy::strict();
        let c = classify_program_name_with_policy("RGXDEMO", &strict);
        assert!(
            c.team_warnings.iter().any(|i| i.code() == "missing_digit"),
            "{:?}",
            c.team_warnings
        );
        assert!(
            check_program_name_with_policy("RGXDEMO", &strict).is_ok(),
            "缺数字不 Err"
        );
        let c = classify_program_name_with_policy("RGXDEMOABCDE1", &strict);
        assert!(
            c.team_warnings.iter().any(|i| i.code() == "too_long"),
            "{:?}",
            c.team_warnings
        );
        assert!(
            check_program_name_with_policy("RGXDEMOABCDE1", &strict).is_err(),
            "strict 下超 12 仍拒"
        );
    }

    #[test]
    fn program_name_policy_default_is_wide_strict_is_optin() {
        // #276 默认已宽：真机产线名默认即收（不再拒）。
        for name in [
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
            "FRES_PED_TIPCHANG_GUN1",
        ] {
            let c = classify_program_name(name);
            assert!(c.hard_errors.is_empty(), "{name:?}");
            assert!(c.team_warnings.is_empty(), "{name:?}: {c:?}");
            assert!(check_program_name(name).is_ok(), "{name:?} 默认应通过");
        }
        // strict() opt-in 还原旧团队约定：缺数字只 lint 不 Err，超 12 拒。
        let strict = ProgramNamePolicy::strict();
        assert_eq!(strict.max_len, Some(MAX_PROG_NAME_LEN));
        assert!(strict.require_digit);
        for name in [
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
        ] {
            let c = classify_program_name_with_policy(name, &strict);
            assert!(c.hard_errors.is_empty(), "{name:?}");
            assert!(
                c.team_warnings.iter().any(|i| i.code() == "missing_digit"),
                "{name:?}: {:?}",
                c.team_warnings
            );
            assert!(
                check_program_name_with_policy(name, &strict).is_ok(),
                "{name:?} 缺数字只 lint 不 Err"
            );
        }
        // 硬错在默认/严格/only 任一策略下都不可放行。
        for bad in ["_prog1", "1prog", "my-prog", "my prog", "RGX程序1"] {
            for policy in [
                ProgramNamePolicy::default(),
                ProgramNamePolicy::strict(),
                ProgramNamePolicy::hard_legality_only(),
            ] {
                assert!(
                    check_program_name_with_policy(bad, &policy).is_err(),
                    "{bad:?} 硬错不可放行"
                );
            }
        }
        // 超 36 在 hard_legality_only 下仍硬拒（长度 36 是硬合法性一部分）。
        assert!(
            check_program_name_with_policy(
                &"A".repeat(37),
                &ProgramNamePolicy::hard_legality_only()
            )
            .is_err()
        );
        // 自定义团队长度：max_len Some(32) 对 31 字符可收。
        let long_ok = ProgramNamePolicy {
            max_len: Some(32),
            require_digit: true,
        };
        assert!(
            check_program_name_with_policy("ABCDEFGHIJKLMNOPQRSTUVWXYZ12345", &long_ok).is_ok()
        );
    }

    #[test]
    fn out_name_must_match_program_name() {
        assert!(check_out_name("RGXDEMO01", "/tmp/RGXDEMO01.ls").is_ok());
        assert!(check_out_name("RGXDEMO01", "RGXDEMO01.LS").is_ok());
        assert_eq!(
            check_out_name("RGXDEMO01", "/tmp/other.ls"),
            Err(EmitError::NameFileMismatch {
                name: "RGXDEMO01".to_string(),
                file: "other".to_string(),
            })
        );
    }

    #[test]
    fn joint_degrees_survive_roundtrip_within_1e_3() {
        let req = joint_req();
        let want = req.points[1].kind;
        let PointKind::Joint(j) = want else {
            unreachable!()
        };
        let out = render(&req).expect("render");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        let rec = parsed
            .positions
            .iter()
            .find(|p| p.index == 2)
            .expect("P[2]");
        let got = rec.joints.expect("关节形");
        for i in 0..6 {
            assert!(
                (got[i] - j[i]).abs() <= 1e-3,
                "J{}: got {} want {}",
                i + 1,
                got[i],
                j[i]
            );
        }
        assert!(rec.xyzwpr.is_none(), "关节点不该有 XYZWPR");
    }

    #[test]
    fn single_pass_ends_with_end_and_loses_no_positions() {
        let out = render(&joint_req()).expect("render");
        let text = String::from_utf8(out.ls.clone()).expect("ascii");
        assert!(text.ends_with("/END\r\n"), "{text}");
        assert!(!text.contains("LBL["), "本轮不生成循环标签：{text}");
        assert!(!text.contains("JMP"), "本轮不生成 JMP：{text}");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        assert_eq!(parsed.pos_blocks_seen, parsed.positions.len());
        assert_eq!(parsed.positions.len(), 2);
    }

    #[test]
    fn motion_fields_roundtrip() {
        let mut req = joint_req();
        req.motions[0].speed = Speed::Sec(0.5);
        req.motions[0].termination = Termination::Cnt(50);
        let out = render(&req).expect("render");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        let m = parsed
            .statements
            .iter()
            .find_map(|s| match &s.kind {
                crate::ls::StatementKind::Motion(m) => Some(m.clone()),
                _ => None,
            })
            .expect("motion");
        assert_eq!(m.speed, Speed::Sec(0.5));
        assert_eq!(m.termination, Termination::Cnt(50));
        assert_eq!(
            m.pos_refs,
            vec![PosRef {
                reg: false,
                index: 2
            }]
        );
        assert_eq!(m.motion, MotionType::Joint);
    }

    #[test]
    fn percent_and_mm_per_sec_roundtrip() {
        let mut req = cartesian_req();
        req.motions[0].speed = Speed::Percent(33.0);
        let out = render(&req).expect("render");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        let m = parsed
            .statements
            .iter()
            .find_map(|s| match &s.kind {
                crate::ls::StatementKind::Motion(m) => Some(m.clone()),
                _ => None,
            })
            .expect("motion");
        assert_eq!(m.speed, Speed::Percent(33.0));
        assert_eq!(m.termination, Termination::Cnt(50));

        req.motions[0].speed = Speed::MmPerSec(200.0);
        let out = render(&req).expect("render");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        let m = parsed
            .statements
            .iter()
            .find_map(|s| match &s.kind {
                crate::ls::StatementKind::Motion(m) => Some(m.clone()),
                _ => None,
            })
            .expect("motion");
        assert_eq!(m.speed, Speed::MmPerSec(200.0));
    }

    #[test]
    fn unrendered_motion_tail_is_rejected() {
        let mut req = joint_req();
        req.motions[0].rest = " X".to_string();
        assert_eq!(
            render(&req),
            Err(EmitError::UnrenderedMotionTail { motion: 0 })
        );
    }

    #[test]
    fn unrendered_motion_option_is_rejected() {
        let mut req = joint_req();
        req.motions[0].options.push(crate::ls::MotionOption::Inc);
        assert_eq!(
            render(&req),
            Err(EmitError::UnrenderedMotionOption { motion: 0 })
        );
    }

    #[test]
    fn missing_joint_speed_is_rejected() {
        let mut req = joint_req();
        req.motions[0].speed = Speed::Other(String::new());
        assert_eq!(
            render(&req),
            Err(EmitError::MissingJointSpeed { motion: 0 })
        );
    }

    #[test]
    fn unsupported_motion_type_is_rejected() {
        let mut req = joint_req();
        req.motions[0].motion = MotionType::Arc;
        assert!(matches!(
            render(&req),
            Err(EmitError::UnsupportedMotionType { motion: 0, .. })
        ));
    }

    #[test]
    fn empty_program_is_rejected() {
        let mut req = joint_req();
        req.points.clear();
        req.motions.clear();
        assert_eq!(render(&req), Err(EmitError::EmptyProgram));
    }

    #[test]
    fn name_and_file_are_validated_in_render() {
        let mut req = joint_req();
        req.name = "_BAD_NAME".to_string();
        assert!(matches!(
            render(&req),
            Err(EmitError::BadProgramName { .. })
        ));
    }

    #[test]
    fn non_ascii_comment_is_rejected() {
        let mut req = joint_req();
        req.comment = Some("焊".to_string());
        assert!(matches!(
            render(&req),
            Err(EmitError::NonAscii {
                field: "COMMENT",
                ..
            })
        ));
    }

    #[test]
    fn posref_reg_true_switches_to_pr_and_emits_table() {
        let mut req = joint_req();
        req.positions_to_pr = true;
        let out = render(&req).expect("render");
        let text = String::from_utf8(out.ls.clone()).expect("ascii");
        assert!(text.contains("J PR[2] 100% FINE"), "{text}");
        assert!(!text.contains("J P[2]"), "{text}");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        assert!(parsed.positions.is_empty(), "PR 模式下 /POS 留空");
        assert_eq!(parsed.pos_blocks_seen, 0);
        let table = out.pr_table.expect("pr table");
        assert!(table.contains("PR[1]"), "{table}");
        assert!(table.contains("J1 = "), "{table}");
    }

    #[test]
    fn pr_table_roundtrips_through_va_parser() {
        let mut req = joint_req();
        req.points[0].comment = Some("HOME".to_string());
        req.positions_to_pr = true;
        let out = render(&req).expect("render");
        let table = out.pr_table.expect("pr table");
        let parsed = crate::va::parse_table_text(&table).expect("va 表必须能读回");
        assert_eq!(parsed.len(), 2);
        let p1 = parsed.get(1).expect("PR[1]");
        assert_eq!(p1.joints, Some([0.0; 6]));
        assert_eq!(p1.comment.as_deref(), Some("HOME"));
        let p2 = parsed.get(2).expect("PR[2]");
        let got = p2.joints.expect("joint");
        for (i, want) in [30.0, -10.5, 20.25, 0.0, 45.0, -15.0].iter().enumerate() {
            assert!((got[i] - want).abs() <= 1e-3, "J{}: {}", i + 1, got[i]);
        }
    }

    #[test]
    fn cartesian_pr_table_roundtrips() {
        let mut req = cartesian_req();
        req.points[0].config = Some("N U T, 0, 0, 0".to_string());
        req.positions_to_pr = true;
        let out = render(&req).expect("render");
        let table = out.pr_table.expect("pr table");
        let parsed = crate::va::parse_table_text(&table).expect("va 表必须能读回");
        let p = parsed.get(1).expect("PR[1]");
        let got = p.xyzwpr.expect("xyzwpr");
        for (i, want) in [465.0, 0.0, 115.0, -180.0, -90.0, 0.0].iter().enumerate() {
            assert!((got[i] - want).abs() <= 1e-3, "{i}: {}", got[i]);
        }
        assert_eq!(p.config.as_deref(), Some("N U T, 0, 0, 0"));
    }

    #[test]
    fn crosscheck_positions_agrees_with_parsed_output() {
        // 复用读面的对拍器（不新写比较逻辑，SOP §4 口径单点）。
        let req = joint_req();
        let out = render(&req).expect("render");
        let parsed = crate::ls::LsFile::parse_bytes(&out.ls).expect("parse");
        let ours: Vec<crate::ls::PosRecord> = req
            .points
            .iter()
            .map(|p| {
                let mut rec = crate::ls::PosRecord {
                    raw: String::new(),
                    index: p.index,
                    comment: p.comment.clone(),
                    uf: p.uf,
                    ut: p.ut,
                    config: p.config.clone().unwrap_or_default(),
                    xyzwpr: None,
                    joints: None,
                    e1: None,
                };
                match p.kind {
                    PointKind::Joint(j) => rec.joints = Some(j),
                    PointKind::Cartesian(x) => rec.xyzwpr = Some(x),
                }
                rec
            })
            .collect();
        let diffs = crate::ls::crosscheck_positions(&ours, &parsed.positions);
        assert!(diffs.is_empty(), "{diffs:?}");
    }

    #[test]
    fn speed_spec_parser_covers_three_forms() {
        assert_eq!(
            parse_speed_spec("100%").expect("pct"),
            Speed::Percent(100.0)
        );
        assert_eq!(
            parse_speed_spec("33.5%").expect("pct"),
            Speed::Percent(33.5)
        );
        assert_eq!(
            parse_speed_spec("200mm/sec").expect("mm"),
            Speed::MmPerSec(200.0)
        );
        assert_eq!(parse_speed_spec("0.5 sec").expect("sec"), Speed::Sec(0.5));
        assert_eq!(
            parse_speed_spec("90deg/sec").expect("deg"),
            Speed::DegPerSec(90.0)
        );
        assert!(parse_speed_spec("").is_err());
        assert!(parse_speed_spec("0%").is_err());
        assert!(parse_speed_spec("101%").is_err());
        assert!(parse_speed_spec("100").is_err());
    }

    #[test]
    fn speed_rendering_keeps_forms() {
        assert_eq!(render_speed(&Speed::Percent(100.0)).expect("pct"), "100%");
        assert_eq!(render_speed(&Speed::Percent(33.5)).expect("pct"), "33.5%");
        assert_eq!(
            render_speed(&Speed::MmPerSec(200.0)).expect("mm"),
            "200mm/sec"
        );
        assert_eq!(render_speed(&Speed::Sec(0.5)).expect("sec"), "0.5sec");
        assert_eq!(
            render_speed(&Speed::Other(String::new())).expect("empty"),
            ""
        );
        assert!(render_speed(&Speed::Other("fast".to_string())).is_err());
        assert_eq!(
            render_termination(&Termination::Fine).expect("fine"),
            "FINE"
        );
        assert_eq!(
            render_termination(&Termination::Cnt(50)).expect("cnt"),
            "CNT50"
        );
        assert!(render_termination(&Termination::Cnt(101)).is_err());
    }

    #[test]
    fn l_or_c_missing_speed_is_rejected() {
        // L 段空速度：不许渲染出「无速度运动行」。
        let mut req = cartesian_req();
        req.motions[0].speed = Speed::Other(String::new());
        assert!(matches!(render(&req), Err(EmitError::UnrenderableSpeed(_))));
        // C 段（非中点行，2 个引用）空速度：同样拒绝。
        let mut req = cartesian_req();
        req.points.push(EmitPoint::cartesian(
            2,
            [415.0, 50.0, 115.0, -180.0, -90.0, 0.0],
        ));
        req.motions[0].motion = MotionType::Circle;
        req.motions[0].speed = Speed::Other(String::new());
        req.motions[0].pos_refs = vec![
            PosRef {
                reg: false,
                index: 1,
            },
            PosRef {
                reg: false,
                index: 2,
            },
        ];
        assert!(matches!(render(&req), Err(EmitError::UnrenderableSpeed(_))));
    }

    #[test]
    fn circle_midpoint_branch_is_narrow() {
        // 唯一合法：Circle + 单引用 + 速度与终止都空（圆弧中点行）。
        let mut ok = cartesian_req();
        ok.motions[0].motion = MotionType::Circle;
        ok.motions[0].speed = Speed::Other(String::new());
        ok.motions[0].termination = Termination::Other(String::new());
        assert!(render(&ok).is_ok(), "圆弧中点行应当允许双空");

        // 同组合但终止非空 ⇒ 不是中点行 ⇒ 拒绝。
        let mut bad = ok.clone();
        bad.motions[0].termination = Termination::Fine;
        assert!(matches!(render(&bad), Err(EmitError::UnrenderableSpeed(_))));

        // 双空用在 J 段 ⇒ 拒绝（后门不许被别的形态用上）。
        let mut joint = joint_req();
        joint.motions[0].speed = Speed::Other(String::new());
        joint.motions[0].termination = Termination::Other(String::new());
        assert!(matches!(
            render(&joint),
            Err(EmitError::MissingJointSpeed { motion: 0 })
        ));

        // Circle 但 2 个引用 + 双空 ⇒ 拒绝（中点行必须恰好 1 个引用）。
        let mut two = cartesian_req();
        two.points.push(EmitPoint::cartesian(
            2,
            [415.0, 50.0, 115.0, -180.0, -90.0, 0.0],
        ));
        two.motions[0].motion = MotionType::Circle;
        two.motions[0].speed = Speed::Other(String::new());
        two.motions[0].termination = Termination::Other(String::new());
        two.motions[0].pos_refs = vec![
            PosRef {
                reg: false,
                index: 1,
            },
            PosRef {
                reg: false,
                index: 2,
            },
        ];
        assert!(matches!(render(&two), Err(EmitError::UnrenderableSpeed(_))));
    }

    #[test]
    fn circle_via_line_carries_no_speed() {
        let mut req = cartesian_req();
        req.points.push(EmitPoint::cartesian(
            2,
            [415.0, 50.0, 115.0, -180.0, -90.0, 0.0],
        ));
        req.points.push(EmitPoint::cartesian(
            3,
            [365.0, 0.0, 115.0, -180.0, -90.0, 0.0],
        ));
        req.motions = vec![
            motion(
                MotionType::Circle,
                2,
                Speed::Other(String::new()),
                Termination::Other(String::new()),
            ),
            motion(
                MotionType::Circle,
                3,
                Speed::MmPerSec(100.0),
                Termination::Fine,
            ),
        ];
        let out = render(&req).expect("render");
        let text = String::from_utf8(out.ls.clone()).expect("ascii");
        // 中点行不许带尾部 `    ;`（否则速度会被读成 Other(";")，check 判终止类型未知）。
        assert!(text.contains("C P[2]\r\n"), "中点行应无 `;`：{text}");
        assert!(!text.contains("C P[2]    ;"), "中点行不许带 `;`：{text}");
        assert!(text.contains("C P[3] 100mm/sec FINE"), "{text}");
    }

    #[test]
    fn non_finite_point_values_rejected_by_all_render_paths() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for axis in 0..6 {
                let mut j = [0.0; 6];
                j[axis] = bad;
                let jp = EmitPoint::joint(1, j);
                let mut req = joint_req();
                req.points[0] = jp.clone();
                assert!(matches!(
                    render(&req),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));
                assert!(matches!(
                    render_position_block(&jp),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));
                assert!(matches!(
                    render_pr_table_va(std::slice::from_ref(&jp)),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));

                let mut x = [0.0; 6];
                x[axis] = bad;
                let xp = EmitPoint::cartesian(1, x);
                let mut req = cartesian_req();
                req.points[0] = xp.clone();
                assert!(matches!(
                    render(&req),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));
                assert!(matches!(
                    render_position_block(&xp),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));
                assert!(matches!(
                    render_pr_table_va(std::slice::from_ref(&xp)),
                    Err(EmitError::NonFinite { index: 1, .. })
                ));
            }
        }
    }

    #[test]
    fn comment_and_config_bounds_are_checked_before_output() {
        for bad in [
            "OK\";\r\n/END",
            "A\"B",
            "A\rB",
            "A\nB",
            "A\0B",
            "A\\B",
            "A'B",
        ] {
            let mut req = joint_req();
            req.comment = Some(bad.to_string());
            assert!(matches!(render(&req), Err(EmitError::BadComment { .. })));

            let mut p = EmitPoint::joint(1, [0.0; 6]);
            p.comment = Some(bad.to_string());
            assert!(matches!(
                render_position_block(&p),
                Err(EmitError::BadComment { .. })
            ));
            assert!(matches!(
                render_pr_table_va(&[p]),
                Err(EmitError::BadComment { .. })
            ));
        }
        let too_long = "A".repeat(MAX_COMMENT_LEN + 1);
        let mut p = EmitPoint::joint(1, [0.0; 6]);
        p.comment = Some(too_long);
        assert!(matches!(
            render_position_block(&p),
            Err(EmitError::BadComment { .. })
        ));
        let non_ascii = "焊";
        let mut p = EmitPoint::joint(1, [0.0; 6]);
        p.comment = Some(non_ascii.to_string());
        assert!(matches!(
            render_position_block(&p),
            Err(EmitError::NonAscii { .. })
        ));

        for bad_cfg in [
            "N U T, 0, 0, 0'",
            "N U T, 0, 0, 0\"",
            "N U T, 0, 0, 0\r\n",
            "N U T\0",
            "N U T, 0, 0, 0\u{7f}",
            "N U T, 0, 焊",
            "",
        ] {
            let mut p = EmitPoint::cartesian(1, [0.0; 6]);
            p.config = Some(bad_cfg.to_string());
            assert!(matches!(
                render_position_block(&p),
                Err(EmitError::BadConfig { .. })
            ));
            assert!(matches!(
                render_pr_table_va(&[p]),
                Err(EmitError::BadConfig { .. })
            ));
        }
    }

    #[test]
    fn empty_comment_is_allowed_and_valid_config_roundtrips() {
        let mut req = joint_req();
        req.comment = Some(String::new());
        let out = render(&req).expect("空 comment 允许");
        assert!(
            String::from_utf8(out.ls)
                .expect("ascii")
                .contains("COMMENT\t\t= \"\";")
        );

        let mut p = EmitPoint::cartesian(1, [0.0; 6]);
        p.comment = Some(String::new());
        p.config = Some("N U T, 0, 0, 0".to_string());
        let block = render_position_block(&p).expect("空点位 comment 允许");
        assert!(block.contains("CONFIG : 'N U T, 0, 0, 0',"), "{block}");
        let table = render_pr_table_va(std::slice::from_ref(&p)).expect("PR 表");
        assert!(table.contains("Config: N U T, 0, 0, 0"), "{table}");
    }

    #[test]
    fn helpers_reject_bad_point_directly() {
        let mut p = EmitPoint::cartesian(1, [0.0; 6]);
        p.config = Some("N U T' , 0".to_string());
        assert!(matches!(
            render_position_block(&p),
            Err(EmitError::BadConfig { .. })
        ));
        assert!(matches!(
            render_pr_table_va(&[p]),
            Err(EmitError::BadConfig { .. })
        ));

        let mut jp = EmitPoint::joint(2, [0.0; 6]);
        jp.config = Some("N U T, 0, 0, 0".to_string());
        assert_eq!(
            render_position_block(&jp),
            Err(EmitError::ConfigOnJointPoint { index: 2 })
        );
        assert_eq!(
            render_pr_table_va(&[jp]),
            Err(EmitError::ConfigOnJointPoint { index: 2 })
        );
    }
}
