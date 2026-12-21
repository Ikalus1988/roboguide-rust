//! 机器人模型 + 连杆网格来源。
//!
//! 两条真实约束决定了这里的形状：
//!
//! 1. **厂商 CAD 读不了**：ROBOGUIDE 的 `*.csb` 是 FANUC 私有格式，厂商连杆网格属版权
//!    数据、按仓规永不入库 ⇒ 界面必须能「从本地路径导入 STL/OBJ」，而仓里只放
//!    **程序生成的占位几何**（[`placeholder_links`]，零文件依赖）。
//! 2. **网格挂在节本地坐标系**：`rgx-kin` 的 `Chain::frames[i]` 是第 i 节的世界位姿，
//!    `rgx-geom` 的 `LinkMesh { link_index, mesh, local }` 就是那份绑定口径（按节号，不按名字猜）。
//!    所以导入网格的顶点按**该节本地系**解释；CAD 导出常带整体偏移，批量导入走 rig JSON。

use std::path::Path;

use rgx_geom::rig::LinkMesh;
use rgx_geom::{ImportOptions, TriMesh, import_path};
use rgx_kin::model::{RobotModel, parse_robot_def};
use rgx_kin::pose;

/// 一台可用于工作台的模型：def 链 + 每节的网格。
pub struct StudioModel {
    /// `rgx-kin` 的 def 链（关节数、零位摆放都从它来）。
    pub model: RobotModel,
    /// 模型来自哪个 `.def`（`.ls` 走 `rgx` 子进程时要把它传给 `--model`）。
    pub def_path: Option<std::path::PathBuf>,
    /// 每节一块网格（按 `link_index` 升序）。
    pub links: Vec<LinkMesh>,
    /// 必须让用户看见的说明（平行连杆未建模、导入丢弃了多少退化面……）。
    pub notes: Vec<String>,
}

