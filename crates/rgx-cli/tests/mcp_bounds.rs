//! `rgx mcp` 常驻服务数值边界与 DoS 防御回归。
//!
//! 通过真实 JSON-RPC stdio 子进程发 `tools/call`：
//! - 非法/爆炸输入必须快速返回 `isError: true` 且错误文本点名对应字段
//!   （小请求走绝对耗时上限；100,001 帧大载荷相对同尺寸 JSON 解析基线判定）；
//! - 合法参数（含边界值）行为保持兼容；
//! - 正常模型缓存复用路径（W2 #115）不在本文件重复，由 `mcp_cache.rs` 覆盖。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn fixture(rel: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

fn tmpdir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-mcp-bounds-{case}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir tmp");
    dir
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

    fn call(&mut self, tool: &str, args: Value) -> (Value, Duration) {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args}
        });
        // 序列化不算服务端响应耗时（超长输入用例尤需如此）。
        let line = req.to_string();
        let t0 = Instant::now();
        self.write_raw(&line);
        let resp = self.read_response();
        let elapsed = t0.elapsed();
        assert_eq!(resp["id"], json!(id), "{resp}");
        (resp, elapsed)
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

fn expect_error_within(resp: &Value, elapsed: Duration, field: &str, ctx: &str, limit: Duration) {
    assert_eq!(resp["result"]["isError"], json!(true), "{ctx}: {resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: no text in {resp}"));
    assert!(
        text.contains(field),
        "{ctx}: error text must mention `{field}`: {text}"
    );
    assert!(
        elapsed < limit,
        "{ctx}: rejection took {elapsed:?} (must be <{limit:?}, proving no allocation/loop)"
    );
}

fn expect_error(resp: &Value, elapsed: Duration, field: &str, ctx: &str) {
    expect_error_within(resp, elapsed, field, ctx, Duration::from_millis(100));
}

fn expect_error_fast(resp: &Value, elapsed: Duration, field: &str, ctx: &str) {
    expect_error_within(resp, elapsed, field, ctx, Duration::from_millis(200));
}

fn expect_ok(resp: &Value, ctx: &str) -> Value {
    assert_eq!(resp["result"]["isError"], json!(false), "{ctx}: {resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: no text in {resp}"));
    serde_json::from_str(text).expect("payload JSON")
}

#[test]
fn ik_rejects_out_of_range_max_seeds_fast() {
    let mut mcp = McpChild::spawn();
    let model = fixture("synth6-3d.def");
    for (i, bad) in [json!(1_000_000), json!(0), json!(-1)]
        .into_iter()
        .enumerate()
    {
        let resp = mcp.call(
            "ik",
            json!({
                "model": model,
                "pose": {"x": 465.0, "y": 0.0, "z": 365.0},
                "max_seeds": bad,
            }),
        );
        expect_error(
            &resp.0,
            resp.1,
            "max_seeds",
            &format!("ik bad max_seeds #{i}"),
        );
    }
    // 合法参数回归（边界内）。
    let (resp, _) = mcp.call(
        "ik",
        json!({
            "model": model,
            "pose": {"x": 465.0, "y": 0.0, "z": 365.0},
            "max_seeds": 8,
        }),
    );
    expect_ok(&resp, "ik max_seeds=8");
    mcp.close();
}

#[test]
fn sample_program_rejects_bad_dt_and_assume_fast() {
    let mut mcp = McpChild::spawn();
    let path = fixture("moves_synth.json");
    for (i, dt) in [json!(1e-6), json!(0), json!(-1), json!(0.4)]
        .into_iter()
        .enumerate()
    {
        let (resp, elapsed) = mcp.call("sample_program", json!({"path": path, "dt_ms": dt}));
        expect_error(&resp, elapsed, "dt_ms", &format!("dt_ms case #{i}"));
    }
    for (i, assume) in [json!(0), json!(-5)].into_iter().enumerate() {
        let (resp, elapsed) = mcp.call(
            "sample_program",
            json!({"path": path, "dt_ms": 50, "assume_seconds": assume}),
        );
        expect_error(
            &resp,
            elapsed,
            "assume_seconds",
            &format!("assume_seconds case #{i}"),
        );
    }
    // 合法参数回归。
    let (resp, _) = mcp.call("sample_program", json!({"path": path, "dt_ms": 50}));
    let v = expect_ok(&resp, "sample_program dt_ms=50");
    assert!(v["samples"].as_u64().unwrap_or(0) > 0, "{v}");
    // 最小步长边界也允许（只要总点数在上限内）。
    let (resp, _) = mcp.call("sample_program", json!({"path": path, "dt_ms": 0.5}));
    let v = expect_ok(&resp, "sample_program dt_ms=0.5");
    assert!(v["samples"].as_u64().unwrap_or(0) > 0, "{v}");
    mcp.close();
}

