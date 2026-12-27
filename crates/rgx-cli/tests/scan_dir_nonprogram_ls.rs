//! 目录扫描非程序 `.ls` 口径回归（2026-12-27 C3）。
//!
//! 判据：
//! 1. 仅含垃圾/日志类非程序 `.ls` 的目录（0 个可解析程序）：
//!    `rgx scan` 文本 / `--json` / MCP `scan` 均判 FAIL，rc≠0（MCP 载荷 verdict=FAIL/
//!    exit_code=1，与单文件坏 `.ls` 同口径），`notes` 点名每个被跳过的 `.ls` 路径，
//!    `issues` 说明“目录中无可解析 .ls 程序（共 N 个…）”；
//! 2. 混合目录（good.ls + 垃圾 bad.ls）：`scan` 仍 PASS 但 `notes` 点名 bad.ls，
//!    `fmt roundtrip` rc0 且输出 note 点名 bad.ls；
//! 3. 全 skipped 的 `fmt roundtrip`：rc≠0 且输出原因与 skipped 路径 note；
//! 4. 负控/正控：坏 `.tp`/`.sv` 目录仍 FAIL；干净目录（程序 + blank .tp）仍 PASS。
//!
//! 只用真实二进制子进程 + 临时目录，不写仓库、不连控制器。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

const GARBAGE_LS: &str = "alarm log, not an LS program (no /PROG header)\n";
const NON_PROGRAM_NOTE: &str = "skipped non-program .ls:";
const ZERO_PROGRAM_REASON: &str = "目录中无可解析 .ls 程序";

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("rgx-nonprog-ls-{}-{}-{tag}", std::process::id(), n));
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

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn cli(args: &[String]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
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

fn mcp_scan(path: &str) -> Value {
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "scan", "arguments": {"path": path}}
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush request");
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait rgx mcp");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("thread 'main' panicked"),
        "rgx mcp panicked:\n{stderr}"
    );
    assert_eq!(out.status.code(), Some(0), "rgx mcp rc: {stderr}");
    let stdout = String::from_utf8(out.stdout).expect("stdout utf8");
    let resp: Value = serde_json::from_str(stdout.trim()).expect("single JSON response");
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

