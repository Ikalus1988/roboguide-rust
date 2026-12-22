//! 外部 ktrans 探测适配层契约测试：缺失优雅降级、argv 直传零 shell 注入、
//! 超时/失败不 panic、发现优先级纯逻辑。

#[allow(dead_code)]
#[path = "../src/ktrans.rs"]
mod ktrans;

// OsString 只被下方 #[cfg(unix)] 的用例使用（argv 直传 / spawn 失败）。
// Windows 下这些用例整体不编译，故此处按平台精确导入，避免 unused_imports。
#[cfg(unix)]
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ktrans::{KtransDiscovery, KtransLocation, KtransRunStatus, KtransSource, OFFLINE_LS_ONLY};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
        let mut path = std::env::temp_dir();
        path.push(format!("rgx-ktrans-test-{}-{tag}-{id}", std::process::id()));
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
    // 同目录临时文件 write + sync_all + chmod 0755 + drop + rename 原子发布，
    // 避免多线程测试并发 fork 继承可写 fd 触发瞬态 ETXTBSY（os error 26）。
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

#[cfg(unix)]
fn write_non_executable_file(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).expect("write file");
    let mut perms = fs::metadata(path).expect("stat file").permissions();
    perms.set_mode(0o644);
    fs::set_permissions(path, perms).expect("chmod file");
}

