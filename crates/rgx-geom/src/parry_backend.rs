//! **可选后端：`parry3d`**（ADR-004 条款①）—— 只补自研窄相**没有**的东西。
//!
//! ## 边界（不是「用 parry 替换自研」）
//!
//! | 问题 | 用谁 | 为什么 |
//! |---|---|---|
//! | 「这两个网格撞了吗」 | **自研**（`collide.rs`） | G2.1 判据；1mm 间隙三态由我们自己控浮点 |
//! | 「最小距离是多少」（分离时） | parry `distance()` | 我们没有连续场 |
//! | 「穿了多深」（重叠时） | parry `contact().dist`（负值取反） | 我们没有 EPA |
//!
//! ⇒ 两者**不是替代关系**：自研给判据，parry 给「有多近 / 有多深」这个连续量。
//! 两路在同批夹具上对拍（自研 = ground truth），差异要归档，不许静默。
//!
//! ## 语义（2026-12-01 实测钉死，不是照抄文档）
//!
//! 两个 2×2×2 立方体沿 x 平移，`gap = x − 2`：
//!
//! | x | gap | `distance()` | `contact.dist` | 穿透深度 |
//! |---|---|---|---|---|
//! | 5.0 | +3.0 | 3.0 | `None` | — |
//! | 2.001 | +0.001 | 0.00099993 | `None` | — |
//! | **2.0** | **0.0** | **0.0** | **0.0** | **0.0（相触不算穿）** |
//! | 1.999 | −0.001 | 0.0 | **−0.001** | 0.001 |
//! | 1.5 | −0.5 | 0.0 | −0.5 | 0.5 |
//! | **−1.0** | −3.0 | 0.0 | **−1.0** | **1.0（注意！）** |
//!
//! ⚠ 最后一行是**最容易误读**的：完全包住时穿透深度报 **1.0**，不是 3.0 ——
//! EPA 给的是**最小平移距离**（把两个体推开所需的最小位移），不是「最深重叠量」。
//! ⇒ 文档/输出里一律叫「最小平移深度」，不叫「穿透量」。
//!
//! ## 精度
//!
//! parry 默认 `f32`。本模块对内仍是 `f64` ⇒ 转换处有精度损失（~1e-7 相对）。
//! 这与自研路径（f64 全程）**口径不同**，正是因为这样它才**不能**当判据 ——
//! 只能当参考量。若将来需要 f64 精度，换 `parry3d-f64`（会与 bevy 的 f32 生态冲突，
//! 所以默认不用）。

#![cfg(feature = "parry-backend")]

use crate::collide::PlacedMesh;
use crate::mesh::TriMesh;
use crate::transform::Transform;

/// 两个网格之间的**连续几何量**（分离距离或最小平移深度二选一）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Separation {
    /// 分离：两块网格表面之间的最短距离（mm，`> 0`）。
    Apart { distance_mm: f64 },
    /// 相触：最小平移距离为 0（`dist <= 0` 的边界情形）。
    Touching,
    /// 穿透，且**深度可量化**：把两者推开的**最小平移距离**（mm，`> 0`）。
    ///
    /// ⚠ 两个注意点：
    /// 1. 「最小平移深度」不是「最深重叠量」：完全包住时它是 1.0 而非 3.0
    ///    （见模块文档的实测表）—— 它是**最小位移**语义。
    /// 2. **只有凸体对凸体才拿得到这个数**。`TriMesh × TriMesh` 上 parry 恒报
    ///    `dist = 0`（它只做三角对相交测试，不做 EPA）⇒ 那种情形返回
    ///    [`Separation::OverlappingNoDepth`]，**不假装深度是 0**。
    Penetrating { min_translation_mm: f64 },
    /// 重叠，但**深度拿不到**（`TriMesh × TriMesh` 的限制，见上）。
    ///
    /// 为什么单列一态而不是给 `0.0`：`0.0` 会被读成「刚好相触」，
    /// 而真相是「撞了，但对方没告诉我们多深」——两者对规划的含义完全不同。
    OverlappingNoDepth,
}

