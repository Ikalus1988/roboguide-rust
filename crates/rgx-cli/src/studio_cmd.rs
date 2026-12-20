//! `rgx studio apply` 与 MCP `studio_apply_ops` 的**共享事务执行核**。
//!
//! 两个入口（CLI 子命令 / MCP 工具）都只做参数提取，随后调用本文件的
//! [`apply_core`]：同一套 `ops_from_json` 校验、同一套 `Studio::apply_ops` 原子事务、
//! 同一套逐点 `live_check_tcp_pose` + 段间 `rgx-viz::studio::path_check` 评估、
//! 同一套返回 JSON 载荷（含 `segment_checks` / `segment_summary`）。因此两端的
//! 判定口径、失败原因与 JSON 字段 100% 同源，不存在「CLI 查了段间、MCP 只查顶点」的漂移。
//!
//! ## 写盘纪律
//!
//! - MCP 工具永远纯内存，不写磁盘；
//! - CLI 的 `--out-project` / `--emit-ls` **只在全部评估通过后**才写：先写同目录临时文件，
//!   再重命名到目标（原子替换）；评估 FAIL（含任一顶点或段间采样碰障）绝不创建/覆写目标文件。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use rgx_viz::studio::{CollisionState, LiveIkVerdict, PointRow, Studio};

const CLI_PREFIX: &str = "rgx studio apply";
const MCP_PREFIX: &str = "studio_apply_ops";
const CLI_USAGE: &str = "usage: rgx studio apply --ops <file|-> [--project <file>] [--out-project <file>] [--emit-ls <file>] [--json]";

/// 共享核失败分类（决定 MCP/CLI 的文案前缀与退出码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioApplyErrorKind {
    /// `ops` JSON/静态校验失败（未执行任何操作）。
    Validation,
    /// 工程 JSON 载入失败（未执行任何操作）。
    ProjectLoad,
    /// `Studio::apply_ops` 事务失败（原子回滚）。
    Transaction,
    /// 事务后状态/实时评估等内部异常。
    Runtime,
    /// 逐点或段间评估检出 FAIL（携带完整报告载荷供 CLI `--json` 输出）。
    Evaluation,
    /// 导出 project_json 失败。
    ExportProject,
    /// 导出 `.ls` 失败。
    ExportLs,
}

/// 共享核错误：分类 + 明细 +（评估 FAIL 时的）完整报告载荷。
#[derive(Debug, Clone)]
pub struct StudioApplyError {
    pub kind: StudioApplyErrorKind,
    pub detail: String,
    pub fail_payload: Option<Value>,
}

impl StudioApplyError {
    fn new(kind: StudioApplyErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            fail_payload: None,
        }
    }

    fn evaluation(detail: impl Into<String>, payload: Value) -> Self {
        Self {
            kind: StudioApplyErrorKind::Evaluation,
            detail: detail.into(),
            fail_payload: Some(payload),
        }
    }

    /// 按调用方前缀格式化人读错误（MCP 保留 `studio_apply_ops` 既有措辞）。
    pub fn message(&self, prefix: &str) -> String {
        match self.kind {
            StudioApplyErrorKind::Validation => format!(
                "{prefix} 校验失败（未执行任何操作）：{}（所有数值必须有限；NaN/Inf 不允许）",
                self.detail
            ),
            StudioApplyErrorKind::ProjectLoad => {
                format!("{prefix} 载入工程失败（未执行任何操作）：{}", self.detail)
            }
            StudioApplyErrorKind::Transaction => {
                format!("{prefix} 事务失败（原子回滚，无部分写入）：{}", self.detail)
            }
            StudioApplyErrorKind::Runtime => format!("{prefix}：{}", self.detail),
            StudioApplyErrorKind::Evaluation => format!(
                "{prefix} 失败（纯内存原子事务，未写磁盘，无部分写入）：{}",
                self.detail
            ),
            StudioApplyErrorKind::ExportProject => {
                format!("{prefix} 导出 project_json 失败：{}", self.detail)
            }
            StudioApplyErrorKind::ExportLs => {
                format!("{prefix} 导出 .LS 失败（未写磁盘）：{}", self.detail)
            }
        }
    }

    pub fn mcp_message(&self) -> String {
        self.message(MCP_PREFIX)
    }

    pub fn cli_message(&self) -> String {
        self.message(CLI_PREFIX)
    }

    /// CLI 退出码：评估 FAIL = 1（结论），其余输入/事务/导出错 = 2（不产生半份结论）。
    pub fn cli_exit_code(&self) -> u8 {
        match self.kind {
            StudioApplyErrorKind::Evaluation => 1,
            _ => 2,
        }
    }
}

/// 共享核成功结果：两端共用的 JSON 载荷 + 待写盘的工程文本 / `.ls` 文本。
#[derive(Debug)]
pub struct StudioApplyOutcome {
    pub payload: Value,
    pub project_json_text: String,
    pub ls_text: Option<String>,
}

