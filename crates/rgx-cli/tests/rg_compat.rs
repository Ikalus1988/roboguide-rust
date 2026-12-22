//! ROBOGUIDE ASCII `.LS` 装载器接受条件 —— **回归测试**。
//!
//! 这些判据不是猜的，是 2026-12-08 在本机 ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST`
//! 上**实测**出来的：用「已知能被装载器接受的文件」当对照，逐项替换后定位。
//! 证据与结论见 `docs/rg-accept-rules.md`。
//!
//! 覆盖两条线：
//! 1. **我们生成的东西必须满足**：头字段齐、关节块每个 J 独占一行、关节块不带 CONFIG、
//!    全 CRLF、`/PROG` 名与文件名一致。
//! 2. **我们必须能判出 RG 装不进去的东西**：含圆弧（C）⇒ `rg_loadable = false`，
//!    严格开关下拒绝出文件。

use std::path::Path;
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_rgx")
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin()).args(args).output().expect("run rgx");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// 生成一份 `.ls`（含弧的合成轨迹），返回文本。
fn emit_ls(name: &str, extra: &[&str]) -> String {
    let mut args: Vec<String> = vec![
        "emit".into(),
        "ls".into(),
        fixture("moves_synth.json").to_string_lossy().into_owned(),
        "--name".into(),
        name.into(),
        // 笛卡尔点必须显式声明解支（CONFIG 是解支语义，写面不代编）。
        "--config".into(),
        "N U T, 0, 0, 0".into(),
    ];
    args.extend(extra.iter().map(|s| s.to_string()));
    let argv: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (code, stdout, stderr) = run(&argv);
    assert_eq!(code, 0, "emit 失败：{stderr}");
    stdout
}

#[test]
fn 生成的程序满足_rg_装载器的接受条件() {
    let ls = emit_ls("RGCMP01", &[]);

    // ① 全 CRLF，无裸 LF。
    assert!(
        !ls.contains('\n') || ls.matches("\r\n").count() == ls.matches('\n').count(),
        "行尾必须全是 CRLF"
    );

    // ② /ATTR 头字段齐全（实测被拒的最小差异就在这块）。
    for field in [
        "/ATTR",
        "OWNER",
        "COMMENT",
        "PROG_SIZE",
        "CREATE",
        "MODIFIED",
        "FILE_NAME",
        "VERSION",
        "LINE_COUNT",
        "MEMORY_SIZE",
        "PROTECT",
        "TCD:",
        "DEFAULT_GROUP",
        "CONTROL_CODE",
    ] {
        assert!(ls.contains(field), "头字段缺失：{field}");
    }
    // ③ 位置块每个 J 独占一行（同行多个 J 会被读成未定义指令）。
    for line in ls.lines() {
        if line.trim_start().starts_with('J') {
            let j_count = line.matches("J1 =").count() + line.matches("J2 =").count();
            assert!(
                j_count <= 1,
                "一个位置块里多个 J 同行会被 RG 拒收：{line:?}"
            );
        }
    }
    // ④ 关节位置块不带 CONFIG（带 CONFIG ⇒ ASBN-082）。
    let mut in_joint = false;
    for line in ls.lines() {
        let t = line.trim();
        if t.starts_with("J1 =") {
            in_joint = true;
        }
        if in_joint && t.contains("CONFIG") {
            panic!("关节位置块不许带 CONFIG：{line:?}");
        }
        if t == "};" {
            in_joint = false;
        }
    }
    // ⑤ /PROG 名与程序名一致。
    assert!(ls.starts_with("/PROG  RGCMP01\r\n"), "/PROG 名不对");
}

