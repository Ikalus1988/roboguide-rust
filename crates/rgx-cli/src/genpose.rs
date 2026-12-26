//! `rgx gen poses` —— 生成**独立**的标定/对拍姿态（控制器 `.KL` + 清单）。
//!
//! `scripts/gen_bulk_poses.py` 的 Rust 下沉（ADR-005）。它此前自己在 Python 里重写了
//! 一遍 `Equiv` 的几何（`tool_axes` / `tcp_pos` / `elbow_angle_deg` / `reach_ok`）
//! ——那套几何**已经在** `rgx-kin::equiv` 里，且 `cfit`/`selrate` 用的就是它。
//! 两份几何意味着「采样判可达」与「门禁判可达」可能不一致，而门禁只信 Rust 那份。
//!
//! ## 输出契约（采集链依赖，不许变）
//!
//! - `<out>/index.jsonl`：每行 `{id, group, j_deg, prog, kl}`；
//! - `<out>/<kl>.KL`：控制器侧用 `ktrans` 转 `.pc`；
//! - `<out>/semantic_sheet.md`：给了模型时产出的语义锚点表（给操作员看着填）。
//!
//! ## 输入口径（2026-12-21 issue #167）
//!
//! 本仓口径是「**坏形状报错，不静默回落**」：
//!
//! - `--fit-set` 每行必须是合法 JSON 对象，且带 `j_deg`（6 个**有限**数字）；
//!   缺失/坏类型/长度不符/非有限/非法 JSON 一律 `exit 2`（带 `path:line`），
//!   **不再静默 `continue` 丢点**（静默丢点会让「拟合集排除数」偏小而没人发现）；
//! - `--count` / `--boundary-count` 必须正整数；`--boundary-band` 必须有限且 `> 0`
//!   （`NaN` 会污染分组边界判定 ⇒ 直接拒）。
//!
//! 校验全部发生在**生成/写盘之前** ⇒ 参数或夹具坏了，磁盘上不会有任何产物。
//!
//! ## 输出落盘：staging + 原子发布（issue #167）
//!
//! 旧实现直接往 `--out` 里逐个写 `.KL`/`index.jsonl` ⇒ 中途失败会留下**新旧混合的半套
//! 点集**（写了一半 `.KL`、没有 index、或覆盖了旧点集）。现在：
//!
//! 1. 全部产物先写进 `--out` **同父目录**下的唯一 staging 目录（`.tmp-*`）；
//! 2. 全部写成功才发布：`--out` 已存在 ⇒ 先改名备份（`.bak-*`）⇒ staging `rename` 成
//!    `--out`；
//! 3. 任一步失败 ⇒ 删 staging、把备份 `rename` 回 `--out` ⇒ **旧目录原样保留**，
//!    且不留 `.tmp-*`/`.bak-*` 残留；
//! 4. 成功 ⇒ 删备份。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rgx_kin::posegen::{self, Options};

const USAGE: &str = "usage: rgx gen poses --out <dir> [--count N] [--seed N] [--boundary-band <deg>] \
    [--boundary-count N] [--fit-set <jsonl>] [--limits <json>] [--model <equiv.json>] \
    [--groups a,b] [--dry-run]";

/// `--count` 上限：posegen 程序名要遵守团队约定 ≤12 字符（head + 序号）。
/// 超限静默生成会让程序名越过控制器/团队契约；在解析处直接拒绝而不是产出非法名。
const MAX_COUNT: usize = 100_000;

