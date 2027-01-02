//! rgx-cli — 命令行入口（门禁复跑 / 差分对拍 / 工具链）。

use std::path::Path;
use std::process::ExitCode;

use rgx_drive::golden::{self, DiffTolerances};

mod c2_report;
mod cfit;
mod check;
mod compat;
mod config_cmd;
mod diff_rg;
mod efit;
mod emit;
mod frames;
mod g24;
mod genpose;
mod ktrans;
mod mcp;
mod mimic;
mod program;
mod reach;
mod reach_dataset;
mod scene;
mod selfcheck;
mod selrate;
mod studio_cmd;
mod syntax_coverage;
mod validate_chunk;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    use std::io::IsTerminal;
    match argv.as_slice() {
        // 双击启动：交互式批扫（拖入/粘贴文件夹）。管道/脚本无终端时打用法。
        [] => {
            if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
                interactive_scan()
            } else {
                print_usage();
                ExitCode::from(2)
            }
        }
        ["--version"] => {
            println!(
                "rgx {} (roboguide-rust, phase P0)",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
        ["-h"] | ["--help"] | ["help"] => {
            print_help();
            ExitCode::SUCCESS
        }
        ["help", topic, ..] => help_topic(topic),
        // 拖放/单路径：目录整扫或单文件检查，双击形态驻窗等回车
        [p] if !p.starts_with('-') && (Path::new(p).is_dir() || Path::new(p).is_file()) => {
            let code = scan_entry(Path::new(p));
            pause_if_interactive();
            code
        }
        ["scan", rest @ ..] => scan_cli(rest),
        ["gates"] => {
            print_gates();
            ExitCode::SUCCESS
        }
        ["golden", "validate", path] => golden_validate(Path::new(path)),
        ["golden", "diff", a, b, rest @ ..] => golden_diff(Path::new(a), Path::new(b), rest),
        ["golden", "selfcheck", rest @ ..] => golden_selfcheck(rest),
        ["fmt", "roundtrip", path] => fmt_roundtrip(Path::new(path)),
        ["fmt", "crosscheck", jsonl, rest @ ..] => {
            fmt_crosscheck(Path::new(jsonl), rest.first().map(Path::new))
        }
        ["fmt", "tpcheck", jsonl] => fmt_tpcheck(Path::new(jsonl)),
        ["fmt", "tpbody", tp] => fmt_tpbody(Path::new(tp)),
        ["fmt", "tpbytes", jsonl] => fmt_tpbytes(Path::new(jsonl)),
        ["fmt", "svcheck", sv, txt] => fmt_svcheck(Path::new(sv), Path::new(txt)),
        ["fmt", "syntax-coverage", rest @ ..] => syntax_coverage::run(rest),
        ["kin", "models", rest @ ..] => kin_models(rest),
        ["kin", "fk", rest @ ..] => kin_fk(rest),
        ["kin", "trace", golden, rest @ ..] => kin_trace(Path::new(golden), rest),
        ["kin", "traj", spec, rest @ ..] => kin_traj(Path::new(spec), rest),
        ["kin", "ik", rest @ ..] => kin_ik(rest),
        ["kin", "cfg", rest @ ..] => config_cmd::run(rest),
        ["kin", "selrate", rest @ ..] => selrate::run(rest),
        ["kin", "cfit", rest @ ..] => cfit::run(rest),
        ["kin", "efit", rest @ ..] => efit::run(rest),
        ["kin", "augment", rest @ ..] => mimic::run(rest),
        ["plan", spec, rest @ ..] => kin_plan(Path::new(spec), rest),
        ["c2", "report", rest @ ..] => c2_report::run(rest),
        ["reach", "dataset", rest @ ..] => reach_dataset::run(rest),
        ["scene", "frames", rest @ ..] => scene::run(rest),
        ["g24", "interop", rest @ ..] => g24::run(rest),
        ["g24", "merge", rest @ ..] => g24::run_merge(rest),
        ["reach", rest @ ..] => {
            // 第一个位置参数可能是 .ls 路径，也可能直接是 --poses
            match rest.split_first() {
                Some((first, tail)) if !first.starts_with('-') => {
                    reach::run(Some(Path::new(first)), tail)
                }
                _ => reach::run(None, rest),
            }
        }
        ["gen", "poses", rest @ ..] => genpose::run(rest),
        ["emit", rest @ ..] => emit::run(rest),
        ["ktrans", rest @ ..] => ktrans::run(rest),
        ["mcp"] => ExitCode::from(mcp::serve() as u8),
        ["selfcheck", spec, rest @ ..] => selfcheck::run(Path::new(spec), rest),
        ["check", rest @ ..] => check::run(rest),
        ["diff-rg", rest @ ..] => diff_rg::run(rest),
        ["compat", "ls", spec, rest @ ..] => compat::run(Path::new(spec), rest),
        ["compat", "scan", spec, rest @ ..] => compat::run_scan(Path::new(spec), rest),
        ["validate-chunk", rest @ ..] => validate_chunk::run(rest),
        ["studio", "apply", rest @ ..] => studio_cmd::run(rest),
        _ => {
            let token = argv.first().copied().unwrap_or("");
            eprintln!("rgx: unknown command or arguments: {token}");
            eprintln!("usage: rgx <command> [args]  (run `rgx --help` for grouped commands)");
            ExitCode::from(2)
        }
    }
}

const HELP_USAGE_LINE: &str =
    "Usage: rgx <command> [args] | rgx help [topic] | rgx --version | rgx -h | --help";

const HELP_GROUPS: &[(&str, &str, &str)] = &[
    (
        "core",
        "核心检查",
        r#"  rgx scan <dir|file> [--json]  扫描 .ls/.tp/.sv 解析保真与字节验证
  rgx check <program.ls|moves.json|dir> --model <label|def> [--compat] [--json]
  rgx compat ls <program.ls> [--name <PROG>] [--json]
  rgx compat scan <dir|file> [--baseline <json>] [--json]
  rgx selfcheck <program.ls|moves.json> --model <label|def> --robot-mesh <rig.json> [--json]
  rgx reach [<program.ls>] --model <label|def> [--poses 'x,y,z,w,p,r;...'] [--frames <file>] [--json]
  rgx reach dataset --out <file> --model <label|def> --limits <limits.json> [--json]
  rgx plan <program.ls|moves.json> --model <label|def> [--obstacle <mesh>] [--json]
  rgx validate-chunk --model <label|def> --joints 'j1,..,j6;...' [--json]"#,
    ),
    (
        "format",
        "格式/生成",
        r#"  rgx fmt roundtrip <file-or-dir>
  rgx fmt crosscheck <jsonl> [report.jsonl]
  rgx fmt tpcheck <jsonl>
  rgx fmt tpbytes <jsonl>
  rgx fmt tpbody <tp>
  rgx fmt svcheck <sv> <kconvars_txt>
  rgx fmt syntax-coverage [--json] [--source <ruler.json>]
  rgx emit ls <moves.json> --name <PROG> [--out <file.ls>] [--json]
  rgx ktrans probe [--json]
  rgx ktrans compile <source.kl> [--cwd <dir>] [--timeout-ms <ms>] [--json]"#,
    ),
    (
        "kin",
        "运动学/对拍",
        r#"  rgx kin models [filter]
  rgx kin fk <model|def-path> [--j j1,..,j6] [--tool <json>] [--json]
  rgx kin trace <golden.json> [--model <label|def>] [--out <file>]
  rgx kin traj <moves.json|program.ls> [--model <label|def>] [--out <file>]
  rgx kin ik <model|def> --pose x,y,z,w,p,r [--seed j1..j6] [--json]
  rgx kin cfg '<N U T, 0, 0, 0>' [--joints j1..j6] [--compare '<cfg>'] [--json]
  rgx kin selrate --samples <jsonl> --model <label|def> [--json]
  rgx kin cfit --in <jsonl> [--out <convention.json>] [--report-only]
  rgx kin efit --samples <jsonl> --out <model.json> [--report-only] [--diagnose]
  rgx kin augment --samples <jsonl> --model <label|def> --transforms <json> --out <jsonl>
  rgx golden validate <report.json>
  rgx golden diff <a> <b> [joint_tol_deg] [cycle_tol_pct] [--model <label|def>] [--tcp-gate]
  rgx golden selfcheck <file|dir>...
  rgx diff-rg <rg-report.json> [--ls <program.ls>] [--check <rgx-check.json>] [--json]
  rgx c2 report --rgx <rgx.json> --rg <rg.json> --out <report.json>
  rgx g24 interop --ours <frames.json> --rg <frames.json> [--json <out.jsonl>]
  rgx g24 merge --layout <frames.json> --controller <mnuframe.json> --out <merged.json>
  rgx scene frames --scene <scene.gltf> [--out <frames.json>] [--json]
  rgx gen poses --out <dir> [--count N] [--seed N] [--boundary-band <deg>] [--boundary-count N] [--model <equiv.json>]"#,
    ),
    (
        "studio",
        "回放/工作台",
        r#"  rgx studio apply --ops <file|-> [--project <file>] [--out-project <file>] [--emit-ls <file>] [--json]
  rgx-gui      桌面工作台（独立二进制，crate rgx-viz）
  rgx-replay   回放工具（独立二进制，crate rgx-viz）"#,
    ),
    (
        "meta",
        "服务/元信息",
        r#"  rgx mcp        启动 MCP stdio 服务（15 个离线工具；14 只读，emit_ls 可选落盘会覆写目标）
  rgx gates      打印本地门禁/验收命令清单（只打印，不执行）
  rgx --version  打印版本
  rgx --help | rgx -h | rgx help [topic]  显示总帮助或分组帮助"#,
    ),
];

const HELP_FOOTER: &str = "\
示例:
  rgx scan D:\\backup\\prog
  rgx check my.ls --model M-10iA --json
  rgx compat ls my.ls --json
  rgx studio apply --ops ops.json --out-project out.json

退出码: 0 成功或通过；1 检查发现问题或执行失败；2 用法/参数错误。
提示: 部分子命令支持 `<cmd> --help`（kin cfit / kin efit / kin augment / gen poses / fmt syntax-coverage），
      其余用 `rgx help <topic>`；完整口径见 docs/ 与 scripts/gate_core.py。";

fn print_help() {
    println!("rgx — roboguide-rust 离线命令行工具");
    println!();
    println!("{HELP_USAGE_LINE}");
    for (_, title, body) in HELP_GROUPS {
        println!();
        println!("{title}:");
        println!("{body}");
    }
    println!();
    println!("{HELP_FOOTER}");
}

fn print_usage() {
    eprintln!("usage: rgx <command> [args]");
    eprintln!("run `rgx --help` for grouped commands and examples");
}

fn help_topic(topic: &str) -> ExitCode {
    let key = match topic {
        "core" | "checks" | "check" | "scan" | "compat" | "selfcheck" | "reach" | "plan"
        | "validate-chunk" => "core",
        "format" | "fmt" | "emit" | "ktrans" => "format",
        "kin" | "golden" | "diff-rg" | "diff" | "c2" | "g24" | "scene" | "gen" | "motion" => "kin",
        "studio" | "workbench" | "gui" | "replay" | "rgx-gui" | "rgx-replay" => "studio",
        "meta" | "mcp" | "gates" | "version" | "--version" | "help" => "meta",
        _ => {
            eprintln!("rgx: unknown help topic '{topic}'");
            eprintln!("run `rgx --help` to list help topics");
            return ExitCode::from(2);
        }
    };
    if let Some((_, title, body)) = HELP_GROUPS.iter().find(|(k, _, _)| *k == key) {
        println!("{HELP_USAGE_LINE}");
        println!("{title}（topic: {topic}）:");
        println!("{body}");
        ExitCode::SUCCESS
    } else {
        eprintln!("rgx: unknown help topic '{topic}'");
        ExitCode::from(2)
    }
}

fn print_gates() {
    println!("rgx gates — 本地门禁命令（仅打印，不执行）");
    println!();
    println!("在仓库根目录执行（固定 6 门 + 语料 5 门 = 11 门）：");
    println!("  cargo fmt --all -- --check");
    println!("  cargo clippy --workspace --all-targets -- -D warnings");
    println!("  cargo test --workspace");
    println!("  cargo build --release -p rgx-cli --bin rgx");
    println!("  python3 scripts/gate_core.py");
    println!("  python3 scripts/gate_core.py --require-corpus   # 采集机/发版签收（SKIP 判 FAIL）");
    println!();
    println!("说明: 门禁口径以 scripts/gate_core.py 与 docs/release-checklist-v0.2.2.md 为准；");
    println!("      无语料机器上 gate_core 只有 6 门 + 5 SKIP，不等于 11/11。");
}

/// 双击/拖放形态：终端交互 stdin 时结束后驻窗，等回车再关（防闪退）。
fn pause_if_interactive() {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        println!();
        println!("按回车退出…");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
}

fn strip_quotes(s: &str) -> &str {
    s.trim().trim_matches('"').trim()
}

/// 双击启动的交互式批扫：横幅 → 拖入/粘贴文件夹 → 扫描 → 驻窗。
fn interactive_scan() -> ExitCode {
    println!(
        "rgx {} — FANUC 机器人程序批处理检查（免安装）",
        env!("CARGO_PKG_VERSION")
    );
    println!("能力：.tp 解析+位置字节验证 / .ls 读写保真 / .sv 控制器数据解析");
    println!();
    println!("把备份文件夹拖进本窗口（或粘贴路径），回车开始扫描：");
    let code = loop {
        print!("> ");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => break ExitCode::SUCCESS, // EOF/关闭窗口
            Ok(_) => {}
        }
        let p = strip_quotes(&line);
        if p.is_empty() {
            break ExitCode::SUCCESS;
        }
        let path = Path::new(p);
        if path.is_dir() || path.is_file() {
            break scan_entry(path);
        }
        println!("路径不存在：{p}（可直接把文件夹拖进本窗口）");
    };
    pause_if_interactive();
    code
}

const SCAN_USAGE: &str = "usage: rgx scan <file|dir> [--json]";

fn scan_entry(path: &Path) -> ExitCode {
    if path.is_dir() {
        scan_dir(path)
    } else {
        scan_file(path)
    }
}

/// `rgx scan <file|dir> [--json]`：本子命令一表一项（路径可放在 --json 前/后）。
fn scan_cli(args: &[&str]) -> ExitCode {
    let mut json_out = false;
    let mut path: Option<&str> = None;
    let mut err: Option<String> = None;
    for a in args {
        match *a {
            "--json" => json_out = true,
            other if other.starts_with('-') => {
                err = Some(format!("unknown flag {other}"));
                break;
            }
            other => {
                if path.is_some() {
                    err = Some("expected exactly one path".to_string());
                    break;
                }
                path = Some(other);
            }
        }
    }
    if err.is_none() && path.is_none() {
        err = Some("missing path".to_string());
    }
    if let Some(msg) = err {
        eprintln!("rgx scan: {msg}");
        eprintln!("{SCAN_USAGE}");
        return ExitCode::from(2);
    }
    let path = Path::new(path.unwrap_or(""));
    if json_out {
        scan_json_entry(path)
    } else {
        scan_entry(path)
    }
}

/// 单文件结构化扫描结果（文本与 --json 共用，解析口径只此一份）。
enum FileOutcome {
    ReadError(String),
    Unsupported,
    LsParseError(String),
    Ls {
        statements: usize,
        motions: usize,
        positions: usize,
    },
    TpBlank,
    TpParseError(String),
    Tp {
        instructions: usize,
        positions: usize,
    },
    SvParseError(String),
    Sv {
        types: usize,
    },
}

struct FileReport {
    kind: &'static str,
    ext: String,
    outcome: FileOutcome,
    issues: Vec<String>,
    summary: serde_json::Value,
}

fn scan_file_data(f: &Path) -> FileReport {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let kind = match ext.as_str() {
        "ls" => "ls",
        "tp" => "tp",
        "sv" => "sv",
        _ => "",
    };
    let raw = match std::fs::read(f) {
        Ok(b) => b,
        Err(e) => {
            return FileReport {
                kind,
                ext,
                outcome: FileOutcome::ReadError(e.to_string()),
                issues: Vec::new(),
                summary: serde_json::Value::Null,
            };
        }
    };
    match ext.as_str() {
        "ls" => match rgx_fmt::ls::LsFile::parse_bytes(&raw) {
            Err(e) => FileReport {
                kind,
                ext,
                outcome: FileOutcome::LsParseError(e.to_string()),
                issues: vec![format!("不是可解析的 .ls 程序：{e}")],
                summary: serde_json::json!({
                    "statements": 0,
                    "motions": 0,
                    "positions": 0,
                    "pos_blocks_seen": 0,
                    "roundtrip_ok": false,
                }),
            },
            Ok(ls) => {
                let roundtrip_ok = ls.to_bytes() == &raw[..];
                let statements = ls.statements.len();
                let motions = ls
                    .statements
                    .iter()
                    .filter(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Motion(_)))
                    .count();
                let positions = ls.positions.len();
                let mut issues = Vec::new();
                if !roundtrip_ok {
                    issues.push("字节往返不保真（读写有丢失）".to_string());
                }
                if ls.pos_blocks_seen != positions {
                    issues.push(format!(
                        "位置块静默丢失：看到 {} 解析 {}",
                        ls.pos_blocks_seen, positions
                    ));
                }
                FileReport {
                    kind,
                    ext,
                    outcome: FileOutcome::Ls {
                        statements,
                        motions,
                        positions,
                    },
                    issues,
                    summary: serde_json::json!({
                        "statements": statements,
                        "motions": motions,
                        "positions": positions,
                        "pos_blocks_seen": ls.pos_blocks_seen,
                        "roundtrip_ok": roundtrip_ok,
                    }),
                }
            }
        },
        "tp" => match rgx_fmt::tp::TpFile::parse(&raw) {
            Err(e) if e.starts_with("blank") => FileReport {
                kind,
                ext,
                outcome: FileOutcome::TpBlank,
                issues: Vec::new(),
                summary: serde_json::json!({
                    "instructions": 0,
                    "positions": 0,
                    "blank": true,
                    "byte_bad": 0,
                }),
            },
            Err(e) => FileReport {
                kind,
                ext,
                outcome: FileOutcome::TpParseError(e.to_string()),
                issues: vec![format!(".tp 解析失败：{e}")],
                summary: serde_json::json!({
                    "instructions": 0,
                    "positions": 0,
                    "blank": false,
                    "byte_bad": 0,
                }),
            },
            Ok(tp) => {
                let mut issues = Vec::new();
                let positions = tp.positions.len();
                for p in &tp.positions {
                    let diffs = p.verify_bytes();
                    if !diffs.is_empty() {
                        issues.push(format!(
                            "P[{}] 字节验证 {} 处：{}",
                            p.index,
                            diffs.len(),
                            diffs[0]
                        ));
                    }
                }
                let byte_bad = issues.len();
                FileReport {
                    kind,
                    ext,
                    outcome: FileOutcome::Tp {
                        instructions: tp.instructions.len(),
                        positions,
                    },
                    issues,
                    summary: serde_json::json!({
                        "instructions": tp.instructions.len(),
                        "positions": positions,
                        "blank": false,
                        "byte_bad": byte_bad,
                    }),
                }
            }
        },
        "sv" => match rgx_fmt::sv::SvFile::parse(&raw) {
            Err(e) => FileReport {
                kind,
                ext,
                outcome: FileOutcome::SvParseError(e.to_string()),
                issues: vec![format!(".sv 解析失败：{e}")],
                summary: serde_json::json!({"types": 0}),
            },
            Ok(sv) => FileReport {
                kind,
                ext,
                outcome: FileOutcome::Sv {
                    types: sv.types.len(),
                },
                issues: Vec::new(),
                summary: serde_json::json!({"types": sv.types.len()}),
            },
        },
        _ => FileReport {
            kind,
            ext,
            outcome: FileOutcome::Unsupported,
            issues: Vec::new(),
            summary: serde_json::Value::Null,
        },
    }
}

/// 单文件检查（拖放单个 .ls/.tp/.sv 时）。
fn scan_file(f: &Path) -> ExitCode {
    let report = scan_file_data(f);
    match &report.outcome {
        FileOutcome::ReadError(e) => {
            println!("✗ 读取失败 {}：{e}", f.display());
            return ExitCode::FAILURE;
        }
        FileOutcome::Unsupported => {
            println!(
                "  不支持的文件类型：.{}（支持 .ls / .tp / .sv）",
                report.ext
            );
            return ExitCode::from(2);
        }
        _ => {}
    }
    println!("检查：{}", f.display());
    match &report.outcome {
        FileOutcome::LsParseError(e) => {
            println!("  ✗ 不是可解析的 .ls 程序：{e}");
            ExitCode::FAILURE
        }
        FileOutcome::Ls {
            statements,
            motions,
            positions,
        } => {
            for i in &report.issues {
                println!("  ✗ {i}");
            }
            println!("  ✓ 程序解析 OK：语句 {statements} / 运动 {motions} / 位置 {positions}");
            verdict(report.issues.len())
        }
        FileOutcome::TpParseError(e) => {
            println!("  ✗ .tp 解析失败：{e}");
            ExitCode::FAILURE
        }
        FileOutcome::TpBlank => {
            println!("  – 空白 .tp（全 0xFF），无可检查内容");
            ExitCode::SUCCESS
        }
        FileOutcome::Tp {
            instructions,
            positions,
        } => {
            for i in &report.issues {
                println!("  ✗ {i}");
            }
            println!("  ✓ .tp 解析 OK：指令 {instructions} / 位置 {positions}（字节验证）");
            verdict(report.issues.len())
        }
        FileOutcome::SvParseError(e) => {
            println!("  ✗ .sv 解析失败：{e}");
            ExitCode::FAILURE
        }
        FileOutcome::Sv { types } => {
            println!("  ✓ .sv 解析 OK：类型 {types}");
            ExitCode::SUCCESS
        }
        FileOutcome::ReadError(_) | FileOutcome::Unsupported => unreachable!(),
    }
}

/// 校验扫描路径：目录 / 普通文件；不支持的类型或读取失败直接返回可读错误。
fn classify_scan_path(path: &Path) -> Result<bool, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if meta.is_dir() {
        return Ok(true);
    }
    if !meta.is_file() {
        return Err(format!(
            "{} is neither a file nor a directory",
            path.display()
        ));
    }
    Ok(false)
}

/// 单文件 `rgx/scan/v0.1` JSON 构造函数（CLI --json 与 MCP scan 共用唯一来源）。
fn scan_file_json_value(path: &Path) -> Result<(serde_json::Value, i32), String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "ls" | "tp" | "sv") {
        return Err(format!(
            "{} 不支持的文件类型：.{ext}（支持 .ls / .tp / .sv）",
            path.display()
        ));
    }
    let report = scan_file_data(path);
    if let FileOutcome::ReadError(e) = &report.outcome {
        return Err(format!("cannot read {}: {e}", path.display()));
    }
    let ok = report.issues.is_empty();
    let exit_code = if ok { 0 } else { 1 };
    let value = serde_json::json!({
        "schema": "rgx/scan/v0.1",
        "path": path.display().to_string(),
        "mode": "file",
        "file": path.display().to_string(),
        "kind": report.kind,
        "verdict": if ok { "PASS" } else { "FAIL" },
        "exit_code": exit_code,
        "ok": ok,
        "issues": report.issues,
        "summary": report.summary,
    });
    Ok((value, exit_code))
}

/// 单文件 / 目录的 `--json` 入口：输入错误（路径不存在/不支持扩展名）走 rc2 且无 stdout。
fn scan_json_entry(path: &Path) -> ExitCode {
    let is_dir = match classify_scan_path(path) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("rgx scan: {msg}");
            return ExitCode::from(2);
        }
    };
    let (value, code) = if is_dir {
        match scan_dir_json_value(path) {
            Ok((v, c)) => (v, c),
            Err(msg) => {
                eprintln!("rgx scan: {msg}");
                return ExitCode::from(2);
            }
        }
    } else {
        match scan_file_json_value(path) {
            Ok((v, c)) => (v, c),
            Err(msg) => {
                eprintln!("rgx scan: {msg}");
                return ExitCode::from(2);
            }
        }
    };
    println!("{value}");
    ExitCode::from(code as u8)
}

/// MCP 工具 `scan` 的 schema（备份保真扫描，与 CLI `rgx scan --json` 同源同口径）。
pub(crate) fn scan_tool_spec() -> serde_json::Value {
    serde_json::json!({
        "name": "scan",
        "description": "备份保真扫描（等价 `rgx scan <file|dir> --json`，schema `rgx/scan/v0.1`）：扫描 `.ls/.tp/.sv` 解析保真与字节验证、同名对计数，返回全量 issues（不截断）与 PASS/FAIL verdict；目录模式 notes 点名跳过的非程序 `.ls` 路径，零可解析 `.ls` 程序的目录判 FAIL；输入错误（不存在/不支持扩展名/读取失败）返回 isError=true 且不产生半份报告。只读、不写盘、不联网、不碰控制器。",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string", "description": "文件（.ls/.tp/.sv）或目录路径"}
        }, "required": ["path"]}
    })
}

/// MCP 工具 `scan` 的调用入口：复用 CLI 同一套扫描与 JSON 构造，不产生半份报告。
pub(crate) fn tool_scan(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing 'path' (string)".to_string())?;
    let p = Path::new(path);
    let is_dir = classify_scan_path(p).map_err(|e| format!("rgx scan: {e}"))?;
    let (value, _code) = if is_dir {
        scan_dir_json_value(p).map_err(|e| format!("rgx scan: {e}"))?
    } else {
        scan_file_json_value(p).map_err(|e| format!("rgx scan: {e}"))?
    };
    Ok(value)
}

fn verdict(issues: usize) -> ExitCode {
    if issues == 0 {
        println!("结果：✓ 通过");
        ExitCode::SUCCESS
    } else {
        println!("结果：✗ 发现 {issues} 处问题");
        ExitCode::FAILURE
    }
}

/// 目录扫描的结构化结果（文本与 --json 共用）。
struct DirReport {
    issues: Vec<String>,
    notes: Vec<String>,
    ls_files: usize,
    ls_programs: usize,
    ls_skipped_non_program: usize,
    motions: usize,
    positions: usize,
    tp_files: usize,
    tp_blank: usize,
    tp_positions_bad: usize,
    sv_files: usize,
    ls_tp_pairs: usize,
}

