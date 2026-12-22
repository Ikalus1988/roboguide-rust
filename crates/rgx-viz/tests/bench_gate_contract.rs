//! bench_gate 严格契约回归（issue #237）：
//! - parse_report 按 schema 精确允许字段集、拒绝重复键/非有限数/U32 截断；
//! - parse_gate_args 拒绝 NaN/Inf/越界数值与零尺寸；
//! - evaluate 对报告与 spike 非有限数值硬失败；
//! - run_gate/spawn_and_wait 对非有限或负 timeout 不 panic、返回可读 FAIL。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rgx_viz::bench_gate::{
    EXIT_SKIP, GATE_SCHEMA, GateOptions, GateStatus, REPORT_SCHEMA, REPORT_SCHEMA_V01, SpikeProbe,
    evaluate, parse_gate_args, parse_report, run_gate,
};

fn sample_report(fps: f64, gpu: &str, verdict: &str) -> rgx_viz::bench_gate::BenchReport {
    rgx_viz::bench_gate::BenchReport {
        schema: REPORT_SCHEMA.to_string(),
        ts: "2026-12-20T00:00:00Z".to_string(),
        scene: "heightfield".to_string(),
        tris: 500_000,
        verts: 251_001,
        frames: 1198,
        warmup_s: 3.0,
        measure_s: 10.0,
        fps_mean: fps,
        frame_ms_p50: 8.3,
        frame_ms_p95: 10.5,
        frame_ms_max: 27.5,
        gate_fps: 30.0,
        verdict: verdict.to_string(),
        width: 1200,
        height: 700,
        vsync: true,
        present_mode: "Fifo".to_string(),
        gpu: gpu.to_string(),
        cpu: "i7".to_string(),
        os: "windows-x86_64".to_string(),
        spike: Some(SpikeProbe {
            stall_threshold_ms: 100.0,
            stall_frames: 1,
            stall_frames_focused: 0,
            stall_frames_occluded: 1,
            raw_frame_ms_max: 480.0,
            spike_frame_idx: 7,
            spike_focused: false,
            spike_occluded: true,
            raw_frame_ms_p50: 8.3,
            raw_frame_ms_p95: 10.5,
            fps_raw_mean: fps,
            focused_ratio: 0.99,
            occluded_frames: 1,
            window_state_known: true,
        }),
    }
}

fn v01_report() -> rgx_viz::bench_gate::BenchReport {
    let mut r = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
    r.schema = REPORT_SCHEMA_V01.to_string();
    r.spike = None;
    r
}

fn insert_before_close(line: &str, extra: &str) -> String {
    assert!(line.ends_with('}'));
    format!("{},{extra}}}", &line[..line.len() - 1])
}

#[test]
fn parse_report_rejects_unknown_fields_and_duplicates() {
    let r = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
    let line = r.to_json_line();
    assert_eq!(parse_report(&line).expect("合法 v0.2 正控"), r);

    for key in ["unknown_field", "fps_meen", "extra"] {
        let bad = insert_before_close(&line, &format!("\"{key}\":0"));
        let err = parse_report(&bad).expect_err("多余字段必须报错");
        assert!(err.contains(key), "错误须含字段名 {key}: {err}");
    }

    // 重复键（serde_json::Value 默认 last-wins，必须显式拒）
    let dup = insert_before_close(&line, "\"fps_mean\":60.00");
    let err = parse_report(&dup).expect_err("重复键必须报错");
    assert!(err.contains("fps_mean"), "重复键错误须含字段名: {err}");
}

#[test]
fn parse_report_schema_specific_field_sets() {
    let v01 = v01_report();
    let v01_line = v01.to_json_line();
    let got = parse_report(&v01_line).expect("合法 v0.1 正控");
    assert!(got.spike.is_none());
    assert_eq!(got, v01);

    // v0.1 夹带任何 v0.2/未知字段都必须报错
    for key in [
        "stall_frames",
        "spike_frame_idx",
        "focused_ratio",
        "unknown_extra",
    ] {
        let bad = insert_before_close(&v01_line, &format!("\"{key}\":1"));
        let err = parse_report(&bad).expect_err("v0.1 不得夹带尖刺/未知字段");
        assert!(err.contains(key), "错误须含字段名 {key}: {err}");
    }

    // v0.2 缺任一尖刺字段仍报错
    let v02_line = sample_report(60.0, "NVIDIA RTX 4060", "PASS").to_json_line();
    let missing = v02_line.replace("\"spike_frame_idx\":7,", "");
    let err = parse_report(&missing).expect_err("v0.2 缺尖刺字段必须报错");
    assert!(err.contains("spike_frame_idx"), "{err}");

    // 未知 schema：只有基础字段时仍返回报告供 evaluate 判 schema FAIL
    let mut unknown = v01.clone();
    unknown.schema = "rgx/viz-bench/v0.0".to_string();
    let unknown_line = unknown.to_json_line();
    let parsed = parse_report(&unknown_line).expect("未知 schema 基础字段须可解析");
    assert_eq!(parsed.schema, "rgx/viz-bench/v0.0");
    let out = evaluate(&parsed, &GateOptions::default());
    assert_eq!(out.status, GateStatus::Fail);

    // 未知 schema + spike/未知字段必须拒
    let mut unknown_spike = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
    unknown_spike.schema = "rgx/viz-bench/v0.0".to_string();
    let err =
        parse_report(&unknown_spike.to_json_line()).expect_err("未知 schema 不得带 spike 字段");
    assert!(
        err.contains("不在") || err.contains("stall_") || err.contains("spike_"),
        "{err}"
    );
}

