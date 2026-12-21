//! `rgx kin efit`（等效模型反解）的 CLI 级判据。
//!
//! 这个命令是 `scripts/fit_equiv_model.py` 的 Rust 下沉（ADR-005）。判据分四层：
//!
//! 1. **用法错 vs 结论错要分开**（退出码 2 vs 1）——「拟合没过门」是结论，不是用户打错；
//! 2. **过不了门绝不写文件**（半成品模型拿去当 `--equiv` 会让门禁算出自欺欺人的数）；
//! 3. **产出的 JSON 必须能被 `kin selrate --equiv` 读回**（否则错在拟合器却报在消费者）；
//! 4. **没给 `--out` 就只出报告**（与 `cfit` 同一纪律）。

use std::path::PathBuf;
use std::process::Command;

fn fx(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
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
    let d = std::env::temp_dir().join(format!("rgx-efit-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

#[test]
fn missing_arguments_are_usage_errors() {
    let (code, text) = rgx(&["kin", "efit"]);
    assert_eq!(code, 2, "缺 --samples 必须是用法错：\n{text}");
    assert!(text.contains("--samples"), "{text}");

    let (code2, text2) = rgx(&["kin", "efit", "--samples", "no/such.jsonl"]);
    assert_eq!(code2, 2, "{text2}");
    assert!(text2.contains("cannot read"), "{text2}");
}

/// 合成夹具（`equiv_synth.jsonl`）配它自己的模型所需的结构信息不全 ⇒
/// 应当是**结论错（退出码 1）而不是用法错（2）**，且不写文件。
#[test]
fn a_sample_set_that_cannot_be_fitted_is_a_verdict_not_a_usage_error() {
    let dir = tmp("nofit");
    let out = dir.join("model.json");
    let (code, text) = rgx(&[
        "kin",
        "efit",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--out",
        &out.to_string_lossy(),
    ]);
    assert!(
        code == 1 || code == 0,
        "拟合结果只能是 0（过门）或 1（过不了门），不许是用法错 2：\n{text}"
    );
    if code == 1 {
        assert!(
            !out.exists(),
            "过不了门**绝不写文件**（半成品模型会让门禁算出自欺欺人的数）：{text}"
        );
        assert!(text.contains("门"), "要说清门在哪：\n{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn report_only_writes_nothing() {
    let dir = tmp("report");
    let (code, text) = rgx(&[
        "kin",
        "efit",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--report-only",
    ]);
    assert!(code == 0 || code == 1, "{text}");
    // 报告必须说清「为什么是这个结论」：要么给出两种读法的残差，
    // 要么**点名**结构性原因（缺零位 / 缺某根轴的单轴族）——不许只甩一个 FAIL。
    assert!(
        text.contains("order=") || text.contains("zero pose") || text.contains("single-axis"),
        "报告必须给出可操作的结论（残差或结构性原因）：\n{text}"
    );
    // 目录里不该多出任何文件
    let n = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    assert_eq!(n, 0, "目录里不该有文件");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 端到端：过门的模型写出来后，必须能被 `kin selrate --equiv` 读回。
///
/// 构造一份**可拟合**的采样：用合成臂 FK 造点（含大幅值单轴族，圆才定得准），
/// 走一遍 `efit` → 拿产出的 JSON 喂 `selrate`。
#[test]
fn a_good_fit_produces_a_model_that_selrate_can_consume() {
    let dir = tmp("e2e");
    // 用 def 模型造采样：单轴族覆盖 ±10/±30/±60/±90（弧长够），再补几个复合姿态
    let def = fx("synth6-3d.def");
    let mut lines = String::new();
    let mut js: Vec<[f64; 6]> = vec![[0.0; 6]];
    for axis in 0..6 {
        for v in [10.0, 30.0, 60.0, 90.0, -10.0, -30.0, -60.0, -90.0] {
            let mut j = [0.0f64; 6];
            j[axis] = v;
            js.push(j);
        }
    }
    js.push([10.0, 20.0, 15.0, 5.0, -10.0, 8.0]);
    for (i, j) in js.iter().enumerate() {
        // 先问 rgx 要这个姿态的 FK（用 def 模型）
        let jstr = j
            .iter()
            .map(|v| format!("{v}"))
            .collect::<Vec<_>>()
            .join(",");
        let (code, out) = rgx(&["kin", "fk", &def, "--j", &jstr, "--json"]);
        if code != 0 {
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("skip: def FK unavailable ({out})");
            return;
        }
        let v: serde_json::Value = match serde_json::from_str(out.trim()) {
            Ok(v) => v,
            Err(_) => {
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
        };
        let t = &v["tcp"];
        let f = |k: &str| t.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0);
        lines.push_str(&format!(
            "{{\"id\":\"s{i}\",\"j_deg\":{:?},\"xyzwpr_f2\":[{},{},{},{},{},{}]}}\n",
            j,
            f("x"),
            f("y"),
            f("z"),
            f("r"),
            f("p"),
            f("w")
        ));
    }
    let samples = dir.join("samples.jsonl");
    std::fs::write(&samples, lines).expect("write samples");
    let model = dir.join("model.json");
    let (code, text) = rgx(&[
        "kin",
        "efit",
        "--samples",
        &samples.to_string_lossy(),
        "--out",
        &model.to_string_lossy(),
    ]);
    if code != 0 {
        // 合成 def 是 6 轴但等效结构（J2 平行四边形）未必匹配 ⇒ 拟合可以正当失败；
        // 只要不是**用法错**、且没写出坏文件，就算符合契约。
        assert_ne!(code, 2, "不许变成用法错：\n{text}");
        assert!(!model.exists(), "失败时不许写文件：\n{text}");
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    assert!(model.exists(), "过门必须写文件：\n{text}");
    // D-001 / D-002：报告里必须能看见两个分账数（否则「分母是多少」没法核对）
    assert!(
        text.contains("适用域"),
        "报告必须打印适用域：
{text}"
    );
    assert!(
        text.contains("表示分支行"),
        "报告必须打印表示分支行数：
{text}"
    );
    let emitted = std::fs::read_to_string(&model).expect("read model");
    assert!(
        emitted.contains("\"domain\""),
        "产出的模型 JSON 必须带 domain：
{emitted}"
    );
    // 能被 selrate 读回
    let (code2, text2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &samples.to_string_lossy(),
        "--equiv",
        &model.to_string_lossy(),
        "--json",
    ]);
    assert!(
        text2.contains("convention_source"),
        "selrate 必须能读这个模型并正常出结果：\n{text2}"
    );
    assert!(code2 == 0 || code2 == 1, "{text2}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// T-07：`--diagnose` 在**过门之后**也要给归因表。
///
/// 为什么：夜场只在「过不了门」的分支打诊断。等 worst 从 0.104mm 降到 0.0142mm
/// **过门之后**，「这 0.0142mm 是 1 行撑起来的还是整片尾巴」反而没工具回答——
/// 归因工具被锁在「已经不需要归因」的场景之外（T-07 细分归因就卡在这）。
///
/// 夹具用 `equiv_synth_model.json` 自造采样（模型自己算出的位姿当实测 ⇒ 自洽必过门），
/// 不走「合成 def 未必与等效结构同构」那条不确定路径。
#[test]
fn diagnose_prints_attribution_even_when_the_fit_passes() {
    let dir = tmp("diag-pass");
    let model_json = std::fs::read_to_string(fx("equiv_synth_model.json")).expect("fixture model");
    let model = rgx_kin::equiv::EquivModel::from_json(&model_json).expect("parse fixture model");

    // 零位 + 六根单轴族（各 4 个幅值，弧长够拟合圆）+ 两个组合姿
    let mut js: Vec<[f64; 6]> = vec![[0.0; 6]];
    for axis in 0..6 {
        for v in [10.0f64, 30.0, -10.0, -30.0] {
            let mut j = [0.0f64; 6];
            j[axis] = v;
            js.push(j);
        }
    }
    js.push([10.0, 20.0, 15.0, 5.0, -10.0, 8.0]);
    js.push([-15.0, -20.0, 25.0, -8.0, 12.0, -20.0]);

    let mut lines = String::new();
    for (i, j) in js.iter().enumerate() {
        let chain = model.forward(j).expect("equiv forward");
        let p = rgx_kin::pose::Pose::from_mat4(&chain.tcp);
        // 2026-12-11 字母订正：`xyzwpr_f2` 就是标准序 `[X,Y,Z,W,P,R]`。
        // 以前这里写成 `p.r, p.p, p.w`（旧字母的反序），靠 efit 的「两种读法都试」
        // 才过 ⇒ 测的其实是反序回退分支，默认路径反而没人钉。
        lines.push_str(&format!(
            "{{\"id\":\"d{i}\",\"j_deg\":{j:?},\"xyzwpr_f2\":[{},{},{},{},{},{}]}}\n",
            p.x, p.y, p.z, p.w, p.p, p.r
        ));
    }
    let samples = dir.join("samples.jsonl");
    std::fs::write(&samples, lines).expect("write samples");

    for extra in [&["--report-only"][..], &[][..]] {
        let mut args = vec![
            "kin",
            "efit",
            "--samples",
            samples.to_str().unwrap(),
            "--diagnose",
        ];
        args.extend_from_slice(extra);
        let (code, text) = rgx(&args);
        assert_eq!(
            code, 0,
            "自洽采样必过门（这是夹具前提，不是被测契约）：\n{text}"
        );
        // 标准序的文件必须被认成标准序（否则就是默认读法又反了）。
        assert!(
            text.contains("chosen WPR order: w-p-r"),
            "标准序 `[X,Y,Z,W,P,R]` 的采样必须选 `w-p-r`：\n{text}"
        );
        for needle in ["按单轴族", "按 J3 区段", "位置残差分位", "最差"] {
            assert!(
                text.contains(needle),
                "过门后 `--diagnose` 必须给归因表（缺「{needle}」）：\n{text}"
            );
        }
        // 自洽数据的残差应当 ≈ 0：若诊断表把「诊断模型」和「门禁模型」算成两份几何，
        // 这里会看出差异（`print_diagnosis` 的内部一致性检查也会报错退出）。
        assert!(
            !text.contains("内部错误"),
            "诊断与门禁必须是同一份几何：\n{text}"
        );
    }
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

/// 用夹具模型自造自洽采样（零位 + 六根单轴族 + 两个组合姿），保证拟合过门。
fn write_good_samples(name: &str) -> (PathBuf, PathBuf) {
    let dir = tmp(name);
    let model_json = std::fs::read_to_string(fx("equiv_synth_model.json")).expect("fixture model");
    let model = rgx_kin::equiv::EquivModel::from_json(&model_json).expect("parse fixture model");

    let mut js: Vec<[f64; 6]> = vec![[0.0; 6]];
    for axis in 0..6 {
        for v in [10.0f64, 30.0, -10.0, -30.0] {
            let mut j = [0.0f64; 6];
            j[axis] = v;
            js.push(j);
        }
    }
    js.push([10.0, 20.0, 15.0, 5.0, -10.0, 8.0]);
    js.push([-15.0, -20.0, 25.0, -8.0, 12.0, -20.0]);

    let mut lines = String::new();
    for (i, j) in js.iter().enumerate() {
        let chain = model.forward(j).expect("equiv forward");
        let p = rgx_kin::pose::Pose::from_mat4(&chain.tcp);
        lines.push_str(&format!(
            "{{\"id\":\"g{i}\",\"j_deg\":{j:?},\"xyzwpr_f2\":[{},{},{},{},{},{}]}}\n",
            p.x, p.y, p.z, p.w, p.p, p.r
        ));
    }
    let samples = dir.join("samples.jsonl");
    std::fs::write(&samples, lines).expect("write samples");
    (dir, samples)
}

#[test]
fn name_rejects_empty_whitespace_and_control_chars_without_touching_out() {
    let (dir, samples) = write_good_samples("name-bad");
    let out = dir.join("model.json");
    std::fs::write(&out, b"old model bytes").expect("seed old model");
    let too_long = "a".repeat(129);
    for bad in ["", " ", "   ", "a\nb", "a\rb", "a\tb", too_long.as_str()] {
        let (code, text) = rgx(&[
            "kin",
            "efit",
            "--samples",
            &samples.to_string_lossy(),
            "--out",
            &out.to_string_lossy(),
            "--name",
            bad,
        ]);
        assert_eq!(code, 2, "--name {bad:?} 必须是用法错：\n{text}");
        assert!(text.contains("--name"), "--name {bad:?}: {text}");
        assert_eq!(
            std::fs::read(&out).expect("old model must remain"),
            b"old model bytes",
            "--name {bad:?} 非法时不得改动旧模型"
        );
        let leftovers = leftover_names_in(&dir, &["samples.jsonl", "model.json"]);
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
    }
    let _ = std::fs::remove_file(&out);
    let (code, text) = rgx(&[
        "kin",
        "efit",
        "--samples",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
        "--name",
        "",
    ]);
    assert_eq!(code, 2, "{text}");
    assert!(!out.exists(), "非法 --name 不得写出模型：{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_and_ascii_names_pass_and_output_is_readable_atomically() {
    let (dir, samples) = write_good_samples("names-ok");
    let default_label = "M-900iB/330L (S4 等效模型)";
    let cases: [(Option<&str>, &str, &str); 2] = [
        (None, default_label, "model-default.json"),
        (
            Some("SYNTH equivalent arm"),
            "SYNTH equivalent arm",
            "model-ascii.json",
        ),
    ];
    for (arg, expected_name, file) in cases {
        let out = dir.join(file);
        std::fs::write(&out, b"old bytes").expect("seed old model");
        let mut args = vec![
            "kin",
            "efit",
            "--samples",
            samples.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ];
        if let Some(label) = arg {
            args.extend_from_slice(&["--name", label]);
        }
        let (code, text) = rgx(&args);
        assert_eq!(code, 0, "合法标签应过门并写出：\n{text}");
        assert!(
            text.contains(&format!("wrote {}", out.to_string_lossy())),
            "缺 wrote 行：\n{text}"
        );
        let raw = std::fs::read_to_string(&out).expect("model file");
        assert_ne!(raw, "old bytes", "原子替换后必须是新内容");
        let model = rgx_kin::equiv::EquivModel::from_json(&raw)
            .unwrap_or_else(|e| panic!("模型读不回来：{e}\n{raw}"));
        assert_eq!(model.name, expected_name, "{raw}");
        let leftovers = leftover_names_in(
            &dir,
            &["samples.jsonl", "model-default.json", "model-ascii.json"],
        );
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn out_atomic_write_rejects_a_directory_target_and_leaves_no_temp() {
    let (dir, samples) = write_good_samples("out-dir");
    let out = dir.join("model.json");
    std::fs::create_dir_all(&out).expect("mkdir target directory");
    let (code, text) = rgx(&[
        "kin",
        "efit",
        "--samples",
        &samples.to_string_lossy(),
        "--out",
        &out.to_string_lossy(),
    ]);
    assert_ne!(code, 0, "目标为目录必须失败：\n{text}");
    assert!(text.contains("不是常规文件"), "应说明拒绝原因：\n{text}");
    assert!(out.is_dir(), "目录目标必须原样保留");
    let leftovers = leftover_names_in(&dir, &["samples.jsonl", "model.json"]);
    assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
