//! `rgx reach`：可达性检查（G2.2 我方侧）。
//!
//! 两种输入：
//! - `<program.ls>`：把程序里 `/POS` 段的**笛卡尔点**逐个当目标（关节表示的点直接算可达，
//!   不经过 IK）。带非零 `UF/UT` 的位置需配 `--frames <file>` 换算到基座系，否则按
//!   原始 XYZWPR 求解（与 `rgx check` 同一帧表语义）。
//! - `--poses x,y,z,w,p,r[;x,y,z,w,p,r...]`：直接给点位（脚本/CI 用）。
//!
//! 输出：可达率 + 逐点结论（不可达点带最好残差）；`--json` 给机器读。
//! 判据口径见 `crates/rgx-kin/src/reach.rs` 模块注释：**可达 ≠ 能安全执行**（本体碰撞要另跑
//! `rgx selfcheck`）。

use std::path::Path;
use std::process::ExitCode;

use rgx_kin::model::RobotModel;
use rgx_kin::pose::Pose;
use rgx_kin::reach::{ReachOptions, ReachVerdict, check_points};

/// 把限位表灌进检查选项。
///
/// 找不到机型时的失败是**硬失败**：不回落成「不限位」——那会把「没查」说成「能到」。
/// 返回 `Ok(Some(source))` = 用上了表内限位（source 是表里的出处注记）。
pub(crate) fn apply_limits(
    options: &mut ReachOptions,
    model: &RobotModel,
    limits_path: Option<&str>,
) -> Result<Option<String>, String> {
    let Some(path) = limits_path else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let table = rgx_kin::limits::LimitTable::from_json(&text)
        .map_err(|e| format!("INVALID {path}: {e}"))?;
    match table.get(&model.name) {
        Ok(limits) => {
            options.ik.limits = Some(limits.as_ik_limits());
            // 耦合限位（如 J2+J3 窗口）：与单轴限位同源同表，一并进了 ReachOptions。
            // 无条目 ⇒ 空切片（不是错误）；归一撞名 ⇒ 硬失败。
            let couplings = table
                .couplings(&model.name)
                .map_err(|e| format!("{e}\n  表内机型：{:?}", table.model_names()))?
                .to_vec();
            options.couplings = couplings;
            options.acceptance = table
                .acceptance(&model.name)
                .map_err(|e| format!("{e}\n  表内机型：{:?}", table.model_names()))?
                .cloned();
            let src = if limits.source.is_empty() {
                "无出处注记".to_string()
            } else {
                limits.source.clone()
            };
            Ok(Some(src))
        }
        Err(e) => Err(format!("{e}\n  表内机型：{:?}", table.model_names())),
    }
}

