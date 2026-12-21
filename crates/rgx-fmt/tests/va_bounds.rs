//! #181 `.va` PR 表**读面**边界：非有限分量（`1e999` → Inf 等）与重复 PR 号。
//!
//! 反假绿口径：
//! - overflow→Inf 必须让 `parse_va_block` / `parse_table_text` 都返回 `Err`
//!   （错误带 `PR[n]` + 字段 + 非有限语义），绝不能产出含 inf 且 `is_usable()` 为 true 的条目。
//! - 重复 `PR[n]`（同值/不同值/跨组）必须 `Err` 带 `PR[n]` + 重复，不做 last-wins 覆盖。
//! - 正控：正常小数/负数/科学计数有限值/`|` 压一行/Uninitialized/`PR[n:name]`/
//!   `PR[n] =`/Config 截断/UF·UT 保持既有解析行为；`emit::render_pr_table_va` 产物仍可读回。

use rgx_fmt::emit::{EmitPoint, render_pr_table_va};
use rgx_fmt::va;

fn assert_non_finite_rejected(index: u32, body: &str, field: &str) {
    let err = va::parse_va_block(index, body)
        .map(|e| format!("{e:?} usable={}", e.is_usable()))
        .expect_err("parse_va_block 必须拒绝非有限分量");
    assert!(err.contains(&format!("PR[{index}]")), "{err}");
    assert!(err.contains("非有限"), "{err}");
    assert!(err.contains(field), "错误应指明字段 {field}: {err}");

    let text = format!("PR[{index}]\n{body}\n");
    let err = va::parse_table_text(&text)
        .map(|t| format!("{t:?}"))
        .expect_err("parse_table_text 必须拒绝非有限分量");
    assert!(err.contains(&format!("PR[{index}]")), "{err}");
    assert!(err.contains("非有限"), "{err}");
    assert!(err.contains(field), "错误应指明字段 {field}: {err}");
}

#[test]
fn overflow_in_xyz_is_rejected_by_block_and_table_parsers() {
    // 任务书点名的组合：X/W 同时 1e999。
    assert_non_finite_rejected(10, "X: 1e999 Y: 0 Z: 0 W: 1e999 P: 0 R: 0", "X");

    let labels = ["X", "Y", "Z", "W", "P", "R"];
    for (axis, label) in labels.iter().enumerate() {
        for bad in ["1e999", "-1e999", "1e309", "-1e309"] {
            let mut vals = ["0", "0", "0", "0", "0", "0"];
            vals[axis] = bad;
            let body = format!(
                "X: {} Y: {} Z: {} W: {} P: {} R: {}",
                vals[0], vals[1], vals[2], vals[3], vals[4], vals[5]
            );
            assert_non_finite_rejected(10, &body, label);
        }
    }
}

#[test]
fn overflow_in_joints_is_rejected_by_block_and_table_parsers() {
    // 任务书点名：`J1 = 1e309 deg`。
    assert_non_finite_rejected(
        10,
        "Group: 1 J1 = 1e309 deg J2 = 0 deg J3 = 0 deg J4 = 0 deg J5 = 0 deg J6 = 0 deg",
        "J1",
    );

    for axis in 0..6 {
        for bad in ["1e999", "-1e999", "1e309", "-1e309"] {
            let mut vals = ["0", "0", "0", "0", "0", "0"];
            vals[axis] = bad;
            let body = format!(
                "Group: 1 J1 = {} deg J2 = {} deg J3 = {} deg J4 = {} deg J5 = {} deg J6 = {} deg",
                vals[0], vals[1], vals[2], vals[3], vals[4], vals[5]
            );
            assert_non_finite_rejected(7, &body, &format!("J{}", axis + 1));
        }
    }
}

#[test]
fn flattened_one_line_overflow_is_rejected() {
    assert_non_finite_rejected(
        1,
        "'Home' Group: 1 | X: 1e999 Y: 0 Z: 0 | W: 0 P: 0 R: 0",
        "X",
    );
    assert_non_finite_rejected(
        1,
        "'Home' Group: 1 | J1 = 0 deg J2 = -1e999 deg J3 = 0 deg | J4 = 0 deg J5 = 0 deg J6 = 0 deg",
        "J2",
    );
}

