//! `rgx reach --json` 的机器可读契约（自动对拍脚本就靠这个）。
//!
//! 两条判据都来自实查踩到的坑（2026-12-08）：
//! 1. `--limits-file` + `--json` 同用时，人读的 `limits: ...` 曾经打到 **stdout**，
//!    直接把 JSON 文档打坏；
//! 2. 只给 `reachable` 布尔时，「够得着但超限位」与「FK 本身失败」在 JSON 里都是 null，
//!    机器分不出原因 ⇒ 必须有显式 `verdict` 字符串。

use std::path::PathBuf;
use std::process::Command;

fn fx(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
        .to_string_lossy()
        .replace('\\', "/")
}

fn reach_json(poses: &str) -> (i32, serde_json::Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            poses,
            "--limits-file",
            &fx("limits_synth6.json"),
            "--json",
        ])
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!("--json 必须是单个 JSON 文档（人读行只能走 stderr）：{e}\nstdout={stdout}")
    });
    (code, v, stderr)
}

#[test]
fn limits_file_with_json_keeps_stdout_pure() {
    // 位姿按 FANUC 字母给：`500,0,400,0,0,180` = 绕 Z 翻 180（2026-12-12 前写成
    // `...,180,0,0`，因为旧代码把 `w` 当绕 Z 的角）。同一条物理位姿，只是字母正过来。
    let (code, v, stderr) = reach_json("500,0,400,0,0,180");
    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        stderr.contains("limits:"),
        "人读提示应改走 stderr：{stderr}"
    );
    assert_eq!(v["limits_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert!(
        ["reachable", "unreachable", "outside_limits", "fk_error"]
            .contains(&p["verdict"].as_str().unwrap_or("")),
        "verdict 必须是四种显式字符串之一：{p}"
    );
    assert!(p["reachable"].is_boolean(), "reachable 仍保留布尔：{p}");
}

#[test]
fn far_point_is_unreachable_not_null() {
    let (code, v, stderr) = reach_json("9000,0,400,180,0,0");
    // 有不可达点 ⇒ 退出码 1（既有口径，别为了测试改成 0）
    assert_eq!(code, 1, "stderr={stderr}");
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("unreachable"));
    // 差得远要有残差数字（不能是 null）——否则机器分不清「差多远」
    assert!(
        p["best_pos_mm"].as_f64().is_some(),
        "不可达点应给出残差：{p}"
    );
}

// ---- 耦合限位（J2+J3 窗口）接进 `rgx reach`（2026-12-15）----
// 位姿 `500,0,400,0,0,180` 在 synth6 上可达，解 J2+J3 = 9.83 + (-29.26) = -19.43。

fn write_coupling_limits(min: f64, max: f64) -> String {
    let path = std::env::temp_dir().join(format!(
        "rgx_coupling_limits_{}_{}.json",
        min as i64, max as i64
    ));
    let body = format!(
        r#"{{"SYNTH 6AX":{{"joints":[[-180,180],[-180,180],[-180,180],[-180,180],[-180,180],[-180,180]],"couplings":[{{"coeffs":{{"j2":1.0,"j3":1.0}},"min":{min},"max":{max},"source":"test fixture"}}],"source":"test fixture"}}}}"#
    );
    std::fs::write(&path, body).expect("write temp limits");
    path.to_string_lossy().replace('\\', "/")
}

fn reach_json_with_limits(poses: &str, limits: &str) -> (i32, serde_json::Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "reach",
            "--model",
            &fx("synth6-3d.def"),
            "--poses",
            poses,
            "--limits-file",
            limits,
            "--json",
        ])
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("bad --json: {e}\nstdout={stdout}\nstderr={stderr}"));
    (code, v, stderr)
}

#[test]
fn coupling_window_inside_keeps_point_reachable() {
    // 旧实现（不接耦合）也会返回 reachable —— 这条钉住「接上以后窗内仍可达」。
    let limits = write_coupling_limits(-30.0, 10.0); // 含 -19.43
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(v["couplings_applied"], serde_json::json!(true));
    assert_eq!(v["limits_applied"], serde_json::json!(true));
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));
}

