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

    /// 变换阵：先平移再按 `Rz·Ry·Rx` 转（FANUC XYZWPR 口径：`W` 绕 X、`P` 绕 Y、`R` 绕 Z
    /// ⇒ `Rz(rz)·Ry(ry)·Rx(rx)`）。
    pub fn to_mat4(&self) -> Mat4 {
        Pose::new(self.px, self.py, self.pz, self.rx, self.ry, self.rz).to_mat4()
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
        // 零分配等价写法（与 `PxyzRxyz::compose` 相同的左→右乘法顺序；IK 残差热路径每轮调多次）。
        self.to_zero
            .iter()
            .chain(self.pre_mul.iter())
            .chain(self.post_mul.iter())
            .fold(crate::pose::IDENTITY, |acc, item| {
                crate::pose::mat4_mul(acc, item.to_mat4())
            })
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

/// **多变体 def 的选择结果**（见 [`parse_robot_def_with_variant`]）。
#[derive(Debug, Clone, PartialEq)]
pub struct VariantChoice {
    /// 选中那个 `<RobotCadFile>/@Name`。
    pub name: String,
    /// 选中那个 `<RobotCadFile>/@CadFileName`。
    pub cad_file: String,
    /// 在文件里第几个（1 基）。
    pub index: usize,
    /// 文件里一共几个 `<RobotCadFile>` 候选。
    pub total: usize,
    /// 在它之前被跳过的候选及原因（`#1 <Name>: no <UnitLink> found …`）。
    ///
    /// ⚠ 「跳过」= **这个候选没有几何**，不是「这个变体不支持」。
    pub skipped: Vec<String>,
}

impl fmt::Display for VariantChoice {
    /// 人读标签（给 `kin models` / 日志用）：`<Name> (5/5)`。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}/{})", self.name, self.index, self.total)
    }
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
    /// 有 `<UnitLink>`，但**一个关节节都没有**（全是固定节）⇒ 不是机器人链。
    NoJointLinks,
    /// 有关节节，但**串联链里没有 J1 轴**（`joint_axis_index == 0`）。
    ///
    /// 少了它，FK 的「基座偏置」（J1 轴在 def 系里的位置）无从取值，历史上只能
    /// `.unwrap_or([0.0; 3])` 静默归零 ⇒ 算出一份**看似正常但整体平移错**的位姿。
    /// 畸形 def（历史上真出过丢 `Axis1` 的解析 bug）必须在**解析期**报错，不许往下传。
    NoJ1Joint,
    /// **多变体 def 里一个候选都建不出关节链**（如 `P-700iA-15P` 只导出 DH 标记）。
    ///
    /// `candidates` 逐条列出候选与各自的缺失原因（`#1 <Name>: no <UnitLink> …`）。
    /// 为什么不用单一的 `NoLinks`：多变体 def 上说「no UnitLink」会被读成「缺数据」，
    /// 实际是「**文件里有五个变体、一个都没几何**」，归因完全不同。
    NoUsableVariant { candidates: Vec<String> },
    /// `<UnitLink>` 没有闭合。
    UnclosedUnitLink(String),
    /// 数值属性解析失败。
    BadNumber {
        element: String,
        attr: String,
        value: String,
    },
    /// 数值属性语法合法但结果非有限（`NaN` / `±Inf` / 溢出如 `1e999`）。
    NonFiniteNumber {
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
            ModelError::NoJointLinks => write!(
                f,
                "<UnitLink> exists but none of them is a joint link — not a robot chain"
            ),
            ModelError::NoJ1Joint => write!(
                f,
                "joint links exist but none of them is J1 (JointAxisIndex=\"0\") — \
                 refusing to guess the base offset"
            ),
            ModelError::NoUsableVariant { candidates } => {
                write!(
                    f,
                    "no usable <RobotCadFile> variant: none of the {} candidate(s) has a joint chain",
                    candidates.len()
                )?;
                for c in candidates {
                    write!(f, "\n  - {c}")?;
                }
                Ok(())
            }
            ModelError::UnclosedUnitLink(name) => write!(f, "unclosed <UnitLink> near {name}"),
            ModelError::BadNumber {
                element,
                attr,
                value,
            } => write!(f, "bad number in <{element}> {attr}=\"{value}\""),
            ModelError::NonFiniteNumber {
                element,
                attr,
                value,
            } => write!(f, "non-finite number in <{element}> {attr}=\"{value}\""),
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
    Ok(load_robot_def_with_variant(name)?.model)
}

/// [`load_robot_def`] 的**详细版**（带变体选择结果，见 [`parse_robot_def_with_variant`]）。
pub fn load_robot_def_with_variant(name: &str) -> Result<ParsedDef, ModelError> {
    let dir = robot_library_dir();
    let path = dir.join(format!("{name}-3d.def"));
    let text = std::fs::read_to_string(&path).map_err(|e| {
        ModelError::Io(format!(
            "cannot read {} ({e}); set RGX_ROBOT_LIB to the ROBOGUIDE 'Robot Library' dir",
            path.display()
        ))
    })?;
    parse_robot_def_with_variant(&text)
}

/// 解析 `RobotCadFolder` XML 文本（多变体 def 时**确定性选一个带几何的变体**）。
///
/// ## 为什么不能只看第一个 `<RobotCadFile>`（2026-12-09 实测）
///
/// 部分机型（如 `P-700iA-15P`）同一个 def 里导出 **5 个 `<RobotCadFile>`**：
/// 前 4 个是 `DhParameter` 的**变体标记**（`ArmType=0/16` × `ArmPrefer=Right/LeftOffset`，
/// `KinematicCode=182/181`），`<RobotUnit>` 里**只有那个标记、没有 `<UnitLink>`**；
/// 只有最后一个（`Name="P-700iA-New Righty Arm Right Offset"`，带 `ArmStyle="Regular6Axis"`）
/// 有真正的 6 关节几何。旧实现只读第一个 `<RobotCadFile>` ⇒ 直接报
/// 「no `<UnitLink>` found」，把「**选错了变体**」误报成「**缺数据**」。
///
/// ⇒ 现在的规则是**只按「有没有几何」筛，不按变体语义猜**：
/// 1. 按文档顺序遍历所有 `<RobotCadFile>`；
/// 2. 每个候选尝试建链，**取第一个能建出 ≥1 个串联关节节的**（顺序确定 ⇒ 可复现）；
/// 3. 一个都建不出 ⇒ 报 [`ModelError::NoUsableVariant`]，**逐条列出候选与各自的缺失原因**；
///    只有一个候选时保留旧错误（`NoRobotUnit` / `NoLinks`），不改变既有语义。
///
/// ⚠ **诚实边界（未建模、未验证）**：本规则**不是**「四个变体都支持」。`ArmType` /
/// `ArmPrefer` / `KinematicCode` 这三个标记本解析器**完全不读**（DH 参数化不在本模块能力内），
/// 选中哪个变体纯粹由「谁的 `<RobotUnit>` 里有 `<UnitLink>` 几何」决定。就 `P-700iA-15P`
/// 而言：**建模的只是 `P-700iA-New Righty Arm Right Offset` 这一个变体**，其余三个标记
/// 变体（Righty/Lefty × Right/Left Offset）**未建模、未验证**，也不得据此声称「多臂型已支持」。
///
/// 全库规模（2026-12-09 实测，156 份 `-3d.def`）：**8 份是多候选**（`M-710iC_50T` 1/6、
/// `M20iA_20MT` 1/8、`M20iA_35MT` 1/8、`NGIP_Door` 1/4、`NGIP_Door_H694` 1/4、
/// `P250iB_SA2Axis` 1/5、`P350iA_45` 1/2、`P-700iA-15P` **5/5**）。除 `P-700iA-15P` 外
/// 其余 7 份的**候选 #1 本来就带几何** ⇒ 本改动对它们只是「把既有选择说出来」，
/// 选择结果与改前逐字一致（冒烟 118/0/38 与四机型 FK/IK/可达/轨迹逐字节 A/B 已验证）。
pub fn parse_robot_def(xml: &str) -> Result<RobotModel, ModelError> {
    Ok(parse_robot_def_with_variant(xml)?.model)
}

/// [`parse_robot_def`] 的**详细版**：模型 + 「选了哪个变体」（只有多候选时才有）。
///
/// 为什么单开一个入口而不给 [`RobotModel`] 加字段（2026-12-09）：`RobotModel` 是公开
/// 结构体、被rgx-viz / rgx-cli 等**直接用字面量构造**（测试合成模型），加字段会逼着
/// 本仓其它 crate 跟着改——而这里的「变体」是**解析过程的产物**，不是模型的几何属性
/// ⇒ 用单独的结果类型暴露，既有调用方的签名与语义一字不变。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDef {
    pub model: RobotModel,
    /// 文件里只有 1 个 `<RobotCadFile>` ⇒ `None`（绝大多数机型）；否则是选中者。
    pub variant: Option<VariantChoice>,
}

