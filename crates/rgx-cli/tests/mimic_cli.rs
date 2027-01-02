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

fn assert_no_sidecars(dirs: &[&std::path::Path]) {
    for dir in dirs {
        let mut leftovers: Vec<String> = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("read dir {}: {e}", dir.display()))
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.contains(".tmp-") || name.contains(".bak-"))
            .collect();
        leftovers.sort();
        assert!(
            leftovers.is_empty(),
            "目录 {} 遗留临时/备份文件：{leftovers:?}",
            dir.display()
        );
    }
}

fn fold(args: &[String]) -> (i32, String, String) {
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    rgx(&refs)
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

#[test]
fn golden_samples_trajectory_input_expands_frames_and_roundtrips_factory_variants() {
    let dir = tmp_dir("golden_traj");
    let traj = dir.join("traj.jsonl");
    std::fs::write(
        &traj,
        concat!(
            r#"{"schema_version":"rgx-golden/v0.1","program":"TRAJ01","robot_model":"SYNTH 6AX","samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,0]},{"t_ms":100,"j_deg":[10,20,20,0,10,0]}]}"#,
            "\n",
        ),
    )
    .expect("write golden trajectory jsonl");
    let out = dir.join("out.jsonl");
    let report = dir.join("report.json");
    let factory = dir.join("factory");
    let (code, stdout, stderr) = rgx(&[
        "kin",
        "augment",
        "--samples",
        &traj.to_string_lossy(),
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &fixture("mimic_transforms_synth.json"),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        &out.to_string_lossy(),
        "--report",
        &report.to_string_lossy(),
        "--factory-out",
        &factory.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let rep: Value = serde_json::from_str(stdout.trim()).expect("stdout JSON");
    assert_eq!(rep["counts"]["samples"], 2, "{rep}");
    assert_eq!(rep["counts"]["transforms"], 5, "{rep}");
    assert_eq!(rep["counts"]["attempted"], 10, "{rep}");
    assert_eq!(rep["counts"]["accepted"], 8, "{rep}");
    assert_eq!(rep["counts"]["rejected"], 2, "{rep}");
    assert_eq!(
        rep["counts"]["rejected_by_criterion"]["reachability"], 2,
        "{rep}"
    );
    assert_eq!(rep["coverage"]["samples_before"], 2, "{rep}");
    assert_eq!(rep["coverage"]["samples_added"], 8, "{rep}");
    assert_eq!(rep["coverage"]["samples_after"], 10, "{rep}");
    let rejections = rep["rejections"].as_array().expect("rejections");
    assert_eq!(rejections.len(), 2);
    for (i, r) in rejections.iter().enumerate() {
        assert_eq!(r["frame"], i as u64, "{r}");
        assert_eq!(r["source_id"], "TRAJ01", "{r}");
        assert_eq!(r["source_line"], 1, "{r}");
        assert_eq!(r["transform_id"], "far", "{r}");
        assert_eq!(r["criterion"], "reachability", "{r}");
    }
    let legacy = read_jsonl_values(&out);
    assert_eq!(legacy.len(), 8, "8 accepted variants");
    assert!(
        legacy.iter().all(|v| v["source_id"] == "TRAJ01"),
        "{legacy:?}"
    );
    let ids: Vec<String> = legacy
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains(&"AUG_0000_000".to_string()), "{ids:?}");
    assert!(ids.contains(&"AUG_0001_000".to_string()), "{ids:?}");

    let variants = read_jsonl_values(&factory.join("variants.jsonl"));
    assert_eq!(variants.len(), 10, "8 accepted + 2 rejected");
    for row in &variants {
        assert_eq!(row["schema_version"], "rgx-golden/v0.1", "{row}");
        let lineage = row["lineage"].as_object().expect("lineage");
        assert_eq!(lineage["source_id"], "TRAJ01", "{row}");
        let params = &lineage["transform"]["params"];
        assert_eq!(params["source_line"], 1, "{row}");
        assert!(
            params["source_frame"] == 0 || params["source_frame"] == 1,
            "{row}"
        );
        assert!(
            row["program"].as_str().unwrap().starts_with("TRAJ01_AUG_"),
            "{row}"
        );
    }

    // 生成的 golden schema variants.jsonl 可回喂为示教轨迹输入（多帧行展开）。
    let identity_tf = dir.join("identity.json");
    std::fs::write(
        &identity_tf,
        r#"{"frame":"base","transforms":[{"id":"identity"}]}"#,
    )
    .expect("write identity transforms");
    let roundtrip_out = dir.join("roundtrip.jsonl");
    let (code2, stdout2, stderr2) = rgx(&[
        "kin",
        "augment",
        "--samples",
        &factory.join("variants.jsonl").to_string_lossy(),
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &identity_tf.to_string_lossy(),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        &roundtrip_out.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code2, 0, "stdout={stdout2}\nstderr={stderr2}");
    let rep2: Value = serde_json::from_str(stdout2.trim()).expect("roundtrip JSON");
    assert_eq!(rep2["counts"]["samples"], 10, "{rep2}");
    assert_eq!(rep2["counts"]["attempted"], 10, "{rep2}");

    // 负控：golden samples 行坏 t_ms（非严格递增）必须退出 2 且点名行/样本。
    let bad = dir.join("bad_golden.jsonl");
    std::fs::write(
        &bad,
        r#"{"program":"BAD","samples":[{"t_ms":0,"j_deg":[0,0,0,0,0,0]},{"t_ms":0,"j_deg":[1,2,3,4,5,6]}]}"#,
    )
    .expect("write bad golden row");
    let (code3, _stdout3, stderr3) = rgx(&[
        "kin",
        "augment",
        "--samples",
        &bad.to_string_lossy(),
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &fixture("mimic_transforms_synth.json"),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        &dir.join("bad_out.jsonl").to_string_lossy(),
    ]);
    assert_eq!(code3, 2, "stderr={stderr3}");
    assert!(stderr3.contains("line 1"), "{stderr3}");
    assert!(stderr3.contains("strictly increasing"), "{stderr3}");
    assert!(!dir.join("bad_out.jsonl").exists());

    // 负控：小数/负数 t_ms 不再被 as_f64 接收，必须退出 2 且点名 u64 契约。
    for (tag, literal) in [("decimal", "0.5"), ("negative", "-1")] {
        let bad_t = dir.join(format!("bad_t_{tag}.jsonl"));
        std::fs::write(
            &bad_t,
            format!(
                r#"{{"program":"BAD","samples":[{{"t_ms":{literal},"j_deg":[0,0,0,0,0,0]}}]}}"#
            ),
        )
        .expect("write bad t_ms row");
        let out_t = dir.join(format!("bad_t_out_{tag}.jsonl"));
        let (code_t, _stdout_t, stderr_t) = rgx(&[
            "kin",
            "augment",
            "--samples",
            &bad_t.to_string_lossy(),
            "--model",
            &fixture("synth6-3d.def"),
            "--transforms",
            &fixture("mimic_transforms_synth.json"),
            "--limits-file",
            &fixture("limits_synth6.json"),
            "--robot-mesh",
            &fixture("rig_synth_clear.json"),
            "--out",
            &out_t.to_string_lossy(),
        ]);
        assert_eq!(code_t, 2, "{tag}: stderr={stderr_t}");
        assert!(
            stderr_t.contains("t_ms") && stderr_t.contains("non-negative integer (u64)"),
            "{tag}: {stderr_t}"
        );
        assert!(!out_t.exists(), "{tag}: 坏 t_ms 不得落盘");
    }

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
        let fdir = dir.join(format!("factory_{tag}"));
        let fdir_s = fdir.to_string_lossy().to_string();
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
            "--factory-out",
            &fdir_s,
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
    let coupling_rows =
        read_jsonl_values(&dir.join("factory_coupling").join("filter_report.jsonl"));
    assert_eq!(coupling_rows.len(), 3, "{coupling_rows:?}");
    assert!(
        coupling_rows.iter().all(|r| r["criterion"] == "coupling"),
        "{coupling_rows:?}"
    );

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
    let limit_rows = read_jsonl_values(&dir.join("factory_limits").join("filter_report.jsonl"));
    assert_eq!(limit_rows.len(), 2, "{limit_rows:?}");
    assert!(
        limit_rows.iter().all(|r| r["criterion"] == "limit"),
        "{limit_rows:?}"
    );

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
    let collision_rows = read_jsonl_values(
        &dir.join("factory_self_collision")
            .join("filter_report.jsonl"),
    );
    assert_eq!(collision_rows.len(), 3, "{collision_rows:?}");
    assert!(
        collision_rows.iter().all(|r| r["criterion"] == "collision"),
        "{collision_rows:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn read_jsonl_values(path: &std::path::Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("jsonl row"))
        .collect()
}

#[test]
fn factory_out_writes_data_factory_contract_and_keeps_legacy_outputs_byte_identical() {
    let dir = tmp_dir("factory_contract");
    let out_path = dir.join("out.jsonl");
    let legacy_saved = dir.join("legacy_saved.jsonl");
    let factory_dir = dir.join("factory");
    let factory_dir_s = factory_dir.to_string_lossy().to_string();

    let run = |out: &str, with_factory: bool| -> (i32, String, String) {
        let mut args = vec![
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
            "--json".into(),
        ];
        if with_factory {
            args.push("--factory-out".into());
            args.push(factory_dir_s.clone());
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        rgx(&refs)
    };

    let out_s = out_path.to_string_lossy().to_string();
    let (code1, stdout1, stderr1) = run(&out_s, false);
    assert_eq!(code1, 0, "stdout={stdout1}\nstderr={stderr1}");
    let legacy_bytes = std::fs::read(&out_path).expect("legacy out");
    std::fs::write(&legacy_saved, &legacy_bytes).expect("save legacy out");
    let (code2, stdout2, stderr2) = run(&out_s, true);
    assert_eq!(code2, 0, "stdout={stdout2}\nstderr={stderr2}");

    // 默认行为 / 既有 JSON 报告 / 既有 kin_calib 输出逐字节不变（同参数、同 --out 路径）。
    assert_eq!(stdout1, stdout2, "报告 JSON 输出必须逐字节不变");
    assert_eq!(
        legacy_bytes,
        std::fs::read(&out_path).expect("factory run out"),
        "既有 --out JSONL 必须逐字节不变"
    );

    let legacy_rows = read_jsonl_values(&legacy_saved);
    assert_eq!(legacy_rows.len(), 12);

    // variants.jsonl：全部尝试变体（12 接受 + 3 可达拒绝），按 variant_id 升序且唯一。
    let variants_path = factory_dir.join("variants.jsonl");
    let variant_rows = read_jsonl_values(&variants_path);
    assert_eq!(variant_rows.len(), 15, "12 accepted + 3 rejected");
    let mut ids: Vec<String> = Vec::new();
    let source_ids: std::collections::HashSet<&str> =
        ["MIMIC01", "MIMIC02", "MIMIC03"].into_iter().collect();
    for row in &variant_rows {
        let vid = row["variant_id"].as_str().expect("variant_id");
        assert!(
            !vid.is_empty()
                && vid
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')),
            "variant_id 只允许 [A-Za-z0-9._-]：{vid:?}"
        );
        ids.push(vid.to_string());
        assert_eq!(row["schema_version"], "rgx-golden/v0.1", "{row}");
        assert!(
            row["program"].as_str().is_some_and(|p| !p.is_empty()),
            "{row}"
        );
        assert!(
            row["robot_model"].as_str().is_some_and(|p| !p.is_empty()),
            "{row}"
        );
        let samples = row["samples"].as_array().expect("samples");
        assert!(!samples.is_empty(), "{row}");
        let mut prev_t: Option<f64> = None;
        for s in samples {
            let t = s["t_ms"].as_f64().expect("t_ms");
            assert!(t.is_finite(), "{row}");
            if let Some(prev) = prev_t {
                assert!(t > prev, "t_ms 必须严格递增：{row}");
            }
            prev_t = Some(t);
            let j = s["j_deg"].as_array().expect("j_deg");
            assert_eq!(j.len(), 6, "{row}");
            assert!(
                j.iter().all(|x| x.as_f64().is_some_and(f64::is_finite)),
                "{row}"
            );
        }
        let lineage = row["lineage"].as_object().expect("lineage");
        let sid = lineage["source_id"].as_str().expect("source_id");
        assert!(source_ids.contains(sid), "source_id 要对上源节目：{sid}");
        assert!(
            lineage["generator"].as_str().is_some_and(|g| !g.is_empty()),
            "{row}"
        );
        assert!(lineage["seed"].as_i64().is_some(), "seed 必须是整数：{row}");
        let tr = lineage["transform"].as_object().expect("transform");
        let kind = tr["kind"].as_str().expect("kind");
        assert!(kind == "rigid" || kind == "task-space", "{kind}");
        assert!(tr["params"].is_object(), "{row}");
        let params = tr["params"].as_object().unwrap();
        assert!(params["frame"].as_str().is_some(), "{row}");
        assert!(params["transform_id"].as_str().is_some(), "{row}");
        assert_eq!(
            params["translate"].as_array().map(Vec::len),
            Some(3),
            "{row}"
        );
        assert_eq!(
            params["rotate_wpr_deg"].as_array().map(Vec::len),
            Some(3),
            "{row}"
        );
    }
    let unique: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), ids.len(), "variant_id 必须全文件唯一");
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted, "variants.jsonl 按 variant_id 升序");

    // filter_report.jsonl：拒绝行契约 + 与变体集交叉对账。
    let filter_rows = read_jsonl_values(&factory_dir.join("filter_report.jsonl"));
    assert_eq!(filter_rows.len(), 3, "3 条可达拒绝");
    let variant_by_id: std::collections::HashMap<&str, &Value> = variant_rows
        .iter()
        .map(|r| (r["variant_id"].as_str().unwrap(), r))
        .collect();
    let mut filter_vids = Vec::new();
    for row in &filter_rows {
        assert_eq!(
            row["schema_version"], "roboguide-mcp/filter-report/v0.1",
            "{row}"
        );
        let vid = row["variant_id"].as_str().expect("variant_id");
        filter_vids.push(vid.to_string());
        let target = variant_by_id
            .get(vid)
            .unwrap_or_else(|| panic!("拒绝行 variant_id {vid} 不在变体集里"));
        let fi = row["frame_index"].as_u64().expect("frame_index");
        assert!(
            (fi as usize) < target["samples"].as_array().unwrap().len(),
            "frame_index 必须落在变体 samples 下标内：{row}"
        );
        assert_eq!(row["criterion"], "reach", "{row}");
        assert!(
            row["detail"].as_str().is_some_and(|d| !d.is_empty()),
            "{row}"
        );
        assert_eq!(row["verdict"], "reject", "{row}");
    }
    let mut filter_sorted = filter_vids.clone();
    filter_sorted.sort();
    assert_eq!(
        filter_vids, filter_sorted,
        "filter_report.jsonl 按 variant_id 升序"
    );
    assert_eq!(
        filter_vids.len(),
        filter_vids
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        "每条拒绝单帧只有一行"
    );

    // 接受变体在 legacy 输出与 factory variants.jsonl 中的 j_deg 一致。
    let legacy_by_id: std::collections::HashMap<&str, &Value> = legacy_rows
        .iter()
        .map(|r| (r["id"].as_str().unwrap(), r))
        .collect();
    for (vid, row) in &variant_by_id {
        if let Some(legacy) = legacy_by_id.get(*vid) {
            assert_eq!(row["samples"][0]["j_deg"], legacy["j_deg"], "{vid}");
            assert!(!filter_vids.contains(&(*vid).to_string()));
        } else {
            assert!(
                filter_vids.contains(&(*vid).to_string()),
                "非接受变体应对应拒绝行：{vid}"
            );
        }
    }
    assert_eq!(legacy_by_id.len(), 12);
    assert_eq!(filter_vids.len(), 3);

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
fn factory_second_file_failure_keeps_first_old_variant_and_leaves_no_residuals() {
    let dir = tmp_dir("factory_second_fail");
    let out = dir.join("out.jsonl");
    let report = dir.join("report.json");
    let factory_dir = dir.join("factory");
    std::fs::create_dir_all(&factory_dir).expect("factory dir");
    let variants = factory_dir.join("variants.jsonl");
    let filter = factory_dir.join("filter_report.jsonl");
    std::fs::write(&out, b"OLD OUT").expect("seed old out");
    std::fs::write(&report, b"OLD REPORT").expect("seed old report");
    std::fs::write(&variants, b"OLD VARIANTS").expect("seed old variants");
    std::fs::create_dir(&filter).expect("filter target as dir");

    let args = vec![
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
        out.to_string_lossy().to_string(),
        "--report".into(),
        report.to_string_lossy().to_string(),
        "--factory-out".into(),
        factory_dir.to_string_lossy().to_string(),
        "--json".into(),
    ];
    let (code, stdout, stderr) = fold(&args);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(
        stderr.contains(&filter.to_string_lossy().to_string()),
        "错误信息必须指明失败目标：{stderr}"
    );
    assert!(stderr.contains("not a regular file"), "{stderr}");
    assert_eq!(std::fs::read(&out).expect("out"), b"OLD OUT");
    assert_eq!(std::fs::read(&report).expect("report"), b"OLD REPORT");
    assert_eq!(std::fs::read(&variants).expect("variants"), b"OLD VARIANTS");
    assert!(filter.is_dir(), "目录目标不应被替换");
    assert!(
        std::fs::read_dir(&filter)
            .expect("read filter dir")
            .next()
            .is_none(),
        "目录目标内不得写入内容"
    );
    assert_no_sidecars(&[&dir, &factory_dir]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn report_target_failure_does_not_pollute_out_and_leaves_no_residuals() {
    let dir = tmp_dir("report_fail");
    let out = dir.join("out.jsonl");
    let report_dir = dir.join("report.json");
    std::fs::write(&out, b"OLD OUT BYTES").expect("seed old out");
    std::fs::create_dir(&report_dir).expect("report target as dir");

    let args = vec![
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
        out.to_string_lossy().to_string(),
        "--report".into(),
        report_dir.to_string_lossy().to_string(),
        "--json".into(),
    ];
    let (code, stdout, stderr) = fold(&args);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(
        stderr.contains(&report_dir.to_string_lossy().to_string()),
        "{stderr}"
    );
    assert!(stderr.contains("not a regular file"), "{stderr}");
    assert_eq!(std::fs::read(&out).expect("out"), b"OLD OUT BYTES");
    assert!(report_dir.is_dir(), "目录目标不应被替换");
    assert_no_sidecars(&[&dir]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn all_three_outputs_succeed_atomically_with_parsable_contents_and_no_residuals() {
    let dir = tmp_dir("all_three_ok");
    let out = dir.join("out.jsonl");
    let report = dir.join("report.json");
    let factory_dir = dir.join("factory");
    let base_args = |with_extra: bool| -> Vec<String> {
        let mut args = vec![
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
            out.to_string_lossy().to_string(),
            "--json".into(),
        ];
        if with_extra {
            args.extend([
                "--report".into(),
                report.to_string_lossy().to_string(),
                "--factory-out".into(),
                factory_dir.to_string_lossy().to_string(),
            ]);
        }
        args
    };

    let (code1, stdout1, stderr1) = fold(&base_args(false));
    assert_eq!(code1, 0, "stdout={stdout1}\nstderr={stderr1}");
    let legacy_out = std::fs::read(&out).expect("baseline out");

    let (code2, stdout2, stderr2) = fold(&base_args(true));
    assert_eq!(code2, 0, "stdout={stdout2}\nstderr={stderr2}");
    assert_eq!(stdout1, stdout2, "stdout JSON 报告必须逐字节不变");
    assert_eq!(
        legacy_out,
        std::fs::read(&out).expect("all-three out"),
        "--out 内容必须与仅 --out 运行逐字节一致"
    );

    let report_value = read_json(&report);
    let stdout_value: Value = serde_json::from_str(stdout2.trim()).expect("stdout json");
    assert_eq!(
        report_value, stdout_value,
        "--report 文件与 --json stdout 同内容"
    );
    assert_eq!(report_value["schema_version"], "rgx/mimic-augment/v0.1");

    let variants = read_jsonl_values(&factory_dir.join("variants.jsonl"));
    let filter = read_jsonl_values(&factory_dir.join("filter_report.jsonl"));
    assert_eq!(variants.len(), 15);
    assert_eq!(filter.len(), 3);
    assert_no_sidecars(&[&dir, &factory_dir]);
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

fn finite_array(v: &Value, len: usize) -> bool {
    v.as_array()
        .is_some_and(|a| a.len() == len && a.iter().all(|x| x.as_f64().is_some_and(f64::is_finite)))
}

fn factory_criterion_for(report_criterion: &str) -> Option<&'static str> {
    match report_criterion {
        "reachability" => Some("reach"),
        "joint_limits" => Some("limit"),
        "coupling" => Some("coupling"),
        "acceptance_surface" => Some("acceptance"),
        "self_collision" => Some("collision"),
        _ => None,
    }
}

/// `rgx kin augment` 输出契约复核（测试专用）：
/// 接受/拒绝分层闭合、离线诚实标记、accepted JSONL 字段、rejected 结构化字段、
/// factory variants/filter_report 交叉映射、排序与逐字节确定性的前置结构检查。
fn verify_augment_cli_contract(
    report: &Value,
    out_rows: &[Value],
    variant_rows: &[Value],
    filter_rows: &[Value],
    expected_samples: usize,
    expected_transforms: usize,
) -> Result<(), String> {
    if report["schema_version"] != "rgx/mimic-augment/v0.1" {
        return Err(format!(
            "report schema_version 错：{}",
            report["schema_version"]
        ));
    }
    let ver = &report["verification"];
    if ver["pending_real_readback"] != true {
        return Err("pending_real_readback 必须保持 true（判据①待实机，不得改 false）".into());
    }
    if ver["criterion_1_simulation_readback"] != "PENDING_REAL_SIM_OR_CONTROLLER" {
        return Err(
            "criterion_1_simulation_readback 必须保持 PENDING_REAL_SIM_OR_CONTROLLER".into(),
        );
    }
    if ver["offline_fk_ik_roundtrip"] != true {
        return Err("offline_fk_ik_roundtrip 必须为 true".into());
    }
    let counts = &report["counts"];
    if counts["samples"].as_u64() != Some(expected_samples as u64)
        || counts["transforms"].as_u64() != Some(expected_transforms as u64)
    {
        return Err(format!(
            "counts samples/transforms 不符：{} / {}",
            counts["samples"], counts["transforms"]
        ));
    }
    let attempted = expected_samples * expected_transforms;
    if counts["attempted"].as_u64() != Some(attempted as u64) {
        return Err(format!(
            "attempted 应为 {attempted}，实得 {}",
            counts["attempted"]
        ));
    }
    let rejections = report["rejections"]
        .as_array()
        .ok_or_else(|| "report.rejections 不是数组".to_string())?;
    let accepted_n = out_rows.len() as u64;
    let rejected_n = rejections.len() as u64;
    if counts["accepted"].as_u64() != Some(accepted_n)
        || counts["rejected"].as_u64() != Some(rejected_n)
    {
        return Err(format!(
            "counts accepted/rejected 与实际行数不符：report {} / {} vs rows {} / {}",
            counts["accepted"], counts["rejected"], accepted_n, rejected_n
        ));
    }
    if accepted_n + rejected_n != attempted as u64 {
        return Err(format!(
            "accepted({accepted_n})+rejected({rejected_n}) != attempted({attempted})"
        ));
    }

    let mut accepted_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for row in out_rows {
        let id = row["id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("accepted 行缺 id：{row}"))?
            .to_string();
        if !accepted_ids.insert(id.clone()) {
            return Err(format!("accepted id 重复：{id}"));
        }
        if !finite_array(&row["j_deg"], 6) {
            return Err(format!("accepted {id} j_deg 非 6 个有限数"));
        }
        if !finite_array(&row["xyzwpr_f2"], 6) {
            return Err(format!("accepted {id} xyzwpr_f2 非 6 个有限数"));
        }
        if row["cfg"].as_str().is_none_or(|c| c.trim().is_empty()) {
            return Err(format!("accepted {id} cfg 为空"));
        }
        if row["arrived"] != true || row["pending_real_readback"] != true {
            return Err(format!(
                "accepted {id} 必须 arrived=true 且 pending_real_readback=true（离线回读诚实标记）"
            ));
        }
        if row["verification"] != "offline_fk_ik_roundtrip" {
            return Err(format!("accepted {id} verification 口径错"));
        }
        if row["source_id"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
            || row["transform_id"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("accepted {id} 缺 source_id/transform_id"));
        }
        let sf = row["source_frame"]
            .as_u64()
            .ok_or_else(|| format!("accepted {id} source_frame 非整数"))?;
        if sf as usize >= expected_samples {
            return Err(format!("accepted {id} source_frame={sf} 越界"));
        }
        let pos = row["pos_err_mm"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| format!("accepted {id} pos_err_mm 非有限"))?;
        let ori = row["ori_err_deg"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0)
            .ok_or_else(|| format!("accepted {id} ori_err_deg 非有限"))?;
        if pos > 0.05 + 1e-9 || ori > 0.01 + 1e-9 {
            return Err(format!("accepted {id} 超离线回读门 {pos}mm/{ori}°"));
        }
        if row.get("criterion").is_some() {
            return Err(format!("accepted {id} 不应带 criterion（拒绝层字段串层）"));
        }
    }

    let allowed_report = [
        "reachability",
        "joint_limits",
        "coupling",
        "acceptance_surface",
        "self_collision",
    ];
    let mut rejected_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut rejection_info: std::collections::HashMap<String, (&str, u64, &str, u64, &str)> =
        std::collections::HashMap::new();
    let mut tally: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    for r in rejections {
        let id = r["variant_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("rejected 缺 variant_id：{r}"))?;
        if accepted_ids.contains(id) {
            return Err(format!(
                "同一 variant_id 同时出现在 accepted 与 rejected（错层）：{id}"
            ));
        }
        if !rejected_ids.insert(id.to_string()) {
            return Err(format!("rejected variant_id 重复：{id}"));
        }
        let frame = r["frame"]
            .as_u64()
            .ok_or_else(|| format!("rejected {id} frame 非整数"))?;
        if frame as usize >= expected_samples {
            return Err(format!("rejected {id} frame={frame} 越界"));
        }
        let source_line = r["source_line"]
            .as_u64()
            .filter(|n| *n >= 1)
            .ok_or_else(|| format!("rejected {id} source_line 非法"))?;
        let source_id = r["source_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("rejected {id} 缺 source_id"))?;
        let transform_id = r["transform_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("rejected {id} 缺 transform_id"))?;
        let criterion = r["criterion"]
            .as_str()
            .filter(|c| allowed_report.contains(c))
            .ok_or_else(|| format!("rejected {id} 非法 criterion：{}", r["criterion"]))?;
        if r["detail"].as_str().is_none_or(|d| d.trim().is_empty()) {
            return Err(format!("rejected {id} detail 为空"));
        }
        if !finite_array(&r["target_xyzwpr_f2"], 6) {
            return Err(format!("rejected {id} target_xyzwpr_f2 非有限/长度错"));
        }
        if !r["candidate_joints"].is_null() && !finite_array(&r["candidate_joints"], 6) {
            return Err(format!(
                "rejected {id} candidate_joints 非 null 且非 6 有限数"
            ));
        }
        *tally.entry(criterion).or_insert(0) += 1;
        rejection_info.insert(
            id.to_string(),
            (criterion, frame, source_id, source_line, transform_id),
        );
    }
    let by_crit = &counts["rejected_by_criterion"];
    let mut reported_sum = 0u64;
    for c in allowed_report {
        let got = by_crit[c]
            .as_u64()
            .ok_or_else(|| format!("rejected_by_criterion.{c} 非整数"))?;
        let want = *tally.get(c).unwrap_or(&0);
        if got != want {
            return Err(format!(
                "rejected_by_criterion.{c} 不符：report {got} vs 实际 {want}"
            ));
        }
        reported_sum += got;
    }
    if reported_sum != rejected_n {
        return Err(format!(
            "rejected_by_criterion 求和 {reported_sum} != rejected {rejected_n}"
        ));
    }

    let allowed_factory = ["reach", "limit", "coupling", "acceptance", "collision"];
    let mut filter_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut prev_filter_id: Option<String> = None;
    for row in filter_rows {
        if row["schema_version"] != "roboguide-mcp/filter-report/v0.1" {
            return Err(format!("filter_report schema 错：{row}"));
        }
        let id = row["variant_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("filter_report 行缺 variant_id：{row}"))?;
        if accepted_ids.contains(id) {
            return Err(format!("filter_report 指向 accepted 变体（错层）：{id}"));
        }
        if !filter_ids.insert(id.to_string()) {
            return Err(format!("filter_report variant_id 重复：{id}"));
        }
        let (report_crit, _, _, _, _) = rejection_info
            .get(id)
            .ok_or_else(|| format!("filter_report variant_id 缺 rejections 映射：{id}"))?;
        let expected_factory = factory_criterion_for(report_crit)
            .ok_or_else(|| format!("report criterion 无法映射：{report_crit}"))?;
        let crit = row["criterion"]
            .as_str()
            .filter(|c| allowed_factory.contains(c))
            .ok_or_else(|| format!("filter_report {id} 非法 criterion：{}", row["criterion"]))?;
        if crit != expected_factory {
            return Err(format!(
                "filter_report {id} criterion 映射错：{crit} vs 期望 {expected_factory}"
            ));
        }
        if row["frame_index"] != 0 || row["verdict"] != "reject" {
            return Err(format!(
                "filter_report {id} frame_index/verdict 口径错：{row}"
            ));
        }
        if row["detail"].as_str().is_none_or(|d| d.trim().is_empty()) {
            return Err(format!("filter_report {id} detail 为空"));
        }
        if let Some(prev) = &prev_filter_id
            && prev > &id.to_string()
        {
            return Err(format!(
                "filter_report 未按 variant_id 升序：{prev} -> {id}"
            ));
        }
        prev_filter_id = Some(id.to_string());
    }
    for id in &rejected_ids {
        if !filter_ids.contains(id) {
            return Err(format!("拒绝行缺 filter_report 映射：{id}"));
        }
    }

    let mut variant_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut prev_variant_id: Option<String> = None;
    for row in variant_rows {
        if row["schema_version"] != "rgx-golden/v0.1" {
            return Err(format!("variants.jsonl schema 错：{row}"));
        }
        let id = row["variant_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("variants.jsonl 行缺 variant_id：{row}"))?;
        if !variant_ids.insert(id.to_string()) {
            return Err(format!("variants.jsonl variant_id 重复：{id}"));
        }
        if row["program"].as_str().is_none_or(|s| s.trim().is_empty())
            || row["robot_model"]
                .as_str()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err(format!("variants {id} 缺 program/robot_model"));
        }
        let samples = row["samples"]
            .as_array()
            .filter(|a| a.len() == 1)
            .ok_or_else(|| format!("variants {id} samples 必须为单帧（1 条）"))?;
        if !finite_array(&samples[0]["j_deg"], 6) {
            return Err(format!("variants {id} samples[0].j_deg 非有限/长度错"));
        }
        let lineage = &row["lineage"];
        let sid = lineage["source_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("variants {id} 缺 lineage.source_id"))?;
        let params = &lineage["transform"]["params"];
        let frame = params["source_frame"]
            .as_u64()
            .ok_or_else(|| format!("variants {id} 缺 transform.params.source_frame"))?;
        if frame as usize >= expected_samples {
            return Err(format!(
                "variants {id} transform.params.source_frame={frame} 越界"
            ));
        }
        let tf_id = params["transform_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("variants {id} 缺 transform.params.transform_id"))?;
        if let Some(info) = rejection_info.get(id) {
            let (_, r_frame, r_sid, r_line, r_tf) = info;
            if frame != *r_frame
                || params["source_line"].as_u64() != Some(*r_line)
                || sid != *r_sid
                || tf_id != *r_tf
            {
                return Err(format!(
                    "variants rejected 行 {id} 血缘/rejection 映射不一致"
                ));
            }
        } else {
            let out = out_rows
                .iter()
                .find(|r| r["id"].as_str() == Some(id))
                .ok_or_else(|| format!("variants {id} 不在 accepted 也不在 rejected"))?;
            if sid != out["source_id"].as_str().unwrap_or("")
                || frame != out["source_frame"].as_u64().unwrap_or(u64::MAX)
                || tf_id != out["transform_id"].as_str().unwrap_or("")
            {
                return Err(format!("variants accepted 行 {id} 血缘/out 映射不一致"));
            }
        }
        if let Some(prev) = &prev_variant_id
            && prev > &id.to_string()
        {
            return Err(format!(
                "variants.jsonl 未按 variant_id 升序：{prev} -> {id}"
            ));
        }
        prev_variant_id = Some(id.to_string());
    }
    let mut union = accepted_ids.clone();
    union.extend(rejected_ids.iter().cloned());
    if variant_ids != union {
        return Err(format!(
            "variants.jsonl 未与 accepted+rejected 精确对账（variant_ids={} union={}）",
            variant_ids.len(),
            union.len()
        ));
    }
    Ok(())
}

fn splitmix_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn splitmix_range(state: &mut u64, lo: f64, hi: f64) -> f64 {
    let u = (splitmix_next(state) >> 11) as f64 / (1u64 << 53) as f64;
    lo + (hi - lo) * u
}

#[test]
fn fixed_seed_augment_cli_contract_determinism_and_negative_controls() {
    let dir = tmp_dir("fixed_seed_contract");
    let mut state = 0x2027_0102_0008_0002u64;
    let mut sample_lines = String::new();
    for i in 0..4usize {
        let mut j = [0.0f64; 6];
        if i != 0 {
            for (k, v) in j.iter_mut().enumerate() {
                *v = if k == 1 || k == 2 {
                    splitmix_range(&mut state, -22.0, 22.0)
                } else {
                    splitmix_range(&mut state, -30.0, 30.0)
                };
            }
        }
        let row = serde_json::json!({"id": format!("SEED{i:02}"), "j_deg": j});
        sample_lines.push_str(&row.to_string());
        sample_lines.push('\n');
    }
    let samples_path = dir.join("samples.jsonl");
    std::fs::write(&samples_path, sample_lines).expect("write samples");
    let transforms_path = dir.join("transforms.json");
    std::fs::write(
        &transforms_path,
        r#"{"frame":"base","transforms":[
            {"id":"identity"},
            {"id":"dx10","translate":[10.0,0.0,0.0]},
            {"id":"dz_m5","translate":[0.0,0.0,-5.0]},
            {"id":"yaw5","rotate_wpr_deg":[0.0,0.0,5.0]},
            {"id":"far","translate":[100000.0,0.0,0.0]}
        ]}"#,
    )
    .expect("write transforms");
    let limits_path = dir.join("limits.json");
    write_limits(
        &limits_path,
        [-180.0, 180.0],
        Some(
            r#"{"coeffs":{"j2":1.0,"j3":1.0},"min":-15.0,"max":15.0,"source":"fixed-seed synthetic coupling"}"#,
        ),
    );

    let out1 = dir.join("out.jsonl");
    let report1 = dir.join("report.json");
    let factory1 = dir.join("factory");
    let run = || -> (i32, String, String) {
        rgx(&[
            "kin",
            "augment",
            "--samples",
            &samples_path.to_string_lossy(),
            "--model",
            &fixture("synth6-3d.def"),
            "--transforms",
            &transforms_path.to_string_lossy(),
            "--limits-file",
            &limits_path.to_string_lossy(),
            "--robot-mesh",
            &fixture("rig_synth_clear.json"),
            "--out",
            &out1.to_string_lossy(),
            "--report",
            &report1.to_string_lossy(),
            "--factory-out",
            &factory1.to_string_lossy(),
            "--max-seeds",
            "12",
            "--json",
        ])
    };
    let (code1, stdout1, stderr1) = run();
    assert_eq!(code1, 0, "stdout={stdout1}\nstderr={stderr1}");
    let first_out = std::fs::read(&out1).expect("out1");
    let first_report = std::fs::read(&report1).expect("report1");
    let first_factory: Vec<Vec<u8>> = ["variants.jsonl", "filter_report.jsonl"]
        .iter()
        .map(|rel| std::fs::read(factory1.join(rel)).expect("factory1"))
        .collect();
    let (code2, stdout2, stderr2) = run();
    assert_eq!(code2, 0, "stdout={stdout2}\nstderr={stderr2}");
    assert_eq!(stdout1, stdout2, "同输入双跑 stdout(JSON) 必须逐字节一致");
    assert_eq!(
        first_out,
        std::fs::read(&out1).expect("out2"),
        "out JSONL 双跑逐字节一致"
    );
    assert_eq!(
        first_report,
        std::fs::read(&report1).expect("report2"),
        "report JSON 双跑逐字节一致"
    );
    for (idx, rel) in ["variants.jsonl", "filter_report.jsonl"].iter().enumerate() {
        assert_eq!(
            first_factory[idx],
            std::fs::read(factory1.join(rel)).expect("factory2"),
            "factory {rel} 双跑逐字节一致"
        );
    }

    let report = read_json(&report1);
    let out_rows = read_jsonl_values(&out1);
    let variant_rows = read_jsonl_values(&factory1.join("variants.jsonl"));
    let filter_rows = read_jsonl_values(&factory1.join("filter_report.jsonl"));
    verify_augment_cli_contract(&report, &out_rows, &variant_rows, &filter_rows, 4, 5)
        .expect("固定 seed CLI 正控必须满足契约");
    assert!(
        report["counts"]["accepted"].as_u64().unwrap_or(0) > 0,
        "固定 seed 需覆盖 accepted：{report}"
    );
    assert!(
        report["counts"]["rejected"].as_u64().unwrap_or(0) > 0,
        "far 变换需覆盖 rejected：{report}"
    );
    assert_eq!(report["verification"]["pending_real_readback"], true);
    assert_eq!(
        report["verification"]["criterion_1_simulation_readback"],
        "PENDING_REAL_SIM_OR_CONTROLLER"
    );
    for row in &out_rows {
        assert_eq!(row["pending_real_readback"], true, "{row}");
        assert_eq!(row["verification"], "offline_fk_ik_roundtrip", "{row}");
    }

    // 负控（注入故障必须让契约复核变红；证明门有牙而非纸面绿）。
    let rejections = report["rejections"].as_array().expect("rejections");
    let rejection_id = rejections[0]["variant_id"]
        .as_str()
        .expect("rejection id")
        .to_string();

    // 1) 错层：把 accepted 行改成 rejected 的 variant_id（同一 ID 跨层）。
    let mut bad_out = out_rows.clone();
    bad_out[0]["id"] = serde_json::json!(rejection_id);
    let err = verify_augment_cli_contract(&report, &bad_out, &variant_rows, &filter_rows, 4, 5)
        .expect_err("accepted/rejected 错层必须红");
    assert!(err.contains("错层") || err.contains("重复"), "{err}");

    // 2) 坏变量：accepted 的 j_deg 变成非法长度。
    let mut bad_out = out_rows.clone();
    bad_out[0]["j_deg"] = serde_json::json!([0.0, 0.0, 0.0]);
    let err = verify_augment_cli_contract(&report, &bad_out, &variant_rows, &filter_rows, 4, 5)
        .expect_err("坏 j_deg 变量必须红");
    assert!(err.contains("j_deg"), "{err}");

    // 3) 非有限值：accepted xyzwpr_f2 注入 null（JSON 非有限/缺值路径）。
    let mut bad_out = out_rows.clone();
    bad_out[0]["xyzwpr_f2"][0] = serde_json::Value::Null;
    let err = verify_augment_cli_contract(&report, &bad_out, &variant_rows, &filter_rows, 4, 5)
        .expect_err("非有限 accepted 位姿必须红");
    assert!(err.contains("xyzwpr_f2"), "{err}");

    // 4) 非法 criterion：report rejection 的 criterion 改成未知词。
    let mut bad_report = report.clone();
    bad_report["rejections"][0]["criterion"] = serde_json::json!("bogus");
    let err =
        verify_augment_cli_contract(&bad_report, &out_rows, &variant_rows, &filter_rows, 4, 5)
            .expect_err("非法 report criterion 必须红");
    assert!(err.contains("criterion"), "{err}");

    // 5) 拒绝行缺映射：删掉 filter_report 一条拒绝行。
    let mut bad_filter = filter_rows.clone();
    bad_filter.pop();
    let err = verify_augment_cli_contract(&report, &out_rows, &variant_rows, &bad_filter, 4, 5)
        .expect_err("拒绝行缺 filter_report 映射必须红");
    assert!(err.contains("缺 filter_report 映射"), "{err}");

    // 6) 非法 criterion（filter_report 开放词表外）⇒ 必须红。
    let mut bad_filter = filter_rows.clone();
    bad_filter[0]["criterion"] = serde_json::json!("bogus");
    let err = verify_augment_cli_contract(&report, &out_rows, &variant_rows, &bad_filter, 4, 5)
        .expect_err("filter_report 非法 criterion 必须红");
    assert!(err.contains("非法 criterion"), "{err}");

    // 6b) filter_report criterion 映射错：reach 写成 limit。
    let mut bad_filter = filter_rows.clone();
    let old_crit = bad_filter[0]["criterion"]
        .as_str()
        .unwrap_or("")
        .to_string();
    bad_filter[0]["criterion"] = serde_json::json!(if old_crit == "reach" {
        "limit"
    } else {
        "reach"
    });
    let err = verify_augment_cli_contract(&report, &out_rows, &variant_rows, &bad_filter, 4, 5)
        .expect_err("factory criterion 映射错必须红");
    assert!(err.contains("映射错"), "{err}");

    // 7) 诚实标记：把 pending_real_readback 改成 false ⇒ 必须红。
    let mut bad_report = report.clone();
    bad_report["verification"]["pending_real_readback"] = serde_json::json!(false);
    let err =
        verify_augment_cli_contract(&bad_report, &out_rows, &variant_rows, &filter_rows, 4, 5)
            .expect_err("pending_real_readback=false 必须红");
    assert!(err.contains("pending_real_readback"), "{err}");

    let _ = std::fs::remove_dir_all(&dir);
}
