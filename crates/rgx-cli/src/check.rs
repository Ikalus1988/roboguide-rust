//! `rgx check <program>`：程序体检——可达 + 本体碰撞 + 刀尖碰撞，一页结论。
//!
//! 三块能力此前是三条独立命令（`rgx reach` / `rgx selfcheck` / `rgx plan --obstacle`），
//! 各自能跑、各自出结论；缺的是「一条程序 → 一页结论」的合并层。
//!
//! 口径纪律（与仓库其它命令一致）：
//! - **没查 ≠ 查过了没事**：缺输入的检查项标 `SKIPPED`，整体结论最多是 `INCOMPLETE`，
//!   不会因为「没撞」就报 PASS。
//! - 未校准的东西自带标记：FK 还没与 ROBOGUIDE 校准（issue #2 S4），结论只在
//!   「这套运动学」下成立，输出里写明。
//! - 退出码：`0`=PASS，`1`=FAIL（有检查项没过），`2`=用法/输入错误，`3`=INCOMPLETE
//!   （都跑了且通过，但有检查项因缺输入没跑）。

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

use rgx_geom::{Bvh, LinkMesh, RobotMesh, SelfCollisionOptions, TriMesh};
use rgx_kin::reach::{ReachOptions, ReachVerdict, check_points_with_prepared};
use serde_json::{Value, json};

const USAGE: &str = "usage: rgx check <program.ls|moves.json|dir|files...> --model <label|def> \
    [--robot-mesh <rig.json>] [--obstacle <mesh.json|stl|obj>] [--tcp-radius mm] \
    [--gap mm] [--dt ms] [--check-adjacent] [--limits-file <json>] \
    [--assume-seconds d] [--pr-table <file>] [--frames <file>] \
    [--jobs <N|auto>] [--compat] [--baseline <batch.json>] [--json]";

/// 命令行选项（`pub` 是因为 `rgx mcp` 的 `check_program` 与 CLI 共用同一个 [`run_check`]）。
pub struct CheckOpts {
    pub model: Option<String>,
    pub robot_mesh: Option<String>,
    pub obstacle: Option<String>,
    pub tcp_radius: f64,
    pub gap: f64,
    pub dt_ms: f64,
    pub check_adjacent: bool,
    pub limits_file: Option<String>,
    pub assume_seconds: Option<f64>,
    /// 控制器回读的 PR 表（`.va` 文本或 JSON）；有它 `J PR[n]` 就能算。
    pub pr_table: Option<String>,
    /// 控制器回读的帧表（`$MNUFRAME`/`$MNUTOOL`）；有它非零 UF/UT 才会被应用。
    pub frames: Option<String>,
    pub json: bool,
    /// 批量模式：额外联跑 `rgx compat ls` 级别的 RG 装载器兼容性判据（默认关）。
    pub compat: bool,
    /// 批量模式：与上一次 `rgx/check-batch/v0.1` 报告按规范化 `program` 路径对比（仅批量）。
    pub baseline: Option<String>,
}

impl Default for CheckOpts {
    fn default() -> Self {
        CheckOpts {
            model: None,
            robot_mesh: None,
            obstacle: None,
            tcp_radius: 20.0,
            gap: 0.0,
            dt_ms: 50.0,
            check_adjacent: false,
            limits_file: None,
            assume_seconds: None,
            pr_table: None,
            frames: None,
            json: false,
            compat: false,
            baseline: None,
        }
    }
}

/// 一个检查项的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    Skipped,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Skipped => "SKIPPED",
        }
    }
}

/// 可达性检查的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ReachSection {
    pub status: Status,
    pub total: usize,
    pub ok: usize,
    pub limit: usize,
    pub fail: usize,
    pub details: Vec<String>,
    pub limits_applied: bool,
    pub limits_source: Option<String>,
    pub skip_reason: Option<String>,
}

impl ReachSection {
    /// 逐段原因（供 [`Section::reason`]）：跳过就抄 `skip_reason`，失败就给不可达/超限点数，通过为空。
    fn reason(&self) -> Option<String> {
        if let Some(r) = &self.skip_reason {
            return Some(r.clone());
        }
        let mut parts = Vec::new();
        if self.fail > 0 {
            parts.push(format!("{} 点不可达", self.fail));
        }
        if self.limit > 0 {
            parts.push(format!("{} 点超出关节限位", self.limit));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("；"))
        }
    }
}

/// 本体自碰撞的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SelfSection {
    pub status: Status,
    pub samples: usize,
    pub pairs_checked: usize,
    pub links_with_mesh: Vec<usize>,
    pub missing_links: Vec<usize>,
    pub hits: Vec<(usize, usize, usize, String)>,
    pub ik_filled: usize,
    pub skip_reason: Option<String>,
}

impl SelfSection {
    /// 逐段原因：跳过就抄 `skip_reason`，有干涉就给「几对连杆 / 几个采样」，通过为空。
    fn reason(&self) -> Option<String> {
        if let Some(r) = &self.skip_reason {
            return Some(r.clone());
        }
        if self.hits.is_empty() {
            None
        } else {
            let samples: usize = self.hits.iter().map(|h| h.2).sum();
            Some(format!(
                "{} 对连杆干涉（合计 {} 个采样）",
                self.hits.len(),
                samples
            ))
        }
    }
}

/// 刀尖（工具）碰撞的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSection {
    pub status: Status,
    pub samples: usize,
    pub violations: Vec<(usize, [f64; 3], String)>,
    pub skip_reason: Option<String>,
}

impl ToolSection {
    /// 逐段原因：跳过就抄 `skip_reason`，有碰撞就给「几个采样撞」，通过为空。
    fn reason(&self) -> Option<String> {
        if let Some(r) = &self.skip_reason {
            return Some(r.clone());
        }
        if self.violations.is_empty() {
            None
        } else {
            Some(format!(
                "{} 个采样撞到障碍物（共查 {} 个）",
                self.violations.len(),
                self.samples
            ))
        }
    }
}

/// 逐段结论（`--json` 输出的 `sections` 数组元素）。
///
/// **为什么要这个**：验收口径 C1 要求「同一份 `.ls`，rgx 的体检结论与 ROBOGUIDE 现场报告
/// 逐字段一致」，而只有 `verdict` + `failed_sections`/`skipped_sections` 两个名字表时，
/// 输出只能回答「有 2 段跳过」，回答不了「哪一段、为什么跳过」⇒ 无法逐段对拍。
///
/// 段名沿用既有口径（中文名）并保留既有 JSON 键当 `key`，不另起一套名字。
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// 既有 JSON 键（`reach` / `self_collision` / `tool_collision`），给脚本稳定定位用。
    pub key: &'static str,
    /// 人读段名（可达性 / 本体碰撞 / 刀尖碰撞）。
    pub name: &'static str,
    pub status: Status,
    /// 跳过或失败的人话原因；**通过时为空**（正常通过不必解释）。
    pub reason: Option<String>,
}

/// 一侧输入文件的**指纹**（PR 表 / 帧表）。
///
/// 为什么要有：C1 要对拍的不只是结论，还有**输入前提**。两边拿不同 PR 表 / 帧表跑出来的
/// 结论长得一样但不可比——带上路径、字节数与指纹，才能先问「是不是同一份上下文」。
///
/// ⚠ `fnv64` 是 **FNV-1a 64 位指纹，不是加密哈希**：只用来区分「同一份 / 不同份」，
/// 不防篡改、不能当签名、不能拿来鉴权。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub path: String,
    pub bytes: u64,
    /// 16 位小写十六进制（`format!("{:016x}", fnv1a64(..))`）。
    pub fnv64: String,
}

/// 一次体检的**输入前提**（`--json` 的 `context` 块）。
#[derive(Debug, Clone, PartialEq)]
pub struct CheckContext {
    pub model: String,
    pub dt_ms: f64,
    /// 没给 `--pr-table` ⇒ `None`（`null`），不是空指纹。
    pub pr_table: Option<FileFingerprint>,
    /// 没给 `--frames` ⇒ `None`。
    pub frames: Option<FileFingerprint>,
    /// 限位表来源（与 `sections[reach].detail.limits_source` 同一个字段，不另算）。
    pub limits_source: Option<String>,
    /// 是否已与 ROBOGUIDE 校准（目前恒为 `false`，见 [`CALIBRATION_NOTE`]）。
    pub calibrated: bool,
}

/// FNV-1a 64 位（**指纹，不是加密哈希**：只用来区分「同一份 / 不同份」字节，
/// 不防篡改、不能当签名，也不引第三方依赖）。
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 读一个输入文件并算指纹（`bytes` 与 `fnv64` 都来自**原始字节**）。
fn fingerprint_file(path: &str) -> Result<FileFingerprint, String> {
    let data = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(FileFingerprint {
        path: normalize_display(Path::new(path)),
        bytes: data.len() as u64,
        fnv64: format!("{:016x}", fnv1a64(&data)),
    })
}

/// 一次程序体检的**纯数据**结果（无 stdout、无退出码）。
///
/// 为什么要这个类型：CLI（`rgx check`）与 MCP（`check_program`）必须对同一份输入给出**同一个结论**
/// （ADR-002 / SOP §11.3「同一口径只留一份实现」）。判据留在 [`run_check`] 里，两边只负责把
/// [`CheckReport`] 拿去打印或序列化。
#[derive(Debug, Clone)]
pub struct CheckReport {
    pub program: String,
    pub model: String,
    pub dt_ms: f64,
    /// `PASS` / `FAIL` / `INCOMPLETE`（三态；没有 `ERR`，用法错是退出码 2）。
    pub verdict: &'static str,
    /// 与 `verdict` 配套：0 / 1 / 3。
    pub exit_code: u8,
    pub notes: Vec<String>,
    pub unresolved: Vec<crate::Unresolved>,
    pub reach: ReachSection,
    pub self_collision: SelfSection,
    pub tool_collision: ToolSection,
    /// 逐段明细（顺序固定：可达性 → 本体碰撞 → 刀尖碰撞）。
    /// `failed_sections` / `skipped_sections` 由它派生，不另存第二份判据。
    pub sections: Vec<Section>,
    /// 输入前提（模型 / 采样步长 / PR 表 / 帧表 / 限位表 / 校准状态）。
    pub context: CheckContext,
    pub failed_sections: Vec<&'static str>,
    pub skipped_sections: Vec<&'static str>,
}

/// `--jobs` 口径：固定并发数或按可用核数自动。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Jobs {
    Auto,
    Fixed(usize),
}

/// 解析后的命令行：位置参数（单文件 / 目录 / 多文件）+ 共用选项 + 并发度。
struct CliArgs {
    positionals: Vec<String>,
    opts: CheckOpts,
    jobs: Jobs,
}

