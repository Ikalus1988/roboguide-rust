//! `rgx g24` 数值边界与 JSON 清洗回归（离线）。
//!
//! 反假绿要点：
//! - 双引号字符串内的 `NaN`（如帧名 `"UF:NaN-JIG"`）必须逐字保留，只有字符串外的
//!   裸 `NaN` / `±Infinity` 才转成 `null` 并以 `PARTIAL`（不可比）计，绝不能算 `OK`；
//! - 同名重复帧显式报错，不静默覆写；
//! - `gate_mm` / `gate_deg` 拒绝 NaN/Inf/负值（退出码 3），非负零值仍可用。
//! - `merge --tol` 拒绝 NaN/Inf/负值（否则 `delta > tol` 恒假 ⇒ 差异被放过 ⇒ 假绿）；
//! - `merge` 的布局层帧名必须唯一且非空；
//! - `merge --out` / `interop --json` 原子落盘：失败保留旧字节、不留临时文件。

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

/// 目录里的文件名（排序）。
fn dir_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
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

// ---------------------------------------------------------------- issue #172

/// `--tol` 必须是非负有限数：NaN/±inf 会让冲突判定恒假（假绿），负容差无意义。
/// 非法值必须在**读取输入之前**就 exit 3，且不写盘。
#[test]
fn merge_tol_must_be_finite_and_non_negative() {
    let dir = tmpdir("tol");
    let layout = dir.join("layout.json");
    let controller = dir.join("controller.json");
    let merged = dir.join("merged.json");
    write(
        &layout,
        r#"{"frames":[
            {"name":"A","frame_num":1,"xyzwpr":[1,2,3,0,0,0]},
            {"name":"B","frame_num":2,"xyzwpr":[4,5,6,0,0,0]}
        ]}"#,
    );
    write(
        &controller,
        r#"{"1":{"X":1,"Y":2,"Z":3,"W":0,"P":0,"R":0},"2":{"X":4,"Y":5,"Z":6,"W":0,"P":0,"R":0}}"#,
    );

    for bad in [
        "NaN", "nan", "inf", "Infinity", "-inf", "-1", "-0.5", "abc", "",
    ] {
        // 预先放一份旧内容：非法 --tol 时旧文件必须原样保留。
        write(&merged, "old bytes\n");
        let out = run_g24(&[
            "merge",
            "--layout",
            layout.to_str().expect("utf8 path"),
            "--controller",
            controller.to_str().expect("utf8 path"),
            "--out",
            merged.to_str().expect("utf8 path"),
            "--tol",
            bad,
        ]);
        let err = stderr(&out);
        assert_eq!(
            out.status.code(),
            Some(3),
            "--tol {bad} 必须被拒（exit 3）；stderr={err}"
        );
        assert!(
            err.contains("--tol"),
            "--tol {bad} 的错误必须点名 --tol：{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&merged).expect("read merged"),
            "old bytes\n",
            "--tol {bad} 时不得写盘，旧文件必须原样保留"
        );
    }

    // 非法 --tol 必须在读输入之前就拒（即使输入路径根本不存在）。
    let out = run_g24(&[
        "merge",
        "--layout",
        "/nonexistent/layout.json",
        "--controller",
        "/nonexistent/controller.json",
        "--out",
        merged.to_str().expect("utf8 path"),
        "--tol",
        "NaN",
    ]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(3), "stderr={err}");
    assert!(err.contains("--tol"), "{err}");
    assert!(
        !err.contains("nonexistent"),
        "--tol 非法时不得先去读输入：{err}"
    );

    // tol=0 合法（且两侧完全一致 ⇒ 合并成功）。
    let out = run_g24(&[
        "merge",
        "--layout",
        layout.to_str().expect("utf8 path"),
        "--controller",
        controller.to_str().expect("utf8 path"),
        "--out",
        merged.to_str().expect("utf8 path"),
        "--tol",
        "0",
    ]);
    let err = stderr(&out);
    assert!(out.status.success(), "tol=0 必须可用：{err}");
    assert!(stdout(&out).contains("merged frames=2"), "{}", stdout(&out));

    let _ = std::fs::remove_dir_all(&dir);
}

