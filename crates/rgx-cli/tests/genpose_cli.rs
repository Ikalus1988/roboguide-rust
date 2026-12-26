//! `rgx gen poses`（独立对拍姿态生成器）的 CLI 级判据。
//!
//! 这个命令是 `scripts/gen_bulk_poses.py` 的 Rust 下沉（ADR-005）。判据分四层：
//!
//! 1. **输出契约**：`index.jsonl` 的字段（`id/group/j_deg/prog/kl`）与 `.KL` 文件数
//!    —— 采集链（`kin_calib_sample.py`）按这个契约读；
//! 2. **程序名约束**：合法开头/字符 + 带序号 + 唯一（#276：中间下划线不是拒收依据；
//!    带序号防同名 COPY OVERWRITE 是团队防御约定）；
//! 3. **可复现**：同种子同输出；
//! 4. **不猜**：没给 `--model` 就**不做**可达过滤，且必须明说。
//!
//! 2026-12-21（issue #167）追加三层：**坏输入必须报错不静默**、**参数边界必须拒**、
//! **输出目录 staging 原子发布**（失败保留旧目录、无残留）。

use std::path::{Path, PathBuf};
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

/// 一个干净的临时目录（本身当作 `--out` 的**父目录**用）。
fn tmp_parent(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx-genpose-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("create tmp parent");
    d
}

/// 临时目录路径（**不创建**，用于「不许建目录」的判据）。
fn tmp_path(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx-genpose-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// 目录里的 staging/备份残留（`.tmp-*` / `.bak-*`）。
fn sidecars(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-") || n.contains(".bak-"))
            .collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

fn entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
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
    let dir = tmp_parent("contract");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic,ud,tb",
        "--count",
        "1",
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
fn program_names_are_legal_indexed_and_unique() {
    // #276：中间下划线合法（KTRANS V9.40 接受 `PROGRAM my_prog`），不再断言「不许下划线」；
    // 必须带序号且唯一是团队防御约定（同名 COPY OVERWRITE 不一定替换 ⇒ 会跑到别的程序）。
    let dir = tmp_parent("prognames");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic,j1combo",
        "--count",
        "1",
    ]);
    assert_eq!(code, 0, "{text}");
    let index = std::fs::read_to_string(dir.join("index.jsonl")).expect("index");
    let mut seen = std::collections::HashSet::new();
    for line in index.lines().filter(|l| !l.trim().is_empty()) {
        let v: serde_json::Value = serde_json::from_str(line).expect("json");
        let prog = v["prog"].as_str().expect("prog");
        // 与 rgx-fmt 分层同源：生成名硬合法性（hard_errors）与团队约定（team_warnings）
        // 都应为空（生成器历史命名恰好同时满足两层）。
        let c = rgx_fmt::emit::classify_program_name(prog);
        assert!(c.hard_errors.is_empty(), "{prog}: 硬合法性：{c:?}");
        assert!(c.team_warnings.is_empty(), "{prog}: 团队约定：{c:?}");
        let first = prog.chars().next().expect("程序名非空");
        assert!(
            first.is_ascii_alphabetic(),
            "硬合法性：首字符必须是 ASCII 字母：{prog}"
        );
        assert!(
            prog.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "硬合法性：只能是 ASCII 字母/数字/下划线：{prog}"
        );
        assert!(
            prog.len() <= 12,
            "团队约定：程序名 ≤12 字符（默认策略保留）：{prog}"
        );
        assert!(
            prog.chars().any(|c| c.is_ascii_digit()),
            "团队约定：程序名必须带序号（默认策略保留）：{prog}"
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
    let a = tmp_parent("seed-a");
    let b = tmp_parent("seed-b");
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
    let dir = tmp_parent("nomodel");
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
    let dir = tmp_parent("fitset");
    let samples = fixture("selrate_synth.jsonl");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "axis",
        "--count",
        "1",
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
    let dir = tmp_path("dryrun");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "1",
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

    let dir = tmp_parent("coupling");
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
    let dir = tmp_parent("badlimits");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &dir.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "1",
        "--limits",
        &limits.to_string_lossy(),
        "--dry-run",
    ]);
    assert_eq!(code, 2, "坏限位文件必须报错退出：\n{text}");
    assert!(text.contains("j2"), "要指名坏字段：{text}");
    let _ = std::fs::remove_dir_all(&limits_dir);
}

// ───────────────────────── issue #167：反假绿对抗用例 ─────────────────────────

