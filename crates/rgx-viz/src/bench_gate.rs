//! G2.3 后半的**独立门禁层**（issue #6）：把 `rgx-bench` 的 JSONL 报告判成
//! PASS / FAIL / SKIP。
//!
//! 为什么单独一层（而不是把逻辑塞进 `rgx-bench`）：
//! - `rgx-bench` 是**测量器**（要开窗、要 GPU）；门禁层是**判定器**（读报告、
//!   核口径、比机型指纹、映射退出码）。两者职责分开，判定逻辑可以**无显示**
//!   单测（本模块零 Bevy、零 feature 门 ⇒ 默认 `cargo test` 真跑）。
//! - 判定器住在 `rgx-viz` 默认 feature ⇒ **门禁快层照旧不拉 Bevy**
//!   （章程 §六「CI 分层：gate 快层 / viz 慢层」）；被测的 `rgx-bench` 是
//!   workbench feature ⇒ 本命令属**慢层/独立门**。
//!
//! 口径真源 = `docs/g23-bench.md`（fps 定义、warmup、机型指纹缺一不可，
//! 防「两机两数」）。
//!
//! 退出码：`0 = PASS`、`1 = FAIL`、`2 = 用法/环境错`、`3 = SKIP`
//! （SKIP **不是 PASS**：无显示/无 GPU/软件渲染 ⇒ 本机测不出 GPU 数字）。

use std::path::{Path, PathBuf};
use std::process::Command;

pub use crate::bench_core::{EXIT_FAIL, EXIT_PASS, EXIT_USAGE, SpikeProbe};

/// SKIP 专用退出码（≠ PASS；仓内铁律「SKIP ≠ PASS」）。
pub const EXIT_SKIP: i32 = 3;

/// 报告 schema（与 `rgx-bench` 写出的一致：v0.2 = v0.1 + 尖刺归因字段）。
pub const REPORT_SCHEMA: &str = crate::bench_core::REPORT_SCHEMA;

/// 旧报告 schema（v0.1，没有尖刺归因字段）：门禁仍认（兼容旧归档报告）。
pub const REPORT_SCHEMA_V01: &str = "rgx/viz-bench/v0.1";

/// 门禁认的报告 schema（v0.2 当前口径 + v0.1 历史兼容）。
pub const SUPPORTED_SCHEMAS: &[&str] = &[REPORT_SCHEMA, REPORT_SCHEMA_V01];

/// 门禁摘要 schema（本模块写出的机器腿）。
pub const GATE_SCHEMA: &str = "rgx/viz-gate/v0.1";

/// 一趟 bench 的报告（`rgx-bench` 写出的 JSONL 的一行）。
///
/// 字段集合**故意写死**：bench_core 的契约测试断言字段集合不漂移，这里
/// 逐字段解析 ⇒ 报告多了/少了字段都会被门禁抓住（口径漂移 = 假绿来源）。
#[derive(Debug, Clone, PartialEq)]
pub struct BenchReport {
    pub schema: String,
    pub ts: String,
    pub scene: String,
    pub tris: usize,
    pub verts: usize,
    pub frames: u64,
    pub warmup_s: f64,
    pub measure_s: f64,
    pub fps_mean: f64,
    pub frame_ms_p50: f64,
    pub frame_ms_p95: f64,
    pub frame_ms_max: f64,
    pub gate_fps: f64,
    pub verdict: String,
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
    pub present_mode: String,
    pub gpu: String,
    pub cpu: String,
    pub os: String,
    /// 尖刺归因（schema v0.2）；v0.1 旧报告为 None。
    pub spike: Option<SpikeProbe>,
}

impl BenchReport {
    /// 机型指纹（防「两机两数」：先比指纹再比 fps）。
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint {
            gpu: self.gpu.clone(),
            cpu: self.cpu.clone(),
            os: self.os.clone(),
        }
    }

    /// 手工序列化回 JSONL 一行（与 `bench_core::report_jsonl` 同风格：
    /// 扁平标量表，不引序列化依赖；字段集合与写出一致 ⇒ 往返可测）。
    pub fn to_json_line(&self) -> String {
        let base = format!(
            concat!(
                "{{\"schema\":\"{schema}\",\"ts\":\"{ts}\",\"scene\":\"{scene}\",",
                "\"tris\":{tris},\"verts\":{verts},\"frames\":{frames},",
                "\"warmup_s\":{warmup:.1},\"measure_s\":{measure:.1},",
                "\"fps_mean\":{fps:.2},\"frame_ms_p50\":{p50:.2},\"frame_ms_p95\":{p95:.2},",
                "\"frame_ms_max\":{max:.2},\"gate_fps\":{gate:.0},\"verdict\":\"{verdict}\",",
                "\"width\":{w},\"height\":{h},\"vsync\":{vsync},\"present_mode\":\"{pm}\",",
                "\"gpu\":\"{gpu}\",\"cpu\":\"{cpu}\",\"os\":\"{os}\""
            ),
            schema = json_escape(&self.schema),
            ts = json_escape(&self.ts),
            scene = json_escape(&self.scene),
            tris = self.tris,
            verts = self.verts,
            frames = self.frames,
            warmup = self.warmup_s,
            measure = self.measure_s,
            fps = self.fps_mean,
            p50 = self.frame_ms_p50,
            p95 = self.frame_ms_p95,
            max = self.frame_ms_max,
            gate = self.gate_fps,
            verdict = json_escape(&self.verdict),
            w = self.width,
            h = self.height,
            vsync = self.vsync,
            pm = json_escape(&self.present_mode),
            gpu = json_escape(&self.gpu),
            cpu = json_escape(&self.cpu),
            os = json_escape(&self.os),
        );
        match &self.spike {
            Some(sp) => format!(
                concat!(
                    "{base},\"stall_threshold_ms\":{thr:.2},\"stall_frames\":{sf},",
                    "\"stall_frames_focused\":{sff},\"stall_frames_occluded\":{sfo},",
                    "\"raw_frame_ms_max\":{rmax:.2},\"raw_frame_ms_p50\":{rp50:.2},",
                    "\"raw_frame_ms_p95\":{rp95:.2},\"fps_raw_mean\":{fraw:.2},",
                    "\"spike_frame_idx\":{sidx},\"spike_focused\":{sfoc},",
                    "\"spike_occluded\":{socc},\"focused_ratio\":{frat:.4},",
                    "\"occluded_frames\":{of},\"window_state_known\":{ws}}}"
                ),
                base = base,
                thr = sp.stall_threshold_ms,
                sf = sp.stall_frames,
                sff = sp.stall_frames_focused,
                sfo = sp.stall_frames_occluded,
                rmax = sp.raw_frame_ms_max,
                rp50 = sp.raw_frame_ms_p50,
                rp95 = sp.raw_frame_ms_p95,
                fraw = sp.fps_raw_mean,
                sidx = sp.spike_frame_idx,
                sfoc = sp.spike_focused,
                socc = sp.spike_occluded,
                frat = sp.focused_ratio,
                of = sp.occluded_frames,
                ws = sp.window_state_known,
            ),
            None => format!("{base}}}"),
        }
    }
}

