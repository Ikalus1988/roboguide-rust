//! `rgx` JSON 输入边界 fail-closed 审计（`kin fk --tool` / `kin traj moves.json`）。
//!
//! 背景：旧 `parse_tool_transform` 用 `filter_map(n.as_f64())` 静默吞掉非数字元素
//! （`{"xyz":[1,2,3,"x"]}` 被当成 3 个数字接受）；旧 `parse_pose` 对可选 `w/p/r`
//! 用 `.unwrap_or(0.0)`，把**存在但类型错**的字段也静默当 0；旧 `parse_moves` 对
//! `term` 非字符串静默回落 `FINE`，对 `seconds`/`mm_per_s` 非数字静默当缺失（配合
//! 另一个合法速度字段即可绕过）。本测试用真实二进制钉住 fail-closed：
//! - 空文件 / 畸形 JSON / 缺字段 / 错类型 / NaN·Infinity 字面量 / 数值溢出（1e400）/ 超大时长；
//! - 全部 exit 非 0、stdout 无成功产物、stderr 可读、绝不 panic。

use std::path::{Path, PathBuf};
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
    let d = std::env::temp_dir().join(format!("rgx_input_audit_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn write_file(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, body).expect("write");
    p
}

fn no_panic(stderr: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("RUST_BACKTRACE"),
        "任何输入错都不得 panic：\n{stderr}"
    );
}

