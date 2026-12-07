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