/// 机型指纹三件套（gpu / cpu / os）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub gpu: String,
    pub cpu: String,
    pub os: String,
}

/// 指纹差异（逐项列出；空 = 同机同卡）。
pub fn fingerprint_diff(a: &Fingerprint, b: &Fingerprint) -> Vec<String> {
    let mut out = Vec::new();
    if a.gpu != b.gpu {
        out.push(format!("gpu: baseline={} | current={}", a.gpu, b.gpu));
    }
    if a.cpu != b.cpu {
        out.push(format!("cpu: baseline={} | current={}", a.cpu, b.cpu));
    }
    if a.os != b.os {
        out.push(format!("os: baseline={} | current={}", a.os, b.os));
    }
    out
}

/// 软件渲染器判别（llvmpipe/lavapipe/SwiftShader/Microsoft Basic…）。
///
/// 这类 GPU 名字**不是**显卡 ⇒ 拿它的 fps 去判「50 万三角形 ≥30fps」等于
/// 拿 CPU 软光栅的数字冒充 GPU 吞吐 ⇒ 默认记 SKIP（测不出 GPU 数字），
/// 要算须显式 `--allow-software`。
pub fn is_software_renderer(gpu: &str) -> bool {
    let g = gpu.to_ascii_lowercase();
    if g.trim().is_empty() || g == "unknown" {
        return false; // 「未知」不是「软件」：未知走另一条（无指纹）路径
    }
    [
        "llvmpipe",
        "lavapipe",
        "swiftshader",
        "software",
        "microsoft basic",
        "microsoft basic render",
    ]
    .iter()
    .any(|k| g.contains(k))
}

/// v0.1/v0.2 报告共有的 21 个基础字段。
const BASE_REPORT_KEYS: &[&str] = &[
    "schema",
    "ts",
    "scene",
    "tris",
    "verts",
    "frames",
    "warmup_s",
    "measure_s",
    "fps_mean",
    "frame_ms_p50",
    "frame_ms_p95",
    "frame_ms_max",
    "gate_fps",
    "verdict",
    "width",
    "height",
    "vsync",
    "present_mode",
    "gpu",
    "cpu",
    "os",
];

/// v0.2 在基础字段之上新增的 14 个尖刺归因字段。
const SPIKE_REPORT_KEYS: &[&str] = &[
    "stall_threshold_ms",
    "stall_frames",
    "stall_frames_focused",
    "stall_frames_occluded",
    "raw_frame_ms_max",
    "raw_frame_ms_p50",
    "raw_frame_ms_p95",
    "fps_raw_mean",
    "spike_frame_idx",
    "spike_focused",
    "spike_occluded",
    "focused_ratio",
    "occluded_frames",
    "window_state_known",
];

fn skip_json_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && matches!(b[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

fn skip_json_string(b: &[u8], mut i: usize) -> Result<usize, String> {
    if i >= b.len() || b[i] != b'"' {
        return Err("报告 JSON 字符串格式非法".to_string());
    }
    i += 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return Ok(i + 1),
            _ => i += 1,
        }
    }
    Err("报告 JSON 字符串未闭合".to_string())
}

