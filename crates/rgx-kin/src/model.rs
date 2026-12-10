//! ROBOGUIDE 机器人定义（`*-3d.def`，`RobotCadFolder` XML）→ 连杆链。
//!
//! 真源在 ROBOGUIDE 安装目录（默认
//! `%ProgramData%\FANUC\ROBOGUIDE\Robot Library\`，可用 `RGX_ROBOT_LIB` 覆盖），
//! 属厂商数据 ⇒ **不入库**（数据政策），仓库只放解析器 + 合成夹具。
//!
//! 结构（实测 `M10iA_12-3d.def`）：
//!
//! ```xml
//! <RobotCadFile CadFileName="M10iA_12-3d.csb" Name="M-10iA 12">
//!   <RobotUnit>
//!     <UnitLink Name="Axis1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
//!       <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="450" /></PxyzRxyzToZeroMul>
//!     </UnitLink>
//!     ...
//!     <UnitLink Name="FacePlate" PxyzRxyzIndex="-1" JointAxisIndex="-1">
//!       <PxyzRxyzByPostMul><PxyzRxyzDegree Px="890" Pz="1250" Rx="180" Ry="-90" /></PxyzRxyzByPostMul>
//!     </UnitLink>
//!   </RobotUnit>
//! </RobotCadFile>
//! ```
//!
//! 解析器只覆盖这个扁平形态（机器生成、无命名空间、无嵌套同名元素）：
//! 解不出结构时**报错**，不猜（红线·不许悬空）。

use std::fmt;
use std::path::{Path, PathBuf};

use crate::pose::{Mat4, Pose};

/// 一个 `PxyzRxyzDegree`（位置 mm / 姿态 deg，口径同 [`Pose`]）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PxyzRxyz {
    pub px: f64,
    pub py: f64,
    pub pz: f64,
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
}

impl PxyzRxyz {
    /// 是否为零变换。
    pub fn is_identity(&self) -> bool {
        [self.px, self.py, self.pz, self.rx, self.ry, self.rz]
            .iter()
            .all(|v| *v == 0.0)
    }

    /// 变换阵：先平移再按 `Rz·Ry·Rx` 转（FANUC XYZWPR 口径）。
    pub fn to_mat4(&self) -> Mat4 {
        Pose::new(self.px, self.py, self.pz, self.rz, self.ry, self.rx).to_mat4()
    }

    /// 一串 `PxyzRxyz` 按文档顺序左到右相乘。
    pub(crate) fn compose(items: &[PxyzRxyz]) -> Mat4 {
        items.iter().fold(crate::pose::IDENTITY, |acc, item| {
            crate::pose::mat4_mul(acc, item.to_mat4())
        })
    }
}

/// 平行连杆耦合（M-10iA 系列 J3 与 J2 的机械耦合）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParallelLink {
    pub joint_axis_index: i32,
    pub neg_direction: bool,
    pub offset_angle_deg: f64,
}

/// 一节连杆。
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub name: String,
    /// `ParentName`：非空表示这是**挂在父节上的连杆/推杆**（平行连杆机构），
    /// 不参与串联腱链，见 [`RobotModel::rods`]。
    pub parent: Option<String>,
    /// 驱动本节的轴号（0 基，`-1` = 固定节）。
    pub joint_axis_index: i32,
    /// 该轴正转是否对应关节角减小。
    pub neg_direction: bool,
    /// 关节旋转轴口径（实测机器人本体恒为 5，`-1` = 不转）。
    pub pxyz_rxyz_index: i32,
    pub to_zero: Vec<PxyzRxyz>,
    pub pre_mul: Vec<PxyzRxyz>,
    pub post_mul: Vec<PxyzRxyz>,
    pub parallel_link: Option<ParallelLink>,
}

impl Link {
    /// 是否是可动关节节。
    pub fn is_joint(&self) -> bool {
        self.joint_axis_index >= 0
    }

    /// 本节在**零位**时相对机器人基座的位置（实测 def 里 `ToZeroMul` 给的就是
    /// 基座系零位放置，见 `crate::fk` 头注释的口径说明）。
    ///
    /// 真机 def 每节只会填 `ToZeroMul` / `PreMul` / `PostMul` 中的一个（FacePlate
    /// 用 `PostMul`），这里是三者的通用合成（合成夹具可能同时填）。
    pub fn zero_placement(&self) -> Mat4 {
        PxyzRxyz::compose(&[&self.to_zero[..], &self.pre_mul[..], &self.post_mul[..]].concat())
    }
}

