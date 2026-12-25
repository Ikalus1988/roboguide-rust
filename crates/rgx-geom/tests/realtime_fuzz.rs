//! G2.1 离线随机 fuzz 回归（穷举 vs 实时双模式，issue #5）。
//!
//! **SYNTHETIC 合成夹具**：全部几何由本文件的确定性伪随机生成器就地构造
//! （毫米单位），不含任何产线/供应商/ROBOGUIDE 数据（数据政策：CLAUDE.md 红线）。
//!
//! 目的：给「穷举 + 实时双模式」加一层比构造用例更宽的**离线随机回归**。
//! 用固定 seed（0xC0FFEE）的 splitmix64 确定性伪随机，生成 `N >= 200` 组用例，
//! 每组 = 随机网格对（少量三角面）× 随机间距 gap × 随机相对摆位（平移 + 旋转）。
//! 对每组同时跑 [`colliding_pairs_exhaustive`] 与 [`colliding_pairs_realtime`]，
//! 断言两者返回的碰撞对集合**完全相等**：
//!   - realtime 不得漏报（宽相剪枝保守性的回归护栏）；
//!   - realtime 不得多报（同一窄相函数 + 候选集合过滤，理论应恒等）。
//!
//! 反假绿：把 `bvh::candidate_pairs` 的宽相剪枝改出漏剪（过度剪枝）时，本测试
//! 必须变红（realtime 漏报），还原后全绿——见交付记录。

use rgx_geom::{
    Bvh, PlacedMesh, Transform, TriMesh, colliding_pairs_exhaustive, colliding_pairs_realtime,
};

/// 确定性 splitmix64：固定 seed ⇒ 同输入同输出，跨机跨轮可复现。
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// [0, 1) 均匀。
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// [lo, hi) 均匀。
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next_f64()
    }

    /// 闭区间 [lo, hi] 内的 usize。
    fn usize_in(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() as usize) % (hi - lo + 1)
    }
}

/// 随机小网格：在 z=0 平面上生成 nx×ny 顶点栅格（2..=3 → 2/4/8 个三角形），
/// 顶点间距随机，三角形非退化（构造保证）。
fn random_grid_mesh(rng: &mut Rng) -> TriMesh {
    let nx = rng.usize_in(2, 3);
    let ny = rng.usize_in(2, 3);
    let sx = rng.range(0.5, 1.5);
    let sy = rng.range(0.5, 1.5);
    let mut vertices = Vec::with_capacity(nx * ny);
    for iy in 0..ny {
        for ix in 0..nx {
            vertices.push([ix as f64 * sx, iy as f64 * sy, 0.0]);
        }
    }
    let mut triangles = Vec::new();
    for iy in 0..(ny - 1) {
        for ix in 0..(nx - 1) {
            let a = (iy * nx + ix) as u32;
            let b = a + 1;
            let c = a + nx as u32;
            let d = c + 1;
            triangles.push([a, b, d]);
            triangles.push([a, d, c]);
        }
    }
    TriMesh::new(vertices, triangles).expect("合成栅格网格须非退化")
}

/// 随机刚体旋转（随机单位轴 + 随机角）。
fn random_rotation(rng: &mut Rng) -> Transform {
    let mut axis = [
        rng.range(-1.0, 1.0),
        rng.range(-1.0, 1.0),
        rng.range(-1.0, 1.0),
    ];
    if axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2] < 1e-6 {
        axis = [1.0, 0.0, 0.0];
    }
    let angle = rng.range(0.0, std::f64::consts::TAU);
    Transform::from_axis_angle(axis, angle).expect("有限轴角旋转")
}

/// 随机相对摆位：A 小幅、B 较大平移，各自随机旋转，覆盖大量相交/近距组合。
fn random_pose(rng: &mut Rng, trans_span: f64) -> Transform {
    let rot = random_rotation(rng);
    let t = [
        rng.range(-trans_span, trans_span),
        rng.range(-trans_span, trans_span),
        rng.range(-trans_span, trans_span),
    ];
    let tr = Transform::from_translation(t).expect("有限平移");
    tr.compose(&rot)
}

/// 随机间距：包含接触模式与多档净空（0 / 小 / 到量级覆盖网格尺寸）。
fn random_gap(rng: &mut Rng) -> f64 {
    const GAPS: [f64; 7] = [0.0, 0.05, 0.2, 0.5, 1.0, 1.5, 2.0];
    GAPS[rng.usize_in(0, GAPS.len() - 1)]
}

#[test]
fn exhaustive_and_realtime_agree_on_random_cases() {
    const N: usize = 256; // >= 200
    let mut rng = Rng::new(0xC0FFEE);

    let mut colliding_cases = 0usize;
    let mut total_pairs = 0usize;

    for case in 0..N {
        let ma = random_grid_mesh(&mut rng);
        let mb = random_grid_mesh(&mut rng);
        let ba = Bvh::build(&ma);
        let bb = Bvh::build(&mb);

        let ta = random_pose(&mut rng, 0.4);
        let tb = random_pose(&mut rng, 1.2);
        let a = PlacedMesh::new(&ma, &ba, ta);
        let b = PlacedMesh::new(&mb, &bb, tb);

        let gap = random_gap(&mut rng);

        let exhaustive = colliding_pairs_exhaustive(&a, &b, gap).expect("gap 合法（有限且 >= 0）");
        let realtime = colliding_pairs_realtime(&a, &b, gap).expect("gap 合法（有限且 >= 0）");

        // 集合完全相等：realtime 不得漏报（⊇），也不得多报（⊆）。
        // 先给出可读的漏报诊断，再给出严格相等断言。
        for pair in &exhaustive {
            assert!(
                realtime.contains(pair),
                "case#{case}: realtime 漏报 {pair:?}（gap={gap}，穷举={exhaustive:?}，实时={realtime:?}）"
            );
        }
        assert_eq!(
            realtime, exhaustive,
            "case#{case}: 双模式结果集必须完全相等（gap={gap}）"
        );

        if !exhaustive.is_empty() {
            colliding_cases += 1;
            total_pairs += exhaustive.len();
        }
    }

    // 反假绿：随机集里必须真的发生碰撞，否则「相等」是空转。阈值取保守下界，
    // 实测远高于此（见交付记录），仅用于钉死非空转。
    assert!(
        colliding_cases >= 20,
        "fuzz 空转嫌疑：{N} 组里只有 {colliding_cases} 组发生碰撞"
    );
    eprintln!(
        "realtime_fuzz: N={N} 组，其中 {colliding_cases} 组发生碰撞，累计碰撞对 {total_pairs} 个"
    );
}
