//! `convert_stl_dir` rig JSON 写盘边界回归（合成夹具，纯离线）。
//!
//! 覆盖：
//! - 成功路径：同目录临时文件 + rename 原子替换，输出字节与 `make_rig_json` 一致，
//!   已有目标（sentinel）被完整替换，目录无临时残留；
//! - 输入校验失败绝不触碰旧目标，也不产生新目标/临时文件；
//! - 写盘/替换失败（目标为目录、父目录不存在）返回 `StlRigError::Io{path}`，
//!   旧目标与目录条目保持不变，无临时文件残留。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rgx_geom::stl_rig::{
    RigLink, RigLinkReport, StlRigError, convert_stl_dir, import_scaled_stl, load_rig_json,
    load_rig_json_path, make_rig_json,
};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!("rgx-stl-rig-{label}-{pid}-{nanos}-{seq}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn ascii_stl(triangles: &[[[f64; 3]; 3]]) -> String {
    let mut out = String::from("solid part\n");
    for tri in triangles {
        out.push_str("facet normal 0 0 1\n  outer loop\n");
        for vertex in tri {
            out.push_str(&format!(
                "    vertex {} {} {}\n",
                vertex[0], vertex[1], vertex[2]
            ));
        }
        out.push_str("  endloop\nendfacet\n");
    }
    out.push_str("endsolid part\n");
    out
}

fn write_mesh(dir: &Path, name: &str, triangles: &[[[f64; 3]; 3]]) {
    fs::write(dir.join(format!("{name}.stl")), ascii_stl(triangles)).expect("write STL");
}

const A_TRIS: [[[f64; 3]; 3]; 1] = [[[0.0, 0.0, 0.0], [-1.5, 0.0, 0.0], [0.0, 2.25, 0.0]]];
const B_TRIS: [[[f64; 3]; 3]; 1] = [[[-2.345, 1.0, -0.5], [3.0, -1.0, 2.0], [0.5, 0.25, 1.25]]];

