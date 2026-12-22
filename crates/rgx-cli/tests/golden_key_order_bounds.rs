//! `rgx kin augment` factory 输出的**键序契约**（issue #256）。
//!
//! 背景：workspace 构建会经 `rgx-viz`（默认 feature `replay`）→ `rerun` →
//! `serde_json/preserve_order` 传递启用该 feature，把 `serde_json::Map` 从
//! `BTreeMap`（字典序）换成 `IndexMap`（插入序）⇒ 同一份代码在
//! `cargo build -p rgx-cli` 与 `cargo build --workspace` 两种构建范围下吐出
//! **字节序不同**的 JSON，golden 快照（字典序）对不上。
//!
//! 本测试直接扫**原始字节**里的对象键序（不看 serde_json 的 Map 实现），
//! 因此判据与 feature 统一无关：
//! - `cargo test --workspace`（preserve_order 开启）⇒ 修复前红、修复后绿；
//! - `cargo test -p rgx-cli`（preserve_order 关闭）⇒ 恒绿（该配置本就是字典序）。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_key_order_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

/// 扫原始 JSON 文本，返回**每个对象**的键序列（文档出现顺序）。
///
/// 自己扫字节而不是走 `serde_json::Value`：后者在 `preserve_order` 关闭时用
/// `BTreeMap` 存键（顺序被抹平），在开启时用 `IndexMap`（保留文档顺序）⇒ 只有
/// 直接看原始字节才能测到「文件里真实的键序」，与 feature 统一无关。
///
/// 返回顺序：最外层对象在前（内层对象依次在后）⇒ `orders[0]` 是顶层对象。
fn object_key_orders(text: &str) -> Vec<Vec<String>> {
    let b = text.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut orders: Vec<Vec<String>> = Vec::new();
    while i < b.len() {
        match b[i] {
            b'{' => {
                stack.push(Vec::new());
                i += 1;
            }
            b'}' => {
                if let Some(keys) = stack.pop() {
                    orders.push(keys);
                }
                i += 1;
            }
            b'"' => {
                let start = i + 1;
                let mut j = start;
                let mut escaped = false;
                while j < b.len() {
                    if escaped {
                        escaped = false;
                    } else if b[j] == b'\\' {
                        escaped = true;
                    } else if b[j] == b'"' {
                        break;
                    }
                    j += 1;
                }
                let raw = &text[start..j.min(text.len())];
                // 键 = 字符串后紧跟 `:`（值后面不会有 `:`）。
                let mut k = j + 1;
                while k < b.len() && (b[k] as char).is_whitespace() {
                    k += 1;
                }
                if k < b.len()
                    && b[k] == b':'
                    && let Some(cur) = stack.last_mut()
                {
                    cur.push(raw.to_string());
                }
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    // 收集时是「内层先关」，反转 ⇒ 最外层对象在前。
    orders.reverse();
    orders
}

fn assert_keys_sorted(orders: &[Vec<String>], what: &str) {
    for keys in orders {
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(
            keys, &sorted,
            "{what}: 对象键必须是字典序（升序），实际 {keys:?}"
        );
    }
}

#[test]
fn factory_output_key_order_is_canonical_and_feature_independent() {
    let dir = tmp_dir("factory");
    let factory = dir.join("factory");
    let (code, stdout, stderr) = rgx(&[
        "kin",
        "augment",
        "--samples",
        &fixture("mimic_samples_synth.jsonl"),
        "--model",
        &fixture("synth6-3d.def"),
        "--transforms",
        &fixture("mimic_transforms_synth.json"),
        "--limits-file",
        &fixture("limits_synth6.json"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--out",
        &dir.join("out.jsonl").to_string_lossy(),
        "--factory-out",
        &factory.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");

    // variants.jsonl：每行每个对象的键都必须是字典序。
    let variants = std::fs::read_to_string(factory.join("variants.jsonl")).expect("variants");
    let mut variant_lines = 0usize;
    for line in variants.lines().filter(|l| !l.trim().is_empty()) {
        variant_lines += 1;
        let orders = object_key_orders(line);
        assert!(!orders.is_empty(), "row must contain objects: {line}");
        assert_keys_sorted(&orders, "variants.jsonl");
    }
    assert_eq!(variant_lines, 15, "12 accepted + 3 rejected");

    // 顶层键集合固定（契约的一部分，防止「排序对了但字段变了」）。
    let first = variants.lines().next().expect("first variant row");
    let first_orders = object_key_orders(first);
    let top: Vec<&str> = first_orders
        .first()
        .map(|k| k.iter().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(
        top,
        vec![
            "lineage",
            "program",
            "robot_model",
            "samples",
            "schema_version",
            "variant_id"
        ],
        "variants 顶层键集合/顺序固定"
    );

    // filter_report.jsonl：同理。
    let filter = std::fs::read_to_string(factory.join("filter_report.jsonl")).expect("filter");
    let mut filter_lines = 0usize;
    for line in filter.lines().filter(|l| !l.trim().is_empty()) {
        filter_lines += 1;
        let orders = object_key_orders(line);
        assert!(!orders.is_empty(), "row must contain objects: {line}");
        assert_keys_sorted(&orders, "filter_report.jsonl");
    }
    assert_eq!(filter_lines, 3, "3 条可达拒绝");

    let first = filter.lines().next().expect("first filter row");
    let first_orders = object_key_orders(first);
    let top: Vec<&str> = first_orders
        .first()
        .map(|k| k.iter().map(String::as_str).collect())
        .unwrap_or_default();
    assert_eq!(
        top,
        vec![
            "criterion",
            "detail",
            "frame_index",
            "schema_version",
            "variant_id",
            "verdict"
        ],
        "filter_report 顶层键集合/顺序固定"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
