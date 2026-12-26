//! 三角形-三角形窄相：求交 + 最小距离。
//!
//! - 求交：**Möller (1997)**「A Fast Triangle-Triangle Intersection Test」的
//!   区间重叠法（两三角形各自与对方平面求交线段，投影到平面交线 L 上比区间）；
//!   共面分支退化为 2D SAT（两三角形 6 条边法向为分离轴，闭区间语义）。
//! - 距离：凸体最近元定理——两三角形不相交时最近元必为「点-面」或「边-边」，
//!   故取 6 组点-面 + 9 组边-边 的最小值（最近点公式：Ericson,
//!   *Real-Time Collision Detection*, 2005, ch. 5.1.9 / 5.1.11）。
//!
//! **接触语义**：点/边/面相触（距离恰好 0）判为**相交**（闭区间）。
//! 间隙（gap）判定在上层 [`crate::collide`]：碰撞 ⇔ 相交或最小距离 < gap。

use crate::{GeomError, Triangle};

/// 三角形-三角形求交（含相触）。
///
/// 输入假定非退化（面积非零）——由 [`crate::mesh::TriMesh::new`] 保证。
///
/// 非有限输入（NaN/±Inf）按「不相交」返回 `false`（与历史行为兼容）；
/// **需要 fail-closed（拒绝非有限输入而非静默漏报）请用
/// [`triangles_intersect_checked`]**。
pub fn triangles_intersect(a: &Triangle, b: &Triangle) -> bool {
    triangles_intersect_checked(a, b).unwrap_or(false)
}

/// 同 [`triangles_intersect`]，但对含 NaN/±Inf 顶点的输入返回
/// [`GeomError::NonFiniteCoordinate`]（fail-closed）：避免非有限坐标经窄相
/// 静默得出「不相交」而漏报碰撞。
pub fn triangles_intersect_checked(a: &Triangle, b: &Triangle) -> Result<bool, GeomError> {
    if !tri_is_finite(a) || !tri_is_finite(b) {
        return Err(GeomError::NonFiniteCoordinate);
    }
    Ok(triangles_intersect_impl(a, b))
}

/// 单个三角形 3 顶点坐标是否全部有限。
fn tri_is_finite(t: &Triangle) -> bool {
    t.iter().all(|v| v.iter().all(|c| c.is_finite()))
}

/// 求交核心实现（不做有限性校验，由调用方负责）。
fn triangles_intersect_impl(a: &Triangle, b: &Triangle) -> bool {
    let n_b = plane_normal(b);
    let d_b = signed_dists(a, n_b, b[0]);
    if strictly_one_side(&d_b) {
        return false;
    }
    let n_a = plane_normal(a);
    let d_a = signed_dists(b, n_a, a[0]);
    if strictly_one_side(&d_a) {
        return false;
    }
    if d_b == [0.0, 0.0, 0.0] {
        // a 完全落在 b 的平面内 → 共面 2D SAT
        return coplanar_intersect(a, b, &n_a);
    }
    // 平面交线方向（非共面路径下必非零：平行平面对要么被一侧检验拒绝，
    // 要么三距全零走共面分支）
    let dir = [
        n_a[1] * n_b[2] - n_a[2] * n_b[1],
        n_a[2] * n_b[0] - n_a[0] * n_b[2],
        n_a[0] * n_b[1] - n_a[1] * n_b[0],
    ];
    let ia = crossing_interval(a, &d_b, dir);
    let ib = crossing_interval(b, &d_a, dir);
    ia.0 <= ib.1 && ib.0 <= ia.1
}

/// 两三角形最小距离：相交（含相触）为 0.0，否则为
/// 6 组点-面 + 9 组边-边 距离的最小值。
///
/// 输入假定有限；若输入可能含 NaN/±Inf，请先用
/// [`triangle_distance_checked`] 校验（非有限输入下本函数结果无意义）。
pub fn triangle_distance(a: &Triangle, b: &Triangle) -> f64 {
    if triangles_intersect(a, b) {
        return 0.0;
    }
    let mut m = f64::INFINITY;
    for i in 0..3 {
        m = m.min(point_triangle_distance(a[i], b));
        m = m.min(point_triangle_distance(b[i], a));
    }
    for i in 0..3 {
        for j in 0..3 {
            let e_a = (a[i], a[(i + 1) % 3]);
            let e_b = (b[j], b[(j + 1) % 3]);
            m = m.min(segment_segment_distance(e_a.0, e_a.1, e_b.0, e_b.1));
        }
    }
    m
}

