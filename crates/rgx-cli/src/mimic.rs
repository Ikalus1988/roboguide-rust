//! `rgx kin augment` —— Mimic 式示教扩增（issue #8，离线几何核心入口）。
//!
//! 流程（同一口径都在 `rgx_kin::mimic` 与既有模块里，不重写第二份）：
//!
//! 1. 读 kin_calib / golden-samples JSONL 样本（教点姿态集或 `rgx-golden/v0.1` 轨迹行；
//!    展开后行序即 0 基帧号，`samples[{t_ms,j_deg}]` 多帧同样支持）；
//! 2. 读刚体变换族 JSON（相对基座 / 用户帧 / 工具帧的平移+旋转）；
//! 3. 用零拟合参数 def 链 FK 把教点关节角 → TCP，施加变换族，再 IK 回关节空间；
//! 4. 逐变体过滤：可达 → 单轴限位（`LimitTable`）→ J2/J3 等耦合包络 →
//!    可选接受面包络 → 本体自碰撞（`rgx_geom::RobotMesh`，复用 `selfcheck` 的 rig 解析）；
//! 5. 输出 kin_calib JSONL 变体 + 覆盖分布对照报告 + 全量结构化拒绝原因（判据 + 帧）。
//!
//! 边界：判据 1「仿真侧摆姿回读到位」需要真实仿真/控制器执行；本命令只做离线
//! FK/IK 回读门（0.05mm / 0.01°）等价替代，输出与报告都显式写 `pending_real_readback`。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// 递归把 JSON 对象的键重排成**字典序**（UTF-8 字节序），得到与构建范围无关的
/// canonical 值（issue #256）。
///
/// 为什么需要：`serde_json` 的 `preserve_order` feature 会把 `Value::Object` 的
/// 底层容器从 `BTreeMap`（字典序）换成 `IndexMap`（**插入序**）。该 feature 由
/// `rgx-viz` 的默认 feature `replay` → `rerun` → `re_auth` → `re_redap_client`
/// 传递启用，而 cargo 的 feature 统一会把它带给**整个 workspace 构建** ⇒
/// `cargo build -p rgx-cli`（单包，feature 未统一）与 `cargo build --workspace`
/// 对同一份代码产出**字节不同**的 JSON。`rgx-golden/v0.1` 快照按字典序固定 ⇒
/// workspace 构建的活体对拍必然逐字节 FAIL。
///
/// 做法：在**序列化之前**统一重排键序。既有快照（字典序）**逐字节不变**，
/// workspace 构建也产出同一份字节 ⇒ 键序与构建范围（进而与 feature 统一）彻底解耦。
///
/// 排序口径：按 `String::cmp`（字节序），与 `serde_json` 默认 `BTreeMap` 的
/// 迭代序一致 ⇒ 两种构建范围的重排结果完全相同。
///
/// ⚠️ 只能对**内存里的 `Value`** 做这件事，**不能**「序列化→再解析→再序列化」：
/// serde_json 的浮点解析不保证正确舍入（实测 `-3.9626985782528172` 会被改写成
/// `-3.9626985782528177`）⇒ 文本往返会悄悄改数值字节，破坏既有快照。
fn canonical_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = serde_json::Map::new();
            for (key, val) in entries {
                out.insert(key.clone(), canonical_value(val));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_value).collect()),
        leaf => leaf.clone(),
    }
}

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

    // legacy `--out`（kin_calib JSONL）：逐行 canonical 后再落盘。
    //
    // ⚠️ 不能拿 `rgx_kin::mimic::AugmentResult::accepted_jsonl` 的**文本**再解析：
    // serde_json 的浮点解析不保证正确舍入 ⇒ 文本往返会改数值字节（见
    // `canonical_value` 的注释）。所以这里从**内存里的 `Value`** 重排键序
    // （每行的 schema 仍由 `rgx_kin::mimic::AcceptedVariant::to_json` 单一真源产出）。
    let out_jsonl = {
        let mut text = String::new();
        for v in &result.variants {
            let value = canonical_value(&v.to_json(opts.convention.synthetic));
            text.push_str(&value.to_string());
            text.push('\n');
        }
        text
    };
    let report = canonical_value(&report_json(
        &model,
        &opts,
        &spec,
        &samples,
        &result,
        &links_with_mesh,
        parsed.gap,
        &parsed.out,
    ));

    // 先完成全部内容生成，再统一批量原子落盘（任一失败回滚全部目标）。
    let mut outputs: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    outputs.push((PathBuf::from(&parsed.out), out_jsonl.into_bytes()));
    if let Some(report_path) = &parsed.report {
        let pretty = serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string());
        outputs.push((
            PathBuf::from(report_path),
            format!("{pretty}\n").into_bytes(),
        ));
    }
    let mut factory_outputs: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if let Some(factory_dir) = &parsed.factory_out {
        let (variants_jsonl, filter_jsonl) = build_factory_jsonl(&model, &spec, &samples, &result);
        let root = Path::new(factory_dir);
        factory_outputs.push((root.join("variants.jsonl"), variants_jsonl.into_bytes()));
        factory_outputs.push((root.join("filter_report.jsonl"), filter_jsonl.into_bytes()));
    }
    // 先预检已有父目录的 --out/--report，避免在目标非法时先创建 factory 目录。
    if let Err(e) = precheck_destinations(&outputs) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    if let Some(factory_dir) = &parsed.factory_out {
        let root = Path::new(factory_dir);
        if let Err(e) = std::fs::create_dir_all(root) {
            eprintln!("factory-out failed: cannot create {factory_dir}: {e}");
            return ExitCode::from(2);
        }
        outputs.extend(factory_outputs);
    }
    if let Err(e) = atomic_write_batch(&outputs) {
        eprintln!("{e}");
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
        variants_jsonl.push_str(&canonical_value(&row).to_string());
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
        filter_jsonl.push_str(&canonical_value(&row).to_string());
        filter_jsonl.push('\n');
    }
    (variants_jsonl, filter_jsonl)
}