#[test]
fn parse_report_rejects_u32_truncation_and_non_finite_numbers() {
    let r = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
    let line = r.to_json_line();
    for bad_w in ["4294967297", "4294967296", "18446744073709551615"] {
        let bad = line.replace("\"width\":1200", &format!("\"width\":{bad_w}"));
        let err = parse_report(&bad).expect_err("width 越界必须报错");
        assert!(err.contains("width"), "{err}");
        let bad = line.replace("\"height\":700", &format!("\"height\":{bad_w}"));
        let err = parse_report(&bad).expect_err("height 越界必须报错");
        assert!(err.contains("height"), "{err}");
    }

    // 合法边界值保留
    for ok_w in ["0", "1", "4294967295"] {
        let good = line.replace("\"width\":1200", &format!("\"width\":{ok_w}"));
        let got = parse_report(&good).expect("u32 合法边界");
        assert_eq!(got.width, ok_w.parse::<u32>().unwrap());
    }

    // 负数/小数宽度拒绝
    for bad_w in ["-1", "12.5"] {
        let bad = line.replace("\"width\":1200", &format!("\"width\":{bad_w}"));
        let err = parse_report(&bad).expect_err("非整数宽度必须报错");
        assert!(err.contains("width"), "{err}");
    }

    // 非有限数字（1e999）不得产出 inf 报告
    let bad = line.replace("\"fps_mean\":60.00", "\"fps_mean\":1e999");
    assert!(bad != line);
    assert!(parse_report(&bad).is_err(), "1e999 必须拒绝");
    let bad = line.replace("\"warmup_s\":3.0", "\"warmup_s\":1e999");
    assert!(bad != line);
    assert!(parse_report(&bad).is_err(), "1e999 warmup_s 必须拒绝");
}

#[test]
fn evaluate_rejects_non_finite_report_and_spike_fields() {
    let opts = GateOptions::default();
    let good = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
    assert_eq!(evaluate(&good, &opts).status, GateStatus::Pass);

    fn set_warmup(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.warmup_s = f64::NAN;
    }
    fn set_measure(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.measure_s = f64::NAN;
    }
    fn set_fps(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.fps_mean = f64::NAN;
    }
    fn set_p50(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.frame_ms_p50 = f64::NAN;
    }
    fn set_p95(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.frame_ms_p95 = f64::NAN;
    }
    fn set_max(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.frame_ms_max = f64::NAN;
    }
    fn set_gate(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.gate_fps = f64::NAN;
    }
    fn set_sp_thr(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().stall_threshold_ms = f64::NAN;
    }
    fn set_sp_rmax(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().raw_frame_ms_max = f64::NAN;
    }
    fn set_sp_rp50(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().raw_frame_ms_p50 = f64::NAN;
    }
    fn set_sp_rp95(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().raw_frame_ms_p95 = f64::NAN;
    }
    fn set_sp_fps(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().fps_raw_mean = f64::NAN;
    }
    fn set_sp_focus(r: &mut rgx_viz::bench_gate::BenchReport) {
        r.spike.as_mut().unwrap().focused_ratio = f64::NAN;
    }

    type ReportMutation = fn(&mut rgx_viz::bench_gate::BenchReport);
    let cases: [(&str, ReportMutation); 13] = [
        ("warmup_s", set_warmup),
        ("measure_s", set_measure),
        ("fps_mean", set_fps),
        ("frame_ms_p50", set_p50),
        ("frame_ms_p95", set_p95),
        ("frame_ms_max", set_max),
        ("gate_fps", set_gate),
        ("stall_threshold_ms", set_sp_thr),
        ("raw_frame_ms_max", set_sp_rmax),
        ("raw_frame_ms_p50", set_sp_rp50),
        ("raw_frame_ms_p95", set_sp_rp95),
        ("fps_raw_mean", set_sp_fps),
        ("focused_ratio", set_sp_focus),
    ];
    for (name, setter) in cases {
        let mut r = good.clone();
        setter(&mut r);
        let out = evaluate(&r, &opts);
        assert_ne!(out.status, GateStatus::Pass, "{name}=NaN 不得 PASS");
        assert_eq!(out.status, GateStatus::Fail, "{name}=NaN 必须 FAIL");
        assert_eq!(out.exit_code(), 1, "{name}=NaN 退出码必须 1");
        assert!(!out.reasons.is_empty(), "{name}=NaN 必须有原因");
        assert!(
            out.reasons.iter().any(|s| s.contains(name)),
            "{name}=NaN 原因须含字段名: {:?}",
            out.reasons
        );
    }

    // ±inf 同样硬失败（fps_mean）
    for v in [f64::INFINITY, f64::NEG_INFINITY] {
        let mut r = good.clone();
        r.fps_mean = v;
        let out = evaluate(&r, &opts);
        assert_eq!(out.status, GateStatus::Fail);
        assert!(
            out.reasons.iter().any(|s| s.contains("fps_mean")),
            "{:?}",
            out.reasons
        );
    }

    // opts.gate_fps 非有限也不得 PASS
    let mut bad_opts = opts.clone();
    bad_opts.gate_fps = f64::NAN;
    let out = evaluate(&good, &bad_opts);
    assert_eq!(out.status, GateStatus::Fail);
    assert!(out.reasons.iter().any(|s| s.contains("gate_fps")));
}

