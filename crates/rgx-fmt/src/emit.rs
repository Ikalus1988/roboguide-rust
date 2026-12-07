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
//! - **`UT` 从 1 起**：同上 CA（`UT : 0` ⇒ `ASBN-022 Out of range`）。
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
/// （`roboguide-mcp/docs/knowledge-map.md` CA，2026-12-03 探针矩阵）。
pub const DEFAULT_UT: u32 = 1;
/// FANUC 程序名上限。**不许下划线**：`ktrans` 报 `Id expected.`
/// （本仓 `rgx-kin/src/posegen.rs` 的单测 `program_names_have_no_underscore_and_carry_an_index`）。
pub const MAX_PROG_NAME_LEN: usize = 12;
/// `/POS` 数值小数位（0.001 mm / 0.001 deg，与 `make_tp_ls.py::joint_point` 一致）。
pub const POS_DECIMALS: usize = 3;

/// 写面错误。**一条都不许静默兜底**：要么产出完整 `.ls`，要么带原因的 `Err`。
#[derive(Debug, Clone, PartialEq)]
pub enum EmitError {
    /// `/ATTR` 的 COMMENT（或程序名）里出现非 ASCII 字节。
    /// 控制器按 latin-1 解释这些字节；写 UTF-8 会「编码炸裂」成乱码/拒收。
    NonAscii { field: &'static str, value: String },
    /// 程序名不合 FANUC 规则（空 / 超 12 字符 / 含下划线 / 非字母数字 / 无序号）。
    BadProgramName { name: String, why: &'static str },
    /// `--out` 的文件名（去 `.ls`）与 `/PROG` 名不一致 ⇒ 控制器拒收
    /// （`docs/issues/issue-30.md`：`/PROG` 名须与文件名一致）。
    NameFileMismatch { name: String, file: String },
    /// `UT == 0`（`ASBN-022 Out of range`）。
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
                write!(f, "程序名 {name:?} 不合 FANUC 规则：{why}")
            }
            EmitError::NameFileMismatch { name, file } => write!(
                f,
                "文件名 {file:?} 必须等于程序名 {name:?}（/PROG 名与文件名不一致控制器拒收）"
            ),
            EmitError::BadUt(ut) => write!(
                f,
                "UT 从 1 起，收到 {ut}；UT:0 会触发 ASBN-022 Out of range"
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

/// 校验 FANUC 程序名。
///
/// 规则来自实测，不是发明：**字母数字**、`1..=12` 字符、**不许下划线**
/// （`ktrans` 报 `Id expected.`）、**必带序号**（同名 `COPY OVERWRITE` 不可靠，
/// 会跑到别的程序上）。不截断、不修补：违规就是 `Err`。
pub fn check_program_name(name: &str) -> Result<(), EmitError> {
    if name.is_empty() {
        return Err(EmitError::BadProgramName {
            name: name.to_string(),
            why: "不能为空",
        });
    }
    if !name.is_ascii() {
        return Err(EmitError::NonAscii {
            field: "程序名",
            value: name.to_string(),
        });
    }
    if name.chars().count() > MAX_PROG_NAME_LEN {
        return Err(EmitError::BadProgramName {
            name: name.to_string(),
            why: "超过 12 字符",
        });
    }
    if name.contains('_') {
        return Err(EmitError::BadProgramName {
            name: name.to_string(),
            why: "不许下划线（ktrans 报 Id expected.）",
        });
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(EmitError::BadProgramName {
            name: name.to_string(),
            why: "只能用 ASCII 字母与数字",
        });
    }
    if !name.chars().any(|c| c.is_ascii_digit()) {
        return Err(EmitError::BadProgramName {
            name: name.to_string(),
            why: "必须含序号（同名 COPY OVERWRITE 不可靠）",
        });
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
    Ok(match s {
        Speed::Percent(v) => {
            if (v.fract()).abs() < f64::EPSILON {
                format!("{v:.0}%")
            } else {
                format!("{v:.1}%")
            }
        }
        Speed::MmPerSec(v) => format!("{}mm/sec", num(*v)),
        Speed::DegPerSec(v) => format!("{}deg/sec", num(*v)),
        Speed::Sec(v) => format!("{}sec", num(*v)),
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
fn num(v: f64) -> String {
    let mut s = format!("{v:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" { "0".to_string() } else { s }
}

// ---------------------------------------------------------------- 渲染

/// 生成 `.ls`。
///
/// 步骤（顺序即契约）：校验名字/注释/UT → 校验点与运动的引用关系 → 渲染
/// `/PROG` `/ATTR` `/MN` `/POS` `/END`（**全文 CRLF**）→ **自检**（把产物用
/// [`crate::ls::LsFile::parse_bytes`] 读回来，核对程序名与位置块数）。
///
/// 自检不是装饰：它把「写出来的自己读不回」挡在函数内，而不是留给调用方去猜。
pub fn render(req: &EmitRequest) -> Result<EmitOutput, EmitError> {
    check_program_name(&req.name)?;
    if let Some(c) = &req.comment
        && !c.is_ascii()
    {
        return Err(EmitError::NonAscii {
            field: "COMMENT",
            value: c.clone(),
        });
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
    out.push_str("/ATTR\r\n");
    out.push_str("OWNER\t\t= MNEDITOR;\r\n");
    if let Some(c) = &req.comment {
        out.push_str(&format!("COMMENT\t\t= \"{c}\";\r\n"));
    }
    out.push_str(&format!("FILE_NAME\t= {};\r\n", req.name));
    // F99：`DEFAULT_GROUP` 不能写 `1,1,*,*,*`；`1,*,*,*,*` 实测可过。
    out.push_str("DEFAULT_GROUP\t= 1,*,*,*,*;\r\n");
    out.push_str("/MN\r\n");

    for (mi, m) in req.motions.iter().enumerate() {
        let line = render_motion_line(mi, m, req)?;
        out.push_str(&line);
        out.push_str("\r\n");
    }

    out.push_str("/POS\r\n");
    if !req.positions_to_pr {
        for p in &req.points {
            out.push_str(&render_position_block(p));
            out.push_str("\r\n");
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
        Some(render_pr_table_va(&req.points))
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
pub fn render_position_block(p: &EmitPoint) -> String {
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
            for row in 0..3 {
                let a = row * 2;
                s.push_str(&format!(
                    "\tJ{} = {:>9.3} deg,\tJ{} = {:>9.3} deg",
                    a + 1,
                    j[a],
                    a + 2,
                    j[a + 1]
                ));
                if row < 2 {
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
    s
}

/// PR 灌入表（`.va` 文本）。**判据：产物必须能被 [`crate::va::parse_table_text`] 读回**。
///
/// 形态对齐控制器 `read_reg(n,'PR')` 原样回读（见 `va` 模块文档）：
/// 直角块 `Group/Config/X/Y/Z/W/P/R`；关节块 `Group/J1..J6 deg` 且不带 `Config`。
/// 名字取点的 `comment`（小写化成 ASCII 安全形式），没有就省略名字行前缀。
pub fn render_pr_table_va(points: &[EmitPoint]) -> String {
    let mut out = String::new();
    for p in points {
        out.push_str(&format!("PR[{}]\r\n", p.index));
        let name = p
            .comment
            .as_deref()
            .filter(|c| c.is_ascii())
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
    out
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
        }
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
        for bad in ["", "A_B01", "RGXDEMOABCDE1", "RGXDEMO", "RGX DEMO1"] {
            assert!(
                check_program_name(bad).is_err(),
                "{bad:?} 应当被拒（空/下划线/超长/无序号/空格）"
            );
        }
        for good in ["RGXDEMO01", "A1", "XYZ123456789"] {
            assert!(check_program_name(good).is_ok(), "{good:?} 应当通过");
        }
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
        req.name = "BAD_NAME".to_string();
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
}
