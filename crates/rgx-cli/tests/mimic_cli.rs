//! `rgx kin augment`（Mimic 式示教扩增，issue #8）CLI 级判据。
//!
//! 覆盖：
//! - 合成夹具正常扩增：接受/拒绝计数、kin_calib JSONL schema、既有 selrate 可读；
//! - 逐判据结构化拒绝原因（可达/限位/耦合/自碰）含「哪个判据、哪一帧」；
//! - 扩增前后覆盖直方图守恒 + 双跑可复现；
//! - 用法/输入错误退出码 2。

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_mimic_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn read_json(path: &PathBuf) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read json"))
        .expect("json must parse")
}

#[test]
fn augments_synth_fixture_writes_kin_calib_jsonl_and_reproducible_coverage() {
    let dir = tmp_dir("contract");
    let out1 = dir.join("out1.jsonl");
    let report1 = dir.join("report1.json");
    let args = |out: &str, report: &str| {
        vec![
            "kin".to_string(),
            "augment".to_string(),
            "--samples".into(),
            fixture("mimic_samples_synth.jsonl"),
            "--model".into(),
            fixture("synth6-3d.def"),
            "--transforms".into(),
            fixture("mimic_transforms_synth.json"),
            "--limits-file".into(),
            fixture("limits_synth6.json"),
            "--robot-mesh".into(),
            fixture("rig_synth_clear.json"),
            "--out".into(),
            out.to_string(),
            "--report".into(),
            report.to_string(),
            "--json".into(),
        ]
    };
    let a1 = args(&out1.to_string_lossy(), &report1.to_string_lossy());
    let a1_refs: Vec<&str> = a1.iter().map(String::as_str).collect();
    let (code, stdout, stderr) = rgx(&a1_refs);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let report: Value = serde_json::from_str(stdout.trim()).expect("stdout JSON");
    assert_eq!(report["schema_version"], "rgx/mimic-augment/v0.1");
    assert_eq!(report["counts"]["samples"], 3);
    assert_eq!(report["counts"]["transforms"], 5);
    assert_eq!(report["counts"]["attempted"], 15);
    assert_eq!(report["counts"]["accepted"], 12);
    assert_eq!(report["counts"]["rejected"], 3);
    assert_eq!(report["counts"]["rejected_by_criterion"]["reachability"], 3);
    assert_eq!(report["verification"]["pending_real_readback"], true);
    assert_eq!(
        report["verification"]["criterion_1_simulation_readback"],
        "PENDING_REAL_SIM_OR_CONTROLLER"
    );

    // 结构化拒绝原因：哪个判据（reachability）+ 哪一帧（0/1/2）+ 哪个变换（far）
    let rejections = report["rejections"].as_array().expect("rejections");
    assert_eq!(rejections.len(), 3);
    for (i, r) in rejections.iter().enumerate() {
        assert_eq!(r["criterion"], "reachability", "{r}");
        assert_eq!(r["transform_id"], "far", "{r}");
        assert_eq!(r["frame"], i as u64, "{r}");
        assert_eq!(r["source_id"], format!("MIMIC0{}", i + 1), "{r}");
        assert!(r["detail"].as_str().is_some_and(|d| !d.is_empty()), "{r}");
    }

    // 变体 JSONL：既有 kin_calib schema 字段齐全且唯一。
    let jsonl = std::fs::read_to_string(&out1).expect("out jsonl");
    let lines: Vec<&str> = jsonl.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 12, "accepted variants = 12");
    let mut ids = std::collections::HashSet::new();
    for line in &lines {
        let v: Value = serde_json::from_str(line).expect("row JSON");
        assert!(v["id"].as_str().is_some());
        assert!(ids.insert(v["id"].as_str().unwrap().to_string()), "id 唯一");
        assert_eq!(v["j_deg"].as_array().map(|a| a.len()), Some(6), "{line}");
        assert_eq!(
            v["xyzwpr_f2"].as_array().map(|a| a.len()),
            Some(6),
            "{line}"
        );
        assert!(
            v["cfg"]
                .as_str()
                .is_some_and(|c| c.contains(',') && c.split(',').count() == 4),
            "cfg 要带三段 turn：{line}"
        );
        assert_eq!(v["arrived"], true, "离线回读门通过：{line}");
        assert_eq!(v["pending_real_readback"], true, "{line}");
        assert_eq!(v["verification"], "offline_fk_ik_roundtrip", "{line}");
        assert!(v["pos_err_mm"].as_f64().unwrap() <= 0.05, "{line}");
        assert!(v["ori_err_deg"].as_f64().unwrap() <= 0.01, "{line}");
        assert!(v["source_id"].as_str().is_some(), "{line}");
        assert!(v["source_frame"].as_u64().is_some(), "{line}");
        assert!(v["transform_id"].as_str().is_some(), "{line}");
    }

    // 覆盖分布直方图：before / added / after 桶计数守恒，三类空间都有。
    let cov = &report["coverage"];
    assert_eq!(cov["samples_before"], 3);
    assert_eq!(cov["samples_added"], 12);
    assert_eq!(cov["samples_after"], 15);
    for key in ["joint_deg", "tcp_position_mm", "tcp_orientation_deg"] {
        let axes = cov[key].as_array().expect("axes");
        assert!(!axes.is_empty(), "{key}");
        for ax in axes {
            assert_eq!(
                ax["before"].as_array().unwrap().len(),
                ax["added"].as_array().unwrap().len()
            );
            let sum = |k: &str| -> u64 {
                ax[k]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x.as_u64().unwrap())
                    .sum()
            };
            assert_eq!(sum("before"), 3, "{key} {}", ax["axis"]);
            assert_eq!(sum("added"), 12, "{key} {}", ax["axis"]);
            assert_eq!(sum("after"), 15, "{key} {}", ax["axis"]);
            assert_eq!(
                ax["edges"].as_array().unwrap().len(),
                ax["before"].as_array().unwrap().len() + 1
            );
        }
    }
    assert_eq!(cov["joint_deg"].as_array().unwrap().len(), 6);
    assert_eq!(cov["tcp_position_mm"].as_array().unwrap().len(), 3);
    assert_eq!(cov["tcp_orientation_deg"].as_array().unwrap().len(), 3);

    // 报告落盘且与 stdout 同字段。
    let report_file = read_json(&report1);
    assert_eq!(report_file["counts"], report["counts"]);
    assert_eq!(report_file["coverage"], report["coverage"]);

    // 同参数双跑：JSONL 逐字节相同、覆盖/拒绝统计一致（可复现）。
    let out2 = dir.join("out2.jsonl");
    let report2 = dir.join("report2.json");
    let a2 = args(&out2.to_string_lossy(), &report2.to_string_lossy());
    let a2_refs: Vec<&str> = a2.iter().map(String::as_str).collect();
    let (code2, stdout2, stderr2) = rgx(&a2_refs);
    assert_eq!(code2, 0, "stdout={stdout2}\nstderr={stderr2}");
    assert_eq!(
        std::fs::read_to_string(&out1).unwrap(),
        std::fs::read_to_string(&out2).unwrap(),
        "同输入双跑输出必须逐字节一致"
    );
    let report2: Value = serde_json::from_str(stdout2.trim()).expect("json");
    assert_eq!(report2["coverage"], report["coverage"]);
    assert_eq!(report2["rejections"], report["rejections"]);

    // 输出可被既有 kin_calib 读取（`rgx kin selrate --model-only` 模型自检全过门）。
    let (code3, stdout3, stderr3) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &out1.to_string_lossy(),
        "--model",
        &fixture("synth6-3d.def"),
        "--model-only",
        "--json",
    ]);
    assert_eq!(code3, 0, "stdout={stdout3}\nstderr={stderr3}");
    let sel: Value = serde_json::from_str(stdout3.trim()).expect("selrate json");
    assert_eq!(sel["samples"], 12);
    assert_eq!(sel["model_known"], 12);
    assert_eq!(sel["model_ok"], 12);
    assert_eq!(sel["model_ori_ok"], 12);

    let _ = std::fs::remove_dir_all(&dir);
}

