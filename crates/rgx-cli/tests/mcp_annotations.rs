//! `rgx mcp` 工具元数据（`title` + `annotations`）的子进程集成测试。
//!
//! 走真实 stdio 子进程与 JSON-RPC（不 mock 内部函数）：
//! 1. `initialize` → `notifications/initialized` → `tools/list`：15 个工具、name 唯一、
//!    `title` 非空、`annotations` 四字段齐全且为 bool；
//! 2. 口径区分 14 个只读工具与 `emit_ls`：`emit_ls` 的 `out`/`pr_table_out` 会落盘，
//!    必须标 `readOnlyHint=false` / `destructiveHint=true`，不得混进只读组；
//! 3. 校验 helper 本身有牙：缺 annotations / 类型不是 bool / 只读标错 / 数量错 /
//!    标题空 / name 重复都必须判失败；
//! 4. 抽样 `tools/call` 回归（`parse_ls` 正常返回、未知工具仍是 `isError=true`）。
//!
//! 本测试只用 stdin/stdout 与只读夹具，不写仓库文件、不联网、不调用外部命令。

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

/// 15 个工具的期望元数据：(name, title, readOnlyHint)。
///
/// `emit_ls` 单独为 `readOnlyHint=false`：它暴露 `out`/`pr_table_out`，会原子写盘
/// （包括覆写已存在目标文件），不能当纯只读工具。
const EXPECTED: [(&str, &str, bool); 15] = [
    ("list_models", "列出机器人机型", true),
    ("fk", "正运动学 FK", true),
    ("ik", "逆运动学 IK", true),
    ("parse_ls", "解析 .ls 程序", true),
    ("sample_program", "采样程序轨迹", true),
    ("check_collision", "刀尖碰撞检查", true),
    ("diff_golden", "金标准差分", true),
    ("check_program", "程序一页体检", true),
    ("check_batch", "程序批量体检", true),
    ("scan", "备份保真扫描", true),
    ("emit_ls", "生成 .ls 文本（可选落盘）", false),
    ("validate_chunk", "动作块安全裁判", true),
    ("compat_ls", "RG 装载兼容性检查", true),
    ("diff_rg", "RG 报告逐字段对拍", true),
    ("studio_apply_ops", "工作台事务补丁", true),
];

fn fixture(rel: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

fn assert_no_panic(out: &Output, ctx: &str) {
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        !text.contains("panicked at") && !text.contains("thread 'main' panicked"),
        "{ctx}: 子进程 panic:\n{text}"
    );
}

/// 起一个真实 `rgx mcp` 子进程，按行喂 JSON-RPC 请求，关 stdin 后收集响应行。
fn run_mcp_session(requests: &[Value]) -> (Vec<Value>, Output) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("mcp stdin");
        for req in requests {
            writeln!(stdin, "{req}").expect("write request");
        }
        stdin.flush().expect("flush requests");
    }
    // 关闭 stdin：stdio 主循环应在 EOF 后自行退出（退出码 0）。
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait rgx mcp");
    assert_no_panic(&out, "rgx mcp");
    assert!(
        out.status.success(),
        "rgx mcp 退出码应为 0，实际 {:?}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout.clone()).expect("stdout utf8");
    let responses = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str::<Value>(line).expect("每行响应必须是 JSON"))
        .collect::<Vec<_>>();
    (responses, out)
}

