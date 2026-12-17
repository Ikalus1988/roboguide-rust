//! `rgx check` 批量目录并行全检表：分组、退出码优先级、确定性 JSON 与单文件兼容门。

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn temp_dir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("rgx-check-batch").join(case);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn run_json(args: &[&str]) -> (i32, serde_json::Value, String, String) {
    let (code, stdout, stderr) = run(args);
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON：{e}\nstdout={stdout}\nstderr={stderr}")
    });
    (code.unwrap_or(-1), v, stdout, stderr)
}

fn base_program() -> String {
    std::fs::read_to_string(fixture("program_synth.ls")).expect("read fixture")
}

fn passing_program() -> String {
    // 障碍盒在 y∈[-20,20]；把路径抬到 y=200 即清空，同时保持可达。
    base_program().replace("Y =     0.000", "Y =   200.000")
}

fn unreachable_program() -> String {
    base_program()
        .replace("465.000", "5000.000")
        .replace("665.000", "5000.000")
        .replace("615.000", "5000.000")
        .replace("565.000", "5000.000")
}

fn copy_fixture(name: &str, dst: &Path) {
    std::fs::copy(fixture(name), dst).expect("copy fixture");
}

#[test]
fn single_file_invocation_stays_legacy_contract() {
    let (code, v, _out, err) = run_json(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--jobs",
        "1",
        "--json",
    ]);
    assert_eq!(code, 3, "单文件缺输入仍是 INCOMPLETE：{err}");
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
    assert!(v.get("results").is_none(), "单文件不得走批量结果结构：{v}");
    assert!(v.get("schema").is_none(), "{v}");
}

