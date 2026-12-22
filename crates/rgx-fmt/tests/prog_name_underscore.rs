//! `/PROG` 名含下划线的兼容判定回归（对齐 roboguide-mcp `rg_core/ls_lint.py`）。
//!
//! 2026-12-22 跨仓契约：`ktrans` 对含下划线的 TP 程序名报 `Id expected.`；
//! 即使 `/PROG` 名与文件名 stem 完全一致（如 `RGX_SYNTH` / `RGX_SYNTH.LS`），
//! 装载器兼容判定也必须拒收，错因码固定为 `prog_name_underscore`。
//! 下划线判定只看 `/PROG` 名，不看文件名；顺序固定：先规则 ② 文件名匹配，再下划线。

use rgx_fmt::emit::{RgCompat, rg_compat_bytes, rg_compat_bytes_named};
use rgx_fmt::ls::LsFile;

/// 一份只含合法形态的 CRLF `.ls` 基线（完整 `/ATTR`、`/MN` 行号、`/POS` 齐、无弧）。
/// 与 `crates/rgx-cli/tests/rg_compat.rs` 的 `ok_ls` 同款，逐项改坏能隔离单一问题。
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

fn named(text: &str, stem: Option<&str>) -> RgCompat {
    rg_compat_bytes_named(text.as_bytes(), stem)
}

fn assert_paired(c: &RgCompat, ctx: &str) {
    assert_eq!(
        c.codes.len(),
        c.reasons.len(),
        "{ctx}: 码与原因必须同序同长：codes={:?} reasons={:?}",
        c.codes,
        c.reasons
    );
}

#[test]
fn 正控_无下划线程序名仍可装载() {
    let ls = ok_ls("RGXOK01");
    let c = named(&ls, Some("RGXOK01"));
    assert!(c.loadable, "正控必须可装载：{:?}", c.reasons);
    assert!(c.codes.is_empty(), "正控无错因码：{:?}", c.codes);
    assert!(c.reasons.is_empty(), "正控无原因：{:?}", c.reasons);
    assert_paired(&c, "正控");

    // 旧入口（不知道文件名）对无下划线程序名也要保持可装载。
    let old = rg_compat_bytes(ls.as_bytes());
    assert!(old.loadable, "旧入口正控必须可装载：{:?}", old.reasons);
    assert!(old.codes.is_empty(), "{:?}", old.codes);
}

#[test]
fn 下划线程序名与文件名一致也拒收_exact码() {
    let ls = ok_ls("RGX_SYNTH");

    // 带文件名、且名字与 stem 完全一致 ⇒ 仍必须拒收，且只报下划线这一个码。
    let c = named(&ls, Some("RGX_SYNTH"));
    assert!(!c.loadable, "含下划线即使与文件名一致也必须判装不进");
    assert_eq!(
        c.codes,
        vec!["prog_name_underscore"],
        "只许报 prog_name_underscore（不许被旧 prog_file_mismatch 假绿）：{:?}",
        c.reasons
    );
    assert_paired(&c, "一致 stem");
    let r = c.reasons.join(" ");
    assert!(
        r.contains("下划线") && r.contains("Id expected"),
        "原因必须写明下划线与 ktrans `Id expected.`：{r}"
    );
    assert!(r.contains("RGX_SYNTH"), "原因应点名程序名：{r}");

    // 文件名大小写不敏感规则仍成立：小写 stem 匹配后仍按下划线下拒。
    let lower_stem = named(&ls, Some("rgx_synth"));
    assert!(!lower_stem.loadable);
    assert_eq!(lower_stem.codes, vec!["prog_name_underscore"]);

    // 旧入口 `rg_compat_bytes`（没有文件名）也必须拒绝下划线。
    let old = rg_compat_bytes(ls.as_bytes());
    assert!(!old.loadable, "旧入口也必须拒收下划线：{:?}", old.reasons);
    assert_eq!(old.codes, vec!["prog_name_underscore"], "{:?}", old.reasons);
    assert_paired(&old, "旧入口");
    let old_reason = old.reasons.join(" ");
    assert!(
        old_reason.contains("下划线") && old_reason.contains("Id expected"),
        "{old_reason}"
    );

    // 显式 None 与旧入口同义。
    let none = named(&ls, None);
    assert!(!none.loadable);
    assert_eq!(none.codes, vec!["prog_name_underscore"]);
    assert_paired(&none, "named None");
}

#[test]
fn 下划线加文件名错配_两个码都在且顺序固定() {
    // `/PROG RGX_SYNTH` 但 stem 是 RGXOK01 ⇒ 先规则 ② mismatch，再下划线。
    let ls = ok_ls("RGX_SYNTH");
    let c = named(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["prog_file_mismatch", "prog_name_underscore"],
        "两个错因都要在且顺序固定（先文件名匹配后下划线）：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+错配");
    let r = c.reasons[0].as_str();
    assert!(r.contains("RGX_SYNTH") && r.contains("RGXOK01"), "{r}");
    let r = &c.reasons[1];
    assert!(r.contains("下划线") && r.contains("Id expected"), "{r}");
}

