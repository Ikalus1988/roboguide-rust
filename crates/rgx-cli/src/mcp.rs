//! `rgx mcp` — 把离核能力暴露成 MCP 工具（stdio JSON-RPC 2.0，单文件分发）。
//!
//! 为什么在 rgx 里做：评审的第一性结论是「rgx = 纯离线确定性内核，Agent 要能原生调用」。
//! 传统做法是让 Agent 解析 CLI 文本输出，脆弱且慢；MCP 让人类与 Agent 共享同一批
//! 结构化能力（解析 / FK / 采样 / 碰撞 / 差分）。
//!
//! 协议面（手写 JSON-RPC，不引依赖；MCP 的 stdio 传输就是逐行 JSON）：
//! `initialize`、`notifications/initialized`、`ping`、`tools/list`、`tools/call`。
//! 未识别方法按 JSON-RPC 规范回 `-32601`；参数错误 `-32602`；工具内部失败用
//! `content[].text` + `isError: true`（Agent 能看见原因，不是静默空响应）。
//!
//! 口径：所有工具都**不做**机器人运动、不碰控制器（那是 roboguide-mcp 的活）；
//! FK 未校准（issue #2 S4）时输出里带 `calibrated: false`。

use std::io::{BufRead, Write};

use serde_json::{Value, json};

/// 服务名与协议版本（MCP 客户端在 initialize 阶段协商）。
const SERVER_NAME: &str = "rgx";
const PROTOCOL_VERSION: &str = "2024-11-05";

/// 运动学对拍的当前顶部（与 `rgx check` 共用一句，**不许谎报 `true`**）。
const CALIBRATION_NOTE: &str = crate::check::CALIBRATION_NOTE;

/// 处理一行请求：返回 `Some(response_json)`，通知（无 id）返回 `None`。
pub fn handle(line: &str) -> Option<String> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32700, "message": format!("parse error: {e}")}
                })
                .to_string(),
            );
        }
    };
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let is_notification = req.get("id").is_none();
    let method = req
        .get("method")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();

    let result: Result<Value, (i64, String)> = match method.as_str() {
        "initialize" => Ok(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
            "instructions": "rgx = 离线确定性内核（格式解析/运动学/碰撞/差分/生成/裁判）。\
                ① 单位：长度一律 mm、角度一律 deg（关节角与姿态角都是度）。\
                ② 离线边界：本服务不碰网络/COM/控制器；需要真机或虚拟控制器执行（建工位、灌程序、起停、读状态、TP、DI、录屏）请走 roboguide-mcp。\
                ③ 三端同源：人类主实体是原生桌面窗口，CLI 与 MCP 是 Agent 侧门，三者共用同一个 Rust 内核（同一口径只有一份实现）。"
        })),
        "notifications/initialized" | "notifications/cancelled" => return None,
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_specs() })),
        "tools/call" => call_tool(&req),
        other => Err((-32601, format!("method not found: {other}"))),
    };

    if is_notification {
        return None;
    }
    Some(match result {
        Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}).to_string(),
        Err((code, message)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                .to_string()
        }
    })
}

