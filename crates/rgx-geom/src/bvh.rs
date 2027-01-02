//! 三角形级 BVH 宽相。
//!
//! 构建：**median-split**（每次沿质心包围盒最长轴取中位数切分，叶节点 ≤
//! [`MAX_LEAF_TRIS`] 个三角形）。选 median-split 而非 SAH：确定性（同输入
//! 同输出，比较键为 (质心坐标, 三角形序号) 全序）、O(n log² n) 构建、实现
//! 简单；G2.1 判据是正确性（保守、无漏报）而非宽相质量，SAH 留作后续优化。
//!
//! **保守性**：查询 [`candidate_pairs`] 绝不剪掉真碰撞对——
//! 节点盒用 8 角点变换外加浮点安全余量（[`Aabb::transformed`]），
//! gap 剪枝用盒分离距离（内容距离下界）。

use crate::aabb::Aabb;
use crate::mesh::TriMesh;
use crate::transform::Transform;

/// 叶节点最多三角形数。
const MAX_LEAF_TRIS: usize = 4;

/// 射线-AABB 粗测的浮点安全余量（相对量级）。
///
/// 保守性：宁可多返回候选，绝不剪掉可能被 `ray_hits_triangle`（含 EPS 容差）
/// 判为命中的三角形。三角形窄相允许 ±1e-12 重心容差，这里按坐标量级外扩
/// 1e-9，足以覆盖其浮点舍入而不改变「边界/擦边」的最终判定（最终仍由同一
/// `ray_hits_triangle` 对候选逐个判定）。
const RAY_AABB_PAD_REL: f64 = 1e-9;

#[derive(Debug, Clone)]
enum Node {
    Leaf { aabb: Aabb, start: u32, count: u32 },
    Internal { aabb: Aabb, left: u32, right: u32 },
}

impl Node {
    fn aabb(&self) -> &Aabb {
        match self {
            Node::Leaf { aabb, .. } | Node::Internal { aabb, .. } => aabb,
        }
    }
}

/// 三角形 BVH（构建于网格本地坐标系）。
#[derive(Debug, Clone)]
pub struct Bvh {
    nodes: Vec<Node>,
    /// 叶节点连续区间索引 → 网格三角形序号。
    prim_indices: Vec<u32>,
    /// 根节点在 `nodes` 中的下标（内部节点后序入表，根不一定为 0）。
    root: u32,
    /// 构建该 BVH 时的网格三角形数量（指纹）。用于在宽相入口校验 BVH
    /// 与传入网格是否一致——三角形数不符即拒绝，避免用错配索引越界或静默错判。
    triangle_count: u32,
}

/// 构建用中间项。
struct Prim {
    idx: u32,
    centroid: [f64; 3],
    aabb: Aabb,
}

impl Bvh {
    /// 在网格三角形上构建 BVH。
    pub fn build(mesh: &TriMesh) -> Bvh {
        let prims: Vec<Prim> = (0..mesh.triangle_count())
            .map(|i| {
                let tri = mesh.triangle_vertices(i);
                // `TriMesh::new` 已拒绝所有非有限顶点坐标 ⇒ 三角形 3 点必有限；`from_points`
                // 只在「点集为空」或「含非有限坐标」时返回 None，两者在本处均不可达，故 expect 安全。
                let aabb = Aabb::from_points(&tri)
                    .expect("TriMesh 保证顶点有限且三角形非空，from_points 不应为 None");
                let centroid = [
                    (tri[0][0] + tri[1][0] + tri[2][0]) / 3.0,
                    (tri[0][1] + tri[1][1] + tri[2][1]) / 3.0,
                    (tri[0][2] + tri[1][2] + tri[2][2]) / 3.0,
                ];
                Prim {
                    idx: i as u32,
                    centroid,
                    aabb,
                }
            })
            .collect();
        let mut bvh = Bvh {
            nodes: Vec::new(),
            prim_indices: Vec::new(),
            root: 0,
            triangle_count: mesh.triangle_count() as u32,
        };
        let mut order: Vec<usize> = (0..prims.len()).collect();
        bvh.root = bvh.build_recursive(&prims, &mut order);
        bvh
    }

