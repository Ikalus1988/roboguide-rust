//! `rgx mcp` 只读工具 `check_batch` 的 baseline 回归对比契约（真 stdio JSON-RPC）。
//!
//! 判据：
//! 1. `tools/list` 的 `check_batch` schema 含可选 `baseline` / `baseline_json`（不改 required）；
//! 2. `baseline` 文件路径、`baseline_json` 对象、`baseline_json` JSON 字符串三种输入与真实 CLI
//!    `rgx check <current> ... --baseline <baseline.json> --json` 的 stdout 解析结果**对象深度相等**
//!    （含 `schema/verdict/exit_code/summary/results/notes/baseline_diff`），去掉 `baseline_diff`
//!    后与不带基线的同参数 MCP 报告深度相等；不传基线不含 `baseline_diff` 键；
//! 3. 错误边界 fail-fast：两字段同时给/类型错/坏 JSON/错 schema/缺字段/非法 verdict/重复
//!    program/空白路径等一律 `isError=true`、不产生报告形状，且坏基线先于当前体检（缺模型、
//!    缺输入路径、超 `max_files` 都不会盖过基线错误）；有效基线时 `max_files` 超限仍正常报错；
//! 4. 与 `compat:true` 组合：compat 压出的 FAIL 参与 new/resolved；baseline 自带 `baseline_diff`
//!    被忽略（只看 `results`）；只读：fixture 目录与 baseline 文件内容/mtime 不变。
//!
//! 测试只用临时目录与离线夹具，不联网、不写仓库文件、不连控制器。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fixture(name: &str) -> String {
    fixture_path(name).to_string_lossy().replace('\\', "/")
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn temp_case(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rgx-mcp-baseline-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp dir");
    root
}

struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (Vec<u8>, SystemTime)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("dir entry"))
            .collect();
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("path under root")
                    .to_string_lossy()
                    .into_owned();
                let bytes = std::fs::read(&path).expect("read file");
                let mtime = std::fs::metadata(&path)
                    .expect("metadata")
                    .modified()
                    .expect("mtime");
                out.insert(rel, (bytes, mtime));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn run_mcp_session(requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for req in requests {
            writeln!(stdin, "{req}").expect("write request");
        }
        stdin.flush().expect("flush requests");
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait rgx mcp");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("thread 'main' panicked"),
        "rgx mcp panicked:\n{stderr}"
    );
    assert!(
        out.status.success(),
        "rgx mcp exit {:?}\nstderr={stderr}",
        out.status.code()
    );
    String::from_utf8(out.stdout)
        .expect("stdout utf8")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("response line must be JSON"))
        .collect()
}

fn mcp_call(tool: &str, args: Value) -> Value {
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": args}
    });
    let responses = run_mcp_session(&[req]);
    assert_eq!(responses.len(), 1, "{responses:?}");
    let resp = &responses[0];
    assert!(resp.get("error").is_none(), "JSON-RPC error: {resp}");
    resp["result"].clone()
}

fn payload_of(result: &Value) -> Value {
    assert_eq!(result["isError"], json!(false), "{result}");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("missing text: {result}"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("payload must be JSON: {e}\n{text}"))
}

fn error_text(result: &Value) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("missing error text: {result}"))
        .to_string();
    assert!(!text.trim().is_empty(), "empty error text: {result}");
    assert!(
        !text.contains("panicked") && !text.contains("Traceback"),
        "error text must be readable: {text}"
    );
    assert!(
        !text.contains("\"schema\"") && !text.contains("\"results\""),
        "error must not look like a report: {text}"
    );
    if let Ok(parsed) = serde_json::from_str::<Value>(&text) {
        assert!(
            parsed.get("schema").is_none()
                && parsed.get("results").is_none()
                && parsed.get("baseline_diff").is_none(),
            "error must not return a report-shaped JSON: {text}"
        );
    }
    text
}

fn cli(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn cli_json(args: &[&str]) -> (i32, Value, String, String) {
    let (code, stdout, stderr) = cli(args);
    let v: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("CLI --json must be valid JSON: {e}\nstdout={stdout}\nstderr={stderr}")
    });
    (code, v, stdout, stderr)
}

