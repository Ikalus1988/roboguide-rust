//! `rgx check --frames` 的可达性目标点帧换算与 PR 笛卡尔点 `UF/UT` 回归。
//!
//! 钉住的缺陷：
//! 1. `run_check_with_resources` 已加载帧表给轨迹/碰撞，但可达性目标点仍走
//!    `ls_targets_with_prs`（内部 `frames=None`）⇒ 非零 UF/UT 的 `.ls` 在
//!    `check --frames` 下轨迹按基座系、可达性却用原始用户系位姿（漏报换算）。
//! 2. `ls_targets_with_prs_and_frames` 的 PR 笛卡尔分支直接 `Pose::new`，
//!    不按 `e.uf/e.ut` 换算、也不出缺表/未提供帧表 note。

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn path_s(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn temp_case(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rgx-check-frames-{}-{}-{}",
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

fn check_json(ls: &Path, extra: &[&str]) -> (i32, serde_json::Value, String) {
    let mut args = vec![
        "check".to_string(),
        path_s(ls),
        "--model".to_string(),
        fx("synth6-3d.def"),
        "--limits-file".to_string(),
        fx("limits_synth6.json"),
        "--json".to_string(),
    ];
    for e in extra {
        args.push((*e).to_string());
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

fn reach_section(v: &serde_json::Value) -> &serde_json::Value {
    v["sections"]
        .as_array()
        .expect("sections array")
        .iter()
        .find(|s| s["key"] == "reach")
        .expect("reach section")
}

fn notes(v: &serde_json::Value) -> Vec<String> {
    v["notes"]
        .as_array()
        .expect("notes array")
        .iter()
        .map(|n| n.as_str().unwrap_or("").to_string())
        .collect()
}

const FRAMED_UF1_LS: &str = "/PROG FRAMEDUF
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
";

#[test]
fn check_frames_reachability_applies_nonzero_uf_and_reports_missing_frame() {
    let dir = temp_case("uf");
    let ls = dir.join("p.ls");
    std::fs::write(&ls, FRAMED_UF1_LS).expect("write ls");
    let frames_far = dir.join("frames_far.txt");
    std::fs::write(
        &frames_far,
        "$MNUFRAME[1]  X: 5000.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write far frames");
    let frames_missing = dir.join("frames_missing.txt");
    std::fs::write(
        &frames_missing,
        "$MNUFRAME[2]  X: 0.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write missing frames");

    // ① 无 --frames：原始 XYZWPR x=500 可达（旧口径保持）。
    let (_, v, stderr) = check_json(&ls, &[]);
    let r = reach_section(&v);
    assert_eq!(r["status"], "PASS", "无帧表原始位姿应可达：{v}\n{stderr}");
    assert_eq!(r["detail"]["ok"], serde_json::json!(1), "{v}");
    assert_eq!(r["detail"]["fail"], serde_json::json!(0), "{v}");

    // ② 大平移帧表：目标由 x=500 变成 x=5500 ⇒ 可达性必须跟着变成 FAIL。
    // 若可达性目标点忽略 --frames（旧缺陷），这里仍是 PASS ⇒ 本断言必红。
    let (code, v, stderr) = check_json(&ls, &["--frames", &path_s(&frames_far)]);
    assert_eq!(code, 1, "reach FAIL 时整体 FAIL：{v}\n{stderr}");
    let r = reach_section(&v);
    assert_eq!(r["status"], "FAIL", "帧换算后应不可达：{v}\n{stderr}");
    assert_eq!(r["detail"]["ok"], serde_json::json!(0), "{v}");
    assert_eq!(
        r["detail"]["fail"],
        serde_json::json!(1),
        "帧换算应漏报为不可达：{v}"
    );
    let ns = notes(&v);
    assert!(
        ns.iter().any(|n| n.contains("已按 --frames 表换算")),
        "应用帧表必须进报告 notes：{ns:?}"
    );

    // ③ 缺帧表条目：位姿仍按原始 XYZWPR（x=500 可达），但必须点名缺哪张表哪一号，
    // 不得静默当零帧/静默通过。
    let (_, v, stderr) = check_json(&ls, &["--frames", &path_s(&frames_missing)]);
    let r = reach_section(&v);
    assert_eq!(r["status"], "PASS", "缺表不篡改位姿：{v}\n{stderr}");
    let ns = notes(&v);
    assert!(
        ns.iter()
            .any(|n| n.contains("$MNUFRAME[1]") && n.contains("不当零帧")),
        "缺帧表必须有明确 note：{ns:?}"
    );

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn check_target_notes_from_unreferenced_framed_position_are_merged() {
    // P[1] 是运动目标（UF0），P[2] 非零 UF 但没被任何运动引用；
    // 只有可达性目标点扫描会看到 P[2] ⇒ 缺帧 note 必须从 LsTargets.notes 合入报告。
    let dir = temp_case("unref_notes");
    let ls = dir.join("p.ls");
    std::fs::write(
        &ls,
        "/PROG UNREF
/ATTR
/MN
   1:  L P[1] 200mm/sec FINE    ;
   2:  END
/POS
P[1]{
   GP1:
   UF : 0, UT : 0,
   X = 500.000, Y = 0.000, Z = 400.000,
   W = 0.000, P = 0.000, R = 180.000
};
P[2]{
   GP1:
   UF : 1, UT : 0,
   X = 500.000, Y = 0.000, Z = 400.000,
   W = 0.000, P = 0.000, R = 180.000
};
/END
",
    )
    .expect("write ls");
    let frames_missing = dir.join("frames_missing.txt");
    std::fs::write(
        &frames_missing,
        "$MNUFRAME[2]  X: 0.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
    )
    .expect("write missing frames");

    let (_, v, stderr) = check_json(&ls, &["--frames", &path_s(&frames_missing)]);
    let r = reach_section(&v);
    assert_eq!(r["status"], "PASS", "{v}\n{stderr}");
    assert_eq!(r["detail"]["points"], serde_json::json!(2), "{v}");
    let ns = notes(&v);
    assert!(
        ns.iter()
            .any(|n| n.contains("$MNUFRAME[1]") && n.contains("不当零帧")),
        "不可达性扫描到的未引用位置缺帧也必须进报告 notes：{ns:?}"
    );

    std::fs::remove_dir_all(&dir).ok();
}

fn pr_ls() -> &'static str {
    "/PROG PRFRAME
/ATTR
/MN
   1:  L PR[10] 200mm/sec FINE    ;
   2:  END
/POS
/END
"
}

#[test]
fn check_pr_cartesian_points_apply_uf_ut_and_note_missing_or_absent_frames() {
    for (tag, uf, ut) in [("uf", 1u32, 0u32), ("ut", 0u32, 1u32)] {
        let dir = temp_case(&format!("pr_{tag}"));
        let ls = dir.join("p.ls");
        std::fs::write(&ls, pr_ls()).expect("write ls");
        let pr = dir.join("pr.json");
        std::fs::write(
            &pr,
            format!(
                r#"{{"10":{{"comment":"PICK","xyzwpr":[500.0,0.0,400.0,0.0,0.0,180.0],"uf":{uf},"ut":{ut}}}}}"#
            ),
        )
        .expect("write pr");
        let frames_far = dir.join("frames_far.txt");
        std::fs::write(
            &frames_far,
            "$MNUFRAME[1]  X: 5000.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n$MNUTOOL[1]   X: 5000.000   Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
        )
        .expect("write far frames");
        let frames_missing = dir.join("frames_missing.txt");
        std::fs::write(
            &frames_missing,
            "$MNUFRAME[2]  X: 0.000  Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n$MNUTOOL[2]   X: 0.000   Y: 0.000  Z: 0.000  W: 0.000  P: 0.000  R: 0.000\n",
        )
        .expect("write missing frames");

        // ① 无 --frames：原始 XYZWPR x=500 可达，但非零 UF/UT 必须明确说未应用。
        let (_, v, stderr) = check_json(&ls, &["--pr-table", &path_s(&pr)]);
        let r = reach_section(&v);
        assert_eq!(r["status"], "PASS", "{tag}: {v}\n{stderr}");
        assert_eq!(r["detail"]["points"], serde_json::json!(1), "{tag}: {v}");
        assert_eq!(r["detail"]["ok"], serde_json::json!(1), "{tag}: {v}");
        let ns = notes(&v);
        assert!(
            ns.iter().any(|n| n.contains("PR 笛卡尔位置")
                && n.contains("未提供 --frames 表")
                && n.contains("未应用")),
            "{tag}: 无帧表时 PR 非零 UF/UT 不得静默按基座系：{ns:?}"
        );

        // ② 大平移帧表：UF1 或 UT1 都把 x=500 推到 x=5500 ⇒ 不可达。
        // 若 PR 分支不调 fs.to_base（旧缺陷），目标仍 x=500 可达 ⇒ 本断言必红。
        let (code, v, stderr) = check_json(
            &ls,
            &["--pr-table", &path_s(&pr), "--frames", &path_s(&frames_far)],
        );
        assert_eq!(code, 1, "{tag}: reach FAIL 时整体 FAIL：{v}\n{stderr}");
        let r = reach_section(&v);
        assert_eq!(
            r["status"], "FAIL",
            "{tag}: 帧换算后应不可达：{v}\n{stderr}"
        );
        assert_eq!(r["detail"]["fail"], serde_json::json!(1), "{tag}: {v}");
        let ns = notes(&v);
        assert!(
            ns.iter().any(|n| n.contains("已按 --frames 表换算")),
            "{tag}: 应用帧表必须留痕：{ns:?}"
        );

        // ③ 缺帧表条目：PR 笛卡尔点保持原始位姿但必须点名缺哪张表哪一号。
        let (_, v, stderr) = check_json(
            &ls,
            &[
                "--pr-table",
                &path_s(&pr),
                "--frames",
                &path_s(&frames_missing),
            ],
        );
        let r = reach_section(&v);
        assert_eq!(r["status"], "PASS", "{tag}: 缺表不篡改位姿：{v}\n{stderr}");
        let ns = notes(&v);
        let expect = if uf != 0 {
            "$MNUFRAME[1]"
        } else {
            "$MNUTOOL[1]"
        };
        assert!(
            ns.iter()
                .any(|n| n.contains(expect) && n.contains("不当零帧")),
            "{tag}: 缺帧表（{expect}）必须有明确 note：{ns:?}"
        );

        std::fs::remove_dir_all(&dir).ok();
    }
}