#[test]
fn 关节与直线运动的文件判为可装载() {
    let ls = emit_ls("RGCMP02", &[]);
    // 合成轨迹含圆弧 ⇒ 这一份必然不可装载（见下面那条测试）。
    // 这里只验「判据引擎本身能跑」：把圆弧行去掉后应判为可装载。
    let no_arc: String = ls
        .lines()
        .filter(|l| {
            let t = l.trim();
            !(t.starts_with("3:") || t.starts_with("4:"))
                || !(t.contains(" C P[") || t.contains("C P["))
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    let compat = rgx_fmt::emit::rg_compat_bytes(no_arc.as_bytes());
    assert!(
        compat.loadable,
        "去掉圆弧后应判可装载：{:?}",
        compat.reasons
    );
}

#[test]
fn 含圆弧判为装不进_roboguide() {
    let ls = emit_ls("RGCMP03", &[]);
    let compat = rgx_fmt::emit::rg_compat_bytes(ls.as_bytes());
    assert!(!compat.loadable, "含圆弧必须判为装不进");
    assert!(
        compat.reasons.iter().any(|r| r.contains("圆弧")),
        "原因里要说清是圆弧：{:?}",
        compat.reasons
    );
}

#[test]
fn 严格开关下含圆弧拒绝出文件() {
    let dir = std::env::temp_dir().join("rgx-rg-compat-test");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let out = dir.join("RGCMP04.LS");

    let (code, _stdout, stderr) = run(&[
        "emit",
        "ls",
        &fixture("moves_synth.json").to_string_lossy(),
        "--name",
        "RGCMP04",
        "--config",
        "N U T, 0, 0, 0",
        "--out",
        &out.to_string_lossy(),
        "--require-rg-loadable",
    ]);
    assert_ne!(code, 0, "严格开关下必须失败");
    assert!(
        stderr.contains("装不进 ROBOGUIDE"),
        "错误要说清是装不进去：{stderr}"
    );
    assert!(
        !out.exists(),
        "严格开关下不许留下装不进去的文件：{}",
        out.display()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_摘要带_rg_loadable_字段() {
    let (code, stdout, stderr) = run(&[
        "emit",
        "ls",
        &fixture("moves_synth.json").to_string_lossy(),
        "--name",
        "RGCMP05",
        "--config",
        "N U T, 0, 0, 0",
        "--json",
    ]);
    assert_eq!(code, 0, "{stderr}");
    let v: serde_json::Value = serde_json::from_str(&stdout).expect("json");
    assert_eq!(v["rg_loadable"], serde_json::json!(false));
    assert!(
        v["warn"]
            .as_array()
            .map(|a| a.iter().any(|x| x.as_str().unwrap_or("").contains("圆弧")))
            .unwrap_or(false),
        "warn 里要点名圆弧：{}",
        stdout
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// 以下逐条覆盖 `docs/rg-accept-rules.md` §1/§2/§3 的硬规则（规则 2/3/4/5/6 + 错因码）。
//
// 做法：所有负样本都由**同一份实测形态的正样本**（[`ok_ls`]）逐项改坏得到 ——
// 这样「判据没失效」和「判据真能抓」用的是同一份基线，改坏一样就能看出抓不抓得到。
// ─────────────────────────────────────────────────────────────────────────────

/// 一份**实测形态**的可装载 `.ls`（`docs/rg-accept-rules.md` §2/§3 的骨架，全 CRLF）。
fn ok_ls(prog: &str) -> String {
    let body = format!(
        "/PROG  {prog}
/ATTR
OWNER\t\t= MNEDITOR;
COMMENT\t\t= \"rgx synthetic fixture\";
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
    );
    body.replace('\n', "\r\n")
}

fn compat(text: &str, stem: Option<&str>) -> rgx_fmt::emit::RgCompat {
    rgx_fmt::emit::rg_compat_bytes_named(text.as_bytes(), stem)
}

/// 把正样本的关节块换成笛卡尔块（`with_config=false` 就是「缺 CONFIG」的那份）。
fn cartesian_variant(with_config: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in ok_ls("RGXOK01").split("\r\n") {
        let t = line.trim();
        if t.starts_with('J') && t.contains('=') {
            continue;
        }
        if t == "};" {
            if with_config {
                out.push("\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',".to_string());
            }
            out.push("\tX =  1273.189  mm,\tY =   226.210  mm,\tZ =   817.309  mm,".to_string());
            out.push("\tW =   121.512 deg,\tP =   -53.435 deg,\tR =   156.188 deg".to_string());
        }
        out.push(line.to_string());
    }
    out.join("\r\n")
}

#[test]
fn 正样本仍判可装载且无原因无错因码() {
    let ls = ok_ls("RGXOK01");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(c.loadable, "正样本必须可装载：{:?}", c.reasons);
    assert!(
        c.reasons.is_empty(),
        "可装载时 warn 必须为空：{:?}",
        c.reasons
    );
    assert!(c.codes.is_empty(), "可装载时不该有错因码：{:?}", c.codes);
    // 文件名大小写不敏感（FAT/Windows 语义）：别把 `rgxok01.LS` 误拒。
    assert!(compat(&ls, Some("rgxok01")).loadable);
    // 不给文件名 ⇒ 这一条不查（旧入口 `rg_compat_bytes` 的语义必须保持）。
    assert!(compat(&ls, None).loadable);
    // 码与原因必须同序同长（否则「码→原因」映射会错位）。
    assert_eq!(c.codes.len(), c.reasons.len());
}

/// 参照数据：`tests/fixtures/rg_reference/RGXOK01.rg.json` 记录的是「注册成功、warn 为空」。
#[test]
fn 参照样本_rgxok01_与我们的判定一致() {
    let raw = std::fs::read_to_string(fixture("rg_reference/RGXOK01.rg.json")).expect("读参照样本");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("json");
    assert_eq!(v["compile"]["registered"], serde_json::json!(true));
    assert_eq!(v["rgx_side"]["rg_loadable"], serde_json::json!(true));
    assert_eq!(v["rgx_side"]["warn"], serde_json::json!([]));

    let program = v["program"].as_str().expect("program");
    let c = compat(&ok_ls(program), Some(program));
    assert!(
        c.loadable && c.reasons.is_empty(),
        "同一形态必须判可装载：{:?}",
        c.reasons
    );
}

/// 规则 2：`/PROG` 名必须等于文件名（去扩展名）——同一份字节改名即拒收。
#[test]
fn prog名与文件名不一致判为不可装载() {
    let c = compat(&ok_ls("RGXOK01"), Some("RGXM11"));
    assert!(!c.loadable, "文件名不一致必须判装不进");
    assert_eq!(c.codes, vec!["prog_file_mismatch"], "{:?}", c.reasons);
    let r = c.reasons.join(" ");
    assert!(
        r.contains("RGXOK01") && r.contains("RGXM11"),
        "原因要点名两边：{r}"
    );
}

/// 规则 3：`/ATTR` 头字段必须齐，缺哪些就点名哪些。
#[test]
fn attr缺字段要点名缺了哪些() {
    let ls = ok_ls("RGXOK01")
        .replace("DEFAULT_GROUP\t= 1,*,*,*,*;\r\n", "")
        .replace("PROTECT\t\t= READ_WRITE;\r\n", "");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["attr_incomplete"]);
    let r = c.reasons.join(" ");
    assert!(
        r.contains("DEFAULT_GROUP") && r.contains("PROTECT"),
        "缺的字段要点名：{r}"
    );
    assert!(!r.contains("OWNER"), "齐全的字段不许被点名：{r}");
}

/// 规则 3（`DEFAULT_GROUP` 的值）：写 `1,1,*,*,*` 被拒（F99），必须 `1,*,*,*,*`。
#[test]
fn attr的_default_group写成_1_1_被拒() {
    let ls = ok_ls("RGXOK01").replace("1,*,*,*,*;", "1,1,*,*,*;");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["attr_incomplete"]);
    assert!(
        c.reasons.join(" ").contains("1,1,*,*,*"),
        "原因要点名写错的值：{:?}",
        c.reasons
    );
}

/// 规则 4：关节块每个 J 独占一行（一行多 J ⇒ ASBN-092 未定义指令）。
#[test]
fn 关节块一行多个_j_被拒() {
    let ls = ok_ls("RGXOK01").replace(
        "\tJ1 =     -3.151 deg,\r\n\tJ2 =     -3.369 deg,",
        "\tJ1 =     -3.151 deg,  J2 =     -3.369 deg,",
    );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["joint_multi_per_line"], "{:?}", c.reasons);
    assert!(
        c.reasons.join(" ").contains("2 个 J"),
        "原因要数给人数目：{:?}",
        c.reasons
    );
}

/// 规则 5（§4）：外部轴 `GP2:` 不是标准形，实测拒收。
#[test]
fn gp2外部轴块被拒() {
    let ls = ok_ls("RGXOK01").replace(
        "   GP1:\r\n\tUF : 0, UT : 1,",
        "   GP1:\r\n\tUF : 0, UT : 1,\r\n   GP2:\r\n\tUF : 9, UT : 1,",
    );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["gp2_unsupported"], "{:?}", c.reasons);
    assert!(
        c.reasons.join(" ").contains("P[1]"),
        "原因要点名是哪个位置块：{:?}",
        c.reasons
    );
    // 2026-12-08 真机实测：GP2 的主码是 ASBN-038 Invalid group number（不是 092）。
    let r = c.reasons.join(" ");
    assert!(
        r.contains("ASBN-038") && r.contains("Invalid group number"),
        "要写实测得到的码：{r}"
    );
}

/// 规则 6：`UT : 0` 是 ASBN-022 坑，UT 必须 ≥ 1。
#[test]
fn ut为零被拒() {
    let ls = ok_ls("RGXOK01").replace("\tUF : 0, UT : 1,", "\tUF : 0, UT : 0,");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["ut_zero"], "{:?}", c.reasons);
    assert!(c.reasons.join(" ").contains("UT : 0"), "{:?}", c.reasons);
    // ASBN-022 是历史记录而非本轮实测 ⇒ 理由里必须自己标「待实测验证」，不许冒充实测。
    assert!(
        c.reasons.join(" ").contains("待实测验证"),
        "ASBN-022 未实测，理由要标清：{:?}",
        c.reasons
    );
}

/// 规则 1：裸 LF 判不可装载。
#[test]
fn 裸_lf_判为不可装载() {
    let lf = ok_ls("RGXOK01").replace("\r\n", "\n");
    let c = compat(&lf, Some("RGXOK01"));
    assert!(!c.loadable);
    assert!(c.codes.contains(&"bare_lf"), "{:?}", c.codes);
}

/// 规则 1 + 拆行 bug 的回归：旧实现按 `\r\n` 拆行，块尾 `};` 前是裸 LF 时两行会黏成
/// 一行 ⇒ 块尾检测不到 ⇒ **关节块带 CONFIG 漏报**。现在必须先剥 `\r` 再逐行判。
#[test]
fn 裸_lf_不许把块尾检测吞掉() {
    let ls = ok_ls("RGXOK01")
        .replace(
            "\tUF : 0, UT : 1,",
            "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
        )
        .replace("\tJ6 =     -1.753 deg\r\n};", "\tJ6 =     -1.753 deg\n};");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert!(
        c.codes.contains(&"joint_config"),
        "裸 LF 不许把块尾 `}};` 检测吞掉：codes={:?} reasons={:?}",
        c.codes,
        c.reasons
    );
    assert!(c.codes.contains(&"bare_lf"), "{:?}", c.codes);
}

/// 带注释的编号块 `P[1:"HOME"]{` 也必须照查（旧实现 `parse::<u32>()` 得 None ⇒ 整块跳过）。
#[test]
fn 带注释的编号块也照查_config() {
    let ls = ok_ls("RGXOK01").replace("P[1]{", "P[1:\"HOME\"]{").replace(
        "\tUF : 0, UT : 1,",
        "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
    );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable, "注释编号块不许被跳过：{:?}", c.reasons);
    assert_eq!(c.codes, vec!["joint_config"], "{:?}", c.reasons);
    assert!(
        c.reasons[0].contains("P[1]"),
        "编号要能读出来：{:?}",
        c.reasons
    );
}

