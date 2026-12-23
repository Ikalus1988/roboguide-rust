//! 本地打包产物端到端冒烟（第 5 门 artifact smoke 的 Rust 集成测试内核）。
//!
//! 为什么必须真子进程：`scripts/gate_core.py` 的第 5 门原先只检查
//! `rgx --version`；版本号对了不代表本次打包进来的产物真的能跑 ktrans 探测、
//! 开源网格体检、MCP 协议握手。纯用 Rust 集成测试直接拉起
//! `env!("CARGO_BIN_EXE_rgx")`，不 mock 任何内部函数，也不增加 Python 行数。
//!
//! 覆盖四条可证伪判据：
//! 1. `rgx --version` 含 `CARGO_PKG_VERSION`；
//! 2. 清空 `RGX_KTRANS_BIN` 后 `rgx ktrans probe --json` 返回合法 JSON、不 panic，
//!    无 RG/ktrans 环境时明确给出离线降级语义；
//! 3. 用 `examples/m900ib/m900ib_rig_mm.json` 跑 `rgx check --json`，可达/本体碰撞/
//!    刀尖碰撞三段全链跑通，结论非 `ERROR`（合成程序撞上开源网格可判 FAIL，但那是
//!    完整结论，不是崩溃或 ERROR）；
//! 4. `rgx mcp` 真实 stdio 子进程走 `initialize` + `tools/list`，返回 14 个工具，
//!    关闭 stdin 后退出码为 0。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_path(rel: &str) -> PathBuf {
    repo_root().join(rel)
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn assert_no_panic(stderr: &[u8], ctx: &str) {
    let text = String::from_utf8_lossy(stderr);
    assert!(
        !text.contains("panicked at") && !text.contains("thread 'main' panicked"),
        "{ctx}: 子进程 panic:\n{text}"
    );
}

