//! `rgx reach dataset`：**G2.2 可达性对拍点集生成器**（协议 `docs/c2-reach-protocol.md` v1.0 §1）。
//!
//! 协议要求（§1.1–§1.4）：四桶（`random` / `grid` / `boundary` / `extreme`）、数量下限、
//! 1.35× 额定臂展外接包络、**生成期严禁用 `rgx reach` 预过滤**、固定 `seed` + PRNG、
//! 坐标固定 3 位小数、冻结 `points_sha256`，以及 §1.4 的 **J 组合族 / 姿态族必含清单**。
//!
//! ## 设计要点（都是协议里写死的口径）
//!
//! - **不预过滤**：本模块**不调用 IK、不判断可达性**。「哪些点真的够不着」由对拍时的
//!   两侧结论决定（协议 §3.0）。生成期唯一的可达性代理是**解析几何**（工作空间球/包络），
//!   用来控制「落在腹地 vs 落在边界外」的比例（§1.1 的经验目标 50%–75% 落在理论空间内）。
//! - **关节空间的边界族**（单轴软限位 / J2+J3 耦合窗口 / 腕奇异 / 万向锁 / J1J2 同向反向）
//!   以**关节向量**构造，再用 FK 转成笛卡尔位姿（`Fk` 闭包注入 ⇒ 单测可用合成 FK）。
//! - **冻结哈希**：对**规范化后的 points 数组**（键排序、紧凑分隔符）算 SHA-256
//!   （仓内自带实现 `sha256_hex`，**不引新依赖**，见 ADR-002 的「零额外依赖」承诺）。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use rgx_kin::limits::{CouplingLimit, JointLimits};

/// 点集 schema 版本（协议 §1.3）。
pub const DATASET_SCHEMA: &str = "rgx-reach-points/v0.1";

/// 生成参数（协议 §1.1–§1.4）。
#[derive(Debug, Clone, PartialEq)]
pub struct DatasetParams {
    /// 点集 id（冻结后不可变）。
    pub dataset_id: String,
    /// 机型标签（写进点集，便于对拍报告绑定四元组）。
    pub robot_model: String,
    /// PRNG 种子。
    pub seed: u64,
    /// 四桶数量（`random` ≥100 / `grid` ≥20 / `boundary` ≥20 / `extreme` ≥10）。
    pub counts: BucketCounts,
    /// 零位 TCP 锚点（mm）。
    pub anchor_tcp: [f64; 3],
    /// 额定最大臂展（mm）。
    pub max_reach_mm: f64,
    /// 外扩倍率（协议默认 1.35）。
    pub random_scale: f64,
    /// `uframe` 六元组（协议首轮锁定全零）。
    pub uframe: [f64; 6],
    /// `utool` 六元组（协议首轮锁定全零）。
    pub utool: [f64; 6],
}

/// 四桶数量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BucketCounts {
    /// `random` 桶（协议：正式批次 ≥100）。
    pub random: usize,
    /// `grid` 桶（≥20）。
    pub grid: usize,
    /// `boundary` 桶（≥20）。
    pub boundary: usize,
    /// `extreme` 桶（≥10）。
    pub extreme: usize,
}

impl Default for BucketCounts {
    fn default() -> Self {
        // 网格 = 3 径向层 × 3 高度层 × 3 方位角 = 27（≥20 ✓）；
        // 边界 = §1.4 A 表的 7 个族（2+2+6+2+2+2+4 = 20 ✓）；
        // 极端 = §1.1 的 4 类 × 3 = 12（≥10 ✓）。
        Self {
            random: 100,
            grid: 27,
            boundary: 20,
            extreme: 12,
        }
    }
}

impl BucketCounts {
    /// 协议 §1.1 的正式批次下限（`random` ≥100 / `grid` ≥20 / `boundary` ≥20 / `extreme` ≥10）。
    pub const MIN: BucketCounts = BucketCounts {
        random: 100,
        grid: 20,
        boundary: 20,
        extreme: 10,
    };

    /// 总点数。
    pub fn total(&self) -> usize {
        self.random + self.grid + self.boundary + self.extreme
    }

    /// 防溢出的总点数（`None` = 累加溢出）。
    pub fn checked_total(&self) -> Option<usize> {
        self.random
            .checked_add(self.grid)?
            .checked_add(self.boundary)?
            .checked_add(self.extreme)
    }

    /// 是否满足协议下限。
    pub fn meets_minimum(&self) -> bool {
        self.random >= Self::MIN.random
            && self.grid >= Self::MIN.grid
            && self.boundary >= Self::MIN.boundary
            && self.extreme >= Self::MIN.extreme
    }
}

/// 一个点（协议 §1.3 的 `points[]` 元素）。
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// 点 id（如 `R001` / `B014` / `E001` / `G001`）。
    pub id: String,
    /// 所属桶。
    pub bucket: &'static str,
    /// 笛卡尔位姿 `XYZWPR`（mm/deg）。
    pub pose: [f64; 6],
    /// 构型标签（协议 §1.2：每点显式携带）。
    pub config: String,
    /// 哨兵标记（`extreme` 桶的不可达哨兵；其余为 `None`）。
    pub sentinel: Option<String>,
    /// §1.4 必含族标签（`bnd_*` / `pose_*`；`random`/`grid` 为 `None`）。
    pub family: Option<String>,
}

/// 生成出来的点集。
#[derive(Debug, Clone, PartialEq)]
pub struct Dataset {
    /// 参数回显。
    pub params: DatasetParams,
    /// 全部点（按桶与 id 排序）。
    pub points: Vec<Point>,
    /// `points_sha256`（规范化 points 数组的 SHA-256 前 64 位十六进制）。
    pub points_sha256: String,
}

/// 关节向量 → 笛卡尔位姿的注入闭包（真实实现用 `rgx_kin::fk`，单测用合成 FK）。
pub type Fk<'a> = dyn Fn(&[f64; 6]) -> Option<[f64; 6]> + 'a;

/// SplitMix64（协议 §1.3 指定的 PRNG 之一）：确定性、跨语言可复现。
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// 新建一个 PRNG。
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// 下一个 u64。
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 下一个 `[0, 1)` 均匀实数。
    pub fn next_f64(&mut self) -> f64 {
        // 用高 53 位（IEEE754 双精度尾数）⇒ 均匀且与语言无关。
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// `[lo, hi)` 区间的均匀实数。
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }
}

