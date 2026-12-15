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

// ---- 耦合限位（J2+J3 窗口）接进 `rgx reach`（2026-12-15）----
// 位姿 `500,0,400,0,0,180` 在 synth6 上可达，解 J2+J3 = 9.83 + (-29.26) = -19.43。

fn write_coupling_limits(min: f64, max: f64) -> String {
    let path = std::env::temp_dir().join(format!(
        "rgx_coupling_limits_{}_{}.json",
        min as i64, max as i64
    ));
    let body = format!(
        r#"{{"SYNTH 6AX":{{"joints":[[-180,180],[-180,180],[-180,180],[-180,180],[-180,180],[-180,180]],"couplings":[{{"coeffs":{{"j2":1.0,"j3":1.0}},"min":{min},"max":{max},"source":"test fixture"}}],"source":"test fixture"}}}}"#
    );
    std::fs::write(&path, body).expect("write temp limits");
    path.to_string_lossy().replace('\\', "/")
}

fn reach_json_with_limits(poses: &str, limits: &str) -> (i32, serde_json::Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            poses,
            "--limits-file",
            limits,
            "--json",
        ])
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("bad --json: {e}\nstdout={stdout}\nstderr={stderr}"));
    (code, v, stderr)
}

#[test]
fn coupling_window_inside_keeps_point_reachable() {
    // 旧实现（不接耦合）也会返回 reachable —— 这条钉住「接上以后窗内仍可达」。
    let limits = write_coupling_limits(-30.0, 10.0); // 含 -19.43
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(v["couplings_applied"], serde_json::json!(true));
    assert_eq!(v["limits_applied"], serde_json::json!(true));
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));
}

#[test]
fn coupling_window_outside_is_not_reachable() {
    // 未带耦合的基线：同一点旧行为=reachable（证「旧实现必红」）。
    let limits = fx("limits_synth6.json");
    let (code, v, _) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0);
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));

    // 把 J2+J3 窗口锁在 [0,10]（不含 -19.43）⇒ 解全被筛掉 ⇒ 非可达。
    let limits = write_coupling_limits(0.0, 10.0);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(v["couplings_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("outside_limits"));
}

// ---- 接受面包络（folded/extended 边界）接进 `rgx reach`（2026-12-15）----
// 边界值由已测接受面端点提供；代码只做可选筛选，不改标定/单轴阈值。

fn write_acceptance_limits(surface: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "rgx_acceptance_limits_{}_{}.json",
        std::process::id(),
        surface.len()
    ));
    let body = format!(
        r#"{{"SYNTH 6AX":{{"joints":[[-180,180],[-180,180],[-180,180],[-180,180],[-180,180],[-180,180]],"acceptance":{surface},"source":"test fixture"}}}}"#
    );
    std::fs::write(&path, body).expect("write temp limits");
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn acceptance_surface_inside_keeps_point_reachable() {
    let limits = write_acceptance_limits(
        r#"{"min_j2_plus_j3": -100.0, "max_wrist_x_mm": 100000.0, "source": "test fixture"}"#,
    );
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(v["acceptance_applied"], serde_json::json!(true));
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));
}

#[test]
fn acceptance_surface_outside_is_outside_limits_not_reachable() {
    // folded 下界锁到 1e6（全部解被筛掉）⇒ outside_limits
    let limits =
        write_acceptance_limits(r#"{"min_j2_plus_j3": 1000000.0, "source": "test fixture"}"#);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(v["acceptance_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("outside_limits"));

    // extended 上界锁到 -1e9（全部解被筛掉）⇒ outside_limits
    let limits =
        write_acceptance_limits(r#"{"max_wrist_x_mm": -1000000000.0, "source": "test fixture"}"#);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(
        v["points"][0]["verdict"],
        serde_json::json!("outside_limits")
    );
}
