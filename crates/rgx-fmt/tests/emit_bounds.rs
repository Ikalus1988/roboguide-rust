//! #155 `.ls` 写面输入边界：非有限数 / 注释注入 / CONFIG 注入在
//! `render`、`render_position_block`、`render_pr_table_va` 三条 public 路径全被拒。
//!
//! 正控同时锁住合法输出字节契约：`HOME` 注释与 `N U T, 0, 0, 0` 可通过并被读面精确读回。

use rgx_fmt::emit::{
    EmitError, EmitPoint, EmitRequest, MAX_COMMENT_LEN, MAX_CONFIG_LEN, render,
    render_position_block, render_pr_table_va,
};
use rgx_fmt::ls::{LsFile, MotionStmt, MotionType, PosRef, Speed, Termination};
use rgx_fmt::va;

fn motion(motion: MotionType, index: u32, speed: Speed, term: Termination) -> MotionStmt {
    MotionStmt {
        motion,
        pos_refs: vec![PosRef { reg: false, index }],
        speed,
        termination: term,
        options: Vec::new(),
        rest: String::new(),
    }
}

fn joint_req(point: EmitPoint) -> EmitRequest {
    EmitRequest {
        name: "RGXBOUND01".to_string(),
        comment: Some("rgx emit".to_string()),
        uf: 0,
        ut: 1,
        points: vec![point],
        motions: vec![motion(
            MotionType::Joint,
            1,
            Speed::Percent(100.0),
            Termination::Fine,
        )],
        positions_to_pr: false,
        loop_forever: false,
    }
}

fn cartesian_req(point: EmitPoint) -> EmitRequest {
    EmitRequest {
        name: "RGXBOUND01".to_string(),
        comment: Some("rgx emit".to_string()),
        uf: 0,
        ut: 1,
        points: vec![point],
        motions: vec![motion(
            MotionType::Linear,
            1,
            Speed::MmPerSec(200.0),
            Termination::Fine,
        )],
        positions_to_pr: false,
        loop_forever: false,
    }
}

fn assert_rejected_everywhere(
    point: &EmitPoint,
    req: &EmitRequest,
    pred: impl Fn(&EmitError) -> bool,
) {
    let err = render(req).expect_err("render 必须拒绝非法点位输入");
    assert!(pred(&err), "render 错误类型不符：{err:?}");
    let err = render_position_block(point).expect_err("render_position_block 必须拒绝非法输入");
    assert!(pred(&err), "render_position_block 错误类型不符：{err:?}");
    let err = render_pr_table_va(std::slice::from_ref(point))
        .expect_err("render_pr_table_va 必须拒绝非法输入");
    assert!(pred(&err), "render_pr_table_va 错误类型不符：{err:?}");
}

#[test]
fn non_finite_joint_and_cartesian_rejected_by_render_and_both_helpers() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..6 {
            let mut j = [0.0; 6];
            j[axis] = bad;
            let jp = EmitPoint::joint(1, j);
            assert_rejected_everywhere(&jp, &joint_req(jp.clone()), |e| {
                matches!(e, EmitError::NonFinite { index: 1, .. })
            });

            let mut x = [0.0; 6];
            x[axis] = bad;
            let xp = EmitPoint::cartesian(1, x);
            assert_rejected_everywhere(&xp, &cartesian_req(xp.clone()), |e| {
                matches!(e, EmitError::NonFinite { index: 1, .. })
            });
        }
    }
}

#[test]
fn non_finite_point_in_multi_point_request_blocks_whole_render_without_output() {
    let mut req = cartesian_req(EmitPoint::cartesian(1, [0.0; 6]));
    req.points
        .push(EmitPoint::cartesian(2, [1.0, 2.0, f64::NAN, 4.0, 5.0, 6.0]));
    let err = render(&req).expect_err("多点请求含 NaN 必须整体拒绝");
    assert!(
        matches!(err, EmitError::NonFinite { index: 2, .. }),
        "{err:?}"
    );
}