fn skip_json_value(b: &[u8], mut i: usize) -> Result<usize, String> {
    let n = b.len();
    if i >= n {
        return Err("报告 JSON 值缺失".to_string());
    }
    match b[i] {
        b'"' => skip_json_string(b, i),
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < n {
                match b[i] {
                    b'"' => i = skip_json_string(b, i)?,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            return Ok(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            Err("报告 JSON 嵌套值未闭合".to_string())
        }
        _ => {
            while i < n && !matches!(b[i], b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            Ok(i)
        }
    }
}

/// 顶层对象重复键检查（`serde_json::Value` 默认 last-wins，会把重复字段静默吞掉）。
fn reject_duplicate_top_level_keys(s: &str) -> Result<(), String> {
    let b = s.as_bytes();
    let mut i = skip_json_ws(b, 0);
    if i >= b.len() || b[i] != b'{' {
        return Ok(());
    }
    i += 1;
    let mut seen = std::collections::HashSet::new();
    loop {
        i = skip_json_ws(b, i);
        if i >= b.len() {
            return Err("报告 JSON 顶层对象未闭合".to_string());
        }
        if b[i] == b'}' {
            return Ok(());
        }
        let start = i;
        i = skip_json_string(b, i)?;
        let key: String = serde_json::from_str(&s[start..i])
            .map_err(|e| format!("报告 JSON 字段名解析失败: {e}"))?;
        if !seen.insert(key.clone()) {
            return Err(format!("报告 JSON 有重复字段 {key}"));
        }
        i = skip_json_ws(b, i);
        if i >= b.len() || b[i] != b':' {
            return Err(format!("报告 JSON 字段 {key} 后缺少冒号"));
        }
        i = skip_json_ws(b, i + 1);
        i = skip_json_value(b, i)?;
        i = skip_json_ws(b, i);
        if i >= b.len() {
            return Err("报告 JSON 顶层对象未闭合".to_string());
        }
        match b[i] {
            b',' => i += 1,
            b'}' => return Ok(()),
            _ => return Err("报告 JSON 顶层对象格式非法".to_string()),
        }
    }
}

/// 解析一行 JSONL 报告（严格：缺字段/类型错/多字段/重复键都算错）。
pub fn parse_report(line: &str) -> Result<BenchReport, String> {
    let trimmed = line.trim();
    let v: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("报告不是合法 JSON: {e}"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| "报告顶层必须是 JSON 对象".to_string())?;
    reject_duplicate_top_level_keys(trimmed)?;
    let schema = obj
        .get("schema")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "报告缺字段 schema".to_string())?
        .to_string();
    let allow_spike = schema == REPORT_SCHEMA;
    for key in obj.keys() {
        let known_base = BASE_REPORT_KEYS.contains(&key.as_str());
        let known_spike = allow_spike && SPIKE_REPORT_KEYS.contains(&key.as_str());
        if !known_base && !known_spike {
            let hint = if allow_spike {
                "基础 21 字段 + 尖刺 14 字段"
            } else {
                "仅基础 21 字段"
            };
            return Err(format!(
                "报告字段 {key} 不在 schema={schema} 允许字段集内（允许：{hint}）"
            ));
        }
    }
    let s = |k: &str| -> Result<String, String> {
        obj.get(k)
            .and_then(|x| x.as_str())
            .map(|x| x.to_string())
            .ok_or_else(|| format!("报告缺字段 {k}"))
    };
    let n = |k: &str| -> Result<f64, String> {
        let val = obj
            .get(k)
            .and_then(|x| x.as_f64())
            .ok_or_else(|| format!("报告缺数值字段 {k}"))?;
        if !val.is_finite() {
            return Err(format!("报告数值字段 {k} 非有限: {val}"));
        }
        Ok(val)
    };
    let i = |k: &str| -> Result<usize, String> {
        obj.get(k)
            .and_then(|x| x.as_u64())
            .map(|x| x as usize)
            .ok_or_else(|| format!("报告缺整数字段 {k}"))
    };
    let u = |k: &str| -> Result<u64, String> {
        obj.get(k)
            .and_then(|x| x.as_u64())
            .ok_or_else(|| format!("报告缺整数字段 {k}"))
    };
    let u32_field = |k: &str| -> Result<u32, String> {
        let val = obj
            .get(k)
            .and_then(|x| x.as_u64())
            .ok_or_else(|| format!("报告缺整数字段 {k}"))?;
        u32::try_from(val).map_err(|_| format!("报告字段 {k} 超出 u32 范围: {val}"))
    };
    let b = |k: &str| -> Result<bool, String> {
        obj.get(k)
            .and_then(|x| x.as_bool())
            .ok_or_else(|| format!("报告缺布尔字段 {k}"))
    };
    Ok(BenchReport {
        schema: schema.clone(),
        ts: s("ts")?,
        scene: s("scene")?,
        tris: i("tris")?,
        verts: i("verts")?,
        frames: u("frames")?,
        warmup_s: n("warmup_s")?,
        measure_s: n("measure_s")?,
        fps_mean: n("fps_mean")?,
        frame_ms_p50: n("frame_ms_p50")?,
        frame_ms_p95: n("frame_ms_p95")?,
        frame_ms_max: n("frame_ms_max")?,
        gate_fps: n("gate_fps")?,
        verdict: s("verdict")?,
        width: u32_field("width")?,
        height: u32_field("height")?,
        vsync: b("vsync")?,
        present_mode: s("present_mode")?,
        gpu: s("gpu")?,
        cpu: s("cpu")?,
        os: s("os")?,
        spike: if allow_spike {
            Some(SpikeProbe {
                stall_threshold_ms: n("stall_threshold_ms")?,
                stall_frames: u("stall_frames")?,
                stall_frames_focused: u("stall_frames_focused")?,
                stall_frames_occluded: u("stall_frames_occluded")?,
                raw_frame_ms_max: n("raw_frame_ms_max")?,
                spike_frame_idx: u("spike_frame_idx")?,
                spike_focused: b("spike_focused")?,
                spike_occluded: b("spike_occluded")?,
                raw_frame_ms_p50: n("raw_frame_ms_p50")?,
                raw_frame_ms_p95: n("raw_frame_ms_p95")?,
                fps_raw_mean: n("fps_raw_mean")?,
                focused_ratio: n("focused_ratio")?,
                occluded_frames: u("occluded_frames")?,
                window_state_known: b("window_state_known")?,
            })
        } else {
            None
        },
    })
}

/// 读取报告文件里的**最后一行**（bench 是追加写；一次门禁跑取自己那行）。
pub fn parse_report_file(path: &Path) -> Result<BenchReport, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("读不到报告文件 {}: {e}", path.display()))?;
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| format!("报告文件是空的: {}", path.display()))?;
    parse_report(last)
}

/// 门禁判定结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateStatus {
    Pass,
    Fail,
    Skip,
}

impl GateStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GateStatus::Pass => "PASS",
            GateStatus::Fail => "FAIL",
            GateStatus::Skip => "SKIP",
        }
    }

    /// 状态 → 进程退出码（SKIP 有独立码 3，**不与 PASS 同码**）。
    pub fn exit_code(&self) -> i32 {
        match self {
            GateStatus::Pass => EXIT_PASS,
            GateStatus::Fail => EXIT_FAIL,
            GateStatus::Skip => EXIT_SKIP,
        }
    }
}

/// 门禁判定结论。
#[derive(Debug, Clone)]
pub struct GateOutcome {
    pub status: GateStatus,
    /// 判 FAIL/SKIP 的理由（人读，进报告也进摘要）。
    pub reasons: Vec<String>,
    /// 不影响判定的提示（指纹差异、后台负载提醒…）。
    pub notes: Vec<String>,
    pub report: Option<BenchReport>,
    /// 机型指纹与基线不一致（防「两机两数」告警位）。
    pub fingerprint_mismatch: bool,
}

impl GateOutcome {
    pub fn exit_code(&self) -> i32 {
        self.status.exit_code()
    }

