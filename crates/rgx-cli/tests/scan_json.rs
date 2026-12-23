//! `rgx scan <file|dir> --json` 真子进程回归：schema、全量 issues、确定性排序、
//! 退出码/文本模式保持与输入错误无 stdout 反假绿。
//!
//! 全部通过 `env!("CARGO_BIN_EXE_rgx")` 拉起真实二进制，不 mock 内部函数；
//! 临时夹具放系统临时目录、唯一命名、Drop 清理，不写仓库。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "rgx-scan-json-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("建临时目录");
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

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx 子进程必须能启动");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn assert_no_panic(stderr: &str, ctx: &str) {
    assert!(
        !stderr.contains("panicked at")
            && !stderr.contains("thread 'main' panicked")
            && !stderr.contains("Traceback"),
        "{ctx}: 不应 panic/Traceback:\n{stderr}"
    );
}

fn parse_json(stdout: &str, stderr: &str, ctx: &str) -> Value {
    serde_json::from_str(stdout).unwrap_or_else(|e| {
        panic!("{ctx}: stdout 必须是单个完整 JSON：{e}\nstdout={stdout}\nstderr={stderr}")
    })
}

#[test]
fn single_clean_ls_json_matches_text_summary() {
    let ls = fixture("program_synth.ls");
    let ls_s = path_s(&ls);

    let (code, out, err) = run(&["scan", &ls_s, "--json"]);
    assert_no_panic(&err, "scan clean ls --json");
    assert_eq!(code, 0, "干净 .ls 必须 rc0：stdout={out}\nstderr={err}");
    assert!(err.trim().is_empty(), "成功时 stderr 应为空：{err}");
    let v = parse_json(&out, &err, "clean ls");
    assert_eq!(v["schema"], "rgx/scan/v0.1", "{v}");
    assert_eq!(v["path"], ls_s.as_str(), "{v}");
    assert_eq!(v["mode"], "file", "{v}");
    assert_eq!(v["file"], ls_s.as_str(), "{v}");
    assert_eq!(v["kind"], "ls", "{v}");
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["exit_code"], 0, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(0), "{v}");

    let summary = &v["summary"];
    let statements = summary["statements"].as_u64().expect("statements 数值");
    let motions = summary["motions"].as_u64().expect("motions 数值");
    let positions = summary["positions"].as_u64().expect("positions 数值");
    assert!(statements > 0, "语句数应 >0：{v}");
    assert!(motions > 0, "运动数应 >0：{v}");
    assert!(positions > 0, "位置数应 >0：{v}");
    assert_eq!(summary["pos_blocks_seen"].as_u64(), Some(positions), "{v}");
    assert_eq!(summary["roundtrip_ok"], true, "{v}");

    // 文本模式回归：同一文件的计数口径与 JSON 同值，且保持人读中文结论而非 JSON。
    let (tcode, tout, terr) = run(&["scan", &ls_s]);
    assert_no_panic(&terr, "scan clean ls text");
    assert_eq!(tcode, 0, "文本模式干净 .ls 仍 rc0：{terr}");
    assert!(tout.contains("检查："), "文本模式缺 检查：\n{tout}");
    assert!(tout.contains("结果：✓ 通过"), "文本模式结论变味：\n{tout}");
    assert!(
        tout.contains(&format!(
            "语句 {} / 运动 {} / 位置 {}",
            statements, motions, positions
        )),
        "JSON summary 与文本计数不一致：\n{tout}\n{v}"
    );
    assert!(
        !tout.contains('{') && !tout.contains("\"schema\""),
        "文本模式不应混入 JSON：\n{tout}"
    );
}

