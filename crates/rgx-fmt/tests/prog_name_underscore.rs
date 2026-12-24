//! `/PROG` 名含下划线的兼容判定回归（#275：下划线不是拒收依据）。
//!
//! 真机回执：`docs/rg-accept-rules.md` §1.6 的 `FA_CTRL`（`/PROG FA_CTRL`，名字含下划线）
//! 在 V9.40179 装载器上是 **registered（接受）**；ktrans V9.40 也接受中间带下划线的名字
//! （`PROGRAM my_prog` 编译成功）。因此 `rg_compat_bytes_named` / `rg_compat_bytes` 对
//! 含下划线的 `/PROG` 名必须判 `loadable=true, codes=[]`，不再产生 `prog_name_underscore`。
//! 文件名匹配规则照旧：只看 `/PROG` 名与文件名 stem（大小写不敏感），不检查文件名下划线。
//!
//! #276 生成期 `check_program_name` 同步改正：中间下划线接受、首字符 `_`/数字拒绝；
//! 长度 ≤12 标待实测/团队约定，必含数字标团队防御约定（保行为、改文案）。

use rgx_fmt::emit::{
    ProgramNameIssue, ProgramNamePolicy, RgCompat, check_program_name,
    check_program_name_with_policy, classify_program_name, classify_program_name_with_policy,
    rg_compat_bytes, rg_compat_bytes_named,
};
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
fn 下划线程序名与文件名一致_接受且零码() {
    let ls = ok_ls("RGX_SYNTH");

    // 带文件名、且名字与 stem 完全一致 ⇒ 接受（不再因下划线拒收）。
    let c = named(&ls, Some("RGX_SYNTH"));
    assert!(c.loadable, "含下划线但其余合法应判可装载：{:?}", c.reasons);
    assert!(c.codes.is_empty(), "不该出现任何错因码：{:?}", c.codes);
    assert!(c.reasons.is_empty(), "不该出现任何原因：{:?}", c.reasons);
    assert_paired(&c, "一致 stem");
    assert!(
        !c.reasons.join(" ").contains("下划线"),
        "不能把下划线写成拒收原因：{:?}",
        c.reasons
    );

    // 文件名大小写不敏感规则仍成立：小写 stem 同样接受。
    let lower_stem = named(&ls, Some("rgx_synth"));
    assert!(lower_stem.loadable, "{:?}", lower_stem.reasons);
    assert!(lower_stem.codes.is_empty(), "{:?}", lower_stem.codes);

    // 旧入口 `rg_compat_bytes`（没有文件名）同样接受。
    let old = rg_compat_bytes(ls.as_bytes());
    assert!(old.loadable, "旧入口也应接受下划线名：{:?}", old.reasons);
    assert!(old.codes.is_empty(), "{:?}", old.reasons);
    assert_paired(&old, "旧入口");

    // 显式 None 与旧入口同义。
    let none = named(&ls, None);
    assert!(none.loadable, "{:?}", none.reasons);
    assert!(none.codes.is_empty(), "{:?}", none.codes);
    assert_paired(&none, "named None");
}