/// `rgx check <program.ls|moves.json|dir|files...> --model <M> [...]`：
/// 单文件走原有单份报告（100% 向后兼容）；目录或多文件走批量并行体检表。
pub fn run(args: &[&str]) -> ExitCode {
    let cli = match parse_cli(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    if cli.positionals.is_empty() {
        eprintln!("rgx check 需要程序文件或目录\n{USAGE}");
        return ExitCode::from(2);
    }
    // 兼容门：恰好一个非目录路径 ⇒ 旧单文件入口，报告结构与退出码不变。
    if cli.positionals.len() == 1 && !Path::new(&cli.positionals[0]).is_dir() {
        if cli.opts.compat {
            eprintln!("--compat 仅用于批量模式（目录或多个文件）；单文件契约保持不变");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        if cli.opts.baseline.is_some() {
            eprintln!("--baseline 仅用于批量模式（目录或多个文件）；单文件契约保持不变");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        let spec = Path::new(&cli.positionals[0]);
        let threads = match cli.jobs {
            Jobs::Fixed(n) => Some(n.max(1)),
            Jobs::Auto => None,
        };
        return match run_check_with_threads(spec, &cli.opts, threads) {
            Ok(report) => {
                print_report(&report, cli.opts.json);
                ExitCode::from(report.exit_code)
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(2)
            }
        };
    }
    match run_batch_cli(&cli.positionals, &cli.opts, cli.jobs) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// 一次体检共享的输入资源：模型 / PR 表 / 帧表 / 限位 / 连杆网格 / 障碍+BVH。
///
/// 批量目录体检只加载一次，各文件复用；共享选项的解析错误在启动 worker 前就报给调用方
/// （CLI 落 exit 2 且不产半份报告），不再被逐文件吞成 `ERROR`。
struct SharedCheckResources {
    entry: std::sync::Arc<crate::mcp::ModelEntry>,
    prs: Option<rgx_fmt::va::PrTable>,
    frames: Option<crate::frames::FrameSet>,
    pr_table_fp: Option<FileFingerprint>,
    frames_fp: Option<FileFingerprint>,
    reach_base: ReachOptions,
    limits_source: Option<String>,
    robot_mesh: Option<RobotMesh>,
    obstacle: Option<SharedObstacle>,
}

struct SharedObstacle {
    mesh: TriMesh,
    bvh: Bvh,
    marker_mesh: TriMesh,
    marker_bvh: Bvh,
}

impl SharedCheckResources {
    fn load(
        opts: &CheckOpts,
        entry: std::sync::Arc<crate::mcp::ModelEntry>,
    ) -> Result<Self, String> {
        let model = entry.model();
        let dt_s = opts.dt_ms / 1000.0;
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return Err("--dt must be a positive number of milliseconds".to_string());
        }
        if let Some(d) = opts.assume_seconds
            && (!d.is_finite() || d <= 0.0)
        {
            return Err("--assume-seconds must be a positive number".to_string());
        }
        let _ = validate_gap(opts.gap)?;
        let _ = validate_tcp_radius(opts.tcp_radius)?;
        // PR 表：控制器 `read_reg(n,'PR')` 的原样回读，或等价 JSON。
        // 没有它 ⇒ `J PR[n]` 只能是 unresolved（值在控制器）；有它 ⇒ 与 `P[n]` 等价。
        let prs = match &opts.pr_table {
            Some(path) => Some(crate::load_pr_table(Path::new(path))?),
            None => None,
        };
        // 帧表：非零 UF/UT 的位姿要换算到基座系（语义来自控制器 A/B 实测）。
        let frames = match &opts.frames {
            Some(path) => Some(crate::load_frames(Path::new(path))?),
            None => None,
        };
        // 输入前提的指纹：先把字节读一遍（PR/帧表都已成功解析过，这里重读是为了拿**原始字节**
        // 算指纹；文件在两步之间被改掉也是输入错，宁可报错也不产生半份结论）。
        let pr_table_fp = match &opts.pr_table {
            Some(path) => Some(fingerprint_file(path)?),
            None => None,
        };
        let frames_fp = match &opts.frames {
            Some(path) => Some(fingerprint_file(path)?),
            None => None,
        };
        let mut reach_base = ReachOptions {
            keep_solutions: 1,
            ..ReachOptions::default()
        };
        let limits_source =
            crate::reach::apply_limits(&mut reach_base, model, opts.limits_file.as_deref())?;
        let robot_mesh = match opts.robot_mesh.as_deref() {
            None => None,
            Some(rig_path) => {
                let rig = crate::selfcheck::load_rig(Path::new(rig_path))?;
                Some(RobotMesh::new(
                    rig.iter()
                        .map(|s| {
                            LinkMesh::with_local(
                                s.link_index,
                                crate::selfcheck::clone_mesh(&s.mesh),
                                s.local,
                            )
                        })
                        .collect(),
                ))
            }
        };
        let obstacle = match opts.obstacle.as_deref() {
            None => None,
            Some(obs_path) => {
                let (mesh, bvh) = crate::load_obstacle(Path::new(obs_path))?;
                let (marker_mesh, marker_bvh) = crate::tcp_marker(opts.tcp_radius)?;
                Some(SharedObstacle {
                    mesh,
                    bvh,
                    marker_mesh,
                    marker_bvh,
                })
            }
        };
        Ok(Self {
            entry,
            prs,
            frames,
            pr_table_fp,
            frames_fp,
            reach_base,
            limits_source,
            robot_mesh,
            obstacle,
        })
    }

    fn model(&self) -> &rgx_kin::model::RobotModel {
        self.entry.model()
    }

    fn prepared(&self) -> &rgx_kin::fk::PreparedModel<'static> {
        self.entry.prepared()
    }
}

/// 只算不打印：把体检结果算成 [`CheckReport`]；输入问题一律 `Err`（不产生半份结论）。
///
/// 退出码语义不变：0=PASS / 1=FAIL / 2=用法或输入错 / 3=INCOMPLETE（见 [`CheckReport::exit_code`]）。
pub fn run_check(spec: &Path, opts: &CheckOpts) -> Result<CheckReport, String> {
    run_check_with_threads(spec, opts, None)
}

fn run_check_with_threads(
    spec: &Path,
    opts: &CheckOpts,
    reach_threads: Option<usize>,
) -> Result<CheckReport, String> {
    let Some(model_spec) = opts.model.clone() else {
        return Err(format!(
            "rgx check 需要 --model（要用 FK/IK 把程序算成位姿）\n{USAGE}"
        ));
    };
    let entry = crate::mcp::cached_model(&model_spec)?;
    let resources = SharedCheckResources::load(opts, entry)?;
    run_check_with_resources(spec, opts, &resources, reach_threads)
}

/// 同 [`run_check`]，但复用已预加载的共享资源（单文件与批量同一条判据实现）。
fn run_check_with_resources(
    spec: &Path,
    opts: &CheckOpts,
    resources: &SharedCheckResources,
    reach_threads: Option<usize>,
) -> Result<CheckReport, String> {
    let model = resources.model();
    let prs = resources.prs.as_ref();
    let frames = resources.frames.as_ref();
    let pr_table_fp = resources.pr_table_fp.clone();
    let frames_fp = resources.frames_fp.clone();
    let (moves, mut notes, unresolved) = crate::load_moves_full_with_prepared(
        spec,
        opts.assume_seconds,
        Some(model),
        prs,
        frames,
        Some(resources.prepared()),
    )?;

    let dt_s = opts.dt_ms / 1000.0;
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return Err("--dt must be a positive number of milliseconds".to_string());
    }

    // ---- 1. 可达性 ----
    let mut reach_opts = resources.reach_base.clone();
    reach_opts.keep_solutions = 1;
    reach_opts.max_threads = reach_threads.map(|n| n.max(1));
    let limits_source = resources.limits_source.clone();
    let targets = if is_ls(spec) {
        // 有 PR 表就让它也进分母：否则「12/13」的分母是 /POS 记录数，
        // 与运动语句数不对应（`J PR[n]` 没有 /POS 记录）。
        // 可达性目标点必须与轨迹/碰撞同用已加载的帧表（否则非零 UF/UT 程序
        // 的轨迹按基座系、可达性却拿原始用户系位姿 ⇒ 漏报帧换算）。
        let res = crate::program::ls_targets_with_prs_and_frames(spec, model, prs, frames)?;
        for note in res.notes {
            if !notes.iter().any(|existing| existing == &note) {
                notes.push(note);
            }
        }
        res.points
    } else {
        crate::program::move_targets(&moves, model)
    };
    let reach = if targets.is_empty() {
        ReachSection {
            status: Status::Skipped,
            total: 0,
            ok: 0,
            limit: 0,
            fail: 0,
            details: Vec::new(),
            limits_applied: limits_source.is_some(),
            limits_source: limits_source.clone(),
            skip_reason: Some("程序里没有笛卡尔点位（全是关节表示）".to_string()),
        }
    } else {
        let report = check_points_with_prepared(model, resources.prepared(), &targets, &reach_opts)
            .map_err(|e| format!("reach check failed: {e}"))?;
        let mut details = Vec::new();
        let mut ok = 0usize;
        let mut limit = 0usize;
        let mut fail = 0usize;
        for p in &report.points {
            match &p.verdict {
                ReachVerdict::Reachable { solutions } => {
                    ok += 1;
                    let j = solutions
                        .first()
                        .map(|s| {
                            s.joints
                                .iter()
                                .map(|x| format!("{x:.1}"))
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .unwrap_or_default();
                    details.push(format!("OK    {:<12} joints=[{j}]", p.label));
                }
                ReachVerdict::OutsideLimits { solutions_found } => {
                    limit += 1;
                    details.push(format!(
                        "LIMIT {:<12} 位姿够得着，但 {solutions_found} 个解都超出关节限位",
                        p.label
                    ));
                }
                ReachVerdict::Unreachable {
                    best_pos_mm,
                    best_ori_deg,
                } => {
                    fail += 1;
                    if !best_pos_mm.is_finite() {
                        details.push(format!(
                            "ERR   {:<12} FK 失败（机型未校准，不是几何问题）",
                            p.label
                        ));
                    } else {
                        details.push(format!(
                            "FAIL  {:<12} 最好残差 {best_pos_mm:.2}mm / {best_ori_deg:.2}deg",
                            p.label
                        ));
                    }
                }
            }
        }
        ReachSection {
            status: if fail + limit == 0 {
                Status::Pass
            } else {
                Status::Fail
            },
            total: targets.len(),
            ok,
            limit,
            fail,
            details,
            limits_applied: limits_source.is_some(),
            limits_source: limits_source.clone(),
            skip_reason: None,
        }
    };

    // ---- 采样（本体碰撞与刀尖碰撞共用同一批采样点）----
    let need_samples = opts.robot_mesh.is_some() || opts.obstacle.is_some();
    let samples = if need_samples {
        let s = crate::program::sample_program_with_prepared(
            model,
            resources.prepared(),
            &moves,
            dt_s,
        )?;
        if s.is_empty() {
            return Err("no samples to check".to_string());
        }
        Some(s)
    } else {
        None
    };

    // ---- 2. 本体自碰撞 ----
    let self_sec = match resources.robot_mesh.as_ref() {
        None => SelfSection {
            status: Status::Skipped,
            samples: 0,
            pairs_checked: 0,
            links_with_mesh: Vec::new(),
            missing_links: Vec::new(),
            hits: Vec::new(),
            ik_filled: 0,
            skip_reason: Some("缺 --robot-mesh（连杆网格 ↔ 关节绑定）".to_string()),
        },
        Some(robot) => {
            let samples = samples.as_ref().expect("rig 存在时一定采样过");
            let mut chains: Vec<Vec<[[f64; 4]; 4]>> = Vec::new();
            for s in &samples.samples {
                if let Some(j) = s.joints {
                    let c =
                        rgx_kin::fk::forward(model, &j).map_err(|e| format!("FK failed: {e}"))?;
                    chains.push(c.frames);
                }
            }
            let report = robot
                .check(
                    &chains,
                    SelfCollisionOptions {
                        gap: opts.gap,
                        check_adjacent: opts.check_adjacent,
                    },
                )
                .map_err(|e| format!("self-collision failed: {e}"))?;
            SelfSection {
                status: if report.is_clear() {
                    Status::Pass
                } else {
                    Status::Fail
                },
                samples: report.samples,
                pairs_checked: report.pairs_checked,
                links_with_mesh: report.links_with_mesh,
                missing_links: report.missing_links,
                hits: report
                    .hits
                    .iter()
                    .map(|h| (h.a_link, h.b_link, h.samples, h.first_kind.clone()))
                    .collect(),
                ik_filled: samples.ik_filled,
                skip_reason: None,
            }
        }
    };

    // ---- 3. 刀尖（工具）碰撞 ----
    let tool_sec = match resources.obstacle.as_ref() {
        None => ToolSection {
            status: Status::Skipped,
            samples: 0,
            violations: Vec::new(),
            skip_reason: Some("缺 --obstacle（工位障碍物网格）".to_string()),
        },
        Some(ob) => {
            let samples = samples.as_ref().expect("obstacle 存在时一定采样过");
            let mut violations = Vec::new();
            let mut checked = 0usize;
            for (i, s) in samples.samples.iter().enumerate() {
                let Some(p) = s.tcp else { continue };
                checked += 1;
                let hit = crate::program::tcp_collision(
                    &p,
                    &ob.marker_mesh,
                    &ob.marker_bvh,
                    &ob.mesh,
                    &ob.bvh,
                    opts.gap,
                )
                .map_err(|e| format!("collision check failed: {e}"))?;
                if let Some(kind) = hit {
                    violations.push((i, [p.x, p.y, p.z], kind.to_string()));
                }
            }
            ToolSection {
                status: if violations.is_empty() {
                    Status::Pass
                } else {
                    Status::Fail
                },
                samples: checked,
                violations,
                skip_reason: None,
            }
        }
    };

    // ---- 逐段明细（段名沿用既有口径；reason 只在跳过/失败时给）----
    let sections = vec![
        Section {
            key: "reach",
            name: "可达性",
            status: reach.status,
            reason: reach.reason(),
        },
        Section {
            key: "self_collision",
            name: "本体碰撞",
            status: self_sec.status,
            reason: self_sec.reason(),
        },
        Section {
            key: "tool_collision",
            name: "刀尖碰撞",
            status: tool_sec.status,
            reason: tool_sec.reason(),
        },
    ];

    // ---- 总结论（名字表从 sections 派生：同一判据只留一份实现）----
    let failed: Vec<&str> = sections
        .iter()
        .filter(|s| s.status == Status::Fail)
        .map(|s| s.name)
        .collect();
    let skipped: Vec<&str> = sections
        .iter()
        .filter(|s| s.status == Status::Skipped)
        .map(|s| s.name)
        .collect();
    let verdict = if !failed.is_empty() {
        "FAIL"
    } else if !skipped.is_empty() {
        "INCOMPLETE"
    } else {
        "PASS"
    };
    let exit = match verdict {
        "FAIL" => 1,
        "INCOMPLETE" => 3,
        _ => 0,
    };

    let context = CheckContext {
        model: model.name.clone(),
        dt_ms: opts.dt_ms,
        pr_table: pr_table_fp,
        frames: frames_fp,
        limits_source: limits_source.clone(),
        // 未校准是当前的事实（issue #2 S4），与顶层 `calibrated` 一致。
        calibrated: false,
    };

    Ok(CheckReport {
        program: spec.display().to_string(),
        model: model.name.clone(),
        dt_ms: opts.dt_ms,
        verdict,
        exit_code: exit,
        notes,
        unresolved,
        reach,
        self_collision: self_sec,
        tool_collision: tool_sec,
        sections,
        context,
        failed_sections: failed,
        skipped_sections: skipped,
    })
}

/// 打印一份体检结果（CLI 专属；MCP 的 `check_program` 把 [`CheckReport`] 序列化成 JSON）。
fn print_report(report: &CheckReport, json_out: bool) {
    let program = &report.program;
    let model = &report.model;
    let dt_ms = report.dt_ms;
    let verdict = report.verdict;
    let notes = &report.notes;
    let reach = &report.reach;
    let self_sec = &report.self_collision;
    let tool_sec = &report.tool_collision;
    let failed = &report.failed_sections;
    let skipped = &report.skipped_sections;

    if json_out {
        println!("{}", report_json(report));
        return;
    }
    println!(
        "check: program={} model={} dt={:.0}ms",
        program, model, dt_ms
    );
    // 输入前提一行：两边「吃的是不是同一份上下文」（指纹前 8 位够人看，全量在 --json）。
    let context = &report.context;
    println!(
        "上下文    PR表={}  帧表={}  限位表={}",
        short_fingerprint(context.pr_table.as_ref()),
        short_fingerprint(context.frames.as_ref()),
        short_source(context.limits_source.as_deref())
    );
    println!("──────── 程序体检 ─────────────────────────");
    // 可达性
    match reach.status {
        Status::Skipped => println!(
            "可达性    SKIPPED  {}",
            reach.skip_reason.as_deref().unwrap_or("未跑")
        ),
        _ => {
            let ratio = if reach.total == 0 {
                0.0
            } else {
                reach.ok as f64 * 100.0 / reach.total as f64
            };
            println!(
                "可达性    {}  {}/{} 点可达（{:.1}%）；超限 {} 点；不可达 {} 点",
                reach.status.as_str(),
                reach.ok,
                reach.total,
                ratio,
                reach.limit,
                reach.fail
            );
            if let Some(src) = &reach.limits_source {
                println!("          限位表：{src}");
            }
            for d in reach.details.iter().take(8) {
                println!("          {d}");
            }
        }
    }
    // 本体碰撞
    match self_sec.status {
        Status::Skipped => println!(
            "本体碰撞  SKIPPED  {}",
            self_sec.skip_reason.as_deref().unwrap_or("未跑")
        ),
        Status::Pass => println!(
            "本体碰撞  PASS  {} 个采样、{} 对连杆组合检查：本体无干涉",
            self_sec.samples, self_sec.pairs_checked
        ),
        Status::Fail => {
            println!(
                "本体碰撞  FAIL  {} 个采样里 {} 对连杆干涉：",
                self_sec.samples,
                self_sec.hits.len()
            );
            for (a, b, n, kind) in self_sec.hits.iter().take(5) {
                println!("          link {a} ↔ {b}：{n} 个采样撞过（{kind}）");
            }
        }
    }
    // 刀尖碰撞
    match tool_sec.status {
        Status::Skipped => println!(
            "刀尖碰撞  SKIPPED  {}",
            tool_sec.skip_reason.as_deref().unwrap_or("未跑")
        ),
        Status::Pass => println!(
            "刀尖碰撞  PASS  {}/{} 个采样撞障碍物：清空",
            0, tool_sec.samples
        ),
        Status::Fail => {
            println!(
                "刀尖碰撞  FAIL  {}/{} 个采样撞障碍物：",
                tool_sec.violations.len(),
                tool_sec.samples
            );
            for (i, p, kind) in tool_sec.violations.iter().take(5) {
                println!(
                    "          sample {i} tcp=({:.1}, {:.1}, {:.1}) [{kind}]",
                    p[0], p[1], p[2]
                );
            }
        }
    }
    println!("──────── 结论 ─────────────────────────────");
    match verdict {
        "FAIL" => println!("结论      FAIL（{} 未通过）", failed.join("、")),
        "INCOMPLETE" => println!(
            "结论      INCOMPLETE（{} 没跑：缺输入=没查，不是查过了没事）",
            skipped.join("、")
        ),
        _ => println!("结论      PASS（三项检查都跑过且通过）"),
    }
    for n in notes {
        println!("note: {n}");
    }
    println!("note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 结论只在这套运动学下成立");
}

/// 运动学对拍的当前顶部（**不许谎报 `true`**）。
///
/// 已被独立点对拍过的机型写在这里；其余一律「未对拍」。节拍与 CNT 混合**均未校准**。
pub const CALIBRATION_NOTE: &str = "仅已完成独立点对拍的机型（如 M-900iB/330L 的厂商 def 链，\
    G3.1① 1226/1226，位置最差 0.032mm / 姿态最差 0.0012°）过门；其余机型的关节轴与平行连杆未对拍；\
    节拍（cycle time）与 CNT 转角混合均未校准（issue #2 S4）——结论只在这套运动学下成立";

/// 指纹前 8 位（人读用）；没给文件就写「无」。
fn short_fingerprint(fp: Option<&FileFingerprint>) -> String {
    match fp {
        Some(f) => f.fnv64.get(..8).unwrap_or(&f.fnv64).to_string(),
        None => "无".to_string(),
    }
}

/// 限位表来源的短形式（人读一行放得下；完整字符串在 `--json` 的 `context.limits_source`）。
fn short_source(src: Option<&str>) -> String {
    match src {
        None => "无".to_string(),
        Some(s) => {
            let head: String = s.chars().take(20).collect();
            if head.chars().count() < s.chars().count() {
                format!("{head}…")
            } else {
                head
            }
        }
    }
}

/// `context` 里一个文件指纹的 JSON 形态（没给就 `null`）。
fn fingerprint_json(fp: &Option<FileFingerprint>) -> Value {
    match fp {
        Some(f) => json!({"path": f.path, "bytes": f.bytes, "fnv64": f.fnv64}),
        None => Value::Null,
    }
}

/// JSON 形态（MCP 的 `check_program` 与 CLI `--json` **同一份**）。
///
/// 使用方按字段比，不比字节/键序（`serde_json` 的 `preserve_order` 会随构建形态变化）。
pub fn report_json(r: &CheckReport) -> Value {
    json!({
        "program": r.program,
        "model": r.model,
        "dt_ms": r.dt_ms,
        "verdict": r.verdict,
        "exit_code": r.exit_code,
        "calibrated": false,
        "calibration_note": CALIBRATION_NOTE,
        "notes": &r.notes,
        // 输入前提（C1：先确认两侧「吃的是不是同一份上下文」再比结论）。
        // `fnv64` 是 FNV-1a 64 位**指纹**（不是加密哈希）；没给文件就是 `null`。
        "context": {
            "model": &r.context.model,
            "dt_ms": r.context.dt_ms,
            "pr_table": fingerprint_json(&r.context.pr_table),
            "frames": fingerprint_json(&r.context.frames),
            "limits_source": &r.context.limits_source,
            "calibrated": r.context.calibrated,
        },
        // 取值在控制器（PR/偏移）而被跳过的运动语句：结论只覆盖剩下那些条。
        "unresolved": r.unresolved.iter().map(|u| json!({
            "line": u.line_no, "raw": u.raw, "reason": u.reason,
        })).collect::<Vec<_>>(),
        // 逐段明细：`key` 段定位 / `name` 沿用中文口径 / `status` 三态 / `reason` 人话 / `detail` 各段原有字段。
        // 与 RG 对拍时按段取这五项比，别比字节（键序不保证稳定）。
        "sections": r.sections.iter().map(|s| json!({            "key": s.key,
            "name": s.name,
            "status": s.status.as_str(),
            "reason": &s.reason,
            "detail": section_detail(r, s.key),
        })).collect::<Vec<_>>(),
        "failed_sections": &r.failed_sections,
        "skipped_sections": &r.skipped_sections,
    })
}

/// `sections[i].detail`：各段原有字段原样搬进来（名不改、值不改，只换位置）。
fn section_detail(r: &CheckReport, key: &str) -> Value {
    match key {
        "reach" => json!({
            "points": r.reach.total,
            "ok": r.reach.ok,
            "limit": r.reach.limit,
            "fail": r.reach.fail,
            "limits_applied": r.reach.limits_applied,
            "limits_source": &r.reach.limits_source,
            "details": &r.reach.details,
        }),
        "self_collision" => json!({
            "samples": r.self_collision.samples,
            "pairs_checked": r.self_collision.pairs_checked,
            "links_with_mesh": r.self_collision.links_with_mesh,
            "missing_links": r.self_collision.missing_links,
            "ik_filled_samples": r.self_collision.ik_filled,
            "hits": r.self_collision.hits.iter().map(|(a, b, n, kind)| json!({
                "a_link": a, "b_link": b, "samples": n, "first_kind": kind
            })).collect::<Vec<_>>(),
        }),
        "tool_collision" => json!({
            "samples": r.tool_collision.samples,
            "violation_count": r.tool_collision.violations.len(),
            "violations": r.tool_collision.violations.iter().map(|(i, p, kind)| json!({
                "sample": i, "tcp": p, "kind": kind
            })).collect::<Vec<_>>(),
        }),
        // 段名只由 [`Section::key`] 决定；到此说明新增段时忘了加 detail，宁可出 null 也不编。
        _ => Value::Null,
    }
}

/// MCP 工具 `check_program` 的 schema（单点在本文件；B3 只引用）。
pub fn mcp_tool_spec() -> Value {
    json!({
        "name": "check_program",
        "description": "程序一页体检：可达（可带限位表）+ 本体自碰撞 + 刀尖碰撞，给出 PASS/FAIL/INCOMPLETE 与各分项 SKIPPED 原因。\
                        缺输入项一律 SKIPPED（没查≠没事），只有三项都跑过且通过才 PASS。\
                        离线只算不执行；要真机跑程序/读控制器状态请用 roboguide-mcp。",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string", "description": ".ls 或 moves.json"},
            "model": {"type": "string", "description": "机型标签或 .def 路径"},
            "robot_mesh": {"type": "string", "description": "可选：连杆网格 ↔ 关节绑定（rig.json）；不给则本体碰撞 SKIPPED"},
            "obstacle": {"type": "string", "description": "可选：障碍物网格（json/stl/obj）；不给则刀尖碰撞 SKIPPED"},
            "limits_file": {"type": "string", "description": "可选：机型关节限位表 JSON；不给则可达性不套限位"},
            "tcp_radius_mm": {"type": "number", "default": 20},
            "gap_mm": {"type": "number", "default": 0},
            "dt_ms": {"type": "number", "default": 50, "minimum": 0.5},
            "assume_seconds": {"type": "number", "description": "% 速度无法换算时长时，按每段固定秒数采样（输出会标注是假设）"},
            "check_adjacent": {"type": "boolean", "default": false},
            "pr_table": {"type": "string", "description": "可选：控制器回读的 PR 表（.va 文本或 JSON），有它 J PR[n] 才能算"},
            "frames": {"type": "string", "description": "可选：$MNUFRAME/$MNUTOOL 帧表（.va 或 JSON）"}
        }, "required": ["path", "model"]}
    })
}

/// MCP 工具 `check_program` 的实现（与 CLI **同一个** [`run_check`]）。
#[allow(dead_code)] // B3 接进 mcp.rs 的 tools/call 后就会被用到
pub fn tool_check_program(args: &Value) -> Result<Value, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("missing 'path' (.ls or moves.json)")?;
    let model = args
        .get("model")
        .and_then(|v| v.as_str())
        .ok_or("missing 'model' (label or .def path)")?;
    // 与 sample_program/check_collision 共用同一套数值边界：非法类型/非有限/负值/过小
    // dt_ms 一律先拒，绝不静默回落默认值。
    let (dt_ms, assume_seconds) = crate::mcp::sample_params(args)?;
    let tcp_radius = crate::mcp::positive_f64_arg(args, "tcp_radius_mm", 20.0)?;
    let gap = crate::mcp::non_negative_f64_arg(args, "gap_mm", 0.0)?;
    let mut opts = CheckOpts {
        model: Some(model.to_string()),
        json: true,
        tcp_radius,
        gap,
        dt_ms,
        assume_seconds,
        ..CheckOpts::default()
    };
    if let Some(v) = args.get("robot_mesh").and_then(|v| v.as_str()) {
        opts.robot_mesh = Some(v.to_string());
    }
    if let Some(v) = args.get("obstacle").and_then(|v| v.as_str()) {
        opts.obstacle = Some(v.to_string());
    }
    if let Some(v) = args.get("limits_file").and_then(|v| v.as_str()) {
        opts.limits_file = Some(v.to_string());
    }
    if let Some(v) = args.get("pr_table").and_then(|v| v.as_str()) {
        opts.pr_table = Some(v.to_string());
    }
    if let Some(v) = args.get("frames").and_then(|v| v.as_str()) {
        opts.frames = Some(v.to_string());
    }
    opts.check_adjacent = args
        .get("check_adjacent")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // 与 sample_program 同口径：采样前先 pre-pass 总样本数，防止小 dt_ms 拖垮常驻服务。
    let entry = crate::mcp::cached_model(model)?;
    let prs = match opts.pr_table.as_deref() {
        Some(p) => Some(crate::load_pr_table(Path::new(p))?),
        None => None,
    };
    let frames = match opts.frames.as_deref() {
        Some(p) => Some(crate::load_frames(Path::new(p))?),
        None => None,
    };
    let (moves, _, _) = crate::load_moves_full_with_prepared(
        Path::new(path),
        opts.assume_seconds,
        Some(entry.model()),
        prs.as_ref(),
        frames.as_ref(),
        Some(entry.prepared()),
    )?;
    crate::mcp::validate_sample_budget(&moves, opts.dt_ms)?;
    let report = run_check(Path::new(path), &opts)?;
    Ok(report_json(&report))
}

