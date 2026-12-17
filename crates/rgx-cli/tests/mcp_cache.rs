//! `rgx mcp` 常驻进程模型缓存回归。
//!
//! 每个测试在独立 `rgx mcp` 子进程里跑（缓存与 `PreparedModel` 构造计数器都在该进程内），
//! 通过 `RGX_MCP_CACHE_STATS` 环境变量在进程退出时落一份统计 JSON：
//! - 50 次 `validate_chunk` + 若干 `check_program` 只构造 1 次 `PreparedModel`；
//! - Release 下 `validate_chunk` 请求中位延迟 < 2ms；
//! - 改 `mtime`（并改内容）后自动失效重建（输出跟着变、构造计数 +1）；
//! - 有界 LRU：超过容量淘汰最久未用条目，再访问会重建。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
}

fn tmpdir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rgx-mcp-cache-{case}-{}", std::process::id()));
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
    fn spawn(stats: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
            .arg("mcp")
            .env("RGX_MCP_CACHE_STATS", stats)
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

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": args}
        });
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush request");
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read response");
        assert!(n > 0, "mcp closed stdout before responding to {tool}");
        let resp: Value = serde_json::from_str(&line).expect("response JSON");
        assert_eq!(resp["id"], json!(id), "{resp}");
        resp
    }

    fn close(mut self, stats: &Path) -> Value {
        drop(self.stdin.take());
        let out = self.child.wait_with_output().expect("wait child");
        assert!(
            out.status.success(),
            "rgx mcp exit {:?} stderr={}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let raw = std::fs::read_to_string(stats).expect("cache stats file written on exit");
        serde_json::from_str(&raw).expect("stats JSON")
    }
}

fn payload(resp: &Value) -> Value {
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .expect("content text");
    serde_json::from_str(text).expect("payload JSON")
}

fn copy_def(dst: &Path) {
    std::fs::copy(fixture("synth6-3d.def"), dst).expect("copy def");
}

fn validate_chunk_args(model: &Path) -> Value {
    json!({
        "model": model.to_string_lossy(),
        "joints": [[0.0, 0.0, 0.0, 0.0, 0.0, 0.0], [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]]
    })
}

