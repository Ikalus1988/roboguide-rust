//! `rgx emit ls <moves.json>` —— 把点/指令 JSON 生成 `.ls`（CLI 与 MCP 同一函数）。
//!
//! 分工（ADR-002 / SOP §11.3「同一口径只留一份实现」）：
//! - `rgx_fmt::emit` 负责**写面口径**（CRLF、关节块无 CONFIG、UT≥1、度数、名字规则）；
//! - 本模块只负责**输入映射**（moves.json 的插补口径 → 文件写法口径）+ 命令行/MCP 外壳。
//!
//! ## 为什么这里要多一道 `--config` 闸（而写面不代编 CONFIG）
//! `CONFIG`（`F/N`·`U/D`·`T/B`）是**解支语义**：同一 XYZWPR 由不同解支到达，姿态一样、
//! 关节解不同。写面（`rgx-fmt`）没有运动学，编不出正确支；编错就是「能装载但跑到别的
//! 姿态」——本仓反复吃亏的形态。⇒ 写面的行为是「给了原样写、没给不写 + warning」，
//! 而**交付路径**（本模块）在此之上加一道闸：笛卡尔点缺 CONFIG ⇒ 直接报错并给出自救文案
//! （仓内既有合成样本 `tests/fixtures/program_synth.ls` 的每个笛卡尔块都带 CONFIG，
//! 「不带」是非典型形态，装载行为未核实）。
//!
//! ## 速度口径
//! 插补口径只有「整段秒数」与「mm/s」（`rgx_kin::traj::Speed`）；文件写法口径有 `%`。
//! **绝不从秒反推百分比**（那是凭空造数）：J 段的 `%` 只能由 `--joint-speed` 显式给；
//! 不给就沿用输入里的秒数形态，并在 `warn[]` 里写明「J+sec 未在控制器验证过」。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use rgx_fmt::emit::{EmitOutput, EmitPoint, EmitRequest, PointKind};
use rgx_fmt::ls::{Speed, Termination};
use rgx_kin::traj::{Move, Segment, Speed as TrajSpeed, Termination as TrajTerm};
use serde_json::{Value, json};

const USAGE: &str = "usage: rgx emit ls <moves.json> --name <PROG> [--out <file.ls>] [--uf N] [--ut N] \
    [--comment <ascii>] [--joint-speed <100%|200mm/sec|0.5sec>] [--config '<N U T, 0, 0, 0>'] \
    [--positions-to-pr] [--pr-table-out <path>] [--require-rg-loadable] \
    [--strict-name] [--allow-nonstandard-name(deprecated)] [--json]";

/// 三条固定 `notes[]`。**不许省**（否则使用方会以为「能跑」或「姿态是我要的」）。
const NOTES: [&str; 3] = [
    "ASCII 装载器注册的程序 RUN 即 ABORTED（F90③，3 次复现）⇒ 只有原生 .TP 能跑运动 ⇒ \
     本工具交付顶格是「可编译 + 可注册 + 可离线校验」，不是「能跑」。\
     ⚠ 2026-12-08 真机实测补充：「可编译 + 可注册」**只对 J/L 成立**——含圆弧（C）的 .ls \
     会被装载器拒收（ASBN-092）⇒ 摘要里的 rg_loadable 字段才是权威判定。",
    "程序收尾语义：默认单程 ⇒ 跑完 `ABORTED`（控制器语义，不是 bug）；\
     `--loop` 写 `LBL[1]`/`JMP LBL[1]` ⇒ 连续 `RUNNING`，但该形态的语义**必须在控制器\
     窗口实测**（离线实现不作数）。",
    "moves.json 中未指定姿态角（W/P/R）的笛卡尔点会按 0,0,0 写入（这是 moves.json 既有\
     解析语义，不是本工具引入）：姿态角决定工具朝向，若与实际不一致请在 moves.json 里\
     显式写出 w/p/r。",
];

/// 命令行选项（MCP 侧复用同一份字段语义）。
#[derive(Debug, Clone)]
struct Opts {
    input: Option<String>,
    name: Option<String>,
    out: Option<String>,
    uf: u32,
    ut: u32,
    comment: Option<String>,
    joint_speed: Option<Speed>,
    config: Option<String>,
    positions_to_pr: bool,
    /// `--loop`：写 `LBL[1]` / `JMP LBL[1]`（单程程序跑完必 ABORTED，量节拍要循环）。
    loop_forever: bool,
    pr_table_out: Option<String>,
    require_rg_loadable: bool,
    /// `--strict-name`：显式启用**旧团队严格约定**（长度 ≤12 + 必须含数字）。
    /// 默认 `false`（#276 起默认已宽：长度 ≤36、不要求数字）。设 true 时走 `ProgramNamePolicy::strict()`。
    strict_name: bool,
    /// `--allow-nonstandard-name`：**已废弃（no-op）**。#276 起默认策略已经放宽，
    /// 本开关不再改变行为（保留只为向后兼容旧脚本）；请改用 `--strict-name` 反向 opt-in。
    allow_nonstandard_name: bool,
    json: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            input: None,
            name: None,
            out: None,
            uf: rgx_fmt::emit::DEFAULT_UF,
            ut: rgx_fmt::emit::DEFAULT_UT,
            comment: None,
            joint_speed: None,
            config: None,
            positions_to_pr: false,
            loop_forever: false,
            pr_table_out: None,
            require_rg_loadable: false,
            strict_name: false,
            allow_nonstandard_name: false,
            json: false,
        }
    }
}

