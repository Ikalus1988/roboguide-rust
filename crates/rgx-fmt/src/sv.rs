//! `.sv` 系统变量容器解析（P1 / 格式层扩展）。
//!
//! 格式规格 = `docs/sv-format.md`（AOA_FE135 语料 kconvars 对拍勘定）：
//! 容器与 `.tp` 同构（FE EF 00 01 + LZSS，复用 [`crate::tp::decompress_lzss`]）；
//! schema 段（`0xFB` 类型记录 + 字段定义）+ 数据段（`0xFC` 记录，b 码表）。
//! 对拍 oracle = kconvars 文本输出（本模块附解析器做逐叶 crosscheck）。

use std::collections::BTreeMap;

use crate::tp::decompress_lzss;

/// 解析后的叶子值（数组/结构体已展平）。
#[derive(Debug, Clone, PartialEq)]
pub enum SvValue {
    Int(i32),
    Short(i16),
    Byte(u8),
    Real(f32),
    Bool(bool),
    Str(String),
    /// 未能识别的原始字节（hex 兜底）。
    Raw(String),
}

impl SvValue {
    /// kconvars 口径的 Uninitialized 哨兵归一。
    pub fn is_uninit(&self) -> bool {
        match self {
            SvValue::Int(v) => *v == i32::MAX,
            SvValue::Short(v) => *v == i16::MAX,
            SvValue::Real(v) => v.is_nan(),
            SvValue::Str(s) => s == "Uninitialized",
            _ => false,
        }
    }
}

/// schema 字段定义。
#[derive(Debug, Clone)]
pub struct SvField {
    pub name: String,
    /// 0x00 标量 / 0x1f STRING（c=maxlen）/ 0x20 数组 / 0x31 结构体数组。
    pub kind: u8,
    /// 元素类型号（0x10 INT / 0x11 REAL / 0x12 BOOL / 23 SHORT / 24 BYTE），
    /// STRING 时为 maxlen，结构体数组时为 typeid。
    pub elem: u8,
    /// 数组/结构体数组的元素个数（标量为 None）。
    pub count: Option<u16>,
}

/// schema 类型定义（结构体）。
#[derive(Debug, Clone)]
pub struct SvType {
    pub name: String,
    pub id: u8,
    pub fields: Vec<SvField>,
}

/// 解析后的 `.sv`：schema + 展平叶子。
#[derive(Debug, Clone)]
pub struct SvFile {
    pub types: Vec<SvType>,
    /// 展平叶子（键口径同 kconvars：`$REC[1].$FIELD`、单结构体 `$REC.$FIELD`）。
    pub leaves: BTreeMap<String, SvValue>,
    /// 数据段里成功解析的记录名。
    pub records: Vec<String>,
}

fn read_u16be(b: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}

fn read_i16be(b: &[u8], off: usize) -> i16 {
    i16::from_be_bytes([b[off], b[off + 1]])
}

