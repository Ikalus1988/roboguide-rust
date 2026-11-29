//! 链式正运动学（FK）。
//!
//! ## 口径状态（先读这段）
//!
//! 实测 `*-3d.def` 里每节 `PxyzRxyzToZeroMul`（固定节用 `PxyzRxyzByPostMul`）给的是该节
//! **在机器人基座系、零位时的放置**，不是相对父节的偏移。按相对偏移直接连乘会得到物理
//! 不可能的结果——M-10iA/12 零位 TCP 会落到 `y = -3880 mm`（reach 只有 1.42 m），
//! 归因与证据挂在 issue #2。所以本模块按「绝对零位放置 + 相对化」的读法实现：
//!
//! ```text
//! Z_i = 第 i 节零位放置（Link::zero_placement）
//! T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R(axis_i, ±θ_i)        T_{-1} = I
//! ```
//!
//! 由此得到一条**全库可验的恒等式**：`θ = 0 ⇒ T_i = Z_i`（零位自洽），见
//! `tests/robot_library.rs`。这条只是「与 CAD 数据自洽」，**不是**与 ROBOGUIDE 动起来的
//! 一致性——那需要 S4 的控制器时段采样校准。
//!
//! ## 明确未校准的部分
//!
//! 1. **关节轴向**：`PxyzRxyzIndex` 只认实测本体机型出现的 `5`（按绕该节 Z 轴处理），
//!    其它取值（如 `M20iA_*MT`、`M-710iC_50T` 的 Axis1 = 1）直接
//!    [`FkError::UnsupportedRotationIndex`]，不猜；
//! 2. **平行连杆**：M-10iA 系列 J3↔J2 机械耦合按未建模处理，在 [`Chain::unmodeled`]
//!    逐条点名，调用方无法视而不见。
//!
//! 校准后要改的只有 [`joint_rotation`] 与平行连杆项；解析与位姿口径不动。

use std::fmt;

use crate::model::{Link, RobotModel};
use crate::pose::{self, Mat4, Pose};

/// FK 结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    /// 逐节累积变换（与 [`RobotModel::links`] 同序），末节含 FacePlate/法兰。
    pub frames: Vec<Mat4>,
    /// 法兰/TCP 位姿（链末累积变换）。
    pub tcp: Mat4,
    /// 未建模、需 S4 校准的项（平行连杆等），逐条点名。
    pub unmodeled: Vec<String>,
    /// **机构量**（名字 → 值）：构型约定与采样计划要用的几何量（如 `elbow_angle_deg`）。
    /// 串联链（def）没有 ⇒ 空。
    pub geometry: Vec<(String, f64)>,
}

impl Chain {
    /// TCP 位姿（`XYZWPR`，位置 mm / 姿态 deg）。
    pub fn tcp_pose(&self) -> Pose {
        Pose::from_mat4(&self.tcp)
    }

    /// TCP 位置（mm）。
    pub fn tcp_position(&self) -> [f64; 3] {
        pose::translation(&self.tcp)
    }
}

/// FK 错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FkError {
    /// 关节角数量与模型关节数不符。
    JointCountMismatch { need: usize, got: usize },
    /// `PxyzRxyzIndex` 取值未校准，拒绝猜测。
    UnsupportedRotationIndex { link: String, index: i32 },
}

impl fmt::Display for FkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FkError::JointCountMismatch { need, got } => {
                write!(f, "model needs {need} joint angles, got {got}")
            }
            FkError::UnsupportedRotationIndex { link, index } => write!(
                f,
                "link {link}: PxyzRxyzIndex={index} is not calibrated yet (only 5 = Z is, see issue #2 S4)"
            ),
        }
    }
}

impl std::error::Error for FkError {}

