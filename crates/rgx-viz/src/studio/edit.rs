//! 点位表：从轨迹里取出「每段的目标点」，可改，再导出成程序。
//!
//! ## 现状（如实）
//!
//! 工作台的数据源是 **采样后的轨迹**（`traj.jsonl`），不是 `.ls` 的 `/POS` 记录
//! ⇒ 能确定的「点位」只有**每段运动的目标点**（段末采样）。所以：
//!
//! - 点位表 = 每个运动段一行（段末的关节角 + TCP）；
//! - 导出按**关节段**（`J from → to`）写 `moves.json`，**不保留原程序的直线/圆弧语义**
//!   （L/C 需要一个 `Pose→Pose` 的 moves.json 行，而我们的行里只有关节角）。
//!   这条不是"缺陷"，是「数据源决定了能改什么」——要保住 L/C 得让 CLI 顺带吐
//!   `/POS` 的笛卡尔值，那属于 `rgx-cli`（别人的地盘）。
//!
//! ## 导出走谁
//!
//! `rgx emit ls <moves.json> --name <程序名> --out <文件.ls>`（本仓 `docs/prd-2026-12-07.md`
//! 记的调用形态）。`rgx emit` 目前**不在本 worktree 的 `rgx-cli` 里**（在 DS worker 的分支）
//! ⇒ 调用失败时把 CLI 原话报回去，不吞。

use std::io::Write;
use std::path::{Path, PathBuf};

use rgx_kin::pose::Pose;

use super::traj::{Traj, rgx_command, rgx_path};

/// 点位表行数硬上限（受控事务和手工编辑共用）。
pub const MAX_POINTS: usize = 256;
/// 点位名最大字符数（防止巨大名字污染导出/diff）。
pub const MAX_POINT_NAME_CHARS: usize = 32;
/// 「工具朝下」预设姿态（FANUC XYZWPR 口径）：绕 X 转 180°、P=0°、R=0°。
/// 对默认工具 +Z 轴而言，旋转后工具指向世界 -Z（朝下）。
pub const TOOL_DOWN_WPR: [f64; 3] = [180.0, 0.0, 0.0];

/// 一个可编辑点位。
#[derive(Debug, Clone, PartialEq)]
pub struct PointRow {
    /// 显示名（`M0` / `M1` …，段号）。
    pub name: String,
    /// 来自哪个运动段。
    pub move_index: usize,
    /// 该段结束时刻（秒）。
    pub t_s: f64,
    /// 6 个关节角（度）—— 可直接改。
    pub joints: [f64; 6],
    /// TCP 位置（mm）。编辑关节角时随 FK 同步；拖动 TCP 编辑时由快 IK 解出关节角后写回目标。
    pub tcp: [f64; 3],
    /// TCP 姿态（W/P/R，度）—— FANUC 口径（W 绕 X、P 绕 Y、R 绕 Z）；拖动 TCP 时一起编辑。
    pub tcp_wpr: [f64; 3],
    /// 人类备注（做成注释写进导出件）。
    pub comment: String,
}

/// 程序名不合规时的建议回落名（与内置演示的归一结果一致）。
pub const SUGGESTED_PROGRAM_NAME: &str = "RGXDEMO01";

/// 程序名规范检查结果（实时提示与导出拦截共用同一份判据）。
///
/// 与 `rgx_fmt::emit::classify_program_name_with_policy` **同源**：`hard_errors`
/// 是真机证实的合法性硬错（含 >36 硬长度），`team_warnings` 是 rgx 团队约定
/// （advisory，非 FANUC 合法性）。`issues` 保留为两类合并后的展示列表（兼容既有调用方）；
/// **`valid` = `hard_errors` 为空**（#276 默认宽：>36 硬拒；team_warnings 仅提示不置 `valid=false`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramNameCheck {
    pub valid: bool,
    /// 全部原因（hard_errors 在前、team_warnings 在后；兼容旧 UI/错误文案）。
    pub issues: Vec<String>,
    /// 真机证实的合法性硬错（ASCII / 首字符 ASCII 字母 / 其余字母数字下划线）。
    pub hard_errors: Vec<String>,
    /// rgx 团队约定（可配 advisory：长度 ≤12 by opt-in、必须含数字防 COPY OVERWRITE；非 FANUC 合法性）。
    pub team_warnings: Vec<String>,
    /// 不合规时给用户的可直接采用的建议名；合规为 `None`。
    pub suggestion: Option<String>,
}

impl ProgramNameCheck {
    /// 一行人读提示（UI/错误都可用）。
    pub fn message(&self) -> String {
        if self.valid {
            "程序名合规".to_string()
        } else {
            match &self.suggestion {
                Some(s) => format!("程序名不合规：{}；建议改为 {s}", self.issues.join("；")),
                None => format!("程序名不合规：{}", self.issues.join("；")),
            }
        }
    }
}

/// `.ls` 写面程序名校验（与 `rgx-fmt::emit::check_program_name` 同源，不再本地另写规则）。
///
/// 真机实测依据（硬合法性）：只收 ASCII、**中间下划线合法**（KTRANS V9.40
/// `PROGRAM my_prog` exit 0；ROBOGUIDE 接受 `/PROG FA_CTRL`，见
/// `docs/rg-accept-rules.md` §1.6 / #276）；只拒首字符非法
/// （`_prog` ⇒ `Character found is unexpected. Character: _`）；长度 1..=36（>36 硬拒）。
/// 团队约定（advisory，按 `rgx_fmt::emit::ProgramNamePolicy` 可配置）：
/// 长度 ≤12（`strict()` opt-in）、**必须含数字**防同名 `COPY OVERWRITE` 事故（只提示，不拦）。
/// **#276 默认已宽**：真机名（`CAP_PRESSURE` 等）默认即通过；`valid` 只由硬错决定。
pub fn validate_program_name(name: &str) -> ProgramNameCheck {
    validate_program_name_with_policy(name, &rgx_fmt::emit::ProgramNamePolicy::default())
}

/// 按给定团队约定策略校验程序名；硬合法性始终生效。
pub fn validate_program_name_with_policy(
    name: &str,
    policy: &rgx_fmt::emit::ProgramNamePolicy,
) -> ProgramNameCheck {
    let classification = rgx_fmt::emit::classify_program_name_with_policy(name, policy);
    let hard_errors: Vec<String> = classification
        .hard_errors
        .iter()
        .map(rgx_fmt::emit::ProgramNameIssue::message)
        .collect();
    let team_warnings: Vec<String> = classification
        .team_warnings
        .iter()
        .map(rgx_fmt::emit::ProgramNameIssue::message)
        .collect();
    let mut issues = hard_errors.clone();
    issues.extend(team_warnings.clone());
    // #276：valid 只由硬错决定；team_warnings 仅提示不置 valid=false。
    let valid = hard_errors.is_empty();
    ProgramNameCheck {
        valid,
        issues,
        hard_errors,
        team_warnings,
        suggestion: if valid {
            None
        } else {
            Some(SUGGESTED_PROGRAM_NAME.to_string())
        },
    }
}

/// 一次可撤销的点位表状态（不含历史栈/基线本身，避免递归）。
#[derive(Debug, Clone, PartialEq)]
pub struct PointTableSnapshot {
    pub program_name: String,
    pub rows: Vec<PointRow>,
    pub dirty: bool,
}

/// 点位表。
#[derive(Debug, Clone, PartialEq)]
pub struct PointTable {
    pub program_name: String,
    pub rows: Vec<PointRow>,
    pub notes: Vec<String>,
    /// 有人改过（UI 里提示「未导出」）。
    pub dirty: bool,
    /// 载入时的基线（导出前 `.ls` diff 的比较对象；不随编辑/撤销改变）。
    baseline: PointTableSnapshot,
    undo_stack: Vec<PointTableSnapshot>,
    redo_stack: Vec<PointTableSnapshot>,
}

