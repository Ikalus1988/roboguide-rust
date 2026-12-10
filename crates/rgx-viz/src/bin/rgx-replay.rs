//! rgx-replay — M0 spike：golden 报告 → Rerun `.rrd` 回放文件（agent 腿）。
//!
//! 用法：`rgx-replay [--model <name>] <out.rrd> <report.json> [report.json...]`
//! 产物用 Rerun Viewer 打开即回放（人类腿）。口径见
//! `docs/p2-workbench-charter.md` 附录 A 与 `rgx_viz::replay` 模块注释。
//!
//! 幽灵线两条并存：`traj/{label}/joint_space`（关节空间基线，不是真实位置）与
//! `traj/{label}/tcp_space`（真实 TCP，FK 自 `robot_model`，与 CLI 同源）。
//! `--model` 用于「golden 的 `robot_model` 是采集标签、对不上库文件名」时指路；
//! 解析失败是**硬错误**（该报告判 FAIL，不静默降级成只有关节空间线）。

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str =
    "usage: rgx-replay [--model <robot library name>] <out.rrd> <report.json> [report.json...]";

fn label_of(path: &Path) -> String {
    // 文件名干做标签（唯一性由文件系统保证；meta.program_run 会重复，
    // 实测 r1/r2 都叫 cycle_1）。语义出处走 meta TextLog。
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    stem.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn fmt_xyz(p: Option<&[f64; 3]>) -> String {
    match p {
        Some(p) => format!("[{:.1}, {:.1}, {:.1}]", p[0], p[1], p[2]),
        None => "-".to_string(),
    }
}

fn main() -> ExitCode {
    let mut model: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if let Some(v) = a.strip_prefix("--model=") {
            model = Some(v.to_string());
        } else if a == "--model" {
            match args.next() {
                Some(v) => model = Some(v),
                None => {
                    eprintln!("--model needs a value\n{USAGE}");
                    return ExitCode::from(2);
                }
            }
        } else if a == "-h" || a == "--help" {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        } else if a.starts_with("--") {
            eprintln!("unknown flag {a}\n{USAGE}");
            return ExitCode::from(2);
        } else {
            positional.push(a);
        }
    }
    if positional.len() < 2 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let out = Path::new(&positional[0]);
    let rec = match rerun::RecordingStreamBuilder::new("rgx_replay").save(out) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL open {}: {e}", out.display());
            return ExitCode::FAILURE;
        }
    };
    let _ = rgx_viz::replay::log_meta(
        &rec,
        "rgx replay: traj/{label}/joint_space = joint-space baseline (J1,J2,J3 as XYZ, \
         NOT real position); traj/{label}/tcp_space + tcp_cursor = real TCP in mm from \
         rgx_kin::fk::forward (same FK as the CLI); timeline t_ms.",
    );
    let mut ok = 0usize;
    for p in &positional[1..] {
        let path = Path::new(p);
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("FAIL {p}: read {e}");
                continue;
            }
        };
        let rep = match rgx_drive::golden::parse(&text) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("FAIL {p}: parse {e}");
                continue;
            }
        };
        // golden 的 robot_model 是采集标签，可能对不上库文件名 ⇒ 候选名逐个试。
        // 硬错误（不降级）：没有 TCP 的「回放」不是验收口径里的回放。
        let model = match rgx_viz::replay::resolve_model(&rep.robot_model, model.as_deref()) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("FAIL {p}: {e}");
                continue;
            }
        };
        let label = label_of(path);
        match rgx_viz::replay::log_report(&rec, &label, &rep, Some(&model)) {
            Ok(tcp) => {
                let t0 = rep.samples.first().map(|s| s.t_ms).unwrap_or(0);
                let t1 = rep.samples.last().map(|s| s.t_ms).unwrap_or(0);
                let _ = rgx_viz::replay::log_meta(
                    &rec,
                    &format!(
                        "provenance {label}: program={} robot_model={} (fk model {}) run={} collected={}",
                        rep.program,
                        rep.robot_model,
                        model.name,
                        rep.meta
                            .get("program_run")
                            .cloned()
                            .unwrap_or_else(|| "-".into()),
                        rep.collected_at
                    ),
                );
                println!(
                    "{label}: samples={} t=[{t0}..{t1}]ms tcp=fk:{} tcp0={} tcpN={}",
                    rep.samples.len(),
                    model.name,
                    fmt_xyz(tcp.first()),
                    fmt_xyz(tcp.last())
                );
                ok += 1;
            }
            Err(e) => eprintln!("FAIL {p}: {e}"),
        }
    }
    drop(rec); // 落盘
    if ok == 0 {
        // 一份都没成功 ⇒ 不留一个看起来「回放成功」的空 .rrd。
        let _ = std::fs::remove_file(out);
        return ExitCode::FAILURE;
    }
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    println!("wrote {} ({} bytes, {ok} reports)", out.display(), size);
    ExitCode::SUCCESS
}
