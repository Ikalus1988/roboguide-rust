//! 关节角 → 世界系几何（「机器人动起来」落到这里）。
//!
//! ```text
//! joints ──rgx_kin::fk::forward──▶ Chain.frames[i]（第 i 节世界位姿 4×4）
//!        ──rgx_geom::rig::place_links──▶ PlacedLink.vertices（世界系顶点）
//!        ──本文件──▶ 线框边（Gizmos 直接画）+ 包围盒
//! ```
//!
//! 为什么输出「线框边」而不是三角面：`rgx-gui` 的 3D 是 Bevy，实体网格要
//! `Mesh3d` + `Assets<Mesh>`（API 无法在本机编译验证），而 **Gizmos 是既有的、
//! 已经跑通的绘制路径**。线框画的是**真三角面的边**，不是「关节空间伪 3D」。
//! 等实体网格在 Windows 上编过一次，再在这里加 `triangles()` 列表即可，接口不变。
//!
//! 注意：**软光栅出图**（[`raster_scene`] + [`super::raster`]）需要**原始三角面**，
//! 那是另一条只给冒烟/单测用的路径，不占窗口每帧的开销。

use rgx_geom::rig::place_links;
use rgx_kin::fk;

use super::model::StudioModel;

/// 一条线框边（世界系，mm）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WireEdge {
    /// 属于第几节（配色/排障用）。
    pub link_index: usize,
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// 基色（`rgx-gui` 里转 `Color::srgb`）。
    pub color: [u8; 3],
}

/// 一帧摆好的东西。
pub struct Frame {
    pub joints: Vec<f64>,
    /// 逐节世界位姿（与 `model.links` 同序）。
    pub frames: Vec<[[f64; 4]; 4]>,
    /// 真实 TCP 位置（mm）。
    pub tcp: [f64; 3],
    /// 真实 TCP 姿态（W/P/R，deg）。
    pub tcp_wpr: [f64; 3],
    /// 每节世界原点（mm）：冒烟里用它证明「网格真的动了」。
    pub link_origins: Vec<(usize, [f64; 3])>,
    /// 帧覆盖不到的节数（「没画」要和「画了没动」分开）。
    pub missing_frames: usize,
    /// FK 自己点名的未建模项（平行连杆等）。
    pub unmodeled: Vec<String>,
    /// 线框边（已按预算抽样）。
    pub wire: Vec<WireEdge>,
    /// 场景包围盒（mm），给相机取景。
    pub bounds: ([f64; 3], [f64; 3]),
    /// 三角面总数（抽样前）。
    pub triangles_total: usize,
    /// 实际画了多少个三角面的边。
    pub triangles_drawn: usize,
}

impl Frame {
    /// 骨架线：相邻节原点连线（8 条线就把「手臂」看清楚了，比线框便宜）。
    pub fn skeleton(&self) -> Vec<([f32; 3], [f32; 3])> {
        self.link_origins
            .windows(2)
            .map(|w| (to_f32(w[0].1), to_f32(w[1].1)))
            .collect()
    }

    /// 包围盒对角线长度（相机取景/标记尺寸用）。
    pub fn diagonal(&self) -> f64 {
        let (lo, hi) = self.bounds;
        ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt()
    }
}

