//! 无头冒烟：`rgx-studio-selftest`（**本机 WSL 上唯一能跑通全链的证路**）。
//!
//! 判据都是可证伪的数值，不写「跑完了」：
//!
//! | 步 | 判据 |
//! |---|---|
//! | 1 载入模型 | def 解析出机型/节数/轴数，且轴数 = 6 |
//! | 2 占位几何 | 每节都有面，总面数 > 100 |
//! | 3 真实 FK | 零位与姿态点 TCP 有限，位移 > 50mm |
//! | 4 载入 traj.jsonl | 走 CLI / 指定文件 / 内置兜底三条路之一，采样数 > 10，时长 > 0.5s |
//! | 5 逐帧连杆世界变换 | 跨时间的 20 帧全部摆出，首帧 vs 差异最大帧 ≥3 节世界原点位移 > 1mm |
//! | 6 TCP 轨迹点 | 幽灵线点数 = 有 tcp 的采样数；与本地 FK 偏差 < 0.01mm |
//! | 7 时间轴 | 播 1s 关节角变化 > 1°；越过末尾能回到 0 |
//! | 8 点位表 + 导出 | 点位数 = 起始点 + 运动段数；导出的 moves.json 段数 = 运动段数 且可回读 |
//! | 9 渲染出图 | 软光栅 480×360：非背景像素 > 3000；首帧 vs 差异最大帧**图像不同**；写出 PPM |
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
                "1/9 载入模型",
                joints == 6 && links > 0,
                format!("name={name:?} links={links} joints={joints}"),
                format!("机型不可用：links={links} joints={joints}"),
            );
        }
        Err(e) => {
            r.fail("1/9 载入模型", e);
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
        "2/9 占位连杆几何",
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
                "3/9 真实 FK",
                z.tcp.iter().chain(p.tcp.iter()).all(|v| v.is_finite()) && d > 50.0,
                format!(
                    "零位 TCP=({:.3}, {:.3}, {:.3})；关节 {posed:?} 时 TCP=({:.3}, {:.3}, {:.3})；位移 {d:.2}mm",
                    z.tcp[0], z.tcp[1], z.tcp[2], p.tcp[0], p.tcp[1], p.tcp[2]
                ),
                format!("TCP 非有限或位移过小：{:?} -> {:?}", z.tcp, p.tcp),
            );
            if !z.unmodeled.is_empty() {
                r.note(
                    "3/9 真实 FK",
                    format!("FK 自己点名的未建模项：{:?}", z.unmodeled),
                );
            }
        }
        Err(e) => r.fail("3/9 真实 FK", e),
    }

    // ④ 载入 traj.jsonl（三条路，按可用性挑；都如实打印用了哪条）
    let moves_fixture = fixtures.join("moves_synth.json");
    let (how, loaded) = if let Some(p) = traj_arg {
        (
            format!("--traj 指定的 JSONL：{}", p.display()),
            studio.load_traj(p),
        )
    } else if studio.has_rgx() && moves_fixture.is_file() {
        (
            format!(
                "rgx kin traj 子进程（{}）+ JSONL 回读",
                moves_fixture.display()
            ),
            studio.prepare_program(&moves_fixture),
        )
    } else {
        // 兜底：内置关节段 → 写成 JSONL → 读回（这样「载入 jsonl」这一段本身也被覆盖）
        let tmp = std::env::temp_dir().join("rgx-studio-selftest-traj.jsonl");
        let how = format!(
            "兜底：内置 J 段 → 写 {} → 读回（找不到 rgx 可执行文件）",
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
        (how, result)
    };
    match loaded {
        Ok(()) => {
            let (moves, pts, dur) = match studio.traj.as_ref() {
                Some(t) => (t.move_count, t.points.len(), t.duration_s),
                None => (0, 0, 0.0),
            };
            r.check(
                "4/9 载入 traj.jsonl",
                pts > 10 && dur > 0.5,
                format!("{how} ⇒ {moves} 段 / {pts} 采样 / {dur:.2}s"),
                format!("采样不足：{pts} 点 / {dur:.2}s（{how}）"),
            );
        }
        Err(e) => r.fail("4/9 载入 traj.jsonl", format!("{how} ⇒ {e}")),
    }

    // ⑤ 逐帧连杆世界变换（这条就是 Lead 点名要证的链）
    let frames: Vec<super::scene::Frame> = {
        let Some(traj) = studio.traj.as_ref() else {
            r.fail("5/9 逐帧连杆世界变换", "没有轨迹（第 4 步失败）");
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
                    r.fail("5/9 逐帧连杆世界变换", format!("t={t:.3}s：{e}"));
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
        "5/9 逐帧连杆世界变换",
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
            r.fail("6/9 TCP 轨迹点", "没有轨迹");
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
        "6/9 TCP 轨迹点",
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
        "7/9 时间轴",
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
                "8/9 点位表 + 导出",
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
            r.fail("8/9 点位表 + 导出", "点位表没建出来");
            None
        }
    };
    if points_summary.is_some() {
        let msg = if studio.has_rgx() {
            "找到 rgx：`.ls` 导出走 `rgx emit ls <moves.json> --name <程序名> --out <文件>`"
        } else {
            "找不到 rgx：moves.json 导出可用，`.ls` 导出要 `rgx emit`（界面会如实报错）"
        };
        r.note("8/9 点位表 + 导出", msg);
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
                    "9/9 渲染出图（软光栅 480×360）",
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
                "9/9 渲染出图（软光栅 480×360）",
                format!("渲染失败：{:?}", a.err().or(b.err())),
            ),
        }
    } else {
        r.fail(
            "9/9 渲染出图（软光栅 480×360）",
            "没有可用帧（第 5 步失败）",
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
