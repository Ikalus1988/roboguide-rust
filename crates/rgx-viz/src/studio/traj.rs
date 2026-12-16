//! `traj.jsonl`（`rgx kin traj --out` 的输出）→ 可回放的轨迹。
//!
//! ## 为什么只解析 JSONL
//!
//! 章程 §五的复用纪律：**工作台不做第二套解析器**。`.ls` / `moves.json` 的解析在
//! `rgx-cli` / `rgx-fmt`，所以工作台一律「先让 `rgx` 子进程吐 JSONL，再回放」。
//! 这里解析的是 **CLI 的输出格式**（不是第三方文件格式），单行 schema：
//!
//! ```json
//! {"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,0],
//!  "tcp":{"x":600.0,"y":150.0,"z":250.0,"w":0.0,"p":0.0,"r":0.0},
//!  "blend_ignored":false}
//! ```
//!
//! ## 两件必须如实处理的事
//!
//! 1. **`joints` 可能是 `null`**：`rgx kin traj` 只做插补、**不做 IK 补角**（L/C 段的
//!    关节角在 CLI 里是空的）。回放要驱动网格就必须补 —— 补的方式是
//!    [`rgx_kin::traj::attach_joints`]（与 `rgx check`/`rgx plan` 同一条路），
//!    补不上就**逐条报错**，绝不编一个近似关节角。
//! 2. **`t_s` 是段内相对时间**：每段的 `t_s` 从 0 起。回放要的是全局时间轴，
//!    所以按 `move` 分组累加，并在 `notes` 里写明。
//!
//! ## 同源校验
//!
//! [`Traj::complete`] 会把每一行的 `tcp` 与**本进程** `rgx_kin::fk::forward` 的结果比一遍，
//! 把最大偏差写进 `notes`。两者本该完全一致（CLI 与窗口同一个 crate）—— 不一致就说明
//! 数据被别的东西改过（工具偏置、别的分支），必须让用户看见。

use std::path::{Path, PathBuf};
use std::process::Command;

use rgx_kin::model::RobotModel;
use rgx_kin::traj::{CntPolicy, Move, Sample, Segment, Speed, Termination, attach_joints};

/// 默认采样步长（毫秒）。30Hz 足够肉眼顺滑，也不会把幽灵线画成一团。
pub const DEFAULT_DT_MS: f64 = 33.0;

/// 轨迹上的一个点。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrajPoint {
    /// 全局时间（秒，从程序起点算）。
    pub t_s: f64,
    /// 段内进度 `0..1`（CLI 的 `s`：画「同一段内走了多少」时用）。
    pub s: f64,
    /// 来自哪个运动段（CLI 的 `move`）。
    pub move_index: usize,
    /// 6 个关节角（度）；`None` = 这一行没给（L/C 段），需要 [`Traj::complete`] 补。
    pub joints: Option<[f64; 6]>,
    /// TCP 位置（mm）；`None` = 这一行没给。
    pub tcp: Option<[f64; 3]>,
    /// TCP 姿态（W/P/R，度）——只有 JSONL 给了才有。
    pub tcp_wpr: Option<[f64; 3]>,
}

/// 一段可回放的轨迹。
pub struct Traj {
    pub source: String,
    pub points: Vec<TrajPoint>,
    /// 全局时长（秒）。
    pub duration_s: f64,
    /// 运动段数。
    pub move_count: usize,
    pub notes: Vec<String>,
}

