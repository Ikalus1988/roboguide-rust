//! Issue #232 (T47): strict parsing for `rgx_kin::config_fit`.
//!
//! `parse_cfg` must require exactly `F|N`, `U|D`, `T|B` tokens (single letter,
//! case-insensitive) and exactly four comma-separated fields. `load_samples`
//! must reject wrong-typed `cfg` / `xyzwpr_f2_config` / `j_deg` / `id` /
//! `arrived` values as `FitError::BadRow` with the line number, instead of
//! silently falling back or dropping fields.
//!
//! All inputs are inline synthetic JSON/JSONL or committed synthetic fixtures;
//! no vendor data or controller connection is involved.

use rgx_kin::config_fit::{FitError, Sample, attach_geometry, load_samples, parse_cfg};

fn expect_bad_row(text: &str, want_line: usize, needles: &[&str]) -> String {
    let err = match load_samples(text) {
        Ok(rows) => panic!("expected BadRow for {text:?}, got {rows:?}"),
        Err(err) => err,
    };
    match &err {
        FitError::BadRow { line, why } => {
            assert_eq!(*line, want_line, "wrong line in {err} for {text:?}");
            assert!(!why.trim().is_empty(), "BadRow why must not be empty");
        }
        other => panic!("expected BadRow for {text:?}, got {other:?}"),
    }
    let msg = err.to_string();
    let line_needle = format!("line {want_line}");
    assert!(
        msg.contains(&line_needle),
        "error {msg:?} for {text:?} must contain {line_needle:?}"
    );
    for needle in needles {
        assert!(
            msg.contains(needle),
            "error {msg:?} for {text:?} must contain {needle:?}"
        );
    }
    msg
}

// ---------------------------------------------------------------------------
// parse_cfg
// ---------------------------------------------------------------------------

#[test]
fn parse_cfg_rejects_non_exact_letters_and_wrong_field_counts() {
    let bad = [
        "FOO U T,0,0,0",
        "F BAR T,0,0,0",
        "F U TO,0,0,0",
        "B N T,0,0,0",
        "X U T,0,0,0",
        "N U T,0,0,0,extra",
        "N U T,0,0,0,1,2",
        "N U T,0,0",
        "N U T,0,x,0",
        "",
        "N U T",
        "N U T,",
        "N U T,0,0,0,",
        "N U T X,0,0,0",
        "F D B X,0,0,0",
        "foo u t,0,0,0",
    ];
    for text in bad {
        match parse_cfg(text) {
            Err(FitError::BadCfg(msg)) => {
                assert!(
                    msg.contains(text) || text.is_empty(),
                    "BadCfg for {text:?} should quote original text, got {msg:?}"
                );
                assert!(!msg.trim().is_empty(), "BadCfg message must not be empty");
            }
            other => panic!("expected BadCfg for {text:?}, got {other:?}"),
        }
    }
}

#[test]
fn parse_cfg_accepts_exact_single_letters_and_same_turns_as_before() {
    let (letters, turns) = parse_cfg("N U T, 0, 1, -1").expect("canonical cfg");
    assert_eq!(letters, [false, true, true]);
    assert_eq!(turns, [0, 1, -1]);

    let (letters, turns) = parse_cfg("F D B, -1, 0, 2").expect("opposite cfg");
    assert_eq!(letters, [true, false, false]);
    assert_eq!(turns, [-1, 0, 2]);

    // 保留历史大小写不敏感（单字母）。
    let (letters, turns) = parse_cfg("n u t, 0, 0, 0").expect("lowercase cfg");
    assert_eq!(letters, [false, true, true]);
    assert_eq!(turns, [0, 0, 0]);
    let (letters, _) = parse_cfg("f d b, 3, -2, 1").expect("lowercase opposite cfg");
    assert_eq!(letters, [true, false, false]);

    // trim / split_whitespace 的空格处理保持。
    let (letters, turns) = parse_cfg(" N   U\tT , 0, 0, 0 ").expect("extra whitespace cfg");
    assert_eq!(letters, [false, true, true]);
    assert_eq!(turns, [0, 0, 0]);
}

