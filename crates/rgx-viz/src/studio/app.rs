//! 工作台状态总线：模型 + 轨迹 + 时间轴 + 点位表（**无窗口依赖**）。
//!
//! `bin/rgx-gui.rs` 只做两件事：把这个对象包成 Bevy `Resource`，再把它的结果画成图。
//! 这样「载入 / 回放 / 摆位 / 点位」每条逻辑都能在 `rgx-studio-selftest` 里无头跑一遍。

use std::path::{Path, PathBuf};

use super::compat::{self, LsCompatReport};
use super::edit::{PointTable, PointTableSnapshot, ProgramNameCheck, validate_program_name};
use super::health::{self, HealthReport};
use super::model::{StudioModel, import_mesh};
use super::playback::Playback;
use super::scene::{Frame, frame_of};
use super::template::{
    TeachingTemplateId, TemplateReport, builtin_model, evaluate_template, template_traj,
};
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
    /// 最近一次载入的程序路径（`.ls` / `moves.json`）；体检在无点位表时退回复用它。
    pub program_path: Option<PathBuf>,
    /// 最近一次「一键体检」结果（换模型/轨迹时清空）。
    pub health: Option<HealthReport>,
    /// 最近一次导出 `.ls` 后的 `rgx compat ls` 校验结果。
    pub ls_compat: Option<LsCompatReport>,
    /// 最近一次载入的教学场景判定（红/黄/绿；切走模型/轨迹时清空）。
    pub template_report: Option<TemplateReport>,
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
            program_path: None,
            health: None,
            ls_compat: None,
            template_report: None,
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
        self.program_path = None;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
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
        let (mesh, dropped, unit_note) = import_mesh(path)?;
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
        if let Some(note) = unit_note {
            self.note(note);
        }
        Ok(())
    }

    /// 一次载入多节网格（rig JSON）。
    pub fn load_rig(&mut self, path: &Path) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("先载入模型（.def）")?;
        let (n, unit_notes) = model.load_rig_json(path)?;
        self.note(format!("从 {} 载入 {n} 节网格", path.display()));
        for note in unit_notes {
            self.note(note);
        }
        Ok(())
    }

    /// 恢复占位几何。
    pub fn reset_placeholder(&mut self) -> Result<(), String> {
        let model = self.model.as_mut().ok_or("先载入模型（.def）")?;
        model.reset_placeholder();
        self.note("已恢复程序生成的占位几何".to_string());
        Ok(())
    }

    /// 程序（`.ls` / `moves.json`）→ FK 轨迹 → 可回放轨迹。
    ///
    /// `.ls` 先走**进程内直读**（共享 `rgx-fmt` 解析器 + FK/IK 补角，不依赖 `rgx` 子进程；
    /// 零依赖可跑简单 J/L/C 程序）；直读子集不支持的高级特性（PR/帧表/偏移/% 速度等）
    /// 且本机有 `rgx` 时自动回退到 `rgx kin traj --out` 子进程路径。
    pub fn prepare_program(&mut self, program: &Path) -> Result<(), String> {
        let is_ls = program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("ls"));
        let mut direct_err: Option<String> = None;
        if is_ls {
            let dt_s = self.dt_ms / 1000.0;
            let direct = {
                let m = self.model.as_ref().ok_or("先载入模型（.def）")?;
                Traj::from_ls_file(program, &m.model, dt_s)
            };
            match direct {
                Ok(traj) => {
                    self.program_path = Some(program.to_path_buf());
                    self.note(format!(
                        "直读 .ls（共享 rgx-fmt 解析器，不依赖 rgx 子进程）→ FK 轨迹回放：{}",
                        program.display()
                    ));
                    return self.complete_and_adopt(traj);
                }
                Err(e) => {
                    direct_err = Some(e);
                }
            }
        }
        let (def, bin) = {
            let m = self.model.as_ref().ok_or("先载入模型（.def）")?;
            let def = m.def_path.clone().ok_or_else(|| {
                let base =
                    "该模型不是从 .def 文件来的：`rgx kin traj --model` 需要 def 路径".to_string();
                match &direct_err {
                    Some(e) => format!("{base}；进程内直读 .ls 也失败：{e}"),
                    None => base,
                }
            })?;
            (def, self.rgx_bin.clone())
        };
        let out = self.traj_path();
        let (traj, cli_log) = match Traj::via_cli(bin.as_deref(), program, &def, self.dt_ms, &out) {
            Ok(v) => v,
            Err(e) => {
                return Err(match direct_err {
                    Some(de) => format!("进程内直读 .ls 失败：{de}\n回退 rgx 子进程也失败：{e}"),
                    None => e,
                });
            }
        };
        if let Some(de) = direct_err {
            self.note(format!(
                "进程内直读 .ls 不可用（{de}）→ 已回退 rgx kin traj 子进程"
            ));
        }
        self.program_path = Some(program.to_path_buf());
        for line in cli_log.lines() {
            if !line.trim().is_empty() {
                self.note(format!("rgx: {}", line.trim()));
            }
        }
        self.complete_and_adopt(traj)
    }

    /// 一键体检：把当前点位表（含未导出的改动）写成临时 moves.json，调 `rgx check --json`。
    ///
    /// 口径与 CLI 完全同源（本函数不自己判可达/碰撞，只读 CLI 输出）。
    pub fn health_check(&mut self) -> Result<(), String> {
        let def = self
            .model
            .as_ref()
            .and_then(|m| m.def_path.clone())
            .ok_or_else(|| "先载入 .def 模型（体检需要 FK/IK）".to_string())?;
        let program = if let Some(points) = &self.points {
            let tmp = std::env::temp_dir().join("rgx-studio-health.moves.json");
            std::fs::write(&tmp, points.to_moves_json_text(1.0))
                .map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
            tmp
        } else if let Some(p) = &self.program_path {
            p.clone()
        } else {
            return Err("没有可体检的程序：先载入程序（.ls / moves.json）或内置演示".to_string());
        };
        let bin = self.rgx_bin.clone();
        let rep = match health::run_check(bin.as_deref(), &program, &def) {
            Ok(rep) => rep,
            Err(e) => {
                self.health = Some(HealthReport::error(e.clone()));
                return Err(e);
            }
        };
        self.note(format!("体检：{}", rep.verdict.label()));
        self.health = Some(rep);
        Ok(())
    }

    /// 导出点位表为 `.ls`（先写 moves.json 再调 `rgx emit ls`），成功后清 dirty，
    /// 并自动调 `rgx compat ls` 校验装载器可接受性（写进 `ls_compat` 供 UI 绿/红显示）。
    pub fn export_points_ls(&mut self, out: &Path) -> Result<String, String> {
        let rgx_bin = self.rgx_bin.clone();
        let msg = {
            let points = self
                .points
                .as_mut()
                .ok_or("没有点位表：先载入轨迹再导出 .ls")?;
            let msg = points.export_ls_via_cli(rgx_bin.as_deref(), out, 1.0)?;
            points.dirty = false;
            msg
        };
        self.note(format!("{msg} → {}", out.display()));
        let rep = match compat::check_ls_compat(rgx_bin.as_deref(), out) {
            Ok(rep) => rep,
            Err(e) => LsCompatReport::error(e),
        };
        self.note(format!(
            "rg_loadable = {}（{}）",
            rep.loadable,
            if rep.loadable { "绿" } else { "红" }
        ));
        self.ls_compat = Some(rep);
        Ok(msg)
    }

    /// 导出点位表为 moves.json，成功后清 dirty。
    pub fn export_points_moves(&mut self, out: &Path) -> Result<(), String> {
        let points = self.points.as_mut().ok_or("没有点位表：先载入轨迹再导出")?;
        points.export_moves(out, 1.0)?;
        points.dirty = false;
        self.note(format!("已写 {}", out.display()));
        Ok(())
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

    /// 载入零依赖教学场景（内置合成模型 + 内置轨迹 + 内置障碍/限位；不起 rgx 子进程）。
    pub fn load_template(&mut self, id: TeachingTemplateId) -> Result<TemplateReport, String> {
        let model = builtin_model()?;
        let traj = template_traj(id, &model.model)?;
        let report = evaluate_template(id)?;
        self.joints = vec![0.0; 6];
        self.traj = None;
        self.points = None;
        self.program_path = None;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
        self.playback.t_s = 0.0;
        self.playback.playing = false;
        self.follow_traj = false;
        for n in &model.notes {
            self.note(format!("模型：{n}"));
        }
        self.model = Some(model);
        self.complete_and_adopt(traj)?;
        self.template_report = Some(report.clone());
        for n in &report.notes {
            self.note(format!("教学场景：{n}"));
        }
        for check in &report.checks {
            self.note(format!(
                "教学场景·{}：{} — {}",
                check.name, check.status, check.detail
            ));
        }
        self.note(format!("教学场景：{}", report.summary_line()));
        Ok(report)
    }

    /// 点位编辑：设某行关节角（走 UndoStack）。
    pub fn edit_point_joints(&mut self, index: usize, joints: [f64; 6]) -> Result<bool, String> {
        let points = self.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
        points.set_row_joints(index, joints)
    }

    /// 撤销一步点位编辑（Ctrl+Z 的 headless 入口）。
    pub fn undo_point_edit(&mut self) -> bool {
        self.points.as_mut().is_some_and(|p| p.undo())
    }

    /// 重做一步点位编辑（Ctrl+Y / Ctrl+Shift+Z 的 headless 入口）。
    pub fn redo_point_edit(&mut self) -> bool {
        self.points.as_mut().is_some_and(|p| p.redo())
    }

    /// 当前点位表的快照（UI 在控件改动前后调用 `commit_point_edit` 记历史）。
    pub fn point_snapshot(&self) -> Option<PointTableSnapshot> {
        self.points.as_ref().map(|p| p.snapshot())
    }

    /// 把 `before` 快照压入撤销栈（若内容已有变化）；返回是否真的记录了改动。
    pub fn commit_point_edit(&mut self, before: PointTableSnapshot) -> bool {
        self.points.as_mut().is_some_and(|p| p.record_edit(before))
    }

    /// 导出前 `.ls` diff 行（相对载入基线；无点位表返回空）。
    pub fn export_diff_lines(&self) -> Vec<String> {
        self.points
            .as_ref()
            .map(|p| p.export_diff_lines())
            .unwrap_or_default()
    }

    /// 实时程序名规范检查（UI 每帧提示 / 导出前拦截同一判据）。
    pub fn program_name_check(&self) -> Option<ProgramNameCheck> {
        self.points
            .as_ref()
            .map(|p| validate_program_name(&p.program_name))
    }

    /// 采用建议程序名 `RGXDEMO01`（可撤销）。
    pub fn apply_program_name_suggestion(&mut self) -> bool {
        self.points
            .as_mut()
            .is_some_and(|p| p.apply_suggested_name())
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
        self.playback.playing = true;
        self.playback.looping = true;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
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

/// 从数据源路径推程序名，并归一成 FANUC 可写面合法的名字。
///
/// 规则与 `rgx-fmt::emit` 同源：ASCII 字母+数字、≤12 字符、不含下划线、必须含序号
/// （「RGXDEMO」这类纯字母名会被 `rgx emit ls` 拒绝，实测 2026-12-16）。
/// `<内置演示：J 段>` 没有合法 stem ⇒ 回落成 `RGXDEMO01`。
fn derive_program_name(source: &str) -> String {
    if source.starts_with('<') {
        return "RGXDEMO01".to_string();
    }
    let stem = Path::new(source)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut name: String = stem
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if name.is_empty() {
        return "RGXDEMO01".to_string();
    }
    if name.len() > 12 {
        name.truncate(12);
    }
    if !name.chars().any(|c| c.is_ascii_digit()) {
        if name.len() > 10 {
            name.truncate(10);
        }
        name.push_str("01");
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::TemplateVerdict;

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
    fn derive_program_name_is_fanuc_valid() {
        assert_eq!(derive_program_name("<内置演示：J 段>"), "RGXDEMO01");
        assert_eq!(derive_program_name("PROG.LS"), "PROG01");
        assert_eq!(derive_program_name("RGXDEMO04.ls"), "RGXDEMO04");
        assert_eq!(derive_program_name("FA_M1.ls"), "FAM1");
        assert_eq!(derive_program_name("abcdefghijklmnop1.ls"), "ABCDEFGHIJ01");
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

    #[test]
    fn metre_mesh_import_note_is_visible_in_studio_log() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        let stl = std::env::temp_dir().join(format!("rgx-issue89-app-{}.stl", std::process::id()));
        std::fs::write(
            &stl,
            "solid synth\nfacet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 0.4 0 0\n  vertex 0 0.5 0\n endloop\nendfacet\nendsolid synth\n",
        )
        .unwrap();
        s.import_link_mesh(1, &stl).expect("metre STL import");
        let _ = std::fs::remove_file(&stl);
        assert!(
            s.log
                .iter()
                .any(|n| n.contains("疑似米制") && n.contains("×1000")),
            "unit note must be in Studio log: {:?}",
            s.log
        );

        let rig = std::env::temp_dir().join(format!("rgx-issue89-app-{}.json", std::process::id()));
        std::fs::write(
            &rig,
            r#"{"links":[{"link_index":1,"mesh":{"triangle_soup":[[[0,0,0],[0.4,0,0],[0,0.5,0]]]}}]}"#,
        )
        .unwrap();
        s.load_rig(&rig).expect("metre rig load");
        let _ = std::fs::remove_file(&rig);
        assert!(
            s.log
                .iter()
                .filter(|n| n.contains("疑似米制") && n.contains("×1000"))
                .count()
                >= 2,
            "rig unit note must be in Studio log: {:?}",
            s.log
        );
    }

    #[test]
    fn ls_import_replays_through_fk_without_rgx_subprocess() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        // 明确把 rgx 指向不存在路径：证明 .ls 直读不依赖子进程
        s.rgx_bin = Some(PathBuf::from("/nonexistent/rgx-definitely-absent"));
        s.prepare_program(&fixtures().join("program_synth.ls"))
            .expect(".ls must import in-process");
        let traj = s.traj.as_ref().expect("traj adopted");
        assert_eq!(traj.move_count, 3);
        assert_eq!(traj.points.len(), 83, "dt=33ms → 83 帧");
        let first = traj.points.first().unwrap().tcp.unwrap();
        let last = traj.points.last().unwrap().tcp.unwrap();
        assert!((first[0] - 465.0).abs() < 1e-6 && (last[0] - 565.0).abs() < 1e-6);
        assert!(s.log.iter().any(|n| n.contains("直读 .ls")), "{:?}", s.log);
        assert!(s.points.is_some());
    }

    #[test]
    fn point_edit_undo_redo_and_export_diff_through_studio() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        let before = s.point_snapshot().unwrap();
        let orig_row = s.points.as_ref().unwrap().rows[1].clone();
        let edited_j = [11.0, 22.0, 33.0, 44.0, 55.0, 66.0];
        assert!(s.edit_point_joints(1, edited_j).unwrap());
        let edited = s.point_snapshot().unwrap();
        let diff = s.export_diff_lines().join("\n");
        assert!(
            diff.contains("- M0 J=") && diff.contains("+ M0 J="),
            "{diff}"
        );
        assert!(s.undo_point_edit());
        assert_eq!(s.points.as_ref().unwrap().rows[1], orig_row, "字段逐个还原");
        assert!(!s.commit_point_edit(before));
        assert!(s.export_diff_lines().is_empty());
        assert!(s.redo_point_edit());
        assert_eq!(s.point_snapshot().unwrap(), edited);
        assert!(s.export_diff_lines().join("\n").contains("66.000"));
    }

    #[test]
    fn program_name_hint_blocks_export_and_offers_rgxdemo01() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        for bad in ["BAD_NAME", "ABCDEFGHIJKLM1", "RGXDEMO"] {
            s.points.as_mut().unwrap().program_name = bad.to_string();
            let chk = s.program_name_check().unwrap();
            assert!(!chk.valid, "{bad}");
            assert_eq!(chk.suggestion.as_deref(), Some("RGXDEMO01"));
            assert!(chk.message().contains("RGXDEMO01"));
            let out = std::env::temp_dir().join("rgx-t5-invalid.moves.json");
            let _ = std::fs::remove_file(&out);
            assert!(
                s.export_points_moves(&out).is_err(),
                "{bad} must be blocked"
            );
            assert!(!out.exists());
        }
        s.points.as_mut().unwrap().program_name = "BAD_NAME".to_string();
        assert!(s.apply_program_name_suggestion());
        assert_eq!(s.points.as_ref().unwrap().program_name, "RGXDEMO01");
        assert!(s.program_name_check().unwrap().valid);
        let out = std::env::temp_dir().join("rgx-t5-valid.moves.json");
        s.export_points_moves(&out)
            .expect("valid name export works");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn teaching_templates_load_headlessly_with_three_state_verdicts() {
        for (id, expected) in [
            (TeachingTemplateId::SafeHandling, TemplateVerdict::Pass),
            (TeachingTemplateId::ObstacleCollision, TemplateVerdict::Fail),
            (TeachingTemplateId::OutOfLimits, TemplateVerdict::Warn),
        ] {
            let mut s = Studio::new();
            let report = s.load_template(id).expect("template loads");
            assert_eq!(report.verdict, expected, "{:?}", report);
            assert_eq!(report.verdict.is_pass(), expected == TemplateVerdict::Pass);
            assert_eq!(
                s.template_report.as_ref().map(|r| r.verdict),
                Some(expected)
            );
            assert!(
                s.traj.is_some(),
                "template must produce replayable trajectory"
            );
            assert!(s.points.is_some(), "template must produce point table");
            assert!(s.frame().is_ok(), "template model must pose via FK");
        }
    }
}
