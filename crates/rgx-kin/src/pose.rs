//! FANUC 位姿口径：`XYZWPR`（位置 mm / 姿态 deg），旋转口径
//! **`R = Rz(R) · Ry(P) · Rx(W)`**，其中 `W` 绕 **X**、`P` 绕 **Y**、`R` 绕 **Z**。
//!
//! ## 2026-12-12 订正（真机 SHOW CURPOS 对拍）：字段名曾与轴反着用
//!
//! 本模块此前的文档口径写的是 `R = Rz(W)·Ry(P)·Rx(R)`，即**字段 `w` 存的是绕 Z 的角、
//! 字段 `r` 存的是绕 X 的角**。数学自洽（`to_mat4`/`from_mat4` 互相逆、单测全绿），
//! 但**字母与 FANUC 相反** ⇒ 同一组关节角，`rgx kin fk` 打印的 W/R 与控制器
//! `SHOW CURPOS` 恰好互换（位置全对、P 全对，只有 W/R 对调）。实测（`CR-14iA/L`，
//! 工位 `RGXCRX01HandlingPRO1`，`docs/k4-cr14-result.md` 那轮的 4 组关节角）：
//!
//! | 关节角 | 控制器 W/P/R | 本模块（修前） |
//! |---|---|---|
//! | `0,20,20,30,0,30` | 67.204 / −28.024 / 101.170 | 101.170 / −28.024 / 67.204 |
//!
//! 判据（不是猜的）：把 FK 的旋转阵 `M` 取出来，只有按
//! `M = Rz(R_c)·Ry(P_c)·Rx(W_c)`（`R_c/W_c` 是控制器读数）**逐元素**对得上；
//! 按旧的 `Rz(W_c)·Ry(P_c)·Rx(R_c)` 对不上。另有本仓自己量的控制器侧证据：
//! 写 `$MNUFRAME` 的 `W:90` 等价于 `Rx(−90)`、`R:90` 等价于 `Rz(−90)`
//! （`docs/handoff-2026-12-01.md` §2，三组实测）⇒ FANUC 的 `W` 就是绕 X 的角。
//!
//! ⇒ 字段含义改为与 FANUC 同名字母一致（`w` = 绕 X、`r` = 绕 Z），所有「按 FANUC
//! `XYZWPR` 顺序」交换的边界（`kin fk` 打印/JSON、`.ls` 的 `/POS` 读写、`--pose`、
//! 帧表 JSON）因此**不需要再各自记一次互换**——那正是本仓三次踩同一坑的来源
//! （`docs/handoff-2026-12-01.md` §3）。
//!
//! 金标准（`rgx-golden/v0.1`）只存关节角，TCP 位姿一律由本模块口径换算，避免
//! 「谁的四元数」一类口径分歧；与 RG 侧 `XYZWPR` 显示/`$SCR_GRP` 读数同口径。

use std::ops::Mul;

/// 4×4 齐次变换阵（右手系，列向量约定：`p' = M · p`）。
pub type Mat4 = [[f64; 4]; 4];

/// 位姿（FANUC XYZWPR）：位置 mm，姿态 deg。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
    pub p: f64,
    pub r: f64,
}

impl Pose {
    /// 原点位姿。
    pub const ZERO: Pose = Pose {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
        p: 0.0,
        r: 0.0,
    };

    /// 直接构造（位置 mm / 姿态 deg）。
    pub fn new(x: f64, y: f64, z: f64, w: f64, p: f64, r: f64) -> Self {
        Pose { x, y, z, w, p, r }
    }

    /// 位姿 → 齐次阵：`R = Rz(R)·Ry(P)·Rx(W)`（`w` 绕 X、`p` 绕 Y、`r` 绕 Z）。
    pub fn to_mat4(self) -> Mat4 {
        let rot = mat4_mul(
            mat4_mul(rot_z(self.r.to_radians()), rot_y(self.p.to_radians())),
            rot_x(self.w.to_radians()),
        );
        let mut m = rot;
        m[0][3] = self.x;
        m[1][3] = self.y;
        m[2][3] = self.z;
        m
    }

