//! `rgx mcp` 新只读工具 `check_batch` 的真 stdio JSON-RPC 集成测试。
//!
//! 判据：
//! 1. `tools/list` 返回 15 个工具（含 `check_program` / `check_batch` / `scan`），`check_batch` 的
//!    title/annotations/inputSchema 完整且为只读，`emit_ls` 仍是唯一非只读例外；
//! 2. 同 fixture/参数下 MCP `tools/call check_batch` 的载荷与真实 CLI
//!    `rgx check <dir|files...> --json` 的 stdout 解析结果**对象深度相等**（含 `compat:true`
//!    与 `--compat --json`、变异程序后 verdict 翻转、`jobs` 固定与默认确定性）；
//! 3. 边界/错误：空 paths、空串、缺 model、非法数值/类型、空目录、不存在路径、超 `max_files`、
//!    模型/共享资源加载失败一律 `isError=true`，且不返回部分报告/不 panic；
//! 4. 只读：调用前后 fixture 目录的内容与 mtime 不变；单文件 `check_program` 不回归。
//!
//! 测试只用临时目录与离线夹具，不联网、不写仓库文件、不连控制器。

use std::collections::{BTreeMap, BTreeSet};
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
    fixture_path(name).to_string_lossy().into_owned()
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("rgx-mcp-check-batch-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn base_program() -> String {
    std::fs::read_to_string(fixture_path("program_synth.ls")).expect("read program fixture")
}

