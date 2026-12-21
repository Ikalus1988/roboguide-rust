//! Issue #223: strict JSON validation for `rgx-kin::limits`.
//!
//! Optional fields with the wrong type or non-finite numbers must fail loudly
//! (`BadCoupling` / `BadAcceptance` / `BadShape`) instead of being silently
//! treated as absent, and malformed `couplings` / model entries in
//! `LimitTable::from_json` must not be silently ignored.
//!
//! All inputs are inline synthetic JSON or committed synthetic fixtures; no
//! vendor data or controller connection is involved.

use rgx_kin::fk::KinematicModel;
use rgx_kin::limits::{AcceptanceSurface, CouplingLimit, LimitError, LimitTable};
use rgx_kin::model::parse_robot_def;

const SYNTH6: &str = include_str!("../../../tests/fixtures/synth6-3d.def");
const LIMITS_SYNTH6: &str = include_str!("../../../tests/fixtures/limits_synth6.json");
const G24_LIMITS_SYNTH: &str = include_str!("../../../tests/fixtures/g24_limits_synth.json");

fn val(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("test JSON must parse")
}

fn coupling_err(json: &str, needles: &[&str]) -> String {
    let err = match CouplingLimit::from_json_value(&val(json)) {
        Ok(c) => panic!("expected BadCoupling for {json}, got {c:?}"),
        Err(e) => e,
    };
    assert!(
        matches!(err, LimitError::BadCoupling(_)),
        "expected BadCoupling for {json}, got {err:?}"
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

fn acceptance_err(json: &str, needles: &[&str]) -> String {
    let err = match AcceptanceSurface::from_json_value(&val(json)) {
        Ok(a) => panic!("expected BadAcceptance for {json}, got {a:?}"),
        Err(e) => e,
    };
    assert!(
        matches!(err, LimitError::BadAcceptance(_)),
        "expected BadAcceptance for {json}, got {err:?}"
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

fn table_err(
    json: &str,
    needles: &[&str],
    variant: fn(&LimitError) -> bool,
    label: &str,
) -> String {
    let err = match LimitTable::from_json(json) {
        Ok(t) => panic!("expected {label} for {json}, got {t:?}"),
        Err(e) => e,
    };
    assert!(variant(&err), "expected {label} for {json}, got {err:?}");
    let msg = err.to_string();
    for needle in needles {
        assert!(
            msg.contains(needle),
            "error {msg:?} for {json} must contain {needle:?}"
        );
    }
    msg
}

fn is_bad_shape(e: &LimitError) -> bool {
    matches!(e, LimitError::BadShape(_))
}

fn is_bad_coupling(e: &LimitError) -> bool {
    matches!(e, LimitError::BadCoupling(_))
}

fn is_bad_acceptance(e: &LimitError) -> bool {
    matches!(e, LimitError::BadAcceptance(_))
}

const JOINTS_VALID: &str = "[[-180,180],[-180,180],[-180,180],[-180,180],[-180,180],[-180,180]]";

// ── CouplingLimit ───────────────────────────────────────────────────────

#[test]
fn coupling_rejects_wrong_typed_optional_fields_with_field_name() {
    // Pre-fix these were silently coerced to None / "" and accepted.
    coupling_err(r#"{"coeffs":{"j2":1.0},"min":0.0,"max":"oops"}"#, &["max"]);
    coupling_err(r#"{"coeffs":{"j2":1.0},"min":false,"max":10}"#, &["min"]);
    coupling_err(r#"{"coeffs":{"j2":1.0},"min":0,"source":123}"#, &["source"]);
    coupling_err(
        r#"{"coeffs":{"j2":1.0},"max":1,"source":["x"]}"#,
        &["source"],
    );
    coupling_err(r#"{"coeffs":{"j2":1.0},"min":{},"max":10}"#, &["min"]);
    coupling_err(r#"{"coeffs":{"j2":1.0},"min":0,"max":[]}"#, &["max"]);
    coupling_err(r#"{"coeffs":{"j2":"1"},"max":1}"#, &["j2"]);
    coupling_err(r#"{"coeffs":{"j2":true},"max":1}"#, &["j2"]);
}

#[test]
fn coupling_keeps_missing_and_null_bounds_and_source() {
    // Explicit null / missing remain supported.
    let c = CouplingLimit::from_json_value(&val(
        r#"{"coeffs":{"j2":1.0,"j3":1.0},"min":null,"max":65}"#,
    ))
    .expect("min null is allowed");
    assert_eq!(c.min, None);
    assert_eq!(c.max, Some(65.0));
    assert_eq!(c.source, "");

    let c =
        CouplingLimit::from_json_value(&val(r#"{"coeffs":{"j2":1.0},"min":-61,"source":null}"#))
            .expect("source null is allowed");
    assert_eq!(c.min, Some(-61.0));
    assert_eq!(c.max, None);
    assert_eq!(c.source, "");

    // Both absent / both null still error.
    coupling_err(r#"{"coeffs":{"j2":1.0}}"#, &["min/max"]);
    coupling_err(
        r#"{"coeffs":{"j2":1.0},"min":null,"max":null}"#,
        &["min/max"],
    );
    // Inverted bounds still error.
    coupling_err(
        r#"{"coeffs":{"j2":1.0},"min":5,"max":1}"#,
        &["min 5 > max 1"],
    );
    // Existing coeffs validation still errors.
    coupling_err(r#"{"coeffs":{},"max":1}"#, &["empty"]);
    coupling_err(r#"{"coeffs":{"jj":1.0},"max":1}"#, &["unknown axis"]);
    coupling_err(r#"{"coeffs":"j2","max":1}"#, &["coeffs"]);
    coupling_err(r#"{"min":0}"#, &["coeffs"]);
}

#[test]
fn coupling_positive_control_behavior_unchanged() {
    let c = CouplingLimit::from_json_value(&val(
        r#"{"coeffs":{"j2":1,"j3":1},"min":-61,"max":65,"source":"ok"}"#,
    ))
    .expect("valid coupling");
    assert_eq!(c.coeffs, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    assert_eq!(c.min, Some(-61.0));
    assert_eq!(c.max, Some(65.0));
    assert_eq!(c.source, "ok");
    assert_eq!(c.describe(), "J2+J3 ∈ [-61, 65]");
    assert_eq!(c.evaluate(&[0.0, 30.0, 20.0, 0.0, 0.0, 0.0]), 50.0);
    assert!(c.contains(&[0.0, 30.0, 20.0, 0.0, 0.0, 0.0]));
    // Inclusive endpoints with 1e-9 tolerance.
    assert!(c.contains(&[0.0, 0.0, -61.0, 0.0, 0.0, 0.0]));
    assert!(c.contains(&[0.0, 65.0, 0.0, 0.0, 0.0, 0.0]));
    assert!(!c.contains(&[0.0, 76.0, 0.0, 0.0, 0.0, 0.0]));
    assert!(!c.contains(&[0.0, 0.0, -70.0, 0.0, 0.0, 0.0]));

    // Unknown extra fields remain ignored for forward compatibility.
    let extra = CouplingLimit::from_json_value(&val(
        r#"{"coeffs":{"j2":1.0},"min":0,"max":10,"source":"ok","extra":"ignored"}"#,
    ))
    .expect("unknown field ignored");
    assert_eq!(extra.source, "ok");

    // Zero coefficients remain valid (unused axes).
    let zero =
        CouplingLimit::from_json_value(&val(r#"{"coeffs":{"j2":0,"j3":0},"min":-1,"max":1}"#))
            .expect("zero coeffs allowed");
    assert_eq!(zero.coeffs, [0.0; 6]);
    assert!(zero.contains(&[0.0; 6]));
}

// ── AcceptanceSurface ───────────────────────────────────────────────────

#[test]
fn acceptance_rejects_wrong_typed_optional_fields_with_field_name() {
    // Pre-fix: max string / min bool / source number were silently accepted.
    acceptance_err(
        r#"{"min_j2_plus_j3":-45,"max_wrist_x_mm":"oops"}"#,
        &["max_wrist_x_mm"],
    );
    acceptance_err(r#"{"min_j2_plus_j3":true}"#, &["min_j2_plus_j3"]);
    acceptance_err(
        r#"{"min_j2_plus_j3":-45,"max_wrist_x_mm":0,"source":42}"#,
        &["source"],
    );
    acceptance_err(r#"{"min_j2_plus_j3":-45,"source":{"x":1}}"#, &["source"]);
    acceptance_err(
        r#"{"min_j2_plus_j3":[],"max_wrist_x_mm":817}"#,
        &["min_j2_plus_j3"],
    );
    acceptance_err(
        r#"{"min_j2_plus_j3":-45,"max_wrist_x_mm":null,"source":false}"#,
        &["source"],
    );
}

#[test]
fn acceptance_keeps_missing_and_null_fields_and_existing_errors() {
    let a =
        AcceptanceSurface::from_json_value(&val(r#"{"min_j2_plus_j3":-45,"max_wrist_x_mm":null}"#))
            .expect("max null compatible");
    assert_eq!(a.min_j2_plus_j3, Some(-45.0));
    assert_eq!(a.max_wrist_x_mm, None);
    assert_eq!(a.source, "");

    let a = AcceptanceSurface::from_json_value(&val(r#"{"max_wrist_x_mm":817,"source":null}"#))
        .expect("source null compatible");
    assert_eq!(a.min_j2_plus_j3, None);
    assert_eq!(a.max_wrist_x_mm, Some(817.0));
    assert_eq!(a.source, "");

    acceptance_err(r#"{}"#, &["at least one"]);
    acceptance_err(
        r#"{"min_j2_plus_j3":null,"max_wrist_x_mm":null}"#,
        &["at least one"],
    );
    acceptance_err(r#"[]"#, &["object"]);
}

#[test]
fn acceptance_positive_control_behavior_unchanged() {
    let model = parse_robot_def(SYNTH6).expect("synthetic model parses");
    let a = AcceptanceSurface::from_json_value(&val(
        r#"{"min_j2_plus_j3":-45.5,"max_wrist_x_mm":817.3631,"source":"ok"}"#,
    ))
    .expect("valid acceptance");
    assert_eq!(a.min_j2_plus_j3, Some(-45.5));
    assert_eq!(a.max_wrist_x_mm, Some(817.3631));
    assert_eq!(a.source, "ok");

    // J2+J3 bound: inside/at boundary accepted (assuming wrist x passes via huge max).
    let wide =
        AcceptanceSurface::from_json_value(&val(r#"{"min_j2_plus_j3":-45,"max_wrist_x_mm":1e9}"#))
            .expect("wide");
    assert!(wide.contains(&model, &[0.0, -20.0, -25.0, 0.0, 0.0, 0.0]));
    assert!(!wide.contains(&model, &[0.0, -30.0, -20.0, 0.0, 0.0, 0.0]));

    // Wrist bound: derive actual wrist_x from the model and straddle it.
    let joints = [0.0; 6];
    let wx = model
        .geometry("wrist_x_mm", &joints)
        .expect("synthetic model provides wrist_x_mm");
    let inside =
        AcceptanceSurface::from_json_value(&val(&format!(r#"{{"max_wrist_x_mm":{}}}"#, wx + 1.0)))
            .expect("inside surface");
    let outside =
        AcceptanceSurface::from_json_value(&val(&format!(r#"{{"max_wrist_x_mm":{}}}"#, wx - 1.0)))
            .expect("outside surface");
    assert!(inside.contains(&model, &joints));
    assert!(!outside.contains(&model, &joints));
    // Parse the literal positive fixture fields too.
    assert_eq!(a.max_wrist_x_mm, Some(817.3631));
}

// ── LimitTable ──────────────────────────────────────────────────────────

#[test]
fn table_rejects_bad_source_and_bad_couplings_shape() {
    // source present but non-string => BadShape naming model + source.
    table_err(
        &format!(r#"{{"M":{{"joints":{JOINTS_VALID},"source":123}}}}"#),
        &["M", "source", "string"],
        is_bad_shape,
        "BadShape",
    );
    table_err(
        &format!(r#"{{"M":{{"joints":{JOINTS_VALID},"source":[]}}}}"#),
        &["M", "source"],
        is_bad_shape,
        "BadShape",
    );

    // couplings present but non-array => BadShape (previously silently ignored
    // as "no couplings", which would let reach/selrate accept out-of-window poses).
    for bad in [r#"{"j2":1}"#, r#""x""#, "1", "true"] {
        table_err(
            &format!(r#"{{"M":{{"joints":{JOINTS_VALID},"couplings":{bad}}}}}"#),
            &["M", "couplings", "array"],
            is_bad_shape,
            "BadShape",
        );
    }

    // couplings array with malformed entries => BadCoupling from item parser.
    table_err(
        &format!(r#"{{"M":{{"joints":{JOINTS_VALID},"couplings":[null]}}}}"#),
        &["object"],
        is_bad_coupling,
        "BadCoupling",
    );
    table_err(
        &format!(
            r#"{{"M":{{"joints":{JOINTS_VALID},"couplings":[{{"coeffs":{{"j2":1}},"max":"x"}}]}}}}"#
        ),
        &["max"],
        is_bad_coupling,
        "BadCoupling",
    );
    // One valid item + one bad item must still Err (no partial skip).
    table_err(
        &format!(
            r#"{{"M":{{"joints":{JOINTS_VALID},"couplings":[{{"coeffs":{{"j2":1}},"min":0,"max":10}},{{"coeffs":{{"j2":1}},"max":"x"}}]}}}}"#
        ),
        &["max"],
        is_bad_coupling,
        "BadCoupling",
    );
}

#[test]
fn table_rejects_non_object_entries_and_bad_acceptance() {
    // Non-object model entries must say so (previously fell into "missing joints").
    for bad in [r#""not-object""#, "123", "true", "[]", "null"] {
        table_err(
            &format!(r#"{{"M":{bad}}}"#),
            &["M", "must be an object"],
            is_bad_shape,
            "BadShape",
        );
    }
    // Top level must be object.
    table_err(
        r#"["M"]"#,
        &["top level", "object"],
        is_bad_shape,
        "BadShape",
    );
    table_err(r#""M""#, &["top level", "object"], is_bad_shape, "BadShape");

    // acceptance errors propagate as BadAcceptance.
    table_err(
        &format!(
            r#"{{"M":{{"joints":{JOINTS_VALID},"acceptance":{{"min_j2_plus_j3":-45,"max_wrist_x_mm":"oops"}}}}}}"#
        ),
        &["max_wrist_x_mm"],
        is_bad_acceptance,
        "BadAcceptance",
    );
    table_err(
        &format!(
            r#"{{"M":{{"joints":{JOINTS_VALID},"acceptance":{{"min_j2_plus_j3":-45,"source":42}}}}}}"#
        ),
        &["source"],
        is_bad_acceptance,
        "BadAcceptance",
    );
    table_err(
        &format!(r#"{{"M":{{"joints":{JOINTS_VALID},"acceptance":{{}}}}}}"#),
        &["at least one"],
        is_bad_acceptance,
        "BadAcceptance",
    );
}

#[test]
fn table_accepts_null_or_missing_optional_sections() {
    let json = format!(
        r#"{{
          "M1": {{"joints":{JOINTS_VALID},"source":null,"couplings":null,"acceptance":null}},
          "M2": {{"joints":{JOINTS_VALID},"couplings":[]}},
          "M3": {{"joints":{JOINTS_VALID}}}
        }}"#
    );
    let table = LimitTable::from_json(&json).expect("null/empty optional sections");
    assert_eq!(table.get("M1").unwrap().source, "");
    assert!(table.couplings("M1").unwrap().is_empty());
    assert!(table.acceptance("M1").unwrap().is_none());
    assert!(table.couplings("M2").unwrap().is_empty());
    assert!(table.acceptance("M2").unwrap().is_none());
    assert_eq!(table.get("M3").unwrap().source, "");
    assert_eq!(table.model_names(), vec!["M1", "M2", "M3"]);
}

#[test]
fn table_keeps_existing_joints_validation_errors() {
    // Length error stays BadShape.
    table_err(
        r#"{"M":{"joints":[[0,1],[0,1],[0,1],[0,1],[0,1]]}}"#,
        &["6 pairs"],
        is_bad_shape,
        "BadShape",
    );
    // Inverted pair stays Inverted.
    let err = LimitTable::from_json(r#"{"M":{"joints":[[10,-10],[0,0],[0,0],[0,0],[0,0],[0,0]]}}"#)
        .unwrap_err();
    assert!(matches!(err, LimitError::Inverted { joint: 1, .. }));
    // Non-number pair element stays NotFinite (existing variant preserved).
    let err = LimitTable::from_json(r#"{"M":{"joints":[["x",1],[0,0],[0,0],[0,0],[0,0],[0,0]]}}"#)
        .unwrap_err();
    assert!(matches!(err, LimitError::NotFinite { joint: 1 }));
}

#[test]
fn table_positive_controls_on_committed_synthetic_fixtures() {
    // limits_synth6.json: plain box limits, no couplings/acceptance.
    let t = LimitTable::from_json(LIMITS_SYNTH6).expect("limits_synth6 parses");
    let l = t.get("SYNTH 6AX").expect("SYNTH 6AX present");
    assert_eq!(l.joints, [[-180.0, 180.0]; 6]);
    assert!(l.source.contains("synthetic"));
    assert!(t.couplings("SYNTH 6AX").unwrap().is_empty());
    assert!(t.acceptance("SYNTH 6AX").unwrap().is_none());
    assert!(l.contains(&[0.0; 6]));
    assert!(l.contains(&[180.0, -180.0, 180.0, -180.0, 180.0, -180.0]));
    assert!(!l.contains(&[180.001, 0.0, 0.0, 0.0, 0.0, 0.0]));

    // g24_limits_synth.json: box limits + coupling window.
    let t = LimitTable::from_json(G24_LIMITS_SYNTH).expect("g24_limits_synth parses");
    let l = t.get("SYNTH 6AX").expect("SYNTH 6AX present");
    assert_eq!(
        l.joints,
        [
            [-170.0, 170.0],
            [-66.0, 100.0],
            [-139.789, 244.0],
            [-190.0, 190.0],
            [-120.0, 120.0],
            [-360.0, 360.0],
        ]
    );
    let cs = t.couplings("SYNTH 6AX").expect("couplings query");
    assert_eq!(cs.len(), 1);
    assert_eq!(cs[0].coeffs, [0.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    assert_eq!(cs[0].min, Some(-61.8));
    assert_eq!(cs[0].max, Some(65.82));
    assert!(cs[0].source.contains("synthetic"));
    assert_eq!(cs[0].describe(), "J2+J3 ∈ [-61.8, 65.82]");
    assert_eq!(cs[0].evaluate(&[0.0, 10.0, 20.0, 0.0, 0.0, 0.0]), 30.0);
    assert!(cs[0].contains(&[0.0, 10.0, 20.0, 0.0, 0.0, 0.0]));
    assert!(cs[0].contains(&[0.0, 0.0, -61.8, 0.0, 0.0, 0.0]));
    assert!(cs[0].contains(&[0.0, 65.82, 0.0, 0.0, 0.0, 0.0]));
    assert!(!cs[0].contains(&[0.0, 76.0, 0.0, 0.0, 0.0, 0.0]));
    assert!(!cs[0].contains(&[0.0, 0.0, -70.0, 0.0, 0.0, 0.0]));
    assert!(t.acceptance("SYNTH 6AX").unwrap().is_none());

    // Normalization / query semantics unchanged.
    assert_eq!(t.get("SYNTH 6AX-3d").unwrap().joints[0], [-170.0, 170.0]);
    assert_eq!(t.couplings("SYNTH 6AX-3d").unwrap().len(), 1);
    assert!(matches!(
        t.get("NOT IN TABLE"),
        Err(LimitError::UnknownModel(_))
    ));
}