#[test]
fn 下划线加文件名错配_只报_prog_file_mismatch() {
    // `/PROG RGX_SYNTH` 但 stem 是 RGXOK01 ⇒ 只报文件名错配，不再附带下划线码。
    let ls = ok_ls("RGX_SYNTH");
    let c = named(&ls, Some("RGXOK01"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["prog_file_mismatch"],
        "只许报 prog_file_mismatch（下划线不是拒收理由）：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+错配");
    let r = c.reasons[0].as_str();
    assert!(r.contains("RGX_SYNTH") && r.contains("RGXOK01"), "{r}");
    assert!(!r.contains("下划线"), "错配原因不应提下划线：{r}");
}

#[test]
fn 文件名带下划线但程序名干净时只报错配() {
    let ls = ok_ls("RGXOK01");
    let c = named(&ls, Some("RGX_BAD01"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["prog_file_mismatch"],
        "下划线检查只看 /PROG 名，文件名带下划线不误报：{:?}",
        c.reasons
    );
    assert_paired(&c, "文件名下划线");
    assert!(
        !c.reasons.join(" ").contains("下划线"),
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
    // 删掉整个 /PROG 行：带文件名 ⇒ 既有 prog_file_mismatch；不能冒出下划线码。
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

    // 空程序名：带文件名 ⇒ 既有 prog_file_mismatch（缺/空名字），不是下划线。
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
fn 多重失败隔离_下划线名加裸_lf_或_ut_zero_只报真实错因且同长() {
    // 下划线名 + 第一处裸 LF：规则 ① 在前，且没有下划线码。
    let bare_lf = ok_ls("RGX_SYNTH").replacen("\r\n", "\n", 1);
    let c = named(&bare_lf, Some("RGX_SYNTH"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["bare_lf"],
        "只报 bare_lf（下划线不是拒收码）：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+裸 LF");

    // 下划线名 + UT : 0：只报 ut_zero。
    let ut_zero = ok_ls("RGX_SYNTH").replace("UT : 1", "UT : 0");
    assert_ne!(ut_zero, ok_ls("RGX_SYNTH"), "UT 变异没生效");
    let c = named(&ut_zero, Some("RGX_SYNTH"));
    assert!(!c.loadable);
    assert_eq!(
        c.codes,
        vec!["ut_zero"],
        "只报 ut_zero（下划线不是拒收码）：{:?}",
        c.reasons
    );
    assert_paired(&c, "下划线+ut_zero");
}

#[test]
fn 仓内夹具_program_synth_仍可解析且下划线名不再拒收() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/program_synth.ls");
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("读不到 {}: {e}", path.display()));
    // 解析行为不受兼容规则影响（夹具本身含 `/PROG RGX_SYNTH`，不得改夹具）。
    let parsed = LsFile::parse_bytes(&bytes);
    assert!(
        parsed.is_ok(),
        "program_synth.ls 仍应可解析，不因兼容判定改动 parse：{:?}",
        parsed.err()
    );
    // 兼容判定只看真实规则：不许再出现 `prog_name_underscore` / 下划线拒收原因。
    let c = rg_compat_bytes(&bytes);
    assert!(
        !c.codes.contains(&"prog_name_underscore"),
        "fixture 含 /PROG RGX_SYNTH 不应带下划线码：{:?}",
        c.codes
    );
    assert!(
        !c.reasons.join(" ").contains("下划线"),
        "fixture 的原因不应提下划线：{:?}",
        c.reasons
    );
    assert_paired(&c, "program_synth.ls");
}

#[test]
fn check_program_name_接受中间下划线并拒首字符非法与无数字() {
    // 正控：真实产线形态（KTRANS V9.40 `PROGRAM my_prog` exit 0；ROBOGUIDE `FA_CTRL`）。
    for good in [
        "R01_SWH_XX",
        "RGX_SYNTH01",
        "my_prog1",
        "A_B01",
        "RGXDEMO01",
    ] {
        assert!(
            check_program_name(good).is_ok(),
            "{good:?} 应当通过（中间下划线不是拒收依据）"
        );
    }
    // 负控：首字符 `_`、首字符数字、非法符号、空名、超 12、缺数字。
    for bad in [
        "_prog1",
        "1prog",
        "R01-SWH01",
        "R01 SWH01",
        "",
        "RGXDEMOABCDE1",
        "RGXDEMO",
    ] {
        let err = check_program_name(bad).expect_err("应当拒绝");
        let text = err.to_string();
        assert!(
            !text.contains("Id expected"),
            "错误文案不许再引用已证伪的 Id expected：{text}"
        );
    }
    let leading = check_program_name("_prog1").unwrap_err().to_string();
    assert!(
        leading.contains("Character found is unexpected. Character: _"),
        "首字符下划线要带 ktrans 原文依据：{leading}"
    );
    let no_digit = check_program_name("RGXDEMO").unwrap_err().to_string();
    assert!(no_digit.contains("团队防御约定"), "{no_digit}");
    assert!(no_digit.contains("COPY OVERWRITE"), "{no_digit}");
    let too_long = check_program_name("RGXDEMOABCDE1").unwrap_err().to_string();
    assert!(too_long.contains("待实测"), "{too_long}");
    assert!(!too_long.contains("FANUC 规则"), "{too_long}");
}

#[test]
fn 分类记录_硬合法性负控仍拒且旧正控在硬合法性层仍收() {
    // 旧负控：真机证实的合法性仍硬拒（hard_errors 非空）。
    for bad in ["_prog1", "1prog", "my-prog", "my prog", "RGX程序1", ""] {
        let c = classify_program_name(bad);
        assert!(!c.is_legal(), "{bad:?} 必须不是硬合法：{c:?}");
        assert!(!c.hard_errors.is_empty(), "{bad:?} 必须有硬错：{c:?}");
        assert!(c.hard_errors.iter().all(ProgramNameIssue::is_hard));
        assert!(check_program_name(bad).is_err(), "{bad:?} 默认入口必须拒");
        assert!(
            check_program_name_with_policy(bad, &ProgramNamePolicy::hard_legality_only()).is_err(),
            "{bad:?} 硬错在任何策略下都不可放行"
        );
    }

    // 旧正控：硬合法性层仍收（ASCII、首字符字母、其余字母/数字/下划线）。
    // 注意默认策略保持现状：my_prog / FA_CTRL 缺数字，默认入口仍按团队约定拒；
    // RGXDEMO01 两层都过。硬合法性分类与可配置策略都能收这三者。
    for good in ["RGXDEMO01", "my_prog", "FA_CTRL"] {
        let c = classify_program_name(good);
        assert!(c.hard_errors.is_empty(), "{good:?} 硬合法性应通过：{c:?}");
        assert!(c.is_legal(), "{good:?}");
        let legal_only =
            classify_program_name_with_policy(good, &ProgramNamePolicy::hard_legality_only());
        assert!(legal_only.is_valid(), "{good:?} 硬合法性策略应通过");
        assert!(
            check_program_name_with_policy(good, &ProgramNamePolicy::hard_legality_only()).is_ok(),
            "{good:?} 硬合法性策略应通过"
        );
    }
    assert!(check_program_name("RGXDEMO01").is_ok());
    // 默认不放宽：缺数字仍拒（与 #276 后的现状一致）。
    for no_digit in ["my_prog", "FA_CTRL"] {
        let c = classify_program_name(no_digit);
        assert!(
            c.team_warnings.iter().any(|i| i.code() == "missing_digit"),
            "{no_digit:?} 应命中团队约定缺数字：{c:?}"
        );
        assert!(
            check_program_name(no_digit).is_err(),
            "{no_digit:?} 默认仍拒"
        );
    }
}

#[test]
fn 真实产线名样本分类_拒收只来自团队约定而非硬合法性() {
    // 真实产线样本（docs/rg-accept-rules.md §1.8）：名字含下划线（真机已证实合法）
    // 且不含数字。分类记录：hard_errors=[]，team_warnings 只有 missing_digit。
    // 这解释了 89.5% 的旧版拒收：旧版把中间下划线当硬拒、又叠加团队约定；
    // 按新分层，这类拒收只由「必须含数字」等团队约定造成，不是控制器合法性。
    let samples = [
        ("CAP_PRESSURE", 12usize),
        ("TIMER_START", 11),
        ("MOVE_HOME", 9),
    ];
    for (name, len) in samples {
        assert_eq!(name.chars().count(), len, "{name}");
        let c = classify_program_name(name);
        assert!(
            c.hard_errors.is_empty(),
            "{name:?} 硬合法性必须通过（含中间下划线是合法的）：{c:?}"
        );
        assert_eq!(
            c.team_warnings
                .iter()
                .map(ProgramNameIssue::code)
                .collect::<Vec<_>>(),
            vec!["missing_digit"],
            "{name:?} 只应命中团队约定缺数字（长度 {len} ≤12）：{c:?}"
        );
        assert!(!c.is_valid(), "{name:?} 默认策略仍拒（保持现状）");
        assert!(check_program_name(name).is_err(), "{name:?}");
        let legal_only =
            classify_program_name_with_policy(name, &ProgramNamePolicy::hard_legality_only());
        assert!(legal_only.is_valid(), "{name:?} 硬合法性策略应通过");
        // 加载器面（/PROG 名 == 文件名 stem）一直收这些名字，不因数字拒收。
        let ls = ok_ls(name);
        let compat = named(&ls, Some(name));
        assert!(
            compat.loadable && compat.codes.is_empty(),
            "{name:?} 装载器应接受：{:?}",
            compat.reasons
        );
    }
}
