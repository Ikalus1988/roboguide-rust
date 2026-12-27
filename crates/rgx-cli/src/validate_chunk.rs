//! `rgx validate-chunk`：**动作块（关节序列）确定性安全裁判**（issue #7）。
//!
//! 面向三个消费者：人类（上机前看一眼）、VLA/策略的 lookahead 预检、其它 MCP（把 rgx 当裁判）。
//! 判据口径与 `rgx check` 一致（ADR-002 / SOP §11.3「同一口径只留一份实现」）：
//!
//! - **没查 ≠ 没事**：缺限位表 / 连杆网格 / 障碍物网格 / 跳变阈值 ⇒ 该项 `SKIPPED`，
//!   总判最高 `INCOMPLETE`（只有「四项都跑过且都过」才 `PASS`）；
//! - **只做离线确定性计算**：不运动、不连控制器（要真机执行走 `roboguide-mcp`）；
//! - **三态结论**：`PASS` / `FAIL` / `INCOMPLETE`（没有 `ERR`；用法/输入错是退出码 2）；
//! - **首个失败帧号**必须给（帧号从 0 起，与输入数组下标一致）：排障靠它，不是「有失败」三个字。
//!
//! 四项判据：
//! 1. **关节限位**（`--limits-file`）：逐帧逐轴比对 `rgx_kin::limits::LimitTable`；
//! 2. **本体自碰撞**（`--robot-mesh`）：逐帧 FK 链 → `rgx_geom::RobotMesh::check`；
//! 3. **刀尖碰撞**（`--obstacle`）：逐帧 TCP 标记 vs 障碍物三角网窄相；
//! 4. **平滑度跳变**（`--max-jump-deg`）：相邻帧同一轴的最大绝对差。

use std::path::Path;
use std::process::ExitCode;

use rgx_geom::{LinkMesh, RobotMesh, SelfCollisionOptions};
use rgx_kin::limits::LimitTable;
use rgx_kin::model::RobotModel;
use serde_json::{Value, json};

use crate::check::Status;

const USAGE: &str = "usage: rgx validate-chunk --model <label|def> \
    (--joints 'j1,..,j6;j1,..,j6' | --joints-file <json>) \
    [--limits-file <json>] [--robot-mesh <rig.json>] [--obstacle <mesh.json|stl|obj>] \
    [--max-jump-deg <deg>] [--gap mm] [--tcp-radius mm] [--json]";

/// 失败明细上限（超过就截断并在 `notes[]` 里说明，避免 1000 帧把输出撑爆）。
pub const MAX_ISSUES: usize = 64;

/// 一项检查的输出（一行摘要 + 三态）。
#[derive(Debug, Clone)]
pub struct SectionOut {
    pub status: Status,
    pub detail: String,
}

/// 一处失败：帧号（从 0 起）+ 判据名 + 说明。
#[derive(Debug, Clone, PartialEq)]
pub struct FrameIssue {
    pub frame: usize,
    pub kind: &'static str,
    pub detail: String,
}

/// 一次 chunk 校验的**纯数据**结果（无 stdout、无退出码）。
#[derive(Debug, Clone)]
pub struct ChunkReport {
    pub model: String,
    pub frames: usize,
    pub verdict: &'static str,
    pub exit_code: u8,
    pub limits: SectionOut,
    pub self_collision: SectionOut,
    pub tool_collision: SectionOut,
    pub smoothness: SectionOut,
    /// 首个失败（已按帧号升序；排障入口）。
    pub first_failure: Option<FrameIssue>,
    /// 失败明细（按帧号升序，最多 [`MAX_ISSUES`] 条）。
    pub failures: Vec<FrameIssue>,
    /// 失败总数（截断前计数，`failures` 只保留前 [`MAX_ISSUES`] 条）。
    pub total_failures: usize,
    pub notes: Vec<String>,
}

