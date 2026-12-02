//! `rgx kin selrate`（IK 选解一致率，G3.1 的分母）的 CLI 级判据。
//!
//! 判据分三层：**命令契约**（字段/退出码/失败行的原因）、**一个必然命中的正例**
//! （零位姿态：解与教点重合）、**一个必然失败的负例**（请求一个不存在的支 ⇒ found=false）。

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

fn json_f64(text: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\":");
    let i = text.find(&needle)? + needle.len();
    let rest = &text[i..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == '+'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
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
fn reports_the_contract_and_a_known_good_row() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    // 退出码跟随 --min-rate（默认 1.0）：合成夹具的一致率不是 1 ⇒ 失败退出
    assert_eq!(code, 1, "一致率未达 1.0 时必须非零退出：\n{text}");
    let samples = json_int(&text, "samples").expect("samples");
    assert!(samples > 0, "{text}");
    let found = json_int(&text, "found_in_branch").expect("found_in_branch");
    let matched = json_int(&text, "matched").expect("matched");
    assert!(matched <= found && found <= samples, "计数关系不对：{text}");
    assert_eq!(json_bool(&text, "pass"), Some(false));
    // 未校准的东西必须自带标记
    assert_eq!(json_bool(&text, "convention_synthetic"), Some(true));

    // 零位姿态：IK 解与教点重合 ⇒ 命中且关节差为 0
    assert!(
        text.contains("\"id\":\"SY01\""),
        "逐条记录里要有样本 id：\n{text}"
    );
}

#[test]
fn a_branch_that_does_not_exist_is_reported_as_a_miss_with_a_reason() {
    // 故意请求一个在解集里不存在的支（F U T 出现在合成约定下不存在）
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--convention",
        &fx("selrate_convention.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("\"found\":false"), "{text}");
    assert!(
        text.contains("该支里没有解"),
        "未命中必须给出原因与解出的支：\n{text}"
    );
}

#[test]
fn min_rate_zero_passes_even_when_nothing_matched() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--min-rate",
        "0",
        "--json",
    ]);
    assert_eq!(code, 0, "--min-rate 0 时不该失败：\n{text}");
    assert_eq!(json_bool(&text, "pass"), Some(true));
}

#[test]
fn missing_arguments_are_usage_errors() {
    let (code, text) = rgx(&["kin", "selrate", "--samples", &fx("selrate_synth.jsonl")]);
    assert_eq!(code, 2, "缺 --model 必须是用法错：\n{text}");
    let (code2, text2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        "no/such/file.jsonl",
        "--model",
        &fx("synth6-3d.def"),
    ]);
    assert_eq!(code2, 2, "{text2}");
    assert!(text2.contains("cannot read"), "{text2}");
}

#[test]
fn near_tied_solutions_pick_the_neutral_posture() {
    // 约定文件（阈值不可达 ⇒ 全部落在同一支）下，多解里应当挑**离零位更近**的那个：
    // 残差在容差内视为同分，零位是中立姿态，控制器教的解通常离它更近。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--convention",
        &fx("selrate_convention.json"),
        "--json",
    ]);
    assert_eq!(
        code, 1,
        "一致率未达 1.0 时必须非零退出：
{text}"
    );
    let matched = json_int(&text, "matched").expect("matched");
    let found = json_int(&text, "found_in_branch").expect("found_in_branch");
    assert!(
        matched >= 3,
        "同支多解应挑中立姿态 ⇒ 至少 3 条精确命中：
{text}"
    );
    assert!(matched <= found, "{text}");
    assert!(
        text.contains("\"joint_err_deg\":0.0"),
        "命中的样本关节差应为 0：
{text}"
    );
}

#[test]
fn an_unidentified_letter_does_not_take_part_in_branch_matching() {
    // 真机基线分（51 姿 × partial 约定）里，约 24/51 行死于「T/B 占位规则把解标成 B，
    // 而请求支是 T」。未辨识的字母必须**不参与比较**（约定文件里写 null），而不是用一个
    // 占位规则去误伤。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--convention",
        &fx("selrate_convention_partial.json"),
        "--json",
    ]);
    assert_eq!(
        code, 1,
        "一致率未达 1.0 时必须非零退出：
{text}"
    );
    let found = json_int(&text, "found_in_branch").expect("found_in_branch");
    assert!(
        found > 0,
        "T/B 未知不应让所有样本都失配：
{text}"
    );
    assert!(
        text.contains("T/B ← 未辨识"),
        "未辨识的字母要写出来：
{text}"
    );
}

