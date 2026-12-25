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

/// 旧版导出形态（头字段不全 + 含弧 + 程序名与文件名不一致）：判装不进，不搜具体条数。
///
/// ⚠ **不读仓内夹具**：`tests/fixtures/program_synth.ls` 的行尾取决**检出状态**
/// （早于 `.gitattributes` 的老检出是 CRLF，`core.autocrlf=true` 下 git 不会重写），
/// 拿它当「这是 LF 形态」的证据会在另一些 worktree 假红。行尾变体由本测试自己写。
#[test]
fn 旧版导出形态_lf_判为装不进() {
    // 显式 `\n`：不依赖任何外部文件的行尾。
    let body = valid_ls("RGX_SYNTH")
        .replace("\r\n", "\n")
        .replace(
            "   1:  J P[1] 100% FINE    ;\n",
            "   1:  J P[1] 100% FINE    ;\n   2:  C P[1] 100mm/sec FINE    ;\n",
        )
        .replace("PROG_SIZE\t= 0;\n", "");
    let path = write_ls("legacy_lf", "program_synth.LS", &body);
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "含弧 + 裸 LF + 头字段不全：必须装不进：{v}");
    let codes = v["codes"].as_array().expect("codes");
    for want in ["arc_c", "bare_lf", "attr_incomplete", "prog_file_mismatch"] {
        assert!(codes.iter().any(|c| c == want), "应点名 {want}：{codes:?}");
    }
    assert_eq!(v["crlf_only"], serde_json::json!(false), "{v}");
}