/// `rgx emit <args...>`：`args[0]` 必须是 `ls`。
pub fn run(args: &[&str]) -> ExitCode {
    let Some((first, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if *first != "ls" {
        eprintln!("unknown subcommand 'emit {first}'（只支持 emit ls）");
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let opts = match parse_args(rest) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match execute(&opts, false) {
        Ok(out) => {
            emit_stdout(&out, &opts);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
fn parse_args(args: &[&str]) -> Result<Opts, String> {
    let mut opts = Opts::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--name" | "-n" => {
                i += 1;
                opts.name = Some(
                    args.get(i)
                        .ok_or("--name needs a value")?
                        .trim_matches('"')
                        .to_string(),
                );
            }
            "--out" | "-o" => {
                i += 1;
                opts.out = Some(args.get(i).ok_or("--out needs a file path")?.to_string());
            }
            "--uf" => {
                i += 1;
                opts.uf = args
                    .get(i)
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or("--uf needs a non-negative integer")?;
            }
            "--ut" => {
                i += 1;
                opts.ut = args
                    .get(i)
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or("--ut needs a non-negative integer")?;
            }
            "--comment" => {
                i += 1;
                opts.comment = Some(
                    args.get(i)
                        .ok_or("--comment needs a value")?
                        .trim_matches('"')
                        .to_string(),
                );
            }
            "--joint-speed" => {
                i += 1;
                let spec = args.get(i).ok_or("--joint-speed needs a value")?;
                opts.joint_speed =
                    Some(rgx_fmt::emit::parse_speed_spec(spec).map_err(|e| e.to_string())?);
            }
            "--config" => {
                i += 1;
                opts.config = Some(
                    args.get(i)
                        .ok_or("--config needs a value")?
                        .trim_matches('"')
                        .to_string(),
                );
            }
            "--positions-to-pr" => opts.positions_to_pr = true,
            "--loop" => opts.loop_forever = true,
            "--pr-table-out" => {
                i += 1;
                opts.pr_table_out = Some(
                    args.get(i)
                        .ok_or("--pr-table-out needs a file path")?
                        .to_string(),
                );
            }
            "--require-rg-loadable" => opts.require_rg_loadable = true,
            "--strict-name" => opts.strict_name = true,
            "--allow-nonstandard-name" => opts.allow_nonstandard_name = true, // 已废弃，见 execute 告警
            "--json" => opts.json = true,
            other if other.starts_with('-') => return Err(format!("unknown flag {other}")),
            other => {
                if opts.input.is_some() {
                    return Err(format!("多余的参数 {other}（只接受一个 moves.json）"));
                }
                if other.to_ascii_lowercase().ends_with(".ls") {
                    return Err(format!(
                        "{other} 已经是 .ls：本命令只从点/指令 JSON 生成；归一现有程序用 `rgx fmt roundtrip`"
                    ));
                }
                opts.input = Some(other.to_string());
            }
        }
        i += 1;
    }
    if opts.input.is_none() {
        return Err("缺 moves.json 路径".to_string());
    }
    if opts.name.is_none() {
        return Err(
            "缺 --name（rgx 程序名：非空、首字符 ASCII 字母、其余 ASCII 字母/数字/下划线、\
             长度 ≤36；‘必须含数字’仅提示不拦。仍要旧团队严格约定（≤12+含数字）加 --strict-name）"
                .to_string(),
        );
    }
    Ok(opts)
}

/// 输出：`--json` 打摘要；落了盘就只打「notes/warn」；否则 stdout 打 `.ls` 正文，
/// 而 notes/warn 走 **stderr**（不能污染程序正文：`rgx emit ls … > x.ls` 必须得到纯 .ls）。
fn emit_stdout(out: &EmitOutput, opts: &Opts) {
    if opts.json {
        println!("{}", summary_json(out, opts));
        return;
    }
    match opts.out {
        Some(_) => report_notes(out, false),
        None => {
            print!("{}", String::from_utf8_lossy(&out.ls));
            report_notes(out, true);
        }
    }
}

/// 把 `warn[]` 与 `notes[]` 打到人看得到的地方（`to_stderr` 时走 stderr）。
fn report_notes(out: &EmitOutput, to_stderr: bool) {
    let mut lines: Vec<String> = Vec::new();
    for w in &out.warnings {
        lines.push(format!("warn: {w}"));
    }
    for n in NOTES {
        lines.push(format!("note: {n}"));
    }
    let text = lines.join("\n");
    if to_stderr {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
}

fn summary_json(out: &EmitOutput, opts: &Opts) -> Value {
    // 往返自检摘要：positions_lost 不是「我们觉得没错」，而是读面如实数出来的。
    let (positions, lost) = match rgx_fmt::ls::LsFile::parse_bytes(&out.ls) {
        Ok(ls) => (
            ls.positions.len(),
            ls.pos_blocks_seen.saturating_sub(ls.positions.len()),
        ),
        Err(_) => (0, 0),
    };
    // 兼容判定带文件名：`/PROG` 名必须等于写盘的文件名（去扩展名）。不落盘时不知道
    // 文件名，只能拿程序名代替——两者一致本来就是 `check_out_name` 的硬要求，
    // 所以这里不会掺入假结论。
    let compat = match (&opts.out, &opts.name) {
        (Some(path), _) => {
            let stem = std::path::Path::new(path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned());
            rgx_fmt::emit::rg_compat_bytes_named(&out.ls, stem.as_deref())
        }
        (None, Some(name)) => rgx_fmt::emit::rg_compat_bytes_named(&out.ls, Some(name)),
        (None, None) => rgx_fmt::emit::rg_compat_bytes(&out.ls),
    };
    json!({
        "program": opts.name.clone().unwrap_or_default(),
        // 程序名策略标识：default=#276 默认宽（≤36、不要求数字）；strict=--strict-name 旧团队严格约定。
        "name_policy": if opts.strict_name { "strict" } else { "default" },
        "bytes": out.ls.len(),
        "crlf": true,
        "ut": opts.ut,
        "uf": opts.uf,
        "positions": positions,
        "positions_lost": lost,
        "positions_to_pr": opts.positions_to_pr,
        "pr_table": out.pr_table.is_some(),
        "rg_loadable": compat.loadable,
        // 稳定错因码（与 warn 里的兼容原因同序成对）；判据身份不靠人话措辞。
        "codes": compat.codes,
        "warn": out.warnings,
        "notes": NOTES,
        "ls": if opts.out.is_none() { Some(String::from_utf8_lossy(&out.ls).to_string()) } else { None },
    })
}

/// 真正干活：读 JSON → 建请求 → 渲染 →（可选）落盘。
///
/// `from_cli=false` 时（MCP）不打印，由调用方拿结构化结果。
fn execute(opts: &Opts, from_mcp: bool) -> Result<EmitOutput, String> {
    let input = opts.input.as_deref().ok_or("缺 moves.json 路径")?;
    let name = opts.name.as_deref().ok_or("缺 --name")?;
    if let Some(out) = &opts.out {
        rgx_fmt::emit::check_out_name(name, out)
            .map_err(|e| format!("{e}（--out 与 --name 必须同名）"))?;
    }
    if opts.positions_to_pr && opts.pr_table_out.is_none() && opts.out.is_some() {
        return Err(
            "用了 --positions-to-pr 就要给 --pr-table-out（PR 灌入表要单独落盘；运动行只有 PR 引用，没有几何）"
                .to_string(),
        );
    }
    let req = build_request(Path::new(input), name, opts)?;
    // #276：默认策略已宽（长度 ≤36、不要求数字）；`--strict-name` 反向 opt-in 旧团队严格约定。
    // 硬合法性（非空、ASCII、首字符字母、其余字母/数字/下划线、长度≤36）始终生效。
    let name_policy = if opts.strict_name {
        rgx_fmt::emit::ProgramNamePolicy::strict()
    } else {
        rgx_fmt::emit::ProgramNamePolicy::default()
    };
    let mut out =
        rgx_fmt::emit::render_with_policy(&req, &name_policy).map_err(|e| e.to_string())?;
    if opts.allow_nonstandard_name {
        // 已废弃（no-op）：默认已宽，本开关不再改变行为，仅提示一次。
        out.warnings.push(
            "--allow-nonstandard-name 已废弃（#276 起默认已宽：长度 ≤36、不要求数字），\
             本开关不再改变行为；仍要旧团队严格约定（≤12+含数字）请改用 --strict-name"
                .to_string(),
        );
    }
    // RG 装载器兼容判定（唯一判据来源在 rgx-fmt::emit::rg_compat_bytes）：
    // **落盘前**判，不合格且开了严格开关 ⇒ 拒绝出文件。
    // 兼容判定带文件名：`/PROG` 名必须等于写盘的文件名（去扩展名）；没落盘就用程序名
    // （`check_out_name` 已强制两者同名，不会因此说谎）。
    let out_stem = opts
        .out
        .as_ref()
        .and_then(|p| std::path::Path::new(p).file_stem())
        .map(|s| s.to_string_lossy().into_owned());
    let compat =
        rgx_fmt::emit::rg_compat_bytes_named(&out.ls, Some(out_stem.as_deref().unwrap_or(name)));
    if opts.require_rg_loadable && !compat.loadable {
        return Err(format!(
            "这份程序**装不进 ROBOGUIDE**（--require-rg-loadable）：\n  - {}\n             ⇒ 要么去掉圆弧，要么把弧展开为 L 序列，要么走原生 .TP。\n\
             错因码：{}",
            compat.reasons.join("\n  - "),
            compat.codes.join(", ")
        ));
    }
    if !compat.loadable {
        out.warnings.extend(compat.reasons.clone());
    }

    let mut outputs: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    if let Some(path) = &opts.out {
        outputs.push((PathBuf::from(path), out.ls.clone()));
    }
    if let (Some(path), Some(table)) = (&opts.pr_table_out, &out.pr_table) {
        outputs.push((PathBuf::from(path), table.as_bytes().to_vec()));
    }
    if !outputs.is_empty() {
        atomic_write_batch(&outputs)?;
    }
    let _ = from_mcp;
    Ok(out)
}

// ---------------------------------------------------------------- 原子批量落盘

static EMIT_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时/备份路径（时间戳 + pid + idx + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, kind: &str, stamp: u128, idx: usize) -> PathBuf {
    loop {
        let nonce = EMIT_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.{kind}-{stamp}-{}-{idx}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删除 {} 失败：{e}", path.display())),
    }
}

fn cleanup_staged_temps(staged: &[(PathBuf, PathBuf)]) -> Vec<String> {
    staged
        .iter()
        .filter_map(|(tmp, _)| remove_if_exists(tmp).err())
        .collect()
}

fn append_cleanup_errors(msg: &mut String, errors: Vec<String>) {
    if !errors.is_empty() {
        msg.push_str("；回滚/清理错误：");
        msg.push_str(&errors.join("；"));
    }
}

/// 发布前预检：父目录须已存在且是目录（不自动创建）；目标要么不存在，要么是常规文件。
/// 任一目标不合规都在动任何文件前返回 Err。
fn precheck_destinations(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    for (dest, _) in outputs {
        if dest.file_name().is_none() {
            return Err(format!(
                "cannot write {}: output path has no file name",
                dest.display()
            ));
        }
        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            match std::fs::metadata(parent) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => {
                    return Err(format!(
                        "cannot write {}: parent {} is not a directory",
                        dest.display(),
                        parent.display()
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(format!(
                        "cannot write {}: parent directory {} does not exist（不自动创建目录）",
                        dest.display(),
                        parent.display()
                    ));
                }
                Err(e) => {
                    return Err(format!(
                        "cannot write {}: parent directory {} check failed: {e}",
                        dest.display(),
                        parent.display()
                    ));
                }
            }
        }
        match std::fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_file() => {}
            Ok(_) => {
                return Err(format!(
                    "cannot write {}: target exists and is not a regular file",
                    dest.display()
                ));
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    || e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => {
                return Err(format!(
                    "cannot write {}: target check failed: {e}",
                    dest.display()
                ));
            }
        }
    }
    Ok(())
}

/// 在目标同目录创建唯一临时文件：`create_new` + 写入全量字节 + `sync_all`。
/// 写入/同步失败时删掉该临时文件并返回 Err。
fn stage_output(idx: usize, dest: &Path, bytes: &[u8], stamp: u128) -> Result<PathBuf, String> {
    let file_name = dest
        .file_name()
        .ok_or_else(|| {
            format!(
                "cannot write {}: output path has no file name",
                dest.display()
            )
        })?
        .to_string_lossy()
        .into_owned();
    let mut tmp = unique_sidecar(dest, &file_name, "tmp", stamp, idx);
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = unique_sidecar(dest, &file_name, "tmp", stamp, idx);
            }
            Err(e) => {
                return Err(format!(
                    "cannot write {}: create temp file failed: {e}",
                    dest.display()
                ));
            }
        }
    };
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let mut msg = format!(
            "cannot write {}: write temp file failed: {e}",
            dest.display()
        );
        if let Err(re) = remove_if_exists(&tmp) {
            append_cleanup_errors(&mut msg, vec![re]);
        }
        return Err(msg);
    }
    Ok(tmp)
}

