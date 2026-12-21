//! `rgx reach --poses` / `rgx kin cfg --joints` 对非有限数值（NaN/±Inf/溢出）的拒绝判据。
//!
//! 背景（issue #205）：`str::parse::<f64>` 接受 `"NaN"`/`"inf"`/`"1e999"`；旧实现把非有限
//! 输入填进位姿/关节后照常计算，`reach --json` 会输出 `"target":null`/`fk_error`，把用户
//! 参数坏值误报成模型问题；`kin cfg --joints` 甚至 exit 0 给出假构型。这里钉住：
//! - 非有限输入在进入 `check_points`/`derive_with_model` 前就被拒；
//! - `reach` 沿用既有 parse Err 分支（exit 1、stdout 零 JSON），`kin cfg` 沿用 exit 2、零 stdout；
//! - 合法边界（`-0.0`、小数、科学计数、空格、负角度）不被误伤。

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

fn base_poses_with(component: usize, bad: &str) -> String {
    let mut parts = ["500", "0", "400", "0", "0", "180"];
    parts[component] = bad;
    parts.join(",")
}

// ---- rgx reach --poses 非有限必拒 ----

#[test]
fn reach_rejects_nonfinite_pose_tokens() {
    // 既有 bad-number 路径基线：exit 1、stdout 为空
    let control = run_rgx(&[
        "reach",
        "--model",
        &fx("synth6-3d.def"),
        "--poses",
        "abc,0,0,0,0,0",
        "--json",
    ]);
    let bad_code = control.status.code().unwrap_or(-1);
    assert_eq!(bad_code, 1, "既有 bad-number 路径应为 exit 1");
    assert!(
        control.stdout.is_empty(),
        "既有 parse Err 不应输出 JSON：{}",
        text(&control.stdout)
    );

    let tokens = [
        "NaN", "nan", "inf", "+inf", "-inf", "1e999", "-1e999", "1e400",
    ];
    for (i, token) in tokens.iter().enumerate() {
        // 轮换替换位置，覆盖全部 6 个分量
        let poses = base_poses_with(i % 6, token);
        let out = run_rgx(&[
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            &poses,
            "--json",
        ]);
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(
            code, bad_code,
            "非有限 '{token}' 应走同一 parse Err 分支：{stderr}"
        );
        assert!(
            stdout.trim().is_empty(),
            "非有限 '{token}' 不得输出 JSON/报告（stdout 应为空）：{stdout}"
        );
        assert!(
            !stdout.contains("fk_error")
                && !stdout.contains("\"target\"")
                && !stdout.contains("null"),
            "不得把坏输入当模型结论输出：{stdout}"
        );
        assert!(
            stderr.contains("non-finite"),
            "stderr 应可读含 non-finite（'{token}'）：{stderr}"
        );
        assert_no_panic(&stderr);
    }
}

#[test]
fn reach_valid_pose_control_still_single_json() {
    let out = run_rgx(&[
        "reach",
        "--model",
        &fx("synth6-3d.def"),
        "--poses",
        "500,0,400,0,0,180",
        "--json",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "合法位姿应可达：{stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("--json 必须是单一 JSON 文档：{e}\nstdout={stdout}"));
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));
    assert_eq!(v["points"][0]["reachable"], serde_json::json!(true));
    let target = &v["points"][0]["target"];
    assert_eq!(target["x"], serde_json::json!(500.0));
    assert_eq!(target["r"], serde_json::json!(180.0));
}

#[test]
fn reach_valid_boundaries_not_rejected() {
    // 前后空白、-0.0、小数、科学计数、分号多段：都不应触发 non-finite/bad-number
    let cases = [
        " 500 , 0 , 400 , -0.0 , 0.0 , 180 ",
        "5e2,0.0,4e2,-0.0,0,1.80e2",
        "500,0,400,-0.0,0,180; 500.0,0,400.0,0,0,180",
    ];
    for poses in cases {
        let out = run_rgx(&[
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            poses,
            "--json",
        ]);
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(code, 0, "合法边界 '{poses}' 应可达：{stderr}\n{stdout}");
        let v: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("'{poses}' 应输出单一 JSON：{e}\nstdout={stdout}"));
        let points = v["points"].as_array().expect("points 数组");
        let expected_len = if poses.contains(';') { 2 } else { 1 };
        assert_eq!(points.len(), expected_len, "{poses}");
        for p in points {
            assert_eq!(p["verdict"], serde_json::json!("reachable"), "{poses}");
        }
    }
}

// ---- rgx kin cfg --joints 非有限必拒 ----