/// 舍入到协议规定的小数位（协议 §1.3 硬规则 2：**统一 3 位小数** = 0.001mm / 0.001°）。
pub fn round3(v: f64) -> f64 {
    let text = format!("{v:.3}");
    text.parse::<f64>().unwrap_or(v)
}

/// 规范化后的点数组（哈希与落盘共用 ⇒ 哈希即内容）。
fn canonical_points(points: &[Point]) -> serde_json::Value {
    serde_json::Value::Array(
        points
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id,
                    "bucket": p.bucket,
                    "pose": {
                        "x": p.pose[0], "y": p.pose[1], "z": p.pose[2],
                        "w": p.pose[3], "p": p.pose[4], "r": p.pose[5],
                    },
                    "config": p.config,
                    "sentinel": p.sentinel,
                    "family": p.family,
                })
            })
            .collect(),
    )
}

/// 点集的 `points_sha256`。
pub fn points_sha256(points: &[Point]) -> String {
    let text = serde_json::to_string(&canonical_points(points)).unwrap_or_default();
    sha256_hex(text.as_bytes())
}

/// 生成点集。
///
/// `limits` 给单轴限位与耦合窗口（§1.4 的 `bnd_single_limit` / `bnd_coupling` 族靠它们布点）；
/// `fk` 把关节向量转成笛卡尔位姿。两者缺一 ⇒ 明确报错（**不做近似替代**）。
pub fn generate(
    params: &DatasetParams,
    limits: &JointLimits,
    couplings: &[CouplingLimit],
    fk: &Fk<'_>,
) -> Result<Dataset, String> {
    if !params.counts.meets_minimum() {
        return Err(format!(
            "数量不满足协议下限（§1.1）：random≥100 / grid≥20 / boundary≥20 / extreme≥10，实际 {:?}",
            params.counts
        ));
    }
    if !params.max_reach_mm.is_finite() || params.max_reach_mm <= 0.0 {
        return Err("max_reach_mm 必须为有限正数".into());
    }
    if !params.random_scale.is_finite() || params.random_scale <= 0.0 {
        return Err("random_scale 必须为有限正数".into());
    }
    if params.anchor_tcp.iter().any(|v| !v.is_finite()) {
        return Err("anchor_tcp 三个分量必须均为有限数".into());
    }
    validate_counts_bounds(&params.counts)?;
    let total = params
        .counts
        .checked_total()
        .ok_or_else(|| "counts 四桶总和溢出".to_string())?;
    let mut rng = SplitMix64::new(params.seed);
    let mut points: Vec<Point> = Vec::with_capacity(total);

    // ── random 桶：1.35× 外接包络内采样；用**解析工作空间球**控制腹地/边界比例（不预过滤可达性）
    let envelope = params.random_scale * params.max_reach_mm;
    let inner = params.max_reach_mm;
    for i in 0..params.counts.random {
        let id = format!("R{:03}", i + 1);
        // 一半走球壳（方向均匀 + 半径分层），一半走外接盒。
        let (x, y, z) = if i % 2 == 0 {
            // 球：方向均匀；半径按「40% 在理论空间内、10% 在内外缘之间」分层。
            let u = rng.range(-1.0, 1.0);
            let phi = rng.range(0.0, std::f64::consts::TAU);
            let r = if i % 5 < 2 {
                rng.range(0.15 * inner, 0.95 * inner)
            } else {
                rng.range(0.98 * inner, envelope)
            };
            let s = (1.0 - u * u).max(0.0).sqrt();
            (
                params.anchor_tcp[0] + r * s * phi.cos(),
                params.anchor_tcp[1] + r * s * phi.sin(),
                params.anchor_tcp[2] + r * u,
            )
        } else {
            (
                params.anchor_tcp[0] + rng.range(-envelope, envelope),
                params.anchor_tcp[1] + rng.range(-envelope, envelope),
                params.anchor_tcp[2] + rng.range(-envelope, envelope),
            )
        };
        // 姿态：协议 §1.2 要求覆盖 w/p/r 连续范围（不是单一固定姿态）。
        let w = rng.range(-180.0, 180.0);
        let p = rng.range(-85.0, 85.0);
        let r = rng.range(-180.0, 180.0);
        points.push(Point {
            id,
            bucket: "random",
            pose: [
                round3(x),
                round3(y),
                round3(z),
                round3(w),
                round3(p),
                round3(r),
            ],
            config: "N U T, 0, 0, 0".into(),
            sentinel: None,
            family: None,
        });
    }

    // ── grid 桶：3 径向层 × 3 高度层 × 3 方位角，姿态按 §1.4 B 的四种臂姿轮转
    const POSE_FAMILIES: [(&str, [f64; 3]); 4] = [
        ("pose_horizontal", [180.0, 0.0, 0.0]),
        ("pose_down", [180.0, -90.0, 0.0]),
        ("pose_side", [180.0, 0.0, 90.0]),
        ("pose_roll", [180.0, 0.0, 135.0]),
    ];
    let mut gi = 0usize;
    'grid: for radial in 0..3 {
        for height in 0..3 {
            for azim in 0..3 {
                if gi >= params.counts.grid {
                    break 'grid;
                }
                let r = params.max_reach_mm * (0.35 + 0.3 * radial as f64);
                let z = params.anchor_tcp[2] * (0.4 + 0.35 * height as f64);
                let az = std::f64::consts::TAU * (azim as f64 / 3.0);
                let (fam, wpr) = POSE_FAMILIES[gi % POSE_FAMILIES.len()];
                points.push(Point {
                    id: format!("G{:03}", gi + 1),
                    bucket: "grid",
                    pose: [
                        round3(params.anchor_tcp[0] + r * az.cos()),
                        round3(params.anchor_tcp[1] + r * az.sin()),
                        round3(z),
                        round3(wpr[0]),
                        round3(wpr[1]),
                        round3(wpr[2]),
                    ],
                    config: "N U T, 0, 0, 0".into(),
                    sentinel: None,
                    family: Some(fam.into()),
                });
                gi += 1;
            }
        }
    }

    // ── boundary 桶：§1.4 A 的七个 J 组合族（每族 ≥2 点；单轴族逐轴各一点）
    let push_joint = |points: &mut Vec<Point>,
                      family: &str,
                      joints: [f64; 6],
                      fk: &Fk<'_>|
     -> Result<(), String> {
        let pose = fk(&joints).ok_or_else(|| {
            format!("{family}: FK 失败（关节 {joints:?}）⇒ 该族点无法落成笛卡尔位姿")
        })?;
        let idx = points.len();
        points.push(Point {
            id: format!("B{:03}", idx + 1),
            bucket: "boundary",
            pose: [
                round3(pose[0]),
                round3(pose[1]),
                round3(pose[2]),
                round3(pose[3]),
                round3(pose[4]),
                round3(pose[5]),
            ],
            config: "N U T, 0, 0, 0".into(),
            sentinel: None,
            family: Some(family.into()),
        });
        Ok(())
    };

    // bnd_reach：最大臂展外缘 ±20mm（用解析球面方向，姿态水平前伸）
    for (k, delta) in [-20.0f64, 20.0f64].iter().enumerate() {
        let r = params.max_reach_mm + delta;
        let az = std::f64::consts::TAU * (k as f64 / 2.0);
        points.push(Point {
            id: format!("B{:03}", points.len() + 1),
            bucket: "boundary",
            pose: [
                round3(params.anchor_tcp[0] + r * az.cos()),
                round3(params.anchor_tcp[1] + r * az.sin()),
                round3(params.anchor_tcp[2]),
                180.0,
                0.0,
                0.0,
            ],
            config: "N U T, 0, 0, 0".into(),
            sentinel: None,
            family: Some("bnd_reach".into()),
        });
    }
    // bnd_base_blind：基座内球盲区边缘（正上方 + 正侧方各一点）
    for az in [0.0f64, std::f64::consts::FRAC_PI_2] {
        points.push(Point {
            id: format!("B{:03}", points.len() + 1),
            bucket: "boundary",
            pose: [
                round3(200.0 * az.cos()),
                round3(200.0 * az.sin()),
                round3(150.0),
                180.0,
                -90.0,
                0.0,
            ],
            config: "N U T, 0, 0, 0".into(),
            sentinel: None,
            family: Some("bnd_base_blind".into()),
        });
    }
    // bnd_single_limit：逐轴贴着软限位（距界 ≤3°）各一点
    for axis in 0..6 {
        let [lo, hi] = limits.joints[axis];
        let target = if (hi - lo).abs() > 1.0 {
            hi - 3.0
        } else {
            lo + 3.0
        };
        let mut joints = [0.0f64; 6];
        joints[axis] = target;
        push_joint(&mut points, "bnd_single_limit", joints, fk)?;
    }
    // bnd_coupling：贴着耦合窗口上下沿各一点（窗口来自限位表的 couplings）
    let Some(coupling) = couplings.first() else {
        return Err(
            "bnd_coupling 族需要限位表里的 couplings 条目（如 J2+J3 ∈ [-61.8, 65.82]）⇒ \
             请在 limits.json 对应机型下补 \"couplings\"（协议 §1.4 A）"
                .into(),
        );
    };
    for edge in [coupling.min, coupling.max].into_iter().flatten() {
        // 沿耦合轴分配：把窗口边界分给参与系数最大的两根轴（其余为 0）。
        let mut joints = [0.0f64; 6];
        let mut coeffs: Vec<(usize, f64)> = coupling
            .coeffs
            .iter()
            .enumerate()
            .filter(|(_, c)| c.abs() > 0.0)
            .map(|(i, c)| (i, *c))
            .collect();
        coeffs.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if coeffs.len() >= 2 {
            let (i1, c1) = coeffs[0];
            let (i2, c2) = coeffs[1];
            let v1 = edge * 0.5 / c1.abs();
            let v2 = edge * 0.5 / c2.abs();
            joints[i1] = v1 * c1.signum();
            joints[i2] = v2 * c2.signum();
        } else if coeffs.len() == 1 {
            let (i1, c1) = coeffs[0];
            joints[i1] = edge / c1;
        }
        push_joint(&mut points, "bnd_coupling", joints, fk)?;
    }
    // bnd_wrist_sing：腕部奇异邻域 |J5| ≤ 3°
    for j5 in [0.0f64, 3.0].iter().copied() {
        let mut joints = [0.0f64; 6];
        joints[4] = j5;
        joints[3] = 30.0;
        push_joint(&mut points, "bnd_wrist_sing", joints, fk)?;
    }
    // bnd_gimbal：万向锁邻域 |P| ∈ [87°, 89.9°]（用 FK 出来的姿态不好直接控制 ⇒ 用直球面点 + 竖直姿态近似）
    // ⚠ 协议要求 |P| 落在 [87°,89.9°]：这里用**关节空间的腕俯仰**构造（J4 接近 ±90°），
    //   姿态由 FK 决定 ⇒ 落点的 |P| 由 FK 实算（§1.4 D 的统计会核）。
    for j4 in [87.0f64, 89.9].iter().copied() {
        let mut joints = [0.0f64; 6];
        joints[3] = j4;
        joints[4] = 30.0;
        push_joint(&mut points, "bnd_gimbal", joints, fk)?;
    }
    // bnd_j12_same：J1 ±120° × J2 ±60°
    for j1 in [120.0f64, -120.0].iter().copied() {
        for j2 in [60.0f64, -60.0].iter().copied() {
            let mut joints = [0.0f64; 6];
            joints[0] = j1;
            joints[1] = j2;
            joints[4] = 30.0;
            push_joint(&mut points, "bnd_j12_same", joints, fk)?;
        }
    }

    // ── extreme 桶：§1.1 的四类极端（每类 3 点），**必含不可达哨兵**
    let push_extreme = |points: &mut Vec<Point>, family: &str, pose: [f64; 6], sentinel: &str| {
        let idx = points.len();
        points.push(Point {
            id: format!("E{:03}", idx + 1),
            bucket: "extreme",
            pose: [
                round3(pose[0]),
                round3(pose[1]),
                round3(pose[2]),
                round3(pose[3]),
                round3(pose[4]),
                round3(pose[5]),
            ],
            config: "N U T, 0, 0, 0".into(),
            sentinel: Some(sentinel.into()),
            family: Some(family.into()),
        });
    };
    for k in 0..3 {
        let far = params.max_reach_mm * 2.0 + 1000.0 * k as f64;
        push_extreme(
            &mut points,
            "ext_far_reach",
            [
                params.anchor_tcp[0] + far,
                params.anchor_tcp[1],
                params.anchor_tcp[2],
                180.0,
                0.0,
                0.0,
            ],
            "must_unreachable:far_reach",
        );
    }
    for (dy, dz, dr) in [
        (1800.0f64, 0.0f64, 0.0f64),
        (0.0, 1500.0, 0.0),
        (0.0, 0.0, 180.0),
    ] {
        push_extreme(
            &mut points,
            "ext_offset",
            [
                params.anchor_tcp[0],
                params.anchor_tcp[1] + dy,
                params.anchor_tcp[2] + dz,
                180.0,
                0.0,
                dr,
            ],
            "must_unreachable:offset",
        );
    }
    for z in [-2000.0f64, -1000.0, 4000.0] {
        push_extreme(
            &mut points,
            "ext_floor_ceiling",
            [
                params.anchor_tcp[0],
                params.anchor_tcp[1],
                z,
                180.0,
                0.0,
                0.0,
            ],
            "must_unreachable:floor_or_ceiling",
        );
    }
    for (k, axis) in [0usize, 4, 5].into_iter().enumerate() {
        let mut joints = [0.0f64; 6];
        let [lo, hi] = limits.joints[axis];
        joints[axis] = if k % 2 == 0 { hi + 25.0 } else { lo - 25.0 };
        let pose = fk(&joints).ok_or_else(|| "ext_hard_limit: FK 失败".to_string())?;
        push_extreme(
            &mut points,
            "ext_hard_limit",
            [pose[0], pose[1], pose[2], pose[3], pose[4], pose[5]],
            "must_unreachable:hard_limit",
        );
    }

    // 排序与冻结哈希
    points.sort_by(|a, b| a.id.cmp(&b.id));
    let hash = points_sha256(&points);
    Ok(Dataset {
        params: params.clone(),
        points,
        points_sha256: hash,
    })
}

