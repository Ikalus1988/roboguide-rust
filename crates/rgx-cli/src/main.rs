//! rgx-cli — 命令行入口（门禁复跑 / 差分对拍 / 工具链）。

use std::path::Path;
use std::process::ExitCode;

use rgx_drive::golden::{self, DiffTolerances};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    match argv.as_slice() {
        [] | ["--version"] => {
            println!(
                "rgx {} (roboguide-rust, phase P0)",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
        ["gates"] => {
            println!("gate commands land with each phase gate (see docs/acceptance-gates.md)");
            ExitCode::SUCCESS
        }
        ["golden", "validate", path] => golden_validate(Path::new(path)),
        ["golden", "diff", a, b] => golden_diff(Path::new(a), Path::new(b)),
        _ => {
            eprintln!("usage: rgx [--version|gates|golden validate <file>|golden diff <a> <b>]");
            ExitCode::from(2)
        }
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

fn golden_diff(a_path: &Path, b_path: &Path) -> ExitCode {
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
    let r = golden::diff_aligned(&a, &b, DiffTolerances::default());
    println!(
        "samples_compared={} max_joint_dev={:.4}deg cycle_delta={:.2}% max_segment_delta={:.2}%",
        r.samples_compared, r.max_joint_dev_deg, r.cycle_delta_pct, r.max_segment_delta_pct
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