/// 默认合成工程：内置 SYNTH 6AX + 一个零位 START 点位（无外部文件依赖）。
pub fn default_studio_project_json() -> Result<String, String> {
    let model = rgx_viz::studio::template::builtin_model()?;
    let chain = rgx_kin::fk::forward(&model.model, &[0.0; 6])
        .map_err(|e| format!("内置合成模型 FK 失败：{e}"))?;
    let tcp = chain.tcp_pose();
    let project = rgx_viz::studio::StudioProjectV1 {
        schema_version: rgx_viz::studio::STUDIO_PROJECT_SCHEMA_VERSION,
        model_id: rgx_viz::studio::SYNTHETIC_MODEL_ID.to_string(),
        program_name: "RGXDEMO01".to_string(),
        obstacles: Vec::new(),
        points: vec![rgx_viz::studio::PointRow {
            name: "START".to_string(),
            move_index: 0,
            t_s: 0.0,
            joints: [0.0; 6],
            tcp: [tcp.x, tcp.y, tcp.z],
            tcp_wpr: [tcp.w, tcp.p, tcp.r],
            comment: "默认合成工程起点".to_string(),
        }],
    };
    project.validate()?;
    project.to_json()
}

/// MCP 参数 `project_json`（字符串或对象；缺省内置合成工程）→ 工程 JSON 文本。
pub fn studio_project_text_arg(args: &Value) -> Result<String, String> {
    match args.get("project_json") {
        None | Some(Value::Null) => default_studio_project_json(),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Object(_)) => serde_json::to_string(&args["project_json"])
            .map_err(|e| format!("'project_json' 序列化失败：{e}")),
        Some(_) => Err("'project_json' 必须是 StudioProjectV1 JSON 字符串（或对象）".to_string()),
    }
}

/// MCP 参数 `ops`（`StudioOp[]` 数组或 JSON 字符串）→ JSON 文本。
pub fn ops_text_arg(args: &Value) -> Result<String, String> {
    let ops_value = args.get("ops").ok_or("missing 'ops' (StudioOp[] array)")?;
    if ops_value.is_null() {
        return Err("'ops' 不能为空：需要 StudioOp[] 数组".to_string());
    }
    match ops_value {
        Value::String(s) => Ok(s.clone()),
        other => serde_json::to_string(other).map_err(|e| format!("'ops' 序列化失败：{e}")),
    }
}

/// MCP 参数 `emit_ls`（布尔，缺省 false）。
pub fn emit_ls_arg(args: &Value) -> Result<bool, String> {
    match args.get("emit_ls") {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| "'emit_ls' 必须是布尔值".to_string()),
    }
}

fn studio_collision_state_fields(state: &CollisionState) -> (&'static str, Option<String>) {
    match state {
        CollisionState::Clear => ("clear", None),
        CollisionState::Hit => ("hit", None),
        CollisionState::MissingModel => ("missing_model", None),
        CollisionState::NotChecked => ("not_checked", None),
        CollisionState::Error(e) => ("error", Some(e.clone())),
    }
}

fn studio_report_json(index: usize, name: &str, report: &rgx_viz::studio::LiveIkReport) -> Value {
    let verdict = match report.verdict {
        LiveIkVerdict::Pass => "PASS",
        LiveIkVerdict::Warn => "WARN",
        LiveIkVerdict::Incomplete => "INCOMPLETE",
        LiveIkVerdict::Fail => "FAIL",
    };
    let (collision, collision_error) = studio_collision_state_fields(&report.collision);
    json!({
        "index": index,
        "name": name,
        "verdict": verdict,
        "verdict_label": report.verdict.label(),
        "is_pass": report.is_pass(),
        "target": {
            "x": report.target.x, "y": report.target.y, "z": report.target.z,
            "w": report.target.w, "p": report.target.p, "r": report.target.r,
        },
        "joints": report.joints.map(|j| j.to_vec()),
        "ik_pos_err_mm": report.ik_pos_err_mm,
        "ik_ori_err_deg": report.ik_ori_err_deg,
        "fk_pos_err_mm": report.fk_pos_err_mm,
        "fk_ori_err_deg": report.fk_ori_err_deg,
        "outer_radius_mm": report.outer_radius_mm,
        "outside_shell": report.outside_shell,
        "near_singular": report.near_singular,
        "singular_faces": report.singular_faces,
        "joint_delta_deg": report.joint_delta_deg,
        "config_changed": report.config_changed,
        "collision": collision,
        "collision_error": collision_error,
        "elapsed_ms": report.elapsed_ms,
        "summary": report.summary_line(),
        "notes": report.notes,
    })
}

/// 把当前点位表按关节段渲染为 `.ls`（纯内存，不写盘；写面与读面共用 `rgx-fmt`）。
fn render_studio_ls(program_name: &str, rows: &[PointRow]) -> Result<(String, Value), String> {
    use rgx_fmt::emit::{EmitPoint, EmitRequest, render};
    use rgx_fmt::ls::{MotionStmt, MotionType, PosRef, Speed, Termination};
    if rows.len() < 2 {
        return Err("点位少于 2 个：一个运动段都构不出来".to_string());
    }
    let points: Vec<EmitPoint> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| EmitPoint::joint(i as u32 + 1, row.joints))
        .collect();
    let motions: Vec<MotionStmt> = (0..rows.len() - 1)
        .map(|i| MotionStmt {
            motion: MotionType::Joint,
            pos_refs: vec![PosRef {
                reg: false,
                index: i as u32 + 2,
            }],
            speed: Speed::Percent(100.0),
            termination: Termination::Fine,
            options: Vec::new(),
            rest: String::new(),
        })
        .collect();
    let req = EmitRequest {
        name: program_name.to_string(),
        comment: None,
        uf: rgx_fmt::emit::DEFAULT_UF,
        ut: rgx_fmt::emit::DEFAULT_UT,
        points,
        motions,
        positions_to_pr: false,
        loop_forever: false,
    };
    let out = render(&req).map_err(|e| format!("渲染 .ls 失败：{e}"))?;
    // 显式用读面重解析，保证返回的 `.ls` 确实可被 rgx-fmt 读回（不靠写面自证）。
    let parsed = rgx_fmt::ls::LsFile::parse_bytes(&out.ls)
        .map_err(|e| format!(".ls 生成后无法被 rgx-fmt 重解析：{e}"))?;
    let compat = rgx_fmt::emit::rg_compat_bytes_named(&out.ls, Some(program_name));
    let ls_text = String::from_utf8(out.ls.clone())
        .map_err(|e| format!("生成的 .ls 不是合法 UTF-8/ASCII：{e}"))?;
    let meta = json!({
        "program": parsed.program_name,
        "bytes": out.ls.len(),
        "crlf_only": compat.crlf_only(),
        "statements": parsed.statements.len(),
        "positions": parsed.positions.len(),
        "positions_lost": parsed.pos_blocks_seen.saturating_sub(parsed.positions.len()),
        "rg_loadable": compat.loadable,
        "codes": compat.codes,
        "warnings": out.warnings,
        "note": "纯内存生成，未写磁盘；ASCII 装载程序 RUN 即 ABORTED（见 emit_ls notes）",
    });
    Ok((ls_text, meta))
}

