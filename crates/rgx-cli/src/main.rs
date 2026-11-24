//! rgx-cli — 命令行入口（门禁复跑 / 差分对拍 / 工具链）。

use std::path::Path;
use std::process::ExitCode;

use rgx_drive::golden::{self, DiffTolerances};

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
        // 拖放/单路径：目录整扫或单文件检查，双击形态驻窗等回车
        [p] if !p.starts_with('-') && (Path::new(p).is_dir() || Path::new(p).is_file()) => {
            let code = scan_entry(Path::new(p));
            pause_if_interactive();
            code
        }
        ["scan", p] => scan_entry(Path::new(p)),
        ["gates"] => {
            println!("gate commands land with each phase gate (see docs/acceptance-gates.md)");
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
        _ => {
            print_usage();
            ExitCode::from(2)
        }
    }
}

fn print_usage() {
    eprintln!(
        "usage: rgx [--version|gates|scan <dir|file>|golden validate <file>|golden diff <a> <b> [joint_tol_deg] [cycle_tol_pct]|golden selfcheck <file|dir>...|fmt roundtrip <file-or-dir>|fmt crosscheck <jsonl> [report.jsonl]|fmt tpcheck <jsonl>|fmt tpbytes <jsonl>|fmt tpbody <tp>|fmt svcheck <sv> <kconvars_txt>]"
    );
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

fn scan_entry(path: &Path) -> ExitCode {
    if path.is_dir() {
        scan_dir(path)
    } else {
        scan_file(path)
    }
}

/// 单文件检查（拖放单个 .ls/.tp/.sv 时）。
fn scan_file(f: &Path) -> ExitCode {
    let ext = f
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let raw = match std::fs::read(f) {
        Ok(b) => b,
        Err(e) => {
            println!("✗ 读取失败 {}：{e}", f.display());
            return ExitCode::FAILURE;
        }
    };
    println!("检查：{}", f.display());
    match ext.as_str() {
        "ls" => match rgx_fmt::ls::LsFile::parse_bytes(&raw) {
            Err(e) => {
                println!("  ✗ 不是可解析的 .ls 程序：{e}");
                ExitCode::FAILURE
            }
            Ok(ls) => {
                let mut issues = 0;
                if ls.to_bytes() != &raw[..] {
                    println!("  ✗ 字节往返不保真（读写有丢失）");
                    issues += 1;
                }
                if ls.pos_blocks_seen != ls.positions.len() {
                    println!(
                        "  ✗ 位置块静默丢失：看到 {} 解析 {}",
                        ls.pos_blocks_seen,
                        ls.positions.len()
                    );
                    issues += 1;
                }
                println!(
                    "  ✓ 程序解析 OK：语句 {} / 运动 {} / 位置 {}",
                    ls.statements.len(),
                    ls.statements
                        .iter()
                        .filter(|s| matches!(s.kind, rgx_fmt::ls::StatementKind::Motion(_)))
                        .count(),
                    ls.positions.len()
                );
                verdict(issues)
            }
        },
        "tp" => match rgx_fmt::tp::TpFile::parse(&raw) {
            Err(e) if e.starts_with("blank") => {
                println!("  – 空白 .tp（全 0xFF），无可检查内容");
                ExitCode::SUCCESS
            }
            Err(e) => {
                println!("  ✗ .tp 解析失败：{e}");
                ExitCode::FAILURE
            }
            Ok(tp) => {
                let mut issues = 0;
                let mut positions = 0;
                for p in &tp.positions {
                    positions += 1;
                    let diffs = p.verify_bytes();
                    if !diffs.is_empty() {
                        issues += 1;
                        println!(
                            "  ✗ P[{}] 字节验证 {} 处：{}",
                            p.index,
                            diffs.len(),
                            diffs[0]
                        );
                    }
                }
                println!(
                    "  ✓ .tp 解析 OK：指令 {} / 位置 {}（字节验证）",
                    tp.instructions.len(),
                    positions
                );
                verdict(issues)
            }
        },
        "sv" => match rgx_fmt::sv::SvFile::parse(&raw) {
            Err(e) => {
                println!("  ✗ .sv 解析失败：{e}");
                ExitCode::FAILURE
            }
            Ok(sv) => {
                println!("  ✓ .sv 解析 OK：类型 {}", sv.types.len());
                ExitCode::SUCCESS
            }
        },
        _ => {
            println!("  不支持的文件类型：.{ext}（支持 .ls / .tp / .sv）");
            ExitCode::from(2)
        }
    }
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

/// 目录整扫：.ls 读写保真 / .tp 解析+位置字节验证 / .sv 解析，同名对计数。
fn scan_dir(root: &Path) -> ExitCode {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    files.push(p);
                }
            }
        }
    }
    files.sort();
    println!("扫描：{}", root.display());
    let mut issues: Vec<String> = Vec::new();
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
                    Err(_) => ls_skip += 1, // 报警日志等非程序 .ls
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
    println!(
        "  .ls  文件 {ls_n}：程序 {ls_prog} / 非程序跳过 {ls_skip}，运动 {motions}，位置 {positions}"
    );
    println!("  .tp  文件 {tp_n}：空白 {tp_blank}，位置字节验证坏 {byte_bad}");
    println!("  .sv  文件 {sv_n}");
    println!("  同名 .ls/.tp 对 {pairs}（字段级对拍需 oracle 环境，本模式只做解析保真）");
    for i in issues.iter().take(20) {
        println!("  ✗ {i}");
    }
    if issues.len() > 20 {
        println!("  ……（其余 {} 处省略）", issues.len() - 20);
    }
    if issues.is_empty() {
        println!("结果：✓ 全部通过");
        ExitCode::SUCCESS
    } else {
        println!("结果：✗ 发现 {} 处问题", issues.len());
        ExitCode::FAILURE
    }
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

