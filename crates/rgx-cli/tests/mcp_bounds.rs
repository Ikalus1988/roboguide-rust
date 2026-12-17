//! `rgx mcp` 常驻服务数值边界与 DoS 防御回归。
//!
//! 通过真实 JSON-RPC stdio 子进程发 `tools/call`：
//! - 非法/爆炸输入必须在 <100ms 内返回 `isError: true` 且错误文本点名对应字段；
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

    fn call(&mut self, tool: &str, args: Value) -> (Value, Duration) {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args}
        });
        let t0 = Instant::now();
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush request");
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read response");
        let elapsed = t0.elapsed();
        assert!(n > 0, "mcp closed stdout before responding to {tool}");
        let resp: Value = serde_json::from_str(&line).expect("response JSON");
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

fn expect_error(resp: &Value, elapsed: Duration, field: &str, ctx: &str) {
    assert_eq!(resp["result"]["isError"], json!(true), "{ctx}: {resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: no text in {resp}"));
    assert!(
        text.contains(field),
        "{ctx}: error text must mention `{field}`: {text}"
    );
    assert!(
        elapsed < Duration::from_millis(100),
        "{ctx}: rejection took {elapsed:?} (must be <100ms, proving no allocation/loop)"
    );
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