fn path_hit_json(hit: &rgx_viz::studio::PathHit) -> Value {
    json!({
        "segment_index": hit.segment_index,
        "sample_index": hit.sample_index,
        "s": hit.s,
        "samples_total": hit.samples_total,
        "joints": hit.joints.to_vec(),
        "tcp": hit.tcp.to_vec(),
        "obstacle_index": hit.obstacle_index,
        "obstacle_label": hit.obstacle_label,
        "detail": hit.detail,
        "summary": hit.summary_line(),
    })
}

fn segment_check_json(sc: &rgx_viz::studio::SegmentCheck) -> Value {
    json!({
        "segment_index": sc.segment_index,
        "from_index": sc.from_index,
        "to_index": sc.to_index,
        "from_name": sc.from_name,
        "to_name": sc.to_name,
        "subdivisions": sc.subdivisions,
        "samples_total": sc.samples_total,
        "samples_checked": sc.samples_checked,
        "verdict": sc.verdict.as_str(),
        "collision": sc.verdict.as_str(),
        "clear": sc.verdict.is_clear(),
        "is_pass": sc.verdict.is_clear(),
        "detail": sc.detail,
        "first_hit": sc.first_hit.as_ref().map(path_hit_json),
        "first_error": sc.first_error,
    })
}

/// 共享事务执行核（CLI 与 MCP 唯一入口）。
///
/// 输入 `project_text`（`StudioProjectV1` JSON 文本）、`ops_text`（`StudioOp[]` JSON 文本）、
/// `emit_ls`。所有校验/事务/逐点评估/段间评估/载荷序列化都在这里，调用方只负责
/// 参数提取、错误前缀与（CLI 成功后的）原子写盘。
pub fn apply_core(
    project_text: &str,
    ops_text: &str,
    emit_ls: bool,
) -> Result<StudioApplyOutcome, StudioApplyError> {
    let ops = rgx_viz::studio::ops_from_json(ops_text)
        .map_err(|e| StudioApplyError::new(StudioApplyErrorKind::Validation, e.to_string()))?;

    let mut studio = Studio::new();
    studio
        .load_project_json_text(project_text)
        .map_err(|e| StudioApplyError::new(StudioApplyErrorKind::ProjectLoad, e))?;
    let applied = studio
        .apply_ops(&ops)
        .map_err(|e| StudioApplyError::new(StudioApplyErrorKind::Transaction, e))?;

    let rows: Vec<PointRow> = studio
        .points
        .as_ref()
        .ok_or_else(|| StudioApplyError::new(StudioApplyErrorKind::Runtime, "事务后缺少点位表"))?
        .rows
        .clone();

    // 1) 逐顶点评估（既有口径：LiveIkReport + TCP 标记球 vs 全部障碍）。
    let mut reports = Vec::with_capacity(rows.len());
    let mut fail_reasons: Vec<String> = Vec::new();
    let mut pass = 0usize;
    let mut warn = 0usize;
    let mut incomplete = 0usize;
    let mut fail = 0usize;
    let mut clear = 0usize;
    let mut hit = 0usize;
    let mut missing_model = 0usize;
    let mut not_checked = 0usize;
    let mut collision_errors = 0usize;
    let mut hit_points = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        use rgx_kin::pose::Pose;
        let target = Pose::new(
            row.tcp[0],
            row.tcp[1],
            row.tcp[2],
            row.tcp_wpr[0],
            row.tcp_wpr[1],
            row.tcp_wpr[2],
        );
        let report = studio
            .live_check_tcp_pose(target, row.joints)
            .map_err(|e| {
                StudioApplyError::new(
                    StudioApplyErrorKind::Runtime,
                    format!("点位 {} 实时评估异常：{e}", row.name),
                )
            })?;
        match report.verdict {
            LiveIkVerdict::Pass => pass += 1,
            LiveIkVerdict::Warn => warn += 1,
            LiveIkVerdict::Incomplete => incomplete += 1,
            LiveIkVerdict::Fail => fail += 1,
        }
        let (collision_code, _) = studio_collision_state_fields(&report.collision);
        match &report.collision {
            CollisionState::Clear => clear += 1,
            CollisionState::Hit => {
                hit += 1;
                hit_points.push(json!({"index": i, "name": row.name}));
            }
            CollisionState::MissingModel => missing_model += 1,
            CollisionState::NotChecked => not_checked += 1,
            CollisionState::Error(_) => collision_errors += 1,
        }
        if report.verdict == LiveIkVerdict::Fail {
            fail_reasons.push(format!(
                "点位 {}（{}）判定 FAIL：{} · 碰撞={}",
                row.name,
                i,
                report.summary_line(),
                collision_code
            ));
        }
        reports.push(studio_report_json(i, &row.name, &report));
    }

    // 2) 段间轨迹碰撞评估（复用 rgx-viz::studio::path_check：关节线性插值 + FK + 全障碍干涉）。
    let model = studio
        .model
        .as_ref()
        .ok_or_else(|| StudioApplyError::new(StudioApplyErrorKind::Runtime, "事务后缺少模型"))?;
    let path_report = rgx_viz::studio::path_check::evaluate_path_segments_default(
        &model.model,
        &rows,
        &studio.obstacles,
    )
    .map_err(|e| {
        StudioApplyError::new(
            StudioApplyErrorKind::Runtime,
            format!("段间轨迹评估失败：{e}"),
        )
    })?;

    let segment_checks: Vec<Value> = path_report
        .segments
        .iter()
        .map(segment_check_json)
        .collect();
    let first_hit_json = path_report.first_hit.as_ref().map(path_hit_json);
    let segment_summary = json!({
        "subdivisions": path_report.subdivisions,
        "segments": path_report.segments.len(),
        "samples_checked": path_report.total_samples,
        "verdict_counts": {
            "clear": path_report.clear_count,
            "hit": path_report.hit_count,
            "missing_model": path_report.missing_model_count,
            "error": path_report.error_count,
        },
        "hit_segments": path_report.hit_segment_indices,
        "first_hit": first_hit_json.clone(),
        "first_error": path_report.first_error,
        "any_collision": path_report.has_failure(),
        "collision_checked": path_report.collision_checked,
        "all_clear": path_report.all_clear,
    });

    let mut segment_fail_reasons: Vec<String> = Vec::new();
    for sc in &path_report.segments {
        if let Some(h) = &sc.first_hit {
            segment_fail_reasons.push(format!(
                "段 {}（{}[{}]→{}[{}]）采样 #{}/{}（s={:.3}）TCP=({:.3}, {:.3}, {:.3}) 关节=[{:.3}, {:.3}, {:.3}, {:.3}, {:.3}, {:.3}] · 障碍 #{}「{}」干涉：{}",
                sc.segment_index,
                sc.from_name,
                sc.from_index,
                sc.to_name,
                sc.to_index,
                h.sample_index,
                h.samples_total,
                h.s,
                h.tcp[0],
                h.tcp[1],
                h.tcp[2],
                h.joints[0],
                h.joints[1],
                h.joints[2],
                h.joints[3],
                h.joints[4],
                h.joints[5],
                h.obstacle_index,
                h.obstacle_label,
                h.detail
            ));
        }
        if let Some(err) = &sc.first_error {
            segment_fail_reasons.push(format!("段 {} 干涉判定失败：{}", sc.segment_index, err));
        }
    }

    let path_failed = path_report.has_failure();
    let overall = if fail > 0 || path_failed {
        "FAIL"
    } else if incomplete > 0
        || (path_report.missing_model_count > 0 && !path_report.collision_checked)
    {
        "INCOMPLETE"
    } else if warn > 0 {
        "WARN"
    } else {
        "PASS"
    };

    let project_json_text = studio
        .export_project_json_text()
        .map_err(|e| StudioApplyError::new(StudioApplyErrorKind::ExportProject, e))?;
    let project_json: Value = serde_json::from_str(&project_json_text).map_err(|e| {
        StudioApplyError::new(
            StudioApplyErrorKind::ExportProject,
            format!("project_json 解析失败：{e}"),
        )
    })?;
    let diff_lines = studio.export_diff_lines();
    let diff_text = if diff_lines.is_empty() {
        "（相对载入基线无变化）".to_string()
    } else {
        diff_lines.join("\n")
    };
    let program_name = studio
        .points
        .as_ref()
        .map(|p| p.program_name.clone())
        .unwrap_or_default();

    let mut payload = json!({
        "model_id": rgx_viz::studio::SYNTHETIC_MODEL_ID,
        "program_name": program_name,
        "applied_ops": applied,
        "project_json": project_json,
        "reports": reports,
        "collision_summary": {
            "points": rows.len(),
            "verdict_counts": {
                "pass": pass, "warn": warn, "incomplete": incomplete, "fail": fail
            },
            "collision_counts": {
                "clear": clear, "hit": hit, "missing_model": missing_model,
                "not_checked": not_checked, "error": collision_errors
            },
            "hit_points": hit_points,
            "any_collision": hit > 0 || collision_errors > 0 || path_failed,
            "all_clear": clear == rows.len() && path_report.all_clear,
            "collision_checked": missing_model == 0 && not_checked == 0 && !rows.is_empty(),
        },
        "segment_checks": segment_checks,
        "segment_summary": segment_summary,
        "overall_verdict": overall,
        "pass": overall == "PASS",
        "diff": diff_lines,
        "diff_text": diff_text,
        "ls": Value::Null,
        "ls_meta": Value::Null,
    });

    if fail > 0 || path_failed {
        let mut reasons = fail_reasons;
        reasons.extend(segment_fail_reasons);
        let detail = format!(
            "逐点/段间评估检出 FAIL（逐点 FAIL {} 个；碰撞 hit {} 个；段间命中 {} 段；段间错误 {} 个）——{}",
            fail,
            hit,
            path_report.hit_count,
            path_report.error_count,
            reasons.join("；")
        );
        return Err(StudioApplyError::evaluation(detail, payload));
    }

    let ls_text = if emit_ls {
        let (ls_text, meta) = render_studio_ls(&program_name, &rows)
            .map_err(|e| StudioApplyError::new(StudioApplyErrorKind::ExportLs, e))?;
        payload["ls"] = Value::String(ls_text.clone());
        payload["ls_meta"] = meta;
        Some(ls_text)
    } else {
        None
    };

    Ok(StudioApplyOutcome {
        payload,
        project_json_text,
        ls_text,
    })
}

