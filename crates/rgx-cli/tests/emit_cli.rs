//! `rgx emit ls` 端到端：moves.json → `.ls` → `fmt roundtrip` → `check`。
//!
//! 判据口径（不写「顺便绿」的断言）：
//! - 字节契约：CRLF 无裸 LF、关节块无 CONFIG、笛卡尔块带 CONFIG（给了就写）；
//! - 往返：`positions_lost == 0`（读面数出来的，不是自说自话）；
//! - `check` 两档：缺 mesh/obstacle ⇒ `INCOMPLETE`/exit 3；给全夹具 ⇒ `PASS`/exit 0。

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> String {
    format!("{}/../../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn tmp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rgx_emit_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

/// 生成成功的完整参数（含 `--joint-speed` 与 `--config`，缺一不可）。
fn emit_ok_into(input: &str, out: &str) -> (i32, String, String) {
    rgx(&[
        "emit",
        "ls",
        input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        out,
    ])
}

#[test]
fn emit_from_moves_synth_is_parseable_and_roundtrips() {
    let dir = tmp_dir("ok");
    let out = dir.join("RGXDEMO01.ls");
    let out_s = out.to_str().expect("utf8");
    let input = fixture("moves_synth.json");

    let (code, stdout, stderr) = emit_ok_into(&input, out_s);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");

    let bytes = std::fs::read(&out).expect("read .ls");
    let text = String::from_utf8(bytes).expect("ascii only");
    assert!(text.starts_with("/PROG  RGXDEMO01\r\n"), "{text}");
    assert!(text.ends_with("/END\r\n"), "{text}");
    assert_eq!(
        text.matches('\n').count(),
        text.matches("\r\n").count(),
        "每一处 \\n 都必须带 \\r"
    );
    assert!(!text.contains("LBL["), "本轮不生成循环标签");
    assert!(!text.contains("JMP"), "本轮不生成 JMP");

    // 关节块无 CONFIG；笛卡尔块有（因为给了 --config）。
    let pos = text.split("/POS").nth(1).expect("/POS");
    let mut joint_blocks = 0usize;
    let mut cart_blocks = 0usize;
    for block in pos.split("P[").skip(1) {
        let body = block.split("};").next().unwrap_or(block);
        if body.contains("J1 =") {
            joint_blocks += 1;
            assert!(!body.contains("CONFIG"), "关节块不许带 CONFIG：{body}");
        }
        if body.contains("X =") {
            cart_blocks += 1;
            assert!(
                body.contains("CONFIG : 'N U T, 0, 0, 0'"),
                "笛卡尔块必须原样写出 CONFIG：{body}"
            );
        }
    }
    assert_eq!(joint_blocks, 2, "J 段应有 P[1]/P[2]");
    assert!(cart_blocks >= 3, "L/C 段应有至少 3 个笛卡尔块");

    // 读面往返：ROUNDTRIP OK（字节级）+ 没有静默丢块。
    let (code, stdout, stderr) = rgx(&["fmt", "roundtrip", out_s]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    assert!(stdout.contains("ROUNDTRIP OK"), "{stdout}");

    // --json 的 positions_lost 由读面数出来（不是自报）。
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["positions_lost"], 0, "{v}");
    assert_eq!(v["crlf"], true, "{v}");
    assert_eq!(v["program"], "RGXDEMO01", "{v}");
    assert!(v["ls"].as_str().unwrap_or("").contains("/PROG  RGXDEMO01"));
}

#[test]
fn out_basename_must_equal_name() {
    let dir = tmp_dir("name");
    let out = dir.join("other.ls");
    let input = fixture("moves_synth.json");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("--name"), "{stderr}");
}

#[test]
fn ut_zero_is_usage_error() {
    let input = fixture("moves_synth.json");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--ut",
        "0",
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("ASBN-022"), "{stderr}");
}

