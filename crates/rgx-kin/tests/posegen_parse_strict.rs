//! issue #245 反假绿对抗用例：`posegen::parse_limits_json` / `parse_index_line` 严格契约。

use rgx_kin::posegen::{Options, generate, parse_index_line, parse_limits_json};

// ───────────────────────── parse_limits_json ─────────────────────────

#[test]
fn limits_accepts_valid_subset_and_couplings_and_keeps_default_sentinels() {
    let text = r#"{
      "j1": [-185, 185],
      "j2": [-75, 76],
      "couplings": [
        {"coeffs": {"j2": 1, "j3": 1}, "min": -61, "max": 65, "source": "x"}
      ]
    }"#;
    let l = parse_limits_json(text).expect("valid limits must parse");
    assert_eq!(l.joints[0], [-185.0, 185.0]);
    assert_eq!(l.joints[1], [-75.0, 76.0]);
    for i in 2..6 {
        assert_eq!(l.joints[i][0], f64::NEG_INFINITY, "missing axis {i} lo");
        assert_eq!(l.joints[i][1], f64::INFINITY, "missing axis {i} hi");
    }
    assert_eq!(l.couplings.len(), 1);
    assert_eq!(l.couplings[0].describe(), "J2+J3 ∈ [-61, 65]");

    // 仅给 j1，其余仍为 ±∞ 哨兵
    let bare = parse_limits_json(r#"{"j1": [-10, 10]}"#).expect("subset must parse");
    assert_eq!(bare.joints[0], [-10.0, 10.0]);
    for i in 1..6 {
        assert_eq!(bare.joints[i], [f64::NEG_INFINITY, f64::INFINITY]);
    }
    assert!(bare.couplings.is_empty());

    // lo == hi 允许
    let equal = parse_limits_json(r#"{"j3": [5, 5]}"#).expect("lo == hi allowed");
    assert_eq!(equal.joints[2], [5.0, 5.0]);

    // 小数、负数、负零
    let nums = parse_limits_json(r#"{"j4": [-0.0, 1.25], "j5": [-3, -2]}"#).expect("decimals");
    assert_eq!(nums.joints[3], [0.0, 1.25]);
    assert!(
        nums.joints[3][0].is_sign_negative(),
        "negative zero preserved"
    );
    assert_eq!(nums.joints[4], [-3.0, -2.0]);

    // 合法但无 couplings 的空对象也合法（全部缺省 ±∞）
    let empty = parse_limits_json("{}").expect("empty object");
    for i in 0..6 {
        assert_eq!(empty.joints[i], [f64::NEG_INFINITY, f64::INFINITY]);
    }
}

#[test]
fn limits_rejects_unknown_top_level_keys_even_next_to_valid_axes() {
    for key in ["j2x", "j7", "coupling", "extra", "note", "J1", "_comment"] {
        let text = format!(r#"{{"j1": [-10, 10], "{key}": [-10, 10], "j2": [-20, 20]}}"#);
        let err =
            parse_limits_json(&text).expect_err(&format!("unknown key '{key}' must be rejected"));
        assert!(
            err.contains(key),
            "error for '{key}' must name the key, got: {err}"
        );
    }
    // 未知键必须在 couplings 处理前拒绝（即便 couplings 本身非法）
    let err = parse_limits_json(r#"{"j7": [], "couplings": 123}"#).expect_err("unknown key first");
    assert!(err.contains("j7"), "got: {err}");
}

#[test]
fn limits_rejects_bad_axis_shapes_and_types() {
    for bad in [
        r#"{"j1": []}"#,
        r#"{"j1": [1]}"#,
        r#"{"j1": [1, 2, 3]}"#,
        r#"{"j1": 1}"#,
        r#"{"j1": "1,2"}"#,
        r#"{"j1": {"lo": 1, "hi": 2}}"#,
        r#"{"j1": null}"#,
        r#"{"j2": [null, 10]}"#,
        r#"{"j2": [1, true]}"#,
        r#"{"j2": ["1", 10]}"#,
        r#"{"j2": [[], 10]}"#,
        r#"{"j2": [{}, 10]}"#,
        r#"{"j2": [10, -10]}"#,
    ] {
        let err = parse_limits_json(bad).expect_err(&format!("bad limits must be rejected: {bad}"));
        let axis = if bad.contains("\"j1\"") { "j1" } else { "j2" };
        assert!(
            err.contains(axis),
            "error must name axis {axis}, got: {err} (input: {bad})"
        );
    }
}

#[test]
fn limits_rejects_non_finite_and_malformed_json() {
    // serde_json 拒收或产出非有限都必须报错，绝不能产出 inf 限位
    for bad in [
        r#"{"j1": [1e999, 10]}"#,
        r#"{"j1": [-10, 1e999]}"#,
        r#"{"j1": [1e999, 1e999]}"#,
    ] {
        match parse_limits_json(bad) {
            Ok(l) => panic!("non-finite limits must not parse: {bad} -> {l:?}"),
            Err(e) => assert!(!e.is_empty(), "readable error expected"),
        }
    }
    for bad in ["", "{", "[]", "null", "123", "\"x\"", "not json"] {
        assert!(
            parse_limits_json(bad).is_err(),
            "malformed/non-object limits must be rejected: {bad}"
        );
    }
}

#[test]
fn limits_keeps_existing_couplings_strictness() {
    // 合法：单边界、显式 null 边界、完整 min/max/source
    for ok in [
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": -1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": -1, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": null, "max": 1}]}"#,
    ] {
        assert!(parse_limits_json(ok).is_ok(), "valid coupling: {ok}");
    }
    for bad in [
        r#"{"couplings": {"j2": 1}}"#,
        r#"{"couplings": [{"coeffs": {}, "min": 0, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j9": 1}, "min": 0, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": 2, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": 0, "source": 5}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1e999}, "min": 0, "max": 1}]}"#,
        r#"{"couplings": [{"coeffs": {"j2": 1}, "min": 1e999, "max": 1}]}"#,
    ] {
        assert!(
            parse_limits_json(bad).is_err(),
            "bad couplings must be rejected: {bad}"
        );
    }
}

// ───────────────────────── parse_index_line ─────────────────────────

#[test]
fn index_accepts_full_and_minimal_valid_lines() {
    let full = r#"{"id":"bulk_000","group":"bulk","j_deg":[-1.25,2,3,4,5,6.5],"prog":"BULK0000","kl":"bulk_000_0000"}"#;
    let (id, j) = parse_index_line(full).expect("full line must parse");
    assert_eq!(id, "bulk_000");
    assert_eq!(j, [-1.25, 2.0, 3.0, 4.0, 5.0, 6.5]);

    let minimal = r#"{"id":"x","j_deg":[0,0,0,0,0,0]}"#;
    let (id, j) = parse_index_line(minimal).expect("minimal line must parse");
    assert_eq!(id, "x");
    assert_eq!(j, [0.0; 6]);

    // 负零与大有限值保留精确原值（不 round/不夹紧）
    let edge = r#"{"id":"edge","j_deg":[-0.0,1e100,-1e-100,123.456789012345,0,6]}"#;
    let (id, j) = parse_index_line(edge).expect("edge finite values parse");
    assert_eq!(id, "edge");
    assert!(j[0].is_sign_negative(), "negative zero preserved");
    assert_eq!(j[1], 1e100);
    assert_eq!(j[3], 123.456789012345);
}

#[test]
fn index_round_trips_generated_index_jsonl() {
    let o = Options {
        count: 20,
        groups: vec!["semantic".into()],
        ..Default::default()
    };
    let r = generate(&o, &[]);
    let text = r.index_jsonl();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), r.poses.len());
    for (line, p) in lines.iter().zip(r.poses.iter()) {
        let (id, j) = parse_index_line(line).expect("generated index line must parse");
        assert_eq!(id, p.id);
        assert_eq!(j, p.j_deg);
    }
}

#[test]
fn index_rejects_bad_shapes_and_non_objects() {
    for bad in [
        "{}",
        r#"{"id":"x"}"#,
        r#"{"j_deg":[0,0,0,0,0,0]}"#,
        "[]",
        "null",
        "123",
        "\"x\"",
        "not json",
        "",
    ] {
        assert!(
            parse_index_line(bad).is_none(),
            "bad index line must be None (no panic): {bad}"
        );
    }
}

#[test]
fn index_rejects_bad_ids() {
    for bad in [
        r#"{"id":"","j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":"   ","j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":"\t\n","j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":null,"j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":123,"j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":[],"j_deg":[0,0,0,0,0,0]}"#,
    ] {
        assert!(
            parse_index_line(bad).is_none(),
            "bad id must be None: {bad}"
        );
    }
}

#[test]
fn index_rejects_bad_j_deg_elements_and_lengths() {
    for bad in [
        r#"{"id":"x","j_deg":null}"#,
        r#"{"id":"x","j_deg":"0,0,0,0,0,0"}"#,
        r#"{"id":"x","j_deg":{}}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[null,0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[true,0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":["0",0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[[],0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[{},0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[1e400,0,0,0,0,0]}"#,
    ] {
        assert!(
            parse_index_line(bad).is_none(),
            "bad j_deg must be None: {bad}"
        );
    }
}

#[test]
fn index_rejects_unknown_keys_and_bad_optional_fields() {
    for bad in [
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"extra":1}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"j":[0,0,0,0,0,0]}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"group":123}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"group":[]}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"group":null}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"group":{}}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"prog":123}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"prog":null}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"kl":123}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"kl":[]}"#,
        r#"{"id":"x","j_deg":[0,0,0,0,0,0],"kl":null}"#,
    ] {
        assert!(
            parse_index_line(bad).is_none(),
            "unknown key / bad optional field must be None: {bad}"
        );
    }
}
