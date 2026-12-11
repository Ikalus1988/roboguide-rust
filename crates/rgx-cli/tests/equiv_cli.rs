//! `rgx kin fk --equiv` / `rgx kin selrate --equiv`：等效模型路径的 CLI 级判据。
//!
//! 判据：
//!
//! 1. **命令契约**：等效模型能出 TCP（位置 + 姿态），退出码 0；
//! 2. **模型自检**：合成夹具的采样就是这台合成机器生成的 ⇒ 自检必须**逐行过门**
//!    （≤0.05mm）；这正是 G3.1 分母成立的前提；
//! 3. **采样 WPR 分量顺序**：S4 回读给的是 `[X, Y, Z, R, P, W]`（W 与 R 互换）。
//!    按 `[W, P, R]` 读，自检必须**不过门**（位置/姿态差一个 180°）——
//!    这条把「读反了」钉成回归项，别让它悄悄回来。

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

fn json_int(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

fn json_bool(text: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

#[test]
fn equivalent_model_fk_reports_the_declared_tcp() {
    let (code, text) = rgx(&[
        "kin",
        "fk",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--j",
        "0,0,0,0,0,0",
        "--json",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("\"model_kind\":\"equivalent\""), "{text}");
    assert!(text.contains("\"x\":100.0"), "{text}");
    assert!(text.contains("\"z\":50.0"), "{text}");
    assert!(text.contains("\"calibrated\":true"), "{text}");
}

#[test]
fn equivalent_model_passes_the_self_check_on_every_row() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--json",
    ]);
    let _ = code; // 退出码跟随 --min-rate，与本判据无关
    let known = json_int(&text, "model_known").expect("model_known");
    let ok = json_int(&text, "model_ok").expect("model_ok");
    assert_eq!(known, 8, "合成夹具有 8 行：{text}");
    assert_eq!(ok, known, "等效模型必须逐行过模型自检门：{text}");
    assert_eq!(json_bool(&text, "model_gate_pass"), Some(true), "{text}");
    // 支命中数不能超过样本数（合成玩具机多解多，支命中只做上界约束）
    let found = json_int(&text, "found_in_branch").expect("found_in_branch");
    assert!(found <= known, "支命中数不能超过样本数：{text}");
}

#[test]
fn no_domain_block_is_reported_as_undefined_not_as_in_domain() {
    // D-002 的第一条纪律：老模型 JSON 没有 domain ⇒ 必须报 `domain_defined=false`，
    // 而且**分母照旧全额**（旧行为不变），不许悄悄当成"域内已分账"。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--json",
    ]);
    let _ = code;
    assert_eq!(
        json_bool(&text, "domain_defined"),
        Some(false),
        "没有 domain 块时必须报 false：{text}"
    );
    assert_eq!(json_int(&text, "out_of_domain_rows"), Some(0), "{text}");
    assert_eq!(json_int(&text, "branch_flip_rows"), Some(0), "{text}");
    assert_eq!(json_int(&text, "model_known"), Some(8), "{text}");
}

#[test]
fn domain_out_rows_leave_the_denominator_and_stay_visible() {
    // D-002 的判据：域外行**单列**、不进 `model_ok` 分母，但也不许消失。
    // 造一个只允许 J3∈[0,0] 的域 ⇒ 夹具里 EQ04(-30°)、EQ08(-25°) 两行域外。
    let src = std::fs::read_to_string(fixture("equiv_synth_model.json")).expect("model fixture");
    let mut model: serde_json::Value = serde_json::from_str(&src).expect("model json");
    model["domain"] = serde_json::json!({
        "per_axis": [[-180.0, 180.0], [-180.0, 180.0], [0.0, 0.0],
                     [-180.0, 180.0], [-180.0, 180.0], [-180.0, 180.0]],
        "j2_j3": [-180.0, 180.0, 0.0, 0.0],
        "samples": 4
    });
    let dir = std::env::temp_dir().join("rgx-equiv-domain-out");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp");
    let narrowed = dir.join("model_with_domain.json");
    std::fs::write(
        &narrowed,
        serde_json::to_string_pretty(&model).expect("serialize"),
    )
    .expect("write model");

    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &narrowed.to_string_lossy(),
        "--json",
    ]);
    let _ = code;
    assert_eq!(json_bool(&text, "domain_defined"), Some(true), "{text}");
    assert_eq!(json_int(&text, "out_of_domain_rows"), Some(2), "{text}");
    // 分母只剩 6 行（8 − 2）—— 这是本条的**判据核心**：域外不许拉低 model_ok
    assert_eq!(json_int(&text, "model_known"), Some(6), "{text}");
    assert_eq!(json_int(&text, "model_ok"), Some(6), "{text}");
    assert_eq!(json_bool(&text, "model_gate_pass"), Some(true), "{text}");
    // 人读输出里必须能看见"域外几行、为什么"
    let (_c2, txt) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &narrowed.to_string_lossy(),
    ]);
    assert!(txt.contains("域外 2 行"), "{txt}");
    assert!(txt.contains("域外样例"), "{txt}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reading_the_sample_wpr_in_the_wrong_order_breaks_the_self_check() {
    // 夹具的 `xyzwpr_f2` 是标准 FANUC 序 `[X, Y, Z, W, P, R]`（旧字母叫它「[X,Y,Z,R,P,W]」，
    // 因为旧字母的 `r` 是绕 X）；按反序 `(R, P, W)` 读必然对不上。
    let (_code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--sample-wpr",
        "r-p-w",
        "--json",
    ]);
    let known = json_int(&text, "model_known").expect("model_known");
    let ori_ok = json_int(&text, "model_ori_ok").expect("model_ori_ok");
    assert_eq!(known, 8, "{text}");
    assert!(
        ori_ok < known,
        "读反 WPR 分量顺序时姿态自检必须不过门（否则说明夹具没在测这件事）：{text}"
    );
    assert_eq!(json_bool(&text, "model_gate_pass"), Some(false), "{text}");
}