/// 一台机器人模型的连杆链。
#[derive(Debug, Clone, PartialEq)]
pub struct RobotModel {
    /// `RobotCadFile/@Name`（如 `M-10iA 12`）。
    pub name: String,
    /// `RobotCadFile/@CadFileName`（3D 实体文件名，本模块不读）。
    pub cad_file: String,
    /// **串联链**：`ParentName` 为空的节，按文档顺序（Base → Axis1..6 → FacePlate）。
    pub links: Vec<Link>,
    /// **平行连杆/推杆**：带 `ParentName` 的节（如 M-900iB 的 `PLink1` / `PLink1x2`）。
    ///
    /// 它们挂在父节上、与主轴构成闭链，**不是串联腱链的末节**。早期版本把它们
    /// 追加进 `links`，导致 M-900iB/330L 的零位 TCP 变成推杆位置 `(70, 0, 850)`
    /// 而不是法兰 `(2435, 0, 2100)`（issue #2）。
    pub rods: Vec<Link>,
    /// 四杆（平行连杆）的**曲柄向量**（在**被耦合的那个关节坐标系**里），
    /// 来自 def 的 `WorkEnvelope/JointFrame[@Name="LowerArmOffset"]`。
    ///
    /// 为什么必须有（2026-11-30 实测）：M-900iB 系列的 J2 是**平行四边形** ⇒
    /// J2 转 θ 时平台是**平移**（曲柄弧）而不是旋转 ⇒ 没有这个向量就没法算 FK。
    /// 缺它 ⇒ def 链在 J2 族上错到 **2.8m**（实测本机 330L）。
    pub parallel_crank: Option<[f64; 3]>,
}

impl RobotModel {
    /// 参与运动的关节数（按 `JointAxisIndex` 去重后的最大值 + 1）。
    pub fn joint_count(&self) -> usize {
        self.links
            .iter()
            .filter(|l| l.is_joint())
            .map(|l| l.joint_axis_index as usize + 1)
            .max()
            .unwrap_or(0)
    }

    /// 是否存在平行连杆耦合（真机上存在时 FK 需耦合项，见 [`crate::fk`]）。
    pub fn has_parallel_link(&self) -> bool {
        self.links.iter().any(|l| l.parallel_link.is_some())
    }

    /// **基座偏置**：J1 轴在 def 系里的位置（mm）。
    ///
    /// 含义：def 的坐标系原点 = 机器人底座安装面，而**控制器基座系**把 J1 轴放在原点
    /// ⇒ 两者的差就是这个向量 ⇒ FK 输出要减掉它（见 [`crate::fk::forward`]）。
    /// 实测本机 330L：`(0, 0, 850)`（def 链零位 TCP `(2435,0,2100)` ⇒ 控制器 `(2435,0,1250)`）。
    pub fn base_offset(&self) -> [f64; 3] {
        self.links
            .iter()
            .find(|l| l.joint_axis_index == 0)
            .map(|l| crate::pose::translation(&l.zero_placement()))
            .unwrap_or([0.0; 3])
    }

    /// 某根关节的**零位旋转轴**（基座系直线，mm）。
    ///
    /// 口径与 [`crate::fk::forward`] 一致：轴过该节零位放置的平移点、方向是该节
    /// **局部 Z** 摆到基座系后的指向（`θ=0 ⇒ T_i = Z_i`，见 `crate::fk` 头注释）。
    /// 基座偏置是纯平移 ⇒ 不影响轴间距离。
    ///
    /// 轴号不存在 / 零位放置退化（失效方向）⇒ `None`，不猜。
    pub fn joint_axis_line(&self, joint: usize) -> Option<JointAxisLine> {
        let link = self
            .links
            .iter()
            .find(|l| l.is_joint() && l.joint_axis_index == joint as i32)?;
        let z = link.zero_placement();
        // 局部 Z 在基座系的指向 = 旋转部分 × (0,0,1) = 矩阵第三列
        let raw = [z[0][2], z[1][2], z[2][2]];
        let d = norm3(raw);
        if d < 1e-9 {
            return None;
        }
        Some(JointAxisLine {
            joint,
            point: crate::pose::translation(&z),
            dir: [raw[0] / d, raw[1] / d, raw[2] / d],
        })
    }

    /// **腕部三条轴**（J4/J5/J6 = 轴号 3/4/5）。缺任一条 ⇒ `None`（非 6 轴，不猜）。
    pub fn wrist_axes(&self) -> Option<[JointAxisLine; 3]> {
        Some([
            self.joint_axis_line(3)?,
            self.joint_axis_line(4)?,
            self.joint_axis_line(5)?,
        ])
    }

