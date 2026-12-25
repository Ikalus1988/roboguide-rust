//! 工作台状态总线：模型 + 轨迹 + 时间轴 + 点位表（**无窗口依赖**）。
//!
//! `bin/rgx-gui.rs` 只做两件事：把这个对象包成 Bevy `Resource`，再把它的结果画成图。
//! 这样「载入 / 回放 / 摆位 / 点位」每条逻辑都能在 `rgx-studio-selftest` 里无头跑一遍。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use rgx_kin::pose::Pose;

use super::compat::{self, LsCompatReport};
use super::edit::{PointTable, PointTableSnapshot, ProgramNameCheck, validate_program_name};
use super::health::{self, HealthReport};
use super::ik_live::{
    LiveIkOptions, LiveIkReport, LivePreparedModel, ObstacleModel, evaluate_live_ik_with_prepared,
};
use super::model::{StudioModel, import_mesh};
use super::ops::StudioOpCheckpoint;
use super::playback::Playback;
use super::project::{MAX_PROJECT_JSON_BYTES, StudioProjectV1};
use super::scene::{Frame, frame_of};
use super::template::{
    TEMPLATE_OBSTACLE_HALF_MM, TeachingTemplateId, TemplateReport, builtin_model,
    evaluate_template, template_obstacle_center, template_traj,
};
use super::traj::{DEFAULT_DT_MS, Traj, demo_moves, rgx_available, rgx_path};

/// 工作台状态。
pub struct Studio {
    /// 模型装载期缓存的预编译链（与 `model` 同一份 def；连续拖拽复用，不逐帧新建）。
    /// 字段声明在 `model` 前（虽自带独立 Box 模型，不依赖字段顺序，保持防御性顺序）。
    prepared: Option<LivePreparedModel>,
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
    /// 障碍模型列表（空 = 缺障碍模型 ⇒ 实时碰撞项黄灯 INCOMPLETE，绝不冒充 PASS）。
    pub obstacles: Vec<ObstacleModel>,
    /// 兼容旧工作台壳（`bin/rgx-gui.rs`，不在本次 studio 范围内）的镜像字段：
    /// 始终等于 `obstacles.first().cloned()`；新代码请用 [`Studio::obstacles`]。
    pub obstacle: Option<ObstacleModel>,
    /// 最近一次 TCP 实时快 IK 反馈（GUI 着色展示）。
    pub live_ik: Option<LiveIkReport>,
    /// 实时反馈口径（关节限位 / 奇异阈值 / 构型变化阈值）。
    pub live_options: LiveIkOptions,
    /// 采样步长（毫秒，传给 `rgx kin traj --dt`）。
    pub dt_ms: f64,
    /// 线框预算（最多画多少个三角面的边）。
    pub wire_budget: usize,
    /// 最近 N 条人读消息。
    pub log: Vec<String>,
    /// 每次换模型/轨迹 +1（窗口据此重新取景）。
    pub version: u64,
    /// 当前拖拽合并事务指向的点位下标（连续改动只压一次 Undo 快照）。
    pub(super) point_drag_open: Option<(u8, usize)>,
    /// `begin_point_drag` 后强制下一次改动开启新的撤销步。
    pub(super) point_drag_force_new: bool,
    /// 最近一次被编辑的点位下标（Undo/Redo 后把 3D 关节角同步回该行）。
    pub(super) last_edit_point: Option<usize>,
    /// 受控 `StudioOp` 事务撤销/重做栈（每次 `apply_ops` 最多压 1 条快照）。
    pub(super) op_undo_stack: Vec<StudioOpCheckpoint>,
    pub(super) op_redo_stack: Vec<StudioOpCheckpoint>,
}

impl Default for Studio {
    fn default() -> Self {
        Studio::new()
    }
}

