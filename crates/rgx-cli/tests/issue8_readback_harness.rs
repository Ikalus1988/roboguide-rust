//! Issue #8 判据①「真实仿真/控制器侧摆姿回读到位」离线验收 harness。
//!
//! 口径（docs/issue8-criterion1-readback-prep.md）：
//! - 输入 1：`rgx kin augment --out <accepted.jsonl>` 产出的 accepted 变体 JSONL
//!   （每行有 `id` / `j_deg` / `target_xyzwpr_f2` / `xyzwpr_f2` / `pending_real_readback=true`）。
//! - 输入 2：仿真侧/控制器回读 JSONL（一 variant 一行）：
//!   `{"variant_id": "...", "arrived": true, "j_deg_readback": [6], "xyzwpr_readback": [6], "error": null, "source": "robo_guide_sim"}`；
//!   `j_deg_readback` 与 `xyzwpr_readback` 至少给一个；`arrived=true` 才代表到位；
//!   `source` 必填（真跑必须是真仿真/控制器来源，mock 夹具的 source 显式标 synthetic-mock）。
//! - 判据：accepted 集合与 readback 集合逐 id 精确相等（缺/多/重复即 FAIL）；每行 arrived=true
//!   且 error 为空；回读关节经 `rgx_kin::fk::forward` 或回读位姿对 accepted 的 target_xyzwpr_f2
//!   位置 ≤0.05mm、姿态测地角 ≤0.01°（与 G3.1/mimic 离线门同口径）；任一行违规 ⇒ Err。
//!
//! 真实数据未提供时，env 驱动测试显式 SKIP（绝不把 mock/离线 pass 说成真实回读）；
//! mock 夹具只用于证明 harness 正负控有牙。

use std::collections::BTreeMap;
use std::path::PathBuf;

use rgx_kin::fk::forward;
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::pose::{Pose, rotation_angle_deg};
use serde_json::Value;

const GATE_POS_MM: f64 = 0.05;
const GATE_ORI_DEG: f64 = 0.01;

