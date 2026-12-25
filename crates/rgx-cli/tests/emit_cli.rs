//! `rgx emit ls` 端到端：moves.json → `.ls` → `fmt roundtrip` → `check`。
//!
//! 判据口径（不写「顺便绿」的断言）：
//! - 字节契约：CRLF 无裸 LF、关节块无 CONFIG、笛卡尔块带 CONFIG（给了就写）；
//! - 往返：`positions_lost == 0`（读面数出来的，不是自说自话）；
//! - `check` 两档：缺 mesh/obstacle ⇒ `INCOMPLETE`/exit 3；给全夹具 ⇒ `PASS`/exit 0。

use std::path::{Path, PathBuf};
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
fn middle_underscore_name_is_accepted_and_leading_underscore_is_rejected() {
    let dir = tmp_dir("underscore_name");
    let input = fixture("moves_synth.json");
    let good = dir.join("R01_SWH_XX.ls");
    let (code, stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "R01_SWH_XX",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        good.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "stdout={stdout}\nstderr={stderr}");
    let text = std::fs::read_to_string(&good).expect("read good .ls");
    assert!(
        text.starts_with("/PROG  R01_SWH_XX\r\n"),
        "中间下划线名应写出：{text}"
    );

    // 首字符下划线仍拒（KTRANS V9.40 实测 `_prog` 报 Character found is unexpected）。
    let bad = dir.join("_prog1.ls");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "_prog1",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        bad.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stderr={stderr}");
    assert!(stderr.contains("首字符不能是下划线"), "{stderr}");
    assert!(!stderr.contains("Id expected"), "{stderr}");
    assert!(!bad.exists(), "非法名不得落盘");
    let _ = std::fs::remove_dir_all(&dir);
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
    // 2026-12-09：装载兼容与 RG 对拍补进工具面（10 → 12）；#148 新增 studio_apply_ops（12 → 13）；
    // 2026-12-23 新增批量体检 check_batch（13 → 14）；新增备份保真扫描 scan（14 → 15）。
    assert_eq!(names.len(), 15, "{names:?}");
    for want in [
        "emit_ls",
        "check_program",
        "check_batch",
        "scan",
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

fn emit_sidecar_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.contains(".tmp-") || name.contains(".bak-"))
        .collect();
    names.sort();
    names
}

fn assert_no_emit_sidecars(dirs: &[&Path]) {
    for dir in dirs {
        let leftovers = emit_sidecar_names(dir);
        assert!(
            leftovers.is_empty(),
            "目录 {} 遗留临时/备份文件：{leftovers:?}",
            dir.display()
        );
    }
}

fn dir_entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn second_output_directory_target_keeps_first_old_target_and_no_sidecars() {
    let dir = tmp_dir("second_fail");
    let out = dir.join("RGXDEMO01.LS");
    std::fs::write(&out, b"OLD LS").expect("seed old ls");
    let table_target = dir.join("table-is-dir");
    std::fs::create_dir(&table_target).expect("create dir target");
    let sentinel = table_target.join("sentinel.txt");
    std::fs::write(&sentinel, b"KEEP").expect("seed dir sentinel");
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
        table_target.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(stderr.contains("cannot write"), "{stderr}");
    assert!(
        stderr.contains(&table_target.display().to_string()),
        "错误必须指明失败目标 {}：{stderr}",
        table_target.display()
    );
    assert_eq!(
        std::fs::read(&out).expect("read old ls"),
        b"OLD LS",
        "第二份失败不得覆盖第一份旧内容"
    );
    assert!(table_target.is_dir(), "原目录目标不应被替换");
    assert_eq!(
        std::fs::read(&sentinel).expect("read sentinel"),
        b"KEEP",
        "目录内用户文件不得被动"
    );
    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(
        dir_entry_names(&dir),
        vec!["RGXDEMO01.LS".to_string(), "table-is-dir".to_string()]
    );
}

#[test]
fn missing_parent_is_rejected_before_writing_first_target() {
    let dir = tmp_dir("missing_parent");
    let out = dir.join("RGXDEMO01.LS");
    std::fs::write(&out, b"OLD LS").expect("seed old ls");
    let missing = dir.join("missing-dir");
    let table_target = missing.join("RGXDEMO01.va");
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
        table_target.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(stderr.contains("cannot write"), "{stderr}");
    assert!(
        stderr.contains(&table_target.display().to_string()),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&out).expect("read old ls"), b"OLD LS");
    assert!(!missing.exists(), "父目录不存在时不得自动创建");
    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(dir_entry_names(&dir), vec!["RGXDEMO01.LS".to_string()]);
}