fn tool_specs() -> Value {
    json!([
        {
            "name": "list_models",
            "description": "列 ROBOGUIDE 机器人库（RGX_ROBOT_LIB）里的机型与关节数；filter 为大小写不敏感子串。",
            "inputSchema": {"type": "object", "properties": {
                "filter": {"type": "string", "description": "机型名子串，如 m10ia"}
            }}
        },
        {
            "name": "fk",
            "description": "给关节角算 TCP（XYZWPR）。运动学尚未与 ROBOGUIDE 校准，返回带 calibrated=false。",
            "inputSchema": {"type": "object", "properties": {
                "model": {"type": "string", "description": "机型标签或 .def 路径"},
                "joints": {"type": "array", "items": {"type": "number"}, "minItems": 6, "maxItems": 6}
            }, "required": ["model", "joints"]}
        },
        {
            "name": "ik",
            "description": "逆解：目标 TCP 位姿 → 关节角（数值多解，返回全部收敛解）。给 'config' 可按解支（F/N·U/D·T/B）选解——需要一份显式约定，未对拍时结果自带标记。",
            "inputSchema": {"type": "object", "properties": {
                "model": {"type": "string"},
                "pose": {"type": "object", "description": "x/y/z/w/p/r，缺省 w/p/r 视为 0"},
                "max_seeds": {"type": "integer", "minimum": 1, "default": 8},
                "seed": {"type": "array", "items": {"type": "number"}, "minItems": 6, "maxItems": 6,
                         "description": "可选：只从这一颗种子解（便于复现）"},
                "config": {"type": "string", "description": "可选：想要的构型串，如 'N U T, 0, 0, 0'；给了就按解支筛解并报出被滤掉的解"},
                "convention": {"type": "string", "description": "可选：约定 JSON 路径（front/up/top 各 {axis, threshold} + turn_zero_deg/turn_sign/calibrated）；不给就用合成约定（未对拍）"}
            }, "required": ["model", "pose"]}
        },
        {
            "name": "parse_ls",
            "description": "解析 .ls 程序：语句统计 + 运动语句（类型/速度/终止/位置引用）+ 位置记录数 + 静默丢失检查。",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string"}
            }, "required": ["path"]}
        },
        {
            "name": "sample_program",
            "description": "把 .ls 程序或指令 JSON 采样成轨迹摘要（段数/采样数/时长/TCP 包围盒）；不写文件。",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string"},
                "dt_ms": {"type": "number", "default": 50},
                "model": {"type": "string", "description": "J 运动要 FK 时给机型"},
                "cnt": {"type": "string", "enum": ["reject", "stop"], "default": "reject"},
                "assume_seconds": {"type": "number", "description": "% 速度的替代：每段固定时长"}
            }, "required": ["path"]}
        },
        {
            "name": "check_collision",
            "description": "TCP 路径（八面体标记）vs 障碍物三角网的 tri-tri 窄相碰撞；返回碰撞采样点。",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": ".ls 或指令 JSON"},
                "obstacle": {"type": "string", "description": "障碍物网格 JSON（vertices+triangles 或 triangle_soup）"},
                "dt_ms": {"type": "number", "default": 50},
                "model": {"type": "string"},
                "tcp_radius_mm": {"type": "number", "default": 20},
                "gap_mm": {"type": "number", "default": 0}
            }, "required": ["path", "obstacle"]}
        },
        {
            "name": "diff_golden",
            "description": "金标准差分（rgx-golden/v0.1）：逐点关节角 + 节拍偏差，判据默认 0.1°/7%。",
            "inputSchema": {"type": "object", "properties": {
                "a": {"type": "string"},
                "b": {"type": "string"},
                "joint_tol_deg": {"type": "number", "default": 0.1},
                "cycle_tol_pct": {"type": "number", "default": 7.0},
                "model": {"type": "string", "description": "可选：给机型则追加 TCP 级对比（G3.2 口径）"}
            }, "required": ["a", "b"]}
        },
        crate::check::mcp_tool_spec(),
        crate::emit::mcp_tool_spec(),
        crate::validate_chunk::mcp_tool_spec()
    ])
}

fn call_tool(req: &Value) -> Result<Value, (i64, String)> {
    let params = req.get("params").ok_or((-32602, "missing params".into()))?;
    let name = params
        .get("name")
        .and_then(|n| n.as_str())
        .ok_or((-32602, "missing tool name".into()))?;
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);

    let result = match name {
        "list_models" => tool_list_models(args),
        "fk" => tool_fk(args),
        "ik" => tool_ik(args),
        "parse_ls" => tool_parse_ls(args),
        "sample_program" => tool_sample_program(args),
        "check_collision" => tool_check_collision(args),
        "diff_golden" => tool_diff_golden(args),
        "check_program" => crate::check::tool_check_program(args),
        "emit_ls" => crate::emit::tool_emit_ls(args),
        "validate_chunk" => crate::validate_chunk::tool_validate_chunk(args),
        other => Err(format!("unknown tool: {other}")),
    };

    Ok(match result {
        Ok(v) => json!({
            "content": [{"type": "text", "text": v.to_string()}],
            "isError": false
        }),
        Err(e) => json!({
            "content": [{"type": "text", "text": e}],
            "isError": true
        }),
    })
}

fn arg_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("missing '{key}' (string)"))
}

fn arg_f64(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .ok_or_else(|| format!("'{key}' must be a number")),
    }
}

