//! 多变体 `*-3d.def` 的**选择规则**（`P-700iA-15P` 类型，2026-12-09 实测）。
//!
//! 背景：`P-700iA-15P-3d.def` 一个文件里导出 **5 个 `<RobotCadFile>`**——
//! 前 4 个只有 `<DhParameter .../>` 变体标记（`ArmType=0/16` × `ArmPrefer=Right/LeftOffset`），
//! `<RobotUnit>` 里**没有 `<UnitLink>`**；只有最后一个（`ArmStyle="Regular6Axis"`）有几何。
//! 旧解析器只看第一个 ⇒ 报「no `<UnitLink>` found」，把「选错变体」误报成「缺数据」。
//!
//! 判据：`parse_robot_def` 必须按文档顺序取**第一个能建出关节链**的候选，并把这个选择
//! （含被跳过的候选与原因）暴露在 `RobotModel::variant` 上；一个都建不出时错误必须
//! **逐条列出候选**，而不是只说一句 no `<UnitLink>`。
//!
//! 夹具是**合成** def（数值自造，无厂商数据）；真库用例 `#[ignore]`。

use rgx_kin::fk::KinematicModel;
use rgx_kin::model::{ModelError, parse_robot_def, parse_robot_def_with_variant};

/// 三个候选：前两个只有 DH 变体标记（没有几何），第三个才是带 6 关节几何的变体。
const MULTI_VARIANT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <General><DesignTime TraceTreeOn="False" /></General>
  <RobotCadFile CadFileName="SYNTH_RH-3d.csb" Name="SYNTH Righty Arm Right Offset" Description="marker only">
    <RobotUnit>
      <DhParameter UseDhForTool="False" IgnoreDhSetter="False" ArmType="0" ArmPrefer="RightOffset" KinematicCode="182" />
    </RobotUnit>
  </RobotCadFile>
  <RobotCadFile CadFileName="SYNTH_LH-3d.csb" Name="SYNTH Lefty Arm Left Offset" Description="marker only">
    <RobotUnit>
      <DhParameter UseDhForTool="False" IgnoreDhSetter="False" ArmType="16" ArmPrefer="LeftOffset" KinematicCode="181" />
    </RobotUnit>
  </RobotCadFile>
  <RobotCadFile CadFileName="SYNTH_RH-3d.csb" Name="SYNTH Geometry Variant" Description="real geometry">
    <RobotUnit>
      <UnitLink Name="LinkBase" CadUnitIndex="0" PxyzRxyzIndex="-1" JointAxisIndex="-1" NegDirection="False">
        <PxyzRxyzByPreMul><PxyzRxyzDegree Pz="0" /></PxyzRxyzByPreMul>
      </UnitLink>
      <UnitLink Name="Axis1" CadUnitIndex="1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="600" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" CadUnitIndex="2" PxyzRxyzIndex="5" JointAxisIndex="1" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="300" Pz="600" Rx="180" Ry="-90" Rz="-90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis3" CadUnitIndex="3" PxyzRxyzIndex="5" JointAxisIndex="2" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="300" Pz="1700" Rx="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis4" CadUnitIndex="4" PxyzRxyzIndex="5" JointAxisIndex="3" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2200" Pz="1700" Rx="90" Rz="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis5" CadUnitIndex="5" PxyzRxyzIndex="5" JointAxisIndex="4" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2400" Pz="1700" Rx="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis6" CadUnitIndex="6" PxyzRxyzIndex="5" JointAxisIndex="5" NegDirection="True">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="2400" Pz="1700" Rx="90" Rz="90" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" CadUnitIndex="-1" PxyzRxyzIndex="-1" JointAxisIndex="-1" NegDirection="False">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="2500" Pz="1700" /></PxyzRxyzByPostMul>
      </UnitLink>
      <DhParameter UseDhForTool="True" IgnoreDhSetter="False" ArmType="2" ArmPrefer="RightOffset" />
      <WorkEnvelope ArmStyle="Regular6Axis"></WorkEnvelope>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 两个候选**都没有几何**（模拟「只导出 DH 标记」的文件）。
const MULTI_VARIANT_NO_GEOMETRY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile CadFileName="A-3d.csb" Name="VARIANT A">
    <RobotUnit>
      <DhParameter ArmType="0" ArmPrefer="RightOffset" KinematicCode="182" />
    </RobotUnit>
  </RobotCadFile>
  <RobotCadFile CadFileName="B-3d.csb" Name="VARIANT B">
    <RobotUnit>
      <DhParameter ArmType="16" ArmPrefer="LeftOffset" KinematicCode="181" />
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 单候选、无几何 ⇒ 保留旧语义（`NoLinks`），不让新分支改变既有调用方的判据。
const SINGLE_NO_GEOMETRY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile CadFileName="C-3d.csb" Name="VARIANT C">
    <RobotUnit>
      <DhParameter ArmType="0" ArmPrefer="RightOffset" KinematicCode="182" />
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 单候选、**有**几何（绝大多数机型的形态）。
const SINGLE_WITH_GEOMETRY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile CadFileName="S-3d.csb" Name="SINGLE VARIANT">
    <RobotUnit>
      <UnitLink Name="Axis1" CadUnitIndex="1" PxyzRxyzIndex="5" JointAxisIndex="0" NegDirection="False">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Pz="600" /></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" CadUnitIndex="-1" PxyzRxyzIndex="-1" JointAxisIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Pz="900" /></PxyzRxyzByPostMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>