/// 笛卡尔块缺 `CONFIG`：**保留硬拒**（2026-12-08 真机实测：删掉
/// `CONFIG : 'N U T, 0, 0, 0',` 后控制器报 `ASBN-009` + `ASBN-082` ⇒ 确有依据）。
/// 这条测试同时钉死「不许改回 warning」。
#[test]
fn 笛卡尔块缺config仍是硬拒不是warning() {
    let c = compat(&cartesian_variant(false), Some("RGXOK01"));
    assert!(!c.loadable, "实测拒收 ⇒ 不许放宽成 warning");
    assert_eq!(c.codes, vec!["cartesian_no_config"], "{:?}", c.reasons);
    assert!(
        c.reasons.join(" ").contains("ASBN-082"),
        "理由要引实测的码：{:?}",
        c.reasons
    );
    // 带 CONFIG 的笛卡尔块则是正样本（说明这条看的确实是 CONFIG 的有无）。
    let ok = compat(&cartesian_variant(true), Some("RGXOK01"));
    assert!(
        ok.loadable,
        "带 CONFIG 的笛卡尔块应可装载：{:?}",
        ok.reasons
    );
}

/// 规则 1 的三种行尾异常必须**分得开**：旧实现只数「`\n` 数 == `\r\n` 数」，
/// 对 `\r\r\n`（双 CR，2026-12-08 探针实测形态）判不出来 ⇒ 会把装不进的文件报成可装载。
#[test]
fn 行尾三种异常各给各的码() {
    let base = ok_ls("RGXOK01");
    let cases = [
        ("bare_lf", base.replace("\r\n", "\n")),
        ("lone_cr", base.replace("\r\n", "\r")),
        ("double_cr", base.replace("\r\n", "\r\r\n")),
    ];
    for (code, text) in cases {
        let c = compat(&text, Some("RGXOK01"));
        assert!(!c.loadable, "{code} 必须判装不进");
        assert_eq!(
            c.codes,
            vec![code],
            "{code} 只该报这一条：codes={:?} reasons={:?}",
            c.codes,
            c.reasons
        );
        assert!(!c.crlf_only(), "{code} 的 crlf_only 必须是 false");
    }
}