/// 校验选项（CLI 与 MCP 共用；字段 `pub` 是为了让 MCP 侧直接构造）。
#[derive(Debug, Clone)]
pub struct ChunkOpts {
    pub limits_file: Option<String>,
    pub robot_mesh: Option<String>,
    pub obstacle: Option<String>,
    pub max_jump_deg: Option<f64>,
    pub gap: f64,
    pub tcp_radius: f64,
    pub json: bool,
}

impl Default for ChunkOpts {
    fn default() -> Self {
        ChunkOpts {
            limits_file: None,
            robot_mesh: None,
            obstacle: None,
            max_jump_deg: None,
            gap: 0.0,
            tcp_radius: 20.0,
            json: false,
        }
    }
}

/// 入口参数校验（CLI 与 MCP 共用同一口径，避免无 mesh/obstacle 时非法数值被
/// 静默跳过并返回 INCOMPLETE）：
/// - `gap` 必须有限且 >= 0；
/// - `tcp_radius` 必须有限且 > 0；
/// - `max_jump_deg` 若给出必须有限且 > 0。
fn validate_opts(opts: &ChunkOpts) -> Result<(), String> {
    if !opts.gap.is_finite() || opts.gap < 0.0 {
        return Err(format!(
            "--gap 非法：必须是有限非负数（>= 0），收到 {}",
            opts.gap
        ));
    }
    if !opts.tcp_radius.is_finite() || opts.tcp_radius <= 0.0 {
        return Err(format!(
            "--tcp-radius 非法：必须是正有限数（> 0），收到 {}",
            opts.tcp_radius
        ));
    }
    if let Some(v) = opts.max_jump_deg
        && (!v.is_finite() || v <= 0.0)
    {
        return Err(format!(
            "--max-jump-deg 非法：必须是正有限数（> 0），收到 {v}"
        ));
    }
    Ok(())
}

