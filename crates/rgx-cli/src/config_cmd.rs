//! `rgx kin cfg`：FANUC 构型串的解析/规范化/比较；可选按显式约定推导。
//!
//! ```bash
//! rgx kin cfg "N U T, 0, 0, 0"                 # 解析并规范化输出
//! rgx kin cfg --joints 0,0,10,0,20,0            # 按合成约定推导（标注 synthetic）
//! rgx kin cfg --compare "N U T,0,0,0" "N U T,1,0,0"
//! ```

use std::process::ExitCode;

use rgx_kin::config::{ConfigConvention, RobotConfig};

pub fn run(args: &[&str]) -> ExitCode {
    let mut spec: Option<&str> = None;
    let mut joints: Option<&str> = None;
    let mut compare: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--joints" => {
                i += 1;
                match args.get(i) {
                    Some(v) => joints = Some(v),
                    None => {
                        eprintln!("--joints needs 6 comma-separated degrees");
                        return ExitCode::from(2);
                    }
                }
            }
            "--compare" => {
                i += 1;
                match args.get(i) {
                    Some(v) => compare = Some(v),
                    None => {
                        eprintln!("--compare needs the other config string");
                        return ExitCode::from(2);
                    }
                }
            }
            other if !other.starts_with('-') && spec.is_none() => spec = Some(other),
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx kin cfg \"N U T, 0, 0, 0\" | --joints j1..j6 | --compare \"<cfg>\""
                );
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    // 推导模式
    if let Some(spec) = joints {
        let nums = match parse_six(spec) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        };
        let conv = ConfigConvention::synthetic_default();
        let cfg = conv.derive(&nums);
        println!("joints=[{spec}]");
        println!("config = {cfg}");
        println!(
            "note: 用 ConfigConvention::synthetic_default 推导（front 区间 {:?}、J3 符号 {}、J5 符号 {}）——\
             这套约定是**合成值，未与 ROBOGUIDE 对拍**；FANUC 口径需 S4 数据校准",
            conv.front_j1_range, conv.up_j3_sign, conv.top_j5_sign
        );
        return ExitCode::SUCCESS;
    }

    let Some(spec) = spec else {
        eprintln!("usage: rgx kin cfg \"N U T, 0, 0, 0\" | --joints j1..j6 | --compare \"<cfg>\"");
        return ExitCode::from(2);
    };
    let a = match RobotConfig::parse(spec) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("INVALID '{spec}': {e}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(other) = compare {
        let b = match RobotConfig::parse(other) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("INVALID '{other}': {e}");
                return ExitCode::FAILURE;
            }
        };
        println!("a = {a}");
        println!("b = {b}");
        println!(
            "same_branch = {}（F/N U/D T/B 三字母）",
            if a.same_branch(&b) { "true" } else { "false" }
        );
        let d = a.turn_deltas(&b);
        println!("turn_deltas = [{}, {}, {}]（J1/J4/J6）", d[0], d[1], d[2]);
        println!("same_all = {}", a.same_all(&b));
        return ExitCode::SUCCESS;
    }

    println!("config = {a}");
    println!("branch: front={} up={} top={}", a.front, a.up, a.top);
    println!("turns: J1={} J4={} J6={}", a.turn_j1, a.turn_j4, a.turn_j6);
    ExitCode::SUCCESS
}

fn parse_six(spec: &str) -> Result<[f64; 6], String> {
    let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
    if parts.len() != 6 {
        return Err(format!("needs 6 numbers, got {}", parts.len()));
    }
    let mut out = [0.0f64; 6];
    for (i, p) in parts.iter().enumerate() {
        out[i] = p.parse::<f64>().map_err(|_| format!("bad number '{p}'"))?;
    }
    Ok(out)
}