#[test]
fn parent_file_is_rejected_before_writing_first_target() {
    let dir = tmp_dir("file_parent");
    let out = dir.join("RGXDEMO01.LS");
    std::fs::write(&out, b"OLD LS").expect("seed old ls");
    let blocker = dir.join("blocker");
    std::fs::write(&blocker, b"NOT_A_DIR").expect("seed parent file");
    let table_target = blocker.join("RGXDEMO01.va");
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
        table_target.to_str().expect("utf8"),
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "stdout={stdout}\nstderr={stderr}");
    assert!(stderr.contains("cannot write"), "{stderr}");
    assert!(
        stderr.contains(&table_target.display().to_string()),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&out).expect("read old ls"), b"OLD LS");
    assert_eq!(std::fs::read(&blocker).expect("read blocker"), b"NOT_A_DIR");
    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(
        dir_entry_names(&dir),
        vec!["RGXDEMO01.LS".to_string(), "blocker".to_string()]
    );
}

#[test]
fn atomic_success_replaces_both_targets_parses_ls_and_va_and_leaves_no_sidecars() {
    let dir = tmp_dir("atomic_ok");
    let out = dir.join("RGXDEMO01.ls");
    let table = dir.join("RGXDEMO01.va");
    std::fs::write(&out, b"OLD LS").expect("seed old ls");
    std::fs::write(&table, b"OLD VA").expect("seed old va");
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
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json summary");
    assert_eq!(v["program"], "RGXDEMO01", "{v}");
    assert_eq!(v["crlf"], serde_json::json!(true), "{v}");
    assert_eq!(v["positions_lost"], 0, "{v}");
    assert_eq!(v["positions_to_pr"], serde_json::json!(true), "{v}");
    assert_eq!(v["pr_table"], serde_json::json!(true), "{v}");

    let ls = std::fs::read(&out).expect("read new ls");
    assert_ne!(ls, b"OLD LS", "旧 .ls 必须被替换");
    assert_eq!(v["bytes"].as_u64(), Some(ls.len() as u64), "{v}");
    let parsed_ls = rgx_fmt::ls::LsFile::parse_bytes(&ls).expect("emitted .ls 必须可解析");
    assert_eq!(parsed_ls.program_name, "RGXDEMO01");
    assert!(ls.windows(4).any(|w| w == b"J PR"), "运动行应引用 PR");

    let va_text = std::fs::read_to_string(&table).expect("read new va");
    assert_ne!(va_text, "OLD VA", "旧 .va 必须被替换");
    let parsed_va = rgx_fmt::va::parse_table_text(&va_text).expect("emitted .va 必须可解析");
    assert!(!parsed_va.is_empty(), "PR 表不能为空");
    assert!(parsed_va.get(1).is_some(), "PR[1] 必须存在");

    let (code, roundtrip_out, roundtrip_err) =
        rgx(&["fmt", "roundtrip", out.to_str().expect("utf8")]);
    assert_eq!(code, 0, "stdout={roundtrip_out}\nstderr={roundtrip_err}");
    assert!(roundtrip_out.contains("ROUNDTRIP OK"), "{roundtrip_out}");

    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(
        dir_entry_names(&dir),
        vec!["RGXDEMO01.ls".to_string(), "RGXDEMO01.va".to_string()]
    );
}