/// 核心判据：机型 + 关节序列 → [`ChunkReport`]。
///
/// 输入错误（帧为空 / 非有限值 / 文件读不了 / 机型查不到 / FK 失败）一律 `Err`：
/// **不留半份结论**（与 `rgx check` 同口径）。
pub fn validate(
    model: &RobotModel,
    joints: &[[f64; 6]],
    opts: &ChunkOpts,
) -> Result<ChunkReport, String> {
    validate_opts(opts)?;
    if joints.is_empty() {
        return Err("需要至少一帧关节角（6 个数一组）".to_string());
    }
    for (i, j) in joints.iter().enumerate() {
        if !j.iter().all(|v| v.is_finite()) {
            return Err(format!("第 {i} 帧关节角含非有限值：{j:?}"));
        }
    }
    let mut notes: Vec<String> = Vec::new();
    let mut issues: Vec<FrameIssue> = Vec::new();

    // ---- 1. 关节限位 ----
    let limits = match opts.limits_file.as_deref() {
        None => SectionOut {
            status: Status::Skipped,
            detail: "缺 --limits-file（机型关节限位表）；没查 ≠ 没事".to_string(),
        },
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
            let table = LimitTable::from_json(&text).map_err(|e| format!("INVALID {path}: {e}"))?;
            let lim = table.get(&model.name).map_err(|e| {
                format!(
                    "{e}（表内机型：{:?}；--limits-file 的键要与机型名归一后一致）",
                    table.model_names()
                )
            })?;
            let start = issues.len();
            for (fi, j) in joints.iter().enumerate() {
                for (ai, v) in j.iter().enumerate() {
                    let [lo, hi] = lim.joints[ai];
                    if *v < lo - 1e-9 || *v > hi + 1e-9 {
                        issues.push(FrameIssue {
                            frame: fi,
                            kind: "limits",
                            detail: format!("J{}={:.3}° 超出 [{:.3}, {:.3}]", ai + 1, v, lo, hi),
                        });
                    }
                }
            }
            let n = issues.len() - start;
            if n == 0 {
                SectionOut {
                    status: Status::Pass,
                    detail: format!(
                        "{} 帧 × 6 轴全在限位内（来源：{}）",
                        joints.len(),
                        if lim.source.is_empty() {
                            "无出处注记"
                        } else {
                            &lim.source
                        }
                    ),
                }
            } else {
                SectionOut {
                    status: Status::Fail,
                    detail: format!("{n} 处越限（首处：第 {} 帧）", issues[start].frame),
                }
            }
        }
    };

    // ---- 2/3 的 FK 链（一次算好，两段共用）----
    let need_fk = opts.robot_mesh.is_some() || opts.obstacle.is_some();
    let chains: Vec<Vec<[[f64; 4]; 4]>> = if need_fk {
        let mut out = Vec::with_capacity(joints.len());
        for (fi, j) in joints.iter().enumerate() {
            let c =
                rgx_kin::fk::forward(model, j).map_err(|e| format!("第 {fi} 帧 FK 失败：{e}"))?;
            out.push(c.frames);
        }
        out
    } else {
        Vec::new()
    };

    // ---- 2. 本体自碰撞 ----
    let self_collision = match opts.robot_mesh.as_deref() {
        None => SectionOut {
            status: Status::Skipped,
            detail: "缺 --robot-mesh（连杆网格 ↔ 关节绑定）".to_string(),
        },
        Some(rig_path) => {
            let rig = crate::selfcheck::load_rig(Path::new(rig_path))?;
            let robot = RobotMesh::new(
                rig.iter()
                    .map(|s| {
                        LinkMesh::with_local(
                            s.link_index,
                            crate::selfcheck::clone_mesh(&s.mesh),
                            s.local,
                        )
                    })
                    .collect(),
            );
            let report = robot
                .check(
                    &chains,
                    SelfCollisionOptions {
                        gap: opts.gap,
                        check_adjacent: false,
                    },
                )
                .map_err(|e| format!("self-collision failed: {e}"))?;
            if report.is_clear() {
                SectionOut {
                    status: Status::Pass,
                    detail: format!(
                        "{} 帧、{} 对连杆组合检查：本体无干涉",
                        report.samples, report.pairs_checked
                    ),
                }
            } else {
                let start = issues.len();
                for h in &report.hits {
                    issues.push(FrameIssue {
                        frame: h.first_sample,
                        kind: "self_collision",
                        detail: format!(
                            "link {} ↔ {} 撞过 {} 帧（{}）",
                            h.a_link, h.b_link, h.samples, h.first_kind
                        ),
                    });
                }
                SectionOut {
                    status: Status::Fail,
                    detail: format!(
                        "{} 对连杆有干涉（首处：第 {} 帧）",
                        issues.len() - start,
                        issues[start].frame
                    ),
                }
            }
        }
    };

    // ---- 3. 刀尖碰撞 ----
    let tool_collision = match opts.obstacle.as_deref() {
        None => SectionOut {
            status: Status::Skipped,
            detail: "缺 --obstacle（工位障碍物网格）".to_string(),
        },
        Some(obs_path) => {
            let (obs_mesh, obs_bvh) = crate::load_obstacle(Path::new(obs_path))?;
            let (mk_mesh, mk_bvh) = crate::tcp_marker(opts.tcp_radius)?;
            let start = issues.len();
            // `chains` 已经算过 FK（确认过没报错）；这里要的是 TCP 位姿，所以逐帧再取一次。
            for (fi, j) in joints.iter().enumerate() {
                let c = rgx_kin::fk::forward(model, j)
                    .map_err(|e| format!("第 {fi} 帧 FK 失败：{e}"))?;
                let p = c.tcp_pose();
                let hit = crate::program::tcp_collision(
                    &p, &mk_mesh, &mk_bvh, &obs_mesh, &obs_bvh, opts.gap,
                )
                .map_err(|e| format!("collision check failed: {e}"))?;
                if let Some(kind) = hit {
                    issues.push(FrameIssue {
                        frame: fi,
                        kind: "tool_collision",
                        detail: format!(
                            "TCP=({:.1}, {:.1}, {:.1}) 撞障碍物 [{kind}]",
                            p.x, p.y, p.z
                        ),
                    });
                }
            }
            let n = issues.len() - start;
            if n == 0 {
                SectionOut {
                    status: Status::Pass,
                    detail: format!("{} 帧刀尖全清", joints.len()),
                }
            } else {
                SectionOut {
                    status: Status::Fail,
                    detail: format!("{n} 帧撞障碍物（首帧：第 {} 帧）", issues[start].frame),
                }
            }
        }
    };

    // ---- 4. 平滑度（相邻帧跳变）----
    let smoothness = match opts.max_jump_deg {
        None => SectionOut {
            status: Status::Skipped,
            detail: "缺 --max-jump-deg（相邻帧允许的最大单轴跳变）".to_string(),
        },
        Some(max) => {
            let start = issues.len();
            let mut worst = 0.0f64;
            for (i, pair) in joints.windows(2).enumerate() {
                let frame = i + 1;
                for (a, (cur, prev)) in pair[1].iter().zip(pair[0].iter()).enumerate() {
                    let d = (cur - prev).abs();
                    worst = worst.max(d);
                    if d > max {
                        issues.push(FrameIssue {
                            frame,
                            kind: "smoothness",
                            detail: format!("J{} 相对前一帧跳 {d:.3}° > {max:.3}°", a + 1),
                        });
                    }
                }
            }
            let n = issues.len() - start;
            if n == 0 {
                SectionOut {
                    status: Status::Pass,
                    detail: format!("相邻帧最大单轴跳变 {worst:.3}° ≤ {max:.3}°"),
                }
            } else {
                SectionOut {
                    status: Status::Fail,
                    detail: format!("{n} 处跳变超阈（最大 {worst:.3}°）"),
                }
            }
        }
    };

    // ---- 汇总 ----
    issues.sort_by_key(|i| i.frame);
    let total = issues.len();
    if total > MAX_ISSUES {
        notes.push(format!(
            "失败明细只保留前 {MAX_ISSUES} 条（共 {total} 条）；--json 也只保留前 {MAX_ISSUES} 条，total_failures 给总数"
        ));
    }
    issues.truncate(MAX_ISSUES);
    let first_failure = issues.first().cloned();

    let sections = [&limits, &self_collision, &tool_collision, &smoothness];
    let any_fail = sections.iter().any(|s| s.status == Status::Fail);
    let skipped: Vec<&'static str> = [
        ("limits", Status::Skipped == limits.status),
        ("self_collision", Status::Skipped == self_collision.status),
        ("tool_collision", Status::Skipped == tool_collision.status),
        ("smoothness", Status::Skipped == smoothness.status),
    ]
    .iter()
    .filter(|(_, skip)| *skip)
    .map(|(n, _)| *n)
    .collect();
    let (verdict, exit_code) = if any_fail {
        ("FAIL", 1u8)
    } else if !skipped.is_empty() {
        ("INCOMPLETE", 3u8)
    } else {
        ("PASS", 0u8)
    };

    Ok(ChunkReport {
        model: model.name.clone(),
        frames: joints.len(),
        verdict,
        exit_code,
        limits,
        self_collision,
        tool_collision,
        smoothness,
        first_failure,
        failures: issues,
        total_failures: total,
        notes,
    })
}

