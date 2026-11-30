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

use std::path::Path;
use std::process::ExitCode;

use rgx_geom::{LinkMesh, RobotMesh, SelfCollisionOptions};
use rgx_kin::reach::{ReachOptions, ReachVerdict, check_points};

const USAGE: &str = "usage: rgx check <program.ls|moves.json> --model <label|def> \
    [--robot-mesh <rig.json>] [--obstacle <mesh.json|stl|obj>] [--tcp-radius mm] \
    [--gap mm] [--dt ms] [--check-adjacent] [--limits-file <json>] \
    [--assume-seconds d] [--json]";

/// 命令行选项。
struct CheckOpts {
    model: Option<String>,
    robot_mesh: Option<String>,
    obstacle: Option<String>,
    tcp_radius: f64,
    gap: f64,
    dt_ms: f64,
    check_adjacent: bool,
    limits_file: Option<String>,
    assume_seconds: Option<f64>,
    /// 控制器回读的 PR 表（`.va` 文本或 JSON）；有它 `J PR[n]` 就能算。
    pr_table: Option<String>,
    /// 控制器回读的帧表（`$MNUFRAME`/`$MNUTOOL`）；有它非零 UF/UT 才会被应用。
    frames: Option<String>,
    json: bool,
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
        }
    }
}

/// 一个检查项的状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Pass,
    Fail,
    Skipped,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Pass => "PASS",
            Status::Fail => "FAIL",
            Status::Skipped => "SKIPPED",
        }
    }
}

/// 可达性检查的结果。
struct ReachSection {
    status: Status,
    total: usize,
    ok: usize,
    limit: usize,
    fail: usize,
    details: Vec<String>,
    limits_applied: bool,
    limits_source: Option<String>,
    skip_reason: Option<String>,
}

/// 本体自碰撞的结果。
struct SelfSection {
    status: Status,
    samples: usize,
    pairs_checked: usize,
    links_with_mesh: Vec<usize>,
    missing_links: Vec<usize>,
    hits: Vec<(usize, usize, usize, String)>,
    ik_filled: usize,
    skip_reason: Option<String>,
}

/// 刀尖（工具）碰撞的结果。
struct ToolSection {
    status: Status,
    samples: usize,
    violations: Vec<(usize, [f64; 3], String)>,
    skip_reason: Option<String>,
}

