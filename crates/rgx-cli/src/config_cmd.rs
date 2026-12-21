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
    let mut model_spec: Option<&str> = None;
    let mut convention_path: Option<&str> = None;
    let mut json = false;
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
            "--model" => {
                i += 1;
                match args.get(i) {
                    Some(v) => model_spec = Some(v),
                    None => {
                        eprintln!("--model needs a label or a .def path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--convention" => {
                i += 1;
                match args.get(i) {
                    Some(v) => convention_path = Some(v),
                    None => {
                        eprintln!("--convention needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--json" => json = true,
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
        // 约定：给了文件就用文件（几何量规则需要 --model 才能取到量）；否则合成默认值。
        let (conv, conv_src) = match convention_path {
            Some(p) => match std::fs::read_to_string(p)
                .map_err(|e| e.to_string())
                .and_then(|t| ConfigConvention::from_json(&t).map_err(|e| e.to_string()))
            {
                Ok(c) => (c, p.to_string()),
                Err(e) => {
                    eprintln!("INVALID {p}: {e}");
                    return ExitCode::from(2);
                }
            },
            None => (
                ConfigConvention::synthetic_default(),
                "synthetic_default".to_string(),
            ),
        };
        // 模型（可选）：几何量形式的字母规则（elbow_angle_deg / wrist_x_mm）要靠它算。
        let model = match model_spec {
            Some(m) => match crate::kin_resolve_model(m) {
                Ok(model) => Some(model),
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            },
            None => None,
        };
        let dyn_model = model
            .as_ref()
            .map(|m| m as &dyn rgx_kin::fk::KinematicModel);
        let cfg = conv.derive_with_model(&nums, dyn_model);
        let rules = [
            ("front", conv.front.map(|r| r.describe())),
            ("up", conv.up.map(|r| r.describe())),
            ("top", conv.top.map(|r| r.describe())),
        ];
        if json {
            let out = serde_json::json!({
                "joints": nums,
                "model": model.as_ref().map(|m| m.name.as_str()),
                "config": cfg.to_string_canonical(),
                "letters": {"front": cfg.front, "up": cfg.up, "top": cfg.top},
                "turns": [cfg.turn_j1, cfg.turn_j4, cfg.turn_j6],
                "rules": {"front": rules[0].1, "up": rules[1].1, "top": rules[2].1},
                "convention_source": conv_src,
                "convention_synthetic": conv.synthetic,
                "convention_source_kind": conv.source.as_str(),
            });
            println!("{out}");
            return ExitCode::SUCCESS;
        }
        println!("joints=[{spec}]");
        println!("config = {cfg}");
        for (name, rule) in rules {
            println!(
                "  {name:5} {}",
                rule.unwrap_or_else(|| "（未辨识 ⇒ 不参与支比较）".to_string())
            );
        }
        if conv.synthetic {
            println!(
                "note: 用 ConfigConvention::synthetic_default 推导（{}）——\
                 这套约定是**合成值，未与 ROBOGUIDE 对拍**；FANUC 口径需显式 --convention",
                conv.describe()
            );
        } else {
            println!(
                "note: 约定来自 {conv_src}（source={}，synthetic={}）",
                conv.source.as_str(),
                conv.synthetic
            );
        }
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
    const FIELDS: [&str; 6] = ["x", "y", "z", "w", "p", "r"];
    let mut out = [0.0f64; 6];
    for (i, p) in parts.iter().enumerate() {
        let v = p.parse::<f64>().map_err(|_| format!("bad number '{p}'"))?;
        if !v.is_finite() {
            return Err(format!(
                "field {} ({}): non-finite number '{p}'（NaN/Inf 不允许）",
                i + 1,
                FIELDS[i]
            ));
        }
        out[i] = v;
    }
    Ok(out)
}