/// 反向：正常单 CRLF **不得**被误判成行尾异常。
#[test]
fn 正常_crlf_不算行尾异常() {
    let base = ok_ls("RGXOK01");
    let c = compat(&base, Some("RGXOK01"));
    assert!(c.crlf_only(), "正常 CRLF 不该判行尾异常：{:?}", c.codes);
    assert!(
        !c.codes
            .iter()
            .any(|x| rgx_fmt::emit::LINE_ENDING_CODES.contains(x)),
        "不该出现行尾码：{:?}",
        c.codes
    );
    assert_eq!(base.matches("\r\n").count(), base.matches('\n').count());
}

/// 双 CR 只要**一处**就要抓到：不能因为「绝大多数行尾是好的」就放过。
#[test]
fn 一处双_cr_也要被抓住() {
    let one = ok_ls("RGXOK01").replacen("\r\n", "\r\r\n", 1);
    let c = compat(&one, Some("RGXOK01"));
    assert!(!c.loadable, "一处双 CR 也必须判装不进：{:?}", c.reasons);
    assert_eq!(c.codes, vec!["double_cr"], "{:?}", c.reasons);
    assert!(c.reasons[0].contains("双 CR"), "{:?}", c.reasons);
}

/// 文件末尾的孤立 CR（既不是 CRLF 也不是 LF）也算行尾异常。
#[test]
fn 末尾孤立_cr_也算异常() {
    let mut text = ok_ls("RGXOK01");
    text.push('\r');
    let c = compat(&text, Some("RGXOK01"));
    assert_eq!(c.codes, vec!["lone_cr"], "{:?}", c.reasons);
    assert!(!c.loadable);
}

// ─────────────────────────────────────────────────────────────────────────────
// 误拒回归（planner 逐行审出的 4 处「会把 RG 收得下的文件判成装不进」）：
// 每一条都是「本文件合法，判据只看见了文本巧合」⇒ 必须仍然判可装载。
// ─────────────────────────────────────────────────────────────────────────────

/// `/ATTR` 里 `COMMENT` 排在 `DEFAULT_GROUP` 前面：`COMMENT = "DEFAULT_GROUP ok";`
/// 不许被当成 `DEFAULT_GROUP` 字段（旧实现用 `contains` 就会误拒）。
#[test]
fn 注释里提到_default_group_不许误拒() {
    let ls = ok_ls("RGXOK01").replace(
        "COMMENT\t\t= \"rgx synthetic fixture\";",
        "COMMENT\t\t= \"DEFAULT_GROUP ok\";",
    );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(
        c.loadable,
        "COMMENT 提到 DEFAULT_GROUP 不是字段错：{:?}",
        c.reasons
    );
}

/// `DEFAULT_GROUP = ;`（值空）必须拒：旧实现有 `!norm.is_empty()` 豁免，反而放行。
#[test]
fn default_group_值为空必须拒() {
    let ls = ok_ls("RGXOK01").replace("DEFAULT_GROUP\t= 1,*,*,*,*;", "DEFAULT_GROUP\t= ;");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable, "空 DEFAULT_GROUP 必须判错");
    assert_eq!(c.codes, vec!["attr_incomplete"], "{:?}", c.reasons);
}

/// `DEFAULT_GROUP` 的空白归一要连 `\t` 一起去掉（只去空格会把合法写法判错）。
#[test]
fn default_group_带空白仍可装载() {
    let ls = ok_ls("RGXOK01").replace(
        "DEFAULT_GROUP\t= 1,*,*,*,*;",
        "DEFAULT_GROUP\t=\t1, * , * , * , * ;",
    );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(c.loadable, "空白归一应吞掉空格与 tab：{:?}", c.reasons);
}

/// 点位注释 `P[1:"OUT:0"]{`：注释里的 `OUT:0` 不是 `UT : 0`（旧实现无词边界 ⇒ 误报 ut_zero）。
#[test]
fn 注释含_out_0_不许误报_ut_zero() {
    let ls = ok_ls("RGXOK01").replace("P[1]{", "P[1:\"OUT:0\"]{");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(c.loadable, "注释里的 OUT:0 不是 UT 字段：{:?}", c.reasons);
}