/// `rgx check <program.ls|moves.json> --model <M> [...]`
pub fn run(spec: &Path, args: &[&str]) -> ExitCode {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(model_spec) = opts.model.clone() else {
        eprintln!("rgx check 需要 --model（要用 FK/IK 把程序算成位姿）");
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let model = match crate::kin_resolve_model(&model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    // PR 表：控制器 `read_reg(n,'PR')` 的原样回读，或等价 JSON。
    // 没有它 ⇒ `J PR[n]` 只能是 unresolved（值在控制器）；有它 ⇒ 与 `P[n]` 等价。
    let prs = match &opts.pr_table {
        Some(path) => match crate::load_pr_table(std::path::Path::new(path)) {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    // 帧表：非零 UF/UT 的位姿要换算到基座系（语义来自控制器 A/B 实测）。
    let frames = match &opts.frames {
        Some(path) => match crate::load_frames(std::path::Path::new(path)) {
            Ok(f) => Some(f),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let (moves, notes, unresolved) = match crate::load_moves_full(
        spec,
        opts.assume_seconds,
        Some(&model),
        prs.as_ref(),
        frames.as_ref(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let dt_s = opts.dt_ms / 1000.0;
    if !dt_s.is_finite() || dt_s <= 0.0 {
        eprintln!("--dt must be a positive number of milliseconds");
        return ExitCode::from(2);
    }

    // ---- 1. 可达性 ----
    let mut reach_opts = ReachOptions {
        keep_solutions: 1,
        ..ReachOptions::default()
    };
    let limits_source =
        match crate::reach::apply_limits(&mut reach_opts, &model, opts.limits_file.as_deref()) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        };
    let targets = if is_ls(spec) {
        // 有 PR 表就让它也进分母：否则「12/13」的分母是 /POS 记录数，
        // 与运动语句数不对应（`J PR[n]` 没有 /POS 记录）。
        crate::program::ls_targets_with_prs(spec, &model, prs.as_ref())
    } else {
        Ok(crate::program::move_targets(&moves, &model))
    };
    let targets = match targets {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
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
        let report = check_points(&model, &targets, &reach_opts);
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
        match crate::program::sample_program(&model, &moves, dt_s) {
            Ok(s) => {
                if s.is_empty() {
                    eprintln!("no samples to check");
                    return ExitCode::from(2);
                }
                Some(s)
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };

    // ---- 2. 本体自碰撞 ----
    let self_sec = match opts.robot_mesh.as_deref() {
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
        Some(rig_path) => {
            let samples = samples.as_ref().expect("rig 存在时一定采样过");
            let rig = match crate::selfcheck::load_rig(Path::new(rig_path)) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            let mut chains: Vec<Vec<[[f64; 4]; 4]>> = Vec::new();
            for s in &samples.samples {
                if let Some(j) = s.joints {
                    match rgx_kin::fk::forward(&model, &j) {
                        Ok(c) => chains.push(c.frames),
                        Err(e) => {
                            eprintln!("FK failed: {e}");
                            return ExitCode::from(2);
                        }
                    }
                }
            }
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
            let report = match robot.check(
                &chains,
                SelfCollisionOptions {
                    gap: opts.gap,
                    check_adjacent: opts.check_adjacent,
                },
            ) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("self-collision failed: {e}");
                    return ExitCode::from(2);
                }
            };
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
    let tool_sec = match opts.obstacle.as_deref() {
        None => ToolSection {
            status: Status::Skipped,
            samples: 0,
            violations: Vec::new(),
            skip_reason: Some("缺 --obstacle（工位障碍物网格）".to_string()),
        },
        Some(obs_path) => {
            let samples = samples.as_ref().expect("obstacle 存在时一定采样过");
            let (obs_mesh, obs_bvh) = match crate::load_obstacle(Path::new(obs_path)) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            let (mk_mesh, mk_bvh) = match crate::tcp_marker(opts.tcp_radius) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            let mut violations = Vec::new();
            let mut checked = 0usize;
            for (i, s) in samples.samples.iter().enumerate() {
                let Some(p) = s.tcp else { continue };
                checked += 1;
                match crate::program::tcp_collision(
                    &p, &mk_mesh, &mk_bvh, &obs_mesh, &obs_bvh, opts.gap,
                ) {
                    Ok(Some(kind)) => violations.push((i, [p.x, p.y, p.z], kind.to_string())),
                    Ok(None) => {}
                    Err(e) => {
                        eprintln!("collision check failed: {e}");
                        return ExitCode::from(2);
                    }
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

    // ---- 总结论 ----
    let mut failed: Vec<&str> = Vec::new();
    let mut skipped: Vec<&str> = Vec::new();
    for (name, status) in [
        ("可达性", reach.status),
        ("本体碰撞", self_sec.status),
        ("刀尖碰撞", tool_sec.status),
    ] {
        match status {
            Status::Fail => failed.push(name),
            Status::Skipped => skipped.push(name),
            Status::Pass => {}
        }
    }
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

    if opts.json {
        let out = serde_json::json!({
            "program": spec.display().to_string(),
            "model": model.name,
            "dt_ms": opts.dt_ms,
            "verdict": verdict,
            "exit_code": exit,
            "calibrated": false,
            "notes": notes,
            // 取值在控制器（PR/偏移）而被跳过的运动语句：结论只覆盖剩下那些条。
            "unresolved": unresolved.iter().map(|u| serde_json::json!({
                "line": u.line_no, "raw": u.raw, "reason": u.reason,
            })).collect::<Vec<_>>(),
            "sections": {
                "reach": {
                    "status": reach.status.as_str(),
                    "points": reach.total,
                    "ok": reach.ok,
                    "limit": reach.limit,
                    "fail": reach.fail,
                    "limits_applied": reach.limits_applied,
                    "limits_source": reach.limits_source,
                    "skip_reason": reach.skip_reason,
                    "details": reach.details,
                },
                "self_collision": {
                    "status": self_sec.status.as_str(),
                    "samples": self_sec.samples,
                    "pairs_checked": self_sec.pairs_checked,
                    "links_with_mesh": self_sec.links_with_mesh,
                    "missing_links": self_sec.missing_links,
                    "ik_filled_samples": self_sec.ik_filled,
                    "skip_reason": self_sec.skip_reason,
                    "hits": self_sec.hits.iter().map(|(a, b, n, kind)| serde_json::json!({
                        "a_link": a, "b_link": b, "samples": n, "first_kind": kind
                    })).collect::<Vec<_>>(),
                },
                "tool_collision": {
                    "status": tool_sec.status.as_str(),
                    "samples": tool_sec.samples,
                    "violation_count": tool_sec.violations.len(),
                    "skip_reason": tool_sec.skip_reason,
                    "violations": tool_sec.violations.iter().map(|(i, p, kind)| serde_json::json!({
                        "sample": i, "tcp": p, "kind": kind
                    })).collect::<Vec<_>>(),
                },
            },
            "failed_sections": failed,
            "skipped_sections": skipped,
        });
        println!("{out}");
    } else {
        println!(
            "check: program={} model={} dt={:.0}ms",
            spec.display(),
            model.name,
            opts.dt_ms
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
        for n in &notes {
            println!("note: {n}");
        }
        println!("note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 结论只在这套运动学下成立");
    }

    ExitCode::from(exit)
}

/// `.ls` 输入？（moves.json 输入走运动指令取点）
fn is_ls(spec: &Path) -> bool {
    spec.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ls"))
}

/// 解析命令行选项。
fn parse_args(args: &[&str]) -> Result<CheckOpts, String> {
    let mut opts = CheckOpts::default();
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
                opts.tcp_radius = args
                    .get(i)
                    .and_then(|v| v.parse::<f64>().ok())
                    .ok_or("--tcp-radius needs mm")?;
            }
            "--gap" => {
                i += 1;
                opts.gap = args
                    .get(i)
                    .and_then(|v| v.parse::<f64>().ok())
                    .ok_or("--gap needs mm")?;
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
            "--check-adjacent" => opts.check_adjacent = true,
            "--json" => opts.json = true,
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }
    Ok(opts)
}
