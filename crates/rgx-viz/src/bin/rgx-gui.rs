//! rgx-gui — M1 工作台（Bevy + egui）。
//!
//! 用法：`rgx-gui <path>... [--track N] [--t MS]`——每个 path 可为 golden 报告
//! `.json`，也可为目录（目录内 `*.json` 全量装载，坏文件告警跳过）。多报告工程树
//! 在左栏，切换即重构相机取景；`--track N` 初始选中第 N 报告、`--t MS` 定格在该
//! 时刻启动（G2.3 确定性出图）。口径同 `docs/p2-workbench-charter.md` 附录 A
//! （TCP 空间线待 P3 FK）。
//!
//! 构建：`cargo run -p rgx-viz --features workbench --bin rgx-gui -- <path>...`
//! （workbench feature 显式启用，门禁快层不拉 Bevy）。

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::input::EguiWantsInput;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use egui::{LayerId, Ui, UiBuilder};
use rgx_drive::golden::GoldenReport;
use rgx_kin::pose::Pose;
use rgx_viz::studio::{
    HealthVerdict, LiveIkVerdict, OrbitCam, QuickModelEntry, Studio, StudioOp, TeachingTemplateId,
    TemplateVerdict, library_dir, scan_library, validate_program_name,
};

#[derive(Resource)]
struct Project {
    tracks: Vec<Track>,
    notes: Vec<String>,
    active: usize,
}

#[derive(Resource)]
struct Track {
    label: String,
    program: String,
    robot_model: String,
    t_ms: Vec<u64>,
    joints: Vec<[f64; 6]>,
    t_max: u64,
}

impl Track {
    /// 线性插值取 t 时刻关节角（与 golden 差分口径同法）。
    fn joints_at(&self, t: u64) -> [f64; 6] {
        if self.t_ms.is_empty() {
            return [0.0; 6];
        }
        if t <= self.t_ms[0] {
            return self.joints[0];
        }
        let n = self.t_ms.len();
        if t >= self.t_ms[n - 1] {
            return self.joints[n - 1];
        }
        let i = match self.t_ms.binary_search(&t) {
            Ok(k) => k,
            Err(ins) => ins - 1,
        };
        let (t0, t1) = (self.t_ms[i], self.t_ms[i + 1]);
        let u = (t - t0) as f64 / (t1 - t0).max(1) as f64;
        let mut j = [0.0; 6];
        for (c, jc) in j.iter_mut().enumerate() {
            *jc = self.joints[i][c] + (self.joints[i + 1][c] - self.joints[i][c]) * u;
        }
        j
    }

    /// 关节空间点（J1,J2,J3 作 XYZ，口径见附录 A）。
    fn point_at(&self, t: u64) -> Vec3 {
        let j = self.joints_at(t);
        Vec3::new(j[0] as f32, j[1] as f32, j[2] as f32)
    }

    fn t_first(&self) -> u64 {
        self.t_ms.first().copied().unwrap_or(0)
    }
}

#[derive(Resource)]
struct Play {
    t: u64,
    playing: bool,
    speed: f64,
}

/// 当前报告的取景参数（切报告时更新；游标球/十字线按半径缩放）。
#[derive(Resource)]
struct Framing {
    radius: f32,
}

/// 3D 轨道相机（鼠标左/右键旋转、中键平移、滚轮缩放、一键重置）。
#[derive(Resource)]
struct OrbitRes(OrbitCam);

#[derive(Component)]
struct CursorMarker;

/// 工作台业务状态（模型 / 轨迹 / 点位表）。
///
/// 为什么包一层：业务逻辑全在 `rgx_viz::studio`（无窗口依赖、可无头单测、可由
/// `rgx-studio-selftest` 驱动），这里只把它变成 Bevy 资源，零业务代码。
#[derive(Resource)]
struct StudioRes(Studio);

/// UI 输入框缓存（Bevy `Local` 的持久状态）。
#[derive(Default)]
struct StudioPaths {
    def: String,
    program: String,
    traj: String,
    mesh: String,
    rig: String,
    project: String,
}

/// 常用机型扫描缓存（启动首帧扫一次 Robot Library，不在每帧刷盘）。
#[derive(Default)]
struct QuickScan {
    done: bool,
    dir: std::path::PathBuf,
    entries: Vec<QuickModelEntry>,
}

/// 导出保存弹窗状态（`.ls` / `moves.json` 共用）。
#[derive(Default)]
struct ExportDialog {
    open: bool,
    is_ls: bool,
    path: String,
    error: Option<String>,
}

/// 事务操作（障碍物 / 示教快捷）控件输入缓存。
struct OpInputs {
    obstacle_center: [f64; 3],
    half_mm: f64,
    radius_mm: f64,
    height_mm: f64,
    path_center: [f64; 3],
    rect_w_mm: f64,
    rect_h_mm: f64,
    circle_r_mm: f64,
    circle_points: usize,
    teach_name: String,
}

impl Default for OpInputs {
    fn default() -> Self {
        Self {
            obstacle_center: [0.0, 0.0, 200.0],
            half_mm: 25.0,
            radius_mm: 35.0,
            height_mm: 60.0,
            path_center: [0.0, 0.0, 250.0],
            rect_w_mm: 100.0,
            rect_h_mm: 80.0,
            circle_r_mm: 50.0,
            circle_points: 8,
            teach_name: "T1".to_owned(),
        }
    }
}

/// 统一走 `Studio::apply_ops`：错误如实写进 `st.note`，不静默吞掉。
fn apply_studio_ops(st: &mut Studio, label: &str, ops: &[StudioOp]) {
    if let Err(e) = st.apply_ops(ops) {
        st.note(format!("{label}失败：{e}"));
    }
}

fn verdict_color(v: HealthVerdict) -> egui::Color32 {
    match v {
        HealthVerdict::Pass => egui::Color32::from_rgb(90, 200, 120),
        HealthVerdict::Incomplete => egui::Color32::from_rgb(230, 190, 70),
        HealthVerdict::Fail | HealthVerdict::Error => egui::Color32::from_rgb(230, 80, 80),
    }
}

fn template_verdict_color(v: TemplateVerdict) -> egui::Color32 {
    match v {
        TemplateVerdict::Pass => egui::Color32::from_rgb(90, 200, 120),
        TemplateVerdict::Warn => egui::Color32::from_rgb(230, 190, 70),
        TemplateVerdict::Fail => egui::Color32::from_rgb(230, 80, 80),
    }
}

fn live_verdict_color(v: LiveIkVerdict) -> egui::Color32 {
    match v {
        LiveIkVerdict::Pass => egui::Color32::from_rgb(90, 200, 120),
        LiveIkVerdict::Warn | LiveIkVerdict::Incomplete => egui::Color32::from_rgb(230, 190, 70),
        LiveIkVerdict::Fail => egui::Color32::from_rgb(230, 80, 80),
    }
}

fn health_section_color(status: &str) -> egui::Color32 {
    match status {
        "PASS" => egui::Color32::from_rgb(90, 200, 120),
        "SKIPPED" => egui::Color32::from_rgb(230, 190, 70),
        _ => egui::Color32::from_rgb(230, 80, 80),
    }
}

/// 从输入框现有路径推断原生文件框的起始目录（文件取父目录、目录直接用；
/// 空/不存在则不指定，交给系统默认目录）。
fn dialog_dir(current: &str) -> Option<std::path::PathBuf> {
    let trimmed = current.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = std::path::Path::new(trimmed);
    if p.is_dir() {
        return Some(p.to_path_buf());
    }
    p.parent()
        .filter(|d| !d.as_os_str().is_empty() && d.is_dir())
        .map(|d| d.to_path_buf())
}

/// 原生「打开文件」弹窗（保留手填框兜底；取消返回 None）。
fn open_file_dialog(
    current: &str,
    title: &str,
    filters: &[(&str, &[&str])],
) -> Option<std::path::PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    for (name, exts) in filters {
        dialog = dialog.add_filter(*name, exts);
    }
    if let Some(dir) = dialog_dir(current) {
        dialog = dialog.set_directory(dir);
    }
    dialog.pick_file()
}

