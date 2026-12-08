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
const SCAN_USAGE: &str = "usage: rgx compat scan <dir|file> [--json]";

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
    path: String,
    program: String,
    loadable: bool,
    codes: Vec<&'static str>,
}

/// `rgx compat scan <dir|file> [--json]`（递归找 `*.ls` / `*.LS`）。
pub fn run_scan(spec: &Path, args: &[&str]) -> ExitCode {
    let json_out = match parse_scan_args(args) {
        Ok(j) => j,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{SCAN_USAGE}");
            return ExitCode::from(2);
        }
    };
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
        items.push(ScanItem {
            shown: path
                .strip_prefix(spec)
                .unwrap_or(path)
                .display()
                .to_string(),
            path: path.display().to_string(),
            program,
            loadable: compat.loadable,
            codes: compat.codes,
        });
    }

    let total = items.len();
    let loadable = items.iter().filter(|i| i.loadable).count();
    let not_loadable = total - loadable;

    if json_out {
        let value = json!({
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
        println!(
            "note: 只判「装载器接受」，不等于「程序能跑」（ASCII 装载器注册的程序 RUN 即 ABORTED）"
        );
    }
    ExitCode::from(if not_loadable == 0 { 0 } else { 1 })
}

/// 解析 `scan` 的选项：只接受 `--json`。
fn parse_scan_args(args: &[&str]) -> Result<bool, String> {
    let mut json_out = false;
    for a in args {
        match *a {
            "--json" => json_out = true,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(json_out)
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
