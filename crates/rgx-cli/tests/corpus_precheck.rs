//! v0.2.2 语料 5 项只读预检脚本 `scripts/corpus_precheck.py` 的正/负控测试。
//!
//! 正控：完整合成 corpus（5 项齐备）⇒ PASS exit0（两种传根方式：--corpus-dir / RGX_CORPUS_DIR）。
//! 负控（缺数据绝不假绿，全部必须非 0 且不得出现 PASS）：
//! - 根不存在/根为空 ⇒ SKIP exit3 且列出全部 5 项缺失；
//! - 根是文件（坏目录）⇒ FAIL exit1；
//! - 5 项任缺一项 ⇒ FAIL exit1 且点名缺项；
//! - 空文件/空目录/无 .ls/空 golden 报告 ⇒ FAIL exit1（EMPTY/BAD）；
//! - 坏 JSONL/非对象行/坏 baseline JSON 或缺 schema/files/路径类型不符 ⇒ FAIL exit1。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn script() -> PathBuf {
    repo_root().join("scripts/corpus_precheck.py")
}

fn python() -> String {
    if let Ok(p) = std::env::var("RGX_PYTHON")
        && !p.trim().is_empty()
    {
        return p;
    }
    for cand in ["python3", "python"] {
        if let Ok(o) = Command::new(cand).arg("--version").output()
            && o.status.success()
        {
            return cand.to_string();
        }
    }
    panic!("找不到 python3/python（设置 RGX_PYTHON 指定解释器）");
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "rgx_corpus_precheck_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|x| x.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("mkdir temp");
    d
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("mkdir parent");
    }
    std::fs::write(path, body).expect("write file");
}

fn base_corpus(tag: &str) -> PathBuf {
    let root = tmp_dir(tag).join("corpus");
    write(
        &root.join("tpcheck_corpus.jsonl"),
        "{\"tp_path\":\"a.tp\",\"decompiled_ls\":\"\"}\n",
    );
    write(
        &root.join("ls_pairs_rg_all.jsonl"),
        "{\"ls\":\"a.ls\",\"tp\":\"a.tp\"}\n",
    );
    write(
        &root.join("golden/report.json"),
        "{\"schema\":\"rgx-golden/v0.1\",\"program\":\"P\",\"samples\":[]}\n",
    );
    write(&root.join("compat_scan/A.LS"), "/PROG A\n");
    write(
        &root.join("compat_scan_baseline.json"),
        "{\n  \"schema\": \"rgx/compat-baseline/v0.1\",\n  \"scan_root\": \"compat_scan\",\n  \"generated_at\": \"2027-01-02\",\n  \"loadable\": 1,\n  \"not_loadable\": 0,\n  \"files\": {\"A.LS\": {\"loadable\": true, \"codes\": []}}\n}\n",
    );
    root
}

fn run_precheck(root: Option<&Path>, env_root: Option<&Path>) -> Output {
    run_precheck_with_env(root, env_root, &[])
}

fn run_precheck_with_env(
    root: Option<&Path>,
    env_root: Option<&Path>,
    extra: &[(&str, &Path)],
) -> Output {
    let mut cmd = Command::new(python());
    cmd.arg(script());
    if let Some(r) = root {
        cmd.arg("--corpus-dir").arg(r);
    }
    cmd.env_remove("RGX_CORPUS_DIR");
    cmd.env_remove("RGX_COMPAT_SCAN_DIR");
    cmd.env_remove("RGX_COMPAT_BASELINE");
    if let Some(r) = env_root {
        cmd.env("RGX_CORPUS_DIR", r);
    }
    for (k, v) in extra {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn corpus_precheck.py")
}

fn text(out: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn assert_fail(out: &Output, code: i32, needles: &[&str]) -> String {
    let all = text(out);
    assert_eq!(out.status.code(), Some(code), "output:\n{all}");
    assert!(!all.contains("PASS (corpus precheck)"), "{all}");
    for n in needles {
        assert!(all.contains(n), "期望包含 {n:?}，output:\n{all}");
    }
    all
}

const ALL_FIVE: [&str; 5] = [
    "tpcheck_corpus.jsonl",
    "ls_pairs_rg_all.jsonl",
    "golden/",
    "compat_scan/",
    "compat_scan_baseline.json",
];

#[test]
fn complete_synthetic_corpus_passes_by_arg_and_env() {
    let root = base_corpus("positive");
    let out = run_precheck(Some(&root), None);
    let all = text(&out);
    assert_eq!(out.status.code(), Some(0), "{all}");
    assert!(all.contains("PASS (corpus precheck)"), "{all}");
    assert!(all.contains("5/5"), "{all}");
    assert!(!all.contains("ok to ship"), "{all}");

    let out = run_precheck(None, Some(&root));
    let all = text(&out);
    assert_eq!(out.status.code(), Some(0), "{all}");
    assert!(all.contains("PASS (corpus precheck)"), "{all}");
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));
}

