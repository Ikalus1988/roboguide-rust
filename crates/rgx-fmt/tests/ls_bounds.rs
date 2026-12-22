//! #186 `.ls` 读面边界：位置块与 DB 距离拒绝非有限值（`1e999` → inf/NaN）。
//!
//! 反假绿要点：每个非法块都必须 `pos_blocks_seen == 1 && positions.len() == 0`
//! （`positions_lost == 1` 可审计），且合法正控仍精确解析、关节块不受误伤。

use rgx_fmt::ls::{LsFile, MotionOption, StatementKind};

fn pos_doc(blocks: &str) -> String {
    format!("/PROG BOUNDS\n/MN\n: J P[1] 100% FINE ;\n/POS\n{blocks}/END\n")
}

fn cart_block(fields: &str) -> String {
    format!("P[1]{{\n   GP1:\n\tUF : 1, UT : 1, CONFIG : 'N U T, 0, 0, 0',\n\t{fields}\n}};\n")
}

fn assert_block_rejected(fields: &str) {
    let src = pos_doc(&cart_block(fields));
    let f = LsFile::parse(&src).expect("坏 .ls 仍应解析成功（只丢位置记录）");
    assert_eq!(f.pos_blocks_seen, 1, "seen 必须计 1：{fields}");
    assert_eq!(
        f.positions.len(),
        0,
        "非有限/解析失败块不得进入 positions：{fields}"
    );
    assert_eq!(
        f.pos_blocks_seen - f.positions.len(),
        1,
        "positions_lost 必须可审计：{fields}"
    );
    for p in &f.positions {
        for v in p.xyzwpr.into_iter().flatten() {
            assert!(v.is_finite(), "positions 含非有限 xyzwpr {v}: {fields}");
        }
        if let Some(e1) = p.e1 {
            assert!(e1.is_finite(), "positions 含非有限 e1 {e1}: {fields}");
        }
    }
}

fn replace_field(fields: &str, key: &str, value: &str) -> String {
    let marker = format!("{key} =");
    let (at, marker_len) = fields
        .find(&marker)
        .map(|at| (at, marker.len()))
        .or_else(|| {
            let compact = format!("{key}=");
            fields.find(&compact).map(|at| (at, compact.len()))
        })
        .unwrap_or_else(|| panic!("找不到字段 {key}"));
    let val_start = at + marker_len;
    let rest = &fields[val_start..];
    let unit_at = rest
        .find("mm")
        .or_else(|| rest.find("deg"))
        .unwrap_or(rest.len());
    format!(
        "{} {} {}",
        &fields[..val_start],
        value,
        &fields[val_start + unit_at..]
    )
}

