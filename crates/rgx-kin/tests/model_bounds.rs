//! def XML 数值边界：非有限数（NaN/±Inf/溢出）必须 Err，JointFrame 偏移坏数不得
//! `unwrap_or(0.0)` 静默归零。
//!
//! 夹具全部是仓库自带合成 XML（`tests/fixtures/synth6-3d.def`、`wrist_*`）或本文件
//! 内联合成片段；不读厂商真源、不连控制器。

use rgx_kin::fk::forward;
use rgx_kin::model::{
    ModelError, ParallelLink, PxyzRxyz, parse_robot_def, parse_robot_def_with_variant,
};
use rgx_kin::pose;

const SYNTH6: &str = include_str!("../../../tests/fixtures/synth6-3d.def");
const WRIST_OFFSET: &str = include_str!("../../../tests/fixtures/wrist_offset-3d.def");
const WRIST_SPHERICAL: &str = include_str!("../../../tests/fixtures/wrist_spherical-3d.def");

/// synth6 的四个可替换属性目标 + 一个合法 ParallelLink。
///
/// - `Pz`/`Px`/`Rx` 取自 synth6 既有字段；
/// - `Rz` 给 Axis2 补一个 `Rz="0"`（synth6 原件无 Rz）；
/// - `OffsetAngle` 给 Axis3 补一个 `ParallelLink OffsetAngle="0"`。
fn base_fixture() -> String {
    SYNTH6
        .replace(
            r#"<PxyzRxyzDegree Pz="250" Ry="90" />"#,
            r#"<PxyzRxyzDegree Pz="250" Ry="90" Rz="0" />"#,
        )
        .replace(
            r#"<PxyzRxyzToZeroMul><PxyzRxyzDegree Px="300" Pz="250" Rx="-90" /></PxyzRxyzToZeroMul>"#,
            r#"<PxyzRxyzToZeroMul><PxyzRxyzDegree Px="300" Pz="250" Rx="-90" /></PxyzRxyzToZeroMul><ParallelLink JointAxisIndex="1" NegDirection="False" OffsetAngle="0" />"#,
        )
}

fn replace_first(xml: &str, from: &str, to: &str) -> String {
    assert!(xml.contains(from), "fixture 缺少待替换片段：{from}");
    xml.replacen(from, to, 1)
}