#[test]
fn missing_or_empty_root_or_bad_root_fails_closed_and_lists_items() {
    let base = tmp_dir("root_missing");
    let missing = base.join("does-not-exist");
    let out = run_precheck(Some(&missing), None);
    let all = assert_fail(&out, 3, &["SKIP (corpus precheck)"]);
    for item in ALL_FIVE {
        assert!(all.contains(item), "缺项未列出 {item}:\n{all}");
    }

    let empty = tmp_dir("root_empty");
    let out = run_precheck(Some(&empty), None);
    let all = assert_fail(&out, 3, &["SKIP (corpus precheck)"]);
    for item in ALL_FIVE {
        assert!(all.contains(item), "缺项未列出 {item}:\n{all}");
    }

    // 坏目录：语料根是普通文件 ⇒ FAIL（不是 SKIP，更不是 PASS）。
    let bad_root = base.join("not-a-dir");
    write(&bad_root, "x");
    let out = run_precheck(Some(&bad_root), None);
    let all = assert_fail(&out, 1, &["FAIL (corpus precheck)"]);
    for item in ALL_FIVE {
        assert!(all.contains(item), "缺项未列出 {item}:\n{all}");
    }

    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn each_missing_item_fails_and_is_named() {
    for (i, item) in ALL_FIVE.iter().enumerate() {
        let root = base_corpus(&format!("missing_{i}"));
        let target = root.join(item.trim_end_matches('/'));
        if target.is_dir() {
            std::fs::remove_dir_all(&target).expect("remove dir");
        } else {
            std::fs::remove_file(&target).expect("remove file");
        }
        let out = run_precheck(Some(&root), None);
        assert_fail(&out, 1, &["FAIL (corpus precheck)", item]);
        let _ = std::fs::remove_dir_all(root.parent().expect("parent"));
    }
}

#[test]
fn empty_files_and_empty_dirs_fail_closed() {
    // 空/空白 tpcheck jsonl
    let root = base_corpus("empty_tpcheck");
    write(&root.join("tpcheck_corpus.jsonl"), " \n\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["tpcheck_corpus.jsonl=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // 空 ls_pairs jsonl
    let root = base_corpus("empty_lspairs");
    write(&root.join("ls_pairs_rg_all.jsonl"), "");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["ls_pairs_rg_all.jsonl=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // 空 golden 目录
    let root = base_corpus("empty_golden_dir");
    let golden = root.join("golden");
    std::fs::remove_dir_all(&golden).expect("rm golden");
    std::fs::create_dir(&golden).expect("mkdir golden");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["golden/=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // golden 报告空文件
    let root = base_corpus("empty_golden_file");
    write(&root.join("golden/report.json"), "");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["golden/=BAD", "存在空报告"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // compat_scan 空目录（无 .ls）
    let root = base_corpus("empty_scan");
    std::fs::remove_dir_all(root.join("compat_scan")).expect("rm scan");
    std::fs::create_dir(root.join("compat_scan")).expect("mkdir scan");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan/=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // compat_scan 有文件但不是 .ls ⇒ 空扫描不得算就绪
    let root = base_corpus("scan_non_ls");
    std::fs::remove_dir_all(root.join("compat_scan")).expect("rm scan");
    write(&root.join("compat_scan/readme.txt"), "not an ls\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan/=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // baseline 空文件
    let root = base_corpus("empty_baseline");
    write(&root.join("compat_scan_baseline.json"), "\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan_baseline.json=EMPTY"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));
}

#[test]
fn compat_env_overrides_match_gate_core_semantics() {
    // 与 gate_core 一致：RGX_COMPAT_SCAN_DIR / RGX_COMPAT_BASELINE 可覆盖 compat 两项。
    let root = base_corpus("env_override");
    let parent = root.parent().expect("parent").to_path_buf();
    let scan_over = parent.join("scan_override");
    let base_over = parent.join("baseline_override.json");
    std::fs::rename(root.join("compat_scan"), &scan_over).expect("move scan dir");
    std::fs::rename(root.join("compat_scan_baseline.json"), &base_over).expect("move baseline");
    let overrides = [
        ("RGX_COMPAT_SCAN_DIR", scan_over.as_path()),
        ("RGX_COMPAT_BASELINE", base_over.as_path()),
    ];
    let out = run_precheck_with_env(Some(&root), None, &overrides);
    let all = text(&out);
    assert_eq!(out.status.code(), Some(0), "{all}");
    assert!(all.contains("PASS (corpus precheck)"), "{all}");

    // 覆盖到空 compat_scan ⇒ 仍须 FAIL，不因根内缺项/覆盖而假绿。
    let empty_scan = parent.join("empty_scan_override");
    std::fs::create_dir(&empty_scan).expect("mkdir empty scan");
    let bad_overrides = [
        ("RGX_COMPAT_SCAN_DIR", empty_scan.as_path()),
        ("RGX_COMPAT_BASELINE", base_over.as_path()),
    ];
    let out = run_precheck_with_env(Some(&root), None, &bad_overrides);
    assert_fail(&out, 1, &["compat_scan/=EMPTY"]);
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn malformed_or_incomplete_items_fail_closed() {
    let root = base_corpus("bad_jsonl");
    write(
        &root.join("tpcheck_corpus.jsonl"),
        "{\"tp_path\":\"a\"}\n{not json\n",
    );
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["FAIL (corpus precheck)", "不是合法 JSON"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    let root = base_corpus("non_object_line");
    write(&root.join("ls_pairs_rg_all.jsonl"), "[]\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["FAIL (corpus precheck)", "不是 JSON 对象"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    let root = base_corpus("bad_baseline_json");
    write(&root.join("compat_scan_baseline.json"), "{ bad json\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan_baseline.json=BAD", "不是合法 JSON"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    let root = base_corpus("bad_baseline_schema");
    write(
        &root.join("compat_scan_baseline.json"),
        "{\"schema\":\"wrong\",\"scan_root\":\"x\",\"files\":{\"A\":{}}}\n",
    );
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan_baseline.json=BAD", "schema"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    let root = base_corpus("incomplete_baseline");
    write(
        &root.join("compat_scan_baseline.json"),
        "{\"schema\":\"rgx/compat-baseline/v0.1\",\"scan_root\":\"x\",\"files\":{}}\n",
    );
    let out = run_precheck(Some(&root), None);
    assert_fail(&out, 1, &["compat_scan_baseline.json=BAD", "files"]);
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));

    // 路径类型不符：tpcheck_corpus.jsonl 被目录占位、golden/compat_scan 被文件占位
    let root = base_corpus("type_mismatch");
    std::fs::remove_file(root.join("tpcheck_corpus.jsonl")).expect("rm tp");
    std::fs::create_dir(root.join("tpcheck_corpus.jsonl")).expect("mkdir tp");
    std::fs::remove_dir_all(root.join("golden")).expect("rm golden");
    write(&root.join("golden"), "not a dir\n");
    std::fs::remove_dir_all(root.join("compat_scan")).expect("rm scan");
    write(&root.join("compat_scan"), "not a dir\n");
    let out = run_precheck(Some(&root), None);
    assert_fail(
        &out,
        1,
        &[
            "tpcheck_corpus.jsonl=BAD",
            "golden/=BAD",
            "compat_scan/=BAD",
        ],
    );
    let _ = std::fs::remove_dir_all(root.parent().expect("parent"));
}
