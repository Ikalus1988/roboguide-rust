//! `Traj::from_jsonl_str` / `to_jsonl` 的严格 JSONL 契约与时间单调守卫：
//! 覆盖正控、缺字段/坏类型/未知键、joints/tcp 边界、时间倒退与往返一致性。

use rgx_viz::studio::traj::Traj;

const VALID_ROW: &str = r#"{"move":0,"t_s":0.25,"s":0.5,"joints":[1,2,3,4,5,6],"tcp":{"x":10,"y":20,"z":30,"w":0.5,"p":-0.5,"r":90}}"#;

fn one_row(text: &str) -> Result<Traj, String> {
    Traj::from_jsonl_str(text, "contract-test")
}

#[test]
fn accepts_minimal_full_and_optional_blend_row() {
    let minimal = r#"{"move":0,"t_s":0.25,"s":0.5,"joints":[1,2,3,4,5,6],"tcp":null}"#;
    let t = one_row(minimal).expect("最小必填行必须合法");
    assert_eq!(t.points.len(), 1);
    assert_eq!(t.points[0].move_index, 0);
    assert_eq!(t.points[0].t_s, 0.25);
    assert_eq!(t.points[0].s, 0.5);
    assert_eq!(t.points[0].joints, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
    assert_eq!(t.points[0].tcp, None);
    assert_eq!(t.points[0].tcp_wpr, None);
    assert_eq!(t.missing_joints(), 0);

    let full = VALID_ROW.replace("}}", r#"},"blend_ignored":true}"#);
    let t = one_row(&full).expect("带 blend_ignored 的完整行必须合法");
    assert_eq!(t.points[0].tcp, Some([10.0, 20.0, 30.0]));
    assert_eq!(t.points[0].tcp_wpr, Some([0.5, -0.5, 90.0]));
    assert_eq!(t.points[0].joints, Some([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));

    for blend in ["true", "false"] {
        let row = format!(
            r#"{{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null,"blend_ignored":{blend}}}"#
        );
        one_row(&row).unwrap_or_else(|e| panic!("blend_ignored={blend} 应合法：{e}"));
    }
}

#[test]
fn skips_human_lines_and_keeps_notes() {
    let text = format!("move 0: J samples=1 duration=1.000s blend_ignored=false\n{VALID_ROW}\n");
    let t = one_row(&text).expect("非 {{ 开头的人类行应跳过");
    assert_eq!(t.points.len(), 1);
    assert!(
        t.notes
            .iter()
            .any(|n| n.contains("跳过") && n.contains('1')),
        "跳过行数必须记进 notes：{:?}",
        t.notes
    );
}

#[test]
fn ac1_rejects_missing_bad_types_unknown_keys_and_bad_blend() {
    let bad = [
        // {} 以前会产出全 0 采样点，现在必须拒绝。
        "{}",
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null}"#,
        r#"{"t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null,"extra":1}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null,"blend_ignored":1}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null,"blend_ignored":null}"#,
        r#"{"move":"0","t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":-1,"t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":1.5,"t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":null,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":"0","s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":-0.001,"s":0.0,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":null,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":"0.5","joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":-0.001,"joints":null,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":1.001,"joints":null,"tcp":null}"#,
    ];
    for text in bad {
        let err = one_row(text)
            .err()
            .unwrap_or_else(|| panic!("坏输入必须 Err：{text}"));
        assert!(err.contains("第 1 行"), "错误需带行号：{err}");
        assert!(err.contains(text), "错误需回显原始行：{err}");
    }

    // 行号指向实际出错的第二行。
    let two_lines = format!("{VALID_ROW}\n{{\"move\":0}}");
    let err = one_row(&two_lines).err().expect("第二行缺必填字段必须报错");
    assert!(err.contains("第 2 行"), "{err}");
    assert!(err.contains("缺少必填字段"), "{err}");
}

#[test]
fn ac2_joints_strict_but_null_keeps_missing_semantics() {
    let null_row = r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#;
    let t = one_row(null_row).expect("joints:null 必须合法");
    assert_eq!(t.points[0].joints, None);
    assert_eq!(t.missing_joints(), 1);
    assert!(
        t.notes.iter().any(|n| n.contains("没有关节角")),
        "缺关节必须保留 note：{:?}",
        t.notes
    );

    let bad = [
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0],"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,0,0],"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,"x"],"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,null,0],"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":{"j1":0},"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":123,"tcp":null}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,1e400],"tcp":null}"#,
    ];
    for text in bad {
        let err = one_row(text)
            .err()
            .unwrap_or_else(|| panic!("坏 joints 必须 Err：{text}"));
        assert!(err.contains("joints"), "错误需指出 joints：{err}");
        assert!(err.contains(text), "错误需回显原始行：{err}");
    }
}

