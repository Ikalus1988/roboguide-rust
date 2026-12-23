//! `rgx check --baseline <batch.json>`：批量体检回归对比的 CLI 契约。
//!
//! 真子进程 + `serde_json` 解析；夹具全部放系统临时目录，不写仓库、不联网、不碰控制器。

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn temp_case(case: &str) -> PathBuf {
    let root = std::env::temp_dir().join("rgx-check-baseline").join(case);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("tmp case dir");
    root
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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

fn run_json(args: &[&str]) -> (i32, Value, String, String) {
    let (code, stdout, stderr) = run(args);
    let v: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON：{e}\nstdout={stdout}\nstderr={stderr}")
    });
    (code.unwrap_or(-1), v, stdout, stderr)
}

fn base_program() -> String {
    std::fs::read_to_string(fixture("program_synth.ls")).expect("read fixture")
}

fn passing_program() -> String {
    // 障碍盒在 y∈[-20,20]；抬到 y=200 即清空，同时保持可达。
    base_program().replace("Y =     0.000", "Y =   200.000")
}

fn copy_fixture(name: &str, dst: &Path) {
    std::fs::copy(fixture(name), dst).expect("copy fixture");
}

fn check_flags(model: &str, rig: &str, obs: &str) -> Vec<String> {
    vec![
        "--model".to_string(),
        model.to_string(),
        "--robot-mesh".to_string(),
        rig.to_string(),
        "--obstacle".to_string(),
        obs.to_string(),
    ]
}

fn write_baseline(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec(value).expect("serialize baseline"))
        .expect("write baseline");
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_str().expect("string").to_string())
        .collect()
}