impl DirReport {
    /// 目录扫描的唯一判定入口：CLI 文本、`--json`、MCP `scan` 共用。
    ///
    /// 既有坏项（`issues` 非空）→ FAIL；另外目录中没有任何成功解析的 `.ls` 程序、
    /// 只有被跳过的非程序 `.ls`（`ls_programs == 0 && ls_skipped_non_program > 0`）
    /// 同样 FAIL，与单文件坏 `.ls` 同口径，不允许 0 程序目录假 PASS。
    fn is_pass(&self) -> bool {
        self.issues.is_empty() && !(self.ls_programs == 0 && self.ls_skipped_non_program > 0)
    }
}

/// 递归收集目录下所有非目录路径（跟随 symlink，用 canonical 目录集合防环/防重复）。
///
/// 与 `check::walk_program_dir` 同口径：环/重复目录写入 `notes` 并跳过；
/// 解析或读取目录失败写入 `issues`（调用方据此判 FAIL，不静默假绿）。
fn walk_dir_collect(
    root: &Path,
    files: &mut Vec<std::path::PathBuf>,
    notes: &mut Vec<String>,
    issues: &mut Vec<String>,
) {
    let mut visited: std::collections::HashSet<std::path::PathBuf> =
        std::collections::HashSet::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let canon = match std::fs::canonicalize(&d) {
            Ok(c) => c,
            Err(e) => {
                issues.push(format!("{}: cannot resolve dir: {e}", d.display()));
                continue;
            }
        };
        if !visited.insert(canon) {
            notes.push(format!(
                "skipped cyclic or duplicate directory: {}",
                d.display()
            ));
            continue;
        }
        let rd = match std::fs::read_dir(&d) {
            Ok(rd) => rd,
            Err(e) => {
                issues.push(format!("{}: cannot read dir: {e}", d.display()));
                continue;
            }
        };
        let mut children: Vec<std::path::PathBuf> = Vec::new();
        for entry in rd {
            match entry {
                Ok(e) => children.push(e.path()),
                Err(e) => issues.push(format!("{}: cannot read dir entry: {e}", d.display())),
            }
        }
        children.sort();
        // LIFO 栈：逆序压入以保持确定性的字典序展开。
        for p in children.into_iter().rev() {
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
}

/// 目录整扫：.ls 读写保真 / .tp 解析+位置字节验证 / .sv 解析，同名对计数。
fn scan_dir_data(root: &Path) -> DirReport {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut issues: Vec<String> = Vec::new();
    walk_dir_collect(root, &mut files, &mut notes, &mut issues);
    files.sort();
    let (mut ls_n, mut ls_prog, mut ls_skip, mut tp_n, mut tp_blank, mut sv_n) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut motions, mut positions, mut byte_bad) = (0usize, 0usize, 0usize);
    let mut stems: std::collections::BTreeSet<(String, String)> = std::collections::BTreeSet::new();
    for f in &files {
        let ext = f
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let dir = f
            .parent()
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "ls" => {
                ls_n += 1;
                stems.insert((dir.clone(), format!("{stem}.ls")));
                let raw = match std::fs::read(f) {
                    Ok(b) => b,
                    Err(e) => {
                        issues.push(format!("{}: read {e}", f.display()));
                        continue;
                    }
                };
                match rgx_fmt::ls::LsFile::parse_bytes(&raw) {
                    Err(_) => {
                        // 报警日志等非程序 .ls：保留跳过兼容意图，但路径必须显式可见。
                        ls_skip += 1;
                        notes.push(format!("skipped non-program .ls: {}", f.display()));
                    }
                    Ok(ls) => {
                        ls_prog += 1;
                        motions += ls
                            .statements
                            .iter()
                            .filter(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Motion(_)))
                            .count();
                        positions += ls.positions.len();
                        if ls.to_bytes() != &raw[..] {
                            issues.push(format!("{}: 字节往返不保真", f.display()));
                        }
                        if ls.pos_blocks_seen != ls.positions.len() {
                            issues.push(format!(
                                "{}: 位置块静默丢失 seen={} parsed={}",
                                f.display(),
                                ls.pos_blocks_seen,
                                ls.positions.len()
                            ));
                        }
                    }
                }
            }
            "tp" => {
                tp_n += 1;
                stems.insert((dir, format!("{stem}.tp")));
                let raw = match std::fs::read(f) {
                    Ok(b) => b,
                    Err(e) => {
                        issues.push(format!("{}: read {e}", f.display()));
                        continue;
                    }
                };
                match rgx_fmt::tp::TpFile::parse(&raw) {
                    Err(e) if e.starts_with("blank") => tp_blank += 1,
                    Err(e) => issues.push(format!("{}: 解析失败 {e}", f.display())),
                    Ok(tp) => {
                        for p in &tp.positions {
                            let diffs = p.verify_bytes();
                            if !diffs.is_empty() {
                                byte_bad += 1;
                                issues.push(format!(
                                    "{}: P[{}] 字节验证 {} 处（{}…）",
                                    f.display(),
                                    p.index,
                                    diffs.len(),
                                    diffs[0]
                                ));
                            }
                        }
                    }
                }
            }
            "sv" => {
                sv_n += 1;
                let raw = match std::fs::read(f) {
                    Ok(b) => b,
                    Err(e) => {
                        issues.push(format!("{}: read {e}", f.display()));
                        continue;
                    }
                };
                if let Err(e) = rgx_fmt::sv::SvFile::parse(&raw) {
                    issues.push(format!("{}: .sv 解析失败 {e}", f.display()));
                }
            }
            _ => {}
        }
    }
    let pairs = stems
        .iter()
        .filter(|(d, s)| {
            s.ends_with(".ls") && stems.contains(&(d.clone(), s.replace(".ls", ".tp")))
        })
        .count();
    if ls_prog == 0 && ls_skip > 0 {
        issues.push(format!(
            "目录中无可解析 .ls 程序（共 {ls_skip} 个非程序 .ls 被跳过）"
        ));
    }
    DirReport {
        issues,
        notes,
        ls_files: ls_n,
        ls_programs: ls_prog,
        ls_skipped_non_program: ls_skip,
        motions,
        positions,
        tp_files: tp_n,
        tp_blank,
        tp_positions_bad: byte_bad,
        sv_files: sv_n,
        ls_tp_pairs: pairs,
    }
}

fn scan_dir(root: &Path) -> ExitCode {
    let report = scan_dir_data(root);
    println!("扫描：{}", root.display());
    println!(
        "  .ls  文件 {}：程序 {} / 非程序跳过 {}，运动 {}，位置 {}",
        report.ls_files,
        report.ls_programs,
        report.ls_skipped_non_program,
        report.motions,
        report.positions
    );
    println!(
        "  .tp  文件 {}：空白 {}，位置字节验证坏 {}",
        report.tp_files, report.tp_blank, report.tp_positions_bad
    );
    println!("  .sv  文件 {}", report.sv_files);
    println!(
        "  同名 .ls/.tp 对 {}（字段级对拍需 oracle 环境，本模式只做解析保真）",
        report.ls_tp_pairs
    );
    for n in &report.notes {
        println!("  note: {n}");
    }
    for i in report.issues.iter().take(20) {
        println!("  ✗ {i}");
    }
    if report.issues.len() > 20 {
        println!("  ……（其余 {} 处省略）", report.issues.len() - 20);
    }
    if report.is_pass() {
        println!("结果：✓ 全部通过");
        ExitCode::SUCCESS
    } else {
        println!("结果：✗ 发现 {} 处问题", report.issues.len());
        ExitCode::FAILURE
    }
}

/// 目录 `rgx/scan/v0.1` JSON 构造函数（全量 issues 不截断，CLI --json 与 MCP scan 共用）。
fn scan_dir_json_value(root: &Path) -> Result<(serde_json::Value, i32), String> {
    let report = scan_dir_data(root);
    let ok = report.is_pass();
    let exit_code = if ok { 0 } else { 1 };
    let issues_count = report.issues.len();
    let value = serde_json::json!({
        "schema": "rgx/scan/v0.1",
        "path": root.display().to_string(),
        "mode": "dir",
        "verdict": if ok { "PASS" } else { "FAIL" },
        "exit_code": exit_code,
        "ok": ok,
        "issues": report.issues,
        "notes": report.notes,
        "summary": {
            "ls_files": report.ls_files,
            "ls_programs": report.ls_programs,
            "ls_skipped_non_program": report.ls_skipped_non_program,
            "motions": report.motions,
            "positions": report.positions,
            "tp_files": report.tp_files,
            "tp_blank": report.tp_blank,
            "tp_positions_bad": report.tp_positions_bad,
            "sv_files": report.sv_files,
            "ls_tp_pairs": report.ls_tp_pairs,
            "issues_count": issues_count,
        },
    });
    Ok((value, exit_code))
}

fn load_report(path: &Path) -> Result<golden::GoldenReport, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    golden::parse(&text)
}

fn golden_validate(path: &Path) -> ExitCode {
    match load_report(path).and_then(|r| r.validate().map(|_| r).map_err(|errs| errs.join("\n"))) {
        Ok(r) => {
            println!(
                "OK {} ({} samples, cycle {:.3}s)",
                r.program,
                r.samples.len(),
                r.profiler.total_s
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("INVALID {path}: {e}", path = path.display());
            ExitCode::FAILURE
        }
    }
}

/// 位置容差参数：必须是有限且非负的浮点数；非法 token/NaN/inf/负数都是参数错误（exit 2）。
fn parse_tol_arg(name: &str, raw: &str) -> Result<f64, String> {
    let v = raw
        .parse::<f64>()
        .map_err(|_| format!("invalid {name} '{raw}': must be a finite number >= 0"))?;
    if !v.is_finite() {
        return Err(format!("invalid {name} '{raw}': must be a finite number"));
    }
    if v < 0.0 {
        return Err(format!("invalid {name} '{raw}': must be >= 0"));
    }
    Ok(v)
}

fn golden_diff(a_path: &Path, b_path: &Path, tol_args: &[&str]) -> ExitCode {
    // 默认容差 = P0 轮询采集口径（4Hz 弦插值误差 ~0.5°，墙钟节拍 ±0.3s 噪声）。
    // P3 引擎对拍口径（0.1°/7%）用显式参数传入。
    let mut tol = DiffTolerances {
        joint_deg: 0.5,
        cycle_pct: 15.0,
        max_gap_ms: 250,
    };
    // 参数：前两个位置参数仍是 (joint_tol_deg, cycle_tol_pct)；`--model M` 开启
    // TCP 级对比（G3.2 口径），`--tcp-gate` 才把 TCP 偏差计入判据。
    let mut positional: Vec<&str> = Vec::new();
    let mut model_spec: Option<&str> = None;
    let mut tcp_gate = false;
    let mut i = 0usize;
    while i < tol_args.len() {
        match tol_args[i] {
            "--model" | "-m" => {
                i += 1;
                match tol_args.get(i) {
                    Some(v) => model_spec = Some(v),
                    None => {
                        eprintln!("--model needs a value (label or .def path)");
                        return ExitCode::from(2);
                    }
                }
            }
            "--tcp-gate" => tcp_gate = true,
            other => positional.push(other),
        }
        i += 1;
    }
    if let Some(raw) = positional.first() {
        match parse_tol_arg("joint_tol_deg", raw) {
            Ok(v) => tol.joint_deg = v,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(raw) = positional.get(1) {
        match parse_tol_arg("cycle_tol_pct", raw) {
            Ok(v) => tol.cycle_pct = v,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(extra) = positional.get(2) {
        eprintln!(
            "golden diff: unexpected extra positional argument {extra:?} (expected up to two tolerances)"
        );
        return ExitCode::from(2);
    }
    if tcp_gate && model_spec.is_none() {
        eprintln!(
            "--tcp-gate requires --model <label|def> (refuse silently skipping the TCP gate)"
        );
        return ExitCode::from(2);
    }
    let (a, b) = match (load_report(a_path), load_report(b_path)) {
        (Ok(a), Ok(b)) => (a, b),
        (ra, rb) => {
            if let Err(e) = ra {
                eprintln!("INVALID {}: {e}", a_path.display());
            }
            if let Err(e) = rb {
                eprintln!("INVALID {}: {e}", b_path.display());
            }
            return ExitCode::FAILURE;
        }
    };
    // 进入比较前统一做结构校验：坏 schema/空样本/非严格递增 t_ms/负 profiler 等
    // 一律走现有 INVALID 错误路径，不产生半份结论，绝不输出 DIFF CLEAN。
    let mut invalid = false;
    for (path, report) in [(a_path, &a), (b_path, &b)] {
        if let Err(errs) = report.validate() {
            eprintln!("INVALID {}: {}", path.display(), errs.join("; "));
            invalid = true;
        }
    }
    if invalid {
        return ExitCode::FAILURE;
    }
    // 运动起始对齐：消除 RUN 派发延迟的相位差（幂等判据的前提）。
    let a = golden::rebase_to_onset(&a, 0.5);
    let b = golden::rebase_to_onset(&b, 0.5);
    let r = golden::diff_aligned(&a, &b, tol);
    println!(
        "samples_compared={} max_joint_dev={:.4}deg cycle_delta={:.2}% max_segment_delta={:.2}% (tol {}/{}%)",
        r.samples_compared,
        r.max_joint_dev_deg,
        r.cycle_delta_pct,
        r.max_segment_delta_pct,
        tol.joint_deg,
        tol.cycle_pct
    );
    for v in &r.violations {
        println!("VIOLATION {v}");
    }

    // TCP 级对比（可选）：把两份报告的关节序列过同一模型算 TCP，比位置/姿态。
    // 口径写明：按样本下标配对（时间栅格的插值对齐仍以关节角那条为准）；
    // FK 未与 ROBOGUIDE 校准，所以默认只报数，`--tcp-gate` 才计入判据。
    let mut tcp_dirty = false;
    let mut tcp_gate_error: Option<String> = None;
    if let Some(spec) = model_spec {
        let model = match kin_resolve_model(spec) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        };
        let ja: Vec<[f64; 6]> = a.samples.iter().map(|s| s.j_deg).collect();
        let jb: Vec<[f64; 6]> = b.samples.iter().map(|s| s.j_deg).collect();
        match rgx_kin::fk::tcp_deviation(&model, &ja, &jb) {
            Ok(d) => {
                println!(
                    "tcp model={} samples={} max_pos={:.4}mm median_pos={:.4}mm max_ori={:.4}deg worst=#{} (gate 1mm/0.1deg, calibrated=false)",
                    model.name,
                    d.samples,
                    d.max_pos_mm,
                    d.median_pos_mm,
                    d.max_ori_deg,
                    d.worst_index
                );
                if tcp_gate && (d.max_pos_mm > 1.0 || d.max_ori_deg > 0.1) {
                    println!(
                        "TCP VIOLATION max_pos={:.4}mm (门 1.0) max_ori={:.4}deg (门 0.1)",
                        d.max_pos_mm, d.max_ori_deg
                    );
                    tcp_dirty = true;
                }
                println!(
                    "note: TCP 对比按样本下标配对；FK 未校准（issue #2 S4），不加 --tcp-gate 时不计入判据"
                );
            }
            Err(e) => {
                if tcp_gate {
                    println!("TCP VIOLATION tcp compare failed: {e}");
                    tcp_gate_error = Some(e.to_string());
                } else {
                    println!("tcp compare skipped: {e}");
                }
            }
        }
    }

    if r.is_clean() && !tcp_dirty && tcp_gate_error.is_none() {
        println!("DIFF CLEAN");
        ExitCode::SUCCESS
    } else {
        let reason = if !r.is_clean() {
            format!("{} violations", r.violations.len())
        } else if let Some(e) = tcp_gate_error {
            format!("tcp gate failed: {e}")
        } else {
            "tcp violation".to_string()
        };
        println!("DIFF DIRTY ({reason})");
        ExitCode::FAILURE
    }
}

/// `golden selfcheck <files-or-dirs...>` — G1.5 的 0 宣证：差分管道自洽性。
/// 逐报告两条机器判据，必须恰好零偏差：
/// ① 自差分 `diff(r, r) = 0`；② 中点加密自差分 `diff(r, refine(r)) = 0`
/// （原采样是加密序列的结点，任何非零偏差都是管道自己造的）。
fn golden_selfcheck(args: &[&str]) -> ExitCode {
    if args.is_empty() {
        eprintln!("usage: rgx golden selfcheck <report.json | dir>...");
        return ExitCode::from(2);
    }
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for a in args {
        let p = Path::new(a);
        if p.is_dir() {
            let mut ents: Vec<std::path::PathBuf> = std::fs::read_dir(p)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| e.path())
                        .filter(|x| {
                            x.extension()
                                .map(|e| e.eq_ignore_ascii_case("json"))
                                .unwrap_or(false)
                        })
                        .collect()
                })
                .unwrap_or_default();
            ents.sort();
            files.extend(ents);
        } else {
            files.push(p.to_path_buf());
        }
    }
    let tol = rgx_drive::golden::DiffTolerances::default();
    let (mut total, mut ok, mut invalid, mut shown) = (0usize, 0usize, 0usize, 0usize);
    for f in &files {
        total += 1;
        let rep = match load_report(f) {
            Ok(r) => r,
            Err(e) => {
                if shown < 20 {
                    println!("FAIL {}: {e}", f.display());
                    shown += 1;
                }
                continue;
            }
        };
        // 前置 validate：坏数据（空样本等）判 INVALID，不算 0 宣证失败
        if let Err(errs) = rep.validate() {
            invalid += 1;
            if shown < 20 {
                println!("INVALID {}: {}", f.display(), errs.join("; "));
                shown += 1;
            }
            continue;
        }
        let refined = golden::refine_with_midpoints(&rep);
        let d1 = golden::diff_aligned(&rep, &rep, tol);
        let d2 = golden::diff_aligned(&rep, &refined, tol);
        let mut errs = Vec::new();
        if !d1.is_clean() || d1.max_joint_dev_deg != 0.0 {
            errs.push(format!(
                "self diff: dev {:.6} violations {:?}",
                d1.max_joint_dev_deg, d1.violations
            ));
        }
        if !d2.is_clean() || d2.max_joint_dev_deg != 0.0 {
            errs.push(format!(
                "refine diff: dev {:.6} violations {:?}",
                d2.max_joint_dev_deg, d2.violations
            ));
        }
        if errs.is_empty() {
            ok += 1;
        } else if shown < 20 {
            println!("FAIL {}", f.display());
            for e in &errs {
                println!("   {e}");
            }
            shown += 1;
        }
    }
    println!(
        "selfcheck reports={total} ok={ok} invalid={invalid} bad={}",
        total - ok - invalid
    );
    if total == 0 || ok < total {
        ExitCode::FAILURE
    } else {
        println!("SELFCHECK OK (0-宣证：差分管道零自造偏差)");
        ExitCode::SUCCESS
    }
}

fn collect_ls_files(
    dir: &Path,
    out: &mut Vec<std::path::PathBuf>,
    notes: &mut Vec<String>,
    failures: &mut Vec<String>,
) {
    let mut all = Vec::new();
    walk_dir_collect(dir, &mut all, notes, failures);
    for p in all {
        if p.extension()
            .map(|x| x.eq_ignore_ascii_case("ls"))
            .unwrap_or(false)
        {
            out.push(p);
        }
    }
}

fn fmt_roundtrip(path: &Path) -> ExitCode {
    let mut files = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    if path.is_dir() {
        collect_ls_files(path, &mut files, &mut notes, &mut failures);
        files.sort();
    } else {
        files.push(path.to_path_buf());
    }
    let (mut programs, mut skipped, mut motions, mut positions) = (0usize, 0usize, 0usize, 0usize);
    for f in &files {
        let text = match std::fs::read(f) {
            Ok(t) => t,
            Err(e) => {
                failures.push(format!("{}: read error {e}", f.display()));
                continue;
            }
        };
        match rgx_fmt::ls::LsFile::parse_bytes(&text) {
            Ok(ls) => {
                programs += 1;
                motions += ls
                    .statements
                    .iter()
                    .filter(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Motion(_)))
                    .count();
                positions += ls.positions.len();
                if ls.to_bytes() != &text[..] {
                    failures.push(format!("{}: byte round-trip mismatch", f.display()));
                }
            }
            Err(_) => {
                // 报警日志等非程序 .ls：保留跳过兼容意图，但路径必须显式可见。
                skipped += 1;
                notes.push(format!("skipped non-program .ls: {}", f.display()));
            }
        }
    }
    println!(
        "files={} programs={} skipped(non-program)={} motions={} positions={}",
        files.len(),
        programs,
        skipped,
        motions,
        positions
    );
    for n in &notes {
        println!("note: {n}");
    }
    for f in &failures {
        println!("FAIL {f}");
    }
    if programs == 0 && skipped > 0 {
        if path.is_dir() {
            println!("FAIL 目录中无可解析 .ls 程序（共 {skipped} 个非程序 .ls 被跳过）");
        } else {
            println!("FAIL 无可解析 .ls 程序（共 {skipped} 个非程序 .ls 被跳过）");
        }
    }
    if programs == 0 || !failures.is_empty() {
        ExitCode::FAILURE
    } else {
        println!("ROUNDTRIP OK");
        ExitCode::SUCCESS
    }
}

/// `fmt tpbody <tp>` — 逐位置记录打印原始体字节（布局勘定 / 字节验证用）。
fn fmt_tpbody(tp: &Path) -> ExitCode {
    let bytes = match std::fs::read(tp) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read {}: {e}", tp.display());
            return ExitCode::FAILURE;
        }
    };
    let f = match rgx_fmt::tp::TpFile::parse(&bytes) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("parse {}: {e}", tp.display());
            return ExitCode::FAILURE;
        }
    };
    println!("{} positions={}", f.name, f.positions.len());
    for p in &f.positions {
        println!(
            "P[{}] len={} uf={} ut={} cfg={:?} xyz={:?} gp2_j1={:?} e1={:?}",
            p.index,
            p.raw_body.len(),
            p.uf,
            p.ut,
            p.config,
            p.xyzwpr,
            p.gp2_j1,
            p.e1
        );
        for (i, chunk) in p.raw_body.chunks(16).enumerate() {
            let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
            println!("  {:04x}: {}", i * 16, hex.join(" "));
        }
    }
    ExitCode::SUCCESS
}

/// `fmt tpbytes <jsonl>` — 位置记录字节往返第二验证（oracle 不可判区的
/// 独立通道）：逐 .tp 解析全部位置，已建模字段重编码与原始体对撞。
fn fmt_tpbytes(jsonl: &Path) -> ExitCode {
    let text = match std::fs::read_to_string(jsonl) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("read {}: {e}", jsonl.display());
            return ExitCode::FAILURE;
        }
    };
    let (mut total, mut files, mut positions, mut bad_pos, mut bad_lines, mut shown, mut blank) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                bad_lines += 1;
                if shown < 20 {
                    println!("FAIL line {total}: bad json ({e})");
                    shown += 1;
                }
                continue;
            }
        };
        let tp_path = match v["tp_path"].as_str() {
            Some(p) => p,
            None => {
                bad_lines += 1;
                if shown < 20 {
                    println!("FAIL line {total}: missing tp_path");
                    shown += 1;
                }
                continue;
            }
        };
        if let Some(err) = v.get("error") {
            bad_lines += 1;
            if shown < 20 {
                println!("FAIL line {total} {tp_path}: error record ({err})");
                shown += 1;
            }
            continue;
        }
        let bytes = match std::fs::read(tp_path) {
            Ok(b) => b,
            Err(e) => {
                println!("FAIL {tp_path}: read {e}");
                bad_pos += 1;
                continue;
            }
        };
        let tp = match rgx_fmt::tp::TpFile::parse(&bytes) {
            Ok(t) => t,
            Err(e) if e.starts_with("blank") => {
                blank += 1;
                continue;
            }
            Err(e) => {
                println!("FAIL {tp_path}: parse {e}");
                bad_pos += 1;
                continue;
            }
        };
        files += 1;
        for p in &tp.positions {
            positions += 1;
            let diffs = p.verify_bytes();
            if !diffs.is_empty() {
                bad_pos += 1;
                if shown < 20 {
                    println!("FAIL {tp_path} P[{}] ({} diffs)", p.index, diffs.len());
                    for d in diffs.iter().take(4) {
                        println!("   {d}");
                    }
                    shown += 1;
                }
            }
        }
    }
    println!(
        "tp-files={files} positions={positions} bad={bad_pos} blank={blank} bad_lines={bad_lines}"
    );
    if files == 0 || bad_pos > 0 || bad_lines > 0 {
        ExitCode::FAILURE
    } else {
        println!("TPBYTES OK");
        ExitCode::SUCCESS
    }
}

fn fmt_tpcheck(jsonl: &Path) -> ExitCode {
    let text = match std::fs::read_to_string(jsonl) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("read {}: {e}", jsonl.display());
            return ExitCode::FAILURE;
        }
    };
    let (mut total, mut ok, mut deferred, mut blank, mut shown) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let tp_path = v["tp_path"].as_str().unwrap_or("?");
        if v.get("error").is_some() {
            continue;
        }
        let bytes = match std::fs::read(tp_path) {
            Ok(b) => b,
            Err(e) => {
                println!("FAIL {tp_path}: read {e}");
                continue;
            }
        };
        let tp = match rgx_fmt::tp::TpFile::parse(&bytes) {
            Ok(t) => t,
            Err(e) if e.starts_with("blank") => {
                blank += 1;
                continue;
            }
            Err(e) => {
                if shown < 20 {
                    println!("FAIL {tp_path}: parse {e}");
                    shown += 1;
                }
                continue;
            }
        };
        let decomp = v["decompiled_ls"].as_str().unwrap_or("");
        let ls = match rgx_fmt::ls::LsFile::parse_bytes(decomp.as_bytes()) {
            Ok(l) => l,
            Err(e) => {
                println!("FAIL {tp_path}: decompiled ls parse {e}");
                continue;
            }
        };
        let mut diffs = tp.crosscheck_vs_ls(&ls);
        let ins_meta = v["meta"]["instructionCount"].as_u64().unwrap_or(0) as usize;
        if tp.instructions.len() != ins_meta {
            diffs.push(format!(
                "mismatch tp instr {} vs meta {ins_meta}",
                tp.instructions.len()
            ));
        }
        if diffs.is_empty() {
            ok += 1;
        } else if diffs
            .iter()
            .all(|d| d.starts_with("deferred") || d.starts_with("info"))
        {
            ok += 1;
            deferred += 1;
        } else if shown < 20 {
            println!("FAIL {tp_path} ({} diffs)", diffs.len());
            for d in diffs.iter().take(5) {
                println!("   {d}");
            }
            shown += 1;
        }
    }
    println!(
        "tp-pairs={total} ok={ok} (deferred={deferred} blank={blank}) mismatch={}",
        total - ok - blank
    );
    if total == 0 || ok + blank < total {
        ExitCode::FAILURE
    } else {
        println!("TPCHECK OK");
        ExitCode::SUCCESS
    }
}

