//! 解析层 typed error（W2 robust，2026-12-05）。
//!
//! 统一 `.ls` / `.tp` / `.sv` 解析失败的错误形态：
//! - **可定位**：变体字段带偏移 / 实有长度 / 声明长度 / 记录名，不是裸字符串；
//! - **可 match**：调用方按变体路由（例：[`ParseError::is_blank`] 复刻历史
//!   `starts_with("blank")` 的「空白 .tp 不算坏文件」语义），不再数字符串前缀；
//! - **Display 文案兼容历史前缀**（`blank tp …` / `lzss: …` / `not an LS …`），
//!   依赖输出文本的脚本不受影响。
//!
//! 错误类型改动面：`rgx-fmt` 三个解析入口 + [`crate::tp::decompress_lzss`] 的
//! `Err` 载荷由 `String` 换成本枚举（本仓唯一下游 = rgx-cli，已同步）。

use std::fmt;

/// `.ls` / `.tp` / `.sv` 解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// 不是 LS 程序（缺 `/PROG` 头）。
    NotLsProgram,
    /// 全 0xFF 空白 `.tp`（备份擦除残留；不算坏文件，调用方常按成功路径处理）。
    BlankTp,
    /// 截断：`what` 点名段/头，`offset` 定位，`len`/`need` 给实有/所需。
    Truncated {
        what: &'static str,
        offset: usize,
        len: usize,
        need: usize,
    },
    /// 声明长度越过 EOF：`declared` 是输入里写的数，`have` 是文件里实有的。
    DeclaredPastEof {
        what: &'static str,
        offset: usize,
        declared: usize,
        have: usize,
    },
    /// magic / 段标记不符（`got` = 实读到的字节）。
    BadMarker {
        what: &'static str,
        offset: usize,
        got: String,
    },
    /// LZSS 流损坏（`kind` 点名：`bad declared size` / `stream truncated` /
    /// `pair out of bounds` / `runaway loop`；`detail` 带具体数）。
    Lzss { kind: &'static str, detail: String },
    /// 记录声明的延伸越过 EOF（`.sv` 数据段记录，记录名可定位）。
    RecordPastEof {
        record: String,
        offset: usize,
        len: usize,
    },
}

impl ParseError {
    /// 历史路由语义：空白 `.tp`（全 0xFF）不是坏文件。
    pub fn is_blank(&self) -> bool {
        matches!(self, ParseError::BlankTp)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::NotLsProgram => {
                write!(f, "not an LS program (no /PROG header)")
            }
            ParseError::BlankTp => write!(f, "blank tp (all 0xFF)"),
            ParseError::Truncated {
                what,
                offset,
                len,
                need,
            } => write!(
                f,
                "{what} truncated at offset {offset}: have {len}, need {need}"
            ),
            ParseError::DeclaredPastEof {
                what,
                offset,
                declared,
                have,
            } => write!(
                f,
                "{what} past EOF at offset {offset}: declared {declared}, have {have}"
            ),
            ParseError::BadMarker { what, offset, got } => {
                write!(f, "{what} at offset {offset}: got {got}")
            }
            ParseError::Lzss { kind, detail } => write!(f, "lzss: {kind}{detail}"),
            ParseError::RecordPastEof {
                record,
                offset,
                len,
            } => write!(
                f,
                "sv: record {record} extent past EOF at offset {offset} (len={len})"
            ),
        }
    }
}

impl std::error::Error for ParseError {}