#[test]
fn cartesian_point_without_config_is_rejected() {
    let input = fixture("moves_synth.json");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("缺 CONFIG"), "{stderr}");
    assert!(stderr.contains("--config"), "{stderr}");
}

#[test]
fn json_notes_state_cannot_run() {
    let input = fixture("moves_synth.json");
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    let notes = v["notes"].as_array().expect("notes");
    assert!(
        notes
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("只有原生 .TP")),
        "notes 必须写明「只有原生 .TP 能跑运动」：{v}"
    );
    assert!(
        notes
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("不是「能跑」")),
        "notes 必须写明交付顶格不是「能跑」：{v}"
    );
}

#[test]
fn check_is_incomplete_without_fixtures() {
    let dir = tmp_dir("incomplete");
    let out = dir.join("RGXDEMO01.ls");
    let out_s = out.to_str().expect("utf8");
    let input = fixture("moves_synth.json");
    let (code, _stdout, stderr) = emit_ok_into(&input, out_s);
    assert_eq!(code, 0, "stderr={stderr}");

    let (code, stdout, stderr) = rgx(&[
        "check",
        out_s,
        "--model",
        &fixture("synth6-3d.def"),
        // J 段是 `%` 速度：`rgx check` 需要速度包络才能换算时长（G3.3 未建模），
        // 按文档给 `--assume-seconds`（输出会标注这是假设）。不改 emit 的输出去迎合 check。
        "--assume-seconds",
        "1.0",
        "--json",
    ]);
    assert_eq!(
        code, 3,
        "缺 mesh/obstacle 应是 INCOMPLETE/3：{stdout}\n{stderr}"
    );
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["verdict"], "INCOMPLETE", "{v}");
}