    fn build_recursive(&mut self, prims: &[Prim], order: &mut [usize]) -> u32 {
        let aabb = order
            .iter()
            .map(|&k| prims[k].aabb)
            .reduce(|mut acc, b| {
                for i in 0..3 {
                    acc.min[i] = acc.min[i].min(b.min[i]);
                    acc.max[i] = acc.max[i].max(b.max[i]);
                }
                acc
            })
            .expect("non-empty node");
        if order.len() <= MAX_LEAF_TRIS {
            let start = self.prim_indices.len() as u32;
            for &k in order.iter() {
                self.prim_indices.push(prims[k].idx);
            }
            let idx = self.nodes.len() as u32;
            self.nodes.push(Node::Leaf {
                aabb,
                start,
                count: order.len() as u32,
            });
            return idx;
        }
        // 质心包围盒最长轴；三轴全零（质心重合）时退化为轴 0 + 按序号中位切分
        let mut cmin = [f64::INFINITY; 3];
        let mut cmax = [f64::NEG_INFINITY; 3];
        for &k in order.iter() {
            for i in 0..3 {
                cmin[i] = cmin[i].min(prims[k].centroid[i]);
                cmax[i] = cmax[i].max(prims[k].centroid[i]);
            }
        }
        let mut axis = 0;
        let mut best = -1.0;
        for i in 0..3 {
            let e = cmax[i] - cmin[i];
            if e > best {
                best = e;
                axis = i;
            }
        }
        // 全序排序：(质心轴坐标, 三角形序号) → 确定性
        order.sort_by(|&a, &b| {
            let pa = (prims[a].centroid[axis], prims[a].idx);
            let pb = (prims[b].centroid[axis], prims[b].idx);
            pa.partial_cmp(&pb).expect("finite centroids")
        });
        let mid = order.len() / 2;
        let (left_order, right_order) = order.split_at_mut(mid);
        let left = self.build_recursive(prims, left_order);
        let right = self.build_recursive(prims, right_order);
        let idx = self.nodes.len() as u32;
        self.nodes.push(Node::Internal { aabb, left, right });
        idx
    }

    /// 根节点包围盒（网格本地系）。
    pub fn root_aabb(&self) -> Aabb {
        *self.nodes[self.root as usize].aabb()
    }

    /// 构建该 BVH 时的网格三角形数量（指纹）。
    ///
    /// 调用方拿它和 [`crate::mesh::TriMesh::triangle_count`] 比对，可在宽相
    /// 入口拦截「BVH 与网格不匹配」的误用（否则用错配三角形序号会越界 panic
    /// 或静默得出错误碰撞结论）。
    pub fn triangle_count(&self) -> usize {
        self.triangle_count as usize
    }

    /// 保守射线候选：返回本地系射线可能命中的三角形序号（聚在叶节点，无重复）。
    ///
    /// 只做节点 AABB 粗测剪枝；被剪掉的盒子与射线的安全外扩区间无交，因此不可能
    /// 包含会被 [`crate::collide`] 窄相 `ray_hits_triangle` 判命中的三角形。
    /// 方向无需单位化；只要求有限。
    pub fn ray_candidate_triangles(&self, origin: [f64; 3], dir: [f64; 3]) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = vec![self.root];
        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx as usize];
            if !ray_intersects_aabb(node.aabb(), origin, dir) {
                continue;
            }
            match node {
                Node::Leaf { start, count, .. } => {
                    for k in 0..*count {
                        out.push(self.prim_indices[*start as usize + k as usize]);
                    }
                }
                Node::Internal { left, right, .. } => {
                    stack.push(*left);
                    stack.push(*right);
                }
            }
        }
        out
    }
}

/// 射线与 AABB 的保守相交测试（slab）。
///
/// - 盒先按坐标量级外扩 `RAY_AABB_PAD_REL`，覆盖窄相 EPS 容差与变换舍入；
/// - 仅当盒完全在射线后方（`t_max <= 0`，窄相要求 `t > EPS > 0`）或 slab 无交时剪枝；
/// - 轴平行方向（`d_i == 0`）按闭区间判定。
fn ray_intersects_aabb(aabb: &Aabb, origin: [f64; 3], dir: [f64; 3]) -> bool {
    let mut scale = 1.0_f64;
    for ((&o, &mn), &mx) in origin.iter().zip(aabb.min.iter()).zip(aabb.max.iter()) {
        scale = scale.max(o.abs()).max(mn.abs()).max(mx.abs());
    }
    let pad = RAY_AABB_PAD_REL * scale;
    let mut t_min = f64::NEG_INFINITY;
    let mut t_max = f64::INFINITY;
    for ((&o, &d), (&mn, &mx)) in origin
        .iter()
        .zip(dir.iter())
        .zip(aabb.min.iter().zip(aabb.max.iter()))
    {
        let lo = mn - pad;
        let hi = mx + pad;
        if d == 0.0 {
            if o < lo || o > hi {
                return false;
            }
            continue;
        }
        let t1 = (lo - o) / d;
        let t2 = (hi - o) / d;
        let (near, far) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
        t_min = t_min.max(near);
        t_max = t_max.min(far);
        if t_min > t_max {
            return false;
        }
    }
    t_max > 0.0
}

