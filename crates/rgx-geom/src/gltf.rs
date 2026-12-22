//! glTF 2.0 / GLB 导入 + 连杆绑定（**最小解析器，零新增依赖**）。
//!
//! ## 为什么要这一层
//!
//! [`crate::import`] 原来只吃 STL/OBJ（无层级、无节点变换），而「让机器人**动起来**」
//! 需要的是**节点图 + 每节点网格**：一节连杆一块网格，关节一动整棵树跟着动。
//! glTF 2.0 是这条链上唯一既公开、又能自造合成件的格式（本仓夹具
//! `tests/fixtures/synth_arm.glb` 就是 7 节圆柱臂，见 `scripts/gen_synth_arm_gltf.py`）。
//!
//! ## 支持边界（**明确不支持的和支持的一样重要**）
//!
//! | 能力 | 状态 |
//! | --- | --- |
//! | GLB 容器（`glTF` magic + JSON chunk + BIN chunk） | ✅ 支持；未知 chunk 跳过并**记入 `warnings`** |
//! | `.gltf` JSON + 内嵌 `data:` base64 buffer | ✅ 支持 |
//! | `.gltf` JSON + 相对路径外部 `.bin` | ✅ 支持（限制在 `.gltf` 所在目录内，拒绝绝对路径/`..` 逃逸） |
//! | 节点层级 `children` / `matrix` / TRS（含**非均匀 scale**） | ✅ 支持（累积变换见 [`GltfScene::node_world_transforms`]） |
//! | **关节驱动**（节点 ↔ 关节轴绑定，`joints[]` → 各节点世界变换） | ✅ 支持（[`GltfRig`]；场景图关节，**不做**机器人运动学） |
//! | `POSITION` / `NORMAL` / `indices`，`byteStride` 交错布局 | ✅ 支持；`NORMAL` 缺失时为空表（不编造法线） |
//! | 图元 `mode = 4`（TRIANGLES） | ✅ 支持；其它 mode（点/线/扇/带）**显式报错** |
//! | **材质**（`pbrMetallicRoughness`/贴图/`KHR_materials_*`） | ❌ 不解析（只保留 `material` 索引号，调用方想上色自己另取） |
//! | **动画**（`animations`） | ❌ 不支持——关节角由 FK 驱动（`rgx-kin`），glTF 动画频道不参与；**记入 `warnings`** |
//! | **骨骼/蒙皮**（`skins`） | ❌ 不支持——**显式报错**（绑姿势下的蒙皮网格会被错读成静态网格，宁可不读） |
//! | **压缩**（`KHR_draco_mesh_compression`、`EXT_meshopt_compression`） | ❌ 不支持——**显式报错**（属性数据在压缩流里，忽略扩展就是读垃圾） |
//! | `sparse` accessor | ❌ 不支持——**显式报错** |
//! | 其它扩展（`extensionsUsed` 里的未知项） | ⚠ 忽略并记入 `warnings` |
//! | 单位换算 / 坐标系翻转 | ❌ 不做（glTF 是米、Y 上；本仓几何是 mm、Z 上）——调用方负责，见 [`crate::import`] 同一纪律 |
//!
//! ## 口径
//!
//! - **只解析**：除 `import_gltf_path` 读文件外无副作用；`import_gltf_bytes` 完全在内存里。
//! - **节点变换允许非刚体**（glTF 的 `scale` 就是），所以这里用 [`Affine`]；需要刚体
//!   变换的地方（`rgx-geom` 的 [`Transform`](crate::Transform)）由**烘焙**解决：
//!   把非刚体部分乘进顶点，而不是偷改刚体类型。
//! - **坏数据不兜底**：重复键、索引越界、accessor 越界、索引不是 3 的倍数，全部报错。
//! - 三角形数与顶点数按**实例**统计（1 mesh × 7 nodes ⇒ 7 份），与
//!   `rgx-viz` 的 `SYNTH_ARM_TRIS`/`SYNTH_ARM_VERTS` 同口径。

use std::path::Path;

use crate::Transform;
use crate::import::{ImportError, ImportOptions, Imported, build_from_triangles};
use crate::mesh::TriMesh;
use crate::rig::LinkMesh;

pub(crate) mod json;
use json::Json;

/// glTF 图元的三角形模式（`mode = 4`）。
const MODE_TRIANGLES: u32 = 4;

/// 组件类型：FLOAT。
const COMPONENT_FLOAT: u32 = 5126;
/// 组件类型：UNSIGNED BYTE。
const COMPONENT_U8: u32 = 5121;
/// 组件类型：UNSIGNED SHORT。
const COMPONENT_U16: u32 = 5123;
/// 组件类型：UNSIGNED INT。
const COMPONENT_U32: u32 = 5125;

/// 仿射变换 `world = linear · local + translation`（行主序 3×3）。
///
/// glTF 节点可以带**非均匀缩放**（`M = T · R · S`），刚体变换表达不了；
/// 这里保留完整线性部分，需要刚体语义时用「烘焙进顶点」来消除（见
/// [`GltfScene::node_mesh`]）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    /// 行主序 3×3 线性部分（含旋转与缩放）。
    pub linear: [[f64; 3]; 3],
    /// 平移。
    pub translation: [f64; 3],
}

impl Affine {
    /// 单位变换。
    pub fn identity() -> Affine {
        Affine {
            linear: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0; 3],
        }
    }

    /// glTF 的 `T · R · S`（四元数按 glTF 口径 `[x, y, z, w]`，未归一化会被归一化）。
    pub fn from_trs(
        translation: [f64; 3],
        rotation: [f64; 4],
        scale: [f64; 3],
    ) -> Result<Affine, ImportError> {
        let [x, y, z, w] = rotation;
        let norm = (x * x + y * y + z * z + w * w).sqrt();
        if !norm.is_finite() || norm <= 0.0 {
            return Err(bad(format!(
                "node rotation quaternion is degenerate: {rotation:?}"
            )));
        }
        let (x, y, z, w) = (x / norm, y / norm, z / norm, w / norm);
        let rotation = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - w * z),
                2.0 * (x * z + w * y),
            ],
            [
                2.0 * (x * y + w * z),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - w * x),
            ],
            [
                2.0 * (x * z - w * y),
                2.0 * (y * z + w * x),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        let mut linear = rotation;
        for row in linear.iter_mut() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell *= scale[j];
            }
        }
        let a = Affine {
            linear,
            translation,
        };
        a.check_finite()?;
        Ok(a)
    }

    /// glTF 的 16 元素矩阵（**列主序**，按规范）。
    pub fn from_matrix_column_major(m: &[f64]) -> Result<Affine, ImportError> {
        if m.len() != 16 {
            return Err(bad(format!(
                "node matrix needs 16 numbers, got {}",
                m.len()
            )));
        }
        let a = Affine {
            linear: [[m[0], m[4], m[8]], [m[1], m[5], m[9]], [m[2], m[6], m[10]]],
            translation: [m[12], m[13], m[14]],
        };
        a.check_finite()?;
        Ok(a)
    }

    /// 绕 `axis` 旋转 `angle_rad`（纯旋转；轴为零/非有限 ⇒ 报错）。
    pub fn from_axis_angle(axis: [f64; 3], angle_rad: f64) -> Result<Affine, ImportError> {
        let t = Transform::from_axis_angle(axis, angle_rad)
            .map_err(|e| bad(format!("joint axis/angle is invalid: {e}")))?;
        Ok(Affine {
            linear: t.rotation,
            translation: [0.0; 3],
        })
    }

    /// 变换点。
    pub fn apply_point(&self, p: [f64; 3]) -> [f64; 3] {
        let l = &self.linear;
        [
            l[0][0] * p[0] + l[0][1] * p[1] + l[0][2] * p[2] + self.translation[0],
            l[1][0] * p[0] + l[1][1] * p[1] + l[1][2] * p[2] + self.translation[1],
            l[2][0] * p[0] + l[2][1] * p[1] + l[2][2] * p[2] + self.translation[2],
        ]
    }

    /// 变换方向（只乘线性部分，不加平移）。
    pub fn apply_vector(&self, v: [f64; 3]) -> [f64; 3] {
        let l = &self.linear;
        [
            l[0][0] * v[0] + l[0][1] * v[1] + l[0][2] * v[2],
            l[1][0] * v[0] + l[1][1] * v[1] + l[1][2] * v[2],
            l[2][0] * v[0] + l[2][1] * v[1] + l[2][2] * v[2],
        ]
    }

    /// 复合 `self ∘ other`（先施加 `other`，再施加 `self`）。
    pub fn compose(&self, other: &Affine) -> Affine {
        let (a, b) = (&self.linear, &other.linear);
        let mut linear = [[0.0f64; 3]; 3];
        for (i, row) in linear.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        Affine {
            linear,
            translation: self.apply_point(other.translation),
        }
    }

    /// 刚体部分（线性部分若**不是**旋转，返回 `None`）。
    ///
    /// glTF 夹具常带 scale；`Transform` 只有刚体，所以本函数只在确为刚体时给值，
    /// 绝不把「近似旋转」硬塞进刚体类型。
    pub fn rigid(&self) -> Option<Transform> {
        let l = &self.linear;
        let unit = |v: [f64; 3]| ((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - 1.0).abs();
        for row in l {
            if unit(*row) > 1e-9 {
                return None;
            }
        }
        // 行两两正交 ⇒ 旋转（行列式 +1；−1 的反射不是刚体）
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        if dot(l[0], l[1]).abs() > 1e-9
            || dot(l[0], l[2]).abs() > 1e-9
            || dot(l[1], l[2]).abs() > 1e-9
        {
            return None;
        }
        let det = l[0][0] * (l[1][1] * l[2][2] - l[1][2] * l[2][1])
            - l[0][1] * (l[1][0] * l[2][2] - l[1][2] * l[2][0])
            + l[0][2] * (l[1][0] * l[2][1] - l[1][1] * l[2][0]);
        if det < 0.0 {
            return None;
        }
        Transform::from_parts(*l, self.translation).ok()
    }

    /// 全部分量有限。
    pub fn is_finite(&self) -> bool {
        self.linear
            .iter()
            .flatten()
            .chain(self.translation.iter())
            .all(|v| v.is_finite())
    }

    fn check_finite(&self) -> Result<(), ImportError> {
        if self.is_finite() {
            Ok(())
        } else {
            Err(bad("node transform contains non-finite components"))
        }
    }
}

/// 一个 glTF 节点（`children` 是节点下标，`mesh` 是网格下标）。
#[derive(Debug, Clone, PartialEq)]
pub struct GltfNode {
    /// `name`（glTF 可选；夹具里的节点通常没有名字）。
    pub name: Option<String>,
    /// 该节点挂的网格（`meshes` 下标）；`None` = 纯装配节点。
    pub mesh: Option<usize>,
    /// 子节点下标。
    pub children: Vec<usize>,
    /// **本地**变换（相对父节点；`matrix` 或 TRS 都归一到 [`Affine`]）。
    pub transform: Affine,
}

/// 一个 glTF 图元（一块可绘制几何）。
#[derive(Debug, Clone, PartialEq)]
pub struct GltfPrimitive {
    /// 顶点（网格本地坐标系）。
    pub positions: Vec<[f64; 3]>,
    /// 法线（文件没有 `NORMAL` 时为空，不编造）。
    pub normals: Vec<[f64; 3]>,
    /// 三角形索引（长度必为 3 的倍数）。
    pub indices: Vec<u32>,
    /// 材质下标（**只留索引号，不解析材质**）。
    pub material: Option<usize>,
}

/// 一个 glTF 网格（可能有多块图元）。
#[derive(Debug, Clone, PartialEq)]
pub struct GltfMesh {
    /// `name`。
    pub name: Option<String>,
    /// 图元列表。
    pub primitives: Vec<GltfPrimitive>,
}