#[test]
fn the_equivalence_class_metric_is_reported_next_to_the_strict_one() {
    // J4/J6 共轴 ⇒ 位姿只定下它们的和 ⇒ 「和一样、拆分不同」在严格口径下算不一致。
    // 两个口径都要报出来（严格口径 = 复原了控制器的关节向量吗；等价类 = 复原了位姿能定的那部分吗）。
    let (_code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--json",
    ]);
    assert!(text.contains("\"matched_equiv\""), "{text}");
    assert!(text.contains("\"joint_err_equiv_deg\""), "{text}");
    let matched = json_int(&text, "matched").expect("matched");
    let matched_equiv = json_int(&text, "matched_equiv").expect("matched_equiv");
    assert!(
        matched_equiv >= matched,
        "等价类口径不该比严格口径更差（严格 ⇒ 等价类）：{text}"
    );
}

#[test]
fn ik_accepts_the_equivalent_model_and_solves_the_pose() {
    // `rgx kin ik --equiv`：等效模型路径（真机口径：厂商 def 链在 M-900iB 上不可信，
    // 只有等效模型能给出真机位姿 ⇒ 诊断多解必须能直接用等效模型跑 IK）。
    let (code, text) = rgx(&[
        "kin",
        "ik",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--pose",
        "100,0,50,0,-90,0",
        "--json",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("\"model_kind\":\"equivalent\""), "{text}");
    assert!(text.contains("\"solutions\""), "{text}");
}

#[test]
fn ik_needs_a_model_source_and_rejects_two_of_them() {
    // 没有模型来源 ⇒ 退 2（别让人以为 IK 跑了）。
    let (code, text) = rgx(&["kin", "ik", "--pose", "100,0,50,0,-90,0", "--json"]);
    assert_eq!(code, 2, "{text}");
    // 模型位置参数与 --equiv 同时给 ⇒ 退 2（等效模型给 TCP、def 链给法兰，混用无意义）。
    let (code, text) = rgx(&[
        "kin",
        "ik",
        "SYNTH",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--pose",
        "100,0,50,0,-90,0",
        "--json",
    ]);
    assert_eq!(code, 2, "{text}");
}

#[test]
fn the_machine_ambiguity_is_reported_next_to_the_strict_rate() {
    // J4/J6 共轴 ⇒ 位姿只定两轴的和 ⇒ 「严格关节值」在这一行是约定、不是事实。
    // ⇒ 每行要报「支里有多少候选与选中解位姿不可分辨但关节向量不同」
    // （`ambiguous_splits`），汇总报 `ambiguous_rows` / `strict_identifiable_rows`。
    let (_code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--json",
    ]);
    assert!(text.contains("\"ambiguous_splits\""), "{text}");
    assert!(text.contains("\"ambiguous_rows\""), "{text}");
    assert!(text.contains("\"strict_identifiable_rows\""), "{text}");
    let samples = json_int(&text, "samples").expect("samples");
    let ambiguous = json_int(&text, "ambiguous_rows").expect("ambiguous_rows");
    assert!(ambiguous <= samples, "歧义行数不能超过样本数：{text}");
    let identifiable =
        json_int(&text, "strict_identifiable_rows").expect("strict_identifiable_rows");
    let found = json_int(&text, "found_in_branch").expect("found_in_branch");
    assert_eq!(
        identifiable + ambiguous,
        found,
        "可判行 + 歧义行应等于「支里找到解」的行数：{text}"
    );
}

#[test]
fn model_only_reports_the_fk_precision_without_running_the_ik() {
    // 批量对拍（1000+ 点）只关心 FK 精度 ⇒ `--model-only` 跳过 IK（快两个数量级）。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("equiv_synth.jsonl"),
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--model-only",
        "--json",
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(json_bool(&text, "model_only"), Some(true), "{text}");
    let known = json_int(&text, "model_known").expect("model_known");
    let ok = json_int(&text, "model_ok").expect("model_ok");
    let ori_ok = json_int(&text, "model_ori_ok").expect("model_ori_ok");
    assert_eq!(known, 8, "{text}");
    assert_eq!(ok, known, "模型自检必须逐行过门：{text}");
    assert_eq!(ori_ok, known, "姿态自检也必须逐行过门：{text}");
    // 没跑 IK ⇒ 一致率类的字段是空的
    assert_eq!(json_int(&text, "matched").expect("matched"), 0, "{text}");
}