/// §1.4 的必含族覆盖自检（生成器自证 + 单测用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    /// 缺哪些 J 组合族。
    pub missing_joint_families: Vec<String>,
    /// 缺哪些姿态族。
    pub missing_pose_families: Vec<String>,
    /// 四桶数量是否达标。
    pub counts_ok: bool,
}

impl Coverage {
    /// 是否全部覆盖。
    pub fn ok(&self) -> bool {
        self.counts_ok
            && self.missing_joint_families.is_empty()
            && self.missing_pose_families.is_empty()
    }
}

/// §1.4 A 表的 J 组合族清单。
pub const JOINT_FAMILIES: [&str; 7] = [
    "bnd_reach",
    "bnd_base_blind",
    "bnd_single_limit",
    "bnd_coupling",
    "bnd_wrist_sing",
    "bnd_gimbal",
    "bnd_j12_same",
];

/// §1.4 B 表的姿态族清单。
pub const POSE_FAMILIES: [&str; 4] = ["pose_horizontal", "pose_down", "pose_side", "pose_roll"];

/// 检查点集是否覆盖 §1.4 的必含清单。
pub fn check_coverage(dataset: &Dataset) -> Coverage {
    let families: BTreeMap<&str, usize> = dataset
        .points
        .iter()
        .filter_map(|p| p.family.as_deref())
        .fold(BTreeMap::new(), |mut acc, f| {
            *acc.entry(f).or_insert(0) += 1;
            acc
        });
    let missing_joint_families = JOINT_FAMILIES
        .iter()
        .filter(|f| families.get(**f).copied().unwrap_or(0) < 2)
        .map(|f| f.to_string())
        .collect();
    let missing_pose_families = POSE_FAMILIES
        .iter()
        .filter(|f| families.get(**f).copied().unwrap_or(0) < 1)
        .map(|f| f.to_string())
        .collect();
    Coverage {
        missing_joint_families,
        missing_pose_families,
        counts_ok: dataset.params.counts.meets_minimum(),
    }
}

