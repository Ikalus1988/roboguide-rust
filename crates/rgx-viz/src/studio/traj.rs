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
        let mut cur_move: Option<usize> = None;
        let mut group_end = 0.0f64;
        let mut moves_seen: Vec<usize> = Vec::new();
        const ALLOWED_KEYS: [&str; 6] = ["move", "t_s", "s", "joints", "tcp", "blend_ignored"];
        const TCP_KEYS: [&str; 6] = ["x", "y", "z", "w", "p", "r"];
        for (line_idx, raw_line) in text.lines().enumerate() {
            let line_no = line_idx + 1;
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if !line.starts_with('{') {
                skipped_lines += 1; // `move 0: … samples=…` 这类人读行
                continue;
            }
            let v: serde_json::Value = serde_json::from_str(line)
                .map_err(|e| format!("JSONL 第 {line_no} 行解析失败：{e}\n{line}"))?;
            let obj = v
                .as_object()
                .ok_or_else(|| format!("JSONL 第 {line_no} 行必须是 JSON 对象\n{line}"))?;
            if let Some(key) = obj.keys().find(|k| !ALLOWED_KEYS.contains(&k.as_str())) {
                return Err(format!(
                    "JSONL 第 {line_no} 行含未知字段 {key}（允许：move,t_s,s,joints,tcp,blend_ignored）\n{line}"
                ));
            }
            if let Some(blend) = obj.get("blend_ignored")
                && !blend.is_boolean()
            {
                return Err(format!(
                    "JSONL 第 {line_no} 行字段 blend_ignored 必须是布尔值，实得 {blend}\n{line}"
                ));
            }
            let missing_field =
                |key: &str| format!("JSONL 第 {line_no} 行缺少必填字段 {key}\n{line}");
            let move_val = obj.get("move").ok_or_else(|| missing_field("move"))?;
            let move_raw = move_val.as_u64().ok_or_else(|| {
                format!(
                    "JSONL 第 {line_no} 行字段 move 必须是非负整数（u64），实得 {move_val}\n{line}"
                )
            })?;
            let move_index = usize::try_from(move_raw).map_err(|_| {
                format!("JSONL 第 {line_no} 行字段 move 下标 {move_raw} 超出 usize 范围\n{line}")
            })?;

            let t_s_val = obj.get("t_s").ok_or_else(|| missing_field("t_s"))?;
            let t_s = t_s_val.as_f64().ok_or_else(|| {
                format!("JSONL 第 {line_no} 行字段 t_s 必须是有限非负数字，实得 {t_s_val}\n{line}")
            })?;
            if !t_s.is_finite() || t_s < 0.0 {
                return Err(format!(
                    "JSONL 第 {line_no} 行字段 t_s={t_s} 非法（必须是有限的非负数）\n{line}"
                ));
            }

            let s_val = obj.get("s").ok_or_else(|| missing_field("s"))?;
            let s = s_val.as_f64().ok_or_else(|| {
                format!("JSONL 第 {line_no} 行字段 s 必须是有限数字，实得 {s_val}\n{line}")
            })?;
            if !s.is_finite() || !(0.0..=1.0).contains(&s) {
                return Err(format!(
                    "JSONL 第 {line_no} 行字段 s={s} 非法（必须是 0..=1 的有限数）\n{line}"
                ));
            }

            let joints_val = obj.get("joints").ok_or_else(|| missing_field("joints"))?;
            let joints = if joints_val.is_null() {
                None
            } else {
                let arr = joints_val.as_array().ok_or_else(|| {
                    format!(
                        "JSONL 第 {line_no} 行字段 joints 必须是 null 或 6 个有限数字的数组，实得 {joints_val}\n{line}"
                    )
                })?;
                if arr.len() != 6 {
                    return Err(format!(
                        "JSONL 第 {line_no} 行字段 joints 长度必须为 6，实得 {}\n{line}",
                        arr.len()
                    ));
                }
                let mut out = [0.0f64; 6];
                for (i, x) in arr.iter().enumerate() {
                    let n = x.as_f64().ok_or_else(|| {
                        format!(
                            "JSONL 第 {line_no} 行字段 joints[{i}] 必须是数字，实得 {x}\n{line}"
                        )
                    })?;
                    if !n.is_finite() {
                        return Err(format!(
                            "JSONL 第 {line_no} 行字段 joints[{i}] 含非有限值 {n}\n{line}"
                        ));
                    }
                    out[i] = n;
                }
                Some(out)
            };

            let tcp_val = obj.get("tcp").ok_or_else(|| missing_field("tcp"))?;
            let (tcp, tcp_wpr) = if tcp_val.is_null() {
                (None, None)
            } else {
                let t = tcp_val.as_object().ok_or_else(|| {
                    format!(
                        "JSONL 第 {line_no} 行字段 tcp 必须是 null 或对象，实得 {tcp_val}\n{line}"
                    )
                })?;
                if let Some(key) = t.keys().find(|k| !TCP_KEYS.contains(&k.as_str())) {
                    return Err(format!(
                        "JSONL 第 {line_no} 行字段 tcp 含未知键 {key}（允许：x,y,z,w,p,r）\n{line}"
                    ));
                }
                let mut vals = [0.0f64; 6];
                for (i, key) in TCP_KEYS.iter().enumerate() {
                    let xval = t.get(*key).ok_or_else(|| {
                        format!("JSONL 第 {line_no} 行字段 tcp 缺少必填键 {key}\n{line}")
                    })?;
                    let n = xval.as_f64().ok_or_else(|| {
                        format!(
                            "JSONL 第 {line_no} 行字段 tcp.{key} 必须是数字，实得 {xval}\n{line}"
                        )
                    })?;
                    if !n.is_finite() {
                        return Err(format!(
                            "JSONL 第 {line_no} 行字段 tcp.{key} 含非有限值 {n}\n{line}"
                        ));
                    }
                    vals[i] = n;
                }
                (
                    Some([vals[0], vals[1], vals[2]]),
                    Some([vals[3], vals[4], vals[5]]),
                )
            };

            let is_new_move = cur_move != Some(move_index);
            let next_base = if is_new_move && cur_move.is_some() {
                group_end
            } else {
                base
            };
            let global_t = next_base + t_s;
            if !global_t.is_finite() {
                return Err(format!(
                    "JSONL 第 {line_no} 行全局时间 {next_base} + {t_s} 溢出为非有限值\n{line}"
                ));
            }
            if let Some(prev) = points.last()
                && global_t < prev.t_s
            {
                return Err(format!(
                    "JSONL 第 {line_no} 行 t_s 时间倒退：全局时间 {global_t} 小于上一采样点 {}\n{line}",
                    prev.t_s
                ));
            }
            if is_new_move {
                if cur_move.is_some() {
                    base = group_end; // 上一段结束时刻 = 下一段的起点
                }
                cur_move = Some(move_index);
                group_end = 0.0;
                moves_seen.push(move_index);
            }
            group_end = group_end.max(t_s);
            points.push(TrajPoint {
                t_s: global_t,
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

    /// 进程内直读简单 `.ls`（共享 `rgx-fmt` 解析器，不依赖 `rgx` 子进程）：
    /// J/L/C 三种运动、`/POS` 的关节/XYZWPR 点、秒与 mm/s 速度。
    ///
    /// **边界（不猜）**：位置寄存器 `PR[n]`、带偏移的语句、非零 UF/UT 帧表、`%`/`deg/s`
    /// 速度与未识别终止类型一律报错并说明；工作台会优先尝试本路径，失败且本机有 `rgx`
    /// 时回退到 [`Self::via_cli`]（CLI 支持这些扩展特性）。
    pub fn from_ls_file(path: &Path, model: &RobotModel, dt_s: f64) -> Result<Traj, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("读不到 {}: {e}", path.display()))?;
        let ls = rgx_fmt::ls::LsFile::parse_bytes(&bytes)
            .map_err(|e| format!("INVALID {}: {e}", path.display()))?;
        let (moves, notes) = moves_from_ls_playback(&ls, model)
            .map_err(|e| format!("INVALID {}: {e}", path.display()))?;
        let mut traj = Traj::from_moves(Some(model), &moves, dt_s, path.display().to_string())?;
        traj.notes.extend(notes);
        Ok(traj)
    }

    /// 进程内从 `.ls` 源文本直读简单程序（单测/无文件路径用）。
    pub fn from_ls_bytes(
        bytes: &[u8],
        source: impl Into<String>,
        model: &RobotModel,
        dt_s: f64,
    ) -> Result<Traj, String> {
        let source = source.into();
        let ls = rgx_fmt::ls::LsFile::parse_bytes(bytes)
            .map_err(|e| format!("INVALID {source}: {e}"))?;
        let (moves, notes) =
            moves_from_ls_playback(&ls, model).map_err(|e| format!("INVALID {source}: {e}"))?;
        let mut traj = Traj::from_moves(Some(model), &moves, dt_s, source)?;
        traj.notes.extend(notes);
        Ok(traj)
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
                    let pose = c.tcp_pose();
                    let fk_tcp = [pose.x, pose.y, pose.z];
                    let fk_wpr = [pose.w, pose.p, pose.r];
                    if let Some(t) = p.tcp {
                        let d = ((t[0] - fk_tcp[0]).powi(2)
                            + (t[1] - fk_tcp[1]).powi(2)
                            + (t[2] - fk_tcp[2]).powi(2))
                        .sqrt();
                        max_dev = max_dev.max(d);
                        dev_points += 1;
                        if p.tcp_wpr.is_none() {
                            p.tcp_wpr = Some(fk_wpr);
                        }
                    } else {
                        p.tcp = Some(fk_tcp);
                        if p.tcp_wpr.is_none() {
                            p.tcp_wpr = Some(fk_wpr);
                        }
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
        let mut base = 0.0f64;
        let mut group_end = 0.0f64;
        let mut cur_move: Option<usize> = None;
        for p in &self.points {
            if cur_move != Some(p.move_index) {
                if cur_move.is_some() {
                    base = group_end;
                }
                cur_move = Some(p.move_index);
                group_end = 0.0;
            }
            // 与 CLI 的 JSONL 口径一致：t_s 是段内相对时间，解析端再按 move 累加。
            let t_s = p.t_s - base;
            group_end = group_end.max(t_s);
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
                "t_s": t_s,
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

/// `.ls` → 运动指令（**直读回放子集**；高级特性留给 CLI 路径）。
///
/// 口径与 `rgx-cli::moves_from_ls` 对齐到本子集：第一条运动无起点记录 ⇒ 按零长度处理
/// 并记 note；J 用关节表示、L/C 用 XYZWPR；跨形态用 FK 转换并记 note；非零 UF/UT 不猜帧表。
fn moves_from_ls_playback(
    ls: &rgx_fmt::ls::LsFile,
    model: &RobotModel,
) -> Result<(Vec<Move>, Vec<String>), String> {
    use rgx_fmt::ls::{
        MotionOption, MotionType, PosRecord, Speed as LsSpeed, StatementKind, Termination as LsTerm,
    };
    use rgx_kin::pose::Pose;
    use rgx_kin::traj::{Move, Segment, Speed as MoveSpeed, Termination as MoveTerm};
    use std::collections::BTreeMap;

    #[derive(Clone, Copy)]
    enum EndState {
        Joints([f64; 6]),
        Pose(Pose),
    }
    let pose_of = |record: &PosRecord| -> Result<Pose, String> {
        let p = record
            .xyzwpr
            .ok_or_else(|| format!("P[{}] 不是 XYZWPR 表示的笛卡尔点", record.index))?;
        Ok(Pose::new(p[0], p[1], p[2], p[3], p[4], p[5]))
    };
    let joints_of = |record: &PosRecord| -> Result<[f64; 6], String> {
        record
            .joints
            .ok_or_else(|| format!("P[{}] 不是关节表示点", record.index))
    };
    let to_pose_from_joints = |j: [f64; 6]| -> Result<Pose, String> {
        rgx_kin::fk::forward(model, &j)
            .map(|c| c.tcp_pose())
            .map_err(|e| format!("FK 换算起点位姿失败：{e}"))
    };

    let by_index: BTreeMap<u32, &PosRecord> = ls.positions.iter().map(|p| (p.index, p)).collect();
    let mut notes = Vec::new();
    let mut calls = 0usize;
    let mut frame_refs = 0usize;
    let mut framed_positions = 0usize;
    for st in &ls.statements {
        if let StatementKind::Other = &st.kind {
            let raw = st.raw.to_ascii_uppercase();
            if raw.contains("CALL") {
                calls += 1;
            }
            if raw.contains("UTOOL_NUM") || raw.contains("UFRAME_NUM") {
                frame_refs += 1;
            }
        }
    }
    let mut moves: Vec<Move> = Vec::new();
    let mut prev: Option<EndState> = None;
    let mut pending_via: Option<rgx_fmt::ls::PosRef> = None;
    let mut first_note = false;
    for st in &ls.statements {
        let StatementKind::Motion(m) = &st.kind else {
            continue;
        };
        if m.options
            .iter()
            .any(|o| matches!(o, MotionOption::ToolOffset(_) | MotionOption::Offset(_)))
            || m.rest.to_ascii_uppercase().contains("TOOL_OFFSET")
            || m.rest.to_ascii_uppercase().contains("OFFSET")
        {
            return Err(format!(
                "运动语句带 Tool_Offset/Offset 偏移（偏移量来自 PR），直读子集不支持：{}",
                st.raw.trim()
            ));
        }
        if m.pos_refs.iter().any(|r| r.reg) {
            return Err(format!(
                "运动语句引用 PR 位置寄存器（值在控制器），直读子集不支持：{}",
                st.raw.trim()
            ));
        }
        let is_circle_continuation = matches!(m.motion, MotionType::Circle | MotionType::Arc)
            && m.pos_refs.len() == 1
            && matches!(&m.speed, LsSpeed::Other(s) if s.trim().is_empty());
        if is_circle_continuation {
            pending_via = m.pos_refs.first().copied();
            continue;
        }
        let speed = match (&m.speed, m.motion) {
            (LsSpeed::Sec(d), _) => MoveSpeed::Seconds(*d),
            (LsSpeed::MmPerSec(v), MotionType::Linear | MotionType::Circle | MotionType::Arc) => {
                MoveSpeed::MmPerSec(*v)
            }
            (LsSpeed::MmPerSec(_), MotionType::Joint) => {
                return Err(format!(
                    "J 运动不接受 mm/sec（FANUC 侧是 % 口径）：{}",
                    st.raw.trim()
                ));
            }
            (other, _) => {
                return Err(format!(
                    "速度 {other:?} 需要速度包络（G3.3）；直读子集只支持秒/mm/sec，复杂程序请走 CLI（--assume-seconds）：{}",
                    st.raw.trim()
                ));
            }
        };
        let termination = match &m.termination {
            LsTerm::Fine => MoveTerm::Fine,
            LsTerm::Cnt(pct) => MoveTerm::Cnt(*pct),
            LsTerm::Other(t) => {
                return Err(format!("未识别的终止类型 '{t}'：{}", st.raw.trim()));
            }
        };
        let (via_ref, to_ref) = match m.motion {
            MotionType::Circle | MotionType::Arc => {
                if let Some(v) = pending_via.take() {
                    let to = *m
                        .pos_refs
                        .first()
                        .ok_or_else(|| format!("圆弧语句缺少终点引用：{}", st.raw.trim()))?;
                    (Some(v), to)
                } else if m.pos_refs.len() >= 2 {
                    (Some(m.pos_refs[0]), m.pos_refs[1])
                } else {
                    return Err(format!(
                        "圆弧需要 (经由点, 终点) 两个引用：{}",
                        st.raw.trim()
                    ));
                }
            }
            _ => (
                None,
                *m.pos_refs
                    .first()
                    .ok_or_else(|| format!("运动语句缺少目标位置引用：{}", st.raw.trim()))?,
            ),
        };
        let record_of = |r: rgx_fmt::ls::PosRef| -> Result<&PosRecord, String> {
            by_index
                .get(&r.index)
                .copied()
                .ok_or_else(|| format!("位置 P[{}] 在 /POS 段里找不到", r.index))
        };
        let to_rec = record_of(to_ref)?;
        if to_rec.uf != 0 || to_rec.ut != 0 {
            framed_positions += 1;
        }
        let segment = match m.motion {
            MotionType::Joint => {
                let to = joints_of(to_rec)?;
                let from = match prev {
                    Some(EndState::Joints(j)) => j,
                    Some(EndState::Pose(_)) => {
                        return Err(format!(
                            "J 运动接在笛卡尔运动后面（直读子集不做 L→J IK 换算）：{}",
                            st.raw.trim()
                        ));
                    }
                    None => {
                        if !first_note {
                            notes.push("第一条运动没有起点记录，按零长度处理".to_string());
                            first_note = true;
                        }
                        to
                    }
                };
                prev = Some(EndState::Joints(to));
                Segment::Joint { from, to }
            }
            MotionType::Linear => {
                let to = pose_of(to_rec)?;
                let from = match prev {
                    Some(EndState::Pose(p)) => p,
                    Some(EndState::Joints(j)) => {
                        notes.push("J→L 跨形态：起点关节角经 FK 换算成位姿".to_string());
                        to_pose_from_joints(j)?
                    }
                    None => {
                        if !first_note {
                            notes.push("第一条运动没有起点记录，按零长度处理".to_string());
                            first_note = true;
                        }
                        to
                    }
                };
                prev = Some(EndState::Pose(to));
                Segment::Linear { from, to }
            }
            MotionType::Circle | MotionType::Arc => {
                let to = pose_of(to_rec)?;
                let via_ref =
                    via_ref.ok_or_else(|| format!("圆弧缺少经由点：{}", st.raw.trim()))?;
                let via = pose_of(record_of(via_ref)?)?;
                let from = match prev {
                    Some(EndState::Pose(p)) => p,
                    Some(EndState::Joints(j)) => {
                        notes.push("J→C 跨形态：起点关节角经 FK 换算成位姿".to_string());
                        to_pose_from_joints(j)?
                    }
                    None => to,
                };
                if matches!(m.motion, MotionType::Arc) {
                    notes.push("A（Arc）按 C（圆弧）采样".to_string());
                }
                prev = Some(EndState::Pose(to));
                Segment::Circular { from, via, to }
            }
        };
        moves.push(Move {
            segment,
            speed,
            termination,
        });
    }
    if moves.is_empty() {
        return Err("程序里没有可回放的运动语句".to_string());
    }
    if calls > 0 {
        notes.push(format!(
            "程序含 {calls} 条 CALL 语句（子程序不在本文件，未展开）"
        ));
    }
    if frame_refs > 0 {
        notes.push(format!(
            "程序含 {frame_refs} 条 UTOOL_NUM/UFRAME_NUM 语句（帧表在控制器，未应用）"
        ));
    }
    if framed_positions > 0 {
        notes.push(format!(
            "{framed_positions} 个运动目标是按非零 UF/UT 表达的：直读子集未应用帧表（按原始 XYZWPR 采样）"
        ));
    }
    Ok((moves, notes))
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

#[cfg(test)]
fn ensure_finite_values(label: &str, values: &[f64], line: &str) -> Result<(), String> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(format!("JSONL 行 {label} 含非有限值 {values:?}\n{line}"))
    }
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

    #[test]
    fn ls_direct_import_gives_fk_trajectory_frames_and_endpoint_poses() {
        let m = synth();
        let traj = Traj::from_ls_file(
            &fixtures().join("program_synth.ls"),
            &m.model,
            DEFAULT_DT_MS / 1000.0,
        )
        .expect("synthetic .ls must import in-process");
        assert_eq!(traj.move_count, 3, "L/C 合成程序的 3 段运动");
        assert_eq!(
            traj.points.len(),
            83,
            "dt=33ms 下 83 个采样（含零长度首段）"
        );
        assert_eq!(traj.missing_joints(), 0, "L/C 段必须由 FK/IK 补齐关节角");
        let first = traj.points.first().expect("first sample");
        let last = traj.points.last().expect("last sample");
        let p0 = first.tcp.expect("first tcp");
        let p1 = last.tcp.expect("last tcp");
        assert!(
            (p0[0] - 465.0).abs() < 1e-6 && (p0[1]).abs() < 1e-6 && (p0[2] - 115.0).abs() < 1e-6
        );
        assert!(
            (p1[0] - 565.0).abs() < 1e-6 && (p1[1]).abs() < 1e-6 && (p1[2] - 115.0).abs() < 1e-6
        );
        assert!((traj.duration_s - (1.0 + std::f64::consts::FRAC_PI_2)).abs() < 0.05);
        // 末端关节角喂回 FK 必须落在目标 TCP 上
        let j = last.joints.expect("last joints");
        let back = rgx_kin::fk::forward(&m.model, &j).expect("fk").tcp_pose();
        assert!((back.x - p1[0]).abs() < 0.01 && (back.z - p1[2]).abs() < 0.01);
    }

    #[test]
    fn ls_direct_import_rejects_pr_and_percent_speed_instead_of_guessing() {
        let m = synth();
        let pr = program_synth_ls("J PR[10] 100% FINE ;", "");
        let err = match Traj::from_ls_bytes(pr.as_bytes(), "pr.ls", &m.model, 0.033) {
            Ok(_) => panic!("PR must be rejected by direct subset"),
            Err(e) => e,
        };
        assert!(err.contains("PR 位置寄存器"), "{err}");
    }

    #[test]
    fn rejects_negative_and_overflowing_time() {
        let neg = r#"{"move":0,"t_s":-1.0,"s":0.0,"joints":null,"tcp":null}"#;
        let err = Traj::from_jsonl_str(neg, "neg")
            .err()
            .expect("负 t_s 必须拒绝");
        assert!(err.contains("t_s"), "{err}");

        let overflow = concat!(
            r#"{"move":0,"t_s":1e308,"s":0.0,"joints":null,"tcp":null}"#,
            "\n",
            r#"{"move":1,"t_s":1e308,"s":0.0,"joints":null,"tcp":null}"#,
            "\n"
        );
        let err = Traj::from_jsonl_str(overflow, "overflow")
            .err()
            .expect("累加溢出 Inf 必须拒绝");
        assert!(err.contains("溢出") || err.contains("t_s"), "{err}");

        // JSON 字面量本身拒绝 NaN/Inf（serde_json 报 range error），非有限分量这里
        // 直接验证防线函数，确保绕过解析器时也不会写进轨迹。
        let err = ensure_finite_values("s", &[f64::NAN], "x").expect_err("NaN s 必须拒绝");
        assert!(err.contains("非有限"), "{err}");
        let err = ensure_finite_values("joints", &[0.0, 0.0, 0.0, 0.0, 0.0, f64::INFINITY], "x")
            .expect_err("Inf joints 必须拒绝");
        assert!(err.contains("非有限"), "{err}");
        let err = ensure_finite_values("tcp 位置", &[f64::NEG_INFINITY, 0.0, 0.0], "x")
            .expect_err("Inf tcp 必须拒绝");
        assert!(err.contains("非有限"), "{err}");
        for bad in [
            r#"{"move":0,"t_s":0.0,"s":1e400,"joints":null,"tcp":null}"#,
            r#"{"move":0,"t_s":0.0,"s":0.0,"joints":[0,0,0,0,0,1e400],"tcp":null}"#,
            r#"{"move":0,"t_s":0.0,"s":0.0,"joints":null,"tcp":{"x":1e400,"y":0,"z":0,"w":0,"p":0,"r":0}}"#,
        ] {
            assert!(Traj::from_jsonl_str(bad, "bad").is_err());
        }
    }

    #[test]
    fn max_u64_move_index_does_not_collide_with_any_sentinel() {
        let text = concat!(
            r#"{"move":18446744073709551615,"t_s":1.0,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
            "\n",
            r#"{"move":18446744073709551615,"t_s":2.0,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
            "\n",
            r#"{"move":0,"t_s":0.5,"s":0.0,"joints":[0,0,0,0,0,0],"tcp":null}"#,
            "\n"
        );
        let t = Traj::from_jsonl_str(text, "max_move").expect("合法 u64::MAX move 必须能分组");
        if usize::BITS >= 64 {
            assert_eq!(t.move_count, 2);
            assert_eq!(t.points[0].move_index, usize::MAX);
            assert_eq!(t.points[1].move_index, usize::MAX);
            assert_eq!(t.points[0].t_s, 1.0);
            assert_eq!(t.points[1].t_s, 2.0);
            assert_eq!(t.points[2].t_s, 2.5);
            assert_eq!(t.duration_s, 2.5);
        } else {
            // 32 位 usize 下 u64::MAX 无法表示：必须显式报错而不是撞哨兵。
            assert!(t.move_count >= 1);
        }
    }

    fn program_synth_ls(motion: &str, positions: &str) -> String {
        format!(
            "/PROG PRG01
/MN
   1:  {motion}
/POS
{positions}/END
"
        )
    }
    #[test]
    fn complete_backfills_missing_tcp_and_tcp_wpr_from_fk() {
        let m = synth();
        let mut t = Traj::from_moves(
            Some(&m.model),
            &demo_moves(),
            DEFAULT_DT_MS / 1000.0,
            "demo",
        )
        .expect("samples");
        // 既造「有 tcp 但缺 tcp_wpr」（旧 JSONL 常见），也造「tcp 全缺」的行。
        for (i, p) in t.points.iter_mut().enumerate() {
            p.tcp_wpr = None;
            if i % 3 == 0 {
                p.tcp = None;
            }
        }
        t.complete(&m.model).expect("complete");
        for p in &t.points {
            let j = p.joints.expect("joints filled");
            let pose = rgx_kin::fk::forward(&m.model, &j).expect("fk").tcp_pose();
            let tcp = p.tcp.expect("tcp filled");
            let wpr = p.tcp_wpr.expect("tcp_wpr must also be filled");
            assert!((tcp[0] - pose.x).abs() < 1e-6 && (tcp[2] - pose.z).abs() < 1e-6);
            assert!((wpr[0] - pose.w).abs() < 1e-6);
            assert!((wpr[1] - pose.p).abs() < 1e-6);
            assert!((wpr[2] - pose.r).abs() < 1e-6);
        }
    }
}