/// 布局层同名重复帧（或空名）必须报错，且不得进入 `merged.json`。
#[test]
fn merge_rejects_duplicate_and_empty_layout_frame_names() {
    let dir = tmpdir("dup-layout");
    let controller = dir.join("controller.json");
    let merged = dir.join("merged.json");
    write(
        &controller,
        r#"{"1":{"X":1,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
    );

    let dup = dir.join("dup.json");
    write(
        &dup,
        r#"{"frames":[
            {"name":"DUP","frame_num":1,"xyzwpr":[1,2,3,0,0,0]},
            {"name":"DUP","frame_num":1,"xyzwpr":[9,2,3,0,0,0]}
        ]}"#,
    );
    let empty = dir.join("empty.json");
    write(
        &empty,
        r#"{"frames":[{"name":"","frame_num":1,"xyzwpr":[1,2,3,0,0,0]}]}"#,
    );

    for (layout, expect) in [(&dup, "重复"), (&empty, "空名")] {
        write(&merged, "old bytes\n");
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
        assert_eq!(
            out.status.code(),
            Some(3),
            "{} 帧名必须被拒（exit 3）；stderr={err}",
            layout.display()
        );
        assert!(
            err.contains(expect),
            "{} 帧名必须被拒（期望 {expect}）：{err}",
            layout.display()
        );
        assert_eq!(
            std::fs::read_to_string(&merged).expect("read merged"),
            "old bytes\n",
            "{} 帧名非法时不得写盘",
            layout.display()
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// `merge --out` 原子落盘：成功时替换目标、目录里不留临时文件；目标是目录时先拒。
#[test]
fn merge_out_is_published_atomically_without_temp_leftovers() {
    let dir = tmpdir("atomic-merge");
    let layout = dir.join("layout.json");
    let controller = dir.join("controller.json");
    let merged = dir.join("merged.json");
    write(
        &layout,
        r#"{"frames":[{"name":"A","frame_num":1,"xyzwpr":[1,2,NaN,0,0,0]}]}"#,
    );
    write(
        &controller,
        r#"{"1":{"X":1,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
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
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&merged).expect("read merged"))
        .expect("merged valid JSON");
    assert_eq!(doc["schema"], "rgx/g24-frames/v0.1", "{doc}");
    let entries = dir_entries(&dir);
    assert_eq!(
        entries,
        vec![
            "controller.json".to_string(),
            "layout.json".to_string(),
            "merged.json".to_string()
        ],
        "落盘后不得有临时文件残留：{entries:?}"
    );

    // 目标是目录 ⇒ 先拒（不写任何字节）。
    let dir_target = dir.join("target-dir");
    std::fs::create_dir_all(&dir_target).expect("mkdir");
    let out = run_g24(&[
        "merge",
        "--layout",
        layout.to_str().expect("utf8 path"),
        "--controller",
        controller.to_str().expect("utf8 path"),
        "--out",
        dir_target.to_str().expect("utf8 path"),
    ]);
    let err = stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(3),
        "目标是目录必须被拒；stderr={err}"
    );
    assert!(err.contains("不是常规文件"), "{err}");
    assert!(dir_target.is_dir(), "目录目标必须原样保留");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `interop --json` 原子落盘：成功时写出报告、目录里不留临时文件。
#[test]
fn interop_json_is_published_atomically_without_temp_leftovers() {
    let dir = tmpdir("atomic-interop");
    let a = dir.join("ours.json");
    let b = dir.join("rg.json");
    let report = dir.join("report.json");
    write(&a, r#"{"frames":[{"name":"A","xyzwpr":[0,0,0,0,0,0]}]}"#);
    write(&b, r#"{"frames":[{"name":"A","xyzwpr":[0,0,0,0,0,0]}]}"#);

    let out = run_g24(&[
        "interop",
        "--ours",
        a.to_str().expect("utf8 path"),
        "--rg",
        b.to_str().expect("utf8 path"),
        "--json",
        report.to_str().expect("utf8 path"),
    ]);
    let err = stderr(&out);
    assert!(out.status.success(), "interop failed: {err}");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&report).expect("read report"))
        .expect("report valid JSON");
    assert_eq!(doc["verdict"], "PASS", "{doc}");
    let entries = dir_entries(&dir);
    assert_eq!(
        entries,
        vec![
            "ours.json".to_string(),
            "report.json".to_string(),
            "rg.json".to_string()
        ],
        "落盘后不得有临时文件残留：{entries:?}"
    );

    // 目标是目录 ⇒ 先拒。
    let dir_target = dir.join("report-dir");
    std::fs::create_dir_all(&dir_target).expect("mkdir");
    let out = run_g24(&[
        "interop",
        "--ours",
        a.to_str().expect("utf8 path"),
        "--rg",
        b.to_str().expect("utf8 path"),
        "--json",
        dir_target.to_str().expect("utf8 path"),
    ]);
    let err = stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(3),
        "目标是目录必须被拒；stderr={err}"
    );
    assert!(err.contains("不是常规文件"), "{err}");
    assert!(dir_target.is_dir(), "目录目标必须原样保留");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `merge` 的控制器层 JSON 必须 fail-closed：顶层非对象/空对象/坏帧号/坏条目/
/// 缺分量/错类型/NaN·Infinity 字面量/null/1e400 溢出一律 exit 3，且旧输出文件字节不动。
#[test]
fn merge_rejects_malformed_controller_layer_fail_closed() {
    let dir = tmpdir("bad-controller");
    let layout = dir.join("layout.json");
    let controller = dir.join("controller.json");
    let merged = dir.join("merged.json");
    write(
        &layout,
        r#"{"frames":[{"name":"JIG01","frame_num":1,"xyzwpr":[1,2,3,0,null,0]}]}"#,
    );
    let cases: &[(&str, &str)] = &[
        ("empty-file", ""),
        ("malformed-json", "{"),
        ("top-level-array", "[1,2,3]"),
        ("top-level-scalar", "\"oops\""),
        ("top-level-null", "null"),
        ("empty-object", "{}"),
        (
            "bad-frame-key",
            r#"{"frame1":{"X":1,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        (
            "negative-frame-key",
            r#"{"-1":{"X":1,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        ("non-object-entry", r#"{"1":[1,2,3,0,0,0]}"#),
        (
            "missing-component",
            r#"{"1":{"X":1,"Y":2,"Z":3,"W":0,"P":0}}"#,
        ),
        (
            "wrong-type-component",
            r#"{"1":{"X":"bad","Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        (
            "nan-literal",
            r#"{"1":{"X":NaN,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        (
            "infinity-literal",
            r#"{"1":{"X":Infinity,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        (
            "null-component",
            r#"{"1":{"X":null,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
        (
            "overflow-component",
            r#"{"1":{"X":1e400,"Y":2,"Z":3,"W":0,"P":0,"R":0}}"#,
        ),
    ];
    for (name, body) in cases {
        write(&controller, body);
        write(&merged, "old bytes\n");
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
        assert_eq!(
            out.status.code(),
            Some(3),
            "[{name}] 控制器层坏 JSON 必须 exit 3：stdout={} stderr={err}",
            stdout(&out)
        );
        assert!(err.contains("FAIL"), "[{name}] stderr 应带 FAIL：{err}");
        assert!(
            !stdout(&out).contains("merged frames="),
            "[{name}] 失败不得打印 merged 成功摘要：{}",
            stdout(&out)
        );
        assert_eq!(
            std::fs::read_to_string(&merged).expect("read merged"),
            "old bytes\n",
            "[{name}] 失败时旧目标字节必须保留"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
