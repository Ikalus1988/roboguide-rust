//! `.tp` 二进制容器解析（G1.2 / M1 核心件）。
//!
//! 格式规格 = checker tpParser.js 的实测勘定（8 万+ 文件）：全文件显式大端、
//! LZSS 解压（FE EF 00 01）、`FF FF 01..04` 段式容器、76 字节属性区、
//! 位置体 44/52 双形态。本实现为独立 Rust 复刻，tpLs.js 只作对拍 oracle。

use std::fmt;

use crate::error::ParseError;

/// 空白/擦除残留（全 0xFF）：真实备份里存在，不是程序也不是解析失败。
pub fn is_blank_tp(buf: &[u8]) -> bool {
    buf.iter().all(|&b| b == 0xff)
}

/// LZSS 压缩的 .tp 判定（FE EF 00 01 开头）。
pub fn is_compressed_tp(buf: &[u8]) -> bool {
    buf.len() >= 8 && buf[..4] == [0xfe, 0xef, 0x00, 0x01]
}

fn read_u16be(b: &[u8], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}

fn read_u32be(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn read_f32be(b: &[u8], off: usize) -> f32 {
    f32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// LZSS 解压（FANUC .tp 容器流）：8 flag 一组，bit=1 字面量 / bit=0 回溯。
/// 匹配对 = 12bit 环形缓冲**绝对位置** + 4bit(长度-3)；窗口 4096、游标初值 4078、0 填充。
pub fn decompress_lzss(stream: &[u8], declared_size: usize) -> Result<Vec<u8>, ParseError> {
    if declared_size == 0 || declared_size > 64 * 1024 * 1024 {
        return Err(ParseError::Lzss {
            kind: "bad declared size",
            detail: format!(" {declared_size}"),
        });
    }
    const WIN: usize = 4096;
    let mut window = vec![0u8; WIN];
    let mut out = vec![0u8; declared_size];
    let mut r = 4078usize;
    let mut p = 0usize;
    let mut written = 0usize;
    let mut guard = 0usize;
    while written < declared_size {
        if p >= stream.len() {
            return Err(ParseError::Lzss {
                kind: "stream truncated",
                detail: format!(" (offset {p}, written {written}/{declared_size})"),
            });
        }
        let flags = stream[p];
        p += 1;
        for bit in 0..8 {
            if written >= declared_size {
                break;
            }
            guard += 1;
            if guard > declared_size * 4 {
                return Err(ParseError::Lzss {
                    kind: "runaway loop",
                    detail: format!(" (guard {guard})"),
                });
            }
            if flags & (1 << bit) != 0 {
                if p >= stream.len() {
                    return Err(ParseError::Lzss {
                        kind: "stream truncated",
                        detail: format!(" (offset {p}, written {written}/{declared_size})"),
                    });
                }
                let c = stream[p];
                p += 1;
                out[written] = c;
                written += 1;
                window[r] = c;
                r = (r + 1) & (WIN - 1);
            } else {
                if p + 2 > stream.len() {
                    return Err(ParseError::Lzss {
                        kind: "pair out of bounds",
                        detail: format!(" (offset {p}, stream len {})", stream.len()),
                    });
                }
                let pos = stream[p] as usize | (((stream[p + 1] & 0xf0) as usize) << 4);
                let len = (stream[p + 1] & 0x0f) as usize + 3;
                p += 2;
                for k in 0..len {
                    if written >= declared_size {
                        break;
                    }
                    let c = window[(pos + k) & (WIN - 1)];
                    out[written] = c;
                    written += 1;
                    window[r] = c;
                    r = (r + 1) & (WIN - 1);
                }
            }
        }
    }
    Ok(out)
}

/// 位置记录（44/52 字节体，字段口径同 tpLs renderPosition）。
#[derive(Debug, Clone, PartialEq)]
pub struct TpPosition {
    pub index: u32,
    pub uf: u32,
    pub ut: u32,
    /// `'N U T, 0, 0, 0'` 形态（turn1-3 + cfg 位域）。
    pub config: String,
    /// X Y Z W P R（f32BE）；关节表示短体（<44B）为 None。
    pub xyzwpr: Option<[f64; 6]>,
    /// GP2 形态的 J1（f32BE@48）。
    pub gp2_j1: Option<f64>,
    pub e1: Option<f64>,
    /// NUL 结尾注释（GBK 字节原样保留，比较时按有损区处理）。
    pub comment: Vec<u8>,
    /// 原始记录体字节（供字节往返第二验证 / 布局勘定）。
    pub raw_body: Vec<u8>,
}

/// 解析后的 `.tp` 容器。
#[derive(Debug, Clone, PartialEq)]
pub struct TpFile {
    pub revision: u8,
    pub program_type: u8,
    pub name: String,
    pub owner: String,
    pub comment: Vec<u8>,
    pub created: u32,
    pub modified: u32,
    pub instruction_count_attr: u16,
    pub instructions: Vec<Vec<u8>>,
    pub positions: Vec<TpPosition>,
}

impl fmt::Display for TpFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} rev={} type={} instr={} pos={}",
            self.name,
            self.revision,
            self.program_type,
            self.instructions.len(),
            self.positions.len()
        )
    }
}

fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn signed8(v: u8) -> i8 {
    v as i8
}

fn render_config(bits: u8, t1: i8, t2: i8, t3: i8) -> String {
    let arm = if bits & 0x80 != 0 { 'F' } else { 'N' };
    let elbow = if bits & 0x20 != 0 { 'U' } else { 'D' };
    let wrist = if bits & 0x10 != 0 { 'T' } else { 'B' };
    format!("{arm} {elbow} {wrist}, {t1}, {t2}, {t3}")
}

fn parse_pos_body(body: &[u8]) -> Option<TpPosition> {
    // 形态清单（真实语料勘定，18/18 .ls 孪生值对撞全中）：
    // - 2 字节：未示教占位槽（仅索引）
    // - 40 字节：XYZ-WPR@12..36 + config@36..40，无 E1 槽、无注释区
    //   （tpLs 渲染「关节表示，len=40，未展开」= oracle 天花板，实为 XYZ-WPR 形态）
    // - 44 字节：40 字节 + E1@40..44 + 注释@44
    // - ≥52（body[2]==0x03）：GP2/扩展形态，GP2 J1@48..52，注释@52
    if body.len() < 2 {
        return None;
    }
    let index = read_u16be(body, 0) as u32;
    let uf = body.get(8).copied().unwrap_or(0) as u32;
    let ut = body.get(9).copied().unwrap_or(0) as u32;
    let has_gp2 = body.len() >= 52 && body[2] == 0x03;
    if body.len() < 40 {
        // 未示教占位槽/未知短体：字段按缺省，注释位置未勘定保守留空
        let cfg = render_config(
            body.get(39).copied().unwrap_or(0),
            body.get(36).copied().map(signed8).unwrap_or(0),
            body.get(37).copied().map(signed8).unwrap_or(0),
            body.get(38).copied().map(signed8).unwrap_or(0),
        );
        return Some(TpPosition {
            index,
            uf,
            ut,
            config: cfg,
            xyzwpr: None,
            gp2_j1: None,
            e1: None,
            comment: Vec::new(),
            raw_body: body.to_vec(),
        });
    }
    let xyz = [
        read_f32be(body, 12) as f64,
        read_f32be(body, 16) as f64,
        read_f32be(body, 20) as f64,
        read_f32be(body, 24) as f64,
        read_f32be(body, 28) as f64,
        read_f32be(body, 32) as f64,
    ];
    let cfg = render_config(
        body[39],
        signed8(body[36]),
        signed8(body[37]),
        signed8(body[38]),
    );
    let e1 = if has_gp2 || body.len() < 44 {
        None
    } else {
        let v = read_f32be(body, 40) as f64;
        if v.abs() > 1e-6 { Some(v) } else { None }
    };
    let j1 = if has_gp2 {
        Some(read_f32be(body, 48) as f64)
    } else {
        None
    };
    let comment_off = if has_gp2 { 52 } else { 44 };
    let comment: Vec<u8> = if body.len() > comment_off {
        let raw = &body[comment_off..];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        raw[..end].to_vec()
    } else {
        Vec::new()
    };
    Some(TpPosition {
        index,
        uf,
        ut,
        config: cfg,
        xyzwpr: Some(xyz),
        gp2_j1: j1,
        e1,
        comment,
        raw_body: body.to_vec(),
    })
}