/// 回滚已发布目标（删除新内容并按备份恢复旧内容），清理未发布临时文件并恢复其余备份。
/// 返回所有回滚/清理错误，调用方必须保留原始错误一并报告，不能吞错。
fn rollback_and_cleanup<R>(
    staged: &[(PathBuf, PathBuf)],
    backups: &mut [Option<PathBuf>],
    published_count: usize,
    rename: &mut R,
) -> Vec<String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let mut errors = Vec::new();
    for (idx, (tmp, dest)) in staged.iter().enumerate() {
        if idx < published_count {
            if let Err(e) = remove_if_exists(dest) {
                errors.push(e);
            }
        } else if let Err(e) = remove_if_exists(tmp) {
            errors.push(e);
        }
        if let Some(backup) = backups[idx].take()
            && let Err(e) = rename(&backup, dest)
        {
            errors.push(format!(
                "恢复旧目标 {}（备份 {}）失败：{e}",
                dest.display(),
                backup.display()
            ));
        }
    }
    errors
}

/// 同目录临时文件 + 两阶段备份/发布 + 失败回滚的原子批量写盘。
///
/// 1. 预检全部目标父目录存在且目标是常规文件或不存在（不动任何目标）；
/// 2. 全部临时文件写完并 `sync_all`；
/// 3. 先把已存在旧目标改名为同目录唯一备份，再逐个 rename 发布；
/// 4. 任一步失败：删除已发布新目标、恢复旧备份、清理全部临时/备份并返回 Err；
/// 5. 全部成功后才删除备份。
fn atomic_write_batch(outputs: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    atomic_write_batch_inner(outputs, |from, to| std::fs::rename(from, to), stage_output)
}

