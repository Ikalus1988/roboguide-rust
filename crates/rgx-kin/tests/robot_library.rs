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

use rgx_kin::config::{ConfigConvention, RobotConfig, TieBreak, select_by_branch_with_model};
use rgx_kin::fk;
use rgx_kin::ik;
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
    // 零位自洽：θ=0 ⇒ TCP = 法兰节的零位放置 **换到控制器基座系**。
    //
    // ⚠ **这条断言原先写错了**（2026-12-01 修正）：`zero_placement()` 是 **CAD 系**
    // （原点 = 底座安装面），而 `fk::forward` 的输出在**控制器基座系**（J1 轴在原点，
    // 见 fk.rs 的「基座偏置」段）。两者差一个 `base_offset()`。
    // M10iA_12 的 Axis1 是 `Pz=450` ⇒ CAD 系 z=1250、控制器系 z=800，差正好 450 ——
    // 旧断言把这两个系混着比，于是**长期失败**（而且它是 `#[ignore]`，CI 不跑，
    // 所以没人发现；同一份误写让全库测试报了 114 个 `zero pose != CAD placement`）。
    let base = model.base_offset();
    let flange_cad = pose::translation(&model.links[model.links.len() - 1].zero_placement());
    let flange_zero = [
        flange_cad[0] - base[0],
        flange_cad[1] - base[1],
        flange_cad[2] - base[2],
    ];
    let tcp_mm = chain.tcp_position();
    for i in 0..3 {
        assert!(
            (tcp_mm[i] - flange_zero[i]).abs() <= 1e-9,
            "zero pose must equal the CAD placement shifted into the controller base frame:              tcp={tcp_mm:?} vs flange_cad={flange_cad:?} - base_offset={base:?} = {flange_zero:?}"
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
                    // 零位自洽恒等式：θ=0 ⇒ TCP = 末节零位放置 **换到控制器基座系**。
                    // ⚠ 必须减 `base_offset()`：`zero_placement()` 在 CAD 系、`forward()`
                    // 在控制器基座系（2026-12-01 修正；旧写法没减 ⇒ 134/156 全被判失败，
                    // 而它是 `#[ignore]` 所以长期没人发现）。
                    let flange = model.links[model.links.len() - 1].zero_placement();
                    let base = model.base_offset();
                    if let Ok(chain) = fk::forward(&model, &[0.0; 6]) {
                        let a = chain.tcp_position();
                        let f = pose::translation(&flange);
                        let want = [f[0] - base[0], f[1] - base[1], f[2] - base[2]];
                        if (0..3).any(|i| (a[i] - want[i]).abs() > 1e-6) {
                            failures.push(format!(
                                "{name}: zero pose != CAD placement - base_offset                                  (tcp={a:?} want={want:?})"
                            ));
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

/// `PxyzRxyzIndex ≠ 5` 的机型必须能算 FK，且几何必须**合理**（不是「不报错就行」）。
///
/// 这三个机型（M-710iC/50T、M20iA/20MT、M20iA/35MT）此前被「index≠5 ⇒ 未校准」
/// 这道过度保守的门挡掉（泛化门卡在 114/156）。
/// 2026-12-01 查清语义后撤掉：`PxyzRxyzIndex` 表示「零位摆放用哪些字段」，
/// **不是**旋转轴；旋转恒绕该节局部 Z，`ToZeroMul` 的旋转把局部 Z 摆到别的方向。
/// 实测这三个机型的 Axis1 局部 Z → 世界 **+X**（MT 系列的翻转/行走轴）。
///
/// 判据（三条都要，防止「只是不再报错」被当成修好了）：
/// 1. 零位 FK 出得了有限值；
/// 2. 零位 TCP 到基座的距离在**机器人臂展的合理量级**（0.3~3m）——
///    行走轴机型的臂展不会小于 0.3m、也不会大于 3m；
/// 3. **J1 转动真的改变位姿**（而且因为局部 Z 映射到世界 X，转动时 X 分量基本不变）——
///    这条区分「翻转轴」与「回转轴」：回转轴转起来 X/Y 都变，翻转轴转起来主要变 Y/Z。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn non_z_placement_index_models_solve_and_are_geometrically_sane() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let cases = [
        "M-710iC_50T-3d.def",
        "M20iA_20MT-3d.def",
        "M20iA_35MT-3d.def",
    ];
    let mut checked = 0usize;
    for name in cases {
        let path = dir.join(name);
        if !path.is_file() {
            println!("skip {name}: not in this library");
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("def readable");
        let model = parse_robot_def(&text).expect("def must parse");
        // 这三个机型确实有 index≠5 的关节节（否则这条测试没测到东西）
        assert!(
            model
                .links
                .iter()
                .any(|l| l.is_joint() && l.pxyz_rxyz_index != 5),
            "{name}: 预期有 PxyzRxyzIndex≠5 的关节节"
        );

        let zero = fk::forward(&model, &[0.0; 6]).expect("index≠5 不该拒绝 FK");
        let p0 = zero.tcp_position();
        assert!(
            p0.iter().all(|v| v.is_finite()),
            "{name}: 零位 TCP 必须有限：{p0:?}"
        );
        let reach = (p0[0] * p0[0] + p0[1] * p0[1] + p0[2] * p0[2]).sqrt();
        assert!(
            (300.0..3000.0).contains(&reach),
            "{name}: 零位 TCP 到基座 {reach:.0}mm 不像机器人臂展（期望 0.3~3m）；tcp={p0:?}"
        );

        // J1 转 30° 必须真的动；且 X 分量基本不变（局部 Z 已映射到世界 X）
        let turned = fk::forward(&model, &[30.0, 0.0, 0.0, 0.0, 0.0, 0.0])
            .expect("fk")
            .tcp_position();
        let moved = (0..3).any(|i| (p0[i] - turned[i]).abs() > 10.0);
        assert!(
            moved,
            "{name}: J1 转 30° 后位姿必须变：{p0:?} vs {turned:?}"
        );
        let dx = (turned[0] - p0[0]).abs();
        let dyz = ((turned[1] - p0[1]).powi(2) + (turned[2] - p0[2]).powi(2)).sqrt();
        assert!(
            dx < 1.0,
            "{name}: Axis1 的局部 Z 应已映射到世界 X ⇒ 转它时 X 几乎不变；\
             实测 dx={dx:.2}mm, dyz={dyz:.2}mm，p0={p0:?} turned={turned:?}"
        );
        println!("{name}: tcp0={p0:?} reach={reach:.0}mm dx={dx:.3}mm dyz={dyz:.0}mm");
        checked += 1;
    }
    assert!(checked > 0, "一个 case 都没跑到 ⇒ 库路径不对");
}

/// `P350iA_45` 的「假不可达」回归（2026-12-09）：**自闭合 `LinkBase` 吞掉 `Axis1`**。
///
/// 现象（修前实测）：冒烟门拿 `kin fk` 打印的 3 位小数位姿反解，残差卡在
/// `pos=4.451e-4 mm / ori=1.556e-5 deg`，被 `pos_tol_mm=1e-4` 判 `NotConverged`，
/// 再由 `reach` 归成 `unreachable`。根因**不在 IK 求解器**：那个 def 的第一节写成
/// `<UnitLink Name="LinkBase" ... />`（自闭合），旧解析器往后找第一个 `</UnitLink>`
/// 命中 `Axis1` 的闭合 ⇒ `LinkBase` 拿走 `Axis1` 的 `ToZero`、`Axis1` 整个消失。
/// `joint_count()` 按「最大轴号 + 1」算 ⇒ 仍是 6、**不报错**，但 J1 是个没人用的
/// 轴号，FK 实际只有 5 自由度 ⇒ 一般位姿真的够不着。
///
/// 这条测试吃厂商 def ⇒ 与本文件其余用例一样 `#[ignore]`（数据政策：不入库），
/// 采集机上跑：
/// `cargo test -p rgx-kin --test robot_library -- --include-ignored --nocapture`
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn p350ia45_self_closing_linkbase_keeps_j1_and_solves_the_smoke_pose() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let path = dir.join("P350iA_45-3d.def");
    if !path.is_file() {
        println!("skip: {} not in this library", path.display());
        return;
    }
    let text = std::fs::read_to_string(&path).expect("def readable");
    let model = parse_robot_def(&text).expect("def must parse");

    let names: Vec<String> = model.links.iter().map(|l| l.name.clone()).collect();
    assert_eq!(
        names,
        vec![
            "LinkBase",
            "Axis1",
            "Axis2",
            "Axis3",
            "Axis4",
            "Axis5",
            "Axis6",
            "FacePlate"
        ],
        "自闭合 LinkBase 吞掉了 Axis1：{names:?}"
    );
    assert_eq!(model.joint_count(), 6);

    let j = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
    let raw = fk::forward(&model, &j).expect("fk").tcp_pose();
    let moved = {
        let mut j2 = j;
        j2[0] += 30.0;
        let b = fk::forward(&model, &j2).expect("fk").tcp_pose();
        ((raw.x - b.x).powi(2) + (raw.y - b.y).powi(2) + (raw.z - b.z).powi(2)).sqrt()
    };
    assert!(moved > 100.0, "J1 转 30° 只动了 {moved:.3} mm ⇒ J1 没进链");

    // 与冒烟门同口径：3 位小数回灌
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    let target = pose::Pose::new(
        r3(raw.x),
        r3(raw.y),
        r3(raw.z),
        r3(raw.w),
        r3(raw.p),
        r3(raw.r),
    );
    let opts = rgx_kin::ik::IkOptions::default();
    let sols = rgx_kin::ik::solve(&model, &target, &opts).unwrap_or_else(|e| {
        panic!("P350iA_45 的 3 位小数位姿必须可解（修前这里就是 Unreachable）：{e}")
    });
    let best = sols.first().expect("至少一个解");
    println!(
        "P350iA_45: links={} joints={} J1 moves {:.1} mm; solutions={} best pos={:.3e} mm ori={:.3e} deg",
        model.links.len(),
        model.joint_count(),
        moved,
        sols.len(),
        best.pos_err_mm,
        best.ori_err_deg
    );
    assert!(
        best.pos_err_mm <= opts.pos_tol_mm,
        "pos_err={:.3e} 超过判据 {:.3e} mm",
        best.pos_err_mm,
        opts.pos_tol_mm
    );
    assert!(best.ori_err_deg <= opts.ori_tol_deg);
}

/// **W/P/R 与控制器逐位一致**（2026-12-12 P0 缺陷的回归，`CR-14iA/L`）。
///
/// 证据来源：Lead 在真 ROBOGUIDE 工位 `RGXCRX01HandlingPRO1`（机器人 `CR-14iA/L`）
/// 用控制器 `SHOW CURPOS` 读的四组位姿，与 `rgx kin fk` 同一组关节角比对。
/// 修前：位置全对、`P` 全对，**`W` 与 `R` 互换**（标签把 `w` 当成了绕 Z 的角）。
/// 修后：`R = Rz(R)·Ry(P)·Rx(W)`（`W` 绕 X、`P` 绕 Y、`R` 绕 Z），与控制器同字母。
///
/// 期望值**照抄控制器读数**，不许改（改了就是拿我们自己的输出当金标准）。
///
/// 容差口径（2026-12-12 实测修正）：控制器 `SHOW CURPOS` 只显示**三位小数**，
/// 读数本身带 ±5e-4 的量化误差 ⇒ 与它对拍时的物理下限就是「我们算的 3 位小数 ==
/// 控制器显示的 3 位小数」（位置、姿态同一条规矩）。在此之上再加一条宽松界
/// （位置 ≤ 1e-3 mm、姿态 ≤ 1e-3°），保证失败信息能看出差多少。
/// 想按 1e-6° 对拍，得让 Lead 在控制器侧读**未截断**的内部值，不是这个屏幕字段。
///
/// 没有机器人库的机器上跳过（厂商 def 不入库，数据政策）。
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[test]
fn cr14ia_wpr_matches_the_controller_show_curpos() {
    let Some(dir) = library_dir() else {
        eprintln!("skip: 没有机器人库（设 RGX_ROBOT_LIB）");
        return;
    };
    let path = dir.join("CR-14iA_L-3d.def");
    let Ok(text) = std::fs::read_to_string(&path) else {
        eprintln!("skip: 读不到 {}", path.display());
        return;
    };
    let model = parse_robot_def(&text).expect("CR-14iA_L def must parse");

    // (关节角, 控制器 SHOW CURPOS) —— 4 组非对称姿态（零位与 J6=30 在互换下对称，不算证据）
    let cases: [([f64; 6], [f64; 6]); 4] = [
        (
            [0.0, 20.0, 20.0, 30.0, 0.0, 30.0],
            [658.364, 0.0, 617.364, 67.204, -28.024, 101.170],
        ),
        (
            [15.0, -10.0, 25.0, 0.0, 0.0, 0.0],
            [397.920, 106.622, 676.345, 0.0, -65.0, -165.0],
        ),
        (
            [30.0, 15.0, -20.0, 60.0, 45.0, -30.0],
            [524.005, 359.103, 321.479, 77.791, -64.697, 169.012],
        ),
        (
            [0.0, 0.0, 0.0, 0.0, 45.0, 0.0],
            [526.569, 0.0, 531.569, 0.0, -45.0, 180.0],
        ),
    ];

    for (joints, want) in cases {
        let chain = fk::forward(&model, &joints).expect("fk");
        let got = chain.tcp_pose();
        let got = [got.x, got.y, got.z, got.w, got.p, got.r];
        println!("j={joints:?} -> got={got:?} want={want:?}");
        for k in 0..3 {
            assert!(
                (got[k] - want[k]).abs() <= 1e-3,
                "j={joints:?} 位置轴 {k}: got {:.6} want {:.3}",
                got[k],
                want[k]
            );
            // 逐位匹配：3 位小数必须与控制器显示的位数完全一致
            assert!(
                (round3(got[k]) - want[k]).abs() <= 1e-9,
                "j={joints:?} 位置轴 {k}: 3 位小数 {:.3} != 控制器 {:.3}",
                got[k],
                want[k]
            );
        }
        // 姿态按 360° 折算后比（±180 是同一个角）
        for k in 3..6 {
            let mut d = (got[k] - want[k]) % 360.0;
            if d > 180.0 {
                d -= 360.0;
            }
            if d < -180.0 {
                d += 360.0;
            }
            assert!(
                d.abs() <= 1e-3,
                "j={joints:?} 姿态 {}: got {:.9} want {:.3}（差 {d:.9}°）",
                ["W", "P", "R"][k - 3],
                got[k],
                want[k]
            );
            // 逐位匹配：3 位小数必须与控制器显示的位数完全一致
            let mut dr = (round3(got[k]) - want[k]) % 360.0;
            if dr > 180.0 {
                dr -= 360.0;
            }
            if dr < -180.0 {
                dr += 360.0;
            }
            assert!(
                dr.abs() <= 1e-9,
                "j={joints:?} 姿态 {}: 3 位小数 {:.3} != 控制器 {:.3}",
                ["W", "P", "R"][k - 3],
                got[k],
                want[k]
            );
        }

        // 判据 ②：**反组矩阵 == FK 旋转矩阵**（`Rz(R)·Ry(P)·Rx(W)`，逐元素 < 1e-9）。
        // 这一条钉的是「字母 ↔ 轴」而不是「数字自洽」：若把 W/R 换回去，下面的
        // `rz_ry_rx` 反组就与原阵对不上。
        let m = chain.tcp;
        let rebuilt = pose::mat4_mul(
            pose::mat4_mul(
                pose::rot_z(got[5].to_radians()),
                pose::rot_y(got[4].to_radians()),
            ),
            pose::rot_x(got[3].to_radians()),
        );
        for i in 0..3 {
            for j in 0..3 {
                assert!(
                    (m[i][j] - rebuilt[i][j]).abs() < 1e-9,
                    "j={joints:?} 反组矩阵 [{i}][{j}]: {:+.12} vs {:+.12}",
                    m[i][j],
                    rebuilt[i][j]
                );
            }
        }
    }
}

/// CR-14iA/L 的**构型几何量**：用 2026-12-12 真机 27 个观测当留出集（`docs/k4-cr14-result.md` §14）。
///
/// 判据全部是**结构零**，没有拟合阈值：
/// - `elbow_angle_deg < 0 ⇒ U`、`> 0 ⇒ D`（零 = 上臂与前臂共线）；
/// - `wrist_x_mm > 0 ⇒ T`、`< 0 ⇒ B`（零 = 腕心穿过 J1 轴平面）；
/// - `J5 > 0 ⇒ F`、`≤ 0 ⇒ N`（腕解支）。
///
/// 真机观测（含边界点 +10.3/−4.0 与 J1=120 的臂架坐标对照）在下面逐条钉住；
/// 同时钉两条不变性：J4/J5/J6 不许动肘角与腕心 x，J1 回转不许动臂架量。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn cr14_config_geometry_separates_real_u_d_and_t_b_observations() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let text = std::fs::read_to_string(dir.join("CR-14iA_L-3d.def"))
        .expect("CR-14iA_L-3d.def must be readable");
    let model = parse_robot_def(&text).expect("CR-14iA/L def must parse");

    // (关节, 真机 cfg 三字母)。来源：k4 §14.2 的 25 个唯一姿态 + §11 的 G-90A/G+90A + 本位。
    let cases: [([f64; 6], char, char, char); 15] = [
        ([0.0, 20.0, 20.0, 0.0, 30.0, 0.0], 'F', 'U', 'T'),
        ([0.0, 20.0, 20.0, 0.0, -30.0, 0.0], 'N', 'U', 'T'),
        ([0.0, 20.0, 20.0, 0.0, 0.0, 0.0], 'N', 'U', 'T'),
        ([0.0, 0.0, 0.0, 0.0, 45.0, 0.0], 'F', 'U', 'T'),
        ([0.0, 20.0, 20.0, 180.0, -30.0, 180.0], 'N', 'U', 'T'),
        ([0.0, -20.0, 68.0, 0.0, 30.0, 0.0], 'F', 'U', 'T'),
        ([0.0, -20.0, 70.0, 0.0, 30.0, 0.0], 'F', 'U', 'T'),
        ([0.0, -20.0, 72.0, 0.0, 30.0, 0.0], 'F', 'U', 'B'),
        ([0.0, -20.0, 90.0, 0.0, 30.0, 0.0], 'F', 'U', 'B'),
        ([0.0, -30.0, 90.0, 0.0, 30.0, 0.0], 'F', 'U', 'B'),
        (
            [1.644, 59.370, 64.131, -164.896, 64.917, 173.477],
            'F',
            'D',
            'T',
        ),
        (
            [5.370, 57.170, 59.241, -125.438, 70.961, -24.626],
            'F',
            'D',
            'T',
        ),
        // 边界近邻（2026-12-12 第三批）：模型肘角零点在 J3≈25.24；腕心零点在 J3≈71.3。
        ([0.0, 60.0, 25.0, 0.0, 30.0, 0.0], 'F', 'U', 'T'), // elbow −0.24°，真机 U
        ([0.0, 60.0, 26.0, 0.0, 30.0, 0.0], 'F', 'D', 'T'), // elbow +0.76°，真机 D
        ([0.0, -20.0, 71.0, 0.0, 30.0, 0.0], 'F', 'U', 'T'), // wrist_x +3.2mm，真机 T
    ];

    let geom = |j: &[f64; 6]| -> (f64, f64) {
        let chain = fk::forward(&model, j).expect("FK must succeed for CR-14iA/L");
        let get = |name: &str| {
            chain
                .geometry
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| *v)
                .unwrap_or_else(|| panic!("geometry 缺 {name}：{:?}", chain.geometry))
        };
        (get("elbow_angle_deg"), get("wrist_x_mm"))
    };

    for (j, f, u, t) in cases {
        let (elbow, wrist_x) = geom(&j);
        let got = (
            if j[4] > 0.0 { 'F' } else { 'N' },
            if elbow < 0.0 { 'U' } else { 'D' },
            if wrist_x > 0.0 { 'T' } else { 'B' },
        );
        assert_eq!(
            got,
            (f, u, t),
            "j={j:?}：真机 {f}{u}{t}、模型 {got:?}（elbow={elbow:.3}°, wrist_x={wrist_x:.3}mm）"
        );
    }

    // 不变性 ①：J4/J5/J6 不许动肘角与腕心 x（腕关节只搬 TCP，不搬臂）。
    let base = [0.0, -20.0, 70.0, 0.0, 30.0, 0.0];
    let (e0, w0) = geom(&base);
    for wrist in [
        [0.0, 30.0, 0.0],
        [90.0, -45.0, 120.0],
        [180.0, -30.0, 180.0],
    ] {
        let j = [base[0], base[1], base[2], wrist[0], wrist[1], wrist[2]];
        let (e, w) = geom(&j);
        assert!((e - e0).abs() < 1e-9, "J4..J6 动了肘角：{e0} → {e}");
        assert!((w - w0).abs() < 1e-9, "J4..J6 动了腕心 x：{w0} → {w}");
    }

    // 不变性 ②：J1 回转不许动臂架量（J1=120 时世界 x 已经翻负，臂架量仍不变）。
    for j1 in [30.0, 90.0, 120.0, -120.0] {
        let j = [j1, -20.0, 70.0, 0.0, 30.0, 0.0];
        let (e, w) = geom(&j);
        assert!((e - e0).abs() < 1e-9, "J1={j1} 动了肘角：{e0} → {e}");
        assert!((w - w0).abs() < 1e-9, "J1={j1} 动了腕心 x：{w0} → {w}");
    }
}