fn fmt_crosscheck(jsonl: &Path, report: Option<&Path>) -> ExitCode {
    let text = match std::fs::read_to_string(jsonl) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("read {}: {e}", jsonl.display());
            return ExitCode::FAILURE;
        }
    };
    let (mut total, mut ok, mut shown, mut deferred) = (0usize, 0usize, 0usize, 0usize);
    let mut records: Vec<serde_json::Value> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                println!("FAIL json parse: {e}");
                continue;
            }
        };
        let ls_path = v["ls_path"].as_str().unwrap_or("?");
        let mut record = |verdict: &str, diffs: &[String]| {
            if report.is_some() {
                records.push(serde_json::json!({
                    "ls_path": ls_path,
                    "verdict": verdict,
                    "diffs": diffs,
                }));
            }
        };
        if let Some(err) = v["error"].as_str() {
            if shown < 30 {
                println!("FAIL {ls_path}: decompile error {err}");
                shown += 1;
            }
            record("decompile-error", &[format!("decompile error {err}")]);
            continue;
        }
        let native = match std::fs::read(ls_path) {
            Ok(b) => b,
            Err(e) => {
                println!("FAIL {ls_path}: read {e}");
                record("read-error", &[format!("read {e}")]);
                continue;
            }
        };
        let decomp = v["decompiled_ls"].as_str().unwrap_or("").as_bytes();
        let (a, b) = match (
            rgx_fmt::ls::LsFile::parse_bytes(&native),
            rgx_fmt::ls::LsFile::parse_bytes(decomp),
        ) {
            (Ok(a), Ok(b)) => (a, b),
            (ra, rb) => {
                let (ea, eb) = (ra.err().unwrap_or_default(), rb.err().unwrap_or_default());
                if shown < 30 {
                    println!("FAIL {ls_path}: parse {ea} / {eb}");
                    shown += 1;
                }
                record("parse-error", &[format!("parse {ea} / {eb}")]);
                continue;
            }
        };
        let mut diffs = rgx_fmt::ls::crosscheck_fields(&a, &b);
        // 反编译侧自带 meta 计数对账（rgx-fmt vs tpLs 内部一致性）
        let ins = v["meta"]["instructionCount"].as_u64().unwrap_or(0) as usize;
        let pos = v["meta"]["positionCount"].as_u64().unwrap_or(0) as usize;
        if b.statements.len() != ins {
            diffs.push(format!(
                "decompiled statement count {} vs meta {ins}",
                b.statements.len()
            ));
        }
        if b.pos_blocks_seen != pos {
            diffs.push(format!(
                "decompiled pos seen {} vs meta {pos}",
                b.pos_blocks_seen
            ));
        }
        if diffs.is_empty() {
            ok += 1;
            record("ok", &diffs);
        } else if diffs
            .iter()
            .all(|d| d.starts_with("deferred") || d.starts_with("info"))
        {
            ok += 1;
            deferred += 1;
            record("deferred", &diffs);
        } else {
            if shown < 30 {
                println!("FAIL {ls_path} ({} diffs)", diffs.len());
                for d in diffs.iter().take(6) {
                    println!("   {d}");
                }
                shown += 1;
            }
            record("mismatch", &diffs);
        }
    }
    if let Some(r) = report {
        let mut body = String::new();
        for rec in &records {
            body.push_str(&rec.to_string());
            body.push('\n');
        }
        if let Err(e) = std::fs::write(r, body) {
            eprintln!("write report {}: {e}", r.display());
            return ExitCode::FAILURE;
        }
    }
    println!(
        "pairs={total} ok={ok} (of which deferred={deferred}) mismatch={}",
        total - ok
    );
    if total == 0 || ok < total {
        ExitCode::FAILURE
    } else {
        println!("CROSSCHECK OK");
        ExitCode::SUCCESS
    }
}

fn fmt_svcheck(sv_path: &Path, txt_path: &Path) -> ExitCode {
    let sv_bytes = match std::fs::read(sv_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read {}: {e}", sv_path.display());
            return ExitCode::FAILURE;
        }
    };
    let txt_bytes = match std::fs::read(txt_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("read {}: {e}", txt_path.display());
            return ExitCode::FAILURE;
        }
    };
    let sv = match rgx_fmt::sv::SvFile::parse(&sv_bytes) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("PARSE FAIL {}: {e}", sv_path.display());
            return ExitCode::FAILURE;
        }
    };
    // oracle 文本按字节 lossy 转串（GBK 内容两边同字节序列 mangling 一致，比较成立）。
    let txt = String::from_utf8_lossy(&txt_bytes).into_owned();
    let rep = rgx_fmt::sv::crosscheck_kconvars(&sv, &txt);
    for d in rep.diffs.iter().take(20) {
        println!("DIFF {d}");
    }
    for m in rep.missing.iter().take(20) {
        println!("MISSING {m}");
    }
    if !rep.diffs.is_empty() || !rep.missing.is_empty() {
        // 按记录分组统计（缺口定位用）
        use std::collections::BTreeMap;
        let mut groups: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for d in &rep.diffs {
            let rec = d
                .split('.')
                .next()
                .unwrap_or(d)
                .split('[')
                .next()
                .unwrap_or(d);
            groups.entry(rec.to_string()).or_default().0 += 1;
        }
        for m in &rep.missing {
            let rec = m
                .split('.')
                .next()
                .unwrap_or(m)
                .split('[')
                .next()
                .unwrap_or(m);
            groups.entry(rec.to_string()).or_default().1 += 1;
        }
        let mut v: Vec<_> = groups.into_iter().collect();
        v.sort_by_key(|(_, (d, m))| std::cmp::Reverse(*d.max(m)));
        for (rec, (d, m)) in v.iter().take(15) {
            println!("GROUP {rec}: diff={d} missing={m}");
        }
    }
    if !rep.absent_records.is_empty() {
        println!(
            "absent-records={} (kconvars defaults, not stored in binary)",
            rep.absent_records.len()
        );
    }
    println!(
        "svcheck {}: oracle-leaves={} match={} diff={} missing={} records={}",
        sv_path.display(),
        rep.oracle_leaves,
        rep.matched,
        rep.diffs.len(),
        rep.missing.len(),
        sv.records.len()
    );
    if rep.ok() {
        println!("SVCHECK OK");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

// ---------- kin：运动学模型与 FK（P3 线，挂载点 issue #2） ----------
//
// 口径真源：docs/kin-model.md。关节轴向与平行连杆尚未与 ROBOGUIDE 采样校准，
// 所以这里每条结果都带「未校准」字样；`--json` 里带 `"calibrated": false`，
// 便于 S4 的差分脚本程序化识别，而不是靠人读输出。

/// `kin models [filter]` — 列 ROBOGUIDE 机器人库里的 `*-3d.def` 及关节数。
fn kin_models(args: &[&str]) -> ExitCode {
    let dir = rgx_kin::model::robot_library_dir();
    let filter = args.first().map(|s| s.to_lowercase());
    let mut entries: Vec<std::path::PathBuf> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with("-3d.def"))
            })
            .collect(),
        Err(e) => {
            eprintln!("cannot read robot library {} ({e})", dir.display());
            eprintln!("  set RGX_ROBOT_LIB to the ROBOGUIDE 'Robot Library' dir");
            return ExitCode::FAILURE;
        }
    };
    entries.sort();
    let total = entries.len();
    let mut shown = 0usize;
    for path in &entries {
        let stem = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("<bad-name>")
            .to_string();
        if let Some(needle) = &filter
            && !stem.to_lowercase().contains(needle)
        {
            continue;
        }
        shown += 1;
        match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| {
                rgx_kin::model::parse_robot_def_with_variant(&t).map_err(|e| e.to_string())
            }) {
            Ok(parsed) => {
                let m = &parsed.model;
                // 多变体 def（如 P-700iA-15P 的 5 个 <RobotCadFile>）才非 "-"：
                // 说的是「本仓选了哪个变体」，不是「支持几个变体」。
                let variant = parsed.variant.as_ref().map(|v| v.to_string());
                println!(
                    "{stem:<26} joints={} parallel_link={} variant={}",
                    m.joint_count(),
                    if m.has_parallel_link() { "yes" } else { "no" },
                    variant.as_deref().unwrap_or("-")
                );
            }
            Err(e) => println!("{stem:<26} ! {e}"),
        }
    }
    println!("{shown}/{total} defs shown (library: {})", dir.display());
    if shown == 0 {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// `kin fk <model|def-path> [--j j1,j2,...,j6] [--json]` — 算一次 TCP。
/// 解析工具变换 JSON：`{"xyz": [x,y,z], "wpr": [w,p,r]}`。
///
/// 语义：**实测 TCP = FK 法兰 ∘ 工具变换**（法兰系里的刚体变换，
/// xyz 的单位 mm、wpr 的单位 deg）。真机采样里的 `xyzwpr_f2`
/// 可能是工具点（TCP）而非法兰——差一个固定偏置就能对齐。
pub(crate) fn parse_tool_transform(spec: &str) -> Result<rgx_kin::pose::Pose, String> {
    let text = std::fs::read_to_string(spec).map_err(|e| format!("cannot read {spec}: {e}"))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{spec}: not JSON: {e}"))?;
    let vec3 = |key: &str| -> Result<[f64; 3], String> {
        let arr = doc
            .get(key)
            .and_then(|v| v.as_array())
            .ok_or_else(|| format!("{spec}: needs \"xyz\": [x,y,z] and \"wpr\": [w,p,r]"))?;
        if arr.len() != 3 {
            return Err(format!(
                "{spec}: {key} must have 3 numbers (got {})",
                arr.len()
            ));
        }
        let mut out = [0.0f64; 3];
        for (i, item) in arr.iter().enumerate() {
            out[i] = item
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("{spec}: {key}[{i}] must be a finite number"))?;
        }
        Ok(out)
    };
    let xyz = vec3("xyz")?;
    let wpr = vec3("wpr")?;
    Ok(rgx_kin::pose::Pose::new(
        xyz[0], xyz[1], xyz[2], wpr[0], wpr[1], wpr[2],
    ))
}

/// `rgx kin fk [<model|def-path>] [--equiv <json>] [--j j1,..,j6] [--tool <json>] [--json]`
fn kin_fk(args: &[&str]) -> ExitCode {
    let mut model_arg: Option<&str> = None;
    let mut equiv_path: Option<String> = None;
    let mut joints_spec: Option<&str> = None;
    let mut tool_spec: Option<String> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--json" => json = true,
            "--equiv" => {
                i += 1;
                match args.get(i) {
                    Some(value) => equiv_path = Some(value.to_string()),
                    None => {
                        eprintln!("--equiv needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--j" | "-j" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    eprintln!("--j needs a value like 0,0,0,0,0,0");
                    return ExitCode::from(2);
                };
                joints_spec = Some(value);
            }
            "--tool" => {
                i += 1;
                match args.get(i) {
                    Some(value) => tool_spec = Some(value.to_string()),
                    None => {
                        eprintln!("--tool needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            other if !other.starts_with('-') && model_arg.is_none() => model_arg = Some(other),
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx kin fk [<model|def-path>] [--equiv <json>] [--j j1,..,j6] [--tool <json>] [--json]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    // 等效模型（标定反解）与厂商 def 链二选一：前者直接给 TCP，后者给法兰。
    if let Some(path) = equiv_path.as_deref() {
        if model_arg.is_some() {
            eprintln!("--equiv and a model argument are mutually exclusive");
            return ExitCode::from(2);
        }
        if tool_spec.is_some() {
            eprintln!(
                "--tool does not apply to --equiv (the equivalent model already predicts the TCP)"
            );
            return ExitCode::from(2);
        }
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let model = match rgx_kin::equiv::EquivModel::from_json(&text) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("INVALID {path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let joints = match joints_spec {
            Some(spec) => match parse_joint_list(spec) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            },
            None => vec![0.0; model.joint_count()],
        };
        let chain = match model.forward(&joints) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("FK FAILED {}: {e}", model.name);
                return ExitCode::FAILURE;
            }
        };
        let tcp = chain.tcp_pose();
        if json {
            let out = serde_json::json!({
                "model": model.name,
                "model_kind": "equivalent",
                "joints": model.joint_count(),
                "j_deg": joints,
                "tcp": {
                    "x": tcp.x, "y": tcp.y, "z": tcp.z,
                    "w": tcp.w, "p": tcp.p, "r": tcp.r,
                },
                "unmodeled": chain.unmodeled,
                "geometry": chain
                    .geometry
                    .iter()
                    .map(|(k, v)| serde_json::json!({ "name": k, "value": v }))
                    .collect::<Vec<_>>(),
                "calibrated": model.calibrated,
                "calibration_note": model.note.clone().unwrap_or_default(),
            });
            println!("{out}");
        } else {
            println!(
                "model : {}  (equivalent model, {} joints)",
                model.name,
                model.joint_count()
            );
            let joints_text: Vec<String> = joints.iter().map(|v| format!("{v:.3}")).collect();
            println!("joints: [{}] deg", joints_text.join(", "));
            println!(
                "tcp   : X={:.3} Y={:.3} Z={:.3}  W={:.3} P={:.3} R={:.3}",
                tcp.x, tcp.y, tcp.z, tcp.w, tcp.p, tcp.r
            );
            if let Some(note) = &model.note {
                println!("note  : {note}");
            }
            for item in &chain.unmodeled {
                println!("unmodeled: {item}");
            }
        }
        return ExitCode::SUCCESS;
    }

    let Some(model_arg) = model_arg else {
        eprintln!(
            "usage: rgx kin fk [<model|def-path>] [--equiv <json>] [--j j1,..,j6] [--tool <json>] [--json]"
        );
        return ExitCode::from(2);
    };

    let loaded = if model_arg.ends_with(".def") || Path::new(model_arg).is_file() {
        std::fs::read_to_string(model_arg)
            .map_err(|e| format!("read {model_arg}: {e}"))
            .and_then(|t| rgx_kin::model::parse_robot_def(&t).map_err(|e| e.to_string()))
    } else {
        rgx_kin::model::load_robot_def(model_arg).map_err(|e| e.to_string())
    };
    let model = match loaded {
        Ok(m) => m,
        Err(e) => {
            eprintln!("INVALID {model_arg}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let joints = match joints_spec {
        Some(spec) => match parse_joint_list_allow_nonfinite(spec) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => vec![0.0; model.joint_count()],
    };

    // def 链保留既有 FkError::NonFiniteJoint 口径（`FK FAILED ... joint JN is not finite`, rc=1）：
    // 解析层只拒非数字，非有限交给 `rgx_kin::fk::forward` 的输入守卫统一拒绝。
    let chain = match rgx_kin::fk::forward(&model, &joints) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("FK FAILED {}: {e}", model.name);
            return ExitCode::FAILURE;
        }
    };
    // 工具偏置：实测 TCP = FK 法兰 ∘ 工具变换（法兰系里的刚体变换）。
    let tool = match tool_spec.as_deref() {
        Some(spec) => match parse_tool_transform(spec) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let flange = chain.tcp_pose();
    let tcp = match tool {
        Some(t) => rgx_kin::pose::compose(&flange, &t),
        None => flange,
    };

    if json {
        let out = serde_json::json!({
            "model": model.name,
            "cad_file": model.cad_file,
            "joints": model.joint_count(),
            "parallel_link": model.has_parallel_link(),
            "j_deg": joints,
            "tcp": {
                "x": tcp.x, "y": tcp.y, "z": tcp.z,
                "w": tcp.w, "p": tcp.p, "r": tcp.r,
            },
            "flange": {
                "x": flange.x, "y": flange.y, "z": flange.z,
                "w": flange.w, "p": flange.p, "r": flange.r,
            },
            "tool": tool.map(|t| serde_json::json!({
                "xyz": [t.x, t.y, t.z],
                "wpr": [t.w, t.p, t.r],
            })),
            "geometry": chain.geometry.iter()
                .map(|(name, value)| serde_json::json!({"name": name, "value": value}))
                .collect::<Vec<_>>(),
            "unmodeled": chain.unmodeled,
            "calibrated": false,
            "calibration_note": "joint axis and parallel link not yet validated against ROBOGUIDE (issue #2 S4)",
        });
        println!("{out}");
    } else {
        println!(
            "model : {}  ({}, {} links, {} joints, parallel_link={})",
            model.name,
            model.cad_file,
            model.links.len(),
            model.joint_count(),
            if model.has_parallel_link() {
                "yes"
            } else {
                "no"
            }
        );
        let joints_text: Vec<String> = joints.iter().map(|v| format!("{v:.3}")).collect();
        println!("joints: [{}] deg", joints_text.join(", "));
        println!(
            "tcp   : X={:.3} Y={:.3} Z={:.3}  W={:.3} P={:.3} R={:.3}",
            tcp.x, tcp.y, tcp.z, tcp.w, tcp.p, tcp.r
        );
        println!("note  : kinematics NOT calibrated against ROBOGUIDE yet (issue #2 S4)");
        for item in &chain.unmodeled {
            println!("unmodeled: {item}");
        }
    }
    ExitCode::SUCCESS
}

/// 解析逗号分隔的有限数值列表（`--j` / `--pose` / `--seed` 共用）。
///
/// `str::parse::<f64>` 接受 `NaN`/`inf`/`1e999`（溢出成 ±Inf），必须在进入模型/求解前
/// 按 `is_finite()` 拒绝，并与 def 链 `FkError::NonFiniteJoint` 的 fail-closed 口径一致。
fn parse_finite_number_list(spec: &str, flag: &str) -> Result<Vec<f64>, String> {
    parse_number_list_inner(spec, flag, true)
}

fn parse_number_list_inner(
    spec: &str,
    flag: &str,
    reject_non_finite: bool,
) -> Result<Vec<f64>, String> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let value = part
            .parse::<f64>()
            .map_err(|_| format!("bad joint angle '{part}' in {flag} {spec}"))?;
        if reject_non_finite && !value.is_finite() {
            return Err(format!(
                "non-finite number '{part}' in {flag} {spec} (NaN or ±Inf rejected)"
            ));
        }
        out.push(value);
    }
    if out.is_empty() {
        return Err(format!("{flag} {spec} has no numbers"));
    }
    Ok(out)
}

/// 解析 `--j` 的逗号分隔关节角（度），拒绝非有限值。
fn parse_joint_list(spec: &str) -> Result<Vec<f64>, String> {
    parse_finite_number_list(spec, "--j")
}

/// 同 [`parse_joint_list`]，但允许非有限 token 流入模型层（由 `FkError::NonFiniteJoint` 拒绝）。
/// 仅用于 def 链：保留既有 `FK FAILED ... joint JN is not finite` + rc=1 口径。
fn parse_joint_list_allow_nonfinite(spec: &str) -> Result<Vec<f64>, String> {
    parse_number_list_inner(spec, "--j", false)
}

// ---------- kin trace：金标准关节角 → TCP 序列（S4 对拍的前半段） ----------

/// `kin trace <golden.json> [--model <label|def-path>] [--out file]`
///
/// 把金标准的关节角时间序列过一遍 FK，吐 JSONL（每行 `{t_ms, tcp{x,y,z,w,p,r}}`）。
/// 做完这步，S4 只剩「RG 侧 TCP 采样 + G3.1 比较」——那需要控制器时段。
fn kin_trace(golden_path: &Path, args: &[&str]) -> ExitCode {
    let mut model_spec: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--model" | "-m" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--model needs a value (golden robot_model label or a .def path)");
                    return ExitCode::from(2);
                };
                model_spec = Some(v);
            }
            "--out" | "-o" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--out needs a file path");
                    return ExitCode::from(2);
                };
                out_path = Some(v);
            }
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx kin trace <golden.json> [--model <label|def-path>] [--out <file>]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let report = match load_report(golden_path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("INVALID {}: {e}", golden_path.display());
            return ExitCode::FAILURE;
        }
    };

    let (model, resolved_from) = match model_spec {
        Some(spec) => match resolve_model(spec) {
            Ok(m) => (m, spec.to_string()),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        None => match resolve_model_by_label(&report.robot_model) {
            Ok((m, source)) => (m, source),
            Err(e) => {
                eprintln!(
                    "cannot resolve robot_model '{}' from the golden report: {e}",
                    report.robot_model
                );
                eprintln!("  pass --model <label|def-path> explicitly (see: rgx kin models)");
                return ExitCode::FAILURE;
            }
        },
    };

    let mut lines = String::new();
    let mut first: Option<rgx_kin::pose::Pose> = None;
    let mut last: Option<rgx_kin::pose::Pose> = None;
    for sample in &report.samples {
        let chain = match rgx_kin::fk::forward(&model, &sample.j_deg) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("FK FAILED at t_ms={}: {e}", sample.t_ms);
                return ExitCode::FAILURE;
            }
        };
        let tcp = chain.tcp_pose();
        if first.is_none() {
            first = Some(tcp);
        }
        last = Some(tcp);
        let row = serde_json::json!({
            "t_ms": sample.t_ms,
            "tcp": {
                "x": tcp.x, "y": tcp.y, "z": tcp.z,
                "w": tcp.w, "p": tcp.p, "r": tcp.r,
            },
        });
        lines.push_str(&row.to_string());
        lines.push('\n');
    }

    match out_path {
        Some(path) => {
            if let Err(e) = std::fs::write(path, &lines) {
                eprintln!("cannot write {path}: {e}");
                return ExitCode::FAILURE;
            }
            eprintln!("wrote {} samples to {path}", report.samples.len());
        }
        None => print!("{lines}"),
    }

    if let (Some(a), Some(b)) = (first, last) {
        eprintln!(
            "kin trace: program={} model={} ({resolved_from}) samples={} \
             tcp_first=({:.1}, {:.1}, {:.1}) tcp_last=({:.1}, {:.1}, {:.1})",
            report.program,
            model.name,
            report.samples.len(),
            a.x,
            a.y,
            a.z,
            b.x,
            b.y,
            b.z
        );
    }
    eprintln!(
        "note: kinematics NOT calibrated against ROBOGUIDE yet (issue #2 S4) — do not read as G3.1 evidence"
    );
    ExitCode::SUCCESS
}

/// `<name|path>` → 模型（名字走机器人库，`.def` 路径直接读）。
fn resolve_model(spec: &str) -> Result<rgx_kin::model::RobotModel, String> {
    if spec.ends_with(".def") || Path::new(spec).is_file() {
        return std::fs::read_to_string(spec)
            .map_err(|e| format!("read {spec}: {e}"))
            .and_then(|t| rgx_kin::model::parse_robot_def(&t).map_err(|e| e.to_string()));
    }
    rgx_kin::model::load_robot_def(spec).map_err(|e| e.to_string())
}

/// 金标准 `robot_model` 是采集 CLI 标签（`M-10iA/12`），按「只留字母数字」归一后
/// 在机器人库里找唯一匹配的 `*-3d.def`。
fn resolve_model_by_label(label: &str) -> Result<(rgx_kin::model::RobotModel, String), String> {
    let dir = rgx_kin::model::robot_library_dir();
    let key = normalize_label(label);
    let mut matches: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| {
            format!(
                "cannot read robot library {} ({e}); set RGX_ROBOT_LIB",
                dir.display()
            )
        })?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("-3d.def"))
        })
        .filter(|p| {
            let stem = p
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .trim_end_matches("-3d")
                .to_string();
            normalize_label(&stem) == key
        })
        .collect();
    matches.sort();
    match matches.as_slice() {
        [] => Err(format!("no def matches '{label}' in {}", dir.display())),
        [path] => {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("read {}: {e}", path.display()))?;
            let model = rgx_kin::model::parse_robot_def(&text).map_err(|e| e.to_string())?;
            Ok((model, path.display().to_string()))
        }
        many => Err(format!(
            "'{label}' is ambiguous ({} candidates: {}); pass --model explicitly",
            many.len(),
            many.iter()
                .filter_map(|p| p.file_stem().and_then(|n| n.to_str()))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// 标签归一：小写 + 只留 ASCII 字母数字（`M-10iA/12` → `m10ia12`）。
fn normalize_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

// ---------- kin traj：把运动指令列表采样成轨迹（P3 轨迹层 CLI） ----------

/// `kin traj <moves.json> [--dt ms] [--model <label|def>] [--out file] [--cnt stop|reject]`
///
/// 指令列表格式（合成夹具 `tests/fixtures/moves_synth.json` 即示例）：
/// `{"moves":[{"kind":"J","from":[..6],"to":[..6],"seconds":1.0,"term":"FINE"},
///            {"kind":"L","from":{xyz,wpr},"to":{...},"mm_per_s":100,"term":"FINE"},
///            {"kind":"C","from":{...},"via":{...},"to":{...},"mm_per_s":50,"term":"FINE"}]}`
fn kin_traj(spec: &Path, args: &[&str]) -> ExitCode {
    use rgx_kin::traj::CntPolicy;

    let mut dt_ms = 16.0_f64;
    let mut model_spec: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut cnt = CntPolicy::Reject;
    let mut assume_seconds: Option<f64> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--dt" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--dt needs milliseconds, e.g. --dt 16");
                    return ExitCode::from(2);
                };
                if !v.is_finite() || v <= 0.0 {
                    eprintln!("--dt must be a positive finite number of milliseconds (got {v})");
                    return ExitCode::from(2);
                }
                dt_ms = v;
            }
            "--model" | "-m" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--model needs a value (label or .def path)");
                    return ExitCode::from(2);
                };
                model_spec = Some(v);
            }
            "--out" | "-o" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--out needs a file path");
                    return ExitCode::from(2);
                };
                out_path = Some(v);
            }
            "--assume-seconds" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--assume-seconds needs a number (seconds per move)");
                    return ExitCode::from(2);
                };
                if !v.is_finite() || v <= 0.0 {
                    eprintln!(
                        "--assume-seconds must be a positive finite number of seconds (got {v})"
                    );
                    return ExitCode::from(2);
                }
                assume_seconds = Some(v);
            }
            "--cnt" => {
                i += 1;
                match args.get(i).copied() {
                    Some("stop") => cnt = CntPolicy::StopAtTarget,
                    Some("reject") => cnt = CntPolicy::Reject,
                    _ => {
                        eprintln!("--cnt takes 'stop' (按 FINE 采样并标记) or 'reject' (默认)");
                        return ExitCode::from(2);
                    }
                }
            }
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx kin traj <moves.json> [--dt ms] [--model <label|def>] \
                     [--out <file>] [--cnt stop|reject]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let model = match model_spec {
        Some(spec) => match kin_resolve_model(spec) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let (moves, notes, unresolved) = match load_moves(spec, assume_seconds, model.as_ref()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    for note in &notes {
        println!("note: {note}");
    }

    let dt_s = dt_ms / 1000.0;
    let mut lines = String::new();
    let mut total_s = 0.0;
    let mut total_samples = 0usize;
    for (idx, mv) in moves.iter().enumerate() {
        let samples = match mv.sample_with(model.as_ref(), dt_s, cnt) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("move {idx}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let dur = mv.duration_s().unwrap_or(0.0);
        total_s += dur;
        total_samples += samples.len();
        println!(
            "move {idx}: {} samples={} duration={:.3}s blend_ignored={}",
            move_label(mv),
            samples.len(),
            dur,
            samples.first().is_some_and(|s| s.blend_ignored)
        );
        if let (Some(a), Some(b)) = (
            samples.first().and_then(|s| s.tcp),
            samples.last().and_then(|s| s.tcp),
        ) {
            println!(
                "  tcp_from=({:.2}, {:.2}, {:.2}) tcp_to=({:.2}, {:.2}, {:.2})",
                a.x, a.y, a.z, b.x, b.y, b.z
            );
        }
        for s in &samples {
            let row = serde_json::json!({
                "move": idx,
                "t_s": s.t_s,
                "s": s.s,
                "tcp": s.tcp.map(|p| serde_json::json!({
                    "x": p.x, "y": p.y, "z": p.z, "w": p.w, "p": p.p, "r": p.r
                })),
                "joints": s.joints,
                "blend_ignored": s.blend_ignored,
            });
            lines.push_str(&row.to_string());
            lines.push('\n');
        }
    }

    match out_path {
        Some(path) => match std::fs::write(path, &lines) {
            Ok(()) => eprintln!("wrote {total_samples} samples to {path}"),
            Err(e) => {
                eprintln!("cannot write {path}: {e}");
                return ExitCode::FAILURE;
            }
        },
        None => print!("{lines}"),
    }
    println!(
        "traj: moves={} samples={} total={:.3}s dt={:.0}ms",
        moves.len(),
        total_samples,
        total_s,
        dt_ms
    );
    if model.is_some() {
        println!("note: J 运动的 TCP 由 FK 推出，运动学尚未与 ROBOGUIDE 校准（issue #2 S4）");
    }
    for u in &unresolved {
        let at = match u.line_no {
            Some(n) => format!("line {n}"),
            None => "line ?".to_string(),
        };
        println!("unresolved: {at}: {} ({})", u.raw, u.reason);
    }
    ExitCode::SUCCESS
}

fn move_label(mv: &rgx_kin::traj::Move) -> &'static str {
    match mv.segment {
        rgx_kin::traj::Segment::Joint { .. } => "J",
        rgx_kin::traj::Segment::Linear { .. } => "L",
        rgx_kin::traj::Segment::Circular { .. } => "C",
    }
}

fn parse_pose(v: &serde_json::Value) -> Result<rgx_kin::pose::Pose, String> {
    let required = |k: &str| -> Result<f64, String> {
        match v.get(k) {
            None | Some(serde_json::Value::Null) => Err(format!("missing '{k}'")),
            Some(x) => x
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("'{k}' must be a finite number")),
        }
    };
    let optional = |k: &str| -> Result<f64, String> {
        match v.get(k) {
            None | Some(serde_json::Value::Null) => Ok(0.0),
            Some(x) => x
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("'{k}' must be a finite number")),
        }
    };
    Ok(rgx_kin::pose::Pose::new(
        required("x")?,
        required("y")?,
        required("z")?,
        optional("w")?,
        optional("p")?,
        optional("r")?,
    ))
}

