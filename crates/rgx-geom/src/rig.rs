//! 机器人本体几何装配：连杆网格 ↔ 关节绑定，做**本体自碰撞**。
//!
//! ## 为什么要这一层
//!
//! [`crate::import`] 解决了「网格从哪来」（STL/OBJ），[`crate::collide`] 解决了「两个网格怎么判」。
//! 缺的是中间那一环：一块网格属于哪一节连杆、在第几号关节的坐标系里。有了它，
//! 每一次 FK 出来的 `Chain.frames` 就能把每块网格摆到世界系，然后两两判干涉。
//!
//! ## 口径
//!
//! - `links[i]` 的网格挂在 **`Chain.frames[i]`** 上（`rgx-kin` 的节序号，含 LinkBase 与
//!   FacePlate）——这是唯一的绑定口径，不做名字猜测。
//! - **相邻节默认不判**（关节两端本来就接触，判了永远红）；`check_adjacent` 可显式打开自查。
//! - 结果按「节序号对」去重汇总，附第一次撞上的采样序号与接触对数，便于回查。
//! - 网格缺失的节直接跳过，并在 [`SelfCollisionReport::missing_links`] 里点名
//!   （「没做」和「没撞」必须能区分开）。
//!
//! ## 「看得到机器人动」这条链
//!
//! 1. 网格与绑定：`crate::gltf::bind_gltf_scene` 把 glTF 节点烘成 [`LinkMesh`]
//!    （网格进连杆坐标系，`local` 为单位阵）；STL/OBJ 则用 [`LinkMesh::with_local`]
//!    显式给本地摆放。
//! 2. 关节角 → 帧：由 `rgx-kin` 算（本库不依赖它，也不需要依赖）。
//! 3. 帧 → 世界顶点：[`place_links`] / [`RobotMesh::place`]，产出 [`Placement`]，
//!    每节一块 `PlacedLink { world, vertices }`，顶点可直接上传 GPU。
//!
//! 还有一条更短的路：模型本身的节点层级就是连杆链时，用 `crate::gltf::GltfRig`
//! 把**关节角直接**变成各节点世界变换与顶点（`place_all` / `place_bound`），
//! 不经过 `rgx-kin` 的帧——两条路算的不是同一个量：这里是**场景图关节**，
//! 那里是机器人 FK 帧。选哪条取决于模型有没有把连杆链写成节点层级。
//!
//! 这条链上**没有任何一环需要非刚体变换**：glTF 的 `scale` 在绑定时就烘进顶点（见
//! `crate::gltf::GltfScene::node_mesh`），所以这里的 `world` 始终是 [`Transform`]。

use std::collections::BTreeMap;

use crate::bvh::Bvh;
use crate::collide::{Interference, PlacedMesh, interference};
use crate::mesh::TriMesh;
use crate::transform::Transform;
use crate::{GeomError, Triangle};

/// 一块挂在某节上的网格。
pub struct LinkMesh {
    /// 节序号（对应 `rgx_kin::fk::Chain::frames` 的下标）。
    pub link_index: usize,
    /// 网格（导入或合成）。
    pub mesh: TriMesh,
    /// 网格在**该节本地坐标系**里的摆放（例如 CAD 导出时的偏移/缩放）。
    pub local: Transform,
}

impl LinkMesh {
    /// 直接挂在节坐标系原点上。
    pub fn at_link(link_index: usize, mesh: TriMesh) -> LinkMesh {
        LinkMesh {
            link_index,
            mesh,
            local: Transform::identity(),
        }
    }

    /// 带本地摆放（导出时常带平移）。
    pub fn with_local(link_index: usize, mesh: TriMesh, local: Transform) -> LinkMesh {
        LinkMesh {
            link_index,
            mesh,
            local,
        }
    }
}

/// 一次自碰撞检查的选项。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelfCollisionOptions {
    /// 净空（mm）：最小距离 < gap 也算干涉。
    pub gap: f64,
    /// 是否也查相邻节（默认否，见模块注释）。
    pub check_adjacent: bool,
}

impl Default for SelfCollisionOptions {
    fn default() -> Self {
        SelfCollisionOptions {
            gap: 0.0,
            check_adjacent: false,
        }
    }
}

