//! 本机外部 `ktrans` 探测与受控调用适配层。
//!
//! 边界（Q3 双轨决议 / ADR-003）：
//! - 公网开源包**零 FANUC 专有二进制**（不打包、不依赖 `ktrans.exe`）；
//! - 本仓只做「发现并调用本机已有 ktrans」的适配层，不绕过许可、不把专有二进制入库；
//! - 没发现 ktrans 时优雅降级，明确返回「未发现 ktrans，离线只能交付 .ls」状态，不 panic。
//!
//! 调用纪律：一律 `Command::new(exe).args(...)` 直接传参，**绝不经过 shell**
//! （路径/参数里的空格、引号、`;`、`|`、`$()` 都只是字面量）。

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// 显式覆盖环境变量：指向本机已有的 ktrans 可执行文件。
pub const ENV_KTRANS_BIN: &str = "RGX_KTRANS_BIN";
/// 无 ktrans 时的统一降级文案。
pub const OFFLINE_LS_ONLY: &str = "未发现 ktrans，离线只能交付 .ls";
/// 默认调用超时（毫秒）。
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// 单条输出流（stdout / stderr）的固定捕获上限（字节）。
pub const MAX_CAPTURE_BYTES: usize = 1024 * 1024;
/// 输出超过上限后附在末尾的明确截断提示（继续排干管道，不破坏 stdout/stderr 字符串契约）。
pub const OUTPUT_TRUNCATED_NOTICE: &str = "\n[ktrans output truncated: exceeded 1048576 bytes]\n";
/// 超时回收后等待读线程回传缓冲的有限宽限期（孙进程仍持管时不再无限等待）。
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(200);
/// Unix 瞬态 ETXTBSY 的短有界重试（最多 5 次，每次 8ms，总计 ≤ 50ms）。
const ETXTBSY_MAX_RETRIES: usize = 5;
const ETXTBSY_RETRY_DELAY: Duration = Duration::from_millis(8);

/// 常见本机 WinOLPC 安装路径（只做存在性/可执行性检查，不执行、不递归扫盘）。
pub const COMMON_KTRANS_PATHS: &[&str] = &[
    "D:/program/fanuc roboguide/WinOLPC/bin/ktrans.exe",
    "D:/program/roboguide/WinOLPC/bin/ktrans.exe",
    "C:/Program Files/FANUC/Roboguide/WinOLPC/bin/ktrans.exe",
    "C:/Program Files/FANUC ROBOGUIDE/WinOLPC/bin/ktrans.exe",
    "C:/Program Files (x86)/FANUC/Roboguide/WinOLPC/bin/ktrans.exe",
];

const USAGE: &str = "usage: rgx ktrans probe [--json] | \
    rgx ktrans compile <source.kl> [--cwd <dir>] [--timeout-ms <ms>] [--json]";

/// 发现来源。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KtransSource {
    /// 显式环境变量 `RGX_KTRANS_BIN`（最高优先，无效时不回退）。
    EnvOverride,
    /// 与本程序同目录的随包组件（内部/公司包形态）。
    BundledSibling,
    /// 常见本机 WinOLPC 路径（索引对应 `COMMON_KTRANS_PATHS` 顺序）。
    CommonPath(usize),
}

impl KtransSource {
    pub fn label(&self) -> String {
        match self {
            Self::EnvOverride => "env".to_string(),
            Self::BundledSibling => "bundled-sibling".to_string(),
            Self::CommonPath(idx) => format!("common[{idx}]"),
        }
    }
}

/// 已发现的 ktrans 位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KtransLocation {
    pub path: PathBuf,
    pub source: KtransSource,
}

/// 探测结果（纯数据，便于诊断与测试）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KtransDiscovery {
    Found(KtransLocation),
    /// 显式覆盖无效（不存在/不可执行）：**不回退**到常见路径或 shell。
    EnvOverrideInvalid {
        path: PathBuf,
        reason: String,
    },
    NotFound {
        searched: Vec<PathBuf>,
    },
}