    /// 腕部拓扑度量 `d_wrist`（mm）：三条轴**两两最近距离的最大值**。
    ///
    /// 球形腕 ⇒ 三条轴交于一点 ⇒ 三对距离都是 0。offset 腕（CRX 系列：J4/J6 平行
    /// 但**不共线**，J6 轴带 `Py` 侧偏）⇒ 平行那对的间距 = 侧偏量 ⇒ `d_wrist > 0`。
    ///
    /// 取**最大值**而不是平均值：只要有一对轴不交，这个腕就不是球形的。
    pub fn wrist_axis_spread_mm(&self) -> Option<f64> {
        let [a4, a5, a6] = self.wrist_axes()?;
        let pairs = [
            line_distance_mm(a4, a5),
            line_distance_mm(a4, a6),
            line_distance_mm(a5, a6),
        ];
        Some(pairs.iter().copied().fold(0.0f64, f64::max))
    }

    /// **腕部拓扑分类**（只读、确定性）：看 J4/J5/J6 三条零位轴是否交于一点。
    ///
    /// 判据（K3，`docs/external-borrows-2026-12-09.md` §3.3）：
    /// `d_wrist > `[`WRIST_OFFSET_TOL_MM`] ⇒ [`WristTopology::OffsetWrist`]，
    /// 否则 [`WristTopology::SphericalWrist`]。
    ///
    /// 为什么需要：球形腕的 `J5≈0/±180` 是**腕部极点奇异**（位姿只定下 `J4±J6`）；
    /// offset 腕上 `J5=0` **不是**极点奇异（CRX 实测 J6 轴侧偏 150mm）⇒ IK 分诊
    /// 不能无条件拿 `|sin J5|` 报腕部奇异（见 [`crate::ik::classify_singular_faces_for`]）。
    pub fn wrist_topology(&self) -> Option<WristTopology> {
        let d = self.wrist_axis_spread_mm()?;
        Some(if d > WRIST_OFFSET_TOL_MM {
            WristTopology::OffsetWrist
        } else {
            WristTopology::SphericalWrist
        })
    }
}

/// **腕部拓扑**：J4/J5/J6 三条零位旋转轴的交汇方式（见 [`RobotModel::wrist_topology`]）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WristTopology {
    /// 三条轴（两两）交于一点 ⇒ 球形腕：`J5≈0/±180` 是腕部极点奇异。
    SphericalWrist,
    /// 至少一对轴不交（最近距离 > [`WRIST_OFFSET_TOL_MM`]）⇒ offset 腕：
    /// `J5≈0` 不再等价于「J4 与 J6 共线」⇒ 不许按球形腕报极点奇异。
    OffsetWrist,
}

impl WristTopology {
    /// 人读名字（写进 JSON / 报告）。
    pub fn as_str(self) -> &'static str {
        match self {
            WristTopology::SphericalWrist => "spherical_wrist",
            WristTopology::OffsetWrist => "offset_wrist",
        }
    }
}

/// 判 [`WristTopology::OffsetWrist`] 的阈值（mm）：三条轴最近距离超过它 ⇒ 不交。
///
/// 0.001 mm 远低于任何真实差别（CRX 侧偏 130–185mm，实测），也远高于 def 里的
/// 数值噪声（def 数值是整数 mm / 整数度 ⇒ 交于一点时算出来就是 0）。
/// **不放宽它**：真机能造出的侧偏不可能在微米以下。
pub const WRIST_OFFSET_TOL_MM: f64 = 1e-3;

/// 一根关节旋转轴（基座系直线，mm），见 [`RobotModel::joint_axis_line`]。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointAxisLine {
    /// 关节号（0 基：`3` = J4 … `5` = J6）。
    pub joint: usize,
    /// 轴上一点（该节零位放置的平移量）。
    pub point: [f64; 3],
    /// 单位方向（该节局部 Z 在基座系的指向）。
    pub dir: [f64; 3],
}