/// 解析后的 glTF 场景（**只含本仓支持的子集**，见模块文档的支持边界表）。
#[derive(Debug, Clone, PartialEq)]
pub struct GltfScene {
    /// 全部节点（下标即 glTF 节点下标）。
    pub nodes: Vec<GltfNode>,
    /// 全部网格。
    pub meshes: Vec<GltfMesh>,
    /// 场景根节点（`scenes[scene].nodes`；无 `scenes` 时取无父节点的那些）。
    pub roots: Vec<usize>,
    /// 场景名（`scenes[i].name`）。
    pub scene_name: Option<String>,
    /// `asset.generator`（夹具来源，便于追责）。
    pub generator: Option<String>,
}

/// 导入统计（**按实例计**：1 个 mesh 被 7 个 node 引用 ⇒ 7 份）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GltfStats {
    /// 节点总数。
    pub nodes: usize,
    /// 带网格的节点数。
    pub mesh_nodes: usize,
    /// `meshes` 数组长度（去重后的网格数）。
    pub meshes: usize,
    /// 图元数（按实例计）。
    pub primitives: usize,
    /// 三角形数（按实例计）。
    pub triangles: usize,
    /// 顶点数（按实例计）。
    pub vertices: usize,
}

/// glTF 导入的完整结果：场景图 + 烘平后的并集网格 + 明确忽略项。
#[derive(Debug, Clone, PartialEq)]
pub struct GltfImport {
    /// 节点层级与网格数据。
    pub scene: GltfScene,
    /// 场景空间里**烘平**（所有节点变换乘进顶点）的并集网格，与 STL/OBJ 的
    /// [`Imported`] 同构——只想要「一个网格」的调用方直接用它。
    pub union: Imported,
    /// 明确忽略/降级处理的项（动画、未知扩展、未知 chunk…）——「没做什么」要让调用方看见。
    pub warnings: Vec<String>,
}

/// 绑定口径：网格烘成哪个坐标系里的几何。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindSpace {
    /// 烘**累积**变换（根→节点）。适用于「每节连杆一个独立根节点」的扁平夹具
    /// （`synth_arm.glb` 就是这种）：FK 帧表达该节自根起算的动态。
    Cumulative,
    /// 只烘**节点自己的**变换（相对父节点的摆放），祖先一律不烘。适用于调用方的
    /// FK 帧给的是**父节点**的位姿、或节点层只是一层装配偏移的模型。
    ///
    /// ⚠ 层级里父子节点**都在动**时，两者都不能互相替代：要么用 `Cumulative` 配
    /// 「每节一个根节点」的扁平模型，要么让调用方按自己的帧口径把网格拆成单节。
    /// 本库不猜绑定口径（猜错了动起来就是错的）。
    Local,
}

/// 一条「glTF 节点 ↔ 连杆节序号」绑定。
///
/// `link_index` 的语义见 [`crate::rig`]：它就是 `rgx-kin` 的
/// `Chain::frames` 下标（含 LinkBase / FacePlate）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GltfLinkBinding {
    /// glTF 节点下标。
    pub node: usize,
    /// 连杆节序号（`Chain::frames` 下标）。
    pub link_index: usize,
}

/// **只读节点层级**（不烘网格）的 glTF/GLB 解析。
///
/// 为什么要有这条入口（2026-12-13，G2.4 自研场景帧表）：
/// [`import_gltf_path`] 会把场景里的网格烘成一份并集三角形汤，**没有网格时直接报
/// [`ImportError::Empty`]**。但「自研场景」的第一版正是**只有帧、没有几何**的场景
/// （工位布局层：节点 = 夹具/用户帧，变换 = 摆放位姿）⇒ 那条路会把它判成坏文件。
///
/// 这里只解析节点与变换（`asset`/`scenes`/`nodes`），**不碰 buffer、不碰网格**：
/// - 场景里没有网格 ⇒ 正常返回；
/// - 有网格 ⇒ 也正常返回（本函数不烘、不看几何）。
///
/// 口径：坐标系仍由调用方定义（本仓一律 FANUC 世界系，Z 上；**不做 Y-up 转换**）。
///
/// **读不到 ≠ 读到的确为空**（2026-12-20，issue #251）：
/// 文件不存在 / 是目录 / 权限拒绝 / 其它 IO 失败 ⇒ [`ImportError::Io`]（含路径与 OS 原因）；
/// 只有**真的读到 0 字节**才是 [`ImportError::Empty`]。两者不可混用，否则调用方
/// （如 `rgx scene frames`）会把「文件没找到」报成「mesh file contains no triangles」。
pub fn import_gltf_nodes_path(path: &Path) -> Result<GltfScene, ImportError> {
    let bytes =
        std::fs::read(path).map_err(|e| ImportError::Io(format!("{}: {e}", path.display())))?;
    import_gltf_nodes_bytes(&bytes, path.parent())
}

/// [`import_gltf_nodes_path`] 的按字节版本（`base_dir` 只用于解析外部 buffer 的 `uri`）。
pub fn import_gltf_nodes_bytes(
    bytes: &[u8],
    base_dir: Option<&Path>,
) -> Result<GltfScene, ImportError> {
    if bytes.is_empty() {
        return Err(ImportError::Empty);
    }
    let mut warnings: Vec<String> = Vec::new();
    let (json_text, bin) = split_container(bytes, &mut warnings)?;
    parse_scene(&json_text, bin, base_dir, &mut warnings)
}

/// 按路径导入 glTF/GLB（`.gltf` 的外部 `.bin` 相对本文件所在目录解析）。
///
/// 读文件失败（不存在 / 是目录 / 权限拒绝 / 其它 IO 错误）⇒ [`ImportError::Io`]
/// （含路径与 OS 原因）；读到 0 字节才是 [`ImportError::Empty`]；内容非法走
/// [`ImportError::Gltf`]（见 issue #251）。
pub fn import_gltf_path(path: &Path, options: &ImportOptions) -> Result<GltfImport, ImportError> {
    let bytes =
        std::fs::read(path).map_err(|e| ImportError::Io(format!("{}: {e}", path.display())))?;
    import_gltf_bytes(&bytes, path.parent(), options)
}

/// 按内容导入 glTF/GLB（GLB 容器或 `.gltf` JSON 都吃）。
///
/// `base_dir` 只用于解析**外部** buffer 的 `uri`；全部内嵌（GLB 或 `data:` URI）时可传 `None`。
pub fn import_gltf_bytes(
    bytes: &[u8],
    base_dir: Option<&Path>,
    options: &ImportOptions,
) -> Result<GltfImport, ImportError> {
    if bytes.is_empty() {
        return Err(ImportError::Empty);
    }
    let mut warnings: Vec<String> = Vec::new();
    let (json_text, bin) = split_container(bytes, &mut warnings)?;
    let scene = parse_scene(&json_text, bin, base_dir, &mut warnings)?;
    let union = bake_union(&scene, options)?;
    Ok(GltfImport {
        scene,
        union,
        warnings,
    })
}

/// 把 glTF 场景按绑定转成 [`LinkMesh`] 列表（任务 B 的「网格 + 绑定」半边）。
///
/// 口径：每块网格被**烘进一个固定坐标系**（`space` 决定是场景根坐标系还是父节点坐标系，
/// 非刚体的 `scale` 一律烘进顶点），因此返回的 `LinkMesh.local` 恒为单位阵——
/// 世界变换完全由调用方给的 FK 帧承担：`world = Chain::frames[link_index] ∘ identity`。
/// 绑定口径不猜：见 [`BindSpace`]。
///
/// ⚠ 这是**静止姿态/碰撞**那条路（帧来自 `rgx-kin`）。要让网格直接跟着 `joints[]` 动，
/// 用 [`GltfRig`]（关节在节点上、子树跟着转）。
pub fn bind_gltf_scene(
    scene: &GltfScene,
    bindings: &[GltfLinkBinding],
    space: BindSpace,
    options: &ImportOptions,
) -> Result<Vec<LinkMesh>, ImportError> {
    if bindings.is_empty() {
        return Err(bad("no bindings given: nothing would be bound to a link"));
    }
    let mut out: Vec<LinkMesh> = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let node = scene
            .nodes
            .get(binding.node)
            .ok_or_else(|| bad(format!("binding node {} is out of range", binding.node)))?;
        if node.mesh.is_none() {
            return Err(bad(format!("binding node {} has no mesh", binding.node)));
        }
        let mesh = scene.node_mesh(binding.node, space, options)?;
        out.push(LinkMesh::at_link(binding.link_index, mesh));
    }
    Ok(out)
}

/// 一条「关节轴 ↔ glTF 节点」绑定。
///
/// 语义（**经典场景图关节，不做机器人运动学**）：第 `joint` 个关节角绕 `node` 的原点、
/// 按 `axis` 旋转该节点**及其整棵子树**。关节角从哪里来（`rgx kin traj` 的 JSONL、
/// 手拖滑条、程序回放）与本库无关。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GltfJointBinding {
    /// `joints[]` 里的下标（0 = 第 1 个关节）。
    pub joint: usize,
    /// 被驱动的 glTF 节点（旋转中心 = 该节点原点）。
    pub node: usize,
    /// 旋转轴，在**该节点自己的坐标系**里表达（非零向量；长度无关，内部归一化）。
    pub axis: [f64; 3],
}

/// 一个节点网格在世界系里的摆放（显示路径用：`vertices` 是三角形汤，可直接上 GPU）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedNode {
    /// glTF 节点下标。
    pub node: usize,
    /// 绑定的连杆节序号（`GltfRig::place_bound` 填 `Some`；`place_all` 为 `None`）。
    pub link_index: Option<usize>,
    /// 世界变换（静装配变换 ∘ 关节旋转 ∘ 非刚体 scale 全在里面）。
    pub world: Affine,
    /// 世界系顶点：**三角形汤**（每连续 3 个 = 1 个三角形，无索引表）。
    pub vertices: Vec<[f64; 3]>,
    /// 三角形数（= `vertices.len() / 3`，写出来是为了让调用方不必自己除）。
    pub triangles: usize,
}

impl PlacedNode {
    /// 世界系顶点转 `f32`（渲染管线惯例）。
    pub fn vertices_f32(&self) -> Vec<[f32; 3]> {
        self.vertices
            .iter()
            .map(|v| [v[0] as f32, v[1] as f32, v[2] as f32])
            .collect()
    }
}

/// 带关节绑定的场景：`joints[]` → 每个节点的世界变换。
///
/// ## 为什么放在这里（而不是 rgx-kin）
///
/// 关节角 → 「连杆网格在世界里的位置」是**场景图乘法**（`parent_world ∘ R_joint ∘ local`），
/// 不是机器人运动学；`rgx-kin` 负责的是「程序/位姿 → 关节角 + TCP」，那一段由
/// `rgx kin traj ... --out traj.jsonl` 给到上层（每行 `joints` 6 个值 + `tcp`）。
/// 因此 `rgx-geom` **不依赖** `rgx-kin`，也不重做 FK。
///
/// ## 单位
///
/// 角度一律**弧度**（`node_world_transforms` / `place_all` / `place_bound`）。
/// FANUC 口径的**度**用 `*_deg` 变体（`node_world_transforms_deg` / `place_all_deg` /
/// `place_bound_deg`），不要自己手改符号——转轴方向由 `axis` 表达。
///
/// ## 夹具现实（别抱错期望）
///
/// `tests/fixtures/synth_arm.glb` 是 **7 个扁平根节点**（不是父子链）：
/// 各节点自带 `translation`/`scale`，旋转节点 3 不会带动节点 4（它们没有父子关系）。
/// 要「一节带一节」地动，模型必须是**节点层级镜像连杆链**（子节点挂在父节点下）；
/// 本结构的算法两者都支持，只是扁平夹具只能各转各的。
///
/// ## 用法（给 GUI/回放那段读）
///
/// ```text
/// let imported = rgx_geom::import_gltf_path(path, &ImportOptions::default())?;
/// let joints = vec![GltfJointBinding { joint: 0, node: 3, axis: [0.0, 0.0, 1.0] }, ..];
/// let rig = GltfRig::new(imported.scene, joints)?;
/// for line in traj_jsonl {                      // `rgx kin traj ... --out traj.jsonl`
///     let placed = rig.place_all(&line.joints)?; // 度口径用 `*_deg`
///     for node in &placed { upload(&node.vertices_f32(), node.triangles); }
/// }
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct GltfRig {
    scene: GltfScene,
    joints: Vec<GltfJointBinding>,
}

