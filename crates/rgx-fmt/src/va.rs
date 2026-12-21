//! 位置寄存器 `PR[n]` 的表：**`.va` 文本块 → 结构化位姿**（G3.1 补「收端」）。
//!
//! 为什么需要（2026-12-01 复盘查出的判断错误）
//! ------------------------------------------
//! 此前的跨仓交接面（`docs/collab-roboguide-mcp.md` §二.1）写「`$PR[n]` 的结构化读取
//! **阻塞在 roboguide-mcp**，rgx 侧已就绪」。实测不成立：
//!
//! | 说法 | 实测 |
//! |---|---|
//! | 「mcp 只给 KCL 原文，缺已解码形态」 | ❌ `rg_rpc.read_reg(n,'PR')` 返回的就是可解析的 `.va` 块（`Group: 1  Config: …` + 分量行） |
//! | 「rgx 侧已就绪，只等 mcp」 | ❌ rgx 侧**消费 PR 的代码是 0 行**（`grep -r posreg crates/` = 0）：`moves_from_ls` 见到 `m.pos_refs[].reg` 直接跳过，**从来没有输入入口** |
//!
//! ⇒ 真正的缺口在本仓这一侧：把人已经能读到的 `.va` 文本**变成运动目标**。
//! 这个模块就是那个收端，它不需要 mcp 做任何改动。
//!
//! 支持的输入
//! ----------
//! **`.va` 文本块**（控制器 `read_reg(n,'PR')` / `read_var` 的**原样**回读，免转换）：
//! ```text
//! PR[10]
//! 'PICK_MP01'   Group: 1   Config: N U T, 0, 0, 0
//! X: 332.438   Y: 246.335   Z: 179.614
//! W: 179.963   P: 0.242   R: 89.478
//! ```
//! 空读（`'' Uninitialized`）⇒ 记成 `uninitialized`，**不当成 0 位姿**。
//!
//! 为什么只吃文本、不在这里吃 JSON：本 crate 是**零依赖**的（ADR-002 单文件分发）。
//! JSON 表结构由 `rgx-cli` 的 `--pr-table` 负责解析后喂进 [`PrTable`]。
//!
//! 口径纪律
//! --------
//! - **未初始化 ≠ 零位姿**：`Uninitialized` 的 PR 若被当成 `[0;6]`，机器人会被指到
//!   原点 ⇒ 报告必须把它列成「有记录但没值」，不能混进可达性统计（实测血债：
//!   `INTP-311` 全是控制器 PR 为空导致的）。
//! - **两种表示不混用**：`.va` 块要么给 `X/Y/Z/W/P/R`，要么给 `J1..J6`；同一条都缺
//!   ⇒ 解析失败（返回 `None`），不猜。

use std::collections::BTreeMap;

use crate::error::ParseError;

/// 一条位置寄存器的值。
#[derive(Debug, Clone, PartialEq)]
pub struct PrEntry {
    pub index: u32,
    /// 组号（`$POSREG[组,号]` 的组，默认为 1）。
    pub group: u32,
    /// `.va` 块首行的注释名（`'PICK_MP01'`）。TP 里 `PR[10:PICK_MP01]` 与它同源。
    pub comment: Option<String>,
    /// `Config : 'N U T, 0, 0, 0'` 原样（**未**映射成 FANUC 语义，见 issue #2）。
    pub config: Option<String>,
    /// 直角表示 X Y Z W P R（mm / deg）。
    pub xyzwpr: Option<[f64; 6]>,
    /// 关节表示 J1–J6（**度**，`.va` 块里原样就是度）。
    pub joints: Option<[f64; 6]>,
    /// 用户/工具坐标系号（`.va` 块里可能带 `UF : 0, UT : 1`）。
    pub uf: u32,
    pub ut: u32,
    /// 控制器说这条**没值**（`'' Uninitialized`）——与「没有这条记录」是两件事。
    pub uninitialized: bool,
}

impl PrEntry {
    fn empty(index: u32) -> Self {
        PrEntry {
            index,
            group: 1,
            comment: None,
            config: None,
            xyzwpr: None,
            joints: None,
            uf: 0,
            ut: 0,
            uninitialized: false,
        }
    }

    /// 能当运动目标用吗（有值 + 至少一种表示，且所有已给表示都是有限数）。
    pub fn is_usable(&self) -> bool {
        let finite = |v: Option<[f64; 6]>| v.is_none_or(|a| a.iter().all(|x| x.is_finite()));
        !self.uninitialized
            && (self.xyzwpr.is_some() || self.joints.is_some())
            && finite(self.xyzwpr)
            && finite(self.joints)
    }
}

