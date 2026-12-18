//! 示例工具：把分节 STL 合成 rgx 的 `rig.json`（多节 `triangle_soup`）。
//!
//! 用法：
//! ```bash
//! cargo run -p rgx-geom --example make_rig_from_stl -- \
//!     --meshes-dir examples/m900ib/meshes \
//!     --out examples/m900ib/m900ib_rig_mm.json \
//!     --scale 1000
//! ```
//!
//! 默认映射：`base_link:0,link_1:1,...,link_6:6`；可用 `--link name:index` 覆盖。
//! 默认缩放 `1000`（ROS-Industrial STL 为米，rgx 运动学为毫米），保留 3 位小数。

use std::path::PathBuf;

use rgx_geom::stl_rig::{DEFAULT_DECIMALS, DEFAULT_RIG_COMMENT, convert_stl_dir};

const DEFAULT_LINKS: &[(&str, usize)] = &[
    ("base_link", 0),
    ("link_1", 1),
    ("link_2", 2),
    ("link_3", 3),
    ("link_4", 4),
    ("link_5", 5),
    ("link_6", 6),
];

const HELP: &str = "\
Usage: make_rig_from_stl --meshes-dir <dir> --out <rig.json> [options]

Options:
  --meshes-dir <dir>  含分节 STL 的目录（base_link.stl / link_1.stl ...）
  --out <path>        输出 rig.json 路径
  --scale <number>    顶点缩放倍率（默认 1000：米 -> 毫米）
  --decimals <n>      坐标保留小数位（默认 3，即 0.001 mm）
  --link <name:index> 追加/覆盖连杆映射（可重复；给定时忽略默认映射）
  -h, --help          显示帮助
";

fn main() {
    if let Err(message) = run() {
        eprintln!("make_rig_from_stl: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut meshes_dir: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut scale = 1000.0f64;
    let mut decimals = DEFAULT_DECIMALS;
    let mut custom_links: Vec<(String, usize)> = Vec::new();

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--meshes-dir" => {
                meshes_dir = Some(PathBuf::from(next_value(&mut args, "--meshes-dir")?));
            }
            "--out" => {
                out_path = Some(PathBuf::from(next_value(&mut args, "--out")?));
            }
            "--scale" => {
                let raw = next_value(&mut args, "--scale")?;
                scale = raw
                    .parse::<f64>()
                    .map_err(|_| format!("invalid --scale value '{raw}'"))?;
            }
            "--decimals" => {
                let raw = next_value(&mut args, "--decimals")?;
                decimals = raw
                    .parse::<u32>()
                    .map_err(|_| format!("invalid --decimals value '{raw}'"))?;
            }
            "--link" => {
                let raw = next_value(&mut args, "--link")?;
                let (name, index) = raw
                    .rsplit_once(':')
                    .ok_or_else(|| format!("invalid --link value '{raw}' (need name:index)"))?;
                let index = index
                    .parse::<usize>()
                    .map_err(|_| format!("invalid link index in '{raw}'"))?;
                custom_links.push((name.to_string(), index));
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            other => {
                return Err(format!("unknown argument '{other}'\n{HELP}"));
            }
        }
    }

    let meshes_dir = meshes_dir.ok_or("missing --meshes-dir")?;
    let out_path = out_path.ok_or("missing --out")?;
    let links: Vec<(&str, usize)> = if custom_links.is_empty() {
        DEFAULT_LINKS.to_vec()
    } else {
        custom_links
            .iter()
            .map(|(name, index)| (name.as_str(), *index))
            .collect()
    };

    let reports = convert_stl_dir(
        &meshes_dir,
        &out_path,
        scale,
        &links,
        decimals,
        DEFAULT_RIG_COMMENT,
    )
    .map_err(|e| e.to_string())?;

    let total: usize = reports.iter().map(|r| r.triangles).sum();
    for r in &reports {
        println!(
            "{}: {} tris, x[{:.0},{:.0}] y[{:.0},{:.0}] z[{:.0},{:.0}] -> link_index {}",
            r.name,
            r.triangles,
            r.min[0],
            r.max[0],
            r.min[1],
            r.max[1],
            r.min[2],
            r.max[2],
            r.link_index
        );
    }
    println!(
        "wrote {}: {} links, {} triangles",
        out_path.display(),
        reports.len(),
        total
    );
    Ok(())
}

fn next_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    args.next()
        .ok_or_else(|| format!("missing value after {flag}"))
}
