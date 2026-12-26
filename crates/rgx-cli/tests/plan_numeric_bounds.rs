//! `rgx plan` 的 `--dt` / `--tcp-radius` / `--gap` / `--assume-seconds` 前置校验。
//!
//! 背景：这些参数过去只做 `str::parse::<f64>()`，`NaN`/`Inf`/负数/0 会被填进参数后
//! 一直跑到完整批次才报错，与 `check.rs` 的 `validate_gap`（非负有限）/
//! `validate_tcp_radius`（正有限）口径不一致。现在在参数解析处就前置拒绝（rc=2、
//! stderr 带 flag 名、stdout 无报告、不 panic）。这里用真实二进制钉住该行为。
//!
//! 参数口径：
//! - `--dt`：>0 有限毫秒；
//! - `--tcp-radius`：正有限毫米（0/负/NaN/Inf 拒）；
//! - `--gap`：非负有限毫米（0 合法，负/NaN/Inf 拒）；
//! - `--assume-seconds`：>0 有限秒。

use std::process::{Command, Output};

fn run_rgx(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

fn assert_no_panic(stderr: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("RUST_BACKTRACE"),
        "不得 panic：\n{stderr}"
    );
}

/// `spec` 传一个不存在的路径即可：非法参数在读取 spec 之前就被拒，不会触到文件。
fn plan_with(flag: &str, value: &str) -> Output {
    run_rgx(&["plan", "nonexistent-moves.json", flag, value, "--json"])
}

fn assert_rejected(flag: &str, value: &str) {
    let out = plan_with(flag, value);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        code, 2,
        "{flag} {value} 应前置拒绝为用法/输入错 exit 2：{stderr}"
    );
    assert!(
        stdout.trim().is_empty(),
        "{flag} {value} 不得输出报告/JSON：{stdout}"
    );
    assert!(
        stderr.contains(flag),
        "stderr 应带 flag 名 {flag}：{stderr}"
    );
    assert!(
        stderr.contains("finite"),
        "stderr 应说明有限值约束（{flag} {value}）：{stderr}"
    );
    assert_no_panic(&stderr);
}

#[test]
fn dt_rejects_nan_inf_negative_zero() {
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1", "0"] {
        assert_rejected("--dt", value);
    }
}

#[test]
fn tcp_radius_rejects_nan_inf_negative_zero() {
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1", "0"] {
        assert_rejected("--tcp-radius", value);
    }
}

#[test]
fn assume_seconds_rejects_nan_inf_negative_zero() {
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1", "0"] {
        assert_rejected("--assume-seconds", value);
    }
}

#[test]
fn gap_rejects_nan_inf_negative_but_allows_zero() {
    // NaN/Inf/负数必拒
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1"] {
        assert_rejected("--gap", value);
    }
    // --gap 0 合法：不应走前置拒绝（不会 rc=2、stderr 不含校验文案）；
    // spec 不存在 ⇒ 后续读取阶段以 rc=1 失败，这正是「参数已通过校验」的证据。
    let out = plan_with("--gap", "0");
    let code = out.status.code().unwrap_or(-1);
    let stderr = text(&out.stderr);
    assert_ne!(code, 2, "--gap 0 合法，不应被判用法错：{stderr}");
    assert!(
        !stderr.contains("non-negative finite"),
        "--gap 0 不应触发校验拒绝：{stderr}"
    );
    assert_no_panic(&stderr);
}
