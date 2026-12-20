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

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::SystemTime;

use rgx_kin::fk::PreparedModel;
use rgx_kin::model::RobotModel;
use serde_json::{Value, json};

/// 服务名与协议版本（MCP 客户端在 initialize 阶段协商）。
const SERVER_NAME: &str = "rgx";
const PROTOCOL_VERSION: &str = "2024-11-05";

/// 运动学对拍的当前顶部（与 `rgx check` 共用一句，**不许谎报 `true`**）。
const CALIBRATION_NOTE: &str = crate::check::CALIBRATION_NOTE;

/// 常驻进程内模型缓存的有界容量（最近最少使用淘汰）。
const MODEL_CACHE_CAPACITY: usize = 8;

/// MCP 入口的数值防御上限（只限制非法/爆炸输入，不改合法调用的契约）。
pub(crate) const MAX_MCP_SEEDS: usize = 256;
pub(crate) const MIN_MCP_DT_MS: f64 = 0.5;
pub(crate) const MAX_MCP_SAMPLES: usize = 100_000;
/// stdio 单行请求上限：超过即安全丢弃该行残余并回 -32600，绝不无限读整行。
pub(crate) const MAX_MCP_LINE_BYTES: usize = 16 * 1024 * 1024;

/// 缓存条目：模型 + 预编译链（`PreparedModel` 借用 `Box<RobotModel>` 的稳定堆地址）。
///
/// 字段声明顺序即析构顺序：`prepared` 先于 `model` 析构，保证借用引用不悬空。
pub(crate) struct ModelEntry {
    prepared: PreparedModel<'static>,
    model: Box<RobotModel>,
    path: PathBuf,
    mtime: SystemTime,
    len: u64,
}

impl ModelEntry {
    pub(crate) fn model(&self) -> &RobotModel {
        &self.model
    }

    pub(crate) fn prepared(&self) -> &PreparedModel<'static> {
        &self.prepared
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    mtime: SystemTime,
    len: u64,
}

/// 同一 `(path, mtime, len)` key 的并发 cold miss 去重：leader 构建，其余等待者
/// 复用 leader 的结果（成功或失败），避免对同一 key 重复解析/构建。
struct Flight {
    state: Mutex<Option<Result<Arc<ModelEntry>, String>>>,
    cv: Condvar,
}

impl Flight {
    fn new() -> Self {
        Self {
            state: Mutex::new(None),
            cv: Condvar::new(),
        }
    }

    fn wait(&self) -> Result<Arc<ModelEntry>, String> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.is_none() {
            state = self.cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.clone().expect("result set before notification")
    }

    fn complete(&self, result: Result<Arc<ModelEntry>, String>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *state = Some(result);
        self.cv.notify_all();
    }
}

/// leader 构建期间的 RAII 守卫：正常路径在返回前显式标记 `completed=true`；
/// 若 leader 在构建中 panic/unwind，`Drop` 会清掉同一 `Arc` 指针的 `in_flight` 槽
/// 并用错误唤醒所有等待者，避免同 key 的等待者与后续调用永久死锁。
struct FlightGuard<'a> {
    cache: &'a Mutex<ModelCache>,
    key: CacheKey,
    flight: Arc<Flight>,
    completed: bool,
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        {
            let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache
                .in_flight
                .get(&self.key)
                .is_some_and(|current| Arc::ptr_eq(current, &self.flight))
            {
                cache.in_flight.remove(&self.key);
            }
        }
        self.flight
            .complete(Err("model cache leader panicked".into()));
    }
}

#[derive(Default)]
struct ModelCache {
    /// 从最久未用到最近使用。
    entries: Vec<Arc<ModelEntry>>,
    in_flight: HashMap<CacheKey, Arc<Flight>>,
    hits: u64,
    misses: u64,
    builds: u64,
}

static MODEL_CACHE: OnceLock<Mutex<ModelCache>> = OnceLock::new();

fn cache_mutex() -> &'static Mutex<ModelCache> {
    MODEL_CACHE.get_or_init(|| Mutex::new(ModelCache::default()))
}

fn lock_cache() -> std::sync::MutexGuard<'static, ModelCache> {
    cache_mutex().lock().unwrap_or_else(|e| e.into_inner())
}

/// 把 `<label|def-path>` 解析为实际磁盘路径（与 `kin_resolve_model` 同口径）。
fn resolve_model_path(spec: &str) -> PathBuf {
    if spec.ends_with(".def") || Path::new(spec).is_file() {
        PathBuf::from(spec)
    } else {
        rgx_kin::model::robot_library_dir().join(format!("{spec}-3d.def"))
    }
}

/// 进程内有界 LRU 缓存：键 `(path, mtime, len)`，命中复用 `RobotModel` + `PreparedModel`；
/// 文件改动（mtime 或长度变化）自动失效并在下一次调用时重建；
/// 同一 key 的并发 cold miss 由 singleflight 去重（只构建一次，失败不落缓存）。
pub(crate) fn cached_model(spec: &str) -> Result<Arc<ModelEntry>, String> {
    cached_model_in(cache_mutex(), spec, crate::kin_resolve_model)
}

fn cached_model_in<F>(
    cache_mutex: &Mutex<ModelCache>,
    spec: &str,
    build: F,
) -> Result<Arc<ModelEntry>, String>
where
    F: FnOnce(&str) -> Result<RobotModel, String>,
{
    let path = resolve_model_path(spec);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => {
            // 保持旧解析入口的错误文案（缺文件/缺库等）。
            return match build(spec) {
                Ok(_) => Err(format!("cannot stat {}: {e}", path.display())),
                Err(msg) => Err(msg),
            };
        }
    };
    let mtime = meta
        .modified()
        .map_err(|e| format!("cannot read mtime {}: {e}", path.display()))?;
    let len = meta.len();
    let key_path = std::fs::canonicalize(&path).unwrap_or(path);
    let key = CacheKey {
        path: key_path.clone(),
        mtime,
        len,
    };

    let flight = {
        let mut cache = cache_mutex.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = cache
            .entries
            .iter()
            .position(|e| e.path == key_path && e.mtime == mtime && e.len == len)
        {
            let entry = cache.entries.remove(pos);
            cache.entries.push(entry.clone());
            cache.hits += 1;
            return Ok(entry);
        }
        cache.misses += 1;
        if let Some(existing) = cache.in_flight.get(&key) {
            // 等待者：leader 完成后直接复用同一结果，不重复构建（必须先释放 cache 锁再等）。
            let existing = existing.clone();
            drop(cache);
            return existing.wait();
        }
        let flight = Arc::new(Flight::new());
        cache.in_flight.insert(key.clone(), flight.clone());
        flight
    };
    let mut guard = FlightGuard {
        cache: cache_mutex,
        key: key.clone(),
        flight: flight.clone(),
        completed: false,
    };

    let built = (|| -> Result<Arc<ModelEntry>, String> {
        let model = build(spec)?;
        let model = Box::new(model);
        let prepared = {
            let borrowed: &RobotModel = &model;
            let prepared = PreparedModel::new(borrowed);
            // SAFETY: `model` lives in a `Box`, so its heap address never changes while
            // `ModelEntry` is alive (even if the entry itself moves). `prepared` is declared
            // before `model` so it is dropped first; it never outlives the borrowed model.
            unsafe { std::mem::transmute::<PreparedModel<'_>, PreparedModel<'static>>(prepared) }
        };
        Ok(Arc::new(ModelEntry {
            prepared,
            model,
            path: key_path,
            mtime,
            len,
        }))
    })();

    let result = {
        let mut cache = cache_mutex.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(entry) = &built {
            cache.builds += 1;
            // 失效重建时同路径旧槽一并清掉（同一文件不留旧 mtime/len 的僵尸条目）。
            cache.entries.retain(|e| e.path != entry.path);
            cache.entries.push(entry.clone());
            while cache.entries.len() > MODEL_CACHE_CAPACITY {
                cache.entries.remove(0);
            }
        }
        // 成功或失败都清掉 in_flight（失败不落缓存，后续调用可重试）。
        cache.in_flight.remove(&key);
        built
    };
    guard.completed = true;
    flight.complete(result.clone());
    result
}

