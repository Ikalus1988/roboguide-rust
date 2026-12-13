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