    /// 机器腿：门禁摘要 JSONL 一行。
    pub fn summary_jsonl(&self, ts: &str) -> String {
        let (fps, gate, gpu, cpu, os, scene, tris) = match &self.report {
            Some(r) => (
                format!("{:.2}", r.fps_mean),
                format!("{:.0}", r.gate_fps),
                format!("\"{}\"", json_escape(&r.gpu)),
                format!("\"{}\"", json_escape(&r.cpu)),
                format!("\"{}\"", json_escape(&r.os)),
                json_escape(&r.scene),
                r.tris.to_string(),
            ),
            None => (
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
                "null".to_string(),
            ),
        };
        let reasons = self
            .reasons
            .iter()
            .map(|r| json_escape(r))
            .collect::<Vec<_>>()
            .join("|");
        let notes = self
            .notes
            .iter()
            .map(|r| json_escape(r))
            .collect::<Vec<_>>()
            .join("|");
        format!(
            concat!(
                "{{\"schema\":\"{schema}\",\"ts\":\"{ts}\",\"status\":\"{status}\",",
                "\"exit_code\":{exit},\"fps_mean\":{fps},\"gate_fps\":{gate},",
                "\"scene\":\"{scene}\",\"tris\":{tris},\"gpu\":{gpu},\"cpu\":{cpu},",
                "\"os\":{os},\"fingerprint_mismatch\":{mismatch},\"reasons\":\"{reasons}\",",
                "\"notes\":\"{notes}\"}}"
            ),
            schema = GATE_SCHEMA,
            ts = json_escape(ts),
            status = self.status.as_str(),
            exit = self.exit_code(),
            fps = fps,
            gate = gate,
            scene = scene,
            tris = tris,
            gpu = gpu,
            cpu = cpu,
            os = os,
            mismatch = self.fingerprint_mismatch,
            reasons = reasons,
            notes = notes,
        )
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// 门禁选项。
#[derive(Debug, Clone)]
pub struct GateOptions {
    /// `rgx-bench` 可执行文件路径（None ⇒ 依次找 env/同目录/`--build`）。
    pub bench_bin: Option<PathBuf>,
    /// 先构建 `rgx-bench`（一键复跑）。
    pub build: bool,
    pub tris: usize,
    pub scene: String,
    pub gltf: Option<PathBuf>,
    pub warmup_s: f64,
    pub measure_s: f64,
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
    pub gate_fps: f64,
    /// 无 GPU/软件渲染 ⇒ 判 FAIL（默认 SKIP）。
    pub require_gpu: bool,
    /// 软件渲染也算数（默认不）。
    pub allow_software: bool,
    /// 基线报告（JSONL）⇒ 比机型指纹。
    pub baseline: Option<PathBuf>,
    /// 只判定一份已有报告（不跑 bench）：归档报告重判 / 无显示机器上的复核。
    pub judge: Option<PathBuf>,
    /// 指纹不同也放过（默认不放行：两机两数 = 假绿来源）。
    pub allow_fingerprint_mismatch: bool,
    /// 本次报告落盘位置（None ⇒ 临时文件）。
    pub report_path: Option<PathBuf>,
    /// 门禁摘要 JSONL 落盘位置（追加）。
    pub json_out: Option<PathBuf>,
    /// 单趟超时（秒；0 = 不限）。
    pub timeout_s: f64,
}

impl Default for GateOptions {
    fn default() -> Self {
        Self {
            bench_bin: None,
            build: false,
            tris: crate::bench_core::BENCH_TRIS_DEFAULT,
            scene: "heightfield".to_string(),
            gltf: None,
            warmup_s: 3.0,
            measure_s: 10.0,
            width: 1200,
            height: 700,
            vsync: true,
            gate_fps: crate::TARGET_FPS as f64,
            require_gpu: false,
            allow_software: false,
            baseline: None,
            judge: None,
            allow_fingerprint_mismatch: false,
            report_path: None,
            json_out: None,
            timeout_s: 0.0,
        }
    }
}

fn parse_finite_seconds(flag: &str, raw: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|_| format!("FAIL {flag} needs seconds, got {raw}"))?;
    if !v.is_finite() {
        return Err(format!("FAIL {flag} must be finite, got {raw}"));
    }
    Ok(v)
}

/// 门禁参数解析（不含 argv[0]）。
pub fn parse_gate_args<I>(args: I) -> Result<GateOptions, String>
where
    I: IntoIterator<Item = String>,
{
    let mut o = GateOptions::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut need = |flag: &str| -> Result<String, String> {
            it.next()
                .ok_or_else(|| format!("FAIL {flag} needs a value"))
        };
        match a.as_str() {
            "--bench-bin" => o.bench_bin = Some(PathBuf::from(need("--bench-bin")?)),
            "--build" => o.build = true,
            "--tris" => {
                let raw = need("--tris")?;
                let v: usize = raw
                    .parse()
                    .map_err(|_| format!("FAIL --tris needs a positive integer, got {raw}"))?;
                if v == 0 {
                    return Err(format!("FAIL --tris must be > 0, got {raw}"));
                }
                o.tris = v;
            }
            "--scene" => o.scene = need("--scene")?,
            "--gltf" => o.gltf = Some(PathBuf::from(need("--gltf")?)),
            "--warmup" => {
                let raw = need("--warmup")?;
                let v = parse_finite_seconds("--warmup", &raw)?;
                if v < 0.0 {
                    return Err(format!("FAIL --warmup must be >= 0, got {raw}"));
                }
                o.warmup_s = v;
            }
            "--seconds" => {
                let raw = need("--seconds")?;
                let v = parse_finite_seconds("--seconds", &raw)?;
                if v <= 0.0 {
                    return Err(format!("FAIL --seconds must be > 0, got {raw}"));
                }
                o.measure_s = v;
            }
            "--size" => {
                let v = need("--size")?;
                let (w, h) = v
                    .split_once('x')
                    .ok_or_else(|| format!("FAIL --size needs WxH, e.g. 1200x700, got {v}"))?;
                let w: u32 = w
                    .parse()
                    .map_err(|_| format!("FAIL --size width must be a u32, got {w}"))?;
                let h: u32 = h
                    .parse()
                    .map_err(|_| format!("FAIL --size height must be a u32, got {h}"))?;
                if w == 0 || h == 0 {
                    return Err(format!("FAIL --size width/height must be > 0, got {v}"));
                }
                o.width = w;
                o.height = h;
            }
            "--gate" => {
                let raw = need("--gate")?;
                let v: f64 = raw
                    .parse()
                    .map_err(|_| format!("FAIL --gate needs fps, got {raw}"))?;
                if !v.is_finite() || v <= 0.0 {
                    return Err(format!("FAIL --gate must be finite and > 0, got {raw}"));
                }
                o.gate_fps = v;
            }
            "--no-vsync" => o.vsync = false,
            "--require-gpu" => o.require_gpu = true,
            "--allow-software" => o.allow_software = true,
            "--baseline" => o.baseline = Some(PathBuf::from(need("--baseline")?)),
            "--judge" => o.judge = Some(PathBuf::from(need("--judge")?)),
            "--allow-fingerprint-mismatch" => o.allow_fingerprint_mismatch = true,
            "--report-path" => o.report_path = Some(PathBuf::from(need("--report-path")?)),
            "--json" => o.json_out = Some(PathBuf::from(need("--json")?)),
            "--timeout" => {
                let raw = need("--timeout")?;
                let v = parse_finite_seconds("--timeout", &raw)?;
                if v < 0.0 {
                    return Err(format!("FAIL --timeout must be >= 0, got {raw}"));
                }
                o.timeout_s = v;
            }
            "-h" | "--help" => {
                return Err(usage());
            }
            other => return Err(format!("FAIL unknown arg {other}")),
        }
    }
    if o.tris == 0
        || !o.measure_s.is_finite()
        || o.measure_s <= 0.0
        || !o.warmup_s.is_finite()
        || o.warmup_s < 0.0
        || !o.gate_fps.is_finite()
        || o.gate_fps <= 0.0
        || !o.timeout_s.is_finite()
        || o.timeout_s < 0.0
    {
        return Err(
            "FAIL numeric args must be finite: --tris/--seconds/--gate positive, --warmup/--timeout non-negative"
                .to_string(),
        );
    }
    if !["heightfield", "links", "gltf-arm"].contains(&o.scene.as_str()) {
        return Err(format!(
            "FAIL --scene unknown {} (heightfield|links|gltf-arm)",
            o.scene
        ));
    }
    if o.scene == "gltf-arm" && o.gltf.is_none() {
        return Err("FAIL --scene gltf-arm 需要 --gltf <path>".to_string());
    }
    Ok(o)
}