#[derive(Debug, Clone)]
struct ReadbackReport {
    samples: usize,
    max_pos_mm: f64,
    max_ori_deg: f64,
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn load_model(path: &std::path::Path) -> RobotModel {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read model {}: {e}", path.display()));
    parse_robot_def(&text).unwrap_or_else(|e| panic!("parse model {}: {e}", path.display()))
}

fn load_jsonl_values(path: &std::path::Path) -> Vec<Value> {
    let text =
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    parse_jsonl_values(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn parse_jsonl_values(text: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: Value =
            serde_json::from_str(line).map_err(|e| format!("line {}: not JSON: {e}", n + 1))?;
        if !v.is_object() {
            return Err(format!("line {}: row must be a JSON object", n + 1));
        }
        out.push(v);
    }
    Ok(out)
}

fn parse_pose_array(v: Option<&Value>, what: &str) -> Result<Pose, String> {
    let arr = v
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{what} must be [x,y,z,w,p,r]"))?;
    if arr.len() != 6 {
        return Err(format!("{what} must have 6 numbers, got {}", arr.len()));
    }
    let mut n = [0.0f64; 6];
    for (i, x) in arr.iter().enumerate() {
        let f = x
            .as_f64()
            .ok_or_else(|| format!("{what}[{i}] must be a number"))?;
        if !f.is_finite() {
            return Err(format!("{what}[{i}] must be finite, got {f}"));
        }
        n[i] = f;
    }
    Ok(Pose::new(n[0], n[1], n[2], n[3], n[4], n[5]))
}

fn pose_array(p: Pose) -> [f64; 6] {
    [p.x, p.y, p.z, p.w, p.p, p.r]
}

fn position_distance_mm(a: &Pose, b: &Pose) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn parse_id(v: &Value, field: &str, line: usize) -> Result<String, String> {
    let s = v
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("line {line}: {field} must be a non-empty string"))?;
    if s.trim().is_empty() {
        return Err(format!("line {line}: {field} must be non-empty"));
    }
    Ok(s.to_string())
}

/// 独立可复核的纯函数：给 accepted + readback 两批行，返回通过报告或逐条错误。
fn evaluate_readback(
    accepted: &[Value],
    readback: &[Value],
    model: &RobotModel,
    gate_pos_mm: f64,
    gate_ori_deg: f64,
) -> Result<ReadbackReport, Vec<String>> {
    let mut errors: Vec<String> = Vec::new();
    let mut accepted_by_id: BTreeMap<String, Value> = BTreeMap::new();
    for (i, row) in accepted.iter().enumerate() {
        let line = i + 1;
        let id = match parse_id(row, "id", line) {
            Ok(id) => id,
            Err(e) => {
                errors.push(format!("accepted {e}"));
                continue;
            }
        };
        if accepted_by_id.insert(id.clone(), row.clone()).is_some() {
            errors.push(format!("accepted duplicate variant id {id}"));
        }
    }
    if accepted_by_id.is_empty() {
        errors.push("accepted set is empty".to_string());
    }

    // 校验每行 readback 的字段类型与基本契约；坏行仍按 id 记账，但不会被当成通过。
    let mut readback_by_id: BTreeMap<String, (usize, Value)> = BTreeMap::new();
    for (i, row) in readback.iter().enumerate() {
        let line = i + 1;
        let tag = match parse_id(row, "variant_id", line) {
            Ok(id) => id,
            Err(e) => {
                errors.push(format!("readback {e}"));
                continue;
            }
        };
        if let Some((prev_line, _)) = readback_by_id.get(&tag) {
            errors.push(format!(
                "readback duplicate variant_id {tag} (lines {prev_line} and {line})"
            ));
            continue;
        }
        // arrived：必须 bool true。
        match row.get("arrived") {
            Some(Value::Bool(true)) => {}
            Some(Value::Bool(false)) => errors.push(format!("{tag}: arrived=false（未到位）")),
            Some(other) => errors.push(format!("{tag}: arrived must be boolean true, got {other}")),
            None => errors.push(format!("{tag}: missing required field arrived")),
        }
        // error：缺省/null 才为空；非空字符串 ⇒ 控制器/仿真报告错误。
        match row.get("error") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s.trim().is_empty() => {}
            Some(Value::String(s)) => errors.push(format!("{tag}: simulator error: {s}")),
            Some(other) => errors.push(format!("{tag}: error must be string or null, got {other}")),
        }
        // source：必填非空，防丢来源。
        match row.get("source") {
            Some(Value::String(s)) if !s.trim().is_empty() => {}
            Some(Value::String(_)) => errors.push(format!("{tag}: source must be non-empty")),
            Some(other) => errors.push(format!(
                "{tag}: source must be a non-empty string, got {other}"
            )),
            None => errors.push(format!("{tag}: missing required field source")),
        }
        // 回读关节/位姿（至少一种；出现则严格 6 个有限数）。
        let j_read = match row.get("j_deg_readback") {
            None | Some(Value::Null) => None,
            Some(Value::Array(a)) => {
                let mut n = [0.0f64; 6];
                if a.len() != 6 {
                    errors.push(format!(
                        "{tag}: j_deg_readback must have 6 numbers, got {}",
                        a.len()
                    ));
                    None
                } else {
                    let mut ok = true;
                    for (k, x) in a.iter().enumerate() {
                        match x.as_f64().filter(|v| v.is_finite()) {
                            Some(f) => n[k] = f,
                            None => {
                                errors.push(format!(
                                    "{tag}: j_deg_readback[{k}] must be a finite number, got {x}"
                                ));
                                ok = false;
                            }
                        }
                    }
                    ok.then_some(n)
                }
            }
            Some(other) => {
                errors.push(format!(
                    "{tag}: j_deg_readback must be [6 finite numbers] or null, got {other}"
                ));
                None
            }
        };
        let pose_read = match row.get("xyzwpr_readback") {
            None | Some(Value::Null) => None,
            Some(v) => match parse_pose_array(Some(v), &format!("{tag}: xyzwpr_readback")) {
                Ok(p) => Some(p),
                Err(e) => {
                    errors.push(e);
                    None
                }
            },
        };
        if j_read.is_none()
            && pose_read.is_none()
            && !matches!(row.get("j_deg_readback"), Some(v) if !v.is_null())
            && !matches!(row.get("xyzwpr_readback"), Some(v) if !v.is_null())
        {
            errors.push(format!(
                "{tag}: needs at least one of j_deg_readback / xyzwpr_readback"
            ));
        }
        readback_by_id.insert(tag, (line, row.clone()));
    }

