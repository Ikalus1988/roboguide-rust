//! `rgx kin traj` 的 `--dt` / `--assume-seconds` 前置校验。
//!
//! 背景：这两个参数过去只做 `str::parse::<f64>()`，`NaN`/`Inf`/负数/0 会被填进参数后
//! 一直跑到采样阶段才报错（甚至 NaN 步长进入插补循环），与 `plan`/`check` 的
//! 「`is_finite() && > 0`」口径不一致。现在在参数解析处就前置拒绝（rc=2、stderr 带
//! flag 名、stdout 无报告、不 panic）。这里用真实二进制钉住该行为，并确认合法值不变。

use std::path::PathBuf;
use std::process::{Command, Output};

fn fx(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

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
fn traj_with(flag: &str, value: &str) -> Output {
    run_rgx(&["kin", "traj", "nonexistent-moves.json", flag, value])
}

fn assert_rejected(flag: &str, value: &str) {
    let out = traj_with(flag, value);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        code, 2,
        "{flag} {value} 应前置拒绝为用法/输入错 exit 2：{stderr}"
    );
    assert!(
        stdout.trim().is_empty(),
        "{flag} {value} 不得输出报告/轨迹：{stdout}"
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
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1", "0", "1e999"] {
        assert_rejected("--dt", value);
    }
}

#[test]
fn assume_seconds_rejects_nan_inf_negative_zero() {
    for value in ["nan", "NaN", "inf", "+inf", "-inf", "-1", "0", "1e999"] {
        assert_rejected("--assume-seconds", value);
    }
}

#[test]
fn valid_dt_and_assume_seconds_still_sample() {
    // 合法 --dt：moves.json 路径不依赖模型，直接验证仍能采样且摘要里 dt 正确。
    let out = run_rgx(&[
        "kin",
        "traj",
        &fx("moves_synth.json"),
        "--dt",
        "50",
        "--assume-seconds",
        "1.5",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "合法参数不应被拒：{stderr}\n{stdout}");
    assert!(
        stdout.contains("traj: moves=3 samples=") && stdout.contains("dt=50ms"),
        "合法 --dt 50 应沿用原采样输出：{stdout}"
    );
    assert!(
        !stderr.contains("finite"),
        "合法值不应触发校验文案：{stderr}"
    );
    assert_no_panic(&stderr);

    // 合法 --assume-seconds 搭配 .ls：同样应正常采样（不误伤合法值）。
    let out = run_rgx(&[
        "kin",
        "traj",
        &fx("program_synth.ls"),
        "--dt",
        "50",
        "--model",
        &fx("synth6-3d.def"),
        "--assume-seconds",
        "1.0",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        code, 0,
        "合法 --assume-seconds 不应被拒：{stderr}\n{stdout}"
    );
    assert!(
        stdout.contains("traj: moves=3 samples=") && stdout.contains("dt=50ms"),
        "合法假设时长应沿用原采样输出：{stdout}"
    );
    assert!(
        !stderr.contains("finite"),
        "合法值不应触发校验文案：{stderr}"
    );
    assert_no_panic(&stderr);
}
