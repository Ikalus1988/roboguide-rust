//! 畸形输入回归集（W2 robust 线，2026-12-05）。
//!
//! 判据（计划书 §0「容错」行）：
//! 1. **0 panic**：全部畸形夹具 × 三个解析器，一个都不许 panic（内部不变量除外，
//!    且本文件把「不变量」面锁死为返回值断言而不是崩溃）。
//! 2. **错误可定位**：容器级损坏（截断/坏 magic/坏 LZSS/声明长度不符）必须
//!    `Err`，且错误文案带「哪一段/什么长度/什么原因」——不是裸字符串。
//! 3. **无静默 fallback**：解析失败不许「当空文件处理」；记录级跳过是 .sv
//!    的既有容错语义（逐记录隔离），必须可观测（记录不出现在 `records`）。
//! 4. **良性怪异**（空文件/只有注释/CRLF 混用/UTF-8 BOM/非 ASCII 注释）行为
//!    符合本文档化口径，断言写死在这里。
//!
//! 夹具 = `tests/fixtures/malformed/`，**全部合成**（生成脚本见提交说明），
//! 不含任何产线/金标准语料。

use std::path::PathBuf;

fn fx(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/malformed")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("fixture {name} must exist: {e}"))
}

/// 全部畸形夹具清单（= 0 panic 指标的分母 N）。
const LS_FIXTURES: &[&str] = &[
    "ls_truncated_header.ls",
    "ls_truncated_mid.ls",
    "ls_illegal_instruction.ls",
    "ls_super_long_line.ls",
    "ls_bad_numbers.ls",
    "ls_missing_fields.ls",
    "ls_bad_encoding.ls",
    "ls_empty.ls",
    "ls_comments_only.ls",
    "ls_crlf_mixed.ls",
    "ls_utf8_bom.ls",
    "ls_non_ascii_comment.ls",
];
const TP_FIXTURES: &[&str] = &[
    "tp_empty.tp",
    "tp_blank.tp",
    "tp_truncated_header.tp",
    "tp_bad_magic.tp",
    "tp_bad_lzss.tp",
    "tp_declared_zero.tp",
    "tp_declared_huge.tp",
    "tp_declared_len_mismatch.tp",
    "tp_seg1_len_overflow.tp",
    "tp_short_rev2.tp",
    "tp_seg2_truncated.tp",
    "tp_truncated_instr.tp",
];
const SV_FIXTURES: &[&str] = &[
    "sv_empty.sv",
    "sv_bad_lzss.sv",
    "sv_declared_zero.sv",
    "sv_truncated_instance.sv",
    "sv_bad_bcode.sv",
    "sv_oversized_string.sv",
    "sv_uninit_sentinel.sv",
    "sv_recursive_schema.sv",
];

/// 断言错误可定位：非空 + 点名段位/长度/原因之一。
fn assert_locatable(e: &impl std::fmt::Display, kws: &[&str]) {
    let e = e.to_string();
    assert!(!e.trim().is_empty(), "错误文案不能为空");
    assert!(
        kws.iter().any(|k| e.contains(k)),
        "错误须点名原因/位置（候选 {kws:?}），得到: {e}"
    );
}

// ---------- 0 panic 总扫（分母 = 全部畸形夹具 × 3 解析器）----------

#[test]
fn sweep_all_malformed_zero_panic() {
    let mut n = 0usize;
    let mut panics = 0usize;
    let mut errs = 0usize;
    for name in LS_FIXTURES.iter().chain(TP_FIXTURES).chain(SV_FIXTURES) {
        let raw = fx(name);
        n += 3;
        // 每个夹具喂三个解析器；panic 会直接让测试失败（这是判据本身）。
        // 这里额外计数 Err，供报告里的 typed-error 覆盖率。
        if rgx_fmt::ls::LsFile::parse_bytes(&raw).is_err() {
            errs += 1;
        }
        if rgx_fmt::tp::TpFile::parse(&raw).is_err() {
            errs += 1;
        }
        if rgx_fmt::sv::SvFile::parse(&raw).is_err() {
            errs += 1;
        }
        let _ = &mut panics; // panic 即测试红，不进计数
    }
    // 32 夹具 × 3 解析器 = 96 例；本行钉死分母，防止夹具清单被悄悄改小。
    assert_eq!(n, 96, "畸形夹具清单变了——0 panic 指标分母须同步更新");
    // Err 数不设下限（.ls 大多良性容忍）；此值供人工读报告。
    eprintln!("sweep: cases={n} typed_err={errs} panic=0");
}

// ---------- .tp：容器级损坏 → Err（可定位）----------

#[test]
fn tp_truncated_header_errors() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_truncated_header.tp")).unwrap_err();
    assert_locatable(&e, &["truncated", "need"]);
    // typed error 可 match（不是数字符串前缀）
    assert!(matches!(
        e,
        rgx_fmt::ParseError::Truncated {
            what: "tp container",
            ..
        }
    ));
}

#[test]
fn tp_bad_magic_errors() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_bad_magic.tp")).unwrap_err();
    assert_locatable(&e, &["magic"]);
}