#[test]
fn check_is_pass_with_all_fixtures() {
    let dir = tmp_dir("pass");
    let out = dir.join("RGXDEMO01.ls");
    let out_s = out.to_str().expect("utf8");
    let input = fixture("moves_synth.json");
    let (code, _stdout, stderr) = emit_ok_into(&input, out_s);
    assert_eq!(code, 0, "stderr={stderr}");

    let (code, stdout, stderr) = rgx(&[
        "check",
        out_s,
        "--model",
        &fixture("synth6-3d.def"),
        "--robot-mesh",
        &fixture("rig_synth_clear.json"),
        "--obstacle",
        &fixture("obstacle_box_far_synth.json"),
        "--assume-seconds",
        "1.0",
        "--json",
    ]);
    assert_eq!(code, 0, "给全夹具应是 PASS/0：{stdout}\n{stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["verdict"], "PASS", "{v}");
}

#[test]
fn positions_to_pr_emits_table() {
    let dir = tmp_dir("pr");
    let out = dir.join("RGXDEMO01.ls");
    let table = dir.join("RGXDEMO01.va");
    let input = fixture("moves_synth.json");
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--positions-to-pr",
        "--pr-table-out",
        table.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let text = String::from_utf8(std::fs::read(&out).expect("ls")).expect("ascii");
    assert!(text.contains("J PR["), "运动行应引用 PR[]：{text}");
    let pos = text.split("/POS").nth(1).expect("/POS");
    assert!(!pos.contains("P[1]"), "/POS 在 PR 模式下应留空：{pos}");
    let va = std::fs::read_to_string(&table).expect("pr table");
    assert!(va.starts_with("PR[1]"), "{va}");
    assert!(va.contains("J1 = "), "关节块角度即度：{va}");
}

#[test]
fn pose_zero_note_is_visible_in_json_and_text() {
    let dir = tmp_dir("pose_note");
    let out = dir.join("RGXDEMO01.ls");
    let out_s = out.to_str().expect("utf8");
    let input = fixture("moves_synth.json");

    // `--json` 的 notes 里必须有「姿态角」与「0,0,0」两个关键词（防被误删）。
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    let notes = v["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .filter_map(|n| n.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(notes.contains("姿态角"), "{notes}");
    assert!(notes.contains("0,0,0"), "{notes}");

    // 落盘模式：notes 打在 stdout（人能看见）。
    let (code, stdout, stderr) = emit_ok_into(&input, out_s);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stdout.contains("姿态角"),
        "落盘后 stdout 应带 note：{stdout}"
    );

    // 不落盘：stdout 是纯 .ls，notes 走 stderr（不污染程序正文）。
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(stdout.starts_with("/PROG  RGXDEMO01\r\n"), "{stdout}");
    assert!(stderr.contains("姿态角"), "{stderr}");
    assert!(!stdout.contains("姿态角"), "note 不能混进程序正文");
}

/// B3 接线后：`tools/list` 里必须真有 `emit_ls`（不只看 `mcp_tool_spec()` 存在）。
#[test]
fn mcp_stdio_lists_emit_ls_and_the_other_two() {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        stdin
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n\
                  {\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n",
            )
            .expect("write");
    }
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout.lines().last().expect("至少一行响应");
    let v: serde_json::Value = serde_json::from_str(last).expect("last line must be JSON");
    let names: Vec<&str> = v["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    // 2026-12-09：装载兼容与 RG 对拍补进工具面（10 → 12）；#148 新增 studio_apply_ops（12 → 13）。
    assert_eq!(names.len(), 13, "{names:?}");
    for want in [
        "emit_ls",
        "check_program",
        "validate_chunk",
        "compat_ls",
        "diff_rg",
    ] {
        assert!(names.contains(&want), "缺 {want}: {names:?}");
    }
}

/// `/POS` 的 W/P/R **字母序**：`moves.json` 的 `w/p/r` 必须原样落到 `/POS` 的
/// 第 4/5/6 个数字，且标签顺序是 `W → P → R`（2026-12-11 需求 v24）。
///
/// 为什么单列一条：这条链路的**语义**全在「哪个字母是哪个轴」上，而 v22 的根因
/// 正是 `Pose` 的 `w` 存了绕 Z 的角。当时 `emit` 没改代码就"对了"，因为
/// `pose6()` 一直按 `[x,y,z,w,p,r]` 写；但那只是**碰巧**——没人钉住它，
/// 下一次谁把 `Pose` 字段或 `pose6()` 改一处，`.ls` 就会静默写出另一个姿态。
/// 取 W/P/R 三值互不相同、且 P 不在 ±90（避开万向锁的等价表示），
/// 这样任何一次字母对调或顺序打乱都会立刻红。
#[test]
fn cartesian_pos_writes_wpr_in_fanuc_letter_order() {
    let dir = tmp_dir("wpr_order");
    let input = dir.join("moves_wpr.json");
    let out = dir.join("RGXDEMO01.ls"); // --out 必须与 --name 同名
    // W=30（绕 X）、P=20（绕 Y）、R=10（绕 Z）：三个都非零且互不相等。
    std::fs::write(
        &input,
        r#"{"moves":[{"kind":"L",
             "from":{"x":500.0,"y":100.0,"z":400.0,"w":30.0,"p":20.0,"r":10.0},
             "to":{"x":600.0,"y":100.0,"z":400.0,"w":30.0,"p":20.0,"r":10.0},
             "mm_per_s":200.0,"term":"FINE"}]}"#,
    )
    .expect("write moves");

    let (code, stdout, stderr) =
        emit_ok_into(input.to_str().expect("utf8"), out.to_str().expect("utf8"));
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let text = std::fs::read_to_string(&out).expect("read .ls");
    let pos = text.split("/POS").nth(1).expect("/POS");
    let block = pos
        .split("P[1]{")
        .nth(1)
        .expect("P[1]")
        .split("};")
        .next()
        .expect("block");

    // ① 标签顺序：X → Y → Z → W → P → R 在文本里必须递增出现。
    let mut cursor = 0usize;
    for label in ["X =", "Y =", "Z =", "W =", "P =", "R ="] {
        let at = block[cursor..]
            .find(label)
            .unwrap_or_else(|| panic!("缺 {label} 或顺序不对：{block}"));
        cursor += at + label.len();
    }

    // ② 标签 → 数值：w/p/r 必须落在自己的字母上（不是互换后的位置）。
    let value_of = |label: &str| -> f64 {
        let after = block
            .split(label)
            .nth(1)
            .unwrap_or_else(|| panic!("缺 {label}：{block}"));
        after
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or_else(|| panic!("{label} 后面不是数字：{after}"))
    };
    assert!((value_of("X =") - 500.0).abs() < 1e-6, "{block}");
    assert!((value_of("Y =") - 100.0).abs() < 1e-6, "{block}");
    assert!((value_of("Z =") - 400.0).abs() < 1e-6, "{block}");
    assert!(
        (value_of("W =") - 30.0).abs() < 1e-6,
        "W 必须是绕 X 的那个角：{block}"
    );
    assert!((value_of("P =") - 20.0).abs() < 1e-6, "{block}");
    assert!(
        (value_of("R =") - 10.0).abs() < 1e-6,
        "R 必须是绕 Z 的那个角：{block}"
    );

    // ③ 读回来也必须一致（读面与写面同一口径，不靠人眼）。
    let (code, stdout, stderr) = rgx(&["compat", "ls", out.to_str().expect("utf8"), "--json"]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("compat json");
    assert_eq!(v["loadable"], serde_json::json!(true), "{v}");
}