#[test]
fn sample_program_rejects_excessive_total_samples_before_allocating() {
    let dir = tmpdir("samples");
    let moves = dir.join("long.json");
    std::fs::write(
        &moves,
        r#"{"moves":[{"kind":"J","from":[0,0,0,0,0,0],"to":[30,0,0,0,0,0],"seconds":1000.0,"term":"FINE"}]}"#,
    )
    .expect("write moves");
    let mut mcp = McpChild::spawn();
    let (resp, elapsed) = mcp.call(
        "sample_program",
        json!({"path": moves.to_string_lossy(), "dt_ms": 0.5}),
    );
    expect_error(&resp, elapsed, "too many samples", "total sample cap");
    mcp.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_collision_rejects_bad_radius_and_gap_fast() {
    let mut mcp = McpChild::spawn();
    let base = json!({
        "path": fixture("program_synth.ls"),
        "obstacle": fixture("obstacle_box_far_synth.json"),
        "dt_ms": 50
    });
    for (field, value) in [
        ("tcp_radius_mm", json!(0)),
        ("tcp_radius_mm", json!(-1)),
        ("gap_mm", json!(-1)),
    ] {
        let mut args = base.clone();
        args[field] = value;
        let (resp, elapsed) = mcp.call("check_collision", args);
        expect_error(&resp, elapsed, field, &format!("check_collision {field}"));
    }
    // 合法参数（gap_mm=0 边界）回归。
    let mut args = base.clone();
    args["gap_mm"] = json!(0);
    let (resp, _) = mcp.call("check_collision", args);
    let v = expect_ok(&resp, "check_collision gap=0");
    assert!(v["collision"].is_object(), "{v}");
    mcp.close();
}

#[test]
fn diff_golden_rejects_negative_tolerances_fast() {
    let mut mcp = McpChild::spawn();
    let golden = fixture("golden_synth.json");
    for (field, value) in [("joint_tol_deg", json!(-0.1)), ("cycle_tol_pct", json!(-1))] {
        let mut args = json!({"a": golden, "b": golden});
        args[field] = value;
        let (resp, elapsed) = mcp.call("diff_golden", args);
        expect_error(&resp, elapsed, field, &format!("diff_golden {field}"));
    }
    // 合法零公差也可用（非负），正常回归。
    let (resp, _) = mcp.call(
        "diff_golden",
        json!({"a": golden, "b": golden, "joint_tol_deg": 0.0, "cycle_tol_pct": 0.0}),
    );
    let v = expect_ok(&resp, "diff_golden zero tolerances");
    assert_eq!(v["clean"], json!(true), "{v}");
    mcp.close();
}

#[test]
fn fk_and_ik_reject_wrong_types_without_panic() {
    let mut mcp = McpChild::spawn();
    let model = fixture("synth6-3d.def");
    let (resp, _) = mcp.call(
        "fk",
        json!({"model": model, "joints": ["NaN", 0, 0, 0, 0, 0]}),
    );
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    let (resp, _) = mcp.call(
        "ik",
        json!({"model": model, "pose": {"x": "NaN", "y": 0, "z": 0}}),
    );
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    let (resp, _) = mcp.call(
        "ik",
        json!({"model": model, "pose": {"x": 465.0, "y": 0.0, "z": 115.0}, "seed": [0, 0, 0, 0, 0, "x"]}),
    );
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    mcp.close();
}

// ── AA1 / #118 审计残余：check_program / validate_chunk / emit uf,ut 与 stdio 行长 ──

const MAX_MCP_SAMPLES: usize = 100_000;
const MAX_MCP_LINE_BYTES: usize = 16 * 1024 * 1024;

#[test]
fn check_program_rejects_bad_scalars_fast() {
    let mut mcp = McpChild::spawn();
    let base = json!({
        "path": fixture("program_synth.ls"),
        "model": fixture("synth6-3d.def"),
    });
    let cases: [(&str, Value, &str); 6] = [
        ("dt_ms", json!(0.05), "dt_ms"),
        ("dt_ms", json!(1e-6), "dt_ms"),
        ("dt_ms", json!("NaN"), "dt_ms"),
        ("tcp_radius_mm", json!(-10), "tcp_radius_mm"),
        ("gap_mm", json!(-1), "gap_mm"),
        ("assume_seconds", json!(0), "assume_seconds"),
    ];
    for (i, (field, value, needle)) in cases.into_iter().enumerate() {
        let mut args = base.clone();
        args[field] = value;
        let (resp, elapsed) = mcp.call("check_program", args);
        expect_error_fast(
            &resp,
            elapsed,
            needle,
            &format!("check_program bad {field} #{i}"),
        );
    }
    mcp.close();
}

#[test]
fn validate_chunk_rejects_bad_params_and_oversize_frames_fast() {
    let mut mcp = McpChild::spawn();
    let model = fixture("synth6-3d.def");
    let base = json!({
        "model": model,
        "joints": [[0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
    });
    for (i, (field, value)) in [
        ("max_jump_deg", json!("bad")),
        ("max_jump_deg", json!(-1)),
        ("gap", json!(-5)),
        ("tcp_radius_mm", json!(0)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = base.clone();
        args[field] = value;
        let (resp, elapsed) = mcp.call("validate_chunk", args);
        expect_error_fast(
            &resp,
            elapsed,
            field,
            &format!("validate_chunk bad {field} #{i}"),
        );
    }
    let frames = vec![json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]); MAX_MCP_SAMPLES + 1];
    // 同尺寸 JSON-RPC 行先打到一个不存在的工具：服务端仍要完整读入并解析这条
    // ~2.6MB 的 JSON（未优化测试构建里光 serde_json 就约 150–250ms），但不进入
    // validate_chunk 的帧数边界校验。200ms 硬墙钟测到的主要是解析与机器调度抖动
    // （workspace 负载下曾实测 206–265ms），因此改用同一子进程紧邻的解析基线做
    // 相对判据：真正的超限拒绝只多做一次 len() 比较和错误格式化；若实现退化成
    // 先分配/逐帧扫描/卡在循环里再拒绝，耗时就会明显超出「解析基线 + 150ms 容差」。
    // isError 与字段文本断言仍保证拒绝语义不变。
    let (baseline_resp, parse_baseline) =
        mcp.call("__parse_baseline__", json!({"joints": frames.clone()}));
    assert_eq!(
        baseline_resp["result"]["isError"],
        json!(true),
        "parse baseline must go through unknown-tool error: {baseline_resp}"
    );
    let (resp, elapsed) = mcp.call("validate_chunk", json!({"model": model, "joints": frames}));
    expect_error_within(
        &resp,
        elapsed,
        "frames",
        "validate_chunk frames over limit",
        parse_baseline + Duration::from_millis(150),
    );
    mcp.close();
}

#[test]
fn emit_ls_rejects_uf_ut_overflow_and_bad_type_fast() {
    let mut mcp = McpChild::spawn();
    let base = json!({
        "path": fixture("moves_synth.json"),
        "name": "RGXDEMO01",
    });
    for (i, (field, value)) in [
        ("uf", json!(u64::MAX)),
        ("ut", json!(u64::MAX)),
        ("uf", json!("12")),
        ("ut", json!(-1)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut args = base.clone();
        args[field] = value;
        let (resp, elapsed) = mcp.call("emit_ls", args);
        expect_error_fast(&resp, elapsed, field, &format!("emit_ls bad {field} #{i}"));
    }
    mcp.close();
}

#[test]
fn mcp_schema_declares_numeric_limits() {
    let mut mcp = McpChild::spawn();
    let req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    mcp.write_raw(&req.to_string());
    let resp = mcp.read_response();
    let tools = resp["result"]["tools"].as_array().expect("tools array");
    let tool = |name: &str| {
        tools
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("missing tool {name}: {resp}"))
    };
    assert_eq!(
        tool("ik")["inputSchema"]["properties"]["max_seeds"]["maximum"],
        json!(256)
    );
    assert_eq!(
        tool("sample_program")["inputSchema"]["properties"]["dt_ms"]["minimum"],
        json!(0.5)
    );
    assert_eq!(
        tool("check_collision")["inputSchema"]["properties"]["dt_ms"]["minimum"],
        json!(0.5)
    );
    assert_eq!(
        tool("check_program")["inputSchema"]["properties"]["dt_ms"]["minimum"],
        json!(0.5)
    );
    mcp.close();
}

#[test]
fn oversized_line_returns_32600_and_next_ping_still_works() {
    let mut mcp = McpChild::spawn();
    let mut bad = String::with_capacity(MAX_MCP_LINE_BYTES + 128);
    bad.push_str("{\"jsonrpc\":\"2.0\",\"id\":900,\"method\":\"ping\",\"pad\":\"");
    let pad_len = MAX_MCP_LINE_BYTES + 128 - bad.len();
    bad.push_str(&"a".repeat(pad_len));
    // 故意不闭合 JSON（畸形行），且长度严格超过 MAX_MCP_LINE_BYTES。
    assert!(bad.len() > MAX_MCP_LINE_BYTES);
    mcp.write_raw(&bad);
    let ping = json!({"jsonrpc": "2.0", "id": 42, "method": "ping"});
    mcp.write_raw(&ping.to_string());

    let first = mcp.read_response();
    assert_eq!(first["error"]["code"], json!(-32600), "{first}");
    assert!(first.get("result").is_none(), "{first}");
    assert_eq!(first["id"], Value::Null, "{first}");

    let second = mcp.read_response();
    assert_eq!(second["id"], json!(42), "{second}");
    assert_eq!(second["result"], json!({}), "{second}");
    mcp.close();
}