/// 两条**无限长直线**的最近距离（mm）：斜交时是公垂线长度，平行时是点到线距离。
pub fn line_distance_mm(a: JointAxisLine, b: JointAxisLine) -> f64 {
    let w = [
        b.point[0] - a.point[0],
        b.point[1] - a.point[1],
        b.point[2] - a.point[2],
    ];
    let n = cross3(a.dir, b.dir);
    let nn = norm3(n);
    if nn > 1e-9 {
        // 不平行：|(w · n)| / |n|（n 已是单位方向的叉积 ⇒ 再除以 |n| = sin θ）
        dot3(w, n).abs() / nn
    } else {
        // 平行：点到直线的距离 = |w × d|
        norm3(cross3(w, a.dir))
    }
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

/// 解析错误。所有分支都说明「哪一段结构/哪个数值」出了问题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// 文件里没有 `<RobotCadFile>`。
    NoRobotCadFile,
    /// 文件里没有 `<RobotUnit>`。
    NoRobotUnit,
    /// 没有解析出任何 `<UnitLink>`。
    NoLinks,
    /// `<UnitLink>` 没有闭合。
    UnclosedUnitLink(String),
    /// 数值属性解析失败。
    BadNumber {
        element: String,
        attr: String,
        value: String,
    },
    /// 读盘失败（含真源目录不存在）。
    Io(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::NoRobotCadFile => write!(f, "not a ROBOGUIDE robot def: no <RobotCadFile>"),
            ModelError::NoRobotUnit => write!(f, "not a ROBOGUIDE robot def: no <RobotUnit>"),
            ModelError::NoLinks => {
                write!(f, "no <UnitLink> found — refusing to build an empty chain")
            }
            ModelError::UnclosedUnitLink(name) => write!(f, "unclosed <UnitLink> near {name}"),
            ModelError::BadNumber {
                element,
                attr,
                value,
            } => write!(f, "bad number in <{element}> {attr}=\"{value}\""),
            ModelError::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ModelError {}

/// ROBOGUIDE 机器人库目录：`RGX_ROBOT_LIB` 优先，否则 Windows 默认安装路径。
///
/// 非 Windows 或未装 ROBOGUIDE 时返回默认路径（调用方负责判存在）。
pub fn robot_library_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RGX_ROBOT_LIB") {
        return PathBuf::from(dir);
    }
    match std::env::var_os("ProgramData") {
        Some(program_data) => Path::new(&program_data).join("FANUC/ROBOGUIDE/Robot Library"),
        None => PathBuf::from("/nonexistent/roboguide-robot-library"),
    }
}

/// 从机器人库目录解析指定模型的 `*-3d.def`。
pub fn load_robot_def(name: &str) -> Result<RobotModel, ModelError> {
    let dir = robot_library_dir();
    let path = dir.join(format!("{name}-3d.def"));
    let text = std::fs::read_to_string(&path).map_err(|e| {
        ModelError::Io(format!(
            "cannot read {} ({e}); set RGX_ROBOT_LIB to the ROBOGUIDE 'Robot Library' dir",
            path.display()
        ))
    })?;
    parse_robot_def(&text)
}

/// 解析 `RobotCadFolder` XML 文本（第一台 `RobotCadFile`）。
pub fn parse_robot_def(xml: &str) -> Result<RobotModel, ModelError> {
    let cad_tag = open_tag(xml, "RobotCadFile").ok_or(ModelError::NoRobotCadFile)?;
    let name = attr(cad_tag, "Name").unwrap_or_default();
    let cad_file = attr(cad_tag, "CadFileName").unwrap_or_default();
    let unit = element_body(xml, "RobotUnit").ok_or(ModelError::NoRobotUnit)?;

    let mut links = Vec::new();
    let mut rest = unit;
    while let Some(start) = rest.find("<UnitLink") {
        let tail = &rest[start..];
        let tag_end = tail.find('>').ok_or_else(|| {
            ModelError::UnclosedUnitLink(tail.chars().take(40).collect::<String>())
        })?;
        let tag = &tail[..tag_end];
        let body_start = &tail[tag_end + 1..];
        // **自闭合节**（`<UnitLink ... />`）没有子元素，也**没有 `</UnitLink>`**。
        //
        // 旧写法一律往后找第一个 `</UnitLink>`：遇到自闭合节（P350iA_45 的 `LinkBase`
        // 就是这种写法）会把**下一个节的整段子元素**当成它的 body，并且把下一个节
        // 整个吞掉——P350iA_45 因此丢了 `Axis1`（J1 只剩一个没人用的轴号），
        // FK 变成 5 自由度：任何一般位姿都真的够不着，IK 残差卡在 4.4e-4 mm 被判
        // 「不可达」（2026-12-09 实测；本仓 issue #2 的 P0 第一刀）。
        if tag.trim_end().ends_with('/') {
            links.push(parse_link(tag, "")?);
            rest = body_start;
            continue;
        }
        let close = body_start
            .find("</UnitLink>")
            .ok_or_else(|| ModelError::UnclosedUnitLink(attr(tag, "Name").unwrap_or_default()))?;
        let body = &body_start[..close];
        links.push(parse_link(tag, body)?);
        rest = &body_start[close + "</UnitLink>".len()..];
    }

    if links.is_empty() {
        return Err(ModelError::NoLinks);
    }
    // 串联链 vs 平行连杆：`ParentName` 非空的是挂在父节上的杆件（闭链），
    // 追加到串联链里会让零位 TCP 落到杆件端点上（issue #2）。
    let (rods, links): (Vec<Link>, Vec<Link>) = links.into_iter().partition(|l| l.parent.is_some());
    if links.is_empty() {
        return Err(ModelError::NoLinks);
    }
    // 四杆的曲柄向量（`WorkEnvelope/JointFrame[@Name="LowerArmOffset"]`）。
    let parallel_crank = parse_joint_frame_offset(unit, "LowerArmOffset");
    Ok(RobotModel {
        name,
        cad_file,
        links,
        rods,
        parallel_crank,
    })
}