fn tool_list_models(args: &Value) -> Result<Value, String> {
    let dir = rgx_kin::model::robot_library_dir();
    let filter = args
        .get("filter")
        .and_then(|v| v.as_str())
        .map(|s| s.to_lowercase());
    let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| {
            format!(
                "cannot read robot library {} ({e}); set RGX_ROBOT_LIB",
                dir.display()
            )
        })?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("-3d.def"))
        })
        .collect();
    entries.sort();
    let mut models = Vec::new();
    for path in entries {
        let stem = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .trim_end_matches("-3d")
            .to_string();
        if let Some(f) = &filter
            && !stem.to_lowercase().contains(f)
        {
            continue;
        }
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| rgx_kin::model::parse_robot_def(&t).map_err(|e| e.to_string()))
        {
            Ok(m) => models.push(json!({
                "model": stem,
                "name": m.name,
                "joints": m.joint_count(),
                "rods": m.rods.len(),
                "parallel_link": m.has_parallel_link(),
            })),
            Err(e) => models.push(json!({"model": stem, "error": e})),
        }
    }
    Ok(json!({"count": models.len(), "library": dir.display().to_string(), "models": models}))
}

fn tool_fk(args: &Value) -> Result<Value, String> {
    let model_spec = arg_str(args, "model")?;
    let joints: Vec<f64> = args
        .get("joints")
        .and_then(|v| v.as_array())
        .ok_or("missing 'joints' (array of 6 numbers)")?
        .iter()
        .map(|v| v.as_f64().ok_or("joint value must be a number"))
        .collect::<Result<_, _>>()?;
    let model = crate::kin_resolve_model(&model_spec)?;
    let chain = rgx_kin::fk::forward(&model, &joints).map_err(|e| e.to_string())?;
    let tcp = chain.tcp_pose();
    Ok(json!({
        "model": model.name,
        "joints": joints,
        "tcp": {"x": tcp.x, "y": tcp.y, "z": tcp.z, "w": tcp.w, "p": tcp.p, "r": tcp.r},
        "unmodeled": chain.unmodeled,
        "calibrated": false,
        "calibration_note": CALIBRATION_NOTE,
    }))
}