/// 同一份内容换成 CRLF 后，行尾规则不应再报（其余问题照旧）：
/// 这条钉死「行尾判定看字节，不看检出状态」。
#[test]
fn 同一份内容换成_crlf_就不报行尾异常() {
    let lf = valid_ls("RGXLF002").replace("\r\n", "\n").replace(
        "   1:  J P[1] 100% FINE    ;\n",
        "   1:  J P[1] 100% FINE    ;\n   2:  C P[1] 100mm/sec FINE    ;\n",
    );
    let lf_path = write_ls("eol_switch", "RGXLF002.LS", &lf);
    let crlf_path = write_ls("eol_switch_crlf", "RGXLF002.LS", &lf.replace('\n', "\r\n"));
    let (_, lf_v) = compat_json(&["compat", "ls", &lf_path.to_string_lossy(), "--json"]);
    let (code, crlf_v) = compat_json(&["compat", "ls", &crlf_path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "还有圆弧，仍然装不进：{crlf_v}");
    assert_eq!(crlf_v["crlf_only"], serde_json::json!(true), "{crlf_v}");
    let codes = crlf_v["codes"].as_array().expect("codes");
    assert!(
        !codes.iter().any(|c| c == "bare_lf"),
        "CRLF 版不该报裸 LF：{codes:?}"
    );
    // 两者唯一的差别就该是行尾那一类
    assert_eq!(lf_v["loadable"], crlf_v["loadable"], "{crlf_v}");
    assert!(codes.iter().any(|c| c == "arc_c"), "{codes:?}");
}

/// 仓内那份真夹具也要能用 —— 但**先归一化再抄到临时目录**，不拿检出状态当判据。
///
/// 为什么要抄：同一份文件在不同 worktree 里可能是 LF 或 CRLF（检出时代不同、
/// `core.autocrlf` 不同），直接读仓内路径会让「该不该报 bare_lf」变成碰运气。
#[test]
fn 仓内夹具归一化后仍能给出结论() {
    let repo =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/program_synth.ls");
    let raw = std::fs::read(&repo).expect("读仓内夹具");
    // 归一：CRLF → LF（无论检出是什么形态，我这里都得到同一份字节）。
    let normalized = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
    let path = write_ls("repo_normalized", "RGX_SYNTH.LS", &normalized);
    let (code, v) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "归一化后仍是「头字段不全 + 含弧」：{v}");
    let codes = v["codes"].as_array().expect("codes");
    assert!(
        codes.iter().any(|c| c == "arc_c") && codes.iter().any(|c| c == "bare_lf"),
        "归一化成 LF 后应点名圆弧与裸 LF：{codes:?}"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// `rgx compat scan <dir|file>`：批扫一个控制器备份目录。
// ─────────────────────────────────────────────────────────────────────────────

/// 建一个独立的扫描用目录（每次一个 case，测试并行跑也不踩）。
fn scan_dir(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("rgx-compat-scan").join(case);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("tmp dir");
    dir
}

fn write_at(path: &std::path::Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, body.as_bytes()).expect("write");
}

#[test]
fn 批扫全可装载目录退出_0() {
    let dir = scan_dir("all_ok");
    write_at(&dir.join("AAA001.LS"), &valid_ls("AAA001"));
    write_at(&dir.join("BBB002.ls"), &valid_ls("BBB002"));

    let (code, v) = compat_json(&["compat", "scan", &dir.to_string_lossy(), "--json"]);
    assert_eq!(code, 0, "全部可装载必须 exit 0：{v}");
    assert_eq!(v["scanned"], serde_json::json!(2), "{v}");
    assert_eq!(v["loadable"], serde_json::json!(2), "{v}");
    assert_eq!(v["not_loadable"], serde_json::json!(0), "{v}");
    let items = v["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{v}");
    assert!(
        items
            .iter()
            .all(|i| i["loadable"] == serde_json::json!(true)),
        "{v}"
    );
}

#[test]
fn 批扫混一份含弧退出_1_且能定位到那一份() {
    let dir = scan_dir("mixed");
    write_at(&dir.join("OK0001.LS"), &valid_ls("OK0001"));
    let arc = valid_ls("ARC0001").replace(
        "   1:  J P[1] 100% FINE    ;",
        "   1:  J P[1] 100% FINE    ;\r\n   2:  C P[1] 100mm/sec FINE    ;",
    );
    write_at(&dir.join("ARC0001.LS"), &arc);

    let (code, v) = compat_json(&["compat", "scan", &dir.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "有不可装载必须 exit 1：{v}");
    assert_eq!(v["scanned"], serde_json::json!(2), "{v}");
    assert_eq!(v["loadable"], serde_json::json!(1), "{v}");
    assert_eq!(v["not_loadable"], serde_json::json!(1), "{v}");
    let bad: Vec<&serde_json::Value> = v["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|i| i["loadable"] == serde_json::json!(false))
        .collect();
    assert_eq!(bad.len(), 1, "{v}");
    assert!(
        bad[0]["path"]
            .as_str()
            .unwrap_or("")
            .ends_with("ARC0001.LS"),
        "要能定位到具体一份：{}",
        bad[0]
    );
    assert_eq!(bad[0]["codes"], serde_json::json!(["arc_c"]), "{}", bad[0]);
    assert_eq!(
        bad[0]["program"],
        serde_json::json!("ARC0001"),
        "{}",
        bad[0]
    );

    // 人读：一行汇总 + 逐份点名 + 错因码合并计数
    let (code, stdout, _) = rgx(&["compat", "scan", &dir.to_string_lossy()]);
    assert_eq!(code, 1);
    assert!(
        stdout.contains("共 2 份：可装载 1 / 不可装载 1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ARC0001.LS") && stdout.contains("arc_c"),
        "{stdout}"
    );
    assert!(stdout.contains("错因码汇总：arc_c × 1"), "{stdout}");
}

#[test]
fn 批扫递归子目录() {
    let dir = scan_dir("recursive");
    write_at(&dir.join("TOP001.LS"), &valid_ls("TOP001"));
    write_at(&dir.join("sub/deeper/DEEP02.LS"), &valid_ls("DEEP02"));
    write_at(&dir.join("sub/note.txt"), "not a program");

    let (code, v) = compat_json(&["compat", "scan", &dir.to_string_lossy(), "--json"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["scanned"],
        serde_json::json!(2),
        "子目录里的 .ls 也要扫到：{v}"
    );
    let paths: Vec<String> = v["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["path"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        paths
            .iter()
            .any(|p| p.ends_with("sub/deeper/DEEP02.LS") || p.ends_with("sub\\deeper\\DEEP02.LS")),
        "递归没覆盖到子目录：{paths:?}"
    );
}

#[test]
fn 批扫空目录或不存在目录退出_2() {
    // 空目录：扫不到东西 ≠ 全部可装载（不许报 0）
    let empty = scan_dir("empty");
    let (code, _, err) = rgx(&["compat", "scan", &empty.to_string_lossy()]);
    assert_eq!(code, 2, "空目录必须 exit 2：{err}");
    assert!(err.contains("没有扫到"), "{err}");

    // 不存在
    let missing = std::env::temp_dir().join("rgx-compat-scan/definitely-missing");
    let (code, _, err) = rgx(&["compat", "scan", &missing.to_string_lossy()]);
    assert_eq!(code, 2, "不存在必须 exit 2：{err}");
    assert!(err.contains("cannot read"), "{err}");

    // 未知参数
    let dir = scan_dir("badflag");
    write_at(&dir.join("X001.LS"), &valid_ls("X001"));
    let (code, _, err) = rgx(&["compat", "scan", &dir.to_string_lossy(), "--nope"]);
    assert_eq!(code, 2, "未知参数必须 exit 2：{err}");
    assert!(err.contains("unknown flag"), "{err}");
}

#[test]
fn 批扫单文件与_ls_结论一致() {
    let dir = scan_dir("single");
    let path = dir.join("ONE001.LS");
    write_at(&path, &valid_ls("ONE001"));

    let (code, v) = compat_json(&["compat", "scan", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["scanned"], serde_json::json!(1), "{v}");
    let (code_ls, v_ls) = compat_json(&["compat", "ls", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, code_ls, "单文件输入下 scan 与 ls 的结论必须一致");
    // 顶层 `loadable` 是**份数**，单份的布尔值在 `items[i].loadable`。
    assert_eq!(v["items"][0]["loadable"], v_ls["loadable"], "{v} vs {v_ls}");
    assert_eq!(v["items"][0]["codes"], v_ls["codes"], "{v} vs {v_ls}");
}

// ─────────────────────────────────────────────────────────────────────────────
// `rgx compat scan <dir|file> --baseline <json>`：compat 假拒收回归（#275 回归面）
// ─────────────────────────────────────────────────────────────────────────────

/// 写一份与 `gate_core.py --write-compat-baseline` 同 schema 的登记基线。
fn write_baseline(path: &std::path::Path, scan_root: &str, files: &[(&str, bool, &[&str])]) {
    let mut map = serde_json::Map::new();
    let mut loadable = 0usize;
    for (rel, ok, codes) in files {
        if *ok {
            loadable += 1;
        }
        map.insert(
            (*rel).to_string(),
            serde_json::json!({"loadable": ok, "codes": codes}),
        );
    }
    let doc = serde_json::json!({
        "schema": "rgx/compat-baseline/v0.1",
        "scan_root": scan_root,
        "generated_at": "2026-12-25",
        "loadable": loadable,
        "not_loadable": files.len() - loadable,
        "files": map,
    });
    std::fs::write(path, serde_json::to_string_pretty(&doc).expect("json"))
        .expect("write baseline");
}

/// 一份含圆弧的不可装载样本（与 `valid_ls` 只差 /MN 多一行 C）。
fn arc_ls(prog: &str) -> String {
    valid_ls(prog).replace(
        "   1:  J P[1] 100% FINE    ;",
        "   1:  J P[1] 100% FINE    ;\r\n   2:  C P[1] 100mm/sec FINE    ;",
    )
}

#[test]
fn 批扫_baseline_正控_基线已有拒收不算新增退出0() {
    let dir = scan_dir("baseline_pos");
    write_at(&dir.join("OK0001.LS"), &valid_ls("OK0001"));
    write_at(&dir.join("ARC0001.LS"), &arc_ls("ARC0001"));
    let base = dir.join("baseline.json");
    write_baseline(
        &base,
        &dir.to_string_lossy(),
        &[("OK0001.LS", true, &[]), ("ARC0001.LS", false, &["arc_c"])],
    );

    // 不带 baseline：有不可装载 ⇒ exit 1（旧语义不变）。
    let (plain_code, plain_v) = compat_json(&["compat", "scan", &dir.to_string_lossy(), "--json"]);
    assert_eq!(plain_code, 1, "无 baseline 时保持旧语义：{plain_v}");

    // 带 baseline：ARC0001 在基线里本就拒收，不算新增拒收 ⇒ exit 0。
    let (code, v) = compat_json(&[
        "compat",
        "scan",
        &dir.to_string_lossy(),
        "--baseline",
        &base.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 0, "基线已有拒收不是回归：{v}");
    assert_eq!(v["baseline_diff"]["ok"], serde_json::json!(true), "{v}");
    assert_eq!(
        v["baseline_diff"]["new_rejects"],
        serde_json::json!([]),
        "{v}"
    );
    assert_eq!(
        v["baseline_diff"]["summary"]["baseline_files"],
        serde_json::json!(2),
        "{v}"
    );
    assert_eq!(
        v["baseline_diff"]["summary"]["new_rejects"],
        serde_json::json!(0),
        "{v}"
    );
    assert_eq!(
        v["baseline_diff"]["summary"]["scanned"],
        serde_json::json!(2),
        "{v}"
    );
}

#[test]
fn 批扫_baseline_负控_新增拒收回归必须红_恢复后绿() {
    let dir = scan_dir("baseline_red_green");
    let ls = dir.join("OK0001.LS");
    write_at(&ls, &valid_ls("OK0001"));
    let base = dir.join("baseline.json");
    write_baseline(&base, &dir.to_string_lossy(), &[("OK0001.LS", true, &[])]);
    let scan = || {
        compat_json(&[
            "compat",
            "scan",
            &dir.to_string_lossy(),
            "--baseline",
            &base.to_string_lossy(),
            "--json",
        ])
    };

    // 绿：基线可装载、现状仍可装载 ⇒ exit 0。
    let (code0, v0) = scan();
    assert_eq!(code0, 0, "正控应绿：{v0}");
    assert_eq!(v0["baseline_diff"]["ok"], serde_json::json!(true), "{v0}");

    // 红：把同一份文件换成含圆弧形态（真实新增拒收）⇒ 必须 exit 1 + 机器可读差异。
    write_at(&ls, &arc_ls("OK0001"));
    let (code1, v1) = scan();
    assert_eq!(code1, 1, "新增拒收必须红：{v1}");
    assert_eq!(v1["baseline_diff"]["ok"], serde_json::json!(false), "{v1}");
    assert_eq!(
        v1["baseline_diff"]["summary"]["new_rejects"],
        serde_json::json!(1),
        "{v1}"
    );
    let nr = v1["baseline_diff"]["new_rejects"]
        .as_array()
        .expect("new_rejects array");
    assert_eq!(nr.len(), 1, "{v1}");
    assert_eq!(nr[0]["path"], serde_json::json!("OK0001.LS"), "{v1}");
    assert_eq!(nr[0]["codes"], serde_json::json!(["arc_c"]), "{v1}");

    // 人读形态也要能一眼看到回归点与码。
    let (human_code, human, _) = rgx(&[
        "compat",
        "scan",
        &dir.to_string_lossy(),
        "--baseline",
        &base.to_string_lossy(),
    ]);
    assert_eq!(human_code, 1, "{human}");
    assert!(human.contains("新增拒收"), "{human}");
    assert!(
        human.contains("OK0001.LS") && human.contains("arc_c"),
        "{human}"
    );

    // 恢复：同一份文件恢复可装载 ⇒ 必须重新转绿（反假绿闭环）。
    write_at(&ls, &valid_ls("OK0001"));
    let (code2, v2) = scan();
    assert_eq!(code2, 0, "恢复后必须转绿：{v2}");
    assert_eq!(
        v2["baseline_diff"]["new_rejects"],
        serde_json::json!([]),
        "{v2}"
    );
    assert_eq!(v2["baseline_diff"]["ok"], serde_json::json!(true), "{v2}");
}

#[test]
fn 批扫_baseline_全缺失与坏基线不得假绿() {
    let dir = scan_dir("baseline_bad");
    write_at(&dir.join("OK0001.LS"), &valid_ls("OK0001"));
    let base = dir.join("baseline.json");

    // 全缺失：基线里的文件在现状扫描一个都没命中 ⇒ exit 1（不是 0）。
    write_baseline(&base, &dir.to_string_lossy(), &[("GONE01.LS", true, &[])]);
    let (code, v) = compat_json(&[
        "compat",
        "scan",
        &dir.to_string_lossy(),
        "--baseline",
        &base.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 1, "全缺失必须红：{v}");
    assert_eq!(
        v["baseline_diff"]["all_missing"],
        serde_json::json!(true),
        "{v}"
    );
    assert_eq!(v["baseline_diff"]["ok"], serde_json::json!(false), "{v}");

    // 坏 schema / 空 scan_root / 空 files / 计数不符 / 读不到 ⇒ 全部 exit 2（无结论）。
    let cases: Vec<(&str, serde_json::Value)> = vec![
        (
            "bad schema",
            serde_json::json!({"schema": "rgx/compat-baseline/v9.9", "scan_root": "x",
                "loadable": 1, "not_loadable": 0,
                "files": {"OK0001.LS": {"loadable": true, "codes": []}}}),
        ),
        (
            "empty scan_root",
            serde_json::json!({"schema": "rgx/compat-baseline/v0.1", "scan_root": "",
                "loadable": 1, "not_loadable": 0,
                "files": {"OK0001.LS": {"loadable": true, "codes": []}}}),
        ),
        (
            "empty files",
            serde_json::json!({"schema": "rgx/compat-baseline/v0.1", "scan_root": "x",
                "loadable": 0, "not_loadable": 0, "files": {}}),
        ),
        (
            "count mismatch",
            serde_json::json!({"schema": "rgx/compat-baseline/v0.1", "scan_root": "x",
                "loadable": 99, "not_loadable": 0,
                "files": {"OK0001.LS": {"loadable": true, "codes": []}}}),
        ),
    ];
    for (name, doc) in cases {
        std::fs::write(&base, serde_json::to_string(&doc).unwrap()).unwrap();
        let (code, stdout, err) = rgx(&[
            "compat",
            "scan",
            &dir.to_string_lossy(),
            "--baseline",
            &base.to_string_lossy(),
            "--json",
        ]);
        assert_eq!(code, 2, "{name} 必须 exit 2：{err}");
        assert!(stdout.is_empty(), "{name} 不许打半份 JSON：{stdout}");
        assert!(!err.is_empty(), "{name} 必须有错误信息");
    }

    // 读不到基线 / --baseline 缺值 ⇒ exit 2。
    let missing = dir.join("nope.json");
    let (code, _, err) = rgx(&[
        "compat",
        "scan",
        &dir.to_string_lossy(),
        "--baseline",
        &missing.to_string_lossy(),
    ]);
    assert_eq!(code, 2, "基线读不到必须 exit 2：{err}");
    assert!(err.contains("cannot read baseline"), "{err}");

    let (code, _, err) = rgx(&["compat", "scan", &dir.to_string_lossy(), "--baseline"]);
    assert_eq!(code, 2, "--baseline 缺值必须 exit 2：{err}");
    assert!(err.contains("--baseline"), "{err}");
}

#[test]
fn 批扫_baseline_部分缺失可容忍_新增文件只记账不算回归() {
    let dir = scan_dir("baseline_partial");
    write_at(&dir.join("A00001.LS"), &valid_ls("A00001"));
    write_at(&dir.join("B00001.LS"), &valid_ls("B00001"));
    write_at(&dir.join("EXTRA1.LS"), &valid_ls("EXTRA1"));
    let base = dir.join("baseline.json");
    write_baseline(
        &base,
        &dir.to_string_lossy(),
        &[
            ("A00001.LS", true, &[]),
            ("B00001.LS", true, &[]),
            ("C00001.LS", true, &[]),
        ],
    );
    let (code, v) = compat_json(&[
        "compat",
        "scan",
        &dir.to_string_lossy(),
        "--baseline",
        &base.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 0, "部分缺失 + 新增文件不算回归：{v}");
    assert_eq!(v["baseline_diff"]["ok"], serde_json::json!(true), "{v}");
    assert_eq!(
        v["baseline_diff"]["missing"],
        serde_json::json!(["C00001.LS"]),
        "{v}"
    );
    assert_eq!(
        v["baseline_diff"]["added"],
        serde_json::json!(["EXTRA1.LS"]),
        "{v}"
    );
    assert_eq!(
        v["baseline_diff"]["all_missing"],
        serde_json::json!(false),
        "{v}"
    );
}
