//! T18：`rgx kin selrate` 容差参数边界 + 样本 JSONL 严格解析的对抗用例。
//!
//! 两类反假绿：
//! 1. CLI 数值参数不能再静默接受 `NaN`/`±inf`/`1e999`/负容差/`--min-rate > 1`；
//!    坏参数必须 exit 2、stdout 无结果 JSON；
//! 2. 样本 JSONL 的 `j_deg`/`target_j_deg`/`xyzwpr_f2`/`id`/`arrived`/`cfg`
//!    坏形不能再被 `filter_map` 静默丢元素、静默 `None` 或回落 `lineN`，
//!    必须 Err 含 `path:line` 与字段名、exit 2、无 `pass`/`model_gate_pass` 假结论。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn combined(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn rgx(args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let mut p = std::env::temp_dir();
        p.push(format!(
            "rgx-selrate-bounds-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create temp dir");
        TempDir(p)
    }

    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, content).expect("write temp fixture");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn synth_first_line() -> String {
    std::fs::read_to_string(fixture("selrate_synth.jsonl"))
        .expect("synth fixture")
        .lines()
        .next()
        .expect("first row")
        .to_string()
}

fn synth_first_row() -> Value {
    serde_json::from_str(&synth_first_line()).expect("valid first row json")
}

fn write_row(dir: &TempDir, name: &str, row: &Value) -> PathBuf {
    dir.write(name, &format!("{}\n", row))
}

fn parse_single_json(run: &Run) -> Value {
    let text = run.stdout.trim();
    serde_json::from_str::<Value>(text)
        .unwrap_or_else(|e| panic!("stdout must be a single valid JSON object: {e}\n{text}"))
}

fn assert_no_result_json(run: &Run) {
    assert!(
        run.stdout.trim().is_empty(),
        "坏输入不得在 stdout 输出结果/半截 JSON：\n{}",
        run.stdout
    );
    let combined = run.combined();
    assert!(
        !combined.contains("model_gate_pass") && !combined.contains("\"pass\""),
        "坏输入不得产生 pass/model_gate_pass 结论：\n{combined}"
    );
}

fn selrate_with_samples(samples: &Path, extra: &[&str]) -> Run {
    let samples = samples.to_string_lossy().to_string();
    let model = fx("synth6-3d.def");
    let mut args = vec![
        "kin",
        "selrate",
        "--samples",
        samples.as_str(),
        "--model",
        model.as_str(),
    ];
    args.extend_from_slice(extra);
    rgx(&args)
}

fn assert_bad_content(tag: &str, content: &str, line: usize, tokens: &[&str]) {
    let dir = TempDir::new(tag);
    let path = dir.write("samples.jsonl", content);
    let run = selrate_with_samples(&path, &["--json"]);
    assert_no_result_json(&run);
    assert_eq!(
        run.code,
        2,
        "[{tag}] 坏样本必须 exit 2：\n{}",
        run.combined()
    );
    let stderr = &run.stderr;
    let loc = format!("{}:{line}", path.display());
    assert!(
        stderr.contains(&loc),
        "[{tag}] stderr 必须含 {loc}：\n{stderr}"
    );
    for token in tokens {
        assert!(
            stderr.contains(token),
            "[{tag}] stderr 必须含字段/原因 `{token}`：\n{stderr}"
        );
    }
}

fn assert_bad_second_row(tag: &str, bad_line: &str, tokens: &[&str]) {
    let content = format!("{}\n{}\n", synth_first_line(), bad_line);
    assert_bad_content(tag, &content, 2, tokens);
}

// ───────────────────────── 1. 容差/比率参数边界 ─────────────────────────

