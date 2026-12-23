//! `rgx mcp` 的 `compat_ls` / `diff_rg` —— **三端同源**回归。
//!
//! 这两个 MCP 工具是 2026-12-09 补进工具面的（10 → 12），硬要求是「与对应 CLI 的 `--json`
//! 输出逐字段一致」，并且 `diff_rg` 在 `fully_compared=false` 时**不得报一致**
//! （MCP 没有退出码，退出码语义必须显式写出来）。
//!
//! 做法：同一个输入各跑一遍 MCP（stdio 子进程）与 CLI（`rgx compat ls --json` /
//! `rgx diff-rg --json`），**按约定字段逐个比**（不比字节：serde_json 键序不保证稳定）。
//! 判定本身只有一份实现（`rgx_fmt::emit::rg_compat_bytes_named` / `crate::diff_rg::compare`）；
//! `diff_rg` 的**序列化也只有一份**（`crate::diff_rg::to_json_value`，CLI 的 `--json` 就是打印它），
//! MCP 侧只许在它之上**追加**固定的那几个键 —— 本文件钉的就是这个。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

fn fixture(rel: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
        .to_string_lossy()
        .into_owned()
}

/// 跑 CLI：返回（退出码，stdout，stderr）。
fn cli(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 跑 MCP：起 `rgx mcp` 子进程，喂一行 `tools/call`，把响应行解析成 JSON。
fn mcp_call(tool: &str, args: Value) -> Value {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": args}
    });
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{req}").expect("write request");
        stdin.flush().expect("flush");
    }
    // 关掉 stdin，stdio 主循环才会收尾退出。
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait rgx mcp");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| {
            panic!(
                "MCP 没回响应：stdout={stdout} stderr={}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
    serde_json::from_str(line).expect("response must be JSON")
}

/// 取 `content[0].text` 里的载荷 JSON。
fn payload(resp: &Value) -> Value {
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("响应里没有 text：{resp}"));
    serde_json::from_str(text).expect("payload must be JSON")
}

/// 逐字段比（对象比较与键序无关，只比值）。
///
/// 防「两边都缺 ⇒ 都比成 null ⇒ 假绿」：MCP 侧被比的字段必须**真的存在且非 null**。
fn assert_same_fields(mcp: &Value, cli: &Value, keys: &[&str], ctx: &str) {
    for k in keys {
        assert!(
            mcp.get(k).is_some_and(|v| !v.is_null()),
            "{ctx}：MCP 侧缺字段 `{k}`（或为 null）——不许拿缺字段蒙混过关：{mcp}"
        );
        assert_eq!(
            mcp[k], cli[k],
            "{ctx}：字段 `{k}` 两端不一致\nMCP={}\nCLI={}",
            mcp[k], cli[k]
        );
    }
}

/// MCP 侧在**共享序列化**（`rgx diff-rg --json` 的唯一序列化入口
/// `diff_rg::to_json_value`）之上**只许追加**这几个键（不多不少）。
const MCP_EXTRA_KEYS: [&str; 5] = [
    "c1_closed",
    "context",
    "exit_code_meaning",
    "overall_verdict",
    "success",
];