impl GltfRig {
    /// 建绑定（校验节点/轴/重复绑定，并预先验一遍静止姿态的层级合法）。
    pub fn new(scene: GltfScene, joints: Vec<GltfJointBinding>) -> Result<GltfRig, ImportError> {
        let mut driven = vec![false; scene.nodes.len()];
        let mut used_joints: Vec<usize> = Vec::with_capacity(joints.len());
        for (k, binding) in joints.iter().enumerate() {
            if binding.node >= scene.nodes.len() {
                return Err(bad(format!(
                    "joint binding {k} is out of range: node {} (scene has {} nodes)",
                    binding.node,
                    scene.nodes.len()
                )));
            }
            if driven[binding.node] {
                return Err(bad(format!(
                    "node {} is driven by more than one joint (ambiguous)",
                    binding.node
                )));
            }
            driven[binding.node] = true;
            if used_joints.contains(&binding.joint) {
                return Err(bad(format!(
                    "joint {} is bound to more than one node (ambiguous)",
                    binding.joint
                )));
            }
            used_joints.push(binding.joint);
            // 轴必须能用：零向量/非有限现在就报，别等到回放第一帧。
            Affine::from_axis_angle(binding.axis, 0.0)?;
        }
        // 层级本身必须完好（越界/环/孤儿节点）：提前报，不让 GUI 第一次回放才炸。
        scene.node_world_transforms()?;
        Ok(GltfRig { scene, joints })
    }

    /// 场景（网格/层级仍可读）。
    pub fn scene(&self) -> &GltfScene {
        &self.scene
    }

    /// 绑定表。
    pub fn joints(&self) -> &[GltfJointBinding] {
        &self.joints
    }

    /// 绑定的关节个数（= 最大关节下标 + 1；没有绑定时为 0）。
    pub fn joint_count(&self) -> usize {
        self.joints
            .iter()
            .map(|b| b.joint)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0)
    }

    /// 每个节点的世界变换（静止姿态 = 全零关节角）。
    pub fn rest_transforms(&self) -> Result<Vec<Affine>, ImportError> {
        self.scene.node_world_transforms()
    }

    fn rotations(&self, joints: &[f64]) -> Result<Vec<Option<Affine>>, ImportError> {
        let mut out: Vec<Option<Affine>> = vec![None; self.scene.nodes.len()];
        for binding in &self.joints {
            let angle = *joints.get(binding.joint).ok_or_else(|| {
                bad(format!(
                    "joints has {} values but joint {} is bound to node {}",
                    joints.len(),
                    binding.joint,
                    binding.node
                ))
            })?;
            if !angle.is_finite() {
                return Err(bad(format!(
                    "joint {} angle is not finite: {angle}",
                    binding.joint
                )));
            }
            out[binding.node] = Some(Affine::from_axis_angle(binding.axis, angle)?);
        }
        Ok(out)
    }

    /// 给定关节角（**弧度**），算每个节点的世界变换（下标与 `scene.nodes` 对齐）。
    pub fn node_world_transforms(&self, joints_rad: &[f64]) -> Result<Vec<Affine>, ImportError> {
        self.scene
            .world_transforms_with(&self.rotations(joints_rad)?)
    }

    /// 同上，但关节角是**度**（FANUC 口径：`rgx kin traj` 的 JSONL 就是度）。
    pub fn node_world_transforms_deg(
        &self,
        joints_deg: &[f64],
    ) -> Result<Vec<Affine>, ImportError> {
        self.node_world_transforms(&deg_to_rad(joints_deg))
    }

    /// 摆放**所有带网格的节点**（GUI 显示路径；`link_index` 为 `None`）。
    ///
    /// 显示路径**不校验退化三角形**（不可见的三角形不构成数据丢失）；要拿去做碰撞请走
    /// [`GltfScene::node_mesh`]（它会走 [`TriMesh`] 的完整校验）。
    pub fn place_all(&self, joints_rad: &[f64]) -> Result<Vec<PlacedNode>, ImportError> {
        let world = self.node_world_transforms(joints_rad)?;
        let mut out: Vec<PlacedNode> = Vec::new();
        for (index, node) in self.scene.nodes.iter().enumerate() {
            if node.mesh.is_none() {
                continue;
            }
            out.push(self.placed_node(index, &world, None)?);
        }
        Ok(out)
    }

    /// 按「节点 ↔ 连杆节序号」绑定摆放（`link_index` 回填，便于上层把网格和
    /// `rgx-kin` 的 `Chain::frames` 对齐）。
    pub fn place_bound(
        &self,
        bindings: &[GltfLinkBinding],
        joints_rad: &[f64],
    ) -> Result<Vec<PlacedNode>, ImportError> {
        let world = self.node_world_transforms(joints_rad)?;
        let mut out: Vec<PlacedNode> = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let node = self
                .scene
                .nodes
                .get(binding.node)
                .ok_or_else(|| bad(format!("binding node {} is out of range", binding.node)))?;
            if node.mesh.is_none() {
                return Err(bad(format!("binding node {} has no mesh", binding.node)));
            }
            out.push(self.placed_node(binding.node, &world, Some(binding.link_index))?);
        }
        Ok(out)
    }

    /// 同 [`Self::place_all`]，关节角用**度**。
    pub fn place_all_deg(&self, joints_deg: &[f64]) -> Result<Vec<PlacedNode>, ImportError> {
        self.place_all(&deg_to_rad(joints_deg))
    }

    /// 同 [`Self::place_bound`]，关节角用**度**（GUI 的主入口：`rgx kin traj` 的 JSONL 是度）。
    pub fn place_bound_deg(
        &self,
        bindings: &[GltfLinkBinding],
        joints_deg: &[f64],
    ) -> Result<Vec<PlacedNode>, ImportError> {
        self.place_bound(bindings, &deg_to_rad(joints_deg))
    }

    fn placed_node(
        &self,
        node_index: usize,
        world: &[Affine],
        link_index: Option<usize>,
    ) -> Result<PlacedNode, ImportError> {
        let node = &self.scene.nodes[node_index];
        let mesh_index = node
            .mesh
            .ok_or_else(|| bad(format!("node {node_index} has no mesh")))?;
        let mesh = self
            .scene
            .meshes
            .get(mesh_index)
            .ok_or_else(|| bad(format!("node {node_index} references mesh {mesh_index}")))?;
        let transform = world[node_index];
        let mut vertices: Vec<[f64; 3]> = Vec::new();
        let mut triangles = 0usize;
        for primitive in &mesh.primitives {
            vertices.reserve(primitive.indices.len());
            for tri in primitive.indices.as_chunks::<3>().0 {
                for &index in tri {
                    let p = primitive.positions.get(index as usize).ok_or_else(|| {
                        bad(format!(
                            "mesh {mesh_index} index {index} is out of range ({} vertices)",
                            primitive.positions.len()
                        ))
                    })?;
                    let placed = transform.apply_point(*p);
                    if !(placed[0].is_finite() && placed[1].is_finite() && placed[2].is_finite()) {
                        return Err(ImportError::NonFiniteCoordinate(format!(
                            "mesh {mesh_index} node {node_index} transformed vertex is not finite: {placed:?}"
                        )));
                    }
                    vertices.push(placed);
                }
                triangles += 1;
            }
        }
        Ok(PlacedNode {
            node: node_index,
            link_index,
            world: transform,
            vertices,
            triangles,
        })
    }
}

/// 度 → 弧度（关节角只在这里换算一次，避免上层各写一遍符号口径）。
fn deg_to_rad(joints_deg: &[f64]) -> Vec<f64> {
    joints_deg.iter().map(|d| d.to_radians()).collect()
}

impl GltfScene {
    /// 每个节点的**累积**变换（根→节点），下标与 [`Self::nodes`] 对齐。
    ///
    /// 这是**静止姿态**（所有关节角 = 0）。要按关节角动起来用 [`GltfRig`]。
    ///
    /// 坏数据（越界子节点 / 环 / 一个节点挂在两个父下 / 旋不上的孤儿节点）一律报错，
    /// 不静默跳节点。
    pub fn node_world_transforms(&self) -> Result<Vec<Affine>, ImportError> {
        self.world_transforms_with(&[])
    }

    /// 每个节点的累积变换，但允许给某些节点**左乘**一个额外旋转（关节）。
    ///
    /// `joint_rotations[i]` 是第 `i` 个节点自己的关节旋转（绕该节点原点），
    /// 语义：`local' = R_joint · local`，然后 `world = parent_world · local'`。
    /// 空切片 / 缺项 = 该节点没有关节（静止）。
    fn world_transforms_with(
        &self,
        joint_rotations: &[Option<Affine>],
    ) -> Result<Vec<Affine>, ImportError> {
        let mut out: Vec<Option<Affine>> = vec![None; self.nodes.len()];
        // 显式栈：坏文件可能很深，递归没有上限风险。
        let mut stack: Vec<(usize, Affine)> = self
            .roots
            .iter()
            .map(|&r| (r, Affine::identity()))
            .collect();
        while let Some((index, parent_world)) = stack.pop() {
            let node = self
                .nodes
                .get(index)
                .ok_or_else(|| bad(format!("root node {index} is out of range")))?;
            if out[index].is_some() {
                return Err(bad(format!(
                    "node {index} is reachable twice (cycle or two parents)"
                )));
            }
            let local = match joint_rotations.get(index).copied().flatten() {
                Some(rotation) => rotation.compose(&node.transform),
                None => node.transform,
            };
            let world = parent_world.compose(&local);
            world.check_finite()?;
            out[index] = Some(world);
            for &child in &node.children {
                if child >= self.nodes.len() {
                    return Err(bad(format!(
                        "node {index} lists child {child} but only {} nodes exist",
                        self.nodes.len()
                    )));
                }
                stack.push((child, world));
            }
        }
        let missing: Vec<usize> = out
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_none())
            .map(|(i, _)| i)
            .collect();
        if !missing.is_empty() {
            return Err(bad(format!(
                "nodes {missing:?} are not reachable from the scene roots (orphan nodes)"
            )));
        }
        Ok(out
            .into_iter()
            .map(|v| v.unwrap_or_else(Affine::identity))
            .collect())
    }

    /// 导入统计（按实例计）。
    pub fn stats(&self) -> GltfStats {
        let mut stats = GltfStats {
            nodes: self.nodes.len(),
            meshes: self.meshes.len(),
            ..GltfStats::default()
        };
        for node in &self.nodes {
            let Some(mesh_index) = node.mesh else {
                continue;
            };
            stats.mesh_nodes += 1;
            if let Some(mesh) = self.meshes.get(mesh_index) {
                for primitive in &mesh.primitives {
                    stats.primitives += 1;
                    stats.triangles += primitive.indices.len() / 3;
                    stats.vertices += primitive.positions.len();
                }
            }
        }
        stats
    }

    /// 把某节点的网格烘成一块 [`TriMesh`]（多图元合并；`space` 决定烘不烘祖先变换）。
    ///
    /// 非刚体的 `scale` 一律乘进顶点：这样下游拿到的就是**刚体**坐标系里的几何，
    /// [`Transform`] 的语义不用被稀释。
    pub fn node_mesh(
        &self,
        node: usize,
        space: BindSpace,
        options: &ImportOptions,
    ) -> Result<TriMesh, ImportError> {
        let entry = self.nodes.get(node).ok_or_else(|| {
            bad(format!(
                "node {node} is out of range ({} nodes)",
                self.nodes.len()
            ))
        })?;
        let mesh_index = entry
            .mesh
            .ok_or_else(|| bad(format!("node {node} has no mesh")))?;
        let mesh = self.meshes.get(mesh_index).ok_or_else(|| {
            bad(format!(
                "node {node} references mesh {mesh_index} but only {} meshes exist",
                self.meshes.len()
            ))
        })?;
        let transform = match space {
            BindSpace::Local => entry.transform,
            BindSpace::Cumulative => self.node_world_transforms()?[node],
        };
        let mut triangles: Vec<crate::Triangle> = Vec::new();
        for primitive in &mesh.primitives {
            for tri in primitive.indices.as_chunks::<3>().0 {
                let mut corners = [[0.0f64; 3]; 3];
                for (k, &index) in tri.iter().enumerate() {
                    let p = primitive.positions.get(index as usize).ok_or_else(|| {
                        bad(format!(
                            "mesh {mesh_index} index {index} is out of range ({} vertices)",
                            primitive.positions.len()
                        ))
                    })?;
                    corners[k] = transform.apply_point(*p);
                }
                triangles.push(corners);
            }
        }
        if triangles.is_empty() {
            return Err(ImportError::Empty);
        }
        Ok(build_from_triangles(triangles, options)?.mesh)
    }
}

