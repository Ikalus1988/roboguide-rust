//! AA2 回归：glTF/GLB 导入边界（合成夹具，纯离线）。
//!
//! 覆盖：
//! - `bufferViews` 的 `byteOffset`/`byteLength` 溢出必须报错且零 panic；
//! - 含 NaN/±Inf 顶点/法线缓冲的最小 glTF/GLB 在加载阶段即 `Err`；
//! - 数值上合法但变换后会溢出的顶点在 `place_all` 显示路径也必须报错。

use rgx_geom::gltf::import_gltf_nodes_bytes;
use rgx_geom::{GltfRig, ImportError, ImportOptions, import_gltf_bytes};

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn positions_bytes(points: [[f32; 3]; 3]) -> Vec<u8> {
    let mut data = Vec::new();
    for p in points {
        for c in p {
            data.extend_from_slice(&c.to_le_bytes());
        }
    }
    data
}

fn minimal_gltf_with_uri(uri_suffix: &str, byte_length: usize) -> String {
    format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"mesh": 0}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
            "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": {byte_length}}}],
            "buffers": [{{"byteLength": {byte_length}{uri_suffix}}}]
        }}"#
    )
}

fn minimal_glb_json(byte_length: usize) -> String {
    format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"mesh": 0}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
            "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": {byte_length}}}],
            "buffers": [{{"byteLength": {byte_length}}}]
        }}"#
    )
}

fn json_escape(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0' => out.push_str("\\u0000"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct TempTree {
    root: std::path::PathBuf,
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn temp_tree(tag: &str) -> TempTree {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root =
        std::env::temp_dir().join(format!("rgx-gltf-uri-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&root).expect("create temp fixture root");
    TempTree { root }
}

fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut json_bytes = json.as_bytes().to_vec();
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut bin_bytes = bin.to_vec();
    while !bin_bytes.len().is_multiple_of(4) {
        bin_bytes.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    let total = 12 + 8 + json_bytes.len() + 8 + bin_bytes.len();
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&(bin_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    out.extend_from_slice(&bin_bytes);
    out
}

#[test]
fn buffer_view_offset_overflow_errors_without_panic() {
    let text = format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "buffers": [{{"byteLength": 32, "uri": "data:application/octet-stream;base64,{}"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": {}, "byteLength": 16}}]
        }}"#,
        base64(&[0u8; 32]),
        usize::MAX - 4
    );
    let err = import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default())
        .expect_err("offset overflow must be rejected");
    assert!(
        err.to_string().to_lowercase().contains("overflow"),
        "expected overflow error, got {err:?}"
    );

    // 偏移在 usize 内但越出 buffer 长度：必须报越界而不是绕过。
    let text = format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "buffers": [{{"byteLength": 32, "uri": "data:application/octet-stream;base64,{}"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": 24, "byteLength": 16}}]
        }}"#,
        base64(&[0u8; 32])
    );
    let err = import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default())
        .expect_err("out-of-bounds view must be rejected");
    assert!(err.to_string().contains("spans"), "{err}");
}

#[test]
fn non_finite_position_or_normal_fails_at_load() {
    for (label, bad) in [
        ("NaN", f32::NAN),
        ("+Inf", f32::INFINITY),
        ("-Inf", f32::NEG_INFINITY),
    ] {
        let mut points = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        points[1][0] = bad;
        let data = positions_bytes(points);
        let uri_suffix = format!(
            ", \"uri\": \"data:application/octet-stream;base64,{}\"",
            base64(&data)
        );
        let text = minimal_gltf_with_uri(&uri_suffix, data.len());

        let err = import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default())
            .expect_err(&format!("glTF with {label} POSITION must fail at load"));
        assert!(
            matches!(err, ImportError::NonFiniteCoordinate(_)),
            "glTF {label}: unexpected {err:?}"
        );
        // 节点/场景仅解析路径也必须拒绝：证明非有限值在 Decoder 阶段就被拦下，
        // 而不是只靠烘焙后的 build_from_triangles 兜底（place_all 不经过那条路）。
        let err = import_gltf_nodes_bytes(text.as_bytes(), None)
            .expect_err(&format!("scene-only glTF with {label} POSITION must fail"));
        assert!(
            matches!(err, ImportError::NonFiniteCoordinate(_)),
            "scene-only glTF {label}: unexpected {err:?}"
        );

        let err = import_gltf_bytes(
            &glb(&minimal_glb_json(data.len()), &data),
            None,
            &ImportOptions::default(),
        )
        .expect_err(&format!("GLB with {label} POSITION must fail at load"));
        assert!(
            matches!(err, ImportError::NonFiniteCoordinate(_)),
            "GLB {label}: unexpected {err:?}"
        );
        let err = import_gltf_nodes_bytes(&glb(&minimal_glb_json(data.len()), &data), None)
            .expect_err(&format!("scene-only GLB with {label} POSITION must fail"));
        assert!(
            matches!(err, ImportError::NonFiniteCoordinate(_)),
            "scene-only GLB {label}: unexpected {err:?}"
        );
    }

    // NORMAL 走同一个 Decoder::vec3，也必须拒绝非有限值。
    let mut normals = [[0.0f32, 0.0, 1.0]; 3];
    normals[0][1] = f32::NAN;
    let data = positions_bytes([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let normal_offset = data.len();
    let mut combined = data.clone();
    combined.extend_from_slice(&positions_bytes(normals));
    let text = format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"mesh": 0}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0, "NORMAL": 1}}}}]}}],
            "accessors": [
                {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "byteOffset": 0}},
                {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "byteOffset": {normal_offset}}}
            ],
            "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": {}}}],
            "buffers": [{{"byteLength": {}, "uri": "data:application/octet-stream;base64,{}"}}]
        }}"#,
        combined.len(),
        combined.len(),
        base64(&combined)
    );
    let err = import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default())
        .expect_err("NaN NORMAL must fail at load");
    assert!(
        matches!(err, ImportError::NonFiniteCoordinate(_)),
        "unexpected {err:?}"
    );
    let err = import_gltf_nodes_bytes(text.as_bytes(), None)
        .expect_err("scene-only NaN NORMAL must fail at load");
    assert!(
        matches!(err, ImportError::NonFiniteCoordinate(_)),
        "unexpected {err:?}"
    );
}