#[test]
fn the_model_self_check_separates_model_errors_from_selection_errors() {
    // 合成夹具的教点位姿就是合成臂的 FK 真值 ⇒ 模型自检必须全过门。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    let samples = json_int(&text, "samples").expect("samples");
    let model_known = json_int(&text, "model_known").expect("model_known");
    let model_ok = json_int(&text, "model_ok").expect("model_ok");
    assert_eq!(model_known, samples, "每条样本都要能自检：\n{text}");
    assert_eq!(model_ok, samples, "合成夹具的模型必须自检全绿：\n{text}");
    assert_eq!(json_bool(&text, "model_gate_pass"), Some(true));
    // 逐条也要带模型误差、分诊与择一质量
    assert!(text.contains("\"model_pos_err_mm\""), "{text}");
    assert!(text.contains("\"diagnosis\""), "{text}");
    assert!(text.contains("\"oracle_joint_err_deg\""), "{text}");
    assert!(text.contains("\"tiebreak_gain_deg\""), "{text}");
}

#[test]
fn a_model_that_cannot_reproduce_the_pose_is_reported_as_a_model_failure() {
    // 夹具把教点位姿挪了 100mm：FK 复现不了 ⇒ 这一行必须判成「模型错」，
    // 绝不能算到「支内多解择一」头上（真机 51 姿基线分就误归因过一次）。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_model_broken.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    assert_eq!(json_bool(&text, "model_gate_pass"), Some(false), "{text}");
    let model_ok = json_int(&text, "model_ok").expect("model_ok");
    assert_eq!(model_ok, 0, "挪了 100mm 的那行不该算模型自检通过：\n{text}");
    assert!(
        text.contains("\"diagnosis\":\"model\""),
        "病因必须是模型：\n{text}"
    );
}

#[test]
fn the_tie_break_rule_is_selectable_and_validated() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tie-break",
        "min-abs",
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("\"tie_break\":\"min-abs\""), "{text}");
    // 择一质量指标必须存在（无阈值）
    assert!(text.contains("\"tiebreak_gain_mean_deg\""), "{text}");
    assert!(text.contains("\"oracle_joint_err_median_deg\""), "{text}");

    let (code2, text2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tie-break",
        "no-such-rule",
    ]);
    assert_eq!(code2, 2, "未知的择一规则必须是用法错：\n{text2}");
    assert!(text2.contains("--tie-break"), "{text2}");

    // `wrist-single`（腕部集中）也可选，但**实测有害**（会破坏等价类口径）⇒
    // 只保留它是为了让那次实验可复现，不是推荐用法。
    let (_code3, text3) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tie-break",
        "wrist-single",
        "--json",
    ]);
    assert!(text3.contains("\"tie_break\":\"wrist-single\""), "{text3}");
}

#[test]
fn a_tool_transform_makes_the_model_self_check_pass() {
    // 夹具里的 xyzwpr_f2 是**工具点**（法兰 + 10mm 偏置）：
    // 不给 --tool ⇒ 模型自检不过（模型错）；给了 ⇒ 逐位对上（模型对）。
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_tool.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    let model_ok = json_int(&text, "model_ok").expect("model_ok");
    assert_eq!(model_ok, 0, "不给工具偏置时模型对不上：\n{text}");
    assert!(text.contains("\"diagnosis\":\"model\""), "{text}");

    let (code2, text2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_tool.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tool",
        &fx("selrate_tool_offset.json"),
        "--json",
    ]);
    assert_eq!(code2, 1, "{text2}");
    let model_ok2 = json_int(&text2, "model_ok").expect("model_ok");
    assert_eq!(model_ok2, 2, "给了工具偏置后模型必须自检通过：\n{text2}");
    assert_eq!(json_bool(&text2, "model_gate_pass"), Some(true), "{text2}");
    assert!(text2.contains("\"tool\":"), "工具偏置要写进输出：\n{text2}");
}

#[test]
fn a_broken_tool_transform_is_a_usage_error() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_tool.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--tool",
        "no/such/tool.json",
    ]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("cannot read"), "{text}");
}

