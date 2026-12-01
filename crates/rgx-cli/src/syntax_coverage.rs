//! `rgx fmt syntax-coverage` —— ADR-004 条款③ 的**非门禁进度指标**。
//!
//! 拿 RUKUS-Robotic-Extensions 的 45 条已实测 motion-option 当**尺子**，
//! 报 `rgx-fmt` 结构化了多少词根：`2/39` 之类（**永远带分母**，见 T-08
//! 「裸计数会编出工具打架幻觉」）。
//!
//! ## 这不是门禁
//!
//! 未识别语句不会丢——[`rgx_fmt::ls::StatementKind::Other`] 连原文带过，
//! G1.1 往返零丢失与本指标无关。覆盖度是**结构化深度**，不是正确性：
//! - 退出码**恒 0**（哪怕 0/0、0/39）；不许被 CI 拿去判红绿；
//! - **不接进** `rgx gates`（那个 stub 保持原样）。
//!
//! ## 分子怎么数
//!
//! 分子 = 尺子词根 ∩ [`rgx_fmt::coverage::HANDLED_MOTION_OPTIONS`]。
//! 「handled」的口径在那个常量的文档里：解析器**拆进类型化字段**的才算，
//! 只出现在注释/夹具里、或躺在 `MotionStmt::rest` 原文尾段里的**不算**。
//! 判定可从仓库复现（rgx-fmt 里的两条测试钉住注册表，不许幻影胜出）。

use std::path::Path;
use std::process::ExitCode;

use rgx_fmt::coverage::{HANDLED_MOTION_OPTIONS, MOTION_OPTION_RULER_JSON};

const USAGE: &str = "usage: rgx fmt syntax-coverage [--json] [--source <ruler.json>]\n\
    \n\
    Progress metric (NOT a gate): motion-option keyword roots structured by rgx-fmt,\n\
    counted against the vendored RUKUS-derived ruler. Always prints numerator/denominator.\n\
    Exits 0 regardless of coverage. --source points at a different ruler JSON.";

pub fn run(args: &[&str]) -> ExitCode {
    let mut json = false;
    let mut source: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--json" => json = true,
            "--source" => {
                i += 1;
                match args.get(i) {
                    Some(v) => source = Some(*v),
                    None => return usage("--source needs a ruler JSON path"),
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage(&format!("unknown argument '{other}'")),
        }
        i += 1;
    }

    let (raw, source_label) = match source {
        Some(p) => {
            let text = match std::fs::read_to_string(Path::new(p)) {
                Ok(t) => t,
                Err(e) => {
                    // 读不到尺子是用法/环境问题，不是覆盖度问题 ⇒ 仍不用非 0
                    // 表达「覆盖率低」；这里才允许非 0（参数错误）。
                    eprintln!("error: cannot read ruler '{p}': {e}");
                    return ExitCode::from(2);
                }
            };
            (text, p.to_string())
        }
        None => (
            MOTION_OPTION_RULER_JSON.to_string(),
            "crates/rgx-fmt/src/motion-option-ruler.json (embedded)".to_string(),
        ),
    };

    let report = match compute(&raw) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: bad ruler JSON: {e}");
            return ExitCode::from(2);
        }
    };

    if json {
        print_json(&report, &source_label);
    } else {
        print_human(&report, &source_label);
    }
    // 进度指标：覆盖度高低一律 SUCCESS（含 0/0）。
    ExitCode::SUCCESS
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("error: {msg}");
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

/// 尺子解析结果（词根并集为分母；条目数仅作展示/审计）。
struct Report {
    entry_count: usize,
    verdict_counts: Vec<(String, usize)>,
    /// 分母：尺子词根并集（排序）。
    keywords: Vec<String>,
    recognized: Vec<String>,
    missing: Vec<String>,
    source_repo: String,
    source_commit: String,
    license: String,
}