fn base_program() -> String {
    std::fs::read_to_string(fixture_path("program_synth.ls")).expect("read program fixture")
}

fn passing_program() -> String {
    base_program().replace("Y =     0.000", "Y =   200.000")
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_str().expect("string").to_string())
        .collect()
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

#[test]
fn tools_list_schema_exposes_optional_baseline_and_baseline_json() {
    let responses = run_mcp_session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ]);
    let list = responses
        .iter()
        .find(|r| r["id"] == json!(2))
        .expect("tools/list response");
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 14, "tool surface must stay 14");
    let cb = tools
        .iter()
        .find(|t| t["name"] == json!("check_batch"))
        .expect("check_batch tool");
    assert_eq!(cb["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(cb["annotations"]["destructiveHint"], json!(false));
    let schema = &cb["inputSchema"];
    let required: Vec<&str> = schema["required"]
        .as_array()
        .expect("required")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(required, vec!["paths", "model"]);
    let props = &schema["properties"];
    assert_eq!(props["baseline"]["type"], json!("string"));
    let bj_types = props["baseline_json"]["type"]
        .as_array()
        .expect("baseline_json type list");
    assert!(bj_types.iter().any(|v| v == &json!("object")));
    assert!(bj_types.iter().any(|v| v == &json!("string")));
}

#[test]
fn baseline_three_forms_match_cli_deeply_and_keep_plain_report_unchanged() {
    let root = temp_case("deep_equal");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).expect("work dir");
    let model = fixture("synth6-3d.def");
    let rig = fixture("rig_synth_clear.json");
    let obs = fixture("obstacle_box_synth.json");

    // baseline 状态：6 个文件（PASS/FAIL 混合，含之后会被删除的项）
    std::fs::write(dir.join("a_stays_pass.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("b_pass_to_fail.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("c_fail_to_pass.ls"), base_program()).unwrap();
    std::fs::write(dir.join("d_stays_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("e_removed_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("f_removed_pass.ls"), passing_program()).unwrap();

    let dir_s = path_s(&dir);
    let mut base_args: Vec<String> = vec![
        "check".into(),
        dir_s.clone(),
        "--jobs".into(),
        "1".into(),
        "--json".into(),
    ];
    base_args.extend(check_flags(&model, &rig, &obs));
    let base_refs: Vec<&str> = base_args.iter().map(String::as_str).collect();
    let (base_code, baseline_v, baseline_out, base_err) = cli_json(&base_refs);
    assert_eq!(base_code, 1, "baseline 应含 FAIL：{base_err}\n{baseline_v}");
    assert!(
        baseline_v.get("baseline_diff").is_none(),
        "无 --baseline 不得出现 baseline_diff：{baseline_v}"
    );
    let baseline_path = root.join("baseline.json");
    std::fs::write(&baseline_path, &baseline_out).unwrap();
    let baseline_s = path_s(&baseline_path);

    // current 状态：PASS→FAIL、FAIL→PASS、保留 2 个、删 2 个、增 2 个
    std::fs::write(dir.join("b_pass_to_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("c_fail_to_pass.ls"), passing_program()).unwrap();
    std::fs::remove_file(dir.join("e_removed_fail.ls")).unwrap();
    std::fs::remove_file(dir.join("f_removed_pass.ls")).unwrap();
    std::fs::write(dir.join("z_added_fail.ls"), base_program()).unwrap();
    std::fs::write(dir.join("z_added_pass.ls"), passing_program()).unwrap();

    // CLI 对照：不带 baseline 与 --baseline 都跑一遍
    let (plain_code, cli_plain, _plain_out, err) = {
        let refs: Vec<&str> = base_args.iter().map(String::as_str).collect();
        cli_json(&refs)
    };
    assert_eq!(plain_code, 1, "{err}\n{cli_plain}");
    assert!(
        cli_plain.get("baseline_diff").is_none(),
        "CLI 无 --baseline 不得有 baseline_diff：{cli_plain}"
    );
    let mut cli_with_args = base_args.clone();
    cli_with_args.extend(["--baseline".into(), baseline_s.clone()]);
    let cli_with_refs: Vec<&str> = cli_with_args.iter().map(String::as_str).collect();
    let (with_code, cli_with, _with_out, with_err) = cli_json(&cli_with_refs);
    assert_eq!(with_code, plain_code, "baseline 不改变退出码：{with_err}");
    assert!(cli_with.get("baseline_diff").is_some(), "{cli_with}");

    let before = snapshot_tree(&root);

    // 不带基线的 MCP 输出与 R6/CLI 旧输出一致且无 baseline_diff
    let mcp_plain = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 1
        }),
    ));
    assert_eq!(mcp_plain, cli_plain, "无基线 MCP 与 CLI 深等");
    assert!(
        mcp_plain.get("baseline_diff").is_none(),
        "不传基线不得含 baseline_diff：{mcp_plain}"
    );

    // 形态 1：baseline 文件路径
    let mcp_path = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 1,
            "baseline": baseline_s
        }),
    ));
    assert_eq!(
        mcp_path, cli_with,
        "MCP baseline 路径必须与 CLI --baseline --json 对象深度相等"
    );
    let mut stripped = mcp_path.clone();
    stripped
        .as_object_mut()
        .unwrap()
        .remove("baseline_diff")
        .expect("baseline_diff must be present");
    assert_eq!(
        stripped, mcp_plain,
        "去掉 baseline_diff 后旧字段必须与无基线报告完全一致"
    );

    // 精确断言 diff 分类与 summary
    let diff = &mcp_path["baseline_diff"];
    let p = |name: &str| path_s(&dir.join(name));
    assert_eq!(
        strs(&diff["added"]),
        vec![p("z_added_fail.ls"), p("z_added_pass.ls")]
    );
    assert_eq!(
        strs(&diff["removed"]),
        vec![p("e_removed_fail.ls"), p("f_removed_pass.ls")]
    );
    assert_eq!(
        strs(&diff["new_failures"]),
        vec![p("b_pass_to_fail.ls"), p("z_added_fail.ls")]
    );
    assert_eq!(
        strs(&diff["resolved_failures"]),
        vec![p("c_fail_to_pass.ls"), p("e_removed_fail.ls")]
    );
    assert_eq!(
        diff["changed"],
        json!([
            {"program": p("b_pass_to_fail.ls"), "before": "PASS", "after": "FAIL"},
            {"program": p("c_fail_to_pass.ls"), "before": "FAIL", "after": "PASS"},
        ])
    );
    assert_eq!(
        diff["summary"],
        json!({
            "added": 2,
            "removed": 2,
            "new_failures": 2,
            "resolved_failures": 2,
            "changed": 2,
            "total_baseline": 6,
            "total_current": 6,
        })
    );

    // 形态 2：baseline_json 内联 JSON 对象
    let mcp_obj = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 1,
            "baseline_json": baseline_v.clone()
        }),
    ));
    assert_eq!(mcp_obj, cli_with, "MCP baseline_json 对象应与 CLI 深等");

    // 形态 3：baseline_json JSON 字符串
    let mcp_str = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 1,
            "baseline_json": baseline_out.clone()
        }),
    ));
    assert_eq!(mcp_str, cli_with, "MCP baseline_json 字符串应与 CLI 深等");
    assert_eq!(mcp_path, mcp_obj, "路径/对象/字符串三形态应互相深等");
    assert_eq!(mcp_obj, mcp_str, "对象/字符串两形态应深等");

    // baseline 自带 baseline_diff 时忽略，只看 results
    let mut baseline_with_junk = baseline_v.clone();
    baseline_with_junk["baseline_diff"] = json!({"junk": "must be ignored"});
    let mcp_junk = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 1,
            "baseline_json": baseline_with_junk
        }),
    ));
    assert_eq!(mcp_junk, cli_with, "baseline 内嵌 baseline_diff 必须被忽略");

    // 确定性：jobs 2 与 jobs 1、CLI --jobs 2 一致
    let mut cli_jobs2 = base_args.clone();
    cli_jobs2.extend([
        "--baseline".into(),
        baseline_s.clone(),
        "--jobs".into(),
        "2".into(),
    ]);
    let cli_jobs2_refs: Vec<&str> = cli_jobs2.iter().map(String::as_str).collect();
    let (code2, cli_jobs2_v, _, err2) = cli_json(&cli_jobs2_refs);
    assert_eq!(code2, 1, "{err2}\n{cli_jobs2_v}");
    let mcp_jobs2 = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "jobs": 2,
            "baseline": baseline_s
        }),
    ));
    assert_eq!(mcp_jobs2, cli_jobs2_v, "jobs 2 MCP 与 CLI 深等");
    assert_eq!(mcp_jobs2, cli_with, "baseline 输出不随 jobs 变化");

    // 只读：fixture 目录与 baseline 文件内容/mtime 均未变
    let after = snapshot_tree(&root);
    assert_eq!(before, after, "check_batch 不得修改任何输入文件/mtime");
}

