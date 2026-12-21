//! `facts_from_check_json` 严格校验（issue #203）的 CLI fail-closed 回归测试。
//!
//! 坏类型/坏数组的 check JSON 必须让 `rgx diff-rg --check` 退出码 2、stderr 可读、
//! stdout 不输出对拍/verdict JSON、不 panic；合法 check JSON 的正控保持既有契约。
//! 纯离线临时文件，不连控制器/不启 GUI。

use std::path::Path;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 造一份配套 `.ls`（与 RG 报告 program 对得上）。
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
         /APPL\r\n\
         \x20 SPOT : TRUE ; \r\n\
         \x20 SPOT Welding Equipment Number : 1 ; \r\n\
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
         \r\n\
         /END\r\n"
    );
    std::fs::write(&path, body.as_bytes()).expect("write ls");
    path.to_string_lossy().into_owned()
}

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rgx-diff-rg-strict-{tag}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

#[test]
fn 坏形_check_json_必须_fail_closed_退出二且不输出对拍_json() {
    let dir = tmpdir("bad");
    let ls = write_ls(&dir, "RGXSTRICT01");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXSTRICT01"}"#).expect("write rep");

    let cases: [(&str, &str, &str); 3] = [
        (
            "sections-status",
            r#"{"program":"RGXSTRICT01","verdict":"INCOMPLETE",
                "sections":[{"key":"reach","status":123}]}"#,
            "sections[0].status",
        ),
        (
            "skipped",
            r#"{"program":"RGXSTRICT01","verdict":"INCOMPLETE",
                "skipped_sections":[1]}"#,
            "skipped_sections[0]",
        ),
        (
            "context-model",
            r#"{"verdict":"PASS","context":{"model":123}}"#,
            "context.model",
        ),
    ];

    for (tag, raw, needle) in cases {
        let chk = dir.join(format!("check-{tag}.json"));
        std::fs::write(&chk, raw).expect("write check");
        let (code, stdout, stderr) = run(&[
            "diff-rg",
            &rep.to_string_lossy(),
            "--ls",
            &ls,
            "--check",
            &chk.to_string_lossy(),
            "--json",
        ]);
        assert_eq!(code, 2, "{tag}: 坏 check JSON 必须退 2：{stdout}{stderr}");
        assert!(
            stderr.contains(needle),
            "{tag}: stderr 应含字段路径 {needle:?}：{stderr}"
        );
        assert!(!stderr.contains("panicked"), "{tag}: 不许 panic：{stderr}");
        assert!(
            !stdout.contains("verdict") && !stdout.contains("对拍程序"),
            "{tag}: stdout 不许输出 verdict/对拍 JSON：{stdout}"
        );
        assert!(
            stdout.trim().is_empty(),
            "{tag}: fail-closed 时 stdout 应为空：{stdout}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 合法_check_json_正控_输出段明细缺口与退出码() {
    let dir = tmpdir("ok");
    let ls = write_ls(&dir, "RGXSTRICT02");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXSTRICT02"}"#).expect("write rep");

    let chk = dir.join("check.json");
    std::fs::write(
        &chk,
        r#"{"program":"RGXSTRICT02","verdict":"PASS","skipped_sections":[],
            "sections":[{"key":"reach","name":"可达性","status":"PASS","reason":null}],
            "context":{"model":"R558","pr_table":{"fnv64":"aaaaaaaaaaaaaaaa"},"frames":null}}"#,
    )
    .expect("write check");

    let (code, stdout, stderr) = run(&[
        "diff-rg",
        &rep.to_string_lossy(),
        "--ls",
        &ls,
        "--check",
        &chk.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 3, "有体检缺口 ⇒ 未闭合退 3：{stdout}{stderr}");
    assert!(stderr.is_empty(), "合法输入不该有 stderr：{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    let secs = v["rgx_side"]["check_sections"]
        .as_array()
        .expect("check_sections 数组");
    assert_eq!(secs.len(), 1);
    assert_eq!(secs[0]["key"], serde_json::json!("reach"));
    assert_eq!(secs[0]["name"], serde_json::json!("可达性"));
    assert_eq!(secs[0]["status"], serde_json::json!("PASS"));
    assert_eq!(secs[0]["reason"], serde_json::Value::Null);
    let gaps = v["gaps"].as_array().expect("gaps");
    let text = gaps
        .iter()
        .filter_map(|g| g.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(text.contains("PASS"), "缺口要点名体检结论：{text}");
    assert!(
        text.contains("三段都跑过"),
        "全 PASS 时缺口按既有契约说三段都跑过：{text}"
    );
    assert_eq!(v["verdict"], serde_json::json!("待对拍"));

    let _ = std::fs::remove_dir_all(&dir);
}
