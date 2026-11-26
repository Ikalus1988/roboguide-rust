//! 双模式碰撞判定（G2.1）。
//!
//! - **穷举模式** [`colliding_pairs_exhaustive`]：全对窄相，测试基准。
//! - **实时模式** [`colliding_pairs_realtime`]：BVH 宽相 + 同一窄相。
//!   判据：**无漏报**（realtime ⊇ exhaustive）；两者对候选对跑完全相同的
//!   窄相函数，故保守宽相成立时结果集相等。
//!
//! gap 语义：碰撞 ⇔ 三角形对相交（含相触）或最小距离 < gap（严格）。
//! `gap = 0` 退化为接触/穿透判定。恰好等于 gap 不算碰撞（净空要求恰好满足）。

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
}