#[test]
fn comment_injection_and_output_breaking_chars_rejected() {
    let bad_comments = [
        "OK\";\r\n/END",
        "A\"B",
        "A\rB",
        "A\nB",
        "A\0B",
        "A\\B",
        "A'B",
        "A\u{7f}B",
    ];
    for bad in bad_comments {
        let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
        req.comment = Some(bad.to_string());
        let err = render(&req).expect_err("请求级非法 comment 必须拒绝");
        assert!(matches!(err, EmitError::BadComment { .. }), "{err:?}");

        let mut p = EmitPoint::joint(1, [0.0; 6]);
        p.comment = Some(bad.to_string());
        assert_rejected_everywhere(&p, &joint_req(p.clone()), |e| {
            matches!(e, EmitError::BadComment { .. })
        });
    }

    let too_long = "A".repeat(MAX_COMMENT_LEN + 1);
    let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
    req.comment = Some(too_long.clone());
    assert!(matches!(render(&req), Err(EmitError::BadComment { .. })));
    let mut p = EmitPoint::joint(1, [0.0; 6]);
    p.comment = Some(too_long);
    assert!(matches!(
        render_position_block(&p),
        Err(EmitError::BadComment { .. })
    ));

    let mut p = EmitPoint::joint(1, [0.0; 6]);
    p.comment = Some("焊点".to_string());
    assert!(matches!(
        render_position_block(&p),
        Err(EmitError::NonAscii { .. })
    ));
    let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
    req.comment = Some("焊点".to_string());
    assert!(matches!(
        render(&req),
        Err(EmitError::NonAscii {
            field: "COMMENT",
            ..
        })
    ));
}

#[test]
fn empty_comment_is_allowed_request_and_point() {
    let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
    req.comment = Some(String::new());
    let out = render(&req).expect("空请求 comment 应允许");
    let text = String::from_utf8(out.ls).expect("ASCII");
    assert!(text.contains("COMMENT\t\t= \"\";"), "{text}");

    let mut p = EmitPoint::joint(1, [0.0; 6]);
    p.comment = Some(String::new());
    assert!(render_position_block(&p).is_ok());
    assert!(render_pr_table_va(std::slice::from_ref(&p)).is_ok());
}

#[test]
fn config_injection_and_non_ascii_rejected_everywhere() {
    let bad_configs = [
        "N U T, 0, 0, 0'".to_string(),
        "N U T, 0, 0, 0\"".to_string(),
        "N U T, 0, 0, 0\r\n".to_string(),
        "N U T\n, 0, 0, 0".to_string(),
        "N U T, 0\0, 0, 0".to_string(),
        "N U T, 0, 0, 0\u{7f}".to_string(),
        "N U T, 0, 0, 焊".to_string(),
        String::new(),
        "N".repeat(MAX_CONFIG_LEN + 1),
    ];
    for cfg in bad_configs {
        let mut p = EmitPoint::cartesian(1, [0.0; 6]);
        p.config = Some(cfg);
        assert_rejected_everywhere(&p, &cartesian_req(p.clone()), |e| {
            matches!(e, EmitError::BadConfig { .. })
        });
    }
}

#[test]
fn config_on_joint_point_rejected_by_helpers_too() {
    let mut p = EmitPoint::joint(1, [0.0; 6]);
    p.config = Some("N U T, 0, 0, 0".to_string());
    assert_eq!(
        render_position_block(&p),
        Err(EmitError::ConfigOnJointPoint { index: 1 })
    );
    assert_eq!(
        render_pr_table_va(std::slice::from_ref(&p)),
        Err(EmitError::ConfigOnJointPoint { index: 1 })
    );
    assert_eq!(
        render(&joint_req(p)),
        Err(EmitError::ConfigOnJointPoint { index: 1 })
    );
}

