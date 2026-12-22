//! T71 回归：`ImportOptions::weld_tolerance` 非法值必须显式报错（不得静默关闭焊接
//! 或把顶点全焊到 (0,0,0)），`import_path` 读失败必须报带路径与原因的 `Io` 错误
//! （不得伪装成 `Empty`）。纯离线、临时目录内夹具，测试后清理。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rgx_geom::gltf::import_gltf_bytes;
use rgx_geom::{ImportError, ImportOptions, import_obj, import_path, import_stl};

const OBJ_TRI: &str = "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";

/// 两个共享一条边的三角形：不焊接 6 顶点，焊接后 4 顶点。
const OBJ_SHARED_EDGE: &str = "\
v 0 0 0
v 1 0 0
v 0 1 0
v 0 0 1
f 1 2 3
f 1 2 4
";

/// 四面体，4 个三角形、12 个独立顶点；焊接后 4 个顶点。
const ASCII_STL_TETRA: &str = "solid tetra
  facet normal 0 0 1
    outer loop
      vertex 0 0 0
      vertex 1 0 0
      vertex 0 1 0
    endloop
  endfacet
  facet normal 0 -1 0
    outer loop
      vertex 0 0 0
      vertex 0 1 0
      vertex 0 0 1
    endloop
  endfacet
  facet normal 1 0 0
    outer loop
      vertex 0 0 0
      vertex 0 0 1
      vertex 1 0 0
    endloop
  endfacet
  facet normal 0 0 1
    outer loop
      vertex 1 0 0
      vertex 0 1 0
      vertex 0 0 1
    endloop
  endfacet
endsolid tetra
";