/// 点集 JSON（协议 §1.3 的 `rgx-reach-points/v0.1`）。
pub fn dataset_json(dataset: &Dataset) -> serde_json::Value {
    let p = &dataset.params;
    serde_json::json!({
        "schema_version": DATASET_SCHEMA,
        "dataset_id": p.dataset_id,
        "robot_model": p.robot_model,
        "generator": {
            "tool": "rgx-reach-dataset",
            "version": env!("CARGO_PKG_VERSION"),
            "prng": "splitmix64",
            "seed": p.seed,
        },
        "envelope_mm": {
            "anchor_tcp": p.anchor_tcp,
            "max_reach_mm": p.max_reach_mm,
            "random_scale": p.random_scale,
        },
        "uframe": p.uframe,
        "utool": p.utool,
        "counts": {
            "random": p.counts.random,
            "grid": p.counts.grid,
            "boundary": p.counts.boundary,
            "extreme": p.counts.extreme,
            "total": p.counts.total(),
        },
        "points_sha256": dataset.points_sha256,
        "points": canonical_points(&dataset.points),
    })
}

/// `rgx reach dataset --out <file> --model <label|def> --limits <limits.json> [--seed n] [--counts ...]`
pub fn run(args: &[&str]) -> ExitCode {
    let mut out_path: Option<&str> = None;
    let mut model_spec: Option<&str> = None;
    let mut limits_path: Option<&str> = None;
    let mut seed: u64 = 20261208;
    let mut dataset_id: Option<String> = None;
    let mut counts = BucketCounts::default();
    let mut anchor_tcp = [1600.0, 0.0, 1200.0];
    let mut max_reach_mm = 2500.0f64;
    let mut random_scale = 1.35f64;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out_path = Some(v),
                    None => {
                        eprintln!("--out needs a path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(v) => model_spec = Some(v),
                    None => {
                        eprintln!("--model needs a label or .def path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--limits" => {
                i += 1;
                match args.get(i) {
                    Some(v) => limits_path = Some(v),
                    None => {
                        eprintln!("--limits needs a limits JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--seed" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) => seed = v,
                    None => {
                        eprintln!("--seed needs an integer");
                        return ExitCode::from(2);
                    }
                }
            }
            "--dataset-id" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match validate_dataset_id(v) {
                        Ok(()) => dataset_id = Some(v.to_string()),
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--dataset-id needs a string");
                        return ExitCode::from(2);
                    }
                }
            }
            "--counts" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match parse_counts(v) {
                        Ok(v) => counts = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--counts needs 'random,grid,boundary,extreme'");
                        return ExitCode::from(2);
                    }
                }
            }
            "--anchor-tcp" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match parse_anchor_tcp(v) {
                        Ok(v) => anchor_tcp = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--anchor-tcp needs 'x,y,z'");
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-reach-mm" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match parse_finite_positive("--max-reach-mm", v) {
                        Ok(v) => max_reach_mm = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--max-reach-mm needs a number");
                        return ExitCode::from(2);
                    }
                }
            }
            "--random-scale" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match parse_finite_positive("--random-scale", v) {
                        Ok(v) => random_scale = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--random-scale needs a number");
                        return ExitCode::from(2);
                    }
                }
            }
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx reach dataset --out <file> --model <label|def> --limits <limits.json>\n       \
                     [--seed n] [--dataset-id id] [--counts r,g,b,e] [--anchor-tcp x,y,z] [--max-reach-mm mm]"
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let (Some(out_path), Some(model_spec)) = (out_path, model_spec) else {
        eprintln!(
            "usage: rgx reach dataset --out <file> --model <label|def> --limits <limits.json>\n       \
             [--seed n] [--dataset-id id] [--counts r,g,b,e] [--anchor-tcp x,y,z] [--max-reach-mm mm]"
        );
        return ExitCode::from(2);
    };
    let Some(limits_path) = limits_path else {
        eprintln!(
            "需要 --limits：§1.4 的 `bnd_single_limit`（贴单轴软限位）与 `bnd_coupling`（贴 J2+J3 窗口）\n\
             必须贴着**真实**限位布点 ⇒ 限位表来自目标工位的 $MRR_GRP[1]（协议 §6 前置 3）"
        );
        return ExitCode::from(2);
    };
    let model = match crate::kin_resolve_model(model_spec) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let limits_text = match std::fs::read_to_string(limits_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {limits_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let table = match rgx_kin::limits::LimitTable::from_json(&limits_text) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("INVALID {limits_path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let joint_limits = match table.get(&model.name) {
        Ok(l) => l.clone(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let couplings = table.couplings(&model.name).unwrap_or(&[]).to_vec();
    let params = DatasetParams {
        dataset_id: dataset_id
            .unwrap_or_else(|| format!("c2_{}_{}_s{}", model.name.replace('-', "_"), seed, seed)),
        robot_model: model.name.clone(),
        seed,
        counts,
        anchor_tcp,
        max_reach_mm,
        random_scale,
        uframe: [0.0; 6],
        utool: [0.0; 6],
    };
    let fk = |joints: &[f64; 6]| -> Option<[f64; 6]> {
        let chain = rgx_kin::fk::forward(&model, joints).ok()?;
        let tcp = chain.tcp_pose();
        Some([tcp.x, tcp.y, tcp.z, tcp.w, tcp.p, tcp.r])
    };
    let dataset = match generate(&params, &joint_limits, &couplings, &fk) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::FAILURE;
        }
    };
    let coverage = check_coverage(&dataset);
    if !coverage.ok() {
        eprintln!(
            "FAIL §1.4 覆盖不足：缺 J 组合族 {:?} / 缺姿态族 {:?} / 数量达标={}",
            coverage.missing_joint_families, coverage.missing_pose_families, coverage.counts_ok
        );
        return ExitCode::FAILURE;
    }
    let doc = dataset_json(&dataset);
    let text =
        serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
    let out = Path::new(out_path);
    // 父目录语义保持：仍自动创建缺失目录，但创建失败时显式报错（不再静默忽略）。
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Err(e) = std::fs::create_dir_all(parent) {
            eprintln!(
                "FAIL 写 {out_path} 失败：创建父目录 {} 失败：{e}",
                parent.display()
            );
            return ExitCode::FAILURE;
        }
    }
    if let Err(e) = atomic_write_file(out, format!("{text}\n").as_bytes()) {
        eprintln!("FAIL {e}");
        return ExitCode::FAILURE;
    }
    println!(
        "dataset={} points={} sha256={} → {}",
        dataset.params.dataset_id,
        dataset.points.len(),
        dataset.points_sha256,
        out_path
    );
    println!(
        "桶计数 random={} grid={} boundary={} extreme={}；§1.4 必含族全覆盖 ✓",
        dataset.params.counts.random,
        dataset.params.counts.grid,
        dataset.params.counts.boundary,
        dataset.params.counts.extreme
    );
    ExitCode::SUCCESS
}