// ---------------------------------------------------------------- 原子批量落盘

static MIMIC_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时/备份路径（时间戳 + pid + idx + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, kind: &str, stamp: u128, idx: usize) -> PathBuf {
    loop {
        let nonce = MIMIC_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.{kind}-{stamp}-{}-{idx}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删除 {} 失败：{e}", path.display())),
    }
}

fn cleanup_staged_temps(staged: &[(PathBuf, PathBuf)]) -> Vec<String> {
    staged
        .iter()
        .filter_map(|(tmp, _)| remove_if_exists(tmp).err())
        .collect()
}

fn append_cleanup_errors(msg: &mut String, errors: Vec<String>) {
    if !errors.is_empty() {
        msg.push_str("；回滚/清理错误：");
        msg.push_str(&errors.join("；"));
    }
}

/// 发布前预检：父目录须已存在且是目录（不自动创建）；目标要么不存在，要么是常规文件。
/// 任一目标不合规都在动任何文件前返回 Err。
fn precheck_destinations(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    for (dest, _) in outputs {
        if dest.file_name().is_none() {
            return Err(format!(
                "cannot write {}: output path has no file name",
                dest.display()
            ));
        }
        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            match std::fs::metadata(parent) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    return Err(format!(
                        "cannot write {}: parent {} is not a directory",
                        dest.display(),
                        parent.display()
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "cannot write {}: parent directory {} does not exist（不自动创建目录）",
                        dest.display(),
                        parent.display()
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "cannot write {}: parent directory {} check failed: {e}",
                        dest.display(),
                        parent.display()
                    ));
                }
            }
        }
        match std::fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => {
                return Err(format!(
                    "cannot write {}: target exists and is not a regular file",
                    dest.display()
                ));
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => {
                return Err(format!(
                    "cannot write {}: target check failed: {e}",
                    dest.display()
                ));
            }
        }
    }
    Ok(())
}

/// 在目标同目录创建唯一临时文件：`create_new` + 写入全量字节 + `sync_all`。
/// 写入/同步失败时删掉该临时文件并返回 Err。
fn stage_output(idx: usize, dest: &Path, bytes: &[u8], stamp: u128) -> Result<PathBuf, String> {
    let file_name = dest
        .file_name()
        .ok_or_else(|| {
            format!(
                "cannot write {}: output path has no file name",
                dest.display()
            )
        })?
        .to_string_lossy()
        .into_owned();
    let mut tmp = unique_sidecar(dest, &file_name, "tmp", stamp, idx);
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = unique_sidecar(dest, &file_name, "tmp", stamp, idx);
            }
            Err(e) => {
                return Err(format!(
                    "cannot write {}: create temp file failed: {e}",
                    dest.display()
                ));
            }
        }
    };
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let mut msg = format!(
            "cannot write {}: write temp file failed: {e}",
            dest.display()
        );
        if let Err(re) = remove_if_exists(&tmp) {
            append_cleanup_errors(&mut msg, vec![re]);
        }
        return Err(msg);
    }
    Ok(tmp)
}

