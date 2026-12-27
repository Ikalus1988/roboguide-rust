//! `rgx kin fk --equiv` / `rgx kin ik --equiv` 对非有限输入（NaN/±Inf/溢出）fail-closed。
//!
//! 背景（只读扫描 C2）：`parse_joint_list` 只做 `str::parse::<f64>()`，接受
//! `NaN`/`inf`/`1e999`（溢出成 ±Inf）；旧实现：
//! - `kin fk --equiv --j NaN,... --json`：rc=0，`j_deg`/`tcp` 出现 `null`，仍带
//!   `"calibrated":true`；
//! - `kin ik --equiv --seed inf,...`：把坏输入送进求解器，报
//!   `residual NaNmm / NaNdeg (no singular face — ill-conditioned model)`（误诊）。
//!
//! 判据：
//! - 非有限 `--j` / `--seed` / `--pose` 在解析处 exit 2、stdout 为空、stderr 可读含
//!   `non-finite` 并点名参数，不得出现 NaN/null/`calibrated:true`/误导性求解诊断；
//! - def 链对非有限关节仍走既有 `FK FAILED ... joint J1 is not finite` rc=1；
//! - 正控：合法关节角（含 `-0.0`/小数/科学计数/空格/负角）仍 rc=0 且 JSON 数值有限；
//!   `--j` 长度非 6 仍按既有错误路径 rc=1 拒绝。

use std::path::PathBuf;
use std::process::{Command, Output};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn fx(name: &str) -> String {
    fixture(name).to_string_lossy().replace('\\', "/")
}

fn run_rgx(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

fn assert_no_panic(stderr: &str) {
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("RUST_BACKTRACE"),
        "不得 panic：\n{stderr}"
    );
}

fn assert_no_result_output(stdout: &str) {
    assert!(
        stdout.trim().is_empty(),
        "stdout 应为空（不得输出报告/JSON）：{stdout}"
    );
    for needle in [
        "calibrated",
        "\"tcp\"",
        "j_deg",
        "geometry",
        "null",
        "NaN",
        "nan",
    ] {
        assert!(
            !stdout.contains(needle),
            "stdout 不得含 {needle:?}：{stdout}"
        );
    }
}

const NONFINITE_TOKENS: [&str; 8] = [
    "NaN", "nan", "inf", "+inf", "-inf", "1e999", "-1e999", "1e400",
];

fn six_with(axis: usize, bad: &str) -> String {
    let mut parts = ["0", "0", "0", "0", "0", "0"];
    parts[axis] = bad;
    parts.join(",")
}

#[test]
fn fk_equiv_rejects_nonfinite_joints_in_text_and_json() {
    let model = fx("equiv_synth_model.json");
    for (i, token) in NONFINITE_TOKENS.iter().enumerate() {
        let joints = six_with(i % 6, token);
        for json in [false, true] {
            let mut args = vec!["kin", "fk", "--equiv", &model, "--j", &joints];
            if json {
                args.push("--json");
            }
            let out = run_rgx(&args);
            let code = out.status.code().unwrap_or(-1);
            let stdout = text(&out.stdout);
            let stderr = text(&out.stderr);
            assert_eq!(
                code, 2,
                "非有限 '{token}' (json={json}) 应为输入错 exit 2：{stderr}"
            );
            assert_no_result_output(&stdout);
            assert!(
                stderr.contains("non-finite") && stderr.contains("--j"),
                "stderr 应点名 non-finite 与 --j（'{token}'）：{stderr}"
            );
            assert!(
                stderr.contains(token),
                "stderr 应回显坏 token '{token}'：{stderr}"
            );
            assert_no_panic(&stderr);
        }
    }
}

#[test]
fn fk_equiv_rejects_nonfinite_in_every_joint_axis() {
    for axis in 0..6 {
        let joints = six_with(axis, "NaN");
        let out = run_rgx(&[
            "kin",
            "fk",
            "--equiv",
            &fx("equiv_synth_model.json"),
            "--j",
            &joints,
            "--json",
        ]);
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(code, 2, "J{} 的 NaN 应为输入错 exit 2：{stderr}", axis + 1);
        assert_no_result_output(&stdout);
        assert!(
            stderr.contains("non-finite") && stderr.contains("--j"),
            "J{}：{stderr}",
            axis + 1
        );
        assert_no_panic(&stderr);
    }
}

#[test]
fn ik_equiv_rejects_nonfinite_seed_before_solving() {
    let model = fx("equiv_synth_model.json");
    for (i, token) in NONFINITE_TOKENS.iter().enumerate() {
        let seed = six_with(i % 6, token);
        for json in [false, true] {
            let mut args = vec![
                "kin",
                "ik",
                "--equiv",
                &model,
                "--pose",
                "100,0,50,0,-90,0",
                "--seed",
                &seed,
            ];
            if json {
                args.push("--json");
            }
            let out = run_rgx(&args);
            let code = out.status.code().unwrap_or(-1);
            let stdout = text(&out.stdout);
            let stderr = text(&out.stderr);
            assert_eq!(
                code, 2,
                "非有限 seed '{token}' (json={json}) 应为输入错 exit 2：{stderr}"
            );
            assert_no_result_output(&stdout);
            assert!(
                stderr.contains("non-finite")
                    && stderr.contains("--seed")
                    && stderr.contains(token),
                "stderr 应点名 --seed/non-finite/坏 token（'{token}'）：{stderr}"
            );
            for misleading in [
                "ill-conditioned",
                "no singular face",
                "residual",
                "not converged",
                "IK FAILED",
            ] {
                assert!(
                    !stderr.contains(misleading),
                    "不得落入求解器/误导诊断 {misleading:?}（'{token}'）：{stderr}"
                );
            }
            assert_no_panic(&stderr);
        }
    }
}

