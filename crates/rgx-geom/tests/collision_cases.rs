//! G2.1 构造用例（20 组表面用例 + 第 21 组显式整体包含用例）
//! —— 穷举模式 20/20 + 实时模式无漏报 + 包含判定口径。
//!
//! **SYNTHETIC 合成夹具**：全部几何由本文件字面量构造（毫米单位），
//! 不含任何产线/供应商/ROBOGUIDE 数据（数据政策：CLAUDE.md 红线；
//! 合成夹具声明随提交）。
//!
//! 间隙（gap）边界裁定（文档化 tie-break）：**碰撞 ⇔ 最小距离 < gap（严格）**。
//! 恰好等于 gap 视为满足净空、不算碰撞。1mm 边界三连用例（1/2/3）钉死该语义：
//! 0.999mm → 碰撞；恰好 1.0mm → 不碰撞；1.001mm → 不碰撞。
//!
//! 每个表面用例同时断言：
//! 1. 穷举模式结果符合预期（G2.1「20/20」）；
//! 2. 实时模式 ⊇ 穷举模式（G2.1「实时模式无漏报」），且结果集相等
//!    （同一窄相函数 + 保守宽相，理论应恒等；相等断言用于抓实现回归）。
//!
//! 第 21 组（`g21_containment_case_21`）是 **显式整体包含** 语义：嵌套盒 →
//! `interference=Containment`、错位盒 → `Surface`、远离 → `None`；并钉住旧
//! `colliding_pairs_*` 的**表面口径不变**（嵌套盒仍返回 0 对，不误把包含当表面相交）。
//! 1mm 边界仍由用例 1/2/3 按既有裁定钉死：0.999 撞 / 1.000 不撞 / 1.001 不撞。

use rgx_geom::{
    Bvh, Interference, PlacedMesh, Transform, TriMesh, colliding_pairs_exhaustive,
    colliding_pairs_realtime, interference, tri_tri,
};

// ---- 夹具构造助手（合成） ----

fn tri_mesh(tris: &[[[f64; 3]; 3]]) -> TriMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for t in tris {
        let base = vertices.len() as u32;
        for v in t {
            vertices.push(*v);
        }
        indices.push([base, base + 1, base + 2]);
    }
    TriMesh::new(vertices, indices).expect("synthetic fixture must be non-degenerate")
}

/// 单位立方体网格（12 三角形，合成）。
fn unit_box_mesh() -> TriMesh {
    #[rustfmt::skip]
    let v = vec![
        [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], // z=0
        [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0], // z=1
    ];
    #[rustfmt::skip]
    let t = vec![
        [0, 2, 1], [0, 3, 2], // 底
        [4, 5, 6], [4, 6, 7], // 顶
        [0, 1, 5], [0, 5, 4], // y=0
        [2, 3, 7], [2, 7, 6], // y=1
        [1, 2, 6], [1, 6, 5], // x=1
        [0, 4, 7], [0, 7, 3], // x=0
    ];
    TriMesh::new(v, t).expect("synthetic box must be non-degenerate")
}

/// 任意轴对齐盒子网格（12 三角形，合成；用于 21 组整体包含用例）。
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

fn translate(t: [f64; 3]) -> Transform {
    Transform::from_translation(t).expect("finite translation")
}

/// 一对放置体的判定：跑穷举+实时双路径，断言无漏报与恒等，返回碰撞对集合。
fn check_pair(a: &PlacedMesh<'_>, b: &PlacedMesh<'_>, gap: f64) -> Vec<(u32, u32)> {
    let exhaustive = colliding_pairs_exhaustive(a, b, gap).expect("gap valid");
    let realtime = colliding_pairs_realtime(a, b, gap).expect("gap valid");
    // 无漏报（G2.1 硬判据）：realtime ⊇ exhaustive
    for p in &exhaustive {
        assert!(
            realtime.contains(p),
            "gap={gap}: 实时模式漏报碰撞对 {p:?}（穷举={exhaustive:?} 实时={realtime:?}）"
        );
    }
    // 同一窄相 + 保守宽相 → 结果应恒等（回归抓手）
    assert_eq!(realtime, exhaustive, "gap={gap}: 实时与穷举结果集应相等");
    exhaustive
}