/// 原生「保存文件」弹窗：从导出框当前路径带出目录与文件名（取消返回 None）。
fn save_file_dialog(
    current: &str,
    title: &str,
    filter_name: &str,
    ext: &str,
) -> Option<std::path::PathBuf> {
    let mut dialog = rfd::FileDialog::new()
        .set_title(title)
        .add_filter(filter_name, &[ext]);
    let trimmed = current.trim();
    if !trimmed.is_empty() {
        let p = std::path::Path::new(trimmed);
        if let Some(dir) = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty() && d.is_dir())
        {
            dialog = dialog.set_directory(dir);
        }
        if let Some(name) = p.file_name() {
            dialog = dialog.set_file_name(name.to_string_lossy().into_owned());
        }
    }
    dialog.save_file()
}

fn default_export_path(program_name: &str, ext: &str) -> std::path::PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("Documents"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    let safe: String = program_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if safe.is_empty() {
        "RGXDEMO01".to_owned()
    } else {
        safe
    };
    base.join(format!("{name}.{ext}"))
}

/// 零参数启动时的占位轨迹：Bevy 的旧面板按 `tracks[active]` 索引，
/// 没有报告会直接 panic。占位轨迹让「双击就能开窗」成立，真正的机器人内容在 studio 模式。
fn placeholder_track() -> Track {
    Track {
        label: "(占位)".to_string(),
        program: "-".to_string(),
        robot_model: "-".to_string(),
        t_ms: vec![0, 1000],
        joints: vec![[0.0; 6], [0.0; 6]],
        t_max: 1000,
    }
}

/// 取景余量：相机到取景中心距离 ≈ 2.53r、垂直半视场 ≈ 1.05r（fov 45°），而
/// 游标球在包围盒角点还要再外扩 5% 半径——零余量时贴角采样点的球被视锥裁掉
/// （G23-01/02 实测：竖直轨迹顶角缺球）。
const FRAMING_MARGIN: f32 = 1.25;

/// 轨迹包围盒取景（防轨迹小尺度时全缩在球后不可见）。
fn framing(track: &Track) -> (Vec3, f32) {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for &t in &track.t_ms {
        let p = track.point_at(t);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let center = (lo + hi) * 0.5;
    let radius = (((hi - lo).length() * 0.5) * FRAMING_MARGIN).max(1.0);
    (center, radius)
}

fn orbit_transform(cam: &OrbitCam) -> Transform {
    let eye = cam.eye();
    let t = cam.target;
    Transform::from_xyz(eye.x, eye.y, eye.z).looking_at(Vec3::new(t.x, t.y, t.z), Vec3::Y)
}

fn studio_v3(p: Vec3) -> rgx_viz::studio::V3 {
    rgx_viz::studio::V3::new(p.x, p.y, p.z)
}

/// 游标球 scale（基础球半径 0.25，目标半径 ≈ 取景半径 5%）。
fn cursor_scale(radius: f32) -> f32 {
    (radius * 0.05).clamp(0.03, 0.25) / 0.25
}

/// 装载命令行路径：文件直接解析，目录取 `*.json`（按名排序保工程树稳定）。
fn load_tracks(paths: &[String]) -> Result<Vec<Track>, String> {
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for p in paths {
        let pa = std::path::Path::new(p);
        if pa.is_dir() {
            let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(pa)
                .map_err(|e| format!("FAIL read_dir {p}: {e}"))?
                .filter_map(|ent| {
                    let path = ent.ok()?.path();
                    (path.extension()?.to_string_lossy() == "json").then_some(path)
                })
                .collect();
            entries.sort();
            files.extend(entries);
        } else {
            files.push(pa.to_path_buf());
        }
    }
    let mut tracks = Vec::new();
    let mut errors = Vec::new();
    for f in &files {
        match load_one(f) {
            Ok(t) => tracks.push(t),
            Err(e) => errors.push(format!("skip {f:?}: {e}")),
        }
    }
    for e in &errors {
        eprintln!("WARN {e}");
    }
    if tracks.is_empty() {
        return Err(format!(
            "FAIL no golden report loaded from {} path(s) ({} file(s) tried)",
            paths.len(),
            files.len()
        ));
    }
    Ok(tracks)
}

fn load_one(path: &std::path::Path) -> Result<Track, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read: {e}"))?;
    let rep: GoldenReport = rgx_drive::golden::parse(&text).map_err(|e| format!("parse: {e}"))?;
    if rep.samples.is_empty() {
        return Err("empty samples".to_owned());
    }
    let label = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rep.program.clone());
    let t_ms: Vec<u64> = rep.samples.iter().map(|s| s.t_ms).collect();
    let joints: Vec<[f64; 6]> = rep.samples.iter().map(|s| s.j_deg).collect();
    let t_max = *t_ms.last().unwrap();
    Ok(Track {
        label,
        program: rep.program,
        robot_model: rep.robot_model,
        t_ms,
        joints,
        t_max,
    })
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("rgx-gui {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "usage: rgx-gui [--version] [--model <def>] [--program <ls|moves.json>] \
             [--traj <jsonl>] [--track N] [--t MS] [report.json|dir]..."
        );
        return;
    }
    // 可选开关（G2.3 确定性出图用）：--track <i> 初始选中第 i 报告；--t <ms> 定格在该时刻启动
    let mut paths: Vec<String> = Vec::new();
    let mut track_idx: usize = 0;
    let mut freeze_t: Option<u64> = None;
    // 工作台新增：可选「机器人模型 / 程序 / 已经吐好的 traj.jsonl」
    let mut model_arg: Option<String> = None;
    let mut program_arg: Option<String> = None;
    let mut traj_arg: Option<String> = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--track" => {
                track_idx = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| die("FAIL --track needs an integer index"));
            }
            "--t" => {
                freeze_t = Some(
                    it.next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or_else(|| die("FAIL --t needs an integer ms")),
                );
            }
            "--model" | "--def" => {
                model_arg = Some(
                    it.next()
                        .unwrap_or_else(|| die("FAIL --model needs a .def path")),
                );
            }
            "--program" => {
                program_arg = Some(
                    it.next()
                        .unwrap_or_else(|| die("FAIL --program needs a .ls / moves.json path")),
                );
            }
            "--traj" => {
                traj_arg = Some(
                    it.next()
                        .unwrap_or_else(|| die("FAIL --traj needs a traj.jsonl path")),
                );
            }
            _ => paths.push(a),
        }
    }
    if paths.is_empty() {
        eprintln!(
            "NOTE 没给 golden 报告路径：用占位轨迹开窗；机器人模型请在左栏选 .def\n\
             \x20      （要回放金标准报告：rgx-gui <report.json|dir>...）"
        );
    }
    let tracks = if paths.is_empty() {
        vec![placeholder_track()]
    } else {
        match load_tracks(&paths) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    };
    let n = tracks.len();
    if track_idx >= n {
        die(&format!(
            "FAIL --track {track_idx} out of range ({n} report(s))"
        ));
    }
    let label0 = tracks[track_idx].label.clone();
    let notes = vec![String::new(); n];
    let t0 = freeze_t.unwrap_or_else(|| tracks[track_idx].t_first());
    let (center0, radius0) = framing(&tracks[track_idx]);
    let mut orbit0 = OrbitCam::new();
    orbit0.set_frame(studio_v3(center0), radius0);

    // 先把工作台状态建好（载入失败不阻断窗口：打 WARN、窗口中可再选路径重试）
    let mut studio = Studio::new();
    if let Some(def) = model_arg
        && let Err(e) = studio.load_model(std::path::Path::new(&def))
    {
        eprintln!("WARN 模型未载入：{e}");
    }
    if let Some(traj) = traj_arg
        && let Err(e) = studio.load_traj(std::path::Path::new(&traj))
    {
        eprintln!("WARN traj 未载入：{e}");
    }
    if let Some(prog) = program_arg
        && let Err(e) = studio.prepare_program(std::path::Path::new(&prog))
    {
        eprintln!("WARN 程序未载入：{e}");
    }

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("rgx workbench (M1) — {label0} · {n} 报告"),
                // 分辨率钉死：G2.3 截图对拍要确定性出图（同帧同构图）；
                // 取值须留在工作区内（800 逻辑高会被任务栏压住底栏，实测）
                resolution: UVec2::new(1200, 700).into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(EguiPlugin::default())
        .insert_resource(Project {
            tracks,
            notes,
            active: track_idx,
        })
        .insert_resource(Play {
            t: t0,
            playing: freeze_t.is_none(),
            speed: 1.0,
        })
        .insert_resource(Framing { radius: radius0 })
        .insert_resource(OrbitRes(orbit0))
        .insert_resource(StudioRes(studio))
        .add_systems(Startup, setup)
        .add_systems(Update, (animate, draw_track_gizmos))
        .add_systems(
            Update,
            (studio_tick, studio_gizmos, studio_reframe, camera_controls).chain(),
        )
        .add_systems(
            EguiPrimaryContextPass,
            (setup_cjk_font, ui_layout, reframe_on_switch).chain(),
        )
        .run();
}