fn parse_joints(v: &serde_json::Value) -> Result<[f64; 6], String> {
    let arr = v.as_array().ok_or("joints must be an array of 6 numbers")?;
    if arr.len() != 6 {
        return Err(format!("joints needs 6 values, got {}", arr.len()));
    }
    let mut out = [0.0; 6];
    for (i, x) in arr.iter().enumerate() {
        out[i] = x
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("joint value {} must be a finite number", i))?;
    }
    Ok(out)
}

fn parse_moves(doc: &serde_json::Value) -> Result<Vec<rgx_kin::traj::Move>, String> {
    use rgx_kin::traj::{Move, Segment, Speed, Termination};

    let list = doc
        .get("moves")
        .and_then(|m| m.as_array())
        .ok_or("missing 'moves' array")?;
    let mut out = Vec::with_capacity(list.len());
    for (idx, m) in list.iter().enumerate() {
        let kind = m
            .get("kind")
            .and_then(|k| k.as_str())
            .ok_or("move needs 'kind'")?;
        let term = match m.get("term") {
            None | Some(serde_json::Value::Null) => Termination::Fine,
            Some(serde_json::Value::String(t)) => match t.as_str() {
                "FINE" | "fine" => Termination::Fine,
                other if other.len() > 3 && other.starts_with("CNT") => Termination::Cnt(
                    other[3..]
                        .parse::<u8>()
                        .map_err(|_| format!("bad CNT value '{other}'"))?,
                ),
                other => return Err(format!("move {idx}: unknown term '{other}'")),
            },
            Some(other) => {
                return Err(format!("move {idx}: 'term' must be a string (got {other})"));
            }
        };
        let opt_speed = |key: &str| -> Result<Option<f64>, String> {
            match m.get(key) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(v) => v
                    .as_f64()
                    .filter(|f| f.is_finite())
                    .map(Some)
                    .ok_or_else(|| format!("move {idx}: '{key}' must be a finite number")),
            }
        };
        let speed = match (opt_speed("seconds")?, opt_speed("mm_per_s")?) {
            (Some(d), None) => Speed::Seconds(d),
            (None, Some(v)) => Speed::MmPerSec(v),
            _ => {
                return Err(format!(
                    "move {idx}: need exactly one of 'seconds' / 'mm_per_s'"
                ));
            }
        };
        let segment = match kind {
            "J" => Segment::Joint {
                from: parse_joints(m.get("from").ok_or("J move needs 'from'")?)?,
                to: parse_joints(m.get("to").ok_or("J move needs 'to'")?)?,
            },
            "L" => Segment::Linear {
                from: parse_pose(m.get("from").ok_or("L move needs 'from'")?)?,
                to: parse_pose(m.get("to").ok_or("L move needs 'to'")?)?,
            },
            "C" => Segment::Circular {
                from: parse_pose(m.get("from").ok_or("C move needs 'from'")?)?,
                via: parse_pose(m.get("via").ok_or("C move needs 'via'")?)?,
                to: parse_pose(m.get("to").ok_or("C move needs 'to'")?)?,
            },
            other => return Err(format!("move {idx}: unknown kind '{other}'")),
        };
        out.push(Move {
            segment,
            speed,
            termination: term,
        });
    }
    if out.is_empty() {
        return Err("'moves' is empty".to_string());
    }
    Ok(out)
}

/// 模型解析：`<label|def-path>`（与 `kin fk` 同口径）。
fn kin_resolve_model(spec: &str) -> Result<rgx_kin::model::RobotModel, String> {
    if spec.ends_with(".def") || Path::new(spec).is_file() {
        return std::fs::read_to_string(spec)
            .map_err(|e| format!("read {spec}: {e}"))
            .and_then(|t| rgx_kin::model::parse_robot_def(&t).map_err(|e| e.to_string()));
    }
    rgx_kin::model::load_robot_def(spec).map_err(|e| e.to_string())
}

// ---------- `.ls` 程序 → 轨迹指令（P3「指令层」胶水） ----------
//
// rgx-fmt 已经把 `/MN` 的运动语句（类型/位置引用/速度/终止）与 `/POS` 的位置记录
// 都解析出来了；rgx-kin::traj 已经能吃运动指令。这里只做映射，不重复解析。
//
// 口径（不猜）：
// - 关节表示的位置 → J 运动；XYZWPR 表示 → L/C 运动。跨形态（J 到 XYZWPR、
//   L 到关节）需要 IK/FK 互转，**当前直接报错**，不编一个换算。
// - FANUC 的 `%` 速度与 `deg/sec` 需要速度包络（G3.3），默认报错；
//   真要跑通采样就显式给 `--assume-seconds <d>`（会在输出里写明是假设）。
// - 程序不来记录起点位姿：第一条运动的 `from` 取它自己的目标（零长度），并记一条说明。

/// `.ls` → 运动指令的转换结果（含必须让用户看见的口径说明）。
#[derive(Debug)]
struct LsMoves {
    moves: Vec<rgx_kin::traj::Move>,
    notes: Vec<String>,
    /// 因**取值在控制器**而无法定位目标的运动语句（`PR[n]` / `Tool_Offset`）。
    ///
    /// 这些不是解析失败：`.ls` 里根本没有那个值（`$PR` 在控制器）。
    /// 为什么**跳过而不是整程序报错**（2026-11-30 实测真实产线程序）：
    /// `PICK_MP01F.LS`（M-900iB/280L，13 条运动）里**只有第 1 条**用 `J PR[10]`，
    /// 剩下 12 条全都能算 —— 一条报错就把整个程序挡在门外，Agent 拿不到任何
    /// 可达性/碰撞结论，也就无法自己闭环。⇒ 跳过并**逐条列出**，
    /// 让“没算的部分”和“算了的部分”在报告里分得开（同 `rgx-geom` 的
    /// `frames_missing_link` 纪律：没算要说清）。
    unresolved: Vec<Unresolved>,
}

/// 一条「取值在控制器」而算不了的运动语句。
#[derive(Debug, Clone)]
struct Unresolved {
    /// 程序里的行号（`/MN` 段里的编号，未知时 `None`）。
    line_no: Option<u32>,
    /// 原文（两侧空白裁掉）。
    raw: String,
    /// 为什么算不了（`PR` 寄存器号 / 偏移类型）。
    reason: String,
}

/// `load_moves` 的返回：(运动段, notes, 被跳过的语句)。
type LoadedMoves = (Vec<rgx_kin::traj::Move>, Vec<String>, Vec<Unresolved>);

/// 前一条运动留下的末端状态。
#[derive(Clone, Copy)]
enum EndState {
    Joints([f64; 6]),
    Pose(rgx_kin::pose::Pose),
}

#[cfg(test)]
fn moves_from_ls(
    ls: &rgx_fmt::ls::LsFile,
    assume_seconds: Option<f64>,
    model: Option<&rgx_kin::model::RobotModel>,
    prs: Option<&rgx_fmt::va::PrTable>,
    frames: Option<&frames::FrameSet>,
) -> Result<LsMoves, String> {
    moves_from_ls_with_prepared(ls, assume_seconds, model, prs, frames, None)
}

/// 同上，但可复用调用方已构造的 [`PreparedModel`]（跨形态转换只构造一次，不再逐句重建）。
fn moves_from_ls_with_prepared(
    ls: &rgx_fmt::ls::LsFile,
    assume_seconds: Option<f64>,
    model: Option<&rgx_kin::model::RobotModel>,
    prs: Option<&rgx_fmt::va::PrTable>,
    frames: Option<&frames::FrameSet>,
    prepared: Option<&rgx_kin::fk::PreparedModel<'_>>,
) -> Result<LsMoves, String> {
    use rgx_fmt::ls::{MotionType, StatementKind};
    use rgx_kin::traj::{Move, Segment, Speed as MoveSpeed, Termination as MoveTerm};

    // 入口早拒（与 `program::sample_program_with_prepared` 同契约）：纯 J 段并不走 IK，
    // 原先只在 `try_ik!` 里校验 ⇒ 错配的 PreparedModel 或 `model=None, prepared=Some`
    // 会静默 Ok。这里在扫描任何语句前先核对所有权，非法组合一律 Err。
    if let Some(p) = prepared {
        match model {
            Some(m) if p.matches(m) => {}
            Some(m) => {
                return Err(format!(
                    "PreparedModel 与机型实例不匹配（{}）：必须用同一个 RobotModel 构造",
                    m.name
                ));
            }
            None => {
                return Err(
                    "传入了 PreparedModel 但 model 为 None：必须同时提供构造该 PreparedModel 的 RobotModel"
                        .to_string(),
                );
            }
        }
    }

    let mut by_index: std::collections::BTreeMap<u32, &rgx_fmt::ls::PosRecord> =
        std::collections::BTreeMap::new();
    for p in &ls.positions {
        by_index.insert(p.index, p);
    }

    // 会影响位姿但 .ls 里给不出数值的语句：CALL（子程序在别的文件）、
    // UTOOL_NUM/UFRAME_NUM（帧切换，帧定义在控制器）、PR（位置寄存器值不在 .ls）。
    let mut calls = 0usize;
    let mut frame_switches = 0usize;
    let mut conversions = 0usize; // FK/IK 跨形态转换次数（写进 notes）
    for st in &ls.statements {
        if let StatementKind::Other = st.kind {
            let raw_line = st.raw.to_ascii_uppercase();
            if raw_line.contains("CALL") {
                calls += 1;
            }
            if raw_line.contains("UTOOL_NUM") || raw_line.contains("UFRAME_NUM") {
                frame_switches += 1;
            }
        }
    }

    let mut moves = Vec::new();
    let mut notes = Vec::new();
    let mut unresolved: Vec<Unresolved> = Vec::new();
    let mut prev: Option<EndState> = None;
    let mut framed_positions = 0usize;
    // 帧表已应用 / 想应用但缺表 的条数（两者必须能分开报，不能合并成一句「未应用」）
    let mut frames_applied = 0usize;
    let mut frames_missing: Vec<(&'static str, u32)> = Vec::new();
    let mut pending_via: Option<rgx_fmt::ls::PosRef> = None;
    let mut assumed = 0usize;
    // 未给外部 prepared 时，第一次需要 IK 才构造一份，此后整份程序复用（纯 J/纯 FK 0 构造）。
    let mut owned_prepared: Option<rgx_kin::fk::PreparedModel<'_>> = None;

    for st in &ls.statements {
        let StatementKind::Motion(m) = &st.kind else {
            continue;
        };
        // 位置寄存器：`.ls` 里没有值（真身在控制器 `$PR`）。
        //
        // 若有 `--pr-table` 把控制器回读喂进来，PR 与 `P[n]` **完全等价** ⇒ 不再跳过；
        // 没喂表才跳过并逐条记账。
        //
        // 为什么这条以前一律跳过：那时本仓根本没有 PR 的输入入口（收端 0 行），
        // 交接面上却写成「阻塞在 roboguide-mcp」——实测 mcp 早就给得出可解析的
        // `.va` 块（`read_reg(n,'PR')`），缺的是本仓这半边。见 `rgx_fmt::va`。
        let pr_ref = m.pos_refs.iter().find(|r| r.reg).copied();
        if let Some(pr) = pr_ref {
            let usable = prs.and_then(|t| t.get(pr.index)).filter(|e| e.is_usable());
            if usable.is_none() {
                let why = match prs.and_then(|t| t.get(pr.index)) {
                    Some(_) => format!(
                        "位置寄存器 PR[{}] 在 --pr-table 里存在但**没有值**（控制器读出来是 \
                         Uninitialized）⇒ 不能当零位姿用",
                        pr.index
                    ),
                    None if prs.is_some() => format!(
                        "位置寄存器 PR[{}] 不在 --pr-table 里（该表没有这条）",
                        pr.index
                    ),
                    None => format!(
                        "位置寄存器 PR[{}] 的值在控制器（$PR），.ls 里没有数字 ⇒ \
                         给它 --pr-table <file> 就能算这一条",
                        pr.index
                    ),
                };
                unresolved.push(Unresolved {
                    line_no: stmts_line_no(st),
                    raw: st.raw.trim().to_string(),
                    reason: why,
                });
                // 圆弧续行状态不能跨过被跳过的语句继续生效
                pending_via = None;
                prev = None;
                continue;
            }
        }
        // 目标偏移（Tool_Offset/Offset 带 PR）会改位姿，偏移量同样拿不到 ⇒ 同样跳过。
        // T-04 起已识别形态拆进了 typed `options`（从 `rest` 消失）⇒ 两路都查：
        // typed 优先；`rest` 残段嗅探兜住未识别的偏移形态（宁可多跳过，
        // 不许把带偏移的位姿当真值算）。
        let tail = m.rest.to_ascii_uppercase();
        let has_offset = m.options.iter().any(|o| {
            matches!(
                o,
                rgx_fmt::ls::MotionOption::ToolOffset(_) | rgx_fmt::ls::MotionOption::Offset(_)
            )
        }) || tail.contains("TOOL_OFFSET")
            || tail.contains("OFFSET");
        if has_offset {
            unresolved.push(Unresolved {
                line_no: stmts_line_no(st),
                raw: st.raw.trim().to_string(),
                reason: "运动语句带偏移（Tool_Offset/Offset），偏移量来自 PR".to_string(),
            });
            pending_via = None;
            prev = None;
            continue;
        }

        // FANUC 的圆弧写成两行：`C P[3]` + `C P[4] speed term ;`。
        // 单独的 `C P[n]`（无速度）是 via 的续行，不是一条能采样的运动。
        let is_circle_continuation = matches!(m.motion, MotionType::Circle | MotionType::Arc)
            && m.pos_refs.len() == 1
            && matches!(&m.speed, rgx_fmt::ls::Speed::Other(s) if s.trim().is_empty());
        if is_circle_continuation {
            pending_via = Some(m.pos_refs[0]);
            continue;
        }

        // 速度口径
        let speed = match (&m.speed, m.motion) {
            (rgx_fmt::ls::Speed::Sec(d), _) => MoveSpeed::Seconds(*d),
            (
                rgx_fmt::ls::Speed::MmPerSec(v),
                MotionType::Linear | MotionType::Circle | MotionType::Arc,
            ) => MoveSpeed::MmPerSec(*v),
            (rgx_fmt::ls::Speed::MmPerSec(_), MotionType::Joint) => {
                return Err(format!(
                    "J 运动不接受 mm/sec（FANUC 侧是 % 口径）：{}",
                    st.raw.trim()
                ));
            }
            (other, _) => match assume_seconds {
                Some(d) => {
                    assumed += 1;
                    let _ = other;
                    MoveSpeed::Seconds(d)
                }
                None => {
                    return Err(format!(
                        "速度 {:?} 需要速度包络（G3.3）才能换算成时长；显示给 --assume-seconds <d> 可按每段固定时长采样（会在输出里标注是假设）：{}",
                        other,
                        st.raw.trim()
                    ));
                }
            },
        };

        // 终止类型
        let termination = match &m.termination {
            rgx_fmt::ls::Termination::Fine => MoveTerm::Fine,
            rgx_fmt::ls::Termination::Cnt(pct) => MoveTerm::Cnt(*pct),
            rgx_fmt::ls::Termination::Other(t) => {
                return Err(format!("未识别的终止类型 '{t}'：{}", st.raw.trim()));
            }
        };

        // 目标引用：普通运动取第 1 个引用；圆弧取 (via, to)，via 可能来自续行
        let (via_ref, to_ref) = match m.motion {
            MotionType::Circle | MotionType::Arc => {
                if let Some(v) = pending_via.take() {
                    let to = *m
                        .pos_refs
                        .first()
                        .ok_or_else(|| format!("圆弧语句缺少终点引用：{}", st.raw.trim()))?;
                    (Some(v), to)
                } else if m.pos_refs.len() >= 2 {
                    (Some(m.pos_refs[0]), m.pos_refs[1])
                } else {
                    return Err(format!(
                        "圆弧需要 (经由点, 终点) 两个引用，当前只有 1 个：{}",
                        st.raw.trim()
                    ));
                }
            }
            _ => (
                None,
                *m.pos_refs
                    .first()
                    .ok_or_else(|| format!("运动语句缺少目标位置引用：{}", st.raw.trim()))?,
            ),
        };
        let record_of = |r: rgx_fmt::ls::PosRef| -> Result<rgx_fmt::ls::PosRecord, String> {
            if r.reg {
                // PR：从表里还原成与 `P[n]` 同构的 PosRecord，让下游一行不用改。
                let e = prs
                    .and_then(|t| t.get(r.index))
                    .filter(|e| e.is_usable())
                    .ok_or_else(|| format!("位置寄存器 PR[{}] 没有可用值", r.index))?;
                return Ok(pr_to_record(e));
            }
            by_index.get(&r.index).map(|p| (*p).clone()).ok_or_else(|| {
                format!(
                    "位置 P[{}] 在 /POS 段里找不到（{}）",
                    r.index,
                    st.raw.trim()
                )
            })
        };
        let mut to_rec = record_of(to_ref)?;
        apply_pos_frames(
            &mut to_rec,
            frames,
            &mut framed_positions,
            &mut frames_applied,
            &mut frames_missing,
        );
        let to_rec = &to_rec;

        // 跨形态 IK 失败（位姿不可达/超限）**不中止整条链**：这恰恰是 `check`
        // 要报出来的结论。实测真实产线程序 `PICK_MP01F.LS`（280L）里
        // `P[6]=(3176.6,-515.7,1990.2)` 要求 3784mm 伸展，而 280L 的 def 链极限
        // 只有 ~3300mm ⇒ 两套模型（def + 等价）都解不出。一条不可达就把 13 条
        // 全丢掉，等于「体检报告因为一个病灶而整份作废」。
        // ⇒ 记进 `unresolved`（带 IK 的最好残差当证据）并继续下一条。
        macro_rules! try_ik {
            ($target:expr, $hint:expr) => {{
                let m = require_model(model, st.raw.trim(), "IK")?;
                let p: &rgx_kin::fk::PreparedModel<'_> = match prepared {
                    Some(p) => {
                        if !p.matches(m) {
                            return Err(format!(
                                "PreparedModel 与机型实例不匹配（{}）：必须用同一个 RobotModel 构造",
                                st.raw.trim()
                            ));
                        }
                        p
                    }
                    None => {
                        if owned_prepared.is_none() {
                            owned_prepared = Some(rgx_kin::fk::PreparedModel::new(m));
                        }
                        owned_prepared.as_ref().expect("prepared just built")
                    }
                };
                conversions += 1;
                match ik_joints_near(m, Some(p), $target, $hint) {
                    Ok(j) => j,
                    Err(e) => {
                        unresolved.push(Unresolved {
                            line_no: stmts_line_no(st),
                            raw: st.raw.trim().to_string(),
                            reason: format!("IK 反解不出目标位姿（{e}）"),
                        });
                        // 跳过的位置未知 ⇒ 下一段的起点也不能假定是它。
                        pending_via = None;
                        prev = None;
                        continue;
                    }
                }
            }};
        }

        let segment = match m.motion {
            MotionType::Joint => {
                // 目标关节：位置记录自带关节就直接用；只有 XYZWPR 时用 IK 转（目标位姿）。
                let to = match (to_rec.joints, to_rec.xyzwpr) {
                    (Some(j), _) => j,
                    (None, Some(p)) => try_ik!(&pose_of(&p), prev_hint(prev, [0.0; 6])),
                    (None, None) => {
                        return Err(format!("位置 P[{}] 既无关节也无 XYZWPR", to_rec.index));
                    }
                };
                // 起点关节：上一段是关节就直接用；停在笛卡尔就用 IK 反解（种子取本段目标，
                // 保证连续、不跳关节）。
                let from = match prev {
                    Some(EndState::Joints(j)) => j,
                    Some(EndState::Pose(p)) => try_ik!(&p, to),
                    None => {
                        notes.push(format!(
                            "第一条运动 {} 没有起点记录，按零长度处理（from = 目标）",
                            to_rec.index
                        ));
                        to
                    }
                };
                Segment::Joint { from, to }
            }
            MotionType::Linear => {
                let to = match (to_rec.xyzwpr, to_rec.joints) {
                    (Some(p), _) => pose_of(&p),
                    (None, Some(j)) => {
                        let m = require_model(model, st.raw.trim(), "FK")?;
                        conversions += 1;
                        fk_pose_of(m, &j, st.raw.trim())?
                    }
                    (None, None) => {
                        return Err(format!("位置 P[{}] 既无关节也无 XYZWPR", to_rec.index));
                    }
                };
                let from = match prev {
                    Some(EndState::Pose(p)) => p,
                    Some(EndState::Joints(j)) => {
                        let m = require_model(model, st.raw.trim(), "FK")?;
                        conversions += 1;
                        fk_pose_of(m, &j, st.raw.trim())?
                    }
                    None => {
                        notes.push(format!(
                            "第一条运动 P[{}] 没有起点记录，按零长度处理",
                            to_rec.index
                        ));
                        to
                    }
                };
                Segment::Linear { from, to }
            }
            MotionType::Circle | MotionType::Arc => {
                let via_ref =
                    via_ref.ok_or_else(|| format!("圆弧缺少经由点引用：{}", st.raw.trim()))?;
                let mut via_rec = record_of(via_ref)?;
                apply_pos_frames(
                    &mut via_rec,
                    frames,
                    &mut framed_positions,
                    &mut frames_applied,
                    &mut frames_missing,
                );
                let via_rec = &via_rec;
                // 经由点/终点都可能是关节表示 → 用 FK 转（圆弧本身不需要 IK）。
                let via = match (via_rec.xyzwpr, via_rec.joints) {
                    (Some(p), _) => pose_of(&p),
                    (None, Some(j)) => {
                        let m = require_model(model, st.raw.trim(), "FK")?;
                        conversions += 1;
                        fk_pose_of(m, &j, st.raw.trim())?
                    }
                    (None, None) => {
                        return Err(format!("经由点 P[{}] 既无关节也无 XYZWPR", via_rec.index));
                    }
                };
                let to = match (to_rec.xyzwpr, to_rec.joints) {
                    (Some(p), _) => pose_of(&p),
                    (None, Some(j)) => {
                        let m = require_model(model, st.raw.trim(), "FK")?;
                        conversions += 1;
                        fk_pose_of(m, &j, st.raw.trim())?
                    }
                    (None, None) => {
                        return Err(format!("圆弧终点 P[{}] 既无关节也无 XYZWPR", to_rec.index));
                    }
                };
                let from = match prev {
                    Some(EndState::Pose(p)) => p,
                    Some(EndState::Joints(j)) => {
                        let m = require_model(model, st.raw.trim(), "FK")?;
                        conversions += 1;
                        fk_pose_of(m, &j, st.raw.trim())?
                    }
                    None => {
                        notes.push(format!(
                            "第一条运动（圆弧到 P[{}]）没有起点记录",
                            to_rec.index
                        ));
                        via
                    }
                };
                Segment::Circular { from, via, to }
            }
        };

        // 记末端状态（供下一条用）
        prev = Some(if let Some(j) = to_rec.joints {
            EndState::Joints(j)
        } else if let Some(p) = to_rec.xyzwpr {
            EndState::Pose(pose_of(&p))
        } else {
            return Err(format!("位置 P[{}] 既无关节也无 XYZWPR", to_rec.index));
        });

        moves.push(Move {
            segment,
            speed,
            termination,
        });
    }

    if moves.is_empty() {
        return Err(format!(
            "程序 {} 的 /MN 里没有可采样的运动语句（J/L/C）",
            ls.program_name
        ));
    }
    if assumed > 0 {
        notes.push(format!(
            "{assumed} 条运动的速度用 --assume-seconds 假设成固定时长（不是控制器真实速度）"
        ));
    }
    if conversions > 0 {
        notes.push(format!(
            "{conversions} 处跨形态转换用 FK/IK 完成：解按「离上一段末端最近」选取（关节连续优先）；FANUC 构型串（N/F·U/D·T/B）尚未映射，FK 也未与 ROBOGUIDE 校准（issue #2 S4）"
        ));
    }
    if calls > 0 {
        notes.push(format!(
            "{calls} 条 CALL 子程序未展开（子程序在别的 .ls 里）⇒ 采样到的轨迹不完整"
        ));
    }
    // 帧表：**已应用**与**缺表**必须分开说 —— 合并成一句「未应用」会让
    // 「本来是零帧所以不用应用」和「缺表所以没法应用」看起来一样。
    if frames_applied > 0 {
        notes.push(format!(
            "{frames_applied} 个位置记录了非零 UF/UT：已按 --frames 表换算到基座系（用户系 ⇒ 基座系 `p_base = UF ∘ p_user`；工具点 ⇒ 法兰 `p_tcp ∘ T⁻¹`）"
        ));
    }
    if !frames_missing.is_empty() {
        let list: Vec<String> = frames_missing
            .iter()
            .map(|(which, i)| format!("{which}[{i}]"))
            .collect();
        notes.push(format!(
            "**{} 个帧在 --frames 表里不存在**：{} ⇒ 这些位置仍按原始 XYZWPR 采样、             **未应用**帧变换（缺表时不当零帧处理：那样等于把「不知道」当成「没影响」）",
            frames_missing.len(),
            list.join("、")
        ));
    }
    // 既没应用、也没缺表、但确实有非零 UF/UT ⇒ 那是没给 --frames
    if framed_positions > 0 && frames_applied == 0 && frames_missing.is_empty() {
        notes.push(format!(
            "{framed_positions} 个位置记录了非零 UF/UT：当前按原始 XYZWPR 采样，未应用用户/工具帧             （需要 --frames 表：`$MNUFRAME`/`$MNUTOOL` 回读，见 rgx check 的用法）"
        ));
    }
    if frame_switches > 0 && framed_positions == 0 {
        notes.push(format!(
            "程序里有 {frame_switches} 处 UTOOL_NUM/UFRAME_NUM 切换，但位置记录都是 UF0/UT0"
        ));
    }
    // 被跳过的语句必须**逐条**报出来（没算的部分不许默不作声）。
    if !unresolved.is_empty() {
        let mut lines = String::new();
        for u in &unresolved {
            let at = match u.line_no {
                Some(n) => format!("第 {n} 行"),
                None => "（行号未知）".to_string(),
            };
            lines.push_str(&format!("\n  · {at}：{}（{}）", u.raw, u.reason));
        }
        notes.push(format!(
            "**{} 条运动语句被跳过**——取值在控制器（PR/偏移），.ls 里没有数字 ⇒ \
             它们的目标位置未知，轨迹在跳过的位置前后**不连续**（本报告的可达性/碰撞结论 \
             只覆盖剩下 {} 条）：{lines}",
            unresolved.len(),
            moves.len()
        ));
    }
    Ok(LsMoves {
        moves,
        notes,
        unresolved,
    })
}

