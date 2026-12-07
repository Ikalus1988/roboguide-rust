//! 最小 JSON 解析器——**只为 glTF 导入服务，零依赖**。
//!
//! ## 为什么手写
//!
//! glTF/GLB 的 JSON chunk 是**纯数据**（无 schema、无流式需求），我们只需要
//! 「取值 + 在坏数据上给出**字节偏移**」这一档能力。为这档能力引 `serde_json`
//! 会把一个通用序列化框架带进 `rgx-geom`（ADR-002 的「零额外依赖」承诺），
//! 而真正花时间的部分（accessor 解码、节点烘平）跟 JSON 库没关系。
//!
//! ## 口径（明确不做的事）
//!
//! - 只做 RFC 8259 的**读**子集：对象/数组/字符串/数字/`true`/`false`/`null`；
//! - 重复键 = 错误（glTF 里同名字段重复一定是生成器 bug，静默「后者覆盖」
//!   会把坏文件变好文件，违反本仓「不许静默兜底」的纪律）；
//! - 数字一律落成 `f64`（glTF 里没有超过 f64 精度的**整数**用途：
//!   索引/计数都是 u32 量级，`f64` 精确表示 ≤2⁵³）；
//! - 嵌套深度上限 [`MAX_DEPTH`]：防坏文件把递归解析打成栈溢出。

/// 嵌套深度上限（对象/数组各算一层）。
const MAX_DEPTH: usize = 64;

/// 解析后的 JSON 值。
///
/// 对象用 `Vec<(String, Json)>` 按出现顺序保存：glTF 解析需要「键是否存在」
/// 与遍历稳定性，不需要 O(1) 查找（对象都很小）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// 对象取值（非对象或无此键 ⇒ `None`）。
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// 数值（`Number` 之外一律 `None`）。
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// 非负整数（glTF 的索引/计数/枚举都是这一类）。
    ///
    /// `1.5`、`-1`、`NaN` 都不算——它们是坏数据，不是「近似整数」。
    pub(crate) fn as_usize(&self) -> Option<usize> {
        let n = self.as_f64()?;
        if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > u32::MAX as f64 {
            return None;
        }
        Some(n as usize)
    }

    /// 字符串。
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }

    /// 数组。
    pub(crate) fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }

    /// 对象。
    pub(crate) fn as_object(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Object(entries) => Some(entries),
            _ => None,
        }
    }
}

