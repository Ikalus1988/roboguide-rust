//! `rgx gen poses`（独立对拍姿态生成器）的 CLI 级判据。
//!
//! 这个命令是 `scripts/gen_bulk_poses.py` 的 Rust 下沉（ADR-005）。判据分四层：
//!
//! 1. **输出契约**：`index.jsonl` 的字段（`id/group/j_deg/prog/kl`）与 `.KL` 文件数
//!    —— 采集链（`kin_calib_sample.py`）按这个契约读；
//! 2. **程序名铁律**：无下划线 + 带序号 + 唯一（两条都是实测血债）；
//! 3. **可复现**：同种子同输出；
//! 4. **不猜**：没给 `--model` 就**不做**可达过滤，且必须明说。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn rgx(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), text)
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx-genpose-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn missing_arguments_are_usage_errors() {
    let (code, text) = rgx(&["gen", "poses"]);
    assert_eq!(code, 2, "缺 --out 必须是用法错：\n{text}");
    assert!(text.contains("--out"), "{text}");

    let (code2, text2) = rgx(&["gen", "poses", "--out", "/tmp/x", "--groups", "nope"]);
    assert_eq!(code2, 2, "未知组名必须是用法错：\n{text2}");
    assert!(text2.contains("nope"), "{text2}");
    assert!(text2.contains("semantic"), "要列出已知组名：\n{text2}");
}

