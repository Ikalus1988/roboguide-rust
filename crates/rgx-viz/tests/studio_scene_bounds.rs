//! `frame_of` 的线框预算边界（issue #258）：
//!
//! - **巨大 `wire_budget` 不得 panic / OOM**：旧实现 `Vec::with_capacity(budget * 3)`
//!   在 `budget = usize::MAX` 时 debug 下整数溢出 panic，在 `budget = usize::MAX/3`
//!   时申请接近 `usize::MAX` 字节直接 OOM；两者都必须改成按 `min(budget, total)` 有界。
//! - **抽样语义逐字保持**：预算 < 三角面总数时仍按 `stride = ceil(total/budget)` 抽样，
//!   边顺序/颜色/`link_index`/端点不变；预算 >= 总数时全量输出。
//! - **预算只影响线框**：其余 `Frame` 字段（TCP/位姿/包围盒/缺帧…）与预算无关。
//! - **坏关节仍可读报错**：轴数不匹配、非有限值 ⇒ `Err`，不得 panic。

use std::path::Path;

use rgx_viz::studio::{StudioModel, frame_of};

/// 合法零位关节。
const JOINTS: [f64; 6] = [0.0; 6];

fn synth() -> StudioModel {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/synth6-3d.def");
    StudioModel::from_def(&p).expect("仓内合成 def 必须能载入")
}

/// 场景里的三角面总数（与预算无关；读结果而不是硬编码 384）。
fn total_of(m: &StudioModel) -> usize {
    let f = frame_of(m, &JOINTS, 0).expect("预算 0 也必须 Ok");
    assert_eq!(f.triangles_drawn, 0, "预算 0 不该画任何面");
    f.triangles_total
}

/// 旧抽样公式：步长 `stride = ceil(total/budget)`，命中下标为 `stride` 的倍数，
/// 于是命中数恒为 `ceil(total/stride)`。
fn expected_drawn(total: usize, budget: usize) -> usize {
    assert!(budget > 0);
    let stride = total.div_ceil(budget).max(1);
    total.div_ceil(stride)
}

#[test]
fn huge_wire_budget_neither_panics_nor_ooms_and_draws_every_triangle() {
    let m = synth();
    let total = total_of(&m);
    assert!(total > 0, "夹具应含三角面");

    let budgets = [
        usize::MAX,
        usize::MAX - 1,
        usize::MAX / 3 + 1,
        usize::MAX / 3,
        usize::MAX / 4,
        usize::MAX / 3 * 2,
        usize::MAX / 2,
    ];
    for b in budgets {
        let f = frame_of(&m, &JOINTS, b)
            .unwrap_or_else(|e| panic!("预算 {b} 必须 Ok（不得因预算巨大而失败），实得 Err：{e}"));
        assert_eq!(
            f.triangles_drawn, total,
            "预算 {b} 足够大时应画全部 {total} 个面"
        );
        assert_eq!(f.wire.len(), total * 3, "预算 {b} 的边数应为 3×面数");
        for e in &f.wire {
            assert!(
                e.a.iter().chain(e.b.iter()).all(|v| v.is_finite()),
                "预算 {b} 的边端点必须有限：{:?}",
                e
            );
            assert!(
                e.link_index < m.links.len(),
                "预算 {b} 的 link_index 越界：{}",
                e.link_index
            );
        }
    }
}

#[test]
fn budget_at_or_above_total_is_edge_for_edge_identical_to_huge_budget() {
    let m = synth();
    let total = total_of(&m);
    let base = frame_of(&m, &JOINTS, total).expect("预算=总数必须 Ok");
    let over = frame_of(&m, &JOINTS, total + 1).expect("预算=总数+1 必须 Ok");
    let huge = frame_of(&m, &JOINTS, usize::MAX).expect("预算=usize::MAX 必须 Ok");

    assert_eq!(base.triangles_drawn, total);
    assert_eq!(over.triangles_drawn, total);
    assert_eq!(huge.triangles_drawn, total);
    assert_eq!(base.wire.len(), total * 3);
    // 逐边相等（顺序/颜色/端点/link_index 全等）——防止「把预算截成 0 或少数」骗过断言
    assert_eq!(base.wire, over.wire, "预算 total 与 total+1 必须逐边相等");
    assert_eq!(
        base.wire, huge.wire,
        "预算 total 与 usize::MAX 必须逐边相等"
    );
}