/// 用法文本（`--help` 以退出码 2 结束，文本走 Err 通道）。
pub fn usage() -> String {
    "usage: rgx-bench-gate [--bench-bin PATH] [--build] [--tris N] \
     [--scene heightfield|links|gltf-arm] [--gltf PATH] [--warmup S] [--seconds S] \
     [--size WxH] [--gate FPS] [--no-vsync] [--require-gpu] [--allow-software] \
     [--baseline FILE] [--judge FILE] [--allow-fingerprint-mismatch] [--report-path PATH] \
     [--json PATH] [--timeout S]"
        .to_string()
}

/// 判定：把一份报告 + 基线指纹判成 PASS / FAIL / SKIP。
///
/// 规则（每条都对应 `docs/g23-bench.md` 的一行口径）：
/// 1. schema 不认 ⇒ FAIL（口径漂移，不许拿旧报告充数）；
/// 2. 零帧 ⇒ FAIL（没测到东西）；
/// 3. `fps_mean < gate` 或报告自带 verdict=FAIL ⇒ FAIL；
/// 4. GPU 是软件渲染器 ⇒ SKIP（默认）/ FAIL（`--require-gpu`）；
/// 5. GPU 未知 ⇒ SKIP（无指纹 ⇒ 防不了两机两数，数字不可采信）；
/// 6. 与基线指纹不同 ⇒ FAIL（默认）/ 仅告警（`--allow-fingerprint-mismatch`）。
fn check_finite_field(hard: &mut Vec<String>, name: &str, value: f64) {
    if !value.is_finite() {
        hard.push(format!("报告数值字段 {name} 非有限，判 FAIL: {value}"));
    }
}

pub fn evaluate(report: &BenchReport, opts: &GateOptions) -> GateOutcome {
    // 「真失败」与「环境测不出」分开：前者 FAIL，后者 SKIP（**SKIP ≠ PASS**）。
    let mut hard: Vec<String> = Vec::new();
    let mut env: Vec<String> = Vec::new();
    let mut notes = Vec::new();
    let mut mismatch = false;

    // 非有限数值会让 `<`/`==` 比较逃逸（NaN 比较恒 false）⇒ 必须显式判硬失败。
    check_finite_field(&mut hard, "warmup_s", report.warmup_s);
    check_finite_field(&mut hard, "measure_s", report.measure_s);
    check_finite_field(&mut hard, "fps_mean", report.fps_mean);
    check_finite_field(&mut hard, "frame_ms_p50", report.frame_ms_p50);
    check_finite_field(&mut hard, "frame_ms_p95", report.frame_ms_p95);
    check_finite_field(&mut hard, "frame_ms_max", report.frame_ms_max);
    check_finite_field(&mut hard, "gate_fps", report.gate_fps);
    check_finite_field(&mut hard, "opts.gate_fps", opts.gate_fps);
    if let Some(sp) = &report.spike {
        check_finite_field(&mut hard, "stall_threshold_ms", sp.stall_threshold_ms);
        check_finite_field(&mut hard, "raw_frame_ms_max", sp.raw_frame_ms_max);
        check_finite_field(&mut hard, "raw_frame_ms_p50", sp.raw_frame_ms_p50);
        check_finite_field(&mut hard, "raw_frame_ms_p95", sp.raw_frame_ms_p95);
        check_finite_field(&mut hard, "fps_raw_mean", sp.fps_raw_mean);
        check_finite_field(&mut hard, "focused_ratio", sp.focused_ratio);
    }

    if !SUPPORTED_SCHEMAS.contains(&report.schema.as_str()) {
        hard.push(format!(
            "报告 schema 不认: {}（期望 {REPORT_SCHEMA}，兼容 {REPORT_SCHEMA_V01}）",
            report.schema
        ));
    }
    if report.frames == 0 {
        hard.push("零帧：测量窗内没采到帧".to_string());
    }
    if report.fps_mean < opts.gate_fps {
        hard.push(format!(
            "fps_mean {:.2} < 门限 {:.0}",
            report.fps_mean, opts.gate_fps
        ));
    }
    if report.verdict != "PASS" {
        hard.push(format!("报告自带 verdict={}", report.verdict));
    }
    if report.gate_fps != opts.gate_fps {
        hard.push(format!(
            "报告门限 {:.0} 与本次门禁门限 {:.0} 不一致（口径漂移）",
            report.gate_fps, opts.gate_fps
        ));
    }

    // 软件渲染 / 无指纹 ⇒ 本机测不出 GPU 数字。
    let software = is_software_renderer(&report.gpu);
    let unknown_gpu = report.gpu.trim().is_empty() || report.gpu == "unknown";
    if software && !opts.allow_software {
        env.push(format!(
            "GPU 是软件渲染器（{}）：这不是显卡吞吐，不许当 G2.3 判据数",
            report.gpu
        ));
    }
    if unknown_gpu {
        env.push("GPU 指纹未知：无法确认是不是显卡渲染".to_string());
    }

    if let Some(sp) = &report.spike {
        notes.push(format!(
            "尖刺归因: raw_frame_ms_max={:.2}ms spike_frame_idx={} spike_focused={} spike_occluded={} stall_frames={} window_state_known={}",
            sp.raw_frame_ms_max,
            sp.spike_frame_idx,
            sp.spike_focused,
            sp.spike_occluded,
            sp.stall_frames,
            sp.window_state_known
        ));
    }

    // 机型指纹 vs 基线（防两机两数）。
    if let Some(base_path) = &opts.baseline {
        match parse_report_file(base_path) {
            Ok(base) => {
                let diff = fingerprint_diff(&base.fingerprint(), &report.fingerprint());
                if !diff.is_empty() {
                    mismatch = true;
                    let msg = format!("机型指纹与基线不同: {}", diff.join("; "));
                    if opts.allow_fingerprint_mismatch {
                        notes.push(format!("{msg}（--allow-fingerprint-mismatch 放行）"));
                    } else {
                        hard.push(format!("{msg}（两机两数 ⇒ 数字不可直接比）"));
                    }
                }
            }
            Err(e) => hard.push(format!("基线报告读不出来: {e}")),
        }
    }

    let status = if !hard.is_empty() {
        GateStatus::Fail
    } else if !env.is_empty() {
        // 测不出 GPU 数字：默认 SKIP；签收机（--require-gpu）判 FAIL。
        if opts.require_gpu {
            GateStatus::Fail
        } else {
            GateStatus::Skip
        }
    } else {
        GateStatus::Pass
    };

    let mut reasons = hard;
    reasons.extend(env);
    GateOutcome {
        status,
        reasons,
        notes,
        report: Some(report.clone()),
        fingerprint_mismatch: mismatch,
    }
}