fn setup(
    mut commands: Commands,
    project: Res<Project>,
    orbit: Res<OrbitRes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let track = &project.tracks[project.active];
    let (center, radius) = framing(track);
    // 不用默认的 TonyMcMapFace（需要 `tonemapping_luts` feature，否则每帧报 ERROR）：
    // 占位线框场景用 Reinhard 足够，也避免为此多拉一套 LUT 依赖。
    commands.spawn((
        Camera3d::default(),
        bevy::render::view::Tonemapping::Reinhard,
        orbit_transform(&orbit.0),
    ));
    commands.spawn((PointLight::default(), Transform::from_xyz(4.0, 8.0, 4.0)));
    // 游标球基础半径 0.25，随取景半径 scale（固定尺寸会把小轨迹整屏吞掉，实测）
    commands.spawn((
        CursorMarker,
        Mesh3d(meshes.add(Sphere::new(0.25))),
        MeshMaterial3d(materials.add(StandardMaterial::from(Color::srgb(1.0, 0.35, 0.3)))),
        Transform::from_translation(center).with_scale(Vec3::splat(cursor_scale(radius))),
    ));
}

fn animate(
    time: Res<Time>,
    project: Res<Project>,
    mut play: ResMut<Play>,
    mut q: Query<&mut Transform, With<CursorMarker>>,
) {
    let track = &project.tracks[project.active];
    if play.playing {
        let adv = (time.delta_secs_f64() * 1000.0 * play.speed) as u64;
        play.t = play.t.saturating_add(adv.max(1));
        if play.t > track.t_max {
            play.t = track.t_first();
        }
    }
    let p = track.point_at(play.t);
    for mut tf in &mut q {
        tf.translation = p;
    }
}

fn draw_track_gizmos(
    mut gizmos: Gizmos,
    project: Res<Project>,
    play: Res<Play>,
    framing: Res<Framing>,
    studio: Res<StudioRes>,
) {
    // 工作台模式（有机器人模型）下，旧的「关节空间伪 3D」幽灵线会跟真 TCP 空间混在一起，
    // 两张图一起看只会误读 ⇒ 有模型就不画旧的。
    if studio.0.model.is_some() {
        return;
    }
    let track = &project.tracks[project.active];
    let pts: Vec<Vec3> = track.t_ms.iter().map(|&t| track.point_at(t)).collect();
    gizmos.linestrip(pts, Color::srgb(0.2, 0.9, 0.9));
    // 坐标轴参考线（原点）
    let a = 1.5;
    gizmos.line(Vec3::ZERO, Vec3::X * a, Color::srgb(1.0, 0.2, 0.2));
    gizmos.line(Vec3::ZERO, Vec3::Y * a, Color::srgb(0.2, 1.0, 0.2));
    gizmos.line(Vec3::ZERO, Vec3::Z * a, Color::srgb(0.3, 0.5, 1.0));
    // 当前时刻十字线（随取景半径缩放，同游标球）
    let p = track.point_at(play.t);
    let s = (framing.radius * 0.09).clamp(0.05, 0.35);
    gizmos.line(p - Vec3::X * s, p + Vec3::X * s, Color::srgb(1.0, 0.6, 0.2));
    gizmos.line(p - Vec3::Y * s, p + Vec3::Y * s, Color::srgb(1.0, 0.6, 0.2));
}

/// 一次性注入系统中文字体（egui 默认字体无 CJK，中文渲染成豆腐块）。
fn setup_cjk_font(mut contexts: EguiContexts, mut done: Local<bool>) {
    if *done {
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    if let Ok(bytes) = std::fs::read("C:\\Windows\\Fonts\\msyh.ttc") {
        fonts.font_data.insert(
            "cjk".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            f.push("cjk".to_owned());
        }
        if let Some(f) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            f.push("cjk".to_owned());
        }
        ctx.set_fonts(fonts);
        *done = true;
    }
}