#[test]
fn ac3_tcp_strict_exact_six_keys_and_null_allowed() {
    let t =
        one_row(r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":null}"#).expect("tcp:null 合法");
    assert_eq!(t.points[0].tcp, None);
    assert_eq!(t.points[0].tcp_wpr, None);
    assert!(t.trail().is_empty(), "tcp:null 不得伪造幽灵线点");

    for missing in ["x", "y", "z", "w", "p", "r"] {
        let mut fields = vec![
            ("x", "1".to_string()),
            ("y", "2".to_string()),
            ("z", "3".to_string()),
            ("w", "4".to_string()),
            ("p", "5".to_string()),
            ("r", "6".to_string()),
        ];
        fields.retain(|(k, _)| *k != missing);
        let tcp = format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(k, v)| format!(r#""{k}":{v}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        let row = format!(r#"{{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{tcp}}}"#);
        let err = one_row(&row)
            .err()
            .unwrap_or_else(|| panic!("缺 tcp.{missing} 必须 Err：{row}"));
        assert!(err.contains("tcp"), "{err}");
        assert!(err.contains(missing), "错误需指出缺的键 {missing}：{err}");
    }

    let bad = [
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":6,"a":7}}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":"6"}}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":null}}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":true}}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":[1,2,3,0,0,0]}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":"bad"}"#,
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":1e400}}"#,
    ];
    for text in bad {
        let err = one_row(text)
            .err()
            .unwrap_or_else(|| panic!("坏 tcp 必须 Err：{text}"));
        assert!(err.contains("tcp"), "错误需指出 tcp：{err}");
        assert!(err.contains(text), "错误需回显原始行：{err}");
    }
}

