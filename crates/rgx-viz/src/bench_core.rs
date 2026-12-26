//! `rgx-bench` 的零 Bevy 契约层（issue #6 / N5 / W6）。
//!
//! 这里只放纯 Rust 的确定性场景生成、配置/CLI 解析、帧时统计、JSONL 报告与
//! 退出码映射：**不依赖 Bevy/workbench feature**，因此默认 `cargo test --workspace`
//! 会真实执行 N5 的 9 条契约测试（500k 高度场确定性计数、JSONL schema、退出码 0/1/2）。
//! Bevy 渲染循环住在 `bench.rs`（`workbench` feature），并通过
//! `pub use crate::bench_core::*;` 保持原 `rgx_viz::bench::*` 公开 API 不变。
//!
//! 测量口径真源 = `docs/g23-bench.md`（fps 定义、warmup、机型指纹缺一不可，
//! 防「两机两数」）。场景 = 程序生成的合成高度场（数据政策：合成夹具，不引
//! 外部资产；M2 glTF 工位场景落地后换真网格、口径不变）。

use crate::TARGET_FPS;

/// 默认场景规模：50 万三角形（判据原文）。
pub const BENCH_TRIS_DEFAULT: usize = 500_000;

/// 合成高度场网格：`(cells+1)²` 顶点、`2·cells²` 三角形。
///
/// 高度是确定性正弦组合（无 RNG、无外部资产）：两次调用逐位相同，
/// 同一场景任何机器可复现。Y 轴向上（Bevy 惯例），场地 [0,10]×[0,10]。
pub fn heightfield(cells: usize) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let n = cells + 1;
    let step = 10.0 / cells as f32;
    let mut pos = Vec::with_capacity(n * n);
    let mut nrm = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let x = i as f32 * step;
            let z = j as f32 * step;
            pos.push([x, height(x, z), z]);
            // 有限差分法线（解析高度场，步长=网格步长）
            let hx = (height(x + step, z) - height(x - step, z)) / (2.0 * step);
            let hz = (height(x, z + step) - height(x, z - step)) / (2.0 * step);
            let inv = 1.0 / (hx * hx + 1.0 + hz * hz).sqrt();
            nrm.push([-hx * inv, inv, -hz * inv]);
        }
    }
    let mut idx = Vec::with_capacity(cells * cells * 6);
    for j in 0..cells {
        for i in 0..cells {
            let a = (j * n + i) as u32;
            let b = a + 1;
            let c = a + n as u32;
            let d = c + 1;
            idx.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    (pos, nrm, idx)
}

fn height(x: f32, z: f32) -> f32 {
    0.6 * (0.8 * x).sin() * (0.7 * z).cos() + 0.25 * (1.9 * x + 1.3 * z).sin()
}

/// 场景类别（口径见 `docs/g23-bench.md` §二「场景」行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneKind {
    /// 平滑高度场（首切片基线场景）。
    Heightfield,
    /// 管件链：7 节密铺圆柱沿弧排布——**连杆形态的合成代理**（M2 同口径复测的
    /// 第二类场景；真工位 STL 三角汤落地后第三组数并排）。
    Links,
    /// glTF 合成连杆臂（M2 glTF 管线复测）：`synth_arm.glb`（7 节单位圆柱臂，
    /// 1 mesh × 7 nodes）按目标三角形数实例化 N 份——走 Bevy **真实 glTF 装载**
    /// 管线（解析→资产→GPU），不是内存里手搓 Mesh。
    GltfArm,
}

impl SceneKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SceneKind::Heightfield => "heightfield",
            SceneKind::Links => "links",
            SceneKind::GltfArm => "gltf-arm",
        }
    }
}

/// 合成臂夹具的每臂三角形数（= 240/mesh × 7 nodes，scripts/gen_synth_arm_gltf.py 生成）。
pub const SYNTH_ARM_TRIS: usize = 1680;

/// 合成臂夹具的每臂顶点数（= 127/节 × 7 nodes，同上生成器）。
pub const SYNTH_ARM_VERTS: usize = 889;

/// 按目标三角形数算实例份数（实际 = 份数 × [`SYNTH_ARM_TRIS`] ≥ 目标）。
pub fn copies_for_tris(tris: usize) -> usize {
    tris.div_ceil(SYNTH_ARM_TRIS).max(1)
}

/// 管件链场景：7 节圆柱（RADIAL=64 固定，高度段数按目标三角形数反推）。
/// 确定性：无 RNG，两次生成逐位同。每节三角形 = `2·RADIAL·H + 2·RADIAL`（侧+端盖）。
pub fn link_soup(tris: usize) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    const LINKS: usize = 7;
    const RADIAL: usize = 64;
    let per = tris.div_ceil(LINKS).max(2 * RADIAL + 2);
    let hseg = (per - 2 * RADIAL).div_ceil(2 * RADIAL).max(1);
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    // 弧形臂：轴从 +Y 起，每节绕 Z 转 28° 前进（美学无所谓，确定性才有所谓）
    let mut origin = [0.0f32, 0.0, 0.0];
    let mut axis = [0.0f32, 1.0, 0.0];
    for k in 0..LINKS {
        let radius = 0.35 + 0.02 * k as f32;
        push_cylinder(
            &mut pos, &mut nrm, &mut idx, origin, axis, radius, 1.6, RADIAL, hseg,
        );
        let (s, c) = (28.0f32.to_radians().sin(), 28.0f32.to_radians().cos());
        let na = [
            axis[0] * c - axis[1] * s,
            axis[0] * s + axis[1] * c,
            axis[2],
        ];
        origin = [
            origin[0] + axis[0] * 1.6,
            origin[1] + axis[1] * 1.6,
            origin[2] + axis[2] * 1.6,
        ];
        axis = na;
    }
    (pos, nrm, idx)
}