/// 面板化布局（egui 0.36 Panel 只作用于 Ui ⇒ 先铺根 Ui 再挂面板，顺序=外→内）：
/// 左栏=工程树+报告信息+中文备注，顶栏=播放控制，底栏=J 读数；中央留空给 3D。
#[allow(clippy::too_many_arguments)]
fn ui_layout(
    mut contexts: EguiContexts,
    mut project: ResMut<Project>,
    mut play: ResMut<Play>,
    mut studio: ResMut<StudioRes>,
    mut paths: Local<StudioPaths>,
    mut sel: Local<usize>,
    mut link_sel: Local<usize>,
    mut focus_note: Local<bool>,
    mut quick: Local<QuickScan>,
    mut export_dialog: Local<ExportDialog>,
    mut op_in: Local<OpInputs>,
    mut orbit: ResMut<OrbitRes>,
    mut q_cam: Query<&mut Transform, (With<Camera3d>, Without<CursorMarker>)>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    if !quick.done {
        quick.dir = library_dir();
        quick.entries = scan_library(&quick.dir);
        quick.done = true;
    }
    let mut viewport_ui = Ui::new(
        ctx.clone(),
        "viewport".into(),
        UiBuilder::new()
            .layer_id(LayerId::background())
            .max_rect(ctx.viewport_rect()),
    );

    let mut switch_to: Option<usize> = None;

    // 左栏：工程树 + 报告信息 + 备注
    egui::Panel::left("left_panel")
        .resizable(true)
        .default_size(280.0)
        .show(&mut viewport_ui, |ui| {
            ui.heading("工程树");
            egui::ScrollArea::vertical()
                .id_salt("track_tree")
                .max_height(180.0)
                .show(ui, |ui| {
                    for (i, t) in project.tracks.iter().enumerate() {
                        let row = format!("{} · {} · {} 样本", t.label, t.program, t.t_ms.len());
                        if ui.selectable_label(i == project.active, row).clicked() {
                            switch_to = Some(i);
                        }
                    }
                });
            ui.separator();
            let track = &project.tracks[project.active];
            ui.label(format!("标签：{}", track.label));
            ui.label(format!("程序：{}", track.program));
            ui.label(format!("机型：{}", track.robot_model));
            ui.label(format!(
                "样本：{}，t ∈ [{}..{}]ms",
                track.t_ms.len(),
                track.t_first(),
                track.t_max
            ));
            ui.separator();
            ui.label("备注（中文输入探针）：");
            let act = project.active;
            let note_resp = ui.add(
                egui::TextEdit::singleline(&mut project.notes[act])
                    .hint_text("中文备注")
                    .desired_width(f32::INFINITY),
            );
            if !*focus_note {
                note_resp.request_focus();
                *focus_note = true;
            }
        });

    // 工作台：机器人模型 / 程序回放 / 点位表
    // （业务全在 rgx_viz::studio，这里只摆控件；st 一次性借出来，避免 DerefMut 的借用重叠）
    let st = &mut studio.0;
    egui::Panel::left("studio_panel")
        .resizable(true)
        .default_size(330.0)
        .show(&mut viewport_ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("studio_panel_scroll")
                .show(ui, |ui| {
                    ui.heading("机器人 / 程序");
                    ui.label("教学场景（零依赖：内置合成模型 / 轨迹 / 障碍 / 限位）：");
                    let mut load_tpl: Option<TeachingTemplateId> = None;
                    ui.horizontal_wrapped(|ui| {
                        for id in TeachingTemplateId::ALL {
                            if ui
                                .button(id.title())
                                .on_hover_text(format!("{} · {}", id.summary(), id.description()))
                                .clicked()
                            {
                                load_tpl = Some(id);
                            }
                        }
                    });
                    if let Some(id) = load_tpl
                        && let Err(e) = st.load_template(id)
                    {
                        st.note(format!("教学场景载入失败：{e}"));
                    }
                    if let Some(rep) = &st.template_report {
                        ui.colored_label(
                            template_verdict_color(rep.verdict),
                            format!("● {}", rep.verdict.label()),
                        );
                        ui.label(format!("{}：{}", rep.title, rep.id.summary()));
                        for check in &rep.checks {
                            ui.colored_label(
                                health_section_color(check.status),
                                format!("{}：{} — {}", check.name, check.status, check.detail),
                            );
                        }
                    }
                    ui.separator();
                    ui.label("合成工程（*.rgxproj.json）:");
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.project)
                            .hint_text("工程快照 .rgxproj.json")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("打开工程…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.project,
                                "打开合成工程 .rgxproj.json",
                                &[
                                    ("合成工程 (*.rgxproj.json)", &["json"]),
                                    ("所有文件 (*.*)", &["*"]),
                                ],
                            )
                        {
                            paths.project = p.display().to_string();
                            match st.load_project_json(&p) {
                                Ok(()) => *sel = 0,
                                Err(e) => st.note(format!("工程载入失败：{e}")),
                            }
                        }
                        if ui.button("保存工程…").clicked()
                            && let Some(p) = save_file_dialog(
                                if paths.project.trim().is_empty() {
                                    "robot.rgxproj.json"
                                } else {
                                    paths.project.as_str()
                                },
                                "保存合成工程 .rgxproj.json",
                                "合成工程 (*.rgxproj.json)",
                                "json",
                            )
                        {
                            paths.project = p.display().to_string();
                            match st.export_project_json(&p) {
                                Ok(()) => st.note(format!("合成工程已保存：{}", p.display())),
                                Err(e) => st.note(format!("工程保存失败：{e}")),
                            }
                        }
                        if ui.button("载入取放演示").clicked() {
                            apply_studio_ops(st, "载入取放演示", &[StudioOp::LoadPickPlaceDemo]);
                        }
                    });

                    ui.separator();
                    ui.label(format!("障碍物（{} 个）:", st.obstacles.len()));
                    ui.horizontal_wrapped(|ui| {
                        ui.label("中心 X/Y/Z mm");
                        for v in &mut op_in.obstacle_center {
                            ui.add(egui::DragValue::new(v).speed(5.0));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("盒半边长");
                        ui.add(egui::DragValue::new(&mut op_in.half_mm).speed(1.0));
                        ui.label("圆柱半径");
                        ui.add(egui::DragValue::new(&mut op_in.radius_mm).speed(1.0));
                        ui.label("圆柱高");
                        ui.add(egui::DragValue::new(&mut op_in.height_mm).speed(1.0));
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("增盒").clicked() {
                            apply_studio_ops(
                                st,
                                "增盒",
                                &[StudioOp::AddBoxObstacle {
                                    center: op_in.obstacle_center,
                                    half_mm: op_in.half_mm,
                                }],
                            );
                        }
                        if ui.button("增圆柱").clicked() {
                            apply_studio_ops(
                                st,
                                "增圆柱",
                                &[StudioOp::AddCylinderObstacle {
                                    center: op_in.obstacle_center,
                                    radius_mm: op_in.radius_mm,
                                    height_mm: op_in.height_mm,
                                }],
                            );
                        }
                        if ui.button("清空障碍物").clicked() {
                            apply_studio_ops(st, "清空障碍物", &[StudioOp::ClearObstacles]);
                        }
                    });
                    for (i, ob) in st.obstacles.iter().enumerate() {
                        ui.small(format!("  #{i} {}", ob.label()));
                    }

                    ui.separator();
                    ui.label("示教快捷（StudioOp 事务）:");
                    ui.horizontal_wrapped(|ui| {
                        ui.label("新点名称");
                        ui.add(
                            egui::TextEdit::singleline(&mut op_in.teach_name).desired_width(90.0),
                        );
                        let row_count = st.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        let idx = (*sel).min(row_count.saturating_sub(1));
                        if ui
                            .button("工具朝下")
                            .on_hover_text("把当前选中点位姿态设为工具朝下（IK 重解）")
                            .clicked()
                        {
                            apply_studio_ops(
                                st,
                                "工具朝下",
                                &[StudioOp::ToolDown { point_index: idx }],
                            );
                        }
                        if ui
                            .button("示教当前 TCP")
                            .on_hover_text("把当前 TCP 位姿追加为新点位")
                            .clicked()
                        {
                            apply_studio_ops(
                                st,
                                "示教当前 TCP",
                                &[StudioOp::TeachCurrentTcp {
                                    name: op_in.teach_name.clone(),
                                    insert_at: None,
                                }],
                            );
                        }
                        if ui.button("删点").clicked() {
                            apply_studio_ops(
                                st,
                                "删点",
                                &[StudioOp::DeletePoint { point_index: idx }],
                            );
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("路径中心 X/Y/Z mm");
                        for v in &mut op_in.path_center {
                            ui.add(egui::DragValue::new(v).speed(5.0));
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("矩形宽/高");
                        ui.add(egui::DragValue::new(&mut op_in.rect_w_mm).speed(1.0));
                        ui.add(egui::DragValue::new(&mut op_in.rect_h_mm).speed(1.0));
                        ui.label("圆半径");
                        ui.add(egui::DragValue::new(&mut op_in.circle_r_mm).speed(1.0));
                        ui.label("采样点");
                        ui.add(egui::DragValue::new(&mut op_in.circle_points).speed(1.0));
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("生成矩形").clicked() {
                            apply_studio_ops(
                                st,
                                "生成矩形",
                                &[StudioOp::GenRectPath {
                                    center: op_in.path_center,
                                    width_mm: op_in.rect_w_mm,
                                    height_mm: op_in.rect_h_mm,
                                }],
                            );
                        }
                        if ui.button("生成圆形").clicked() {
                            apply_studio_ops(
                                st,
                                "生成圆形",
                                &[StudioOp::GenCirclePath {
                                    center: op_in.path_center,
                                    radius_mm: op_in.circle_r_mm,
                                    points: op_in.circle_points,
                                }],
                            );
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        let can_undo = st.op_undo_depth() > 0;
                        let can_redo = st.op_redo_depth() > 0;
                        if ui
                            .add_enabled(can_undo, egui::Button::new("事务撤销"))
                            .clicked()
                        {
                            if st.undo_ops() {
                                st.note("StudioOp 事务：撤销");
                            } else {
                                st.note("StudioOp 事务：无可撤销");
                            }
                        }
                        if ui
                            .add_enabled(can_redo, egui::Button::new("事务重做"))
                            .clicked()
                        {
                            if st.redo_ops() {
                                st.note("StudioOp 事务：重做");
                            } else {
                                st.note("StudioOp 事务：无可重做");
                            }
                        }
                        ui.label(format!(
                            "撤销 {} / 重做 {}",
                            st.op_undo_depth(),
                            st.op_redo_depth()
                        ));
                        let len = st.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        *sel = (*sel).min(len.saturating_sub(1));
                    });

                    ui.separator();
                    ui.label("常用机型（自动扫描本地 Robot Library）：");
                    let mut load_def: Option<std::path::PathBuf> = None;
                    ui.horizontal_wrapped(|ui| {
                        for entry in &quick.entries {
                            let hint = match &entry.path {
                                Some(p) => p.display().to_string(),
                                None => format!(
                                    "未在 {} 找到 {}-3d.def",
                                    quick.dir.display(),
                                    entry.stem
                                ),
                            };
                            if ui
                                .add_enabled(entry.path.is_some(), egui::Button::new(entry.label))
                                .on_hover_text(hint)
                                .clicked()
                            {
                                load_def = entry.path.clone();
                            }
                        }
                    });
                    if let Some(p) = load_def {
                        paths.def = p.display().to_string();
                        if let Err(e) = st.load_model(&p) {
                            st.note(format!("模型载入失败：{e}"));
                        }
                    }
                    ui.label("模型 .def：");
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.def)
                            .hint_text("…-3d.def")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("浏览…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.def,
                                "选择机器人模型 .def",
                                &[("FANUC 模型 (*.def)", &["def"]), ("所有文件 (*.*)", &["*"])],
                            )
                        {
                            paths.def = p.display().to_string();
                            if let Err(e) = st.load_model(&p) {
                                st.note(format!("模型载入失败：{e}"));
                            }
                        }
                        if ui.button("载入模型").clicked()
                            && let Err(e) = st.load_model(std::path::Path::new(paths.def.trim()))
                        {
                            st.note(format!("模型载入失败：{e}"));
                        }
                        if ui.button("载入示例（合成）").clicked() {
                            let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                                .join("../../tests/fixtures/synth6-3d.def");
                            paths.def = p.display().to_string();
                            if let Err(e) = st.load_model(&p) {
                                st.note(format!("示例模型载入失败：{e}"));
                            }
                        }
                    });
                    ui.label("程序 .ls / moves.json（走 rgx 子进程）：");
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.program)
                            .hint_text("PROG.LS")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("浏览…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.program,
                                "选择程序 .ls / moves.json",
                                &[
                                    ("FANUC 程序 (*.ls)", &["ls"]),
                                    ("轨迹 JSON (*.json)", &["json"]),
                                    ("所有文件 (*.*)", &["*"]),
                                ],
                            )
                        {
                            paths.program = p.display().to_string();
                            if let Err(e) = st.prepare_program(&p) {
                                st.note(format!("回放失败：{e}"));
                            }
                        }
                        if ui.button("生成并回放").clicked() {
                            let p = std::path::PathBuf::from(paths.program.trim());
                            if let Err(e) = st.prepare_program(&p) {
                                st.note(format!("回放失败：{e}"));
                            }
                        }
                        if ui.button("内置演示（J 段）").clicked()
                            && let Err(e) = st.load_demo()
                        {
                            st.note(format!("演示失败：{e}"));
                        }
                    });
                    ui.label("或直接载入 traj.jsonl：");
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.traj)
                            .hint_text("traj.jsonl")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("浏览…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.traj,
                                "选择 traj.jsonl",
                                &[
                                    ("轨迹 JSONL (*.jsonl)", &["jsonl"]),
                                    ("所有文件 (*.*)", &["*"]),
                                ],
                            )
                        {
                            paths.traj = p.display().to_string();
                            if let Err(e) = st.load_traj(&p) {
                                st.note(format!("载入 traj 失败：{e}"));
                            }
                        }
                        if ui.button("载入 traj.jsonl").clicked() {
                            let p = std::path::PathBuf::from(paths.traj.trim());
                            if let Err(e) = st.load_traj(&p) {
                                st.note(format!("载入 traj 失败：{e}"));
                            }
                        }
                    });

                    ui.separator();
                    ui.label("程序体检（调 rgx check 同源）：");
                    if ui.button("一键体检").clicked() {
                        let _ = st.health_check();
                    }
                    if let Some(rep) = &st.health {
                        ui.colored_label(
                            verdict_color(rep.verdict),
                            format!("● {}", rep.verdict.label()),
                        );
                        if let Some(err) = &rep.error {
                            ui.colored_label(egui::Color32::from_rgb(230, 80, 80), err.as_str());
                        }
                        if !rep.reach_summary.is_empty() {
                            ui.label(format!("{} · 机型 {}", rep.reach_summary, rep.model));
                        }
                        for sec in &rep.sections {
                            let text = match &sec.reason {
                                Some(r) => format!("{}：{} — {}", sec.name, sec.status, r),
                                None => format!("{}：{}", sec.name, sec.status),
                            };
                            ui.colored_label(health_section_color(&sec.status), text);
                        }
                        if st.points.as_ref().is_some_and(|p| p.dirty) {
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 190, 70),
                                "点位表已修改：体检结果可能过期，请重新一键体检",
                            );
                        }
                    }

                    ui.separator();
                    ui.label("连杆网格（本地 STL/OBJ；厂商 CAD 不入库）：");
                    let links = st.model.as_ref().map(|m| m.model.links.len()).unwrap_or(0);
                    if links > 0 {
                        if *link_sel >= links {
                            *link_sel = 0;
                        }
                        ui.add(egui::Slider::new(&mut *link_sel, 0..=links - 1).text("节号"));
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.mesh)
                            .hint_text("link1.stl / link1.obj")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("浏览…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.mesh,
                                "选择连杆网格 STL/OBJ",
                                &[
                                    ("网格 (*.stl;*.obj)", &["stl", "obj"]),
                                    ("所有文件 (*.*)", &["*"]),
                                ],
                            )
                        {
                            paths.mesh = p.display().to_string();
                            if let Err(e) = st.import_link_mesh(*link_sel, &p) {
                                st.note(format!("导入失败：{e}"));
                            }
                        }
                        if ui.button("导入到该节").clicked() {
                            let p = std::path::PathBuf::from(paths.mesh.trim());
                            if let Err(e) = st.import_link_mesh(*link_sel, &p) {
                                st.note(format!("导入失败：{e}"));
                            }
                        }
                        if ui.button("恢复占位几何").clicked()
                            && let Err(e) = st.reset_placeholder()
                        {
                            st.note(format!("恢复失败：{e}"));
                        }
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut paths.rig)
                            .hint_text("rig.json（多节 triangle_soup）")
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("浏览…").clicked()
                            && let Some(p) = open_file_dialog(
                                &paths.rig,
                                "选择 rig.json",
                                &[("rig JSON (*.json)", &["json"]), ("所有文件 (*.*)", &["*"])],
                            )
                        {
                            paths.rig = p.display().to_string();
                            if let Err(e) = st.load_rig(&p) {
                                st.note(format!("载入 rig 失败：{e}"));
                            }
                        }
                        if ui.button("载入 rig.json").clicked() {
                            let p = std::path::PathBuf::from(paths.rig.trim());
                            if let Err(e) = st.load_rig(&p) {
                                st.note(format!("载入 rig 失败：{e}"));
                            }
                        }
                    });

                    ui.separator();
                    let dur = st.traj.as_ref().map(|t| t.duration_s).unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut st.playback.playing, "播放");
                        ui.add(egui::Slider::new(&mut st.playback.speed, 0.1..=3.0).text("倍速"));
                        ui.label(format!("t = {:.2}s / {:.2}s", st.playback.t_s, dur));
                    });
                    if dur > 0.0 {
                        ui.add(
                            egui::Slider::new(&mut st.playback.t_s, 0.0..=dur).text("时间轴 t (s)"),
                        );
                    }

                    ui.separator();
                    match st.model.as_ref() {
                        Some(m) => {
                            ui.label(format!(
                                "机型：{} · {} 节 · {} 轴",
                                m.model.name,
                                m.model.links.len(),
                                m.model.joint_count()
                            ));
                        }
                        None => {
                            ui.label("还没有模型（占位几何 = 程序生成，非厂商 CAD）");
                        }
                    }
                    if let Some(t) = st.traj.as_ref() {
                        ui.label(format!(
                            "轨迹：{} 段 · {} 采样 · {:.2}s",
                            t.move_count,
                            t.points.len(),
                            t.duration_s
                        ));
                    }
                    if let Some(tcp) = st.tcp() {
                        ui.label(format!(
                            "TCP：X {:.1} Y {:.1} Z {:.1} mm（FK 未与 ROBOGUIDE 标定）",
                            tcp[0], tcp[1], tcp[2]
                        ));
                    }

                    ui.separator();
                    ui.label("点位表（每段的目标点）：");
                    let before_edit = st.point_snapshot();
                    let mut point_edit_changed = false;
                    let mut joints_edit: Option<(usize, [f64; 6])> = None;
                    let mut joint_drag_started = false;
                    let mut joint_drag_stopped = false;
                    let mut undo_clicked = false;
                    let mut redo_clicked = false;
                    if let Some(p) = st.points.as_mut() {
                        ui.horizontal(|ui| {
                            let can_undo = p.undo_depth() > 0;
                            let can_redo = p.redo_depth() > 0;
                            if ui
                                .add_enabled(can_undo, egui::Button::new("撤销 Ctrl+Z"))
                                .clicked()
                            {
                                undo_clicked = true;
                            }
                            if ui
                                .add_enabled(can_redo, egui::Button::new("重做 Ctrl+Y"))
                                .clicked()
                            {
                                redo_clicked = true;
                            }
                        });
                        ui.label(p.summary());
                        ui.label("程序名（ASCII 字母开头，其余字母/数字/下划线，长度≤ 36；≤12 与必须含数字为团队约定提示）：");
                        {
                            let old_name = p.program_name.clone();
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut p.program_name)
                                        .desired_width(f32::INFINITY),
                                )
                                .changed()
                                && p.program_name != old_name
                            {
                                point_edit_changed = true;
                            }
                        }
                        let name_check = validate_program_name(&p.program_name);
                        if name_check.valid {
                            ui.colored_label(egui::Color32::from_rgb(90, 200, 120), "程序名合规");
                        } else {
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 190, 70),
                                name_check.message(),
                            );
                            if let Some(suggest) = &name_check.suggestion
                                && ui.button(format!("采用建议名 {suggest}")).clicked()
                            {
                                p.program_name = suggest.clone();
                                point_edit_changed = true;
                            }
                            if p.dirty && !name_check.valid {
                                ui.colored_label(
                                    egui::Color32::from_rgb(230, 80, 80),
                                    "程序名不合规：导出已被拦（格式提示见上）",
                                );
                            }
                        }
                        egui::ScrollArea::vertical()
                            .id_salt("studio_points")
                            .max_height(140.0)
                            .show(ui, |ui| {
                                for (i, row) in p.rows.iter().enumerate() {
                                    let line = format!(
                                        "{} · t={:.2}s · J1={:.1}°",
                                        row.name, row.t_s, row.joints[0]
                                    );
                                    if ui.selectable_label(*sel == i, line).clicked() {
                                        *sel = i;
                                    }
                                }
                            });
                        if *sel < p.rows.len() {
                            let before_j = p.rows[*sel].joints;
                            let mut j = before_j;
                            let mut changed = false;
                            for (k, v) in j.iter_mut().enumerate() {
                                let resp = ui.add(
                                    egui::Slider::new(v, -180.0..=180.0)
                                        .text(format!("J{}", k + 1)),
                                );
                                if resp.drag_started() {
                                    joint_drag_started = true;
                                }
                                if resp.changed() {
                                    changed = true;
                                }
                                if resp.drag_stopped() {
                                    joint_drag_stopped = true;
                                }
                            }
                            if changed && j != before_j {
                                joints_edit = Some((*sel, j));
                            }
                        }
                        let name_ok = validate_program_name(&p.program_name).valid;
                        ui.horizontal(|ui| {
                            if ui.button("在 3D 预览该点位").clicked() && *sel < p.rows.len()
                            {
                                st.joints = p.rows[*sel].joints.to_vec();
                                st.follow_traj = false;
                            }
                            if ui
                                .add_enabled(name_ok, egui::Button::new("导出 moves.json"))
                                .clicked()
                            {
                                let out = default_export_path(&p.program_name, "moves.json");
                                export_dialog.open = true;
                                export_dialog.is_ls = false;
                                export_dialog.path = out.display().to_string();
                                export_dialog.error = None;
                            }
                        });
                        if ui
                            .add_enabled(name_ok, egui::Button::new("导出 .ls（rgx emit）"))
                            .clicked()
                        {
                            let out = default_export_path(&p.program_name, "ls");
                            export_dialog.open = true;
                            export_dialog.is_ls = true;
                            export_dialog.path = out.display().to_string();
                            export_dialog.error = None;
                        }
                    } else {
                        ui.label("（没有点位表：先载入轨迹）");
                    }
                    if undo_clicked {
                        st.undo_point_edit();
                        let len = st.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        *sel = (*sel).min(len.saturating_sub(1));
                    }
                    if redo_clicked {
                        st.redo_point_edit();
                        let len = st.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        *sel = (*sel).min(len.saturating_sub(1));
                    }
                    if joint_drag_started {
                        st.begin_point_drag();
                    }
                    if let Some((idx, j)) = joints_edit
                        && let Err(e) = st.edit_point_joints(idx, j)
                    {
                        st.note(format!("关节编辑失败：{e}"));
                    }
                    if joint_drag_stopped {
                        st.end_point_drag();
                    }
                    if point_edit_changed {
                        if let Some(before) = before_edit
                            && st.commit_point_edit(before)
                        {
                            // 已把改动前的完整快照压入撤销栈
                        }
                        st.live_ik = None;
                    }

                    // 薄壳 TCP 控件：X/Y/Z/W/P/R 拖动 → Studio 快 IK 实时反馈（红/黄/绿）
                    if st.points.as_ref().is_some_and(|p| !p.rows.is_empty()) {
                        ui.separator();
                        ui.label("TCP 拖动（X/Y/Z/W/P/R，快 IK 实时反馈）：");
                        ui.horizontal_wrapped(|ui| {
                            if st.obstacles.is_empty() {
                                ui.colored_label(
                                    egui::Color32::from_rgb(230, 190, 70),
                                    "障碍模型：缺（碰撞未查 ⇒ 黄 INCOMPLETE）",
                                );
                            } else {
                                let labels: Vec<&str> =
                                    st.obstacles.iter().map(|ob| ob.label()).collect();
                                ui.colored_label(
                                    egui::Color32::from_rgb(90, 200, 120),
                                    format!(
                                        "障碍模型：{} 个（{}）（已查 TCP r=20mm 球 vs 障碍；不查连杆/自碰撞）",
                                        st.obstacles.len(),
                                        labels.join("；")
                                    ),
                                );
                            }
                        });
                        let row_count = st.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                        let idx = (*sel).min(row_count.saturating_sub(1));
                        if let Some(row) = st.points.as_ref().and_then(|p| p.rows.get(idx)).cloned()
                        {
                            let mut comps = [
                                row.tcp[0],
                                row.tcp[1],
                                row.tcp[2],
                                row.tcp_wpr[0],
                                row.tcp_wpr[1],
                                row.tcp_wpr[2],
                            ];
                            let labels = ["X", "Y", "Z", "W", "P", "R"];
                            let mut tcp_changed = false;
                            let mut tcp_drag_started = false;
                            let mut tcp_drag_stopped = false;
                            ui.horizontal_wrapped(|ui| {
                                for (i, label) in labels.iter().enumerate() {
                                    ui.label(*label);
                                    let speed = if i < 3 { 1.0 } else { 0.5 };
                                    let resp =
                                        ui.add(egui::DragValue::new(&mut comps[i]).speed(speed));
                                    if resp.drag_started() {
                                        tcp_drag_started = true;
                                    }
                                    if resp.changed() {
                                        tcp_changed = true;
                                    }
                                    if resp.drag_stopped() {
                                        tcp_drag_stopped = true;
                                    }
                                }
                            });
                            if tcp_drag_started {
                                st.begin_point_drag();
                            }
                            if tcp_changed {
                                let pose = Pose::new(
                                    comps[0], comps[1], comps[2], comps[3], comps[4], comps[5],
                                );
                                if let Err(e) = st.edit_point_tcp(idx, pose) {
                                    st.note(format!("TCP 编辑失败：{e}"));
                                }
                            }
                            if tcp_drag_stopped {
                                st.end_point_drag();
                            }
                        }
                        if let Some(rep) = &st.live_ik {
                            ui.colored_label(
                                live_verdict_color(rep.verdict),
                                format!("● {}", rep.summary_line()),
                            );
                            for note in &rep.notes {
                                ui.label(format!("  · {note}"));
                            }
                        }
                    }
                    if let Some(c) = &st.ls_compat {
                        let color = if c.loadable {
                            egui::Color32::from_rgb(90, 200, 120)
                        } else {
                            egui::Color32::from_rgb(230, 80, 80)
                        };
                        ui.colored_label(
                            color,
                            format!(
                                "rg_loadable = {}（{}）",
                                c.loadable,
                                if c.loadable { "绿" } else { "红" }
                            ),
                        );
                        if let Some(err) = &c.error {
                            ui.colored_label(egui::Color32::from_rgb(230, 80, 80), err.as_str());
                        }
                        if !c.codes.is_empty() {
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 80, 80),
                                format!("错因码：{}", c.codes.join(", ")),
                            );
                        }
                        for r in &c.reasons {
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 80, 80),
                                format!("  - {r}"),
                            );
                        }
                        if st.points.as_ref().is_some_and(|p| p.dirty) {
                            ui.colored_label(
                                egui::Color32::from_rgb(230, 190, 70),
                                "点位已改：rg_loadable 结果可能过期",
                            );
                        }
                    }

                    ui.separator();
                    ui.label("日志：");
                    let start = st.log.len().saturating_sub(6);
                    for line in &st.log[start..] {
                        ui.label(line.as_str());
                    }
                });
        });

    // 保存弹窗：导出前让用户确认/修改路径，错误留在弹窗里不吞
    if export_dialog.open {
        let mut keep_open = true;
        let ls_name = st
            .points
            .as_ref()
            .map(|p| p.program_name.clone())
            .unwrap_or_default();
        let title = if export_dialog.is_ls {
            "保存 .ls"
        } else {
            "保存 moves.json"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut keep_open)
            .show(ctx, |ui| {
                ui.label("导出路径：");
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut export_dialog.path).desired_width(380.0),
                    );
                    if ui.button("选择位置…").clicked() {
                        let (title, filter_name, ext) = if export_dialog.is_ls {
                            ("选择 .ls 保存位置", "FANUC 程序 (*.ls)", "ls")
                        } else {
                            ("选择 moves.json 保存位置", "moves.json (*.json)", "json")
                        };
                        if let Some(p) =
                            save_file_dialog(&export_dialog.path, title, filter_name, ext)
                        {
                            export_dialog.path = p.display().to_string();
                            export_dialog.error = None;
                        }
                    }
                });
                if export_dialog.is_ls && !ls_name.is_empty() {
                    ui.small(format!(
                        "提示：FANUC 要求 /PROG 名 = 文件名，.ls 文件名须为 {ls_name}.ls"
                    ));
                }
                if export_dialog.is_ls {
                    ui.separator();
                    ui.label("导出前 .ls diff（相对载入基线）：");
                    if let Some(p) = st.points.as_ref() {
                        let lines = p.export_diff_lines();
                        if lines.is_empty() {
                            ui.small("（相对载入基线无变化）");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("ls_export_diff")
                                .max_height(130.0)
                                .show(ui, |ui| {
                                    for line in &lines {
                                        let color = if line.starts_with('+') {
                                            egui::Color32::from_rgb(90, 200, 120)
                                        } else if line.starts_with('-') {
                                            egui::Color32::from_rgb(230, 80, 80)
                                        } else {
                                            egui::Color32::from_rgb(200, 200, 200)
                                        };
                                        ui.colored_label(
                                            color,
                                            egui::RichText::new(line).monospace(),
                                        );
                                    }
                                });
                        }
                    } else {
                        ui.small("没有点位表");
                    }
                }
                if let Some(err) = &export_dialog.error {
                    ui.colored_label(egui::Color32::from_rgb(220, 80, 80), err);
                }
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() {
                        let raw = export_dialog.path.trim().to_string();
                        if raw.is_empty() {
                            export_dialog.error = Some("导出路径不能为空".to_owned());
                        } else {
                            let mut p = std::path::PathBuf::from(&raw);
                            if export_dialog.is_ls && p.extension().is_none() {
                                p.set_extension("ls");
                                export_dialog.path = p.display().to_string();
                            }
                            let res: Result<(), String> = if export_dialog.is_ls {
                                st.export_points_ls(&p).map(|_| ())
                            } else {
                                st.export_points_moves(&p)
                            };
                            match res {
                                Ok(_) => {
                                    export_dialog.open = false;
                                    export_dialog.error = None;
                                }
                                Err(e) => {
                                    eprintln!("导出失败：{e}");
                                    export_dialog.error = Some(e);
                                }
                            }
                        }
                    }
                    if ui.button("取消").clicked() {
                        export_dialog.open = false;
                        export_dialog.error = None;
                    }
                });
            });
        if !keep_open {
            export_dialog.open = false;
            export_dialog.error = None;
        }
    }

    // 顶栏：播放控制
    egui::Panel::top("top_panel").show(&mut viewport_ui, |ui| {
        let track = &project.tracks[project.active];
        ui.horizontal(|ui| {
            ui.checkbox(&mut play.playing, "播放");
            ui.add(egui::Slider::new(&mut play.speed, 0.1..=4.0).text("倍速"));
            ui.label(format!("t = {} ms", play.t));
            ui.label(format!("/ {} ms", track.t_max));
        });
        let track = &project.tracks[project.active];
        ui.horizontal(|ui| {
            ui.add(
                egui::Slider::new(&mut play.t, track.t_first()..=track.t_max).text("时间轴 t (ms)"),
            );
            if ui.button("重置视角").clicked() {
                orbit.0.reset();
                for mut tf in &mut q_cam {
                    *tf = orbit_transform(&orbit.0);
                }
            }
        });
    });

    // 底栏：J 读数
    egui::Panel::bottom("bottom_panel").show(&mut viewport_ui, |ui| {
        let track = &project.tracks[project.active];
        let j = track.joints_at(play.t);
        ui.horizontal(|ui| {
            ui.label("关节角：");
            for (i, v) in j.iter().enumerate() {
                ui.label(format!("J{}: {:9.3}°", i + 1, v));
            }
        });
    });

    // 点位编辑撤销/重做快捷键：Ctrl+Z 撤销；Ctrl+Y 或 Ctrl+Shift+Z 重做。
    let (undo_key, redo_key) = ctx.input(|i| {
        let cmd = i.modifiers.command;
        let z = i.key_pressed(egui::Key::Z);
        let y = i.key_pressed(egui::Key::Y);
        (
            cmd && z && !i.modifiers.shift,
            cmd && (y || (z && i.modifiers.shift)),
        )
    });
    if undo_key && st.undo_point_edit() {
        st.note("点位编辑：撤销（Ctrl+Z）");
    }
    if redo_key && st.redo_point_edit() {
        st.note("点位编辑：重做");
    }

    // PageUp/PageDown = 切报告（不受备注焦点影响；点击树节点同效，供快操与自动化共用）
    let nav = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::PageUp),
            i.key_pressed(egui::Key::PageDown),
        )
    });
    let n = project.tracks.len();
    match nav {
        (true, _) => switch_to = Some((project.active + n - 1) % n),
        (_, true) => switch_to = Some((project.active + 1) % n),
        _ => {}
    }

    // 切换报告：重置播放头（取景由 reframe_on_switch 收口）
    if let Some(i) = switch_to {
        project.active = i;
        play.t = project.tracks[i].t_first();
        play.playing = true;
    }
    Ok(())
}