/// MCP 工具 `check_batch` 的 schema（与 `rgx check <dir|files...> --json` 同一口径）。
pub fn batch_tool_spec() -> Value {
    json!({
        "name": "check_batch",
        "description": "程序批量体检：对目录或多个程序文件（.ls / moves.json）执行与 `rgx check <paths...> --json` 相同的批量检查，\
                        逐文件返回 PASS/FAIL/INCOMPLETE/ERROR 与共享资源缓存结果。只读不写盘、不联网；\
                        compat=true 时额外联跑 RG 装载器兼容判据并把兼容问题压成 FAIL；\
                        max_files 限制发现到的程序数（默认 200，上限 500）以防大目录拖垮常驻服务；\
                        jobs 为并发 worker 数（1..16，默认 1；输出与 jobs 固定/自动确定性一致）。\
                        可选 baseline（上一次 rgx/check-batch/v0.1 JSON 文件路径）或 baseline_json（内联 JSON 对象/JSON 字符串）\
                        做回归对比（二者二选一；同时给/类型错/坏 JSON/错 schema/缺字段/重复 program 一律报错且不运行当前体检）；\
                        传基线时顶层追加与 CLI `rgx check --baseline ... --json` 同 schema 的 baseline_diff，\
                        不传基线时输出与旧版完全一致（无 baseline_diff）。",
        "inputSchema": {"type": "object", "properties": {
            "paths": {
                "type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 32,
                "description": "目录或程序文件路径（1..32 项；目录递归发现 .ls / moves.json）"
            },
            "model": {"type": "string", "description": "机型标签或 .def 路径"},
            "robot_mesh": {"type": "string", "description": "可选：连杆网格 ↔ 关节绑定（rig.json）；不给则本体碰撞 SKIPPED"},
            "obstacle": {"type": "string", "description": "可选：障碍物网格（json/stl/obj）；不给则刀尖碰撞 SKIPPED"},
            "limits_file": {"type": "string", "description": "可选：机型关节限位表 JSON；不给则可达性不套限位"},
            "tcp_radius_mm": {"type": "number", "default": 20},
            "gap_mm": {"type": "number", "default": 0},
            "dt_ms": {"type": "number", "default": 50, "minimum": 0.5},
            "assume_seconds": {"type": "number", "description": "% 速度无法换算时长时，按每段固定秒数采样（输出会标注是假设）"},
            "check_adjacent": {"type": "boolean", "default": false},
            "pr_table": {"type": "string", "description": "可选：控制器回读的 PR 表（.va 文本或 JSON），有它 J PR[n] 才能算"},
            "frames": {"type": "string", "description": "可选：$MNUFRAME/$MNUTOOL 帧表（.va 或 JSON）"},
            "compat": {"type": "boolean", "default": false, "description": "可选：联跑与 rgx compat ls 同源的 RG 装载器兼容判据；任一份不可装载压成 FAIL"},
            "jobs": {"type": "integer", "minimum": 1, "maximum": 16, "default": 1, "description": "并发 worker 数（1..16）"},
            "max_files": {"type": "integer", "minimum": 1, "maximum": 500, "default": 200, "description": "允许发现到的程序文件数上限（1..500）；超过直接报错不部分体检"},
            "baseline": {"type": "string", "description": "可选：上一次 rgx/check-batch/v0.1 JSON 文件路径（与 baseline_json 二选一；只读）"},
            "baseline_json": {"type": ["object", "string"], "description": "可选：内联完整基线报告（JSON 对象或含该报告的 JSON 字符串；与 baseline 二选一）"}
        }, "required": ["paths", "model"]}
    })
}

