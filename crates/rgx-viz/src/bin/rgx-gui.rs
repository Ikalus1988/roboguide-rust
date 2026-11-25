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

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use egui::{LayerId, Ui, UiBuilder};
use rgx_drive::golden::GoldenReport;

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

#[derive(Component)]
struct CursorMarker;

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

fn camera_transform(center: Vec3, radius: f32) -> Transform {
    Transform::from_xyz(center.x, center.y + radius * 0.8, center.z + radius * 2.4)
        .looking_at(center, Vec3::Y)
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
    // 可选开关（G2.3 确定性出图用）：--track <i> 初始选中第 i 报告；--t <ms> 定格在该时刻启动
    let mut paths: Vec<String> = Vec::new();
    let mut track_idx: usize = 0;
    let mut freeze_t: Option<u64> = None;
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
            _ => paths.push(a),
        }
    }
    if paths.is_empty() {
        eprintln!("usage: rgx-gui <report.json | dir>... [--track N] [--t MS]");
        std::process::exit(2);
    }
    let tracks = match load_tracks(&paths) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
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
    let radius0 = framing(&tracks[track_idx]).1;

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
        .add_systems(Startup, setup)
        .add_systems(Update, (animate, draw_track_gizmos))
        .add_systems(
            EguiPrimaryContextPass,
            (setup_cjk_font, ui_layout, reframe_on_switch).chain(),
        )
        .run();
}

fn setup(
    mut commands: Commands,
    project: Res<Project>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let track = &project.tracks[project.active];
    let (center, radius) = framing(track);
    commands.spawn((Camera3d::default(), camera_transform(center, radius)));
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
) {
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
fn ui_layout(
    mut contexts: EguiContexts,
    mut project: ResMut<Project>,
    mut play: ResMut<Play>,
    mut focus_note: Local<bool>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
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
        ui.add(egui::Slider::new(&mut play.t, track.t_first()..=track.t_max).text("时间轴 t (ms)"));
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
    for mut tf in &mut q_cam {
        *tf = camera_transform(center, radius);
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