/// 某一对节之间的干涉记录。
#[derive(Debug, Clone, PartialEq)]
pub struct LinkPairHit {
    pub a_link: usize,
    pub b_link: usize,
    /// 该对在多少个采样上撞过。
    pub samples: usize,
    /// 第一次撞上的采样下标。
    pub first_sample: usize,
    /// 第一次撞上时的接触（表面碰撞对数或包含探针）。
    pub first_kind: String,
}

/// 自碰撞报告。
#[derive(Debug, Clone, PartialEq)]
pub struct SelfCollisionReport {
    pub samples: usize,
    /// 帧数量不足以覆盖某个连杆的次数（「没算」要和「没撞」分开）。
    pub frames_missing_link: usize,
    pub pairs_checked: usize,
    pub hits: Vec<LinkPairHit>,
    /// 有网格的节序号（升序）。
    pub links_with_mesh: Vec<usize>,
    /// `Chain.frames` 里存在但没有网格的节序号（「没做」要说清）。
    pub missing_links: Vec<usize>,
}

impl SelfCollisionReport {
    /// 是否无干涉。
    pub fn is_clear(&self) -> bool {
        self.hits.is_empty()
    }
}

/// 用一串 JSON 字符串（`[{"link_index":..,"vertices":[[..]],"triangles":[[i,j,k]]}, ...]`）
/// 不方便，这里给**代码侧**构造 API；脚手架（`rgx plan --robot-mesh`）用 JSON。
pub struct RobotMesh {
    pub links: Vec<LinkMesh>,
    bvhs: Vec<Bvh>,
}

impl RobotMesh {
    /// 构造（顺带为每块网格建 BVH；网格数量少，构建代价可接受）。
    pub fn new(links: Vec<LinkMesh>) -> RobotMesh {
        let bvhs = links.iter().map(|l| Bvh::build(&l.mesh)).collect();
        RobotMesh { links, bvhs }
    }

    /// 单帧摆放（窗口/渲染路径：不建 BVH、只算世界变换与世界系顶点）。
    pub fn place(&self, frames: &[[[f64; 4]; 4]]) -> Result<Placement, GeomError> {
        place_links(&self.links, frames)
    }

    /// 在一串采样的**逐节帧**下做自碰撞。
    ///
    /// `chains[s]` = 第 `s` 个采样的 `rgx_kin::fk::Chain::frames`（每个元素是一节的
    /// 世界位姿）。每个连杆用自己的 `link_index` 去取帧；帧不够长的节跳过并计入
    /// `frames_missing_link`。
    pub fn check(
        &self,
        chains: &[Vec<[[f64; 4]; 4]>],
        options: SelfCollisionOptions,
    ) -> Result<SelfCollisionReport, GeomError> {
        let mut hits: BTreeMap<(usize, usize), LinkPairHit> = BTreeMap::new();
        let mut pairs_checked = 0usize;

        let mut frames_missing_link = 0usize;
        for (sample_idx, chain) in chains.iter().enumerate() {
            // 每个连杆用它自己那一节的帧（不是整条链共用一个变换）。
            let mut placed: Vec<(usize, PlacedMesh<'_>)> = Vec::with_capacity(self.links.len());
            for (link, bvh) in self.links.iter().zip(self.bvhs.iter()) {
                let Some(frame) = chain.get(link.link_index) else {
                    frames_missing_link += 1;
                    continue;
                };
                let world = frame_to_transform(frame)?;
                let xf = world.compose(&link.local);
                placed.push((link.link_index, PlacedMesh::new(&link.mesh, bvh, xf)));
            }

            for i in 0..placed.len() {
                for j in (i + 1)..placed.len() {
                    let (ai, a) = &placed[i];
                    let (bi, b) = &placed[j];
                    if !options.check_adjacent && adjacent(*ai, *bi) {
                        continue;
                    }
                    pairs_checked += 1;
                    let verdict = interference(a, b, options.gap)?;
                    let kind = match verdict {
                        Interference::None => continue,
                        Interference::Surface(pairs) => format!("Surface({})", pairs.len()),
                        Interference::Containment { probe } => format!(
                            "Containment(probe=({:.1}, {:.1}, {:.1}))",
                            probe[0], probe[1], probe[2]
                        ),
                    };
                    let key = if ai <= bi { (*ai, *bi) } else { (*bi, *ai) };
                    hits.entry(key)
                        .and_modify(|h| h.samples += 1)
                        .or_insert(LinkPairHit {
                            a_link: key.0,
                            b_link: key.1,
                            samples: 1,
                            first_sample: sample_idx,
                            first_kind: kind.clone(),
                        });
                }
            }
        }

        let mut links_with_mesh: Vec<usize> = self.links.iter().map(|l| l.link_index).collect();
        links_with_mesh.sort_unstable();
        links_with_mesh.dedup();
        let max_link = links_with_mesh.iter().copied().max().unwrap_or(0);
        let missing_links = (0..=max_link)
            .filter(|i| !links_with_mesh.contains(i))
            .collect();

        Ok(SelfCollisionReport {
            samples: chains.len(),
            frames_missing_link,
            pairs_checked,
            hits: hits.into_values().collect(),
            links_with_mesh,
            missing_links,
        })
    }
}

/// 一个连杆在给定 FK 帧下的**世界摆放**（窗口/渲染要用它：网格顶点直接可上传 GPU）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLink {
    /// 节序号（`rgx_kin::fk::Chain::frames` 下标）。
    pub link_index: usize,
    /// `world = FK 帧 ∘ LinkMesh.local`。
    pub world: Transform,
    /// 世界系顶点（已施加 `world`；顺序与网格顶点表一致）。
    pub vertices: Vec<[f64; 3]>,
}