"#;

/// 关键判据：必须跳过前两个「只有标记」的候选，选第 3 个带几何的，并把选择写进 `variant`。
#[test]
fn picks_the_first_candidate_that_has_geometry() {
    let parsed = parse_robot_def_with_variant(MULTI_VARIANT).expect("多变体合成夹具必须能解析");
    let m = &parsed.model;
    assert_eq!(m.name, "SYNTH Geometry Variant");
    assert_eq!(KinematicModel::joint_count(m), 6);
    assert!(!m.has_parallel_link(), "这个变体没有四杆耦合");
    assert!(m.links.iter().any(|l| l.name == "FacePlate"));

    let v = parsed
        .variant
        .as_ref()
        .expect("多候选 def 必须带变体选择结果");
    assert_eq!(v.index, 3, "选中的是第 3 个候选：{v:?}");
    assert_eq!(v.total, 3, "{v:?}");
    assert_eq!(
        v.skipped.len(),
        2,
        "前两个候选必须逐条记下被跳过的原因：{v:?}"
    );
    for (i, note) in v.skipped.iter().enumerate() {
        assert!(
            note.starts_with(&format!("#{} <", i + 1)),
            "跳过原因必须带候选序号：{note}"
        );
        assert!(
            note.contains("no <UnitLink>"),
            "跳过原因必须说清是「没有 UnitLink」：{note}"
        );
    }
    assert_eq!(v.to_string(), "SYNTH Geometry Variant (3/3)");
}

/// 单变体 def（绝大多数机型）⇒ `variant = None`，既有口径不变。
#[test]
fn a_single_variant_def_has_no_variant_note() {
    let parsed = parse_robot_def_with_variant(SINGLE_WITH_GEOMETRY).expect("单候选必须能解析");
    assert_eq!(parsed.model.name, "SINGLE VARIANT");
    assert_eq!(KinematicModel::joint_count(&parsed.model), 1);
    assert!(parsed.variant.is_none(), "单变体 def 不该带变体说明");
}

/// 一个候选都没有几何 ⇒ 错误必须**列出每个候选**，不许只说一句 no `<UnitLink>`。
#[test]
fn no_usable_variant_lists_every_candidate() {
    let err = parse_robot_def(MULTI_VARIANT_NO_GEOMETRY).expect_err("两个候选都没几何");
    match &err {
        ModelError::NoUsableVariant { candidates } => {
            assert_eq!(candidates.len(), 2, "{candidates:?}");
            assert!(
                candidates[0].starts_with("#1 <VARIANT A>"),
                "{candidates:?}"
            );
            assert!(
                candidates[1].starts_with("#2 <VARIANT B>"),
                "{candidates:?}"
            );
        }
        other => panic!("必须是 NoUsableVariant，实得 {other:?}"),
    }
    let msg = err.to_string();
    assert!(
        msg.contains("VARIANT A") && msg.contains("VARIANT B"),
        "{msg}"
    );
    assert!(msg.contains("no <UnitLink>"), "{msg}");
}

/// 单候选无几何 ⇒ 旧错误不变（既有测试与调用方依赖这条语义）。
#[test]
fn a_single_candidate_still_reports_the_old_error() {
    assert_eq!(
        parse_robot_def(SINGLE_NO_GEOMETRY).expect_err("单候选没几何"),
        ModelError::NoLinks
    );
}

/// 真库用例（`#[ignore]`，厂商 def 不入库）：`P-700iA-15P` 必须选中带几何的那个变体。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn real_p700ia_15p_picks_the_variant_with_geometry() {
    if std::env::var("RGX_ROBOT_LIB").is_err() {
        eprintln!("skip: 没设 RGX_ROBOT_LIB");
        return;
    }
    let parsed =
        rgx_kin::model::load_robot_def_with_variant("P-700iA-15P").expect("真库 def 必须能解析");
    let m = &parsed.model;
    let v = parsed.variant.as_ref().expect("这个 def 有 5 个候选");
    eprintln!(
        "P-700iA-15P: name={} variant={:?} joints={} links={}",
        m.name,
        v.to_string(),
        KinematicModel::joint_count(m),
        m.links.len()
    );
    assert_eq!(v.index, 5, "带几何的是第 5 个候选：{v:?}");
    assert_eq!(v.total, 5, "{v:?}");
    assert_eq!(v.skipped.len(), 4, "前 4 个只有 DH 标记：{v:?}");
    assert_eq!(v.to_string(), "P-700iA-New Righty Arm Right Offset (5/5)");
    assert_eq!(KinematicModel::joint_count(m), 6, "必须建成 6 轴");
}