#[test]
fn version_contains_cargo_pkg_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("--version")
        .output()
        .expect("rgx --version 必须能启动");
    assert!(
        out.status.success(),
        "rgx --version 退出码 {:?}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_no_panic(&out.stderr, "rgx --version");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.trim_start().starts_with("rgx "),
        "--version 输出应以 `rgx ` 开头：{stdout:?}"
    );
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "--version 必须含 Cargo 包版本 {}：{stdout:?}",
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn ktrans_probe_without_rg_environment_is_valid_json_and_degrades_clearly() {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(["ktrans", "probe", "--json"])
        // 清空显式覆盖：让产物按「随包同目录 → 常见 WinOLPC 路径」自己探测。
        .env_remove("RGX_KTRANS_BIN")
        .output()
        .expect("rgx ktrans probe 必须能启动");
    assert!(
        out.status.success(),
        "无 ktrans 时 probe 仍须正常降级（exit 0），实际 {:?}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_no_panic(&out.stderr, "rgx ktrans probe");

    let json: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "ktrans probe --json 必须输出合法 JSON：{e}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    let found = json["found"]
        .as_bool()
        .unwrap_or_else(|| panic!("JSON 缺布尔字段 found：{json}"));
    let degraded = json["degraded"]
        .as_bool()
        .unwrap_or_else(|| panic!("JSON 缺布尔字段 degraded：{json}"));
    let status = json["status"]
        .as_str()
        .unwrap_or_else(|| panic!("JSON 缺字符串字段 status：{json}"));
    assert!(!status.trim().is_empty(), "status 不得为空：{json}");

    if found {
        assert!(!degraded, "found=true 时 degraded 必须为 false：{json}");
        assert!(json["path"].is_string(), "found=true 必须有 path：{json}");
        assert!(
            status.contains("已发现 ktrans"),
            "found=true 的 status 应说明已发现：{status}"
        );
    } else {
        assert!(degraded, "found=false 时 degraded 必须为 true：{json}");
        assert!(
            json["path"].is_null(),
            "found=false 时 path 必须为 null：{json}"
        );
        assert!(
            status.contains("未发现 ktrans") && status.contains("离线只能交付 .ls"),
            "无 RG/ktrans 环境必须输出明确降级语义（未发现 ktrans，离线只能交付 .ls）：{status}"
        );
    }
}

#[test]
fn check_with_m900ib_rig_runs_full_chain_and_is_not_error() {
    let program = repo_path("tests/fixtures/program_synth.ls");
    let model = repo_path("tests/fixtures/synth6-3d.def");
    let rig = repo_path("examples/m900ib/m900ib_rig_mm.json");
    let obstacle = repo_path("tests/fixtures/obstacle_box_far_synth.json");
    for p in [&program, &model, &rig, &obstacle] {
        assert!(p.is_file(), "冒烟夹具缺失：{}", p.display());
    }

    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "check",
            &path_arg(&program),
            "--model",
            &path_arg(&model),
            "--robot-mesh",
            &path_arg(&rig),
            "--obstacle",
            &path_arg(&obstacle),
            "--json",
        ])
        .output()
        .expect("rgx check 必须能启动");
    assert_no_panic(&out.stderr, "rgx check");

    let code = out
        .status
        .code()
        .unwrap_or_else(|| panic!("rgx check 被信号终止：{:?}", out.status));
    assert!(
        matches!(code, 0 | 1 | 3),
        "rgx check 必须给出完整结论（PASS=0 / FAIL=1 / INCOMPLETE=3），实际 exit={code}\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "rgx check --json 必须输出单个合法 JSON：{e}\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });

    let verdict = json["verdict"]
        .as_str()
        .unwrap_or_else(|| panic!("check JSON 缺 verdict：{json}"));
    assert_ne!(verdict, "ERROR", "全链结论不得是 ERROR：{json}");
    assert!(
        matches!(verdict, "PASS" | "FAIL" | "INCOMPLETE"),
        "verdict 只能是 PASS/FAIL/INCOMPLETE：{verdict}"
    );
    let expected_exit = match verdict {
        "PASS" => 0,
        "FAIL" => 1,
        "INCOMPLETE" => 3,
        _ => unreachable!(),
    };
    assert_eq!(
        code, expected_exit,
        "verdict={verdict} 与 exit={code} 不一致"
    );

    let sections = json["sections"]
        .as_array()
        .unwrap_or_else(|| panic!("check JSON 缺 sections 数组：{json}"));
    let keys: Vec<&str> = sections
        .iter()
        .map(|s| s["key"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(
        keys,
        ["reach", "self_collision", "tool_collision"],
        "三段必须按固定顺序全部出现：{json}"
    );
    for s in sections {
        let status = s["status"].as_str().unwrap_or("");
        assert!(
            matches!(status, "PASS" | "FAIL" | "SKIPPED"),
            "段 {} 状态异常（不得为 ERROR）：{status}",
            s["key"]
        );
    }

    // 可达性在合成程序上应真跑过且通过。
    let reach = &sections[0];
    assert_eq!(reach["key"], "reach", "{json}");
    assert_eq!(reach["status"], "PASS", "可达段应已跑并 PASS：{json}");

    // m900ib 开源网格（7 节 triangle_soup）必须被真正载入并参与自碰撞检查。
    let self_collision = &sections[1];
    assert_eq!(self_collision["key"], "self_collision", "{json}");
    assert_ne!(
        self_collision["status"], "SKIPPED",
        "给了 --robot-mesh 后本体碰撞不得 SKIPPED：{json}"
    );
    let links = self_collision["detail"]["links_with_mesh"]
        .as_array()
        .unwrap_or_else(|| panic!("缺少本体碰撞 detail.links_with_mesh：{json}"));
    assert_eq!(
        links.len(),
        7,
        "m900ib rig 应载入 link 0..6 共 7 节：{json}"
    );
    for i in 0..7 {
        assert!(
            links.iter().any(|v| v.as_u64() == Some(i)),
            "m900ib rig 缺 link_index {i}：{json}"
        );
    }
    let pairs_checked = self_collision["detail"]["pairs_checked"]
        .as_u64()
        .unwrap_or(0);
    assert!(pairs_checked > 0, "本体碰撞必须真的检查了连杆对：{json}");
    let samples = self_collision["detail"]["samples"].as_u64().unwrap_or(0);
    assert!(samples > 0, "本体碰撞必须有采样帧：{json}");

    // 远障碍物下刀尖碰撞应真跑（不得 SKIPPED）。
    let tool_collision = &sections[2];
    assert_eq!(tool_collision["key"], "tool_collision", "{json}");
    assert_ne!(
        tool_collision["status"], "SKIPPED",
        "给了 --obstacle 后刀尖碰撞不得 SKIPPED：{json}"
    );
}

#[test]
fn mcp_initialize_and_tools_list_returns_twelve_tools_and_exit_zero() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    let mut stdin = child.stdin.take().expect("mcp stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("mcp stdout"));

    let write_line = |stdin: &mut std::process::ChildStdin, line: &str| {
        writeln!(stdin, "{line}").expect("write mcp request");
        stdin.flush().expect("flush mcp request");
    };
    let read_json = |stdout: &mut BufReader<std::process::ChildStdout>, ctx: &str| -> Value {
        let mut line = String::new();
        let n = stdout.read_line(&mut line).expect("read mcp response");
        assert!(n > 0, "{ctx}: mcp 在响应前关闭了 stdout");
        serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("{ctx}: 响应不是合法 JSON：{e}\nline={line}"))
    };

    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "release-artifact-smoke", "version": "0.1"}
        }
    });
    write_line(&mut stdin, &init_req.to_string());
    let init = read_json(&mut stdout, "initialize");
    assert_eq!(
        init["id"],
        serde_json::json!(1),
        "initialize 响应 id 错：{init}"
    );
    assert!(
        init["result"]["protocolVersion"].is_string(),
        "initialize 缺 protocolVersion：{init}"
    );
    assert_eq!(
        init["result"]["serverInfo"]["name"], "rgx",
        "serverInfo.name 应为 rgx：{init}"
    );
    assert_eq!(
        init["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION"),
        "serverInfo.version 必须与包版本一致：{init}"
    );

    write_line(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string(),
    );
    write_line(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        })
        .to_string(),
    );
    let list = read_json(&mut stdout, "tools/list");
    assert_eq!(
        list["id"],
        serde_json::json!(2),
        "tools/list 响应 id 错：{list}"
    );
    let tools = list["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list 缺 tools 数组：{list}"));
    assert_eq!(
        tools.len(),
        14,
        "工具面应为 14 个（2026-12-23 新增 check_batch）：{list}"
    );
    let mut names = Vec::new();
    for tool in tools {
        assert!(
            tool["inputSchema"]["type"] == "object",
            "工具 schema 异常：{tool}"
        );
        let name = tool["name"]
            .as_str()
            .unwrap_or_else(|| panic!("工具缺 name：{tool}"));
        assert!(!name.is_empty(), "工具名不得为空：{tool}");
        names.push(name.to_string());
    }
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 14, "14 个工具名必须互不重复");
    for required in [
        "parse_ls",
        "check_collision",
        "check_program",
        "check_batch",
        "diff_golden",
        "emit_ls",
        "validate_chunk",
    ] {
        assert!(
            names.iter().any(|n| n == required),
            "缺工具 {required}：{names:?}"
        );
    }

    // 关闭 stdin 后 stdio MCP 服务应自行退出且退出码为 0。
    drop(stdin);
    let out = child.wait_with_output().expect("wait rgx mcp");
    assert_no_panic(&out.stderr, "rgx mcp");
    assert!(
        out.status.success(),
        "rgx mcp 退出码应为 0，实际 {:?}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
}