/// `--counts` 单项上限（防 `Vec::with_capacity` 超大分配 OOM）。
const MAX_BUCKET_COUNT: usize = 100_000;
/// `--counts` 四桶总和上限（防超大分配 OOM）。
const MAX_TOTAL_COUNT: usize = 100_000;

fn validate_counts_bounds(counts: &BucketCounts) -> Result<(), String> {
    for (field, value) in [
        ("random", counts.random),
        ("grid", counts.grid),
        ("boundary", counts.boundary),
        ("extreme", counts.extreme),
    ] {
        if value > MAX_BUCKET_COUNT {
            return Err(format!(
                "--counts 字段 {field}={value} 超过单项上限 {MAX_BUCKET_COUNT}（防超大分配 OOM）"
            ));
        }
    }
    let total = counts
        .checked_total()
        .ok_or_else(|| "--counts 四桶总和溢出 usize 上限".to_string())?;
    if total > MAX_TOTAL_COUNT {
        return Err(format!(
            "--counts 四桶总和 {total} 超过上限 {MAX_TOTAL_COUNT}（防超大分配 OOM）"
        ));
    }
    Ok(())
}

fn parse_count_field(field: &str, raw: &str) -> Result<usize, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(format!("--counts 字段 {field} 为空（需要十进制非负整数）"));
    }
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "--counts 字段 {field} 必须是十进制非负整数（拒绝负号/符号/非数字），实际 {raw:?}"
        ));
    }
    s.parse::<usize>()
        .map_err(|_| format!("--counts 字段 {field} 溢出 usize 上限：{raw:?}"))
}

