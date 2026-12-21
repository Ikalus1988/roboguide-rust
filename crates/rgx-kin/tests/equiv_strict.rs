//! Issue #229 (T42): strict JSON validation for `rgx_kin::equiv`.
//!
//! `EquivModel::from_json` must not silently default/discard `name`,
//! `calibrated`, `source`, `note`, and `DomainSpec::from_json_value` must
//! reject wrong-typed fields, bad bounds, and non-finite values with readable
//! `EquivError::BadField` / `BadJson`. Missing or explicit `null` optional
//! fields keep their old defaults, and legacy `per_axis` / `j2_j3` / `samples`
//! domains still parse exactly as before.
//!
//! All inputs are inline synthetic JSON or committed synthetic fixtures; no
//! vendor data or controller connection is involved.

use rgx_kin::equiv::{DomainSpec, DomainVerdict, EquivError, EquivModel};
use serde_json::Value;

const SYNTH: &str = r#"{
  "name": "SYNTH planar arm",
  "calibrated": false,
  "tcp_zero": [100.0, 0.0, 50.0],
  "tcp_zero_wpr": [0.0, -90.0, 0.0],
  "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
  "j2": {"crank": [0.0, 0.0, 30.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
  "j3": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
  "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
  "j5": {"point": [80.0, 0.0, 50.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
  "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}
}"#;

const FIXTURE_MODEL: &str = include_str!("../../../tests/fixtures/equiv_synth_model.json");

fn base() -> Value {
    serde_json::from_str(SYNTH).expect("inline SYNTH must parse")
}

/// Mutate one field on the synthetic model and serialize it back.
fn mutated(edit: impl FnOnce(&mut Value)) -> String {
    let mut doc = base();
    edit(&mut doc);
    serde_json::to_string(&doc).expect("mutated JSON must serialize")
}

fn val(text: &str) -> Value {
    serde_json::from_str(text).expect("test JSON must parse")
}

fn expect_bad_model(json: &str, needles: &[&str]) -> String {
    let err = match EquivModel::from_json(json) {
        Ok(m) => panic!("expected BadField for {json}, got {m:?}"),
        Err(e) => e,
    };
    assert!(
        matches!(err, EquivError::BadField { .. }),
        "expected BadField for {json}, got {err:?}"
    );
    let msg = err.to_string();
    for needle in needles {
        assert!(
            msg.contains(needle),
            "error {msg:?} for {json} must contain {needle:?}"
        );
    }
    msg
}

fn expect_bad_domain(json: &str, needles: &[&str]) -> String {
    let err = match DomainSpec::from_json_value(&val(json)) {
        Ok(d) => panic!("expected BadField for {json}, got {d:?}"),
        Err(e) => e,
    };
    assert!(
        matches!(&err, EquivError::BadField { field, .. } if field == "domain"),
        "expected BadField(field=domain) for {json}, got {err:?}"
    );
    let msg = err.to_string();
    for needle in needles {
        assert!(
            msg.contains(needle),
            "error {msg:?} for {json} must contain {needle:?}"
        );
    }
    msg
}

// ── positive controls: valid models and legacy domains unchanged ────────

#[test]
fn valid_synth_parses_to_unchanged_values_and_zero_pose() {
    let m = EquivModel::from_json(SYNTH).expect("SYNTH must parse");
    assert_eq!(m.name, "SYNTH planar arm");
    assert!(!m.calibrated);
    assert_eq!(m.source, None);
    assert_eq!(m.note, None);
    assert_eq!(m.tcp_zero, [100.0, 0.0, 50.0]);
    assert_eq!(m.tcp_zero_wpr, [0.0, -90.0, 0.0]);
    assert_eq!(m.j1.point, [0.0, 0.0, 0.0]);
    assert_eq!(m.j2.crank, [0.0, 0.0, 30.0]);
    assert_eq!(m.j3.sign, -1.0);
    assert_eq!(m.j6.dir, [1.0, 0.0, 0.0]);
    assert!(m.domain.is_none());
    assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);

    let chain = m.forward(&[0.0; 6]).expect("FK must solve");
    assert_eq!(chain.tcp_position(), [100.0, 0.0, 50.0]);
    let pose = chain.tcp_pose();
    assert!((pose.w).abs() < 1e-9);
    assert!((pose.p + 90.0).abs() < 1e-9);
}

#[test]
fn fixture_model_still_parses_and_keeps_fields() {
    let m = EquivModel::from_json(FIXTURE_MODEL).expect("fixture model must parse");
    assert_eq!(m.name, "SYNTH equivalent arm");
    assert!(m.calibrated);
    assert!(
        m.source
            .as_deref()
            .is_some_and(|s| s.contains("synthetic fixture"))
    );
    assert!(m.note.as_deref().is_some_and(|s| s.contains("合成夹具")));
    assert_eq!(m.tcp_zero, [100.0, 0.0, 50.0]);
    assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);
}

#[test]
fn missing_and_null_optional_model_fields_keep_defaults() {
    for edit in [
        |doc: &mut Value| {
            let obj = doc.as_object_mut().unwrap();
            obj.remove("name");
            obj.remove("calibrated");
            obj.remove("source");
            obj.remove("note");
        },
        |doc: &mut Value| {
            let obj = doc.as_object_mut().unwrap();
            obj.insert("name".into(), Value::Null);
            obj.insert("calibrated".into(), Value::Null);
            obj.insert("source".into(), Value::Null);
            obj.insert("note".into(), Value::Null);
        },
    ] {
        let m = EquivModel::from_json(&mutated(edit)).expect("missing/null defaults must parse");
        assert_eq!(m.name, "equivalent model");
        assert!(!m.calibrated);
        assert_eq!(m.source, None);
        assert_eq!(m.note, None);
    }

    let m = EquivModel::from_json(&mutated(|doc| {
        let obj = doc.as_object_mut().unwrap();
        obj.insert("name".into(), Value::String("named".into()));
        obj.insert("calibrated".into(), Value::Bool(true));
        obj.insert("source".into(), Value::String("src".into()));
        obj.insert("note".into(), Value::String("nt".into()));
    }))
    .expect("explicit valid fields must parse");
    assert_eq!(m.name, "named");
    assert!(m.calibrated);
    assert_eq!(m.source.as_deref(), Some("src"));
    assert_eq!(m.note.as_deref(), Some("nt"));
}

#[test]
fn legacy_domain_format_keeps_semantics() {
    let with = SYNTH.replace(
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}"#,
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "domain": {"per_axis": [[-30, 30], [-50, 50], [-70, 20], [-90, 90], [-90, 90], [-90, 90]],
                 "j2_j3": [-20, 40, -60, 10], "samples": 48, "note": "synthetic"}"#,
    );
    let m = EquivModel::from_json(&with).expect("legacy domain must parse");
    let d = m.domain.as_ref().expect("domain present");
    assert_eq!(d.per_axis[0], [-30.0, 30.0]);
    assert_eq!(d.per_axis[2], [-70.0, 20.0]);
    assert_eq!(d.j2_j3, [-20.0, 40.0, -60.0, 10.0]);
    assert_eq!(d.samples, 48);
    assert_eq!(d.note.as_deref(), Some("synthetic"));
    assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::In);
    // Inclusive endpoints.
    assert_eq!(
        m.domain_verdict(&[30.0, 40.0, 10.0, 0.0, 0.0, 0.0]),
        DomainVerdict::In
    );
    match m.domain_verdict(&[30.001, 0.0, 0.0, 0.0, 0.0, 0.0]) {
        DomainVerdict::Out { reason } => assert!(reason.contains("J1"), "{reason}"),
        other => panic!("expected Out, got {other:?}"),
    }
    match m.domain_verdict(&[0.0, 45.0, 0.0, 0.0, 0.0, 0.0]) {
        DomainVerdict::Out { reason } => assert!(reason.contains("组合域"), "{reason}"),
        other => panic!("expected Out, got {other:?}"),
    }
}