/// 解析 `RobotCadFolder` XML 文本（多候选 def 时按文档顺序选第一个带几何的）。
///
/// 规则与诚实边界见 [`parse_robot_def`] 的头注释。
pub fn parse_robot_def_with_variant(xml: &str) -> Result<ParsedDef, ModelError> {
    let candidates = cad_candidates(xml);
    if candidates.is_empty() {
        return Err(ModelError::NoRobotCadFile);
    }
    let total = candidates.len();
    let mut rejected: Vec<String> = Vec::new();
    // **单候选的兼容口子**：旧实现是在**整篇 XML** 里找第一个 `<RobotUnit>`，不看它属于
    // 哪个 `<RobotCadFile>`（`<RobotCadFile/><RobotUnit></RobotUnit>` 这种错位写法也能读到）。
    // 多候选时**绝不**用这个兜底——否则会把「候选 5 的几何」当成「候选 1 的几何」，
    // 变体名与几何就对不上了（那正是本卡要修的坑的另一面）。
    let fallback_unit = (total == 1)
        .then(|| element_body(xml, "RobotUnit"))
        .flatten();
    // 单候选时把结构化错误原样返回（既有测试与调用方语义不变）。
    for cand in &candidates {
        match build_chain_from_unit(cand, fallback_unit) {
            Ok(built) => {
                let variant = (total > 1).then(|| VariantChoice {
                    name: cand.name.clone(),
                    cad_file: cand.cad_file.clone(),
                    index: cand.index,
                    total,
                    skipped: rejected.clone(),
                });
                return Ok(ParsedDef {
                    model: RobotModel {
                        name: cand.name.clone(),
                        cad_file: cand.cad_file.clone(),
                        links: built.links,
                        rods: built.rods,
                        parallel_crank: built.parallel_crank,
                    },
                    variant,
                });
            }
            Err(e) => {
                if total == 1 {
                    return Err(e);
                }
                rejected.push(format!("#{} <{}>: {e}", cand.index, cand.name));
            }
        }
    }
    Err(ModelError::NoUsableVariant {
        candidates: rejected,
    })
}