fn strict_bool_arg(args: &Value, key: &str, default: bool) -> Result<bool, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("'{key}' must be a boolean")),
    }
}

fn strict_int_arg(
    args: &Value,
    key: &str,
    default: u64,
    min: u64,
    max: u64,
) -> Result<u64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(n)) => {
            let v = n
                .as_u64()
                .ok_or_else(|| format!("'{key}' must be an integer between {min} and {max}"))?;
            if v < min || v > max {
                return Err(format!("'{key}' must be between {min} and {max}, got {v}"));
            }
            Ok(v)
        }
        Some(_) => Err(format!(
            "'{key}' must be an integer between {min} and {max}"
        )),
    }
}

fn strict_optional_string_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
        Some(Value::String(_)) => Err(format!("'{key}' must be a non-empty string")),
        Some(_) => Err(format!("'{key}' must be a string")),
    }
}

/// 内联 baseline JSON 上限（防止超大对象拖垮常驻服务；与普通报告体积相比足够宽松）。
const MAX_BASELINE_JSON_BYTES: usize = 5 * 1024 * 1024;

/// 严格解析 `baseline` / `baseline_json` 两个可选字段（只做参数形状校验，内容校验另行）。
fn strict_baseline_args(args: &Value) -> Result<(Option<String>, Option<Value>), String> {
    let baseline = match args.get("baseline") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(Value::String(_)) => return Err("'baseline' must be a non-empty string".to_string()),
        Some(_) => return Err("'baseline' must be a string path".to_string()),
    };
    let baseline_json = match args.get("baseline_json") {
        None | Some(Value::Null) => None,
        Some(v @ Value::Object(_)) => {
            let encoded =
                serde_json::to_string(v).map_err(|e| format!("serialize 'baseline_json': {e}"))?;
            if encoded.len() > MAX_BASELINE_JSON_BYTES {
                return Err(format!(
                    "'baseline_json' exceeds the {} byte limit",
                    MAX_BASELINE_JSON_BYTES
                ));
            }
            Some(v.clone())
        }
        Some(Value::String(s)) => {
            if s.trim().is_empty() {
                return Err("'baseline_json' must be a non-empty JSON string".to_string());
            }
            if s.len() > MAX_BASELINE_JSON_BYTES {
                return Err(format!(
                    "'baseline_json' exceeds the {} byte limit",
                    MAX_BASELINE_JSON_BYTES
                ));
            }
            let parsed: Value =
                serde_json::from_str(s).map_err(|e| format!("invalid baseline_json: {e}"))?;
            if !parsed.is_object() {
                return Err(
                    "'baseline_json' must be a JSON object (or a string containing one)"
                        .to_string(),
                );
            }
            Some(parsed)
        }
        Some(_) => {
            return Err("'baseline_json' must be an object or a non-empty JSON string".to_string());
        }
    };
    if baseline.is_some() && baseline_json.is_some() {
        return Err("provide either 'baseline' or 'baseline_json', not both".to_string());
    }
    Ok((baseline, baseline_json))
}

