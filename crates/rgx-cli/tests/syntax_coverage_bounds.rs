//! `rgx fmt syntax-coverage` 尺子 JSON 严格契约的 CLI 边界判据（T62 / issue #243）。
//!
//! 反假绿重点：
//! - `keywords` 缺失/非数组/含非字符串/空串不得被 `filter_map` + `unwrap_or_default`
//!   静默吞掉，且必须与 entries roots 排序去重并集**精确**比较；
//! - entry 必需字段 `id`/`keyword`/`roots`/`verdict` 类型严格，坏 `verdict` 不得变 `?`；
//! - `source`/顶层/schema_version 类型严格，未知顶层/entry 键拒绝；
//! - 所有坏输入 CLI exit 2、可读 `error: bad ruler JSON: ...`、无成功覆盖度/JSON；
//! - 合法低覆盖（含 0/0、0/1）仍 exit 0，非门禁契约与输出字段不变。

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rgx-syntax-coverage-bounds-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }

    fn write_ruler(&self, body: &str) -> PathBuf {
        let path = self.0.join("ruler.json");
        fs::write(&path, body).expect("write ruler");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rgx(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run")
}

fn stdout_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

fn stderr_of(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).to_string()
}

fn assert_no_panic(stderr: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("RUST_BACKTRACE"),
        "must not panic:\n{stderr}"
    );
}

fn base_doc() -> Value {
    json!({
        "schema_version": "rgx-fmt/motion-option-ruler/v0.1",
        "source": {
            "repo": "https://example.test/ruler",
            "verified_commit": "abc123def",
            "license": "MIT"
        },
        "keywords": ["AAA"],
        "entries": [{
            "id": "AAA",
            "keyword": "AAA keyword",
            "roots": ["AAA"],
            "verdict": "confirmed",
            "summary": "summary text",
            "note": "note text",
            "example": "J P[1] 50% FINE"
        }]
    })
}

fn base_two_doc() -> Value {
    let mut doc = base_doc();
    doc["keywords"] = json!(["AAA", "BBB"]);
    doc["entries"].as_array_mut().unwrap().push(json!({
        "id": "BBB",
        "keyword": "BBB keyword",
        "roots": ["BBB"],
        "verdict": "setup"
    }));
    doc
}

fn remove_top(doc: &mut Value, key: &str) {
    doc.as_object_mut().unwrap().remove(key);
}

fn remove_entry(doc: &mut Value, key: &str) {
    doc["entries"][0].as_object_mut().unwrap().remove(key);
}

fn assert_bad(dir: &TempDir, name: &str, body: &str, expect_terms: &[&str]) {
    let path = dir.write_ruler(body);
    let p = path.to_string_lossy().into_owned();
    for extra in [Vec::<&str>::new(), vec!["--json"]] {
        let mut args = vec!["fmt", "syntax-coverage", "--source", p.as_str()];
        args.extend(extra);
        let out = rgx(&args);
        let code = out.status.code().unwrap_or(-1);
        let stdout = stdout_of(&out);
        let stderr = stderr_of(&out);
        assert_eq!(
            code, 2,
            "case {name}: bad ruler must exit 2 (stdout={stdout} stderr={stderr})"
        );
        assert!(
            stdout.trim().is_empty(),
            "case {name}: no success coverage/JSON on stdout:\n{stdout}"
        );
        assert_no_panic(&stderr);
        assert!(
            stderr.contains("error: bad ruler JSON:"),
            "case {name}: expected readable bad ruler error, got:\n{stderr}"
        );
        assert!(
            !stderr.contains("coverage:"),
            "case {name}: must not print coverage success:\n{stderr}"
        );
        for term in expect_terms {
            assert!(
                stderr.contains(term),
                "case {name}: error should mention '{term}', got:\n{stderr}"
            );
        }
    }
}