/// 报告切换时重构相机取景 + 游标球缩放 + 改窗口标题（Local 记上次索引，仅切换帧执行）。
fn reframe_on_switch(
    mut last: Local<Option<usize>>,
    project: Res<Project>,
    mut frame: ResMut<Framing>,
    mut orbit: ResMut<OrbitRes>,
    mut q_cam: Query<&mut Transform, (With<Camera3d>, Without<CursorMarker>)>,
    mut q_cursor: Query<&mut Transform, With<CursorMarker>>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if *last == Some(project.active) {
        return;
    }
    *last = Some(project.active);
    let track = &project.tracks[project.active];
    let (center, radius) = framing(track);
    frame.radius = radius;
    orbit.0.set_frame(studio_v3(center), radius);
    for mut tf in &mut q_cam {
        *tf = orbit_transform(&orbit.0);
    }
    for mut tf in &mut q_cursor {
        tf.scale = Vec3::splat(cursor_scale(radius));
    }
    window.title = format!(
        "rgx workbench (M1) — {} · {} 报告",
        track.label,
        project.tracks.len()
    );
}

// ---------- 工作台模式：机器人模型 + 程序回放（业务在 rgx_viz::studio） ----------

/// 推进时间轴（真实的 `Time` 间隔；暂停时不推进）。
fn studio_tick(time: Res<Time>, mut studio: ResMut<StudioRes>) {
    studio.0.step(time.delta_secs_f64());
}

