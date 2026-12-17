//! G2.1 1mm 间隙边界 + 实时模式无漏报补充回归（合成夹具）。
//!
//! **SYNTHETIC 合成夹具**：几何由本文件字面量构造（毫米），无产线/供应商数据。
//! 20 组构造用例与双滑扫已在 `collision_cases.rs`；本文件补多三角形网格（立方体）
//! 在 1mm 边界三态与绕边界滑扫的穷举/实时双路径回归：
//!   - gap=1.0 严格语义：间隙 0.999 → 碰撞；恰好 1.000 → 不碰撞；1.001 → 不碰撞；
//!   - 每一步实时 ⊇ 穷举且结果集相等（无漏报）。

use rgx_geom::{
    Bvh, PlacedMesh, Transform, TriMesh, colliding_pairs_exhaustive, colliding_pairs_realtime,
};

/// 单位立方体网格（12 三角形，合成毫米夹具）。
fn unit_box_mesh() -> TriMesh {
    #[rustfmt::skip]
    let v = vec![
        [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0],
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
    TriMesh::new(v, t).expect("synthetic box must be non-degenerate")
}

fn check_pair_both(a: &PlacedMesh<'_>, b: &PlacedMesh<'_>, gap: f64) -> Vec<(u32, u32)> {
    let exhaustive = colliding_pairs_exhaustive(a, b, gap).expect("gap valid");
    let realtime = colliding_pairs_realtime(a, b, gap).expect("gap valid");
    for pair in &exhaustive {
        assert!(
            realtime.contains(pair),
            "gap={gap}: 实时模式漏报碰撞对 {pair:?}（穷举={exhaustive:?} 实时={realtime:?}）"
        );
    }
    assert_eq!(realtime, exhaustive, "gap={gap}: 实时与穷举结果集应相等");
    exhaustive
}

#[test]
fn gap_1mm_boundary_three_states_on_mesh_pairs() {
    let ma = unit_box_mesh();
    let mb = unit_box_mesh();
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, Transform::identity());

    // B 放在 z 方向：平移 1+d ⇒ 两立方体最近面间距恰好 d（毫米）。
    for (d, expect_collision) in [(0.999, true), (1.0, false), (1.001, false)] {
        let pose = Transform::from_translation([0.0, 0.0, 1.0 + d]).expect("finite translation");
        let b = PlacedMesh::new(&mb, &bb, pose);
        let pairs = check_pair_both(&a, &b, 1.0);
        assert_eq!(
            !pairs.is_empty(),
            expect_collision,
            "1mm 边界 d={d}mm（严格距离<gap）应判 collision={expect_collision}，得到 {pairs:?}"
        );
        // 接触模式 gap=0 下，0.999mm 仍应为净空（只有 d<=0 才接触）。
        let contact = check_pair_both(&a, &b, 0.0);
        assert!(contact.is_empty(), "d={d}mm > 0 不应在 gap=0 判碰撞");
    }
}

#[test]
fn realtime_mesh_sweep_across_1mm_boundary_has_no_false_negatives() {
    let ma = unit_box_mesh();
    let mb = unit_box_mesh();
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, Transform::identity());

    let mut collisions = 0usize;
    let mut clearances = 0usize;
    for i in 0..=40 {
        // 面间距从 0.90mm 到 1.10mm 扫过 1mm 边界（步进 0.005mm；1.0 处精确命中）。
        let d = 0.90 + f64::from(i) * 0.005;
        let pose = Transform::from_translation([0.0, 0.0, 1.0 + d]).expect("finite translation");
        let b = PlacedMesh::new(&mb, &bb, pose);
        let pairs = check_pair_both(&a, &b, 1.0);
        if pairs.is_empty() {
            clearances += 1;
        } else {
            collisions += 1;
        }
    }
    assert!(collisions > 0, "滑扫必须覆盖 1mm 内的碰撞侧");
    assert!(clearances > 0, "滑扫必须覆盖 1mm 外的净空侧");
}