#[test]
fn bad_baselines_fail_fast_before_current_check_and_errors_are_readable() {
    let root = temp_case("errors");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).expect("work dir");
    std::fs::write(dir.join("a.ls"), passing_program()).unwrap();
    std::fs::write(dir.join("b.ls"), base_program()).unwrap();
    let dir_s = path_s(&dir);
    let model = fixture("synth6-3d.def");

    let valid_obj = json!({
        "schema": "rgx/check-batch/v0.1",
        "results": [{"program": path_s(&dir.join("a.ls")), "verdict": "PASS"}]
    });
    let valid_str = serde_json::to_string(&valid_obj).unwrap();
    let valid_path = root.join("baseline_valid.json");
    std::fs::write(&valid_path, serde_json::to_vec(&valid_obj).unwrap()).unwrap();

    let write_case = |name: &str, value: &Value| -> String {
        let path = root.join(format!("{name}.json"));
        std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
        path_s(&path)
    };
    let not_json_path = root.join("not_json.json");
    std::fs::write(&not_json_path, b"{not json").unwrap();
    let not_json_s = path_s(&not_json_path);

    let bad_results =
        |results: Value| json!({"schema": "rgx/check-batch/v0.1", "results": results});
    let dup = bad_results(json!([
        {"program": "a.ls", "verdict": "PASS"},
        {"program": "a.ls", "verdict": "FAIL"}
    ]));

    let cases: Vec<(&str, Value)> = vec![
        (
            "both given",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": path_s(&valid_path), "baseline_json": valid_obj
            }),
        ),
        (
            "missing baseline file",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": path_s(&root.join("no_such_baseline.json"))
            }),
        ),
        (
            "baseline bad json file",
            json!({"paths": [dir_s], "model": model, "baseline": not_json_s}),
        ),
        (
            "baseline wrong schema",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case(
                    "wrong_schema",
                    &json!({"schema": "rgx/check-batch/v0.0", "results": []})
                )
            }),
        ),
        (
            "baseline results missing",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case("no_results", &json!({"schema": "rgx/check-batch/v0.1"}))
            }),
        ),
        (
            "baseline results not array",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case(
                    "results_obj",
                    &json!({"schema": "rgx/check-batch/v0.1", "results": {}})
                )
            }),
        ),
        (
            "baseline item missing program",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case(
                    "missing_program",
                    &bad_results(json!([{"verdict": "PASS"}]))
                )
            }),
        ),
        (
            "baseline item empty program",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case(
                    "empty_program",
                    &bad_results(json!([{"program": "", "verdict": "PASS"}]))
                )
            }),
        ),
        (
            "baseline item invalid verdict",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case(
                    "invalid_verdict",
                    &bad_results(json!([{"program": "a.ls", "verdict": "OK"}]))
                )
            }),
        ),
        (
            "baseline duplicate program",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": write_case("dup_program", &dup)
            }),
        ),
        (
            "baseline wrong arg type",
            json!({"paths": [dir_s], "model": model, "baseline": 42}),
        ),
        (
            "baseline whitespace",
            json!({"paths": [dir_s], "model": model, "baseline": "   "}),
        ),
        (
            "baseline_json number",
            json!({"paths": [dir_s], "model": model, "baseline_json": 42}),
        ),
        (
            "baseline_json bool",
            json!({"paths": [dir_s], "model": model, "baseline_json": true}),
        ),
        (
            "baseline_json array",
            json!({"paths": [dir_s], "model": model, "baseline_json": []}),
        ),
        (
            "baseline_json empty string",
            json!({"paths": [dir_s], "model": model, "baseline_json": "   "}),
        ),
        (
            "baseline_json bad json string",
            json!({"paths": [dir_s], "model": model, "baseline_json": "{not json"}),
        ),
        (
            "baseline_json non-object json string",
            json!({"paths": [dir_s], "model": model, "baseline_json": "[1,2]"}),
        ),
        (
            "baseline_json wrong schema",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": serde_json::to_string(
                    &json!({"schema": "rgx/check-batch/v0.0", "results": []})
                )
                .unwrap()
            }),
        ),
        (
            "baseline_json wrong schema object",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": {"schema": "rgx/check-batch/v0.0", "results": []}
            }),
        ),
        (
            "baseline_json results not array",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": {
                    "schema": "rgx/check-batch/v0.1",
                    "results": "nope"
                }
            }),
        ),
        (
            "baseline_json item missing program",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": bad_results(json!([{"verdict": "PASS"}]))
            }),
        ),
        (
            "baseline_json invalid verdict",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": bad_results(json!([{"program": "a.ls", "verdict": "OK"}]))
            }),
        ),
        (
            "baseline_json duplicate program",
            json!({
                "paths": [dir_s], "model": model,
                "baseline_json": dup
            }),
        ),
    ];

    for (label, args) in &cases {
        let text = error_text(&mcp_call("check_batch", args.clone()));
        if *label == "both given" {
            assert!(
                text.contains("either") && text.contains("baseline_json"),
                "{label}: {text}"
            );
        }
        if *label == "baseline whitespace" || *label == "baseline_json empty string" {
            assert!(text.contains("non-empty"), "{label}: {text}");
        }
    }

    // fail-fast：坏基线必须先于当前体检（缺模型 / 缺输入 / 超 max_files 都不得盖过基线错误）
    let bad_idx = fixture("definitely-missing-model.def");
    let missing_path = path_s(&root.join("no_such_program_dir"));
    for (label, args) in [
        (
            "bad baseline vs missing model",
            json!({
                "paths": [dir_s], "model": bad_idx,
                "baseline": not_json_s
            }),
        ),
        (
            "bad inline baseline vs missing model",
            json!({
                "paths": [dir_s], "model": bad_idx,
                "baseline_json": "{not json"
            }),
        ),
        (
            "bad baseline vs missing input path",
            json!({
                "paths": [missing_path], "model": model,
                "baseline": not_json_s
            }),
        ),
        (
            "bad baseline vs max_files limit",
            json!({
                "paths": [dir_s], "model": model, "max_files": 1,
                "baseline": not_json_s
            }),
        ),
    ] {
        let text = error_text(&mcp_call("check_batch", args));
        assert!(
            text.to_ascii_lowercase().contains("baseline"),
            "{label}: baseline error must win: {text}"
        );
        assert!(
            !text.contains("definitely-missing-model.def") && !text.contains("max_files"),
            "{label}: current check error must not preempt baseline: {text}"
        );
    }

    // 有效基线 + 超 max_files：仍报超限（isError=true，无部分报告）
    let over = mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s], "model": model, "max_files": 1,
            "baseline": path_s(&valid_path)
        }),
    );
    let over_text = error_text(&over);
    assert!(
        over_text.contains("max_files") && over_text.contains('2') && over_text.contains('1'),
        "valid baseline must still hit max_files error: {over_text}"
    );

    // 有效基线 Json 字符串正常成功（反证上面的错误都来自基线/边界而非工具整体坏掉）
    let ok = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s], "model": model, "jobs": 1,
            "baseline_json": valid_str
        }),
    ));
    assert_eq!(ok["schema"], json!("rgx/check-batch/v0.1"), "{ok}");
    assert!(ok["baseline_diff"].is_object(), "{ok}");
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
fn baseline_diff_reflects_compat_verdict_failures_like_cli() {
    let root = temp_case("compat");
    let _cleanup = Cleanup(root.clone());
    let dir = root.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let model = fixture("synth6-3d.def");
    let rig = fixture("rig_synth_clear.json");
    let obs = fixture("obstacle_box_synth.json");
    let file = dir.join("BADLF.LS");
    let dir_s = path_s(&dir);
    let file_s = path_s(&file);

    // baseline：LF 不可装载（体检 PASS，但 --compat 压出 FAIL）
    std::fs::write(&file, loadable_program("BADLF", false)).unwrap();
    let mut args: Vec<String> = vec![
        "check".into(),
        dir_s.clone(),
        "--compat".into(),
        "--jobs".into(),
        "1".into(),
        "--json".into(),
    ];
    args.extend(check_flags(&model, &rig, &obs));
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, baseline_v, baseline_out, err) = cli_json(&refs);
    assert_eq!(code, 1, "LF + --compat 整体 FAIL：{err}\n{baseline_v}");
    assert_eq!(baseline_v["results"][0]["verdict"], json!("PASS"));
    assert_eq!(baseline_v["results"][0]["compat"]["loadable"], json!(false));
    let baseline_path = root.join("baseline_lf.json");
    std::fs::write(&baseline_path, &baseline_out).unwrap();
    let baseline_s = path_s(&baseline_path);

    // current：修成 CRLF，可装载 => 旧 compat FAIL 计入 resolved_failures
    std::fs::write(&file, loadable_program("BADLF", true)).unwrap();
    let mut with_args = args.clone();
    with_args.extend(["--baseline".into(), baseline_s.clone()]);
    let with_refs: Vec<&str> = with_args.iter().map(String::as_str).collect();
    let (code, cli_v, _out, err) = cli_json(&with_refs);
    assert_eq!(code, 0, "CRLF + --compat 全过：{err}\n{cli_v}");
    assert_eq!(
        cli_v["baseline_diff"]["resolved_failures"],
        json!([file_s]),
        "{cli_v}"
    );
    let mcp_v = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "compat": true,
            "jobs": 1,
            "baseline": baseline_s
        }),
    ));
    assert_eq!(mcp_v, cli_v, "compat baseline MCP 与 CLI 深等");
    assert_eq!(mcp_v["baseline_diff"]["new_failures"], json!([]));
    assert_eq!(mcp_v["baseline_diff"]["changed"], json!([]));

    // baseline2：CRLF 可装载；current 退回 LF 不可装载 => 计入 new_failures
    let mut base2_args = args.clone();
    base2_args.extend(["--jobs".into(), "1".into()]);
    let refs2: Vec<&str> = base2_args.iter().map(String::as_str).collect();
    let (code, _base2_v, base2_out, err) = cli_json(&refs2);
    assert_eq!(code, 0, "{err}");
    let baseline2_path = root.join("baseline_crlf.json");
    std::fs::write(&baseline2_path, &base2_out).unwrap();
    let baseline2_s = path_s(&baseline2_path);
    std::fs::write(&file, loadable_program("BADLF", false)).unwrap();
    let mut with2 = args;
    with2.extend(["--baseline".into(), baseline2_s]);
    let refs_with2: Vec<&str> = with2.iter().map(String::as_str).collect();
    let (code, cli2_v, _out, err) = cli_json(&refs_with2);
    assert_eq!(code, 1, "{err}\n{cli2_v}");
    assert_eq!(
        cli2_v["baseline_diff"]["new_failures"],
        json!([file_s]),
        "{cli2_v}"
    );
    // 用 baseline_json 字符串传 baseline2，验证与 CLI 深等
    let mcp2_v = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obs,
            "compat": true,
            "jobs": 1,
            "baseline_json": base2_out
        }),
    ));
    assert_eq!(mcp2_v, cli2_v, "compat baseline_json 字符串与 CLI 深等");
    assert_eq!(mcp2_v["baseline_diff"]["resolved_failures"], json!([]));
}
