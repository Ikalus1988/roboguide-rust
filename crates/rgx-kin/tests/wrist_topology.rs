//! 腕部拓扑分类（K3）+ IK 腕部奇异门控（K2）的判据测试。
//!
//! 背景（2026-12-09，`docs/external-borrows-2026-12-09.md` §3.3 K1–K5）：
//! `classify_singular_faces` 原先**无条件**用 `|sin(J5)| < tol` 报
//! `WristPoleZero`/`WristPolePi`，且 `SingularFace::coupled_joints()` 硬编码 `[3,5]`——
//! 那是**球形腕**假设。CRX 是 offset wrist（J6 轴带 `Py` 侧偏 130–185mm）：
//! `J5=0` 时 J4 与 J6 **仍不共线** ⇒ 位姿仍分辨得出两根轴 ⇒ 报腕部极点奇异是假警报。
//!
//! 夹具是**合成** def（仓库自带 `tests/fixtures/wrist_{spherical,offset}-3d.def`，
//! 数值自造，无厂商数据），两者只差 Axis6 的 `Py`（150 → 0）。
//! 真库机型用例 `#[ignore]`（厂商数据不入库）。

use rgx_kin::fk::KinematicModel;
use rgx_kin::ik::{
    SINGULAR_TOL_DEG, SingularFace, classify_singular_faces, classify_singular_faces_for,
};
use rgx_kin::model::{
    PxyzRxyz, RobotModel, WRIST_OFFSET_TOL_MM, WristTopology, load_robot_def, parse_robot_def,
};

const SPHERICAL: &str = include_str!("../../../tests/fixtures/wrist_spherical-3d.def");
const OFFSET: &str = include_str!("../../../tests/fixtures/wrist_offset-3d.def");

/// J5 分别取 0 / 180，离奇异取 45 —— 腕部面判据的最小判决集。
fn j5_cases() -> [([f64; 6], f64); 3] {
    [
        ([0.0, 30.0, 20.0, 10.0, 0.0, 40.0], 0.0),
        ([0.0, 30.0, 20.0, 10.0, 180.0, 40.0], 180.0),
        ([0.0, 30.0, 20.0, 10.0, 45.0, 40.0], 45.0),
    ]
}

fn has_wrist_pole(faces: &[SingularFace]) -> bool {
    faces
        .iter()
        .any(|f| matches!(f, SingularFace::WristPoleZero | SingularFace::WristPolePi))
}

fn load(xml: &str) -> RobotModel {
    parse_robot_def(xml).expect("合成夹具必须能解析")
}

/// 两个夹具只许差 Axis6 零位放置的 `Py`（否则「对照实验」就不成立了）。
#[test]
fn the_two_fixtures_differ_only_in_the_j6_lateral_offset() {
    let spherical = load(SPHERICAL);
    let offset = load(OFFSET);
    assert_eq!(spherical.joint_count(), 6);
    assert_eq!(offset.joint_count(), 6);
    assert_eq!(spherical.links.len(), offset.links.len());
    for (a, b) in spherical.links.iter().zip(offset.links.iter()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.joint_axis_index, b.joint_axis_index);
        assert_eq!(a.neg_direction, b.neg_direction);
        if a.name == "Axis6" {
            assert_eq!(a.to_zero.len(), 1);
            assert_eq!(b.to_zero.len(), 1);
            assert_eq!(a.to_zero[0].py, 150.0, "球腕夹具：J6 无侧偏");
            assert_eq!(
                b.to_zero[0].py, 300.0,
                "offset 夹具：J6 侧偏 150mm（方向 +Y）"
            );
            let (mut ka, mut kb) = (a.to_zero[0], b.to_zero[0]);
            ka.py = 0.0;
            kb.py = 0.0;
            assert_eq!(ka, kb, "Axis6 除 Py 外必须逐字段相同");
        } else {
            assert_eq!(a.to_zero, b.to_zero, "{} 不该动", a.name);
        }
    }
}

