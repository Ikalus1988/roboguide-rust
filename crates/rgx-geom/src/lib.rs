//! rgx-geom — 几何与碰撞（B3 / M4，P2 交付）。
//!
//! 交付物：连杆网格库（主力机型 ≥10 款）、BVH 碰撞、双模式——
//! 实时接触（交互反馈）与穷举+间隙体（部署前验证）。门 2 判据见 G2.1/G2.2。
//!
//! # 本 crate 当前切片：碰撞内核 v0（G2.1，挂载 issue #5）
//!
//! - [`TriMesh`]：三角形网格（`Vec<[f64;3]>` 顶点 + 三角形索引），构造时全量校验，
//!   退化输入（零面积三角形/重复索引/非有限坐标）直接报 [`GeomError`]，绝不静默吞掉。
//! - [`Transform`]：刚体变换（旋转 3×3 行主序 + 平移），f64，与 rgx-kin 位姿口径一致；
//!   本 round 不引 workspace 依赖，类型就地定义。
//! - [`Bvh`]：三角形级 BVH 宽相（median-split，见 [`bvh`] 模块文档）。
//!   宽相**保守**：绝不剪掉真碰撞对。
//! - 窄相：三角形-三角形求交（Möller 1997 区间重叠法，共面分支 2D SAT）
//!   + 最小距离（点-面 / 边-边最近元，见 [`tri_tri`]）。
//!
//! # 双模式（G2.1「穷举模式 20/20；实时模式无漏报」）
//!
//! - 穷举 [`collide::colliding_pairs_exhaustive`]：全对窄相，测试基准（ground truth）。
//! - 实时 [`collide::colliding_pairs_realtime`]：BVH 宽相加速路径。判据是
//!   **无漏报**（realtime ⊇ exhaustive），速度次要；测试套件对全部构造用例
//!   断言该包含关系。
//!
//! # 间隙（gap）语义与 1mm 边界裁定
//!
//! `gap = g`（`g > 0`）时：**碰撞 ⇔ 最小距离 < g**（严格小于）。
//! 间隙是「最小可接受净空」：恰好等于 gap 视为**满足**净空要求、不算碰撞。
//! `gap = 0` 退化为接触/穿透判定（含点/边相触）。
//! 1mm 边界用例按此裁定：0.999mm → 碰撞；恰好 1.0mm → 不碰撞；1.001mm → 不碰撞。
//!
//! # 网格导入（STL / OBJ / glTF / GLB）
//!
//! 真实工位数据是 STL/OBJ（ROBOGUIDE 能直接导出连杆实体），见 [`import`]：
//! 二进制/ASCII STL 自动判别 + 长度交叉校验，OBJ 支持 `v`/`f`（含 `v/vt/vn` 与多边形扇形
//! 三角化）。退化三角形默认报错、显式 `drop_degenerate` 才丢并**如实报告丢弃数量**；
//! 单位不做任何换算（调用方负责缩放）；`mesh::normalize_suspected_metre` 是给
//! 毫米制调用方（GUI 工作台）的显式可选启发式（仅包围盒最长边 < 5 时 ×1000）。
//!
//! 「机器人动起来」需要的**节点图**走 [`gltf`]（glTF 2.0 / GLB，最小解析器、零新增依赖）：
//! 节点层级 + 每节点网格 + `matrix`/TRS 变换，另加两层绑定：
//! [`gltf::bind_gltf_scene`]（节点 → 连杆节，静止姿态/碰撞用）与
//! [`gltf::GltfRig`]（节点 → 关节轴，`joints[]` 直接驱动显示）。
//! 关节角 → 世界变换在这里只是**场景图乘法**；机器人运动学（程序/位姿 → 关节角）仍由
//! `rgx-kin` 负责，本 crate 不反向依赖它。
//! 明确不支持的项（材质/动画/骨骼/压缩）在模块文档里逐条列清，且**坏输入不静默兜底**。
//!
//! # 本体自碰撞（连杆 ↔ 关节绑定）
//!
//! [`rig`] 把「一块网格属于哪一节」这件事显式化：`LinkMesh { link_index, mesh, local }`
//! 挂在 `rgx-kin` 的 `Chain::frames[i]` 上，实现本体自碰撞（相邻节默认跳过、
//! 缺失网格的节点名列在 `missing_links` 里）。
//!
//! # 单位
//!
//! 本库单位无关（输入什么单位输出什么单位）；测试夹具以**毫米**为构造单位，
//! 「1mm 间隙边界」即 `gap = 1.0`。