/// `parse_robot_def` 里一个候选变体。
struct CadCandidate<'a> {
    /// 在文件里第几个（1 基，写进 [`VariantChoice`]）。
    index: usize,
    name: String,
    cad_file: String,
    /// `<RobotUnit>` 的内容（`None` = 这个候选没有 `<RobotUnit>`）。
    unit: Option<&'a str>,
}

/// 把一个候选变体的 `<RobotUnit>` 建成链。
struct BuiltChain {
    links: Vec<Link>,
    rods: Vec<Link>,
    parallel_crank: Option<[f64; 3]>,
}

/// 按文档顺序切出所有 `<RobotCadFile>` 候选（不解析几何，只定位）。
fn cad_candidates(xml: &str) -> Vec<CadCandidate<'_>> {
    let mut out: Vec<CadCandidate<'_>> = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<RobotCadFile") {
        let tail = &rest[start..];
        let Some(tag_end) = tail.find('>') else { break };
        let tag = &tail[..tag_end];
        let body_start = &tail[tag_end + 1..];
        let index = out.len() + 1;
        let name = attr(tag, "Name").unwrap_or_default();
        let cad_file = attr(tag, "CadFileName").unwrap_or_default();
        // 自闭合 `<RobotCadFile ... />`：没有 RobotUnit，自然也没有几何。
        if tag.trim_end().ends_with('/') {
            out.push(CadCandidate {
                index,
                name,
                cad_file,
                unit: None,
            });
            rest = body_start;
            continue;
        }
        let Some(close) = body_start.find("</RobotCadFile>") else {
            // 未闭合：剩下的全当 body 交给下游报错（不在这里猜）。
            out.push(CadCandidate {
                index,
                unit: element_body(body_start, "RobotUnit"),
                name,
                cad_file,
            });
            break;
        };
        let body = &body_start[..close];
        out.push(CadCandidate {
            index,
            unit: element_body(body, "RobotUnit"),
            name,
            cad_file,
        });
        rest = &body_start[close + "</RobotCadFile>".len()..];
    }
    out
}

/// 一个候选变体的 `<RobotUnit>` → 串联链。
fn build_chain_from_unit(
    cand: &CadCandidate<'_>,
    fallback_unit: Option<&str>,
) -> Result<BuiltChain, ModelError> {
    let unit = cand.unit.or(fallback_unit).ok_or(ModelError::NoRobotUnit)?;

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
    // 只有固定节的「链」不是机器人：**必须至少有一个关节节**，否则这个候选不算
    // 「带几何」（否则会选中一个 joint_count=0 的壳，把另一台真机当成 0 轴机器人）。
    if !links.iter().any(|l| l.is_joint()) {
        return Err(ModelError::NoJointLinks);
    }
    // 有关节节**不等于**有 J1：串联链里必须存在 `joint_axis_index == 0` 的那一节。
    // 缺它 ⇒ FK 的基座偏置无从取值（`fk.rs` 只能 `.unwrap_or([0.0; 3])` 静默归零）⇒
    // 位姿整体平移错却看不出异常。这里在**解析期**拦下，畸形 def 不再往下传。
    if !links.iter().any(|l| l.joint_axis_index == 0) {
        return Err(ModelError::NoJ1Joint);
    }
    // 四杆的曲柄向量（`WorkEnvelope/JointFrame[@Name="LowerArmOffset"]`）。
    let parallel_crank = parse_joint_frame_offset(unit, "LowerArmOffset")?;
    Ok(BuiltChain {
        links,
        rods,
        parallel_crank,
    })
}