/// 校验 `tools/list` 的 `result`（`{ "tools": [...] }`）：元数据必须完整且口径正确。
///
/// 返回 `Err` 而不是直接 panic，便于负例测试证明校验逻辑确实有牙。
fn check_tools_result(result: &Value) -> Result<(), String> {
    let tools = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| "result.tools 缺失或不是数组".to_string())?;
    if tools.len() != EXPECTED.len() {
        return Err(format!(
            "工具数量应为 {}，实际 {}",
            EXPECTED.len(),
            tools.len()
        ));
    }
    let mut seen = BTreeSet::new();
    for (i, tool) in tools.iter().enumerate() {
        let obj = tool
            .as_object()
            .ok_or_else(|| format!("tools[{i}] 不是对象"))?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("tools[{i}] 缺 name"))?;
        if name.is_empty() {
            return Err(format!("tools[{i}] name 为空"));
        }
        if !seen.insert(name.to_string()) {
            return Err(format!("工具 name 重复: {name}"));
        }
        let expected = EXPECTED
            .iter()
            .find(|(n, _, _)| *n == name)
            .ok_or_else(|| format!("出现未预期工具: {name}"))?;

        // 既有字段不得因追加元数据而丢失。
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{name} 缺 description"))?;
        if description.trim().is_empty() {
            return Err(format!("{name} description 为空"));
        }
        let schema = obj
            .get("inputSchema")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{name} 缺 inputSchema 对象"))?;
        if schema.get("type").and_then(Value::as_str) != Some("object") {
            return Err(format!("{name} inputSchema.type 应为 object"));
        }

        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{name} 缺 title"))?;
        if title.trim().is_empty() {
            return Err(format!("{name} title 为空"));
        }
        if title != expected.1 {
            return Err(format!(
                "{name} title 应为 `{}`，实际 `{title}`",
                expected.1
            ));
        }

        let annotations = obj
            .get("annotations")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{name} 缺 annotations 对象"))?;
        let bool_field = |key: &str| -> Result<bool, String> {
            annotations
                .get(key)
                .and_then(Value::as_bool)
                .ok_or_else(|| format!("{name} annotations.{key} 缺失或不是 bool"))
        };
        let read_only = bool_field("readOnlyHint")?;
        let destructive = bool_field("destructiveHint")?;
        let idempotent = bool_field("idempotentHint")?;
        let open_world = bool_field("openWorldHint")?;

        if read_only != expected.2 {
            return Err(format!(
                "{name} readOnlyHint 应为 {}，实际 {read_only}",
                expected.2
            ));
        }
        let want_destructive = !expected.2;
        if destructive != want_destructive {
            return Err(format!(
                "{name} destructiveHint 应为 {want_destructive}，实际 {destructive}"
            ));
        }
        if !idempotent {
            return Err(format!("{name} idempotentHint 应为 true"));
        }
        if open_world {
            return Err(format!("{name} openWorldHint 应为 false"));
        }
    }
    for (name, _, _) in EXPECTED {
        if !seen.contains(name) {
            return Err(format!("缺少工具 {name}"));
        }
    }
    Ok(())
}

fn fetch_tools_list_result() -> Value {
    let (responses, _out) = run_mcp_session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ]);
    responses
        .iter()
        .find(|r| r["id"] == json!(2))
        .map(|r| r["result"].clone())
        .unwrap_or_else(|| panic!("没有 tools/list 响应: {responses:?}"))
}