pub fn run(args: &[&str]) -> ExitCode {
    let mut out: Option<String> = None;
    let mut fit_set: Option<String> = None;
    let mut limits: Option<String> = None;
    let mut model: Option<String> = None;
    let mut dry_run = false;
    let mut opts = Options::default();

    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out = Some((*v).to_string()),
                    None => return usage("--out needs a directory"),
                }
            }
            "--count" => {
                i += 1;
                // ⚠ 必须是**正**整数：`0` 会让 bulk 组空、pair 组退化成默认值，
                //   与「用户想要 1000 个点」的意图不符 ⇒ 直接拒（issue #167）。
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) if v > 0 && v <= MAX_COUNT => opts.count = v,
                    Some(v) if v > MAX_COUNT => {
                        return usage(&format!(
                            "--count {v} exceeds the maximum {MAX_COUNT}（程序名 ≤12 字符，序号位数随 count 增长）"
                        ));
                    }
                    _ => return usage("--count needs a positive integer"),
                }
            }
            "--seed" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u64>().ok()) {
                    Some(v) => opts.seed = v,
                    None => return usage("--seed needs an integer"),
                }
            }
            "--boundary-band" => {
                i += 1;
                // ⚠ 必须有限且 > 0：`NaN` 会让「|肘角| ≤ band」的比较全假 ⇒ 分组边界判定
                //   整个失真（issue #167）。
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) if v.is_finite() && v > 0.0 => opts.boundary_band = v,
                    _ => return usage("--boundary-band needs a finite positive number of degrees"),
                }
            }
            "--boundary-count" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) if v > 0 => opts.boundary_count = v,
                    _ => return usage("--boundary-count needs a positive integer"),
                }
            }
            "--fit-set" => {
                i += 1;
                match args.get(i) {
                    Some(v) => fit_set = Some((*v).to_string()),
                    None => return usage("--fit-set needs a JSONL path"),
                }
            }
            "--limits" => {
                i += 1;
                match args.get(i) {
                    Some(v) => limits = Some((*v).to_string()),
                    None => return usage("--limits needs a JSON path"),
                }
            }
            "--model" => {
                i += 1;
                match args.get(i) {
                    Some(v) => model = Some((*v).to_string()),
                    None => return usage("--model needs an equiv model JSON"),
                }
            }
            "--groups" => {
                i += 1;
                match args.get(i) {
                    Some(v) => {
                        opts.groups = v
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        let known = posegen::known_groups();
                        let bad: Vec<&String> = opts
                            .groups
                            .iter()
                            .filter(|g| !known.contains(&g.as_str()))
                            .collect();
                        if !bad.is_empty() {
                            return usage(&format!(
                                "unknown group(s) {:?}; known: {}",
                                bad,
                                known.join(", ")
                            ));
                        }
                    }
                    None => return usage("--groups needs a comma-separated list"),
                }
            }
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => return usage(&format!("unknown argument '{other}'")),
        }
        i += 1;
    }

    let Some(out) = out else {
        return usage("--out is required");
    };

    // 拟合集（要排除的点）：**严格校验**，坏行报错不静默丢点（issue #167）
    let mut fit_poses: Vec<[f64; 6]> = Vec::new();
    if let Some(path) = &fit_set {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            // 只跳空行；其它任何一行都必须是好点
            if line.is_empty() {
                continue;
            }
            let lineno = n + 1;
            let v: serde_json::Value = match serde_json::from_str(line) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("{path}:{lineno}: not JSON ({e})");
                    return ExitCode::from(2);
                }
            };
            if !v.is_object() {
                eprintln!("{path}:{lineno}: expected a JSON object");
                return ExitCode::from(2);
            }
            let Some(arr) = v.get("j_deg").and_then(|x| x.as_array()) else {
                eprintln!("{path}:{lineno}: missing or non-array \"j_deg\"");
                return ExitCode::from(2);
            };
            if arr.len() != 6 {
                eprintln!(
                    "{path}:{lineno}: \"j_deg\" must have 6 numbers, got {}",
                    arr.len()
                );
                return ExitCode::from(2);
            }
            let mut j = [0.0f64; 6];
            for (k, x) in arr.iter().enumerate() {
                let Some(f) = x.as_f64() else {
                    eprintln!("{path}:{lineno}: \"j_deg\"[{k}] is not a number");
                    return ExitCode::from(2);
                };
                if !f.is_finite() {
                    eprintln!("{path}:{lineno}: \"j_deg\"[{k}] is not finite");
                    return ExitCode::from(2);
                }
                j[k] = f;
            }
            fit_poses.push(j);
        }
        eprintln!("拟合集排除：{} 个点（来自 {path}）", fit_poses.len());
    }

    // 限位（单轴盒子 + 耦合窗口；坏形状直接报错，不静默回落）
    if let Some(path) = &limits {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        match posegen::parse_limits_json(&text) {
            Ok(l) => {
                if !l.couplings.is_empty() {
                    for c in &l.couplings {
                        println!("  耦合限位：{}", c.describe());
                    }
                }
                opts.limits = Some(l.joints);
                opts.couplings = l.couplings;
            }
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::from(2);
            }
        }
    }

    // 模型（给了才能算判别边界 + 可达过滤）
    if let Some(path) = &model {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        match rgx_kin::equiv::EquivModel::from_json(&text) {
            Ok(m) => opts.model = Some(m),
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::from(2);
            }
        }
    }

    let result = posegen::generate(&opts, &fit_poses);
    let total = result.poses.len();
    println!(
        "生成 {total} 个独立点（分组：{}）",
        posegen::format_groups(&result.per_group)
    );
    println!(
        "  各轴最大幅值（**限位未知，须对手册核**）：{}",
        result.amplitude_summary()
    );
    let (lo, hi) = result.time_estimate();
    println!("  时段估算：{total} 姿 × 3~10s ≈ {lo}~{hi} 分钟（单线程控制器）");
    println!(
        "  落在拟合集里被排除：{}；组内重复被去重：{}；物理不可达被丢弃：{}；耦合包络外被丢弃：{}；限位夹紧：{}",
        result.stats.dup_fit,
        result.stats.dup_in_group,
        result.stats.unreachable,
        result.stats.coupling_out,
        result.stats.clamped.len()
    );
    if opts.model.is_none() {
        println!("  ⚠ 没给 --model ⇒ **没做可达性过滤**（不猜）：采回来看见「没到位」先怀疑这一点");
    }
    if !result.stats.clamped.is_empty() {
        println!("  ⚠ 以下点被限位夹过（需人工核对）：");
        for (id, axes) in result.stats.clamped.iter().take(10) {
            println!("     {id}: {axes:?}");
        }
    }
    if total == 0 {
        eprintln!("FAIL 没有可用的点");
        return ExitCode::FAILURE;
    }

    if dry_run {
        return ExitCode::SUCCESS;
    }

    // 全部产物先进内存 ⇒ 一次性发布（staging → rename 切换）
    let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(result.poses.len() + 2);
    for p in &result.poses {
        files.push((format!("{}.KL", p.kl), result.kl_source(p).into_bytes()));
    }
    files.push(("index.jsonl".to_string(), result.index_jsonl().into_bytes()));
    let sheet = result.semantic_sheet(opts.model.as_ref());
    if let Some(s) = &sheet {
        files.push(("semantic_sheet.md".to_string(), s.clone().into_bytes()));
    }

    let dir = Path::new(&out);
    if let Err(e) = publish_dir_atomic(dir, &files) {
        match e {
            PublishError::Preflight(msg) => {
                eprintln!("{msg}");
                return ExitCode::from(2);
            }
            PublishError::Failed(msg) => {
                eprintln!("{msg}");
                return ExitCode::FAILURE;
            }
        }
    }
    println!(
        "wrote {} + {total} 个 .KL",
        dir.join("index.jsonl").display()
    );
    if sheet.is_some() {
        println!(
            "wrote {}（语义锚点实验用）",
            dir.join("semantic_sheet.md").display()
        );
    }

    println!(
        "控制器侧：逐个 .KL 用 ktrans 转 .pc，再按 scripts/kin_calib_sample.py 的 readback 读回；\n\
         \x20         回读 jsonl 交给 `rgx kin selrate --samples … --equiv … --convention … --json`\n\
         \x20         ⇒ model_ok / model_ori_ok 就是 FK 精度（门：位置 ≤0.05mm、姿态 ≤0.01°）。"
    );
    ExitCode::SUCCESS
}