    /// 齐次阵 → 位姿。
    ///
    /// 姿态口径（`R = Rz(R)·Ry(P)·Rx(W)`，`W` 绕 X、`P` 绕 Y、`R` 绕 Z）：
    /// `P ∈ [-90, 90]`；**万向锁（P = ±90°）时约定 `R = 0`、偏航全部记到 `W`**。
    /// 这条约定与控制器一致（实测零位：控制器 `W=180 P=−90 R=0`，本模块同样给
    /// `W=180 P=−90 R=0`）——即在万向锁处报告「Z 角为 0、X 角吃掉合并量」。
    ///
    /// 矩阵（`α = W` 绕 X、`β = P` 绕 Y、`γ = R` 绕 Z）：
    ///
    /// ```text
    /// m[2][0] = -sin β                  ⇒ P = asin(-m[2][0])
    /// m[1][0] = sin γ cos β, m[0][0] = cos γ cos β ⇒ R = atan2(m[1][0], m[0][0])
    /// m[2][1] = cos β sin α, m[2][2] = cos β cos α ⇒ W = atan2(m[2][1], m[2][2])
    /// ```
    ///
    /// 万向锁（`cos β = 0`）时 `α` 与 `γ` 只剩一个自由度：
    ///
    /// | 分支 | 可观测量 | 约定 `R = 0` 时的 `W` |
    /// |---|---|---|
    /// | `P = +90°` | `α − γ = atan2(m[0][1], m[1][1])` | `W = α − γ` |
    /// | `P = −90°` | `α + γ = atan2(−m[0][1], m[1][1])` | `W = α + γ` |
    ///
    /// **11-28 修的真 bug**（当年字段名还是老的、`w` 是 Z 角）：万向锁两个分支的符号
    /// 曾写成一样，导致 **P = −90° 的姿态一律把 Z 角翻 180°**（M-900iB/330L 零位就是
    /// P = −90 ⇒ J1 转 30° 时我们报 W=150、真机是 W=−150）。符号分开这一步照旧，
    /// 只是「合并量记到哪个字母」随 2026-12-12 的字母订正一起换成了 `W`（绕 X）。
    pub fn from_mat4(m: &Mat4) -> Pose {
        let sin_p = (-m[2][0]).clamp(-1.0, 1.0);
        let p = sin_p.asin();
        let cos_p = (1.0 - sin_p * sin_p).max(0.0).sqrt();
        let (w, r) = if cos_p < 1e-9 {
            // 万向锁（P = ±90°）：W 与 R 只剩一个自由度，口径约定 R = 0（Z 角）、
            // 合并量全部记到 W（绕 X）。
            let combined = if sin_p > 0.0 {
                // P = +90°：m[0][1] = sin(W − R)，m[1][1] = cos(W − R) ⇒ (W − R)
                m[0][1].atan2(m[1][1])
            } else {
                // P = -90°：m[0][1] = -sin(W + R)，m[1][1] = cos(W + R) ⇒ (W + R)
                (-m[0][1]).atan2(m[1][1])
            };
            (combined, 0.0)
        } else {
            (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
        };
        // `snap_zero` 只做一件事：把浮点残差（如 `-6.2e-15`，真值 0）收成 `0.0`，
        // 免得 `rgx kin fk` 打出 `W=-0.000` 而控制器 `SHOW CURPOS` 打的是 `0.000`
        // —— 对拍/人眼比对时会多一层噪声。阈值 1e-12（角度 deg / 位置 mm）远低于
        // 任何物理意义，不影响数值结论。
        Pose::new(
            snap_zero(m[0][3]),
            snap_zero(m[1][3]),
            snap_zero(m[2][3]),
            snap_zero(crate::normalize_deg(w.to_degrees())),
            snap_zero(p.to_degrees()),
            snap_zero(crate::normalize_deg(r.to_degrees())),
        )
    }
}

/// 浮点残差收成 0（`|v| < 1e-12`）；其余原样返回。
fn snap_zero(v: f64) -> f64 {
    if v.abs() < 1e-12 { 0.0 } else { v }
}

/// 单位阵。
pub const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// 齐次阵相乘（`a · b`）。
pub fn mat4_mul(a: Mat4, b: Mat4) -> Mat4 {
    let mut out = [[0.0f64; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

impl Mul for Pose {
    type Output = Mat4;

    /// `a * b` = 「先 a 后 b」的复合齐次阵，与 [`mat4_mul`] 同口径。
    fn mul(self, rhs: Pose) -> Mat4 {
        mat4_mul(self.to_mat4(), rhs.to_mat4())
    }
}

/// 绕 X 轴旋转（弧度）。
pub fn rot_x(rad: f64) -> Mat4 {
    let (s, c) = rad.sin_cos();
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, c, -s, 0.0],
        [0.0, s, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// 绕 Y 轴旋转（弧度）。
pub fn rot_y(rad: f64) -> Mat4 {
    let (s, c) = rad.sin_cos();
    [
        [c, 0.0, s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// 绕 Z 轴旋转（弧度）。
pub fn rot_z(rad: f64) -> Mat4 {
    let (s, c) = rad.sin_cos();
    [
        [c, -s, 0.0, 0.0],
        [s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// 位姿插值：位置线性、姿态沿测地线（相对旋转的轴角按比例缩放）。
///
/// `s` 不夹紧到 `[0, 1]`（外插由调用方负责）；两端 `s = 0 / 1` 必须精确等于 `a / b`。
pub fn slerp_pose(a: &Pose, b: &Pose, s: f64) -> Pose {
    let ra = a.to_mat4();
    let rb = b.to_mat4();
    let rel = mat4_mul(inverse_rigid(&ra), rb); // 身体系相对旋转
    if s == 0.0 {
        return *a;
    }
    if s == 1.0 {
        return *b;
    }
    let rot = rotate_about_axis(&rel, s); // 相对旋转缩放到 s
    let m = mat4_mul(ra, rot);
    let mut interp = Pose::from_mat4(&m);
    interp.x = a.x + (b.x - a.x) * s;
    interp.y = a.y + (b.y - a.y) * s;
    interp.z = a.z + (b.z - a.z) * s;
    interp
}

/// 两个位姿之间的**姿态**夹角（度），位置不参与。
///
/// 口径：`R = Raᵀ·Rb` 的轴角（`atan2(‖skew(R)/2‖, (tr(R)-1)/2)`，与
/// `acos((tr(R)-1)/2)` 数学等价），与金标准差分的姿态测地角一致；
/// 具体实现见 [`rotation_angle_deg_mat`]（用 `atan2` 避免近 0° 的 `acos` 精度放大）。
pub fn rotation_angle_deg(a: &Pose, b: &Pose) -> f64 {
    rotation_angle_deg_mat(&a.to_mat4(), &b.to_mat4())
}

/// 两个**齐次阵**之间的旋转夹角（度）。
///
/// ⚠ **为什么要有这个**（2026-11-30 实测）：`Pose::from_mat4` 在**万向锁**
/// （P = ±90°）时强制 `R = 0`、把偏航全记到 `W` ⇒ `Mat4 → Pose → Mat4` 的
/// **往返会失真** ⇒ 用它做姿态比较会得到假的大残差（本机 330L 实测：
/// 位置残差 1e-4mm 的行，姿态残差却报 29°~91°）。
/// ⇒ 姿态比较必须走**原始阵**（`KinematicModel::tcp_mat`）。
pub fn rotation_angle_deg_mat(a: &Mat4, b: &Mat4) -> f64 {
    // R = Aᵀ·B：R[i][j] = Σ_k a[k][i]·b[k][j]。
    // tr(R) = Σ_i Σ_k a[k][i]·b[k][i]（⚠ 别写成 a[i][j]·b[j][i] ⇒ 那是 tr(A·Bᵀ) ⇒
    // 同一阵也会算出 180°）。
    let tr = (0..3)
        .map(|i| (0..3).map(|k| a[k][i] * b[k][i]).sum::<f64>())
        .sum::<f64>();
    let cos_ang = ((tr - 1.0) / 2.0).clamp(-1.0, 1.0);
    // ⚠ 不能用 `acos(cos_ang)`：cos 在 1 附近的 1 ulp 舍入（~1e-16）会被 acos 放大成
    // sqrt(eps)≈1.5e-8 rad ≈ 8.5e-7° ⇒ 两个**实际零差**（或 1e-16 级差）的旋转会被报成
    // ~1e-6°（2026-12-27 `slerp_pose` 90° 中点回归的假红根因）。
    // 用 R 的反对称部：`skew(R)/2 = sinθ·axis` ⇒ `‖skew(R)/2‖ = |sinθ|`（θ∈[0,π]）；
    // `atan2(sinθ, cosθ)` 与 acos 数学等价，但在 0°/180° 两端都不放大舍入误差。
    let r = |i: usize, j: usize| -> f64 { (0..3).map(|k| a[k][i] * b[k][j]).sum() };
    let skew = [r(2, 1) - r(1, 2), r(0, 2) - r(2, 0), r(1, 0) - r(0, 1)];
    let sin_ang = 0.5 * (skew[0] * skew[0] + skew[1] * skew[1] + skew[2] * skew[2]).sqrt();
    sin_ang.atan2(cos_ang).to_degrees()
}

/// 姿态的**规范表示**：`P ∈ [-90°, 90°]`；万向锁（`P = ±90°`）时 `R = 0`、偏航全记到 `W`。
///
/// 为什么要有它（2026-12-01，pair 姿 180° 翻转那条待裁决项）：
/// **同一条旋转有无穷多组 `WPR`** —— 标准等价分支是 `(W+180, 180−P, R+180)`/// （本机数值验证：任何姿态下两者矩阵差 **0.000°**）。数据里落在哪个分支，取决于
/// 采集/导出/读回路径（`.va` 块的 `W:`/`R:` 本来就与轴序相反），**不是几何误差**。
pub fn canonical_wpr(p: &Pose) -> Pose {
    Pose::from_mat4(&p.to_mat4())
}

/// `WPR` **分量**上的差（度）：各分量取最小等价距离后取最大。
///
/// 用途：说明「同一姿态、不同分支」。角度分量按 360° 周期折算（`P` 落在 `[-90,90]`，
/// 用同一折算不会出错；跨分支的两组数在这里会给出几十~180 的大值）。
pub fn wpr_component_gap_deg(a: &Pose, b: &Pose) -> f64 {
    fn wrapped(d: f64) -> f64 {
        let m = d.rem_euclid(360.0);
        m.min(360.0 - m)
    }
    wrapped(a.w - b.w)
        .max(wrapped(a.p - b.p))
        .max(wrapped(a.r - b.r))
}

/// 这一对是不是「**同一姿态、只是表示分支不同**」。
///
/// ⚠ 判据必须**双条件**（这是 2026-12-01 那轮的结论，别改成"取残差较小者"）：
///
/// 1. **矩阵等价**（`rotation_angle_deg ≤ mat_tol_deg`）—— 否则就是真误差，
///    再大的分量差异也不能被"分支"这个说法吃掉；
/// 2. **分量差异大**（`wpr_component_gap_deg > comp_tol_deg`）—— 否则谈不上分支。
///
/// 反过来用（先看分量差、再"选小的那个"）会**把真误差也归一化掉**：等价分支的旋转
/// 矩阵完全相同，所以"取小"永远选不出正确的那个 —— 能区分的只有"分量representation"。
pub fn is_wpr_branch_alias(a: &Pose, b: &Pose, mat_tol_deg: f64, comp_tol_deg: f64) -> bool {
    rotation_angle_deg(a, b) <= mat_tol_deg && wpr_component_gap_deg(a, b) > comp_tol_deg
}

/// 「同一姿态、不同 WPR 表示」的**机制**（T-08）。
///
/// ## 为什么必须分两类（2026-12-01 T-08 实测）
///
/// `is_wpr_branch_alias` 的双条件（矩阵一致 + 分量差大）会把**两种完全不同的现象**
/// 混在一起，而它们的处置相反：
///
/// | 机制 | 成因 | 处置 |
/// |---|---|---|
/// | [`AliasKind::GimbalLock`] | `P = ±90°`（万向锁）⇒ **W 与 R 只通过和（或差）被定下**，两者之间的分配**任意**（连续自由度） | **不是误差**，也**不是“数据翻了分支”**；别去查采集/导出 |
/// | [`AliasKind::WprBranch`] | 离散等价表示 `(W+180, 180−P, R+180)`（同一矩阵、另一支） | 查采集/导出的分支选择 |
///
/// **数学**（仓库口径 `R = Rz(R)·Ry(P)·Rx(W)`，`W` 绕 X、`R` 绕 Z）：
/// `P = −90°` 时 `Ry(−90)·Rx(W) = Rz(W)·Ry(−90)` ⇒ 总旋转 `= Rz(R+W)·Ry(−90)`
/// ⇒ **只有 `R+W` 可观测**；`P = +90°` 时同理只有 `R−W` 可观测。
///
/// **实测（330L，1226 独立到位点，def 链）**：65 行「矩阵一致但分量差大」的行
/// **全部**落在 `|P| = 90.00°`，且 **65/65** 满足 `W+R` 守恒 ⇒ **没有一行**是离散分支。
/// ⇒ 「`branch_flip_rows=70` 是数据导出分支」这个猜测**被推翻**；真因是**万向锁**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasKind {
    /// 万向锁（`P = ±90°`）：W/R 的分配任意 ⇒ 连续自由度。
    GimbalLock,
    /// 离散等价分支 `(W+180, 180−P, R+180)`。
    WprBranch,
    /// 矩阵一致、分量差大，但**两种机制都不成立** ⇒ 需要人看（不许默认当误差）。
    Unclassified,
}

impl AliasKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AliasKind::GimbalLock => "gimbal_lock",
            AliasKind::WprBranch => "wpr_branch",
            AliasKind::Unclassified => "wpr_unclassified",
        }
    }
}

/// 分类「同一姿态、不同 WPR 表示」的机制。
///
/// 判据顺序：**先万向锁，再离散分支**。
/// 万向锁优先是因为它判据更硬（`|P| = 90°` 是精确条件，不依赖任何容差），
/// 而离散分支需要拿两组数做容差比较。
pub fn classify_alias_kind(predicted: &Pose, measured: &Pose) -> AliasKind {
    // 万向锁：两侧里**规范**的那个 `|P|`（取较小者）落在 90° 附近。
    // ⚠ **不能只看某一侧**：离散等价分支会把 `P` 翻到 `180−P`（`|P| > 90`，
    //   例如 P=20 ⇒ 160）⇒ 只看 `measured.p` 会把**真离散分支**误判成万向锁。
    let canonical_p = predicted.p.abs().min(measured.p.abs());
    if canonical_p >= 89.9 {
        return AliasKind::GimbalLock;
    }
    // 离散等价分支：measured == (W+180, 180−P, R+180)
    let alt = (
        predicted.w + 180.0,
        180.0 - predicted.p,
        predicted.r + 180.0,
    );
    if wrapped_deg(measured.w - alt.0) < 1.0
        && wrapped_deg(measured.p - alt.1) < 1.0
        && wrapped_deg(measured.r - alt.2) < 1.0
    {
        return AliasKind::WprBranch;
    }
    AliasKind::Unclassified
}

/// 角度差折算到 `[−180, 180]`。
fn wrapped_deg(d: f64) -> f64 {
    let m = d.rem_euclid(360.0);
    if m > 180.0 { m - 360.0 } else { m }
}

/// 归一化三维向量（就地）；零向量时保持原样（后续有 `nrm>0` 判据即不动）。
fn normalize3(a: &mut [f64; 3]) {
    let nrm = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    if nrm > 0.0 {
        a[0] /= nrm;
        a[1] /= nrm;
        a[2] /= nrm;
    }
}

/// 把旋转阵的转角缩放到 `s` 倍（轴不变）。
fn rotate_about_axis(m: &Mat4, s: f64) -> Mat4 {
    let tr = (m[0][0] + m[1][1] + m[2][2]).clamp(-1.0, 3.0);
    let cos_ang = ((tr - 1.0) / 2.0).clamp(-1.0, 1.0);
    let skew = [m[2][1] - m[1][2], m[0][2] - m[2][0], m[1][0] - m[0][1]];
    // 与 `rotation_angle_deg_mat` 同口径用 `atan2(‖skew/2‖, cosθ)` 取角：
    // 不用 `acos((tr-1)/2)`，避免 trace 舍入在 0°/180° 两端被放大成 ~1e-8 rad 噪声。
    let sin_ang = 0.5 * (skew[0] * skew[0] + skew[1] * skew[1] + skew[2] * skew[2]).sqrt();
    let mut ang = sin_ang.atan2(cos_ang);
    if ang < 1e-12 {
        return IDENTITY;
    }
    let ax: [f64; 3];
    // 退化判据不能只看 `sinθ<1e-12`：精确/近似 180° 时 `skew` 只有 ~1e-16 的舍入噪声，
    // 会误入 else 分支用 `skew/(2·sinθ)` 得到**噪声轴**，中点差 0.44°。
    // 故用更宽的阈值 `sinθ<1e-6`，并用 `ang>π/2` 排除「近 0°」（那边 `skew/(2·sinθ)` 数值良态、不受影响）。
    if sin_ang < 1e-6 && ang > std::f64::consts::FRAC_PI_2 {
        // ≈180° 退化：`sinθ≈0`，skew 部几乎全 0，无法再靠 `skew/(2·sinθ)` 取轴
        // （旧实现直接 `return IDENTITY`「按不转处理」，但**无调用方保证** ⇒
        // `slerp_pose` 对 0<s<1 恒等于 from、只在 s==1 跳到 to，翻腕/翻法兰的
        // L/C 轨迹中间采样静默失真）。改用**对称部** S=(m+mᵀ)/2：θ=π 时
        // S = 2aaᵀ − I ⇒ `|aᵢ| = sqrt(((Sᵢᵢ+1)/2).max(0))`；
        // 轴分量大小取对称部对角 `|aᵢ| = sqrt(((Sᵢᵢ+1)/2).max(0))`，**相对符号**取
        // 对角最大分量 p 所在的非对角项：S = 2aaᵀ − I ⇒ `aⱼ = S_pj/(2aₚ)`（θ=π 时
        // `skew` 只剩 ~1e-16 舍入噪声，逐分量取 skew 符号在 [1,1,0] 这类等价对角轴上
        // 会翻号，实测 s=0.25 差 90°）。
        let sym = |i: usize, j: usize| 0.5 * (m[i][j] + m[j][i]);
        let mut p = 0;
        let mut best = sym(0, 0) + 1.0;
        for i in 1..3 {
            let v = sym(i, i) + 1.0;
            if v > best {
                best = v;
                p = i;
            }
        }
        let mut a = [0.0f64; 3];
        a[p] = (best * 0.5).max(0.0).sqrt();
        if a[p] > 0.0 {
            for j in 0..3 {
                if j != p {
                    a[j] = sym(p, j) / (2.0 * a[p]);
                }
            }
        }
        normalize3(&mut a);
        // 全局符号：θ=π 时矩阵对 ±a 完全相同，按「首个非零分量取正」定规范。
        // 若 sinθ 尚可辨（近 180° 而非恰 180°）则改用 `skew = 2·sinθ·a` 的符号定向。
        let first = (0..3).find(|&i| a[i].abs() > 1e-12).unwrap_or(0);
        if a[first] < 0.0 {
            for v in &mut a {
                *v = -*v;
            }
        }
        let skew_dot = skew[0] * a[0] + skew[1] * a[1] + skew[2] * a[2];
        if 2.0 * sin_ang > 1e-12 && skew_dot < 0.0 {
            for v in &mut a {
                *v = -*v;
            }
        }
        ang = std::f64::consts::PI; // 精确 π：th = π·s，翻转一半对称
        ax = a;
    } else {
        // 非退化：轴 = skew/(2·sinθ)。sinθ 很小时该式数值放大，**必须归一化**，
        // 否则未归一化的轴喂给 Rodrigues 会得到非正交阵 ⇒ `Pose::from_mat4` 出垃圾 WPR。
        let mut a = [
            skew[0] / (2.0 * sin_ang),
            skew[1] / (2.0 * sin_ang),
            skew[2] / (2.0 * sin_ang),
        ];
        normalize3(&mut a);
        ax = a;
    }
    let th = ang * s;
    let (st, ct) = th.sin_cos();
    let (x, y, z) = (ax[0], ax[1], ax[2]);
    // Rodrigues
    [
        [
            ct + x * x * (1.0 - ct),
            x * y * (1.0 - ct) - z * st,
            x * z * (1.0 - ct) + y * st,
            0.0,
        ],
        [
            y * x * (1.0 - ct) + z * st,
            ct + y * y * (1.0 - ct),
            y * z * (1.0 - ct) - x * st,
            0.0,
        ],
        [
            z * x * (1.0 - ct) - y * st,
            z * y * (1.0 - ct) + x * st,
            ct + z * z * (1.0 - ct),
            0.0,
        ],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// 刚体齐次阵求逆（`R^T` 转置复用；不用于缩放/错切阵）。
pub fn inverse_rigid(m: &Mat4) -> Mat4 {
    let mut out = IDENTITY;
    for (i, row) in out.iter_mut().enumerate().take(3) {
        for (j, cell) in row.iter_mut().enumerate().take(3) {
            *cell = m[j][i];
        }
        let translated: f64 = (0..3).map(|k| row[k] * m[k][3]).sum();
        row[3] = -translated;
    }
    out
}

/// 取齐次阵的平移分量。
pub fn translation(m: &Mat4) -> [f64; 3] {
    [m[0][3], m[1][3], m[2][3]]
}

/// 两个位姿的复合（`a ∘ b`：先作用 `b`，再作用 `a`），FANUC XYZWPR 口径。
///
/// 工具偏置用它：`实测 TCP = FK 法兰 ∘ 工具变换`。
pub fn compose(a: &Pose, b: &Pose) -> Pose {
    Pose::from_mat4(&mat4_mul(a.to_mat4(), b.to_mat4()))
}

/// 位姿的逆（刚体逆变换）。
pub fn inverse(a: &Pose) -> Pose {
    Pose::from_mat4(&inverse_rigid(&a.to_mat4()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn the_equivalent_wpr_branch_is_the_same_rotation() {
        // 标准等价分支：`(W+180, 180−P, R+180)`。任何姿态下矩阵差必须是 0
        // （2026-12-01 数值验证：P=0/-45/-90 三档全 0.000°）。
        for (w, p, r) in [(10.0, 0.0, 20.0), (0.0, -45.0, 180.0), (30.0, -90.0, 180.0)] {
            let a = Pose::new(0.0, 0.0, 0.0, w, p, r);
            let b = Pose::new(0.0, 0.0, 0.0, w + 180.0, 180.0 - p, r + 180.0);
            assert!(
                close(rotation_angle_deg(&a, &b), 0.0, 1e-9),
                "({w},{p},{r})"
            );
        }
    }

    #[test]
    fn branch_alias_needs_both_conditions() {
        let a = Pose::new(0.0, 0.0, 0.0, 10.0, 30.0, 20.0);
        let same_other_branch = Pose::new(0.0, 0.0, 0.0, 190.0, 150.0, 200.0);
        // 同一姿态、分量不同 ⇒ 是分支
        assert!(is_wpr_branch_alias(&a, &same_other_branch, 0.01, 1.0));
        // 分量差大、矩阵也真的差（真误差）⇒ **不许**算成分支
        let really_off = Pose::new(0.0, 0.0, 0.0, 10.0, 30.0, 110.0);
        let d = rotation_angle_deg(&a, &really_off);
        assert!(d > 1.0, "构造应当是真误差，实测 {d}");
        assert!(!is_wpr_branch_alias(&a, &really_off, 0.01, 1.0));
        // 矩阵一致且分量也一致（同分支）⇒ 不是分支别名
        assert!(!is_wpr_branch_alias(&a, &a, 0.01, 1.0));
    }

    #[test]
    fn canonical_wpr_absorbs_the_branch_and_keeps_pitch_in_range() {
        let wild = Pose::new(1.0, 2.0, 3.0, 190.0, 150.0, 200.0);
        let c = canonical_wpr(&wild);
        assert!(
            close(c.x, 1.0, 1e-12) && close(c.z, 3.0, 1e-12),
            "位置不许被动"
        );
        assert!(c.p.abs() <= 90.0 + 1e-9, "P 必须落在 [-90,90]，got {}", c.p);
        assert!(
            close(rotation_angle_deg(&wild, &c), 0.0, 1e-9),
            "规范表示必须同姿态"
        );
        // 幂等
        let c2 = canonical_wpr(&c);
        assert!(close(rotation_angle_deg(&c, &c2), 0.0, 1e-12));
    }

    #[test]
    fn compose_and_inverse_round_trip() {
        // 工具偏置的底座：a ∘ b 与 (a ∘ b)⁻¹ = b⁻¹ ∘ a⁻¹ 必须互为逆。
        let flange = Pose::new(100.0, -20.0, 500.0, 30.0, -90.0, 0.0);
        let tool = Pose::new(-1735.0, 0.0, -1970.0, 0.0, 0.0, 0.0);
        let tcp = compose(&flange, &tool);
        // 复合后再逆回来 ⇒ 原位姿
        let back = compose(&tcp, &inverse(&tool));
        assert!(close(back.x, flange.x, 1e-9), "{back:?}");
        assert!(close(back.y, flange.y, 1e-9), "{back:?}");
        assert!(close(back.z, flange.z, 1e-9), "{back:?}");
        // 逆变换的矩阵必须与原矩阵互逆（位姿层面：再复合回去位姿不变）
        let inv = inverse(&flange);
        let round = compose(&flange, &inv);
        assert!(close(round.x, 0.0, 1e-9), "{round:?}");
        assert!(close(round.w, 0.0, 1e-9), "{round:?}");
        assert!(close(round.p, 0.0, 1e-9), "{round:?}");
        assert!(close(round.r, 0.0, 1e-9), "{round:?}");
    }

    #[test]
    fn wpr_composes_as_z_then_y_then_x() {
        // R = Rz(R)·Ry(P)·Rx(W)：单独一个 R（绕 Z）旋转不能带动 X 轴的 W 分量。
        let only_r = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 90.0).to_mat4();
        assert!(close(only_r[0][0], 0.0, 1e-12));
        assert!(close(only_r[1][0], 1.0, 1e-12));

        let only_w = Pose::new(0.0, 0.0, 0.0, 90.0, 0.0, 0.0).to_mat4();
        assert!(close(only_w[0][0], 1.0, 1e-12));
        assert!(close(only_w[1][0], 0.0, 1e-12));
    }

    /// **字母与轴绑定**（2026-12-12 控制器对拍后钉死）：`W` 绕 X、`P` 绕 Y、`R` 绕 Z。
    ///
    /// 这一条是旧的「标签互换」缺陷的钉子：单轴旋转只有绑对了轴，被转动的那根轴
    /// 方向上的单位向量才会落回 `Ry`/`Rx` 的标准位置；若把 `w` 与 `r` 换回去，
    /// 下面的第一组断言立刻红。
    #[test]
    fn the_letters_bind_to_the_fanuc_axes() {
        // W = 90° 绕 X：Y→Z（第一列 (1,0,0) 不动，第二列 (0,0,1)）
        let only_w = Pose::new(0.0, 0.0, 0.0, 90.0, 0.0, 0.0).to_mat4();
        assert!(close(only_w[0][0], 1.0, 1e-12));
        assert!(close(only_w[0][1], 0.0, 1e-12));
        assert!(close(only_w[1][1], 0.0, 1e-12));
        assert!(close(only_w[2][1], 1.0, 1e-12));
        assert!(close(only_w[2][2], 0.0, 1e-12));
        // P = 90° 绕 Y：Z→X（第二行不动）
        let only_p = Pose::new(0.0, 0.0, 0.0, 0.0, 90.0, 0.0).to_mat4();
        assert!(close(only_p[1][1], 1.0, 1e-12));
        assert!(close(only_p[2][0], -1.0, 1e-12));
        assert!(close(only_p[0][2], 1.0, 1e-12));
        // R = 90° 绕 Z：X→Y（第三行/列不动）
        let only_r = Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, 90.0).to_mat4();
        assert!(close(only_r[2][2], 1.0, 1e-12));
        assert!(close(only_r[0][0], 0.0, 1e-12));
        assert!(close(only_r[1][0], 1.0, 1e-12));
    }

    /// **反组矩阵 == `to_mat4`**（纯数学版，不需要机器人库）：
    /// `Rz(R)·Ry(P)·Rx(W)` 逐元素等于 `Pose::to_mat4()`。
    ///
    /// 数值取自 2026-12-12 真机（`CR-14iA/L`，工位 `RGXCRX01HandlingPRO1`）控制器
    /// `SHOW CURPOS` 的四组读数 —— 也就是修复前被我们**打印成 W/R 互换**的那四组。
    /// 这条同时钉住「字母 ↔ 轴」与「反组一致」两件事；与
    /// `tests/robot_library.rs::cr14ia_wpr_matches_the_controller_show_curpos`
    /// （带 FK 的整链版）互补。
    #[test]
    fn the_wpr_letters_rebuild_the_same_rotation() {
        // (控制器 W, P, R)
        let cases = [
            (67.204, -28.024, 101.170),
            (0.0, -65.0, -165.0),
            (77.791, -64.697, 169.012),
            (0.0, -45.0, 180.0),
        ];
        for (w, p, r) in cases {
            let pose = Pose::new(0.0, 0.0, 0.0, w, p, r);
            let rebuilt = mat4_mul(
                mat4_mul(rot_z(r.to_radians()), rot_y(p.to_radians())),
                rot_x(w.to_radians()),
            );
            let got = pose.to_mat4();
            for i in 0..3 {
                for j in 0..3 {
                    assert!(
                        close(got[i][j], rebuilt[i][j], 1e-12),
                        "({w},{p},{r}) 反组矩阵 [{i}][{j}]: {:+.15} vs {:+.15}",
                        got[i][j],
                        rebuilt[i][j]
                    );
                }
            }
            // 分解回同一组字母（无万向锁时逐位相同）
            let back = Pose::from_mat4(&rebuilt);
            assert!(close(back.w, w, 1e-9), "({w},{p},{r}) -> {back:?}");
            assert!(close(back.p, p, 1e-9), "({w},{p},{r}) -> {back:?}");
            assert!(close(back.r, r, 1e-9), "({w},{p},{r}) -> {back:?}");
        }
        // 反向判据：把 W/R 换回去（旧缺陷的写法）必须**对不上**，否则本测试没在测这件事
        let (w, p, r) = cases[0];
        let swapped = mat4_mul(
            mat4_mul(rot_z(w.to_radians()), rot_y(p.to_radians())),
            rot_x(r.to_radians()),
        );
        let a = Pose::new(0.0, 0.0, 0.0, w, p, r).to_mat4();
        let max_delta = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| (a[i][j] - swapped[i][j]).abs())
            .fold(0.0f64, f64::max);
        assert!(
            max_delta > 0.1,
            "旧写法（Rz(W)·Ry(P)·Rx(R)）若也能复现同一阵，本测试就失去意义：{max_delta}"
        );
    }

    #[test]
    fn pose_roundtrips_through_mat4() {
        let cases = [
            Pose::ZERO,
            Pose::new(100.0, -250.0, 1250.0, 0.0, 0.0, 0.0),
            Pose::new(890.0, 0.0, 1250.0, 180.0, -90.0, 0.0),
            Pose::new(12.5, 34.5, -6.25, 175.0, 45.0, -120.0),
            Pose::new(0.0, 0.0, 0.0, -179.5, -89.5, 179.5),
        ];
        for case in cases {
            let back = Pose::from_mat4(&case.to_mat4());
            assert!(close(back.x, case.x, 1e-9), "{case:?} -> {back:?}");
            assert!(close(back.y, case.y, 1e-9), "{case:?} -> {back:?}");
            assert!(close(back.z, case.z, 1e-9), "{case:?} -> {back:?}");
            assert!(close(back.w, case.w, 1e-9), "{case:?} -> {back:?}");
            assert!(close(back.p, case.p, 1e-9), "{case:?} -> {back:?}");
            assert!(close(back.r, case.r, 1e-9), "{case:?} -> {back:?}");
        }
    }

    #[test]
    fn gimbal_lock_keeps_orientation_and_zeroes_r() {
        // P = 90° 时 W/R 只剩 W-R；口径约定 R = 0，位姿阵必须仍然复现。
        let locked = Pose::new(0.0, 0.0, 0.0, 30.0, 90.0, -40.0);
        let back = Pose::from_mat4(&locked.to_mat4());
        assert!(close(back.p, 90.0, 1e-9), "{back:?}");
        assert!(close(back.r, 0.0, 1e-9), "{back:?}");
        let a = locked.to_mat4();
        let b = back.to_mat4();
        for i in 0..3 {
            for j in 0..3 {
                assert!(close(a[i][j], b[i][j], 1e-9), "index {i},{j}");
            }
        }
    }

    #[test]
    fn gimbal_lock_at_p_minus_ninety_keeps_the_w_sign() {
        // P = -90°：m[0][1] = -sin(R+W)、m[1][1] = cos(R+W) ⇒ W = R+W（不取负）。
        // 这个分支曾与 P=+90° 共用同一个符号，导致所有 P=-90 姿态的 W 翻 180°
        // （11-28 用 M-900iB/330L 的真机采样抓到）。
        let locked = Pose::new(0.0, 0.0, 0.0, 30.0, -90.0, 0.0);
        let back = Pose::from_mat4(&locked.to_mat4());
        assert!(close(back.p, -90.0, 1e-9), "{back:?}");
        assert!(close(back.r, 0.0, 1e-9), "{back:?}");
        assert!(
            close(back.w, 30.0, 1e-9),
            "P=-90 时 W 必须是 {locked:?} 的 W，不是取负：{back:?}"
        );
        let a = locked.to_mat4();
        let b = back.to_mat4();
        for i in 0..3 {
            for j in 0..3 {
                assert!(close(a[i][j], b[i][j], 1e-9), "index {i},{j}");
            }
        }
    }

    #[test]
    fn gimbal_lock_at_p_minus_ninety_absorbs_r_into_w() {
        // R ≠ 0 时，P = −90° 的口径是 R = 0、W = R + W（原值 150 + 60 = 210 ≡ −150）。
        let locked = Pose::new(0.0, 0.0, 0.0, 150.0, -90.0, 60.0);
        let back = Pose::from_mat4(&locked.to_mat4());
        assert!(close(back.p, -90.0, 1e-9), "{back:?}");
        assert!(close(back.r, 0.0, 1e-9), "{back:?}");
        assert!(close(back.w, -150.0, 1e-9), "{back:?}");
        let a = locked.to_mat4();
        let b = back.to_mat4();
        for i in 0..3 {
            for j in 0..3 {
                assert!(close(a[i][j], b[i][j], 1e-9), "index {i},{j}");
            }
        }
    }

    #[test]
    fn translation_only_pose_keeps_identity_rotation() {
        let m = Pose::new(1.0, 2.0, 3.0, 0.0, 0.0, 0.0).to_mat4();
        assert_eq!(translation(&m), [1.0, 2.0, 3.0]);
        assert_eq!(&m[0][..3], &IDENTITY[0][..3]);
    }

    #[test]
    fn inverse_rigid_roundtrips() {
        let m = Pose::new(120.5, -80.25, 1250.0, 35.0, -60.0, 95.0).to_mat4();
        let roundtrip = mat4_mul(m, inverse_rigid(&m));
        for (i, row) in roundtrip.iter().enumerate() {
            for (j, value) in row.iter().enumerate() {
                let expect = if i == j { 1.0 } else { 0.0 };
                assert!(close(*value, expect, 1e-9), "index {i},{j}");
            }
        }
    }

    #[test]
    fn mat4_mul_orders_left_to_right() {
        // 先绕 Z 转 90°（X→Y），再平移 X+10 ⇒ 平移发生在旋后的坐标系里。
        let rot = rot_z(std::f64::consts::FRAC_PI_2);
        let trans = Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0).to_mat4();
        let combined = mat4_mul(rot, trans);
        let t = translation(&combined);
        assert!(close(t[0], 0.0, 1e-12));
        assert!(close(t[1], 10.0, 1e-12));
        assert!(close(t[2], 0.0, 1e-12));
    }

    // ── T-08（2026-12-01）：「矩阵一致但分量差大」的机制分类 ──────────────────

    #[test]
    fn gimbal_lock_rows_are_classified_as_gimbal_lock_not_wpr_branch() {
        // T-08 实测（330L 1226 独立到位点，def 链）：65 行「矩阵一致 + 分量差 >1°」
        // 的行**全部**落在 |P| = 90.00°，且 65/65 满足 W+R 守恒 ⇒ **没有一行**是离散分支。
        //
        // 本测试用其中一行的真实数值：
        //   实测 (W=0, P=−90, R=165.07)   模型 (W=165.07, P=−90, R=0)
        // ⇒ 同一个 combined（165.07），只是 W/R 的**分配**不同。
        let measured = Pose::new(0.0, 0.0, 0.0, 0.0, -90.0, 165.07);
        let predicted = Pose::new(0.0, 0.0, 0.0, 165.07, -90.0, 0.0);
        // 前置：矩阵必须一致（否则就是真误差，不是表示差异）
        assert!(
            rotation_angle_deg(&predicted, &measured) < 1e-9,
            "万向锁两侧的矩阵必须完全一致，实测 {:.9}°",
            rotation_angle_deg(&predicted, &measured)
        );
        assert!(
            wpr_component_gap_deg(&predicted, &measured) > 1.0,
            "分量必须差得开（否则谈不上表示差异）"
        );
        assert_eq!(
            classify_alias_kind(&predicted, &measured),
            AliasKind::GimbalLock,
            "P=±90 的行必须归万向锁，不能归离散分支"
        );
    }

    #[test]
    fn a_real_discrete_branch_is_classified_as_wpr_branch() {
        // 反向判据：真正落在离散等价分支 `(W+180, 180−P, R+180)` 上的、
        // 且**不在**万向锁处的姿态 ⇒ 必须归 `wpr_branch`。
        let predicted = Pose::new(0.0, 0.0, 0.0, 30.0, 20.0, -40.0);
        let measured = Pose::new(0.0, 0.0, 0.0, 30.0 + 180.0, 180.0 - 20.0, -40.0 + 180.0);
        assert!(
            rotation_angle_deg(&predicted, &measured) < 1e-9,
            "等价分支的矩阵必须一致"
        );
        assert_eq!(
            classify_alias_kind(&predicted, &measured),
            AliasKind::WprBranch,
            "真正的离散分支必须归 wpr_branch"
        );
    }

    #[test]
    fn an_unexplained_component_gap_is_not_silently_called_a_branch() {
        // 「矩阵一致 + 分量差大」但两种机制都不成立 ⇒ 必须落到 `Unclassified`
        // （**不许**默认当误差，也不许默认当分支）。
        let predicted = Pose::new(0.0, 0.0, 0.0, 10.0, 0.0, 0.0);
        let measured = Pose::new(0.0, 0.0, 0.0, 40.0, 0.0, 0.0);
        assert_eq!(
            classify_alias_kind(&predicted, &measured),
            AliasKind::Unclassified
        );
    }

    /// 回归：`slerp_pose` 在相对转角 0°/90°/179.9°/180° 时，
    /// - `s=0.5` 中间姿态矩阵必须**正交**（`R·Rᵀ≈I`，误差 `<1e-9`）；
    /// - `s=0` / `s=1` 端点精确等于 `from` / `to`；
    /// - 180° 中点必须是「真正转了一半」（相对 `from`/`to` 各 90°、且等于绕同一轴的半转），
    ///   而**不是** `from` 本身（旧实现退化分支 `return IDENTITY` 会返回 from）。
    ///
    /// 180° 用混号轴 `(0.6, −0.8, 0)`：只有「对称部取轴 + skew 定符号」两步都对，
    /// 中点才会落在**正确的轴**上（符号错会绕另一条轴转 90°，与期望中点差角明显）。
    #[test]
    fn slerp_pose_handles_a_half_turn_relative_rotation() {
        // 轴角 → 旋转阵（Rodrigues，轴自适应归一化），用作构造出的**相对旋转**。
        fn axis_angle(axis: [f64; 3], deg: f64) -> Mat4 {
            let nrm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            let (x, y, z) = (axis[0] / nrm, axis[1] / nrm, axis[2] / nrm);
            let (st, ct) = deg.to_radians().sin_cos();
            [
                [
                    ct + x * x * (1.0 - ct),
                    x * y * (1.0 - ct) - z * st,
                    x * z * (1.0 - ct) + y * st,
                    0.0,
                ],
                [
                    y * x * (1.0 - ct) + z * st,
                    ct + y * y * (1.0 - ct),
                    y * z * (1.0 - ct) - x * st,
                    0.0,
                ],
                [
                    z * x * (1.0 - ct) - y * st,
                    z * y * (1.0 - ct) + x * st,
                    ct + z * z * (1.0 - ct),
                    0.0,
                ],
                [0.0, 0.0, 0.0, 1.0],
            ]
        }
        // max |R·Rᵀ − I|（3×3）。
        fn ortho_err(m: &Mat4) -> f64 {
            let mut e = 0.0f64;
            for i in 0..3 {
                for j in 0..3 {
                    let dot: f64 = (0..3).map(|k| m[k][i] * m[k][j]).sum();
                    let expect = if i == j { 1.0 } else { 0.0 };
                    e = e.max((dot - expect).abs());
                }
            }
            e
        }

        // P=25° 避开万向锁，使相对旋转的构造/回读都是良态的。
        let from = Pose::new(120.0, -250.0, 800.0, 15.0, 25.0, -40.0);
        let cases = [
            // 同向（0°）
            ([1.0, 0.0, 0.0], 0.0),
            // 三根轴各 90°（含轴交换：绕 X/Y/Z 90° 分别把 Y→Z、Z→X、X→Y）
            ([1.0, 0.0, 0.0], 90.0),
            ([0.0, 1.0, 0.0], 90.0),
            ([0.0, 0.0, 1.0], 90.0),
            // 单轴半转
            ([1.0, 0.0, 0.0], 180.0),
            ([0.0, 0.0, 1.0], 180.0),
            // 近对跖 + 混号轴半转（相对符号取对称部非对角项，全局符号按规范/skew）
            ([0.6, -0.8, 0.0], 179.9),
            ([0.6, -0.8, 0.0], 180.0),
            // 轴交换：绕 (1,1,1) 120° 循环置换 X→Y→Z→X
            ([1.0, 1.0, 1.0], 120.0),
        ];
        for (axis, deg) in cases {
            let rel = axis_angle(axis, deg);
            // to = from ∘ rel ⇒ 身体系相对旋转恰为 rel。
            let to = Pose::from_mat4(&mat4_mul(from.to_mat4(), rel));

            // 端点精确等于 from / to（逐位）。
            let p0 = slerp_pose(&from, &to, 0.0);
            assert_eq!(
                (p0.x, p0.y, p0.z, p0.w, p0.p, p0.r),
                (from.x, from.y, from.z, from.w, from.p, from.r),
                "s=0 必须精确等于 from（{axis:?} {deg}°）"
            );
            let p1 = slerp_pose(&from, &to, 1.0);
            assert_eq!(
                (p1.x, p1.y, p1.z, p1.w, p1.p, p1.r),
                (to.x, to.y, to.z, to.w, to.p, to.r),
                "s=1 必须精确等于 to（{axis:?} {deg}°）"
            );

            let mid = slerp_pose(&from, &to, 0.5);
            let e = ortho_err(&mid.to_mat4());
            assert!(
                e < 1e-9,
                "中点姿态阵必须正交 err={e:.3e}（{axis:?} {deg}°）"
            );

            // 中点应是绕同一轴的真半转：与期望半转阵一致，且相对两端各约半程。
            let expect_mid =
                Pose::from_mat4(&mat4_mul(from.to_mat4(), axis_angle(axis, deg * 0.5)));
            assert!(
                close(rotation_angle_deg(&mid, &expect_mid), 0.0, 1e-6),
                "中点应等于绕同轴的半转，实测差 {:.6}°（{axis:?} {deg}°）",
                rotation_angle_deg(&mid, &expect_mid)
            );
            let total = rotation_angle_deg(&from, &to);
            let half_from = rotation_angle_deg(&from, &mid);
            let half_to = rotation_angle_deg(&mid, &to);
            assert!(
                close(half_from, total * 0.5, 1e-6),
                "中点相对 from 应为 {:.4}°，实测 {half_from:.4}°（{axis:?} {deg}°）",
                total * 0.5
            );
            assert!(
                close(half_to, total * 0.5, 1e-6),
                "中点相对 to 应为 {:.4}°，实测 {half_to:.4}°（{axis:?} {deg}°）",
                total * 0.5
            );
            if (deg - 180.0).abs() < 1e-9 {
                assert!(
                    half_from > 89.0,
                    "180° 中点必须是真正的半转（≈90°），不是 from；实测 {half_from:.4}°"
                );
            }
        }
    }

    /// 回归：`rotation_angle_deg` / `rotation_angle_deg_mat` 在 0°/180° 两端必须**数值稳定**。
    ///
    /// 旧实现 `acos((tr-1)/2)` 在 cos≈1 处把 1 ulp 舍入放大成 sqrt(eps)≈8.5e-7°：
    /// `rot_x(1e-9)` 的 trace 舍入成 3 ⇒ 旧实现报 0°（真值 5.73e-8°）；两个实际同矩阵的
    /// `Pose` 往返阵也会被报成 ~1.2e-6°（正是 slerp 90° 中点回归假红的来源）。
    /// 新实现用 `atan2(‖skew/2‖, cosθ)`：小角和近 180° 都能保持 1e-12° 以内的误差。
    #[test]
    fn rotation_angle_deg_is_stable_near_zero_and_half_turn() {
        let eps = 1e-9;
        let small = rot_x(eps);
        let small_deg = rotation_angle_deg_mat(&IDENTITY, &small);
        assert!(
            close(small_deg, eps.to_degrees(), 1e-12),
            "1e-9 rad 小角应报 {:.12}°，实测 {:.12}°",
            eps.to_degrees(),
            small_deg
        );
        let near_pi = rot_x(std::f64::consts::PI - eps);
        let near_pi_deg = rotation_angle_deg_mat(&IDENTITY, &near_pi);
        assert!(
            close(
                near_pi_deg,
                (std::f64::consts::PI - eps).to_degrees(),
                1e-10
            ),
            "近 180° 应报 {:.12}°，实测 {:.12}°",
            (std::f64::consts::PI - eps).to_degrees(),
            near_pi_deg
        );
        // 精确 90° / 180° 与同阵自比
        assert!(close(
            rotation_angle_deg_mat(&IDENTITY, &rot_y(std::f64::consts::FRAC_PI_2)),
            90.0,
            1e-12
        ));
        assert!(close(
            rotation_angle_deg_mat(&IDENTITY, &rot_z(std::f64::consts::PI)),
            180.0,
            1e-12
        ));
        assert_eq!(rotation_angle_deg_mat(&IDENTITY, &IDENTITY), 0.0);
        // 阵差只有 1 ulp 级（slerp 90° 中点与期望半转的真实情况）不应被报成 ~1e-6°
        let mut almost = rot_y(std::f64::consts::FRAC_PI_2);
        almost[1][1] = 1.0 - 2.0 * f64::EPSILON; // trace 偏 4e-16（正对应旧 acos 报 1.2e-6°）
        let near_zero = rotation_angle_deg_mat(&almost, &rot_y(std::f64::consts::FRAC_PI_2));
        assert!(
            near_zero < 1e-12,
            "1 ulp 级阵差不应被放大：{near_zero:.3e}°"
        );
    }

    /// 沿测地线插值的分数步进：180° 半转在 s=0.25/0.75 应分别绕同轴转 45°/135°，
    /// 位置严格线性；同时验证 120° 轴交换（绕 (1,1,1)）各分数步的几何一致性。
    #[test]
    fn slerp_pose_geodesic_fractions_match_axis_angle() {
        fn axis_angle(axis: [f64; 3], deg: f64) -> Mat4 {
            let nrm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            let (x, y, z) = (axis[0] / nrm, axis[1] / nrm, axis[2] / nrm);
            let (st, ct) = deg.to_radians().sin_cos();
            [
                [
                    ct + x * x * (1.0 - ct),
                    x * y * (1.0 - ct) - z * st,
                    x * z * (1.0 - ct) + y * st,
                    0.0,
                ],
                [
                    y * x * (1.0 - ct) + z * st,
                    ct + y * y * (1.0 - ct),
                    y * z * (1.0 - ct) - x * st,
                    0.0,
                ],
                [
                    z * x * (1.0 - ct) - y * st,
                    z * y * (1.0 - ct) + x * st,
                    ct + z * z * (1.0 - ct),
                    0.0,
                ],
                [0.0, 0.0, 0.0, 1.0],
            ]
        }
        let from = Pose::new(-100.0, 50.0, 300.0, 10.0, -20.0, 35.0);
        for (axis, deg) in [([1.0, 1.0, 0.0], 180.0), ([1.0, 1.0, 1.0], 120.0)] {
            let rel = axis_angle(axis, deg);
            let to = Pose::from_mat4(&mat4_mul(from.to_mat4(), rel));
            let from_mat = from.to_mat4();
            for s in [0.25, 0.5, 0.75] {
                let got = slerp_pose(&from, &to, s);
                let expect = Pose::from_mat4(&mat4_mul(from_mat, axis_angle(axis, deg * s)));
                let err = rotation_angle_deg(&got, &expect);
                assert!(
                    err < 1e-6,
                    "s={s} 应等于绕同轴转 {:.1}°，实测差 {err:.3e}°（{axis:?} {deg}°）",
                    deg * s
                );
                assert!(
                    close(rotation_angle_deg(&from, &got), deg * s, 1e-6),
                    "s={s} 相对 from 应为 {:.4}°，实测 {:.4}°",
                    deg * s,
                    rotation_angle_deg(&from, &got)
                );
                assert!(close(got.x, from.x + (to.x - from.x) * s, 1e-9));
                assert!(close(got.y, from.y + (to.y - from.y) * s, 1e-9));
                assert!(close(got.z, from.z + (to.z - from.z) * s, 1e-9));
            }
        }
    }
}
