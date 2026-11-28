//! `rgx kin selrate`：IK 选解一致率（G3.1 的分母）。
//!
//! 口径：拿 S4 采到的 **(教点关节角, 教点笛卡尔位姿, 控制器构型串)** 三元组当监督信号：
//!
//! 1. 用**教点笛卡尔位姿**做 IK（解出全部收敛解）；
//! 2. 用**约定**把每个解推成构型，按**解支**筛出控制器那一支 ⇒ 我们的选支结果；
//! 3. 比对两件事：
//!    - **选支一致**：请求的支里有没有解（没有 ⇒ 选错支或不可达）；
//!    - **关节一致**：选中的解与**教点关节角**的差（归一化到 (−180,180] 后逐轴比）。
//!
//! 输出：总体一致率 + 逐条记录（命中/未命中 + 差值）；`--json` 给机器读。
//! **未校准的东西自带标记**：约定是合成值或某几个字母未辨识时，输出里点名。

use std::path::Path;
use std::process::ExitCode;

use rgx_kin::config::{ConfigConvention, RobotConfig, select_by_branch};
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
        rows.push(evaluate(&model, &conv, s, opts.branch_seed, opts.max_seeds));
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

    if opts.json {
        let out = serde_json::json!({
            "samples": total,
            "model": model.name,
            "convention_source": conv_src,
            "convention_synthetic": conv.synthetic,
            "convention": conv.describe(),
            "joint_tol_deg": opts.joint_tol_deg,
            "pos_tol_mm": opts.pos_tol_mm,
            "found_in_branch": found,
            "matched": matched,
            "rate": rate,
            "min_rate": opts.min_rate,
            "branch_seed": opts.branch_seed,
            "max_seeds": opts.max_seeds,
            "pass": rate >= opts.min_rate,
            "rows": rows.iter().map(|r| serde_json::json!({
                "id": r.id,
                "found": r.found,
                "joint_err_deg": r.joint_err_deg,
                "pos_err_mm": r.pos_err_mm,
                "ori_err_deg": r.ori_err_deg,
                "selected_joints": r.selected,
                "note": r.note,
            })).collect::<Vec<_>>(),
            "notes": [
                "选支一致 = 请求的支里找到解；关节一致 = 选中解与教点关节角的逐轴差在容差内",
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
                "  {}: found={} joint_err={} pos_err={} {}",
                r.id,
                r.found,
                r.joint_err_deg
                    .map(|e| format!("{e:.3}°"))
                    .unwrap_or_else(|| "-".into()),
                r.pos_err_mm
                    .map(|e| format!("{e:.3}mm"))
                    .unwrap_or_else(|| "-".into()),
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
    [--convention <json>] [--joint-tol deg] [--pos-tol mm] [--min-rate ratio]     [--max-seeds n] [--branch-seed] [--json]";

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
fn evaluate(
    model: &RobotModel,
    conv: &ConfigConvention,
    s: &Sample,
    branch_seed: bool,
    max_seeds: Option<usize>,
) -> Row {
    // 目标位姿：优先教点笛卡尔；没有就用教点关节角 FK 出来（此时等价于「自身可达」）
    let target = match s.target {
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
                };
            }
        },
    };
    let mut opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = max_seeds {
        opts.max_seeds = n;
    }
    if branch_seed {
        // 按支造一颗种子：网格种子太少时够不到目标支（多解机器的常见病因）。
        // 但它会改变落到哪个解族 ⇒ 显式开关，让采集侧能与默认口径 A/B 对比。
        let (seed, _notes) = conv.seed_for_branch(&s.config);
        opts.extra_seeds = vec![seed];
    }
    let sols = match rgx_kin::ik::solve(model, &target, &opts) {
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
            };
        }
    };
    let sel = select_by_branch(&sols, &s.config, conv);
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
        };
    };
    // 关节差：归一化到 (−180,180] 后逐轴比
    let joint_err = (0..6)
        .map(|i| {
            (rgx_kin::normalize_deg(sol.joints[i]) - rgx_kin::normalize_deg(s.joints[i])).abs()
        })
        .fold(0.0_f64, f64::max);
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
    Row {
        id: s.id.clone(),
        found: true,
        selected: Some(sol.joints),
        joint_err_deg: Some(joint_err),
        pos_err_mm: pos_err,
        ori_err_deg: ori_err,
        note: None,
    }
}
