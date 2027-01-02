//! 顶层 CLI 帮助/发现体验与 `gates` 收口的真子进程回归测试。
//!
//! 全部通过 `env!("CARGO_BIN_EXE_rgx")` 拉起真实二进制（不 mock main），
//! 覆盖：`--help`/`-h`/`help [topic]` 走 stdout + rc0、未知命令点名 token + rc2、
//! `gates` 打印真实门禁命令且不依赖 PATH / 不执行子进程、无参非 TTY 仍 rc2，
//! 以及 `--version` 与既有子命令用法回归。

use std::process::{Command, Output, Stdio};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("rgx 子进程必须能启动")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_no_panic(out: &Output, ctx: &str) {
    let err = stderr(out);
    assert!(
        !err.contains("panicked at")
            && !err.contains("thread 'main' panicked")
            && !err.contains("Traceback"),
        "{ctx}: 子进程不应 panic/Traceback:\n{err}"
    );
}

fn assert_max_line_len(text: &str, max: usize, ctx: &str) {
    for (i, line) in text.lines().enumerate() {
        let n = line.chars().count();
        assert!(
            n <= max,
            "{ctx}: 第 {} 行 {n} 字符，超过 {max}（防再次单行 mega usage）:\n{line}",
            i + 1
        );
    }
}

#[test]
fn help_flags_print_grouped_help_to_stdout_with_rc0() {
    for args in [&["--help"][..], &["-h"][..], &["help"][..]] {
        let out = run(args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "rgx {args:?} 必须 rc0，stderr={}",
            stderr(&out)
        );
        assert_no_panic(&out, "help flags");
        let err = stderr(&out);
        assert!(err.is_empty(), "帮助不应写 stderr：{err}");
        let text = stdout(&out);
        assert!(
            text.contains("Usage:") || text.contains("用法:"),
            "帮助应含 Usage:：{text}"
        );
        for group in [
            "核心检查:",
            "格式/生成:",
            "运动学/对拍:",
            "回放/工作台:",
            "服务/元信息:",
        ] {
            assert!(text.contains(group), "帮助缺分组 {group}：\n{text}");
        }
        for kw in [
            "scan",
            "check",
            "compat ls",
            "compat scan",
            "selfcheck",
            "reach",
            "plan",
            "validate-chunk",
            "fmt roundtrip",
            "emit ls",
            "ktrans",
            "kin models",
            "kin fk",
            "kin ik",
            "golden",
            "diff-rg",
            "c2 report",
            "g24 interop",
            "scene frames",
            "gen poses",
            "studio apply",
            "rgx-gui",
            "rgx-replay",
            "mcp",
            "gates",
            "--version",
        ] {
            assert!(text.contains(kw), "帮助漏命令 {kw}：\n{text}");
        }
        assert!(
            !text.contains("land with each phase gate"),
            "帮助不应残留旧占位句：\n{text}"
        );
        assert!(
            text.lines().count() > 20,
            "帮助应为多行分组输出而不是单行 usage"
        );
        assert_max_line_len(&text, 180, "rgx --help");
    }
}

#[test]
fn help_topic_selects_group_and_unknown_topic_is_rc2() {
    let cases: [(&str, &[&str]); 8] = [
        ("core", &["核心检查", "check", "compat"]),
        ("checks", &["核心检查", "check"]),
        ("check", &["核心检查", "check"]),
        ("kin", &["运动学/对拍", "kin fk", "golden"]),
        ("fmt", &["格式/生成", "fmt roundtrip"]),
        ("studio", &["回放/工作台", "studio apply"]),
        ("meta", &["服务/元信息", "mcp", "gates"]),
        ("gates", &["服务/元信息", "gates"]),
    ];
    for (topic, needles) in cases {
        let out = run(&["help", topic]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "rgx help {topic} 必须 rc0，stderr={}",
            stderr(&out)
        );
        assert_no_panic(&out, "help topic");
        let err = stderr(&out);
        assert!(err.is_empty(), "rgx help {topic} 不应写 stderr：{err}");
        let text = stdout(&out);
        for needle in needles {
            assert!(
                text.contains(*needle),
                "rgx help {topic} 输出缺 {needle}：\n{text}"
            );
        }
        assert_max_line_len(&text, 180, "rgx help topic");
    }

    let out = run(&["help", "__nope__"]);
    assert_eq!(out.status.code(), Some(2), "未知 help topic 必须 rc2");
    assert_no_panic(&out, "unknown help topic");
    let text = stdout(&out);
    assert!(text.is_empty(), "未知 help topic 不应写 stdout：{text}");
    let err = stderr(&out);
    assert!(
        err.contains("__nope__"),
        "未知 help topic 要点名 token：{err}"
    );
    assert!(
        err.contains("unknown help topic"),
        "未知 help topic 要说清是未知 topic：{err}"
    );
    assert_max_line_len(&err, 180, "unknown help topic stderr");
}

