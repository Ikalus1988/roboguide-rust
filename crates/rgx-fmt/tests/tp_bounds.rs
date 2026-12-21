//! #192 `.tp` 二进制位置体非有限值边界：XYZ/WPR/E1/GP2 J1 的 NaN/±Inf 必拒。
//!
//! 口径：
//! - 仓内实测未示教哨兵是 `<40` 字节占位槽（仅索引）；`>=40` 位置体的
//!   XYZ/WPR/E1/GP2 J1 任一非有限 ⇒ `parse_pos_body` 拒绝，整文件
//!   `TpFile::parse` 返回带 `P[n]` + 字段 + non-finite 诊断的 `Err(InvalidFormat)`。
//! - 合法有限 40/44/≥52 GP2 正控与 `<40` 占位槽行为保持不变。
//! - `TpPosition::to_ls_record()` 防御性过滤：手工构造的非有限 `Some` 降为 `None`，
//!   保证导出 `PosRecord` 的 `xyzwpr/joints/e1` 若 `Some` 必全 finite。

use rgx_fmt::error::ParseErrorKind;
use rgx_fmt::ls::{LsFile, PosRecord};
use rgx_fmt::tp::{TpFile, TpPosition};

fn f32b(v: f32) -> [u8; 4] {
    v.to_be_bytes()
}

fn body_40(index: u16) -> Vec<u8> {
    let mut b = vec![0u8; 40];
    b[0..2].copy_from_slice(&index.to_be_bytes());
    b[2] = 0x01;
    b[8] = 0;
    b[9] = 1;
    let vals: [(f32, usize); 6] = [
        (465.0, 12),
        (0.0, 16),
        (365.0, 20),
        (180.0, 24),
        (-90.0, 28),
        (0.0, 32),
    ];
    for (v, off) in vals {
        b[off..off + 4].copy_from_slice(&f32b(v));
    }
    b[39] = 0x30; // N U T, 0, 0, 0
    b
}

fn body_44(index: u16) -> Vec<u8> {
    let mut b = body_40(index);
    b.resize(44, 0);
    b[40..44].copy_from_slice(&f32b(25.5)); // E1
    b.extend_from_slice(b"note\0");
    b
}

fn body_gp2(index: u16) -> Vec<u8> {
    let mut b = vec![0u8; 52];
    b[0..2].copy_from_slice(&index.to_be_bytes());
    b[2] = 0x03; // GP2/扩展形态
    b[8] = 1;
    b[9] = 1;
    for (v, off) in [(2.5f32, 12usize), (0.0, 16), (0.9, 20)] {
        b[off..off + 4].copy_from_slice(&f32b(v));
    }
    b[39] = 0x30;
    b[48..52].copy_from_slice(&f32b(139.723)); // GP2 J1
    b.extend_from_slice(b"TipChange\0");
    b
}

fn container(positions: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0x00, 0x00, 0x06, 0x00];
    let mut name = vec![0u8; 38];
    name[..8].copy_from_slice(b"TESTPROG");
    b.extend_from_slice(&name);
    // 段1：属性区（76B，0 条指令）
    b.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 76]);
    let mut attr = vec![0u8; 76];
    attr[..8].copy_from_slice(b"MNEDITOR");
    attr[32..36].copy_from_slice(&1_700_000_000u32.to_be_bytes());
    attr[36..40].copy_from_slice(&1_700_000_100u32.to_be_bytes());
    b.extend_from_slice(&attr);
    // 段2：0 条指令
    b.extend_from_slice(&[0xff, 0xff, 0x02]);
    // 段3：位置区
    b.extend_from_slice(&[0xff, 0xff, 0x03]);
    for pb in positions {
        b.extend_from_slice(&(pb.len() as u16).to_be_bytes());
        b.extend_from_slice(pb);
    }
    // 段4 + 结束
    b.extend_from_slice(&[0xff, 0xff, 0x04, 0x00, 0x00, 0xff, 0xff]);
    b
}

