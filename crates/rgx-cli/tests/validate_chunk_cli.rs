//! `rgx validate-chunk` 端到端（issue #7）。
//!
//! 判据（与 `rgx check` 同口径）：
//! - 干净 chunk 且四项输入齐 ⇒ `PASS` / exit 0；
//! - 越限 ⇒ `FAIL` / exit 1 + **正确首帧号**；
//! - 缺输入项 ⇒ `INCOMPLETE` / exit 3（不许谎报 PASS）；
//! - 用法/输入错 ⇒ exit 2。
//!
//! ⚠ JSON 断言**按字段解析后比**，不比字节：`serde_json` 的 `preserve_order` 会被
//! workspace 其它链打开，键序在不同构建形态下会变（B1 实测踩到过）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> String {
    format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_vc_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn json_of(stdout: &str) -> serde_json::Value {
    serde_json::from_str(stdout.trim()).expect("stdout must be one JSON object")
}

/// program_synth.ls 的 P[1]/P[2] 关节角（`rgx check --json` 的 reach details 里取过），
/// 它们在 `rig_synth_clear.json` 下是「本体无干涉」的已知干净构型。
const CLEAN_FRAME_A: &str = "-49.6,109.6,114.4,63.9,60.5,51.8";
const CLEAN_FRAME_B: &str = "-16.3,118.9,53.9,57.3,30.9,62.9";

/// `rgx kin ik` 对 TCP=(550,0,105) w=-157.12 p=-89.95 r=-22.87 的首解：
/// TCP 落在 `obstacle_box_synth.json`（x500–600 / y±20 / z90–140）靠 z 面处 ⇒ 刀尖必撞
/// （判定是 TCP 标记球 r=20mm 与箱面窄相）。issue #7 判据 1「注入自碰/碰撞必 FAIL」。
const TOOL_HIT_FRAME: &str = "62.0264,119.9924,-117.2861,-111.3780,-129.9904,-46.3461";

#[test]
fn clean_chunk_passes_with_all_inputs() {
    let joint_spec = format!("{CLEAN_FRAME_A};{CLEAN_FRAME_B}");
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        &joint_spec,
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--obstacle",
        &fixture("obstacle_box_far_synth.json"),
        "--max-jump-deg",
        "200",
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["frames"], 2, "{v}");
    for sec in ["limits", "self_collision", "tool_collision", "smoothness"] {
        assert_eq!(v["sections"][sec]["status"], "PASS", "{sec}: {v}");
    }
    assert_eq!(v["first_failure"], serde_json::Value::Null, "{v}");
    assert_eq!(v["failures"], serde_json::json!([]), "{v}");
    assert_eq!(v["total_failures"], 0, "{v}");
}

#[test]
fn out_of_limits_fails_with_first_frame() {
    // 第 0 帧在限位内，第 1 帧 J1=200° 越界 ⇒ 首个失败帧必须是 1。
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        "0,0,0,0,0,0;200,0,0,0,0,0",
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["sections"]["limits"]["status"], "FAIL", "{v}");
    assert_eq!(v["first_failure"]["frame"], 1, "{v}");
    assert_eq!(v["first_failure"]["kind"], "limits", "{v}");
    assert!(
        v["first_failure"]["detail"]
            .as_str()
            .unwrap_or("")
            .contains("J1"),
        "{v}"
    );
}

#[test]
fn missing_limits_is_incomplete_not_pass() {
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        "0,0,0,0,0,0",
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入应是 INCOMPLETE/3：{stdout}\n{stderr}");
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
    assert_eq!(v["sections"]["limits"]["status"], "SKIPPED", "{v}");
    let skipped = v["skipped_sections"].as_array().expect("skipped");
    assert!(skipped.iter().any(|n| n == "limits"), "{v}");
}