#[test]
fn missing_ktrans_degrades_with_explicit_status_and_never_panics() {
    let dir = TempDir::new("missing");
    let missing_env = dir.path().join("no-such-ktrans");
    let probe_missing = |p: &Path| {
        if p.is_file() {
            Ok(())
        } else {
            Err("无法访问：不存在".to_string())
        }
    };

    // 显式 env 无效：返回可诊断状态，不回退。
    let env_invalid =
        ktrans::discover_with(Some(missing_env.as_os_str()), None, &[], &probe_missing);
    assert!(matches!(
        env_invalid,
        KtransDiscovery::EnvOverrideInvalid { .. }
    ));
    let msg = env_invalid.status_message();
    assert!(msg.contains(OFFLINE_LS_ONLY), "msg={msg}");
    let json = env_invalid.to_json();
    assert_eq!(json["found"], false);
    assert_eq!(json["degraded"], true);
    assert!(json["status"].as_str().unwrap().contains(OFFLINE_LS_ONLY));

    // 无 env、无随包、常见路径全缺：NotFound 带候选列表。
    let common = vec![dir.path().join("common-a"), dir.path().join("common-b")];
    let not_found = ktrans::discover_with(None, None, &common, &probe_missing);
    match &not_found {
        KtransDiscovery::NotFound { searched } => {
            assert_eq!(searched, &common);
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(not_found.status_message().contains(OFFLINE_LS_ONLY));

    // 降级编译：明确返回 Unavailable 状态，不 panic、不启动子进程。
    let run = ktrans::compile_kl_with_discovery(
        &not_found,
        Path::new("demo with spaces; $(touch pwned).kl"),
        None,
        Duration::from_millis(50),
    );
    assert!(run.degraded());
    assert!(run.exe.is_none());
    match &run.status {
        KtransRunStatus::Unavailable { message } => {
            assert!(message.contains(OFFLINE_LS_ONLY), "message={message}");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert_eq!(run.status.kind(), "unavailable");
}

#[test]
fn cli_probe_and_compile_degrade_gracefully_when_env_override_missing() {
    let dir = TempDir::new("cli-missing");
    let missing = dir.path().join("does-not-exist-ktrans");
    let bin = env!("CARGO_BIN_EXE_rgx");

    let probe = Command::new(bin)
        .args(["ktrans", "probe", "--json"])
        .env("RGX_KTRANS_BIN", &missing)
        .output()
        .expect("run rgx ktrans probe");
    assert!(probe.status.success(), "probe stderr={:?}", probe.stderr);
    let probe_json: serde_json::Value = serde_json::from_slice(&probe.stdout).expect("probe JSON");
    assert_eq!(probe_json["found"], false);
    assert_eq!(probe_json["degraded"], true);
    assert!(
        probe_json["status"]
            .as_str()
            .unwrap()
            .contains(OFFLINE_LS_ONLY)
    );

    let compile = Command::new(bin)
        .args(["ktrans", "compile", "demo.kl", "--json"])
        .env("RGX_KTRANS_BIN", &missing)
        .output()
        .expect("run rgx ktrans compile");
    assert_eq!(compile.status.code(), Some(3));
    let compile_json: serde_json::Value =
        serde_json::from_slice(&compile.stdout).expect("compile JSON");
    assert_eq!(compile_json["degraded"], true);
    assert_eq!(compile_json["kind"], "unavailable");
    assert!(
        compile_json["status"]
            .as_str()
            .unwrap()
            .contains(OFFLINE_LS_ONLY)
    );

    let compile_text = Command::new(bin)
        .args(["ktrans", "compile", "demo.kl"])
        .env("RGX_KTRANS_BIN", &missing)
        .output()
        .expect("run rgx ktrans compile text");
    assert_eq!(compile_text.status.code(), Some(3));
    let text = String::from_utf8_lossy(&compile_text.stdout);
    assert!(text.contains(OFFLINE_LS_ONLY), "stdout={text}");
}

#[test]
fn discovery_priority_env_then_bundled_then_common_and_invalid_env_no_fallback() {
    let dir = TempDir::new("priority");
    let env_path = dir.path().join("env-ktrans");
    let sibling = dir.path().join("sibling-ktrans");
    let common0 = dir.path().join("common0-ktrans");
    let common1 = dir.path().join("common1-ktrans");
    for p in [&env_path, &sibling, &common0, &common1] {
        fs::write(p, b"placeholder").expect("write candidate");
    }
    let probe = |p: &Path| {
        if p.is_file() {
            Ok(())
        } else {
            Err("missing".to_string())
        }
    };
    let common = vec![common0.clone(), common1.clone()];

    // 1) env 优先。
    let found_env =
        ktrans::discover_with(Some(env_path.as_os_str()), Some(&sibling), &common, &probe);
    assert_eq!(
        found_env,
        KtransDiscovery::Found(KtransLocation {
            path: env_path.clone(),
            source: KtransSource::EnvOverride,
        })
    );

    // 2) 无 env 时同目录随包组件优先于常见路径。
    let found_sibling = ktrans::discover_with(None, Some(&sibling), &common, &probe);
    assert_eq!(
        found_sibling,
        KtransDiscovery::Found(KtransLocation {
            path: sibling.clone(),
            source: KtransSource::BundledSibling,
        })
    );

    // 3) 常见路径按枚举顺序取第一个可用项。
    let missing_common = dir.path().join("common-missing");
    let common_mixed = vec![missing_common, common1.clone()];
    let found_common = ktrans::discover_with(None, None, &common_mixed, &probe);
    assert_eq!(
        found_common,
        KtransDiscovery::Found(KtransLocation {
            path: common1.clone(),
            source: KtransSource::CommonPath(1),
        })
    );

    // 4) 显式 env 不可执行：直接诊断，不回退到 sibling/common。
    let bad_env = dir.path().join("env-not-executable");
    fs::write(&bad_env, b"placeholder").expect("write bad env");
    let probe_non_exec = |p: &Path| {
        if p == bad_env {
            Err("缺少可执行权限".to_string())
        } else if p.is_file() {
            Ok(())
        } else {
            Err("missing".to_string())
        }
    };
    let invalid = ktrans::discover_with(
        Some(bad_env.as_os_str()),
        Some(&sibling),
        &common,
        &probe_non_exec,
    );
    match invalid {
        KtransDiscovery::EnvOverrideInvalid { path, reason } => {
            assert_eq!(path, bad_env);
            assert!(reason.contains("可执行"), "reason={reason}");
        }
        other => panic!("expected EnvOverrideInvalid, got {other:?}"),
    }

    // 5) 全缺时 NotFound 记录 sibling + common 的检查顺序。
    let common_missing_1 = dir.path().join("common-missing-1");
    let common_missing_2 = dir.path().join("common-missing-2");
    let common_none = vec![common_missing_1.clone(), common_missing_2.clone()];
    let none = ktrans::discover_with(
        None,
        Some(&dir.path().join("missing-sibling")),
        &common_none,
        &probe,
    );
    match none {
        KtransDiscovery::NotFound { searched } => {
            assert_eq!(searched.len(), 3);
            assert!(searched[0].ends_with("missing-sibling"));
            assert_eq!(searched[1], common_missing_1);
            assert_eq!(searched[2], common_missing_2);
        }
        other => panic!("expected NotFound, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn real_executable_probe_checks_permission_and_env_override_does_not_fall_back() {
    let dir = TempDir::new("probe-real");
    let good = dir.path().join("ktrans");
    write_executable_script(&good, "#!/bin/sh\nexit 0\n");
    let bad = dir.path().join("ktrans-noexec");
    write_non_executable_file(&bad, "#!/bin/sh\nexit 0\n");
    let not_a_file = dir.path();

    assert!(ktrans::probe_executable(&good).is_ok());
    let bad_err = ktrans::probe_executable(&bad).unwrap_err();
    assert!(bad_err.contains("可执行"), "bad_err={bad_err}");
    assert!(ktrans::probe_executable(not_a_file).is_err());

    let invalid = ktrans::discover_with(
        Some(bad.as_os_str()),
        Some(&good),
        &[],
        &ktrans::probe_executable,
    );
    assert!(matches!(
        invalid,
        KtransDiscovery::EnvOverrideInvalid { .. }
    ));

    let sibling = ktrans::discover_with(None, Some(&good), &[], &ktrans::probe_executable);
    assert!(matches!(
        sibling,
        KtransDiscovery::Found(KtransLocation {
            source: KtransSource::BundledSibling,
            ..
        })
    ));
}

#[cfg(unix)]
#[test]
fn fake_ktrans_receives_argv_directly_with_zero_shell_injection() {
    let root = TempDir::new("argv");
    // 目录名本身带空格/引号/分号/管道/命令替换；若被 shell 解释会落盘 pwned_*。
    let weird_dir_name = "ktrans dir ; touch pwned_dir | cat $(touch pwned_sub) 'q'";
    let weird_dir = root.path().join(weird_dir_name);
    let workdir = root.path().join("workdir");
    fs::create_dir_all(&weird_dir).expect("create weird dir");
    fs::create_dir_all(&workdir).expect("create workdir");

    let script = weird_dir.join("ktrans");
    write_executable_script(
        &script,
        "#!/bin/sh\n\
         out=\"$0.out\"\n\
         {\n\
           printf 'cwd=%s\\n' \"$PWD\"\n\
           for a in \"$@\"; do\n\
             printf 'arg=%s\\n' \"$a\"\n\
           done\n\
         } > \"$out\"\n\
         printf 'fake-ktrans-ok\\n'\n\
         exit 0\n",
    );

    let args: Vec<OsString> = vec![
        OsString::from("plain"),
        OsString::from("arg with spaces"),
        OsString::from("'single' \"double\""),
        OsString::from("; touch pwned_semi"),
        OsString::from("| touch pwned_pipe"),
        OsString::from("$(touch pwned_dollar)"),
        OsString::from("`touch pwned_tick`"),
        OsString::from("$HOME && echo pwned"),
    ];
    let status =
        ktrans::invoke_with_timeout(&script, &args, Some(&workdir), Duration::from_secs(5));
    match &status {
        KtransRunStatus::Success {
            code,
            stdout,
            stderr,
        } => {
            assert_eq!(*code, Some(0));
            assert!(stdout.contains("fake-ktrans-ok"), "stdout={stdout}");
            assert!(stderr.is_empty(), "stderr={stderr}");
        }
        other => panic!("expected Success, got {other:?}"),
    }

    let recorded =
        fs::read_to_string(script.with_extension("out")).expect("read fake ktrans argv recording");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(lines.len(), 1 + args.len(), "recorded={recorded}");
    let recorded_cwd = lines[0].strip_prefix("cwd=").expect("cwd line");
    assert_eq!(
        fs::canonicalize(recorded_cwd).expect("canonical recorded cwd"),
        fs::canonicalize(&workdir).expect("canonical workdir")
    );
    for (idx, expected) in args.iter().enumerate() {
        assert_eq!(
            lines[idx + 1],
            format!("arg={}", expected.to_string_lossy()),
            "argv[{idx}] must be passed literally"
        );
    }

    // 任何 shell 注入的副作用都不存在（递归扫临时根）。
    let mut stack = vec![root.path().to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read temp dir") {
            let entry = entry.expect("temp entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with("pwned"),
                "shell injection artifact found: {}",
                entry.path().display()
            );
            if entry.path().is_dir() {
                stack.push(entry.path());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn compile_kl_with_discovery_passes_source_arg_and_cwd_without_shell() {
    let root = TempDir::new("compile");
    let workdir = root.path().join("out dir");
    fs::create_dir_all(&workdir).expect("create workdir");
    let script = root.path().join("fake ktrans; touch pwned_exe");
    write_executable_script(
        &script,
        "#!/bin/sh\n\
         out=\"$0.out\"\n\
         {\n\
           printf 'cwd=%s\\n' \"$PWD\"\n\
           printf 'argc=%s\\n' \"$#\"\n\
           for a in \"$@\"; do\n\
             printf 'arg=%s\\n' \"$a\"\n\
           done\n\
         } > \"$out\"\n\
         exit 0\n",
    );
    let discovery = KtransDiscovery::Found(KtransLocation {
        path: script.clone(),
        source: KtransSource::EnvOverride,
    });
    let source = "demo dir/src; touch pwned_src | cat $(touch pwned_src2).kl";
    let run = ktrans::compile_kl_with_discovery(
        &discovery,
        Path::new(source),
        Some(&workdir),
        Duration::from_secs(5),
    );
    assert!(run.status.is_success(), "status={:?}", run.status);
    assert_eq!(run.exe.as_deref(), Some(script.as_path()));
    assert_eq!(run.args, vec![source.to_string()]);
    assert!(!run.degraded());

    let recorded =
        fs::read_to_string(script.with_extension("out")).expect("read fake ktrans recording");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(lines.len(), 3, "recorded={recorded}");
    let recorded_cwd = lines[0].strip_prefix("cwd=").unwrap();
    assert_eq!(
        fs::canonicalize(recorded_cwd).unwrap(),
        fs::canonicalize(&workdir).unwrap()
    );
    assert_eq!(lines[1], "argc=1");
    assert_eq!(lines[2], format!("arg={source}"));

    for name in ["pwned_exe", "pwned_src", "pwned_src2"] {
        assert!(!root.path().join(name).exists(), "unexpected {name}");
        assert!(!workdir.join(name).exists(), "unexpected {name}");
    }
}

#[cfg(unix)]
#[test]
fn fake_ktrans_nonzero_exit_spawn_failure_and_timeout_are_graceful() {
    use std::time::Instant;

    let root = TempDir::new("failures");

    let fail_script = root.path().join("ktrans-fail");
    write_executable_script(&fail_script, "#!/bin/sh\necho boom >&2\nexit 7\n");
    let failed = ktrans::invoke_with_timeout(&fail_script, &[], None, Duration::from_secs(5));
    match failed {
        KtransRunStatus::NonZeroExit {
            code,
            stdout,
            stderr,
        } => {
            assert_eq!(code, Some(7));
            assert!(stdout.is_empty());
            assert!(stderr.contains("boom"), "stderr={stderr}");
        }
        other => panic!("expected NonZeroExit, got {other:?}"),
    }

    let sleep_script = root.path().join("ktrans-sleep");
    write_executable_script(&sleep_script, "#!/bin/sh\nexec sleep 5\n");
    let started = Instant::now();
    let timed_out =
        ktrans::invoke_with_timeout(&sleep_script, &[], None, Duration::from_millis(100));
    let elapsed = started.elapsed();
    match timed_out {
        KtransRunStatus::TimedOut { timeout_ms, .. } => assert_eq!(timeout_ms, 100),
        other => panic!("expected TimedOut, got {other:?}"),
    }
    assert!(
        elapsed < Duration::from_secs(3),
        "timeout should return promptly, elapsed={elapsed:?}"
    );

    let missing_exe = root.path().join("no-such-exe");
    let spawn_failed = ktrans::invoke_with_timeout(
        &missing_exe,
        &[OsString::from("arg")],
        None,
        Duration::from_millis(50),
    );
    match spawn_failed {
        KtransRunStatus::SpawnFailed { message } => {
            assert!(!message.is_empty());
        }
        other => panic!("expected SpawnFailed, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn oversized_output_is_bounded_drained_and_marked_truncated() {
    let root = TempDir::new("flood");
    let script = root.path().join("ktrans-flood");
    write_executable_script(
        &script,
        "#!/bin/sh\n\
         head -c 2500000 /dev/zero | tr '\\0' 'a'\n\
         head -c 2500000 /dev/zero | tr '\\0' 'b' >&2\n\
         exit 0\n",
    );
    let status = ktrans::invoke_with_timeout(&script, &[], None, Duration::from_secs(10));
    match &status {
        KtransRunStatus::Success {
            code,
            stdout,
            stderr,
        } => {
            assert_eq!(*code, Some(0));
            for (stream, text, expected_head) in
                [("stdout", stdout, "aaaa"), ("stderr", stderr, "bbbb")]
            {
                assert!(
                    text.contains(ktrans::OUTPUT_TRUNCATED_NOTICE),
                    "{stream} missing truncation marker, len={}",
                    text.len()
                );
                let bound = ktrans::MAX_CAPTURE_BYTES + ktrans::OUTPUT_TRUNCATED_NOTICE.len() + 8;
                assert!(
                    text.len() <= bound,
                    "{stream} capture not bounded: len={} bound={bound}",
                    text.len()
                );
                assert!(
                    text.len() >= ktrans::MAX_CAPTURE_BYTES,
                    "{stream} captured too little: len={}",
                    text.len()
                );
                assert!(
                    text.starts_with(expected_head),
                    "{stream} unexpected head: {:?}",
                    &text[..text.len().min(16)]
                );
            }
        }
        other => panic!("expected Success, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn timeout_with_grandchild_holding_pipes_returns_promptly() {
    use std::time::Instant;

    let root = TempDir::new("grandchild-pipe");
    let script = root.path().join("ktrans-grandchild");
    write_executable_script(
        &script,
        "#!/bin/sh\n\
         sleep 2 &\n\
         echo $! > \"$0.pid\"\n\
         sleep 2\n",
    );
    let pid_file = script.with_extension("pid");
    let started = Instant::now();
    let status = ktrans::invoke_with_timeout(&script, &[], None, Duration::from_millis(100));
    let elapsed = started.elapsed();
    // 清掉持管孙进程，避免留下孤儿。
    if let Ok(raw) = fs::read_to_string(&pid_file) {
        let pid = raw.trim();
        if !pid.is_empty() {
            let _ = Command::new("kill").args(["-9", pid]).status();
        }
    }
    match status {
        KtransRunStatus::TimedOut { timeout_ms, .. } => assert_eq!(timeout_ms, 100),
        other => panic!("expected TimedOut, got {other:?}"),
    }
    assert!(
        elapsed < Duration::from_millis(1500),
        "timeout should not hang on grandchild-held pipes, elapsed={elapsed:?}"
    );
}

#[cfg(unix)]
#[test]
fn cli_compile_uses_env_override_and_passes_weird_argv_literally() {
    let root = TempDir::new("cli-compile");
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
           for a in \"$@\"; do\n\
             printf 'arg=%s\\n' \"$a\"\n\
           done\n\
         } > \"$out\"\n\
         printf 'cli-fake-ok\\n'\n\
         exit 0\n",
    );
    let source = "prog ; touch pwned_cli_src | cat $(touch pwned_cli_src2).kl";
    let bin = env!("CARGO_BIN_EXE_rgx");
    let output = Command::new(bin)
        .args([
            "ktrans",
            "compile",
            source,
            "--cwd",
            workdir.to_str().expect("utf-8 workdir"),
            "--json",
        ])
        .env("RGX_KTRANS_BIN", &script)
        .output()
        .expect("run rgx ktrans compile");
    assert!(
        output.status.success(),
        "status={:?} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).expect("compile JSON");
    assert_eq!(json["kind"], "success");
    assert_eq!(json["degraded"], false);
    assert_eq!(json["exe"], script.display().to_string());
    assert_eq!(json["args"], serde_json::json!([source]));
    assert!(json["stdout"].as_str().unwrap().contains("cli-fake-ok"));

    let recorded =
        fs::read_to_string(script.with_extension("out")).expect("read fake ktrans recording");
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(lines.len(), 2, "recorded={recorded}");
    let recorded_cwd = lines[0].strip_prefix("cwd=").unwrap();
    assert_eq!(
        fs::canonicalize(recorded_cwd).unwrap(),
        fs::canonicalize(&workdir).unwrap()
    );
    assert_eq!(lines[1], format!("arg={source}"));
    for name in ["pwned_cli", "pwned_cli2", "pwned_cli_src", "pwned_cli_src2"] {
        assert!(!root.path().join(name).exists(), "unexpected {name}");
        assert!(!workdir.join(name).exists(), "unexpected {name}");
    }
}