/// 画连杆线框 + 骨架 + **TCP 空间**幽灵线 + TCP 十字。
fn studio_gizmos(mut gizmos: Gizmos, studio: Res<StudioRes>, framing: Res<Framing>) {
    // 障碍物：逐项遍历 `Studio::obstacles` 渲染三角网格线框（兼容镜像 `obstacle` 不再读）。
    for (i, ob) in studio.0.obstacles.iter().enumerate() {
        let color = if i % 2 == 0 {
            Color::srgb(0.95, 0.35, 0.25)
        } else {
            Color::srgb(0.95, 0.70, 0.25)
        };
        let mesh = ob.mesh();
        let verts = mesh.vertices();
        for tri in mesh.triangles() {
            let a = v3f(verts[tri[0] as usize]);
            let b = v3f(verts[tri[1] as usize]);
            let c = v3f(verts[tri[2] as usize]);
            gizmos.line(a, b, color);
            gizmos.line(b, c, color);
            gizmos.line(c, a, color);
        }
    }
    let Ok(frame) = studio.0.frame() else {
        return;
    };
    // 连杆：真三角面的边（不是实体网格，也不是伪 3D —— 见 studio/scene.rs 头注释）
    for edge in &frame.wire {
        gizmos.line(v3(edge.a), v3(edge.b), band(edge.color));
    }
    // 骨架：相邻节世界原点连线
    for (a, b) in frame.skeleton() {
        gizmos.line(v3(a), v3(b), Color::srgb(0.78, 0.78, 0.82));
    }
    // TCP 幽灵线：走过的亮、未走到的暗（数据来自 traj 的 tcp 字段 = 真实 FK）
    let trail = studio
        .0
        .traj
        .as_ref()
        .map(|t| t.trail())
        .unwrap_or_default();
    let done = studio.0.trail_done();
    for (i, seg) in trail.windows(2).enumerate() {
        let color = if i < done {
            Color::srgb(1.0, 0.62, 0.25)
        } else {
            Color::srgb(0.42, 0.34, 0.24)
        };
        // `trail` 是 `[f64; 3]`（studio 口径，与 rgx-kin 同源）⇒ 必须走 `v3f`。
        gizmos.line(v3f(seg[0]), v3f(seg[1]), color);
    }
    // TCP 十字：尺寸随取景半径缩放（固定尺寸在小场景里会吞掉一切，附录 C 实测）
    let s = (framing.radius * 0.03).clamp(0.02, 0.15);
    let p = v3f([frame.tcp[0], frame.tcp[1], frame.tcp[2]]);
    let c = Color::srgb(1.0, 0.4, 0.3);
    gizmos.line(p - Vec3::X * s, p + Vec3::X * s, c);
    gizmos.line(p - Vec3::Y * s, p + Vec3::Y * s, c);
    gizmos.line(p - Vec3::Z * s, p + Vec3::Z * s, c);
}