/// 门禁执行器：定位/构建 `rgx-bench` → 跑一趟 → 读报告 → 判定。
pub fn run_gate(opts: &GateOptions) -> GateOutcome {
    // 只判定模式：读归档报告重判（无显示机器上复核历史数字用）。
    if let Some(path) = &opts.judge {
        return match parse_report_file(path) {
            Ok(report) => evaluate(&report, opts),
            Err(e) => GateOutcome {
                status: GateStatus::Fail,
                reasons: vec![e],
                notes: Vec::new(),
                report: None,
                fingerprint_mismatch: false,
            },
        };
    }

    let bin = match resolve_bench_bin(opts) {
        Ok(b) => b,
        Err(e) => {
            return GateOutcome {
                status: GateStatus::Fail,
                reasons: vec![e],
                notes: Vec::new(),
                report: None,
                fingerprint_mismatch: false,
            };
        }
    };

    let report_path = opts
        .report_path
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join("rgx-bench-gate-report.jsonl"));
    let _ = std::fs::remove_file(&report_path);

    let mut cmd = Command::new(&bin);
    cmd.arg("--tris")
        .arg(opts.tris.to_string())
        .arg("--warmup")
        .arg(opts.warmup_s.to_string())
        .arg("--seconds")
        .arg(opts.measure_s.to_string())
        .arg("--size")
        .arg(format!("{}x{}", opts.width, opts.height))
        .arg("--gate")
        .arg(opts.gate_fps.to_string())
        .arg("--scene")
        .arg(&opts.scene)
        .arg("--json")
        .arg(&report_path);
    if !opts.vsync {
        cmd.arg("--no-vsync");
    }
    if let Some(gltf) = &opts.gltf {
        cmd.arg("--gltf").arg(gltf);
    }

    // bench 的人读摘要直接透传到本进程 stdout/stderr（门禁现场可看）。
    cmd.stdout(std::process::Stdio::inherit());
    cmd.stderr(std::process::Stdio::inherit());
    let code = match spawn_and_wait(&mut cmd, opts.timeout_s) {
        Ok(c) => c,
        Err(e) => {
            return GateOutcome {
                status: GateStatus::Fail,
                reasons: vec![format!("跑 rgx-bench 失败: {e}")],
                notes: Vec::new(),
                report: None,
                fingerprint_mismatch: false,
            };
        }
    };

    // bench 退出码 2 = 环境错（无窗口/零帧）⇒ 本机测不出 ⇒ SKIP（不是 PASS）。
    if code == EXIT_USAGE && !report_path.exists() {
        let reason =
            "rgx-bench 退出码 2（环境错：开不出窗口/零帧）——本机测不出 GPU 数字".to_string();
        return GateOutcome {
            status: if opts.require_gpu {
                GateStatus::Fail
            } else {
                GateStatus::Skip
            },
            reasons: vec![reason],
            notes: Vec::new(),
            report: None,
            fingerprint_mismatch: false,
        };
    }

    let report = match parse_report_file(&report_path) {
        Ok(r) => r,
        Err(e) => {
            return GateOutcome {
                status: GateStatus::Fail,
                reasons: vec![format!("{e}（rgx-bench 退出码 {code}）")],
                notes: Vec::new(),
                report: None,
                fingerprint_mismatch: false,
            };
        }
    };

    let mut outcome = evaluate(&report, opts);
    if code == EXIT_FAIL && outcome.status == GateStatus::Pass {
        outcome.status = GateStatus::Fail;
        outcome
            .reasons
            .push("rgx-bench 退出码 1 但报告自评 PASS（不自洽，判 FAIL）".into());
    }
    outcome
}

/// 定位 `rgx-bench`：显式路径 > `RGX_BENCH_BIN` > 与本进程同目录 > 构建。
fn resolve_bench_bin(opts: &GateOptions) -> Result<PathBuf, String> {
    if let Some(p) = &opts.bench_bin {
        return if p.is_file() {
            Ok(p.clone())
        } else {
            Err(format!("--bench-bin 指定的文件不存在: {}", p.display()))
        };
    }
    if let Some(env) = std::env::var("RGX_BENCH_BIN")
        .ok()
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(env);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(format!("RGX_BENCH_BIN 指向的文件不存在: {}", p.display()))
        };
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let name = if cfg!(windows) {
            "rgx-bench.exe"
        } else {
            "rgx-bench"
        };
        let cand = dir.join(name);
        if cand.is_file() {
            return Ok(cand);
        }
    }
    if opts.build {
        return build_bench();
    }
    Err(
        "找不到 rgx-bench：用 --bench-bin <path>、RGX_BENCH_BIN 环境变量，或 --build 让门禁先构建 \
         （cargo build --release -p rgx-viz --features workbench --bin rgx-bench）"
            .to_string(),
    )
}

/// 构建 `rgx-bench`（workbench feature ⇒ Bevy 只进慢层）。
fn build_bench() -> Result<PathBuf, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let mut cmd = Command::new(cargo);
    cmd.args([
        "build",
        "--release",
        "-p",
        "rgx-viz",
        "--features",
        "workbench",
        "--bin",
        "rgx-bench",
    ]);
    let status = cmd
        .status()
        .map_err(|e| format!("跑 cargo 构建 rgx-bench 失败: {e}"))?;
    if !status.success() {
        return Err(
            "cargo build --release -p rgx-viz --features workbench --bin rgx-bench 失败".into(),
        );
    }
    // 构建产物目录：CARGO_TARGET_DIR > 仓内 target。
    let target = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("target"));
    let exe = if cfg!(windows) {
        "rgx-bench.exe"
    } else {
        "rgx-bench"
    };
    let p = target.join("release").join(exe);
    if p.is_file() {
        Ok(p)
    } else {
        Err(format!("构建成功但找不到产物: {}", p.display()))
    }
}