/// MCP 工具 `check_batch` 的实现：复用 CLI 批量入口的发现/体检/序列化函数，不复制逻辑。
pub fn tool_check_batch(args: &Value) -> Result<Value, String> {
    let raw_paths = args
        .get("paths")
        .ok_or("missing 'paths' (non-empty array of program paths or directories)")?;
    let path_items = raw_paths
        .as_array()
        .ok_or("'paths' must be an array of strings")?;
    if path_items.is_empty() {
        return Err("'paths' must contain at least one path".to_string());
    }
    if path_items.len() > 32 {
        return Err(format!(
            "'paths' accepts at most 32 items, got {}",
            path_items.len()
        ));
    }
    let mut paths = Vec::with_capacity(path_items.len());
    for (i, item) in path_items.iter().enumerate() {
        let s = item
            .as_str()
            .ok_or_else(|| format!("paths[{i}] must be a string"))?;
        if s.trim().is_empty() {
            return Err(format!("paths[{i}] must be a non-empty path"));
        }
        paths.push(s.to_string());
    }
    let model = args
        .get("model")
        .and_then(Value::as_str)
        .ok_or("missing 'model' (label or .def path)")?;
    if model.trim().is_empty() {
        return Err("'model' must be a non-empty string".to_string());
    }
    let jobs = strict_int_arg(args, "jobs", 1, 1, 16)?;
    let max_files = strict_int_arg(args, "max_files", 200, 1, 500)?;
    let compat = strict_bool_arg(args, "compat", false)?;
    let check_adjacent = strict_bool_arg(args, "check_adjacent", false)?;
    let (dt_ms, assume_seconds) = crate::mcp::sample_params(args)?;
    let tcp_radius = crate::mcp::positive_f64_arg(args, "tcp_radius_mm", 20.0)?;
    let gap = crate::mcp::non_negative_f64_arg(args, "gap_mm", 0.0)?;
    let robot_mesh = strict_optional_string_arg(args, "robot_mesh")?;
    let obstacle = strict_optional_string_arg(args, "obstacle")?;
    let limits_file = strict_optional_string_arg(args, "limits_file")?;
    let pr_table = strict_optional_string_arg(args, "pr_table")?;
    let frames = strict_optional_string_arg(args, "frames")?;
    let (baseline_path, baseline_json) = strict_baseline_args(args)?;
    // 基线是只读前置输入：与 CLI 一致，先于发现/模型加载严格校验，坏基线直接 Err
    // （MCP isError=true），不运行当前体检、不产生半份报告。
    let baseline = if let Some(path) = baseline_path.as_deref() {
        Some(load_baseline(path)?)
    } else if let Some(value) = baseline_json {
        Some(parse_baseline_value(&value).map_err(|e| format!("invalid baseline_json: {e}"))?)
    } else {
        None
    };

    let opts = CheckOpts {
        model: Some(model.to_string()),
        json: true,
        compat,
        tcp_radius,
        gap,
        dt_ms,
        assume_seconds,
        check_adjacent,
        robot_mesh,
        obstacle,
        limits_file,
        pr_table,
        frames,
        ..CheckOpts::default()
    };

    let mut notes = Vec::new();
    let entries = discover_batch_inputs(&paths, &mut notes)?;
    if entries.is_empty() {
        return Err("没有匹配的程序文件（目录内需包含 .ls 或 moves.json）".to_string());
    }
    if entries.len() > max_files as usize {
        return Err(format!(
            "discovered {} program files, exceeding max_files limit {}; narrow the input paths or raise max_files",
            entries.len(),
            max_files
        ));
    }
    let entry = crate::mcp::cached_model(model)?;
    let resources = SharedCheckResources::load(&opts, entry)?;
    let report = run_batch_check(
        &entries,
        &opts,
        &resources,
        Jobs::Fixed(jobs as usize),
        notes,
    );
    let mut value = batch_report_json(&report);
    if let Some(base) = &baseline {
        let current = current_verdict_map(&report)?;
        value["baseline_diff"] = baseline_diff_json(base, &current);
    }
    Ok(value)
}

/// `.ls` 输入？（moves.json 输入走运动指令取点）
fn is_ls(spec: &Path) -> bool {
    spec.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ls"))
}

/// 解析命令行（位置参数 + flags 可任意顺序）。
fn parse_cli(args: &[&str]) -> Result<CliArgs, String> {
    let mut opts = CheckOpts::default();
    let mut jobs = Jobs::Auto;
    let mut positionals = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--model" | "-m" => {
                i += 1;
                opts.model = Some(args.get(i).ok_or("--model needs a value")?.to_string());
            }
            "--robot-mesh" => {
                i += 1;
                opts.robot_mesh = Some(
                    args.get(i)
                        .ok_or("--robot-mesh needs a rig.json path")?
                        .to_string(),
                );
            }
            "--obstacle" => {
                i += 1;
                opts.obstacle = Some(
                    args.get(i)
                        .ok_or("--obstacle needs a mesh path (json/stl/obj)")?
                        .to_string(),
                );
            }
            "--tcp-radius" => {
                i += 1;
                let raw = args.get(i).ok_or("--tcp-radius needs mm")?;
                let v = raw.parse::<f64>().ok().ok_or("--tcp-radius needs mm")?;
                opts.tcp_radius = validate_tcp_radius(v)?;
            }
            "--gap" => {
                i += 1;
                let raw = args.get(i).ok_or("--gap needs mm")?;
                let v = raw.parse::<f64>().ok().ok_or("--gap needs mm")?;
                opts.gap = validate_gap(v)?;
            }
            "--dt" => {
                i += 1;
                opts.dt_ms = args
                    .get(i)
                    .and_then(|v| v.parse::<f64>().ok())
                    .ok_or("--dt needs milliseconds")?;
            }
            "--limits-file" => {
                i += 1;
                opts.limits_file = Some(
                    args.get(i)
                        .ok_or("--limits-file needs a JSON path")?
                        .to_string(),
                );
            }
            "--assume-seconds" => {
                i += 1;
                opts.assume_seconds = Some(
                    args.get(i)
                        .and_then(|v| v.parse::<f64>().ok())
                        .ok_or("--assume-seconds needs a number")?,
                );
            }
            "--pr-table" => {
                i += 1;
                opts.pr_table = Some(
                    args.get(i)
                        .ok_or("--pr-table needs a path (.va text or .json)")?
                        .to_string(),
                );
            }
            "--frames" => {
                i += 1;
                opts.frames = Some(
                    args.get(i)
                        .ok_or("--frames needs a path (.va text or .json)")?
                        .to_string(),
                );
            }
            "--jobs" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or("--jobs needs a positive integer or 'auto'")?;
                jobs = parse_jobs(raw)?;
            }
            "--baseline" => {
                i += 1;
                opts.baseline = Some(
                    args.get(i)
                        .ok_or("--baseline needs a batch report JSON path")?
                        .to_string(),
                );
            }
            "--check-adjacent" => opts.check_adjacent = true,
            "--compat" => opts.compat = true,
            "--json" => opts.json = true,
            other if other.starts_with('-') => return Err(format!("unknown flag {other}")),
            other => positionals.push(other.to_string()),
        }
        i += 1;
    }
    Ok(CliArgs {
        positionals,
        opts,
        jobs,
    })
}

fn parse_jobs(raw: &str) -> Result<Jobs, String> {
    if raw.eq_ignore_ascii_case("auto") {
        return Ok(Jobs::Auto);
    }
    match raw.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(Jobs::Fixed(n)),
        _ => Err("--jobs needs a positive integer or 'auto'".to_string()),
    }
}

/// `--gap`：非负有限毫米数（默认 0 合法；NaN/Inf/负数显式拒绝）。
pub(crate) fn validate_gap(value: f64) -> Result<f64, String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!(
            "--gap must be a non-negative finite number of millimeters (got {value})"
        ));
    }
    Ok(value)
}

/// `--tcp-radius`：正有限毫米数（默认 20 合法；NaN/Inf/0/负数显式拒绝）。
pub(crate) fn validate_tcp_radius(value: f64) -> Result<f64, String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!(
            "--tcp-radius must be a positive finite number of millimeters (got {value})"
        ));
    }
    Ok(value)
}

/// 批量入口的一个输入文件。
#[derive(Debug, Clone)]
struct BatchInput {
    actual: PathBuf,
    /// 规范化为正斜杠路径，既用于字典序排序，也用于确定性 JSON 输出；
    /// 非 UTF-8 字节以 `%XX` 显式转义，避免不同路径撞成同一个 `\u{FFFD}` 串。
    display: String,
    /// 去重键（真实文件标识）；与展示字符串无关，Windows 大小写不敏感。
    key: PathBuf,
}

/// 批量体检中一份程序的结论（成功为 PASS/FAIL/INCOMPLETE；读/解析失败为 ERROR）。
struct BatchItem {
    display: String,
    verdict: &'static str,
    exit_code: u8,
    report: Option<CheckReport>,
    error: Option<String>,
    /// `--compat` 开启且输入是 `.ls` 时的 RG 装载器兼容性判据。
    compat: Option<CompatInfo>,
}