fn tool_ik(args: &Value) -> Result<Value, String> {
    let model_spec = arg_str(args, "model")?;
    let pose = args.get("pose").ok_or("missing 'pose' ({x,y,z,w,p,r})")?;
    let get = |k: &str| pose.get(k).and_then(|v| v.as_f64());
    let (Some(x), Some(y), Some(z)) = (get("x"), get("y"), get("z")) else {
        return Err("pose needs at least x/y/z".into());
    };
    let target = rgx_kin::pose::Pose::new(
        x,
        y,
        z,
        get("w").unwrap_or(0.0),
        get("p").unwrap_or(0.0),
        get("r").unwrap_or(0.0),
    );
    let model = crate::kin_resolve_model(&model_spec)?;
    let mut opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = args.get("max_seeds").and_then(|v| v.as_u64()) {
        opts.max_seeds = n.max(1) as usize;
    }
    // 按构型选解（可选）：与 CLI 的 `rgx kin ik --config` 同一套口径。
    if let Some(cfg_spec) = args.get("config").and_then(|v| v.as_str()) {
        let requested = rgx_kin::config::RobotConfig::parse(cfg_spec)
            .map_err(|e| format!("bad config '{cfg_spec}': {e}"))?;
        let (conv, conv_src) = match args.get("convention").and_then(|v| v.as_str()) {
            Some(p) => {
                let text =
                    std::fs::read_to_string(p).map_err(|e| format!("cannot read {p}: {e}"))?;
                let c = rgx_kin::config::ConfigConvention::from_json(&text)
                    .map_err(|e| format!("bad convention {p}: {e}"))?;
                (c, p.to_string())
            }
            None => (
                rgx_kin::config::ConfigConvention::synthetic_default(),
                "synthetic_default".to_string(),
            ),
        };
        let sols =
            rgx_kin::ik::solve(&model, &target, &opts).map_err(|e| format!("IK failed: {e}"))?;
        let sel = rgx_kin::config::select_by_branch(&sols, &requested, &conv);
        return Ok(json!({
            "model": model.name,
            "requested_config": requested.to_string_canonical(),
            "found": sel.found(),
            "selected_joints": sel.selected().map(|s| s.joints),
            "selected_config": sel.selected().map(|s| conv.derive(&s.joints).to_string_canonical()),
            "in_branch": sel.in_branch.iter().map(|s| json!({
                "joints": s.joints,
                "config": conv.derive(&s.joints).to_string_canonical(),
                "pos_err_mm": s.pos_err_mm, "ori_err_deg": s.ori_err_deg,
            })).collect::<Vec<_>>(),
            "other_branches": sel.other_branches.iter().map(|(s, c)| json!({
                "joints": s.joints, "config": c.to_string_canonical(), "pos_err_mm": s.pos_err_mm,
            })).collect::<Vec<_>>(),
            "solutions_total": sols.len(),
            "convention_source": conv_src,
            "convention_synthetic": conv.synthetic,
            "convention_source_kind": conv.source.as_str(),
            "calibrated": false,
            "calibration_note": CALIBRATION_NOTE,
            "config_mapping": "branch only (F/N U/D T/B); turn labels are not compared",
        }));
    }
    if let Some(seed) = args.get("seed") {
        let v: Vec<f64> = seed
            .as_array()
            .ok_or("seed must be an array of 6 numbers")?
            .iter()
            .map(|x| x.as_f64().ok_or("seed value must be a number"))
            .collect::<Result<_, _>>()?;
        if v.len() != 6 {
            return Err(format!("seed needs 6 values, got {}", v.len()));
        }
        let seed = [v[0], v[1], v[2], v[3], v[4], v[5]];
        return match rgx_kin::ik::solve_from(&model, &target, &seed, &opts) {
            Ok(Some(sol)) => Ok(json!({
                "model": model.name,
                "solutions": [{"joints": sol.joints, "pos_err_mm": sol.pos_err_mm,
                               "ori_err_deg": sol.ori_err_deg, "iterations": sol.iterations}],
                "calibrated": false,
                "calibration_note": CALIBRATION_NOTE,
            })),
            Ok(None) => Ok(json!({
                "model": model.name,
                "solutions": [],
                "converged": false,
                "note": "the given seed did not converge",
            })),
            Err(e) => Err(e.to_string()),
        };
    }
    match rgx_kin::ik::solve(&model, &target, &opts) {
        Ok(sols) => Ok(json!({
            "model": model.name,
            "count": sols.len(),
            "solutions": sols.iter().map(|s| json!({
                "joints": s.joints, "pos_err_mm": s.pos_err_mm,
                "ori_err_deg": s.ori_err_deg, "iterations": s.iterations,
            })).collect::<Vec<_>>(),
            "calibrated": false,
            "calibration_note": CALIBRATION_NOTE,
            "config_mapping": "not implemented (needs ROBOGUIDE calibration)",
        })),
        Err(e) => Ok(json!({
            "model": model.name,
            "count": 0,
            "error": e.to_string(),
            "converged": false,
        })),
    }
}

fn tool_parse_ls(args: &Value) -> Result<Value, String> {
    let path = arg_str(args, "path")?;
    let raw = std::fs::read(&path).map_err(|e| format!("read {path}: {e}"))?;
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw).map_err(|e| format!("INVALID {path}: {e}"))?;

    let mut motions = Vec::new();
    let mut other = 0usize;
    let mut comments = 0usize;
    for st in &ls.statements {
        match &st.kind {
            rgx_fmt::ls::StatementKind::Motion(m) => motions.push(json!({
                "raw": st.raw.trim(),
                "motion": format!("{:?}", m.motion),
                "refs": m.pos_refs.iter().map(|r| json!({"reg": r.reg, "index": r.index})).collect::<Vec<_>>(),
                "speed": format!("{:?}", m.speed),
                "termination": format!("{:?}", m.termination),
                "options": m.options.iter().map(|o| json!(format!("{o:?}"))).collect::<Vec<_>>(),
                "tail": m.rest.trim(),
            })),
            rgx_fmt::ls::StatementKind::Comment(_) => comments += 1,
            rgx_fmt::ls::StatementKind::Other => other += 1,
        }
    }
    let lost = ls.pos_blocks_seen.saturating_sub(ls.positions.len());
    Ok(json!({
        "program": ls.program_name,
        "statements": ls.statements.len(),
        "motions": motions.len(),
        "comments": comments,
        "other_statements": other,
        "positions": ls.positions.len(),
        "pos_blocks_seen": ls.pos_blocks_seen,
        "positions_lost": lost,
        "motion_detail": motions,
    }))
}

/// 一次程序采样的结果（避免把 7 元组当返回类型）。
struct SampleRun {
    moves: usize,
    rows: Vec<Value>,
    duration_s: f64,
    bbox_min: [f64; 3],
    bbox_max: [f64; 3],
    notes: Vec<String>,
    /// 取值在控制器（PR/偏移）而被跳过的运动语句（见 `crate::Unresolved`）。
    unresolved: Vec<crate::Unresolved>,
    points: Vec<[f64; 3]>,
}

