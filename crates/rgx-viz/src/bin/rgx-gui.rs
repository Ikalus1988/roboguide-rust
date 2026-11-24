//! rgx-gui — M1 工作台竖切（Bevy + egui）。
//!
//! 用法：`rgx-gui <report.json>`（golden 报告；多报告与工程管理在 M1 后续迭代）。
//! 本切片：3D 关节空间幽灵线 + 逐时刻游标 + 时间轴动画 + egui 侧栏（读数/播放/
//! 备注）。口径同 `docs/p2-workbench-charter.md` 附录 A（TCP 空间线待 P3 FK）。
//!
//! 构建：`cargo run -p rgx-viz --features workbench --bin rgx-gui -- <report.json>`
//! （workbench feature 显式启用，门禁快层不拉 Bevy）。

use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass, egui};
use rgx_drive::golden::GoldenReport;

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
}

#[derive(Resource)]
struct Play {
    t: u64,
    playing: bool,
    speed: f64,
}

#[derive(Component)]
struct CursorMarker;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = match args.first() {
        Some(p) => p.clone(),
        None => {
            eprintln!("usage: rgx-gui <report.json>");
            std::process::exit(2);
        }
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("FAIL read {path}: {e}");
            std::process::exit(1);
        }
    };
    let rep: GoldenReport = match rgx_drive::golden::parse(&text) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL parse {path}: {e}");
            std::process::exit(1);
        }
    };
    if rep.samples.is_empty() {
        eprintln!("FAIL {path}: empty samples");
        std::process::exit(1);
    }
    let label = std::path::Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rep.program.clone());
    let t_ms: Vec<u64> = rep.samples.iter().map(|s| s.t_ms).collect();
    let joints: Vec<[f64; 6]> = rep.samples.iter().map(|s| s.j_deg).collect();
    let t_max = *t_ms.last().unwrap();
    let track = Track {
        label: label.clone(),
        program: rep.program.clone(),
        robot_model: rep.robot_model.clone(),
        t_ms,
        joints,
        t_max,
    };
    let t0 = t_ms_first(&track);

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("rgx workbench (M1) — {label}"),
                ..default()
            }),
            ..default()
        }))
        .add_plugins(EguiPlugin::default())
        .insert_resource(track)
        .insert_resource(Play {
            t: t0,
            playing: true,
            speed: 1.0,
        })
        .add_systems(Startup, setup)
        .add_systems(Update, (animate, draw_track_gizmos))
        .add_systems(EguiPrimaryContextPass, (setup_cjk_font, ui_panel).chain())
        .run();
}

fn t_ms_first(track: &Track) -> u64 {
    track.t_ms.first().copied().unwrap_or(0)
}

fn setup(
    mut commands: Commands,
    track: Res<Track>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // 相机按轨迹包围盒取景（防轨迹小尺度时全缩在球后不可见）
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for &t in &track.t_ms {
        let p = track.point_at(t);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let center = (lo + hi) * 0.5;
    let radius = ((hi - lo).length() * 0.5).max(1.0);
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(center.x, center.y + radius * 0.8, center.z + radius * 2.4)
            .looking_at(center, Vec3::Y),
    ));
    commands.spawn((PointLight::default(), Transform::from_xyz(4.0, 8.0, 4.0)));
    commands.spawn((
        CursorMarker,
        Mesh3d(meshes.add(Sphere::new(0.25))),
        MeshMaterial3d(materials.add(StandardMaterial::from(Color::srgb(1.0, 0.35, 0.3)))),
        Transform::from_translation(center),
    ));
}

fn animate(
    time: Res<Time>,
    track: Res<Track>,
    mut play: ResMut<Play>,
    mut q: Query<&mut Transform, With<CursorMarker>>,
) {
    if play.playing {
        let adv = (time.delta_secs_f64() * 1000.0 * play.speed) as u64;
        play.t = play.t.saturating_add(adv.max(1));
        if play.t > track.t_max {
            play.t = t_ms_first(&track);
        }
    }
    let p = track.point_at(play.t);
    for mut tf in &mut q {
        tf.translation = p;
    }
}

fn draw_track_gizmos(mut gizmos: Gizmos, track: Res<Track>, play: Res<Play>) {
    let pts: Vec<Vec3> = track.t_ms.iter().map(|&t| track.point_at(t)).collect();
    gizmos.linestrip(pts, Color::srgb(0.2, 0.9, 0.9));
    // 坐标轴参考线（原点）
    let a = 1.5;
    gizmos.line(Vec3::ZERO, Vec3::X * a, Color::srgb(1.0, 0.2, 0.2));
    gizmos.line(Vec3::ZERO, Vec3::Y * a, Color::srgb(0.2, 1.0, 0.2));
    gizmos.line(Vec3::ZERO, Vec3::Z * a, Color::srgb(0.3, 0.5, 1.0));
    // 当前时刻十字线
    let p = track.point_at(play.t);
    let s = 0.35;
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

fn ui_panel(
    mut contexts: EguiContexts,
    track: Res<Track>,
    mut play: ResMut<Play>,
    mut note: Local<String>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    // egui 0.36 面板 API 重构（Panel 只作用于 Ui，Context 直挂已废弃）——
    // M1 切片用固定窗当控制台（bevy_egui 示例实证路径），面板化留 M1 后续。
    egui::Window::new("rgx workbench — M1")
        .fixed_pos([8.0, 8.0])
        .default_width(300.0)
        .show(ctx, |ui| {
            ui.heading("rgx workbench — M1");
            ui.label(format!("标签：{}", track.label));
            ui.label(format!("程序：{}", track.program));
            ui.label(format!("机型：{}", track.robot_model));
            ui.label(format!(
                "样本：{}，t ∈ [{}..{}]ms",
                track.t_ms.len(),
                t_ms_first(&track),
                track.t_max
            ));
            ui.separator();
            ui.checkbox(&mut play.playing, "播放");
            ui.add(egui::Slider::new(&mut play.speed, 0.1..=4.0).text("倍速"));
            ui.add(egui::Slider::new(&mut play.t, t_ms_first(&track)..=track.t_max).text("t (ms)"));
            ui.separator();
            ui.heading("关节角（当前时刻）");
            let j = track.joints_at(play.t);
            egui::Grid::new("joints").striped(true).show(ui, |ui| {
                for (i, v) in j.iter().enumerate() {
                    ui.label(format!("J{}", i + 1));
                    ui.label(format!("{v:9.3} deg"));
                    ui.end_row();
                }
            });
            ui.separator();
            ui.label("备注（中文输入探针）：");
            ui.text_edit_singleline(&mut *note);
        });
    Ok(())
}
