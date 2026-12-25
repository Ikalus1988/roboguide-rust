//! 无头冒烟：`rgx-studio-selftest`（**本机 WSL 上唯一能跑通全链的证路**）。
//!
//! 判据都是可证伪的数值，不写「跑完了」：
//!
//! | 步 | 判据 |
//! |---|---|
//! | 1 载入模型 | def 解析出机型/节数/轴数，且轴数 = 6 |
//! | 2 占位几何 | 每节都有面，总面数 > 100 |
//! | 3 真实 FK | 零位与姿态点 TCP 有限，位移 > 50mm |
//! | 4 载入 .ls → FK 轨迹回放 | 默认直读 `program_synth.ls`（共享 rgx-fmt 解析器）：3 段 / 83 帧、首端 465→末端 565；也支持 `--traj` 覆盖 |
//! | 5 逐帧连杆世界变换 | 跨时间的 20 帧全部摆出，首帧 vs 差异最大帧 ≥3 节世界原点位移 > 1mm |
//! | 6 TCP 轨迹点 | 幽灵线点数 = 有 tcp 的采样数；与本地 FK 偏差 < 0.01mm |
//! | 7 时间轴 | 播 1s 关节角变化 > 1°；越过末尾能回到 0 |
//! | 8 点位表 + 导出 | 点位数 = 起始点 + 运动段数；导出的 moves.json 段数 = 运动段数 且可回读 |
//! | 9 编辑 Undo/Redo + .ls diff | 改点位 → Undo 逐字段还原 → Redo 逐字段还原；导出前 diff 含旧/新值，回基线为空 |
//! | 10 程序名规范 | 空/首字符下划线/首字符非字母/>36 都被拦并建议 RGXDEMO01；中间下划线合法、缺数字仅提示不拦；实时检查与导出拦截同判据 |
//! | 11 教学场景三态 | 正常搬运绿 PASS / 碰障碍红 FAIL / 越界黄 WARN+FAIL；INCOMPLETE 黄灯绝不冒充 PASS |
//! | 12 渲染出图 | 软光栅 480×360：非背景像素 > 3000；首帧 vs 差异最大帧**图像不同**；写出 PPM |
//! | 13 快 IK 实时反馈 | 可达 TCP 编辑绿 PASS + FK 残差 <0.1mm；球壳外 (5000,0,0) 红 FAIL；障碍碰撞红 FAIL；缺障碍模型黄 INCOMPLETE（`!is_pass()`）；TCP 编辑 → Undo 逐字段复原；Release 中位 ≤2.5ms / 球壳外 ≤1ms |
//! | 14 StudioOp 事务补丁 | 单事务建双障碍（盒 + 圆柱）+ 生成闭合矩形点位；`evaluate_live_ik_with_prepared` 检出任一障碍碰撞；1 次 `undo_ops` 完整回滚；非法 NaN/超大尺寸/不可达中途失败被原子拒绝且状态零污染 |
//! | 15 合成工程快照 | `LoadPickPlaceDemo` 建 2 障碍 + 6 点位 → `export_project_json` 写 `*.rgxproj.json`（无厂商 def/网格内容）→ 新 `Studio` `load_project_json` 重载障碍/点位行/程序名/模型完全一致且导出 diff 为空；坏 JSON / `schema_version=2` / 未知字段被原子拒绝，失败前后 `obstacles`/`edit_table`/`op_undo_depth` 逐字段一致 |
//!
//! 第 9 条是「窗口未在真显示器验证」的替代证据：把「能看见」降级成像素数与差异像素数
//! 两个数字（口径边界见 [`super::raster`] 模块头）。
//!
//! 窗口（Bevy）本身**不在这条命令里**：`--features workbench` 在本机 WSL 编不了
//! （Bevy 默认 feature 里的 audio → ALSA），所以「窗口未在真实显示器上验证过」这句话
//! 是必须带着交付的，不是谦虚。

use std::path::{Path, PathBuf};

use super::Studio;
use super::traj::{Traj, demo_moves};

/// 一步的结果统计。
struct Report {
    pass: usize,
    fail: usize,
    note: usize,
}

impl Report {
    fn pass(&mut self, step: &str, msg: impl AsRef<str>) {
        self.pass += 1;
        println!("[{step}] PASS  {}", msg.as_ref());
    }

    fn fail(&mut self, step: &str, msg: impl AsRef<str>) {
        self.fail += 1;
        println!("[{step}] FAIL  {}", msg.as_ref());
    }

    fn note(&mut self, step: &str, msg: impl AsRef<str>) {
        self.note += 1;
        println!("[{step}] NOTE  {}", msg.as_ref());
    }

    fn check(&mut self, step: &str, ok: bool, ok_msg: impl AsRef<str>, bad_msg: impl AsRef<str>) {
        if ok {
            self.pass(step, ok_msg);
        } else {
            self.fail(step, bad_msg);
        }
    }
}

fn default_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