#[allow(clippy::too_many_arguments)]
fn push_cylinder(
    pos: &mut Vec<[f32; 3]>,
    nrm: &mut Vec<[f32; 3]>,
    idx: &mut Vec<u32>,
    origin: [f32; 3],
    axis: [f32; 3],
    radius: f32,
    length: f32,
    radial: usize,
    hseg: usize,
) {
    let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let a = [axis[0] / len, axis[1] / len, axis[2] / len];
    let refv = if a[1].abs() < 0.9 {
        [0.0f32, 1.0, 0.0]
    } else {
        [1.0f32, 0.0, 0.0]
    };
    let u = {
        let c = [
            a[1] * refv[2] - a[2] * refv[1],
            a[2] * refv[0] - a[0] * refv[2],
            a[0] * refv[1] - a[1] * refv[0],
        ];
        let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        [c[0] / l, c[1] / l, c[2] / l]
    };
    let v = [
        a[1] * u[2] - a[2] * u[1],
        a[2] * u[0] - a[0] * u[2],
        a[0] * u[1] - a[1] * u[0],
    ];
    let base = pos.len() as u32;
    for i in 0..=hseg {
        let t = i as f32 / hseg as f32;
        for j in 0..=radial {
            let th = (j as f32 / radial as f32) * std::f32::consts::TAU;
            let (c, s) = (th.cos(), th.sin());
            let dir = [
                u[0] * c + v[0] * s,
                u[1] * c + v[1] * s,
                u[2] * c + v[2] * s,
            ];
            pos.push([
                origin[0] + a[0] * length * t + dir[0] * radius,
                origin[1] + a[1] * length * t + dir[1] * radius,
                origin[2] + a[2] * length * t + dir[2] * radius,
            ]);
            nrm.push(dir);
        }
    }
    let stride = radial as u32 + 1;
    for i in 0..hseg as u32 {
        for j in 0..radial as u32 {
            let x0 = base + i * stride + j;
            idx.extend_from_slice(&[
                x0,
                x0 + stride,
                x0 + 1,
                x0 + 1,
                x0 + stride,
                x0 + stride + 1,
            ]);
        }
    }
    // 两端端盖（fan），法线 = ±轴向
    for (ring_i, sign) in [(0u32, -1.0f32), (hseg as u32, 1.0f32)] {
        let t = ring_i as f32 / hseg as f32;
        let ci = pos.len() as u32;
        pos.push([
            origin[0] + a[0] * length * t,
            origin[1] + a[1] * length * t,
            origin[2] + a[2] * length * t,
        ]);
        nrm.push([a[0] * sign, a[1] * sign, a[2] * sign]);
        let ring = base + ring_i * stride;
        for j in 0..radial as u32 {
            if sign > 0.0 {
                idx.extend_from_slice(&[ci, ring + j, ring + j + 1]);
            } else {
                idx.extend_from_slice(&[ci, ring + j + 1, ring + j]);
            }
        }
    }
}

/// 由目标三角形数反推 cells（实际数取 `2·cells²`，≥ 目标）。
pub fn cells_for_tris(tris: usize) -> usize {
    ((tris as f64 / 2.0).sqrt().ceil() as usize).max(1)
}

/// 报告 schema（写出方）。
///
/// v0.2 = 加尖刺归因字段（原始墙钟帧时 + 停顿归因 + 窗口焦点/遮挡）。
/// v0.1 = 加字段之前的旧报告（`rgx-bench-gate` 仍认，见 `bench_gate`）。
pub const REPORT_SCHEMA: &str = "rgx/viz-bench/v0.2";

/// 停顿判定阈值（毫秒）：原始墙钟单帧时长超过它算一次「停顿」。
pub const DEFAULT_STALL_THRESHOLD_MS: f64 = 100.0;

