//! 程序口径共享件：`rgx plan` / `rgx selfcheck` / `rgx reach` / `rgx check` 共用同一份实现。
//!
//! 为什么要有这一层：四条命令读同一类程序（`.ls` 或 moves.json），各自写一遍
//! 采样/取点逻辑的话，同一个程序就会跑出两个结论（这已经发生过：plan 与 selfcheck
//! 的采样口径一旦分叉，碰撞结论就对不上账）。口径只留这一份，别的地方只调它。
//!
//! 口径（本模块是唯一真源）：
//! - 采样步长由调用方给（`--dt` 毫秒）；L/C 段的关节角由 IK 补出，种子取上一段末端。
//! - `CNT` 一律按 FINE 采样并标 `blend_ignored`（CNT 混合模型还没有，见 rgx-kin::traj）。
//! - **采样失败即整体失败**：不静默跳过采样点——跳过会悄悄改掉碰撞结论。
//! - 关节表示的点位由 FK 反算成位姿（等价于「这个点自身可达」）。

use std::path::Path;

use rgx_geom::{Bvh, PlacedMesh, Transform, TriMesh};
use rgx_kin::model::RobotModel;
use rgx_kin::pose::Pose;
use rgx_kin::traj::{CntPolicy, Move, Sample, Segment};

use crate::frames::{FrameOutcome, FrameRefs, FrameSet};

/// 一个程序的全部采样点（关节角已补齐）。
#[derive(Debug, Clone)]
pub struct ProgramSamples {
    /// 按运动顺序排列的全部采样点。
    pub samples: Vec<Sample>,
    /// 关节角由 IK 补出的采样数（L/C 段）。
    pub ik_filled: usize,
}

impl ProgramSamples {
    /// 是否有采样点。
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

/// 采样一个程序的所有运动段。
///
/// - `dt_s` = 步长（秒）。
/// - L/C 段的关节角用 IK 补（种子取上一段末端），失败即整体失败。
/// - L/C 段程序全程只构造 1 份 `PreparedModel`（纯 J 段 0 构造）。
pub fn sample_program(
    model: &RobotModel,
    moves: &[Move],
    dt_s: f64,
) -> Result<ProgramSamples, String> {
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return Err("--dt must be a positive number of milliseconds".to_string());
    }
    let needs_ik = moves.iter().any(|mv| {
        matches!(
            mv.segment,
            Segment::Linear { .. } | Segment::Circular { .. }
        )
    });
    if needs_ik {
        let prepared = rgx_kin::fk::PreparedModel::new(model);
        sample_program_with_prepared(model, &prepared, moves, dt_s)
    } else {
        sample_program_impl(model, None, moves, dt_s)
    }
}

/// 与 [`sample_program`] 同一判据，但复用调用方已构造的 [`PreparedModel`]
/// （`rgx check` 把共享资源的预编译链直接传进来，全程 0 重建）。
pub fn sample_program_with_prepared(
    model: &RobotModel,
    prepared: &rgx_kin::fk::PreparedModel<'_>,
    moves: &[Move],
    dt_s: f64,
) -> Result<ProgramSamples, String> {
    if !dt_s.is_finite() || dt_s <= 0.0 {
        return Err("--dt must be a positive number of milliseconds".to_string());
    }
    if !prepared.matches(model) {
        return Err(
            "PreparedModel does not belong to this model instance (rebuild it with PreparedModel::new on the same model)"
                .to_string(),
        );
    }
    sample_program_impl(model, Some(prepared), moves, dt_s)
}

