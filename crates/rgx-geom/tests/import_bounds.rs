//! X1 回归：导入器几何边界/DoS 加固（合成夹具，纯离线）。
//!
//! 覆盖：
//! - OBJ 越界负索引必须显式报 `BadFace`，不得用 `saturating_sub` 静默连到顶点 0；
//! - Binary/ASCII STL 与 OBJ 的 NaN/±Inf 坐标必须拒绝（即使 `drop_degenerate = true`）；
//! - Binary STL 声明长度算术用 checked 运算，超大 `declared` 不 panic/不预分配大内存；
//! - 极端大有限坐标在焊接量化时不得饱和折叠成同一顶点。

use rgx_geom::{
    Bvh, ImportError, ImportOptions, Interference, PlacedMesh, Transform, import_obj, import_stl,
    interference,
};

fn binary_stl(tris: &[[[f64; 3]; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; 80];
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for tri in tris {
        out.extend_from_slice(&[0u8; 12]); // normal
        for v in tri {
            for x in v {
                out.extend_from_slice(&(*x as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

fn tetra() -> [[[f64; 3]; 3]; 4] {
    [
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    ]
}

fn ascii_stl_with_coordinate(coord: &str) -> String {
    format!(
        "solid bad\n\
         facet normal 0 0 1\n\
           outer loop\n\
             vertex {coord} 0 0\n\
             vertex 0 1 0\n\
             vertex 0 0 1\n\
           endloop\n\
         endfacet\n\
         endsolid bad\n"
    )
}

#[test]
fn obj_negative_indices_out_of_range_are_rejected_not_bound_to_zero() {
    let base = "\
v 0 0 0
v 1 0 0
v 0 1 0
";
    for bad_face in ["f -4 -2 -1", "f -999 -2 -1"] {
        let obj = format!("{base}{bad_face}\n");
        let err = import_obj(&obj, &ImportOptions::default())
            .expect_err("out-of-range negative OBJ index must be rejected");
        assert!(
            matches!(err, ImportError::BadFace { line: 4, .. }),
            "{bad_face}: expected BadFace at line 4, got {err:?}"
        );
    }
}

#[test]
fn obj_valid_negative_indices_resolve_to_exact_vertices() {
    let obj = "\
v 0 0 0
v 1 0 0
v 0 1 0
f -3 -2 -1
";
    let r = import_obj(obj, &ImportOptions::default()).expect("valid negative indices");
    assert_eq!(r.mesh.triangle_count(), 1);
    assert_eq!(
        r.mesh.triangle_vertices(0),
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
}

#[test]
fn non_finite_coordinates_are_rejected_for_all_formats() {
    let bad_values = [
        ("NaN", f64::NAN),
        ("+Inf", f64::INFINITY),
        ("-Inf", f64::NEG_INFINITY),
    ];
    let opts_cases = [
        ImportOptions::default(),
        ImportOptions {
            drop_degenerate: true,
            ..ImportOptions::default()
        },
    ];
    for opts in &opts_cases {
        for (label, value) in bad_values {
            // Binary STL
            let mut tris = tetra();
            tris[0][0][0] = value;
            let bytes = binary_stl(&tris);
            let err = import_stl(&bytes, opts)
                .expect_err(&format!("binary STL {label} must be rejected"));
            assert!(
                matches!(err, ImportError::NonFiniteCoordinate(_)),
                "binary STL {label}: unexpected {err:?}"
            );

            // ASCII STL
            let ascii = ascii_stl_with_coordinate(label);
            let err = import_stl(ascii.as_bytes(), opts)
                .expect_err(&format!("ASCII STL {label} must be rejected"));
            assert!(
                matches!(err, ImportError::NonFiniteCoordinate(_)),
                "ASCII STL {label}: unexpected {err:?}"
            );

            // OBJ
            let obj = format!("v {label} 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
            let err = import_obj(&obj, opts).expect_err(&format!("OBJ {label} must be rejected"));
            assert!(
                matches!(err, ImportError::NonFiniteCoordinate(_)),
                "OBJ {label}: unexpected {err:?}"
            );
        }
    }
}

#[test]
fn binary_stl_huge_declared_count_errors_without_panic_or_allocation() {
    let mut bytes = vec![0u8; 84];
    bytes[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    let err = import_stl(&bytes, &ImportOptions::default())
        .expect_err("truncated header with huge triangle count must fail");
    assert!(
        matches!(
            err,
            ImportError::BinaryStlSizeMismatch {
                declared: u32::MAX,
                bytes: 84
            }
        ),
        "unexpected error: {err:?}"
    );

    // 84 字节头之后只有 0 个完整三角形，但声明 1 个：必须长度不符而非吞错。
    let mut one_short = vec![0u8; 84];
    one_short[80..84].copy_from_slice(&1u32.to_le_bytes());
    let err = import_stl(&one_short, &ImportOptions::default()).expect_err("short binary STL");
    assert!(matches!(
        err,
        ImportError::BinaryStlSizeMismatch {
            declared: 1,
            bytes: 84
        }
    ));

    // 正控：合法二进制 STL 仍能导入。
    let good = binary_stl(&tetra());
    let r = import_stl(&good, &ImportOptions::default()).expect("valid binary STL");
    assert_eq!(r.mesh.triangle_count(), 4);
}

#[test]
fn non_finite_imports_never_reach_bvh_or_interference() {
    // 负控：三条入口的非有限输入都在导入边界被拒，根本产不出可建 BVH 的网格。
    let mut tris = tetra();
    tris[0][1][2] = f64::NAN;
    assert!(import_stl(&binary_stl(&tris), &ImportOptions::default()).is_err());
    assert!(
        import_stl(
            ascii_stl_with_coordinate("inf").as_bytes(),
            &ImportOptions::default()
        )
        .is_err()
    );
    assert!(
        import_obj(
            "v 0 0 0\nv 1 0 0\nv 0 1 NaN\nf 1 2 3\n",
            &ImportOptions::default()
        )
        .is_err()
    );

    // 正控：合法导入 → Bvh → interference 能正常报告表面干涉。
    let obj = "\
v 0 0 0
v 1 0 0
v 0 1 0
v 0 0 1
f 1 3 2
f 1 2 4
f 1 4 3
f 2 3 4
";
    let imported = import_obj(obj, &ImportOptions::default()).expect("valid obj");
    let bvh = Bvh::build(&imported.mesh);
    let pose_a = Transform::from_translation([0.0, 0.0, 0.0]).expect("finite transform");
    let pose_b = Transform::from_translation([0.1, 0.1, 0.1]).expect("finite transform");
    let a = PlacedMesh::new(&imported.mesh, &bvh, pose_a);
    let b = PlacedMesh::new(&imported.mesh, &bvh, pose_b);
    let hit = interference(&a, &b, 0.0).expect("interference");
    assert!(
        matches!(
            hit,
            Interference::Surface(_) | Interference::Containment { .. }
        ),
        "overlapping tetrahedra must interfere, got {hit:?}"
    );
}

#[test]
fn huge_collinear_coordinates_are_detected_as_degenerate() {
    // 1e200 共线点：原始叉积会算出 Inf - Inf = NaN，旧的 `c == 0.0` 判据漏判。
    let obj = "\
v 0 0 0
v 1e200 1e200 0
v 2e200 2e200 0
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
f 4 5 6
";
    let err = import_obj(obj, &ImportOptions::default())
        .expect_err("1e200 collinear triangle must be rejected when drop_degenerate=false");
    assert!(matches!(err, ImportError::Mesh(_)), "unexpected {err:?}");

    let opts = ImportOptions {
        drop_degenerate: true,
        ..ImportOptions::default()
    };
    let r = import_obj(obj, &opts)
        .expect("1e200 collinear triangle must be dropped when drop_degenerate=true");
    assert_eq!(r.dropped_degenerate, 1);
    assert_eq!(r.source_triangles, 2);
    assert_eq!(
        r.mesh.triangle_count(),
        1,
        "only the valid triangle survives"
    );
    assert_eq!(
        r.mesh.triangle_vertices(0),
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
}

#[test]
fn negative_zero_coordinates_are_accepted_as_finite() {
    let obj = "\
v -0 -0 -0
v 1 -0 -0
v -0 1 -0
f 1 2 3
";
    let r = import_obj(obj, &ImportOptions::default()).expect("-0 coordinates are finite");
    assert_eq!(r.mesh.triangle_count(), 1);
    assert_eq!(
        r.mesh.triangle_vertices(0),
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
}

#[test]
fn weld_quantization_handles_i64_min_boundary_without_saturating() {
    let obj = "\
v -9223372036854775808 0 0
v 0 1 0
v 0 0 1
v 1 0 0
f 1 2 3
f 1 4 2
";
    let opts = ImportOptions {
        weld_tolerance: Some(1.0),
        ..ImportOptions::default()
    };
    let r = import_obj(obj, &opts).expect("i64::MIN quantized boundary must not fail");
    assert_eq!(r.mesh.triangle_count(), 2);
    assert_eq!(
        r.mesh.vertices().len(),
        4,
        "shared i64::MIN vertex welds; other vertices stay distinct"
    );
    assert_eq!(
        r.mesh.vertices()[0],
        [-9_223_372_036_854_775_808.0, 0.0, 0.0]
    );
}

#[test]
fn polygon_face_with_out_of_range_fourth_vertex_is_rejected() {
    let obj = "\
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3 4
";
    let err = import_obj(obj, &ImportOptions::default())
        .expect_err("fourth polygon vertex out of range must fail");
    match err {
        ImportError::BadFace { line, reason } => {
            assert_eq!(line, 4);
            assert!(reason.contains('4'), "{reason}");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn binary_stl_with_solid_header_is_still_parsed_as_binary() {
    let mut bytes = binary_stl(&tetra());
    bytes[..6].copy_from_slice(b"solid ");
    let r = import_stl(&bytes, &ImportOptions::default())
        .expect("binary STL with 'solid' header must parse by exact length");
    assert_eq!(r.mesh.triangle_count(), 4);
    assert_eq!(r.source_triangles, 4);
    assert_eq!(r.mesh.vertices().len(), 12);
}

#[test]
fn huge_finite_coordinates_do_not_saturate_and_collapse_during_weld() {
    let obj = "\
v 1e300 0 0
v 2e300 0 0
v 1e300 1 0
f 1 2 3
";
    let opts = ImportOptions {
        weld_tolerance: Some(1e-6),
        ..ImportOptions::default()
    };
    let r = import_obj(obj, &opts)
        .expect("huge finite coordinates should import without weld collapse");
    assert_eq!(r.mesh.triangle_count(), 1);
    assert_eq!(
        r.mesh.vertices().len(),
        3,
        "distinct huge vertices must not weld together"
    );
    assert_eq!(
        r.mesh.triangle_vertices(0),
        [[1e300, 0.0, 0.0], [2e300, 0.0, 0.0], [1e300, 1.0, 0.0]]
    );
}
