//! `rgx selfcheck` 输入边界回归：rig/local 严格解析与采样参数有限/范围前置校验。
//!
//! 反假绿要点：
//! - rig.json 里 `local` 错类型或 `scale`/`wpr_deg`/`translate` 错类型/坏值必须报错，
//!   不能静默 identity；`local`/`scale`/`wpr_deg`/`translate` 的 `null` 与缺省仍兼容；
//! - `mesh.file` 非字符串（含 123/""）必须报错，不能静默落到 triangle_soup；
//! - `--dt`/`--gap`/`--assume-seconds` 的 NaN/inf/1e999/越界值在读取 model/rig/moves
//!   之前拒绝，退出码 2、stdout 无 JSON/半截 JSON、stderr 点名字段且无 panic；
//! - 合法参数与 clear/hit 夹具的退出码/JSON 字段/text 结论不回归。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn run(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run")
}

fn base_args(program: &str, model: &str, rig: &str) -> Vec<String> {
    vec![
        "selfcheck".to_string(),
        program.to_string(),
        "--model".to_string(),
        model.to_string(),
        "--robot-mesh".to_string(),
        rig.to_string(),
    ]
}

fn push_args(base: &mut Vec<String>, extra: &[&str]) {
    base.extend(extra.iter().map(|s| s.to_string()));
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn synth_base(rig: &str) -> Vec<String> {
    base_args(&fixture("moves_synth.json"), &fixture("synth6-3d.def"), rig)
}

fn tmpdir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rgx-selfcheck-bounds-{case}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir tmp");
    dir
}

#[test]
fn bad_sampling_args_exit_2_without_json_or_panic() {
    let rig = fixture("rig_synth_clear.json");
    let cases: [(&str, &[&str], &str); 3] = [
        ("--gap", &["NaN", "inf", "1e999", "-1"], "非负"),
        (
            "--assume-seconds",
            &["NaN", "inf", "1e999", "0", "-2"],
            "正数",
        ),
        ("--dt", &["NaN", "inf", "1e999", "0", "-1"], "正数"),
    ];

    for (flag, values, hint) in cases {
        for value in values {
            let mut args = synth_base(&rig);
            push_args(&mut args, &[flag, value, "--json"]);
            let out = run(&args);
            let code = out.status.code();
            let out_text = stdout(&out);
            let err_text = stderr(&out);
            assert_eq!(
                code,
                Some(2),
                "{flag} {value}: 坏参数必须 exit 2；stdout={out_text:?} stderr={err_text:?}"
            );
            assert!(
                out_text.trim().is_empty(),
                "{flag} {value}: 坏参数 stdout 不得有报告/半截 JSON：{out_text:?}"
            );
            assert!(
                err_text.contains(flag),
                "{flag} {value}: stderr 必须点名参数：{err_text:?}"
            );
            assert!(
                err_text.contains("有限") && err_text.contains(hint),
                "{flag} {value}: stderr 必须提示有限/{hint}：{err_text:?}"
            );
            assert!(
                !err_text.contains("panicked"),
                "{flag} {value}: 不得 panic：{err_text:?}"
            );
            assert!(
                !err_text.contains("self-collision failed"),
                "{flag} {value}: 坏参数不得落到碰撞计算：{err_text:?}"
            );
        }
    }
}

#[test]
fn bad_params_are_rejected_before_reading_inputs() {
    // model/rig/program 全指向不存在路径：若校验发生在读文件之后，就会得到文件错误/exit 1。
    let cases: [(&[&str], &str); 3] = [
        (&["--gap", "NaN"], "--gap"),
        (&["--assume-seconds", "0"], "--assume-seconds"),
        (&["--dt", "-1"], "--dt"),
    ];
    for (extra, flag) in cases {
        let mut args = base_args(
            "/nonexistent/moves_synth.json",
            "/nonexistent/synth6-3d.def",
            "/nonexistent/rig_synth_clear.json",
        );
        push_args(&mut args, extra);
        push_args(&mut args, &["--json"]);
        let out = run(&args);
        let out_text = stdout(&out);
        let err_text = stderr(&out);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{flag}: 坏参数必须在读 model/rig/moves 前 exit 2；stderr={err_text:?}"
        );
        assert!(out_text.trim().is_empty(), "{flag}: stdout={out_text:?}");
        assert!(err_text.contains(flag), "{flag}: stderr={err_text:?}");
        assert!(
            !err_text.contains("panicked"),
            "{flag}: 不得 panic：{err_text:?}"
        );
        assert!(
            !err_text.contains("read ") && !err_text.contains("INVALID"),
            "{flag}: 不应先读文件：{err_text:?}"
        );
    }
}