#[test]
fn kin_fk_tool_json_is_strict_fail_closed() {
    let dir = tmp_dir("tool");
    let model = fixture("synth6-3d.def");
    let valid = write_file(
        &dir,
        "valid_tool.json",
        r#"{"xyz":[10,20,30],"wpr":[0,0,0]}"#,
    );
    let (code, stdout, stderr) = rgx(&[
        "kin",
        "fk",
        &model,
        "--j",
        "0,0,0,0,0,0",
        "--tool",
        valid.to_str().expect("utf8"),
        "--json",
    ]);
    assert_eq!(code, 0, "合法 tool JSON 不应被拒：{stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["tool"]["xyz"], serde_json::json!([10.0, 20.0, 30.0]));

    let bad_cases: &[(&str, &str, &[&str])] = &[
        ("empty.json", "", &["not JSON"]),
        ("malformed.json", "{", &["not JSON"]),
        ("missing_xyz.json", r#"{"wpr":[0,0,0]}"#, &["needs", "xyz"]),
        ("missing_wpr.json", r#"{"xyz":[1,2,3]}"#, &["needs", "wpr"]),
        (
            "short_xyz.json",
            r#"{"xyz":[1,2],"wpr":[0,0,0]}"#,
            &["xyz", "3 numbers"],
        ),
        // 旧实现 filter_map 会把它静默收成 [1,2,3] ⇒ 必须红。
        (
            "extra_non_number.json",
            r#"{"xyz":[1,2,3,"extra"],"wpr":[0,0,0]}"#,
            &["xyz", "3 numbers"],
        ),
        (
            "wrong_type_in_3.json",
            r#"{"xyz":[1,"20",3],"wpr":[0,0,0]}"#,
            &["xyz", "finite number"],
        ),
        (
            "wrong_type_wpr.json",
            r#"{"xyz":[1,2,3],"wpr":{"x":0}}"#,
            &["needs"],
        ),
        (
            "nan_literal.json",
            r#"{"xyz":[NaN,0,0],"wpr":[0,0,0]}"#,
            &["not JSON"],
        ),
        (
            "inf_literal.json",
            r#"{"xyz":[Infinity,0,0],"wpr":[0,0,0]}"#,
            &["not JSON"],
        ),
        (
            "overflow_number.json",
            r#"{"xyz":[1e400,0,0],"wpr":[0,0,0]}"#,
            &["not JSON"],
        ),
    ];
    for (name, body, needles) in bad_cases {
        let p = write_file(&dir, name, body);
        let (code, stdout, stderr) = rgx(&[
            "kin",
            "fk",
            &model,
            "--j",
            "0,0,0,0,0,0",
            "--tool",
            p.to_str().expect("utf8"),
            "--json",
        ]);
        assert_ne!(
            code, 0,
            "[{name}] 非法 tool JSON 必须失败：{stdout}\n{stderr}"
        );
        assert!(
            stdout.trim().is_empty(),
            "[{name}] 失败时不得输出成功 JSON：{stdout}"
        );
        for needle in *needles {
            assert!(
                stderr.contains(needle),
                "[{name}] stderr 应含 '{needle}'：{stderr}"
            );
        }
        no_panic(&stderr);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kin_traj_moves_json_is_strict_fail_closed() {
    let dir = tmp_dir("moves");
    // 合法基线（合成夹具）仍须成功，确保新校验不误伤。
    let (code, stdout, stderr) = rgx(&["kin", "traj", &fixture("moves_synth.json"), "--dt", "10"]);
    assert_eq!(code, 0, "合法 moves.json 不应被拒：{stderr}\n{stdout}");
    assert!(stdout.contains("traj: moves=3 samples="), "{stdout}");

    let bad_cases: &[(&str, &str, &[&str])] = &[
        ("empty.json", "", &["INVALID"]),
        ("malformed.json", r#"{"moves":[}"#, &["INVALID"]),
        ("missing_moves.json", r#"{"foo":1}"#, &["moves"]),
        ("empty_moves.json", r#"{"moves":[]}"#, &["empty"]),
        (
            "missing_kind.json",
            r#"{"moves":[{"from":[0,0,0,0,0,0],"to":[1,0,0,0,0,0],"seconds":1}]}"#,
            &["kind"],
        ),
        (
            "unknown_kind.json",
            r#"{"moves":[{"kind":"Z","from":[0,0,0,0,0,0],"to":[1,0,0,0,0,0],"seconds":1}]}"#,
            &["unknown kind"],
        ),
        (
            "missing_from.json",
            r#"{"moves":[{"kind":"J","to":[1,0,0,0,0,0],"seconds":1}]}"#,
            &["from"],
        ),
        (
            "missing_to.json",
            r#"{"moves":[{"kind":"L","from":{"x":0,"y":0,"z":0},"mm_per_s":100}]}"#,
            &["to"],
        ),
        (
            "missing_via.json",
            r#"{"moves":[{"kind":"C","from":{"x":0,"y":0,"z":0},"to":{"x":1,"y":0,"z":0},"mm_per_s":100}]}"#,
            &["via"],
        ),
        (
            "short_joints.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0],"to":[1,0,0,0,0,0],"seconds":1}]}"#,
            &["6 values"],
        ),
        (
            "non_number_joint.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[1,0,0,0,0,"x"],"seconds":1}]}"#,
            &["finite number"],
        ),
        // 旧实现 `.unwrap_or(0.0)` 会把类型错的 w 静默当 0 ⇒ 必须红。
        (
            "pose_w_wrong_type.json",
            r#"{"moves":[{"kind":"L","from":{"x":0,"y":0,"z":0,"w":"bad"},"to":{"x":10,"y":0,"z":0},"mm_per_s":100}]}"#,
            &["'w' must be a finite number"],
        ),
        // 旧实现 and_then(as_str).unwrap_or("FINE") 会把数字 term 静默当 FINE ⇒ 必须红。
        (
            "term_wrong_type.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[10,0,0,0,0,0],"seconds":1.0,"term":123}]}"#,
            &["'term' must be a string"],
        ),
        // 旧实现对非数字 seconds 静默当缺失，凭 mm_per_s 通过 ⇒ 必须红。
        (
            "seconds_wrong_type.json",
            r#"{"moves":[{"kind":"L","from":{"x":0,"y":0,"z":0},"to":{"x":10,"y":0,"z":0},"seconds":"bad","mm_per_s":100}]}"#,
            &["'seconds' must be a finite number"],
        ),
        // 旧实现对非数字 mm_per_s 静默当缺失，凭 seconds 通过 ⇒ 必须红。
        (
            "mm_per_s_wrong_type.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[10,0,0,0,0,0],"seconds":1.0,"mm_per_s":"bad"}]}"#,
            &["'mm_per_s' must be a finite number"],
        ),
        (
            "both_speeds.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[10,0,0,0,0,0],"seconds":1.0,"mm_per_s":100}]}"#,
            &["exactly one"],
        ),
        (
            "no_speed.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[10,0,0,0,0,0]}]}"#,
            &["exactly one"],
        ),
        (
            "nan_literal.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[NaN,0,0,0,0,0],"seconds":1}]}"#,
            &["INVALID"],
        ),
        (
            "inf_literal.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[Infinity,0,0,0,0,0],"seconds":1}]}"#,
            &["INVALID"],
        ),
        (
            "overflow_number.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[1e400,0,0,0,0,0],"seconds":1}]}"#,
            &["INVALID", "out of range"],
        ),
        // 超大但有限（1e308 秒）：JSON 能过，采样前必须 fail-closed 报 non-finite，不得 panic/假绿。
        (
            "huge_seconds.json",
            r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[10,0,0,0,0,0],"seconds":1e308}]}"#,
            &["non-finite"],
        ),
    ];
    for (name, body, needles) in bad_cases {
        let p = write_file(&dir, name, body);
        let (code, stdout, stderr) = rgx(&["kin", "traj", p.to_str().expect("utf8"), "--dt", "10"]);
        assert_ne!(
            code, 0,
            "[{name}] 非法 moves JSON 必须失败：{stdout}\n{stderr}"
        );
        assert!(
            !stdout.contains("\"t_s\""),
            "[{name}] 失败时不得输出采样 JSONL：{stdout}"
        );
        for needle in *needles {
            assert!(
                stderr.contains(needle),
                "[{name}] stderr 应含 '{needle}'：{stderr}"
            );
        }
        no_panic(&stderr);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