impl Studio {
    pub fn new() -> Studio {
        Studio {
            prepared: None,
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
            obstacles: Vec::new(),
            obstacle: None,
            live_ik: None,
            live_options: LiveIkOptions::default(),
            dt_ms: DEFAULT_DT_MS,
            wire_budget: 240,
            log: Vec::new(),
            version: 0,
            point_drag_open: None,
            point_drag_force_new: false,
            last_edit_point: None,
            op_undo_stack: Vec::new(),
            op_redo_stack: Vec::new(),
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

    /// 载入 `.def`（同时把 `PreparedModel` 缓存一次，后续快 IK 热路径复用）。
    pub fn load_model(&mut self, path: &Path) -> Result<(), String> {
        let m = StudioModel::from_def(path)?;
        let prepared = LivePreparedModel::new(&m.model);
        self.joints = vec![0.0; m.model.joint_count()];
        self.traj = None;
        self.points = None;
        self.program_path = None;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
        self.obstacles.clear();
        self.obstacle = None;
        self.live_ik = None;
        self.point_drag_open = None;
        self.point_drag_force_new = false;
        self.last_edit_point = None;
        self.op_undo_stack.clear();
        self.op_redo_stack.clear();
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
        self.prepared = None;
        self.model = Some(m);
        self.prepared = Some(prepared);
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
    /// 口径与 CLI 完全同源（本函数不自己判可达/碰撞，只读 CLI 输出）。临时 moves
    /// 每次调用唯一（`create_new` 独占创建），成功/失败/提前返回都会清理该次文件。
    pub fn health_check(&mut self) -> Result<(), String> {
        self.health_check_in(&std::env::temp_dir())
    }

    /// 同 [`Studio::health_check`]，但把临时 moves 文件落在 `temp_dir`。
    ///
    /// 生产入口传系统临时目录；测试传隔离目录，便于断言清理与并发不串台。
    fn health_check_in(&mut self, temp_dir: &Path) -> Result<(), String> {
        let def = self
            .model
            .as_ref()
            .and_then(|m| m.def_path.clone())
            .ok_or_else(|| "先载入 .def 模型（体检需要 FK/IK）".to_string())?;
        let (program, _temp_guard) = if let Some(points) = &self.points {
            let text = points.to_moves_json_text(1.0);
            let tmp = write_health_temp_moves_in(temp_dir, &text)?;
            (tmp.path().to_path_buf(), Some(tmp))
        } else if let Some(p) = &self.program_path {
            (p.clone(), None)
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
        let obstacle_center = template_obstacle_center(id, &traj);
        self.joints = vec![0.0; 6];
        self.traj = None;
        self.points = None;
        self.program_path = None;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
        self.obstacles.clear();
        self.obstacle = None;
        self.live_ik = None;
        self.point_drag_open = None;
        self.point_drag_force_new = false;
        self.last_edit_point = None;
        self.op_undo_stack.clear();
        self.op_redo_stack.clear();
        self.playback.t_s = 0.0;
        self.playback.playing = false;
        self.follow_traj = false;
        for n in &model.notes {
            self.note(format!("模型：{n}"));
        }
        let prepared = LivePreparedModel::new(&model.model);
        self.prepared = None;
        self.model = Some(model);
        self.prepared = Some(prepared);
        // Wire the scene's embedded obstacle so TCP live feedback checks it instead of
        // going yellow INCOMPLETE (the template includes the same obstacle evaluated above).
        self.set_obstacle_box(obstacle_center, TEMPLATE_OBSTACLE_HALF_MM)?;
        self.complete_and_adopt(traj)?;
        self.template_report = Some(report.clone());
        self.note(format!(
            "教学场景障碍盒：中心 {obstacle_center:?} ±{TEMPLATE_OBSTACLE_HALF_MM}mm（TCP 实时碰撞检查）"
        ));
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

    /// 开始一次点位拖拽事务：下一次编辑必开新撤销步，事务内的连续改动合并成 1 步。
    pub fn begin_point_drag(&mut self) {
        self.point_drag_force_new = true;
    }

    /// 结束点位拖拽事务；之后的下一次编辑会重新压一条撤销快照。
    pub fn end_point_drag(&mut self) {
        self.point_drag_open = None;
        self.point_drag_force_new = false;
    }

    /// 把 3D 摆位同步到最近被编辑的点位（Undo/Redo 后也保持一致）。
    fn sync_joints_to_last_edit(&mut self) {
        let Some(idx) = self.last_edit_point else {
            return;
        };
        let Some(j) = self
            .points
            .as_ref()
            .and_then(|p| p.rows.get(idx))
            .map(|r| r.joints)
        else {
            return;
        };
        self.joints = j.to_vec();
        self.follow_traj = false;
    }

    /// 点位编辑：设某行关节角，并用 FK 同步回写 `tcp/tcp_wpr`（走 UndoStack/合并事务）。
    pub fn edit_point_joints(&mut self, index: usize, joints: [f64; 6]) -> Result<bool, String> {
        let pose = {
            let model = self.model.as_ref().ok_or("先载入模型（.def）")?;
            rgx_kin::fk::forward(&model.model, &joints)
                .map_err(|e| format!("FK 失败（关节角或模型未校准）：{e}"))?
                .tcp_pose()
        };
        let tcp = [pose.x, pose.y, pose.z];
        let wpr = [pose.w, pose.p, pose.r];
        let len = self
            .points
            .as_ref()
            .ok_or("没有点位表：先载入轨迹")?
            .rows
            .len();
        if index >= len {
            return Err(format!("没有第 {index} 个点位（共 {len} 行）"));
        }
        let coalesce = !self.point_drag_force_new && self.point_drag_open == Some((1, index));
        self.point_drag_force_new = false;
        let points = self.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
        let changed = if coalesce {
            let row = &points.rows[index];
            if row.joints == joints && row.tcp == tcp && row.tcp_wpr == wpr {
                false
            } else {
                points.overwrite_row_pose_without_undo(index, joints, tcp, wpr);
                true
            }
        } else {
            points.set_row_joints_pose(index, joints, tcp, wpr)?
        };
        if changed {
            self.point_drag_open = Some((1, index));
            self.last_edit_point = Some(index);
            self.joints = joints.to_vec();
            self.follow_traj = false;
            self.live_ik = None;
        }
        Ok(changed)
    }

    /// 撤销一步点位编辑（Ctrl+Z 的 headless 入口）；撤销后旧反馈作废、3D 关节角回该点。
    pub fn undo_point_edit(&mut self) -> bool {
        let changed = self.points.as_mut().is_some_and(|p| p.undo());
        if changed {
            self.point_drag_open = None;
            self.point_drag_force_new = false;
            self.live_ik = None;
            self.sync_joints_to_last_edit();
        }
        changed
    }

    /// 重做一步点位编辑（Ctrl+Y / Ctrl+Shift+Z 的 headless 入口）；重做后旧反馈作废。
    pub fn redo_point_edit(&mut self) -> bool {
        let changed = self.points.as_mut().is_some_and(|p| p.redo());
        if changed {
            self.point_drag_open = None;
            self.point_drag_force_new = false;
            self.live_ik = None;
            self.sync_joints_to_last_edit();
        }
        changed
    }

    /// 让旧兼容镜像与 `obstacles[0]` 保持一致。
    pub(super) fn sync_legacy_obstacle_mirror(&mut self) {
        self.obstacle = self.obstacles.first().cloned();
    }

    /// 设置一个轴对齐立方体障碍（替换现有障碍；教学/自测兼容入口）。
    pub fn set_obstacle_box(&mut self, center: [f64; 3], half_mm: f64) -> Result<(), String> {
        let ob = ObstacleModel::box_at(center, half_mm)?;
        self.obstacles = vec![ob];
        self.sync_legacy_obstacle_mirror();
        self.live_ik = None;
        Ok(())
    }

    /// 向多障碍列表追加一个轴对齐立方体障碍。
    pub fn add_obstacle_box(&mut self, center: [f64; 3], half_mm: f64) -> Result<(), String> {
        let ob = ObstacleModel::box_at(center, half_mm)?;
        self.obstacles.push(ob);
        self.sync_legacy_obstacle_mirror();
        self.live_ik = None;
        Ok(())
    }

    /// 向多障碍列表追加一个轴对齐圆柱体障碍。
    pub fn add_obstacle_cylinder(
        &mut self,
        center: [f64; 3],
        radius_mm: f64,
        height_mm: f64,
    ) -> Result<(), String> {
        let ob = ObstacleModel::cylinder_at(center, radius_mm, height_mm)?;
        self.obstacles.push(ob);
        self.sync_legacy_obstacle_mirror();
        self.live_ik = None;
        Ok(())
    }

    /// 用任意三角网格设置障碍模型（替换现有障碍）。
    pub fn set_obstacle_mesh(
        &mut self,
        label: impl Into<String>,
        mesh: rgx_geom::TriMesh,
    ) -> Result<(), String> {
        let ob = ObstacleModel::from_mesh(label, mesh)?;
        self.obstacles = vec![ob];
        self.sync_legacy_obstacle_mirror();
        self.live_ik = None;
        Ok(())
    }

    /// 清除全部障碍模型：之后实时碰撞项是黄灯 INCOMPLETE（不算 PASS）。
    pub fn clear_obstacles(&mut self) {
        self.obstacles.clear();
        self.obstacle = None;
        self.live_ik = None;
    }

    /// 旧接口别名：清除全部障碍模型。
    pub fn clear_obstacle(&mut self) {
        self.clear_obstacles();
    }

    /// 以指定障碍列表做一次纯实时检查（供受控 `StudioOp` 事务在提交前验证工作副本）。
    pub(crate) fn live_check_tcp_pose_against(
        &self,
        target: Pose,
        current_joints: [f64; 6],
        obstacles: &[ObstacleModel],
    ) -> Result<LiveIkReport, String> {
        let prepared = self
            .prepared
            .as_ref()
            .ok_or("模型未缓存 PreparedModel（先 load_model/load_template）")?;
        evaluate_live_ik_with_prepared(
            prepared.model(),
            prepared.prepared(),
            obstacles,
            &target,
            current_joints,
            &self.live_options,
        )
    }

    /// 纯检查：给定目标位姿与当前关节角，返回实时快 IK 反馈（不改任何状态）。
    pub fn live_check_tcp_pose(
        &self,
        target: Pose,
        current_joints: [f64; 6],
    ) -> Result<LiveIkReport, String> {
        self.live_check_tcp_pose_against(target, current_joints, &self.obstacles)
    }

    /// TCP 编辑：快 IK 选就近支并改写点位表（`tcp` / `tcp_wpr` / 可达时的 `joints`），
    /// 可达成功才写入并记 Undo；不可达/失败不改动行与 diff。连续拖拽合并为 1 步 Undo。
    pub fn edit_point_tcp(&mut self, index: usize, target: Pose) -> Result<LiveIkReport, String> {
        let report = {
            let prepared = self
                .prepared
                .as_ref()
                .ok_or("模型未缓存 PreparedModel（先 load_model/load_template）")?;
            let points = self.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
            let row = points
                .rows
                .get(index)
                .ok_or_else(|| format!("没有第 {index} 个点位（共 {} 行）", points.rows.len()))?;
            evaluate_live_ik_with_prepared(
                prepared.model(),
                prepared.prepared(),
                &self.obstacles,
                &target,
                row.joints,
                &self.live_options,
            )?
        };
        if let Some(j) = report.joints {
            let tcp = [target.x, target.y, target.z];
            let wpr = [target.w, target.p, target.r];
            let coalesce = !self.point_drag_force_new && self.point_drag_open == Some((0, index));
            self.point_drag_force_new = false;
            let points = self.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
            let changed = if coalesce {
                let row = &points.rows[index];
                if row.joints == j && row.tcp == tcp && row.tcp_wpr == wpr {
                    false
                } else {
                    points.overwrite_row_pose_without_undo(index, j, tcp, wpr);
                    true
                }
            } else {
                points.set_row_joints_pose(index, j, tcp, wpr)?
            };
            if changed {
                self.point_drag_open = Some((0, index));
                self.last_edit_point = Some(index);
                self.joints = j.to_vec();
                self.follow_traj = false;
            }
        }
        self.live_ik = Some(report.clone());
        self.note(format!("TCP 快 IK：{}", report.summary_line()));
        Ok(report)
    }

    /// 当前点位表的快照（UI 在控件改动前后调用 `commit_point_edit` 记历史）。
    pub fn point_snapshot(&self) -> Option<PointTableSnapshot> {
        self.points.as_ref().map(|p| p.snapshot())
    }

    /// 把 `before` 快照压入撤销栈（若内容已有变化）；返回是否真的记录了改动。
    pub fn commit_point_edit(&mut self, before: PointTableSnapshot) -> bool {
        let recorded = self.points.as_mut().is_some_and(|p| p.record_edit(before));
        self.point_drag_open = None;
        self.point_drag_force_new = false;
        if recorded {
            self.last_edit_point = None;
            self.live_ik = None;
        }
        recorded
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
        self.live_ik = None;
        self.point_drag_open = None;
        self.point_drag_force_new = false;
        self.last_edit_point = None;
        self.op_undo_stack.clear();
        self.op_redo_stack.clear();
        self.follow_traj = true;
        let first_joints = traj.points.first().and_then(|p| p.joints);
        if let Some(j) = first_joints {
            self.joints = j.to_vec();
        }
        self.traj = Some(traj);
        self.version += 1;
        Ok(())
    }

    /// 导出合成工程快照文本（`*.rgxproj.json` 内容，不写盘）。
    pub fn export_project_json_text(&self) -> Result<String, String> {
        StudioProjectV1::from_studio(self)?.to_json()
    }

    /// 把当前合成工程快照写入单文件 `*.rgxproj.json`（校验/序列化失败时不写盘）。
    ///
    /// 写盘走同目录唯一临时文件 + `sync_all` + 原子 `rename`：中途失败会清理临时
    /// 文件且保留旧目标；目标已存在但不是常规文件时拒绝覆盖。
    pub fn export_project_json(&self, out: &Path) -> Result<(), String> {
        let json = self.export_project_json_text()?;
        write_project_json_atomic_with(out, &json, |from, to| std::fs::rename(from, to))
    }

    /// 从 `*.rgxproj.json` 文件载入工程快照；解析/校验/还原任一步失败都保持原状态零污染。
    ///
    /// 打开后先看文件大小（上限 `MAX_PROJECT_JSON_BYTES`），超限立即报错不整读；
    /// 实际读取最多 `MAX_PROJECT_JSON_BYTES + 1` 字节，防元数据与内容竞态。
    pub fn load_project_json(&mut self, path: &Path) -> Result<(), String> {
        let file = std::fs::File::open(path)
            .map_err(|e| format!("读不到项目文件 {}：{e}", path.display()))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("读不到项目文件 {} 的大小：{e}", path.display()))?;
        let limit = MAX_PROJECT_JSON_BYTES;
        if meta.len() > limit as u64 {
            return Err(format!(
                "工程文件 {} 过大：{} 字节（上限 {limit} 字节）",
                path.display(),
                meta.len()
            ));
        }
        let mut bytes = Vec::with_capacity((meta.len() as usize).min(limit));
        let mut reader = file.take(limit as u64 + 1);
        reader
            .read_to_end(&mut bytes)
            .map_err(|e| format!("读取项目文件 {} 失败：{e}", path.display()))?;
        if bytes.len() > limit {
            return Err(format!(
                "工程文件 {} 过大：内容超过上限 {limit} 字节",
                path.display()
            ));
        }
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("项目文件 {} 不是合法 UTF-8：{e}", path.display()))?;
        self.load_project_json_text(&text)
    }

    /// 从 JSON 文本载入工程快照（事务化：全部验证/构造成功后才替换 `self`）。
    pub fn load_project_json_text(&mut self, text: &str) -> Result<(), String> {
        // 所有可失败步骤都先在工作副本上完成；失败时 `self` 一字不改。
        let project = StudioProjectV1::from_json(text)?;
        let model = builtin_model()?;
        if model.model.name != project.model_id {
            return Err(format!(
                "工程 model_id {:?} 与内置合成模型 {:?} 不一致",
                project.model_id, model.model.name
            ));
        }
        if model.model.joint_count() != 6 {
            return Err(format!(
                "内置合成模型应为 6 轴，实得 {} 轴",
                model.model.joint_count()
            ));
        }
        let obstacles = project.to_obstacles()?;
        let points = project.to_point_table()?;
        let prepared = LivePreparedModel::new(&model.model);
        let first_joints = points
            .rows
            .first()
            .map(|r| r.joints.to_vec())
            .unwrap_or_else(|| vec![0.0; 6]);
        let obstacle_count = obstacles.len();
        let point_count = points.rows.len();
        let program_name = points.program_name.clone();

        // 提交：此后不再有可失败分支。
        self.joints = first_joints;
        self.traj = None;
        self.playback = Playback::default();
        self.follow_traj = false;
        self.program_path = None;
        self.health = None;
        self.ls_compat = None;
        self.template_report = None;
        self.obstacles = obstacles;
        self.sync_legacy_obstacle_mirror();
        self.live_ik = None;
        self.points = Some(points);
        self.point_drag_open = None;
        self.point_drag_force_new = false;
        self.last_edit_point = None;
        self.op_undo_stack.clear();
        self.op_redo_stack.clear();
        self.prepared = None;
        self.model = Some(model);
        self.prepared = Some(prepared);
        self.version += 1;
        self.note(format!(
            "已载入合成工程快照：{obstacle_count} 个障碍物 / {point_count} 个点位 / 程序 {program_name}"
        ));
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

/// 体检临时 moves 文件守卫：drop 时尽力删除本次文件。
///
/// 清理失败不掩盖体检主结果（不返回错误、不替换结果）。
struct TempHealthMoves {
    path: PathBuf,
}

impl TempHealthMoves {
    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempHealthMoves {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn next_health_temp_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// 本次调用专属的体检临时 moves 路径（pid + 纳秒 + 进程内原子序号）。
fn health_temp_moves_path_in(dir: &Path) -> PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = next_health_temp_seq();
    dir.join(format!("rgx-studio-health-{pid}-{nanos}-{seq}.moves.json"))
}

/// 在 `dir` 独占创建本次体检临时 moves 文件并写入 `text`。
///
/// 同名已存在（理论上不会）则换名重试；返回的 [`TempHealthMoves`] 在离开作用域时
/// 清理该文件（含写盘失败/体检失败/提前返回）。
fn write_health_temp_moves_in(dir: &Path, text: &str) -> Result<TempHealthMoves, String> {
    for _ in 0..16 {
        let path = health_temp_moves_path_in(dir);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                let guard = TempHealthMoves { path: path.clone() };
                let write_result = file.write_all(text.as_bytes());
                drop(file);
                if let Err(e) = write_result {
                    return Err(format!("写 {} 失败：{e}", path.display()));
                }
                return Ok(guard);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "创建临时体检 moves 文件 {} 失败：{e}",
                    path.display()
                ));
            }
        }
    }
    Err(format!(
        "无法在 {} 创建唯一临时体检 moves 文件",
        dir.display()
    ))
}

/// 把已序列化的工程 JSON 原子写入目标：同目录唯一临时文件 → `write_all`/
/// `sync_all` → `rename`。`rename` 可注入（测试用）以验证替换失败时旧目标原样
/// 保留且临时文件被清理。
fn write_project_json_atomic_with(
    out: &Path,
    json: &str,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    match std::fs::symlink_metadata(out) {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(format!(
                "目标 {} 已存在但不是常规文件，拒绝覆盖",
                out.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("检查目标 {} 失败：{e}", out.display())),
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("创建目录 {} 失败：{e}", parent.display()))?;
    let base = out
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project.rgxproj.json");
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut opened = None;
    for attempt in 0..16u64 {
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = parent.join(format!(".{base}.tmp-{pid}-{nanos}-{attempt}-{seq}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => {
                opened = Some((tmp, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("创建临时文件 {} 失败：{e}", tmp.display())),
        }
    }
    let Some((tmp, mut file)) = opened else {
        return Err(format!("无法在 {} 创建唯一临时文件", parent.display()));
    };
    if let Err(e) = file.write_all(json.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写临时文件 {} 失败：{e}", tmp.display()));
    }
    if let Err(e) = file.sync_all() {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("同步临时文件 {} 失败：{e}", tmp.display()));
    }
    drop(file);
    if let Err(e) = rename(&tmp, out) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("替换目标 {} 失败：{e}", out.display()));
    }
    Ok(())
}

/// 从数据源路径推程序名，并归一成 rgx 写面可接受的名字。
///
/// 与 `rgx-fmt::emit::check_program_name` 同源：硬合法性 = 非空、首字符 ASCII 字母，
/// 其余字母/数字/下划线、长度≤36（真机证实；#276 已确认中间下划线合法）；长度≤12 与
/// 必须含数字是 opt-in 团队约定（默认已宽，仅 advisory），分类见 `ProgramNameClassification`。
/// 这里仍沿用历史净化策略（只留字母数字、去下划线、纯字母补 `01`）以保持既有归一结果；
/// 净化后若首字符不是 ASCII 字母（数字开头文件，如 `2026_weld.ls`）补合法前缀 `P`，
/// 并保证最终名字 ≤12 且含数字，避免生成的名字被同源校验拒收。
/// `<内置演示：J 段>` 没有 stem ⇒ 回落成 `RGXDEMO01`。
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
    if !name.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        // 净化只保留 ASCII 字母数字，非空且首字符非字母 ⇒ 首字符必为数字。
        // 补前缀后再统一按 ≤12 截断，保证不会因补位超长。
        name.insert(0, 'P');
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
    use crate::studio::health::HealthVerdict;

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
    fn derive_program_name_is_rgx_valid() {
        assert_eq!(derive_program_name("<内置演示：J 段>"), "RGXDEMO01");
        assert_eq!(derive_program_name("PROG.LS"), "PROG01");
        assert_eq!(derive_program_name("RGXDEMO04.ls"), "RGXDEMO04");
        assert_eq!(derive_program_name("FA_M1.ls"), "FAM1");
        assert_eq!(derive_program_name("abcdefghijklmnop1.ls"), "ABCDEFGHIJ01");
    }

    #[test]
    fn derive_program_name_fixes_digit_leading_stems_after_validation_tightening() {
        let cases = [
            ("2026_weld.ls", "P2026WELD"),
            ("01_pick.json", "P01PICK"),
            ("1234567890123.ls", "P12345678901"),
            ("_prog.ls", "PROG01"),
            ("中文.ls", "RGXDEMO01"),
            ("PUREALPHA.ls", "PUREALPHA01"),
        ];
        for (source, expected) in cases {
            let derived = derive_program_name(source);
            assert_eq!(derived, expected, "{source}");
            let check = validate_program_name(&derived);
            assert!(
                check.valid,
                "{source} -> {derived:?} 必须通过 validate_program_name：{check:?}"
            );
        }
    }

    #[test]
    fn derive_program_name_satisfies_program_name_contract() {
        let starts = ["", "0", "9", "2026_", "_", "-", "a", "Z", "中文"];
        let middles = ["", "weld", "pick_01", "A_B", "1234567890123", "中文"];
        let exts = ["", ".ls", ".json"];
        for start in starts {
            for middle in middles {
                for ext in exts {
                    let source = format!("{start}{middle}{ext}");
                    let derived = derive_program_name(&source);
                    let check = validate_program_name(&derived);
                    assert!(check.valid, "{source:?} -> {derived:?} 必须合规：{check:?}");
                    assert!(
                        derived
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphabetic()),
                        "{source:?} -> {derived:?} 首字符必须是 ASCII 字母"
                    );
                    assert!(
                        derived.chars().any(|c| c.is_ascii_digit()),
                        "{source:?} -> {derived:?} 必须含数字"
                    );
                    assert!(
                        derived.chars().count() <= 12,
                        "{source:?} -> {derived:?} 必须 ≤12 字符"
                    );
                }
            }
        }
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
        for bad in ["_BAD_NAME", "1BADNAME", "BAD NAME1"] {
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
        // 正控：中间下划线合法（KTRANS V9.40 / ROBOGUIDE `FA_CTRL`）。
        for good in ["RGXDEMO01", "R01_SWH_XX", "my_prog1"] {
            s.points.as_mut().unwrap().program_name = good.to_string();
            assert!(
                s.program_name_check().is_some_and(|c| c.valid),
                "{good} 应当合规"
            );
        }
        s.points.as_mut().unwrap().program_name = "_BAD_NAME".to_string();
        assert!(s.apply_program_name_suggestion());
        assert_eq!(s.points.as_ref().unwrap().program_name, "RGXDEMO01");
        assert!(s.program_name_check().unwrap().valid);
        let out = std::env::temp_dir().join("rgx-t5-valid.moves.json");
        s.export_points_moves(&out)
            .expect("valid name export works");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn program_name_check_exposes_hard_and_team_layers_through_studio() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        // #276 默认宽：真机名（含中间下划线/无数字/≤36）默认通过，可导出。
        for team_only in [
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
        ] {
            s.points.as_mut().unwrap().program_name = team_only.to_string();
            let chk = s.program_name_check().unwrap();
            let fmt = rgx_fmt::emit::classify_program_name(team_only);
            assert!(chk.hard_errors.is_empty(), "{team_only}: {chk:?}");
            assert!(chk.team_warnings.is_empty(), "{team_only}: {chk:?}");
            assert!(chk.valid, "{team_only} 默认应收");
            assert_eq!(chk.valid, fmt.is_valid(), "{team_only}");
            let out = std::env::temp_dir().join("rgx-t5-team-only.moves.json");
            let _ = std::fs::remove_file(&out);
            assert!(
                s.export_points_moves(&out).is_ok(),
                "{team_only} 默认应可导出"
            );
            let _ = std::fs::remove_file(&out);
        }
        // 硬错样本：hard_errors 非空 → 拦截。
        for hard_bad in ["_RGXDEMO1", "1prog", "my-prog", "RGX程序1"] {
            s.points.as_mut().unwrap().program_name = hard_bad.to_string();
            let chk = s.program_name_check().unwrap();
            assert!(!chk.hard_errors.is_empty(), "{hard_bad}: {chk:?}");
            assert!(!chk.valid, "{hard_bad}");
        }
        s.points.as_mut().unwrap().program_name = "RGXDEMO01".to_string();
        let ok = s.program_name_check().unwrap();
        assert!(ok.valid && ok.hard_errors.is_empty() && ok.team_warnings.is_empty());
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

    #[test]
    fn teaching_templates_load_wire_the_scene_obstacle_for_tcp_live_collision() {
        for id in [
            TeachingTemplateId::SafeHandling,
            TeachingTemplateId::ObstacleCollision,
            TeachingTemplateId::OutOfLimits,
        ] {
            let mut s = Studio::new();
            s.load_template(id).expect("template loads");
            let ob = s
                .obstacle
                .as_ref()
                .unwrap_or_else(|| panic!("{id:?} 必须接入内置障碍盒（不得清空成 None）"));
            assert!(ob.label().contains("box@"), "{}", ob.label());
        }

        // 碰障碍场景：中点 TCP 就是障碍盒中心 ⇒ TCP 实时检查应为红 FAIL/Hit，绝不再是黄 INCOMPLETE。
        let mut s = Studio::new();
        s.load_template(TeachingTemplateId::ObstacleCollision)
            .expect("obstacle template loads");
        let traj = s.traj.as_ref().expect("traj");
        let mid = traj.points[traj.points.len() / 2];
        let tcp = mid.tcp.expect("mid tcp");
        let wpr = mid.tcp_wpr.unwrap_or([0.0, 0.0, 0.0]);
        let joints = mid.joints.expect("mid joints");
        let target = Pose::new(tcp[0], tcp[1], tcp[2], wpr[0], wpr[1], wpr[2]);
        let rep = s.live_check_tcp_pose(target, joints).expect("live check");
        assert_eq!(rep.collision, crate::studio::CollisionState::Hit, "{rep:?}");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Fail, "{rep:?}");
        assert!(!rep.is_pass());

        // 仍可手动清除障碍：清除后明确回落到黄 INCOMPLETE（不冒充 PASS）。
        s.clear_obstacle();
        assert!(s.obstacle.is_none());
        let rep2 = s.live_check_tcp_pose(target, joints).expect("live check");
        assert_eq!(rep2.collision, crate::studio::CollisionState::MissingModel);
        assert_eq!(rep2.verdict, crate::studio::LiveIkVerdict::Incomplete);
        assert!(!rep2.is_pass());
    }

    #[test]
    fn studio_load_caches_prepared_model_and_twenty_drag_frames_construct_once() {
        use rgx_kin::fk::{prepared_model_test_counters, reset_prepared_model_test_counters};
        let mut s = Studio::new();
        reset_prepared_model_test_counters();
        s.load_model(&fixtures().join("synth6-3d.def"))
            .expect("load synth model");
        // 只装配点位表（不走 load_demo 的轨迹 complete 路径，避免轨迹补角自己的
        // PreparedModel::new 干扰「拖拽阶段」计数）；可编辑点位与真实演示同形。
        let traj = Traj::from_moves(
            None,
            &crate::studio::traj::demo_moves(),
            0.05,
            "synth-drag-test",
        )
        .expect("sample demo moves without model (no PreparedModel)");
        let table = PointTable::from_traj(&traj, "TEST01").expect("point table");
        s.joints = table.rows[0].joints.to_vec();
        s.follow_traj = false;
        s.points = Some(table);
        s.set_obstacle_box([10000.0, 10000.0, 10000.0], 10.0)
            .expect("far obstacle");
        let base = near_target(&s, 1);
        let (load_constructs, load_probe_fk) = prepared_model_test_counters();
        assert_eq!(
            load_constructs, 1,
            "Studio 装载模型只应缓存/构造一次 PreparedModel（实得 {load_constructs}）"
        );
        assert!(load_probe_fk > 0, "构造期应做 FK 探测（计数器才有牙）");

        s.begin_point_drag();
        for k in 1..=20 {
            let t = Pose::new(
                base.x + k as f64 * 0.02,
                base.y,
                base.z,
                base.w,
                base.p,
                base.r,
            );
            let rep = s
                .edit_point_tcp(1, t)
                .unwrap_or_else(|e| panic!("drag step {k}: {e}"));
            assert!(rep.joints.is_some(), "drag step {k} must stay reachable");
        }
        s.end_point_drag();
        assert_eq!(
            prepared_model_test_counters(),
            (load_constructs, load_probe_fk),
            "连续 20 帧拖拽必须复用 Studio 缓存的 PreparedModel，不得再调用 PreparedModel::new"
        );

        let cur = s.points.as_ref().unwrap().rows[1].joints;
        let rep = s
            .live_check_tcp_pose(base, cur)
            .expect("live check with cached prepared model");
        assert!(rep.fk_pos_err_mm.is_some());
        assert_eq!(
            prepared_model_test_counters(),
            (load_constructs, load_probe_fk),
            "live_check_tcp_pose 也必须复用缓存，不得新建 PreparedModel"
        );
    }

    fn live_studio_with_obstacle_far() -> Studio {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        s.set_obstacle_box([10000.0, 10000.0, 10000.0], 10.0)
            .expect("far obstacle");
        s
    }

    fn near_target(s: &Studio, index: usize) -> Pose {
        let cur = s.points.as_ref().unwrap().rows[index].joints;
        let near = [
            cur[0] + 1.0,
            cur[1] + 0.5,
            cur[2] - 0.5,
            cur[3] + 1.0,
            cur[4] + 0.5,
            cur[5] + 1.0,
        ];
        let m = s.model.as_ref().expect("model");
        rgx_kin::fk::forward(&m.model, &near)
            .expect("fk")
            .tcp_pose()
    }

    #[test]
    fn tcp_edit_reachable_green_fk_residual_undo_restores_every_field() {
        let mut s = live_studio_with_obstacle_far();
        let before = s.point_snapshot().expect("snapshot");
        let orig_row = before.rows[1].clone();
        let target = near_target(&s, 1);
        let rep = s.edit_point_tcp(1, target).expect("edit tcp");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Pass);
        assert!(rep.is_pass());
        assert!(rep.verdict.label().starts_with("绿"));
        let fk_res = rep.fk_pos_err_mm.expect("fk residual");
        assert!(fk_res < 0.1, "FK residual {fk_res}");
        let row = s.points.as_ref().unwrap().rows[1].clone();
        assert_eq!(Some(row.joints), rep.joints);
        assert_eq!(row.tcp, [target.x, target.y, target.z]);
        assert_eq!(row.tcp_wpr, [target.w, target.p, target.r]);

        assert!(s.undo_point_edit(), "undo must succeed");
        let restored = s.points.as_ref().unwrap().rows[1].clone();
        assert_eq!(restored, orig_row, "undo must restore every field");
        assert_eq!(s.point_snapshot().unwrap(), before);
        assert_eq!(restored.name, orig_row.name);
        assert_eq!(restored.move_index, orig_row.move_index);
        assert_eq!(restored.t_s, orig_row.t_s);
        assert_eq!(restored.joints, orig_row.joints);
        assert_eq!(restored.tcp, orig_row.tcp);
        assert_eq!(restored.tcp_wpr, orig_row.tcp_wpr);
        assert_eq!(restored.comment, orig_row.comment);
    }

