//! 双模式碰撞判定（G2.1）。
//!
//! - **穷举模式** [`colliding_pairs_exhaustive`]：全对窄相，测试基准。
//! - **实时模式** [`colliding_pairs_realtime`]：BVH 宽相 + 同一窄相。
//!   判据：**无漏报**（realtime ⊇ exhaustive）；两者对候选对跑完全相同的
//!   窄相函数，故保守宽相成立时结果集相等。
//!
//! gap 语义：碰撞 ⇔ 三角形对相交（含相触）或最小距离 < gap（严格）。
//! `gap = 0` 退化为接触/穿透判定。恰好等于 gap 不算碰撞（净空要求恰好满足）。
//!
//! # 表面相交 ≠ 干涉：整体包含的假阴性（11-26 复盘补丁）
//!
//! 纯三角形对窄相**检测不到「一个网格整体落在另一个网格内部、表面完全不相交」**
//! （例如小盒子完全在大盒子肚子里）。这类情形对工位检查是真实存在的（刀具/传感器
//! 整体进入容器），所以判定入口改用 [`interference`]：先跑表面窄相，没相交时再用
//! 「射线奇偶」做包含判定，三种结论显式区分（None / Surface / Containment）。
//! [`colliding_pairs_exhaustive`] / [`colliding_pairs_realtime`] 语义**不变**（表面口径），
//! 只是不再是「干涉」的唯一答案。

use crate::bvh::{self, Bvh};
use crate::mesh::TriMesh;
use crate::transform::Transform;
use crate::tri_tri;
use crate::{GeomError, Triangle};

/// 放置好的网格：网格 + 其 BVH + 刚体位姿（本地 → 世界）。
#[derive(Debug, Clone, Copy)]
pub struct PlacedMesh<'a> {
    pub mesh: &'a TriMesh,
    pub bvh: &'a Bvh,
    pub transform: Transform,
}

impl<'a> PlacedMesh<'a> {
    /// 构造放置体。
    pub fn new(mesh: &'a TriMesh, bvh: &'a Bvh, transform: Transform) -> PlacedMesh<'a> {
        PlacedMesh {
            mesh,
            bvh,
            transform,
        }
    }
}

/// 穷举模式：所有三角形对逐一窄相。返回碰撞对（a 序号, b 序号），升序。
pub fn colliding_pairs_exhaustive(
    a: &PlacedMesh<'_>,
    b: &PlacedMesh<'_>,
    gap: f64,
) -> Result<Vec<(u32, u32)>, GeomError> {
    validate_gap(gap)?;
    let b_to_a = a.transform.inverse().compose(&b.transform);
    let mut out = Vec::new();
    for i in 0..a.mesh.triangle_count() {
        let ta = a.mesh.triangle_vertices(i);
        for j in 0..b.mesh.triangle_count() {
            let tb = transform_tri(b.mesh.triangle_vertices(j), &b_to_a);
            if pair_collides(&ta, &tb, gap) {
                out.push((i as u32, j as u32));
            }
        }
    }
    Ok(out)
}