#[test]
fn external_buffer_uri_stays_inside_base_dir() {
    let data = positions_bytes([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let tree = temp_tree("external-uri");
    let base = tree.root.join("base");
    std::fs::create_dir_all(base.join("sub")).expect("create base/sub");
    let outside = tree.root.join("outside.bin");
    std::fs::write(&outside, &data).expect("write existing outside file");
    std::fs::write(base.join("sub").join("data.bin"), &data).expect("write nested data.bin");
    std::fs::write(base.join("foo..bar.bin"), &data).expect("write foo..bar.bin");

    let import_uri = |uri: &str| {
        let suffix = format!(", \"uri\": {}", json_escape(uri));
        let text = minimal_gltf_with_uri(&suffix, data.len());
        import_gltf_bytes(text.as_bytes(), Some(&base), &ImportOptions::default())
    };

    // 正控：base_dir 内相对路径（含 `..` 只是文件名字面量的一部分）。
    for uri in ["sub/data.bin", "foo..bar.bin"] {
        let imported =
            import_uri(uri).unwrap_or_else(|e| panic!("relative uri {uri:?} must load, got {e:?}"));
        assert_eq!(imported.union.mesh.triangle_count(), 1);
    }

    // 穿越/绝对/协议：即使 base 外文件真实存在，也必须 Err 且给出清晰诊断。
    let absolute_outside = outside.to_string_lossy().into_owned();
    let cases = [
        ("../outside.bin", "parent traversal"),
        ("sub/../../outside.bin", "nested parent traversal"),
        ("..\\outside.bin", "backslash parent traversal"),
        ("/tmp/rgx_outside.bin", "Unix absolute"),
        ("C:\\outside.bin", "Windows drive backslash"),
        ("C:/outside.bin", "Windows drive slash"),
        ("\\\\server\\share\\outside.bin", "UNC backslash"),
        ("//server/share/outside.bin", "UNC slash"),
        ("file:///tmp/rgx_outside.bin", "file scheme"),
        ("", "empty"),
        ("sub/data.bin\0.png", "NUL"),
    ];
    for (uri, label) in cases {
        let err = import_uri(uri)
            .err()
            .unwrap_or_else(|| panic!("{label}: uri {uri:?} must be rejected"));
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("escape") && msg.contains("base") && msg.contains("relative"),
            "{label}: expected escape/base/relative diagnostic, got {msg}"
        );
    }
    // 运行时绝对路径（base 外已存在的真实文件）同样被拒。
    if !absolute_outside.is_empty() {
        let err = import_uri(&absolute_outside).expect_err("existing absolute outside path");
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("escape") && msg.contains("base") && msg.contains("relative"),
            "existing absolute outside path: {msg}"
        );
    }

    // 回归：data: base64 与 GLB BIN 块仍正常。
    let data_uri = format!(
        ", \"uri\": \"data:application/octet-stream;base64,{}\"",
        base64(&data)
    );
    let text = minimal_gltf_with_uri(&data_uri, data.len());
    let imported = import_gltf_bytes(text.as_bytes(), Some(&base), &ImportOptions::default())
        .expect("data URI base64 must still load");
    assert_eq!(imported.union.mesh.triangle_count(), 1);

    let imported = import_gltf_bytes(
        &glb(&minimal_glb_json(data.len()), &data),
        Some(&base),
        &ImportOptions::default(),
    )
    .expect("GLB BIN chunk must still load");
    assert_eq!(imported.union.mesh.triangle_count(), 1);
}