#[test]
fn domain_null_and_degenerate_remain_undefined() {
    let with_null = SYNTH.replace(
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}"#,
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}, "domain": null"#,
    );
    let m = EquivModel::from_json(&with_null).expect("domain null must parse");
    assert!(m.domain.is_none());
    assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);

    let with_zero = SYNTH.replace(
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}"#,
        r#""j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "domain": {"per_axis": [[0, 0], [0, 0], [0, 0], [0, 0], [0, 0], [0, 0]],
                 "j2_j3": [0, 0, 0, 0], "samples": 0}"#,
    );
    let m = EquivModel::from_json(&with_zero).expect("degenerate domain must parse");
    assert!(m.domain.is_none());
    assert_eq!(m.domain_verdict(&[0.0; 6]), DomainVerdict::Undefined);
}

#[test]
fn domain_spec_legacy_direct_nested_and_couplings_parse() {
    let d = DomainSpec::from_json_value(&val(r#"{
          "j2": [-75, 76],
          "j3": [-133.7, 30],
          "joints": {"j1": [-180, 180], "j5": [0, 90]},
          "couplings": [{"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0}],
          "source": "synthetic",
          "note": "note"
        }"#))
    .expect("valid DomainSpec must parse");
    assert_eq!(d.joints[0], [-180.0, 180.0]);
    assert_eq!(d.joints[1], [-75.0, 76.0]);
    assert_eq!(d.joints[2], [-133.7, 30.0]);
    assert_eq!(d.joints[4], [0.0, 90.0]);
    assert_eq!(d.joints[5], [f64::NEG_INFINITY, f64::INFINITY]);
    assert_eq!(d.couplings.len(), 1);
    assert_eq!(d.source, "synthetic");
    assert_eq!(d.note, "note");
    assert!(d.contains(&[0.0, 0.0, 0.0, 0.0, 45.0, 0.0]));

    // Missing or null optional fields keep old defaults ("" / empty / null couplings).
    for json in [
        r#"{}"#,
        r#"{"source":null,"note":null,"couplings":null}"#,
        r#"{"couplings":[]}"#,
    ] {
        let d = DomainSpec::from_json_value(&val(json)).expect("empty/default DomainSpec");
        assert_eq!(d.source, "");
        assert_eq!(d.note, "");
        assert!(d.couplings.is_empty());
        assert_eq!(d.joints[0], [f64::NEG_INFINITY, f64::INFINITY]);
    }
}

// ── EquivModel strict negatives (old implementation accepted these) ─────

#[test]
fn model_rejects_wrong_typed_identity_fields() {
    for edit in [
        |doc: &mut Value| {
            doc["name"] = Value::from(123);
        },
        |doc: &mut Value| {
            doc["name"] = Value::Array(vec![]);
        },
        |doc: &mut Value| {
            doc["name"] = Value::String(String::new());
        },
        |doc: &mut Value| {
            doc["name"] = Value::String("   ".into());
        },
    ] {
        expect_bad_model(&mutated(edit), &["name"]);
    }

    for edit in [
        |doc: &mut Value| {
            doc["calibrated"] = Value::String("true".into());
        },
        |doc: &mut Value| {
            doc["calibrated"] = Value::from(1);
        },
        |doc: &mut Value| {
            doc["calibrated"] = Value::Array(vec![]);
        },
    ] {
        expect_bad_model(&mutated(edit), &["calibrated"]);
    }

    for edit in [
        |doc: &mut Value| {
            doc["source"] = Value::from(123);
        },
        |doc: &mut Value| {
            doc["source"] = Value::Array(vec![]);
        },
    ] {
        expect_bad_model(&mutated(edit), &["source"]);
    }

    for edit in [
        |doc: &mut Value| {
            doc["note"] = Value::from(123);
        },
        |doc: &mut Value| {
            doc["note"] = serde_json::json!({});
        },
    ] {
        expect_bad_model(&mutated(edit), &["note"]);
    }
}

#[test]
fn model_rejects_bad_geometry_types_and_shapes() {
    expect_bad_model(
        &mutated(|doc| doc["tcp_zero"] = serde_json::json!([0, 0, "x"])),
        &["tcp_zero"],
    );
    expect_bad_model(
        &mutated(|doc| doc["tcp_zero_wpr"] = serde_json::json!([0, 0])),
        &["tcp_zero_wpr"],
    );
    expect_bad_model(
        &mutated(|doc| doc["j1"]["sign"] = Value::String("1".into())),
        &["sign"],
    );
    expect_bad_model(
        &mutated(|doc| doc["j2"]["dir"] = serde_json::json!([0, 0])),
        &["dir"],
    );
    let err = EquivModel::from_json(&mutated(|doc| {
        doc.as_object_mut().unwrap().remove("j2");
    }))
    .expect_err("missing j2 must fail");
    assert!(matches!(err, EquivError::MissingField(_)), "{err:?}");
    assert!(err.to_string().contains("j2"), "{err}");
    expect_bad_model(&mutated(|doc| doc["j1"] = Value::from(1)), &["j1"]);

    // Top-level must be an object; malformed JSON stays BadJson.
    let err = EquivModel::from_json("[1,2,3]").expect_err("array root must fail");
    assert!(matches!(err, EquivError::BadField { .. }), "{err:?}");
    assert!(err.to_string().contains("model"), "{err}");
    let err = EquivModel::from_json("not json").expect_err("invalid JSON must fail");
    assert!(matches!(err, EquivError::BadJson(_)), "{err:?}");
}

// ── DomainSpec strict negatives ──────────────────────────────────────────

#[test]
fn domain_spec_rejects_bad_bounds_fields_and_types() {
    for json in ["null", "123", "[]", r#""x""#] {
        expect_bad_domain(json, &["domain"]);
    }

    expect_bad_domain(r#"{"j2":[0,"x"]}"#, &["j2"]);
    expect_bad_domain(r#"{"j2":[0]}"#, &["j2"]);
    expect_bad_domain(r#"{"j2":[0,1,2]}"#, &["j2"]);
    expect_bad_domain(r#"{"j2":123}"#, &["j2"]);
    expect_bad_domain(r#"{"j1":[0,0],"j2":123}"#, &["j2"]);
    expect_bad_domain(r#"{"j3":[1,0]}"#, &["j3", "lo"]);
    expect_bad_domain(r#"{"j4":[0,null]}"#, &["j4"]);
    expect_bad_domain(r#"{"joints":{"j2":[0,null]}}"#, &["j2"]);
    expect_bad_domain(r#"{"joints":{"j2":[5,1]}}"#, &["j2", "lo"]);
    expect_bad_domain(r#"{"joints":{"j9":[0,1]}}"#, &["unknown axis", "j9"]);
    expect_bad_domain(r#"{"joints":123}"#, &["joints"]);

    expect_bad_domain(r#"{"source":123}"#, &["source"]);
    expect_bad_domain(r#"{"source":[]}"#, &["source"]);
    expect_bad_domain(r#"{"note":[]}"#, &["note"]);
    expect_bad_domain(r#"{"note":{}}"#, &["note"]);

    expect_bad_domain(r#"{"couplings":"x"}"#, &["couplings"]);
    expect_bad_domain(r#"{"couplings":{}}"#, &["couplings"]);
    expect_bad_domain(
        r#"{"couplings":[{"coeffs":{"j2":1.0},"min":5,"max":1}]}"#,
        &["couplings[0]", "min"],
    );
}

// ── legacy `domain` block inside EquivModel strict negatives ────────────

fn with_domain_block(domain: Value) -> String {
    mutated(|doc| {
        doc["domain"] = domain;
    })
}

#[test]
fn legacy_model_domain_rejects_bad_shapes_bounds_and_types() {
    expect_bad_model(&with_domain_block(Value::from(123)), &["domain"]);

    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": 1
        })),
        &["domain.per_axis"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, "x"], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": 1
        })),
        &["domain.per_axis", "per_axis[1]"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [10, -10], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": 1
        })),
        &["domain.per_axis", "lo", "hi"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 10, -10],
            "samples": 1
        })),
        &["domain.j2_j3"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": 1,
            "note": 123
        })),
        &["domain.note"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": "many"
        })),
        &["domain.samples"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": -1
        })),
        &["domain.samples"],
    );
    expect_bad_model(
        &with_domain_block(serde_json::json!({
            "per_axis": [[0, 1], [0, 1], [0, 1], [0, 1], [0, 1], [0, 1]],
            "j2_j3": [0, 1, 0, 1],
            "samples": 1.5
        })),
        &["domain.samples"],
    );
}