impl ChunkReport {
    /// 跳过的判据名（`sections.*.status == SKIPPED`）。
    pub fn sections_skipped(&self) -> Vec<&'static str> {
        [
            ("limits", &self.limits),
            ("self_collision", &self.self_collision),
            ("tool_collision", &self.tool_collision),
            ("smoothness", &self.smoothness),
        ]
        .iter()
        .filter(|(_, s)| s.status == Status::Skipped)
        .map(|(n, _)| *n)
        .collect()
    }
}

/// JSON 形态（MCP 与 CLI 共用）。**按字段构造**；使用方按字段比，不许按字节比
/// （`serde_json` 的 `preserve_order` 会被 workspace 其它链打开，键序不稳定）。
pub fn report_json(r: &ChunkReport) -> Value {
    let sec = |s: &SectionOut| json!({"status": s.status.as_str(), "detail": s.detail});
    let issue = |i: &FrameIssue| json!({"frame": i.frame, "kind": i.kind, "detail": i.detail});
    json!({
        "model": r.model,
        "frames": r.frames,
        "verdict": r.verdict,
        "exit_code": r.exit_code,
        "first_failure": r.first_failure.as_ref().map(issue),
        "failures": r.failures.iter().map(issue).collect::<Vec<_>>(),
        "total_failures": r.total_failures,
        "sections": {
            "limits": sec(&r.limits),
            "self_collision": sec(&r.self_collision),
            "tool_collision": sec(&r.tool_collision),
            "smoothness": sec(&r.smoothness),
        },
        "skipped_sections": r.sections_skipped().iter().map(|n| json!(n)).collect::<Vec<_>>(),
        "notes": r.notes,
    })
}

