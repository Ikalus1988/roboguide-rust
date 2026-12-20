//! 受控 `StudioOp` 事务补丁：有限原子操作 + 严格校验 + 单事务撤销。
//!
//! 口径：
//! - 每个操作都是结构化数据（不是机器人程序文本），所有数值做 `is_finite` 与
//!   坐标/尺寸/数量上界校验；非法输入在任何状态修改前就被拒绝。
//! - [`Studio::apply_ops`] 把整批操作作用在**工作副本**上；任一步失败直接丢弃工作副本，
//!   `Studio` 状态/撤销栈/导出 diff 零污染；成功时整批只压 **1 条**事务快照到
//!   Studio 事务撤销栈（`op_undo_stack`），一次 `undo_ops` 完整回滚障碍物与点位表。
//! - 碰撞/IK 判定继续 100% 走 `rgx-geom` / `rgx-kin`（`evaluate_live_ik_with_prepared`），
//!   本模块不另写运动学/碰撞/后处理。

use std::collections::HashSet;

use rgx_kin::pose::Pose;

use super::app::Studio;
use super::edit::{MAX_POINTS, PointRow, PointTable, TOOL_DOWN_WPR, validate_point_name};
use super::ik_live::{LiveIkReport, ObstacleModel};

/// 单次 `apply_ops` 最多包含的操作数。
pub const MAX_OPS_PER_TRANSACTION: usize = 64;
/// 场景内障碍物数量上限。
pub const MAX_OBSTACLES: usize = 16;
/// 坐标绝对上界（mm）——防止超大值污染场景/数值计算。
pub const MAX_COORD_MM: f64 = 20_000.0;
/// 障碍物尺寸上界（mm）。
pub const MAX_OBSTACLE_DIM_MM: f64 = 5_000.0;
/// 快捷轨迹矩形边长上界（mm）。
pub const MAX_PATH_DIM_MM: f64 = 5_000.0;
/// 位姿角绝对上界（度）。
pub const MAX_ANGLE_DEG: f64 = 3_600.0;
/// 事务撤销栈深度上限。
pub const MAX_OP_UNDO_DEPTH: usize = 100;
/// 圆形路径最少采样点数（3 点成圆）。
pub const MIN_CIRCLE_POINTS: usize = 3;
/// 圆形路径最多采样点数（防炸点位表/数值循环）。
pub const MAX_CIRCLE_POINTS: usize = 64;

/// 受控工作台原子操作（供人类快捷指令/未来 `rgx mcp` 共用）。
#[derive(Debug, Clone, PartialEq)]
pub enum StudioOp {
    /// 追加一个轴对齐立方体障碍（中心 mm + 半边长 mm）。
    AddBoxObstacle { center: [f64; 3], half_mm: f64 },
    /// 追加一个沿 Z 轴的圆柱体障碍（中心 mm + 半径/高度 mm）。
    AddCylinderObstacle {
        center: [f64; 3],
        radius_mm: f64,
        height_mm: f64,
    },
    /// 清空全部障碍物。
    ClearObstacles,
    /// 用实时快 IK 把一个点位移到目标位姿；不可达则整批失败。
    MoveTcp { point_index: usize, target: Pose },
    /// 把指定点位的姿态设为「工具朝下」预设（位置不变，IK 重解关节）。
    ToolDown { point_index: usize },
    /// 把当前 TCP 示教成新点位（`insert_at=None` 追加到末尾，否则插到指定下标前）。
    TeachCurrentTcp {
        name: String,
        insert_at: Option<usize>,
    },
    /// 在 XY 平面生成闭合矩形轨迹点位（4 角 + 回到起点，共 5 点，工具朝下）。
    GenRectPath {
        center: [f64; 3],
        width_mm: f64,
        height_mm: f64,
    },
    /// 重命名一个点位。
    RenamePoint { point_index: usize, name: String },
    /// 删除一个点位（越界/删到空表则整批失败回滚）。
    DeletePoint { point_index: usize },
    /// 在 XY 平面沿圆采样生成闭合圆弧点位（`points` 个等分采样 + 回到起点，工具朝下）。
    GenCirclePath {
        center: [f64; 3],
        radius_mm: f64,
        points: usize,
    },
    /// 载入纯合成「箱体 + 托盘 + 6 点位」取放搬运演示（真实 IK + 碰撞判定）。
    LoadPickPlaceDemo,
}

impl StudioOp {
    /// 操作名（错误信息/日志用）。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::AddBoxObstacle { .. } => "AddBoxObstacle",
            Self::AddCylinderObstacle { .. } => "AddCylinderObstacle",
            Self::ClearObstacles => "ClearObstacles",
            Self::MoveTcp { .. } => "MoveTcp",
            Self::ToolDown { .. } => "ToolDown",
            Self::TeachCurrentTcp { .. } => "TeachCurrentTcp",
            Self::GenRectPath { .. } => "GenRectPath",
            Self::RenamePoint { .. } => "RenamePoint",
            Self::DeletePoint { .. } => "DeletePoint",
            Self::GenCirclePath { .. } => "GenCirclePath",
            Self::LoadPickPlaceDemo => "LoadPickPlaceDemo",
        }
    }

    /// 静态校验（不依赖当前 Studio 状态）：有限数 + 尺寸/角度/名字上界。
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::AddBoxObstacle { center, half_mm } => {
                validate_center("AddBoxObstacle", *center)?;
                validate_positive_dim("AddBoxObstacle.half_mm", *half_mm, MAX_OBSTACLE_DIM_MM)
            }
            Self::AddCylinderObstacle {
                center,
                radius_mm,
                height_mm,
            } => {
                validate_center("AddCylinderObstacle", *center)?;
                validate_positive_dim(
                    "AddCylinderObstacle.radius_mm",
                    *radius_mm,
                    MAX_OBSTACLE_DIM_MM,
                )?;
                validate_positive_dim(
                    "AddCylinderObstacle.height_mm",
                    *height_mm,
                    MAX_OBSTACLE_DIM_MM,
                )
            }
            Self::ClearObstacles => Ok(()),
            Self::MoveTcp { target, .. } => validate_pose("MoveTcp.target", *target),
            Self::ToolDown { .. } => Ok(()),
            Self::TeachCurrentTcp { name, .. } => validate_name(name),
            Self::GenRectPath {
                center,
                width_mm,
                height_mm,
            } => {
                validate_center("GenRectPath", *center)?;
                validate_positive_dim("GenRectPath.width_mm", *width_mm, MAX_PATH_DIM_MM)?;
                validate_positive_dim("GenRectPath.height_mm", *height_mm, MAX_PATH_DIM_MM)
            }
            Self::RenamePoint { name, .. } => validate_name(name),
            Self::DeletePoint { .. } | Self::LoadPickPlaceDemo => Ok(()),
            Self::GenCirclePath {
                center,
                radius_mm,
                points,
            } => {
                validate_center("GenCirclePath", *center)?;
                validate_positive_dim("GenCirclePath.radius_mm", *radius_mm, MAX_PATH_DIM_MM)?;
                if *points < MIN_CIRCLE_POINTS {
                    return Err(format!(
                        "GenCirclePath.points={points} 少于下界 {MIN_CIRCLE_POINTS}"
                    ));
                }
                if *points > MAX_CIRCLE_POINTS {
                    return Err(format!(
                        "GenCirclePath.points={points} 超过上界 {MAX_CIRCLE_POINTS}"
                    ));
                }
                Ok(())
            }
        }
    }
}

/// `StudioOp` 批次 → pretty JSON 数组文本（纯 `serde_json::Value`，零新增 crate 依赖）。
pub fn ops_to_json(ops: &[StudioOp]) -> Result<String, String> {
    validate_ops(ops)?;
    let items: Vec<serde_json::Value> = ops.iter().map(op_to_json_value).collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(items))
        .map_err(|e| format!("StudioOp JSON 序列化失败：{e}"))
}

/// JSON 数组文本 → `StudioOp` 批次（严格：未知 op/未知字段/缺字段/错类型/越界一律拒绝）。
pub fn ops_from_json(text: &str) -> Result<Vec<StudioOp>, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("StudioOp JSON 解析失败：{e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "StudioOp JSON 必须是操作数组".to_string())?;
    if arr.len() > MAX_OPS_PER_TRANSACTION {
        return Err(format!(
            "StudioOp 事务操作数 {} 超过上限 {MAX_OPS_PER_TRANSACTION}",
            arr.len()
        ));
    }
    let mut ops = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        ops.push(op_from_json_value(item, i)?);
    }
    validate_ops(&ops)?;
    Ok(ops)
}

