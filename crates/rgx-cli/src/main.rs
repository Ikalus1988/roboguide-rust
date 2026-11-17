//! rgx-cli — 命令行入口（门禁复跑 / 差分对拍 / 工具链）。

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | None => {
            println!(
                "rgx {} (roboguide-rust, phase P0)",
                env!("CARGO_PKG_VERSION")
            );
        }
        Some("gates") => {
            println!("gate commands land with each phase gate (see docs/acceptance-gates.md)");
        }
        Some(other) => {
            eprintln!("rgx: unknown command '{other}' (try --version or gates)");
            std::process::exit(2);
        }
    }
}