fn passing_program() -> String {
    base_program().replace("Y =     0.000", "Y =   200.000")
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

fn response_by_id(responses: &[Value], id: u64) -> Value {
    responses
        .iter()
        .find(|r| r["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("missing response id={id}: {responses:?}"))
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

fn cli(args: &[String]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn cli_json(args: &[String]) -> (i32, Value, String, String) {
    let (code, stdout, stderr) = cli(args);
    let v: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("CLI --json must be valid JSON: {e}\nstdout={stdout}\nstderr={stderr}")
    });
    (code, v, stdout, stderr)
}

fn write_ls(dir: &Path, name: &str, extra_motion: bool) -> String {
    let path = dir.join(format!("{name}.ls"));
    let motion = if extra_motion {
        "  1:  J P[1] 100% FINE    ;\r\n  2:  C P[1]\r\n"
    } else {
        "  1:  J P[1] 100% FINE    ;\r\n"
    };
    let line_count = if extra_motion { 2 } else { 1 };
    let body = format!(
        "/PROG  {name}\r\n\
         /ATTR\r\n\
         OWNER\t\t= MNEDITOR;\r\n\
         COMMENT\t\t= \"{name}\";\r\n\
         PROG_SIZE\t= 0;\r\n\
         CREATE\t\t= DATE 26-12-08  TIME 00:00:00;\r\n\
         MODIFIED\t= DATE 26-12-08  TIME 00:00:00;\r\n\
         FILE_NAME\t= ;\r\n\
         VERSION\t\t= 0;\r\n\
         LINE_COUNT\t= {line_count};\r\n\
         MEMORY_SIZE\t= 0;\r\n\
         PROTECT\t\t= READ_WRITE;\r\n\
         TCD:  STACK_SIZE\t= 0,\r\n\
         \x20     TASK_PRIORITY\t= 50,\r\n\
         \x20     TIME_SLICE\t= 0,\r\n\
         \x20     BUSY_LAMP_OFF\t= 0,\r\n\
         \x20     ABORT_REQUEST\t= 0,\r\n\
         \x20     PAUSE_REQUEST\t= 0;\r\n\
         DEFAULT_GROUP\t= 1,*,*,*,*;\r\n\
         CONTROL_CODE\t= 00000000 00000000;\r\n\
         /MN\r\n\
         {motion}\
         /POS\r\n\
         P[1]{{\r\n\
         \x20  GP1:\r\n\
         \tUF : 0, UT : 1,\r\n\
         \tJ1 =      0.000 deg,\r\n\
         \tJ2 =      0.000 deg,\r\n\
         \tJ3 =      0.000 deg,\r\n\
         \tJ4 =      0.000 deg,\r\n\
         \tJ5 =      0.000 deg,\r\n\
         \tJ6 =      0.000 deg\r\n\
         }};\r\n\
         /END\r\n"
    );
    std::fs::write(&path, body.as_bytes()).expect("write ls");
    path_s(&path)
}

#[test]
fn tools_list_exposes_check_batch_with_schema_title_and_readonly_annotations() {
    let responses = run_mcp_session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ]);
    assert_eq!(
        responses.len(),
        2,
        "notification must not yield response: {responses:?}"
    );
    let list = response_by_id(&responses, 2);
    let tools = list["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 15, "tools/list must have 15 tools");

    let mut names = BTreeSet::new();
    for t in tools {
        let name = t["name"].as_str().expect("tool name");
        assert!(names.insert(name.to_string()), "duplicate tool name {name}");
        assert_eq!(t["inputSchema"]["type"], json!("object"), "{t}");
    }
    for want in ["check_program", "check_batch", "scan", "emit_ls"] {
        assert!(names.contains(want), "missing tool {want}: {names:?}");
    }

    let find = |name: &str| {
        tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("missing tool {name}"))
    };
    let cb = find("check_batch");
    assert_eq!(cb["title"], json!("程序批量体检"));
    assert_eq!(cb["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(cb["annotations"]["destructiveHint"], json!(false));
    assert_eq!(cb["annotations"]["idempotentHint"], json!(true));
    assert_eq!(cb["annotations"]["openWorldHint"], json!(false));
    let schema = &cb["inputSchema"];
    let required: BTreeSet<&str> = schema["required"]
        .as_array()
        .expect("required array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        required.contains("paths") && required.contains("model"),
        "{schema}"
    );
    let props = &schema["properties"];
    assert_eq!(props["paths"]["type"], json!("array"));
    assert_eq!(props["paths"]["minItems"], json!(1));
    assert_eq!(props["paths"]["maxItems"], json!(32));
    assert_eq!(props["model"]["type"], json!("string"));
    assert_eq!(props["compat"]["type"], json!("boolean"));
    assert_eq!(props["compat"]["default"], json!(false));
    assert_eq!(props["jobs"]["type"], json!("integer"));
    assert_eq!(props["jobs"]["minimum"], json!(1));
    assert_eq!(props["jobs"]["maximum"], json!(16));
    assert_eq!(props["jobs"]["default"], json!(1));
    assert_eq!(props["max_files"]["type"], json!("integer"));
    assert_eq!(props["max_files"]["minimum"], json!(1));
    assert_eq!(props["max_files"]["maximum"], json!(500));
    assert_eq!(props["max_files"]["default"], json!(200));
    assert_eq!(props["baseline"]["type"], json!("string"));
    let baseline_json_types = props["baseline_json"]["type"]
        .as_array()
        .expect("baseline_json.type must list object|string");
    for ty in ["object", "string"] {
        assert!(
            baseline_json_types.iter().any(|v| v == &json!(ty)),
            "baseline_json schema must accept {ty}: {schema}"
        );
    }
    assert!(
        !required.contains("baseline") && !required.contains("baseline_json"),
        "baseline fields must stay optional: {schema}"
    );
    let description = cb["description"].as_str().expect("description");
    assert!(description.contains("baseline_json"), "{description}");
    assert!(
        !description.contains("不提供 --baseline"),
        "stale baseline description: {description}"
    );
    for numeric in ["dt_ms", "tcp_radius_mm", "gap_mm"] {
        assert_eq!(props[numeric]["type"], json!("number"), "{schema}");
    }

    let emit = find("emit_ls");
    assert_eq!(emit["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(emit["annotations"]["destructiveHint"], json!(true));
    assert_eq!(emit["annotations"]["openWorldHint"], json!(false));
}

#[test]
fn check_batch_matches_cli_json_and_compat_and_verdict_flip() {
    let dir = temp_dir("compare");
    std::fs::write(dir.join("a_pass.ls"), passing_program()).expect("write pass");
    std::fs::write(dir.join("b_fail.ls"), base_program()).expect("write fail");
    let bad = fixture_path("malformed/03_ls_garbage_text.ls");
    std::fs::copy(&bad, dir.join("c_bad.ls")).expect("copy bad");
    let nested = dir.join("nested");
    std::fs::create_dir_all(&nested).expect("nested");
    std::fs::copy(fixture_path("moves_synth.json"), nested.join("moves.json")).expect("copy moves");

    let dir_s = path_s(&dir);
    let model = fixture("synth6-3d.def");
    let rig = fixture("rig_synth_clear.json");
    let obstacle = fixture("obstacle_box_synth.json");

    let before = snapshot_tree(&dir);

    let cli_args = vec![
        "check".to_string(),
        dir_s.clone(),
        "--model".to_string(),
        model.clone(),
        "--robot-mesh".to_string(),
        rig.clone(),
        "--obstacle".to_string(),
        obstacle.clone(),
        "--jobs".to_string(),
        "1".to_string(),
        "--json".to_string(),
    ];
    let (cli_code, cli_v, _stdout, cli_err) = cli_json(&cli_args);
    assert_eq!(cli_code, 1, "mixed batch should exit 1: {cli_err}");
    assert_eq!(cli_v["schema"], json!("rgx/check-batch/v0.1"));
    assert_eq!(cli_v["verdict"], json!("FAIL"));

    let mcp_args = |jobs: u64| {
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obstacle,
            "jobs": jobs
        })
    };
    let mcp_v1 = payload_of(&mcp_call("check_batch", mcp_args(1)));
    assert_eq!(
        mcp_v1, cli_v,
        "MCP check_batch must equal CLI `rgx check --json` field-for-field"
    );
    assert!(
        mcp_v1.get("baseline_diff").is_none(),
        "no baseline arg must not add baseline_diff: {mcp_v1}"
    );
    assert_eq!(mcp_v1["summary"]["total"], json!(4), "{}", mcp_v1);
    assert_eq!(mcp_v1["summary"]["error_count"], json!(1), "{}", mcp_v1);
    let results = mcp_v1["results"].as_array().expect("results");
    assert_eq!(results.len(), 4);
    assert!(results.iter().any(|r| r["verdict"] == json!("ERROR")));
    assert!(results.iter().any(|r| r["verdict"] == json!("FAIL")));
    assert!(results.iter().any(|r| r["verdict"] == json!("PASS")));

    // 重复调用（jobs 固定）与 jobs=2 均与 CLI jobs=1 输出深等（确定性、分片不漂移）。
    let mcp_v1_repeat = payload_of(&mcp_call("check_batch", mcp_args(1)));
    assert_eq!(mcp_v1, mcp_v1_repeat, "repeat call must be deterministic");
    let mut cli_jobs2 = cli_args.clone();
    let pos = cli_jobs2
        .iter()
        .position(|a| a == "--jobs")
        .expect("--jobs");
    cli_jobs2[pos + 1] = "2".to_string();
    let (code2, cli_v2, _, err2) = cli_json(&cli_jobs2);
    assert_eq!(code2, 1, "{err2}");
    let mcp_v2 = payload_of(&mcp_call("check_batch", mcp_args(2)));
    assert_eq!(mcp_v2, cli_v2, "jobs=2 must match CLI --jobs 2");
    assert_eq!(mcp_v1, mcp_v2, "jobs 1 and 2 output must be identical");

    // compat=true 必须与 CLI --compat --json 深等。
    let mut cli_compat_args = cli_args.clone();
    let insert_at = cli_compat_args.len().checked_sub(1).expect("--json at end");
    cli_compat_args.insert(insert_at, "--compat".to_string());
    let (compat_code, cli_compat, _, compat_err) = cli_json(&cli_compat_args);
    assert_eq!(compat_code, 1, "{compat_err}");
    assert!(cli_compat.get("compat").is_some(), "{cli_compat}");
    let mcp_compat = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": obstacle,
            "jobs": 1,
            "compat": true
        }),
    ));
    assert_eq!(
        mcp_compat, cli_compat,
        "MCP compat=true must equal CLI --compat --json"
    );
    assert!(mcp_compat["compat"]["checked"].as_u64().unwrap_or(0) > 0);

    // 只读：调用后目录内容与 mtime 均未变。
    let after = snapshot_tree(&dir);
    assert_eq!(
        before, after,
        "check_batch must not modify fixture files/mtimes"
    );

    // 反假绿：变异程序让 verdict 翻转并重跑，MCP 仍与 CLI 深等。
    let clean = temp_dir("flip");
    let program = clean.join("only.ls");
    std::fs::write(&program, passing_program()).expect("write clean");
    let clean_s = path_s(&clean);
    let clean_args = vec![
        "check".to_string(),
        clean_s.clone(),
        "--model".to_string(),
        model.clone(),
        "--robot-mesh".to_string(),
        rig.clone(),
        "--obstacle".to_string(),
        fixture("obstacle_box_far_synth.json"),
        "--json".to_string(),
    ];
    let (c0, cli0, _, e0) = cli_json(&clean_args);
    assert_eq!(c0, 0, "clean dir must PASS: {e0}\n{cli0}");
    assert_eq!(cli0["verdict"], json!("PASS"));
    let mcp0 = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [clean_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": fixture("obstacle_box_far_synth.json")
        }),
    ));
    assert_eq!(mcp0, cli0, "clean dir MCP vs CLI");
    assert_eq!(mcp0["verdict"], json!("PASS"));
    assert_eq!(mcp0["exit_code"], json!(0));

    // 变异同一文件 -> FAIL（近障碍），MCP 与 CLI 同步翻转。
    std::fs::write(&program, base_program()).expect("mutate");
    let mut fail_args = clean_args.clone();
    let obs_idx = fail_args
        .iter()
        .position(|a| a.ends_with("obstacle_box_far_synth.json"))
        .expect("far obstacle arg");
    fail_args[obs_idx] = fixture("obstacle_box_synth.json");
    let (c1, cli1, _, e1) = cli_json(&fail_args);
    assert_eq!(c1, 1, "mutated dir must FAIL: {e1}\n{cli1}");
    assert_eq!(cli1["verdict"], json!("FAIL"));
    let mcp1 = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [clean_s],
            "model": model,
            "robot_mesh": rig,
            "obstacle": fixture("obstacle_box_synth.json")
        }),
    ));
    assert_eq!(mcp1, cli1, "mutated dir MCP vs CLI");
    assert_eq!(mcp1["verdict"], json!("FAIL"));
    assert_eq!(mcp1["exit_code"], json!(1));

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&clean);
}