/// 尖刺归因（issue #6 G2.3 待办 1）：单帧停顿的**真值** + 当时的窗口状态。
///
/// **为什么必须另测一遍**（2026-12-20 实测归因）：Bevy 的 `Time<Virtual>` 把每帧
/// delta 按 `max_delta`（默认 **250ms**）截断 ⇒ 报告里 `frame_ms_max` 恒为
/// `250.00` 时，那是**测量上限**，不是实测停顿长度（本机五跑恒定 250.00 即此因）。
/// 本结构改用**原始墙钟**（Bevy `Time<Real>`）重测每帧时长 ⇒ 停顿真值不被截断，
/// 并记下停顿发生时窗口是否聚焦/被遮挡 ⇒ 尖刺归因有判据（不是推测）。
#[derive(Debug, Clone, PartialEq)]
pub struct SpikeProbe {
    /// 停顿判定阈值（毫秒，原始墙钟 delta 超过它算一次「停顿」）。
    pub stall_threshold_ms: f64,
    /// 停顿帧数（原始墙钟 delta > 阈值）。
    pub stall_frames: u64,
    /// 停顿帧中「窗口有焦点」的帧数。
    pub stall_frames_focused: u64,
    /// 停顿帧中「窗口被遮挡」的帧数。
    pub stall_frames_occluded: u64,
    /// 原始墙钟的最大单帧时长（毫秒，**不被 250ms 上限截断**）。
    pub raw_frame_ms_max: f64,
    /// 原始最大帧在测量窗内的序号（0 基）。
    pub spike_frame_idx: u64,
    /// 该帧窗口是否有焦点（窗口状态未知时恒 false）。
    pub spike_focused: bool,
    /// 该帧窗口是否被遮挡（窗口状态未知时恒 false）。
    pub spike_occluded: bool,
    /// 原始墙钟 p50 / p95（毫秒）。
    pub raw_frame_ms_p50: f64,
    pub raw_frame_ms_p95: f64,
    /// 原始墙钟 fps（帧数 ÷ 原始墙钟总时长）——不被 250ms 截断污染的那一版。
    pub fps_raw_mean: f64,
    /// 测量窗内「有焦点」帧占比（0..=1；窗口状态未知时 0）。
    pub focused_ratio: f64,
    /// 测量窗内「被遮挡」帧数（窗口状态未知时 0）。
    pub occluded_frames: u64,
    /// 窗口状态是否取到真值（false = 非 Windows / 找不到窗口 ⇒ 焦点/遮挡字段未知）。
    pub window_state_known: bool,
}

impl Default for SpikeProbe {
    fn default() -> Self {
        Self {
            stall_threshold_ms: DEFAULT_STALL_THRESHOLD_MS,
            stall_frames: 0,
            stall_frames_focused: 0,
            stall_frames_occluded: 0,
            raw_frame_ms_max: 0.0,
            spike_frame_idx: 0,
            spike_focused: false,
            spike_occluded: false,
            raw_frame_ms_p50: 0.0,
            raw_frame_ms_p95: 0.0,
            fps_raw_mean: 0.0,
            focused_ratio: 0.0,
            occluded_frames: 0,
            window_state_known: false,
        }
    }
}

/// 由**原始墙钟**逐帧时长 + 每帧窗口状态汇总尖刺归因（纯函数，无 Bevy ⇒ 可单测）。
///
/// `focused` / `occluded` 与 `raw_ms` 同序（短了按 false 补齐）；
/// `window_state_known=false`（非 Windows / 找不到窗口）时焦点/遮挡类字段恒为
/// 0/false，并在报告里显式标「未知」——不许拿 false 当「没被遮挡」。
pub fn summarize_spike(
    raw_ms: &[f64],
    focused: &[bool],
    occluded: &[bool],
    window_state_known: bool,
) -> SpikeProbe {
    let n = raw_ms.len();
    if n == 0 {
        return SpikeProbe::default();
    }
    let mut sorted = raw_ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let sum: f64 = sorted.iter().sum();
    let elapsed_s = sum / 1000.0;
    let raw_max = sorted[n - 1];
    let idx = raw_ms.iter().position(|v| *v == raw_max).unwrap_or(0);

    let mut stall_frames = 0u64;
    let mut stall_focused = 0u64;
    let mut stall_occluded = 0u64;
    let mut focused_count = 0u64;
    let mut occluded_count = 0u64;
    for (i, &raw) in raw_ms.iter().enumerate() {
        let f = window_state_known && focused.get(i).copied().unwrap_or(false);
        let o = window_state_known && occluded.get(i).copied().unwrap_or(false);
        if f {
            focused_count += 1;
        }
        if o {
            occluded_count += 1;
        }
        if raw > DEFAULT_STALL_THRESHOLD_MS {
            stall_frames += 1;
            if f {
                stall_focused += 1;
            }
            if o {
                stall_occluded += 1;
            }
        }
    }
    SpikeProbe {
        stall_threshold_ms: DEFAULT_STALL_THRESHOLD_MS,
        stall_frames,
        stall_frames_focused: stall_focused,
        stall_frames_occluded: stall_occluded,
        raw_frame_ms_max: raw_max,
        spike_frame_idx: idx as u64,
        spike_focused: window_state_known && focused.get(idx).copied().unwrap_or(false),
        spike_occluded: window_state_known && occluded.get(idx).copied().unwrap_or(false),
        raw_frame_ms_p50: percentile(&sorted, 0.50),
        raw_frame_ms_p95: percentile(&sorted, 0.95),
        fps_raw_mean: if elapsed_s > 0.0 {
            n as f64 / elapsed_s
        } else {
            0.0
        },
        focused_ratio: focused_count as f64 / n as f64,
        occluded_frames: occluded_count,
        window_state_known,
    }
}