/// 批量 `--compat` 联跑的装载器兼容结果（判据唯一来源：`rgx_fmt::emit::rg_compat_bytes_named`）。
struct CompatInfo {
    loadable: bool,
    program: String,
    codes: Vec<String>,
    reasons: Vec<String>,
}

fn compute_batch_compat(path: &Path) -> Option<CompatInfo> {
    if !is_ls(path) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let program = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let compat = rgx_fmt::emit::rg_compat_bytes_named(&bytes, Some(&program));
    Some(CompatInfo {
        loadable: compat.loadable,
        program,
        codes: compat.codes.into_iter().map(str::to_string).collect(),
        reasons: compat.reasons,
    })
}

/// 批量体检汇总（纯数据，无 stdout/退出码；CLI 只负责打印）。
struct BatchReport {
    model: String,
    dt_ms: f64,
    verdict: &'static str,
    exit_code: u8,
    total: usize,
    pass_count: usize,
    incomplete_count: usize,
    fail_count: usize,
    error_count: usize,
    compat_enabled: bool,
    compat_checked: usize,
    compat_loadable: usize,
    compat_not_loadable: usize,
    items: Vec<BatchItem>,
    /// 遍历期显式说明（如跳过的坏符号链接/已访问目录），不静默吞掉。
    notes: Vec<String>,
}

#[cfg(unix)]
fn path_display_raw(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    if let Ok(valid) = std::str::from_utf8(bytes) {
        return valid.to_string();
    }
    let mut out = String::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    out.push_str(
                        std::str::from_utf8(&rest[..valid_len]).expect("valid utf8 prefix"),
                    );
                }
                let bad_len = err.error_len().unwrap_or(rest.len() - valid_len);
                for b in &rest[valid_len..valid_len + bad_len] {
                    out.push_str(&format!("%{b:02X}"));
                }
                rest = &rest[valid_len + bad_len..];
            }
        }
    }
    out
}

#[cfg(not(unix))]
fn path_display_raw(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn normalize_display(path: &Path) -> String {
    path_display_raw(path).replace('\\', "/")
}

/// 去重键：优先真实文件标识（canonicalize，解析 symlink/`./`/`..`），
/// 解析失败（极少数不可访问路径）退回原路径；Windows 额外统一小写做大小写不敏感去重。
fn canonical_dedup_key(path: &Path) -> PathBuf {
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        PathBuf::from(canon.to_string_lossy().replace('/', "\\").to_lowercase())
    }
    #[cfg(not(windows))]
    {
        canon
    }
}

fn is_batch_candidate(path: &Path) -> bool {
    let ext_ls = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ls"));
    let moves_json = path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("moves.json"));
    ext_ls || moves_json
}

/// 递归目录遍历（统一策略：**顶层与子目录都跟随 symlink**；用 canonical 目录集合防环/防重复）。
///
/// 显式跳过的情况（断链/环/重复目录）写入 `notes`，批处理输出会打印/进 JSON，不静默跳过。
fn walk_program_dir(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    notes: &mut Vec<String>,
    visited_dirs: &mut std::collections::HashSet<PathBuf>,
) -> Result<(), String> {
    let canon = std::fs::canonicalize(dir)
        .map_err(|e| format!("cannot resolve dir {}: {e}", dir.display()))?;
    if !visited_dirs.insert(canon) {
        notes.push(format!(
            "skipped cyclic or duplicate directory: {}",
            normalize_display(dir)
        ));
        return Ok(());
    }
    let rd =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read dir {}: {e}", dir.display()))?;
    let mut children: Vec<PathBuf> = Vec::new();
    for entry in rd {
        let entry = entry.map_err(|e| format!("cannot read dir {}: {e}", dir.display()))?;
        children.push(entry.path());
    }
    children.sort();
    for child in children {
        // metadata() 跟随 symlink：与顶层 path.is_dir()/is_file() 同策略。
        match std::fs::metadata(&child) {
            Ok(meta) if meta.is_dir() => {
                walk_program_dir(&child, out, notes, visited_dirs)?;
            }
            Ok(meta) if meta.is_file() && is_batch_candidate(&child) => out.push(child),
            Ok(_) => {}
            Err(e) => {
                let is_link = std::fs::symlink_metadata(&child)
                    .map(|m| m.file_type().is_symlink())
                    .unwrap_or(false);
                if is_link {
                    notes.push(format!(
                        "skipped broken symlink: {} ({e})",
                        normalize_display(&child)
                    ));
                } else {
                    return Err(format!("cannot stat {}: {e}", child.display()));
                }
            }
        }
    }
    Ok(())
}

/// 把目录/多文件输入展开成合成目录：目录递归收集 `.ls`/`moves.json`，显式文件原样纳入。
///
/// 去重按真实文件标识（`canonicalize` 后的路径/规范化键），不按展示用的 lossy 字符串：
/// 否则两个非 UTF-8 文件名（都映射到同一个 `\u{FFFD}` 串）会被误删；`dir/a.ls` 与
/// `./dir/a.ls`、Windows `A.LS` 与 `a.ls` 这类同一文件的不同写法也要合并计数。
/// 统一的 symlink 策略与跳过说明同伴写入 `notes`。
fn discover_batch_inputs(
    inputs: &[String],
    notes: &mut Vec<String>,
) -> Result<Vec<BatchInput>, String> {
    let mut out = Vec::new();
    let mut visited_dirs = std::collections::HashSet::new();
    for raw in inputs {
        let path = PathBuf::from(raw);
        if path.is_dir() {
            let mut files = Vec::new();
            walk_program_dir(&path, &mut files, notes, &mut visited_dirs)?;
            for f in files {
                out.push(BatchInput {
                    display: normalize_display(&f),
                    key: canonical_dedup_key(&f),
                    actual: f,
                });
            }
        } else if path.is_file() {
            out.push(BatchInput {
                display: normalize_display(&path),
                key: canonical_dedup_key(&path),
                actual: path,
            });
        } else {
            return Err(format!("input path not found: {raw}"));
        }
    }
    out.sort_by(|a, b| {
        a.display
            .cmp(&b.display)
            .then_with(|| a.key.cmp(&b.key))
            .then_with(|| a.actual.cmp(&b.actual))
    });
    let mut seen = std::collections::HashSet::new();
    out.retain(|item| seen.insert(item.key.clone()));
    notes.sort();
    notes.dedup();
    Ok(out)
}

fn run_batch_cli(inputs: &[String], opts: &CheckOpts, jobs: Jobs) -> Result<u8, String> {
    // baseline 是只读前置输入：先严格校验（存在/UTF-8/JSON/schema/字段/重复 program），
    // 任何错误都快速 exit 2 且不运行当前体检、不输出半份报告。
    let baseline = match opts.baseline.as_deref() {
        Some(path) => Some(load_baseline(path)?),
        None => None,
    };
    let Some(model_spec) = opts.model.clone() else {
        return Err(format!(
            "rgx check 需要 --model（要用 FK/IK 把程序算成位姿）\n{USAGE}"
        ));
    };
    let mut notes = Vec::new();
    let entries = discover_batch_inputs(inputs, &mut notes)?;
    if entries.is_empty() {
        return Err("没有匹配的程序文件（目录内需包含 .ls 或 moves.json）".to_string());
    }
    let entry = crate::mcp::cached_model(&model_spec)?;
    // 共享选项/资源在启动 worker 前预校验并只加载一次：错误按单文件口径 exit 2 且无 stdout。
    let resources = SharedCheckResources::load(opts, entry)?;
    let report = run_batch_check(&entries, opts, &resources, jobs, notes);
    let baseline_diff = match &baseline {
        Some(base) => {
            let current = current_verdict_map(&report)?;
            Some(baseline_diff_json(base, &current))
        }
        None => None,
    };
    if opts.json {
        let mut value = batch_report_json(&report);
        if let Some(diff) = &baseline_diff {
            value["baseline_diff"] = diff.clone();
        }
        println!(
            "{}",
            serde_json::to_string(&value).map_err(|e| format!("serialize batch report: {e}"))?
        );
    } else {
        print_batch_report(&report);
        if let Some(diff) = &baseline_diff {
            print_baseline_diff(diff);
        }
    }
    Ok(report.exit_code)
}

/// baseline 校验后的一行结论：`verdict` 用于 `changed`，`compat_bad` 让 `--compat`
/// 压出的 FAIL 也能参与 `new_failures`/`resolved_failures`（不改变 results 旧字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct VerdictEntry {
    verdict: String,
    compat_bad: bool,
}

impl VerdictEntry {
    fn is_bad(&self) -> bool {
        matches!(self.verdict.as_str(), "FAIL" | "ERROR") || self.compat_bad
    }
}

fn load_baseline(path: &str) -> Result<std::collections::BTreeMap<String, VerdictEntry>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read baseline {path}: {e}"))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| format!("baseline {path} is not valid UTF-8: {e}"))?;
    parse_baseline(text).map_err(|e| format!("invalid baseline {path}: {e}"))
}

fn parse_baseline(text: &str) -> Result<std::collections::BTreeMap<String, VerdictEntry>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("baseline is not valid JSON: {e}"))?;
    parse_baseline_value(&value)
}

/// 校验已解析的 baseline JSON 值（CLI 文件路径与 MCP 内联对象共用同一口径）。
fn parse_baseline_value(
    value: &Value,
) -> Result<std::collections::BTreeMap<String, VerdictEntry>, String> {
    let obj = value.as_object().ok_or("baseline must be a JSON object")?;
    match obj.get("schema").and_then(|v| v.as_str()) {
        Some("rgx/check-batch/v0.1") => {}
        Some(other) => {
            return Err(format!(
                "unsupported schema '{other}' (expected 'rgx/check-batch/v0.1')"
            ));
        }
        None => {
            return Err(
                "missing string field 'schema' (expected 'rgx/check-batch/v0.1')".to_string(),
            );
        }
    }
    let results = obj
        .get("results")
        .and_then(|v| v.as_array())
        .ok_or("field 'results' must be an array")?;
    let mut map = std::collections::BTreeMap::new();
    for (i, item) in results.iter().enumerate() {
        let item_obj = item
            .as_object()
            .ok_or_else(|| format!("results[{i}] must be an object"))?;
        let program = item_obj
            .get("program")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("results[{i}].program must be a string"))?;
        if program.is_empty() {
            return Err(format!("results[{i}].program must be non-empty"));
        }
        let verdict = item_obj
            .get("verdict")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("results[{i}].verdict must be a string"))?;
        if !matches!(verdict, "PASS" | "FAIL" | "INCOMPLETE" | "ERROR") {
            return Err(format!(
                "results[{i}].verdict '{verdict}' is invalid (expected PASS|FAIL|INCOMPLETE|ERROR)"
            ));
        }
        let compat_bad = item_obj
            .get("compat")
            .and_then(|v| v.as_object())
            .and_then(|c| c.get("loadable"))
            .and_then(|v| v.as_bool())
            == Some(false);
        let key = program.replace('\\', "/");
        if map
            .insert(
                key.clone(),
                VerdictEntry {
                    verdict: verdict.to_string(),
                    compat_bad,
                },
            )
            .is_some()
        {
            return Err(format!("duplicate program after path normalization: {key}"));
        }
    }
    Ok(map)
}

