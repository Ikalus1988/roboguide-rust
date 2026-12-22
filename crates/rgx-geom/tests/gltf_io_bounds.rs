//! Issue #251 回归：**按路径**入口的 IO 失败必须报 [`ImportError::Io`]（含路径与 OS 原因），
//! 不得伪装成 [`ImportError::Empty`]（"mesh file contains no triangles" 掩盖了真实原因）。
//!
//! 覆盖（全部纯离线、只用本仓合成夹具 + 临时文件）：
//! - **读不到**（不存在 / 是目录 / 权限不可读）⇒ `Io`，消息含路径与原因；
//! - **真读到 0 字节** ⇒ 仍必须是 `Empty`（「读不到」与「读到确为空」不可混为一谈）；
//! - 内容非法（坏 JSON / 坏 GLB）⇒ 仍必须是 `Gltf`；
//! - 合法夹具 `tests/fixtures/synth_arm.glb` ⇒ 两个入口都 `Ok`；
//! - 非法 `weld_tolerance` ⇒ 仍是共享校验的 `InvalidOption`（不是 `Ok`/`Empty`）；
//! - 按字节入口的 0 字节 ⇒ 仍是 `Empty`。
//!
//! 反假绿要点：两个入口都测（不许只改 `import_gltf_path`）；0 字节必须仍判 `Empty`
//! （不许把所有读失败一刀切成同一类）。

use std::path::{Path, PathBuf};

use rgx_geom::gltf::{import_gltf_nodes_bytes, import_gltf_nodes_path};
use rgx_geom::{ImportError, ImportOptions, import_gltf_bytes, import_gltf_path};

/// 合成夹具（与 `gltf.rs` 内联测试同一条路径口径）。
fn synth_arm_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth_arm.glb")
}

/// 临时目录（每个测试一份，退出即删）。
struct TempTree {
    root: PathBuf,
}