/// `rgx reach <program.ls> [--model M] [--poses ...] [--keep-solutions n] [--limits-file <json>] [--frames <file>] [--json]`
pub fn run(spec: Option<&Path>, args: &[&str]) -> ExitCode {
    let mut model_spec: Option<&str> = None;
    let mut poses_arg: Option<&str> = None;
    let mut limits_path: Option<&str> = None;
    let mut frames_path: Option<&str> = None;
    let mut keep = 1usize;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(v) => model_spec = Some(v),
                    None => {
                        eprintln!("--model needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--poses" => {
                i += 1;
                match args.get(i) {
                    Some(v) => poses_arg = Some(v),
                    None => {
                        eprintln!("--poses needs 'x,y,z,w,p,r;x,y,z,w,p,r;...'");
                        return ExitCode::from(2);
                    }
                }
            }
            "--keep-solutions" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<usize>().ok()) {
                    Some(v) => keep = v.max(1),
                    None => {
                        eprintln!("--keep-solutions needs a positive integer");
                        return ExitCode::from(2);
                    }
                }
            }
            "--limits-file" => {
                i += 1;
                match args.get(i) {
                    Some(v) => limits_path = Some(v),
                    None => {
                        eprintln!("--limits-file needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--frames" => {
                i += 1;
                match args.get(i) {
                    Some(v) => frames_path = Some(v),
                    None => {
                        eprintln!("--frames needs a path (.va text or .json)");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx reach <program.ls> [--model <label|def>] [--frames <file>] [--limits-file <json>] [--json]\n       \
                     rgx reach --poses 'x,y,z,w,p,r;...' --model <label|def> [--keep-solutions n] [--limits-file <json>] [--json]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(model_spec) = model_spec else {
        eprintln!("rgx reach 需要 --model（要用 IK 判可达）");
        return ExitCode::from(2);
    };
    let model = match crate::kin_resolve_model(model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // 帧表：非零 UF/UT 的位姿要换算到基座系（语义来自控制器 A/B 实测；
    // 与 `rgx check --frames` 共用同一解析器与同一口径）。坏文件是输入错 ⇒ exit 2。
    let frames = match frames_path {
        Some(path) => match crate::load_frames(Path::new(path)) {
            Ok(fs) => Some(fs),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    // 收集点位
    let mut points: Vec<(String, Pose)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if let Some(poses) = poses_arg {
        for (idx, chunk) in poses
            .split(';')
            .filter(|s| !s.trim().is_empty())
            .enumerate()
        {
            let nums = match parse_six(chunk) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("#{idx}: {e}");
                    return ExitCode::FAILURE;
                }
            };
            points.push((
                format!("#{idx}"),
                Pose::new(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]),
            ));
        }
    }
    if let Some(path) = spec {
        // 取点口径与 `rgx check` 共用（program::ls_targets_with_prs_and_frames）：
        // 关节表示的点用 FK 反算位姿当目标（等价于「这个点自身可达」）；带 `--frames`
        // 时非零 UF/UT 的笛卡尔点按帧表换算到基座系（无 `--frames` 时原样返回）。
        match crate::program::ls_targets_with_prs_and_frames(path, &model, None, frames.as_ref()) {
            Ok(res) => {
                points.extend(res.points);
                notes.extend(res.notes);
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    }
    if points.is_empty() {
        eprintln!("没有可检查的笛卡尔点位（程序里可能全是关节表示）");
        return ExitCode::FAILURE;
    }

    let mut options = ReachOptions {
        keep_solutions: keep,
        ..ReachOptions::default()
    };
    match apply_limits(&mut options, &model, limits_path) {
        Ok(Some(src)) => {
            // `--json` 时这条只能走 stderr：往 stdout 打一行人读文本会让 JSON 解析直接失败
            // （2026-12-08 planner 实查；自动对拍脚本就是这么被坑的）。
            if json {
                eprintln!("limits: 机型 {} 用表内限位（{src}）", model.name);
            } else {
                println!("limits: 机型 {} 用表内限位（{src}）", model.name);
            }
        }
        Ok(None) => {}
        Err(e) => {
            // 明确失败，不回落成「不限位」——那会把「没查」说成「能到」
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    }
    // 帧表应用/缺表说明：`--json` 时只能走 stderr（保持 stdout 是单个纯 JSON）。
    for note in &notes {
        if json {
            eprintln!("note: {note}");
        } else {
            println!("note: {note}");
        }
    }
    let report = check_points(&model, &points, &options);

    if json {
        let out = serde_json::json!({
            "model": model.name,
            "points": report.points.iter().map(|p| {
                // `verdict` 必须是**显式字符串**：只给 `reachable` 布尔的话，
                // 「够得着但所有解都超限位」与「FK 本身失败」在 JSON 里长得一样
                // （前者曾是 NaN、后者是 INFINITY，序列化后都是 null）⇒ 机器分不出原因。
                let (verdict, reachable, joints, best_pos, best_ori) = match &p.verdict {
                    ReachVerdict::Reachable { solutions } => (
                        "reachable",
                        true,
                        solutions.first().map(|s| s.joints).map(|j| j.to_vec()),
                        Some(0.0),
                        Some(0.0),
                    ),
                    ReachVerdict::Unreachable { best_pos_mm, best_ori_deg } => {
                        // 无穷大 = FK 本身失败（模型侧问题），与「差得远」分开
                        if best_pos_mm.is_finite() {
                            ("unreachable", false, None, Some(*best_pos_mm), Some(*best_ori_deg))
                        } else {
                            ("fk_error", false, None, None, None)
                        }
                    }
                    ReachVerdict::OutsideLimits { .. } => {
                        ("outside_limits", false, None, None, None)
                    }
                };
                serde_json::json!({
                    "label": p.label,
                    "target": {"x": p.target.x, "y": p.target.y, "z": p.target.z,
                               "w": p.target.w, "p": p.target.p, "r": p.target.r},
                    "verdict": verdict,
                    "reachable": reachable,
                    "joints": joints,
                    "best_pos_mm": best_pos,
                    "best_ori_deg": best_ori,
                })
            }).collect::<Vec<_>>(),
            "reachable": report.reachable(),
            "unreachable": report.unreachable(),
            "ratio": report.ratio(),
            "calibrated": false,
            "limits_applied": options.ik.limits.is_some(),
            "couplings_applied": !options.couplings.is_empty(),
            "acceptance_applied": options.acceptance.is_some(),
        });
        println!("{out}");
    } else {
        println!("reach: model={} {}", model.name, report);
        for p in &report.points {
            match &p.verdict {
                ReachVerdict::Reachable { solutions } => {
                    let j = solutions
                        .first()
                        .map(|s| {
                            let v: Vec<String> =
                                s.joints.iter().map(|x| format!("{x:.1}")).collect();
                            v.join(",")
                        })
                        .unwrap_or_default();
                    // IK 输出已归一化到 (-180,180]（多圈解在真机上与单圈等价），
                    // 所以这里不会出现「11858°」那类解；「够得着但解不合法」
                    // 由 LIMIT 档（关节限位）承担。
                    println!("  OK   {:<8} joints=[{j}]", p.label);
                }
                ReachVerdict::OutsideLimits { solutions_found } => {
                    println!(
                        "  LIMIT {:<7} 位姿够得着，但 {solutions_found} 个解都超出关节限位",
                        p.label
                    );
                }
                ReachVerdict::Unreachable {
                    best_pos_mm,
                    best_ori_deg,
                } => {
                    if !best_pos_mm.is_finite() {
                        println!("  ERR  {:<8} FK 失败（机型未校准，不是几何问题）", p.label);
                    } else {
                        println!(
                            "  FAIL {:<8} 最好残差 {best_pos_mm:.2}mm / {best_ori_deg:.2}deg",
                            p.label
                        );
                    }
                }
            }
        }
        println!(
            "  note: 可达 ≠ 能安全执行（本体/工位碰撞另跑 rgx selfcheck）；FK 未校准（issue #2 S4）"
        );
    }

    if report.unreachable() > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn parse_six(spec: &str) -> Result<[f64; 6], String> {
    let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
    if parts.len() != 6 {
        return Err(format!(
            "needs 6 numbers (x,y,z,w,p,r), got {}",
            parts.len()
        ));
    }
    const FIELDS: [&str; 6] = ["x", "y", "z", "w", "p", "r"];
    let mut out = [0.0f64; 6];
    for (i, p) in parts.iter().enumerate() {
        let v = p.parse::<f64>().map_err(|_| format!("bad number '{p}'"))?;
        if !v.is_finite() {
            return Err(format!(
                "field {} ({}): non-finite number '{p}'（NaN/Inf 不允许）",
                i + 1,
                FIELDS[i]
            ));
        }
        out[i] = v;
    }
    Ok(out)
}