fn setup_meshes(label: &str) -> TempDir {
    let dir = TempDir::new(label);
    write_mesh(dir.path(), "a", &A_TRIS);
    write_mesh(dir.path(), "b", &B_TRIS);
    dir
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn assert_no_temp_entries(dir: &Path) {
    for name in entry_names(dir) {
        assert!(
            !name.contains(".tmp") && !name.starts_with(".rig.json"),
            "unexpected temporary residue {name:?} in {}",
            dir.display()
        );
    }
}

#[test]
fn success_writes_exact_bytes_atomically_and_replaces_existing() {
    let meshes = setup_meshes("success");
    let out = meshes.path().join("rig.json");
    let sentinel = b"OLD SENTINEL BYTES THAT MUST BE REPLACED";
    fs::write(&out, sentinel).expect("seed old target");

    let mapping = [("a", 1usize), ("b", 2usize)];
    let comment = "test \"comment\" \\ path\n中文";
    let reports =
        convert_stl_dir(meshes.path(), &out, 1.0, &mapping, 2, comment).expect("convert succeeds");

    let expected_links = vec![
        RigLink {
            link_index: 1,
            triangles: import_scaled_stl(&meshes.path().join("a.stl"), 1.0).expect("import a"),
        },
        RigLink {
            link_index: 2,
            triangles: import_scaled_stl(&meshes.path().join("b.stl"), 1.0).expect("import b"),
        },
    ];
    let expected_text = make_rig_json(comment, &expected_links, 2).expect("make rig json");

    let actual = fs::read(&out).expect("read output");
    assert_eq!(actual, expected_text.as_bytes());
    assert_ne!(actual, sentinel);
    assert!(
        !actual.ends_with(b"\n"),
        "rig JSON must stay compact (no trailing newline)"
    );
    assert_eq!(
        std::str::from_utf8(&actual).expect("utf8"),
        expected_text,
        "byte-for-byte match with make_rig_json"
    );

    assert_eq!(
        reports,
        vec![
            RigLinkReport {
                name: "a".into(),
                link_index: 1,
                triangles: 1,
                min: [-1.5, 0.0, 0.0],
                max: [0.0, 2.25, 0.0],
            },
            RigLinkReport {
                name: "b".into(),
                link_index: 2,
                triangles: 1,
                min: [-2.345, -1.0, -0.5],
                max: [3.0, 1.0, 2.0],
            },
        ]
    );

    let loaded = load_rig_json_path(&out).expect("load rig json");
    let expected_loaded = load_rig_json(&expected_text).expect("load expected json");
    assert_eq!(loaded, expected_loaded);
    assert_eq!(
        entry_names(meshes.path()),
        vec!["a.stl", "b.stl", "rig.json"]
    );
    assert_no_temp_entries(meshes.path());
}

#[test]
fn success_creates_new_target_without_leaving_temp_files() {
    let meshes = setup_meshes("create-new");
    let out = meshes.path().join("nested_rig.json");
    assert!(!out.exists());

    convert_stl_dir(meshes.path(), &out, 1.0, &[("a", 0)], 3, "ok").expect("convert");
    assert!(out.is_file());
    let text = fs::read_to_string(&out).expect("read output");
    assert_eq!(
        text,
        make_rig_json(
            "ok",
            &[RigLink {
                link_index: 0,
                triangles: import_scaled_stl(&meshes.path().join("a.stl"), 1.0).expect("import a"),
            }],
            3
        )
        .expect("make json")
    );
    assert_eq!(
        entry_names(meshes.path()),
        vec!["a.stl", "b.stl", "nested_rig.json"]
    );
}

#[test]
fn input_errors_never_touch_existing_target_or_leave_temp_files() {
    let sentinel = b"KEEP-ME-UNCHANGED";

    type ErrorCase = (&'static str, Box<dyn Fn(&Path, &Path) -> StlRigError>);
    let cases: Vec<ErrorCase> = vec![
        (
            "missing-stl",
            Box::new(|_meshes, out| {
                convert_stl_dir(_meshes, out, 1.0, &[("a", 1), ("missing", 2)], 2, "c")
                    .expect_err("missing stl")
            }),
        ),
        (
            "scale-nan",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, f64::NAN, &[("a", 1)], 2, "c").expect_err("nan")
            }),
        ),
        (
            "scale-inf",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, f64::INFINITY, &[("a", 1)], 2, "c").expect_err("inf")
            }),
        ),
        (
            "scale-zero",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, 0.0, &[("a", 1)], 2, "c").expect_err("zero")
            }),
        ),
        (
            "scale-negative",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, -1.0, &[("a", 1)], 2, "c").expect_err("negative")
            }),
        ),
        (
            "decimals-too-large",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, 1.0, &[("a", 1)], 99, "c").expect_err("decimals")
            }),
        ),
        (
            "empty-mapping",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, 1.0, &[], 2, "c").expect_err("empty mapping")
            }),
        ),
        (
            "duplicate-link-index",
            Box::new(|meshes, out| {
                convert_stl_dir(meshes, out, 1.0, &[("a", 1), ("b", 1)], 2, "c")
                    .expect_err("duplicate link index")
            }),
        ),
        (
            "non-finite-stl",
            Box::new(|meshes, out| {
                fs::write(
                    meshes.join("bad.stl"),
                    "solid bad\nfacet normal 0 0 1\nouter loop\nvertex NaN 0 0\nvertex 0 1 0\nvertex 0 0 1\nendloop\nendfacet\nendsolid bad\n",
                )
                .expect("write bad stl");
                convert_stl_dir(meshes, out, 1.0, &[("a", 1), ("bad", 2)], 2, "c")
                    .expect_err("non finite stl")
            }),
        ),
    ];

    for (label, run) in cases {
        let meshes = setup_meshes(label);
        let out = meshes.path().join("rig.json");
        fs::write(&out, sentinel).expect("seed sentinel");
        let err = run(meshes.path(), &out);
        assert!(
            !err.to_string().is_empty(),
            "{label}: error must be readable"
        );
        assert_eq!(
            fs::read(&out).expect("read old target"),
            sentinel,
            "{label}: old target bytes must be unchanged"
        );
        assert_no_temp_entries(meshes.path());
    }

    // 旧目标不存在时，输入错误不得产生目标文件。
    let meshes = setup_meshes("input-error-no-target");
    let out = meshes.path().join("rig.json");
    let err = convert_stl_dir(meshes.path(), &out, 1.0, &[], 2, "c").expect_err("empty mapping");
    assert!(matches!(err, StlRigError::InvalidRig(_)));
    assert!(!out.exists());
    assert_eq!(entry_names(meshes.path()), vec!["a.stl", "b.stl"]);
}

