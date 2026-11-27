//! `rgx check` 的 CLI 级判据（一条命令 → 一页结论）。
//!
//! 覆盖四种结论：PASS / FAIL / INCOMPLETE / 用法错；另加一条「与 `rgx plan`
//! 同口径」的对拍（同一程序两条命令不许跑出两个碰撞结论）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// 夹具路径（测试的工作目录是 crate 目录，路径必须绝对）。
fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn rgx(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), text)
}

/// 从 `--json` 输出里取一个整数字段（够用即可，不引 serde_json 依赖）。
fn json_int(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

/// 从 `--json` 输出里取一个字符串字段。
fn json_str(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[test]
fn missing_optional_inputs_are_incomplete_not_pass() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入时必须 INCOMPLETE，不能报 PASS：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("INCOMPLETE"));
    assert!(text.contains("\"status\":\"SKIPPED\""), "{text}");
    assert!(
        text.contains("\"skipped_sections\":[\"本体碰撞\",\"刀尖碰撞\"]"),
        "两项没跑的检查必须列出来：\n{text}"
    );
    // 人读结论必须自己说明「没查 ≠ 没事」
    let (_, human) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
    ]);
    assert!(human.contains("没查"), "{human}");
}

#[test]
fn tool_collision_failure_is_reported_and_exit_code_is_1() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "近箱必须 FAIL：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("FAIL"));
    let violations = json_int(&text, "violation_count").expect("violation_count 字段");
    assert!(violations > 0, "近箱应有碰撞：\n{text}");
}

#[test]
fn self_collision_failure_is_reported() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_hit.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "命中 rig 必须 FAIL：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("FAIL"));
    assert!(text.contains("\"hits\":[{"), "应有本体干涉对：\n{text}");
}

#[test]
fn all_checks_run_and_pass() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_clear.json"),
        "--obstacle",
        &fx("obstacle_box_far_synth.json"),
        "--json",
    ]);
    assert_eq!(code, 0, "干净夹具必须 PASS：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("PASS"));
    assert_eq!(json_int(&text, "exit_code"), Some(0));
    // 未校准的东西必须自带标记
    assert!(text.contains("\"calibrated\":false"), "{text}");
}

#[test]
fn unknown_flag_is_usage_error() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--nope",
    ]);
    assert_eq!(code, 2, "未知参数必须是用法错：\n{text}");
    assert!(text.contains("unknown flag"), "{text}");
}

#[test]
fn tool_collision_count_matches_plan_same_criteria() {
    // 同一程序、同一个障碍物：`rgx plan` 与 `rgx check` 的碰撞数必须一致
    // （口径分叉 = 同一程序两个结论）。
    let (_, plan) = rgx(&[
        "plan",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    let (_, check) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    let plan_n = json_int(&plan, "violations").expect("plan violations");
    let check_n = json_int(&check, "violation_count").expect("check violation_count");
    assert_eq!(
        plan_n, check_n,
        "plan 与 check 的碰撞数不一致：\nplan={plan}\ncheck={check}"
    );
    assert!(plan_n > 0, "近箱应报碰撞");
}

/// 夹具必须在库里（SOP §11.5：夹具不入库 = 门禁在别人机器上跑不起来）。
#[test]
fn fixtures_exist_in_repo() {
    for name in [
        "program_synth.ls",
        "synth6-3d.def",
        "obstacle_box_synth.json",
        "obstacle_box_far_synth.json",
        "rig_synth_hit.json",
        "rig_synth_clear.json",
    ] {
        let p = fixture(name);
        assert!(p.exists(), "夹具缺失：{}", p.display());
    }
}