/// 测试/诊断用缓存统计（由 `RGX_MCP_CACHE_STATS` 路径触发，不影响正常协议输出）。
fn emit_cache_stats_if_requested() {
    let Some(path) = std::env::var_os("RGX_MCP_CACHE_STATS") else {
        return;
    };
    let cache = lock_cache();
    let (constructions, probe_fk) = rgx_kin::fk::prepared_model_test_counters();
    let stats = json!({
        "cache_hits": cache.hits,
        "cache_misses": cache.misses,
        "cache_builds": cache.builds,
        "cache_entries": cache.entries.len(),
        "prepared_model_constructions": constructions,
        "prepared_model_probe_fk_calls": probe_fk,
    });
    let _ = std::fs::write(Path::new(&path), stats.to_string());
}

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
                "max_seeds": {"type": "integer", "minimum": 1, "maximum": 256, "default": 8},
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
                "dt_ms": {"type": "number", "default": 50, "minimum": 0.5},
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
                "dt_ms": {"type": "number", "default": 50, "minimum": 0.5},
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
        crate::validate_chunk::mcp_tool_spec(),
        compat_ls_tool_spec(),
        diff_rg_tool_spec(),
        studio_apply_ops_tool_spec()
    ])
}

/// MCP 工具 `studio_apply_ops` 的 schema。
fn studio_apply_ops_tool_spec() -> Value {
    json!({
        "name": "studio_apply_ops",
        "description": "受控 StudioOp 事务补丁：在合成工作台（默认内置 SYNTH 6AX，或输入 project_json）上原子 apply_ops，\n            \
            返回更新后的 StudioProjectV1 project_json、逐点 LiveIkReport / 碰撞汇总、可选 .ls 文本与导出 diff。\n            \
            任何校验 / IK / 碰撞 FAIL 返回 isError=true 且明确原因；默认纯内存返回，不写磁盘、不联网。",
        "inputSchema": {"type": "object", "properties": {
            "project_json": {"type": "string", "description": "可选：输入 StudioProjectV1 JSON 文本（缺省用内置合成模型 SYNTH 6AX）"},
            "ops": {"type": "array", "items": {"type": "object"}, "minItems": 1, "maxItems": 64,
                    "description": "StudioOp[]（AddBoxObstacle/AddCylinderObstacle/ClearObstacles/MoveTcp/ToolDown/TeachCurrentTcp/GenRectPath/RenamePoint/DeletePoint/GenCirclePath/LoadPickPlaceDemo）"},
            "emit_ls": {"type": "boolean", "default": false, "description": "可选：true 时额外生成合法 .ls 文本与导出 diff；不写磁盘"}
        }, "required": ["ops"]}
    })
}

/// MCP 工具 `compat_ls` 的 schema。
fn compat_ls_tool_spec() -> Value {
    json!({
        "name": "compat_ls",
        "description": "判一份**现成的** .ls 能不能被 ROBOGUIDE 的 ASCII 装载器接受（等价 `rgx compat ls --json`）：\
            loadable + 结构化错因码 codes[] + 命中规则。只判「装载器接受」，不等于「程序能跑」\
            （ASCII 装载器注册的程序 RUN 即 ABORTED）；离线只读，不碰控制器。",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string", "description": ".ls 文件路径（与 text 二选一）"},
            "text": {"type": "string", "description": "内联 .ls 文本（与 path 二选一；按原样字节判，不做行尾转换）"},
            "name": {"type": "string", "description": "可选：期望程序名（等价 CLI 的 --name）；不给就用文件名 stem"}
        }}
    })
}

/// MCP 工具 `diff_rg` 的 schema。
fn diff_rg_tool_spec() -> Value {
    json!({
        "name": "diff_rg",
        "description": "与 ROBOGUIDE 现场报告逐字段对拍（等价 `rgx diff-rg --json`）：fields[] 五态 + gaps + verdict + fully_compared。\
            ⚠ MCP 没有退出码：看 overall_verdict / success / exit_code —— 只有 exit_code==0 才算通过；\
            exit_code=3 表示 C1 未闭合（待对拍 / 粗粒度吻合 / 未比对缺口），**绝不能当成功**；\
            输入错（读不到、JSON 不合法、体检与报告不是同一份程序）直接 isError=true，不产生半份结论。\
            离线只读，不碰控制器。",
        "inputSchema": {"type": "object", "properties": {
            "report": {"type": "string", "description": "RG 现场报告 JSON 路径（与 report_json 二选一）"},
            "report_json": {"description": "内联 RG 报告（JSON 对象或 JSON 字符串）"},
            "ls": {"type": "string", "description": "可选：.ls 路径；不给就按报告里的 file 在报告同级目录找"},
            "check": {"type": "string", "description": "可选：`rgx check --json` 的输出路径（与 check_json 二选一）"},
            "check_json": {"description": "可选：内联体检 JSON（`rgx check --json` 的输出）"}
        }}
    })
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
        "compat_ls" => tool_compat_ls(args),
        "diff_rg" => tool_diff_rg(args),
        "studio_apply_ops" => tool_studio_apply_ops(args),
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

pub(crate) fn require_finite(key: &str, value: f64) -> Result<f64, String> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(format!("'{key}' must be a finite number"))
    }
}

/// 严格读取有限浮点参数：缺省/null 用默认值；非数字或非有限一律报错。
pub(crate) fn finite_f64_arg(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    require_finite(key, arg_f64(args, key, default)?)
}

/// 正有限浮点参数（用于半径等必须 > 0 的字段）。
pub(crate) fn positive_f64_arg(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    let v = finite_f64_arg(args, key, default)?;
    if v <= 0.0 {
        return Err(format!("'{key}' must be > 0"));
    }
    Ok(v)
}

/// 非负有限浮点参数（用于 gap 等必须 >= 0 的字段）。
pub(crate) fn non_negative_f64_arg(args: &Value, key: &str, default: f64) -> Result<f64, String> {
    let v = finite_f64_arg(args, key, default)?;
    if v < 0.0 {
        return Err(format!("'{key}' must be >= 0"));
    }
    Ok(v)
}

/// 可选正有限浮点参数（null/缺省 = None；给了就必须是正有限数）。
pub(crate) fn optional_positive_f64_arg(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => {
            let v = positive_f64_arg(args, key, 0.0)?;
            Ok(Some(v))
        }
    }
}

fn parse_max_seeds(args: &Value) -> Result<Option<usize>, String> {
    match args.get("max_seeds") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let n = v.as_u64().ok_or("max_seeds must be a positive integer")?;
            let n = usize::try_from(n).map_err(|_| "max_seeds is out of range")?;
            if n == 0 || n > MAX_MCP_SEEDS {
                return Err(format!(
                    "max_seeds must be between 1 and {MAX_MCP_SEEDS}, got {n}"
                ));
            }
            Ok(Some(n))
        }
    }
}

/// 采样参数边界校验：dt_ms 不能过小（防 OOM），assume_seconds 必须正且有限。
pub(crate) fn sample_params(args: &Value) -> Result<(f64, Option<f64>), String> {
    let dt_ms = require_finite("dt_ms", arg_f64(args, "dt_ms", 50.0)?)?;
    if dt_ms <= 0.0 {
        return Err("dt_ms must be a positive number".into());
    }
    if dt_ms < MIN_MCP_DT_MS {
        return Err(format!("dt_ms must be >= {MIN_MCP_DT_MS} ms, got {dt_ms}"));
    }
    let assume = match args.get("assume_seconds") {
        Some(Value::Null) | None => None,
        Some(v) => {
            let x = v.as_f64().ok_or("assume_seconds must be a number")?;
            if !x.is_finite() || x <= 0.0 {
                return Err("assume_seconds must be a positive finite number".into());
            }
            Some(x)
        }
    };
    Ok((dt_ms, assume))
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
    let arr = args
        .get("joints")
        .and_then(|v| v.as_array())
        .ok_or("missing 'joints' (array of 6 numbers)")?;
    if arr.len() != 6 {
        return Err(format!("joints needs 6 values, got {}", arr.len()));
    }
    let mut joints: Vec<f64> = Vec::with_capacity(6);
    for v in arr {
        let x = v.as_f64().ok_or("joint value must be a number")?;
        joints.push(require_finite("joints", x)?);
    }
    let entry = cached_model(&model_spec)?;
    let model = entry.model();
    let chain = rgx_kin::fk::forward(model, &joints).map_err(|e| e.to_string())?;
    let tcp = chain.tcp_pose();
    Ok(json!({
        "model": model.name,
        "joints": joints,
        "tcp": {"x": tcp.x, "y": tcp.y, "z": tcp.z, "w": tcp.w, "p": tcp.p, "r": tcp.r},
        "geometry": chain.geometry.iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect::<Vec<_>>(),
        "unmodeled": chain.unmodeled,
        "calibrated": false,
        "calibration_note": CALIBRATION_NOTE,
    }))
}