fn atomic_write_batch_inner<R, S>(
    outputs: &[(PathBuf, Vec<u8>)],
    mut rename: R,
    mut stage: S,
) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
    S: FnMut(usize, &Path, &[u8], u128) -> Result<PathBuf, String>,
{
    if outputs.is_empty() {
        return Ok(());
    }
    precheck_destinations(outputs)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    // Phase 0：写全部同目录临时文件并 fsync；任何失败清理已写临时文件。
    let mut staged: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(outputs.len());
    for (idx, (dest, bytes)) in outputs.iter().enumerate() {
        match stage(idx, dest, bytes, stamp) {
            Ok(tmp) => staged.push((tmp, dest.clone())),
            Err(e) => {
                let mut msg = e;
                append_cleanup_errors(&mut msg, cleanup_staged_temps(&staged));
                return Err(msg);
            }
        }
    }

    // Phase A：把已存在的旧目标搬到同目录唯一备份（先全部备份再发布）。
    let mut backups: Vec<Option<PathBuf>> = vec![None; staged.len()];
    for idx in 0..staged.len() {
        let dest = &staged[idx].1;
        let file_name = dest
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::symlink_metadata(dest) {
            Ok(meta) if meta.file_type().is_file() => {
                let backup = unique_sidecar(dest, &file_name, "bak", stamp, idx);
                if let Err(e) = rename(dest, &backup) {
                    let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                    let mut msg = format!(
                        "cannot write {}: backup old target failed: {e}",
                        dest.display()
                    );
                    append_cleanup_errors(&mut msg, errors);
                    return Err(msg);
                }
                backups[idx] = Some(backup);
            }
            Ok(_) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!(
                    "cannot write {}: target exists and is not a regular file",
                    dest.display()
                );
                append_cleanup_errors(&mut msg, errors);
                return Err(msg);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                let errors = rollback_and_cleanup(&staged, &mut backups, 0, &mut rename);
                let mut msg = format!("cannot write {}: target check failed: {e}", dest.display());
                append_cleanup_errors(&mut msg, errors);
                return Err(msg);
            }
        }
    }

    // Phase B：发布全部临时文件；任一 rename 失败则回滚已发布目标并清理全部残留。
    for idx in 0..staged.len() {
        let (tmp, dest) = &staged[idx];
        if let Err(e) = rename(tmp, dest) {
            let errors = rollback_and_cleanup(&staged, &mut backups, idx, &mut rename);
            let mut msg = format!(
                "cannot write {}: atomic publish failed: {e}",
                dest.display()
            );
            append_cleanup_errors(&mut msg, errors);
            return Err(msg);
        }
    }

    // 全部成功后才删除备份；清理失败必须报 Err，不能静默遗留备份。
    let mut errors = Vec::new();
    for backup in backups.into_iter().flatten() {
        if let Err(e) = remove_if_exists(&backup) {
            errors.push(e);
        }
    }
    if !errors.is_empty() {
        let mut msg = "atomic batch write succeeded but backup cleanup failed".to_string();
        append_cleanup_errors(&mut msg, errors);
        return Err(msg);
    }
    Ok(())
}