impl PlacedLink {
    /// 世界系顶点转 `f32`（渲染管线惯例）。
    pub fn vertices_f32(&self) -> Vec<[f32; 3]> {
        self.vertices
            .iter()
            .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
            .collect()
    }
}

/// 一次摆放的结果（含「有几节因为帧不够而没摆放」——「没算」要和「算了」分开）。
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    /// 成功摆放的连杆（顺序与 `links` 一致）。
    pub links: Vec<PlacedLink>,
    /// 帧不足以覆盖某个连杆的次数。
    pub frames_missing_link: usize,
}

/// 用一串 `rgx-kin` 帧摆放连杆（不建 BVH 的轻量路径：窗口每帧都要摆，别为它造 BVH）。
///
/// 这是任务 B 的「变换应用」半边：关节角 → FK 帧 由 `rgx-kin` 算（`rgx-kin` 不依赖
/// `rgx-geom`，本库也不反向依赖它），本函数只做 `world = 帧[link_index] ∘ local`。
pub fn place_links(links: &[LinkMesh], frames: &[[[f64; 4]; 4]]) -> Result<Placement, GeomError> {
    let mut placed: Vec<PlacedLink> = Vec::with_capacity(links.len());
    let mut frames_missing_link = 0usize;
    for link in links {
        let Some(frame) = frames.get(link.link_index) else {
            frames_missing_link += 1;
            continue;
        };
        let world = frame_to_transform(frame)?.compose(&link.local);
        let vertices: Vec<[f64; 3]> = link
            .mesh
            .vertices()
            .iter()
            .map(|v| world.apply_point(*v))
            .collect();
        placed.push(PlacedLink {
            link_index: link.link_index,
            world,
            vertices,
        });
    }
    Ok(Placement {
        links: placed,
        frames_missing_link,
    })
}

/// 相邻节：序号相差 1（关节两端本来就接触）。
fn adjacent(a: usize, b: usize) -> bool {
    a.abs_diff(b) == 1
}

/// `[[f64;4];4]`（`rgx-kin` 的行列式口径）→ [`Transform`]。
pub fn frame_to_transform(m: &[[f64; 4]; 4]) -> Result<Transform, GeomError> {
    let rotation = [
        [m[0][0], m[0][1], m[0][2]],
        [m[1][0], m[1][1], m[1][2]],
        [m[2][0], m[2][1], m[2][2]],
    ];
    let translation = [m[0][3], m[1][3], m[2][3]];
    let t = Transform::from_parts(rotation, translation)?;
    Ok(t)
}

