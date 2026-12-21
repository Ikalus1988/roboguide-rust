//! `rgx_kin::equiv_fit::load_samples` 的 JSONL 输入契约对抗用例与正控。
//!
//! 背景（issue #195）：旧 `load_samples()` 对坏 JSON / 错形字段静默 `continue`，
//! 一条截断 JSON、错列或非有限数字会被无声吞掉，仍用剩余子集拟合出模型。
//! 这里钉死新契约：
//! - 坏 JSON 行 / 顶层非对象 ⇒ 必 `Err(BadSamples)`，消息含 1-based `line N`，不返回部分 Ok；
//! - `j_deg` / `target_j_deg` / `xyzwpr_f2` 错形、长度不对、非数字、非有限（含 `1e999`）
//!   ⇒ 必 `Err` 且消息含行号与字段名；
//! - 缺 / `null` `xyzwpr_f2` 仍是「无监督姿态」合法跳过；全无 ⇒ `Err(NoSamples)`；
//! - 合法的 `arrived` / `target_j_deg` / `j_readback` 口径与拟合结果保持不变。

use rgx_kin::equiv::EquivModel;
use rgx_kin::equiv_fit::{FitError, GATE_ORI_DEG, GATE_POS_MM, WprOrder, fit, load_samples};
use rgx_kin::pose::Pose;

const GOOD_ROW: &str = r#"{"id":"a","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[100,0,0,0,0,0]}"#;

/// 期望 `Err(FitError::BadSamples)`，返回错误文本（可读消息）。
fn bad_err(text: &str) -> String {
    match load_samples(text) {
        Ok(samples) => panic!("期望 BadSamples 错误，实际返回 {} 条样本", samples.len()),
        Err(FitError::BadSamples(msg)) => msg,
        Err(other) => panic!("期望 FitError::BadSamples，实得 {other:?}"),
    }
}

#[test]
fn a_broken_json_line_reports_its_line_number_and_never_returns_partial_ok() {
    // 第 2 行破 JSON：必须 Err，绝不能静默跳过第 2 行后只返回第 1 行。
    let text = format!("{GOOD_ROW}\n{{broken json");
    let msg = bad_err(&text);
    assert!(msg.contains("line 2"), "必须报第 2 行：{msg}");
    assert!(msg.contains("JSON"), "必须说明 JSON 语义：{msg}");

    // 截断的 JSON 行（缺右括号）。
    let truncated = format!("{GOOD_ROW}\n{{\"id\":\"b\",\"j_deg\":[0,0,0,0,0,0]");
    let msg = bad_err(&truncated);
    assert!(msg.contains("line 2"), "截断 JSON 必须报第 2 行：{msg}");
    assert!(msg.contains("JSON"), "{msg}");

    // 空行跳过但仍按物理行号（1-based）计数：坏行在物理第 3 行。
    let with_blank = format!("{GOOD_ROW}\n\n{{broken json");
    let msg = bad_err(&with_blank);
    assert!(
        msg.contains("line 3"),
        "空行跳过后坏行仍须报物理第 3 行：{msg}"
    );
}

