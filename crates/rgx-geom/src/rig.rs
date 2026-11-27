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
}
