//! rgx-fmt — FANUC 文件格式层（B3 / M1，P1 交付）。
//!
//! 交付物：`.ls` 全语法读写、`.tp` 二进制解析（写 = 控制器编译回环 oracle）、
//! 6 种 `.sv`、备份目录契约。对拍 oracle：tpLs.js（真源 ai-robot-backup-checker）、
//! kconvars 文本输出（`.sv`）。

pub mod coverage;
pub mod emit;
pub mod error;
pub mod ls;
pub mod sv;
pub mod tp;
pub mod va;

pub use error::{ParseError, ParseErrorKind};

/// `.ls` 文本的顶层段标记。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LsSection {
    /// `/PROG` 程序头。
    Prog,
    /// `/MN` 指令体。
    Mn,
    /// `/POS` 位置数据。
    Pos,
    /// `/END` 结束标记。
    End,
}

/// 按段标记切分 `.ls` 文本，返回 `(段, 字节区间)` 列表。
///
/// P0 骨架版只定位段边界（行首 `/PROG`、`/MN`、`/POS`、`/END`），
/// 字段级解析在 P1 交付。段区间左闭右开，含该段标记行本身。
pub fn split_ls_sections(text: &str) -> Vec<(LsSection, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    let mut current: Option<(LsSection, usize)> = None;
    for line in text.split_inclusive('\n') {
        let marker = line.split_whitespace().next().unwrap_or("");
        let section = match marker {
            "/PROG" => Some(LsSection::Prog),
            "/MN" => Some(LsSection::Mn),
            "/POS" => Some(LsSection::Pos),
            "/END" => Some(LsSection::End),
            _ => None,
        };
        if let Some(sec) = section {
            if let Some((prev, start)) = current.take() {
                out.push((prev, start..offset));
            }
            current = Some((sec, offset));
        }
        offset += line.len();
    }
    if let Some((prev, start)) = current {
        out.push((prev, start..offset));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_synthetic_ls() {
        // 数据政策：仓库内只放合成夹具，不放产线数据。
        let src = "/PROG DEMO\n/MN\n: J P[1] 100% FINE ;\n/POS\n/END\n";
        let sections = split_ls_sections(src);
        let kinds: Vec<LsSection> = sections.iter().map(|(s, _)| *s).collect();
        assert_eq!(
            kinds,
            vec![
                LsSection::Prog,
                LsSection::Mn,
                LsSection::Pos,
                LsSection::End
            ]
        );
        assert_eq!(&src[sections[0].1.clone()], "/PROG DEMO\n");
        assert_eq!(&src[sections[1].1.clone()], "/MN\n: J P[1] 100% FINE ;\n");
        assert_eq!(&src[sections[2].1.clone()], "/POS\n");
        assert_eq!(&src[sections[3].1.clone()], "/END\n");
    }

    #[test]
    fn empty_input_yields_no_sections() {
        assert!(split_ls_sections("").is_empty());
    }

    #[test]
    fn unmarked_text_yields_no_sections() {
        assert!(split_ls_sections(": J P[1] 100% FINE ;\n").is_empty());
    }
}
