//! 工作台状态总线：模型 + 轨迹 + 时间轴 + 点位表（**无窗口依赖**）。
//!
//! `bin/rgx-gui.rs` 只做两件事：把这个对象包成 Bevy `Resource`，再把它的结果画成图。
//! 这样「载入 / 回放 / 摆位 / 点位」每条逻辑都能在 `rgx-studio-selftest` 里无头跑一遍。

use std::path::{Path, PathBuf};

use super::edit::PointTable;
use super::model::{StudioModel, import_mesh};
use super::playback::Playback;
use super::scene::{Frame, frame_of};
use super::traj::{DEFAULT_DT_MS, Traj, demo_moves, rgx_available, rgx_path};

/// 工作台状态。
pub struct Studio {
    pub model: Option<StudioModel>,
    pub traj: Option<Traj>,
    pub playback: Playback,
    pub points: Option<PointTable>,
    /// 手动关节角（没有轨迹或关掉跟随时生效）。
    pub joints: Vec<f64>,
    /// 是否用轨迹的关节角驱动。
    pub follow_traj: bool,
    pub rgx_bin: Option<PathBuf>,
    /// 采样步长（毫秒，传给 `rgx kin traj --dt`）。
    pub dt_ms: f64,
    /// 线框预算（最多画多少个三角面的边）。
    pub wire_budget: usize,
    /// 最近 N 条人读消息。
    pub log: Vec<String>,
    /// 每次换模型/轨迹 +1（窗口据此重新取景）。
    pub version: u64,
}

impl Default for Studio {
    fn default() -> Self {
        Studio::new()
    }
}

impl Studio {
    pub fn new() -> Studio {
        Studio {
            model: None,
            traj: None,
            playback: Playback::default(),
            points: None,
            joints: vec![0.0; 6],
            follow_traj: false,
            rgx_bin: std::env::var_os("RGX_BIN").map(PathBuf::from),
            dt_ms: DEFAULT_DT_MS,
            wire_budget: 240,
            log: Vec::new(),
            version: 0,
        }
    }

    /// 记一条消息（UI 状态栏 + 冒烟输出共用）。
    pub fn note(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        self.log.push(msg);
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }

    /// 最后一条消息。
    pub fn last_note(&self) -> &str {
        self.log.last().map(|s| s.as_str()).unwrap_or("")
    }

    /// 载入 `.def`。
    pub fn load_model(&mut self, path: &Path) -> Result<(), String> {
        let m = StudioModel::from_def(path)?;
        self.joints = vec![0.0; m.model.joint_count()];
        self.traj = None;
        self.points = None;
        self.playback.t_s = 0.0;
        self.playback.playing = false;
        self.follow_traj = false;
        for n in m.notes.clone() {
            self.note(format!("模型：{n}"));
        }
        self.note(format!(
            "已载入模型 {}（{} 节 / {} 轴）",
            m.model.name,
            m.model.links.len(),
            m.model.joint_count()
        ));
        self.model = Some(m);
        self.version += 1;
        Ok(())
    }