#[test]
fn a_broken_fit_set_row_is_an_error_and_produces_no_output_at_all() {
    // 旧实现对坏行静默 `continue` ⇒ 坏夹具被悄悄丢点而不报错（拟合集排除数偏小，
    // 没人发现）。现在：**任何**坏行都 exit 2（带 `path:line`），且磁盘上不留产物。
    let good = r#"{"id": "GOOD", "j_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]}"#;
    let cases: Vec<(&str, &str, &str)> = vec![
        ("长度不足", r#"{"id":"bad","j_deg":[1,2,3]}"#, "j_deg"),
        (
            "元素非数字",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,"NaN"]}"#,
            "j_deg",
        ),
        ("缺键", r#"{"id":"bad"}"#, "j_deg"),
        ("非数组", r#"{"id":"bad","j_deg":"nope"}"#, "j_deg"),
        ("非法 JSON", "definitely not json", "not JSON"),
    ];
    for (label, bad, needle) in cases {
        let parent = tmp_parent(&format!("badfit-{}", label.replace(' ', "-")));
        let fit = parent.join("fit.jsonl");
        // 好行在前、坏行在第 2 行 ⇒ 报错必须指到行号
        std::fs::write(&fit, format!("{good}\n{bad}\n")).expect("write fit");
        let out = parent.join("out");
        let (code, text) = rgx(&[
            "gen",
            "poses",
            "--out",
            &out.to_string_lossy(),
            "--groups",
            "axis",
            "--count",
            "1",
            "--fit-set",
            &fit.to_string_lossy(),
        ]);
        assert_eq!(code, 2, "坏 fit-set 行必须 exit 2（{label}）：\n{text}");
        assert!(
            text.contains(":2:"),
            "报错必须带行号 path:line（{label}）：\n{text}"
        );
        assert!(
            text.contains(needle),
            "报错必须指名坏字段（{label}）：\n{text}"
        );
        assert!(
            !out.exists(),
            "坏 fit-set 不得产生任何输出文件（{label}）：\n{text}"
        );
        assert!(
            sidecars(&parent).is_empty(),
            "不得留 staging/备份残留（{label}）：{:?}",
            sidecars(&parent)
        );
        let _ = std::fs::remove_dir_all(&parent);
    }
}

#[test]
fn a_fit_set_row_with_a_non_finite_number_is_rejected() {
    // `as_f64` 之前没查有限数 ⇒ inf/NaN 会进拟合集当量化键，永不匹配任何点。
    let parent = tmp_parent("badfit-nonfinite");
    let fit = parent.join("fit.jsonl");
    std::fs::write(&fit, "{\"id\":\"bad\",\"j_deg\":[1e400,0,0,0,0,0]}\n").expect("write fit");
    let out = parent.join("out");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--count",
        "1",
        "--fit-set",
        &fit.to_string_lossy(),
    ]);
    assert_eq!(code, 2, "非有限数必须 exit 2：\n{text}");
    assert!(text.contains(":1:"), "必须带行号：\n{text}");
    assert!(!out.exists(), "不得产生输出：\n{text}");
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn count_and_boundary_arguments_must_be_positive_and_finite() {
    let parent = tmp_parent("bounds");
    let out = parent.join("out");
    let bad: Vec<Vec<&str>> = vec![
        vec!["--count", "0"],
        vec!["--count", "-1"],
        vec!["--count", "abc"],
        vec!["--count", "100001"],
        vec!["--boundary-count", "0"],
        vec!["--boundary-count", "-3"],
        vec!["--boundary-band", "nan"],
        vec!["--boundary-band", "inf"],
        vec!["--boundary-band", "-1"],
        vec!["--boundary-band", "0"],
    ];
    for extra in &bad {
        let out_s = out.to_string_lossy().into_owned();
        let mut args: Vec<&str> = vec!["gen", "poses", "--out", &out_s];
        args.extend(extra.iter().copied());
        let (code, text) = rgx(&args);
        assert_eq!(code, 2, "非法参数必须 exit 2（{extra:?}）：\n{text}");
        let flag = extra[0];
        assert!(
            text.contains(flag),
            "报错必须指名参数（{extra:?}）：\n{text}"
        );
        assert!(!out.exists(), "非法参数不得产生输出（{extra:?}）：\n{text}");
    }
    // 正控：合法边界必须成功
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "1",
        "--boundary-count",
        "1",
        "--boundary-band",
        "3",
    ]);
    assert_eq!(code, 0, "合法边界必须成功：\n{text}");
    assert!(out.join("index.jsonl").exists(), "正控要出 index：\n{text}");
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn the_output_directory_is_replaced_atomically_and_leaves_no_staging_residue() {
    let parent = tmp_parent("atomic");
    let out = parent.join("out");
    // 旧目录里放一个上一轮的陈旧文件 ⇒ 发布后不许混在新点集里
    std::fs::create_dir_all(&out).expect("seed old out");
    std::fs::write(out.join("stale.KL"), b"STALE").expect("seed stale");

    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--groups",
        "semantic,ud,tb",
        "--count",
        "1",
        "--seed",
        "99",
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(out.join("index.jsonl").exists(), "必须出 index：\n{text}");
    assert!(
        !out.join("stale.KL").exists(),
        "发布是整目录替换，陈旧文件不许混进新点集：\n{text}"
    );
    assert!(
        sidecars(&parent).is_empty(),
        "父目录不许留 .tmp-*/.bak-*：{:?}",
        sidecars(&parent)
    );
    // 目录里只该有本轮的产物（.KL + index.jsonl）
    let names = entries(&out);
    assert!(
        names
            .iter()
            .all(|n| n.ends_with(".KL") || n == "index.jsonl"),
        "输出目录只该有 .KL 与 index.jsonl：{names:?}"
    );
    let index = std::fs::read_to_string(out.join("index.jsonl")).expect("index");
    let lines = index.lines().filter(|l| !l.trim().is_empty()).count();
    let kl_count = names.iter().filter(|n| n.ends_with(".KL")).count();
    assert_eq!(kl_count, lines, "每个点一个 .KL");
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn with_a_model_the_semantic_sheet_is_published_too() {
    // 给了 --model ⇒ 额外产出语义锚点表；它也得跟着一起原子发布
    let parent = tmp_parent("sheet");
    let out = parent.join("out");
    let model = fixture("equiv_synth_model.json");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--count",
        "5",
        "--seed",
        "2024",
        "--model",
        &model.to_string_lossy(),
    ]);
    assert_eq!(code, 0, "{text}");
    assert!(
        out.join("semantic_sheet.md").exists(),
        "给了模型必须出语义锚点表：\n{text}"
    );
    assert!(out.join("index.jsonl").exists(), "必须出 index：\n{text}");
    assert!(
        sidecars(&parent).is_empty(),
        "父目录不许留 .tmp-*/.bak-*：{:?}",
        sidecars(&parent)
    );
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn a_failed_write_keeps_the_previous_output_directory_intact() {
    // 写盘失败 ⇒ 旧目录原样保留、无半套新文件、无 .tmp-*/.bak-* 残留。
    let parent = tmp_parent("failwrite");
    let out = parent.join("out");
    std::fs::create_dir_all(&out).expect("seed out");
    std::fs::write(out.join("index.jsonl"), b"OLD INDEX\n").expect("seed index");
    std::fs::write(out.join("old.KL"), b"OLD KL\n").expect("seed kl");

    // 让父目录不可写 ⇒ staging 目录创建必然失败（非 root 用户）
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let orig = std::fs::metadata(&parent).expect("meta").permissions();
        let mut perm = orig.clone();
        perm.set_mode(0o555);
        std::fs::set_permissions(&parent, perm).expect("chmod");
        // root 会无视权限位 ⇒ 探测后跳过（实现层另有确定性的失败注入单元测试）
        let as_root = std::fs::File::create(parent.join(".probe")).is_ok();
        let (code, text) = rgx(&[
            "gen",
            "poses",
            "--out",
            &out.to_string_lossy(),
            "--groups",
            "semantic",
            "--count",
            "1",
        ]);
        std::fs::set_permissions(&parent, orig).expect("chmod back");
        let _ = std::fs::remove_file(parent.join(".probe"));
        if as_root {
            eprintln!("skip: 当前是 root，权限位无效（原子发布的失败注入见 genpose.rs 单元测试）");
        } else {
            assert_ne!(code, 0, "写盘失败必须非零退出：\n{text}");
            assert_eq!(
                std::fs::read(out.join("index.jsonl")).expect("old index"),
                b"OLD INDEX\n",
                "旧 index.jsonl 必须字节不变"
            );
            assert_eq!(
                std::fs::read(out.join("old.KL")).expect("old kl"),
                b"OLD KL\n",
                "旧 .KL 必须字节不变"
            );
            assert!(
                sidecars(&parent).is_empty(),
                "父目录不许留 .tmp-*/.bak-*：{:?}",
                sidecars(&parent)
            );
        }
    }
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn a_write_failure_caused_by_a_blocked_parent_path_changes_nothing() {
    // `--out` 的父路径是**文件** ⇒ 建目录必然失败 ⇒ 什么都不许动
    let parent = tmp_parent("blocked");
    let blocker = parent.join("blocker");
    std::fs::write(&blocker, b"NOT A DIR").expect("write blocker");
    let out = blocker.join("out");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "1",
    ]);
    assert_ne!(code, 0, "写盘失败必须非零退出：\n{text}");
    assert_eq!(
        std::fs::read(&blocker).expect("read blocker"),
        b"NOT A DIR",
        "阻塞文件必须字节不变"
    );
    assert!(
        sidecars(&parent).is_empty(),
        "父目录不许留 .tmp-*/.bak-*：{:?}",
        sidecars(&parent)
    );
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn an_out_path_that_is_an_existing_file_is_rejected_without_touching_it() {
    let parent = tmp_parent("outfile");
    let out = parent.join("out");
    std::fs::write(&out, b"I AM A FILE").expect("write file");
    let (code, text) = rgx(&[
        "gen",
        "poses",
        "--out",
        &out.to_string_lossy(),
        "--groups",
        "semantic",
        "--count",
        "1",
    ]);
    assert_ne!(code, 0, "out 是文件必须报错：\n{text}");
    assert_eq!(
        std::fs::read(&out).expect("read file"),
        b"I AM A FILE",
        "文件必须字节不变"
    );
    assert!(
        sidecars(&parent).is_empty(),
        "父目录不许留 .tmp-*/.bak-*：{:?}",
        sidecars(&parent)
    );
    let _ = std::fs::remove_dir_all(&parent);
}
