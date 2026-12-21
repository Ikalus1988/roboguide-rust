//! `rgx check` 对 `--gap` / `--tcp-radius` 的前置边界校验判据。
//!
//! 反假绿重点：
//! - 即使**没有** `--robot-mesh`/`--obstacle`（旧实现完全不碰这两个数值），坏参数也必须
//!   在解析/共享资源加载阶段直接 exit 2、stdout 零 JSON/半截报告；
//! - 带碰撞输入时同样先报参数错，不落到几何/障碍物错误；
//! - 批处理在启动 worker 前拒绝，零 worker 报告、无半截表；
//! - 合法默认值 `--gap 0` / `--tcp-radius 20` 与旧 `--dt`/`--assume-seconds` 行为不变。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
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

fn assert_rejected(out: &Output, flag: &str, raw: &str) {
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        code, 2,
        "坏 {flag} '{raw}' 必须 exit 2（stdout={stdout} stderr={stderr}）"
    );
    assert!(
        stdout.trim().is_empty(),
        "坏 {flag} '{raw}' 不得输出 JSON/半截报告：{stdout}"
    );
    assert!(
        stderr.contains(flag),
        "stderr 必须点名 {flag}（'{raw}'）：{stderr}"
    );
    assert!(
        stderr.to_ascii_lowercase().contains("finite"),
        "stderr 必须说明有限范围（'{raw}'）：{stderr}"
    );
    let parsed = raw.parse::<f64>().expect("bad token still parses as f64");
    assert!(
        stderr.contains(&parsed.to_string()),
        "stderr 必须给出收到值（'{raw}' → {parsed}）：{stderr}"
    );
    assert!(
        !stderr.contains("INCOMPLETE") && !stdout.contains("INCOMPLETE"),
        "不得把坏参数落成 INCOMPLETE 结论（'{raw}'）：{stderr}"
    );
    assert_no_panic(&stderr);
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(case: &str) -> Self {
        let path = std::env::temp_dir()
            .join("rgx-check-numeric-bounds")
            .join(format!("{}-{case}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn display(&self) -> String {
        self.path.to_string_lossy().replace('\\', "/")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[test]
fn no_collision_inputs_reject_bad_gap_and_tcp_radius() {
    let program = fx("program_synth.ls");
    let model = fx("synth6-3d.def");

    for raw in ["NaN", "inf", "1e999", "-1"] {
        let out = run_rgx(&["check", &program, "--model", &model, "--gap", raw, "--json"]);
        assert_rejected(&out, "--gap", raw);
    }
    for raw in ["NaN", "inf", "1e999", "0", "-5"] {
        let out = run_rgx(&[
            "check",
            &program,
            "--model",
            &model,
            "--tcp-radius",
            raw,
            "--json",
        ]);
        assert_rejected(&out, "--tcp-radius", raw);
    }

    // 非 JSON 人类可读模式也不能吐半截报告
    let human = run_rgx(&["check", &program, "--model", &model, "--gap", "NaN"]);
    assert_rejected(&human, "--gap", "NaN");
}

#[test]
fn collision_inputs_still_reject_parameters_before_geometry() {
    let program = fx("program_synth.ls");
    let model = fx("synth6-3d.def");
    let obstacle_far = fx("obstacle_box_far_synth.json");
    let rig_clear = fx("rig_synth_clear.json");

    for (flag, raw) in [("--gap", "NaN"), ("--tcp-radius", "NaN")] {
        let with_obstacle = run_rgx(&[
            "check",
            &program,
            "--model",
            &model,
            "--obstacle",
            &obstacle_far,
            flag,
            raw,
            "--json",
        ]);
        assert_rejected(&with_obstacle, flag, raw);

        let with_rig = run_rgx(&[
            "check",
            &program,
            "--model",
            &model,
            "--robot-mesh",
            &rig_clear,
            flag,
            raw,
            "--json",
        ]);
        assert_rejected(&with_rig, flag, raw);
    }
}

#[test]
fn batch_rejects_bad_gap_and_tcp_radius_before_workers() {
    let dir = TempDir::new("batch");
    let program = std::fs::read(fixture("program_synth.ls")).expect("read fixture");
    std::fs::write(dir.path().join("a.ls"), &program).unwrap();
    std::fs::write(dir.path().join("b.ls"), &program).unwrap();
    let model = fx("synth6-3d.def");
    let dir_s = dir.display();

    for (flag, raw) in [
        ("--gap", "NaN"),
        ("--gap", "-1"),
        ("--tcp-radius", "NaN"),
        ("--tcp-radius", "0"),
    ] {
        let out = run_rgx(&["check", &dir_s, "--model", &model, flag, raw, "--json"]);
        assert_rejected(&out, flag, raw);
        let stdout = text(&out.stdout);
        assert!(
            !stdout.contains("\"results\"") && !stdout.contains("check-batch:"),
            "批处理坏参数不得输出 worker 结果/半截表：{stdout}"
        );
    }
}

#[test]
fn no_collision_positive_control_remains_incomplete() {
    let out = run_rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--gap",
        "0",
        "--tcp-radius",
        "20",
        "--json",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        code, 3,
        "缺碰撞输入仍是 INCOMPLETE exit 3：{stderr}\n{stdout}"
    );
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("--json 必须是单一 JSON：{e}\nstdout={stdout}"));
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
    assert_eq!(v["exit_code"], 3, "{v}");
    assert_eq!(v["calibrated"], false, "{v}");
    assert_eq!(
        v["skipped_sections"],
        serde_json::json!(["本体碰撞", "刀尖碰撞"]),
        "{v}"
    );
    let keys: Vec<&str> = v["sections"]
        .as_array()
        .expect("sections 数组")
        .iter()
        .map(|s| s["key"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(keys, ["reach", "self_collision", "tool_collision"], "{v}");
}

#[test]
fn clean_and_obstacle_positive_controls_unchanged() {
    let clean = run_rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_clear.json"),
        "--obstacle",
        &fx("obstacle_box_far_synth.json"),
        "--gap",
        "0",
        "--tcp-radius",
        "20",
        "--json",
    ]);
    let code = clean.status.code().unwrap_or(-1);
    let stdout = text(&clean.stdout);
    let stderr = text(&clean.stderr);
    assert_eq!(code, 0, "干净夹具仍 PASS exit 0：{stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("clean JSON");
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["exit_code"], 0, "{v}");

    let hit = run_rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--gap",
        "0",
        "--tcp-radius",
        "20",
        "--json",
    ]);
    let code = hit.status.code().unwrap_or(-1);
    let stdout = text(&hit.stdout);
    let stderr = text(&hit.stderr);
    assert_eq!(code, 1, "近箱仍 FAIL exit 1：{stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("hit JSON");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    let violations = v["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|s| s["key"] == "tool_collision")
        .and_then(|s| s["detail"]["violation_count"].as_u64())
        .expect("violation_count");
    assert!(violations > 0, "近箱应有碰撞：{v}");
}

