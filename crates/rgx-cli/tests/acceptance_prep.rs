//! Issue #51（R558LAB 几何真源，data-gate）验收准备门测试：
//! 驱动 `scripts/r558lab_data_gate.sh`，验证：
//! - 缺 bundle/空 bundle → 显式 `SKIP` 且非 0 退出（绝不 PASS）；
//! - 缺文件/坏 JSON/合并冲突 → `FAIL` 且非 0 退出；
//! - 合成完整 bundle → `PASS` 且沿用既有 g24_scene_gate（Rust+Python 对拍）过门；
//! - 1mm 扰动负控 → 必 `FAIL`（不假绿）。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn script() -> PathBuf {
    repo_root().join("scripts/r558lab_data_gate.sh")
}

fn fixture(rel: &str) -> PathBuf {
    repo_root().join("tests/fixtures").join(rel)
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_r558lab_gate_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("mkdir temp");
    d
}

fn run_gate(bundle: Option<&Path>) -> Output {
    let mut cmd = Command::new("bash");
    cmd.arg(script());
    if let Some(b) = bundle {
        cmd.arg("--bundle-dir").arg(b);
    }
    cmd.env("RGX_BIN", env!("CARGO_BIN_EXE_rgx"));
    cmd.env_remove("RGX_R558LAB_DATA_DIR");
    cmd.output().expect("spawn bash r558lab_data_gate.sh")
}

fn stdout_stderr(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

fn copy_fixture(from: &str, to: &Path) {
    std::fs::copy(fixture(from), to)
        .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", from, to.display()));
}

#[test]
fn r558lab_gate_missing_bundle_is_explicit_skip_never_pass() {
    let out = run_gate(None);
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(3),
        "stdout={stdout} stderr={stderr}"
    );
    let all = format!("{stdout}\n{stderr}");
    assert!(all.contains("SKIP") && all.contains("#51"), "{all}");
    assert!(!all.contains("PASS (#51 data-gate)"), "{all}");

    let missing = tmp_dir("missing_parent").join("does-not-exist");
    let out = run_gate(Some(&missing));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(3),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("SKIP") && stdout.contains("#51"),
        "{stdout}"
    );

    let empty = tmp_dir("empty");
    let out = run_gate(Some(&empty));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(3),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("SKIP") && stdout.contains("#51"),
        "{stdout}"
    );
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn r558lab_gate_partial_or_malformed_bundle_fails_closed() {
    // 只有 scene.gltf、没有布局帧表 → FAIL。
    let dir = tmp_dir("partial");
    copy_fixture("g24/scene_synthetic.gltf", &dir.join("scene.gltf"));
    let out = run_gate(Some(&dir));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stderr.contains("FAIL") && stderr.contains("layout"),
        "{stderr}"
    );
    assert!(!stdout.contains("PASS (#51"), "{stdout}");

    // 坏 layout_frames.json → FAIL（门拒绝，不得 PASS）。
    std::fs::write(dir.join("layout_frames.json"), "{ 坏 json").expect("write bad layout");
    let out = run_gate(Some(&dir));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("FAIL (#51") || stderr.contains("FAIL (#51"),
        "stdout={stdout}\nstderr={stderr}"
    );
    assert!(!stdout.contains("PASS (#51"), "{stdout}");

    // 合法 scene + 合法 layout，但 controller JSON 坏 → merge 失败 FAIL。
    copy_fixture(
        "g24/rg_frames_synthetic.json",
        &dir.join("layout_frames.json"),
    );
    std::fs::write(dir.join("controller_mnuframe.json"), "[]").expect("write bad controller");
    let out = run_gate(Some(&dir));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stderr.contains("FAIL") && (stderr.contains("合并失败") || stderr.contains("controller")),
        "stderr={stderr}"
    );
    assert!(!stdout.contains("PASS (#51"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn r558lab_gate_synthetic_bundle_passes_and_1mm_negative_fails() {
    let dir = tmp_dir("positive");
    copy_fixture("g24/scene_synthetic.gltf", &dir.join("scene.gltf"));
    copy_fixture(
        "g24/rg_frames_synthetic.json",
        &dir.join("layout_frames.json"),
    );

    let out = run_gate(Some(&dir));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "synthetic bundle must pass existing gate; stdout={stdout}\nstderr={stderr}"
    );
    assert!(
        stdout.contains("PASS (#51 data-gate)") && stdout.contains("verdict: PASS"),
        "stdout={stdout}\nstderr={stderr}"
    );
    assert!(stdout.contains("worst: 0.0000mm"), "{stdout}");

    // 负控：RG 侧 FR_A X+1mm（超过 0.5mm 门）⇒ 既有门必须 FAIL，脚本 exit 1。
    let layout_path = dir.join("layout_frames.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&layout_path).expect("read layout"))
            .expect("layout JSON");
    let frames = doc["frames"].as_array_mut().expect("frames array");
    let fr_a = frames
        .iter_mut()
        .find(|f| f["name"] == "FR_A")
        .expect("FR_A present");
    fr_a["xyzwpr"][0] = serde_json::json!(fr_a["xyzwpr"][0].as_f64().expect("x") + 1.0);
    std::fs::write(&layout_path, doc.to_string()).expect("write perturbed layout");

    let out = run_gate(Some(&dir));
    let (stdout, stderr) = stdout_stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("verdict: FAIL") || stdout.contains("FAIL (#51"),
        "stdout={stdout}\nstderr={stderr}"
    );
    assert!(!stdout.contains("PASS (#51"), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}
