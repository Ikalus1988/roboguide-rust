//! `rgx reach`：可达性检查（G2.2 我方侧）。
//!
//! 两种输入：
//! - `<program.ls>`：把程序里 `/POS` 段的**笛卡尔点**逐个当目标（关节表示的点直接算可达，
//!   不经过 IK）。
//! - `--poses x,y,z,w,p,r[;x,y,z,w,p,r...]`：直接给点位（脚本/CI 用）。
//!
//! 输出：可达率 + 逐点结论（不可达点带最好残差）；`--json` 给机器读。
//! 判据口径见 `crates/rgx-kin/src/reach.rs` 模块注释：**可达 ≠ 能安全执行**（本体碰撞要另跑
//! `rgx selfcheck`）。

use std::path::Path;
use std::process::ExitCode;

use rgx_kin::pose::Pose;
use rgx_kin::reach::{ReachOptions, ReachVerdict, check_points};

/// `rgx reach <program.ls> [--model M] [--poses ...] [--keep-solutions n] [--limits-file <json>] [--json]`
pub fn run(spec: Option<&Path>, args: &[&str]) -> ExitCode {
    let mut model_spec: Option<&str> = None;
    let mut poses_arg: Option<&str> = None;
    let mut limits_path: Option<&str> = None;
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
            "--json" => json = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!(
                    "usage: rgx reach <program.ls> [--model <label|def>] [--json]\n       \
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

    // 收集点位
    let mut points: Vec<(String, Pose)> = Vec::new();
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
        let raw = match std::fs::read(path) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let ls = match rgx_fmt::ls::LsFile::parse_bytes(&raw) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("INVALID {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        for rec in &ls.positions {
            if let Some(j) = rec.joints {
                // 关节表示：用 FK 反算位姿当目标（等价于「这个点自身可达」）
                match rgx_kin::fk::forward(&model, &j) {
                    Ok(chain) => points.push((format!("P[{}]", rec.index), chain.tcp_pose())),
                    Err(e) => {
                        eprintln!("P[{}]: FK 失败（{e}）——机型轴口径可能未校准", rec.index);
                        return ExitCode::FAILURE;
                    }
                }
            }
            if let Some(p) = rec.xyzwpr {
                points.push((
                    format!("P[{}]", rec.index),
                    Pose::new(p[0], p[1], p[2], p[3], p[4], p[5]),
                ));
            }
            // 关节表示的点：本来就给了关节 ⇒ 直接算「可达」，并且要把它喂回 FK 检查
            // 是否与自己的 XYZWPR 一致（那是数据质量问题，不在这里判）。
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
    if let Some(path) = limits_path {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let table = match rgx_kin::limits::LimitTable::from_json(&text) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("INVALID {path}: {e}");
                return ExitCode::FAILURE;
            }
        };
        match table.get(&model.name) {
            Ok(limits) => {
                options.ik.limits = Some(limits.as_ik_limits());
                let src = if limits.source.is_empty() {
                    "无出处注记".to_string()
                } else {
                    limits.source.clone()
                };
                println!("limits: 机型 {} 用表内限位（{src}）", model.name);
            }
            Err(e) => {
                // 明确失败，不回落成「不限位」——那会把「没查」说成「能到」
                eprintln!("{e}");
                eprintln!("  表内机型：{:?}", table.model_names());
                return ExitCode::FAILURE;
            }
        }
    }
    let report = check_points(&model, &points, &options);

    if json {
        let out = serde_json::json!({
            "model": model.name,
            "points": report.points.iter().map(|p| {
                let (reachable, joints, best_pos, best_ori) = match &p.verdict {
                    ReachVerdict::Reachable { solutions } => (
                        true,
                        solutions.first().map(|s| s.joints).map(|j| j.to_vec()),
                        0.0,
                        0.0,
                    ),
                    ReachVerdict::Unreachable { best_pos_mm, best_ori_deg } => {
                        (false, None, *best_pos_mm, *best_ori_deg)
                    }
                    ReachVerdict::OutsideLimits { .. } => (false, None, f64::NAN, f64::NAN),
                };
                serde_json::json!({
                    "label": p.label,
                    "target": {"x": p.target.x, "y": p.target.y, "z": p.target.z,
                               "w": p.target.w, "p": p.target.p, "r": p.target.r},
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
    let mut out = [0.0f64; 6];
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse::<f64>().map_err(|_| format!("bad number '{p}'"))?;
    }
    Ok(out)
}