/// `rgx validate-chunk ...`（薄壳：解析 → validate → 打印）。
pub fn run(args: &[&str]) -> ExitCode {
    let (model_spec, joints, opts) = match parse_args(args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let model = match crate::kin_resolve_model(&model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let report = match validate(&model, &joints, &opts) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    print_report(&report, opts.json);
    ExitCode::from(report.exit_code)
}

fn print_report(r: &ChunkReport, json_out: bool) {
    if json_out {
        println!("{}", report_json(r));
        return;
    }
    println!("validate-chunk: model={} frames={}", r.model, r.frames);
    for (name, s) in [
        ("关节限位", &r.limits),
        ("本体自碰撞", &r.self_collision),
        ("刀尖碰撞", &r.tool_collision),
        ("平滑度", &r.smoothness),
    ] {
        println!("{name:<12} {:<8} {}", s.status.as_str(), s.detail);
    }
    match r.verdict {
        "FAIL" => {
            let first = r
                .first_failure
                .as_ref()
                .map(|i| format!("首帧 #{}（{}）{}", i.frame, i.kind, i.detail))
                .unwrap_or_default();
            println!("结论      FAIL  {first}");
        }
        "INCOMPLETE" => println!(
            "结论      INCOMPLETE（缺 {}：没查 ≠ 没事）",
            r.sections_skipped().join("、")
        ),
        _ => println!("结论      PASS（四项都跑过且通过）"),
    }
    for n in &r.notes {
        println!("note: {n}");
    }
    println!(
        "note: 判据只在「这套运动学 + 这份输入」下成立（FK 未与 ROBOGUIDE 校准，issue #2 S4）"
    );
}

/// 解析 CLI 参数。
fn parse_args(args: &[&str]) -> Result<(String, Vec<[f64; 6]>, ChunkOpts), String> {
    let mut model: Option<String> = None;
    let mut inline: Option<String> = None;
    let mut joints_file: Option<String> = None;
    let mut opts = ChunkOpts::default();
    let mut i = 0usize;
    let need = |args: &[&str], i: usize, flag: &str| -> Result<String, String> {
        args.get(i + 1)
            .map(|s| s.to_string())
            .ok_or_else(|| format!("{flag} needs a value"))
    };
    while i < args.len() {
        match args[i] {
            "--model" | "-m" => {
                model = Some(need(args, i, "--model")?);
                i += 1;
            }
            "--joints" => {
                inline = Some(need(args, i, "--joints")?);
                i += 1;
            }
            "--joints-file" => {
                joints_file = Some(need(args, i, "--joints-file")?);
                i += 1;
            }
            "--limits-file" => {
                opts.limits_file = Some(need(args, i, "--limits-file")?);
                i += 1;
            }
            "--robot-mesh" => {
                opts.robot_mesh = Some(need(args, i, "--robot-mesh")?);
                i += 1;
            }
            "--obstacle" => {
                opts.obstacle = Some(need(args, i, "--obstacle")?);
                i += 1;
            }
            "--max-jump-deg" => {
                let v = need(args, i, "--max-jump-deg")?;
                opts.max_jump_deg = Some(
                    v.parse::<f64>()
                        .map_err(|_| format!("--max-jump-deg 不是数字：{v}"))?,
                );
                i += 1;
            }
            "--gap" => {
                let v = need(args, i, "--gap")?;
                opts.gap = v.parse().map_err(|_| format!("--gap 不是数字：{v}"))?;
                i += 1;
            }
            "--tcp-radius" => {
                let v = need(args, i, "--tcp-radius")?;
                opts.tcp_radius = v
                    .parse()
                    .map_err(|_| format!("--tcp-radius 不是数字：{v}"))?;
                i += 1;
            }
            "--json" => opts.json = true,
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }
    let model = model.ok_or("缺 --model（限位/碰撞都要机型来算 FK）")?;
    let joints = match (inline, joints_file) {
        (Some(_), Some(_)) => {
            return Err("--joints 与 --joints-file 只能给一个（避免两份口径打架）".to_string());
        }
        (None, None) => {
            return Err("缺关节序列：给 --joints 'j1,..,j6;…' 或 --joints-file <json>".into());
        }
        (Some(s), None) => parse_inline_frames(&s)?,
        (None, Some(path)) => parse_frames_file(&path)?,
    };
    validate_opts(&opts)?;
    Ok((model, joints, opts))
}

/// `j1,j2,j3,j4,j5,j6 ; …` → 帧序列。
fn parse_inline_frames(spec: &str) -> Result<Vec<[f64; 6]>, String> {
    let mut out = Vec::new();
    for (fi, frame) in spec.split(';').enumerate() {
        let frame = frame.trim();
        if frame.is_empty() {
            continue;
        }
        let vals =
            crate::parse_joint_list(frame).map_err(|e| format!("第 {fi} 帧关节角解析失败：{e}"))?;
        let arr: [f64; 6] = vals
            .try_into()
            .map_err(|v: Vec<f64>| format!("第 {fi} 帧需要 6 个关节角，给了 {}", v.len()))?;
        out.push(arr);
    }
    Ok(out)
}

/// `--joints-file`：`{"frames": [[…6…], …]}` 或裸 `[[…6…], …]`。
fn parse_frames_file(path: &str) -> Result<Vec<[f64; 6]>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let doc: Value = serde_json::from_str(&text).map_err(|e| format!("INVALID {path}: {e}"))?;
    let arr = doc
        .get("frames")
        .and_then(|v| v.as_array())
        .or_else(|| doc.as_array())
        .ok_or_else(|| format!("INVALID {path}: 需要 `{{\"frames\": [[…6…], …]}}` 或裸数组"))?;
    if arr.is_empty() {
        return Err(format!("INVALID {path}: frames 为空"));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (fi, f) in arr.iter().enumerate() {
        let vals = f.as_array().ok_or_else(|| format!("第 {fi} 帧不是数组"))?;
        if vals.len() != 6 {
            return Err(format!("第 {fi} 帧需要 6 个关节角，给了 {}", vals.len()));
        }
        let mut j = [0.0f64; 6];
        for (a, v) in vals.iter().enumerate() {
            j[a] = v
                .as_f64()
                .ok_or_else(|| format!("第 {fi} 帧第 {} 个值不是数字", a + 1))?;
        }
        out.push(j);
    }
    Ok(out)
}

/// MCP 工具 `validate_chunk` 的 schema（单点在本文件；B3 只引用）。
pub fn mcp_tool_spec() -> Value {
    json!({
        "name": "validate_chunk",
        "description": "动作块确定性安全裁判：给机型与关节角序列，逐帧判关节限位 / 本体自碰撞 / 刀尖碰撞 / 相邻帧跳变，\
                        给出 PASS/FAIL/INCOMPLETE + 首个失败帧号（帧号从 0 起）。缺哪项输入该项就 SKIPPED、总判最高 INCOMPLETE。\
                        离线只算不执行；要让机器人真动/上控制器请用 roboguide-mcp。",
        "inputSchema": {"type": "object", "properties": {
            "model": {"type": "string", "description": "机型标签或 .def 路径"},
            "joints": {"type": "array", "description": "关节角序列 [[j1..j6], ...]（度）",
                        "items": {"type": "array", "items": {"type": "number"}, "minItems": 6, "maxItems": 6}},
            "limits_file": {"type": "string", "description": "可选：机型关节限位表 JSON；不给则限位 SKIPPED"},
            "robot_mesh": {"type": "string", "description": "可选：连杆网格（rig.json）；不给则本体碰撞 SKIPPED"},
            "obstacle": {"type": "string", "description": "可选：障碍物网格；不给则刀尖碰撞 SKIPPED"},
            "max_jump_deg": {"type": "number", "description": "可选：相邻帧允许的最大单轴跳变（度）；不给则平滑度 SKIPPED"},
            "gap": {"type": "number", "default": 0},
            "tcp_radius_mm": {"type": "number", "default": 20}
        }, "required": ["model", "joints"]}
    })
}

/// 可选字符串参数：缺省或 `null` ⇒ `None`；存在非 `null` 必须是字符串，否则显式 Err（不静默忽略）。
fn optional_string_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("'{key}' must be a string")),
    }
}