/// 用一组关节角摆出这一帧。`wire_budget` = 最多画多少个三角面的边（0 = 不画线框）。
pub fn frame_of(model: &StudioModel, joints: &[f64], wire_budget: usize) -> Result<Frame, String> {
    let chain = fk::forward(&model.model, joints)
        .map_err(|e| format!("正运动学失败：{e}（机型轴口径未校准 / 关节数不匹配；不猜近似值）"))?;
    let placement =
        place_links(&model.links, &chain.frames).map_err(|e| format!("连杆摆位失败：{e}"))?;

    let mut link_origins: Vec<(usize, [f64; 3])> = Vec::with_capacity(placement.links.len());
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut triangles_total = 0usize;
    for placed in &placement.links {
        link_origins.push((placed.link_index, placed.world.translation));
        if let Some(link) = model
            .links
            .iter()
            .find(|l| l.link_index == placed.link_index)
        {
            triangles_total = triangles_total.saturating_add(link.mesh.triangle_count());
        }
        for v in &placed.vertices {
            for (m, x) in min.iter_mut().zip(v.iter()) {
                *m = m.min(*x as f32);
            }
            for (m, x) in max.iter_mut().zip(v.iter()) {
                *m = m.max(*x as f32);
            }
        }
    }

    let (tcp, tcp_wpr) = {
        let pose = chain.tcp_pose();
        ([pose.x, pose.y, pose.z], [pose.w, pose.p, pose.r])
    };
    for (m, x) in min.iter_mut().zip(tcp.iter()) {
        *m = m.min(*x as f32);
    }
    for (m, x) in max.iter_mut().zip(tcp.iter()) {
        *m = m.max(*x as f32);
    }
    if !min[0].is_finite() {
        // 没有网格也要能取景：以 TCP 为中心给 1m 立方体
        min = [
            tcp[0] as f32 - 500.0,
            tcp[1] as f32 - 500.0,
            tcp[2] as f32 - 500.0,
        ];
        max = [
            tcp[0] as f32 + 500.0,
            tcp[1] as f32 + 500.0,
            tcp[2] as f32 + 500.0,
        ];
    }

    let (wire, triangles_drawn) = wire_edges(&placement, model, wire_budget, triangles_total);

    Ok(Frame {
        joints: joints.to_vec(),
        frames: chain.frames,
        tcp,
        tcp_wpr,
        link_origins,
        missing_frames: placement.frames_missing_link,
        unmodeled: chain.unmodeled,
        wire,
        bounds: (
            [min[0] as f64, min[1] as f64, min[2] as f64],
            [max[0] as f64, max[1] as f64, max[2] as f64],
        ),
        triangles_total,
        triangles_drawn,
    })
}

/// 软光栅用的一帧：世界系三角面 + 幽灵线 + TCP（**只给冒烟与单测出图用**）。
///
/// 为什么不复用 [`frame_of`]：`Frame` 只带**抽样后的线框边**（窗口 Gizmos 要的形态），
/// 而实心渲染要原始三角面。这条路径只被 `--selftest`/单测调用，多一次 `place_links`
/// 无所谓；窗口每帧调的是 `frame_of`，不为此付代价。
pub fn raster_scene(
    model: &StudioModel,
    joints: &[f64],
    trail: &[[f64; 3]],
    trail_done: usize,
    grid: bool,
) -> Result<super::raster::Scene, String> {
    let chain = fk::forward(&model.model, joints).map_err(|e| format!("正运动学失败：{e}"))?;
    let placement =
        place_links(&model.links, &chain.frames).map_err(|e| format!("连杆摆位失败：{e}"))?;
    let mut meshes = Vec::with_capacity(placement.links.len());
    for placed in &placement.links {
        let Some(link) = model
            .links
            .iter()
            .find(|l| l.link_index == placed.link_index)
        else {
            continue;
        };
        meshes.push(super::raster::Mesh {
            verts: placed.vertices_f32(),
            tris: link.mesh.triangles().to_vec(),
            color: palette(placed.link_index),
        });
    }
    let tcp = chain.tcp_position();
    Ok(super::raster::Scene {
        meshes,
        trail: trail
            .iter()
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
            .collect(),
        trail_done,
        tcp: Some([tcp[0] as f32, tcp[1] as f32, tcp[2] as f32]),
        grid,
    })
}