/// `--require-arrived`：**没到位的行不进判据分母**。
///
/// 为什么要有它（2026-11-30 新增）：采集端会留下 `arrived=false` 的行
/// （姿态没到 ⇒ 记录的是**起点**位姿）⇒ 不过滤的话，FK 在起点位姿上当然对得上
/// ⇒ **白送过门** ⇒ 门禁分母被灌水 ⇒ 门禁名不副实。
#[test]
fn only_arrived_rows_count_towards_the_gate() {
    let base = std::fs::read_to_string(fixture("selrate_synth.jsonl")).expect("fixture");
    // 造一个「多一行没到位」的样本集
    let mut dir = std::env::temp_dir();
    dir.push(format!("rgx-selrate-arrived-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("samples.jsonl");
    let mut text = base.clone();
    text.push_str(
        "{\"id\": \"SYNF\", \"j_deg\": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0], \
         \"xyzwpr_f2\": [600.0, 150.0, 500.0, 0.0, -0.0, 0.0], \
         \"cfg\": \"N D B, 0, 0, 0\", \"arrived\": false}\n",
    );
    std::fs::write(&path, &text).expect("write");

    // 不带开关 ⇒ 没到位的行**照算**（旧口径：分母 6）
    let (code, out) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &path.to_string_lossy(),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(json_int(&out, "samples"), Some(6), "{out}");
    assert_eq!(json_int(&out, "arrived_skipped"), Some(1), "{out}");

    // 带开关 ⇒ 分母只剩**真正采到的** 5 行
    let (code2, out2) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &path.to_string_lossy(),
        "--model",
        &fx("synth6-3d.def"),
        "--require-arrived",
        "--json",
    ]);
    assert_eq!(code2, 1, "{out2}");
    assert_eq!(json_int(&out2, "samples"), Some(5), "{out2}");
    assert_eq!(json_int(&out2, "arrived_skipped"), Some(1), "{out2}");
    assert_eq!(json_bool(&out2, "require_arrived"), Some(true), "{out2}");
    assert!(
        !out2.contains("\"id\":\"SYNF\""),
        "没到位的行不许出现在逐条记录里：\n{out2}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 门禁口径 = **等价类**（owner 2026-11-28 拍板）：`pass` / 退出码跟等价类走，
/// 严格口径照旧报出来（`rate` / `pass_strict`），不许藏。
///
/// 为什么钉这条（2026-11-30）：M-900iB/280L 上等价类已 76/76 = 100%（门 ≥95%），
/// 而 `pass` 当时判的是严格口径（76.3%）⇒ 报 false。门禁两处口径打架
/// （`scripts/selection_report.py` 按等价类、CLI 按严格）⇒ CLI 必须与门禁一致。
#[test]
fn the_gate_follows_the_equiv_class_rate_but_still_reports_the_strict_one() {
    let (code, text) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &fx("selrate_synth.jsonl"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 1, "{text}");
    // 两个口径都要出现在输出里（缺一不可：门禁按等价类，但严格口径是证据）
    assert!(text.contains("\"rate_equiv\":"), "缺等价类一致率：\n{text}");
    assert!(
        text.contains("\"pass_strict\":"),
        "缺严格口径判定：\n{text}"
    );
    assert!(text.contains("\"rate\":"), "缺严格口径一致率：\n{text}");
    // 合成夹具无歧义行 ⇒ 两个口径相同、结论相同
    assert_eq!(json_int(&text, "ambiguous_rows"), Some(0), "{text}");
    assert_eq!(
        json_bool(&text, "pass"),
        json_bool(&text, "pass_strict"),
        "无歧义行时两个口径必须一致：\n{text}"
    );
}

/// T-11 第 1 件：产物必须**自证**「尾巴是模型还是采样侧不同刻」——
/// 报 `arrival_gap_rows` **并带分母**（`target_labelled_rows`）。
///
/// 为什么钉这条：330L 的 `0.014177mm` 归因当初只能手算（p99 0.0007 vs max 0.0142，
/// 差 20 倍，看不出是谁撑的），手算结论既没法复核也不能在 G13X/280L 上重跑。
#[test]
fn the_report_states_arrival_gap_with_a_denominator() {
    let base = std::fs::read_to_string(fixture("selrate_synth.jsonl")).expect("fixture");
    let first = base.lines().next().expect("a row");
    let v: serde_json::Value = serde_json::from_str(first).expect("json");
    let j: Vec<f64> = v["j_deg"]
        .as_array()
        .expect("j_deg")
        .iter()
        .map(|x| x.as_f64().unwrap_or(0.0))
        .collect();

    let mut dir = std::env::temp_dir();
    dir.push(format!("rgx-selrate-gap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("samples.jsonl");
    let mut text = String::new();
    for k in 0..2 {
        let mut r = v.clone();
        let mut t = j.clone();
        if k == 1 {
            // 第二行故意错位 1e-3°（330L 曲柄 1050mm ⇒ 约 0.018mm 的位置差）
            t[0] += 1e-3;
        }
        r["id"] = serde_json::json!(format!("AG{k}"));
        r["arrived"] = serde_json::json!(true);
        r["j_deg"] = serde_json::json!(j);
        r["target_j_deg"] = serde_json::json!(t);
        text.push_str(&r.to_string());
        text.push('\n');
    }
    std::fs::write(&path, &text).expect("write");

    let (code, out) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &path.to_string_lossy(),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert!(code == 0 || code == 1, "{out}");
    assert_eq!(
        json_int(&out, "target_labelled_rows"),
        Some(2),
        "分母 = 标签取自 target_j_deg 的行数：
{out}"
    );
    assert_eq!(
        json_int(&out, "arrival_gap_rows"),
        Some(1),
        "只有错位那一行超阈：
{out}"
    );
    let max = json_f64(&out, "arrival_gap_max_deg").expect("arrival_gap_max_deg");
    assert!(
        (max - 1e-3).abs() < 1e-9,
        "max Δj 应等于注入的 1e-3°，实际 {max}"
    );

    // 文本口径也要说（不许只在 --json 里有）
    let (_, text_out) = rgx(&[
        "kin",
        "selrate",
        "--samples",
        &path.to_string_lossy(),
        "--model",
        &fx("synth6-3d.def"),
    ]);
    assert!(
        text_out.contains("标签同刻性") && text_out.contains("1 / 2"),
        "文本报告要带分母写清 1 / 2：
{text_out}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