fn tetra_tris() -> [[[f64; 3]; 3]; 4] {
    [
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [[0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    ]
}

fn binary_stl(tris: &[[[f64; 3]; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; 80];
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for tri in tris {
        out.extend_from_slice(&[0u8; 12]);
        for v in tri {
            for x in v {
                out.extend_from_slice(&(*x as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

/// 最小合法 GLB：单个三角形（3 个 f32 顶点、POSITION accessor）。
fn minimal_glb_bytes() -> Vec<u8> {
    let points: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mut bin = Vec::new();
    for p in points {
        for c in p {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let byte_length = bin.len();
    let json = format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"mesh": 0}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
            "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": {byte_length}}}],
            "buffers": [{{"byteLength": {byte_length}}}]
        }}"#
    );
    let mut json_bytes = json.as_bytes().to_vec();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    out
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rgx-geom-import-options-{}-{}-{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn assert_invalid_option(err: ImportError, case: &str, expected_token: &str) {
    let display = err.to_string();
    match err {
        ImportError::InvalidOption(msg) => {
            assert!(
                msg.contains("weld_tolerance"),
                "{case}: error message must name weld_tolerance: {msg}"
            );
            assert!(
                msg.contains(expected_token),
                "{case}: error message must include bad value '{expected_token}': {msg}"
            );
            assert!(
                display.contains("invalid import option"),
                "{case}: Display must be readable: {display}"
            );
        }
        other => panic!("{case}: expected InvalidOption, got {other:?}"),
    }
}

#[test]
fn valid_options_key_and_weld_behaviour_unchanged() {
    let defaults = ImportOptions::default();

    // 默认 / None / 有限正 tolerance / drop_degenerate 开关都合法。
    for opts in [
        ImportOptions::default(),
        ImportOptions {
            weld_tolerance: None,
            drop_degenerate: false,
        },
        ImportOptions {
            weld_tolerance: None,
            drop_degenerate: true,
        },
        ImportOptions {
            weld_tolerance: Some(1e-6),
            drop_degenerate: false,
        },
        ImportOptions {
            weld_tolerance: Some(1.0),
            drop_degenerate: false,
        },
        ImportOptions {
            weld_tolerance: Some(f64::MIN_POSITIVE),
            drop_degenerate: false,
        },
        ImportOptions {
            weld_tolerance: Some(1e-300),
            drop_degenerate: false,
        },
    ] {
        let r = import_obj(OBJ_TRI, &opts).expect("valid OBJ options must succeed");
        assert_eq!(r.mesh.triangle_count(), 1);
        assert_eq!(r.source_triangles, 1);
        assert_eq!(r.dropped_degenerate, 0);
        assert_eq!(r.mesh.vertices().len(), 3);
        assert_eq!(
            r.mesh.triangle_vertices(0),
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
    }

    // 共享边：默认不焊 6 顶点，Some(1e-6)/Some(1.0) 焊成 4 顶点。
    let r = import_obj(OBJ_SHARED_EDGE, &defaults).expect("no weld");
    assert_eq!(r.mesh.triangle_count(), 2);
    assert_eq!(r.mesh.vertices().len(), 6);
    for tol in [1e-6, 1.0] {
        let opts = ImportOptions {
            weld_tolerance: Some(tol),
            ..ImportOptions::default()
        };
        let r = import_obj(OBJ_SHARED_EDGE, &opts).expect("weld");
        assert_eq!(r.mesh.triangle_count(), 2);
        assert_eq!(r.mesh.vertices().len(), 4, "tol={tol}");
    }

    // ASCII / binary STL：默认 12 顶点，Some(1e-6) 合并到 4 个顶点。
    let binary = binary_stl(&tetra_tris());
    for (label, bytes) in [
        ("ascii", ASCII_STL_TETRA.as_bytes().to_vec()),
        ("binary", binary),
    ] {
        let r = import_stl(&bytes, &defaults).expect("default stl");
        assert_eq!(r.mesh.triangle_count(), 4, "{label}");
        assert_eq!(r.mesh.vertices().len(), 12, "{label} default no weld");

        let opts = ImportOptions {
            weld_tolerance: Some(1e-6),
            ..ImportOptions::default()
        };
        let r = import_stl(&bytes, &opts).expect("welded stl");
        assert_eq!(r.mesh.triangle_count(), 4, "{label}");
        assert_eq!(r.mesh.vertices().len(), 4, "{label} welded vertices");
        assert_eq!(r.source_triangles, 4, "{label}");
        assert_eq!(r.dropped_degenerate, 0, "{label}");
    }
}

#[test]
fn bad_weld_tolerance_is_rejected_at_every_entry() {
    let dir = TempDir::new("bad-tol");
    let obj_path = dir.path("valid.obj");
    std::fs::write(&obj_path, OBJ_TRI).expect("write valid obj");
    let binary = binary_stl(&tetra_tris());

    let cases: [(&str, f64, &str); 7] = [
        ("NaN", f64::NAN, "NaN"),
        ("+Inf", f64::INFINITY, "inf"),
        ("-Inf", f64::NEG_INFINITY, "-inf"),
        ("0.0", 0.0, "0.0"),
        ("-0.0", -0.0, "-0.0"),
        ("-1.0", -1.0, "-1.0"),
        ("-1e-9", -1e-9, "-1e-9"),
    ];

    for (label, value, token) in cases {
        let opts = ImportOptions {
            weld_tolerance: Some(value),
            ..ImportOptions::default()
        };

        let err = import_obj(OBJ_TRI, &opts)
            .expect_err(&format!("import_obj must reject weld_tolerance={label}"));
        assert_invalid_option(err, &format!("import_obj {label}"), token);

        let err = import_stl(ASCII_STL_TETRA.as_bytes(), &opts).expect_err(&format!(
            "import_stl(ascii) must reject weld_tolerance={label}"
        ));
        assert_invalid_option(err, &format!("import_stl ascii {label}"), token);

        let err = import_stl(&binary, &opts).expect_err(&format!(
            "import_stl(binary) must reject weld_tolerance={label}"
        ));
        assert_invalid_option(err, &format!("import_stl binary {label}"), token);

        let err = import_path(&obj_path, &opts)
            .expect_err(&format!("import_path must reject weld_tolerance={label}"));
        assert_invalid_option(err, &format!("import_path {label}"), token);
    }
}

#[test]
fn import_path_io_failures_are_io_not_empty() {
    let dir = TempDir::new("io");
    let missing = dir.path("does-not-exist.obj");
    let err = import_path(&missing, &ImportOptions::default()).expect_err("missing file");
    let display = err.to_string();
    match err {
        ImportError::Io(msg) => {
            let path_text = missing.display().to_string();
            assert!(
                msg.contains(&path_text),
                "Io message must include path '{path_text}': {msg}"
            );
            assert!(
                msg.len() > path_text.len(),
                "Io message must include the OS reason: {msg}"
            );
        }
        other => panic!("missing file must be Io, not {other:?}"),
    }
    assert!(
        display.contains("cannot read mesh file"),
        "Display must be readable: {display}"
    );

    let as_dir = dir.path("dir.stl");
    std::fs::create_dir(&as_dir).expect("make dir");
    let err = import_path(&as_dir, &ImportOptions::default()).expect_err("directory path");
    match err {
        ImportError::Io(msg) => assert!(
            msg.contains(&as_dir.display().to_string()),
            "directory Io message must include path: {msg}"
        ),
        other => panic!("directory path must be Io, not {other:?}"),
    }

    // 选项校验在读取之前：坏 options + 缺失路径报 InvalidOption。
    let bad = ImportOptions {
        weld_tolerance: Some(f64::NAN),
        ..ImportOptions::default()
    };
    let err = import_path(&missing, &bad).expect_err("bad options + missing");
    assert_invalid_option(err, "bad options + missing path", "NaN");
}

#[test]
fn bad_weld_tolerance_is_rejected_for_glb_and_gltf_bytes() {
    let dir = TempDir::new("glb-bad-tol");
    let glb_path = dir.path("valid.glb");
    let bytes = minimal_glb_bytes();
    std::fs::write(&glb_path, &bytes).expect("write valid glb");

    // 正控：合法 GLB 默认 options 两入口都能导入并烘焙出 1 个三角形。
    let r = import_gltf_bytes(&bytes, None, &ImportOptions::default()).expect("valid glb bytes");
    assert_eq!(r.union.mesh.triangle_count(), 1);
    assert_eq!(r.union.mesh.vertices().len(), 3);
    let r = import_path(&glb_path, &ImportOptions::default()).expect("valid glb path");
    assert_eq!(r.mesh.triangle_count(), 1);
    assert_eq!(r.mesh.vertices().len(), 3);

    let cases: [(&str, f64, &str); 7] = [
        ("NaN", f64::NAN, "NaN"),
        ("+Inf", f64::INFINITY, "inf"),
        ("-Inf", f64::NEG_INFINITY, "-inf"),
        ("0.0", 0.0, "0.0"),
        ("-0.0", -0.0, "-0.0"),
        ("-1.0", -1.0, "-1.0"),
        ("-1e-9", -1e-9, "-1e-9"),
    ];
    for (label, value, token) in cases {
        let opts = ImportOptions {
            weld_tolerance: Some(value),
            ..ImportOptions::default()
        };

        let err = import_gltf_bytes(&bytes, None, &opts).expect_err(&format!(
            "import_gltf_bytes must reject weld_tolerance={label}"
        ));
        assert_invalid_option(err, &format!("import_gltf_bytes {label}"), token);

        let err = import_path(&glb_path, &opts).expect_err(&format!(
            "import_path(.glb) must reject weld_tolerance={label}"
        ));
        assert_invalid_option(err, &format!("import_path glb {label}"), token);
    }
}

#[test]
fn import_path_empty_unsupported_and_valid_controls() {
    let dir = TempDir::new("controls");

    let good = dir.path("ok.obj");
    std::fs::write(&good, OBJ_TRI).expect("write obj");
    let r = import_path(&good, &ImportOptions::default()).expect("valid obj path");
    assert_eq!(r.mesh.triangle_count(), 1);
    assert_eq!(r.mesh.vertices().len(), 3);

    for name in ["empty.obj", "empty.stl", "empty.glb"] {
        let p = dir.path(name);
        std::fs::write(&p, b"").expect("write empty");
        assert!(
            matches!(
                import_path(&p, &ImportOptions::default()),
                Err(ImportError::Empty)
            ),
            "{name}: 0-byte file must still be Empty"
        );
    }

    let unsupported = dir.path("mesh.ply");
    std::fs::write(&unsupported, b"whatever").expect("write ply");
    let err = import_path(&unsupported, &ImportOptions::default()).expect_err("unsupported ext");
    assert!(
        matches!(err, ImportError::UnsupportedFormat(ref ext) if ext == "ply"),
        "unsupported extension must stay UnsupportedFormat(ply): {err:?}"
    );

    // 确认路径辅助确实指向文件。
    assert!(Path::new(&good).is_file());
}
