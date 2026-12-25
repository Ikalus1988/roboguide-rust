//! `rgx compat ls|scan`：直接问「这份（或这一堆）`.ls` 的 RG 装载器收不收」。
//!
//! 为什么要有这两条命令：判据此前只活在 `rgx emit ls`（判**自己要产出的**字节）与
//! `rgx diff-rg`（判对拍流程）里。人手里拿着一份**磁盘上现成的** `.ls`（控制器备份里
//! 扒的、客户发的、旧版 rgx 产的）时无处可问，只能先 `emit` 一遍——那判的是新产物不是
//! 手上这份。真实场景更常见的是「拿到一个备份目录，里几百份 `.ls`，先要知道哪几份会被拒」
//! ⇒ `scan` 递归批扫。
//!
//! 判据**只调** `rgx_fmt::emit::rg_compat_bytes_named`（唯一实现，见
//! `docs/rg-accept-rules.md`）；本文件只做「读文件 → 传文件名 → 打印」，不许另写一套检查。
//!
//! 退出码（两条子命令一致）：`0`=可装载（scan：全部），`1`=装不进（scan：有），
//! `2`=用法/读文件错/扫不到东西（不出结论）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};

const USAGE: &str = "usage: rgx compat ls <program.ls> [--name <PROG>] [--json]";
const SCAN_USAGE: &str = "usage: rgx compat scan <dir|file> [--baseline <json>] [--json]";
/// 登记基线 schema（与 `scripts/gate_core.py` 的 `--write-compat-baseline` 同口径）。
const COMPAT_BASELINE_SCHEMA: &str = "rgx/compat-baseline/v0.1";

/// 命令行选项。
#[derive(Debug, Default)]
struct Opts {
    /// 期望程序名（`--name`）；不给就用文件名 stem。
    name: Option<String>,
    json: bool,
}

/// `rgx compat ls <program.ls> [--name <PROG>] [--json]`（薄壳：读字节 → 判 → 打印）。
pub fn run(spec: &Path, args: &[&str]) -> ExitCode {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let bytes = match std::fs::read(spec) {
        Ok(b) => b,
        Err(e) => {
            // 读不到就不是「装不进」——不产生半份结论，走用法/输入错。
            eprintln!("cannot read {}: {e}", spec.display());
            return ExitCode::from(2);
        }
    };
    // 期望程序名：`--name` 优先，否则文件名去扩展名（`RGXOK01.LS` ⇒ `RGXOK01`）。
    let program = opts.name.or_else(|| {
        spec.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
    });
    let compat = rgx_fmt::emit::rg_compat_bytes_named(&bytes, program.as_deref());

    if opts.json {
        println!(
            "{}",
            report_json(spec, program.as_deref(), bytes.len(), &compat)
        );
    } else {
        print_report(spec, program.as_deref(), bytes.len(), &compat);
    }
    ExitCode::from(if compat.loadable { 0 } else { 1 })
}

/// JSON 形态：`{program, bytes, crlf_only, loadable, codes, reasons}`。
///
/// `program` 是**本判据用的期望程序名**（`--name` 或文件名 stem）——对拍失败时
/// `reasons` 里会同时写明实际的 `/PROG` 名，两边都能看见。
fn report_json(
    spec: &Path,
    program: Option<&str>,
    bytes: usize,
    compat: &rgx_fmt::emit::RgCompat,
) -> Value {
    json!({
        "path": spec.display().to_string(),
        "program": program.unwrap_or_default(),
        "bytes": bytes,
        "crlf_only": compat.crlf_only(),
        "loadable": compat.loadable,
        "codes": compat.codes,
        "reasons": compat.reasons,
    })
}

/// 人读形态：一行结论 + 逐条原因（原因**原样**来自判据，不在这里改写措辞）。
fn print_report(
    spec: &Path,
    program: Option<&str>,
    bytes: usize,
    compat: &rgx_fmt::emit::RgCompat,
) {
    println!(
        "compat: {}  bytes={}  期望程序名={}",
        spec.display(),
        bytes,
        program.unwrap_or("（文件名无 stem）")
    );
    println!(
        "行尾      {}",
        if compat.crlf_only() {
            "纯 CRLF"
        } else {
            "不是纯 CRLF（见下面原因）"
        }
    );
    if compat.loadable {
        println!("结论      RG 装载器接受（loadable=true，0 条原因）");
    } else {
        println!(
            "结论      装不进 ROBOGUIDE（{} 条原因）",
            compat.reasons.len()
        );
        for r in &compat.reasons {
            println!("          - {r}");
        }
        println!("错因码    {}", compat.codes.join(", "));
    }
    // 不许夸大：这条判的是「装载器接受」，不是「程序能跑」（docs/rg-accept-rules.md §6）。
    println!(
        "note: 只判「装载器接受」，不等于「程序能跑」（ASCII 装载器注册的程序 RUN 即 ABORTED）"
    );
}