/// 双 BVH 候选三角形对查询（宽相）。
///
/// `b_to_a`：把 b 网格本地坐标映到 a 网格本地坐标（即
/// `a.transform.inverse().compose(&b.transform)`）。返回 a、b 网格的
/// 三角形序号对。`gap` 为间隙（0.0 = 接触模式）。
///
/// 剪枝条件（保守）：b 节点变换盒与 a 节点盒的分离距离 `sep`，
/// 当 `sep > 0 && sep >= gap` 时剪掉——内容对最小距离 ≥ sep，
/// 故被剪对不可能满足「相交或最小距离 < gap」。
pub fn candidate_pairs(a: &Bvh, b: &Bvh, b_to_a: &Transform, gap: f64) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut stack: Vec<(u32, u32)> = vec![(a.root, b.root)];
    while let Some((ia, ib)) = stack.pop() {
        let na = &a.nodes[ia as usize];
        let nb = &b.nodes[ib as usize];
        let bb = nb.aabb().transformed(b_to_a);
        let sep = na.aabb().separation(&bb);
        if sep > 0.0 && sep >= gap {
            continue;
        }
        match (na, nb) {
            (
                Node::Leaf {
                    start: sa,
                    count: ca,
                    ..
                },
                Node::Leaf {
                    start: sb,
                    count: cb,
                    ..
                },
            ) => {
                for i in 0..*ca {
                    for j in 0..*cb {
                        out.push((
                            a.prim_indices[*sa as usize + i as usize],
                            b.prim_indices[*sb as usize + j as usize],
                        ));
                    }
                }
            }
            (Node::Internal { left, right, .. }, _) => {
                stack.push((*left, ib));
                stack.push((*right, ib));
            }
            (_, Node::Internal { left, right, .. }) => {
                stack.push((ia, *left));
                stack.push((ia, *right));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2×2 平面网格（8 个三角形，覆盖面广一点）。
    fn grid_mesh() -> TriMesh {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let n = 3; // 3×3 顶点 → 2×2 方格 → 8 三角形
        for iy in 0..n {
            for ix in 0..n {
                vertices.push([ix as f64, iy as f64, 0.0]);
            }
        }
        for iy in 0..n - 1 {
            for ix in 0..n - 1 {
                let a = (iy * n + ix) as u32;
                let b = a + 1;
                let c = a + n as u32;
                let d = c + 1;
                triangles.push([a, b, d]);
                triangles.push([a, d, c]);
            }
        }
        TriMesh::new(vertices, triangles).unwrap()
    }

    #[test]
    fn build_partitions_all_prims() {
        let m = grid_mesh();
        let bvh = Bvh::build(&m);
        assert_eq!(bvh.prim_indices.len(), 8);
        assert_eq!(bvh.triangle_count(), 8, "BVH 应记录构建时网格三角形数指纹");
        let mut sorted = bvh.prim_indices.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..8).collect::<Vec<u32>>());
    }

    #[test]
    fn candidate_pairs_conservative() {
        // 自查询（单位位姿）：所有盒对相触（sep=0），保守宽相必须给出全部 8×8 对
        let m = grid_mesh();
        let bv = Bvh::build(&m);
        let cands = candidate_pairs(&bv, &bv, &Transform::identity(), 0.0);
        assert_eq!(cands.len(), 64);
    }

    #[test]
    fn far_apart_prims_all_culled() {
        let m = grid_mesh();
        let bv = Bvh::build(&m);
        let t = Transform::from_translation([1000.0, 0.0, 0.0]).unwrap();
        let cands = candidate_pairs(&bv, &bv, &t, 0.0);
        assert!(cands.is_empty());
    }
}