/// 模型/轨迹换了（`Studio::version` 变了）→ 重新取景。
fn studio_reframe(
    mut last: Local<Option<u64>>,
    studio: Res<StudioRes>,
    mut frame: ResMut<Framing>,
    mut orbit: ResMut<OrbitRes>,
    mut q_cam: Query<&mut Transform, (With<Camera3d>, Without<CursorMarker>)>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let ver = studio.0.version;
    if *last == Some(ver) {
        return;
    }
    *last = Some(ver);
    if let Some(m) = &studio.0.model {
        window.title = format!(
            "rgx workbench (M1) — {} · {} 节 / {} 轴",
            m.model.name,
            m.model.links.len(),
            m.model.joint_count()
        );
    }
    let Ok(f) = studio.0.frame() else {
        return;
    };
    let (lo, hi) = f.bounds;
    let center = Vec3::new(
        ((lo[0] + hi[0]) * 0.5) as f32,
        ((lo[1] + hi[1]) * 0.5) as f32,
        ((lo[2] + hi[2]) * 0.5) as f32,
    );
    let d = Vec3::new(
        (hi[0] - lo[0]) as f32,
        (hi[1] - lo[1]) as f32,
        (hi[2] - lo[2]) as f32,
    );
    let radius = (d.length() * 0.5 * FRAMING_MARGIN).max(1.0);
    frame.radius = radius;
    orbit.0.set_frame(studio_v3(center), radius);
    for mut tf in &mut q_cam {
        *tf = orbit_transform(&orbit.0);
    }
}

