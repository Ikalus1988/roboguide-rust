//! `rgx reach dataset` + `rgx c2 report` 的**端到端**回归（纯离线，不碰控制器）。
//!
//! 覆盖协议 `docs/c2-reach-protocol.md` v1.0 的两件「不需要控制器」的前置：
//! - **前置 5 点集生成器**：四桶数量下限、§1.4 必含族覆盖、冻结哈希与确定性、
//!   3 位小数、生成期不做可达性预过滤（点集里必须有落在包络外的点）；
//! - **前置 4 结果归集器**：§3.0 的逐点三态（`EXCLUDED` 必带 `excluded_reason`）、
//!   §3.2 的四类归因（**没有兜底**）、§3.1 的一致率与过门五条。

use std::path::PathBuf;
use std::process::Command;

fn repo_file(rel: &str) -> String {
    format!("{}/../../{}", env!("CARGO_MANIFEST_DIR"), rel)
}

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_g24_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn read_json(path: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(path).expect("read json");
    serde_json::from_str(&text).expect("json")
}

fn gen_dataset(out: &str, seed: &str) -> (i32, String, String) {
    rgx(&[
        "reach",
        "dataset",
        "--out",
        out,
        "--model",
        &repo_file("tests/fixtures/synth6-3d.def"),
        "--limits",
        &repo_file("tests/fixtures/g24_limits_synth.json"),
        "--seed",
        seed,
        "--dataset-id",
        "c2_cli_selftest",
    ])
}

#[test]
fn dataset_cli_meets_protocol_minimums_and_family_coverage() {
    let dir = tmp_dir("dataset");
    let out = dir.join("points.json");
    let out_s = out.to_str().expect("utf8");
    let (code, stdout, stderr) = gen_dataset(out_s, "42");
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");

    let doc = read_json(out_s);
    assert_eq!(doc["schema_version"], "rgx-reach-points/v0.1");
    let counts = &doc["counts"];
    assert!(counts["random"].as_u64().unwrap() >= 100, "{counts}");
    assert!(counts["grid"].as_u64().unwrap() >= 20, "{counts}");
    assert!(counts["boundary"].as_u64().unwrap() >= 20, "{counts}");
    assert!(counts["extreme"].as_u64().unwrap() >= 10, "{counts}");
    assert_eq!(
        counts["total"].as_u64().unwrap(),
        doc["points"].as_array().expect("points").len() as u64
    );

    // 冻结哈希：64 位十六进制
    let sha = doc["points_sha256"].as_str().expect("sha");
    assert_eq!(sha.len(), 64, "{sha}");
    assert!(sha.chars().all(|c| c.is_ascii_hexdigit()), "{sha}");

    // §1.4 必含族：七个 J 组合族（每族 ≥2 点）+ 四个姿态族（各 ≥1）
    let points = doc["points"].as_array().expect("points");
    let mut families = std::collections::BTreeMap::<String, usize>::new();
    for p in points {
        if let Some(f) = p["family"].as_str() {
            *families.entry(f.to_string()).or_insert(0) += 1;
        }
    }
    for fam in [
        "bnd_reach",
        "bnd_base_blind",
        "bnd_single_limit",
        "bnd_coupling",
        "bnd_wrist_sing",
        "bnd_gimbal",
        "bnd_j12_same",
    ] {
        let n = families.get(fam).copied().unwrap_or(0);
        assert!(n >= 2, "族 {fam} 只有 {n} 点（协议 §1.4 要求 ≥2）");
    }
    for fam in ["pose_horizontal", "pose_down", "pose_side", "pose_roll"] {
        let n = families.get(fam).copied().unwrap_or(0);
        assert!(n >= 1, "姿态族 {fam} 缺失");
    }

    // 生成期**不做可达性预过滤** ⇒ 点集里必须有落在 1.35× 包络外的点
    let envelope = doc["envelope_mm"]["max_reach_mm"].as_f64().unwrap()
        * doc["envelope_mm"]["random_scale"].as_f64().unwrap();
    let outside = points
        .iter()
        .filter(|p| {
            let pose = &p["pose"];
            ["x", "y", "z"]
                .iter()
                .any(|k| pose[*k].as_f64().unwrap().abs() > envelope)
        })
        .count();
    assert!(
        outside > 0,
        "点集全落在包络内 ⇒ 像是被预过滤过（协议 §1.1 禁止）"
    );

    // extreme 桶必含不可达哨兵
    let sentinels = points
        .iter()
        .filter(|p| p["sentinel"].as_str().is_some_and(|s| !s.is_empty()))
        .count();
    assert!(sentinels >= 10, "extreme 桶的哨兵只有 {sentinels} 个");

    // 坐标固定 3 位小数
    for p in points {
        for k in ["x", "y", "z", "w", "p", "r"] {
            let v = p["pose"][k].as_f64().unwrap();
            assert!(
                (v * 1000.0 - (v * 1000.0).round()).abs() < 1e-6,
                "坐标必须 3 位小数：{k}={v}"
            );
        }
    }
}

