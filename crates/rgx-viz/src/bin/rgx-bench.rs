//! rgx-bench — G2.3 后半判据：**50 万三角形 ≥30fps**（issue #6）。
//!
//! 用法：`rgx-bench [--tris N] [--warmup S] [--seconds S] [--size WxH] [--gate FPS]`
//! `      [--no-vsync] [--json OUT.jsonl]`
//!
//! - 场景：程序生成合成高度场（确定性、无外部资产；M2 glTF 工位场景落地后换真网格）
//! - 口径：`docs/g23-bench.md` 真源（warmup 剔除、fps=帧数/稳态时长、机型指纹必记）
//! - 退出码：0 = PASS（稳态 fps ≥ gate）、1 = FAIL、2 = 用法/环境错误
//! - 两腿：人读摘要打终端；`--json` 追加一行 JSONL（agent 腿/门禁消费）
//!
//! 构建：`cargo run -p rgx-viz --features workbench --bin rgx-bench --`
//! （workbench feature 显式启用，门禁快层不拉 Bevy）。

use rgx_viz::bench;
use rgx_viz::bench_core::{self, CliArgs};

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(bench_core::EXIT_USAGE);
}

fn main() {
    let CliArgs { cfg, json_out } = match bench_core::parse_cli_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(msg) => die(&msg),
    };

    // 机型指纹（防「两机两数」）：cpu 走环境变量；gpu 以 Bevy 实际适配器为准
    // （WMI 第一块可能是远程桌面/虚拟显示驱动，实测抓错过 OrayIddDriver），
    // 渲染起来后随报告一起出。
    let cpu = cpu_name();
    println!(
        "rgx viz bench — G2.3 后半（{} 三角形 ≥{}fps）",
        cfg.tris, cfg.gate_fps as u32
    );
    println!(
        "  测量口径：场景={}，warmup {}s 剔除 + 稳态 {}s，{}x{}，vsync={} ({})",
        cfg.scene.as_str(),
        cfg.warmup_s,
        cfg.measure_s,
        cfg.width,
        cfg.height,
        if cfg.vsync { "on" } else { "off" },
        if cfg.vsync { "Fifo" } else { "Immediate" }
    );
    println!("  cpu={cpu}（gpu 以实测适配器为准，随结果输出）");
    println!("  （场景=程序生成合成高度场，口径 docs/g23-bench.md）");

    let Some(out) = bench::run_app(cfg) else {
        eprintln!("FAIL 测量窗内没有采到帧（窗口被关/渲染初始化失败）");
        std::process::exit(bench_core::EXIT_USAGE);
    };

    let s = &out.stats;
    println!();
    println!("  gpu={}", out.gpu);
    println!("  场景实测：{} tris / {} verts", out.tris, out.verts);
    println!(
        "  fps mean={:.2}  frame_ms p50={:.2} p95={:.2} max={:.2} (frames={})",
        s.fps_mean, s.frame_ms_p50, s.frame_ms_p95, s.frame_ms_max, s.frames
    );
    // 尖刺归因（v0.2）：Bevy Time<Virtual> 把 >250ms 帧截到 250ms ⇒ frame_ms_max
    // 到 250.00 时是测量上限不是真值；原始墙钟与窗口状态另测。
    let sp = &out.spike;
    println!(
        "  尖刺归因：原始墙钟 p50={:.2} p95={:.2} max={:.2}ms（未被 250ms 上限截断）spike_frame_idx={} focused={} occluded={} window_state_known={}",
        sp.raw_frame_ms_p50,
        sp.raw_frame_ms_p95,
        sp.raw_frame_ms_max,
        sp.spike_frame_idx,
        sp.spike_focused,
        sp.spike_occluded,
        sp.window_state_known
    );
    println!(
        "  停顿(>{:.0}ms)：{} 帧（有焦点 {} / 被遮挡 {}）focused_ratio={:.4} occluded_frames={}",
        sp.stall_threshold_ms,
        sp.stall_frames,
        sp.stall_frames_focused,
        sp.stall_frames_occluded,
        sp.focused_ratio,
        sp.occluded_frames
    );
    let pass = bench_core::verdict(&out);
    println!(
        "  verdict: {} (fps_mean {:.2} {} gate {})",
        if pass { "PASS" } else { "FAIL" },
        s.fps_mean,
        if pass { "≥" } else { "<" },
        out.cfg.gate_fps
    );

    if let Some(path) = json_out {
        use std::io::Write;
        let line = bench_core::report_jsonl(&out, &cpu);
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{line}"));
        match appended {
            Ok(()) => println!("  报告追加: {path}"),
            Err(e) => {
                eprintln!("FAIL 写报告 {path}: {e}");
                std::process::exit(bench_core::EXIT_USAGE);
            }
        }
    }

    std::process::exit(bench_core::exit_code_for_outcome(&out));
}

fn cpu_name() -> String {
    std::env::var("PROCESSOR_IDENTIFIER")
        .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
        .unwrap_or_else(|_| std::env::consts::ARCH.to_string())
}