/// 解析一个完整 JSON 文本（前后允许空白，中间不允许垃圾）。
pub(crate) fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    p.skip_ws();
    let value = p.value(0)?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(p.err("trailing characters after the JSON value"));
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, reason: &str) -> String {
        format!("JSON error at byte {}: {reason}", self.pos)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, expected: u8) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", expected as char)))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        match self.peek() {
            None => Err(self.err("unexpected end of input")),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Json::String(self.string()?)),
            Some(b't') => self.literal("true", Json::Bool(true)),
            Some(b'f') => self.literal("false", Json::Bool(false)),
            Some(b'n') => self.literal("null", Json::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(c) => Err(self.err(&format!("unexpected byte 0x{c:02x}"))),
        }
    }

    fn literal(&mut self, word: &str, value: Json) -> Result<Json, String> {
        let end = self.pos + word.len();
        if self.bytes.get(self.pos..end) == Some(word.as_bytes()) {
            self.pos = end;
            Ok(value)
        } else {
            Err(self.err(&format!("expected '{word}'")))
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.eat(b'{')?;
        let mut entries: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("object key must be a string"));
            }
            let key = self.string()?;
            if entries.iter().any(|(k, _)| *k == key) {
                return Err(self.err(&format!("duplicate object key '{key}'")));
            }
            self.skip_ws();
            self.eat(b':')?;
            self.skip_ws();
            let value = self.value(depth + 1)?;
            entries.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(entries));
                }
                None => return Err(self.err("unexpected end of input")),
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Json, String> {
        self.eat(b'[')?;
        let mut items: Vec<Json> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(items));
                }
                None => return Err(self.err("unexpected end of input")),
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        // 整数部分：`0` 或 `[1-9][0-9]*`（RFC 8259，不容忍前导零）
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.err("number must not have a leading zero"));
                }
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.err("number needs an integer part")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("number needs digits after '.'"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("number needs digits in the exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let token = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("number is not valid UTF-8"))?;
        let n: f64 = token
            .parse()
            .map_err(|_| self.err(&format!("bad number literal '{token}'")))?;
        Ok(Json::Number(n))
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        // 逐字节收集：输入本身是 `&str`（合法 UTF-8），我们只搬运段落，
        // 因此结果仍是合法 UTF-8（`\u` 转义用 `char::encode_utf8` 追加）。
        let mut out: Vec<u8> = Vec::new();
        loop {
            let b = self
                .peek()
                .ok_or_else(|| self.err("unterminated string literal"))?;
            self.pos += 1;
            match b {
                b'"' => break,
                b'\\' => self.escape(&mut out)?,
                0x00..=0x1f => return Err(self.err("raw control character in string")),
                _ => out.push(b),
            }
        }
        String::from_utf8(out).map_err(|_| self.err("string is not valid UTF-8"))
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let b = self
            .peek()
            .ok_or_else(|| self.err("unterminated escape sequence"))?;
        self.pos += 1;
        match b {
            b'"' => out.push(b'"'),
            b'\\' => out.push(b'\\'),
            b'/' => out.push(b'/'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'u' => {
                let mut code = self.hex4()?;
                if (0xd800..=0xdbff).contains(&code) {
                    // 高代理：必须紧跟 `\uDC00..=\uDFFF`
                    if self.peek() != Some(b'\\') {
                        return Err(self.err("unpaired high surrogate in \\u escape"));
                    }
                    self.pos += 1;
                    self.eat(b'u')?;
                    let low = self.hex4()?;
                    if !(0xdc00..=0xdfff).contains(&low) {
                        return Err(self.err("high surrogate not followed by a low surrogate"));
                    }
                    code = 0x1_0000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                } else if (0xdc00..=0xdfff).contains(&code) {
                    return Err(self.err("unpaired low surrogate in \\u escape"));
                }
                let ch = char::from_u32(code)
                    .ok_or_else(|| self.err("\\u escape is not a Unicode scalar value"))?;
                let mut buf = [0u8; 4];
                out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            }
            _ => {
                self.pos -= 1;
                return Err(self.err("unknown escape sequence"));
            }
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut code = 0u32;
        for _ in 0..4 {
            let b = self
                .peek()
                .ok_or_else(|| self.err("truncated \\u escape"))?;
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(self.err("\\u escape needs 4 hex digits")),
            };
            self.pos += 1;
            code = code * 16 + digit as u32;
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_structures() {
        let v = parse(r#"{"a":[1,2.5,-3e2],"b":{"c":"x\"y"},"d":null,"e":true}"#).expect("json");
        assert_eq!(
            v.get("a").and_then(|a| a.as_array()).map(<[_]>::len),
            Some(3)
        );
        assert_eq!(
            v.get("a").unwrap().as_array().unwrap()[1].as_f64(),
            Some(2.5)
        );
        assert_eq!(
            v.get("a").unwrap().as_array().unwrap()[2].as_f64(),
            Some(-300.0)
        );
        assert_eq!(v.get("b").unwrap().get("c").unwrap().as_str(), Some("x\"y"));
        assert_eq!(v.get("d"), Some(&Json::Null));
        assert_eq!(v.get("e"), Some(&Json::Bool(true)));
    }

    #[test]
    fn parses_unicode_escapes_and_surrogate_pairs() {
        let v = parse(r#""\u4e2d\u6587 \ud83d\ude00""#).expect("json");
        assert_eq!(v.as_str(), Some("中文 😀"));
    }

    #[test]
    fn rejects_malformed_input_with_offsets() {
        for (text, needle) in [
            (r#"{"a":1,}"#, "object key must be a string"),
            (r#"{"a":1}{"#, "trailing characters"),
            (r#"[1,2"#, "unexpected end of input"),
            (r#"{"a":01}"#, "leading zero"),
            (r#"{"a":1.}"#, "digits after '.'"),
            (r#"{"a":1e}"#, "digits in the exponent"),
            (r#"{"a":-}"#, "integer part"),
            (r#""\ud800""#, "unpaired high surrogate"),
            ("\"a\u{1}b\"", "raw control character"),
        ] {
            let err = parse(text).expect_err(text);
            assert!(err.contains(needle), "{text}: {err}");
            assert!(err.contains("byte "), "{text}: {err}");
        }
    }

    #[test]
    fn duplicate_keys_are_errors_not_silent_overwrites() {
        let err = parse(r#"{"a":1,"a":2}"#).expect_err("dup");
        assert!(err.contains("duplicate object key"), "{err}");
    }

    #[test]
    fn deep_nesting_is_capped() {
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 8), "]".repeat(MAX_DEPTH + 8));
        let err = parse(&deep).expect_err("too deep");
        assert!(err.contains("nesting too deep"), "{err}");
    }

    #[test]
    fn integral_check_is_not_a_rounding_contest() {
        assert_eq!(Json::Number(3.0).as_usize(), Some(3));
        assert_eq!(Json::Number(3.5).as_usize(), None);
        assert_eq!(Json::Number(-1.0).as_usize(), None);
        assert_eq!(Json::Number(f64::NAN).as_usize(), None);
        assert_eq!(Json::Number(1e30).as_usize(), None);
        assert_eq!(Json::String("3".into()).as_usize(), None);
    }
}