#[test]
fn bad_ruler_inputs_exit_2_with_readable_error() {
    let dir = TempDir::new("bad");
    let mut cases: Vec<(&str, Value, Vec<&str>)> = Vec::new();

    // Raw malformed JSON (not even parseable).
    let bad_json_path = dir.write_ruler("{");
    let p = bad_json_path.to_string_lossy().into_owned();
    let out = rgx(&["fmt", "syntax-coverage", "--json", "--source", &p]);
    assert_eq!(out.status.code(), Some(2), "malformed JSON must exit 2");
    assert!(stdout_of(&out).trim().is_empty());
    let err = stderr_of(&out);
    assert_no_panic(&err);
    assert!(err.contains("error: bad ruler JSON:"), "{err}");
    assert!(err.contains("not JSON"), "{err}");

    // Top-level shape and unknown keys.
    cases.push(("top_array", json!([base_doc()]), vec!["object"]));
    cases.push(("top_string", json!("ruler"), vec!["object"]));
    cases.push(("top_number", json!(123), vec!["object"]));
    cases.push(("top_null", Value::Null, vec!["object"]));
    {
        let mut d = base_doc();
        d["entriez"] = json!([]);
        cases.push(("unknown_top_key", d, vec!["entriez"]));
    }
    {
        let mut d = base_doc();
        d["schema_version"] = json!(123);
        cases.push(("schema_version_number", d, vec!["schema_version"]));
    }
    {
        let mut d = base_doc();
        d["schema_version"] = json!("");
        cases.push(("schema_version_empty", d, vec!["schema_version"]));
    }
    {
        let mut d = base_doc();
        d["schema_version"] = json!("   \t  ");
        cases.push((
            "schema_version_whitespace",
            d,
            vec!["schema_version", "non-empty"],
        ));
    }
    {
        let mut d = base_doc();
        d["schema_version"] = json!("   ");
        d["entries"][0]["id"] = json!("   ");
        d["entries"][0]["keyword"] = json!("   ");
        d["entries"][0]["roots"] = json!(["   "]);
        d["entries"][0]["verdict"] = json!("   ");
        d["keywords"] = json!(["   "]);
        cases.push(("all_whitespace_fields", d, vec!["schema_version"]));
    }

    // entries container.
    {
        let mut d = base_doc();
        remove_top(&mut d, "entries");
        cases.push(("entries_missing", d, vec!["entries"]));
    }
    {
        let mut d = base_doc();
        d["entries"] = json!({});
        cases.push(("entries_object", d, vec!["entries"]));
    }
    {
        let mut d = base_doc();
        d["entries"] = json!("x");
        cases.push(("entries_string", d, vec!["entries"]));
    }
    {
        let mut d = base_doc();
        d["entries"] = Value::Null;
        cases.push(("entries_null", d, vec!["entries"]));
    }

    // entries[i] shape.
    {
        let mut d = base_doc();
        d["entries"] = json!([[]]);
        cases.push(("entry_array", d, vec!["entries[0]"]));
    }
    {
        let mut d = base_doc();
        d["entries"] = json!(["x"]);
        cases.push(("entry_string", d, vec!["entries[0]"]));
    }
    {
        let mut d = base_doc();
        d["entries"] = json!([null]);
        cases.push(("entry_null", d, vec!["entries[0]"]));
    }
    {
        let mut d = base_doc();
        remove_entry(&mut d, "id");
        cases.push(("id_missing", d, vec!["entries[0]", "id"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["id"] = json!("");
        cases.push(("id_empty", d, vec!["entries[0]", "id"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["id"] = json!(" \t ");
        cases.push(("id_whitespace", d, vec!["entries[0]", "id", "non-empty"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["id"] = json!(1);
        cases.push(("id_number", d, vec!["entries[0]", "id"]));
    }
    {
        let mut d = base_doc();
        remove_entry(&mut d, "keyword");
        cases.push(("keyword_missing", d, vec!["entries[0]", "keyword"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["keyword"] = json!("");
        cases.push(("keyword_empty", d, vec!["entries[0]", "keyword"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["keyword"] = json!("  \t ");
        cases.push((
            "keyword_whitespace",
            d,
            vec!["entries[0]", "keyword", "non-empty"],
        ));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["keyword"] = Value::Null;
        cases.push(("keyword_null", d, vec!["entries[0]", "keyword"]));
    }
    {
        let mut d = base_doc();
        remove_entry(&mut d, "roots");
        cases.push(("roots_missing", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!("AAA");
        cases.push(("roots_string", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!([]);
        cases.push(("roots_empty", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = Value::Null;
        cases.push(("roots_null", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!([1]);
        cases.push(("roots_non_string", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!([""]);
        cases.push(("roots_empty_string", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!(["   "]);
        d["keywords"] = json!(["   "]);
        cases.push((
            "roots_whitespace",
            d,
            vec!["entries[0]", "roots[0]", "non-empty"],
        ));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!(["AAA", "  "]);
        d["keywords"] = json!(["  ", "AAA"]);
        cases.push((
            "roots_partial_whitespace",
            d,
            vec!["entries[0]", "roots[1]", "non-empty"],
        ));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!(["AAA", ""]);
        cases.push(("roots_partial_empty", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["roots"] = json!(["AAA", "AAA"]);
        cases.push(("roots_duplicate", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_doc();
        remove_entry(&mut d, "verdict");
        cases.push(("verdict_missing", d, vec!["entries[0]", "verdict"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["verdict"] = Value::Null;
        cases.push(("verdict_null", d, vec!["entries[0]", "verdict"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["verdict"] = json!(123);
        cases.push(("verdict_number", d, vec!["entries[0]", "verdict"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["verdict"] = json!("");
        cases.push(("verdict_empty", d, vec!["entries[0]", "verdict"]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["verdict"] = json!("   ");
        cases.push((
            "verdict_whitespace",
            d,
            vec!["entries[0]", "verdict", "non-empty"],
        ));
    }

    // Optional entry fields.
    for (field, bad) in [
        ("summary", json!(123)),
        ("note", json!([])),
        ("example", Value::Null),
    ] {
        let mut d = base_doc();
        d["entries"][0][field] = bad;
        let name = match field {
            "summary" => "optional_summary_bad",
            "note" => "optional_note_bad",
            _ => "optional_example_bad",
        };
        cases.push((name, d, vec!["entries[0]", field]));
    }
    for (name, bad, term) in [
        ("option_number", json!(123), "option"),
        ("option_array", json!([]), "option"),
        ("option_empty_object", json!({}), "name"),
        ("option_bad_code", json!({"code": 1, "name": "x"}), "code"),
        ("option_bad_name", json!({"code": null, "name": 1}), "name"),
        (
            "option_unknown_key",
            json!({"code": null, "name": "x", "extra": true}),
            "extra",
        ),
    ] {
        let mut d = base_doc();
        d["entries"][0]["option"] = bad;
        cases.push((name, d, vec!["entries[0]", "option", term]));
    }
    {
        let mut d = base_doc();
        d["entries"][0]["extra"] = json!(1);
        cases.push(("unknown_entry_key", d, vec!["entries[0]", "extra"]));
    }

    // keywords strictness and exact union comparison.
    {
        let mut d = base_doc();
        remove_top(&mut d, "keywords");
        cases.push(("keywords_missing", d, vec!["keywords"]));
    }
    {
        let mut d = base_doc();
        d["keywords"] = Value::Null;
        cases.push(("keywords_null", d, vec!["keywords"]));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!("AAA");
        cases.push(("keywords_string", d, vec!["keywords"]));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!({});
        cases.push(("keywords_object", d, vec!["keywords"]));
    }
    {
        // Current bug: empty keywords skips reconciliation and passes.
        let mut d = base_doc();
        d["keywords"] = json!([]);
        cases.push((
            "keywords_empty_with_roots",
            d,
            vec!["keywords", "keywords 0 vs roots 1"],
        ));
    }
    {
        // Current bug: filter_map drops 123 and passes.
        let mut d = base_doc();
        d["keywords"] = json!(["AAA", 123]);
        cases.push((
            "keywords_non_string_element",
            d,
            vec!["keywords", "keywords[1]"],
        ));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!([""]);
        d["entries"] = json!([]);
        cases.push(("keywords_empty_string", d, vec!["keywords", "keywords[0]"]));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!(["   "]);
        d["entries"][0]["roots"] = json!(["   "]);
        cases.push(("keywords_whitespace", d, vec!["entries[0]", "roots"]));
    }
    {
        let mut d = base_two_doc();
        d["keywords"] = json!(["BBB", "AAA"]);
        cases.push(("keywords_unsorted", d, vec!["keywords"]));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!(["AAA", "AAA"]);
        cases.push((
            "keywords_duplicate",
            d,
            vec!["keywords", "keywords 2 vs roots 1"],
        ));
    }
    {
        let mut d = base_two_doc();
        d["keywords"] = json!(["AAA"]);
        cases.push((
            "keywords_missing_entry",
            d,
            vec!["keywords", "keywords 1 vs roots 2", "missing [BBB]"],
        ));
    }
    {
        let mut d = base_doc();
        d["keywords"] = json!(["AAA", "BBB", "CCC"]);
        cases.push((
            "keywords_extra_entry",
            d,
            vec!["keywords", "keywords 3 vs roots 1", "extra [BBB, CCC]"],
        ));
    }

    // source strictness.
    for (name, bad) in [
        ("source_null", Value::Null),
        ("source_array", json!([])),
        ("source_string", json!("x")),
        ("source_number", json!(123)),
    ] {
        let mut d = base_doc();
        d["source"] = bad;
        cases.push((name, d, vec!["source"]));
    }
    {
        let mut d = base_doc();
        d["source"]["repo"] = json!(123);
        cases.push(("source_repo_number", d, vec!["source.repo"]));
    }
    {
        let mut d = base_doc();
        d["source"]["verified_commit"] = json!([]);
        cases.push(("source_commit_array", d, vec!["source.verified_commit"]));
    }
    {
        let mut d = base_doc();
        d["source"]["license"] = Value::Null;
        cases.push(("source_license_null", d, vec!["source.license"]));
    }

    for (name, doc, terms) in cases {
        let body = serde_json::to_string(&doc).expect("serialize case");
        assert_bad(&dir, name, &body, &terms);
    }
}

#[test]
fn valid_custom_ruler_reports_full_json_and_human_contract() {
    let dir = TempDir::new("valid");
    let body = json!({
        "schema_version": "rgx-fmt/motion-option-ruler/v0.1",
        "source": {
            "repo": "https://example.test/ruler",
            "verified_commit": "deadbeef",
            "license": "Apache-2.0",
            "description": "custom test ruler",
            "counts": {"entries": 2}
        },
        "keywords": ["AAA", "BBB"],
        "entries": [
            {
                "id": "AAA",
                "keyword": "AAA keyword",
                "roots": ["AAA"],
                "verdict": "confirmed",
                "summary": "first",
                "option": "plain option string",
                "note": "note one",
                "example": "J P[1] 50% FINE"
            },
            {
                "id": "BBB",
                "keyword": "BBB keyword",
                "roots": ["BBB"],
                "verdict": "setup",
                "option": {"code": null, "name": "SpotTool+"}
            }
        ]
    });
    let path = dir.write_ruler(&body.to_string());
    let p = path.to_string_lossy().into_owned();

    let out = rgx(&["fmt", "syntax-coverage", "--json", "--source", &p]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "valid ruler must exit 0 (stderr={})",
        stderr_of(&out)
    );
    let stdout = stdout_of(&out);
    let parsed: Value = serde_json::from_str(&stdout).expect("stdout must be valid JSON");
    assert_eq!(parsed["schema_version"], "rgx-fmt/syntax-coverage/v0.1");
    assert_eq!(
        parsed["metric"],
        "motion-option keyword roots structured by rgx-fmt"
    );
    assert_eq!(parsed["is_gate"], false);
    assert_eq!(parsed["numerator"], 0);
    assert_eq!(parsed["denominator"], 2);
    assert_eq!(parsed["keywords"], json!(["AAA", "BBB"]));
    assert_eq!(parsed["recognized"], json!([]));
    assert_eq!(parsed["missing"], json!(["AAA", "BBB"]));
    assert_eq!(parsed["ruler"]["entry_count"], 2);
    assert_eq!(parsed["ruler"]["path"], p);
    assert_eq!(
        parsed["ruler"]["verdicts"],
        json!({"confirmed": 1, "setup": 1})
    );
    assert_eq!(parsed["ruler"]["source_repo"], "https://example.test/ruler");
    assert_eq!(parsed["ruler"]["source_commit"], "deadbeef");
    assert_eq!(parsed["ruler"]["license"], "Apache-2.0");
    assert!(
        parsed["handled_registry"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "handled_registry must remain present"
    );

    let out_h = rgx(&["fmt", "syntax-coverage", "--source", &p]);
    assert_eq!(out_h.status.code(), Some(0), "{}", stderr_of(&out_h));
    let human = stdout_of(&out_h);
    assert!(human.contains("coverage: 0/2"), "{human}");
    assert!(human.contains("NOT a gate"), "{human}");
    assert!(
        human.contains("source: https://example.test/ruler @ deadbeef (license Apache-2.0)"),
        "{human}"
    );
}

#[test]
fn minimal_empty_and_low_coverage_rulers_still_exit_0() {
    let dir = TempDir::new("low");

    // Minimal empty ruler: keywords:[] + entries:[] is valid and 0/0 exits 0.
    let p = dir
        .write_ruler(r#"{"keywords":[],"entries":[]}"#)
        .to_string_lossy()
        .into_owned();
    let out = rgx(&["fmt", "syntax-coverage", "--json", "--source", &p]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr_of(&out));
    let parsed: Value = serde_json::from_str(&stdout_of(&out)).expect("valid JSON");
    assert_eq!(parsed["numerator"], 0);
    assert_eq!(parsed["denominator"], 0);
    assert_eq!(parsed["keywords"], json!([]));
    assert_eq!(parsed["ruler"]["entry_count"], 0);
    let human_out = rgx(&["fmt", "syntax-coverage", "--source", &p]);
    assert_eq!(human_out.status.code(), Some(0));
    assert!(stdout_of(&human_out).contains("coverage: 0/0"));

    // Zero coverage 0/1 still exits 0 (progress metric, not a gate).
    let zero = json!({
        "schema_version": "rgx-fmt/motion-option-ruler/v0.1",
        "source": {},
        "keywords": ["ZZZ_NOPE"],
        "entries": [{
            "id": "ZZZ_NOPE",
            "keyword": "ZZZ_NOPE",
            "roots": ["ZZZ_NOPE"],
            "verdict": "confirmed"
        }]
    });
    let zp = dir
        .write_ruler(&zero.to_string())
        .to_string_lossy()
        .into_owned();
    let zout = rgx(&["fmt", "syntax-coverage", "--source", &zp]);
    assert_eq!(zout.status.code(), Some(0), "{}", stderr_of(&zout));
    let ztext = stdout_of(&zout);
    assert!(ztext.contains("coverage: 0/1"), "{ztext}");
    assert!(ztext.contains("NOT a gate"), "{ztext}");

    // Embedded ruler must still pass strict validation with 45 rows / 39 roots.
    let emb = rgx(&["fmt", "syntax-coverage", "--json"]);
    assert_eq!(emb.status.code(), Some(0), "{}", stderr_of(&emb));
    let ejson: Value = serde_json::from_str(&stdout_of(&emb)).expect("valid JSON");
    assert_eq!(ejson["denominator"], 39);
    assert_eq!(ejson["ruler"]["entry_count"], 45);
    assert_eq!(ejson["is_gate"], false);
}

#[test]
fn source_io_and_usage_errors_keep_exit_2() {
    let dir = TempDir::new("io");

    let missing = dir.0.join("does-not-exist.json");
    let missing_s = missing.to_string_lossy().into_owned();
    let out = rgx(&["fmt", "syntax-coverage", "--source", &missing_s]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stdout_of(&out).trim().is_empty());
    let err = stderr_of(&out);
    assert_no_panic(&err);
    assert!(err.contains("error: cannot read ruler"), "{err}");

    let dir_s = dir.0.to_string_lossy().into_owned();
    let out_dir = rgx(&["fmt", "syntax-coverage", "--source", &dir_s]);
    assert_eq!(out_dir.status.code(), Some(2));
    assert!(stdout_of(&out_dir).trim().is_empty());
    let err = stderr_of(&out_dir);
    assert_no_panic(&err);
    assert!(err.contains("error: cannot read ruler"), "{err}");

    let bad = dir
        .write_ruler("not json at all")
        .to_string_lossy()
        .into_owned();
    let out_bad = rgx(&["fmt", "syntax-coverage", "--json", "--source", &bad]);
    assert_eq!(out_bad.status.code(), Some(2));
    assert!(stdout_of(&out_bad).trim().is_empty());
    let err = stderr_of(&out_bad);
    assert_no_panic(&err);
    assert!(err.contains("error: bad ruler JSON:"), "{err}");

    let out_unknown = rgx(&["fmt", "syntax-coverage", "--bogus"]);
    assert_eq!(out_unknown.status.code(), Some(2));
    assert!(stdout_of(&out_unknown).trim().is_empty());
    let err = stderr_of(&out_unknown);
    assert_no_panic(&err);
    assert!(err.contains("unknown argument"), "{err}");

    let out_missing_arg = rgx(&["fmt", "syntax-coverage", "--source"]);
    assert_eq!(out_missing_arg.status.code(), Some(2));
    let err = stderr_of(&out_missing_arg);
    assert_no_panic(&err);
    assert!(err.contains("--source"), "{err}");
}