/// 回滚已发布目标（删除新内容并按备份恢复旧内容），清理未发布临时文件并恢复其余备份。
/// 返回所有回滚/清理错误，调用方必须保留原始错误一并报告，不能吞错。
fn rollback_and_cleanup<R>(
    staged: &[(PathBuf, PathBuf)],
    backups: &mut [Option<PathBuf>],
    published_count: usize,
    rename: &mut R,
) -> Vec<String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let mut errors = Vec::new();
    for (idx, (tmp, dest)) in staged.iter().enumerate() {
        if idx < published_count {
            if let Err(e) = remove_if_exists(dest) {
                errors.push(e);
            }
        } else if let Err(e) = remove_if_exists(tmp) {
            errors.push(e);
        }
        if let Some(backup) = backups[idx].take()
            && let Err(e) = rename(&backup, dest)
        {
            errors.push(format!(
                "恢复旧目标 {}（备份 {}）失败：{e}",
                dest.display(),
                backup.display()
            ));
        }
    }
    errors
}

/// 同目录临时文件 + 两阶段备份/发布 + 失败回滚的原子批量写盘。
///
/// 1. 预检全部目标父目录存在且目标是常规文件或不存在（不动任何目标）；
/// 2. 全部临时文件写完并 `sync_all`；
/// 3. 先把已存在旧目标改名为同目录唯一备份，再逐个 rename 发布；
/// 4. 任一步失败：删除已发布新目标、恢复旧备份、清理全部临时/备份并返回 Err；
/// 5. 全部成功后才删除备份。
fn atomic_write_batch(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    atomic_write_batch_inner(outputs, |from, to| std::fs::rename(from, to), stage_output)
}