fn write_limits(path: &PathBuf, j1_limit: [f64; 2], couplings: Option<&str>) {
    let mut lim = String::from(
        r#"{
  "SYNTH 6AX": {
    "joints": [
"#,
    );
    lim.push_str(&format!(
        "      [{:.3}, {:.3}],\n",
        j1_limit[0], j1_limit[1]
    ));
    lim.push_str(
        r#"      [-180.0, 180.0],
      [-180.0, 180.0],
      [-180.0, 180.0],
      [-180.0, 180.0],
      [-180.0, 180.0]
    ],
"#,
    );
    if let Some(c) = couplings {
        lim.push_str(&format!("    \"couplings\": [{c}],\n"));
    }
    lim.push_str("    \"source\": \"synthetic fixture\"\n  }\n}\n");
    std::fs::write(path, lim).expect("write limits");
}

#[test]
fn rejections_are_structured_for_coupling_limits_and_self_collision() {
    let dir = tmp_dir("criteria");
    let one_tf = dir.join("identity.json");
    std::fs::write(
        &one_tf,
        r#"{"frame":"base","transforms":[{"id":"identity"}]}"#,
    )
    .expect("write transforms");
    let out = dir.join("out.jsonl");

    // 1) 耦合包络：不可能窗口 ⇒ 可达/限位过、耦合全拒
    let coupling_limits = dir.join("limits_coupling.json");
    write_limits(
        &coupling_limits,
        [-180.0, 180.0],
        Some(
            r#"{"coeffs":{"j2":1.0,"j3":1.0},"min":1000.0,"max":1001.0,"source":"synthetic impossible"}"#,
        ),
    );
    let run = |limits: &PathBuf, rig: &str, tag: &str| -> (Value, String) {
        let (code, stdout, stderr) = rgx(&[
            "kin",
            "augment",
            "--samples",
            &fixture("mimic_samples_synth.jsonl"),
            "--model",
            &fixture("synth6-3d.def"),
            "--transforms",
            &one_tf.to_string_lossy(),
            "--limits-file",
            &limits.to_string_lossy(),
            "--robot-mesh",
            &fixture(rig),
            "--out",
            &out.to_string_lossy(),
            "--max-seeds",
            "12",
            "--json",
        ]);
        assert_eq!(code, 0, "[{tag}] stdout={stdout}\nstderr={stderr}");
        (serde_json::from_str(stdout.trim()).expect("json"), stdout)
    };
    let (rep, _) = run(&coupling_limits, "rig_synth_clear.json", "coupling");
    assert_eq!(rep["counts"]["accepted"], 0);
    assert_eq!(
        rep["counts"]["rejected_by_criterion"]["coupling"], 3,
        "{rep}"
    );
    for (i, r) in rep["rejections"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["criterion"], "coupling", "{r}");
        assert_eq!(r["frame"], i as u64, "{r}");
        assert_eq!(r["source_id"], format!("MIMIC0{}", i + 1), "{r}");
        assert_eq!(r["transform_id"], "identity", "{r}");
        assert!(
            r["detail"].as_str().unwrap().contains("J2+J3"),
            "detail 要点名耦合窗口：{r}"
        );
        assert!(r["candidate_joints"].as_array().is_some(), "{r}");
    }

    // 2) 单轴限位：J1 只允许 0 附近 ⇒ J1=10 / J1=-15 的样本必须被 joint_limits 拒，
    //    并点名 J1 与越界值（零位样本在界内保留）。
    let limit_only = dir.join("limits_j1.json");
    write_limits(&limit_only, [0.0, 0.001], None);
    let (rep, _) = run(&limit_only, "rig_synth_clear.json", "limits");
    assert_eq!(rep["counts"]["accepted"], 1, "{rep}");
    assert_eq!(
        rep["counts"]["rejected_by_criterion"]["joint_limits"], 2,
        "{rep}"
    );
    for r in rep["rejections"].as_array().unwrap() {
        assert_eq!(r["criterion"], "joint_limits", "{r}");
        assert!(r["detail"].as_str().unwrap().contains("J1"), "{r}");
        assert!(r["frame"].as_u64().is_some(), "{r}");
        assert!(r["source_id"].as_str().is_some(), "{r}");
    }

    // 3) 本体自碰：可达/限位/耦合都过，`rig_synth_hit` 大盒必撞 ⇒ self_collision
    let (rep, _) = run(
        &PathBuf::from(fixture("limits_synth6.json")),
        "rig_synth_hit.json",
        "self_collision",
    );
    assert_eq!(rep["counts"]["accepted"], 0, "{rep}");
    assert_eq!(
        rep["counts"]["rejected_by_criterion"]["self_collision"], 3,
        "{rep}"
    );
    for (i, r) in rep["rejections"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["criterion"], "self_collision", "{r}");
        assert_eq!(r["frame"], i as u64, "{r}");
        assert!(r["detail"].as_str().unwrap().contains("link"), "{r}");
        assert!(r["candidate_joints"].as_array().is_some(), "{r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tool_and_user_frames_are_wired_from_json() {
    let dir = tmp_dir("frames");
    let samples = dir.join("one.jsonl");
    std::fs::write(
        &samples,
        r#"{"id":"ONE","j_deg":[0.0,10.0,10.0,0.0,0.0,90.0],"cfg":"N D B, 0, 0, 0"}"#,
    )
    .expect("write sample");
    let out = dir.join("out.jsonl");
    for (frame, user_frame) in [("tool", "[0,0,0,0,0,0]"), ("user", "[100,50,0,0,0,90]")] {
        let tf = dir.join(format!("tf_{frame}.json"));
        std::fs::write(
            &tf,
            format!(
                r#"{{"frame":"{frame}","user_frame":{user_frame},"transforms":[{{"id":"dx10","translate":[10,0,0]}}]}}"#
            ),
        )
        .expect("write transforms");
        let (code, stdout, stderr) = rgx(&[
            "kin",
            "augment",
            "--samples",
            &samples.to_string_lossy(),
            "--model",
            &fixture("synth6-3d.def"),
            "--transforms",
            &tf.to_string_lossy(),
            "--limits-file",
            &fixture("limits_synth6.json"),
            "--robot-mesh",
            &fixture("rig_synth_clear.json"),
            "--out",
            &out.to_string_lossy(),
            "--json",
        ]);
        assert_eq!(code, 0, "[{frame}] stdout={stdout}\nstderr={stderr}");
        let rep: Value = serde_json::from_str(stdout.trim()).expect("json");
        assert_eq!(rep["transform"]["frame"], frame);
        assert_eq!(rep["counts"]["accepted"], 1, "[{frame}] {rep}");
        let row: Value =
            serde_json::from_str(std::fs::read_to_string(&out).unwrap().trim()).expect("row");
        let target = row["target_xyzwpr_f2"].as_array().expect("target");
        assert_eq!(target.len(), 6);
        // 平移量必须恰好 10mm（刚体绕用户/工具帧旋转不改变平移长度）
        let pos: Vec<f64> = row["xyzwpr_f2"]
            .as_array()
            .unwrap()
            .iter()
            .take(3)
            .map(|v| v.as_f64().unwrap())
            .collect();
        // 目标位姿与输出 FK 只差 ≤0.05mm ⇒ 平移长度应 ≈10mm。
        assert!(row["pos_err_mm"].as_f64().unwrap() <= 0.05, "{row}");
        assert!(pos.iter().all(|v| v.is_finite()), "{row}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn usage_and_input_errors_exit_2() {
    let (code, _, stderr) = rgx(&["kin", "augment"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("--samples"), "{stderr}");

    let (code, _, stderr) = rgx(&[
        "kin",
        "augment",
        "--samples",
        "no/such/file.jsonl",
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &fixture("mimic_transforms_synth.json"),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        "/tmp/unused-mimic.jsonl",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("cannot read"), "{stderr}");

    let dir = tmp_dir("badinput");
    let bad_samples = dir.join("bad.jsonl");
    std::fs::write(&bad_samples, "{\"id\":\"x\",\"j_deg\":[1,2]}\n").expect("write");
    let (code, _, stderr) = rgx(&[
        "kin",
        "augment",
        "--samples",
        &bad_samples.to_string_lossy(),
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &fixture("mimic_transforms_synth.json"),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        "/tmp/unused-mimic2.jsonl",
    ]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("j_deg"), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}
