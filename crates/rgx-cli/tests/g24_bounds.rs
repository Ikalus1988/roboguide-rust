//! `rgx g24` 数值边界与 JSON 清洗回归（离线）。
//!
//! 反假绿要点：
//! - 双引号字符串内的 `NaN`（如帧名 `"UF:NaN-JIG"`）必须逐字保留，只有字符串外的
//!   裸 `NaN` / `±Infinity` 才转成 `null` 并以 `PARTIAL`（不可比）计，绝不能算 `OK`；
//! - 同名重复帧显式报错，不静默覆写；
//! - `gate_mm` / `gate_deg` 拒绝 NaN/Inf/负值（退出码 3），非负零值仍可用。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn tmpdir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-g24-bounds-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir tmp");
    dir
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).expect("write fixture");
}

fn run_g24(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("g24")
        .args(args)
        .output()
        .expect("spawn rgx g24")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn frame_by_name<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["frames"]
        .as_array()
        .expect("frames array")
        .iter()
        .find(|f| f["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("missing frame {name} in {report}"))
}

#[test]
fn mixed_nan_infinity_and_string_tokens_are_sanitized_only_outside_strings() {
    let dir = tmpdir("mixed");
    let ours = dir.join("ours.json");
    let rg = dir.join("rg.json");
    let report_path = dir.join("report.json");

    // 字符串里的 NaN / Infinity / -Infinity 是名字与说明的一部分，必须原样保留；
    // 数值里的裸 NaN / Infinity / -Infinity 必须被清洗成 null ⇒ PARTIAL。
    write(
        &ours,
        r#"{
  "schema": "rgx/g24-frames/v0.1",
  "frames": [
    {"name": "UF:NaN-JIG", "note": "keep NaN Infinity -Infinity", "xyzwpr": [0, 0, NaN, 0, 0, 0]},
    {"name": "UF:INF", "xyzwpr": [0, 0, Infinity, 0, 0, 0]},
    {"name": "UF:NEGINF", "xyzwpr": [1, 2, -Infinity, 0, 0, 0]},
    {"name": "UF:OK", "xyzwpr": [1, 2, 3, 0, 0, 0]}
  ]
}"#,
    );
    write(
        &rg,
        r#"{
  "schema": "rgx/g24-frames/v0.1",
  "frames": [
    {"name": "UF:NaN-JIG", "xyzwpr": [0, 0, NaN, 0, 0, 0]},
    {"name": "UF:INF", "xyzwpr": [0, 0, Infinity, 0, 0, 0]},
    {"name": "UF:NEGINF", "xyzwpr": [1, 2, -Infinity, 0, 0, 0]},
    {"name": "UF:OK", "xyzwpr": [1, 2, 3, 0, 0, 0]}
  ]
}"#,
    );

    let out = run_g24(&[
        "interop",
        "--ours",
        ours.to_str().expect("utf8 path"),
        "--rg",
        rg.to_str().expect("utf8 path"),
        "--gate-mm",
        "0.5",
        "--gate-deg",
        "0.1",
        "--json",
        report_path.to_str().expect("utf8 path"),
    ]);
    let err = stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(2),
        "PARTIAL frames ⇒ INCOMPLETE (exit 2); stderr={err}"
    );
    let text = stdout(&out);
    assert!(
        text.contains("UF:NaN-JIG"),
        "stdout must keep frame name: {text}"
    );
    assert!(
        !text.contains("UF:null-JIG"),
        "string NaN must not be rewritten: {text}"
    );

    let report_text = std::fs::read_to_string(&report_path).expect("read report");
    let report: Value = serde_json::from_str(&report_text).expect("report must be valid JSON");
    assert_eq!(report["verdict"], "INCOMPLETE", "{report}");
    assert_eq!(
        report["frames"].as_array().expect("frames").len(),
        4,
        "{report}"
    );
    let nan_jig = frame_by_name(&report, "UF:NaN-JIG");
    assert_eq!(nan_jig["status"], "PARTIAL", "{nan_jig}");
    assert!(nan_jig.get("d_mm").is_none(), "{nan_jig}");
    for name in ["UF:INF", "UF:NEGINF"] {
        let frame = frame_by_name(&report, name);
        assert_eq!(frame["status"], "PARTIAL", "{name}: {frame}");
        assert_ne!(frame["status"], "OK");
    }
    let ok = frame_by_name(&report, "UF:OK");
    assert_eq!(ok["status"], "OK", "{ok}");
    assert_eq!(ok["d_mm"], 0.0);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn merge_keeps_string_tokens_and_fills_after_bare_nan_sanitize() {
    let dir = tmpdir("merge");
    let layout = dir.join("layout.json");
    let controller = dir.join("controller.json");
    let merged = dir.join("merged.json");

    write(
        &layout,
        r#"{
  "frames": [
    {
      "name": "UF:NaN-JIG",
      "frame_num": 1,
      "note": "keep NaN Infinity -Infinity",
      "xyzwpr": [1, 2, NaN, 4, 5, 6]
    }
  ]
}"#,
    );
    write(
        &controller,
        r#"{"1": {"X": 1, "Y": 2, "Z": 3, "W": 4, "P": 5, "R": 6}}"#,
    );

    let out = run_g24(&[
        "merge",
        "--layout",
        layout.to_str().expect("utf8 path"),
        "--controller",
        controller.to_str().expect("utf8 path"),
        "--out",
        merged.to_str().expect("utf8 path"),
    ]);
    let err = stderr(&out);
    assert!(out.status.success(), "merge failed: {err}");
    let text = std::fs::read_to_string(&merged).expect("read merged");
    let doc: Value = serde_json::from_str(&text).expect("merged valid JSON");
    let frame = &doc["frames"][0];
    assert_eq!(frame["name"], "UF:NaN-JIG");
    assert_eq!(frame["note"], "keep NaN Infinity -Infinity");
    let pose = frame["xyzwpr"].as_array().expect("xyzwpr");
    let nums: Vec<f64> = pose
        .iter()
        .map(|v| v.as_f64().expect("finite merged component"))
        .collect();
    assert_eq!(nums, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_frame_names_are_explicit_errors_not_silent_overwrites() {
    let dir = tmpdir("duplicates");
    let clean = dir.join("clean.json");
    let dup = dir.join("dup.json");
    write(
        &clean,
        r#"{"frames":[{"name":"DUP","xyzwpr":[0,0,0,0,0,0]}]}"#,
    );
    write(
        &dup,
        r#"{"frames":[
            {"name":"DUP","xyzwpr":[0,0,0,0,0,0]},
            {"name":"DUP","xyzwpr":[9,0,0,0,0,0]}
        ]}"#,
    );

    for (ours, rg) in [(&dup, &clean), (&clean, &dup)] {
        let out = run_g24(&[
            "interop",
            "--ours",
            ours.to_str().expect("utf8 path"),
            "--rg",
            rg.to_str().expect("utf8 path"),
        ]);
        let err = stderr(&out);
        assert_eq!(
            out.status.code(),
            Some(3),
            "duplicate must be input error: {err}"
        );
        assert!(err.contains("DUP") && err.contains("重复"), "{err}");
        assert!(!stdout(&out).contains("verdict: PASS"), "{}", stdout(&out));
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn non_finite_or_negative_gates_rejected_but_zero_gate_allowed() {
    let dir = tmpdir("gates");
    let a = dir.join("a.json");
    let b = dir.join("b.json");
    write(&a, r#"{"frames":[{"name":"F","xyzwpr":[0,0,0,0,0,0]}]}"#);
    write(&b, r#"{"frames":[{"name":"F","xyzwpr":[0,0,0,0,0,0]}]}"#);

    let bad_cases: [(&str, &str, &str); 4] = [
        ("--gate-mm", "NaN", "gate_mm"),
        ("--gate-deg", "Infinity", "gate_deg"),
        ("--gate-mm", "-0.5", "gate_mm"),
        ("--gate-deg", "-0.1", "gate_deg"),
    ];
    for (flag, value, expected_field) in bad_cases {
        let out = run_g24(&[
            "interop",
            "--ours",
            a.to_str().expect("utf8 path"),
            "--rg",
            b.to_str().expect("utf8 path"),
            flag,
            value,
        ]);
        let err = stderr(&out);
        assert_eq!(
            out.status.code(),
            Some(3),
            "{flag} {value} must be rejected; stderr={err}"
        );
        assert!(
            err.contains("FAIL") && err.contains(expected_field),
            "{flag} {value}: {err}"
        );
    }

    let out = run_g24(&[
        "interop",
        "--ours",
        a.to_str().expect("utf8 path"),
        "--rg",
        b.to_str().expect("utf8 path"),
        "--gate-mm",
        "0",
        "--gate-deg",
        "0",
    ]);
    assert!(
        out.status.success(),
        "zero gates with identical frames must PASS; stderr={}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("PASS"), "{}", stdout(&out));

    let _ = std::fs::remove_dir_all(&dir);
}
