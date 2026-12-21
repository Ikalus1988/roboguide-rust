//! T24 对抗用例：`ktrans` 超时不可表示时不得退化为「无超时」。
//!
//! 覆盖两类边界：
//! 1. 库入口 `invoke_with_timeout()` 在 spawn 前拒绝不可表示的 timeout
//!    （`u64::MAX` 毫秒/秒），返回可读 `SpawnFailed`（`degraded()` 仍为 false），
//!    不创建子进程；合法超时（1ms/100ms/5s/默认）语义不变；
//! 2. CLI `--timeout-ms 18446744073709551615` 在 discover/compile 之前
//!    usage 错 exit 2、stdout 无 JSON/结果摘要；0/非整数/负数仍 exit 2。

#![allow(dead_code)]

#[path = "../src/ktrans.rs"]
mod ktrans;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[cfg(unix)]
use ktrans::{KtransDiscovery, KtransLocation, KtransSource};
use ktrans::{KtransRun, KtransRunStatus};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "rgx-ktrans-bounds-{}-{tag}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(unix)]
fn write_executable_script(path: &Path, body: &str) {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create script parent");
    }
    // 同目录临时文件 write + sync + chmod + rename 原子发布，避免并发 fork 继承可写 fd
    // 触发瞬态 ETXTBSY。
    let seq = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
    let file_name = path
        .file_name()
        .expect("script path must have file name")
        .to_string_lossy();
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}-{seq}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .expect("create temp script");
    file.write_all(body.as_bytes()).expect("write temp script");
    file.sync_all().expect("sync temp script");
    let mut perms = file.metadata().expect("stat temp script").permissions();
    perms.set_mode(0o755);
    file.set_permissions(perms).expect("chmod temp script");
    drop(file);
    fs::rename(&tmp, path).expect("publish script atomically");
}

fn assert_timeout_too_large_message(message: &str, label: &str) {
    assert!(
        message.contains("timeout"),
        "{label}: message must mention timeout, got={message}"
    );
    assert!(
        message.contains("too large"),
        "{label}: message must mention too large, got={message}"
    );
    assert!(
        message.contains("timeout_ms"),
        "{label}: message must mention timeout_ms, got={message}"
    );
}

#[test]
fn library_rejects_unrepresentable_timeout_before_spawn() {
    // 缺失可执行文件也应先命中超时可表示性检查，而不是普通 spawn 失败。
    for (label, timeout) in [
        ("millis_u64_max", Duration::from_millis(u64::MAX)),
        ("secs_u64_max", Duration::from_secs(u64::MAX)),
    ] {
        let status = ktrans::invoke_with_timeout(
            Path::new("definitely-missing-ktrans"),
            &[OsString::from("arg")],
            None,
            timeout,
        );
        match status {
            KtransRunStatus::SpawnFailed { message } => {
                assert_timeout_too_large_message(&message, label);
                let run = KtransRun {
                    exe: Some(PathBuf::from("definitely-missing-ktrans")),
                    args: vec!["arg".to_string()],
                    status: KtransRunStatus::SpawnFailed {
                        message: message.clone(),
                    },
                };
                assert!(
                    !run.degraded(),
                    "{label}: SpawnFailed must not be marked degraded"
                );
                assert_eq!(run.to_json()["degraded"], false);
                assert_eq!(run.to_json()["kind"], "spawn_failed");
            }
            other => panic!("{label}: expected SpawnFailed, got {other:?}"),
        }
    }
}

