//! `rgx compat ls <program.ls>` 的 CLI 级判据：**人手里现成的 `.ls`** 直接问「RG 收不收」。
//!
//! 判据本身只活在 `rgx_fmt::emit::rg_compat_bytes_named`（唯一实现）；这里只验
//! 「读文件 → 传文件名 → 退出码/JSON/人读输出」这一层：
//! - 可装载 ⇒ exit 0；
//! - 装不进（圆弧 / 文件名与 `/PROG` 不一致 / 行尾异常）⇒ exit 1 + 对应错因码；
//! - 用法或读文件错 ⇒ exit 2（**不产生半份结论**）。
//!
//! 样本是合成字节（`docs/rg-accept-rules.md` §2/§3 的实测形态），不依赖 rgx 自己的 emit。

use std::path::PathBuf;
use std::process::Command;

fn rgx(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx binary must run");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 一份**实测形态**的可装载 `.ls`（全 CRLF、`/ATTR` 齐、关节块每个 J 独占一行、不带 CONFIG）。
fn valid_ls(prog: &str) -> String {
    format!(
        "/PROG  {prog}
/ATTR
OWNER\t\t= MNEDITOR;
COMMENT\t\t= \"synthetic\";
PROG_SIZE\t= 0;
CREATE\t\t= DATE 26-12-08  TIME 00:00:00;
MODIFIED\t= DATE 26-12-08  TIME 00:00:00;
FILE_NAME\t= ;
VERSION\t\t= 0;
LINE_COUNT\t= 1;
MEMORY_SIZE\t= 0;
PROTECT\t\t= READ_WRITE;
TCD:  STACK_SIZE\t= 0,
      TASK_PRIORITY\t= 50,
      TIME_SLICE\t= 0,
      BUSY_LAMP_OFF\t= 0,
      ABORT_REQUEST\t= 0,
      PAUSE_REQUEST\t= 0;
DEFAULT_GROUP\t= 1,*,*,*,*;
CONTROL_CODE\t= 00000000 00000000;
/MN
   1:  J P[1] 100% FINE    ;
/POS
P[1]{{
   GP1:
\tUF : 0, UT : 1,
\tJ1 =     -3.151 deg,
\tJ2 =     -3.369 deg,
\tJ3 =      0.000 deg,
\tJ4 =      0.000 deg,
\tJ5 =      0.000 deg,
\tJ6 =     -1.753 deg
}};
/END
"
    )
    .replace('\n', "\r\n")
}

/// 落一份样本到**独立**临时子目录（测试并行跑，不许互相踩）。
fn write_ls(case: &str, file: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("rgx-compat-cli").join(case);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join(file);
    std::fs::write(&path, body.as_bytes()).expect("write ls");
    path
}

fn compat_json(args: &[&str]) -> (i32, serde_json::Value) {
    let (code, stdout, stderr) = rgx(args);
    match serde_json::from_str(&stdout) {
        Ok(v) => (code, v),
        Err(e) => panic!("--json 必须输出单个 JSON 文档：{e}\nstdout={stdout}\nstderr={stderr}"),
    }
}

#[test]
fn 可装载样本退出_0_且_json_干净() {
    let path = write_ls("ok", "RGXOK01.LS", &valid_ls("RGXOK01"));
    let bytes_len = valid_ls("RGXOK01").len();
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 0, "可装载必须 exit 0：{v}");
    assert_eq!(v["loadable"], serde_json::json!(true), "{v}");
    assert_eq!(v["codes"], serde_json::json!([]), "{v}");
    assert_eq!(v["reasons"], serde_json::json!([]), "{v}");
    assert_eq!(v["crlf_only"], serde_json::json!(true), "{v}");
    assert_eq!(v["bytes"], serde_json::json!(bytes_len), "{v}");
    // 没给 --name ⇒ 用文件名 stem 当期望程序名
    assert_eq!(v["program"], serde_json::json!("RGXOK01"), "{v}");

    // 人读形态：一行结论 + 不许夸大（只判装载器接受，不判能跑）
    let (code, stdout, _) = rgx(&["compat", "ls", &path.to_string_lossy()]);
    assert_eq!(code, 0);
    assert!(stdout.contains("RG 装载器接受"), "{stdout}");
    assert!(
        stdout.contains("不等于「程序能跑」"),
        "必须自带边界说明：{stdout}"
    );
}

#[test]
fn 含圆弧样本退出_1_且码为_arc_c() {
    let body = valid_ls("RGXARC01").replace(
        "   1:  J P[1] 100% FINE    ;",
        "   1:  J P[1] 100% FINE    ;\r\n   2:  C P[1] 100mm/sec FINE    ;",
    );
    let path = write_ls("arc", "RGXARC01.LS", &body);
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "含圆弧必须 exit 1：{v}");
    assert_eq!(v["loadable"], serde_json::json!(false), "{v}");
    assert_eq!(v["codes"], serde_json::json!(["arc_c"]), "{v}");
    let reason = v["reasons"][0].as_str().unwrap_or("");
    assert!(reason.contains("圆弧"), "原因要说清是圆弧：{reason}");

    let (code, stdout, _) = rgx(&["compat", "ls", &path.to_string_lossy()]);
    assert_eq!(code, 1);
    assert!(stdout.contains("装不进 ROBOGUIDE"), "{stdout}");
}

