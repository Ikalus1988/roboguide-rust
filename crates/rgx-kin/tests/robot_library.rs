//! 真机定义冒烟：直接吃 ROBOGUIDE 机器人库里的 `*-3d.def`。
//!
//! 这些 `.def` 是厂商数据 ⇒ **不入库**（数据政策），所以本测试默认 `#[ignore]`：
//! 有真源的本机/采集机用
//! `cargo test -p rgx-kin -- --include-ignored --nocapture` 跑，
//! 或 `RGX_ROBOT_LIB=<dir>` 指向别处的库。
//!
//! 判据不是「全库 100% 解析」——库里有导轨/变位机等非 6 轴形态，本模块只承诺
//! 6 轴机器人本体（`JointAxisIndex>=0` 的链）。判据是：
//! 1. 金标准现用机型 `M10iA_12` 必须解析成功并能跑 FK；
//! 2. 全库解析率打印出来，失败清单逐条可见（不许静默）。

use std::path::Path;

use rgx_kin::fk;
use rgx_kin::model::{parse_robot_def, robot_library_dir};
use rgx_kin::pose;

fn library_dir() -> Option<std::path::PathBuf> {
    let dir = robot_library_dir();
    if dir.is_dir() { Some(dir) } else { None }
}

#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn golden_model_parses_and_solves_fk() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let path = dir.join("M10iA_12-3d.def");
    let text = std::fs::read_to_string(&path).expect("golden model def must be readable");
    let model = parse_robot_def(&text).expect("golden model def must parse");

    assert_eq!(model.name, "M-10iA 12");
    assert_eq!(model.joint_count(), 6);
    // 平行连杆是 M-10iA 系列的实打实结构，解析层必须看得见（FK 层点名未建模）。
    assert!(model.has_parallel_link());
    println!(
        "M10iA_12: links={} joints={} parallel_link={}",
        model.links.len(),
        model.joint_count(),
        model.has_parallel_link()
    );

    let chain = fk::forward(&model, &[0.0; 6]).expect("zero pose must solve");
    let tcp = chain.tcp_pose();
    // 零位自洽：θ=0 ⇒ TCP = 法兰节的 CAD 零位放置。
    let flange_zero = pose::translation(&model.links[model.links.len() - 1].zero_placement());
    let tcp_mm = chain.tcp_position();
    for i in 0..3 {
        assert!(
            (tcp_mm[i] - flange_zero[i]).abs() <= 1e-9,
            "zero pose must equal the CAD placement: {tcp_mm:?} vs {flange_zero:?}"
        );
    }
    // 合理性弱校验：零位 TCP 到基座原点的距离应与臂展同量级（M-10iA/12 = 1.42m 级）。
    let reach_mm = (tcp_mm[0].powi(2) + tcp_mm[1].powi(2) + tcp_mm[2].powi(2)).sqrt();
    println!("zero pose reach from base: {reach_mm:.1} mm");
    assert!(
        (500.0..2500.0).contains(&reach_mm),
        "zero pose reach {reach_mm:.1} mm is not plausible for a 6-axis handling robot"
    );
    println!(
        "zero pose tcp: x={:.3} y={:.3} z={:.3} w={:.3} p={:.3} r={:.3}",
        tcp.x, tcp.y, tcp.z, tcp.w, tcp.p, tcp.r
    );
    println!("unmodeled: {:?}", chain.unmodeled);
    assert!(chain.tcp_position().iter().all(|v| v.is_finite()));
}

#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn whole_library_parse_rate_is_reported() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let mut total = 0usize;
    let mut parsed = 0usize;
    let mut joints_6 = 0usize;
    let mut failures: Vec<String> = Vec::new();

    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("library dir must be readable")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with("-3d.def"))
        })
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "no *-3d.def in {}", dir.display());

    for path in &entries {
        total += 1;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("<bad-name>")
            .to_string();
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                failures.push(format!("{name}: read error {e}"));
                continue;
            }
        };
        match parse_robot_def(&text) {
            Ok(model) => {
                parsed += 1;
                let joints = model.joint_count();
                if joints == 6 {
                    joints_6 += 1;
                    // 零位自洽恒等式：θ=0 ⇒ TCP = 末节 CAD 零位放置。
                    let flange = model.links[model.links.len() - 1].zero_placement();
                    if let Ok(chain) = fk::forward(&model, &[0.0; 6]) {
                        let a = chain.tcp_position();
                        let b = pose::translation(&flange);
                        if (0..3).any(|i| (a[i] - b[i]).abs() > 1e-6) {
                            failures.push(format!("{name}: zero pose != CAD placement"));
                        }
                    }
                }
                // 6 轴本体应当至少能解零位；解体失败要看得见。
                if joints == 6
                    && let Err(e) = fk::forward(&model, &[0.0; 6])
                {
                    let indices: Vec<i32> = model
                        .links
                        .iter()
                        .filter(|l| l.is_joint())
                        .map(|l| l.pxyz_rxyz_index)
                        .collect();
                    failures.push(format!(
                        "{name}: 6-axis FK at zero pose: {e} (indices={indices:?})"
                    ));
                }
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }

    let pct = 100.0 * parsed as f64 / total as f64;
    println!(
        "library {}: total={total} parsed={parsed} ({pct:.1}%) six_axis={joints_6} failures={}",
        dir.display(),
        failures.len()
    );
    for f in failures.iter().take(20) {
        println!("  FAIL {f}");
    }
    if failures.len() > 20 {
        println!("  ... {} more", failures.len() - 20);
    }

    // 判据：多数条目必须是 6 轴本体且解析成功（导轨/变位机等形态另算）。
    assert!(
        joints_6 * 2 > total,
        "expected a 6-axis majority in the library, got {joints_6}/{total}"
    );
    assert!(
        pct >= 80.0,
        "parse rate {pct:.1}% ({parsed}/{total}) below 80% — parser drifted from the vendor format"
    );
    let _ = Path::new(&dir);
}
