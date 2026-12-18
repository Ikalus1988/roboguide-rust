//! M-900iB 开源示例网格（BSD-3-Clause）离线验收。
//!
//! 覆盖：
//! - `examples/m900ib/meshes/*.stl` 恰好 12 个分节 STL，逐个可离线导入且
//!   `triangles > 0`、零 NaN/Inf、零索引越界；
//! - `examples/m900ib/m900ib_rig_mm.json` 可载入全部 7 节 `triangle_soup`，坐标有限，
//!   且与对应 STL ×1000（米→毫米，保留 0.001mm）一致；
//! - 整个 `examples/m900ib/` 目录素材总体积 < 500KB。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use rgx_geom::stl_rig::load_rig_json_path;
use rgx_geom::{ImportOptions, import_stl};

const EXPECTED_STLS: [&str; 12] = [
    "balancer",
    "bar",
    "base_link",
    "counterweight",
    "forklift_pockets",
    "link_1",
    "link_2",
    "link_3",
    "link_4",
    "link_5",
    "link_6",
    "piston",
];

/// STL 连接到 rig 节序号的映射（与 README / 转换工具默认一致）。
const RIG_LINKS: [(&str, usize); 7] = [
    ("base_link", 0),
    ("link_1", 1),
    ("link_2", 2),
    ("link_3", 3),
    ("link_4", 4),
    ("link_5", 5),
    ("link_6", 6),
];

fn example_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("m900ib")
}

fn collect_stls(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display())) {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) == Some("stl") {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("STL filename stem")
                .to_string();
            out.insert(stem, path);
        }
    }
    out
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in
            fs::read_dir(&dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
        {
            let entry = entry.expect("dir entry");
            let meta = entry.metadata().expect("metadata");
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

#[test]
fn m900ib_example_all_stls_load_finite_and_rig_matches() {
    let root = example_dir();
    let meshes_dir = root.join("meshes");
    let stls = collect_stls(&meshes_dir);

    assert_eq!(
        stls.len(),
        EXPECTED_STLS.len(),
        "expected 12 STL meshes under {}, found {:?}",
        meshes_dir.display(),
        stls.keys().collect::<Vec<_>>()
    );
    for name in EXPECTED_STLS {
        assert!(
            stls.contains_key(name),
            "missing expected STL mesh '{name}.stl' under {}",
            meshes_dir.display()
        );
    }

    // 逐个载入全部 12 个 STL：triangles > 0、源文件长度/计数一致、零 NaN/Inf/越界。
    let mut loaded = BTreeMap::new();
    for (name, path) in &stls {
        let bytes = fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert!(
            bytes.len() >= 84,
            "{} too short for binary STL ({} bytes)",
            path.display(),
            bytes.len()
        );
        let imported = import_stl(&bytes, &ImportOptions::default())
            .unwrap_or_else(|e| panic!("{} failed to import: {e}", path.display()));
        assert!(
            imported.mesh.triangle_count() > 0,
            "{} has no triangles",
            path.display()
        );
        assert_eq!(
            imported.dropped_degenerate,
            0,
            "{} unexpectedly dropped degenerate triangles",
            path.display()
        );
        assert_eq!(
            imported.source_triangles,
            imported.mesh.triangle_count(),
            "{} source/imported triangle count mismatch",
            path.display()
        );
        let vertices = imported.mesh.vertices();
        assert!(
            vertices.iter().all(|p| p.iter().all(|x| x.is_finite())),
            "{} contains non-finite vertex coordinate",
            path.display()
        );
        for (ti, tri) in imported.mesh.triangles().iter().enumerate() {
            for &vertex in tri {
                assert!(
                    (vertex as usize) < vertices.len(),
                    "{} triangle {ti} references out-of-range vertex {vertex} ({} vertices)",
                    path.display(),
                    vertices.len()
                );
            }
        }
        loaded.insert(name.clone(), imported.mesh);
    }

    // 载入 rig JSON：7 节、非空、坐标有限。
    let rig = load_rig_json_path(&root.join("m900ib_rig_mm.json")).expect("load rig JSON");
    assert_eq!(rig.len(), RIG_LINKS.len(), "rig should contain 7 links");
    let rig_map: BTreeMap<usize, _> = rig.into_iter().map(|l| (l.link_index, l)).collect();
    for &(name, link_index) in &RIG_LINKS {
        let link = rig_map
            .get(&link_index)
            .unwrap_or_else(|| panic!("rig missing link_index {link_index} ({name})"));
        assert!(
            !link.triangles.is_empty(),
            "rig link_index {link_index} has no triangles"
        );
        for tri in &link.triangles {
            for point in tri {
                assert!(
                    point.iter().all(|x| x.is_finite()),
                    "rig link_index {link_index} contains non-finite coordinate"
                );
            }
        }

        // rig 必须与对应 STL ×1000（米→毫米）一致（坐标量化到 0.001mm）。
        let stl = loaded
            .get(name)
            .unwrap_or_else(|| panic!("missing loaded STL '{name}'"));
        assert_eq!(
            link.triangles.len(),
            stl.triangle_count(),
            "rig link_index {link_index} triangle count != {name}.stl"
        );
        for (ti, tri) in link.triangles.iter().enumerate() {
            let expected = stl.triangle_vertices(ti);
            for (vi, point) in tri.iter().enumerate() {
                for (c, value) in point.iter().enumerate() {
                    let scaled = expected[vi][c] * 1000.0;
                    assert!(
                        (*value - scaled).abs() <= 0.000_51,
                        "rig link_index {link_index} tri {ti} v {vi} c {c}: {value} != {scaled} (within 0.001mm rounding)"
                    );
                }
            }
        }
    }

    // 总素材体积 < 500KB（含 STL、rig JSON、README、LICENSE）。
    let total = dir_size(&root);
    assert!(
        total < 500_000,
        "examples/m900ib asset total {total} bytes >= 500000 bytes"
    );
}
