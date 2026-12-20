//! rgx-bench-gate — G2.3 后半「50 万三角形 ≥30fps」的**独立门禁命令**（issue #6）。
//!
//! 用法：`rgx-bench-gate [--bench-bin PATH] [--build] [--tris N] [--scene S]`
//! `      [--warmup S] [--seconds S] [--size WxH] [--gate FPS] [--no-vsync]`
//! `      [--require-gpu] [--allow-software] [--baseline FILE]`
//! `      [--allow-fingerprint-mismatch] [--report-path PATH] [--json PATH]`
//!
//! - **职责**：起 `rgx-bench`（测量器）→ 读它的 JSONL 报告 → 按
//!   `docs/g23-bench.md` 口径判 PASS/FAIL/SKIP → 给两腿输出（人读摘要 +
//!   机器 JSONL）+ 退出码。
//! - **分层**：本 bin **零 Bevy**（默认 feature 就在）⇒ 门禁快层不拉 Bevy；
//!   被它调起的 `rgx-bench` 是 workbench feature ⇒ 本命令属**慢层/独立门**。
//! - **退出码**：`0 = PASS`、`1 = FAIL`、`2 = 用法/环境错`、`3 = SKIP`
//!   （SKIP **不是 PASS**：无显示/无 GPU/软件渲染 ⇒ 本机测不出 GPU 数字）。
//!
//! 构建：`cargo build -p rgx-viz --bin rgx-bench-gate`（快层，不拉 Bevy）

use std::io::Write;

use rgx_viz::bench_gate::{self, GateOptions, GateStatus};

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(bench_gate::EXIT_USAGE);
}

fn main() {
    let opts: GateOptions = match bench_gate::parse_gate_args(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(msg) => die(&msg),
    };

    println!(
        "rgx bench gate — G2.3 后半（{} 三角形 ≥{}fps，独立门禁）",
        opts.tris, opts.gate_fps as u32
    );
    println!(
        "  口径：场景={}，warmup {}s 剔除 + 稳态 {}s，{}x{}，vsync={}",
        opts.scene,
        opts.warmup_s,
        opts.measure_s,
        opts.width,
        opts.height,
        if opts.vsync {
            "on(Fifo)"
        } else {
            "off(Immediate)"
        }
    );

    let out = bench_gate::run_gate(&opts);

    println!();
    println!("---- 判定");
    if let Some(r) = &out.report {
        println!(
            "  场景实测：{} tris / {} verts，frames={}，fps_mean={:.2}（p50={:.2}ms p95={:.2}ms max={:.2}ms）",
            r.tris, r.verts, r.frames, r.fps_mean, r.frame_ms_p50, r.frame_ms_p95, r.frame_ms_max
        );
        println!("  指纹：gpu={} | cpu={} | os={}", r.gpu, r.cpu, r.os);
    }
    for n in &out.notes {
        println!("  NOTE: {n}");
    }
    for r in &out.reasons {
        println!("  REASON: {r}");
    }
    println!("  verdict: {}", out.status.as_str());

    if let Some(path) = &opts.json_out {
        let line = out.summary_jsonl(&ts_now());
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| writeln!(f, "{line}"))
        {
            Ok(()) => println!("  门禁摘要追加: {}", path.display()),
            Err(e) => {
                eprintln!("FAIL 写门禁摘要 {}: {e}", path.display());
                std::process::exit(bench_gate::EXIT_USAGE);
            }
        }
    }

    if out.status == GateStatus::Skip {
        println!("  （SKIP ≠ PASS：这台机器测不出 GPU 数字，签收机请用 --require-gpu）");
    }
    std::process::exit(out.exit_code());
}

/// UTC 时间戳（秒精度）。不引时间依赖：与 `rgx-bench` 同口径（Windows 走
/// PowerShell，其他平台退回 epoch 秒）。
fn ts_now() -> String {
    #[cfg(target_os = "windows")]
    {
        let got = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')",
            ])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(s) = got {
            return s;
        }
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch:{secs}")
}