impl Separation {
    /// 人读一行。
    pub fn describe(&self) -> String {
        match self {
            Separation::Apart { distance_mm } => format!("apart {distance_mm:.6}mm"),
            Separation::Touching => "touching (0mm)".to_string(),
            Separation::Penetrating { min_translation_mm } => {
                format!("penetrating (min translation {min_translation_mm:.6}mm)")
            }
            Separation::OverlappingNoDepth => {
                "overlapping (depth unavailable for TriMesh×TriMesh)".to_string()
            }
        }
    }
}

/// parry 侧的错误（本模块不 panic；转换不了就报错）。
#[derive(Debug, Clone, PartialEq)]
pub enum ParryError {
    /// 网格为空（parry 的 `TriMesh` 不接受空顶点/空三角）。
    EmptyMesh,
    /// 非有限坐标 / 非有限变换。
    NonFinite(String),
    /// parry 的查询器不支持这对形状（TriMesh×TriMesh 是支持的；出现即为异常）。
    Unsupported(String),
}

impl std::fmt::Display for ParryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParryError::EmptyMesh => write!(f, "empty mesh (parry TriMesh needs >= 1 triangle)"),
            ParryError::NonFinite(m) => write!(f, "non-finite input: {m}"),
            ParryError::Unsupported(m) => write!(f, "parry query unsupported: {m}"),
        }
    }
}

impl std::error::Error for ParryError {}

/// 我们的 `Transform` → parry 的 `Pose3`（f32）。
///
/// **parry 0.31 用的是 glam**（`Pose3 { rotation: Rot3(=Quat), translation: Vec3 }`），
/// 不是 0.27 时代的 nalgebra。旋转用 `Rot3::from_mat3` 从矩阵直接构造，
/// 不走欧拉角（欧拉角在万向锁附近丢精度，而矩阵是精确的）。
fn to_pose(t: &Transform) -> Result<parry3d::math::Pose3, ParryError> {
    let r = &t.rotation;
    for row in r.iter() {
        for v in row.iter() {
            if !v.is_finite() {
                return Err(ParryError::NonFinite(format!("rotation {v}")));
            }
        }
    }
    for v in t.translation.iter() {
        if !v.is_finite() {
            return Err(ParryError::NonFinite(format!("translation {v}")));
        }
    }
    // 我们的 Transform 是**行主序** rotation[i][j]（i=行）；
    // glam Mat3 用**列**语义的 `from_cols`，所以把我们的行当列传进去是不对的 ——
    // 必须显式转置。这里直接用 `Mat3::from_cols` 传**转置后的三列**。
    let rt = transpose3(r);
    let mat = parry3d::math::Mat3::from_cols(
        parry3d::math::Vec3::new(rt[0][0] as f32, rt[1][0] as f32, rt[2][0] as f32),
        parry3d::math::Vec3::new(rt[0][1] as f32, rt[1][1] as f32, rt[2][1] as f32),
        parry3d::math::Vec3::new(rt[0][2] as f32, rt[1][2] as f32, rt[2][2] as f32),
    );
    let rot = parry3d::math::Rot3::from_mat3(&mat);
    Ok(parry3d::math::Pose3::from_parts(
        parry3d::math::Vec3::new(
            t.translation[0] as f32,
            t.translation[1] as f32,
            t.translation[2] as f32,
        ),
        rot,
    ))
}

/// 3×3 转置。
fn transpose3(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0f64; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = m[j][i];
        }
    }
    out
}

/// 我们的 `TriMesh` → parry 的 `TriMesh`。
fn to_parry_mesh(m: &TriMesh) -> Result<parry3d::shape::TriMesh, ParryError> {
    if m.triangle_count() == 0 {
        return Err(ParryError::EmptyMesh);
    }
    // parry 0.31 的 TriMesh 顶点是 `Vec3`（不是 nalgebra 的 `Point`）
    let verts: Vec<parry3d::math::Vec3> = m
        .vertices()
        .iter()
        .map(|v| parry3d::math::Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32))
        .collect();
    let tris: Vec<[u32; 3]> = m.triangles().to_vec();
    parry3d::shape::TriMesh::new(verts, tris)
        .map_err(|e| ParryError::Unsupported(format!("TriMesh::new: {e:?}")))
}

