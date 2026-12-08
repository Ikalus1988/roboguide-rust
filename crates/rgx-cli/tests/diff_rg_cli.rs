//! `rgx diff-rg` 的离线回归测试。
//!
//! 参照数据用仓里**真机采集**的 RG 现场报告样本
//! （`tests/fixtures/rg_reference/`），不连 RG、不需要 Windows。

use std::path::Path;
use std::process::Command;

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

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 造一份与 RG 报告配套的 `.ls`（内容与 `RGXOK01.rg.json` 对得上）。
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
    let d = std::env::temp_dir().join(format!("rgx-diff-rg-{tag}"));
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

#[test]
fn 两侧都有的字段一致时判一致但退出码为三() {
    let dir = tmpdir("same");
    let ls = write_ls(&dir, "RGXOK01");
    // 用真机样本报告，但字节数改成实际值（样本里的 bytes 是当时那份文件的）。
    let rep = dir.join("rep.json");
    let raw = std::fs::read_to_string(fixture("rg_reference/RGXOK01.rg.json")).expect("fixture");
    let actual = std::fs::metadata(&ls).expect("stat").len();
    // 造出来的 `.ls` 只有 1 条 `/MN` 语句，而样本记录的是当时那份的 2 条 ⇒ 一起改成实际值
    // （`Lines` 口径 2026-12-08 实测 = `/MN` 语句数，含 `END ;`）。
    let patched = raw
        .replace("\"bytes\": 1327", &format!("\"bytes\": {actual}"))
        .replace("\"registered_lines\": 2", "\"registered_lines\": 1");
    std::fs::write(&rep, patched).expect("write rep");

    let (code, stdout, stderr) = run(&["diff-rg", &rep.to_string_lossy(), "--ls", &ls, "--json"]);
    assert_eq!(
        code, 3,
        "两侧都有口径的字段一致，但没给 --check ⇒ C1 未闭合，退出码 3：{stdout}{stderr}"
    );
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(v["verdict"], serde_json::json!("一致"));
    assert_eq!(
        v["fully_compared"],
        serde_json::json!(false),
        "没给 --check ⇒ 覆盖面不完整"
    );
    assert_eq!(v["differ"], serde_json::json!(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rg_侧字段缺失时判待对拍而不是一致() {
    let dir = tmpdir("pending");
    let ls = write_ls(&dir, "RGXPEND01");
    // 报告里只有程序名，别的字段都没有。
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXPEND01"}"#).expect("write rep");

    let (code, stdout, stderr) = run(&["diff-rg", &rep.to_string_lossy(), "--ls", &ls, "--json"]);
    assert_eq!(
        code, 3,
        "只是待对拍不该算不一致（退出码 3 = 未闭合）：{stdout}{stderr}"
    );
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(v["verdict"], serde_json::json!("待对拍"));
    assert!(v["pending"].as_u64().unwrap_or(0) > 0, "应有待对拍字段");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 装载器判定相反时判不一致并返回一() {
    let dir = tmpdir("differ");
    let ls = write_ls(&dir, "RGXDIFF01");
    let rep = dir.join("rep.json");
    // RG 侧说装载器拒收，rgx 侧说能接受 ⇒ 不一致。
    std::fs::write(
        &rep,
        r#"{"program":"RGXDIFF01","bytes":1,"crlf_only":true,
            "compile":{"copy_message":"Error occurred during load","registered":false}}"#,
    )
    .expect("write rep");

    let (code, stdout, stderr) = run(&["diff-rg", &rep.to_string_lossy(), "--ls", &ls, "--json"]);
    assert_eq!(code, 1, "不一致 ⇒ 退出码 1：{stdout}{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(v["verdict"], serde_json::json!("不一致"));
    assert!(v["differ"].as_u64().unwrap_or(0) > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 用法错返回二() {
    let (code, _out, _err) = run(&["diff-rg"]);
    assert_eq!(code, 2, "缺报告路径 ⇒ 退出码 2");
    let (code, _out, _err) = run(&["diff-rg", "/nonexistent/report.json"]);
    assert_eq!(code, 2, "读不到报告 ⇒ 退出码 2");
}

#[test]
fn 给了体检结论就进缺口而不是当成一致() {
    let dir = tmpdir("check");
    let ls = write_ls(&dir, "RGXCHK01");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXCHK01"}"#).expect("write rep");

    let chk = dir.join("check.json");
    std::fs::write(
        &chk,
        r#"{"verdict":"INCOMPLETE","skipped_sections":["本体碰撞","刀尖碰撞"]}"#,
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
    assert_eq!(
        code, 3,
        "只是缺口不该算不一致（退出码 3 = 未闭合）：{stdout}{stderr}"
    );
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(
        v["fully_compared"],
        serde_json::json!(false),
        "有缺口 ⇒ 覆盖面不完整"
    );
    let gaps = v["gaps"].as_array().expect("gaps 数组");
    let text = gaps
        .iter()
        .filter_map(|g| g.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(text.contains("INCOMPLETE"), "缺口要点名体检结论：{text}");
    assert!(text.contains("本体碰撞"), "缺口要点名跳过的段：{text}");

    // 不是 `rgx check --json` 的输出 ⇒ 退出码 2，不许瞎猜
    std::fs::write(&chk, r#"{"foo":1}"#).expect("write bad check");
    let (code, _o, _e) = run(&[
        "diff-rg",
        &rep.to_string_lossy(),
        "--ls",
        &ls,
        "--check",
        &chk.to_string_lossy(),
    ]);
    assert_eq!(code, 2, "体检 JSON 缺 verdict ⇒ 用法/输入错");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 体检逐段明细与程序名不符时拒绝混比() {
    let dir = tmpdir("sections");
    let ls = write_ls(&dir, "RGXSEC01");
    let rep = dir.join("rep.json");
    std::fs::write(&rep, r#"{"program":"RGXSEC01"}"#).expect("write rep");

    let chk = dir.join("check.json");
    // 1) 体检 JSON 属于**另一个程序** ⇒ 退 2，不许拼成缺口蒙过去
    std::fs::write(
        &chk,
        r#"{"program":"OTHERPROG","verdict":"INCOMPLETE","skipped_sections":[],
            "sections":[{"key":"reach","name":"可达性","status":"PASS","reason":null}]}"#,
    )
    .expect("write check");
    let (code, _o, err) = run(&[
        "diff-rg",
        &rep.to_string_lossy(),
        "--ls",
        &ls,
        "--check",
        &chk.to_string_lossy(),
    ]);
    assert_eq!(code, 2, "程序名对不上 ⇒ 输入错：{err}");

    // 2) 同一程序：逐段明细要进 JSON，且缺口点名到段 + 原因
    std::fs::write(
        &chk,
        r#"{"program":"RGXSEC01","verdict":"INCOMPLETE",
            "skipped_sections":["本体碰撞","刀尖碰撞"],
            "sections":[
              {"key":"reach","name":"可达性","status":"PASS","reason":null},
              {"key":"self_collision","name":"本体碰撞","status":"SKIPPED","reason":"缺 --robot-mesh（连杆网格 ↔ 关节绑定）"},
              {"key":"tool_collision","name":"刀尖碰撞","status":"SKIPPED","reason":"缺 --obstacle（工位障碍物网格）"}]}"#,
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
    assert_eq!(code, 3, "有缺口 ⇒ 未闭合，退出码 3：{stdout}{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    let secs = v["rgx_side"]["check_sections"]
        .as_array()
        .expect("check_sections 数组");
    assert_eq!(secs.len(), 3, "三段都要保留：{secs:?}");
    assert_eq!(secs[1]["key"], serde_json::json!("self_collision"));
    assert_eq!(secs[1]["status"], serde_json::json!("SKIPPED"));
    let gaps = v["gaps"].as_array().expect("gaps");
    let text = gaps
        .iter()
        .filter_map(|g| g.as_str())
        .collect::<Vec<_>>()
        .join(" | ");
    assert!(text.contains("本体碰撞"), "缺口要点名到段：{text}");
    assert!(
        text.contains("robot-mesh"),
        "缺口要带段级原因（不许只说「跳过了 2 段」）：{text}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// 把一份可装载的 `.ls` 改坏成「含圆弧」的形态（`/MN` 里多一条 `C P[1]`）。
fn write_ls_with_arc(dir: &Path, name: &str) -> String {
    let path = write_ls(dir, name);
    let raw = std::fs::read_to_string(&path).expect("read ls");
    let broken = raw.replace(
        "  1:  J P[1] 100% FINE    ;\r\n",
        "  1:  J P[1] 100% FINE    ;\r\n  2:  C P[1]\r\n",
    );
    assert!(broken.contains("C P[1]"), "造夹具失败：没插进圆弧行");
    std::fs::write(&path, broken.as_bytes()).expect("write ls");
    path
}

fn field_verdict<'a>(v: &'a serde_json::Value, field: &str) -> &'a str {
    v["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .find(|f| f["field"] == serde_json::json!(field))
        .and_then(|f| f["verdict"].as_str())
        .expect("字段不存在")
}

#[test]
fn 两边都拒收时理由必须同因() {
    // ① 我判 arc_c，RG 日志里确实是 ASBN-092/009 ⇒ 同因
    let dir = tmpdir("same-cause");
    let ls = write_ls_with_arc(&dir, "RGXARC01");
    let rep = dir.join("rep.json");
    std::fs::write(
        &rep,
        r#"{"program":"RGXARC01","bytes":1,
            "compile":{"copy_message":"Error occurred during load","registered":false,"registered_lines":0},
            "asbn":["ASBN-009 on line 28, column 5","ASBN-092 Undefined instruction"]}"#,
    )
    .expect("write rep");
    let (code, stdout, stderr) = run(&["diff-rg", &rep.to_string_lossy(), "--ls", &ls, "--json"]);
    assert_eq!(code, 1, "bytes 对不上 ⇒ 有不一致：{stdout}{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(
        field_verdict(&v, "rg_loadable"),
        "same",
        "两边都判不接受 ⇒ 该字段一致"
    );
    assert_eq!(
        field_verdict(&v, "rg_reject_reason"),
        "coarse",
        "arc_c 只对上多因共享的 ASBN-092/009 ⇒ 只能算粗粒度吻合，不许算同因"
    );

    // ② 我判 arc_c，RG 却因关节块带 CONFIG（ASBN-082）拒收 ⇒ 布尔一样但**不同因**，不许算一致
    std::fs::write(
        &rep,
        r#"{"program":"RGXARC01","bytes":1,
            "compile":{"copy_message":"Error occurred during load","registered":false,"registered_lines":0},
            "asbn":["ASBN-082 Syntax error in position data"]}"#,
    )
    .expect("write rep");
    let (code, stdout, stderr) = run(&["diff-rg", &rep.to_string_lossy(), "--ls", &ls, "--json"]);
    assert_eq!(code, 1, "理由对不上就得不一致：{stdout}{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(
        field_verdict(&v, "rg_reject_reason"),
        "differ",
        "两者都拒收但背因不同 ⇒ 必须判不一致（双假一致）"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn 上下文指纹不同必须判不一致() {
    let dir = tmpdir("ctx");
    let ls = write_ls(&dir, "RGXCTX01");
    let rep = dir.join("rep.json");
    std::fs::write(
        &rep,
        r#"{"program":"RGXCTX01",
            "context":{"model":"R558","pr_table":{"fnv64":"aaaaaaaaaaaaaaaa"},"frames":null}}"#,
    )
    .expect("write rep");
    let chk = dir.join("check.json");
    std::fs::write(
        &chk,
        r#"{"program":"RGXCTX01","verdict":"PASS","skipped_sections":[],"sections":[],
            "context":{"model":"R558","pr_table":{"fnv64":"bbbbbbbbbbbbbbbb"},"frames":null}}"#,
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
    assert_eq!(code, 1, "上下文不同 ⇒ 不一致：{stdout}{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(field_verdict(&v, "pr_table_fnv64"), "differ");
    // 机型两边都是 R558 ⇒ 一致
    assert_eq!(field_verdict(&v, "context_model"), "same");

    let _ = std::fs::remove_dir_all(&dir);
}