impl TpFile {
    /// 解析 `.tp` 原始文件字节（压缩的先解压）。
    pub fn parse(buf: &[u8]) -> Result<Self, ParseError> {
        if is_blank_tp(buf) {
            return Err(ParseError::BlankTp);
        }
        let container: Vec<u8> = if is_compressed_tp(buf) {
            let declared = read_u32be(buf, 4) as usize;
            decompress_lzss(&buf[8..], declared)?
        } else {
            buf.to_vec()
        };
        let b = &container[..];
        if b.len() < 44 {
            return Err(ParseError::Truncated {
                what: "tp container",
                offset: 0,
                len: b.len(),
                need: 44,
            });
        }
        if b[0] != 0x00 || b[1] != 0x00 {
            return Err(ParseError::BadMarker {
                what: "tp magic mismatch",
                offset: 0,
                got: format!("{:02x}{:02x}", b[0], b[1]),
            });
        }
        let revision = b[2];
        let program_type = b[3];
        let name_area = if revision == 1 { 14 } else { 38 };
        let name = cstr(&b[4..4 + name_area]);
        let mut pos = 4 + name_area;
        // 段1：属性区（5B 头 = FF FF 01 + u16 长度）。头本身也要在文件内——
        // rev≠1 短容器曾在此越界读（W2 回归 tp_short_rev2）。
        if pos + 5 > b.len() {
            return Err(ParseError::Truncated {
                what: "segment 1 header",
                offset: pos,
                len: b.len().saturating_sub(pos),
                need: 5,
            });
        }
        if read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x01 {
            return Err(ParseError::BadMarker {
                what: "segment 1 marker missing",
                offset: pos,
                got: format!("{:02x}{:02x}{:02x}", b[pos], b[pos + 1], b[pos + 2]),
            });
        }
        let seg1_len = read_u16be(b, pos + 3) as usize;
        let attr_start = pos + 5;
        // 段长是输入可控的：声明长度越过 EOF 即报错（带偏移/声明/实有三元），
        // 不许钳到文件尾后继续拿越界 pos 往下读（W2 回归 tp_seg1_len_overflow）。
        if attr_start + seg1_len > b.len() {
            return Err(ParseError::DeclaredPastEof {
                what: "segment 1 length",
                offset: attr_start,
                declared: seg1_len,
                have: b.len() - attr_start,
            });
        }
        let attr = &b[attr_start..attr_start + seg1_len];
        if attr.len() < 52 {
            return Err(ParseError::Truncated {
                what: "attr area",
                offset: attr_start,
                len: attr.len(),
                need: 52,
            });
        }
        let owner = cstr(&attr[0..10]);
        let comment = attr[10..26]
            .iter()
            .position(|&x| x == 0)
            .map(|e| attr[10..10 + e].to_vec())
            .unwrap_or_else(|| attr[10..26].to_vec());
        let created = read_u32be(attr, 32);
        let modified = read_u32be(attr, 36);
        let instruction_count_attr = read_u16be(attr, 46);
        pos = attr_start + seg1_len;
        // 段2：指令区（条数 = 属性区偏移 46）。头 3B 同样要有界
        //（W2 回归 tp_seg2_truncated：pos 恰在 EOF 上时旧代码越界读）。
        if pos + 3 > b.len() {
            return Err(ParseError::Truncated {
                what: "segment 2 header",
                offset: pos,
                len: b.len().saturating_sub(pos),
                need: 3,
            });
        }
        if read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x02 {
            return Err(ParseError::BadMarker {
                what: "segment 2 marker missing",
                offset: pos,
                got: format!("{:02x}{:02x}{:02x}", b[pos], b[pos + 1], b[pos + 2]),
            });
        }
        pos += 3;
        let mut instructions = Vec::new();
        for _ in 0..instruction_count_attr {
            if pos + 2 > b.len() {
                return Err(ParseError::Truncated {
                    what: "instruction header",
                    offset: pos,
                    len: b.len().saturating_sub(pos),
                    need: 2,
                });
            }
            let len = read_u16be(b, pos) as usize;
            pos += 2;
            if pos + len > b.len() {
                return Err(ParseError::DeclaredPastEof {
                    what: "instruction body",
                    offset: pos,
                    declared: len,
                    have: b.len() - pos,
                });
            }
            instructions.push(b[pos..pos + len].to_vec());
            pos += len;
        }
        // 段3：位置区（跳过 ff ff 03 标记，循环到下一段标记为止）
        if pos + 3 > b.len() {
            return Err(ParseError::Truncated {
                what: "segment 3 header",
                offset: pos,
                len: b.len().saturating_sub(pos),
                need: 3,
            });
        }
        if read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x03 {
            return Err(ParseError::BadMarker {
                what: "segment 3 marker missing",
                offset: pos,
                got: format!("{:02x}{:02x}{:02x}", b[pos], b[pos + 1], b[pos + 2]),
            });
        }
        pos += 3;
        let mut positions = Vec::new();
        while pos + 2 <= b.len() && read_u16be(b, pos) != 0xffff {
            let len = read_u16be(b, pos) as usize;
            pos += 2;
            if pos + len > b.len() {
                return Err(ParseError::DeclaredPastEof {
                    what: "position body",
                    offset: pos,
                    declared: len,
                    have: b.len() - pos,
                });
            }
            if let Some(p) = parse_pos_body(&b[pos..pos + len]) {
                positions.push(p);
            }
            pos += len;
        }
        Ok(TpFile {
            revision,
            program_type,
            name,
            owner,
            comment,
            created,
            modified,
            instruction_count_attr,
            instructions,
            positions,
        })
    }
}