/// 解析选项（`--name <PROG>` / `--json`）。
fn parse_args(args: &[&str]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--name" | "-n" => {
                i += 1;
                opts.name = Some(
                    args.get(i)
                        .ok_or("--name needs the program name (e.g. RGXOK01)")?
                        .to_string(),
                );
            }
            "--json" => opts.json = true,
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }
    Ok(opts)
}

// ─────────────────────────────────────────────────────────────────────────────
// `rgx compat scan <dir|file>`：一个控制器备份目录一次问完。
// ─────────────────────────────────────────────────────────────────────────────

/// 一份文件的扫描结果。
struct ScanItem {
    /// 展示用路径（相对扫描根；单文件输入就是它自己）。
    shown: String,
    /// 相对扫描根的归一化路径（`\` → `/`），基线比对用。
    rel: String,
    path: String,
    program: String,
    loadable: bool,
    codes: Vec<&'static str>,
}

/// `scan` 的选项。
#[derive(Debug, Default)]
struct ScanOpts {
    json: bool,
    baseline: Option<PathBuf>,
}

/// `rgx compat scan <dir|file> [--baseline <json>] [--json]`（递归找 `*.ls` / `*.LS`）。
pub fn run_scan(spec: &Path, args: &[&str]) -> ExitCode {
    let opts = match parse_scan_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{SCAN_USAGE}");
            return ExitCode::from(2);
        }
    };
    let json_out = opts.json;
    let files = match collect_ls_files(spec) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if files.is_empty() {
        // **没扫到 ≠ 全部装得进**：空结果不许报 0（同 `rgx check` 的「没查 ≠ 没事」）。
        eprintln!(
            "{} 下没有扫到 .ls 文件（空扫描不算「全部可装载」）",
            spec.display()
        );
        if json_out {
            println!(
                "{}",
                json!({"scanned": 0, "loadable": 0, "not_loadable": 0, "items": []})
            );
        }
        return ExitCode::from(2);
    }

    let mut items: Vec<ScanItem> = Vec::with_capacity(files.len());
    for path in &files {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                // 读不到就不是「装不进」——不产生半份结论。
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        let program = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let compat = rgx_fmt::emit::rg_compat_bytes_named(&bytes, Some(&program));
        let shown = if spec.is_file() {
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            path.strip_prefix(spec)
                .unwrap_or(path)
                .display()
                .to_string()
        };
        let rel = normalize_rel_path(&shown);
        items.push(ScanItem {
            shown,
            rel,
            path: path.display().to_string(),
            program,
            loadable: compat.loadable,
            codes: compat.codes,
        });
    }

    let total = items.len();
    let loadable = items.iter().filter(|i| i.loadable).count();
    let not_loadable = total - loadable;

    // 基线在输出任何结论前加载；坏基线走 exit 2（不产生半份结论）。
    let baseline_diff = match &opts.baseline {
        None => None,
        Some(path) => {
            let baseline = match load_compat_baseline(path) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("cannot use baseline {}: {e}", path.display());
                    return ExitCode::from(2);
                }
            };
            let diff = compare_compat_baseline(&baseline, &items);
            Some((path, diff))
        }
    };

    if json_out {
        let mut value = json!({
            "scanned": total,
            "loadable": loadable,
            "not_loadable": not_loadable,
            "items": items.iter().map(|i| json!({
                "path": i.path,
                "program": i.program,
                "loadable": i.loadable,
                "codes": i.codes,
            })).collect::<Vec<_>>(),
        });
        if let Some((path, diff)) = &baseline_diff {
            value["baseline_diff"] = baseline_diff_json(diff, path, total);
        }
        println!("{value}");
    } else {
        println!("compat scan: {}（递归 *.ls / *.LS）", spec.display());
        println!("共 {total} 份：可装载 {loadable} / 不可装载 {not_loadable}");
        if not_loadable > 0 {
            println!("不可装载：");
            for i in items.iter().filter(|i| !i.loadable) {
                println!("  - {:<40} {}", i.shown, i.codes.join(", "));
            }
            // 同一错因码合并计数（BTreeMap 保序：输出稳定，便于对拍/粘贴）。
            let mut tally: BTreeMap<&str, usize> = BTreeMap::new();
            for i in items.iter().filter(|i| !i.loadable) {
                for c in &i.codes {
                    *tally.entry(c).or_insert(0) += 1;
                }
            }
            let summary: Vec<String> = tally.iter().map(|(c, n)| format!("{c} × {n}")).collect();
            if !summary.is_empty() {
                println!("错因码汇总：{}", summary.join("、"));
            }
        }
        if let Some((path, diff)) = &baseline_diff {
            print_baseline_diff(diff, path);
        }
        println!(
            "note: 只判「装载器接受」，不等于「程序能跑」（ASCII 装载器注册的程序 RUN 即 ABORTED）"
        );
    }
    if let Some((_, diff)) = &baseline_diff {
        // 带 --baseline：判的是「新增拒收回归」（含全缺失/基线不可信），不是「当前有没有拒收」。
        return ExitCode::from(if diff.ok { 0 } else { 1 });
    }
    ExitCode::from(if not_loadable == 0 { 0 } else { 1 })
}