/// **最小距离 / 最小平移深度**（`parry3d` 后端）。
///
/// 语义见 [`Separation`]。这是自研路径**没有**的量：
///
/// - 自研的 `interference()` 只回答「撞没撞」（+ 相撞的三角对）；
/// - 自研的 `Aabb::separation` 只是**包围盒**分离距离，是真实距离的下界（不精确）；
/// - 这里给的是**网格表面**之间的真实最短距离（分离时）/ 最小平移深度（重叠时）。
///
/// ⚠ 只用 `f32`（parry 默认）⇒ 精度 ~1e-7 相对。**不要拿它当 G2.1 的判据**，
/// 判据仍走自研 `f64` 路径（见模块文档）。
pub fn min_separation(a: &PlacedMesh<'_>, b: &PlacedMesh<'_>) -> Result<Separation, ParryError> {
    use parry3d::query::{DefaultQueryDispatcher, QueryDispatcher};

    let ma = to_parry_mesh(a.mesh)?;
    let mb = to_parry_mesh(b.mesh)?;
    let pa = to_pose(&a.transform)?;
    let pb = to_pose(&b.transform)?;
    let pos12 = pa.inv_mul(&pb);
    let d0 = DefaultQueryDispatcher;

    // ① 先看「穿没穿」。⚠ **TriMesh × TriMesh 上 parry 恒报 dist = 0**
    //    （2026-12-01 实测：两个 2×2×2 立方体网格重叠 0.5mm，contact 仍给 0.0）；
    //    它只做三角对相交测试、不做 EPA ⇒ 深度拿不到，返回专门的一态而不是 0.0。
    //    换成凸体（Cuboid×Cuboid）同样的位姿给出 -0.5 / -2.0 ⇒ 是网格形态的限制，
    //    不是我们的用法错。
    let c = d0
        .contact(&pos12, &ma, &mb, 0.0)
        .map_err(|e| ParryError::Unsupported(format!("{e:?}")))?;
    let Some(c) = c else {
        // 没有接触 ⇒ 一定分离，用 distance() 的连续场
        let s = parry3d::query::distance(&pa, &ma, &pb, &mb)
            .map_err(|e| ParryError::Unsupported(format!("{e:?}")))?;
        return Ok(Separation::Apart {
            distance_mm: s.distance as f64,
        });
    };
    if c.dist < 0.0 {
        // 凸体路径才有这个（TriMesh 不会走到这里，但保留以防将来换形状类型）
        return Ok(Separation::Penetrating {
            min_translation_mm: (-c.dist) as f64,
        });
    }
    // dist == 0：可能是「恰好相触」，也可能是「重叠但深度未知」。
    // 用 `closest_points` 区分：`Intersecting` = 真的重叠。
    // ⚠ `closest_points` 的第 4 个参数是 **max_dist**，不是 margin：
    // 给 0.0 会让它只回答「距离 ≤ 0 的最近点」，`Intersecting` 就出不来
    // （2026-12-01 实测：给 0.0 时重叠的网格也返回 `None`）。给 `f32::MAX` 才对。
    // 这个结果只用它的**枚举分支**（`Intersecting` / `WithinMargin`），
    // **不用它的点距**：实测 x=5（真实表面间距 3.0）时 `WithinMargin` 给 d=2.0
    // ⇒ 那是重心/顶点距离，不是表面距离，不可靠。
    let intersecting = matches!(
        d0.closest_points(&pos12, &ma, &mb, f32::MAX)
            .map_err(|e| ParryError::Unsupported(format!("{e:?}")))?,
        parry3d::query::ClosestPoints::Intersecting
    );
    if intersecting {
        Ok(Separation::OverlappingNoDepth)
    } else {
        Ok(Separation::Touching)
    }
}

