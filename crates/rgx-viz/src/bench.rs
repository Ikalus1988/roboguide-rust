//! G2.3 后半判据工具（issue #6）：**50 万三角形 ≥30fps** 的测量与判定。
//!
//! 测量口径真源 = `docs/g23-bench.md`（fps 定义、warmup、机型指纹缺一不可，
//! 防「两机两数」）。场景 = 程序生成的合成高度场（数据政策：合成夹具，不引
//! 外部资产；M2 glTF 工位场景落地后换真网格、口径不变）。
//!
//! 两腿（章程双受众不变量）：agent 腿 = JSONL 报告 + 退出码（0 PASS / 1 FAIL）；
//! 人腿 = 终端人读摘要（`rgx-bench` 直接看）。

use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::{Render, RenderApp};
use bevy::window::PresentMode;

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

/// 由目标三角形数反推 cells（实际数取 `2·cells²`，≥ 目标）。
pub fn cells_for_tris(tris: usize) -> usize {
    ((tris as f64 / 2.0).sqrt().ceil() as usize).max(1)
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
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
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
    /// 目标三角形数（实际 `2·cells²` ≥ 目标，见 [`cells_for_tris`]）。
    pub tris: usize,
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
            warmup_s: 3.0,
            measure_s: 10.0,
            width: 1200,
            height: 700,
            vsync: true,
            gate_fps: TARGET_FPS as f64,
        }
    }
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
}

#[derive(Resource, Clone, Default)]
pub struct BenchShared(pub Arc<Mutex<Option<BenchOutcome>>>);

/// 渲染世界 → 主线程的 GPU 名通道。
#[derive(Resource, Clone, Default)]
pub struct GpuNameSlot(pub Arc<Mutex<String>>);

/// 渲染世界里抓实际适配器（每帧跑，只记第一次非空）。
fn grab_adapter(info: Res<RenderAdapterInfo>, slot: Res<GpuNameSlot>) {
    let mut s = slot.0.lock().unwrap();
    if s.is_empty() {
        *s = format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend);
    }
}

#[derive(Resource)]
struct BenchState {
    cfg: BenchConfig,
    tris: usize,
    verts: usize,
    warmup_ms_left: f64,
    frames: Vec<f64>,
    measured_ms: f64,
    done: bool,
}

/// 跑一趟 bench：开窗渲染合成场景，warmup 后测稳态段，返回结果。
///
/// 退出路径：测满即发 `AppExit::Success`（窗口自然关闭），结果经
/// [`BenchShared`] 回传主线程。
pub fn run_app(cfg: BenchConfig) -> Option<BenchOutcome> {
    let cells = cells_for_tris(cfg.tris);
    let (pos, nrm, idx) = heightfield(cells);
    let tris = idx.len() / 3;
    let verts = pos.len();
    // 网格数据交给 Startup 闭包（Option 包一层以满足 FnMut，见闭包处注释）
    let mut mesh_data = Some((pos, nrm, idx));

    let shared = BenchShared::default();
    let gpu_slot = GpuNameSlot::default();
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: format!("rgx viz bench — {tris} tris (G2.3 后半)"),
            resolution: (cfg.width, cfg.height).into(),
            // vsync 开 = Fifo（用户实际体验口径）；关 = 立即呈现（Raw 吞吐口径）。
            // 两者都记进报告，判据默认按 vsync 开（见 docs/g23-bench.md）。
            present_mode: if cfg.vsync {
                PresentMode::Fifo
            } else {
                PresentMode::Immediate
            },
            ..default()
        }),
        ..default()
    }))
    .insert_resource(shared.clone())
    .insert_resource(gpu_slot.clone())
    .insert_resource(BenchState {
        warmup_ms_left: cfg.warmup_s * 1000.0,
        cfg: cfg.clone(),
        tris,
        verts,
        frames: Vec::new(),
        measured_ms: 0.0,
        done: false,
    })
    .add_systems(
        Startup,
        move |commands: Commands,
              meshes: ResMut<Assets<Mesh>>,
              materials: ResMut<Assets<StandardMaterial>>| {
            // Option::take：系统须 FnMut，不能把 Vec move 出捕获环境
            if let Some((pos, nrm, idx)) = mesh_data.take() {
                setup(commands, meshes, materials, pos, nrm, idx);
            }
        },
    )
    .add_systems(Update, (orbit_camera, tick_measure).chain());
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        // 资源必须插进 render 子世界：子世界资源独立，主世界插了不算数
        // （首版只插主世界 ⇒ grab_adapter 校验失败 panic，2026-11-27 实测）
        render_app.insert_resource(gpu_slot.clone());
        render_app.add_systems(Render, grab_adapter);
    }
    app.run();
    let mut out = shared.0.lock().unwrap().take()?;
    out.gpu = std::env::var("RGX_BENCH_GPU")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let s = gpu_slot.0.lock().unwrap().clone();
            (!s.is_empty()).then_some(s)
        })
        .unwrap_or_else(|| "unknown".to_string());
    Some(out)
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    idx: Vec<u32>,
) {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm);
    mesh.insert_indices(Indices::U32(idx));
    commands.spawn((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.55, 0.6, 0.65),
            perceptual_roughness: 0.8,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, 0.0),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 12_000.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(6.0, 12.0, 6.0).looking_at(Vec3::new(5.0, 0.0, 5.0), Vec3::Y),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(5.0, 7.0, 18.0).looking_at(Vec3::new(5.0, 0.0, 5.0), Vec3::Y),
    ));
}

