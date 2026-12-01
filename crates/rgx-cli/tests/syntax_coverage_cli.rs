//! `rgx fmt syntax-coverage` 的 CLI 级判据（ADR-004 条款③，T-04 前半）。
//!
//! 四条硬性质：
//! 1. 尺子装载且条目数/词根数符合预期（45 条 motion-option / 39 词根）；
//! 2. 分子 ≤ 分母，且 recognized 里每个名字都在尺子词根里（不许幻影胜出）；
//! 3. 冒烟：退出 0、输出 `X/Y` 形状、**永远带分母**；
//! 4. 非门禁：0%（空尺子）也退出 0。

use std::path::{Path, PathBuf};
use std::process::Command;

fn rgx(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    (out.status.code().unwrap_or(-1), text)
}

/// 从 `--json` 输出里取一个整数字段（不给测试引 serde_json 依赖）。
/// 容忍 pretty-print 的 `"key": 12` 空格（紧凑形态 `"key":12` 也吃）。
fn json_int(text: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    rest[..end].parse::<i64>().ok()
}

/// 取 JSON 里 `"key": [ "A", "B" ]` 的字符串数组（扁平、无嵌套）。
fn json_str_array(text: &str, key: &str) -> Option<Vec<String>> {
    let needle = format!("\"{key}\":");
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start();
    let rest = rest.strip_prefix('[')?;
    let end = rest.find(']')?;
    Some(
        rest[..end]
            .split(',')
            .map(|s| s.trim().trim_matches('"').to_string())
            .filter(|s| !s.is_empty())
            .collect(),
    )
}

fn write_ruler(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-syntax-coverage-{name}"));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("ruler.json");
    std::fs::write(&path, body).expect("write ruler");
    path
}

#[test]
fn ruler_loads_with_expected_shape_and_x_over_y_output() {
    let (code, text) = rgx(&["fmt", "syntax-coverage", "--json"]);
    assert_eq!(code, 0, "progress metric must exit 0: {text}");

    // 分母 = 词根并集；尺子来自 RUKUS 45 条已验证 motion-option。
    let entries = json_int(&text, "entry_count").expect("entry_count");
    assert_eq!(
        entries, 45,
        "ruler must carry the 45 verified motion-option rows"
    );
    let denom = json_int(&text, "denominator").expect("denominator");
    assert_eq!(denom, 39, "word-root union of the 45 rows is 39");
    let num = json_int(&text, "numerator").expect("numerator");
    assert!(
        num >= 0 && num <= denom,
        "numerator {num} must sit in [0, {denom}]"
    );

    // 人类形态：必须印 `X/Y` 且带分母（T-08：裸计数会编出工具打架幻觉）。
    let (code_h, human) = rgx(&["fmt", "syntax-coverage"]);
    assert_eq!(code_h, 0, "{human}");
    assert!(
        human.contains(&format!("coverage: {num}/{denom}")),
        "human output must print numerator/denominator: {human}"
    );
    assert!(
        human.contains("NOT a gate"),
        "help text must say this is not a gate: {human}"
    );
}

#[test]
fn recognized_names_all_come_from_the_ruler() {
    let (code, text) = rgx(&["fmt", "syntax-coverage", "--json"]);
    assert_eq!(code, 0, "{text}");
    let denom = json_int(&text, "denominator").expect("denominator");
    let num = json_int(&text, "numerator").expect("numerator");
    assert!(num <= denom, "{num} <= {denom}");

    let keywords = json_str_array(&text, "keywords").expect("ruler keyword list");
    assert_eq!(
        keywords.len() as i64,
        denom,
        "keywords list is the denominator"
    );
    let recognized = json_str_array(&text, "recognized").expect("recognized list");
    let missing = json_str_array(&text, "missing").expect("missing list");
    assert_eq!(
        recognized.len() as i64,
        num,
        "recognized list length must equal numerator"
    );
    assert_eq!(
        missing.len() as i64,
        denom - num,
        "missing list length must equal denominator - numerator"
    );

    // 不许幻影胜出：recognized 的每个名字都要在尺子词根并集里。
    for name in &recognized {
        assert!(
            keywords.contains(name),
            "recognized '{name}' must be a ruler keyword (no phantom wins)"
        );
    }
    for name in &missing {
        assert!(
            keywords.contains(name),
            "missing '{name}' must be a ruler keyword"
        );
        assert!(
            !recognized.contains(name),
            "name '{name}' cannot be both recognized and missing"
        );
    }
    // registry 必须与 recognized 对齐（recognized = ruler ∩ registry）
    let registry = json_str_array(&text, "handled_registry").expect("handled_registry");
    for name in &recognized {
        assert!(
            registry.contains(name),
            "recognized '{name}' must come from HANDLED_MOTION_OPTIONS"
        );
    }
}

#[test]
fn empty_ruler_is_zero_of_zero_and_still_exit_zero() {
    // 非门禁属性：0%（甚至 0/0）也不许用退出码判红。
    let path = write_ruler(
        "empty",
        r#"{"schema_version":"rgx-fmt/motion-option-ruler/v0.1","source":{},"keywords":[],"entries":[]}"#,
    );
    let p = path.to_string_lossy().replace('\\', "/");
    let (code, text) = rgx(&["fmt", "syntax-coverage", "--json", "--source", &p]);
    assert_eq!(code, 0, "0/0 must still exit 0: {text}");
    assert_eq!(json_int(&text, "numerator"), Some(0), "{text}");
    assert_eq!(json_int(&text, "denominator"), Some(0), "{text}");
}

#[test]
fn zero_coverage_entries_still_exit_zero() {
    // 有尺子条目但零覆盖：仍必须退出 0（这才是「不是门禁」的实测判据）。
    let path = write_ruler(
        "zero",
        r#"{"schema_version":"rgx-fmt/motion-option-ruler/v0.1","source":{},"keywords":["ZZZ_NOPE"],"entries":[{"id":"ZZZ_NOPE","keyword":"ZZZ_NOPE","roots":["ZZZ_NOPE"],"verdict":"confirmed"}]}"#,
    );
    let p = path.to_string_lossy().replace('\\', "/");
    let (code, text) = rgx(&["fmt", "syntax-coverage", "--source", &p]);
    assert_eq!(code, 0, "0/1 must still exit 0: {text}");
    assert!(text.contains("coverage: 0/1"), "{text}");
    assert!(
        text.contains("ZZZ_NOPE"),
        "missing list must name the gap: {text}"
    );
}

#[test]
fn embedded_ruler_path_exists_in_repo() {
    // 尺子文件本体在仓库里（CLI 内嵌同一份），路径可核对。
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rgx-fmt/src/motion-option-ruler.json");
    assert!(p.is_file(), "ruler must exist at {}", p.display());
    let text = std::fs::read_to_string(&p).expect("read ruler");
    assert!(text.contains("Rukus-Team/RUKUS-Robotic-Extensions"));
    assert!(text.contains("\"license\": \"MIT\""));
}