/// 实时模式：BVH 宽相 + 同一窄相。返回碰撞对，升序。
///
/// 无漏报保证：宽相（[`bvh::candidate_pairs`]）保守，被剪对必不碰撞。
pub fn colliding_pairs_realtime(
    a: &PlacedMesh<'_>,
    b: &PlacedMesh<'_>,
    gap: f64,
) -> Result<Vec<(u32, u32)>, GeomError> {
    validate_gap(gap)?;
    validate_mesh_bvh_consistency(a, b)?;
    let b_to_a = a.transform.inverse().compose(&b.transform);
    let candidates = bvh::candidate_pairs(a.bvh, b.bvh, &b_to_a, gap);
    let mut out = Vec::new();
    for (i, j) in candidates {
        let ta = a.mesh.triangle_vertices(i as usize);
        let tb = transform_tri(b.mesh.triangle_vertices(j as usize), &b_to_a);
        if pair_collides(&ta, &tb, gap) {
            out.push((i, j));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// 单对窄相：相交（含相触）或最小距离 < gap。
fn pair_collides(a: &Triangle, b: &Triangle, gap: f64) -> bool {
    if tri_tri::triangles_intersect(a, b) {
        return true;
    }
    gap > 0.0 && tri_tri::triangle_distance(a, b) < gap
}

fn transform_tri(t: Triangle, xform: &Transform) -> Triangle {
    [
        xform.apply_point(t[0]),
        xform.apply_point(t[1]),
        xform.apply_point(t[2]),
    ]
}

fn validate_gap(gap: f64) -> Result<(), GeomError> {
    if !gap.is_finite() {
        return Err(GeomError::NonFiniteGap);
    }
    if gap < 0.0 {
        return Err(GeomError::NegativeGap(gap));
    }
    Ok(())
}

/// 宽相入口前置校验：每侧 BVH 必须构建于对应网格（三角形数相等）。
///
/// 否则 `candidate_pairs` 返回的三角形序号会拿去 `mesh.triangle_vertices` 索引，
/// 越界即 panic、不越界也会静默取错三角形得出错误碰撞结论。
fn validate_mesh_bvh_consistency(a: &PlacedMesh<'_>, b: &PlacedMesh<'_>) -> Result<(), GeomError> {
    let a_bvh = a.bvh.triangle_count();
    let a_mesh = a.mesh.triangle_count();
    let b_bvh = b.bvh.triangle_count();
    let b_mesh = b.mesh.triangle_count();
    if a_bvh != a_mesh || b_bvh != b_mesh {
        return Err(GeomError::BvhMeshMismatch {
            a_bvh,
            a_mesh,
            b_bvh,
            b_mesh,
        });
    }
    Ok(())
}

/// 干涉结论：比「碰撞对」多一档——整体包含时**表面并不相交**。
#[derive(Debug, Clone, PartialEq)]
pub enum Interference {
    /// 无干涉。
    None,
    /// 表面相交或净空不足（碰撞对，升序）。
    Surface(Vec<(u32, u32)>),
    /// 一个网格整体落在另一个网格内部（表面不相交）：给出内部探针点（世界系）。
    Containment { probe: [f64; 3] },
}

/// 干涉判定（表面窄相 + 包含判定），工位/刀具检查的推荐入口。
///
/// `gap > 0` 时「净空不足」按表面窄相处理；包含判定与 gap 无关（整体进入就是干涉）。
pub fn interference(
    a: &PlacedMesh<'_>,
    b: &PlacedMesh<'_>,
    gap: f64,
) -> Result<Interference, GeomError> {
    validate_gap(gap)?;
    let pairs = colliding_pairs_realtime(a, b, gap)?;
    if !pairs.is_empty() {
        return Ok(Interference::Surface(pairs));
    }
    // 包含判定：拿 a 的一个顶点当探针看是否在 b 内，反之亦然。
    for (probe, host) in [(a, b), (b, a)] {
        let Some(probe_world) = probe
            .mesh
            .vertices()
            .first()
            .map(|v| probe.transform.apply_point(*v))
        else {
            continue;
        };
        if point_inside_checked(host, probe_world)? {
            return Ok(Interference::Containment { probe: probe_world });
        }
    }
    Ok(Interference::None)
}

/// 三条互不平行的射线方向（避免与轴对齐/共面三角形擦边导致奇偶抖动）。
fn point_inside_dirs() -> [[f64; 3]; 3] {
    [
        normalize([1.0, 1.0, 1.0]),
        normalize([1.0, -1.0, 0.0]),
        normalize([1.0, 2.0, -3.0]),
    ]
}

/// 世界系点是否在放置体内部（射线奇偶，三个非轴对齐方向取多数，抑制退化）。
///
/// 语义与历史实现一致：**包围体表面上的点**不是「内部」（表面相交由窄相负责）。
/// 生产实现走 `host.bvh` 的保守射线候选（只剪确定与射线无交的节点），最终仍用
/// 同一个 [`ray_hits_triangle`] 对候选三角形判定；`host.bvh` 与 `host.mesh`
/// 三角形数错配时 **fail-closed 返回 false**（`point_inside_checked` 返回错误，
/// `interference` 会向上传播错误；不 panic、不信任错配索引）。
pub fn point_inside(host: &PlacedMesh<'_>, p: [f64; 3]) -> bool {
    point_inside_checked(host, p).unwrap_or(false)
}

/// [`point_inside`] 的显式错误版本：校验 host BVH 与 mesh 三角形数一致；
/// 错配返回 [`GeomError::BvhMeshMismatchHost`]（fail-closed）。
pub fn point_inside_checked(host: &PlacedMesh<'_>, p: [f64; 3]) -> Result<bool, GeomError> {
    let host_bvh = host.bvh.triangle_count();
    let host_mesh = host.mesh.triangle_count();
    if host_bvh != host_mesh {
        return Err(GeomError::BvhMeshMismatchHost {
            bvh: host_bvh,
            mesh: host_mesh,
        });
    }
    // 与历史全量扫描同口径：非有限探针不会命中任何三角形 ⇒ not inside。
    if !p.iter().all(|c| c.is_finite()) {
        return Ok(false);
    }
    let inv = host.transform.inverse();
    let origin_local = inv.apply_point(p);
    let mut inside_votes = 0;
    for d in point_inside_dirs() {
        let d_local = normalize(inv.apply_vector(d));
        let mut crossings = 0usize;
        for idx in host.bvh.ray_candidate_triangles(origin_local, d_local) {
            let tri = transform_tri(host.mesh.triangle_vertices(idx as usize), &host.transform);
            if ray_hits_triangle(p, d, &tri) {
                crossings += 1;
            }
        }
        if crossings % 2 == 1 {
            inside_votes += 1;
        }
    }
    Ok(inside_votes >= 2)
}

/// 全量扫描参照实现（不依赖 BVH，保留原始语义；用于测试/对拍基线）。
pub fn point_inside_full_scan(host: &PlacedMesh<'_>, p: [f64; 3]) -> bool {
    // 三条互不平行的方向：避免与轴对齐/共面三角形擦边导致奇偶抖动。
    let dirs = point_inside_dirs();
    let tris: Vec<Triangle> = (0..host.mesh.triangle_count())
        .map(|i| transform_tri(host.mesh.triangle_vertices(i), &host.transform))
        .collect();
    let mut inside_votes = 0;
    for d in dirs {
        let mut crossings = 0usize;
        for tri in &tris {
            if ray_hits_triangle(p, d, tri) {
                crossings += 1;
            }
        }
        if crossings % 2 == 1 {
            inside_votes += 1;
        }
    }
    inside_votes >= 2
}

/// Möller–Trumbore 射线-三角形求交（只关心「前方命中」，平行/退化三角形直接跳过）。
fn ray_hits_triangle(origin: [f64; 3], dir: [f64; 3], tri: &Triangle) -> bool {
    const EPS: f64 = 1e-12;
    let e1 = sub(tri[1], tri[0]);
    let e2 = sub(tri[2], tri[0]);
    let h = cross(dir, e2);
    let det = dot(e1, h);
    if det.abs() < EPS {
        return false;
    }
    let inv = 1.0 / det;
    let s = sub(origin, tri[0]);
    let u = dot(s, h) * inv;
    if !(-EPS..=1.0 + EPS).contains(&u) {
        return false;
    }
    let q = cross(s, e1);
    let v = dot(dir, q) * inv;
    if v < -EPS || u + v > 1.0 + EPS {
        return false;
    }
    let t = dot(e2, q) * inv;
    t > EPS
}

fn normalize(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    if n <= 0.0 {
        a
    } else {
        [a[0] / n, a[1] / n, a[2] / n]
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single_tri_mesh() -> TriMesh {
        TriMesh::new(
            vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            vec![[0, 1, 2]],
        )
        .unwrap()
    }

    #[test]
    fn exhaustive_matches_expected_on_offset_pair() {
        let m = single_tri_mesh();
        let bv = Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bv, Transform::identity());
        let t = Transform::from_translation([0.0, 0.0, 0.5]).unwrap();
        let b = PlacedMesh::new(&m, &bv, t);
        // 接触模式：0.5mm 错开 → 不碰
        assert!(colliding_pairs_exhaustive(&a, &b, 0.0).unwrap().is_empty());
        // gap=1.0 → 碰撞
        assert_eq!(
            colliding_pairs_exhaustive(&a, &b, 1.0).unwrap(),
            vec![(0, 0)]
        );
    }

    #[test]
    fn realtime_superset_of_exhaustive() {
        let m = single_tri_mesh();
        let bv = Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bv, Transform::identity());
        let t = Transform::from_translation([3.0, 1.0, 0.2]).unwrap();
        let b = PlacedMesh::new(&m, &bv, t);
        for gap in [0.0, 0.1, 1.0, 5.0] {
            let ex = colliding_pairs_exhaustive(&a, &b, gap).unwrap();
            let rt = colliding_pairs_realtime(&a, &b, gap).unwrap();
            for p in &ex {
                assert!(rt.contains(p), "gap={gap} 时实时漏报 {p:?}");
            }
        }
    }

    fn box_mesh(lo: f64, hi: f64) -> TriMesh {
        let v = vec![
            [lo, lo, lo],
            [hi, lo, lo],
            [hi, hi, lo],
            [lo, hi, lo],
            [lo, lo, hi],
            [hi, lo, hi],
            [hi, hi, hi],
            [lo, hi, hi],
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [2, 3, 7],
            [2, 7, 6],
            [1, 2, 6],
            [1, 6, 5],
            [0, 4, 7],
            [0, 7, 3],
        ];
        TriMesh::new(v, t).expect("box")
    }

    #[test]
    fn point_inside_detects_containment() {
        let host = box_mesh(0.0, 1.0);
        let hb = Bvh::build(&host);
        let placed = PlacedMesh::new(&host, &hb, Transform::identity());
        assert!(point_inside(&placed, [0.5, 0.5, 0.5]), "体内点必须判内部");
        assert!(!point_inside(&placed, [1.5, 0.5, 0.5]), "体外点必须判外部");
        assert!(!point_inside(&placed, [-0.01, 0.5, 0.5]));
        // 平移后的放置体：点跟着走
        let moved = PlacedMesh::new(
            &host,
            &hb,
            Transform::from_translation([10.0, 0.0, 0.0]).expect("t"),
        );
        assert!(point_inside(&moved, [10.5, 0.5, 0.5]));
        assert!(!point_inside(&moved, [0.5, 0.5, 0.5]));
    }

    #[test]
    fn interference_reports_containment_not_none() {
        // 小盒子完整落在大盒子内部：表面不相交，但必须是干涉（曾是假阴性）
        let big = box_mesh(0.0, 1.0);
        let small = box_mesh(0.4, 0.6);
        let (big_bvh, small_bvh) = (Bvh::build(&big), Bvh::build(&small));
        let a = PlacedMesh::new(&small, &small_bvh, Transform::identity());
        let b = PlacedMesh::new(&big, &big_bvh, Transform::identity());
        assert!(matches!(
            interference(&a, &b, 0.0).expect("ok"),
            Interference::Containment { .. }
        ));
        // 表面相表达式仍走 Surface
        let shifted = PlacedMesh::new(
            &small,
            &small_bvh,
            Transform::from_translation([0.5, 0.0, 0.0]).expect("t"),
        );
        assert!(matches!(
            interference(&shifted, &b, 0.0).expect("ok"),
            Interference::Surface(_)
        ));
        // 远离 → None
        let far = PlacedMesh::new(
            &small,
            &small_bvh,
            Transform::from_translation([5.0, 0.0, 0.0]).expect("t"),
        );
        assert_eq!(interference(&far, &b, 0.0).expect("ok"), Interference::None);
    }

    #[test]
    fn invalid_gap_is_error() {
        let m = single_tri_mesh();
        let bv = Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bv, Transform::identity());
        assert_eq!(
            colliding_pairs_exhaustive(&a, &a, -0.1),
            Err(GeomError::NegativeGap(-0.1))
        );
        assert_eq!(
            colliding_pairs_realtime(&a, &a, f64::NAN),
            Err(GeomError::NonFiniteGap)
        );
    }

    #[test]
    fn realtime_still_works_when_bvh_matches_mesh() {
        // 正常构造（mesh 与其 bvh 三角形数一致）仍照常工作——校验不误伤合法路径。
        let m = single_tri_mesh();
        let bv = Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bv, Transform::identity());
        let t = Transform::from_translation([0.0, 0.0, 0.5]).unwrap();
        let b = PlacedMesh::new(&m, &bv, t);
        assert!(colliding_pairs_realtime(&a, &b, 0.0).unwrap().is_empty());
        assert_eq!(colliding_pairs_realtime(&a, &b, 1.0).unwrap(), vec![(0, 0)]);
    }

    #[test]
    fn realtime_rejects_bvh_mesh_triangle_count_mismatch() {
        // mesh 与 bvh 三角形数不同 ⇒ 明报 BvhMeshMismatch，不 panic、不继续用错配索引。
        let one = single_tri_mesh(); // 1 三角形
        let boxm = box_mesh(0.0, 1.0); // 12 三角形
        let one_bvh = Bvh::build(&one);
        let box_bvh = Bvh::build(&boxm);
        assert_eq!(one_bvh.triangle_count(), 1);
        assert_eq!(box_bvh.triangle_count(), 12);

        // a 侧错配：mesh 是 box(12) 但 bvh 是 one(1) —— 旧实现会越界 panic。
        let a_bad = PlacedMesh::new(&boxm, &one_bvh, Transform::identity());
        let b_ok = PlacedMesh::new(&one, &one_bvh, Transform::identity());
        assert_eq!(
            colliding_pairs_realtime(&a_bad, &b_ok, 0.0),
            Err(GeomError::BvhMeshMismatch {
                a_bvh: 1,
                a_mesh: 12,
                b_bvh: 1,
                b_mesh: 1,
            })
        );

        // b 侧错配：mesh 是 one(1) 但 bvh 是 box(12) —— 旧实现会用错三角形序号静默错判。
        let a_ok = PlacedMesh::new(&one, &one_bvh, Transform::identity());
        let b_bad = PlacedMesh::new(&one, &box_bvh, Transform::identity());
        assert_eq!(
            colliding_pairs_realtime(&a_ok, &b_bad, 0.0),
            Err(GeomError::BvhMeshMismatch {
                a_bvh: 1,
                a_mesh: 1,
                b_bvh: 12,
                b_mesh: 1,
            })
        );
    }

    // ---- G2.1 后续：point_inside BVH 加速等价性 / 负控 / 大网格性能（合成夹具） ----

    struct TestRng {
        state: u64,
    }

    impl TestRng {
        fn new(seed: u64) -> TestRng {
            TestRng { state: seed }
        }
        fn next_u64(&mut self) -> u64 {
            self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn next_f64(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn range(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.next_f64()
        }
    }

    /// 任意轴对齐盒子网格（12 三角形，合成）。
    fn box_mesh_bounds(lo: [f64; 3], hi: [f64; 3]) -> TriMesh {
        let (x0, y0, z0) = (lo[0], lo[1], lo[2]);
        let (x1, y1, z1) = (hi[0], hi[1], hi[2]);
        #[rustfmt::skip]
        let v = vec![
            [x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0],
            [x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1],
        ];
        #[rustfmt::skip]
        let t = vec![
            [0, 2, 1], [0, 3, 2],
            [4, 5, 6], [4, 6, 7],
            [0, 1, 5], [0, 5, 4],
            [2, 3, 7], [2, 7, 6],
            [1, 2, 6], [1, 6, 5],
            [0, 4, 7], [0, 7, 3],
        ];
        TriMesh::new(v, t).expect("synthetic box bounds must be non-degenerate")
    }

    /// 细分立方体表面网格：6 面 × n×n 格 × 2 三角形 = 12 n² 三角形。
    fn subdivided_cube_mesh(n: usize) -> TriMesh {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        type Quad = ([f64; 3], [f64; 3], [f64; 3], [f64; 3]);
        let faces: [Quad; 6] = [
            (
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ), // z=0
            (
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 0.0, 1.0],
            ), // z=1
            (
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            ), // y=0
            (
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ), // y=1
            (
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 1.0, 1.0],
                [0.0, 0.0, 1.0],
            ), // x=0
            (
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 0.0],
            ), // x=1
        ];
        for (o, u, uv, v) in faces {
            let base = vertices.len() as u32;
            for iy in 0..=n {
                for ix in 0..=n {
                    let fu = ix as f64 / n as f64;
                    let fv = iy as f64 / n as f64;
                    let p = [
                        o[0] + u[0] * fu + v[0] * fv + (uv[0] - u[0] - v[0]) * fu * fv,
                        o[1] + u[1] * fu + v[1] * fv + (uv[1] - u[1] - v[1]) * fu * fv,
                        o[2] + u[2] * fu + v[2] * fv + (uv[2] - u[2] - v[2]) * fu * fv,
                    ];
                    vertices.push(p);
                }
            }
            let row = (n + 1) as u32;
            for iy in 0..n as u32 {
                for ix in 0..n as u32 {
                    let a = base + iy * row + ix;
                    let b = a + 1;
                    let c = a + row;
                    let d = c + 1;
                    triangles.push([a, b, d]);
                    triangles.push([a, d, c]);
                }
            }
        }
        TriMesh::new(vertices, triangles).expect("synthetic subdivided cube")
    }

    #[test]
    fn point_inside_bvh_matches_full_scan_on_512_random_points() {
        let mut rng = TestRng::new(0x5EED_C0DE);
        let mut compared = 0usize;
        let mut inside_hits = 0usize;
        let mut outside_hits = 0usize;
        for case in 0..16 {
            let lo = [
                -rng.range(0.3, 1.5),
                -rng.range(0.3, 1.5),
                -rng.range(0.3, 1.5),
            ];
            let hi = [
                rng.range(0.3, 1.5),
                rng.range(0.3, 1.5),
                rng.range(0.3, 1.5),
            ];
            let host = box_mesh_bounds(lo, hi);
            let bvh = Bvh::build(&host);
            let mut axis = [
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
                rng.range(-1.0, 1.0),
            ];
            if axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2] < 1e-6 {
                axis = [1.0, 0.0, 0.0];
            }
            let rot = Transform::from_axis_angle(axis, rng.range(0.0, std::f64::consts::TAU))
                .expect("finite rotation");
            let tr = Transform::from_translation([
                rng.range(-20.0, 20.0),
                rng.range(-20.0, 20.0),
                rng.range(-20.0, 20.0),
            ])
            .expect("finite translation");
            let placed = PlacedMesh::new(&host, &bvh, tr.compose(&rot));
            for k in 0..32 {
                let mut local = [0.0_f64; 3];
                match k % 4 {
                    // 体内点
                    0 => {
                        for i in 0..3 {
                            local[i] = lo[i] + (hi[i] - lo[i]) * rng.range(0.05, 0.95);
                        }
                    }
                    // 体外点（一个坐标越界，其余在范围内）
                    1 => {
                        for i in 0..3 {
                            local[i] = lo[i] + (hi[i] - lo[i]) * rng.range(0.05, 0.95);
                        }
                        let axis = (k / 4) % 3;
                        if (k / 4) % 2 == 0 {
                            local[axis] = hi[axis] + rng.range(0.05, 2.0);
                        } else {
                            local[axis] = lo[axis] - rng.range(0.05, 2.0);
                        }
                    }
                    // 表面/棱/顶点边界点（覆盖射线擦边）
                    2 => {
                        for i in 0..3 {
                            local[i] = lo[i] + (hi[i] - lo[i]) * rng.range(0.0, 1.0);
                        }
                        let axis = (k / 4) % 3;
                        local[axis] = if (k / 4) % 2 == 0 { lo[axis] } else { hi[axis] };
                    }
                    // 近表面 ±微小偏移点
                    _ => {
                        for i in 0..3 {
                            local[i] = lo[i] + (hi[i] - lo[i]) * rng.range(0.05, 0.95);
                        }
                        let axis = (k / 4) % 3;
                        let delta = rng.range(1e-9, 1e-3);
                        local[axis] = if (k / 4) % 2 == 0 {
                            hi[axis] + delta
                        } else {
                            lo[axis] - delta
                        };
                    }
                }
                let world = placed.transform.apply_point(local);
                let fast = point_inside(&placed, world);
                let full = point_inside_full_scan(&placed, world);
                assert_eq!(
                    fast, full,
                    "case={case} k={k} p={world:?}: BVH 与全量扫描不一致"
                );
                compared += 1;
                if fast {
                    inside_hits += 1;
                }
                if k % 4 == 1 && !fast {
                    outside_hits += 1;
                }
            }
        }
        assert_eq!(compared, 512, "N>=256 属性对比");
        assert!(inside_hits > 0, "随机点必须覆盖内部命中");
        assert!(outside_hits > 0, "随机点必须覆盖外部未命中");
    }

    #[test]
    fn point_inside_boundary_nan_sliver_and_mismatch_fail_closed() {
        let host = box_mesh(0.0, 1.0);
        let bvh = Bvh::build(&host);
        let placed = PlacedMesh::new(&host, &bvh, Transform::identity());

        // 盒外 / 顶点 / 棱中点 / 面中心 / 擦边射线（[1,1,1] 穿过两个顶点）
        let boundary_pts: [[f64; 3]; 15] = [
            [2.0, 0.5, 0.5],
            [-0.5, 0.5, 0.5],
            [0.5, -0.5, 0.5],
            [0.5, 0.5, -0.5],
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.5, 0.0, 0.0],
            [0.0, 0.5, 0.0],
            [0.0, 0.0, 0.5],
            [0.5, 0.5, 0.0],
            [0.5, 0.5, 1.0],
            [-0.5, -0.5, -0.5],
            [1.5, 1.5, 1.5],
        ];
        for p in boundary_pts {
            assert_eq!(
                point_inside(&placed, p),
                point_inside_full_scan(&placed, p),
                "边界/擦边点 {p:?} BVH 与全量扫描必须一致"
            );
        }

        // 非有限探针：两边都不 panic 且结果一致（not inside）
        for p in [
            [f64::NAN, 0.5, 0.5],
            [0.5, f64::INFINITY, 0.5],
            [0.5, 0.5, f64::NEG_INFINITY],
        ] {
            assert_eq!(point_inside(&placed, p), point_inside_full_scan(&placed, p));
            assert!(!point_inside(&placed, p));
        }

        // 近退化薄片（合法非零面积）：不影响逐点一致 / 不 panic
        let sliver = box_mesh_bounds([0.0, 0.0, 0.0], [1.0, 1.0, 1e-9]);
        let sliver_bvh = Bvh::build(&sliver);
        let sliver_placed = PlacedMesh::new(&sliver, &sliver_bvh, Transform::identity());
        for p in [
            [0.5, 0.5, 0.0],
            [0.5, 0.5, 5e-10],
            [0.5, 0.5, 1e-9],
            [0.5, 0.5, 2e-9],
        ] {
            assert_eq!(
                point_inside(&sliver_placed, p),
                point_inside_full_scan(&sliver_placed, p),
                "薄片点 {p:?} BVH 与全量扫描必须一致"
            );
        }

        // BVH 与 mesh 三角形数错配：bool 版 fail-closed=false；checked 版显式 Err
        let other = single_tri_mesh();
        let other_bvh = Bvh::build(&other);
        let mismatched = PlacedMesh::new(&host, &other_bvh, Transform::identity());
        assert!(!point_inside(&mismatched, [0.5, 0.5, 0.5]));
        assert_eq!(
            point_inside_checked(&mismatched, [0.5, 0.5, 0.5]),
            Err(GeomError::BvhMeshMismatchHost { bvh: 1, mesh: 12 })
        );
        // 配对入口仍由既有 BvhMeshMismatch 拦截（interference 不 panic）
        let ok_mesh = single_tri_mesh();
        let ok_placed = PlacedMesh::new(&ok_mesh, &other_bvh, Transform::identity());
        assert_eq!(
            interference(&mismatched, &ok_placed, 0.0),
            Err(GeomError::BvhMeshMismatch {
                a_bvh: 1,
                a_mesh: 12,
                b_bvh: 1,
                b_mesh: 1,
            })
        );
    }

    #[test]
    fn point_inside_bvh_is_faster_and_fewer_candidates_on_large_mesh() {
        let n = 25usize;
        let mesh = subdivided_cube_mesh(n);
        let total = mesh.triangle_count();
        assert_eq!(total, 12 * n * n, "细分立方体三角形数应为 12 n^2");
        let bvh = Bvh::build(&mesh);
        let placed = PlacedMesh::new(&mesh, &bvh, Transform::identity());

        let mut rng = TestRng::new(0xC0FFEE);
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for i in 0..32 {
            let mut p = [
                rng.range(-0.2, 1.2),
                rng.range(-0.2, 1.2),
                rng.range(-0.2, 1.2),
            ];
            if i % 2 == 0 {
                p = [
                    rng.range(0.2, 0.8),
                    rng.range(0.2, 0.8),
                    rng.range(0.2, 0.8),
                ];
            }
            pts.push(p);
        }

        // 候选三角形数：B 的每条射线候选必须显著少于全量
        let dirs = point_inside_dirs();
        let mut sum_cands = 0usize;
        let mut max_cands = 0usize;
        for p in &pts {
            for d in dirs {
                let c = bvh.ray_candidate_triangles(*p, d).len();
                sum_cands += c;
                max_cands = max_cands.max(c);
            }
        }
        let avg_cands = sum_cands as f64 / (pts.len() * dirs.len()) as f64;
        assert!(
            max_cands < total / 4,
            "大网格单射线候选应显著小于全量：max={max_cands} total={total}"
        );
        assert!(
            avg_cands < (total as f64) / 10.0,
            "大网格平均候选应显著小于全量：avg={avg_cands:.2} total={total}"
        );

        // 正确性：大网格上 BVH 与全量逐点一致
        for p in &pts {
            assert_eq!(
                point_inside(&placed, *p),
                point_inside_full_scan(&placed, *p),
                "大网格 p={p:?} BVH 与全量扫描不一致"
            );
        }

        // 耗时：重复查询计时（debug 测试也应有显著差距；记录数字供人工复核）
        let reps = 8usize;
        let t0 = std::time::Instant::now();
        let mut fast_sink = 0usize;
        for _ in 0..reps {
            for p in &pts {
                fast_sink += usize::from(point_inside(&placed, *p));
            }
        }
        let fast_elapsed = t0.elapsed();
        let t1 = std::time::Instant::now();
        let mut full_sink = 0usize;
        for _ in 0..reps {
            for p in &pts {
                full_sink += usize::from(point_inside_full_scan(&placed, *p));
            }
        }
        let full_elapsed = t1.elapsed();
        assert_eq!(fast_sink, full_sink, "计时同时必须结果一致");
        assert!(
            fast_elapsed.saturating_mul(2) < full_elapsed,
            "BVH 应显著快于全量扫描：fast={fast_elapsed:?} full={full_elapsed:?}"
        );
        println!(
            "G21_POINT_INSIDE_BVH: tris={} pts={} rays/point={} avg_candidates={:.2} max_candidates={} fast_elapsed={:?} full_elapsed={:?} speedup={:.1}x",
            total,
            pts.len(),
            dirs.len(),
            avg_cands,
            max_cands,
            fast_elapsed,
            full_elapsed,
            full_elapsed.as_secs_f64() / fast_elapsed.as_secs_f64()
        );
    }
}
