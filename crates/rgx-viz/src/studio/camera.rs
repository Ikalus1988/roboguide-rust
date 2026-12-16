//! 轨道相机（Orbit）：绕 `target` 转，`yaw/pitch/dist` 三个数就是全部状态。
//!
//! 为什么窗口里要有这一份：`rgx-gui` 的 Bevy 相机照常工作（人腿），但**本机没有显示器**，
//! 而「相机 → 屏幕坐标」本身是纯数学 ⇒ 放进业务层，软光栅用它出 PPM（机腿，可断言）。
//! 所以这份相机是**窗口无关**的：它不知道 Bevy，也不知道 egui。
//!
//! 坐标系：机器人单位 mm、**右手 Z 向上**（与 def/FK 世界系一致）。
//!
//! 口径与归档的 eframe 版一致（`apps-rgx-studio-2026-12-08`），只把 `glam` 换成本 crate 的
//! [`crate::studio::math`]（零新依赖）。

use super::math::{M4, V3};

/// 轨道相机。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// 看向的点（机器人通常在原点附近，所以默认抬到腰部高度）。
    pub target: V3,
    /// 绕 Z 轴的水平角（度）。
    pub yaw_deg: f32,
    /// 仰角（度），限制在 ±89° 免得与上方向共线。
    pub pitch_deg: f32,
    /// 到 `target` 的距离（mm）。
    pub dist: f32,
    /// 垂直视场角（度）。
    pub fov_y_deg: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            target: V3::new(0.0, 0.0, 600.0),
            yaw_deg: 42.0,
            pitch_deg: 20.0,
            dist: 3400.0,
            fov_y_deg: 40.0,
        }
    }
}

impl Camera {
    /// 眼睛位置。
    pub fn eye(&self) -> V3 {
        let y = self.yaw_deg.to_radians();
        let p = self.pitch_deg.to_radians();
        let dir = V3::new(p.cos() * y.cos(), p.cos() * y.sin(), p.sin());
        self.target + self.dist * dir
    }

    /// 观察矩阵（右手，看向 -Z）。
    pub fn view(&self) -> M4 {
        M4::look_at_rh(self.eye(), self.target, V3::new(0.0, 0.0, 1.0))
    }

    /// 投影矩阵。近/远平面按机器人尺度（mm）取，别把 1m 的臂裁掉。
    pub fn proj(&self, aspect: f32) -> M4 {
        M4::perspective_rh_gl(self.fov_y_deg.to_radians(), aspect, 10.0, 60_000.0)
    }

    /// 观察 × 投影（列向量约定：先观察，再投影）。
    pub fn view_proj(&self, aspect: f32) -> M4 {
        // 重要顺序：核心统为 `p' = M·p`来，先 view 后 proj 必须合成 `proj·view`，冒后 proj 会把解析直排顺宊光的选掩权光频遍。
        self.proj(aspect) * self.view()
    }

    /// 鼠标拖拽：`dx/dy` 是像素增量。
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw_deg = (self.yaw_deg - dx * 0.35).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + dy * 0.35).clamp(-89.0, 89.0);
    }

    /// 滚轮：正数 = 拉近。
    pub fn zoom(&mut self, scroll_y: f32) {
        let k = (1.0 - scroll_y * 0.0015).clamp(0.5, 2.0);
        self.dist = (self.dist * k).clamp(250.0, 30_000.0);
    }

    /// 把相机摆到能装下 `min..max` 的位置（一键取景）。
    pub fn frame_bounds(&mut self, min: V3, max: V3) {
        let center = (min + max) * 0.5;
        let radius = ((max - min).length() * 0.5).max(200.0);
        self.target = center;
        let half_fov = (self.fov_y_deg.to_radians() * 0.5).tan();
        self.dist = (radius / half_fov * 1.35).clamp(400.0, 30_000.0);
    }

    /// 世界点 → 屏幕像素（`None` = 在相机背后/贴近平面上）。
    ///
    /// 返回的第二个数是 `1/w`：值越大越近，正好可以当 z-buffer 的「深度」用。
    pub fn project(&self, p: V3, width: usize, height: usize) -> Option<([f32; 2], f32)> {
        let aspect = width as f32 / height.max(1) as f32;
        let clip = self.view_proj(aspect).mul_vec4([p.x, p.y, p.z, 1.0]);
        if clip[3].partial_cmp(&1e-3) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let inv_w = 1.0 / clip[3];
        let ndc_x = clip[0] * inv_w;
        let ndc_y = clip[1] * inv_w;
        let x = (ndc_x * 0.5 + 0.5) * width as f32;
        let y = (1.0 - (ndc_y * 0.5 + 0.5)) * height as f32;
        // 深度用 `1/w`（透视正确），不用 ndc.z —— 那个会丢掉透视除法前的线性关系。
        Some(([x, y], inv_w))
    }
}