fn notes_joined(v: &Value) -> String {
    v["notes"]
        .as_array()
        .expect("notes array")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

fn issues_joined(v: &Value) -> String {
    v["issues"]
        .as_array()
        .expect("issues array")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_no_panic(stderr: &str, ctx: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("thread 'main' panicked"),
        "{ctx}: must not panic:\n{stderr}"
    );
}

#[test]
fn dir_with_only_non_program_ls_fails_cli_text_json_and_mcp_with_path_notes() {
    let dir = TempDir::new("only-garbage");
    let bad_a = dir.path().join("bad.ls");
    let nested = dir.path().join("nested");
    std::fs::create_dir_all(&nested).expect("mkdir nested");
    let bad_b = nested.join("alarm.log.ls");
    std::fs::write(&bad_a, GARBAGE_LS).expect("write bad.ls");
    std::fs::write(&bad_b, GARBAGE_LS).expect("write alarm.log.ls");
    let dir_s = dir.s();

    // CLI --json：必须 FAIL/rc1，notes 点名两个 skipped 路径，issues 说清零程序原因。
    let (code, v, stdout, stderr) =
        cli_json(&["scan".to_string(), dir_s.clone(), "--json".to_string()]);
    assert_no_panic(&stderr, "scan only garbage --json");
    assert_eq!(
        code, 1,
        "仅非程序 .ls 的目录不得假 PASS：stdout={stdout}\nstderr={stderr}"
    );
    assert!(
        stderr.trim().is_empty(),
        "JSON 报告 stderr 应为空：{stderr}"
    );
    assert_eq!(v["schema"], json!("rgx/scan/v0.1"), "{v}");
    assert_eq!(v["mode"], json!("dir"), "{v}");
    assert_eq!(v["verdict"], json!("FAIL"), "{v}");
    assert_eq!(v["exit_code"], json!(1), "{v}");
    assert_eq!(v["ok"], json!(false), "{v}");
    assert_eq!(v["summary"]["ls_files"], json!(2), "{v}");
    assert_eq!(v["summary"]["ls_programs"], json!(0), "{v}");
    assert_eq!(v["summary"]["ls_skipped_non_program"], json!(2), "{v}");

    let notes = v["notes"].as_array().expect("notes array");
    assert!(
        notes.len() >= 2,
        "每个 skipped .ls 都必须有独立 note：{notes:?}"
    );
    let notes_text = notes_joined(&v);
    assert!(
        notes_text.contains(NON_PROGRAM_NOTE),
        "notes 应含非程序跳过说明：{notes:?}"
    );
    assert!(
        notes_text.contains(&path_s(&bad_a)),
        "notes 应点名 bad.ls 完整路径：{notes:?}"
    );
    assert!(
        notes_text.contains(&path_s(&bad_b)),
        "notes 应点名 nested/alarm.log.ls 完整路径：{notes:?}"
    );

    let issues = v["issues"].as_array().expect("issues array");
    assert_eq!(
        v["summary"]["issues_count"].as_u64(),
        Some(issues.len() as u64),
        "{v}"
    );
    let issues_text = issues_joined(&v);
    assert!(
        issues_text.contains(ZERO_PROGRAM_REASON)
            && issues_text.contains("共 2 个非程序 .ls 被跳过"),
        "issues 应说明零可解析 .ls 程序及跳过数量：{issues_text}"
    );

    // CLI 文本：同一 DirReport 判定 => FAIL/rc1，打印 notes 与原因，不得显示全部通过。
    let (tcode, tout, terr) = cli(&["scan".to_string(), dir_s.clone()]);
    assert_no_panic(&terr, "scan only garbage text");
    assert_eq!(tcode, 1, "文本模式必须 FAIL rc1：\n{tout}\n{terr}");
    assert!(
        !tout.contains("结果：✓ 全部通过"),
        "不得输出全部通过：\n{tout}"
    );
    assert!(tout.contains("结果：✗"), "文本模式应有失败结论：\n{tout}");
    assert!(
        tout.contains("note:") && tout.contains(NON_PROGRAM_NOTE),
        "文本模式必须打印 skipped note：\n{tout}"
    );
    assert!(
        tout.contains(&path_s(&bad_a)) && tout.contains(&path_s(&bad_b)),
        "文本模式 notes 必须点名所有 skipped 路径：\n{tout}"
    );
    assert!(
        tout.contains(ZERO_PROGRAM_REASON) && tout.contains("共 2 个非程序 .ls 被跳过"),
        "文本模式必须说明零程序原因：\n{tout}"
    );

    // MCP scan：与 CLI --json 逐字段一致；FAIL 是一个报告（isError=false），但不得是 PASS。
    let mres = mcp_scan(&dir_s);
    assert_eq!(
        mres["isError"],
        json!(false),
        "scan FAIL verdict 是报告而非工具错误（与单文件坏 .ls 同口径）：{mres}"
    );
    let mcp_v = payload_of(&mres);
    assert_eq!(
        mcp_v, v,
        "MCP scan 必须与 CLI --json 逐字段一致（仅非程序 .ls 目录）"
    );
    assert_eq!(mcp_v["verdict"], json!("FAIL"), "{mcp_v}");
    assert_eq!(mcp_v["exit_code"], json!(1), "{mcp_v}");
    assert_eq!(mcp_v["ok"], json!(false), "{mcp_v}");
    assert!(
        notes_joined(&mcp_v).contains(&path_s(&bad_a))
            && notes_joined(&mcp_v).contains(&path_s(&bad_b)),
        "MCP notes 必须点名所有 skipped 路径：{mcp_v}"
    );
    assert!(
        issues_joined(&mcp_v).contains(ZERO_PROGRAM_REASON),
        "MCP issues 必须说明零程序原因：{mcp_v}"
    );
}

#[test]
fn mixed_good_and_non_program_ls_passes_with_path_notes_and_roundtrip_note() {
    let dir = TempDir::new("mixed");
    let good = dir.path().join("good.ls");
    let bad = dir.path().join("bad.ls");
    std::fs::copy(fixture("program_synth.ls"), &good).expect("copy good.ls");
    std::fs::write(&bad, GARBAGE_LS).expect("write bad.ls");
    std::fs::copy(
        fixture("malformed/12_tp_blank.tp"),
        dir.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let dir_s = dir.s();

    let (code, v, stdout, stderr) =
        cli_json(&["scan".to_string(), dir_s.clone(), "--json".to_string()]);
    assert_no_panic(&stderr, "scan mixed --json");
    assert_eq!(
        code, 0,
        "混合目录仍 PASS rc0：stdout={stdout}\nstderr={stderr}"
    );
    assert_eq!(v["verdict"], json!("PASS"), "{v}");
    assert_eq!(v["exit_code"], json!(0), "{v}");
    assert_eq!(v["ok"], json!(true), "{v}");
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["summary"]["ls_files"], json!(2), "{v}");
    assert_eq!(v["summary"]["ls_programs"], json!(1), "{v}");
    assert_eq!(v["summary"]["ls_skipped_non_program"], json!(1), "{v}");
    assert_eq!(v["summary"]["tp_files"], json!(1), "{v}");
    assert_eq!(v["summary"]["tp_blank"], json!(1), "{v}");
    assert!(
        notes_joined(&v).contains(NON_PROGRAM_NOTE) && notes_joined(&v).contains(&path_s(&bad)),
        "混合目录 PASS 但 notes 必须点名 bad.ls，不得静默：{v}"
    );

    let (tcode, tout, terr) = cli(&["scan".to_string(), dir_s.clone()]);
    assert_no_panic(&terr, "scan mixed text");
    assert_eq!(tcode, 0, "文本模式混合目录仍 rc0：\n{tout}\n{terr}");
    assert!(tout.contains("结果：✓ 全部通过"), "{tout}");
    assert!(
        tout.contains("note:") && tout.contains(NON_PROGRAM_NOTE) && tout.contains(&path_s(&bad)),
        "文本模式必须打印 skipped 路径 note：\n{tout}"
    );

    let mres = mcp_scan(&dir_s);
    assert_eq!(mres["isError"], json!(false), "{mres}");
    let mcp_v = payload_of(&mres);
    assert_eq!(
        mcp_v, v,
        "MCP scan 必须与 CLI --json 逐字段一致（混合目录）"
    );

    // fmt roundtrip：混合目录仍 rc0，但必须输出 note 点名 skipped 路径。
    let (fcode, fout, ferr) = cli(&["fmt".to_string(), "roundtrip".to_string(), dir_s.clone()]);
    assert_no_panic(&ferr, "fmt roundtrip mixed");
    assert_eq!(fcode, 0, "混合目录 fmt roundtrip 仍 rc0：\n{fout}\n{ferr}");
    assert!(fout.contains("ROUNDTRIP OK"), "{fout}");
    assert!(
        fout.contains("files=2 programs=1 skipped(non-program)=1"),
        "summary 计数应保持：\n{fout}"
    );
    assert!(
        fout.contains("note:") && fout.contains(NON_PROGRAM_NOTE) && fout.contains(&path_s(&bad)),
        "fmt roundtrip 必须输出 skipped 路径 note，不得静默掩盖：\n{fout}"
    );
}

#[test]
fn all_skipped_roundtrip_fails_with_explicit_reason_and_path_note() {
    let dir = TempDir::new("roundtrip-garbage");
    let bad = dir.path().join("bad.ls");
    std::fs::write(&bad, GARBAGE_LS).expect("write bad.ls");
    let dir_s = dir.s();

    let (code, out, err) = cli(&["fmt".to_string(), "roundtrip".to_string(), dir_s.clone()]);
    assert_no_panic(&err, "fmt roundtrip only garbage");
    assert_eq!(
        code, 1,
        "全 skipped 目录 fmt roundtrip 必须 rc1：\n{out}\n{err}"
    );
    assert!(
        !out.contains("ROUNDTRIP OK"),
        "失败时不得输出 ROUNDTRIP OK：\n{out}"
    );
    assert!(
        out.contains("files=1 programs=0 skipped(non-program)=1"),
        "计数应保持：\n{out}"
    );
    assert!(
        out.contains("note:") && out.contains(NON_PROGRAM_NOTE) && out.contains(&path_s(&bad)),
        "必须输出 skipped 路径 note：\n{out}"
    );
    assert!(
        out.contains("FAIL")
            && out.contains("无可解析 .ls 程序")
            && out.contains("共 1 个非程序 .ls 被跳过"),
        "零程序且全 skipped 必须输出明确原因：\n{out}"
    );

    // 单文件坏 .ls 的 fmt roundtrip 同样 rc1 + note + 原因。
    let bad_s = path_s(&bad);
    let (scode, sout, serr) = cli(&["fmt".to_string(), "roundtrip".to_string(), bad_s]);
    assert_no_panic(&serr, "fmt roundtrip single garbage");
    assert_eq!(scode, 1, "单文件坏 .ls fmt roundtrip rc1：\n{sout}\n{serr}");
    assert!(!sout.contains("ROUNDTRIP OK"), "{sout}");
    assert!(
        sout.contains(NON_PROGRAM_NOTE) && sout.contains(&path_s(&bad)),
        "单文件坏 .ls 也应有 note：\n{sout}"
    );
    assert!(
        sout.contains("无可解析 .ls 程序"),
        "单文件坏 .ls 应说明原因：\n{sout}"
    );
}

#[test]
fn bad_tp_and_sv_dirs_still_fail_and_clean_dir_positive_control_unchanged() {
    // 坏 .tp 目录仍 FAIL（既有口径回归）。
    let bad_tp = TempDir::new("bad-tp");
    let tp = bad_tp.path().join("bad_magic.tp");
    std::fs::copy(fixture("malformed/11_tp_bad_magic.tp"), &tp).expect("copy bad tp");
    let (code, v, _, stderr) = cli_json(&["scan".to_string(), bad_tp.s(), "--json".to_string()]);
    assert_no_panic(&stderr, "scan bad tp dir");
    assert_eq!(code, 1, "坏 .tp 目录仍 FAIL rc1：{v}");
    assert_eq!(v["verdict"], json!("FAIL"), "{v}");
    assert_eq!(v["ok"], json!(false), "{v}");
    assert!(issues_joined(&v).contains("bad_magic.tp"), "{v}");

    // 坏 .sv 目录仍 FAIL（既有口径回归）。
    let bad_sv = TempDir::new("bad-sv");
    let sv = bad_sv.path().join("bad.sv");
    std::fs::copy(fixture("malformed/21_sv_compressed_truncated.sv"), &sv).expect("copy bad sv");
    let (code, v, _, stderr) = cli_json(&["scan".to_string(), bad_sv.s(), "--json".to_string()]);
    assert_no_panic(&stderr, "scan bad sv dir");
    assert_eq!(code, 1, "坏 .sv 目录仍 FAIL rc1：{v}");
    assert_eq!(v["verdict"], json!("FAIL"), "{v}");
    assert_eq!(v["ok"], json!(false), "{v}");
    assert!(issues_joined(&v).contains("bad.sv"), "{v}");

    // 干净目录（程序 + blank .tp）正控不变：PASS/rc0，summary 字段完整，notes 无 skipped note。
    let clean = TempDir::new("clean");
    std::fs::copy(fixture("program_synth.ls"), clean.path().join("clean.ls"))
        .expect("copy clean ls");
    std::fs::copy(
        fixture("malformed/12_tp_blank.tp"),
        clean.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let clean_s = clean.s();
    let (code, v, _, stderr) =
        cli_json(&["scan".to_string(), clean_s.clone(), "--json".to_string()]);
    assert_no_panic(&stderr, "scan clean dir");
    assert_eq!(code, 0, "干净目录必须仍 PASS rc0：{v}");
    assert_eq!(v["verdict"], json!("PASS"), "{v}");
    assert_eq!(v["exit_code"], json!(0), "{v}");
    assert_eq!(v["ok"], json!(true), "{v}");
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["notes"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["summary"]["ls_files"], json!(1), "{v}");
    assert_eq!(v["summary"]["ls_programs"], json!(1), "{v}");
    assert_eq!(v["summary"]["ls_skipped_non_program"], json!(0), "{v}");
    assert_eq!(v["summary"]["tp_files"], json!(1), "{v}");
    assert_eq!(v["summary"]["tp_blank"], json!(1), "{v}");
    assert_eq!(v["summary"]["sv_files"], json!(0), "{v}");
    assert_eq!(v["summary"]["issues_count"], json!(0), "{v}");

    let (fcode, fout, ferr) = cli(&["fmt".to_string(), "roundtrip".to_string(), clean_s.clone()]);
    assert_no_panic(&ferr, "fmt roundtrip clean");
    assert_eq!(fcode, 0, "干净目录 fmt roundtrip 仍 rc0：\n{fout}\n{ferr}");
    assert!(fout.contains("ROUNDTRIP OK"), "{fout}");
    assert!(
        fout.contains("files=1 programs=1 skipped(non-program)=0"),
        "{fout}"
    );
    assert!(
        !fout.contains(NON_PROGRAM_NOTE),
        "干净目录不应有 skipped note：\n{fout}"
    );

    let mcp_v = payload_of(&mcp_scan(&clean_s));
    assert_eq!(mcp_v, v, "干净目录 MCP 与 CLI --json 逐字段一致");
}
