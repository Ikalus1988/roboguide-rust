//! 自研软光栅：z-buffer + 平直着色，输入世界系三角面/线段，输出 RGBA 图（可导出 PPM）。
//!
//! ## 为什么窗口之外还要一份渲染器
//!
//! 本机 WSL **没有显示器**，Bevy 在 Linux 上又被 ALSA 挡着编不过 ⇒ 「窗口长什么样」这件事
//! 在这台机器上永远无法截图自证。但「画出来是什么」可以变成一个**可断言的数字**：
//! 非背景像素数、两帧差异、投影坐标落在画布内。这就是本模块的全部用途 ——
//! 把「能看见」从人眼判断，降级成机器判断。
//!
//! 它不是窗口渲染器的替代品（口径差异见模块末 §与真窗口的差异），也不追求性能：
//! 480×360 一帧在 CPU 上是毫秒级，只用于冒烟与单测。
//!
//! ## 与真窗口的差异（**必读，别拿它当 RoboDK 对拍基准**）
//!
//! - **几何**：窗口（Bevy）此刻画的是 `Gizmos` **线框**（真三角面的边），这里画的是**实心三角面**。
//!   所以同一帧的「像」不同：这里更像 RoboDK，窗口更像线框调试视图。
//! - **材质/光照**：这里只有**一盏固定方向的平行光** + 平直着色（面法线），没有 PBR、没有阴影、
//!   没有环境光遮蔽；颜色是按连杆号固定的调色板，不是 CAD 材质。
//! - **透视**：与窗口同为 45°/40° 级透视投影，但**没有近平面裁剪**（三角形只要有一个顶点在
//!   近平面后就整块丢弃）—— 相机贴到机器人内部时会缺面，正常取景距离（≥400mm）碰不到。
//! - **抗锯齿**：无（像素要么全涂要么不涂），缩小时边缘会有锯齿；窗口是 GPU 光栅化 + MSAA。
//! - **透明/纹理/后处理**：全部没有。
//!
//! 结论：这是「**几何与位姿对不对**」的证据，不是「**画面好不好看**」的证据。
//!
//! ## 明确不做的
//!
//! - 不做抗锯齿、纹理、透明；不做阴影。
//! - 深度用 `1/w` 线性插值（透视正确），不是线性深度。

use super::camera::Camera;
use super::math::V3;

/// 背景色（深灰蓝，避免纯黑）。
pub const BG: [u8; 3] = [18, 20, 24];

/// 一张 RGBA8 图（行优先，左上为 (0,0)）。
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

impl Image {
    /// 以背景色铺满。
    pub fn new(w: usize, h: usize) -> Image {
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[0] = BG[0];
            px[1] = BG[1];
            px[2] = BG[2];
            px[3] = 255;
        }
        Image { w, h, rgba }
    }

    /// 取像素（越界返回背景）。
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        if x >= self.w || y >= self.h {
            return BG;
        }
        let i = (y * self.w + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }

    /// 与背景色不同的像素数（冒烟断言用：「有没有画出东西」）。
    pub fn non_background(&self) -> usize {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[0] != BG[0] || px[1] != BG[1] || px[2] != BG[2])
            .count()
    }

    /// 与另一张图不同的像素数（尺寸不同视为完全不同）。
    pub fn diff_count(&self, other: &Image) -> usize {
        if self.w != other.w || self.h != other.h {
            return self.w * self.h;
        }
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(other.rgba.as_chunks::<4>().0.iter())
            .filter(|(a, b)| a != b)
            .count()
    }

    /// P6 二进制 PPM（零依赖，任何浏览器/看图工具都能开）。
    pub fn to_ppm(&self) -> Vec<u8> {
        let mut out = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        out.reserve(self.w * self.h * 3);
        for px in self.rgba.as_chunks::<4>().0.iter() {
            out.push(px[0]);
            out.push(px[1]);
            out.push(px[2]);
        }
        out
    }
}

/// 一块世界系三角面网格。
pub struct Mesh {
    /// 世界系顶点（mm）。
    pub verts: Vec<[f32; 3]>,
    /// 三角形索引（指向 `verts`）。
    pub tris: Vec<[u32; 3]>,
    /// 基色。
    pub color: [u8; 3],
}