fn compute(raw: &str) -> Result<Report, String> {
    let doc: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("not JSON: {e}"))?;
    let entries = doc
        .get("entries")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "ruler missing 'entries' array".to_string())?;

    // 分母 = entries[].roots 的并集（可从条目复现，不靠手填计数）。
    let mut roots: Vec<String> = Vec::new();
    let mut verdict_counts: Vec<(String, usize)> = Vec::new();
    for e in entries {
        let er = e
            .get("roots")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "entry missing 'roots'".to_string())?;
        for r in er {
            let s = r
                .as_str()
                .ok_or_else(|| "root is not a string".to_string())?;
            if !roots.iter().any(|x| x == s) {
                roots.push(s.to_string());
            }
        }
        let verdict = e
            .get("verdict")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
            .to_string();
        match verdict_counts.iter_mut().find(|(k, _)| *k == verdict) {
            Some((_, n)) => *n += 1,
            None => verdict_counts.push((verdict, 1)),
        }
    }
    roots.sort();

    // 与文件里的 `keywords` 对账（自洽审计；不一致就地报错，不静默采信一侧）。
    let keywords_field: Vec<String> = doc
        .get("keywords")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !keywords_field.is_empty() {
        let mut expect = roots.clone();
        expect.sort();
        if expect != keywords_field {
            return Err(format!(
                "ruler 'keywords' field does not match union of entry roots \
                 ({} vs {})",
                keywords_field.len(),
                expect.len()
            ));
        }
    }

    let handled: Vec<String> = HANDLED_MOTION_OPTIONS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let recognized: Vec<String> = roots
        .iter()
        .filter(|r| handled.iter().any(|h| h == *r))
        .cloned()
        .collect();
    let missing: Vec<String> = roots
        .iter()
        .filter(|r| !handled.iter().any(|h| h == *r))
        .cloned()
        .collect();

    let source = doc
        .get("source")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let grab = |key: &str| -> String {
        source
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    Ok(Report {
        entry_count: entries.len(),
        verdict_counts,
        keywords: roots,
        recognized,
        missing,
        source_repo: grab("repo"),
        source_commit: grab("verified_commit"),
        license: grab("license"),
    })
}

fn print_human(r: &Report, source_label: &str) {
    // 默认人类输出走 ASCII（本仓控制台是 GBK，非 ASCII 字符已三次砸过）。
    println!("rgx fmt syntax-coverage - progress metric, NOT a gate");
    println!("ruler: {source_label}");
    if !r.source_repo.is_empty() {
        println!(
            "source: {} @ {} (license {})",
            r.source_repo, r.source_commit, r.license
        );
    }
    let verdicts = r
        .verdict_counts
        .iter()
        .map(|(k, n)| format!("{k} {n}"))
        .collect::<Vec<_>>()
        .join(", ");
    println!("entries: {} motion-option rows ({verdicts})", r.entry_count);
    let pct = if r.keywords.is_empty() {
        0.0
    } else {
        100.0 * r.recognized.len() as f64 / r.keywords.len() as f64
    };
    println!(
        "coverage: {}/{} keyword roots structured by rgx-fmt ({pct:.1}%)",
        r.recognized.len(),
        r.keywords.len()
    );
    println!(
        "recognized ({}): {}",
        r.recognized.len(),
        join_or_dash(&r.recognized)
    );
    println!(
        "missing ({}): {}",
        r.missing.len(),
        join_or_dash(&r.missing)
    );
    println!(
        "note: unrecognized statements are carried verbatim (StatementKind::Other); \
         low coverage is not a defect and must not gate."
    );
}

fn join_or_dash(list: &[String]) -> String {
    if list.is_empty() {
        "-".to_string()
    } else {
        list.join(", ")
    }
}

fn print_json(r: &Report, source_label: &str) {
    let verdicts: serde_json::Value = serde_json::Value::Object(
        r.verdict_counts
            .iter()
            .map(|(k, n)| (k.clone(), serde_json::Value::from(*n)))
            .collect(),
    );
    let out = serde_json::json!({
        "schema_version": "rgx-fmt/syntax-coverage/v0.1",
        "metric": "motion-option keyword roots structured by rgx-fmt",
        "is_gate": false,
        "numerator": r.recognized.len(),
        "denominator": r.keywords.len(),
        "keywords": r.keywords,
        "recognized": r.recognized,
        "missing": r.missing,
        "ruler": {
            "path": source_label,
            "entry_count": r.entry_count,
            "verdicts": verdicts,
            "source_repo": r.source_repo,
            "source_commit": r.source_commit,
            "license": r.license,
        },
        "handled_registry": HANDLED_MOTION_OPTIONS,
    });
    println!("{}", serde_json::to_string_pretty(&out).expect("json"));
}