/// 跨形态转换需要模型；没给就报错并指明怎么给。
fn require_model<'a>(
    model: Option<&'a rgx_kin::model::RobotModel>,
    stmt: &str,
    what: &str,
) -> Result<&'a rgx_kin::model::RobotModel, String> {
    model.ok_or_else(|| {
        format!(
            "这句需要 {what} 做跨形态转换，但没给机型：加 --model <机型|def>（{}）",
            stmt.trim()
        )
    })
}

/// 从 `/MN` 语句原文里取行号（行首形如 `  16:`，或已裁过的 `16:`）。
///
/// 为什么要它：被跳过的运动语句要在报告里能**回指到源文件的那一行**，
/// 否则 Agent 拿到的是一句原文、却不知道去程序里哪里找。
fn stmts_line_no(st: &rgx_fmt::ls::Statement) -> Option<u32> {
    let s = st.raw.trim_start();
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    if !s[digits.len()..].trim_start().starts_with(':') {
        return None;
    }
    digits.parse().ok()
}

/// 关节连续性提示：上一段是关节就用它，否则用回退值。
fn prev_hint(prev: Option<EndState>, fallback: [f64; 6]) -> [f64; 6] {
    match prev {
        Some(EndState::Joints(j)) => j,
        _ => fallback,
    }
}

/// IK：先以上一段末端为种子直接迭代（连续性最好），失败再走确定性多种子，
/// 并在所有解里挑「关节空间离提示最近」的那个。
fn ik_joints_near(
    model: &rgx_kin::model::RobotModel,
    prepared: Option<&rgx_kin::fk::PreparedModel<'_>>,
    target: &rgx_kin::pose::Pose,
    hint: [f64; 6],
) -> Result<[f64; 6], String> {
    let opts = rgx_kin::ik::IkOptions::default();
    let sols = match prepared {
        Some(p) => {
            if let Ok(Some(sol)) =
                rgx_kin::ik::solve_from_with_prepared(model, p, target, &hint, &opts)
            {
                return Ok(sol.joints);
            }
            rgx_kin::ik::solve_with_prepared(model, p, target, &opts).map_err(|e| e.to_string())?
        }
        None => {
            if let Ok(Some(sol)) = rgx_kin::ik::solve_from(model, target, &hint, &opts) {
                return Ok(sol.joints);
            }
            rgx_kin::ik::solve(model, target, &opts).map_err(|e| e.to_string())?
        }
    };
    let best = sols
        .into_iter()
        .min_by(|a, b| {
            joint_gap_deg(&a.joints, &hint)
                .partial_cmp(&joint_gap_deg(&b.joints, &hint))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .ok_or("IK returned no solutions")?;
    Ok(best.joints)
}

/// 关节空间距离（度，按 360 周期取最短差，再取欧氏）。
fn joint_gap_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| {
            let d = (a[i] - b[i]).rem_euclid(360.0);
            let d = if d > 180.0 { 360.0 - d } else { d };
            d * d
        })
        .sum::<f64>()
        .sqrt()
}

/// FK：关节 → TCP 位姿（跨形态转换用）。
fn fk_pose_of(
    model: &rgx_kin::model::RobotModel,
    joints: &[f64; 6],
    stmt: &str,
) -> Result<rgx_kin::pose::Pose, String> {
    rgx_kin::fk::forward(model, joints)
        .map(|c| c.tcp_pose())
        .map_err(|e| format!("FK 失败（{}）：{e}", stmt.trim()))
}

/// 读帧表：控制器回读的 `$MNUFRAME` / `$MNUTOOL` 块（原文或 JSON）。
///
/// 文本形态（控制器 `read_var('$MNUFRAME[1,n]')` 的原样回读，一行一条就够）：
/// ```text
/// $MNUFRAME[1]  X: 100.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000
/// $MNUTOOL[1]   X: 10.000   Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000
/// ```
/// JSON 形态：`{"user": {"1": [x,y,z,w,p,r]}, "tool": {"1": [...]}}`
/// （也接受 `{"1": {...}}` 单表 + `--frames-kind`）。
///
/// ⚠ **`.va` 块的 `W:` / `R:` 前缀名与轴序相反**（实测定案，见 `frames` 模块文档）：
/// 这里用 [`frames::frame_pose`] 构造，**不能**直接 `Pose::new`。
fn load_frames(path: &Path) -> Result<frames::FrameSet, String> {
    let raw = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    let is_json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if is_json {
        return load_frames_json(path, &text);
    }
    let mut set = frames::FrameSet::new();
    let mut saw = 0usize;
    for (lineno, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let (table, index, body) = parse_frame_line(t)
            .ok_or_else(|| format!("INVALID {}: 这行读不出表名/号：{t:?}", path.display()))?;
        let p = frame_from_va(body).ok_or_else(|| {
            let detail = frame_from_va_detailed(body)
                .err()
                .unwrap_or_else(|| "缺 X/Y/Z/W/P/R 六个分量（不许用 0 补齐冒充）".to_string());
            format!(
                "INVALID {}: 第 {} 行 {table}[{index}] {detail}",
                path.display(),
                lineno + 1
            )
        })?;
        match table {
            "user" => set.user.insert(index, p),
            _ => set.tool.insert(index, p),
        }
        saw += 1;
    }
    if saw == 0 {
        return Err(format!("INVALID {}: 没读到任何帧条目", path.display()));
    }
    Ok(set)
}

/// 一行 `$MNUFRAME[1] …` / `$MNUTOOL[2] …` / `user[1] …` / `tool[1] …`。
fn parse_frame_line(t: &str) -> Option<(&'static str, u32, &str)> {
    let lower = t.to_ascii_lowercase();
    let (table, rest) = if let Some(r) = lower.strip_prefix("$mnuframe") {
        ("user", &t[t.len() - r.len()..])
    } else if let Some(r) = lower.strip_prefix("$mnutool") {
        ("tool", &t[t.len() - r.len()..])
    } else if let Some(r) = lower.strip_prefix("user") {
        ("user", &t[t.len() - r.len()..])
    } else {
        let r = lower.strip_prefix("tool")?;
        ("tool", &t[t.len() - r.len()..])
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('[')?;
    let close = rest.find(']')?;
    // `$MNUFRAME[1,3]` 与 `$MNUFRAME[3]` 两种写法：取最后一个数当帧号
    let idx: u32 = rest[..close].split(',').next_back()?.trim().parse().ok()?;
    Some((table, idx, rest[close + 1..].trim()))
}

/// `.va` 块里的 `X: … Y: … Z: … W: … P: … R: …` → 位姿（六个都得有且有限）。
///
/// 每个分量都必须是**有限** f64：`1e999` / `1e309` 之类会解析成 ±Inf（或被
/// 解析成 NaN）的字面量一律拒绝（返回 `None`），避免非有限位姿进入帧表。
fn frame_from_va(s: &str) -> Option<rgx_kin::pose::Pose> {
    frame_from_va_detailed(s).ok()
}

/// 同 [`frame_from_va`]，但保留可用于报错的细节（缺分量 / 非数字 / 非有限 + 分量名）。
fn frame_from_va_detailed(s: &str) -> Result<rgx_kin::pose::Pose, String> {
    const MISSING: &str = "缺 X/Y/Z/W/P/R 六个分量（不许用 0 补齐冒充）";
    let num = |label: &'static str| -> Result<f64, String> {
        let Some(at) = s.find(label) else {
            return Err(MISSING.to_string());
        };
        let after = s[at + label.len()..].trim_start();
        let after = after
            .strip_prefix(':')
            .or_else(|| after.strip_prefix('='))
            .unwrap_or(after)
            .trim_start();
        let tok: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
            .collect();
        let v: f64 = tok
            .parse()
            .map_err(|_| format!("分量 {label} 不是合法数字：{tok:?}"))?;
        if !v.is_finite() {
            return Err(format!("分量 {label} 非有限（overflow/inf/NaN）：{tok}"));
        }
        Ok(v)
    };
    let x = num("X")?;
    let y = num("Y")?;
    let z = num("Z")?;
    let w = num("W")?;
    let p = num("P")?;
    let r = num("R")?;
    Ok(frames::frame_pose(x, y, z, w, p, r))
}

/// JSON 里合法但语义上溢出的数字字面量（`1e309` / `1e999` / 超长整数）：
/// serde_json 会在解析阶段直接报 `number out of range`，错误里没有表/帧号/分量。
/// 先把这类字面量换成带原字面量的哨兵字符串，让结构解析先过去，再由
/// `json_frame_six` 逐分量报出「非有限/overflow」并带上表名、帧号与分量。
const JSON_NONFINITE_PREFIX: &str = "__rgx_nonfinite_number__";
const FRAME_FIELDS: [&str; 6] = ["X", "Y", "Z", "W", "P", "R"];

fn mask_overflowing_json_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push(c);
            let mut escaped = false;
            for sc in chars.by_ref() {
                out.push(sc);
                if escaped {
                    escaped = false;
                } else if sc == '\\' {
                    escaped = true;
                } else if sc == '"' {
                    break;
                }
            }
            continue;
        }
        if c == '-' || c.is_ascii_digit() {
            let mut tok = String::new();
            tok.push(c);
            while let Some(&nc) = chars.peek() {
                if nc.is_ascii_digit() || matches!(nc, '+' | '-' | '.' | 'e' | 'E') {
                    tok.push(nc);
                    chars.next();
                } else {
                    break;
                }
            }
            if tok.parse::<f64>().is_ok_and(|v| !v.is_finite()) {
                out.push('"');
                out.push_str(JSON_NONFINITE_PREFIX);
                out.push_str(&tok);
                out.push('"');
            } else {
                out.push_str(&tok);
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn frame_json_kind(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "布尔",
        serde_json::Value::Number(_) => "数字",
        serde_json::Value::String(_) => "字符串",
        serde_json::Value::Array(_) => "数组",
        serde_json::Value::Object(_) => "对象",
    }
}

fn json_frame_six(v: &serde_json::Value) -> Result<[f64; 6], String> {
    let Some(a) = v.as_array() else {
        return Err(format!(
            "要 6 个数 [x,y,z,w,p,r]（实际是{}）",
            frame_json_kind(v)
        ));
    };
    if a.len() != 6 {
        return Err(format!("要 6 个数 [x,y,z,w,p,r]（实际 {} 个）", a.len()));
    }
    let mut out = [0.0; 6];
    for (i, x) in a.iter().enumerate() {
        let field = FRAME_FIELDS[i];
        match x {
            serde_json::Value::Number(n) => {
                let Some(v) = n.as_f64() else {
                    return Err(format!("分量 {field} 无法表示为 f64：{n}"));
                };
                if !v.is_finite() {
                    return Err(format!("分量 {field} 非有限（overflow/inf/NaN）：{n}"));
                }
                out[i] = v;
            }
            serde_json::Value::String(s) => {
                if let Some(raw) = s.strip_prefix(JSON_NONFINITE_PREFIX) {
                    return Err(format!("分量 {field} 非有限（overflow/inf/NaN）：{raw}"));
                }
                return Err(format!("分量 {field} 要是数，不能是字符串 {s:?}"));
            }
            other => {
                return Err(format!(
                    "分量 {field} 要是数，不能是{}",
                    frame_json_kind(other)
                ));
            }
        }
    }
    Ok(out)
}

fn load_frames_json(path: &Path, text: &str) -> Result<frames::FrameSet, String> {
    let masked = mask_overflowing_json_numbers(text);
    let doc: serde_json::Value = serde_json::from_str(&masked)
        .map_err(|e| format!("INVALID {}: 不是合法 JSON：{e}", path.display()))?;
    let mut set = frames::FrameSet::new();
    let mut saw = 0usize;
    let obj = doc
        .as_object()
        .ok_or_else(|| format!("INVALID {}: 顶层必须是对象", path.display()))?;
    let has_tables = obj.contains_key("user") || obj.contains_key("tool");
    let mut tables: Vec<(&str, &serde_json::Map<String, serde_json::Value>)> = Vec::new();
    if has_tables {
        for (key, val) in obj {
            let table = match key.as_str() {
                "user" => "user",
                "tool" => "tool",
                other => {
                    return Err(format!(
                        "INVALID {}: 未知字段 {other:?}（只允许 user/tool）",
                        path.display()
                    ));
                }
            };
            let Some(entries) = val.as_object() else {
                return Err(format!(
                    "INVALID {}: {table} 必须是对象（实际是{}）",
                    path.display(),
                    frame_json_kind(val)
                ));
            };
            tables.push((table, entries));
        }
    } else {
        tables.push(("user", obj));
    }
    for (table, entries) in tables {
        for (idx_s, v) in entries {
            let idx: u32 = idx_s.parse().map_err(|_| {
                format!(
                    "INVALID {}: {table} 的键 '{idx_s}' 不是帧号",
                    path.display()
                )
            })?;
            let arr = json_frame_six(v)
                .map_err(|e| format!("INVALID {}: {table}[{idx}] {e}", path.display()))?;
            // JSON 里就按**物理语义**给（`[x,y,z,w,p,r]` 是 FANUC 标准 WPR），
            // 与 `.va` 块那个反序字段名不同 —— 这条差别写在文档里。
            let p = rgx_kin::pose::Pose::new(arr[0], arr[1], arr[2], arr[3], arr[4], arr[5]);
            if table == "user" {
                set.user.insert(idx, p);
            } else {
                set.tool.insert(idx, p);
            }
            saw += 1;
        }
    }
    if saw == 0 {
        return Err(format!("INVALID {}: 没读到任何帧条目", path.display()));
    }
    Ok(set)
}

/// 读 PR 表：`.va` 文本块（控制器 `read_reg(n,'PR')` 原样）或 JSON。
///
/// JSON 契约形态（跨仓交接面 §二.1，也接受 `{"prs":[…]}` 与 `joints`）：
/// ```json
/// {"10": {"group":1, "comment":"PICK_MP01", "config":"N U T, 0, 0, 0",
///         "xyzwpr":[332.438,246.335,179.614,179.963,0.242,89.478]}}
/// ```
///
/// JSON 解析放在 CLI 侧（不是 `rgx-fmt`）：那个 crate 是**零依赖**的，
/// 不能为了读一张表把 serde 拖进去。
fn load_pr_table(path: &Path) -> Result<rgx_fmt::va::PrTable, String> {
    let raw = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    let is_json = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if !is_json {
        return rgx_fmt::va::parse_table_text(&text)
            .map_err(|e| format!("INVALID {}: {e}", path.display()));
    }
    let doc: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("INVALID {}: 不是合法 JSON：{e}", path.display()))?;
    let mut table = rgx_fmt::va::PrTable::new();
    let items: Vec<(Result<Option<u32>, u64>, &serde_json::Value)> = match &doc {
        serde_json::Value::Array(a) => a.iter().map(|v| (json_key_index_checked(v), v)).collect(),
        serde_json::Value::Object(o) => match o.get("prs").and_then(|v| v.as_array()) {
            Some(arr) => arr.iter().map(|v| (json_key_index_checked(v), v)).collect(),
            None => o
                .iter()
                .map(|(k, v)| {
                    let checked = match k.parse::<u32>() {
                        Ok(n) => Ok(Some(n)),
                        Err(_) => match k.parse::<u64>() {
                            Ok(raw) => Err(raw),
                            Err(_) => json_key_index_checked(v),
                        },
                    };
                    (checked, v)
                })
                .collect(),
        },
        _ => return Err(format!("INVALID {}: 顶层必须是对象或数组", path.display())),
    };
    for (key, v) in items {
        let index = match key {
            Ok(Some(idx)) => idx,
            Ok(None) => {
                return Err(format!("INVALID {}: 缺 index：{v}", path.display()));
            }
            Err(raw) => {
                return Err(format!(
                    "INVALID {}: PR[{raw}] index 超出 u32 范围（最大值 {}）",
                    path.display(),
                    u32::MAX
                ));
            }
        };
        let mut e = rgx_fmt::va::PrEntry {
            index,
            group: pr_json_u32_field(v, "group", 1, path, index)?,
            comment: v
                .get("comment")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            config: v
                .get("config")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            xyzwpr: json_six(v.get("xyzwpr")),
            joints: json_six(v.get("joints")),
            uf: pr_json_u32_field(v, "uf", 0, path, index)?,
            ut: pr_json_u32_field(v, "ut", 0, path, index)?,
            uninitialized: v
                .get("uninitialized")
                .and_then(|x| x.as_bool())
                .unwrap_or(false),
        };
        if e.xyzwpr.is_none() && e.joints.is_none() && !e.uninitialized {
            return Err(format!(
                "INVALID {}: PR[{index}] 既无 xyzwpr 也无 joints（要写成 uninitialized:true）",
                path.display()
            ));
        }
        let _ = &mut e;
        table.insert(e);
    }
    if table.is_empty() {
        return Err(format!("INVALID {}: 表里没有任何 PR 记录", path.display()));
    }
    Ok(table)
}

fn json_key_index_checked(v: &serde_json::Value) -> Result<Option<u32>, u64> {
    match v
        .get("index")
        .or_else(|| v.get("pr"))
        .and_then(|x| x.as_u64())
    {
        Some(raw) => u32::try_from(raw).map(Some).map_err(|_| raw),
        None => Ok(None),
    }
}

fn pr_json_u32_field(
    v: &serde_json::Value,
    field: &str,
    default: u32,
    path: &Path,
    index: u32,
) -> Result<u32, String> {
    match v.get(field).and_then(|x| x.as_u64()) {
        Some(raw) => u32::try_from(raw).map_err(|_| {
            format!(
                "INVALID {}: PR[{index}] {field}={raw} 超出 u32 范围（最大值 {}）",
                path.display(),
                u32::MAX
            )
        }),
        None => Ok(default),
    }
}

fn json_six(v: Option<&serde_json::Value>) -> Option<[f64; 6]> {
    let arr = v?.as_array()?;
    if arr.len() != 6 {
        return None;
    }
    let mut out = [0.0; 6];
    for (i, x) in arr.iter().enumerate() {
        out[i] = x.as_f64()?;
    }
    Some(out)
}

/// PR 表条目 → 与 `.ls` `/POS` 同构的 [`rgx_fmt::ls::PosRecord`]。
///
/// 为什么要转：下游（可达性/K/圆弧）只认 `PosRecord`，PR 与 `P[n]` 在语义上
/// **没有区别** —— 转一份比在每个分支里加 `if reg {…}` 安全得多。
/// `raw` 保留控制器里的注释名，报告里能回指是哪条 PR。
fn pr_to_record(e: &rgx_fmt::va::PrEntry) -> rgx_fmt::ls::PosRecord {
    let comment = e.comment.clone();
    let raw = match &comment {
        Some(c) => format!("PR[{}:{}]", e.index, c),
        None => format!("PR[{}]", e.index),
    };
    rgx_fmt::ls::PosRecord {
        raw,
        index: e.index,
        comment,
        uf: e.uf,
        ut: e.ut,
        config: e.config.clone().unwrap_or_default(),
        xyzwpr: e.xyzwpr,
        joints: e.joints,
        e1: None,
    }
}