/// 一帧要画的东西。
pub struct Scene {
    pub meshes: Vec<Mesh>,
    /// TCP 幽灵线（世界系折线点，按运动顺序）。
    pub trail: Vec<[f32; 3]>,
    /// 已经走过的折线段数（其余是「还没走到」的暗色部分）。
    pub trail_done: usize,
    /// TCP 标记点。
    pub tcp: Option<[f32; 3]>,
    /// 地面网格 + 三轴。
    pub grid: bool,
}

impl Scene {
    /// 空场景（只画地面网格）。
    pub fn empty() -> Scene {
        Scene {
            meshes: Vec::new(),
            trail: Vec::new(),
            trail_done: 0,
            tcp: None,
            grid: true,
        }
    }
}

/// 渲染一帧。
pub fn render(scene: &Scene, cam: &Camera, w: usize, h: usize) -> Image {
    let w = w.max(16);
    let h = h.max(16);
    let mut cv = Canvas::new(cam, w, h);
    if scene.grid {
        cv.draw_grid();
    }
    for m in &scene.meshes {
        cv.draw_mesh(m);
    }
    cv.draw_trail(&scene.trail, scene.trail_done);
    if let Some(t) = scene.tcp {
        cv.draw_marker(V3::new(t[0], t[1], t[2]));
    }
    cv.img
}

struct Canvas {
    cam: Camera,
    w: usize,
    h: usize,
    img: Image,
    /// `1/w` 深度，0 = 无限远。
    depth: Vec<f32>,
}

/// 屏幕空间的一个三角形 + 三个顶点的 `1/w`（打包是为了少一个参数）。
#[derive(Clone, Copy)]
struct ScreenTri {
    a: [f32; 2],
    b: [f32; 2],
    c: [f32; 2],
    iwa: f32,
    iwb: f32,
    iwc: f32,
}

impl Canvas {
    fn new(cam: &Camera, w: usize, h: usize) -> Canvas {
        Canvas {
            cam: *cam,
            w,
            h,
            img: Image::new(w, h),
            depth: vec![0.0f32; w * h],
        }
    }

    fn set(&mut self, x: usize, y: usize, c: [u8; 3]) {
        if x >= self.w || y >= self.h {
            return;
        }
        let i = (y * self.w + x) * 4;
        self.img.rgba[i] = c[0];
        self.img.rgba[i + 1] = c[1];
        self.img.rgba[i + 2] = c[2];
    }

    fn project(&self, p: V3) -> Option<([f32; 2], f32)> {
        self.cam.project(p, self.w, self.h)
    }

    /// 地面网格（每 250mm 一格，每 1000mm 加亮）+ 三轴。
    fn draw_grid(&mut self) {
        let half = 2000.0f32;
        let step = 250.0f32;
        let mut g = -half;
        while g <= half + 1e-3 {
            let major = (g / 1000.0).round() * 1000.0;
            let is_major = (g - major).abs() < 1e-3;
            let c = if is_major { [58, 64, 76] } else { [40, 44, 52] };
            self.draw_line(V3::new(g, -half, 0.0), V3::new(g, half, 0.0), c, false);
            self.draw_line(V3::new(-half, g, 0.0), V3::new(half, g, 0.0), c, false);
            g += step;
        }
        // 三轴（X 红 / Y 绿 / Z 蓝），长 600mm。
        self.draw_line(V3::ZERO, V3::new(600.0, 0.0, 0.0), [178, 78, 78], true);
        self.draw_line(V3::ZERO, V3::new(0.0, 600.0, 0.0), [78, 148, 90], true);
        self.draw_line(V3::ZERO, V3::new(0.0, 0.0, 600.0), [86, 108, 190], true);
    }

    fn draw_mesh(&mut self, m: &Mesh) {
        // 光从「观察者左上前方」来：固定方向 = 不随相机转 ⇒ 转动时明暗变化能读出体积。
        let light = V3::new(0.35, 0.45, 0.82).normalize();
        for t in &m.tris {
            let (i0, i1, i2) = (t[0] as usize, t[1] as usize, t[2] as usize);
            if i0 >= m.verts.len() || i1 >= m.verts.len() || i2 >= m.verts.len() {
                continue;
            }
            let pa = V3::from_array(m.verts[i0]);
            let pb = V3::from_array(m.verts[i1]);
            let pc = V3::from_array(m.verts[i2]);
            let n = (pb - pa).cross(pc - pa);
            let nl = n.length();
            if nl <= 1e-6 {
                continue; // 退化三角形：跳过（源网格本来就不该有，这里只是兜底）
            }
            let n = n / nl;
            // 双面着色：|cos| 保证背面也亮，不然内壁全黑。
            let shade = 0.30 + 0.70 * n.dot(light).abs().clamp(0.0, 1.0);
            let col = [
                (m.color[0] as f32 * shade) as u8,
                (m.color[1] as f32 * shade) as u8,
                (m.color[2] as f32 * shade) as u8,
            ];
            let (Some((a, iwa)), Some((b, iwb)), Some((c, iwc))) =
                (self.project(pa), self.project(pb), self.project(pc))
            else {
                continue;
            };
            // 指标打包成一个结构：`raster_tri` 若写成 7 个标量参数会触发
            // clippy `too_many_arguments`（门禁 `-D warnings`）。
            let tri = ScreenTri {
                a,
                b,
                c,
                iwa,
                iwb,
                iwc,
            };
            self.raster_tri(&tri, col);
        }
    }