#[test]
fn valid_home_comment_and_config_keep_byte_contract_and_roundtrip() {
    let mut p = EmitPoint::cartesian(1, [465.0, 0.0, 115.0, -180.0, 90.0, 0.0]);
    p.comment = Some("HOME".to_string());
    p.config = Some("N U T, 0, 0, 0".to_string());
    let req = cartesian_req(p.clone());

    let out = render(&req).expect("合法 HOME + N U T, 0, 0, 0 必须通过");
    let text = String::from_utf8(out.ls.clone()).expect("ASCII");
    assert!(text.starts_with("/PROG  RGXBOUND01\r\n"), "{text}");
    assert!(text.ends_with("/END\r\n"), "{text}");
    assert_eq!(
        text.matches('\n').count(),
        text.matches("\r\n").count(),
        "必须全文 CRLF"
    );
    assert!(text.contains("P[1:\"HOME\"]{"), "{text}");
    assert!(text.contains("CONFIG : 'N U T, 0, 0, 0',"), "{text}");
    assert!(!text.contains("NaN") && !text.contains("inf"), "{text}");

    let parsed = LsFile::parse_bytes(&out.ls).expect("合法产物必须可读回");
    assert_eq!(parsed.positions.len(), 1);
    let rec = &parsed.positions[0];
    assert_eq!(rec.comment.as_deref(), Some("HOME"));
    assert_eq!(rec.config, "N U T, 0, 0, 0");
    assert_eq!(rec.xyzwpr, Some([465.0, 0.0, 115.0, -180.0, 90.0, 0.0]));

    let block = render_position_block(&p).expect("合法 helper 输出");
    assert!(
        block.starts_with("P[1:\"HOME\"]{\r\n   GP1:\r\n"),
        "{block}"
    );
    assert!(block.contains("\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',\r\n"));
    assert!(block.contains("\tX =   465.000  mm,\tY =     0.000  mm,\tZ =   115.000  mm,\r\n"));
    assert!(block.contains("\tW =  -180.000 deg,\tP =    90.000 deg,\tR =     0.000 deg\r\n"));
    assert!(block.ends_with("};"), "{block}");

    let table = render_pr_table_va(std::slice::from_ref(&p)).expect("合法 PR 表");
    assert!(table.starts_with("PR[1]\r\n'HOME'  Group: 1"), "{table}");
    assert!(table.contains("Config: N U T, 0, 0, 0"), "{table}");
    let tab = va::parse_table_text(&table).expect("PR 表必须可读回");
    let entry = tab.get(1).expect("PR[1]");
    assert_eq!(entry.comment.as_deref(), Some("HOME"));
    assert_eq!(entry.config.as_deref(), Some("N U T, 0, 0, 0"));
    assert_eq!(entry.xyzwpr, Some([465.0, 0.0, 115.0, -180.0, 90.0, 0.0]));

    let mut pr_req = req.clone();
    pr_req.positions_to_pr = true;
    let pr_out = render(&pr_req).expect("PR 模式合法输出");
    let pr_text = pr_out.pr_table.expect("PR 表存在");
    assert_eq!(pr_text, table, "render 与 helper 的 PR 表应逐字节一致");
}

#[test]
fn valid_joint_home_comment_roundtrips() {
    let mut p = EmitPoint::joint(1, [0.0, -30.0, 20.25, 0.0, 45.0, 0.0]);
    p.comment = Some("HOME".to_string());
    let req = joint_req(p.clone());
    let out = render(&req).expect("合法关节点 HOME 必须通过");
    let parsed = LsFile::parse_bytes(&out.ls).expect("合法产物必须可读回");
    assert_eq!(parsed.positions[0].comment.as_deref(), Some("HOME"));
    let got = parsed.positions[0].joints.expect("关节形");
    for (i, want) in [0.0, -30.0, 20.25, 0.0, 45.0, 0.0].iter().enumerate() {
        assert!((got[i] - want).abs() <= 1e-3, "J{}: {}", i + 1, got[i]);
    }
    assert!(render_position_block(&p).is_ok());
    assert!(render_pr_table_va(std::slice::from_ref(&p)).is_ok());
}