#[test]
fn existing_dt_and_assume_seconds_errors_preserved() {
    let program = fx("program_synth.ls");
    let model = fx("synth6-3d.def");

    let dt = run_rgx(&[
        "check", &program, "--model", &model, "--dt", "NaN", "--json",
    ]);
    assert_eq!(dt.status.code().unwrap_or(-1), 2, "{}", text(&dt.stderr));
    assert!(text(&dt.stdout).trim().is_empty(), "{}", text(&dt.stdout));
    assert!(
        text(&dt.stderr).contains("--dt must be a positive number of milliseconds"),
        "{}",
        text(&dt.stderr)
    );

    let assume = run_rgx(&[
        "check",
        &program,
        "--model",
        &model,
        "--assume-seconds",
        "-2",
        "--json",
    ]);
    assert_eq!(
        assume.status.code().unwrap_or(-1),
        2,
        "{}",
        text(&assume.stderr)
    );
    assert!(
        text(&assume.stdout).trim().is_empty(),
        "{}",
        text(&assume.stdout)
    );
    assert!(
        text(&assume.stderr).contains("--assume-seconds must be a positive number"),
        "{}",
        text(&assume.stderr)
    );

    // 既有顺序：dt 先于 assume-seconds
    let both = run_rgx(&[
        "check",
        &program,
        "--model",
        &model,
        "--dt",
        "0",
        "--assume-seconds",
        "-2",
        "--json",
    ]);
    assert_eq!(both.status.code().unwrap_or(-1), 2);
    assert!(
        text(&both.stderr).contains("--dt must be a positive number of milliseconds"),
        "{}",
        text(&both.stderr)
    );
}