/// 校验一整批操作（静态层；动态越界/不可达由 `apply_ops` 原子拒绝）。
pub fn validate_ops(ops: &[StudioOp]) -> Result<(), String> {
    if ops.is_empty() {
        return Err("StudioOp 事务不能为空".to_string());
    }
    if ops.len() > MAX_OPS_PER_TRANSACTION {
        return Err(format!(
            "StudioOp 事务操作数 {} 超过上限 {MAX_OPS_PER_TRANSACTION}",
            ops.len()
        ));
    }
    for (i, op) in ops.iter().enumerate() {
        op.validate()
            .map_err(|e| format!("第 {} 条 {} 非法：{e}", i + 1, op.kind()))?;
    }
    Ok(())
}

/// Studio 事务快照（障碍物 + 点位表 + 当前摆位/实时反馈 + 事务UI状态）。
#[derive(Clone)]
pub(crate) struct StudioOpCheckpoint {
    pub(crate) obstacles: Vec<ObstacleModel>,
    pub(crate) points: Option<PointTable>,
    pub(crate) joints: Vec<f64>,
    pub(crate) follow_traj: bool,
    pub(crate) live_ik: Option<LiveIkReport>,
    pub(crate) last_edit_point: Option<usize>,
    pub(crate) point_drag_open: Option<(u8, usize)>,
    pub(crate) point_drag_force_new: bool,
}

/// 事务工作副本（失败直接丢弃，不改 `Studio` 本体）。
struct WorkingState {
    obstacles: Vec<ObstacleModel>,
    points: Option<PointTable>,
    joints: Vec<f64>,
    follow_traj: bool,
    live_ik: Option<LiveIkReport>,
    last_edit_point: Option<usize>,
    point_drag_open: Option<(u8, usize)>,
    point_drag_force_new: bool,
}

impl Studio {
    /// 事务撤销栈深度（每次 `apply_ops` 最多 +1）。
    pub fn op_undo_depth(&self) -> usize {
        self.op_undo_stack.len()
    }

    /// 事务重做栈深度。
    pub fn op_redo_depth(&self) -> usize {
        self.op_redo_stack.len()
    }

    /// 当前 Studio 事务快照（无头测试/界面检查用）。
    pub(crate) fn snapshot_op_checkpoint(&self) -> StudioOpCheckpoint {
        StudioOpCheckpoint {
            obstacles: self.obstacles.clone(),
            points: self.points.clone(),
            joints: self.joints.clone(),
            follow_traj: self.follow_traj,
            live_ik: self.live_ik.clone(),
            last_edit_point: self.last_edit_point,
            point_drag_open: self.point_drag_open,
            point_drag_force_new: self.point_drag_force_new,
        }
    }

    fn restore_op_checkpoint(&mut self, ckpt: StudioOpCheckpoint) {
        self.obstacles = ckpt.obstacles;
        self.points = ckpt.points;
        self.joints = ckpt.joints;
        self.follow_traj = ckpt.follow_traj;
        self.live_ik = ckpt.live_ik;
        self.last_edit_point = ckpt.last_edit_point;
        self.point_drag_open = ckpt.point_drag_open;
        self.point_drag_force_new = ckpt.point_drag_force_new;
        self.sync_legacy_obstacle_mirror();
    }

    fn commit_working(&mut self, working: WorkingState) {
        self.obstacles = working.obstacles;
        self.points = working.points;
        self.joints = working.joints;
        self.follow_traj = working.follow_traj;
        self.live_ik = working.live_ik;
        self.last_edit_point = working.last_edit_point;
        self.point_drag_open = working.point_drag_open;
        self.point_drag_force_new = working.point_drag_force_new;
        self.sync_legacy_obstacle_mirror();
    }

    /// 单事务应用一批受控操作：成功只压 1 条事务撤销快照，任一步失败整批回滚。
    ///
    /// 返回实际应用的操作数（= `ops.len()`）。
    pub fn apply_ops(&mut self, ops: &[StudioOp]) -> Result<usize, String> {
        validate_ops(ops)?;
        let before = self.snapshot_op_checkpoint();
        let mut working = WorkingState {
            obstacles: before.obstacles.clone(),
            points: before.points.clone(),
            joints: before.joints.clone(),
            follow_traj: before.follow_traj,
            live_ik: before.live_ik.clone(),
            last_edit_point: before.last_edit_point,
            point_drag_open: before.point_drag_open,
            point_drag_force_new: before.point_drag_force_new,
        };
        let mut changed = false;
        for (i, op) in ops.iter().enumerate() {
            let op_changed = apply_one(self, &mut working, op)
                .map_err(|e| format!("第 {} 条 {} 失败：{e}", i + 1, op.kind()))?;
            changed |= op_changed;
        }
        if changed {
            if let Some(points) = working.points.as_mut() {
                // 整批由 Studio 事务栈统一撤销；细粒度旧 history 不保留（否则会与事务混栈）。
                points.clear_edit_history();
            }
            self.commit_working(working);
            self.op_undo_stack.push(before);
            if self.op_undo_stack.len() > MAX_OP_UNDO_DEPTH {
                self.op_undo_stack.remove(0);
            }
            self.op_redo_stack.clear();
            self.note(format!("StudioOp 事务：应用 {} 条操作", ops.len()));
        }
        Ok(ops.len())
    }

    /// 撤销最近一次 `apply_ops` 事务；无历史返回 false。
    pub fn undo_ops(&mut self) -> bool {
        let Some(prev) = self.op_undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot_op_checkpoint();
        self.op_redo_stack.push(current);
        if self.op_redo_stack.len() > MAX_OP_UNDO_DEPTH {
            self.op_redo_stack.remove(0);
        }
        self.restore_op_checkpoint(prev);
        true
    }

    /// 重做最近一次被撤销的 `apply_ops` 事务；无历史返回 false。
    pub fn redo_ops(&mut self) -> bool {
        let Some(next) = self.op_redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot_op_checkpoint();
        self.op_undo_stack.push(current);
        if self.op_undo_stack.len() > MAX_OP_UNDO_DEPTH {
            self.op_undo_stack.remove(0);
        }
        self.restore_op_checkpoint(next);
        true
    }
}

fn apply_one(studio: &Studio, st: &mut WorkingState, op: &StudioOp) -> Result<bool, String> {
    match op {
        StudioOp::AddBoxObstacle { center, half_mm } => {
            ensure_obstacle_slot(st)?;
            let ob = ObstacleModel::box_at(*center, *half_mm)?;
            st.obstacles.push(ob);
            st.live_ik = None;
            Ok(true)
        }
        StudioOp::AddCylinderObstacle {
            center,
            radius_mm,
            height_mm,
        } => {
            ensure_obstacle_slot(st)?;
            let ob = ObstacleModel::cylinder_at(*center, *radius_mm, *height_mm)?;
            st.obstacles.push(ob);
            st.live_ik = None;
            Ok(true)
        }
        StudioOp::ClearObstacles => {
            if st.obstacles.is_empty() {
                Ok(false)
            } else {
                st.obstacles.clear();
                st.live_ik = None;
                Ok(true)
            }
        }
        StudioOp::MoveTcp {
            point_index,
            target,
        } => apply_move_tcp(studio, st, *point_index, *target),
        StudioOp::ToolDown { point_index } => apply_tool_down(studio, st, *point_index),
        StudioOp::TeachCurrentTcp { name, insert_at } => {
            apply_teach_current_tcp(studio, st, name, *insert_at)
        }
        StudioOp::GenRectPath {
            center,
            width_mm,
            height_mm,
        } => apply_gen_rect_path(studio, st, *center, *width_mm, *height_mm),
        StudioOp::RenamePoint { point_index, name } => {
            let points = st
                .points
                .as_mut()
                .ok_or("没有点位表：先载入轨迹再重命名点位")?;
            let changed = points.rename_point_raw(*point_index, name)?;
            if changed {
                st.live_ik = None;
            }
            Ok(changed)
        }
        StudioOp::DeletePoint { point_index } => {
            let points = st
                .points
                .as_mut()
                .ok_or("没有点位表：先载入轨迹再删除点位")?;
            points.delete_point_raw(*point_index)?;
            st.live_ik = None;
            if st
                .last_edit_point
                .is_some_and(|idx| idx >= points.rows.len())
            {
                st.last_edit_point = None;
            }
            Ok(true)
        }
        StudioOp::GenCirclePath {
            center,
            radius_mm,
            points,
        } => apply_gen_circle_path(studio, st, *center, *radius_mm, *points),
        StudioOp::LoadPickPlaceDemo => apply_load_pick_place_demo(studio, st),
    }
}

fn ensure_obstacle_slot(st: &WorkingState) -> Result<(), String> {
    if st.obstacles.len() >= MAX_OBSTACLES {
        return Err(format!(
            "障碍物数量已达上限 {MAX_OBSTACLES}（当前 {} 个）",
            st.obstacles.len()
        ));
    }
    Ok(())
}