impl StudioModel {
    /// 从 `.def` 读一台机器人，并铺上程序生成的占位几何。
    pub fn from_def(path: &Path) -> Result<StudioModel, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("读不到 {}: {e}", path.display()))?;
        let model = parse_robot_def(&text)
            .map_err(|e| format!("{} 不是可用的 def：{e}", path.display()))?;
        let mut notes = Vec::new();
        if model.has_parallel_link() {
            notes.push(
                "该模型含平行连杆：FK 需要四杆曲柄向量（LowerArmOffset），缺它时 FK 会报错，本程序不猜"
                    .to_string(),
            );
        }
        if model.joint_count() != 6 {
            notes.push(format!(
                "该模型 {} 轴：本版回放只驱动 6 轴机型（traj.jsonl 的关节表示是 6 值）",
                model.joint_count()
            ));
        }
        notes
            .push("连杆几何 = 程序生成的占位棱柱（非厂商 CAD），可用 STL/OBJ 按节替换".to_string());
        let links = placeholder_links(&model);
        Ok(StudioModel {
            model,
            def_path: Some(path.to_path_buf()),
            links,
            notes,
        })
    }

    /// 关节数。
    pub fn joint_count(&self) -> usize {
        self.model.joint_count()
    }

    /// 每节名字。
    pub fn link_names(&self) -> Vec<String> {
        self.model.links.iter().map(|l| l.name.clone()).collect()
    }

    /// 该节当前有多少三角面（0 = 没有网格）。
    pub fn mesh_triangle_count(&self, link_index: usize) -> usize {
        self.links
            .iter()
            .find(|l| l.link_index == link_index)
            .map(|l| l.mesh.triangle_count())
            .unwrap_or(0)
    }

    /// 用导入的网格替换某一节的几何。
    pub fn set_link_mesh(&mut self, link_index: usize, mesh: TriMesh) -> Result<(), String> {
        if link_index >= self.model.links.len() {
            return Err(format!(
                "没有第 {link_index} 节（该模型 {} 节，下标 0..{}）",
                self.model.links.len(),
                self.model.links.len().saturating_sub(1)
            ));
        }
        if let Some(l) = self.links.iter_mut().find(|l| l.link_index == link_index) {
            l.mesh = mesh;
        } else {
            self.links.push(LinkMesh::at_link(link_index, mesh));
            self.links.sort_by_key(|l| l.link_index);
        }
        Ok(())
    }

    /// 恢复成程序生成的占位几何。
    pub fn reset_placeholder(&mut self) {
        self.links = placeholder_links(&self.model);
    }

    /// 一次载入多节网格：
    /// `{"links":[{"link_index":N,"mesh":{"triangle_soup":[[[x,y,z],…],…]}}]}`。
    ///
    /// 这个格式就是仓内夹具 `tests/fixtures/rig_synth_*.json` 的格式（不另造一套）。
    ///
    /// **单位**：逐节走 [`rgx_geom::normalize_suspected_metre`] 启发式（仅包围盒
    /// 最长边 < 5 mm 判疑似米制并 ×1000，正常 mm 网格零改动）；每节换算说明随
    /// 返回值第二项带出，调用方必须让用户看见。
    /// 返回 `(应用节数, 单位换算说明列表)`。
    ///
    /// **原子性**：先预解析并校验全部 link（对象/索引唯一且在范围内/网格与单位换算
    /// 成功），全部通过后才统一替换网格并追加 notes；任一步失败返回 Err，现有
    /// `links` 与 `notes` 保持调用前原样。
    pub fn load_rig_json(&mut self, path: &Path) -> Result<(usize, Vec<String>), String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("读不到 {}: {e}", path.display()))?;
        let doc: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| format!("{} 不是 JSON：{e}", path.display()))?;
        if !doc.is_object() {
            return Err(format!("{} 顶层必须是对象", path.display()));
        }
        let list = doc
            .get("links")
            .and_then(|l| l.as_array())
            .ok_or_else(|| format!("{} 缺 'links' 数组", path.display()))?;
        if list.is_empty() {
            return Err(format!("{} 里没有可用的 links", path.display()));
        }
        let mut pending: Vec<(usize, TriMesh)> = Vec::with_capacity(list.len());
        let mut seen: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut skipped = 0usize;
        let mut unit_notes: Vec<String> = Vec::new();
        for (i, item) in list.iter().enumerate() {
            if !item.is_object() {
                return Err(format!("{}: links[{i}] 必须是对象", path.display()));
            }
            let link_index = item
                .get("link_index")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| {
                    format!(
                        "{}: links[{i}].link_index 缺失或不是非负整数",
                        path.display()
                    )
                })? as usize;
            if !seen.insert(link_index) {
                return Err(format!(
                    "{}: links[{i}] 重复 link_index {link_index}",
                    path.display()
                ));
            }
            if link_index >= self.model.links.len() {
                return Err(format!(
                    "{}: links[{i}].link_index={link_index} 越界（模型只有 {} 节）",
                    path.display(),
                    self.model.links.len()
                ));
            }
            let mesh_obj = item
                .get("mesh")
                .ok_or_else(|| format!("{}: links[{link_index}] 缺 'mesh'", path.display()))?;
            if !mesh_obj.is_object() {
                return Err(format!(
                    "{}: links[{link_index}] 的 'mesh' 必须是对象",
                    path.display()
                ));
            }
            let (mesh, dropped) = soup_to_mesh(mesh_obj)
                .map_err(|e| format!("{}: links[{link_index}] {e}", path.display()))?;
            skipped += dropped;
            let (mesh, converted_extent) =
                rgx_geom::normalize_suspected_metre(mesh).map_err(|e| {
                    format!(
                        "{}: links[{link_index}] 单位换算后网格非法：{e}",
                        path.display()
                    )
                })?;
            if let Some(extent) = converted_extent {
                unit_notes.push(format!(
                    "第 {link_index} 节：检测到疑似米制网格（包围盒最长边 {extent} < 5，mm 口径），已 ×1000 转毫米"
                ));
            }
            pending.push((link_index, mesh));
        }
        // 全部 link 预解析/校验成功后才提交，失败时不改动现有模型与 notes。
        pending.sort_by_key(|(link_index, _)| *link_index);
        let applied = pending.len();
        for (link_index, mesh) in pending {
            self.set_link_mesh(link_index, mesh)?;
        }
        if skipped > 0 {
            self.notes
                .push(format!("rig JSON 里丢弃了 {skipped} 个零面积三角形"));
        }
        for n in &unit_notes {
            self.notes.push(n.clone());
        }
        Ok((applied, unit_notes))
    }
}