impl TempTree {
    fn new(tag: &str) -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("rgx-gltf-io-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create temp fixture root");
        TempTree { root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// 断言是 `Io`（不是 `Empty`/`Gltf`）且消息含路径与非空原因。
fn assert_io_error(err: &ImportError, path: &Path, label: &str) {
    match err {
        ImportError::Io(msg) => {
            let path_text = path.to_string_lossy();
            assert!(
                msg.contains(path_text.as_ref()),
                "{label}: Io message must contain the path {path_text:?}, got {msg:?}"
            );
            let reason = msg
                .strip_prefix(path_text.as_ref())
                .unwrap_or("")
                .trim_start_matches(':')
                .trim();
            assert!(
                !reason.is_empty(),
                "{label}: Io message must carry a non-empty OS reason, got {msg:?}"
            );
        }
        other => panic!("{label}: expected ImportError::Io, got {other:?}"),
    }
}

/// **AC1**：不存在的路径 ⇒ `Io`（含路径与原因），不是 `Empty`，不 panic。
#[test]
fn missing_path_reports_io_with_path_and_reason() {
    let tree = TempTree::new("missing");
    for name in ["no_such.gltf", "no_such.glb"] {
        let path = tree.path(name);

        let err = import_gltf_path(&path, &ImportOptions::default())
            .expect_err("missing .gltf/.glb must fail");
        assert_io_error(&err, &path, "import_gltf_path/missing");
        assert!(
            !matches!(err, ImportError::Empty),
            "missing path must not be reported as Empty"
        );

        let err = import_gltf_nodes_path(&path).expect_err("missing .gltf/.glb must fail");
        assert_io_error(&err, &path, "import_gltf_nodes_path/missing");
        assert!(
            !matches!(err, ImportError::Empty),
            "missing path must not be reported as Empty"
        );
    }
}

/// **AC1**：路径是目录 ⇒ `Io`（`fs::read` 对目录报错），含目录路径。
#[test]
fn directory_path_reports_io_with_path_and_reason() {
    let tree = TempTree::new("dir");
    // 两种目录形态：临时根目录本身，以及一个带 `.gltf` 后缀的目录（后缀不该改判）。
    let dir_gltf = tree.path("looks_like.gltf");
    std::fs::create_dir_all(&dir_gltf).expect("create dir with .gltf suffix");

    for path in [tree.root.clone(), dir_gltf.clone()] {
        let err = import_gltf_path(&path, &ImportOptions::default())
            .expect_err("directory path must fail");
        assert_io_error(&err, &path, "import_gltf_path/directory");
        assert!(
            !matches!(err, ImportError::Empty),
            "directory path must not be reported as Empty"
        );

        let err = import_gltf_nodes_path(&path).expect_err("directory path must fail");
        assert_io_error(&err, &path, "import_gltf_nodes_path/directory");
        assert!(
            !matches!(err, ImportError::Empty),
            "directory path must not be reported as Empty"
        );
    }
}

/// **AC1（可选）**：权限不可读的文件 ⇒ 仍必须是 `Io`（root 下跳过，chmod 不可靠的平台跳过）。
#[cfg(unix)]
#[test]
fn unreadable_file_reports_io_with_path_and_reason() {
    use std::os::unix::fs::PermissionsExt;

    let tree = TempTree::new("perm");
    let path = tree.path("locked.gltf");
    std::fs::write(&path, b"{}").expect("write file");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod 000");
    // root（以及任何仍能打开该文件的身份）读得到 ⇒ 该情形造不出来，跳过而不是假绿。
    if std::fs::File::open(&path).is_ok() {
        return;
    }

    let err =
        import_gltf_path(&path, &ImportOptions::default()).expect_err("unreadable file must fail");
    assert_io_error(&err, &path, "import_gltf_path/permission");

    let err = import_gltf_nodes_path(&path).expect_err("unreadable file must fail");
    assert_io_error(&err, &path, "import_gltf_nodes_path/permission");
}

/// **AC2**：真读到 0 字节 ⇒ `Empty`（**不是** `Io`）：「读到的确为空」与「读不到」是两回事。
#[test]
fn empty_file_stays_empty_not_io() {
    let tree = TempTree::new("empty");
    for name in ["empty.gltf", "empty.glb"] {
        let path = tree.path(name);
        std::fs::write(&path, b"").expect("write 0-byte file");
        assert_eq!(
            path.metadata().expect("stat").len(),
            0,
            "fixture must be 0 bytes"
        );

        let err =
            import_gltf_path(&path, &ImportOptions::default()).expect_err("0-byte file must fail");
        assert!(
            matches!(err, ImportError::Empty),
            "{name}: expected Empty, got {err:?}"
        );

        let err = import_gltf_nodes_path(&path).expect_err("0-byte file must fail");
        assert!(
            matches!(err, ImportError::Empty),
            "{name}: expected Empty, got {err:?}"
        );
    }
}

/// **AC2**：内容非法（坏 JSON / 坏 GLB）⇒ 仍是 `Gltf` 解析错误，不是 `Io`。
#[test]
fn malformed_content_stays_gltf_error() {
    let tree = TempTree::new("garbage");
    for name in ["garbage.gltf", "garbage.glb"] {
        let path = tree.path(name);
        std::fs::write(&path, b"not a gltf").expect("write garbage");

        let err =
            import_gltf_path(&path, &ImportOptions::default()).expect_err("garbage must fail");
        assert!(
            matches!(err, ImportError::Gltf(_)),
            "{name}: expected Gltf error, got {err:?}"
        );

        let err = import_gltf_nodes_path(&path).expect_err("garbage must fail");
        assert!(
            matches!(err, ImportError::Gltf(_)),
            "{name}: expected Gltf error, got {err:?}"
        );
    }
}

/// **AC2**：合法夹具 ⇒ 两个入口都 `Ok`（节点非空、并集网格非空）。
#[test]
fn valid_fixture_loads_through_both_path_entries() {
    let path = synth_arm_path();
    assert!(path.exists(), "fixture must exist: {}", path.display());

    let imported = import_gltf_path(&path, &ImportOptions::default())
        .unwrap_or_else(|e| panic!("valid fixture must import, got {e:?}"));
    assert!(
        imported.union.mesh.triangle_count() > 0,
        "union mesh must not be empty"
    );
    assert!(!imported.scene.nodes.is_empty(), "scene must have nodes");

    let scene = import_gltf_nodes_path(&path)
        .unwrap_or_else(|e| panic!("valid fixture must import nodes, got {e:?}"));
    assert!(!scene.nodes.is_empty(), "scene must have nodes");

    // 合法 tolerance 同样 Ok。
    let options = ImportOptions {
        weld_tolerance: Some(1e-6),
        ..ImportOptions::default()
    };
    let imported = import_gltf_path(&path, &options)
        .unwrap_or_else(|e| panic!("valid tolerance must import, got {e:?}"));
    assert!(imported.union.mesh.triangle_count() > 0);
}

/// **AC3**：非法 `weld_tolerance` ⇒ 共享校验的 `InvalidOption`（不是 `Ok`/`Empty`/`Io`）。
#[test]
fn invalid_weld_tolerance_stays_invalid_option() {
    let path = synth_arm_path();
    for (label, tolerance) in [
        ("NaN", f64::NAN),
        ("INFINITY", f64::INFINITY),
        ("-1.0", -1.0),
        ("0.0", 0.0),
    ] {
        let options = ImportOptions {
            weld_tolerance: Some(tolerance),
            ..ImportOptions::default()
        };
        let err = import_gltf_path(&path, &options)
            .expect_err(&format!("weld_tolerance {label} must be rejected"));
        assert!(
            matches!(err, ImportError::InvalidOption(_)),
            "weld_tolerance {label}: expected InvalidOption, got {err:?}"
        );
    }
}

/// **AC3**：按字节入口的 0 字节 ⇒ 仍是 `Empty`（路径入口的映射不许波及字节入口）。
#[test]
fn bytes_entries_still_report_empty_for_zero_length() {
    let err =
        import_gltf_bytes(b"", None, &ImportOptions::default()).expect_err("empty bytes must fail");
    assert!(matches!(err, ImportError::Empty), "got {err:?}");

    let err = import_gltf_nodes_bytes(b"", None).expect_err("empty bytes must fail");
    assert!(matches!(err, ImportError::Empty), "got {err:?}");
}

/// `ImportError::Io` 的 Display 必须可读（含前缀与原因），不是裸 `Empty` 文案。
#[test]
fn io_error_display_is_readable() {
    let tree = TempTree::new("display");
    let path = tree.path("absent.gltf");
    let err = import_gltf_path(&path, &ImportOptions::default()).expect_err("missing");
    let text = err.to_string();
    assert!(
        text.contains("cannot read mesh file"),
        "Io display must be readable, got {text:?}"
    );
    assert!(
        text.contains(path.to_string_lossy().as_ref()),
        "Io display must contain the path, got {text:?}"
    );
    assert!(
        !text.contains("no triangles"),
        "Io display must not reuse the Empty wording, got {text:?}"
    );
}