#[test]
fn dataset_is_deterministic_for_the_same_seed() {
    let dir = tmp_dir("determinism");
    let a = dir.join("a.json");
    let b = dir.join("b.json");
    let c = dir.join("c.json");
    let (code, _, stderr) = gen_dataset(a.to_str().expect("utf8"), "7");
    assert_eq!(code, 0, "{stderr}");
    let (code, _, stderr) = gen_dataset(b.to_str().expect("utf8"), "7");
    assert_eq!(code, 0, "{stderr}");
    let (code, _, stderr) = gen_dataset(c.to_str().expect("utf8"), "8");
    assert_eq!(code, 0, "{stderr}");
    let sha = |p: &PathBuf| {
        read_json(p.to_str().expect("utf8"))["points_sha256"]
            .as_str()
            .expect("sha")
            .to_string()
    };
    assert_eq!(sha(&a), sha(&b), "同 seed 必须同哈希");
    assert_ne!(sha(&a), sha(&c), "换 seed 必须换点集");
}

#[test]
fn report_cli_maps_states_to_tri_state_and_flags_missing_attribution() {
    let dir = tmp_dir("report");
    let rgx_path = dir.join("rgx.json");
    let rg_path = dir.join("rg.json");
    let out = dir.join("report.json");

    // 两个点：一致（都可达）+ 不一致（rgx 可达、RG 不可达 ⇒ FP，必须归因）
    std::fs::write(
        &rgx_path,
        r#"{"snapshot":{"limits_applied":true,"rg_version":"V9","workcell":"SYNTH","robot_model":"SYNTH 6AX"},
            "points":[
              {"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]},
              {"id":"R002","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]},
              {"id":"E001","bucket":"extreme","verdict":"unreachable","joints_deg":[0,0,0,0,30,0]}]}"#,
    )
    .expect("write rgx");
    std::fs::write(
        &rg_path,
        r#"{"points":[
              {"id":"R001","status":0},
              {"id":"R002","status":15017},
              {"id":"E001","status":15018}]}"#,
    )
    .expect("write rg");

    let (code, stdout, stderr) = rgx(&[
        "c2",
        "report",
        "--rgx",
        rgx_path.to_str().expect("utf8"),
        "--rg",
        rg_path.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    // 门没过：随机桶不足 100 点 + FP 未归因 ⇒ 退出码 1
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let doc = read_json(out.to_str().expect("utf8"));
    assert_eq!(doc["schema_version"], "rgx-c2-reach-report/v0.1");
    let points = doc["points"].as_array().expect("points");
    let by_id = |id: &str| {
        points
            .iter()
            .find(|p| p["id"] == id)
            .unwrap_or_else(|| panic!("point {id}"))
    };
    assert_eq!(by_id("R001")["match"], "AGREE");
    assert_eq!(by_id("R001")["tri_state"], "HIT");
    assert_eq!(by_id("R002")["match"], "FP");
    assert_eq!(by_id("R002")["tri_state"], "MISS");
    // 不一致点**必须归因** ⇒ 报告里要有「未归因」的失败原因
    let reasons = doc["summary"]["gate_fail_reasons"]
        .as_array()
        .expect("reasons");
    assert!(
        reasons
            .iter()
            .any(|r| r.as_str().unwrap_or("").contains("未归因")),
        "{reasons:?}"
    );
    // 归因四类之外的名字必须被拒（没有兜底）
    let bad_attrib = dir.join("bad_attrib.json");
    std::fs::write(
        &bad_attrib,
        r#"{"attributions":{"R002":{"category":"other","evidence":"x"}}}"#,
    )
    .expect("write");
    let (code, stdout, stderr) = rgx(&[
        "c2",
        "report",
        "--rgx",
        rgx_path.to_str().expect("utf8"),
        "--rg",
        rg_path.to_str().expect("utf8"),
        "--attrib",
        bad_attrib.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(
        code, 3,
        "未知归因类别必须被拒（stdout={stdout} stderr={stderr}）"
    );
    assert!(stderr.contains("没有兜底"), "{stderr}");
}

#[test]
fn report_cli_marks_controller_no_answer_as_no_info_with_reason() {
    let dir = tmp_dir("noinfo");
    let rgx_path = dir.join("rgx.json");
    let rg_path = dir.join("rg.json");
    let out = dir.join("report.json");
    std::fs::write(
        &rgx_path,
        r#"{"snapshot":{"limits_applied":true},"points":[
              {"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]}]}"#,
    )
    .expect("write");
    std::fs::write(
        &rg_path,
        r#"{"points":[{"id":"R001","status":null,"no_status_reason":"rg_probe_not_executed"}]}"#,
    )
    .expect("write");
    let (code, stdout, stderr) = rgx(&[
        "c2",
        "report",
        "--rgx",
        rgx_path.to_str().expect("utf8"),
        "--rg",
        rg_path.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let doc = read_json(out.to_str().expect("utf8"));
    let p = &doc["points"][0];
    assert_eq!(p["match"], "EXCLUDED");
    assert_eq!(p["tri_state"], "NO_INFO");
    assert_eq!(p["excluded_reason"], "rg_probe_not_executed");
    assert_eq!(doc["summary"]["excluded"], 1);
    let reasons = doc["summary"]["gate_fail_reasons"]
        .as_array()
        .expect("reasons");
    assert!(
        reasons
            .iter()
            .any(|r| r.as_str().unwrap_or("").contains("零排除红线")),
        "{reasons:?}"
    );
}

fn write_text(dir: &std::path::Path, name: &str, content: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, content).expect("write fixture");
    p.to_str().expect("utf8").to_string()
}

fn report_cmd(rgx_path: &str, rg_path: &str, out: &str, extra: &[&str]) -> (i32, String, String) {
    let mut args = vec![
        "c2", "report", "--rgx", rgx_path, "--rg", rg_path, "--out", out,
    ];
    args.extend_from_slice(extra);
    rgx(&args)
}

fn assert_no_temp_files(dir: &std::path::Path) {
    let leftovers: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .filter(|n| n.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
}

#[test]
fn report_cli_rejects_malformed_rgx_points_without_overwriting_old_report() {
    let dir = tmp_dir("badrgx");
    let rg = write_text(&dir, "rg.json", r#"{"points":[{"id":"R001","status":0}]}"#);
    let out_path = dir.join("report.json");
    let out = out_path.to_str().expect("utf8").to_string();
    std::fs::write(&out_path, b"OLD_REPORT_BYTES").expect("seed old report");
    let cases: [(&str, &str, &str); 9] = [
        (
            "joints_short",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,0]}]}"#,
            "joints_deg",
        ),
        (
            "joints_string",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,"x",0,0,0]}]}"#,
            "joints_deg",
        ),
        (
            "joints_null",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,null,0,0,0]}]}"#,
            "joints_deg",
        ),
        (
            "joints_not_array",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":"bad"}]}"#,
            "joints_deg",
        ),
        (
            "best_pos_string",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"unreachable","best_pos_mm":"12"}]}"#,
            "best_pos_mm",
        ),
        (
            "best_ori_bool",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"unreachable","best_ori_deg":true}]}"#,
            "best_ori_deg",
        ),
        (
            "bucket_number",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":7,"verdict":"reachable"}]}"#,
            "bucket",
        ),
        (
            "verdict_number",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":1}]}"#,
            "verdict",
        ),
        (
            "duplicate_id",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable"},{"id":"R001","bucket":"random","verdict":"reachable"}]}"#,
            "重复",
        ),
    ];
    for (name, rgx_text, needle) in cases {
        let rgx_path = write_text(&dir, "rgx.json", rgx_text);
        let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, &out, &[]);
        assert_eq!(code, 3, "{name}: stdout={stdout} stderr={stderr}");
        assert!(
            stderr.contains(needle),
            "{name}: stderr 缺 {needle:?}：{stderr}"
        );
        assert!(stderr.contains("R001"), "{name}: stderr 缺点 id：{stderr}");
        assert!(!stderr.contains("Traceback"), "{name}: {stderr}");
        assert_eq!(
            std::fs::read(&out_path).expect("read old report"),
            b"OLD_REPORT_BYTES",
            "{name}: 旧报告被改写"
        );
        assert_no_temp_files(&dir);
    }
}