/// 任何能算 TCP 位姿的运动学模型（串联链 [`RobotModel`]、等效模型
/// [`crate::equiv::EquivModel`]……）。
///
/// IK 只依赖这个接口：**换模型不用改 IK**（厂商 def 链不可信时，换等效模型即可）。
pub trait KinematicModel {
    /// 关节数。
    fn joint_count(&self) -> usize;
    /// 关节角 → TCP 位姿。
    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, FkError>;
    /// **机构几何量**（给构型约定用）：名字 → 值（度 / mm，量的定义见各实现）。
    ///
    /// 为什么需要：有些构型字母（FANUC 的 U/D）本质上是**机构**决定的
    /// （「有效肘角朝上还是朝下」），不是关节角的线性组合 ⇒ 阈值拟合出来的规则
    /// 在留出验证上过不去（真机 51 姿：旧规则 11/13，几何规则 3/3 且零拟合参数）。
    /// 实现不了就返回 `None` ⇒ 调用方把该字母判成**不确定**（不参与支比较）。
    fn geometry(&self, _name: &str, _joints: &[f64]) -> Option<f64> {
        None
    }
}

impl KinematicModel for RobotModel {
    fn joint_count(&self) -> usize {
        RobotModel::joint_count(self)
    }

    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, FkError> {
        Ok(forward(self, joints)?.tcp_pose())
    }
}

/// 关节旋转（**待 S4 校准**：只认实测本体机型出现的 `5` = 绕该节 Z 轴）。
fn joint_rotation(link: &Link, joints_deg: &[f64]) -> Result<Mat4, FkError> {
    const ROTATION_INDEX_Z: i32 = 5;
    if link.pxyz_rxyz_index != ROTATION_INDEX_Z {
        return Err(FkError::UnsupportedRotationIndex {
            link: link.name.clone(),
            index: link.pxyz_rxyz_index,
        });
    }
    let raw = joints_deg[link.joint_axis_index as usize];
    let signed = if link.neg_direction { -raw } else { raw };
    Ok(pose::rot_z(signed.to_radians()))
}

/// 跑一条链的正运动学。
pub fn forward(model: &RobotModel, joints_deg: &[f64]) -> Result<Chain, FkError> {
    let need = model.joint_count();
    if joints_deg.len() != need {
        return Err(FkError::JointCountMismatch {
            need,
            got: joints_deg.len(),
        });
    }

    let mut acc = pose::IDENTITY;
    let mut prev_zero = pose::IDENTITY;
    let mut frames = Vec::with_capacity(model.links.len());
    let mut unmodeled = Vec::new();

    for link in &model.links {
        let zero = link.zero_placement();
        // T_i = T_{i-1} · Z_{i-1}^-1 · Z_i · R
        acc = pose::mat4_mul(acc, pose::inverse_rigid(&prev_zero));
        acc = pose::mat4_mul(acc, zero);
        if link.is_joint() {
            acc = pose::mat4_mul(acc, joint_rotation(link, joints_deg)?);
        }
        prev_zero = zero;

        if let Some(parallel) = link.parallel_link {
            unmodeled.push(format!(
                "{}: parallel link couples to joint {} (neg_direction={}, offset={}°)",
                link.name,
                parallel.joint_axis_index,
                parallel.neg_direction,
                parallel.offset_angle_deg
            ));
        }
        frames.push(acc);
    }

    Ok(Chain {
        frames,
        tcp: acc,
        unmodeled,
        geometry: Vec::new(),
    })
}

/// 两条关节序列在同一模型下的 TCP 偏差签名（G3.2 的 TCP 口径）。
#[derive(Debug, Clone, PartialEq)]
pub struct TcpDeviation {
    pub samples: usize,
    /// 最大位置偏差（mm）。
    pub max_pos_mm: f64,
    /// 位置偏差中位数（mm）。
    pub median_pos_mm: f64,
    /// 最大姿态偏差（度）。
    pub max_ori_deg: f64,
    /// 位置偏差最大的样本下标（便于回查原始数据）。
    pub worst_index: usize,
}