fn apply_move_tcp(
    studio: &Studio,
    st: &mut WorkingState,
    point_index: usize,
    target: Pose,
) -> Result<bool, String> {
    let seed = {
        let points = st.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
        let row = points
            .rows
            .get(point_index)
            .ok_or_else(|| format!("没有第 {point_index} 个点位（共 {} 行）", points.rows.len()))?;
        row.joints
    };
    let report = studio.live_check_tcp_pose_against(target, seed, &st.obstacles)?;
    let joints = report
        .joints
        .ok_or_else(|| format!("目标不可达：{}", report.summary_line()))?;
    check_ik_residual(&report)?;
    let points = st.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
    let row = points
        .rows
        .get(point_index)
        .ok_or_else(|| format!("没有第 {point_index} 个点位（共 {} 行）", points.rows.len()))?;
    let tcp = [target.x, target.y, target.z];
    let wpr = [target.w, target.p, target.r];
    let changed = row.joints != joints || row.tcp != tcp || row.tcp_wpr != wpr;
    points
        .overwrite_row_pose_without_undo(point_index, joints, tcp, wpr)
        .into_result()?;
    st.joints = joints.to_vec();
    st.follow_traj = false;
    st.live_ik = Some(report);
    st.last_edit_point = Some(point_index);
    st.point_drag_open = None;
    st.point_drag_force_new = false;
    Ok(changed)
}

fn apply_tool_down(
    studio: &Studio,
    st: &mut WorkingState,
    point_index: usize,
) -> Result<bool, String> {
    let (seed, target) = {
        let points = st.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
        let row = points
            .rows
            .get(point_index)
            .ok_or_else(|| format!("没有第 {point_index} 个点位（共 {} 行）", points.rows.len()))?;
        (row.joints, PointTable::tool_down_pose(row.tcp)?)
    };
    let report = studio.live_check_tcp_pose_against(target, seed, &st.obstacles)?;
    let joints = report
        .joints
        .ok_or_else(|| format!("工具朝下目标不可达：{}", report.summary_line()))?;
    check_ik_residual(&report)?;
    let points = st.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
    let row = points
        .rows
        .get(point_index)
        .ok_or_else(|| format!("没有第 {point_index} 个点位（共 {} 行）", points.rows.len()))?;
    let changed = row.joints != joints
        || row.tcp_wpr != TOOL_DOWN_WPR
        || row.tcp != [target.x, target.y, target.z];
    points
        .overwrite_row_pose_without_undo(
            point_index,
            joints,
            [target.x, target.y, target.z],
            TOOL_DOWN_WPR,
        )
        .into_result()?;
    st.joints = joints.to_vec();
    st.follow_traj = false;
    st.live_ik = Some(report);
    st.last_edit_point = Some(point_index);
    st.point_drag_open = None;
    st.point_drag_force_new = false;
    Ok(changed)
}

fn apply_teach_current_tcp(
    studio: &Studio,
    st: &mut WorkingState,
    name: &str,
    insert_at: Option<usize>,
) -> Result<bool, String> {
    let model = studio.model.as_ref().ok_or("先载入模型（.def）")?;
    let effective = current_joints(studio, st);
    let j6: [f64; 6] = effective
        .as_slice()
        .try_into()
        .map_err(|_| format!("当前关节角不是 6 轴（实得 {} 个）", effective.len()))?;
    if !j6.iter().all(|v| v.is_finite()) {
        return Err(format!("当前关节角含非有限值：{j6:?}"));
    }
    let pose = rgx_kin::fk::forward(&model.model, &j6)
        .map_err(|e| format!("当前姿态 FK 失败：{e}"))?
        .tcp_pose();
    if ![pose.x, pose.y, pose.z, pose.w, pose.p, pose.r]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(format!("当前 TCP 位姿非有限：{pose:?}"));
    }
    let points = st.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
    let base_t = points.rows.iter().map(|r| r.t_s).fold(0.0f64, f64::max);
    let next_move = points.rows.iter().map(|r| r.move_index).max().unwrap_or(0) + 1;
    let row = PointRow {
        name: name.to_string(),
        move_index: next_move,
        t_s: base_t + 1.0,
        joints: j6,
        tcp: [pose.x, pose.y, pose.z],
        tcp_wpr: [pose.w, pose.p, pose.r],
        comment: "StudioOp::TeachCurrentTcp".to_string(),
    };
    match insert_at {
        Some(index) => {
            points.insert_point_raw(index, row)?;
        }
        None => {
            points.append_point_raw(row)?;
        }
    }
    st.live_ik = None;
    Ok(true)
}

fn apply_gen_rect_path(
    studio: &Studio,
    st: &mut WorkingState,
    center: [f64; 3],
    width_mm: f64,
    height_mm: f64,
) -> Result<bool, String> {
    if studio.model.is_none() {
        return Err("先载入模型（.def）".to_string());
    }
    let (seed, base_t, base_move, existing_names, existing_count) = {
        let points = st.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
        let seed = points.rows.last().map(|r| r.joints).unwrap_or_else(|| {
            let mut s = [0.0; 6];
            if st.joints.len() == 6 {
                for (i, v) in st.joints.iter().enumerate() {
                    s[i] = *v;
                }
            }
            s
        });
        let base_t = points
            .rows
            .last()
            .map(|r| r.t_s)
            .filter(|t| t.is_finite())
            .unwrap_or(0.0);
        let base_move = points.rows.iter().map(|r| r.move_index).max().unwrap_or(0) + 1;
        let names: HashSet<String> = points.rows.iter().map(|r| r.name.clone()).collect();
        (seed, base_t, base_move, names, points.rows.len())
    };
    if existing_count + 5 > MAX_POINTS {
        return Err(format!(
            "点位数量 {} + 5 超过上限 {MAX_POINTS}",
            existing_count
        ));
    }
    let hw = width_mm * 0.5;
    let hh = height_mm * 0.5;
    let corners = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh], [-hw, -hh]];
    let mut planned_names: HashSet<String> = existing_names;
    let mut rows: Vec<PointRow> = Vec::with_capacity(5);
    let mut next_seed = seed;
    for (k, corner) in corners.iter().enumerate() {
        let [dx, dy] = *corner;
        let target = Pose::new(
            center[0] + dx,
            center[1] + dy,
            center[2],
            TOOL_DOWN_WPR[0],
            TOOL_DOWN_WPR[1],
            TOOL_DOWN_WPR[2],
        );
        let report = studio.live_check_tcp_pose_against(target, next_seed, &st.obstacles)?;
        let joints = report
            .joints
            .ok_or_else(|| format!("矩形角 #{k} 不可达：{}", report.summary_line()))?;
        check_ik_residual(&report)?;
        let name = next_rect_name(&mut planned_names);
        rows.push(PointRow {
            name,
            move_index: base_move + k,
            t_s: base_t + 1.0 + k as f64,
            joints,
            tcp: [target.x, target.y, target.z],
            tcp_wpr: TOOL_DOWN_WPR,
            comment: "StudioOp::GenRectPath".to_string(),
        });
        next_seed = joints;
    }
    let points = st.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
    for row in rows {
        points.append_point_raw(row)?;
    }
    st.live_ik = None;
    Ok(true)
}

fn apply_gen_circle_path(
    studio: &Studio,
    st: &mut WorkingState,
    center: [f64; 3],
    radius_mm: f64,
    samples: usize,
) -> Result<bool, String> {
    if studio.model.is_none() {
        return Err("先载入模型（.def）".to_string());
    }
    let (seed, base_t, base_move, existing_names, existing_count) = {
        let points = st.points.as_ref().ok_or("没有点位表：先载入轨迹")?;
        let seed = points.rows.last().map(|r| r.joints).unwrap_or_else(|| {
            let mut s = [0.0; 6];
            if st.joints.len() == 6 {
                for (i, v) in st.joints.iter().enumerate() {
                    s[i] = *v;
                }
            }
            s
        });
        let base_t = points
            .rows
            .last()
            .map(|r| r.t_s)
            .filter(|t| t.is_finite())
            .unwrap_or(0.0);
        let base_move = points.rows.iter().map(|r| r.move_index).max().unwrap_or(0) + 1;
        let names: HashSet<String> = points.rows.iter().map(|r| r.name.clone()).collect();
        (seed, base_t, base_move, names, points.rows.len())
    };
    // `samples` 个圆周采样 + 1 个回到起点的闭合点。
    let needed = samples + 1;
    if existing_count + needed > MAX_POINTS {
        return Err(format!(
            "点位数量 {} + {needed} 超过上限 {MAX_POINTS}",
            existing_count
        ));
    }
    let mut planned_names = existing_names;
    let mut rows: Vec<PointRow> = Vec::with_capacity(needed);
    let mut next_seed = seed;
    for k in 0..=samples {
        let angle = std::f64::consts::TAU * (k as f64) / (samples as f64);
        let (sin, cos) = angle.sin_cos();
        let target = Pose::new(
            center[0] + radius_mm * cos,
            center[1] + radius_mm * sin,
            center[2],
            TOOL_DOWN_WPR[0],
            TOOL_DOWN_WPR[1],
            TOOL_DOWN_WPR[2],
        );
        let report = studio.live_check_tcp_pose_against(target, next_seed, &st.obstacles)?;
        let joints = report
            .joints
            .ok_or_else(|| format!("圆弧采样点 #{k} 不可达：{}", report.summary_line()))?;
        check_ik_residual(&report)?;
        let name = next_prefixed_name(&mut planned_names, "C");
        rows.push(PointRow {
            name,
            move_index: base_move + k,
            t_s: base_t + 1.0 + k as f64,
            joints,
            tcp: [target.x, target.y, target.z],
            tcp_wpr: TOOL_DOWN_WPR,
            comment: "StudioOp::GenCirclePath".to_string(),
        });
        next_seed = joints;
    }
    let points = st.points.as_mut().ok_or("没有点位表：先载入轨迹")?;
    for row in rows {
        points.append_point_raw(row)?;
    }
    st.live_ik = None;
    Ok(true)
}

