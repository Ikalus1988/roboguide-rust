//! G2.4 场景帧表边界：非有限变换不得绕过刚体门禁，重复帧名必须报错。
//!
//! `rgx-cli` 只有 bin 目标，这里把 `scene.rs` 原样编进测试以直接调用
//! `frames_from_scene`（同时覆盖 CLI 路径的同一实现）。

#[allow(dead_code)]
#[path = "../src/scene.rs"]
mod scene;

use rgx_geom::gltf::{Affine, GltfNode, GltfScene};

fn scene_with(transform: Affine) -> GltfScene {
    GltfScene {
        nodes: vec![GltfNode {
            name: Some("UF:JIG01".to_string()),
            mesh: None,
            children: Vec::new(),
            transform,
        }],
        meshes: Vec::new(),
        roots: vec![0],
        scene_name: None,
        generator: None,
    }
}

#[test]
fn nan_rotation_is_rejected_not_silently_accepted() {
    let mut transform = Affine::identity();
    transform.linear[0][1] = f64::NAN;
    let err = scene::frames_from_scene(&scene_with(transform))
        .expect_err("NaN 旋转必须返回 Err，不能绕过刚体门禁");
    assert!(
        err.contains("非有限") || err.contains("刚体") || err.contains("non-finite"),
        "错误应点明非有限/刚体：{err}"
    );
}

#[test]
fn inf_translation_is_rejected() {
    let mut transform = Affine::identity();
    transform.translation[2] = f64::INFINITY;
    let err = scene::frames_from_scene(&scene_with(transform)).expect_err("Inf 平移必须返回 Err");
    assert!(
        err.contains("非有限") || err.contains("刚体") || err.contains("non-finite"),
        "错误应点明非有限/刚体：{err}"
    );
}

#[test]
fn duplicate_frame_names_are_rejected() {
    let text = r#"{
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"name": "UF:JIG01", "translation": [1.0, 0.0, 0.0]},
            {"name": "UF:JIG01", "translation": [2.0, 0.0, 0.0]}
        ]
    }"#;
    let scene = rgx_geom::gltf::import_gltf_nodes_bytes(text.as_bytes(), None)
        .expect("解析含重复帧名的 glTF");
    let err = scene::frames_from_scene(&scene).expect_err("重复帧名必须返回 Err");
    assert!(err.contains("重复") && err.contains("JIG01"), "{err}");
}

#[test]
fn valid_scene_still_produces_frame_table() {
    let transform = Affine::identity();
    let table = scene::frames_from_scene(&scene_with(transform)).expect("合法刚体帧应通过");
    assert_eq!(table.frames.len(), 1);
    assert_eq!(table.frames[0].name, "JIG01");
}