#[test]
fn baseline_diff_classifies_added_removed_new_resolved_changed_and_keeps_old_report() {
    let root = temp_case("core_diff");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let baseline_path = root.join("baseline.json");
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");

    // baseline 状态
    std::fs::write(dir.join("a_stays_pass.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("b_pass_to_fail.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("c_fail_to_pass.ls"), base_program()).unwrap();
    std::fs::write(dir.join("d_removed_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("e_removed_pass.ls"), passing_program()).unwrap();
    copy_fixture(
        "malformed/03_ls_garbage_text.ls",
        &dir.join("f_removed_error.ls"),
    );
    std::fs::write(dir.join("g_stays_fail.ls"), base_program()).unwrap();
    copy_fixture(
        "malformed/03_ls_garbage_text.ls",
        &dir.join("h_error_to_fail.ls"),
    );
    std::fs::write(dir.join("i_fail_to_error.ls"), base_program()).unwrap();
    std::fs::write(dir.join("j_pass_to_error.ls"), passing_program()).unwrap();

    let dir_s = path_s(&dir);
    let mut args: Vec<String> = vec!["check".into(), dir_s.clone(), "--json".into()];
    args.extend(check_flags(&model, &rig, &obs));
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, baseline_v, baseline_out, err) = run_json(&arg_refs);
    assert_eq!(code, 1, "baseline 含 FAIL/ERROR：{err}\n{baseline_v}");
    assert!(
        baseline_v.get("baseline_diff").is_none(),
        "无 --baseline 不得出现 baseline_diff：{baseline_v}"
    );
    std::fs::write(&baseline_path, &baseline_out).unwrap();

    // current 状态：翻转 b/c/h/i/j，删除 d/e/f，新增两个文件
    std::fs::write(dir.join("b_pass_to_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("c_fail_to_pass.ls"), passing_program()).unwrap();
    std::fs::remove_file(dir.join("d_removed_fail.ls")).unwrap();
    std::fs::remove_file(dir.join("e_removed_pass.ls")).unwrap();
    std::fs::remove_file(dir.join("f_removed_error.ls")).unwrap();
    std::fs::write(dir.join("h_error_to_fail.ls"), base_program()).unwrap();
    copy_fixture(
        "malformed/03_ls_garbage_text.ls",
        &dir.join("i_fail_to_error.ls"),
    );
    copy_fixture(
        "malformed/03_ls_garbage_text.ls",
        &dir.join("j_pass_to_error.ls"),
    );
    std::fs::write(dir.join("z_added_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("z_added_pass.ls"), passing_program()).unwrap();

    // 不带 --baseline 的旧报告（对照）
    let (code_plain, plain_v, plain_out, err_plain) = run_json(&arg_refs);
    assert_eq!(code_plain, 1, "{err_plain}\n{plain_v}");
    assert!(
        plain_v.get("baseline_diff").is_none(),
        "无 --baseline 不得出现 baseline_diff：{plain_v}"
    );

    let baseline_s = path_s(&baseline_path);
    let mut with_args = args.clone();
    with_args.extend(["--baseline".into(), baseline_s.clone()]);
    let with_refs: Vec<&str> = with_args.iter().map(String::as_str).collect();
    let (code_with, with_v, with_out, err_with) = run_json(&with_refs);
    assert_eq!(code_with, code_plain, "baseline 不改变退出码：{err_with}");
    assert!(!err_with.contains("panicked"), "{err_with}");
    assert!(!with_out.contains("Traceback"), "{with_out}");

    let diff = &with_v["baseline_diff"];
    let p = |name: &str| path_s(&dir.join(name));
    assert_eq!(
        strs(&diff["added"]),
        vec![p("z_added_fail.ls"), p("z_added_pass.ls")]
    );
    assert_eq!(
        strs(&diff["removed"]),
        vec![
            p("d_removed_fail.ls"),
            p("e_removed_pass.ls"),
            p("f_removed_error.ls")
        ]
    );
    assert_eq!(
        strs(&diff["new_failures"]),
        vec![
            p("b_pass_to_fail.ls"),
            p("j_pass_to_error.ls"),
            p("z_added_fail.ls")
        ]
    );
    assert_eq!(
        strs(&diff["resolved_failures"]),
        vec![
            p("c_fail_to_pass.ls"),
            p("d_removed_fail.ls"),
            p("f_removed_error.ls")
        ]
    );
    assert_eq!(
        diff["changed"],
        json!([
            {"program": p("b_pass_to_fail.ls"), "before": "PASS", "after": "FAIL"},
            {"program": p("c_fail_to_pass.ls"), "before": "FAIL", "after": "PASS"},
            {"program": p("h_error_to_fail.ls"), "before": "ERROR", "after": "FAIL"},
            {"program": p("i_fail_to_error.ls"), "before": "FAIL", "after": "ERROR"},
            {"program": p("j_pass_to_error.ls"), "before": "PASS", "after": "ERROR"},
        ])
    );
    assert_eq!(
        diff["summary"],
        json!({
            "added": 2,
            "removed": 3,
            "new_failures": 3,
            "resolved_failures": 3,
            "changed": 5,
            "total_baseline": 10,
            "total_current": 9,
        })
    );

    // 去掉 baseline_diff 后与不带 --baseline 的报告深度相等
    let mut stripped = with_v.clone();
    stripped
        .as_object_mut()
        .unwrap()
        .remove("baseline_diff")
        .expect("baseline_diff present");
    assert_eq!(stripped, plain_v, "旧字段必须与不带 --baseline 完全一致");
    assert!(
        !plain_out.contains("baseline_diff"),
        "无 --baseline 旧 JSON 不得新增字段：{plain_out}"
    );
}

#[test]
fn baseline_json_is_deterministic_across_jobs_and_human_mode_appends_summary() {
    let root = temp_case("jobs_and_human");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let baseline_path = root.join("baseline.json");
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");
    let dir_s = path_s(&dir);

    std::fs::write(dir.join("a_pass.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("b_flip.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("c_stays_fail.ls"), base_program()).unwrap();
    let mut common: Vec<String> = vec!["check".into(), dir_s.clone()];
    common.extend(check_flags(&model, &rig, &obs));
    let mut base_args = common.clone();
    base_args.extend(["--jobs".into(), "1".into(), "--json".into()]);
    let base_refs: Vec<&str> = base_args.iter().map(String::as_str).collect();
    let (_, _, baseline_out, err) = run_json(&base_refs);
    assert!(!err.contains("panicked"), "{err}");
    std::fs::write(&baseline_path, &baseline_out).unwrap();

    // 翻转 b_flip.ls：PASS -> FAIL
    std::fs::write(dir.join("b_flip.ls"), base_program()).unwrap();
    let baseline_s = path_s(&baseline_path);

    // JSON：加/不加 baseline，jobs 1 与 auto 都逐字节一致
    let mut plain1 = common.clone();
    plain1.extend(["--jobs".into(), "1".into(), "--json".into()]);
    let mut plain_auto = common.clone();
    plain_auto.extend(["--jobs".into(), "auto".into(), "--json".into()]);
    let p1: Vec<&str> = plain1.iter().map(String::as_str).collect();
    let pa: Vec<&str> = plain_auto.iter().map(String::as_str).collect();
    let (c1, out1, e1) = run(&p1);
    let (ca, outa, ea) = run(&pa);
    assert_eq!(c1, Some(1), "{e1}");
    assert_eq!(ca, Some(1), "{ea}");
    assert_eq!(out1, outa, "无 baseline 时 jobs 1/auto 逐字节一致");
    assert!(!out1.contains("baseline_diff"), "{out1}");

    let mut with1 = plain1.clone();
    with1.extend(["--baseline".into(), baseline_s.clone()]);
    let mut with_auto = plain_auto.clone();
    with_auto.extend(["--baseline".into(), baseline_s.clone()]);
    let w1: Vec<&str> = with1.iter().map(String::as_str).collect();
    let wa: Vec<&str> = with_auto.iter().map(String::as_str).collect();
    let (cw1, outw1, ew1) = run(&w1);
    let (cwa, outwa, ewa) = run(&wa);
    assert_eq!(cw1, Some(1), "{ew1}");
    assert_eq!(cwa, Some(1), "{ewa}");
    assert_eq!(outw1, outwa, "有 baseline 时 jobs 1/auto 逐字节一致");
    assert!(outw1.contains("baseline_diff"), "{outw1}");
    let v: Value = serde_json::from_str(&outw1).unwrap();
    assert_eq!(
        strs(&v["baseline_diff"]["new_failures"]),
        vec![path_s(&dir.join("b_flip.ls"))]
    );

    // 人读模式：无 baseline 不变；有 baseline 追加摘要与 changed 程序名
    let (cp, out_plain, ep) = run(&common.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(cp, Some(1), "{ep}");
    assert!(out_plain.contains("check-batch:"), "{out_plain}");
    assert!(
        !out_plain.contains("baseline:"),
        "无 --baseline 人读输出不得出现 baseline 段：{out_plain}"
    );
    let mut human = common.clone();
    human.extend(["--baseline".into(), baseline_s]);
    let (ch, out_human, eh) = run(&human.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(ch, Some(1), "{eh}");
    assert!(!eh.contains("panicked"), "{eh}");
    assert!(out_human.contains("check-batch:"), "{out_human}");
    assert!(out_human.contains("baseline:"), "{out_human}");
    assert!(out_human.contains("new_failures=1"), "{out_human}");
    assert!(out_human.contains("b_flip.ls"), "{out_human}");
    assert!(out_human.contains("changed:"), "{out_human}");
    assert!(out_human.contains("PASS→FAIL"), "{out_human}");
}

#[test]
fn baseline_paths_normalize_backslashes_and_ignore_embedded_baseline_diff() {
    let root = temp_case("path_norm");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    let dir_s = path_s(&dir);
    let mut args: Vec<String> = vec!["check".into(), dir_s, "--json".into()];
    args.extend(check_flags(&model, &rig, &obs));
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, mut baseline_v, _out, err) = run_json(&arg_refs);
    assert_eq!(code, 0, "{err}\n{baseline_v}");

    // 把 baseline 里的 program 换成 Windows 反斜杠风格，并塞入应被忽略的 baseline_diff
    let prog = baseline_v["results"][0]["program"]
        .as_str()
        .unwrap()
        .to_string();
    baseline_v["results"][0]["program"] = json!(prog.replace('/', "\\"));
    baseline_v["baseline_diff"] = json!({"junk": "must be ignored"});
    let baseline_path = root.join("baseline_backslash.json");
    write_baseline(&baseline_path, &baseline_v);
    let baseline_s = path_s(&baseline_path);
    let mut with_args = args.clone();
    with_args.extend(["--baseline".into(), baseline_s]);
    let with_refs: Vec<&str> = with_args.iter().map(String::as_str).collect();
    let (code, v, _out, err) = run_json(&with_refs);
    assert_eq!(code, 0, "{err}\n{v}");
    let diff = &v["baseline_diff"];
    for key in [
        "added",
        "removed",
        "new_failures",
        "resolved_failures",
        "changed",
    ] {
        assert_eq!(diff[key], json!([]), "{key} 应为空：{diff}");
    }
    assert_eq!(diff["summary"]["total_baseline"], 1, "{diff}");
    assert_eq!(diff["summary"]["total_current"], 1, "{diff}");
}

#[test]
fn bad_baselines_exit_2_with_empty_stdout_and_never_emit_current_report() {
    let root = temp_case("bad_baselines");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    let dir_s = path_s(&dir);
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");

    let valid_results = json!([{"program": "a.ls", "verdict": "PASS"}]);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("not_json", b"{not json".to_vec()),
        ("invalid_utf8", vec![0xFF, 0xFE, b'{', b'}']),
        ("not_object", b"[]".to_vec()),
        (
            "wrong_schema",
            serde_json::to_vec(&json!({"schema": "rgx/check-batch/v0.0", "results": valid_results}))
                .unwrap(),
        ),
        (
            "missing_schema",
            serde_json::to_vec(&json!({"results": valid_results})).unwrap(),
        ),
        (
            "results_missing",
            serde_json::to_vec(&json!({"schema": "rgx/check-batch/v0.1"})).unwrap(),
        ),
        (
            "results_not_array",
            serde_json::to_vec(&json!({"schema": "rgx/check-batch/v0.1", "results": {}})).unwrap(),
        ),
        (
            "item_not_object",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": ["a.ls"]}),
            )
            .unwrap(),
        ),
        (
            "missing_program",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": [{"verdict": "PASS"}]}),
            )
            .unwrap(),
        ),
        (
            "empty_program",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": [{"program": "", "verdict": "PASS"}]}),
            )
            .unwrap(),
        ),
        (
            "program_not_string",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": [{"program": 7, "verdict": "PASS"}]}),
            )
            .unwrap(),
        ),
        (
            "missing_verdict",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": [{"program": "a.ls"}]}),
            )
            .unwrap(),
        ),
        (
            "invalid_verdict",
            serde_json::to_vec(
                &json!({"schema": "rgx/check-batch/v0.1", "results": [{"program": "a.ls", "verdict": "OK"}]}),
            )
            .unwrap(),
        ),
        (
            "duplicate_program",
            serde_json::to_vec(&json!({
                "schema": "rgx/check-batch/v0.1",
                "results": [
                    {"program": "a.ls", "verdict": "PASS"},
                    {"program": "a.ls", "verdict": "FAIL"}
                ]
            }))
            .unwrap(),
        ),
        (
            "duplicate_after_normalize",
            serde_json::to_vec(&json!({
                "schema": "rgx/check-batch/v0.1",
                "results": [
                    {"program": "dir/a.ls", "verdict": "PASS"},
                    {"program": "dir\\a.ls", "verdict": "FAIL"}
                ]
            }))
            .unwrap(),
        ),
    ];

    let mut base_args: Vec<String> = vec!["check".into(), dir_s.clone()];
    base_args.extend(check_flags(&model, &rig, &obs));
    base_args.push("--json".into());

    for (name, bytes) in cases {
        let p = root.join(format!("{name}.json"));
        std::fs::write(&p, bytes).unwrap();
        let mut args = base_args.clone();
        args.extend(["--baseline".into(), path_s(&p)]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, stdout, stderr) = run(&refs);
        assert_eq!(code, Some(2), "{name}: 坏 baseline 必须 exit 2: {stderr}");
        assert!(
            stdout.trim().is_empty(),
            "{name}: 坏 baseline 不得输出当前报告：{stdout}"
        );
        assert!(!stderr.trim().is_empty(), "{name}: 要有可读 stderr");
        assert!(
            !stderr.contains("panicked") && !stderr.contains("Traceback"),
            "{name}: {stderr}"
        );
    }

    // 不存在的 baseline 文件
    let missing = path_s(&root.join("no_such_baseline.json"));
    let mut args = base_args.clone();
    args.extend(["--baseline".into(), missing]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, stdout, stderr) = run(&refs);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(!stderr.trim().is_empty(), "{stderr}");

    // 人读模式坏 baseline 也不得输出半份报告
    let bad_human = root.join("not_json.json");
    let mut args: Vec<String> = vec!["check".into(), dir_s];
    args.extend(check_flags(&model, &rig, &obs));
    args.extend(["--baseline".into(), path_s(&bad_human)]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, stdout, stderr) = run(&refs);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");

    // 缺 --baseline 值
    let mut args = base_args;
    args.push("--baseline".into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, stdout, stderr) = run(&refs);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(stderr.contains("--baseline"), "{stderr}");
}

#[test]
fn single_file_with_baseline_is_rejected_rc2_without_stdout() {
    let root = temp_case("single_file_reject");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.ls");
    std::fs::write(&file, passing_program()).unwrap();
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");

    // 先生成一份合法 baseline
    let mut gen_args: Vec<String> = vec!["check".into(), path_s(&dir), "--json".into()];
    gen_args.extend(check_flags(&model, &rig, &obs));
    let gen_refs: Vec<&str> = gen_args.iter().map(String::as_str).collect();
    let (code, _v, out, err) = run_json(&gen_refs);
    assert_eq!(code, 0, "{err}");
    let baseline_path = root.join("baseline.json");
    std::fs::write(&baseline_path, out).unwrap();
    let baseline_s = path_s(&baseline_path);

    let file_s = path_s(&file);
    for json_flag in [false, true] {
        let mut args: Vec<String> = vec![
            "check".into(),
            file_s.clone(),
            "--model".into(),
            model.clone(),
            "--baseline".into(),
            baseline_s.clone(),
        ];
        if json_flag {
            args.push("--json".into());
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, stdout, stderr) = run(&refs);
        assert_eq!(code, Some(2), "单文件 + --baseline 必须 exit 2: {stderr}");
        assert!(stdout.trim().is_empty(), "单文件拒绝不得输出报告：{stdout}");
        assert!(stderr.contains("--baseline"), "{stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
    }

    // 即使 baseline 不存在，单文件契约仍先拒绝（不是去读 baseline）
    let mut args = vec![
        "check",
        &file_s,
        "--model",
        &model,
        "--baseline",
        "/no/such/baseline.json",
    ];
    let (code, stdout, stderr) = run(&args);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(stderr.contains("--baseline"), "{stderr}");
    args.push("--json");
    let (code, stdout, stderr) = run(&args);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
}

/// 可被 RG 装载器接受且三项全过的合成 `.ls`（全 CRLF 或故意 LF）。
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
fn compat_failures_participate_in_new_and_resolved_failures() {
    let root = temp_case("compat_baseline");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let model = fx("synth6-3d.def");
    let rig = fx("rig_synth_clear.json");
    let obs = fx("obstacle_box_synth.json");
    let file = dir.join("BADLF.LS");
    let dir_s = path_s(&dir);

    // baseline：LF 不可装载（体检 PASS，但 --compat 压出 FAIL）
    std::fs::write(&file, loadable_program("BADLF", false)).unwrap();
    let mut args: Vec<String> = vec![
        "check".into(),
        dir_s.clone(),
        "--compat".into(),
        "--json".into(),
    ];
    args.extend(check_flags(&model, &rig, &obs));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, baseline_v, baseline_out, err) = run_json(&refs);
    assert_eq!(code, 1, "LF + --compat 整体 FAIL：{err}\n{baseline_v}");
    assert_eq!(baseline_v["results"][0]["verdict"], "PASS", "{baseline_v}");
    assert_eq!(
        baseline_v["results"][0]["compat"]["loadable"], false,
        "{baseline_v}"
    );
    let baseline1 = root.join("baseline_lf.json");
    std::fs::write(&baseline1, &baseline_out).unwrap();

    // current：修成 CRLF，可装载 => 旧 compat FAIL 计入 resolved_failures
    std::fs::write(&file, loadable_program("BADLF", true)).unwrap();
    let mut with_args = args.clone();
    with_args.extend(["--baseline".into(), path_s(&baseline1)]);
    let refs: Vec<&str> = with_args.iter().map(String::as_str).collect();
    let (code, v, _out, err) = run_json(&refs);
    assert_eq!(code, 0, "CRLF + --compat 全过：{err}\n{v}");
    assert_eq!(v["results"][0]["verdict"], "PASS", "{v}");
    assert_eq!(
        v["baseline_diff"]["resolved_failures"],
        json!([path_s(&file)]),
        "{v}"
    );
    assert_eq!(v["baseline_diff"]["new_failures"], json!([]), "{v}");
    assert_eq!(v["baseline_diff"]["changed"], json!([]), "{v}");

    // baseline2：CRLF 可装载；current 退回 LF 不可装载 => 计入 new_failures
    let mut base2_args = args.clone();
    base2_args.extend(["--jobs".into(), "1".into()]);
    let refs: Vec<&str> = base2_args.iter().map(String::as_str).collect();
    let (code, base2_v, base2_out, err) = run_json(&refs);
    assert_eq!(code, 0, "{err}\n{base2_v}");
    let baseline2 = root.join("baseline_crlf.json");
    std::fs::write(&baseline2, base2_out).unwrap();
    std::fs::write(&file, loadable_program("BADLF", false)).unwrap();
    let mut with2 = args;
    with2.extend(["--baseline".into(), path_s(&baseline2)]);
    let refs: Vec<&str> = with2.iter().map(String::as_str).collect();
    let (code, v, _out, err) = run_json(&refs);
    assert_eq!(code, 1, "{err}\n{v}");
    assert_eq!(
        v["baseline_diff"]["new_failures"],
        json!([path_s(&file)]),
        "{v}"
    );
    assert_eq!(v["baseline_diff"]["resolved_failures"], json!([]), "{v}");
    assert_eq!(v["baseline_diff"]["changed"], json!([]), "{v}");
}