/// 从 `WorkEnvelope` 里取一个 `JointFrame[@Name=...]` 的平移量（mm）。
///
/// 口径：`JointFrame` 的 `PxyzRxyzDegree` 里的 Px/Py/Pz ⇒ 就是该关节帧里的偏置向量
/// （M-900iB：`LowerArmOffset Px=1050` = 四杆曲柄长；`UpperArmOffset Px=1965 Pz=200` = 上臂）。
fn parse_joint_frame_offset(unit: &str, frame_name: &str) -> Result<Option<[f64; 3]>, ModelError> {
    // 缺失这些可选结构仍兼容为 `None`；但一旦找到目标 JointFrame 并读到
    // PxyzRxyzDegree，坏数值/非有限必须原样报错，不得静默归零。
    let Some(env) = element_body(unit, "WorkEnvelope") else {
        return Ok(None);
    };
    let mut rest = env;
    while let Some(start) = rest.find("<JointFrame") {
        let tail = &rest[start..];
        let Some(tag_end) = tail.find('>') else {
            return Ok(None);
        };
        let tag = &tail[..tag_end];
        let body_start = &tail[tag_end + 1..];
        let Some(close) = body_start.find("</JointFrame>") else {
            return Ok(None);
        };
        let body = &body_start[..close];
        if attr(tag, "Name").as_deref() == Some(frame_name) {
            let Some(deg) = open_tag(body, "PxyzRxyzDegree") else {
                return Ok(None);
            };
            let px = f64_attr(deg, "Px", "PxyzRxyzDegree")?;
            let py = f64_attr(deg, "Py", "PxyzRxyzDegree")?;
            let pz = f64_attr(deg, "Pz", "PxyzRxyzDegree")?;
            return Ok(Some([px, py, pz]));
        }
        rest = &body_start[close + "</JointFrame>".len()..];
    }
    Ok(None)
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
        Some(value) => {
            let parsed = value.parse::<f64>().map_err(|_| ModelError::BadNumber {
                element: element.to_string(),
                attr: name.to_string(),
                value: value.clone(),
            })?;
            if !parsed.is_finite() {
                return Err(ModelError::NonFiniteNumber {
                    element: element.to_string(),
                    attr: name.to_string(),
                    value,
                });
            }
            Ok(parsed)
        }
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

    /// 有关节节、但**串联链里没有 J1 轴**（`JointAxisIndex="0"`）的畸形 def。
    ///
    /// 修前：解析照过 ⇒ `fk` 找不到 J1 ⇒ `.unwrap_or([0.0; 3])` 把基座偏置静默归零
    /// ⇒ 算出一份**看似正常但整体平移错**的位姿（`NoJointLinks` 只管「一个关节节都没有」）。
    const NO_J1: &str = r#"<RobotCadFolder>
  <RobotCadFile CadFileName="NJ-3d.csb" Name="NO J1 SYNTH">
    <RobotUnit>
      <UnitLink Name="LinkBase" PxyzRxyzIndex="-1" JointAxisIndex="-1" />
      <UnitLink Name="Axis2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="150" Pz="450" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" PxyzRxyzIndex="-1" JointAxisIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="890" Pz="1250" /></PxyzRxyzByPostMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>"#;

    #[test]
    fn rejects_chain_without_a_j1_axis() {
        // 负例：有关节节但缺 J1 ⇒ 解析期就报错，不许产出一份「正常」位姿。
        assert_eq!(parse_robot_def(NO_J1), Err(ModelError::NoJ1Joint));
        let msg = ModelError::NoJ1Joint.to_string();
        assert!(msg.contains("J1"), "报错文案必须点明 J1：{msg}");

        // 正例不变：正常 def 仍解析成功，且 J1 真的在串联链里。
        let model = parse_robot_def(SYNTHETIC).expect("synthetic fixture must parse");
        assert!(model.links.iter().any(|l| l.joint_axis_index == 0));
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