    /// 从本地路径导入某一节的 STL/OBJ。
    pub fn import_link_mesh(&mut self, link_index: usize, path: &Path) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("先载入模型（.def）")?;
        let (mesh, dropped) = import_mesh(path)?;
        let tris = mesh.triangle_count();
        model.set_link_mesh(link_index, mesh)?;
        let dropped_note = if dropped > 0 {
            format!("，丢弃 {dropped} 个退化面")
        } else {
            String::new()
        };
        self.note(format!(
            "第 {link_index} 节 ← {}（{tris} 个三角面{dropped_note}）",
            path.display()
        ));
        Ok(())
    }

    /// 一次载入多节网格（rig JSON）。
    pub fn load_rig(&mut self, path: &Path) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("先载入模型（.def）")?;
        let n = model.load_rig_json(path)?;
        self.note(format!("从 {} 载入 {n} 节网格", path.display()));
        Ok(())
    }

    /// 恢复占位几何。
    pub fn reset_placeholder(&mut self) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("先载入模型（.def）")?;
        model.reset_placeholder();
        self.note("已恢复程序生成的占位几何".to_string());
        Ok(())
    }

    /// 程序（`.ls` / `moves.json`）→ `rgx kin traj` → JSONL → 轨迹。
    ///
    /// 需要模型来自 `.def` 路径：`rgx kin traj --model` 要用它做 FK/IK。
    pub fn prepare_program(&mut self, program: &Path) -> Result<(), String> {
        let (def, bin) = {
            let m = self.model.as_ref().ok_or("先载入模型（.def）")?;
            let def = m
                .def_path
                .clone()
                .ok_or("该模型不是从 .def 文件来的：`rgx kin traj --model` 需要 def 路径")?;
            (def, self.rgx_bin.clone())
        };
        let out = self.traj_path();
        let (traj, cli_log) = Traj::via_cli(bin.as_deref(), program, &def, self.dt_ms, &out)?;
        for line in cli_log.lines() {
            if !line.trim().is_empty() {
                self.note(format!("rgx: {}", line.trim()));
            }
        }
        self.complete_and_adopt(traj)
    }

    /// 直接载入一份 `traj.jsonl`。
    pub fn load_traj(&mut self, path: &Path) -> Result<(), String> {
        let traj = Traj::from_jsonl_file(path)?;
        self.complete_and_adopt(traj)
    }

    /// 内置演示：纯关节段（不依赖 rgx、不读外部文件）。
    pub fn load_demo(&mut self) -> Result<(), String> {
        let traj = {
            let m = self.model.as_ref().ok_or("先载入模型（.def）")?;
            Traj::from_moves(
                Some(&m.model),
                &demo_moves(),
                self.dt_ms / 1000.0,
                "<内置演示：J 段>",
            )?
        };
        self.complete_and_adopt(traj)
    }

    fn complete_and_adopt(&mut self, mut traj: Traj) -> Result<(), String> {
        {
            let m = self.model.as_ref().ok_or("先载入模型（.def）")?;
            traj.complete(&m.model)?;
        }
        for n in traj.notes.clone() {
            self.note(format!("轨迹：{n}"));
        }
        self.note(format!(
            "已载入轨迹 {}：{} 段 / {} 个采样 / {:.2}s",
            traj.source,
            traj.move_count,
            traj.points.len(),
            traj.duration_s
        ));
        // 点位表（建不出来不算致命：没有点位表也能回放）
        let program_name = derive_program_name(&traj.source);
        match PointTable::from_traj(&traj, &program_name) {
            Ok(t) => {
                self.note(t.summary());
                self.points = Some(t);
            }
            Err(e) => {
                self.note(format!("点位表未建（{e}）"));
                self.points = None;
            }
        }
        self.playback.t_s = 0.0;
        self.playback.playing = false;
        self.playback.looping = true;
        self.follow_traj = true;
        let first_joints = traj.points.first().and_then(|p| p.joints);
        if let Some(j) = first_joints {
            self.joints = j.to_vec();
        }
        self.traj = Some(traj);
        self.version += 1;
        Ok(())
    }

    /// CLI 的 JSONL 落盘位置（同一台机上固定，避免到处留临时文件）。
    pub fn traj_path(&self) -> PathBuf {
        std::env::temp_dir().join("rgx-studio-traj.jsonl")
    }

    /// 这台机器上有没有 `rgx`（`.ls`/`moves.json` 载入与 `emit` 导出需要它）。
    pub fn has_rgx(&self) -> bool {
        rgx_available(self.rgx_bin.as_deref())
    }

    /// `rgx` 路径（报错信息用）。
    pub fn rgx_display(&self) -> String {
        rgx_path(self.rgx_bin.as_deref()).display().to_string()
    }

    /// 当前生效的关节角。
    pub fn effective_joints(&self) -> Vec<f64> {
        let from_traj = if self.follow_traj {
            self.traj
                .as_ref()
                .and_then(|t| t.joints_at(self.playback.t_s))
        } else {
            None
        };
        match from_traj {
            Some(j) => j.to_vec(),
            None => self.joints.clone(),
        }
    }

    /// 幽灵线「已走过」的下标。
    pub fn trail_done(&self) -> usize {
        match (&self.traj, self.follow_traj) {
            (Some(t), true) => t.trail_index_at(self.playback.t_s),
            (Some(t), false) => t.points.len().saturating_sub(1),
            _ => 0,
        }
    }

    /// 推进时间轴。
    pub fn step(&mut self, dt_s: f64) {
        let Some(dur) = self.traj.as_ref().map(|t| t.duration_s) else {
            self.playback.playing = false;
            return;
        };
        self.playback.advance(dt_s, dur);
    }

    /// 摆一帧（含线框）。
    pub fn frame(&self) -> Result<Frame, String> {
        let model = self.model.as_ref().ok_or("先载入模型（.def）")?;
        let joints = self.effective_joints();
        frame_of(model, &joints, self.wire_budget)
    }

    /// 当前真实 TCP 位置。
    pub fn tcp(&self) -> Option<[f64; 3]> {
        self.frame().ok().map(|f| f.tcp)
    }

    /// 当前真实 TCP 姿态。
    pub fn tcp_wpr(&self) -> Option<[f64; 3]> {
        self.frame().ok().map(|f| f.tcp_wpr)
    }
}

/// 从数据源路径推程序名：`PROG.LS` → `PROG`，`<内置演示：J 段>` → `RGXDEMO`。
fn derive_program_name(source: &str) -> String {
    let Some(stem) = Path::new(source).file_stem() else {
        return "RGXDEMO".to_string();
    };
    let name = stem.to_string_lossy().to_string();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return "RGXDEMO".to_string();
    }
    name.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
    }

    #[test]
    fn demo_flow_drives_frames_and_points() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def"))
            .expect("载入合成模型");
        assert!(s.frame().is_ok(), "零位也要能摆帧");
        s.load_demo().expect("内置演示必须能载入（不需要 rgx）");
        let a = s.effective_joints();
        assert!(s.traj.as_ref().unwrap().points.len() > 100);
        s.playback.playing = true;
        for _ in 0..90 {
            s.step(1.0 / 60.0);
        }
        let b = s.effective_joints();
        assert_ne!(a, b, "播 1.5s 后关节角必须变化");
        let f = s.frame().expect("摆帧");
        assert!(f.wire.len() >= 3, "至少画出几条线框边");
        assert!(f.tcp.iter().all(|v| v.is_finite()));
        let pts = s.points.as_ref().expect("演示轨迹应能建点位表");
        // 点位 = 起始点 + 每段一个目标点 ⇒ N 段运动 ⇒ N+1 行。
        assert_eq!(pts.rows.len(), demo_moves().len() + 1);
        assert_eq!(pts.rows[0].name, "START");
    }

    #[test]
    fn model_reload_clears_traj_and_points() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        s.playback.t_s = 3.0;
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        assert!(s.traj.is_none());
        assert!(s.points.is_none());
        assert_eq!(s.playback.t_s, 0.0);
        assert!(s.joints.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn program_path_without_rgx_reports_actionably() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.rgx_bin = Some(PathBuf::from("/nonexistent/rgx-definitely-absent"));
        let err = s
            .prepare_program(&fixtures().join("moves_synth.json"))
            .expect_err("没有 rgx 必须失败");
        assert!(err.contains("调不起 rgx"), "错误要能指导用户：{err}");
    }
}