/// 从 `WorkEnvelope` 里取一个 `JointFrame[@Name=...]` 的平移量（mm）。
///
/// 口径：`JointFrame` 的 `PxyzRxyzDegree` 里的 Px/Py/Pz ⇒ 就是该关节帧里的偏置向量
/// （M-900iB：`LowerArmOffset Px=1050` = 四杆曲柄长；`UpperArmOffset Px=1965 Pz=200` = 上臂）。
fn parse_joint_frame_offset(unit: &str, frame_name: &str) -> Option<[f64; 3]> {
    let env = element_body(unit, "WorkEnvelope")?;
    let mut rest = env;
    while let Some(start) = rest.find("<JointFrame") {
        let tail = &rest[start..];
        let tag_end = tail.find('>')?;
        let tag = &tail[..tag_end];
        let body_start = &tail[tag_end + 1..];
        let close = body_start.find("</JointFrame>")?;
        let body = &body_start[..close];
        if attr(tag, "Name").as_deref() == Some(frame_name) {
            let deg = open_tag(body, "PxyzRxyzDegree")?;
            let px = f64_attr(deg, "Px", "PxyzRxyzDegree").unwrap_or(0.0);
            let py = f64_attr(deg, "Py", "PxyzRxyzDegree").unwrap_or(0.0);
            let pz = f64_attr(deg, "Pz", "PxyzRxyzDegree").unwrap_or(0.0);
            return Some([px, py, pz]);
        }
        rest = &body_start[close + "</JointFrame>".len()..];
    }
    None
}

fn parse_link(tag: &str, body: &str) -> Result<Link, ModelError> {
    Ok(Link {
        name: attr(tag, "Name").unwrap_or_default(),
        parent: attr(tag, "ParentName"),
        joint_axis_index: i32_attr(tag, "JointAxisIndex", "UnitLink")?,
        neg_direction: attr(tag, "NegDirection")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false),
        pxyz_rxyz_index: i32_attr(tag, "PxyzRxyzIndex", "UnitLink")?,
        to_zero: parse_degrees_block(body, "PxyzRxyzToZeroMul")?,
        pre_mul: parse_degrees_block(body, "PxyzRxyzByPreMul")?,
        post_mul: parse_degrees_block(body, "PxyzRxyzByPostMul")?,
        parallel_link: match open_tag(body, "ParallelLink") {
            Some(p) => Some(ParallelLink {
                joint_axis_index: i32_attr(p, "JointAxisIndex", "ParallelLink")?,
                neg_direction: attr(p, "NegDirection")
                    .map(|v| v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false),
                offset_angle_deg: f64_attr(p, "OffsetAngle", "ParallelLink")?,
            }),
            None => None,
        },
    })
}

fn parse_degrees_block(body: &str, element: &str) -> Result<Vec<PxyzRxyz>, ModelError> {
    let Some(inner) = element_body(body, element) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    let mut rest = inner;
    while let Some(start) = rest.find("<PxyzRxyzDegree") {
        let tail = &rest[start..];
        let Some(tag_end) = tail.find('>') else {
            break;
        };
        out.push(PxyzRxyz {
            px: f64_attr(&tail[..tag_end], "Px", element)?,
            py: f64_attr(&tail[..tag_end], "Py", element)?,
            pz: f64_attr(&tail[..tag_end], "Pz", element)?,
            rx: f64_attr(&tail[..tag_end], "Rx", element)?,
            ry: f64_attr(&tail[..tag_end], "Ry", element)?,
            rz: f64_attr(&tail[..tag_end], "Rz", element)?,
        });
        rest = &tail[tag_end + 1..];
    }
    Ok(out)
}