/// 相机绕场慢旋：静止构图会被剔除/缓存美化数字，动起来才是回放工作台的真实负载。
fn orbit_camera(time: Res<Time>, mut q: Query<&mut Transform, With<Camera3d>>) {
    let t = time.elapsed_secs_f64();
    let ang = t * (8.0f64.to_radians()); // 8°/s
    let center = Vec3::new(5.0, 0.0, 5.0);
    let radius = 14.0;
    for mut tf in &mut q {
        *tf = Transform::from_xyz(
            center.x + radius * ang.cos() as f32,
            7.0,
            center.z + radius * ang.sin() as f32,
        )
        .looking_at(center, Vec3::Y);
    }
}

fn tick_measure(
    time: Res<Time>,
    mut state: ResMut<BenchState>,
    shared: Res<BenchShared>,
    mut exit: MessageWriter<AppExit>,
) {
    if state.done {
        return;
    }
    let dt_ms = time.delta_secs_f64() * 1000.0;
    if state.warmup_ms_left > 0.0 {
        state.warmup_ms_left -= dt_ms;
        return;
    }
    state.frames.push(dt_ms);
    state.measured_ms += dt_ms;
    if state.measured_ms >= state.cfg.measure_s * 1000.0 {
        let stats = compute_stats(&state.frames);
        *shared.0.lock().unwrap() = Some(BenchOutcome {
            stats,
            tris: state.tris,
            verts: state.verts,
            cfg: state.cfg.clone(),
            gpu: String::new(), // run_app 收尾时从 GpuNameSlot 填真值
        });
        state.done = true;
        exit.write(AppExit::Success);
    }
}

/// 判定：稳态 fps ≥ 门限 → PASS。
pub fn verdict(out: &BenchOutcome) -> bool {
    out.stats.fps_mean >= out.cfg.gate_fps
}

/// JSONL 一行（agent 腿）。手工格式化——报告是扁平标量表，不引序列化依赖。
/// `gpu` 取 [`BenchOutcome::gpu`]（渲染实际适配器）。
pub fn report_jsonl(out: &BenchOutcome, cpu: &str) -> String {
    let c = &out.cfg;
    format!(
        concat!(
            "{{\"schema\":\"rgx/viz-bench/v0.1\",\"ts\":\"{ts}\",",
            "\"tris\":{tris},\"verts\":{verts},\"frames\":{frames},",
            "\"warmup_s\":{warmup:.1},\"measure_s\":{measure:.1},",
            "\"fps_mean\":{fps:.2},\"frame_ms_p50\":{p50:.2},\"frame_ms_p95\":{p95:.2},",
            "\"frame_ms_max\":{max:.2},\"gate_fps\":{gate:.0},\"verdict\":\"{verdict}\",",
            "\"width\":{w},\"height\":{h},\"vsync\":{vsync},\"present_mode\":\"{pm}\",",
            "\"gpu\":\"{gpu}\",\"cpu\":\"{cpu}\",\"os\":\"{os}\"}}"
        ),
        ts = chrono_like_ts(),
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
        };
        let line = report_jsonl(&out, "CPU");
        assert!(!line.contains('\n'));
        assert!(line.contains("\"schema\":\"rgx/viz-bench/v0.1\""));
        assert!(line.contains("GPU \\\"X\\\"\\\\Y"), "转义必须正确: {line}");
    }
}