/// 单三角形对用例的快捷入口。
fn single_pair_case(
    tri_a: &[[[f64; 3]; 3]],
    tri_b: &[[[f64; 3]; 3]],
    pose_a: Transform,
    pose_b: Transform,
    gap: f64,
) -> Vec<(u32, u32)> {
    let ma = tri_mesh(tri_a);
    let mb = tri_mesh(tri_b);
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, pose_a);
    let b = PlacedMesh::new(&mb, &bb, pose_b);
    check_pair(&a, &b, gap)
}

// ---- 滑扫（moving-pair sweeps） ----

/// 平移滑扫：立方体 B 沿 x 从 -3mm 到 +3mm 扫过固定立方体 A。
/// 每一步断言实时 ⊇ 穷举（gap = 0 / 0.1 / 1.0）。
fn sweep_translation() {
    let ma = unit_box_mesh();
    let mb = unit_box_mesh();
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, Transform::identity());
    let mut contact_steps = 0usize;
    for i in 0..=60 {
        let x = i as f64 * 0.1 - 3.0;
        let b = PlacedMesh::new(&mb, &bb, translate([x, 0.5, 0.5]));
        for gap in [0.0, 0.1, 1.0] {
            let r = check_pair(&a, &b, gap);
            if gap == 0.0 && !r.is_empty() {
                contact_steps += 1;
            }
        }
    }
    // 扫描中段必须真的发生接触（否则滑扫没测到东西）
    assert!(contact_steps > 0, "translation sweep 未覆盖接触步");
}

/// 平移+旋转滑扫：立方体 B 沿对角平移并绕 y 轴连续旋转扫过 A。
fn sweep_translation_rotation() {
    let ma = unit_box_mesh();
    let mb = unit_box_mesh();
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, Transform::identity());
    let mut contact_steps = 0usize;
    for i in 0..=40 {
        let s = i as f64;
        let rot = Transform::from_axis_angle([0.0, 1.0, 0.0], s * 0.05).expect("axis ok");
        let trans = translate([s * 0.08 - 1.5, s * 0.03 - 0.5, s * 0.05 - 0.3]);
        let pose = trans.compose(&rot);
        let b = PlacedMesh::new(&mb, &bb, pose);
        for gap in [0.0, 0.15] {
            let r = check_pair(&a, &b, gap);
            if gap == 0.0 && !r.is_empty() {
                contact_steps += 1;
            }
        }
    }
    assert!(contact_steps > 0, "rotation sweep 未覆盖接触步");
}

// ---- 20 组表面构造用例 + 第 21 组整体包含用例 ----

type CaseFn = fn();

fn cases() -> Vec<(&'static str, CaseFn)> {
    vec![
        ("01_gap_just_under_1mm", case_01),
        ("02_gap_exact_1mm_tiebreak", case_02),
        ("03_gap_just_over_1mm", case_03),
        ("04_deep_interpenetration", case_04),
        ("05_grazing_edge_edge_touch", case_05),
        ("06_vertex_face_interior_touch", case_06),
        ("07_coplanar_partial_overlap", case_07),
        ("08_coplanar_disjoint", case_08),
        ("09_disjoint_near_miss_0p5mm", case_09),
        ("10_large_scale_separation_1000mm", case_10),
        ("11_shared_edge_hinge", case_11),
        ("12_identical_triangles", case_12),
        ("13_vertex_vertex_touch", case_13),
        ("14_vertex_on_edge_t_touch", case_14),
        ("15_coplanar_shared_edge", case_15),
        ("16_skew_near_miss_0p2mm", case_16),
        ("17_transformed_placement", case_17),
        ("18_box_mesh_overlap", case_18),
        ("19_sweep_translation", case_19),
        ("20_sweep_translation_rotation", case_20),
    ]
}