// ─────────────────────────────────────────────────────────────────────────────
// CLI：`rgx studio apply --ops <file|-> [--project <file>] [--out-project <file>] [--emit-ls <file>] [--json]`
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
struct CliOpts {
    ops: Option<String>,
    project: Option<String>,
    out_project: Option<PathBuf>,
    emit_ls: Option<PathBuf>,
    json: bool,
}

fn parse_cli_args(args: &[&str]) -> Result<CliOpts, String> {
    let mut opts = CliOpts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--ops" => {
                i += 1;
                opts.ops = Some(args.get(i).ok_or("--ops needs <file|->")?.to_string());
            }
            "--project" => {
                i += 1;
                opts.project = Some(args.get(i).ok_or("--project needs <file>")?.to_string());
            }
            "--out-project" => {
                i += 1;
                opts.out_project = Some(PathBuf::from(
                    args.get(i).ok_or("--out-project needs <file>")?,
                ));
            }
            "--emit-ls" => {
                i += 1;
                opts.emit_ls = Some(PathBuf::from(args.get(i).ok_or("--emit-ls needs <file>")?));
            }
            "--json" => opts.json = true,
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }
    if opts.ops.is_none() {
        return Err("--ops <file|-> is required".to_string());
    }
    Ok(opts)
}

fn read_text_input(path: &str, what: &str) -> Result<String, String> {
    if path == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("读 stdin（{what}）失败：{e}"))?;
        Ok(buf)
    } else {
        std::fs::read_to_string(path).map_err(|e| format!("读不到 {what} {path}：{e}"))
    }
}

static SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 为同目录临时/备份文件生成不撞车且不覆盖已有文件的唯一路径（时间戳+pid+idx+counter）。
fn unique_sidecar(dest: &Path, file_name: &str, kind: &str, stamp: u128, idx: usize) -> PathBuf {
    loop {
        let nonce = SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.{kind}-{stamp}-{}-{idx}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        // 极端情况下（用户恰好创建了同名文件）继续拿下一个 counter。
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

/// 发布前预检：所有目标要么不存在，要么是常规文件；目录/符号链接/设备一律拒绝，不动任何目标。
fn precheck_destinations(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    for (dest, _) in outputs {
        if dest.file_name().is_none() {
            return Err(format!("输出路径没有文件名：{}", dest.display()));
        }
        match std::fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => {
                return Err(format!(
                    "目标路径不是常规文件，拒绝覆盖：{}",
                    dest.display()
                ));
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => return Err(format!("检查目标路径 {} 失败：{e}", dest.display())),
        }
    }
    Ok(())
}

/// 回滚已发布目标（删除新内容并按备份恢复旧内容），清理未发布临时文件并恢复其余备份。
/// 返回所有回滚/清理错误，调用方必须保留原始错误并一并报告，不能吞错。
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
            // 已发布的新目标必须删掉，旧目标若存在则由备份恢复。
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
/// 1. 发布前预检所有目标均为普通文件或不存在；
/// 2. 全部临时文件写完并 `sync_all`；
/// 3. 先把已存在旧目标改名为同目录唯一备份，再逐个 rename 发布；
/// 4. 任一步失败：删除已发布新目标、恢复旧备份、清理所有临时/备份文件并返回 Err；
/// 5. 全部成功后才删除备份。
fn atomic_write_batch(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    atomic_write_batch_with(outputs, |from, to| std::fs::rename(from, to))
}

fn atomic_write_batch_with<R>(outputs: &[(PathBuf, Vec<u8>)], mut rename: R) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    if outputs.is_empty() {
        return Ok(());
    }
    precheck_destinations(outputs)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 0：写全部同目录临时文件并 fsync，任何失败清理已写临时文件。
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(outputs.len());
    for (idx, (dest, bytes)) in outputs.iter().enumerate() {
        let file_name = dest
            .file_name()
            .ok_or_else(|| format!("输出路径没有文件名：{}", dest.display()))?
            .to_string_lossy()
            .into_owned();
        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty())
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            let mut msg = format!(
                "为输出 {} 创建目录 {} 失败：{e}",
                dest.display(),
                parent.display()
            );
            append_cleanup_errors(&mut msg, cleanup_staged_temps(&staged));
            return Err(msg);
        }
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
                    let mut msg = format!(
                        "为输出 {} 创建临时文件 {} 失败：{e}",
                        dest.display(),
                        tmp.display()
                    );
                    append_cleanup_errors(&mut msg, cleanup_staged_temps(&staged));
                    return Err(msg);
                }
            }
        };
        let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
        drop(f);
        if let Err(e) = write_res {
            let mut errors = Vec::new();
            if let Err(re) = remove_if_exists(&tmp) {
                errors.push(re);
            }
            errors.extend(cleanup_staged_temps(&staged));
            let mut msg = format!(
                "为输出 {} 写临时文件 {} 失败：{e}",
                dest.display(),
                tmp.display()
            );
            append_cleanup_errors(&mut msg, errors);
            return Err(msg);
        }
        staged.push((tmp, dest.clone()));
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
                    let mut msg = format!("备份旧目标 {} 失败：{e}", dest.display());
                    append_cleanup_errors(&mut msg, errors);
                    return Err(msg);
                }
                backups[idx] = Some(backup);
            }
            Ok(_) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!("目标路径不是常规文件，拒绝覆盖：{}", dest.display());
                append_cleanup_errors(&mut msg, errors);
                return Err(msg);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!("检查目标路径 {} 失败：{e}", dest.display());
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
            let mut msg = format!("原子替换 {} 失败：{e}", dest.display());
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
        let mut msg = "原子批量写盘完成但清理备份失败".to_string();
        append_cleanup_errors(&mut msg, errors);
        return Err(msg);
    }
    Ok(())
}