fn usage(msg: &str) -> ExitCode {
    eprintln!("{msg}\n{USAGE}");
    ExitCode::from(2)
}

/// 输出发布失败：`Preflight` = 预检就拒绝（**一个文件都没动**）；`Failed` = 写盘/发布失败。
#[derive(Debug)]
enum PublishError {
    Preflight(String),
    Failed(String),
}

/// 把一批文件原子地发布到 `out` **目录**。
///
/// 流程见模块文档：staging（`.tmp-*`）→ 备份旧目录（`.bak-*`）→ `rename` 切换 →
/// 删备份。任一步失败 ⇒ 旧目录原样保留、无残留。
fn publish_dir_atomic(out: &Path, files: &[(String, Vec<u8>)]) -> Result<(), PublishError> {
    publish_dir_atomic_inner(
        out,
        files,
        |from, to| std::fs::rename(from, to),
        |path, bytes| std::fs::write(path, bytes),
    )
}

/// `publish_dir_atomic` 的可注入版本（测试用：注入 `rename`/`write` 失败）。
fn publish_dir_atomic_inner<R, W>(
    out: &Path,
    files: &[(String, Vec<u8>)],
    mut rename: R,
    mut write: W,
) -> Result<(), PublishError>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    W: FnMut(&Path, &[u8]) -> std::io::Result<()>,
{
    // ① 预检：`out` 若已存在（跟随符号链接）必须是一个目录，否则直接拒绝、不动任何文件
    let resolved = match std::fs::canonicalize(out) {
        Ok(p) => Some(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(PublishError::Preflight(format!(
                "cannot inspect {}: {e}",
                out.display()
            )));
        }
    };
    if let Some(p) = &resolved
        && !p.is_dir()
    {
        return Err(PublishError::Preflight(format!(
            "{} 已存在且不是目录；--out 必须是一个目录",
            out.display()
        )));
    }
    // 符号链接 ⇒ 落到真实路径（保持旧行为：写进链接指向的目录）
    let target: PathBuf = resolved.unwrap_or_else(|| out.to_path_buf());
    // 预检：文件名不许带路径分隔符（防越界写）
    for (name, _) in files {
        if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err(PublishError::Preflight(format!(
                "非法输出文件名 {name:?}（不许含路径分隔符）"
            )));
        }
    }

    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    if let Err(e) = std::fs::create_dir_all(&parent) {
        return Err(PublishError::Failed(format!(
            "cannot create {}: {e}",
            parent.display()
        )));
    }
    let base = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".to_string());
    let stamp = unique_stamp();

    // ② 唯一 staging 目录（同父目录 ⇒ 同一文件系统 ⇒ rename 一定可用）
    let Some(staging) = unique_sidecar(&parent, &base, "tmp", &stamp) else {
        return Err(PublishError::Failed(format!(
            "cannot create a unique staging directory in {}",
            parent.display()
        )));
    };
    if let Err(e) = std::fs::create_dir(&staging) {
        return Err(PublishError::Failed(format!(
            "cannot create staging directory {}: {e}",
            staging.display()
        )));
    }

    // ③ 全部写进 staging；任何一步失败 ⇒ 删 staging，`out` 原样不动
    for (name, bytes) in files {
        let path = staging.join(name);
        if let Err(e) = write(&path, bytes) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(PublishError::Failed(format!(
                "cannot write {}: {e}",
                path.display()
            )));
        }
    }

    // ④ 发布：旧目录先改名备份，再把 staging rename 成 `out`
    let backup = match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.is_dir() => match unique_sidecar(&parent, &base, "bak", &stamp) {
            Some(p) => Some(p),
            None => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(PublishError::Failed(format!(
                    "cannot create a unique backup directory in {}",
                    parent.display()
                )));
            }
        },
        _ => None,
    };
    if let Some(bak) = &backup
        && let Err(e) = rename(&target, bak)
    {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(PublishError::Failed(format!(
            "cannot back up existing output directory {}: {e}",
            out.display()
        )));
    }
    if let Err(e) = rename(&staging, &target) {
        let mut msg = format!("cannot publish output directory {}: {e}", out.display());
        if let Some(bak) = &backup
            && let Err(rb) = rename(bak, &target)
        {
            msg.push_str(&format!(
                "；恢复旧目录 {} 失败：{rb}（旧数据仍在 {}）",
                out.display(),
                bak.display()
            ));
        }
        let _ = std::fs::remove_dir_all(&staging);
        return Err(PublishError::Failed(msg));
    }

    // ⑤ 成功 ⇒ 删备份（删不掉只告警：数据已经发布成功，不能谎报失败）
    if let Some(bak) = &backup
        && let Err(e) = std::fs::remove_dir_all(bak)
    {
        eprintln!(
            "warning: 旧输出目录备份 {} 删除失败：{e}（可手动清理）",
            bak.display()
        );
    }
    Ok(())
}