/// 解析 `scan` 的选项：`--json` / `--baseline <json>`。
fn parse_scan_args(args: &[&str]) -> Result<ScanOpts, String> {
    let mut opts = ScanOpts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--json" => opts.json = true,
            "--baseline" => {
                i += 1;
                opts.baseline = Some(PathBuf::from(
                    args.get(i).ok_or("--baseline needs a baseline JSON path")?,
                ));
            }
            other => return Err(format!("unknown flag {other}")),
        }
        i += 1;
    }
    Ok(opts)
}

// ─────────────────────────────────────────────────────────────────────────────
// `--baseline <json>`：compat 假拒收回归（#275 回归面）
//
// 基线 schema 与 `scripts/gate_core.py --write-compat-baseline` 一致（
// `rgx/compat-baseline/v0.1`）。判定只在这里做一份，gate_core 只负责编排/呈现。
// ─────────────────────────────────────────────────────────────────────────────

/// 基线里一份文件的登记状态。
struct BaselineEntry {
    loadable: bool,
    codes: Vec<String>,
}

/// 解析后的登记基线。
struct CompatBaseline {
    files: BTreeMap<String, BaselineEntry>,
}

/// 一条回归/解决记录（机器可读）。
struct DiffReject {
    path: String,
    program: String,
    codes: Vec<String>,
}

/// 一份「两侧都在、loadable 未变但 codes 变了」的记录。
struct DiffChanged {
    path: String,
    before_loadable: bool,
    after_loadable: bool,
    before_codes: Vec<String>,
    after_codes: Vec<String>,
}

/// 基线比对结果（`ok=false` ⇒ 回归门应 exit 1）。
struct BaselineDiff {
    ok: bool,
    all_missing: bool,
    baseline_files: usize,
    added: Vec<String>,
    missing: Vec<String>,
    new_rejects: Vec<DiffReject>,
    resolved_rejects: Vec<DiffReject>,
    changed: Vec<DiffChanged>,
}

/// 归一化相对路径：`\` → `/`，去掉开头的 `./`。
fn normalize_rel_path(s: &str) -> String {
    let mut out = s.replace('\\', "/");
    while let Some(stripped) = out.strip_prefix("./") {
        out = stripped.to_string();
    }
    out
}

/// 读取并严格校验基线 JSON（坏基线走 exit 2，不静默当成空基线）。
fn load_compat_baseline(path: &Path) -> Result<CompatBaseline, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("cannot read baseline: {e}"))?;
    let value: Value =
        serde_json::from_str(&raw).map_err(|e| format!("baseline is not valid JSON: {e}"))?;
    parse_compat_baseline(&value)
}

