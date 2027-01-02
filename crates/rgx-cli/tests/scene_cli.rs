//! `rgx scene frames` + `rgx g24 interop` 端到端（G2.4 自研场景帧表）。
//!
//! 判据口径：
//! - **我方场景 → 帧表**：`tests/fixtures/g24/scene_synthetic.gltf` 的层级要真的被合成
//!   （子节点的本地平移在**父坐标系**里 ⇒ FR_B 的世界位置是 (100, 0, 50)，不是 (0, 50, 0)）；
//! - **姿态口径**：W 绕 X、R 绕 Z（12-11 的字母归位；写反了这两个数会变）；
//! - **互导判定**：门内 PASS / 超门 FAIL / 半值 INCOMPLETE（不许假绿）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> String {
    format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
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

fn read_frames(path: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(path).expect("read frames");
    serde_json::from_str(&text).expect("frames json")
}

fn frame_of(doc: &serde_json::Value, name: &str) -> Vec<f64> {
    doc["frames"]
        .as_array()
        .expect("frames")
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("frame {name} missing"))["xyzwpr"]
        .as_array()
        .expect("xyzwpr")
        .iter()
        .map(|v| v.as_f64().expect("number"))
        .collect()
}

#[test]
fn scene_frames_composes_the_hierarchy_and_uses_fanuc_wpr() {
    let dir = tmp_dir("frames");
    let out = dir.join("ours.json");
    let (code, stdout, stderr) = rgx(&[
        "scene",
        "frames",
        "--scene",
        &fixture("g24/scene_synthetic.gltf"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");

    let doc = read_frames(out.to_str().expect("utf8"));
    assert_eq!(doc["schema"], "rgx/g24-frames/v0.1");
    let a = frame_of(&doc, "FR_A");
    assert!(
        (a[0] - 100.0).abs() < 1e-9 && a[1].abs() < 1e-9 && a[2].abs() < 1e-9,
        "{a:?}"
    );
    assert!((a[3] - 90.0).abs() < 1e-9, "W 绕 X ⇒ {a:?}");
    assert!(a[4].abs() < 1e-9 && a[5].abs() < 1e-9, "{a:?}");

    // FR_B 是 FR_A 的子节点：本地 (0,50,0) 在父的坐标系里 ⇒ 世界 (100, 0, 50)。
    let b = frame_of(&doc, "FR_B");
    assert!((b[0] - 100.0).abs() < 1e-9, "{b:?}");
    assert!(b[1].abs() < 1e-9, "{b:?}");
    assert!((b[2] - 50.0).abs() < 1e-9, "{b:?}");
    assert!((b[3] - 90.0).abs() < 1e-9, "姿态继承父节点 ⇒ {b:?}");

    // FR_C 绕 Z 转 90° ⇒ R=90、W=0。
    let c = frame_of(&doc, "FR_C");
    assert!((c[5] - 90.0).abs() < 1e-9, "R 绕 Z ⇒ {c:?}");
    assert!(c[3].abs() < 1e-9, "{c:?}");

    // 装配节点（BASE）不进帧表。
    assert_eq!(doc["frames"].as_array().expect("frames").len(), 3);
}

#[test]
fn interop_passes_inside_the_gate_and_fails_outside() {
    let dir = tmp_dir("interop");
    let ours = dir.join("ours.json");
    let (code, _out, err) = rgx(&[
        "scene",
        "frames",
        "--scene",
        &fixture("g24/scene_synthetic.gltf"),
        "--out",
        ours.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "{err}");

    // 门内 ⇒ PASS（exit 0）。
    let rg_json = fixture("g24/rg_frames_synthetic.json");
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "interop",
        "--ours",
        ours.to_str().expect("utf8"),
        "--rg",
        &rg_json,
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("verdict: PASS"), "{stdout}");

    // 负控：把 RG 侧 FR_A 的 X 挪 1mm ⇒ 必须 FAIL（exit 1），不许只报 PASS。
    let doc = read_frames(&rg_json);
    let mut frames = doc["frames"].as_array().expect("frames").clone();
    for f in frames.iter_mut() {
        if f["name"] == "FR_A" {
            let mut pose = f["xyzwpr"].as_array().expect("xyzwpr").clone();
            pose[0] = serde_json::json!(101.0);
            f["xyzwpr"] = serde_json::Value::Array(pose);
        }
    }
    let bad = dir.join("rg_bad.json");
    std::fs::write(
        &bad,
        serde_json::to_string_pretty(&serde_json::json!({"frames": frames})).expect("json"),
    )
    .expect("write");
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "interop",
        "--ours",
        ours.to_str().expect("utf8"),
        "--rg",
        bad.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("FR_A"), "{stdout}");
    assert!(stdout.contains("verdict: FAIL"), "{stdout}");
}

#[test]
fn interop_reports_incomplete_when_a_frame_is_not_comparable() {
    let dir = tmp_dir("partial");
    let ours = dir.join("ours.json");
    let (code, _out, err) = rgx(&[
        "scene",
        "frames",
        "--scene",
        &fixture("g24/scene_synthetic.gltf"),
        "--out",
        ours.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "{err}");

    // RG 侧两帧半值（NaN）⇒ 不可比 ⇒ INCOMPLETE（exit 2），不是 PASS。
    let partial = dir.join("rg_partial.json");
    std::fs::write(
        &partial,
        r#"{"schema":"rgx/g24-frames/v0.1","frames":[
            {"name":"FR_A","xyzwpr":[100.0,0.0,0.0,90.0,0.0,0.0]},
            {"name":"FR_B","xyzwpr":[100.0,0.0,50.0,90.0,NaN,0.0]},
            {"name":"FR_C","xyzwpr":[0.0,0.0,10.0,0.0,0.0,90.0]}]}"#,
    )
    .expect("write");
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "interop",
        "--ours",
        ours.to_str().expect("utf8"),
        "--rg",
        partial.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("PARTIAL"), "{stdout}");
    assert!(stdout.contains("verdict: INCOMPLETE"), "{stdout}");
}