/// moves.json → `EmitRequest`（CLI 与 MCP 共用；**唯一的输入映射实现**）。
fn build_request(path: &Path, name: &str, opts: &Opts) -> Result<EmitRequest, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let doc: Value =
        serde_json::from_str(&text).map_err(|e| format!("INVALID {}: {e}", path.display()))?;
    let moves: Vec<Move> = crate::parse_moves(&doc)?;

    let mut points: Vec<EmitPoint> = Vec::new();
    let mut motions: Vec<rgx_fmt::ls::MotionStmt> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut joint_secs_warned = false;

    for (mi, mv) in moves.iter().enumerate() {
        let term = ls_term(&mv.termination);
        let (from_kind, via_kind, to_kind) = segment_points(&mv.segment);

        // 起点：与上一点相同由 `push_point` 复用；不同则单列并在 warn 里说清。
        if let Some(last) = points.last()
            && !same_kind(&last.kind, &from_kind)
        {
            warnings.push(if std::mem::discriminant(&last.kind)
                != std::mem::discriminant(&from_kind)
            {
                format!(
                    "第 {} 条运动的起点与前一条终点表示不同（关节↔笛卡尔）：写面不做 FK，连续性未校验",
                    mi + 1
                )
            } else {
                format!(
                    "第 {} 条运动的起点与前一条终点不相等（写面不校验几何，只如实落点）",
                    mi + 1
                )
            });
        }
        push_point(&mut points, from_kind, opts);
        let via_idx = via_kind.map(|k| push_point(&mut points, k, opts));
        let to_idx = push_point(&mut points, to_kind, opts);

        match &mv.segment {
            Segment::Joint { .. } => {
                let speed = match &opts.joint_speed {
                    Some(s) => s.clone(),
                    None => {
                        if !joint_secs_warned {
                            warnings.push(
                                "J 段沿用输入的秒数形态：J+sec 未在控制器验证过（离线只证往返，实机编译待窗口）；要百分比请给 --joint-speed 100%"
                                    .to_string(),
                            );
                            joint_secs_warned = true;
                        }
                        match mv.speed {
                            TrajSpeed::Seconds(s) if s > 0.0 => Speed::Sec(s),
                            _ => {
                                return Err(format!(
                                    "第 {} 条 J 运动需要 speed（100% / 200mm/sec / 0.5sec 三选一）；本工具不凭空造百分比",
                                    mi + 1
                                ));
                            }
                        }
                    }
                };
                motions.push(motion(
                    rgx_fmt::ls::MotionType::Joint,
                    vec![to_idx],
                    speed,
                    term,
                ));
            }
            Segment::Linear { .. } => {
                let TrajSpeed::MmPerSec(v) = mv.speed else {
                    return Err(format!(
                        "第 {} 条 L 运动需要 speed（100% / 200mm/sec / 0.5sec 三选一）",
                        mi + 1
                    ));
                };
                if !v.is_finite() || v <= 0.0 {
                    return Err(format!("第 {} 条 L 运动速度必须为正", mi + 1));
                }
                motions.push(motion(
                    rgx_fmt::ls::MotionType::Linear,
                    vec![to_idx],
                    Speed::MmPerSec(v),
                    term,
                ));
            }
            Segment::Circular { .. } => {
                let Some(via) = via_idx else {
                    return Err(format!("第 {} 条 C 运动缺 via 点", mi + 1));
                };
                let TrajSpeed::MmPerSec(v) = mv.speed else {
                    return Err(format!(
                        "第 {} 条 C 运动需要 speed（100% / 200mm/sec / 0.5sec 三选一）",
                        mi + 1
                    ));
                };
                if !v.is_finite() || v <= 0.0 {
                    return Err(format!("第 {} 条 C 运动速度必须为正", mi + 1));
                }
                // 圆弧中点行：`C P[via]`（不带速度/终止）→ `C P[to] <speed> <term>`。
                motions.push(motion(
                    rgx_fmt::ls::MotionType::Circle,
                    vec![via],
                    Speed::Other(String::new()),
                    Termination::Other(String::new()),
                ));
                motions.push(motion(
                    rgx_fmt::ls::MotionType::Circle,
                    vec![to_idx],
                    Speed::MmPerSec(v),
                    term,
                ));
            }
        }
    }

    // CONFIG 闸：笛卡尔点必须显式（--config 兜底），关节点由写面保证不写。
    let mut missing = Vec::new();
    for p in &mut points {
        if matches!(p.kind, PointKind::Cartesian(_)) && p.config.is_none() {
            if let Some(cfg) = &opts.config {
                p.config = Some(cfg.clone());
            } else {
                missing.push(p.index);
            }
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "笛卡尔点 {} 缺 CONFIG（CONFIG 是解支语义 F/N·U/D·T/B，写面不代编）；\
             请用 --config \"N U T, 0, 0, 0\" 显式声明，或该点改成关节表示。",
            missing
                .iter()
                .map(|i| format!("P[{i}]"))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }

    Ok(EmitRequest {
        name: name.to_string(),
        comment: opts.comment.clone(),
        uf: opts.uf,
        ut: opts.ut,
        points,
        motions,
        positions_to_pr: opts.positions_to_pr,
        loop_forever: opts.loop_forever,
    })
}