/// 同 [`triangle_distance`]，但对含 NaN/±Inf 顶点的输入返回
/// [`GeomError::NonFiniteCoordinate`]（fail-closed）。
pub fn triangle_distance_checked(a: &Triangle, b: &Triangle) -> Result<f64, GeomError> {
    if !tri_is_finite(a) || !tri_is_finite(b) {
        return Err(GeomError::NonFiniteCoordinate);
    }
    Ok(triangle_distance(a, b))
}

/// 点到三角形的最小距离。
pub fn point_triangle_distance(p: [f64; 3], t: &Triangle) -> f64 {
    let q = closest_point_on_triangle(p, t[0], t[1], t[2]);
    vec_len([p[0] - q[0], p[1] - q[1], p[2] - q[2]])
}

/// 点到三角形的最近点（Ericson RTCD ch. 5.1.5，Voronoi 区域判定）。
pub fn closest_point_on_triangle(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a; // 顶点 a 区域
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b; // 顶点 b 区域
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, scale(ab, v)); // 边 ab 区域
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c; // 顶点 c 区域
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, scale(ac, w)); // 边 ac 区域
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w)); // 边 bc 区域
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(scale(ab, v), scale(ac, w))) // 内部区域
}

/// 线段-线段最小距离（Ericson RTCD ch. 5.1.9）。输入线段长度非零。
pub fn segment_segment_distance(p1: [f64; 3], q1: [f64; 3], p2: [f64; 3], q2: [f64; 3]) -> f64 {
    let d1 = sub(q1, p1);
    let d2 = sub(q2, p2);
    let r = sub(p1, p2);
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    let (mut s, mut t);
    if a <= f64::EPSILON && e <= f64::EPSILON {
        // 两段退化为点（本库网格不产生，防御分支）
        return vec_len(sub(p1, p2));
    }
    if a <= f64::EPSILON {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= f64::EPSILON {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            s = if denom != 0.0 {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
        }
    }
    let c1 = add(p1, scale(d1, s));
    let c2 = add(p2, scale(d2, t));
    vec_len(sub(c1, c2))
}

// ---- 内部：平面/区间/共面 ----

fn plane_normal(t: &Triangle) -> [f64; 3] {
    let u = sub(t[1], t[0]);
    let v = sub(t[2], t[0]);
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

/// 三角形各顶点到「过 `origin`、法向 `n` 的平面」的符号距离（未归一化，
/// 仅用于判号与插值，零点判定精确）。
fn signed_dists(t: &Triangle, n: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    let mut d = [0.0; 3];
    for (i, v) in t.iter().enumerate() {
        let e = sub(*v, origin);
        d[i] = dot(n, e);
    }
    d
}

fn strictly_one_side(d: &[f64; 3]) -> bool {
    (d[0] > 0.0 && d[1] > 0.0 && d[2] > 0.0) || (d[0] < 0.0 && d[1] < 0.0 && d[2] < 0.0)
}

/// 三角形与「另一三角形所在平面」的交线段在方向 `dir` 上的投影区间 [min, max]。
/// 相触（顶点/边落在平面上）按闭区间计入。
fn crossing_interval(t: &Triangle, d: &[f64; 3], dir: [f64; 3]) -> (f64, f64) {
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(3);
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (di, dj) = (d[i], d[j]);
        if di == 0.0 && dj == 0.0 {
            // 整条边落在平面上
            pts.push(t[i]);
            pts.push(t[j]);
        } else if di == 0.0 {
            pts.push(t[i]);
        } else if dj == 0.0 {
            pts.push(t[j]);
        } else if di * dj < 0.0 {
            let s = di / (di - dj);
            pts.push(add(t[i], scale(sub(t[j], t[i]), s)));
        }
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for p in &pts {
        let proj = dot(*p, dir);
        lo = lo.min(proj);
        hi = hi.max(proj);
    }
    (lo, hi)
}

/// 共面三角形重叠（含相触）：投影到法向最大分量的坐标平面，2D SAT。
fn coplanar_intersect(a: &Triangle, b: &Triangle, n: &[f64; 3]) -> bool {
    let ax = (n[0].abs(), n[1].abs(), n[2].abs());
    let drop = if ax.0 >= ax.1 && ax.0 >= ax.2 {
        0
    } else if ax.1 >= ax.2 {
        1
    } else {
        2
    };
    let pa = project_2d(a, drop);
    let pb = project_2d(b, drop);
    for tri in [&pa, &pb] {
        for i in 0..3 {
            let j = (i + 1) % 3;
            let e = [tri[j][0] - tri[i][0], tri[j][1] - tri[i][1]];
            let axis = [e[1], -e[0]]; // 边法向
            let (min1, max1) = project_range(&pa, axis);
            let (min2, max2) = project_range(&pb, axis);
            if max1 < min2 || max2 < min1 {
                return false; // 分离轴（开区间分离；相触不算分离）
            }
        }
    }
    true
}

fn project_2d(t: &Triangle, drop: usize) -> [[f64; 2]; 3] {
    let mut out = [[0.0; 2]; 3];
    for (src, dst) in t.iter().zip(out.iter_mut()) {
        let mut k = 0;
        for (ax, &c) in src.iter().enumerate() {
            if ax != drop {
                dst[k] = c;
                k += 1;
            }
        }
    }
    out
}

fn project_range(t: &[[f64; 2]; 3], axis: [f64; 2]) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for v in t {
        let p = v[0] * axis[0] + v[1] * axis[1];
        lo = lo.min(p);
        hi = hi.max(p);
    }
    (lo, hi)
}

// ---- 向量小工具 ----

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 单位直角三角形（z=0 平面）。
    fn flat() -> Triangle {
        [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]
    }

    fn offset(t: &Triangle, dz: f64) -> Triangle {
        [
            [t[0][0], t[0][1], t[0][2] + dz],
            [t[1][0], t[1][1], t[1][2] + dz],
            [t[2][0], t[2][1], t[2][2] + dz],
        ]
    }

    #[test]
    fn crossing_triangles_intersect() {
        let a = flat();
        // 竖直三角形穿过 a 内部
        let b: Triangle = [[2.0, 2.0, -5.0], [2.0, 2.0, 5.0], [6.0, 2.0, 0.0]];
        assert!(triangles_intersect(&a, &b));
        assert_eq!(triangle_distance(&a, &b), 0.0);
    }

    #[test]
    fn parallel_offset_not_intersect() {
        let a = flat();
        let b = offset(&a, 1.0);
        assert!(!triangles_intersect(&a, &b));
        assert_eq!(triangle_distance(&a, &b), 1.0);
    }

    #[test]
    fn coplanar_overlap_and_disjoint() {
        let a = flat();
        let b: Triangle = [[2.0, 2.0, 0.0], [12.0, 2.0, 0.0], [2.0, 12.0, 0.0]];
        assert!(triangles_intersect(&a, &b));
        let far: Triangle = [[20.0, 20.0, 0.0], [30.0, 20.0, 0.0], [20.0, 30.0, 0.0]];
        assert!(!triangles_intersect(&a, &far));
    }

    #[test]
    fn point_triangle_regions() {
        let t = flat();
        // 顶点区域
        assert_eq!(
            closest_point_on_triangle([-1.0, -1.0, 0.0], t[0], t[1], t[2]),
            t[0]
        );
        // 内部区域（投影落在内部）
        let q = closest_point_on_triangle([2.0, 2.0, 5.0], t[0], t[1], t[2]);
        assert_eq!(q, [2.0, 2.0, 0.0]);
        // 斜边区域
        let q = closest_point_on_triangle([6.0, 6.0, 0.0], t[0], t[1], t[2]);
        assert!((q[0] - 5.0).abs() < 1e-12 && (q[1] - 5.0).abs() < 1e-12);
    }

    #[test]
    fn segment_segment_basic() {
        // 平行错开 1.0
        let d = segment_segment_distance(
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [10.0, 0.0, 1.0],
        );
        assert_eq!(d, 1.0);
        // 交错最近对（3-4-5）
        let d = segment_segment_distance(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 3.0, 4.0],
            [1.0, 3.0, 4.0],
        );
        assert_eq!(d, 5.0);
    }

    /// 非有限输入：`triangles_intersect_checked` 在 a 或 b 任一顶点为
    /// NaN/±Inf 时返回 `Err(NonFiniteCoordinate)`（fail-closed）。
    #[test]
    fn checked_rejects_nonfinite() {
        let a = flat();
        let finite_b: Triangle = [[2.0, 2.0, -5.0], [2.0, 2.0, 5.0], [6.0, 2.0, 0.0]];

        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            // 将坏值注入 a 的某个顶点坐标
            let mut a_bad = a;
            a_bad[1][0] = bad;
            assert_eq!(
                triangles_intersect_checked(&a_bad, &finite_b),
                Err(GeomError::NonFiniteCoordinate),
                "a 含 {bad} 应报错"
            );
            // 将坏值注入 b 的某个顶点坐标
            let mut b_bad = finite_b;
            b_bad[2][1] = bad;
            assert_eq!(
                triangles_intersect_checked(&a, &b_bad),
                Err(GeomError::NonFiniteCoordinate),
                "b 含 {bad} 应报错"
            );
            // 两面都非有限也报错
            assert_eq!(
                triangles_intersect_checked(&a_bad, &b_bad),
                Err(GeomError::NonFiniteCoordinate),
                "a、b 均含 {bad} 应报错"
            );
            // triangle_distance_checked 同样 fail-closed
            assert_eq!(
                triangle_distance_checked(&a_bad, &finite_b),
                Err(GeomError::NonFiniteCoordinate),
                "triangle_distance_checked a 含 {bad} 应报错"
            );
        }
    }

    /// 有限输入：`triangles_intersect_checked` 与旧 `triangles_intersect` 一致，
    /// 且 `triangle_distance_checked` 等于 `triangle_distance`。
    #[test]
    fn checked_matches_bool_on_finite() {
        let a = flat();
        let crossing: Triangle = [[2.0, 2.0, -5.0], [2.0, 2.0, 5.0], [6.0, 2.0, 0.0]];
        let parallel = offset(&a, 1.0);
        let coplanar_hit: Triangle = [[2.0, 2.0, 0.0], [12.0, 2.0, 0.0], [2.0, 12.0, 0.0]];
        let far: Triangle = [[20.0, 20.0, 0.0], [30.0, 20.0, 0.0], [20.0, 30.0, 0.0]];

        let pairs = [
            (a, crossing, true),
            (a, parallel, false),
            (a, coplanar_hit, true),
            (a, far, false),
        ];
        for (x, y, expected) in pairs {
            let want = triangles_intersect(&x, &y);
            assert_eq!(want, expected, "既有 bool API 结果应不变");
            assert_eq!(
                triangles_intersect_checked(&x, &y),
                Ok(want),
                "checked 应与 bool API 一致"
            );
            assert_eq!(
                triangle_distance_checked(&x, &y),
                Ok(triangle_distance(&x, &y)),
                "triangle_distance_checked 应与未校验版一致"
            );
        }
    }

    /// 向后兼容：非有限输入下旧 `triangles_intersect` 仍返回 false（不 panic）。
    #[test]
    fn bool_api_nonfinite_returns_false() {
        let a = flat();
        let mut b = offset(&a, 1.0);
        b[0][2] = f64::NAN;
        assert!(!triangles_intersect(&a, &b));
        let mut c = offset(&a, 1.0);
        c[1][1] = f64::INFINITY;
        assert!(!triangles_intersect(&a, &c));
    }
}