    // 集合精确相等：缺/多都违规。
    for id in accepted_by_id.keys() {
        if !readback_by_id.contains_key(id) {
            errors.push(format!("missing readback for accepted variant {id}"));
        }
    }
    for id in readback_by_id.keys() {
        if !accepted_by_id.contains_key(id) {
            errors.push(format!("unexpected readback variant id {id}"));
        }
    }

    let mut samples = 0usize;
    let mut max_pos = 0.0f64;
    let mut max_ori = 0.0f64;
    for (id, accepted_row) in &accepted_by_id {
        let Some((line, rb)) = readback_by_id.get(id) else {
            continue;
        };
        let target = match parse_pose_array(
            accepted_row.get("target_xyzwpr_f2"),
            &format!("accepted {id}: target_xyzwpr_f2"),
        ) {
            Ok(p) => p,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        let mut measures: Vec<(String, Pose)> = Vec::new();
        if let Some(j) = rb.get("j_deg_readback").and_then(Value::as_array)
            && j.len() == 6
            && j.iter().all(|x| x.as_f64().is_some_and(|v| v.is_finite()))
        {
            let mut jj = [0.0f64; 6];
            let mut ok = true;
            for (k, x) in j.iter().enumerate() {
                match x.as_f64() {
                    Some(v) if v.is_finite() => jj[k] = v,
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                match forward(model, &jj) {
                    Ok(chain) => {
                        measures.push(("FK(j_deg_readback)".to_string(), chain.tcp_pose()))
                    }
                    Err(e) => errors.push(format!("{id}: FK on readback joints failed: {e}")),
                }
            }
        }
        if let Some(pose_val) = rb.get("xyzwpr_readback").filter(|v| !v.is_null()) {
            match parse_pose_array(Some(pose_val), &format!("{id}: xyzwpr_readback")) {
                Ok(p) => measures.push(("xyzwpr_readback".to_string(), p)),
                Err(e) => errors.push(e),
            }
        }
        if !measures.is_empty() {
            samples += 1;
        }
        for (label, got) in measures {
            let d_mm = position_distance_mm(&got, &target);
            let d_deg = rotation_angle_deg(&got, &target);
            if !d_mm.is_finite() || !d_deg.is_finite() {
                errors.push(format!(
                    "{id}: {label} deviation is non-finite (pos={d_mm}, ori={d_deg})"
                ));
                continue;
            }
            max_pos = max_pos.max(d_mm);
            max_ori = max_ori.max(d_deg);
            if d_mm > gate_pos_mm || d_deg > gate_ori_deg {
                errors.push(format!(
                    "{id}: {label} exceeds gate {gate_pos_mm}mm/{gate_ori_deg}deg: pos={d_mm:.4}mm ori={d_deg:.4}deg (readback line {line})"
                ));
            }
        }
    }

    if errors.is_empty() {
        Ok(ReadbackReport {
            samples,
            max_pos_mm: max_pos,
            max_ori_deg: max_ori,
        })
    } else {
        Err(errors)
    }
}

#[test]
fn mock_readback_fixture_passes_against_accepted_synth_contract() {
    let accepted = load_jsonl_values(&fixture_path("mimic_accepted_synth.jsonl"));
    let readback = load_jsonl_values(&fixture_path("mimic_readback_synth.jsonl"));
    assert_eq!(
        accepted.len(),
        12,
        "synthetic accepted fixture should have 12 variants"
    );
    assert_eq!(
        readback.len(),
        12,
        "synthetic mock readback fixture should have 12 rows"
    );
    // mock 夹具不是真实证据：accepted 必须仍是离线语义，readback source 必须显式标 mock。
    assert!(accepted.iter().all(|v| v["pending_real_readback"] == true));
    assert!(readback.iter().all(|v| {
        v["source"]
            .as_str()
            .is_some_and(|s| s.contains("synthetic-mock"))
    }));
    let model = load_model(&fixture_path("synth6-3d.def"));
    let report = evaluate_readback(&accepted, &readback, &model, GATE_POS_MM, GATE_ORI_DEG)
        .unwrap_or_else(|errs| panic!("mock readback fixture must pass harness: {errs:?}"));
    assert_eq!(report.samples, 12);
    assert!(report.max_pos_mm <= GATE_POS_MM, "{}", report.max_pos_mm);
    assert!(report.max_ori_deg <= GATE_ORI_DEG, "{}", report.max_ori_deg);
}

fn synth_accepted_one(id: &str, target: Pose, joints: [f64; 6]) -> Value {
    serde_json::json!({
        "id": id,
        "j_deg": joints,
        "xyzwpr_f2": pose_array(target),
        "target_xyzwpr_f2": pose_array(target),
        "pending_real_readback": true,
    })
}

fn synth_readback_one(
    id: &str,
    arrived: Value,
    j: Value,
    pose: Value,
    error: Value,
    source: Value,
) -> Value {
    serde_json::json!({
        "variant_id": id,
        "arrived": arrived,
        "j_deg_readback": j,
        "xyzwpr_readback": pose,
        "error": error,
        "source": source,
    })
}

#[test]
fn readback_harness_rejects_bad_rows_missing_extra_duplicate_and_over_gate() {
    let model = load_model(&fixture_path("synth6-3d.def"));
    let target = forward(&model, &[0.0; 6]).expect("fk zero").tcp_pose();
    let good_j = serde_json::json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let good_pose = serde_json::json!(pose_array(target));
    let good_source = serde_json::json!("synthetic-mock");
    let accepted = vec![synth_accepted_one("V1", target, [0.0; 6])];

    let good_rb = vec![synth_readback_one(
        "V1",
        serde_json::json!(true),
        good_j.clone(),
        good_pose.clone(),
        Value::Null,
        good_source.clone(),
    )];
    let ok = evaluate_readback(&accepted, &good_rb, &model, GATE_POS_MM, GATE_ORI_DEG)
        .expect("single positive row must pass");
    assert_eq!(ok.samples, 1);
    assert!(ok.max_pos_mm <= 1e-9 && ok.max_ori_deg <= 1e-9);

    let cases: Vec<(&str, Vec<Value>, Vec<Value>, &str)> = vec![
        (
            "arrived_false",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(false),
                good_j.clone(),
                good_pose.clone(),
                Value::Null,
                good_source.clone(),
            )],
            "arrived=false",
        ),
        ("missing_row", accepted.clone(), vec![], "missing readback"),
        (
            "extra_row",
            accepted.clone(),
            vec![
                good_rb[0].clone(),
                synth_readback_one(
                    "V_EXTRA",
                    serde_json::json!(true),
                    good_j.clone(),
                    good_pose.clone(),
                    Value::Null,
                    good_source.clone(),
                ),
            ],
            "unexpected readback",
        ),
        (
            "duplicate_row",
            accepted.clone(),
            vec![good_rb[0].clone(), good_rb[0].clone()],
            "duplicate",
        ),
        (
            "arrived_wrong_type",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!("yes"),
                good_j.clone(),
                good_pose.clone(),
                Value::Null,
                good_source.clone(),
            )],
            "arrived must be boolean",
        ),
        (
            "empty_source",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                good_j.clone(),
                good_pose.clone(),
                Value::Null,
                serde_json::json!("   "),
            )],
            "source must be non-empty",
        ),
        (
            "missing_measure",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                Value::Null,
                Value::Null,
                Value::Null,
                good_source.clone(),
            )],
            "at least one",
        ),
        (
            "sim_error",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                good_j.clone(),
                good_pose.clone(),
                serde_json::json!("controller ABORTED"),
                good_source.clone(),
            )],
            "simulator error",
        ),
        (
            "joint_over_gate",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                serde_json::json!([5.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
                Value::Null,
                Value::Null,
                good_source.clone(),
            )],
            "exceeds gate",
        ),
        (
            "pose_pos_over_gate",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                Value::Null,
                serde_json::json!([
                    target.x + 0.5,
                    target.y,
                    target.z,
                    target.w,
                    target.p,
                    target.r
                ]),
                Value::Null,
                good_source.clone(),
            )],
            "exceeds gate",
        ),
        (
            "pose_ori_over_gate",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                Value::Null,
                serde_json::json!([
                    target.x,
                    target.y,
                    target.z,
                    target.w,
                    target.p,
                    target.r + 1.0
                ]),
                Value::Null,
                good_source.clone(),
            )],
            "exceeds gate",
        ),
        (
            "bad_joint_len",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                serde_json::json!([0.0, 0.0]),
                good_pose.clone(),
                Value::Null,
                good_source.clone(),
            )],
            "must have 6 numbers",
        ),
        (
            "bad_pose_type",
            accepted.clone(),
            vec![synth_readback_one(
                "V1",
                serde_json::json!(true),
                good_j.clone(),
                serde_json::json!("bad"),
                Value::Null,
                good_source.clone(),
            )],
            "xyzwpr_readback",
        ),
        ("empty_accepted", vec![], good_rb.clone(), "empty"),
    ];
    for (name, acc, rb, needle) in cases {
        let errs = evaluate_readback(&acc, &rb, &model, GATE_POS_MM, GATE_ORI_DEG)
            .err()
            .unwrap_or_else(|| panic!("{name}: bad case must fail"));
        assert!(
            errs.iter().any(|e| e.contains(needle)),
            "{name}: expected '{needle}' in {errs:?}"
        );
    }
}