/// 3D 相机鼠标交互：左/右键轨道旋转、中键平移、滚轮缩放；
/// 只在 egui **不需要指针输入**（`!wants_pointer_input()`）时响应，
/// 拖左侧关节滑杆 / 面板控件时不会带偏视角。
fn camera_controls(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    egui_wants: Res<EguiWantsInput>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut orbit: ResMut<OrbitRes>,
    mut q_cam: Query<&mut Transform, (With<Camera3d>, Without<CursorMarker>)>,
) {
    if egui_wants.wants_pointer_input() {
        return;
    }
    let height = windows
        .single()
        .map(|w| w.resolution.height())
        .unwrap_or(700.0);
    let mut changed = false;
    if motion.delta != Vec2::ZERO {
        if mouse_buttons.pressed(MouseButton::Left) || mouse_buttons.pressed(MouseButton::Right) {
            orbit.0.orbit(motion.delta.x, motion.delta.y);
            changed = true;
        } else if mouse_buttons.pressed(MouseButton::Middle) {
            orbit.0.pan(motion.delta.x, motion.delta.y, height);
            changed = true;
        }
    }
    if scroll.delta.y != 0.0 {
        let sy = match scroll.unit {
            MouseScrollUnit::Line => scroll.delta.y,
            MouseScrollUnit::Pixel => scroll.delta.y / 40.0,
        };
        orbit.0.zoom_by(sy);
        changed = true;
    }
    if changed {
        for mut tf in &mut q_cam {
            *tf = orbit_transform(&orbit.0);
        }
    }
}

fn v3(p: [f32; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn v3f(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

fn band(c: [u8; 3]) -> Color {
    Color::srgb(
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
    )
}