/// 点位注释 `P[1:"GP2_PICK"]{`：注释里的 `GP2` 不是外部轴块（旧实现整行 `contains` ⇒ 误报）。
#[test]
fn 注释含_gp2_不许误报外部轴() {
    let ls = ok_ls("RGXOK01").replace("P[1]{", "P[1:\"GP2_PICK\"]{");
    let c = compat(&ls, Some("RGXOK01"));
    assert!(c.loadable, "注释里的 GP2 不是外部轴：{:?}", c.reasons);
}

/// `J1=`（无空格，真实语料里就有 `J1= 140.000 mm`）+ 关节块带 `CONFIG` ⇒ 必须抓到。
/// 旧实现用 `buf.contains("J1 =")` ⇒ `has_j=false` ⇒ **漏报**（这是「该拒的放行」）。
#[test]
fn 无空格的_j1_加_config_仍要被抓到() {
    let ls = ok_ls("RGXOK01")
        .replace("\tJ1 =     -3.151 deg,", "\tJ1=-3.151 deg,")
        .replace(
            "\tUF : 0, UT : 1,",
            "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
        );
    let c = compat(&ls, Some("RGXOK01"));
    assert!(!c.loadable, "关节块带 CONFIG 必须判错：{:?}", c.reasons);
    assert_eq!(c.codes, vec!["joint_config"], "{:?}", c.reasons);
}

/// 块尾写 `} ;` 时该块也必须结算：正样本仍可装载，带 CONFIG 的必须被抓到。
#[test]
fn 块尾带空格的写法不许把块吞掉() {
    let ok = ok_ls("RGXOK01").replace("};", "} ;");
    let c = compat(&ok, Some("RGXOK01"));
    assert!(c.loadable, "`}} ;` 只是行尾空格，不该判错：{:?}", c.reasons);

    let bad = ok.replace(
        "\tUF : 0, UT : 1,",
        "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
    );
    let c = compat(&bad, Some("RGXOK01"));
    assert!(
        !c.loadable,
        "块尾是 `}} ;` 也必须结算并查出 CONFIG：{:?}",
        c.reasons
    );
    assert_eq!(c.codes, vec!["joint_config"], "{:?}", c.reasons);
}

/// `has_cfg` 只认**字段形式**的 `CONFIG`：块内注释/标识符里出现 `CONFIG` 不算
/// 「关节块带 CONFIG」（旧实现 `buf.contains("CONFIG")` 会直接误拒）。
#[test]
fn 块内注释提到_config_不算关节块带_config() {
    for comment in ["\t; CONFIG removed on purpose", "\tCONFIG_NOTE : none"] {
        let ls = ok_ls("RGXOK01").replace(
            "\tJ6 =     -1.753 deg",
            &format!("{comment}\r\n\tJ6 =     -1.753 deg"),
        );
        let c = compat(&ls, Some("RGXOK01"));
        assert!(
            c.loadable,
            "注释 {comment:?} 不是 CONFIG 字段，不许判关节块带 CONFIG：{:?}",
            c.reasons
        );
        assert!(!c.codes.contains(&"joint_config"), "{:?}", c.codes);
    }

    // 反向：真字段（`CONFIG : '...'`）仍必须抓到，且理由要指出 082 不专属本条。
    let bad = ok_ls("RGXOK01").replace(
        "\tUF : 0, UT : 1,",
        "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
    );
    let c = compat(&bad, Some("RGXOK01"));
    assert_eq!(c.codes, vec!["joint_config"], "{:?}", c.reasons);
    assert!(c.reasons[0].contains("ASBN-082"), "{:?}", c.reasons);
}

/// 2026-12-08 第三轮实测（102 份真备份矩阵里 3 处「假接受」逐项做受控实验）新增的三条规则。
mod third_round_rules {
    use super::*;

    #[test]
    fn 空位置块被拒() {
        // 实测：`P[2]{ GP1: };` ⇒ ASBN-082 Syntax error in position data（R3EMPTY1）
        let mut ls = ok_ls("R3EMPTY1");
        let start = ls.find("P[1]{").expect("有 P[1]");
        let end = ls[start..].find("};").expect("有块尾") + start + 2;
        ls.replace_range(start..end, "P[1]{\r\n   GP1:\r\n};");
        let c = compat(&ls, Some("R3EMPTY1"));
        assert!(!c.loadable, "空位置块必须判装不进：{:?}", c.reasons);
        assert!(c.codes.contains(&"empty_position_block"), "{:?}", c.codes);
    }

    #[test]
    fn end_带参数被拒() {
        // 实测：`END(0) ;` ⇒ ASBN-009 line 27 col 12 + ASBN-092 Undefined instruction（R3ENDA01）
        let mut ls = ok_ls("R3ENDA01");
        ls = ls.replace(
            "   1:  J P[1] 100% FINE    ;",
            "   1:  J P[1] 100% FINE    ;\r\n   2:  END(0) ;",
        );
        let c = compat(&ls, Some("R3ENDA01"));
        assert!(!c.loadable, "END 带参数必须判装不进：{:?}", c.reasons);
        assert!(c.codes.contains(&"end_with_args"), "{:?}", c.codes);
    }

    #[test]
    fn pos_段里的注释行被拒() {
        // 实测：/POS 里放 `!comment` ⇒ ASBN-009 line 28 col 2 + ASBN-082（R3CMT01）
        let mut ls = ok_ls("R3CMT01");
        ls = ls.replace("/POS\r\n", "/POS\r\n!comment\r\n");
        let c = compat(&ls, Some("R3CMT01"));
        assert!(!c.loadable, "/POS 里的注释行必须判装不进：{:?}", c.reasons);
        assert!(c.codes.contains(&"pos_section_comment"), "{:?}", c.codes);
    }