    #[test]
    fn tcp_edit_far_point_is_red_fail_outside_shell() {
        let mut s = live_studio_with_obstacle_far();
        let far = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let rep = s.edit_point_tcp(1, far).expect("far edit");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Fail);
        assert!(!rep.is_pass());
        assert!(rep.outside_shell);
        assert!(rep.joints.is_none());
        assert!(rep.verdict.label().starts_with("红"));
        assert!(rep.summary_line().contains("球壳外"));
    }

    #[test]
    fn tcp_edit_obstacle_collision_is_red_fail() {
        let mut s = live_studio_with_obstacle_far();
        let target = near_target(&s, 1);
        s.set_obstacle_box([target.x, target.y, target.z], 40.0)
            .expect("obstacle at target");
        let rep = s.edit_point_tcp(1, target).expect("edit tcp");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Fail);
        assert!(!rep.is_pass());
        assert_eq!(rep.collision, crate::studio::CollisionState::Hit);
    }

    #[test]
    fn tcp_edit_missing_obstacle_is_yellow_incomplete_not_pass() {
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        assert!(s.obstacle.is_none());
        let target = near_target(&s, 1);
        let rep = s.edit_point_tcp(1, target).expect("edit tcp");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Incomplete);
        assert!(!rep.is_pass(), "INCOMPLETE must never pass");
        assert_eq!(rep.collision, crate::studio::CollisionState::MissingModel);
        assert!(rep.verdict.label().starts_with("黄"));
        assert!(rep.verdict.label().contains("INCOMPLETE"));
        assert!(rep.verdict.label().contains("不等于 PASS"));
    }

    #[test]
    fn release_far_point_pre_reject_single_call_ms() {
        let mut s = live_studio_with_obstacle_far();
        let far = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let rep = s.edit_point_tcp(1, far).expect("far edit");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Fail);
        assert!(!rep.is_pass());
        assert!(rep.outside_shell);
        assert!(rep.joints.is_none());
        if !cfg!(debug_assertions) {
            assert!(
                rep.elapsed_ms <= 1.0,
                "release outer-shell pre-reject took {:.3}ms (>1ms)",
                rep.elapsed_ms
            );
        }
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn release_live_ik_performance_median() {
        let mut s = live_studio_with_obstacle_far();
        let cur = s.points.as_ref().unwrap().rows[1].joints;
        let target = near_target(&s, 1);
        let mut reach: Vec<f64> = (0..7)
            .map(|_| s.live_check_tcp_pose(target, cur).unwrap().elapsed_ms)
            .collect();
        reach.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_reach = reach[reach.len() / 2];
        assert!(
            med_reach <= 2.5,
            "release reachable TCP adjust median {med_reach:.3}ms (>2.5ms)"
        );
        let far = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let mut outer: Vec<f64> = (0..7)
            .map(|_| s.live_check_tcp_pose(far, cur).unwrap().elapsed_ms)
            .collect();
        outer.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_outer = outer[outer.len() / 2];
        assert!(
            med_outer <= 1.0,
            "release outer-shell pre-reject median {med_outer:.3}ms (>1ms)"
        );
    }
    #[test]
    fn tcp_edit_unreachable_does_not_mutate_row_undo_or_export_diff() {
        let mut s = live_studio_with_obstacle_far();
        let before = s.point_snapshot().expect("snapshot");
        let orig_row = s.points.as_ref().unwrap().rows[1].clone();
        let joints_before = s.joints.clone();
        let far = Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        let rep = s.edit_point_tcp(1, far).expect("far edit");
        assert_eq!(rep.verdict, crate::studio::LiveIkVerdict::Fail);
        assert!(rep.outside_shell);
        assert!(rep.joints.is_none());
        assert_eq!(
            s.points.as_ref().unwrap().rows[1],
            orig_row,
            "不可达拖动不得改写行字段"
        );
        assert_eq!(s.point_snapshot().unwrap(), before);
        assert_eq!(
            s.points.as_ref().unwrap().undo_depth(),
            0,
            "不可达拖动不得污染撤销栈"
        );
        assert!(
            s.export_diff_lines().is_empty(),
            "不可达拖动不得进入导出 diff"
        );
        assert_eq!(s.joints, joints_before, "3D 关节角也不得跳变");
        assert_eq!(
            s.live_ik.as_ref().map(|r| r.verdict),
            Some(crate::studio::LiveIkVerdict::Fail)
        );
    }

    #[test]
    fn tcp_edit_reachable_syncs_3d_joints_and_undo_restores_them() {
        let mut s = live_studio_with_obstacle_far();
        assert!(s.follow_traj, "演示轨迹载入后默认跟随轨迹");
        let orig_joints = s.points.as_ref().unwrap().rows[1].joints;
        let target = near_target(&s, 1);
        let rep = s.edit_point_tcp(1, target).expect("edit tcp");
        let solved = rep.joints.expect("reachable solution");
        assert_eq!(s.points.as_ref().unwrap().rows[1].joints, solved);
        assert_eq!(s.joints, solved.to_vec(), "Studio 摆位关节角必须同步");
        assert!(!s.follow_traj, "拖动后必须切到手动摆位，3D 才会动");
        let frame = s.frame().expect("frame after tcp edit");
        assert_eq!(frame.joints, solved.to_vec());
        let fk = rgx_kin::fk::forward(&s.model.as_ref().unwrap().model, &solved)
            .expect("fk")
            .tcp_pose();
        assert!(
            ((frame.tcp[0] - target.x).powi(2)
                + (frame.tcp[1] - target.y).powi(2)
                + (frame.tcp[2] - target.z).powi(2))
            .sqrt()
                < 0.1,
            "3D 帧 TCP 必须落到拖动目标：{:?} vs {target:?}",
            frame.tcp
        );
        assert!((fk.w - frame.tcp_wpr[0]).abs() < 0.1);
        assert!(s.undo_point_edit(), "undo must restore tcp edit");
        assert_eq!(
            s.joints,
            orig_joints.to_vec(),
            "undo 后 3D 必须回到旧关节角"
        );
        assert!(s.export_diff_lines().is_empty());
    }

    #[test]
    fn joint_edit_fk_syncs_tcp_wpr_and_next_tcp_nudge_uses_fresh_pose() {
        let mut s = live_studio_with_obstacle_far();
        let orig = s.points.as_ref().unwrap().rows[1].joints;
        let edited = [
            orig[0] + 1.0,
            orig[1] + 0.5,
            orig[2] - 0.5,
            orig[3] + 1.0,
            orig[4] + 0.5,
            orig[5] + 1.0,
        ];
        let fk = rgx_kin::fk::forward(&s.model.as_ref().unwrap().model, &edited)
            .expect("fk")
            .tcp_pose();
        assert!(s.edit_point_joints(1, edited).unwrap());
        let row = s.points.as_ref().unwrap().rows[1].clone();
        assert_eq!(row.joints, edited);
        assert_eq!(row.tcp, [fk.x, fk.y, fk.z], "滑杆改关节必须回写 TCP");
        assert_eq!(
            row.tcp_wpr,
            [fk.w, fk.p, fk.r],
            "滑杆改关节必须回写 tcp_wpr"
        );
        assert_eq!(s.joints, edited.to_vec());
        assert!(!s.follow_traj);

        // 紧接着微调 TCP X +1mm：必须用新 tcp_wpr 求解，残差小且构型不能大跳
        let target = Pose::new(
            row.tcp[0] + 1.0,
            row.tcp[1],
            row.tcp[2],
            row.tcp_wpr[0],
            row.tcp_wpr[1],
            row.tcp_wpr[2],
        );
        let rep = s.edit_point_tcp(1, target).expect("nudge tcp");
        let solved = rep.joints.expect("1mm nudge must be reachable");
        assert!(
            rep.fk_pos_err_mm.unwrap_or(f64::INFINITY) < 0.1,
            "nudge FK residual {:?}",
            rep.fk_pos_err_mm
        );
        let max_delta = edited
            .iter()
            .zip(solved.iter())
            .map(|(a, b)| {
                let mut d = (a - b).rem_euclid(360.0);
                if d > 180.0 {
                    d = 360.0 - d;
                }
                d
            })
            .fold(0.0f64, f64::max);
        assert!(
            max_delta < 5.0,
            "1mm TCP nudge must not jump joints: {max_delta}°"
        );
        let row2 = s.points.as_ref().unwrap().rows[1].clone();
        assert_eq!(row2.tcp, [target.x, target.y, target.z]);
        assert_eq!(row2.tcp_wpr, [target.w, target.p, target.r]);
        assert!(s.undo_point_edit());
        assert!(s.undo_point_edit());
        assert_eq!(s.points.as_ref().unwrap().rows[1].joints, orig);
    }

    #[test]
    fn linear_tcp_drag_coalesces_to_single_undo_and_keeps_final_value() {
        let mut s = live_studio_with_obstacle_far();
        let orig_snapshot = s.point_snapshot().unwrap();
        let orig_row = s.points.as_ref().unwrap().rows[1].clone();
        let base = near_target(&s, 1);
        s.begin_point_drag();
        let mut last = base;
        let mut last_joints = None;
        for k in 1..=120 {
            // 60Hz × 2s 的线性拖动：每帧 +0.02mm X
            let t = Pose::new(
                base.x + k as f64 * 0.02,
                base.y,
                base.z,
                base.w,
                base.p,
                base.r,
            );
            let rep = s
                .edit_point_tcp(1, t)
                .unwrap_or_else(|e| panic!("drag step {k}: {e}"));
            assert!(
                rep.joints.is_some(),
                "drag step {k} unexpectedly unreachable: {}",
                rep.summary_line()
            );
            last = t;
            last_joints = rep.joints;
        }
        s.end_point_drag();
        assert_eq!(
            s.points.as_ref().unwrap().undo_depth(),
            1,
            "120 帧拖拽必须合并成 1 步 Undo"
        );
        let final_row = s.points.as_ref().unwrap().rows[1].clone();
        assert_eq!(final_row.tcp, [last.x, last.y, last.z], "必须保留最终值");
        assert_eq!(final_row.tcp_wpr, [last.w, last.p, last.r]);
        assert_eq!(Some(final_row.joints), last_joints);
        assert_eq!(s.joints, final_row.joints.to_vec());

        assert!(s.undo_point_edit(), "一步撤销回到拖动前");
        assert_eq!(s.points.as_ref().unwrap().rows[1], orig_row);
        assert_eq!(s.point_snapshot().unwrap(), orig_snapshot);
        assert!(s.export_diff_lines().is_empty());
        assert_eq!(s.joints, orig_row.joints.to_vec());

        assert!(s.redo_point_edit(), "重做恢复最终值");
        assert_eq!(s.points.as_ref().unwrap().rows[1], final_row);
    }

    fn temp_dir_159(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rgx-issue159-app-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn tmp_residue(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("read temp dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp-"))
            .collect()
    }

    fn project_ready_studio() -> Studio {
        let mut s = Studio::new();
        s.load_template(TeachingTemplateId::SafeHandling)
            .expect("template studio");
        s
    }

    #[test]
    fn project_json_export_is_atomic_and_roundtrips() {
        let dir = temp_dir_159("atomic-ok");
        let target = dir.join("project.rgxproj.json");
        let src = project_ready_studio();
        let expected = src.export_project_json_text().expect("export text");
        src.export_project_json(&target).expect("atomic export");
        assert!(
            std::fs::symlink_metadata(&target)
                .expect("target metadata")
                .file_type()
                .is_file()
        );
        let written =
            String::from_utf8(std::fs::read(&target).expect("read target")).expect("utf8 target");
        assert_eq!(
            written, expected,
            "写出文本必须与 export_project_json_text 一致"
        );
        assert!(
            tmp_residue(&dir).is_empty(),
            "成功写盘后不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );

        let mut loaded = Studio::new();
        loaded
            .load_project_json(&target)
            .expect("load written project");
        let reexport_text = loaded.export_project_json_text().expect("re-export text");
        let original = StudioProjectV1::from_json(&expected).expect("parse original");
        let reparsed = StudioProjectV1::from_json(&reexport_text).expect("parse re-export");
        assert!(
            reparsed.is_approx_equal(&original),
            "载入后再次导出往返一致（浮点 ±1ulp 容差）"
        );
        let roundtrip = StudioProjectV1::from_studio(&loaded).expect("project from loaded");
        assert!(roundtrip.is_approx_equal(&original));
        assert_eq!(roundtrip.program_name, original.program_name);
        assert_eq!(roundtrip.obstacles.len(), original.obstacles.len());
        assert_eq!(roundtrip.points.len(), original.points.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_json_export_failure_keeps_old_target_and_cleans_temp() {
        let dir = temp_dir_159("atomic-fail");
        let target = dir.join("project.rgxproj.json");
        let old = b"OLD PROJECT BYTES\n";
        std::fs::write(&target, old).expect("seed old target");

        // 序列化/校验失败：早于任何写盘，旧目标字节不变。
        let mut invalid = project_ready_studio();
        invalid.points.as_mut().unwrap().program_name = "_BAD_NAME".to_string();
        assert!(invalid.export_project_json_text().is_err());
        assert!(invalid.export_project_json(&target).is_err());
        assert_eq!(std::fs::read(&target).expect("read old target"), old);
        assert!(
            tmp_residue(&dir).is_empty(),
            "失败后不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );

        // 目标已存在且是目录：明确报错、目录原样、不残留临时文件。
        let dir_target = dir.join("as-dir.rgxproj.json");
        std::fs::create_dir(&dir_target).expect("create directory target");
        let valid = project_ready_studio();
        let err = valid
            .export_project_json(&dir_target)
            .expect_err("directory target must fail");
        assert!(
            err.contains("常规文件") || err.contains("目录"),
            "目录目标错误要明确：{err}"
        );
        assert!(dir_target.is_dir());
        assert!(std::fs::read_dir(&dir_target).unwrap().next().is_none());
        assert!(
            tmp_residue(&dir).is_empty(),
            "目录目标不得产生临时文件：{:?}",
            tmp_residue(&dir)
        );

        // 注入 rename 失败：旧目标保持原字节、临时文件清理。
        let json = valid.export_project_json_text().expect("valid json");
        let err = write_project_json_atomic_with(&target, &json, |_, _| {
            Err(std::io::Error::other("injected rename failure"))
        })
        .expect_err("injected rename failure");
        assert!(err.contains("替换目标"), "{err}");
        assert_eq!(std::fs::read(&target).expect("read old target"), old);
        assert!(
            tmp_residue(&dir).is_empty(),
            "rename 失败后不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_json_load_rejects_oversize_bad_inputs_and_keeps_state() {
        use crate::studio::StudioOp;
        let dir = temp_dir_159("bounded-load");
        let mut s = project_ready_studio();
        s.apply_ops(&[StudioOp::AddBoxObstacle {
            center: [10000.0, 10000.0, 10000.0],
            half_mm: 10.0,
        }])
        .expect("seed undo stack");
        assert_eq!(s.op_undo_depth(), 1);
        let before_text = s.export_project_json_text().expect("before text");
        let before_log = s.log.clone();
        let before_version = s.version;
        let before_undo = s.op_undo_depth();
        let before_redo = s.op_redo_depth();

        let big = dir.join("too-big.rgxproj.json");
        std::fs::write(&big, vec![b' '; MAX_PROJECT_JSON_BYTES + 1]).expect("write big");
        let err = s.load_project_json(&big).expect_err("oversize must fail");
        assert!(
            err.contains("过大") && err.contains("上限"),
            "超限错误必须含过大/上限语义：{err}"
        );
        assert!(!err.contains("解析失败"), "不应落到泛化解析错误：{err}");
        assert_eq!(s.export_project_json_text().unwrap(), before_text);
        assert_eq!(s.log, before_log, "失败载入不得写日志");
        assert_eq!(s.version, before_version, "失败载入不得改 version");
        assert_eq!(s.op_undo_depth(), before_undo);
        assert_eq!(s.op_redo_depth(), before_redo);

        let bad = dir.join("bad.rgxproj.json");
        std::fs::write(&bad, "{not valid json").unwrap();
        assert!(s.load_project_json(&bad).is_err());
        assert_eq!(s.export_project_json_text().unwrap(), before_text);
        assert_eq!(s.log, before_log);

        let future = dir.join("future.rgxproj.json");
        let future_text = before_text.replacen("\"schema_version\": 1", "\"schema_version\": 2", 1);
        assert_ne!(future_text, before_text);
        std::fs::write(&future, &future_text).unwrap();
        let err = s.load_project_json(&future).expect_err("future version");
        assert!(err.contains("schema_version"), "{err}");
        assert_eq!(s.export_project_json_text().unwrap(), before_text);
        assert_eq!(s.log, before_log);
        assert_eq!(s.op_undo_depth(), before_undo);

        let bad_utf8 = dir.join("bad-utf8.rgxproj.json");
        std::fs::write(&bad_utf8, [0xff, 0xfe, 0xfd, 0x00]).unwrap();
        let err = s.load_project_json(&bad_utf8).expect_err("bad utf8");
        assert!(err.contains("UTF-8"), "{err}");
        assert_eq!(s.export_project_json_text().unwrap(), before_text);
        assert_eq!(s.log, before_log);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_json_load_accepts_exact_limit_and_rejects_one_byte_over() {
        let dir = temp_dir_159("exact-limit");
        let src = project_ready_studio();
        let base = src.export_project_json_text().expect("base json");
        assert!(base.len() < MAX_PROJECT_JSON_BYTES);
        let at_limit = format!("{base}{}", " ".repeat(MAX_PROJECT_JSON_BYTES - base.len()));
        assert_eq!(at_limit.len(), MAX_PROJECT_JSON_BYTES);

        let ok_path = dir.join("at-limit.rgxproj.json");
        std::fs::write(&ok_path, &at_limit).unwrap();
        let mut loaded = Studio::new();
        loaded
            .load_project_json(&ok_path)
            .expect("正好等于上限的工程仍应载入");
        let expected = StudioProjectV1::from_studio(&src).unwrap();
        let got = StudioProjectV1::from_studio(&loaded).unwrap();
        assert!(got.is_approx_equal(&expected));

        let over_path = dir.join("one-over.rgxproj.json");
        std::fs::write(&over_path, format!("{at_limit} ")).unwrap();
        let mut untouched = project_ready_studio();
        let before = untouched.export_project_json_text().unwrap();
        let err = untouched
            .load_project_json(&over_path)
            .expect_err("上限+1 字节必须拒绝");
        assert!(
            err.contains("过大") && err.contains("上限"),
            "边界超一字节错误含过大/上限：{err}"
        );
        assert_eq!(untouched.export_project_json_text().unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir_170(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rgx-issue170-app-{tag}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn dir_entries_170(dir: &Path) -> Vec<String> {
        let mut entries: Vec<String> = std::fs::read_dir(dir)
            .expect("read temp dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        entries
    }

    struct FakeHealthRgx {
        script: PathBuf,
        content_capture: PathBuf,
        path_capture: PathBuf,
    }

    /// 写一个可控假 rgx：把 `check <program>` 的 program 内容/路径落盘，再输出 PASS JSON。
    fn fake_health_rgx(dir: &Path, delay: bool) -> FakeHealthRgx {
        let content_capture = dir.join("captured-content.txt");
        let path_capture = dir.join("captured-path.txt");
        #[cfg(windows)]
        {
            let script = dir.join("fake-rgx.cmd");
            let mut body = String::from("@echo off\r\nsetlocal\r\nset \"RGX_PROGRAM=%~2\"\r\n");
            if delay {
                body.push_str("ping -n 2 127.0.0.1 >nul\r\n");
            }
            body.push_str(&format!(
                "type \"%RGX_PROGRAM%\" > \"{}\"\r\n",
                content_capture.display()
            ));
            body.push_str(&format!("echo %~2 > \"{}\"\r\n", path_capture.display()));
            body.push_str("echo {\"verdict\":\"PASS\",\"model\":\"M\",\"program\":\"P\"}\r\n");
            std::fs::write(&script, body).expect("write fake rgx cmd");
            FakeHealthRgx {
                script,
                content_capture,
                path_capture,
            }
        }
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = dir.join("fake-rgx");
            let shq = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
            let mut body = String::from("#!/bin/sh\n");
            if delay {
                body.push_str("sleep 0.2\n");
            }
            body.push_str(&format!("cat \"$2\" > {}\n", shq(&content_capture)));
            body.push_str(&format!("printf '%s\\n' \"$2\" > {}\n", shq(&path_capture)));
            body.push_str(
                "printf '%s\\n' '{\"verdict\":\"PASS\",\"model\":\"M\",\"program\":\"P\"}'\n",
            );
            std::fs::write(&script, body).expect("write fake rgx script");
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
                .expect("chmod fake rgx script");
            FakeHealthRgx {
                script,
                content_capture,
                path_capture,
            }
        }
    }

    #[test]
    fn health_temp_moves_paths_are_unique_per_call_and_across_threads() {
        let base = std::env::temp_dir();
        let a = health_temp_moves_path_in(&base);
        let b = health_temp_moves_path_in(&base);
        assert_ne!(a, b, "连续两次必须给出不同路径");

        let handles: Vec<_> = (0..8)
            .map(|_| {
                let base = base.clone();
                std::thread::spawn(move || health_temp_moves_path_in(&base))
            })
            .collect();
        let mut all = vec![a, b];
        for h in handles {
            all.push(h.join().expect("线程必须正常结束"));
        }
        let mut uniq = all.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), all.len(), "并发调用不得共享同一路径：{all:?}");
        for p in &all {
            assert_eq!(
                p.parent(),
                Some(std::env::temp_dir().as_path()),
                "体检临时文件必须落在系统临时目录：{}",
                p.display()
            );
            let name = p.file_name().expect("文件名").to_string_lossy().to_string();
            assert!(name.starts_with("rgx-studio-health"), "{name}");
            assert!(name.ends_with(".moves.json"), "{name}");
        }
    }

    #[test]
    fn health_temp_moves_file_is_created_exclusively_and_written() {
        let dir = temp_dir_170("reserve");
        let a = write_health_temp_moves_in(&dir, "AAA").expect("first temp movs");
        let b = write_health_temp_moves_in(&dir, "BBB").expect("second temp movs");
        assert_ne!(a.path(), b.path(), "两次写入必须使用不同临时文件");
        assert_eq!(std::fs::read_to_string(a.path()).unwrap(), "AAA");
        assert_eq!(std::fs::read_to_string(b.path()).unwrap(), "BBB");
        drop(a);
        drop(b);
        assert!(dir_entries_170(&dir).is_empty(), "守卫 drop 后必须清理");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn health_check_missing_rgx_returns_err_and_cleans_temp_moves() {
        let dir = temp_dir_170("missing-rgx");
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        s.points.as_mut().unwrap().program_name = "HEALTHFAIL01".to_string();
        s.rgx_bin = Some(PathBuf::from("/nonexistent/rgx-definitely-absent"));
        assert!(s.health.is_none());

        let err = s.health_check_in(&dir).expect_err("不存在 rgx 必须失败");
        assert!(err.contains("调不起 rgx"), "{err}");
        assert!(
            dir_entries_170(&dir).is_empty(),
            "失败路径必须清理本次临时 moves：{:?}",
            dir_entries_170(&dir)
        );
        let rep = s.health.as_ref().expect("失败也要写 error HealthReport");
        assert_eq!(rep.verdict, HealthVerdict::Error);
        assert_eq!(rep.error.as_deref(), Some(err.as_str()));
        assert!(
            !s.log.iter().any(|n| n.contains("体检：")),
            "失败不得写成功日志: {:?}",
            s.log
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn health_check_success_writes_own_moves_and_cleans_temp() {
        let moves_dir = temp_dir_170("success-moves");
        let fake_dir = temp_dir_170("success-rgx");
        let user_dir = temp_dir_170("success-user");
        let user_file = user_dir.join("sentinel.moves.json");
        let user_bytes = b"USER SENTINEL MUST NOT BE TOUCHED\n";
        std::fs::write(&user_file, user_bytes).unwrap();
        let fake = fake_health_rgx(&fake_dir, false);

        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        s.load_demo().unwrap();
        s.points.as_mut().unwrap().program_name = "HEALTHOK01".to_string();
        s.program_path = Some(user_file.clone());
        let expected = s.points.as_ref().unwrap().to_moves_json_text(1.0);
        s.rgx_bin = Some(fake.script.clone());

        s.health_check_in(&moves_dir).expect("假 rgx PASS 应成功");
        let rep = s.health.as_ref().expect("健康报告写入");
        assert_eq!(rep.verdict, HealthVerdict::Pass);
        assert!(rep.error.is_none());
        assert!(
            s.last_note().contains("体检：绿 · PASS"),
            "{}",
            s.last_note()
        );

        assert_eq!(
            std::fs::read_to_string(&fake.content_capture).expect("capture content"),
            expected,
            "假 rgx 读到的 moves 必须是本次点位表文本"
        );
        let used = std::fs::read_to_string(&fake.path_capture).expect("capture path");
        let used = Path::new(used.trim());
        assert_eq!(
            used.parent(),
            Some(moves_dir.as_path()),
            "临时 moves 必须落在本次传入临时目录：{}",
            used.display()
        );
        let name = used
            .file_name()
            .expect("文件名")
            .to_string_lossy()
            .to_string();
        assert!(name.starts_with("rgx-studio-health"), "{name}");
        assert!(name.ends_with(".moves.json"), "{name}");
        assert!(
            !used.exists(),
            "成功路径也必须清理临时 moves：{}",
            used.display()
        );
        assert!(
            dir_entries_170(&moves_dir).is_empty(),
            "成功路径临时目录不得残留：{:?}",
            dir_entries_170(&moves_dir)
        );
        assert_eq!(
            std::fs::read(&user_file).unwrap(),
            user_bytes,
            "点位表非空时不得读取/改写/删除 program_path 用户文件"
        );
        let _ = std::fs::remove_dir_all(&user_dir);
        let _ = std::fs::remove_dir_all(&fake_dir);
        let _ = std::fs::remove_dir_all(&moves_dir);
    }

    #[test]
    fn health_check_without_program_returns_before_creating_temp() {
        let dir = temp_dir_170("early-return");
        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        assert!(s.points.is_none());
        assert!(s.program_path.is_none());
        let log_before = s.log.clone();

        let err = s.health_check_in(&dir).expect_err("没有程序必须提前失败");
        assert!(err.contains("没有可体检的程序"), "{err}");
        assert!(
            dir_entries_170(&dir).is_empty(),
            "提前返回不得创建临时 moves：{:?}",
            dir_entries_170(&dir)
        );
        assert!(s.health.is_none(), "提前返回不改 health 语义");
        assert_eq!(s.log, log_before, "提前返回不得写日志");
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct ConcurrentHealthOutcome {
        tag: &'static str,
        result: Result<(), String>,
        expected: String,
        content: std::io::Result<String>,
        used_path: std::io::Result<String>,
        fake_dir: PathBuf,
    }

    #[test]
    fn two_studios_health_check_concurrently_use_their_own_moves() {
        let moves_dir = temp_dir_170("concurrent-moves");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let mut handles = Vec::new();
        for tag in ["A", "B"] {
            let moves_dir = moves_dir.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let fake_dir = temp_dir_170(&format!("concurrent-rgx-{tag}"));
                let fake = fake_health_rgx(&fake_dir, true);
                let mut s = Studio::new();
                s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
                s.load_demo().unwrap();
                let points = s.points.as_mut().unwrap();
                points.program_name =
                    if tag == "A" { "HEALTHA01" } else { "HEALTHB02" }.to_string();
                let expected = points.to_moves_json_text(1.0);
                s.rgx_bin = Some(fake.script.clone());
                barrier.wait();
                let result = s.health_check_in(&moves_dir);
                let content = std::fs::read_to_string(&fake.content_capture);
                let used_path = std::fs::read_to_string(&fake.path_capture);
                ConcurrentHealthOutcome {
                    tag,
                    result,
                    expected,
                    content,
                    used_path,
                    fake_dir,
                }
            }));
        }

        let mut expected_texts = Vec::new();
        let mut used_temp_paths = Vec::new();
        for h in handles {
            let out = h.join().expect("线程必须正常结束");
            out.result
                .unwrap_or_else(|e| panic!("Studio {} 体检失败：{e}", out.tag));
            assert_eq!(
                out.content.expect("capture content"),
                out.expected,
                "Studio {} 必须读到自己点位表的 moves",
                out.tag
            );
            let used = out.used_path.expect("capture path");
            let used = used.trim().to_string();
            let name = Path::new(&used)
                .file_name()
                .expect("文件名")
                .to_string_lossy()
                .to_string();
            assert!(name.starts_with("rgx-studio-health"), "{name}");
            used_temp_paths.push(used);
            expected_texts.push(out.expected);
            let _ = std::fs::remove_dir_all(&out.fake_dir);
        }
        assert_eq!(expected_texts.len(), 2, "两个 Studio 必须各自产出 moves");
        assert_ne!(
            expected_texts[0], expected_texts[1],
            "两个点位表内容必须可区分"
        );
        assert_ne!(
            used_temp_paths[0], used_temp_paths[1],
            "并发调用不得共用临时 moves 路径：{used_temp_paths:?}"
        );
        assert!(
            dir_entries_170(&moves_dir).is_empty(),
            "并发体检后两个临时文件都必须清理：{:?}",
            dir_entries_170(&moves_dir)
        );
        let _ = std::fs::remove_dir_all(&moves_dir);
    }

    #[test]
    fn health_check_without_points_uses_program_path_and_preserves_user_file() {
        let moves_dir = temp_dir_170("program-path-moves");
        let fake_dir = temp_dir_170("program-path-rgx");
        let user_dir = temp_dir_170("program-path-user");
        let user_file = user_dir.join("user-program.moves.json");
        let user_bytes = b"{\"program\":\"USER01\",\"moves\":[]}\n";
        std::fs::write(&user_file, user_bytes).unwrap();
        let fake = fake_health_rgx(&fake_dir, false);

        let mut s = Studio::new();
        s.load_model(&fixtures().join("synth6-3d.def")).unwrap();
        assert!(s.points.is_none());
        s.program_path = Some(user_file.clone());
        s.rgx_bin = Some(fake.script.clone());

        s.health_check_in(&moves_dir)
            .expect("program_path 分支应直接体检用户文件");
        assert_eq!(
            std::fs::read(&user_file).unwrap(),
            user_bytes,
            "用户 program_path 文件必须原样保留"
        );
        assert!(
            dir_entries_170(&moves_dir).is_empty(),
            "program_path 分支不得创建临时 moves：{:?}",
            dir_entries_170(&moves_dir)
        );
        let used = std::fs::read_to_string(&fake.path_capture).expect("capture path");
        assert_eq!(
            Path::new(used.trim()),
            user_file.as_path(),
            "应直接把用户文件路径传给 rgx check"
        );
        assert_eq!(
            std::fs::read(&fake.content_capture).unwrap(),
            user_bytes,
            "假 rgx 应读到用户文件原字节"
        );
        assert!(
            s.health
                .as_ref()
                .is_some_and(|r| r.verdict == HealthVerdict::Pass)
        );

        // 失败路径同样不得创建/删除用户文件。
        s.rgx_bin = Some(PathBuf::from("/nonexistent/rgx-definitely-absent"));
        let err = s
            .health_check_in(&moves_dir)
            .expect_err("不存在 rgx 必须失败");
        assert!(err.contains("调不起 rgx"), "{err}");
        assert_eq!(std::fs::read(&user_file).unwrap(), user_bytes);
        assert!(
            dir_entries_170(&moves_dir).is_empty(),
            "失败时也不得创建临时 moves：{:?}",
            dir_entries_170(&moves_dir)
        );
        let _ = std::fs::remove_dir_all(&user_dir);
        let _ = std::fs::remove_dir_all(&fake_dir);
        let _ = std::fs::remove_dir_all(&moves_dir);
    }
}