/// 三端同源的**集成那一环**：MCP 返回体 == 共享序列化的输出 == `rgx diff-rg --json` 的解析结果。
///
/// 共享序列化函数在仓内是 `diff_rg::to_json_value`（CLI 的 `--json` 就是打印它）；集成测试拿不到
/// 仓内函数，所以这里拿 **CLI 的解析结果当共享序列化的代理**，再配合 `mcp.rs` 里的单测
/// `diff_rg_返回体等于共享序列化加固定追加键`（MCP 返回体 == 共享函数 + 固定追加键），
/// 三者传递性相等。
///
/// 比法（不再靠手写字段清单碰巧一样）：
/// ① CLI 输出的**每一个键**，MCP 必须同值；
/// ② MCP 多出来的键必须**正好**是 [`MCP_EXTRA_KEYS`]（不许悄悄改共享键、也不许乱加）；
/// ③ 去掉追加键后，两个对象**整体深等**（键序无关）。
fn assert_shared_identical(mcp: &Value, cli: &Value, ctx: &str) {
    let cli_obj = cli.as_object().expect("CLI 输出必须是 object");
    let mcp_obj = mcp.as_object().expect("MCP 返回体必须是 object");
    for (k, v) in cli_obj {
        let got = mcp_obj
            .get(k)
            .unwrap_or_else(|| panic!("{ctx}：MCP 缺共享字段 `{k}`\nMCP={mcp}"));
        assert_eq!(
            got, v,
            "{ctx}：共享字段 `{k}` 两端不一致\nMCP={got}\nCLI={v}"
        );
    }
    let mut extra: Vec<&str> = mcp_obj
        .keys()
        .filter(|k| !cli_obj.contains_key(*k))
        .map(|s| s.as_str())
        .collect();
    extra.sort_unstable();
    let mut want: Vec<&str> = MCP_EXTRA_KEYS.to_vec();
    want.sort_unstable();
    assert_eq!(extra, want, "{ctx}：MCP 追加的键与约定不符");
    let mut stripped = mcp.clone();
    let so = stripped.as_object_mut().expect("object");
    for k in MCP_EXTRA_KEYS {
        so.remove(k);
    }
    assert_eq!(
        &stripped, cli,
        "{ctx}：去掉 MCP 追加键后必须与 CLI 输出整体相同"
    );
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx-mcp-rg-{tag}"));
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

/// 一份实测形态的可装载 `.ls`（与 `tests/fixtures/rg_reference/RGXOK01.rg.json` 配套）。
fn write_ls(dir: &Path, name: &str) -> String {
    let path = dir.join(format!("{name}.LS"));
    let body = format!(
        "/PROG  {name}\r\n\
         /ATTR\r\n\
         OWNER\t\t= MNEDITOR;\r\n\
         COMMENT\t\t= \"{name}\";\r\n\
         PROG_SIZE\t= 0;\r\n\
         CREATE\t\t= DATE 26-12-08  TIME 00:00:00;\r\n\
         MODIFIED\t= DATE 26-12-08  TIME 00:00:00;\r\n\
         FILE_NAME\t= ;\r\n\
         VERSION\t\t= 0;\r\n\
         LINE_COUNT\t= 1;\r\n\
         MEMORY_SIZE\t= 0;\r\n\
         PROTECT\t\t= READ_WRITE;\r\n\
         TCD:  STACK_SIZE\t= 0,\r\n\
         \x20     TASK_PRIORITY\t= 50,\r\n\
         \x20     TIME_SLICE\t= 0,\r\n\
         \x20     BUSY_LAMP_OFF\t= 0,\r\n\
         \x20     ABORT_REQUEST\t= 0,\r\n\
         \x20     PAUSE_REQUEST\t= 0;\r\n\
         DEFAULT_GROUP\t= 1,*,*,*,*;\r\n\
         CONTROL_CODE\t= 00000000 00000000;\r\n\
         /MN\r\n\
         \x20  1:  J P[1] 100% FINE    ;\r\n\
         /POS\r\n\
         P[1]{{\r\n\
         \x20  GP1:\r\n\
         \tUF : 0, UT : 1,\r\n\
         \tJ1 =      0.000 deg,\r\n\
         \tJ2 =      0.000 deg,\r\n\
         \tJ3 =      0.000 deg,\r\n\
         \tJ4 =      0.000 deg,\r\n\
         \tJ5 =      0.000 deg,\r\n\
         \tJ6 =      0.000 deg\r\n\
         }};\r\n\
         /END\r\n"
    );
    std::fs::write(&path, body.as_bytes()).expect("write ls");
    path.to_string_lossy().into_owned()
}

/// 把真机样本 `RGXOK01.rg.json` 的 `bytes` / `registered_lines` 改成与本轮造出来的 `.ls` 一致
/// （样本里记的是当时那份文件的；口径不变，只让两侧可比）。
fn patched_rgxok01_report(dir: &Path, ls: &str) -> String {
    let rep = dir.join("rep.json");
    let raw = std::fs::read_to_string(fixture("rg_reference/RGXOK01.rg.json")).expect("fixture");
    let actual = std::fs::metadata(ls).expect("stat").len();
    let patched = raw
        .replace("\"bytes\": 1327", &format!("\"bytes\": {actual}"))
        .replace("\"registered_lines\": 2", "\"registered_lines\": 1");
    std::fs::write(&rep, patched).expect("write rep");
    rep.to_string_lossy().into_owned()
}

// ─────────────────────────────────────────────────────────────────────────────
// 工具面
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn tools_list_含_compat_ls_与_diff_rg_共十二个() {
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}})
        )
        .expect("write");
        stdin.flush().expect("flush");
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let line = stdout
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .expect("tools/list 响应");
    let resp: Value = serde_json::from_str(line).expect("json");
    let tools = resp["result"]["tools"].as_array().expect("tools");
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"compat_ls"), "{names:?}");
    assert!(names.contains(&"diff_rg"), "{names:?}");
    assert_eq!(
        tools.len(),
        14,
        "工具面应为 14 个（2026-12-23 新增 check_batch）：{names:?}"
    );
    // 两个新工具必须声明成 object 输入面（宿主会按 schema 校验）。
    for t in tools
        .iter()
        .filter(|t| t["name"] == "compat_ls" || t["name"] == "diff_rg")
    {
        assert_eq!(t["inputSchema"]["type"], json!("object"), "{t}");
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// compat_ls
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn compat_ls_与_cli_json_逐字段同源_可装载样本() {
    let dir = tmpdir("compat-ok");
    let ls = write_ls(&dir, "RGXMCPC01");

    let (code, stdout, stderr) = cli(&["compat", "ls", &ls, "--json"]);
    assert_eq!(code, 0, "可装载 ⇒ 退出码 0：{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");

    let resp = mcp_call("compat_ls", json!({"path": ls}));
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let mcp_v = payload(&resp);

    assert_same_fields(
        &mcp_v,
        &cli_v,
        &[
            "path",
            "program",
            "bytes",
            "crlf_only",
            "loadable",
            "codes",
            "reasons",
        ],
        "compat_ls(可装载)",
    );
    assert_eq!(mcp_v["loadable"], json!(true));
    assert_eq!(mcp_v["exit_code"], json!(0));
    assert_eq!(
        mcp_v["exit_code_meaning"]["0"],
        json!("RG 装载器接受（loadable=true）")
    );
    assert_eq!(mcp_v["rules"], json!([]), "可装载时不该命中任何规则");
    // 上下文指纹：与 `rgx check --json` 的 context 同算法（16 位十六进制）。
    let fp = mcp_v["context"]["ls"]["fnv64"].as_str().expect("fnv64");
    assert_eq!(fp.len(), 16, "fnv64 应为 16 位十六进制：{fp}");
    assert_eq!(mcp_v["context"]["program_source"], json!("file_stem"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compat_ls_与_cli_json_逐字段同源_装不进样本并点名规则() {
    let dir = tmpdir("compat-bad");
    let ls = write_ls(&dir, "RGXMCPC02");
    // 插一条圆弧 ⇒ 规则 6。
    let raw = std::fs::read_to_string(&ls).expect("read");
    let broken = raw.replace(
        "  1:  J P[1] 100% FINE    ;\r\n",
        "  1:  J P[1] 100% FINE    ;\r\n  2:  C P[1]\r\n",
    );
    assert!(broken.contains("C P[1]"), "造夹具失败");
    std::fs::write(&ls, broken.as_bytes()).expect("write");

    let (code, stdout, stderr) = cli(&["compat", "ls", &ls, "--json"]);
    assert_eq!(code, 1, "装不进 ⇒ 退出码 1：{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");

    let resp = mcp_call("compat_ls", json!({"path": ls}));
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let mcp_v = payload(&resp);

    assert_same_fields(
        &mcp_v,
        &cli_v,
        &[
            "path",
            "program",
            "bytes",
            "crlf_only",
            "loadable",
            "codes",
            "reasons",
        ],
        "compat_ls(装不进)",
    );
    assert_eq!(mcp_v["loadable"], json!(false));
    assert_eq!(mcp_v["exit_code"], json!(1));
    assert_eq!(mcp_v["codes"], json!(["arc_c"]), "{mcp_v}");
    // 命中规则要点名到 docs/rg-accept-rules.md §1 的编号。
    assert_eq!(mcp_v["rules"][0]["code"], json!("arc_c"));
    assert_eq!(mcp_v["rules"][0]["rule"], json!("规则 6"));
    assert_eq!(mcp_v["rule_numbers"], json!(["规则 6"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compat_ls_的_name_参数与_cli_的_name_等价() {
    let dir = tmpdir("compat-name");
    let ls = write_ls(&dir, "RGXMCPC03");

    // 文件名故意对不上 `/PROG` 名 ⇒ 规则 2（两边都必须判装不进）。
    let (code, stdout, stderr) = cli(&["compat", "ls", &ls, "--name", "OTHER01", "--json"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");

    let resp = mcp_call("compat_ls", json!({"path": ls, "name": "OTHER01"}));
    let mcp_v = payload(&resp);
    assert_same_fields(
        &mcp_v,
        &cli_v,
        &[
            "path",
            "program",
            "bytes",
            "crlf_only",
            "loadable",
            "codes",
            "reasons",
        ],
        "compat_ls(--name)",
    );
    assert_eq!(mcp_v["codes"], json!(["prog_file_mismatch"]), "{mcp_v}");
    assert_eq!(mcp_v["context"]["program_source"], json!("name"));
    assert_eq!(mcp_v["rules"][0]["rule"], json!("规则 2"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn compat_ls_支持内联文本且与同字节的磁盘文件同判() {
    let dir = tmpdir("compat-text");
    let ls = write_ls(&dir, "RGXMCPC04");
    let text = std::fs::read_to_string(&ls).expect("read");

    let by_path = payload(&mcp_call("compat_ls", json!({"path": ls})));
    let by_text = payload(&mcp_call(
        "compat_ls",
        json!({"text": text, "name": "RGXMCPC04"}),
    ));
    for k in ["bytes", "crlf_only", "loadable", "codes", "reasons"] {
        assert_eq!(
            by_text[k], by_path[k],
            "字段 {k}：text 与 path 两种输入必须同判"
        );
    }
    assert_eq!(by_text["input"], json!("text"));
    assert_eq!(by_text["path"], json!(""), "内联文本没有磁盘路径");

    // 两个输入都不给 / 都给 ⇒ isError（不产生半份结论）。
    let none = mcp_call("compat_ls", json!({}));
    assert_eq!(none["result"]["isError"], json!(true), "{none}");
    let both = mcp_call("compat_ls", json!({"path": ls, "text": text}));
    assert_eq!(both["result"]["isError"], json!(true), "{both}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ─────────────────────────────────────────────────────────────────────────────
// diff_rg
// ─────────────────────────────────────────────────────────────────────────────

/// ③ 硬判据：`fields` 全一致但 `fully_compared=false` ⇒ **不得标成一致**。
///
/// 用真机正样本 `tests/fixtures/rg_reference/RGXOK01.rg.json`（注册成功、warn 为空）验证：
/// CLI 的 `verdict` 只说 `fields` 层（可以给「一致」），但工具的 `overall_verdict` /
/// `success` / `c1_closed` 必须说「未闭合」。
#[test]
fn diff_rg_字段全一致但未闭合时不得报一致() {
    let dir = tmpdir("diff-unclosed");
    let ls = write_ls(&dir, "RGXOK01");
    let rep = patched_rgxok01_report(&dir, &ls);

    let (code, stdout, stderr) = cli(&["diff-rg", &rep, "--ls", &ls, "--json"]);
    assert_eq!(code, 3, "未闭合 ⇒ 退出码 3：{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");
    // 前置确认：这确实是「fields 全一致 + fully_compared=false」的样本。
    assert_eq!(cli_v["verdict"], json!("一致"), "{cli_v}");
    assert_eq!(cli_v["fully_compared"], json!(false), "{cli_v}");
    assert_eq!(cli_v["differ"], json!(0), "{cli_v}");

    let resp = mcp_call("diff_rg", json!({"report": rep, "ls": ls}));
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let mcp_v = payload(&resp);

    assert_shared_identical(&mcp_v, &cli_v, "diff_rg(未闭合)");

    // ── 硬要求：未闭合时不得标成一致，退出码 3 不许当成功 ──
    assert_ne!(mcp_v["overall_verdict"], json!("一致"), "{mcp_v}");
    assert_eq!(mcp_v["overall_verdict"], json!("待对拍"), "{mcp_v}");
    assert_eq!(mcp_v["success"], json!(false), "exit_code=3 不许当成功");
    assert_eq!(mcp_v["c1_closed"], json!(false));
    assert_eq!(mcp_v["exit_code"], json!(3));
    let meaning = mcp_v["exit_code_meaning"]["3"].as_str().unwrap_or("");
    assert!(
        meaning.contains("未闭合"),
        "退出码 3 的语义要写出来：{meaning}"
    );
    // 退出码语义表必须四项齐全（0/1/2/3）。
    for k in ["0", "1", "2", "3"] {
        assert!(
            mcp_v["exit_code_meaning"][k].is_string(),
            "exit_code_meaning 缺 {k}：{mcp_v}"
        );
    }
    // gaps 要点名「没给体检结论」而不是静默。
    let gaps = mcp_v["gaps"].as_array().expect("gaps");
    assert!(!gaps.is_empty(), "未闭合必须有缺口：{mcp_v}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diff_rg_带体检结论时仍与_cli_同源且不谎报闭合() {
    let dir = tmpdir("diff-check");
    let ls = write_ls(&dir, "RGXCHK02");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXCHK02"}"#).expect("write rep");
    let rep = rep.to_string_lossy().into_owned();
    let chk = dir.join("check.json");
    std::fs::write(
        &chk,
        r#"{"program":"RGXCHK02","verdict":"INCOMPLETE","skipped_sections":["本体碰撞"],
            "sections":[
              {"key":"reach","name":"可达性","status":"PASS","reason":null},
              {"key":"self_collision","name":"本体碰撞","status":"SKIPPED","reason":"缺 --robot-mesh"}],
            "context":{"model":"R558","pr_table":null,"frames":null}}"#,
    )
    .expect("write check");
    let chk = chk.to_string_lossy().into_owned();

    let (code, stdout, stderr) = cli(&["diff-rg", &rep, "--ls", &ls, "--check", &chk, "--json"]);
    assert_eq!(code, 3, "{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");

    let resp = mcp_call("diff_rg", json!({"report": rep, "ls": ls, "check": chk}));
    assert_eq!(resp["result"]["isError"], json!(false), "{resp}");
    let mcp_v = payload(&resp);

    assert_shared_identical(&mcp_v, &cli_v, "diff_rg(带体检)");
    // 逐段明细进了 rgx_side（与 CLI 同形状）。
    assert_eq!(
        mcp_v["rgx_side"]["check_sections"][1]["key"],
        json!("self_collision")
    );
    assert_eq!(mcp_v["overall_verdict"], json!("待对拍"));
    assert_eq!(mcp_v["success"], json!(false));
    // 上下文：rgx 侧机型从体检 JSON 的 context 进来。
    assert_eq!(mcp_v["context"]["rgx_side"]["model"], json!("R558"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diff_rg_有不一致时整体判不一致且退出码为一() {
    let dir = tmpdir("diff-differ");
    let ls = write_ls(&dir, "RGXDIFF03");
    let rep = dir.join("rep.json");
    // RG 说拒收，rgx 说能装载 ⇒ 不一致。
    std::fs::write(
        &rep,
        r#"{"program":"RGXDIFF03","bytes":1,"crlf_only":true,
            "compile":{"copy_message":"Error occurred during load","registered":false}}"#,
    )
    .expect("write rep");
    let rep = rep.to_string_lossy().into_owned();

    let (code, stdout, stderr) = cli(&["diff-rg", &rep, "--ls", &ls, "--json"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    let cli_v: Value = serde_json::from_str(&stdout).expect("cli json");

    let resp = mcp_call("diff_rg", json!({"report": rep, "ls": ls}));
    let mcp_v = payload(&resp);
    assert_shared_identical(&mcp_v, &cli_v, "diff_rg(不一致)");
    assert_eq!(mcp_v["overall_verdict"], json!("不一致"));
    assert_eq!(mcp_v["success"], json!(false));
    assert_eq!(mcp_v["exit_code"], json!(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn diff_rg_输入错走_iserror_不产生半份结论() {
    // ① 报告读不到
    let resp = mcp_call("diff_rg", json!({"report": "/nonexistent/report.json"}));
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    // ② 缺报告参数
    let resp = mcp_call("diff_rg", json!({}));
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    // ③ 报告里没有 file 且没给 ls ⇒ 不知道拿哪份 .ls 对拍
    let dir = tmpdir("diff-bad");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXNOLS"}"#).expect("write");
    let resp = mcp_call("diff_rg", json!({"report": rep.to_string_lossy()}));
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    // ④ 体检 JSON 属于另一个程序 ⇒ 拒绝混比（CLI 的退出码 2）
    let ls = write_ls(&dir, "RGXMIX01");
    let rep2 = dir.join("rep2.json");
    std::fs::write(&rep2, r#"{"program":"RGXMIX01","file":"RGXMIX01.LS"}"#).expect("write");
    let resp = mcp_call(
        "diff_rg",
        json!({
            "report": rep2.to_string_lossy(),
            "ls": ls,
            "check_json": {"program": "OTHERPROG", "verdict": "PASS"}
        }),
    );
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(text.contains("拒绝混比"), "{text}");
    // ⑤ 不是 `rgx check --json` 的输出（缺 verdict）⇒ isError
    let resp = mcp_call(
        "diff_rg",
        json!({"report": rep2.to_string_lossy(), "ls": ls, "check_json": {"foo": 1}}),
    );
    assert_eq!(resp["result"]["isError"], json!(true), "{resp}");
    let _ = std::fs::remove_dir_all(&dir);
}