#[test]
fn target_is_directory_fails_cleanly_and_preserves_entries() {
    let meshes = setup_meshes("out-is-dir");
    let target_dir = meshes.path().join("rig.json");
    fs::create_dir(&target_dir).expect("create target dir");
    fs::write(target_dir.join("keep.txt"), b"keep").expect("seed marker");
    let before = entry_names(meshes.path());

    let err = convert_stl_dir(meshes.path(), &target_dir, 1.0, &[("a", 1)], 2, "c")
        .expect_err("target directory must fail");
    match &err {
        StlRigError::Io { path, message } => {
            assert_eq!(path, &target_dir);
            assert!(!message.is_empty(), "io error message must be readable");
        }
        other => panic!("expected Io, got {other:?}"),
    }
    assert!(target_dir.is_dir());
    assert_eq!(
        fs::read(target_dir.join("keep.txt")).expect("marker"),
        b"keep"
    );
    assert_eq!(entry_names(meshes.path()), before);
    assert_no_temp_entries(meshes.path());
}

#[test]
fn missing_parent_directory_fails_without_creating_it() {
    let meshes = setup_meshes("missing-parent");
    let missing_parent = meshes.path().join("no-such-dir");
    let out = missing_parent.join("rig.json");
    let before = entry_names(meshes.path());

    let err = convert_stl_dir(meshes.path(), &out, 1.0, &[("a", 1)], 2, "c")
        .expect_err("missing parent must fail");
    match &err {
        StlRigError::Io { path, message } => {
            assert_eq!(path, &out);
            assert!(!message.is_empty());
        }
        other => panic!("expected Io, got {other:?}"),
    }
    assert!(
        !missing_parent.exists(),
        "must not create missing parent dir"
    );
    assert_eq!(entry_names(meshes.path()), before);
    assert_no_temp_entries(meshes.path());
}

#[test]
fn compact_number_rounding_and_load_strictness_are_preserved() {
    let meshes = TempDir::new("rounding");
    write_mesh(
        meshes.path(),
        "r",
        &[[
            [1.2345, -0.005, 10.0],
            [1.2355, -0.004, -0.0],
            [2.0, 3.0, 4.0],
        ]],
    );
    let out = meshes.path().join("rig.json");
    convert_stl_dir(meshes.path(), &out, 1.0, &[("r", 0)], 2, "round\\\"\\n").expect("convert");

    let text = fs::read_to_string(&out).expect("read output");
    assert!(text.starts_with("{\"_comment\":\"round\\\\\\\"\\\\n\",\"links\":["));
    assert!(text.ends_with("]}"));
    assert!(!text.contains('\n') && !text.contains('\r'));
    assert!(
        text.contains("[1.23,-0.01,10]"),
        "decimals rounding: {text}"
    );
    assert!(
        text.contains("[1.24,0,0]"),
        "negative zero normalized: {text}"
    );

    // 严格载入校验保持：重复 link_index / 非有限坐标 / 空 triangle_soup 均拒绝。
    let dup = "{\"_comment\":\"c\",\"links\":[{\"link_index\":1,\"mesh\":{\"triangle_soup\":[[[0,0,0],[1,0,0],[0,1,0]]]}},{\"link_index\":1,\"mesh\":{\"triangle_soup\":[[[0,0,0],[1,0,0],[0,1,0]]]}}]}";
    assert!(matches!(
        load_rig_json(dup),
        Err(StlRigError::InvalidRig(message)) if message.contains("duplicate link_index")
    ));
    let non_finite = "{\"_comment\":\"c\",\"links\":[{\"link_index\":1,\"mesh\":{\"triangle_soup\":[[[0,0,0],[1,0,0],[0,NaN,0]]]}}]}";
    assert!(load_rig_json(non_finite).is_err());
    let empty =
        "{\"_comment\":\"c\",\"links\":[{\"link_index\":1,\"mesh\":{\"triangle_soup\":[]}}]}";
    assert!(matches!(
        load_rig_json(empty),
        Err(StlRigError::InvalidRig(message)) if message.contains("empty")
    ));
}