#[test]
fn 文件名与_prog_不一致退出_1_而_name_可覆盖() {
    // 同一份字节，文件名叫 RGXM11 而 /PROG 是 RGXOK01 ⇒ 实测就是这么被拒的。
    let path = write_ls("mismatch", "RGXM11.LS", &valid_ls("RGXOK01"));
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "文件名与 /PROG 不一致必须 exit 1：{v}");
    assert_eq!(v["codes"], serde_json::json!(["prog_file_mismatch"]), "{v}");
    let reason = v["reasons"][0].as_str().unwrap_or("");
    assert!(
        reason.contains("RGXOK01") && reason.contains("RGXM11"),
        "原因要点名两边：{reason}"
    );

    // `--name` 给了就是期望程序名：文件名叫错、但程序名对得上 ⇒ 这一条不再拦。
    let (code, v) = compat_json(&[
        "compat",
        "ls",
        &path.to_string_lossy(),
        "--name",
        "RGXOK01",
        "--json",
    ]);
    assert_eq!(code, 0, "--name 覆盖文件名后应判可装载：{v}");
    assert_eq!(v["program"], serde_json::json!("RGXOK01"), "{v}");
    assert_eq!(v["codes"], serde_json::json!([]), "{v}");
}

#[test]
fn 行尾异常也走同一条判据() {
    // 纯 CRLF 的正样本已在上面验过；这条验「裸 LF / 孤立 CR / 双 CR」到 CLI 这一层都判不出可装载。
    for (case, body, code_name) in [
        ("lf", valid_ls("RGXLF001").replace("\r\n", "\n"), "bare_lf"),
        (
            "lonecr",
            valid_ls("RGXCR001").replace("\r\n", "\r"),
            "lone_cr",
        ),
        (
            "doublecr",
            valid_ls("RGXCR002").replace("\r\n", "\r\r\n"),
            "double_cr",
        ),
    ] {
        let prog = match code_name {
            "bare_lf" => "RGXLF001",
            "lone_cr" => "RGXCR001",
            _ => "RGXCR002",
        };
        let path = write_ls(case, &format!("{prog}.LS"), &body);
        let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
        assert_eq!(code, 1, "{code_name} 必须 exit 1：{v}");
        assert_eq!(v["codes"], serde_json::json!([code_name]), "{v}");
        assert_eq!(
            v["crlf_only"],
            serde_json::json!(false),
            "{code_name} 的 crlf_only 必须是 false：{v}"
        );
    }
}

#[test]
fn 用法或读文件错退出_2() {
    // 缺位置参数 ⇒ 落到 usage
    let (code, _, err) = rgx(&["compat", "ls"]);
    assert_eq!(code, 2, "缺路径必须 exit 2：{err}");
    assert!(err.contains("usage:"), "{err}");

    // 未知参数
    let path = write_ls("usage", "RGXOK02.LS", &valid_ls("RGXOK02"));
    let (code, _, err) = rgx(&["compat", "ls", &path.to_string_lossy(), "--nope"]);
    assert_eq!(code, 2, "未知参数必须 exit 2：{err}");
    assert!(err.contains("unknown flag"), "{err}");

    // 文件读不到：不是「装不进」，是输入错 ⇒ 2，且不许出结论
    let missing = std::env::temp_dir().join("rgx-compat-cli/nope/NOPE.LS");
    let (code, stdout, err) = rgx(&["compat", "ls", &missing.to_string_lossy()]);
    assert_eq!(code, 2, "读文件失败必须 exit 2：{err}");
    assert!(err.contains("cannot read"), "错误要说清是读文件失败：{err}");
    assert!(stdout.is_empty(), "读不到文件不许打半份结论：{stdout}");
}

#[test]
fn 对仓内现有夹具给出结论而不是崩() {
    // tests/fixtures/program_synth.ls 是 LF + 头字段不全 + 含弧的真实形态：
    // 这条只要求「能给出结论且判为装不进」，不锁具体条数（夹具改了就跟着变）。
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/program_synth.ls");
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "夹具含圆弧+裸 LF，必须判装不进：{v}");
    assert_eq!(v["loadable"], serde_json::json!(false), "{v}");
    let codes = v["codes"].as_array().expect("codes");
    assert!(
        codes.iter().any(|c| c == "arc_c") && codes.iter().any(|c| c == "bare_lf"),
        "至少要点名圆弧与裸 LF：{v}"
    );
    assert_eq!(v["crlf_only"], serde_json::json!(false), "{v}");
}
