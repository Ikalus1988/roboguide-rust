//! `rgx kin cfit`（构型约定拟合器）的 CLI 级判据。
//!
//! 这个命令是 `scripts/config_fit.py` 的 Rust 下沉（ADR-005）。判据分四层：
//!
//! 1. **命令契约**：缺 `--in` / 文件不存在 ⇒ 用法错（退出码 2），不是 panic；
//! 2. **不编造**：证据不足的字母在约定文件里必须是 `null`（不是占位规则）；
//! 3. **产物可用**：写出的 JSON 必须能被 `ConfigConvention::from_json` 读回来
//!    ——否则错在拟合器却报在消费者（`kin selrate`）；
//! 4. **端到端**：拟合出的约定喂给 `kin selrate` 能真的生效（命令行里看得到规则与死区）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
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

/// 造一份带 (j_deg, cfg) 的样本 JSONL：F/N 跟 J5 走（真机 330L 实测形状）。
fn write_samples(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-cfit-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("samples.jsonl");
    let mut body = String::new();
    // F/N 跟 J5；U/D 与 T/B 只有一类（不可辨识 ⇒ 必须写 null）
    for (j5, cfg) in [
        (-30.0, "N U T, 0, 0, 0"),
        (-10.0, "N U T, 0, 0, 0"),
        (20.0, "F U T, 0, 0, 0"),
        (40.0, "F U T, 0, 0, 0"),
    ] {
        body.push_str(&format!(
            "{{\"id\":\"s{j5}\",\"j_deg\":[0,0,0,0,{j5},0],\"cfg\":\"{cfg}\",\"arrived\":true}}\n"
        ));
    }
    std::fs::write(&path, body).expect("write samples");
    path
}

#[test]
fn missing_arguments_are_usage_errors_not_panics() {
    let (code, text) = rgx(&["kin", "cfit"]);
    assert_eq!(code, 2, "缺 --in 必须是用法错：\n{text}");
    assert!(text.contains("--in"), "{text}");

    let (code2, text2) = rgx(&["kin", "cfit", "--in", "no/such/file.jsonl"]);
    assert_eq!(code2, 2, "{text2}");
    assert!(text2.contains("cannot read"), "{text2}");
}

#[test]
fn a_letter_with_only_one_class_is_written_as_null_not_a_placeholder_rule() {
    let samples = write_samples("null-letter");
    let out = samples.with_file_name("conv.json");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--allow-partial",
        "--holdout",
        "0",
    ]);
    assert_eq!(code, 0, "{text}");

    let raw = std::fs::read_to_string(&out).expect("convention file");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid json");
    // 拟合出来的字母有规则
    assert!(doc.get("front").is_some_and(|v| !v.is_null()), "{raw}");
    assert_eq!(
        doc["front"]["axis"], 5,
        "F/N 应该拟合到 J5（1-based 是 5）：{raw}"
    );
    assert_eq!(doc["front"]["deadband_deg"], 0.05, "{raw}");
    // 只有一类的字母必须是 null（不许写占位规则）
    assert!(doc["up"].is_null(), "U/D 只有一类 ⇒ 必须 null：{raw}");
    assert!(doc["top"].is_null(), "T/B 只有一类 ⇒ 必须 null：{raw}");
    // 证据不足 ⇒ 不许标 calibrated
    assert_eq!(doc["calibrated"], false, "{raw}");
    assert_eq!(doc["_evidence"]["up"]["identifiable"], false, "{raw}");

    let _ = std::fs::remove_dir_all(samples.parent().unwrap());
}

#[test]
fn the_emitted_convention_is_consumable_by_selrate() {
    // 拟合 → 写文件 → 喂给 selrate：必须能读回、规则与死区都生效
    let samples = write_samples("e2e");
    let out = samples.with_file_name("conv.json");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--allow-partial",
        "--holdout",
        "0",
    ]);
    assert_eq!(code, 0, "{text}");

    let (code2, text2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &samples.to_string_lossy(),
        "--model",
        &fx("synth6-3d.def"),
        "--convention",
        &out.to_string_lossy(),
        "--json",
    ]);
    // selrate 的退出码跟一致率走（这批合成样本不是 100%）⇒ 非零是正常的
    assert!(code2 == 0 || code2 == 1, "{text2}");
    assert!(
        text2.contains("convention_source"),
        "必须报出约定文件来源：\n{text2}"
    );
    // `synthetic` 的语义是「未与 ROBOGUIDE 对拍」⇒ 这批夹具确实没对拍，它仍是 true；
    // 但**来源**必须说清是「拟合出来的」而不是「代码里的占位默认值」。
    // （2026-12-01 修：旧字段把两件事混成一个，会让真实拟合产物被读成人造占位）
    assert!(
        text2.contains("\"convention_source_kind\":\"fitted_from_samples\""),
        "必须报出约定来源是拟合而不是占位：\n{text2}"
    );
    // 规则文本里要有 J5 与死区（阈值来自数据：-30/-10 是 N、20/40 是 F）
    assert!(text2.contains("J5 >"), "约定规则必须生效：\n{text2}");
    assert!(text2.contains("±0.05"), "死区必须生效：\n{text2}");

    let _ = std::fs::remove_dir_all(samples.parent().unwrap());
}

