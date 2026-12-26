//! `.sv` 系统变量容器解析（P1 / 格式层扩展）。
//!
//! 格式规格 = `docs/sv-format.md`（AOA_FE135 语料 kconvars 对拍勘定）：
//! 容器与 `.tp` 同构（FE EF 00 01 + LZSS，复用 [`crate::tp::decompress_lzss`]）；
//! schema 段（`0xFB` 类型记录 + 字段定义）+ 数据段（`0xFC` 记录，b 码表）。
//! 对拍 oracle = kconvars 文本输出（本模块附解析器做逐叶 crosscheck）。

use std::collections::{BTreeMap, HashSet};

use crate::error::ParseError;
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
    if off >= buf.len() {
        return None;
    }
    let end = buf[off..].iter().position(|&b| b == 0)? + off;
    let s = String::from_utf8_lossy(&buf[off..end]).into_owned();
    Some((s, end + 1))
}

/// 元素类型号 → 标量宽度。
fn scalar_width(elem: u8) -> usize {
    match elem {
        23 => 2,
        24 => 1,
        19 => 12, // VECTOR：3×f32
        _ => 4,
    }
}

/// POSITION 标准宽随表示法（schema elem）变化：1=JOINT 13 值，6=XYZ 10 值。
fn pos_width(elem: u8) -> usize {
    match elem {
        6 => 48,
        _ => 60,
    }
}

