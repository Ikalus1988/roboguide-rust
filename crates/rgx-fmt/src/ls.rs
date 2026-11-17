//! `.ls`（ASCII TP 程序）解析与往返。
//!
//! 双轨设计：**原文逐行保留**（round-trip 按构造逐字节成立）+ **结构化解析**
//! （运动语句/位置记录的字段暴露给上层校验与对比，G1.1 对拍 tpLs.js 用）。
//! 未识别的语句不丢——一律以 [`StatementKind::Other`] 连原文带过。

/// 运动类型（`J`/`L`/`C`/`A`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionType {
    Joint,
    Linear,
    Circle,
    Arc,
}

/// 速度值（运动语句第 3 段）。
#[derive(Debug, Clone, PartialEq)]
pub enum Speed {
    /// `100%` / `33%`
    Percent(f64),
    /// `200mm/sec`
    MmPerSec(f64),
    /// `90deg/sec`
    DegPerSec(f64),
    /// `0.5sec`
    Sec(f64),
    /// 未识别形态，原文保留
    Other(String),
}

/// 终止类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Termination {
    Fine,
    /// `CNT0`–`CNT100`
    Cnt(u8),
    Other(String),
}

/// 运动语句的结构化字段（P0 范围：类型/位置引用/速度/终止；尾段原文保留）。
#[derive(Debug, Clone, PartialEq)]
pub struct MotionStmt {
    pub motion: MotionType,
    /// `P[n]` 引用（圆弧/弧焊有第 2 引用）。
    pub pos_refs: Vec<u32>,
    pub speed: Speed,
    pub termination: Termination,
    /// ACC/Offset/TA/TB 等未拆字段的原文尾段（含前导空格，保证可回写）。
    pub rest: String,
}

/// 语句种类。
#[derive(Debug, Clone, PartialEq)]
pub enum StatementKind {
    Motion(MotionStmt),
    /// `:` 后为注释文本。
    Comment(String),
    /// 其他语句（UTOOL_NUM/R[]/CALL/逻辑…），原文带过。
    Other,
}

/// `/MN` 段中的一个语句（含原始行文本）。
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub raw: String,
    pub kind: StatementKind,
}

/// `/POS` 段中的一个位置记录（GP1 块字段 + 原文块）。
#[derive(Debug, Clone, PartialEq)]
pub struct PosRecord {
    pub raw: String,
    pub index: u32,
    pub uf: u32,
    pub ut: u32,
    pub config: String,
    /// X Y Z W P R
    pub xyzwpr: [f64; 6],
}

/// 解析后的 `.ls` 文件。`raw` 是**原始字节**（GBK/UTF-8 通吃）；
/// `to_bytes()` 原样回写（逐字节 round-trip）。字段解析用 lossy 解码——
/// 语句字段全是 ASCII，注释乱码不影响。
#[derive(Debug, Clone, PartialEq)]
pub struct LsFile {
    pub raw: Vec<u8>,
    pub program_name: String,
    pub statements: Vec<Statement>,
    pub positions: Vec<PosRecord>,
    /// `/POS` 段中出现的位置块总数（含解析失败的）——seen != parsed 即有静默丢失。
    pub pos_blocks_seen: usize,
}

impl std::fmt::Display for LsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.raw))
    }
}

fn parse_speed(s: &str) -> Speed {
    let t = s.trim();
    if let Some(v) = t.strip_suffix('%')
        && let Ok(v) = v.parse()
    {
        return Speed::Percent(v);
    }
    if let Some(v) = t.strip_suffix("mm/sec")
        && let Ok(v) = v.parse()
    {
        return Speed::MmPerSec(v);
    }
    if let Some(v) = t.strip_suffix("deg/sec")
        && let Ok(v) = v.parse()
    {
        return Speed::DegPerSec(v);
    }
    if let Some(v) = t.strip_suffix("sec")
        && let Ok(v) = v.parse()
    {
        return Speed::Sec(v);
    }
    Speed::Other(t.to_string())
}