/// CR-14iA/L 的**约定文件**（2026-12-12 真机对拍）：三条规则都取结构零。
///
/// `front` = `J5 > 0`（腕解支，线性规则）、`up` = `-elbow_angle_deg > 0`（U ⇔ 肘角为负）、
/// `top` = `wrist_x_mm > 0`（T ⇔ 腕心在 J1 轴平面正侧）。输出直接对拍**真机 cfg 串**（含 turn）。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn cr14_convention_derives_real_config_strings() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let text = std::fs::read_to_string(dir.join("CR-14iA_L-3d.def"))
        .expect("CR-14iA_L-3d.def must be readable");
    let model = parse_robot_def(&text).expect("CR-14iA/L def must parse");
    // 约定是**仓内夹具**（tests/fixtures/config_convention_cr14.json），不在这儿重打一遍：
    // 文档、CLI 用法与测试读同一份文件，漂了会立刻红。
    let conv_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/config_convention_cr14.json");
    let conv_text =
        std::fs::read_to_string(&conv_path).unwrap_or_else(|e| panic!("读不到 {conv_path:?}: {e}"));
    let conv = ConfigConvention::from_json(&conv_text).expect("convention json");

    // (关节, 真机 cfg 串) —— 含腕翻转的 turn（0,1,1）与 J1 回转、边界点。
    let cases: [([f64; 6], &str); 6] = [
        ([0.0, 20.0, 20.0, 0.0, 30.0, 0.0], "F U T, 0, 0, 0"),
        ([0.0, 20.0, 20.0, 0.0, -30.0, 0.0], "N U T, 0, 0, 0"),
        ([0.0, 20.0, 20.0, 180.0, -30.0, 180.0], "N U T, 0, 1, 1"),
        ([0.0, -20.0, 72.0, 0.0, 30.0, 0.0], "F U B, 0, 0, 0"),
        (
            [0.0, 59.370, 64.131, -164.896, 64.917, 173.477],
            "F D T, 0, 0, 0",
        ),
        ([120.0, 20.0, 20.0, 0.0, 30.0, 0.0], "F U T, 0, 0, 0"),
    ];
    for (j, want) in cases {
        let cfg = conv.derive_with_model(&j, Some(&model));
        assert_eq!(cfg.to_string_canonical(), want, "j={j:?}");
    }
}