fn sample_program_impl(
    model: &RobotModel,
    prepared: Option<&rgx_kin::fk::PreparedModel<'_>>,
    moves: &[Move],
    dt_s: f64,
) -> Result<ProgramSamples, String> {
    let mut all: Vec<Sample> = Vec::new();
    let mut ik_filled = 0usize;
    let mut seed = [0.0f64; 6];
    for (idx, mv) in moves.iter().enumerate() {
        let mut seg = mv
            .sample_with(Some(model), dt_s, CntPolicy::StopAtTarget)
            .map_err(|e| format!("move {idx}: {e}"))?;
        let filled = match prepared {
            Some(p) => rgx_kin::traj::attach_joints_with_prepared(model, p, &mut seg, seed),
            None => rgx_kin::traj::attach_joints(model, &mut seg, seed),
        };
        match filled {
            Ok(n) => ik_filled += n,
            Err((done, why)) => {
                return Err(format!(
                    "IK fill FAILED after {done} samples in move {idx}: {why}"
                ));
            }
        }
        for s in &seg {
            if let Some(j) = s.joints {
                seed = j;
            }
        }
        all.extend_from_slice(&seg);
    }
    Ok(ProgramSamples {
        samples: all,
        ik_filled,
    })
}

/// `.ls` 程序里教出来的全部点位（笛卡尔表示的直接取；关节表示的用 FK 反算）。
///
/// 与 `rgx reach` 的取点口径一致：一条位置记录最多算一个点（关节表示与笛卡尔表示
/// 互斥，不会重复计入）。
///
/// ⚠ **`J PR[n]` 的目标不在这里**：它的值在控制器（`$PR`），`.ls` 的 `/POS` 段里
/// 没有对应记录。要让 PR 点位也进可达性统计，必须把控制器回读的表传进来
/// （[`ls_targets_with_prs`]）——否则「12/13 点可达」的分母是 `/POS` 记录数，
/// 跟运动语句数并不对应，读报告的人会算错覆盖率。
#[cfg_attr(not(test), allow(dead_code))]
pub fn ls_targets(spec: &Path, model: &RobotModel) -> Result<Vec<(String, Pose)>, String> {
    ls_targets_with_prs(spec, model, None)
}

/// 同 [`ls_targets`]，但会把 PR 表里**程序真正用到**的那几条也算成点位。
///
/// 只有真被运动语句引用的 PR 才计入 —— 表里其余几十条是控制器里存在但本程序
/// 不用的，算进去会把覆盖率稀释成假的。
pub fn ls_targets_with_prs(
    spec: &Path,
    model: &RobotModel,
    prs: Option<&rgx_fmt::va::PrTable>,
) -> Result<Vec<(String, Pose)>, String> {
    ls_targets_with_prs_and_frames(spec, model, prs, None).map(|r| r.points)
}

/// [`ls_targets_with_prs_and_frames`] 的结果：点位 + 帧表口径说明。
pub struct LsTargets {
    pub points: Vec<(String, Pose)>,
    /// 帧表应用/缺表/未提供帧表说明。
    pub notes: Vec<String>,
}