#[test]
fn unknown_command_and_flags_name_the_token_and_return_rc2() {
    for token in [
        "--not-a-real-command",
        "bogus-command",
        "nonexistent-subcommand",
    ] {
        let out = run(&[token]);
        assert_eq!(out.status.code(), Some(2), "未知 token {token} 必须 rc2");
        assert_no_panic(&out, "unknown token");
        let text = stdout(&out);
        assert!(text.is_empty(), "未知 token 不应写 stdout：{text}");
        let err = stderr(&out);
        assert!(
            err.contains(token),
            "错误必须点名收到的 token {token}：{err}"
        );
        assert!(err.contains("rgx --help"), "错误应提示 rgx --help：{err}");
        assert!(
            !err.contains("land with each phase gate"),
            "不应回落到旧占位输出：{err}"
        );
        assert!(
            err.len() < 600,
            "错误不应再打印 8KB 单行 mega usage：len={}",
            err.len()
        );
        assert_max_line_len(&err, 180, "unknown token stderr");
    }
}

#[test]
fn no_args_non_tty_stays_rc2_with_short_usage_on_stderr() {
    let out = run(&[]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "无参数非 TTY 必须保持 rc2（脚本依赖）"
    );
    assert_no_panic(&out, "no args");
    let text = stdout(&out);
    assert!(text.is_empty(), "无参数非 TTY 不应写 stdout：{text}");
    let err = stderr(&out);
    assert!(
        err.contains("usage:") || err.contains("Usage:"),
        "无参数非 TTY 应打简短 usage：{err}"
    );
    assert!(
        err.contains("rgx --help"),
        "无参数非 TTY 应提示 --help：{err}"
    );
    assert!(err.len() < 400, "无参数提示应简短：len={}", err.len());
    assert_max_line_len(&err, 180, "no args stderr");
}

#[test]
fn gates_prints_real_commands_without_executing_subprocesses() {
    // PATH 置空：若 gates 试图拉起 cargo/python3 就会失败；纯打印仍应 rc0。
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("gates")
        .env("PATH", "")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("rgx gates 必须能启动");
    assert_eq!(
        out.status.code(),
        Some(0),
        "rgx gates 必须 rc0，stderr={}",
        stderr(&out)
    );
    assert_no_panic(&out, "rgx gates");
    let err = stderr(&out);
    assert!(err.is_empty(), "rgx gates 不应写 stderr：{err}");
    let text = stdout(&out);
    for needle in [
        "cargo fmt --all -- --check",
        "cargo clippy --workspace --all-targets -- -D warnings",
        "cargo test --workspace",
        "cargo build --release -p rgx-cli --bin rgx",
        "scripts/gate_core.py",
        "--require-corpus",
        "docs/release-checklist-v0.2.2.md",
        "SKIP",
    ] {
        assert!(
            text.contains(needle),
            "rgx gates 输出缺真实门禁命令/口径 {needle}：\n{text}"
        );
    }
    assert!(
        !text.contains("land with each phase gate"),
        "rgx gates 不应再打旧占位句：\n{text}"
    );
    assert_max_line_len(&text, 180, "rgx gates");
}

#[test]
fn version_and_existing_subcommand_paths_are_regressed() {
    let out = run(&["--version"]);
    assert_eq!(out.status.code(), Some(0), "rgx --version 必须 rc0");
    assert_no_panic(&out, "rgx --version");
    assert!(stderr(&out).is_empty(), "--version 不应写 stderr");
    let text = stdout(&out);
    assert_eq!(
        text.trim(),
        format!(
            "rgx {} (roboguide-rust, phase P0)",
            env!("CARGO_PKG_VERSION")
        ),
        "--version 输出格式不能变"
    );

    // 缺参数的既有子命令仍走错误路径 rc2，且 stderr 保留 `usage:`（旧测试依赖）。
    let out = run(&["compat", "ls"]);
    assert_eq!(out.status.code(), Some(2), "rgx compat ls 缺参必须 rc2");
    assert_no_panic(&out, "compat ls missing arg");
    let err = stderr(&out);
    assert!(err.contains("usage:"), "缺参错误应含 usage:：{err}");
    assert!(err.contains("compat"), "缺参错误应保留出错的 token：{err}");

    // 既有子命令自己的 --help 仍 rc0 到 stdout。
    let out = run(&["kin", "cfit", "--help"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "rgx kin cfit --help 必须 rc0，stderr={}",
        stderr(&out)
    );
    let text = stdout(&out);
    assert!(
        text.contains("rgx kin cfit"),
        "子命令 --help 应打印其 usage：{text}"
    );
}