fn print_cli_human(outcome: &StudioApplyOutcome, opts: &CliOpts) {
    let p = &outcome.payload;
    let verdict = p["overall_verdict"].as_str().unwrap_or("?");
    let applied = p["applied_ops"].as_u64().unwrap_or(0);
    let points = p["collision_summary"]["points"].as_u64().unwrap_or(0);
    let segs = p["segment_summary"]["segments"].as_u64().unwrap_or(0);
    let seg_hit = p["segment_summary"]["verdict_counts"]["hit"]
        .as_u64()
        .unwrap_or(0);
    println!(
        "studio apply: {verdict} · ops {applied} 条 · 点位 {points} 个 · 段间 {segs} 段（命中 {seg_hit} 段）"
    );
    if let Some(path) = &opts.out_project {
        println!("out-project: {}", path.display());
    }
    if let Some(path) = &opts.emit_ls {
        println!("emit-ls: {}", path.display());
    }
    if let Some(ls_meta) = p.get("ls_meta").filter(|v| !v.is_null()) {
        println!(
            "ls_meta: program={} bytes={} rg_loadable={}",
            ls_meta["program"].as_str().unwrap_or("?"),
            ls_meta["bytes"].as_u64().unwrap_or(0),
            ls_meta["rg_loadable"].as_bool().unwrap_or(false)
        );
    }
}