fn current_verdict_map(
    r: &BatchReport,
) -> Result<std::collections::BTreeMap<String, VerdictEntry>, String> {
    let mut map = std::collections::BTreeMap::new();
    for it in &r.items {
        let key = it.display.replace('\\', "/");
        let compat_bad = it.compat.as_ref().is_some_and(|c| !c.loadable);
        if map
            .insert(
                key.clone(),
                VerdictEntry {
                    verdict: it.verdict.to_string(),
                    compat_bad,
                },
            )
            .is_some()
        {
            return Err(format!("duplicate program after path normalization: {key}"));
        }
    }
    Ok(map)
}

fn baseline_diff_json(
    baseline: &std::collections::BTreeMap<String, VerdictEntry>,
    current: &std::collections::BTreeMap<String, VerdictEntry>,
) -> Value {
    let mut added: Vec<String> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut new_failures: Vec<String> = Vec::new();
    let mut resolved_failures: Vec<String> = Vec::new();
    let mut changed: Vec<Value> = Vec::new();
    for (program, cur) in current {
        match baseline.get(program) {
            None => {
                added.push(program.clone());
                if cur.is_bad() {
                    new_failures.push(program.clone());
                }
            }
            Some(prev) => {
                if prev.verdict != cur.verdict {
                    changed.push(json!({
                        "program": program,
                        "before": prev.verdict,
                        "after": cur.verdict,
                    }));
                    if cur.is_bad() && !prev.is_bad() {
                        new_failures.push(program.clone());
                    }
                    if !cur.is_bad() && prev.is_bad() {
                        resolved_failures.push(program.clone());
                    }
                } else if cur.is_bad() && !prev.is_bad() {
                    // 同 verdict，但 --compat 压出 FAIL（例如 compat.loadable false）变化。
                    new_failures.push(program.clone());
                } else if !cur.is_bad() && prev.is_bad() {
                    resolved_failures.push(program.clone());
                }
            }
        }
    }
    for (program, prev) in baseline {
        if !current.contains_key(program) {
            removed.push(program.clone());
            if prev.is_bad() {
                resolved_failures.push(program.clone());
            }
        }
    }
    added.sort();
    removed.sort();
    new_failures.sort();
    resolved_failures.sort();
    changed.sort_by(|a, b| {
        a["program"]
            .as_str()
            .unwrap_or("")
            .cmp(b["program"].as_str().unwrap_or(""))
    });
    let summary = json!({
        "added": added.len(),
        "removed": removed.len(),
        "new_failures": new_failures.len(),
        "resolved_failures": resolved_failures.len(),
        "changed": changed.len(),
        "total_baseline": baseline.len(),
        "total_current": current.len(),
    });
    json!({
        "added": added,
        "removed": removed,
        "new_failures": new_failures,
        "resolved_failures": resolved_failures,
        "changed": changed,
        "summary": summary,
    })
}

fn print_baseline_diff(diff: &Value) {
    let summary = &diff["summary"];
    println!("──────── baseline 对比 ────────────────────");
    println!(
        "baseline: added={} removed={} new_failures={} resolved_failures={} changed={}（新增/删除/新增失败/已解决/结论变化）",
        summary["added"],
        summary["removed"],
        summary["new_failures"],
        summary["resolved_failures"],
        summary["changed"]
    );
    for key in ["added", "removed", "new_failures", "resolved_failures"] {
        let names: Vec<&str> = diff[key]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        if !names.is_empty() {
            println!("  {key}: {}", names.join("、"));
        }
    }
    if let Some(changed) = diff["changed"].as_array() {
        for c in changed {
            println!(
                "  changed: {} {}→{}",
                c["program"].as_str().unwrap_or(""),
                c["before"].as_str().unwrap_or(""),
                c["after"].as_str().unwrap_or("")
            );
        }
    }
}

/// 并行批量体检：入口按规范化路径字典序固定索引；thread::scope 原子动态领任务，
/// 每份独立 `Result`（坏文件只记 ERROR，不中断整批），最后按原索引归约。
fn run_batch_check(
    entries: &[BatchInput],
    opts: &CheckOpts,
    resources: &SharedCheckResources,
    jobs: Jobs,
    notes: Vec<String>,
) -> BatchReport {
    let requested = match jobs {
        Jobs::Auto => std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        Jobs::Fixed(n) => n,
    };
    let workers = requested.max(1).min(entries.len().max(1));
    let mut results: Vec<(usize, Result<CheckReport, String>)> = if workers <= 1
        || entries.len() < 2
    {
        entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                (
                    i,
                    run_check_with_resources(&e.actual, opts, resources, Some(1)),
                )
            })
            .collect()
    } else {
        let next = AtomicUsize::new(0);
        let parts: Vec<Vec<(usize, Result<CheckReport, String>)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let next = &next;
                    scope.spawn(move || {
                        let mut local = Vec::new();
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= entries.len() {
                                break;
                            }
                            local.push((
                                i,
                                run_check_with_resources(
                                    &entries[i].actual,
                                    opts,
                                    resources,
                                    Some(1),
                                ),
                            ));
                        }
                        local
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("check worker panicked"))
                .collect()
        });
        let mut all: Vec<_> = parts.into_iter().flatten().collect();
        all.sort_unstable_by_key(|(i, _)| *i);
        all
    };

    let mut items = Vec::with_capacity(entries.len());
    let mut pass_count = 0usize;
    let mut incomplete_count = 0usize;
    let mut fail_count = 0usize;
    let mut error_count = 0usize;
    let mut compat_checked = 0usize;
    let mut compat_loadable = 0usize;
    let mut compat_not_loadable = 0usize;
    for (idx, result) in results.drain(..) {
        let entry = &entries[idx];
        match result {
            Ok(mut report) => {
                // 装载兼容只在可解析的程序上产出；ERROR（连体检解析都失败）不产出
                // 半份 compat 结论，也不计入 checked/loadable/not_loadable。
                let compat = if opts.compat {
                    compute_batch_compat(&entry.actual)
                } else {
                    None
                };
                if let Some(c) = &compat {
                    compat_checked += 1;
                    if c.loadable {
                        compat_loadable += 1;
                    } else {
                        compat_not_loadable += 1;
                    }
                }
                report.program = entry.display.clone();
                match report.verdict {
                    "PASS" => pass_count += 1,
                    "INCOMPLETE" => incomplete_count += 1,
                    _ => fail_count += 1,
                }
                items.push(BatchItem {
                    display: entry.display.clone(),
                    verdict: report.verdict,
                    exit_code: report.exit_code,
                    report: Some(report),
                    error: None,
                    compat,
                });
            }
            Err(msg) => {
                error_count += 1;
                items.push(BatchItem {
                    display: entry.display.clone(),
                    verdict: "ERROR",
                    exit_code: 2,
                    report: None,
                    error: Some(msg),
                    compat: None,
                });
            }
        }
    }
    // 汇总退出码优先级：FAIL/ERROR/装载兼容不通过(1) > INCOMPLETE(3) > PASS(0)；
    // INCOMPLETE 绝不计入 PASS。
    let (verdict, exit_code) = if fail_count > 0 || error_count > 0 || compat_not_loadable > 0 {
        ("FAIL", 1)
    } else if incomplete_count > 0 {
        ("INCOMPLETE", 3)
    } else {
        ("PASS", 0)
    };
    BatchReport {
        model: resources.model().name.clone(),
        dt_ms: opts.dt_ms,
        verdict,
        exit_code,
        total: entries.len(),
        pass_count,
        incomplete_count,
        fail_count,
        error_count,
        compat_enabled: opts.compat,
        compat_checked,
        compat_loadable,
        compat_not_loadable,
        items,
        notes,
    }
}

fn join_names(names: &[&str]) -> String {
    if names.is_empty() {
        "（无）".to_string()
    } else {
        names.join("、")
    }
}

fn print_batch_report(r: &BatchReport) {
    println!(
        "check-batch: programs={} model={} dt={:.0}ms",
        r.total, r.model, r.dt_ms
    );
    println!("──────── 批量体检（FAIL > INCOMPLETE > PASS）────────────");
    for group in ["FAIL", "ERROR", "INCOMPLETE", "PASS"] {
        let members: Vec<&BatchItem> = r.items.iter().filter(|it| it.verdict == group).collect();
        if members.is_empty() {
            continue;
        }
        println!("{group} ({})", members.len());
        for it in members {
            match it.verdict {
                "PASS" => println!("  PASS        {}", it.display),
                "FAIL" => {
                    let failed = it
                        .report
                        .as_ref()
                        .map(|rep| join_names(&rep.failed_sections))
                        .unwrap_or_else(|| "（无）".to_string());
                    println!("  FAIL        {}  failed: {failed}", it.display);
                }
                "INCOMPLETE" => {
                    let skipped = it
                        .report
                        .as_ref()
                        .map(|rep| join_names(&rep.skipped_sections))
                        .unwrap_or_else(|| "（无）".to_string());
                    println!("  INCOMPLETE  {}  skipped: {skipped}", it.display);
                }
                _ => {
                    let msg = it
                        .error
                        .as_deref()
                        .unwrap_or("input error")
                        .lines()
                        .next()
                        .unwrap_or("input error");
                    println!("  ERROR       {}  {msg}", it.display);
                }
            }
            if let Some(c) = &it.compat {
                if c.loadable {
                    println!("              compat: loadable");
                } else {
                    println!(
                        "              compat: NOT-LOADABLE codes={}",
                        c.codes.join(", ")
                    );
                }
            }
        }
    }
    println!("──────── 汇总 ─────────────────────────────");
    println!(
        "total={} pass_count={} incomplete_count={} fail_count={} error_count={}",
        r.total, r.pass_count, r.incomplete_count, r.fail_count, r.error_count
    );
    if r.compat_enabled {
        println!(
            "compat: checked={} loadable={} not_loadable={}",
            r.compat_checked, r.compat_loadable, r.compat_not_loadable
        );
    }
    match r.verdict {
        "FAIL" if r.compat_enabled => {
            println!("结论      FAIL（存在 FAIL/ERROR/装载兼容失败，优先级最高）")
        }
        "FAIL" => println!("结论      FAIL（存在 FAIL/ERROR，优先级最高）"),
        "INCOMPLETE" => {
            println!("结论      INCOMPLETE（无 FAIL/ERROR，但有检查项没跑；没查≠没事）")
        }
        _ => println!("结论      PASS（全部程序三项检查都跑过且通过）"),
    }
    for note in &r.notes {
        println!("note: {note}");
    }
}

fn slash_normalize_str(v: &mut Value) {
    if let Some(s) = v.as_str() {
        *v = Value::String(s.replace('\\', "/"));
    }
}