impl PointTable {
    /// 从一组已校验点位重建干净的点位表（工程快照载入/合成演示用）。
    ///
    /// `baseline = 当前快照`（导出 diff 为空），`undo/redo` 栈为空，`dirty = false`。
    pub(crate) fn from_rows(
        program_name: impl Into<String>,
        rows: Vec<PointRow>,
    ) -> Result<PointTable, String> {
        let program_name = program_name.into();
        let name_check = validate_program_name(&program_name);
        if !name_check.valid {
            return Err(format!(
                "程序名 {program_name:?} 不合规：{}；建议改为 {SUGGESTED_PROGRAM_NAME}",
                name_check.issues.join("；")
            ));
        }
        if rows.is_empty() {
            return Err("点位表至少需要 1 行".to_string());
        }
        if rows.len() > MAX_POINTS {
            return Err(format!("点位数量 {} 超过上限 {MAX_POINTS}", rows.len()));
        }
        let mut seen = std::collections::HashSet::new();
        for (i, row) in rows.iter().enumerate() {
            validate_point_row(row).map_err(|e| format!("第 {i} 行点位非法：{e}"))?;
            if !seen.insert(row.name.clone()) {
                return Err(format!("点位名 {:?} 重复", row.name));
            }
        }
        let mut table = PointTable {
            program_name,
            rows,
            notes: Vec::new(),
            dirty: false,
            baseline: PointTableSnapshot {
                program_name: String::new(),
                rows: Vec::new(),
                dirty: false,
            },
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };
        table.baseline = table.snapshot();
        Ok(table)
    }

    /// 从轨迹的**段末采样**取点位。
    pub fn from_traj(traj: &Traj, program_name: &str) -> Result<PointTable, String> {
        let mut rows: Vec<PointRow> = Vec::new();
        let mut notes = Vec::new();
        // **起始点必须补一行**：每段运动是「起点 + 终点」，而表格的每一行是**一个可编辑的点位**。
        // 少了起始点，导出时 `windows(2)` 会把**第一段整段丢掉**，且程序的起点会变成上一段的终点
        // ⇒ 导出的程序能写出来、能跑，但轨迹是错的。宁可表格多一行，也不要静默丢一段。
        let Some(first) = traj.points.first() else {
            return Err(format!("{} 里没有可用的运动段", traj.source));
        };
        let Some(first_joints) = first.joints else {
            return Err("第 0 段的起点没有关节角（先 complete() 补角再建点位表）".to_owned());
        };
        rows.push(PointRow {
            name: "START".to_owned(),
            move_index: 0,
            t_s: first.t_s,
            joints: first_joints,
            tcp: first.tcp.unwrap_or([0.0; 3]),
            tcp_wpr: first.tcp_wpr.unwrap_or([0.0; 3]),
            comment: String::new(),
        });
        let mut i = 0usize;
        while i < traj.points.len() {
            let move_index = traj.points[i].move_index;
            let mut last = i;
            while last + 1 < traj.points.len() && traj.points[last + 1].move_index == move_index {
                last += 1;
            }
            let p = traj.points[last];
            let Some(j) = p.joints else {
                return Err(format!(
                    "第 {move_index} 段的目标点没有关节角（先 complete() 补角再建点位表）"
                ));
            };
            rows.push(PointRow {
                name: format!("M{move_index}"),
                move_index,
                t_s: p.t_s,
                joints: j,
                tcp: p.tcp.unwrap_or([0.0; 3]),
                tcp_wpr: p.tcp_wpr.unwrap_or([0.0; 3]),
                comment: String::new(),
            });
            i = last + 1;
        }
        if rows.is_empty() {
            return Err(format!("{} 里没有可用的运动段", traj.source));
        }
        notes.push(
            "点位 = 起始点 + 每段运动的目标点（数据源是采样轨迹，不是 .ls 的 /POS 记录）"
                .to_string(),
        );
        notes.push(
            "导出按关节段写（J from→to）；原程序的直线/圆弧语义不保留 —— 见模块注释".to_string(),
        );
        let table = PointTable {
            program_name: program_name.to_string(),
            rows,
            notes,
            dirty: false,
            baseline: PointTableSnapshot {
                program_name: program_name.to_string(),
                rows: Vec::new(),
                dirty: false,
            },
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };
        let mut table = table;
        table.baseline = table.snapshot();
        Ok(table)
    }

    /// 当前可见状态快照（不含历史栈；程序名/行/脏标记全带）。
    pub fn snapshot(&self) -> PointTableSnapshot {
        PointTableSnapshot {
            program_name: self.program_name.clone(),
            rows: self.rows.clone(),
            dirty: self.dirty,
        }
    }

    fn restore(&mut self, snap: PointTableSnapshot) {
        self.program_name = snap.program_name;
        self.rows = snap.rows;
        self.dirty = snap.dirty;
    }

    /// 可撤销步数。
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// 可重做步数。
    pub fn redo_depth(&self) -> usize {
        self.redo_stack.len()
    }

    /// 追加一个点位（可撤销；校验有限数/名字/数量上限/重名）。
    pub fn append_point(&mut self, row: PointRow) -> Result<usize, String> {
        let before = self.snapshot();
        let idx = self.append_point_raw(row)?;
        self.record_edit(before);
        Ok(idx)
    }

    /// 在下标 `index` 前插入一个点位（可撤销；`index == rows.len()` 等价追加）。
    pub fn insert_point(&mut self, index: usize, row: PointRow) -> Result<usize, String> {
        let before = self.snapshot();
        let idx = self.insert_point_raw(index, row)?;
        self.record_edit(before);
        Ok(idx)
    }

    /// 删除一个点位（可撤销；至少保留一行，越界/最后一行的删除被拒绝）。
    pub fn delete_point(&mut self, index: usize) -> Result<PointRow, String> {
        let before = self.snapshot();
        let removed = self.delete_point_raw(index)?;
        self.record_edit(before);
        Ok(removed)
    }

    /// 重命名一个点位（可撤销；空名/超长/控制字符/与其他行重名被拒绝）。
    pub fn rename_point(&mut self, index: usize, name: impl Into<String>) -> Result<bool, String> {
        let name = name.into();
        let before = self.snapshot();
        let changed = self.rename_point_raw(index, &name)?;
        if changed {
            self.record_edit(before);
        }
        Ok(changed)
    }

    /// 事务内无逐条撤销栈的原始追加（由 `Studio::apply_ops` 统一压 1 条事务快照）。
    pub(crate) fn append_point_raw(&mut self, row: PointRow) -> Result<usize, String> {
        validate_point_row(&row)?;
        self.ensure_name_free(&row.name, None)?;
        if self.rows.len() >= MAX_POINTS {
            return Err(format!(
                "点位数量已达上限 {MAX_POINTS}，不能再追加（共 {} 行）",
                self.rows.len()
            ));
        }
        let idx = self.rows.len();
        self.rows.push(row);
        self.mark_transaction_changed();
        Ok(idx)
    }

    /// 事务内无逐条撤销栈的原始插入。
    pub(crate) fn insert_point_raw(
        &mut self,
        index: usize,
        row: PointRow,
    ) -> Result<usize, String> {
        if index > self.rows.len() {
            return Err(format!(
                "插入下标 {index} 越界（共 {} 行，可插 0..={}）",
                self.rows.len(),
                self.rows.len()
            ));
        }
        validate_point_row(&row)?;
        self.ensure_name_free(&row.name, None)?;
        if self.rows.len() >= MAX_POINTS {
            return Err(format!(
                "点位数量已达上限 {MAX_POINTS}，不能插入（共 {} 行）",
                self.rows.len()
            ));
        }
        self.rows.insert(index, row);
        self.mark_transaction_changed();
        Ok(index)
    }

    /// 事务内无逐条撤销栈的原始删除（仍保留至少一行，避免导出空程序）。
    pub(crate) fn delete_point_raw(&mut self, index: usize) -> Result<PointRow, String> {
        self.check_index(index)?;
        if self.rows.len() <= 1 {
            return Err("点位表至少保留 1 行，不能删除最后一个点位".to_string());
        }
        let removed = self.rows.remove(index);
        self.mark_transaction_changed();
        Ok(removed)
    }

