//! `rgx compat ls <program.ls>`：直接问「这份 `.ls` 的 RG 装载器收不收」。
//!
//! 为什么要有这条命令：判据此前只活在 `rgx emit ls`（判**自己要产出的**字节）与
//! `rgx diff-rg`（判对拍流程）里。人手里拿着一份**磁盘上现成的** `.ls`（控制器备份里
//! 扒的、客户发的、旧版 rgx 产的）时无处可问，只能先 `emit` 一遍——那判的是新产物不是
//! 手上这份。
//!
//! 判据**只调** `rgx_fmt::emit::rg_compat_bytes_named`（唯一实现，见
//! `docs/rg-accept-rules.md`）；本文件只做「读文件 → 传文件名 → 打印」，不许另写一套检查。
//!
//! 退出码：`0`=可装载，`1`=装不进 RG，`2`=用法/读文件错（不出结论）。

use std::path::Path;
use std::process::ExitCode;

use serde_json::{Value, json};

const USAGE: &str = "usage: rgx compat ls <program.ls> [--name <PROG>] [--json]";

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
