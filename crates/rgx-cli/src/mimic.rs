//! `rgx kin augment` —— Mimic 式示教扩增（issue #8，离线几何核心入口）。
//!
//! 流程（同一口径都在 `rgx_kin::mimic` 与既有模块里，不重写第二份）：
//!
//! 1. 读 kin_calib JSONL 样本（教点姿态集/轨迹，行序即 0 基帧号）；
//! 2. 读刚体变换族 JSON（相对基座 / 用户帧 / 工具帧的平移+旋转）；
//! 3. 用零拟合参数 def 链 FK 把教点关节角 → TCP，施加变换族，再 IK 回关节空间；
//! 4. 逐变体过滤：可达 → 单轴限位（`LimitTable`）→ J2/J3 等耦合包络 →
//!    可选接受面包络 → 本体自碰撞（`rgx_geom::RobotMesh`，复用 `selfcheck` 的 rig 解析）；
//! 5. 输出 kin_calib JSONL 变体 + 覆盖分布对照报告 + 全量结构化拒绝原因（判据 + 帧）。
//!
//! 边界：判据 1「仿真侧摆姿回读到位」需要真实仿真/控制器执行；本命令只做离线
//! FK/IK 回读门（0.05mm / 0.01°）等价替代，输出与报告都显式写 `pending_real_readback`。

use std::path::Path;
use std::process::ExitCode;

use rgx_geom::{LinkMesh, RobotMesh, SelfCollisionOptions};
use rgx_kin::config::ConfigConvention;
use rgx_kin::limits::LimitTable;
use rgx_kin::mimic::{
    self, AugmentOptions, AugmentResult, Criterion, KinCalibSample, TransformSpec,
};
use serde_json::{Value, json};

use crate::selfcheck::{clone_mesh, load_rig};

const USAGE: &str = "usage: rgx kin augment --samples <kin_calib.jsonl> --model <label|def> \
    --transforms <transforms.json> --limits-file <limits.json> --robot-mesh <rig.json> \
    --out <variants.jsonl> [--report <report.json>] [--factory-out <dir>] [--convention <json>] \
    [--max-seeds N] [--gap mm] [--json]";

const GOLDEN_SCHEMA: &str = "rgx-golden/v0.1";
const FILTER_REPORT_SCHEMA: &str = "roboguide-mcp/filter-report/v0.1";
const MIMIC_GENERATOR: &str = "rgx-kin-mimic/v0.1";

struct Args {
    samples: String,
    model: String,
    transforms: String,
    limits_file: String,
    robot_mesh: String,
    out: String,
    report: Option<String>,
    factory_out: Option<String>,
    convention: Option<String>,
    max_seeds: Option<usize>,
    gap: f64,
    json: bool,
}

fn parse_args(args: &[&str]) -> Result<Option<Args>, String> {
    let mut samples = None;
    let mut model = None;
    let mut transforms = None;
    let mut limits_file = None;
    let mut robot_mesh = None;
    let mut out = None;
    let mut report = None;
    let mut factory_out = None;
    let mut convention = None;
    let mut max_seeds = None;
    let mut gap = 0.0f64;
    let mut json_out = false;

    let need = |args: &[&str], i: usize, flag: &str| -> Result<String, String> {
        args.get(i + 1)
            .map(|s| (*s).to_string())
            .ok_or_else(|| format!("{flag} needs a value"))
    };

    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--samples" => {
                samples = Some(need(args, i, "--samples")?);
                i += 1;
            }
            "--model" | "-m" => {
                model = Some(need(args, i, "--model")?);
                i += 1;
            }
            "--transforms" => {
                transforms = Some(need(args, i, "--transforms")?);
                i += 1;
            }
            "--limits-file" => {
                limits_file = Some(need(args, i, "--limits-file")?);
                i += 1;
            }
            "--robot-mesh" => {
                robot_mesh = Some(need(args, i, "--robot-mesh")?);
                i += 1;
            }
            "--out" => {
                out = Some(need(args, i, "--out")?);
                i += 1;
            }
            "--report" => {
                report = Some(need(args, i, "--report")?);
                i += 1;
            }
            "--factory-out" => {
                factory_out = Some(need(args, i, "--factory-out")?);
                i += 1;
            }
            "--convention" => {
                convention = Some(need(args, i, "--convention")?);
                i += 1;
            }
            "--max-seeds" => {
                let v = need(args, i, "--max-seeds")?;
                let n = v
                    .parse::<usize>()
                    .map_err(|_| format!("--max-seeds needs a positive integer, got '{v}'"))?;
                if n == 0 {
                    return Err("--max-seeds needs a positive integer".to_string());
                }
                max_seeds = Some(n);
                i += 1;
            }
            "--gap" => {
                let v = need(args, i, "--gap")?;
                gap = v
                    .parse::<f64>()
                    .map_err(|_| format!("--gap needs mm, got '{v}'"))?;
                if !gap.is_finite() || gap < 0.0 {
                    return Err("--gap must be a finite number >= 0".to_string());
                }
                i += 1;
            }
            "--json" => json_out = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }

    let missing = |name: &str| format!("缺 {name}（详见用法）");
    Ok(Some(Args {
        samples: samples.ok_or_else(|| missing("--samples"))?,
        model: model.ok_or_else(|| missing("--model"))?,
        transforms: transforms.ok_or_else(|| missing("--transforms"))?,
        limits_file: limits_file.ok_or_else(|| missing("--limits-file"))?,
        robot_mesh: robot_mesh.ok_or_else(|| missing("--robot-mesh"))?,
        out: out.ok_or_else(|| missing("--out"))?,
        report,
        factory_out,
        convention,
        max_seeds,
        gap,
        json: json_out,
    }))
}

