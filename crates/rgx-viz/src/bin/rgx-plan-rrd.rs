//! rgx-plan-rrd — 把 `rgx plan --out` 的 JSONL 采样变成 Rerun `.rrd`（人腿：Viewer 回放）。
//!
//! 用法：`rgx-plan-rrd <plan.jsonl> <out.rrd> [--label <name>]`
//!
//! 为什么要单独一个 bin（而不是给 `rgx plan` 加 `--rrd`）：`.rrd` 需要 rerun SDK，
//! 而 `rgx-cli` 故意不依赖它（CI 快层不拉大头）。所以两段拼起来：
//! `rgx plan … --out plan.jsonl && rgx-plan-rrd plan.jsonl plan.rrd`。
//!
//! 实体名与 `rgx-replay`（golden 回放）**同一套**，Viewer 里两种来源可以并排看。
//! 判据沿用仓内口径：**退出码 0 且字节 > 0**；能不能真渲染是 V5 的人腿（见
//! `docs/acceptance-gates.md` ⑥ 的注）。

use std::path::Path;
use std::process::ExitCode;

use rgx_viz::replay::{log_meta, log_plan, parse_plan_jsonl};

const USAGE: &str = "usage: rgx-plan-rrd <plan.jsonl> <out.rrd> [--label <name>]";

fn main() -> ExitCode {
    let mut positional: Vec<String> = Vec::new();
    let mut label = "plan".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if let Some(v) = a.strip_prefix("--label=") {
            label = v.to_string();
        } else if a == "--label" {
            match args.next() {
                Some(v) => label = v,
                None => {
                    eprintln!("--label needs a value\n{USAGE}");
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
    if positional.len() != 2 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let plan_path = Path::new(&positional[0]);
    let out = Path::new(&positional[1]);
    let text = match std::fs::read_to_string(plan_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {}: {e}", plan_path.display());
            return ExitCode::from(2);
        }
    };

    let (samples, skipped) = match parse_plan_jsonl(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL {}: {e}", plan_path.display());
            return ExitCode::from(2);
        }
    };
    if samples.is_empty() {
        eprintln!(
            "FAIL {}: 没有可回放的样本（{skipped} 行缺 joints）",
            plan_path.display()
        );
        return ExitCode::FAILURE;
    }

    let rec = match rerun::RecordingStreamBuilder::new("rgx_plan").save(out) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL open {}: {e}", out.display());
            return ExitCode::FAILURE;
        }
    };
    let _ = log_meta(
        &rec,
        &format!(
            "rgx plan 回放：来源 {}；{} 个样本（{} 行缺 joints 被跳过）；\
             traj/{label}/joint_space = 关节空间线（J1,J2,J3 作 XYZ，不是真实位置）；\
             tcp_space = 规划给出的 TCP（mm）⇒ 缺一行就不画。",
            plan_path.display(),
            samples.len(),
            skipped
        ),
    );
    match log_plan(&rec, &label, &samples) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("FAIL: {e}");
            return ExitCode::FAILURE;
        }
    }
    drop(rec);
    let bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    if bytes == 0 {
        eprintln!("FAIL {}: 0 字节（不是合法 .rrd）", out.display());
        return ExitCode::FAILURE;
    }
    println!(
        "wrote {} samples ({} skipped) → {} ({bytes} bytes)",
        samples.len(),
        skipped,
        out.display()
    );
    ExitCode::SUCCESS
}
