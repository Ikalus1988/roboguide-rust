//! `validate_chunk` MCP 工具入参边界回归（issue #231）。
//!
//! 通过真实 `rgx mcp` JSON-RPC stdio 子进程验证：
//! - 可选字符串字段（limits_file/robot_mesh/obstacle）存在但错类型必须 `isError: true`
//!   且错误点名字段，绝不静默当 `None` 产出 SKIPPED/INCOMPLETE 报告；缺省/null 兼容，
//!   合法字符串路径正控；
//! - `joints` 非数组/帧非数组/长度错/值非数字在加载模型前返回带 frame/axis 的可读错误；
//! - 坏 joints 或坏可选字段 + 无效 model 时优先报入参错（证明未加载模型）；
//! - 数值参数仍走 `mcp::*_arg` 严格校验；缺省/null/未知字段保持兼容；合法报告字段不变。

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

fn fixture(rel: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

struct McpChild {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpChild {
    fn spawn() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn rgx mcp");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    fn write_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{line}").expect("write request");
        stdin.flush().expect("flush request");
    }

    fn read_response(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read response");
        assert!(n > 0, "mcp closed stdout before responding");
        serde_json::from_str(&line).expect("response JSON")
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args}
        });
        self.write_raw(&req.to_string());
        let resp = self.read_response();
        assert_eq!(resp["id"], json!(id), "{resp}");
        resp
    }

    fn close(mut self) {
        drop(self.stdin.take());
        let out = self.child.wait_with_output().expect("wait child");
        assert!(
            out.status.success(),
            "rgx mcp exit {:?} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn expect_error_with(resp: &Value, needle: &str, ctx: &str) -> String {
    assert_eq!(
        resp["result"]["isError"],
        json!(true),
        "{ctx}: must be isError (not a silent INCOMPLETE report): {resp}"
    );
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: no text in {resp}"))
        .to_string();
    assert!(
        text.contains(needle),
        "{ctx}: error text must mention `{needle}`: {text}"
    );
    assert!(
        !text.contains("\"sections\""),
        "{ctx}: error must not carry a partial report: {text}"
    );
    text
}

fn expect_report(resp: &Value, ctx: &str) -> Value {
    assert_eq!(resp["result"]["isError"], json!(false), "{ctx}: {resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: no text in {resp}"));
    let report: Value = serde_json::from_str(text).expect("report JSON");
    let mut keys: Vec<&str> = report
        .as_object()
        .expect("report object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "exit_code",
            "failures",
            "first_failure",
            "frames",
            "model",
            "notes",
            "sections",
            "skipped_sections",
            "total_failures",
            "verdict",
        ],
        "{ctx}: report fields must stay unchanged: {report}"
    );
    report
}