/// PR 表（按索引查）。
#[derive(Debug, Clone, Default)]
pub struct PrTable {
    entries: BTreeMap<u32, PrEntry>,
}

impl PrTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, e: PrEntry) {
        self.entries.insert(e.index, e);
    }

    /// 按索引取（组号只作记录；同号跨组不重复存）。
    pub fn get(&self, index: u32) -> Option<&PrEntry> {
        self.entries.get(&index)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &PrEntry> {
        self.entries.values()
    }

    /// 录入了但控制器说没值的那几条（报告里必须单列，不许静默当 0）。
    pub fn uninitialized_indexes(&self) -> Vec<u32> {
        self.entries
            .values()
            .filter(|e| e.uninitialized)
            .map(|e| e.index)
            .collect()
    }
}

// ---------------------------------------------------------------- .va 文本

/// `.va` 块文本 → 表。条目以 `PR[<n>]` 行分隔（可以有 `=`，也可以没有）。
///
/// 容忍 `vars_watch` 那种**压成一行**的形态（`Group: 1 | J1 = 0.000 deg …`），
/// 也容忍控制器原样的多行块。
pub fn parse_table_text(text: &str) -> Result<PrTable, ParseError> {
    parse_table_text_inner(text).map_err(ParseError::from)
}

fn parse_table_text_inner(text: &str) -> Result<PrTable, String> {
    let mut table = PrTable::new();
    let mut cur: Option<(u32, String)> = None;
    let mut pending_header: Option<u32> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some((idx, inline)) = pr_header(t) {
            if let Some((i, body)) = cur.take() {
                let entry = parse_va_block_inner(i, &body)?;
                insert_unique(&mut table, entry)?;
            }
            // `PR[10]` 单独一行 ⇒ 下一行起才是块；后面还有内容 ⇒ 同行就是块的开头
            if inline.trim().is_empty() {
                pending_header = Some(idx);
            } else {
                pending_header = None;
                cur = Some((idx, inline.trim().to_string()));
            }
            continue;
        }
        if let Some(idx) = pending_header.take() {
            cur = Some((idx, t.to_string()));
            continue;
        }
        match &mut cur {
            Some((_, body)) => {
                body.push(' ');
                body.push_str(t);
            }
            None => return Err(format!("有一段不属于任何 PR[n] 的内容：{t:?}")),
        }
    }
    if let Some((i, body)) = cur.take() {
        let entry = parse_va_block_inner(i, &body)?;
        insert_unique(&mut table, entry)?;
    }
    if table.is_empty() {
        return Err("没找到任何 `PR[<n>]` 条目".to_string());
    }
    Ok(table)
}

/// 同号 PR 条目重复（同组/跨组）一律拒绝，不做 last-wins 覆盖。
fn insert_unique(table: &mut PrTable, entry: PrEntry) -> Result<(), String> {
    if let Some(prev) = table.get(entry.index) {
        return Err(format!(
            "PR[{}] 重复（duplicate PR 号：group {} 与 group {}），拒绝 last-wins 覆盖",
            entry.index, prev.group, entry.group
        ));
    }
    table.insert(entry);
    Ok(())
}

/// 行首是 `PR[<n>]`（允许 `PR[10]` / `PR[10] = …` / `PR[10:name]` / `PR[3] 内容`）
/// ⇒ 返回 `(索引, 方括号之后的余下内容)`。
fn pr_header(t: &str) -> Option<(u32, &str)> {
    let rest = t
        .strip_prefix("PR[")
        .or_else(|| t.strip_prefix("PR ["))?
        .trim_start();
    let close = rest.find(']')?;
    let inner = &rest[..close];
    let inner = inner.split(':').next().unwrap_or(inner).trim();
    let idx = inner.parse::<u32>().ok()?;
    let after = rest[close + 1..].trim_start();
    // 允许 `PR[10] = …` 这种写法
    let after = after.strip_prefix('=').unwrap_or(after).trim_start();
    Some((idx, after))
}

/// 解析一个 `.va` 值块（**不含** `PR[n]` 前缀）。
///
/// 实测形态（控制器 `read_reg(n,"PR")` 原样）：
/// - 空：`'' Uninitialized`（可能带前导空格、可能只有 `Uninitialized`）
/// - 直角：`'名字'  Group: 1  Config: N D B, 0, 0, 0` + `X: … Y: … Z: …` + `W: … P: … R: …`
/// - 关节：`'名字'  Group: 1  J1 = 0.000 deg  J2 = -30.001 deg …`
pub fn parse_va_block(index: u32, body: &str) -> Result<PrEntry, ParseError> {
    parse_va_block_inner(index, body).map_err(ParseError::from)
}

