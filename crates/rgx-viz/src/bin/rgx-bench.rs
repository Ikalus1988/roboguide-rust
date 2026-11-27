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

use rgx_viz::bench::{self, BenchConfig, SceneKind};

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2);
}

fn main() {
    let mut cfg = BenchConfig::default();
    let mut json_out: Option<String> = None;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut need = |flag: &str| -> String {
            it.next()
                .unwrap_or_else(|| die(&format!("FAIL {flag} needs a value")))
        };
        match a.as_str() {
            "--tris" => {
                cfg.tris = need("--tris")
                    .parse()
                    .unwrap_or_else(|_| die("FAIL --tris needs an integer"));
            }
            "--warmup" => {
                cfg.warmup_s = need("--warmup")
                    .parse()
                    .unwrap_or_else(|_| die("FAIL --warmup needs seconds"));
            }
            "--seconds" => {
                cfg.measure_s = need("--seconds")
                    .parse()
                    .unwrap_or_else(|_| die("FAIL --seconds needs seconds"));
            }
            "--size" => {
                let v = need("--size");
                let (w, h) = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .unwrap_or_else(|| die("FAIL --size needs WxH, e.g. 1200x700"));
                cfg.width = w;
                cfg.height = h;
            }
            "--gate" => {
                cfg.gate_fps = need("--gate")
                    .parse()
                    .unwrap_or_else(|_| die("FAIL --gate needs fps"));
            }
            "--scene" => {
                cfg.scene = match need("--scene").as_str() {
                    "heightfield" => SceneKind::Heightfield,
                    "links" => SceneKind::Links,
                    "gltf-arm" => SceneKind::GltfArm,
                    other => die(&format!(
                        "FAIL --scene unknown {other} (heightfield|links|gltf-arm)"
                    )),
                };
            }
            "--gltf" => {
                cfg.gltf = Some(need("--gltf").into());
            }
            "--no-vsync" => cfg.vsync = false,
            "--json" => json_out = Some(need("--json")),
            "-h" | "--help" => {
                eprintln!(
                    "usage: rgx-bench [--tris N] [--scene heightfield|links|gltf-arm] [--gltf <path>] [--warmup S] \
                     [--seconds S] [--size WxH] [--gate FPS] [--no-vsync] [--json OUT.jsonl]"
                );
                std::process::exit(2);
            }
            other => die(&format!("FAIL unknown arg {other}")),
        }
    }

    if cfg.tris == 0 || cfg.measure_s <= 0.0 || cfg.warmup_s < 0.0 {
        die("FAIL --tris/--seconds must be positive, --warmup non-negative");
    }
    if cfg.scene == SceneKind::GltfArm {
        match &cfg.gltf {
            None => die(
                "FAIL --scene gltf-arm 需要 --gltf <path>（合成夹具：tests/fixtures/synth_arm.glb）",
            ),
            Some(p) if !p.exists() => die(&format!("FAIL --gltf 文件不存在: {}", p.display())),
            _ => {}
        }
    }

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
        std::process::exit(2);
    };

    let s = &out.stats;
    println!();
    println!("  gpu={}", out.gpu);
    println!("  场景实测：{} tris / {} verts", out.tris, out.verts);
    println!(
        "  fps mean={:.2}  frame_ms p50={:.2} p95={:.2} max={:.2} (frames={})",
        s.fps_mean, s.frame_ms_p50, s.frame_ms_p95, s.frame_ms_max, s.frames
    );
    let pass = bench::verdict(&out);
    println!(
        "  verdict: {} (fps_mean {:.2} {} gate {})",
        if pass { "PASS" } else { "FAIL" },
        s.fps_mean,
        if pass { "≥" } else { "<" },
        out.cfg.gate_fps
    );

    if let Some(path) = json_out {
        use std::io::Write;
        let line = bench::report_jsonl(&out, &cpu);
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{line}"));
        match appended {
            Ok(()) => println!("  报告追加: {path}"),
            Err(e) => {
                eprintln!("FAIL 写报告 {path}: {e}");
                std::process::exit(2);
            }
        }
    }

    std::process::exit(if pass { 0 } else { 1 });
}

fn cpu_name() -> String {
    std::env::var("PROCESSOR_IDENTIFIER")
        .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
        .unwrap_or_else(|_| std::env::consts::ARCH.to_string())
}