#[test]
fn parse_gate_args_rejects_non_finite_and_out_of_range() {
    let bad: Vec<Vec<&str>> = vec![
        vec!["--warmup", "NaN"],
        vec!["--warmup", "inf"],
        vec!["--warmup", "-inf"],
        vec!["--warmup", "-1"],
        vec!["--warmup", "1e999"],
        vec!["--seconds", "NaN"],
        vec!["--seconds", "inf"],
        vec!["--seconds", "-inf"],
        vec!["--seconds", "0"],
        vec!["--seconds", "-1"],
        vec!["--seconds", "1e999"],
        vec!["--gate", "NaN"],
        vec!["--gate", "inf"],
        vec!["--gate", "-inf"],
        vec!["--gate", "0"],
        vec!["--gate", "-5"],
        vec!["--gate", "1e999"],
        vec!["--timeout", "NaN"],
        vec!["--timeout", "inf"],
        vec!["--timeout", "-inf"],
        vec!["--timeout", "-1"],
        vec!["--timeout", "1e999"],
        vec!["--size", "0x600"],
        vec!["--size", "800x0"],
        vec!["--size", "0x0"],
        vec!["--size", "4294967296x600"],
        vec!["--size", "600x4294967296"],
        vec!["--size", "-800x600"],
        vec!["--size", "bad"],
        vec!["--tris", "0"],
        vec!["--tris", "-1"],
        vec!["--tris", "x"],
    ];
    for b in bad {
        let err = parse_gate_args(b.iter().copied().map(String::from))
            .expect_err(&format!("必须拒绝 {b:?}"));
        assert!(!err.is_empty(), "错误必须可读: {b:?}");
    }

    // 合法正控
    let ok = parse_gate_args(
        [
            "--warmup",
            "0",
            "--seconds",
            "1",
            "--gate",
            "30",
            "--timeout",
            "0",
            "--size",
            "800x600",
            "--tris",
            "1000",
        ]
        .map(String::from),
    )
    .expect("合法参数");
    assert_eq!(ok.warmup_s, 0.0);
    assert_eq!(ok.measure_s, 1.0);
    assert_eq!(ok.gate_fps, 30.0);
    assert_eq!(ok.timeout_s, 0.0);
    assert_eq!((ok.width, ok.height), (800, 600));
    assert_eq!(ok.tris, 1000);

    let ok = parse_gate_args(["--timeout", "10"].map(String::from)).unwrap();
    assert_eq!(ok.timeout_s, 10.0);
    let ok = parse_gate_args(["--size", "4294967295x1"].map(String::from)).unwrap();
    assert_eq!((ok.width, ok.height), (u32::MAX, 1));

    let def = parse_gate_args(Vec::<String>::new()).unwrap();
    assert_eq!((def.width, def.height), (1200, 700));
    assert_eq!(def.gate_fps, 30.0);
    let help = parse_gate_args(["--help".to_string()]).unwrap_err();
    assert!(help.starts_with("usage: rgx-bench-gate"));
    assert!(parse_gate_args(["--unknown".to_string()]).is_err());
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rgx-bench-gate-contract-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 与 inline `write_fake_bench` 同模式：Windows 用 .cmd copy，POSIX 用 sh。
fn write_fake_bench(dir: &Path, report: &Path, json: &str, code: i32) -> PathBuf {
    if cfg!(windows) {
        let p = dir.join("fake-bench.cmd");
        let body = if json.is_empty() {
            format!("@echo off\r\nexit /b {code}\r\n")
        } else {
            let payload = dir.join("fake-payload.jsonl");
            std::fs::write(&payload, format!("{json}\n")).unwrap();
            format!(
                "@echo off\r\ncopy /Y \"{}\" \"{}\" >nul\r\nexit /b {code}\r\n",
                payload.display(),
                report.display()
            )
        };
        std::fs::write(&p, body).unwrap();
        p
    } else {
        let p = dir.join("fake-bench.sh");
        let body = if json.is_empty() {
            format!("#!/bin/sh\nexit {code}\n")
        } else {
            format!(
                "#!/bin/sh\nprintf '%s\\n' '{json}' > '{path}'\nexit {code}\n",
                json = json,
                path = report.display()
            )
        };
        std::fs::write(&p, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perm = std::fs::metadata(&p).unwrap().permissions();
            perm.set_mode(0o755);
            std::fs::set_permissions(&p, perm).unwrap();
        }
        p
    }
}

#[test]
fn timeout_non_finite_or_negative_does_not_panic() {
    let tmp = TempDir::new("timeout");
    let report = tmp.0.join("report.jsonl");
    let good = sample_report(60.0, "NVIDIA RTX 4060", "PASS").to_json_line();
    let bin = write_fake_bench(&tmp.0, &report, &good, 0);

    for bad_timeout in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
        let _ = std::fs::remove_file(&report);
        let opts = GateOptions {
            bench_bin: Some(bin.clone()),
            report_path: Some(report.clone()),
            timeout_s: bad_timeout,
            ..Default::default()
        };
        let out = run_gate(&opts);
        assert_eq!(
            out.status,
            GateStatus::Fail,
            "timeout={bad_timeout} 必须 FAIL: {:?}",
            out.reasons
        );
        assert_ne!(out.status, GateStatus::Pass);
        assert_ne!(out.status, GateStatus::Skip);
        assert!(
            out.reasons
                .iter()
                .any(|r| r.to_ascii_lowercase().contains("timeout")),
            "timeout={bad_timeout} 原因须含 timeout: {:?}",
            out.reasons
        );
        assert!(
            !report.exists(),
            "非法 timeout 不得起子进程写报告（fake bench 未运行）"
        );
    }

    // 合法 timeout=0（不限）与 timeout=5 保持原 PASS/FAIL/SKIP 映射
    for ok_timeout in [0.0, 5.0] {
        let _ = std::fs::remove_file(&report);
        let opts = GateOptions {
            bench_bin: Some(bin.clone()),
            report_path: Some(report.clone()),
            timeout_s: ok_timeout,
            ..Default::default()
        };
        let out = run_gate(&opts);
        assert_eq!(
            out.status,
            GateStatus::Pass,
            "timeout={ok_timeout} PASS 正控: {:?}",
            out.reasons
        );
        assert_eq!(out.exit_code(), 0);
    }

    // FAIL 退出码 1 映射保持
    let bad_json = sample_report(12.0, "NVIDIA RTX 4060", "FAIL").to_json_line();
    let bin_fail = write_fake_bench(&tmp.0, &report, &bad_json, 1);
    let _ = std::fs::remove_file(&report);
    let opts = GateOptions {
        bench_bin: Some(bin_fail),
        report_path: Some(report.clone()),
        timeout_s: 5.0,
        ..Default::default()
    };
    let out = run_gate(&opts);
    assert_eq!(out.status, GateStatus::Fail);
    assert_eq!(out.exit_code(), 1);

    // SKIP（环境错 exit 2 且无报告）映射保持
    let bin_skip = write_fake_bench(&tmp.0, &report, "", 2);
    let _ = std::fs::remove_file(&report);
    let opts = GateOptions {
        bench_bin: Some(bin_skip),
        report_path: Some(report.clone()),
        timeout_s: 0.0,
        ..Default::default()
    };
    let out = run_gate(&opts);
    assert_eq!(out.status, GateStatus::Skip);
    assert_eq!(out.exit_code(), EXIT_SKIP);

    // 摘要 schema 常量仍在（不漂移）
    assert!(GATE_SCHEMA.contains("viz-gate"));
}