impl KtransDiscovery {
    pub fn found(&self) -> Option<&KtransLocation> {
        match self {
            Self::Found(loc) => Some(loc),
            _ => None,
        }
    }

    pub fn status_message(&self) -> String {
        match self {
            Self::Found(loc) => format!(
                "已发现 ktrans：{}（来源 {}）",
                loc.path.display(),
                loc.source.label()
            ),
            Self::EnvOverrideInvalid { path, reason } => format!(
                "{OFFLINE_LS_ONLY}（{ENV_KTRANS_BIN}={} 无效：{reason}；显式覆盖不回退到其他路径，也不经 shell 执行）",
                path.display()
            ),
            Self::NotFound { searched } => {
                format!("{OFFLINE_LS_ONLY}（已检查 {} 个候选路径）", searched.len())
            }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Found(loc) => json!({
                "found": true,
                "degraded": false,
                "status": self.status_message(),
                "path": loc.path.display().to_string(),
                "source": loc.source.label(),
                "searched": [],
            }),
            Self::EnvOverrideInvalid { path, reason } => json!({
                "found": false,
                "degraded": true,
                "status": self.status_message(),
                "path": Value::Null,
                "source": Value::Null,
                "searched": [path.display().to_string()],
                "reason": reason,
            }),
            Self::NotFound { searched } => json!({
                "found": false,
                "degraded": true,
                "status": self.status_message(),
                "path": Value::Null,
                "source": Value::Null,
                "searched": searched
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>(),
            }),
        }
    }
}

/// 调用结果状态（含无 ktrans 的降级态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KtransRunStatus {
    Success {
        code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    NonZeroExit {
        code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    SpawnFailed {
        message: String,
    },
    TimedOut {
        timeout_ms: u128,
        stdout: String,
        stderr: String,
    },
    Unavailable {
        message: String,
    },
}

impl KtransRunStatus {
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Success { .. })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Success { .. } => "success",
            Self::NonZeroExit { .. } => "non_zero_exit",
            Self::SpawnFailed { .. } => "spawn_failed",
            Self::TimedOut { .. } => "timed_out",
            Self::Unavailable { .. } => "unavailable",
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Success { code, .. } => format!("ktrans 调用成功（exit={}）", fmt_code(*code)),
            Self::NonZeroExit { code, .. } => {
                format!("ktrans 返回非零退出码（exit={}）", fmt_code(*code))
            }
            Self::SpawnFailed { message } => format!("ktrans 启动失败：{message}"),
            Self::TimedOut { timeout_ms, .. } => {
                format!("ktrans 调用超时（>{timeout_ms} ms），已终止子进程")
            }
            Self::Unavailable { message } => message.clone(),
        }
    }
}

fn fmt_code(code: Option<i32>) -> String {
    match code {
        Some(c) => c.to_string(),
        None => "signal".to_string(),
    }
}

/// 一次受控调用记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KtransRun {
    pub exe: Option<PathBuf>,
    pub args: Vec<String>,
    pub status: KtransRunStatus,
}

impl KtransRun {
    pub fn degraded(&self) -> bool {
        matches!(self.status, KtransRunStatus::Unavailable { .. })
    }

    pub fn to_json(&self) -> Value {
        let (stdout, stderr, exit_code) = match &self.status {
            KtransRunStatus::Success {
                code,
                stdout,
                stderr,
            }
            | KtransRunStatus::NonZeroExit {
                code,
                stdout,
                stderr,
            } => (stdout.as_str(), stderr.as_str(), json!(code)),
            KtransRunStatus::TimedOut { stdout, stderr, .. } => {
                (stdout.as_str(), stderr.as_str(), Value::Null)
            }
            KtransRunStatus::SpawnFailed { .. } | KtransRunStatus::Unavailable { .. } => {
                ("", "", Value::Null)
            }
        };
        json!({
            "exe": self.exe.as_ref().map(|p| p.display().to_string()),
            "args": self.args,
            "degraded": self.degraded(),
            "kind": self.status.kind(),
            "status": self.status.summary(),
            "exit_code": exit_code,
            "stdout": stdout,
            "stderr": stderr,
        })
    }
}