/// K3：三条腕轴交于一点 ⇒ `d_wrist = 0` ⇒ `SphericalWrist`；球腕行为**一律不变**
/// （`J5=0` 仍报 `WristPoleZero`，`J5=180` 仍报 `WristPolePi`，耦合组仍是 `[3,5]`）。
#[test]
fn spherical_fixture_keeps_the_wrist_pole_faces() {
    let m = load(SPHERICAL);
    let d = m.wrist_axis_spread_mm().expect("6 轴机型必须有腕部三轴");
    assert!(
        d <= WRIST_OFFSET_TOL_MM,
        "三条轴交于一点 ⇒ d_wrist 应为 0，实测 {d} mm"
    );
    assert_eq!(m.wrist_topology(), Some(WristTopology::SphericalWrist));

    // 位姿分辨不出 J4/J6（共线）⇒ 机器自带歧义
    let groups = KinematicModel::indistinguishable_joint_groups(&m);
    assert!(
        groups.iter().any(|g| g == &vec![3usize, 5usize]),
        "球腕 J4/J6 共线必须被报出来：{groups:?}"
    );

    let topo = m.wrist_topology();
    for (q, j5) in j5_cases() {
        let faces = classify_singular_faces_for(topo, &q, None, SINGULAR_TOL_DEG);
        if j5 == 0.0 {
            assert!(
                faces.contains(&SingularFace::WristPoleZero),
                "球腕 J5=0 必须报 WristPoleZero：{faces:?}"
            );
        } else if j5 == 180.0 {
            assert!(
                faces.contains(&SingularFace::WristPolePi),
                "球腕 J5=180 必须报 WristPolePi：{faces:?}"
            );
        } else {
            assert!(faces.is_empty(), "J5=45 不是腕部奇异：{faces:?}");
        }
        // 耦合组：球腕仍是 [J4, J6]
        for f in &faces {
            assert_eq!(
                f.coupled_joints_for(topo),
                Some([3, 5]),
                "球腕的腕部面仍耦合 [J4, J6]：{f:?}"
            );
        }
    }
}

/// 共轴的两根轴如果 `neg_direction` 相反（局部 Z 方向相反），抵消条件从
/// `q[i]+δ, q[j]-δ` 变成 `q[i]+δ, q[j]+δ`；检测不能只试前一种符号。
#[test]
fn spherical_fixture_with_opposite_axis_direction_still_reports_j4_j6() {
    // 情形一：`neg_direction` 相反。
    let mut flipped = load(SPHERICAL);
    let axis6 = flipped
        .links
        .iter()
        .position(|l| l.name == "Axis6")
        .unwrap();
    flipped.links[axis6].neg_direction = true;
    let groups = KinematicModel::indistinguishable_joint_groups(&flipped);
    assert_eq!(
        groups,
        vec![vec![3usize, 5usize]],
        "neg_direction 相反时 J4/J6 仍是同一条线，必须报 [3,5]：{groups:?}"
    );

    // 情形二：局部 Z 方向反过来（零位姿态 Rz 90° → −90°），位置不变、轴向相反。
    let mut reversed = load(SPHERICAL);
    let axis6 = reversed
        .links
        .iter()
        .position(|l| l.name == "Axis6")
        .unwrap();
    reversed.links[axis6].to_zero[0].rz = -90.0;
    let groups = KinematicModel::indistinguishable_joint_groups(&reversed);
    assert_eq!(
        groups,
        vec![vec![3usize, 5usize]],
        "局部 Z 反向时 J4/J6 仍是同一条线，必须报 [3,5]：{groups:?}"
    );
}

/// 球腕零位若 J4/J6 互相垂直（三条轴仍交于腕心），要到 J5=±90° 才共线；
/// 只在零位试一次会漏判，检测必须覆盖 J5=±90° 参考姿态。
#[test]
fn spherical_wrist_with_perpendicular_zero_axes_is_detected_at_j5_90() {
    let mut m = load(SPHERICAL);
    let axis6 = m.links.iter().position(|l| l.name == "Axis6").unwrap();
    // Axis6 零位不再带 Rx/Rz：局部 Z 指向 +Z，与 J4 的 +X 在零位互相垂直。
    m.links[axis6].to_zero = vec![PxyzRxyz {
        px: 600.0,
        py: 150.0,
        pz: 250.0,
        ..PxyzRxyz::default()
    }];
    let d = m.wrist_axis_spread_mm().expect("6 轴机型必须有腕部三轴");
    assert!(d <= WRIST_OFFSET_TOL_MM, "三轴仍交于腕心，d_wrist={d}");
    assert_eq!(m.wrist_topology(), Some(WristTopology::SphericalWrist));
    let groups = KinematicModel::indistinguishable_joint_groups(&m);
    assert_eq!(
        groups,
        vec![vec![3usize, 5usize]],
        "零位不共线、J5=±90° 共线的球腕必须被检出：{groups:?}"
    );
}

