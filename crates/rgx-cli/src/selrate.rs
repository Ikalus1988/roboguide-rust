//! `rgx kin selrate`：IK 选解一致率（G3.1 的分母）**+ 逐条分诊**。
//!
//! 口径：拿 S4 采到的 **(教点关节角, 教点笛卡尔位姿, 控制器构型串)** 三元组当监督信号：
//!
//! 1. 用**教点笛卡尔位姿**做 IK（解出全部收敛解）；
//! 2. 用**约定**把每个解推成构型，按**解支**筛出控制器那一支 ⇒ 我们的选支结果；
//! 3. 比对两件事：
//!    - **选支一致**：请求的支里有没有解（没有 ⇒ 选错支或不可达）；
//!    - **关节一致**：选中的解与**教点关节角**的差（归一化到 (−180,180] 后逐轴比）。
//!
//! ## 为什么还要分诊（11-28 真机基线分逼出来的）
//!
//! 「一致率 0」本身**不告诉你病在哪**。真机 51 姿基线分（issue #2）曾被归因为
//! 「支内多解择一」，但同一批数据算出来的 **FK 模型误差是米级**——厂商 `-3d.def`
//! 是 CAD 摆放、不是运动学真源（docs/kin-model.md §3.5），FK 落不到教点位姿上，
//! 关节级一致率就必然全灭。**模型不对时，比较关节角是没有意义的**。
//!
//! 所以每条样本额外报三件事：
//!
//! - `model_pos_err_mm` / `model_ori_err_deg`：**教点关节角喂进我们的 FK**，
//!   与教点笛卡尔位姿差多少（模型自检；过不了 ⇒ 关节级比较不成立）；
//! - `oracle_joint_err_deg` / `selected_is_oracle`：支内**离真值最近**的那个解有多远、
//!   我们选的是不是它（择一质量的**上界**，与模型误差无关地可比）；
//! - `diagnosis`：这一行属于哪一类病因（模型 / 约定 / 择一 / 不可达 / ok）。
//!
//! 输出：总体一致率 + 逐条记录 + 分诊汇总；`--json` 给机器读。
//! **未校准的东西自带标记**：约定是合成值或某几个字母未辨识时，输出里点名。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use rgx_kin::config::{ConfigConvention, RobotConfig, TieBreak, select_by_branch_with};
use rgx_kin::model::RobotModel;
use rgx_kin::pose::Pose;
/// 一条样本（JSONL 一行）。
struct Sample {
    id: String,
    joints: [f64; 6],
    target: Option<Pose>,
    config: RobotConfig,
}

/// 单条样本的结果。
struct Row {
    id: String,
    /// 请求的支里找到解了吗。
    found: bool,
    /// 选中的关节角（没找到就是 None）。
    selected: Option<[f64; 6]>,
    /// 与教点关节角的最大逐轴差（度，归一化后）。
    joint_err_deg: Option<f64>,
    /// 选中解的 FK 与教点笛卡尔位姿的偏差（mm / 度）。
    pos_err_mm: Option<f64>,
    ori_err_deg: Option<f64>,
    /// 该支里一个解都没有的原因（人读）。
    note: Option<String>,
    /// **模型自检**：教点关节角喂进我们的 FK，与教点笛卡尔位姿差多少（mm / 度）。
    /// `None` = 样本没有笛卡尔位姿（无法自检）。
    model_pos_err_mm: Option<f64>,
    model_ori_err_deg: Option<f64>,
    /// 请求支里的候选解个数（择一的作用域大小）。
    candidates: usize,
    /// 支内**离真值最近**的解与教点关节角的最大逐轴差（度）。
    /// 这是「择一」这件事能达到的**上界**——与模型误差无关。
    oracle_joint_err_deg: Option<f64>,
    /// 我们选中的解是不是支内离真值最近的那个（择一是否挑错）。
    selected_is_oracle: Option<bool>,
    /// **择一损失**：我们选中的解比支内最优解差多少度（0 = 没损失）。
    /// 这是无阈值的择一质量指标：并列（距离相同但解不同）也算 0。
    tiebreak_gain_deg: Option<f64>,
    /// 这一行的病因分类（人读）。
    diagnosis: &'static str,
}

