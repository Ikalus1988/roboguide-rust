//! 畸形输入 0-panic 回归（32 份合成夹具，仓库数据政策：不含产线数据）。
//!
//! 目标：任何字节串喂给 `.ls` / `.tp` / `.sv` / `.va` 解析入口都只能返回
//! `Ok` 或 typed `Err`，**不得 panic / 越界 / 整数溢出**。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use rgx_fmt::error::{ParseError, ParseErrorKind};
use rgx_fmt::ls::LsFile;
use rgx_fmt::sv::SvFile;
use rgx_fmt::tp::TpFile;
use rgx_fmt::{split_ls_sections, va};

fn malformed_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/malformed")
}

fn fixtures() -> Vec<(String, Vec<u8>)> {
    let dir = malformed_dir();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("读不到 {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let bytes = std::fs::read(&p).unwrap_or_else(|e| panic!("读不到 {name}: {e}"));
            (name, bytes)
        })
        .collect()
}

#[test]
fn thirty_two_malformed_fixtures_exist() {
    let fx = fixtures();
    assert_eq!(
        fx.len(),
        32,
        "畸形夹具应为 32 份（防误删/漏放），实际 {}: {:?}",
        fx.len(),
        fx.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
}

/// 防漏交：`git ls-files` 必须正好 32 份（checkout 内文件齐全但被 .gitignore
/// 挡在提交外 = 别机/CI 必红；#83 实测 15/32）。断言名单与磁盘 32 份逐名一致。
#[test]
fn git_tracks_all_32_malformed_fixtures() {
    let out = std::process::Command::new("git")
        .current_dir(malformed_dir().join("../../.."))
        .args(["ls-files", "--", "tests/fixtures/malformed"])
        .output()
        .expect("run git ls-files");
    assert!(
        out.status.success(),
        "git ls-files 失败（需要 git checkout）: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut tracked: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| l.rsplit('/').next().map(str::to_string))
        .collect();
    tracked.sort();
    let mut disk: Vec<String> = fixtures().into_iter().map(|(n, _)| n).collect();
    disk.sort();
    assert_eq!(
        tracked.len(),
        32,
        "git ls-files 只跟踪了 {}/32 份畸形夹具（#83：.tp/.sv 被 .gitignore 挡住？）: {:?}",
        tracked.len(),
        tracked
    );
    assert_eq!(tracked, disk, "git 跟踪名单与磁盘夹具名单不一致");
}

#[test]
fn all_malformed_inputs_never_panic_any_parser() {
    for (name, bytes) in fixtures() {
        let res = catch_unwind(AssertUnwindSafe(|| {
            let _ = LsFile::parse_bytes(&bytes);
            let _ = TpFile::parse(&bytes);
            let _ = SvFile::parse(&bytes);
            let lossy = String::from_utf8_lossy(&bytes);
            let _ = va::parse_table_text(&lossy);
            let _ = va::parse_va_block(1, &lossy);
            let _ = split_ls_sections(&lossy);
            let _ = rgx_fmt::emit::rg_compat_bytes_named(&bytes, None);
        }));
        assert!(res.is_ok(), "fixture {name} 触发了 panic");
    }
}

#[test]
fn typed_parse_errors_are_classified() {
    let err: ParseError = LsFile::parse_bytes(b"not a program\n").expect_err("garbage must fail");
    assert_eq!(err.kind(), ParseErrorKind::NotRecognized);
    assert!(err.contains("/PROG"), "{err}");

    let err = TpFile::parse(&[0xff; 64]).expect_err("blank tp must fail");
    assert_eq!(err.kind(), ParseErrorKind::Other);
    assert!(err.contains("blank tp"), "{err}");

    let err = TpFile::parse(&[0x00, 0x00, 0x01]).expect_err("short tp must fail");
    assert!(
        matches!(
            err.kind(),
            ParseErrorKind::Truncated | ParseErrorKind::Other
        ),
        "短 .tp 应为截断类错误，实际 {:?}: {err}",
        err.kind()
    );

    let err = va::parse_table_text("Group: 1\nX: 1\n").expect_err("stray va must fail");
    assert_eq!(err.kind(), ParseErrorKind::Other);
    assert!(err.contains("PR[n]"), "{err}");
}