#[test]
fn report_cli_rejects_bad_rg_status_types_and_reasons() {
    let dir = tmp_dir("badrgstatus");
    let rgx_path = write_text(
        &dir,
        "rgx.json",
        r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]}]}"#,
    );
    let out_path = dir.join("report.json");
    let out = out_path.to_str().expect("utf8").to_string();
    std::fs::write(&out_path, b"OLD_REPORT_BYTES").expect("seed old report");
    let cases: [(&str, &str, &str); 7] = [
        (
            "status_string_no_reason",
            r#"{"points":[{"id":"R001","status":"0"}]}"#,
            "status",
        ),
        (
            "status_string_with_reason",
            r#"{"points":[{"id":"R001","status":"abc","no_status_reason":"timeout"}]}"#,
            "status",
        ),
        (
            "status_float",
            r#"{"points":[{"id":"R001","status":1.5}]}"#,
            "status",
        ),
        (
            "status_bool",
            r#"{"points":[{"id":"R001","status":true}]}"#,
            "status",
        ),
        (
            "null_without_reason",
            r#"{"points":[{"id":"R001","status":null}]}"#,
            "no_status_reason",
        ),
        (
            "null_with_unknown_reason",
            r#"{"points":[{"id":"R001","status":null,"no_status_reason":"timeout"}]}"#,
            "no_status_reason",
        ),
        (
            "reason_wrong_type",
            r#"{"points":[{"id":"R001","status":0,"no_status_reason":5}]}"#,
            "no_status_reason",
        ),
    ];
    for (name, rg_text, needle) in cases {
        let rg_path = write_text(&dir, "rg.json", rg_text);
        let (code, stdout, stderr) = report_cmd(&rgx_path, &rg_path, &out, &[]);
        assert_eq!(code, 3, "{name}: stdout={stdout} stderr={stderr}");
        assert!(
            stderr.contains(needle),
            "{name}: stderr 缺 {needle:?}：{stderr}"
        );
        assert!(stderr.contains("R001"), "{name}: stderr 缺点 id：{stderr}");
        assert!(!stderr.contains("Traceback"), "{name}: {stderr}");
        assert_eq!(
            std::fs::read(&out_path).expect("read old report"),
            b"OLD_REPORT_BYTES",
            "{name}: 旧报告被改写"
        );
        assert_no_temp_files(&dir);
    }
    // 正控：status 非法名/未知 reason 仍按原有口径 exit 3；status=0 正常产报告。
    let rg_ok = write_text(
        &dir,
        "rg_ok.json",
        r#"{"points":[{"id":"R001","status":0}]}"#,
    );
    let (code, stdout, stderr) = report_cmd(&rgx_path, &rg_ok, &out, &[]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let doc = read_json(&out);
    assert_eq!(doc["points"][0]["rg_status"], 0);
    assert_eq!(doc["points"][0]["match"], "AGREE");
}

