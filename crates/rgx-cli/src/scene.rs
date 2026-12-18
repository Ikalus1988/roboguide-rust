//! `rgx scene frames`：**自研场景 → 帧表**（G2.4「工位互导」的我方侧）。
//!
//! 门原文（`docs/acceptance-gates.md` G2.4）：**自研复建工位，位姿互导误差 ≤0.5mm / 0.1°**。
//! 本模块管**我方这一半**：把我们自己的场景文件（glTF：节点层级 + 摆放变换）读成
//! 一张 FANUC 帧表（`XYZWPR`），好让 [`crate::g24`] 拿它跟 RG 侧（`.frw` 布局层 /
//! 控制器 `$MNUFRAME`）逐帧对拍。
//!
//! ## 场景约定（我们自己定的，不是 glTF 规范的一部分）
//!
//! - **场景文件**：glTF 2.0（`.gltf` / `.glb`）。只读**节点层级与变换**，网格可选
//!   （帧表不需要几何；见 `rgx_geom::gltf::import_gltf_nodes_path`）。
//! - **坐标系**：一律 **FANUC 世界系**（Z 上、右手）。**不做 Y-up 转换**——
//!   glTF 的 Y-up 只是生态约定，本仓的场景一律按 FANUC 写。
//! - **帧节点**：节点名以 `UF:` 开头即为一个用户帧，帧名 = 去掉前缀的节点名。
//!   （`UF:JIG01_LH` ⇒ 帧 `JIG01_LH`。）没有 `UF:` 的节点是装配节点（台面、夹具底座），
//!   **不进帧表**。
//! - **变换链**：节点的本地变换相对父节点（glTF 语义）；世界位姿 = 沿根到叶累积。
//!   帧的位姿取**累积变换的原点 + 累积旋转**。
//! - **姿态口径**：FANUC `XYZWPR`，`R = Rz(R)·Ry(P)·Rx(W)`（`W` 绕 X、`R` 绕 Z），
//!   与 `rgx_kin::pose` 同一份实现（口径唯一实现就在那儿，本文件不自带公式）。
//!
//! ## 为什么要有「自研场景」这一层
//!
//! `.frw` 是厂商格式：外改被内嵌校验和判负（`docs/workcell-fields.md` §4.3），
//! 且布局层与控制器帧表**解耦**（G1.3 实测）。所以「我方工位」只能是**我们自己的
//! 场景文件**；互导要验的就是「同一套摆放，我方算出来的位姿」与「RG 布局层/控制器
//! 报出来的位姿」差多少。
//!
//! 口径提醒：帧节点**必须是刚体**（不许带缩放/错切）——带了就报错，不许把
//! 非刚体的原点当帧位姿。

use std::path::Path;
use std::process::ExitCode;

use rgx_geom::gltf::{Affine, GltfScene, import_gltf_nodes_path};
use rgx_kin::pose::{Mat4, Pose};

/// 帧节点名的前缀（`UF:JIG01_LH` ⇒ 帧 `JIG01_LH`）。
pub const FRAME_PREFIX: &str = "UF:";

/// 帧表里的一行：一个具名帧的世界位姿（FANUC `XYZWPR`，mm/deg）。
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRow {
    /// 帧名（去掉 `UF:` 前缀后的节点名）。
    pub name: String,
    /// `[X, Y, Z, W, P, R]`（mm / deg）。
    pub xyzwpr: [f64; 6],
    /// 来源节点下标（排查用）。
    pub node: usize,
}

/// 一张帧表。
#[derive(Debug, Clone, PartialEq)]
pub struct FrameTable {
    /// 帧（按名字排序 ⇒ 同一场景两次跑出来的顺序一致）。
    pub frames: Vec<FrameRow>,
}

impl FrameTable {
    /// 帧表 JSON（schema `rgx/g24-frames/v0.1`，与 `scripts/frw_frames_extract.py` 同款
    /// ⇒ 两边可以直接喂给同一个判定器）。
    pub fn to_json(&self, source_scene: &str) -> serde_json::Value {
        serde_json::json!({
            "schema": "rgx/g24-frames/v0.1",
            "source_scene": source_scene,
            "convention": "FANUC XYZWPR，R = Rz(R)·Ry(P)·Rx(W)（W 绕 X、R 绕 Z）；单位 mm/deg",
            "frames": self.frames.iter().map(|f| serde_json::json!({
                "name": f.name,
                "xyzwpr": f.xyzwpr,
            })).collect::<Vec<_>>(),
        })
    }
}