#[test]
fn real_sim_readback_gate_fail_closed_or_explicit_skip() {
    let acc = std::env::var("RGX_ISSUE8_ACCEPTED_JSONL");
    let rb = std::env::var("RGX_ISSUE8_READBACK_JSONL");
    let model_def = std::env::var("RGX_ISSUE8_MODEL_DEF");
    let present = [acc.is_ok(), rb.is_ok(), model_def.is_ok()]
        .iter()
        .filter(|x| **x)
        .count();
    if present == 0 {
        println!(
            "SKIP (issue #8 criterion 1 real-sim readback): 未提供 RGX_ISSUE8_ACCEPTED_JSONL / RGX_ISSUE8_READBACK_JSONL / RGX_ISSUE8_MODEL_DEF；mock/离线 FK 回读不算真实证据，待仿真/控制器时段"
        );
        return;
    }
    assert!(
        present == 3,
        "issue #8 real gate 需要同时设置 RGX_ISSUE8_ACCEPTED_JSONL、RGX_ISSUE8_READBACK_JSONL、RGX_ISSUE8_MODEL_DEF（部分配置视为 FAIL）"
    );
    let model = load_model(&PathBuf::from(model_def.expect("model env")));
    let accepted = load_jsonl_values(&PathBuf::from(acc.expect("accepted env")));
    let readback = load_jsonl_values(&PathBuf::from(rb.expect("readback env")));
    // 防假绿：真实验收不允许 synthetic-mock 夹具冒充。
    for row in &readback {
        if let Some(src) = row.get("source").and_then(Value::as_str) {
            assert!(
                !src.contains("synthetic-mock") && !src.contains("NOT real"),
                "real simulator readback must not use synthetic-mock source: {src:?}"
            );
        }
    }
    match evaluate_readback(&accepted, &readback, &model, GATE_POS_MM, GATE_ORI_DEG) {
        Ok(r) => println!(
            "PASS (issue #8 criterion 1 real-sim readback): samples={} max_pos={:.4}mm max_ori={:.4}deg gates={}mm/{}deg",
            r.samples, r.max_pos_mm, r.max_ori_deg, GATE_POS_MM, GATE_ORI_DEG
        ),
        Err(errs) => panic!(
            "FAIL (issue #8 criterion 1 real-sim readback): {} violations:\n{}",
            errs.len(),
            errs.join("\n")
        ),
    }
}
