//! `rgx mcp` 新只读工具 `scan` 的真 stdio JSON-RPC 集成测试。
//!
//! 判据：
//! 1. `tools/list` 返回 15 个工具（含 `check_program` / `check_batch` / `scan`），`scan` 的
//!    schema/title/只读 annotations 完整，`emit_ls` 仍是唯一非只读例外；
//! 2. 同 fixture/目录下 MCP `tools/call scan` 的载荷与真实 CLI `rgx scan <path> --json`
//!    stdout 解析结果**对象深度相等**（干净单文件、畸形单文件、含 >20 个问题的目录、干净目录）；
//! 3. 输入错误（不存在路径/空串/不支持扩展名/读取失败/缺参数）一律 `isError=true`，
//!    且响应不是可解析的成功报告，不产生半份 JSON；
//! 4. 只读：调用前后 fixture 目录内容与 mtime 不变；CLI 文本模式保持原行为。
//!
//! 测试只用 `env!("CARGO_BIN_EXE_rgx")` 真子进程与临时目录，不联网、不写仓库文件、不连控制器。

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use serde_json::{Value, json};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("rgx-mcp-scan-{}-{}-{tag}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn s(&self) -> String {
        path_s(&self.path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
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

fn error_text(result: &Value) -> String {
    assert_eq!(result["isError"], json!(true), "{result}");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("missing error text: {result}"))
        .to_string();
    assert!(
        serde_json::from_str::<Value>(&text).is_err(),
        "error response must not look like a successful JSON report: {text}"
    );
    text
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

fn assert_no_panic(stderr: &str, ctx: &str) {
    assert!(
        !stderr.contains("panicked at")
            && !stderr.contains("thread 'main' panicked")
            && !stderr.contains("Traceback"),
        "{ctx}: must not panic:\n{stderr}"
    );
}

#[test]
fn tools_list_exposes_scan_with_schema_title_and_readonly_annotations() {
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
    let mut non_readonly = Vec::new();
    for t in tools {
        let name = t["name"].as_str().expect("tool name");
        assert!(names.insert(name.to_string()), "duplicate tool name {name}");
        assert_eq!(t["inputSchema"]["type"], json!("object"), "{t}");
        let ro = t["annotations"]["readOnlyHint"]
            .as_bool()
            .expect("readOnlyHint");
        if !ro {
            non_readonly.push(name.to_string());
        }
    }
    for want in [
        "list_models",
        "fk",
        "ik",
        "parse_ls",
        "sample_program",
        "check_collision",
        "diff_golden",
        "check_program",
        "check_batch",
        "scan",
        "emit_ls",
        "validate_chunk",
        "compat_ls",
        "diff_rg",
        "studio_apply_ops",
    ] {
        assert!(names.contains(want), "missing tool {want}: {names:?}");
    }
    assert_eq!(
        non_readonly,
        vec!["emit_ls".to_string()],
        "emit_ls must stay the only non-readonly tool"
    );

    let find = |name: &str| {
        tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("missing tool {name}"))
    };
    let scan = find("scan");
    assert_eq!(scan["title"], json!("备份保真扫描"));
    assert_eq!(scan["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(scan["annotations"]["destructiveHint"], json!(false));
    assert_eq!(scan["annotations"]["idempotentHint"], json!(true));
    assert_eq!(scan["annotations"]["openWorldHint"], json!(false));
    let description = scan["description"].as_str().expect("description");
    assert!(description.contains("rgx/scan/v0.1"), "{description}");
    assert!(description.contains("rgx scan"), "{description}");
    assert!(description.contains(".ls/.tp/.sv"), "{description}");
    assert!(description.contains("不截断"), "{description}");
    let schema = &scan["inputSchema"];
    let required: Vec<&str> = schema["required"]
        .as_array()
        .expect("required array")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(required, vec!["path"], "{schema}");
    let props = schema["properties"].as_object().expect("properties object");
    assert_eq!(
        props.len(),
        1,
        "scan must not expose extra options: {schema}"
    );
    assert_eq!(props["path"]["type"], json!("string"), "{schema}");
}

#[test]
fn single_file_scan_matches_cli_json_for_clean_and_malformed() {
    let clean = fixture_path("program_synth.ls");
    let clean_s = path_s(&clean);
    let before = snapshot_tree(clean.parent().expect("fixtures dir"));

    let (code, cli_v, _stdout, stderr) =
        cli_json(&["scan".to_string(), clean_s.clone(), "--json".to_string()]);
    assert_no_panic(&stderr, "cli scan clean");
    assert_eq!(code, 0, "clean ls must be rc0: {stderr}");
    assert_eq!(cli_v["schema"], json!("rgx/scan/v0.1"), "{cli_v}");
    assert_eq!(cli_v["mode"], json!("file"), "{cli_v}");
    assert_eq!(cli_v["kind"], json!("ls"), "{cli_v}");
    assert_eq!(cli_v["verdict"], json!("PASS"), "{cli_v}");
    assert_eq!(cli_v["exit_code"], json!(0), "{cli_v}");
    assert_eq!(cli_v["ok"], json!(true), "{cli_v}");
    assert_eq!(cli_v["issues"].as_array().map(Vec::len), Some(0), "{cli_v}");
    assert_eq!(cli_v["path"], json!(clean_s), "{cli_v}");
    assert_eq!(cli_v["file"], json!(clean_s), "{cli_v}");

    let mcp_v = payload_of(&mcp_call("scan", json!({"path": clean_s})));
    assert_eq!(
        mcp_v, cli_v,
        "MCP scan must equal CLI `rgx scan --json` field-for-field (clean ls)"
    );

    // 文本模式仍保持既有中文输出。
    let (tcode, tout, terr) = cli(&["scan".to_string(), clean_s.clone()]);
    assert_no_panic(&terr, "cli scan clean text");
    assert_eq!(tcode, 0, "{terr}");
    assert!(tout.contains("结果：✓ 通过"), "{tout}");
    assert!(!tout.contains("\"schema\""), "{tout}");

    let bad = fixture_path("malformed/03_ls_garbage_text.ls");
    let bad_s = path_s(&bad);
    let (bcode, bcli_v, _bout, berr) =
        cli_json(&["scan".to_string(), bad_s.clone(), "--json".to_string()]);
    assert_no_panic(&berr, "cli scan malformed");
    assert_eq!(bcode, 1, "malformed ls must be rc1: {berr}");
    assert_eq!(bcli_v["schema"], json!("rgx/scan/v0.1"), "{bcli_v}");
    assert_eq!(bcli_v["mode"], json!("file"), "{bcli_v}");
    assert_eq!(bcli_v["kind"], json!("ls"), "{bcli_v}");
    assert_eq!(bcli_v["verdict"], json!("FAIL"), "{bcli_v}");
    assert_eq!(bcli_v["exit_code"], json!(1), "{bcli_v}");
    assert_eq!(bcli_v["ok"], json!(false), "{bcli_v}");
    assert!(
        bcli_v["issues"].as_array().is_some_and(|a| !a.is_empty()),
        "{bcli_v}"
    );

    let mbres = mcp_call("scan", json!({"path": bad_s}));
    assert_eq!(
        mbres["isError"],
        json!(false),
        "scan FAIL verdict is a report, not a tool error: {mbres}"
    );
    let mcp_bad_v = payload_of(&mbres);
    assert_eq!(
        mcp_bad_v, bcli_v,
        "MCP scan must equal CLI `rgx scan --json` field-for-field (malformed ls)"
    );

    let after = snapshot_tree(clean.parent().expect("fixtures dir"));
    assert_eq!(
        before, after,
        "scan calls must not modify fixture files/mtimes"
    );
}

#[test]
fn dir_scan_matches_cli_json_lists_all_issues_and_clean_dir_is_pass() {
    let dir = TempDir::new("mixed");
    std::fs::copy(
        fixture_path("program_synth.ls"),
        dir.path().join("clean.ls"),
    )
    .expect("copy clean ls");
    std::fs::copy(
        fixture_path("malformed/12_tp_blank.tp"),
        dir.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let bad_count = 26usize;
    for i in 0..bad_count {
        std::fs::copy(
            fixture_path("malformed/21_sv_compressed_truncated.sv"),
            dir.path().join(format!("bad_{i:02}.sv")),
        )
        .expect("copy bad sv");
    }
    let nested = dir.path().join("nested");
    std::fs::create_dir_all(&nested).expect("nested dir");
    std::fs::copy(
        fixture_path("malformed/11_tp_bad_magic.tp"),
        nested.join("bad_magic.tp"),
    )
    .expect("copy nested bad tp");

    let before = snapshot_tree(dir.path());
    let dir_s = dir.s();

    let (code, cli_v, _stdout, stderr) =
        cli_json(&["scan".to_string(), dir_s.clone(), "--json".to_string()]);
    assert_no_panic(&stderr, "cli scan mixed dir");
    assert_eq!(code, 1, "mixed dir must be rc1: {stderr}");
    assert_eq!(cli_v["schema"], json!("rgx/scan/v0.1"), "{cli_v}");
    assert_eq!(cli_v["path"], json!(dir_s), "{cli_v}");
    assert_eq!(cli_v["mode"], json!("dir"), "{cli_v}");
    assert_eq!(cli_v["verdict"], json!("FAIL"), "{cli_v}");
    assert_eq!(cli_v["exit_code"], json!(1), "{cli_v}");
    assert_eq!(cli_v["ok"], json!(false), "{cli_v}");

    let cli_issues = cli_v["issues"].as_array().expect("issues array");
    assert!(
        cli_issues.len() > 20,
        "fixture must produce >20 issues to prove no cap: len={}",
        cli_issues.len()
    );
    assert_eq!(
        cli_v["summary"]["issues_count"].as_u64(),
        Some(cli_issues.len() as u64),
        "{cli_v}"
    );

    let mcp_v = payload_of(&mcp_call("scan", json!({"path": dir_s})));
    assert_eq!(
        mcp_v, cli_v,
        "MCP dir scan must equal CLI `rgx scan --json` field-for-field (all issues)"
    );
    let mcp_issues = mcp_v["issues"].as_array().expect("issues array");
    assert!(
        mcp_issues.len() > 20,
        "MCP scan must not truncate issues to 20: len={}",
        mcp_issues.len()
    );
    assert_eq!(
        mcp_v["summary"]["issues_count"].as_u64(),
        Some(mcp_issues.len() as u64),
        "{mcp_v}"
    );
    let joined = mcp_issues
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    for i in 0..bad_count {
        let needle = format!("bad_{i:02}.sv");
        assert!(joined.contains(&needle), "missing issue for {needle}");
    }
    assert!(joined.contains("bad_magic.tp"), "{joined}");

    let after = snapshot_tree(dir.path());
    assert_eq!(before, after, "dir scan must not modify files/mtimes");

    // 干净目录：PASS / exit_code 0 / ok true，MCP 与 CLI 深度相等。
    let clean_dir = TempDir::new("clean");
    std::fs::copy(
        fixture_path("program_synth.ls"),
        clean_dir.path().join("clean.ls"),
    )
    .expect("copy clean ls");
    std::fs::copy(
        fixture_path("malformed/12_tp_blank.tp"),
        clean_dir.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let clean_s = clean_dir.s();
    let (ccode, ccli_v, _cout, cerr) =
        cli_json(&["scan".to_string(), clean_s.clone(), "--json".to_string()]);
    assert_no_panic(&cerr, "cli scan clean dir");
    assert_eq!(ccode, 0, "{cerr}");
    assert_eq!(ccli_v["mode"], json!("dir"), "{ccli_v}");
    assert_eq!(ccli_v["verdict"], json!("PASS"), "{ccli_v}");
    assert_eq!(ccli_v["exit_code"], json!(0), "{ccli_v}");
    assert_eq!(ccli_v["ok"], json!(true), "{ccli_v}");
    assert_eq!(
        ccli_v["issues"].as_array().map(Vec::len),
        Some(0),
        "{ccli_v}"
    );

    let clean_before = snapshot_tree(clean_dir.path());
    let mcp_clean = payload_of(&mcp_call("scan", json!({"path": clean_s})));
    assert_eq!(
        mcp_clean, ccli_v,
        "MCP clean dir scan must equal CLI --json field-for-field"
    );
    let clean_after = snapshot_tree(clean_dir.path());
    assert_eq!(
        clean_before, clean_after,
        "clean dir scan must not modify files/mtimes"
    );
}

#[test]
fn input_errors_are_is_error_without_partial_report() {
    let missing = std::env::temp_dir().join(format!(
        "rgx-mcp-scan-missing-{}-no-such-path",
        std::process::id()
    ));
    let missing_s = path_s(&missing);
    let res = mcp_call("scan", json!({"path": missing_s}));
    let text = error_text(&res);
    assert!(
        text.contains("cannot read") || text.contains("missing"),
        "missing path error should be readable: {text}"
    );

    let dir = TempDir::new("errors");
    let txt = dir.path().join("note.txt");
    std::fs::write(&txt, "hello").expect("write txt");
    let res = mcp_call("scan", json!({"path": path_s(&txt)}));
    let text = error_text(&res);
    assert!(text.contains("不支持的文件类型"), "{text}");
    assert!(text.contains(".txt"), "{text}");

    // 空字符串路径（CLI 同口径：metadata 失败 → 输入错误）。
    let res = mcp_call("scan", json!({"path": ""}));
    let text = error_text(&res);
    assert!(text.contains("rgx scan"), "{text}");

    // 缺参数 / 类型错也必须是 isError，不能把空路径当目录扫描。
    let res = mcp_call("scan", json!({}));
    let text = error_text(&res);
    assert!(text.contains("path"), "{text}");
    let res = mcp_call("scan", json!({"path": 123}));
    let text = error_text(&res);
    assert!(text.contains("path"), "{text}");

    // 读取失败：不可读文件（非 root 时权限 000 真触发 read 失败；root 下退化为
    // symlink 环保证 metadata 失败也走 isError）。
    let unreadable = dir.path().join("secret.ls");
    std::fs::copy(fixture_path("program_synth.ls"), &unreadable).expect("copy");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&unreadable)
            .expect("metadata")
            .permissions();
        perms.set_mode(0o000);
        std::fs::set_permissions(&unreadable, perms).expect("chmod 000");
        let read_failed = std::fs::read(&unreadable).is_err();
        if read_failed {
            let res = mcp_call("scan", json!({"path": path_s(&unreadable)}));
            let text = error_text(&res);
            assert!(
                text.contains("cannot read") || text.contains("rgx scan"),
                "{text}"
            );
            let (code, out, err) = cli(&[
                "scan".to_string(),
                path_s(&unreadable),
                "--json".to_string(),
            ]);
            assert_no_panic(&err, "cli scan unreadable");
            assert_eq!(code, 2, "unreadable file --json must be rc2: {err}");
            assert!(out.is_empty(), "rc2 must not write stdout: {out}");
        }
        // 恢复权限以便 Drop 清理。
        let mut perms = std::fs::metadata(&unreadable)
            .expect("metadata")
            .permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&unreadable, perms).expect("restore perms");
        let loop_link = dir.path().join("loop.ls");
        std::os::unix::fs::symlink(&loop_link, &loop_link).expect("symlink loop");
        let res = mcp_call("scan", json!({"path": path_s(&loop_link)}));
        let text = error_text(&res);
        assert!(text.contains("cannot read"), "{text}");
        let _ = std::fs::remove_file(&loop_link);
    }
}