#[test]
fn a_non_object_json_top_level_row_is_an_error_with_line_number() {
    for (label, row) in [
        ("数组", "[1,2,3]"),
        ("字符串", r#""nope""#),
        ("数字", "42"),
        ("null", "null"),
        ("布尔", "true"),
    ] {
        let text = format!("{GOOD_ROW}\n{row}");
        let msg = bad_err(&text);
        assert!(msg.contains("line 2"), "{label}：必须报第 2 行：{msg}");
        assert!(
            msg.contains("top-level JSON must be an object"),
            "{label}：必须说明顶层非对象：{msg}"
        );
    }
}

#[test]
fn malformed_joint_or_pose_fields_report_line_and_field_instead_of_skipping() {
    let cases: Vec<(&str, &str, &str)> = vec![
        (
            "j_deg 长度 5",
            r#"{"id":"bad","j_deg":[0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 长度 7",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 字符串非数组",
            r#"{"id":"bad","j_deg":"nope","xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg null",
            r#"{"id":"bad","j_deg":null,"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 元素字符串",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,"NaN"],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 元素布尔",
            r#"{"id":"bad","j_deg":[0,0,true,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 元素 null",
            r#"{"id":"bad","j_deg":[0,0,null,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "j_deg 非有限 1e999",
            r#"{"id":"bad","j_deg":[1e999,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "target_j_deg 长度 2（失败站也要校验）",
            r#"{"id":"bad","arrived":false,"j_deg":[0,0,0,0,0,0],"target_j_deg":[0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "target_j_deg",
        ),
        (
            "target_j_deg 非数组",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"target_j_deg":"nope","xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "target_j_deg",
        ),
        (
            "target_j_deg 元素字符串",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"target_j_deg":[0,0,"x",0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "target_j_deg",
        ),
        (
            "target_j_deg 非有限 1e999",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"target_j_deg":[0,0,0,0,0,1e999],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "target_j_deg",
        ),
        (
            "xyzwpr_f2 字符串非数组",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":"nope"}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 数字非数组",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":42}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 布尔非数组",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":true}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 对象非数组",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":{"x":0}}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 长度 5",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0]}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 元素字符串",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,"x",0,0]}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 元素布尔",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,true,0,0]}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 元素 null",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,null,0,0]}"#,
            "xyzwpr_f2",
        ),
        (
            "xyzwpr_f2 非有限 1e999",
            r#"{"id":"bad","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,1e999,0,0,0]}"#,
            "xyzwpr_f2",
        ),
        (
            "arrived 字符串",
            r#"{"id":"bad","arrived":"yes","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "arrived",
        ),
        (
            "arrived 数字",
            r#"{"id":"bad","arrived":1,"j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "arrived",
        ),
        (
            "arrived 数组",
            r#"{"id":"bad","arrived":[true],"j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "arrived",
        ),
        (
            "有 pose 但缺 j_deg",
            r#"{"id":"bad","xyzwpr_f2":[0,0,0,0,0,0]}"#,
            "j_deg",
        ),
        (
            "缺 pose 但 j_deg 坏形也要报错",
            r#"{"id":"bad","j_deg":"nope"}"#,
            "j_deg",
        ),
        (
            "缺 pose 但 target_j_deg 坏形也要报错",
            r#"{"id":"bad","target_j_deg":[0,0]}"#,
            "target_j_deg",
        ),
        (
            "缺 pose 但 arrived 坏类型也要报错",
            r#"{"id":"bad","arrived":"yes"}"#,
            "arrived",
        ),
    ];

    for (label, row, field) in cases {
        let text = format!("{}\n{}", GOOD_ROW, row);
        let msg = bad_err(&text);
        assert!(msg.contains("line 2"), "{label}：必须报第 2 行：{msg}");
        assert!(
            msg.contains(field),
            "{label}：必须点名字段 `{field}`：{msg}"
        );
    }
}

#[test]
fn missing_or_null_pose_is_legally_skipped_and_all_skipped_is_no_samples() {
    // 缺 xyzwpr_f2 + 合法行：仍只返回合法行（旧语义保持）。
    let text = r#"{"id":"a","j_deg":[0,0,0,0,0,0]}
{"id":"b","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[100,0,0,0,0,0]}"#;
    let s = load_samples(text).expect("load");
    assert_eq!(s.len(), 1, "缺 xyzwpr_f2 的行必须被跳过");
    assert_eq!(s[0].id, "b");

    // `xyzwpr_f2: null` 同样是无监督姿态合法行。
    let text = r#"{"id":"a","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":null}
{"id":"b","j_deg":[1,2,3,4,5,6],"xyzwpr_f2":[100,0,0,0,0,0]}"#;
    let s = load_samples(text).expect("load null pose");
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].id, "b");

    // 全部跳过（含没有 j_deg 的无姿态行）⇒ NoSamples，不是空 Ok。
    for only_skipped in [
        r#"{"id":"a","j_deg":[0,0,0,0,0,0]}"#,
        r#"{"id":"a","j_deg":[0,0,0,0,0,0],"xyzwpr_f2":null}"#,
        r#"{"id":"a"}"#,
        "",
        "   \n\t\n",
    ] {
        assert_eq!(
            load_samples(only_skipped),
            Err(FitError::NoSamples),
            "无监督姿态行全部跳过时必须报 NoSamples：{only_skipped:?}"
        );
    }
}

