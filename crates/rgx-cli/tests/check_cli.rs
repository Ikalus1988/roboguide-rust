//! `rgx check` 的 CLI 级判据（一条命令 → 一页结论）。
//!
//! 覆盖四种结论：PASS / FAIL / INCOMPLETE / 用法错；另加一条「与 `rgx plan`
//! 同口径」的对拍（同一程序两条命令不许跑出两个碰撞结论）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

/// 夹具路径（测试的工作目录是 crate 目录，路径必须绝对）。
///
/// ⚠ 仓内夹具的**行尾随检出状态变**（早于 `.gitattributes` 的老检出是 CRLF；
/// `core.autocrlf=true` 下 git 不会重画）。所以本文件只断言**结论/计数**，
/// 不断言行尾——实测同一份 `program_synth.ls` 在 LF 与 CRLF 两种形态下
/// `verdict` / `exit_code` / `reach.ok` / `tool_collision.violation_count` 全同。
/// 需要确控行尾的用例请自己往临时目录写字节（见 `compat_cli.rs`）。
fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

/// 跑一次 `--json` 并**按字段解析**后返回（不比字节：键序不保证稳定）。
fn rgx_json(args: &[&str]) -> (i32, serde_json::Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    match serde_json::from_str(&stdout) {
        Ok(v) => (code, v),
        Err(e) => panic!(
            "--json 必须输出单个 JSON 文档：{e}\nstdout={stdout}\nstderr={}",
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}

/// 从 `sections` 数组里按 `key` 取一段（缺段直接失败，不静默当空）。
fn section<'a>(v: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    let arr = v["sections"]
        .as_array()
        .unwrap_or_else(|| panic!("sections 必须是数组：{v}"));
    arr.iter()
        .find(|s| s["key"] == key)
        .unwrap_or_else(|| panic!("sections 里缺 {key}：{v}"))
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

/// 从 `--json` 输出里取一个整数字段（够用即可，不引 serde_json 依赖）。
fn json_int(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

/// 从 `--json` 输出里取一个字符串字段。
fn json_str(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = text.find(&needle)? + needle.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[test]
fn missing_optional_inputs_are_incomplete_not_pass() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入时必须 INCOMPLETE，不能报 PASS：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("INCOMPLETE"));
    assert!(text.contains("\"status\":\"SKIPPED\""), "{text}");
    assert!(
        text.contains("\"skipped_sections\":[\"本体碰撞\",\"刀尖碰撞\"]"),
        "两项没跑的检查必须列出来：\n{text}"
    );
    // 人读结论必须自己说明「没查 ≠ 没事」
    let (_, human) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
    ]);
    assert!(human.contains("没查"), "{human}");
}

#[test]
fn tool_collision_failure_is_reported_and_exit_code_is_1() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "近箱必须 FAIL：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("FAIL"));
    let violations = json_int(&text, "violation_count").expect("violation_count 字段");
    assert!(violations > 0, "近箱应有碰撞：\n{text}");
}

#[test]
fn self_collision_failure_is_reported() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_hit.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "命中 rig 必须 FAIL：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("FAIL"));
    assert!(text.contains("\"hits\":[{"), "应有本体干涉对：\n{text}");
}

#[test]
fn all_checks_run_and_pass() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--robot-mesh",
        &fx("rig_synth_clear.json"),
        "--obstacle",
        &fx("obstacle_box_far_synth.json"),
        "--json",
    ]);
    assert_eq!(code, 0, "干净夹具必须 PASS：\n{text}");
    assert_eq!(json_str(&text, "verdict").as_deref(), Some("PASS"));
    assert_eq!(json_int(&text, "exit_code"), Some(0));
    // 未校准的东西必须自带标记
    assert!(text.contains("\"calibrated\":false"), "{text}");
}

#[test]
fn unknown_flag_is_usage_error() {
    let (code, text) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--nope",
    ]);
    assert_eq!(code, 2, "未知参数必须是用法错：\n{text}");
    assert!(text.contains("unknown flag"), "{text}");
}

