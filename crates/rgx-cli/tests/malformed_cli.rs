//! CLI 级容错契约（W2 robust，2026-12-05）：畸形输入 → **可读错误 + 非 0 退出**，
//! 不 panic（panic 的退出码是 101 / 0xc0000409，这里显式钉死「不是它」）。
//!
//! 夹具 = tests/fixtures/malformed/（合成，见提交说明）。

use std::path::PathBuf;
use std::process::Command;

fn fx(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/malformed")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 跑 rgx；返回 (exit_code, stdout+stderr)。要求进程**活着退出**（不 abort）。
fn rgx(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run (spawn)");
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let code = out.status.code().unwrap_or(-1);
    // Windows 上栈溢出/abort 的 code 会是 0xc0000409 等（负值或大整数）；
    // panic = 101。这三类都不是「可读错误退出」。
    assert!(
        code > 0 && code != 101,
        "必须是可读错误退出（非 panic/abort），得到 exit={code}\n{text}"
    );
    (code, text)
}

/// `rgx scan`（文件检查入口）对 .tp 畸形容器：可读错误 + 非 0，不 panic。
#[test]
fn fmt_check_tp_malformed_is_readable_error() {
    for name in [
        "tp_truncated_header.tp",
        "tp_bad_magic.tp",
        "tp_bad_lzss.tp",
        "tp_seg1_len_overflow.tp",
        "tp_short_rev2.tp",
        "tp_seg2_truncated.tp",
    ] {
        let (code, text) = rgx(&["scan", &fx(name)]);
        assert_ne!(code, 0, "{name} 须判失败:\n{text}");
        assert!(
            text.contains('✗') || text.contains("解析失败") || text.contains("FAIL"),
            "{name} 须打印可读错误:\n{text}"
        );
    }
}

/// `rgx scan` 对 .sv 畸形容器：坏 LZSS/截断实例须非 0；坏 b 码是容忍解析，
/// 按文档口径允许「解析 OK（记录跳过）」。
#[test]
fn fmt_check_sv_malformed_contract() {
    let (code, text) = rgx(&["scan", &fx("sv_bad_lzss.sv")]);
    assert_ne!(code, 0, "坏 LZSS 须失败:\n{text}");
    let (code, text) = rgx(&["scan", &fx("sv_truncated_instance.sv")]);
    assert_ne!(code, 0, "截断实例须失败（不许静默当空）:\n{text}");
}

/// `rgx scan` 对 .ls：缺 /PROG = 失败；畸形但可解析 = 按 check 判据走。
#[test]
fn fmt_check_ls_missing_prog_fails() {
    let (code, text) = rgx(&["scan", &fx("ls_truncated_header.ls")]);
    assert_ne!(code, 0, "缺 /PROG 须失败:\n{text}");
}

/// jsonl 坏行：`fmt crosscheck` / `fmt tpcheck` / `fmt tpbytes` 都不许 panic，
/// 坏 JSON 须可见（FAIL）或计进 mismatch 分母——不许静默丢行。
#[test]
fn fmt_jsonl_bad_lines_visible_not_silent() {
    for cmd in ["crosscheck", "tpcheck", "tpbytes"] {
        let (code, text) = rgx(&["fmt", cmd, &fx("jsonl_bad.jsonl")]);
        assert_ne!(code, 0, "{cmd} 遇坏 jsonl 须非 0:\n{text}");
        assert!(
            text.contains("FAIL") || text.contains("bad_json") || text.contains("mismatch"),
            "{cmd} 坏行须可见:\n{text}"
        );
    }
}

/// jsonl 字段类型错：同上，不 panic、不假装成功。
#[test]
fn fmt_jsonl_wrong_types_not_panic() {
    for cmd in ["crosscheck", "tpcheck", "tpbytes"] {
        let (code, text) = rgx(&["fmt", cmd, &fx("jsonl_wrong_types.jsonl")]);
        assert_ne!(code, 0, "{cmd} 字段类型错须非 0:\n{text}");
    }
}

/// jsonl 超大数组（1 万元素）：解析不崩、不挂死。
#[test]
fn fmt_jsonl_big_array_not_panic() {
    let (code, text) = rgx(&["fmt", "crosscheck", &fx("jsonl_big_array.jsonl")]);
    // 行本身是合法 JSON，只是 ls_path 不存在 → read FAIL → 非 0
    assert_ne!(code, 0, "引用不存在的 ls_path 须失败:\n{text}");
}