/// 采样整段程序。
fn sample_program(args: &Value, need_collision: bool) -> Result<SampleRun, String> {
    let path = arg_str(args, "path")?;
    let dt_ms = arg_f64(args, "dt_ms", 50.0)?;
    if !dt_ms.is_finite() || dt_ms <= 0.0 {
        return Err("dt_ms must be a positive number".into());
    }
    let assume = match args.get("assume_seconds") {
        Some(Value::Null) | None => None,
        Some(v) => Some(v.as_f64().ok_or("assume_seconds must be a number")?),
    };
    // 模型先解析：跨形态转换（J 到 XYZWPR / L 到关节表示）要用它做 FK/IK。
    let model = match args.get("model").and_then(|v| v.as_str()) {
        Some(m) => Some(crate::kin_resolve_model(m)?),
        None => None,
    };
    let (moves, notes, unresolved) =
        crate::load_moves(std::path::Path::new(&path), assume, model.as_ref())?;
    let cnt = match args.get("cnt").and_then(|v| v.as_str()).unwrap_or("reject") {
        "stop" => rgx_kin::traj::CntPolicy::StopAtTarget,
        "reject" => rgx_kin::traj::CntPolicy::Reject,
        other => return Err(format!("cnt must be 'reject' or 'stop', got '{other}'")),
    };

    let mut rows = Vec::new();
    let mut duration = 0.0;
    let mut bbox_min = [f64::INFINITY; 3];
    let mut bbox_max = [f64::NEG_INFINITY; 3];
    let mut points = Vec::new();
    for (idx, mv) in moves.iter().enumerate() {
        let samples = mv
            .sample_with(model.as_ref(), dt_ms / 1000.0, cnt)
            .map_err(|e| format!("move {idx}: {e}"))?;
        duration += mv.duration_s().unwrap_or(0.0);
        for (k, s) in samples.iter().enumerate() {
            if let Some(p) = s.tcp {
                let v = [p.x, p.y, p.z];
                for a in 0..3 {
                    bbox_min[a] = bbox_min[a].min(v[a]);
                    bbox_max[a] = bbox_max[a].max(v[a]);
                }
                if need_collision {
                    points.push(v);
                }
                rows.push(json!({
                    "move": idx, "i": k, "t_s": s.t_s, "s": s.s,
                    "tcp": {"x": p.x, "y": p.y, "z": p.z, "w": p.w, "p": p.p, "r": p.r},
                    "joints": s.joints, "blend_ignored": s.blend_ignored,
                }));
            }
        }
    }
    Ok(SampleRun {
        moves: moves.len(),
        rows,
        duration_s: duration,
        bbox_min,
        bbox_max,
        notes,
        unresolved,
        points,
    })
}

fn tool_sample_program(args: &Value) -> Result<Value, String> {
    let run = sample_program(args, false)?;
    Ok(json!({
        "moves": run.moves,
        "samples": run.rows.len(),
        "duration_s": run.duration_s,
        "tcp_bbox": {"min": run.bbox_min, "max": run.bbox_max},
        "first_sample": run.rows.first(),
        "last_sample": run.rows.last(),
        "notes": run.notes,
        "unresolved": run.unresolved.iter().map(|u| json!({
            "line": u.line_no, "raw": u.raw, "reason": u.reason,
        })).collect::<Vec<_>>(),
        "fk_calibrated": false,
        "fk_calibration_note": CALIBRATION_NOTE,
    }))
}