/// 单帧关节角有限性检查（错误带 frame/axis 序号，供 MCP 前置校验与单测共用）。
fn check_mcp_joint_frame(fi: usize, j: &[f64; 6]) -> Result<(), String> {
    if let Some((a, v)) = j.iter().enumerate().find(|(_, v)| !v.is_finite()) {
        return Err(format!("frame {fi} axis {} 含非有限值：{v}", a + 1));
    }
    Ok(())
}

/// 解析 MCP `joints`：每帧必须是 6 元数字数组，逐值检查 `is_finite()`。
/// 在 `cached_model` 加载之前完成，坏形/非有限不加载模型、不产半份报告。
fn parse_mcp_joints(frames: &[Value]) -> Result<Vec<[f64; 6]>, String> {
    let mut joints: Vec<[f64; 6]> = Vec::with_capacity(frames.len());
    for (fi, f) in frames.iter().enumerate() {
        let vals = f.as_array().ok_or_else(|| format!("frame {fi} 不是数组"))?;
        if vals.len() != 6 {
            return Err(format!("frame {fi} 需要 6 个关节角，给了 {}", vals.len()));
        }
        let mut j = [0.0f64; 6];
        for (a, v) in vals.iter().enumerate() {
            j[a] = v
                .as_f64()
                .ok_or_else(|| format!("frame {fi} axis {} 不是数字", a + 1))?;
        }
        check_mcp_joint_frame(fi, &j)?;
        joints.push(j);
    }
    Ok(joints)
}