/// 稳态段帧时统计。`frame_ms` 为逐帧 delta（毫秒），不含 warmup。
#[derive(Debug, Clone, PartialEq)]
pub struct BenchStats {
    pub frames: u64,
    pub elapsed_s: f64,
    /// fps = 帧数 / 实测时长（不是 1000/平均帧时的倒数游戏）。
    pub fps_mean: f64,
    pub frame_ms_p50: f64,
    pub frame_ms_p95: f64,
    pub frame_ms_max: f64,
}

pub fn compute_stats(frame_ms: &[f64]) -> BenchStats {
    assert!(!frame_ms.is_empty(), "compute_stats on empty sample");
    let mut sorted = frame_ms.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let sum: f64 = sorted.iter().sum();
    let elapsed_s = sum / 1000.0;
    BenchStats {
        frames: sorted.len() as u64,
        elapsed_s,
        fps_mean: sorted.len() as f64 / elapsed_s,
        frame_ms_p50: percentile(&sorted, 0.50),
        frame_ms_p95: percentile(&sorted, 0.95),
        frame_ms_max: sorted[sorted.len() - 1],
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// bench 配置（bin 层解析 CLI 后填入）。
#[derive(Debug, Clone)]
pub struct BenchConfig {
    /// 目标三角形数（实际 ≥ 目标：高度场 `2·cells²`，管件链逐节反推）。
    pub tris: usize,
    /// 场景类别（见 [`SceneKind`]）。
    pub scene: SceneKind,
    /// glTF 场景文件路径（`GltfArm` 用）。
    pub gltf: Option<std::path::PathBuf>,
    pub warmup_s: f64,
    pub measure_s: f64,
    pub width: u32,
    pub height: u32,
    /// true = 垂直同步（Fifo，用户实际体验口径）；false = 不封顶（Raw 吞吐口径）。
    pub vsync: bool,
    pub gate_fps: f64,
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self {
            tris: BENCH_TRIS_DEFAULT,
            scene: SceneKind::Heightfield,
            gltf: None,
            warmup_s: 3.0,
            measure_s: 10.0,
            width: 1200,
            height: 700,
            vsync: true,
            gate_fps: TARGET_FPS as f64,
        }
    }
}

/// 退出码契约（docs/g23-bench.md）：0 = PASS、1 = FAIL、2 = 用法/环境错误。
pub const EXIT_PASS: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

/// `rgx-bench` 命令行解析结果（窗口启动前的纯参数契约）。
#[derive(Debug, Clone)]
pub struct CliArgs {
    pub cfg: BenchConfig,
    pub json_out: Option<String>,
}

/// 解析 `rgx-bench` 参数（不含 argv[0]）。用法错/未知参数/非法数值返回 `Err`，
/// 由 bin 打印并映射到 [`EXIT_USAGE`]（`--help` 同样以 2 退出，文本在 `Err`）。
pub fn parse_cli_args<I>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = String>,
{
    let mut cfg = BenchConfig::default();
    let mut json_out: Option<String> = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut need = |flag: &str| -> Result<String, String> {
            it.next()
                .ok_or_else(|| format!("FAIL {flag} needs a value"))
        };
        match a.as_str() {
            "--tris" => {
                cfg.tris = need("--tris")?
                    .parse()
                    .map_err(|_| "FAIL --tris needs an integer".to_string())?;
            }
            "--warmup" => {
                cfg.warmup_s = need("--warmup")?
                    .parse()
                    .map_err(|_| "FAIL --warmup needs seconds".to_string())?;
            }
            "--seconds" => {
                cfg.measure_s = need("--seconds")?
                    .parse()
                    .map_err(|_| "FAIL --seconds needs seconds".to_string())?;
            }
            "--size" => {
                let v = need("--size")?;
                let (w, h) = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or_else(|| "FAIL --size needs WxH, e.g. 1200x700".to_string())?;
                cfg.width = w;
                cfg.height = h;
            }
            "--gate" => {
                cfg.gate_fps = need("--gate")?
                    .parse()
                    .map_err(|_| "FAIL --gate needs fps".to_string())?;
            }
            "--scene" => {
                cfg.scene = match need("--scene")?.as_str() {
                    "heightfield" => SceneKind::Heightfield,
                    "links" => SceneKind::Links,
                    "gltf-arm" => SceneKind::GltfArm,
                    other => {
                        return Err(format!(
                            "FAIL --scene unknown {other} (heightfield|links|gltf-arm)"
                        ));
                    }
                };
            }
            "--gltf" => {
                cfg.gltf = Some(need("--gltf")?.into());
            }
            "--no-vsync" => cfg.vsync = false,
            "--json" => json_out = Some(need("--json")?),
            "-h" | "--help" => {
                return Err(
                    "usage: rgx-bench [--tris N] [--scene heightfield|links|gltf-arm] [--gltf <path>] [--warmup S] [--seconds S] [--size WxH] [--gate FPS] [--no-vsync] [--json OUT.jsonl]"
                        .to_string(),
                );
            }
            other => return Err(format!("FAIL unknown arg {other}")),
        }
    }
    if cfg.tris == 0 {
        return Err("FAIL --tris must be positive".to_string());
    }
    // NaN/Inf 会让后续 `measure_s * 1000.0` 变 NaN ⇒ 测量循环 `measured_ms >= NaN`
    // 恒 false 永不结束；`<= / <` 对 NaN 恒 false 也会静默放行。故必须显式要求有限。
    if !cfg.measure_s.is_finite() || cfg.measure_s <= 0.0 {
        return Err(format!(
            "FAIL --seconds must be finite and positive (got {})",
            cfg.measure_s
        ));
    }
    if !cfg.warmup_s.is_finite() || cfg.warmup_s < 0.0 {
        return Err(format!(
            "FAIL --warmup must be finite and non-negative (got {})",
            cfg.warmup_s
        ));
    }
    if !cfg.gate_fps.is_finite() {
        return Err(format!("FAIL --gate must be finite (got {})", cfg.gate_fps));
    }
    if cfg.scene == SceneKind::GltfArm {
        match &cfg.gltf {
            None => {
                return Err(
                    "FAIL --scene gltf-arm 需要 --gltf <path>（合成夹具：tests/fixtures/synth_arm.glb）"
                        .to_string(),
                );
            }
            Some(p) if !p.exists() => {
                return Err(format!("FAIL --gltf 文件不存在: {}", p.display()));
            }
            _ => {}
        }
    }
    Ok(CliArgs { cfg, json_out })
}