/// 检查路径是否为可执行文件（Unix 查可执行位；Windows 只查普通文件）。
pub fn probe_executable(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("无法访问：{e}"))?;
    if !meta.is_file() {
        return Err("不是普通文件".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err("缺少可执行权限".to_string());
        }
    }
    Ok(())
}

/// 可测试的发现逻辑：显式 env → 同目录随包组件 → 常见 WinOLPC 路径。
///
/// 显式 env 一旦设置，无效时直接返回 `EnvOverrideInvalid`，**绝不回退**到后续候选或 shell。
pub fn discover_with(
    env_override: Option<&std::ffi::OsStr>,
    bundled_sibling: Option<&Path>,
    common_candidates: &[PathBuf],
    probe: &dyn Fn(&Path) -> Result<(), String>,
) -> KtransDiscovery {
    if let Some(raw) = env_override {
        let path = PathBuf::from(raw);
        if raw.is_empty() {
            return KtransDiscovery::EnvOverrideInvalid {
                path,
                reason: "环境变量为空".to_string(),
            };
        }
        return match probe(&path) {
            Ok(()) => KtransDiscovery::Found(KtransLocation {
                path,
                source: KtransSource::EnvOverride,
            }),
            Err(reason) => KtransDiscovery::EnvOverrideInvalid { path, reason },
        };
    }

    let mut searched = Vec::new();
    if let Some(path) = bundled_sibling {
        searched.push(path.to_path_buf());
        if probe(path).is_ok() {
            return KtransDiscovery::Found(KtransLocation {
                path: path.to_path_buf(),
                source: KtransSource::BundledSibling,
            });
        }
    }
    for (idx, path) in common_candidates.iter().enumerate() {
        searched.push(path.clone());
        if probe(path).is_ok() {
            return KtransDiscovery::Found(KtransLocation {
                path: path.clone(),
                source: KtransSource::CommonPath(idx),
            });
        }
    }
    KtransDiscovery::NotFound { searched }
}

/// 与本程序同目录的随包 ktrans 候选路径。
pub fn bundled_sibling_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let name = if cfg!(windows) {
        "ktrans.exe"
    } else {
        "ktrans"
    };
    Some(dir.join(name))
}

/// 按当前环境探测本机 ktrans。
pub fn discover() -> KtransDiscovery {
    let env = std::env::var_os(ENV_KTRANS_BIN);
    let sibling = bundled_sibling_path();
    let common: Vec<PathBuf> = COMMON_KTRANS_PATHS.iter().map(PathBuf::from).collect();
    discover_with(
        env.as_deref(),
        sibling.as_deref(),
        &common,
        &probe_executable,
    )
}