#[test]
fn without_allow_partial_an_uncalibrated_fit_writes_nothing() {
    // 未校准 + 没给 --allow-partial ⇒ 不落文件（半成品约定拿去选支会得到
    // 「看起来像结论」的错误结果）
    let samples = write_samples("no-partial");
    let out = samples.with_file_name("conv.json");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--holdout",
        "0",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        text.contains("不出文件"),
        "必须明说为什么不落文件：\n{text}"
    );
    assert!(!out.exists(), "不该写出文件：{text}");

    let _ = std::fs::remove_dir_all(samples.parent().unwrap());
}

#[test]
fn report_only_writes_nothing_and_prints_the_evidence() {
    let samples = write_samples("report-only");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--report-only",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("rows: 4"), "{text}");
    // 2 个反类样本 ⇒ 证据是 weak（不是 strong，也不该假装 strong）
    assert!(text.contains("证据=weak"), "{text}");
    assert!(text.contains("calibrated = false"), "{text}");
    // 报告里要点名「还差什么」，不许静默
    assert!(text.contains("还差"), "{text}");

    let _ = std::fs::remove_dir_all(samples.parent().unwrap());
}

#[test]
fn a_malformed_row_names_the_line_and_does_not_silently_skip() {
    let dir = std::env::temp_dir().join("rgx-cfit-badrow");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("bad.jsonl");
    std::fs::write(
        &path,
        "{\"id\":\"ok\",\"j_deg\":[0,0,0,0,0,0],\"cfg\":\"N U T, 0, 0, 0\"}\n\
         {\"id\":\"bad\",\"j_deg\":[0,0,0],\"cfg\":\"N U T, 0, 0, 0\"}\n",
    )
    .expect("write");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &path.to_string_lossy(),
        "--report-only",
    ]);
    assert_eq!(code, 2, "坏行必须是输入错：\n{text}");
    assert!(text.contains("line 2"), "必须报出行号：\n{text}");
    assert!(text.contains("6 numbers"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn leftover_names_in(dir: &std::path::Path, allowed: &[&str]) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("read_dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !allowed.contains(&n.as_str()))
        .collect()
}

#[test]
fn holdout_rejects_non_finite_out_of_range_and_non_numeric() {
    let samples = write_samples("holdout-bad");
    let out = samples.with_file_name("conv.json");
    std::fs::write(&out, b"old convention bytes").expect("seed old out");
    for bad in ["NaN", "inf", "-inf", "-0.1", "0.51", "abc"] {
        let (code, text) = rgx(&[
            "kin",
            "cfit",
            "--in",
            &samples.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
            "--allow-partial",
            "--holdout",
            bad,
        ]);
        assert_eq!(code, 2, "--holdout {bad} 必须是参数错：\n{text}");
        assert!(text.contains("--holdout"), "--holdout {bad}: {text}");
        assert!(text.contains("[0.0, 0.5]"), "--holdout {bad}: {text}");
        assert_eq!(
            std::fs::read(&out).expect("old out must remain"),
            b"old convention bytes",
            "--holdout {bad} 非法时不得改动旧目标"
        );
        let leftovers =
            leftover_names_in(samples.parent().unwrap(), &["samples.jsonl", "conv.json"]);
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
    }
    // 旧目标不存在时也不能写出任何文件
    let _ = std::fs::remove_file(&out);
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--allow-partial",
        "--holdout",
        "NaN",
    ]);
    assert_eq!(code, 2, "{text}");
    assert!(!out.exists(), "非法 --holdout 不得写出文件：{text}");
    let _ = std::fs::remove_dir_all(samples.parent().unwrap());
}

#[test]
fn holdout_accepts_zero_two_tenths_and_half() {
    let samples = write_samples("holdout-ok");
    let dir = samples.parent().unwrap().to_path_buf();
    for ratio in ["0", "0.2", "0.5"] {
        let out = dir.join(format!("conv-{ratio}.json"));
        std::fs::write(&out, b"old bytes").expect("seed old out");
        let (code, text) = rgx(&[
            "kin",
            "cfit",
            "--in",
            &samples.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
            "--allow-partial",
            "--holdout",
            ratio,
        ]);
        assert_eq!(code, 0, "--holdout {ratio} 应合法：\n{text}");
        assert!(
            text.contains(&format!("wrote {}", out.to_string_lossy())),
            "缺成功 wrote 行：\n{text}"
        );
        let raw = std::fs::read_to_string(&out).expect("convention file");
        assert_ne!(raw, "old bytes", "原子替换后必须是新内容");
        rgx_kin::config::ConfigConvention::from_json(&raw)
            .unwrap_or_else(|e| panic!("--holdout {ratio} 产物读不回来：{e}\n{raw}"));
        let allowed = [
            "samples.jsonl",
            "conv-0.json",
            "conv-0.2.json",
            "conv-0.5.json",
        ];
        let leftovers = leftover_names_in(&dir, &allowed);
        assert!(
            leftovers.is_empty(),
            "--holdout {ratio} 临时文件残留：{leftovers:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn out_atomic_write_rejects_a_directory_target_and_leaves_no_temp() {
    let samples = write_samples("out-dir");
    let dir = samples.parent().unwrap().to_path_buf();
    let out = dir.join("conv.json");
    std::fs::create_dir_all(&out).expect("mkdir target directory");
    let (code, text) = rgx(&[
        "kin",
        "cfit",
        "--in",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--allow-partial",
        "--holdout",
        "0",
    ]);
    assert_ne!(code, 0, "目标为目录必须失败：\n{text}");
    assert!(text.contains("不是常规文件"), "应说明拒绝原因：\n{text}");
    assert!(out.is_dir(), "目录目标必须原样保留");
    let leftovers = leftover_names_in(&dir, &["samples.jsonl", "conv.json"]);
    assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