#[test]
fn the_index_and_kl_files_follow_the_collection_contract() {
    let dir = tmp("contract");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic,ud,tb",
        "--count",
        "0",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("生成"), "{text}");

    let index = std::fs::read_to_string(dir.join("index.jsonl")).expect("index.jsonl");
    let lines: Vec<&str> = index.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(!lines.is_empty(), "index 不能空");
    for line in &lines {
        let v: serde_json::Value = serde_json::from_str(line).expect("index line must be JSON");
        // 采集链依赖这四个字段
        assert!(v.get("id").and_then(|x| x.as_str()).is_some(), "{line}");
        assert!(v.get("group").and_then(|x| x.as_str()).is_some(), "{line}");
        assert_eq!(
            v.get("j_deg").and_then(|x| x.as_array()).map(|a| a.len()),
            Some(6),
            "{line}"
        );
        assert!(v.get("prog").and_then(|x| x.as_str()).is_some(), "{line}");
        assert!(v.get("kl").and_then(|x| x.as_str()).is_some(), "{line}");
    }
    // 每个点都要有对应的 .KL；模板 `/POS` 必须 `UT : 1`（PRD A2：UT : 0 ⇒ ASBN-022）
    let mut kl_count = 0usize;
    for entry in std::fs::read_dir(&dir).expect("dir").filter_map(|e| e.ok()) {
        if !entry.path().extension().is_some_and(|x| x == "KL") {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).expect("read .KL");
        assert!(
            text.contains("UF : 0, UT : 1,"),
            "{} 缺 UT : 1",
            entry.path().display()
        );
        assert!(
            !text.contains("UT : 0"),
            "{} 写了禁止的 UT : 0",
            entry.path().display()
        );
        kl_count += 1;
    }
    assert_eq!(kl_count, lines.len(), "每个点必须有一个 .KL");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn program_names_are_underscore_free_indexed_and_unique() {
    // 两条实测血债：① TP 程序名不许下划线（ktrans 报 Id expected.）；
    // ② 必须带序号且唯一（同名 COPY OVERWRITE 不一定替换 ⇒ 会跑到别的程序）
    let dir = tmp("prognames");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic,j1combo",
        "--count",
        "0",
    ]);
    assert_eq!(code, 0, "{text}");
    let index = std::fs::read_to_string(dir.join("index.jsonl")).expect("index");
    let mut seen = std::collections::HashSet::new();
    for line in index.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("json");
        let prog = v["prog"].as_str().expect("prog");
        assert!(!prog.contains('_'), "程序名不许下划线：{prog}");
        assert!(prog.len() <= 12, "程序名 ≤12 字符：{prog}");
        assert!(
            prog.chars().any(|c| c.is_ascii_digit()),
            "程序名必须带序号：{prog}"
        );
        assert!(seen.insert(prog.to_string()), "程序名必须唯一：{prog}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_same_seed_reproduces_the_same_poses() {
    let mk = |dir: &PathBuf| {
        std::fs::create_dir_all(dir).expect("dir");
        rgx(&[
            "gen",
            "poses",
            "--out",
            &dir.to_string_lossy(),
            "--groups",
            "bulk",
            "--count",
            "30",
            "--seed",
            "12345",
        ])
    };
    let a = tmp("seed-a");
    let b = tmp("seed-b");
    let (c1, t1) = mk(&a);
    let (c2, t2) = mk(&b);
    assert_eq!(c1, 0, "{t1}");
    assert_eq!(c2, 0, "{t2}");
    let ia = std::fs::read_to_string(a.join("index.jsonl")).expect("a");
    let ib = std::fs::read_to_string(b.join("index.jsonl")).expect("b");
    assert_eq!(ia, ib, "同种子必须逐字节复现");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn without_a_model_no_reachability_filtering_is_claimed() {
    // 没模型 ⇒ 不做可达过滤，**且必须明说**（否则「采回来没到位」会归错因）
    let dir = tmp("nomodel");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "bulk",
        "--count",
        "40",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("没做可达性过滤"),
        "必须明说没做可达过滤：\n{text}"
    );
    assert!(
        text.contains("物理不可达被丢弃：0"),
        "没模型时不该有丢弃计数：\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_fit_set_excludes_those_points_from_the_independent_batch() {
    // 「独立」的定义：不许出现在拟合集里
    let dir = tmp("fitset");
    let samples = fixture("selrate_synth.jsonl");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "axis",
        "--count",
        "0",
        "--fit-set",
        &samples.to_string_lossy(),
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("拟合集排除"),
        "必须报出排除了多少个拟合点：\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dry_run_writes_nothing() {
    let dir = tmp("dryrun");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "0",
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(!dir.exists(), "--dry-run 不许写任何文件：{text}");
}

#[test]
fn coupling_limits_filter_and_report_the_window() {
    // 实测血债（2026-12-01 G13X）：J2/J3 耦合窗外的点控制器直接 MOTN-017 拒运动
    // ⇒ `--limits` 里的 `couplings` 必须生效、计数，且留下的点全在窗内。
    let limits_dir = std::env::temp_dir().join("rgx-genpose-coupling-limits");
    std::fs::create_dir_all(&limits_dir).expect("limits dir");
    let limits = limits_dir.join("limits.json");
    std::fs::write(
        &limits,
        r#"{
          "j2": [-75, 76], "j3": [-133.7, 30],
          "couplings": [
            {"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0,
             "source": "G13X 实测 2026-12-01"}
          ]
        }"#,
    )
    .expect("write limits");

    let dir = tmp("coupling");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "ud,bulk",
        "--count",
        "200",
        "--limits",
        &limits.to_string_lossy(),
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("耦合限位：J2+J3 ∈ [-61, 65]"),
        "要报出耦合窗口：\n{text}"
    );
    assert!(
        !text.contains("耦合包络外被丢弃：0；"),
        "ud 组整组在窗外，必须有丢弃计数：\n{text}"
    );

    // 留下的每个点都必须在 J2+J3 窗口内
    let index = std::fs::read_to_string(dir.join("index.jsonl")).expect("index");
    assert!(!index.trim().is_empty(), "窗内应留有点");
    for line in index.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("json");
        let j = v["j_deg"].as_array().expect("j_deg");
        let sum = j[1].as_f64().unwrap() + j[2].as_f64().unwrap();
        assert!(
            (-61.0..=65.0).contains(&sum),
            "留下的点必须在 J2+J3 窗口内：{line}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&limits_dir);
}

#[test]
fn a_malformed_limits_file_is_an_error_not_a_silent_wide_open_default() {
    let limits_dir = std::env::temp_dir().join("rgx-genpose-bad-limits");
    std::fs::create_dir_all(&limits_dir).expect("limits dir");
    let limits = limits_dir.join("limits.json");
    std::fs::write(&limits, r#"{"j2": [10, -10]}"#).expect("write");
    let dir = tmp("badlimits");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "0",
        "--limits",
        &limits.to_string_lossy(),
        "--dry-run",
    ]);
    assert_eq!(code, 2, "坏限位文件必须报错退出：\n{text}");
    assert!(text.contains("j2"), "要指名坏字段：{text}");
    let _ = std::fs::remove_dir_all(&limits_dir);
}
