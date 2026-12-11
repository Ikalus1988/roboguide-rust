//! `rgx reach --json` 的机器可读契约（自动对拍脚本就靠这个）。
//!
//! 两条判据都来自实查踩到的坑（2026-12-08）：
//! 1. `--limits-file` + `--json` 同用时，人读的 `limits: ...` 曾经打到 **stdout**，
//!    直接把 JSON 文档打坏；
//! 2. 只给 `reachable` 布尔时，「够得着但超限位」与「FK 本身失败」在 JSON 里都是 null，
//!    机器分不出原因 ⇒ 必须有显式 `verdict` 字符串。

use std::path::PathBuf;
use std::process::Command;

fn fx(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn reach_json(poses: &str) -> (i32, serde_json::Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            poses,
            "--limits-file",
            &fx("limits_synth6.json"),
            "--json",
        ])
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON 文档（人读行只能走 stderr）：{e}\nstdout={stdout}")
    });
    (code, v, stderr)
}

#[test]
fn limits_file_with_json_keeps_stdout_pure() {
    // 位姿按 FANUC 字母给：`500,0,400,0,0,180` = 绕 Z 翻 180（2026-12-12 前写成
    // `...,180,0,0`，因为旧代码把 `w` 当绕 Z 的角）。同一条物理位姿，只是字母正过来。
    let (code, v, stderr) = reach_json("500,0,400,0,0,180");
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stderr.contains("limits:"),
        "人读提示应改走 stderr：{stderr}"
    );
    assert_eq!(v["limits_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert!(
        ["reachable", "unreachable", "outside_limits", "fk_error"]
            .contains(&p["verdict"].as_str().unwrap_or("")),
        "verdict 必须是四种显式字符串之一：{p}"
    );
    assert!(p["reachable"].is_boolean(), "reachable 仍保留布尔：{p}");
}

#[test]
fn far_point_is_unreachable_not_null() {
    let (code, v, stderr) = reach_json("9000,0,400,180,0,0");
    // 有不可达点 ⇒ 退出码 1（既有口径，别为了测试改成 0）
    assert_eq!(code, 1, "stderr={stderr}");
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("unreachable"));
    // 差得远要有残差数字（不能是 null）——否则机器分不清「差多远」
    assert!(
        p["best_pos_mm"].as_f64().is_some(),
        "不可达点应给出残差：{p}"
    );
}