/// 导入 STL / OBJ（mm 约定；疑似米制的网格按 `rgx-geom` 启发式 ×1000 并给出说明）。
///
/// - 单位启发式：仅当包围盒最长边 < 5（mm 口径）判疑似米制并 ×1000；正常 mm 网格
///   零改动（ROS/URDF/ROS-Industrial STL 顶点惯例是米，而本仓几何约定是毫米）。
/// - 返回 `(网格, 被丢掉的退化三角形数, 单位换算说明)`：丢弃数量必须让调用方看见；
///   换算说明非空时调用方也必须让用户看见。
pub fn import_mesh(path: &Path) -> Result<(TriMesh, usize, Option<String>), String> {
    let opts = ImportOptions {
        weld_tolerance: Some(1e-6),
        drop_degenerate: true,
    };
    let imported =
        import_path(path, &opts).map_err(|e| format!("{} 导入失败：{e}", path.display()))?;
    let (mesh, converted_extent) = rgx_geom::normalize_suspected_metre(imported.mesh)
        .map_err(|e| format!("{} 单位换算后网格非法：{e}", path.display()))?;
    let unit_note = converted_extent.map(|extent| {
        format!("检测到疑似米制网格（包围盒最长边 {extent} < 5，mm 口径），已 ×1000 转毫米")
    });
    Ok((mesh, imported.dropped_degenerate, unit_note))
}

/// `{"triangle_soup":[[[x,y,z],[x,y,z],[x,y,z]], …]}` → `TriMesh`。
///
/// 每个三角形拿三个独立顶点（不合并）；零面积的先丢并计数 —— `TriMesh::new` 会拒绝
/// 退化输入，所以必须自己过滤，不能让它静默失败。
fn soup_to_mesh(mesh_obj: &serde_json::Value) -> Result<(TriMesh, usize), String> {
    let soup = mesh_obj
        .get("triangle_soup")
        .and_then(|s| s.as_array())
        .ok_or("mesh 需要 'triangle_soup'")?;
    let mut verts: Vec<[f64; 3]> = Vec::with_capacity(soup.len() * 3);
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(soup.len());
    let mut skipped = 0usize;
    for (i, tri) in soup.iter().enumerate() {
        let t = tri
            .as_array()
            .ok_or_else(|| format!("triangle_soup[{i}] 必须是 3 个点"))?;
        if t.len() != 3 {
            return Err(format!(
                "triangle_soup[{i}] 必须是 3 个点，实得 {}",
                t.len()
            ));
        }
        let mut pts = [[0.0f64; 3]; 3];
        for (k, v) in t.iter().enumerate() {
            let arr = v
                .as_array()
                .ok_or_else(|| format!("triangle_soup[{i}][{k}] 必须是 [x,y,z]"))?;
            if arr.len() != 3 {
                return Err(format!("triangle_soup[{i}][{k}] 必须是 [x,y,z]"));
            }
            for (a, x) in arr.iter().enumerate() {
                pts[k][a] = x
                    .as_f64()
                    .ok_or_else(|| format!("triangle_soup[{i}][{k}][{a}] 不是数字"))?;
            }
        }
        let area2 = triangle_area2(pts);
        if area2 == 0.0 || !area2.is_finite() {
            skipped += 1;
            continue;
        }
        let base = verts.len() as u32;
        verts.extend_from_slice(&pts);
        tris.push([base, base + 1, base + 2]);
    }
    if tris.is_empty() {
        return Err("triangle_soup 里没有合法三角形".to_string());
    }
    let mesh = TriMesh::new(verts, tris).map_err(|e| format!("网格非法：{e}"))?;
    Ok((mesh, skipped))
}

fn triangle_area2(p: [[f64; 3]; 3]) -> f64 {
    let u = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
    let v = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
    let c = cross(u, v);
    c[0] * c[0] + c[1] * c[1] + c[2] * c[2]
}

