//! `rgx kin cfit` —— 从 `(关节角, 构型串)` 监督信号**拟合** FANUC 构型约定。
//!
//! 这是 `scripts/config_fit.py` 的 Rust 移植（ADR-005 的首个减债动作）。
//! 为什么它该在 Rust（而不是继续留在 Python）：
//!
//! - 它产出的就是 [`rgx_kin::config::ConfigConvention`]——同一套类型写两份，
//!   「什么算已辨识 / 什么算证据不足」的判断也就有两份，而门禁只信其中一份；
//! - 它被 `selrate`（G3.1② 门禁）直接消费；判据链路里不该有一个会漂的 Python 环节。
//!
//! ## 纪律（与 Python 版逐条对齐）
//!
//! - **推不出来的参数就说推不出来**：只有一类样本 ⇒ 该字母不可辨识；
//!   1~2 个反类样本 ⇒ 证据不足（任何规则都能隔离它），报告里点名要补什么。
//! - **`calibrated` 需要证据**：三个字母都辨识 + 100% + strong + turn 有支撑 + 留出过关。
//! - **不泛化的规则写 `null`**：宁可 un-identified，也不写占位规则
//!   （真机基线分里约 24/51 行死于「占位规则把解误标成 B，而请求支是 T」）。
//! - **只读输入、输出写同目录**：语料与拟合产物留在 `D:\roboguide-rust-data\`（永不入库）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

/// 文档化的默认死区（`docs/config.md` §5），拟合器写入约定时用它。
const USAGE: &str = "usage: rgx kin cfit --in <jsonl> [--out <convention.json>] [--report-only] \
    [--equiv <model.json>] [--holdout ratio] [--allow-partial]";

