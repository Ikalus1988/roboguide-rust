//! `.tp` 二进制容器解析（G1.2 / M1 核心件）。
//!
//! 格式规格 = checker tpParser.js 的实测勘定（8 万+ 文件）：全文件显式大端、
//! LZSS 解压（FE EF 00 01）、`FF FF 01..04` 段式容器、76 字节属性区、
//! 位置体 44/52 双形态。本实现为独立 Rust 复刻，tpLs.js 只作对拍 oracle。

use std::fmt;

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
pub fn decompress_lzss(stream: &[u8], declared_size: usize) -> Result<Vec<u8>, String> {
    if declared_size == 0 || declared_size > 64 * 1024 * 1024 {
        return Err(format!("lzss: bad declared size {declared_size}"));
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
            return Err("lzss: stream truncated".to_string());
        }
        let flags = stream[p];
        p += 1;
        for bit in 0..8 {
            if written >= declared_size {
                break;
            }
            guard += 1;
            if guard > declared_size * 4 {
                return Err("lzss: runaway loop".to_string());
            }
            if flags & (1 << bit) != 0 {
                if p >= stream.len() {
                    return Err("lzss: stream truncated".to_string());
                }
                let c = stream[p];
                p += 1;
                out[written] = c;
                written += 1;
                window[r] = c;
                r = (r + 1) & (WIN - 1);
            } else {
                if p + 2 > stream.len() {
                    return Err("lzss: pair out of bounds".to_string());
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
    // 最小体 = 2 字节索引（未示教占位槽 P[n]，真实语料实测）；字段按缺省
    if body.len() < 2 {
        return None;
    }
    let index = read_u16be(body, 0) as u32;
    let uf = body.get(8).copied().unwrap_or(0) as u32;
    let ut = body.get(9).copied().unwrap_or(0) as u32;
    let has_gp2 = body.len() >= 52 && body[2] == 0x03;
    let (xyzwpr, gp2_j1, e1) = if body.len() < 44 {
        (None, None, None) // 关节表示短体
    } else {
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
        let e1 = if has_gp2 {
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
        return Some(TpPosition {
            index,
            uf,
            ut,
            config: cfg,
            xyzwpr: Some(xyz),
            gp2_j1: j1,
            e1,
            comment,
        });
    };
    let cfg = render_config(
        body.get(39).copied().unwrap_or(0),
        body.get(36).copied().map(signed8).unwrap_or(0),
        body.get(37).copied().map(signed8).unwrap_or(0),
        body.get(38).copied().map(signed8).unwrap_or(0),
    );
    let comment_off = 12; // 短体注释位置未勘定，保守留空
    let comment: Vec<u8> = if body.len() > comment_off {
        Vec::new()
    } else {
        Vec::new()
    };
    Some(TpPosition {
        index,
        uf,
        ut,
        config: cfg,
        xyzwpr,
        gp2_j1,
        e1,
        comment,
    })
}

impl TpFile {
    /// 解析 `.tp` 原始文件字节（压缩的先解压）。
    pub fn parse(buf: &[u8]) -> Result<Self, String> {
        if is_blank_tp(buf) {
            return Err("blank tp (all 0xFF)".to_string());
        }
        let container: Vec<u8> = if is_compressed_tp(buf) {
            let declared = read_u32be(buf, 4) as usize;
            decompress_lzss(&buf[8..], declared)?
        } else {
            buf.to_vec()
        };
        let b = &container[..];
        if b.len() < 44 {
            return Err("tp container too short".to_string());
        }
        if b[0] != 0x00 || b[1] != 0x00 {
            return Err(format!("tp magic mismatch: {:02x}{:02x}", b[0], b[1]));
        }
        let revision = b[2];
        let program_type = b[3];
        let name_area = if revision == 1 { 14 } else { 38 };
        let name = cstr(&b[4..4 + name_area]);
        let mut pos = 4 + name_area;
        // 段1：属性区
        if read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x01 {
            return Err("tp: segment 1 marker missing".to_string());
        }
        let seg1_len = read_u16be(b, pos + 3) as usize;
        let attr_start = pos + 5;
        let attr = &b[attr_start..attr_start + seg1_len.min(b.len() - attr_start)];
        if attr.len() < 52 {
            return Err("tp: attr area too short".to_string());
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
        // 段2：指令区（条数 = 属性区偏移 46）
        if read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x02 {
            return Err("tp: segment 2 marker missing".to_string());
        }
        pos += 3;
        let mut instructions = Vec::new();
        for _ in 0..instruction_count_attr {
            if pos + 2 > b.len() {
                return Err("tp: instruction truncated".to_string());
            }
            let len = read_u16be(b, pos) as usize;
            pos += 2;
            if pos + len > b.len() {
                return Err("tp: instruction body truncated".to_string());
            }
            instructions.push(b[pos..pos + len].to_vec());
            pos += len;
        }
        // 段3：位置区（跳过 ff ff 03 标记，循环到下一段标记为止）
        if pos + 3 > b.len() || read_u16be(b, pos) != 0xffff || b[pos + 2] != 0x03 {
            return Err("tp: segment 3 marker missing".to_string());
        }
        pos += 3;
        let mut positions = Vec::new();
        while pos + 2 <= b.len() && read_u16be(b, pos) != 0xffff {
            let len = read_u16be(b, pos) as usize;
            pos += 2;
            if pos + len > b.len() {
                return Err("tp: position body truncated".to_string());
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
    fn rejects_blank_and_short() {
        assert!(TpFile::parse(&[0xff; 64]).is_err());
        assert!(TpFile::parse(&[0x00, 0x00, 0x06]).is_err());
    }
}
