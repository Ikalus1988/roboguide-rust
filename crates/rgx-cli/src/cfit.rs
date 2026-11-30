//! `rgx kin cfit` —— 从 `(关节角, 构型串)` 监督信号**拟合** FANUC 构型约定。
//!
//! 这是 `scripts/config_fit.py` 的 Rust 移植（ADR-005 的首个减债动作）。
//! 为什么它该在 Rust（而不是继续留在 Python）：
//!
//! - 它产出的就是 [`rgx_kin::config::ConfigConvention`]——同一套类型写两份，
//!   「什么算已辨识 / 什么算证据不足」的判断也就有两份，而门禁只信其中一份；
//! - 它被 `selrate`（G3.1② 门禁）直接消费；判据链路里不该有一个会漂的 Python 环节。
//!
//! ## 纪律（与 Python 版逐条对齐）
//!
//! - **推不出来的参数就说推不出来**：只有一类样本 ⇒ 该字母不可辨识；
//!   1~2 个反类样本 ⇒ 证据不足（任何规则都能隔离它），报告里点名要补什么。
//! - **`calibrated` 需要证据**：三个字母都辨识 + 100% + strong + turn 有支撑 + 留出过关。
//! - **不泛化的规则写 `null`**：宁可 un-identified，也不写占位规则
//!   （真机基线分里约 24/51 行死于「占位规则把解误标成 B，而请求支是 T」）。
//! - **只读输入、输出写同目录**：语料与拟合产物留在 `D:\roboguide-rust-data\`（永不入库）。

use std::path::Path;
use std::process::ExitCode;

/// 文档化的默认死区（`docs/config.md` §5），拟合器写入约定时用它。
const USAGE: &str = "usage: rgx kin cfit --in <jsonl> [--out <convention.json>] [--report-only] \
    [--equiv <model.json>] [--holdout ratio] [--allow-partial]";

pub fn run(args: &[&str]) -> ExitCode {
    let mut input: Option<String> = None;
    let mut out: Option<String> = None;
    let mut equiv: Option<String> = None;
    let mut report_only = false;
    let mut allow_partial = false;
    let mut holdout = 0.2f64;

    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--in" => {
                i += 1;
                match args.get(i) {
                    Some(v) => input = Some((*v).to_string()),
                    None => {
                        eprintln!("--in needs a JSONL path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out = Some((*v).to_string()),
                    None => {
                        eprintln!("--out needs a path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--equiv" => {
                i += 1;
                match args.get(i) {
                    Some(v) => equiv = Some((*v).to_string()),
                    None => {
                        eprintln!("--equiv needs a model JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--holdout" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => holdout = v.clamp(0.0, 0.5),
                    None => {
                        eprintln!("--holdout needs a ratio in [0, 0.5]");
                        return ExitCode::from(2);
                    }
                }
            }
            "--report-only" => report_only = true,
            "--allow-partial" => allow_partial = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument '{other}'\n{USAGE}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let Some(input) = input else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let text = match std::fs::read_to_string(&input) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {input}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut samples = match rgx_kin::config_fit::load_samples(&text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{input}: {e}");
            return ExitCode::from(2);
        }
    };

    // 机构量（给了模型才算）：U/D 可以走「零拟合参数」的几何量规则。
    if let Some(path) = &equiv {
        let mt = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        let model = match rgx_kin::equiv::EquivModel::from_json(&mt) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::from(2);
            }
        };
        rgx_kin::config_fit::attach_geometry(&mut samples, "elbow_angle_deg", |j| {
            model.elbow_angle_deg(j)
        });
        println!("机构量：已按 {path} 算好（elbow_angle_deg）");
    }

    let report = rgx_kin::config_fit::fit(&samples, holdout);
    print!("{}", report.report_text(&input));

    if report_only {
        return ExitCode::SUCCESS;
    }
    let Some(out) = out else {
        println!("\n(--out 未给：只出报告，没写文件)");
        return ExitCode::SUCCESS;
    };
    if !report.calibrated && !allow_partial {
        println!(
            "\n不出文件：还有字母不可辨识/证据不足——一份半成品的约定拿去选支会得到\
             「看起来像结论」的错误结果（--allow-partial 可强制出一份带标记的探索用文件）。"
        );
        return ExitCode::SUCCESS;
    }
    let json = report.convention_json();
    // 写之前自检一次：产出的 JSON 必须能被 `ConfigConvention::from_json` 读回来，
    // 否则约定文件是坏的、而下游只会看到「解析失败」——错在拟合器却报在消费者。
    if let Err(e) = rgx_kin::config::ConfigConvention::from_json(&json) {
        eprintln!("内部错误：产出的约定 JSON 读不回来（{e}）—— 这是拟合器的 bug");
        return ExitCode::FAILURE;
    }
    if let Some(dir) = Path::new(&out).parent()
        && !dir.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        eprintln!("cannot create {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    if let Err(e) = std::fs::write(&out, &json) {
        eprintln!("cannot write {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!("\nwrote {out}");
    ExitCode::SUCCESS
}