fn tool_check_collision(args: &Value) -> Result<Value, String> {
    let obstacle_path = arg_str(args, "obstacle")?;
    let radius = arg_f64(args, "tcp_radius_mm", 20.0)?;
    let gap = arg_f64(args, "gap_mm", 0.0)?;
    let (obs, obs_bvh) = crate::load_obstacle(std::path::Path::new(&obstacle_path))?;
    let (mk, mk_bvh) = crate::tcp_marker(radius)?;
    let run = sample_program(args, true)?;

    let mut violations = Vec::new();
    for (row, p) in run.rows.iter().zip(run.points.iter()) {
        let marker = rgx_geom::PlacedMesh::new(
            &mk,
            &mk_bvh,
            rgx_geom::Transform::from_translation(*p).map_err(|e| e.to_string())?,
        );
        let boxed = rgx_geom::PlacedMesh::new(&obs, &obs_bvh, rgx_geom::Transform::identity());
        match rgx_geom::interference(&marker, &boxed, gap).map_err(|e| e.to_string())? {
            rgx_geom::Interference::Surface(pairs) if !pairs.is_empty() => {
                violations.push(row.clone())
            }
            rgx_geom::Interference::Containment { .. } => violations.push(row.clone()),
            _ => {}
        }
    }
    Ok(json!({
        "moves": run.moves,
        "samples": run.rows.len(),
        "duration_s": run.duration_s,
        "tcp_bbox": {"min": run.bbox_min, "max": run.bbox_max},
        "collision": {
            "tcp_radius_mm": radius,
            "gap_mm": gap,
            "check": "tcp marker vs obstacle mesh (tri-tri narrow phase)",
            "violations": violations.len(),
            "first_violations": violations.iter().take(5).collect::<Vec<_>>(),
        },
        "notes": run.notes,
        "verdict": if violations.is_empty() { "CLEAR" } else { "COLLIDING" },
    }))
}

fn tool_diff_golden(args: &Value) -> Result<Value, String> {
    let a = arg_str(args, "a")?;
    let b = arg_str(args, "b")?;
    let mut tol = rgx_drive::golden::DiffTolerances::default();
    tol.joint_deg = arg_f64(args, "joint_tol_deg", tol.joint_deg)?;
    tol.cycle_pct = arg_f64(args, "cycle_tol_pct", tol.cycle_pct)?;
    let ra = crate::load_report(std::path::Path::new(&a))?;
    let rb = crate::load_report(std::path::Path::new(&b))?;
    let rep = rgx_drive::golden::diff_aligned(&ra, &rb, tol);
    // 可选 TCP 级对比（--model 等价物）：关节序列过同一 FK 比位置/姿态。
    let tcp = match args.get("model").and_then(|v| v.as_str()) {
        Some(spec) => match crate::kin_resolve_model(spec) {
            Ok(model) => {
                let ja: Vec<[f64; 6]> = ra.samples.iter().map(|s| s.j_deg).collect();
                let jb: Vec<[f64; 6]> = rb.samples.iter().map(|s| s.j_deg).collect();
                match rgx_kin::fk::tcp_deviation(&model, &ja, &jb) {
                    Ok(d) => Some(json!({
                        "model": model.name,
                        "samples": d.samples,
                        "max_pos_mm": d.max_pos_mm,
                        "median_pos_mm": d.median_pos_mm,
                        "max_ori_deg": d.max_ori_deg,
                        "worst_index": d.worst_index,
                        "calibrated": false,
                        "calibration_note": CALIBRATION_NOTE,
                    })),
                    Err(e) => Some(json!({"error": e.to_string()})),
                }
            }
            Err(e) => Some(json!({"error": e})),
        },
        None => None,
    };
    Ok(json!({
        "a": ra.program,
        "b": rb.program,
        "samples_compared": rep.samples_compared,
        "max_joint_dev_deg": rep.max_joint_dev_deg,
        "cycle_delta_pct": rep.cycle_delta_pct,
        "max_segment_delta_pct": rep.max_segment_delta_pct,
        "violations": rep.violations,
        "clean": rep.is_clean(),
        "tcp": tcp,
    }))
}