#[test]
fn non_finite_xyz_wpr_rejected_across_forms_and_values() {
    let labels = ["X", "Y", "Z", "W", "P", "R"];
    let forms = [
        ("40B", body_40(1)),
        ("44B", body_44(1)),
        ("GP2 52B", body_gp2(1)),
    ];
    for (form, base_body) in forms {
        for (axis, label) in labels.iter().enumerate() {
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let mut body = base_body.clone();
                let off = 12 + axis * 4;
                body[off..off + 4].copy_from_slice(&f32b(bad));
                let bytes = container(&[body]);
                let err = TpFile::parse(&bytes)
                    .map(|f| format!("{f:?}"))
                    .expect_err("non-finite XYZWPR 位置体必须被拒绝");
                assert_eq!(
                    err.kind(),
                    ParseErrorKind::InvalidFormat,
                    "{form} {label}: {err}"
                );
                assert!(err.contains("non-finite"), "{form} {label}: {err}");
                assert!(err.contains(label), "{form} {label}: {err}");
                assert!(err.contains("P[1]"), "{form} {label}: {err}");
            }
        }
    }
}

#[test]
fn non_finite_e1_and_gp2_j1_rejected() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut body = body_44(2);
        body[40..44].copy_from_slice(&f32b(bad));
        let err = TpFile::parse(&container(&[body]))
            .map(|f| format!("{f:?}"))
            .expect_err("non-finite E1 必须被拒绝");
        assert_eq!(err.kind(), ParseErrorKind::InvalidFormat, "{err}");
        assert!(err.contains("non-finite"), "{err}");
        assert!(err.contains("E1"), "{err}");
        assert!(err.contains("P[2]"), "{err}");
    }

    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut body = body_gp2(3);
        body[48..52].copy_from_slice(&f32b(bad));
        let err = TpFile::parse(&container(&[body]))
            .map(|f| format!("{f:?}"))
            .expect_err("non-finite GP2 J1 必须被拒绝");
        assert_eq!(err.kind(), ParseErrorKind::InvalidFormat, "{err}");
        assert!(err.contains("non-finite"), "{err}");
        assert!(err.contains("GP2 J1"), "{err}");
        assert!(err.contains("P[3]"), "{err}");
    }
}

#[test]
fn non_gp2_body_ignores_gp2_slot_bytes() {
    // 52B 但 body[2]!=0x03 ⇒ 非 GP2，48..52 不是已建模字段，不应误拒。
    let mut body = body_44(4);
    body.resize(52, 0);
    body[48..52].copy_from_slice(&f32b(f32::NAN));
    let f = TpFile::parse(&container(&[body])).expect("非 GP2 形态不应读 GP2 槽");
    assert_eq!(f.positions.len(), 1);
    assert_eq!(f.positions[0].gp2_j1, None);
    assert_eq!(f.positions[0].e1, Some(25.5));
}

#[test]
fn valid_finite_forms_and_short_placeholders_preserved() {
    let mut placeholder_30 = vec![0u8; 30];
    placeholder_30[0..2].copy_from_slice(&11u16.to_be_bytes());
    let placeholder_2 = 10u16.to_be_bytes().to_vec();

    let bytes = container(&[
        body_40(7),
        body_44(8),
        body_gp2(9),
        placeholder_2.clone(),
        placeholder_30.clone(),
    ]);
    let f = TpFile::parse(&bytes).expect("合法有限位置体与占位槽应可解析");
    assert_eq!(f.positions.len(), 5);

    // 40B：无 E1 槽 / 无注释
    let p40 = &f.positions[0];
    assert_eq!(p40.index, 7);
    assert_eq!(p40.uf, 0);
    assert_eq!(p40.ut, 1);
    assert_eq!(p40.config, "N U T, 0, 0, 0");
    assert_eq!(p40.xyzwpr, Some([465.0, 0.0, 365.0, 180.0, -90.0, 0.0]));
    assert_eq!(p40.e1, None);
    assert_eq!(p40.gp2_j1, None);
    assert!(p40.comment.is_empty());
    assert_eq!(p40.raw_body, body_40(7));
    let rec40 = p40.to_ls_record();
    assert_eq!(rec40.xyzwpr, p40.xyzwpr);
    assert_eq!(rec40.joints, None);
    assert_eq!(rec40.e1, None);

    // 44B：E1 + 注释
    let p44 = &f.positions[1];
    assert_eq!(p44.index, 8);
    assert_eq!(p44.e1, Some(25.5));
    assert_eq!(p44.gp2_j1, None);
    assert_eq!(p44.comment, b"note");
    assert_eq!(p44.xyzwpr, Some([465.0, 0.0, 365.0, 180.0, -90.0, 0.0]));

    // GP2 52B：GP2 J1 + 注释，无 E1
    let pgp2 = &f.positions[2];
    assert_eq!(pgp2.index, 9);
    let xyz = pgp2.xyzwpr.expect("GP2 应有 XYZWPR");
    assert_eq!(xyz[0], 2.5);
    assert_eq!(xyz[1], 0.0);
    assert!((xyz[2] - 0.9).abs() < 1e-6, "{}", xyz[2]);
    assert_eq!(pgp2.e1, None);
    assert!((pgp2.gp2_j1.unwrap() - 139.723).abs() < 1e-3);
    assert_eq!(pgp2.comment, b"TipChange");
    let rec_gp2 = pgp2.to_ls_record();
    assert_eq!(rec_gp2.joints, None);
    assert!(rec_gp2.xyzwpr.is_some());

    // <40 占位槽：xyzwpr/e1/gp2_j1 均为 None，raw_body 原样保留
    let p2 = &f.positions[3];
    assert_eq!(p2.index, 10);
    assert_eq!(p2.xyzwpr, None);
    assert_eq!(p2.e1, None);
    assert_eq!(p2.gp2_j1, None);
    assert_eq!(p2.config, "N D B, 0, 0, 0");
    assert_eq!(p2.raw_body, placeholder_2);

    let p30 = &f.positions[4];
    assert_eq!(p30.index, 11);
    assert_eq!(p30.xyzwpr, None);
    assert_eq!(p30.e1, None);
    assert_eq!(p30.gp2_j1, None);
    assert_eq!(p30.raw_body, placeholder_30);
}