#[test]
fn legal_sampling_args_preserve_clear_and_hit_behavior() {
    let clear_rig = fixture("rig_synth_clear.json");
    let hit_rig = fixture("rig_synth_hit.json");

    // clear 正控：合法参数 + --json 输出单一 JSON，退出码 0。
    let mut args = synth_base(&clear_rig);
    push_args(
        &mut args,
        &[
            "--gap",
            "0",
            "--dt",
            "50",
            "--assume-seconds",
            "1",
            "--json",
        ],
    );
    let out = run(&args);
    let out_text = stdout(&out);
    let err_text = stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(0),
        "clear 正控必须 exit 0；stdout={out_text:?} stderr={err_text:?}"
    );
    let report: Value = serde_json::from_str(out_text.trim()).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON：{e}\nstdout={out_text:?}\nstderr={err_text:?}")
    });
    assert_eq!(report["clear"], true, "{report}");
    assert_eq!(report["gap_mm"], 0.0, "{report}");
    assert_eq!(report["check_adjacent"], false, "{report}");
    assert!(
        report["samples"].as_u64().unwrap_or(0) > 0,
        "samples must be positive: {report}"
    );
    assert!(report["pairs_checked"].as_u64().is_some(), "{report}");

    // hit 正控：合法参数（0.5 秒）仍 exit 1 且 JSON 明确有干涉。
    let mut args = synth_base(&hit_rig);
    push_args(
        &mut args,
        &[
            "--gap",
            "0",
            "--dt",
            "50",
            "--assume-seconds",
            "0.5",
            "--json",
        ],
    );
    let out = run(&args);
    let out_text = stdout(&out);
    let err_text = stderr(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "hit 正控必须 exit 1；stdout={out_text:?} stderr={err_text:?}"
    );
    let report: Value = serde_json::from_str(out_text.trim()).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON：{e}\nstdout={out_text:?}\nstderr={err_text:?}")
    });
    assert_eq!(report["clear"], false, "{report}");
    assert!(
        report["hits"]
            .as_array()
            .map(|h| !h.is_empty())
            .unwrap_or(false),
        "hit 必须报告至少一对干涉：{report}"
    );

    // 人读输出（无 --json）仍保持 clear 0 / hit 1 与既有结论文案。
    let mut clear_text_args = synth_base(&clear_rig);
    push_args(
        &mut clear_text_args,
        &["--gap", "0", "--dt", "50", "--assume-seconds", "1"],
    );
    let out = run(&clear_text_args);
    let out_text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "stdout={out_text:?}");
    assert!(out_text.contains("CONTINUOUS"), "{out_text}");
    assert!(out_text.contains("本体无干涉"), "{out_text}");

    let mut hit_text_args = synth_base(&hit_rig);
    push_args(
        &mut hit_text_args,
        &["--gap", "0", "--dt", "50", "--assume-seconds", "1"],
    );
    let out = run(&hit_text_args);
    let out_text = stdout(&out);
    assert_eq!(out.status.code(), Some(1), "stdout={out_text:?}");
    assert!(out_text.contains("本体干涉"), "{out_text}");
    assert!(!out_text.contains("CONTINUOUS"), "{out_text}");
}