#[cfg(unix)]
#[test]
fn library_unrepresentable_timeout_creates_no_child_process() {
    let root = TempDir::new("no-spawn");
    let script = root.path().join("ktrans-marker");
    write_executable_script(
        &script,
        "#!/bin/sh\nprintf spawned > spawned.marker\nexit 0\n",
    );
    let marker = root.path().join("spawned.marker");

    let started = Instant::now();
    let status = ktrans::invoke_with_timeout(
        &script,
        &[],
        Some(root.path()),
        Duration::from_millis(u64::MAX),
    );
    let elapsed = started.elapsed();
    match status {
        KtransRunStatus::SpawnFailed { message } => {
            assert_timeout_too_large_message(&message, "existing-script");
        }
        other => panic!("expected SpawnFailed without spawn, got {other:?}"),
    }
    assert!(
        !marker.exists(),
        "unrepresentable timeout must not spawn child (marker created)"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "unrepresentable timeout should fail promptly, elapsed={elapsed:?}"
    );

    // 经 compile_kl_with_discovery 走同一路径时：不得创建子进程、degraded 仍 false。
    let discovery = KtransDiscovery::Found(KtransLocation {
        path: script.clone(),
        source: KtransSource::EnvOverride,
    });
    let run = ktrans::compile_kl_with_discovery(
        &discovery,
        Path::new("demo.kl"),
        Some(root.path()),
        Duration::from_secs(u64::MAX),
    );
    assert_eq!(run.status.kind(), "spawn_failed");
    assert!(!run.degraded());
    assert!(
        !marker.exists(),
        "compile with unrepresentable timeout must not spawn child (marker created)"
    );
    match &run.status {
        KtransRunStatus::SpawnFailed { message } => {
            assert_timeout_too_large_message(message, "compile-discovery");
        }
        other => panic!("expected SpawnFailed, got {other:?}"),
    }
}