fn golden_diff(a_path: &Path, b_path: &Path, tol_args: &[&str]) -> ExitCode {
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
    // 默认容差 = P0 轮询采集口径（4Hz 弦插值误差 ~0.5°，墙钟节拍 ±0.3s 噪声）。
    // P3 引擎对拍口径（0.1°/7%）用显式参数传入。
    let mut tol = DiffTolerances {
        joint_deg: 0.5,
        cycle_pct: 15.0,
        max_gap_ms: 250,
    };
    if let Some(v) = tol_args.first().and_then(|s| s.parse::<f64>().ok()) {
        tol.joint_deg = v;
    }
    if let Some(v) = tol_args.get(1).and_then(|s| s.parse::<f64>().ok()) {
        tol.cycle_pct = v;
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
    if r.is_clean() {
        println!("DIFF CLEAN");
        ExitCode::SUCCESS
    } else {
        println!("DIFF DIRTY ({} violations)", r.violations.len());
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

fn collect_ls_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_ls_files(&p, out);
            } else if p
                .extension()
                .map(|x| x.eq_ignore_ascii_case("ls"))
                .unwrap_or(false)
            {
                out.push(p);
            }
        }
    }
}

fn fmt_roundtrip(path: &Path) -> ExitCode {
    let mut files = Vec::new();
    if path.is_dir() {
        collect_ls_files(path, &mut files);
        files.sort();
    } else {
        files.push(path.to_path_buf());
    }
    let (mut programs, mut skipped, mut motions, mut positions) = (0usize, 0usize, 0usize, 0usize);
    let mut failures: Vec<String> = Vec::new();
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
            Err(_) => skipped += 1, // 报警日志等非程序 .ls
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
    for f in &failures {
        println!("FAIL {f}");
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
    let (mut files, mut positions, mut bad_pos, mut shown, mut blank) =
        (0usize, 0usize, 0usize, 0usize, 0usize);
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let tp_path = match v["tp_path"].as_str() {
            Some(p) => p,
            None => continue,
        };
        if v.get("error").is_some() {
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
    println!("tp-files={files} positions={positions} bad={bad_pos} blank={blank}");
    if files == 0 || bad_pos > 0 {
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

#[cfg(test)]
mod tests {
    use super::*;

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