#[cfg(unix)]
#[test]
fn external_buffer_uri_rejects_symlink_escape() {
    use std::os::unix::fs::symlink;

    let data = positions_bytes([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let tree = temp_tree("symlink-uri");
    let base = tree.root.join("base");
    std::fs::create_dir_all(&base).expect("create base");
    let outside = tree.root.join("outside.bin");
    std::fs::write(&outside, &data).expect("write outside file");
    symlink(&outside, base.join("link.bin")).expect("create escaping symlink");

    let uri = "link.bin";
    let suffix = format!(", \"uri\": {}", json_escape(uri));
    let text = minimal_gltf_with_uri(&suffix, data.len());
    let err = import_gltf_bytes(text.as_bytes(), Some(&base), &ImportOptions::default())
        .expect_err("symlink escaping base_dir must be rejected");
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("escape") && msg.contains("base") && msg.contains("relative"),
        "expected escape/base/relative diagnostic, got {msg}"
    );
}

#[test]
fn finite_minimal_gltf_and_glb_still_load() {
    let data = positions_bytes([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    let uri_suffix = format!(
        ", \"uri\": \"data:application/octet-stream;base64,{}\"",
        base64(&data)
    );
    let text = minimal_gltf_with_uri(&uri_suffix, data.len());
    let imported =
        import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("valid gltf");
    assert_eq!(imported.union.mesh.triangle_count(), 1);

    let imported = import_gltf_bytes(
        &glb(&minimal_glb_json(data.len()), &data),
        None,
        &ImportOptions::default(),
    )
    .expect("valid glb");
    assert_eq!(imported.union.mesh.triangle_count(), 1);
}

#[test]
fn place_all_rejects_vertices_that_overflow_under_node_scale() {
    // 顶点本身是有限 f32（~3.4e38），节点缩放 1e308 是有限 f64；
    // 但乘法溢成 Inf，显示路径 place_all 不得原样透传。
    let data = positions_bytes([[f32::MAX, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    let text = format!(
        r#"{{
            "asset": {{"version": "2.0"}},
            "scenes": [{{"nodes": [0]}}],
            "nodes": [{{"mesh": 0, "scale": [1e308, 1e308, 1e308]}}],
            "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
            "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
            "bufferViews": [{{"buffer": 0, "byteOffset": 0, "byteLength": 36}}],
            "buffers": [{{"byteLength": 36, "uri": "data:application/octet-stream;base64,{}"}}]
        }}"#,
        base64(&data)
    );
    let scene = import_gltf_nodes_bytes(text.as_bytes(), None).expect("scene parses");
    let rig = GltfRig::new(scene, Vec::new()).expect("rig");
    let err = rig
        .place_all(&[])
        .expect_err("overflowing placed vertex must be rejected");
    assert!(
        matches!(err, ImportError::NonFiniteCoordinate(_)),
        "unexpected {err:?}"
    );
}