impl TpPosition {
    /// 转换为 ls 侧位置记录以复用共用对拍口径（GP2 的 J1 不入 joints，避免假对）。
    pub fn to_ls_record(&self) -> crate::ls::PosRecord {
        crate::ls::PosRecord {
            raw: String::new(),
            index: self.index,
            comment: if self.comment.is_empty() {
                None
            } else {
                Some(String::from_utf8_lossy(&self.comment).into_owned())
            },
            uf: self.uf,
            ut: self.ut,
            config: self.config.clone(),
            xyzwpr: self.xyzwpr,
            joints: None,
            e1: self.e1,
        }
    }
}

/// `render_config` 的逆变换：`'F D T, -59, 28, 63'` → (bits, t1, t2, t3)。
/// 只建模 0x80/0x20/0x10 三位（F/N、U/D、T/B）；其余位未勘定不参与验证。
fn encode_config(s: &str) -> Option<(u8, i8, i8, i8)> {
    let (head, tail) = s.split_once(',')?;
    let mut toks = head.split_whitespace();
    let arm = toks.next()?;
    let elbow = toks.next()?;
    let wrist = toks.next()?;
    let mut ts = tail.split(',');
    let t1: i8 = ts.next()?.trim().parse().ok()?;
    let t2: i8 = ts.next()?.trim().parse().ok()?;
    let t3: i8 = ts.next()?.trim().parse().ok()?;
    let mut bits = 0u8;
    if arm == "F" {
        bits |= 0x80;
    }
    if elbow == "U" {
        bits |= 0x20;
    }
    if wrist == "T" {
        bits |= 0x10;
    }
    Some((bits, t1, t2, t3))
}