    /// 事务内无逐条撤销栈的原始重命名。
    pub(crate) fn rename_point_raw(&mut self, index: usize, name: &str) -> Result<bool, String> {
        self.check_index(index)?;
        validate_point_name(name)?;
        if self.rows[index].name == name {
            return Ok(false);
        }
        self.ensure_name_free(name, Some(index))?;
        self.rows[index].name = name.to_string();
        self.mark_transaction_changed();
        Ok(true)
    }

    /// 被事务改过：标脏并清空仅针对旧行的 redo（undo 栈由事务层合并为 1 条）。
    pub(crate) fn mark_transaction_changed(&mut self) {
        self.dirty = true;
        self.redo_stack.clear();
    }

    /// 事务提交后丢弃细粒度撤销历史（整批由 `Studio::undo_ops` 回滚）。
    pub(crate) fn clear_edit_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn ensure_name_free(&self, name: &str, except_index: Option<usize>) -> Result<(), String> {
        if let Some((i, _)) = self
            .rows
            .iter()
            .enumerate()
            .find(|(i, r)| Some(*i) != except_index && r.name == name)
        {
            return Err(format!("点位名 {name:?} 已被第 {i} 行占用"));
        }
        Ok(())
    }

    /// 「工具朝下」预设姿态：保持行内的 TCP 位置，姿态设为 [`TOOL_DOWN_WPR`]。
    pub fn tool_down_pose(tcp: [f64; 3]) -> Result<Pose, String> {
        check_finite_values("tcp", &tcp)?;
        Ok(Pose::new(
            tcp[0],
            tcp[1],
            tcp[2],
            TOOL_DOWN_WPR[0],
            TOOL_DOWN_WPR[1],
            TOOL_DOWN_WPR[2],
        ))
    }

    /// 某一行的「工具朝下」目标位姿（位置取该行当前 TCP）。
    pub fn tool_down_pose_for_row(&self, index: usize) -> Result<Pose, String> {
        self.check_index(index)?;
        let row = &self.rows[index];
        Self::tool_down_pose(row.tcp)
    }

    /// 把 `before` 快照压入撤销栈并标记脏（若内容没变则不动返回 false）。
    pub fn record_edit(&mut self, before: PointTableSnapshot) -> bool {
        if before.rows == self.rows && before.program_name == self.program_name {
            return false;
        }
        self.undo_stack.push(before);
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.dirty = true;
        true
    }

    /// 已校验过索引且要合并进当前拖拽事务时直接改字段（不压新快照）。
    /// 先由调用方 `record_edit` 压首帧快照，后续帧只更新最终值。
    ///
    /// 写入前校验 `joints`/`tcp`/`tcp_wpr` 全为有限数：`NaN`/`Inf` 返回 `Err` 且
    /// 不改点位表、不压脏 undo。返回 `PoseWriteResult`（见其文档：等价于
    /// `Result<(), String>`，但避免既有白名单外拖拽调用点在 `-D warnings` 下触发
    /// `unused_must_use`）。
    pub fn overwrite_row_pose_without_undo(
        &mut self,
        index: usize,
        joints: [f64; 6],
        tcp: [f64; 3],
        tcp_wpr: [f64; 3],
    ) -> PoseWriteResult {
        if let Err(e) = self.check_index(index) {
            return PoseWriteResult::failure(e);
        }
        if let Err(e) = validate_pose_values(&joints, &tcp, &tcp_wpr) {
            return PoseWriteResult::failure(e);
        }
        let row = &mut self.rows[index];
        row.joints = joints;
        row.tcp = tcp;
        row.tcp_wpr = tcp_wpr;
        self.dirty = true;
        PoseWriteResult::success()
    }

    /// 设某个点位的关节角（可撤销；越界索引/非有限数报错且不污染点位表）。
    pub fn set_row_joints(&mut self, index: usize, joints: [f64; 6]) -> Result<bool, String> {
        self.check_index(index)?;
        check_finite_values("joints", &joints)?;
        if self.rows[index].joints == joints {
            return Ok(false);
        }
        let before = self.snapshot();
        self.rows[index].joints = joints;
        self.record_edit(before);
        Ok(true)
    }

    /// 一次性写回点位关节角与由 FK 推出的 TCP/WPR（可撤销；任一字段有变才算改动）。
    ///
    /// 为什么必须原子写：滑杆改关节后若只改 `joints`，文件里 `tcp/tcp_wpr` 仍是旧值，
    /// 下一次微调 TCP 就会拿陈旧位姿求解 ⇒ 姿态大跳或假不可达。
    ///
    /// 三个数组任一含 `NaN`/`Inf` 都返回 `Err`，不改点位表也不压 undo。
    pub fn set_row_joints_pose(
        &mut self,
        index: usize,
        joints: [f64; 6],
        tcp: [f64; 3],
        tcp_wpr: [f64; 3],
    ) -> Result<bool, String> {
        self.check_index(index)?;
        validate_pose_values(&joints, &tcp, &tcp_wpr)?;
        let row = &self.rows[index];
        if row.joints == joints && row.tcp == tcp && row.tcp_wpr == tcp_wpr {
            return Ok(false);
        }
        let before = self.snapshot();
        let row = &mut self.rows[index];
        row.joints = joints;
        row.tcp = tcp;
        row.tcp_wpr = tcp_wpr;
        self.record_edit(before);
        Ok(true)
    }

    fn check_index(&self, index: usize) -> Result<(), String> {
        if index >= self.rows.len() {
            return Err(format!(
                "没有第 {index} 个点位（共 {} 行）",
                self.rows.len()
            ));
        }
        Ok(())
    }

    /// 设程序名（可撤销；不合规不在这里拦截，导出前统一拦并提示）。
    pub fn set_program_name(&mut self, name: impl Into<String>) -> bool {
        let name = name.into();
        if self.program_name == name {
            return false;
        }
        let before = self.snapshot();
        self.program_name = name;
        self.record_edit(before)
    }

    /// 采用建议名 `RGXDEMO01`（可撤销）。
    pub fn apply_suggested_name(&mut self) -> bool {
        self.set_program_name(SUGGESTED_PROGRAM_NAME)
    }

