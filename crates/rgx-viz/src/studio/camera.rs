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

fn v3_is_finite(v: V3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn m4_is_finite(m: M4) -> bool {
    m.m.iter()
        .flat_map(|row| row.iter())
        .all(|value| value.is_finite())
}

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
    ///
    /// 非法 `aspect` / `fov_y_deg` 会被替换为安全有限值（fov 回默认 40°，非有限 aspect 回 1.0，
    /// 非正 aspect 沿用小角度下限 0.01），最终矩阵若仍有非有限项则回退单位矩阵，保证不产 NaN/Inf。
    pub fn proj(&self, aspect: f32) -> M4 {
        let fov = if self.fov_y_deg.is_finite() && self.fov_y_deg > 0.0 && self.fov_y_deg < 180.0 {
            self.fov_y_deg
        } else {
            Self::default().fov_y_deg
        };
        let safe_aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else if aspect.is_finite() {
            0.01
        } else {
            1.0
        };
        let m = M4::perspective_rh_gl(fov.to_radians(), safe_aspect, 10.0, 60_000.0);
        if m4_is_finite(m) { m } else { M4::IDENTITY }
    }

    /// 观察 × 投影（列向量约定：先观察，再投影）。
    ///
    /// 相机状态或矩阵含非有限项时回退单位矩阵，保证返回值有限。
    pub fn view_proj(&self, aspect: f32) -> M4 {
        if !v3_is_finite(self.target)
            || !self.yaw_deg.is_finite()
            || !self.pitch_deg.is_finite()
            || !self.dist.is_finite()
            || !self.fov_y_deg.is_finite()
        {
            return M4::IDENTITY;
        }
        // 列向量约定 `p' = M·p`：必须先 view 再 proj，合成 `proj·view`；反序会让投影/观察顺序颠倒。
        let m = self.proj(aspect) * self.view();
        if m4_is_finite(m) { m } else { M4::IDENTITY }
    }

    /// 鼠标拖拽：`dx/dy` 是像素增量；非有限输入直接 no-op。
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let yaw = if self.yaw_deg.is_finite() {
            self.yaw_deg
        } else {
            Self::default().yaw_deg
        };
        let pitch = if self.pitch_deg.is_finite() {
            self.pitch_deg
        } else {
            Self::default().pitch_deg
        };
        let next_yaw = (yaw - dx * 0.35).rem_euclid(360.0);
        let next_pitch = (pitch + dy * 0.35).clamp(-89.0, 89.0);
        if next_yaw.is_finite() && next_pitch.is_finite() {
            self.yaw_deg = next_yaw;
            self.pitch_deg = next_pitch;
        }
    }

    /// 滚轮：正数 = 拉近；非有限 `scroll_y` no-op，结果距离必须有限并在 [250, 30000]。
    pub fn zoom(&mut self, scroll_y: f32) {
        if !scroll_y.is_finite() {
            return;
        }
        let k = (1.0 - scroll_y * 0.0015).clamp(0.5, 2.0);
        if !k.is_finite() {
            return;
        }
        let base = if self.dist.is_finite() && self.dist > 0.0 {
            self.dist
        } else {
            Self::default().dist
        };
        let next = base * k;
        self.dist = if next.is_finite() {
            next.clamp(250.0, 30_000.0)
        } else {
            Self::default().dist.clamp(250.0, 30_000.0)
        };
    }

    /// 把相机摆到能装下 `min..max` 的位置（一键取景）。
    ///
    /// `min`/`max`/`fov_y_deg` 非有限、fov 不在 (0,180) 或中间量溢出时整次 no-op，不改任何状态。
    pub fn frame_bounds(&mut self, min: V3, max: V3) {
        if !v3_is_finite(min) || !v3_is_finite(max) {
            return;
        }
        if !self.fov_y_deg.is_finite() || self.fov_y_deg <= 0.0 || self.fov_y_deg >= 180.0 {
            return;
        }
        let center = (min + max) * 0.5;
        let half_extent = (max - min).length() * 0.5;
        if !v3_is_finite(center) || !half_extent.is_finite() {
            return;
        }
        let radius = half_extent.max(200.0);
        let half_fov = (self.fov_y_deg.to_radians() * 0.5).tan();
        if !half_fov.is_finite() || half_fov <= 0.0 {
            return;
        }
        let dist = (radius / half_fov * 1.35).clamp(400.0, 30_000.0);
        if !dist.is_finite() {
            return;
        }
        self.target = center;
        self.dist = dist;
    }

    /// 世界点 → 屏幕像素（`None` = 在相机背后/贴近平面上）。
    ///
    /// 返回的第二个数是 `1/w`：值越大越近，正好可以当 z-buffer 的「深度」用。
    /// 相机字段非有限/距离非正、fov 或窗口尺寸非法、点/裁剪坐标非有限时均返回 `None`。
    pub fn project(&self, p: V3, width: usize, height: usize) -> Option<([f32; 2], f32)> {
        if width == 0 || height == 0 || !v3_is_finite(p) || !v3_is_finite(self.target) {
            return None;
        }
        if !self.yaw_deg.is_finite()
            || !self.pitch_deg.is_finite()
            || !self.dist.is_finite()
            || self.dist <= 0.0
            || !self.fov_y_deg.is_finite()
            || self.fov_y_deg <= 0.0
            || self.fov_y_deg >= 180.0
        {
            return None;
        }
        let width_f = width as f32;
        let height_f = height as f32;
        if !width_f.is_finite() || !height_f.is_finite() || width_f <= 0.0 || height_f <= 0.0 {
            return None;
        }
        let aspect = width_f / height_f;
        if !aspect.is_finite() || aspect <= 0.0 {
            return None;
        }
        let clip = self.view_proj(aspect).mul_vec4([p.x, p.y, p.z, 1.0]);
        if clip.iter().any(|value| !value.is_finite()) {
            return None;
        }
        if clip[3].partial_cmp(&1e-3) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        let inv_w = 1.0 / clip[3];
        let ndc_x = clip[0] * inv_w;
        let ndc_y = clip[1] * inv_w;
        let x = (ndc_x * 0.5 + 0.5) * width_f;
        let y = (1.0 - (ndc_y * 0.5 + 0.5)) * height_f;
        if !inv_w.is_finite() || !x.is_finite() || !y.is_finite() {
            return None;
        }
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
    ///
    /// `center` 非有限或 `radius` 非有限/非正时整次拒收，不改状态；正的小半径夹到 >=1e-4。
    pub fn set_frame(&mut self, center: V3, radius: f32) {
        if !v3_is_finite(center) || !radius.is_finite() || radius <= 0.0 {
            return;
        }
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

    /// 当前相机到 target 的距离（世界单位）；内部字段非有限/非正时回退默认尺寸。
    pub fn dist(&self) -> f32 {
        if !self.radius.is_finite()
            || self.radius <= 0.0
            || !self.dist_scale.is_finite()
            || self.dist_scale <= 0.0
        {
            return ORBIT_BASE_DIST_FACTOR;
        }
        let dist = self.radius * ORBIT_BASE_DIST_FACTOR * self.dist_scale;
        if dist.is_finite() && dist > 0.0 {
            dist
        } else {
            ORBIT_BASE_DIST_FACTOR
        }
    }

    /// target → eye 的单位方向（Y 向上球面：yaw 绕 Y，pitch 抬升）。
    ///
    /// 角度非有限/溢出时回退默认视角方向（yaw=0、pitch=默认），始终返回有限向量。
    pub fn offset_dir(&self) -> V3 {
        let yaw = if self.yaw_deg.is_finite() {
            self.yaw_deg
        } else {
            0.0
        };
        let pitch = if self.pitch_deg.is_finite() {
            self.pitch_deg
        } else {
            ORBIT_DEFAULT_PITCH_DEG
        };
        let y = yaw.to_radians();
        let p = pitch.to_radians();
        let dir = V3::new(p.cos() * y.sin(), p.sin(), p.cos() * y.cos());
        if v3_is_finite(dir) {
            dir
        } else {
            V3::new(0.0, 0.0, 1.0)
        }
    }

    /// 眼睛位置（世界坐标）；内部字段污染时仍保证返回有限值。
    pub fn eye(&self) -> V3 {
        let target = if v3_is_finite(self.target) {
            self.target
        } else {
            V3::ZERO
        };
        let eye = target + self.offset_dir() * self.dist();
        if v3_is_finite(eye) { eye } else { V3::ZERO }
    }

    /// 左/右键拖拽：绕 target 轨道旋转；非有限输入 no-op。
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let yaw = if self.yaw_deg.is_finite() {
            self.yaw_deg
        } else {
            0.0
        };
        let pitch = if self.pitch_deg.is_finite() {
            self.pitch_deg
        } else {
            ORBIT_DEFAULT_PITCH_DEG
        };
        let next_yaw = (yaw - dx * 0.35).rem_euclid(360.0);
        let next_pitch = (pitch + dy * 0.35).clamp(-ORBIT_PITCH_LIMIT_DEG, ORBIT_PITCH_LIMIT_DEG);
        if next_yaw.is_finite() && next_pitch.is_finite() {
            self.yaw_deg = next_yaw;
            self.pitch_deg = next_pitch;
        }
    }

    /// 滚轮：正数拉近；距离倍率限幅 [ORBIT_MIN_ZOOM, ORBIT_MAX_ZOOM]，非有限输入 no-op。
    pub fn zoom_by(&mut self, scroll_y: f32) {
        if !scroll_y.is_finite() {
            return;
        }
        // Bevy 的滚轮单位是「行」：一格 ≈ 1.0 ⇒ 每格约 8% 缩放（trackpad 像素单位由
        // GUI 先折算成行）。
        let k = (1.0 - scroll_y * 0.08).clamp(0.5, 2.0);
        if !k.is_finite() {
            return;
        }
        let base = if self.dist_scale.is_finite() && self.dist_scale > 0.0 {
            self.dist_scale
        } else {
            1.0
        };
        let next = base * k;
        if next.is_finite() {
            self.dist_scale = next.clamp(ORBIT_MIN_ZOOM, ORBIT_MAX_ZOOM);
        }
    }

    /// 中键拖拽平移：按相机屏幕平面移动 target，像素换算用当前距离与垂直 FOV。
    ///
    /// `dx`/`dy` 非有限，或 `viewport_height` 为 0/负/非有限时整次 no-op（不改 target）。
    pub fn pan(&mut self, dx: f32, dy: f32, viewport_height: f32) {
        if !dx.is_finite()
            || !dy.is_finite()
            || !viewport_height.is_finite()
            || viewport_height <= 0.0
        {
            return;
        }
        let h = viewport_height.max(1.0);
        let wpp = 2.0 * self.dist() * (ORBIT_FOV_Y_DEG.to_radians() * 0.5).tan() / h;
        if !wpp.is_finite() {
            return;
        }
        let forward = self.offset_dir() * -1.0;
        let right = forward.cross(V3::new(0.0, 1.0, 0.0)).normalize();
        let up = right.cross(forward).normalize();
        let next = self.target - right * (dx * wpp) + up * (dy * wpp);
        if v3_is_finite(next) {
            self.target = next;
        }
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

    fn assert_m4_finite(m: M4, context: &str) {
        for (r, row) in m.m.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                assert!(
                    value.is_finite(),
                    "{context}: m[{r}][{c}] 应为有限值，实得 {value}"
                );
            }
        }
    }

    fn assert_v3_finite(v: V3, context: &str) {
        assert!(
            v.x.is_finite() && v.y.is_finite() && v.z.is_finite(),
            "{context}: 向量应全有限，实得 {v:?}"
        );
    }

    #[test]
    fn camera_orbit_rejects_non_finite_delta_and_keeps_normal_behavior() {
        let mut c = Camera::default();
        let before = c;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.orbit(bad, 10.0);
            assert_eq!(c, before, "非有限 dx={bad} 必须 no-op");
            c.orbit(10.0, bad);
            assert_eq!(c, before, "非有限 dy={bad} 必须 no-op");
            c.orbit(bad, bad);
            assert_eq!(c, before, "非有限 dx/dy={bad} 必须 no-op");
        }
        // 正控：正常有限增量按原公式改变 yaw/pitch
        c.orbit(10.0, 5.0);
        let expect_yaw = (42.0f32 - 10.0f32 * 0.35f32).rem_euclid(360.0);
        let expect_pitch = 20.0 + 5.0 * 0.35;
        assert!((c.yaw_deg - expect_yaw).abs() < 1e-4, "yaw={}", c.yaw_deg);
        assert!(
            (c.pitch_deg - expect_pitch).abs() < 1e-4,
            "pitch={}",
            c.pitch_deg
        );
    }

    #[test]
    fn camera_zoom_rejects_non_finite_scroll_and_keeps_dist_finite_bounded() {
        let mut c = Camera::default();
        let before = c;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.zoom(bad);
            assert_eq!(c, before, "非有限 scroll_y={bad} 必须 no-op");
        }
        // 正控：scroll=100 ⇒ k=0.85
        c.zoom(100.0);
        let expect = 3400.0 * 0.85;
        assert!((c.dist - expect).abs() < 1e-2, "dist={}", c.dist);
        assert!((250.0..=30_000.0).contains(&c.dist));
        // 内部 dist 被污染后，有限滚轮也必须落回有限且限幅区间
        for polluted in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.dist = polluted;
            c.zoom(1.0);
            assert!(
                c.dist.is_finite() && (250.0..=30_000.0).contains(&c.dist),
                "污染 dist={polluted} 后 zoom 得 {}",
                c.dist
            );
        }
    }

    #[test]
    fn camera_frame_bounds_rejects_non_finite_or_invalid_fov_without_state_change() {
        let base = Camera::default();
        let lo = V3::new(-100.0, -200.0, 0.0);
        let hi = V3::new(100.0, 200.0, 300.0);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bad_bounds = [
                (V3::new(bad, lo.y, lo.z), hi),
                (V3::new(lo.x, bad, lo.z), hi),
                (V3::new(lo.x, lo.y, bad), hi),
                (lo, V3::new(bad, hi.y, hi.z)),
                (lo, V3::new(hi.x, bad, hi.z)),
                (lo, V3::new(hi.x, hi.y, bad)),
            ];
            for (min, max) in bad_bounds {
                let mut c = base;
                c.frame_bounds(min, max);
                assert_eq!(c, base, "非有限 bounds ({min:?}, {max:?}) 必须 no-op");
            }
        }
        for bad_fov in [
            0.0,
            -1.0,
            180.0,
            181.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let mut c = base;
            c.fov_y_deg = bad_fov;
            let before = c;
            c.frame_bounds(lo, hi);
            // NaN 用 PartialEq 比较会恒不等，按位比较确认所有字段（含 fov）原样未改
            assert_eq!(c.target, before.target, "非法 fov={bad_fov} 必须 no-op");
            assert_eq!(c.dist.to_bits(), before.dist.to_bits());
            assert_eq!(c.yaw_deg.to_bits(), before.yaw_deg.to_bits());
            assert_eq!(c.pitch_deg.to_bits(), before.pitch_deg.to_bits());
            assert_eq!(c.fov_y_deg.to_bits(), before.fov_y_deg.to_bits());
        }
        // 正控：有限输入正常取景
        let mut c = base;
        c.frame_bounds(V3::new(-500.0, -500.0, 0.0), V3::new(500.0, 500.0, 1200.0));
        assert!((c.target - V3::new(0.0, 0.0, 600.0)).length() < 1e-3);
        assert!(c.dist.is_finite() && (400.0..=30_000.0).contains(&c.dist));
    }

    #[test]
    fn camera_proj_and_view_proj_stay_finite_for_invalid_aspect_or_fov() {
        let mut c = Camera::default();
        let bad_aspects = [
            0.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e-30,
            1e30,
        ];
        for aspect in bad_aspects {
            assert_m4_finite(c.proj(aspect), &format!("proj(aspect={aspect})"));
            assert_m4_finite(c.view_proj(aspect), &format!("view_proj(aspect={aspect})"));
        }
        let bad_fovs = [
            0.0,
            -10.0,
            180.0,
            181.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN_POSITIVE,
            179.999_99,
        ];
        for fov in bad_fovs {
            c.fov_y_deg = fov;
            for aspect in [0.0, -1.0, f32::NAN, f32::INFINITY] {
                assert_m4_finite(c.proj(aspect), &format!("proj(fov={fov}, aspect={aspect})"));
                assert_m4_finite(
                    c.view_proj(aspect),
                    &format!("view_proj(fov={fov}, aspect={aspect})"),
                );
            }
        }
        // 相机位置字段污染时 view_proj 也回退有限矩阵
        c.fov_y_deg = 40.0;
        c.target.x = f32::NAN;
        assert_m4_finite(c.view_proj(1.5), "target.x=NaN view_proj");
        // 正控：正常 fov/aspect 的投影第一项等于 1/tan(fov/2)
        let normal = Camera::default();
        let p = normal.proj(1.0);
        assert_m4_finite(p, "proj(1.0) 正常值");
        let t = 1.0 / (40.0f32.to_radians() * 0.5).tan();
        assert!((p.m[0][0] - t).abs() < 1e-4, "m00={} t={t}", p.m[0][0]);
        assert_m4_finite(normal.view_proj(1.5), "view_proj(1.5) 正常值");
    }

    #[test]
    fn camera_project_returns_none_for_bad_viewport_fields_or_clip() {
        let base = Camera::default();
        // 正控：默认相机目标点正常命中屏幕中心
        let ([x, y], inv_w) = base.project(base.target, 640, 480).expect("正控应成功");
        assert!((x - 320.0).abs() < 0.5 && (y - 240.0).abs() < 0.5);
        assert!(inv_w.is_finite());

        // 窗口尺寸非法
        assert!(
            base.project(base.target, 0, 480).is_none(),
            "width=0 必须 None"
        );
        assert!(
            base.project(base.target, 640, 0).is_none(),
            "height=0 必须 None"
        );
        assert!(base.project(base.target, 0, 0).is_none(), "0x0 必须 None");

        // 世界点非有限
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(base.project(V3::new(bad, 0.0, 0.0), 640, 480).is_none());
            assert!(base.project(V3::new(0.0, bad, 0.0), 640, 480).is_none());
            assert!(base.project(V3::new(0.0, 0.0, bad), 640, 480).is_none());
        }

        // 手工污染相机字段：project 必须返回 None
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut c = base;
            c.target.x = bad;
            assert!(c.project(c.target, 640, 480).is_none(), "target.x={bad}");
            let mut c = base;
            c.target.y = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "target.y={bad}");
            let mut c = base;
            c.target.z = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "target.z={bad}");
            let mut c = base;
            c.yaw_deg = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "yaw={bad}");
            let mut c = base;
            c.pitch_deg = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "pitch={bad}");
            let mut c = base;
            c.dist = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "dist={bad}");
            let mut c = base;
            c.fov_y_deg = bad;
            assert!(c.project(base.target, 640, 480).is_none(), "fov={bad}");
        }
        // dist/fov 非正也视为非法字段
        let mut c = base;
        c.dist = 0.0;
        assert!(c.project(c.target, 640, 480).is_none());
        let mut c = base;
        c.dist = -1.0;
        assert!(c.project(c.target, 640, 480).is_none());
        let mut c = base;
        c.fov_y_deg = 0.0;
        assert!(c.project(c.target, 640, 480).is_none());
        let mut c = base;
        c.fov_y_deg = 180.0;
        assert!(c.project(c.target, 640, 480).is_none());

        // 极大但有限的世界点使裁剪坐标溢出为非有限 ⇒ None（不返回 NaN 像素）
        let huge = V3::new(f32::MAX, f32::MAX, f32::MAX);
        assert!(
            base.project(huge, 640, 480).is_none(),
            "clip 非有限必须 None"
        );
    }

    #[test]
    fn orbit_cam_orbit_rejects_non_finite_delta_and_keeps_normal_behavior() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::ZERO, 500.0);
        let before = c;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.orbit(bad, 10.0);
            assert_eq!(c, before, "非有限 dx={bad} 必须 no-op");
            c.orbit(10.0, bad);
            assert_eq!(c, before, "非有限 dy={bad} 必须 no-op");
            c.orbit(bad, bad);
            assert_eq!(c, before, "非有限 dx/dy={bad} 必须 no-op");
        }
        // 正控：正常有限增量按原公式改变 yaw/pitch
        c.orbit(10.0, 5.0);
        let expect_yaw = (-(10.0f32 * 0.35f32)).rem_euclid(360.0);
        let expect_pitch = ORBIT_DEFAULT_PITCH_DEG + 5.0 * 0.35;
        assert!((c.yaw_deg - expect_yaw).abs() < 1e-4, "yaw={}", c.yaw_deg);
        assert!(
            (c.pitch_deg - expect_pitch).abs() < 1e-4,
            "pitch={}",
            c.pitch_deg
        );
    }

    #[test]
    fn orbit_cam_zoom_by_rejects_non_finite_scroll_and_keeps_normal_behavior() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::ZERO, 100.0);
        let before = c;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.zoom_by(bad);
            assert_eq!(c, before, "非有限 scroll_y={bad} 必须 no-op");
        }
        // 正控：scroll=1.0 ⇒ k=0.92
        c.zoom_by(1.0);
        assert!(
            (c.dist_scale - 0.92).abs() < 1e-6,
            "dist_scale={}",
            c.dist_scale
        );
        // 内部 dist_scale 污染后，有限滚轮落回有限限幅区间
        for polluted in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.dist_scale = polluted;
            c.zoom_by(1.0);
            assert!(
                c.dist_scale.is_finite()
                    && (ORBIT_MIN_ZOOM..=ORBIT_MAX_ZOOM).contains(&c.dist_scale),
                "污染 dist_scale={polluted} 后 zoom_by 得 {}",
                c.dist_scale
            );
        }
    }

    #[test]
    fn orbit_cam_pan_rejects_non_finite_or_bad_viewport_and_keeps_normal_behavior() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::new(1.0, 2.0, 3.0), 500.0);
        let before = c;
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            c.pan(bad, 10.0, 700.0);
            assert_eq!(c, before, "非有限 dx={bad} 必须 no-op");
            c.pan(10.0, bad, 700.0);
            assert_eq!(c, before, "非有限 dy={bad} 必须 no-op");
            c.pan(10.0, 10.0, bad);
            assert_eq!(c, before, "非有限 viewport_height={bad} 必须 no-op");
        }
        for bad_h in [0.0, -0.0, -1.0, -500.0] {
            c.pan(10.0, 10.0, bad_h);
            assert_eq!(c, before, "非正 viewport_height={bad_h} 必须 no-op");
        }
        // 正控：正常参数平移 target 且 eye/dist 保持有限
        c.pan(100.0, 50.0, 700.0);
        assert_ne!(c, before);
        assert_v3_finite(c.target, "pan 后 target");
        assert_v3_finite(c.eye(), "pan 后 eye");
        assert!(c.dist().is_finite());
    }

    #[test]
    fn orbit_cam_set_frame_rejects_bad_radius_or_center() {
        let mut c = OrbitCam::new();
        c.set_frame(V3::new(1.0, 2.0, 3.0), 500.0);
        let before = c;
        for bad_radius in [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            -1.0,
            -500.0,
        ] {
            c.set_frame(V3::new(9.0, 9.0, 9.0), bad_radius);
            assert_eq!(c, before, "非法 radius={bad_radius} 必须拒收");
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for center in [
                V3::new(bad, 0.0, 0.0),
                V3::new(0.0, bad, 0.0),
                V3::new(0.0, 0.0, bad),
            ] {
                c.set_frame(center, 100.0);
                assert_eq!(c, before, "非法 center={center:?} 必须拒收");
            }
        }
        // 正的小半径夹到 >=1e-4
        c.set_frame(V3::new(4.0, 5.0, 6.0), 1e-9);
        assert!(
            c.radius.is_finite() && c.radius >= 1e-4,
            "radius={}",
            c.radius
        );
        assert_eq!(c.home, V3::new(4.0, 5.0, 6.0));
        // 正控：正常半径原样保留并重置视角
        c.set_frame(V3::new(1.0, 2.0, 3.0), 500.0);
        assert_eq!(c.radius, 500.0);
        assert_eq!(c.home, V3::new(1.0, 2.0, 3.0));
        assert_eq!(c.target, V3::new(1.0, 2.0, 3.0));
        assert_eq!(c.yaw_deg, 0.0);
        assert!((c.dist_scale - 1.0).abs() < 1e-6);
    }

    #[test]
    fn orbit_cam_derived_values_stay_finite_when_fields_are_polluted() {
        let base = {
            let mut c = OrbitCam::new();
            c.set_frame(V3::new(1.0, 2.0, 3.0), 500.0);
            c.orbit(45.0, 10.0);
            c.zoom_by(50.0);
            c.pan(10.0, 20.0, 700.0);
            c
        };
        let check = |c: OrbitCam, label: &str| {
            let d = c.dist();
            assert!(d.is_finite(), "{label}: dist 必须有限，实得 {d}");
            let dir = c.offset_dir();
            assert_v3_finite(dir, label);
            let e = c.eye();
            assert_v3_finite(e, label);
        };
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut c = base;
            c.radius = bad;
            check(c, "radius 污染");
            let mut c = base;
            c.dist_scale = bad;
            check(c, "dist_scale 污染");
            let mut c = base;
            c.yaw_deg = bad;
            check(c, "yaw_deg 污染");
            let mut c = base;
            c.pitch_deg = bad;
            check(c, "pitch_deg 污染");
            let mut c = base;
            c.target.x = bad;
            check(c, "target.x 污染");
            let mut c = base;
            c.target.y = bad;
            check(c, "target.y 污染");
            let mut c = base;
            c.target.z = bad;
            check(c, "target.z 污染");
        }
        // 有限但极大导致乘积溢出：仍须回退有限安全值
        let mut overflow = base;
        overflow.radius = f32::MAX;
        overflow.dist_scale = ORBIT_MAX_ZOOM;
        check(overflow, "radius 极大溢出");
        let mut huge_angle = base;
        huge_angle.yaw_deg = f32::MAX;
        huge_angle.pitch_deg = f32::MAX;
        check(huge_angle, "角度极大溢出");
        // 正控：正常字段下 eye 到 target 的距离等于 dist、offset_dir 是单位向量
        let d = base.dist();
        assert!((d - (base.eye() - base.target).length()).abs() < 1e-2);
        assert!((base.offset_dir().length() - 1.0).abs() < 1e-4);
    }
}
