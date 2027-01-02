//! `rgx golden diff` / MCP `diff_golden` 的结构校验、时间栅格防御与位置容差参数回归。
//!
//! 反假绿负控（旧实现上必红）：
//! - 交换 `samples[1]/[2]` 使 `t_ms` 非递增：旧 CLI 在 `rebase_to_onset` 下溢 panic（rc=101）；
//! - 坏 `schema_version` / 负 `profiler.io_wait_s`：旧 CLI 仍 `DIFF CLEAN` rc=0、旧 MCP `clean:true`；
//! - 空样本：旧 CLI/MCP 走 `diff_aligned` 的 violation（非 INVALID、MCP `isError:false`）；
//! - `golden diff a b abc`：旧实现 `parse().ok()` 静默回落默认容差并 `DIFF CLEAN`。
//!
//! 正控：`tests/fixtures/golden_synth.json` 自差分输出逐字段不变。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-golden-diff-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir tmp");
    dir
}

fn base_fixture() -> Value {
    let text = std::fs::read_to_string(fixture("golden_synth.json")).expect("read fixture");
    serde_json::from_str(&text).expect("fixture JSON")
}

fn write_json(dir: &Path, name: &str, value: &Value) -> String {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(value).expect("serialize"))
        .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    path.to_string_lossy().into_owned()
}

fn mcp_call(tool: &str, args: Value) -> Value {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": args}
    });
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush");
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait rgx mcp");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| {
            panic!(
                "MCP 没回响应：stdout={stdout} stderr={}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
    serde_json::from_str(line).expect("response must be JSON")
}

fn assert_no_panic(stderr: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("attempt to subtract with overflow"),
        "不得 panic：\n{stderr}"
    );
}

#[test]
fn clean_self_diff_is_still_clean_and_fields_unchanged() {
    let f = fixture("golden_synth.json");
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(
        stdout,
        "samples_compared=2 max_joint_dev=0.0000deg cycle_delta=0.00% max_segment_delta=0.00% (tol 0.5/15%)\nDIFF CLEAN\n",
        "合法夹具自差分输出必须逐字段/逐字节不变"
    );
    assert!(stderr.is_empty(), "stderr={stderr}");

    // 合法显式容差（含 0 边界）仍生效，不被参数校验误伤。
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "0.1", "7.0"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("(tol 0.1/7%)"), "stdout={stdout}");
    assert!(stdout.trim_end().ends_with("DIFF CLEAN"), "stdout={stdout}");
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "0", "0"]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.contains("(tol 0/0%)"), "stdout={stdout}");
    assert!(stdout.trim_end().ends_with("DIFF CLEAN"), "stdout={stdout}");

    // MCP 正控：同一合法夹具自差分仍 clean:true。
    let resp = mcp_call("diff_golden", json!({"a": f, "b": f}));
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .expect("payload text");
    let payload: Value = serde_json::from_str(text).expect("payload JSON");
    assert_eq!(payload["clean"], json!(true), "{payload}");
    // MCP 不跑 rebase_to_onset（既有口径），按原始 3 个样本对齐比较。
    assert_eq!(payload["samples_compared"], json!(3), "{payload}");
    assert_eq!(payload["violations"].as_array().map(|a| a.len()), Some(0));
}