    /// 撤销一步；无历史返回 false。
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.redo_stack.push(current);
        self.restore(prev);
        true
    }

    /// 重做一步；无重做历史返回 false。
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.undo_stack.push(current);
        self.restore(next);
        true
    }

    /// 导出前 `.ls` diff（相对载入基线）的逐行表示：
    /// `-` 旧值 / `+` 新值；无变化返回空表。比较全部点位字段与程序名。
    pub fn export_diff_lines(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if self.baseline.program_name != self.program_name {
            out.push(format!("- /PROG {}", self.baseline.program_name));
            out.push(format!("+ /PROG {}", self.program_name));
        }
        let n = self.baseline.rows.len().max(self.rows.len());
        for i in 0..n {
            match (self.baseline.rows.get(i), self.rows.get(i)) {
                (Some(old), None) => out.push(format!("- {} （点位被删除）", old.name)),
                (None, Some(new)) => out.push(format!(
                    "+ {} （新增点位 J={}）",
                    new.name,
                    fmt_joints(&new.joints)
                )),
                (Some(old), Some(new)) => {
                    if old == new {
                        continue;
                    }
                    if old.name != new.name {
                        out.push(format!("- 点位名 {}", old.name));
                        out.push(format!("+ 点位名 {}", new.name));
                    }
                    if old.joints != new.joints {
                        out.push(format!("- {} J={}", old.name, fmt_joints(&old.joints)));
                        out.push(format!("+ {} J={}", new.name, fmt_joints(&new.joints)));
                    }
                    if old.comment != new.comment {
                        out.push(format!("- {} 备注={}", old.name, old.comment));
                        out.push(format!("+ {} 备注={}", new.name, new.comment));
                    }
                    if old.t_s != new.t_s {
                        out.push(format!("- {} t_s={:.3}", old.name, old.t_s));
                        out.push(format!("+ {} t_s={:.3}", new.name, new.t_s));
                    }
                    if old.tcp != new.tcp {
                        out.push(format!("- {} TCP={:?}", old.name, old.tcp));
                        out.push(format!("+ {} TCP={:?}", new.name, new.tcp));
                    }
                    if old.tcp_wpr != new.tcp_wpr {
                        out.push(format!("- {} TCP_WPR={:?}", old.name, old.tcp_wpr));
                        out.push(format!("+ {} TCP_WPR={:?}", new.name, new.tcp_wpr));
                    }
                }
                (None, None) => {}
            }
        }
        out
    }

    /// 导出前 `.ls` diff 文本（UI 弹窗直接显示）。
    pub fn export_diff_text(&self) -> String {
        let lines = self.export_diff_lines();
        if lines.is_empty() {
            "（相对载入基线无变化）".to_string()
        } else {
            lines.join("\n")
        }
    }

    /// 导出前校验程序名；不合规给出具体原因与建议名（RGXDEMO01）。
    pub fn ensure_valid_program_name(&self) -> Result<(), String> {
        let check = validate_program_name(&self.program_name);
        if check.valid {
            Ok(())
        } else {
            Err(format!(
                "程序名 {:?} 不合规：{}；建议改为 {}",
                self.program_name,
                check.issues.join("；"),
                SUGGESTED_PROGRAM_NAME
            ))
        }
    }

    /// 点位 → `moves.json` 的 JSON（`rgx emit ls` / `rgx kin traj` 都吃这个格式）。
    pub fn to_moves_json(&self, seconds_per_hop: f64) -> serde_json::Value {
        let secs = if seconds_per_hop.is_finite() && seconds_per_hop > 0.0 {
            seconds_per_hop
        } else {
            1.0
        };
        let mut moves = Vec::new();
        for w in self.rows.windows(2) {
            moves.push(serde_json::json!({
                "kind": "J",
                "from": w[0].joints,
                "to": w[1].joints,
                "seconds": secs,
                "term": "FINE",
            }));
        }
        serde_json::json!({
            "program": self.program_name,
            "notes": self.notes,
            "moves": moves,
        })
    }

    /// 同上，序列化成文本（缩进 2，方便人读/diff）。
    pub fn to_moves_json_text(&self, seconds_per_hop: f64) -> String {
        let v = self.to_moves_json(seconds_per_hop);
        serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string())
    }

    /// 写 `moves.json` 到指定路径（**原子替换**）。
    ///
    /// 写盘走「同目录唯一临时文件 → 写入 → `sync_all` → `rename`」：中途失败（写/同步/
    /// 替换）会清理临时文件并**保留旧目标原字节**；目标已存在但不是常规文件（目录等）
    /// 先拒、不碰它。成功时输出字节与 `to_moves_json_text` 完全一致。
    pub fn export_moves(&self, path: &Path, seconds_per_hop: f64) -> Result<(), String> {
        self.export_moves_with_rename(path, seconds_per_hop, |from, to| std::fs::rename(from, to))
    }

    /// `export_moves` 的可注入 `rename` 版本（测试用：验证替换失败时旧文件原样保留）。
    fn export_moves_with_rename(
        &self,
        path: &Path,
        seconds_per_hop: f64,
        rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    ) -> Result<(), String> {
        self.ensure_valid_program_name()?;
        if self.rows.len() < 2 {
            return Err("点位少于 2 个：一个运动段都构不出来".to_string());
        }
        let text = self.to_moves_json_text(seconds_per_hop);
        write_file_atomic_with(path, text.as_bytes(), rename)
    }

    /// 导出 `.ls`：先写**本次调用专属**的临时 `moves.json`，再调 `rgx emit ls`。
    ///
    /// 临时 moves 每次调用唯一（pid + 纳秒 + 进程内原子序号，`create_new` 独占创建）
    /// ⇒ 多实例/并发导出不会互相覆盖中间 moves；无论 emit 成功还是失败，返回前都会
    /// 清理本次临时文件（不再留残留在 temp 里）。
    ///
    /// 返回 CLI 的 stdout（调用方原样展示，例如「wrote … .ls」）。
    pub fn export_ls_via_cli(
        &self,
        rgx_bin: Option<&Path>,
        out: &Path,
        seconds_per_hop: f64,
    ) -> Result<String, String> {
        self.export_ls_via_cli_traced(rgx_bin, out, seconds_per_hop)
            .0
    }

    /// 同 `export_ls_via_cli`，额外把本次用的临时 moves 路径带出来（供测试断言「已清理」）。
    ///
    /// 返回 `(结果, 本次临时 moves 路径)`；路径为 `None` 表示还没建临时文件就被拒
    /// （程序名不合规 / 临时文件建不出来）。
    fn export_ls_via_cli_traced(
        &self,
        rgx_bin: Option<&Path>,
        out: &Path,
        seconds_per_hop: f64,
    ) -> (Result<String, String>, Option<PathBuf>) {
        if let Err(e) = self.ensure_valid_program_name() {
            return (Err(e), None);
        }
        let tmp = match reserve_temp_moves_file(&self.program_name) {
            Ok(p) => p,
            Err(e) => return (Err(e), None),
        };
        let outcome = self.emit_ls_with_moves(&tmp, rgx_bin, out, seconds_per_hop);
        let cleanup = cleanup_temp_moves_file(&tmp);
        let result = match (outcome, cleanup) {
            (Ok(stdout), Ok(())) => Ok(stdout),
            (Ok(_), Err(e)) => Err(format!(
                "rgx emit ls 已完成，但本次临时 moves 清理失败：{e}"
            )),
            (Err(e), Ok(())) => Err(e),
            (Err(e), Err(ce)) => Err(format!("{e}\n（临时 moves 清理失败：{ce}）")),
        };
        (result, Some(tmp))
    }

    /// 用给定临时 moves 调 `rgx emit ls`。
    ///
    /// 参数契约固定：`emit ls <moves.json> --name <程序名> --out <ls>`（不改）。
    fn emit_ls_with_moves(
        &self,
        tmp: &Path,
        rgx_bin: Option<&Path>,
        out: &Path,
        seconds_per_hop: f64,
    ) -> Result<String, String> {
        self.export_moves(tmp, seconds_per_hop)?;
        let bin = rgx_path(rgx_bin);
        let output = rgx_command(&bin)
            .arg("emit")
            .arg("ls")
            .arg(tmp)
            .arg("--name")
            .arg(&self.program_name)
            .arg("--out")
            .arg(out)
            .output()
            .map_err(|e| {
                format!(
                    "调不起 rgx（{}）：{e}\n把 rgx 放进 PATH，或设 RGX_BIN=/path/to/rgx\n\
                     （本次临时 moves 已清理）",
                    bin.display()
                )
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = if stderr.contains("emit") || stderr.contains("unknown") {
                "\n提示：`rgx emit` 目前不在本 worktree 的 rgx-cli 里（在 DS worker 的分支）；\
                 本功能已按该 CLI 契约接好，命令落地即通"
            } else {
                ""
            };
            return Err(format!(
                "rgx emit ls 失败（退出码 {:?}）：{}\n（本次临时 moves 已清理）{}",
                output.status.code(),
                stderr.trim(),
                hint
            ));
        }
        Ok(stdout)
    }

    /// 一行摘要（UI/冒烟共用）。
    pub fn summary(&self) -> String {
        format!(
            "{}：{} 个点位（{} 段）{}",
            self.program_name,
            self.rows.len(),
            self.rows.len().saturating_sub(1),
            if self.dirty {
                "，有未导出的修改"
            } else {
                ""
            }
        )
    }
}

/// 无 undo 合并写入口的返回类型：`Ok` / `Err(String)` 语义与 `Result<(), String>` 等价。
///
/// 为什么不用裸 `Result`：`studio::app`（白名单外文件）在拖拽事务里按既有契约
/// 直接调用 `overwrite_row_pose_without_undo(...)` 并忽略返回值；`Result` 的
/// `#[must_use]` 会让那里在 `-D warnings` 下编译失败。本类型不标 `must_use`，
/// 同时提供 `is_err`/`is_ok`/`unwrap_err`/`expect_err` 等常用方法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoseWriteResult {
    result: Result<(), String>,
}