#[test]
fn jump_threshold_detects_frame() {
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        "0,0,0,0,0,0;30,0,0,0,0,0",
        "--max-jump-deg",
        "5",
        "--json",
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let v = json_of(&stdout);
    assert_eq!(v["sections"]["smoothness"]["status"], "FAIL", "{v}");
    assert_eq!(v["first_failure"]["kind"], "smoothness", "{v}");
    assert_eq!(v["first_failure"]["frame"], 1, "{v}");
}

#[test]
fn self_collision_fails_with_first_frame() {
    // `rig_synth_hit` = 「命中本体网格」夹具；CLEAN 两帧在它下面自碰（已知 link1↔5）。
    let joint_spec = format!("{CLEAN_FRAME_A};{CLEAN_FRAME_B}");
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        &joint_spec,
        "--robot-mesh",
        &fixture("rig_synth_hit.json"),
        "--json",
    ]);
    assert_eq!(
        code, 1,
        "命中 rig 必 FAIL/1：stdout={stdout}\nstderr={stderr}"
    );
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["sections"]["self_collision"]["status"], "FAIL", "{v}");
    assert_eq!(v["first_failure"]["kind"], "self_collision", "{v}");
    assert_eq!(v["first_failure"]["frame"], 0, "{v}");
    // FAIL 压过 SKIPPED：即使限位/平滑度缺输入，总判也不许从 FAIL 降成 INCOMPLETE。
    let skipped = v["skipped_sections"].as_array().expect("skipped");
    assert!(skipped.iter().any(|n| n == "limits"), "{v}");
}

#[test]
fn tool_collision_fails_with_first_frame() {
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        TOOL_HIT_FRAME,
        "--obstacle",
        &fixture("obstacle_box_synth.json"),
        "--json",
    ]);
    assert_eq!(
        code, 1,
        "TCP 在近箱内必 FAIL/1：stdout={stdout}\nstderr={stderr}"
    );
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["sections"]["tool_collision"]["status"], "FAIL", "{v}");
    assert_eq!(v["first_failure"]["kind"], "tool_collision", "{v}");
    assert!(
        v["first_failure"]["detail"]
            .as_str()
            .unwrap_or("")
            .contains("障碍物"),
        "{v}"
    );
}

#[test]
fn usage_error_without_joints() {
    let (code, _stdout, stderr) = rgx(&["validate-chunk", "--model", &fixture("synth6-3d.def")]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("关节序列"), "{stderr}");
    assert!(stderr.contains("validate-chunk"), "{stderr}");
}

#[test]
fn both_joints_and_file_is_rejected() {
    let dir = tmp_dir("both");
    let f = dir.join("frames.json");
    std::fs::write(&f, "{\"frames\": [[0,0,0,0,0,0]]}").expect("write");
    let (code, _stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        "0,0,0,0,0,0",
        "--joints-file",
        f.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("只能给一个"), "{stderr}");
}

#[test]
fn joints_file_and_inline_agree_field_by_field() {
    let dir = tmp_dir("agree");
    let f = dir.join("frames.json");
    std::fs::write(
        &f,
        "{\"frames\": [[0.0,0.0,0.0,0.0,0.0,0.0],[10.0,0.0,0.0,0.0,0.0,0.0]]}",
    )
    .expect("write");
    let limits = fixture("limits_synth6.json");
    let model = fixture("synth6-3d.def");

    let (code_a, out_a, err_a) = rgx(&[
        "validate-chunk",
        "--model",
        &model,
        "--joints-file",
        f.to_str().expect("utf8"),
        "--limits-file",
        &limits,
        "--max-jump-deg",
        "50",
        "--json",
    ]);
    let (code_b, out_b, err_b) = rgx(&[
        "validate-chunk",
        "--model",
        &model,
        "--joints",
        "0,0,0,0,0,0;10,0,0,0,0,0",
        "--limits-file",
        &limits,
        "--max-jump-deg",
        "50",
        "--json",
    ]);
    assert_eq!(code_a, code_b, "{err_a} vs {err_b}");
    let a = json_of(&out_a);
    let b = json_of(&out_b);
    // 按字段比（不比字节，更不比键序）。
    assert_eq!(a["verdict"], b["verdict"], "{a} vs {b}");
    assert_eq!(a["frames"], b["frames"], "{a} vs {b}");
    assert_eq!(a["first_failure"], b["first_failure"], "{a} vs {b}");
    assert_eq!(
        a["sections"]["smoothness"], b["sections"]["smoothness"],
        "{a} vs {b}"
    );
}