#[test]
fn check_batch_compat_catches_unloadable_ls_like_cli() {
    let dir = temp_dir("compat");
    let ok = write_ls(&dir, "RGXMCPOK01", false);
    let bad = write_ls(&dir, "RGXMCPBAD1", true);
    assert!(ok.ends_with("RGXMCPOK01.ls"));
    assert!(bad.ends_with("RGXMCPBAD1.ls"));
    let dir_s = path_s(&dir);
    let model = fixture("synth6-3d.def");

    let cli_args = vec![
        "check".to_string(),
        dir_s.clone(),
        "--model".to_string(),
        model.clone(),
        "--assume-seconds".to_string(),
        "1.0".to_string(),
        "--compat".to_string(),
        "--json".to_string(),
    ];
    let (code, cli_v, _, err) = cli_json(&cli_args);
    assert_eq!(code, 1, "unloadable .ls must force FAIL: {err}\n{cli_v}");
    assert_eq!(cli_v["verdict"], json!("FAIL"));
    assert_eq!(cli_v["compat"]["checked"], json!(2));
    assert_eq!(cli_v["compat"]["not_loadable"], json!(1));
    assert_eq!(cli_v["compat"]["loadable"], json!(1));

    let mcp_v = payload_of(&mcp_call(
        "check_batch",
        json!({
            "paths": [dir_s],
            "model": model,
            "assume_seconds": 1.0,
            "compat": true
        }),
    ));
    assert_eq!(mcp_v, cli_v, "compat MCP vs CLI deep equal");
    let bad_result = mcp_v["results"]
        .as_array()
        .expect("results")
        .iter()
        .find(|r| {
            r["program"]
                .as_str()
                .is_some_and(|p| p.ends_with("RGXMCPBAD1.ls"))
        })
        .expect("bad result present");
    assert_eq!(
        bad_result["compat"]["loadable"],
        json!(false),
        "{bad_result}"
    );

    // 不传 compat 时旧 schema 不含 compat 键，且不会被误压成 FAIL。
    let mcp_plain = payload_of(&mcp_call(
        "check_batch",
        json!({"paths": [dir_s], "model": model, "assume_seconds": 1.0}),
    ));
    assert!(mcp_plain.get("compat").is_none(), "{mcp_plain}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_batch_invalid_args_and_bounds_are_is_error_without_partial_report() {
    let dir = temp_dir("bounds");
    std::fs::write(dir.join("a.ls"), base_program()).expect("write a");
    std::fs::write(dir.join("b.ls"), passing_program()).expect("write b");
    let empty = temp_dir("empty");
    let dir_s = path_s(&dir);
    let empty_s = path_s(&empty);
    let model = fixture("synth6-3d.def");

    let cases: Vec<(&str, Value)> = vec![
        ("paths missing", json!({"model": model})),
        ("paths empty", json!({"paths": [], "model": model})),
        ("paths empty string", json!({"paths": [""], "model": model})),
        (
            "paths whitespace",
            json!({"paths": ["   "], "model": model}),
        ),
        (
            "paths non-string item",
            json!({"paths": [dir_s, 42], "model": model}),
        ),
        ("paths not array", json!({"paths": dir_s, "model": model})),
        (
            "paths too many",
            json!({"paths": vec!["x"; 33], "model": model}),
        ),
        ("model missing", json!({"paths": [dir_s]})),
        ("model wrong type", json!({"paths": [dir_s], "model": 7})),
        ("model empty", json!({"paths": [dir_s], "model": " "})),
        (
            "jobs zero",
            json!({"paths": [dir_s], "model": model, "jobs": 0}),
        ),
        (
            "jobs 17",
            json!({"paths": [dir_s], "model": model, "jobs": 17}),
        ),
        (
            "jobs string",
            json!({"paths": [dir_s], "model": model, "jobs": "1"}),
        ),
        (
            "jobs float",
            json!({"paths": [dir_s], "model": model, "jobs": 1.5}),
        ),
        (
            "jobs bool",
            json!({"paths": [dir_s], "model": model, "jobs": true}),
        ),
        (
            "max_files zero",
            json!({"paths": [dir_s], "model": model, "max_files": 0}),
        ),
        (
            "max_files 501",
            json!({"paths": [dir_s], "model": model, "max_files": 501}),
        ),
        (
            "max_files string",
            json!({"paths": [dir_s], "model": model, "max_files": "5"}),
        ),
        (
            "compat string",
            json!({"paths": [dir_s], "model": model, "compat": "yes"}),
        ),
        (
            "compat int",
            json!({"paths": [dir_s], "model": model, "compat": 1}),
        ),
        (
            "check_adjacent string",
            json!({"paths": [dir_s], "model": model, "check_adjacent": "yes"}),
        ),
        (
            "tcp radius negative",
            json!({"paths": [dir_s], "model": model, "tcp_radius_mm": -1}),
        ),
        (
            "tcp radius zero",
            json!({"paths": [dir_s], "model": model, "tcp_radius_mm": 0}),
        ),
        (
            "gap negative",
            json!({"paths": [dir_s], "model": model, "gap_mm": -1}),
        ),
        (
            "dt zero",
            json!({"paths": [dir_s], "model": model, "dt_ms": 0}),
        ),
        (
            "dt too small",
            json!({"paths": [dir_s], "model": model, "dt_ms": 0.1}),
        ),
        (
            "dt string",
            json!({"paths": [dir_s], "model": model, "dt_ms": "50"}),
        ),
        (
            "assume negative",
            json!({"paths": [dir_s], "model": model, "assume_seconds": -1}),
        ),
        (
            "obstacle wrong type",
            json!({"paths": [dir_s], "model": model, "obstacle": 123}),
        ),
        (
            "missing input path",
            json!({"paths": [format!("{dir_s}/definitely-missing")], "model": model}),
        ),
        (
            "empty directory",
            json!({"paths": [empty_s], "model": model}),
        ),
        (
            "max_files exceeded",
            json!({"paths": [dir_s], "model": model, "max_files": 1}),
        ),
        (
            "missing model file",
            json!({"paths": [dir_s], "model": fixture("definitely-missing.def")}),
        ),
        (
            "missing obstacle file",
            json!({"paths": [dir_s], "model": model, "obstacle": "/nonexistent/obs.json"}),
        ),
        (
            "missing robot mesh",
            json!({"paths": [dir_s], "model": model, "robot_mesh": "/nonexistent/rig.json"}),
        ),
        (
            "baseline wrong type",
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
            "baseline and baseline_json both given",
            json!({
                "paths": [dir_s], "model": model,
                "baseline": "/nonexistent/baseline.json",
                "baseline_json": {"schema": "rgx/check-batch/v0.1", "results": []}
            }),
        ),
        (
            "baseline missing file",
            json!({"paths": [dir_s], "model": model, "baseline": "/nonexistent/baseline.json"}),
        ),
        (
            "baseline_json wrong schema",
            json!({"paths": [dir_s], "model": model, "baseline_json": "{\"schema\":\"rgx/check-batch/v0.0\",\"results\":[]}"}),
        ),
    ];

    let requests: Vec<Value> = cases
        .iter()
        .enumerate()
        .map(|(i, (_, args))| {
            json!({
                "jsonrpc": "2.0", "id": (i + 1) as u64, "method": "tools/call",
                "params": {"name": "check_batch", "arguments": args}
            })
        })
        .collect();
    let responses = run_mcp_session(&requests);
    assert_eq!(responses.len(), cases.len(), "{responses:?}");
    for (i, (label, _)) in cases.iter().enumerate() {
        let resp = response_by_id(&responses, (i + 1) as u64);
        let result = resp
            .get("result")
            .unwrap_or_else(|| panic!("{label}: {resp}"));
        assert_eq!(
            result["isError"],
            json!(true),
            "{label} must be isError: {result}"
        );
        let text = result["content"][0]["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{label}: missing error text: {result}"));
        assert!(!text.trim().is_empty(), "{label}: empty error text");
        assert!(
            !text.contains("\"schema\"") && !text.contains("\"results\""),
            "{label} must not return a partial report: {text}"
        );
        if *label == "max_files exceeded" {
            assert!(
                text.contains('2') && text.contains('1'),
                "max_files error must mention actual count 2 and limit 1: {text}"
            );
        }
        if *label == "empty directory" {
            assert!(text.contains("没有匹配"), "{label}: {text}");
        }
        if *label == "missing input path" {
            assert!(text.contains("not found"), "{label}: {text}");
        }
    }

    // 错误响应不得带 report 形状（不能被当成成功 JSON 载荷）。
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn check_program_single_file_contract_is_unchanged() {
    let program = fixture("program_synth.ls");
    let model = fixture("synth6-3d.def");
    let rig = fixture("rig_synth_clear.json");
    let obstacle = fixture("obstacle_box_far_synth.json");

    let cli_args = vec![
        "check".to_string(),
        program.clone(),
        "--model".to_string(),
        model.clone(),
        "--robot-mesh".to_string(),
        rig.clone(),
        "--obstacle".to_string(),
        obstacle.clone(),
        "--json".to_string(),
    ];
    let (_code, cli_v, _stdout, err) = cli_json(&cli_args);
    assert!(!err.contains("panicked"), "{err}");

    let mcp_v = payload_of(&mcp_call(
        "check_program",
        json!({
            "path": program,
            "model": model,
            "robot_mesh": rig,
            "obstacle": obstacle
        }),
    ));
    assert_eq!(
        mcp_v, cli_v,
        "check_program must keep single-file CLI parity"
    );
    assert_eq!(mcp_v["calibrated"], json!(false), "{mcp_v}");
    assert!(mcp_v.get("results").is_none(), "{mcp_v}");
}