/// 有界捕获单条输出流：超过 [`MAX_CAPTURE_BYTES`] 后只标记截断并继续排干管道
/// （避免子进程因 EPIPE 异常失败），结束时通过 channel 回传缓冲与截断标记。
fn capture_stream<R: Read>(pipe: Option<R>, tx: mpsc::Sender<(Vec<u8>, bool)>) {
    let mut captured = Vec::new();
    let mut truncated = false;
    if let Some(mut pipe) = pipe {
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if captured.len() < MAX_CAPTURE_BYTES {
                        let room = MAX_CAPTURE_BYTES - captured.len();
                        let take = room.min(n);
                        captured.extend_from_slice(&chunk[..take]);
                        if take < n {
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
    let _ = tx.send((captured, truncated));
}

fn finish_capture(bytes: Vec<u8>, truncated: bool) -> String {
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str(OUTPUT_TRUNCATED_NOTICE);
    }
    text
}

/// Unix 下仅对瞬态 ETXTBSY（os error 26）做短有界重试；ENOENT/EACCES 等绝不重试。
fn spawn_with_etxtbsy_retry(command: &mut Command) -> std::io::Result<Child> {
    let mut attempt = 0usize;
    loop {
        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(e)
                if cfg!(unix) && e.raw_os_error() == Some(26) && attempt < ETXTBSY_MAX_RETRIES =>
            {
                attempt += 1;
                thread::sleep(ETXTBSY_RETRY_DELAY);
            }
            Err(e) => return Err(e),
        }
    }
}

/// 计算可表示的调用截止时间。
///
/// 除平台自身的 `checked_add` 溢出外，再对超过 `i64::MAX` 毫秒的时长保守拒绝：
/// 64 位平台内部期限计数可能是比毫秒更粗的有符号 64 位单位，`Instant` 的
/// `checked_add` 在秒级上限很宽的平台上仍可能接受 `u64::MAX` 毫秒这类实际不可用的值。
fn checked_deadline(timeout: Duration) -> Option<Instant> {
    if timeout.as_millis() > i64::MAX as u128 {
        return None;
    }
    Instant::now().checked_add(timeout)
}

fn timeout_too_large_message(timeout_ms: u128) -> String {
    format!("timeout too large: timeout_ms={timeout_ms} is not representable as a deadline")
}

fn receive_bounded(
    rx: &mpsc::Receiver<(Vec<u8>, bool)>,
    grace_deadline: Option<Instant>,
) -> String {
    let received = match grace_deadline {
        Some(deadline) => {
            let remaining = deadline.saturating_duration_since(Instant::now());
            rx.recv_timeout(remaining).ok()
        }
        None => rx.recv().ok(),
    };
    match received {
        Some((bytes, truncated)) => finish_capture(bytes, truncated),
        None => String::new(),
    }
}

/// 受控调用：直接 `Command::new(exe).args(...)`，带超时与输出捕获，绝不经过 shell。
pub fn invoke_with_timeout(
    exe: &Path,
    args: &[OsString],
    cwd: Option<&Path>,
    timeout: Duration,
) -> KtransRunStatus {
    // 必须在 spawn 之前判定超时是否可表示：不可表示时直接失败，绝不退化成无超时，
    // 也不产生任何子进程副作用。
    let Some(deadline) = checked_deadline(timeout) else {
        return KtransRunStatus::SpawnFailed {
            message: timeout_too_large_message(timeout.as_millis()),
        };
    };

    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }

    let mut child = match spawn_with_etxtbsy_retry(&mut command) {
        Ok(child) => child,
        Err(e) => {
            return KtransRunStatus::SpawnFailed {
                message: format!("{e}"),
            };
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = mpsc::channel::<(Vec<u8>, bool)>();
    let (stderr_tx, stderr_rx) = mpsc::channel::<(Vec<u8>, bool)>();
    thread::spawn(move || capture_stream(stdout_pipe, stdout_tx));
    thread::spawn(move || capture_stream(stderr_pipe, stderr_tx));

    let mut timed_out = false;
    let mut wait_error: Option<String> = None;
    let mut exit_status = None;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_status = Some(status);
                break;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                wait_error = Some(format!("等待 ktrans 失败：{e}"));
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }

    // 正常退出：等待读线程回传（EPIPE/EOF 后自然结束）；超时/等待异常：仅有限宽限，
    // 若孙进程仍持管则立即返回而不无限阻塞。
    let grace_deadline = if timed_out || wait_error.is_some() {
        Some(Instant::now() + PIPE_DRAIN_GRACE)
    } else {
        None
    };
    let stdout = receive_bounded(&stdout_rx, grace_deadline);
    let stderr = receive_bounded(&stderr_rx, grace_deadline);

    if let Some(message) = wait_error {
        return KtransRunStatus::SpawnFailed { message };
    }
    if timed_out {
        return KtransRunStatus::TimedOut {
            timeout_ms: timeout.as_millis(),
            stdout,
            stderr,
        };
    }
    match exit_status {
        Some(status) => {
            let code = status.code();
            if status.success() {
                KtransRunStatus::Success {
                    code,
                    stdout,
                    stderr,
                }
            } else {
                KtransRunStatus::NonZeroExit {
                    code,
                    stdout,
                    stderr,
                }
            }
        }
        None => KtransRunStatus::SpawnFailed {
            message: "未知子进程状态".to_string(),
        },
    }
}

/// 用给定发现结果编译 `.KL`（`ktrans <source.kl>`；`.pc` 落点由 `cwd` 决定）。
pub fn compile_kl_with_discovery(
    discovery: &KtransDiscovery,
    source: &Path,
    cwd: Option<&Path>,
    timeout: Duration,
) -> KtransRun {
    let args_os = vec![source.as_os_str().to_os_string()];
    let args = args_os
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    match discovery.found() {
        Some(loc) => {
            let status = invoke_with_timeout(&loc.path, &args_os, cwd, timeout);
            KtransRun {
                exe: Some(loc.path.clone()),
                args,
                status,
            }
        }
        None => KtransRun {
            exe: None,
            args,
            status: KtransRunStatus::Unavailable {
                message: discovery.status_message(),
            },
        },
    }
}

/// 探测本机 ktrans 并受控编译 `.KL`；无 ktrans 时返回降级态（不 panic）。
pub fn compile_kl(source: &Path, cwd: Option<&Path>, timeout: Duration) -> KtransRun {
    let discovery = discover();
    compile_kl_with_discovery(&discovery, source, cwd, timeout)
}

pub fn run(args: &[&str]) -> ExitCode {
    match args.first().copied() {
        Some("probe") => run_probe(&args[1..]),
        Some("compile") => run_compile(&args[1..]),
        _ => usage_error(None),
    }
}

fn usage_error(message: Option<&str>) -> ExitCode {
    if let Some(msg) = message {
        eprintln!("{msg}");
    }
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn run_probe(args: &[&str]) -> ExitCode {
    let mut json_out = false;
    for arg in args {
        match *arg {
            "--json" => json_out = true,
            other => return usage_error(Some(&format!("unknown argument: {other}"))),
        }
    }
    let discovery = discover();
    if json_out {
        println!("{}", discovery.to_json());
    } else {
        println!("{}", discovery.status_message());
    }
    ExitCode::SUCCESS
}

fn run_compile(args: &[&str]) -> ExitCode {
    let mut source: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut timeout_ms = DEFAULT_TIMEOUT_MS;
    let mut json_out = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--json" => json_out = true,
            "--cwd" => {
                i += 1;
                match args.get(i) {
                    Some(v) => cwd = Some((*v).to_string()),
                    None => return usage_error(Some("--cwd needs a directory")),
                }
            }
            "--timeout-ms" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) if v > 0 => {
                        if checked_deadline(Duration::from_millis(v)).is_none() {
                            return usage_error(Some(&format!(
                                "--timeout-ms {v} is too large: timeout is not representable as a deadline (timeout_ms={v})"
                            )));
                        }
                        timeout_ms = v;
                    }
                    _ => {
                        return usage_error(Some("--timeout-ms needs a positive integer"));
                    }
                }
            }
            other if !other.starts_with('-') && source.is_none() => {
                source = Some(other.to_string());
            }
            other => return usage_error(Some(&format!("unknown argument: {other}"))),
        }
        i += 1;
    }
    let Some(source) = source else {
        return usage_error(Some("missing <source.kl>"));
    };
    let run = compile_kl(
        Path::new(&source),
        cwd.as_deref().map(Path::new),
        Duration::from_millis(timeout_ms),
    );
    if json_out {
        println!("{}", run.to_json());
    } else {
        println!("{}", run.status.summary());
        if let Some(exe) = &run.exe {
            println!("exe: {}", exe.display());
        }
        if let KtransRunStatus::Success { stdout, stderr, .. }
        | KtransRunStatus::NonZeroExit { stdout, stderr, .. }
        | KtransRunStatus::TimedOut { stdout, stderr, .. } = &run.status
        {
            if !stdout.trim().is_empty() {
                println!("stdout: {}", stdout.trim_end());
            }
            if !stderr.trim().is_empty() {
                println!("stderr: {}", stderr.trim_end());
            }
        }
    }
    if run.status.is_success() {
        ExitCode::SUCCESS
    } else if run.degraded() {
        ExitCode::from(3)
    } else {
        ExitCode::from(1)
    }
}
