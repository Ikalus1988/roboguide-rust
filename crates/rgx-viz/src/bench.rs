//! `rgx-bench` 的 Bevy 渲染循环（G2.3 后半：**50 万三角形 ≥30fps**，issue #6）。
//!
//! 零 Bevy 的确定性场景/CLI/JSONL/退出码契约在 `bench_core.rs`（默认 feature 也在，
//! 9 条契约测试随 `cargo test -p rgx-viz` 跑）；本模块只保留开窗渲染与测量循环，
//! 并通过 `pub use crate::bench_core::*;` 保持 `rgx_viz::bench::*` 公开 API 不变。
//!
//! 测量口径真源 = `docs/g23-bench.md`；场景 = 程序生成的合成高度场（数据政策：
//! 合成夹具，不引外部资产；M2 glTF 工位场景落地后换真网格、口径不变）。
//!
//! 两腿（章程双受众不变量）：agent 腿 = JSONL 报告 + 退出码（0 PASS / 1 FAIL）；
//! 人腿 = 终端人读摘要（`rgx-bench` 直接看）。

use std::sync::{Arc, Mutex};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use bevy::render::{Render, RenderApp};
use bevy::time::Real;
use bevy::window::PresentMode;
use bevy::window::{PrimaryWindow, RawHandleWrapper};

pub use crate::bench_core::*;

/// Win32 窗口状态探测（尖刺归因：窗口是否被遮挡/最小化）。
/// 仅 Windows 有；非 Windows 平台不编这段，窗口状态一律标未知。
#[cfg(target_os = "windows")]
mod win32 {
    use core::ffi::c_void;

    #[repr(C)]
    pub struct Rect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn GetForegroundWindow() -> *mut c_void;
        pub fn IsIconic(hwnd: *mut c_void) -> i32;
        pub fn IsWindowVisible(hwnd: *mut c_void) -> i32;
        pub fn GetWindowRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
        pub fn WindowFromPoint(point: Point) -> *mut c_void;
        pub fn GetAncestor(hwnd: *mut c_void, flags: u32) -> *mut c_void;
    }
}

/// 取窗口的 Win32 HWND（raw-window-handle 0.6 的 `hwnd` 是 NonZeroIsize）。
#[cfg(target_os = "windows")]
fn raw_window_hwnd(h: &RawHandleWrapper) -> Option<isize> {
    match h.get_window_handle() {
        raw_window_handle::RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
        _ => None,
    }
}

/// 探测窗口焦点与遮挡，返回 `(focused, occluded)`；`None` = 探测不可用
/// （非 Windows / 无 HWND）。
///
/// - **焦点**以 Win32 `GetForegroundWindow() == hwnd` 为准：Bevy `Window::focused`
///   初值 true，窗口**从未拿到焦点**时 winit 不发 Focused 事件 ⇒ 该字段会假报 true
///   （2026-12-20 本机实测：前台是 ROBOGUIDE，`Window.focused` 仍为 true）。
/// - **遮挡**：最小化 / 不可见 / 中心点不属于本窗且四角内点也不属于
///   （即被其他顶层窗完全盖住）。Bevy/winit 不提供遮挡事件。
#[cfg(target_os = "windows")]
fn probe_window_state(h: &RawHandleWrapper) -> Option<(bool, bool)> {
    use core::ffi::c_void;
    let hwnd = raw_window_hwnd(h)? as *mut c_void;
    if hwnd.is_null() {
        return None;
    }
    unsafe {
        let focused = win32::GetForegroundWindow() == hwnd;
        if win32::IsIconic(hwnd) != 0 || win32::IsWindowVisible(hwnd) == 0 {
            return Some((focused, true));
        }
        let mut rect = win32::Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if win32::GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        let w = rect.right - rect.left;
        let hgt = rect.bottom - rect.top;
        if w <= 0 || hgt <= 0 {
            return Some((focused, true));
        }
        let owned_by_us = |px: i32, py: i32| -> bool {
            let x = rect.left + (w * px) / 100;
            let y = rect.top + (hgt * py) / 100;
            let below = win32::WindowFromPoint(win32::Point { x, y });
            if below.is_null() {
                return false;
            }
            // GA_ROOT = 2：把子窗口归到顶层窗口再比本窗口 HWND
            win32::GetAncestor(below, 2) == hwnd
        };
        if owned_by_us(50, 50) {
            return Some((focused, false));
        }
        // 中心点不是本窗 ⇒ 再查四个内点；全被别人的顶窗盖住才判完全遮挡
        let any_own = owned_by_us(25, 25)
            || owned_by_us(75, 25)
            || owned_by_us(25, 75)
            || owned_by_us(75, 75);
        Some((focused, !any_own))
    }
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
    /// glTF 场景句柄（GltfArm）；None = 网格场景（即时就绪）。
    scene_handle: Option<Handle<bevy::world_serialization::WorldAsset>>,
    /// 场景资产就绪后才开始计 warmup（glTF 装载时间不许污染统计）。
    ready: bool,
    load_waited_ms: f64,
    /// 尖刺归因：原始墙钟逐帧时长（毫秒，不被 `Time<Virtual>` 250ms 上限截断）。
    raw_frames: Vec<f64>,
    /// 每帧窗口焦点（Bevy `Window::focused`）。
    frame_focused: Vec<bool>,
    /// 每帧窗口是否被遮挡（Win32 探测；非 Windows 恒 false + 状态标未知）。
    frame_occluded: Vec<bool>,
    /// 是否至少有一帧取到窗口状态真值。
    window_state_known: bool,
    /// 测量窗内是否有帧没取到窗口状态（此时整体标未知，不把 false 当「没遮挡」）。
    window_state_missing_any: bool,
}