#[test]
fn bad_tolerance_and_rate_flags_exit_2_without_result_json() {
    let samples = fx("selrate_synth.jsonl");
    let model = fx("synth6-3d.def");
    let cases: &[(&str, &str, &str)] = &[
        ("--joint-tol", "NaN", "finite"),
        ("--joint-tol", "inf", "finite"),
        ("--joint-tol", "-0.1", "range"),
        ("--pos-tol", "inf", "finite"),
        ("--pos-tol", "-1", "range"),
        ("--pos-tol", "abc", "finite"),
        ("--min-rate", "NaN", "finite"),
        ("--min-rate", "inf", "finite"),
        ("--min-rate", "1.5", "[0,1]"),
        ("--min-rate", "-0.1", "[0,1]"),
        ("--model-tol-mm", "1e999", "finite"),
        ("--model-tol-mm", "-0.1", "range"),
        ("--model-tol-deg", "NaN", "finite"),
        ("--model-tol-deg", "-1", "range"),
    ];
    for (flag, val, hint) in cases {
        let run = rgx(&[
            "kin",
            "selrate",
            "--samples",
            &samples,
            "--model",
            &model,
            "--json",
            flag,
            val,
        ]);
        assert_no_result_json(&run);
        assert_eq!(
            run.code,
            2,
            "{flag} {val} 必须 exit 2：\n{}",
            run.combined()
        );
        assert!(
            run.stderr.contains(flag),
            "{flag} 错误必须点名 flag：\n{}",
            run.stderr
        );
        assert!(
            run.stderr.contains(hint),
            "{flag} {val} 错误必须提示 {hint}：\n{}",
            run.stderr
        );
    }
}

#[test]
fn legal_tolerances_and_default_paths_are_unchanged() {
    let samples = fx("selrate_synth.jsonl");
    let model = fx("synth6-3d.def");

    // 默认路径：一致率不足 1 ⇒ 退出 1，但 stdout 是单一合法 JSON。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &samples,
        "--model",
        &model,
        "--json",
    ]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["pass"], Value::Bool(false));
    assert_eq!(v["model_gate_pass"], Value::Bool(true));

    // 合法小数与 0：不因边界校验误伤；--min-rate 0 仍通过。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &samples,
        "--model",
        &model,
        "--joint-tol",
        "0.5",
        "--pos-tol",
        "1.0",
        "--model-tol-mm",
        "0.1",
        "--model-tol-deg",
        "0.01",
        "--min-rate",
        "0",
        "--json",
    ]);
    assert_eq!(run.code, 0, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["pass"], Value::Bool(true));

    // 0 容差也合法（解析层面不得当坏输入）；--min-rate 0 保证即使零命中也不退出 2。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &samples,
        "--model",
        &model,
        "--joint-tol",
        "0",
        "--pos-tol",
        "0",
        "--model-tol-mm",
        "0",
        "--model-tol-deg",
        "0",
        "--min-rate",
        "0",
        "--json",
    ]);
    assert_eq!(run.code, 0, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["pass"], Value::Bool(true));
}

// ───────────────────────── 2. JSONL 严格解析 ─────────────────────────

#[test]
fn j_deg_bad_shapes_are_rejected_with_location_and_field() {
    // 旧 filter_map 会把字符串丢掉后留下 6 个数 ⇒ 静默接受。
    assert_bad_second_row(
        "jdeg-len7-string",
        r#"{"id":"BAD","j_deg":[0,0,0,0,0,0,"x"],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#,
        &["j_deg"],
    );
    // 长度 6 但含非数字 / null / bool。
    for (tag, elem) in [("string", "\"0\""), ("null", "null"), ("bool", "true")] {
        let bad = format!(
            r#"{{"id":"BAD","j_deg":[0,0,0,0,0,{elem}],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}}"#
        );
        assert_bad_second_row(&format!("jdeg-{tag}"), &bad, &["j_deg"]);
    }
    // 非数组 / 缺字段。
    assert_bad_second_row(
        "jdeg-nonarray",
        r#"{"id":"BAD","j_deg":"0,0,0,0,0,0","xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#,
        &["j_deg"],
    );
    assert_bad_second_row(
        "jdeg-missing",
        r#"{"id":"BAD","xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":false}"#,
        &["j_deg"],
    );
    assert_bad_second_row(
        "jdeg-missing-arrived",
        r#"{"id":"BAD","xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#,
        &["j_deg", "target_j_deg"],
    );
}