#[test]
fn mcp_cache_reuses_prepared_model_and_mtime_invalidates() {
    let dir = tmpdir("reuse");
    let model = dir.join("synth6.def");
    copy_def(&model);
    let stats_path = dir.join("stats.json");
    let moves = fixture("moves_synth.json");
    let moves_s = moves.to_string_lossy().into_owned();

    let mut mcp = McpChild::spawn(&stats_path);
    let mut durations = Vec::with_capacity(50);
    for i in 0..50 {
        let t0 = Instant::now();
        let resp = mcp.call("validate_chunk", validate_chunk_args(&model));
        durations.push(t0.elapsed());
        let v = payload(&resp);
        assert_eq!(v["model"], json!("SYNTH 6AX"), "call {i}: {v}");
        assert_eq!(v["verdict"], json!("INCOMPLETE"), "call {i}: {v}");
    }
    durations.sort();
    let median = durations[durations.len() / 2];
    eprintln!(
        "validate_chunk median={median:?} (first={:?})",
        durations[0]
    );
    if cfg!(not(debug_assertions)) {
        assert!(
            median < Duration::from_millis(2),
            "Release 中位延迟必须 <2ms，实测 {median:?}"
        );
    } else {
        assert!(
            median < Duration::from_millis(50),
            "debug 中位延迟异常：{median:?}"
        );
    }

    // check_program 走同一条模型/PreparedModel 缓存，不再额外构造。
    for i in 0..5 {
        let resp = mcp.call(
            "check_program",
            json!({"path": moves_s, "model": model.to_string_lossy()}),
        );
        let v = payload(&resp);
        assert_eq!(v["model"], json!("SYNTH 6AX"), "check_program {i}: {v}");
    }

    // .ls 体检（跨形态/采样 IK）也走同一份缓存：再调 2 次 check_program 仍不新增构造。
    let program_ls = fixture("program_synth.ls").to_string_lossy().into_owned();
    let rig = fixture("rig_synth_clear.json")
        .to_string_lossy()
        .into_owned();
    let far_obs = fixture("obstacle_box_far_synth.json")
        .to_string_lossy()
        .into_owned();
    for i in 0..2 {
        let v = payload(&mcp.call(
            "check_program",
            json!({
                "path": program_ls,
                "model": model.to_string_lossy(),
                "robot_mesh": rig,
                "obstacle": far_obs
            }),
        ));
        assert_eq!(v["model"], json!("SYNTH 6AX"), "ls check_program {i}: {v}");
        assert!(v["verdict"].is_string(), "ls check_program {i}: {v}");
    }

    // 其余四个工具（fk/ik/sample_program/diff_golden）也接入同一缓存：
    // 不新增 cache_miss / PreparedModel 构造，且输出仍正确。
    let model_s = model.to_string_lossy().into_owned();
    let golden = fixture("golden_synth.json").to_string_lossy().into_owned();
    for i in 0..2 {
        let fk = payload(&mcp.call(
            "fk",
            json!({"model": model_s, "joints": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]}),
        ));
        assert_eq!(fk["model"], json!("SYNTH 6AX"), "fk {i}: {fk}");
        assert!(fk["tcp"]["x"].is_number(), "fk {i}: {fk}");

        let ik = payload(&mcp.call(
            "ik",
            json!({
                "model": model_s,
                "pose": {"x": 465.0, "y": 0.0, "z": 115.0, "w": -180.0, "p": -90.0, "r": 0.0},
                "seed": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
            }),
        ));
        assert_eq!(ik["model"], json!("SYNTH 6AX"), "ik {i}: {ik}");

        let sampled =
            payload(&mcp.call("sample_program", json!({"path": moves_s, "model": model_s})));
        assert!(
            sampled["samples"].as_u64().unwrap_or(0) > 0,
            "sample_program {i}: {sampled}"
        );

        let diff = payload(&mcp.call(
            "diff_golden",
            json!({"a": golden, "b": golden, "model": model_s}),
        ));
        assert_eq!(diff["clean"], json!(true), "diff_golden {i}: {diff}");
        assert_eq!(
            diff["tcp"]["model"],
            json!("SYNTH 6AX"),
            "diff_golden {i}: {diff}"
        );
    }

    // 先改内容但把 mtime 精确设回原值（长度不变）：键 (path, mtime, len) 未变，仍命中；
    // 再把 mtime 改掉：即使此刻磁盘内容没再动，也必须自动失效并重读新机型名。
    let old_mtime = std::fs::metadata(&model)
        .expect("metadata")
        .modified()
        .expect("mtime");
    let text = std::fs::read_to_string(&model).expect("read def");
    let changed = text.replace("SYNTH 6AX", "SYNTH 6BX");
    assert_ne!(text, changed, "夹具应含合成机型名");
    std::fs::write(&model, changed).expect("rewrite def");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&model)
        .expect("open def")
        .set_modified(old_mtime)
        .expect("reset mtime");
    let resp = mcp.call("validate_chunk", validate_chunk_args(&model));
    let v = payload(&resp);
    assert_eq!(
        v["model"],
        json!("SYNTH 6AX"),
        "mtime/len 未变时仍按缓存命中（不得悄悄重解析）：{v}"
    );

    std::fs::OpenOptions::new()
        .write(true)
        .open(&model)
        .expect("open def")
        .set_modified(old_mtime + Duration::from_secs(10))
        .expect("change mtime");
    for i in 0..3 {
        let resp = mcp.call("validate_chunk", validate_chunk_args(&model));
        let v = payload(&resp);
        assert_eq!(v["model"], json!("SYNTH 6BX"), "reloaded call {i}: {v}");
    }

    let stats = mcp.close(&stats_path);
    assert_eq!(stats["cache_misses"], json!(2), "{stats}");
    assert_eq!(stats["cache_builds"], json!(2), "{stats}");
    assert_eq!(
        stats["cache_entries"],
        json!(1),
        "同路径失效重建必须清掉旧 mtime/len 槽（不得留僵尸条目）：{stats}"
    );
    assert!(
        stats["cache_hits"].as_u64().unwrap_or(0) >= 50 + 5 + 2 + 8,
        "缓存命中不足（validate_chunk/check_program/fk/ik/sample_program/diff_golden 应全部命中）：{stats}"
    );
    assert_eq!(
        stats["prepared_model_constructions"],
        json!(2),
        "初始 1 次 + mtime 失效后 1 次（其余工具不得重建）：{stats}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_cache_invalidates_when_only_len_changes() {
    let dir = tmpdir("len");
    let model = dir.join("synth6.def");
    copy_def(&model);
    let stats_path = dir.join("stats.json");
    let mut mcp = McpChild::spawn(&stats_path);

    let v = payload(&mcp.call("validate_chunk", validate_chunk_args(&model)));
    assert_eq!(v["model"], json!("SYNTH 6AX"), "first: {v}");

    let old_mtime = std::fs::metadata(&model)
        .expect("metadata")
        .modified()
        .expect("mtime");
    let text = std::fs::read_to_string(&model).expect("read def");
    let mut changed = text.replace("SYNTH 6AX", "SYNTH 6BX");
    assert_ne!(text, changed, "夹具应含合成机型名");
    changed.push('\n'); // 仅改变长度，内容仍是合法 def。
    assert_ne!(changed.len(), text.len());
    std::fs::write(&model, changed).expect("rewrite def");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&model)
        .expect("open def")
        .set_modified(old_mtime)
        .expect("reset mtime");

    let v = payload(&mcp.call("validate_chunk", validate_chunk_args(&model)));
    assert_eq!(
        v["model"],
        json!("SYNTH 6BX"),
        "仅 len 变化也必须缓存失效并重建：{v}"
    );
    let v = payload(&mcp.call("validate_chunk", validate_chunk_args(&model)));
    assert_eq!(v["model"], json!("SYNTH 6BX"), "reloaded cache hit: {v}");

    let stats = mcp.close(&stats_path);
    assert_eq!(stats["cache_misses"], json!(2), "{stats}");
    assert_eq!(stats["cache_builds"], json!(2), "{stats}");
    assert_eq!(stats["cache_entries"], json!(1), "{stats}");
    assert_eq!(stats["prepared_model_constructions"], json!(2), "{stats}");
    assert!(
        stats["cache_hits"].as_u64().unwrap_or(0) >= 1,
        "重建后再次访问应命中：{stats}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_cache_is_bounded_lru_and_evicts_oldest() {
    let dir = tmpdir("lru");
    let mut models = Vec::new();
    for i in 0..9 {
        let p = dir.join(format!("m{i}.def"));
        copy_def(&p);
        models.push(p);
    }
    let stats_path = dir.join("stats.json");
    let mut mcp = McpChild::spawn(&stats_path);
    for m in &models {
        let resp = mcp.call("validate_chunk", validate_chunk_args(m));
        assert_eq!(payload(&resp)["model"], json!("SYNTH 6AX"));
    }
    // 容量 8：最早用过的 m0 已被淘汰，再访问必须重建；紧接着再访问命中。
    let resp = mcp.call("validate_chunk", validate_chunk_args(&models[0]));
    assert_eq!(payload(&resp)["model"], json!("SYNTH 6AX"));
    let resp = mcp.call("validate_chunk", validate_chunk_args(&models[0]));
    assert_eq!(payload(&resp)["model"], json!("SYNTH 6AX"));

    let stats = mcp.close(&stats_path);
    assert_eq!(stats["cache_builds"], json!(10), "{stats}");
    assert_eq!(stats["prepared_model_constructions"], json!(10), "{stats}");
    assert_eq!(stats["cache_entries"], json!(8), "{stats}");
    assert!(
        stats["cache_hits"].as_u64().unwrap_or(0) >= 1,
        "重建后第二次访问应命中：{stats}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