#[test]
fn single_malformed_ls_keeps_rc1_and_reports_structured_failure() {
    let bad = fixture("malformed/03_ls_garbage_text.ls");
    let bad_s = path_s(&bad);

    let (tcode, tout, terr) = run(&["scan", &bad_s]);
    assert_no_panic(&terr, "scan malformed ls text");
    assert_eq!(tcode, 1, "既有文本基线：畸形 .ls 单文件 rc1：\n{tout}");
    assert!(
        tout.contains("不是可解析的 .ls 程序"),
        "文本模式应保留解析失败说明：\n{tout}"
    );

    let (code, out, err) = run(&["scan", &bad_s, "--json"]);
    assert_no_panic(&err, "scan malformed ls --json");
    assert_eq!(
        code, 1,
        "JSON 模式不得吞错变 rc0：stdout={out}\nstderr={err}"
    );
    let v = parse_json(&out, &err, "malformed ls");
    assert_eq!(v["schema"], "rgx/scan/v0.1", "{v}");
    assert_eq!(v["mode"], "file", "{v}");
    assert_eq!(v["kind"], "ls", "{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    assert_eq!(v["ok"], false, "{v}");
    let issues = v["issues"].as_array().expect("issues 数组");
    assert!(!issues.is_empty(), "畸形程序必须有结构化 issues：{v}");
    assert!(
        issues.iter().any(|i| i
            .as_str()
            .is_some_and(|s| s.contains("不是可解析的 .ls 程序"))),
        "issues 应保留失败原因：{v}"
    );
    assert_eq!(v["summary"]["roundtrip_ok"], false, "{v}");
}

#[test]
fn dir_json_lists_all_issues_without_20_cap_and_text_still_caps() {
    let dir = TempDir::new("many-bad");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    std::fs::copy(
        fixture("malformed/12_tp_blank.tp"),
        dir.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let bad_count = 26usize;
    for i in 0..bad_count {
        let dst = dir.path().join(format!("bad_{i:02}.sv"));
        std::fs::copy(fixture("malformed/21_sv_compressed_truncated.sv"), &dst)
            .expect("copy bad sv");
    }
    let dir_s = dir.s();

    let (code, out, err) = run(&["scan", &dir_s, "--json"]);
    assert_no_panic(&err, "scan bad dir --json");
    assert_eq!(code, 1, "有坏项目录必须 rc1：stdout={out}\nstderr={err}");
    assert!(err.trim().is_empty(), "正常 JSON 报告 stderr 应为空：{err}");
    let v = parse_json(&out, &err, "bad dir");
    assert_eq!(v["schema"], "rgx/scan/v0.1", "{v}");
    assert_eq!(v["path"], dir_s.as_str(), "{v}");
    assert_eq!(v["mode"], "dir", "{v}");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["exit_code"], 1, "{v}");
    assert_eq!(v["ok"], false, "{v}");

    let issues = v["issues"].as_array().expect("issues 数组");
    assert!(
        issues.len() >= bad_count,
        "JSON 必须全量列出 {bad_count} 个坏项，不得复制文本 take(20)：len={}",
        issues.len()
    );
    assert_eq!(
        v["summary"]["issues_count"].as_u64(),
        Some(issues.len() as u64),
        "summary.issues_count 必须等于 issues.len()：{v}"
    );
    let joined = issues
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    for i in 0..bad_count {
        let needle = format!("bad_{i:02}.sv");
        assert!(
            joined.contains(&needle),
            "全量 issues 漏项 {needle}：\n{joined}"
        );
    }

    let summary = &v["summary"];
    assert_eq!(summary["ls_files"], 1, "{v}");
    assert_eq!(summary["ls_programs"], 1, "{v}");
    assert_eq!(summary["tp_files"], 1, "{v}");
    assert_eq!(summary["tp_blank"], 1, "{v}");
    assert_eq!(summary["sv_files"], bad_count, "{v}");
    assert_eq!(summary["ls_tp_pairs"], 0, "{v}");
    assert!(summary["motions"].as_u64().is_some_and(|n| n > 0), "{v}");
    assert!(summary["positions"].as_u64().is_some_and(|n| n > 0), "{v}");

    // 确定性 + 参数顺序可互换：重复执行/`--json` 前置输出逐字节一致。
    let (code2, out2, _) = run(&["scan", "--json", &dir_s]);
    assert_eq!(code2, 1, "--json 前置也必须 rc1");
    assert_eq!(out, out2, "--json 与路径顺序互换结果必须一致");

    // 文本模式仍保留前 20 条 + 省略提示，且不清空中文结论。
    let (tcode, tout, terr) = run(&["scan", &dir_s]);
    assert_no_panic(&terr, "scan bad dir text");
    assert_eq!(tcode, 1, "文本模式坏目录仍 rc1：{terr}");
    assert!(
        tout.contains("同名 .ls/.tp 对"),
        "文本模式缺同名对统计：\n{tout}"
    );
    assert!(
        tout.contains(&format!("结果：✗ 发现 {} 处问题", issues.len())),
        "文本模式结论总数应与 JSON issues 数一致：\n{tout}"
    );
    assert!(
        tout.contains(&format!(
            "……（其余 {} 处省略）",
            issues.len().saturating_sub(20)
        )),
        "文本模式应保留 20 条截断省略提示：\n{tout}"
    );
    assert_eq!(
        tout.matches("bad_").count(),
        20,
        "文本模式只应逐项打印前 20 个坏项：\n{tout}"
    );
    assert!(!tout.contains('{'), "文本模式坏目录不应混入 JSON：\n{tout}");
}

#[test]
fn clean_dir_json_is_pass_and_option_order_is_deterministic() {
    let dir = TempDir::new("clean");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    std::fs::copy(
        fixture("malformed/12_tp_blank.tp"),
        dir.path().join("blank.tp"),
    )
    .expect("copy blank tp");
    let dir_s = dir.s();

    let (code, out, err) = run(&["scan", &dir_s, "--json"]);
    assert_no_panic(&err, "scan clean dir --json");
    assert_eq!(code, 0, "干净目录必须 rc0：stdout={out}\nstderr={err}");
    assert!(err.trim().is_empty(), "干净目录 stderr 应为空：{err}");
    let v = parse_json(&out, &err, "clean dir");
    assert_eq!(v["schema"], "rgx/scan/v0.1", "{v}");
    assert_eq!(v["path"], dir_s.as_str(), "{v}");
    assert_eq!(v["mode"], "dir", "{v}");
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["exit_code"], 0, "{v}");
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["summary"]["issues_count"], 0, "{v}");
    assert_eq!(v["summary"]["ls_files"], 1, "{v}");
    assert_eq!(v["summary"]["ls_programs"], 1, "{v}");
    assert_eq!(v["summary"]["ls_skipped_non_program"], 0, "{v}");
    assert_eq!(v["summary"]["tp_files"], 1, "{v}");
    assert_eq!(v["summary"]["tp_blank"], 1, "{v}");
    assert_eq!(v["summary"]["sv_files"], 0, "{v}");

    let (code2, out2, _) = run(&["scan", "--json", &dir_s]);
    assert_eq!(code2, 0);
    assert_eq!(out, out2, "干净目录顺序互换输出应一致");

    let (tcode, tout, terr) = run(&["scan", &dir_s]);
    assert_no_panic(&terr, "scan clean dir text");
    assert_eq!(tcode, 0, "文本模式干净目录仍 rc0：{terr}");
    assert!(
        tout.contains("结果：✓ 全部通过"),
        "文本模式结论变味：\n{tout}"
    );
    assert!(
        tout.contains("扫描：") && tout.contains("同名 .ls/.tp 对"),
        "文本模式缺中文摘要：\n{tout}"
    );
    assert!(!tout.contains('{'), "文本模式不应混入 JSON：\n{tout}");
}