/// 对一条位置记录应用 `--frames` 帧表，并统一记账（已应用 / 缺表）。
///
/// 语义来自 2026-12-01 的控制器 A/B 实测（见 `frames` 模块文档）：
///   用户系 ⇒ 基座系：`p_base = UF ∘ p_user`
///   工具点 ⇒ 法兰：  `p_flange = p_tcp ∘ T⁻¹`（沿用 selrate 已验语义）
///
/// 口径：
/// - `UF=0 && UT=0`：零帧是恒等变换，不计入 `framed_positions`、不改位姿；
/// - 关节表示原样保留：帧变换只改笛卡尔目标，关节本来就是基座系口径；
/// - 缺表时**不许当零帧**：位姿保持原样，缺失的帧去重进 `frames_missing`。
///
/// 终点与圆弧经由点共用本函数，防「只换算端点、漏掉经由点」。
fn apply_pos_frames(
    rec: &mut rgx_fmt::ls::PosRecord,
    frames: Option<&frames::FrameSet>,
    framed_positions: &mut usize,
    frames_applied: &mut usize,
    frames_missing: &mut Vec<(&'static str, u32)>,
) {
    if rec.uf == 0 && rec.ut == 0 {
        return;
    }
    *framed_positions += 1;
    let Some(fs) = frames else {
        return;
    };
    let refs = frames::FrameRefs {
        uf: rec.uf,
        ut: rec.ut,
    };
    match fs.to_base(pose_of_rec(rec), refs) {
        frames::FrameOutcome::Applied(p) => {
            if rec.joints.is_none() {
                rec.xyzwpr = Some([p.x, p.y, p.z, p.w, p.p, p.r]);
            }
            *frames_applied += 1;
        }
        frames::FrameOutcome::Unchanged => {}
        frames::FrameOutcome::MissingFrame { which, index } => {
            if !frames_missing
                .iter()
                .any(|(w, i)| *w == which && *i == index)
            {
                frames_missing.push((which, index));
            }
        }
    }
}

/// 位置记录 → 位姿（笛卡尔表示优先；只有关节表示的记录返回零位姿，
/// 调用方此时不该用它做帧变换 —— 见 `moves_from_ls` 里 `joints.is_none()` 的判断）。
fn pose_of_rec(rec: &rgx_fmt::ls::PosRecord) -> rgx_kin::pose::Pose {
    match rec.xyzwpr {
        Some(p) => pose_of(&p),
        None => rgx_kin::pose::Pose::ZERO,
    }
}

fn pose_of(xyzwpr: &[f64; 6]) -> rgx_kin::pose::Pose {
    rgx_kin::pose::Pose::new(
        xyzwpr[0], xyzwpr[1], xyzwpr[2], xyzwpr[3], xyzwpr[4], xyzwpr[5],
    )
}

// ---------- 一条命令端到端：rgx plan ----------
//
// 程序（.ls / 指令 JSON）→ 运动指令 → 采样（含 FK）→ 可选「TCP 路径 vs 障碍物」
// 三角网碰撞（rgx-geom 的真实 tri-tri 窄相，不是包围盒粗筛）→ traj.jsonl + 摘要。
//
// 口径（都写在输出里，不静默）：
// - FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ J 段 TCP 只当结构验证；
// - 碰撞对象是**TCP 点的一个八面体标记**（半径 --tcp-radius），不是机器人本体网格；
//   本体网格（.csb）还没解析，这里说清楚「碰撞的是刀尖路径」。

/// 程序/指令 JSON → 运动指令（`kin traj` 与 `kin plan` 共用）。
fn load_moves(
    spec: &Path,
    assume_seconds: Option<f64>,
    model: Option<&rgx_kin::model::RobotModel>,
) -> Result<LoadedMoves, String> {
    load_moves_full(spec, assume_seconds, model, None, None)
}

/// 同上，但可以喂进控制器回读的 **PR 表**（`--pr-table`）。
///
/// 有了它，`J PR[n]` / `L PR[n]` 与 `P[n]` 完全等价：真值在控制器，
/// 但 `.va` 块里已经是 `{xyz,wpr,config}`，不需要再"猜"。
/// 最完整的那一层：PR 表 + 帧表都能喂。
fn load_moves_full(
    spec: &Path,
    assume_seconds: Option<f64>,
    model: Option<&rgx_kin::model::RobotModel>,
    prs: Option<&rgx_fmt::va::PrTable>,
    frames: Option<&frames::FrameSet>,
) -> Result<LoadedMoves, String> {
    load_moves_full_with_prepared(spec, assume_seconds, model, prs, frames, None)
}

/// 同 [`load_moves_full`]，可传入调用方缓存的 `PreparedModel`（跨形态 IK 复用，0 重建）。
fn load_moves_full_with_prepared(
    spec: &Path,
    assume_seconds: Option<f64>,
    model: Option<&rgx_kin::model::RobotModel>,
    prs: Option<&rgx_fmt::va::PrTable>,
    frames: Option<&frames::FrameSet>,
    prepared: Option<&rgx_kin::fk::PreparedModel<'_>>,
) -> Result<LoadedMoves, String> {
    let is_ls = spec
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ls"));
    if is_ls {
        let raw =
            std::fs::read(spec).map_err(|e| format!("cannot read {}: {e}", spec.display()))?;
        let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw)
            .map_err(|e| format!("INVALID {}: {e}", spec.display()))?;
        let conv = moves_from_ls_with_prepared(&ls, assume_seconds, model, prs, frames, prepared)
            .map_err(|e| format!("INVALID {}: {e}", spec.display()))?;
        return Ok((conv.moves, conv.notes, conv.unresolved));
    }
    let text = std::fs::read_to_string(spec)
        .map_err(|e| format!("cannot read {}: {e}", spec.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("INVALID {}: {e}", spec.display()))?;
    let moves = parse_moves(&doc).map_err(|e| format!("INVALID {}: {e}", spec.display()))?;
    Ok((moves, Vec::new(), Vec::new()))
}

/// 障碍物网格：`{"vertices":[[x,y,z]...],"triangles":[[i,j,k]...]}` 或
/// `{"triangle_soup":[[[x,y,z],[x,y,z],[x,y,z]],...]}`（单位 mm）。
fn load_obstacle(path: &Path) -> Result<(rgx_geom::TriMesh, rgx_geom::Bvh), String> {
    // STL / OBJ 走 rgx-geom 的导入器（真实工位数据形态）；其它扩展名按本仓 JSON 网格。
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "stl" | "obj") {
        let imported = rgx_geom::import_path(path, &rgx_geom::ImportOptions::default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mesh = imported.mesh;
        let bvh = rgx_geom::Bvh::build(&mesh);
        return Ok((mesh, bvh));
    }
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("INVALID {}: {e}", path.display()))?;
    let point = |v: &serde_json::Value| -> Result<[f64; 3], String> {
        let a = v.as_array().ok_or("point must be [x,y,z]")?;
        if a.len() != 3 {
            return Err("point must have 3 numbers".into());
        }
        let mut p = [0.0; 3];
        for i in 0..3 {
            p[i] = a[i].as_f64().ok_or("point coordinate must be a number")?;
        }
        Ok(p)
    };
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    if let Some(soup) = doc.get("triangle_soup").and_then(|s| s.as_array()) {
        for tri in soup {
            let t = tri
                .as_array()
                .ok_or("triangle_soup item must be 3 points")?;
            if t.len() != 3 {
                return Err("triangle_soup item must have 3 points".into());
            }
            let base = vertices.len() as u32;
            for v in t {
                vertices.push(point(v)?);
            }
            triangles.push([base, base + 1, base + 2]);
        }
    } else {
        let vs = doc
            .get("vertices")
            .and_then(|v| v.as_array())
            .ok_or("obstacle needs 'vertices' or 'triangle_soup'")?;
        for v in vs {
            vertices.push(point(v)?);
        }
        let ts = doc
            .get("triangles")
            .and_then(|t| t.as_array())
            .ok_or("obstacle needs 'triangles' with 'vertices'")?;
        for t in ts {
            let a = t.as_array().ok_or("triangle must be [i,j,k]")?;
            if a.len() != 3 {
                return Err("triangle must have 3 indices".into());
            }
            let mut idx = [0u32; 3];
            for i in 0..3 {
                let v = a[i]
                    .as_u64()
                    .ok_or("triangle index must be a non-negative int")?;
                idx[i] = v as u32;
            }
            triangles.push(idx);
        }
    }
    let mesh = rgx_geom::TriMesh::new(vertices, triangles).map_err(|e| format!("bad mesh: {e}"))?;
    let bvh = rgx_geom::Bvh::build(&mesh);
    Ok((mesh, bvh))
}

/// TCP 标记（八面体，半径 `r`）：碰撞的是刀尖路径，不是机器人本体。
fn tcp_marker(radius_mm: f64) -> Result<(rgx_geom::TriMesh, rgx_geom::Bvh), String> {
    let r = radius_mm;
    let verts = vec![
        [r, 0.0, 0.0],
        [-r, 0.0, 0.0],
        [0.0, r, 0.0],
        [0.0, -r, 0.0],
        [0.0, 0.0, r],
        [0.0, 0.0, -r],
    ];
    let tris = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    let mesh = rgx_geom::TriMesh::new(verts, tris).map_err(|e| format!("bad marker: {e}"))?;
    let bvh = rgx_geom::Bvh::build(&mesh);
    Ok((mesh, bvh))
}