fn apply_load_pick_place_demo(studio: &Studio, st: &mut WorkingState) -> Result<bool, String> {
    studio.model.as_ref().ok_or("先载入模型（.def）")?;
    // 纯合成箱体（Box）+ 托盘（Cylinder），全部走现有 `rgx-geom` BVH 构造。
    let obstacles = vec![
        ObstacleModel::box_at([-380.0, 0.0, 150.0], 25.0)?,
        ObstacleModel::cylinder_at([-240.0, 0.0, 140.0], 45.0, 12.0)?,
    ];
    let demo_poses: [(&str, [f64; 3]); 6] = [
        ("PICK_HOVER", [-380.0, 0.0, 260.0]),
        ("PICK_DOWN", [-380.0, 0.0, 200.0]),
        ("PICK_LIFT", [-380.0, 0.0, 240.0]),
        ("PLACE_HOVER", [-240.0, 0.0, 260.0]),
        ("PLACE_DOWN", [-240.0, 0.0, 200.0]),
        ("PLACE_RETREAT", [-240.0, 0.0, 240.0]),
    ];
    let mut seed: [f64; 6] = [0.0; 6];
    if st.joints.len() == 6 {
        for (i, v) in st.joints.iter().enumerate() {
            seed[i] = *v;
        }
    }
    let mut rows: Vec<PointRow> = Vec::with_capacity(demo_poses.len());
    let mut last_joints = seed;
    for (k, (name, pos)) in demo_poses.iter().enumerate() {
        let target = Pose::new(
            pos[0],
            pos[1],
            pos[2],
            TOOL_DOWN_WPR[0],
            TOOL_DOWN_WPR[1],
            TOOL_DOWN_WPR[2],
        );
        let report = studio.live_check_tcp_pose_against(target, seed, &obstacles)?;
        let joints = report
            .joints
            .ok_or_else(|| format!("取放演示点 {name} 不可达：{}", report.summary_line()))?;
        check_ik_residual(&report)?;
        if !report.collision.is_clear() {
            return Err(format!(
                "取放演示点 {name} 与合成障碍碰撞（{:?}）：{}",
                report.collision,
                report.summary_line()
            ));
        }
        rows.push(PointRow {
            name: (*name).to_string(),
            move_index: k,
            t_s: 1.0 + k as f64,
            joints,
            tcp: [target.x, target.y, target.z],
            tcp_wpr: TOOL_DOWN_WPR,
            comment: "StudioOp::LoadPickPlaceDemo".to_string(),
        });
        seed = joints;
        last_joints = joints;
    }
    let table = PointTable::from_rows("PICKPLACE01", rows)?;
    st.obstacles = obstacles;
    st.points = Some(table);
    st.joints = last_joints.to_vec();
    st.follow_traj = false;
    st.live_ik = None;
    st.last_edit_point = Some(5);
    st.point_drag_open = None;
    st.point_drag_force_new = false;
    Ok(true)
}

fn current_joints(studio: &Studio, st: &WorkingState) -> Vec<f64> {
    if st.follow_traj {
        studio
            .traj
            .as_ref()
            .and_then(|t| t.joints_at(studio.playback.t_s))
            .map(|j| j.to_vec())
            .unwrap_or_else(|| st.joints.clone())
    } else {
        st.joints.clone()
    }
}

fn check_ik_residual(report: &LiveIkReport) -> Result<(), String> {
    let pos = report.fk_pos_err_mm.unwrap_or(f64::INFINITY);
    let ori = report.fk_ori_err_deg.unwrap_or(f64::INFINITY);
    if pos > 0.5 || ori > 0.5 {
        return Err(format!(
            "IK 解 FK 回代残差过大（{pos:.3}mm / {ori:.3}°）：{}",
            report.summary_line()
        ));
    }
    Ok(())
}

fn next_rect_name(used: &mut HashSet<String>) -> String {
    next_prefixed_name(used, "R")
}

fn next_prefixed_name(used: &mut HashSet<String>, prefix: &str) -> String {
    let mut k = 0usize;
    loop {
        let candidate = format!("{prefix}{k}");
        if !used.contains(&candidate) {
            used.insert(candidate.clone());
            return candidate;
        }
        k += 1;
    }
}

fn validate_center(op: &str, center: [f64; 3]) -> Result<(), String> {
    if !center.iter().all(|v| v.is_finite()) {
        return Err(format!("{op} 中心必须是有限值：{center:?}"));
    }
    if let Some((axis, v)) = center
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_COORD_MM)
    {
        return Err(format!("{op} 中心[{axis}]={v} 超出上界 ±{MAX_COORD_MM}mm"));
    }
    Ok(())
}

fn validate_positive_dim(label: &str, value: f64, max: f64) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{label} 必须是有限值，实得 {value}"));
    }
    if value <= 0.0 {
        return Err(format!("{label} 必须 > 0，实得 {value}"));
    }
    if value > max {
        return Err(format!("{label}={value} 超过上界 {max}mm"));
    }
    Ok(())
}

fn validate_pose(label: &str, pose: Pose) -> Result<(), String> {
    let coords = [pose.x, pose.y, pose.z];
    if !coords.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} 位置必须是有限值：{coords:?}"));
    }
    if let Some((i, v)) = coords
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_COORD_MM)
    {
        return Err(format!("{label} 坐标[{i}]={v} 超出上界 ±{MAX_COORD_MM}mm"));
    }
    let angles = [pose.w, pose.p, pose.r];
    if !angles.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} 姿态必须是有限值：{angles:?}"));
    }
    if let Some((i, v)) = angles
        .iter()
        .enumerate()
        .find(|(_, v)| v.abs() > MAX_ANGLE_DEG)
    {
        return Err(format!(
            "{label} 姿态角[{i}]={v} 超出上界 ±{MAX_ANGLE_DEG}°"
        ));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    validate_point_name(name)
}

fn op_to_json_value(op: &StudioOp) -> serde_json::Value {
    use serde_json::json;
    match op {
        StudioOp::AddBoxObstacle { center, half_mm } => json!({
            "op": "AddBoxObstacle",
            "center": center,
            "half_mm": half_mm,
        }),
        StudioOp::AddCylinderObstacle {
            center,
            radius_mm,
            height_mm,
        } => json!({
            "op": "AddCylinderObstacle",
            "center": center,
            "radius_mm": radius_mm,
            "height_mm": height_mm,
        }),
        StudioOp::ClearObstacles => json!({ "op": "ClearObstacles" }),
        StudioOp::MoveTcp {
            point_index,
            target,
        } => json!({
            "op": "MoveTcp",
            "point_index": point_index,
            "target": {
                "x": target.x,
                "y": target.y,
                "z": target.z,
                "w": target.w,
                "p": target.p,
                "r": target.r,
            },
        }),
        StudioOp::ToolDown { point_index } => json!({
            "op": "ToolDown",
            "point_index": point_index,
        }),
        StudioOp::TeachCurrentTcp { name, insert_at } => json!({
            "op": "TeachCurrentTcp",
            "name": name,
            "insert_at": match insert_at {
                Some(i) => serde_json::Value::from(*i as u64),
                None => serde_json::Value::Null,
            },
        }),
        StudioOp::GenRectPath {
            center,
            width_mm,
            height_mm,
        } => json!({
            "op": "GenRectPath",
            "center": center,
            "width_mm": width_mm,
            "height_mm": height_mm,
        }),
        StudioOp::RenamePoint { point_index, name } => json!({
            "op": "RenamePoint",
            "point_index": point_index,
            "name": name,
        }),
        StudioOp::DeletePoint { point_index } => json!({
            "op": "DeletePoint",
            "point_index": point_index,
        }),
        StudioOp::GenCirclePath {
            center,
            radius_mm,
            points,
        } => json!({
            "op": "GenCirclePath",
            "center": center,
            "radius_mm": radius_mm,
            "points": points,
        }),
        StudioOp::LoadPickPlaceDemo => json!({ "op": "LoadPickPlaceDemo" }),
    }
}