fn parse_termination(s: &str) -> Termination {
    let t = s.trim();
    if t.eq_ignore_ascii_case("FINE") {
        return Termination::Fine;
    }
    if let Some(v) = t.strip_prefix("CNT").or_else(|| t.strip_prefix("cnt"))
        && let Ok(v) = v.trim().parse::<u8>()
    {
        return Termination::Cnt(v);
    }
    Termination::Other(t.to_string())
}

/// 解析运动语句内容（`:` 之后的部分），失败返回 `None`。
fn parse_motion(body: &str) -> Option<MotionStmt> {
    let mut it = body.split_whitespace();
    let m = match it.next()? {
        "J" | "j" => MotionType::Joint,
        "L" | "l" => MotionType::Linear,
        "C" | "c" => MotionType::Circle,
        "A" | "a" => MotionType::Arc,
        _ => return None,
    };
    let mut pos_refs = Vec::new();
    let mut tok = it.next()?;
    loop {
        if tok.len() > 2
            && (tok.starts_with('P') || tok.starts_with('p'))
            && tok[1..].starts_with('[')
        {
            let n: u32 = tok[2..tok.len() - 1].parse().ok()?;
            pos_refs.push(n);
            tok = it.next()?;
        } else {
            break;
        }
    }
    if pos_refs.is_empty() {
        return None;
    }
    let speed = parse_speed(tok);
    let term_tok = it.next()?;
    let termination = parse_termination(term_tok);
    // 尾段原文：从 term 之后的剩余部分（保原文含空格，便于回写）
    let rest = if term_tok.len() + 1 < body.len() {
        // 定位 term 之后的内容：用 term 在 body 中的最后一次出现
        let pos = body.rfind(term_tok)? + term_tok.len();
        body[pos..].to_string()
    } else {
        String::new()
    };
    Some(MotionStmt {
        motion: m,
        pos_refs,
        speed,
        termination,
        rest,
    })
}

fn parse_statement(raw: &str) -> Statement {
    let mut body = raw.trim_start();
    // 去行号前缀（导出形态 `3: : J ...`）
    if let Some(i) = body.find(':') {
        let prefix = &body[..i];
        if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) {
            body = body[i + 1..].trim_start();
        }
    }
    // 语句冒号 `: ...`
    let is_stmt_line = body.starts_with(':');
    let body = body.strip_prefix(':').unwrap_or(body).trim();
    let kind = if body.is_empty() || body == ";" {
        StatementKind::Comment(String::new())
    } else if let Some(m) = parse_motion(body) {
        StatementKind::Motion(m)
    } else if is_stmt_line && !body.starts_with(|c: char| c.is_ascii_uppercase()) {
        StatementKind::Comment(body.to_string())
    } else {
        StatementKind::Other
    };
    Statement {
        raw: raw.to_string(),
        kind,
    }
}

/// 解析带单位后缀的数值（`2414.108  mm` / `-171.348 deg`），取前导数值。
fn parse_leading_f64(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.parse().ok()
}

/// 解析一个 `P[n]{ ... };` 位置块（取 GP1 块字段）。
fn parse_pos_block(raw: &str) -> Option<PosRecord> {
    let head = raw.trim_start();
    let idx_str = head.strip_prefix('P')?;
    let idx_str = idx_str.strip_prefix('[')?;
    let close = idx_str.find(']')?;
    let index: u32 = idx_str[..close].parse().ok()?;
    let uf = field_after(raw, "UF")?.parse().ok()?;
    let ut = field_after(raw, "UT")?.parse().ok()?;
    // CONFIG 值含逗号（'N U T, 0, 0, 0'），直接在 "CONFIG" 之后取引号串
    let cfg_tail = &raw[raw.find("CONFIG")?..];
    let config = quoted(cfg_tail)?;
    let mut xyzwpr = [0.0; 6];
    for (i, key) in ["X =", "Y =", "Z =", "W =", "P =", "R ="]
        .iter()
        .enumerate()
    {
        let v = field_after(raw, key)?;
        xyzwpr[i] = parse_leading_f64(v)?;
    }
    Some(PosRecord {
        raw: raw.to_string(),
        index,
        uf,
        ut,
        config,
        xyzwpr,
    })
}