/// 按预算抽样出线框边（每条边都会画，所以预算按**三角面**算）。
fn wire_edges(
    placement: &rgx_geom::rig::Placement,
    model: &StudioModel,
    budget: usize,
    total: usize,
) -> (Vec<WireEdge>, usize) {
    if budget == 0 || total == 0 {
        return (Vec::new(), 0);
    }
    let stride = total.div_ceil(budget).max(1);
    // 预分配容量必须按**实际可能写出的边数**（min(budget, total) 个面 × 3 条边）有界：
    // 旧写法 `budget * 3` 在 budget = usize::MAX 时整数溢出 panic，在 budget 接近
    // usize::MAX/3 时申请 isize::MAX 以上的字节直接 panic/OOM —— 而实际最多只写
    // total*3 条边。抽样步长与边顺序不受影响。
    let cap = budget.min(total).saturating_mul(3);
    let mut out = Vec::with_capacity(cap);
    let mut seen = 0usize;
    for placed in &placement.links {
        let Some(link) = model
            .links
            .iter()
            .find(|l| l.link_index == placed.link_index)
        else {
            continue;
        };
        let verts = &placed.vertices;
        let color = palette(placed.link_index);
        for tri in link.mesh.triangles() {
            let take = seen.is_multiple_of(stride);
            seen = seen.saturating_add(1);
            if !take {
                continue;
            }
            let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
            if idx.iter().any(|&i| i >= verts.len()) {
                continue;
            }
            for (p, q) in [(idx[0], idx[1]), (idx[1], idx[2]), (idx[2], idx[0])] {
                out.push(WireEdge {
                    link_index: placed.link_index,
                    a: to_f32(verts[p]),
                    b: to_f32(verts[q]),
                    color,
                });
            }
        }
    }
    let drawn = out.len() / 3;
    (out, drawn)
}

/// 连杆配色：按节号固定（转动时同一节颜色不变，眼睛靠它跟踪哪节在动）。
pub fn palette(link_index: usize) -> [u8; 3] {
    const PALETTE: [[u8; 3]; 8] = [
        [196, 124, 62],
        [206, 170, 74],
        [116, 168, 200],
        [148, 196, 138],
        [198, 136, 188],
        [158, 158, 168],
        [110, 196, 186],
        [176, 108, 96],
    ];
    PALETTE[link_index % PALETTE.len()]
}