fn tool_ik(args: &Value) -> Result<Value, String> {
    let model_spec = arg_str(args, "model")?;
    let max_seeds = parse_max_seeds(args)?;
    let pose = args.get("pose").ok_or("missing 'pose' ({x,y,z,w,p,r})")?;
    let get = |k: &str| -> Result<Option<f64>, String> {
        match pose.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => {
                let x = v
                    .as_f64()
                    .ok_or_else(|| format!("pose '{k}' must be a number"))?;
                require_finite(&format!("pose.{k}"), x).map(Some)
            }
        }
    };
    let (Some(x), Some(y), Some(z)) = (get("x")?, get("y")?, get("z")?) else {
        return Err("pose needs at least x/y/z".into());
    };
    let target = rgx_kin::pose::Pose::new(
        x,
        y,
        z,
        get("w")?.unwrap_or(0.0),
        get("p")?.unwrap_or(0.0),
        get("r")?.unwrap_or(0.0),
    );
    let entry = cached_model(&model_spec)?;
    let model = entry.model();
    let prepared = entry.prepared();
    let mut opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = max_seeds {
        opts.max_seeds = n;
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
        let sols = rgx_kin::ik::solve_with_prepared(model, prepared, &target, &opts)
            .map_err(|e| format!("IK failed: {e}"))?;
        let sel = rgx_kin::config::select_by_branch_with_model(
            &sols,
            &requested,
            &conv,
            rgx_kin::config::TieBreak::Neutral,
            Some(model),
        );
        return Ok(json!({
            "model": model.name,
            "requested_config": requested.to_string_canonical(),
            "found": sel.found(),
            "selected_joints": sel.selected().map(|s| s.joints),
            "selected_config": sel.selected().map(|s| conv.derive_with_model(&s.joints, Some(model)).to_string_canonical()),
            "in_branch": sel.in_branch.iter().map(|s| json!({
                "joints": s.joints,
                "config": conv.derive_with_model(&s.joints, Some(model)).to_string_canonical(),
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
        let arr = seed
            .as_array()
            .ok_or("seed must be an array of 6 numbers")?;
        if arr.len() != 6 {
            return Err(format!("seed needs 6 values, got {}", arr.len()));
        }
        let mut v: Vec<f64> = Vec::with_capacity(6);
        for x in arr {
            let Some(x) = x.as_f64() else {
                return Err("seed value must be a number".into());
            };
            v.push(require_finite("seed", x)?);
        }
        let seed = [v[0], v[1], v[2], v[3], v[4], v[5]];
        return match rgx_kin::ik::solve_from_with_prepared(model, prepared, &target, &seed, &opts) {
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
    match rgx_kin::ik::solve_with_prepared(model, prepared, &target, &opts) {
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

/// 采样前的总样本数 pre-pass：任何采样/分配之前先算完全部运动段的样本量。
pub(crate) fn validate_sample_budget(
    moves: &[rgx_kin::traj::Move],
    dt_ms: f64,
) -> Result<(), String> {
    let dt_s = dt_ms / 1000.0;
    let mut total_samples = 0usize;
    for (idx, mv) in moves.iter().enumerate() {
        let move_duration = mv.duration_s().map_err(|e| format!("move {idx}: {e}"))?;
        if !move_duration.is_finite() || move_duration < 0.0 {
            return Err(format!("move {idx}: duration must be finite and >= 0"));
        }
        let steps_f = (move_duration / dt_s).ceil().max(1.0);
        if !steps_f.is_finite() || steps_f > MAX_MCP_SAMPLES as f64 {
            return Err(format!(
                "sample_program would produce too many samples (move {idx}, limit {MAX_MCP_SAMPLES}); increase dt_ms"
            ));
        }
        let count = steps_f as usize + 1;
        total_samples = total_samples.saturating_add(count);
        if total_samples > MAX_MCP_SAMPLES {
            return Err(format!(
                "sample_program would produce too many samples ({total_samples}, limit {MAX_MCP_SAMPLES}); increase dt_ms"
            ));
        }
    }
    Ok(())
}

/// 已校验并完成 pre-pass 的采样计划（尚未调用 `sample_with`，尚未建任何 BVH）。
struct SamplePlan {
    moves: Vec<rgx_kin::traj::Move>,
    notes: Vec<String>,
    unresolved: Vec<crate::Unresolved>,
    model_entry: Option<Arc<ModelEntry>>,
    dt_s: f64,
    cnt: rgx_kin::traj::CntPolicy,
}

fn prepare_sample(args: &Value) -> Result<SamplePlan, String> {
    let path = arg_str(args, "path")?;
    let (dt_ms, assume) = sample_params(args)?;
    // 模型先解析：跨形态转换（J 到 XYZWPR / L 到关节表示）要用它做 FK/IK。
    // 走进程内缓存（与 validate_chunk/check_program 同一份条目），不重复解析 def/重建预编译链。
    let model_entry = match args.get("model").and_then(|v| v.as_str()) {
        Some(m) => Some(cached_model(m)?),
        None => None,
    };
    let model = model_entry.as_ref().map(|e| e.model());
    let prepared = model_entry.as_ref().map(|e| e.prepared());
    let (moves, notes, unresolved) = crate::load_moves_full_with_prepared(
        Path::new(&path),
        assume,
        model,
        None,
        None,
        prepared,
    )?;
    let cnt = match args.get("cnt").and_then(|v| v.as_str()).unwrap_or("reject") {
        "stop" => rgx_kin::traj::CntPolicy::StopAtTarget,
        "reject" => rgx_kin::traj::CntPolicy::Reject,
        other => return Err(format!("cnt must be 'reject' or 'stop', got '{other}'")),
    };
    validate_sample_budget(&moves, dt_ms)?;
    Ok(SamplePlan {
        moves,
        notes,
        unresolved,
        model_entry,
        dt_s: dt_ms / 1000.0,
        cnt,
    })
}

fn finish_sample(plan: SamplePlan, need_collision: bool) -> Result<SampleRun, String> {
    let SamplePlan {
        moves,
        notes,
        unresolved,
        model_entry,
        dt_s,
        cnt,
    } = plan;
    let model = model_entry.as_ref().map(|e| e.model());
    let mut rows = Vec::new();
    let mut duration = 0.0;
    let mut bbox_min = [f64::INFINITY; 3];
    let mut bbox_max = [f64::NEG_INFINITY; 3];
    let mut points = Vec::new();
    for (idx, mv) in moves.iter().enumerate() {
        let move_duration = mv.duration_s().map_err(|e| format!("move {idx}: {e}"))?;
        let samples = mv
            .sample_with(model, dt_s, cnt)
            .map_err(|e| format!("move {idx}: {e}"))?;
        duration += move_duration;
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

/// 采样整段程序。
fn sample_program(args: &Value, need_collision: bool) -> Result<SampleRun, String> {
    let plan = prepare_sample(args)?;
    finish_sample(plan, need_collision)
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
    let radius = positive_f64_arg(args, "tcp_radius_mm", 20.0)?;
    let gap = non_negative_f64_arg(args, "gap_mm", 0.0)?;
    // 先把参数/程序/采样预算全部校验并做完 pre-pass，再碰障碍物网格建 BVH。
    let plan = prepare_sample(args)?;
    let (obs, obs_bvh) = crate::load_obstacle(Path::new(&obstacle_path))?;
    let (mk, mk_bvh) = crate::tcp_marker(radius)?;
    let run = finish_sample(plan, true)?;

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
    let joint_tol = require_finite(
        "joint_tol_deg",
        arg_f64(args, "joint_tol_deg", tol.joint_deg)?,
    )?;
    if joint_tol < 0.0 {
        return Err("joint_tol_deg must be >= 0".into());
    }
    let cycle_tol = require_finite(
        "cycle_tol_pct",
        arg_f64(args, "cycle_tol_pct", tol.cycle_pct)?,
    )?;
    if cycle_tol < 0.0 {
        return Err("cycle_tol_pct must be >= 0".into());
    }
    tol.joint_deg = joint_tol;
    tol.cycle_pct = cycle_tol;
    let ra = crate::load_report(std::path::Path::new(&a))?;
    let rb = crate::load_report(std::path::Path::new(&b))?;
    let rep = rgx_drive::golden::diff_aligned(&ra, &rb, tol);
    // 可选 TCP 级对比（--model 等价物）：关节序列过同一 FK 比位置/姿态。
    let tcp = match args.get("model").and_then(|v| v.as_str()) {
        Some(spec) => match cached_model(spec) {
            Ok(entry) => {
                let model = entry.model();
                let ja: Vec<[f64; 6]> = ra.samples.iter().map(|s| s.j_deg).collect();
                let jb: Vec<[f64; 6]> = rb.samples.iter().map(|s| s.j_deg).collect();
                match rgx_kin::fk::tcp_deviation(model, &ja, &jb) {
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

// ─────────────────────────────────────────────────────────────────────────────
// `compat_ls` / `diff_rg`（三端同源：与 `rgx compat ls --json` / `rgx diff-rg --json`
// 逐字段一致）
//
// 判定**一律复用现成实现**，这里不另写一套：
// - 装载器兼容性 = `rgx_fmt::emit::rg_compat_bytes_named`（唯一实现）；
// - 对拍 = `crate::diff_rg::{parse_report, facts_from_ls, facts_from_check_json, compare}`。
// 序列化也只留一份：`diff_rg` 的返回体 = `crate::diff_rg::to_json_value`（`rgx diff-rg --json`
// 的唯一序列化入口）的输出 + MCP 侧固定追加的几个键（见 `diff_rg_payload`）。
// ─────────────────────────────────────────────────────────────────────────────

/// 错因码 → `docs/rg-accept-rules.md` §1 的规则编号与人读标题（**只读字典，不参与判定**）。
fn rule_of_code(code: &str) -> (&'static str, &'static str) {
    match code {
        "bare_lf" | "lone_cr" | "double_cr" => {
            ("规则 1", "全文 CRLF（裸 LF / 孤立 CR / 双 CR 都不许）")
        }
        "prog_file_mismatch" => ("规则 2", "/PROG 名必须等于文件名（去扩展名）"),
        "attr_incomplete" => (
            "规则 3",
            "/ATTR 头字段必须齐（DEFAULT_GROUP 必须是 1,*,*,*,*）",
        ),
        "joint_multi_per_line" => ("规则 4", "关节位置块里每个 J 必须独占一行"),
        "joint_config" => ("规则 5", "关节位置块不许带 CONFIG"),
        "arc_c" => ("规则 6", "圆弧 C 指令一律被拒"),
        "cartesian_no_config" => ("规则 7", "笛卡尔位置块必须带 CONFIG"),
        "empty_position_block" => ("规则 8", "位置块里必须有坐标（空块被拒）"),
        "end_with_args" => ("规则 9", "END 不许带参数（只能写 `END ;`）"),
        "pos_section_comment" => ("规则 10", "/POS 段里不许出现 `!` 注释行"),
        "gp2_unsupported" => (
            "§4/§5（不在 §1 的 10 条里）",
            "GP2 外部轴块不是 ASCII 标准形（实测拒收，ASBN-038）",
        ),
        "ut_zero" => (
            "历史记录（待实测）",
            "`UT : 0` ⇒ ASBN-022（2026-12-08 那轮未复测，不算已实测规则）",
        ),
        _ => ("未建档", "错因码尚未映射到 docs/rg-accept-rules.md 的规则"),
    }
}

/// 一个输入文件的指纹 JSON（与 `rgx check --json` 的 `context.pr_table` / `frames` 同形状）。
///
/// `fnv64` 是 **FNV-1a 64 位指纹，不是加密哈希**：只用来区分「同一份 / 不同份」字节。
fn file_fingerprint_json(path: &str, data: &[u8]) -> Value {
    json!({
        "path": path,
        "bytes": data.len(),
        "fnv64": format!("{:016x}", crate::check::fnv1a64(data)),
    })
}

/// MCP 工具 `compat_ls`（等价 `rgx compat ls <program.ls> [--name <PROG>] --json`）。
fn tool_compat_ls(args: &Value) -> Result<Value, String> {
    let path_arg = args.get("path").and_then(|v| v.as_str());
    let text_arg = args.get("text").and_then(|v| v.as_str());
    let (input_kind, shown_path, bytes): (&'static str, String, Vec<u8>) =
        match (path_arg, text_arg) {
            (Some(_), Some(_)) => {
                return Err("'path' 与 'text' 只能给一个（磁盘文件 或 内联文本）".into());
            }
            (Some(p), None) => {
                let b = std::fs::read(p).map_err(|e| format!("cannot read {p}: {e}"))?;
                ("path", std::path::Path::new(p).display().to_string(), b)
            }
            (None, Some(t)) => ("text", String::new(), t.as_bytes().to_vec()),
            (None, None) => {
                return Err("需要 'path'（.ls 文件路径）或 'text'（内联 .ls 文本）之一".into());
            }
        };
    // 期望程序名：`name` 优先，否则文件名去扩展名（与 CLI 的 `--name` / file_stem 同口径）。
    let name_arg = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let program = name_arg.clone().or_else(|| {
        path_arg
            .and_then(|p| std::path::Path::new(p).file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
    });
    let program_source = if name_arg.is_some() {
        "name"
    } else if program.is_some() {
        "file_stem"
    } else {
        "none"
    };
    let compat = rgx_fmt::emit::rg_compat_bytes_named(&bytes, program.as_deref());

    // 命中规则：逐码点名（只读字典，判定仍只来自上面那个唯一实现）。
    let rules: Vec<Value> = compat
        .codes
        .iter()
        .map(|c| {
            let (rule, title) = rule_of_code(c);
            json!({"code": c, "rule": rule, "title": title})
        })
        .collect();
    let mut rule_numbers: Vec<String> = rules
        .iter()
        .filter_map(|r| r["rule"].as_str().map(|s| s.to_string()))
        .filter(|r| r.starts_with("规则 "))
        .collect();
    rule_numbers.sort();
    rule_numbers.dedup();

    let exit_code = if compat.loadable { 0 } else { 1 };
    Ok(json!({
        // ── 与 `rgx compat ls --json` 逐字段同名的部分（三端同源，逐字段对拍钉住）──
        "path": shown_path,
        "program": program.clone().unwrap_or_default(),
        "bytes": bytes.len(),
        "crlf_only": compat.crlf_only(),
        "loadable": compat.loadable,
        "codes": compat.codes,
        "reasons": compat.reasons,
        // ── MCP 侧补充 ──
        "input": input_kind,
        "rules": rules,
        "rule_numbers": rule_numbers,
        // 上下文指纹：与 `rgx check --json` 的 `context` 同算法（同 fnv1a64）。
        "context": {
            "ls": file_fingerprint_json(&shown_path, &bytes),
            "expected_program": program,
            "program_source": program_source,
            "fingerprint_note": "fnv64 = FNV-1a 64 位指纹（非加密哈希），与 rgx check --json 的 context 同算法",
        },
        // MCP 没有退出码：显式写出语义，不让调用方把「装不进」读成成功。
        "exit_code": exit_code,
        "exit_code_meaning": {
            "0": "RG 装载器接受（loadable=true）",
            "1": "装不进（loadable=false，reasons/codes 里点名原因）",
            "2": "用法或读文件错（MCP 侧表现为 isError=true，不产生半份结论）"
        },
        "note": "只判「装载器接受」，不等于「程序能跑」（ASCII 装载器注册的程序 RUN 即 ABORTED）",
    }))
}

/// MCP 工具 `diff_rg`（等价 `rgx diff-rg <rg-report.json> [--ls] [--check] --json`）。
fn tool_diff_rg(args: &Value) -> Result<Value, String> {
    use crate::diff_rg as dr;

    // ① RG 报告：路径 或 内联 JSON。
    let report_arg = args.get("report").and_then(|v| v.as_str());
    let report_inline = args.get("report_json");
    let (report_value, report_path, report_fp): (Value, Option<String>, Value) =
        match (report_arg, report_inline) {
            (Some(_), Some(_)) => {
                return Err("'report' 与 'report_json' 只能给一个".into());
            }
            (Some(p), None) => {
                let raw = std::fs::read(p).map_err(|e| format!("cannot read {p}: {e}"))?;
                let v: Value = serde_json::from_slice(&raw)
                    .map_err(|e| format!("RG 报告不是合法 JSON（{p}）：{e}"))?;
                (v, Some(p.to_string()), file_fingerprint_json(p, &raw))
            }
            (None, Some(v)) => {
                let v = match v.as_str() {
                    Some(s) => serde_json::from_str(s)
                        .map_err(|e| format!("report_json 不是合法 JSON：{e}"))?,
                    None => v.clone(),
                };
                (v, None, Value::Null)
            }
            (None, None) => {
                return Err(
                    "缺 RG 报告：给 'report'（JSON 路径）或 'report_json'（内联 JSON）".into(),
                );
            }
        };
    let report = dr::parse_report(&report_value);

    // ② `.ls`：显式给就用给的；否则按报告里的 `file` 在报告同级目录找（与 CLI 同口径）。
    let ls_path: std::path::PathBuf = match args.get("ls").and_then(|v| v.as_str()) {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            let Some(file) = report.file.as_ref() else {
                return Err(
                    "RG 报告里没有 file 字段 ⇒ 不知道拿哪份 .ls 对拍；请用 'ls' 指定".into(),
                );
            };
            let base = report_path
                .as_deref()
                .map(|p| {
                    std::path::Path::new(p)
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("."))
                })
                .unwrap_or_else(|| std::path::Path::new("."));
            base.join(file)
        }
    };
    let ls_bytes =
        std::fs::read(&ls_path).map_err(|e| format!("cannot read {}: {e}", ls_path.display()))?;
    let mut facts = dr::facts_from_ls(&ls_bytes, ls_path.file_stem().and_then(|s| s.to_str()));

    // ③ 体检结论（可选）：`rgx check --json` 的输出，只读不重算。
    let check_arg = args.get("check").and_then(|v| v.as_str());
    let check_inline = args.get("check_json");
    let mut check_fp = Value::Null;
    match (check_arg, check_inline) {
        (Some(_), Some(_)) => return Err("'check' 与 'check_json' 只能给一个".into()),
        (None, None) => {}
        (Some(p), None) => {
            let raw = std::fs::read(p).map_err(|e| format!("cannot read {p}: {e}"))?;
            let v: Value = serde_json::from_slice(&raw)
                .map_err(|e| format!("体检 JSON 不合法（{p}）：{e}"))?;
            apply_check_facts(&mut facts, &report, &v)?;
            check_fp = file_fingerprint_json(p, &raw);
        }
        (None, Some(v)) => {
            let v = match v.as_str() {
                Some(s) => {
                    serde_json::from_str(s).map_err(|e| format!("check_json 不是合法 JSON：{e}"))?
                }
                None => v.clone(),
            };
            apply_check_facts(&mut facts, &report, &v)?;
        }
    }

    let diff = dr::compare(&report, &facts);

    let rg_ctx = report.context.as_ref();
    let context = json!({
        // 输入指纹：先问「两侧吃的是不是同一份前提」，再比结论。
        "ls": file_fingerprint_json(&ls_path.display().to_string(), &ls_bytes),
        "report": report_fp,
        "check": check_fp,
        "rgx_side": {
            "model": facts.check_model,
            "pr_table_fnv64": facts.check_pr_fnv64,
            "frames_fnv64": facts.check_frames_fnv64,
        },
        "rg_side": {
            "model": rg_ctx.and_then(|c| c.model.clone()),
            "pr_table_fnv64": rg_ctx.and_then(|c| c.pr_table_fnv64.clone()),
            "frames_fnv64": rg_ctx.and_then(|c| c.frames_fnv64.clone()),
        },
        "calibrated": false,
        "calibration_note": CALIBRATION_NOTE,
        "fingerprint_note": "fnv64 = FNV-1a 64 位指纹（非加密哈希），与 rgx check --json 的 context 同算法",
    });

    Ok(diff_rg_payload(&diff, &report, &facts, context))
}

/// 把 `rgx check --json` 的结论灌进 `RgxFacts`（含「不是同一份程序就拒绝混比」的硬校验）。
fn apply_check_facts(
    facts: &mut crate::diff_rg::RgxFacts,
    report: &crate::diff_rg::RgReport,
    value: &Value,
) -> Result<(), String> {
    let chk = crate::diff_rg::facts_from_check_json(value)?;
    // 防「拿 A 程序的体检对 B 程序的报告」：对不上就是输入错，不许拼成缺口蒙过去。
    if let Some(p) = &chk.program {
        let want = report
            .program
            .clone()
            .or_else(|| report.file.clone())
            .unwrap_or_default();
        let stem = |s: &str| {
            s.rsplit(['/', '\\'])
                .next()
                .unwrap_or(s)
                .trim_end_matches(".LS")
                .trim_end_matches(".ls")
                .to_string()
        };
        if !want.is_empty() && stem(p) != stem(&want) {
            return Err(format!(
                "体检 JSON 说的程序是 {}（{}），而这份 RG 报告/`.ls` 是 {} ⇒ 不是同一份程序，拒绝混比",
                p, chk.verdict, want
            ));
        }
    }
    facts.check_verdict = Some(chk.verdict);
    facts.check_skipped = chk.skipped;
    facts.check_sections = chk.sections;
    facts.check_model = chk.model;
    facts.check_pr_fnv64 = chk.pr_table_fnv64;
    facts.check_frames_fnv64 = chk.frames_fnv64;
    Ok(())
}

/// MCP 的 `diff_rg` 返回体 = **共享序列化函数**（[`crate::diff_rg::to_json_value`]，也是
/// `rgx diff-rg --json` 的唯一序列化入口）的输出，再**追加** MCP 侧自己的键。
///
/// 这里**不再复刻**一份序列化：共享部分逐字段由那一个函数负责，本函数只往上面加键，
/// 不改任何一个已有键的值（漂移守卫见 `crates/rgx-cli/tests/mcp_rg_tools.rs` 与本文件的
/// 单测 `diff_rg_返回体等于共享序列化加固定补充键`）。
///
/// ⚠ `overall_verdict` 与 CLI 的 `verdict` **不是一回事**（两层面口径，见
/// `docs/rg-diff-protocol.md` §2.1）：`verdict` 只说 `fields` 层；`overall_verdict`
/// 才说整体，**`fully_compared=false` 时绝不给「一致」**。
fn diff_rg_payload(
    diff: &crate::diff_rg::DiffReport,
    report: &crate::diff_rg::RgReport,
    facts: &crate::diff_rg::RgxFacts,
    context: Value,
) -> Value {
    // 整体口径：有不一致 ⇒ 不一致；只有 exit_code==0（fields 全一致 且 fully_compared）
    // 才算一致；否则一律「待对拍」（C1 未闭合）。
    let overall = if diff.differ_count() > 0 {
        "不一致"
    } else if diff.exit_code == 0 {
        "一致"
    } else {
        "待对拍"
    };
    let mut v = crate::diff_rg::to_json_value(diff, report, facts);
    let Some(obj) = v.as_object_mut() else {
        // 共享序列化永远返回 object；真不是就宁可报错也不编一份。
        return json!({"error": "shared serializer did not return an object"});
    };
    obj.insert("overall_verdict".into(), json!(overall));
    obj.insert("c1_closed".into(), json!(diff.exit_code == 0));
    // success 只在 exit_code==0 时为 true：3 = 未闭合，不许当成功。
    obj.insert("success".into(), json!(diff.exit_code == 0));
    obj.insert(
        "exit_code_meaning".into(),
        json!({
            "0": "fields 全一致 且 fully_compared=true ⇒ C1 真闭合（唯一算通过的态）",
            "1": "存在明确不一致",
            "2": "用法或输入错（MCP 侧表现为 isError=true，不产生半份结论）",
            "3": "无不一致，但有待对拍 / 粗粒度吻合 / 未比对缺口 ⇒ C1 未闭合，**不得当作成功**",
        }),
    );
    obj.insert("context".into(), context);
    v
}

/// 默认合成工程：内置 SYNTH 6AX + 一个零位 START 点位（无外部文件依赖）。
fn default_studio_project_json() -> Result<String, String> {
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

fn studio_project_text_arg(args: &Value) -> Result<String, String> {
    match args.get("project_json") {
        None | Some(Value::Null) => default_studio_project_json(),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Object(_)) => serde_json::to_string(&args["project_json"])
            .map_err(|e| format!("'project_json' 序列化失败：{e}")),
        Some(_) => Err("'project_json' 必须是 StudioProjectV1 JSON 字符串（或对象）".to_string()),
    }
}

fn studio_collision_state_fields(
    state: &rgx_viz::studio::CollisionState,
) -> (&'static str, Option<String>) {
    use rgx_viz::studio::CollisionState;
    match state {
        CollisionState::Clear => ("clear", None),
        CollisionState::Hit => ("hit", None),
        CollisionState::MissingModel => ("missing_model", None),
        CollisionState::NotChecked => ("not_checked", None),
        CollisionState::Error(e) => ("error", Some(e.clone())),
    }
}

fn studio_report_json(index: usize, name: &str, report: &rgx_viz::studio::LiveIkReport) -> Value {
    use rgx_viz::studio::LiveIkVerdict;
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
fn render_studio_ls(
    program_name: &str,
    rows: &[rgx_viz::studio::PointRow],
) -> Result<(String, Value), String> {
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

fn tool_studio_apply_ops(args: &Value) -> Result<Value, String> {
    use rgx_kin::pose::Pose;
    use rgx_viz::studio::{CollisionState, LiveIkVerdict, PointRow, Studio};

    let project_text = studio_project_text_arg(args)?;
    let ops_value = args.get("ops").ok_or("missing 'ops' (StudioOp[] array)")?;
    if ops_value.is_null() {
        return Err("'ops' 不能为空：需要 StudioOp[] 数组".to_string());
    }
    let ops_text = match ops_value {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).map_err(|e| format!("'ops' 序列化失败：{e}"))?,
    };
    let ops = rgx_viz::studio::ops_from_json(&ops_text).map_err(|e| {
        format!(
            "studio_apply_ops 校验失败（未执行任何操作）：{e}（所有数值必须有限；NaN/Inf 不允许）"
        )
    })?;
    let emit_ls = match args.get("emit_ls") {
        None | Some(Value::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| "'emit_ls' 必须是布尔值".to_string())?,
    };

    let mut studio = Studio::new();
    studio
        .load_project_json_text(&project_text)
        .map_err(|e| format!("studio_apply_ops 载入工程失败（未执行任何操作）：{e}"))?;
    let applied = studio
        .apply_ops(&ops)
        .map_err(|e| format!("studio_apply_ops 事务失败（原子回滚，无部分写入）：{e}"))?;

    let rows: Vec<PointRow> = studio
        .points
        .as_ref()
        .ok_or("studio_apply_ops：事务后缺少点位表")?
        .rows
        .clone();

    let mut reports = Vec::with_capacity(rows.len());
    let mut fail_reasons = Vec::new();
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
            .map_err(|e| format!("studio_apply_ops：点位 {} 实时评估异常：{e}", row.name))?;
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
    if !fail_reasons.is_empty() {
        return Err(format!(
            "studio_apply_ops 失败（纯内存原子事务，未写磁盘，无部分写入）：逐点评估检出 FAIL（{} 个；碰撞 hit {} 个）——{}",
            fail,
            hit,
            fail_reasons.join("；")
        ));
    }
    let overall = if incomplete > 0 {
        "INCOMPLETE"
    } else if warn > 0 {
        "WARN"
    } else {
        "PASS"
    };

    let project_text_out = studio
        .export_project_json_text()
        .map_err(|e| format!("studio_apply_ops 导出 project_json 失败：{e}"))?;
    let project_json: Value = serde_json::from_str(&project_text_out)
        .map_err(|e| format!("studio_apply_ops project_json 解析失败：{e}"))?;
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

    let (ls_value, ls_meta_value) = if emit_ls {
        let (ls_text, meta) = render_studio_ls(&program_name, &rows)
            .map_err(|e| format!("studio_apply_ops 导出 .LS 失败（未写磁盘）：{e}"))?;
        (Value::String(ls_text), meta)
    } else {
        (Value::Null, Value::Null)
    };

    Ok(json!({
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
            "any_collision": hit > 0 || collision_errors > 0,
            "all_clear": clear == rows.len(),
            "collision_checked": missing_model == 0 && not_checked == 0 && !rows.is_empty(),
        },
        "overall_verdict": overall,
        "pass": overall == "PASS",
        "diff": diff_lines,
        "diff_text": diff_text,
        "ls": ls_value,
        "ls_meta": ls_meta_value,
    }))
}

/// stdio 主循环：逐行读请求、逐行回响应。
pub fn serve() -> i32 {
    let code = serve_loop();
    emit_cache_stats_if_requested();
    code
}

enum BoundedLine {
    Eof,
    Line(Vec<u8>),
    TooLong,
}

/// 有界读一行：超过 `MAX_MCP_LINE_BYTES` 后丢弃该行剩余字节直到 `\n`，
/// 绝不把整条超长行读进内存；返回时流已对齐到下一行开头。
fn read_bounded_line<R: BufRead>(reader: &mut R) -> std::io::Result<BoundedLine> {
    let mut buf: Vec<u8> = Vec::new();
    let mut too_long = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if too_long {
                return Ok(BoundedLine::TooLong);
            }
            if buf.is_empty() {
                return Ok(BoundedLine::Eof);
            }
            return Ok(BoundedLine::Line(buf));
        }
        let nl = available.iter().position(|&b| b == b'\n');
        let content_len = nl.unwrap_or(available.len());
        let consume = content_len + usize::from(nl.is_some());
        if !too_long {
            if buf.len().saturating_add(content_len) > MAX_MCP_LINE_BYTES {
                too_long = true;
                buf.clear();
            } else {
                buf.extend_from_slice(&available[..content_len]);
            }
        }
        reader.consume(consume);
        if nl.is_some() {
            if too_long {
                return Ok(BoundedLine::TooLong);
            }
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            return Ok(BoundedLine::Line(buf));
        }
    }
}

fn serve_loop() -> i32 {
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut out = std::io::stdout();
    loop {
        let line = match read_bounded_line(&mut reader) {
            Ok(BoundedLine::Eof) => return 0,
            Ok(BoundedLine::Line(bytes)) => bytes,
            Ok(BoundedLine::TooLong) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32600,
                        "message": format!("request line exceeds {MAX_MCP_LINE_BYTES} bytes")
                    }
                })
                .to_string();
                if writeln!(out, "{resp}").is_err() || out.flush().is_err() {
                    return 1;
                }
                continue;
            }
            Err(e) => {
                eprintln!("stdin read error: {e}");
                return 1;
            }
        };
        let line = match String::from_utf8(line) {
            Ok(l) => l,
            Err(_) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32700, "message": "parse error: invalid UTF-8"}
                })
                .to_string();
                if writeln!(out, "{resp}").is_err() || out.flush().is_err() {
                    return 1;
                }
                continue;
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
        // 2026-12-09：装载兼容与 RG 对拍补进 MCP（三端同源）。
        assert!(names.contains(&"compat_ls"), "{names:?}");
        assert!(names.contains(&"diff_rg"), "{names:?}");
        assert!(names.contains(&"studio_apply_ops"), "{names:?}");
        assert_eq!(
            tools.len(),
            13,
            "工具面应为 13 个（#148 新增 studio_apply_ops）：{names:?}"
        );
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
    fn studio_apply_ops_collision_fails_atomically() {
        let resp = call(
            20,
            "tools/call",
            json!({"name": "studio_apply_ops", "arguments": {"ops": [
                {"op": "AddBoxObstacle", "center": [-350.0, -50.0, 200.0], "half_mm": 25.0},
                {"op": "AddCylinderObstacle", "center": [-250.0, -50.0, 200.0], "radius_mm": 15.0, "height_mm": 80.0},
                {"op": "GenRectPath", "center": [-300.0, 0.0, 200.0], "width_mm": 100.0, "height_mm": 100.0}
            ]}}),
        );
        assert_eq!(resp["result"]["isError"], true, "{resp}");
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(text.contains("FAIL"), "碰撞失败原因必须含 FAIL：{text}");
        assert!(text.contains("碰撞"), "碰撞失败原因必须点名碰撞：{text}");
        assert!(text.contains("原子"), "事务错误必须说明无部分写入：{text}");
    }

    #[test]
    fn studio_apply_ops_generates_project_and_ls_through_json_rpc() {
        let resp = call(
            21,
            "tools/call",
            json!({"name": "studio_apply_ops", "arguments": {
                "ops": [
                    {"op": "AddBoxObstacle", "center": [2500.0, 2500.0, 1500.0], "half_mm": 25.0},
                    {"op": "AddCylinderObstacle", "center": [2500.0, -2500.0, 1500.0], "radius_mm": 15.0, "height_mm": 40.0},
                    {"op": "GenRectPath", "center": [-300.0, 0.0, 200.0], "width_mm": 100.0, "height_mm": 100.0}
                ],
                "emit_ls": true
            }}),
        );
        assert_eq!(resp["result"]["isError"], false, "{resp}");
        let payload: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().expect("text"))
                .expect("payload json");
        assert_eq!(payload["applied_ops"], 3);
        assert_eq!(payload["collision_summary"]["collision_checked"], true);
        assert_eq!(payload["collision_summary"]["collision_counts"]["hit"], 0);
        assert_eq!(payload["collision_summary"]["collision_counts"]["clear"], 6);
        assert_eq!(payload["pass"], payload["overall_verdict"] == "PASS");
        assert_ne!(payload["overall_verdict"], "FAIL");

        let project_json = payload["project_json"]
            .as_object()
            .expect("project_json 应为 StudioProjectV1 JSON 对象");
        assert_eq!(project_json["schema_version"], 1);
        assert_eq!(project_json["model_id"], "SYNTH 6AX");
        let project = rgx_viz::studio::StudioProjectV1::from_json(
            &serde_json::to_string(project_json).expect("serialize project"),
        )
        .expect("project_json 必须可被 StudioProjectV1 严格重解析");
        assert_eq!(project.obstacles.len(), 2);
        assert_eq!(project.points.len(), 6, "START + 矩形 5 点");

        let ls = payload["ls"].as_str().expect(".ls 文本");
        assert!(ls.starts_with("/PROG  RGXDEMO01\r\n"), "{ls}");
        let parsed = rgx_fmt::ls::LsFile::parse_bytes(ls.as_bytes())
            .expect("导出 .ls 必须可被 rgx-fmt 重解析");
        assert_eq!(parsed.program_name, "RGXDEMO01");
        assert_eq!(parsed.positions.len(), 6);
        assert_eq!(parsed.pos_blocks_seen - parsed.positions.len(), 0);
        assert_eq!(payload["ls_meta"]["rg_loadable"], true);
        assert_eq!(payload["ls_meta"]["positions_lost"], 0);

        let diff = payload["diff"].as_array().expect("diff lines");
        assert!(!diff.is_empty(), "相对载入基线应有新增点位 diff");
        assert!(payload["reports"].as_array().unwrap().len() == 6);
        assert!(payload["reports"][0]["collision"] == "clear");
    }

    #[test]
    fn studio_apply_ops_rejects_nan_and_bad_ik_with_iserror() {
        let nan_resp = call(
            22,
            "tools/call",
            json!({"name": "studio_apply_ops", "arguments": {"ops": [
                {"op": "AddBoxObstacle", "center": [0.0, 0.0, 0.0], "half_mm": 10.0},
                {"op": "AddBoxObstacle", "center": ["NaN", 0.0, 0.0], "half_mm": 10.0}
            ]}}),
        );
        assert_eq!(nan_resp["result"]["isError"], true, "{nan_resp}");
        let text = nan_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("");
        assert!(text.contains("NaN"), "非法 NaN 必须明确报错：{text}");
        assert!(text.contains("未执行任何操作"), "{text}");

        let ik_resp = call(
            23,
            "tools/call",
            json!({"name": "studio_apply_ops", "arguments": {"ops": [
                {"op": "AddBoxObstacle", "center": [0.0, 0.0, 0.0], "half_mm": 10.0},
                {"op": "MoveTcp", "point_index": 0, "target": {"x": 5000.0, "y": 0.0, "z": 0.0, "w": 0.0, "p": 0.0, "r": 0.0}}
            ]}}),
        );
        assert_eq!(ik_resp["result"]["isError"], true, "{ik_resp}");
        let text = ik_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("");
        assert!(text.contains("事务失败"), "{text}");
        assert!(
            text.contains("不可达") || text.contains("球壳外") || text.contains("失败"),
            "{text}"
        );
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

    /// 三端同源的**单测那一环**：MCP 返回体必须等于「共享序列化函数的输出 + 固定追加键」。
    ///
    /// 集成测试（`tests/mcp_rg_tools.rs`）再把 MCP 返回体与 `rgx diff-rg --json` 的解析结果
    /// 整体对比 ⇒ 三者（共享函数 / MCP / CLI）传递性地相等。
    #[test]
    fn diff_rg_返回体等于共享序列化加固定追加键() {
        use crate::diff_rg as dr;
        let report = dr::parse_report(&json!({
            "rg_version": "V9.40179",
            "workcell": "M4_R558_TEST",
            "program": "RGXOK01",
            "file": "RGXOK01.LS",
            "bytes": 690,
            "crlf_only": true,
            "compile": {"copy_message": "Copied", "registered": true, "registered_lines": 1},
            "asbn": []
        }));
        let facts = dr::RgxFacts {
            program: "RGXOK01".into(),
            bytes: 690,
            crlf_only: true,
            mn_statements: Some(1),
            rg_loadable: true,
            ..Default::default()
        };
        let diff = dr::compare(&report, &facts);
        let shared = dr::to_json_value(&diff, &report, &facts);
        let payload = diff_rg_payload(&diff, &report, &facts, json!({"ls": null}));

        let shared_obj = shared.as_object().expect("共享序列化必须返回 object");
        let payload_obj = payload.as_object().expect("MCP 返回体必须为 object");
        // ① 共享字段一个不许少、一个不许改。
        for (k, v) in shared_obj {
            assert_eq!(
                payload_obj.get(k),
                Some(v),
                "共享字段 `{k}` 被 MCP 侧改动了"
            );
        }
        // ② 多出来的键必须正好是 MCP 约定的那几个。
        let mut extra: Vec<&str> = payload_obj
            .keys()
            .filter(|k| !shared_obj.contains_key(*k))
            .map(|s| s.as_str())
            .collect();
        extra.sort_unstable();
        assert_eq!(
            extra,
            vec![
                "c1_closed",
                "context",
                "exit_code_meaning",
                "overall_verdict",
                "success"
            ],
            "MCP 追加的键与约定不符"
        );
        // ③ 未闭合（没给体检结论 ⇒ gaps 非空）时不得报一致。
        assert!(!diff.fully_compared());
        assert_eq!(payload["overall_verdict"], json!("待对拍"));
        assert_eq!(payload["success"], json!(false));
        assert_eq!(payload["c1_closed"], json!(false));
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

    fn unique_test_dir(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!("{prefix}-{}-{n}", std::process::id()))
    }

    #[test]
    fn cached_model_singleflights_concurrent_cold_miss() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let dir = unique_test_dir("rgx-mcp-singleflight");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir tmp");
        let model = dir.join("synth6.def");
        std::fs::copy(fixture("synth6-3d.def"), &model).expect("copy def");
        let spec = model.to_string_lossy().into_owned();

        let cache = Mutex::new(ModelCache::default());
        let barrier = Barrier::new(8);
        let build_calls = AtomicUsize::new(0);
        let results = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        // PreparedModel 构造计数是线程局部的：每个线程先清零，调用后各自读回。
                        rgx_kin::fk::reset_prepared_model_test_counters();
                        barrier.wait();
                        let result = cached_model_in(&cache, &spec, |s| {
                            build_calls.fetch_add(1, Ordering::SeqCst);
                            // 放大 cold miss 窗口，确保其它线程在 leader 构建期间并发到达。
                            std::thread::sleep(Duration::from_millis(150));
                            crate::kin_resolve_model(s)
                        });
                        let constructions = rgx_kin::fk::prepared_model_test_counters().0;
                        (result, constructions)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("thread must not panic"))
                .collect::<Vec<_>>()
        });

        assert_eq!(
            build_calls.load(Ordering::SeqCst),
            1,
            "同一 key 只允许构建 1 次"
        );
        let constructions: usize = results.iter().map(|(_, c)| *c).sum();
        assert_eq!(
            constructions, 1,
            "并发 cold miss 只应构造 1 次 PreparedModel"
        );
        for (r, _) in &results {
            assert!(
                r.is_ok(),
                "等待者必须拿到 leader 的成功结果：{:?}",
                r.as_ref().err()
            );
        }
        let first = results[0].0.as_ref().expect("entry");
        for (r, _) in &results[1..] {
            assert!(
                Arc::ptr_eq(first, r.as_ref().expect("entry")),
                "等待者与 leader 必须共享同一个缓存条目"
            );
        }
        assert_eq!(first.model().name, "SYNTH 6AX");
        let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(cache.builds, 1, "cache_builds 计数必须为 1");
        assert_eq!(cache.misses, 8, "8 个并发请求各自都算一次 cache miss 查找");
        assert_eq!(cache.entries.len(), 1);
        assert!(cache.in_flight.is_empty(), "完成后不得残留 in-flight 槽");
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_model_failure_does_not_pollute_cache_and_allows_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = unique_test_dir("rgx-mcp-singleflight-fail");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir tmp");
        let model = dir.join("synth6.def");
        std::fs::copy(fixture("synth6-3d.def"), &model).expect("copy def");
        let spec = model.to_string_lossy().into_owned();

        let cache = Mutex::new(ModelCache::default());
        let calls = AtomicUsize::new(0);
        let first = cached_model_in(&cache, &spec, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("synthetic build failure".to_string())
        });
        assert!(
            first
                .as_ref()
                .err()
                .is_some_and(|e| e.contains("synthetic")),
            "{:?}",
            first.as_ref().err()
        );
        {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(cache.builds, 0, "失败不得计入成功构建");
            assert!(cache.entries.is_empty(), "失败不得污染缓存");
            assert!(cache.in_flight.is_empty(), "失败后必须清掉 in-flight 槽");
        }

        let second = cached_model_in(&cache, &spec, |s| {
            calls.fetch_add(1, Ordering::SeqCst);
            crate::kin_resolve_model(s)
        });
        assert!(
            second.is_ok(),
            "失败后下一次调用应可重试成功：{:?}",
            second.as_ref().err()
        );
        assert_eq!(second.expect("entry").model().name, "SYNTH 6AX");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(cache.builds, 1);
        assert_eq!(cache.entries.len(), 1);
        drop(cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_model_leader_panic_wakes_waiters_and_allows_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier, Condvar, Mutex as StdMutex, mpsc};
        use std::time::Duration;

        let dir = unique_test_dir("rgx-mcp-singleflight-panic");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir tmp");
        let model = dir.join("synth6.def");
        std::fs::copy(fixture("synth6-3d.def"), &model).expect("copy def");
        let spec = model.to_string_lossy().into_owned();

        let cache = Arc::new(Mutex::new(ModelCache::default()));
        let waiters = 6usize;
        let barrier = Arc::new(Barrier::new(waiters + 1));
        // (leader_in_build, release_leader)：确保所有等待者都进入 Flight::wait 后 leader 才 panic。
        let gate = Arc::new((StdMutex::new((false, false)), Condvar::new()));
        let builds = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();

        let leader_cache = Arc::clone(&cache);
        let leader_barrier = Arc::clone(&barrier);
        let leader_gate = Arc::clone(&gate);
        let leader_builds = Arc::clone(&builds);
        let leader_spec = spec.clone();
        let leader = std::thread::spawn(move || {
            leader_barrier.wait();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                cached_model_in(&leader_cache, &leader_spec, |_| {
                    assert_eq!(leader_builds.fetch_add(1, Ordering::SeqCst), 0);
                    let (lock, cv) = &*leader_gate;
                    let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                    state.0 = true;
                    cv.notify_all();
                    while !state.1 {
                        state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
                    }
                    panic!("boom");
                })
            }));
            assert!(outcome.is_err(), "leader 必须按预期 panic");
        });

        let mut waiter_handles = Vec::new();
        for _ in 0..waiters {
            let cache = Arc::clone(&cache);
            let barrier = Arc::clone(&barrier);
            let gate = Arc::clone(&gate);
            let spec = spec.clone();
            let tx = tx.clone();
            waiter_handles.push(std::thread::spawn(move || {
                barrier.wait();
                let (lock, cv) = &*gate;
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !state.0 {
                    state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                drop(state);
                let result = cached_model_in(&cache, &spec, |_| {
                    panic!("等待者不得重新进入 build");
                });
                let _ = tx.send(result);
            }));
        }
        drop(tx);

        let (lock, cv) = &*gate;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.0 {
            state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        drop(state);
        // build 被 gate 卡住，等待者有充足时间进入 Flight::wait；稍等后放行 leader 触发 panic。
        std::thread::sleep(Duration::from_millis(150));
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.1 = true;
            cv.notify_all();
        }

        let mut results = Vec::with_capacity(waiters);
        for i in 0..waiters {
            let result = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
                panic!("等待者 {i} 在 2s 内未被唤醒（leader panic 后 singleflight 死锁）")
            });
            results.push(result);
        }
        leader.join().expect("leader 线程应正常收尾");
        for h in waiter_handles {
            h.join().expect("等待者线程不应 panic");
        }

        for (i, r) in results.iter().enumerate() {
            let err = r.as_ref().err().expect("leader panic 后等待者必须收到 Err");
            assert_eq!(err, "model cache leader panicked", "waiter {i}");
        }
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "只应有一次 leader 构建尝试"
        );
        {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            assert!(cache.in_flight.is_empty(), "panic 后必须清掉 in-flight 槽");
            assert_eq!(cache.builds, 0, "panic 的构建不得计入成功构建");
            assert!(cache.entries.is_empty(), "panic 不得污染缓存");
        }

        rgx_kin::fk::reset_prepared_model_test_counters();
        let retry = cached_model_in(&cache, &spec, crate::kin_resolve_model);
        let entry = retry.expect("leader panic 后同 key 用正常 loader 重试应成功");
        assert_eq!(entry.model().name, "SYNTH 6AX");
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters().0,
            1,
            "重试构建只应构造 1 次 PreparedModel"
        );
        {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(cache.builds, 1);
            assert_eq!(cache.entries.len(), 1);
            assert!(cache.in_flight.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_model_concurrent_leader_error_wakes_all_waiters_and_allows_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier, Condvar, Mutex as StdMutex, mpsc};
        use std::time::Duration;

        let dir = unique_test_dir("rgx-mcp-singleflight-concurrent-error");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir tmp");
        let model = dir.join("synth6.def");
        std::fs::copy(fixture("synth6-3d.def"), &model).expect("copy def");
        let spec = model.to_string_lossy().into_owned();

        let cache = Arc::new(Mutex::new(ModelCache::default()));
        let waiters = 6usize;
        let barrier = Arc::new(Barrier::new(waiters + 1));
        let gate = Arc::new((StdMutex::new((false, false)), Condvar::new()));
        let builds = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();

        let leader_cache = Arc::clone(&cache);
        let leader_barrier = Arc::clone(&barrier);
        let leader_gate = Arc::clone(&gate);
        let leader_builds = Arc::clone(&builds);
        let leader_spec = spec.clone();
        let leader = std::thread::spawn(move || {
            leader_barrier.wait();
            cached_model_in(&leader_cache, &leader_spec, |_| {
                leader_builds.fetch_add(1, Ordering::SeqCst);
                let (lock, cv) = &*leader_gate;
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                state.0 = true;
                cv.notify_all();
                while !state.1 {
                    state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                Err("io fail".to_string())
            })
        });

        let mut waiter_handles = Vec::new();
        for _ in 0..waiters {
            let cache = Arc::clone(&cache);
            let barrier = Arc::clone(&barrier);
            let gate = Arc::clone(&gate);
            let spec = spec.clone();
            let tx = tx.clone();
            waiter_handles.push(std::thread::spawn(move || {
                barrier.wait();
                let (lock, cv) = &*gate;
                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !state.0 {
                    state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
                }
                drop(state);
                let result = cached_model_in(&cache, &spec, |_| {
                    panic!("等待者不得重新进入 build");
                });
                let _ = tx.send(result);
            }));
        }
        drop(tx);

        let (lock, cv) = &*gate;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.0 {
            state = cv.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        drop(state);
        std::thread::sleep(Duration::from_millis(150));
        {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.1 = true;
            cv.notify_all();
        }

        let mut results = Vec::with_capacity(waiters);
        for i in 0..waiters {
            let result = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| {
                panic!("等待者 {i} 在 2s 内未被唤醒（leader 返回 Err 后 singleflight 死锁）")
            });
            results.push(result);
        }
        let leader_result = leader.join().expect("leader 线程不应 panic");
        for h in waiter_handles {
            h.join().expect("等待者线程不应 panic");
        }

        assert_eq!(
            leader_result.as_ref().err().expect("leader 应返回 Err"),
            "io fail"
        );
        for (i, r) in results.iter().enumerate() {
            let err = r.as_ref().err().expect("等待者必须收到 leader 的 Err");
            assert_eq!(err, "io fail", "waiter {i} 必须收到同一错误");
        }
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "只应有一次 leader 构建尝试"
        );
        {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            assert!(cache.in_flight.is_empty(), "失败后 in_flight 必须归零");
            assert_eq!(cache.builds, 0, "失败不得计入成功构建");
            assert!(cache.entries.is_empty(), "失败不得污染缓存");
        }

        rgx_kin::fk::reset_prepared_model_test_counters();
        let retry = cached_model_in(&cache, &spec, crate::kin_resolve_model);
        let entry = retry.expect("并发失败后同 key 重试应成功");
        assert_eq!(entry.model().name, "SYNTH 6AX");
        assert_eq!(
            rgx_kin::fk::prepared_model_test_counters().0,
            1,
            "重试构建只应构造 1 次 PreparedModel"
        );
        {
            let cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(cache.builds, 1);
            assert_eq!(cache.entries.len(), 1);
            assert!(cache.in_flight.is_empty());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
