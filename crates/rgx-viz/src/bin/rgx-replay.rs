//! rgx-replay — M0 spike：golden 报告 → Rerun `.rrd` 回放文件（agent 腿）。
//!
//! 用法：`rgx-replay <out.rrd> <report.json> [report.json...]`
//! 产物用 Rerun Viewer 打开即回放（人类腿）。口径见
//! `docs/p2-workbench-charter.md` 附录 A 与 `rgx_viz::replay` 模块注释。

use std::path::Path;
use std::process::ExitCode;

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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: rgx-replay <out.rrd> <report.json> [report.json...]");
        return ExitCode::from(2);
    }
    let out = Path::new(&args[0]);
    let rec = match rerun::RecordingStreamBuilder::new("rgx_replay").save(out) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL open {}: {e}", out.display());
            return ExitCode::FAILURE;
        }
    };
    let _ = rgx_viz::replay::log_meta(
        &rec,
        "rgx M0 replay: ghost line = joint-space (J1,J2,J3 as XYZ) + per-joint \
         series; timeline t_ms; TCP ghost line lands with rgx-kin FK (P3).",
    );
    let mut ok = 0usize;
    for p in &args[1..] {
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
        let label = label_of(path);
        match rgx_viz::replay::log_report(&rec, &label, &rep) {
            Ok(()) => {
                let t0 = rep.samples.first().map(|s| s.t_ms).unwrap_or(0);
                let t1 = rep.samples.last().map(|s| s.t_ms).unwrap_or(0);
                let _ = rgx_viz::replay::log_meta(
                    &rec,
                    &format!(
                        "provenance {label}: program={} model={} run={} collected={}",
                        rep.program,
                        rep.robot_model,
                        rep.meta
                            .get("program_run")
                            .cloned()
                            .unwrap_or_else(|| "-".into()),
                        rep.collected_at
                    ),
                );
                println!("{label}: samples={} t=[{t0}..{t1}]ms", rep.samples.len());
                ok += 1;
            }
            Err(e) => eprintln!("FAIL {p}: {e}"),
        }
    }
    drop(rec); // 落盘
    if ok == 0 {
        return ExitCode::FAILURE;
    }
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    println!("wrote {} ({} bytes, {ok} reports)", out.display(), size);
    ExitCode::SUCCESS
}