/// 一段轨迹的（起点, 可选 via, 终点）表示形式。
fn segment_points(seg: &Segment) -> (PointKind, Option<PointKind>, PointKind) {
    match seg {
        Segment::Joint { from, to } => (PointKind::Joint(*from), None, PointKind::Joint(*to)),
        Segment::Linear { from, to } => (
            PointKind::Cartesian(pose6(from)),
            None,
            PointKind::Cartesian(pose6(to)),
        ),
        Segment::Circular { from, via, to } => (
            PointKind::Cartesian(pose6(from)),
            Some(PointKind::Cartesian(pose6(via))),
            PointKind::Cartesian(pose6(to)),
        ),
    }
}

fn pose6(p: &rgx_kin::pose::Pose) -> [f64; 6] {
    [p.x, p.y, p.z, p.w, p.p, p.r]
}

fn ls_term(t: &TrajTerm) -> Termination {
    match t {
        TrajTerm::Fine => Termination::Fine,
        TrajTerm::Cnt(n) => Termination::Cnt(*n),
    }
}

fn motion(
    motion: rgx_fmt::ls::MotionType,
    refs: Vec<u32>,
    speed: Speed,
    termination: Termination,
) -> rgx_fmt::ls::MotionStmt {
    rgx_fmt::ls::MotionStmt {
        motion,
        pos_refs: refs
            .into_iter()
            .map(|index| rgx_fmt::ls::PosRef { reg: false, index })
            .collect(),
        speed,
        termination,
        options: Vec::new(),
        rest: String::new(),
    }
}

/// 追加一个点（与上一个点完全相同则复用，避免 /POS 里出现连续重复块）。
fn push_point(points: &mut Vec<EmitPoint>, kind: PointKind, opts: &Opts) -> u32 {
    if let Some(last) = points.last()
        && same_kind(&last.kind, &kind)
    {
        return last.index;
    }
    let index = points.len() as u32 + 1;
    let mut p = EmitPoint {
        index,
        kind,
        uf: opts.uf,
        ut: opts.ut,
        comment: None,
        config: None,
    };
    if matches!(kind, PointKind::Cartesian(_)) {
        p.config = opts.config.clone();
    }
    points.push(p);
    index
}

fn same_kind(a: &PointKind, b: &PointKind) -> bool {
    match (a, b) {
        (PointKind::Joint(x), PointKind::Joint(y)) => x == y,
        (PointKind::Cartesian(x), PointKind::Cartesian(y)) => x == y,
        _ => false,
    }
}

// ---------------------------------------------------------------- MCP

/// MCP 的 u32 参数：缺省/null 用默认；非无符号整数或超 u32 范围直接报错（禁止 `as u32` 截断）。
fn mcp_u32_arg(args: &Value, key: &str, default: u32) -> Result<u32, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| format!("'{key}' must be a non-negative integer"))?;
            u32::try_from(n).map_err(|_| format!("'{key}' is out of range for u32 (got {n})"))
        }
    }
}

/// MCP 工具 `emit_ls`：与 CLI 同源（同一个 [`execute`] + [`build_request`]）。
#[allow(dead_code)] // B3 接进 mcp.rs 的 tools/call 后就会被用到
pub fn tool_emit_ls(args: &Value) -> Result<Value, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or("missing 'path' (moves.json)")?;
    let name = args.get("name").and_then(|v| v.as_str()).ok_or(
        "missing 'name' (rgx program name: non-empty, ASCII letter first, then ASCII alnum/underscore, length<=36; 'must contain digit' is advisory only. Use strict_name for legacy <=12+digit)",
    )?;
    let mut opts = Opts {
        input: Some(path.to_string()),
        name: Some(name.to_string()),
        out: args.get("out").and_then(|v| v.as_str()).map(str::to_string),
        json: true,
        ..Opts::default()
    };
    opts.uf = mcp_u32_arg(args, "uf", opts.uf)?;
    opts.ut = mcp_u32_arg(args, "ut", opts.ut)?;
    opts.comment = args
        .get("comment")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    opts.config = args
        .get("config")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if let Some(spec) = args.get("joint_speed").and_then(|v| v.as_str()) {
        opts.joint_speed = Some(rgx_fmt::emit::parse_speed_spec(spec).map_err(|e| e.to_string())?);
    }
    opts.positions_to_pr = args
        .get("positions_to_pr")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // MCP 侧也开一个，免得「CLI 能写循环、mcp 不能」这种两套口径。
    opts.loop_forever = args.get("loop").and_then(|v| v.as_bool()).unwrap_or(false);
    // #276：默认已宽；`strict_name=true` 反向 opt-in 旧团队严格约定。`allow_nonstandard_name` 已废弃（no-op）。
    opts.strict_name = args
        .get("strict_name")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    opts.allow_nonstandard_name = args
        .get("allow_nonstandard_name")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    opts.pr_table_out = args
        .get("pr_table_out")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let out = execute(&opts, true)?;
    Ok(summary_json(&out, &opts))
}

