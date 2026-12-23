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

#[cfg(target_os = "linux")] // 仅被 /proc 线程数单线程测试使用（该测试本身 linux-only）
fn multi_point_moves(move_count: usize) -> String {
    let mut moves = Vec::new();
    let mut prev = [0.0f64; 6];
    for i in 0..move_count {
        let mut to = prev;
        to[0] = if i % 2 == 0 { 12.0 } else { -12.0 };
        to[5] = if i % 3 == 0 { 5.0 } else { -5.0 };
        moves.push(serde_json::json!({
            "kind": "J",
            "from": prev,
            "to": to,
            "seconds": 0.5,
            "term": "FINE",
        }));
        prev = to;
    }
    serde_json::json!({"moves": moves}).to_string()
}

#[test]
fn batch_recurses_nested_dirs_discovers_moves_json_and_ignores_other_files() {
    let dir = temp_dir("nested");
    let deep = dir.join("sub").join("deep");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    std::fs::write(deep.join("b.ls"), base_program()).unwrap();
    copy_fixture("moves_synth.json", &deep.join("moves.json"));
    // 非候选文件必须静默跳过，不进入总数
    std::fs::write(dir.join("ignored.txt"), "not a program").unwrap();
    std::fs::write(deep.join("not-moves.json"), "{}").unwrap();
    std::fs::write(dir.join("other.ls.bak"), base_program()).unwrap();

    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let (code, v, _out, err) = run_json(&["check", &dir_s, "--model", &model, "--json"]);
    assert_eq!(code, 3, "可达但缺碰撞输入应为 INCOMPLETE：{err}\n{v}");
    assert_eq!(v["summary"]["total"], 3, "递归目录+目录内 moves.json：{v}");
    let programs: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["program"].as_str().unwrap().to_string())
        .collect();
    let mut sorted = programs.clone();
    sorted.sort();
    assert_eq!(programs, sorted, "{programs:?}");
    assert!(
        programs.iter().any(|p| p.ends_with("/a.ls")),
        "{programs:?}"
    );
    assert!(
        programs
            .iter()
            .any(|p| p.contains("/sub/deep/") && p.ends_with("/b.ls")),
        "递归子目录必须覆盖：{programs:?}"
    );
    assert!(
        programs
            .iter()
            .any(|p| p.contains("/sub/deep/") && p.ends_with("/moves.json")),
        "目录内 moves.json 必须被发现：{programs:?}"
    );
    assert!(
        programs
            .iter()
            .all(|p| !p.contains("ignored") && !p.contains("not-moves") && !p.ends_with(".bak")),
        "{programs:?}"
    );
    assert!(
        programs.iter().all(|p| !p.contains('\\')),
        "JSON program 路径必须归一正斜杠：{programs:?}"
    );

    // 非 --json 的文本体检表也必须覆盖同样三份
    let (code_text, out_text, err_text) = run(&["check", &dir_s, "--model", &model]);
    assert_eq!(code_text, Some(3), "{err_text}");
    assert!(
        out_text.contains("check-batch: programs=3"),
        "文本表头：{out_text}"
    );
    assert!(out_text.contains("汇总"), "文本表汇总：{out_text}");
    assert!(
        out_text.contains("INCOMPLETE"),
        "文本表须显示 INCOMPLETE 分组：{out_text}"
    );
    assert!(!err_text.contains("panicked"), "{err_text}");
}

#[test]
fn batch_moves_json_alias_and_duplicate_inputs_are_deduplicated() {
    let dir = temp_dir("moves_alias");
    let sub = dir.join("nested");
    std::fs::create_dir_all(&sub).unwrap();
    copy_fixture("moves_synth.json", &sub.join("MOVES.JSON"));
    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let (code, v, _out, err) = run_json(&["check", &dir_s, "--model", &model, "--json"]);
    assert!(
        code == 1 || code == 3,
        "moves.json 大小写不敏感发现：{err}\n{v}"
    );
    assert_eq!(v["summary"]["total"], 1, "{v}");
    assert!(
        v["results"][0]["program"]
            .as_str()
            .is_some_and(|p| p.ends_with("/nested/MOVES.JSON")),
        "{v}"
    );

    // 显式传同一文件的两种写法（含 ./ 冗余）不得重复计数
    let a = dir.join("a.ls");
    std::fs::write(&a, passing_program()).unwrap();
    let a_s = path_s(&a);
    let a_dot = format!("{}/./a.ls", path_s(&dir));
    let (_, v2, _out2, err2) = run_json(&["check", &a_s, &a_dot, "--model", &model, "--json"]);
    assert_eq!(v2["summary"]["total"], 1, "重复路径必须去重：{err2}\n{v2}");
}