/// 命令行选项。
struct Opts {
    samples: Option<String>,
    model: Option<String>,
    convention: Option<String>,
    joint_tol_deg: f64,
    pos_tol_mm: f64,
    min_rate: f64,
    /// IK 种子预算（0 = 用默认）。
    max_seeds: Option<usize>,
    /// 用不用「按支造的种子」：会改变落到哪个解族（取决于约定是否与机型对齐，未验证）。
    branch_seed: bool,
    /// 同支多解的择一规则（默认 `neutral` = 离零位更近）。
    tie_break: TieBreak,
    /// 模型自检门（mm）：教点关节角喂进 FK 与教点笛卡尔位姿的差超过它 ⇒ 这一行算「模型错」。
    model_tol_mm: f64,
    /// 工具偏置（法兰系里的刚体变换）：**实测 TCP = FK 法兰 ∘ 工具变换**。
    /// 采样里的 `xyzwpr_f2` 若是工具点而不是法兰，就靠它把两边对到同一坐标系。
    tool: Option<Pose>,
    json: bool,
}

/// `rgx kin selrate --samples <jsonl> --model <label|def> [--convention <json>]`
pub fn run(args: &[&str]) -> ExitCode {
    let mut opts = Opts {
        samples: None,
        model: None,
        convention: None,
        joint_tol_deg: 1.0,
        pos_tol_mm: 1.0,
        min_rate: 1.0,
        max_seeds: None,
        branch_seed: false,
        tie_break: TieBreak::Neutral,
        model_tol_mm: 0.05,
        tool: None,
        json: false,
    };
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--samples" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.samples = Some(v.to_string()),
                    None => {
                        eprintln!("--samples needs a JSONL path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.model = Some(v.to_string()),
                    None => {
                        eprintln!("--model needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--convention" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.convention = Some(v.to_string()),
                    None => {
                        eprintln!("--convention needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--joint-tol" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => opts.joint_tol_deg = v,
                    None => {
                        eprintln!("--joint-tol needs degrees");
                        return ExitCode::from(2);
                    }
                }
            }
            "--pos-tol" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => opts.pos_tol_mm = v,
                    None => {
                        eprintln!("--pos-tol needs mm");
                        return ExitCode::from(2);
                    }
                }
            }
            "--min-rate" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => opts.min_rate = v,
                    None => {
                        eprintln!("--min-rate needs a ratio in [0,1]");
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-seeds" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => opts.max_seeds = Some(v.max(1)),
                    None => {
                        eprintln!("--max-seeds needs a positive integer");
                        return ExitCode::from(2);
                    }
                }
            }
            "--branch-seed" => opts.branch_seed = true,
            "--tie-break" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match TieBreak::parse(v) {
                        Some(t) => opts.tie_break = t,
                        None => {
                            eprintln!("--tie-break needs neutral | min-abs, got '{v}'");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--tie-break needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model-tol-mm" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => opts.model_tol_mm = v,
                    None => {
                        eprintln!("--model-tol-mm needs mm");
                        return ExitCode::from(2);
                    }
                }
            }
            "--tool" => {
                i += 1;
                match args.get(i) {
                    Some(v) => {
                        let spec = v.to_string();
                        match crate::parse_tool_transform(&spec) {
                            Ok(t) => opts.tool = Some(t),
                            Err(e) => {
                                eprintln!("{e}");
                                return ExitCode::from(2);
                            }
                        }
                    }
                    None => {
                        eprintln!("--tool needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => opts.json = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let (Some(samples_path), Some(model_spec)) = (opts.samples.clone(), opts.model.clone()) else {
        eprintln!("{USAGE}");
        eprintln!("rgx kin selrate 需要 --samples 与 --model");
        return ExitCode::from(2);
    };

    let model: RobotModel = match crate::kin_resolve_model(&model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let (conv, conv_src, conv_note) = match opts.convention.as_deref() {
        Some(p) => {
            let text = match std::fs::read_to_string(p) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {p}: {e}");
                    return ExitCode::from(2);
                }
            };
            match ConfigConvention::from_json(&text) {
                Ok(c) => {
                    let note = if c.synthetic {
                        "约定文件未标 calibrated ⇒ 未与 ROBOGUIDE 对拍".to_string()
                    } else {
                        "约定文件标了 calibrated（仍需用采样数据复核）".to_string()
                    };
                    (c, p.to_string(), Some(note))
                }
                Err(e) => {
                    eprintln!("INVALID {p}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        None => (
            ConfigConvention::synthetic_default(),
            "synthetic_default".to_string(),
            Some("用合成约定（未与 ROBOGUIDE 对拍）⇒ 结论只在本约定下成立".to_string()),
        ),
    };

    let samples = match load_samples(Path::new(&samples_path)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if samples.is_empty() {
        eprintln!("{samples_path}: no samples");
        return ExitCode::from(2);
    }

    let mut rows: Vec<Row> = Vec::with_capacity(samples.len());
    for s in &samples {
        rows.push(evaluate(&model, &conv, s, &opts));
    }
    let found = rows.iter().filter(|r| r.found).count();
    let matched = rows
        .iter()
        .filter(|r| {
            r.found
                && r.joint_err_deg
                    .map(|e| e <= opts.joint_tol_deg)
                    .unwrap_or(false)
                && r.pos_err_mm.map(|e| e <= opts.pos_tol_mm).unwrap_or(false)
        })
        .count();
    let total = rows.len();
    let rate = matched as f64 / total as f64;

    // ── 分诊汇总（11-28 加）────────────────────────────────────────────
    // 模型自检：教点关节角喂进我们的 FK，能不能复现教点的笛卡尔位姿？
    // 不能 ⇒ 关节级比较（一致率）**不可解释**，别把它当成选解能力的分数。
    let model_known = rows.iter().filter(|r| r.model_pos_err_mm.is_some()).count();
    let model_ok = rows
        .iter()
        .filter(|r| {
            r.model_pos_err_mm
                .map(|e| e <= opts.model_tol_mm)
                .unwrap_or(false)
        })
        .count();
    // 择一质量：分两层报。
    // - `tiebreak_*`：**模型无关**——支里有解的行里，我们选的是不是离真值最近的那个
    //   （这是择一规则本身的质量，不受 FK 模型对错影响）；
    // - `selection_*`：再叠加「模型自检过门」——这时关节级比较才有意义。
    let tiebreak_total = rows.iter().filter(|r| r.found).count();
    let tiebreak_hits = rows
        .iter()
        .filter(|r| r.found && r.selected_is_oracle == Some(true))
        .count();
    let selection_total = rows
        .iter()
        .filter(|r| {
            r.model_pos_err_mm
                .map(|e| e <= opts.model_tol_mm)
                .unwrap_or(false)
                && r.found
        })
        .count();
    let selection_hits = rows
        .iter()
        .filter(|r| {
            r.model_pos_err_mm
                .map(|e| e <= opts.model_tol_mm)
                .unwrap_or(false)
                && r.found
                && r.selected_is_oracle == Some(true)
        })
        .count();
    let mut diagnosis_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows {
        *diagnosis_counts.entry(r.diagnosis).or_insert(0) += 1;
    }
    // 支内候选解的规模（择一的作用域）：中位数与最大值。
    let mut cand: Vec<usize> = rows
        .iter()
        .map(|r| r.candidates)
        .filter(|c| *c > 0)
        .collect();
    cand.sort_unstable();
    let cand_median = cand.get(cand.len() / 2).copied().unwrap_or(0);
    let cand_max = cand.last().copied().unwrap_or(0);
    // 择一损失（无阈值指标）：我们选中的解比支内最优解差多少度。
    let gains: Vec<f64> = rows.iter().filter_map(|r| r.tiebreak_gain_deg).collect();
    let gain_mean = if gains.is_empty() {
        0.0
    } else {
        gains.iter().sum::<f64>() / gains.len() as f64
    };
    let gain_max = gains.iter().copied().fold(0.0_f64, f64::max);
    // 支内最优解离真值多远（模型好时应该很小；很大 ⇒ 支里根本没有像样的解）。
    let mut oracle_errs: Vec<f64> = rows.iter().filter_map(|r| r.oracle_joint_err_deg).collect();
    oracle_errs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let oracle_min = oracle_errs.first().copied().unwrap_or(0.0);
    let oracle_median = oracle_errs
        .get(oracle_errs.len() / 2)
        .copied()
        .unwrap_or(0.0);
    let oracle_max = oracle_errs.last().copied().unwrap_or(0.0);

    if opts.json {
        // 逐条记录先单独构造：json! 宏的递归深度有限，行内字段变多后必须拆出来。
        let row_json: Vec<serde_json::Value> = rows
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.id,
                    "found": r.found,
                    "joint_err_deg": r.joint_err_deg,
                    "pos_err_mm": r.pos_err_mm,
                    "ori_err_deg": r.ori_err_deg,
                    "selected_joints": r.selected,
                    "model_pos_err_mm": r.model_pos_err_mm,
                    "model_ori_err_deg": r.model_ori_err_deg,
                    "candidates": r.candidates,
                    "oracle_joint_err_deg": r.oracle_joint_err_deg,
                    "selected_is_oracle": r.selected_is_oracle,
                    "tiebreak_gain_deg": r.tiebreak_gain_deg,
                    "diagnosis": r.diagnosis,
                    "note": r.note,
                })
            })
            .collect();
        let out = serde_json::json!({
            "samples": total,
            "model": model.name,
            "convention_source": conv_src,
            "convention_synthetic": conv.synthetic,
            "convention": conv.describe(),
            "joint_tol_deg": opts.joint_tol_deg,
            "pos_tol_mm": opts.pos_tol_mm,
            "model_tol_mm": opts.model_tol_mm,
            "tool": opts.tool.map(|t| serde_json::json!({
                "xyz": [t.x, t.y, t.z],
                "wpr": [t.w, t.p, t.r],
            })),
            "tie_break": opts.tie_break.as_str(),
            "found_in_branch": found,
            "matched": matched,
            "rate": rate,
            "min_rate": opts.min_rate,
            "branch_seed": opts.branch_seed,
            "max_seeds": opts.max_seeds,
            "pass": rate >= opts.min_rate,
            "model_known": model_known,
            "model_ok": model_ok,
            "model_gate_pass": model_known > 0 && model_ok == model_known,
            "tiebreak_total": tiebreak_total,
            "tiebreak_hits": tiebreak_hits,
            "tiebreak_rate": if tiebreak_total == 0 {
                0.0
            } else {
                tiebreak_hits as f64 / tiebreak_total as f64
            },
            "tiebreak_gain_mean_deg": gain_mean,
            "tiebreak_gain_max_deg": gain_max,
            "oracle_joint_err_min_deg": oracle_min,
            "oracle_joint_err_median_deg": oracle_median,
            "oracle_joint_err_max_deg": oracle_max,
            "selection_total": selection_total,
            "selection_hits": selection_hits,
            "selection_rate": if selection_total == 0 {
                0.0
            } else {
                selection_hits as f64 / selection_total as f64
            },
            "candidates_median": cand_median,
            "candidates_max": cand_max,
            "diagnosis_counts": diagnosis_counts,
            "rows": row_json,
            "notes": [
                "选支一致 = 请求的支里找到解；关节一致 = 选中解与教点关节角的逐轴差在容差内",
                "model_pos_err_mm = 教点关节角喂进我们 FK 与教点笛卡尔位姿的差；超过 model_tol_mm ⇒ 这一行算「模型错」，关节级一致率对它不可解释",
                "oracle_joint_err_deg = 支内离真值最近的解能差多少（择一质量的上界）；selected_is_oracle = 我们有没有挑中它",
                "tiebreak_rate = 模型无关的择一命中率（支里有解的行里，挑中离真值最近那个的比例）",
                "tiebreak_gain_deg = 我们选中的解比支内最优解差多少度（0 = 没损失；并列也算 0）——无阈值的择一质量指标",
                "oracle_joint_err_* = 支内最优解离真值多远；很大 ⇒ 支里根本没有像样的解（先查模型，别怪择一）",
                "diagnosis 分诊：model=模型错 / branch_miss=支里没解（约定或 IK 完备性）/ selection=择一挑错 / mismatch=模型对但仍不一致 / unreachable=IK 无解 / ok",
                "FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 偏差只在这套运动学下成立",
            ],
        });
        println!("{out}");
    } else {
        println!(
            "selrate: model={} samples={} convention={}",
            model.name, total, conv_src
        );
        println!("  约定：{}", conv.describe());
        println!(
            "  选支命中 {}/{}；关节一致 {}/{}（{:.1}%）",
            found,
            total,
            matched,
            total,
            rate * 100.0
        );
        println!(
            "  择一：命中 {}/{}（{:.1}%，模型无关）；相对支内最优平均损失 {:.4}°、最大 {:.4}°",
            tiebreak_hits,
            tiebreak_total,
            if tiebreak_total == 0 {
                0.0
            } else {
                tiebreak_hits as f64 / tiebreak_total as f64 * 100.0
            },
            gain_mean,
            gain_max
        );
        println!(
            "  支内最优解离真值：最小 {:.2}°、中位 {:.2}°、最大 {:.2}°（很大 ⇒ 支里没像样的解）",
            oracle_min, oracle_median, oracle_max
        );
        println!(
            "  分诊：模型自检 {}/{} 行过门（≤{}mm）；模型过门后的择一 {}/{}",
            model_ok, model_known, opts.model_tol_mm, selection_hits, selection_total
        );
        println!(
            "  病因分布：{}",
            diagnosis_counts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" / ")
        );
        if model_known > 0 && model_ok < model_known {
            println!(
                "  ⚠ 模型自检没过门：{}/{} 行的 FK 复现不了教点位姿 ⇒ 关节级一致率对这几行**不可解释**（先修模型，别归咎选解）",
                model_known - model_ok,
                model_known
            );
        }
        let bad: Vec<&Row> = rows
            .iter()
            .filter(|r| {
                !r.found
                    || r.joint_err_deg
                        .map(|e| e > opts.joint_tol_deg)
                        .unwrap_or(true)
                    || r.pos_err_mm.map(|e| e > opts.pos_tol_mm).unwrap_or(true)
            })
            .collect();
        for r in bad.iter().take(10) {
            println!(
                "  {}: found={} joint_err={} pos_err={} model_err={} oracle={} [{}] {}",
                r.id,
                r.found,
                r.joint_err_deg
                    .map(|e| format!("{e:.3}°"))
                    .unwrap_or_else(|| "-".into()),
                r.pos_err_mm
                    .map(|e| format!("{e:.3}mm"))
                    .unwrap_or_else(|| "-".into()),
                r.model_pos_err_mm
                    .map(|e| format!("{e:.3}mm"))
                    .unwrap_or_else(|| "-".into()),
                r.oracle_joint_err_deg
                    .map(|e| format!("{e:.3}°"))
                    .unwrap_or_else(|| "-".into()),
                r.diagnosis,
                r.note.as_deref().unwrap_or("")
            );
        }
        if bad.len() > 10 {
            println!("  … 另有 {} 条未通过", bad.len() - 10);
        }
        if let Some(note) = &conv_note {
            println!("note: {note}");
        }
        println!("note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 偏差只在这套运动学下成立");
    }

    if rate >= opts.min_rate {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

const USAGE: &str = "usage: rgx kin selrate --samples <jsonl> --model <label|def> \
    [--convention <json>] [--joint-tol deg] [--pos-tol mm] [--min-rate ratio]     [--max-seeds n] [--branch-seed] [--tie-break neutral|min-abs]     [--model-tol-mm mm] [--tool <json>] [--json]";

/// 读样本 JSONL：每行至少要有 `j_deg`[6] 与 `cfg`；`xyzwpr_f2` 可选（有它才做笛卡尔 IK）。
fn load_samples(path: &Path) -> Result<Vec<Sample>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut out = Vec::new();
    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)
            .map_err(|e| format!("{}:{}: not JSON: {e}", path.display(), lineno + 1))?;
        let j: Vec<f64> = v
            .get("j_deg")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|n| n.as_f64()).collect())
            .ok_or_else(|| format!("{}:{}: needs j_deg", path.display(), lineno + 1))?;
        if j.len() != 6 {
            return Err(format!(
                "{}:{}: j_deg must have 6 numbers, got {}",
                path.display(),
                lineno + 1,
                j.len()
            ));
        }
        let cfg_text = v
            .get("cfg")
            .and_then(|x| x.as_str())
            .ok_or_else(|| format!("{}:{}: needs cfg", path.display(), lineno + 1))?;
        let config = RobotConfig::parse(cfg_text).map_err(|e| {
            format!(
                "{}:{}: bad cfg '{cfg_text}': {e}",
                path.display(),
                lineno + 1
            )
        })?;
        let target = v.get("xyzwpr_f2").and_then(|x| x.as_array()).and_then(|a| {
            if a.len() == 6 {
                let n: Vec<f64> = a.iter().filter_map(|x| x.as_f64()).collect();
                if n.len() == 6 {
                    Some(Pose::new(n[0], n[1], n[2], n[3], n[4], n[5]))
                } else {
                    None
                }
            } else {
                None
            }
        });
        out.push(Sample {
            id: v
                .get("id")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("line{}", lineno + 1)),
            joints: [j[0], j[1], j[2], j[3], j[4], j[5]],
            target,
            config,
        });
    }
    Ok(out)
}