fn atomic_write_batch_inner<R, S>(
    outputs: &[(PathBuf, Vec<u8>)],
    mut rename: R,
    mut stage: S,
) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(usize, &Path, &[u8], u128) -> Result<PathBuf, String>,
{
    if outputs.is_empty() {
        return Ok(());
    }
    precheck_destinations(outputs)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 0：写全部同目录临时文件并 fsync；任何失败清理已写临时文件。
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(outputs.len());
    for (idx, (dest, bytes)) in outputs.iter().enumerate() {
        match stage(idx, dest, bytes, stamp) {
            Ok(tmp) => staged.push((tmp, dest.clone())),
            Err(e) => {
                let mut msg = e;
                append_cleanup_errors(&mut msg, cleanup_staged_temps(&staged));
                return Err(msg);
            }
        }
    }

    // Phase A：把已存在的旧目标搬到同目录唯一备份（先全部备份再发布）。
    let mut backups: Vec<Option<PathBuf>> = vec![None; staged.len()];
    for idx in 0..staged.len() {
        let dest = &staged[idx].1;
        let file_name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_file() => {
                let backup = unique_sidecar(dest, &file_name, "bak", stamp, idx);
                if let Err(e) = rename(dest, &backup) {
                    let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                    let mut msg = format!(
                        "cannot write {}: backup old target failed: {e}",
                        dest.display()
                    );
                    append_cleanup_errors(&mut msg, errors);
                    return Err(msg);
                }
                backups[idx] = Some(backup);
            }
            Ok(_) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!(
                    "cannot write {}: target exists and is not a regular file",
                    dest.display()
                );
                append_cleanup_errors(&mut msg, errors);
                return Err(msg);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!("cannot write {}: target check failed: {e}", dest.display());
                append_cleanup_errors(&mut msg, errors);
                return Err(msg);
            }
        }
    }

    // Phase B：发布全部临时文件；任一 rename 失败则回滚已发布目标并清理全部残留。
    for idx in 0..staged.len() {
        let (tmp, dest) = &staged[idx];
        if let Err(e) = rename(tmp, dest) {
            let errors = rollback_and_cleanup(&staged, &mut backups, idx, &mut rename);
            let mut msg = format!(
                "cannot write {}: atomic publish failed: {e}",
                dest.display()
            );
            append_cleanup_errors(&mut msg, errors);
            return Err(msg);
        }
    }

    // 全部成功后才删除备份；清理失败必须报 Err，不能静默遗留备份。
    let mut errors = Vec::new();
    for backup in backups.into_iter().flatten() {
        if let Err(e) = remove_if_exists(&backup) {
            errors.push(e);
        }
    }
    if !errors.is_empty() {
        let mut msg = "atomic batch write succeeded but backup cleanup failed".to_string();
        append_cleanup_errors(&mut msg, errors);
        return Err(msg);
    }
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

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("rgx-mimic-atomic-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn assert_no_sidecars(dirs: &[&Path]) {
        for dir in dirs {
            let leftovers: Vec<String> = std::fs::read_dir(dir)
                .expect("read dir")
                .map(|entry| {
                    entry
                        .expect("dir entry")
                        .file_name()
                        .to_string_lossy()
                        .into_owned()
                })
                .filter(|name| name.contains(".tmp-") || name.contains(".bak-"))
                .collect();
            assert!(
                leftovers.is_empty(),
                "目录 {} 遗留临时/备份文件：{leftovers:?}",
                dir.display()
            );
        }
    }

    #[test]
    fn atomic_batch_injected_mid_publish_rename_failure_rolls_back_all_targets() {
        let dir = TestDir::new("publish-fail");
        let factory = dir.path().join("factory");
        std::fs::create_dir(&factory).expect("factory dir");
        let out = dir.path().join("out.jsonl");
        let report = dir.path().join("report.json");
        let variants = factory.join("variants.jsonl");
        let filter = factory.join("filter_report.jsonl");
        std::fs::write(&out, b"OLD OUT").expect("seed out");
        std::fs::write(&report, b"OLD REPORT").expect("seed report");
        std::fs::write(&variants, b"OLD VARIANTS").expect("seed variants");
        // filter 原本不存在，用于验证新建目标在回滚后被删除。
        let outputs = vec![
            (out.clone(), b"NEW OUT".to_vec()),
            (report.clone(), b"NEW REPORT".to_vec()),
            (variants.clone(), b"NEW VARIANTS".to_vec()),
            (filter.clone(), b"NEW FILTER".to_vec()),
        ];
        let mut publish_renames = 0usize;
        let err = atomic_write_batch_inner(
            &outputs,
            |from, to| {
                let from_name = from.file_name().unwrap_or_default().to_string_lossy();
                if from_name.contains(".tmp-") {
                    publish_renames += 1;
                    if publish_renames == 3 {
                        return Err(std::io::Error::other(
                            "injected third publish rename failure",
                        ));
                    }
                }
                std::fs::rename(from, to)
            },
            stage_output,
        )
        .expect_err("第三次发布 rename 失败必须返回 Err");
        assert_eq!(publish_renames, 3, "应实际执行到第三次发布 rename：{err}");
        assert!(
            err.contains("injected third publish rename failure"),
            "{err}"
        );
        assert_eq!(std::fs::read(&out).expect("read out"), b"OLD OUT");
        assert_eq!(std::fs::read(&report).expect("read report"), b"OLD REPORT");
        assert_eq!(
            std::fs::read(&variants).expect("read variants"),
            b"OLD VARIANTS"
        );
        assert!(!filter.exists(), "原本不存在的新目标在回滚后必须被删除");
        assert_no_sidecars(&[dir.path(), &factory]);
    }

    #[test]
    fn atomic_batch_rejects_directory_target_before_touching_other_targets() {
        let dir = TestDir::new("dir-target");
        let factory = dir.path().join("factory");
        std::fs::create_dir(&factory).expect("factory dir");
        let out = dir.path().join("out.jsonl");
        let report = dir.path().join("report.json");
        let variants = factory.join("variants.jsonl");
        let filter = factory.join("filter_report.jsonl");
        std::fs::write(&out, b"OLD OUT").expect("seed out");
        std::fs::create_dir(&filter).expect("filter as dir");
        let outputs = vec![
            (out.clone(), b"NEW OUT".to_vec()),
            (report.clone(), b"NEW REPORT".to_vec()),
            (variants.clone(), b"NEW VARIANTS".to_vec()),
            (filter.clone(), b"NEW FILTER".to_vec()),
        ];
        let err = atomic_write_batch(&outputs).expect_err("目标为目录必须返回 Err");
        assert!(
            err.contains(&filter.display().to_string()),
            "错误信息必须指明非常规目标 {}：{err}",
            filter.display()
        );
        assert!(err.contains("not a regular file"), "{err}");
        assert_eq!(std::fs::read(&out).expect("read out"), b"OLD OUT");
        assert!(!report.exists(), "预检失败时不得写出其它新目标");
        assert!(!variants.exists(), "预检失败时不得写出其它新目标");
        assert!(filter.is_dir(), "原目录目标不应被替换");
        assert_no_sidecars(&[dir.path(), &factory]);
    }
}