fn parse_va_block_inner(index: u32, body: &str) -> Result<PrEntry, String> {
    let mut e = PrEntry::empty(index);
    let body = body.trim();
    if body.is_empty() {
        return Err(format!("PR[{index}] 没有任何内容"));
    }
    // 空读：`'' Uninitialized` / `Uninitialized`
    let lower = body.to_ascii_lowercase();
    if lower.contains("uninitialized") && !lower.contains("group") {
        e.comment = name_quoted(body);
        e.uninitialized = true;
        return Ok(e);
    }
    e.comment = name_quoted(body);
    e.group = keyword_u32(body, "Group").unwrap_or(1);
    e.config = config_of(body);
    e.uf = keyword_u32(body, "UF").unwrap_or(0);
    e.ut = keyword_u32(body, "UT").unwrap_or(0);
    if let Some((field, token)) = non_finite_field(body) {
        return Err(format!(
            "PR[{index}] 字段 {field} 含非有限值（non-finite / overflow）：{token:?}"
        ));
    }
    e.xyzwpr = xyz_of(body);
    e.joints = joints_of(body);
    if e.xyzwpr.is_none() && e.joints.is_none() {
        return Err(format!(
            "PR[{index}] 里既没读到 X/Y/Z/W/P/R 也没读到 J1..J6：{body:?}"
        ));
    }
    Ok(e)
}