/// K2 的关键断言：offset 腕上 `J5=0` **不许**报腕部极点奇异（门控有牙的那一条）。
#[test]
fn offset_fixture_reports_no_wrist_pole_at_j5_zero() {
    let m = load(OFFSET);
    let d = m.wrist_axis_spread_mm().expect("6 轴机型必须有腕部三轴");
    assert!(
        (d - 150.0).abs() < 1e-6,
        "J4/J6 平行且侧偏 150mm ⇒ d_wrist 应为 150，实测 {d} mm"
    );
    assert_eq!(m.wrist_topology(), Some(WristTopology::OffsetWrist));

    // 非球腕 ⇒ J4/J6 不共线 ⇒ 机器**没有**自带的那组歧义
    let groups = KinematicModel::indistinguishable_joint_groups(&m);
    assert!(
        groups.is_empty(),
        "offset 腕不该报位姿分辨不出的关节组：{groups:?}"
    );

    let topo = m.wrist_topology();
    // J5=0 与 J5=180 都不许报腕部面（两行判据都靠「J4/J6 共线」这句前提）
    for j5 in [0.0, 180.0, 179.8] {
        let q = [0.0, 30.0, 20.0, 10.0, j5, 40.0];
        let faces = classify_singular_faces_for(topo, &q, None, SINGULAR_TOL_DEG);
        assert!(
            !has_wrist_pole(&faces),
            "offset 腕 J5={j5} 不许报腕部极点：{faces:?}"
        );
        for f in &faces {
            assert_eq!(
                f.coupled_joints_for(topo),
                None,
                "非球腕不许套 [3,5]：{f:?}"
            );
        }
    }

    // 对照：同一个姿态在**球形腕口径**下确实会报 ⇒ 门控真的改变了行为，而不是断言没牙
    let q0 = [0.0, 30.0, 20.0, 10.0, 0.0, 40.0];
    assert!(
        classify_singular_faces(&q0, None, SINGULAR_TOL_DEG).contains(&SingularFace::WristPoleZero),
        "球形腕默认口径（wrist=None）在 J5=0 仍报极点"
    );

    // 肘部面与拓扑无关：门控只关腕部，不能顺手把关掉的肘部也吞了
    let faces = classify_singular_faces_for(topo, &q0, Some(0.1), SINGULAR_TOL_DEG);
    assert!(
        faces.contains(&SingularFace::ElbowExtended),
        "offset 腕的肘部奇异判据不变：{faces:?}"
    );
    assert!(!has_wrist_pole(&faces), "{faces:?}");
}

/// 真库机型拓扑（`#[ignore]`，厂商 def 不入库）。
///
/// 判据（K3 落库）：`R2000iC_210F` / `M-900iB_330L` ⇒ 球形腕（J4/J6 共线）；
/// `CRX-5iA` / `CRX-10iA` / `CRX-10iA_L` / `CRX-20iA_L` / `CRX-25iA` ⇒ offset 腕。
///
/// 没有 `RGX_ROBOT_LIB` => 打印跳过，不算失败（数据政策：真源不在仓库里）。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn real_library_wrist_topology() {
    if std::env::var("RGX_ROBOT_LIB").is_err() {
        eprintln!("skip: 没设 RGX_ROBOT_LIB");
        return;
    }
    let cases = [
        ("R2000iC_210F", WristTopology::SphericalWrist),
        ("M-900iB_330L", WristTopology::SphericalWrist),
        ("CRX-5iA", WristTopology::OffsetWrist),
        ("CRX-10iA", WristTopology::OffsetWrist),
        ("CRX-10iA_L", WristTopology::OffsetWrist),
        ("CRX-20iA_L", WristTopology::OffsetWrist),
        ("CRX-25iA", WristTopology::OffsetWrist),
    ];
    let mut failures = Vec::new();
    for (name, want) in cases {
        let m = load_robot_def(name).expect("真库 def 必须能解析");
        let d = m.wrist_axis_spread_mm();
        let got = m.wrist_topology();
        // 同一台真机模型上直接验门控：offset 腕 J5=0 不许报腕部极点，球腕必须报
        let q0 = [0.0, 30.0, 20.0, 10.0, 0.0, 40.0];
        let faces = classify_singular_faces_for(got, &q0, None, SINGULAR_TOL_DEG);
        let pole = has_wrist_pole(&faces);
        eprintln!("{name}: d_wrist={d:?} mm topology={got:?} J5=0 faces={faces:?}");
        if got != Some(want) {
            failures.push(format!(
                "{name}: want {want:?}, got {got:?} (d_wrist={d:?} mm)"
            ));
        }
        let pole_ok = match want {
            WristTopology::OffsetWrist => !pole,
            WristTopology::SphericalWrist => pole,
        };
        if !pole_ok {
            failures.push(format!("{name}: J5=0 面的判定与 {want:?} 不符：{faces:?}"));
        }
    }
    assert!(failures.is_empty(), "腕部拓扑判错：{failures:?}");
}