#[test]
fn unsorted_samples_fail_cleanly_on_both_cli_and_mcp() {
    let f = fixture("golden_synth.json");
    let dir = tmpdir("unsorted");
    let mut bad = base_fixture();
    bad["samples"].as_array_mut().expect("samples").swap(1, 2);
    let bad_path = write_json(&dir, "unsorted.json", &bad);

    for (a, b, ctx) in [
        (f.as_str(), bad_path.as_str(), "unsorted as b"),
        (bad_path.as_str(), f.as_str(), "unsorted as a"),
    ] {
        let (code, stdout, stderr) = run(&["golden", "diff", a, b]);
        assert_eq!(code, 1, "{ctx}: {stdout}\n{stderr}");
        assert!(!stdout.contains("DIFF CLEAN"), "{ctx}: 不得假绿：{stdout}");
        assert_no_panic(&stderr);
        assert!(stderr.contains("INVALID"), "{ctx}: {stderr}");
        assert!(
            stderr.contains("t_ms not strictly increasing")
                && stderr.contains("1000")
                && stderr.contains("500"),
            "{ctx}: 错误须点名 t_ms 与数值：{stderr}"
        );
    }

    for (a, b, ctx) in [
        (f.as_str(), bad_path.as_str(), "mcp unsorted as b"),
        (bad_path.as_str(), f.as_str(), "mcp unsorted as a"),
    ] {
        let resp = mcp_call("diff_golden", json!({"a": a, "b": b}));
        assert_eq!(resp["result"]["isError"], json!(true), "{ctx}: {resp}");
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(
            text.contains("INVALID") && text.contains("t_ms not strictly increasing"),
            "{ctx}: {text}"
        );
        assert!(!text.contains("\"clean\":true"), "{ctx}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalid_reports_are_never_clean_on_cli_or_mcp() {
    let f = fixture("golden_synth.json");
    let dir = tmpdir("invalid");

    let mut bad_schema = base_fixture();
    bad_schema["schema_version"] = json!("rgx-golden/v9.9");
    let mut neg_prof = base_fixture();
    neg_prof["profiler"]["io_wait_s"] = json!(-1.0);
    let mut empty = base_fixture();
    empty["samples"] = json!([]);

    let cases = [
        ("schema", bad_schema, "schema_version"),
        ("negprof", neg_prof, "profiler.io_wait_s"),
        ("empty", empty, "samples: empty"),
    ];

    for (name, value, needle) in &cases {
        let bad_path = write_json(&dir, &format!("{name}.json"), value);
        for (a, b, ctx) in [
            (f.as_str(), bad_path.as_str(), format!("{name} as b")),
            (bad_path.as_str(), f.as_str(), format!("{name} as a")),
        ] {
            let (code, stdout, stderr) = run(&["golden", "diff", a, b]);
            assert_eq!(code, 1, "{ctx}: {stdout}\n{stderr}");
            assert!(!stdout.contains("DIFF CLEAN"), "{ctx}: 不得假绿：{stdout}");
            assert_no_panic(&stderr);
            assert!(stderr.contains("INVALID"), "{ctx}: {stderr}");
            assert!(
                stderr.contains(needle),
                "{ctx}: stderr 须点名 `{needle}`：{stderr}"
            );
        }

        for (a, b, ctx) in [
            (f.as_str(), bad_path.as_str(), format!("mcp {name} as b")),
            (bad_path.as_str(), f.as_str(), format!("mcp {name} as a")),
        ] {
            let resp = mcp_call("diff_golden", json!({"a": a, "b": b}));
            assert_eq!(resp["result"]["isError"], json!(true), "{ctx}: {resp}");
            let text = resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap_or_default();
            assert!(
                text.contains("INVALID") && text.contains(needle),
                "{ctx}: 错误须点名 `{needle}`：{text}"
            );
            assert!(!text.contains("\"clean\":true"), "{ctx}: {text}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tolerance_arguments_reject_invalid_tokens_with_exit_2() {
    let f = fixture("golden_synth.json");
    let cases: &[(&[&str], &str, &str)] = &[
        (&["abc"], "joint_tol_deg", "abc"),
        (&["0.1", "abc"], "cycle_tol_pct", "abc"),
        (&["NaN"], "joint_tol_deg", "finite"),
        (&["inf"], "joint_tol_deg", "finite"),
        (&["-inf"], "joint_tol_deg", "finite"),
        (&["1e999"], "joint_tol_deg", "finite"),
        (&["-1"], "joint_tol_deg", ">= 0"),
        (&["0.1", "NaN"], "cycle_tol_pct", "finite"),
        (&["0.1", "inf"], "cycle_tol_pct", "finite"),
        (&["0.1", "-1"], "cycle_tol_pct", ">= 0"),
    ];
    for (extra, field, expected) in cases {
        let mut args = vec!["golden", "diff", &f, &f];
        args.extend_from_slice(extra);
        let (code, stdout, stderr) = run(&args);
        assert_eq!(code, 2, "{extra:?}: {stdout}\n{stderr}");
        assert!(
            !stdout.contains("DIFF CLEAN") && stdout.trim().is_empty(),
            "{extra:?}: 参数错误不得输出结果：{stdout}"
        );
        assert!(
            stderr.contains(field) && stderr.contains(expected),
            "{extra:?}: stderr 须含 `{field}` 与 `{expected}`：{stderr}"
        );
        assert_no_panic(&stderr);
    }
}

/// `golden diff` 参数与 TCP 门 fail-closed：多余位置参数、`--tcp-gate` 无 `--model`
/// 不得静默忽略/CLEAN；`--tcp-gate` 下 TCP 对比失败不得被 `skipped` 吞成 CLEAN。
#[test]
fn tcp_gate_arguments_and_skipped_compare_are_fail_closed() {
    let f = fixture("golden_synth.json");

    // 多余位置参数（旧实现静默忽略并 CLEAN exit 0）。
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "0.1", "7.0", "extra"]);
    assert_eq!(
        code, 2,
        "extra arg must exit 2; stdout={stdout} stderr={stderr}"
    );
    assert!(
        !stdout.contains("DIFF CLEAN") && stdout.trim().is_empty(),
        "{stdout}"
    );
    assert!(
        stderr.contains("extra") && stderr.contains("positional"),
        "{stderr}"
    );

    // `--tcp-gate` 但没给 `--model`（旧实现静默跳过 TCP 门并 CLEAN exit 0）。
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "--tcp-gate"]);
    assert_eq!(
        code, 2,
        "--tcp-gate no model must exit 2; stdout={stdout} stderr={stderr}"
    );
    assert!(
        !stdout.contains("DIFF CLEAN") && stdout.trim().is_empty(),
        "{stdout}"
    );
    assert!(
        stderr.contains("--tcp-gate") && stderr.contains("--model"),
        "{stderr}"
    );

    // 正控：给合法 def + --tcp-gate 仍能跑 TCP 对比并 CLEAN。
    let def = fixture("synth6-3d.def");
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "--model", &def, "--tcp-gate"]);
    assert_eq!(
        code, 0,
        "valid model+gate must clean; stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.contains("tcp model="), "{stdout}");
    assert!(stdout.trim_end().ends_with("DIFF CLEAN"), "{stdout}");

    // 负控：模型只有 5 轴（def 删掉 Axis6）⇒ tcp_deviation 返回 JointCountMismatch；
    // 旧实现打印 skipped 后仍 DIFF CLEAN exit 0，开启 --tcp-gate 必须 FAIL。
    let def_text = std::fs::read_to_string(&def).expect("read synth def");
    let start = def_text
        .find("<UnitLink Name=\"Axis6\"")
        .expect("Axis6 block");
    let end =
        def_text[start..].find("</UnitLink>").expect("Axis6 end") + start + "</UnitLink>".len();
    let mut five_axis = String::new();
    five_axis.push_str(&def_text[..start]);
    five_axis.push_str(&def_text[end..]);
    let dir = tmpdir("tcp-gate-5axis");
    let five_path = dir.join("five_axis.def");
    std::fs::write(&five_path, five_axis).expect("write 5-axis def");
    let five = five_path.to_string_lossy().into_owned();
    let (code, stdout, stderr) = run(&["golden", "diff", &f, &f, "--model", &five, "--tcp-gate"]);
    assert_eq!(
        code, 1,
        "tcp gate compare error must not clean; stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("DIFF DIRTY") && stdout.contains("tcp gate failed"),
        "{stdout}"
    );
    assert!(!stdout.contains("DIFF CLEAN"), "{stdout}");
    assert_no_panic(&stderr);
    let _ = std::fs::remove_dir_all(&dir);
}