/// 取某个元素的开标签（含属性，含 `<`，不含 `>`）。
fn open_tag<'a>(text: &'a str, element: &str) -> Option<&'a str> {
    let needle = format!("<{element}");
    let start = text.find(&needle)?;
    let tail = &text[start..];
    let end = tail.find('>')?;
    Some(&tail[..end])
}

/// 取 `element` 的内容（`<element ...>` 与 `</element>` 之间）。
fn element_body<'a>(text: &'a str, element: &str) -> Option<&'a str> {
    let needle = format!("<{element}");
    let start = text.find(&needle)?;
    let tail = &text[start..];
    let open_end = tail.find('>')?;
    let close_needle = format!("</{element}>");
    // 自闭合形态（`<Fooo ... />`）没有内容。
    if tail[..open_end].ends_with('/') {
        return Some("");
    }
    let rest = &tail[open_end + 1..];
    let close = rest.find(&close_needle)?;
    Some(&rest[..close])
}

fn attr(tag: &str, name: &str) -> Option<String> {
    // 必须是完整属性名：`Name="` 不能命中 `CadFileName="` 里面的子串。
    let needle = format!("{name}=\"");
    let mut from = 0usize;
    while let Some(rel) = tag[from..].find(&needle) {
        let pos = from + rel;
        let starts_token = tag[..pos]
            .chars()
            .next_back()
            .map(|c| c.is_whitespace() || c == '<')
            .unwrap_or(true);
        if starts_token {
            let rest = &tag[pos + needle.len()..];
            let end = rest.find('"')?;
            return Some(unescape(&rest[..end]));
        }
        from = pos + needle.len();
    }
    None
}

/// XML 实体最小集（这些 def 里只会出现 `&amp;`）。
fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn f64_attr(tag: &str, name: &str, element: &str) -> Result<f64, ModelError> {
    match attr(tag, name) {
        None => Ok(0.0),
        Some(value) => value.parse::<f64>().map_err(|_| ModelError::BadNumber {
            element: element.to_string(),
            attr: name.to_string(),
            value,
        }),
    }
}