fn parse_counts(spec: &str) -> Result<BucketCounts, String> {
    let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
    if parts.len() != 4 {
        return Err(format!(
            "--counts needs 'random,grid,boundary,extreme'（恰 4 项），实际 {spec:?}"
        ));
    }
    let counts = BucketCounts {
        random: parse_count_field("random", parts[0])?,
        grid: parse_count_field("grid", parts[1])?,
        boundary: parse_count_field("boundary", parts[2])?,
        extreme: parse_count_field("extreme", parts[3])?,
    };
    validate_counts_bounds(&counts)?;
    if !counts.meets_minimum() {
        return Err(format!(
            "--counts 数量不满足协议下限（§1.1）：random≥{} / grid≥{} / boundary≥{} / extreme≥{}，实际 {:?}",
            BucketCounts::MIN.random,
            BucketCounts::MIN.grid,
            BucketCounts::MIN.boundary,
            BucketCounts::MIN.extreme,
            counts
        ));
    }
    Ok(counts)
}

fn parse_anchor_tcp(spec: &str) -> Result<[f64; 3], String> {
    let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
    if parts.len() != 3 {
        return Err(format!(
            "--anchor-tcp 需要恰 3 个逗号分隔的有限数 'x,y,z'，实际 {spec:?}"
        ));
    }
    const FIELDS: [&str; 3] = ["x", "y", "z"];
    let mut out = [0.0f64; 3];
    for (idx, raw) in parts.iter().enumerate() {
        if raw.is_empty() {
            return Err(format!(
                "--anchor-tcp 字段 {} 为空（需要有限数），实际 {spec:?}",
                FIELDS[idx]
            ));
        }
        let value = raw
            .parse::<f64>()
            .map_err(|_| format!("--anchor-tcp 字段 {} 不是数字：{raw:?}", FIELDS[idx]))?;
        if !value.is_finite() {
            return Err(format!(
                "--anchor-tcp 字段 {} 必须是有限数（拒绝 NaN/±Inf），实际 {raw:?}",
                FIELDS[idx]
            ));
        }
        out[idx] = value;
    }
    Ok(out)
}

fn parse_finite_positive(option: &str, raw: &str) -> Result<f64, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(format!("{option} 需要有限正数，实际为空"));
    }
    let value = s
        .parse::<f64>()
        .map_err(|_| format!("{option} 需要有限正数（解析失败）：{raw:?}"))?;
    if !value.is_finite() {
        return Err(format!(
            "{option} 必须是有限正数（拒绝 NaN/±Inf），实际 {raw:?}"
        ));
    }
    if value <= 0.0 {
        return Err(format!("{option} 必须 >0，实际 {raw:?}"));
    }
    Ok(value)
}

fn validate_dataset_id(id: &str) -> Result<(), String> {
    if id.trim().is_empty() {
        return Err("--dataset-id 不能为空".into());
    }
    if let Some(c) = id.chars().find(|c| c.is_control()) {
        return Err(format!(
            "--dataset-id 不能含控制字符/换行（发现 U+{:04X}）",
            c as u32
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------- 原子落盘

static REACH_DATASET_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件路径（时间戳 + pid + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, stamp: u128) -> PathBuf {
    loop {
        let nonce = REACH_DATASET_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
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
        .ok_or_else(|| format!("写 {} 失败：输出路径没有文件名", dest.display()))?
        .to_string_lossy()
        .into_owned();
    // 预检 ①：父目录若存在必须是目录（缺失父目录由调用方显式创建/报错）。
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "写 {} 失败：父路径 {} 不是目录",
                    dest.display(),
                    parent.display()
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "写 {} 失败：检查父目录 {} 失败：{e}",
                    dest.display(),
                    parent.display()
                ));
            }
        }
    }
    // 预检 ②：目标要么不存在，要么是常规文件（目录等先拒）。
    match std::fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "写 {} 失败：目标路径不是常规文件，拒绝覆盖",
                dest.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!("写 {} 失败：检查目标路径失败：{e}", dest.display()));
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
                return Err(format!(
                    "写 {} 失败：创建临时文件 {} 失败：{e}",
                    dest.display(),
                    tmp.display()
                ));
            }
        }
    };
    // ② 写入全量字节并 `sync_all`；失败 ⇒ 删临时文件，旧目标原样保留。
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "写 {} 失败：写临时文件 {} 失败：{e}",
            dest.display(),
            tmp.display()
        ));
    }
    // ③ 发布：rename 替换目标；失败 ⇒ 删临时文件，旧目标字节原样保留。
    if let Err(e) = rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写 {} 失败：发布失败：{e}", dest.display()));
    }
    Ok(())
}

// ───────────────────────────────────────────────────────────── SHA-256（自带实现，零新依赖）