/// `plan <program.ls|moves.json> [--dt ms] [--model] [--out jsonl] [--obstacle mesh.json]
///  [--tcp-radius mm] [--gap mm] [--cnt stop|reject] [--assume-seconds d] [--json]`
fn kin_plan(spec: &Path, args: &[&str]) -> ExitCode {
    use rgx_kin::traj::CntPolicy;

    let mut dt_ms = 50.0_f64;
    let mut model_spec: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut obstacle_path: Option<&str> = None;
    let mut tcp_radius = 20.0_f64;
    let mut gap = 0.0_f64;
    let mut cnt = CntPolicy::Reject;
    let mut assume_seconds: Option<f64> = None;
    let mut json = false;
    let mut strict_origin = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--dt" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--dt needs milliseconds");
                    return ExitCode::from(2);
                };
                if !v.is_finite() || v <= 0.0 {
                    eprintln!("--dt must be a positive finite number of milliseconds (got {v})");
                    return ExitCode::from(2);
                }
                dt_ms = v;
            }
            "--model" | "-m" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--model needs a value");
                    return ExitCode::from(2);
                };
                model_spec = Some(v);
            }
            "--out" | "-o" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--out needs a file path");
                    return ExitCode::from(2);
                };
                out_path = Some(v);
            }
            "--obstacle" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--obstacle needs a mesh JSON path");
                    return ExitCode::from(2);
                };
                obstacle_path = Some(v);
            }
            "--tcp-radius" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--tcp-radius needs mm");
                    return ExitCode::from(2);
                };
                tcp_radius = match check::validate_tcp_radius(v) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                };
            }
            "--gap" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--gap needs mm");
                    return ExitCode::from(2);
                };
                gap = match check::validate_gap(v) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                };
            }
            "--assume-seconds" => {
                i += 1;
                let Some(v) = args.get(i).and_then(|s| s.parse::<f64>().ok()) else {
                    eprintln!("--assume-seconds needs a number");
                    return ExitCode::from(2);
                };
                if !v.is_finite() || v <= 0.0 {
                    eprintln!(
                        "--assume-seconds must be a positive finite number of seconds (got {v})"
                    );
                    return ExitCode::from(2);
                }
                assume_seconds = Some(v);
            }
            "--cnt" => {
                i += 1;
                match args.get(i).copied() {
                    Some("stop") => cnt = CntPolicy::StopAtTarget,
                    Some("reject") => cnt = CntPolicy::Reject,
                    _ => {
                        eprintln!("--cnt takes 'stop' or 'reject'");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json = true,
            "--strict-origin" => strict_origin = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx plan <program.ls|moves.json> [--dt ms] [--model <label|def>] \
                     [--out <jsonl>] [--obstacle <mesh.json|stl|obj>] [--tcp-radius mm] [--gap mm] \
                     [--cnt stop|reject] [--assume-seconds d] [--strict-origin] [--json]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    // 模型先解析：跨形态转换（J 到 XYZWPR / L 到关节表示）要用它做 FK/IK。
    let model = match model_spec {
        Some(s) => match kin_resolve_model(s) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let (moves, notes, unresolved) = match load_moves(spec, assume_seconds, model.as_ref()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    for note in &notes {
        println!("note: {note}");
    }
    if strict_origin {
        // 对拍/CI：起点语义必须钉死，不许用「零长度」默认糊过去（hp-30 互评提示）。
        let loose: Vec<&String> = notes
            .iter()
            .filter(|n| n.contains("没有起点记录"))
            .collect();
        if !loose.is_empty() {
            for n in loose {
                eprintln!("STRICT ORIGIN VIOLATION: {n}");
            }
            eprintln!(
                "--strict-origin: 程序缺少起点记录时不许按零长度采样（对拍口径必须一致）；去掉该开关或补起点位置"
            );
            return ExitCode::FAILURE;
        }
    }

    let obstacle = match obstacle_path {
        Some(p) => match load_obstacle(Path::new(p)) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let marker = if obstacle.is_some() {
        match tcp_marker(tcp_radius) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let dt_s = dt_ms / 1000.0;
    let mut lines = String::new();
    let mut total_s = 0.0;
    let mut total_samples = 0usize;
    let mut bbox = [f64::INFINITY, f64::INFINITY, f64::INFINITY];
    let mut bbox_max = [f64::NEG_INFINITY; 3];
    let mut violations: Vec<(usize, usize, [f64; 3], &'static str)> = Vec::new();

    for (idx, mv) in moves.iter().enumerate() {
        let samples = match mv.sample_with(model.as_ref(), dt_s, cnt) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("move {idx}: {e}");
                return ExitCode::FAILURE;
            }
        };
        total_s += mv.duration_s().unwrap_or(0.0);
        total_samples += samples.len();
        for (k, s) in samples.iter().enumerate() {
            if let Some(p) = s.tcp {
                for a in 0..3 {
                    let v = [p.x, p.y, p.z][a];
                    bbox[a] = bbox[a].min(v);
                    bbox_max[a] = bbox_max[a].max(v);
                }
                if let (Some((obs_mesh, obs_bvh)), Some((mk_mesh, mk_bvh))) = (&obstacle, &marker) {
                    // 碰撞口径与 `rgx check` 共用（program::tcp_collision）。
                    match program::tcp_collision(&p, mk_mesh, mk_bvh, obs_mesh, obs_bvh, gap) {
                        Ok(Some(kind)) => violations.push((idx, k, [p.x, p.y, p.z], kind)),
                        Ok(None) => {}
                        Err(e) => {
                            eprintln!("collision check failed: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                let row = serde_json::json!({
                    "move": idx,
                    "i": k,
                    "t_s": s.t_s,
                    "s": s.s,
                    "tcp": {"x": p.x, "y": p.y, "z": p.z, "w": p.w, "p": p.p, "r": p.r},
                    "joints": s.joints,
                    "blend_ignored": s.blend_ignored,
                });
                lines.push_str(&row.to_string());
                lines.push('\n');
            }
        }
    }

    if let Some(path) = out_path {
        if let Err(e) = std::fs::write(path, &lines) {
            eprintln!("cannot write {path}: {e}");
            return ExitCode::FAILURE;
        }
        eprintln!("wrote {total_samples} samples to {path}");
    }

    let has_obstacle = obstacle.is_some();
    if json {
        let manifest = serde_json::json!({
            "program": spec.display().to_string(),
            "moves": moves.len(),
            "samples": total_samples,
            "duration_s": total_s,
            "dt_ms": dt_ms,
            "fk_model": model.as_ref().map(|m| m.name.clone()),
            "tcp_bbox": {"min": bbox, "max": bbox_max},
            "collision": has_obstacle.then(|| serde_json::json!({
                "tcp_radius_mm": tcp_radius,
                "gap_mm": gap,
                "check": "tcp marker (octahedron) vs obstacle mesh, tri-tri narrow phase",
                "violations": violations.len(),
                "first": violations.first().map(|(m, k, p, kind)| serde_json::json!({
                    "move": m, "sample": k, "tcp": p, "kind": kind
                })),
            })),
            "notes": notes,
            // 取值在控制器（PR/偏移）而被跳过的运动语句：没算的部分要说清，
            // 否则 Agent 会把「只验了 12/13 条」当成「13 条都过了」。
            "unresolved": unresolved.iter().map(|u| serde_json::json!({
                "line": u.line_no,
                "raw": u.raw,
                "reason": u.reason,
            })).collect::<Vec<_>>(),
        });
        println!("{manifest}");
    } else {
        println!(
            "plan: moves={} samples={} duration={:.3}s dt={:.0}ms",
            moves.len(),
            total_samples,
            total_s,
            dt_ms
        );
        println!(
            "  tcp bbox: min=({:.1}, {:.1}, {:.1}) max=({:.1}, {:.1}, {:.1})",
            bbox[0], bbox[1], bbox[2], bbox_max[0], bbox_max[1], bbox_max[2]
        );
        if has_obstacle {
            println!(
                "  collision: tcp 标记 r={tcp_radius}mm vs 障碍物网格（tri-tri 窄相, gap={gap}mm）"
            );
            if violations.is_empty() {
                println!("  CLEAR");
            } else {
                println!("  {} 个采样点碰撞（刀尖路径撞障碍物）", violations.len());
                for (m, k, p, kind) in violations.iter().take(5) {
                    println!(
                        "    move {m} sample {k} tcp=({:.1}, {:.1}, {:.1}) [{kind}]",
                        p[0], p[1], p[2]
                    );
                }
            }
        }
        if model.is_some() {
            println!("  note: J 段 TCP 由 FK 推出，运动学尚未与 ROBOGUIDE 校准（issue #2 S4）");
        }
        println!("  note: 碰撞对象是 TCP 标记，不是机器人本体网格（.csb 未解析）");
    }

    if !violations.is_empty() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

// ---------- kin ik：逆解（数值多解 + 构型未映射） ----------

/// `kin ik [<model>] --pose x,y,z,w,p,r [--seed j1..j6] [--max-seeds n] [--equiv <json>] [--json]`
///
/// 模型来源二选一：位置参数（厂商 def / label）或 `--equiv <json>`（等效模型）。
/// 等效模型直接给 TCP（厂商 def 链给法兰）⇒ 两者不可混用。
fn kin_ik(args: &[&str]) -> ExitCode {
    let mut model_arg: Option<&str> = None;
    let mut equiv_path: Option<String> = None;
    let mut positionals: Vec<&str> = Vec::new();
    let mut pose_arg: Option<&str> = None;
    let mut seed_arg: Option<&str> = None;
    let mut max_seeds: Option<usize> = None;
    let mut config_arg: Option<&str> = None;
    let mut branch_seed = false;
    let mut convention_path: Option<&str> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--pose" | "-p" => {
                i += 1;
                match args.get(i) {
                    Some(v) => pose_arg = Some(v),
                    None => {
                        eprintln!("--pose needs 6 comma-separated numbers: x,y,z,w,p,r");
                        return ExitCode::from(2);
                    }
                }
            }
            "--seed" => {
                i += 1;
                match args.get(i) {
                    Some(v) => seed_arg = Some(v),
                    None => {
                        eprintln!("--seed needs 6 comma-separated joint degrees");
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-seeds" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    Some(v) => max_seeds = Some(v),
                    None => {
                        eprintln!("--max-seeds needs a positive integer");
                        return ExitCode::from(2);
                    }
                }
            }
            "--config" => {
                i += 1;
                match args.get(i) {
                    Some(v) => config_arg = Some(v),
                    None => {
                        eprintln!("--config needs a config string, e.g. 'N U T, 0, 0, 0'");
                        return ExitCode::from(2);
                    }
                }
            }
            "--convention" => {
                i += 1;
                match args.get(i) {
                    Some(v) => convention_path = Some(v),
                    None => {
                        eprintln!("--convention needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--branch-seed" => branch_seed = true,
            "--equiv" => {
                i += 1;
                match args.get(i) {
                    Some(v) => equiv_path = Some(v.to_string()),
                    None => {
                        eprintln!("--equiv needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json = true,
            other if other.starts_with("--") => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx kin ik [<model|def-path>] --pose x,y,z,w,p,r [--seed j1..j6] \
                     [--max-seeds n] [--config '<cfg>'] [--convention <json>] [--equiv <json>] [--json]"
                );
                return ExitCode::from(2);
            }
            other => positionals.push(other),
        }
        i += 1;
    }
    let Some(pose_spec) = pose_arg else {
        eprintln!(
            "usage: rgx kin ik <model|def-path> --pose x,y,z,w,p,r [--seed j1..j6] \
             [--config '<cfg>'] [--convention <json>] [--json]"
        );
        return ExitCode::from(2);
    };
    let nums = match parse_finite_number_list(pose_spec, "--pose") {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if nums.len() != 6 {
        eprintln!("--pose needs 6 numbers (x,y,z,w,p,r), got {}", nums.len());
        return ExitCode::from(2);
    }
    let target = rgx_kin::pose::Pose::new(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]);

    if let Some(first) = positionals.first() {
        model_arg = Some(first);
    }
    if model_arg.is_some() && equiv_path.is_some() {
        eprintln!("模型位置参数与 --equiv 二选一");
        return ExitCode::from(2);
    }
    let model: selrate::KinModel = match (equiv_path.as_deref(), model_arg) {
        (Some(path), None) => {
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {path}: {e}");
                    return ExitCode::from(2);
                }
            };
            match rgx_kin::equiv::EquivModel::from_json(&text) {
                Ok(m) => selrate::KinModel::Equiv(Box::new(m)),
                Err(e) => {
                    eprintln!("INVALID {path}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        (None, Some(spec)) => match kin_resolve_model(spec) {
            Ok(m) => selrate::KinModel::Def(m),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        },
        (None, None) => {
            eprintln!("rgx kin ik 需要模型来源：位置参数（def/label）或 --equiv <json>");
            return ExitCode::from(2);
        }
        (Some(_), Some(_)) => unreachable!("上面已排除"),
    };
    let mut opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = max_seeds {
        opts.max_seeds = n;
    }
    // ---- 按构型（解支）选解：服务 G3.1「IK 选解一致率」 ----
    if let Some(cfg_spec) = config_arg {
        if seed_arg.is_some() {
            eprintln!("--seed 与 --config 不能同时用：选支需要全部解，不是一颗种子");
            return ExitCode::from(2);
        }
        let requested = match rgx_kin::config::RobotConfig::parse(cfg_spec) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("INVALID config '{cfg_spec}': {e}");
                return ExitCode::from(2);
            }
        };
        let (conv, conv_src) = match convention_path {
            Some(p) => {
                let text = match std::fs::read_to_string(p) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("cannot read {p}: {e}");
                        return ExitCode::from(2);
                    }
                };
                match rgx_kin::config::ConfigConvention::from_json(&text) {
                    Ok(c) => (c, p.to_string()),
                    Err(e) => {
                        eprintln!("INVALID {p}: {e}");
                        return ExitCode::from(2);
                    }
                }
            }
            None => (
                rgx_kin::config::ConfigConvention::synthetic_default(),
                "synthetic_default".to_string(),
            ),
        };
        // 按支造一颗种子（显式开关）：它会改变落到哪个解族，默认保持旧行为
        if branch_seed {
            let (seed, seed_notes) = conv.seed_for_branch(&requested);
            opts.extra_seeds = vec![seed];
            for n in &seed_notes {
                println!("note: 支种子 {n}");
            }
        }
        let sols = match rgx_kin::ik::solve(model.as_dyn(), &target, &opts) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("IK FAILED: {e}");
                return ExitCode::FAILURE;
            }
        };
        let sel = rgx_kin::config::select_by_branch_with_model(
            &sols,
            &requested,
            &conv,
            rgx_kin::config::TieBreak::Neutral,
            Some(model.as_dyn()),
        );
        if json {
            let out = serde_json::json!({
                "model": model.name(),
                "model_kind": model.kind(),
                "target": {"x": target.x, "y": target.y, "z": target.z,
                           "w": target.w, "p": target.p, "r": target.r},
                "requested_config": requested.to_string_canonical(),
                "found": sel.found(),
                "selected_joints": sel.selected().map(|s| s.joints),
                "selected_config": sel.selected().map(|s| conv.derive_with_model(&s.joints, Some(model.as_dyn())).to_string_canonical()),
                "in_branch": sel.in_branch.iter().map(|s| serde_json::json!({
                    "joints": s.joints,
                    "config": conv.derive_with_model(&s.joints, Some(model.as_dyn())).to_string_canonical(),
                    "pos_err_mm": s.pos_err_mm,
                    "ori_err_deg": s.ori_err_deg,
                })).collect::<Vec<_>>(),
                "other_branches": sel.other_branches.iter().map(|(s, c)| serde_json::json!({
                    "joints": s.joints,
                    "config": c.to_string_canonical(),
                    "pos_err_mm": s.pos_err_mm,
                })).collect::<Vec<_>>(),
                "solutions_total": sols.len(),
                "convention_source": conv_src,
                "convention_synthetic": conv.synthetic,
                "convention_source_kind": conv.source.as_str(),
                "calibrated": false,
                "config_mapping": "branch only (F/N U/D T/B); turn labels are not compared",
            });
            println!("{out}");
        } else {
            println!(
                "IK by config branch: model={} requested={}",
                model.name(),
                requested
            );
            match sel.selected() {
                Some(sol) => {
                    let cfg = conv.derive_with_model(&sol.joints, Some(model.as_dyn()));
                    println!(
                        "  selected joints=[{:.4}, {:.4}, {:.4}, {:.4}, {:.4}, {:.4}] config={} pos_err={:.6}mm ori_err={:.6}deg iter={}",
                        sol.joints[0],
                        sol.joints[1],
                        sol.joints[2],
                        sol.joints[3],
                        sol.joints[4],
                        sol.joints[5],
                        cfg,
                        sol.pos_err_mm,
                        sol.ori_err_deg,
                        sol.iterations
                    );
                    println!("  同支解 {}/{} 个", sel.in_branch.len(), sols.len());
                }
                None => {
                    println!(
                        "  NO SOLUTION IN REQUESTED BRANCH：求解到 {} 个解，全在别的支：",
                        sols.len()
                    );
                    for (s, c) in &sel.other_branches {
                        println!(
                            "    joints=[{:.4}, {:.4}, {:.4}, {:.4}, {:.4}, {:.4}] → {}",
                            s.joints[0],
                            s.joints[1],
                            s.joints[2],
                            s.joints[3],
                            s.joints[4],
                            s.joints[5],
                            c
                        );
                    }
                }
            }
            if conv.synthetic {
                println!(
                    "note: 构型约定来源={conv_src}（合成值，未与 ROBOGUIDE 对拍）⇒ 选支结论只在本约定下成立"
                );
            } else {
                println!("note: 构型约定来源={conv_src}（标记 calibrated）——仍需用 S4 数据复核");
            }
            println!("note: FK 未与 ROBOGUIDE 校准（issue #2 S4）");
        }
        return if sel.found() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if let Some(spec) = seed_arg {
        match parse_finite_number_list(spec, "--seed") {
            Ok(v) if v.len() == 6 => {
                // 显式种子优先：只跑这一颗（便于复现与单点调试）
                let seed = [v[0], v[1], v[2], v[3], v[4], v[5]];
                match rgx_kin::ik::solve_from(model.as_dyn(), &target, &seed, &opts) {
                    Ok(Some(sol)) => {
                        println!(
                            "IK OK model={} joints=[{:.4}, {:.4}, {:.4}, {:.4}, {:.4}, {:.4}] pos_err={:.6}mm ori_err={:.6}deg iter={}",
                            model.name(),
                            sol.joints[0],
                            sol.joints[1],
                            sol.joints[2],
                            sol.joints[3],
                            sol.joints[4],
                            sol.joints[5],
                            sol.pos_err_mm,
                            sol.ori_err_deg,
                            sol.iterations
                        );
                        println!(
                            "note: 构型（N/F·U/D·T/B）未映射；FK 未与 ROBOGUIDE 校准（issue #2 S4）"
                        );
                        return ExitCode::SUCCESS;
                    }
                    Ok(None) => {
                        // `(None, residual)` = 残差明显大于容差 ⇒ 这颗种子够不着。
                        // **必须把残差与奇异面报出来**：只说「no convergence」等于不给处方。
                        // 奇异面由 `ik::classify_singular_faces` 按几何判（腕部 J5≈0/±180、
                        // 肘部完全伸展/折叠），不同面要放开不同自由度。
                        // 只判**腕部**（种子是我们自己给的关节角，不依赖模型）；
                        // 肘部判据需要模型给的 `elbow_angle_deg` ⇒ 这里传 None 就**不猜**。
                        let faces = rgx_kin::ik::classify_singular_faces(
                            &seed,
                            None,
                            rgx_kin::ik::SINGULAR_TOL_DEG,
                        );
                        let names: Vec<&str> = faces.iter().map(|f| f.as_str()).collect();
                        eprintln!(
                            "IK FAILED from the given seed: residual too large to be a numerical miss (seed=[{:.3}, {:.3}, {:.3}, {:.3}, {:.3}, {:.3}])",
                            seed[0], seed[1], seed[2], seed[3], seed[4], seed[5]
                        );
                        if names.is_empty() {
                            eprintln!(
                                "  seed is not on a singular face ⇒ genuinely out of reach from this branch (try another seed or check the pose)"
                            );
                        } else {
                            eprintln!(
                                "  seed sits on singular face(s): {} ⇒ one DOF is lost there; nudge J5 off 0/±180 (wrist pole) or move off the arm line (elbow) before solving",
                                names.join(", ")
                            );
                        }
                        return ExitCode::FAILURE;
                    }
                    Err(e) => {
                        eprintln!("IK FAILED: {e}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            Ok(v) => {
                eprintln!("--seed needs 6 numbers, got {}", v.len());
                return ExitCode::from(2);
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    }

    match rgx_kin::ik::solve(model.as_dyn(), &target, &opts) {
        Ok(sols) => {
            if json {
                let out = serde_json::json!({
                    "model": model.name(),
                    "model_kind": model.kind(),
                    "target": {"x": target.x, "y": target.y, "z": target.z,
                               "w": target.w, "p": target.p, "r": target.r},
                    "solutions": sols.iter().map(|s| serde_json::json!({
                        "joints": s.joints, "pos_err_mm": s.pos_err_mm,
                        "ori_err_deg": s.ori_err_deg, "iterations": s.iterations,
                    })).collect::<Vec<_>>(),
                    "calibrated": false,
                    "config_mapping": "not implemented (needs ROBOGUIDE calibration)",
                });
                println!("{out}");
            } else {
                println!(
                    "IK model={} solutions={} (按残差升序)",
                    model.name(),
                    sols.len()
                );
                for (k, s) in sols.iter().enumerate() {
                    println!(
                        "  #{} joints=[{:.4}, {:.4}, {:.4}, {:.4}, {:.4}, {:.4}] pos_err={:.6}mm ori_err={:.6}deg iter={}",
                        k,
                        s.joints[0],
                        s.joints[1],
                        s.joints[2],
                        s.joints[3],
                        s.joints[4],
                        s.joints[5],
                        s.pos_err_mm,
                        s.ori_err_deg,
                        s.iterations
                    );
                }
                println!("note: 构型（N/F·U/D·T/B）未映射；FK 未与 ROBOGUIDE 校准（issue #2 S4）");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("IK FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth_ls(body_pos: &str, mn: &str) -> String {
        format!(
            "/PROG SYNTH
/ATTR
/MN
{mn}/POS
{body_pos}/END
"
        )
    }

    const JOINT_POS: &str = "P[1]{
   GP1:
	UF : 0, UT : 1,
	J1= 10.000 deg, J2= 0.000 deg, J3= 0.000 deg,
	J4= 0.000 deg, J5= 0.000 deg, J6= 0.000 deg
};
";
    const JOINT_POS2: &str = "P[2]{
   GP1:
	UF : 0, UT : 1,
	J1= 40.000 deg, J2= 0.000 deg, J3= 0.000 deg,
	J4= 0.000 deg, J5= 0.000 deg, J6= 0.000 deg
};
";
    const CART_POS: &str = "P[3]{
   GP1:
   UF : 0, UT : 1,
   X = 465.000, Y = 0.000, Z = 365.000,
   W = 180.000, P = -90.000, R = 0.000
};
";
    const CART_POS2: &str = "P[4]{
   GP1:
   UF : 0, UT : 1,
   X = 565.000, Y = 0.000, Z = 365.000,
   W = 180.000, P = -90.000, R = 0.000
};
";

    #[test]
    fn ls_joint_program_maps_to_joint_moves() {
        let src = synth_ls(
            &format!("{JOINT_POS}{JOINT_POS2}"),
            "   1:  J P[1] 0.5sec FINE    ;
   2:  J P[2] 0.5sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("synth ls must parse");
        let conv = moves_from_ls(&ls, None, None, None, None).expect("joint program must convert");
        assert_eq!(conv.moves.len(), 2);
        match &conv.moves[1].segment {
            rgx_kin::traj::Segment::Joint { from, to } => {
                assert!((from[0] - 10.0).abs() < 1e-9);
                assert!((to[0] - 40.0).abs() < 1e-9);
            }
            other => panic!("expected joint segment, got {other:?}"),
        }
        assert!(conv.notes.iter().any(|n| n.contains("零长度")));
    }

    #[test]
    fn ls_cartesian_program_maps_to_linear_and_circular() {
        let src = synth_ls(
            &format!("{CART_POS}{CART_POS2}"),
            "   1:  L P[3] 200mm/sec FINE    ;
   2:  C P[4] P[3] 100mm/sec CNT50    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("synth ls must parse");
        let conv =
            moves_from_ls(&ls, None, None, None, None).expect("cartesian program must convert");
        assert_eq!(conv.moves.len(), 2);
        assert!(matches!(
            conv.moves[0].segment,
            rgx_kin::traj::Segment::Linear { .. }
        ));
        assert!(matches!(
            conv.moves[1].segment,
            rgx_kin::traj::Segment::Circular { .. }
        ));
        assert_eq!(
            conv.moves[1].termination,
            rgx_kin::traj::Termination::Cnt(50)
        );
    }

    #[test]
    fn ls_percent_speed_needs_envelope_or_explicit_assumption() {
        let src = synth_ls(
            CART_POS,
            "   1:  L P[3] 100% FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("synth ls must parse");
        let err = moves_from_ls(&ls, None, None, None, None)
            .expect_err("percent speed must not be guessed");
        assert!(err.contains("速度包络"), "{err}");
        let conv = moves_from_ls(&ls, Some(1.5), None, None, None)
            .expect("explicit assumption is allowed");
        assert_eq!(conv.moves[0].speed, rgx_kin::traj::Speed::Seconds(1.5));
        assert!(conv.notes.iter().any(|n| n.contains("assume-seconds")));
    }

    #[test]
    fn ls_joint_move_to_cartesian_position_needs_ik() {
        let src = synth_ls(
            CART_POS,
            "   1:  J P[3] 0.5sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("synth ls must parse");
        let err = moves_from_ls(&ls, None, None, None, None).expect_err("J to XYZWPR needs IK");
        assert!(err.contains("IK"), "{err}");
    }

    /// 合成 6 轴机型（`tests/fixtures/synth6-3d.def`，无厂商数据）。
    fn synth6_model() -> rgx_kin::model::RobotModel {
        let path = format!(
            "{}/../../tests/fixtures/synth6-3d.def",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(&path).expect("read synth6 def");
        rgx_kin::model::parse_robot_def(&text).expect("parse synth6 def")
    }

    #[test]
    fn ls_joint_move_to_xyzwpr_position_converts_via_ik() {
        // 目标位姿先由 FK 造出来（同一个模型），这样 IK 一定有解
        let model = synth6_model();
        let want_j = [5.0, 10.0, -6.0, 8.0, -4.0, 12.0];
        let target = rgx_kin::fk::forward(&model, &want_j)
            .expect("fk")
            .tcp_pose();
        let pose_line = format!(
            "P[9]{{
   GP1:
   UF : 0, UT : 0,
   X = {:.6}, Y = {:.6}, Z = {:.6},
   W = {:.6}, P = {:.6}, R = {:.6}
}};
",
            target.x, target.y, target.z, target.w, target.p, target.r
        );
        let src = synth_ls(
            &pose_line,
            "   1:  J P[9] 0.5sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");

        // 不给模型：必须报错并指明 --model
        let err = moves_from_ls(&ls, None, None, None, None).expect_err("needs a model for IK");
        assert!(err.contains("--model"), "{err}");

        let conv =
            moves_from_ls(&ls, None, Some(&model), None, None).expect("IK conversion must work");
        assert_eq!(conv.moves.len(), 1);
        assert!(
            conv.notes.iter().any(|n| n.contains("跨形态转换")),
            "{:?}",
            conv.notes
        );
        match &conv.moves[0].segment {
            rgx_kin::traj::Segment::Joint { to, .. } => {
                // 判据：解出来的关节角喂回 FK，必须回到目标位姿（≤1e-3mm）
                let back = rgx_kin::fk::forward(&model, to).expect("fk").tcp_pose();
                let d = ((back.x - target.x).powi(2)
                    + (back.y - target.y).powi(2)
                    + (back.z - target.z).powi(2))
                .sqrt();
                assert!(d <= 1e-3, "FK round-trip {d}mm > 1e-3mm; got {to:?}");
            }
            other => panic!("expected joint segment, got {other:?}"),
        }
    }

    #[test]
    fn moves_from_ls_with_prepared_rejects_pure_j_mismatch_and_missing_model_at_entry() {
        let model = synth6_model();
        let other = synth6_model();
        // 纯 J 段（零 L/C、零跨形态 IK）：旧实现跳过校验静默 Ok，现在入口必须早拒。
        let joint_src = synth_ls(
            &format!("{JOINT_POS}{JOINT_POS2}"),
            "   1:  J P[1] 0.5sec FINE    ;\n   2:  J P[2] 0.5sec FINE    ;\n",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&joint_src).expect("parse");
        let prepared = rgx_kin::fk::PreparedModel::new(&model);
        assert!(prepared.matches(&model));

        // 匹配的 model + prepared：纯 J 仍正常通过且 0 构造。
        rgx_kin::fk::reset_prepared_model_test_counters();
        let ok = moves_from_ls_with_prepared(&ls, None, Some(&model), None, None, Some(&prepared))
            .expect("matching prepared on pure-J program must work");
        assert_eq!(ok.moves.len(), 2);
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters(),
            (0, 0),
            "纯 J 段复用 prepared 不得构造"
        );

        // 错配 RobotModel 实例：纯 J 段也必须在入口 Err 并点名 PreparedModel。
        assert!(!prepared.matches(&other));
        let err = moves_from_ls_with_prepared(&ls, None, Some(&other), None, None, Some(&prepared))
            .expect_err("pure-J program with mismatched PreparedModel must be rejected");
        assert!(err.contains("PreparedModel"), "{err}");
        assert!(err.contains("不匹配"), "{err}");

        // model=None + prepared=Some：入口直接 Err（不再等 IK 才报 --model）。
        let err = moves_from_ls_with_prepared(&ls, None, None, None, None, Some(&prepared))
            .expect_err("model=None with prepared=Some must be rejected");
        assert!(err.contains("PreparedModel"), "{err}");
        assert!(err.contains("model"), "{err}");
    }

    #[test]
    fn ls_cross_form_loop_constructs_prepared_model_once_and_rejects_mismatch() {
        let model = synth6_model();
        let want_j = [5.0, 10.0, -6.0, 8.0, -4.0, 12.0];
        let target = rgx_kin::fk::forward(&model, &want_j)
            .expect("fk")
            .tcp_pose();
        let pose_line = format!(
            "P[9]{{\n   GP1:\n   UF : 0, UT : 0,\n   X = {:.6}, Y = {:.6}, Z = {:.6},\n   W = {:.6}, P = {:.6}, R = {:.6}\n}};\n",
            target.x, target.y, target.z, target.w, target.p, target.r
        );
        // 两条 J→XYZWPR（跨形态 IK）：旧路径逐句重建 PreparedModel，新路径整份程序只构 1 次。
        let src = synth_ls(
            &pose_line,
            "   1:  J P[9] 0.5sec FINE    ;\n   2:  J P[9] 0.5sec FINE    ;\n",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");

        rgx_kin::fk::reset_prepared_model_test_counters();
        let conv = moves_from_ls(&ls, None, Some(&model), None, None)
            .expect("multi-statement IK conversion must work");
        let (constructions, probe_fk) = rgx_kin::fk::prepared_model_test_counters();
        assert_eq!(conv.moves.len(), 2);
        assert_eq!(
            constructions, 1,
            "整份 .ls 跨形态循环（2 条 IK）只能构造 1 次 PreparedModel"
        );
        assert!(probe_fk > 0, "PreparedModel::new 的 FK 探测应计数");

        // 传入外部 prepared：复用 0 构造，且输出一致。
        let prepared = rgx_kin::fk::PreparedModel::new(&model);
        rgx_kin::fk::reset_prepared_model_test_counters();
        let conv2 =
            moves_from_ls_with_prepared(&ls, None, Some(&model), None, None, Some(&prepared))
                .expect("prepared reuse must work");
        assert_eq!(rgx_kin::fk::prepared_model_test_counters(), (0, 0));
        assert_eq!(conv.moves, conv2.moves, "复用预构造链不得改变结果");

        // 错配 prepared（另一份 RobotModel 实例）必须报错，不静默混算。
        let other = synth6_model();
        assert!(!prepared.matches(&other));
        let err = moves_from_ls_with_prepared(&ls, None, Some(&other), None, None, Some(&prepared))
            .expect_err("mismatched PreparedModel must be rejected");
        assert!(err.contains("PreparedModel"), "{err}");

        // 纯关节程序（无需 IK）即便给了 model 也不应构造 PreparedModel。
        let joint_src = synth_ls(
            &format!("{JOINT_POS}{JOINT_POS2}"),
            "   1:  J P[1] 0.5sec FINE    ;\n   2:  J P[2] 0.5sec FINE    ;\n",
        );
        let joint_ls = rgx_fmt::ls::LsFile::parse(&joint_src).expect("parse");
        rgx_kin::fk::reset_prepared_model_test_counters();
        moves_from_ls(&joint_ls, None, Some(&model), None, None).expect("joint program");
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters(),
            (0, 0),
            "纯 J 程序不需要 PreparedModel"
        );
    }

    #[test]
    fn ls_linear_move_from_joint_position_converts_via_fk() {
        let model = synth6_model();
        let src = synth_ls(
            &format!("{JOINT_POS}{CART_POS}"),
            "   1:  J P[1] 0.5sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let err = moves_from_ls(&ls, None, None, None, None).expect_err("needs a model for FK");
        assert!(err.contains("--model"), "{err}");

        let conv =
            moves_from_ls(&ls, None, Some(&model), None, None).expect("FK conversion must work");
        assert_eq!(conv.moves.len(), 2);
        assert!(matches!(
            conv.moves[1].segment,
            rgx_kin::traj::Segment::Linear { .. }
        ));
    }

    /// `PR[n]` / 偏移的目标在控制器里 ⇒ **这一条跳过并记账**，不中止整条链。
    ///
    /// 为什么要这么改（2026-11-30 真实产线实测）：`PICK_MP01F.LS`（280L，13 条运动）
    /// 里只有第 1 条是 `J PR[10]`，其余 12 条都能算。原先一条就返回 `Err`
    /// ⇒ 整份体检报告作废、Agent 拿不到任何可达性结论，闭环走不下去。
    /// 给了 PR 表，`J PR[n]` 就必须和 `P[n]` 完全等价 —— 这一条是
    /// 「`$PR[n]` 阻塞在 mcp」那个判断的直接反证（缺的是本仓的收端，不是对方能力）。
    #[test]
    fn a_pr_table_makes_a_position_register_as_good_as_a_teached_point() {
        let model = synth6_model();
        let src = synth_ls(
            CART_POS,
            "   1:  L PR[10] 200mm/sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");

        // ① 没表 ⇒ 照旧跳过并记账
        let none =
            moves_from_ls(&ls, None, None, None, None).expect("PR without a table is not fatal");
        assert_eq!(none.moves.len(), 1);
        assert_eq!(none.unresolved.len(), 1);
        assert!(
            none.unresolved[0].reason.contains("--pr-table"),
            "缺表时要告诉用户怎么补：{}",
            none.unresolved[0].reason
        );

        // ② 有表 ⇒ 两条都算，且和 P[3] 走同一条路
        let table = rgx_fmt::va::parse_table_text(
            "PR[10]
             'PICK_MP01'  Group: 1  Config: N U T, 0, 0, 0
             X: 465.000  Y: 0.000  Z: 365.000
             W: 180.000  P: -90.000  R: 0.000
",
        )
        .expect("parse pr table");
        let conv = moves_from_ls(&ls, None, Some(&model), Some(&table), None)
            .expect("PR with a table must work");
        assert_eq!(conv.moves.len(), 2, "两条都要算进来");
        assert_eq!(conv.unresolved.len(), 0, "有值就不该再记 unresolved");
    }

    /// PR 表 JSON 的 index/group/uf/ut 不得 `as u32` 静默截断（2^32 会回绕成 0
    /// 并覆盖已有 PR[0]）；超界必须显式 INVALID/PR[...] 拒绝，不落表。
    #[test]
    fn pr_table_json_rejects_u32_overflow_without_wrapping_or_overwriting() {
        let dir = std::env::temp_dir().join(format!(
            "rgx_pr_table_u32_overflow_test_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("prs.json");

        // 2^32 边界：index/group/uf/ut 各自越界都必须拒绝（index 越界旧实现会回绕成 0，
        // 把前面合法的 PR[0] 覆盖掉）。
        let cases: [(&str, &str); 6] = [
            (
                r#"{"prs":[{"index":0,"xyzwpr":[1,2,3,4,5,6]},{"index":4294967296,"xyzwpr":[9,9,9,9,9,9]}]}"#,
                "PR[4294967296]",
            ),
            (
                r#"[{"index":4294967296,"xyzwpr":[1,2,3,4,5,6]}]"#,
                "PR[4294967296]",
            ),
            (
                r#"{"4294967296":{"xyzwpr":[1,2,3,4,5,6]}}"#,
                "PR[4294967296]",
            ),
            (
                r#"{"prs":[{"index":1,"group":4294967296,"xyzwpr":[1,2,3,4,5,6]}]}"#,
                "PR[1]",
            ),
            (
                r#"{"prs":[{"index":1,"uf":4294967296,"xyzwpr":[1,2,3,4,5,6]}]}"#,
                "PR[1]",
            ),
            (
                r#"{"prs":[{"index":1,"ut":4294967296,"xyzwpr":[1,2,3,4,5,6]}]}"#,
                "PR[1]",
            ),
        ];
        for (text, anchor) in cases {
            std::fs::write(&path, text).expect("write");
            let err = load_pr_table(&path).expect_err("2^32 超界字段必须拒绝，不得截断回绕");
            assert!(err.contains("INVALID"), "{text}: 应含 INVALID：{err}");
            assert!(err.contains(anchor), "{text}: 错误应点名 {anchor}：{err}");
            assert!(err.contains("u32"), "{text}: 应说明 u32 超界：{err}");
        }

        // 正控：u32::MAX 合法且四个字段逐位保留；合法输入仍可读。
        std::fs::write(
            &path,
            r#"{"prs":[{"index":4294967295,"group":4294967295,"uf":4294967295,"ut":4294967295,"xyzwpr":[1,2,3,4,5,6]}]}"#,
        )
        .expect("write");
        let table = load_pr_table(&path).expect("u32::MAX must be accepted");
        let e = table.get(u32::MAX).expect("PR[u32::MAX]");
        assert_eq!(e.group, u32::MAX);
        assert_eq!(e.uf, u32::MAX);
        assert_eq!(e.ut, u32::MAX);
        assert_eq!(e.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 表里「有这条但没值」与「表里没这条」必须说成两件事，且**都不当零位姿**。
    #[test]
    fn an_uninitialized_pr_is_reported_as_valueless_not_as_the_origin() {
        let src = synth_ls(
            CART_POS,
            "   1:  L PR[10] 200mm/sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let table = rgx_fmt::va::parse_table_text(
            "PR[10]
  '' Uninitialized
",
        )
        .expect("parse table");
        let conv = moves_from_ls(&ls, None, None, Some(&table), None).expect("not fatal");
        assert_eq!(conv.moves.len(), 1, "没值的 PR 不许当成一个可算的目标");
        assert_eq!(conv.unresolved.len(), 1);
        assert!(
            conv.unresolved[0].reason.contains("没有值"),
            "空读要说出是空读：{}",
            conv.unresolved[0].reason
        );
        assert!(
            conv.unresolved[0].reason.contains("Uninitialized"),
            "要带上控制器原话：{}",
            conv.unresolved[0].reason
        );

        // 表里没这条 ⇒ 另一种说法
        let other = rgx_fmt::va::parse_table_text(
            "PR[3]
  X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6
",
        )
        .expect("parse table");
        let conv2 = moves_from_ls(&ls, None, None, Some(&other), None).expect("not fatal");
        assert!(
            conv2.unresolved[0].reason.contains("不在 --pr-table"),
            "缺条目要说「表里没有」：{}",
            conv2.unresolved[0].reason
        );
    }

    /// 给了帧表，非零 UF/UT 就必须**真的被应用**（而不是照旧打「未应用」）。
    #[test]
    fn a_frame_table_actually_converts_a_framed_position() {
        // CART_POS 里 UF:0 UT:1 ⇒ 工具 1 生效
        let src = synth_ls(
            CART_POS,
            "   1:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");

        // 没表 ⇒ 说「未应用」（并告诉用户缺什么）
        let none = moves_from_ls(&ls, None, None, None, None).expect("no frames is not fatal");
        assert!(
            none.notes.iter().any(|n| n.contains("未应用用户/工具帧")),
            "{:?}",
            none.notes
        );

        // 有表（工具 1 = 法兰前方 10mm）⇒ 应用后位姿要沿 X 少 10mm
        let mut fs = frames::FrameSet::new();
        fs.tool
            .insert(1, rgx_kin::pose::Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        let with = moves_from_ls(&ls, None, None, None, Some(&fs)).expect("frames must not break");
        assert!(
            with.notes
                .iter()
                .any(|n| n.contains("已按 --frames 表换算")),
            "{:?}",
            with.notes
        );
        assert!(
            !with.notes.iter().any(|n| n.contains("未应用用户/工具帧")),
            "应用了就不许再说未应用：{:?}",
            with.notes
        );
        match &with.moves[0].segment {
            rgx_kin::traj::Segment::Linear { to, .. } => {
                // 工具偏移在**法兰系**里是 +10mm（沿法兰 X）。夹具姿态 P=-90 ⇒
                // 法兰 X 指向世界 −Z ⇒ 退掉这个工具会让世界 Z 减 10（365 → 355），
                // 而世界 X 不变。**这正是「按法兰系变换，不是按世界系平移」的证据**：
                // 若错写成世界系直接减 10，X 会变 455 而 Z 不动。
                assert!((to.x - 465.0).abs() < 1e-6, "世界 X 不该变：{to:?}");
                assert!(
                    (to.z - 355.0).abs() < 1e-6,
                    "法兰 X→世界 -Z，退偏后 Z=355：{to:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    /// 帧表里**没有**这个号 ⇒ 必须明说缺哪个，且**不许**当零帧混过去。
    #[test]
    fn a_missing_frame_entry_is_reported_and_not_treated_as_zero() {
        let src = synth_ls(
            CART_POS,
            "   1:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        // 只给 user，不给 tool 1 ⇒ UT:1 缺表
        let mut fs = frames::FrameSet::new();
        fs.user.insert(1, rgx_kin::pose::Pose::ZERO);
        let conv =
            moves_from_ls(&ls, None, None, None, Some(&fs)).expect("missing frame is not fatal");
        assert!(
            conv.notes.iter().any(|n| n.contains("$MNUTOOL[1]")),
            "要点名缺哪张表哪一号：{:?}",
            conv.notes
        );
        assert!(
            conv.notes.iter().any(|n| n.contains("不当零帧")),
            "要说明为什么不拿 0 顶替：{:?}",
            conv.notes
        );
        // 位姿必须**保持原样**（没被偷偷改）
        match &conv.moves[0].segment {
            rgx_kin::traj::Segment::Linear { to, .. } => {
                assert!((to.x - 465.0).abs() < 1e-9, "缺表时不许动位姿：{to:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 圆弧经由点带非零 UF/UT：与终点走同一 helper，必须被换算；缺表也必须进
    /// frames_missing/note（旧实现只换算终点/起点，经由点留在用户系）。
    #[test]
    fn a_circle_via_point_uses_the_same_frame_table_conversion_as_the_target() {
        let src = synth_ls(
            "P[1]{
   GP1:
   UF : 1, UT : 0,
   X = 200.000, Y = 0.000, Z = 100.000,
   W = 180.000, P = -90.000, R = 0.000
};
P[2]{
   GP1:
   UF : 0, UT : 0,
   X = 300.000, Y = 0.000, Z = 100.000,
   W = 180.000, P = -90.000, R = 0.000
};
",
            "   1:  C P[1] P[2] 100mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");

        // 有表（用户 1 = X+100）⇒ 经由点也必须从 200 换算到 300；终点是零帧不变。
        let mut fs = frames::FrameSet::new();
        fs.user
            .insert(1, rgx_kin::pose::Pose::new(100.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        let conv =
            moves_from_ls(&ls, None, None, None, Some(&fs)).expect("via frames must not fail");
        match &conv.moves[0].segment {
            rgx_kin::traj::Segment::Circular { via, to, .. } => {
                assert!(
                    (via.x - 300.0).abs() < 1e-9,
                    "经由点必须按 UF1 换算：{via:?}"
                );
                assert!(
                    (via.y).abs() < 1e-9 && (via.z - 100.0).abs() < 1e-9,
                    "{via:?}"
                );
                assert!((to.x - 300.0).abs() < 1e-9, "终点零帧保持原样：{to:?}");
            }
            other => panic!("expected circular, got {other:?}"),
        }
        assert!(
            conv.notes
                .iter()
                .any(|n| n.contains("已按 --frames 表换算")),
            "经由点换算必须留下已应用 note：{:?}",
            conv.notes
        );

        // 缺帧表（只给 user 2）⇒ 缺的是经由点的 UF1，必须点名且位姿不动。
        let mut missing = frames::FrameSet::new();
        missing.user.insert(2, rgx_kin::pose::Pose::ZERO);
        let conv_missing = moves_from_ls(&ls, None, None, None, Some(&missing))
            .expect("missing via frame is not fatal");
        assert!(
            conv_missing
                .notes
                .iter()
                .any(|n| n.contains("$MNUFRAME[1]") && n.contains("不当零帧")),
            "经由点缺帧必须进缺表 note：{:?}",
            conv_missing.notes
        );
        match &conv_missing.moves[0].segment {
            rgx_kin::traj::Segment::Circular { via, .. } => {
                assert!(
                    (via.x - 200.0).abs() < 1e-9,
                    "缺表时经由点不许被篡改：{via:?}"
                );
            }
            other => panic!("expected circular, got {other:?}"),
        }
    }

    /// 零帧（UF0/UT0）在给/不给帧表时都不换算、不计入 framed_positions。
    #[test]
    fn zero_frames_are_identity_for_circle_via_and_target() {
        let src = synth_ls(
            "P[1]{
   GP1:
   UF : 0, UT : 0,
   X = 200.000, Y = 0.000, Z = 100.000,
   W = 180.000, P = -90.000, R = 0.000
};
P[2]{
   GP1:
   UF : 0, UT : 0,
   X = 300.000, Y = 0.000, Z = 100.000,
   W = 180.000, P = -90.000, R = 0.000
};
",
            "   1:  C P[1] P[2] 100mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let mut fs = frames::FrameSet::new();
        fs.user
            .insert(1, rgx_kin::pose::Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        let conv =
            moves_from_ls(&ls, None, None, None, Some(&fs)).expect("zero frames must be no-op");
        match &conv.moves[0].segment {
            rgx_kin::traj::Segment::Circular { via, to, .. } => {
                assert!((via.x - 200.0).abs() < 1e-9, "零帧 via 不变：{via:?}");
                assert!((to.x - 300.0).abs() < 1e-9, "零帧 to 不变：{to:?}");
            }
            other => panic!("expected circular, got {other:?}"),
        }
        assert!(
            !conv.notes.iter().any(|n| n.contains("UF/UT")),
            "零帧不该有任何帧说明：{:?}",
            conv.notes
        );
    }

    /// 帧表的文本解析：`$MNUFRAME[n]` 与 `$MNUTOOL[n]` 分开进两张表，
    /// 且 `.va` 块里 W/R 的反序必须被正确处理（实测定案的钉子）。
    #[test]
    fn the_frame_table_text_parser_separates_the_two_tables() {
        let dir = std::env::temp_dir().join("rgx_frames_parse_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("frames.txt");
        std::fs::write(
            &path,
            "$MNUFRAME[1]  X: 100.000 Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
             $MNUTOOL[2]   X: 10.000  Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
",
        )
        .expect("write");
        let fs = load_frames(&path).expect("parse frames");
        assert_eq!(fs.user.len(), 1);
        assert_eq!(fs.tool.len(), 1);
        assert!((fs.user.get(1).unwrap().x - 100.0).abs() < 1e-9);
        assert!((fs.tool.get(2).unwrap().x - 10.0).abs() < 1e-9);
        assert!(fs.user.get(2).is_none(), "两表不许串号");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 缺分量的一行必须报错，不许用 0 补齐冒充。
    #[test]
    fn a_frame_line_with_missing_components_is_rejected() {
        let dir = std::env::temp_dir().join("rgx_frames_bad_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("frames.txt");
        std::fs::write(
            &path,
            "$MNUFRAME[1]  X: 1.000 Y: 2.000 Z: 3.000 W: 0.000
",
        )
        .expect("write");
        let err = load_frames(&path).expect_err("partial line must be rejected");
        assert!(err.contains("缺 X/Y/Z/W/P/R"), "{err}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 帧表 `.va` 解析：非有限分量（1e999 / 1e309 等）必须在进入 FrameTable 前被拒。
    #[test]
    fn va_nonfinite_frame_components_are_rejected_with_field_and_line() {
        let fields = ["X", "Y", "Z", "W", "P", "R"];
        let dir = std::env::temp_dir().join("rgx_frames_nonfinite_va_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("frames.va");
        for (bad_idx, field) in fields.iter().enumerate() {
            for bad in ["1e999", "-1e999", "1e309"] {
                let parts: Vec<String> = fields
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let v = if i == bad_idx { bad } else { "0.000" };
                        format!("{label}: {v}")
                    })
                    .collect();
                let body = parts.join("  ");
                let line = format!("$MNUFRAME[1]  {body}\n");
                std::fs::write(&path, &line).expect("write");
                let err = load_frames(&path).expect_err("non-finite component must be rejected");
                assert!(err.contains("非有限") && err.contains("overflow"), "{err}");
                assert!(
                    err.contains(&format!("分量 {field}")),
                    "要点名分量 {field}: {err}"
                );
                assert!(err.contains("user[1]"), "{err}");
                assert!(err.contains("第 1 行"), "{err}");
                assert!(err.contains("frames.va"), "{err}");
                assert!(
                    frame_from_va(&body).is_none(),
                    "frame_from_va 本身也必须拒绝 {field}={bad}"
                );
            }
        }
        // 先合法后非法：错误必须指向第 2 行，且整个 load 返回 Err（没有半份 FrameTable 外泄）。
        std::fs::write(
            &path,
            "$MNUFRAME[1]  X: 1.000 Y: 2.000 Z: 3.000 W: 0.000 P: 0.000 R: 0.000
$MNUFRAME[2]  X: 0.000 Y: 1e999 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
",
        )
        .expect("write");
        let err = load_frames(&path).expect_err("任何一行非有限都必须让整表失败");
        assert!(
            err.contains("第 2 行") && err.contains("user[2]") && err.contains("分量 Y"),
            "{err}"
        );
        // 正控：合法帧（负数/小数/科学计数）仍必须加载，且 .va 的 W/R 语义不变。
        std::fs::write(
            &path,
            "$MNUFRAME[1]  X: -1.25 Y: 0.000 Z: 3.5e2 W: 90.000 P: 0.000 R: 0.000
$MNUTOOL[2]  X: 10.000 Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
",
        )
        .expect("write");
        let fs = load_frames(&path).expect("finite frame must load");
        let u = fs.user.get(1).expect("user frame 1");
        let expect = frames::frame_pose(-1.25, 0.0, 350.0, 90.0, 0.0, 0.0);
        assert_eq!(
            (u.x, u.y, u.z, u.w, u.p, u.r),
            (expect.x, expect.y, expect.z, expect.w, expect.p, expect.r)
        );
        assert_eq!(u.x, -1.25);
        assert_eq!(u.z, 350.0);
        assert!((u.w - 90.0).abs() < 1e-9 && u.p.abs() < 1e-9 && u.r.abs() < 1e-9);
        assert_eq!(fs.tool.get(2).map(|p| p.x), Some(10.0));
        assert_eq!(fs.user.len(), 1);
        assert_eq!(fs.tool.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// JSON 帧表：非有限/超范围数、null/字符串/错个数/多余字段一律拒绝，
    /// 错误带路径+表+帧号+分量；合法 digits/小数/科学计数/0/-0 精确通过。
    #[test]
    fn json_nonfinite_and_malformed_frame_components_are_rejected_with_context() {
        let fields = ["X", "Y", "Z", "W", "P", "R"];
        let dir = std::env::temp_dir().join("rgx_frames_nonfinite_json_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("frames.json");
        for (bad_idx, field) in fields.iter().enumerate() {
            for bad in ["1e309", "1e999", "-1e999", "1e400"] {
                let comps: Vec<String> = (0..6)
                    .map(|i| {
                        if i == bad_idx {
                            bad.to_string()
                        } else {
                            "0".to_string()
                        }
                    })
                    .collect();
                std::fs::write(
                    &path,
                    format!(r#"{{"user":{{"7":[{}]}}}}"#, comps.join(",")),
                )
                .expect("write");
                let err = load_frames(&path).expect_err("non-finite JSON frame must be rejected");
                assert!(err.contains("frames.json"), "{err}");
                assert!(err.contains("user[7]"), "{err}");
                assert!(
                    err.contains(&format!("分量 {field}")),
                    "要点名分量 {field}: {err}"
                );
                assert!(err.contains("非有限") && err.contains("overflow"), "{err}");
                assert!(err.contains(bad), "错误带原字面量: {err}");
            }
        }
        let malformed = [
            (r#"{"user":{"1":[null,0,0,0,0,0]}}"#, "user[1]", "分量 X"),
            (r#"{"user":{"1":[0,"0",0,0,0,0]}}"#, "user[1]", "分量 Y"),
            (r#"{"user":{"1":[0,0,0,0,0]}}"#, "user[1]", "实际 5 个"),
            (r#"{"user":{"1":[0,0,0,0,0,0,0]}}"#, "user[1]", "实际 7 个"),
            (r#"{"tool":{"1":{"x":0}}}"#, "tool[1]", "实际是对象"),
            (
                r#"{"user":{"1":[0,0,0,0,0,0]},"extra":1}"#,
                "extra",
                "未知字段",
            ),
            (r#"{"user":{"1":[0,0,true,0,0,0]}}"#, "user[1]", "分量 Z"),
            (
                r#"{"user":{"1":[0,0,0,0,0,0]},"tool":null}"#,
                "tool",
                "必须是对象",
            ),
        ];
        for (text, want_a, want_b) in malformed {
            std::fs::write(&path, text).expect("write");
            let err = load_frames(&path).expect_err("malformed JSON frame must be rejected");
            assert!(err.contains("frames.json"), "{text}: {err}");
            assert!(err.contains(want_a), "{text}: 应含 {want_a}: {err}");
            assert!(err.contains(want_b), "{text}: 应含 {want_b}: {err}");
        }
        // 正控：合法负数/小数/科学计数/0/-0 逐位通过，JSON [x,y,z,w,p,r] 映射不变。
        std::fs::write(
            &path,
            r#"{
  "user": {
    "1": [-1.25, 0.0, 3.5e2, -0.0, 1e-3, -2.5E-2],
    "2": [1e308, -1e308, 0, 0, 0, 0]
  },
  "tool": {"3": [0, -0.0, 100.5, 90, 0, 0]}
}"#,
        )
        .expect("write");
        let fs = load_frames(&path).expect("finite JSON frames must load");
        let u = fs.user.get(1).expect("user[1]");
        assert_eq!(u.x, -1.25);
        assert_eq!(u.y.to_bits(), 0.0f64.to_bits());
        assert_eq!(u.z, 350.0);
        assert_eq!(u.w.to_bits(), (-0.0f64).to_bits());
        assert_eq!(u.p, 1e-3);
        assert_eq!(u.r, -2.5e-2);
        let u2 = fs.user.get(2).expect("user[2]");
        assert_eq!((u2.x, u2.y), (1e308, -1e308));
        let t = fs.tool.get(3).expect("tool[3]");
        assert_eq!((t.x, t.y), (0.0, -0.0));
        assert_eq!(t.y.to_bits(), (-0.0f64).to_bits());
        assert_eq!(t.z, 100.5);
        assert_eq!(t.w, 90.0);
        assert_eq!(fs.user.len(), 2);
        assert_eq!(fs.tool.len(), 1);
        // 单表形态 `{"1":[...]}` 仍按 user 表处理（不变）。
        std::fs::write(&path, r#"{"1":[-1.25,2,3,4,5,6]}"#).expect("write");
        let single = load_frames(&path).expect("single-table JSON must load");
        assert_eq!(single.user.get(1).map(|p| p.x), Some(-1.25));
        assert_eq!(single.tool.len(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 反假绿：坏 `--frames` 走 `rgx check` 必须非 0（输入错 exit 2），绝不允许 PASS。
    #[test]
    fn bad_frames_file_fails_check_cli_not_pass() {
        let dir = std::env::temp_dir().join("rgx_frames_bad_cli_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let program = dir.join("prog.ls");
        let src = synth_ls(
            CART_POS,
            "   1:  L P[3] 200mm/sec FINE    ;
",
        );
        std::fs::write(&program, src).expect("write ls");
        let model = format!(
            "{}/../../tests/fixtures/synth6-3d.def",
            env!("CARGO_MANIFEST_DIR")
        );
        let bad_va = dir.join("bad.va");
        std::fs::write(
            &bad_va,
            "$MNUFRAME[1]  X: 1e999 Y: 0.000 Z: 0.000 W: 0.000 P: 0.000 R: 0.000
",
        )
        .expect("write bad va");
        let bad_json = dir.join("bad.json");
        std::fs::write(&bad_json, r#"{"user":{"1":[1e309,0,0,0,0,0]}}"#).expect("write bad json");
        let prog_s = program.to_string_lossy().into_owned();
        let va_s = bad_va.to_string_lossy().into_owned();
        let json_s = bad_json.to_string_lossy().into_owned();
        for bad in [&va_s, &json_s] {
            let args = [
                prog_s.as_str(),
                "--model",
                model.as_str(),
                "--frames",
                bad.as_str(),
            ];
            let code = crate::check::run(&args);
            assert_ne!(code, ExitCode::SUCCESS, "坏 --frames 不得 PASS（{bad}）");
            assert_eq!(
                code,
                ExitCode::from(2),
                "坏 --frames 应是输入错 exit 2（{bad}）"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 可达性取点也必须认 PR（否则「N/M 点可达」的分母和运动语句数对不上）。
    #[test]
    fn reach_targets_include_only_the_prs_the_program_actually_uses() {
        let model = synth6_model();
        let src = synth_ls(
            CART_POS,
            "   1:  L PR[10] 200mm/sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let dir = std::env::temp_dir().join("rgx_pr_reach_test");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("PROG.LS");
        std::fs::write(&path, &src).expect("write ls");

        // 表里有 10 和 99，但程序只引用 10 ⇒ 99 不许进分母
        let table = rgx_fmt::va::parse_table_text(
            "PR[10]
  X: 465 Y: 0 Z: 365 W: 180 P: -90 R: 0
             PR[99]
  X: 100 Y: 100 Z: 100 W: 0 P: 0 R: 0
",
        )
        .expect("parse table");
        let with_pr = crate::program::ls_targets_with_prs(&path, &model, Some(&table))
            .expect("targets with prs");
        let labels: Vec<&str> = with_pr.iter().map(|(l, _)| l.as_str()).collect();
        assert!(
            labels.iter().any(|l| l.starts_with("PR[10")),
            "用到的 PR 要进分母：{labels:?}"
        );
        assert!(
            !labels.iter().any(|l| l.starts_with("PR[99")),
            "没用到的 PR 不许稀释分母：{labels:?}"
        );

        // 不给表 ⇒ 没有 PR 点（口径与改动前一致）
        let without = crate::program::ls_targets(&path, &model).expect("targets");
        assert!(
            !without.iter().any(|(l, _)| l.starts_with("PR[")),
            "没表时不该凭空出现 PR 点"
        );
        assert_eq!(without.len(), 1, "此时只有 /POS 里的 P[3]");
        assert_eq!(with_pr.len(), 2, "有表时 P[3] + PR[10]");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ls_position_register_and_offset_are_skipped_and_recorded_not_fatal() {
        // 位置寄存器：跳过 + 记账，剩下的运动照算
        let src = synth_ls(
            CART_POS,
            "   1:  L PR[1] 200mm/sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let conv = moves_from_ls(&ls, None, None, None, None).expect("PR target must not be fatal");
        assert_eq!(conv.moves.len(), 1, "只有第 2 条能算");
        assert_eq!(conv.unresolved.len(), 1, "跳过的必须逐条记账");
        assert_eq!(conv.unresolved[0].line_no, Some(1), "要能回指源文件行号");
        assert!(
            conv.unresolved[0].reason.contains("PR[1]"),
            "{}",
            conv.unresolved[0].reason
        );
        assert!(
            conv.notes.iter().any(|n| n.contains("1 条运动语句被跳过")),
            "跳过的条数必须进 notes：{:?}",
            conv.notes
        );

        // 偏移：同样跳过 + 记账（带一条能算的，证明不会中止整条链）
        let src = synth_ls(
            CART_POS,
            "   1:  L P[3] 200mm/sec FINE Tool_Offset,PR[2]    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let conv = moves_from_ls(&ls, None, None, None, None).expect("offset must not be fatal");
        assert!(
            conv.unresolved.iter().any(|u| u.reason.contains("偏移")),
            "{:?}",
            conv.unresolved
                .iter()
                .map(|u| &u.reason)
                .collect::<Vec<_>>()
        );

        // 全被跳过 ⇒ 仍然要报错（一条能算的都没有，不该假装有结论）
        let src = synth_ls(
            CART_POS,
            "   1:  L PR[1] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let err =
            moves_from_ls(&ls, None, None, None, None).expect_err("nothing samplable must error");
        assert!(err.contains("没有可采样的运动语句"), "{err}");
    }

    /// Agent 实战闭环的核心行为：**一条不可达不许废掉整份体检报告**。
    ///
    /// 真实场景（2026-11-30 实测 `PICK_MP01F.LS`，M-900iB/280L，13 条运动）：
    /// `P[6]=(3176.6,-515.7,1990.2)` 要求 3784mm 伸展，而 280L 极限 ~3300mm ⇒
    /// **def 链与等效模型都解不出**。原先一条 IK 失败就 `?` 冒泡成 `Err`
    /// ⇒ `rgx check` 直接退出、Agent 拿不到「11/13 可达」这个结论，闭环断在第一步。
    /// ⇒ 现在记进 `unresolved`（带 IK 的最好残差当证据）并继续。
    #[test]
    fn an_unreachable_target_is_recorded_not_fatal_so_the_report_survives() {
        let model = synth6_model();
        // 可达点：由 FK 造（同一模型 ⇒ 一定有解）
        let ok_pose = rgx_kin::fk::forward(&model, &[5.0, 10.0, -6.0, 8.0, -4.0, 12.0])
            .expect("fk")
            .tcp_pose();
        // 不可达点：推到 100m 外（远超任何合成臂的臂展）
        let pos = format!(
            "P[9]{{
   GP1:
   UF : 0, UT : 0,
   X = {:.6}, Y = {:.6}, Z = {:.6},
   W = {:.6}, P = {:.6}, R = {:.6}
}};
P[10]{{
   GP1:
   UF : 0, UT : 0,
   X = 100000.0, Y = 0.0, Z = 0.0,
   W = 0.0, P = 0.0, R = 0.0
}};
",
            ok_pose.x, ok_pose.y, ok_pose.z, ok_pose.w, ok_pose.p, ok_pose.r
        );
        // 第 1 条不可达、第 2 条可达：整条链必须活下来
        let src = synth_ls(
            &pos,
            "   1:  J P[10] 0.5sec FINE    ;
   2:  J P[9] 0.5sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let conv = moves_from_ls(&ls, None, Some(&model), None, None)
            .expect("unreachable must not be fatal");
        assert_eq!(conv.moves.len(), 1, "可达的那条必须被采到");
        assert_eq!(conv.unresolved.len(), 1, "不可达的必须逐条记账");
        assert_eq!(conv.unresolved[0].line_no, Some(1), "要能回指源文件行号");
        assert!(
            conv.unresolved[0].reason.contains("IK"),
            "理由要说明是 IK 解不出：{}",
            conv.unresolved[0].reason
        );
        // 证据必须带残差（「到底差多远」是判「真不可达」还是「模型错」的关键）
        assert!(
            conv.unresolved[0].reason.contains("residual"),
            "要带 IK 的最好残差：{}",
            conv.unresolved[0].reason
        );
    }

    #[test]
    fn ls_call_and_frames_are_reported_not_swallowed() {
        let src = synth_ls(
            CART_POS,
            "   1:  CALL SUB1    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("parse");
        let conv =
            moves_from_ls(&ls, None, None, None, None).expect("call must not block sampling");
        assert!(
            conv.notes.iter().any(|n| n.contains("CALL")),
            "{:?}",
            conv.notes
        );
        // 夹具里 UF:0/UT:1 ⇒ 必须提示帧未应用
        assert!(
            conv.notes.iter().any(|n| n.contains("未应用用户/工具帧")),
            "{:?}",
            conv.notes
        );
    }

    #[test]
    fn obstacle_can_be_an_stl_file() {
        // 合成 ASCII STL：包住整段路径的盒子（12 三角形，声明为合成夹具）
        let corners: [[[f64; 3]; 3]; 12] = [
            [
                [440.0, -60.0, 320.0],
                [700.0, -60.0, 320.0],
                [700.0, 60.0, 320.0],
            ],
            [
                [440.0, -60.0, 320.0],
                [700.0, 60.0, 320.0],
                [440.0, 60.0, 320.0],
            ],
            [
                [440.0, -60.0, 420.0],
                [700.0, 60.0, 420.0],
                [700.0, -60.0, 420.0],
            ],
            [
                [440.0, -60.0, 420.0],
                [440.0, 60.0, 420.0],
                [700.0, 60.0, 420.0],
            ],
            [
                [440.0, -60.0, 320.0],
                [440.0, -60.0, 420.0],
                [700.0, -60.0, 420.0],
            ],
            [
                [440.0, -60.0, 320.0],
                [700.0, -60.0, 420.0],
                [700.0, -60.0, 320.0],
            ],
            [
                [440.0, 60.0, 320.0],
                [700.0, 60.0, 420.0],
                [440.0, 60.0, 420.0],
            ],
            [
                [440.0, 60.0, 320.0],
                [700.0, 60.0, 320.0],
                [700.0, 60.0, 420.0],
            ],
            [
                [700.0, -60.0, 320.0],
                [700.0, 60.0, 420.0],
                [700.0, 60.0, 320.0],
            ],
            [
                [700.0, -60.0, 320.0],
                [700.0, -60.0, 420.0],
                [700.0, 60.0, 420.0],
            ],
            [
                [440.0, -60.0, 320.0],
                [440.0, 60.0, 320.0],
                [440.0, 60.0, 420.0],
            ],
            [
                [440.0, -60.0, 320.0],
                [440.0, 60.0, 420.0],
                [440.0, -60.0, 420.0],
            ],
        ];
        let mut stl = String::from(
            "solid box
",
        );
        for t in corners {
            stl.push_str(
                "  facet normal 0 0 0
    outer loop
",
            );
            for v in t {
                stl.push_str(&format!(
                    "      vertex {} {} {}
",
                    v[0], v[1], v[2]
                ));
            }
            stl.push_str(
                "    endloop
  endfacet
",
            );
        }
        stl.push_str(
            "endsolid box
",
        );

        let dir = std::env::temp_dir().join(format!("rgx-plan-stl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("box.stl");
        std::fs::write(&path, stl).expect("write stl");
        let (mesh, _bvh) = load_obstacle(&path).expect("STL obstacle must load");
        assert_eq!(mesh.triangle_count(), 12);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn tcp_marker_collides_only_where_the_box_is() {
        use rgx_geom::{PlacedMesh, Transform, colliding_pairs_realtime};
        // 夹具在仓库根 tests/fixtures/（crate 的 CWD 是 crates/rgx-cli）
        let obstacle_path = format!(
            "{}/../../tests/fixtures/obstacle_box_synth.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let (obs, obs_bvh) =
            load_obstacle(Path::new(&obstacle_path)).expect("fixture obstacle must load");
        let (mk, mk_bvh) = tcp_marker(20.0).expect("marker");
        let hit = |p: [f64; 3]| {
            let marker = PlacedMesh::new(&mk, &mk_bvh, Transform::from_translation(p).expect("t"));
            let boxm = PlacedMesh::new(&obs, &obs_bvh, Transform::identity());
            !colliding_pairs_realtime(&marker, &boxm, 0.0)
                .expect("collide")
                .is_empty()
        };
        // ⚠ 夹具的 Z 已按「def 系 → 控制器基座系」换算（Axis1 零位高度 250）⇒ 盒子的 z 区间是 [90,140]
        assert!(hit([550.0, 0.0, 115.0]), "盒子内部的点必须判撞");
        assert!(!hit([465.0, 0.0, 115.0]), "盒子外的点不应判撞");
    }

    #[test]
    fn ls_mixed_representations_are_rejected_not_guessed() {
        // 真实程序 J/L 混用：跨形态需要 FK/IK 互转，当前必须报错而不是编一个换算。
        let src = synth_ls(
            &format!("{JOINT_POS}{CART_POS}"),
            "   1:  J P[1] 0.5sec FINE    ;
   2:  L P[3] 200mm/sec FINE    ;
",
        );
        let ls = rgx_fmt::ls::LsFile::parse(&src).expect("synth ls must parse");
        let err = moves_from_ls(&ls, None, None, None, None)
            .expect_err("mixed representations must error");
        assert!(err.contains("需要起点位姿") || err.contains("FK"), "{err}");
    }

    #[test]
    fn sample_program_reuses_prepared_model_across_moves_and_rejects_mismatch() {
        use rgx_kin::traj::{Move, Segment, Speed, Termination};
        let model = synth6_model();
        let p0 = rgx_kin::fk::forward(&model, &[0.0; 6]).unwrap().tcp_pose();
        let p1 = rgx_kin::fk::forward(&model, &[5.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            .unwrap()
            .tcp_pose();
        let p2 = rgx_kin::fk::forward(&model, &[10.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            .unwrap()
            .tcp_pose();
        let moves = vec![
            Move {
                segment: Segment::Linear { from: p0, to: p1 },
                speed: Speed::Seconds(0.05),
                termination: Termination::Fine,
            },
            Move {
                segment: Segment::Linear { from: p1, to: p2 },
                speed: Speed::Seconds(0.05),
                termination: Termination::Fine,
            },
        ];

        // 旧路径逐 Move 各构造一次（2 次）；新路径整程序只构造 1 次。
        rgx_kin::fk::reset_prepared_model_test_counters();
        let sampled = crate::program::sample_program(&model, &moves, 0.05)
            .expect("L segments must sample with IK fill");
        assert!(sampled.ik_filled > 0);
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters().0,
            1,
            "2 个 L Move 的程序只能构造 1 次 PreparedModel"
        );

        // 传入共享 prepared：0 重建，结果一致。
        let prepared = rgx_kin::fk::PreparedModel::new(&model);
        rgx_kin::fk::reset_prepared_model_test_counters();
        let sampled2 =
            crate::program::sample_program_with_prepared(&model, &prepared, &moves, 0.05)
                .expect("prepared reuse must work");
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters(),
            (0, 0),
            "sample_program_with_prepared 不得重建 PreparedModel"
        );
        assert_eq!(sampled.samples.len(), sampled2.samples.len());
        for (a, b) in sampled.samples.iter().zip(sampled2.samples.iter()) {
            assert_eq!(a.joints, b.joints);
            assert_eq!(a.tcp, b.tcp);
        }

        // 错配 prepared 必须报错。
        let other = synth6_model();
        assert!(!prepared.matches(&other));
        let err = crate::program::sample_program_with_prepared(&other, &prepared, &moves, 0.05)
            .expect_err("mismatched PreparedModel must be rejected");
        assert!(err.contains("PreparedModel"), "{err}");

        // 纯 J 程序（无需 IK）不构造 PreparedModel。
        let j_moves = vec![Move {
            segment: Segment::Joint {
                from: [0.0; 6],
                to: [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            },
            speed: Speed::Seconds(0.05),
            termination: Termination::Fine,
        }];
        rgx_kin::fk::reset_prepared_model_test_counters();
        let j_sampled =
            crate::program::sample_program(&model, &j_moves, 0.05).expect("J segment must sample");
        assert_eq!(j_sampled.ik_filled, 0);
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters(),
            (0, 0),
            "纯 J 程序不得构造 PreparedModel"
        );
    }

    #[test]
    fn parse_joint_list_takes_degrees_and_rejects_garbage() {
        assert_eq!(
            parse_joint_list("0, 30,-45.5 ,60,90,180").expect("valid list"),
            vec![0.0, 30.0, -45.5, 60.0, 90.0, 180.0]
        );
        assert!(parse_joint_list("  ").is_err());
        assert!(parse_joint_list("0,eighty,0").is_err());
        for bad in ["NaN", "nan", "inf", "+inf", "-inf", "1e999", "-1e999"] {
            let spec = format!("0,{bad},0,0,0,0");
            let err = parse_joint_list(&spec).expect_err("non-finite must be rejected");
            assert!(err.contains("non-finite"), "{bad}: {err}");
            assert!(err.contains(bad), "{bad}: {err}");
        }
        // def 链的专用解析器允许非有限流入模型层（由 FkError::NonFiniteJoint 拒绝）。
        let raw = parse_joint_list_allow_nonfinite("NaN,0,0,0,0,0").expect("raw parse");
        assert!(raw[0].is_nan());
    }

    #[test]
    fn strip_quotes_handles_console_dragdrop_paste() {
        // 拖放进 Windows 控制台会带引号/空白
        assert_eq!(
            strip_quotes(r#"  "D:\backups\cell a"  "#),
            r"D:\backups\cell a"
        );
        assert_eq!(strip_quotes(r"D:\plain"), r"D:\plain");
        assert_eq!(strip_quotes(r#""""#), "");
    }
}