#[test]
fn coupling_window_outside_is_not_reachable() {
    // 未带耦合的基线：同一点旧行为=reachable（证「旧实现必红」）。
    let limits = fx("limits_synth6.json");
    let (code, v, _) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0);
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));

    // 把 J2+J3 窗口锁在 [0,10]（不含 -19.43）⇒ 解全被筛掉 ⇒ 非可达。
    let limits = write_coupling_limits(0.0, 10.0);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(v["couplings_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("outside_limits"));
}

// ---- 接受面包络（folded/extended 边界）接进 `rgx reach`（2026-12-15）----
// 边界值由已测接受面端点提供；代码只做可选筛选，不改标定/单轴阈值。

fn write_acceptance_limits(surface: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "rgx_acceptance_limits_{}_{}.json",
        std::process::id(),
        surface.len()
    ));
    let body = format!(
        r#"{{"SYNTH 6AX":{{"joints":[[-180,180],[-180,180],[-180,180],[-180,180],[-180,180],[-180,180]],"acceptance":{surface},"source":"test fixture"}}}}"#
    );
    std::fs::write(&path, body).expect("write temp limits");
    path.to_string_lossy().replace('\\', "/")
}

#[test]
fn acceptance_surface_inside_keeps_point_reachable() {
    let limits = write_acceptance_limits(
        r#"{"min_j2_plus_j3": -100.0, "max_wrist_x_mm": 100000.0, "source": "test fixture"}"#,
    );
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(v["acceptance_applied"], serde_json::json!(true));
    assert_eq!(v["points"][0]["verdict"], serde_json::json!("reachable"));
}