/// 程序生成的占位臂：每节一根从本节原点指向下一节零位原点的棱柱。
///
/// 为什么按「零位放置之差」算长度：def 给的每节 `ToZeroMul` 是**基座系零位绝对摆放**
/// （`rgx-kin/fk.rs` 头注释的口径），所以「下一节原点在本节本地系里的位置」=
/// `Z_i^-1 · Z_{i+1}` 的平移部分。这样占位几何在零位时就是一条连续的手臂，
/// 转关节时网格跟着该节 FK 帧一起动 —— 不需要任何额外拟合。
pub fn placeholder_links(model: &RobotModel) -> Vec<LinkMesh> {
    let zeros: Vec<pose::Mat4> = model.links.iter().map(|l| l.zero_placement()).collect();
    let mut out = Vec::with_capacity(model.links.len());
    for (i, _link) in model.links.iter().enumerate() {
        let z_inv = pose::inverse_rigid(&zeros[i]);
        let (end, len) = match zeros.get(i + 1) {
            Some(next) => {
                let local = pose::mat4_mul(z_inv, *next);
                let t = pose::translation(&local);
                (t, norm(t))
            }
            None => ([0.0, 0.0, 120.0], 120.0),
        };
        // 两节原点几乎重合（腕部共轴）：给一个短桩，免得画出一个零长面
        let (end, radius) = if len < 1.0 {
            ([0.0, 0.0, 90.0], 26.0)
        } else {
            (end, (0.20 * len).clamp(18.0, 62.0))
        };
        out.push(LinkMesh::at_link(i, prism(end, radius, 12)));
    }
    out
}

