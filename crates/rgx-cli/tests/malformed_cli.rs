//! CLI 层畸形输入回归：32 份畸形夹具喂给 CLI 命令不得 panic（退出码可以是
//! 正常的 0/1/2，但 stderr 不得出现 Rust panic 信息）。

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/malformed");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("读不到 {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    assert_eq!(paths.len(), 32, "畸形夹具应为 32 份");
    paths
}

fn run(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("spawn rgx");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn cli_never_panics_on_any_malformed_fixture() {
    for path in fixtures() {
        let p = path.to_string_lossy().into_owned();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        let (code, _out, err) = run(&["scan", &p]);
        assert!(code.is_some(), "{name}: scan 被信号终止");
        assert!(!err.contains("panicked"), "{name}: scan 出现 panic:\n{err}");

        let (code, _out, err) = run(&["fmt", "roundtrip", &p]);
        assert!(code.is_some(), "{name}: fmt roundtrip 被信号终止");
        assert!(
            !err.contains("panicked"),
            "{name}: fmt roundtrip 出现 panic:\n{err}"
        );

        let (code, _out, err) = run(&["compat", "ls", &p, "--json"]);
        assert!(code.is_some(), "{name}: compat ls 被信号终止");
        assert!(
            !err.contains("panicked"),
            "{name}: compat ls 出现 panic:\n{err}"
        );
    }
}
