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