/// 批量内嵌报告里的路径类字符串统一 `\` → `/`（单文件 `run_check` 的旧 JSON 契约不动）。
fn normalize_embedded_report_paths(rep: &mut Value) {
    slash_normalize_str(&mut rep["program"]);
    if let Some(ctx) = rep.get_mut("context") {
        if let Some(pr) = ctx.get_mut("pr_table").and_then(|v| v.get_mut("path")) {
            *pr = Value::String(pr.as_str().unwrap_or_default().replace('\\', "/"));
        }
        if let Some(frames) = ctx.get_mut("frames").and_then(|v| v.get_mut("path")) {
            *frames = Value::String(frames.as_str().unwrap_or_default().replace('\\', "/"));
        }
        slash_normalize_str(&mut ctx["limits_source"]);
    }
    if let Some(sections) = rep.get_mut("sections").and_then(|v| v.as_array_mut()) {
        for sec in sections {
            if let Some(ls) = sec
                .get_mut("detail")
                .and_then(|d| d.get_mut("limits_source"))
            {
                slash_normalize_str(ls);
            }
        }
    }
}

fn compat_json(c: &CompatInfo) -> Value {
    json!({
        "loadable": c.loadable,
        "exit_code": if c.loadable { 0 } else { 1 },
        "program": c.program,
        "codes": c.codes,
        "reasons": c.reasons,
    })
}

/// 批量 JSON（确定性：结果按 program 路径升序；不含并发度/耗时字段，jobs 1 与 auto 逐字节一致）。
fn batch_report_json(r: &BatchReport) -> Value {
    let results: Vec<Value> = r
        .items
        .iter()
        .map(|it| {
            let mut value = match &it.report {
                Some(rep) => {
                    let mut embedded = report_json(rep);
                    normalize_embedded_report_paths(&mut embedded);
                    json!({
                        "program": &it.display,
                        "verdict": it.verdict,
                        "exit_code": it.exit_code,
                        "error": Value::Null,
                        "failed_sections": &rep.failed_sections,
                        "skipped_sections": &rep.skipped_sections,
                        "report": embedded,
                    })
                }
                None => json!({
                    "program": &it.display,
                    "verdict": it.verdict,
                    "exit_code": it.exit_code,
                    "error": &it.error,
                    "failed_sections": Vec::<&str>::new(),
                    "skipped_sections": Vec::<&str>::new(),
                    "report": Value::Null,
                }),
            };
            if r.compat_enabled {
                let c = it.compat.as_ref().map(compat_json).unwrap_or(Value::Null);
                value["compat"] = c;
            }
            value
        })
        .collect();
    let mut report = json!({
        "schema": "rgx/check-batch/v0.1",
        "model": r.model,
        "dt_ms": r.dt_ms,
        "verdict": r.verdict,
        "exit_code": r.exit_code,
        "summary": {
            "total": r.total,
            "pass_count": r.pass_count,
            "incomplete_count": r.incomplete_count,
            "fail_count": r.fail_count,
            "error_count": r.error_count,
        },
        "notes": &r.notes,
        "results": results,
    });
    if r.compat_enabled {
        report["compat"] = json!({
            "checked": r.compat_checked,
            "loadable": r.compat_loadable,
            "not_loadable": r.compat_not_loadable,
        });
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
            .to_string_lossy()
            .replace('\\', "/")
    }

    #[test]
    fn shared_resources_reject_bad_gap_and_tcp_radius_before_reading_inputs() {
        let entry = crate::mcp::cached_model(&fixture("synth6-3d.def")).expect("fixture model");
        let missing_input = "definitely-missing-check-input-for-bounds-test";

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let mut opts = CheckOpts {
                gap: bad,
                pr_table: Some(missing_input.to_string()),
                ..CheckOpts::default()
            };
            let err = SharedCheckResources::load(&opts, entry.clone())
                .err()
                .expect("bad gap must be rejected");
            assert!(
                err.starts_with("--gap") && err.contains("finite"),
                "gap={bad}: {err}"
            );
            // 参数校验必须先于读取 PR 表（否则缺文件错误会盖过参数错）
            assert!(!err.contains(missing_input), "gap={bad}: {err}");
            opts.gap = 0.0;
        }

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -5.0] {
            let opts = CheckOpts {
                tcp_radius: bad,
                pr_table: Some(missing_input.to_string()),
                ..CheckOpts::default()
            };
            let err = SharedCheckResources::load(&opts, entry.clone())
                .err()
                .expect("bad tcp-radius must be rejected");
            assert!(
                err.starts_with("--tcp-radius") && err.contains("finite"),
                "radius={bad}: {err}"
            );
            assert!(!err.contains(missing_input), "radius={bad}: {err}");
        }

        // 合法默认值 gap=0 / tcp-radius=20 不被误伤
        assert!(SharedCheckResources::load(&CheckOpts::default(), entry.clone()).is_ok());
        assert!(
            SharedCheckResources::load(
                &CheckOpts {
                    gap: 0.0,
                    tcp_radius: 20.0,
                    ..CheckOpts::default()
                },
                entry.clone()
            )
            .is_ok()
        );
    }

    fn verdict_map(entries: &[(&str, &str)]) -> std::collections::BTreeMap<String, VerdictEntry> {
        entries
            .iter()
            .map(|(p, v)| {
                (
                    (*p).to_string(),
                    VerdictEntry {
                        verdict: (*v).to_string(),
                        compat_bad: false,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn baseline_diff_boundary_semantics() {
        let base = verdict_map(&[
            ("same_pass.ls", "PASS"),
            ("same_fail.ls", "FAIL"),
            ("pass_to_incomplete.ls", "PASS"),
            ("incomplete_to_pass.ls", "INCOMPLETE"),
            ("fail_to_error.ls", "FAIL"),
            ("error_to_fail.ls", "ERROR"),
            ("incomplete_to_fail.ls", "INCOMPLETE"),
            ("fail_to_incomplete.ls", "FAIL"),
            ("fail_to_pass.ls", "FAIL"),
            ("pass_to_fail.ls", "PASS"),
        ]);
        let cur = verdict_map(&[
            ("same_pass.ls", "PASS"),
            ("same_fail.ls", "FAIL"),
            ("pass_to_incomplete.ls", "INCOMPLETE"),
            ("incomplete_to_pass.ls", "PASS"),
            ("fail_to_error.ls", "ERROR"),
            ("error_to_fail.ls", "FAIL"),
            ("incomplete_to_fail.ls", "FAIL"),
            ("fail_to_incomplete.ls", "INCOMPLETE"),
            ("fail_to_pass.ls", "PASS"),
            ("pass_to_fail.ls", "FAIL"),
        ]);
        let diff = baseline_diff_json(&base, &cur);
        assert_eq!(
            diff["changed"],
            json!([
                {"program": "error_to_fail.ls", "before": "ERROR", "after": "FAIL"},
                {"program": "fail_to_error.ls", "before": "FAIL", "after": "ERROR"},
                {"program": "fail_to_incomplete.ls", "before": "FAIL", "after": "INCOMPLETE"},
                {"program": "fail_to_pass.ls", "before": "FAIL", "after": "PASS"},
                {"program": "incomplete_to_fail.ls", "before": "INCOMPLETE", "after": "FAIL"},
                {"program": "incomplete_to_pass.ls", "before": "INCOMPLETE", "after": "PASS"},
                {"program": "pass_to_fail.ls", "before": "PASS", "after": "FAIL"},
                {"program": "pass_to_incomplete.ls", "before": "PASS", "after": "INCOMPLETE"},
            ])
        );
        // 相同 verdict 不进 changed；PASS→INCOMPLETE 不是 new_failure；
        // FAIL→ERROR 两侧都 bad，不算 new/resolved；INCOMPLETE→FAIL 是 new_failure；
        // FAIL→INCOMPLETE 是 resolved_failure；INCOMPLETE→PASS 只 changed。
        assert_eq!(
            diff["new_failures"],
            json!(["incomplete_to_fail.ls", "pass_to_fail.ls"])
        );
        assert_eq!(
            diff["resolved_failures"],
            json!(["fail_to_incomplete.ls", "fail_to_pass.ls"])
        );
        assert_eq!(diff["summary"]["changed"], 8);
        assert_eq!(diff["summary"]["total_baseline"], 10);
        assert_eq!(diff["summary"]["total_current"], 10);
    }

    #[test]
    fn baseline_parser_validates_schema_and_duplicate_normalized_programs() {
        let ok = parse_baseline(
            r#"{"schema":"rgx/check-batch/v0.1","results":[
                {"program":"dir\\a.ls","verdict":"FAIL"},
                {"program":"dir/b.ls","verdict":"PASS"}
            ],"baseline_diff":{"ignored":true}}"#,
        )
        .expect("valid baseline");
        assert_eq!(ok.len(), 2);
        assert_eq!(ok["dir/a.ls"].verdict, "FAIL");
        assert_eq!(ok["dir/b.ls"].verdict, "PASS");

        for bad in [
            "not json",
            "[]",
            r#"{"results":[]}"#,
            r#"{"schema":"rgx/check-batch/v0.0","results":[]}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":{}}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":[{"verdict":"PASS"}]}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":[{"program":"","verdict":"PASS"}]}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":[{"program":"a.ls"}]}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":[{"program":"a.ls","verdict":"OK"}]}"#,
            r#"{"schema":"rgx/check-batch/v0.1","results":[
                {"program":"a/a.ls","verdict":"PASS"},
                {"program":"a\\a.ls","verdict":"FAIL"}
            ]}"#,
        ] {
            assert!(parse_baseline(bad).is_err(), "must reject: {bad}");
        }
    }

    #[test]
    fn baseline_compat_bad_participates_in_new_and_resolved_failures() {
        let mut base = verdict_map(&[("a.ls", "PASS"), ("b.ls", "PASS")]);
        base.get_mut("a.ls").unwrap().compat_bad = true;
        let mut cur = verdict_map(&[("a.ls", "PASS"), ("b.ls", "PASS")]);
        cur.get_mut("b.ls").unwrap().compat_bad = true;
        let diff = baseline_diff_json(&base, &cur);
        assert_eq!(diff["new_failures"], json!(["b.ls"]));
        assert_eq!(diff["resolved_failures"], json!(["a.ls"]));
        assert_eq!(
            diff["changed"],
            json!([]),
            "compat-only changes are not verdict changes"
        );
    }

    #[test]
    fn shared_resources_keep_existing_dt_and_assume_seconds_order() {
        let entry = crate::mcp::cached_model(&fixture("synth6-3d.def")).expect("fixture model");
        let dt_err = SharedCheckResources::load(
            &CheckOpts {
                dt_ms: f64::NAN,
                gap: f64::NAN,
                ..CheckOpts::default()
            },
            entry.clone(),
        )
        .err()
        .expect("bad dt must be rejected");
        assert_eq!(
            dt_err,
            "--dt must be a positive number of milliseconds".to_string()
        );

        let assume_err = SharedCheckResources::load(
            &CheckOpts {
                assume_seconds: Some(-2.0),
                gap: f64::NAN,
                ..CheckOpts::default()
            },
            entry,
        )
        .err()
        .expect("bad assume-seconds must be rejected");
        assert_eq!(
            assume_err,
            "--assume-seconds must be a positive number".to_string()
        );
    }
}