/// `--loop`：`LBL[1]` 开头 + `JMP LBL[1]` 收尾，且**离线装载兼容判据仍判可装载**。
///
/// 为什么单列：单程程序在控制器上跑完必然 `ABORTED`（`END` 语义），量节拍/看连续
/// `RUNNING` 要的是循环形态。而 `compat ls` 是我们离线的「装载器同不同意」代理——
/// 它若把 `LBL/JMP` 判成不可装载，说明这条形态连第一关都没过。
#[test]
fn loop_flag_wraps_program_and_stays_loadable() {
    let dir = tmp_dir("loop");
    let out = dir.join("RGXDEMO01.ls");
    let out_s = out.to_str().expect("utf8");
    // 自己造 J+L：`moves_synth.json` 里有圆弧（C），而 `compat ls` 会（正确地）
    // 判圆弧不可装载 —— 那是另一条已知边界，别让它污染本用例。
    let input = dir.join("moves_loop.json");
    std::fs::write(
        &input,
        r#"{"moves":[
             {"kind":"J","from":[0,0,0,0,0,0],"to":[20,10,10,0,30,0],"seconds":2.0,"term":"FINE"},
             {"kind":"L","from":{"x":600.0,"y":0.0,"z":500.0,"w":-180.0,"p":-40.0,"r":0.0},
              "to":{"x":700.0,"y":0.0,"z":500.0,"w":-180.0,"p":-40.0,"r":0.0},
              "mm_per_s":200.0,"term":"CNT50"}]}"#,
    )
    .expect("write moves");

    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        input.to_str().expect("utf8"),
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--loop",
        "--out",
        out_s,
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let text = std::fs::read_to_string(&out).expect("read .ls");

    assert!(
        text.contains("   1:  LBL[1] ;"),
        "LBL 尾部分号不能省（控制器样本 PLOOP.LS 就是 `LBL[1] ;`）：{text}"
    );
    assert!(text.contains("JMP LBL[1] ;"), "{text}");
    // 程序 END 不许出现（`/END` 是文件段）
    assert!(
        !text.contains("  END\r\n"),
        "loop 形态不许写程序 END：{text}"
    );
    // 行号必须连续且不重复（LBL 占 1，运动顺延）
    assert!(text.contains("   2:  "), "{text}");

    let (code, stdout, stderr) = rgx(&["compat", "ls", out_s, "--json"]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("compat json");
    assert_eq!(v["loadable"], serde_json::json!(true), "{v}");
}