/// 累积变换 → FANUC 位姿。
///
/// 非刚体（带缩放/错切）**报错**：帧位姿必须是刚体的原点 + 姿态，
/// 拿非刚体的原点冒充帧位姿会把误差算到互导头上，是假的。
#[allow(clippy::neg_cmp_op_on_partial_ord)] // 非有限值已先挡住；保留 NaN 安全的 `!(x <= tol)` 写法
fn pose_of(affine: &Affine, node: usize) -> Result<Pose, String> {
    let l = &affine.linear;
    // 先挡非有限值：NaN 会让下面的 `>` 比较恒为 false，静默绕过刚体门禁。
    if !l.iter().all(|row| row.iter().all(|v| v.is_finite()))
        || !affine.translation.iter().all(|v| v.is_finite())
    {
        return Err(format!(
            "帧节点 {node} 的累积变换含非有限分量（NaN/Inf）⇒ 不能当刚体帧"
        ));
    }
    // 正交性 + 行列式：刚体 ⇒ 行正交、det = +1。
    for i in 0..3 {
        for j in 0..3 {
            if i != j {
                let dot: f64 = (0..3).map(|k| l[i][k] * l[j][k]).sum();
                if !(dot.abs() <= 1e-9) {
                    return Err(format!(
                        "帧节点 {node} 的累积变换不是刚体（行 {i}·{j} 内积 {dot:.3e}）⇒ 帧位姿无意义"
                    ));
                }
            }
        }
    }
    let det = l[0][0] * (l[1][1] * l[2][2] - l[1][2] * l[2][1])
        - l[0][1] * (l[1][0] * l[2][2] - l[1][2] * l[2][0])
        + l[0][2] * (l[1][0] * l[2][1] - l[1][1] * l[2][0]);
    if !((det - 1.0).abs() <= 1e-9) {
        return Err(format!(
            "帧节点 {node} 的累积变换行列式 {det:.9}（≠1）⇒ 带缩放/镜像，不能当刚体帧"
        ));
    }
    let mut m: Mat4 = [[0.0; 4]; 4];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = l[i][j];
        }
        m[i][3] = affine.translation[i];
    }
    m[3][3] = 1.0;
    Ok(Pose::from_mat4(&m))
}

/// 从场景里抽帧表。
pub fn frames_from_scene(scene: &GltfScene) -> Result<FrameTable, String> {
    let world = scene
        .node_world_transforms()
        .map_err(|e| format!("场景变换累积失败：{e}"))?;
    let mut frames: Vec<FrameRow> = Vec::new();
    for (index, node) in scene.nodes.iter().enumerate() {
        let Some(name) = node.name.as_deref() else {
            continue;
        };
        let Some(frame_name) = name.strip_prefix(FRAME_PREFIX) else {
            continue;
        };
        if frame_name.trim().is_empty() {
            return Err(format!(
                "节点 {index} 的帧名为空（`{FRAME_PREFIX}` 后面必须有名字）"
            ));
        }
        let pose = pose_of(&world[index], index)?;
        frames.push(FrameRow {
            name: frame_name.to_string(),
            xyzwpr: [pose.x, pose.y, pose.z, pose.w, pose.p, pose.r],
            node: index,
        });
    }
    if frames.is_empty() {
        return Err(format!(
            "场景里没有 `{FRAME_PREFIX}` 前缀的帧节点 ⇒ 这不是一份帧表场景"
        ));
    }
    frames.sort_by(|a, b| a.name.cmp(&b.name));
    if let Some(pair) = frames.windows(2).find(|w| w[0].name == w[1].name) {
        return Err(format!(
            "帧名重复 `{}`（节点 {} 与 {}）⇒ G2.4 帧表按名唯一，不能静默产出重复条目",
            pair[0].name, pair[0].node, pair[1].node
        ));
    }
    Ok(FrameTable { frames })
}

/// 从场景文件读帧表。
pub fn frames_from_path(path: &Path) -> Result<FrameTable, String> {
    let scene = import_gltf_nodes_path(path)
        .map_err(|e| format!("场景解析失败（{}）：{e}", path.display()))?;
    frames_from_scene(&scene)
}