/// stdio 主循环：逐行读请求、逐行回响应。
pub fn serve() -> i32 {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("stdin read error: {e}");
                return 1;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle(&line)
            && (writeln!(out, "{resp}").is_err() || out.flush().is_err())
        {
            return 1;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 夹具在仓库根 `tests/fixtures/`（crate 的 CWD 是 crates/rgx-cli）。
    fn fixture(name: &str) -> String {
        format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    fn call(id: u64, method: &str, params: Value) -> Value {
        let req = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let resp = handle(&req.to_string()).expect("must respond");
        serde_json::from_str(&resp).expect("response must be JSON")
    }

    #[test]
    fn initialize_and_tools_list_are_well_formed() {
        let init = call(1, "initialize", json!({}));
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(init["result"]["serverInfo"]["name"], "rgx");

        let list = call(2, "tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().expect("tools array");
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"parse_ls"), "{names:?}");
        assert!(names.contains(&"check_collision"), "{names:?}");
        assert!(names.contains(&"diff_golden"), "{names:?}");
        assert!(names.contains(&"ik"), "{names:?}");
        // B3：三件套必须在同一份 tools/list 里（打包指纹也靠这三名字）。
        assert!(names.contains(&"check_program"), "{names:?}");
        assert!(names.contains(&"emit_ls"), "{names:?}");
        assert!(names.contains(&"validate_chunk"), "{names:?}");
        assert_eq!(tools.len(), 10, "工具面应为 10 个：{names:?}");
        // instructions 三句：单位 / 离线边界 / 三端同源。
        let init = call(9, "initialize", json!({}));
        let ins = init["result"]["instructions"].as_str().unwrap_or("");
        assert!(ins.contains("mm") && ins.contains("deg"), "{ins}");
        assert!(ins.contains("roboguide-mcp"), "{ins}");
        assert!(ins.contains("三端同源"), "{ins}");
        for t in tools {
            assert!(t["inputSchema"]["type"] == "object", "{t}");
        }
    }

    #[test]
    fn notifications_get_no_response_and_unknown_methods_error() {
        let note = handle("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}");
        assert!(note.is_none());
        let bad = call(3, "no/such/method", json!({}));
        assert_eq!(bad["error"]["code"], -32601);
    }

    #[test]
    fn parse_ls_reports_motions_and_positions() {
        let resp = call(
            4,
            "tools/call",
            json!({"name": "parse_ls", "arguments": {"path": fixture("program_synth.ls")}}),
        );
        assert_eq!(resp["result"]["isError"], false, "{resp}");
        let text = resp["result"]["content"][0]["text"].as_str().expect("text");
        let v: Value = serde_json::from_str(text).expect("payload json");
        assert_eq!(v["program"], "RGX_SYNTH");
        assert!(v["motions"].as_u64().unwrap_or(0) >= 3);
        assert!(v["positions"].as_u64().unwrap_or(0) >= 4);
        assert_eq!(v["positions_lost"], 0);
    }

    #[test]
    fn diff_golden_self_diff_is_clean() {
        let path = fixture("golden_synth.json");
        let resp = call(
            5,
            "tools/call",
            json!({"name": "diff_golden", "arguments": {"a": path, "b": path}}),
        );
        let text = resp["result"]["content"][0]["text"].as_str().expect("text");
        let v: Value = serde_json::from_str(text).expect("payload json");
        assert_eq!(v["clean"], true, "{v}");
        assert_eq!(v["violations"].as_array().map(|a| a.len()), Some(0));
    }

    #[test]
    fn tool_errors_surface_as_iserror_with_reason() {
        let resp = call(
            6,
            "tools/call",
            json!({"name": "parse_ls", "arguments": {"path": "no/such.ls"}}),
        );
        assert_eq!(resp["result"]["isError"], true);
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(text.contains("read no/such.ls"), "{text}");
    }

    #[test]
    fn ik_can_select_by_config_branch_and_marks_the_convention() {
        let resp = call(
            7,
            "tools/call",
            json!({"name": "ik", "arguments": {
                "model": fixture("synth6-3d.def"),
                "pose": {"x": 465.0, "y": 0.0, "z": 365.0, "w": 180.0, "p": -90.0, "r": 0.0},
                "config": "F D B, 0, 0, 0",
            }}),
        );
        assert_eq!(resp["result"]["isError"], false, "{resp}");
        let text = resp["result"]["content"][0]["text"].as_str().expect("text");
        let v: Value = serde_json::from_str(text).expect("payload json");
        assert_eq!(v["found"], true, "{v}");
        assert!(v["selected_joints"].is_array(), "{v}");
        assert_eq!(v["convention_synthetic"], true, "{v}");
        assert_eq!(v["calibrated"], false, "{v}");
        assert!(
            v["selected_config"]
                .as_str()
                .unwrap_or("")
                .starts_with("F D B"),
            "{v}"
        );

        // 非法构型串 ⇒ isError + 原因，不静默
        let bad = call(
            8,
            "tools/call",
            json!({"name": "ik", "arguments": {
                "model": fixture("synth6-3d.def"),
                "pose": {"x": 465.0, "y": 0.0, "z": 365.0},
                "config": "X U T, 0, 0, 0",
            }}),
        );
        assert_eq!(bad["result"]["isError"], true, "{bad}");
        let text = bad["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(text.contains("bad config"), "{text}");
    }
}