#[test]
fn initialize_and_tools_list_include_titles_and_annotations() {
    let (responses, _out) = run_mcp_session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ]);
    // 通知没有响应：两条请求响应 + 零条通知响应。
    assert_eq!(responses.len(), 2, "响应条数不对: {responses:?}");

    let init = responses
        .iter()
        .find(|r| r["id"] == json!(1))
        .expect("initialize 响应");
    assert_eq!(init["result"]["serverInfo"]["name"], json!("rgx"));
    let version = init["result"]["serverInfo"]["version"]
        .as_str()
        .expect("serverInfo.version 必须是非空字符串");
    assert!(!version.is_empty());
    assert_eq!(init["result"]["protocolVersion"], json!("2024-11-05"));
    let instructions = init["result"]["instructions"]
        .as_str()
        .expect("instructions 仍须存在");
    assert!(!instructions.is_empty(), "instructions 不得为空");

    let list = responses
        .iter()
        .find(|r| r["id"] == json!(2))
        .expect("tools/list 响应");
    let tools = list["result"]["tools"].as_array().expect("tools 数组");
    assert_eq!(tools.len(), 15, "工具数必须仍是 15");
    // 工具名唯一且与 15 个已知名单完全一致。
    let names: BTreeSet<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let expected_names: BTreeSet<&str> = EXPECTED.iter().map(|(n, _, _)| *n).collect();
    assert_eq!(names, expected_names, "工具名单与期望不一致");

    // 完整元数据校验（title + annotations 全字段/类型/口径）。
    check_tools_result(&list["result"]).expect("真实 tools/list 必须通过元数据校验");

    // 显式钉住 14 只读 + emit_ls 的唯一例外，防止被统一标成 true。
    let by_name = |name: &str| {
        tools
            .iter()
            .find(|t| t["name"] == json!(name))
            .unwrap_or_else(|| panic!("缺工具 {name}"))
    };
    let emit = by_name("emit_ls");
    assert_eq!(emit["annotations"]["readOnlyHint"], json!(false));
    assert_eq!(emit["annotations"]["destructiveHint"], json!(true));
    assert_eq!(emit["annotations"]["idempotentHint"], json!(true));
    assert_eq!(emit["annotations"]["openWorldHint"], json!(false));
    for (name, _, read_only) in EXPECTED {
        if !read_only {
            continue;
        }
        let t = by_name(name);
        assert_eq!(t["annotations"]["readOnlyHint"], json!(true), "{name}");
        assert_eq!(t["annotations"]["destructiveHint"], json!(false), "{name}");
        assert_eq!(t["annotations"]["idempotentHint"], json!(true), "{name}");
        assert_eq!(t["annotations"]["openWorldHint"], json!(false), "{name}");
        assert!(
            t["title"].as_str().is_some_and(|s| !s.trim().is_empty()),
            "{name} title 必须非空"
        );
    }
}