#[test]
fn invalid_numeric_opts_rejected_with_exit_2_even_without_mesh_or_obstacle() {
    // 反假绿：不带 --robot-mesh/--obstacle（原本会因碰撞段 SKIPPED 返回
    // INCOMPLETE/3），非法数值必须在前置参数校验就拒绝，退出码 2 且 stderr 点名参数。
    let cases: [(&str, &str, &str); 5] = [
        ("--gap", "NaN", "--gap"),
        ("--gap", "-1", "--gap"),
        ("--tcp-radius", "0", "--tcp-radius"),
        ("--tcp-radius", "-5", "--tcp-radius"),
        ("--max-jump-deg", "NaN", "--max-jump-deg"),
    ];
    for (flag, value, expect_in_stderr) in cases {
        let (code, stdout, stderr) = rgx(&[
            "validate-chunk",
            "--model",
            &fixture("synth6-3d.def"),
            "--joints",
            "0,0,0,0,0,0",
            flag,
            value,
        ]);
        assert_eq!(
            code, 2,
            "{flag} {value} 必须退出码 2（绝不 INCOMPLETE/3）：stdout={stdout}\nstderr={stderr}"
        );
        assert!(
            stderr.contains(expect_in_stderr) && stderr.contains("非法"),
            "{flag} {value} 的 stderr 应明确提示非法参数：{stderr}"
        );
        assert!(
            !stdout.contains("INCOMPLETE"),
            "{flag} {value} 不应输出 INCOMPLETE 报告：{stdout}"
        );
    }
}

#[test]
fn truncated_failures_json_reports_total_and_honest_note() {
    // 70 帧（J1 在 0/100° 间交替）+ max-jump-deg=1 ⇒ 69 处跳变超阈 > MAX_ISSUES(64)。
    let mut frames = Vec::with_capacity(70);
    for i in 0..70 {
        if i % 2 == 0 {
            frames.push("0,0,0,0,0,0");
        } else {
            frames.push("100,0,0,0,0,0");
        }
    }
    let joint_spec = frames.join(";");
    let (code, stdout, stderr) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        &joint_spec,
        "--max-jump-deg",
        "1",
        "--json",
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let v = json_of(&stdout);
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["sections"]["smoothness"]["status"], "FAIL", "{v}");
    assert_eq!(
        v["failures"].as_array().expect("failures").len(),
        64,
        "JSON failures 仍按 MAX_ISSUES 截断：{v}"
    );
    assert_eq!(v["total_failures"], 69, "{v}");
    // 旧字段仍在。
    assert_eq!(v["frames"], 70, "{v}");
    assert_eq!(v["first_failure"]["frame"], 1, "{v}");
    assert!(v["notes"].is_array(), "{v}");
    let notes = v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n.as_str())
        .collect::<Vec<_>>();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("total_failures") && n.contains("69")),
        "note 应诚实说明 JSON 也截断并给出 total_failures：{notes:?}"
    );
    assert!(
        notes.iter().all(|n| !n.contains("可拿全量")),
        "不得再承诺 --json 可拿全量：{notes:?}"
    );

    // 文本模式同样诚实：不承诺全量。
    let (code_t, stdout_t, stderr_t) = rgx(&[
        "validate-chunk",
        "--model",
        &fixture("synth6-3d.def"),
        "--joints",
        &joint_spec,
        "--max-jump-deg",
        "1",
    ]);
    assert_eq!(code_t, 1, "stdout={stdout_t}\nstderr={stderr_t}");
    assert!(!stdout_t.contains("可拿全量"), "{stdout_t}");
    assert!(
        stdout_t.contains("total_failures") && stdout_t.contains("69"),
        "{stdout_t}"
    );
}