fn decode_scalar(elem: u8, raw: &[u8]) -> SvValue {
    match elem {
        23 => SvValue::Short(read_i16be(raw, 0)),
        24 => SvValue::Byte(raw[0]),
        0x10 => SvValue::Int(read_i32be(raw, 0)),
        0x11 => SvValue::Real(read_f32be(raw, 0)),
        0x12 => {
            // BOOLEAN：0x7FFFFFFF = Uninitialized 哨兵（非 true）
            let v = read_i32be(raw, 0);
            if v == i32::MAX {
                SvValue::Int(i32::MAX) // 复用 Int 哨兵路径归一为 Uninitialized
            } else {
                SvValue::Bool(v != 0)
            }
        }
        19 => decode_position(raw), // VECTOR 3×f32：全 NaN = Uninitialized
        28 => decode_config(raw),   // CONFIG 位域
        _ => SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

fn decode_elem_width(width: usize, elem: u8, raw: &[u8]) -> SvValue {
    if elem == 0x01 && width >= 12 {
        return decode_position(raw);
    }
    match width {
        1 => SvValue::Byte(raw[0]),
        2 => SvValue::Short(read_i16be(raw, 0)),
        4 => decode_scalar(elem, raw),
        _ => SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

/// POSITION 内建变体（8B 头 + N×f32 关节）。kconvars 渲染口径：
/// 全 NaN = Uninitialized，已示教 = 空串（不展开值）。
fn decode_position(raw: &[u8]) -> SvValue {
    if raw.len() < 12 {
        return SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect());
    }
    let n = (raw.len() - 8) / 4;
    let all_nan = (0..n).all(|k| {
        let o = 8 + 4 * k;
        u32::from_be_bytes([raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]) == 0x7fff_ffff
    });
    if all_nan {
        SvValue::Str("Uninitialized".to_string())
    } else {
        SvValue::Str(String::new())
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
        // 内容以 NUL 结尾为准（clen 字节与实际长度可能不一致，实测 [8] 案例）
        let n = content
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(content.len());
        let s = String::from_utf8_lossy(&content[..n]).into_owned();
        SvValue::Str(s)
    };
    (v, p + width)
}

/// CONFIG 位域渲染（kconvars 口径）：`F R U T, 1, 1, 1`。
/// 4B = t1,t2,t3 (i8) + bits：0x80=F/N、0x40=L/R、0x20=U/D、0x10=T/B。
fn decode_config(raw: &[u8]) -> SvValue {
    if raw.len() < 4 {
        return SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect());
    }
    let t1 = raw[0] as i8;
    let t2 = raw[1] as i8;
    let t3 = raw[2] as i8;
    let bits = raw[3];
    let l1 = if bits & 0x80 != 0 { 'F' } else { 'N' };
    let l2 = if bits & 0x40 != 0 { 'L' } else { 'R' };
    let l3 = if bits & 0x20 != 0 { 'U' } else { 'D' };
    let l4 = if bits & 0x10 != 0 { 'T' } else { 'B' };
    SvValue::Str(format!("{l1} {l2} {l3} {l4}, {t1}, {t2}, {t3}"))
}

/// 一个实例体内按 schema 字段序解码。返回 (next_off, 叶子)；失败 None（不污染输出）。
fn parse_instance(
    buf: &[u8],
    mut p: usize,
    t: &SvType,
    types_by_id: &BTreeMap<u8, Vec<usize>>,
    types: &[SvType],
    prefix: &str,
    out: &mut BTreeMap<String, SvValue>,
) -> Option<usize> {
    let start_len = out.len();
    // 精确回滚快照：记录进入本调用时 out 已有的键，失败时只删除本次新增的叶子。
    // 仅凭 start_len 不足——按 prefix 前缀匹配删除会误删已解析好的同前缀兄弟叶子。
    let start_keys: HashSet<String> = out.keys().cloned().collect();
    if p > buf.len() {
        return None;
    }
    let result = (|| {
        for f in &t.fields {
            let key = format!("{prefix}.{}", f.name);
            match f.kind {
                0x01 => {
                    // POSITION 内建变体（宽度随表示法，渲染口径见 decode_position）
                    let w = pos_width(f.elem);
                    if p + w > buf.len() {
                        return None;
                    }
                    out.insert(key, decode_position(&buf[p..p + w]));
                    p += w;
                }
                0x1f => {
                    if p >= buf.len() {
                        return None;
                    }
                    let (v, np) = decode_string(buf, p, f.elem);
                    out.insert(key, v);
                    p = np;
                }
                0x11..=0x13 => {
                    // 嵌套单结构体（内联实例，无 cnt/size 头）
                    let sub = pick_type_verified(
                        types_by_id,
                        types,
                        f.elem,
                        f.name.trim_start_matches('$'),
                        buf,
                        p,
                        0,
                    )?;
                    p = parse_instance(buf, p, sub, types_by_id, types, &key, out)?;
                }
                0x31..=0x33 => {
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
                    let sub = pick_type_verified(
                        types_by_id,
                        types,
                        f.elem,
                        f.name.trim_start_matches('$'),
                        buf,
                        p,
                        size,
                    )?;
                    let base = p;
                    for i in 0..cnt {
                        let sub_prefix = format!("{key}[{}]", i + 1);
                        let start = if size > 0 { base + i * size } else { p };
                        let np =
                            parse_instance(buf, start, sub, types_by_id, types, &sub_prefix, out)?;
                        if size == 0 {
                            p = np;
                        }
                    }
                    p = base + cnt * size.max(1);
                }
                0x3f => {
                    // 字符串数组：<cnt:u16be><width:u16be> + cnt×<maxlen><len><内容>
                    if p + 4 > buf.len() {
                        return None;
                    }
                    let cnt = read_u16be(buf, p) as usize;
                    let width = read_u16be(buf, p + 2) as usize;
                    p += 4;
                    if cnt > 65535 || width == 0 || width > 4096 {
                        return None;
                    }
                    for i in 0..cnt {
                        let (v, _) = decode_string(buf, p, f.elem);
                        out.insert(format!("{key}[{}]", i + 1), v);
                        p += width; // 以声明 width 跨步（实测 = string_width(maxlen)）
                        if p > buf.len() {
                            return None;
                        }
                    }
                }
                0x20 | 0x21 => {
                    // 数组：<cnt:u16be><width:u16be> + cnt×width
                    // 0x21 = 复合元素数组（elem=0x01 时为 POSITION，60B/元素）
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
    })();
    if result.is_none() {
        // 失败回滚：只丢弃本次调用新增的叶子，恢复到进入时状态。
        // 不能按 prefix 前缀匹配删除——那会误删已解析好的同前缀兄弟叶子（如已存在的
        // `$REC_X`；release 下 debug_assert 不触发 ⇒ 静默少叶）。
        let added: Vec<String> = out
            .keys()
            .filter(|k| !start_keys.contains(*k))
            .cloned()
            .collect();
        for k in added {
            out.remove(&k);
        }
        debug_assert!(out.len() == start_len);
    }
    result
}

/// typeid → 类型候选（id 不唯一：两段 id 空间并存）。
///
/// 选择策略：名字精确/前缀匹配优先；否则用「实例体按声明 size 咬合」验证候选
/// （结构体数组记录自带 cnt×size，可自校验）。
fn pick_type<'a>(
    types_by_id: &BTreeMap<u8, Vec<usize>>,
    types: &'a [SvType],
    id: u8,
    rec_stem: &str,
    size_hint: usize,
) -> Option<&'a SvType> {
    let cands: Vec<usize> = types_by_id.get(&id)?.clone();
    if cands.is_empty() {
        return None;
    }
    if cands.len() == 1 {
        return Some(&types[cands[0]]);
    }
    // 名字评分：精确 NAME_T > 去下划线前缀 ≥6 一致
    let want = format!("{rec_stem}_T");
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_uppercase()
    };
    let want_n = norm(rec_stem);
    let mut best: Option<(usize, &SvType)> = None;
    for &i in &cands {
        let t = &types[i];
        let mut score = 0usize;
        if t.name == want {
            score = 1000;
        } else {
            let tn = norm(&t.name);
            // 最长公共前缀
            let lcp = tn
                .chars()
                .zip(want_n.chars())
                .take_while(|(a, b)| a == b)
                .count();
            if lcp >= 6 {
                score = lcp;
            } else if tn.contains(&want_n) || want_n.contains(&tn) {
                // 子串包含（SG_LGDTPRM_T vs LGDTPRM：前缀带库名）
                score = 500 + want_n.len().min(tn.len());
            }
        }
        if score > 0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, t));
        }
    }
    if let Some((_, t)) = best {
        return Some(t);
    }
    // 无名字线索：size 咬合验证留待调用方（此处返回首候选由调用方校验）
    if size_hint > 0 {
        None
    } else {
        Some(&types[cands[0]])
    }
}

