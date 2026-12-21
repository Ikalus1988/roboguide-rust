//! Issue T35: strict JSON validation for `rgx-kin::config::ConfigConvention`.
//!
//! Optional fields (`gain` / `gain2` / `axis2` / `deadband_deg` / `quantity` /
//! `terms` / `calibrated`) with the wrong type or non-finite numbers must fail
//! loudly as `ConfigError::BadConvention` instead of being silently treated as
//! absent/default. Missing or explicit `null` fields keep their old defaults.
//!
//! All inputs are inline synthetic JSON or committed synthetic fixtures; no
//! vendor data or controller connection is involved.

use rgx_kin::config::{ConfigConvention, ConfigError, ConventionSource, Quantity};

fn base() -> serde_json::Value {
    serde_json::json!({
        "front": {"axis": 5, "threshold": 0.0},
        "up": {"axis": 3, "threshold": 0.0},
        "top": {"axis": 5, "threshold": 0.0},
        "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "turn_sign": 1.0
    })
}

/// Return `base()` with exactly one targeted mutation applied, so an error
/// cannot be caused by an unrelated malformed field.
fn mutated(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut doc = base();
    edit(&mut doc);
    serde_json::to_string(&doc).expect("test JSON must serialize")
}

/// Assert `from_json` rejects `json` with `BadConvention` and that the message
/// names the offending field(s). This prevents "false green" tests that only
/// check `is_err()` while failing for some unrelated parse reason.
fn expect_bad(json: &str, needles: &[&str]) -> String {
    let err = match ConfigConvention::from_json(json) {
        Ok(conv) => panic!("expected BadConvention for {json}, got {conv:?}"),
        Err(e) => e,
    };
    assert!(
        matches!(err, ConfigError::BadConvention(_)),
        "expected BadConvention for {json}, got {err:?}"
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

fn parse_ok(json: &str) -> ConfigConvention {
    ConfigConvention::from_json(json)
        .unwrap_or_else(|e| panic!("expected Ok for {json}, got {e:?}"))
}

#[test]
fn valid_minimal_and_null_defaults_are_accepted() {
    let conv = parse_ok(&serde_json::to_string(&base()).unwrap());
    let front = conv.front.expect("front rule");
    assert_eq!(front.axis, 4, "axis 5 => J5 index 4");
    assert_eq!(front.gain, 1.0);
    assert_eq!(front.axis2, None);
    assert_eq!(front.gain2, 1.0);
    assert_eq!(front.threshold, 0.0);
    assert_eq!(front.quantity, None);
    assert_eq!(front.deadband_deg, 0.0);
    let up = conv.up.expect("up rule");
    assert_eq!(up.axis, 2, "axis 3 => J3 index 2");
    let top = conv.top.expect("top rule");
    assert_eq!(top.axis, 4);
    assert_eq!(conv.turn_zero_deg, [0.0; 6]);
    assert_eq!(conv.turn_sign, 1.0);
    assert!(conv.synthetic, "missing calibrated => synthetic");
    assert_eq!(conv.source, ConventionSource::Fitted);

    // Every optional field explicitly null keeps the old defaults.
    let all_nulls = mutated(|doc| {
        let front = doc.get_mut("front").unwrap().as_object_mut().unwrap();
        front.insert("gain".into(), serde_json::Value::Null);
        front.insert("gain2".into(), serde_json::Value::Null);
        front.insert("axis2".into(), serde_json::Value::Null);
        front.insert("deadband_deg".into(), serde_json::Value::Null);
        front.insert("quantity".into(), serde_json::Value::Null);
        front.insert("terms".into(), serde_json::Value::Null);
        doc.as_object_mut()
            .unwrap()
            .insert("calibrated".into(), serde_json::Value::Null);
    });
    let conv_null = parse_ok(&all_nulls);
    assert_eq!(conv_null.front, conv.front);
    assert_eq!(conv_null.up, conv.up);
    assert_eq!(conv_null.top, conv.top);
    assert_eq!(conv_null.turn_zero_deg, conv.turn_zero_deg);
    assert_eq!(conv_null.turn_sign, conv.turn_sign);
    assert!(conv_null.synthetic);
    assert_eq!(conv_null.source, ConventionSource::Fitted);

    // A null rule means "letter unidentified" and takes part in no comparison.
    for letter in ["front", "up", "top"] {
        let json = mutated(|doc| {
            doc.as_object_mut()
                .unwrap()
                .insert(letter.into(), serde_json::Value::Null);
        });
        let conv = parse_ok(&json);
        let is_none = match letter {
            "front" => conv.front.is_none(),
            "up" => conv.up.is_none(),
            "top" => conv.top.is_none(),
            _ => unreachable!(),
        };
        assert!(is_none, "null {letter} must parse as None");
    }
    let all_rules_null = serde_json::json!({
        "front": null,
        "up": null,
        "top": null,
        "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        "turn_sign": 1.0
    });
    let conv = parse_ok(&serde_json::to_string(&all_rules_null).unwrap());
    assert_eq!(conv.known_letters(), [false, false, false]);
}

#[test]
fn calibrated_absent_null_false_true_map_to_synthetic_and_source() {
    let absent = parse_ok(&serde_json::to_string(&base()).unwrap());
    assert!(absent.synthetic);
    assert_eq!(absent.source, ConventionSource::Fitted);

    let null = mutated(|doc| {
        doc.as_object_mut()
            .unwrap()
            .insert("calibrated".into(), serde_json::Value::Null);
    });
    let null = parse_ok(&null);
    assert!(null.synthetic);
    assert_eq!(null.source, ConventionSource::Fitted);

    let false_ = mutated(|doc| {
        doc.as_object_mut()
            .unwrap()
            .insert("calibrated".into(), serde_json::Value::Bool(false));
    });
    let false_ = parse_ok(&false_);
    assert!(false_.synthetic);
    assert_eq!(false_.source, ConventionSource::Fitted);

    let true_ = mutated(|doc| {
        doc.as_object_mut()
            .unwrap()
            .insert("calibrated".into(), serde_json::Value::Bool(true));
    });
    let true_ = parse_ok(&true_);
    assert!(!true_.synthetic);
    assert_eq!(true_.source, ConventionSource::Calibrated);
}

#[test]
fn wrong_typed_optional_fields_are_rejected_with_field_names() {
    // deadband_deg: wrong type or negative
    for bad in [
        serde_json::json!("5"),
        serde_json::json!(false),
        serde_json::json!([]),
        serde_json::json!({}),
    ] {
        let json = mutated(|doc| {
            doc["front"]["deadband_deg"] = bad.clone();
        });
        expect_bad(&json, &["front", "deadband_deg"]);
    }
    let json = mutated(|doc| {
        doc["front"]["deadband_deg"] = serde_json::json!(-0.1);
    });
    expect_bad(&json, &["front", "deadband_deg", ">= 0"]);

    // gain / gain2 (flat form): wrong type
    for field in ["gain", "gain2"] {
        for bad in [
            serde_json::json!("2"),
            serde_json::json!(true),
            serde_json::json!([]),
            serde_json::json!({}),
        ] {
            let json = mutated(|doc| {
                doc["front"][field] = bad.clone();
            });
            expect_bad(&json, &["front", field]);
        }
    }

    // axis2: wrong type, negative, float, or out of range 1..6
    for bad in [
        serde_json::json!("3"),
        serde_json::json!(-1),
        serde_json::json!(7),
        serde_json::json!(2.5),
        serde_json::json!([]),
    ] {
        let json = mutated(|doc| {
            doc["front"]["axis2"] = bad.clone();
        });
        expect_bad(&json, &["front", "axis2"]);
    }

    // quantity: non-string or unknown string
    for bad in [
        serde_json::json!(123),
        serde_json::json!([]),
        serde_json::json!(true),
    ] {
        let json = mutated(|doc| {
            doc["front"]["quantity"] = bad.clone();
        });
        expect_bad(&json, &["front", "quantity"]);
    }
    let json = mutated(|doc| {
        doc["front"]["quantity"] = serde_json::json!("nope");
    });
    expect_bad(&json, &["front", "quantity", "nope"]);

    // Rule itself must be an object or null
    for bad in [
        serde_json::json!([]),
        serde_json::json!("x"),
        serde_json::json!(1),
    ] {
        let json = mutated(|doc| {
            doc["front"] = bad.clone();
        });
        expect_bad(&json, &["front"]);
    }

    // Top-level JSON must be an object
    expect_bad("[]", &["object"]);
    expect_bad("123", &["object"]);

    // threshold / axis keep failing when missing or wrong type
    let json = mutated(|doc| {
        doc["front"]["threshold"] = serde_json::json!("0");
    });
    expect_bad(&json, &["front", "threshold"]);
    let json = mutated(|doc| {
        doc["front"].as_object_mut().unwrap().remove("threshold");
    });
    expect_bad(&json, &["front", "threshold"]);
    for bad in [
        serde_json::json!("5"),
        serde_json::json!(0),
        serde_json::json!(7),
    ] {
        let json = mutated(|doc| {
            doc["front"]["axis"] = bad.clone();
        });
        expect_bad(&json, &["front", "axis"]);
    }
    let json = mutated(|doc| {
        doc["top"]["deadband_deg"] = serde_json::json!(false);
    });
    expect_bad(&json, &["top", "deadband_deg"]);
    let json = mutated(|doc| {
        doc["up"]["gain"] = serde_json::json!("2");
    });
    expect_bad(&json, &["up", "gain"]);
}

#[test]
fn geometry_branch_rejects_wrong_gain_type_and_unknown_quantity() {
    let json = mutated(|doc| {
        doc["front"] = serde_json::json!({
            "quantity": "elbow_angle_deg",
            "gain": "2",
            "threshold": 0.0
        });
    });
    expect_bad(&json, &["front", "gain"]);

    let json = mutated(|doc| {
        doc["front"] = serde_json::json!({
            "quantity": "elbow_angle_deg",
            "gain": [],
            "threshold": 0.0
        });
    });
    expect_bad(&json, &["front", "gain"]);

    // Valid geometry form with null/missing gain still defaults to 1.0.
    let json = mutated(|doc| {
        doc["front"] = serde_json::json!({
            "quantity": "elbow_angle_deg",
            "gain": null,
            "deadband_deg": null,
            "threshold": 0.0
        });
    });
    let conv = parse_ok(&json);
    let front = conv.front.unwrap();
    assert_eq!(front.quantity, Some(Quantity::ElbowAngleDeg));
    assert_eq!(front.gain, 1.0);
    assert_eq!(front.deadband_deg, 0.0);
}

#[test]
fn terms_field_must_be_array_and_entries_are_strict() {
    for bad in [
        serde_json::json!("x"),
        serde_json::json!({}),
        serde_json::json!(1),
        serde_json::json!(true),
    ] {
        let json = mutated(|doc| {
            doc["front"]["terms"] = bad.clone();
        });
        expect_bad(&json, &["front", "terms"]);
    }

    // Length / entry-shape errors keep failing loudly.
    for bad in [
        serde_json::json!([]),
        serde_json::json!([[1, 1], [2, 1], [3, 1]]),
        serde_json::json!([1]),
        serde_json::json!([[1]]),
        serde_json::json!([[1, 1, 1]]),
    ] {
        let json = mutated(|doc| {
            doc["front"]["terms"] = bad.clone();
        });
        expect_bad(&json, &["front", "terms"]);
    }

    // Per-entry axis: 0 / 7 / string must fail (not silently fall back).
    for bad_axis in [
        serde_json::json!(0),
        serde_json::json!(7),
        serde_json::json!("1"),
    ] {
        let json = mutated(|doc| {
            doc["front"]["terms"] = serde_json::json!([[bad_axis.clone(), 1.0]]);
        });
        expect_bad(&json, &["front", "terms", "axis"]);
    }

    // Per-entry gain: wrong type / bool / array must fail.
    for bad_gain in [
        serde_json::json!("x"),
        serde_json::json!(true),
        serde_json::json!([]),
    ] {
        let json = mutated(|doc| {
            doc["front"]["terms"] = serde_json::json!([[1, bad_gain.clone()]]);
        });
        expect_bad(&json, &["front", "terms", "gain"]);
    }
}

#[test]
fn turn_zero_and_turn_sign_are_strict() {
    let json = mutated(|doc| {
        doc["turn_zero_deg"] = serde_json::json!([0.0, 0.0, 0.0, 0.0, 0.0, "x"]);
    });
    expect_bad(&json, &["turn_zero_deg[5]"]);

    let json = mutated(|doc| {
        doc["turn_zero_deg"] = serde_json::json!([0.0, 0.0, 0.0, 0.0, 0.0, false]);
    });
    expect_bad(&json, &["turn_zero_deg[5]"]);

    let json = mutated(|doc| {
        doc["turn_zero_deg"] = serde_json::json!([0.0, 0.0, 0.0, 0.0, 0.0]);
    });
    expect_bad(&json, &["turn_zero_deg"]);

    let json = mutated(|doc| {
        doc["turn_zero_deg"] = serde_json::json!(null);
    });
    expect_bad(&json, &["turn_zero_deg"]);

    for bad in [
        serde_json::json!("1"),
        serde_json::json!(true),
        serde_json::json!([]),
    ] {
        let json = mutated(|doc| {
            doc["turn_sign"] = bad.clone();
        });
        expect_bad(&json, &["turn_sign"]);
    }

    let json = mutated(|doc| {
        doc["turn_sign"] = serde_json::json!(null);
    });
    expect_bad(&json, &["turn_sign"]);
}

#[test]
fn calibrated_non_boolean_is_rejected() {
    for bad in [
        serde_json::json!("true"),
        serde_json::json!(1),
        serde_json::json!([]),
        serde_json::json!({}),
    ] {
        let json = mutated(|doc| {
            doc.as_object_mut()
                .unwrap()
                .insert("calibrated".into(), bad.clone());
        });
        expect_bad(&json, &["calibrated"]);
    }
}

#[test]
fn finite_extremes_accepted_and_overflow_rejected() {
    let json = mutated(|doc| {
        doc["front"]["threshold"] = serde_json::json!(1e308);
        doc["front"]["gain"] = serde_json::json!(-1e308);
        doc["front"]["deadband_deg"] = serde_json::json!(1e308);
        doc["front"]["gain2"] = serde_json::json!(1e308);
        doc["front"]["axis2"] = serde_json::json!(3);
        doc["turn_zero_deg"] = serde_json::json!([1e308, 0.0, 0.0, 0.0, 0.0, 0.0]);
        doc["turn_sign"] = serde_json::json!(-1e308);
    });
    let conv = parse_ok(&json);
    let front = conv.front.unwrap();
    assert_eq!(front.threshold, 1e308);
    assert_eq!(front.gain, -1e308);
    assert_eq!(front.deadband_deg, 1e308);
    assert_eq!(front.gain2, 1e308);
    assert_eq!(front.axis2, Some(2));
    assert_eq!(conv.turn_zero_deg[0], 1e308);
    assert_eq!(conv.turn_sign, -1e308);

    // Overflowing JSON numbers must be rejected (either by the JSON parser or
    // by the finite-number guard; both map to BadConvention).
    let overflow = serde_json::to_string(&base()).unwrap().replacen(
        "\"threshold\":0.0",
        "\"threshold\":1e999",
        1,
    );
    assert_ne!(overflow, serde_json::to_string(&base()).unwrap());
    match ConfigConvention::from_json(&overflow) {
        Err(ConfigError::BadConvention(_)) => {}
        other => panic!("expected BadConvention for overflowing number, got {other:?}"),
    }
}

#[test]
fn terms_and_flat_forms_produce_the_same_rule() {
    let terms_json = mutated(|doc| {
        doc["up"] = serde_json::json!({
            "terms": [[2, -1], [3, -1]],
            "threshold": -90.0
        });
    });
    let flat_json = mutated(|doc| {
        doc["up"] = serde_json::json!({
            "axis": 2,
            "gain": -1.0,
            "axis2": 3,
            "gain2": -1.0,
            "threshold": -90.0
        });
    });
    let terms = parse_ok(&terms_json);
    let flat = parse_ok(&flat_json);
    assert_eq!(
        terms.up, flat.up,
        "terms and flat forms must parse identically"
    );
    for joints in [
        [0.0, 30.0, 60.0, 0.0, 0.0, 0.0],
        [0.0, 30.0, 30.0, 0.0, 0.0, 0.0],
        [0.0, 145.0, 0.0, 0.0, 0.0, 0.0],
    ] {
        assert_eq!(terms.derive(&joints), flat.derive(&joints), "{joints:?}");
    }

    // Single-term form keeps axis2 = None (and historical gain2 = 0.0).
    let single = parse_ok(&mutated(|doc| {
        doc["up"] = serde_json::json!({
            "terms": [[5, 1]],
            "threshold": 0.0
        });
    }));
    let up = single.up.unwrap();
    assert_eq!(up.axis, 4);
    assert_eq!(up.gain, 1.0);
    assert_eq!(up.axis2, None);
    assert_eq!(up.gain2, 0.0);

    // `terms: null` falls back to the flat axis branch.
    let terms_null = parse_ok(&mutated(|doc| {
        doc["front"]["terms"] = serde_json::Value::Null;
    }));
    let base_conv = parse_ok(&serde_json::to_string(&base()).unwrap());
    assert_eq!(terms_null.front, base_conv.front);
}

#[test]
fn existing_fixtures_parse_to_expected_values() {
    let cr14 = parse_ok(include_str!(
        "../../../tests/fixtures/config_convention_cr14.json"
    ));
    let front = cr14.front.expect("front");
    assert_eq!(front.axis, 4);
    assert_eq!(front.gain, 1.0);
    assert_eq!(front.axis2, None);
    assert_eq!(front.gain2, 1.0);
    assert_eq!(front.threshold, 0.0);
    assert_eq!(front.quantity, None);
    assert_eq!(front.deadband_deg, 0.0);
    let up = cr14.up.expect("up");
    assert_eq!(up.axis, 0);
    assert_eq!(up.gain, -1.0);
    assert_eq!(up.axis2, None);
    assert_eq!(up.gain2, 0.0);
    assert_eq!(up.threshold, 0.0);
    assert_eq!(up.quantity, Some(Quantity::ElbowAngleDeg));
    assert_eq!(up.deadband_deg, 0.0);
    assert_eq!(up.describe(), "-elbow_angle_deg > 0");
    let top = cr14.top.expect("top");
    assert_eq!(top.axis, 0);
    assert_eq!(top.gain, 1.0);
    assert_eq!(top.axis2, None);
    assert_eq!(top.gain2, 0.0);
    assert_eq!(top.threshold, 0.0);
    assert_eq!(top.quantity, Some(Quantity::WristXmm));
    assert_eq!(top.deadband_deg, 0.0);
    assert_eq!(top.describe(), "wrist_x_mm > 0");
    assert_eq!(cr14.turn_zero_deg, [0.0; 6]);
    assert_eq!(cr14.turn_sign, 1.0);
    assert!(!cr14.synthetic);
    assert_eq!(cr14.source, ConventionSource::Calibrated);

    let flat_rule = |axis: usize, threshold: f64| rgx_kin::config::LetterRule {
        axis,
        gain: 1.0,
        axis2: None,
        gain2: 1.0, // flat-form JSON default (LetterRule::new uses 0.0)
        threshold,
        quantity: None,
        deadband_deg: 0.0,
    };
    let selrate = parse_ok(include_str!(
        "../../../tests/fixtures/selrate_convention.json"
    ));
    assert_eq!(selrate.front, Some(flat_rule(0, 1000.0)));
    assert_eq!(selrate.up, Some(flat_rule(2, 1000.0)));
    assert_eq!(selrate.top, Some(flat_rule(4, 1000.0)));
    assert_eq!(selrate.turn_zero_deg, [0.0; 6]);
    assert_eq!(selrate.turn_sign, 1.0);
    assert!(selrate.synthetic);
    assert_eq!(selrate.source, ConventionSource::Fitted);

    let partial = parse_ok(include_str!(
        "../../../tests/fixtures/selrate_convention_partial.json"
    ));
    assert_eq!(partial.front, Some(flat_rule(4, 0.0)));
    let up = partial.up.expect("up");
    assert_eq!(up.axis, 1);
    assert_eq!(up.gain, -1.0);
    assert_eq!(up.axis2, Some(2));
    assert_eq!(up.gain2, -1.0);
    assert_eq!(up.threshold, -90.0);
    assert_eq!(up.quantity, None);
    assert_eq!(up.deadband_deg, 0.0);
    assert_eq!(partial.top, None);
    assert_eq!(partial.turn_zero_deg, [0.0; 6]);
    assert_eq!(partial.turn_sign, 1.0);
    assert!(partial.synthetic);
    assert_eq!(partial.source, ConventionSource::Fitted);
}