/// 同 [`ls_targets_with_prs`]，但会把带非零 `UF/UT` 的笛卡尔位置按 `--frames`
/// 帧表换算到基座系，返回 `(points, notes)`。
///
/// 口径与 `rgx check` 的运动解析（`moves_from_ls_with_prepared`）一致：
/// - 关节表示的位置本来就是基座系关节角，用 FK 反算位姿，不做帧变换；
/// - 笛卡尔表示（`/POS` 与 PR 表）且 `UF/UT` 非零：用户系 ⇒ 基座系
///   `p_base = UF ∘ p_user`，工具点 ⇒ 法兰 `p_flange = p_tcp ∘ T⁻¹`（依次作用）；
/// - 缺表条目不按零帧顶替：位姿保持原样，并在 `notes` 里点名缺哪张表哪一号；
/// - 没给 `frames` 时 PR 表的非零 `UF/UT` 笛卡尔点仍按原始 XYZWPR 采样，
///   但会在 `notes` 里明确标注未应用（不静默按基座系）。
pub fn ls_targets_with_prs_and_frames(
    spec: &Path,
    model: &RobotModel,
    prs: Option<&rgx_fmt::va::PrTable>,
    frames: Option<&FrameSet>,
) -> Result<LsTargets, String> {
    let raw = std::fs::read(spec).map_err(|e| format!("cannot read {}: {e}", spec.display()))?;
    let ls = rgx_fmt::ls::LsFile::parse_bytes(&raw)
        .map_err(|e| format!("INVALID {}: {e}", spec.display()))?;
    let mut out = Vec::new();
    let mut notes = Vec::new();
    let mut frames_applied = 0usize;
    let mut frames_missing: Vec<(&'static str, u32)> = Vec::new();
    let mut pr_without_frames: Vec<String> = Vec::new();
    // 程序里引用到的 PR 号（按出现顺序去重）——只有这些才该进分母。
    let used_prs: Vec<u32> = {
        let mut seen: Vec<u32> = Vec::new();
        for st in &ls.statements {
            if let rgx_fmt::ls::StatementKind::Motion(m) = &st.kind {
                for r in &m.pos_refs {
                    if r.reg && !seen.contains(&r.index) {
                        seen.push(r.index);
                    }
                }
            }
        }
        seen
    };
    for rec in &ls.positions {
        if let Some(j) = rec.joints {
            // 关节表示：用 FK 反算位姿当目标（等价于「这个点自身可达」）。
            let chain = rgx_kin::fk::forward(model, &j)
                .map_err(|e| format!("P[{}]: FK 失败（{e}）——机型轴口径可能未校准", rec.index))?;
            out.push((format!("P[{}]", rec.index), chain.tcp_pose()));
        }
        if let Some(p) = rec.xyzwpr {
            let mut pose = Pose::new(p[0], p[1], p[2], p[3], p[4], p[5]);
            if let Some(fs) = frames {
                let refs = FrameRefs {
                    uf: rec.uf,
                    ut: rec.ut,
                };
                if refs.any_nonzero() {
                    match fs.to_base(pose, refs) {
                        FrameOutcome::Applied(q) => {
                            pose = q;
                            frames_applied += 1;
                        }
                        FrameOutcome::Unchanged => {}
                        FrameOutcome::MissingFrame { which, index } => {
                            if !frames_missing
                                .iter()
                                .any(|(w, i)| *w == which && *i == index)
                            {
                                frames_missing.push((which, index));
                            }
                        }
                    }
                }
            }
            out.push((format!("P[{}]", rec.index), pose));
        }
    }
    // PR 点：与 `P[n]` 同口径（关节表示用 FK 反算，笛卡尔表示按 `UF/UT` 换算）。
    if let Some(table) = prs {
        for idx in &used_prs {
            let Some(e) = table.get(*idx).filter(|e| e.is_usable()) else {
                continue; // 没值/没这条 ⇒ 留给调用方的 unresolved，不在这里编造
            };
            let label = match &e.comment {
                Some(c) => format!("PR[{idx}:{c}]"),
                None => format!("PR[{idx}]"),
            };
            if let Some(j) = e.joints {
                let chain = rgx_kin::fk::forward(model, &j)
                    .map_err(|err| format!("PR[{idx}]: FK 失败（{err}）——机型轴口径可能未校准"))?;
                out.push((label, chain.tcp_pose()));
            } else if let Some(p) = e.xyzwpr {
                let mut pose = Pose::new(p[0], p[1], p[2], p[3], p[4], p[5]);
                let refs = FrameRefs { uf: e.uf, ut: e.ut };
                if let Some(fs) = frames {
                    if refs.any_nonzero() {
                        match fs.to_base(pose, refs) {
                            FrameOutcome::Applied(q) => {
                                pose = q;
                                frames_applied += 1;
                            }
                            FrameOutcome::Unchanged => {}
                            FrameOutcome::MissingFrame { which, index } => {
                                if !frames_missing
                                    .iter()
                                    .any(|(w, i)| *w == which && *i == index)
                                {
                                    frames_missing.push((which, index));
                                }
                            }
                        }
                    }
                } else if refs.any_nonzero() {
                    pr_without_frames.push(label.clone());
                }
                out.push((label, pose));
            }
        }
    }
    if frames_applied > 0 {
        notes.push(format!(
            "{frames_applied} 个位置记录了非零 UF/UT：已按 --frames 表换算到基座系（用户系 ⇒ 基座系 `p_base = UF ∘ p_user`；工具点 ⇒ 法兰 `p_tcp ∘ T⁻¹`）"
        ));
    }
    if !frames_missing.is_empty() {
        let list: Vec<String> = frames_missing
            .iter()
            .map(|(which, i)| format!("{which}[{i}]"))
            .collect();
        notes.push(format!(
            "**{} 个帧在 --frames 表里不存在**：{} ⇒ 这些位置仍按原始 XYZWPR 采样、**未应用**帧变换（缺表时不当零帧处理：那样等于把「不知道」当成「没影响」）",
            frames_missing.len(),
            list.join("、")
        ));
    }
    if !pr_without_frames.is_empty() {
        notes.push(format!(
            "PR 笛卡尔位置 {} 记录了非零 UF/UT，但未提供 --frames 表：仍按原始 XYZWPR 采样，未应用用户/工具帧（需要 --frames 表：`$MNUFRAME`/`$MNUTOOL` 回读）",
            pr_without_frames.join("、")
        ));
    }
    Ok(LsTargets { points: out, notes })
}

/// 运动指令里的笛卡尔目标点（moves.json 输入时用；`.ls` 输入走 [`ls_targets`]）。
///
/// - L 段：起点 + 终点；C 段：起点 + 中间点 + 终点。
/// - J 段：起止关节角经 FK 反算成位姿（FK 失败则跳过该点，不编造）。
pub fn move_targets(moves: &[Move], model: &RobotModel) -> Vec<(String, Pose)> {
    let mut out = Vec::new();
    for (i, mv) in moves.iter().enumerate() {
        match &mv.segment {
            Segment::Joint { from, to } => {
                for (tag, j) in [("from", from), ("to", to)] {
                    if let Ok(chain) = rgx_kin::fk::forward(model, j) {
                        out.push((format!("move {i} {tag}"), chain.tcp_pose()));
                    }
                }
            }
            Segment::Linear { from, to } => {
                out.push((format!("move {i} from"), *from));
                out.push((format!("move {i} to"), *to));
            }
            Segment::Circular { from, via, to } => {
                out.push((format!("move {i} from"), *from));
                out.push((format!("move {i} via"), *via));
                out.push((format!("move {i} to"), *to));
            }
        }
    }
    out
}

/// 刀尖标记（八面体）vs 障碍物网格：撞上了返回 `Some(kind)`。
///
/// `kind`：`SURFACE` = 表面相交；`CONTAINED` = 标记被障碍物整个包住。
pub fn tcp_collision(
    tcp: &Pose,
    marker: &TriMesh,
    marker_bvh: &Bvh,
    obstacle: &TriMesh,
    obstacle_bvh: &Bvh,
    gap: f64,
) -> Result<Option<&'static str>, String> {
    let placed_marker = PlacedMesh::new(
        marker,
        marker_bvh,
        Transform::from_translation([tcp.x, tcp.y, tcp.z]).map_err(|e| e.to_string())?,
    );
    let placed_obstacle = PlacedMesh::new(obstacle, obstacle_bvh, Transform::identity());
    match rgx_geom::interference(&placed_marker, &placed_obstacle, gap) {
        Ok(rgx_geom::Interference::Surface(pairs)) if !pairs.is_empty() => Ok(Some("SURFACE")),
        Ok(rgx_geom::Interference::Containment { .. }) => Ok(Some("CONTAINED")),
        Ok(_) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