#[test]
fn malformed_rig_json_fails_cli_without_json_or_panic() {
    let dir = tmpdir("rig");
    let model = fixture("synth6-3d.def");
    let program = fixture("moves_synth.json");
    let cases: [(&str, &str, &[&str]); 10] = [
        ("top_not_object", "[]", &["object"]),
        ("links_not_array", r#"{"links":"x"}"#, &["links", "array"]),
        (
            "link_not_object",
            r#"{"links":[42]}"#,
            &["link 0", "object"],
        ),
        (
            "missing_link_index",
            r#"{"links":[{"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}"#,
            &["link 0", "link_index"],
        ),
        (
            "missing_mesh",
            r#"{"links":[{"link_index":1}]}"#,
            &["link 0", "mesh"],
        ),
        (
            "mesh_not_object",
            r#"{"links":[{"link_index":1,"mesh":42}]}"#,
            &["link 0", "mesh", "object"],
        ),
        (
            "mesh_file_number",
            r#"{"links":[{"link_index":1,"mesh":{"file":123}}]}"#,
            &["link 0", "mesh.file"],
        ),
        (
            "mesh_file_empty",
            r#"{"links":[{"link_index":1,"mesh":{"file":""}}]}"#,
            &["link 0", "mesh.file"],
        ),
        (
            "local_string",
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]},"local":"bad"}]}"#,
            &["link 0", "local"],
        ),
        (
            "local_scale_string",
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[1,0,0],[0,1,0]]]},"local":{"scale":"2"}}]}"#,
            &["link 0", "local.scale"],
        ),
    ];

    for (name, text, needles) in cases {
        let rig = dir.join(format!("{name}.json"));
        std::fs::write(&rig, text).expect("write rig");
        let mut args = base_args(&program, &model, &rig.to_string_lossy());
        push_args(&mut args, &["--json"]);
        let out = run(&args);
        let out_text = stdout(&out);
        let err_text = stderr(&out);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{name}: 坏 rig 必须 exit 1；stderr={err_text:?}"
        );
        assert!(
            out_text.trim().is_empty(),
            "{name}: 坏 rig 不得输出半截 JSON/报告：{out_text:?}"
        );
        for needle in needles {
            assert!(
                err_text.contains(needle),
                "{name}: stderr 必须含 {needle:?}，实际：{err_text:?}"
            );
        }
        assert!(
            !err_text.contains("panicked"),
            "{name}: 不得 panic：{err_text:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_success_is_single_document_and_error_has_no_partial_json() {
    let clear_rig = fixture("rig_synth_clear.json");
    let model = fixture("synth6-3d.def");
    let program = fixture("moves_synth.json");

    let mut ok_args = base_args(&program, &model, &clear_rig);
    push_args(
        &mut ok_args,
        &[
            "--gap",
            "0",
            "--dt",
            "50",
            "--assume-seconds",
            "1",
            "--json",
        ],
    );
    let out = run(&ok_args);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0));
    // trim 后必须只解析出一个 JSON 文档，没有前后缀或第二段输出。
    let parsed: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|e| panic!("合法 --json 输出必须是单一 JSON：{e}\n{text:?}"));
    assert!(parsed.is_object(), "JSON root must be object: {parsed}");

    // 参数错（带 --json）：stdout 必须为空，不能留下半截 JSON。
    let mut bad_args = base_args(&program, &model, &clear_rig);
    push_args(&mut bad_args, &["--gap", "NaN", "--json"]);
    let out = run(&bad_args);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        stdout(&out).len(),
        0,
        "参数错时 stdout 必须为空（无半截 JSON）"
    );
    assert!(stderr(&out).contains("--gap"), "{}", stderr(&out));

    // rig 错（带 --json）：stdout 也必须为空。
    let dir = tmpdir("partial");
    let bad_rig = dir.join("bad.json");
    let _ = std::fs::write(
        &bad_rig,
        r#"{"links":[{"link_index":1,"mesh":{"file":123}}]}"#,
    );
    let mut bad_rig_args = base_args(&program, &model, &bad_rig.to_string_lossy());
    push_args(&mut bad_rig_args, &["--json"]);
    let out = run(&bad_rig_args);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stdout(&out).len(),
        0,
        "rig 错时 stdout 必须为空（无半截 JSON）"
    );
    assert!(stderr(&out).contains("mesh.file"), "{}", stderr(&out));
    let _ = std::fs::remove_dir_all(&dir);

    // 路径存在性：确认 fixture helper 指向真实文件（避免误把不存在路径当正控）。
    for p in [&clear_rig, &model, &program] {
        assert!(
            Path::new(p).is_file(),
            "fixture must exist before running positive control: {p}"
        );
    }
}