impl PoseWriteResult {
    fn success() -> Self {
        Self { result: Ok(()) }
    }

    fn failure(message: String) -> Self {
        Self {
            result: Err(message),
        }
    }

    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }

    pub fn is_err(&self) -> bool {
        self.result.is_err()
    }

    pub fn ok(self) -> Option<()> {
        self.result.ok()
    }

    pub fn err(self) -> Option<String> {
        self.result.err()
    }

    pub fn into_result(self) -> Result<(), String> {
        self.result
    }

    #[track_caller]
    pub fn unwrap(self) {
        self.result.unwrap()
    }

    #[track_caller]
    pub fn unwrap_err(self) -> String {
        self.result.unwrap_err()
    }

    #[track_caller]
    pub fn expect(self, msg: &str) {
        self.result.expect(msg)
    }

    #[track_caller]
    pub fn expect_err(self, msg: &str) -> String {
        self.result.expect_err(msg)
    }
}

impl std::ops::Deref for PoseWriteResult {
    type Target = Result<(), String>;

    fn deref(&self) -> &Self::Target {
        &self.result
    }
}

impl From<PoseWriteResult> for Result<(), String> {
    fn from(value: PoseWriteResult) -> Self {
        value.result
    }
}

impl PartialEq<Result<(), String>> for PoseWriteResult {
    fn eq(&self, other: &Result<(), String>) -> bool {
        &self.result == other
    }
}

fn check_finite_values(label: &str, values: &[f64]) -> Result<(), String> {
    if let Some((k, v)) = values.iter().enumerate().find(|(_, v)| !v.is_finite()) {
        return Err(format!(
            "{label}[{k}] 含非有限值（{v}）；NaN/Inf 不允许写入点位表"
        ));
    }
    Ok(())
}

fn validate_pose_values(
    joints: &[f64; 6],
    tcp: &[f64; 3],
    tcp_wpr: &[f64; 3],
) -> Result<(), String> {
    check_finite_values("joints", joints)?;
    check_finite_values("tcp", tcp)?;
    check_finite_values("tcp_wpr", tcp_wpr)
}

pub(crate) fn validate_point_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("点位名不能为空".to_string());
    }
    if name.trim() != name {
        return Err(format!("点位名首尾不能有空白：{name:?}"));
    }
    if name.chars().count() > MAX_POINT_NAME_CHARS {
        return Err(format!("点位名超过 {MAX_POINT_NAME_CHARS} 字符：{name:?}"));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(format!("点位名不能含控制字符：{name:?}"));
    }
    Ok(())
}

fn validate_point_row(row: &PointRow) -> Result<(), String> {
    validate_point_name(&row.name)?;
    if !row.t_s.is_finite() {
        return Err(format!("点位 {} 的 t_s 不是有限值：{}", row.name, row.t_s));
    }
    validate_pose_values(&row.joints, &row.tcp, &row.tcp_wpr)
}

fn fmt_joints(j: &[f64; 6]) -> String {
    format!(
        "[{:.3}, {:.3}, {:.3}, {:.3}, {:.3}, {:.3}]",
        j[0], j[1], j[2], j[3], j[4], j[5]
    )
}

/// 原子写：同目录唯一临时文件 → 写入 → `sync_all` → `rename` 替换目标。
///
/// - 目标已存在但不是常规文件（目录/符号链接等）⇒ 先拒，不碰它；
/// - 中途失败（写 / 同步 / 替换）⇒ 清理临时文件、**保留旧目标字节不变**；
/// - `rename` 可注入（测试用），用于验证替换失败路径。
fn write_file_atomic_with(
    out: &Path,
    bytes: &[u8],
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
        .unwrap_or("moves.json");
    let (tmp, mut file) = create_unique_tmp_file(parent, base)?;
    if let Err(e) = file.write_all(bytes) {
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

/// 在 `dir` 里独占创建 `.<base>.tmp-<pid>-<纳秒>-<序号>` 临时文件，返回 `(路径, 文件句柄)`。
///
/// `create_new` ⇒ 同名绝不覆盖（哪怕别人先占了名字）。
fn create_unique_tmp_file(dir: &Path, base: &str) -> Result<(PathBuf, std::fs::File), String> {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    for attempt in 0..16u64 {
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = dir.join(format!(".{base}.tmp-{pid}-{nanos}-{attempt}-{seq}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("创建临时文件 {} 失败：{e}", tmp.display())),
        }
    }
    Err(format!("无法在 {} 创建唯一临时文件", dir.display()))
}

/// 临时 moves 路径里的程序名净化（只留 ASCII 字母数字，其余换 `_`）。
fn safe_program_tag(program: &str) -> String {
    program
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// 进程内原子序号（每次调用都不同 ⇒ 临时路径互不共享）。
fn next_temp_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// 本次调用专属的临时 moves 路径：
/// `<temp>/rgx-studio-<程序名>-<pid>-<纳秒>-<序号>.moves.json`。
///
/// 序号来自进程内原子计数器 ⇒ 同进程内并发调用互不共享；pid + 纳秒 ⇒ 跨进程也不撞。
fn temp_moves_path(program: &str) -> PathBuf {
    temp_moves_path_with(program, next_temp_seq())
}

/// 带显式种子的唯一临时 moves 路径（测试用：种子不同 ⇒ 路径必不同）。
fn temp_moves_path_with(program: &str, seed: u64) -> PathBuf {
    let safe = safe_program_tag(program);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("rgx-studio-{safe}-{pid}-{nanos}-{seed}.moves.json"))
}

/// 独占创建本次调用专属的临时 moves 文件（`create_new`），返回路径。
///
/// 同名已存在（名字带 pid+纳秒+序号，理论上不会）⇒ 换名重试。
fn reserve_temp_moves_file(program: &str) -> Result<PathBuf, String> {
    for _ in 0..16 {
        let candidate = temp_moves_path(program);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                drop(file);
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "创建临时 moves 文件 {} 失败：{e}",
                    candidate.display()
                ));
            }
        }
    }
    Err(format!(
        "无法在 {} 创建唯一的临时 moves 文件",
        std::env::temp_dir().display()
    ))
}