#[test]
fn only_out_only_stdout_and_require_rg_loadable_negative_unchanged() {
    let input = fixture("moves_synth.json");

    // 仅 stdout：程序正文走 stdout，notes 走 stderr，不写任何文件。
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
    assert!(stdout.ends_with("/END\r\n"), "{stdout}");
    assert!(!stdout.contains("姿态角"), "note 不能混进程序正文");
    assert!(stderr.contains("姿态角"), "{stderr}");

    // 仅 --out：只落 .ls，stdout 是 notes。
    let dir = tmp_dir("only_out");
    let out = dir.join("RGXDEMO01.ls");
    let (code, out_stdout, out_stderr) = rgx(&[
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
    assert_eq!(code, 0, "stdout={out_stdout}\nstderr={out_stderr}");
    assert!(out_stdout.contains("姿态角"), "{out_stdout}");
    let ls = std::fs::read(&out).expect("read .ls");
    assert_eq!(ls, stdout.as_bytes(), "仅落盘与纯 stdout 的 .ls 字节应一致");
    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(dir_entry_names(&dir), vec!["RGXDEMO01.ls".to_string()]);

    // --require-rg-loadable 负控：moves_synth 含圆弧 ⇒ 落盘前拒绝，旧目标分毫不动。
    let dir = tmp_dir("require_loadable");
    let out = dir.join("RGXDEMO01.LS");
    let table = dir.join("RGXDEMO01.va");
    std::fs::write(&out, b"OLD LS").expect("seed old ls");
    std::fs::write(&table, b"OLD VA").expect("seed old va");
    let (code, req_stdout, req_stderr) = rgx(&[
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
        "--require-rg-loadable",
    ]);
    assert_eq!(code, 2, "stdout={req_stdout}\nstderr={req_stderr}");
    assert!(req_stderr.contains("--require-rg-loadable"), "{req_stderr}");
    assert!(req_stderr.contains("错因码"), "{req_stderr}");
    assert_eq!(std::fs::read(&out).expect("read old ls"), b"OLD LS");
    assert_eq!(std::fs::read(&table).expect("read old va"), b"OLD VA");
    assert_no_emit_sidecars(&[&dir]);
    assert_eq!(
        dir_entry_names(&dir),
        vec!["RGXDEMO01.LS".to_string(), "RGXDEMO01.va".to_string()]
    );
}

// ---------------------------------------------------------------- R-RUST-1：程序名显式逃生口

/// 通过 MCP `tools/call` 调 `emit_ls`：返回 `{"isError": bool, "text": <content[0].text>}`。
fn mcp_emit_ls(arguments: serde_json::Value) -> serde_json::Value {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .arg("mcp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn rgx mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        let init = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n";
        let call = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{{\"name\":\"emit_ls\",\"arguments\":{}}}}}\n",
            arguments
        );
        stdin.write_all(init.as_bytes()).expect("write init");
        stdin.write_all(call.as_bytes()).expect("write call");
    }
    let out = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let last = stdout.lines().last().expect("至少一行响应");
    let v: serde_json::Value = serde_json::from_str(last).expect("last line must be JSON");
    let result = &v["result"];
    serde_json::json!({
        "isError": result["isError"].clone(),
        "text": result["content"][0]["text"].clone(),
    })
}

/// #276 默认已宽：真机产线名（含中间下划线 / 无数字 / 14 字符 ≤36）默认即写出 rc=0。
#[test]
fn default_name_policy_accepts_real_production_names() {
    let dir = tmp_dir("nonstd_default");
    let input = fixture("moves_synth.json");

    // MI01_TCP_CHECK：14 字符（旧团队约定 >12，但 ≤36）⇒ 默认收。
    let out = dir.join("MI01_TCP_CHECK.ls");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "MI01_TCP_CHECK",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "默认应收（stderr={stderr}）");
    let text = std::fs::read_to_string(&out).expect("read .ls");
    assert!(text.starts_with("/PROG  MI01_TCP_CHECK\r\n"), "{text}");

    // CAP_PRESSURE：12 字符缺数字（旧团队约定 missing_digit）⇒ 默认收，仅提示缺数字。
    let out2 = dir.join("CAP_PRESSURE.ls");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "CAP_PRESSURE",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        out2.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "CAP_PRESSURE 默认应收（stderr={stderr}）");
    assert!(out2.exists(), "默认应收且落盘");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `--strict-name` 反向 opt-in 旧团队约定：>12 拒、缺数字仅提示不拦；`--json.name_policy` 区分 default/strict。
#[test]
fn strict_name_flag_rejects_over_12_and_default_is_wide() {
    let dir = tmp_dir("strict_name");
    let input = fixture("moves_synth.json");

    // MI01_TCP_CHECK 14 字符 >12 ⇒ strict 拒（too_long）。
    let out = dir.join("MI01_TCP_CHECK.ls");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "MI01_TCP_CHECK",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--strict-name",
        "--out",
        out.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 2, "strict 应拒 >12（stderr={stderr}）");
    assert!(
        stderr.contains("团队约定"),
        "strict 拒收必须点明团队约定：{stderr}"
    );
    assert!(!out.exists());

    // CAP_PRESSURE 12 字符缺数字 ⇒ strict 仅 lint 不拦（#276：MissingDigit 绝不 Err）。
    let out2 = dir.join("CAP_PRESSURE.ls");
    let (code, _stdout, stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "CAP_PRESSURE",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--strict-name",
        "--out",
        out2.to_str().expect("utf8"),
    ]);
    assert_eq!(code, 0, "strict 下缺数字只提示不拦（stderr={stderr}）");

    // --json：默认 name_policy=default；--strict-name=strict。
    let (code, stdout, _stderr) = rgx(&[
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
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["name_policy"], "default", "{v}");
    let (code, stdout, _stderr) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "RGXDEMO01",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--strict-name",
        "--json",
    ]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["name_policy"], "strict", "{v}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 硬合法性（首字符下划线 / 首字符非字母 / 非 ASCII / 超 36）始终生效：任何 flag 都 rc=2。
#[test]
fn name_flags_still_reject_hard_errors() {
    let input = fixture("moves_synth.json");
    let over = "A".repeat(37);
    for name in ["_prog1", "1PROG", "RGX程序1", over.as_str()] {
        for flag in ["--strict-name", "--allow-nonstandard-name"] {
            let (code, _stdout, stderr) = rgx(&[
                "emit",
                "ls",
                &input,
                "--name",
                name,
                "--joint-speed",
                "100%",
                "--config",
                "N U T, 0, 0, 0",
                flag,
            ]);
            assert_eq!(
                code, 2,
                "name={name:?} flag={flag} 是硬错，不得放行（stderr={stderr}）"
            );
        }
    }
}

/// `--allow-nonstandard-name` 已废弃：不再改变策略（仍 default）、warn 提示改用 --strict-name。
#[test]
fn allow_nonstandard_name_is_deprecated_noop() {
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
        "--allow-nonstandard-name",
        "--json",
    ]);
    assert_eq!(code, 0, "stderr={stderr}");
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).expect("json");
    assert_eq!(v["name_policy"], "default", "{v} 已废开关不应改策略");
    let warn = v["warn"]
        .as_array()
        .expect("warn")
        .iter()
        .filter_map(|w| w.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(warn.contains("已废弃"), "warn 应说明已废弃：{warn}");
    assert!(
        warn.contains("--strict-name"),
        "warn 应引导 --strict-name：{warn}"
    );
}