/// 起进程 + 等（可选超时；超时 ⇒ 杀掉并报 Err）。
fn spawn_and_wait(cmd: &mut Command, timeout_s: f64) -> Result<i32, String> {
    if !timeout_s.is_finite() {
        return Err(format!("timeout_s 非有限，拒绝执行: {timeout_s}"));
    }
    if timeout_s < 0.0 {
        return Err(format!("timeout_s 不得为负: {timeout_s}"));
    }
    // timeout_s == 0.0（含 -0.0）保持「不限时」语义；正数先校验可表示范围再起进程。
    let deadline = if timeout_s == 0.0 {
        None
    } else {
        let dur = std::time::Duration::try_from_secs_f64(timeout_s)
            .map_err(|_| format!("timeout_s 超出可表示范围: {timeout_s}"))?;
        let deadline = std::time::Instant::now()
            .checked_add(dur)
            .ok_or_else(|| format!("timeout_s 溢出截止时间: {timeout_s}"))?;
        Some(deadline)
    };
    let mut child = cmd.spawn().map_err(|e| format!("起不来 rgx-bench: {e}"))?;
    let Some(deadline) = deadline else {
        let st = child
            .wait()
            .map_err(|e| format!("等 rgx-bench 失败: {e}"))?;
        return Ok(st.code().unwrap_or(-1));
    };
    loop {
        match child
            .try_wait()
            .map_err(|e| format!("等 rgx-bench 失败: {e}"))?
        {
            Some(st) => return Ok(st.code().unwrap_or(-1)),
            None => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("rgx-bench 超时（{timeout_s}s）被杀掉"));
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_report(fps: f64, gpu: &str, verdict: &str) -> BenchReport {
        BenchReport {
            schema: REPORT_SCHEMA.to_string(),
            ts: "2026-12-20T00:00:00Z".to_string(),
            scene: "heightfield".to_string(),
            tris: 500_000,
            verts: 251_001,
            frames: 1198,
            warmup_s: 3.0,
            measure_s: 10.0,
            fps_mean: fps,
            frame_ms_p50: 8.3,
            frame_ms_p95: 10.5,
            frame_ms_max: 27.5,
            gate_fps: 30.0,
            verdict: verdict.to_string(),
            width: 1200,
            height: 700,
            vsync: true,
            present_mode: "Fifo".to_string(),
            gpu: gpu.to_string(),
            cpu: "i7".to_string(),
            os: "windows-x86_64".to_string(),
            spike: Some(SpikeProbe {
                stall_threshold_ms: crate::bench_core::DEFAULT_STALL_THRESHOLD_MS,
                stall_frames: 1,
                stall_frames_focused: 0,
                stall_frames_occluded: 1,
                raw_frame_ms_max: 480.0,
                spike_frame_idx: 7,
                spike_focused: false,
                spike_occluded: true,
                raw_frame_ms_p50: 8.3,
                raw_frame_ms_p95: 10.5,
                fps_raw_mean: fps,
                focused_ratio: 0.99,
                occluded_frames: 1,
                window_state_known: true,
            }),
        }
    }

    #[test]
    fn parses_and_accepts_legacy_v01_reports_without_spike_fields() {
        let v02 = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
        let mut v01 = v02.clone();
        v01.schema = REPORT_SCHEMA_V01.to_string();
        v01.spike = None;
        let line = v01.to_json_line();
        assert!(
            !line.contains("spike_frame_idx"),
            "v0.1 不带尖刺字段: {line}"
        );
        let got = parse_report(&line).expect("v0.1 旧报告仍须能解析");
        assert_eq!(got.schema, REPORT_SCHEMA_V01);
        assert!(got.spike.is_none());
        assert_eq!(got, v01);
        let out = evaluate(&got, &GateOptions::default());
        assert_eq!(
            out.status,
            GateStatus::Pass,
            "v0.1 不得因 schema 漂移判 FAIL: {:?}",
            out.reasons
        );

        // v0.2 缺尖刺字段 ⇒ 严格解析报错（口径漂移）
        let v02_line = v02.to_json_line();
        let missing = v02_line.replace("\"spike_frame_idx\":7,", "");
        assert!(parse_report(&missing).is_err(), "v0.2 缺字段必须报错");
    }

    #[test]
    fn parses_report_line_strictly() {
        let r = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
        let line = r.to_json_line();
        let got = parse_report(&line).expect("must parse");
        assert_eq!(got.fps_mean, 60.0);
        assert_eq!(got.tris, 500_000);
        assert_eq!(got.frames, 1198);
        assert!(got.vsync);
        assert_eq!(got.gpu, "NVIDIA RTX 4060");
        assert_eq!(got, r, "写出再读回必须逐字段相同");

        // 缺字段 ⇒ 报错（不许宽松解析）
        let broken = line.replace("\"frames\":1198,", "");
        assert!(parse_report(&broken).is_err(), "缺字段必须报错");
        // 非法 JSON ⇒ 报错
        assert!(parse_report("not json").is_err());
        // 顶层不是对象 ⇒ 报错
        assert!(parse_report("[1,2]").is_err());
    }

    #[test]
    fn evaluates_pass_fail_and_schema_drift() {
        let opts = GateOptions::default();
        let good = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
        assert_eq!(evaluate(&good, &opts).status, GateStatus::Pass);

        let slow = sample_report(29.9, "NVIDIA RTX 4060", "FAIL");
        let out = evaluate(&slow, &opts);
        assert_eq!(out.status, GateStatus::Fail);
        assert!(
            out.reasons.iter().any(|r| r.contains("fps_mean")),
            "{:?}",
            out.reasons
        );

        let mut drift = good.clone();
        drift.schema = "rgx/viz-bench/v0.0".to_string();
        assert_eq!(evaluate(&drift, &opts).status, GateStatus::Fail);

        let mut zero = good.clone();
        zero.frames = 0;
        assert_eq!(evaluate(&zero, &opts).status, GateStatus::Fail);
    }

    #[test]
    fn software_renderer_is_skip_not_pass() {
        let mut opts = GateOptions::default();
        let soft = sample_report(120.0, "llvmpipe (llvmpipe, Cpu)", "PASS");
        let out = evaluate(&soft, &opts);
        assert_eq!(out.status, GateStatus::Skip, "软件渲染不得判 PASS");
        assert_eq!(out.exit_code(), EXIT_SKIP);
        assert_ne!(out.exit_code(), EXIT_PASS, "SKIP 不能与 PASS 同码");

        opts.require_gpu = true;
        assert_eq!(evaluate(&soft, &opts).status, GateStatus::Fail);

        opts.require_gpu = false;
        opts.allow_software = true;
        assert_eq!(evaluate(&soft, &opts).status, GateStatus::Pass);
    }

    #[test]
    fn unknown_gpu_is_skip() {
        let opts = GateOptions::default();
        let unk = sample_report(120.0, "unknown", "PASS");
        let out = evaluate(&unk, &opts);
        assert_eq!(out.status, GateStatus::Skip);
        assert!(
            out.reasons.iter().any(|r| r.contains("指纹")),
            "{:?}",
            out.reasons
        );
    }

    #[test]
    fn fingerprint_mismatch_fails_by_default() {
        let dir = std::env::temp_dir().join("rgx-bench-gate-fp-test");
        std::fs::create_dir_all(&dir).unwrap();
        let base_path = dir.join("baseline.jsonl");
        let base = sample_report(60.0, "NVIDIA RTX A500", "PASS");
        std::fs::write(&base_path, format!("{}\n", base.to_json_line())).unwrap();

        let mut opts = GateOptions {
            baseline: Some(base_path.clone()),
            ..Default::default()
        };
        let other = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
        let out = evaluate(&other, &opts);
        assert_eq!(out.status, GateStatus::Fail, "两机两数必须挡住");
        assert!(out.fingerprint_mismatch);
        assert!(
            out.reasons.iter().any(|r| r.contains("指纹")),
            "{:?}",
            out.reasons
        );

        // 同机同卡 ⇒ 放行
        let same = sample_report(60.0, "NVIDIA RTX A500", "PASS");
        assert_eq!(evaluate(&same, &opts).status, GateStatus::Pass);

        // 显式放行 ⇒ 只告警
        opts.allow_fingerprint_mismatch = true;
        let out2 = evaluate(&other, &opts);
        assert_eq!(out2.status, GateStatus::Pass);
        assert!(out2.fingerprint_mismatch);
        assert!(!out2.notes.is_empty());
    }

    #[test]
    fn cli_args_parse_and_reject() {
        let ok = parse_gate_args(
            [
                "--tris",
                "1000",
                "--scene",
                "links",
                "--warmup",
                "1",
                "--seconds",
                "2",
                "--size",
                "800x600",
                "--gate",
                "45",
                "--no-vsync",
                "--require-gpu",
                "--baseline",
                "b.jsonl",
                "--json",
                "g.jsonl",
            ]
            .map(String::from),
        )
        .expect("valid args");
        assert_eq!(ok.tris, 1000);
        assert_eq!(ok.scene, "links");
        assert_eq!((ok.width, ok.height), (800, 600));
        assert_eq!(ok.gate_fps, 45.0);
        assert!(!ok.vsync);
        assert!(ok.require_gpu);
        assert_eq!(
            ok.baseline.as_deref(),
            Some(std::path::Path::new("b.jsonl"))
        );

        let bad: Vec<Vec<&str>> = vec![
            vec!["--tris", "0"],
            vec!["--tris", "x"],
            vec!["--seconds", "0"],
            vec!["--warmup", "-1"],
            vec!["--size", "bad"],
            vec!["--scene", "nope"],
            vec!["--scene", "gltf-arm"],
            vec!["--gate", "x"],
            vec!["--unknown"],
            vec!["--json"],
        ];
        for b in bad {
            assert!(
                parse_gate_args(b.iter().copied().map(String::from)).is_err(),
                "must reject {b:?}"
            );
        }
        let help = parse_gate_args(["--help".to_string()]).expect_err("--help → usage");
        assert!(help.starts_with("usage: rgx-bench-gate"), "{help}");
    }

    #[test]
    fn summary_jsonl_is_one_line_and_machine_readable() {
        let opts = GateOptions::default();
        let out = evaluate(&sample_report(60.0, "NVIDIA RTX 4060", "PASS"), &opts);
        let line = out.summary_jsonl("2026-12-20T00:00:00Z");
        assert_eq!(line.lines().count(), 1);
        let v: serde_json::Value = serde_json::from_str(&line).expect("legal json");
        assert_eq!(v["schema"], GATE_SCHEMA);
        assert_eq!(v["status"], "PASS");
        assert_eq!(v["exit_code"], 0);
        assert_eq!(v["fps_mean"], 60.0);
        assert_eq!(v["fingerprint_mismatch"], false);
    }

    /// 端到端（无显示）：用假 bench 脚本跑通「起进程 → 读报告 → 判定 → 退出码」。
    #[test]
    fn runs_against_a_fake_bench_and_maps_exit_codes() {
        let dir = std::env::temp_dir().join("rgx-bench-gate-fake");
        std::fs::create_dir_all(&dir).unwrap();
        let report = dir.join("report.jsonl");
        let _ = std::fs::remove_file(&report);
        let good = sample_report(60.0, "NVIDIA RTX 4060", "PASS");
        let json = good.to_json_line();
        let bin = write_fake_bench(&dir, &report, &json, 0);
        let mut opts = GateOptions {
            bench_bin: Some(bin),
            report_path: Some(report.clone()),
            ..Default::default()
        };
        let out = run_gate(&opts);
        assert_eq!(out.status, GateStatus::Pass, "{:?}", out.reasons);
        assert_eq!(out.exit_code(), 0);

        // fps 不达标 ⇒ FAIL（退出码 1）
        let bad = sample_report(12.0, "NVIDIA RTX 4060", "FAIL");
        let json = bad.to_json_line();
        let bin = write_fake_bench(&dir, &report, &json, 1);
        opts.bench_bin = Some(bin);
        let out = run_gate(&opts);
        assert_eq!(out.status, GateStatus::Fail);
        assert_eq!(out.exit_code(), 1);

        // 环境错（bench 退出码 2 且没写报告）⇒ SKIP（退出码 3，不是 PASS）
        let bin = write_fake_bench(&dir, &report, "", 2);
        opts.bench_bin = Some(bin);
        let out = run_gate(&opts);
        assert_eq!(out.status, GateStatus::Skip);
        assert_eq!(out.exit_code(), EXIT_SKIP);

        // 找不到 bench ⇒ FAIL（环境错，退出码 1；不是假绿）
        opts.bench_bin = Some(dir.join("does-not-exist"));
        let out = run_gate(&opts);
        assert_eq!(out.status, GateStatus::Fail);
        assert!(
            out.reasons.iter().any(|r| r.contains("不存在")),
            "{:?}",
            out.reasons
        );
    }

    /// 写一个假 bench（POSIX sh / Windows bat），把报告行写进给定路径。
    ///
    /// ⚠ Windows 批处理不能把 JSON（内含 `"`）直接放进 `if`/`echo` 行：cmd 的
    /// 引号解析会被打断（实测报「临时文件访问…」乱码错误）。⇒ 把 JSON 先写成
    /// 一个独立文件，批处理只做 `copy`。
    fn write_fake_bench(
        dir: &std::path::Path,
        report: &std::path::Path,
        json: &str,
        code: i32,
    ) -> PathBuf {
        if cfg!(windows) {
            let p = dir.join("fake-bench.cmd");
            let body = if json.is_empty() {
                format!("@echo off\r\nexit /b {code}\r\n", code = code)
            } else {
                let payload = dir.join("fake-payload.jsonl");
                std::fs::write(&payload, format!("{json}\n")).unwrap();
                format!(
                    "@echo off\r\ncopy /Y \"{payload}\" \"{report}\" >nul\r\nexit /b {code}\r\n",
                    payload = payload.display(),
                    report = report.display(),
                    code = code
                )
            };
            std::fs::write(&p, body).unwrap();
            p
        } else {
            let p = dir.join("fake-bench.sh");
            let body = if json.is_empty() {
                format!("#!/bin/sh\nexit {code}\n", code = code)
            } else {
                format!(
                    "#!/bin/sh\nprintf '%s\\n' '{json}' > '{path}'\nexit {code}\n",
                    json = json,
                    path = report.display(),
                    code = code
                )
            };
            std::fs::write(&p, body).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perm = std::fs::metadata(&p).unwrap().permissions();
                perm.set_mode(0o755);
                std::fs::set_permissions(&p, perm).unwrap();
            }
            p
        }
    }
}