fn cmp_region(out: &mut Vec<String>, b: &[u8], off: usize, enc: &[u8], label: &str) {
    if b.len() < off + enc.len() {
        out.push(format!("{label}: raw too short (len={})", b.len()));
    } else if b[off..off + enc.len()] != *enc {
        out.push(format!(
            "{label}: raw {:02x?} vs enc {:02x?}",
            &b[off..off + enc.len()],
            enc
        ));
    }
}

impl TpPosition {
    /// 字节往返第二验证（oracle 不可判区的独立验证通道）：把已建模字段
    /// 重新编码后与原始体字节逐段对撞，空清单 = 通过。覆盖索引/UF/UT/
    /// XYZ-WPR/config(掩码位)/E1/GP2 J1/注释；未建模字节（2..8、10..12、
    /// GP2 形态 40..48、config 低位）不参与。config 只比对 0xB0 掩码位。
    pub fn verify_bytes(&self) -> Vec<String> {
        let mut out = Vec::new();
        let b = &self.raw_body;
        cmp_region(&mut out, b, 0, &(self.index as u16).to_be_bytes(), "index");
        if b.len() > 8 {
            cmp_region(&mut out, b, 8, &[self.uf as u8], "uf");
        }
        if b.len() > 9 {
            cmp_region(&mut out, b, 9, &[self.ut as u8], "ut");
        }
        if let Some(xyz) = self.xyzwpr {
            let mut enc = Vec::with_capacity(24);
            for v in xyz {
                enc.extend_from_slice(&(v as f32).to_be_bytes());
            }
            cmp_region(&mut out, b, 12, &enc, "xyzwpr");
        }
        if b.len() >= 40 {
            match encode_config(&self.config) {
                Some((bits, t1, t2, t3)) => {
                    cmp_region(
                        &mut out,
                        b,
                        36,
                        &[t1 as u8, t2 as u8, t3 as u8],
                        "config t1-t3",
                    );
                    if b[39] & 0xB0 != bits {
                        out.push(format!(
                            "config bits: raw 0x{:02x} mask 0xB0 vs enc 0x{bits:02x}",
                            b[39]
                        ));
                    }
                }
                None => out.push(format!("config unparseable {:?}", self.config)),
            }
        }
        let has_gp2 = b.len() >= 52 && b[2] == 0x03;
        if !has_gp2 && b.len() >= 44 {
            match self.e1 {
                Some(v) => cmp_region(&mut out, b, 40, &(v as f32).to_be_bytes(), "e1"),
                None => {
                    // e1=None 的判定条件是 |raw| ≤ 1e-6（含恰好 0）
                    let raw = read_f32be(b, 40) as f64;
                    if raw.abs() > 1e-6 {
                        out.push(format!("e1 none but raw {raw}"));
                    }
                }
            }
        }
        if let Some(j1) = self.gp2_j1 {
            cmp_region(&mut out, b, 48, &(j1 as f32).to_be_bytes(), "gp2_j1");
        }
        let comment_off = if has_gp2 { 52 } else { 44 };
        if !self.comment.is_empty() {
            cmp_region(&mut out, b, comment_off, &self.comment, "comment");
            let end = comment_off + self.comment.len();
            if end < b.len() && b[end] != 0 {
                out.push(format!("comment not NUL-terminated at {end}"));
            }
        }
        out
    }
}