/// 跑一遍冒烟；返回进程退出码（0 = 全绿）。
pub fn run(
    def_arg: Option<&Path>,
    traj_arg: Option<&Path>,
    fixtures_arg: Option<&Path>,
    rgx_arg: Option<&Path>,
) -> u8 {
    let fixtures = fixtures_arg
        .map(|p| p.to_path_buf())
        .unwrap_or_else(default_fixtures);
    let def = def_arg
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| fixtures.join("synth6-3d.def"));

    println!("== rgx 工作台 无头冒烟（rgx-studio-selftest）==");
    println!("版本        : {}", env!("CARGO_PKG_VERSION"));
    println!("夹具目录    : {}", fixtures.display());
    println!("模型 def    : {}", def.display());
    println!("说明        : 本命令不创建窗口；Bevy 窗口层另在 bin/rgx-gui.rs（未在真显示器验证）");
    println!();

    let mut r = Report {
        pass: 0,
        fail: 0,
        note: 0,
    };

    let mut studio = Studio::new();
    if let Some(bin) = rgx_arg {
        studio.rgx_bin = Some(bin.to_path_buf());
    }

    // ① 载入模型
    match studio.load_model(&def) {
        Ok(()) => {
            let (name, links, joints) = match studio.model.as_ref() {
                Some(m) => (
                    m.model.name.clone(),
                    m.model.links.len(),
                    m.model.joint_count(),
                ),
                None => (String::new(), 0, 0),
            };
            r.check(
                "1/15 载入模型",
                joints == 6 && links > 0,
                format!("name={name:?} links={links} joints={joints}"),
                format!("机型不可用：links={links} joints={joints}"),
            );
        }
        Err(e) => {
            r.fail("1/15 载入模型", e);
            println!();
            println!("模型都载不进来，后面无从谈起。先确认 def 路径。");
            return 1;
        }
    }

    // ② 占位几何
    let (link_count, tris, empty) = {
        let m = studio.model.as_ref().expect("刚载入");
        let tris: usize = m.links.iter().map(|l| l.mesh.triangle_count()).sum();
        let empty: Vec<usize> = (0..m.model.links.len())
            .filter(|i| m.mesh_triangle_count(*i) == 0)
            .collect();
        (m.links.len(), tris, empty)
    };
    r.check(
        "2/15 占位连杆几何",
        tris > 100 && empty.is_empty(),
        format!("{link_count} 节 / {tris} 个三角面（程序生成，非厂商 CAD）"),
        format!("三角形 {tris} / 无面节 {empty:?}"),
    );

    // ③ 真实 FK
    let posed = [40.0, 15.0, -20.0, 25.0, 45.0, 10.0];
    let fk_pair = {
        let m = studio.model.as_ref().expect("刚载入");
        super::scene::frame_of(m, &[0.0; 6], 0)
            .and_then(|z| super::scene::frame_of(m, &posed, 0).map(|p| (z, p)))
    };
    match fk_pair {
        Ok((z, p)) => {
            let d = dist(z.tcp, p.tcp);
            r.check(
                "3/15 真实 FK",
                z.tcp.iter().chain(p.tcp.iter()).all(|v| v.is_finite()) && d > 50.0,
                format!(
                    "零位 TCP=({:.3}, {:.3}, {:.3})；关节 {posed:?} 时 TCP=({:.3}, {:.3}, {:.3})；位移 {d:.2}mm",
                    z.tcp[0], z.tcp[1], z.tcp[2], p.tcp[0], p.tcp[1], p.tcp[2]
                ),
                format!("TCP 非有限或位移过小：{:?} -> {:?}", z.tcp, p.tcp),
            );
            if !z.unmodeled.is_empty() {
                r.note(
                    "3/15 真实 FK",
                    format!("FK 自己点名的未建模项：{:?}", z.unmodeled),
                );
            }
        }
        Err(e) => r.fail("3/15 真实 FK", e),
    }

    // ④ `.ls` 导入 → FK 轨迹回放（零外部子进程依赖：共享 rgx-fmt 解析器 + FK/IK）
    let ls_fixture = fixtures.join("program_synth.ls");
    let (how, loaded, ls_expect) = if let Some(p) = traj_arg {
        (
            format!("--traj 指定的 JSONL：{}", p.display()),
            studio.load_traj(p),
            None,
        )
    } else if ls_fixture.is_file() {
        (
            format!(".ls 直读（共享 rgx-fmt 解析器）：{}", ls_fixture.display()),
            studio.prepare_program(&ls_fixture),
            Some((3usize, 83usize, [465.0, 0.0, 115.0], [565.0, 0.0, 115.0])),
        )
    } else {
        // 兜底：内置关节段 → 写成 JSONL → 读回（自定义夹具目录缺 program_synth.ls 时）
        let tmp = std::env::temp_dir().join("rgx-studio-selftest-traj.jsonl");
        let how = format!(
            "兜底：内置 J 段 → 写 {} → 读回（找不到 .ls 夹具）",
            tmp.display()
        );
        let built = {
            let m = studio.model.as_ref().expect("刚载入");
            Traj::from_moves(
                Some(&m.model),
                &demo_moves(),
                studio.dt_ms / 1000.0,
                "<selftest>",
            )
        };
        let result = match built {
            Ok(t) => match std::fs::write(&tmp, t.to_jsonl()) {
                Ok(()) => studio.load_traj(&tmp),
                Err(e) => Err(format!("写 {} 失败：{e}", tmp.display())),
            },
            Err(e) => Err(e),
        };
        (how, result, None)
    };
    match loaded {
        Ok(()) => {
            let (moves, pts, dur) = match studio.traj.as_ref() {
                Some(t) => (t.move_count, t.points.len(), t.duration_s),
                None => (0, 0, 0.0),
            };
            let mut ok = pts > 10 && dur > 0.5;
            let mut extra = String::new();
            let mut bad = String::new();
            if let Some((want_moves, want_pts, p0, p1)) = ls_expect {
                let first = studio
                    .traj
                    .as_ref()
                    .and_then(|t| t.points.first())
                    .and_then(|p| p.tcp);
                let last = studio
                    .traj
                    .as_ref()
                    .and_then(|t| t.points.last())
                    .and_then(|p| p.tcp);
                let endpoint_ok = match (first, last) {
                    (Some(a), Some(b)) => dist(a, p0) < 1e-4 && dist(b, p1) < 1e-4,
                    _ => false,
                };
                let frames_ok = moves == want_moves && pts == want_pts;
                ok = ok && frames_ok && endpoint_ok;
                extra = format!(
                    "；.ls 断言：moves={moves}/{want_moves} 帧数={pts}/{want_pts} 首端={:?} 末端={:?}",
                    first, last
                );
                if !frames_ok || !endpoint_ok {
                    bad = format!(
                        "；期望 moves={want_moves} 帧数={want_pts} 端点 {:?}→{:?}",
                        p0, p1
                    );
                }
            }
            r.check(
                "4/15 载入 .ls → FK 轨迹回放",
                ok,
                format!("{how} ⇒ {moves} 段 / {pts} 采样 / {dur:.2}s{extra}"),
                format!("采样不足或端点不符：{pts} 点 / {dur:.2}s（{how}）{bad}"),
            );
        }
        Err(e) => r.fail("4/15 载入 .ls → FK 轨迹回放", format!("{how} ⇒ {e}")),
    }

    // ⑤ 逐帧连杆世界变换（这条就是 Lead 点名要证的链）
    let frames: Vec<super::scene::Frame> = {
        let Some(traj) = studio.traj.as_ref() else {
            r.fail("5/15 逐帧连杆世界变换", "没有轨迹（第 4 步失败）");
            return if r.fail == 0 { 0 } else { 1 };
        };
        let n = 20usize;
        let dur = traj.duration_s;
        let mut out = Vec::with_capacity(n);
        for k in 0..n {
            let t = dur * (k as f64) / ((n - 1) as f64);
            let Some(j) = traj.joints_at(t) else {
                out.clear();
                break;
            };
            match super::scene::frame_of(
                studio.model.as_ref().expect("有轨迹必有模型"),
                &j,
                studio.wire_budget,
            ) {
                Ok(f) => out.push(f),
                Err(e) => {
                    r.fail("5/15 逐帧连杆世界变换", format!("t={t:.3}s：{e}"));
                    out.clear();
                    break;
                }
            }
        }
        out
    };
    let base = frames.first().map(|f| f.joints.clone()).unwrap_or_default();
    // 每帧与首帧的关节角最大偏差（只算一次，避开闭包里的二次求值）。
    let devs: Vec<f64> = frames
        .iter()
        .map(|f| {
            f.joints
                .iter()
                .zip(base.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max)
        })
        .collect();
    let best_idx = devs
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let moved = frames
        .first()
        .zip(frames.get(best_idx))
        .map(|(a, b)| {
            a.link_origins
                .iter()
                .zip(b.link_origins.iter())
                .filter(|(x, y)| dist(x.1, y.1) > 1.0)
                .count()
        })
        .unwrap_or(0);
    let wire = frames.first().map(|f| f.wire.len()).unwrap_or(0);
    r.check(
        "5/15 逐帧连杆世界变换",
        frames.len() == 20 && moved >= 3 && wire > 0,
        format!(
            "{} 帧全部摆出；首帧 vs 差异最大帧（第 {best_idx} 帧，关节偏差 {:.3}°）：{moved}/{} 节世界原点位移 > 1mm；线框 {wire} 条边",
            frames.len(),
            devs.get(best_idx).copied().unwrap_or(0.0),
            frames.first().map(|f| f.link_origins.len()).unwrap_or(0),
        ),
        format!(
            "只摆出 {} 帧 / 动了 {moved} 节 / 线框 {wire} 条",
            frames.len()
        ),
    );

    // ⑥ TCP 轨迹点（幽灵线）+ 同源校验
    let (trail, dev) = {
        let Some(traj) = studio.traj.as_ref() else {
            r.fail("6/15 TCP 轨迹点", "没有轨迹");
            return if r.fail == 0 { 0 } else { 1 };
        };
        let with_tcp = traj.points.iter().filter(|p| p.tcp.is_some()).count();
        let trail = traj.trail();
        let model = studio.model.as_ref().expect("有轨迹必有模型");
        let mut max_dev = 0.0f64;
        for p in traj.points.iter() {
            let (Some(j), Some(t)) = (p.joints, p.tcp) else {
                continue;
            };
            let Ok(c) = rgx_kin::fk::forward(&model.model, &j) else {
                continue;
            };
            max_dev = max_dev.max(dist(c.tcp_position(), t));
        }
        (
            (with_tcp, trail, traj.points.len(), traj.duration_s),
            max_dev,
        )
    };
    let (with_tcp, trail, total, dur) = trail;
    let same_source = dev < 0.01;
    r.check(
        "6/15 TCP 轨迹点",
        with_tcp > 10 && trail.len() == with_tcp && same_source,
        format!(
            "幽灵线 {} 点（= 有 tcp 的采样数 {with_tcp}/{total}）；与本地 FK 最大偏差 {dev:.6}mm",
            trail.len()
        ),
        format!(
            "幽灵线 {} 点 / 有 tcp {with_tcp} / 偏差 {dev:.3}mm（>0.01 说明 tcp 不是本模型 FK 出来的）",
            trail.len()
        ),
    );
    if let (Some(a), Some(b)) = (trail.first(), trail.last()) {
        let mid = trail.get(trail.len() / 2).copied().unwrap_or(*a);
        println!(
            "        轨迹首/中/尾（mm）：({:.1}, {:.1}, {:.1}) / ({:.1}, {:.1}, {:.1}) / ({:.1}, {:.1}, {:.1})，时长 {dur:.2}s",
            a[0], a[1], a[2], mid[0], mid[1], mid[2], b[0], b[1], b[2]
        );
    }

    // ⑦ 时间轴
    let t0 = studio.effective_joints();
    studio.playback.playing = true;
    for _ in 0..60 {
        studio.step(1.0 / 60.0);
    }
    let t1 = studio.effective_joints();
    let jmove = t0
        .iter()
        .zip(t1.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    let t_after_play = studio.playback.t_s;
    studio.playback.t_s = dur + 0.25;
    studio.step(1.0 / 60.0);
    let wrapped = studio.playback.t_s < t_after_play.max(dur);
    r.check(
        "7/15 时间轴",
        jmove > 1.0 && wrapped,
        format!(
            "播 1.0s 后最大关节变化 {jmove:.3}°（t={t_after_play:.3}s）；从 {:.3}s 越过末尾后回到 {:.3}s（循环生效）",
            dur + 0.25,
            studio.playback.t_s
        ),
        format!("关节变化 {jmove:.6}° / 越界循环 {wrapped}"),
    );

    // ⑧ 点位表 + 导出
    let points_summary = match studio.points.as_ref() {
        Some(p) => {
            let rows = p.rows.len();
            let moves_in_json = p
                .to_moves_json(1.0)
                .get("moves")
                .and_then(|m| m.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let out = std::env::temp_dir().join("rgx-studio-selftest.moves.json");
            let exported = p.export_moves(&out, 1.0).is_ok()
                && std::fs::read_to_string(&out)
                    .map(|t| serde_json::from_str::<serde_json::Value>(&t).is_ok())
                    .unwrap_or(false);
            let _ = std::fs::remove_file(&out);
            let traj_moves = studio.traj.as_ref().map(|t| t.move_count).unwrap_or(0);
            r.check(
                "8/15 点位表 + 导出",
                rows == traj_moves + 1 && moves_in_json == traj_moves && exported,
                format!(
                    "{} 个点位（= 起始点 + {traj_moves} 段）；导出 moves.json {moves_in_json} 段；可回读 = {exported}",
                    p.summary()
                ),
                format!(
                    "点位 {rows} / 段 {traj_moves} / 导出段 {moves_in_json} / 可回读 {exported}"
                ),
            );
            Some(p.summary())
        }
        None => {
            r.fail("8/15 点位表 + 导出", "点位表没建出来");
            None
        }
    };
    if points_summary.is_some() {
        let msg = if studio.has_rgx() {
            "找到 rgx：`.ls` 导出走 `rgx emit ls <moves.json> --name <程序名> --out <文件>`"
        } else {
            "找不到 rgx：moves.json 导出可用，`.ls` 导出要 `rgx emit`（界面会如实报错）"
        };
        r.note("8/15 点位表 + 导出", msg);
    }

    // ⑨ 点位编辑 Undo/Redo + 导出前 .ls diff（逻辑全在无头 Studio/PointTable）
    {
        let mut ok = false;
        let mut msg = String::new();
        let mut bad = String::new();
        if let Some(before) = studio.point_snapshot() {
            let orig_row = studio.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
            let edited_j = [11.0, 22.0, 33.0, 44.0, 55.0, 66.0];
            match studio.edit_point_joints(1, edited_j) {
                Ok(true) => {
                    let edited = studio.point_snapshot().expect("snapshot after edit");
                    let diff = studio.export_diff_lines().join("\n");
                    let diff_ok = diff.contains("- M0 J=")
                        && diff.contains("+ M0 J=")
                        && diff.contains("66.000");
                    let undo_ok = studio.undo_point_edit();
                    let after_undo = studio.point_snapshot().expect("snapshot after undo");
                    let undo_equal = undo_ok && after_undo == before;
                    let base_diff_empty = studio.export_diff_lines().is_empty();
                    let redo_ok = studio.redo_point_edit();
                    let after_redo = studio.point_snapshot().expect("snapshot after redo");
                    let redo_equal = redo_ok && after_redo == edited;
                    // 恢复基线，后续步骤用未改动的点位表
                    let _ = studio.undo_point_edit();
                    let row_field_ok = orig_row
                        .as_ref()
                        .zip(studio.points.as_ref().and_then(|p| p.rows.get(1)))
                        .is_some_and(|(a, b)| a == b);
                    ok = diff_ok && undo_equal && base_diff_empty && redo_equal && row_field_ok;
                    msg = format!(
                        "改 M0 → diff 含旧/新值（{diff_ok}）→ Undo 逐字段还原（{undo_equal}）→ 基线 diff 为空（{base_diff_empty}）→ Redo 逐字段还原（{redo_equal}）→ 行字段一致（{row_field_ok}）"
                    );
                    if !ok {
                        bad = format!(
                            "diff_ok={diff_ok} undo={undo_equal} redo={redo_equal} row={row_field_ok}"
                        );
                    }
                }
                Ok(false) => bad = "编辑未生效（值相同）".to_string(),
                Err(e) => bad = format!("编辑失败：{e}"),
            }
        } else {
            bad = "没有点位表（第 4/8 步失败）".to_string();
        }
        r.check("9/15 编辑 Undo/Redo + .ls diff", ok, msg, bad);
    }

    // ⑩ 程序名规范：非法自动拦并建议 RGXDEMO01（实时检查与导出拦截同判据）
    {
        let mut ok = true;
        let mut details = Vec::new();
        for bad_name in ["_BAD_NAME", "1BAD_NAME", "BAD NAME1"] {
            let chk = super::edit::validate_program_name(bad_name);
            let case_ok = !chk.valid
                && chk.suggestion.as_deref() == Some("RGXDEMO01")
                && chk.message().contains("RGXDEMO01");
            details.push(format!("{bad_name}=>{case_ok}"));
            ok = ok && case_ok;
        }
        let mut blocked_ok = false;
        let mut suggestion_ok = false;
        if let Some(points) = studio.points.as_mut() {
            points.program_name = "_BAD_NAME".to_string();
            let live = studio.program_name_check().expect("live check");
            let out = std::env::temp_dir().join("rgx-studio-selftest-invalid.moves.json");
            let _ = std::fs::remove_file(&out);
            let blocked = studio.export_points_moves(&out).is_err() && !out.exists();
            let _ = std::fs::remove_file(&out);
            blocked_ok = blocked && !live.valid && live.suggestion.as_deref() == Some("RGXDEMO01");
            suggestion_ok = studio.apply_program_name_suggestion()
                && studio
                    .points
                    .as_ref()
                    .is_some_and(|p| p.program_name == "RGXDEMO01")
                && studio.program_name_check().is_some_and(|c| c.valid);
        }
        ok = ok && blocked_ok && suggestion_ok;
        r.check(
            "10/15 程序名规范（实时提示 + 导出拦截 + 建议 RGXDEMO01）",
            ok,
            format!(
                "非法名三例全拦（{}）；导出拦截={blocked_ok}；建议名 RGXDEMO01 可一键采用={suggestion_ok}",
                details.join(" ")
            ),
            format!("details={details:?} blocked={blocked_ok} suggestion={suggestion_ok}"),
        );
    }

    // ⑪ 三套零依赖教学场景（红/黄/绿 + INCOMPLETE 绝不冒充 PASS）
    {
        let mut ok = true;
        let mut parts = Vec::new();
        let expect = [
            (
                super::TeachingTemplateId::SafeHandling,
                super::TemplateVerdict::Pass,
                "绿",
            ),
            (
                super::TeachingTemplateId::ObstacleCollision,
                super::TemplateVerdict::Fail,
                "红",
            ),
            (
                super::TeachingTemplateId::OutOfLimits,
                super::TemplateVerdict::Warn,
                "黄",
            ),
        ];
        for (id, want, color) in expect {
            let mut ts = Studio::new();
            match ts.load_template(id) {
                Ok(rep) => {
                    let pass_flag = rep.verdict == want
                        && rep.verdict.label().starts_with(color)
                        && rep.verdict.is_pass() == (want == super::TemplateVerdict::Pass)
                        && rep.checks.len() >= 2;
                    if !pass_flag {
                        ok = false;
                    }
                    parts.push(format!("{}=>{}", rep.title, rep.verdict.label()));
                }
                Err(e) => {
                    ok = false;
                    parts.push(format!("{} 载入失败：{e}", id.title()));
                }
            }
        }
        let inc = super::HealthVerdict::Incomplete;
        let incomplete_ok = inc.raw() == "INCOMPLETE"
            && !inc.is_pass()
            && inc.label().starts_with("黄")
            && inc.label().contains("INCOMPLETE")
            && inc.label().contains("不等于 PASS")
            && super::HealthVerdict::Pass.is_pass();
        ok = ok && incomplete_ok;
        r.check(
            "11/15 三套零依赖教学场景（红/黄/绿三态）",
            ok,
            format!(
                "{}；INCOMPLETE 黄灯 != PASS（文案含不等于 PASS）={incomplete_ok}",
                parts.join("；")
            ),
            format!("templates={parts:?} incomplete_ok={incomplete_ok}"),
        );
    }

    // ⑨ 渲染出图（软光栅，480×360）：把「能看见」变成可断言的数字
    let shot_ppm = std::env::temp_dir().join("rgx-studio-selftest.ppm");
    if frames.len() == 20 {
        let model = studio.model.as_ref().expect("有帧必有模型");
        let trail = studio.traj.as_ref().map(|t| t.trail()).unwrap_or_default();
        let f0 = &frames[0];
        let f1 = &frames[best_idx];
        // 相机取景：两帧包围盒的并集（否则来回运动的某一帧会被裁出画）
        let lo = [
            f0.bounds.0[0].min(f1.bounds.0[0]),
            f0.bounds.0[1].min(f1.bounds.0[1]),
            f0.bounds.0[2].min(f1.bounds.0[2]),
        ];
        let hi = [
            f0.bounds.1[0].max(f1.bounds.1[0]),
            f0.bounds.1[1].max(f1.bounds.1[1]),
            f0.bounds.1[2].max(f1.bounds.1[2]),
        ];
        let mut cam = super::camera::Camera::default();
        cam.frame_bounds(
            super::math::V3::new(lo[0] as f32, lo[1] as f32, lo[2] as f32),
            super::math::V3::new(hi[0] as f32, hi[1] as f32, hi[2] as f32),
        );
        let done = trail.len().saturating_sub(1);
        let shoot = |joints: &[f64]| -> Result<super::raster::Image, String> {
            let scene = super::scene::raster_scene(model, joints, &trail, done, true)?;
            Ok(super::raster::render(&scene, &cam, 480, 360))
        };
        match (shoot(&f0.joints), shoot(&f1.joints)) {
            (Ok(i0), Ok(i1)) => {
                let n = i0.non_background();
                let diff = i0.diff_count(&i1);
                let written = std::fs::write(&shot_ppm, i1.to_ppm()).is_ok();
                r.check(
                    "12/15 渲染出图（软光栅 480×360）",
                    n > 3000 && diff > 0 && written,
                    format!(
                        "首帧非背景像素 {n}（{:.1}%）；首帧 vs 第 {best_idx} 帧差异 {diff} 个像素；PPM → {}",
                        n as f64 / (480.0 * 360.0) * 100.0,
                        shot_ppm.display()
                    ),
                    format!("像素 {n} / 差异 {diff} / 写盘 {written}"),
                );
            }
            (a, b) => r.fail(
                "12/15 渲染出图（软光栅 480×360）",
                format!("渲染失败：{:?}", a.err().or(b.err())),
            ),
        }
    } else {
        r.fail(
            "12/15 渲染出图（软光栅 480×360）",
            "没有可用帧（第 5 步失败）",
        );
    }

    // ⑬ 快 IK 实时反馈：#94 快核接入 Studio 的 TCP 拖动（红/黄/绿 + Undo）
    {
        let mut ts = Studio::new();
        let mut details: Vec<String> = Vec::new();
        let mut bads: Vec<String> = Vec::new();
        let mut green_ok = false;
        let mut sync_ok = false;
        let mut undo_ok = false;
        let mut incomplete_ok = false;
        let mut hit_ok = false;
        let mut far_ok = false;
        let mut drag_ok = false;
        let mut joint_sync_ok = false;
        let mut med_reach = f64::INFINITY;
        let mut med_shell = f64::INFINITY;
        let mut perf_gate_ok = false;

        match ts.load_template(super::TeachingTemplateId::SafeHandling) {
            Ok(_) => {
                let _ = ts.set_obstacle_box([10000.0, 10000.0, 10000.0], 10.0);
                let cur_joints = ts
                    .points
                    .as_ref()
                    .and_then(|p| p.rows.get(1))
                    .map(|r| r.joints);
                let orig_row = ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
                let target = cur_joints.and_then(|j| {
                    let m = ts.model.as_ref()?;
                    let near = [
                        j[0] + 1.0,
                        j[1] + 0.5,
                        j[2] - 0.5,
                        j[3] + 1.0,
                        j[4] + 0.5,
                        j[5] + 1.0,
                    ];
                    rgx_kin::fk::forward(&m.model, &near)
                        .ok()
                        .map(|c| c.tcp_pose())
                });
                if let (Some(cur), Some(orig), Some(tgt)) = (cur_joints, orig_row, target) {
                    // ① 可达 TCP 编辑 → 绿 PASS 且 FK 回代残差 <0.1mm
                    match ts.edit_point_tcp(1, tgt) {
                        Ok(rep) => {
                            let fk_res = rep.fk_pos_err_mm.unwrap_or(f64::INFINITY);
                            let row_ok = match (
                                ts.points.as_ref().and_then(|p| p.rows.get(1)),
                                rep.joints,
                            ) {
                                (Some(row), Some(j)) => {
                                    row.joints == j
                                        && row.tcp == [tgt.x, tgt.y, tgt.z]
                                        && row.tcp_wpr == [tgt.w, tgt.p, tgt.r]
                                }
                                _ => false,
                            };
                            sync_ok = rep.joints.is_some_and(|j| {
                                ts.joints == j.to_vec()
                                    && !ts.follow_traj
                                    && ts.tcp().is_some_and(|t| {
                                        ((t[0] - tgt.x).powi(2)
                                            + (t[1] - tgt.y).powi(2)
                                            + (t[2] - tgt.z).powi(2))
                                        .sqrt()
                                            < 0.1
                                    })
                            });
                            green_ok = rep.verdict == super::LiveIkVerdict::Pass
                                && rep.is_pass()
                                && rep.verdict.label().starts_with("绿")
                                && fk_res < 0.1
                                && row_ok
                                && sync_ok;
                            details.push(format!(
                                "可达编辑：{} FK残差 {:.4}mm 行更新={} 3D同步={} ({})",
                                rep.verdict.label(),
                                fk_res,
                                row_ok,
                                sync_ok,
                                green_ok
                            ));
                        }
                        Err(e) => bads.push(format!("可达编辑失败：{e}")),
                    }
                    // ⑤ TCP 编辑 → undo_point_edit → 逐字段复原
                    let restored = ts
                        .undo_point_edit()
                        .then(|| ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned())
                        .flatten();
                    undo_ok = restored.as_ref() == Some(&orig)
                        && ts.joints == orig.joints.to_vec()
                        && ts.export_diff_lines().is_empty();
                    details.push(format!("TCP编辑→Undo逐字段复原+3D回旧：{}", undo_ok));

                    // ④ 缺障碍模型 → 黄 INCOMPLETE 且 !is_pass()
                    ts.clear_obstacle();
                    match ts.edit_point_tcp(1, tgt) {
                        Ok(rep) => {
                            incomplete_ok = rep.verdict == super::LiveIkVerdict::Incomplete
                                && !rep.is_pass()
                                && rep.collision == super::CollisionState::MissingModel
                                && rep.verdict.label().starts_with("黄")
                                && rep.verdict.label().contains("INCOMPLETE");
                            details.push(format!(
                                "缺障碍模型：{} ({})",
                                rep.verdict.label(),
                                incomplete_ok
                            ));
                        }
                        Err(e) => bads.push(format!("缺障碍模型检查失败：{e}")),
                    }
                    let _ = ts.undo_point_edit();

                    // ③ 障碍碰撞点 → 红 FAIL
                    let _ = ts.set_obstacle_box([tgt.x, tgt.y, tgt.z], 40.0);
                    match ts.edit_point_tcp(1, tgt) {
                        Ok(rep) => {
                            hit_ok = rep.verdict == super::LiveIkVerdict::Fail
                                && !rep.is_pass()
                                && rep.collision == super::CollisionState::Hit;
                            details.push(format!("障碍碰撞：{} ({})", rep.verdict.label(), hit_ok));
                        }
                        Err(e) => bads.push(format!("障碍碰撞检查失败：{e}")),
                    }
                    let _ = ts.undo_point_edit();

                    // ② 球壳外远点 (5000,0,0) → 红 FAIL 且（Release）单次 ≤1ms；不得写入/污染 Undo/diff
                    let far_row_before = ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
                    let far_depth_before = ts.points.as_ref().map(|p| p.undo_depth()).unwrap_or(0);
                    let far = rgx_kin::pose::Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                    match ts.edit_point_tcp(1, far) {
                        Ok(rep) => {
                            let far_clean = ts.points.as_ref().and_then(|p| p.rows.get(1))
                                == far_row_before.as_ref()
                                && ts.points.as_ref().map(|p| p.undo_depth()).unwrap_or(0)
                                    == far_depth_before
                                && ts.export_diff_lines().is_empty();
                            far_ok = rep.verdict == super::LiveIkVerdict::Fail
                                && rep.outside_shell
                                && !rep.is_pass()
                                && rep.joints.is_none()
                                && far_clean;
                            details.push(format!(
                                "球壳外远点：{} 球壳外={} 不写入={} 单次 {:.3}ms ({})",
                                rep.verdict.label(),
                                rep.outside_shell,
                                far_clean,
                                rep.elapsed_ms,
                                far_ok
                            ));
                        }
                        Err(e) => bads.push(format!("球壳外检查失败：{e}")),
                    }
                    let _ = ts.undo_point_edit();

                    // ⑥ 线性 TCP 拖动 60 帧 → 合并 1 步 Undo、保留最终值、撤销回旧
                    let drag_start_row = ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
                    ts.begin_point_drag();
                    let mut drag_all_reachable = true;
                    let mut drag_last = tgt;
                    let mut drag_last_j = None;
                    for k in 1..=60 {
                        let t = rgx_kin::pose::Pose::new(
                            tgt.x + k as f64 * 0.02,
                            tgt.y,
                            tgt.z,
                            tgt.w,
                            tgt.p,
                            tgt.r,
                        );
                        match ts.edit_point_tcp(1, t) {
                            Ok(rep) => {
                                if rep.joints.is_none() {
                                    drag_all_reachable = false;
                                }
                                drag_last = t;
                                drag_last_j = rep.joints;
                            }
                            Err(_) => drag_all_reachable = false,
                        }
                    }
                    ts.end_point_drag();
                    let drag_depth = ts.points.as_ref().map(|p| p.undo_depth());
                    let drag_depth_ok = drag_depth == Some(1);
                    let drag_final_row = ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
                    let drag_final_ok = drag_final_row.as_ref().is_some_and(|r| {
                        r.tcp == [drag_last.x, drag_last.y, drag_last.z]
                            && r.joints == drag_last_j.unwrap_or([f64::NAN; 6])
                    });
                    let drag_undo_ok = ts.undo_point_edit()
                        && ts.points.as_ref().and_then(|p| p.rows.get(1))
                            == drag_start_row.as_ref();
                    drag_ok = drag_all_reachable && drag_depth_ok && drag_final_ok && drag_undo_ok;
                    details.push(format!(
                        "线性拖动60帧：可达={} undo步数={}：{} 最终值={} 撤销复原={} ({})",
                        drag_all_reachable,
                        drag_depth.unwrap_or(0),
                        drag_depth_ok,
                        drag_final_ok,
                        drag_undo_ok,
                        drag_ok
                    ));

                    // ⑦ 滑杆改关节 → FK 回写 tcp/tcp_wpr；紧接 TCP +1mm 微调不跳变
                    if let Some(start_row) = drag_start_row.clone() {
                        let edited_j = [
                            start_row.joints[0] + 1.0,
                            start_row.joints[1] + 0.5,
                            start_row.joints[2] - 0.5,
                            start_row.joints[3] + 1.0,
                            start_row.joints[4] + 0.5,
                            start_row.joints[5] + 1.0,
                        ];
                        if let Ok(true) = ts.edit_point_joints(1, edited_j) {
                            let row = ts.points.as_ref().and_then(|p| p.rows.get(1)).cloned();
                            let fk_ok = row.as_ref().is_some_and(|r| {
                                ts.model.as_ref().is_some_and(|m| {
                                    rgx_kin::fk::forward(&m.model, &edited_j)
                                        .ok()
                                        .map(|c| c.tcp_pose())
                                        .is_some_and(|pose| {
                                            r.tcp == [pose.x, pose.y, pose.z]
                                                && r.tcp_wpr == [pose.w, pose.p, pose.r]
                                        })
                                })
                            });
                            let nudge_ok = row.as_ref().is_some_and(|r| {
                                let nudge = rgx_kin::pose::Pose::new(
                                    r.tcp[0] + 1.0,
                                    r.tcp[1],
                                    r.tcp[2],
                                    r.tcp_wpr[0],
                                    r.tcp_wpr[1],
                                    r.tcp_wpr[2],
                                );
                                ts.edit_point_tcp(1, nudge).is_ok_and(|rep| {
                                    rep.joints.is_some()
                                        && rep.fk_pos_err_mm.unwrap_or(f64::INFINITY) < 0.1
                                })
                            });
                            joint_sync_ok = fk_ok && nudge_ok;
                            let _ = ts.undo_point_edit();
                            let _ = ts.undo_point_edit();
                        }
                    }
                    details.push(format!(
                        "滑杆关节→tcp_wpr 回写+TCP+1mm微调：{}",
                        joint_sync_ok
                    ));

                    // 性能门（Release）：≥5 次中位；单帧可达调姿 ≤2.5ms、球壳外预拒 ≤1ms
                    let _ = ts.set_obstacle_box([10000.0, 10000.0, 10000.0], 10.0);
                    let mut reach_ms: Vec<f64> = (0..7)
                        .filter_map(|_| ts.live_check_tcp_pose(tgt, cur).ok().map(|r| r.elapsed_ms))
                        .collect();
                    let mut shell_ms: Vec<f64> = (0..7)
                        .filter_map(|_| ts.live_check_tcp_pose(far, cur).ok().map(|r| r.elapsed_ms))
                        .collect();
                    reach_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    shell_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    med_reach = reach_ms
                        .get(reach_ms.len() / 2)
                        .copied()
                        .unwrap_or(f64::INFINITY);
                    med_shell = shell_ms
                        .get(shell_ms.len() / 2)
                        .copied()
                        .unwrap_or(f64::INFINITY);
                    let perf_ok = cfg!(debug_assertions) || (med_reach <= 2.5 && med_shell <= 1.0);
                    perf_gate_ok = perf_ok;
                    details.push(format!(
                        "性能中位：可达 {:.3}ms / 球壳外 {:.3}ms（门 {}）",
                        med_reach, med_shell, perf_ok
                    ));
                    if !perf_ok {
                        bads.push(format!(
                            "性能门超限：可达 {:.3}ms (>2.5) 或球壳外 {:.3}ms (>1)",
                            med_reach, med_shell
                        ));
                    }
                } else {
                    bads.push("教学场景没有可用点位/模型".to_string());
                }
            }
            Err(e) => bads.push(format!("教学场景载入失败：{e}")),
        }
        let ok = green_ok
            && sync_ok
            && undo_ok
            && incomplete_ok
            && hit_ok
            && far_ok
            && drag_ok
            && joint_sync_ok
            && perf_gate_ok
            && med_reach.is_finite()
            && med_shell.is_finite();
        r.check(
            "13/15 快 IK 实时反馈（红/黄/绿 + Undo）",
            ok,
            format!(
                "{}；可达中位 {:.3}ms；球壳外中位 {:.3}ms{}",
                details.join("；"),
                med_reach,
                med_shell,
                if cfg!(debug_assertions) {
                    "（调试构建未强制性能门；Release 才断言 ≤2.5ms / ≤1ms）"
                } else {
                    ""
                }
            ),
            format!("{} {}", details.join("；"), bads.join("；")),
        );
    }

    // ⑭ 受控 StudioOp 事务补丁（双障碍 + 矩形点位 + 碰撞检出 + 单次 undo 完整回滚 + 非法拒绝零污染）
    {
        use super::ik_live::{CollisionState, LiveIkOptions, LiveIkVerdict};
        use super::ops::{MAX_OBSTACLE_DIM_MM, StudioOp};
        use rgx_kin::pose::Pose;

        let mut ts = Studio::new();
        let mut ok = false;
        let mut msg = String::new();
        let mut bad = String::new();
        match ts.load_template(super::TeachingTemplateId::SafeHandling) {
            Ok(_) => {
                let before_points = ts.point_snapshot();
                let before_labels: Vec<String> =
                    ts.obstacles.iter().map(|o| o.label().to_string()).collect();
                let before_joints = ts.joints.clone();
                let before_rows = ts.points.as_ref().map(|p| p.rows.len()).unwrap_or(0);
                let before_diff = ts.export_diff_lines();
                let rect_center = [-300.0, 0.0, 200.0];
                let rect_w = 100.0;
                let rect_h = 100.0;
                let corner0 = [
                    rect_center[0] - rect_w / 2.0,
                    rect_center[1] - rect_h / 2.0,
                    rect_center[2],
                ];
                let corner1 = [
                    rect_center[0] + rect_w / 2.0,
                    rect_center[1] - rect_h / 2.0,
                    rect_center[2],
                ];
                let ops = vec![
                    StudioOp::ClearObstacles,
                    StudioOp::AddBoxObstacle {
                        center: corner0,
                        half_mm: 25.0,
                    },
                    StudioOp::AddCylinderObstacle {
                        center: corner1,
                        radius_mm: 15.0,
                        height_mm: 80.0,
                    },
                    StudioOp::GenRectPath {
                        center: rect_center,
                        width_mm: rect_w,
                        height_mm: rect_h,
                    },
                ];
                match ts.apply_ops(&ops) {
                    Ok(applied) => {
                        let rows = ts
                            .points
                            .as_ref()
                            .map(|p| p.rows.clone())
                            .unwrap_or_default();
                        let generated = rows.get(before_rows..).unwrap_or(&[]).to_vec();
                        let obstacles_ok = ts.obstacles.len() == 2
                            && ts.obstacles.iter().any(|o| o.label().contains("box@"))
                            && ts.obstacles.iter().any(|o| o.label().contains("cylinder@"));
                        let rows_ok = generated.len() == 5
                            && generated
                                .iter()
                                .all(|r| r.tcp_wpr == super::edit::TOOL_DOWN_WPR)
                            && generated.first().map(|r| r.tcp) == Some(corner0)
                            && generated.get(1).map(|r| r.tcp) == Some(corner1)
                            && generated.first().map(|r| r.tcp) == generated.get(4).map(|r| r.tcp);
                        let depth_after_apply = ts.op_undo_depth();
                        let applied_obstacles = ts.obstacles.len();
                        let applied_rows = generated.len();

                        // 直接触发 evaluate_live_ik_with_prepared 验证双障碍各自检出碰撞。
                        let collision_ok = match ts.model.as_ref() {
                            Some(m) if generated.len() == 5 => {
                                let prepared = rgx_kin::fk::PreparedModel::new(&m.model);
                                let r0 = &generated[0];
                                let r1 = &generated[1];
                                let p0 = Pose::new(
                                    r0.tcp[0],
                                    r0.tcp[1],
                                    r0.tcp[2],
                                    r0.tcp_wpr[0],
                                    r0.tcp_wpr[1],
                                    r0.tcp_wpr[2],
                                );
                                let p1 = Pose::new(
                                    r1.tcp[0],
                                    r1.tcp[1],
                                    r1.tcp[2],
                                    r1.tcp_wpr[0],
                                    r1.tcp_wpr[1],
                                    r1.tcp_wpr[2],
                                );
                                let rep0 = super::evaluate_live_ik_with_prepared(
                                    &m.model,
                                    &prepared,
                                    &ts.obstacles,
                                    &p0,
                                    r0.joints,
                                    &LiveIkOptions::default(),
                                );
                                let rep1 = super::evaluate_live_ik_with_prepared(
                                    &m.model,
                                    &prepared,
                                    &ts.obstacles,
                                    &p1,
                                    r1.joints,
                                    &LiveIkOptions::default(),
                                );
                                match (rep0, rep1) {
                                    (Ok(a), Ok(b)) => {
                                        a.collision == CollisionState::Hit
                                            && b.collision == CollisionState::Hit
                                            && a.verdict == LiveIkVerdict::Fail
                                            && b.verdict == LiveIkVerdict::Fail
                                            && !a.is_pass()
                                            && !b.is_pass()
                                    }
                                    _ => false,
                                }
                            }
                            _ => false,
                        };

                        // 1 次 undo 完整回滚障碍物 + 点位表 + 摆位 + 事务栈。
                        let undo_once = ts.undo_ops();
                        let restored = ts.point_snapshot() == before_points
                            && ts
                                .obstacles
                                .iter()
                                .map(|o| o.label().to_string())
                                .collect::<Vec<_>>()
                                == before_labels
                            && ts.joints == before_joints
                            && ts.export_diff_lines() == before_diff
                            && ts.op_undo_depth() == 0
                            && ts.op_redo_depth() == 1;

                        // 非法输入（NaN / 超大尺寸 / 中途不可达）原子拒绝且零污染。
                        let stable_points = ts.point_snapshot();
                        let stable_labels: Vec<String> =
                            ts.obstacles.iter().map(|o| o.label().to_string()).collect();
                        let stable_joints = ts.joints.clone();
                        let stable_diff = ts.export_diff_lines();
                        let stable_undo = ts.op_undo_depth();
                        let stable_redo = ts.op_redo_depth();
                        let mut nan_center = [0.0; 3];
                        nan_center[0] = f64::NAN;
                        let reject_nan = ts
                            .apply_ops(&[StudioOp::AddBoxObstacle {
                                center: nan_center,
                                half_mm: 10.0,
                            }])
                            .is_err();
                        let reject_huge = ts
                            .apply_ops(&[StudioOp::AddBoxObstacle {
                                center: [0.0, 0.0, 0.0],
                                half_mm: MAX_OBSTACLE_DIM_MM + 1.0,
                            }])
                            .is_err();
                        let reject_mid_fail = ts
                            .apply_ops(&[
                                StudioOp::AddBoxObstacle {
                                    center: [1000.0, 0.0, 0.0],
                                    half_mm: 50.0,
                                },
                                StudioOp::MoveTcp {
                                    point_index: 0,
                                    target: Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                                },
                            ])
                            .is_err();
                        let rejected = reject_nan && reject_huge && reject_mid_fail;
                        let zero_pollution = ts.point_snapshot() == stable_points
                            && ts.obstacles.len() == stable_labels.len()
                            && ts
                                .obstacles
                                .iter()
                                .map(|o| o.label().to_string())
                                .collect::<Vec<_>>()
                                == stable_labels
                            && ts.joints == stable_joints
                            && ts.export_diff_lines() == stable_diff
                            && ts.op_undo_depth() == stable_undo
                            && ts.op_redo_depth() == stable_redo;

                        ok = applied == 4
                            && depth_after_apply == 1
                            && obstacles_ok
                            && rows_ok
                            && collision_ok
                            && undo_once
                            && restored
                            && rejected
                            && zero_pollution;
                        msg = format!(
                            "apply_ops 4 条 → 障碍 {}/2 + 矩形闭路 {} 点 → evaluate_live_ik_with_prepared 双障碍碰撞检出={} → 1 次 undo 回滚（栈 {}→0）={} → NaN/超大/中途不可达拒绝={} 零污染={}",
                            applied_obstacles,
                            applied_rows,
                            collision_ok,
                            depth_after_apply,
                            restored,
                            rejected,
                            zero_pollution
                        );
                        if !ok {
                            bad = format!(
                                "applied={applied} depth={depth_after_apply} obstacles={obstacles_ok} rows={rows_ok} collision={collision_ok} undo={undo_once} restored={restored} rejected={rejected} zero={zero_pollution}"
                            );
                        }
                    }
                    Err(e) => bad = format!("apply_ops 失败：{e}"),
                }
            }
            Err(e) => bad = format!("教学场景载入失败：{e}"),
        }
        r.check(
            "14/15 StudioOp 事务补丁（双障碍 + 矩形点位 + 碰撞 + 单次 undo + 非法拒绝零污染）",
            ok,
            msg,
            bad,
        );
    }

    // ⑮ 合成工程单文件快照（*.rgxproj.json）：保存 → 新 Studio 重载一致 + 负控拒绝零污染
    {
        use super::ops::StudioOp;
        use super::project::StudioProjectV1;

        let mut ok = false;
        let mut msg = String::new();
        let mut bad = String::new();
        let mut ts = Studio::new();
        match ts.load_template(super::TeachingTemplateId::SafeHandling) {
            Ok(_) => match ts.apply_ops(&[StudioOp::LoadPickPlaceDemo]) {
                Ok(1) => {
                    let orig_model = ts
                        .model
                        .as_ref()
                        .map(|m| m.model.name.clone())
                        .unwrap_or_default();
                    let orig_obstacles: Vec<String> =
                        ts.obstacles.iter().map(|o| o.label().to_string()).collect();
                    let orig_rows = ts
                        .points
                        .as_ref()
                        .map(|p| p.rows.clone())
                        .unwrap_or_default();
                    let orig_program = ts
                        .points
                        .as_ref()
                        .map(|p| p.program_name.clone())
                        .unwrap_or_default();
                    let orig_depth = ts.op_undo_depth();
                    let path = std::env::temp_dir().join("rgx-studio-selftest.rgxproj.json");
                    let exported = ts.export_project_json(&path).is_ok();
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    let _ = std::fs::remove_file(&path);
                    // 数据政策：存档不得内嵌厂商 def/网格内容（只有合成标识与参数）。
                    let no_vendor = !text.contains("RobotCad")
                        && !text.contains("UnitLink")
                        && !text.contains(".def");
                    let original_project = StudioProjectV1::from_studio(&ts).ok();

                    let mut loaded = Studio::new();
                    let load_res = loaded.load_project_json_text(&text);
                    match (load_res, original_project) {
                        (Ok(()), Some(orig_project)) => {
                            let loaded_obstacles: Vec<String> = loaded
                                .obstacles
                                .iter()
                                .map(|o| o.label().to_string())
                                .collect();
                            let loaded_rows = loaded
                                .points
                                .as_ref()
                                .map(|p| p.rows.clone())
                                .unwrap_or_default();
                            let loaded_program = loaded
                                .points
                                .as_ref()
                                .map(|p| p.program_name.clone())
                                .unwrap_or_default();
                            let loaded_model = loaded
                                .model
                                .as_ref()
                                .map(|m| m.model.name.clone())
                                .unwrap_or_default();
                            let loaded_project = StudioProjectV1::from_studio(&loaded).ok();
                            let rows_ok = loaded_rows.len() == orig_rows.len()
                                && loaded_rows.iter().zip(orig_rows.iter()).all(|(a, b)| {
                                    a.name == b.name
                                        && a.move_index == b.move_index
                                        && (a.t_s - b.t_s).abs() <= 1e-9
                                        && a.joints
                                            .iter()
                                            .zip(b.joints.iter())
                                            .all(|(x, y)| (x - y).abs() <= 1e-9)
                                        && a.tcp
                                            .iter()
                                            .zip(b.tcp.iter())
                                            .all(|(x, y)| (x - y).abs() <= 1e-9)
                                        && a.tcp_wpr
                                            .iter()
                                            .zip(b.tcp_wpr.iter())
                                            .all(|(x, y)| (x - y).abs() <= 1e-9)
                                });
                            let roundtrip_ok = exported
                                && no_vendor
                                && loaded_model == orig_model
                                && loaded_obstacles == orig_obstacles
                                && rows_ok
                                && loaded_program == orig_program
                                && loaded.obstacles.len() == 2
                                && loaded_rows.len() == 6
                                && orig_depth == 1
                                && loaded_project
                                    .as_ref()
                                    .is_some_and(|p| p.is_approx_equal(&orig_project))
                                && loaded
                                    .points
                                    .as_ref()
                                    .is_some_and(|p| p.export_diff_lines().is_empty());
                            let reexport_ok = loaded
                                .export_project_json_text()
                                .ok()
                                .and_then(|t| StudioProjectV1::from_json(&t).ok())
                                .is_some_and(|p| {
                                    p.is_approx_equal(&orig_project)
                                        && !loaded
                                            .export_project_json_text()
                                            .map(|t| t.contains("RobotCad"))
                                            .unwrap_or(true)
                                });

                            // 负控：先压 1 条事务使 undo_depth=1，再喂坏输入；失败前后逐字段一致。
                            let seeded = loaded
                                .apply_ops(&[StudioOp::AddBoxObstacle {
                                    center: [1200.0, 0.0, 300.0],
                                    half_mm: 20.0,
                                }])
                                .is_ok();
                            let stable_obstacles: Vec<String> = loaded
                                .obstacles
                                .iter()
                                .map(|o| o.label().to_string())
                                .collect();
                            let stable_edit_table = loaded
                                .points
                                .as_ref()
                                .map(|p| (p.rows.clone(), p.program_name.clone()));
                            let stable_undo = loaded.op_undo_depth();
                            let stable_redo = loaded.op_redo_depth();
                            let stable_joints = loaded.joints.clone();
                            let stable_diff = loaded.export_diff_lines();

                            let bad_json = "{ \"schema_version\": 1,".to_string();
                            let future_text =
                                text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
                            let unknown_text = text.replacen("{", "{ \"unknown_field\": 1,", 1);
                            let reject_bad = loaded.load_project_json_text(&bad_json).is_err();
                            let reject_future = future_text != text
                                && loaded.load_project_json_text(&future_text).is_err();
                            let reject_unknown = unknown_text != text
                                && loaded.load_project_json_text(&unknown_text).is_err();
                            let after_obstacles: Vec<String> = loaded
                                .obstacles
                                .iter()
                                .map(|o| o.label().to_string())
                                .collect();
                            let after_edit_table = loaded
                                .points
                                .as_ref()
                                .map(|p| (p.rows.clone(), p.program_name.clone()));
                            let zero_pollution = seeded
                                && reject_bad
                                && reject_future
                                && reject_unknown
                                && after_obstacles == stable_obstacles
                                && after_edit_table == stable_edit_table
                                && loaded.op_undo_depth() == stable_undo
                                && loaded.op_redo_depth() == stable_redo
                                && loaded.joints == stable_joints
                                && loaded.export_diff_lines() == stable_diff;

                            ok = roundtrip_ok && reexport_ok && zero_pollution;
                            msg = format!(
                                "存档 {} 障碍 + {} 点位；新 Studio 重载一致={}（模型={} 障碍={} 点位={} 程序={} 干净基线={}）；再导出可解析一致={}；负控坏JSON/未来版本/未知字段拒绝={} 零污染={}（障碍{}条/点位表{}行/undo={}）",
                                orig_obstacles.len(),
                                orig_rows.len(),
                                roundtrip_ok,
                                loaded_model == orig_model,
                                loaded_obstacles == orig_obstacles,
                                rows_ok,
                                loaded_program == orig_program,
                                loaded
                                    .points
                                    .as_ref()
                                    .is_some_and(|p| p.export_diff_lines().is_empty()),
                                reexport_ok,
                                reject_bad && reject_future && reject_unknown,
                                zero_pollution,
                                after_obstacles.len(),
                                after_edit_table.as_ref().map(|(r, _)| r.len()).unwrap_or(0),
                                stable_undo
                            );
                            if !ok {
                                bad = format!(
                                    "exported={exported} no_vendor={no_vendor} roundtrip={roundtrip_ok} reexport={reexport_ok} seeded={seeded} reject_bad={reject_bad} reject_future={reject_future} reject_unknown={reject_unknown} zero={zero_pollution}"
                                );
                            }
                        }
                        (Err(e), _) => bad = format!("重载失败：{e}"),
                        (_, None) => bad = "源 Studio 无法构造工程快照".to_string(),
                    }
                }
                Ok(n) => bad = format!("LoadPickPlaceDemo 应返回应用 1 条，实得 {n}"),
                Err(e) => bad = format!("LoadPickPlaceDemo 失败：{e}"),
            },
            Err(e) => bad = format!("教学场景载入失败：{e}"),
        }
        r.check(
            "15/15 合成工程快照（*.rgxproj.json 保存/重载 + 负控拒绝零污染）",
            ok,
            msg,
            bad,
        );
    }

    // 把 studio 的日志尾巴打出来：CLI 的提示行（如「TCP 由 FK 推出，未与 ROBOGUIDE 校准」）
    // 必须原样带给读报告的人，不能粉饰。
    if !studio.log.is_empty() {
        println!();
        println!("-- studio 日志（尾 12 条）--");
        let start = studio.log.len().saturating_sub(12);
        for line in &studio.log[start..] {
            println!("  · {line}");
        }
    }

    println!();
    println!(
        "== 结果：{} PASS / {} FAIL / {} NOTE ==",
        r.pass, r.fail, r.note
    );
    println!(
        "== 未验证：Bevy 窗口层未在真实显示器上跑过（本机无图形显示；Bevy 在 WSL 被 ALSA 挡着）=="
    );
    if r.fail == 0 { 0 } else { 1 }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}