/// SHA-256（十六进制小写）。
///
/// 仓内自带（**不引新依赖**：ADR-002 的「零额外依赖」承诺）；向量见 NIST FIPS 180-4。
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
            (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_fk(joints: &[f64; 6]) -> Option<[f64; 6]> {
        // 合成 FK：位置 = 各轴贡献（够用来测「族有没有落点」），姿态 = P(J4)。
        Some([
            joints[0] * 2.0 + joints[1] * 3.0,
            joints[2] * 2.0,
            joints[3] * 2.0 + joints[4] * 1.5,
            180.0,
            joints[3],
            joints[5],
        ])
    }

    fn sample_limits() -> JointLimits {
        JointLimits {
            joints: [
                [-170.0, 170.0],
                [-66.0, 100.0],
                [-139.789, 244.0],
                [-190.0, 190.0],
                [-120.0, 120.0],
                [-360.0, 360.0],
            ],
            source: "synthetic".into(),
        }
    }

    fn sample_coupling() -> CouplingLimit {
        CouplingLimit {
            coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            min: Some(-61.8),
            max: Some(65.82),
            source: "synthetic".into(),
        }
    }

    fn sample_params() -> DatasetParams {
        DatasetParams {
            dataset_id: "c2_test_s42".into(),
            robot_model: "TEST".into(),
            seed: 42,
            counts: BucketCounts::default(),
            anchor_tcp: [1600.0, 0.0, 1200.0],
            max_reach_mm: 2500.0,
            random_scale: 1.35,
            uframe: [0.0; 6],
            utool: [0.0; 6],
        }
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn generator_meets_bucket_minimums_and_family_coverage() {
        let params = sample_params();
        let dataset = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .expect("dataset");
        assert!(dataset.params.counts.meets_minimum());
        let counts: BTreeMap<&str, usize> =
            dataset.points.iter().fold(BTreeMap::new(), |mut acc, p| {
                *acc.entry(p.bucket).or_insert(0) += 1;
                acc
            });
        assert_eq!(counts["random"], 100);
        assert!(counts["grid"] >= 20);
        assert!(counts["boundary"] >= 20);
        assert!(counts["extreme"] >= 10);
        let coverage = check_coverage(&dataset);
        assert!(
            coverage.ok(),
            "覆盖不足：joint={:?} pose={:?} counts_ok={}",
            coverage.missing_joint_families,
            coverage.missing_pose_families,
            coverage.counts_ok
        );
    }

    #[test]
    fn generator_is_deterministic_and_rounds_to_three_decimals() {
        let params = sample_params();
        let a = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .unwrap();
        let b = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .unwrap();
        assert_eq!(a.points_sha256, b.points_sha256, "同 seed 必须逐点相同");
        assert_ne!(
            a.points_sha256,
            generate(
                &DatasetParams {
                    seed: 43,
                    ..params.clone()
                },
                &sample_limits(),
                &[sample_coupling()],
                &synthetic_fk
            )
            .unwrap()
            .points_sha256,
            "换 seed 必须换点集"
        );
        for p in &a.points {
            for v in p.pose {
                assert!(
                    (v * 1000.0 - (v * 1000.0).round()).abs() < 1e-6,
                    "坐标必须落在 3 位小数：{v}"
                );
            }
        }
    }

    #[test]
    fn generator_does_not_pre_filter_unreachable_points() {
        // 生成期**不做可达性过滤** ⇒ 必然存在落在理论工作空间之外的点
        //（协议 §1.1：点集要自然同时含可达与不可达点）。
        let params = sample_params();
        let dataset = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .unwrap();
        let far = dataset
            .points
            .iter()
            .filter(|p| {
                p.pose[0].abs() > params.max_reach_mm * params.random_scale
                    || p.pose[1].abs() > params.max_reach_mm * params.random_scale
                    || p.pose[2].abs() > params.max_reach_mm * params.random_scale
            })
            .count();
        assert!(far > 0, "点集里应有落在 1.35× 包络外的点（证明没被预过滤）");
        let sentinels = dataset
            .points
            .iter()
            .filter(|p| p.sentinel.is_some())
            .count();
        assert!(
            sentinels >= 10,
            "extreme 桶必须含不可达哨兵（实测 {sentinels}）"
        );
    }

    #[test]
    fn generator_requires_coupling_window_for_its_family() {
        let params = sample_params();
        let err = generate(&params, &sample_limits(), &[], &synthetic_fk).expect_err("缺耦合窗口");
        assert!(err.contains("couplings"), "{err}");
    }

    #[test]
    fn generator_rejects_counts_below_protocol_minimum() {
        let params = DatasetParams {
            counts: BucketCounts {
                random: 10,
                ..BucketCounts::default()
            },
            ..sample_params()
        };
        let err = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .expect_err("数量不足");
        assert!(err.contains("下限"), "{err}");
    }
    fn test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rgx_reach_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn leftover_names(dir: &Path, keep: &str) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != keep)
            .collect()
    }

    #[test]
    fn anchor_tcp_validation_rejects_non_finite_and_malformed() {
        for spec in [
            "NaN,0,0", "0,inf,0", "-inf,0,0", "0,NaN,0", "0,0,inf", "0,0", "1,2,3,4", "1,,2",
            ",0,0", "a,0,0", "0,0,x",
        ] {
            let err = parse_anchor_tcp(spec).expect_err(spec);
            assert!(err.contains("--anchor-tcp"), "{spec}: {err}");
        }
        assert_eq!(parse_anchor_tcp("1600,0,1200"), Ok([1600.0, 0.0, 1200.0]));
        assert_eq!(parse_anchor_tcp("-5,0,1e9"), Ok([-5.0, 0.0, 1e9]));
        assert_eq!(parse_anchor_tcp("0, 0, 0"), Ok([0.0, 0.0, 0.0]));
    }

    #[test]
    fn max_reach_and_random_scale_require_finite_positive() {
        for option in ["--max-reach-mm", "--random-scale"] {
            for raw in ["NaN", "inf", "-inf", "-1", "0", "-0", "abc", ""] {
                let err = parse_finite_positive(option, raw).expect_err(&format!("{option}={raw}"));
                assert!(err.contains(option), "{option}={raw}: {err}");
            }
            assert_eq!(parse_finite_positive(option, "2500").expect("ok"), 2500.0);
            assert_eq!(parse_finite_positive(option, "1.35").expect("ok"), 1.35);
            assert_eq!(parse_finite_positive(option, "0.5").expect("ok"), 0.5);
        }
    }

    #[test]
    fn counts_validation_rejects_bad_values_and_bounds_without_oom() {
        assert_eq!(
            parse_counts("100,20,20,10"),
            Ok(BucketCounts {
                random: 100,
                grid: 20,
                boundary: 20,
                extreme: 10,
            })
        );
        assert_eq!(
            parse_counts(" 800 , 27 , 20 , 12 "),
            Ok(BucketCounts {
                random: 800,
                grid: 27,
                boundary: 20,
                extreme: 12,
            })
        );
        // 低于协议下限：明确 MIN 错误。
        let err = parse_counts("0,0,0,0").expect_err("全零必须拒");
        assert!(err.contains("下限"), "{err}");
        let err = parse_counts("10,20,20,10").expect_err("random 不足必须拒");
        assert!(err.contains("random"), "{err}");

        // 负号 / 空段 / 非数字 / 项数错 / 溢出。
        let err = parse_counts("-1,20,20,10").expect_err("负号必须拒");
        assert!(err.contains("random"), "{err}");
        let err = parse_counts("100,-1,20,10").expect_err("负号必须拒");
        assert!(err.contains("grid"), "{err}");
        let err = parse_counts("100,20,,10").expect_err("空段必须拒");
        assert!(err.contains("boundary"), "{err}");
        let err = parse_counts("+1,20,20,10").expect_err("正号不是十进制数字");
        assert!(err.contains("random"), "{err}");
        let err = parse_counts("1.5,20,20,10").expect_err("小数必须拒");
        assert!(err.contains("random"), "{err}");
        let err = parse_counts("100,20,20").expect_err("项数错必须拒");
        assert!(err.contains("4"), "{err}");
        let err =
            parse_counts("999999999999999999999999999999,20,20,10").expect_err("overflow 必须拒");
        assert!(err.contains("溢出") || err.contains("上限"), "{err}");

        // 上限：单项与总和都必须有界（不会触发 Vec::with_capacity 超大分配）。
        let err = parse_counts(&format!("{},20,20,10", MAX_BUCKET_COUNT + 1))
            .expect_err("单项超上限必须拒");
        assert!(err.contains("单项上限"), "{err}");
        let huge = format!("{},20,20,10", usize::MAX);
        let err = parse_counts(&huge).expect_err("usize::MAX 必须拒");
        assert!(err.contains("单项上限"), "{err}");
        let err = parse_counts("100000,20,20,10").expect_err("总和超上限必须拒");
        assert!(err.contains("总和"), "{err}");
        let err = parse_counts("60000,60000,20,10").expect_err("总和超上限必须拒");
        assert!(err.contains("总和"), "{err}");
    }

    #[test]
    fn dataset_id_validation_rejects_empty_and_control_chars() {
        for bad in [
            "", "   ", "abc\ndef", "abc\rdef", "a\tb", "a\0b", "\u{0007}",
        ] {
            let err = validate_dataset_id(bad).expect_err("非法 dataset-id 必须拒");
            assert!(
                err.contains("--dataset-id") || err.contains("dataset-id"),
                "{bad:?}: {err}"
            );
        }
        assert_eq!(validate_dataset_id("c2_synth_s42"), Ok(()));
        assert_eq!(validate_dataset_id("c2_模型_1"), Ok(()));
    }

    #[test]
    fn generator_rejects_non_finite_or_non_positive_envelope_params() {
        let cases: [(&str, DatasetParams); 5] = [
            (
                "max_reach_mm",
                DatasetParams {
                    max_reach_mm: f64::NAN,
                    ..sample_params()
                },
            ),
            (
                "max_reach_mm",
                DatasetParams {
                    max_reach_mm: f64::INFINITY,
                    ..sample_params()
                },
            ),
            (
                "random_scale",
                DatasetParams {
                    random_scale: f64::NAN,
                    ..sample_params()
                },
            ),
            (
                "random_scale",
                DatasetParams {
                    random_scale: 0.0,
                    ..sample_params()
                },
            ),
            (
                "anchor_tcp",
                DatasetParams {
                    anchor_tcp: [0.0, f64::NEG_INFINITY, 0.0],
                    ..sample_params()
                },
            ),
        ];
        for (needle, params) in cases {
            let err = generate(
                &params,
                &sample_limits(),
                &[sample_coupling()],
                &synthetic_fk,
            )
            .expect_err(needle);
            assert!(err.contains(needle), "{needle}: {err}");
        }
        let huge_counts = DatasetParams {
            counts: BucketCounts {
                random: MAX_BUCKET_COUNT + 1,
                ..BucketCounts::default()
            },
            ..sample_params()
        };
        let err = generate(
            &huge_counts,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .expect_err("超大 counts 必须在分配前拒");
        assert!(err.contains("上限"), "{err}");
    }

    #[test]
    fn dataset_json_is_parseable_and_deterministic_bytes() {
        let params = sample_params();
        let a = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .expect("dataset");
        let b = generate(
            &params,
            &sample_limits(),
            &[sample_coupling()],
            &synthetic_fk,
        )
        .expect("dataset");
        let text_a = format!(
            "{}\n",
            serde_json::to_string_pretty(&dataset_json(&a)).expect("pretty")
        );
        let text_b = format!(
            "{}\n",
            serde_json::to_string_pretty(&dataset_json(&b)).expect("pretty")
        );
        assert_eq!(text_a, text_b, "同 seed 序列化必须逐字节一致");
        let parsed: serde_json::Value = serde_json::from_str(&text_a).expect("valid json");
        assert_eq!(parsed["schema_version"], DATASET_SCHEMA);
        assert_eq!(parsed["points_sha256"], a.points_sha256);
    }

    #[test]
    fn atomic_write_replaces_target_and_leaves_no_temp_file() {
        let dir = test_dir("atomic_ok");
        let dest = dir.join("out.json");
        std::fs::write(&dest, b"old bytes").expect("seed");

        atomic_write_file(&dest, b"new bytes\n").expect("write must succeed");
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "new bytes\n");
        let leftovers = leftover_names(&dir, "out.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
        assert!(
            leftovers
                .iter()
                .all(|n| !n.contains(".tmp-") && !n.contains(".bak-"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_publish_failure_keeps_old_bytes_and_cleans_temp() {
        let dir = test_dir("atomic_fail");
        let dest = dir.join("out.json");
        std::fs::write(&dest, b"old json bytes").expect("seed");

        let err = atomic_write_file_with(&dest, b"new json bytes", |_from, _to| {
            Err(std::io::Error::other("injected rename failure"))
        })
        .expect_err("发布失败必须报错");
        assert!(err.contains("out.json"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "old json bytes",
            "发布失败时旧目标字节必须原样保留"
        );
        let leftovers = leftover_names(&dir, "out.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
        assert!(
            leftovers
                .iter()
                .all(|n| !n.contains(".tmp-") && !n.contains(".bak-"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_refuses_a_directory_target() {
        let dir = test_dir("atomic_dir");
        let dest = dir.join("out.json");
        std::fs::create_dir_all(&dest).expect("mkdir target");

        let err = atomic_write_file(&dest, b"new bytes").expect_err("目录目标必须拒");
        assert!(err.contains("不是常规文件"), "{err}");
        assert!(dest.is_dir(), "目录目标必须原样保留");
        let leftovers = leftover_names(&dir, "out.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