impl TpFile {
    /// G1.2 对拍：tp 直解 vs oracle（tpLs）LS 渲染解析结果。
    /// 名字（忽略大小写）/指令数/位置字段三线对账，返回不匹配清单。
    pub fn crosscheck_vs_ls(&self, ls: &crate::ls::LsFile) -> Vec<String> {
        let mut out = Vec::new();
        if !self.name.eq_ignore_ascii_case(&ls.program_name) {
            out.push(format!(
                "mismatch name {:?} vs {:?}",
                self.name, ls.program_name
            ));
        }
        if self.instructions.len() != ls.statements.len() {
            out.push(format!(
                "mismatch instruction count {} vs {}",
                self.instructions.len(),
                ls.statements.len()
            ));
        }
        let recs: Vec<crate::ls::PosRecord> = self
            .positions
            .iter()
            .map(TpPosition::to_ls_record)
            .collect();
        out.extend(crate::ls::crosscheck_positions(&recs, &ls.positions));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f32b(v: f32) -> [u8; 4] {
        v.to_be_bytes()
    }

    fn synth_pos_body(index: u16, uf: u8, ut: u8) -> Vec<u8> {
        let mut b = vec![0u8; 44];
        b[0..2].copy_from_slice(&index.to_be_bytes());
        b[2] = 0x01;
        b[3] = 0x00;
        b[8] = uf;
        b[9] = ut;
        let vals: [(f32, usize); 6] = [
            (465.0, 12),
            (0.0, 16),
            (365.0, 20),
            (180.0, 24),
            (-90.0, 28),
            (0.0, 32),
        ];
        for (v, off) in vals {
            b[off..off + 4].copy_from_slice(&f32b(v));
        }
        b[39] = 0x30; // bit5=U, bit4=T => N U T, 0, 0, 0 (tpLs renderConfig semantics)
        b
    }

    fn synth_container() -> Vec<u8> {
        let mut b = vec![0x00, 0x00, 0x06, 0x00];
        let mut name = vec![0u8; 38];
        name[..8].copy_from_slice(b"TESTPROG");
        b.extend_from_slice(&name);
        // 段1：属性区
        b.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 76]);
        let mut attr = vec![0u8; 76];
        attr[..8].copy_from_slice(b"MNEDITOR");
        attr[10..15].copy_from_slice(b"hello");
        attr[32..36].copy_from_slice(&1_700_000_000u32.to_be_bytes());
        attr[36..40].copy_from_slice(&1_700_000_100u32.to_be_bytes());
        attr[46..48].copy_from_slice(&2u16.to_be_bytes());
        b.extend_from_slice(&attr);
        // 段2：2 条指令
        b.extend_from_slice(&[0xff, 0xff, 0x02]);
        b.extend_from_slice(&3u16.to_be_bytes());
        b.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
        b.extend_from_slice(&2u16.to_be_bytes());
        b.extend_from_slice(&[0xdd, 0xee]);
        // 段3：1 个位置
        b.extend_from_slice(&[0xff, 0xff, 0x03]);
        let pb = synth_pos_body(1, 0, 1);
        b.extend_from_slice(&(pb.len() as u16).to_be_bytes());
        b.extend_from_slice(&pb);
        // 段4 + 结束
        b.extend_from_slice(&[0xff, 0xff, 0x04, 0x00, 0x00, 0xff, 0xff]);
        b
    }

    #[test]
    fn lzss_literals_and_backref() {
        // 字面量 a b c + 回溯(pos=4078,len=3) => "abcabc"
        let stream = [0x07, b'a', b'b', b'c', 0xee, 0xf0];
        let out = decompress_lzss(&stream, 6).unwrap();
        assert_eq!(&out, b"abcabc");
    }

    #[test]
    fn parses_synth_container() {
        let f = TpFile::parse(&synth_container()).unwrap();
        assert_eq!(f.name, "TESTPROG");
        assert_eq!(f.owner, "MNEDITOR");
        assert_eq!(f.comment, b"hello");
        assert_eq!(f.created, 1_700_000_000);
        assert_eq!(f.modified, 1_700_000_100);
        assert_eq!(f.instruction_count_attr, 2);
        assert_eq!(f.instructions.len(), 2);
        assert_eq!(f.positions.len(), 1);
        let p = &f.positions[0];
        assert_eq!(p.index, 1);
        assert_eq!(p.uf, 0);
        assert_eq!(p.ut, 1);
        assert_eq!(p.config, "N U T, 0, 0, 0");
        assert_eq!(p.xyzwpr.unwrap(), [465.0, 0.0, 365.0, 180.0, -90.0, 0.0]);
    }

    #[test]
    fn parses_40byte_no_e1_form() {
        // 40 字节形态（无 E1 槽）：XYZ-WPR@12 + config@36，与 44 字节同偏移。
        let mut b = vec![0u8; 40];
        b[0..2].copy_from_slice(&7u16.to_be_bytes());
        b[2] = 0x01;
        b[8] = 2;
        b[9] = 3;
        let vals: [(f32, usize); 6] = [
            (1127.1, 12),
            (1262.296, 16),
            (-733.961, 20),
            (-178.578, 24),
            (-0.272, 28),
            (4.294, 32),
        ];
        for (v, off) in vals {
            b[off..off + 4].copy_from_slice(&f32b(v));
        }
        b[36] = 0xc5; // t1 = -59
        b[37] = 0x1c; // t2 = 28
        b[38] = 0x3f; // t3 = 63
        b[39] = 0xd9; // 0x80|0x10 → F T（0x20 位空 → D）
        let p = parse_pos_body(&b).unwrap();
        assert_eq!(p.index, 7);
        assert_eq!(p.uf, 2);
        assert_eq!(p.ut, 3);
        assert_eq!(p.config, "F D T, -59, 28, 63");
        let xyz = p.xyzwpr.unwrap();
        for (i, v) in [1127.1, 1262.296, -733.961, -178.578, -0.272, 4.294]
            .iter()
            .enumerate()
        {
            assert!((xyz[i] - v).abs() < 0.01, "xyz[{i}] {} vs {v}", xyz[i]);
        }
        assert_eq!(p.e1, None);
        assert_eq!(p.gp2_j1, None);
        assert!(p.comment.is_empty());
        assert!(p.verify_bytes().is_empty(), "{:?}", p.verify_bytes());
    }

    #[test]
    fn verify_bytes_catches_tamper_and_roundtrips_all_forms() {
        // 44 字节形态正反例（E1 槽在体 40..44，注释区从 44 起）
        let mut body = synth_pos_body(1, 0, 1);
        body[40..44].copy_from_slice(&f32b(25.5)); // E1
        body.extend_from_slice(b"note\0");
        let p = parse_pos_body(&body).unwrap();
        assert_eq!(p.e1, Some(25.5));
        assert_eq!(p.comment, b"note");
        assert!(p.verify_bytes().is_empty(), "{:?}", p.verify_bytes());
        // 解析后篡原始体字节 → 必被抓住（验证的是 parse/encode 对布局的忠实度）
        let mut pb = parse_pos_body(&body).unwrap();
        pb.raw_body[12] ^= 0xff;
        assert!(!pb.verify_bytes().is_empty());
        let mut pb2 = parse_pos_body(&body).unwrap();
        pb2.raw_body[37] ^= 0xff;
        assert!(!pb2.verify_bytes().is_empty());

        // GP2/扩展形态（52 + 注释）
        let mut gp2 = vec![0u8; 52];
        gp2[0..2].copy_from_slice(&3u16.to_be_bytes());
        gp2[2] = 0x03;
        gp2[8] = 1;
        gp2[9] = 1;
        for (v, off) in [(2.5f32, 12usize), (0.0, 16), (0.9, 20)] {
            gp2[off..off + 4].copy_from_slice(&f32b(v));
        }
        gp2[39] = 0x30;
        gp2[48..52].copy_from_slice(&f32b(139.723));
        gp2.extend_from_slice(b"TipChange\0");
        let p = parse_pos_body(&gp2).unwrap();
        assert!((p.gp2_j1.unwrap() - 139.723).abs() < 1e-3);
        assert_eq!(p.comment, b"TipChange");
        assert!(p.verify_bytes().is_empty(), "{:?}", p.verify_bytes());
    }

    #[test]
    fn rejects_blank_and_short() {
        assert!(TpFile::parse(&[0xff; 64]).is_err());
        assert!(TpFile::parse(&[0x00, 0x00, 0x06]).is_err());
    }
}