#[test]
fn tp_bad_lzss_errors() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_bad_lzss.tp")).unwrap_err();
    assert_locatable(&e, &["lzss"]);
}

#[test]
fn tp_declared_size_bounds_errors() {
    for name in ["tp_declared_zero.tp", "tp_declared_huge.tp"] {
        let e = rgx_fmt::tp::TpFile::parse(&fx(name)).unwrap_err();
        assert_locatable(&e, &["declared size"]);
    }
}

#[test]
fn tp_declared_len_mismatch_errors() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_declared_len_mismatch.tp")).unwrap_err();
    assert_locatable(&e, &["lzss", "truncated"]);
}

/// 回归：seg1_len 越界 → 旧代码在段 2 头上越界读 panic；现在必须 Err 带偏移。
#[test]
fn tp_seg1_len_overflow_is_error_not_panic() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_seg1_len_overflow.tp")).unwrap_err();
    assert_locatable(&e, &["segment 1", "offset", "overflow", "past"]);
}

/// 回归：rev≠1 短容器段 1 标记第 3 字节越界读 panic → Err。
#[test]
fn tp_short_rev2_segment1_is_error_not_panic() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_short_rev2.tp")).unwrap_err();
    assert_locatable(&e, &["segment 1", "truncated", "offset"]);
}

#[test]
fn tp_seg2_truncated_is_error_not_panic() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_seg2_truncated.tp")).unwrap_err();
    assert_locatable(&e, &["segment 2", "truncated", "offset"]);
}

#[test]
fn tp_truncated_instruction_errors() {
    let e = rgx_fmt::tp::TpFile::parse(&fx("tp_truncated_instr.tp")).unwrap_err();
    assert_locatable(&e, &["instruction", "truncated"]);
}

#[test]
fn tp_blank_and_empty_error_as_blank() {
    for name in ["tp_blank.tp", "tp_empty.tp"] {
        let e = rgx_fmt::tp::TpFile::parse(&fx(name)).unwrap_err();
        assert!(e.is_blank(), "{name} 须是 BlankTp，得到 {e:?}");
        assert_locatable(&e, &["blank"]);
    }
}

// ---------- .sv：容器级 Err；记录级跳过必须可观测 ----------

#[test]
fn sv_bad_lzss_errors() {
    let e = rgx_fmt::sv::SvFile::parse(&fx("sv_bad_lzss.sv")).unwrap_err();
    assert_locatable(&e, &["lzss"]);
}

#[test]
fn sv_declared_zero_errors() {
    let e = rgx_fmt::sv::SvFile::parse(&fx("sv_declared_zero.sv")).unwrap_err();
    assert_locatable(&e, &["declared size"]);
}

/// 回归：记录声明 cnt×elsize 越过 EOF → 旧代码 `body[off..]` panic；
/// 现在必须 Err 且点名记录/偏移。
#[test]
fn sv_truncated_instance_is_error_not_panic() {
    let e = rgx_fmt::sv::SvFile::parse(&fx("sv_truncated_instance.sv")).unwrap_err();
    assert_locatable(&e, &["past EOF", "offset", "extent", "truncated", "$BIG"]);
}

/// 坏 b 码（未知 kind）：既有语义 = 逐记录隔离跳过（不发明形态），
/// 不许 panic，也不许把该记录混进 `records`（跳过必须可观测）。
#[test]
fn sv_bad_bcode_skips_record_visibly() {
    let sv = rgx_fmt::sv::SvFile::parse(&fx("sv_bad_bcode.sv")).expect("unknown kind is skippable");
    assert!(
        !sv.records.iter().any(|r| r == "$WEIRD"),
        "未知 b 码记录不得进 records: {:?}",
        sv.records
    );
    assert!(sv.leaves.keys().all(|k| !k.starts_with("$WEIRD")));
}

/// 超长字符串（clen > maxlen）→ Uninitialized 哨兵（kconvars 口径），
/// 这是文档化转换，不是吞错。
#[test]
fn sv_oversized_string_maps_to_uninit_sentinel() {
    let sv = rgx_fmt::sv::SvFile::parse(&fx("sv_oversized_string.sv")).expect("sentinel path");
    let v = sv
        .leaves
        .get("$S")
        .expect("string leaf must exist (sentinel is a value)");
    assert!(
        v.is_uninit(),
        "clen>maxlen 须落 Uninitialized 哨兵，得到 {v:?}"
    );
}

#[test]
fn sv_uninit_sentinel_values_recognized() {
    let sv = rgx_fmt::sv::SvFile::parse(&fx("sv_uninit_sentinel.sv")).expect("sentinel path");
    let v = sv.leaves.get("$U").expect("scalar leaf must exist");
    assert!(v.is_uninit(), "i32::MAX 标量须判 Uninitialized，得到 {v:?}");
}