/// CLI 与 MCP `emit_ls` 同源：默认两边都收真机名；`--strict-name`/`strict_name` 两边都拒 >12。
#[test]
fn cli_and_mcp_default_name_policy_agree() {
    let input = fixture("moves_synth.json");

    // 默认：CLI 收、MCP 也收（isError=false），name_policy 同为 default。
    let (cli_code, cli_out, cli_err) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "MI01_TCP_CHECK",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(cli_code, 0, "CLI 默认应收：{cli_err}");
    let cli_v: serde_json::Value = serde_json::from_str(cli_out.trim()).expect("cli json");
    let mcp_default = mcp_emit_ls(serde_json::json!({
        "path": input,
        "name": "MI01_TCP_CHECK",
        "joint_speed": "100%",
        "config": "N U T, 0, 0, 0",
    }));
    assert_eq!(
        mcp_default["isError"],
        serde_json::json!(false),
        "MCP 默认应收：{mcp_default}"
    );
    let mcp_v: serde_json::Value =
        serde_json::from_str(mcp_default["text"].as_str().expect("text")).expect("mcp json");
    assert_eq!(cli_v["name_policy"], "default", "{cli_v}");
    assert_eq!(mcp_v["name_policy"], "default", "{mcp_v}");
    assert_eq!(cli_v["program"], mcp_v["program"], "{cli_v} vs {mcp_v}");

    // strict：CLI 拒、MCP 也拒（>12）。
    let (cli_code, _o, _e) = rgx(&[
        "emit",
        "ls",
        &input,
        "--name",
        "MI01_TCP_CHECK",
        "--joint-speed",
        "100%",
        "--config",
        "N U T, 0, 0, 0",
        "--strict-name",
    ]);
    assert_eq!(cli_code, 2, "CLI strict 应拒");
    let mcp_strict = mcp_emit_ls(serde_json::json!({
        "path": input,
        "name": "MI01_TCP_CHECK",
        "joint_speed": "100%",
        "config": "N U T, 0, 0, 0",
        "strict_name": true,
    }));
    assert_eq!(
        mcp_strict["isError"],
        serde_json::json!(true),
        "MCP strict 也应拒：{mcp_strict}"
    );
}

/// 双跑确定性：同参数（含已废弃的 `--allow-nonstandard-name`）两次生成 `.ls` 字节完全一致。
#[test]
fn allow_nonstandard_name_double_run_is_byte_identical() {
    let dir = tmp_dir("nonstd_double");
    let input = fixture("moves_synth.json");
    let mut produced: Vec<Vec<u8>> = Vec::new();
    for tag in ["a", "b"] {
        let sub = dir.join(tag);
        std::fs::create_dir_all(&sub).expect("sub dir");
        let out = sub.join("MI01_TCP_CHECK.ls");
        let (code, _stdout, stderr) = rgx(&[
            "emit",
            "ls",
            &input,
            "--name",
            "MI01_TCP_CHECK",
            "--joint-speed",
            "100%",
            "--config",
            "N U T, 0, 0, 0",
            "--allow-nonstandard-name",
            "--out",
            out.to_str().expect("utf8"),
        ]);
        assert_eq!(code, 0, "stderr={stderr}");
        produced.push(std::fs::read(&out).expect("read .ls"));
    }
    assert_eq!(produced[0], produced[1], "同参数双跑 .ls 字节必须一致");
    let _ = std::fs::remove_dir_all(&dir);
}