/// 跑一趟 bench：开窗渲染合成场景，warmup 后测稳态段，返回结果。
///
/// 退出路径：测满即发 `AppExit::Success`（窗口自然关闭），结果经
/// [`BenchShared`] 回传主线程。
pub fn run_app(cfg: BenchConfig) -> Option<BenchOutcome> {
    // 网格场景即时生成；glTF 场景走 AssetServer 真装载（M2 管线）。
    let mut mesh_data = match cfg.scene {
        SceneKind::Heightfield => Some(heightfield(cells_for_tris(cfg.tris))),
        SceneKind::Links => Some(link_soup(cfg.tris)),
        SceneKind::GltfArm => None,
    };
    let (tris, verts) = match cfg.scene {
        SceneKind::GltfArm => {
            let copies = copies_for_tris(cfg.tris);
            (copies * SYNTH_ARM_TRIS, copies * SYNTH_ARM_VERTS)
        }
        _ => {
            let (pos, _, idx) = mesh_data.as_ref().expect("mesh scenes carry data");
            (idx.len() / 3, pos.len())
        }
    };
    // Bevy AssetServer 以 asset 根解析相对路径（默认 assets/）——把根钉到 glb
    // 所在目录、按文件名装载；路径不存在在启动前就 panic（不进假测量）。
    let mut gltf_path = cfg.gltf.clone();
    let mut gltf_asset_root = gltf_path.as_ref().map(|p| {
        let abs = p
            .canonicalize()
            .unwrap_or_else(|e| panic!("gltf 路径不可解析 {}: {e}", p.display()));
        let name = abs
            .file_name()
            .expect("gltf 路径须含文件名")
            .to_string_lossy()
            .to_string();
        let dir = abs
            .parent()
            .expect("gltf 路径须含目录")
            .to_string_lossy()
            .to_string();
        (dir, name)
    });
    let copies = copies_for_tris(cfg.tris);

    let shared = BenchShared::default();
    let gpu_slot = GpuNameSlot::default();
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(AssetPlugin {
                file_path: gltf_asset_root
                    .as_ref()
                    .map(|(dir, _)| dir.clone())
                    .unwrap_or_else(|| "assets".to_string()),
                ..default()
            })
            .set(WindowPlugin {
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
            }),
    )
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
        scene_handle: None,
        ready: cfg.scene != SceneKind::GltfArm,
        load_waited_ms: 0.0,
        raw_frames: Vec::new(),
        frame_focused: Vec::new(),
        frame_occluded: Vec::new(),
        window_state_known: false,
        window_state_missing_any: false,
    })
    .add_systems(
        Startup,
        move |commands: Commands,
              meshes: ResMut<Assets<Mesh>>,
              materials: ResMut<Assets<StandardMaterial>>,
              asset_server: Res<AssetServer>,
              mut state: ResMut<BenchState>| {
            // Option::take：系统须 FnMut，不能把 Vec move 出捕获环境
            if let Some((pos, nrm, idx)) = mesh_data.take() {
                setup(commands, meshes, materials, pos, nrm, idx);
            } else {
                let _ = gltf_path.take();
                let (_, name) = gltf_asset_root.take().expect("GltfArm 需要 --gltf <path>");
                setup_gltf(commands, asset_server, &mut state, name, copies);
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

/// glTF 场景装配：真装载（AssetServer → glTF 解析 → SceneRoot 实例化 N 份）。
fn setup_gltf(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    state: &mut BenchState,
    asset_name: String,
    copies: usize,
) {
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
    let handle: Handle<bevy::world_serialization::WorldAsset> =
        asset_server.load(bevy::gltf::GltfAssetLabel::Scene(0).from_asset(asset_name));
    // 立方网格铺开，取景与其余场景同框（中心 (5,0,5) 附近）
    let cols = (copies as f64).cbrt().ceil() as usize;
    let spacing = 2.2f32;
    let origin = Vec3::new(5.0, 0.0, 5.0)
        - Vec3::new(
            cols as f32 * spacing * 0.5,
            0.0,
            cols as f32 * spacing * 0.5,
        );
    let mut i = 0usize;
    for y in 0..cols {
        for z in 0..cols {
            for x in 0..cols {
                if i >= copies {
                    break;
                }
                commands.spawn((
                    bevy::world_serialization::WorldAssetRoot(handle.clone()),
                    Transform::from_translation(
                        origin
                            + Vec3::new(
                                x as f32 * spacing,
                                y as f32 * spacing * 0.8,
                                z as f32 * spacing,
                            ),
                    ),
                ));
                i += 1;
            }
        }
    }
    state.scene_handle = Some(handle);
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
    real_time: Res<Time<Real>>,
    mut state: ResMut<BenchState>,
    shared: Res<BenchShared>,
    scenes: Res<Assets<bevy::world_serialization::WorldAsset>>,
    primary_window: Query<(&Window, Option<&RawHandleWrapper>), With<PrimaryWindow>>,
    mut exit: MessageWriter<AppExit>,
) {
    if state.done {
        return;
    }
    let dt_ms = time.delta_secs_f64() * 1000.0;
    // 原始墙钟 delta：Bevy `Time<Virtual>` 会把 >250ms 的帧截到 250ms（max_delta），
    // 尖刺真值必须从 Time<Real> 取（2026-12-20 归因：五跑恒定 250.00 是上限不是真值）。
    let raw_dt_ms = real_time.delta_secs_f64() * 1000.0;
    if !state.ready {
        // glTF 装载等待：装载完成才开 warmup（装载时间不许污染统计）；
        // 超时如实失败（不测空场景——空场景的高 fps 是假绿）。
        state.load_waited_ms += dt_ms;
        let loaded = state
            .scene_handle
            .as_ref()
            .map(|h| scenes.get(h).is_some())
            .unwrap_or(true);
        if loaded {
            state.ready = true;
        } else {
            if state.load_waited_ms > 20_000.0 {
                state.done = true;
                exit.write(AppExit::Success);
            }
            return;
        }
    }
    if state.warmup_ms_left > 0.0 {
        state.warmup_ms_left -= dt_ms;
        return;
    }
    state.frames.push(dt_ms);
    state.raw_frames.push(raw_dt_ms);
    // 每帧采窗口焦点/遮挡：遮挡探针需要带 RawHandleWrapper 的窗口实体。
    let mut focused = false;
    let mut occluded = false;
    let mut known = false;
    if let Ok((w, handle)) = primary_window.single() {
        focused = w.focused;
        #[cfg(target_os = "windows")]
        if let Some(h) = handle
            && let Some((f, occ)) = probe_window_state(h)
        {
            focused = f;
            occluded = occ;
            known = true;
        }
    }
    state.frame_focused.push(focused);
    state.frame_occluded.push(occluded);
    if known {
        state.window_state_known = true;
    } else {
        state.window_state_missing_any = true;
    }
    state.measured_ms += dt_ms;
    if state.measured_ms >= state.cfg.measure_s * 1000.0 {
        let stats = compute_stats(&state.frames);
        let spike = summarize_spike(
            &state.raw_frames,
            &state.frame_focused,
            &state.frame_occluded,
            state.window_state_known && !state.window_state_missing_any,
        );
        *shared.0.lock().unwrap() = Some(BenchOutcome {
            stats,
            tris: state.tris,
            verts: state.verts,
            cfg: state.cfg.clone(),
            gpu: String::new(), // run_app 收尾时从 GpuNameSlot 填真值
            spike,
        });
        state.done = true;
        exit.write(AppExit::Success);
    }
}