#[test]
fn batch_mixed_dir_groups_pass_fail_error_and_never_panics() {
    let dir = temp_dir("mixed");
    std::fs::write(dir.join("a_pass.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("b_fail.ls"), base_program()).unwrap();
    copy_fixture("malformed/03_ls_garbage_text.ls", &dir.join("c_bad.ls"));

    let dir_s = path_s(&dir);
    let (code, v, _out, err) = run_json(&[
        "check",
        &dir_s,
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_clear.json"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--jobs",
        "auto",
        "--json",
    ]);
    assert!(!err.contains("panicked"), "畸形 .ls 不得 panic：{err}");
    assert_eq!(code, 1, "有 FAIL/ERROR 必须退出 1：{v}");
    assert_eq!(v["schema"], "rgx/check-batch/v0.1", "{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    assert_eq!(v["summary"]["total"], 3, "{v}");
    assert_eq!(v["summary"]["pass_count"], 1, "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 0, "{v}");
    assert_eq!(v["summary"]["fail_count"], 1, "{v}");
    assert_eq!(v["summary"]["error_count"], 1, "{v}");

    let results = v["results"].as_array().expect("results array");
    assert_eq!(results.len(), 3, "{v}");
    let programs: Vec<&str> = results
        .iter()
        .map(|r| r["program"].as_str().unwrap_or(""))
        .collect();
    let mut sorted = programs.clone();
    sorted.sort();
    assert_eq!(programs, sorted, "结果必须按路径字典序输出：{programs:?}");
    assert_eq!(results[0]["verdict"], "PASS", "{}", results[0]);
    assert_eq!(results[1]["verdict"], "FAIL", "{}", results[1]);
    assert_eq!(results[2]["verdict"], "ERROR", "{}", results[2]);
    assert_eq!(
        results[1]["failed_sections"][0], "刀尖碰撞",
        "{}",
        results[1]
    );
    assert!(results[2]["report"].is_null(), "{}", results[2]);
    assert!(
        results[2]["error"].as_str().is_some_and(|s| !s.is_empty()),
        "{}",
        results[2]
    );
    // 成功条目的内嵌 report 与单文件同一份 JSON 契约
    assert_eq!(results[0]["report"]["verdict"], "PASS", "{v}");
    assert_eq!(results[0]["report"]["calibrated"], false, "{v}");
}

#[test]
fn batch_incomplete_is_not_pass_and_fail_takes_priority() {
    // 1) 只跑可达、缺 mesh/obstacle ⇒ INCOMPLETE(3)，pass_count 必须为 0
    let inc_dir = temp_dir("incomplete_only");
    std::fs::write(inc_dir.join("ok.ls"), base_program()).unwrap();
    let (code, v, _out, err) = run_json(&[
        "check",
        &path_s(&inc_dir),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入必须 INCOMPLETE：{err}\n{v}");
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
    assert_eq!(v["exit_code"], 3, "{v}");
    assert_eq!(
        v["summary"]["pass_count"], 0,
        "INCOMPLETE 绝不计入 PASS：{v}"
    );
    assert_eq!(v["summary"]["incomplete_count"], 1, "{v}");
    assert_eq!(v["results"][0]["verdict"], "INCOMPLETE", "{v}");
    assert!(
        !v["results"][0]["skipped_sections"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{v}"
    );

    // 2) INCOMPLETE + FAIL + ERROR ⇒ FAIL(1) 最高优先级
    let mix_dir = temp_dir("priority");
    std::fs::write(mix_dir.join("a_reachable.ls"), base_program()).unwrap();
    std::fs::write(mix_dir.join("b_unreachable.ls"), unreachable_program()).unwrap();
    copy_fixture("malformed/03_ls_garbage_text.ls", &mix_dir.join("c_bad.ls"));
    let (code, v, _out, err) = run_json(&[
        "check",
        &path_s(&mix_dir),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "FAIL 必须压过 INCOMPLETE：{err}\n{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["summary"]["pass_count"], 0, "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 1, "{v}");
    assert_eq!(v["summary"]["fail_count"], 1, "{v}");
    assert_eq!(v["summary"]["error_count"], 1, "{v}");
}

#[test]
fn batch_jobs_serial_and_parallel_json_are_byte_identical_and_deterministic() {
    let dir = temp_dir("determinism");
    for i in 0..4 {
        std::fs::write(dir.join(format!("p{i}_pass.ls")), passing_program()).unwrap();
        std::fs::write(dir.join(format!("f{i}_fail.ls")), base_program()).unwrap();
    }
    copy_fixture("malformed/03_ls_garbage_text.ls", &dir.join("z_bad.ls"));
    let dir_s = path_s(&dir);
    let common = [
        "check",
        &dir_s,
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_clear.json"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ];
    let mut args1 = common.to_vec();
    args1.extend(["--jobs", "1"]);
    let mut args_auto = common.to_vec();
    args_auto.extend(["--jobs", "auto"]);
    let mut args2 = common.to_vec();
    args2.extend(["--jobs", "2"]);

    let (c1, out1, err1) = run(&args1);
    let (ca, out_auto, erra) = run(&args_auto);
    let (c2, out2, err2) = run(&args2);
    assert_eq!(c1, Some(1), "{err1}");
    assert_eq!(ca, Some(1), "{erra}");
    assert_eq!(c2, Some(1), "{err2}");
    assert!(!err1.contains("panicked"), "{err1}");
    assert!(!erra.contains("panicked"), "{erra}");
    assert_eq!(
        out1, out_auto,
        "--jobs 1 与 --jobs auto JSON 必须逐字节一致（含输出顺序）"
    );
    assert_eq!(out1, out2, "--jobs 1 与 --jobs 2 JSON 必须逐字节一致");
    // 同命令双跑仍逐字节一致
    let (_, out_auto2, _) = run(&args_auto);
    assert_eq!(out_auto, out_auto2, "同命令双跑必须逐字节一致");
    let v: serde_json::Value = serde_json::from_str(&out_auto).unwrap();
    assert_eq!(v["summary"]["total"], 9, "{v}");
    let programs: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["program"].as_str().unwrap().to_string())
        .collect();
    let mut sorted = programs.clone();
    sorted.sort();
    assert_eq!(programs, sorted, "{programs:?}");
}

#[test]
fn batch_multi_file_args_and_usage_errors() {
    let dir = temp_dir("multifile");
    let a = dir.join("a.ls");
    let b = dir.join("b.ls");
    std::fs::write(&a, passing_program()).unwrap();
    std::fs::write(&b, base_program()).unwrap();
    let a_s = path_s(&a);
    let b_s = path_s(&b);
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");
    let common = [
        "check",
        &a_s,
        &b_s,
        "--model",
        &model,
        "--robot-mesh",
        &rig,
        "--obstacle",
        &obs,
        "--json",
    ];
    let (c_ab, out_ab, err_ab) = run(&common);
    assert_eq!(c_ab, Some(1), "{err_ab}");
    let v: serde_json::Value = serde_json::from_str(&out_ab).unwrap();
    assert_eq!(v["summary"]["total"], 2, "{v}");
    assert_eq!(v["results"][0]["program"], a_s, "{v}");
    assert_eq!(v["results"][1]["program"], b_s, "{v}");
    // 反转位置参数顺序，输出仍按路径排序
    let (_, out_ba, _) = run(&[
        "check",
        &b_s,
        &a_s,
        "--model",
        &model,
        "--robot-mesh",
        &rig,
        "--obstacle",
        &obs,
        "--json",
    ]);
    assert_eq!(out_ab, out_ba, "位置参数顺序不得影响确定性输出");

    // 空目录 ⇒ 无匹配文件 ⇒ exit 2
    let empty = temp_dir("empty");
    let (code, _out, err) = run(&["check", &path_s(&empty), "--model", &model, "--json"]);
    assert_eq!(code, Some(2), "无匹配文件必须退出 2：{err}");
    // 非法 --jobs ⇒ exit 2
    let (code, _out, err) = run(&["check", &path_s(&empty), "--model", &model, "--jobs", "0"]);
    assert_eq!(code, Some(2), "非法 --jobs 必须退出 2：{err}");
}