/// 取单引号里的名字（`'Home Position'`）。
fn name_quoted(s: &str) -> Option<String> {
    let start = s.find('\'')? + 1;
    let end = s[start..].find('\'')? + start;
    let name = s[start..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// 取 `Label: <number>` / `Label : <number>` 的整数。
fn keyword_u32(s: &str, label: &str) -> Option<u32> {
    let at = find_label(s, label)?;
    let rest = s[at..].trim_start();
    let rest = rest.strip_prefix(':').unwrap_or(rest).trim_start();
    let tok: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    tok.parse().ok()
}

/// `Config : 'N U T, 0, 0, 0'` 或 `Config: N U T, 0, 0, 0`（可能压在一行里）。
///
/// ⚠ 实测坑：`.va` 块被压成一行时，Config 值后面**紧跟** `X: …`。
/// 只按 `\n`/`|` 截止会把 `X: 332.438 Y: 246.335` 一起吞进 config
/// ⇒ 必须截在**下一个 `标签:` / `标签=`** 的标签起点。
fn config_of(s: &str) -> Option<String> {
    let at = find_label(s, "Config")?;
    let rest = s[at..].trim_start();
    let rest = rest.strip_prefix(':').unwrap_or(rest).trim_start();
    // 带引号优先（`'N U T, 0, 0, 0'`）
    if let Some(q) = quote_in(rest) {
        return Some(q);
    }
    let end = next_label_start(rest).unwrap_or(rest.len());
    let v = rest[..end].trim().trim_end_matches(',').trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// 找 `rest` 里**下一个**形如 `字母串 空格* [:=]` 的标签起点。
///
/// 用来把「Config 的值」与「同一行里随后的 X/Y/Z 分量」切干净：
/// `N U T, 0, 0, 0 X: 332.438` ⇒ 命中 `X` 的位置。
fn next_label_start(rest: &str) -> Option<usize> {
    let b = rest.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        if !b[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_alphabetic() {
            i += 1;
        }
        // 字母串后面允许空格，然后必须是 `:` 或 `=`
        let mut j = i;
        while j < b.len() && b[j] == b' ' {
            j += 1;
        }
        if j < b.len() && (b[j] == b':' || b[j] == b'=') {
            return Some(start);
        }
    }
    None
}

fn quote_in(s: &str) -> Option<String> {
    for q in ['\'', '"'] {
        let Some(i) = s.find(q) else { continue };
        let Some(j) = s[i + 1..].find(q) else {
            continue;
        };
        return Some(s[i + 1..i + 1 + j].to_string());
    }
    None
}

/// 找 `label` 后面紧跟 `:` 或 `=` 或空格的位置（避免命中 `X` 之于 `XY`）。
fn find_label(s: &str, label: &str) -> Option<usize> {
    let mut from = 0usize;
    while let Some(i) = s[from..].find(label) {
        let abs = from + i;
        let before_ok = abs == 0
            || !s[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok {
            let after = abs + label.len();
            let tail = s[after..].trim_start();
            if tail.starts_with(':') || tail.starts_with('=') {
                return Some(after);
            }
        }
        from = abs + label.len();
    }
    None
}

/// 取标签后的数值 token（不含非有限判定）。
fn label_number_token(s: &str, label: &str) -> Option<String> {
    let at = find_label(s, label)?;
    let rest = s[at..].trim_start();
    let rest = rest
        .strip_prefix(':')
        .or_else(|| rest.strip_prefix('='))
        .unwrap_or(rest)
        .trim_start();
    let num: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
        .collect();
    (!num.is_empty()).then_some(num)
}

/// `X: 12.0` / `X = 12.0` / `J1 = -30.001 deg` 的数值（标签按整词匹配）。
/// 非有限（`1e999` → Inf 等）一律当缺失，绝不返回 Inf/NaN。
fn label_f64(s: &str, label: &str) -> Option<f64> {
    let num = label_number_token(s, label)?;
    num.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// 扫描 xyzwpr / joints 共 12 个分量里是否有可解析但非有限的值（如 overflow→Inf）。
fn non_finite_field(s: &str) -> Option<(&'static str, String)> {
    const LABELS: [&str; 12] = [
        "X", "Y", "Z", "W", "P", "R", "J1", "J2", "J3", "J4", "J5", "J6",
    ];
    for k in LABELS {
        let Some(tok) = label_number_token(s, k) else {
            continue;
        };
        if let Ok(v) = tok.parse::<f64>()
            && !v.is_finite()
        {
            return Some((k, tok));
        }
    }
    None
}

fn xyz_of(s: &str) -> Option<[f64; 6]> {
    let mut out = [0.0; 6];
    for (i, k) in ["X", "Y", "Z", "W", "P", "R"].iter().enumerate() {
        // 直角表示必须六分量齐全，缺一个就当不是这种表示（不许用 0 补齐冒充）
        out[i] = label_f64(s, k)?;
    }
    Some(out)
}

fn joints_of(s: &str) -> Option<[f64; 6]> {
    let mut out = [0.0; 6];
    for (i, k) in ["J1", "J2", "J3", "J4", "J5", "J6"].iter().enumerate() {
        out[i] = label_f64(s, k)?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 控制器原样的多行直角块（形态取自 `docs/protocols.md` §10.6.13）。
    #[test]
    fn parses_a_raw_xyz_block() {
        let text = "PR[10]\n\
                    'PICK_MP01'   Group: 1   Config: N U T, 0, 0, 0\n\
                    X: 332.438   Y: 246.335   Z: 179.614\n\
                    W: 179.963   P: 0.242   R: 89.478\n";
        let t = parse_table_text(text).unwrap();
        let e = t.get(10).expect("PR[10] 必须在表里");
        assert_eq!(e.comment.as_deref(), Some("PICK_MP01"));
        assert_eq!(e.config.as_deref(), Some("N U T, 0, 0, 0"));
        assert_eq!(
            e.xyzwpr,
            Some([332.438, 246.335, 179.614, 179.963, 0.242, 89.478])
        );
        assert_eq!(e.joints, None);
        assert!(!e.uninitialized);
        assert!(e.is_usable());
    }

    /// `vars_watch` 那种把整块压成一行、用 `|` 分隔的形态也必须能读。
    #[test]
    fn parses_a_flattened_one_line_joint_block() {
        let text = "PR[1]\n\
                    'Home Position'  Group: 1 | J1 = 0.000 deg J2 = -30.001 deg \
                    J3 = 21.000 deg | J4 = -0.000 deg J5 = -55.000 deg J6 = 180.000 deg\n";
        let t = parse_table_text(text).unwrap();
        let e = t.get(1).unwrap();
        assert_eq!(e.comment.as_deref(), Some("Home Position"));
        assert_eq!(e.joints, Some([0.0, -30.001, 21.0, -0.0, -55.0, 180.0]));
        assert_eq!(e.xyzwpr, None);
    }

    /// 空读必须记成 uninitialized，**不许**变成零位姿。
    #[test]
    fn an_uninitialized_pr_is_not_a_zero_pose() {
        let text = "PR[10]\n  '' Uninitialized\n";
        let t = parse_table_text(text).unwrap();
        let e = t.get(10).unwrap();
        assert!(e.uninitialized);
        assert_eq!(e.xyzwpr, None, "空读不许落成 [0,0,0,0,0,0]");
        assert_eq!(e.joints, None);
        assert!(!e.is_usable(), "不可用的 PR 不许进可达性统计");
        assert_eq!(t.uninitialized_indexes(), vec![10]);
    }

    /// 既有值又带 UF/UT 时，两个号都要保下来（帧未应用要能说清）。
    #[test]
    fn keeps_uf_ut_when_present() {
        let text = "PR[3] 'P3' Group: 1 UF : 0, UT : 1 Config: 'N U T, 0, 0, 0' \
                    X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6";
        let t = parse_table_text(text).unwrap();
        let e = t.get(3).unwrap();
        assert_eq!((e.uf, e.ut), (0, 1));
        assert_eq!(e.config.as_deref(), Some("N U T, 0, 0, 0"));
    }

    /// 六分量缺一个 ⇒ 当成「不是直角表示」，不许用 0 补齐冒充。
    #[test]
    fn a_partial_xyz_block_is_rejected_not_zero_filled() {
        let text = "PR[5]\nGroup: 1\nX: 1  Y: 2  Z: 3\nW: 4  P: 5\n";
        let err = parse_table_text(text).unwrap_err();
        assert!(err.contains("PR[5]"), "{err}");
    }

    /// 不属于任何 PR 的裸内容要报错，不静默丢弃（否则「表读了一半」看不出来）。
    #[test]
    fn stray_content_without_a_pr_header_is_an_error() {
        let err = parse_table_text("Group: 1\nX: 1\n").unwrap_err();
        assert!(err.contains("PR[n]"), "{err}");
    }

    #[test]
    fn label_f64_rejects_overflow_but_keeps_finite_forms() {
        for bad in ["1e999", "-1e999", "1e309", "-1e309"] {
            let body = format!("X: {bad} Y: 0 Z: 0 W: 0 P: 0 R: 0");
            assert_eq!(label_f64(&body, "X"), None, "{bad} 不得成 f64");
        }
        assert_eq!(
            label_f64("X: -0.0", "X").map(f64::is_sign_negative),
            Some(true)
        );
        assert_eq!(label_f64("X = 1.5e2", "X"), Some(150.0));
        assert_eq!(label_f64("J1 = -30.001 deg", "J1"), Some(-30.001));
    }

    #[test]
    fn xyz_of_and_joints_of_reject_non_finite_or_missing_instead_of_zero_fill() {
        let bad_xyz = "X: 1 Y: 2e999 Z: 3 W: 4 P: 5 R: 6";
        assert_eq!(xyz_of(bad_xyz), None);
        let bad_j = "J1 = 0 J2 = 0 J3 = -1e999 J4 = 0 J5 = 0 J6 = 0";
        assert_eq!(joints_of(bad_j), None);
        assert_eq!(xyz_of("X: 1 Y: 2 Z: 3 W: 4 P: 5"), None);
        assert_eq!(joints_of("J1 = 0 J2 = 0 J3 = 0 J4 = 0 J5 = 0"), None);
    }

    #[test]
    fn parse_va_block_rejects_non_finite_with_pr_field_and_semantics() {
        let err = parse_va_block(10, "X: 1e999 Y: 0 Z: 0 W: 1e999 P: 0 R: 0").unwrap_err();
        assert!(err.contains("PR[10]"), "{err}");
        assert!(err.contains("非有限"), "{err}");
        assert!(err.contains("X"), "{err}");

        let err = parse_va_block(
            7,
            "Group: 1 | J1 = 1e309 deg J2 = 0 deg J3 = 0 deg J4 = 0 deg J5 = 0 deg J6 = 0 deg",
        )
        .unwrap_err();
        assert!(err.contains("PR[7]"), "{err}");
        assert!(err.contains("J1"), "{err}");
        assert!(err.contains("非有限"), "{err}");
    }

    #[test]
    fn duplicate_pr_in_table_is_rejected_not_last_wins() {
        let text = "PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                    PR[10]\nX: 9 Y: 8 Z: 7 W: 6 P: 5 R: 4\n";
        let err = parse_table_text(text).unwrap_err();
        assert!(err.contains("PR[10]"), "{err}");
        assert!(err.contains("重复"), "{err}");

        let ok = "PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                  PR[11]\nJ1 = 0 J2 = 0 J3 = 0 J4 = 0 J5 = 0 J6 = 0\n";
        let t = parse_table_text(ok).unwrap();
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn is_usable_rejects_manually_constructed_non_finite_entry() {
        let mut e = PrEntry::empty(1);
        e.xyzwpr = Some([f64::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(!e.is_usable());
        e.xyzwpr = Some([f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(!e.is_usable());
        e.xyzwpr = Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert!(e.is_usable());
    }
}