#[test]
fn target_j_deg_bad_shapes_are_rejected_even_as_optional_field() {
    for (tag, target) in [
        ("nonarray", "\"bad\""),
        ("len5", "[0,0,0,0,0]"),
        ("len7", "[0,0,0,0,0,0,0]"),
        ("string-elem", "[0,0,0,0,0,\"x\"]"),
        ("null-elem", "[0,0,0,0,0,null]"),
    ] {
        let bad = format!(
            r#"{{"id":"BAD","j_deg":[0,0,0,0,0,0],"target_j_deg":{target},"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}}"#
        );
        assert_bad_second_row(&format!("target-{tag}"), &bad, &["target_j_deg"]);
    }
    // arrived=true 且 target_j_deg 合法时，坏的 j_deg 可选字段也不得被静默忽略。
    assert_bad_second_row(
        "jdeg-bad-optional-with-good-target",
        r#"{"id":"BAD","j_deg":[0,0,0,0,0,0,"x"],"target_j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#,
        &["j_deg"],
    );
}

#[test]
fn xyzwpr_f2_bad_shapes_are_rejected_instead_of_becoming_none() {
    for (tag, val) in [
        ("string-elem", r#"[600,150,500,0,"x",0]"#),
        ("len5", "[600,150,500,0,0]"),
        ("len7", "[600,150,500,0,0,0,0]"),
        ("string", r#""600""#),
        ("object", r#"{"x":600}"#),
        ("null-elem", "[600,150,500,0,null,0]"),
        ("bool-elem", "[600,150,500,0,true,0]"),
    ] {
        let bad = format!(
            r#"{{"id":"BAD","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":{val},"cfg":"N D B, 0, 0, 0","arrived":true}}"#
        );
        assert_bad_second_row(&format!("xyzwpr-{tag}"), &bad, &["xyzwpr_f2"]);
    }
}

#[test]
fn id_arrived_cfg_and_line_shape_are_strict() {
    // id 存在但非字符串不得回落 lineN。
    for (tag, id) in [
        ("number", "123"),
        ("bool", "true"),
        ("array", "[]"),
        ("object", "{}"),
    ] {
        let bad = format!(
            r#"{{"id":{id},"j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}}"#
        );
        assert_bad_second_row(&format!("id-{tag}"), &bad, &["id"]);
    }
    // arrived 非 bool 不得静默算 unknown。
    for (tag, arrived) in [("string", "\"true\""), ("number", "1"), ("array", "[]")] {
        let bad = format!(
            r#"{{"id":"BAD","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":{arrived}}}"#
        );
        assert_bad_second_row(&format!("arrived-{tag}"), &bad, &["arrived"]);
    }
    // cfg 已有严格性保持。
    assert_bad_second_row(
        "cfg-number",
        r#"{"id":"BAD","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":123,"arrived":true}"#,
        &["cfg"],
    );
    assert_bad_second_row(
        "cfg-missing",
        r#"{"id":"BAD","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"arrived":true}"#,
        &["cfg"],
    );
    // 坏 JSON 行与顶层非对象行。
    assert_bad_second_row("bad-json", "{not json", &["not JSON"]);
    assert_bad_second_row("non-object", "[1,2,3]", &["JSON object"]);
    // 空行跳过但行号按实际文件行计数。
    let content = format!(
        "{}\n\n{}\n",
        synth_first_line(),
        r#"{"id":123,"j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#
    );
    assert_bad_content("blank-line-number", &content, 3, &["id"]);
}

#[test]
fn label_gap_must_stay_finite_after_validation() {
    // 两个有限数（1e308 / -1e308）相减会溢出到 inf ⇒ label_gap 不得静默变成 inf。
    assert_bad_second_row(
        "label-gap-overflow",
        r#"{"id":"BAD","j_deg":[1e308,0,0,0,0,0],"target_j_deg":[-1e308,0,0,0,0,0],"xyzwpr_f2":[600,150,250,0,0,0],"cfg":"N D B, 0, 0, 0","arrived":true}"#,
        &["label_gap"],
    );
}

// ───────────────────────── 3. 可选字段正控不回归 ─────────────────────────

#[test]
fn optional_null_and_missing_fields_keep_their_legacy_semantics() {
    // xyzwpr_f2: null / 缺省 ⇒ None（允许），其余字段正常评估。
    for (tag, null_pose) in [("null", true), ("missing", false)] {
        let dir = TempDir::new(&format!("xyzwpr-optional-{tag}"));
        let mut row = synth_first_row();
        if null_pose {
            row["xyzwpr_f2"] = Value::Null;
        } else if let Some(obj) = row.as_object_mut() {
            obj.remove("xyzwpr_f2");
        }
        let path = write_row(&dir, "samples.jsonl", &row);
        let run = selrate_with_samples(&path, &["--json"]);
        assert!(
            run.code == 0 || run.code == 1,
            "[{tag}] 可选 xyzwpr_f2 应允许：\n{}",
            run.combined()
        );
        let v = parse_single_json(&run);
        assert_eq!(v["samples"], serde_json::json!(1), "{tag}");
        assert_eq!(v["model_known"], serde_json::json!(0), "{tag}");
    }

    // id: null / 缺省 ⇒ line1。
    for (tag, null_id) in [("null", true), ("missing", false)] {
        let dir = TempDir::new(&format!("id-optional-{tag}"));
        let mut row = synth_first_row();
        if null_id {
            row["id"] = Value::Null;
        } else if let Some(obj) = row.as_object_mut() {
            obj.remove("id");
        }
        let path = write_row(&dir, "samples.jsonl", &row);
        let run = selrate_with_samples(&path, &["--min-rate", "0", "--json"]);
        assert_eq!(run.code, 0, "[{tag}] {}\n{}", run.combined(), run.stdout);
        let v = parse_single_json(&run);
        assert_eq!(v["rows"][0]["id"], serde_json::json!("line1"), "{tag}");
    }

    // arrived: 缺省 / null ⇒ unknown 计数保持；bool false ⇒ skipped 语义保持。
    for (tag, mode) in [("missing", 0), ("null", 1), ("false", 2)] {
        let dir = TempDir::new(&format!("arrived-optional-{tag}"));
        let mut row = synth_first_row();
        match mode {
            0 => {
                if let Some(obj) = row.as_object_mut() {
                    obj.remove("arrived");
                }
            }
            1 => row["arrived"] = Value::Null,
            _ => row["arrived"] = Value::Bool(false),
        }
        let path = write_row(&dir, "samples.jsonl", &row);
        let run = selrate_with_samples(&path, &["--min-rate", "0", "--json"]);
        assert_eq!(run.code, 0, "[{tag}] {}\n{}", run.combined(), run.stdout);
        let v = parse_single_json(&run);
        assert_eq!(v["samples"], serde_json::json!(1), "{tag}");
        if mode == 2 {
            assert_eq!(v["arrived_skipped"], serde_json::json!(1), "{tag}");
            assert_eq!(v["arrived_unknown"], serde_json::json!(0), "{tag}");
        } else {
            assert_eq!(v["arrived_skipped"], serde_json::json!(0), "{tag}");
            assert_eq!(v["arrived_unknown"], serde_json::json!(1), "{tag}");
        }
    }

    // target_j_deg: null 视为缺省 ⇒ 可回落 j_deg；合法 target ⇒ 计入同刻性分母。
    let dir = TempDir::new("target-optional-null");
    let mut row = synth_first_row();
    row["target_j_deg"] = Value::Null;
    let path = write_row(&dir, "samples.jsonl", &row);
    let run = selrate_with_samples(&path, &["--min-rate", "0", "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.combined(), run.stdout);
    let v = parse_single_json(&run);
    assert_eq!(v["target_labelled_rows"], serde_json::json!(0));

    let dir = TempDir::new("target-optional-valid");
    let mut row = synth_first_row();
    row["target_j_deg"] = row["j_deg"].clone();
    let path = write_row(&dir, "samples.jsonl", &row);
    let run = selrate_with_samples(&path, &["--min-rate", "0", "--json"]);
    assert_eq!(run.code, 0, "{}\n{}", run.combined(), run.stdout);
    let v = parse_single_json(&run);
    assert_eq!(v["target_labelled_rows"], serde_json::json!(1));
    assert_eq!(v["arrival_gap_rows"], serde_json::json!(0));
}

#[test]
fn existing_fixtures_and_options_do_not_regress() {
    // synth：计数/模型门/单一 JSON。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["samples"], serde_json::json!(5));
    assert_eq!(v["model_known"], serde_json::json!(5));
    assert_eq!(v["model_ok"], serde_json::json!(5));
    assert_eq!(v["model_gate_pass"], Value::Bool(true));
    assert_eq!(v["convention_synthetic"], Value::Bool(true));
    assert_eq!(v["rows"][0]["id"], serde_json::json!("SY01"));

    // 约定（full / partial）不回归。
    for conv in ["selrate_convention.json", "selrate_convention_partial.json"] {
        let run = rgx(&[
            "kin",
            "selrate",
            "--samples",
            &fx("selrate_synth.jsonl"),
            "--model",
            &fx("synth6-3d.def"),
            "--convention",
            &fx(conv),
            "--json",
        ]);
        assert_eq!(run.code, 1, "{conv}\n{}", run.combined());
        let v = parse_single_json(&run);
        assert_eq!(v["samples"], serde_json::json!(5), "{conv}");
        assert_eq!(v["model_ok"], serde_json::json!(5), "{conv}");
    }

    // tool：不给工具 ⇒ 模型错；给工具 ⇒ 2/2 过门。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_tool.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["model_ok"], serde_json::json!(0));
    assert_eq!(v["model_gate_pass"], Value::Bool(false));

    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_tool.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tool",
        &fx("selrate_tool_offset.json"),
        "--json",
    ]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["model_ok"], serde_json::json!(2));
    assert_eq!(v["model_gate_pass"], Value::Bool(true));

    // model_broken：模型门必须 fail，诊断归到 model。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_model_broken.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["model_ok"], serde_json::json!(0));
    assert_eq!(v["model_gate_pass"], Value::Bool(false));
    assert!(
        v["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|r| r["diagnosis"] == "model"),
        "{v}"
    );

    // --sample-wpr 两种序都可接受并写进输出。
    for (arg, expected) in [("w-p-r", "w-p-r"), ("r-p-w", "r-p-w")] {
        let run = rgx(&[
            "kin",
            "selrate",
            "--samples",
            &fx("selrate_synth.jsonl"),
            "--model",
            &fx("synth6-3d.def"),
            "--sample-wpr",
            arg,
            "--json",
        ]);
        assert!(
            run.code == 0 || run.code == 1,
            "{}: {}",
            arg,
            run.combined()
        );
        let v = parse_single_json(&run);
        assert_eq!(v["sample_wpr_order"], serde_json::json!(expected), "{arg}");
    }

    // --equiv 路径不回归。
    let run = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--json",
    ]);
    assert!(run.code == 0 || run.code == 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["model_kind"], serde_json::json!("equivalent"));
    assert_eq!(v["model_known"], serde_json::json!(8));
    assert_eq!(v["model_ok"], serde_json::json!(8));
    assert_eq!(v["model_gate_pass"], Value::Bool(true));
}

#[test]
fn require_arrived_skips_false_rows_but_missing_arrived_stays_unknown() {
    let base = std::fs::read_to_string(fixture("selrate_synth.jsonl")).expect("fixture");
    let dir = TempDir::new("require-arrived");
    let mut text = base;
    text.push_str(
        "{\"id\": \"SYNF\", \"j_deg\": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0], \
         \"xyzwpr_f2\": [600.0, 150.0, 500.0, 0.0, -0.0, 0.0], \
         \"cfg\": \"N D B, 0, 0, 0\", \"arrived\": false}\n",
    );
    let path = dir.write("samples.jsonl", &text);

    let run = selrate_with_samples(&path, &["--json"]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["samples"], serde_json::json!(6));
    assert_eq!(v["arrived_skipped"], serde_json::json!(1));

    let run = selrate_with_samples(&path, &["--require-arrived", "--json"]);
    assert_eq!(run.code, 1, "{}", run.combined());
    let v = parse_single_json(&run);
    assert_eq!(v["samples"], serde_json::json!(5));
    assert_eq!(v["arrived_skipped"], serde_json::json!(1));
    assert_eq!(v["require_arrived"], Value::Bool(true));
    assert!(
        !run.stdout.contains("\"SYNF\""),
        "没到位的行不得出现在结果里：\n{}",
        run.stdout
    );
}