/// 唯一标记：进程号 + 纳秒时间戳（同一进程内多次调用也不会撞）。
fn unique_stamp() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{}", std::process::id(), nanos)
}

/// 同父目录下的唯一 `.{base}.{kind}-{stamp}-{n}`（`kind` = `tmp` / `bak`）。
fn unique_sidecar(parent: &Path, base: &str, kind: &str, stamp: &str) -> Option<PathBuf> {
    for n in 0..1000u32 {
        let p = parent.join(format!(".{base}.{kind}-{stamp}-{n}"));
        if !p.exists() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    //! 原子发布的**失败注入**判据（CLI 级跑不到「写到一半失败」这一步，
    //! 所以在实现层注入 `write`/`rename` 失败，断言旧目录原样保留 + 无残留）。
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("rgx-genpose-unit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("create tmp");
        d
    }

    fn sidecars(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-") || n.contains(".bak-"))
            .collect();
        v.sort();
        v
    }

    fn seed_old(dir: &Path) {
        std::fs::create_dir_all(dir).expect("create out");
        std::fs::write(dir.join("index.jsonl"), b"OLD\n").expect("seed index");
        std::fs::write(dir.join("old.KL"), b"OLDKL\n").expect("seed kl");
    }

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("a.KL".to_string(), b"NEW-A\n".to_vec()),
            ("index.jsonl".to_string(), b"NEW-IDX\n".to_vec()),
        ]
    }

    #[test]
    fn a_write_failure_keeps_the_old_directory_and_leaves_no_residue() {
        let parent = tmp_dir("write-fail");
        let out = parent.join("out");
        seed_old(&out);
        let err = publish_dir_atomic_inner(
            &out,
            &files(),
            |from, to| std::fs::rename(from, to),
            |path, bytes| {
                if path.ends_with("index.jsonl") {
                    Err(std::io::Error::other("injected write failure"))
                } else {
                    std::fs::write(path, bytes)
                }
            },
        )
        .expect_err("写盘失败必须返回 Err");
        assert!(matches!(err, PublishError::Failed(_)), "{err:?}");
        assert!(
            matches!(&err, PublishError::Failed(m) if m.contains("cannot write")),
            "错误信息必须说明写失败：{err:?}"
        );
        assert_eq!(
            std::fs::read(out.join("index.jsonl")).expect("old index"),
            b"OLD\n",
            "旧目录必须原样保留"
        );
        assert_eq!(
            std::fs::read(out.join("old.KL")).expect("old kl"),
            b"OLDKL\n"
        );
        assert!(
            sidecars(&parent).is_empty(),
            "不得留残留：{:?}",
            sidecars(&parent)
        );
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn a_publish_rename_failure_rolls_the_old_directory_back() {
        let parent = tmp_dir("publish-fail");
        let out = parent.join("out");
        seed_old(&out);
        let err = publish_dir_atomic_inner(
            &out,
            &files(),
            |from, to| {
                let from_name = from
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if from_name.contains(".tmp-") {
                    return Err(std::io::Error::other("injected publish failure"));
                }
                std::fs::rename(from, to)
            },
            |path, bytes| std::fs::write(path, bytes),
        )
        .expect_err("发布 rename 失败必须返回 Err");
        assert!(matches!(err, PublishError::Failed(_)), "{err:?}");
        assert_eq!(
            std::fs::read(out.join("index.jsonl")).expect("restored index"),
            b"OLD\n",
            "旧目录必须被恢复"
        );
        assert_eq!(
            std::fs::read(out.join("old.KL")).expect("restored kl"),
            b"OLDKL\n"
        );
        assert!(
            sidecars(&parent).is_empty(),
            "不得留残留：{:?}",
            sidecars(&parent)
        );
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn a_successful_publish_replaces_the_old_directory_atomically() {
        let parent = tmp_dir("success");
        let out = parent.join("out");
        seed_old(&out);
        publish_dir_atomic(&out, &files()).expect("发布必须成功");
        assert_eq!(
            std::fs::read(out.join("index.jsonl")).expect("new index"),
            b"NEW-IDX\n"
        );
        assert!(out.join("a.KL").exists(), "新 .KL 必须在");
        assert!(
            !out.join("old.KL").exists(),
            "旧文件不许残留（新目录整体替换）"
        );
        assert!(
            sidecars(&parent).is_empty(),
            "不得留残留：{:?}",
            sidecars(&parent)
        );
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn an_out_path_that_is_a_file_is_a_preflight_error_and_nothing_is_touched() {
        let parent = tmp_dir("preflight");
        let out = parent.join("out");
        std::fs::write(&out, b"I AM A FILE").expect("write file");
        let err = publish_dir_atomic(&out, &files()).expect_err("out 是文件必须报错");
        assert!(matches!(err, PublishError::Preflight(_)), "{err:?}");
        assert_eq!(
            std::fs::read(&out).expect("read file"),
            b"I AM A FILE",
            "文件必须原样保留"
        );
        assert!(
            sidecars(&parent).is_empty(),
            "不得留残留：{:?}",
            sidecars(&parent)
        );
        let _ = std::fs::remove_dir_all(&parent);
    }
}