/// 基准平三角形（z=0，毫米）。
fn flat() -> [[[f64; 3]; 3]; 1] {
    [[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]]
}

/// 用例 1：平行错开 0.999mm（1mm 间隙内）→ gap=1.0 判碰撞；接触模式不碰。
fn case_01() {
    let b = [[[0.0, 0.0, 0.999], [10.0, 0.0, 0.999], [0.0, 10.0, 0.999]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        1.0,
    );
    assert_eq!(r, vec![(0, 0)], "gap=1.0 应判碰撞");
    let r0 = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert!(r0.is_empty(), "接触模式不应判碰撞");
}

/// 用例 2：恰好 1.0mm（tie-break 边界）→ gap=1.0 **不**判碰撞
/// （语义：碰撞 ⇔ 距离 < gap 严格；恰好等于 gap = 净空要求恰好满足）。
fn case_02() {
    let b = [[[0.0, 0.0, 1.0], [10.0, 0.0, 1.0], [0.0, 10.0, 1.0]]];
    let a = tri_mesh(&flat());
    let bm = tri_mesh(&b);
    let d = tri_tri::triangle_distance(&a.triangle_vertices(0), &bm.triangle_vertices(0));
    assert_eq!(d, 1.0, "边界用例距离必须精确等于 1.0");
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        1.0,
    );
    assert!(r.is_empty(), "恰好 1.0mm 不应判碰撞（严格 <）");
}

