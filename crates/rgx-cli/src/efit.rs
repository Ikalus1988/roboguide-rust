//! `rgx kin efit` —— 从 S4 标定采样**反解**一台等效运动学模型（写 JSON）。
//!
//! `scripts/fit_equiv_model.py` 的 Rust 下沉（ADR-005）。产出的 JSON 就是
//! `rgx kin selrate --equiv` / `rgx kin cfit --equiv` 的输入。
//!
//! ## 为什么它该在 Rust（而不是继续留在 Python）
//!
//! 它产出的「等效模型」的**前向链**已经在 `rgx-kin::equiv` 里。
//! 拟合器留在 Python 等于：① 前向链写两份（拟合时验残差用 Python 那份、
//! 门禁用 Rust 那份 ⇒ 「拟合说 0.001mm」与「门禁说 1mm」可以同时成立）；
//! ② numpy 的最小二乘在 Rust 里只需要十几行「解 3×3 正规方程」。
//!
//! ⇒ `equiv_fit` **复用 `EquivModel::forward`** 算残差，保证两边是同一份几何。
//!
//! ## 口径（与 Python 版逐条对齐）
//!
//! - **两种 WPR 读法都试**：哪一读法能让**一台刚体机构**解释全部样本，就用哪一读法。
//!   （S4 回读就是标准 `(W,P,R)`；按 `(R,P,W)` 读会把 J3/J5 族残差变成 `2×关节角`。
//!   2026-12-11 字母订正前的结论是反的——那时 `Pose` 把 `W`/`R` 当成反的轴，
//!   数组名与实际矩阵正好两次互换 ⇒ 两套说法给同一个矩阵，见 `rgx_kin::pose`。）
//! - **自检门**：位置 ≤ 0.05mm、姿态 ≤ 0.01°；**过不了门就报错**，不许产出一个坏模型。
//! - **写之前自检能读回**：否则错在拟合器却报在消费者。

use std::path::Path;
use std::process::ExitCode;

use rgx_kin::equiv_fit::{self, FIT_COMMON_CAUSES, FitError, GATE_ORI_DEG, GATE_POS_MM};

const USAGE: &str = "usage: rgx kin efit --samples <jsonl> --out <model.json> \
    [--name <label>] [--report-only] [--diagnose] [--top <n>]\n\n\
  --diagnose  打印逐行残差分位数（按轴族 / 按 J3 区段 / 最差 N 行），\n\
              用于判定 worst 是「少数离群点」还是「系统性偏差」（T-07）。\n\
              **过门时也打**：worst 0.014mm 是 1 行撑的还是整片尾巴，过门后照样要归因；\n\
              只在失败分支打，等于把归因工具锁在「已经过门」的场景之外。\n\
              不过门时退出码 1 仍表示「不过门」，只是报告可读。";