pub mod aabb;
pub mod bvh;
pub mod collide;
pub mod gltf;
pub mod import;
pub mod mesh;
/// **可选后端**（ADR-004 条款①）：只补「最小距离 / 最小平移深度」，判据仍走自研。
/// 启用：`--features parry-backend`。
#[cfg(feature = "parry-backend")]
pub mod parry_backend;
pub mod rig;
pub mod stl_rig;
pub mod transform;
pub mod tri_tri;

pub use aabb::Aabb;
pub use bvh::Bvh;
pub use collide::{
    Interference, PlacedMesh, colliding_pairs_exhaustive, colliding_pairs_realtime, interference,
    point_inside, point_inside_checked, point_inside_full_scan,
};
pub use gltf::{
    Affine, BindSpace, GltfImport, GltfJointBinding, GltfLinkBinding, GltfMesh, GltfNode,
    GltfPrimitive, GltfRig, GltfScene, GltfStats, PlacedNode, bind_gltf_scene, import_gltf_bytes,
    import_gltf_path,
};
pub use import::{ImportError, ImportOptions, Imported, import_obj, import_path, import_stl};
pub use mesh::{
    METRE_TO_MM, SUSPECTED_METRE_MAX_EXTENT, TriMesh, mesh_bbox_max_extent,
    normalize_suspected_metre,
};
pub use rig::{
    LinkMesh, PlacedLink, Placement, RobotMesh, SelfCollisionOptions, SelfCollisionReport,
    frame_to_transform, link_from_soup, place_links,
};
pub use transform::Transform;

/// 三角形：三个顶点。
pub type Triangle = [[f64; 3]; 3];

/// 几何输入错误。退化/非法输入一律显式报错，不做静默 fallback。
#[derive(Debug, Clone, PartialEq)]
pub enum GeomError {
    /// 网格不含任何三角形。
    EmptyMesh,
    /// 顶点坐标非有限（NaN/±Inf）。
    NonFiniteCoordinate,
    /// 三角形索引越界。
    IndexOutOfRange {
        triangle: usize,
        vertex: u32,
        vertex_count: usize,
    },
    /// 退化三角形（重复顶点索引，或面积恰好为零——叉积模长恰好为 0）。
    DegenerateTriangle {
        triangle: usize,
        reason: &'static str,
    },
    /// gap 为负。
    NegativeGap(f64),
    /// gap 非有限（NaN/±Inf）。
    NonFiniteGap,
    /// 变换含非有限分量。
    NonFiniteTransform,
    /// 轴角参数化退化（旋转轴为零向量）。
    DegenerateAxis,
    /// BVH 与网格三角形数不一致（宽相入口拒绝用错配索引）。
    ///
    /// `a_bvh`/`a_mesh` 为 a 侧 BVH 与网格的三角形数，`b_bvh`/`b_mesh` 为 b 侧。
    /// 三角形数不符意味着 BVH 不是在该网格上构建的，直接用它给出的三角形
    /// 序号去索引网格会越界 panic 或静默取错三角形得出错误碰撞结论。
    BvhMeshMismatch {
        a_bvh: usize,
        a_mesh: usize,
        b_bvh: usize,
        b_mesh: usize,
    },
    /// 单侧（host）BVH 与网格三角形数不一致（`point_inside_checked` 拒绝用错配 BVH）。
    BvhMeshMismatchHost { bvh: usize, mesh: usize },
}

impl std::fmt::Display for GeomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GeomError::EmptyMesh => write!(f, "mesh has no triangles"),
            GeomError::NonFiniteCoordinate => write!(f, "vertex coordinate is not finite"),
            GeomError::IndexOutOfRange {
                triangle,
                vertex,
                vertex_count,
            } => write!(
                f,
                "triangle {triangle} references vertex {vertex} but mesh has {vertex_count} vertices"
            ),
            GeomError::DegenerateTriangle { triangle, reason } => {
                write!(f, "triangle {triangle} is degenerate: {reason}")
            }
            GeomError::NegativeGap(g) => write!(f, "gap must be >= 0.0, got {g}"),
            GeomError::NonFiniteGap => write!(f, "gap is not finite"),
            GeomError::NonFiniteTransform => write!(f, "transform contains non-finite components"),
            GeomError::DegenerateAxis => write!(f, "rotation axis is a zero vector"),
            GeomError::BvhMeshMismatch {
                a_bvh,
                a_mesh,
                b_bvh,
                b_mesh,
            } => write!(
                f,
                "BVH 与网格三角形数不一致（a: bvh={a_bvh} mesh={a_mesh}，b: bvh={b_bvh} mesh={b_mesh}），拒绝用错配索引"
            ),
            GeomError::BvhMeshMismatchHost { bvh, mesh } => write!(
                f,
                "BVH 与网格三角形数不一致（host: bvh={bvh} mesh={mesh}），拒绝用错配索引"
            ),
        }
    }
}

impl std::error::Error for GeomError {}