pub fn run(args: &[&str]) -> ExitCode {
    let parsed = match parse_args(args) {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let model = match crate::kin_resolve_model(&parsed.model) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let samples_text = match std::fs::read_to_string(&parsed.samples) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {}: {e}", parsed.samples);
            return ExitCode::from(2);
        }
    };
    let samples: Vec<KinCalibSample> = match mimic::parse_kin_calib_jsonl(&samples_text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("INVALID {}: {e}", parsed.samples);
            return ExitCode::from(2);
        }
    };
    if parsed.factory_out.is_some() && samples.iter().any(|s| s.id.trim().is_empty()) {
        eprintln!(
            "--factory-out requires every sample to have a non-empty id (lineage.source_id must match ingest program)"
        );
        return ExitCode::from(2);
    }

    let transforms_text = match std::fs::read_to_string(&parsed.transforms) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {}: {e}", parsed.transforms);
            return ExitCode::from(2);
        }
    };
    let spec = match TransformSpec::from_json(&transforms_text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("INVALID {}: {e}", parsed.transforms);
            return ExitCode::from(2);
        }
    };

    let limits_text = match std::fs::read_to_string(&parsed.limits_file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {}: {e}", parsed.limits_file);
            return ExitCode::from(2);
        }
    };
    let table = match LimitTable::from_json(&limits_text) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID {}: {e}", parsed.limits_file);
            return ExitCode::from(2);
        }
    };
    let joint_limits = match table.get(&model.name) {
        Ok(l) => l.joints,
        Err(e) => {
            eprintln!(
                "{e}（表内机型：{:?}；--limits-file 的键要与机型名归一后一致）",
                table.model_names()
            );
            return ExitCode::from(2);
        }
    };
    let couplings = match table.couplings(&model.name) {
        Ok(c) => c.to_vec(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let acceptance = match table.acceptance(&model.name) {
        Ok(a) => a.cloned(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let convention = match &parsed.convention {
        Some(path) => {
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {path}: {e}");
                    return ExitCode::from(2);
                }
            };
            match ConfigConvention::from_json(&text) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("INVALID {path}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        None => ConfigConvention::synthetic_default(),
    };

    let rig_specs = match load_rig(Path::new(&parsed.robot_mesh)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let links_with_mesh: Vec<usize> = {
        let mut v: Vec<usize> = rig_specs.iter().map(|s| s.link_index).collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let robot = RobotMesh::new(
        rig_specs
            .iter()
            .map(|s| LinkMesh::with_local(s.link_index, clone_mesh(&s.mesh), s.local))
            .collect(),
    );
    let col_opts = SelfCollisionOptions {
        gap: parsed.gap,
        check_adjacent: false,
    };
    let collision_check = |joints: &[f64; 6]| -> Option<String> {
        let chain = match rgx_kin::fk::forward(&model, joints) {
            Ok(c) => c,
            Err(e) => return Some(format!("FK failed: {e}")),
        };
        let chains = [chain.frames];
        match robot.check(&chains, col_opts) {
            Ok(rep) if rep.is_clear() => None,
            Ok(rep) => Some(
                rep.hits
                    .iter()
                    .map(|h| {
                        format!(
                            "link {} ↔ {}: {} (first sample {})",
                            h.a_link, h.b_link, h.first_kind, h.first_sample
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            Err(e) => Some(format!("self-collision check failed: {e}")),
        }
    };

    let opts = AugmentOptions {
        limits: Some(joint_limits),
        couplings: couplings.clone(),
        acceptance: acceptance.clone(),
        convention,
        max_seeds: parsed.max_seeds,
        ..AugmentOptions::default()
    };
    let result = match mimic::augment(&model, &samples, &spec, &opts, Some(&collision_check)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("augment failed: {e}");
            return ExitCode::from(2);
        }
    };

    let out_jsonl = result.accepted_jsonl(opts.convention.synthetic);
    if let Err(e) = std::fs::write(&parsed.out, out_jsonl) {
        eprintln!("cannot write {}: {e}", parsed.out);
        return ExitCode::from(2);
    }

    let report = report_json(
        &model,
        &opts,
        &spec,
        &samples,
        &result,
        &links_with_mesh,
        parsed.gap,
        &parsed.out,
    );

    if let Some(report_path) = &parsed.report {
        let pretty = serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string());
        if let Err(e) = std::fs::write(report_path, format!("{pretty}\n")) {
            eprintln!("cannot write {report_path}: {e}");
            return ExitCode::from(2);
        }
    }

    if let Some(factory_dir) = &parsed.factory_out
        && let Err(e) = write_factory_out(factory_dir, &model, &spec, &samples, &result)
    {
        eprintln!("factory-out failed: {e}");
        return ExitCode::from(2);
    }

    if parsed.json {
        println!("{}", report);
    } else {
        print_human(&report, &result);
    }
    ExitCode::SUCCESS
}

/// `rgx-kin::mimic::Criterion` → `roboguide-mcp` filter-report 开放词表口径。
///
/// 映射固定并文档化（`docs/handoff-2026-12-20.md`）：
/// `reachability → reach`、`joint_limits → limit`、`coupling → coupling`、
/// `acceptance_surface → acceptance`、`self_collision → collision`。
fn factory_criterion(criterion: Criterion) -> &'static str {
    match criterion {
        Criterion::Reachability => "reach",
        Criterion::JointLimits => "limit",
        Criterion::Coupling => "coupling",
        Criterion::AcceptanceSurface => "acceptance",
        Criterion::SelfCollision => "collision",
    }
}

fn factory_transform_json(
    spec: &TransformSpec,
    transform_id: &str,
    source_frame: usize,
    source_line: Option<usize>,
) -> Value {
    let tf = spec.transforms.iter().find(|t| t.id == transform_id);
    let translate = tf
        .map(|t| [t.delta.x, t.delta.y, t.delta.z])
        .unwrap_or([0.0; 3]);
    let rotate = tf
        .map(|t| [t.delta.w, t.delta.p, t.delta.r])
        .unwrap_or([0.0; 3]);
    let mut params = json!({
        "frame": spec.frame.as_str(),
        "transform_id": transform_id,
        "translate": translate,
        "rotate_wpr_deg": rotate,
        "user_frame": [
            spec.user_frame.x,
            spec.user_frame.y,
            spec.user_frame.z,
            spec.user_frame.w,
            spec.user_frame.p,
            spec.user_frame.r,
        ],
        "source_frame": source_frame,
    });
    if let Some(line) = source_line {
        params["source_line"] = json!(line);
    }
    json!({
        "kind": "rigid",
        "params": params,
    })
}

/// 生成 data factory 契约文件内容：`(variants_jsonl, filter_report_jsonl)`。
///
/// - `variants.jsonl` 覆盖全部尝试过的变体（接受 + 拒绝）：拒绝行也必须有变体记录，
///   `filter_report.jsonl` 的 `variant_id`/`frame_index` 才能通过 `validate_filter_report`
///   的交叉对账（每条变体单帧 `t_ms=0.0`，故拒绝行恒为 `frame_index=0`）。
/// - 行序固定按 `variant_id` 升序，保证同输入双跑逐字节可复现。
/// - 拒绝行的 `j_deg` 取最深失败候选解（`candidate_joints`），无可达候选解时回落
///   源样本教点关节角（仅作契约占位，拒绝结论由 `filter_report.jsonl` 表达）。
fn build_factory_jsonl(
    model: &rgx_kin::model::RobotModel,
    spec: &TransformSpec,
    samples: &[KinCalibSample],
    result: &AugmentResult,
) -> (String, String) {
    let mut rows: Vec<(String, Value)> = Vec::new();
    for v in &result.variants {
        let source_line = samples.get(v.source_frame).map(|s| s.line);
        let row = json!({
            "variant_id": v.id,
            "schema_version": GOLDEN_SCHEMA,
            "program": format!("{}_{}", v.source_id, v.id),
            "robot_model": model.name,
            "samples": [{"t_ms": 0.0, "j_deg": v.j_deg}],
            "lineage": {
                "source_id": v.source_id,
                "transform": factory_transform_json(
                    spec,
                    &v.transform_id,
                    v.source_frame,
                    source_line,
                ),
                "generator": MIMIC_GENERATOR,
                "seed": 0,
            },
        });
        rows.push((v.id.clone(), row));
    }
    for r in &result.rejections {
        let src = samples.get(r.source_frame);
        let fallback = src.map(|s| s.j_deg).unwrap_or([0.0; 6]);
        let j_deg = r.candidate_joints.unwrap_or(fallback);
        let row = json!({
            "variant_id": r.variant_id,
            "schema_version": GOLDEN_SCHEMA,
            "program": format!("{}_{}", r.source_id, r.variant_id),
            "robot_model": model.name,
            "samples": [{"t_ms": 0.0, "j_deg": j_deg}],
            "lineage": {
                "source_id": r.source_id,
                "transform": factory_transform_json(
                    spec,
                    &r.transform_id,
                    r.source_frame,
                    Some(r.source_line),
                ),
                "generator": MIMIC_GENERATOR,
                "seed": 0,
            },
        });
        rows.push((r.variant_id.clone(), row));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut variants_jsonl = String::new();
    for (_, row) in rows {
        variants_jsonl.push_str(&row.to_string());
        variants_jsonl.push('\n');
    }

    let mut reject_rows: Vec<Value> = result
        .rejections
        .iter()
        .map(|r| {
            let detail = if r.detail.trim().is_empty() {
                "rejected by mimic filter".to_string()
            } else {
                r.detail.clone()
            };
            json!({
                "schema_version": FILTER_REPORT_SCHEMA,
                "variant_id": r.variant_id,
                "frame_index": 0,
                "criterion": factory_criterion(r.criterion),
                "detail": detail,
                "verdict": "reject",
            })
        })
        .collect();
    reject_rows.sort_by(|a, b| {
        let key = |v: &Value| {
            (
                v["variant_id"].as_str().unwrap_or("").to_string(),
                v["frame_index"].as_u64().unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    let mut filter_jsonl = String::new();
    for row in reject_rows {
        filter_jsonl.push_str(&row.to_string());
        filter_jsonl.push('\n');
    }
    (variants_jsonl, filter_jsonl)
}

fn write_factory_out(
    dir: &str,
    model: &rgx_kin::model::RobotModel,
    spec: &TransformSpec,
    samples: &[KinCalibSample],
    result: &AugmentResult,
) -> Result<(), String> {
    let root = Path::new(dir);
    std::fs::create_dir_all(root).map_err(|e| format!("cannot create {dir}: {e}"))?;
    let (variants_jsonl, filter_jsonl) = build_factory_jsonl(model, spec, samples, result);
    let variants_path = root.join("variants.jsonl");
    let filter_path = root.join("filter_report.jsonl");
    std::fs::write(&variants_path, variants_jsonl)
        .map_err(|e| format!("cannot write {}: {e}", variants_path.display()))?;
    std::fs::write(&filter_path, filter_jsonl)
        .map_err(|e| format!("cannot write {}: {e}", filter_path.display()))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn report_json(
    model: &rgx_kin::model::RobotModel,
    opts: &AugmentOptions,
    spec: &TransformSpec,
    samples: &[KinCalibSample],
    result: &AugmentResult,
    links_with_mesh: &[usize],
    gap_mm: f64,
    out_path: &str,
) -> Value {
    json!({
        "schema_version": "rgx/mimic-augment/v0.1",
        "issue": 8,
        "model": model.name,
        "model_calibrated": false,
        "calibration_note": crate::check::CALIBRATION_NOTE,
        "output_jsonl": out_path,
        "source": {
            "samples": samples.len(),
            "first_id": samples.first().map(|s| s.id.clone()),
            "last_id": samples.last().map(|s| s.id.clone()),
        },
        "transform": spec.summary_json(),
        "criteria": {
            "reachability": {"applied": true},
            "joint_limits": {"applied": opts.limits.is_some()},
            "coupling": {
                "applied": !opts.couplings.is_empty(),
                "windows": opts.couplings.iter().map(|c| c.describe()).collect::<Vec<_>>(),
            },
            "acceptance_surface": {"applied": opts.acceptance.is_some()},
            "self_collision": {
                "applied": true,
                "links_with_mesh": links_with_mesh,
                "gap_mm": gap_mm,
                "check_adjacent": false,
            },
        },
        "counts": {
            "samples": samples.len(),
            "transforms": spec.transforms.len(),
            "attempted": result.attempted,
            "accepted": result.accepted(),
            "rejected": result.rejected(),
            "rejected_by_criterion": {
                "reachability": result.rejected_by(Criterion::Reachability),
                "joint_limits": result.rejected_by(Criterion::JointLimits),
                "coupling": result.rejected_by(Criterion::Coupling),
                "acceptance_surface": result.rejected_by(Criterion::AcceptanceSurface),
                "self_collision": result.rejected_by(Criterion::SelfCollision),
            },
        },
        "rejections": result.rejections.iter().map(|r| r.to_json()).collect::<Vec<_>>(),
        "coverage": result.coverage.to_json(),
        "cfg_convention": {
            "source": opts.convention.source.as_str(),
            "synthetic": opts.convention.synthetic,
            "note": opts.convention.describe(),
        },
        "verification": {
            "gate": {
                "pos_tol_mm": opts.position_tolerance_mm,
                "ori_tol_deg": opts.orientation_tolerance_deg,
            },
            "offline_fk_ik_roundtrip": true,
            "criterion_1_simulation_readback": "PENDING_REAL_SIM_OR_CONTROLLER",
            "pending_real_readback": true,
            "note": "判据1（变体集在仿真侧摆姿回读到位）需真实仿真/控制器执行；本轮以离线 FK/IK 回读门（0.05mm/0.01°）等价替代并如实标注待实机",
        },
    })
}

fn print_human(report: &Value, result: &AugmentResult) {
    let counts = &report["counts"];
    println!(
        "augment: model={} samples={} transforms={} attempted={}",
        report["model"].as_str().unwrap_or("?"),
        counts["samples"],
        counts["transforms"],
        counts["attempted"]
    );
    println!(
        "  accepted={} rejected={}（reachability={} joint_limits={} coupling={} acceptance_surface={} self_collision={}）",
        counts["accepted"],
        counts["rejected"],
        counts["rejected_by_criterion"]["reachability"],
        counts["rejected_by_criterion"]["joint_limits"],
        counts["rejected_by_criterion"]["coupling"],
        counts["rejected_by_criterion"]["acceptance_surface"],
        counts["rejected_by_criterion"]["self_collision"],
    );
    let cov = &report["coverage"];
    println!(
        "  覆盖分布：before={} added={} after={}（关节 6 轴 / TCP 位置 3 轴 / TCP 姿态 3 轴直方图见 --report JSON）",
        cov["samples_before"], cov["samples_added"], cov["samples_after"]
    );
    let windows = report["criteria"]["coupling"]["windows"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default();
    if windows.is_empty() {
        println!("  耦合包络：未配置（couplings applied=false）");
    } else {
        println!("  耦合包络：{windows}");
    }
    println!(
        "  cfg 约定：{}（synthetic={}）",
        report["cfg_convention"]["source"].as_str().unwrap_or("?"),
        report["cfg_convention"]["synthetic"]
    );
    if !result.rejections.is_empty() {
        println!("  前 {} 条拒绝原因：", result.rejections.len().min(5));
        for r in result.rejections.iter().take(5) {
            println!(
                "    frame={} {} {} [{}] {}",
                r.source_frame,
                r.source_id,
                r.transform_id,
                r.criterion.as_str(),
                r.detail
            );
        }
    }
    println!(
        "  note: 判据1（仿真侧摆姿回读）需实机/仿真器；本次仅离线 FK/IK 等价替代（pending_real_readback=true）"
    );
    println!("  note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 结论只在这套运动学下成立");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_criterion_mapping_covers_all_mimic_criteria() {
        assert_eq!(factory_criterion(Criterion::Reachability), "reach");
        assert_eq!(factory_criterion(Criterion::JointLimits), "limit");
        assert_eq!(factory_criterion(Criterion::Coupling), "coupling");
        assert_eq!(
            factory_criterion(Criterion::AcceptanceSurface),
            "acceptance"
        );
        assert_eq!(factory_criterion(Criterion::SelfCollision), "collision");
    }
}