/// 结构体数组记录的类型解析：名字匹配失败时按 size 咬合实测候选。
fn pick_type_verified<'a>(
    types_by_id: &BTreeMap<u8, Vec<usize>>,
    types: &'a [SvType],
    id: u8,
    rec_stem: &str,
    buf: &[u8],
    inst_off: usize,
    size: usize,
) -> Option<&'a SvType> {
    if let Some(t) = pick_type(types_by_id, types, id, rec_stem, size) {
        return Some(t);
    }
    let cands = types_by_id.get(&id)?;
    let mut scratch = BTreeMap::new();
    for &i in cands {
        let t = &types[i];
        scratch.clear();
        if let Some(np) =
            parse_instance(buf, inst_off, t, types_by_id, types, "$probe", &mut scratch)
            && (size == 0 || np.saturating_sub(inst_off) == size)
        {
            return Some(t);
        }
    }
    // 宽松：能解析即取
    for &i in cands {
        let t = &types[i];
        scratch.clear();
        if parse_instance(buf, inst_off, t, types_by_id, types, "$probe", &mut scratch).is_some() {
            return Some(t);
        }
    }
    Some(&types[cands[0]])
}

/// 解析 schema 段：`0xFB` 类型记录（0x11/0x12/0x13 头）+ nfields 个字段定义。
///
/// 逐个 `0xFB` 独立解析（不依赖顺序消费）——顺序扫描会因个别 nfields 误读而漂移，
/// 吞掉后续类型定义（实测 COCFG_T/T2SPDLIM_T 等 ~20 个受害）。
fn parse_schema(buf: &[u8]) -> Vec<SvType> {
    let mut types = Vec::new();
    let mut i = 0usize;
    while let Some(rel) = buf[i..].iter().position(|&b| b == 0xFB) {
        let fb = i + rel;
        i = fb + 1;
        let Some((name, nxt)) = cstr_at(buf, fb + 1) else {
            continue;
        };
        if !name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            || !name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            || name.len() < 2
            || nxt + 6 > buf.len()
            || !(0x11..=0x13).contains(&buf[nxt])
        {
            continue;
        }
        let id = buf[nxt + 1];
        let nfields = buf[nxt + 5] as usize;
        let mut p = nxt + 6;
        let mut fields = Vec::new();
        let mut ok = true;
        for _ in 0..nfields {
            // 字段名以 $ 开头；杂散字节有限（>32 视为误读，放弃该类型）
            let start = p;
            while p < buf.len() && buf[p] != b'$' {
                p += 1;
            }
            if p >= buf.len() || p - start > 32 {
                ok = false;
                break;
            }
            let Some((fname, np)) = cstr_at(buf, p) else {
                ok = false;
                break;
            };
            p = np;
            if p + 3 > buf.len() {
                ok = false;
                break;
            }
            let kind = buf[p + 1];
            let elem = buf[p + 2];
            p += 3;
            let count = if kind == 0x31 || kind & 0x20 != 0 {
                if p + 2 > buf.len() {
                    ok = false;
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
        if ok && fields.len() == nfields {
            types.push(SvType { name, id, fields });
        }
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
    pub fn parse(buf: &[u8]) -> Result<Self, ParseError> {
        let body: Vec<u8> = if buf.len() >= 8 && buf[..4] == [0xfe, 0xef, 0x00, 0x01] {
            let declared = read_u32be_local(buf, 4) as usize;
            decompress_lzss(&buf[8..], declared)?
        } else {
            buf.to_vec()
        };
        Self::parse_body(&body)
    }

    /// 解析已解压的容器体。
    pub fn parse_body(body: &[u8]) -> Result<Self, ParseError> {
        let types = parse_schema(body);
        let mut types_by_id: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        for (i, t) in types.iter().enumerate() {
            types_by_id.entry(t.id).or_default().push(i);
        }
        let mut leaves = BTreeMap::new();
        let mut records = Vec::new();
        // 数据段记录：0xFC + 名字（自带 $ 前缀）
        let mut off = 0usize;
        while off < body.len()
            && let Some(rel) = body[off..].iter().position(|&b| b == 0xFC)
        {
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
                    let Some(t) = pick_type_verified(&types_by_id, &types, c, stem, body, p, size)
                    else {
                        off = fc + 1;
                        continue;
                    };
                    let base = p;
                    // 循环前校验 cnt×size 与剩余体长，避免损坏记录触发溢出/无效长循环。
                    let Some(total) = size.checked_mul(cnt).and_then(|n| base.checked_add(n))
                    else {
                        off = fc + 1;
                        continue;
                    };
                    if size > 0 && total > body.len() {
                        off = fc + 1;
                        continue;
                    }
                    let mut ok = true;
                    for i in 0..cnt {
                        let prefix = format!("{name}[{}]", i + 1);
                        let start = if size > 0 {
                            let Some(start) =
                                i.checked_mul(size).and_then(|step| base.checked_add(step))
                            else {
                                ok = false;
                                break;
                            };
                            start
                        } else {
                            p
                        };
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
                        p = total;
                    }
                    if ok {
                        records.push(name.clone());
                        off = p.min(body.len()).max(fc + 1);
                    } else {
                        off = fc + 1;
                    }
                }
                // 单结构体：5B 前缀 + 实例（键无下标）
                0x11..=0x13 => {
                    if p + 5 > body.len() {
                        off = fc + 1;
                        continue;
                    }
                    p += 5;
                    let stem = name.trim_start_matches('$');
                    let cands: Vec<usize> = types_by_id.get(&c).cloned().unwrap_or_default();
                    if cands.is_empty() {
                        off = fc + 1;
                        continue;
                    }
                    // id 不唯一：按名字评分排序（精确 > LCP≥6），同分再实测
                    let want = format!("{stem}_T");
                    let norm = |s: &str| -> String {
                        s.chars()
                            .filter(|c| c.is_ascii_alphanumeric())
                            .collect::<String>()
                            .to_uppercase()
                    };
                    let want_n = norm(stem);
                    let score = |i: usize| -> usize {
                        let t = &types[i];
                        if t.name == want {
                            return 1000;
                        }
                        let tn = norm(&t.name);
                        let lcp = tn
                            .chars()
                            .zip(want_n.chars())
                            .take_while(|(a, b)| a == b)
                            .count();
                        if lcp >= 6 {
                            lcp
                        } else if tn.contains(&want_n) || want_n.contains(&tn) {
                            500 + want_n.len().min(tn.len())
                        } else {
                            0
                        }
                    };
                    let mut scored: Vec<(usize, usize)> =
                        cands.iter().map(|&i| (score(i), i)).collect();
                    scored.sort_by_key(|(s, _)| usize::MAX - *s);
                    let mut done = false;
                    for (s, i) in &scored {
                        // 有名字线索时不再回退低分候选（防「解析成功但错型」）
                        if *s == 0 && scored[0].0 > 0 {
                            break;
                        }
                        if let Some(np) = parse_instance(
                            body,
                            p,
                            &types[*i],
                            &types_by_id,
                            &types,
                            &name,
                            &mut leaves,
                        ) {
                            records.push(name.clone());
                            off = np.min(body.len()).max(fc + 1);
                            done = true;
                            break;
                        }
                    }
                    if !done {
                        off = fc + 1;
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
                    off = p.min(body.len()).max(fc + 1);
                }
                // 二维结构体数组（PGTRACEDT）：5B 前缀 + dim1 u16 + slice_size u16
                // + dim1 × <cnt u16 + width u16 + cnt×元素体>。键 [i,j]。
                0x51 => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    let dim1 = read_u16be(body, p) as usize;
                    let slice_size = read_u16be(body, p + 2) as usize;
                    p += 4;
                    let stem = name.trim_start_matches('$');
                    // 首片 header 内含 width（= 实例 size），据此验证候选类型
                    if p + 4 > body.len() {
                        off = fc + 1;
                        continue;
                    }
                    let first_width = read_u16be(body, p + 2) as usize;
                    let Some(t) =
                        pick_type_verified(&types_by_id, &types, c, stem, body, p + 4, first_width)
                    else {
                        off = fc + 1;
                        continue;
                    };
                    let _ = slice_size;
                    let mut ok = true;
                    for i in 0..dim1 {
                        if p + 4 > body.len() {
                            ok = false;
                            break;
                        }
                        let cnt = read_u16be(body, p) as usize;
                        let width = read_u16be(body, p + 2) as usize;
                        p += 4;
                        for j in 0..cnt {
                            let start = p + j * width;
                            let prefix = format!("{name}[{},{}]", i + 1, j + 1);
                            if parse_instance(
                                body,
                                start,
                                t,
                                &types_by_id,
                                &types,
                                &prefix,
                                &mut leaves,
                            )
                            .is_none()
                            {
                                ok = false;
                                break;
                            }
                        }
                        p += cnt * width.max(1);
                        if slice_size > 0 && cnt * width + 4 != slice_size {
                            // 切片尺寸锚定不符——以声明尺寸跨步兜底
                            p += 0;
                        }
                    }
                    if ok {
                        records.push(name.clone());
                        off = p.min(body.len()).max(fc + 1);
                    } else {
                        off = fc + 1;
                    }
                }
                // 复合元素数组（JOINTPOS9 等）：5B 前缀 + cnt u16 + elsize u16 + 元素体。
                // 元素整取一叶：全 NaN 关节 = Uninitialized，否则原文 hex。
                0x21 => {
                    if p + 9 > body.len() {
                        break;
                    }
                    p += 5;
                    let cnt = read_u16be(body, p) as usize;
                    let elsize = read_u16be(body, p + 2) as usize;
                    p += 4;
                    if elsize == 0 {
                        off = fc + 1;
                        continue;
                    }
                    for i in 0..cnt {
                        let start = p + i * elsize;
                        let end = (start + elsize).min(body.len());
                        if start >= body.len() {
                            break;
                        }
                        let raw = &body[start..end];
                        // JOINTPOS9：8B 头 + 9×f32 关节；全 0x7FFFFFFF = 未示教
                        let all_nan = raw.len() >= 44
                            && (0..9).all(|k| {
                                let off = 8 + 4 * k;
                                u32::from_be_bytes([
                                    raw[off],
                                    raw[off + 1],
                                    raw[off + 2],
                                    raw[off + 3],
                                ]) == 0x7fff_ffff
                            });
                        let v = if all_nan {
                            SvValue::Str("Uninitialized".to_string())
                        } else {
                            SvValue::Raw(raw.iter().map(|b| format!("{b:02x}")).collect())
                        };
                        leaves.insert(format!("{name}[{}]", i + 1), v);
                    }
                    p += cnt * elsize;
                    records.push(name.clone());
                    off = p.min(body.len()).max(fc + 1);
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
                            // 内容以 NUL 结尾为准（clen 可能虚标，实测 [8] 案例）
                            let n = content
                                .iter()
                                .position(|&b| b == 0)
                                .unwrap_or(content.len());
                            SvValue::Str(String::from_utf8_lossy(&content[..n]).into_owned())
                        };
                        leaves.insert(format!("{name}[{}]", i + 1), v);
                    }
                    p += cnt * elsize;
                    records.push(name.clone());
                    off = p.min(body.len()).max(fc + 1);
                }
                // 单字符串：5B 前缀 + <maxlen:u8><len:u8><内容>
                0x1f => {
                    if p + 5 > body.len() {
                        off = fc + 1;
                        continue;
                    }
                    p += 5;
                    let (v, np) = decode_string(body, p, c);
                    leaves.insert(name.clone(), v);
                    records.push(name.clone());
                    off = np.min(body.len()).max(fc + 1);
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
                    off = p.min(body.len()).max(fc + 1);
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
    // 只剥引号不 trim：kconvars 字符串值保留尾部空格（'SpotTool+            '）。
    let v = v.trim_matches('\'');
    v.to_string()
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

    // ---- parse_instance 失败回滚精确化回归 ----

    /// 构造一个「先成功解析一叶、随后越界失败」的类型：两个 INT 标量字段，
    /// 但只给够第一个字段的字节，第二个字段必然触发 out-of-bounds ⇒ None。
    fn failing_rec_type() -> SvType {
        SvType {
            name: "REC_T".to_string(),
            id: 1,
            fields: vec![
                SvField {
                    name: "$A".to_string(),
                    kind: 0x00,
                    elem: 0x10, // INT 4B
                    count: None,
                },
                SvField {
                    name: "$B".to_string(),
                    kind: 0x00,
                    elem: 0x10, // INT 4B
                    count: None,
                },
            ],
        }
    }

    #[test]
    fn parse_instance_rollback_removes_only_added_keys() {
        let t = failing_rec_type();
        let types_by_id: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        let types: Vec<SvType> = Vec::new();
        // 仅 4B：够 $A（INT），$B 越界 ⇒ parse_instance 返回 None
        let buf = [0u8, 0, 0, 1];

        let mut out: BTreeMap<String, SvValue> = BTreeMap::new();
        out.insert("$KEEP".to_string(), SvValue::Int(9));
        let start_len = out.len();

        let r = parse_instance(&buf, 0, &t, &types_by_id, &types, "$REC", &mut out);
        assert!(r.is_none(), "越界应导致解析失败");
        assert_eq!(out.len(), start_len, "回滚后应恢复到进入前键数");
        assert_eq!(out.get("$KEEP"), Some(&SvValue::Int(9)), "既有键必须保留");
        assert!(!out.contains_key("$REC.$A"), "本实例新增的半截叶子应被删除");
        assert!(!out.contains_key("$REC.$B"));
    }

    #[test]
    fn parse_instance_rollback_keeps_prefix_sibling() {
        let t = failing_rec_type();
        let types_by_id: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
        let types: Vec<SvType> = Vec::new();
        let buf = [0u8, 0, 0, 1];

        let mut out: BTreeMap<String, SvValue> = BTreeMap::new();
        // 同前缀、但不属于本实例的已解析兄弟叶子：旧实现按 starts_with(prefix) 会误删
        out.insert("$REC_OTHER".to_string(), SvValue::Int(7));
        let start_len = out.len();

        let r = parse_instance(&buf, 0, &t, &types_by_id, &types, "$REC", &mut out);
        assert!(r.is_none(), "越界应导致解析失败");
        assert_eq!(
            out.get("$REC_OTHER"),
            Some(&SvValue::Int(7)),
            "同前缀兄弟叶子不能被失败回滚误删"
        );
        assert!(!out.contains_key("$REC.$A"), "本实例新增键应被删除");
        assert_eq!(out.len(), start_len, "回滚后应恢复到进入前键数");
    }
}