fn read_i32be(b: &[u8], off: usize) -> i32 {
    i32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn read_f32be(b: &[u8], off: usize) -> f32 {
    f32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn cstr_at(buf: &[u8], off: usize) -> Option<(String, usize)> {
    let end = buf[off..].iter().position(|&b| b == 0)? + off;
    let s = String::from_utf8_lossy(&buf[off..end]).into_owned();
    Some((s, end + 1))
}

/// 元素类型号 → 标量宽度。
fn scalar_width(elem: u8) -> usize {
    match elem {
        23 => 2,
        24 => 1,
        _ => 4,
    }
}

fn decode_scalar(elem: u8, raw: &[u8]) -> SvValue {
    match elem {
        23 => SvValue::Short(read_i16be(raw, 0)),
        24 => SvValue::Byte(raw[0]),
        0x10 => SvValue::Int(read_i32be(raw, 0)),
        0x11 => SvValue::Real(read_f32be(raw, 0)),
        0x12 => SvValue::Bool(read_i32be(raw, 0) != 0),
        _ => SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

fn decode_elem_width(width: usize, elem: u8, raw: &[u8]) -> SvValue {
    match width {
        1 => SvValue::Byte(raw[0]),
        2 => SvValue::Short(read_i16be(raw, 0)),
        4 => decode_scalar(elem, raw),
        _ => SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

/// STRING 实体宽：`<maxlen:u8><len:u8><内容>`，总宽 2 + roundup(maxlen+1, 2)。
fn string_width(maxlen: u8) -> usize {
    2 + ((maxlen as usize + 2) & !1)
}

fn decode_string(buf: &[u8], p: usize, maxlen: u8) -> (SvValue, usize) {
    let width = string_width(maxlen);
    let clen = *buf.get(p + 1).unwrap_or(&0) as usize;
    let content_end = (p + width).min(buf.len());
    let content = &buf[(p + 2).min(content_end)..content_end];
    let v = if clen > maxlen as usize {
        SvValue::Str("Uninitialized".to_string())
    } else {
        let n = clen.min(content.len());
        SvValue::Str(String::from_utf8_lossy(&content[..n]).into_owned())
    };
    (v, p + width)
}

/// 一个实例体内按 schema 字段序解码；值塞进 `out`（键前缀 = `prefix`）。
fn parse_instance(
    buf: &[u8],
    mut p: usize,
    t: &SvType,
    types_by_id: &BTreeMap<u8, Vec<usize>>,
    types: &[SvType],
    prefix: &str,
    out: &mut BTreeMap<String, SvValue>,
) -> Option<usize> {
    for f in &t.fields {
        let key = format!("{prefix}.{}", f.name);
        match f.kind {
            0x1f => {
                let (v, np) = decode_string(buf, p, f.elem);
                out.insert(key, v);
                p = np;
            }
            0x31 => {
                // 嵌套结构体数组：<cnt:u16be><size:u16be> + cnt×实例
                if p + 4 > buf.len() {
                    return None;
                }
                let cnt = read_u16be(buf, p) as usize;
                let size = read_u16be(buf, p + 2) as usize;
                p += 4;
                if cnt > 4096 || size > 65535 {
                    return None;
                }
                let sub = pick_type(types_by_id, types, f.elem, f.name.trim_start_matches('$'))?;
                for i in 0..cnt {
                    let sub_prefix = format!("{key}[{}]", i + 1);
                    p = parse_instance(buf, p, sub, types_by_id, types, &sub_prefix, out)?;
                }
            }
            0x20 => {
                // 数组：<cnt:u16be><width:u16be> + cnt×width
                if p + 4 > buf.len() {
                    return None;
                }
                let cnt = read_u16be(buf, p) as usize;
                let width = read_u16be(buf, p + 2) as usize;
                p += 4;
                if cnt > 65535 || width == 0 || width > 64 {
                    return None;
                }
                for i in 0..cnt {
                    let end = p + width;
                    if end > buf.len() {
                        return None;
                    }
                    out.insert(
                        format!("{key}[{}]", i + 1),
                        decode_elem_width(width, f.elem, &buf[p..end]),
                    );
                    p = end;
                }
            }
            _ => {
                let width = scalar_width(f.elem);
                if p + width > buf.len() {
                    return None;
                }
                out.insert(key, decode_scalar(f.elem, &buf[p..p + width]));
                p += width;
            }
        }
    }
    Some(p)
}

/// typeid → 类型（同 id 多候选时按名字最接近记录名者优先）。
fn pick_type<'a>(
    types_by_id: &BTreeMap<u8, Vec<usize>>,
    types: &'a [SvType],
    id: u8,
    rec_stem: &str,
) -> Option<&'a SvType> {
    let cands = types_by_id.get(&id)?;
    if cands.len() == 1 {
        return Some(&types[cands[0]]);
    }
    let want = format!("{rec_stem}_T");
    for &i in cands {
        if types[i].name == want {
            return Some(&types[i]);
        }
    }
    for &i in cands {
        if types[i]
            .name
            .starts_with(&rec_stem[..rec_stem.len().min(6)])
        {
            return Some(&types[i]);
        }
    }
    Some(&types[cands[0]])
}

/// 解析 schema 段：`0xFB` 类型记录（0x11/0x12 头）+ nfields 个字段定义。
fn parse_schema(buf: &[u8]) -> Vec<SvType> {
    let mut types = Vec::new();
    let mut i = 0usize;
    while let Some(rel) = buf[i..].iter().position(|&b| b == 0xFB) {
        let fb = i + rel;
        let Some((name, nxt)) = cstr_at(buf, fb + 1) else {
            i = fb + 1;
            continue;
        };
        if !name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            || !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            || name.len() < 2
            || nxt >= buf.len()
            || (buf[nxt] != 0x11 && buf[nxt] != 0x12)
        {
            i = fb + 1;
            continue;
        }
        let id = buf[nxt + 1];
        let nfields = buf[nxt + 5] as usize;
        let mut p = nxt + 6;
        let mut fields = Vec::new();
        for _ in 0..nfields {
            // 跳过记录间杂散字节，字段名以 $ 开头
            while p < buf.len() && buf[p] != b'$' {
                p += 1;
            }
            let Some((fname, np)) = cstr_at(buf, p) else {
                break;
            };
            p = np;
            if p + 3 > buf.len() {
                break;
            }
            let kind = buf[p + 1];
            let elem = buf[p + 2];
            p += 3;
            let count = if kind == 0x31 || kind & 0x20 != 0 {
                if p + 2 > buf.len() {
                    break;
                }
                let c = read_u16be(buf, p);
                p += 2;
                Some(c)
            } else {
                None
            };
            fields.push(SvField {
                name: fname,
                kind,
                elem,
                count,
            });
        }
        types.push(SvType { name, id, fields });
        i = p;
    }
    types
}

fn is_record_name(name: &str) -> bool {
    let mut cs = name.chars();
    cs.next() == Some('$')
        && name.len() >= 2
        && cs.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '$')
}

impl SvFile {
    /// 解析 `.sv` 原始文件字节（FE EF 00 01 压缩的先解压）。
    pub fn parse(buf: &[u8]) -> Result<Self, String> {
        let body: Vec<u8> = if buf.len() >= 8 && buf[..4] == [0xfe, 0xef, 0x00, 0x01] {
            let declared = read_u32be_local(buf, 4) as usize;
            decompress_lzss(&buf[8..], declared)?
        } else {
            buf.to_vec()
        };
        Self::parse_body(&body)
    }

    /// 解析已解压的容器体。
    pub fn parse_body(body: &[u8]) -> Result<Self, String> {
        let types = parse_schema(body);
        let mut types_by_id: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for (i, t) in types.iter().enumerate() {
            types_by_id.entry(t.id).or_default().push(i);
        }
        let mut leaves = BTreeMap::new();
        let mut records = Vec::new();
        // 数据段记录：0xFC + 名字（自带 $ 前缀）
        let mut off = 0usize;
        while let Some(rel) = body[off..].iter().position(|&b| b == 0xFC) {
            let fc = off + rel;
            let Some((name, mut p)) = cstr_at(body, fc + 1) else {
                off = fc + 1;
                continue;
            };
            if !is_record_name(&name) {
                off = fc + 1;
                continue;
            }
            if p + 10 > body.len() {
                break;
            }
            let b = body[p];
            let c = body[p + 1];
            p += 2;
            p += 8; // sentinel 7FFFFFFF×2
            match b {
                // 结构体数组：5B 前缀 + cnt u16 + size u16 + cnt×实例
                0x31..=0x33 => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    let cnt = read_u16be(body, p) as usize;
                    let size = read_u16be(body, p + 2) as usize;
                    p += 4;
                    let stem = name.trim_start_matches('$');
                    let Some(t) = pick_type(&types_by_id, &types, c, stem) else {
                        off = fc + 1;
                        continue;
                    };
                    let base = p;
                    let mut ok = true;
                    for i in 0..cnt {
                        let prefix = format!("{name}[{}]", i + 1);
                        let start = if size > 0 { base + i * size } else { p };
                        match parse_instance(
                            body,
                            start,
                            t,
                            &types_by_id,
                            &types,
                            &prefix,
                            &mut leaves,
                        ) {
                            Some(np) => {
                                if size == 0 {
                                    p = np;
                                }
                            }
                            None => {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if size > 0 {
                        p = base + cnt * size;
                    }
                    if ok {
                        records.push(name.clone());
                        off = p.max(fc + 1);
                    } else {
                        off = fc + 1;
                    }
                }
                // 单结构体：5B 前缀 + 实例（键无下标）
                0x11..=0x13 => {
                    p += 5;
                    let stem = name.trim_start_matches('$');
                    let Some(t) = pick_type(&types_by_id, &types, c, stem) else {
                        off = fc + 1;
                        continue;
                    };
                    match parse_instance(body, p, t, &types_by_id, &types, &name, &mut leaves) {
                        Some(np) => {
                            records.push(name.clone());
                            off = np.max(fc + 1);
                        }
                        None => {
                            off = fc + 1;
                        }
                    }
                }
                // 标量数组：5B 前缀 + cnt u16 + width u16 + 元素
                0x20 => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    let cnt = read_u16be(body, p) as usize;
                    let width = read_u16be(body, p + 2) as usize;
                    p += 4;
                    if width == 0 || width > 8 {
                        off = fc + 1;
                        continue;
                    }
                    for i in 0..cnt {
                        let end = p + width;
                        if end > body.len() {
                            break;
                        }
                        leaves.insert(
                            format!("{name}[{}]", i + 1),
                            decode_elem_width(width, c, &body[p..end]),
                        );
                        p = end;
                    }
                    records.push(name.clone());
                    off = p.max(fc + 1);
                }
                // 字符串数组：5B 前缀 + cnt u16 + elsize u16 + cnt×字符串
                0x3f => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    let cnt = read_u16be(body, p) as usize;
                    let elsize = read_u16be(body, p + 2) as usize;
                    p += 4;
                    if elsize < 2 {
                        off = fc + 1;
                        continue;
                    }
                    for i in 0..cnt {
                        let q = p + i * elsize;
                        if q + 2 > body.len() {
                            break;
                        }
                        let clen = body[q + 1] as usize;
                        let content = &body[(q + 2).min(body.len())..(q + elsize).min(body.len())];
                        let v = if clen > 253 {
                            SvValue::Str("Uninitialized".to_string())
                        } else {
                            let n = clen.min(content.len());
                            SvValue::Str(String::from_utf8_lossy(&content[..n]).into_owned())
                        };
                        leaves.insert(format!("{name}[{}]", i + 1), v);
                    }
                    p += cnt * elsize;
                    records.push(name.clone());
                    off = p.max(fc + 1);
                }
                // 单字符串：5B 前缀 + <maxlen:u8><len:u8><内容>
                0x1f => {
                    p += 5;
                    let (v, np) = decode_string(body, p, c);
                    leaves.insert(name.clone(), v);
                    records.push(name.clone());
                    off = np.max(fc + 1);
                }
                // 标量：5B 前缀 + 4B 值
                0x00 => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    leaves.insert(name.clone(), decode_scalar(c, &body[p..p + 4]));
                    p += 4;
                    records.push(name.clone());
                    off = p.max(fc + 1);
                }
                _ => {
                    off = fc + 1;
                }
            }
        }
        Ok(SvFile {
            types,
            leaves,
            records,
        })
    }
}

fn read_u32be_local(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

// ---- kconvars 文本 oracle 解析 + 逐叶对拍 ----

/// 解析 kconvars 文本输出为原始叶子（值为文本原样，引号已剥）。
pub fn parse_kconvars_leaves(text: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("Field: ") {
            let mut it = rest.split_whitespace();
            let Some(key) = it.next() else { continue };
            let tail = &rest[key.len()..];
            if let Some(eq) = tail.find('=') {
                let v = tail[eq + 1..].trim().trim_matches('\'').to_string();
                out.insert(key.to_string(), v);
                cur = None;
            } else {
                cur = Some(key.to_string());
            }
        } else if t.starts_with("[*SYSTEM*]") {
            // 顶层声明：[*SYSTEM*]$KEY ... : TYPE [= value]
            let Some(key) = t.split_whitespace().next() else {
                continue;
            };
            let key = key.trim_start_matches("[*SYSTEM*]");
            if let Some(colon) = t.find(" : ") {
                let tail = &t[colon + 3..];
                if let Some(eq) = tail.find(" = ") {
                    let v = tail[eq + 3..].trim().trim_matches('\'').to_string();
                    if v.is_empty() {
                        cur = Some(key.to_string());
                    } else {
                        out.insert(key.to_string(), v);
                        cur = None;
                    }
                } else {
                    cur = Some(key.to_string());
                }
            }
        } else if let Some(rest) = t.strip_prefix('[') {
            // 数组元素：[n] = value / [n,m] = value
            if let Some(br) = rest.find(']') {
                let idx = &rest[..br];
                if idx.chars().all(|c| c.is_ascii_digit() || c == ',')
                    && !idx.is_empty()
                    && let Some(eq) = rest.find('=')
                    && let Some(cur_key) = &cur
                {
                    let v = rest[eq + 1..].trim().trim_matches('\'').to_string();
                    out.insert(format!("{cur_key}[{idx}]"), v);
                }
            }
        }
    }
    out
}

/// 叶子比较结果。
#[derive(Debug, Default)]
pub struct CrosscheckReport {
    pub oracle_leaves: usize,
    pub matched: usize,
    pub diffs: Vec<String>,
    pub missing: Vec<String>,
    /// oracle 有、但记录整体不在二进制（kconvars 打印未存储默认值的变量）。
    pub absent_records: Vec<String>,
}

impl CrosscheckReport {
    pub fn ok(&self) -> bool {
        self.diffs.is_empty() && self.missing.is_empty()
    }
}

fn norm_text(v: &str) -> String {
    v.trim().trim_matches('\'').to_string()
}

fn text_is_uninit(v: &str) -> bool {
    v == "Uninitialized"
}

/// 数值近似比较（相对 1e-4，与勘定原型口径一致）。
fn values_match(ours: &SvValue, oracle: &str) -> bool {
    let oracle = norm_text(oracle);
    if text_is_uninit(&oracle) {
        return ours.is_uninit();
    }
    match ours {
        SvValue::Str(s) => s == &oracle,
        SvValue::Bool(b) => {
            let want = if *b { "TRUE" } else { "FALSE" };
            want == oracle
        }
        SvValue::Raw(h) => h == &oracle,
        SvValue::Int(i) => num_eq(*i as f64, &oracle),
        SvValue::Short(s) => num_eq(*s as f64, &oracle),
        SvValue::Byte(b) => num_eq(*b as f64, &oracle),
        SvValue::Real(f) => {
            if f.is_nan() {
                return false;
            }
            num_eq(*f as f64, &oracle)
        }
    }
}

fn num_eq(ours: f64, oracle: &str) -> bool {
    match oracle.parse::<f64>() {
        Ok(o) => {
            if ours == o {
                true
            } else {
                (ours - o).abs() / o.abs().max(1e-9) < 1e-4
            }
        }
        Err(_) => false,
    }
}

/// 逐叶对拍 kconvars 文本（oracle 键驱动）。
pub fn crosscheck_kconvars(sv: &SvFile, kconvars_text: &str) -> CrosscheckReport {
    let oracle = parse_kconvars_leaves(kconvars_text);
    let mut rep = CrosscheckReport {
        oracle_leaves: oracle.len(),
        ..Default::default()
    };
    for (k, v) in &oracle {
        match sv.leaves.get(k) {
            None => {
                // 记录整体不在二进制 = kconvars 打印的未存储默认值，单列不判败
                let rec = k.split('.').next().unwrap_or(k);
                let rec = rec.split('[').next().unwrap_or(rec);
                if sv.records.iter().all(|r| r != rec) {
                    rep.absent_records.push(format!("{k} (oracle={v})"));
                } else {
                    rep.missing.push(format!("{k} (oracle={v})"));
                }
            }
            Some(ours) => {
                if values_match(ours, v) {
                    rep.matched += 1;
                } else {
                    rep.diffs.push(format!("{k}: ours={ours:?} oracle={v}"));
                }
            }
        }
    }
    rep
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 合成夹具：1 类型（INT 标量 + REAL[2] 数组）+ 1 结构体数组记录。
    fn synthetic_body() -> Vec<u8> {
        let mut b = Vec::new();
        // 类型记录 FB "TEST_T" 0x11 id=1 unk=0 unk16=0 nfields=2
        b.extend_from_slice(&[0xFB]);
        b.extend_from_slice(b"TEST_T\0");
        b.extend_from_slice(&[0x11, 0x01, 0x00, 0x00, 0x00, 0x02]);
        // 字段 $COUNT 标量 INT
        b.extend_from_slice(b"$COUNT\0");
        b.extend_from_slice(&[0x00, 0x00, 0x10]);
        // 字段 $VALS 数组 REAL count=2
        b.extend_from_slice(b"$VALS\0");
        b.extend_from_slice(&[0x00, 0x20, 0x11, 0x00, 0x02]);
        // 数据记录 FC "$TEST" b=0x31 c=1
        b.extend_from_slice(&[0xFC]);
        b.extend_from_slice(b"$TEST\0");
        b.extend_from_slice(&[0x31, 0x01]);
        b.extend_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
        // 5B 前缀 + cnt=1 + size=16 + 实例
        b.extend_from_slice(&[0x03, 0x03, 0x03, 0x01, 0x02]);
        b.extend_from_slice(&[0x00, 0x01, 0x00, 0x10]);
        // 实例：COUNT=42，VALS = [1.0, 2.0]
        b.extend_from_slice(&42i32.to_be_bytes());
        b.extend_from_slice(&[0x00, 0x02, 0x00, 0x04]);
        b.extend_from_slice(&1.0f32.to_be_bytes());
        b.extend_from_slice(&2.0f32.to_be_bytes());
        b
    }

    #[test]
    fn parses_synthetic_struct_array() {
        let sv = SvFile::parse_body(&synthetic_body()).unwrap();
        assert_eq!(sv.types.len(), 1);
        assert_eq!(sv.types[0].name, "TEST_T");
        assert_eq!(sv.records, vec!["$TEST".to_string()]);
        assert_eq!(sv.leaves["$TEST[1].$COUNT"], SvValue::Int(42));
        assert_eq!(sv.leaves["$TEST[1].$VALS[1]"], SvValue::Real(1.0));
        assert_eq!(sv.leaves["$TEST[1].$VALS[2]"], SvValue::Real(2.0));
    }

    #[test]
    fn string_width_odd_even_maxlen() {
        // maxlen=37 → 2+38=40；maxlen=100 → 2+102=104（KALM_MAX@217 锚点口径）
        assert_eq!(string_width(37), 40);
        assert_eq!(string_width(100), 104);
    }

    #[test]
    fn uninit_sentinels() {
        assert!(SvValue::Int(i32::MAX).is_uninit());
        assert!(SvValue::Short(i16::MAX).is_uninit());
        assert!(SvValue::Real(f32::from_bits(0x7fff_ffff)).is_uninit());
        assert!(SvValue::Str("Uninitialized".into()).is_uninit());
        assert!(!SvValue::Int(0).is_uninit());
    }

    #[test]
    fn crosscheck_against_kconvars_text() {
        let sv = SvFile::parse_body(&synthetic_body()).unwrap();
        let text = "\
[*SYSTEM*]$TEST  Storage: SHADOW  Access: RW  : ARRAY[1] OF TEST_T\n\
   Field: $TEST[1].$COUNT Access: RW: INTEGER = 42\n\
   Field: $TEST[1].$VALS  ARRAY[2] OF REAL\n\
    [1] = 1.000000e+00\n\
    [2] = 2.000000e+00\n";
        let rep = crosscheck_kconvars(&sv, text);
        assert!(rep.ok(), "{:?}", (rep.diffs, rep.missing));
        assert_eq!(rep.oracle_leaves, 3);
        assert_eq!(rep.matched, 3);
    }

    #[test]
    fn crosscheck_flags_missing_and_uninit() {
        // COUNT 存为 0x7FFFFFFF 哨兵
        let mut body = synthetic_body();
        let pos = body.len() - 16; // 实例起始 = 尾部 16B（COUNT 4 + VALS 头 4 + 2×REAL）
        body[pos..pos + 4].copy_from_slice(&i32::MAX.to_be_bytes());
        let sv = SvFile::parse_body(&body).unwrap();
        let text = "\
   Field: $TEST[1].$COUNT Access: RW: INTEGER = Uninitialized\n\
   Field: $TEST[1].$VALS[1] Access: RW: REAL = 9.000000e+00\n\
   Field: $TEST[1].$NOPE Access: RW: INTEGER = 1\n";
        let rep = crosscheck_kconvars(&sv, text);
        assert_eq!(rep.matched, 1); // COUNT 哨兵命中
        assert_eq!(rep.diffs.len(), 1); // VALS[1] 1.0≠9.0
        assert_eq!(rep.missing.len(), 1); // NOPE
    }

    #[test]
    fn parse_kconvars_handles_top_level_and_strings() {
        let text = "\
[*SYSTEM*]$ANGTOL  Storage: CMOS  Access: RW  : ARRAY[2] OF REAL\n\
  [1] = 1.000000e+01\n\
  [2] = 1.000000e+01\n\
[*SYSTEM*]$NAME  Storage: CMOS  Access: RW  : STRING[4] = 'ABCD'\n\
[*SYSTEM*]$SINGLE  Storage: SHADOW  Access: FP  : SINGLE_T = \n\
   Field: $SINGLE.$K Access: RW: INTEGER = 7\n";
        let leaves = parse_kconvars_leaves(text);
        assert_eq!(leaves["$ANGTOL[1]"], "1.000000e+01");
        assert_eq!(leaves["$NAME"], "ABCD");
        assert_eq!(leaves["$SINGLE.$K"], "7");
    }

    #[test]
    fn short_and_byte_scalars() {
        // 合成：单结构体含 SHORT 标量（2B）与 BYTE 标量（1B）
        let mut b = Vec::new();
        b.extend_from_slice(&[0xFB]);
        b.extend_from_slice(b"T2_T\0");
        b.extend_from_slice(&[0x11, 0x02, 0x00, 0x00, 0x00, 0x02]);
        b.extend_from_slice(b"$S\0");
        b.extend_from_slice(&[0x00, 0x00, 23]);
        b.extend_from_slice(b"$B\0");
        b.extend_from_slice(&[0x00, 0x00, 24]);
        b.extend_from_slice(&[0xFC]);
        b.extend_from_slice(b"$T2\0");
        b.extend_from_slice(&[0x11, 0x02]);
        b.extend_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
        b.extend_from_slice(&[0x05, 0x05, 0x03, 0x01, 0x02]); // 5B 前缀
        b.extend_from_slice(&(-3i16).to_be_bytes());
        b.push(7u8);
        let sv = SvFile::parse_body(&b).unwrap();
        assert_eq!(sv.leaves["$T2.$S"], SvValue::Short(-3));
        assert_eq!(sv.leaves["$T2.$B"], SvValue::Byte(7));
    }
}