fn base_args() -> Value {
    json!({
        "model": fixture("synth6-3d.def"),
        "joints": [[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
    })
}

const OPTIONAL_FIELDS: [&str; 3] = ["limits_file", "robot_mesh", "obstacle"];

#[test]
fn optional_string_fields_reject_wrong_types_not_silently_skipped() {
    let mut mcp = McpChild::spawn();
    let bad_values: [Value; 6] = [
        json!(123),
        json!(1.5),
        json!(true),
        json!([]),
        json!(["x"]),
        json!({"path": "x"}),
    ];
    for field in OPTIONAL_FIELDS {
        for (i, bad) in bad_values.iter().enumerate() {
            let mut args = base_args();
            args[field] = bad.clone();
            let resp = mcp.call("validate_chunk", args);
            expect_error_with(&resp, field, &format!("{field}={bad} #{i}"));
        }
    }
    mcp.close();
}

#[test]
fn optional_string_fields_accept_absent_null_and_valid_paths() {
    let mut mcp = McpChild::spawn();
    let base = base_args();

    // 缺省 → None：仍是原有 INCOMPLETE 报告（四项全 SKIPPED）。
    let absent = expect_report(&mcp.call("validate_chunk", base.clone()), "absent optional");
    assert_eq!(absent["frames"], json!(1), "{absent}");
    assert_eq!(absent["verdict"], json!("INCOMPLETE"), "{absent}");
    assert_eq!(absent["exit_code"], json!(3), "{absent}");
    assert_eq!(absent["first_failure"], Value::Null, "{absent}");
    assert_eq!(absent["failures"], json!([]), "{absent}");
    assert_eq!(absent["total_failures"], json!(0), "{absent}");
    assert_eq!(
        absent["skipped_sections"],
        json!(["limits", "self_collision", "tool_collision", "smoothness"]),
        "{absent}"
    );
    assert!(
        absent["model"].as_str().is_some_and(|s| !s.is_empty()),
        "{absent}"
    );
    assert!(absent["notes"].is_array(), "{absent}");
    for sec in ["limits", "self_collision", "tool_collision", "smoothness"] {
        assert_eq!(
            absent["sections"][sec]["status"],
            json!("SKIPPED"),
            "{sec}: {absent}"
        );
        assert!(
            absent["sections"][sec]["detail"].is_string(),
            "{sec}: {absent}"
        );
    }

    // 三个字段显式 null 兼容：报告与缺省逐字段相同。
    let mut nulled = base.clone();
    for field in OPTIONAL_FIELDS {
        nulled[field] = Value::Null;
    }
    let null_report = expect_report(&mcp.call("validate_chunk", nulled), "null optional");
    assert_eq!(null_report, absent, "null/缺省应同口径 None");

    // 未知字段保持忽略，不破坏现有调用方。
    let mut unknown = base.clone();
    unknown["check_adjacent"] = json!(true);
    unknown["unknown_field"] = json!({"foo": [1, 2, 3]});
    let unknown_report = expect_report(&mcp.call("validate_chunk", unknown), "unknown fields");
    assert_eq!(unknown_report, absent, "未知字段必须忽略");

    // 合法字符串路径正控：四项都跑且过 → PASS/0。
    let clean_frame = json!([-49.6, 109.6, 114.4, 63.9, 60.5, 51.8]);
    let positive = json!({
        "model": fixture("synth6-3d.def"),
        "joints": [clean_frame],
        "limits_file": fixture("limits_synth6.json"),
        "robot_mesh": fixture("rig_synth_clear.json"),
        "obstacle": fixture("obstacle_box_far_synth.json"),
        "max_jump_deg": 200.0,
    });
    let report = expect_report(&mcp.call("validate_chunk", positive), "all valid");
    assert_eq!(report["verdict"], json!("PASS"), "{report}");
    assert_eq!(report["exit_code"], json!(0), "{report}");
    assert_eq!(report["frames"], json!(1), "{report}");
    assert_eq!(report["first_failure"], Value::Null, "{report}");
    assert_eq!(report["skipped_sections"], json!([]), "{report}");
    for sec in ["limits", "self_collision", "tool_collision", "smoothness"] {
        assert_eq!(
            report["sections"][sec]["status"],
            json!("PASS"),
            "{sec}: {report}"
        );
    }
    // 仅给合法字符串 limits_file 正控：该项跑过，其余仍 SKIPPED。
    let only_limits = expect_report(
        &mcp.call(
            "validate_chunk",
            json!({
                "model": fixture("synth6-3d.def"),
                "joints": [clean_frame],
                "limits_file": fixture("limits_synth6.json"),
            }),
        ),
        "limits only",
    );
    assert_eq!(
        only_limits["sections"]["limits"]["status"],
        json!("PASS"),
        "{only_limits}"
    );
    assert_eq!(
        only_limits["skipped_sections"],
        json!(["self_collision", "tool_collision", "smoothness"]),
        "{only_limits}"
    );

    // 空串按路径可读错误（不静默 SKIPPED，也不产出报告）。
    let mut empty = base;
    empty["limits_file"] = json!("");
    let resp = mcp.call("validate_chunk", empty);
    expect_error_with(&resp, "cannot read", "empty limits_file path");
    mcp.close();
}

#[test]
fn joints_strict_shape_and_precedence_before_model_load() {
    let mut mcp = McpChild::spawn();
    let bad_model = "/definitely/not/a/real/model.def";

    // 必需字段缺失 / 错类型。
    for (ctx, args, needle) in [
        (
            "missing model",
            json!({"joints": [[0, 0, 0, 0, 0, 0]]}),
            "model",
        ),
        (
            "null model",
            json!({"model": null, "joints": [[0, 0, 0, 0, 0, 0]]}),
            "model",
        ),
        (
            "non-string model",
            json!({"model": 123, "joints": [[0, 0, 0, 0, 0, 0]]}),
            "model",
        ),
        (
            "missing joints",
            json!({"model": fixture("synth6-3d.def")}),
            "joints",
        ),
        (
            "null joints",
            json!({"model": fixture("synth6-3d.def"), "joints": null}),
            "joints",
        ),
        (
            "non-array joints",
            json!({"model": fixture("synth6-3d.def"), "joints": "abc"}),
            "joints",
        ),
        (
            "object joints",
            json!({"model": fixture("synth6-3d.def"), "joints": {}}),
            "joints",
        ),
    ] {
        let resp = mcp.call("validate_chunk", args);
        expect_error_with(&resp, needle, ctx);
    }

    // 帧错形 / 长度错 / 值错类型：错误必须带 frame/axis 序号。
    let cases: [(&str, Value, &[&str]); 6] = [
        ("frame not array", json!(["not-a-frame"]), &["frame 0"]),
        ("frame scalar", json!([0]), &["frame 0"]),
        (
            "len 5 at frame 1",
            json!([[0, 0, 0, 0, 0, 0], [0, 0, 0, 0, 0]]),
            &["frame 1", "6"],
        ),
        (
            "len 7 at frame 0",
            json!([[0, 0, 0, 0, 0, 0, 0]]),
            &["frame 0", "6"],
        ),
        (
            "string axis",
            json!([[0, 0, 0, 0, 0, 0], [0, 0, 0, "x", 0, 0]]),
            &["frame 1", "axis 4"],
        ),
        (
            "null/bool axes",
            json!([[0, null, true, 0, 0, 0]]),
            &["frame 0", "axis 2"],
        ),
    ];
    for (ctx, joints, needles) in cases {
        let mut args = base_args();
        args["joints"] = joints.clone();
        let resp = mcp.call("validate_chunk", args);
        let text = expect_error_with(&resp, needles[0], ctx);
        for needle in &needles[1..] {
            assert!(text.contains(needle), "{ctx}: missing `{needle}`: {text}");
        }
        // 坏 joints + 无效 model：必须先报 joints（证明未加载模型）。
        let args = json!({"model": bad_model, "joints": joints});
        let resp = mcp.call("validate_chunk", args);
        let text = expect_error_with(&resp, needles[0], &format!("{ctx} + bad model"));
        assert!(
            !text.contains(bad_model),
            "{ctx}: model error leaked: {text}"
        );
    }

    // 有效 joints + 无效 model：仍报 model 错，不误报 joints。
    let resp = mcp.call(
        "validate_chunk",
        json!({"model": bad_model, "joints": [[0, 0, 0, 0, 0, 0]]}),
    );
    let text = expect_error_with(&resp, "model", "valid joints + bad model");
    assert!(
        text.contains(bad_model) || text.contains("cannot"),
        "{text}"
    );
    assert!(!text.contains("frame 0"), "{text}");

    // 坏可选字段 + 无效 model：先报字段错（未进入 model 解析）。
    let resp = mcp.call(
        "validate_chunk",
        json!({"model": bad_model, "joints": [[0, 0, 0, 0, 0, 0]], "robot_mesh": true}),
    );
    let text = expect_error_with(&resp, "robot_mesh", "bad robot_mesh + bad model");
    assert!(!text.contains(bad_model), "{text}");

    mcp.close();
}

#[test]
fn numeric_args_and_schema_stay_strict_and_unchanged() {
    let mut mcp = McpChild::spawn();
    for (field, value) in [
        ("max_jump_deg", json!("bad")),
        ("max_jump_deg", json!(0)),
        ("max_jump_deg", json!(-1)),
        ("gap", json!(-5)),
        ("gap", json!("bad")),
        ("tcp_radius_mm", json!(0)),
        ("tcp_radius_mm", json!(-1)),
        ("tcp_radius_mm", json!("bad")),
    ] {
        let mut args = base_args();
        args[field] = value.clone();
        let resp = mcp.call("validate_chunk", args);
        expect_error_with(&resp, field, &format!("numeric {field}={value}"));
    }
    // null 仍走默认值正控。
    let mut args = base_args();
    args["max_jump_deg"] = Value::Null;
    args["gap"] = Value::Null;
    args["tcp_radius_mm"] = Value::Null;
    let report = expect_report(&mcp.call("validate_chunk", args), "null numeric defaults");
    assert_eq!(report["verdict"], json!("INCOMPLETE"), "{report}");

    // schema 字段未变（required 与属性名/默认保持）。
    let req = json!({"jsonrpc": "2.0", "id": 99, "method": "tools/list", "params": {}});
    mcp.write_raw(&req.to_string());
    let resp = mcp.read_response();
    let tool = resp["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .find(|t| t["name"] == "validate_chunk")
        .expect("validate_chunk tool");
    let schema = &tool["inputSchema"];
    assert_eq!(schema["required"], json!(["model", "joints"]), "{schema}");
    let mut props: Vec<&str> = schema["properties"]
        .as_object()
        .expect("properties")
        .keys()
        .map(String::as_str)
        .collect();
    props.sort_unstable();
    assert_eq!(
        props,
        vec![
            "gap",
            "joints",
            "limits_file",
            "max_jump_deg",
            "model",
            "obstacle",
            "robot_mesh",
            "tcp_radius_mm",
        ],
        "{schema}"
    );
    assert_eq!(schema["properties"]["gap"]["default"], json!(0), "{schema}");
    assert_eq!(
        schema["properties"]["tcp_radius_mm"]["default"],
        json!(20),
        "{schema}"
    );
    mcp.close();
}