#[test]
fn cartesian_block_rejects_every_non_finite_component() {
    let base = "X = 1 mm, Y = 2 mm, Z = 3 mm, W = 4 deg, P = 5 deg, R = 6 deg, E1 = 7 mm";
    // 正控：基准块可解析且值精确。
    let ok = LsFile::parse(&pos_doc(&cart_block(base))).unwrap();
    assert_eq!(ok.pos_blocks_seen, 1);
    assert_eq!(ok.positions.len(), 1);
    assert_eq!(ok.positions[0].xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(ok.positions[0].e1, Some(7.0));

    for key in ["X", "Y", "Z", "W", "P", "R", "E1"] {
        for bad in ["1e999", "-1e999", "NaN"] {
            let fields = replace_field(base, key, bad);
            assert_block_rejected(&fields);
        }
    }
}

#[test]
fn issue_example_overflow_block_is_lost_not_inf() {
    let src = pos_doc("P[1]{\n GP1: X = 1e999 mm, Y=0, Z=0, W=0, P=0, R=0\n};\n");
    let f = LsFile::parse(&src).unwrap();
    assert_eq!(f.pos_blocks_seen, 1);
    assert_eq!(f.positions.len(), 0);
    assert_eq!(f.pos_blocks_seen - f.positions.len(), 1);
}

#[test]
fn joint_block_rejects_non_finite_joint_or_e1() {
    let base = "J1= 137.921 deg, J2= 15.155 deg, J3= 33.833 deg, J4= 23.049 deg, J5= -93.565 deg, J6= -17.638 deg, E1= 800.000 mm";
    let ok = LsFile::parse(&pos_doc(&cart_block(base))).unwrap();
    assert_eq!(ok.positions.len(), 1);
    assert_eq!(
        ok.positions[0].joints,
        Some([137.921, 15.155, 33.833, 23.049, -93.565, -17.638])
    );
    assert_eq!(ok.positions[0].e1, Some(800.0));

    for key in ["J1", "J2", "J3", "J4", "J5", "J6", "E1"] {
        let fields = replace_field(base, key, "1e999");
        assert_block_rejected(&fields);
    }
}

#[test]
fn malformed_component_present_rejects_whole_block() {
    // 字段在场但解析失败：整块拒绝，不落半有效 PosRecord。
    let fields = "X = 1 mm, Y = oops mm, Z = 3 mm, W = 4 deg, P = 5 deg, R = 6 deg";
    assert_block_rejected(fields);
    // BROKEN 块仍按 seen/len 语义可审计（不入 positions）。
    let f = LsFile::parse(&pos_doc("P[1]{\nBROKEN};\n")).unwrap();
    assert_eq!(f.pos_blocks_seen, 1);
    assert_eq!(f.positions.len(), 0);
}

#[test]
fn positive_controls_parse_exact() {
    let src = pos_doc(
        "P[1]{\n GP1:\n\tUF : 1, UT : 1, CONFIG : 'N U T, 0, 0, 0',\n\tX = 2414.108 mm, Y = -102.739 mm, Z = 0 mm, W = -0.0 deg, P = 1e-6 deg, R = 1e3 deg\n};\n",
    );
    let f = LsFile::parse(&src).unwrap();
    assert_eq!(f.pos_blocks_seen, 1);
    assert_eq!(f.positions.len(), 1);
    let x = f.positions[0].xyzwpr.unwrap();
    assert_eq!(x[0], 2414.108);
    assert_eq!(x[1], -102.739);
    assert_eq!(x[2], 0.0);
    assert_eq!(x[3], 0.0);
    assert!(x[3].is_sign_negative(), "-0.0 符号应保留");
    assert_eq!(x[4], 1e-6);
    assert_eq!(x[5], 1e3);
}

#[test]
fn db_non_finite_distance_is_not_typed() {
    fn parse_line(line: &str) -> LsFile {
        let src = format!("/PROG BOUNDS\n/MN\n{line}\n/POS\n/END\n");
        LsFile::parse(&src).unwrap()
    }
    let check = |line: &str| {
        let f = parse_line(line);
        let StatementKind::Motion(m) = &f.statements[0].kind else {
            panic!("运动语句应解析：{line}");
        };
        for opt in &m.options {
            if let MotionOption::Db(db) = opt {
                assert!(
                    db.distance_mm.is_finite(),
                    "DB 距离不得为 inf/NaN：{line} -> {:?}",
                    db.distance_mm
                );
            }
        }
        assert!(
            !m.options.iter().any(|o| matches!(o, MotionOption::Db(_))),
            "非有限 DB 不得 typed：{line} options={:?}",
            m.options
        );
        assert!(
            m.rest.contains("DB"),
            "DB 构造段应整体回退 rest：{}",
            m.rest
        );
    };
    // 极长纯数字溢出 f32 → inf：走 parse::<f32> 后的有限性守卫（Reject）。
    check(": L P[1] 500mm/sec FINE DB 99999999999999999999999999999999999999999999mm,CALL X ;");
    // 科学计数形不在 DB 形状内 ⇒ 同样不产 typed/inf，整体留 rest。
    check(": L P[1] 500mm/sec FINE DB 1e999mm,CALL X ;");

    // 合法正控保持 typed 且距离精确。
    let f = parse_line(": L P[1] 500mm/sec FINE DB 100.0mm,CALL A ;");
    let StatementKind::Motion(m) = &f.statements[0].kind else {
        panic!("运动语句应解析");
    };
    match m.options.as_slice() {
        [MotionOption::Db(db)] => {
            assert_eq!(db.distance_mm, 100.0);
            assert!(db.distance_mm.is_finite());
        }
        other => panic!("合法 DB 应 typed：{other:?}"),
    }
}

#[test]
fn roboguide_unassigned_placeholder_block_is_kept_not_lost() {
    // 真机形态（#260）：`********` 是 ROBOGUIDE 对未赋值/不可显示位置的规范占位符，
    // 字段在场但未赋值 ⇒ 记录必须保留、不发明坐标（不是解析失败整块丢弃）。
    let src = pos_doc(
        "P[1]{\n   GP1:\n\tUF : F, UT : F,\t\tCONFIG : 'N D B, 0, 0, 0',\n\tX = ********  mm,\tY = ********  mm,\tZ = ********  mm,\n\tW = ******** deg,\tP = ******** deg,\tR = ******** deg\n};\n",
    );
    let f = LsFile::parse(&src).expect("placeholder .ls should parse");
    assert_eq!(f.pos_blocks_seen, 1);
    assert_eq!(
        f.positions.len(),
        1,
        "placeholder block must stay in positions"
    );
    let r = &f.positions[0];
    assert_eq!(r.index, 1);
    assert_eq!(r.config, "N D B, 0, 0, 0");
    assert_eq!(r.xyzwpr, None, "must not invent coords");
    assert_eq!(r.joints, None);
    assert_eq!(r.e1, None);
    assert!(
        rgx_fmt::ls::crosscheck_positions(&f.positions, &f.positions).is_empty(),
        "identical placeholder records must not report missing positions"
    );
}

#[test]
fn placeholder_fields_in_joint_e1_and_mixed_blocks_are_unassigned() {
    // 关节块全 `********`：块保留、joints=None。
    let j = LsFile::parse(&pos_doc(&cart_block(
        "J1 = ******** deg, J2 = ******** deg, J3 = ******** deg, J4 = ******** deg, J5 = ******** deg, J6 = ******** deg",
    )))
    .unwrap();
    assert_eq!(j.pos_blocks_seen, 1);
    assert_eq!(j.positions.len(), 1);
    assert_eq!(j.positions[0].joints, None);
    assert_eq!(j.positions[0].xyzwpr, None);

    // 混合：一个分量未赋值 ⇒ 整组 xyzwpr=None（不保留其余数值的半有效组）。
    let mixed = LsFile::parse(&pos_doc(&cart_block(
        "X = ******** mm, Y = 2 mm, Z = 3 mm, W = 4 deg, P = 5 deg, R = 6 deg",
    )))
    .unwrap();
    assert_eq!(mixed.positions.len(), 1);
    assert_eq!(mixed.positions[0].xyzwpr, None);

    // E1 占位：位置数值仍有效，e1=None。
    let e1 = LsFile::parse(&pos_doc(&cart_block(
        "X = 1 mm, Y = 2 mm, Z = 3 mm, W = 4 deg, P = 5 deg, R = 6 deg, E1 = ******** mm",
    )))
    .unwrap();
    assert_eq!(e1.positions.len(), 1);
    assert_eq!(e1.positions[0].xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(e1.positions[0].e1, None);
}

#[test]
fn placeholder_does_not_mask_non_finite_or_garbage_fields() {
    for bad in ["1e999", "-1e999", "NaN", "inf", "oops", "********x"] {
        let fields =
            format!("X = ******** mm, Y = {bad} mm, Z = 3 mm, W = 4 deg, P = 5 deg, R = 6 deg");
        assert_block_rejected(&fields);
    }
}