fn op_from_json_value(value: &serde_json::Value, index: usize) -> Result<StudioOp, String> {
    let label = format!("第 {} 条 StudioOp", index + 1);
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{label} 必须是 JSON 对象"))?;
    let op_name = obj
        .get("op")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("{label} 缺字符串字段 op"))?;
    let allowed: &[&str] = match op_name {
        "AddBoxObstacle" => &["op", "center", "half_mm"],
        "AddCylinderObstacle" => &["op", "center", "radius_mm", "height_mm"],
        "ClearObstacles" => &["op"],
        "MoveTcp" => &["op", "point_index", "target"],
        "ToolDown" => &["op", "point_index"],
        "TeachCurrentTcp" => &["op", "name", "insert_at"],
        "GenRectPath" => &["op", "center", "width_mm", "height_mm"],
        "RenamePoint" => &["op", "point_index", "name"],
        "DeletePoint" => &["op", "point_index"],
        "GenCirclePath" => &["op", "center", "radius_mm", "points"],
        "LoadPickPlaceDemo" => &["op"],
        other => {
            return Err(format!("{label} 未知 op {other:?}"));
        }
    };
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{label} 含未知字段 {key:?}"));
        }
    }
    for key in allowed {
        if !obj.contains_key(*key) {
            return Err(format!("{label} 缺字段 {key:?}"));
        }
    }
    let op = match op_name {
        "AddBoxObstacle" => StudioOp::AddBoxObstacle {
            center: req_center(obj, "center", &label)?,
            half_mm: req_f64(obj, "half_mm", &label)?,
        },
        "AddCylinderObstacle" => StudioOp::AddCylinderObstacle {
            center: req_center(obj, "center", &label)?,
            radius_mm: req_f64(obj, "radius_mm", &label)?,
            height_mm: req_f64(obj, "height_mm", &label)?,
        },
        "ClearObstacles" => StudioOp::ClearObstacles,
        "MoveTcp" => StudioOp::MoveTcp {
            point_index: req_usize(obj, "point_index", &label)?,
            target: req_pose(obj, "target", &label)?,
        },
        "ToolDown" => StudioOp::ToolDown {
            point_index: req_usize(obj, "point_index", &label)?,
        },
        "TeachCurrentTcp" => {
            let name = req_string(obj, "name", &label)?;
            let insert_at = match obj.get("insert_at") {
                Some(serde_json::Value::Null) => None,
                Some(v) => Some(req_usize_value(v, &format!("{label}.insert_at"))?),
                None => return Err(format!("{label} 缺字段 \"insert_at\"")),
            };
            StudioOp::TeachCurrentTcp { name, insert_at }
        }
        "GenRectPath" => StudioOp::GenRectPath {
            center: req_center(obj, "center", &label)?,
            width_mm: req_f64(obj, "width_mm", &label)?,
            height_mm: req_f64(obj, "height_mm", &label)?,
        },
        "RenamePoint" => StudioOp::RenamePoint {
            point_index: req_usize(obj, "point_index", &label)?,
            name: req_string(obj, "name", &label)?,
        },
        "DeletePoint" => StudioOp::DeletePoint {
            point_index: req_usize(obj, "point_index", &label)?,
        },
        "GenCirclePath" => StudioOp::GenCirclePath {
            center: req_center(obj, "center", &label)?,
            radius_mm: req_f64(obj, "radius_mm", &label)?,
            points: req_usize(obj, "points", &label)?,
        },
        "LoadPickPlaceDemo" => StudioOp::LoadPickPlaceDemo,
        other => return Err(format!("{label} 未知 op {other:?}")),
    };
    op.validate()
        .map_err(|e| format!("{label} {} 非法：{e}", op.kind()))?;
    Ok(op)
}

fn req_f64_value(value: &serde_json::Value, label: &str) -> Result<f64, String> {
    let x = value
        .as_f64()
        .ok_or_else(|| format!("{label} 必须是数字"))?;
    if !x.is_finite() {
        return Err(format!("{label} 必须是有限数（NaN/Inf 不允许）"));
    }
    Ok(x)
}

fn req_f64(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    label: &str,
) -> Result<f64, String> {
    req_f64_value(
        obj.get(key)
            .ok_or_else(|| format!("{label} 缺字段 {key:?}"))?,
        &format!("{label}.{key}"),
    )
}

fn req_usize_value(value: &serde_json::Value, label: &str) -> Result<usize, String> {
    let n = value
        .as_u64()
        .ok_or_else(|| format!("{label} 必须是非负整数"))?;
    usize::try_from(n).map_err(|_| format!("{label}={n} 超出 usize 范围"))
}

fn req_usize(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    label: &str,
) -> Result<usize, String> {
    req_usize_value(
        obj.get(key)
            .ok_or_else(|| format!("{label} 缺字段 {key:?}"))?,
        &format!("{label}.{key}"),
    )
}

fn req_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    label: &str,
) -> Result<String, String> {
    obj.get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{label}.{key} 必须是字符串"))
}

fn req_center(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    label: &str,
) -> Result<[f64; 3], String> {
    let value = obj
        .get(key)
        .ok_or_else(|| format!("{label} 缺字段 {key:?}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{label}.{key} 必须是 3 元数组"))?;
    if arr.len() != 3 {
        return Err(format!("{label}.{key} 长度必须为 3，实得 {}", arr.len()));
    }
    let mut out = [0.0f64; 3];
    for (i, item) in arr.iter().enumerate() {
        out[i] = req_f64_value(item, &format!("{label}.{key}[{i}]"))?;
    }
    Ok(out)
}