/// 从原点沿 `end` 方向长 `|end|` 的棱柱（圆柱近似），两端封盖。
fn prism(end: [f64; 3], radius: f64, segments: usize) -> TriMesh {
    let seg = segments.max(3);
    let len = norm(end);
    let d = if len > 0.0 {
        [end[0] / len, end[1] / len, end[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    };
    // 任选一个与 d 不平行的参考轴，叉出正交基 (u, v)
    let helper = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalize(cross(d, helper));
    let v = normalize(cross(d, u));

    let mut verts: Vec<[f64; 3]> = Vec::with_capacity(seg * 2 + 2);
    for k in 0..seg {
        let th = std::f64::consts::TAU * (k as f64) / (seg as f64);
        let (c, s) = (th.cos(), th.sin());
        for base in [0.0f64, 1.0] {
            verts.push([
                radius * (c * u[0] + s * v[0]) + base * end[0],
                radius * (c * u[1] + s * v[1]) + base * end[1],
                radius * (c * u[2] + s * v[2]) + base * end[2],
            ]);
        }
    }
    let cap0 = verts.len() as u32;
    verts.push([0.0, 0.0, 0.0]);
    let cap1 = verts.len() as u32;
    verts.push(end);

    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(seg * 4);
    for k in 0..seg {
        let k2 = (k + 1) % seg;
        let a = (2 * k) as u32;
        let b = (2 * k + 1) as u32;
        let c = (2 * k2 + 1) as u32;
        let e = (2 * k2) as u32;
        tris.push([a, e, c]);
        tris.push([a, c, b]);
        tris.push([cap0, e, a]);
        tris.push([cap1, b, c]);
    }
    TriMesh::new(verts, tris).unwrap_or_else(|_| tetra_mesh(end))
}

/// 四面体兜底几何：任何方向都非退化（棱柱若因极端比例被拒，不会 panic）。
fn tetra_mesh(end: [f64; 3]) -> TriMesh {
    let r = 20.0;
    let len = norm(end);
    let d = if len > 0.0 {
        [end[0] / len, end[1] / len, end[2] / len]
    } else {
        [0.0, 0.0, 1.0]
    };
    let helper = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalize(cross(d, helper));
    let v = normalize(cross(d, u));
    let verts = vec![
        [0.0, 0.0, 0.0],
        end,
        [end[0] + u[0] * r, end[1] + u[1] * r, end[2] + u[2] * r],
        [end[0] + v[0] * r, end[1] + v[1] * r, end[2] + v[2] * r],
    ];
    let tris = vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];
    TriMesh::new(verts, tris).expect("四面体网格必然合法")
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let n = norm(v);
    if n <= 0.0 || !n.is_finite() {
        [0.0, 0.0, 1.0]
    } else {
        [v[0] / n, v[1] / n, v[2] / n]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
    }

    #[test]
    fn loads_synth_def_and_builds_placeholder_rig() {
        let m = StudioModel::from_def(&fixtures().join("synth6-3d.def"))
            .expect("仓内合成 def 必须能解析");
        assert_eq!(m.joint_count(), 6, "synth6 应该正好 6 轴");
        assert_eq!(m.links.len(), m.model.links.len(), "每节都该有占位几何");
        let tris: usize = m.links.iter().map(|l| l.mesh.triangle_count()).sum();
        assert!(tris > 100, "占位臂三角形太少：{tris}");
        for l in &m.links {
            assert!(l.mesh.triangle_count() > 0, "第 {} 节没有面", l.link_index);
        }
    }

    #[test]
    fn rig_json_overrides_one_link_and_rejects_bad_index() {
        let mut m = StudioModel::from_def(&fixtures().join("synth6-3d.def")).unwrap();
        let before = m.mesh_triangle_count(1);
        let (applied, unit_notes) = m
            .load_rig_json(&fixtures().join("rig_synth_clear.json"))
            .expect("rig 夹具必须能读");
        assert!(applied >= 2, "夹具里有两节网格，实得 {applied}");
        assert!(
            unit_notes.is_empty(),
            "40mm 网格是正常毫米制，不该触发换算：{unit_notes:?}"
        );
        assert_eq!(
            m.mesh_triangle_count(1),
            12,
            "替换后第 1 节应是 12 个三角面"
        );
        assert_ne!(before, 12, "替换前后应当不同");
        assert!(
            m.set_link_mesh(999, tetra_mesh([0.0, 0.0, 10.0])).is_err(),
            "不存在的节必须报错"
        );
    }

    fn temp_file(name: &str, content: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("rgx-issue89-{}-{name}", std::process::id()));
        std::fs::write(&p, content).expect("write temp test file");
        p
    }

    fn ascii_stl_triangle(extent: f64) -> String {
        format!(
            "solid synth\nfacet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex {extent} 0 0\n  vertex 0 {extent} 0\n endloop\nendfacet\nendsolid synth\n"
        )
    }

    #[test]
    fn import_mesh_scales_suspected_metre_stl_and_keeps_mm_untouched() {
        let m_path = temp_file("metre.stl", &ascii_stl_triangle(0.4));
        let mm_path = temp_file("mm.stl", &ascii_stl_triangle(400.0));
        let (m_mesh, m_dropped, m_note) = import_mesh(&m_path).expect("metre stl");
        let (mm_mesh, mm_dropped, mm_note) = import_mesh(&mm_path).expect("mm stl");
        let _ = std::fs::remove_file(&m_path);
        let _ = std::fs::remove_file(&mm_path);
        assert_eq!(m_dropped, 0);
        assert_eq!(mm_dropped, 0);
        let m_extent = rgx_geom::mesh_bbox_max_extent(&m_mesh);
        assert!(
            (m_extent - 400.0).abs() < 1e-6,
            "0.4m must become 400mm: {m_extent}"
        );
        let note = m_note.expect("metre STL must emit unit note");
        assert!(
            note.contains("疑似米制") && note.contains("×1000"),
            "{note}"
        );
        let mm_extent = rgx_geom::mesh_bbox_max_extent(&mm_mesh);
        assert!((mm_extent - 400.0).abs() < 1e-6);
        assert!(
            mm_note.is_none(),
            "mm STL must not be converted: {mm_note:?}"
        );
    }

    #[test]
    fn load_rig_json_scales_only_suspected_metre_links_and_reports_note() {
        let mut m = StudioModel::from_def(&fixtures().join("synth6-3d.def")).unwrap();
        let metre_soup = r#"{"links":[
            {"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[0.4,0,0],[0,0.5,0]]]}},
            {"link_index":2,"mesh":{"triangle_soup":[[[0,0,0],[40,0,0],[0,60,0]]]}}
        ]}"#;
        let p = temp_file("rig_mixed.json", metre_soup);
        let (applied, notes) = m.load_rig_json(&p).expect("mixed rig");
        let _ = std::fs::remove_file(&p);
        assert_eq!(applied, 2);
        assert_eq!(
            notes.len(),
            1,
            "only metre link should report a note: {notes:?}"
        );
        assert!(
            notes[0].contains("第 1 节") && notes[0].contains("×1000"),
            "{notes:?}"
        );
        let l1 = m.links.iter().find(|l| l.link_index == 1).unwrap();
        let l2 = m.links.iter().find(|l| l.link_index == 2).unwrap();
        assert!((rgx_geom::mesh_bbox_max_extent(&l1.mesh) - 500.0).abs() < 1e-6);
        assert!((rgx_geom::mesh_bbox_max_extent(&l2.mesh) - 60.0).abs() < 1e-6);
    }
}