/// 窗口交互用轨道相机（Y 向上，与 `rgx-gui` 的 Bevy `looking_at(..., Vec3::Y)` 一致）。
///
/// 状态是 `(target, radius, yaw, pitch, dist_scale)`，全部方法与 Bevy 无关、可纯函数单测：
/// - [`orbit`](Self::orbit)：左/右键拖拽，俯仰限幅 ±89°；
/// - [`zoom_by`](Self::zoom_by)：滚轮，距离倍率有下限/上限；
/// - [`pan`](Self::pan)：中键拖拽，沿相机屏幕平面平移 target；
/// - [`reset`](Self::reset)：一键回到当前场景的原生取景（与旧 `camera_transform` 同视角）。
pub const ORBIT_PITCH_LIMIT_DEG: f32 = 89.0;
pub const ORBIT_MIN_ZOOM: f32 = 0.15;
pub const ORBIT_MAX_ZOOM: f32 = 6.0;
const ORBIT_BASE_DIST_FACTOR: f32 = 2.529_822; // hypot(0.8, 2.4)
const ORBIT_DEFAULT_PITCH_DEG: f32 = 18.434_948; // atan2(0.8, 2.4)
const ORBIT_FOV_Y_DEG: f32 = 45.0; // Bevy Camera3d 默认垂直视场角

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OrbitCam {
    /// 取景中心（场景 base，reset 回到这里）。
    pub home: V3,
    /// 当前看向的点（中键平移后偏离 home）。
    pub target: V3,
    /// 取景基准半径（决定初始距离与缩放尺度）。
    pub radius: f32,
    /// 水平角（度）。
    pub yaw_deg: f32,
    /// 仰角（度），钳在 ±`ORBIT_PITCH_LIMIT_DEG`。
    pub pitch_deg: f32,
    /// 距离倍率（1.0 = 原生取景；越小越近）。
    pub dist_scale: f32,
}

impl Default for OrbitCam {
    fn default() -> Self {
        Self::new()
    }
}

impl OrbitCam {
    pub fn new() -> Self {
        OrbitCam {
            home: V3::ZERO,
            target: V3::ZERO,
            radius: 1.0,
            yaw_deg: 0.0,
            pitch_deg: ORBIT_DEFAULT_PITCH_DEG,
            dist_scale: 1.0,
        }
    }

    /// 换场景取景：记录 home 并重置到原生视角（模型/报告切换时调用）。
    pub fn set_frame(&mut self, center: V3, radius: f32) {
        self.home = center;
        self.radius = radius.max(1e-4);
        self.reset();
    }

    /// 一键重置视角：target/yaw/pitch/dist_scale 全回到原生取景。
    pub fn reset(&mut self) {
        self.target = self.home;
        self.yaw_deg = 0.0;
        self.pitch_deg = ORBIT_DEFAULT_PITCH_DEG;
        self.dist_scale = 1.0;
    }

    /// 当前相机到 target 的距离（世界单位）。
    pub fn dist(&self) -> f32 {
        self.radius * ORBIT_BASE_DIST_FACTOR * self.dist_scale
    }

    /// target → eye 的单位方向（Y 向上球面：yaw 绕 Y，pitch 抬升）。
    pub fn offset_dir(&self) -> V3 {
        let y = self.yaw_deg.to_radians();
        let p = self.pitch_deg.to_radians();
        V3::new(p.cos() * y.sin(), p.sin(), p.cos() * y.cos())
    }

    /// 眼睛位置（世界坐标）。
    pub fn eye(&self) -> V3 {
        self.target + self.offset_dir() * self.dist()
    }