#[test]
fn ik_equiv_rejects_nonfinite_pose() {
    for token in ["NaN", "inf", "1e999"] {
        let pose = format!("100,0,{token},0,-90,0");
        let out = run_rgx(&[
            "kin",
            "ik",
            "--equiv",
            &fx("equiv_synth_model.json"),
            "--pose",
            &pose,
            "--json",
        ]);
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(code, 2, "非有限 pose '{token}' 应为输入错 exit 2：{stderr}");
        assert_no_result_output(&stdout);
        assert!(
            stderr.contains("non-finite") && stderr.contains("--pose"),
            "stderr 应点名 --pose/non-finite：{stderr}"
        );
        assert_no_panic(&stderr);
    }
}

#[test]
fn def_path_keeps_nonfinite_rejection_and_wrong_length_behavior() {
    // def 链对非有限关节仍走既有 FkError 口径（rc=1）。
    let out = run_rgx(&["kin", "fk", &fx("synth6-3d.def"), "--j", "NaN,0,0,0,0,0"]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 1, "def 非有限仍 rc=1：{stderr}");
    assert!(stdout.trim().is_empty(), "{stdout}");
    assert!(
        stderr.contains("joint J1 is not finite"),
        "def 口径应保持 joint J1 is not finite：{stderr}"
    );
    assert_no_panic(&stderr);

    // --j 长度非 6：def 与 --equiv 仍按既有模型错误路径 rc=1。
    for entry in ["def", "equiv"] {
        let out = if entry == "def" {
            run_rgx(&["kin", "fk", &fx("synth6-3d.def"), "--j", "0,0,0,0,0"])
        } else {
            run_rgx(&[
                "kin",
                "fk",
                "--equiv",
                &fx("equiv_synth_model.json"),
                "--j",
                "0,0,0,0,0",
            ])
        };
        let code = out.status.code().unwrap_or(-1);
        let stdout = text(&out.stdout);
        let stderr = text(&out.stderr);
        assert_eq!(code, 1, "{entry} 长度非 6 仍 rc=1：{stderr}");
        assert!(stdout.trim().is_empty(), "{entry}: {stdout}");
        assert!(
            stderr.contains("model needs 6 joint angles, got 5"),
            "{entry} 长度错误消息应保持：{stderr}"
        );
        assert_no_panic(&stderr);
    }
}

#[test]
fn valid_joints_and_seed_still_succeed_with_finite_json_numbers() {
    // 合法边界：空格、-0.0、小数、科学计数、负角都不被误伤。
    let boundary = " -0.0 , 0 , 10.5 , 0 , -20.25 , 5e2 ";
    let out = run_rgx(&[
        "kin",
        "fk",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--j",
        boundary,
        "--json",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "合法边界应 exit 0：{stderr}\n{stdout}");
    let v: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("--json 必须单一 JSON：{e}\nstdout={stdout}"));
    assert_eq!(v["calibrated"], serde_json::json!(true));
    let joints = v["j_deg"].as_array().expect("j_deg 数组");
    assert_eq!(joints.len(), 6);
    for j in joints {
        assert!(
            j.as_f64().is_some_and(f64::is_finite),
            "j_deg 必须是有限 JSON number：{j}"
        );
    }
    for key in ["x", "y", "z", "w", "p", "r"] {
        let val = v["tcp"][key].as_f64();
        assert!(
            val.is_some_and(f64::is_finite),
            "tcp.{key} 必须是有限 JSON number：{}",
            v["tcp"][key]
        );
    }
    for g in v["geometry"].as_array().expect("geometry 数组") {
        assert!(
            g["value"].as_f64().is_some_and(f64::is_finite),
            "geometry.value 必须是有限 JSON number：{g}"
        );
    }

    // 零位正控数值不变。
    let out = run_rgx(&[
        "kin",
        "fk",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--j",
        "0,0,0,0,0,0",
        "--json",
    ]);
    assert_eq!(out.status.code().unwrap_or(-1), 0, "{}", text(&out.stderr));
    let v: serde_json::Value = serde_json::from_str(&text(&out.stdout)).expect("zero json");
    assert_eq!(v["tcp"]["x"], serde_json::json!(100.0));
    assert_eq!(v["tcp"]["z"], serde_json::json!(50.0));
    assert_eq!(v["calibrated"], serde_json::json!(true));

    // 合法 seed 仍能求解并输出 IK OK。
    let out = run_rgx(&[
        "kin",
        "ik",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--pose",
        "100,0,50,0,-90,0",
        "--seed",
        "0,0,0,0,0,0",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "合法 seed 应求解成功：{stderr}\n{stdout}");
    assert!(stdout.contains("IK OK"), "{stdout}");
    assert!(!stdout.contains("NaN"), "{stdout}");

    // 不带 seed 的 --equiv IK 正控 JSON 仍是有限数值。
    let out = run_rgx(&[
        "kin",
        "ik",
        "--equiv",
        &fx("equiv_synth_model.json"),
        "--pose",
        "100,0,50,0,-90,0",
        "--json",
    ]);
    let code = out.status.code().unwrap_or(-1);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(code, 0, "--equiv IK 正控应 exit 0：{stderr}\n{stdout}");
    let v: serde_json::Value =
        serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("IK JSON 应可解析：{e}\n{stdout}"));
    let solutions = v["solutions"].as_array().expect("solutions 数组");
    assert!(!solutions.is_empty(), "{v}");
    for sol in solutions {
        for j in sol["joints"].as_array().expect("joints 数组") {
            assert!(
                j.as_f64().is_some_and(f64::is_finite),
                "IK 解关节必须是有限数：{j}"
            );
        }
    }
}