#[test]
fn acceptance_surface_outside_is_outside_limits_not_reachable() {
    // folded 下界锁到 1e6（全部解被筛掉）⇒ outside_limits
    let limits =
        write_acceptance_limits(r#"{"min_j2_plus_j3": 1000000.0, "source": "test fixture"}"#);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(v["acceptance_applied"], serde_json::json!(true));
    let p = &v["points"][0];
    assert_eq!(p["reachable"], serde_json::json!(false));
    assert_eq!(p["verdict"], serde_json::json!("outside_limits"));

    // extended 上界锁到 -1e9（全部解被筛掉）⇒ outside_limits
    let limits =
        write_acceptance_limits(r#"{"max_wrist_x_mm": -1000000000.0, "source": "test fixture"}"#);
    let (code, v, stderr) = reach_json_with_limits("500,0,400,0,0,180", &limits);
    assert_eq!(code, 1, "stderr={stderr}");
    assert_eq!(
        v["points"][0]["verdict"],
        serde_json::json!("outside_limits")
    );
}

// ---- `rgx reach --frames`：非零 UF/UT 程序必须换算到基座系（C2 对拍坐标系）----

fn temp_case(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rgx-reach-frames-{}-{}-{}",
        name,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir temp case");
    dir
}

fn reach_ls_json(
    ls: &std::path::Path,
    frames: Option<&std::path::Path>,
) -> (i32, serde_json::Value, String) {
    let frames_s = frames.map(|p| p.to_string_lossy().replace('\\', "/"));
    let mut args = vec![
        "reach".to_string(),
        ls.to_string_lossy().replace('\\', "/"),
        "--model".to_string(),
        fx("synth6-3d.def"),
        "--limits-file".to_string(),
        fx("limits_synth6.json"),
        "--json".to_string(),
    ];
    if let Some(f) = &frames_s {
        args.push("--frames".to_string());
        args.push(f.clone());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(&arg_refs)
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let v = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("bad --json: {e}\nstdout={stdout}\nstderr={stderr}"));
    (code, v, stderr)
}

fn framed_ls_uf_only() -> &'static str {
    "/PROG FRAMEDUF
/ATTR
/MN
   1:  L P[1] 200mm/sec FINE    ;
   2:  END
/POS
P[1]{
   GP1:
   UF : 1, UT : 0,
   X = 500.000, Y = 0.000, Z = 400.000,
   W = 0.000, P = 0.000, R = 180.000
};
/END
"
}

/// 正控 + 反假绿：同一份 UF:1 程序，不给 `--frames` 保持原始 XYZWPR（x=500 可达）；
/// 给零位帧表仍可达但必须报「已按 --frames 表换算」；把帧错设为 X+5000 后目标必须变成
/// x=5500 且判不可达（exit 1）——若实现忽略帧表或算错变换，此断言必红。
#[test]
fn reach_uses_frames_for_nonzero_uf_and_wrong_frame_is_caught() {
    let dir = temp_case("uf");
    let ls = dir.join("p.ls");
    std::fs::write(&ls, framed_ls_uf_only()).expect("write ls");
    let frames_zero = dir.join("frames_zero.txt");
    std::fs::write(
        &frames_zero,
        "$MNUFRAME[1]  X: 0.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write zero frames");
    let frames_far = dir.join("frames_far.txt");
    std::fs::write(
        &frames_far,
        "$MNUFRAME[1]  X: 5000.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write far frames");

    // ① 无 --frames：行为不变（原始 XYZWPR 直接求解）。
    let (code, v, stderr) = reach_ls_json(&ls, None);
    assert_eq!(code, 0, "stderr={stderr}");
    let p = &v["points"][0];
    assert_eq!(p["target"]["x"], serde_json::json!(500.0), "{p}");
    assert_eq!(p["verdict"], serde_json::json!("reachable"), "{p}");
    assert!(
        !stderr.contains("已按 --frames"),
        "没给帧表就不该声称已应用：{stderr}"
    );

    // ② 给零位帧表：应用了恒等帧，目标不变，但必须说清已按表换算。
    let (code, v, stderr) = reach_ls_json(&ls, Some(&frames_zero));
    assert_eq!(code, 0, "stderr={stderr}");
    let p = &v["points"][0];
    assert_eq!(p["target"]["x"], serde_json::json!(500.0), "{p}");
    assert_eq!(p["verdict"], serde_json::json!("reachable"), "{p}");
    assert!(
        stderr.contains("已按 --frames 表换算") && stderr.contains("1 个位置"),
        "应报告已应用帧：{stderr}"
    );

    // ③ 错帧（用户系 X+5000）⇒ 目标进基座系应加回 5000，变成 x=5500 不可达。
    // 若 `--frames` 被忽略，这里会仍是 x=500/reachable/exit 0 ⇒ 立即暴露假绿。
    let (code, v, stderr) = reach_ls_json(&ls, Some(&frames_far));
    assert_eq!(code, 1, "错帧换算后应不可达：{stderr}");
    let p = &v["points"][0];
    assert_eq!(
        p["target"]["x"],
        serde_json::json!(5500.0),
        "用户系 ⇒ 基座系 p_base = UF ∘ p_user：{p}"
    );
    assert_eq!(p["reachable"], serde_json::json!(false), "{p}");
    assert_eq!(p["verdict"], serde_json::json!("unreachable"), "{p}");
    assert!(
        stderr.contains("已按 --frames 表换算"),
        "应用帧必须留痕：{stderr}"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// UF 与 UT 同时非零时按顺序作用：先用户系（`p_base = UF ∘ p_user`），
/// 再把工具点退到法兰（`p_flange = p_tcp ∘ T⁻¹`）。
///
/// 数值钉死可抓三类错：只应用 UF、只应用 UT、把 UF/UT 顺序反了。
#[test]
fn reach_frames_apply_user_then_tool_to_cartesian_targets() {
    let dir = temp_case("uf_ut");
    let ls = dir.join("p.ls");
    std::fs::write(
        &ls,
        "/PROG FRAMED2
/ATTR
/MN
   1:  L P[1] 200mm/sec FINE    ;
   2:  L P[2] 200mm/sec FINE    ;
   3:  END
/POS
P[1]{
   GP1:
   UF : 1, UT : 1,
   X = 500.000, Y = 0.000, Z = 400.000,
   W = 0.000, P = 0.000, R = 180.000
};
P[2]{
   GP1:
   UF : 0, UT : 1,
   X = 500.000, Y = 100.000, Z = 400.000,
   W = 180.000, P = -90.000, R = 0.000
};
/END
",
    )
    .expect("write ls");
    let frames = dir.join("frames.txt");
    std::fs::write(
        &frames,
        "$MNUFRAME[1]  X: 100.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n$MNUTOOL[1]   X: 10.000   Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write frames");

    // 无帧表 ⇒ 原始值，原样进求解。
    let (_, v, _stderr) = reach_ls_json(&ls, None);
    assert_eq!(v["points"][0]["target"]["x"], serde_json::json!(500.0));
    assert_eq!(v["points"][1]["target"]["z"], serde_json::json!(400.0));

    // 有帧表：P[1] 先 +100 再在 R=180 下退 10mm 工具 → x=610；P[2] 只退工具 →
    // W180/P-90 下法兰 X 指向世界 -Z，工具 X+10 ⇒ 法兰 z 少 10 变成 390。
    let (_, v, stderr) = reach_ls_json(&ls, Some(&frames));
    assert_eq!(
        v["points"][0]["target"]["x"],
        serde_json::json!(610.0),
        "UF+UT 依次作用应得 610：{}",
        v["points"][0]
    );
    assert_eq!(
        v["points"][1]["target"]["z"],
        serde_json::json!(390.0),
        "UT 按法兰系退工具应得 z=390：{}",
        v["points"][1]
    );
    assert!(
        stderr.contains("已按 --frames 表换算") && stderr.contains("2 个位置"),
        "两条非零帧都要计入：{stderr}"
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// 缺表条目不按零帧顶替（保留原位姿但必须点名缺哪张表哪一号）；
/// 坏帧表是输入错（exit 2、stdout 零 JSON），绝不允许假绿成 PASS/可达报告。
#[test]
fn reach_missing_frame_is_reported_and_bad_frames_file_fails_closed() {
    let dir = temp_case("missing_bad");
    let ls = dir.join("p.ls");
    std::fs::write(&ls, framed_ls_uf_only()).expect("write ls");
    let frames_missing = dir.join("frames_missing.txt");
    std::fs::write(
        &frames_missing,
        "$MNUFRAME[2]  X: 0.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write missing frames");

    let (code, v, stderr) = reach_ls_json(&ls, Some(&frames_missing));
    assert_eq!(code, 0, "缺表仅报告不中断：{stderr}");
    assert_eq!(
        v["points"][0]["target"]["x"],
        serde_json::json!(500.0),
        "缺表不许偷偷改位姿：{}",
        v["points"][0]
    );
    assert!(
        stderr.contains("$MNUFRAME[1]") && stderr.contains("不当零帧"),
        "必须点名缺哪张表哪一号且说明不当零帧：{stderr}"
    );

    let frames_bad = dir.join("frames_bad.txt");
    std::fs::write(&frames_bad, "not a frames table\n").expect("write bad frames");
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args([
            "reach",
            &ls.to_string_lossy().replace('\\', "/"),
            "--model",
            &fx("synth6-3d.def"),
            "--limits-file",
            &fx("limits_synth6.json"),
            "--frames",
            &frames_bad.to_string_lossy().replace('\\', "/"),
            "--json",
        ])
        .output()
        .expect("rgx binary must run");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(code, 2, "坏 --frames 是输入错：{stderr}");
    assert!(
        stdout.trim().is_empty(),
        "坏 --frames 不得输出 JSON 报告：{stdout}"
    );
    assert!(stderr.contains("INVALID"), "{stderr}");

    std::fs::remove_dir_all(&dir).ok();
}