/// 端到端：给一个真机位姿，按约定选支，选出来的解与真机关节一致、cfg 串也一致。
///
/// 这条把「约定 → 支比较 → IK 选解 → 报 cfg」整条链钉住：只用几何量判支时，
/// 选支与报字母必须同时正确（曾经只有选支对、`selected_config` 因为用无模型 derive 报成 B）。
#[test]
#[ignore = "needs the ROBOGUIDE robot library on disk (vendor data, never committed)"]
fn cr14_ik_by_geometric_config_picks_the_real_g90a_solution() {
    let Some(dir) = library_dir() else {
        panic!(
            "robot library not found at {} — set RGX_ROBOT_LIB",
            robot_library_dir().display()
        );
    };
    let text = std::fs::read_to_string(dir.join("CR-14iA_L-3d.def"))
        .expect("CR-14iA_L-3d.def must be readable");
    let model = parse_robot_def(&text).expect("CR-14iA/L def must parse");
    let conv_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/config_convention_cr14.json");
    let conv_text =
        std::fs::read_to_string(&conv_path).unwrap_or_else(|e| panic!("读不到 {conv_path:?}: {e}"));
    let conv = ConfigConvention::from_json(&conv_text).expect("convention json");

    // 真机 G-90A 的两个解（同一 TCP）：选 F D T 必须落到 1.644,59.370,… 这组。
    let target_joints = [1.644, 59.370, 64.131, -164.896, 64.917, 173.477];
    let target = fk::forward(&model, &target_joints).expect("FK").tcp_pose();
    let sols = ik::solve(&model, &target, &ik::IkOptions::default()).expect("IK");
    let requested = RobotConfig::parse("F D T, 0, 0, 0").expect("cfg");
    let sel =
        select_by_branch_with_model(&sols, &requested, &conv, TieBreak::Neutral, Some(&model));
    let picked = sel.selected().expect("F D T 必须有一组解");
    for (got, want) in picked.joints.iter().zip(target_joints.iter()) {
        assert!(
            (got - want).abs() < 1e-3,
            "选到的解不对：got={:?} want={target_joints:?}",
            picked.joints
        );
    }
    assert_eq!(
        conv.derive_with_model(&picked.joints, Some(&model))
            .to_string_canonical(),
        "F D T, 0, 0, 0"
    );
}