fn req_pose(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    label: &str,
) -> Result<Pose, String> {
    let value = obj
        .get(key)
        .ok_or_else(|| format!("{label} 缺字段 {key:?}"))?;
    let target = value
        .as_object()
        .ok_or_else(|| format!("{label}.{key} 必须是对象"))?;
    let keys = ["x", "y", "z", "w", "p", "r"];
    for k in target.keys() {
        if !keys.contains(&k.as_str()) {
            return Err(format!("{label}.{key} 含未知字段 {k:?}"));
        }
    }
    for k in keys {
        if !target.contains_key(k) {
            return Err(format!("{label}.{key} 缺字段 {k:?}"));
        }
    }
    let v = |k: &str| req_f64(target, k, &format!("{label}.{key}"));
    Ok(Pose::new(
        v("x")?,
        v("y")?,
        v("z")?,
        v("w")?,
        v("p")?,
        v("r")?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::TeachingTemplateId;
    use crate::studio::edit::PointTableSnapshot;
    use crate::studio::ik_live::CollisionState;

    const RECT_CENTER: [f64; 3] = [-300.0, 0.0, 200.0];
    const RECT_W: f64 = 100.0;
    const RECT_H: f64 = 100.0;

    fn studio() -> Studio {
        let mut s = Studio::new();
        s.load_template(TeachingTemplateId::SafeHandling)
            .expect("builtin template loads");
        s
    }

    fn labels(s: &Studio) -> Vec<String> {
        s.obstacles.iter().map(|o| o.label().to_string()).collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn assert_same_visible_state(
        s: &Studio,
        points: &Option<PointTableSnapshot>,
        point_labels: &[String],
        joints: &[f64],
        follow: bool,
        op_undo: usize,
        op_redo: usize,
        diff: &[String],
    ) {
        assert_eq!(&s.point_snapshot(), points, "点位表快照不得变化");
        assert_eq!(labels(s), point_labels, "障碍物列表不得变化");
        assert_eq!(s.obstacles.len(), point_labels.len());
        assert_eq!(
            s.obstacle.as_ref().map(|o| o.label()),
            point_labels.first().map(|x| x.as_str())
        );
        assert_eq!(s.joints, joints, "摆位关节角不得变化");
        assert_eq!(s.follow_traj, follow);
        assert_eq!(s.op_undo_depth(), op_undo);
        assert_eq!(s.op_redo_depth(), op_redo);
        assert_eq!(s.export_diff_lines(), diff);
    }

    #[test]
    fn ops_transaction_builds_two_obstacles_rect_path_detects_both_and_undoes_once() {
        let mut s = studio();
        let before_points = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_follow = s.follow_traj;
        let before_rows = s.points.as_ref().expect("points").rows.len();
        let corner0 = [
            RECT_CENTER[0] - RECT_W / 2.0,
            RECT_CENTER[1] - RECT_H / 2.0,
            RECT_CENTER[2],
        ];
        let corner1 = [
            RECT_CENTER[0] + RECT_W / 2.0,
            RECT_CENTER[1] - RECT_H / 2.0,
            RECT_CENTER[2],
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
                center: RECT_CENTER,
                width_mm: RECT_W,
                height_mm: RECT_H,
            },
        ];
        assert_eq!(s.apply_ops(&ops).expect("transaction succeeds"), 4);
        assert_eq!(s.obstacles.len(), 2, "双障碍必须都在列表里");
        assert_eq!(s.op_undo_depth(), 1, "整批只压 1 条事务撤销栈");
        assert_eq!(s.op_redo_depth(), 0);
        let rows = &s.points.as_ref().expect("points").rows;
        assert_eq!(rows.len(), before_rows + 5, "矩形闭合路径 = 4 角 + 回起点");
        let generated = &rows[before_rows..];
        assert_eq!(generated.len(), 5);
        assert!(generated.iter().all(|r| r.tcp_wpr == TOOL_DOWN_WPR));
        assert_eq!(generated[0].tcp, corner0);
        assert_eq!(generated[1].tcp, corner1);
        assert_eq!(generated[4].tcp, generated[0].tcp, "闭合回起点");
        assert!(
            generated
                .iter()
                .all(|r| r.joints.iter().all(|v| v.is_finite()))
        );
        let mut names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        names.sort_unstable();
        let before_len = names.len();
        names.dedup();
        assert_eq!(names.len(), before_len, "生成点名不得与现有点位重名");

        // 双障碍碰撞检出：角 0 碰盒、角 1 碰圆柱；都是红 FAIL。
        let hit0 = s
            .live_check_tcp_pose(
                Pose::new(
                    generated[0].tcp[0],
                    generated[0].tcp[1],
                    generated[0].tcp[2],
                    generated[0].tcp_wpr[0],
                    generated[0].tcp_wpr[1],
                    generated[0].tcp_wpr[2],
                ),
                s.points.as_ref().unwrap().rows[before_rows].joints,
            )
            .expect("check corner0");
        assert_eq!(hit0.collision, CollisionState::Hit);
        assert!(!hit0.is_pass());
        let hit1 = s
            .live_check_tcp_pose(
                Pose::new(
                    generated[1].tcp[0],
                    generated[1].tcp[1],
                    generated[1].tcp[2],
                    generated[1].tcp_wpr[0],
                    generated[1].tcp_wpr[1],
                    generated[1].tcp_wpr[2],
                ),
                s.points.as_ref().unwrap().rows[before_rows + 1].joints,
            )
            .expect("check corner1");
        assert_eq!(hit1.collision, CollisionState::Hit);
        assert!(!hit1.is_pass());

        // 1 次 undo 完整回滚障碍物 + 点位表 + 摆位 + 撤销栈。
        assert!(s.undo_ops(), "single undo restores whole transaction");
        assert_same_visible_state(
            &s,
            &before_points,
            &before_labels,
            &before_joints,
            before_follow,
            0,
            1,
            &[],
        );
        assert!(s.redo_ops(), "redo restores transaction");
        assert_eq!(s.obstacles.len(), 2);
        assert_eq!(s.points.as_ref().unwrap().rows.len(), before_rows + 5);
        assert_eq!(s.op_undo_depth(), 1);
        assert_eq!(s.op_redo_depth(), 0);
    }

    #[test]
    fn invalid_ops_are_rejected_atomically_with_zero_pollution() {
        let mut s = studio();
        let before_points = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_follow = s.follow_traj;
        let before_diff = s.export_diff_lines();
        let mut bad_nan = [0.0; 3];
        bad_nan[1] = f64::NAN;
        let bad_batches: Vec<Vec<StudioOp>> = vec![
            vec![StudioOp::AddBoxObstacle {
                center: bad_nan,
                half_mm: 50.0,
            }],
            vec![StudioOp::AddCylinderObstacle {
                center: [0.0, 0.0, 0.0],
                radius_mm: f64::INFINITY,
                height_mm: 10.0,
            }],
            vec![StudioOp::AddBoxObstacle {
                center: [0.0, 0.0, 0.0],
                half_mm: MAX_OBSTACLE_DIM_MM + 1.0,
            }],
            vec![StudioOp::GenRectPath {
                center: [0.0, 0.0, 200.0],
                width_mm: 1.0e9,
                height_mm: 50.0,
            }],
            vec![StudioOp::MoveTcp {
                point_index: 0,
                target: Pose::new(f64::NAN, 0.0, 100.0, 0.0, 0.0, 0.0),
            }],
            vec![StudioOp::RenamePoint {
                point_index: 0,
                name: "   ".to_string(),
            }],
            // 静态合法但动态失败：先加障碍物成功、第二步不可达 ⇒ 整批回滚。
            vec![
                StudioOp::AddBoxObstacle {
                    center: [1000.0, 0.0, 0.0],
                    half_mm: 50.0,
                },
                StudioOp::MoveTcp {
                    point_index: 0,
                    target: Pose::new(5000.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                },
            ],
            vec![
                StudioOp::AddBoxObstacle {
                    center: [1000.0, 0.0, 0.0],
                    half_mm: 50.0,
                },
                StudioOp::RenamePoint {
                    point_index: 9999,
                    name: "NOPE".to_string(),
                },
            ],
        ];
        for (i, batch) in bad_batches.iter().enumerate() {
            assert!(
                s.apply_ops(batch).is_err(),
                "非法批次 #{i} 必须被拒绝：{batch:?}"
            );
            assert_same_visible_state(
                &s,
                &before_points,
                &before_labels,
                &before_joints,
                before_follow,
                0,
                0,
                &before_diff,
            );
        }
        assert!(!s.undo_ops(), "失败批次不得压撤销栈");
    }

    #[test]
    fn move_tcp_tool_down_teach_and_rename_ops_are_transactional() {
        let mut s = studio();
        // 先生成矩形点位（工具朝下）作为可控目标集合。
        s.apply_ops(&[StudioOp::GenRectPath {
            center: RECT_CENTER,
            width_mm: RECT_W,
            height_mm: RECT_H,
        }])
        .expect("rect path");
        let rect_start = s.points.as_ref().unwrap().rows.len() - 5;
        let before_rows = s.points.as_ref().unwrap().rows.len();
        let orig = s.points.as_ref().unwrap().rows[rect_start].clone();

        // RenamePoint
        let rename_before = s.point_snapshot();
        assert_eq!(
            s.apply_ops(&[StudioOp::RenamePoint {
                point_index: rect_start,
                name: "RECT_A".to_string(),
            }])
            .expect("rename"),
            1
        );
        assert_eq!(s.points.as_ref().unwrap().rows[rect_start].name, "RECT_A");
        assert!(s.undo_ops());
        assert_eq!(s.point_snapshot(), rename_before);

        // ToolDown：人为把同一行的姿态改成非预设（位置/关节不动），op 应改回预设。
        let p = s.points.as_mut().unwrap();
        assert!(
            p.set_row_joints_pose(rect_start, orig.joints, orig.tcp, [0.0, 0.0, 0.0])
                .unwrap()
        );
        assert!(
            s.apply_ops(&[StudioOp::ToolDown {
                point_index: rect_start
            }])
            .unwrap()
                >= 1
        );
        let after_td = s.points.as_ref().unwrap().rows[rect_start].clone();
        assert_eq!(after_td.tcp_wpr, TOOL_DOWN_WPR);
        assert_eq!(after_td.tcp, orig.tcp);
        assert!(s.undo_ops());
        assert_eq!(
            s.points.as_ref().unwrap().rows[rect_start].tcp_wpr,
            [0.0, 0.0, 0.0]
        );

        // MoveTcp：目标取该行 FK 的邻近微调（同姿态 +1mm X），应可达并更新行。
        let target = Pose::new(
            orig.tcp[0] + 1.0,
            orig.tcp[1],
            orig.tcp[2],
            orig.tcp_wpr[0],
            orig.tcp_wpr[1],
            orig.tcp_wpr[2],
        );
        let move_before = s.point_snapshot();
        let n = s
            .apply_ops(&[StudioOp::MoveTcp {
                point_index: rect_start,
                target,
            }])
            .expect("move tcp");
        assert_eq!(n, 1);
        let moved = s.points.as_ref().unwrap().rows[rect_start].clone();
        assert_eq!(moved.tcp, [target.x, target.y, target.z]);
        assert_eq!(moved.tcp_wpr, [target.w, target.p, target.r]);
        assert!(s.undo_ops());
        assert_eq!(s.point_snapshot(), move_before);

        // TeachCurrentTcp：追加 + 插入两种形态，均只压 1 条事务撤销。
        let teach_before = s.point_snapshot();
        s.apply_ops(&[StudioOp::TeachCurrentTcp {
            name: "TEACH_APPEND".to_string(),
            insert_at: None,
        }])
        .expect("teach append");
        assert_eq!(s.points.as_ref().unwrap().rows.len(), before_rows + 1);
        assert_eq!(
            s.points.as_ref().unwrap().rows.last().unwrap().name,
            "TEACH_APPEND"
        );
        assert!(s.undo_ops());
        assert_eq!(s.point_snapshot(), teach_before);
        s.apply_ops(&[StudioOp::TeachCurrentTcp {
            name: "TEACH_INSERT".to_string(),
            insert_at: Some(1),
        }])
        .expect("teach insert");
        assert_eq!(s.points.as_ref().unwrap().rows[1].name, "TEACH_INSERT");
        assert_eq!(s.points.as_ref().unwrap().rows.len(), before_rows + 1);
        assert!(s.undo_ops());
        assert_eq!(s.point_snapshot(), teach_before);
    }

    #[test]
    fn static_validation_rejects_batches_empty_too_many_and_bad_names() {
        assert!(validate_ops(&[]).is_err());
        let too_many = vec![StudioOp::ClearObstacles; MAX_OPS_PER_TRANSACTION + 1];
        assert!(validate_ops(&too_many).is_err());
        assert!(
            StudioOp::RenamePoint {
                point_index: 0,
                name: "x".repeat(40)
            }
            .validate()
            .is_err()
        );
        assert!(
            StudioOp::AddBoxObstacle {
                center: [MAX_COORD_MM + 1.0, 0.0, 0.0],
                half_mm: 1.0
            }
            .validate()
            .is_err()
        );
        assert!(
            StudioOp::GenRectPath {
                center: [0.0; 3],
                width_mm: 0.0,
                height_mm: 1.0
            }
            .validate()
            .is_err()
        );
        assert!(
            StudioOp::MoveTcp {
                point_index: 0,
                target: Pose::new(0.0, 0.0, 0.0, 0.0, 0.0, MAX_ANGLE_DEG + 1.0)
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn ops_json_roundtrip_covers_all_variants() {
        let ops = vec![
            StudioOp::AddBoxObstacle {
                center: RECT_CENTER,
                half_mm: 25.0,
            },
            StudioOp::AddCylinderObstacle {
                center: [-250.0, -50.0, 200.0],
                radius_mm: 15.0,
                height_mm: 80.0,
            },
            StudioOp::ClearObstacles,
            StudioOp::MoveTcp {
                point_index: 1,
                target: Pose::new(
                    -413.188232,
                    308.232,
                    326.808,
                    180.123456,
                    -15.942293,
                    52.503461,
                ),
            },
            StudioOp::ToolDown { point_index: 0 },
            StudioOp::TeachCurrentTcp {
                name: "TEACH_APPEND".to_string(),
                insert_at: None,
            },
            StudioOp::TeachCurrentTcp {
                name: "TEACH_INS".to_string(),
                insert_at: Some(1),
            },
            StudioOp::GenRectPath {
                center: RECT_CENTER,
                width_mm: RECT_W,
                height_mm: RECT_H,
            },
            StudioOp::RenamePoint {
                point_index: 2,
                name: "RENAMED".to_string(),
            },
            StudioOp::DeletePoint { point_index: 3 },
            StudioOp::GenCirclePath {
                center: RECT_CENTER,
                radius_mm: 40.0,
                points: 8,
            },
            StudioOp::LoadPickPlaceDemo,
        ];
        let json = ops_to_json(&ops).expect("serialize ops");
        let back = ops_from_json(&json).expect("parse ops");
        assert_eq!(back.len(), ops.len(), "JSON 往返后操作条数一致");
        let va: serde_json::Value = serde_json::from_str(&ops_to_json(&ops).unwrap()).unwrap();
        let vb: serde_json::Value = serde_json::from_str(&ops_to_json(&back).unwrap()).unwrap();
        assert!(
            json_close(&va, &vb, 1e-9),
            "JSON 往返后操作逐字段一致（浮点容差 1e-9）\n原始：{va}\n回来：{vb}"
        );
        for (a, b) in ops.iter().zip(back.iter()) {
            assert_eq!(a.kind(), b.kind());
        }
    }

    fn json_close(a: &serde_json::Value, b: &serde_json::Value, tol: f64) -> bool {
        use serde_json::Value;
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
                (Some(fx), Some(fy)) => {
                    fx == fy || (fx - fy).abs() <= tol * (1.0 + fx.abs().max(fy.abs()))
                }
                _ => x == y,
            },
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| json_close(p, q, tol))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len()
                    && x.iter()
                        .all(|(k, v)| y.get(k).is_some_and(|w| json_close(v, w, tol)))
            }
            _ => a == b,
        }
    }

    #[test]
    fn ops_json_rejects_unknown_op_unknown_field_and_bad_types() {
        let errs = [
            (r#"[{"op":"Teleport"}]"#, "未知 op"),
            (r#"[{"op":"ClearObstacles","extra":1}]"#, "未知字段"),
            (r#"[{"op":"DeletePoint"}]"#, "缺字段"),
            (
                r#"[{"op":"AddBoxObstacle","center":[0,0,"x"],"half_mm":10}]"#,
                "必须是数字",
            ),
            (r#"[{"op":"DeletePoint","point_index":-1}]"#, "非负整数"),
            (r#"[{"op":"DeletePoint","point_index":1.5}]"#, "非负整数"),
            (r#"[]"#, "不能为空"),
            (r#"{}"#, "必须是操作数组"),
            (r#"[{"op":"LoadPickPlaceDemo","x":1}]"#, "未知字段"),
            (
                r#"[{"op":"MoveTcp","point_index":0,"target":{"x":0,"y":0,"z":0,"w":0,"p":0,"r":0,"extra":1}}]"#,
                "未知字段",
            ),
        ];
        for (text, needle) in errs {
            let err = ops_from_json(text).expect_err(&format!("必须拒绝：{text}"));
            assert!(
                err.contains(needle),
                "错误信息应包含 {needle:?}，实得 {err:?}"
            );
        }
    }

    #[test]
    fn ops_json_rejects_nan_and_oversized_dimensions() {
        // 程序层面的 NaN/Inf（JSON 里用字符串/非法字面量伪装也必须拒）。
        let bad_static = [
            StudioOp::AddBoxObstacle {
                center: [f64::NAN, 0.0, 0.0],
                half_mm: 10.0,
            },
            StudioOp::AddCylinderObstacle {
                center: [0.0; 3],
                radius_mm: f64::INFINITY,
                height_mm: 10.0,
            },
            StudioOp::GenCirclePath {
                center: [0.0; 3],
                radius_mm: 1.0e9,
                points: 8,
            },
        ];
        for op in &bad_static {
            assert!(op.validate().is_err(), "静态校验必须拒：{op:?}");
            assert!(
                ops_to_json(std::slice::from_ref(op)).is_err(),
                "序列化前必须拒：{op:?}"
            );
        }
        let bad_jsons = [
            (
                r#"[{"op":"AddBoxObstacle","center":[0,0,0],"half_mm":"NaN"}]"#,
                "必须是数字",
            ),
            (
                r#"[{"op":"AddBoxObstacle","center":[0,0,0],"half_mm":NaN}]"#,
                "解析失败",
            ),
            (
                r#"[{"op":"AddBoxObstacle","center":[0,0,0],"half_mm":1e9}]"#,
                "超过上界",
            ),
            (
                r#"[{"op":"AddBoxObstacle","center":[1e9,0,0],"half_mm":10}]"#,
                "超出上界",
            ),
            (
                r#"[{"op":"AddCylinderObstacle","center":[0,0,0],"radius_mm":5001,"height_mm":10}]"#,
                "超过上界",
            ),
            (
                r#"[{"op":"GenCirclePath","center":[0,0,200],"radius_mm":5001,"points":8}]"#,
                "超过上界",
            ),
            (
                r#"[{"op":"GenCirclePath","center":[0,0,200],"radius_mm":50,"points":2}]"#,
                "少于下界",
            ),
            (
                r#"[{"op":"GenCirclePath","center":[0,0,200],"radius_mm":50,"points":65}]"#,
                "超过上界",
            ),
        ];
        for (text, needle) in bad_jsons {
            let err = ops_from_json(text).expect_err(&format!("必须拒绝：{text}"));
            assert!(
                err.contains(needle),
                "错误信息应包含 {needle:?}，实得 {err:?}"
            );
        }
    }

    #[test]
    fn delete_point_op_deletes_and_out_of_bounds_rolls_back() {
        let mut s = studio();
        let before_snapshot = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_follow = s.follow_traj;
        let before_diff = s.export_diff_lines();
        let before_rows = s.points.as_ref().unwrap().rows.len();
        assert!(before_rows >= 2);
        let removed_name = s.points.as_ref().unwrap().rows[1].name.clone();

        assert_eq!(
            s.apply_ops(&[StudioOp::DeletePoint { point_index: 1 }])
                .expect("delete middle row"),
            1
        );
        assert_eq!(s.points.as_ref().unwrap().rows.len(), before_rows - 1);
        assert!(
            !s.points
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .any(|r| r.name == removed_name)
        );
        assert_eq!(s.op_undo_depth(), 1);
        assert!(s.undo_ops());
        assert_same_visible_state(
            &s,
            &before_snapshot,
            &before_labels,
            &before_joints,
            before_follow,
            0,
            1,
            &before_diff,
        );

        // 越界拒绝：状态/撤销栈/导出 diff 零变化。
        let stable = s.point_snapshot();
        let stable_labels = labels(&s);
        let stable_joints = s.joints.clone();
        let stable_diff = s.export_diff_lines();
        assert!(
            s.apply_ops(&[StudioOp::DeletePoint { point_index: 9999 }])
                .is_err()
        );
        assert_eq!(s.point_snapshot(), stable);
        assert_eq!(labels(&s), stable_labels);
        assert_eq!(s.joints, stable_joints);
        assert_eq!(s.op_undo_depth(), 0);
        assert_eq!(s.export_diff_lines(), stable_diff);

        // 最后一行的删除也被拒绝且零污染。
        let n = s.points.as_ref().unwrap().rows.len();
        let deletable = n - 1;
        let ops: Vec<StudioOp> = (0..deletable)
            .map(|_| StudioOp::DeletePoint { point_index: 1 })
            .collect();
        assert_eq!(
            s.apply_ops(&ops).expect("delete down to one row"),
            deletable
        );
        assert_eq!(s.points.as_ref().unwrap().rows.len(), 1);
        let one_snapshot = s.point_snapshot();
        let one_diff = s.export_diff_lines();
        let depth_before_last = s.op_undo_depth();
        assert!(
            s.apply_ops(&[StudioOp::DeletePoint { point_index: 0 }])
                .is_err()
        );
        assert_eq!(s.point_snapshot(), one_snapshot);
        assert_eq!(s.export_diff_lines(), one_diff);
        assert_eq!(s.op_undo_depth(), depth_before_last);
    }

    #[test]
    fn gen_circle_path_creates_closed_tool_down_circle_with_unique_names() {
        let mut s = studio();
        let before_snapshot = s.point_snapshot();
        let before_rows = s.points.as_ref().unwrap().rows.len();
        let center = RECT_CENTER;
        let radius = 40.0;
        let samples = 8usize;
        assert_eq!(
            s.apply_ops(&[StudioOp::GenCirclePath {
                center,
                radius_mm: radius,
                points: samples,
            }])
            .expect("circle path"),
            1
        );
        let rows = &s.points.as_ref().unwrap().rows;
        assert_eq!(
            rows.len(),
            before_rows + samples + 1,
            "采样点数 + 闭合回起点"
        );
        let generated = &rows[before_rows..];
        assert!(generated.iter().all(|r| r.tcp_wpr == TOOL_DOWN_WPR));
        assert!(
            generated
                .iter()
                .all(|r| r.joints.iter().all(|v| v.is_finite()))
        );
        for r in generated {
            assert_eq!(r.tcp[2], center[2]);
            let dx = r.tcp[0] - center[0];
            let dy = r.tcp[1] - center[1];
            let r_actual = (dx * dx + dy * dy).sqrt();
            assert!(
                (r_actual - radius).abs() < 1e-6,
                "点在圆上：半径 {r_actual} vs {radius}"
            );
        }
        let d_close = ((generated[0].tcp[0] - generated[samples].tcp[0]).powi(2)
            + (generated[0].tcp[1] - generated[samples].tcp[1]).powi(2))
        .sqrt();
        assert!(d_close < 1e-6, "闭合点回到起点（偏差 {d_close}mm）");
        let mut names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        names.sort_unstable();
        let total = names.len();
        names.dedup();
        assert_eq!(names.len(), total, "生成点名不得与现有点位重名");
        assert!(s.undo_ops());
        assert_eq!(s.point_snapshot(), before_snapshot);
    }

    #[test]
    fn gen_circle_path_rejects_radius_and_point_count_atomically() {
        let mut s = studio();
        let before_points = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_diff = s.export_diff_lines();
        let bad_batches = [
            vec![StudioOp::GenCirclePath {
                center: RECT_CENTER,
                radius_mm: 0.0,
                points: 8,
            }],
            vec![StudioOp::GenCirclePath {
                center: RECT_CENTER,
                radius_mm: MAX_PATH_DIM_MM + 1.0,
                points: 8,
            }],
            vec![StudioOp::GenCirclePath {
                center: RECT_CENTER,
                radius_mm: 40.0,
                points: MIN_CIRCLE_POINTS - 1,
            }],
            vec![StudioOp::GenCirclePath {
                center: RECT_CENTER,
                radius_mm: 40.0,
                points: MAX_CIRCLE_POINTS + 1,
            }],
            vec![StudioOp::GenCirclePath {
                center: [f64::NAN, 0.0, 200.0],
                radius_mm: 40.0,
                points: 8,
            }],
        ];
        for (i, batch) in bad_batches.iter().enumerate() {
            assert!(
                s.apply_ops(batch).is_err(),
                "越界圆弧批次 #{i} 必须拒绝：{batch:?}"
            );
            assert_same_visible_state(
                &s,
                &before_points,
                &before_labels,
                &before_joints,
                s.follow_traj,
                0,
                0,
                &before_diff,
            );
        }
    }

    #[test]
    fn load_pick_place_demo_builds_two_obstacles_and_six_ik_points() {
        let mut s = studio();
        let before_points = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_diff = s.export_diff_lines();
        assert_eq!(
            s.apply_ops(&[StudioOp::LoadPickPlaceDemo]).expect("demo"),
            1
        );
        assert_eq!(s.obstacles.len(), 2, "合成箱体 + 托盘两个障碍");
        assert!(s.obstacles.iter().any(|o| o.label().starts_with("box@")));
        assert!(
            s.obstacles
                .iter()
                .any(|o| o.label().starts_with("cylinder@"))
        );
        assert_eq!(s.op_undo_depth(), 1);
        let rows = s.points.as_ref().unwrap().rows.clone();
        assert_eq!(rows.len(), 6, "6 点位取放演示");
        assert_eq!(rows[0].name, "PICK_HOVER");
        assert_eq!(rows[1].name, "PICK_DOWN");
        assert_eq!(rows[5].name, "PLACE_RETREAT");
        assert_eq!(s.points.as_ref().unwrap().program_name, "PICKPLACE01");
        assert!(s.points.as_ref().unwrap().export_diff_lines().is_empty());
        let model = s.model.as_ref().unwrap();
        let prepared = rgx_kin::fk::PreparedModel::new(&model.model);
        for row in &rows {
            assert!(row.joints.iter().all(|v| v.is_finite()));
            assert_eq!(row.tcp_wpr, TOOL_DOWN_WPR);
            // 真实 FK/IK：关节角回代 FK 必须落在目标 TCP 上。
            let fk_pose = rgx_kin::fk::forward(&model.model, &row.joints)
                .expect("FK")
                .tcp_pose();
            let dist = ((fk_pose.x - row.tcp[0]).powi(2)
                + (fk_pose.y - row.tcp[1]).powi(2)
                + (fk_pose.z - row.tcp[2]).powi(2))
            .sqrt();
            assert!(dist < 0.5, "{} 的 IK 解 FK 残差 {dist}mm 过大", row.name);
            // 真实碰撞：走 evaluate_live_ik_with_prepared + rgx-geom 障碍物。
            let target = Pose::new(
                row.tcp[0],
                row.tcp[1],
                row.tcp[2],
                row.tcp_wpr[0],
                row.tcp_wpr[1],
                row.tcp_wpr[2],
            );
            let report = crate::studio::evaluate_live_ik_with_prepared(
                &model.model,
                &prepared,
                &s.obstacles,
                &target,
                row.joints,
                &crate::studio::LiveIkOptions::default(),
            )
            .expect("live ik");
            assert!(
                report.collision.is_clear(),
                "{} 演示点应避开障碍，实得 {:?}",
                row.name,
                report.collision
            );
            assert!(report.fk_pos_err_mm.unwrap_or(f64::INFINITY) < 0.5);
        }
        // 障碍确实可碰撞（不是空壳）：箱体/托盘中心命中 TCP 标记球。
        assert!(
            s.obstacles
                .iter()
                .any(|o| o.tcp_hits([-380.0, 0.0, 150.0]).unwrap_or(false))
        );
        assert!(
            s.obstacles
                .iter()
                .any(|o| o.tcp_hits([-240.0, 0.0, 140.0]).unwrap_or(false))
        );
        // 1 次 undo 完整回滚（含点位表与障碍列表）。
        assert!(s.undo_ops());
        assert_same_visible_state(
            &s,
            &before_points,
            &before_labels,
            &before_joints,
            s.follow_traj,
            0,
            1,
            &before_diff,
        );
    }

    #[test]
    fn load_pick_place_demo_requires_model_and_keeps_state_on_failure() {
        let mut s = Studio::new();
        let before_points = s.point_snapshot();
        let before_labels = labels(&s);
        let before_joints = s.joints.clone();
        let before_diff = s.export_diff_lines();
        assert!(s.apply_ops(&[StudioOp::LoadPickPlaceDemo]).is_err());
        assert_same_visible_state(
            &s,
            &before_points,
            &before_labels,
            &before_joints,
            s.follow_traj,
            0,
            0,
            &before_diff,
        );
        assert!(!s.undo_ops());
    }
}