/// 逐点比较两条关节序列的 TCP（位置 + 姿态）。
///
/// - 长度不齐时按较短的一段比较（`samples` 返回实际比较数），不报错——
///   长度问题属于差分报告层（`rgx golden diff`）的判断；
/// - 某点 FK 失败直接冒泡 [`FkError`]（例如机型轴口径未校准），不跳过、不填零。
pub fn tcp_deviation(
    model: &RobotModel,
    a: &[[f64; 6]],
    b: &[[f64; 6]],
) -> Result<TcpDeviation, FkError> {
    let n = a.len().min(b.len());
    let mut pos = Vec::with_capacity(n);
    let mut max_ori = 0.0_f64;
    let mut worst_index = 0usize;
    let mut max_pos = 0.0_f64;
    for i in 0..n {
        let ta = forward(model, &a[i])?.tcp_pose();
        let tb = forward(model, &b[i])?.tcp_pose();
        let dx = ta.x - tb.x;
        let dy = ta.y - tb.y;
        let dz = ta.z - tb.z;
        let d = (dx * dx + dy * dy + dz * dz).sqrt();
        if d > max_pos {
            max_pos = d;
            worst_index = i;
        }
        pos.push(d);
        let ori = crate::pose::rotation_angle_deg(&ta, &tb);
        if ori > max_ori {
            max_ori = ori;
        }
    }
    let median = if pos.is_empty() {
        0.0
    } else {
        let mut sorted = pos.clone();
        sorted.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        sorted[sorted.len() / 2]
    };
    Ok(TcpDeviation {
        samples: n,
        max_pos_mm: max_pos,
        median_pos_mm: median,
        max_ori_deg: max_ori,
        worst_index,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Link, ParallelLink, PxyzRxyz, RobotModel};

    fn link(name: &str, joint: i32, neg: bool, zero: PxyzRxyz) -> Link {
        Link {
            name: name.to_string(),
            parent: None,
            joint_axis_index: joint,
            neg_direction: neg,
            pxyz_rxyz_index: if joint >= 0 { 5 } else { -1 },
            to_zero: if zero.is_identity() {
                vec![]
            } else {
                vec![zero]
            },
            pre_mul: vec![],
            post_mul: vec![],
            parallel_link: None,
        }
    }

    fn at(px: f64, pz: f64) -> PxyzRxyz {
        PxyzRxyz {
            px,
            pz,
            ..PxyzRxyz::default()
        }
    }

    /// 两节平面链（零位放置照 def 口径给成基座系绝对位置）：
    /// J1 在基座原点绕 Z，第二节零位在 X=1000 处。
    fn planar_chain() -> RobotModel {
        RobotModel {
            name: "PLANAR".to_string(),
            cad_file: "planar-3d.csb".to_string(),
            rods: vec![],
            links: vec![
                link("LinkBase", -1, false, PxyzRxyz::default()),
                link("Axis1", 0, false, PxyzRxyz::default()),
                link("Axis2", 1, false, at(1000.0, 0.0)),
            ],
        }
    }

    fn close(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tol)
    }

    #[test]
    fn zero_pose_is_the_cad_zero_placement() {
        let model = planar_chain();
        let chain = forward(&model, &[0.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [1000.0, 0.0, 0.0], 1e-9));
        assert_eq!(chain.frames.len(), 3);
        assert!(chain.unmodeled.is_empty());
        // 恒等式：θ=0 ⇒ T_i = Z_i
        assert!(close(
            pose::translation(&chain.frames[2]),
            pose::translation(&model.links[2].zero_placement()),
            1e-12
        ));
    }

    #[test]
    fn j1_quarter_turn_swings_the_arm_around_the_base_axis() {
        let chain = forward(&planar_chain(), &[90.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [0.0, 1000.0, 0.0], 1e-9));
    }

    #[test]
    fn neg_direction_flips_the_joint_sign() {
        let mut model = planar_chain();
        model.links[1].neg_direction = true;
        let chain = forward(&model, &[90.0, 0.0]).expect("planar chain must solve");
        assert!(close(chain.tcp_position(), [0.0, -1000.0, 0.0], 1e-9));
    }

    #[test]
    fn elevated_j1_keeps_the_height_and_the_radius() {
        // 真实机型形态：J1 垫高 450，臂展仍在基座系里绕 Z 转。
        let mut model = planar_chain();
        model.links[1] = link("Axis1", 0, false, at(0.0, 450.0));
        model.links[2] = link("Axis2", 1, false, at(1000.0, 450.0));
        let zero = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert!(close(zero.tcp_position(), [1000.0, 0.0, 450.0], 1e-9));

        let turned = forward(&model, &[90.0, 0.0]).expect("chain must solve");
        let p = turned.tcp_position();
        assert!(close(p, [0.0, 1000.0, 450.0], 1e-9), "{p:?}");
    }

    #[test]
    fn fixed_flange_link_is_applied() {
        let mut model = planar_chain();
        model
            .links
            .push(link("FacePlate", -1, false, at(1100.0, 0.0)));
        let chain = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert!(close(chain.tcp_position(), [1100.0, 0.0, 0.0], 1e-9));
        assert_eq!(model.joint_count(), 2);
    }

    #[test]
    fn joint_count_mismatch_is_an_error() {
        assert_eq!(
            forward(&planar_chain(), &[0.0]),
            Err(FkError::JointCountMismatch { need: 2, got: 1 })
        );
    }

    #[test]
    fn uncalibrated_rotation_index_refuses_to_guess() {
        let mut model = planar_chain();
        model.links[1].pxyz_rxyz_index = 1;
        assert!(matches!(
            forward(&model, &[0.0, 0.0]),
            Err(FkError::UnsupportedRotationIndex { index: 1, .. })
        ));
    }

    #[test]
    fn parallel_link_is_named_not_swallowed() {
        let mut model = planar_chain();
        model.links[2].parallel_link = Some(ParallelLink {
            joint_axis_index: 0,
            neg_direction: false,
            offset_angle_deg: 0.0,
        });
        let chain = forward(&model, &[0.0, 0.0]).expect("chain must solve");
        assert_eq!(chain.unmodeled.len(), 1);
        assert!(chain.unmodeled[0].contains("Axis2"));
        assert!(chain.unmodeled[0].contains("parallel link"));
    }

    #[test]
    fn tcp_deviation_is_zero_for_identical_joint_series() {
        let model = planar_chain_6();
        let a = vec![
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ];
        let d = tcp_deviation(&model, &a, &a).expect("same series must compare");
        assert_eq!(d.samples, 2);
        assert!(d.max_pos_mm < 1e-9);
        assert!(d.max_ori_deg < 1e-9);
    }

    #[test]
    fn tcp_deviation_grows_with_joint_error() {
        let model = planar_chain_6();
        let a = vec![[0.0; 6], [0.0; 6]];
        // J1 差 1°：JK 位置差 ≈ 2·r·sin(0.5°) ≈ 17.45mm（r=1000）
        let b = vec![[0.0; 6], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]];
        let d = tcp_deviation(&model, &a, &b).expect("compare");
        assert_eq!(d.samples, 2);
        assert!((d.max_pos_mm - 17.45).abs() < 0.05, "{d:?}");
        assert_eq!(d.worst_index, 1);
        assert!((d.max_ori_deg - 1.0).abs() < 1e-6, "{d:?}");
    }

    #[test]
    fn tcp_deviation_uses_the_shorter_series() {
        let model = planar_chain_6();
        let a = vec![[0.0; 6]; 3];
        let b = vec![[0.0; 6]; 1];
        assert_eq!(tcp_deviation(&model, &a, &b).expect("ok").samples, 1);
    }

    /// 6 轴合成模型（tcp_deviation 按模型关节数校验）。
    fn planar_chain_6() -> RobotModel {
        let mut m = planar_chain();
        // 零位放置是**绝对**的：后续轴若写 identity 会被当成「回到基座原点」，
        // 把上一节的位移抵消掉（T_i = T_{i-1}·Z_{i-1}^-1·Z_i）。所以沿用同一放置。
        for (i, name) in [(2, "Axis3"), (3, "Axis4"), (4, "Axis5"), (5, "Axis6")] {
            m.links.push(link(
                name,
                i,
                false,
                PxyzRxyz {
                    px: 1000.0,
                    ..PxyzRxyz::default()
                },
            ));
        }
        m
    }

    #[test]
    fn tcp_pose_reports_wpr_of_the_chain() {
        let chain = forward(&planar_chain(), &[90.0, 0.0]).expect("planar chain must solve");
        let tcp = chain.tcp_pose();
        assert!((tcp.x - 0.0).abs() < 1e-9);
        assert!((tcp.y - 1000.0).abs() < 1e-9);
        assert!((tcp.w - 90.0).abs() < 1e-9, "{tcp:?}");
    }
}