    fn raster_tri(&mut self, t: &ScreenTri, color: [u8; 3]) {
        let ScreenTri {
            a,
            b,
            c,
            iwa,
            iwb,
            iwc,
        } = *t;
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
        if area.abs() < 1e-6 {
            return; // 屏幕上退化成一条线
        }
        let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i64;
        let max_x = a[0].max(b[0]).max(c[0]).ceil().min(self.w as f32 - 1.0) as i64;
        let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i64;
        let max_y = a[1].max(b[1]).max(c[1]).ceil().min(self.h as f32 - 1.0) as i64;
        if max_x < min_x || max_y < min_y {
            return;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let w0 = ((b[0] - px) * (c[1] - py) - (c[0] - px) * (b[1] - py)) / area;
                let w1 = ((c[0] - px) * (a[1] - py) - (a[0] - px) * (c[1] - py)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let inv_w = w0 * iwa + w1 * iwb + w2 * iwc;
                let idx = (y as usize) * self.w + (x as usize);
                if inv_w <= self.depth[idx] {
                    continue; // 被更近的东西挡住
                }
                self.depth[idx] = inv_w;
                self.set(x as usize, y as usize, color);
            }
        }
    }

    /// 画一条世界系线段。`on_top = true` 时忽略深度（坐标轴/轨迹要始终可见）。
    fn draw_line(&mut self, a: V3, b: V3, color: [u8; 3], on_top: bool) {
        let (Some((pa, iwa)), Some((pb, iwb))) = (self.project(a), self.project(b)) else {
            return;
        };
        let dx = pb[0] - pa[0];
        let dy = pb[1] - pa[1];
        let steps = dx.abs().max(dy.abs());
        if !steps.is_finite() {
            return;
        }
        let n = steps.ceil().max(1.0) as i64;
        for k in 0..=n {
            let t = k as f32 / n as f32;
            let x = pa[0] + dx * t;
            let y = pa[1] + dy * t;
            if x < 0.0 || y < 0.0 || x >= self.w as f32 || y >= self.h as f32 {
                continue;
            }
            let (xi, yi) = (x as usize, y as usize);
            let inv_w = iwa + (iwb - iwa) * t;
            let idx = yi * self.w + xi;
            if !on_top {
                if inv_w <= self.depth[idx] {
                    continue;
                }
                self.depth[idx] = inv_w;
            }
            self.set(xi, yi, color);
        }
    }

    /// TCP 幽灵线：走过的段亮、没走到的段暗。
    fn draw_trail(&mut self, trail: &[[f32; 3]], done: usize) {
        if trail.len() < 2 {
            return;
        }
        let done = done.min(trail.len() - 1);
        for (i, seg) in trail.windows(2).enumerate() {
            let color = if i < done {
                [255, 168, 64]
            } else {
                [96, 76, 52]
            };
            self.draw_line(V3::from_array(seg[0]), V3::from_array(seg[1]), color, true);
        }
    }

    /// TCP 标记：十字 + 中心点，永远画在最上面（否则会被自己手臂挡住）。
    fn draw_marker(&mut self, p: V3) {
        let Some(([x, y], _)) = self.project(p) else {
            return;
        };
        let (cx, cy) = (x as i64, y as i64);
        let color = [255, 96, 72];
        for d in -6i64..=6 {
            let half = if d.abs() <= 1 { 2 } else { 1 };
            self.put_rect(cx + d, cy, half, color);
            self.put_rect(cx, cy + d, half, color);
        }
    }