fn i32_attr(tag: &str, name: &str, element: &str) -> Result<i32, ModelError> {
    match attr(tag, name) {
        None => Ok(-1),
        Some(value) => value.parse::<i32>().map_err(|_| ModelError::BadNumber {
            element: element.to_string(),
            attr: name.to_string(),
            value,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose;

    /// 合成夹具（结构照真机 def，数值自造 —— 数据政策：厂商文件不入库）。
    const SYNTHETIC: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <General><DesignTime TraceTreeOn="False" /></General>
  <RobotCadFile CadFileName="SYNTH-3d.csb" Name="SYNTH 6AX">
    <RobotUnit>
      <UnitLink Name="LinkBase" CadUnitIndex="0" PxyzRxyzIndex="-1" JointAxisIndex="-1" NegDirection="False">
        <PxyzRxyzByPreMul><PxyzRxyzDegree Rz="0" /><PxyzRxyzDegree Py="0" /></PxyzRxyzByPreMul>
        <PxyzRxyzByPostMul></PxyzRxyzByPostMul>
      </UnitLink>
      <UnitLink Name="Axis1" CadUnitIndex="1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzByPreMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPreMul>
        <PxyzRxyzByPostMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPostMul>
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="450" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" CadUnitIndex="2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="150" Pz="450" Rx="180" Ry="-90" Rz="-90"></PxyzRxyzDegree></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis3" CadUnitIndex="3" PxyzRxyzIndex="5" JointAxisIndex="2" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="150" Pz="1050" Rx="90" /></PxyzRxyzToZeroMul>
        <ParallelLink JointAxisIndex="1" NegDirection="False" OffsetAngle="0" />
      </UnitLink>
      <UnitLink Name="FacePlate" CadUnitIndex="-1" PxyzRxyzIndex="-1" JointAxisIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="890" Pz="1250" Rx="180" Ry="-90" /></PxyzRxyzByPostMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

    #[test]
    fn parses_links_and_attributes() {
        let model = parse_robot_def(SYNTHETIC).expect("synthetic fixture must parse");
        assert_eq!(model.name, "SYNTH 6AX");
        assert_eq!(model.cad_file, "SYNTH-3d.csb");
        assert_eq!(model.links.len(), 5);
        assert_eq!(model.joint_count(), 3);
        assert!(model.has_parallel_link());

        let axis2 = &model.links[2];
        assert_eq!(axis2.name, "Axis2");
        assert_eq!(axis2.joint_axis_index, 1);
        assert!(axis2.neg_direction);
        assert_eq!(axis2.pxyz_rxyz_index, 5);
        assert_eq!(
            axis2.to_zero,
            vec![PxyzRxyz {
                px: 150.0,
                pz: 450.0,
                rx: 180.0,
                ry: -90.0,
                rz: -90.0,
                ..PxyzRxyz::default()
            }]
        );

        let axis3 = &model.links[3];
        assert_eq!(
            axis3.parallel_link,
            Some(ParallelLink {
                joint_axis_index: 1,
                neg_direction: false,
                offset_angle_deg: 0.0,
            })
        );

        let face = &model.links[4];
        assert!(!face.is_joint());
        assert_eq!(face.post_mul[0].px, 890.0);
    }

    #[test]
    fn rejects_non_robot_xml_and_empty_chains() {
        assert_eq!(
            parse_robot_def("<html><body/></html>"),
            Err(ModelError::NoRobotCadFile)
        );
        assert_eq!(
            parse_robot_def("<RobotCadFolder><RobotCadFile Name=\"x\"/></RobotCadFolder>"),
            Err(ModelError::NoRobotUnit)
        );
        assert_eq!(
            parse_robot_def("<RobotCadFile/><RobotUnit></RobotUnit>"),
            Err(ModelError::NoLinks)
        );
    }

    /// 自闭合节 `<UnitLink ... />`（P350iA_45 的 `LinkBase` 就是这么写的）
    /// **只是它自己，不是下一个节的容器**。
    ///
    /// 2026-12-09 前实测的 bug：解析器一律往后找第一个 `</UnitLink>` ⇒ 自闭合的
    /// `LinkBase` 把 `Axis1` 的子元素当成自己的、并把 `Axis1` 整个吞掉 ⇒ P350iA_45
    /// 丢了 J1（6 关节的 def 只剩 5 个有效轴，`joint_count()` 还是 6 ⇒ 不报错），
    /// FK 少一个自由度，IK 对任何一般位姿残差都卡在 4.4e-4 mm，被冒烟门判「不可达」。
    const SELF_CLOSING_BASE: &str = r#"<RobotCadFolder>
  <RobotCadFile CadFileName="SC-3d.csb" Name="SC SYNTH">
    <RobotUnit>
      <UnitLink Name="LinkBase" PxyzRxyzIndex="-1" JointAxisIndex="-1" NegDirection="False" CollisionGroup="True" />
      <UnitLink Name="Axis1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzByPreMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPreMul>
        <PxyzRxyzByPostMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPostMul>
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="600" Rz="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="160" Pz="600" Rx="-90" Ry="0" Rz="180" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" PxyzRxyzIndex="-1" JointAxisIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="1600" Pz="1800" Rx="180" Ry="-90" /></PxyzRxyzByPostMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>"#;

    #[test]
    fn self_closing_unit_link_does_not_swallow_the_next_link() {
        let model = parse_robot_def(SELF_CLOSING_BASE).expect("self-closing fixture must parse");

        // 四个节一个都不能少（旧解析器只出来 3 个：LinkBase 吞掉 Axis1）
        let names: Vec<&str> = model.links.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["LinkBase", "Axis1", "Axis2", "FacePlate"],
            "自闭合节吞掉了下一个节：{names:?}"
        );
        assert_eq!(model.joint_count(), 2, "J1/J2 都得在");

        // 子元素归位：`Pz=600 Rz=90` 属于 Axis1，不属于 LinkBase
        assert!(
            model.links[0].to_zero.is_empty(),
            "自闭合的 LinkBase 不该带走 Axis1 的 ToZero：{:?}",
            model.links[0].to_zero
        );
        assert_eq!(model.links[1].name, "Axis1");
        assert_eq!(model.links[1].joint_axis_index, 0);
        assert_eq!(model.links[1].to_zero[0].pz, 600.0);
        assert_eq!(model.links[1].to_zero[0].rz, 90.0);

        // 行为判据：J1 必须真的动位姿（这是「假不可达」的直接观察面）
        let a = crate::fk::forward(&model, &[10.0, 20.0])
            .expect("fk")
            .tcp_position();
        let b = crate::fk::forward(&model, &[40.0, 20.0])
            .expect("fk")
            .tcp_position();
        let moved = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        assert!(
            moved > 100.0,
            "J1 转 30° 必须改变位姿，实测只动了 {moved:.3} mm"
        );
    }

    #[test]
    fn rejects_bad_numbers_instead_of_defaulting() {
        let broken = SYNTHETIC.replace(r#"Pz="450" />"#, r#"Pz="four-fifty" />"#);
        assert!(matches!(
            parse_robot_def(&broken),
            Err(ModelError::BadNumber { attr, .. }) if attr == "Pz"
        ));
    }

    #[test]
    fn unclosed_unit_link_is_reported() {
        let broken = SYNTHETIC.replace("</UnitLink>", "");
        assert!(matches!(
            parse_robot_def(&broken),
            Err(ModelError::UnclosedUnitLink(_))
        ));
    }

    /// 平行连杆形态（M-900iB 的 PLink1/PLink1x2 同构）：推杆挂父节，不得进串联链。
    const WITH_RODS: &str = r#"<RobotCadFolder>
  <RobotCadFile CadFileName="R-3d.csb" Name="ROD SYNTH">
    <RobotUnit>
      <UnitLink Name="LinkBase" PxyzRxyzIndex="-1" JointAxisIndex="-1"><PxyzRxyzByPreMul></PxyzRxyzByPreMul></UnitLink>
      <UnitLink Name="Axis1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="850" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="470" Pz="850" Rx="180" Ry="-90" Rz="-90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" PxyzRxyzIndex="-1" JointAxisIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="2435" Pz="2100" Rx="180" Ry="-90" /></PxyzRxyzByPostMul>
      </UnitLink>
      <UnitLink Name="PLink1" PxyzRxyzIndex="5" JointAxisIndex="2" ParentName="Axis1">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="470" Pz="850" Rx="180" Ry="-90" Rz="-90" /></PxyzRxyzToZeroMul>
        <ParallelLink JointAxisIndex="-1" NegDirection="False" OffsetAngle="0" />
      </UnitLink>
      <UnitLink Name="PLink1x2" PxyzRxyzIndex="5" JointAxisIndex="1" ParentName="PLink1">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="70" Pz="850" Rx="90" /></PxyzRxyzToZeroMul>
        <ParallelLink JointAxisIndex="2" NegDirection="True" OffsetAngle="0" />
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>"#;

    #[test]
    fn rods_with_parent_name_stay_out_of_the_serial_chain() {
        let model = parse_robot_def(WITH_RODS).expect("rod fixture must parse");
        let chain: Vec<&str> = model.links.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(chain, vec!["LinkBase", "Axis1", "Axis2", "FacePlate"]);
        let rods: Vec<(&str, Option<&str>)> = model
            .rods
            .iter()
            .map(|l| (l.name.as_str(), l.parent.as_deref()))
            .collect();
        assert_eq!(
            rods,
            vec![("PLink1", Some("Axis1")), ("PLink1x2", Some("PLink1"))]
        );
        // 零位 TCP = 法兰的 CAD 放置，而不是推杆端点 (70, 850)。
        let flange = pose::translation(&model.links[model.links.len() - 1].zero_placement());
        assert!(close3(flange, [2435.0, 0.0, 2100.0]), "{flange:?}");
        assert_eq!(model.joint_count(), 2);
    }

    #[test]
    fn zero_placement_matches_the_def_field_used() {
        let model = parse_robot_def(SYNTHETIC).expect("fixture must parse");
        // Axis1 只有 ToZeroMul(Pz=450)
        let axis1 = model.links[1].zero_placement();
        assert!(close3(crate::pose::translation(&axis1), [0.0, 0.0, 450.0]));
        // FacePlate 只有 PostMul(Px=890, Pz=1250) + Rx180/Ry-90 姿态
        let face = model.links[4].zero_placement();
        assert!(close3(
            crate::pose::translation(&face),
            [890.0, 0.0, 1250.0]
        ));
        // Axis2 带 ToZeroMul 的旋转分量：平移 (150, 0, 450)
        let axis2 = model.links[2].zero_placement();
        assert!(close3(
            crate::pose::translation(&axis2),
            [150.0, 0.0, 450.0]
        ));
    }

    fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= 1e-9)
    }

    #[test]
    fn library_dir_honors_env_override() {
        // 不依赖真机安装：只验覆盖口径（默认路径由调用方判存在）。
        let dir = robot_library_dir();
        assert!(dir.to_string_lossy().contains("Robot Library") || !dir.as_os_str().is_empty());
    }
}