/// MCP 工具 `validate_chunk`（B3 只加一个 match 臂；判据仍在本文件）。
#[allow(dead_code)] // B3 接进 mcp.rs 的 tools/call 后就会被用到
pub fn tool_validate_chunk(args: &Value) -> Result<Value, String> {
    let model_spec = match args.get("model") {
        None | Some(Value::Null) => return Err("missing 'model' (label or .def path)".into()),
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("'model' must be a string (label or .def path)".into()),
    };
    let frames = match args.get("joints") {
        None | Some(Value::Null) => return Err("missing 'joints' ([[j1..j6], ...])".into()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("'joints' must be an array of frames ([[j1..j6], ...])".into()),
    };
    // 帧数上限与 mcp.rs 的 MAX_MCP_SAMPLES 同口径：超限在分配 Vec 之前就拒绝。
    if frames.len() > crate::mcp::MAX_MCP_SAMPLES {
        return Err(format!(
            "too many frames in joints: {} (limit {})",
            frames.len(),
            crate::mcp::MAX_MCP_SAMPLES
        ));
    }
    // 先完成所有入参形状/类型/有限性校验，再加载/缓存模型；坏输入不产半份报告。
    let joints = parse_mcp_joints(frames)?;
    let limits_file = optional_string_arg(args, "limits_file")?;
    let robot_mesh = optional_string_arg(args, "robot_mesh")?;
    let obstacle = optional_string_arg(args, "obstacle")?;
    // 数值参数与其它 MCP 工具共用同一套严格校验：非法类型/非有限/负值不静默回落默认。
    let max_jump_deg = crate::mcp::optional_positive_f64_arg(args, "max_jump_deg")?;
    let gap = crate::mcp::non_negative_f64_arg(args, "gap", 0.0)?;
    let tcp_radius = crate::mcp::positive_f64_arg(args, "tcp_radius_mm", 20.0)?;
    let entry = crate::mcp::cached_model(model_spec)?;
    let model = entry.model();
    let opts = ChunkOpts {
        limits_file,
        robot_mesh,
        obstacle,
        max_jump_deg,
        gap,
        tcp_radius,
        json: true,
    };
    let report = validate(model, &joints, &opts)?;
    Ok(report_json(&report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_joint_frame_rejects_non_finite_with_frame_and_axis() {
        let nan = [0.0, 0.0, f64::NAN, 0.0, 0.0, 0.0];
        let err = check_mcp_joint_frame(2, &nan).unwrap_err();
        assert!(err.contains("frame 2"), "{err}");
        assert!(err.contains("axis 3"), "{err}");
        let inf = [0.0, 0.0, 0.0, 0.0, 0.0, f64::INFINITY];
        let err = check_mcp_joint_frame(7, &inf).unwrap_err();
        assert!(err.contains("frame 7"), "{err}");
        assert!(err.contains("axis 6"), "{err}");
        assert!(check_mcp_joint_frame(0, &[0.0; 6]).is_ok());
    }

    #[test]
    fn bad_joints_or_optional_types_reject_before_model_resolution() {
        let bad_model = "/definitely/not/a/real/model.def";
        // 坏 joints + 无效 model：错误必须先报 joints（证明未进入 model 加载）。
        let err = tool_validate_chunk(&json!({
            "model": bad_model,
            "joints": [[0, 0, 0, 0, 0]]
        }))
        .unwrap_err();
        assert!(err.contains("frame 0"), "{err}");
        assert!(!err.contains(bad_model), "{err}");
        // 错类型可选字段 + 无效 model：错误必须先报字段名（同样证明未加载模型）。
        let err = tool_validate_chunk(&json!({
            "model": bad_model,
            "joints": [[0, 0, 0, 0, 0, 0]],
            "limits_file": 123
        }))
        .unwrap_err();
        assert!(err.contains("limits_file"), "{err}");
        assert!(!err.contains(bad_model), "{err}");
        // 缺省 / null 正控：不命中可选字段校验，走到 model 解析错误。
        for extra in [
            json!({}),
            json!({"limits_file": null, "robot_mesh": null, "obstacle": null}),
        ] {
            let mut args = json!({"model": bad_model, "joints": [[0, 0, 0, 0, 0, 0]]});
            for (k, v) in extra.as_object().unwrap() {
                args[k] = v.clone();
            }
            let err = tool_validate_chunk(&args).unwrap_err();
            assert!(err.contains(bad_model) || err.contains("model"), "{err}");
            assert!(!err.contains("must be a string"), "{err}");
        }
    }
}
