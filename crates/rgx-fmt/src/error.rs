//! 解析层 typed error（rogue bytes must not panic the engine）。
//!
//! 各格式解析器（`.ls` / `.tp` / `.sv` / `.va`）的公开入口统一返回 [`ParseError`]；
//! 旧代码里的 `String` 错误经 `From<String>` 归类为带 `kind` 的 typed error。
//! `Display` 保留原消息文本，CLI/MCP/GUI 的既有文本契约不变。

use std::fmt;

/// 错误大类（可机器判定；具体原因见 [`ParseError::message`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// 不是对应格式的文件（例如 `.ls` 没有 `/PROG` 头）。
    NotRecognized,
    /// 魔数/段标记不符（`.tp` / `.sv` 容器）。
    BadMagic,
    /// 输入在读取前被截断（长度不足/字段越界）。
    Truncated,
    /// 数值字段不是合法数字。
    BadNumber,
    /// 语法/字段形态不合法。
    InvalidFormat,
    /// 其他解析错误。
    Other,
}

/// typed 解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ParseErrorKind,
    pub message: String,
    /// 出错位置（字节偏移；解析器未提供时为 `None`）。
    pub offset: Option<usize>,
}

impl ParseError {
    pub fn new(kind: ParseErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            offset: None,
        }
    }

    pub fn at(kind: ParseErrorKind, offset: usize, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            offset: Some(offset),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn kind(&self) -> ParseErrorKind {
        self.kind
    }

    /// 兼容旧测试的字符串查询（错误消息里是否含某段文字）。
    pub fn contains(&self, pat: &str) -> bool {
        self.message.contains(pat)
    }
}

impl Default for ParseError {
    fn default() -> Self {
        Self {
            kind: ParseErrorKind::Other,
            message: String::new(),
            offset: None,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::ops::Deref for ParseError {
    type Target = str;

    fn deref(&self) -> &str {
        &self.message
    }
}

impl std::error::Error for ParseError {}

impl From<String> for ParseError {
    fn from(message: String) -> Self {
        let kind = classify(&message);
        Self {
            kind,
            message,
            offset: None,
        }
    }
}

impl From<&str> for ParseError {
    fn from(message: &str) -> Self {
        Self::from(message.to_string())
    }
}

impl From<ParseError> for String {
    fn from(e: ParseError) -> String {
        e.message
    }
}

fn classify(message: &str) -> ParseErrorKind {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not an ls program") || lower.contains("没找到任何") {
        ParseErrorKind::NotRecognized
    } else if lower.contains("magic") || lower.contains("marker missing") {
        ParseErrorKind::BadMagic
    } else if lower.contains("short")
        || lower.contains("truncat")
        || lower.contains("out of bounds")
        || lower.contains("out-of-bounds")
    {
        ParseErrorKind::Truncated
    } else if lower.contains("parse") || lower.contains("bad number") || lower.contains("number") {
        ParseErrorKind::BadNumber
    } else if lower.contains("invalid") || lower.contains("malformed") || lower.contains("既没读到")
    {
        ParseErrorKind::InvalidFormat
    } else {
        ParseErrorKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_errors_keep_display_text_and_gain_kind() {
        let e: ParseError = "not an LS program (no /PROG header)".to_string().into();
        assert_eq!(e.kind(), ParseErrorKind::NotRecognized);
        assert_eq!(e.to_string(), "not an LS program (no /PROG header)");
        let e: ParseError = "tp: attr area too short".to_string().into();
        assert_eq!(e.kind(), ParseErrorKind::Truncated);
        assert_eq!(String::from(e), "tp: attr area too short");
    }
}