#[test]
fn sampling_semantics_are_preserved_for_budgets_below_total() {
    let m = synth();
    let total = total_of(&m);
    assert!(total > 1, "夹具应含多个面");

    let zero = frame_of(&m, &JOINTS, 0).expect("预算 0 必须 Ok");
    assert!(zero.wire.is_empty(), "预算 0 = 不画线框");
    assert_eq!(zero.triangles_drawn, 0);

    for b in [1usize, 2, 8, 240] {
        let f = frame_of(&m, &JOINTS, b).unwrap_or_else(|e| panic!("预算 {b} 必须 Ok：{e}"));
        assert!(f.triangles_drawn > 0, "预算 {b} 应至少画一个面");
        assert!(
            f.triangles_drawn <= b,
            "预算 {b} 却画了 {} 个面",
            f.triangles_drawn
        );
        assert_eq!(f.wire.len(), f.triangles_drawn * 3, "每个面 3 条边");
        // 抽样公式未被改动：命中数 = ceil(total / ceil(total/budget))
        assert_eq!(
            f.triangles_drawn,
            expected_drawn(total, b),
            "预算 {b} 的抽样数应符合 ceil(total/stride) 公式"
        );
    }

    // 预算 = total-1：抽样（少一个）但不得超预算
    let f = frame_of(&m, &JOINTS, total - 1).expect("预算 total-1 必须 Ok");
    assert!(f.triangles_drawn > 0);
    assert!(
        f.triangles_drawn < total,
        "预算 total-1 却画了 {} 个面",
        f.triangles_drawn
    );
    assert_eq!(f.triangles_drawn, expected_drawn(total, total - 1));

    // 固定预算 240（app.rs 默认）抽样结果与公式一致
    let f240 = frame_of(&m, &JOINTS, 240).expect("预算 240 必须 Ok");
    assert_eq!(f240.triangles_drawn, expected_drawn(total, 240));
    assert!(f240.triangles_drawn <= 240);
    assert!(!f240.wire.is_empty());
}

#[test]
fn budget_does_not_affect_any_other_frame_field() {
    let m = synth();
    let zero = frame_of(&m, &JOINTS, 0).expect("预算 0 必须 Ok");
    let normal = frame_of(&m, &JOINTS, 240).expect("预算 240 必须 Ok");
    let huge = frame_of(&m, &JOINTS, usize::MAX).expect("预算 usize::MAX 必须 Ok");

    for (name, other) in [("240", &normal), ("usize::MAX", &huge)] {
        assert_eq!(zero.tcp, other.tcp, "{name}: TCP 不该随预算变");
        assert_eq!(zero.tcp_wpr, other.tcp_wpr, "{name}: 姿态不该随预算变");
        assert_eq!(zero.frames, other.frames, "{name}: 位姿不该随预算变");
        assert_eq!(
            zero.link_origins, other.link_origins,
            "{name}: 连杆原点不该随预算变"
        );
        assert_eq!(zero.bounds, other.bounds, "{name}: 包围盒不该随预算变");
        assert_eq!(
            zero.missing_frames, other.missing_frames,
            "{name}: 缺帧数不该随预算变"
        );
        assert_eq!(
            zero.unmodeled, other.unmodeled,
            "{name}: 未建模项不该随预算变"
        );
        assert_eq!(
            zero.triangles_total, other.triangles_total,
            "{name}: 三角面总数不该随预算变"
        );
        assert_eq!(zero.joints, other.joints, "{name}: 关节回显不该随预算变");
    }
    assert_eq!(normal.triangles_total, huge.triangles_total);
    assert_eq!(normal.tcp, huge.tcp);
    assert_eq!(normal.bounds, huge.bounds);
}

#[test]
fn bad_joints_still_return_readable_errors_under_huge_budget() {
    let m = synth();

    // `Frame` 未实现 Debug ⇒ 用 `.err()` 取错误，不用 `expect_err`。
    let err = frame_of(&m, &[0.0; 5], usize::MAX)
        .err()
        .expect("轴数不匹配必须 Err（不得 panic）");
    assert!(!err.is_empty(), "错误信息不能为空");

    let err = frame_of(&m, &[f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0], usize::MAX)
        .err()
        .expect("非有限关节必须 Err（不得 panic）");
    assert!(!err.is_empty(), "错误信息不能为空");

    let err = frame_of(&m, &[f64::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0], 240)
        .err()
        .expect("无穷关节必须 Err（不得 panic）");
    assert!(!err.is_empty(), "错误信息不能为空");

    // 同样的坏关节在小预算下也得是 Err（错误与预算无关）
    assert!(frame_of(&m, &[0.0; 5], 0).is_err());
    assert!(frame_of(&m, &[f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0], 0).is_err());
}
