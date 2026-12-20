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

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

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
        if let Err(e) = atomic_write_file(Path::new(out), format!("{text}\n").as_bytes()) {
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

// ---------------------------------------------------------------- 原子落盘

static SCENE_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件路径（时间戳 + pid + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, stamp: u128) -> PathBuf {
    loop {
        let nonce = SCENE_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.tmp-{stamp}-{}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

/// 原子写单个文件：同目录唯一临时文件（`create_new` + 写入全量字节 + `sync_all`）
/// → `rename` 替换目标。
///
/// - 目标不是常规文件（目录/符号链接等）⇒ 先拒，不动任何字节；
/// - 写/同步/发布任一步失败 ⇒ 删掉本次临时文件并**保留旧目标字节**。
///
/// 返回的错误不重复带「写 <dest> 失败：」前缀（调用方统一打印）。
fn atomic_write_file(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_file_with(dest, bytes, |from, to| std::fs::rename(from, to))
}

/// `atomic_write_file` 的可注入版本（测试用：注入 `rename` 失败）。
fn atomic_write_file_with<R>(dest: &Path, bytes: &[u8], mut rename: R) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let file_name = dest
        .file_name()
        .ok_or_else(|| format!("输出路径 {} 没有文件名", dest.display()))?
        .to_string_lossy()
        .into_owned();
    // 预检 ①：父目录必须存在且是目录（不自动创建，与旧行为一致）。
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!("父路径 {} 不是目录", parent.display()));
            }
            Err(e) => {
                return Err(format!("检查父目录 {} 失败：{e}", parent.display()));
            }
        }
    }
    // 预检 ②：目标要么不存在，要么是常规文件（目录等先拒）。
    match std::fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "目标路径 {} 不是常规文件，拒绝覆盖",
                dest.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!("检查目标路径 {} 失败：{e}", dest.display()));
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // ① 同目录唯一临时文件（`create_new` 独占 ⇒ 同名绝不覆盖）。
    let mut tmp = unique_sidecar(dest, &file_name, stamp);
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = unique_sidecar(dest, &file_name, stamp);
            }
            Err(e) => {
                return Err(format!("创建临时文件 {} 失败：{e}", tmp.display()));
            }
        }
    };
    // ② 写入全量字节并 `sync_all`；失败 ⇒ 删临时文件，旧目标原样保留。
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写临时文件 {} 失败：{e}", tmp.display()));
    }
    // ③ 发布：rename 替换目标；失败 ⇒ 删临时文件，旧目标字节原样保留。
    if let Err(e) = rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("发布失败：{e}"));
    }
    Ok(())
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

    static TEST_DIR_NONCE: AtomicU64 = AtomicU64::new(0);

    fn test_dir(tag: &str) -> PathBuf {
        let nonce = TEST_DIR_NONCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "rgx_scene_{tag}_{}_{}-{nonce}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir temp dir");
        dir
    }

    fn dir_entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn assert_only(dir: &Path, expected: &[&str]) {
        let entries = dir_entries(dir);
        let expected: Vec<String> = expected.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(entries, expected, "目录残留/缺项：{entries:?}");
        assert!(
            entries
                .iter()
                .all(|n| !n.contains(".tmp-") && !n.contains(".bak-")),
            "不允许残留临时/备份文件：{entries:?}"
        );
    }

    fn write_scene(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("write scene");
        path
    }

    #[test]
    fn atomic_write_replaces_existing_and_leaves_no_temp_file() {
        let dir = test_dir("atomic_ok");
        let dest = dir.join("frames.json");
        std::fs::write(&dest, b"old bytes").expect("seed");

        atomic_write_file(&dest, b"new bytes\n").expect("write must succeed");
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "new bytes\n");
        assert_only(&dir, &["frames.json"]);

        // 二次成功替换：旧字节被换掉且仍无任何残留。
        atomic_write_file(&dest, b"newer bytes\n").expect("second write must succeed");
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "newer bytes\n"
        );
        assert_only(&dir, &["frames.json"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_publish_failure_keeps_old_bytes_and_cleans_temp() {
        let dir = test_dir("atomic_fail");
        let dest = dir.join("frames.json");
        std::fs::write(&dest, b"old frames bytes").expect("seed");

        let err = atomic_write_file_with(&dest, b"new frames bytes", |_from, _to| {
            Err(std::io::Error::other("injected publish failure"))
        })
        .expect_err("发布失败必须报错");
        assert!(err.contains("发布失败"), "{err}");
        assert_eq!(
            std::fs::read(&dest).expect("read"),
            b"old frames bytes",
            "发布失败时旧目标字节必须原样保留"
        );
        assert_only(&dir, &["frames.json"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_refuses_a_directory_target() {
        let dir = test_dir("atomic_dir");
        let dest = dir.join("frames.json");
        std::fs::create_dir_all(&dest).expect("mkdir target");
        // 目录里放一个哨兵文件，确认拒绝时不改目录内容。
        std::fs::write(dest.join("keep.txt"), b"keep").expect("seed sentinel");

        let err = atomic_write_file(&dest, b"new frames bytes").expect_err("目录目标必须拒");
        assert!(err.contains("不是常规文件"), "{err}");
        assert!(dest.is_dir(), "目录目标必须原样保留");
        assert_only(&dir, &["frames.json"]);
        assert_only(&dest, &["keep.txt"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_scenes_fail_without_touching_existing_out_file() {
        let dir = test_dir("invalid_no_write");
        let old = b"existing old frames table\n";
        let out = dir.join("existing_old.json");
        std::fs::write(&out, old).expect("seed old");

        // 重复帧名：FAIL exit 1。
        let dup_scene = write_scene(
            &dir,
            "dup.gltf",
            r#"{
                "asset": {"version": "2.0"},
                "scene": 0,
                "scenes": [{"nodes": [0, 1]}],
                "nodes": [
                    {"name": "UF:JIG01", "translation": [1.0, 0.0, 0.0]},
                    {"name": "UF:JIG01", "translation": [2.0, 0.0, 0.0]}
                ]
            }"#,
        );
        let out_str = out.to_str().expect("utf8");
        let code = run(&[
            "--scene",
            dup_scene.to_str().expect("utf8"),
            "--out",
            out_str,
        ]);
        assert_eq!(code, ExitCode::from(1), "重复帧名必须 FAIL exit 1");
        assert_eq!(std::fs::read(&out).expect("read old"), old);
        assert_only(&dir, &["dup.gltf", "existing_old.json"]);

        // 累积平移溢出成 Inf（非有限）：FAIL exit 1。
        let inf_scene = write_scene(
            &dir,
            "nonfinite.gltf",
            r#"{
                "asset": {"version": "2.0"},
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [
                    {"name": "UF:OVERFLOW", "translation": [1e308, 0.0, 0.0],
                     "children": [1]},
                    {"name": "UF:OVERFLOW_CHILD", "translation": [1e308, 0.0, 0.0]}
                ]
            }"#,
        );
        let code = run(&[
            "--scene",
            inf_scene.to_str().expect("utf8"),
            "--out",
            out_str,
        ]);
        assert_eq!(code, ExitCode::from(1), "非有限变换必须 FAIL exit 1");
        assert_eq!(std::fs::read(&out).expect("read old"), old);
        assert_only(&dir, &["dup.gltf", "existing_old.json", "nonfinite.gltf"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_out_to_directory_fails_and_directory_is_unchanged() {
        let dir = test_dir("run_out_dir");
        let scene = write_scene(
            &dir,
            "ok.gltf",
            r#"{
                "asset": {"version": "2.0"},
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{"name": "UF:JIG01", "translation": [1.0, 0.0, 0.0]}]
            }"#,
        );
        let out_dir = dir.join("frames.json");
        std::fs::create_dir_all(&out_dir).expect("mkdir out");

        let code = run(&[
            "--scene",
            scene.to_str().expect("utf8"),
            "--out",
            out_dir.to_str().expect("utf8"),
        ]);
        assert_eq!(code, ExitCode::from(1), "--out 指向目录必须失败");
        assert!(out_dir.is_dir(), "目录目标必须原样保留");
        assert_only(&dir, &["frames.json", "ok.gltf"]);
        assert_only(&out_dir, &[]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_out_writes_successfully_without_leftover_temp() {
        let dir = test_dir("run_out_ok");
        let scene = write_scene(
            &dir,
            "ok.gltf",
            r#"{
                "asset": {"version": "2.0"},
                "scene": 0,
                "scenes": [{"nodes": [0]}],
                "nodes": [{"name": "UF:JIG01", "translation": [1.0, 2.0, 3.0]}]
            }"#,
        );
        let out = dir.join("frames.json");
        let out_str = out.to_str().expect("utf8");
        let code = run(&[
            "--scene",
            scene.to_str().expect("utf8"),
            "--out",
            out_str,
            "--json",
        ]);
        assert_eq!(code, ExitCode::SUCCESS);
        let text = std::fs::read_to_string(&out).expect("read out");
        let doc: serde_json::Value = serde_json::from_str(&text).expect("out json");
        assert_eq!(doc["schema"], "rgx/g24-frames/v0.1");
        assert_eq!(doc["frames"][0]["name"], "JIG01");
        assert_eq!(doc["frames"][0]["xyzwpr"][0], 1.0);
        assert!(text.ends_with('\n'), "写出格式保持 pretty + 结尾换行");
        assert_only(&dir, &["frames.json", "ok.gltf"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