#[test]
fn arrived_target_and_readback_semantics_are_preserved() {
    let text = [
        // 到位行：j 取教点；j_readback 留同刻回读。
        r#"{"id":"arrived","arrived":true,"j_deg":[9,9,9,9,9,9],"target_j_deg":[1,2,3,4,5,6],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
        // 失败站：j 取同刻回读；target_j 仍保留作同刻性证据。
        r#"{"id":"failed","arrived":false,"j_deg":[1,2,3,4,5,6],"target_j_deg":[9,9,9,9,9,9],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
        // 旧行：没有 arrived / target_j_deg。
        r#"{"id":"old","j_deg":[-1.5e2,0.0,-0.0,2.5,-3.25e-1,6],"xyzwpr_f2":[1,2,3,4,5,6,7]}"#,
        // arrived:null 视作未知（None），不是错误。
        r#"{"arrived":null,"j_deg":[0,0,0,0,0,0],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
        // arrived=true 且只有 target_j_deg（旧实现允许；j_readback 缺省 None）。
        r#"{"id":"target_only","arrived":true,"target_j_deg":[7,7,7,7,7,7],"xyzwpr_f2":[0,0,0,0,0,0]}"#,
    ]
    .join("\n");
    let rows = load_samples(&text).expect("load");

    assert_eq!(rows[0].id, "arrived");
    assert_eq!(rows[0].j, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(rows[0].target_j, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(rows[0].j_readback, Some([9.0; 6]));
    assert_eq!(rows[0].arrived, Some(true));

    assert_eq!(rows[1].id, "failed");
    assert_eq!(rows[1].j, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(rows[1].target_j, Some([9.0; 6]));
    assert_eq!(rows[1].j_readback, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(rows[1].arrived, Some(false));

    assert_eq!(rows[2].id, "old");
    assert_eq!(rows[2].j, [-150.0, 0.0, -0.0, 2.5, -0.325, 6.0]);
    assert_eq!(rows[2].pos, [1.0, 2.0, 3.0]);
    assert_eq!(rows[2].wpr, [4.0, 5.0, 6.0]);
    assert_eq!(rows[2].target_j, None);
    assert_eq!(
        rows[2].j_readback,
        Some([-150.0, 0.0, -0.0, 2.5, -0.325, 6.0])
    );
    assert_eq!(rows[2].arrived, None);

    assert_eq!(rows[3].id, "?", "缺 id 缺省 '?' 保留");
    assert_eq!(rows[3].arrived, None, "arrived:null 视作未知");
    assert_eq!(rows[3].target_j, None);
    assert_eq!(rows[3].j_readback, Some([0.0; 6]));

    assert_eq!(rows[4].id, "target_only");
    assert_eq!(rows[4].j, [7.0; 6], "arrived=true 用 target_j_deg 标签");
    assert_eq!(rows[4].j_readback, None);
}

/// 与 inline 测试同构的合成真值模型（自造数值，无真机/产线数据）。
fn synth_truth() -> EquivModel {
    EquivModel::from_json(
        r#"{
          "name": "SYNTH fit target",
          "calibrated": true,
          "tcp_zero": [300.0, 0.0, 120.0],
          "tcp_zero_wpr": [0.0, 0.0, 0.0],
          "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
          "j2": {"crank": [300.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
          "j3": {"point": [100.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
          "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
          "j5": {"point": [250.0, 0.0, 120.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
          "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}
        }"#,
    )
    .expect("synth model")
}

fn assert_close3(label: &str, got: [f64; 3], want: [f64; 3]) {
    for i in 0..3 {
        assert!(
            (got[i] - want[i]).abs() < 1e-6,
            "{label}[{i}]：实得 {}，期望 {}",
            got[i],
            want[i]
        );
    }
}

#[test]
fn valid_jsonl_loads_still_fit_the_same_model_and_residuals() {
    let truth = synth_truth();
    let mut joints: Vec<[f64; 6]> = vec![[0.0; 6]];
    for axis in 0..6 {
        for v in [10.0, 30.0, 60.0, 90.0, -10.0, -30.0, -60.0, -90.0] {
            let mut j = [0.0; 6];
            j[axis] = v;
            joints.push(j);
        }
    }
    joints.push([10.0, 20.0, 15.0, 5.0, -10.0, 8.0]);
    joints.push([-20.0, 35.0, -25.0, 12.0, 20.0, -15.0]);

    // 第一行故意放一条合法缺姿态行：加载时跳过，不改变拟合结果。
    let mut lines = vec!["{\"id\":\"no-pose\",\"j_deg\":[0,0,0,0,0,0]}".to_string()];
    for (n, j) in joints.iter().enumerate() {
        let chain = truth.forward(j).expect("truth fk");
        let p = chain.tcp_position();
        let pose = Pose::from_mat4(&chain.tcp);
        let xyz = [p[0], p[1], p[2]];
        let wpr = [pose.w, pose.p, pose.r];
        let mut six = [0.0f64; 6];
        six[..3].copy_from_slice(&xyz);
        six[3..].copy_from_slice(&wpr);
        lines.push(format!(
            "{{\"id\":\"s{n}\",\"arrived\":true,\"j_deg\":{j:?},\"target_j_deg\":{j:?},\"xyzwpr_f2\":{six:?}}}"
        ));
    }
    let text = lines.join("\n");
    let loaded = load_samples(&text).expect("load synthetic jsonl");
    assert_eq!(loaded.len(), joints.len(), "缺姿态行必须被跳过且不误报");
    assert!(!loaded.iter().any(|s| s.id == "no-pose"));
    assert_eq!(loaded[0].id, "s0");
    assert_eq!(loaded[0].arrived, Some(true));
    assert_eq!(loaded[0].target_j, Some(joints[0]));
    assert_eq!(loaded[0].j_readback, Some(joints[0]));

    let outcome = fit(&loaded, "SYNTH-LOAD").expect("fit loaded jsonl");
    assert_eq!(outcome.order, WprOrder::Wpr);
    assert_eq!(outcome.samples, loaded.len());
    assert_eq!(outcome.target_labelled_rows, loaded.len());
    assert_eq!(outcome.arrival_gap_rows, 0);
    assert!(
        outcome.worst_pos_mm <= GATE_POS_MM,
        "位置残差必须仍过门：{:.6}mm",
        outcome.worst_pos_mm
    );
    assert!(
        outcome.worst_ori_deg <= GATE_ORI_DEG,
        "姿态残差必须仍过门：{:.6}deg",
        outcome.worst_ori_deg
    );
    assert_close3("tcp_zero", outcome.model.tcp_zero, truth.tcp_zero);
    assert_close3("j1.point", outcome.model.j1.point, truth.j1.point);
    assert_close3("j2.crank", outcome.model.j2.crank, truth.j2.crank);
    assert_close3("j3.point", outcome.model.j3.point, truth.j3.point);
    assert_close3("j5.point", outcome.model.j5.point, truth.j5.point);
    for probe in [
        [10.0, 20.0, 15.0, 5.0, -10.0, 8.0],
        [-20.0, 35.0, -25.0, 12.0, 20.0, -15.0],
    ] {
        let want = truth.forward(&probe).expect("truth fk").tcp_position();
        let got = outcome
            .model
            .forward(&probe)
            .expect("fit fk")
            .tcp_position();
        assert_close3("forward probe", got, want);
    }
}