/// 场景里所有带网格节点的并集网格（烘到场景空间）。
fn bake_union(scene: &GltfScene, options: &ImportOptions) -> Result<Imported, ImportError> {
    let world = scene.node_world_transforms()?;
    let mut triangles: Vec<crate::Triangle> = Vec::new();
    for (node_index, node) in scene.nodes.iter().enumerate() {
        let Some(mesh_index) = node.mesh else {
            continue;
        };
        let mesh = scene
            .meshes
            .get(mesh_index)
            .ok_or_else(|| bad(format!("node {node_index} references mesh {mesh_index}")))?;
        let transform = world[node_index];
        for primitive in &mesh.primitives {
            for tri in primitive.indices.as_chunks::<3>().0 {
                let mut corners = [[0.0f64; 3]; 3];
                for (k, &index) in tri.iter().enumerate() {
                    let p = primitive.positions.get(index as usize).ok_or_else(|| {
                        bad(format!(
                            "mesh {mesh_index} index {index} is out of range ({} vertices)",
                            primitive.positions.len()
                        ))
                    })?;
                    corners[k] = transform.apply_point(*p);
                }
                triangles.push(corners);
            }
        }
    }
    if triangles.is_empty() {
        return Err(ImportError::Empty);
    }
    build_from_triangles(triangles, options)
}

/// GLB 头：magic + version + total length。
const GLB_MAGIC: &[u8; 4] = b"glTF";
/// GLB chunk 类型：JSON。
const CHUNK_JSON: u32 = 0x4E4F_534A;
/// GLB chunk 类型：BIN。
const CHUNK_BIN: u32 = 0x004E_4942;

/// 拆容器：GLB ⇒ (JSON 文本, Optional BIN 块)；纯 JSON ⇒ (原文本, None)。
fn split_container<'a>(
    bytes: &'a [u8],
    warnings: &mut Vec<String>,
) -> Result<(String, Option<&'a [u8]>), ImportError> {
    if bytes.starts_with(GLB_MAGIC) {
        if bytes.len() < 12 {
            return Err(bad("GLB header is truncated (needs 12 bytes)"));
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != 2 {
            return Err(bad(format!(
                "GLB version {version} is not supported (only 2)"
            )));
        }
        let declared = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        if declared != bytes.len() {
            return Err(bad(format!(
                "GLB header declares {declared} bytes but the file has {}",
                bytes.len()
            )));
        }
        let mut cursor = 12usize;
        let mut json_chunk: Option<&[u8]> = None;
        let mut bin_chunk: Option<&[u8]> = None;
        while cursor < bytes.len() {
            if cursor + 8 > bytes.len() {
                return Err(bad("GLB chunk header is truncated"));
            }
            let len = u32::from_le_bytes([
                bytes[cursor],
                bytes[cursor + 1],
                bytes[cursor + 2],
                bytes[cursor + 3],
            ]) as usize;
            let kind = u32::from_le_bytes([
                bytes[cursor + 4],
                bytes[cursor + 5],
                bytes[cursor + 6],
                bytes[cursor + 7],
            ]);
            let start = cursor + 8;
            let end = start
                .checked_add(len)
                .ok_or_else(|| bad("GLB chunk length overflows"))?;
            if end > bytes.len() {
                return Err(bad(format!(
                    "GLB chunk at byte {cursor} declares {len} bytes but only {} remain",
                    bytes.len() - start
                )));
            }
            let payload = &bytes[start..end];
            match kind {
                CHUNK_JSON => {
                    if json_chunk.is_some() {
                        return Err(bad("GLB has more than one JSON chunk"));
                    }
                    json_chunk = Some(payload);
                }
                CHUNK_BIN => {
                    if bin_chunk.is_some() {
                        return Err(bad("GLB has more than one BIN chunk"));
                    }
                    bin_chunk = Some(payload);
                }
                other => warnings.push(format!(
                    "ignored unknown GLB chunk 0x{other:08x} ({len} bytes)"
                )),
            }
            cursor = end;
        }
        let json_chunk = json_chunk.ok_or_else(|| bad("GLB has no JSON chunk"))?;
        // JSON chunk 按规范用空格填充到 4 字节；有的生成器用 \0，一并容忍。
        let text = std::str::from_utf8(json_chunk)
            .map_err(|_| bad("GLB JSON chunk is not UTF-8"))?
            .trim_end_matches(['\0', ' ', '\t', '\r', '\n'])
            .to_string();
        return Ok((text, bin_chunk));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| bad("glTF JSON is not UTF-8 (or this is not a GLB: no 'glTF' magic)"))?;
    Ok((text.to_string(), None))
}

/// JSON 文本 → [`GltfScene`]。
fn parse_scene(
    text: &str,
    bin: Option<&[u8]>,
    base_dir: Option<&Path>,
    warnings: &mut Vec<String>,
) -> Result<GltfScene, ImportError> {
    let doc = json::parse(text).map_err(bad)?;

    let asset = doc
        .get("asset")
        .ok_or_else(|| bad("glTF is missing the required 'asset' object"))?;
    let version = asset
        .get("version")
        .and_then(Json::as_str)
        .ok_or_else(|| bad("glTF 'asset.version' is missing"))?;
    if !version.starts_with("2.") {
        return Err(bad(format!(
            "glTF version '{version}' is not supported (only 2.x)"
        )));
    }
    let generator = asset
        .get("generator")
        .and_then(Json::as_str)
        .map(str::to_string);

    // 明确不支持、但必须让调用方看见的项——**先于** buffer 解析，
    // 否则坏文件会先撞上「buffer 读不到」，把真正的「不支持」掩盖掉。
    let skins = doc
        .get("skins")
        .and_then(Json::as_array)
        .map(<[_]>::len)
        .unwrap_or(0);
    if skins > 0 {
        return Err(bad(format!(
            "skins/bones are not supported ({skins} skins): a skinned mesh would be misread as a static one"
        )));
    }
    let animations = doc
        .get("animations")
        .and_then(Json::as_array)
        .map(<[_]>::len)
        .unwrap_or(0);
    if animations > 0 {
        warnings.push(format!(
            "ignored {animations} glTF animations: joint motion is driven by FK (rgx-kin), not by glTF channels"
        ));
    }
    if let Some(used) = doc.get("extensionsUsed").and_then(Json::as_array) {
        for name in used.iter().filter_map(Json::as_str) {
            if !matches!(name, "KHR_materials_pbrSpecularGlossiness") {
                warnings.push(format!("ignored unsupported glTF extension '{name}'"));
            }
        }
    }
    if doc
        .get("materials")
        .and_then(Json::as_array)
        .is_some_and(|m| !m.is_empty())
    {
        warnings.push("glTF materials are not parsed: only material indices are kept".to_string());
    }

    let buffers = read_buffers(&doc, bin, base_dir)?;
    let views = read_buffer_views(&doc, &buffers)?;
    let accessors = read_accessors(&doc)?;
    let decoder = Decoder {
        accessors: &accessors,
        views: &views,
        buffers: &buffers,
    };

    let meshes = read_meshes(&doc, &decoder)?;
    let nodes = read_nodes(&doc)?;
    let (roots, scene_name) = read_scene(&doc, &nodes)?;

    Ok(GltfScene {
        nodes,
        meshes,
        roots,
        scene_name,
        generator,
    })
}

/// `buffers`：GLB 的 BIN 块、内嵌 `data:` URI、或相对路径外部文件。
fn read_buffers(
    doc: &Json,
    bin: Option<&[u8]>,
    base_dir: Option<&Path>,
) -> Result<Vec<Vec<u8>>, ImportError> {
    let Some(entries) = doc.get("buffers").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let declared = entry
            .get("byteLength")
            .and_then(Json::as_usize)
            .ok_or_else(|| bad(format!("buffers[{index}].byteLength is missing")))?;
        let data = match entry.get("uri").and_then(Json::as_str) {
            Some(uri) => {
                if uri.starts_with("data:") {
                    // 只支持 `data:<mime>;base64,<payload>`（分隔符是 `;base64,`，不是 `,base64,`）。
                    let payload = uri.split_once(";base64,").map(|(_, p)| p).ok_or_else(|| {
                        bad(format!(
                            "buffers[{index}] data URI must be 'data:...;base64,<payload>' (non-base64 data URIs are not supported)"
                        ))
                    })?;
                    decode_base64(payload).map_err(|e| bad(format!("buffers[{index}]: {e}")))?
                } else {
                    let dir = base_dir.ok_or_else(|| {
                        bad(format!(
                            "buffers[{index}] points at external file '{uri}' but no base directory is known"
                        ))
                    })?;
                    let path = resolve_external_buffer(index, uri, dir)?;
                    std::fs::read(&path).map_err(|e| {
                        bad(format!(
                            "buffers[{index}] cannot read external file '{uri}' relative to base directory '{}': {e}",
                            dir.display()
                        ))
                    })?
                }
            }
            None => {
                // 无 uri ⇒ 必须是 GLB 的 BIN 块；只能有一个这样的 buffer。
                if index != 0 {
                    return Err(bad(format!(
                        "buffers[{index}] has no 'uri' but only buffer 0 may use the GLB BIN chunk"
                    )));
                }
                bin.map(<[u8]>::to_vec)
                    .ok_or_else(|| bad("buffers[0] has no 'uri' and the file has no BIN chunk"))?
            }
        };
        if data.len() < declared {
            return Err(bad(format!(
                "buffers[{index}] declares {declared} bytes but only {} are available",
                data.len()
            )));
        }
        out.push(data);
    }
    Ok(out)
}

/// 校验并解析 glTF 外部 buffer URI：只允许 `base_dir` 内的相对路径。
///
/// 先在词法层拒绝空 URI、NUL、URL scheme、绝对路径/Windows 前缀（含 UNC）与
/// 任一 `..` 路径组件（`/` 与 `\\` 都按分隔符处理，`foo..bar.bin` 不受影响），
/// 再对 `base_dir` 与目标文件 canonicalize 后检查 `starts_with` 防符号链接逃逸。
fn resolve_external_buffer(
    index: usize,
    uri: &str,
    dir: &Path,
) -> Result<std::path::PathBuf, ImportError> {
    let rejected = |reason: &str| {
        bad(format!(
            "buffers[{index}] external uri '{uri}' escapes base directory: only relative paths inside the base directory are allowed ({reason})"
        ))
    };
    if uri.is_empty() {
        return Err(rejected("empty URI"));
    }
    if uri.contains('\0') {
        return Err(rejected("URI contains NUL"));
    }
    if uri.contains("://") {
        return Err(rejected("URL scheme is not allowed"));
    }
    if uri.starts_with('/') || uri.starts_with('\\') {
        return Err(rejected("absolute path/root or UNC is not allowed"));
    }
    let bytes = uri.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(rejected("Windows drive prefix is not allowed"));
    }
    if uri.split(['/', '\\']).any(|part| part == "..") {
        return Err(rejected("parent-directory '..' component is not allowed"));
    }

    let canonical_base = std::fs::canonicalize(dir).map_err(|e| {
        bad(format!(
            "buffers[{index}] external uri '{uri}' cannot resolve base directory '{}' for relative path lookup: {e}",
            dir.display()
        ))
    })?;
    let path = dir.join(uri);
    let canonical_target = std::fs::canonicalize(&path).map_err(|e| {
        bad(format!(
            "buffers[{index}] cannot resolve external file '{uri}' relative to base directory '{}': {e}",
            dir.display()
        ))
    })?;
    if !canonical_target.starts_with(&canonical_base) {
        return Err(rejected(
            "resolved path is outside base directory (possible symlink escape)",
        ));
    }
    Ok(canonical_target)
}