impl Traj {
    /// 解析 `rgx kin traj` 的 JSONL 文本。
    pub fn from_jsonl_str(text: &str, source: impl Into<String>) -> Result<Traj, String> {
        let source: String = source.into();
        let mut points: Vec<TrajPoint> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut skipped_lines = 0usize;
        let mut base = 0.0f64;
        let mut cur_move = usize::MAX;
        let mut group_end = 0.0f64;
        let mut moves_seen: Vec<usize> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if !line.starts_with('{') {
                skipped_lines += 1; // `move 0: … samples=…` 这类人读行
                continue;
            }
            let v: serde_json::Value =
                serde_json::from_str(line).map_err(|e| format!("JSONL 行解析失败：{e}\n{line}"))?;
            let move_index = v.get("move").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
            let is_new_move = move_index != cur_move;
            if is_new_move && cur_move != usize::MAX {
                base = group_end; // 上一段结束时刻 = 下一段的起点
            }
            if is_new_move {
                cur_move = move_index;
                group_end = 0.0;
                moves_seen.push(move_index);
            }
            let t_s = v.get("t_s").and_then(|x| x.as_f64()).unwrap_or(0.0);
            group_end = group_end.max(t_s);
            let s = v.get("s").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let joints = v.get("joints").and_then(parse_joint_array);
            let (tcp, tcp_wpr) = match v.get("tcp").and_then(|t| t.as_object()) {
                Some(t) => {
                    let g = |k: &str| t.get(k).and_then(|x| x.as_f64());
                    let wpr = [
                        g("w").unwrap_or(0.0),
                        g("p").unwrap_or(0.0),
                        g("r").unwrap_or(0.0),
                    ];
                    match (g("x"), g("y"), g("z")) {
                        (Some(x), Some(y), Some(z)) => (Some([x, y, z]), Some(wpr)),
                        _ => (None, None),
                    }
                }
                None => (None, None),
            };
            points.push(TrajPoint {
                t_s: base + t_s,
                s,
                move_index,
                joints,
                tcp,
                tcp_wpr,
            });
        }
        if points.is_empty() {
            return Err(format!(
                "{source} 里没有采样点（跳过 {skipped_lines} 行非 JSON 行）"
            ));
        }
        if skipped_lines > 0 {
            notes.push(format!("跳过了 {skipped_lines} 行人读输出（只取 JSON 行）"));
        }
        moves_seen.sort_unstable();
        moves_seen.dedup();
        let move_count = moves_seen.len();
        if move_count > 1 {
            notes.push(format!(
                "t_s 是段内相对时间：已按 move 分组累加成全局时间轴（{move_count} 段）"
            ));
        }
        let duration_s = points.last().map(|p| p.t_s).unwrap_or(0.0);
        let missing = points.iter().filter(|p| p.joints.is_none()).count();
        if missing > 0 {
            notes.push(format!(
                "{missing} 个采样点没有关节角（L/C 段不给）⇒ 需要 complete() 用 IK 补齐"
            ));
        }
        Ok(Traj {
            source,
            points,
            duration_s,
            move_count,
            notes,
        })
    }

    /// 从文件读 JSONL。
    pub fn from_jsonl_file(path: &Path) -> Result<Traj, String> {
        let text =
            std::fs::read_to_string(path).map_err(|e| format!("读不到 {}: {e}", path.display()))?;
        Traj::from_jsonl_str(&text, path.display().to_string())
    }

    /// 用 `rgx` 子进程把程序（`.ls` / `moves.json`）变成 JSONL 再载入。
    ///
    /// 返回 `(轨迹, CLI 的 stdout)`：CLI 的提示行要原样带给用户（例如
    /// 「J 运动的 TCP 由 FK 推出，运动学尚未与 ROBOGUIDE 校准」）。
    pub fn via_cli(
        rgx_bin: Option<&Path>,
        program: &Path,
        def: &Path,
        dt_ms: f64,
        out: &Path,
    ) -> Result<(Traj, String), String> {
        let bin = rgx_path(rgx_bin);
        // 先删旧文件：否则 CLI 失败时会读回上一次的残留（假成功）
        let _ = std::fs::remove_file(out);
        let output = rgx_command(&bin)
            .arg("kin")
            .arg("traj")
            .arg(program)
            .arg("--dt")
            .arg(format!("{dt_ms:.3}"))
            .arg("--model")
            .arg(def)
            .arg("--cnt")
            .arg("stop")
            .arg("--out")
            .arg(out)
            .output()
            .map_err(|e| {
                format!(
                    "调不起 rgx（{}）：{e}\n把 rgx 放进 PATH，或设 RGX_BIN=/path/to/rgx",
                    bin.display()
                )
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = if stderr.contains("assume-seconds") || stderr.contains("%") {
                "\n提示：该程序的进给是 %/deg-sec，`rgx kin traj` 需要 --assume-seconds（本版未接该开关）"
            } else {
                ""
            };
            return Err(format!(
                "rgx kin traj 失败（退出码 {:?}）：{}{}",
                output.status.code(),
                stderr.trim(),
                hint
            ));
        }
        if !out.is_file() {
            return Err(format!(
                "rgx 返回成功但没写出 {}（stdout:\n{stdout}）",
                out.display()
            ));
        }
        let traj = Traj::from_jsonl_file(out)?;
        Ok((traj, stdout))
    }

    /// 由运动段在本进程采样成轨迹（**不读任何文件格式**）。
    ///
    /// 用途：内置演示与无头冒烟的兜底（找不到 `rgx` 可执行文件时，仍然要能证明
    /// 「关节角 → 世界变换 → TCP」这条链）。
    pub fn from_moves(
        model: Option<&RobotModel>,
        moves: &[Move],
        dt_s: f64,
        source: impl Into<String>,
    ) -> Result<Traj, String> {
        if !(dt_s.is_finite() && dt_s > 0.0) {
            return Err(format!("采样步长必须是正数，实得 {dt_s}"));
        }
        let mut points: Vec<TrajPoint> = Vec::new();
        let mut base = 0.0f64;
        let mut seed = [0.0f64; 6];
        for (idx, mv) in moves.iter().enumerate() {
            let mut seg = mv
                .sample_with(model, dt_s, CntPolicy::StopAtTarget)
                .map_err(|e| format!("第 {idx} 段采样失败：{e}"))?;
            let attach_err = model.and_then(|m| attach_joints(m, &mut seg[..], seed).err());
            if let Some((done, why)) = attach_err {
                return Err(format!(
                    "第 {idx} 段第 {done} 个采样补关节角失败（IK）：{why}"
                ));
            }
            let seg_end = seg.last().map(|s| s.t_s).unwrap_or(0.0);
            for s in seg.iter() {
                if let Some(j) = s.joints {
                    seed = j;
                }
                let tcp = match (&s.tcp, model, s.joints) {
                    (Some(p), _, _) => Some([p.x, p.y, p.z]),
                    (None, Some(m), Some(j)) => {
                        rgx_kin::fk::forward(m, &j).ok().map(|c| c.tcp_position())
                    }
                    _ => None,
                };
                points.push(TrajPoint {
                    t_s: base + s.t_s,
                    s: s.s,
                    move_index: idx,
                    joints: s.joints,
                    tcp,
                    tcp_wpr: s.tcp.map(|p| [p.w, p.p, p.r]),
                });
            }
            base += seg_end;
        }
        if points.is_empty() {
            return Err("运动段没有产生任何采样".to_string());
        }
        Ok(Traj {
            source: source.into(),
            points,
            duration_s: base,
            move_count: moves.len(),
            notes: Vec::new(),
        })
    }

    /// 补齐关节角 + 校验 TCP 同源。
    ///
    /// - 关节角缺（L/C 段）⇒ `traj::attach_joints` 补，补不上逐条报错。
    /// - TCP 缺 ⇒ 用 `fk::forward` 补；TCP 有 ⇒ 与 FK 比一遍，把最大偏差记进 `notes`。
    pub fn complete(&mut self, model: &RobotModel) -> Result<(), String> {
        if model.joint_count() != 6 {
            return Err(format!(
                "本版回放只驱动 6 轴机型（traj.jsonl 的关节表示是 6 值），该模型 {} 轴",
                model.joint_count()
            ));
        }
        // 按 move 分组补关节角（种子取上一段末端，与 rgx check/plan 同法）
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut last_move = usize::MAX;
        for (i, p) in self.points.iter().enumerate() {
            if p.move_index != last_move {
                groups.push(Vec::new());
                last_move = p.move_index;
            }
            if let Some(g) = groups.last_mut() {
                g.push(i);
            }
        }
        let mut seed = [0.0f64; 6];
        let mut filled = 0usize;
        for (gi, idxs) in groups.iter().enumerate() {
            let mut samples: Vec<Sample> = idxs
                .iter()
                .map(|&i| {
                    let p = self.points[i];
                    Sample {
                        t_s: p.t_s,
                        s: p.s,
                        tcp: p.tcp.map(|t| {
                            let w = p.tcp_wpr.unwrap_or([0.0; 3]);
                            rgx_kin::pose::Pose::new(t[0], t[1], t[2], w[0], w[1], w[2])
                        }),
                        joints: p.joints,
                        blend_ignored: false,
                    }
                })
                .collect();
            match attach_joints(model, &mut samples[..], seed) {
                Ok(n) => filled += n,
                Err((done, why)) => {
                    return Err(format!(
                        "第 {gi} 组第 {done} 个采样补关节角失败（IK）：{why}\n\
                         这一段是笛卡尔表示，回放驱动网格必须有 6 个关节角"
                    ));
                }
            }
            for (k, i) in idxs.iter().enumerate() {
                if let Some(j) = samples[k].joints {
                    self.points[*i].joints = Some(j);
                    seed = j;
                }
            }
        }
        if filled > 0 {
            self.notes.push(format!("IK 补出 {filled} 个关节角"));
        }
        // TCP：缺的用 FK 补，有的与 FK 比
        let mut max_dev = 0.0f64;
        let mut dev_points = 0usize;
        let mut fk_failed = 0usize;
        for p in self.points.iter_mut() {
            let Some(j) = p.joints else {
                continue;
            };
            match rgx_kin::fk::forward(model, &j) {
                Ok(c) => {
                    let fk_tcp = c.tcp_position();
                    if let Some(t) = p.tcp {
                        let d = ((t[0] - fk_tcp[0]).powi(2)
                            + (t[1] - fk_tcp[1]).powi(2)
                            + (t[2] - fk_tcp[2]).powi(2))
                        .sqrt();
                        max_dev = max_dev.max(d);
                        dev_points += 1;
                    } else {
                        p.tcp = Some(fk_tcp);
                    }
                }
                Err(_) => fk_failed += 1,
            }
        }
        if dev_points > 0 {
            let noise = max_dev <= 0.01;
            let msg = if noise {
                format!("同源校验：{dev_points} 个点的 tcp 与本地 FK 最大偏差 {max_dev:.6} mm")
            } else {
                format!(
                    "同源校验：{dev_points} 个点的 tcp 与本地 FK 最大偏差 {max_dev:.3} mm \
                     —— ⚠ 超出浮点噪声 ⇒ JSONL 的 tcp 不是本模型 FK 出来的（工具偏置？别的分支？）"
                )
            };
            self.notes.push(msg);
        }
        if fk_failed > 0 {
            self.notes.push(format!(
                "⚠ {fk_failed} 个采样点的 FK 失败（机型轴口径可能未校准）"
            ));
        }
        let still_missing = self.points.iter().filter(|p| p.joints.is_none()).count();
        if still_missing > 0 {
            return Err(format!(
                "补完仍有 {still_missing} 个采样点没有关节角（这些点只有位置没有姿态，IK 无从下手）"
            ));
        }
        Ok(())
    }

    /// 时间 → 关节角（相邻采样线性插值）。
    pub fn joints_at(&self, t_s: f64) -> Option<[f64; 6]> {
        if self.points.is_empty() {
            return None;
        }
        let t = t_s.clamp(0.0, self.duration_s.max(0.0));
        let idx = match self
            .points
            .binary_search_by(|p| p.t_s.partial_cmp(&t).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let a = &self.points[idx];
        let aj = a.joints?;
        let Some(b) = self.points.get(idx + 1) else {
            return Some(aj);
        };
        let Some(bj) = b.joints else {
            return Some(aj);
        };
        let span = b.t_s - a.t_s;
        let alpha = if span > 0.0 {
            ((t - a.t_s) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut out = [0.0f64; 6];
        for (o, (x, y)) in out.iter_mut().zip(aj.iter().zip(bj.iter())) {
            *o = *x + (*y - *x) * alpha;
        }
        Some(out)
    }

    /// TCP 幽灵线（只用 `tcp` 字段；`None` 的行跳过，不插假点）。
    pub fn trail(&self) -> Vec<[f64; 3]> {
        self.points.iter().filter_map(|p| p.tcp).collect()
    }

    /// 时间 → 幽灵线「已走到」的下标。
    pub fn trail_index_at(&self, t_s: f64) -> usize {
        self.points.partition_point(|p| p.t_s <= t_s)
    }

    /// 缺关节角的点数（0 = 可以直接驱动网格）。
    pub fn missing_joints(&self) -> usize {
        self.points.iter().filter(|p| p.joints.is_none()).count()
    }

    /// 序列化成与 CLI 相同的 JSONL（仅供无头冒烟的兜底路径用）。
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for p in &self.points {
            let tcp = match (p.tcp, p.tcp_wpr) {
                (Some(t), Some(w)) => serde_json::json!({
                    "x": t[0], "y": t[1], "z": t[2],
                    "w": w[0], "p": w[1], "r": w[2],
                }),
                (Some(t), None) => serde_json::json!({
                    "x": t[0], "y": t[1], "z": t[2],
                    "w": 0.0, "p": 0.0, "r": 0.0,
                }),
                _ => serde_json::Value::Null,
            };
            let joints = match p.joints {
                Some(j) => serde_json::json!([j[0], j[1], j[2], j[3], j[4], j[5]]),
                None => serde_json::Value::Null,
            };
            let row = serde_json::json!({
                "move": p.move_index,
                "t_s": p.t_s,
                "s": p.s,
                "joints": joints,
                "tcp": tcp,
                "blend_ignored": false,
            });
            out.push_str(&row.to_string());
            out.push('\n');
        }
        out
    }
}

/// 内置演示运动段：**纯关节段**，不依赖 IK、不读任何外部文件。
///
/// 为什么需要：窗口要保证「打开就有东西在动」，而 L/C 段要 IK（可达性是点位的事，
/// 不是窗口的事）。演示走 J 段 ⇒ 任何 6 轴机型都能动起来。
pub fn demo_moves() -> Vec<Move> {
    let j = |from: [f64; 6], to: [f64; 6], secs: f64| Move {
        segment: Segment::Joint { from, to },
        speed: Speed::Seconds(secs),
        termination: Termination::Fine,
    };
    vec![
        j([0.0; 6], [35.0, 18.0, -20.0, 0.0, 42.0, 0.0], 1.8),
        j(
            [35.0, 18.0, -20.0, 0.0, 42.0, 0.0],
            [35.0, 18.0, -20.0, 120.0, 42.0, 0.0],
            1.2,
        ),
        j(
            [35.0, 18.0, -20.0, 120.0, 42.0, 0.0],
            [-30.0, 30.0, -10.0, -120.0, -30.0, 60.0],
            2.0,
        ),
        j([-30.0, 30.0, -10.0, -120.0, -30.0, 60.0], [0.0; 6], 1.8),
    ]
}

/// 起 `rgx` 子进程的统一入口（Windows 上隐藏控制台黑窗，双击 GUI 时不留闪屏）。
pub(crate) fn rgx_command(bin: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new(bin);
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new(bin)
    }
}

/// 与 `rgx-gui.exe` 同目录的 `rgx`（发布 zip 里两件并排放，双击即可用）。
fn sibling_rgx_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for name in ["rgx.exe", "rgx"] {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// 找 `rgx` 可执行文件：显式参数 > `RGX_BIN` > 同目录兄弟 `rgx` > PATH 里的 `rgx`。
pub fn rgx_path(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(p) = std::env::var_os("RGX_BIN") {
        return PathBuf::from(p);
    }
    if let Some(p) = sibling_rgx_path() {
        return p;
    }
    PathBuf::from("rgx")
}

/// 这台机器上有没有 `rgx`（只看文件存在，不 exec）。
pub fn rgx_available(explicit: Option<&Path>) -> bool {
    if let Some(p) = explicit {
        return p.is_file();
    }
    if let Some(p) = std::env::var_os("RGX_BIN") {
        return Path::new(&p).is_file();
    }
    if sibling_rgx_path().is_some() {
        return true;
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            if dir.join("rgx").is_file() || dir.join("rgx.exe").is_file() {
                return true;
            }
        }
    }
    false
}

fn parse_joint_array(v: &serde_json::Value) -> Option<[f64; 6]> {
    let arr = v.as_array()?;
    if arr.len() != 6 {
        return None;
    }
    let mut out = [0.0f64; 6];
    for (i, x) in arr.iter().enumerate() {
        out[i] = x.as_f64()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::model::StudioModel;
    use std::path::PathBuf;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
    }

    fn synth() -> StudioModel {
        StudioModel::from_def(&fixtures().join("synth6-3d.def")).expect("合成 def")
    }

    #[test]
    fn demo_moves_sample_and_interpolate() {
        let t = Traj::from_moves(None, &demo_moves(), DEFAULT_DT_MS / 1000.0, "demo")
            .expect("J 段采样不需要模型");
        assert!(t.points.len() > 100, "采样太少：{}", t.points.len());
        assert!((t.duration_s - 6.8).abs() < 0.05, "时长 {}", t.duration_s);
        assert_eq!(t.move_count, 4);
        let a = t.joints_at(0.0).unwrap();
        assert!(a.iter().all(|v| v.abs() < 1e-9));
        let mid = t.joints_at(t.duration_s * 0.5).unwrap();
        assert!(mid.iter().any(|v| v.abs() > 1.0), "中点应有动作：{mid:?}");
        assert_eq!(t.missing_joints(), 0);
    }

    #[test]
    fn jsonl_roundtrip_and_timeline_accumulation() {
        let m = synth();
        let mut t = Traj::from_moves(
            Some(&m.model),
            &demo_moves(),
            DEFAULT_DT_MS / 1000.0,
            "demo",
        )
        .expect("有模型时 J 段照样能采样");
        // 人为造出「L/C 那种没有关节角」的行：把 joints 抹掉，看解析/补角是否如实
        for p in t.points.iter_mut().take(3) {
            p.joints = None;
        }
        let text = t.to_jsonl();
        let mut back = Traj::from_jsonl_str(&text, "roundtrip").expect("自己写的 JSONL 必须能读回");
        assert_eq!(back.points.len(), t.points.len());
        assert!(back.duration_s > 6.0, "时长 {}", back.duration_s);
        assert_eq!(back.missing_joints(), 3, "抹掉的 3 个点应当还是缺");
        back.complete(&m.model).expect("有 tcp 就能补出关节角");
        assert_eq!(back.missing_joints(), 0);
        assert!(
            back.notes.iter().any(|n| n.contains("同源校验")),
            "必须做 TCP 与 FK 的同源校验：{:?}",
            back.notes
        );
    }

    #[test]
    fn rejects_garbage_and_reports_skipped_lines() {
        assert!(Traj::from_jsonl_str("", "x").is_err());
        let t = Traj::from_jsonl_str(
            "note: hello\n{\"move\":0,\"t_s\":0.0,\"s\":0.0,\"joints\":[0,0,0,0,0,0],\"tcp\":null}\n",
            "x",
        )
        .expect("跳过人读行后应有一条采样");
        assert_eq!(t.points.len(), 1);
        assert!(!t.notes.is_empty(), "跳过行数要如实记进 notes");
    }
}
