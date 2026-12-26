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
        if point_inside(host, probe_world) {
            return Ok(Interference::Containment { probe: probe_world });
        }
    }
    Ok(Interference::None)
}

/// 世界系点是否在放置体内部（射线奇偶，三个非轴对齐方向取多数，抑制退化）。
///
/// 语义：**包围体表面上的点**按「不在内部」处理（表面相交由窄相负责）。
pub fn point_inside(host: &PlacedMesh<'_>, p: [f64; 3]) -> bool {
    // 三条互不平行的方向：避免与轴对齐/共面三角形擦边导致奇偶抖动。
    let dirs: [[f64; 3]; 3] = [
        normalize([1.0, 1.0, 1.0]),
        normalize([1.0, -1.0, 0.0]),
        normalize([1.0, 2.0, -3.0]),
    ];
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
}