#[test]
fn ac4_s_bounds_and_time_monotonic_guard() {
    for ok_s in ["0", "0.0", "0.5", "1", "1.0"] {
        let row = format!(r#"{{"move":0,"t_s":0.0,"s":{ok_s},"joints":null,"tcp":null}}"#);
        one_row(&row).unwrap_or_else(|e| panic!("s={ok_s} 应合法：{e}"));
    }

    // 同 move 时间倒退必须报可读 Err（带行号/字段/行文本）。
    let rewind = concat!(
        r#"{"move":0,"t_s":1.0,"s":0.5,"joints":[0,0,0,0,0,0],"tcp":null}"#,
        "\n",
        r#"{"move":0,"t_s":0.5,"s":0.5,"joints":[0,0,0,0,0,0],"tcp":null}"#,
        "\n"
    );
    let err = one_row(rewind).err().expect("同 move 时间倒退必须 Err");
    assert!(err.contains("第 2 行"), "{err}");
    assert!(err.contains("倒退"), "{err}");
    assert!(err.contains("t_s"), "{err}");

    // 允许相等（非降序）。
    let equal = concat!(
        r#"{"move":0,"t_s":1.0,"s":0.5,"joints":[1,0,0,0,0,0],"tcp":null}"#,
        "\n",
        r#"{"move":0,"t_s":1.0,"s":0.5,"joints":[2,0,0,0,0,0],"tcp":null}"#,
        "\n"
    );
    let t = one_row(equal).expect("相等时间允许");
    assert_eq!(t.points[0].t_s, 1.0);
    assert_eq!(t.points[1].t_s, 1.0);
    assert!(t.points.windows(2).all(|w| w[0].t_s <= w[1].t_s));

    // 跨 move 允许回号 / 段内 t_s 从 0 起，并保留 u64::MAX 分组用例。
    let cross = concat!(
        r#"{"move":18446744073709551615,"t_s":1.0,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
        "\n",
        r#"{"move":18446744073709551615,"t_s":2.0,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
        "\n",
        r#"{"move":0,"t_s":0.5,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
        "\n"
    );
    let t = one_row(cross).expect("跨 move 回号 + u64::MAX 必须合法");
    assert_eq!(t.move_count, 2);
    if usize::BITS >= 64 {
        assert_eq!(t.points[0].move_index, usize::MAX);
        assert_eq!(t.points[1].move_index, usize::MAX);
        assert_eq!(t.points[2].move_index, 0);
        assert_eq!(t.points[0].t_s, 1.0);
        assert_eq!(t.points[1].t_s, 2.0);
        assert_eq!(t.points[2].t_s, 2.5);
        assert_eq!(t.duration_s, 2.5);
    }
    assert!(t.points.windows(2).all(|w| w[0].t_s <= w[1].t_s));

    // 全局时间溢出仍必须 Err。
    let overflow = concat!(
        r#"{"move":0,"t_s":1e308,"s":0.0,"joints":null,"tcp":null}"#,
        "\n",
        r#"{"move":1,"t_s":1e308,"s":0.0,"joints":null,"tcp":null}"#,
        "\n"
    );
    let err = one_row(overflow).err().expect("全局时间溢出必须 Err");
    assert!(err.contains("溢出"), "{err}");
}

#[test]
fn to_jsonl_roundtrip_is_pointwise_identical_across_moves() {
    let text = concat!(
        r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":0,"y":0,"z":0,"w":0,"p":0,"r":0}}"#,
        "\n",
        r#"{"move":0,"t_s":0.25,"s":0.5,"joints":null,"tcp":null}"#,
        "\n",
        r#"{"move":0,"t_s":0.5,"s":1.0,"joints":[1,2,3,4,5,6],"tcp":null}"#,
        "\n",
        r#"{"move":1,"t_s":0.0,"s":0.0,"joints":[1,2,3,4,5,6],"tcp":{"x":10,"y":20,"z":30,"w":1,"p":2,"r":3}}"#,
        "\n",
        r#"{"move":1,"t_s":0.5,"s":1.0,"joints":[6,5,4,3,2,1],"tcp":null}"#,
        "\n"
    );
    let first = one_row(text).expect("正控 JSONL 合法");
    let encoded = first.to_jsonl();
    let second = Traj::from_jsonl_str(&encoded, "roundtrip").expect("to_jsonl 输出必须能读回");
    assert_eq!(second.points.len(), first.points.len());
    assert_eq!(second.move_count, first.move_count);
    assert_eq!(second.duration_s, first.duration_s);
    for (a, b) in first.points.iter().zip(second.points.iter()) {
        assert_eq!(a.t_s, b.t_s, "时间必须逐点一致");
        assert_eq!(a.s, b.s);
        assert_eq!(a.move_index, b.move_index);
        assert_eq!(a.joints, b.joints);
        assert_eq!(a.tcp, b.tcp);
        assert_eq!(a.tcp_wpr, b.tcp_wpr);
    }
}

#[test]
fn rejects_empty_malformed_and_human_only_without_panicking() {
    for text in [
        "",
        "   \n\n",
        "note: only human line\n",
        "{not json",
        "{\"move\":0",
    ] {
        let err = one_row(text).err().expect("没有合法 JSON 行必须 Err");
        assert!(
            err.contains("没有采样点") || err.contains("解析失败"),
            "错误信息应可读：{err}"
        );
    }
}