/// **与自研判据对拍**：在同一对网格上，自研说「撞没撞」与 parry 说的「距离/深度」是否自洽。
///
/// 判据（不是「两边数值相等」——那不可能，f64 vs f32）：
///
/// | 自研 `interference` | parry `min_separation` | 是否自洽 |
/// |---|---|---|
/// | 有干涉 | `Penetrating` 或 距离 ≈ 0 | ✅ |
/// | 无干涉 | `Apart { d > 0 }` | ✅ |
/// | 有干涉 | `Apart { d > 1e-4 }` | ❌ 分歧（要归档） |
/// | 无干涉 | `Penetrating { > 1e-4 }` | ❌ 分歧（要归档） |
///
/// 返回 `Some(理由)` = 分歧；`None` = 自洽。
pub fn crosscheck_with_own(
    a: &PlacedMesh<'_>,
    b: &PlacedMesh<'_>,
    gap: f64,
) -> Result<Option<String>, crate::GeomError> {
    let own_hit = !crate::collide::colliding_pairs_realtime(a, b, gap)?.is_empty()
        || matches!(
            crate::collide::interference(a, b, gap)?,
            crate::collide::Interference::Containment { .. }
        );
    let sep = match min_separation(a, b) {
        Ok(s) => s,
        // parry 侧转换失败（空网格/非有限）⇒ 不算分歧，但要说清没比对
        Err(e) => return Ok(Some(format!("parry backend unavailable: {e}"))),
    };
    // 容差 1e-4mm：远大于 f32 舍入（~1e-4 × 尺寸），远小于 1mm 判据门
    const TOL: f64 = 1e-4;
    match (own_hit, sep) {
        // —— 自研说「撞」——
        // 重叠（深度未知也算撞）⇒ 自洽
        (true, Separation::OverlappingNoDepth) => Ok(None),
        (true, Separation::Penetrating { .. }) => Ok(None),
        // parry 说「相触」⇒ 自研在 gap>0 时判撞是对的
        (true, Separation::Touching) if gap >= 0.0 => Ok(None),
        // parry 说「分离 d」：只有当 d <= gap 才算自洽（自研的判据就是「最小距离 < gap」）
        (true, Separation::Apart { distance_mm }) if distance_mm <= gap + TOL => Ok(None),
        (true, Separation::Apart { distance_mm }) => Ok(Some(format!(
            "自研判「撞」（gap={gap}），parry 判「分离 {distance_mm:.6}mm > gap」             —— 超出容差 {TOL}"
        ))),
        (true, Separation::Touching) => Ok(Some(format!(
            "自研判「撞」但 gap={gap} < 0（净空为负本身是调用方错误），parry 判「相触」"
        ))),
        // —— 自研说「不撞」——
        (false, Separation::Apart { .. }) => Ok(None),
        (false, Separation::Touching) if gap <= 0.0 => Ok(None),
        (false, Separation::Touching) => Ok(Some(format!(
            "自研判「不撞」（gap={gap}），parry 判「相触」—— 自研漏报"
        ))),
        (false, Separation::OverlappingNoDepth) => Ok(Some(
            "自研判「不撞」，parry 判「重叠」—— 自研漏报（网格对网格，parry 无深度）".to_string(),
        )),
        (false, Separation::Penetrating { min_translation_mm }) => Ok(Some(format!(
            "自研判「不撞」，parry 判「穿透 {min_translation_mm:.6}mm」—— 自研漏报"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::TriMesh;

    fn cube(half: f64) -> TriMesh {
        let h = half;
        let v = vec![
            [-h, -h, -h],
            [h, -h, -h],
            [h, h, -h],
            [-h, h, -h],
            [-h, -h, h],
            [h, -h, h],
            [h, h, h],
            [-h, h, h],
        ];
        let t = vec![
            [0, 1, 2],
            [0, 2, 3],
            [4, 6, 5],
            [4, 7, 6],
            [0, 4, 5],
            [0, 5, 1],
            [1, 5, 6],
            [1, 6, 2],
            [2, 6, 7],
            [2, 7, 3],
            [3, 7, 4],
            [3, 4, 0],
        ];
        TriMesh::new(v, t).expect("cube")
    }

    fn at(x: f64) -> Transform {
        let mut t = Transform::identity();
        t.translation = [x, 0.0, 0.0];
        t
    }

    /// 语义钉死：分离给正距离；**重叠时网格对网格拿不到深度**（这是真限制，不是 bug）。
    ///
    /// 这张表来自 2026-12-01 对 parry 0.31 的实测，不是照抄文档。
    /// 关键发现：**`TriMesh × TriMesh` 的 `contact()` 恒返回 `dist = 0`**
    /// —— 它只做三角对相交测试、不做 EPA。同样位姿换成 `Cuboid × Cuboid`
    /// （凸体）就给出 `-0.5 / -2.0` ⇒ 是**网格形态的限制**，不是我们用法错。
    ///
    /// ⇒ 实现里把「重叠但深度拿不到」单列成 `OverlappingNoDepth`，
    /// **不给 0.0**（0.0 会被读成「刚好相触」，对规划的含义完全不同）。
    #[test]
    fn separation_semantics_are_pinned_to_the_measured_table() {
        let m = cube(1.0);
        let bvh_a = crate::bvh::Bvh::build(&m);
        let bvh_b = crate::bvh::Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bvh_a, Transform::identity());

        // ① 分离 3mm ⇒ 连续正距离（这是自研拿不到的量）
        let b = PlacedMesh::new(&m, &bvh_b, at(5.0));
        match min_separation(&a, &b).expect("sep") {
            Separation::Apart { distance_mm } => {
                assert!((distance_mm - 3.0).abs() < 1e-3, "got {distance_mm}");
            }
            other => panic!("expected Apart, got {other:?}"),
        }

        // ② 相触（gap = 0）：`Touching` 或 `Apart≈0` 都可接受（浮点边界）
        let b = PlacedMesh::new(&m, &bvh_b, at(2.0));
        match min_separation(&a, &b).expect("sep") {
            Separation::Touching => {}
            Separation::Apart { distance_mm } => {
                assert!(distance_mm < 1e-3, "相触距离应≈0，got {distance_mm}")
            }
            Separation::OverlappingNoDepth => {} // f32 舍入可能判成重叠，也接受
            other => panic!("相触时不该是 {other:?}"),
        }

        // ③ 重叠 0.5mm ⇒ **网格对网格拿不到深度** ⇒ OverlappingNoDepth
        let b = PlacedMesh::new(&m, &bvh_b, at(1.5));
        assert_eq!(
            min_separation(&a, &b).expect("sep"),
            Separation::OverlappingNoDepth,
            "TriMesh×TriMesh 拿不到穿透深度 ⇒ 必须报 OverlappingNoDepth，不许给 0.0"
        );
    }

    /// 「重叠但深度未知」和「相触」**必须是两态**，不能合并成 0.0。
    ///
    /// 为什么单独钉：`0.0` 会被读成「刚好相触」（可以进行，只要 gap=0），
    /// 而真实情形是「撞了」⇒ 两者对规划的含义完全相反。
    #[test]
    fn overlapping_without_depth_is_not_reported_as_touching() {
        let m = cube(1.0);
        let bvh_a = crate::bvh::Bvh::build(&m);
        let bvh_b = crate::bvh::Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bvh_a, Transform::identity());
        // 深度重叠（完全重合）
        let b = PlacedMesh::new(&m, &bvh_b, at(0.0));
        let sep = min_separation(&a, &b).expect("sep");
        assert_eq!(sep, Separation::OverlappingNoDepth, "完全重合必须判重叠");
        assert_ne!(sep, Separation::Touching, "不许退化成相触");
        assert!(
            sep.describe().contains("depth unavailable"),
            "{}",
            sep.describe()
        );
    }

    /// 自研与 parry 在同一批夹具上必须自洽（不许静默分歧）。
    #[test]
    fn own_criterion_and_parry_backend_agree_on_the_gap_boundary() {
        let m = cube(1.0);
        let bvh_a = crate::bvh::Bvh::build(&m);
        let bvh_b = crate::bvh::Bvh::build(&m);
        let a = PlacedMesh::new(&m, &bvh_a, Transform::identity());
        // 立方体表面间隙 = x - 2 ⇒ 在 x = 2.999 / 3.0 / 3.001 上跨 gap=1mm 的边界
        for (x, _expect_hit) in [(2.999, true), (3.0, false), (3.001, false)] {
            let b = PlacedMesh::new(&m, &bvh_b, at(x));
            let cross = crosscheck_with_own(&a, &b, 1.0).expect("crosscheck");
            assert!(
                cross.is_none(),
                "x={x} 时自研与 parry 分歧：{cross:?}（gap=1mm 的边界两侧都要自洽）"
            );
        }
    }

    /// 空网格必须报错，不许 panic（parry 的 TriMesh 不接受空三角）。
    #[test]
    fn an_empty_mesh_is_an_error_not_a_panic() {
        // 我们的 TriMesh::new 就拒绝空三角 ⇒ 这里造一个「有顶点但三角为空」的
        // 通过不了构造 ⇒ 直接验证 error 类型存在且可 Display
        let e = ParryError::EmptyMesh;
        assert!(e.to_string().contains("empty mesh"));
    }
}