/// 一趟 bench 的完整结果（报告字段的内存形态）。
#[derive(Debug, Clone)]
pub struct BenchOutcome {
    pub stats: BenchStats,
    pub tris: usize,
    pub verts: usize,
    pub cfg: BenchConfig,
    /// 渲染真正在用的 GPU（Bevy `RenderAdapterInfo`，非 WMI 第一块——
    /// 远程桌面/虚拟显示驱动会霸占 WMI 首位，2026-11-27 实测抓错成 OrayIddDriver）。
    pub gpu: String,
    /// 尖刺归因（原始墙钟真值 + 窗口焦点/遮挡状态）。
    pub spike: SpikeProbe,
}

/// 判定：稳态 fps ≥ 门限 → PASS。
pub fn verdict(out: &BenchOutcome) -> bool {
    out.stats.fps_mean >= out.cfg.gate_fps
}

/// 判定 → 进程退出码（0 PASS / 1 FAIL；用法/环境错固定在 [`EXIT_USAGE`]）。
pub fn exit_code_for_outcome(out: &BenchOutcome) -> i32 {
    if verdict(out) { EXIT_PASS } else { EXIT_FAIL }
}

/// JSONL 一行（agent 腿）。手工格式化——报告是扁平标量表，不引序列化依赖。
/// `gpu` 取 [`BenchOutcome::gpu`]（渲染实际适配器）。
///
/// schema `rgx/viz-bench/v0.2`：在 v0.1 字段后追加尖刺归因字段（原始墙钟
/// 帧时 + 停顿帧数/焦点遮挡 + 尖刺帧序号）。`rgx-bench-gate` 同时认 v0.1/v0.2。
pub fn report_jsonl(out: &BenchOutcome, cpu: &str) -> String {
    let c = &out.cfg;
    let sp = &out.spike;
    format!(
        concat!(
            "{{\"schema\":\"{schema}\",\"ts\":\"{ts}\",",
            "\"scene\":\"{scene}\",\"tris\":{tris},\"verts\":{verts},\"frames\":{frames},",
            "\"warmup_s\":{warmup:.1},\"measure_s\":{measure:.1},",
            "\"fps_mean\":{fps:.2},\"frame_ms_p50\":{p50:.2},\"frame_ms_p95\":{p95:.2},",
            "\"frame_ms_max\":{max:.2},\"gate_fps\":{gate:.0},\"verdict\":\"{verdict}\",",
            "\"width\":{w},\"height\":{h},\"vsync\":{vsync},\"present_mode\":\"{pm}\",",
            "\"gpu\":\"{gpu}\",\"cpu\":\"{cpu}\",\"os\":\"{os}\",",
            "\"stall_threshold_ms\":{stall_thr:.2},\"stall_frames\":{stall_frames},",
            "\"stall_frames_focused\":{stall_focused},\"stall_frames_occluded\":{stall_occluded},",
            "\"raw_frame_ms_max\":{raw_max:.2},\"raw_frame_ms_p50\":{raw_p50:.2},",
            "\"raw_frame_ms_p95\":{raw_p95:.2},\"fps_raw_mean\":{fps_raw:.2},",
            "\"spike_frame_idx\":{spike_idx},\"spike_focused\":{spike_focused},",
            "\"spike_occluded\":{spike_occluded},\"focused_ratio\":{focused_ratio:.4},",
            "\"occluded_frames\":{occluded_frames},\"window_state_known\":{ws_known}}}"
        ),
        schema = REPORT_SCHEMA,
        ts = chrono_like_ts(),
        scene = out.cfg.scene.as_str(),
        tris = out.tris,
        verts = out.verts,
        frames = out.stats.frames,
        warmup = c.warmup_s,
        measure = c.measure_s,
        fps = out.stats.fps_mean,
        p50 = out.stats.frame_ms_p50,
        p95 = out.stats.frame_ms_p95,
        max = out.stats.frame_ms_max,
        gate = c.gate_fps,
        verdict = if verdict(out) { "PASS" } else { "FAIL" },
        w = c.width,
        h = c.height,
        vsync = c.vsync,
        pm = if c.vsync { "Fifo" } else { "Immediate" },
        gpu = json_escape(&out.gpu),
        cpu = json_escape(cpu),
        os = json_escape(&format!(
            "{}-{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )),
        stall_thr = sp.stall_threshold_ms,
        stall_frames = sp.stall_frames,
        stall_focused = sp.stall_frames_focused,
        stall_occluded = sp.stall_frames_occluded,
        raw_max = sp.raw_frame_ms_max,
        raw_p50 = sp.raw_frame_ms_p50,
        raw_p95 = sp.raw_frame_ms_p95,
        fps_raw = sp.fps_raw_mean,
        spike_idx = sp.spike_frame_idx,
        spike_focused = sp.spike_focused,
        spike_occluded = sp.spike_occluded,
        focused_ratio = sp.focused_ratio,
        occluded_frames = sp.occluded_frames,
        ws_known = sp.window_state_known,
    )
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

/// UTC 时间戳（RFC3339 秒精度）。不引时间依赖：Windows 用 PowerShell，
/// 其他平台退回 epoch 秒——报告里只是指纹字段，不影响判定。
fn chrono_like_ts() -> String {
    #[cfg(target_os = "windows")]
    {
        let got = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')",
            ])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(s) = got {
            return s;
        }
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("epoch:{secs}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heightfield_hits_half_million_tris() {
        let cells = cells_for_tris(BENCH_TRIS_DEFAULT);
        let (pos, nrm, idx) = heightfield(cells);
        assert_eq!(idx.len() / 3, 2 * cells * cells, "三角形数 = 2·cells²");
        assert!(idx.len() / 3 >= BENCH_TRIS_DEFAULT, "实际数必须 ≥ 判据目标");
        assert_eq!(pos.len(), (cells + 1) * (cells + 1));
        assert_eq!(nrm.len(), pos.len());
    }

    #[test]
    fn link_soup_hits_target_and_is_deterministic() {
        let (p1, n1, i1) = link_soup(500_000);
        let (p2, n2, i2) = link_soup(500_000);
        assert_eq!(p1, p2, "两次生成必须逐位相同（确定性场景）");
        assert_eq!(n1, n2);
        assert_eq!(i1, i2);
        assert!(i1.len() / 3 >= 500_000, "实际三角形数必须 ≥ 目标");
        assert_eq!(p1.len(), n1.len());
        for n in n1.iter().step_by(97) {
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((l - 1.0).abs() < 1e-4, "法线必须单位长，got {l}");
        }
    }

    #[test]
    fn heightfield_normals_are_unit_and_deterministic() {
        let (pos_a, nrm_a, idx_a) = heightfield(8);
        let (pos_b, nrm_b, idx_b) = heightfield(8);
        assert_eq!(pos_a, pos_b, "两次生成必须逐位相同（确定性场景）");
        assert_eq!(idx_a, idx_b);
        for n in &nrm_a {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-4, "法线必须单位长，got {len}");
        }
        assert_eq!(nrm_a, nrm_b);
    }

    #[test]
    fn summarize_spike_records_raw_unclamped_max_and_window_state() {
        // 100 帧：第 7 帧 480ms（超 Bevy Time<Virtual> 250ms 上限），其余 4ms
        let mut raw = vec![4.0; 100];
        raw[7] = 480.0;
        let mut focused = vec![true; 100];
        let mut occluded = vec![false; 100];
        focused[7] = false;
        occluded[7] = true;
        let sp = summarize_spike(&raw, &focused, &occluded, true);
        assert_eq!(sp.stall_frames, 1);
        assert_eq!(sp.stall_frames_occluded, 1);
        assert_eq!(sp.stall_frames_focused, 0);
        assert_eq!(sp.spike_frame_idx, 7);
        assert!(!sp.spike_focused);
        assert!(sp.spike_occluded);
        assert!(
            (sp.raw_frame_ms_max - 480.0).abs() < 1e-9,
            "原始墙钟不得被 250ms 截断: {}",
            sp.raw_frame_ms_max
        );
        assert!(sp.fps_raw_mean > 0.0);
        assert!(sp.window_state_known);
        assert!((sp.focused_ratio - 0.99).abs() < 1e-9);
        assert_eq!(sp.occluded_frames, 1);

        // 窗口状态未知：焦点/遮挡不得被当成「没遮挡」
        let sp_unknown = summarize_spike(&raw, &focused, &occluded, false);
        assert!(!sp_unknown.window_state_known);
        assert_eq!(sp_unknown.stall_frames, 1, "停顿帧数仍要统计");
        assert_eq!(sp_unknown.stall_frames_occluded, 0);
        assert!(!sp_unknown.spike_occluded);
        assert!(!sp_unknown.spike_focused);
        assert_eq!(sp_unknown.focused_ratio, 0.0);
        assert_eq!(sp_unknown.occluded_frames, 0);

        // 空样本 → 默认值（不 panic）
        assert_eq!(summarize_spike(&[], &[], &[], true), SpikeProbe::default());
    }

    #[test]
    fn compute_stats_percentiles_and_fps() {
        // 10 帧 × 10ms + 1 帧 × 20ms：elapsed=0.12s，fps=11/0.12
        let mut frames = vec![10.0; 10];
        frames.push(20.0);
        let s = compute_stats(&frames);
        assert_eq!(s.frames, 11);
        assert!((s.elapsed_s - 0.12).abs() < 1e-9);
        assert!((s.fps_mean - 11.0 / 0.12).abs() < 1e-6);
        assert!((s.frame_ms_p50 - 10.0).abs() < 1e-9);
        assert!((s.frame_ms_max - 20.0).abs() < 1e-9);
        assert!((s.frame_ms_p95 - 20.0).abs() < 1e-9);
    }

    #[test]
    fn verdict_gates_on_mean_fps() {
        let mk = |fps: f64| {
            // fps = frames/elapsed；用 n 帧 × dt 造目标 fps
            let dt = 1000.0 / fps;
            let out_frames = vec![dt; fps as usize * 2];
            let cfg = BenchConfig {
                gate_fps: 30.0,
                ..Default::default()
            };
            let stats = compute_stats(&out_frames);
            BenchOutcome {
                stats,
                tris: 0,
                verts: 0,
                cfg,
                gpu: String::new(),
                spike: SpikeProbe::default(),
            }
        };
        assert!(verdict(&mk(59.9)));
        assert!(!verdict(&mk(29.9)));
    }

    #[test]
    fn report_jsonl_is_single_line_json() {
        let cfg = BenchConfig::default();
        let out = BenchOutcome {
            stats: compute_stats(&[16.7, 16.8, 16.6]),
            tris: 500_000,
            verts: 251_001,
            cfg,
            gpu: "GPU \"X\"\\Y".to_string(),
            spike: SpikeProbe::default(),
        };
        let line = report_jsonl(&out, "CPU");
        assert!(!line.contains('\n'));
        assert!(line.contains(&format!("\"schema\":\"{REPORT_SCHEMA}\"")));
        assert!(line.contains("GPU \\\"X\\\"\\\\Y"), "转义必须正确: {line}");
    }

    #[test]
    fn heightfield_500k_is_counted_and_bit_identical() {
        let cells = cells_for_tris(BENCH_TRIS_DEFAULT);
        assert_eq!(cells, 500, "500k 目标对应 500×500 格");
        let (pos_a, nrm_a, idx_a) = heightfield(cells);
        let (pos_b, nrm_b, idx_b) = heightfield(cells);
        assert_eq!(idx_a.len() / 3, 500_000, "精确 500,000 三角形");
        assert_eq!(idx_a.len(), 3 * BENCH_TRIS_DEFAULT);
        assert_eq!(pos_a.len(), 501 * 501);
        assert_eq!(nrm_a.len(), pos_a.len());
        assert!(pos_a == pos_b, "500k 高度场两次生成必须逐位相同");
        assert!(nrm_a == nrm_b, "500k 高度场法线两次生成必须逐位相同");
        assert!(idx_a == idx_b, "500k 高度场索引两次生成必须逐位相同");
        assert!(
            pos_a
                .iter()
                .chain(nrm_a.iter())
                .all(|v| v.iter().all(|x| x.is_finite())),
            "位置/法线必须全部有限"
        );
        let max_idx = idx_a.iter().copied().max().unwrap_or(0) as usize;
        assert!(
            max_idx < pos_a.len(),
            "索引越界: {max_idx} >= {}",
            pos_a.len()
        );
    }

    #[test]
    fn report_jsonl_schema_has_all_required_fields_and_verdict_values() {
        let required = [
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
            // v0.2 尖刺归因字段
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
        let cases = [
            (true, 60.0, "PASS", "Fifo"),
            (false, 20.0, "FAIL", "Immediate"),
        ];
        for (vsync, fps, expected_verdict, expected_pm) in cases {
            let cfg = BenchConfig {
                tris: 500_000,
                scene: SceneKind::Links,
                warmup_s: 1.0,
                measure_s: 2.0,
                width: 800,
                height: 600,
                vsync,
                gate_fps: 30.0,
                ..Default::default()
            };
            let frame_ms = vec![1000.0 / fps; 10];
            let out = BenchOutcome {
                stats: compute_stats(&frame_ms),
                tris: 500_000,
                verts: 251_001,
                cfg,
                gpu: "gpu-\"quoted\"".to_string(),
                spike: summarize_spike(&[1000.0 / fps; 10], &[true; 10], &[false; 10], true),
            };
            let line = report_jsonl(&out, "cpu-X");
            assert_eq!(line.lines().count(), 1, "JSONL 必须单行: {line}");
            let v: serde_json::Value = serde_json::from_str(&line).expect("必须是合法 JSON");
            let obj = v.as_object().expect("顶层必须是对象");
            assert_eq!(obj.len(), required.len(), "字段集合不漂移: {line}");
            for key in required {
                assert!(obj.contains_key(key), "缺 schema 字段 {key}: {line}");
            }
            assert_eq!(obj["schema"], REPORT_SCHEMA);
            assert!(!obj["ts"].as_str().unwrap_or("").is_empty());
            assert_eq!(obj["scene"], "links");
            assert_eq!(obj["tris"], 500_000);
            assert_eq!(obj["verts"], 251_001);
            assert_eq!(obj["frames"], 10);
            assert_eq!(obj["gate_fps"], 30.0);
            assert_eq!(obj["verdict"], expected_verdict);
            assert_eq!(obj["width"], 800);
            assert_eq!(obj["height"], 600);
            assert_eq!(obj["vsync"], vsync);
            assert_eq!(obj["present_mode"], expected_pm);
            assert_eq!(obj["gpu"], "gpu-\"quoted\"");
            assert_eq!(obj["cpu"], "cpu-X");
            assert!(obj["fps_mean"].as_f64().unwrap() > 0.0);
            assert!(obj["frame_ms_p50"].is_number());
            assert!(obj["frame_ms_p95"].is_number());
            assert!(obj["frame_ms_max"].is_number());
        }
    }

    #[test]
    fn cli_exit_codes_are_pass_fail_and_usage_error() {
        assert_eq!(EXIT_PASS, 0);
        assert_eq!(EXIT_FAIL, 1);
        assert_eq!(EXIT_USAGE, 2);

        let mk = |fps: f64| {
            let dt = 1000.0 / fps;
            BenchOutcome {
                stats: compute_stats(&[dt; 10]),
                tris: 500_000,
                verts: 251_001,
                cfg: BenchConfig {
                    gate_fps: 30.0,
                    ..Default::default()
                },
                gpu: "gpu".to_string(),
                spike: SpikeProbe::default(),
            }
        };
        assert_eq!(exit_code_for_outcome(&mk(60.0)), EXIT_PASS);
        assert_eq!(exit_code_for_outcome(&mk(20.0)), EXIT_FAIL);

        let ok = parse_cli_args(
            [
                "--tris",
                "1000",
                "--warmup",
                "0.5",
                "--seconds",
                "2",
                "--size",
                "800x600",
                "--gate",
                "45",
                "--no-vsync",
                "--json",
                "bench.jsonl",
            ]
            .map(String::from),
        )
        .expect("valid CLI args must parse");
        assert_eq!(ok.cfg.tris, 1000);
        assert_eq!(ok.cfg.warmup_s, 0.5);
        assert_eq!(ok.cfg.measure_s, 2.0);
        assert_eq!((ok.cfg.width, ok.cfg.height), (800, 600));
        assert_eq!(ok.cfg.gate_fps, 45.0);
        assert!(!ok.cfg.vsync);
        assert_eq!(ok.json_out.as_deref(), Some("bench.jsonl"));

        let bad_cases: [&[&str]; 10] = [
            &["--tris", "0"],
            &["--tris", "abc"],
            &["--warmup", "-1"],
            &["--seconds", "0"],
            &["--size", "bad"],
            &["--scene", "nope"],
            &["--scene", "gltf-arm"],
            &["--gltf"],
            &["--unknown-flag"],
            &["--json"],
        ];
        for bad in bad_cases {
            let err = parse_cli_args(bad.iter().copied().map(String::from))
                .expect_err("invalid CLI args must map to usage error");
            assert!(!err.is_empty(), "bad={bad:?}");
        }
        let help = parse_cli_args(["--help".to_string()]).expect_err("--help exits 2");
        assert!(help.starts_with("usage: rgx-bench"), "{help}");
    }

    #[test]
    fn parse_cli_args_rejects_non_finite_seconds_and_warmup() {
        // NaN 使 `<= / <` 均 false 而静默通过；Inf 让 measure_s*1000.0 非有限 ⇒
        // 测量循环永不结束。二者都必须映射到 usage error（含 flag 名）。
        let cases: [(&[&str], &str); 4] = [
            (&["--seconds", "NaN"], "--seconds"),
            (&["--seconds", "inf"], "--seconds"),
            (&["--seconds", "-inf"], "--seconds"),
            (&["--warmup", "nan"], "--warmup"),
        ];
        for (args, flag) in cases {
            let err = parse_cli_args(args.iter().copied().map(String::from))
                .expect_err("non-finite value must be rejected");
            assert!(err.contains(flag), "Err 需含 flag 名 {flag}: {err}");
        }
        // 非有限 gate 同样拒绝。
        let err = parse_cli_args(["--gate", "NaN"].map(String::from))
            .expect_err("--gate NaN must be rejected");
        assert!(err.contains("--gate"), "{err}");
    }

    #[test]
    fn compute_stats_and_summarize_spike_tolerate_nan_without_panic() {
        // 含 NaN 的输入不得 panic（total_cmp 确定性排序）；正常有限路径数值不变。
        let s = compute_stats(&[1.0, f64::NAN, 2.0]);
        assert_eq!(s.frames, 3);
        let sp = summarize_spike(&[1.0, f64::NAN, 2.0], &[false; 3], &[false; 3], true);
        assert!(sp.window_state_known);
    }
}
