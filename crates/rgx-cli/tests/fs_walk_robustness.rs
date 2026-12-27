//! 目录遍历健壮性回归：`scan` 与 `fmt roundtrip` 遇到 symlink 环/不可读目录时
//! 不得死循环/OOM，也不得静默跳过假绿。
//!
//! 用真实二进制子进程 + 临时目录；环/权限用例只在 unix 上跑（Windows 权限模型不同）。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "rgx-walk-robustness-{}-{}-{}",
            std::process::id(),
            n,
            tag
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("建临时目录");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn s(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .output()
        .expect("rgx 子进程必须能启动");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn parse_json(stdout: &str, stderr: &str, ctx: &str) -> serde_json::Value {
    serde_json::from_str(stdout).unwrap_or_else(|e| {
        panic!("{ctx}: stdout 必须是单个完整 JSON：{e}\nstdout={stdout}\nstderr={stderr}")
    })
}

#[cfg(unix)]
struct ModeGuard {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Drop for ModeGuard {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(self.mode));
    }
}

#[cfg(unix)]
fn lock_dir(dir: &Path) -> ModeGuard {
    use std::os::unix::fs::PermissionsExt;
    let original = std::fs::metadata(dir)
        .expect("metadata locked dir")
        .permissions()
        .mode();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).expect("chmod 000");
    ModeGuard {
        path: dir.to_path_buf(),
        mode: original,
    }
}

#[cfg(unix)]
#[test]
fn scan_dir_symlink_cycle_is_reported_with_note_not_infinite_loop() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("scan-cycle");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).expect("mkdir sub");
    // 子目录指回根目录 ⇒ 无 visited 的旧实现会无限展开/撑爆内存。
    symlink(dir.path(), sub.join("loop")).expect("symlink loop");

    let (code, out, err) = run(&["scan", &dir.s(), "--json"]);
    assert!(
        !err.contains("panicked at") && !err.contains("thread 'main' panicked"),
        "不应 panic：{err}"
    );
    assert_eq!(
        code, 0,
        "环只是跳过并记 note，干净文件仍 PASS：{out}\n{err}"
    );
    let v = parse_json(&out, &err, "scan cycle");
    assert_eq!(v["schema"], "rgx/scan/v0.1", "{v}");
    assert_eq!(v["verdict"], "PASS", "{v}");
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(0), "{v}");
    assert_eq!(v["summary"]["ls_files"], 1, "环不得把文件重复计数：{v}");
    let notes = v["notes"].as_array().expect("notes 数组");
    assert!(
        notes.iter().any(|n| n
            .as_str()
            .is_some_and(|s| s.contains("cyclic or duplicate directory") && s.contains("loop"))),
        "环必须显式写 note 且点名片名：{notes:?}\n{v}"
    );

    // 文本模式也显式打印 note，不静默。
    let (tcode, tout, terr) = run(&["scan", &dir.s()]);
    assert_eq!(tcode, 0, "{tout}\n{terr}");
    assert!(
        tout.contains("note:") && tout.contains("loop"),
        "文本模式缺环 note：\n{tout}"
    );
}

#[cfg(unix)]
#[test]
fn scan_dir_unreadable_subdir_is_fail_not_silent_green() {
    let dir = TempDir::new("scan-unreadable");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    let locked = dir.path().join("locked");
    std::fs::create_dir_all(&locked).expect("mkdir locked");
    let _guard = lock_dir(&locked);
    if std::fs::read_dir(&locked).is_ok() {
        eprintln!("skip: 当前权限可绕过 0o000（如 root）");
        return;
    }

    let (code, out, err) = run(&["scan", &dir.s(), "--json"]);
    assert!(
        !err.contains("panicked at") && !err.contains("thread 'main' panicked"),
        "不应 panic：{err}"
    );
    assert_eq!(code, 1, "不可读目录不得假绿 rc0：{out}\n{err}");
    let v = parse_json(&out, &err, "scan unreadable");
    assert_eq!(v["verdict"], "FAIL", "{v}");
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(v["summary"]["ls_files"], 1, "可读文件仍应扫描计数：{v}");
    let issues = v["issues"].as_array().expect("issues 数组");
    assert!(
        issues.iter().any(|i| i
            .as_str()
            .is_some_and(|s| s.contains("cannot read dir") && s.contains("locked"))),
        "不可读目录必须进 issues 并点名：{issues:?}\n{v}"
    );
    assert_eq!(
        v["summary"]["issues_count"].as_u64(),
        Some(issues.len() as u64),
        "{v}"
    );
}

#[cfg(unix)]
#[test]
fn fmt_roundtrip_symlink_cycle_is_reported_with_note_not_infinite_loop() {
    use std::os::unix::fs::symlink;
    let dir = TempDir::new("roundtrip-cycle");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).expect("mkdir sub");
    symlink(dir.path(), sub.join("loop")).expect("symlink loop");

    let (code, out, err) = run(&["fmt", "roundtrip", &dir.s()]);
    assert!(
        !err.contains("panicked at") && !err.contains("thread 'main' panicked"),
        "不应 panic：{err}"
    );
    assert_eq!(code, 0, "环跳过记 note，合法 .ls 仍 OK：{out}\n{err}");
    assert!(out.contains("ROUNDTRIP OK"), "{out}");
    assert!(out.contains("files=1"), "{out}");
    assert!(
        out.contains("note:")
            && out.contains("cyclic or duplicate directory")
            && out.contains("loop"),
        "文本输出缺环 note：\n{out}"
    );
}

#[cfg(unix)]
#[test]
fn fmt_roundtrip_unreadable_subdir_fails_not_silent_ok() {
    let dir = TempDir::new("roundtrip-unreadable");
    std::fs::copy(fixture("program_synth.ls"), dir.path().join("clean.ls")).expect("copy clean ls");
    let locked = dir.path().join("locked");
    std::fs::create_dir_all(&locked).expect("mkdir locked");
    let _guard = lock_dir(&locked);
    if std::fs::read_dir(&locked).is_ok() {
        eprintln!("skip: 当前权限可绕过 0o000（如 root）");
        return;
    }

    let (code, out, err) = run(&["fmt", "roundtrip", &dir.s()]);
    assert!(
        !err.contains("panicked at") && !err.contains("thread 'main' panicked"),
        "不应 panic：{err}"
    );
    assert_eq!(code, 1, "不可读目录不得假绿 rc0：{out}\n{err}");
    assert!(
        out.contains("FAIL") && out.contains("cannot read dir") && out.contains("locked"),
        "必须打印 FAIL 并点名不可读目录：\n{out}"
    );
    assert!(
        !out.contains("ROUNDTRIP OK"),
        "失败时不得输出 ROUNDTRIP OK：\n{out}"
    );
}