fn parse_compat_baseline(value: &Value) -> Result<CompatBaseline, String> {
    let obj = value.as_object().ok_or("baseline must be a JSON object")?;
    match obj.get("schema").and_then(|v| v.as_str()) {
        Some(COMPAT_BASELINE_SCHEMA) => {}
        Some(other) => {
            return Err(format!(
                "unsupported schema '{other}' (expected '{COMPAT_BASELINE_SCHEMA}')"
            ));
        }
        None => {
            return Err(format!(
                "missing string field 'schema' (expected '{COMPAT_BASELINE_SCHEMA}')"
            ));
        }
    }
    let scan_root = obj.get("scan_root").and_then(|v| v.as_str()).unwrap_or("");
    if scan_root.trim().is_empty() {
        return Err("baseline.scan_root 缺失或为空（无法确认基线来源）".to_string());
    }
    let files = obj
        .get("files")
        .and_then(|v| v.as_object())
        .ok_or("field 'files' must be an object")?;
    if files.is_empty() {
        return Err("baseline.files 缺失或为空，无从比对".to_string());
    }
    let mut map: BTreeMap<String, BaselineEntry> = BTreeMap::new();
    for (key, val) in files {
        let entry = val
            .as_object()
            .ok_or_else(|| format!("files['{key}'] must be an object"))?;
        let loadable = entry
            .get("loadable")
            .and_then(|v| v.as_bool())
            .ok_or_else(|| format!("files['{key}'].loadable must be a boolean"))?;
        let codes = match entry.get("codes") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(arr)) => {
                let mut out = Vec::with_capacity(arr.len());
                for (i, c) in arr.iter().enumerate() {
                    let s = c
                        .as_str()
                        .ok_or_else(|| format!("files['{key}'].codes[{i}] must be a string"))?;
                    out.push(s.to_string());
                }
                out
            }
            Some(_) => return Err(format!("files['{key}'].codes must be an array")),
        };
        let norm = normalize_rel_path(key);
        if map
            .insert(norm.clone(), BaselineEntry { loadable, codes })
            .is_some()
        {
            return Err(format!(
                "duplicate baseline path after normalization: {norm}"
            ));
        }
    }
    // 计数校验：writer 保证 loadable + not_loadable == files 总数；不等说明被手改/损坏。
    let declared_l = obj
        .get("loadable")
        .and_then(|v| v.as_u64())
        .ok_or("baseline.loadable must be a non-negative integer")?;
    let declared_n = obj
        .get("not_loadable")
        .and_then(|v| v.as_u64())
        .ok_or("baseline.not_loadable must be a non-negative integer")?;
    if declared_l + declared_n != map.len() as u64 {
        return Err(format!(
            "baseline loadable+not_loadable={} 与 files 数 {} 不符",
            declared_l + declared_n,
            map.len()
        ));
    }
    Ok(CompatBaseline { files: map })
}

/// 逐份比对：新增拒收 = 基线 loadable=true → 现状 false（#275 回归面）。
fn compare_compat_baseline(baseline: &CompatBaseline, items: &[ScanItem]) -> BaselineDiff {
    let cur: BTreeMap<&str, &ScanItem> = items.iter().map(|i| (i.rel.as_str(), i)).collect();
    let mut added: Vec<String> = cur
        .keys()
        .filter(|k| !baseline.files.contains_key(**k))
        .map(|k| (*k).to_string())
        .collect();
    added.sort();
    let mut missing: Vec<String> = Vec::new();
    let mut new_rejects: Vec<DiffReject> = Vec::new();
    let mut resolved_rejects: Vec<DiffReject> = Vec::new();
    let mut changed: Vec<DiffChanged> = Vec::new();
    for (rel, base) in &baseline.files {
        match cur.get(rel.as_str()) {
            None => missing.push(rel.clone()),
            Some(item) => {
                let cur_codes: Vec<String> = item.codes.iter().map(|c| (*c).to_string()).collect();
                if base.loadable && !item.loadable {
                    new_rejects.push(DiffReject {
                        path: rel.clone(),
                        program: item.program.clone(),
                        codes: cur_codes,
                    });
                } else if !base.loadable && item.loadable {
                    resolved_rejects.push(DiffReject {
                        path: rel.clone(),
                        program: item.program.clone(),
                        codes: cur_codes,
                    });
                } else if cur_codes != base.codes {
                    changed.push(DiffChanged {
                        path: rel.clone(),
                        before_loadable: base.loadable,
                        after_loadable: item.loadable,
                        before_codes: base.codes.clone(),
                        after_codes: cur_codes,
                    });
                }
            }
        }
    }
    missing.sort();
    new_rejects.sort_by(|a, b| a.path.cmp(&b.path));
    resolved_rejects.sort_by(|a, b| a.path.cmp(&b.path));
    changed.sort_by(|a, b| a.path.cmp(&b.path));
    let total = baseline.files.len();
    let all_missing = total > 0 && missing.len() == total;
    let ok = !all_missing && new_rejects.is_empty();
    BaselineDiff {
        ok,
        all_missing,
        baseline_files: total,
        added,
        missing,
        new_rejects,
        resolved_rejects,
        changed,
    }
}