fn to_f32(v: [f64; 3]) -> [f32; 3] {
    [v[0] as f32, v[1] as f32, v[2] as f32]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_kin::pose;
    use std::path::Path;

    use crate::studio::camera::Camera;
    use crate::studio::math::V3;

    fn synth() -> StudioModel {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth6-3d.def");
        StudioModel::from_def(&p).expect("合成 def 必须能载入")
    }

    #[test]
    fn zero_pose_origins_match_def_minus_base_offset() {
        let m = synth();
        let f = frame_of(&m, &[0.0; 6], 300).unwrap();
        let base = m.model.base_offset();
        for (i, link) in m.model.links.iter().enumerate() {
            let z = pose::translation(&link.zero_placement());
            let expect = [z[0] - base[0], z[1] - base[1], z[2] - base[2]];
            let got = f
                .link_origins
                .iter()
                .find(|(li, _)| *li == i)
                .map(|(_, p)| *p)
                .expect("每节都应有摆放结果");
            for (g, e) in got.iter().zip(expect.iter()) {
                assert!(
                    (g - e).abs() < 1e-6,
                    "第 {i} 节零位 {got:?} != def 零位 - base_offset {expect:?}"
                );
            }
        }
        assert_eq!(f.missing_frames, 0);
    }

    #[test]
    fn moving_joints_moves_origins_tcp_and_wire() {
        let m = synth();
        // 预算 400 ≥ 全部三角面（384）⇒ 不该抽样；预算不足的情形由下一条测试专用。
        let a = frame_of(&m, &[0.0; 6], 400).unwrap();
        let b = frame_of(&m, &[40.0, 15.0, -20.0, 0.0, 45.0, 10.0], 400).unwrap();
        let moved = a
            .link_origins
            .iter()
            .zip(b.link_origins.iter())
            .filter(|(x, y)| (0..3).any(|k| (x.1[k] - y.1[k]).abs() > 1.0))
            .count();
        assert!(moved >= 3, "至少 J1/J2/J3 之后的节要动，实得 {moved}");
        let d = ((a.tcp[0] - b.tcp[0]).powi(2)
            + (a.tcp[1] - b.tcp[1]).powi(2)
            + (a.tcp[2] - b.tcp[2]).powi(2))
        .sqrt();
        assert!(d > 50.0, "TCP 应明显移动，实得 {d:.3}mm");
        assert!(!a.wire.is_empty(), "线框边不能为空");
        assert_eq!(a.triangles_drawn, a.triangles_total, "预算足够时不该抽样");
        assert!(a.diagonal() > 200.0, "包围盒 {} 太小", a.diagonal());
    }

    #[test]
    fn wire_budget_is_respected() {
        let m = synth();
        let f = frame_of(&m, &[0.0; 6], 8).unwrap();
        assert!(
            f.triangles_drawn <= 8,
            "预算 8 却画了 {} 个三角面",
            f.triangles_drawn
        );
        assert!(f.triangles_drawn > 0);
        assert_eq!(f.wire.len(), f.triangles_drawn * 3, "每个三角面 3 条边");
        let zero = frame_of(&m, &[0.0; 6], 0).unwrap();
        assert!(zero.wire.is_empty(), "预算 0 = 不画线框");
    }

    #[test]
    fn raster_scene_covers_every_link_and_is_driven_by_joints() {
        let m = synth();
        let a = raster_scene(&m, &[0.0; 6], &[], 0, false).unwrap();
        assert_eq!(a.meshes.len(), m.links.len(), "每节都要有一块网格");
        for mesh in &a.meshes {
            for tri in &mesh.tris {
                assert!(
                    tri.iter().all(|&i| (i as usize) < mesh.verts.len()),
                    "索引越界：{tri:?}（顶点 {} 个）",
                    mesh.verts.len()
                );
            }
        }
        // 关节一动，世界顶点必须跟着变 —— 这是「网格随 FK 变换」在渲染侧的对应判据
        let b = raster_scene(&m, &[40.0, 15.0, -20.0, 0.0, 45.0, 10.0], &[], 0, false).unwrap();
        let moved = a
            .meshes
            .iter()
            .zip(b.meshes.iter())
            .filter(|(x, y)| {
                x.verts
                    .iter()
                    .zip(y.verts.iter())
                    .any(|(p, q)| (p[0] - q[0]).abs() > 0.5 || (p[1] - q[1]).abs() > 0.5)
            })
            .count();
        assert!(moved >= 3, "至少 3 节网格应随关节移动，实得 {moved}");
        // 幽灵线原样带进去（数量不变）
        let trail = vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]];
        let c = raster_scene(&m, &[0.0; 6], &trail, 1, false).unwrap();
        assert_eq!(c.trail.len(), 2);
    }

    #[test]
    fn renders_the_real_robot_frame() {
        let m = synth();
        let f = frame_of(&m, &[0.0; 6], 0).unwrap();
        let mut cam = Camera::default();
        cam.frame_bounds(
            V3::new(
                f.bounds.0[0] as f32,
                f.bounds.0[1] as f32,
                f.bounds.0[2] as f32,
            ),
            V3::new(
                f.bounds.1[0] as f32,
                f.bounds.1[1] as f32,
                f.bounds.1[2] as f32,
            ),
        );
        let scene = raster_scene(&m, &[0.0; 6], &[], 0, true).unwrap();
        let img = super::super::raster::render(&scene, &cam, 320, 240);
        let n = img.non_background();
        assert!(
            n > 3000,
            "0 位姿的机器人 + 地面网格该画出足够像素，实得 {n}"
        );
    }
}