// ---------------------------------------------------------------------------
// load_samples: cfg field selection / wrong types
// ---------------------------------------------------------------------------

fn row(extra: &str) -> String {
    format!(r#"{{"j_deg":[0,0,0,0,0,0],{extra}}}"#)
}

#[test]
fn load_samples_rejects_wrong_typed_cfg_even_with_valid_fallback() {
    let cases = [
        row(r#""cfg":123,"xyzwpr_f2_config":"N U T,0,0,0""#),
        row(r#""cfg":true,"xyzwpr_f2_config":"N U T,0,0,0""#),
        row(r#""cfg":[],"xyzwpr_f2_config":"N U T,0,0,0""#),
        row(r#""cfg":{},"xyzwpr_f2_config":"N U T,0,0,0""#),
        row(r#""cfg":1.5,"xyzwpr_f2_config":"N U T,0,0,0""#),
    ];
    for text in cases {
        let msg = expect_bad_row(&text, 1, &["cfg"]);
        assert!(
            msg.contains("must be a string"),
            "error {msg:?} for {text:?} should explain wrong type"
        );
    }
}

#[test]
fn load_samples_rejects_wrong_typed_fallback_cfg() {
    for extra in [
        r#""xyzwpr_f2_config":123"#,
        r#""xyzwpr_f2_config":false"#,
        r#""xyzwpr_f2_config":[]"#,
        r#""xyzwpr_f2_config":{}"#,
    ] {
        let text = row(extra);
        let msg = expect_bad_row(&text, 1, &["xyzwpr_f2_config"]);
        assert!(
            msg.contains("must be a string"),
            "error {msg:?} for {text:?} should explain wrong type"
        );
    }

    // null 的 cfg 才回退到 xyzwpr_f2_config。
    let null_cfg = row(r#""cfg":null,"xyzwpr_f2_config":"N U T,0,0,0""#);
    let rows = load_samples(&null_cfg).expect("null cfg must fall back");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].letters, [false, true, true]);

    // 缺省 cfg 的回退正控。
    let missing_cfg = row(r#""xyzwpr_f2_config":"F D B,1,0,-1""#);
    let rows = load_samples(&missing_cfg).expect("missing cfg must fall back");
    assert_eq!(rows[0].letters, [true, false, false]);
    assert_eq!(rows[0].turns, [1, 0, -1]);

    // 两者都缺 / 都为 null ⇒ BadRow 带行号与字段提示。
    for extra in [r#""id":"a""#, r#""cfg":null,"xyzwpr_f2_config":null"#] {
        let text = row(extra);
        expect_bad_row(&text, 1, &["cfg", "xyzwpr_f2_config"]);
    }

    // 空字符串是字符串（不是缺省），必须进入 parse_cfg 并报错，不能回退。
    let empty_cfg = row(r#""cfg":"","xyzwpr_f2_config":"N U T,0,0,0""#);
    expect_bad_row(&empty_cfg, 1, &["cfg"]);
}

// ---------------------------------------------------------------------------
// load_samples: j_deg
// ---------------------------------------------------------------------------

#[test]
fn load_samples_rejects_bad_j_deg_with_line_number() {
    let j_row = |j: &str, extra: &str| format!(r#"{{"j_deg":{j},{extra}}}"#);
    let bad = [
        j_row("[0,0,0,0,0]", r#""cfg":"N U T,0,0,0""#),
        j_row("[0,0,0,0,0,0,0]", r#""cfg":"N U T,0,0,0""#),
        j_row("[0,0,0,0,0,\"x\"]", r#""cfg":"N U T,0,0,0""#),
        j_row("[0,0,0,0,0,null]", r#""cfg":"N U T,0,0,0""#),
        j_row("[0,0,0,0,0,true]", r#""cfg":"N U T,0,0,0""#),
        r#"{"j_deg":"nope","cfg":"N U T,0,0,0"}"#.to_string(),
        r#"{"cfg":"N U T,0,0,0"}"#.to_string(),
        r#"{"cfg":"N U T,0,0,0","j_deg":null}"#.to_string(),
    ];
    for text in bad {
        expect_bad_row(&text, 1, &["j_deg"]);
    }

    // 元素 bad 时错误应指到轴索引。
    let text = j_row("[0,0,0,0,0,\"x\"]", r#""cfg":"N U T,0,0,0""#);
    expect_bad_row(&text, 1, &["j_deg", "[5]"]);

    // 行号计数保持：空行跳过但从 1 计。
    let multi = format!(
        "{}\n\n{}",
        row(r#""cfg":"N U T,0,0,0","arrived":true"#),
        j_row("[0,0,0,0,0]", r#""cfg":"N U T,0,0,0""#)
    );
    expect_bad_row(&multi, 3, &["j_deg"]);

    // 合法有限极大值不得误拒。
    let huge = j_row("[1e300,0,0,0,0,0]", r#""cfg":"N U T,0,0,0""#);
    let rows = load_samples(&huge).expect("finite huge j_deg must be accepted");
    assert_eq!(rows[0].j[0], 1e300);
    assert!(rows[0].j[0].is_finite());
}

// ---------------------------------------------------------------------------
// load_samples: id / arrived
// ---------------------------------------------------------------------------

#[test]
fn load_samples_validates_id_type_and_fallback() {
    for extra in [
        r#""id":123,"cfg":"N U T,0,0,0""#,
        r#""id":true,"cfg":"N U T,0,0,0""#,
        r#""id":[],"cfg":"N U T,0,0,0""#,
        r#""id":{},"cfg":"N U T,0,0,0""#,
    ] {
        let text = row(extra);
        let msg = expect_bad_row(&text, 1, &["id"]);
        assert!(msg.contains("string"), "error {msg:?} should explain type");
    }

    // null / 缺省正控：id 回落 line{lineno}。
    let null_id = row(r#""id":null,"cfg":"N U T,0,0,0""#);
    assert_eq!(load_samples(&null_id).unwrap()[0].id, "line1");

    let multi = format!(
        "{}\n\n{}",
        row(r#""id":"keep","cfg":"N U T,0,0,0""#),
        row(r#""cfg":"N U T,0,0,0""#)
    );
    let rows = load_samples(&multi).unwrap();
    assert_eq!(rows[0].id, "keep");
    assert_eq!(rows[1].id, "line3");
}

#[test]
fn load_samples_validates_arrived_type_and_keeps_boolean_meaning() {
    for extra in [
        r#""arrived":"true","cfg":"N U T,0,0,0""#,
        r#""arrived":1,"cfg":"N U T,0,0,0""#,
        r#""arrived":0,"cfg":"N U T,0,0,0""#,
        r#""arrived":[],"cfg":"N U T,0,0,0""#,
        r#""arrived":{},"cfg":"N U T,0,0,0""#,
    ] {
        let text = row(extra);
        let msg = expect_bad_row(&text, 1, &["arrived"]);
        assert!(msg.contains("boolean"), "error {msg:?} should explain type");
    }

    let true_row = row(r#""arrived":true,"cfg":"N U T,0,0,0""#);
    assert_eq!(load_samples(&true_row).unwrap()[0].arrived, Some(true));
    let false_row = row(r#""arrived":false,"cfg":"N U T,0,0,0""#);
    assert_eq!(load_samples(&false_row).unwrap()[0].arrived, Some(false));
    let null_row = row(r#""arrived":null,"cfg":"N U T,0,0,0""#);
    assert_eq!(load_samples(&null_row).unwrap()[0].arrived, None);
    let absent_row = row(r#""cfg":"N U T,0,0,0""#);
    assert_eq!(load_samples(&absent_row).unwrap()[0].arrived, None);
}

// ---------------------------------------------------------------------------
// load_samples: cfg syntax, top-level shape, JSON errors, NoRows
// ---------------------------------------------------------------------------

#[test]
fn load_samples_maps_bad_cfg_to_bad_row_with_line() {
    let text = format!(
        "{}\n{}",
        row(r#""cfg":"N U T,0,0,0""#),
        row(r#""cfg":"FOO U T,0,0,0""#)
    );
    let msg = expect_bad_row(&text, 2, &["cfg", "FOO U T"]);
    assert!(msg.contains("bad cfg"), "error {msg:?} should name bad cfg");

    // 历史字段里的坏 cfg 同样带行号。
    let fallback = row(r#""xyzwpr_f2_config":"F U TO,0,0,0""#);
    expect_bad_row(&fallback, 1, &["xyzwpr_f2_config"]);
}

#[test]
fn load_samples_rejects_non_object_top_level_rows() {
    for text in ["[1,2,3]", "\"text\"", "123", "null", "true"] {
        let msg = expect_bad_row(text, 1, &["object"]);
        assert!(msg.contains("line 1"), "error {msg:?} must include line");
    }
}

#[test]
fn load_samples_keeps_bad_json_and_no_rows_behavior() {
    expect_bad_row("{not json", 1, &["not JSON"]);
    expect_bad_row("\n{\"cfg\":", 2, &["not JSON"]);
    assert_eq!(load_samples("").unwrap_err(), FitError::NoRows);
    assert_eq!(load_samples("\n   \n\t\n").unwrap_err(), FitError::NoRows);
}

// ---------------------------------------------------------------------------
// positive regression controls
// ---------------------------------------------------------------------------

#[test]
fn load_samples_preserves_sample_fields_for_valid_jsonl() {
    let text = concat!(
        "{\"id\":\"A\",\"j_deg\":[0,1,2,3,4,5],\"cfg\":\"N U T, 0, 1, -1\",\"arrived\":true}\n",
        "\n",
        "{\"j_deg\":[10,0,0,0,0,0],\"xyzwpr_f2_config\":\"F D B, -1, 0, 2\",\"arrived\":false}\n",
        "   {\"id\":null,\"j_deg\":[1,2,3,4,5,6],\"cfg\":\"N D T,0,0,0\",\"arrived\":null}   \n",
        "{\"cfg\":\"F U B,2,-3,4\",\"j_deg\":[0,0,0,0,0,0]}\n"
    );
    let rows = load_samples(text).expect("valid JSONL");
    assert_eq!(
        rows,
        vec![
            Sample {
                id: "A".to_string(),
                j: [0.0, 1.0, 2.0, 3.0, 4.0, 5.0],
                letters: [false, true, true],
                turns: [0, 1, -1],
                arrived: Some(true),
                geo: None,
            },
            Sample {
                id: "line3".to_string(),
                j: [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                letters: [true, false, false],
                turns: [-1, 0, 2],
                arrived: Some(false),
                geo: None,
            },
            Sample {
                id: "line4".to_string(),
                j: [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                letters: [false, false, true],
                turns: [0, 0, 0],
                arrived: None,
                geo: None,
            },
            Sample {
                id: "line5".to_string(),
                j: [0.0; 6],
                letters: [true, true, false],
                turns: [2, -3, 4],
                arrived: None,
                geo: None,
            },
        ]
    );
}

#[test]
fn committed_synthetic_fixtures_still_load() {
    for (name, raw, id0, letters0) in [
        (
            "selrate_synth.jsonl",
            include_str!("../../../tests/fixtures/selrate_synth.jsonl"),
            "SY01",
            [false, false, false],
        ),
        (
            "equiv_synth.jsonl",
            include_str!("../../../tests/fixtures/equiv_synth.jsonl"),
            "EQ01",
            [false, true, true],
        ),
    ] {
        let rows = load_samples(raw).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            rows.len(),
            raw.lines().filter(|l| !l.trim().is_empty()).count(),
            "{name}: row count"
        );
        assert_eq!(rows[0].id, id0, "{name}: first id");
        assert_eq!(rows[0].letters, letters0, "{name}: first letters");
    }
}

#[test]
fn attach_geometry_still_sets_geo_on_loaded_samples() {
    let text = row(r#""cfg":"N U T,0,0,0""#);
    let mut rows = load_samples(&text).expect("valid row");
    attach_geometry(&mut rows, "elbow_angle_deg", |j| Some(j[4] + 7.0));
    let geo = rows[0].geo.as_ref().expect("geo attached");
    assert_eq!(geo.get("elbow_angle_deg"), Some(&7.0));
}