pub fn run(args: &[&str]) -> ExitCode {
    let mut input: Option<String> = None;
    let mut out: Option<String> = None;
    let mut equiv: Option<String> = None;
    let mut report_only = false;
    let mut allow_partial = false;
    let mut holdout = 0.2f64;

    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--in" => {
                i += 1;
                match args.get(i) {
                    Some(v) => input = Some((*v).to_string()),
                    None => {
                        eprintln!("--in needs a JSONL path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out = Some((*v).to_string()),
                    None => {
                        eprintln!("--out needs a path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--equiv" => {
                i += 1;
                match args.get(i) {
                    Some(v) => equiv = Some((*v).to_string()),
                    None => {
                        eprintln!("--equiv needs a model JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--holdout" => {
                i += 1;
                let Some(raw) = args.get(i) else {
                    eprintln!("--holdout needs a ratio in [0, 0.5]");
                    return ExitCode::from(2);
                };
                match raw.parse::<f64>() {
                    Ok(v) if v.is_finite() && (0.0..=0.5).contains(&v) => holdout = v,
                    _ => {
                        eprintln!("--holdout must be a finite ratio in [0.0, 0.5] (got '{raw}')");
                        return ExitCode::from(2);
                    }
                }
            }
            "--report-only" => report_only = true,
            "--allow-partial" => allow_partial = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument '{other}'\n{USAGE}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let Some(input) = input else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let text = match std::fs::read_to_string(&input) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("cannot read {input}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut samples = match rgx_kin::config_fit::load_samples(&text) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{input}: {e}");
            return ExitCode::from(2);
        }
    };

    // 机构量（给了模型才算）：U/D 可以走「零拟合参数」的几何量规则。
    if let Some(path) = &equiv {
        let mt = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        let model = match rgx_kin::equiv::EquivModel::from_json(&mt) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::from(2);
            }
        };
        rgx_kin::config_fit::attach_geometry(&mut samples, "elbow_angle_deg", |j| {
            model.elbow_angle_deg(j)
        });
        println!("机构量：已按 {path} 算好（elbow_angle_deg）");
    }

    let report = rgx_kin::config_fit::fit(&samples, holdout);
    print!("{}", report.report_text(&input));

    if report_only {
        return ExitCode::SUCCESS;
    }
    let Some(out) = out else {
        println!("\n(--out 未给：只出报告，没写文件)");
        return ExitCode::SUCCESS;
    };
    if !report.calibrated && !allow_partial {
        println!(
            "\n不出文件：还有字母不可辨识/证据不足——一份半成品的约定拿去选支会得到\
             「看起来像结论」的错误结果（--allow-partial 可强制出一份带标记的探索用文件）。"
        );
        return ExitCode::SUCCESS;
    }
    let json = report.convention_json();
    // 写之前自检一次：产出的 JSON 必须能被 `ConfigConvention::from_json` 读回来，
    // 否则约定文件是坏的、而下游只会看到「解析失败」——错在拟合器却报在消费者。
    if let Err(e) = rgx_kin::config::ConfigConvention::from_json(&json) {
        eprintln!("内部错误：产出的约定 JSON 读不回来（{e}）—— 这是拟合器的 bug");
        return ExitCode::FAILURE;
    }
    let out_path = Path::new(&out);
    if let Some(dir) = out_path.parent()
        && !dir.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        eprintln!("cannot create {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    if let Err(e) = atomic_write_file(out_path, json.as_bytes()) {
        eprintln!("cannot write {out}: {e}");
        return ExitCode::FAILURE;
    }
    println!("\nwrote {out}");
    ExitCode::SUCCESS
}

// ---------------------------------------------------------------- 原子落盘

static CFIT_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件路径（时间戳 + pid + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, stamp: u128) -> PathBuf {
    loop {
        let nonce = CFIT_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.tmp-{stamp}-{}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

/// 原子写单个文件：同目录唯一临时文件（`create_new` + 写入全量字节 + `sync_all`）
/// → `rename` 替换目标。
///
/// - 目标不是常规文件（目录/符号链接等）⇒ 先拒，不动任何字节；
/// - 写/同步/发布任一步失败 ⇒ 删掉本次临时文件并**保留旧目标字节**。
fn atomic_write_file(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_file_with(dest, bytes, |from, to| std::fs::rename(from, to))
}

/// `atomic_write_file` 的可注入版本（测试用：注入 `rename` 失败）。
fn atomic_write_file_with<R>(dest: &Path, bytes: &[u8], mut rename: R) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let file_name = dest
        .file_name()
        .ok_or_else(|| format!("写 {} 失败：输出路径没有文件名", dest.display()))?
        .to_string_lossy()
        .into_owned();
    // 预检 ①：父路径若存在，必须是目录。
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "写 {} 失败：父路径 {} 不是目录",
                    dest.display(),
                    parent.display()
                ));
            }
            Err(e) => {
                return Err(format!(
                    "写 {} 失败：检查父目录 {} 失败：{e}",
                    dest.display(),
                    parent.display()
                ));
            }
        }
    }
    // 预检 ②：目标要么不存在，要么是常规文件（目录等先拒）。
    match std::fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "写 {} 失败：目标路径不是常规文件，拒绝覆盖",
                dest.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!("写 {} 失败：检查目标路径失败：{e}", dest.display()));
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // ① 同目录唯一临时文件（`create_new` 独占 ⇒ 同名绝不覆盖）。
    let mut tmp = unique_sidecar(dest, &file_name, stamp);
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = unique_sidecar(dest, &file_name, stamp);
            }
            Err(e) => {
                return Err(format!(
                    "写 {} 失败：创建临时文件 {} 失败：{e}",
                    dest.display(),
                    tmp.display()
                ));
            }
        }
    };
    // ② 写入全量字节并 `sync_all`；失败 ⇒ 删临时文件，旧目标原样保留。
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "写 {} 失败：写临时文件 {} 失败：{e}",
            dest.display(),
            tmp.display()
        ));
    }
    // ③ 发布：rename 替换目标；失败 ⇒ 删临时文件，旧目标字节原样保留。
    if let Err(e) = rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写 {} 失败：发布失败：{e}", dest.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rgx_cfit_{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn leftover_names(dir: &Path, keep: &str) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != keep)
            .collect()
    }

    #[test]
    fn atomic_write_replaces_target_and_leaves_no_temp_file() {
        let dir = test_dir("atomic_ok");
        let dest = dir.join("convention.json");
        std::fs::write(&dest, b"old bytes").expect("seed");

        atomic_write_file(&dest, b"new bytes\n").expect("write must succeed");
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "new bytes\n");
        let leftovers = leftover_names(&dir, "convention.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_publish_failure_keeps_old_bytes_and_cleans_temp() {
        let dir = test_dir("atomic_fail");
        let dest = dir.join("convention.json");
        std::fs::write(&dest, b"old json bytes").expect("seed");

        let err = atomic_write_file_with(&dest, b"new json bytes", |_from, _to| {
            Err(std::io::Error::other("injected rename failure"))
        })
        .expect_err("发布失败必须报错");
        assert!(err.contains("convention.json"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "old json bytes",
            "发布失败时旧目标字节必须原样保留"
        );
        let leftovers = leftover_names(&dir, "convention.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");
        assert!(
            leftovers
                .iter()
                .all(|n| !n.contains(".tmp-") && !n.contains(".bak-"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_refuses_a_directory_target() {
        let dir = test_dir("atomic_dir");
        let dest = dir.join("convention.json");
        std::fs::create_dir_all(&dest).expect("mkdir target");

        let err = atomic_write_file(&dest, b"new bytes").expect_err("目录目标必须拒");
        assert!(err.contains("不是常规文件"), "{err}");
        assert!(dest.is_dir(), "目录目标必须原样保留");
        let leftovers = leftover_names(&dir, "convention.json");
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