#[test]
fn whole_file_rejects_bad_position_among_valid_ones() {
    let mut bad = body_44(2);
    bad[12..16].copy_from_slice(&f32b(f32::NAN)); // X
    let err = TpFile::parse(&container(&[body_40(1), bad, body_gp2(3)]))
        .map(|f| format!("{f:?}"))
        .expect_err("整文件含坏位置体必须 Err，不得跳过产非有限 positions");
    assert_eq!(err.kind(), ParseErrorKind::InvalidFormat, "{err}");
    assert!(err.contains("non-finite"), "{err}");
    assert!(err.contains("X"), "{err}");
    assert!(err.contains("P[2]"), "{err}");
}

#[test]
fn to_ls_record_defensively_drops_non_finite_some_values() {
    let base = TpPosition {
        index: 5,
        uf: 1,
        ut: 2,
        config: "N U T, 0, 0, 0".to_string(),
        xyzwpr: Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
        gp2_j1: Some(7.0),
        e1: Some(8.0),
        comment: b"c".to_vec(),
        raw_body: Vec::new(),
    };
    let ok = base.to_ls_record();
    assert_eq!(ok.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(ok.joints, None);
    assert_eq!(ok.e1, Some(8.0));

    for axis in 0..6 {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut p = base.clone();
            let mut xyz = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
            xyz[axis] = bad;
            p.xyzwpr = Some(xyz);
            let rec = p.to_ls_record();
            assert!(
                rec.xyzwpr.is_none(),
                "xyzwpr 含非有限必须降为 None: {:?}",
                rec.xyzwpr
            );
            assert_eq!(rec.e1, Some(8.0), "合法 e1 不受影响");
        }
    }

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut p = base.clone();
        p.e1 = Some(bad);
        let rec = p.to_ls_record();
        assert!(rec.e1.is_none(), "e1 非有限必须降为 None");
        assert_eq!(rec.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    }
}

#[test]
fn crosscheck_vs_ls_legitimate_comparison_unchanged() {
    let tp = TpFile::parse(&container(&[body_40(1), body_44(2)])).expect("正控 .tp 应可解析");
    let recs: Vec<PosRecord> = tp.positions.iter().map(TpPosition::to_ls_record).collect();
    let ls = LsFile {
        raw: Vec::new(),
        program_name: "TESTPROG".to_string(),
        statements: Vec::new(),
        positions: recs.clone(),
        pos_blocks_seen: recs.len(),
    };
    let diffs = tp.crosscheck_vs_ls(&ls);
    assert!(diffs.is_empty(), "合法值对拍应无差异: {diffs:?}");

    let mut changed = ls.clone();
    changed.positions[0].xyzwpr = Some([999.0, 0.0, 365.0, 180.0, -90.0, 0.0]);
    let diffs = tp.crosscheck_vs_ls(&changed);
    assert!(
        diffs.iter().any(|d| d.contains("pos[1].X")),
        "合法字段差异应照常报告: {diffs:?}"
    );
}