fn attr_targets() -> [(&'static str, &'static str, &'static str); 5] {
    [
        ("Pz", r#"Pz="250""#, "Pz"),
        ("Px", r#"Px="300""#, "Px"),
        ("Rx", r#"Rx="-90""#, "Rx"),
        ("Rz", r#"Rz="0""#, "Rz"),
        ("OffsetAngle", r#"OffsetAngle="0""#, "OffsetAngle"),
    ]
}

fn bad_tokens() -> [&'static str; 7] {
    ["NaN", "nan", "inf", "+inf", "-inf", "1e999", "-1e999"]
}

/// PxyzRxyz 各分量与 ParallelLink OffsetAngle 的非有限值都必须 Err，
/// 错误需含属性名、坏值、`non-finite`，且不得返回模型。
#[test]
fn non_finite_attributes_are_rejected_across_link_numbers() {
    let base = base_fixture();
    for (label, from, attr) in attr_targets() {
        for bad in bad_tokens() {
            let xml = replace_first(&base, from, &format!(r#"{label}="{bad}""#));
            let err = parse_robot_def(&xml)
                .map(|_| ())
                .expect_err(&format!("{label}=\"{bad}\" 必须 Err，不得返回模型"));

            match &err {
                ModelError::NonFiniteNumber {
                    element,
                    attr: got_attr,
                    value,
                } => {
                    assert_eq!(got_attr, attr, "{label}: {err}");
                    assert_eq!(value, bad, "{label}: {err}");
                    assert!(!element.is_empty(), "错误需带元素名：{err}");
                }
                other => panic!("{label}=\"{bad}\" 必须是 NonFiniteNumber，实得 {other:?}"),
            }
            let msg = err.to_string();
            assert!(msg.contains("non-finite"), "{label}=\"{bad}\": {msg}");
            assert!(msg.contains(attr), "{label}=\"{bad}\": {msg}");
            assert!(msg.contains(bad), "{label}=\"{bad}\": {msg}");
        }
    }
}

/// 正控：合法负数、小数、0、450 仍正常解析并保留字段。
#[test]
fn finite_attributes_keep_parsing() {
    let base = base_fixture();
    for good in ["-180", "0.5", "0", "450"] {
        let xml = replace_first(&base, r#"Pz="250""#, &format!(r#"Pz="{good}""#));
        let model = parse_robot_def(&xml).unwrap_or_else(|e| panic!("Pz=\"{good}\" 应合法：{e}"));
        let first_axis = model
            .links
            .iter()
            .find(|l| l.name == "Axis1")
            .expect("Axis1");
        let expected: f64 = good.parse().unwrap();
        assert_eq!(first_axis.to_zero[0].pz, expected);
    }

    let model = parse_robot_def(&base).expect("base fixture 必须合法");
    let parallel = model
        .links
        .iter()
        .find_map(|l| l.parallel_link)
        .expect("ParallelLink");
    assert_eq!(
        parallel,
        ParallelLink {
            joint_axis_index: 1,
            neg_direction: false,
            offset_angle_deg: 0.0,
        }
    );
}

fn with_work_envelope(body: &str) -> String {
    base_fixture().replace(
        "</RobotUnit>",
        &format!("<WorkEnvelope ArmStyle=\"Regular6Axis\">{body}</WorkEnvelope></RobotUnit>"),
    )
}

fn with_lower_arm_offset(attrs: &str) -> String {
    with_work_envelope(&format!(
        r#"<JointFrame Name="LowerArmOffset"><PxyzRxyzDegree {attrs} /></JointFrame>"#
    ))
}

/// JointFrame LowerArmOffset 合法偏移正控：`Px="1050"` ⇒ Some([1050, 0, 0])。
#[test]
fn joint_frame_offset_valid_value_is_kept() {
    let model = parse_robot_def(&with_lower_arm_offset(r#"Px="1050""#))
        .expect("合法 LowerArmOffset 必须解析成功");
    assert_eq!(model.parallel_crank, Some([1050.0, 0.0, 0.0]));

    let model = parse_robot_def(&with_lower_arm_offset(r#"Px="1050" Py="20.5" Pz="-3""#))
        .expect("合法 Px/Py/Pz 必须解析成功");
    assert_eq!(model.parallel_crank, Some([1050.0, 20.5, -3.0]));
}

/// JointFrame 偏移坏字符串/非有限值必须 Err，不再静默当 0 或返回空偏移。
#[test]
fn joint_frame_offset_bad_numbers_are_errors() {
    let err = parse_robot_def(&with_lower_arm_offset(r#"Px="bad""#))
        .map(|_| ())
        .expect_err("Px=\"bad\" 必须 Err");
    match &err {
        ModelError::BadNumber {
            element,
            attr,
            value,
        } => {
            assert_eq!(element, "PxyzRxyzDegree");
            assert_eq!(attr, "Px");
            assert_eq!(value, "bad");
        }
        other => panic!("实得 {other:?}"),
    }
    let msg = err.to_string();
    assert!(
        msg.contains("PxyzRxyzDegree") && msg.contains("Px") && msg.contains("bad"),
        "{msg}"
    );
}

/// 非有限 JointFrame 偏移错误的逐项检查（与上一条分开，避免把 Result 写反）。
#[test]
fn joint_frame_offset_non_finite_values_are_errors() {
    for (attrs, attr, bad) in [
        (r#"Px="NaN""#, "Px", "NaN"),
        (r#"Py="inf""#, "Py", "inf"),
        (r#"Pz="1e999""#, "Pz", "1e999"),
        (r#"Px="-1e999""#, "Px", "-1e999"),
    ] {
        let err = parse_robot_def(&with_lower_arm_offset(attrs))
            .map(|_| ())
            .expect_err(&format!("{attrs} 必须 Err"));
        match &err {
            ModelError::NonFiniteNumber {
                element,
                attr: got_attr,
                value,
            } => {
                assert_eq!(element, "PxyzRxyzDegree");
                assert_eq!(got_attr, attr);
                assert_eq!(value, bad);
            }
            other => panic!("{attrs} 必须是 NonFiniteNumber，实得 {other:?}"),
        }
        let msg = err.to_string();
        assert!(msg.contains("non-finite"), "{attrs}: {msg}");
        assert!(
            msg.contains("PxyzRxyzDegree") && msg.contains(attr) && msg.contains(bad),
            "{attrs}: {msg}"
        );
    }
}

/// 缺失可选结构仍兼容 Ok + parallel_crank None。
#[test]
fn missing_optional_joint_frame_structures_stay_none() {
    let no_env = parse_robot_def(&base_fixture()).expect("无 WorkEnvelope 仍可解析");
    assert_eq!(no_env.parallel_crank, None);

    let empty_env = parse_robot_def(&with_work_envelope("")).expect("空 WorkEnvelope 仍可解析");
    assert_eq!(empty_env.parallel_crank, None);

    let other_frame = parse_robot_def(&with_work_envelope(
        r#"<JointFrame Name="UpperArmOffset"><PxyzRxyzDegree Px="1965" Pz="200" /></JointFrame>"#,
    ))
    .expect("非目标 JointFrame 仍可解析");
    assert_eq!(other_frame.parallel_crank, None);

    let no_degree = parse_robot_def(&with_work_envelope(
        r#"<JointFrame Name="LowerArmOffset"></JointFrame>"#,
    ))
    .expect("缺 PxyzRxyzDegree 仍可解析");
    assert_eq!(no_degree.parallel_crank, None);
}

const MULTI_GEOMETRY_BAD_PZ: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile CadFileName="A-3d.csb" Name="MARKER A">
    <RobotUnit><DhParameter ArmType="0" /></RobotUnit>
  </RobotCadFile>
  <RobotCadFile CadFileName="B-3d.csb" Name="GEOM B">
    <RobotUnit>
      <UnitLink Name="Axis1" CadUnitIndex="1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="NaN" /></PxyzRxyzToZeroMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 多变体里唯一几何候选数值坏了：不得静默返回坏链，必须 NoUsableVariant 且列明错误。
#[test]
fn multi_variant_unique_geometry_with_bad_number_is_no_usable_variant() {
    let err = parse_robot_def(MULTI_GEOMETRY_BAD_PZ)
        .map(|_| ())
        .expect_err("唯一几何候选含 NaN 不得返回模型");
    match &err {
        ModelError::NoUsableVariant { candidates } => {
            assert_eq!(candidates.len(), 2, "{candidates:?}");
            assert!(candidates[0].starts_with("#1 <MARKER A>"), "{candidates:?}");
            assert!(candidates[1].starts_with("#2 <GEOM B>"), "{candidates:?}");
            assert!(
                candidates[1].contains("non-finite") && candidates[1].contains("Pz"),
                "候选拒绝原因需保留坏数值错误：{candidates:?}"
            );
        }
        other => panic!("必须是 NoUsableVariant，实得 {other:?}"),
    }
    assert!(err.to_string().contains("GEOM B"), "{err}");
}

const MULTI_FIRST_BAD_SECOND_GOOD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile CadFileName="A-3d.csb" Name="BAD GEOM A">
    <RobotUnit>
      <UnitLink Name="Axis1" PxyzRxyzIndex="5" JointAxisIndex="0">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="1e999" /></PxyzRxyzToZeroMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
  <RobotCadFile CadFileName="B-3d.csb" Name="GOOD GEOM B">
    <RobotUnit>
      <UnitLink Name="Axis1" PxyzRxyzIndex="5" JointAxisIndex="0">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="600" /></PxyzRxyzToZeroMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 保持既有候选拒绝规则：前一个候选数值坏 ⇒ 记进 skipped，继续选下一个可几何候选。
#[test]
fn multi_variant_bad_candidate_is_skipped_with_reason() {
    let parsed = parse_robot_def_with_variant(MULTI_FIRST_BAD_SECOND_GOOD)
        .expect("第二个候选合法，仍应按既有规则选中");
    assert_eq!(parsed.model.name, "GOOD GEOM B");
    assert_eq!(parsed.model.links[0].to_zero[0].pz, 600.0);
    let v = parsed.variant.as_ref().expect("多候选需带变体信息");
    assert_eq!(v.index, 2);
    assert_eq!(v.total, 2);
    assert_eq!(v.skipped.len(), 1);
    assert!(
        v.skipped[0].contains("non-finite")
            && v.skipped[0].contains("Pz")
            && v.skipped[0].contains("1e999"),
        "跳过原因需含坏数值：{:?}",
        v.skipped
    );
}

fn assert_finite_pose(m: &[[f64; 4]; 4], what: &str) {
    for row in m {
        for v in row {
            assert!(v.is_finite(), "{what} 含非有限值：{m:?}");
        }
    }
}

/// 合法合成 fixture 的模型/零位/FK 字段与数值不被本改动污染。
#[test]
fn legal_synthetic_fixtures_stay_finite_and_unchanged() {
    let m6 = parse_robot_def(SYNTH6).expect("synth6 必须解析");
    assert_eq!(m6.joint_count(), 6);
    assert_eq!(m6.links.len(), 8);
    assert_eq!(
        m6.links[1].to_zero,
        vec![PxyzRxyz {
            pz: 250.0,
            ..Default::default()
        }]
    );
    assert_eq!(
        m6.links[2].to_zero,
        vec![PxyzRxyz {
            pz: 250.0,
            ry: 90.0,
            ..Default::default()
        }]
    );
    assert_eq!(m6.parallel_crank, None);
    for l in &m6.links {
        let zp = l.zero_placement();
        assert_finite_pose(&zp, &format!("synth6 {} zero_placement", l.name));
        for t in pose::translation(&zp) {
            assert!(t.is_finite());
        }
    }
    let chain = forward(&m6, &[0.0; 6]).expect("synth6 forward 必须成功");
    for v in chain.tcp_position() {
        assert!(
            v.is_finite(),
            "synth6 tcp 非有限：{:?}",
            chain.tcp_position()
        );
    }

    for (name, xml) in [
        ("wrist_offset", WRIST_OFFSET),
        ("wrist_spherical", WRIST_SPHERICAL),
    ] {
        let m = parse_robot_def(xml).unwrap_or_else(|e| panic!("{name} 必须解析：{e}"));
        assert_eq!(m.joint_count(), 6, "{name}");
        for l in &m.links {
            assert_finite_pose(&l.zero_placement(), &format!("{name} {}", l.name));
        }
        let chain = forward(&m, &[0.0; 6]).unwrap_or_else(|e| panic!("{name} forward：{e}"));
        for v in chain.tcp_position() {
            assert!(v.is_finite(), "{name} tcp 非有限");
        }
    }
}