/// `rgx scene frames --scene <file> [--out <frames.json>] [--json]`
pub fn run(args: &[&str]) -> ExitCode {
    let mut scene_path: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut json_out = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--scene" => {
                i += 1;
                match args.get(i) {
                    Some(v) => scene_path = Some(v),
                    None => {
                        eprintln!("--scene needs a glTF path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out_path = Some(v),
                    None => {
                        eprintln!("--out needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json_out = true,
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx scene frames --scene <scene.gltf> [--out <frames.json>] [--json]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(scene_path) = scene_path else {
        eprintln!("usage: rgx scene frames --scene <scene.gltf> [--out <frames.json>] [--json]");
        return ExitCode::from(2);
    };
    let table = match frames_from_path(Path::new(scene_path)) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(1);
        }
    };
    let doc = table.to_json(scene_path);
    if let Some(out) = out_path {
        let text =
            serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
        if let Err(e) = std::fs::write(out, format!("{text}\n")) {
            eprintln!("FAIL 写 {out} 失败：{e}");
            return ExitCode::from(1);
        }
    }
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
        );
    } else {
        for f in &table.frames {
            println!(
                "  {:<24} X={:>12.3} Y={:>12.3} Z={:>12.3}  W={:>9.3} P={:>9.3} R={:>9.3}",
                f.name,
                f.xyzwpr[0],
                f.xyzwpr[1],
                f.xyzwpr[2],
                f.xyzwpr[3],
                f.xyzwpr[4],
                f.xyzwpr[5]
            );
        }
        println!("frames={} scene={}", table.frames.len(), scene_path);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene_json() -> String {
        r#"{
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"name": "BASE", "children": [1, 3]},
                {"name": "UF:FR_A", "translation": [100.0, 0.0, 0.0],
                 "rotation": [0.7071067811865476, 0.0, 0.0, 0.7071067811865476],
                 "children": [2]},
                {"name": "UF:FR_B", "translation": [0.0, 50.0, 0.0]},
                {"name": "UF:FR_C", "translation": [0.0, 0.0, 10.0],
                 "rotation": [0.0, 0.0, 0.7071067811865476, 0.7071067811865476]}
            ]
        }"#
        .to_string()
    }

    fn table() -> FrameTable {
        let scene =
            rgx_geom::gltf::import_gltf_nodes_bytes(scene_json().as_bytes(), None).expect("scene");
        frames_from_scene(&scene).expect("frames")
    }

    #[test]
    fn hierarchy_is_composed_and_wpr_is_fanuc() {
        let t = table();
        let a = t.frames.iter().find(|f| f.name == "FR_A").expect("FR_A");
        // 局部平移 (100,0,0) + 绕 X 转 90° ⇒ 位置 (100,0,0)、姿态 W=90（P=R=0）。
        assert!((a.xyzwpr[0] - 100.0).abs() < 1e-9, "{:?}", a.xyzwpr);
        assert!((a.xyzwpr[1]).abs() < 1e-9 && (a.xyzwpr[2]).abs() < 1e-9);
        assert!((a.xyzwpr[3] - 90.0).abs() < 1e-9, "W 绕 X ⇒ {:?}", a.xyzwpr);
        assert!((a.xyzwpr[4]).abs() < 1e-9 && (a.xyzwpr[5]).abs() < 1e-9);

        // 子节点 FR_B 的本地平移 (0,50,0) 在**父的坐标系**里 ⇒ 世界 = (100, 0, 50)。
        let b = t.frames.iter().find(|f| f.name == "FR_B").expect("FR_B");
        assert!((b.xyzwpr[0] - 100.0).abs() < 1e-9, "{:?}", b.xyzwpr);
        assert!((b.xyzwpr[1]).abs() < 1e-9, "{:?}", b.xyzwpr);
        assert!((b.xyzwpr[2] - 50.0).abs() < 1e-9, "{:?}", b.xyzwpr);
        assert!((b.xyzwpr[3] - 90.0).abs() < 1e-9, "姿态继承父节点");

        // FR_C：绕 Z 转 90° ⇒ R=90（W=0）。W/R 归位了才算对（12-11 的教训）。
        let c = t.frames.iter().find(|f| f.name == "FR_C").expect("FR_C");
        assert!((c.xyzwpr[5] - 90.0).abs() < 1e-9, "R 绕 Z ⇒ {:?}", c.xyzwpr);
        assert!(c.xyzwpr[3].abs() < 1e-9, "{:?}", c.xyzwpr);
    }

    #[test]
    fn non_frame_nodes_are_not_frames() {
        let t = table();
        assert_eq!(t.frames.len(), 3);
        assert!(t.frames.iter().all(|f| f.name != "BASE"));
        // 名字排序 ⇒ 两次跑出来顺序一致。
        let names: Vec<&str> = t.frames.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["FR_A", "FR_B", "FR_C"]);
    }

    #[test]
    fn scaled_frame_node_is_rejected() {
        let text = r#"{
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "UF:FR_S", "scale": [2.0, 1.0, 1.0]}]
        }"#;
        let scene = rgx_geom::gltf::import_gltf_nodes_bytes(text.as_bytes(), None).expect("scene");
        let err = frames_from_scene(&scene).expect_err("scaled frame must be rejected");
        assert!(err.contains("刚体"), "{err}");
    }

    #[test]
    fn pose_of_rejects_non_finite_components_directly() {
        let mut nan_linear = Affine::identity();
        nan_linear.linear[0][1] = f64::NAN;
        let err = pose_of(&nan_linear, 0).expect_err("NaN 旋转必须拒绝");
        assert!(err.contains("非有限"), "{err}");

        let mut inf_translation = Affine::identity();
        inf_translation.translation[1] = f64::INFINITY;
        let err = pose_of(&inf_translation, 0).expect_err("Inf 平移必须拒绝");
        assert!(err.contains("非有限"), "{err}");
    }

    #[test]
    fn scene_without_frame_nodes_is_rejected() {
        let text = r#"{
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"name": "BASE"}]
        }"#;
        let scene = rgx_geom::gltf::import_gltf_nodes_bytes(text.as_bytes(), None).expect("scene");
        let err = frames_from_scene(&scene).expect_err("no frame nodes");
        assert!(err.contains("UF:"), "{err}");
    }
}