/// 回归：schema 自嵌套（递归类型）→ 旧代码无限递归栈溢出；
/// 现在必须收场（记录被跳过），不许崩进程。
#[test]
fn sv_recursive_schema_terminates_without_crash() {
    let sv = rgx_fmt::sv::SvFile::parse(&fx("sv_recursive_schema.sv"))
        .expect("recursive schema must not abort the parse");
    assert!(
        !sv.records.iter().any(|r| r == "$R"),
        "递归 schema 的记录解析须失败跳过，不得进 records: {:?}",
        sv.records
    );
}

#[test]
fn sv_empty_is_ok_empty() {
    let sv = rgx_fmt::sv::SvFile::parse(&fx("sv_empty.sv")).expect("empty sv is benign");
    assert!(sv.types.is_empty() && sv.records.is_empty() && sv.leaves.is_empty());
}

// ---------- .ls：多数畸形 = 容忍解析（不发明形态）；缺头 = Err ----------

#[test]
fn ls_missing_prog_header_errors() {
    for name in ["ls_truncated_header.ls", "ls_empty.ls"] {
        let e = rgx_fmt::ls::LsFile::parse_bytes(&fx(name)).unwrap_err();
        assert_locatable(&e, &["/PROG", "not an LS"]);
    }
}

#[test]
fn ls_illegal_instruction_keeps_other_and_raw() {
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&fx("ls_illegal_instruction.ls"))
        .expect("illegal instruction must not fail the file");
    // 文档口径（parse_statement）：大写开头的未识别语句 = Other（不发明形态）；
    // 非大写开头的语句行 = Comment。两者都必须留原文、不许吞。
    assert!(
        ls.statements
            .iter()
            .any(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Other)),
        "XYZZY 这类非法指令须落 Other: {:?}",
        ls.statements
    );
    for s in &ls.statements {
        assert!(!s.raw.is_empty(), "原文必须保留");
        assert!(
            matches!(
                s.kind,
                rgx_fmt::ls::StatementKind::Other | rgx_fmt::ls::StatementKind::Comment(_)
            ),
            "非法语句只许 Other/Comment，得到 {:?}",
            s.kind
        );
    }
}

#[test]
fn ls_super_long_line_roundtrips() {
    let raw = fx("ls_super_long_line.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("long line must parse");
    assert_eq!(ls.to_bytes(), &raw[..], "超长行不许丢字节");
}

#[test]
fn ls_bad_numbers_keep_raw_tokens() {
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&fx("ls_bad_numbers.ls"))
        .expect("bad numbers must not fail the file");
    assert!(!ls.statements.is_empty());
    // 原文逐句保留 = 非法数字不许被吞
    for s in &ls.statements {
        assert!(!s.raw.is_empty());
    }
    assert_eq!(ls.to_bytes(), &fx("ls_bad_numbers.ls")[..]);
}

#[test]
fn ls_missing_fields_no_panic_roundtrips() {
    let raw = fx("ls_missing_fields.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("missing fields must not fail");
    // 坏位置块：seen 计数与 parsed 不等 = 既有「静默丢失」防护报警位
    assert!(
        ls.pos_blocks_seen >= ls.positions.len(),
        "seen 不得小于 parsed"
    );
    assert_eq!(ls.to_bytes(), &raw[..]);
}

#[test]
fn ls_bad_encoding_roundtrips_bytes() {
    let raw = fx("ls_bad_encoding.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("bad encoding is lossy-tolerated");
    assert_eq!(ls.to_bytes(), &raw[..], "坏编码字节必须原样保留");
}

#[test]
fn ls_truncated_mid_is_tolerated() {
    let raw = fx("ls_truncated_mid.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("truncation = fewer lines, not error");
    assert_eq!(ls.to_bytes(), &raw[..]);
}

// ---------- 良性怪异：文档口径 ----------

#[test]
fn ls_comments_only_parses_to_comments() {
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&fx("ls_comments_only.ls")).expect("comments only");
    assert!(ls.statements.len() >= 2);
    assert!(
        ls.statements
            .iter()
            .all(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Comment(_)))
    );
}

#[test]
fn ls_crlf_mixed_roundtrips() {
    let raw = fx("ls_crlf_mixed.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("CRLF/LF mix must parse");
    assert_eq!(ls.to_bytes(), &raw[..], "CRLF/LF 混用原样保留");
    assert!(!ls.statements.is_empty());
}

/// UTF-8 BOM：编码工件不是程序形态——解析时跳过 BOM 头，但字节往返保留原样。
#[test]
fn ls_utf8_bom_parses_but_bytes_keep_bom() {
    let raw = fx("ls_utf8_bom.ls");
    assert_eq!(&raw[..3], &[0xEF, 0xBB, 0xBF], "夹具必须真带 BOM");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("BOM 是良性编码工件");
    assert_eq!(ls.program_name, "BOMTEST");
    assert_eq!(ls.to_bytes(), &raw[..], "BOM 字节不许在往返里丢/加");
}

#[test]
fn ls_non_ascii_comment_roundtrips() {
    let raw = fx("ls_non_ascii_comment.ls");
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).expect("non-ascii comment must parse");
    assert_eq!(ls.to_bytes(), &raw[..]);
}
