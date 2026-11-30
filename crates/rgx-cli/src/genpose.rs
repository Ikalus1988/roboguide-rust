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

use std::path::Path;
use std::process::ExitCode;

use rgx_kin::posegen::{self, Options};

const USAGE: &str = "usage: rgx gen poses --out <dir> [--count N] [--seed N] [--fit-set <jsonl>] \
    [--limits <json>] [--model <equiv.json>] [--groups a,b] [--dry-run]";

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
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => opts.count = v,
                    None => return usage("--count needs a positive integer"),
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
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => opts.boundary_band = v,
                    None => return usage("--boundary-band needs degrees"),
                }
            }
            "--boundary-count" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => opts.boundary_count = v,
                    None => return usage("--boundary-count needs a positive integer"),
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

    // 拟合集（要排除的点）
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
            if line.is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                eprintln!("{path}:{}: not JSON", n + 1);
                return ExitCode::from(2);
            };
            let Some(arr) = v.get("j_deg").and_then(|x| x.as_array()) else {
                continue;
            };
            if arr.len() != 6 {
                continue;
            }
            let mut j = [0.0f64; 6];
            let mut ok = true;
            for (k, x) in arr.iter().enumerate() {
                match x.as_f64() {
                    Some(f) => j[k] = f,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                fit_poses.push(j);
            }
        }
        eprintln!("拟合集排除：{} 个点（来自 {path}）", fit_poses.len());
    }

    // 限位
    if let Some(path) = &limits {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            eprintln!("{path}: not JSON");
            return ExitCode::from(2);
        };
        let mut l = [[f64::NEG_INFINITY, f64::INFINITY]; 6];
        let names = ["j1", "j2", "j3", "j4", "j5", "j6"];
        for (i, name) in names.iter().enumerate() {
            if let Some(arr) = v.get(*name).and_then(|x| x.as_array())
                && arr.len() == 2
                && let (Some(a), Some(b)) = (arr[0].as_f64(), arr[1].as_f64())
            {
                l[i] = [a, b];
            }
        }
        opts.limits = Some(l);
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
        "  落在拟合集里被排除：{}；组内重复被去重：{}；物理不可达被丢弃：{}；限位夹紧：{}",
        result.stats.dup_fit,
        result.stats.dup_in_group,
        result.stats.unreachable,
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

    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("cannot create {out}: {e}");
        return ExitCode::FAILURE;
    }
    let dir = Path::new(&out);
    for p in &result.poses {
        let path = dir.join(format!("{}.KL", p.kl));
        if let Err(e) = std::fs::write(&path, result.kl_source(p)) {
            eprintln!("cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
    }
    let index = dir.join("index.jsonl");
    if let Err(e) = std::fs::write(&index, result.index_jsonl()) {
        eprintln!("cannot write {}: {e}", index.display());
        return ExitCode::FAILURE;
    }
    println!("wrote {} + {total} 个 .KL", index.display());

    if let Some(sheet) = result.semantic_sheet(opts.model.as_ref()) {
        let path = dir.join("semantic_sheet.md");
        if let Err(e) = std::fs::write(&path, sheet) {
            eprintln!("cannot write {}: {e}", path.display());
            return ExitCode::FAILURE;
        }
        println!("wrote {}（语义锚点实验用）", path.display());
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