fn baseline_diff_json(diff: &BaselineDiff, baseline_path: &Path, scanned: usize) -> Value {
    json!({
        "baseline": baseline_path.display().to_string(),
        "ok": diff.ok,
        "all_missing": diff.all_missing,
        "baseline_files": diff.baseline_files,
        "added": diff.added,
        "missing": diff.missing,
        "new_rejects": diff.new_rejects.iter().map(|r| json!({
            "path": r.path,
            "program": r.program,
            "codes": r.codes,
        })).collect::<Vec<_>>(),
        "resolved_rejects": diff.resolved_rejects.iter().map(|r| json!({
            "path": r.path,
            "program": r.program,
            "codes": r.codes,
        })).collect::<Vec<_>>(),
        "changed": diff.changed.iter().map(|c| json!({
            "path": c.path,
            "before_loadable": c.before_loadable,
            "after_loadable": c.after_loadable,
            "before_codes": c.before_codes,
            "after_codes": c.after_codes,
        })).collect::<Vec<_>>(),
        "summary": {
            "baseline_files": diff.baseline_files,
            "scanned": scanned,
            "added": diff.added.len(),
            "missing": diff.missing.len(),
            "new_rejects": diff.new_rejects.len(),
            "resolved_rejects": diff.resolved_rejects.len(),
            "changed": diff.changed.len(),
        },
    })
}

fn print_baseline_diff(diff: &BaselineDiff, baseline_path: &Path) {
    println!("baseline 对比：{}", baseline_path.display());
    println!(
        "基线文件 {} / 新增 {} / 缺失 {} / 新增拒收 {} / 解决拒收 {} / 码变化 {}",
        diff.baseline_files,
        diff.added.len(),
        diff.missing.len(),
        diff.new_rejects.len(),
        diff.resolved_rejects.len(),
        diff.changed.len()
    );
    if diff.all_missing {
        println!(
            "全缺失：基线 {} 份在现状扫描里一个都没命中（判据自己失灵）",
            diff.baseline_files
        );
    }
    if !diff.new_rejects.is_empty() {
        println!("新增拒收（回归）：");
        for r in &diff.new_rejects {
            println!("  - {:<40} codes={}", r.path, r.codes.join(","));
        }
    }
    if !diff.missing.is_empty() && !diff.all_missing {
        println!("缺失（基线有、现状扫不到；部分缺失不单独判 FAIL）：");
        for m in &diff.missing {
            println!("  - {m}");
        }
    }
    println!("note: 带 --baseline 时退出码判「新增拒收回归」；基线已有的拒收不判 1。");
}

/// 扫描根下所有 `.ls`（大小写不敏感）文件；输入本身是文件就直接用它。
///
/// 不跟符号链接目录（`read_dir` 的 `file_type` 对链接给的是 `symlink`）——批扫一个
/// 大目录时不能因为一条环链把内存吃光。
fn collect_ls_files(spec: &Path) -> Result<Vec<PathBuf>, String> {
    let meta =
        std::fs::metadata(spec).map_err(|e| format!("cannot read {}: {e}", spec.display()))?;
    if meta.is_file() {
        return Ok(vec![spec.to_path_buf()]);
    }
    if !meta.is_dir() {
        return Err(format!(
            "{} 既不是文件也不是目录（scan 要的是 .ls 文件或备份目录）",
            spec.display()
        ));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    let mut dirs: Vec<PathBuf> = vec![spec.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| format!("cannot read dir {}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("cannot read dir {}: {e}", dir.display()))?;
            let path = entry.path();
            let kind = entry
                .file_type()
                .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
            if kind.is_dir() {
                dirs.push(path);
            } else if kind.is_file() && is_ls(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// 扩展名是不是 `.ls`（大小写不敏感：控制器备份里常见 `.LS`）。
fn is_ls(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ls"))
}