#[test]
fn manually_built_non_finite_entry_is_not_usable() {
    let entry = va::parse_va_block(1, "X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6").expect("正控");
    assert!(entry.is_usable());

    let mut bad = entry.clone();
    bad.xyzwpr = Some([f64::INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert!(!bad.is_usable(), "含 Inf 的条目不得 usable");
    bad.xyzwpr = Some([0.0, f64::NEG_INFINITY, 0.0, 0.0, 0.0, 0.0]);
    assert!(!bad.is_usable());
    bad.xyzwpr = None;
    bad.joints = Some([0.0, 0.0, f64::NAN, 0.0, 0.0, 0.0]);
    assert!(!bad.is_usable(), "含 NaN 的条目不得 usable");
}

#[test]
fn duplicate_pr_numbers_are_rejected_not_last_wins() {
    // 同值重复
    let same = "PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n";
    let err = va::parse_table_text(same).unwrap_err();
    assert!(err.contains("PR[10]"), "{err}");
    assert!(err.contains("重复"), "{err}");

    // 不同值重复（不得 last-wins）
    let different = "PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                     PR[10]\nX: 9 Y: 8 Z: 7 W: 6 P: 5 R: 4\n";
    let err = va::parse_table_text(different).unwrap_err();
    assert!(err.contains("PR[10]"), "{err}");
    assert!(err.contains("重复"), "{err}");

    // 跨组同号重复
    let cross_group = "PR[10]\n'G1' Group: 1 X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                       PR[10]\n'G2' Group: 2 X: 9 Y: 8 Z: 7 W: 6 P: 5 R: 4\n";
    let err = va::parse_table_text(cross_group).unwrap_err();
    assert!(err.contains("PR[10]"), "{err}");
    assert!(err.contains("重复"), "{err}");

    // 压一行/带 `=`/带名字的重复头也拒绝
    let inline = "PR[10:foo] = 'foo' Group: 1 X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                  PR[10] = 'bar' Group: 1 X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n";
    let err = va::parse_table_text(inline).unwrap_err();
    assert!(err.contains("PR[10]"), "{err}");
    assert!(err.contains("重复"), "{err}");
}

#[test]
fn distinct_pr_numbers_stay_valid() {
    let text = "PR[10]\nX: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                PR[11]\nJ1 = 0 J2 = -30.001 J3 = 21 J4 = 0 J5 = -55 J6 = 180\n";
    let table = va::parse_table_text(text).expect("PR[10]/PR[11] 正控必须可读");
    assert_eq!(table.len(), 2);
    let e10 = table.get(10).expect("PR[10]");
    let e11 = table.get(11).expect("PR[11]");
    assert_eq!(e10.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(e11.joints, Some([0.0, -30.001, 21.0, 0.0, -55.0, 180.0]));
    assert!(e10.is_usable() && e11.is_usable());
}

#[test]
fn positive_format_controls_do_not_regress() {
    // 控制器原样多行直角块（既有 inline 断言口径）。
    let raw = "PR[10]\n\
               'PICK_MP01'   Group: 1   Config: N U T, 0, 0, 0\n\
               X: 332.438   Y: 246.335   Z: 179.614\n\
               W: 179.963   P: 0.242   R: 89.478\n";
    let table = va::parse_table_text(raw).expect("raw xyz block");
    let e = table.get(10).expect("PR[10]");
    assert_eq!(e.comment.as_deref(), Some("PICK_MP01"));
    assert_eq!(e.config.as_deref(), Some("N U T, 0, 0, 0"));
    assert_eq!(
        e.xyzwpr,
        Some([332.438, 246.335, 179.614, 179.963, 0.242, 89.478])
    );
    assert_eq!(e.joints, None);
    assert!(e.is_usable());

    // 压一行 Group/J1 形态（含 -0.0）。
    let flat = "PR[1]\n\
                'Home Position'  Group: 1 | J1 = 0.000 deg J2 = -30.001 deg \
                J3 = 21.000 deg | J4 = -0.000 deg J5 = -55.000 deg J6 = 180.000 deg\n";
    let table = va::parse_table_text(flat).expect("flattened joint block");
    let e = table.get(1).unwrap();
    assert_eq!(e.comment.as_deref(), Some("Home Position"));
    assert_eq!(e.joints, Some([0.0, -30.001, 21.0, -0.0, -55.0, 180.0]));
    assert!(e.joints.unwrap()[3].is_sign_negative(), "-0.0 符号必须保留");
    assert_eq!(e.xyzwpr, None);

    // Uninitialized 仍不是零位姿。
    let uninit = "PR[10]\n  '' Uninitialized\n";
    let table = va::parse_table_text(uninit).unwrap();
    let e = table.get(10).unwrap();
    assert!(e.uninitialized);
    assert_eq!(e.xyzwpr, None);
    assert_eq!(e.joints, None);
    assert!(!e.is_usable());
    assert_eq!(table.uninitialized_indexes(), vec![10]);

    // CRLF（emit 产物）与有限科学计数仍可读。
    let crlf = "PR[12]\r\n'SCI' Group: 1\r\nX: 1e2   Y: -2.5e1   Z: 0\r\nW: 0   P: 0   R: -0.0\r\n";
    let table = va::parse_table_text(crlf).expect("CRLF + scientific finite");
    let e = table.get(12).unwrap();
    assert_eq!(e.comment.as_deref(), Some("SCI"));
    assert_eq!(e.xyzwpr, Some([100.0, -25.0, 0.0, 0.0, 0.0, -0.0]));
}

#[test]
fn header_variants_and_config_truncation_stay_compatible() {
    // `PR[10:name]` + 单引号名 + `PR[11] =` + 压一行 UF/UT + 未加引号 Config 截断。
    let text = "PR[10:PICK_MP01]\n\
                'PICK_MP01' Group: 1 Config: N U T, 0, 0, 0 X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n\
                PR[11] = 'P3' Group: 1 UF : 0, UT : 1 Config: N U T, 0, 0, 0 X: 1 Y: 2 Z: 3 W: 4 P: 5 R: 6\n";
    let table = va::parse_table_text(text).expect("header variants");
    let e10 = table.get(10).expect("PR[10]");
    assert_eq!(e10.comment.as_deref(), Some("PICK_MP01"));
    assert_eq!(e10.config.as_deref(), Some("N U T, 0, 0, 0"));
    assert_eq!(e10.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));

    let e11 = table.get(11).expect("PR[11]");
    assert_eq!(e11.comment.as_deref(), Some("P3"));
    assert_eq!((e11.uf, e11.ut), (0, 1));
    assert_eq!(e11.config.as_deref(), Some("N U T, 0, 0, 0"));
    assert_eq!(e11.xyzwpr, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
}

#[test]
fn emit_render_pr_table_va_product_still_roundtrips() {
    let mut cart = EmitPoint::cartesian(1, [465.0, 0.0, 115.0, -180.0, 90.0, 0.0]);
    cart.comment = Some("HOME".to_string());
    cart.config = Some("N U T, 0, 0, 0".to_string());
    let mut joint = EmitPoint::joint(2, [0.0, -30.0, 21.0, 0.0, -55.0, 180.0]);
    joint.comment = Some("JPICK".to_string());

    let table = render_pr_table_va(&[cart, joint]).expect("合法点位 PR 表");
    let parsed = va::parse_table_text(&table).expect("emit 产物必须能读回");
    assert_eq!(parsed.len(), 2);

    let e1 = parsed.get(1).expect("PR[1]");
    assert_eq!(e1.comment.as_deref(), Some("HOME"));
    assert_eq!(e1.config.as_deref(), Some("N U T, 0, 0, 0"));
    assert_eq!(e1.xyzwpr, Some([465.0, 0.0, 115.0, -180.0, 90.0, 0.0]));
    assert!(e1.is_usable());

    let e2 = parsed.get(2).expect("PR[2]");
    assert_eq!(e2.comment.as_deref(), Some("JPICK"));
    assert_eq!(e2.joints, Some([0.0, -30.0, 21.0, 0.0, -55.0, 180.0]));
    assert!(e2.is_usable());
}