/// 一条样本的评估。
fn evaluate(model: &RobotModel, conv: &ConfigConvention, s: &Sample, opts: &Opts) -> Row {
    // 工具偏置：采样里的 `xyzwpr_f2` 是**实测 TCP**，我们的 FK 给的是**法兰**。
    // 带工具变换时：实测 = 法兰 ∘ T ⇒ 法兰 = 实测 ∘ T⁻¹（IK 的目标），自检也拿实测比。
    // 不带工具变换时两者就是同一个点。
    let tool = opts.tool;
    let (target_flange, measured) = match s.target {
        Some(p) => {
            let flange = match tool {
                Some(t) => rgx_kin::pose::compose(&p, &rgx_kin::pose::inverse(&t)),
                None => p,
            };
            (Some(flange), Some(p))
        }
        None => (None, None),
    };
    // 目标位姿（法兰）：优先教点笛卡尔换算；没有就用教点关节角 FK 出来（此时等价于「自身可达」）
    let target = match target_flange {
        Some(p) => p,
        None => match rgx_kin::fk::forward(model, &s.joints) {
            Ok(c) => c.tcp_pose(),
            Err(e) => {
                return Row {
                    id: s.id.clone(),
                    found: false,
                    selected: None,
                    joint_err_deg: None,
                    pos_err_mm: None,
                    ori_err_deg: None,
                    note: Some(format!("FK failed: {e}")),
                    model_pos_err_mm: None,
                    model_ori_err_deg: None,
                    candidates: 0,
                    oracle_joint_err_deg: None,
                    selected_is_oracle: None,
                    tiebreak_gain_deg: None,
                    diagnosis: "unreachable",
                };
            }
        },
    };
    // **模型自检**：教点关节角喂进我们的 FK，能不能复现教点的笛卡尔位姿？
    // 不能 ⇒ 关节级比较（一致率）在这行上不可解释（先修模型，别归咎选解）。
    let (model_pos_err_mm, model_ori_err_deg) =
        match (rgx_kin::fk::forward(model, &s.joints), measured) {
            (Ok(chain), Some(meas)) => {
                let flange = chain.tcp_pose();
                let predicted = match tool {
                    Some(t) => rgx_kin::pose::compose(&flange, &t),
                    None => flange,
                };
                let d = ((predicted.x - meas.x).powi(2)
                    + (predicted.y - meas.y).powi(2)
                    + (predicted.z - meas.z).powi(2))
                .sqrt();
                (
                    Some(d),
                    Some(rgx_kin::pose::rotation_angle_deg(&predicted, &meas)),
                )
            }
            _ => (None, None),
        };
    let model_ok = model_pos_err_mm
        .map(|e| e <= opts.model_tol_mm)
        .unwrap_or(false);
    let mut ik_opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = opts.max_seeds {
        ik_opts.max_seeds = n;
    }
    if opts.branch_seed {
        // 按支造一颗种子：网格种子太少时够不到目标支（多解机器的常见病因）。
        // 但它会改变落到哪个解族 ⇒ 显式开关，让采集侧能与默认口径 A/B 对比。
        let (seed, _notes) = conv.seed_for_branch(&s.config);
        ik_opts.extra_seeds = vec![seed];
    }
    let sols = match rgx_kin::ik::solve(model, &target, &ik_opts) {
        Ok(s) => s,
        Err(e) => {
            return Row {
                id: s.id.clone(),
                found: false,
                selected: None,
                joint_err_deg: None,
                pos_err_mm: None,
                ori_err_deg: None,
                note: Some(format!("IK failed: {e}")),
                model_pos_err_mm,
                model_ori_err_deg,
                candidates: 0,
                oracle_joint_err_deg: None,
                selected_is_oracle: None,
                tiebreak_gain_deg: None,
                diagnosis: if model_ok { "unreachable" } else { "model" },
            };
        }
    };
    let sel = select_by_branch_with(&sols, &s.config, conv, opts.tie_break);
    let Some(sol) = sel.selected() else {
        let others: Vec<String> = sel
            .other_branches
            .iter()
            .map(|(_, c)| c.to_string_canonical())
            .collect();
        return Row {
            id: s.id.clone(),
            found: false,
            selected: None,
            joint_err_deg: None,
            pos_err_mm: None,
            ori_err_deg: None,
            note: Some(format!(
                "该支里没有解；解出的支：{}",
                if others.is_empty() {
                    "（无解）".to_string()
                } else {
                    others.join("、")
                }
            )),
            model_pos_err_mm,
            model_ori_err_deg,
            candidates: 0,
            oracle_joint_err_deg: None,
            selected_is_oracle: None,
            tiebreak_gain_deg: None,
            diagnosis: if model_ok { "branch_miss" } else { "model" },
        };
    };
    // 关节差：归一化到 (−180,180] 后逐轴比
    let joint_err = max_axis_diff_deg(&sol.joints, &s.joints);
    // 位置/姿态差：选中解的 FK vs 教点笛卡尔位姿
    let (pos_err, ori_err) = match rgx_kin::fk::forward(model, &sol.joints) {
        Ok(chain) => {
            let tcp = chain.tcp_pose();
            let d = ((tcp.x - target.x).powi(2)
                + (tcp.y - target.y).powi(2)
                + (tcp.z - target.z).powi(2))
            .sqrt();
            (
                Some(d),
                Some(rgx_kin::pose::rotation_angle_deg(&tcp, &target)),
            )
        }
        Err(_) => (None, None),
    };
    // **oracle**：支内离真值最近的那个解 —— 择一质量的上界（与模型误差无关地可比）。
    // 注意：判「有没有挑中它」要比**关节向量本身**（而不是比到真值的距离）——
    // 两个候选到真值可能一样远（模型错时常见 180°），那种并列不算挑错。
    let oracle = sel
        .in_branch
        .iter()
        .min_by(|a, b| {
            let da = max_axis_diff_deg(&a.joints, &s.joints);
            let db = max_axis_diff_deg(&b.joints, &s.joints);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| (max_axis_diff_deg(&c.joints, &s.joints), c.joints));
    let oracle_joint_err_deg = oracle.as_ref().map(|(e, _)| *e);
    let selected_is_oracle = oracle.map(|(_, oj)| max_axis_diff_deg(&sol.joints, &oj) <= 1e-6);
    // 择一损失：与支内最优解的距离差（0 = 没损失；并列也算 0）。
    let tiebreak_gain_deg = oracle_joint_err_deg.map(|o| (joint_err - o).max(0.0));
    let diagnosis = if !model_ok {
        "model"
    } else if selected_is_oracle == Some(false) {
        "selection"
    } else if joint_err > opts.joint_tol_deg {
        "mismatch"
    } else {
        "ok"
    };
    Row {
        id: s.id.clone(),
        found: true,
        selected: Some(sol.joints),
        joint_err_deg: Some(joint_err),
        pos_err_mm: pos_err,
        ori_err_deg: ori_err,
        note: None,
        model_pos_err_mm,
        model_ori_err_deg,
        candidates: sel.in_branch.len(),
        oracle_joint_err_deg,
        selected_is_oracle,
        tiebreak_gain_deg,
        diagnosis,
    }
}

/// 逐轴差的最大值（度，归一化到 (−180,180] 后比）。
fn max_axis_diff_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| (rgx_kin::normalize_deg(a[i]) - rgx_kin::normalize_deg(b[i])).abs())
        .fold(0.0_f64, f64::max)
}