#[test]
fn 文件名带下划线但程序名干净时只报错配不误报下划线() {
    let ls = ok_ls("RGXOK01");
    let c = named(&ls, Some("RGX_BAD01"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["prog_file_mismatch"],
        "下划线检查只看 /PROG 名，文件名带下划线不误报 underscore：{:?}",
        c.reasons
    );
    assert_paired(&c, "文件名下划线");
    assert!(
        !c.reasons.join(" ").contains("Id expected"),
        "不许把文件名下划线当成程序名问题：{:?}",
        c.reasons
    );
}

#[test]
fn 旧入口对_demo_程序名行为不变() {
    let ls = ok_ls("DEMO");
    let old = rg_compat_bytes(ls.as_bytes());
    assert!(
        old.loadable,
        "DEMO 无下划线，旧入口应可装载：{:?}",
        old.reasons
    );
    assert!(old.codes.is_empty(), "{:?}", old.codes);

    let n = named(&ls, Some("DEMO"));
    assert!(n.loadable, "{:?}", n.reasons);
    assert!(n.codes.is_empty());
}

#[test]
fn 缺失或空_prog_名既有判定不变_不误报下划线() {
    // 删掉整个 /PROG 行：带文件名 ⇒ 既有 prog_file_mismatch；不能冒出 underscore。
    let missing = ok_ls("RGXOK01").replace("/PROG  RGXOK01\r\n", "");
    let c = named(&missing, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["prog_file_mismatch"], "{:?}", c.reasons);
    assert_paired(&c, "缺 /PROG");
    assert!(
        !c.reasons.join(" ").contains("下划线"),
        "缺失 /PROG 不是下划线问题：{:?}",
        c.reasons
    );
    // 旧入口不知道文件名 ⇒ 仍然不查「缺 /PROG」这一条。
    let old = rg_compat_bytes(missing.as_bytes());
    assert!(old.loadable, "旧入口缺 /PROG 语义保持：{:?}", old.reasons);
    assert!(old.codes.is_empty());

    // 空程序名：带文件名 ⇒ 既有 prog_file_mismatch（缺/空名字），不是 underscore。
    let empty = ok_ls("RGXOK01").replace("/PROG  RGXOK01", "/PROG  ");
    let c = named(&empty, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(c.codes, vec!["prog_file_mismatch"], "{:?}", c.reasons);
    assert_paired(&c, "空 /PROG 名");
    assert!(
        !c.reasons.join(" ").contains("下划线"),
        "空程序名不是下划线问题：{:?}",
        c.reasons
    );
    let old = rg_compat_bytes(empty.as_bytes());
    assert!(old.loadable, "{:?}", old.reasons);
    assert!(old.codes.is_empty());
}

#[test]
fn 多重失败隔离_下划线加裸_lf_或_ut_zero_两码都在且同长() {
    // 下划线 + 第一处裸 LF：规则 ① 在前、下划线在后。
    let bare_lf = ok_ls("RGX_SYNTH").replacen("\r\n", "\n", 1);
    let c = named(&bare_lf, Some("RGX_SYNTH"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["bare_lf", "prog_name_underscore"],
        "两个码都要在且顺序固定：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+裸 LF");

    // 下划线 + UT : 0：下划线在前、ut_zero 在后。
    let ut_zero = ok_ls("RGX_SYNTH").replace("UT : 1", "UT : 0");
    assert_ne!(ut_zero, ok_ls("RGX_SYNTH"), "UT 变异没生效");
    let c = named(&ut_zero, Some("RGX_SYNTH"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["prog_name_underscore", "ut_zero"],
        "两个码都要在且顺序固定：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+ut_zero");
}

#[test]
fn 仓内夹具_program_synth_仍可解析且新增下划线码不修改夹具() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/program_synth.ls");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()));
    // 解析行为不受新增兼容规则影响（夹具本身含 `/PROG RGX_SYNTH`，不得改夹具）。
    let parsed = LsFile::parse_bytes(&bytes);
    assert!(
        parsed.is_ok(),
        "program_synth.ls 仍应可解析，不因下划线规则改动 parse：{:?}",
        parsed.err()
    );
    // 兼容判定对其字节新增 `prog_name_underscore`。
    let c = rg_compat_bytes(&bytes);
    assert!(!c.loadable);
    assert!(
        c.codes.contains(&"prog_name_underscore"),
        "fixture 含 /PROG RGX_SYNTH 应带下划线码：{:?}",
        c.codes
    );
    assert_paired(&c, "program_synth.ls");
}