#[test]
fn metadata_validator_rejects_missing_wrong_typed_and_misclassified() {
    let real = fetch_tools_list_result();
    check_tools_result(&real).expect("基线真实结果必须通过（保证负例不是恒真）");

    // 1) 缺 annotations。
    let mut bad = real.clone();
    bad["tools"][0]
        .as_object_mut()
        .expect("tool object")
        .remove("annotations");
    let err = check_tools_result(&bad).expect_err("缺 annotations 必须判失败");
    assert!(err.contains("annotations"), "{err}");

    // 2) readOnlyHint 不是 bool（字符串 "true" 不得蒙混过关）。
    let mut bad = real.clone();
    bad["tools"][0]["annotations"]["readOnlyHint"] = json!("true");
    let err = check_tools_result(&bad).expect_err("非 bool readOnlyHint 必须判失败");
    assert!(err.contains("readOnlyHint"), "{err}");

    // 3) destructiveHint 不是 bool。
    let mut bad = real.clone();
    bad["tools"][0]["annotations"]["destructiveHint"] = json!(0);
    let err = check_tools_result(&bad).expect_err("非 bool destructiveHint 必须判失败");
    assert!(err.contains("destructiveHint"), "{err}");

    let emit_idx = real["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .position(|t| t["name"] == json!("emit_ls"))
        .expect("emit_ls 存在");

    // 4) emit_ls 被误标 readOnlyHint=true。
    let mut bad = real.clone();
    bad["tools"][emit_idx]["annotations"]["readOnlyHint"] = json!(true);
    let err = check_tools_result(&bad).expect_err("emit_ls 标只读必须判失败");
    assert!(
        err.contains("emit_ls") && err.contains("readOnlyHint"),
        "{err}"
    );

    // 5) emit_ls 被误标 destructiveHint=false。
    let mut bad = real.clone();
    bad["tools"][emit_idx]["annotations"]["destructiveHint"] = json!(false);
    let err = check_tools_result(&bad).expect_err("emit_ls 非破坏标错必须判失败");
    assert!(
        err.contains("emit_ls") && err.contains("destructiveHint"),
        "{err}"
    );

    // 6) 只读工具被误标 readOnlyHint=false。
    let list_models_idx = real["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .position(|t| t["name"] == json!("list_models"))
        .expect("list_models 存在");
    let mut bad = real.clone();
    bad["tools"][list_models_idx]["annotations"]["readOnlyHint"] = json!(false);
    let err = check_tools_result(&bad).expect_err("只读工具标非只读必须判失败");
    assert!(err.contains("list_models"), "{err}");

    // 7) title 为空 / 缺失。
    let mut bad = real.clone();
    bad["tools"][1]["title"] = json!("   ");
    let err = check_tools_result(&bad).expect_err("空 title 必须判失败");
    assert!(err.contains("title"), "{err}");
    let mut bad = real.clone();
    bad["tools"][1]
        .as_object_mut()
        .expect("tool object")
        .remove("title");
    let err = check_tools_result(&bad).expect_err("缺 title 必须判失败");
    assert!(err.contains("title"), "{err}");

    // 8) 数量错（14 个）必须判失败。
    let mut bad = real.clone();
    bad["tools"].as_array_mut().expect("tools array").pop();
    let err = check_tools_result(&bad).expect_err("只有 14 个工具必须判失败");
    assert!(err.contains("15") && err.contains("14"), "{err}");

    // 9) name 重复必须判失败。
    let mut bad = real.clone();
    bad["tools"][1]["name"] = json!("list_models");
    let err = check_tools_result(&bad).expect_err("重复 name 必须判失败");
    assert!(err.contains("重复"), "{err}");

    // 10) 元数据之外既有字段缺失（inputSchema）也不放过。
    let mut bad = real.clone();
    bad["tools"][0]
        .as_object_mut()
        .expect("tool object")
        .remove("inputSchema");
    let err = check_tools_result(&bad).expect_err("缺 inputSchema 必须判失败");
    assert!(err.contains("inputSchema"), "{err}");
}

#[test]
fn tools_call_regression_still_works_after_metadata() {
    let fixture_path = fixture("program_synth.ls");
    let (responses, _out) = run_mcp_session(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "parse_ls", "arguments": {"path": fixture_path}}
        }),
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "definitely_not_a_tool", "arguments": {}}
        }),
    ]);
    assert_eq!(responses.len(), 4, "应收到 4 条响应: {responses:?}");

    // tools/list 仍然完整（与独立测试一致）。
    let list = responses
        .iter()
        .find(|r| r["id"] == json!(2))
        .expect("tools/list 响应");
    check_tools_result(&list["result"]).expect("tools/list 仍应通过校验");

    // 抽样正例：parse_ls 真跑夹具，行为未被元数据改动。
    let call = responses
        .iter()
        .find(|r| r["id"] == json!(3))
        .expect("parse_ls 响应");
    assert_eq!(call["result"]["isError"], json!(false), "{call}");
    let text = call["result"]["content"][0]["text"]
        .as_str()
        .expect("parse_ls 必须返回文本载荷");
    let payload: Value = serde_json::from_str(text).expect("parse_ls 载荷必须是 JSON");
    assert_eq!(payload["program"], json!("RGX_SYNTH"));
    assert_eq!(payload["positions_lost"], json!(0));
    assert!(
        payload["motions"].as_u64().unwrap_or(0) >= 3,
        "parse_ls 仍应数出运动语句: {payload}"
    );

    // 抽样负例：未知工具仍走 `isError=true`，不因多出元数据而变成成功。
    let unknown = responses
        .iter()
        .find(|r| r["id"] == json!(4))
        .expect("未知工具响应");
    assert_eq!(unknown["result"]["isError"], json!(true), "{unknown}");
    let text = unknown["result"]["content"][0]["text"]
        .as_str()
        .expect("未知工具错误文本");
    assert!(
        text.contains("unknown tool: definitely_not_a_tool"),
        "错误文本应点名未知工具: {text}"
    );
}