#[test]
fn library_legal_timeouts_keep_normal_success_and_timeout_semantics() {
    // 1ms 是合法可表示超时：缺失可执行文件走普通 spawn 失败，不被误判为 too large。
    let status = ktrans::invoke_with_timeout(
        Path::new("definitely-missing-ktrans-1ms"),
        &[],
        None,
        Duration::from_millis(1),
    );
    match status {
        KtransRunStatus::SpawnFailed { message } => {
            assert!(
                !message.contains("too large"),
                "1ms timeout must not be rejected as too large: {message}"
            );
            assert!(
                !message.contains("timeout_ms"),
                "1ms timeout must reach normal spawn failure: {message}"
            );
        }
        other => panic!("expected ordinary SpawnFailed for missing exe, got {other:?}"),
    }

    #[cfg(unix)]
    {
        use std::time::Instant;

        let root = TempDir::new("legal");
        let quick = root.path().join("ktrans-quick");
        write_executable_script(&quick, "#!/bin/sh\nprintf 'ok\\n'\nexit 0\n");
        match ktrans::invoke_with_timeout(&quick, &[], None, Duration::from_secs(5)) {
            KtransRunStatus::Success { code, stdout, .. } => {
                assert_eq!(code, Some(0));
                assert!(stdout.contains("ok"), "stdout={stdout}");
            }
            other => panic!("expected Success with 5s timeout, got {other:?}"),
        }

        let sleeper = root.path().join("ktrans-sleep");
        write_executable_script(&sleeper, "#!/bin/sh\nexec sleep 5\n");
        let started = Instant::now();
        let status = ktrans::invoke_with_timeout(&sleeper, &[], None, Duration::from_millis(100));
        let elapsed = started.elapsed();
        match status {
            KtransRunStatus::TimedOut { timeout_ms, .. } => assert_eq!(timeout_ms, 100),
            other => panic!("expected TimedOut with 100ms timeout, got {other:?}"),
        }
        assert!(
            elapsed < Duration::from_secs(2),
            "100ms timeout should return promptly, elapsed={elapsed:?}"
        );

        // 1ms 合法超时对长睡脚本也能正常超时回收（不 panic、不退化）。
        let started = Instant::now();
        let status = ktrans::invoke_with_timeout(&sleeper, &[], None, Duration::from_millis(1));
        let elapsed = started.elapsed();
        match status {
            KtransRunStatus::TimedOut { timeout_ms, .. } => assert_eq!(timeout_ms, 1),
            other => panic!("expected TimedOut with 1ms timeout, got {other:?}"),
        }
        assert!(
            elapsed < Duration::from_secs(2),
            "1ms timeout should return promptly, elapsed={elapsed:?}"
        );
    }
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

fn rgx_with_env(args: &[&str], ktrans_bin: &Path) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_rgx"))
        .args(args)
        .env("RGX_KTRANS_BIN", ktrans_bin)
        .output()
        .expect("rgx binary must run");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

#[test]
fn cli_rejects_unrepresentable_timeout_before_discovery_or_compile() {
    let root = TempDir::new("cli-huge");
    let missing = root.path().join("missing-ktrans");

    for extra in [&[][..], &["--json"][..]] {
        let mut args = vec![
            "ktrans",
            "compile",
            "demo.kl",
            "--timeout-ms",
            "18446744073709551615",
        ];
        args.extend_from_slice(extra);
        let run = rgx_with_env(&args, &missing);
        assert_eq!(
            run.code, 2,
            "huge timeout must be usage error exit2 (args={args:?}) stdout={:?} stderr={:?}",
            run.stdout, run.stderr
        );
        assert!(
            run.stderr.contains("--timeout-ms"),
            "stderr must mention --timeout-ms: {:?}",
            run.stderr
        );
        assert!(
            run.stderr.contains("too large"),
            "stderr must say too large: {:?}",
            run.stderr
        );
        assert!(
            run.stdout.trim().is_empty(),
            "stdout must not contain JSON/exe/status summary: {:?}",
            run.stdout
        );
        assert!(!run.stdout.contains("exe"));
        assert!(!run.stdout.contains("unavailable"));
    }

    #[cfg(unix)]
    {
        // 即使 RGX_KTRANS_BIN 指向存在的可执行假脚本，也必须在 discover/compile 前拒绝，
        // 脚本不得被 spawn（标记文件不存在）。
        let script = root.path().join("ktrans-marker");
        write_executable_script(
            &script,
            "#!/bin/sh\nprintf spawned > spawned.marker\nexit 0\n",
        );
        let marker = root.path().join("spawned.marker");
        let run = rgx_with_env(
            &[
                "ktrans",
                "compile",
                "demo.kl",
                "--timeout-ms",
                "18446744073709551615",
                "--json",
            ],
            &script,
        );
        assert_eq!(run.code, 2, "stderr={:?}", run.stderr);
        assert!(run.stdout.trim().is_empty(), "stdout={:?}", run.stdout);
        assert!(
            !marker.exists(),
            "huge timeout must not reach compile/spawn (marker created)"
        );
    }
}

#[test]
fn cli_legal_timeout_errors_and_degrade_paths_unchanged() {
    let root = TempDir::new("cli-legal");
    let missing = root.path().join("missing-ktrans");

    // 0 / 非整数 / 负数仍是原 usage 错 exit2、stdout 为空。
    for bad in ["0", "abc", "-1"] {
        let run = rgx_with_env(
            &[
                "ktrans",
                "compile",
                "demo.kl",
                "--timeout-ms",
                bad,
                "--json",
            ],
            &missing,
        );
        assert_eq!(run.code, 2, "timeout={bad} stderr={:?}", run.stderr);
        assert!(
            run.stderr.contains("--timeout-ms needs a positive integer"),
            "timeout={bad} stderr={:?}",
            run.stderr
        );
        assert!(
            run.stdout.trim().is_empty(),
            "timeout={bad} stdout must be empty: {:?}",
            run.stdout
        );
    }

    // 缺失/无效 RGX_KTRANS_BIN：probe/compile 降级语义保持不变。
    let probe = rgx_with_env(&["ktrans", "probe", "--json"], &missing);
    assert_eq!(probe.code, 0, "probe stderr={:?}", probe.stderr);
    let probe_json: serde_json::Value = serde_json::from_str(&probe.stdout).expect("probe JSON");
    assert_eq!(probe_json["found"], false);
    assert_eq!(probe_json["degraded"], true);
    assert!(
        probe_json["status"]
            .as_str()
            .unwrap()
            .contains(ktrans::OFFLINE_LS_ONLY)
    );

    let missing_compile = rgx_with_env(&["ktrans", "compile", "demo.kl", "--json"], &missing);
    assert_eq!(
        missing_compile.code, 3,
        "stderr={:?}",
        missing_compile.stderr
    );
    let compile_json: serde_json::Value =
        serde_json::from_str(&missing_compile.stdout).expect("compile JSON");
    assert_eq!(compile_json["degraded"], true);
    assert_eq!(compile_json["kind"], "unavailable");
    assert!(
        compile_json["status"]
            .as_str()
            .unwrap()
            .contains(ktrans::OFFLINE_LS_ONLY)
    );

    let missing_text = rgx_with_env(&["ktrans", "compile", "demo.kl"], &missing);
    assert_eq!(missing_text.code, 3, "stderr={:?}", missing_text.stderr);
    assert!(
        missing_text.stdout.contains(ktrans::OFFLINE_LS_ONLY),
        "stdout={:?}",
        missing_text.stdout
    );

    #[cfg(unix)]
    {
        use std::time::Instant;

        let workdir = root.path().join("work dir");
        fs::create_dir_all(&workdir).expect("create workdir");
        let script = root
            .path()
            .join("ktrans env; touch pwned_cli | cat $(touch pwned_cli2)");
        write_executable_script(
            &script,
            "#!/bin/sh\n\
             out=\"$0.out\"\n\
             {\n\
               printf 'cwd=%s\\n' \"$PWD\"\n\
               for a in \"$@\"; do printf 'arg=%s\\n' \"$a\"; done\n\
             } > \"$out\"\n\
             printf 'cli-fake-ok\\n'\n\
             exit 0\n",
        );
        let source = "prog ; touch pwned_src | cat $(touch pwned_src2).kl";

        // 合法 --timeout-ms 100 + --json：exit0 / success / argv 直传零 shell。
        let run = rgx_with_env(
            &[
                "ktrans",
                "compile",
                source,
                "--cwd",
                workdir.to_str().expect("utf-8 workdir"),
                "--timeout-ms",
                "100",
                "--json",
            ],
            &script,
        );
        assert_eq!(run.code, 0, "stderr={:?}", run.stderr);
        let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("compile JSON");
        assert_eq!(json["kind"], "success");
        assert_eq!(json["degraded"], false);
        assert_eq!(json["exe"], script.display().to_string());
        assert_eq!(json["args"], serde_json::json!([source]));
        assert!(json["stdout"].as_str().unwrap().contains("cli-fake-ok"));

        let recorded =
            fs::read_to_string(script.with_extension("out")).expect("read fake ktrans argv");
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines.len(), 2, "recorded={recorded}");
        let recorded_cwd = lines[0].strip_prefix("cwd=").unwrap();
        assert_eq!(
            fs::canonicalize(recorded_cwd).unwrap(),
            fs::canonicalize(&workdir).unwrap()
        );
        assert_eq!(lines[1], format!("arg={source}"));
        for name in ["pwned_cli", "pwned_cli2", "pwned_src", "pwned_src2"] {
            assert!(!root.path().join(name).exists(), "unexpected {name}");
            assert!(!workdir.join(name).exists(), "unexpected {name}");
        }

        // 默认超时（不传 --timeout-ms）保持成功。
        let default_run = rgx_with_env(&["ktrans", "compile", source, "--json"], &script);
        assert_eq!(default_run.code, 0, "stderr={:?}", default_run.stderr);
        let default_json: serde_json::Value =
            serde_json::from_str(&default_run.stdout).expect("default compile JSON");
        assert_eq!(default_json["kind"], "success");
        assert_eq!(default_json["degraded"], false);

        // 合法 --timeout-ms 100 对 sleep 脚本仍及时 TimedOut 并回收子进程。
        let sleeper = root.path().join("ktrans-sleep");
        write_executable_script(
            &sleeper,
            "#!/bin/sh\nprintf '%s' \"$$\" > \"$0.pid\"\nexec sleep 5\n",
        );
        let pid_file = sleeper.with_extension("pid");
        let started = Instant::now();
        let timed = rgx_with_env(
            &[
                "ktrans",
                "compile",
                "demo.kl",
                "--timeout-ms",
                "100",
                "--json",
            ],
            &sleeper,
        );
        let elapsed = started.elapsed();
        assert_eq!(
            timed.code, 1,
            "stdout={:?} stderr={:?}",
            timed.stdout, timed.stderr
        );
        let timed_json: serde_json::Value =
            serde_json::from_str(&timed.stdout).expect("timeout compile JSON");
        assert_eq!(timed_json["kind"], "timed_out");
        assert_eq!(timed_json["degraded"], false);
        assert!(
            elapsed < Duration::from_secs(2),
            "100ms timeout should return promptly, elapsed={elapsed:?}"
        );
        let pid = fs::read_to_string(&pid_file).expect("read sleeper pid");
        let pid = pid.trim();
        assert!(!pid.is_empty(), "sleeper pid missing");
        let alive = Command::new("kill")
            .args(["-0", pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if alive {
            let _ = Command::new("kill")
                .args(["-9", pid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            panic!("timed-out child pid={pid} still alive after return");
        }
    }
}