/// 速度写面边界：`render_speed` 与 `render` 对非有限（NaN/±Inf/溢出）、非正、
/// Percent >100 的数值一律拒绝，不得产出 `NaN%`/`infmm/sec` 假 .ls。
#[test]
fn non_finite_or_out_of_range_speed_rejected_by_render_speed_and_render() {
    use rgx_fmt::emit::render_speed;

    let bad_cases: Vec<Speed> = vec![
        Speed::Percent(f64::NAN),
        Speed::Percent(f64::INFINITY),
        Speed::Percent(f64::NEG_INFINITY),
        Speed::Percent(0.0),
        Speed::Percent(-1.0),
        Speed::Percent(101.0),
        Speed::MmPerSec(f64::NAN),
        Speed::MmPerSec(f64::INFINITY),
        Speed::MmPerSec(f64::NEG_INFINITY),
        Speed::MmPerSec(0.0),
        Speed::MmPerSec(-0.5),
        Speed::DegPerSec(f64::NAN),
        Speed::DegPerSec(f64::INFINITY),
        Speed::DegPerSec(0.0),
        Speed::DegPerSec(-10.0),
        Speed::Sec(f64::NAN),
        Speed::Sec(f64::INFINITY),
        Speed::Sec(0.0),
        Speed::Sec(-0.25),
        Speed::Percent(1e-300),
        Speed::MmPerSec(1e-300),
        Speed::DegPerSec(1e-300),
        Speed::Sec(1e-300),
    ];
    for speed in &bad_cases {
        let err = render_speed(speed).expect_err("坏速度必须被 render_speed 拒绝");
        assert!(
            matches!(err, EmitError::BadSpeedSpec { .. }),
            "{speed:?}: {err:?}"
        );

        let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
        req.motions[0].speed = speed.clone();
        let err = render(&req).expect_err("坏速度必须被 render 拒绝");
        assert!(
            matches!(err, EmitError::BadSpeedSpec { .. }),
            "joint {speed:?}: {err:?}"
        );

        let mut req = cartesian_req(EmitPoint::cartesian(1, [0.0; 6]));
        req.motions[0].speed = speed.clone();
        let err = render(&req).expect_err("坏速度必须被 render 拒绝（笛卡尔）");
        assert!(
            matches!(err, EmitError::BadSpeedSpec { .. }),
            "cart {speed:?}: {err:?}"
        );
    }

    // 正控：合法边界与常见速度仍精确输出。
    assert_eq!(render_speed(&Speed::Percent(100.0)).expect("100%"), "100%");
    assert_eq!(render_speed(&Speed::Percent(0.5)).expect("0.5%"), "0.5%");
    assert_eq!(
        render_speed(&Speed::MmPerSec(0.1)).expect("0.1mm/sec"),
        "0.1mm/sec"
    );
    assert_eq!(
        render_speed(&Speed::DegPerSec(90.0)).expect("90deg/sec"),
        "90deg/sec"
    );
    assert_eq!(render_speed(&Speed::Sec(0.5)).expect("0.5sec"), "0.5sec");
    // 微小但常规可表示的正数：保留非零精度，渲染结果可被 parse_speed_spec 读回非零。
    assert_eq!(render_speed(&Speed::Percent(0.04)).expect("0.04%"), "0.04%");
    assert_eq!(
        render_speed(&Speed::MmPerSec(0.0004)).expect("0.0004mm/sec"),
        "0.0004mm/sec"
    );
    assert_eq!(
        render_speed(&Speed::Sec(0.0004)).expect("0.0004sec"),
        "0.0004sec"
    );
    for token in ["0.04%", "0.0004mm/sec", "0.0004sec"] {
        let parsed = rgx_fmt::emit::parse_speed_spec(token).expect("渲染结果须能被解析回非零");
        match parsed {
            Speed::Percent(v) | Speed::MmPerSec(v) | Speed::DegPerSec(v) | Speed::Sec(v) => {
                assert!(v.is_finite() && v > 0.0, "{token}: {parsed:?}");
            }
            other => panic!("unexpected parsed speed {other:?}"),
        }
    }
    let mut req = joint_req(EmitPoint::joint(1, [0.0; 6]));
    req.motions[0].speed = Speed::Percent(100.0);
    let out = render(&req).expect("合法速度仍可渲染");
    let text = String::from_utf8(out.ls).expect("ASCII");
    assert!(text.contains("J P[1] 100% FINE"), "{text}");
    assert!(!text.contains("NaN") && !text.contains("inf"), "{text}");
}