pub fn run(args: &[&str]) -> ExitCode {
    let mut samples: Option<String> = None;
    let mut out: Option<String> = None;
    let mut name = "M-900iB/330L (S4 等效模型)".to_string();
    let mut report_only = false;
    let mut diagnose = false;
    let mut top = 10usize;

    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--samples" | "--in" => {
                i += 1;
                match args.get(i) {
                    Some(v) => samples = Some((*v).to_string()),
                    None => return usage("--samples needs a JSONL path"),
                }
            }
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out = Some((*v).to_string()),
                    None => return usage("--out needs a path"),
                }
            }
            "--name" => {
                i += 1;
                match args.get(i) {
                    Some(v) => name = (*v).to_string(),
                    None => return usage("--name needs a label"),
                }
            }
            "--report-only" => report_only = true,
            "--diagnose" => diagnose = true,
            "--top" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(n) if n > 0 => top = n,
                    _ => return usage("--top needs a positive integer"),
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

    let Some(samples_path) = samples else {
        return usage("--samples is required");
    };
    let text = match std::fs::read_to_string(&samples_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {samples_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let parsed = match equiv_fit::load_samples(&text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{samples_path}: {e}");
            return ExitCode::from(2);
        }
    };

    let outcome = match equiv_fit::fit(&parsed, &name) {
        Ok(o) => o,
        Err(e) => {
            // 过不了门/拟合失败是**结论**，不是用法错 ⇒ 退出码 1（与用法错 2 区分）
            eprintln!("FAIL {e}");
            // 门是判据，**每种失败都要说清门在哪**（`efit_cli` 判据）；
            // 常见原因只在 Display 没自带时补——`AllCandidatesFailed` 的 Display
            // 自带与这里**同一份** `FIT_COMMON_CAUSES`，不重复打
            eprintln!("门：位置 ≤{GATE_POS_MM}mm、姿态 ≤{GATE_ORI_DEG}°。");
            if !matches!(e, FitError::AllCandidatesFailed { .. }) {
                eprintln!("{FIT_COMMON_CAUSES}");
            }
            // T-07：「过不了门」必须能进一步判归因。没有这一步，`worst` 是个哑数——
            // 它既可能是 1~2 个离群点，也可能是整片系统性偏差，两种处置完全相反。
            if diagnose {
                match &e {
                    equiv_fit::FitError::GateFailed {
                        worst_pos_mm,
                        worst_ori_deg,
                    } => {
                        let expect = Some((*worst_pos_mm, *worst_ori_deg));
                        let _ = print_diagnosis(&parsed, &name, top, expect);
                    }
                    _ => {
                        eprintln!(
                            "--diagnose 只在「过不了门」时才做归因；本次失败原因不是门（{e}）"
                        )
                    }
                }
            }
            return ExitCode::FAILURE;
        }
    };

    print!("{}", outcome.report_text(outcome.samples));

    // T-07：**过门之后同样要能归因**。`worst 0.014177mm` 到底是 1 行离群还是整片尾巴，
    // 报告里的 p99 与 max 只差两行数字，看不出那 20 倍差距是谁贡献的。
    if diagnose
        && print_diagnosis(
            &parsed,
            &name,
            top,
            Some((outcome.worst_pos_mm, outcome.worst_ori_deg)),
        )
        .is_err()
    {
        return ExitCode::FAILURE;
    }

    if report_only {
        return ExitCode::SUCCESS;
    }
    let Some(out_path) = out else {
        println!("\n(--out 未给：只出报告，没写文件)");
        return ExitCode::SUCCESS;
    };
    let source = format!(
        "S4 标定采样 {}（rgx kin efit 反解）",
        Path::new(&samples_path)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| samples_path.clone())
    );
    let json = match outcome.model_json(&source) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("内部错误：{e}（这是拟合器的 bug）");
            return ExitCode::FAILURE;
        }
    };
    if let Some(dir) = Path::new(&out_path).parent()
        && !dir.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        eprintln!("cannot create {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    if let Err(e) = std::fs::write(&out_path, &json) {
        eprintln!("cannot write {out_path}: {e}");
        return ExitCode::FAILURE;
    }
    println!("wrote {out_path}");
    ExitCode::SUCCESS
}

/// 诊断正文（T-07）：两种读法的候选、最差、分位数、按轴族、按 J3 区段、最差 N 行。
///
/// `expect` = **门禁侧**的 worst。诊断与门禁必须是同一份几何（血债 ④ 同型：
/// 两份实现能让「拟合说 0.001mm」与「门禁说 1mm」同时成立）⇒ 对不上就报内部错误，
/// 不给一张互相矛盾的表。
fn print_diagnosis(
    parsed: &[equiv_fit::Sample],
    name: &str,
    top: usize,
    expect: Option<(f64, f64)>,
) -> Result<(), ExitCode> {
    let run = match equiv_fit::fit_diagnostic(parsed, name) {
        Ok(run) => run,
        Err(e) => {
            eprintln!("诊断也失败：{e}（结构定不出来，不是门问题）");
            return Err(ExitCode::FAILURE);
        }
    };
    if let Some((wp, wo)) = expect {
        let (dp, dow) = (run.worst_pos(), run.worst_ori());
        if (dp - wp).abs() > 1e-9 || (dow - wo).abs() > 1e-9 {
            eprintln!(
                "内部错误：诊断与门禁算的不是同一份残差（门禁 {wp:.6}mm/{wo:.6}°，诊断 {dp:.6}mm/{dow:.6}°）——两份几何，报告不可信"
            );
            return Err(ExitCode::FAILURE);
        }
    }
    println!("\n=== 诊断（不判门）：{} ===", run.order.as_str());
    for (o, wp, wo) in &run.candidates {
        if wp.is_finite() {
            println!(
                "order={}: worst pos {wp:.6} mm, worst ori {wo:.6} deg",
                o.as_str()
            );
        } else {
            println!("order={}: 结构定不出来（跳过）", o.as_str());
        }
    }
    println!(
        "\n最差：位置 {:.6} mm、姿态 {:.6} deg（门 位置≤{}mm、姿态≤{}°）",
        run.worst_pos(),
        run.worst_ori(),
        GATE_POS_MM,
        GATE_ORI_DEG
    );
    print!("{}", run.diagnosis_text(top));
    Ok(())
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("{msg}\n{USAGE}");
    ExitCode::from(2)
}