/// CLI 入口：`rgx studio apply ...`。
pub fn run(args: &[&str]) -> ExitCode {
    let opts = match parse_cli_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{CLI_USAGE}");
            return ExitCode::from(2);
        }
    };
    let ops_path = opts.ops.as_deref().unwrap_or("-");
    let ops_text = match read_text_input(ops_path, "ops 文件") {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let project_text = match opts.project.as_deref() {
        Some(path) => match read_text_input(path, "工程文件") {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => match default_studio_project_json() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("默认合成工程构造失败：{e}");
                return ExitCode::from(2);
            }
        },
    };
    let emit_ls = opts.emit_ls.is_some();
    let outcome = match apply_core(&project_text, &ops_text, emit_ls) {
        Ok(o) => o,
        Err(e) => {
            if e.kind == StudioApplyErrorKind::Evaluation {
                // 评估 FAIL：--json 时把完整报告（含 segment_checks / 首次干涉详情）打到 stdout，
                // 人读模式把失败原因打到 stderr；两者都不写任何目标文件。
                if opts.json
                    && let Some(payload) = &e.fail_payload
                {
                    println!("{payload}");
                }
                eprintln!("{}", e.cli_message());
                return ExitCode::from(e.cli_exit_code());
            }
            eprintln!("{}", e.cli_message());
            return ExitCode::from(e.cli_exit_code());
        }
    };

    // 只有全通过才走到这里：把待写盘内容一次性原子落盘。
    let mut outputs: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if let Some(dest) = &opts.out_project {
        outputs.push((dest.clone(), outcome.project_json_text.as_bytes().to_vec()));
    }
    if let Some(dest) = &opts.emit_ls {
        let Some(ls_text) = outcome.ls_text.as_ref() else {
            eprintln!("内部错误：请求了 --emit-ls 但共享核未生成 .ls 文本");
            return ExitCode::from(2);
        };
        outputs.push((dest.clone(), ls_text.as_bytes().to_vec()));
    }
    if let Err(e) = atomic_write_batch(&outputs) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }

    if opts.json {
        println!("{}", outcome.payload);
    } else {
        print_cli_human(&outcome, &opts);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_kin::fk;
    use rgx_viz::studio::template::builtin_model;

    fn midpoint_tcp_for_rect() -> ([f64; 3], Vec<PointRow>) {
        let model = builtin_model().expect("builtin model");
        // 与 GenRectPath 同样的 5 个角（宽/高 100mm，中心 [-300,0,200]，工具朝下）。
        let rect_corners = [
            [-350.0, -50.0, 200.0],
            [-250.0, -50.0, 200.0],
            [-250.0, 50.0, 200.0],
            [-350.0, 50.0, 200.0],
            [-350.0, -50.0, 200.0],
        ];
        let wpr = [180.0, 0.0, 0.0];
        let cur = [0.0; 6];
        let mut studio = Studio::new();
        studio
            .load_project_json_text(&default_studio_project_json().expect("default project"))
            .expect("load default");
        let ops_text = r#"[{"op":"GenRectPath","center":[-300.0,0.0,200.0],"width_mm":100.0,"height_mm":100.0}]"#;
        studio
            .apply_ops(&rgx_viz::studio::ops_from_json(ops_text).expect("ops"))
            .expect("gen rect");
        let rows = studio.points.as_ref().unwrap().rows.clone();
        assert_eq!(rows.len(), 6);
        // 断言行 1/2 的 TCP 与预期矩形角一致（防止测试夹具与 ops 行为漂移）。
        assert!((rows[1].tcp[0] - rect_corners[0][0]).abs() < 1e-6);
        assert!((rows[2].tcp[1] - rect_corners[1][1]).abs() < 1e-6);
        // 段 P1→P2（行 1→2）的关节线性插值中点 TCP（与段间评估同源）。
        let mut mid_j = [0.0; 6];
        for (i, slot) in mid_j.iter_mut().enumerate() {
            *slot = rows[1].joints[i] + (rows[2].joints[i] - rows[1].joints[i]) * 0.5;
        }
        let mid = fk::forward(&model.model, &mid_j)
            .expect("fk mid")
            .tcp_pose();
        assert!(rows[1].joints != cur);
        assert!(
            (rows[1].tcp_wpr[0] - wpr[0]).abs() < 1e-6,
            "矩形点 WPR 应为工具朝下"
        );
        ([mid.x, mid.y, mid.z], rows)
    }

    #[test]
    fn core_detects_segment_only_hit_and_passes_when_obstacle_moves_away() {
        let (mid, rows) = midpoint_tcp_for_rect();
        // 反假绿前提：P[1]..P[5]（全部 6 个顶点）对卡在 P1→P2 中点的障碍均 Clear。
        let mid_ob = rgx_viz::studio::ObstacleModel::box_at(mid, 25.0).expect("ob box");
        for r in &rows {
            assert!(
                !mid_ob.tcp_hits(r.tcp).expect("tcp_hits"),
                "顶点 {} 不该碰中点障碍",
                r.name
            );
        }
        let project_text = default_studio_project_json().expect("default project");
        let blocking_ops = format!(
            r#"[{{"op":"AddBoxObstacle","center":[{}, {}, {}],"half_mm":25.0}},{{"op":"GenRectPath","center":[-300.0,0.0,200.0],"width_mm":100.0,"height_mm":100.0}}]"#,
            mid[0], mid[1], mid[2]
        );
        let err = apply_core(&project_text, &blocking_ops, true).expect_err("must FAIL");
        assert_eq!(err.kind, StudioApplyErrorKind::Evaluation);
        let msg = err.mcp_message();
        assert!(msg.contains("FAIL"), "{msg}");
        assert!(
            msg.contains("段 1（R0[1]→R1[2]）采样 #"),
            "失败原因必须附 P1→P2 段下标与采样点：{msg}"
        );
        assert!(msg.contains("s="), "失败原因必须附采样进度 s：{msg}");
        assert!(msg.contains("障碍 #0"), "失败原因必须附首次干涉详情：{msg}");
        let payload = err.fail_payload.as_ref().expect("failure payload");
        assert_eq!(payload["overall_verdict"], "FAIL");
        assert_eq!(payload["pass"], false);
        assert_eq!(payload["collision_summary"]["collision_counts"]["hit"], 0);
        let segs = payload["segment_checks"]
            .as_array()
            .expect("segment_checks");
        let seg_p1_p2 = segs
            .iter()
            .find(|sc| sc["from_index"] == 1 && sc["to_index"] == 2)
            .expect("P1→P2 段必须存在");
        assert_eq!(seg_p1_p2["segment_index"], 1);
        assert_eq!(seg_p1_p2["verdict"], "hit");
        let hit = &seg_p1_p2["first_hit"];
        assert_eq!(hit["segment_index"], 1);
        assert!(hit["sample_index"].as_u64().unwrap() <= 16);
        assert!(hit["s"].as_f64().unwrap() > 0.0 && hit["s"].as_f64().unwrap() <= 0.5);
        assert_eq!(hit["obstacle_index"], 0);
        assert!(payload["ls"].is_null(), "失败载荷不生成/不写 .ls");

        // 移开障碍后同一输入必须 PASS 且 .ls 被 rgx-fmt 重解析。
        let far_ops = r#"[{"op":"AddBoxObstacle","center":[2500.0,2500.0,1500.0],"half_mm":25.0},{"op":"GenRectPath","center":[-300.0,0.0,200.0],"width_mm":100.0,"height_mm":100.0}]"#;
        let ok = apply_core(&project_text, far_ops, true).expect("clear must pass");
        assert_ne!(ok.payload["overall_verdict"], "FAIL");
        assert_eq!(ok.payload["pass"], ok.payload["overall_verdict"] == "PASS");
        assert_eq!(
            ok.payload["collision_summary"]["any_collision"], false,
            "移开障碍后逐点与段间都不得再判碰撞"
        );
        assert_eq!(ok.payload["segment_summary"]["all_clear"], true);
        assert_eq!(ok.payload["segment_summary"]["verdict_counts"]["hit"], 0);
        assert_eq!(ok.payload["segment_checks"].as_array().unwrap().len(), 5);
        let ls = ok.ls_text.as_ref().expect("ls text");
        let parsed = rgx_fmt::ls::LsFile::parse_bytes(ls.as_bytes()).expect("rgx-fmt reparse");
        assert_eq!(parsed.program_name, "RGXDEMO01");
        assert_eq!(parsed.positions.len(), 6);
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nonce = SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "rgx-studio-atomic-{name}-{}-{nonce}",
                std::process::id()
            ));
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

    fn sidecar_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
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
        names.sort();
        names
    }

    fn assert_no_sidecars(dirs: &[&Path]) {
        for dir in dirs {
            let leftovers = sidecar_names(dir);
            assert!(
                leftovers.is_empty(),
                "目录 {} 遗留临时/备份文件：{leftovers:?}",
                dir.display()
            );
        }
    }

    #[test]
    fn atomic_write_batch_rolls_back_and_cleans_up_when_second_publish_rename_fails() {
        let dir = TestDir::new("rollback");
        let dest1 = dir.path().join("a.json");
        let dest2 = dir.path().join("b.ls");
        std::fs::write(&dest1, b"OLD1").expect("seed old 1");
        std::fs::write(&dest2, b"OLD2").expect("seed old 2");
        let outputs = vec![
            (dest1.clone(), b"NEW1".to_vec()),
            (dest2.clone(), b"NEW2".to_vec()),
        ];
        let mut publish_renames = 0usize;
        let err = atomic_write_batch_with(&outputs, |from, to| {
            let from_name = from.file_name().unwrap_or_default().to_string_lossy();
            if from_name.contains(".tmp-") {
                publish_renames += 1;
                if publish_renames == 2 {
                    return Err(std::io::Error::other(
                        "injected second publish rename failure",
                    ));
                }
            }
            std::fs::rename(from, to)
        })
        .expect_err("第二个目标发布 rename 失败必须返回 Err");
        assert_eq!(publish_renames, 2, "应实际执行到第二次发布 rename：{err}");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(
            err.contains("injected second publish rename failure"),
            "{err}"
        );
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD1");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"OLD2");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_write_batch_rejects_directory_destination_before_touching_other_target() {
        let dir = TestDir::new("precheck");
        let dest1 = dir.path().join("a.json");
        let dest2 = dir.path().join("target-dir");
        std::fs::write(&dest1, b"OLD1").expect("seed old 1");
        std::fs::create_dir(&dest2).expect("create dir target");
        let outputs = vec![
            (dest1.clone(), b"NEW1".to_vec()),
            (dest2.clone(), b"NEW2".to_vec()),
        ];
        let err = atomic_write_batch(&outputs).expect_err("目标为目录必须返回 Err");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明非常规目标 {}：{err}",
            dest2.display()
        );
        assert!(err.contains("不是常规文件"), "{err}");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD1");
        assert!(dest2.is_dir(), "原目录目标不应被替换");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_write_batch_cleans_up_staged_temps_when_second_parent_creation_fails() {
        let dir = TestDir::new("staging-fail");
        let dest1 = dir.path().join("a.json");
        let blocker = dir.path().join("blocker");
        let dest2 = blocker.join("child.ls");
        std::fs::write(&dest1, b"OLD1").expect("seed old 1");
        std::fs::write(&blocker, b"NOT_A_DIR").expect("seed parent blocker file");
        let outputs = vec![
            (dest1.clone(), b"NEW1".to_vec()),
            (dest2.clone(), b"NEW2".to_vec()),
        ];
        let err = atomic_write_batch(&outputs).expect_err("第二目标父路径不可创建必须返回 Err");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(err.contains("创建目录"), "{err}");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD1");
        assert_eq!(std::fs::read(&blocker).expect("read blocker"), b"NOT_A_DIR");
        assert!(!dest2.exists(), "失败目标不应被创建");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_write_batch_success_writes_nested_targets_replaces_old_and_handles_empty() {
        let dir = TestDir::new("success");
        let dest1 = dir.path().join("existing.json");
        std::fs::write(&dest1, b"OLD1").expect("seed old 1");
        let dest2 = dir.path().join("nested/deep/new.ls");
        let outputs = vec![
            (dest1.clone(), b"NEW1".to_vec()),
            (dest2.clone(), b"NEW2".to_vec()),
        ];
        atomic_write_batch(&outputs).expect("批量写盘应成功");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"NEW1");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"NEW2");
        assert_no_sidecars(&[dir.path(), dest2.parent().expect("dest2 parent")]);
        atomic_write_batch(&[]).expect("空 inputs 必须返回 Ok");
    }

    #[test]
    fn atomic_write_batch_rolls_back_newly_created_target_removing_new_file() {
        let dir = TestDir::new("rollback-new");
        let dest1 = dir.path().join("new.json");
        let dest2 = dir.path().join("old.ls");
        std::fs::write(&dest2, b"OLD2").expect("seed old 2");
        let outputs = vec![
            (dest1.clone(), b"NEW1".to_vec()),
            (dest2.clone(), b"NEW2".to_vec()),
        ];
        let mut publish_renames = 0usize;
        let err = atomic_write_batch_with(&outputs, |from, to| {
            let from_name = from.file_name().unwrap_or_default().to_string_lossy();
            if from_name.contains(".tmp-") {
                publish_renames += 1;
                if publish_renames == 2 {
                    return Err(std::io::Error::other("injected second publish failure"));
                }
            }
            std::fs::rename(from, to)
        })
        .expect_err("第二个目标发布 rename 失败必须返回 Err");
        assert_eq!(publish_renames, 2, "{err}");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(!dest1.exists(), "原本不存在的新目标在回滚后必须被删除");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"OLD2");
        assert_no_sidecars(&[dir.path()]);
    }
}