#[test]
fn report_cli_rejects_malformed_snapshot_and_attributions() {
    let dir = tmp_dir("badsnapattr");
    let rg = write_text(&dir, "rg.json", r#"{"points":[{"id":"R001","status":0}]}"#);
    let out_path = dir.join("report.json");
    let out = out_path.to_str().expect("utf8").to_string();
    std::fs::write(&out_path, b"OLD_REPORT_BYTES").expect("seed old report");
    let base_points = r#""points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]}]"#;
    let snap_cases: [(&str, String, &str); 7] = [
        (
            "uframe_short",
            format!(r#"{{"snapshot":{{"limits_applied":true,"uframe":[1,2,3]}},{base_points}}}"#),
            "uframe",
        ),
        (
            "uframe_string",
            format!(
                r#"{{"snapshot":{{"limits_applied":true,"uframe":[1,2,3,4,5,"x"]}},{base_points}}}"#
            ),
            "uframe",
        ),
        (
            "uframe_null",
            format!(r#"{{"snapshot":{{"limits_applied":true,"uframe":null}},{base_points}}}"#),
            "uframe",
        ),
        (
            "utool_short",
            format!(r#"{{"snapshot":{{"limits_applied":true,"utool":[1,2]}},{base_points}}}"#),
            "utool",
        ),
        (
            "limits_applied_string",
            format!(r#"{{"snapshot":{{"limits_applied":"true"}},{base_points}}}"#),
            "limits_applied",
        ),
        (
            "snapshot_not_object",
            format!(r#"{{"snapshot":[],{base_points}}}"#),
            "snapshot",
        ),
        (
            "rg_version_number",
            format!(r#"{{"snapshot":{{"rg_version":5}},{base_points}}}"#),
            "rg_version",
        ),
    ];
    for (name, rgx_text, needle) in snap_cases {
        let rgx_path = write_text(&dir, "rgx.json", &rgx_text);
        let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, &out, &[]);
        assert_eq!(code, 3, "{name}: stdout={stdout} stderr={stderr}");
        assert!(
            stderr.contains("snapshot") && stderr.contains(needle),
            "{name}: stderr 缺 snapshot/{needle}：{stderr}"
        );
        assert_eq!(
            std::fs::read(&out_path).expect("read old report"),
            b"OLD_REPORT_BYTES",
            "{name}: 旧报告被改写"
        );
        assert_no_temp_files(&dir);
    }

    let rgx_ok = write_text(
        &dir,
        "rgx.json",
        &format!(r#"{{"snapshot":{{"limits_applied":true}},{base_points}}}"#),
    );
    let attr_cases: [(&str, &str, &str); 7] = [
        (
            "attrib_joints_short",
            r#"{"attributions":{"R001":{"category":"model_side","evidence":"x","joints_deg":[0,0,0,0,0]}}}"#,
            "joints_deg",
        ),
        (
            "attrib_joints_string",
            r#"{"attributions":{"R001":{"category":"model_side","evidence":"x","joints_deg":[0,0,"x",0,0,0]}}}"#,
            "joints_deg",
        ),
        (
            "attrib_best_pos_string",
            r#"{"attributions":{"R001":{"category":"model_side","evidence":"x","best_pos_mm":"12"}}}"#,
            "best_pos_mm",
        ),
        (
            "attrib_best_ori_bool",
            r#"{"attributions":{"R001":{"category":"model_side","evidence":"x","best_ori_deg":true}}}"#,
            "best_ori_deg",
        ),
        (
            "attrib_evidence_number",
            r#"{"attributions":{"R001":{"category":"model_side","evidence":5}}}"#,
            "evidence",
        ),
        (
            "attrib_category_number",
            r#"{"attributions":{"R001":{"category":5,"evidence":"x"}}}"#,
            "category",
        ),
        (
            "attrib_item_not_object",
            r#"{"attributions":{"R001":5}}"#,
            "对象",
        ),
    ];
    for (name, attrib_text, needle) in attr_cases {
        let attrib_path = write_text(&dir, "attrib.json", attrib_text);
        let (code, stdout, stderr) = report_cmd(&rgx_ok, &rg, &out, &["--attrib", &attrib_path]);
        assert_eq!(code, 3, "{name}: stdout={stdout} stderr={stderr}");
        assert!(
            stderr.contains(needle),
            "{name}: stderr 缺 {needle:?}：{stderr}"
        );
        assert!(stderr.contains("R001"), "{name}: stderr 缺点 id：{stderr}");
        assert_eq!(
            std::fs::read(&out_path).expect("read old report"),
            b"OLD_REPORT_BYTES",
            "{name}: 旧报告被改写"
        );
        assert_no_temp_files(&dir);
    }
}

#[test]
fn report_cli_rejects_bad_pose_and_accepts_missing_pose() {
    let dir = tmp_dir("badpose");
    let rg = write_text(&dir, "rg.json", r#"{"points":[{"id":"R001","status":0}]}"#);
    let out_path = dir.join("report.json");
    let out = out_path.to_str().expect("utf8").to_string();
    std::fs::write(&out_path, b"OLD_REPORT_BYTES").expect("seed old report");
    let cases: [(&str, &str, &str); 5] = [
        (
            "pose_missing_r",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":{"x":1,"y":2,"z":3,"w":4,"p":5}}]}"#,
            "pose",
        ),
        (
            "pose_r_string",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":"x"}}]}"#,
            "pose",
        ),
        (
            "pose_bool_x",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":{"x":true,"y":2,"z":3,"w":4,"p":5,"r":6}}]}"#,
            "pose",
        ),
        (
            "pose_null",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":null}]}"#,
            "pose",
        ),
        (
            "pose_array",
            r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":[]}]}"#,
            "pose",
        ),
    ];
    for (name, rgx_text, needle) in cases {
        let rgx_path = write_text(&dir, "rgx.json", rgx_text);
        let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, &out, &[]);
        assert_eq!(code, 3, "{name}: stdout={stdout} stderr={stderr}");
        assert!(
            stderr.contains("R001") && stderr.contains(needle),
            "{name}: stderr 缺 R001/{needle}：{stderr}"
        );
        assert_eq!(
            std::fs::read(&out_path).expect("read old report"),
            b"OLD_REPORT_BYTES",
            "{name}: 旧报告被改写"
        );
        assert_no_temp_files(&dir);
    }

    // 正控：缺 pose 键是合法缺省（不补 [0;6]），报告仍按退出码 1 产出并经覆盖自检标 false。
    let rgx_ok = write_text(
        &dir,
        "rgx.json",
        r#"{"snapshot":{"limits_applied":true},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0]}]}"#,
    );
    let (code, stdout, stderr) = report_cmd(&rgx_ok, &rg, &out, &[]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let doc = read_json(&out);
    assert_eq!(doc["summary"]["total"], 1);
    assert_eq!(doc["summary"]["coverage_ok"], false);
    assert_no_temp_files(&dir);
}

#[test]
fn report_cli_out_atomic_replaces_file_and_rejects_directory_target() {
    let dir = tmp_dir("atomicout");
    let rgx_path = write_text(
        &dir,
        "rgx.json",
        r#"{"snapshot":{"limits_applied":true,"uframe":[1,2,3,4,5,6],"utool":[0,0,0,0,0,0]},"points":[{"id":"R001","bucket":"random","verdict":"reachable","joints_deg":[0,0,0,0,30,0],"pose":{"x":100,"y":0,"z":900,"w":10,"p":0,"r":0}}]}"#,
    );
    let rg = write_text(&dir, "rg.json", r#"{"points":[{"id":"R001","status":0}]}"#);

    // 目标为目录：先拒，不产生任何临时文件。
    let out_dir = dir.join("outdir");
    std::fs::create_dir_all(&out_dir).expect("mkdir outdir");
    let out_dir_s = out_dir.to_str().expect("utf8");
    let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, out_dir_s, &[]);
    assert_eq!(code, 3, "stdout={stdout}\nstderr={stderr}");
    assert!(
        stderr.contains("不是常规文件") || stderr.contains("目录"),
        "{stderr}"
    );
    assert!(out_dir.is_dir(), "目录目标不应被删除/替换");
    assert_no_temp_files(&dir);

    // 成功正控：覆盖旧报告（原子替换）、内容可解析且末尾换行、同输入逐字节确定。
    let out_path = dir.join("report.json");
    std::fs::write(&out_path, b"STALE_REPORT_BYTES").expect("seed old report");
    let out = out_path.to_str().expect("utf8").to_string();
    let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, &out, &[]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let first = std::fs::read_to_string(&out_path).expect("read report");
    assert!(first.ends_with('\n'), "报告末尾必须换行");
    let doc: serde_json::Value = serde_json::from_str(&first).expect("report json");
    assert_eq!(doc["schema_version"], "rgx-c2-reach-report/v0.1");
    assert_eq!(
        doc["snapshot"]["uframe"],
        serde_json::json!([1.0, 2.0, 3.0, 4.0, 5.0, 6.0])
    );
    assert_eq!(doc["points"][0]["match"], "AGREE");
    assert!(stdout.contains("gate_g22_pass=false"), "stdout={stdout}");
    assert_no_temp_files(&dir);
    let (code, stdout, stderr) = report_cmd(&rgx_path, &rg, &out, &[]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    let second = std::fs::read_to_string(&out_path).expect("read report again");
    assert_eq!(first, second, "同输入必须同输出字节");
    assert_no_temp_files(&dir);
}