/// `emit_ls` 的 MCP schema（**单点在本文件**：B3 只加一个 match 臂 + 引用这份 spec）。
#[allow(dead_code)] // B3 接进 mcp.rs 的 tools/list 后就会被用到
pub fn mcp_tool_spec() -> Value {
    json!({
        "name": "emit_ls",
        "description": "从 moves.json（J/L/C 段）生成 FANUC ASCII .ls；返回 .ls 文本或落盘路径 + 往返自检摘要。\
                        离线只证「可编译 + 可注册 + 可离线校验」的字节契约，不证「能跑」（ASCII 装载的程序 RUN 即 ABORTED）；\
                        需要控制器执行/建工位时去用 roboguide-mcp。",
        "inputSchema": {"type": "object", "properties": {
            "path": {"type": "string", "description": "moves.json 路径"},
            "name": {"type": "string", "description": "rgx 程序名：非空、首字符 ASCII 字母、其余 ASCII 字母/数字/下划线、长度≤36（真机证实）；‘必须含数字’仅提示不拦"},
            "strict_name": {"type": "boolean", "default": false, "description": "启用旧团队严格约定（长度≤12 + 必须含数字）；默认 false（#276 默认已宽）"},
            "allow_nonstandard_name": {"type": "boolean", "default": false, "description": "【已废弃·no-op】#276 起默认已宽，本参数不再改变行为；请改用 strict_name 反向 opt-in"},
            "out": {"type": "string", "description": "可选：写入 .ls 的路径；文件名（去 .ls）必须等于 name"},
            "uf": {"type": "integer", "minimum": 0, "default": 0},
            "ut": {"type": "integer", "minimum": 1, "default": 1, "description": "从 1 起；UT:0 会触发 ASBN-022（历史记录，2026-12-08 未复测）"},
            "comment": {"type": "string", "description": "/ATTR 的 COMMENT（ASCII only）"},
            "joint_speed": {"type": "string", "description": "J 段速度：100% / 200mm/sec / 0.5sec 三选一；不给则沿用输入秒数（未在控制器验证）"},
            "config": {"type": "string", "description": "笛卡尔点的 CONFIG（解支语义），如 'N U T, 0, 0, 0'；笛卡尔点缺它会报错"},
            "positions_to_pr": {"type": "boolean", "default": false, "description": "运动行引用 PR[n]（/POS 逃生口），并额外产出 .va 形态 PR 灌入表"},
            "pr_table_out": {"type": "string", "description": "optional: PR 灌入表落盘路径（.va）"}
        }, "required": ["path", "name"]}
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(name: &str) -> Opts {
        Opts {
            name: Some(name.to_string()),
            ..Opts::default()
        }
    }

    #[test]
    fn usage_when_subcommand_missing() {
        // 只验证参数解析的边界，不碰文件系统。
        assert!(parse_args(&["--name", "RGXDEMO01"]).is_err());
        assert!(parse_args(&["moves.json"]).is_err());
        assert!(parse_args(&["old.ls", "--name", "RGXDEMO01"]).is_err());
        assert_eq!(opts("RGXDEMO01").ut, 1);
    }

    #[test]
    fn joint_speed_spec_is_parsed_through_fmt_layer() {
        let o = parse_args(&[
            "tests/fixtures/moves_synth.json",
            "--name",
            "RGXDEMO01",
            "--joint-speed",
            "100%",
        ])
        .expect("parse");
        assert_eq!(o.joint_speed, Some(Speed::Percent(100.0)));
    }

    #[test]
    fn cli_mcp_and_gui_program_name_checks_share_one_classification_source() {
        let moves = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/moves_synth.json"
        );
        let names = [
            // 正控：两层都通过
            "RGXDEMO01",
            "my_prog1",
            "R01_SWH_XX",
            // 硬合法性负控
            "_prog1",
            "1prog",
            "my-prog",
            "my prog",
            "RGX程序1",
            // 真机产线名（#276 默认宽：硬合法性通过；缺数字仅 advisory）
            "RGXDEMO",
            "RGXDEMOABCDE1",
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
        ];
        for name in names {
            let fmt = rgx_fmt::emit::classify_program_name(name);
            let gui = rgx_viz::studio::validate_program_name(name);

            let cli = execute(
                &Opts {
                    input: Some(moves.to_string()),
                    name: Some(name.to_string()),
                    joint_speed: Some(Speed::Percent(100.0)),
                    config: Some("N U T, 0, 0, 0".to_string()),
                    json: true,
                    ..Opts::default()
                },
                false,
            );
            let mcp = tool_emit_ls(&json!({
                "path": moves,
                "name": name,
                "joint_speed": "100%",
                "config": "N U T, 0, 0, 0",
            }));

            assert_eq!(
                cli.is_ok(),
                fmt.is_valid(),
                "{name:?}: CLI 与分类默认口径不一致: cli={cli:?} fmt={fmt:?}"
            );
            assert_eq!(
                mcp.is_ok(),
                fmt.is_valid(),
                "{name:?}: MCP emit_ls 与分类默认口径不一致: mcp={mcp:?} fmt={fmt:?}"
            );
            assert_eq!(
                gui.valid,
                fmt.is_valid(),
                "{name:?}: GUI 与分类默认口径不一致: gui={gui:?} fmt={fmt:?}"
            );
            let hard: Vec<String> = fmt.hard_errors.iter().map(|i| i.message()).collect();
            let team: Vec<String> = fmt.team_warnings.iter().map(|i| i.message()).collect();
            assert_eq!(gui.hard_errors, hard, "{name:?}");
            assert_eq!(gui.team_warnings, team, "{name:?}");
            if let (Err(cli_err), Err(mcp_err)) = (&cli, &mcp) {
                assert_eq!(cli_err, mcp_err, "{name:?}: CLI/MCP 错误文案必须同源");
            }
        }
    }

    #[test]
    fn mcp_spec_is_well_formed() {
        let spec = mcp_tool_spec();
        assert_eq!(spec["name"], "emit_ls");
        assert_eq!(spec["inputSchema"]["type"], "object");
        let req = spec["inputSchema"]["required"]
            .as_array()
            .expect("required");
        assert!(req.iter().any(|v| v == "path"));
        assert!(req.iter().any(|v| v == "name"));
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(name: &str) -> Self {
            let nonce = EMIT_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "rgx-emit-atomic-{name}-{}-{nonce}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create test dir");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sidecar_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.contains(".tmp-") || name.contains(".bak-"))
            .collect();
        names.sort();
        names
    }

    fn assert_no_sidecars(dirs: &[&Path]) {
        for dir in dirs {
            let leftovers = sidecar_names(dir);
            assert!(
                leftovers.is_empty(),
                "目录 {} 遗留临时/备份文件：{leftovers:?}",
                dir.display()
            );
        }
    }

    #[test]
    fn atomic_batch_injected_second_publish_rename_failure_restores_both_old_targets() {
        let dir = TestDir::new("publish-fail");
        let dest1 = dir.path().join("RGXDEMO01.LS");
        let dest2 = dir.path().join("RGXDEMO01.va");
        std::fs::write(&dest1, b"OLD LS").expect("seed old ls");
        std::fs::write(&dest2, b"OLD VA").expect("seed old va");
        let outputs = vec![
            (dest1.clone(), b"NEW LS".to_vec()),
            (dest2.clone(), b"NEW VA".to_vec()),
        ];
        let mut publish_renames = 0usize;
        let err = atomic_write_batch_inner(
            &outputs,
            |from, to| {
                let from_name = from.file_name().unwrap_or_default().to_string_lossy();
                if from_name.contains(".tmp-") {
                    publish_renames += 1;
                    if publish_renames == 2 {
                        return Err(std::io::Error::other(
                            "injected second publish rename failure",
                        ));
                    }
                }
                std::fs::rename(from, to)
            },
            stage_output,
        )
        .expect_err("第二次发布 rename 失败必须返回 Err");
        assert_eq!(publish_renames, 2, "应实际执行到第二次发布 rename：{err}");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(
            err.contains("injected second publish rename failure"),
            "{err}"
        );
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD LS");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"OLD VA");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_batch_rollback_removes_newly_created_target_on_second_publish_failure() {
        let dir = TestDir::new("publish-fail-new");
        let dest1 = dir.path().join("new.ls");
        let dest2 = dir.path().join("old.va");
        std::fs::write(&dest2, b"OLD VA").expect("seed old va");
        let outputs = vec![
            (dest1.clone(), b"NEW LS".to_vec()),
            (dest2.clone(), b"NEW VA".to_vec()),
        ];
        let mut publish_renames = 0usize;
        let err = atomic_write_batch_inner(
            &outputs,
            |from, to| {
                let from_name = from.file_name().unwrap_or_default().to_string_lossy();
                if from_name.contains(".tmp-") {
                    publish_renames += 1;
                    if publish_renames == 2 {
                        return Err(std::io::Error::other("injected second publish failure"));
                    }
                }
                std::fs::rename(from, to)
            },
            stage_output,
        )
        .expect_err("第二次发布 rename 失败必须返回 Err");
        assert_eq!(publish_renames, 2, "{err}");
        assert!(!dest1.exists(), "原本不存在的新目标在回滚后必须被删除");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"OLD VA");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_batch_rejects_directory_target_before_touching_other_target() {
        let dir = TestDir::new("dir-target");
        let dest1 = dir.path().join("RGXDEMO01.LS");
        let dest2 = dir.path().join("table-dir");
        std::fs::write(&dest1, b"OLD LS").expect("seed old ls");
        std::fs::create_dir(&dest2).expect("create dir target");
        let outputs = vec![
            (dest1.clone(), b"NEW LS".to_vec()),
            (dest2.clone(), b"NEW VA".to_vec()),
        ];
        let err = atomic_write_batch(&outputs).expect_err("目标为目录必须返回 Err");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明非常规目标 {}：{err}",
            dest2.display()
        );
        assert!(err.contains("not a regular file"), "{err}");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD LS");
        assert!(dest2.is_dir(), "原目录目标不应被替换");
        assert!(
            std::fs::read_dir(&dest2)
                .expect("read dir")
                .next()
                .is_none()
        );
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_batch_stage_failure_cleans_first_temp_and_keeps_old_targets() {
        let dir = TestDir::new("stage-fail");
        let dest1 = dir.path().join("RGXDEMO01.LS");
        let dest2 = dir.path().join("RGXDEMO01.va");
        std::fs::write(&dest1, b"OLD LS").expect("seed old ls");
        std::fs::write(&dest2, b"OLD VA").expect("seed old va");
        let outputs = vec![
            (dest1.clone(), b"NEW LS".to_vec()),
            (dest2.clone(), b"NEW VA".to_vec()),
        ];
        let mut stage_calls = 0usize;
        let err = atomic_write_batch_inner(
            &outputs,
            |from, to| std::fs::rename(from, to),
            |idx, dest, bytes, stamp| {
                stage_calls += 1;
                if stage_calls == 2 {
                    return Err(format!(
                        "cannot write {}: injected second stage failure",
                        dest.display()
                    ));
                }
                stage_output(idx, dest, bytes, stamp)
            },
        )
        .expect_err("第二个临时文件暂存失败必须返回 Err");
        assert_eq!(stage_calls, 2, "{err}");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(err.contains("injected second stage failure"), "{err}");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD LS");
        assert_eq!(std::fs::read(&dest2).expect("read dest2"), b"OLD VA");
        assert_no_sidecars(&[dir.path()]);
    }

    #[test]
    fn atomic_batch_rejects_missing_parent_before_touching_other_target() {
        let dir = TestDir::new("missing-parent");
        let dest1 = dir.path().join("RGXDEMO01.LS");
        let missing_parent = dir.path().join("missing-dir");
        let dest2 = missing_parent.join("RGXDEMO01.va");
        std::fs::write(&dest1, b"OLD LS").expect("seed old ls");
        let outputs = vec![
            (dest1.clone(), b"NEW LS".to_vec()),
            (dest2.clone(), b"NEW VA".to_vec()),
        ];
        let err = atomic_write_batch(&outputs).expect_err("父目录不存在必须返回 Err");
        assert!(
            err.contains(&dest2.display().to_string()),
            "错误信息必须指明失败目标 {}：{err}",
            dest2.display()
        );
        assert!(err.contains("does not exist"), "{err}");
        assert_eq!(std::fs::read(&dest1).expect("read dest1"), b"OLD LS");
        assert!(!missing_parent.exists(), "不得自动创建缺失父目录");
        assert_no_sidecars(&[dir.path()]);
    }
}