#[test]
fn g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates() {
    let dir = tmp_dir("merge");
    let out = dir.join("merged.json");

    // 正控：两侧重叠分量等值保留；布局层缺的 P 从控制器层补齐；布局层独有帧原样保留。
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "merge",
        "--layout",
        &fixture("g24/layout_frames_synth.json"),
        "--controller",
        &fixture("g24/controller_mnuframe_synth.json"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("merged frames=3"), "{stdout}");
    assert!(stdout.contains("filled=1"), "{stdout}");
    assert!(stdout.contains("overlap_checked=11"), "{stdout}");
    assert!(stdout.contains("worst_delta=0.000000000"), "{stdout}");
    let doc = read_frames(out.to_str().expect("utf8"));
    assert_eq!(doc["schema"], "rgx/g24-frames/v0.1");
    assert_eq!(doc["frames"].as_array().expect("frames").len(), 3);
    let jig01 = frame_of(&doc, "JIG01_LH");
    assert!(
        (jig01[4] - 0.0).abs() < 1e-12,
        "布局层缺的 P 必须由控制器层补齐：{jig01:?}"
    );
    assert!((jig01[0] + 2091.8).abs() < 1e-9 && (jig01[3] - 89.93).abs() < 1e-9);
    let jig02 = frame_of(&doc, "JIG02_RH");
    for (got, want) in jig02
        .iter()
        .zip([1191.13, 1248.11, -745.388, 179.97, -0.04, -59.32])
    {
        assert!((got - want).abs() < 1e-9, "等值分量必须保留：{jig02:?}");
    }
    let tipdress = frame_of(&doc, "TIPDRESS");
    for (got, want) in tipdress.iter().zip([500.0, 200.0, 100.0, 0.0, 0.0, 0.0]) {
        assert!(
            (got - want).abs() < 1e-9,
            "布局层独有帧原样保留：{tipdress:?}"
        );
    }

    // 负控 1：两侧重叠分量不一致（JIG02_RH X 差 8.87mm）⇒ FAIL(exit 1)，不落 out。
    let conflict_out = dir.join("conflict_merged.json");
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "merge",
        "--layout",
        &fixture("g24/layout_frames_conflict_synth.json"),
        "--controller",
        &fixture("g24/controller_mnuframe_synth.json"),
        "--out",
        conflict_out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 1, "stdout={stdout}\nstderr={stderr}");
    assert!(stderr.contains("FAIL"), "{stderr}");
    assert!(
        stderr.contains("JIG02_RH") && stderr.contains("X"),
        "{stderr}"
    );
    assert!(
        stderr.contains("不一致") && stderr.contains("不合并"),
        "{stderr}"
    );
    assert!(
        !conflict_out.exists(),
        "冲突时不得写出 merged.json（先比后补，不许边比边写）"
    );

    // 负控 2：布局层同名重复帧 ⇒ 输入错 exit 3，拒绝静默覆写，不落 out。
    let dup_out = dir.join("dup_merged.json");
    let (code, stdout, stderr) = rgx(&[
        "g24",
        "merge",
        "--layout",
        &fixture("g24/layout_frames_duplicate_synth.json"),
        "--controller",
        &fixture("g24/controller_mnuframe_synth.json"),
        "--out",
        dup_out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 3, "stdout={stdout}\nstderr={stderr}");
    assert!(stderr.contains("同名重复帧"), "{stderr}");
    assert!(stderr.contains("DUP_FR"), "{stderr}");
    assert!(stderr.contains("拒绝静默覆写"), "{stderr}");
    assert!(!dup_out.exists(), "重复帧被拒绝时不得写出 merged.json");

    // 失败路径同样不得遗留临时文件（atomic write 未进入；目录里只有正控 out）。
    let leftovers: Vec<String> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "merged.json")
        .collect();
    assert!(
        leftovers.is_empty(),
        "merge 失败路径遗留文件：{leftovers:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