#[derive(Debug, Clone)]
struct ViewSpec {
    buffer: usize,
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

/// `bufferViews`。
fn read_buffer_views(doc: &Json, buffers: &[Vec<u8>]) -> Result<Vec<ViewSpec>, ImportError> {
    let Some(entries) = doc.get("bufferViews").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let buffer = entry
            .get("buffer")
            .and_then(Json::as_usize)
            .ok_or_else(|| bad(format!("bufferViews[{index}].buffer is missing")))?;
        let data = buffers.get(buffer).ok_or_else(|| {
            bad(format!(
                "bufferViews[{index}] references missing buffer {buffer}"
            ))
        })?;
        let byte_offset = match entry.get("byteOffset") {
            None => 0,
            Some(value) => read_usize_strict(value).ok_or_else(|| {
                bad(format!(
                    "bufferViews[{index}].byteOffset overflows usize or is not a non-negative integer"
                ))
            })?,
        };
        let byte_length = match entry.get("byteLength") {
            None => return Err(bad(format!("bufferViews[{index}].byteLength is missing"))),
            Some(value) => read_usize_strict(value).ok_or_else(|| {
                bad(format!(
                    "bufferViews[{index}].byteLength overflows usize or is not a non-negative integer"
                ))
            })?,
        };
        let end = byte_offset.checked_add(byte_length).ok_or_else(|| {
            bad(format!(
                "bufferViews[{index}] byteOffset {byte_offset} + byteLength {byte_length} overflows usize"
            ))
        })?;
        if end > data.len() {
            return Err(bad(format!(
                "bufferViews[{index}] spans {}..{} but buffer {buffer} has {} bytes",
                byte_offset,
                end,
                data.len()
            )));
        }
        let byte_stride = entry.get("byteStride").and_then(Json::as_usize);
        if byte_stride == Some(0) {
            return Err(bad(format!("bufferViews[{index}].byteStride is 0")));
        }
        out.push(ViewSpec {
            buffer,
            byte_offset,
            byte_length,
            byte_stride,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct AccessorSpec {
    buffer_view: Option<usize>,
    byte_offset: usize,
    component_type: u32,
    count: usize,
    ty: String,
}

/// `accessors`（`sparse` 明确不支持）。
fn read_accessors(doc: &Json) -> Result<Vec<AccessorSpec>, ImportError> {
    let Some(entries) = doc.get("accessors").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        if entry.get("sparse").is_some() {
            return Err(bad(format!(
                "accessors[{index}] uses 'sparse' which is not supported"
            )));
        }
        out.push(AccessorSpec {
            buffer_view: entry.get("bufferView").and_then(Json::as_usize),
            byte_offset: entry
                .get("byteOffset")
                .and_then(Json::as_usize)
                .unwrap_or(0),
            component_type: entry
                .get("componentType")
                .and_then(Json::as_usize)
                .ok_or_else(|| bad(format!("accessors[{index}].componentType is missing")))?
                as u32,
            count: entry
                .get("count")
                .and_then(Json::as_usize)
                .ok_or_else(|| bad(format!("accessors[{index}].count is missing")))?,
            ty: entry
                .get("type")
                .and_then(Json::as_str)
                .ok_or_else(|| bad(format!("accessors[{index}].type is missing")))?
                .to_string(),
        });
    }
    Ok(out)
}

/// accessor 读取器（含 stride / 越界校验）。
struct Decoder<'d> {
    accessors: &'d [AccessorSpec],
    views: &'d [ViewSpec],
    buffers: &'d [Vec<u8>],
}

impl<'d> Decoder<'d> {
    fn accessor(&self, index: usize, what: &str) -> Result<&AccessorSpec, ImportError> {
        self.accessors
            .get(index)
            .ok_or_else(|| bad(format!("{what} references missing accessor {index}")))
    }

    /// 返回 (数据切片, 起始偏移, stride)。
    fn span(
        &self,
        accessor: &AccessorSpec,
        element_size: usize,
    ) -> Result<(&'d [u8], usize, usize), ImportError> {
        let view_index = accessor
            .buffer_view
            .ok_or_else(|| bad("accessor without 'bufferView' is not supported"))?;
        let view = self.views.get(view_index).ok_or_else(|| {
            bad(format!(
                "accessor references missing bufferView {view_index}"
            ))
        })?;
        let stride = view.byte_stride.unwrap_or(element_size);
        if stride < element_size {
            return Err(bad(format!(
                "bufferView {view_index} byteStride {stride} is smaller than element size {element_size}"
            )));
        }
        let needed = accessor
            .byte_offset
            .checked_add(
                stride
                    .checked_mul(accessor.count.saturating_sub(1))
                    .ok_or_else(|| bad("accessor span overflows"))?,
            )
            .and_then(|v| v.checked_add(element_size))
            .ok_or_else(|| bad("accessor span overflows"))?;
        if needed > view.byte_length {
            return Err(bad(format!(
                "accessor needs {needed} bytes but bufferView {view_index} has {}",
                view.byte_length
            )));
        }
        let data = self
            .buffers
            .get(view.buffer)
            .ok_or_else(|| bad(format!("bufferView {view_index} references missing buffer")))?;
        Ok((data, view.byte_offset, stride))
    }

    /// VEC3 浮点属性（`POSITION` / `NORMAL`）。
    fn vec3(&self, index: usize, what: &str) -> Result<Vec<[f64; 3]>, ImportError> {
        let accessor = self.accessor(index, what)?;
        if accessor.ty != "VEC3" {
            return Err(bad(format!(
                "{what} (accessor {index}) must be VEC3, got '{}'",
                accessor.ty
            )));
        }
        if accessor.component_type != COMPONENT_FLOAT {
            return Err(bad(format!(
                "{what} (accessor {index}) must use FLOAT (5126), got {}",
                accessor.component_type
            )));
        }
        let (data, offset, stride) = self.span(accessor, 12)?;
        let mut out = Vec::with_capacity(accessor.count);
        for i in 0..accessor.count {
            let base = offset + accessor.byte_offset + i * stride;
            let mut p = [0.0f64; 3];
            for (k, cell) in p.iter_mut().enumerate() {
                let o = base + 4 * k;
                let value =
                    f32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as f64;
                if !value.is_finite() {
                    return Err(ImportError::NonFiniteCoordinate(format!(
                        "{what} (accessor {index}) element {i} component {k} is not finite: {value}"
                    )));
                }
                *cell = value;
            }
            out.push(p);
        }
        Ok(out)
    }

    /// 三角形索引（u8 / u16 / u32）。
    fn indices(&self, index: usize, what: &str) -> Result<Vec<u32>, ImportError> {
        let accessor = self.accessor(index, what)?;
        if accessor.ty != "SCALAR" {
            return Err(bad(format!(
                "{what} (accessor {index}) must be SCALAR, got '{}'",
                accessor.ty
            )));
        }
        let width = match accessor.component_type {
            COMPONENT_U8 => 1,
            COMPONENT_U16 => 2,
            COMPONENT_U32 => 4,
            other => {
                return Err(bad(format!(
                    "{what} (accessor {index}) uses component type {other}; indices must be unsigned (5121/5123/5125)"
                )));
            }
        };
        let (data, offset, stride) = self.span(accessor, width)?;
        let mut out = Vec::with_capacity(accessor.count);
        for i in 0..accessor.count {
            let base = offset + accessor.byte_offset + i * stride;
            let value = match width {
                1 => data[base] as u32,
                2 => u32::from(u16::from_le_bytes([data[base], data[base + 1]])),
                _ => {
                    u32::from_le_bytes([data[base], data[base + 1], data[base + 2], data[base + 3]])
                }
            };
            out.push(value);
        }
        Ok(out)
    }
}

/// `meshes` / `primitives`。
fn read_meshes(doc: &Json, decoder: &Decoder<'_>) -> Result<Vec<GltfMesh>, ImportError> {
    let Some(entries) = doc.get("meshes").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (mesh_index, entry) in entries.iter().enumerate() {
        let primitives = entry
            .get("primitives")
            .and_then(Json::as_array)
            .ok_or_else(|| bad(format!("meshes[{mesh_index}].primitives is missing")))?;
        let mut built = Vec::with_capacity(primitives.len());
        for (prim_index, primitive) in primitives.iter().enumerate() {
            let what = format!("meshes[{mesh_index}].primitives[{prim_index}]");
            if let Some(ext) = primitive.get("extensions").and_then(Json::as_object) {
                for (name, _) in ext {
                    if name.contains("draco") || name.contains("meshopt") {
                        return Err(bad(format!(
                            "{what} uses compressed geometry extension '{name}' which is not supported"
                        )));
                    }
                }
            }
            let mode = primitive
                .get("mode")
                .and_then(Json::as_usize)
                .unwrap_or(MODE_TRIANGLES as usize) as u32;
            if mode != MODE_TRIANGLES {
                return Err(bad(format!(
                    "{what} has mode {mode}; only TRIANGLES (4) is supported"
                )));
            }
            let attributes = primitive
                .get("attributes")
                .ok_or_else(|| bad(format!("{what}.attributes is missing")))?;
            let position_index = attributes
                .get("POSITION")
                .and_then(Json::as_usize)
                .ok_or_else(|| bad(format!("{what} has no POSITION attribute")))?;
            let positions = decoder.vec3(position_index, &format!("{what}.POSITION"))?;
            let normals = match attributes.get("NORMAL").and_then(Json::as_usize) {
                Some(index) => decoder.vec3(index, &format!("{what}.NORMAL"))?,
                None => Vec::new(),
            };
            if !normals.is_empty() && normals.len() != positions.len() {
                return Err(bad(format!(
                    "{what} has {} normals for {} positions",
                    normals.len(),
                    positions.len()
                )));
            }
            let indices = match primitive.get("indices").and_then(Json::as_usize) {
                Some(index) => decoder.indices(index, &format!("{what}.indices"))?,
                None => (0..positions.len() as u32).collect(),
            };
            if indices.len() % 3 != 0 {
                return Err(bad(format!(
                    "{what} has {} indices, which is not a multiple of 3",
                    indices.len()
                )));
            }
            // 建网格时立刻校验索引上界：坏文件不该等到烘焙才炸。
            if let Some(&bad_index) = indices.iter().find(|i| **i as usize >= positions.len()) {
                return Err(bad(format!(
                    "{what} index {bad_index} is out of range ({} vertices)",
                    positions.len()
                )));
            }
            built.push(GltfPrimitive {
                positions,
                normals,
                indices,
                material: primitive.get("material").and_then(Json::as_usize),
            });
        }
        out.push(GltfMesh {
            name: entry.get("name").and_then(Json::as_str).map(str::to_string),
            primitives: built,
        });
    }
    Ok(out)
}

/// `nodes`（`matrix` 与 TRS 二选一，同时出现按规范视为非法）。
fn read_nodes(doc: &Json) -> Result<Vec<GltfNode>, ImportError> {
    let Some(entries) = doc.get("nodes").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let children = entry
            .get("children")
            .and_then(Json::as_array)
            .map(|list| {
                list.iter()
                    .enumerate()
                    .map(|(k, child)| {
                        child.as_usize().ok_or_else(|| {
                            bad(format!("nodes[{index}].children[{k}] is not an index"))
                        })
                    })
                    .collect::<Result<Vec<usize>, ImportError>>()
            })
            .transpose()?
            .unwrap_or_default();
        let transform = match entry.get("matrix") {
            Some(matrix) => {
                if entry.get("translation").is_some()
                    || entry.get("rotation").is_some()
                    || entry.get("scale").is_some()
                {
                    return Err(bad(format!(
                        "nodes[{index}] has both 'matrix' and TRS fields (not allowed by glTF)"
                    )));
                }
                let values = read_numbers(matrix, 16, &format!("nodes[{index}].matrix"))?;
                Affine::from_matrix_column_major(&values)?
            }
            None => {
                let translation =
                    read_vec3_field(entry, "translation", &format!("nodes[{index}]"))?
                        .unwrap_or([0.0; 3]);
                let scale = read_vec3_field(entry, "scale", &format!("nodes[{index}]"))?
                    .unwrap_or([1.0; 3]);
                let rotation = match entry.get("rotation") {
                    Some(value) => {
                        let v = read_numbers(value, 4, &format!("nodes[{index}].rotation"))?;
                        [v[0], v[1], v[2], v[3]]
                    }
                    None => [0.0, 0.0, 0.0, 1.0],
                };
                Affine::from_trs(translation, rotation, scale)?
            }
        };
        out.push(GltfNode {
            name: entry.get("name").and_then(Json::as_str).map(str::to_string),
            mesh: entry.get("mesh").and_then(Json::as_usize),
            children,
            transform,
        });
    }
    Ok(out)
}

/// `scenes`：取 `scene` 指定的那一幕；无 `scenes` 时用「不是任何节点子节点」的节点。
fn read_scene(doc: &Json, nodes: &[GltfNode]) -> Result<(Vec<usize>, Option<String>), ImportError> {
    match doc.get("scenes").and_then(Json::as_array) {
        Some(scenes) => {
            if scenes.is_empty() {
                return Err(bad("glTF 'scenes' is empty"));
            }
            let index = doc.get("scene").and_then(Json::as_usize).unwrap_or(0);
            let scene = scenes.get(index).ok_or_else(|| {
                bad(format!(
                    "'scene' is {index} but there are {} scenes",
                    scenes.len()
                ))
            })?;
            let roots = scene
                .get("nodes")
                .and_then(Json::as_array)
                .map(|list| {
                    list.iter()
                        .enumerate()
                        .map(|(k, node)| {
                            node.as_usize().ok_or_else(|| {
                                bad(format!("scenes[{index}].nodes[{k}] is not an index"))
                            })
                        })
                        .collect::<Result<Vec<usize>, ImportError>>()
                })
                .transpose()?
                .unwrap_or_default();
            for &root in &roots {
                if root >= nodes.len() {
                    return Err(bad(format!(
                        "scene root node {root} is out of range ({} nodes)",
                        nodes.len()
                    )));
                }
            }
            let name = scene.get("name").and_then(Json::as_str).map(str::to_string);
            Ok((roots, name))
        }
        None => {
            let mut has_parent = vec![false; nodes.len()];
            for node in nodes {
                for &child in &node.children {
                    if child < has_parent.len() {
                        has_parent[child] = true;
                    }
                }
            }
            Ok(((0..nodes.len()).filter(|i| !has_parent[*i]).collect(), None))
        }
    }
}

/// Strict non-negative integer for size/offset fields: invalid or overflowing values
/// must error instead of silently falling back to 0.
fn read_usize_strict(value: &Json) -> Option<usize> {
    let n = value.as_f64()?;
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 {
        return None;
    }
    let max_exclusive = ((usize::MAX as u128) + 1) as f64;
    if n >= max_exclusive {
        return None;
    }
    Some(n as usize)
}

fn read_numbers(value: &Json, count: usize, what: &str) -> Result<Vec<f64>, ImportError> {
    let list = value
        .as_array()
        .ok_or_else(|| bad(format!("{what} must be an array of {count} numbers")))?;
    if list.len() != count {
        return Err(bad(format!(
            "{what} needs {count} numbers, got {}",
            list.len()
        )));
    }
    list.iter()
        .enumerate()
        .map(|(k, v)| {
            v.as_f64()
                .ok_or_else(|| bad(format!("{what}[{k}] is not a number")))
        })
        .collect()
}

fn read_vec3_field(entry: &Json, key: &str, what: &str) -> Result<Option<[f64; 3]>, ImportError> {
    match entry.get(key) {
        None => Ok(None),
        Some(value) => {
            let v = read_numbers(value, 3, &format!("{what}.{key}"))?;
            Ok(Some([v[0], v[1], v[2]]))
        }
    }
}

/// base64 解码（标准字母表 + `=` 填充；只用于 glTF 的 `data:` URI）。
fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0u32;
    let mut padding = 0usize;
    for (pos, &b) in bytes.iter().enumerate() {
        let value = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            other => {
                return Err(format!(
                    "base64 payload has invalid byte 0x{other:02x} at offset {pos}"
                ));
            }
        };
        if padding > 0 {
            return Err("base64 payload has data after padding".into());
        }
        acc = (acc << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if bits >= 6 {
        return Err("base64 payload has a dangling group".into());
    }
    Ok(out)
}

/// 统一构造 glTF 相关错误（带 `glTF` 前缀，错误类别可机器识别）。
fn bad(reason: impl Into<String>) -> ImportError {
    ImportError::Gltf(reason.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 仓内合成臂夹具（7 节单位圆柱臂，1 mesh × 7 nodes）。
    fn synth_arm_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth_arm.glb")
    }

    fn load_synth_arm() -> GltfImport {
        import_gltf_path(&synth_arm_path(), &ImportOptions::default()).expect("synth_arm.glb")
    }

    #[test]
    fn synth_arm_glb_imports_with_bench_counts() {
        let imported = load_synth_arm();
        let stats = imported.scene.stats();
        // 口径对齐 crates/rgx-viz/src/bench.rs：SYNTH_ARM_TRIS = 1680（240/mesh × 7 nodes），
        // SYNTH_ARM_VERTS = 889（127/节 × 7 nodes）。
        assert_eq!(stats.triangles, 1680, "三角形数必须与 bench 口径一致");
        assert_eq!(stats.vertices, 889, "顶点数必须与 bench 口径一致");
        assert_eq!(stats.nodes, 7);
        assert_eq!(stats.mesh_nodes, 7);
        assert_eq!(stats.meshes, 1, "一个 mesh 被 7 个节点实例化");
        assert_eq!(stats.primitives, 7);
        // 并集网格与「一个网格」的旧口径同构：**三角形汤**（每个三角形 3 个独立顶点，
        // 与 STL 导入同口径）⇒ 顶点数 = 1680×3 = 5040。
        // 889 是**授权顶点数**（每节 127 × 7），已在上面 `stats.vertices` 单独断言：
        // 两个量不同（汤 vs 压缩后的顶点表），不要互比。
        assert_eq!(imported.union.mesh.triangle_count(), 1680);
        assert_eq!(imported.union.mesh.vertices().len(), 1680 * 3);
        assert_eq!(imported.union.source_triangles, 1680);
        assert_eq!(imported.union.dropped_degenerate, 0);
        // 每个图元都要有法线（生成器写了 NORMAL）。
        for mesh in &imported.scene.meshes {
            for primitive in &mesh.primitives {
                assert_eq!(primitive.normals.len(), primitive.positions.len());
                assert_eq!(primitive.indices.len(), 240 * 3);
            }
        }
        assert!(
            imported.warnings.is_empty(),
            "干净夹具不该有降级项：{:?}",
            imported.warnings
        );
    }

    #[test]
    fn synth_arm_node_transforms_match_the_file() {
        let imported = load_synth_arm();
        let scene = &imported.scene;
        assert_eq!(scene.scene_name, None);
        assert_eq!(scene.roots, (0..7).collect::<Vec<usize>>());
        assert!(
            scene
                .generator
                .as_ref()
                .is_some_and(|g| g.contains("gen_synth_arm_gltf")),
            "{:?}",
            scene.generator
        );
        let world = scene.node_world_transforms().expect("world transforms");
        for (k, node) in scene.nodes.iter().enumerate() {
            assert_eq!(node.mesh, Some(0));
            assert!(node.children.is_empty(), "夹具是扁平 7 根节点");
            let radius = 0.35 + 0.02 * k as f64;
            // 生成器写的是 `1.4 * k`（f64 往返后可能差 1 ulp，故用紧容差而非相等）。
            assert!(
                (node.transform.translation[0] - 1.4 * k as f64).abs() < 1e-12,
                "node {k} translation {:?}",
                node.transform.translation
            );
            assert_eq!(node.transform.translation[1..], [0.0, 0.0]);
            // 节点本地是纯缩放：linear 的对角必须是 (radius, 0.55, radius)，非对角为 0。
            for (i, row) in node.transform.linear.iter().enumerate() {
                let expected = if i == 1 { 0.55 } else { radius };
                assert!(
                    (row[i] - expected).abs() < 1e-12,
                    "node {k} linear[{i}][{i}] = {}, expected {expected}",
                    row[i]
                );
                for (j, cell) in row.iter().enumerate() {
                    if i != j {
                        assert!(cell.abs() < 1e-15, "node {k} linear[{i}][{j}] = {cell}");
                    }
                }
            }
            // 根节点的累积变换 = 本地变换（没有祖先）。
            assert_eq!(world[k], node.transform);
            // 非刚体（带 scale）⇒ `rigid()` 必须诚实地给 None，不许硬塞进 Transform。
            assert!(node.transform.rigid().is_none());
        }
    }

    #[test]
    fn node_only_import_accepts_a_mesh_less_scene() {
        // 「自研场景帧表」的第一版场景**只有节点、没有几何**（G2.4）。
        // 走 import_gltf_path 会被 bake_union 判成 Empty（没网格）⇒ 必须有只读节点的口子。
        let text = r#"{
            "asset": {"version": "2.0", "generator": "rgx-g24-selftest"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"name": "BASE", "children": [1]},
                {"name": "UF:FR_A", "translation": [100.0, 0.0, 0.0],
                 "rotation": [0.7071067811865476, 0.0, 0.0, 0.7071067811865476]}
            ]
        }"#;
        let scene = import_gltf_nodes_bytes(text.as_bytes(), None).expect("nodes only");
        assert_eq!(scene.nodes.len(), 2);
        assert_eq!(scene.nodes[1].name.as_deref(), Some("UF:FR_A"));
        assert!(scene.meshes.is_empty());
        let world = scene.node_world_transforms().expect("world");
        let p = world[1].apply_point([0.0, 0.0, 0.0]);
        assert!((p[0] - 100.0).abs() < 1e-12, "{p:?}");
        // 同一份文件走「带网格烘焙」那条路 ⇒ 明确报错（不许悄悄当成空场景）。
        assert!(matches!(
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()),
            Err(ImportError::Empty)
        ));
    }

    #[test]
    fn nested_hierarchy_composes_parent_and_child() {
        // 合成 glTF（数据政策：自造数值，不含任何外部资产）。
        let text = r#"{
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [
                {"children": [1], "translation": [10.0, 0.0, 0.0],
                 "rotation": [0.0, 0.0, 0.7071067811865476, 0.7071067811865476]},
                {"children": [2], "translation": [2.0, 0.0, 0.0], "scale": [2.0, 2.0, 2.0]},
                {"mesh": 0}
            ],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}
            ],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 6}
            ],
            "buffers": [{"byteLength": 42, "uri": "data:application/octet-stream;base64,BASE64"}]
        }"#;
        // 三角形 (0,0,0),(1,0,0),(0,1,0) + 索引 (0,1,2)：手写 42 字节二进制再 base64。
        let mut data = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                data.extend_from_slice(&c.to_le_bytes());
            }
        }
        for i in [0u16, 1, 2] {
            data.extend_from_slice(&i.to_le_bytes());
        }
        let text = text.replace("BASE64", &base64(&data));

        let imported =
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("gltf");
        let scene = &imported.scene;
        assert_eq!(scene.roots, vec![0]);
        let world = scene.node_world_transforms().expect("world");
        // 节点 0：绕 Z 转 90°、平移 (10,0,0)；节点 1：本地平移 (2,0,0) 再放大 2 倍；
        // 节点 2 是叶子，累积 = node0 ∘ node1。
        let mut p = world[2].apply_point([0.0, 0.0, 0.0]);
        // node1 把原点搬到 (2,0,0)（再乘 node0 的旋转 ⇒ (0,2,0)）再加 node0 平移 ⇒ (10,2,0)
        assert!((p[0] - 10.0).abs() < 1e-12, "{p:?}");
        assert!((p[1] - 2.0).abs() < 1e-12, "{p:?}");
        assert!(p[2].abs() < 1e-12, "{p:?}");
        // 单位 X 向量：node1 放大 2 ⇒ (2,0,0)，再转 90° ⇒ (0,2,0)
        p = world[2].apply_point([1.0, 0.0, 0.0]);
        assert!((p[0] - 10.0).abs() < 1e-12, "{p:?}");
        assert!((p[1] - 4.0).abs() < 1e-12, "{p:?}");
        // 累积下来不再是刚体（有 scale）⇒ rigid() = None
        assert!(world[2].rigid().is_none());
        // 并集网格被烘到世界系：原 x∈[0,1], y∈[0,1] 经过 Rz(90)·(2I) 加 (10,2,0)：
        //   (0,0,0)→(10,2,0)  (1,0,0)→(10,4,0)  (0,1,0)→(8,2,0)
        let xs: Vec<f64> = imported
            .union
            .mesh
            .vertices()
            .iter()
            .map(|v| v[0])
            .collect();
        let ys: Vec<f64> = imported
            .union
            .mesh
            .vertices()
            .iter()
            .map(|v| v[1])
            .collect();
        let lo = xs.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (lo - 8.0).abs() < 1e-12 && (hi - 10.0).abs() < 1e-12,
            "x {lo}..{hi}"
        );
        let y_lo = ys.iter().cloned().fold(f64::INFINITY, f64::min);
        let y_hi = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (y_lo - 2.0).abs() < 1e-12 && (y_hi - 4.0).abs() < 1e-12,
            "y {y_lo}..{y_hi}"
        );

        // 烘空间口径自检：叶子节点自己没有变换 ⇒ `Local` 烘出来还是原始 0..1，
        // 而 `Cumulative` 把父旋转+平移+缩放全乘进去。
        let local_mesh = imported
            .scene
            .node_mesh(2, BindSpace::Local, &ImportOptions::default())
            .expect("local bake");
        for v in local_mesh.vertices() {
            assert!((0.0..=1.0).contains(&v[0]), "{v:?}");
        }
    }

    #[test]
    fn offset_and_stride_are_honoured() {
        // 交错布局（byteStride 24 = 位置 12 + 法线 12），位置从 byteOffset 0 起。
        let mut data = Vec::new();
        for (p, n) in [
            ([0.0f32, 0.0, 0.0], [0.0f32, 0.0, 1.0]),
            ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ] {
            for c in p {
                data.extend_from_slice(&c.to_le_bytes());
            }
            for c in n {
                data.extend_from_slice(&c.to_le_bytes());
            }
        }
        let index_offset = data.len();
        for i in [0u16, 1, 2] {
            data.extend_from_slice(&i.to_le_bytes());
        }
        let text = format!(
            r#"{{
                "asset": {{"version": "2.0"}},
                "nodes": [{{"mesh": 0}}],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0, "NORMAL": 1}}, "indices": 2}}]}}],
                "accessors": [
                    {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "byteOffset": 0}},
                    {{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "byteOffset": 12}},
                    {{"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}}
                ],
                "bufferViews": [
                    {{"buffer": 0, "byteOffset": 0, "byteLength": {}, "byteStride": 24}},
                    {{"buffer": 0, "byteOffset": {index_offset}, "byteLength": 6}}
                ],
                "buffers": [{{"byteLength": {}, "uri": "data:application/octet-stream;base64,{}"}}]
            }}"#,
            index_offset,
            data.len(),
            base64(&data)
        );
        let imported =
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("gltf");
        let primitive = &imported.scene.meshes[0].primitives[0];
        assert_eq!(primitive.positions.len(), 3);
        assert_eq!(primitive.normals[1], [0.0, 0.0, 1.0]);
        assert_eq!(imported.union.mesh.triangle_count(), 1);
    }

    #[test]
    fn skins_and_compressed_geometry_are_rejected() {
        let skinned = r#"{"asset":{"version":"2.0"},
            "nodes":[{"mesh":0,"skin":0}],"skins":[{"joints":[0]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "buffers":[{"byteLength":36}]}"#;
        let err = import_gltf_bytes(skinned.as_bytes(), None, &ImportOptions::default())
            .expect_err("skins");
        assert!(err.to_string().contains("skins"), "{err}");

        let compressed = format!(
            r#"{{"asset":{{"version":"2.0"}},
            "scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},
                "extensions":{{"KHR_draco_mesh_compression":{{"bufferView":0}}}}}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}}],
            "buffers":[{{"byteLength":36,"uri":"{}"}}]}}"#,
            zeros_uri(36)
        );
        let err = import_gltf_bytes(compressed.as_bytes(), None, &ImportOptions::default())
            .expect_err("draco");
        assert!(err.to_string().contains("draco"), "{err}");
    }

    #[test]
    fn animations_are_reported_as_warnings_not_silently_swallowed() {
        let mut data = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                data.extend_from_slice(&c.to_le_bytes());
            }
        }
        let text = format!(
            r#"{{
                "asset": {{"version": "2.0", "generator": "test"}},
                "scenes": [{{"nodes": [0]}}],
                "nodes": [{{"mesh": 0}}],
                "animations": [{{"channels": [], "samplers": []}}],
                "extensionsUsed": ["KHR_lights_punctual"],
                "materials": [{{"name": "steel"}}],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}, "material": 0}}]}}],
                "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
                "bufferViews": [{{"buffer": 0, "byteLength": 36}}],
                "buffers": [{{"byteLength": 36, "uri": "data:application/octet-stream;base64,{}"}}]
            }}"#,
            base64(&data)
        );
        let imported =
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("gltf");
        let joined = imported.warnings.join(" | ");
        assert!(joined.contains("animations"), "{joined}");
        assert!(joined.contains("KHR_lights_punctual"), "{joined}");
        assert!(joined.contains("materials"), "{joined}");
        // 材质索引照留（不解析，但也不丢）。
        assert_eq!(
            imported.scene.meshes[0].primitives[0].material,
            Some(0),
            "material index must be kept even though materials are not parsed"
        );
    }

    #[test]
    fn bad_containers_and_bad_indices_are_named_errors() {
        let mut broken = std::fs::read(synth_arm_path()).expect("fixture");
        // 改 magic ⇒ 不当 GLB，按 JSON 解析 ⇒ 报「不像 glTF」
        broken[0] = b'x';
        let err = import_gltf_bytes(&broken, None, &ImportOptions::default()).expect_err("magic");
        assert!(
            err.to_string().contains("magic") || err.to_string().contains("JSON error"),
            "{err}"
        );

        let mut broken = std::fs::read(synth_arm_path()).expect("fixture");
        // 头声明长度 +1 ⇒ 交叉校验报错（与二进制 STL 同纪律）
        let declared = (broken.len() as u32 + 1).to_le_bytes();
        broken[8..12].copy_from_slice(&declared);
        let err = import_gltf_bytes(&broken, None, &ImportOptions::default()).expect_err("length");
        assert!(err.to_string().contains("declares"), "{err}");

        // 索引越界：立即报错，不等烘焙
        let mut data = vec![0u8; 36]; // 3 个零位置（浮点）
        for i in [0u16, 1, 9] {
            data.extend_from_slice(&i.to_le_bytes());
        }
        let out_of_range = format!(
            r#"{{"asset":{{"version":"2.0"}},
            "scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],
            "accessors":[
                {{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},
                           {{"buffer":0,"byteOffset":36,"byteLength":6}}],
            "buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{}"}}]}}"#,
            data.len(),
            base64(&data)
        );
        let err = import_gltf_bytes(out_of_range.as_bytes(), None, &ImportOptions::default())
            .expect_err("index");
        assert!(err.to_string().contains("out of range"), "{err}");

        // 非 TRIANGLES 模式：点名，不静默当三角形
        let lines = format!(
            r#"{{"asset":{{"version":"2.0"}},
            "scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"mode":0}}]}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}}],
            "buffers":[{{"byteLength":36,"uri":"{}"}}]}}"#,
            zeros_uri(36)
        );
        let err =
            import_gltf_bytes(lines.as_bytes(), None, &ImportOptions::default()).expect_err("mode");
        assert!(err.to_string().contains("mode 0"), "{err}");
    }

    #[test]
    fn bindings_turn_the_arm_into_links() {
        let imported = load_synth_arm();
        let bindings: Vec<GltfLinkBinding> = (0..7)
            .map(|k| GltfLinkBinding {
                node: k,
                link_index: k + 1,
            })
            .collect();
        let links = bind_gltf_scene(
            &imported.scene,
            &bindings,
            BindSpace::Cumulative,
            &ImportOptions::default(),
        )
        .expect("bind");
        assert_eq!(links.len(), 7);
        for (k, link) in links.iter().enumerate() {
            assert_eq!(link.link_index, k + 1);
            assert_eq!(link.mesh.triangle_count(), 240);
            // `node_mesh` 走的是 `build_from_triangles`（三角汤）：顶点 = 240×3 = 720，
            // **不是**授权 positions 数 127（后者只在 `stats.vertices` / 原始图元里）。
            assert_eq!(link.mesh.vertices().len(), 240 * 3);
            // 绑定后网格已在连杆坐标系里 ⇒ local 必须是单位阵。
            assert_eq!(link.local, Transform::identity());
        }
        // 累积烘焙：第 k 节沿 X 平移 1.4k，圆柱半径 = 0.35+0.02k
        let vertices = links[3].mesh.vertices();
        let x_center = (vertices.iter().map(|v| v[0]).fold(f64::INFINITY, f64::min)
            + vertices
                .iter()
                .map(|v| v[0])
                .fold(f64::NEG_INFINITY, f64::max))
            / 2.0;
        assert!((x_center - 4.2).abs() < 1e-9, "x center {x_center}");
        // 半径：xz 平面上离轴的最远距离 ≈ 0.41（0.35+0.02*3）
        let max_r = vertices
            .iter()
            .map(|v| ((v[0] - x_center).powi(2) + v[2].powi(2)).sqrt())
            .fold(0.0f64, f64::max);
        assert!((max_r - 0.41).abs() < 1e-6, "max radius {max_r}");

        // 扁平夹具（每节一个根节点）下「累积」与「节点本地」必须等价：这是绑定口径的自检。
        let local_links = bind_gltf_scene(
            &imported.scene,
            &bindings,
            BindSpace::Local,
            &ImportOptions::default(),
        )
        .expect("bind local");
        for (cumulative, local) in links.iter().zip(local_links.iter()) {
            for (a, b) in cumulative.mesh.vertices().iter().zip(local.mesh.vertices()) {
                assert!(
                    (a[0] - b[0]).abs() < 1e-12
                        && (a[1] - b[1]).abs() < 1e-12
                        && (a[2] - b[2]).abs() < 1e-12,
                    "flat fixture: cumulative {a:?} vs local {b:?}"
                );
            }
        }

        // 绑到没有网格的节点 / 空绑定：必须报错而不是给出空连杆。
        let node_only = loaded_node_without_mesh();
        assert!(matches!(
            bind_gltf_scene(
                &node_only.scene,
                &[GltfLinkBinding {
                    node: 1,
                    link_index: 0
                }],
                BindSpace::Cumulative,
                &ImportOptions::default()
            ),
            Err(ImportError::Gltf(_))
        ));
        assert!(matches!(
            bind_gltf_scene(
                &node_only.scene,
                &[],
                BindSpace::Cumulative,
                &ImportOptions::default()
            ),
            Err(ImportError::Gltf(_))
        ));
    }

    #[test]
    fn bare_base64_uri_is_an_external_path_not_a_data_uri() {
        // 夹具错位的一种（本轮真踩过）：漏了 `data:<mime>;base64,` 前缀，直接把裸 base64
        // 写进 `uri`。实现必须把它当**外部文件路径**并明说读不到，而不是偷偷当 data URI 解。
        let payload = base64(&[0u8; 36]);
        let text = format!(
            r#"{{
                "asset": {{"version": "2.0"}},
                "scenes": [{{"nodes": [0]}}],
                "nodes": [{{"mesh": 0}}],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
                "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
                "bufferViews": [{{"buffer": 0, "byteLength": 36}}],
                "buffers": [{{"byteLength": 36, "uri": "{payload}"}}]
            }}"#
        );
        let err =
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect_err("bare");
        let msg = err.to_string();
        assert!(msg.contains("external file"), "{msg}");
        assert!(msg.contains("no base directory"), "{msg}");
    }

    /// 造一个「有网格节点 + 纯装配节点」的最小 glTF。
    fn loaded_node_without_mesh() -> GltfImport {
        let mut data = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                data.extend_from_slice(&c.to_le_bytes());
            }
        }
        let text = format!(
            r#"{{
                "asset": {{"version": "2.0"}},
                "scenes": [{{"nodes": [1]}}],
                "nodes": [{{"mesh": 0}}, {{"children": [0]}}],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
                "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
                "bufferViews": [{{"buffer": 0, "byteLength": 36}}],
                "buffers": [{{"byteLength": 36, "uri": "data:application/octet-stream;base64,{}"}}]
            }}"#,
            base64(&data)
        );
        import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("gltf")
    }

    #[test]
    fn import_path_accepts_glb_end_to_end() {
        // 用户面入口（`import_path`）必须真的能读 .glb，而不只是 `import_gltf_*`。
        let imported = crate::import::import_path(&synth_arm_path(), &ImportOptions::default())
            .expect("import_path on .glb");
        assert_eq!(imported.mesh.triangle_count(), 1680);
        assert_eq!(imported.source_triangles, 1680);
    }

    #[test]
    fn affine_rigid_detection_is_honest() {
        let translation = Affine::from_trs([1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3])
            .expect("identity trs");
        let rigid = translation.rigid().expect("translation is rigid");
        assert_eq!(rigid.translation, [1.0, 2.0, 3.0]);
        assert_eq!(rigid.rotation, Transform::identity().rotation);

        let scaled =
            Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [2.0, 1.0, 1.0]).expect("scaled");
        assert!(scaled.rigid().is_none(), "scale is not rigid");

        let reflected = Affine::from_matrix_column_major(&[
            -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ])
        .expect("mirror");
        assert!(
            reflected.rigid().is_none(),
            "reflection (det = -1) is not a rigid rotation"
        );

        // 未归一化四元数要按规范归一化，而不是静默当作单位阵
        let half = (0.5f64).sqrt();
        let q = Affine::from_trs([0.0; 3], [0.0, 0.0, half * 2.0, half * 2.0], [1.0; 3])
            .expect("unnormalised quaternion");
        let p = q.apply_point([1.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12, "{p:?}");
    }

    #[test]
    fn joint_bindings_move_the_flat_arm_sections() {
        // 夹具现实：`synth_arm.glb` 是 7 个**扁平根节点** ⇒ 转第 k 节不会带第 k+1 节。
        // 这里同时钉死「各转各的」与世界变换的具体数值。
        let imported = load_synth_arm();
        let bindings: Vec<GltfJointBinding> = (0..7)
            .map(|k| GltfJointBinding {
                joint: k,
                node: k,
                axis: [0.0, 0.0, 1.0],
            })
            .collect();
        let rig = GltfRig::new(imported.scene, bindings).expect("rig");
        assert_eq!(rig.joint_count(), 7);

        // 全零关节角 ⇒ 世界变换就是静止姿态
        let rest = rig.node_world_transforms(&[0.0; 7]).expect("rest");
        assert_eq!(rest, rig.rest_transforms().expect("rest transforms"));
        assert!(
            (rest[3].translation[0] - 4.2).abs() < 1e-12,
            "{:?}",
            rest[3]
        );

        // 只转 J4（节点 3）90°：绕该节点自己的原点、Z 轴；并且**不影响节点 4**
        let mut joints = [0.0f64; 7];
        joints[3] = std::f64::consts::FRAC_PI_2;
        let world = rig.node_world_transforms(&joints).expect("world");
        // 节点 3 的圆柱半径是 0.41，但**局部坐标**是单位圆柱（半径 1）：转 90° 后
        // 那个点落在 (4.2, 0, 0) 绕 Z 转过来的 (0, 4.2+0.41, 0)。
        let p = world[3].apply_point([1.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-12, "{p:?}");
        assert!((p[1] - 4.61).abs() < 1e-12, "{p:?}");
        assert!(
            (world[4].translation[0] - 5.6).abs() < 1e-12,
            "{:?}",
            world[4]
        );

        // 度/弧度两入口必须一致（FANUC 口径的 JSONL 是度）
        let deg = rig
            .node_world_transforms_deg(&[0.0, 0.0, 0.0, 90.0, 0.0, 0.0, 0.0])
            .expect("deg");
        for (a, b) in world.iter().zip(deg.iter()) {
            assert!(
                (a.translation[0] - b.translation[0]).abs() < 1e-12,
                "{a:?} vs {b:?}"
            );
            assert!(
                (a.translation[1] - b.translation[1]).abs() < 1e-12,
                "{a:?} vs {b:?}"
            );
        }

        // 显示路径：7 块网格、三角形汤 = 1680 三角形（×3 顶点），f32 通道可用
        let placed = rig.place_all(&joints).expect("place all");
        assert_eq!(placed.len(), 7);
        assert_eq!(placed.iter().map(|n| n.triangles).sum::<usize>(), 1680);
        assert_eq!(
            placed.iter().map(|n| n.vertices.len()).sum::<usize>(),
            1680 * 3
        );
        assert!(placed.iter().all(|n| n.link_index.is_none()));
        assert_eq!(placed[0].vertices_f32().len(), placed[0].vertices.len());
        // 度口径的同一入口：与弧度入口必须逐顶点一致
        let placed_deg = rig
            .place_all_deg(&[0.0, 0.0, 0.0, 90.0, 0.0, 0.0, 0.0])
            .expect("place deg");
        for (a, b) in placed.iter().zip(placed_deg.iter()) {
            for (pa, pb) in a.vertices.iter().zip(b.vertices.iter()) {
                for (ca, cb) in pa.iter().zip(pb.iter()) {
                    assert!((ca - cb).abs() < 1e-9, "{pa:?} vs {pb:?}");
                }
            }
        }

        // 显式绑定：link_index 回填，顶点与 place_all 逐字节同口径
        let link_bindings: Vec<GltfLinkBinding> = (0..7)
            .map(|k| GltfLinkBinding {
                node: k,
                link_index: k + 1,
            })
            .collect();
        let bound = rig
            .place_bound(&link_bindings, &joints)
            .expect("place bound");
        assert_eq!(bound.len(), 7);
        for (a, b) in bound.iter().zip(placed.iter()) {
            assert_eq!(a.link_index, Some(b.node + 1));
            assert_eq!(a.vertices, b.vertices);
        }
    }

    #[test]
    fn joint_on_a_parent_moves_the_whole_subtree() {
        // 节点层级镜像连杆链：关节在根节点上，子节点必须整棵跟着转。
        let mut data = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                data.extend_from_slice(&c.to_le_bytes());
            }
        }
        let text = format!(
            r#"{{
                "asset": {{"version": "2.0"}},
                "scenes": [{{"nodes": [0]}}],
                "nodes": [
                    {{"children": [1], "mesh": 0}},
                    {{"children": [2], "translation": [1.0, 0.0, 0.0]}},
                    {{"translation": [1.0, 0.0, 0.0], "mesh": 0}}
                ],
                "meshes": [{{"primitives": [{{"attributes": {{"POSITION": 0}}}}]}}],
                "accessors": [{{"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"}}],
                "bufferViews": [{{"buffer": 0, "byteLength": 36}}],
                "buffers": [{{"byteLength": 36, "uri": "data:application/octet-stream;base64,{}"}}]
            }}"#,
            base64(&data)
        );
        let imported =
            import_gltf_bytes(text.as_bytes(), None, &ImportOptions::default()).expect("gltf");
        let rig = GltfRig::new(
            imported.scene,
            vec![GltfJointBinding {
                joint: 0,
                node: 0,
                axis: [0.0, 0.0, 1.0],
            }],
        )
        .expect("rig");

        // 关节角 0：链子沿 +X 排开，原点分别在 0 / 1 / 2
        let rest = rig.node_world_transforms(&[0.0]).expect("rest");
        for (index, expected) in [(1usize, 1.0), (2, 2.0)] {
            assert!(
                (rest[index].translation[0] - expected).abs() < 1e-12,
                "node {index}: {:?}",
                rest[index]
            );
            assert!(
                rest[index].translation[1].abs() < 1e-12,
                "{index}: {:?}",
                rest[index]
            );
        }

        // 关节角 90°（绕 Z）：整链转到 +Y ⇒ 节点 1 在 (0,1,0)，节点 2 在 (0,2,0)
        let turned = rig
            .node_world_transforms(&[std::f64::consts::FRAC_PI_2])
            .expect("turned");
        assert!(turned[1].translation[0].abs() < 1e-12, "{:?}", turned[1]);
        assert!(
            (turned[1].translation[1] - 1.0).abs() < 1e-12,
            "{:?}",
            turned[1]
        );
        assert!(turned[2].translation[0].abs() < 1e-12, "{:?}", turned[2]);
        assert!(
            (turned[2].translation[1] - 2.0).abs() < 1e-12,
            "{:?}",
            turned[2]
        );

        // 显示顶点跟着子树一起走：节点 2 的网格原点（三角形汤第一个顶点）在 (0,2,0)
        let placed = rig
            .place_bound(
                &[GltfLinkBinding {
                    node: 2,
                    link_index: 7,
                }],
                &[std::f64::consts::FRAC_PI_2],
            )
            .expect("place");
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].triangles, 1);
        let v0 = placed[0].vertices[0];
        assert!(v0[0].abs() < 1e-12 && (v0[1] - 2.0).abs() < 1e-12, "{v0:?}");
    }

    #[test]
    fn joint_binding_and_angle_errors_are_loud() {
        let imported = load_synth_arm();
        let scene = imported.scene.clone();
        // 同一节点两个关节 / 同一关节两个节点 / 零轴 / 节点越界：全部报错
        for (bindings, needle) in [
            (
                vec![
                    GltfJointBinding {
                        joint: 0,
                        node: 0,
                        axis: [0.0, 0.0, 1.0],
                    },
                    GltfJointBinding {
                        joint: 1,
                        node: 0,
                        axis: [0.0, 0.0, 1.0],
                    },
                ],
                "more than one joint",
            ),
            (
                vec![
                    GltfJointBinding {
                        joint: 0,
                        node: 0,
                        axis: [0.0, 0.0, 1.0],
                    },
                    GltfJointBinding {
                        joint: 0,
                        node: 1,
                        axis: [0.0, 0.0, 1.0],
                    },
                ],
                "more than one node",
            ),
            (
                vec![GltfJointBinding {
                    joint: 0,
                    node: 0,
                    axis: [0.0; 3],
                }],
                "axis",
            ),
            (
                vec![GltfJointBinding {
                    joint: 0,
                    node: 99,
                    axis: [0.0, 0.0, 1.0],
                }],
                "out of range",
            ),
        ] {
            let err = GltfRig::new(scene.clone(), bindings).expect_err(needle);
            assert!(err.to_string().contains(needle), "{err}");
        }

        // 关节角个数不够 ⇒ 报错（不静默当 0）
        let rig = GltfRig::new(
            scene,
            vec![GltfJointBinding {
                joint: 2,
                node: 0,
                axis: [0.0, 0.0, 1.0],
            }],
        )
        .expect("rig");
        let err = rig
            .node_world_transforms(&[0.0, 0.0])
            .expect_err("missing joint");
        assert!(err.to_string().contains("joint 2"), "{err}");
        // 非有限关节角也报错（NaN 必须落在**被绑定的**槽位上，否则测试本身没测到东西）
        let err = rig
            .node_world_transforms(&[0.0, 0.0, f64::NAN])
            .expect_err("nan");
        assert!(err.to_string().contains("not finite"), "{err}");
    }

    /// `n` 字节全零 buffer 的 data URI（测试用：只要求 buffer 可读，内容无所谓）。
    fn zeros_uri(n: usize) -> String {
        let zeros = vec![0u8; n];
        format!("data:application/octet-stream;base64,{}", base64(&zeros))
    }

    /// 测试用 base64 编码（只为造 `data:` URI；不对外）。
    fn base64(data: &[u8]) -> String {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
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
}
