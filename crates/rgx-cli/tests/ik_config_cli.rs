//! `rgx kin ik --config`（按构型解支选解）的 CLI 级判据。
//!
//! 服务 G3.1「IK 选解一致率 ≥95%」的前半段：机制就位（按支筛解 + 如实报出被滤掉的解），
//! 真实一致率仍等 S4 的 42 姿 Config 列与校准后的约定。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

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

fn json_int(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

fn json_bool(text: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

// ⚠ Z 已按「def 系 → 控制器基座系」换算（合成夹具 Axis1 零位高度 250）
const POSE: &str = "465,0,115,180,-90,0";

/// 合成约定（与 `ConfigConvention::synthetic_default` 同形）：F/N ← J1>0，U/D ← J3>0，T/B ← J5>0。
const CONVENTION_SYNTH: &str = r#"{
    "front": {"axis": 1, "threshold": 0.0},
    "up": {"axis": 3, "threshold": 0.0},
    "top": {"axis": 5, "threshold": 0.0},
    "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    "turn_sign": 1.0
}"#;

#[test]
fn selects_a_solution_from_the_requested_branch() {
    let (code, text) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 0, "请求的支里有解时应成功：\n{text}");
    assert_eq!(json_bool(&text, "found"), Some(true));
    assert!(text.contains("\"selected_joints\":["), "{text}");
    assert!(
        text.contains("\"selected_config\":\"N U T"),
        "选中的解必须报出它落在哪一支：\n{text}"
    );
    assert!(text.contains("\"in_branch\":[{"), "{text}");
    // 未对拍的东西必须自带标记
    assert_eq!(json_bool(&text, "convention_synthetic"), Some(true));
    assert_eq!(json_bool(&text, "calibrated"), Some(false));
}

#[test]
fn reports_no_solution_in_branch_and_shows_the_filtered_ones() {
    // 这个点位在合成约定下的解落在 N U T / F U B / F D B，F U T 这一支里没有解。
    let (code, text) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "F U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 1, "该支里没有解时应报失败（不是「不可达」）:\n{text}");
    assert_eq!(json_bool(&text, "found"), Some(false));
    assert!(text.contains("\"selected_joints\":null"), "{text}");
    // 被过滤掉的解要一并报出来，不藏
    assert!(text.contains("\"other_branches\":[{"), "{text}");
    assert!(
        json_int(&text, "solutions_total").unwrap_or(0) > 0,
        "{text}"
    );
}

#[test]
fn a_convention_file_must_opt_into_calibration() {
    // 约定文件里写 calibrated:true ⇒ 解除「未对拍」标记；不写就仍是合成值。
    let path = std::env::temp_dir().join("rgx_convention_test.json");
    let calibrated = CONVENTION_SYNTH.replace(
        "\"turn_sign\": 1.0",
        "\"turn_sign\": 1.0,\n    \"calibrated\": true",
    );
    std::fs::write(&path, calibrated).expect("write convention");
    let (code, text) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "N U T, 0, 0, 0",
        "--convention",
        &path.to_string_lossy(),
        "--json",
    ]);
    let _ = std::fs::remove_file(&path);
    assert_eq!(code, 0, "{text}");
    assert_eq!(json_bool(&text, "convention_synthetic"), Some(false));

    // 缺 calibrated 字段 ⇒ 仍然标记 synthetic
    let path2 = std::env::temp_dir().join("rgx_convention_test_uncal.json");
    std::fs::write(&path2, CONVENTION_SYNTH).expect("write convention");
    let (code2, text2) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "N U T, 0, 0, 0",
        "--convention",
        &path2.to_string_lossy(),
        "--json",
    ]);
    let _ = std::fs::remove_file(&path2);
    assert_eq!(code2, 0, "{text2}");
    assert_eq!(
        json_bool(&text2, "convention_synthetic"),
        Some(true),
        "没显式 calibrated ⇒ 仍是未对拍：\n{text2}"
    );
}

#[test]
fn rejects_conflicting_or_malformed_arguments() {
    // --seed 与 --config 不能同时用（选支要全部解）
    let (code, text) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "N U T, 0, 0, 0",
        "--seed",
        "0,0,0,0,0,0",
    ]);
    assert_eq!(code, 2, "冲突参数必须是用法错：\n{text}");
    assert!(text.contains("--seed"), "{text}");

    // 构型串非法 ⇒ 明确报错，不静默
    let (code2, text2) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "X U T, 0, 0, 0",
    ]);
    assert_eq!(code2, 2, "{text2}");
    assert!(text2.contains("INVALID config"), "{text2}");

    // 约定文件缺字段 ⇒ 点名报错
    let path = std::env::temp_dir().join("rgx_convention_broken.json");
    std::fs::write(&path, r#"{"front": {"axis": 1, "threshold": 0.0}}"#).expect("write convention");
    let (code3, text3) = rgx(&[
        "kin",
        "ik",
        &fx("synth6-3d.def"),
        "--pose",
        POSE,
        "--config",
        "N U T, 0, 0, 0",
        "--convention",
        &path.to_string_lossy(),
    ]);
    let _ = std::fs::remove_file(&path);
    assert_eq!(code3, 2, "{text3}");
    assert!(text3.contains("up"), "报错要点名缺哪个字母：{text3}");
}