/// 取 `label`（含分隔符）之后、下一个逗号/换行之前的片段。
fn field_after<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let mut search_from = 0;
    while let Some(i) = text[search_from..].find(label) {
        let at = search_from + i + label.len();
        let before_ok = search_from + i == 0
            || !text[..search_from + i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok {
            // tolerate "UF : 0" / "UF: 0" spacing variants
            let rest = text[at..].trim_start();
            let rest = rest.strip_prefix(':').unwrap_or(rest).trim_start();
            let end = rest.find([',', '\n']).unwrap_or(rest.len());
            let frag = rest[..end].trim();
            if !frag.is_empty() {
                return Some(frag);
            }
        }
        search_from = at;
    }
    None
}

fn quoted(s: &str) -> Option<String> {
    let start = s.find('\'')? + 1;
    let end = s[start..].find('\'')? + start;
    Some(s[start..end].to_string())
}

impl LsFile {
    /// 解析 `.ls` 原始字节（GBK/UTF-8 通吃）。
    pub fn parse_bytes(raw: &[u8]) -> Result<Self, String> {
        let text = String::from_utf8_lossy(raw);
        let text = text.as_ref();
        let mut out = Self::parse(text)?;
        out.raw = raw.to_vec();
        Ok(out)
    }

    /// 解析 `.ls` 文本（测试便利入口）。
    pub fn parse(text: &str) -> Result<Self, String> {
        let first = text.trim_start();
        if !first.starts_with("/PROG") {
            return Err("not an LS program (no /PROG header)".to_string());
        }
        let program_name = first
            .lines()
            .next()
            .map(|l| {
                l.trim()
                    .strip_prefix("/PROG")
                    .unwrap_or("")
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        let mut statements = Vec::new();
        let mut positions = Vec::new();
        let mut pos_blocks_seen = 0usize;
        let mut section = "";
        let mut pos_buf: Option<String> = None;
        for line in text.lines() {
            let t = line.trim_start();
            if t.starts_with("/MN") {
                section = "mn";
                continue;
            }
            if t.starts_with("/POS") {
                section = "pos";
                continue;
            }
            if t.starts_with("/END") {
                break;
            }
            match section {
                "mn" => {
                    if t.trim().is_empty() {
                        continue;
                    }
                    statements.push(parse_statement(line));
                }
                "pos" => {
                    if t.trim().is_empty() {
                        continue;
                    }
                    if let Some(buf) = pos_buf.as_mut() {
                        buf.push_str(line);
                        buf.push('\n');
                        if t.contains('}') {
                            let raw = buf.clone();
                            pos_blocks_seen += 1;
                            if let Some(rec) = parse_pos_block(&raw) {
                                positions.push(rec);
                            }
                            pos_buf = None;
                        }
                    } else if t.starts_with('P') && t.contains('{') {
                        let mut buf = String::new();
                        buf.push_str(line);
                        buf.push('\n');
                        if t.contains('}') {
                            pos_blocks_seen += 1;
                            if let Some(rec) = parse_pos_block(&buf) {
                                positions.push(rec);
                            }
                        } else {
                            pos_buf = Some(buf);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(LsFile {
            raw: text.as_bytes().to_vec(),
            program_name,
            statements,
            positions,
            pos_blocks_seen,
        })
    }

    /// 原样回写（逐字节 round-trip）。
    pub fn to_bytes(&self) -> &[u8] {
        &self.raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "/PROG DEMO\n\
/ATTR\n\
COMMENT = \"test prog\";\n\
/MN\n\
:   ;\n\
: UTOOL_NUM=0 ;\n\
: J P[1] 100% FINE ;\n\
: L P[2] 200mm/sec CNT100 ACC20 Tool_Offset,PR[1] ;\n\
: C P[3] P[4] 50mm/sec FINE ;\n\
/POS\n\
P[1]{\n\
   GP1:\n\
   UF : 0, UT : 1, CONFIG : 'N U T, 0, 0, 0',\n\
   X = 465.000, Y = 0.000, Z = 365.000,\n\
   W = 180.000, P = -90.000, R = 0.000\n\
};\n\
P[2]{\n\
   GP1:\n\
   UF : 2, UT : 3, CONFIG : 'F D B, 1, 0, 1',\n\
   X = -1.5, Y = 2.25, Z = 3.0,\n\
   W = 0.0, P = 45.0, R = -180.0\n\
};\n\
/END\n";

    #[test]
    fn parses_program_name_sections_and_counts() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.program_name, "DEMO");
        assert_eq!(f.statements.len(), 5);
        assert_eq!(f.positions.len(), 2);
    }

    #[test]
    fn parses_motion_fields() {
        let f = LsFile::parse(SAMPLE).unwrap();
        let motions: Vec<&MotionStmt> = f
            .statements
            .iter()
            .filter_map(|s| match &s.kind {
                StatementKind::Motion(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(motions.len(), 3);
        assert_eq!(motions[0].motion, MotionType::Joint);
        assert_eq!(motions[0].pos_refs, vec![1]);
        assert_eq!(motions[0].speed, Speed::Percent(100.0));
        assert_eq!(motions[0].termination, Termination::Fine);
        assert_eq!(motions[1].motion, MotionType::Linear);
        assert_eq!(motions[1].speed, Speed::MmPerSec(200.0));
        assert_eq!(motions[1].termination, Termination::Cnt(100));
        assert!(motions[1].rest.contains("ACC20"));
        assert_eq!(motions[2].motion, MotionType::Circle);
        assert_eq!(motions[2].pos_refs, vec![3, 4]);
    }

    #[test]
    fn parses_pos_records() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.positions[0].index, 1);
        assert_eq!(f.positions[0].uf, 0);
        assert_eq!(f.positions[0].ut, 1);
        assert_eq!(f.positions[0].config, "N U T, 0, 0, 0");
        assert_eq!(
            f.positions[0].xyzwpr,
            [465.0, 0.0, 365.0, 180.0, -90.0, 0.0]
        );
        assert_eq!(f.positions[1].index, 2);
        assert_eq!(f.positions[1].uf, 2);
        assert_eq!(f.positions[1].xyzwpr[0], -1.5);
    }

    #[test]
    fn roundtrip_is_byte_identical() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.to_bytes(), SAMPLE.as_bytes());
        // GBK 字节也保 round-trip（字段解析 lossy 不影响原文）
        let mut gbk = b"/PROG G
/MN
"
        .to_vec();
        gbk.extend_from_slice(&[0x3a, 0x20, 0xa1, 0xa1, 0x3b]); // ": " + GBK 字节 + ";"
        let f = LsFile::parse_bytes(&gbk).unwrap();
        assert_eq!(f.to_bytes(), &gbk[..]);
    }

    #[test]
    fn parses_unit_suffixed_values_and_counts_seen() {
        let src = "/PROG U\n/MN\n: J P[1] 100% FINE ;\n/POS\nP[1]{\n   GP1:\n\tUF : 1, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',\n\tX =  2414.108  mm,\tY =  -102.739  mm,\tZ =  1407.045  mm,\n\tW =  -171.348 deg,\tP =    -8.307 deg,\tR =  -161.762 deg\n};\nP[2]{\nBROKEN};\n/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.pos_blocks_seen, 2);
        assert_eq!(f.positions.len(), 1);
        assert_eq!(f.positions[0].xyzwpr[0], 2414.108);
        assert_eq!(f.positions[0].xyzwpr[1], -102.739);
    }

    #[test]
    fn rejects_non_program_text() {
        assert!(LsFile::parse("17-NOV-26 ERRALL report\n").is_err());
    }

    #[test]
    fn motion_parse_edge_speeds_and_termination() {
        let m = parse_motion("J P[10] 33% CNT0").unwrap();
        assert_eq!(m.speed, Speed::Percent(33.0));
        assert_eq!(m.termination, Termination::Cnt(0));
        let m = parse_motion("L P[2] 25.4mm/sec FINE").unwrap();
        assert_eq!(m.speed, Speed::MmPerSec(25.4));
        let m = parse_motion("A P[7] P[8] 90deg/sec CNT50").unwrap();
        assert_eq!(m.motion, MotionType::Arc);
        assert_eq!(m.pos_refs, vec![7, 8]);
        assert_eq!(m.speed, Speed::DegPerSec(90.0));
    }
}