#[test]
fn tool_collision_count_matches_plan_same_criteria() {
    // 同一程序、同一个障碍物：`rgx plan` 与 `rgx check` 的碰撞数必须一致
    // （口径分叉 = 同一程序两个结论）。
    let (_, plan) = rgx(&[
        "plan",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    let (_, check) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    let plan_n = json_int(&plan, "violations").expect("plan violations");
    let check_n = json_int(&check, "violation_count").expect("check violation_count");
    assert_eq!(
        plan_n, check_n,
        "plan 与 check 的碰撞数不一致：\nplan={plan}\ncheck={check}"
    );
    assert!(plan_n > 0, "近箱应报碰撞");
}

/// 逐段可比的体检输出（验收口径 C1 的前置）：缺输入的段必须是 `SKIPPED` + 非空 `reason`，
/// 且段名要能对上既有口径——否则 RG 现场报告只能整体对，没法逐段对。
#[test]
fn json_sections_give_per_section_status_and_reason() {
    let (code, v) = rgx_json(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入必须 exit 3（INCOMPLETE）：\n{v}");

    // 段集合/顺序固定：段名沿用既有中文口径，`key` 沿用既有 JSON 键
    let keys: Vec<&str> = v["sections"]
        .as_array()
        .expect("sections 必须是数组")
        .iter()
        .map(|s| s["key"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(keys, ["reach", "self_collision", "tool_collision"], "{v}");
    let names: Vec<&str> = v["sections"]
        .as_array()
        .expect("sections 必须是数组")
        .iter()
        .map(|s| s["name"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(names, ["可达性", "本体碰撞", "刀尖碰撞"], "{v}");

    // 缺 mesh/障碍物 ⇒ 这两段只能是 SKIPPED，且 reason 必须说清缺什么（不许空、不许写 PASS）
    for (key, needle) in [
        ("self_collision", "robot-mesh"),
        ("tool_collision", "obstacle"),
    ] {
        let s = section(&v, key);
        assert_eq!(s["status"], "SKIPPED", "{key} 缺输入必须 SKIPPED：{v}");
        let reason = s["reason"].as_str().unwrap_or("");
        assert!(
            reason.contains(needle),
            "{key} 的 reason 必须点明缺什么（期望含 {needle}）：{reason}"
        );
    }

    // 真正跑过且通过的段：status=PASS、reason 留空（正常通过不必解释）
    let reach = section(&v, "reach");
    assert_eq!(reach["status"], "PASS", "{v}");
    assert!(reach["reason"].is_null(), "通过段不该带原因：{v}");

    // 原有明细字段只换位置（进 `detail`），不许丢
    assert!(
        reach["detail"]["ok"].as_u64().is_some(),
        "reach.detail 必须保留 ok：{v}"
    );

    // 名字表与 sections 不许互相矛盾（同一判据只有一份实现）
    let skipped: Vec<&str> = v["skipped_sections"]
        .as_array()
        .expect("skipped_sections")
        .iter()
        .map(|n| n.as_str().unwrap_or(""))
        .collect();
    assert_eq!(skipped, ["本体碰撞", "刀尖碰撞"], "{v}");
}

/// 失败段同样要能逐段对：`status=FAIL` + `reason` 带量化原因，且**不许**被写成 skipped。
#[test]
fn json_sections_report_failure_with_reason() {
    let (code, v) = rgx_json(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--obstacle",
        &fx("obstacle_box_synth.json"),
        "--json",
    ]);
    assert_eq!(code, 1, "近箱必须 exit 1（FAIL）：\n{v}");

    let tool = section(&v, "tool_collision");
    assert_eq!(tool["status"], "FAIL", "{v}");
    let n = tool["detail"]["violation_count"]
        .as_u64()
        .expect("violation_count");
    let reason = tool["reason"].as_str().unwrap_or("");
    assert!(n > 0, "近箱应有碰撞：{v}");
    assert!(
        reason.contains("撞到障碍物") && reason.contains(&n.to_string()),
        "reason 必须带量化原因（碰撞数 {n}）：{reason}"
    );

    // 没给 mesh 的本体碰撞依然是 SKIPPED + 非空原因（没查 ≠ 查过了没事）
    let self_sec = section(&v, "self_collision");
    assert_eq!(self_sec["status"], "SKIPPED", "{v}");
    assert!(
        !self_sec["reason"].as_str().unwrap_or("").is_empty(),
        "SKIPPED 段不许留空原因：{v}"
    );

    let failed: Vec<&str> = v["failed_sections"]
        .as_array()
        .expect("failed_sections")
        .iter()
        .map(|n| n.as_str().unwrap_or(""))
        .collect();
    assert_eq!(failed, ["刀尖碰撞"], "{v}");
}

/// 夹具必须在库里（SOP §11.5：夹具不入库 = 门禁在别人机器上跑不起来）。
#[test]
fn fixtures_exist_in_repo() {
    for name in [
        "program_synth.ls",
        "synth6-3d.def",
        "obstacle_box_synth.json",
        "obstacle_box_far_synth.json",
        "rig_synth_hit.json",
        "rig_synth_clear.json",
    ] {
        let p = fixture(name);
        assert!(p.exists(), "夹具缺失：{}", p.display());
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// `context` 块：C1 对拍前先确认「两侧吃的是不是同一份上下文」。
// ─────────────────────────────────────────────────────────────────────────────

/// 一份能被 `--pr-table` 读进来的最小 PR 表（JSON 形态）。
const PR_TABLE_JSON: &str =
    r#"{"prs":[{"index":1,"group":1,"xyzwpr":[100.0,0.0,100.0,0.0,0.0,0.0]}]}"#;

fn temp_dir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("rgx-check-context").join(case);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

#[test]
fn context_pr_table_fingerprint_is_stable() {
    let dir = temp_dir("stable");
    let pr = dir.join("prs.json");
    std::fs::write(&pr, PR_TABLE_JSON).expect("write pr table");
    let pr_s = pr.to_string_lossy().replace('\\', "/");

    let args = [
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--pr-table",
        &pr_s,
        "--json",
    ];
    let (_, first) = rgx_json(&args);
    let (_, second) = rgx_json(&args);

    let fp = &first["context"]["pr_table"];
    assert_eq!(fp["path"], serde_json::json!(pr_s), "{first}");
    assert_eq!(
        fp["bytes"],
        serde_json::json!(PR_TABLE_JSON.len() as u64),
        "bytes 必须是原始字节数：{first}"
    );
    let hash = fp["fnv64"].as_str().expect("fnv64 必须是字符串");
    assert_eq!(hash.len(), 16, "FNV-1a 64 位应是 16 位十六进制：{hash}");
    assert!(hash.chars().all(|c| c.is_ascii_hexdigit()), "{hash}");

    // 同一文件两次：指纹必须一样（否则对拍时「同一份上下文」判不出来）
    assert_eq!(
        first["context"]["pr_table"], second["context"]["pr_table"],
        "同一份文件两次指纹必须相同"
    );
    // context 其余字段：模型/步长与顶层一致；没给的为 null；校准恒 false
    assert_eq!(first["context"]["model"], first["model"], "{first}");
    assert_eq!(
        first["context"]["dt_ms"],
        serde_json::json!(50.0),
        "{first}"
    );
    assert_eq!(
        first["context"]["frames"],
        serde_json::Value::Null,
        "没给 --frames 就是 null：{first}"
    );
    assert_eq!(
        first["context"]["limits_source"],
        serde_json::Value::Null,
        "没给 --limits-file 就是 null：{first}"
    );
    assert_eq!(first["context"]["calibrated"], serde_json::json!(false));
}

#[test]
fn context_fingerprint_changes_with_one_byte() {
    let dir = temp_dir("one_byte");
    let a = dir.join("prs_a.json");
    let b = dir.join("prs_b.json");
    std::fs::write(&a, PR_TABLE_JSON).expect("write a");
    // 只多一个换行：JSON 仍然合法（能解析），但字节与指纹必须变。
    std::fs::write(&b, format!("{PR_TABLE_JSON}\n")).expect("write b");

    let run = |path: &std::path::Path| {
        let p = path.to_string_lossy().replace('\\', "/");
        let (_, v) = rgx_json(&[
            "check",
            &fx("program_synth.ls"),
            "--model",
            &fx("synth6-3d.def"),
            "--pr-table",
            &p,
            "--json",
        ]);
        v["context"]["pr_table"].clone()
    };
    let fa = run(&a);
    let fb = run(&b);
    assert_ne!(
        fa["fnv64"], fb["fnv64"],
        "差一个字节指纹必须不同：{fa} vs {fb}"
    );
    assert_eq!(
        fb["bytes"].as_u64().unwrap(),
        fa["bytes"].as_u64().unwrap() + 1,
        "字节数要跟着变：{fa} vs {fb}"
    );
}

#[test]
fn context_is_null_without_input_files_and_text_shows_it() {
    let (code, v) = rgx_json(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
        "--json",
    ]);
    assert_eq!(code, 3, "缺输入仍应是 INCOMPLETE：\n{v}");
    assert_eq!(v["context"]["pr_table"], serde_json::Value::Null, "{v}");
    assert_eq!(v["context"]["frames"], serde_json::Value::Null, "{v}");
    assert_eq!(
        v["context"]["limits_source"],
        serde_json::Value::Null,
        "{v}"
    );
    assert_eq!(v["context"]["calibrated"], serde_json::json!(false), "{v}");

    // 人读输出要有「上下文」一行，没给的写「无」
    let (_, human) = rgx(&[
        "check",
        &fx("program_synth.ls"),
        "--model",
        &fx("synth6-3d.def"),
    ]);
    assert!(human.contains("上下文"), "文本输出要有上下文行：{human}");
    assert!(human.contains("PR表=无"), "{human}");
    assert!(human.contains("帧表=无"), "{human}");
}
