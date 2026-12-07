//! `rgx-studio-selftest` —— 工作台的无头冒烟（**不需要 Bevy、不需要显示器**）。
//!
//! 为什么单独一个 bin：`rgx-gui` 在 `--features workbench` 后面（Bevy），而本机 WSL
//! 上 Bevy 被 ALSA 挡着编不了 ⇒ 若要「在能跑的门禁里证明业务链跑通」，就必须有一个
//! **不带 workbench 依赖**的入口。这个 bin 只依赖 `rgx_viz::studio`（纯 Rust）。
//!
//! 用法：
//!
//! ```text
//! rgx-studio-selftest                        # 用仓内合成夹具（tests/fixtures/synth6-3d.def）
//! rgx-studio-selftest --def X.def --traj traj.jsonl
//! rgx-studio-selftest --rgx /path/to/rgx     # 有 rgx 时优先走「子进程吐 JSONL」那条真路
//! ```
//!
//! 退出码：0 = 全绿；1 = 有 FAIL；2 = 参数错误。

use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> &'static str {
    "rgx-studio-selftest —— 工作台无头冒烟\n\n\
     用法:\n\
       rgx-studio-selftest [--def X.def] [--traj traj.jsonl] [--fixtures DIR] [--rgx PATH]\n\n\
     不带参数 = 用 <crate>/../../tests/fixtures 里的合成夹具（非厂商数据）。\n\
     有 rgx 可执行文件（PATH 或 RGX_BIN 或 --rgx）时，第 4 步走「子进程吐 JSONL」的真路；\n\
     没有则退回「内置 J 段 → 写成 JSONL → 读回」，仍然覆盖 JSONL 解析这段。\n"
}

fn next_path(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<PathBuf, String> {
    args.next()
        .map(PathBuf::from)
        .ok_or_else(|| format!("{flag} 缺参数"))
}

fn main() -> ExitCode {
    let mut def: Option<PathBuf> = None;
    let mut traj: Option<PathBuf> = None;
    let mut fixtures: Option<PathBuf> = None;
    let mut rgx: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let parsed = match a.as_str() {
            "--def" | "--model" => next_path(&mut args, &a).map(|p| def = Some(p)),
            "--traj" => next_path(&mut args, &a).map(|p| traj = Some(p)),
            "--fixtures" => next_path(&mut args, &a).map(|p| fixtures = Some(p)),
            "--rgx" => next_path(&mut args, &a).map(|p| rgx = Some(p)),
            "-h" | "--help" => {
                print!("{}", usage());
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("rgx-studio-selftest {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => Err(format!("不认识的参数：{other}\n\n{}", usage())),
        };
        if let Err(e) = parsed {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    }
    let code = rgx_viz::studio::selftest::run(
        def.as_deref(),
        traj.as_deref(),
        fixtures.as_deref(),
        rgx.as_deref(),
    );
    ExitCode::from(code)
}