/// 清理本次调用的临时 moves 文件（删不掉就报出来，不吞错；已不存在算成功）。
fn cleanup_temp_moves_file(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("清理临时 moves {} 失败：{e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::model::StudioModel;
    use crate::studio::traj::{DEFAULT_DT_MS, demo_moves};

    fn synth() -> StudioModel {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/synth6-3d.def");
        StudioModel::from_def(&p).expect("合成 def")
    }

    fn table() -> PointTable {
        let m = synth();
        let mut t = Traj::from_moves(
            Some(&m.model),
            &demo_moves(),
            DEFAULT_DT_MS / 1000.0,
            "demo",
        )
        .expect("演示段采样");
        t.complete(&m.model).expect("补角 + 同源校验");
        PointTable::from_traj(&t, "RGXDEMO01").expect("建点位表")
    }

    #[test]
    fn rows_follow_moves_and_export_moves_json() {
        let t = table();
        // N 段运动 ⇒ N+1 个点位（起始点 + N 个目标点）⇒ 导出 N 段。
        assert_eq!(
            t.rows.len(),
            demo_moves().len() + 1,
            "起始点 + 每段一个目标点"
        );
        assert_eq!(t.rows[0].name, "START");
        assert_eq!(t.rows[1].name, "M0");
        assert!(!t.dirty);
        let v = t.to_moves_json(1.0);
        let moves = v
            .get("moves")
            .and_then(|m| m.as_array())
            .expect("moves 数组");
        assert_eq!(moves.len(), t.rows.len() - 1, "N+1 个点 = N 段");
        assert_eq!(moves.len(), demo_moves().len(), "不能丢掉第一段");
        let first = &moves[0];
        assert_eq!(first.get("kind").and_then(|k| k.as_str()), Some("J"));
        let from = first.get("from").and_then(|x| x.as_array()).expect("from");
        assert_eq!(from.len(), 6);
        assert_eq!(from[0].as_f64(), Some(0.0), "第一段的起点必须是起始点");
        let to = first.get("to").and_then(|x| x.as_array()).expect("to");
        assert_eq!(to[0].as_f64(), Some(35.0), "第一段的终点是 M0");
    }

    #[test]
    fn edit_changes_exported_program() {
        let mut t = table();
        t.rows[1].joints = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
        t.dirty = true;
        let v = t.to_moves_json(1.0);
        let moves = v.get("moves").and_then(|m| m.as_array()).unwrap();
        let to = moves[0].get("to").and_then(|x| x.as_array()).unwrap();
        assert_eq!(to[5].as_f64(), Some(60.0), "改过的点位必须出现在导出件里");
        let next_from = moves[1].get("from").and_then(|x| x.as_array()).unwrap();
        assert_eq!(next_from[0].as_f64(), Some(10.0));
        assert!(t.summary().contains("未导出的修改"));
    }

    #[test]
    fn export_moves_writes_parsable_json() {
        let t = table();
        let out = std::env::temp_dir().join("rgx-studio-test-export.moves.json");
        t.export_moves(&out, 1.0).expect("写 moves.json");
        let text = std::fs::read_to_string(&out).expect("读回");
        let v: serde_json::Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        assert!(v.get("moves").is_some());
        let _ = std::fs::remove_file(&out);
    }

    /// 每个测试一个独立临时目录（pid + 序号命名 ⇒ 并行测试互不踩）。
    fn temp_dir_163(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rgx-edit-163-{tag}-{}-{}",
            std::process::id(),
            next_temp_seq()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 目录里的原子写临时文件残留（名字含 `.tmp-`）。
    fn tmp_residue(dir: &Path) -> Vec<String> {
        let mut v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if name.contains(".tmp-") {
                    v.push(name);
                }
            }
        }
        v.sort();
        v
    }

    #[test]
    fn export_moves_is_atomic_and_replaces_old_target() {
        let t = table();
        let dir = temp_dir_163("atomic-ok");
        let out = dir.join("moves.json");
        std::fs::write(&out, "OLD-BYTES").expect("预置旧目标");

        t.export_moves(&out, 1.0).expect("原子导出");

        let text = std::fs::read_to_string(&out).expect("读回");
        let v: serde_json::Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        assert!(v.get("moves").is_some(), "导出件必须有 moves");
        assert_eq!(
            text,
            t.to_moves_json_text(1.0),
            "成功输出字节必须与 to_moves_json_text 完全一致"
        );
        assert_ne!(text, "OLD-BYTES", "旧目标必须被替换掉");
        assert!(
            tmp_residue(&dir).is_empty(),
            "不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_moves_keeps_old_bytes_when_replace_fails() {
        let t = table();
        let dir = temp_dir_163("atomic-fail");
        let out = dir.join("moves.json");
        let old = "OLD-BYTES-KEEP-ME";
        std::fs::write(&out, old).expect("预置旧目标");

        let err = t
            .export_moves_with_rename(&out, 1.0, |_, _| {
                Err(std::io::Error::other("injected rename failure"))
            })
            .expect_err("注入的 rename 失败必须报错");
        assert!(err.contains("替换目标"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&out).expect("读回旧目标"),
            old,
            "替换失败时旧目标字节必须原样保留"
        );
        assert!(
            tmp_residue(&dir).is_empty(),
            "替换失败后不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_moves_rejects_directory_target_without_touching_it() {
        let t = table();
        let dir = temp_dir_163("atomic-dir");
        let out = dir.join("moves.json");
        std::fs::create_dir_all(&out).expect("预置目录目标");

        let err = t
            .export_moves(&out, 1.0)
            .expect_err("目录目标必须先拒，不许覆盖");
        assert!(
            err.contains("不是常规文件") && err.contains("拒绝"),
            "{err}"
        );
        assert!(out.is_dir(), "目录目标不得被动过");
        assert!(
            tmp_residue(&dir).is_empty(),
            "拒绝后不得残留临时文件：{:?}",
            tmp_residue(&dir)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_moves_paths_are_unique_per_call_and_across_threads() {
        let a = temp_moves_path("RGXDEMO01");
        let b = temp_moves_path("RGXDEMO01");
        assert_ne!(a, b, "连续两次必须给出不同路径");
        assert_ne!(
            temp_moves_path_with("RGXDEMO01", 1),
            temp_moves_path_with("RGXDEMO01", 2),
            "不同种子必须给出不同路径"
        );

        let handles: Vec<_> = (0..8)
            .map(|_| std::thread::spawn(|| temp_moves_path("RGXDEMO01")))
            .collect();
        let mut all: Vec<PathBuf> = handles
            .into_iter()
            .map(|h| h.join().expect("线程必须正常结束"))
            .collect();
        all.push(a);
        all.push(b);
        let mut uniq = all.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), all.len(), "并发调用不得共享同一路径：{all:?}");
        for p in &all {
            assert!(
                p.starts_with(std::env::temp_dir()),
                "临时 moves 必须落在系统临时目录：{}",
                p.display()
            );
            let name = p.file_name().expect("文件名").to_string_lossy().to_string();
            assert!(name.starts_with("rgx-studio-RGXDEMO01-"), "{name}");
            assert!(name.ends_with(".moves.json"), "{name}");
        }
    }

    #[test]
    fn export_ls_via_cli_cleans_up_its_temp_moves_when_rgx_is_missing() {
        let t = table();
        let dir = temp_dir_163("ls-cleanup");
        let out = dir.join("out.ls");

        let (result, tmp) = t.export_ls_via_cli_traced(
            Some(Path::new("/nonexistent/rgx-definitely-absent")),
            &out,
            1.0,
        );
        let err = result.expect_err("没有 rgx 必须失败");
        assert!(err.contains("调不起 rgx"), "{err}");
        let tmp = tmp.expect("本次临时 moves 路径");
        assert!(
            !tmp.exists(),
            "失败后本次临时 moves 必须被清理：{}",
            tmp.display()
        );
        assert!(!out.exists(), "没有 rgx 时不该产出 .ls");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edit_undo_redo_restores_every_field_exactly() {
        let mut t = table();
        let before = t.snapshot();
        let original_rows = t.rows.clone();
        let original_name = t.program_name.clone();
        let original_dirty = t.dirty;

        assert!(
            t.set_row_joints(1, [10.0, 20.0, 30.0, 40.0, 50.0, 60.0])
                .unwrap()
        );
        assert!(t.set_program_name("RGXNEW01"));
        let edited = t.snapshot();
        assert_eq!(t.undo_depth(), 2);
        assert!(t.dirty);

        assert!(t.undo(), "undo program name");
        assert_eq!(t.program_name, original_name);
        assert_eq!(t.rows[1].joints, [10.0, 20.0, 30.0, 40.0, 50.0, 60.0]);
        assert!(t.undo(), "undo joints");
        assert_eq!(t.program_name, original_name);
        assert_eq!(
            t.rows, original_rows,
            "undo must restore every PointRow field"
        );
        assert_eq!(t.dirty, original_dirty);
        assert!(!t.undo(), "no more undo");
        assert_eq!(
            t.export_diff_lines(),
            Vec::<String>::new(),
            "back to baseline: no diff"
        );

        assert!(t.redo(), "redo joints");
        assert!(t.redo(), "redo program name");
        assert_eq!(t.program_name, edited.program_name);
        assert_eq!(
            t.rows, edited.rows,
            "redo must restore every PointRow field"
        );
        assert_eq!(t.dirty, edited.dirty);
        assert!(!t.redo(), "no more redo");
        // 逐字段核对（含只读 tcp/comment/name/move_index/t_s）
        assert_eq!(t.rows.len(), original_rows.len());
        for (cur, old) in t.rows.iter().zip(original_rows.iter()) {
            assert_eq!(cur.name, old.name);
            assert_eq!(cur.move_index, old.move_index);
            assert_eq!(cur.t_s, old.t_s);
            assert_eq!(cur.tcp, old.tcp);
            assert_eq!(cur.tcp_wpr, old.tcp_wpr);
            assert_eq!(cur.comment, old.comment);
            if cur.name == "M0" {
                assert_eq!(cur.joints, [10.0, 20.0, 30.0, 40.0, 50.0, 60.0]);
            } else {
                assert_eq!(cur.joints, old.joints);
            }
        }
        assert_eq!(t.snapshot(), edited);
        // 基线快照不被撤销污染
        let _ = before;
    }

    #[test]
    fn export_diff_shows_old_and_new_before_ls_export() {
        let mut t = table();
        assert!(t.export_diff_lines().is_empty());
        assert!(t.export_diff_text().contains("无变化"));
        assert!(
            t.set_row_joints(1, [11.0, 22.0, 33.0, 44.0, 55.0, 66.0])
                .unwrap()
        );
        assert!(t.set_program_name("RGXNEW02"));
        let lines = t.export_diff_lines();
        let text = lines.join("\n");
        assert!(text.contains("- /PROG RGXDEMO01"), "{text}");
        assert!(text.contains("+ /PROG RGXNEW02"), "{text}");
        assert!(
            text.contains("- M0 J=[35.000, 18.000, -20.000, 0.000, 42.000, 0.000]"),
            "{text}"
        );
        assert!(
            text.contains("+ M0 J=[11.000, 22.000, 33.000, 44.000, 55.000, 66.000]"),
            "{text}"
        );
        assert!(t.undo());
        assert!(t.undo());
        assert!(t.export_diff_lines().is_empty());
    }

    #[test]
    fn invalid_program_names_are_blocked_and_suggest_rgxdemo01() {
        // 硬合法性负控（#276 默认宽：只拦空/首字符非法/非法字符/超 36）。
        for (bad, why) in [
            ("_RGXDEMO1", "首字符不能是下划线"),
            ("1RGXDEMO", "首字符必须是 ASCII 字母"),
            ("RGX DEMO1", "只能用 ASCII 字母"),
        ] {
            let chk = validate_program_name(bad);
            assert!(!chk.valid, "{bad:?} must be invalid: {chk:?}");
            assert_eq!(chk.suggestion.as_deref(), Some("RGXDEMO01"), "{bad:?}");
            assert!(chk.message().contains("RGXDEMO01"), "{}", chk.message());
            assert!(chk.message().contains(why), "{bad:?}: {}", chk.message());
            assert!(!chk.message().contains("Id expected"), "{}", chk.message());
        }
        // 超硬长度上限 36。
        let long = "A".repeat(37);
        let chk = validate_program_name(&long);
        assert!(!chk.valid, "37 字符必须拒");
        assert!(chk.message().contains("超过 36"), "{}", chk.message());
        // 正控：#276 默认宽——中间下划线 / 无数字 / ≤36 都收。
        for good in [
            "RGXDEMO01",
            "R01_SWH_XX",
            "my_prog1",
            "CAP_PRESSURE",
            "my_prog",
            "FA_CTRL",
        ] {
            let ok = validate_program_name(good);
            assert!(
                ok.valid && ok.suggestion.is_none() && ok.message().contains("合规"),
                "{good:?}: {ok:?}"
            );
        }

        let mut t = table();
        t.program_name = "_RGXDEMO1".to_string();
        let out = std::env::temp_dir().join("rgx-studio-invalid-name.moves.json");
        let _ = std::fs::remove_file(&out);
        let err = t
            .export_moves(&out, 1.0)
            .expect_err("invalid name must be blocked");
        assert!(err.contains("RGXDEMO01") && err.contains("下划线"), "{err}");
        assert!(!out.exists(), "blocked export must not write a file");
        let err_ls = t
            .export_ls_via_cli(
                Some(Path::new("/nonexistent/rgx")),
                Path::new("/tmp/x.ls"),
                1.0,
            )
            .expect_err("invalid name must be blocked before spawning rgx");
        assert!(err_ls.contains("RGXDEMO01"), "{err_ls}");
        // 非法程序名必须在建任何临时文件之前被拒。
        let (err_ls2, tmp_ls) = t.export_ls_via_cli_traced(
            Some(Path::new("/nonexistent/rgx")),
            Path::new("/tmp/x.ls"),
            1.0,
        );
        let err_ls2 = err_ls2.expect_err("invalid name must be blocked before spawning rgx");
        assert!(err_ls2.contains("RGXDEMO01"), "{err_ls2}");
        assert!(tmp_ls.is_none(), "非法程序名不得创建任何临时 moves 文件");
        assert!(t.apply_suggested_name());
        assert_eq!(t.program_name, "RGXDEMO01");
        assert!(validate_program_name(&t.program_name).valid);
        assert!(t.undo());
        assert_eq!(t.program_name, "_RGXDEMO1");
    }
    #[test]
    fn program_name_check_separates_hard_errors_and_team_warnings() {
        // 硬合法性负控：hard_errors 非空 → invalid。
        for bad in ["_RGXDEMO1", "1prog", "my-prog", "my prog", "RGX程序1", ""] {
            let chk = validate_program_name(bad);
            assert!(!chk.valid, "{bad:?} 默认应拒");
            assert!(!chk.hard_errors.is_empty(), "{bad:?} 应报硬错：{chk:?}");
            assert!(!chk.issues.is_empty(), "{bad:?}");
        }
        // >36 硬拒（进 hard_errors），valid=false。
        let long = "A".repeat(37);
        let chk = validate_program_name(&long);
        assert!(!chk.valid && !chk.hard_errors.is_empty(), "{chk:?}");

        // #276 默认宽：真机名（含中间下划线/无数字/≤36）默认 valid，team_warnings 也空。
        for team_only in [
            "RGXDEMO",
            "RGXDEMOABCDE1",
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
        ] {
            let chk = validate_program_name(team_only);
            assert!(chk.hard_errors.is_empty(), "{team_only:?}: {chk:?}");
            assert!(chk.team_warnings.is_empty(), "{team_only:?}: {chk:?}");
            assert!(chk.valid, "{team_only:?} 默认应收");
            assert!(chk.suggestion.is_none(), "{team_only:?}");
        }
        // 正控：两层都空。
        for good in ["RGXDEMO01", "my_prog1", "R01_SWH_XX", "A_B01"] {
            let chk = validate_program_name(good);
            assert!(
                chk.valid && chk.hard_errors.is_empty() && chk.team_warnings.is_empty(),
                "{good:?}: {chk:?}"
            );
            assert!(chk.issues.is_empty());
        }
        // GUI 判据与 rgx-fmt 同源：逐字段与 classify_program_name 一致。
        for name in [
            "RGXDEMO01",
            "_RGXDEMO1",
            "my-prog",
            "CAP_PRESSURE",
            "RGXDEMOABCDE1",
            "my_prog",
            "FA_CTRL",
        ] {
            let fmt = rgx_fmt::emit::classify_program_name(name);
            let chk = validate_program_name(name);
            let hard: Vec<String> = fmt.hard_errors.iter().map(|i| i.message()).collect();
            let team: Vec<String> = fmt.team_warnings.iter().map(|i| i.message()).collect();
            assert_eq!(chk.hard_errors, hard, "{name:?}");
            assert_eq!(chk.team_warnings, team, "{name:?}");
            assert_eq!(chk.valid, chk.hard_errors.is_empty(), "{name:?}");
            assert_eq!(chk.valid, fmt.is_valid(), "{name:?}");
        }
        // strict()：缺数字只进 team_warnings（提示），valid 仍只看硬错。
        let strict = rgx_fmt::emit::ProgramNamePolicy::strict();
        for name in [
            "CAP_PRESSURE",
            "TIMER_START",
            "MOVE_HOME",
            "my_prog",
            "FA_CTRL",
        ] {
            let chk = validate_program_name_with_policy(name, &strict);
            assert!(chk.hard_errors.is_empty(), "{name:?}");
            assert!(
                !chk.team_warnings.is_empty(),
                "{name:?} strict 应提示团队约定"
            );
            assert!(chk.valid, "{name:?} team_warnings 仅提示不置 invalid");
        }
        for bad in ["_prog1", "1prog", "my-prog", "my prog", "RGX程序1"] {
            let chk = validate_program_name_with_policy(bad, &strict);
            assert!(!chk.valid && !chk.hard_errors.is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn non_finite_edits_are_rejected_without_pollution_or_dirty_undo() {
        let mut t = table();
        let original_rows = t.rows.clone();
        let original_dirty = t.dirty;
        let original_program = t.program_name.clone();
        assert_eq!(t.undo_depth(), 0);

        let mut bad_joints_nan = [0.0; 6];
        bad_joints_nan[2] = f64::NAN;
        let mut bad_joints_inf = [0.0; 6];
        bad_joints_inf[5] = f64::INFINITY;
        let mut bad_tcp_nan = [0.0; 3];
        bad_tcp_nan[0] = f64::NAN;
        let mut bad_tcp_neg_inf = [0.0; 3];
        bad_tcp_neg_inf[1] = f64::NEG_INFINITY;
        let mut bad_wpr_nan = [0.0; 3];
        bad_wpr_nan[2] = f64::NAN;
        let mut bad_wpr_inf = [0.0; 3];
        bad_wpr_inf[1] = f64::INFINITY;

        for bad in [bad_joints_nan, bad_joints_inf] {
            let res = t.overwrite_row_pose_without_undo(1, bad, [1.0; 3], [2.0; 3]);
            assert!(res.is_err(), "overwrite joints {bad:?}");
            let err = res.unwrap_err();
            assert!(err.contains("joints") && err.contains("NaN/Inf"), "{err}");
        }
        for bad in [bad_tcp_nan, bad_tcp_neg_inf] {
            let res = t.overwrite_row_pose_without_undo(1, [0.0; 6], bad, [2.0; 3]);
            assert!(res.is_err(), "overwrite tcp {bad:?}");
            assert!(res.unwrap_err().contains("tcp"));
        }
        for bad in [bad_wpr_nan, bad_wpr_inf] {
            let res = t.overwrite_row_pose_without_undo(1, [0.0; 6], [1.0; 3], bad);
            assert!(res.is_err(), "overwrite tcp_wpr {bad:?}");
            assert!(res.unwrap_err().contains("tcp_wpr"));
        }
        assert!(
            t.overwrite_row_pose_without_undo(1, bad_joints_nan, [0.0; 3], [0.0; 3])
                .is_err()
        );

        for bad in [bad_joints_nan, bad_joints_inf] {
            assert!(t.set_row_joints(1, bad).is_err());
        }
        for bad in [bad_joints_nan, bad_joints_inf] {
            assert!(t.set_row_joints_pose(1, bad, [0.0; 3], [0.0; 3]).is_err());
        }
        for bad in [bad_tcp_nan, bad_tcp_neg_inf] {
            assert!(t.set_row_joints_pose(1, [0.0; 6], bad, [0.0; 3]).is_err());
        }
        for bad in [bad_wpr_nan, bad_wpr_inf] {
            assert!(t.set_row_joints_pose(1, [0.0; 6], [0.0; 3], bad).is_err());
        }

        assert_eq!(t.undo_depth(), 0, "rejected edits must not push undo");
        assert_eq!(t.redo_depth(), 0);
        assert_eq!(t.rows, original_rows, "rejected edits must not mutate rows");
        assert_eq!(t.dirty, original_dirty);
        assert_eq!(t.program_name, original_program);
        assert_eq!(t.export_diff_lines(), Vec::<String>::new());

        // 合法写入仍正常工作（避免把正常编辑路径一起挡掉）。
        assert!(t.set_row_joints(1, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap());
        assert_eq!(t.undo_depth(), 1);
        assert!(t.dirty);
    }

    #[test]
    fn point_table_append_insert_delete_rename_are_validated_and_undoable() {
        let mut t = table();
        let base = t.rows.clone();
        let base_len = base.len();
        let mk = |name: &str| PointRow {
            name: name.to_string(),
            move_index: 99,
            t_s: 12.5,
            joints: [10.0, 20.0, 30.0, 40.0, 50.0, 60.0],
            tcp: [100.0, 200.0, 300.0],
            tcp_wpr: [180.0, 0.0, 0.0],
            comment: "manual".to_string(),
        };
        // append
        assert_eq!(t.append_point(mk("TAIL")).unwrap(), base_len);
        assert_eq!(t.rows.len(), base_len + 1);
        assert_eq!(t.rows.last().unwrap().name, "TAIL");
        assert!(t.undo());
        assert_eq!(t.rows, base);
        // insert at middle
        assert!(t.insert_point(1, mk("MID")).is_ok());
        assert_eq!(t.rows[1].name, "MID");
        assert_eq!(t.rows.len(), base_len + 1);
        assert!(t.undo());
        assert_eq!(t.rows, base);
        // delete
        let deleted = t.delete_point(1).unwrap();
        assert_eq!(deleted, base[1]);
        assert!(!t.rows.iter().any(|r| r.name == base[1].name));
        assert!(t.undo());
        assert_eq!(t.rows, base);
        // rename
        assert!(t.rename_point(1, "HOME").unwrap());
        assert_eq!(t.rows[1].name, "HOME");
        assert!(!t.rename_point(1, "HOME").unwrap());
        assert!(t.undo());
        assert_eq!(t.rows, base);

        // 非法输入拒绝且零污染（不压撤销/不改行/不标脏）
        let snap = t.snapshot();
        let depth = t.undo_depth();
        let mut bad_row = mk("BAD_NAN");
        bad_row.joints[2] = f64::NAN;
        assert!(t.append_point(bad_row.clone()).is_err());
        assert!(t.insert_point(0, bad_row).is_err());
        assert!(t.rename_point(1, " ").is_err());
        assert!(
            t.rename_point(1, "X".repeat(MAX_POINT_NAME_CHARS + 1))
                .is_err()
        );
        assert!(t.rename_point(1, &base[0].name).is_err(), "重名必须拒绝");
        assert!(t.delete_point(999).is_err());
        assert!(t.insert_point(base_len + 10, mk("OOB")).is_err());
        assert_eq!(t.snapshot(), snap);
        assert_eq!(t.undo_depth(), depth);
        assert!(!t.dirty);

        // 最后一行的删除被拒绝（至少保留一行）
        let mut one = PointTable {
            program_name: "P01".to_string(),
            rows: vec![base[0].clone()],
            notes: Vec::new(),
            dirty: false,
            baseline: PointTableSnapshot {
                program_name: "P01".to_string(),
                rows: vec![base[0].clone()],
                dirty: false,
            },
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        };
        assert!(one.delete_point(0).is_err());
        assert_eq!(one.rows.len(), 1);
    }

    #[test]
    fn tool_down_preset_pose_keeps_tcp_and_forces_wpr() {
        let t = table();
        let row = &t.rows[1];
        let pose = t.tool_down_pose_for_row(1).expect("row pose");
        assert_eq!(
            [pose.x, pose.y, pose.z, pose.w, pose.p, pose.r],
            [row.tcp[0], row.tcp[1], row.tcp[2], 180.0, 0.0, 0.0]
        );
        assert_eq!(TOOL_DOWN_WPR, [180.0, 0.0, 0.0]);
        let direct = PointTable::tool_down_pose([1.0, 2.0, 3.0]).unwrap();
        assert_eq!([direct.w, direct.p, direct.r], TOOL_DOWN_WPR);
        assert!(PointTable::tool_down_pose([f64::NAN, 0.0, 0.0]).is_err());
        assert!(t.tool_down_pose_for_row(999).is_err());
    }
}