/// 用例 3：平行错开 1.001mm（间隙外）→ gap=1.0 不判碰撞。
fn case_03() {
    let b = [[[0.0, 0.0, 1.001], [10.0, 0.0, 1.001], [0.0, 10.0, 1.001]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        1.0,
    );
    assert!(r.is_empty(), "1.001mm 不应判碰撞");
}

/// 用例 4：深度穿插（竖直三角形穿透水平三角形内部）→ 碰撞。
fn case_04() {
    let b = [[[2.0, 2.0, -5.0], [2.0, 2.0, 5.0], [6.0, 2.0, 0.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)]);
}

/// 用例 5：掠过式边-边点接触（两三角形恰在一个边内点相触）→ 碰撞。
fn case_05() {
    let a = [[[0.0, 1.0, 0.0], [4.0, 1.0, 0.0], [2.0, -1.0, 0.0]]];
    let b = [[[3.0, 0.0, -1.0], [3.0, 0.0, 1.0], [5.0, 0.0, -2.0]]];
    let r = single_pair_case(&a, &b, Transform::identity(), Transform::identity(), 0.0);
    assert_eq!(r, vec![(0, 0)], "边-边点接触应判碰撞");
}

/// 用例 6：顶点-面接触（B 顶点落在 A 面内部）→ 碰撞。
fn case_06() {
    let b = [[[2.0, 2.0, 0.0], [2.0, 2.0, 5.0], [5.0, 2.0, 2.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)], "顶点-面接触应判碰撞");
}

/// 用例 7：共面部分重叠 → 碰撞。
fn case_07() {
    let b = [[[2.0, 2.0, 0.0], [12.0, 2.0, 0.0], [2.0, 12.0, 0.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)]);
}

/// 用例 8：共面不相交 → 不碰撞。
fn case_08() {
    let b = [[[20.0, 20.0, 0.0], [30.0, 20.0, 0.0], [20.0, 30.0, 0.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert!(r.is_empty());
}

/// 用例 9：近距离错开 0.5mm（near-miss）→ 接触模式不碰、gap=1.0 碰撞。
fn case_09() {
    let b = [[[0.0, 0.0, 0.5], [10.0, 0.0, 0.5], [0.0, 10.0, 0.5]]];
    let r0 = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert!(r0.is_empty(), "接触模式不应碰撞");
    let r1 = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        1.0,
    );
    assert_eq!(r1, vec![(0, 0)], "0.5mm < 1mm 间隙应碰撞");
}

/// 用例 10：大尺度分离（1000mm）→ 不碰撞。
fn case_10() {
    let b = [[[1000.0, 0.0, 0.0], [1010.0, 0.0, 0.0], [1000.0, 10.0, 0.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        1.0,
    );
    assert!(r.is_empty());
}

/// 用例 11：共享边铰接（非共面）→ 碰撞。
fn case_11() {
    let b = [[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 0.0, 10.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)]);
}

/// 用例 12：两三角形完全重合 → 碰撞。
fn case_12() {
    let r = single_pair_case(
        &flat(),
        &flat(),
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)]);
}

/// 用例 13：顶点-顶点点接触 → 碰撞。
fn case_13() {
    let b = [[[0.0, 0.0, 0.0], [-10.0, 0.0, 5.0], [0.0, 0.0, -5.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)], "顶点-顶点接触应判碰撞");
}

/// 用例 14：顶点-边 T 型接触（B 顶点落在 A 边内部）→ 碰撞。
fn case_14() {
    let b = [[[5.0, 0.0, 0.0], [5.0, 3.0, 4.0], [5.0, -3.0, 4.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)], "顶点-边接触应判碰撞");
}

/// 用例 15：共面共享斜边 → 碰撞。
fn case_15() {
    let b = [[[10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [10.0, 10.0, 0.0]]];
    let r = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.0,
    );
    assert_eq!(r, vec![(0, 0)], "共面共享边应判碰撞");
}

/// 用例 16：异面近失（最近距离约 0.2mm）→ gap=0.1 不碰、gap=0.25 碰撞。
fn case_16() {
    let b = [[[2.0, -1.0, 0.2], [2.0, 1.0, 0.2], [2.0, 0.0, 1.0]]];
    let r_lo = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.1,
    );
    assert!(r_lo.is_empty(), "0.2mm > 0.1mm 不应碰撞");
    let r_hi = single_pair_case(
        &flat(),
        &b,
        Transform::identity(),
        Transform::identity(),
        0.25,
    );
    assert_eq!(r_hi, vec![(0, 0)], "0.2mm < 0.25mm 应碰撞");
}

/// 用例 17：刚体位姿（旋转+平移）后的穿插 → 碰撞；远离位姿 → 不碰撞。
fn case_17() {
    // B 网格 = 基准三角形，位姿 = 绕 y 轴 90° + 平移 (5,2,0) → 穿插 A
    let rot = Transform::from_axis_angle([0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2).unwrap();
    let pose = translate([5.0, 2.0, 0.0]).compose(&rot);
    let r = single_pair_case(&flat(), &flat(), Transform::identity(), pose, 0.0);
    assert_eq!(r, vec![(0, 0)], "旋转位姿穿插应碰撞");
    // 远离位姿
    let far = translate([500.0, 2.0, 0.0]).compose(&rot);
    let r = single_pair_case(&flat(), &flat(), Transform::identity(), far, 0.0);
    assert!(r.is_empty(), "远离位姿不应碰撞");
}

/// 用例 18：两立方体网格（各 12 三角形）体穿插 → 碰撞且有碰撞对。
fn case_18() {
    let ma = unit_box_mesh();
    let mb = unit_box_mesh();
    let ba = Bvh::build(&ma);
    let bb = Bvh::build(&mb);
    let a = PlacedMesh::new(&ma, &ba, Transform::identity());
    let b = PlacedMesh::new(&mb, &bb, translate([0.5, 0.5, 0.5]));
    let r = check_pair(&a, &b, 0.0);
    assert!(!r.is_empty(), "体穿插必须产生碰撞对");
}

/// 用例 19：平移滑扫（moving-pair）——每步实时 ⊇ 穷举。
fn case_19() {
    sweep_translation();
}

/// 用例 20：平移+旋转滑扫（moving-pair）——每步实时 ⊇ 穷举。
fn case_20() {
    sweep_translation_rotation();
}

/// 用例 21：显式整体包含语义（嵌套盒 / 错位盒 / 远离盒）。
///
/// - 嵌套盒：小盒完整落在大盒内部 ⇒ `interference` 必须返回 `Containment`；
/// - **负控（表面语义不变）**：旧 `colliding_pairs_exhaustive/realtime` 只看表面，
///   对嵌套盒必须仍返回 0 对（不能把包含误报成表面碰撞，也不能被删掉语义）；
/// - 错位盒（穿过大盒表面）⇒ `Surface(非空)`；
/// - 远离盒 ⇒ `None` 且旧表面 API 为空。
fn case_21_containment() {
    let big = unit_box_mesh();
    let small = box_mesh_bounds([0.25, 0.25, 0.25], [0.75, 0.75, 0.75]);
    let big_bvh = Bvh::build(&big);
    let small_bvh = Bvh::build(&small);
    let big_placed = PlacedMesh::new(&big, &big_bvh, Transform::identity());
    let nested = PlacedMesh::new(&small, &small_bvh, Transform::identity());

    // 嵌套盒 → 整体包含（表面完全不相交）
    assert!(
        matches!(
            interference(&nested, &big_placed, 0.0).expect("interference gap valid"),
            Interference::Containment { .. }
        ),
        "嵌套盒必须判 Containment"
    );
    // 负控：旧 colliding_pairs_* 表面口径在嵌套盒仍返回 0 对
    assert!(
        colliding_pairs_exhaustive(&nested, &big_placed, 0.0)
            .expect("gap valid")
            .is_empty(),
        "旧穷举表面口径在嵌套盒仍应为 0 对"
    );
    assert!(
        colliding_pairs_realtime(&nested, &big_placed, 0.0)
            .expect("gap valid")
            .is_empty(),
        "旧实时表面口径在嵌套盒仍应为 0 对"
    );

    // 错位盒（小盒移出边界，穿大盒表面）→ 表面干涉
    let offset = PlacedMesh::new(&small, &small_bvh, translate([0.5, 0.0, 0.0]));
    match interference(&offset, &big_placed, 0.0).expect("interference gap valid") {
        Interference::Surface(pairs) => {
            assert!(!pairs.is_empty(), "错位盒必须返回非空碰撞对");
        }
        other => panic!("错位盒应判 Surface，实得 {other:?}"),
    }
    assert!(
        !colliding_pairs_realtime(&offset, &big_placed, 0.0)
            .expect("gap valid")
            .is_empty(),
        "错位盒表面相交，旧实时表面口径也应非空"
    );

    // 远离盒 → 无干涉
    let far = PlacedMesh::new(&small, &small_bvh, translate([5.0, 0.0, 0.0]));
    assert_eq!(
        interference(&far, &big_placed, 0.0).expect("interference gap valid"),
        Interference::None,
        "远离盒必须判 None"
    );
    assert!(
        colliding_pairs_realtime(&far, &big_placed, 0.0)
            .expect("gap valid")
            .is_empty(),
        "远离盒旧实时表面口径应为空"
    );
}

// ---- 汇总门禁 ----

/// G2.1：20 组表面构造用例穷举模式 20/20，且每组内实时模式无漏报。
#[test]
fn g21_constructed_cases_20_of_20() {
    let cases = cases();
    assert_eq!(cases.len(), 20, "构造用例必须恰好 20 组");
    let mut passed = 0usize;
    for (name, f) in &cases {
        f();
        passed += 1;
        let _ = name;
    }
    assert_eq!(passed, 20, "穷举模式 20/20");
}

/// G2.1：实时模式无漏报（平移滑扫，全步 × 多档 gap）。
#[test]
fn realtime_sweep_translation_no_false_negatives() {
    sweep_translation();
}

/// G2.1：实时模式无漏报（平移+旋转滑扫，全步 × 多档 gap）。
#[test]
fn realtime_sweep_rotation_no_false_negatives() {
    sweep_translation_rotation();
}

/// G2.1：第 21 组显式整体包含用例（嵌套→Containment / 错位→Surface / 远离→None；
/// 旧 colliding_pairs_* 表面口径在嵌套盒仍 0 对）。
#[test]
fn g21_containment_case_21() {
    case_21_containment();
}