#[test]
fn kin_cfg_rejects_nonfinite_joints() {
    let bad_specs = [
        "NaN,0,10,0,20,0",
        "nan,0,10,0,-20,0",
        "inf,0,0,0,0,0",
        "+inf,0,0,0,0,0",
        "-inf,0,0,0,0,0",
        "0,0,0,0,0,1e999",
        "0,-1e999,0,0,0,0",
        "0,0,0,0,1e400,0",
    ];
    for spec in bad_specs {
        let out = run_rgx(&["kin", "cfg", "--joints", spec, "--json"]);
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(code, 2, "非有限 '{spec}' 应为用法/输入错 exit 2：{stderr}");
        assert!(
            stdout.trim().is_empty(),
            "非有限 '{spec}' 不得输出 config/JSON：{stdout}"
        );
        assert!(
            !stdout.contains("\"config\"") && !stdout.contains("\"joints\""),
            "stdout 不得出现 config/joints：{stdout}"
        );
        assert!(
            stderr.contains("non-finite"),
            "stderr 应可读含 non-finite（'{spec}'）：{stderr}"
        );
        assert_no_panic(&stderr);
    }
}

#[test]
fn kin_cfg_valid_joints_control_and_boundaries() {
    // 正控：合法 joints 仍 exit 0 + config/joints 数字
    let out = run_rgx(&["kin", "cfg", "--joints", "0,0,10,0,20,0", "--json"]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "合法 joints 应 exit 0：{stderr}\n{stdout}");
    let v: serde_json::Value =
        serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("单一 JSON：{e}\nstdout={stdout}"));
    assert!(
        v["config"].as_str().is_some_and(|s| !s.is_empty()),
        "应有 config：{v}"
    );
    let joints = v["joints"].as_array().expect("joints 数组");
    assert_eq!(joints.len(), 6);
    assert_eq!(joints[2], serde_json::json!(10.0));
    assert_eq!(joints[4], serde_json::json!(20.0));

    // 合法边界：负角度、零、小数、科学计数、前后空格（JSON 与文本两路）
    let boundary = " -0.0 , 0 , 10.5 , 0 , -20.25 , 5e2 ";
    let out = run_rgx(&["kin", "cfg", "--joints", boundary, "--json"]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    assert_eq!(code, 0, "合法边界不应误伤：{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("合法边界 JSON");
    let joints = v["joints"].as_array().expect("joints 数组");
    assert_eq!(joints[2], serde_json::json!(10.5));
    assert_eq!(joints[4], serde_json::json!(-20.25));
    assert_eq!(joints[5], serde_json::json!(500.0));

    let out = run_rgx(&["kin", "cfg", "--joints", boundary]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "文本输出合法边界应 exit 0：{stderr}\n{stdout}");
    assert!(stdout.contains("joints=["), "文本应仍含 joints：{stdout}");
    assert!(stdout.contains("config = "), "文本应仍含 config：{stdout}");
    assert!(!stderr.contains("non-finite"), "{stderr}");

    // --compare 分支解析仍有效
    let out = run_rgx(&[
        "kin",
        "cfg",
        "--joints",
        "0,0,10,0,20,0",
        "--compare",
        "N U T, 0, 0, 0",
    ]);
    // --joints 优先推导，不进入 compare；单独验证 compare 分支
    assert_eq!(out.status.code().unwrap_or(-1), 0);
    let out = run_rgx(&[
        "kin",
        "cfg",
        "--compare",
        "N U T, 0, 0, 0",
        "N U T, 1, 0, 0",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "--compare 仍有效：{stderr}\n{stdout}");
    assert!(stdout.contains("same_branch = "), "{stdout}");
}

#[test]
fn malformed_non_numeric_strings_keep_original_error_paths() {
    // reach 非数字串：仍走原 bad number 分支（exit 1、stdout 空、提示不含 non-finite）
    let out = run_rgx(&[
        "reach",
        "--model",
        &fx("synth6-3d.def"),
        "--poses",
        "abc,0,0,0,0,0",
        "--json",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 1, "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(stderr.contains("bad number"), "{stderr}");
    assert!(!stderr.contains("non-finite"), "{stderr}");
    assert_no_panic(&stderr);

    // kin cfg 非数字串：exit 2、stdout 空、仍报 bad number
    let out = run_rgx(&["kin", "cfg", "--joints", "abc,0,0,0,0,0", "--json"]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 2, "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(stderr.contains("bad number"), "{stderr}");
    assert!(!stderr.contains("non-finite"), "{stderr}");
    assert_no_panic(&stderr);
}