/// 从三角形汤 + 节序号造一块连杆网格（脚手架与测试共用）。
pub fn link_from_soup(link_index: usize, tris: &[Triangle]) -> Result<LinkMesh, GeomError> {
    let mut vertices = Vec::with_capacity(tris.len() * 3);
    let mut indices = Vec::with_capacity(tris.len());
    for t in tris {
        let base = vertices.len() as u32;
        for v in t {
            vertices.push(*v);
        }
        indices.push([base, base + 1, base + 2]);
    }
    let mesh = TriMesh::new(vertices, indices)?;
    Ok(LinkMesh::at_link(link_index, mesh))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 盒子的 12 个三角形（合成）。
    fn box_tris(lo: f64, hi: f64) -> Vec<Triangle> {
        let v = [
            [lo, lo, lo],
            [hi, lo, lo],
            [hi, hi, lo],
            [lo, hi, lo],
            [lo, lo, hi],
            [hi, lo, hi],
            [hi, hi, hi],
            [lo, hi, hi],
        ];
        let idx = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [2, 3, 7],
            [2, 7, 6],
            [1, 2, 6],
            [1, 6, 5],
            [0, 4, 7],
            [0, 7, 3],
        ];
        idx.iter().map(|t| [v[t[0]], v[t[1]], v[t[2]]]).collect()
    }

    /// 一个纯平移帧。
    fn frame_at(t: [f64; 3]) -> [[f64; 4]; 4] {
        let mut m = [[0.0f64; 4]; 4];
        m[0][0] = 1.0;
        m[1][1] = 1.0;
        m[2][2] = 1.0;
        m[3][3] = 1.0;
        m[0][3] = t[0];
        m[1][3] = t[1];
        m[2][3] = t[2];
        m
    }

    /// 带旋转的帧（4×4 行主序，与 `rgx-kin` 口径一致）。
    fn frame_with_rotation(rotation: [[f64; 3]; 3], t: [f64; 3]) -> [[f64; 4]; 4] {
        let mut m = [[0.0f64; 4]; 4];
        for (i, row) in m.iter_mut().enumerate().take(3) {
            for (j, cell) in row.iter_mut().enumerate().take(3) {
                *cell = rotation[i][j];
            }
            row[3] = t[i];
        }
        m[3][3] = 1.0;
        m
    }

    /// 一个采样：`link_frames[i]` = 第 i 节的世界帧。
    fn chain(link_frames: &[[f64; 3]]) -> Vec<[[f64; 4]; 4]> {
        link_frames.iter().map(|t| frame_at(*t)).collect()
    }

    fn soup(tris: &[Triangle]) -> TriMesh {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for t in tris {
            let base = vertices.len() as u32;
            for v in t {
                vertices.push(*v);
            }
            indices.push([base, base + 1, base + 2]);
        }
        TriMesh::new(vertices, indices).expect("mesh")
    }

    fn at_origin() -> Vec<[f64; 3]> {
        vec![[0.0; 3]; 4]
    }

    #[test]
    fn same_place_overlaps_but_pushed_apart_is_clear() {
        let overlapping = vec![chain(&at_origin())];
        let hit = RobotMesh::new(vec![
            link_from_soup(1, &box_tris(0.0, 100.0)).expect("a"),
            link_from_soup(3, &box_tris(0.0, 100.0)).expect("b"),
        ])
        .check(&overlapping, SelfCollisionOptions::default())
        .expect("check");
        assert!(!hit.is_clear(), "同位置同尺寸必撞");

        // 第 3 节推开 1000mm ⇒ 不撞
        let sep = vec![chain(&[[0.0; 3], [0.0; 3], [0.0; 3], [1000.0, 0.0, 0.0]])];
        let clear = RobotMesh::new(vec![
            link_from_soup(1, &box_tris(0.0, 100.0)).expect("a"),
            link_from_soup(3, &box_tris(0.0, 100.0)).expect("b"),
        ])
        .check(&sep, SelfCollisionOptions::default())
        .expect("check");
        assert!(clear.is_clear(), "{clear:?}");
    }

    #[test]
    fn overlapping_links_are_reported_with_sample_and_kind() {
        let robot = RobotMesh::new(vec![
            link_from_soup(1, &box_tris(0.0, 100.0)).expect("a"),
            link_from_soup(3, &box_tris(50.0, 150.0)).expect("b"),
        ]);
        let chains: Vec<Vec<[[f64; 4]; 4]>> = (0..3).map(|_| chain(&at_origin())).collect();
        let report = robot
            .check(&chains, SelfCollisionOptions::default())
            .expect("check");
        assert_eq!(report.samples, 3);
        assert_eq!(report.hits.len(), 1);
        let hit = &report.hits[0];
        assert_eq!((hit.a_link, hit.b_link), (1, 3));
        assert_eq!(hit.samples, 3, "三个采样都该撞");
        assert_eq!(hit.first_sample, 0);
        assert!(hit.first_kind.starts_with("Surface"), "{hit:?}");
    }

    #[test]
    fn adjacent_links_are_skipped_by_default_but_checkable() {
        let robot = RobotMesh::new(vec![
            link_from_soup(1, &box_tris(0.0, 100.0)).expect("a"),
            link_from_soup(2, &box_tris(50.0, 150.0)).expect("b"),
        ]);
        let chains = vec![chain(&[[0.0; 3]; 3])];
        assert!(
            robot
                .check(&chains, SelfCollisionOptions::default())
                .expect("check")
                .is_clear(),
            "相邻节默认不判"
        );
        assert!(
            !robot
                .check(
                    &chains,
                    SelfCollisionOptions {
                        check_adjacent: true,
                        ..SelfCollisionOptions::default()
                    }
                )
                .expect("check")
                .is_clear(),
            "显式打开后相邻节也要判"
        );
    }

    #[test]
    fn containment_counts_as_self_collision() {
        let robot = RobotMesh::new(vec![
            link_from_soup(0, &box_tris(0.0, 400.0)).expect("big"),
            link_from_soup(3, &box_tris(150.0, 250.0)).expect("small"),
        ]);
        let report = robot
            .check(&[chain(&at_origin())], SelfCollisionOptions::default())
            .expect("check");
        assert_eq!(report.hits.len(), 1);
        assert!(
            report.hits[0].first_kind.starts_with("Containment"),
            "{:?}",
            report.hits[0]
        );
    }

    #[test]
    fn missing_links_are_reported_not_silently_ignored() {
        let robot = RobotMesh::new(vec![
            link_from_soup(0, &box_tris(0.0, 10.0)).expect("a"),
            link_from_soup(3, &box_tris(500.0, 510.0)).expect("b"),
        ]);
        let report = robot
            .check(&[chain(&at_origin())], SelfCollisionOptions::default())
            .expect("check");
        assert_eq!(report.links_with_mesh, vec![0, 3]);
        assert_eq!(report.missing_links, vec![1, 2]);
        assert_eq!(report.frames_missing_link, 0);
    }

    #[test]
    fn short_frame_chains_are_counted_not_ignored() {
        // 只给 2 个节的帧，但连杆要 0 与 3 ⇒ 3 缺帧，必须计数
        let robot = RobotMesh::new(vec![
            link_from_soup(0, &box_tris(0.0, 10.0)).expect("a"),
            link_from_soup(3, &box_tris(500.0, 510.0)).expect("b"),
        ]);
        let report = robot
            .check(
                &[chain(&[[0.0; 3], [0.0; 3]])],
                SelfCollisionOptions::default(),
            )
            .expect("check");
        assert_eq!(report.frames_missing_link, 1);
    }

    #[test]
    fn gap_turns_near_miss_into_a_hit() {
        let robot = RobotMesh::new(vec![
            link_from_soup(1, &box_tris(0.0, 100.0)).expect("a"),
            link_from_soup(3, &box_tris(100.5, 200.0)).expect("b"),
        ]);
        let chains = vec![chain(&at_origin())];
        assert!(
            robot
                .check(&chains, SelfCollisionOptions::default())
                .expect("check")
                .is_clear()
        );
        assert!(
            !robot
                .check(
                    &chains,
                    SelfCollisionOptions {
                        gap: 1.0,
                        ..SelfCollisionOptions::default()
                    }
                )
                .expect("check")
                .is_clear(),
            "0.5mm < 1mm 净空应判撞"
        );
    }

    #[test]
    fn frame_to_transform_rejects_non_finite() {
        let mut bad = [[0.0f64; 4]; 4];
        bad[0][0] = f64::NAN;
        assert!(frame_to_transform(&bad).is_err());
    }

    #[test]
    fn local_placement_shifts_a_link_within_its_frame() {
        // 同一帧、同尺寸两块：本地摆放把 b 推 1000mm 后不再相撞
        let a = link_from_soup(1, &box_tris(0.0, 100.0)).expect("a");
        let b = LinkMesh::with_local(
            3,
            soup(&box_tris(0.0, 100.0)),
            Transform::from_translation([1000.0, 0.0, 0.0]).expect("t"),
        );
        let robot = RobotMesh::new(vec![a, b]);
        let report = robot
            .check(&[chain(&at_origin())], SelfCollisionOptions::default())
            .expect("check");
        assert!(report.is_clear(), "{report:?}");
    }

    #[test]
    fn place_moves_vertices_with_the_fk_frame() {
        // 任务 B 的可机器判核心：`world = 帧 ∘ local`，顶点跟着世界变换走。
        let links = vec![link_from_soup(1, &box_tris(0.0, 100.0)).expect("link")];
        let identity = place_links(&links, &chain(&[[0.0; 3], [0.0; 3]])).expect("place");
        assert_eq!(identity.frames_missing_link, 0);
        assert_eq!(identity.links.len(), 1);
        assert_eq!(identity.links[0].world, Transform::identity());
        assert_eq!(identity.links[0].vertices, links[0].mesh.vertices());

        // 第 1 节平移 1000mm ⇒ 所有顶点跟着走（不是只有「变换对象」变了）
        let moved = place_links(&links, &chain(&[[0.0; 3], [1000.0, 0.0, 0.0]])).expect("place");
        let world = moved.links[0].world;
        assert_eq!(world.translation, [1000.0, 0.0, 0.0]);
        assert_eq!(
            moved.links[0].vertices.len(),
            links[0].mesh.vertices().len()
        );
        for (p, q) in moved.links[0]
            .vertices
            .iter()
            .zip(links[0].mesh.vertices().iter())
        {
            assert!((p[0] - (q[0] + 1000.0)).abs() < 1e-12, "{p:?} vs {q:?}");
            assert_eq!(p[1], q[1]);
            assert_eq!(p[2], q[2]);
        }
        // f32 通道也要真的能用（渲染惯例）
        let f32_vertices = moved.links[0].vertices_f32();
        assert_eq!(f32_vertices.len(), moved.links[0].vertices.len());
        assert!(f32_vertices.iter().all(|v| v[0] >= 1000.0 - 1e-3));
    }

    #[test]
    fn place_composes_frame_with_link_local() {
        // local 是「网格在该节坐标系里的摆放」，帧是「该节在世界里的位姿」
        let local = Transform::from_translation([0.0, 50.0, 0.0]).expect("t");
        let links = vec![LinkMesh::with_local(0, soup(&box_tris(0.0, 10.0)), local)];
        // 帧：绕 Z 转 90° 后平移到 (100, 0, 0) —— 手工构造，不靠其它模块
        let quarter =
            Transform::from_axis_angle([0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2).expect("r");
        let frame = frame_with_rotation(quarter.rotation, [100.0, 0.0, 0.0]);
        let placed = place_links(&links, &[frame]).expect("place");
        // local 平移 (0,50,0) 在转 90° 后变成 (-50,0,0) ⇒ 世界 (50,0,0)
        let origin = placed.links[0].world.apply_point([0.0, 0.0, 0.0]);
        assert!((origin[0] - 50.0).abs() < 1e-12, "{origin:?}");
        assert!(origin[1].abs() < 1e-12, "{origin:?}");
        // 网格里的点也必须落在同一位置：拿网格顶点 0（0,0,0 本地）验证
        let p = placed.links[0].vertices[0];
        assert!((p[0] - 50.0).abs() < 1e-12, "{p:?}");
        assert!(p[1].abs() < 1e-12, "{p:?}");
    }

    #[test]
    fn place_reports_missing_frames_instead_of_inventing_a_pose() {
        let robot = RobotMesh::new(vec![
            link_from_soup(0, &box_tris(0.0, 10.0)).expect("a"),
            link_from_soup(3, &box_tris(500.0, 510.0)).expect("b"),
        ]);
        let placed = robot.place(&chain(&[[0.0; 3], [0.0; 3]])).expect("place");
        assert_eq!(placed.links.len(), 1, "第 3 节缺帧就不能凭空摆一个");
        assert_eq!(placed.links[0].link_index, 0);
        assert_eq!(placed.frames_missing_link, 1);
    }
}