    fn put_rect(&mut self, cx: i64, cy: i64, half: i64, color: [u8; 3]) {
        for dy in -half..=half {
            for dx in -half..=half {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
                    continue;
                }
                self.set(x as usize, y as usize, color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一块朝向相机的四边形（两个三角形），`z` 越大越靠近默认相机。
    fn quad(color: [u8; 3], z: f32) -> Mesh {
        Mesh {
            verts: vec![
                [-800.0, -800.0, z],
                [800.0, -800.0, z],
                [800.0, 800.0, z],
                [-800.0, 800.0, z],
            ],
            tris: vec![[0, 1, 2], [0, 2, 3]],
            color,
        }
    }

    fn scene_with(meshes: Vec<Mesh>) -> Scene {
        let mut s = Scene::empty();
        s.grid = false;
        s.meshes = meshes;
        s
    }

    #[test]
    fn renders_something_besides_background() {
        let s = scene_with(vec![quad([200, 120, 60], 600.0)]);
        let img = render(&s, &Camera::default(), 320, 240);
        assert_eq!((img.w, img.h), (320, 240));
        let n = img.non_background();
        assert!(n > 3000, "该画满一大片，实得 {n} 像素");
    }

    #[test]
    fn zbuffer_keeps_the_nearer_face_whatever_the_draw_order() {
        let cam = Camera::default();
        // ① 先画远再画近（画家算法也会对）
        let far_first = scene_with(vec![quad([0, 0, 255], 300.0), quad([255, 0, 0], 900.0)]);
        let a = render(&far_first, &cam, 320, 240);
        // ② 先画近再画远（只有真 z-buffer 才对）
        let near_first = scene_with(vec![quad([255, 0, 0], 900.0), quad([0, 0, 255], 300.0)]);
        let b = render(&near_first, &cam, 320, 240);
        assert_eq!(
            a.diff_count(&b),
            0,
            "绘制顺序不该影响结果（z-buffer 的核心不变量）"
        );
        for (label, img) in [("远→近", &a), ("近→远", &b)] {
            let px = img.pixel(160, 120);
            assert!(
                px[0] > px[2] + 40,
                "{label}：中心像素应是更近的红色面，实得 {px:?}"
            );
        }
    }

    #[test]
    fn rendering_is_deterministic() {
        let s = scene_with(vec![quad([200, 120, 60], 600.0)]);
        let cam = Camera::default();
        let a = render(&s, &cam, 320, 240);
        let b = render(&s, &cam, 320, 240);
        assert_eq!(
            a.non_background(),
            b.non_background(),
            "同场景两次像素数必须一致"
        );
        assert_eq!(a.diff_count(&b), 0, "同场景两次必须逐字节一致");
    }

    #[test]
    fn empty_scene_is_all_background_and_does_not_panic() {
        let mut s = Scene::empty();
        s.grid = false;
        let img = render(&s, &Camera::default(), 64, 64);
        assert_eq!(img.non_background(), 0);
        // 退化尺寸也不许 panic（内部会 clamp 到 16）
        let tiny = render(&s, &Camera::default(), 1, 0);
        assert!(tiny.w >= 16 && tiny.h >= 16);
    }

    #[test]
    fn ppm_is_valid_and_sized() {
        let img = Image::new(3, 2);
        let p = img.to_ppm();
        assert!(p.starts_with(b"P6\n3 2\n255\n"), "P6 头必须正确");
        assert_eq!(p.len(), 11 + 3 * 2 * 3, "P6 = 头 + w*h*3");
        let big = render(
            &scene_with(vec![quad([200, 120, 60], 600.0)]),
            &Camera::default(),
            480,
            360,
        );
        // 头 = "P6\n" + "480 360\n" + "255\n" = 15 字节
        assert_eq!(big.to_ppm().len(), 15 + 480 * 360 * 3);
    }

    #[test]
    fn trail_and_marker_leave_ink() {
        let mut s = scene_with(Vec::new());
        s.trail = vec![
            [0.0, 0.0, 600.0],
            [600.0, 0.0, 600.0],
            [600.0, 600.0, 600.0],
        ];
        s.trail_done = 1;
        s.tcp = Some([600.0, 600.0, 600.0]);
        let img = render(&s, &Camera::default(), 320, 240);
        assert!(img.non_background() > 50, "幽灵线 + TCP 标记应该留下像素");
        // 标记是暖红：屏幕上必须存在 R 明显高于 B 的像素
        let reddish = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] > 180 && p[2] < 120)
            .count();
        assert!(reddish > 0, "TCP 标记应留下红色像素");
    }
}