#[test]
fn input_and_usage_errors_are_rc2_with_no_stdout() {
    let missing = std::env::temp_dir().join(format!(
        "rgx-scan-json-missing-{}-no-such-path",
        std::process::id()
    ));
    let missing_s = path_s(&missing);
    let (code, out, err) = run(&["scan", &missing_s, "--json"]);
    assert_no_panic(&err, "missing path --json");
    assert_eq!(code, 2, "不存在路径 --json 必须 rc2：stderr={err}");
    assert!(out.is_empty(), "不存在路径 --json 不应写 stdout：{out}");
    assert!(
        err.contains("cannot read") && err.contains("no-such-path"),
        "错误应可读并点名路径：{err}"
    );

    let dir = TempDir::new("errors");
    let txt = dir.path().join("note.txt");
    std::fs::write(&txt, "hello").expect("write txt");
    let txt_s = path_s(&txt);
    let (code, out, err) = run(&["scan", &txt_s, "--json"]);
    assert_no_panic(&err, "unsupported ext --json");
    assert_eq!(code, 2, "不支持扩展名 --json 必须 rc2：stderr={err}");
    assert!(out.is_empty(), "不支持扩展名 --json 不应写 stdout：{out}");
    assert!(
        err.contains("不支持的文件类型"),
        "错误应说清扩展名不支持：{err}"
    );

    // 文本模式对不支持扩展名保持既有行为（stdout 中文提示 + rc2）。
    let (tcode, tout, terr) = run(&["scan", &txt_s]);
    assert_no_panic(&terr, "unsupported ext text");
    assert_eq!(tcode, 2, "文本模式不支持扩展名仍 rc2：{terr}");
    assert!(
        tout.contains("不支持的文件类型：.txt"),
        "文本模式应保留原有提示：\n{tout}"
    );

    let ls = fixture("program_synth.ls");
    let ls_s = path_s(&ls);
    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("missing path", vec!["scan"]),
        ("missing path with --json", vec!["scan", "--json"]),
        ("unknown flag", vec!["scan", &ls_s, "--bogus"]),
        ("unknown --jobs flag", vec!["scan", &ls_s, "--jobs", "1"]),
        ("two paths", vec!["scan", &ls_s, &ls_s, "--json"]),
    ];
    for (name, args) in cases {
        let (code, out, err) = run(&args);
        assert_no_panic(&err, name);
        assert_eq!(code, 2, "{name}: 用法错误必须 rc2：stderr={err}");
        assert!(out.is_empty(), "{name}: 用法错误不应写 stdout：{out}");
        assert!(
            err.contains("usage: rgx scan <file|dir> [--json]"),
            "{name}: stderr 应打印 scan 用法：{err}"
        );
    }
}

#[test]
fn help_documents_scan_json_and_stays_within_line_limit() {
    let (code, out, err) = run(&["--help"]);
    assert_no_panic(&err, "--help");
    assert_eq!(code, 0, "--help 必须 rc0：{err}");
    assert!(
        out.contains("rgx scan <dir|file> [--json]"),
        "--help 必须展示 scan --json：\n{out}"
    );
    for (i, line) in out.lines().enumerate() {
        let n = line.chars().count();
        assert!(n <= 180, "--help 第 {} 行 {n} 字符超过 180：{line}", i + 1);
    }
}