    /// 左/右键拖拽：绕 target 轨道旋转。
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw_deg = (self.yaw_deg - dx * 0.35).rem_euclid(360.0);
        self.pitch_deg =
            (self.pitch_deg + dy * 0.35).clamp(-ORBIT_PITCH_LIMIT_DEG, ORBIT_PITCH_LIMIT_DEG);
    }

    /// 滚轮：正数拉近；距离倍率限幅 [ORBIT_MIN_ZOOM, ORBIT_MAX_ZOOM]。
    pub fn zoom_by(&mut self, scroll_y: f32) {
        // Bevy 的滚轮单位是「行」：一格 ≈ 1.0 ⇒ 每格约 8% 缩放（trackpad 像素单位由
        // GUI 先折算成行）。
        let k = (1.0 - scroll_y * 0.08).clamp(0.5, 2.0);
        self.dist_scale = (self.dist_scale * k).clamp(ORBIT_MIN_ZOOM, ORBIT_MAX_ZOOM);
    }

    /// 中键拖拽平移：按相机屏幕平面移动 target，像素换算用当前距离与垂直 FOV。
    pub fn pan(&mut self, dx: f32, dy: f32, viewport_height: f32) {
        let h = viewport_height.max(1.0);
        let wpp = 2.0 * self.dist() * (ORBIT_FOV_Y_DEG.to_radians() * 0.5).tan() / h;
        let forward = self.offset_dir() * -1.0;
        let right = forward.cross(V3::new(0.0, 1.0, 0.0)).normalize();
        let up = right.cross(forward).normalize();
        self.target = self.target - right * (dx * wpp) + up * (dy * wpp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eye_moves_when_orbiting() {
        let mut c = Camera::default();
        let a = c.eye();
        c.orbit(120.0, 30.0);
        let b = c.eye();
        assert!((a - b).length() > 100.0, "拖拽后眼位必须变：{a:?} -> {b:?}");
        let d = (b - c.target).length();
        assert!((d - c.dist).abs() < 1e-2, "眼位到目标距离应等于 dist：{d}");
    }

    #[test]
    fn target_projects_to_screen_center() {
        let c = Camera::default();
        let ([x, y], _) = c.project(c.target, 640, 480).expect("目标点必然在相机前方");
        assert!(
            (x - 320.0).abs() < 0.5 && (y - 240.0).abs() < 0.5,
            "中心点应投到正中：{x},{y}"
        );
    }

    #[test]
    fn zoom_stays_bounded() {
        let mut c = Camera::default();
        for _ in 0..500 {
            c.zoom(10_000.0);
        }
        assert!(c.dist >= 250.0);
        for _ in 0..500 {
            c.zoom(-10_000.0);
        }
        assert!(c.dist <= 30_000.0);
    }

    #[test]
    fn orbit_cam_pitch_is_clamped() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::ZERO, 500.0);
        for _ in 0..100 {
            c.orbit(0.0, 1000.0);
        }
        assert!((c.pitch_deg - ORBIT_PITCH_LIMIT_DEG).abs() < 1e-4);
        for _ in 0..200 {
            c.orbit(0.0, -1000.0);
        }
        assert!((c.pitch_deg + ORBIT_PITCH_LIMIT_DEG).abs() < 1e-4);
    }

    #[test]
    fn orbit_cam_zoom_has_lower_and_upper_bounds() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::ZERO, 100.0);
        let base = c.dist();
        for _ in 0..500 {
            c.zoom_by(10_000.0);
        }
        assert!((c.dist_scale - ORBIT_MIN_ZOOM).abs() < 1e-6);
        assert!((c.dist() - base * ORBIT_MIN_ZOOM).abs() < 1e-3);
        for _ in 0..500 {
            c.zoom_by(-10_000.0);
        }
        assert!((c.dist_scale - ORBIT_MAX_ZOOM).abs() < 1e-6);
    }

    #[test]
    fn orbit_cam_reset_restores_native_view_and_matches_legacy_offset() {
        let mut c = OrbitCam::new();
        let center = V3::new(100.0, -50.0, 200.0);
        c.set_frame(center, 300.0);
        let eye0 = c.eye();
        // reset 后的视角等于旧 rgx-gui camera_transform: center + radius*(0, 0.8, 2.4)
        assert!((eye0.x - center.x).abs() < 1e-2);
        assert!((eye0.y - (center.y + 240.0)).abs() < 1e-2);
        assert!((eye0.z - (center.z + 720.0)).abs() < 1e-2);
        c.orbit(120.0, -45.0);
        c.zoom_by(300.0);
        c.pan(20.0, -10.0, 700.0);
        assert_ne!(c.eye(), eye0);
        c.reset();
        assert_eq!(c.target, center);
        assert_eq!(c.yaw_deg, 0.0);
        assert!((c.dist_scale - 1.0).abs() < 1e-6);
        let eye1 = c.eye();
        assert!((eye1 - eye0).length() < 1e-3);
    }

    #[test]
    fn orbit_cam_pan_moves_target_in_view_plane_and_reset_undoes() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::new(0.0, 0.0, 100.0), 500.0);
        let home = c.target;
        c.pan(100.0, 50.0, 700.0);
        assert!((c.target - home).length() > 1.0, "pan 必须移动 target");
        // 平移后 eye 与 target 的距离不变（只平移，不改变朝向/缩放）
        assert!((c.dist() - (c.eye() - c.target).length()).abs() < 1e-2);
        c.reset();
        assert_eq!(c.target, home);
    }

    #[test]
    fn frame_bounds_fits_everything_in_view() {
        let mut c = Camera::default();
        let lo = V3::new(-500.0, -500.0, 0.0);
        let hi = V3::new(500.0, 500.0, 1200.0);
        c.frame_bounds(lo, hi);
        // 包围盒的 8 个角点都应落在画布内
        for sx in [-1.0f32, 1.0] {
            for sy in [-1.0f32, 1.0] {
                for sz in [0.0f32, 1.0] {
                    let p = V3::new(
                        if sx < 0.0 { lo.x } else { hi.x },
                        if sy < 0.0 { lo.y } else { hi.y },
                        if sz < 0.5 { lo.z } else { hi.z },
                    );
                    let ([x, y], _) = c.project(p, 480, 360).expect("角点应在前方");
                    assert!(
                        (0.0..480.0).contains(&x) && (0.0..360.0).contains(&y),
                        "角点 {p:?} 投到了画布外：{x},{y}"
                    );
                }
            }
        }
    }
}