#[test]
fn batch_all_malformed_files_are_all_error_without_panic() {
    let dir = temp_dir("all_error");
    copy_fixture("malformed/03_ls_garbage_text.ls", &dir.join("a_bad.ls"));
    copy_fixture("malformed/04_ls_bad_utf8.ls", &dir.join("b_bad.ls"));
    let dir_s = path_s(&dir);
    let (code, v, _out, err) =
        run_json(&["check", &dir_s, "--model", &fx("synth6-3d.def"), "--json"]);
    assert_eq!(
        code, 1,
        "全 ERROR 批次仍为 exit 1（逐文件错误非共享选项错误）：{err}\n{v}"
    );
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    assert_eq!(v["summary"]["total"], 2, "{v}");
    assert_eq!(v["summary"]["error_count"], 2, "{v}");
    assert_eq!(v["summary"]["pass_count"], 0, "{v}");
    assert_eq!(v["summary"]["fail_count"], 0, "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 0, "{v}");
    for r in v["results"].as_array().unwrap() {
        assert_eq!(r["verdict"], "ERROR", "{r}");
        assert_eq!(r["exit_code"], 2, "{r}");
        assert!(r["report"].is_null(), "{r}");
        assert!(r["error"].as_str().is_some_and(|s| !s.is_empty()), "{r}");
    }
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn batch_bad_shared_options_exit_2_with_no_stdout() {
    let dir = temp_dir("shared_opts");
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let cases: Vec<Vec<&str>> = vec![
        vec!["--obstacle", "/nonexistent/obs.json"],
        vec!["--robot-mesh", "/nonexistent/rig.json"],
        vec!["--limits-file", "/nonexistent/limits.json"],
        vec!["--pr-table", "/nonexistent/pr.va"],
        vec!["--frames", "/nonexistent/frames.va"],
        vec!["--dt", "-1"],
        vec!["--dt", "0"],
        vec!["--dt", "NaN"],
        vec!["--assume-seconds", "-2"],
    ];
    for case in cases {
        let mut args: Vec<&str> = vec!["check", &dir_s, "--model", &model, "--json"];
        args.extend(case.iter().copied());
        let (code, stdout, stderr) = run(&args);
        assert_eq!(
            code,
            Some(2),
            "bad shared option {:?} must exit 2: stderr={stderr}",
            case
        );
        assert!(
            stdout.trim().is_empty(),
            "exit 2 不得输出半份 JSON（{:?}）：{stdout}",
            case
        );
        assert!(
            !stderr.trim().is_empty(),
            "exit 2 要有 stderr 说明：{:?}",
            case
        );
    }

    // 单文件兼容门同等口径（共享选项错也是 exit 2、无 stdout）
    let a_s = path_s(&dir.join("a.ls"));
    let (code, stdout, stderr) = run(&[
        "check",
        &a_s,
        "--model",
        &model,
        "--obstacle",
        "/nonexistent/obs.json",
        "--json",
    ]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
}

#[cfg(windows)]
#[test]
fn batch_windows_backslash_paths_are_normalized_in_json() {
    let dir = temp_dir("winpaths");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("a.ls"), passing_program()).unwrap();
    let native_dir = dir.to_string_lossy().into_owned();
    assert!(
        native_dir.contains('\\'),
        "测试前提：Windows 原生路径含反斜杠"
    );
    let (code, v, _out, err) = run_json(&[
        "check",
        &native_dir,
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "{err}\n{v}");
    let programs: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["program"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(programs.len(), 1, "{programs:?}");
    assert!(!programs[0].contains('\\'), "JSON 必须用 /：{programs:?}");
    assert!(programs[0].ends_with("/sub/a.ls"), "{programs:?}");
}

#[cfg(unix)]
#[test]
fn batch_non_utf8_names_are_not_collapsed_by_lossy_display_dedup() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let dir = temp_dir("nonutf8");
    let n1 = dir.join(OsString::from_vec(vec![b'a', 0xFF, b'.', b'l', b's']));
    let n2 = dir.join(OsString::from_vec(vec![b'a', 0xFE, b'.', b'l', b's']));
    std::fs::write(&n1, passing_program()).unwrap();
    std::fs::write(&n2, passing_program()).unwrap();
    let dir_s = path_s(&dir);
    let (code, v, _out, err) =
        run_json(&["check", &dir_s, "--model", &fx("synth6-3d.def"), "--json"]);
    assert_eq!(code, 3, "{err}\n{v}");
    assert_eq!(
        v["summary"]["total"], 2,
        "两个非 UTF-8 文件名不得因 lossy 显示相同被去重吞掉：{err}\n{v}"
    );
    assert_eq!(v["summary"]["error_count"], 0, "{v}");
    let mut programs: Vec<String> = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["program"].as_str().unwrap().to_string())
        .collect();
    programs.sort();
    assert_eq!(programs.len(), 2, "{v}");
    assert_ne!(
        programs[0], programs[1],
        "非 UTF-8 路径输出不得撞成同一串：{programs:?}"
    );
    assert!(
        programs.iter().any(|p| p.ends_with("a%FE.ls")),
        "无效字节必须显式转义：{programs:?}"
    );
    assert!(
        programs.iter().any(|p| p.ends_with("a%FF.ls")),
        "无效字节必须显式转义：{programs:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn batch_jobs1_with_many_points_stays_truly_single_threaded() {
    use std::process::Stdio;
    use std::time::Duration;
    let dir = temp_dir("jobs1_threads");
    let moves = multi_point_moves(8); // 每个 moves.json 产生 16 个目标点（≥8 会触发内层并行阈值）
    for i in 0..24 {
        let sub = dir.join(format!("p{i:02}"));
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("moves.json"), &moves).unwrap();
    }
    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(["check", &dir_s, "--model", &model, "--jobs", "1", "--json"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn rgx");
    let mut max_threads = 0usize;
    loop {
        if let Ok(text) = std::fs::read_to_string(format!("/proc/{}/status", child.id()))
            && let Some(line) = text.lines().find(|l| l.starts_with("Threads:"))
            && let Some(n) = line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse::<usize>().ok())
        {
            max_threads = max_threads.max(n);
        }
        match child.try_wait().expect("try_wait") {
            Some(_) => break,
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    let status = child.wait().expect("wait");
    assert_eq!(
        status.code(),
        Some(3),
        "24 份可达 moves.json 应为 INCOMPLETE(3)"
    );
    assert!(
        max_threads <= 1,
        "--jobs 1 必须真单线程（观测到最大线程数 {max_threads}；内层 check_points 不得再满核起线程）"
    );
}

#[test]
fn batch_embedded_context_and_limits_source_paths_use_forward_slashes() {
    let dir = temp_dir("slash_context");
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    let limits_src = std::fs::read_to_string(fixture("limits_synth6.json")).unwrap();
    let mut limits: serde_json::Value = serde_json::from_str(&limits_src).unwrap();
    limits["SYNTH 6AX"]["source"] = serde_json::json!("fixture\\limits\\source.json");
    let limits_path = dir.join("limits_backslash.json");
    std::fs::write(&limits_path, serde_json::to_string(&limits).unwrap()).unwrap();
    let limits_s = path_s(&limits_path);
    let dir_s = path_s(&dir);
    let (code, v, _out, err) = run_json(&[
        "check",
        &dir_s,
        "--model",
        &fx("synth6-3d.def"),
        "--limits-file",
        &limits_s,
        "--json",
    ]);
    assert_eq!(code, 3, "{err}\n{v}");
    let embedded = &v["results"][0]["report"];
    let ctx = &embedded["context"];
    assert_eq!(
        ctx["limits_source"], "fixture/limits/source.json",
        "批量内嵌 context.limits_source 必须归一正斜杠：{v}"
    );
    assert!(
        !ctx["limits_source"].as_str().unwrap().contains('\\'),
        "{v}"
    );
    let reach_sec = embedded["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == "reach")
        .expect("reach section");
    assert_eq!(
        reach_sec["detail"]["limits_source"], "fixture/limits/source.json",
        "嵌套段 detail 的 limits_source 也要归一：{v}"
    );
    assert!(
        !serde_json::to_string(&v)
            .unwrap()
            .contains("\\\\limits\\\\"),
        "批量 JSON 不得残留反斜杠路径：{v}"
    );
}

#[cfg(unix)]
#[test]
fn batch_symlinks_follow_uniformly_with_explicit_cycle_and_broken_notes() {
    use std::os::unix::fs::symlink;
    let dir = temp_dir("symlink_policy");
    let real = dir.join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("a.ls"), passing_program()).unwrap();
    copy_fixture("moves_synth.json", &real.join("moves.json"));
    let outside = temp_dir("symlink_policy_external");
    let ext = outside.join("ext.ls");
    std::fs::write(&ext, passing_program()).unwrap();
    symlink(&ext, real.join("linked.ls")).unwrap();
    // 目录内自指环
    symlink(&real, real.join("loop")).unwrap();
    // 顶层 symlink 指向目录（与顶层 path.is_dir 同策略）
    symlink(&real, dir.join("linkdir")).unwrap();
    // 断链必须显式报 note，不静默跳过
    symlink(dir.join("missing-target.ls"), dir.join("broken.ls")).unwrap();

    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let (out_code, v, out_raw, err) = run_json(&["check", &dir_s, "--model", &model, "--json"]);
    assert!(
        out_code == 1 || out_code == 3,
        "符号链接目录不得 panic/挂死：{err}\n{v}"
    );
    assert_eq!(
        v["summary"]["total"], 3,
        "real/linkdir 两份目录 + 三份文件（a.ls/moves.json/linked.ls）应去重为 3：{err}\n{v}"
    );
    let notes = v["notes"].as_array().expect("batch notes array");
    assert!(
        notes.iter().any(|n| n
            .as_str()
            .is_some_and(|s| s.contains("cyclic or duplicate directory"))),
        "环/重复目录必须有显式 note：{notes:?}\n{v}"
    );
    assert!(
        notes.iter().any(|n| n
            .as_str()
            .is_some_and(|s| s.contains("skipped broken symlink") && s.contains("broken.ls"))),
        "断链必须有显式 note：{notes:?}\n{v}"
    );
    assert!(
        serde_json::from_str::<serde_json::Value>(&out_raw).is_ok(),
        "JSON 输出必须合法：{out_raw}"
    );

    // 文本表也显式打印 note
    let (_, text_out, text_err) = run(&["check", &dir_s, "--model", &model]);
    assert!(
        text_out.contains("note:") && text_out.contains("broken.ls"),
        "文本表必须打印跳过说明：{text_out}\n{text_err}"
    );

    // 顶层直接传 symlink 目录：统一跟随，结果与传真实目录同口径
    let link_dir_s = path_s(&dir.join("linkdir"));
    let (_, v_link, _raw, err_link) =
        run_json(&["check", &link_dir_s, "--model", &model, "--json"]);
    assert_eq!(
        v_link["summary"]["total"], 3,
        "顶层 symlink 目录必须与子目录同策略跟随：{err_link}\n{v_link}"
    );
    assert!(
        !v_link["notes"].as_array().unwrap().is_empty(),
        "顶层目录内的环也必须显式 note：{v_link}"
    );
}

#[cfg(windows)]
#[test]
fn batch_windows_case_variants_are_deduplicated() {
    let dir = temp_dir("win_case_dedup");
    let upper = dir.join("A.LS");
    std::fs::write(&upper, passing_program()).unwrap();
    let lower = dir.join("a.ls");
    assert!(lower.is_file(), "Windows 大小写变体应指向同一文件");
    let upper_s = path_s(&upper);
    let lower_s = path_s(&lower);
    let model = fx("synth6-3d.def");
    let (code, v, _out, err) =
        run_json(&["check", &upper_s, &lower_s, "--model", &model, "--json"]);
    assert_eq!(code, 3, "{err}\n{v}");
    assert_eq!(
        v["summary"]["total"], 1,
        "Windows A.LS 与 a.ls 不得重复计入 total：{err}\n{v}"
    );
}

/// 一份**可被 RG 装载器接受**且体检三项全过的合成 `.ls`（全 CRLF 或故意 LF）。
fn loadable_program(name: &str, crlf: bool) -> String {
    let body = format!(
        "/PROG  {name}\n\
/ATTR\n\
OWNER\t\t= MNEDITOR;\n\
COMMENT\t\t= \"synthetic\";\n\
PROG_SIZE\t= 0;\n\
CREATE\t\t= DATE 26-12-08  TIME 00:00:00;\n\
MODIFIED\t= DATE 26-12-08  TIME 00:00:00;\n\
FILE_NAME\t= ;\n\
VERSION\t\t= 0;\n\
LINE_COUNT\t= 5;\n\
MEMORY_SIZE\t= 0;\n\
PROTECT\t\t= READ_WRITE;\n\
TCD:  STACK_SIZE\t= 0,\n\
      TASK_PRIORITY\t= 50,\n\
      TIME_SLICE\t= 0,\n\
      BUSY_LAMP_OFF\t= 0,\n\
      ABORT_REQUEST\t= 0,\n\
      PAUSE_REQUEST\t= 0;\n\
DEFAULT_GROUP\t= 1,*,*,*,*;\n\
CONTROL_CODE\t= 00000000 00000000;\n\
/MN\n\
   1:  L P[1] 200mm/sec FINE    ;\n\
   2:  L P[2] 200mm/sec FINE    ;\n\
   3:  L P[3] 200mm/sec FINE    ;\n\
   4:  L P[4] 200mm/sec FINE    ;\n\
   5:  END ;\n\
/POS\n\
P[1]{{\n\
   GP1:\n\
\tUF : 0, UT : 1,\tCONFIG : 'N U T, 0, 0, 0',\n\
\tX =   465.000 mm,\tY =   200.000 mm,\tZ =   115.000 mm,\n\
\tW =  -180.000 deg,\tP =   -90.000 deg,\tR =     0.000 deg\n\
}};\n\
P[2]{{\n\
   GP1:\n\
\tUF : 0, UT : 1,\tCONFIG : 'N U T, 0, 0, 0',\n\
\tX =   665.000 mm,\tY =   200.000 mm,\tZ =   115.000 mm,\n\
\tW =  -180.000 deg,\tP =   -90.000 deg,\tR =     0.000 deg\n\
}};\n\
P[3]{{\n\
   GP1:\n\
\tUF : 0, UT : 1,\tCONFIG : 'N U T, 0, 0, 0',\n\
\tX =   615.000 mm,\tY =   250.000 mm,\tZ =   115.000 mm,\n\
\tW =  -180.000 deg,\tP =   -90.000 deg,\tR =     0.000 deg\n\
}};\n\
P[4]{{\n\
   GP1:\n\
\tUF : 0, UT : 1,\tCONFIG : 'N U T, 0, 0, 0',\n\
\tX =   565.000 mm,\tY =   200.000 mm,\tZ =   115.000 mm,\n\
\tW =  -180.000 deg,\tP =   -90.000 deg,\tR =     0.000 deg\n\
}};\n\
/END\n"
    );
    if crlf {
        body.replace('\n', "\r\n")
    } else {
        body
    }
}

#[test]
fn batch_compat_is_optional_and_default_off_keeps_legacy_json_contract() {
    // 同一份体检全过但行尾为 LF 的 .ls：不带 --compat 走旧契约 exit 0；
    // 带 --compat 兼容判据失败 ⇒ 退出码 1（FAIL 压过 PASS）。
    let dir = temp_dir("compat_default_off");
    std::fs::write(dir.join("BADLF.LS"), loadable_program("BADLF", false)).unwrap();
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
        "--jobs",
        "1",
        "--json",
    ];
    let (code, v, _out, err) = run_json(&common);
    assert_eq!(code, 0, "{err}\n{v}");
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert!(v.get("compat").is_none(), "默认关不得新增顶层 compat：{v}");
    assert!(
        v["results"][0].get("compat").is_none(),
        "默认关不得新增结果 compat：{v}"
    );
    assert_eq!(v["results"][0]["verdict"], "PASS", "{v}");

    let mut with_compat = common.to_vec();
    with_compat.push("--compat");
    let (code, v, _out, err) = run_json(&with_compat);
    assert_eq!(code, 1, "装载兼容失败必须 exit 1：{err}\n{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    assert_eq!(v["compat"]["checked"], 1, "{v}");
    assert_eq!(v["compat"]["loadable"], 0, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 1, "{v}");
    // 体检本身仍是 PASS，但 compat 明确点名失败。
    assert_eq!(v["results"][0]["verdict"], "PASS", "{v}");
    let c = &v["results"][0]["compat"];
    assert_eq!(c["loadable"], false, "{v}");
    assert_eq!(c["exit_code"], 1, "{v}");
    assert_eq!(c["program"], "BADLF", "{v}");
    assert!(
        c["codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "bare_lf"),
        "应点名 bare_lf：{v}"
    );
    assert!(!c["reasons"].as_array().unwrap().is_empty(), "{v}");

    // 单文件仍走旧契约：带 --compat 明确拒绝（exit 2 且无 stdout）。
    let single = path_s(&dir.join("BADLF.LS"));
    let (code, out, err) = run(&[
        "check",
        &single,
        "--model",
        &fx("synth6-3d.def"),
        "--compat",
    ]);
    assert_eq!(code, Some(2), "--compat 仅批量模式：{err}");
    assert!(out.is_empty(), "exit 2 不得出半份输出：{out}");
    assert!(err.contains("--compat"), "{err}");
}

#[test]
fn batch_compat_priority_fail_1_gt_incomplete_3_gt_pass_0_and_json_deterministic() {
    // 1) 只有可装载程序 + 缺碰撞输入 ⇒ 体检 INCOMPLETE(3)，不得伪装 PASS。
    let inc_dir = temp_dir("compat_incomplete");
    std::fs::write(inc_dir.join("A_OK.LS"), loadable_program("A_OK", true)).unwrap();
    let inc_s = path_s(&inc_dir);
    let (code, v, _out, err) = run_json(&[
        "check",
        &inc_s,
        "--model",
        &fx("synth6-3d.def"),
        "--compat",
        "--json",
    ]);
    assert_eq!(code, 3, "{err}\n{v}");
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
    assert_eq!(v["summary"]["pass_count"], 0, "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 1, "{v}");
    assert_eq!(v["compat"]["checked"], 1, "{v}");
    assert_eq!(v["compat"]["loadable"], 1, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 0, "{v}");
    assert_eq!(v["results"][0]["compat"]["loadable"], true, "{v}");
    assert_eq!(
        v["results"][0]["compat"]["codes"],
        serde_json::json!([]),
        "{v}"
    );

    // 2) 同一批旧 LF 文件（体检 INCOMPLETE）加 --compat ⇒ 兼容失败压过 INCOMPLETE → FAIL(1)。
    let inc_bad = temp_dir("compat_incomplete_bad");
    std::fs::write(inc_bad.join("A_BAD.LS"), loadable_program("A_BAD", false)).unwrap();
    let inc_bad_s = path_s(&inc_bad);
    let (code, v, _out, err) = run_json(&[
        "check",
        &inc_bad_s,
        "--model",
        &fx("synth6-3d.def"),
        "--compat",
        "--json",
    ]);
    assert_eq!(code, 1, "compat FAIL 必须压过 INCOMPLETE：{err}\n{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 1, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 1, "{v}");

    // 3) 三项全过且全部可装载 ⇒ PASS(0)，且 --jobs 1 与 auto 逐字节一致。
    let dir = temp_dir("compat_pass_deterministic");
    std::fs::write(dir.join("A_OK.LS"), loadable_program("A_OK", true)).unwrap();
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("B_OK.ls"), loadable_program("B_OK", true)).unwrap();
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
        "--compat",
        "--json",
    ];
    let mut a1 = common.to_vec();
    a1.extend(["--jobs", "1"]);
    let mut aauto = common.to_vec();
    aauto.extend(["--jobs", "auto"]);
    let (c1, out1, err1) = run(&a1);
    let (ca, out_auto, erra) = run(&aauto);
    assert_eq!(c1, Some(0), "{err1}");
    assert_eq!(ca, Some(0), "{erra}");
    assert_eq!(
        out1, out_auto,
        "--jobs 1 与 auto 的 --compat JSON 必须逐字节一致"
    );
    let v: serde_json::Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["summary"]["pass_count"], 2, "{v}");
    assert_eq!(v["compat"]["checked"], 2, "{v}");
    assert_eq!(v["compat"]["loadable"], 2, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 0, "{v}");
    for r in v["results"].as_array().unwrap() {
        assert_eq!(r["verdict"], "PASS", "{r}");
        assert_eq!(r["compat"]["loadable"], true, "{r}");
    }

    // 4) 混入不可装载（LF）文件：体检仍全 PASS，但整体 FAIL(1) 且 compat 计数准确。
    std::fs::write(dir.join("C_BAD.LS"), loadable_program("C_BAD", false)).unwrap();
    let (code, v, _out, err) = run_json(&a1);
    assert_eq!(code, 1, "{err}\n{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["summary"]["pass_count"], 3, "{v}");
    assert_eq!(v["compat"]["checked"], 3, "{v}");
    assert_eq!(v["compat"]["loadable"], 2, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 1, "{v}");
    let bad = v["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["program"].as_str().unwrap_or("").ends_with("C_BAD.LS"))
        .expect("C_BAD result");
    assert_eq!(bad["verdict"], "PASS", "{bad}");
    assert_eq!(bad["compat"]["loadable"], false, "{bad}");
    assert_eq!(bad["compat"]["exit_code"], 1, "{bad}");

    // 5) 混合「可装载好 .ls（INCOMPLETE）」+「损坏坏 .ls（ERROR）」+ --compat --json：
    //    整批不中断，exit 1；坏文件 status=ERROR 且 compat=null，好文件 compat.loadable=true。
    let mix_dir = temp_dir("compat_error_mix");
    std::fs::write(
        mix_dir.join("GOOD_OK.LS"),
        loadable_program("GOOD_OK", true),
    )
    .unwrap();
    copy_fixture(
        "malformed/03_ls_garbage_text.ls",
        &mix_dir.join("BAD_BROKEN.LS"),
    );
    let mix_s = path_s(&mix_dir);
    let (code, v, _out, err) = run_json(&[
        "check",
        &mix_s,
        "--model",
        &fx("synth6-3d.def"),
        "--compat",
        "--jobs",
        "2",
        "--json",
    ]);
    assert!(!err.contains("panicked"), "坏 .ls 不得打断整批：{err}");
    assert_eq!(code, 1, "ERROR + --compat 必须退出 1：{err}\n{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["summary"]["total"], 2, "{v}");
    assert_eq!(v["summary"]["error_count"], 1, "{v}");
    assert_eq!(v["summary"]["incomplete_count"], 1, "{v}");
    assert_eq!(v["summary"]["pass_count"], 0, "{v}");
    let results = v["results"].as_array().expect("results array");
    let bad = results
        .iter()
        .find(|r| {
            r["program"]
                .as_str()
                .unwrap_or("")
                .ends_with("BAD_BROKEN.LS")
        })
        .expect("BAD_BROKEN result");
    let good = results
        .iter()
        .find(|r| r["program"].as_str().unwrap_or("").ends_with("GOOD_OK.LS"))
        .expect("GOOD_OK result");
    assert_eq!(bad["verdict"], "ERROR", "{bad}");
    assert!(bad["error"].as_str().is_some(), "{bad}");
    assert_eq!(bad["report"], serde_json::Value::Null, "{bad}");
    assert_eq!(bad["compat"], serde_json::Value::Null, "{bad}");
    assert_eq!(good["verdict"], "INCOMPLETE", "{good}");
    assert_eq!(good["compat"]["loadable"], true, "{good}");
    assert_eq!(v["compat"]["checked"], 1, "{v}");
    assert_eq!(v["compat"]["loadable"], 1, "{v}");
    assert_eq!(v["compat"]["not_loadable"], 0, "{v}");

    // 6) moves.json 不是 .ls：--compat 下 compat 为 null，不混算进 checked。
    let moves_dir = temp_dir("compat_moves_null");
    copy_fixture("moves_synth.json", &moves_dir.join("moves.json"));
    let moves_s = path_s(&moves_dir);
    let (code, v, _out, err) = run_json(&[
        "check",
        &moves_s,
        "--model",
        &fx("synth6-3d.def"),
        "--compat",
        "--json",
    ]);
    assert!(code == 1 || code == 3, "{err}\n{v}");
    assert_eq!(v["compat"]["checked"], 0, "{v}");
    assert_eq!(v["results"][0]["compat"], serde_json::Value::Null, "{v}");
}
