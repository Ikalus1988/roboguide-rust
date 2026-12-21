//! Issue #201: strict parsing for `TransformSpec::from_json` and
//! `parse_kin_calib_jsonl`.
//!
//! Wrong-typed optional fields (`frame`, transform `id`, sample `id`/`cfg`) must
//! fail loudly instead of silently falling back to Base / `tf_NNN` / `lineN` / None.

use rgx_kin::mimic::{TransformFrame, TransformSpec, parse_kin_calib_jsonl};

fn expect_err<T>(result: Result<T, String>, needles: &[&str]) -> String {
    let err = match result {
        Ok(_) => panic!("expected Err containing {needles:?}, got Ok"),
        Err(e) => e,
    };
    for needle in needles {
        assert!(
            err.contains(needle),
            "error {err:?} must contain {needle:?}"
        );
    }
    err
}

#[test]
fn transform_spec_frame_rejects_wrong_types_but_keeps_default_null_and_string_forms() {
    // Wrong type must error (previously silently fell back to Base).
    for bad in ["123", "[\"user\"]", "{\"frame\":\"user\"}", "true"] {
        let json = format!(r#"{{"frame":{bad},"transforms":[{{"id":"a"}}]}}"#);
        expect_err(
            TransformSpec::from_json(&json),
            &["frame", "must be a string"],
        );
    }

    // Missing / null / explicit string remain supported.
    let missing =
        TransformSpec::from_json(r#"{"transforms":[{"id":"a"}]}"#).expect("missing frame");
    assert_eq!(missing.frame, TransformFrame::Base);

    let null = TransformSpec::from_json(r#"{"frame":null,"transforms":[{"id":"a"}]}"#)
        .expect("null frame");
    assert_eq!(null.frame, TransformFrame::Base);

    let user = TransformSpec::from_json(
        r#"{"frame":"user","user_frame":[100,0,0,0,0,90],"transforms":[{"id":"a"}]}"#,
    )
    .expect("user frame");
    assert_eq!(user.frame, TransformFrame::User);
    assert_eq!(user.user_frame.x, 100.0);
    assert_eq!(user.user_frame.r, 90.0);

    expect_err(
        TransformSpec::from_json(r#"{"frame":"nope","transforms":[{"id":"a"}]}"#),
        &["unknown transform frame"],
    );
}

#[test]
fn transform_item_id_rejects_wrong_types_and_keeps_missing_null_and_existing_errors() {
    for bad in ["123", "false", "[1]", "{\"x\":1}"] {
        let json = format!(r#"{{"transforms":[{{"id":{bad}}}]}}"#);
        expect_err(
            TransformSpec::from_json(&json),
            &["transforms[0].id", "must be a string"],
        );
    }

    // Error must point at the offending position.
    let err = expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":"ok"},{"id":false}]}"#),
        &["transforms[1].id", "must be a string"],
    );
    assert!(err.contains("transforms[1].id"), "{err}");

    // Missing / null ids keep auto-id fallback.
    let missing =
        TransformSpec::from_json(r#"{"transforms":[{},{}]}"#).expect("missing ids autogen");
    assert_eq!(missing.transforms[0].id, "tf_000");
    assert_eq!(missing.transforms[1].id, "tf_001");

    let null = TransformSpec::from_json(r#"{"transforms":[{"id":null}]}"#).expect("null id");
    assert_eq!(null.transforms[0].id, "tf_000");

    // Existing validation stays intact.
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":""}]}"#),
        &["transforms[0].id is empty"],
    );
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":"   "}]}"#),
        &["transforms[0].id is empty"],
    );
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":"a"},{"id":"a"}]}"#),
        &["duplicate transform id"],
    );
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":"a","translate":[1,2,"x"]}]}"#),
        &["transforms[0].translate[2]", "must be a number"],
    );
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[{"id":"a","rotate_wpr_deg":[1,2]}]}"#),
        &["transforms[0].rotate_wpr_deg", "must have 3 numbers"],
    );
    expect_err(TransformSpec::from_json(r#"{"transforms":[]}"#), &["empty"]);
    expect_err(
        TransformSpec::from_json(r#"{"transforms":{}}"#),
        &["transforms"],
    );
    expect_err(
        TransformSpec::from_json(r#"{"transforms":[1]}"#),
        &["transforms[0]", "must be an object"],
    );
}

#[test]
fn kin_calib_rejects_non_object_top_level_rows_with_physical_line_numbers() {
    for bad in [
        "[]",
        "\"x\"",
        "123",
        "true",
        "null",
        "[{\"j_deg\":[0,0,0,0,0,0]}]",
    ] {
        let text = format!("\n{bad}\n");
        let err = expect_err(parse_kin_calib_jsonl(&text), &["line 2", "JSON object"]);
        assert!(err.contains("line 2"), "{err}");
    }
}

#[test]
fn kin_calib_id_wrong_types_error_with_line_number_and_null_or_missing_fall_back() {
    for bad in ["123", "true", "[\"x\"]", "{\"x\":1}"] {
        let text = format!("\n{{\"j_deg\":[0,0,0,0,0,0],\"id\":{bad}}}\n");
        expect_err(
            parse_kin_calib_jsonl(&text),
            &["line 2", "id", "must be a string"],
        );
    }

    // Physical line number still points past blank lines.
    let text =
        "{\"j_deg\":[0,0,0,0,0,0],\"id\":\"ok\"}\n\n{\"j_deg\":[0,0,0,0,0,0],\"id\":false}\n";
    expect_err(
        parse_kin_calib_jsonl(text),
        &["line 3", "id", "must be a string"],
    );

    let text = "\n{\"j_deg\":[0,0,0,0,0,0],\"id\":null}\n{\"j_deg\":[1,2,3,4,5,6]}\n";
    let got = parse_kin_calib_jsonl(text).expect("null/missing ids fallback");
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].id, "line2");
    assert_eq!(got[0].line, 2);
    assert_eq!(got[1].id, "line3");
    assert_eq!(got[1].line, 3);

    // Empty string remains accepted by the library (CLI --factory-out owns that check).
    let got = parse_kin_calib_jsonl("{\"id\":\"\",\"j_deg\":[0,0,0,0,0,0]}")
        .expect("empty id remains parser-level accepted");
    assert_eq!(got[0].id, "");
}

#[test]
fn kin_calib_cfg_wrong_types_error_with_line_number_and_null_keeps_none() {
    for bad in ["123", "[]", "false", "{}"] {
        let text = format!("\n{{\"j_deg\":[0,0,0,0,0,0],\"cfg\":{bad}}}\n");
        expect_err(
            parse_kin_calib_jsonl(&text),
            &["line 2", "cfg", "must be a string"],
        );
    }

    let text = "{\"j_deg\":[0,0,0,0,0,0]}\n\n{\"j_deg\":[1,2,3,4,5,6],\"cfg\":123}\n";
    expect_err(
        parse_kin_calib_jsonl(text),
        &["line 3", "cfg", "must be a string"],
    );

    let got = parse_kin_calib_jsonl(
        "{\"j_deg\":[0,0,0,0,0,0],\"cfg\":null}\n{\"j_deg\":[1,2,3,4,5,6]}\n",
    )
    .expect("null/missing cfg remain None");
    assert_eq!(got[0].cfg, None);
    assert_eq!(got[1].cfg, None);
}

#[test]
fn kin_calib_valid_input_contract_is_unchanged() {
    let text = "\n{\"id\":\"S0\",\"j_deg\":[0,0,0,0,0,0],\"cfg\":\"N D B, 0, 0, 0\"}\n\n{\"target_j_deg\":[1,2,3,4,5,6],\"xyzwpr_f2\":[1,2,3,4,5,6]}\n";
    let got = parse_kin_calib_jsonl(text).expect("parse");
    assert_eq!(got.len(), 2);

    assert_eq!(got[0].id, "S0");
    assert_eq!(got[0].frame, 0);
    assert_eq!(got[0].line, 2);
    assert_eq!(got[0].j_deg, [0.0; 6]);
    assert_eq!(got[0].xyzwpr_f2, None);
    assert_eq!(got[0].cfg.as_deref(), Some("N D B, 0, 0, 0"));

    assert_eq!(got[1].id, "line4");
    assert_eq!(got[1].frame, 1);
    assert_eq!(got[1].line, 4);
    assert_eq!(got[1].j_deg, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let pose = got[1].xyzwpr_f2.expect("xyzwpr_f2 parsed");
    assert_eq!(
        [pose.x, pose.y, pose.z, pose.w, pose.p, pose.r],
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
    assert_eq!(got[1].cfg, None);
}

#[test]
fn kin_calib_invalid_joints_and_pose_stay_errors_with_line_numbers() {
    expect_err(
        parse_kin_calib_jsonl("{\"id\":\"x\"}"),
        &["line 1", "j_deg"],
    );
    expect_err(
        parse_kin_calib_jsonl("\n{\"j_deg\":[1,2,3]}\n"),
        &["line 2", "j_deg must have 6 numbers"],
    );
    expect_err(
        parse_kin_calib_jsonl("{\"j_deg\":[1,2,3,4,5,\"x\"]}"),
        &["line 1", "j_deg[5]", "must be a number"],
    );
    expect_err(
        parse_kin_calib_jsonl("{\"j_deg\":[1,2,3,4,5,1e400]}"),
        &["line 1"],
    );
    expect_err(
        parse_kin_calib_jsonl("{\"j_deg\":[0,0,0,0,0,0],\"xyzwpr_f2\":[1,2,3]}"),
        &["line 1", "xyzwpr_f2", "6 numbers"],
    );
    expect_err(
        parse_kin_calib_jsonl("{\"j_deg\":[0,0,0,0,0,0],\"xyzwpr_f2\":\"bad\"}"),
        &["line 1", "xyzwpr_f2"],
    );
    expect_err(parse_kin_calib_jsonl(""), &["no samples in JSONL"]);
    expect_err(parse_kin_calib_jsonl("\n \n\t\n"), &["no samples in JSONL"]);
}