    #[test]
    fn 基线程序仍然可装载_不被新规则误伤() {
        let c = compat(&ok_ls("RGXOK01"), Some("RGXOK01"));
        assert!(c.loadable, "基线不该被新规则误伤：{:?}", c.reasons);
        assert!(c.codes.is_empty(), "{:?}", c.codes);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 规则引擎**变异测试**（mutation test）：向判据引擎植入**已知错误**，验它抓得住。
//
// 为什么要有这一组：99 份真语料矩阵只证明「引擎对真实文件的判定与 RG 一致」，
// 不证明「某条规则的判定或错因码写对了」—— 规则本身写坏了，矩阵不会红。
// 做法：拿一份**能通过**的合法合成 `.ls` 当基线，**只改一处**让它违反某条规则，
// 然后三条一起断言：
//   ① 变异体的 `codes[]` 里**出现**该规则对应的码；
//   ② 同一份基线（未改）`codes[]` 为空且判可装载（否则变异体的红说明不了规则在起作用）；
//   ③ 变异体的 `codes[]` **只有**这一个码（防误归因：只改一处不许带出别的码）。
// 规则编号对应 `docs/rg-accept-rules.md` §1 的规则 1–13。
// ─────────────────────────────────────────────────────────────────────────────
// ─────────────────────────────────────────────────────────────────────────────
// 2026-12-12 真机探针（`tests/fixtures/rg_accept/`）
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn 真机探针五种构造的判定与_rg_回执一致() {
    // 这些夹具是 **2026-12-12 实际投给** `M4_R558_TEST` 装载器的字节副本
    // （ASBN 回执见 docs/rg-accept-rules.md §1.6；夹具字节不许改）：M3/M4 当时是假接受，
    // 必须判成拒收；M1/M2 当时就被现有规则抓住，原有错因码保留。M5/M6 是规则 13 的夹具
    // （同一份基线，分别只去掉 LBL / JMP 的尾部分号；实测回执见 §1.7）。
    //
    // **2026-12-22 从严规则（对齐 roboguide-mcp `ls_lint` / ktrans）**：所有夹具的 `/PROG`
    // 名（`FA_CTRL`、`FA_M1`…`FA_M6`）都含下划线 ⇒ 一律先新增稳定错因码
    // `prog_name_underscore`（顺序在 prog_file_mismatch 之后、其余错因之前）。注意 V9.40179
    // 的 FA_CTRL 旧装载回执曾接受下划线程序名，这里不伪称与旧回执完全等价；旧回执证据仍
    // 保留在 docs/rg-accept-rules.md。
    let cases: [(&str, bool, &[&str]); 7] = [
        ("FA_CTRL.LS", false, &["prog_name_underscore"]),
        ("FA_M1.LS", false, &["prog_name_underscore", "joint_config"]),
        (
            "FA_M2.LS",
            false,
            &["prog_name_underscore", "empty_position_block"],
        ),
        (
            "FA_M3.LS",
            false,
            &["prog_name_underscore", "pos_section_missing"],
        ),
        (
            "FA_M4.LS",
            false,
            &["prog_name_underscore", "mn_line_without_number"],
        ),
        (
            "FA_M5.LS",
            false,
            &["prog_name_underscore", "lbl_jmp_without_semicolon"],
        ),
        (
            "FA_M6.LS",
            false,
            &["prog_name_underscore", "lbl_jmp_without_semicolon"],
        ),
    ];
    for (name, loadable, want) in cases {
        let path = fixture("rg_accept").join(name);
        let bytes =
            std::fs::read(&path).unwrap_or_else(|e| panic!("读不到探针 {}: {e}", path.display()));
        let stem = path
            .file_stem()
            .expect("probe stem")
            .to_string_lossy()
            .into_owned();
        let c = rgx_fmt::emit::rg_compat_bytes_named(&bytes, Some(&stem));
        assert_eq!(c.loadable, loadable, "{name}: reasons={:?}", c.reasons);
        assert_eq!(c.codes, want, "{name}: reasons={:?}", c.reasons);
    }
}

#[test]
fn mn里的空行与注释行不算语句行_不误报() {
    // 规则 12 只要求「语句行」带行号：空行与 `!` / `//` 注释行不是语句行。
    let base = ok_ls("RGXOK01");
    let noisy = base.replace(
        "   1:  J P[1] 100% FINE    ;\r\n",
        "   1:  J P[1] 100% FINE    ;\r\n\r\n! note\r\n// note\r\n! JMP LBL[1] 无分号\r\n",
    );
    assert_ne!(noisy, base, "插入没生效");
    let c = compat(&noisy, Some("RGXOK01"));
    assert!(
        c.loadable,
        "空行/注释行不得被当成「缺行号」或 LBL/JMP 缺分号：{:?}",
        c.reasons
    );
}

#[test]
fn lbl与jmp缺尾部分号被拒_补分号后可装载() {
    // 规则 13（2026-12-12 真机：`emit ls --loop` 首投被拒，`COPY FILE` 回
    // `Error occurred during load`、程序未注册；补 `;` 后一次通过）。
    // 真实控制器程序 `PLOOP.LS`：`   1:  LBL[1] ;` / `   3:  JMP LBL[1] ;`。
    let loop_body = |lbl: &str, jmp: &str| {
        ok_ls("RGXLP01").replace(
            "   1:  J P[1] 100% FINE    ;\r\n",
            &format!("   1:  {lbl}\r\n   2:  J P[1] 100% FINE    ;\r\n   3:  {jmp}\r\n"),
        )
    };

    // 正控：真实形态必须可装载。
    let c = compat(&loop_body("LBL[1] ;", "JMP LBL[1] ;"), Some("RGXLP01"));
    assert!(c.loadable, "带分号的 LBL/JMP 必须可装载：{:?}", c.reasons);
    assert!(c.codes.is_empty(), "{:?}", c.codes);

    // LBL 缺分号：只报这一个码（防误归因）。
    let c = compat(&loop_body("LBL[1]", "JMP LBL[1] ;"), Some("RGXLP01"));
    assert!(!c.loadable, "LBL 缺分号必须判装不进：{:?}", c.reasons);
    assert_eq!(
        c.codes,
        vec!["lbl_jmp_without_semicolon"],
        "{:?}",
        c.reasons
    );

    // JMP 缺分号：同样单码。
    let c = compat(&loop_body("LBL[1] ;", "JMP LBL[1]"), Some("RGXLP01"));
    assert!(!c.loadable, "JMP 缺分号必须判装不进：{:?}", c.reasons);
    assert_eq!(
        c.codes,
        vec!["lbl_jmp_without_semicolon"],
        "{:?}",
        c.reasons
    );
}

mod mutation_matrix {
    use super::*;

    /// 一条规则的单点变异：合法基线 → 只改一处 → 期望错因码。
    struct Mutation {
        /// 规则编号（`docs/rg-accept-rules.md` §1）。
        rule: &'static str,
        /// 变异动作（一句话，给对照表用）。
        action: &'static str,
        /// 该规则对应的错因码。
        code: &'static str,
        base: String,
        base_stem: Option<&'static str>,
        mutated: String,
        mutated_stem: Option<&'static str>,
    }

    /// 替换必须真的命中：锚点不存在或没改变字节就 panic（防「变异悄悄没生效」）。
    fn must_replace(text: &str, from: &str, to: &str) -> String {
        assert!(text.contains(from), "变异锚点不在基线里：{from:?}");
        let out = text.replace(from, to);
        assert_ne!(out, text, "替换没改变任何字节：{from:?}");
        out
    }

    /// 删掉一段必须真的命中。
    fn must_remove(text: &str, gone: &str) -> String {
        assert!(text.contains(gone), "变异锚点不在基线里：{gone:?}");
        let out = text.replace(gone, "");
        assert_ne!(out, text, "删除没改变任何字节：{gone:?}");
        out
    }

    /// 规则 1–6、8–10 的基线：关节块正样本（实测形态，全 CRLF）。
    fn joint_base() -> String {
        ok_ls("RGXOK01")
    }

    /// 规则 7 的基线：笛卡尔块**带** CONFIG（实测形态）。
    fn cartesian_base() -> String {
        cartesian_variant(true)
    }

    /// 规则 1–13 各一例单点变异（顺序与 §1 的规则编号一致）。
    fn mutations() -> Vec<Mutation> {
        let base = joint_base();
        // 规则 8：把块里的六个 J 坐标全删掉（`P[1]{ GP1: UF.. };` 空块）。
        let empty_block: String = base
            .split("\r\n")
            .filter(|l| {
                let t = l.trim();
                !(t.starts_with('J') && t.contains('='))
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        assert_ne!(empty_block, base, "规则 8 的变异没改变任何字节");

        vec![
            Mutation {
                rule: "规则 1",
                action: "把第一处 CRLF 换成裸 LF（其余字节不动）",
                code: "bare_lf",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: base.replacen("\r\n", "\n", 1),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 2",
                action: "字节不动，只把文件名 RGXOK01 改成 RGXM11",
                code: "prog_file_mismatch",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: base.clone(),
                mutated_stem: Some("RGXM11"),
            },
            Mutation {
                rule: "规则 3",
                action: "删掉 /ATTR 的 CONTROL_CODE 整行",
                code: "attr_incomplete",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: must_remove(&base, "CONTROL_CODE\t= 00000000 00000000;\r\n"),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 4",
                action: "把 J2 并到 J1 那一行（一行两个 J）",
                code: "joint_multi_per_line",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: must_replace(
                    &base,
                    "\tJ1 =     -3.151 deg,\r\n\tJ2 =     -3.369 deg,",
                    "\tJ1 =     -3.151 deg,  J2 =     -3.369 deg,",
                ),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 5",
                action: "给关节位置块加一行 CONFIG 字段",
                code: "joint_config",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: must_replace(
                    &base,
                    "\tUF : 0, UT : 1,",
                    "\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',",
                ),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 6",
                action: "把 /MN 的运动行 J P[1] 改成圆弧 C P[1] P[2]",
                code: "arc_c",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: must_replace(
                    &base,
                    "   1:  J P[1] 100% FINE    ;",
                    "   1:  C P[1] P[2] 100% FINE ;",
                ),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 7",
                action: "笛卡尔块只删掉 CONFIG 字段（其余坐标不动）",
                code: "cartesian_no_config",
                base: cartesian_base(),
                base_stem: Some("RGXOK01"),
                mutated: cartesian_variant(false),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 8",
                action: "删掉 P[1] 里全部 J 坐标（留空块）",
                code: "empty_position_block",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: empty_block,
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 9",
                action: "在 /MN 末尾加一行 END(0) ;",
                code: "end_with_args",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: must_replace(
                    &base,
                    "   1:  J P[1] 100% FINE    ;",
                    "   1:  J P[1] 100% FINE    ;\r\n   2:  END(0) ;",
                ),
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 10",
                action: "在 /POS 段头后面插一行 !comment",
                code: "pos_section_comment",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: {
                    let b = joint_base();
                    must_replace(&b, "/POS\r\n", "/POS\r\n!comment\r\n")
                },
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 11",
                action: "只删掉 /POS 段头一行（位置块原样跟在 /MN 后面）",
                code: "pos_section_missing",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: {
                    let b = joint_base();
                    must_remove(&b, "/POS\r\n")
                },
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 12",
                action: "在 /MN 里加一条不带 `n:` 行号的语句行",
                code: "mn_line_without_number",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: {
                    let b = joint_base();
                    must_replace(
                        &b,
                        "   1:  J P[1] 100% FINE    ;",
                        "   1:  J P[1] 100% FINE    ;\r\n   C P[1] P[2] 100% FINE ;",
                    )
                },
                mutated_stem: Some("RGXOK01"),
            },
            Mutation {
                rule: "规则 13",
                action: "在 /MN 里加一条缺尾部分号的 `LBL[1]` 语句行",
                code: "lbl_jmp_without_semicolon",
                base: base.clone(),
                base_stem: Some("RGXOK01"),
                mutated: {
                    let b = joint_base();
                    must_replace(
                        &b,
                        "   1:  J P[1] 100% FINE    ;",
                        "   1:  J P[1] 100% FINE    ;\r\n   2:  LBL[1]",
                    )
                },
                mutated_stem: Some("RGXOK01"),
            },
        ]
    }

    /// 对一条变异做三条断言（①码出现 ②基线干净 ③不出现无关码）。
    fn check(m: &Mutation) {
        // ② 基线必须干净：否则变异体的红说明不了「是这条规则在起作用」。
        let b = compat(&m.base, m.base_stem);
        assert!(b.loadable, "{}：基线必须判可装载：{:?}", m.rule, b.reasons);
        assert!(
            b.codes.is_empty(),
            "{}：基线不许带错因码：{:?}",
            m.rule,
            b.codes
        );
        assert!(
            b.reasons.is_empty(),
            "{}：基线不许带 warn：{:?}",
            m.rule,
            b.reasons
        );
        assert!(
            m.mutated != m.base || m.mutated_stem != m.base_stem,
            "{}：变异体与基线完全相同，变异没生效",
            m.rule
        );

        // ① 变异体必须判装不进，且带上该规则对应的码。
        let c = compat(&m.mutated, m.mutated_stem);
        assert!(
            !c.loadable,
            "{}：变异体必须判装不进：{:?}",
            m.rule, c.reasons
        );
        assert!(
            c.codes.contains(&m.code),
            "{}（{}）：{} 必须出现在 codes 里：codes={:?} reasons={:?}",
            m.rule,
            m.action,
            m.code,
            c.codes,
            c.reasons
        );

        // ③ 只许报这一个码（防误归因）+ 码与原因同序同长。
        assert_eq!(
            c.codes,
            vec![m.code],
            "{}（{}）：只许报 {}，实际 codes={:?} reasons={:?}",
            m.rule,
            m.action,
            m.code,
            c.codes,
            c.reasons
        );
        assert_eq!(c.codes.len(), c.reasons.len(), "码与原因必须同序同长");
    }

    fn case(i: usize) -> Mutation {
        mutations().swap_remove(i)
    }

    #[test]
    fn 规则1_全文_crlf_单点变异被抓住() {
        check(&case(0));
    }

    #[test]
    fn 规则2_prog名等于文件名_单点变异被抓住() {
        check(&case(1));
    }

    #[test]
    fn 规则3_attr头字段齐全_单点变异被抓住() {
        check(&case(2));
    }

    #[test]
    fn 规则4_每个j独占一行_单点变异被抓住() {
        check(&case(3));
    }

    #[test]
    fn 规则5_关节块不带config_单点变异被抓住() {
        check(&case(4));
    }

    #[test]
    fn 规则6_圆弧被拒_单点变异被抓住() {
        check(&case(5));
    }

    #[test]
    fn 规则7_笛卡尔块带config_单点变异被抓住() {
        check(&case(6));
    }

    #[test]
    fn 规则8_位置块必须有坐标_单点变异被抓住() {
        check(&case(7));
    }

    #[test]
    fn 规则9_end不带参数_单点变异被抓住() {
        check(&case(8));
    }

    #[test]
    fn 规则10_pos段不许注释_单点变异被抓住() {
        check(&case(9));
    }

    #[test]
    fn 规则11_pos段头必填_单点变异被抓住() {
        check(&case(10));
    }

    #[test]
    fn 规则12_mn语句行必须带行号_单点变异被抓住() {
        check(&case(11));
    }

    #[test]
    fn 规则13_lbl_jmp必须带尾部分号_单点变异被抓住() {
        check(&case(12));
    }

    /// 汇总门：规则 1–13 每条都有 1 例、码两两不同、且全部过三条断言。
    #[test]
    fn 十三条规则各有一例单点变异且断言到具体码() {
        let all = mutations();
        assert_eq!(all.len(), 13, "规则 1–13 各要有 1 例单点变异");

        let mut rules: Vec<&str> = all.iter().map(|m| m.rule).collect();
        rules.sort_unstable();
        rules.dedup();
        assert_eq!(rules.len(), 13, "13 例必须覆盖 13 条不同的规则：{rules:?}");

        let mut codes: Vec<&str> = all.iter().map(|m| m.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 13, "13 条规则要各自断言到具体的码：{codes:?}");

        for m in &all {
            check(m);
        }
    }
}
