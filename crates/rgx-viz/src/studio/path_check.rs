//! 点位表相邻点位之间的**段间轨迹碰撞评估**（纯 Rust，无窗口依赖）。
//!
//! ## 口径
//!
//! - 段 = 点位表相邻两行之间的关节运动（与本仓 `.ls` 导出写出的 `J` 段同源）；
//!   插值/关节角复用 `rgx_kin::traj::Move::point_at`（`Segment::Joint`），TCP 由
//!   同一条 `point_at` 内部的 `rgx_kin::fk` 顺带算出；**不另写关节插值或 FK**。
//! - 碰撞 = 每个采样点处 TCP 标记球与 `Vec<ObstacleModel>` 逐障碍做既有
//!   [`ObstacleModel::tcp_hits`]（内部走 `rgx_geom::interference`）；任一障碍命中
//!   即该采样点命中。**不另写碰撞算法**。
//! - 采样覆盖**每段起止与全部中间步**（默认 32 等分 ⇒ 每段 33 个采样点，
//!   含 `s = 0`、`s = 1`）；首个命中点必须带段下标、采样点（`s` / 关节角 / TCP）
//!   与首次干涉详情（障碍序号 + 标签）。
//! - 缺障碍模型时如实标 `MissingModel`，绝不冒充 `Clear`（与实时反馈同一条纪律）。

use rgx_kin::model::RobotModel;
use rgx_kin::traj::{Move, Segment, Speed, Termination};

use super::edit::PointRow;
use super::ik_live::ObstacleModel;

/// 默认每段等分数（偶数保证 `s = 0.5` 中点必被采到；含起止共 `+1` 个采样点）。
pub const DEFAULT_PATH_SUBDIVISIONS: usize = 32;

/// 每段采样等分数上限（防止无界循环/内存放大；4096 等分即每段 4097 个采样点）。
pub const MAX_PATH_SUBDIVISIONS: usize = 4096;

/// 单个段的段间碰撞结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegmentVerdict {
    /// 障碍模型存在且段内全部采样都未干涉。
    Clear,
    /// 段内至少一个采样点与至少一个障碍干涉。
    Hit,
    /// 没提供障碍模型，段间碰撞未查（不等于 PASS）。
    MissingModel,
    /// 障碍干涉判定报错。
    Error,
}

impl SegmentVerdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Hit => "hit",
            Self::MissingModel => "missing_model",
            Self::Error => "error",
        }
    }

    pub fn is_clear(self) -> bool {
        matches!(self, Self::Clear)
    }
}

/// 首次段间干涉详情（段下标 + 采样点 + 障碍身份）。
#[derive(Debug, Clone, PartialEq)]
pub struct PathHit {
    /// 相邻点位段下标（`P[i] -> P[i+1]` 的 `i`）。
    pub segment_index: usize,
    /// 采样步下标（`0..=subdivisions`，`0` = 起点、`last` = 终点）。
    pub sample_index: usize,
    /// 段内进度 `s in [0, 1]`。
    pub s: f64,
    /// 本段采样点总数（`subdivisions + 1`，含起止）。
    pub samples_total: usize,
    /// 该采样点的关节角（度，复用 rgx-kin 关节线性插值）。
    pub joints: [f64; 6],
    /// 该采样点的 TCP 位置（mm，复用 rgx-kin FK）。
    pub tcp: [f64; 3],
    /// 命中的障碍在 `Vec<ObstacleModel>` 中的下标。
    pub obstacle_index: usize,
    /// 命中的障碍标签（`ObstacleModel::label()`）。
    pub obstacle_label: String,
    /// 首次干涉详情（人读）。
    pub detail: String,
}

impl PathHit {
    pub fn summary_line(&self) -> String {
        format!(
            "段 {} 采样 #{}/{}（s={:.3}）TCP=({:.3}, {:.3}, {:.3}) 关节=[{:.3}, {:.3}, {:.3}, {:.3}, {:.3}, {:.3}] · 障碍 #{}「{}」：{}",
            self.segment_index,
            self.sample_index,
            self.samples_total,
            self.s,
            self.tcp[0],
            self.tcp[1],
            self.tcp[2],
            self.joints[0],
            self.joints[1],
            self.joints[2],
            self.joints[3],
            self.joints[4],
            self.joints[5],
            self.obstacle_index,
            self.obstacle_label,
            self.detail
        )
    }
}

/// 单个相邻点位段的检查结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentCheck {
    pub segment_index: usize,
    pub from_index: usize,
    pub to_index: usize,
    pub from_name: String,
    pub to_name: String,
    /// 本段等分数（采样点数 = `subdivisions + 1`）。
    pub subdivisions: usize,
    /// 本段应有采样点数（含起止）。
    pub samples_total: usize,
    /// 实际检查过的采样点数（命中后提前收尾时为到命中点为止）。
    pub samples_checked: usize,
    pub verdict: SegmentVerdict,
    /// 本段首次干涉详情（仅 `Hit` 时 Some）。
    pub first_hit: Option<PathHit>,
    /// 首个干涉判定报错（仅无命中且判定报错时 Some）。
    pub first_error: Option<String>,
    /// 人读摘要。
    pub detail: String,
}

/// 整条点位路径的段间碰撞报告。
#[derive(Debug, Clone, PartialEq)]
pub struct PathCheckReport {
    pub subdivisions: usize,
    pub segments: Vec<SegmentCheck>,
    pub total_samples: usize,
    pub clear_count: usize,
    pub hit_count: usize,
    pub missing_model_count: usize,
    pub error_count: usize,
    pub collision_checked: bool,
    pub all_clear: bool,
    pub first_hit: Option<PathHit>,
    pub first_error: Option<String>,
    pub hit_segment_indices: Vec<usize>,
}

impl PathCheckReport {
    /// 是否存在段间命中或判定错误（两者都判 FAIL）。
    pub fn has_failure(&self) -> bool {
        self.hit_count > 0 || self.error_count > 0
    }

    /// 首个失败原因（人读；无失败返回 None）。
    pub fn first_failure_reason(&self) -> Option<String> {
        if self.hit_count > 0 {
            self.segments
                .iter()
                .filter(|sc| sc.verdict == SegmentVerdict::Hit)
                .filter_map(|sc| sc.first_hit.as_ref())
                .map(PathHit::summary_line)
                .collect::<Vec<_>>()
                .into_iter()
                .next()
        } else {
            self.first_error.clone()
        }
    }
}

fn finite_joints(j: &[f64; 6], label: &str, index: usize) -> Result<(), String> {
    if j.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(format!("点位 {index}（{label}）关节角含非有限值：{j:?}"))
    }
}

/// 评估相邻点位之间所有段的轨迹碰撞。
///
/// `subdivisions` 必须在 `1..=MAX_PATH_SUBDIVISIONS` 内；默认用
/// [`DEFAULT_PATH_SUBDIVISIONS`]（32）。越界在 `+1`/分配/循环前返回可读 `Err`。
/// 任一采样点命中任一障碍即该段 `Hit`；`obstacles` 为空时各段 `MissingModel`。
/// 零段（`rows.len() < 2`）保持 `Ok`，但 `collision_checked`/`all_clear` 均为 `false`。
pub fn evaluate_path_segments(
    model: &RobotModel,
    rows: &[PointRow],
    obstacles: &[ObstacleModel],
    subdivisions: usize,
) -> Result<PathCheckReport, String> {
    if subdivisions == 0 {
        return Err(format!(
            "段间采样等分数必须 >= 1（实得 0，允许范围 1..={MAX_PATH_SUBDIVISIONS}）"
        ));
    }
    if subdivisions > MAX_PATH_SUBDIVISIONS {
        return Err(format!(
            "段间采样等分数超上限：实得 {subdivisions}，允许范围 1..={MAX_PATH_SUBDIVISIONS}"
        ));
    }
    let samples_total = subdivisions.checked_add(1).ok_or_else(|| {
        format!("段间采样点数溢出：subdivisions={subdivisions} 加 1 超出 usize 范围")
    })?;
    let mut segments: Vec<SegmentCheck> = Vec::with_capacity(rows.len().saturating_sub(1));
    let mut clear_count = 0usize;
    let mut hit_count = 0usize;
    let mut missing_model_count = 0usize;
    let mut error_count = 0usize;
    let mut total_samples = 0usize;
    let mut first_hit: Option<PathHit> = None;
    let mut first_error: Option<String> = None;
    let mut hit_segment_indices: Vec<usize> = Vec::new();

    for (si, pair) in rows.windows(2).enumerate() {
        let from = &pair[0];
        let to = &pair[1];
        finite_joints(&from.joints, &from.name, si)?;
        finite_joints(&to.joints, &to.name, si + 1)?;

        if obstacles.is_empty() {
            missing_model_count += 1;
            segments.push(SegmentCheck {
                segment_index: si,
                from_index: si,
                to_index: si + 1,
                from_name: from.name.clone(),
                to_name: to.name.clone(),
                subdivisions,
                samples_total,
                samples_checked: 0,
                verdict: SegmentVerdict::MissingModel,
                first_hit: None,
                first_error: None,
                detail: format!(
                    "段 {si}（{}[{}]→{}[{}]）：缺障碍模型，段间碰撞未查（不等于 PASS）",
                    from.name,
                    si,
                    to.name,
                    si + 1
                ),
            });
            continue;
        }

        // 与 `.ls` 导出同源：相邻点位间为关节运动（Segment::Joint），
        // 关节插值 + FK 全部复用 rgx-kin 既有实现。
        let mv = Move {
            segment: Segment::Joint {
                from: from.joints,
                to: to.joints,
            },
            speed: Speed::Seconds(1.0),
            termination: Termination::Fine,
        };

        let mut seg_hit: Option<PathHit> = None;
        let mut seg_error: Option<String> = None;
        let mut checked = 0usize;

        for k in 0..=subdivisions {
            let s = if k == subdivisions {
                1.0
            } else {
                k as f64 / subdivisions as f64
            };
            let sample = mv.point_at(s, Some(model)).map_err(|e| {
                format!(
                    "段 {si}（{}→{}）采样 #{k}（s={s:.4}）插值/FK 失败：{e}",
                    from.name, to.name
                )
            })?;
            let joints = sample
                .joints
                .ok_or_else(|| format!("段 {si} 采样 #{k} 缺少关节角（rgx-kin 应恒给）"))?;
            let tcp_pose = sample
                .tcp
                .ok_or_else(|| format!("段 {si} 采样 #{k} 缺少 TCP（rgx-kin FK 应恒给）"))?;
            let tcp = [tcp_pose.x, tcp_pose.y, tcp_pose.z];
            checked += 1;

            // 对全部障碍逐个判定（不是只看 obstacles[0]）。
            let mut sample_hit: Option<PathHit> = None;
            for (oi, ob) in obstacles.iter().enumerate() {
                match ob.tcp_hits(tcp) {
                    Ok(true) => {
                        if sample_hit.is_none() {
                            sample_hit = Some(PathHit {
                                segment_index: si,
                                sample_index: k,
                                s,
                                samples_total,
                                joints,
                                tcp,
                                obstacle_index: oi,
                                obstacle_label: ob.label().to_string(),
                                detail: format!(
                                    "TCP 采样点与障碍 #{oi}「{}」干涉（TCP 标记球 r={:.0}mm）",
                                    ob.label(),
                                    ObstacleModel::TCP_MARKER_RADIUS_MM
                                ),
                            });
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        if seg_error.is_none() {
                            seg_error = Some(format!(
                                "段 {si} 采样 #{k}（s={s:.4}）障碍 #{oi}「{}」干涉判定失败：{e}",
                                ob.label()
                            ));
                        }
                    }
                }
            }
            if sample_hit.is_some() {
                seg_hit = sample_hit;
                break; // 首次命中即最早采样点；本采样点的全部障碍已判完。
            }
        }

        let verdict = if seg_hit.is_some() {
            hit_count += 1;
            hit_segment_indices.push(si);
            if first_hit.is_none() {
                first_hit = seg_hit.clone();
            }
            SegmentVerdict::Hit
        } else if seg_error.is_some() {
            error_count += 1;
            if first_error.is_none() {
                first_error = seg_error.clone();
            }
            SegmentVerdict::Error
        } else {
            clear_count += 1;
            SegmentVerdict::Clear
        };
        total_samples = total_samples.checked_add(checked).ok_or_else(|| {
            format!("段间采样总数溢出：累计 {total_samples} + 本段 {checked} 超出 usize 范围")
        })?;

        let detail = match verdict {
            SegmentVerdict::Clear => format!(
                "段 {si}（{}[{}]→{}[{}]）：{checked} 个采样（{subdivisions} 等分，含起止）与 {} 个障碍均 Clear",
                from.name,
                si,
                to.name,
                si + 1,
                obstacles.len()
            ),
            SegmentVerdict::Hit => {
                let h = seg_hit.as_ref().expect("hit verdict must carry PathHit");
                format!(
                    "段 {si}（{}[{}]→{}[{}]）采样 #{}/{}（s={:.3}）：{}",
                    from.name,
                    si,
                    to.name,
                    si + 1,
                    h.sample_index,
                    subdivisions,
                    h.s,
                    h.detail
                )
            }
            SegmentVerdict::MissingModel => unreachable!("已由 obstacles.is_empty() 分支处理"),
            SegmentVerdict::Error => seg_error
                .clone()
                .unwrap_or_else(|| "障碍干涉判定失败".to_string()),
        };

        segments.push(SegmentCheck {
            segment_index: si,
            from_index: si,
            to_index: si + 1,
            from_name: from.name.clone(),
            to_name: to.name.clone(),
            subdivisions,
            samples_total,
            samples_checked: checked,
            verdict,
            first_hit: seg_hit,
            first_error: seg_error,
            detail,
        });
    }

    let collision_checked = !obstacles.is_empty() && !segments.is_empty();
    let all_clear = collision_checked
        && segments
            .iter()
            .all(|sc| sc.verdict == SegmentVerdict::Clear);
    Ok(PathCheckReport {
        subdivisions,
        segments,
        total_samples,
        clear_count,
        hit_count,
        missing_model_count,
        error_count,
        collision_checked,
        all_clear,
        first_hit,
        first_error,
        hit_segment_indices,
    })
}

/// 默认采样密度的便捷入口。
pub fn evaluate_path_segments_default(
    model: &RobotModel,
    rows: &[PointRow],
    obstacles: &[ObstacleModel],
) -> Result<PathCheckReport, String> {
    evaluate_path_segments(model, rows, obstacles, DEFAULT_PATH_SUBDIVISIONS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_kin::fk;

    fn synth_model() -> RobotModel {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/synth6-3d.def");
        let text = std::fs::read_to_string(&p).expect("读 synth def");
        rgx_kin::model::parse_robot_def(&text).expect("解析 synth def")
    }

    fn row(model: &RobotModel, index: usize, name: &str, joints: [f64; 6]) -> PointRow {
        let pose = fk::forward(model, &joints).expect("fk").tcp_pose();
        PointRow {
            name: name.to_string(),
            move_index: index,
            t_s: index as f64,
            joints,
            tcp: [pose.x, pose.y, pose.z],
            tcp_wpr: [pose.w, pose.p, pose.r],
            comment: String::new(),
        }
    }

    fn lerp_joints(a: [f64; 6], b: [f64; 6], s: f64) -> [f64; 6] {
        let mut out = [0.0; 6];
        for i in 0..6 {
            out[i] = a[i] + (b[i] - a[i]) * s;
        }
        out
    }

    #[test]
    fn detects_obstacle_at_segment_midpoint_even_when_all_vertices_clear() {
        let model = synth_model();
        let j0 = [0.0; 6];
        let j1 = [40.0, 15.0, -20.0, 0.0, 35.0, 10.0];
        let rows = vec![row(&model, 0, "START", j0), row(&model, 1, "P1", j1)];
        // 线段中点（关节线性插值 s=0.5 的 FK TCP）。
        let mid_j = lerp_joints(j0, j1, 0.5);
        let mid_tcp = fk::forward(&model, &mid_j).expect("fk mid").tcp_pose();
        let obstacles = vec![
            ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 25.0).unwrap(),
            ObstacleModel::box_at([mid_tcp.x, mid_tcp.y, mid_tcp.z], 25.0).unwrap(),
        ];
        // 反假绿前提：两个端点均不碰障碍（且全部障碍都判过才得出 Clear）。
        let endpoint_obstacle =
            ObstacleModel::box_at([mid_tcp.x, mid_tcp.y, mid_tcp.z], 25.0).unwrap();
        assert!(!endpoint_obstacle.tcp_hits(rows[0].tcp).unwrap());
        assert!(!endpoint_obstacle.tcp_hits(rows[1].tcp).unwrap());

        let report =
            evaluate_path_segments(&model, &rows, &obstacles, 16).expect("path evaluation");
        assert_eq!(report.segments.len(), 1);
        let seg = &report.segments[0];
        assert_eq!(seg.verdict, SegmentVerdict::Hit, "{seg:?}");
        assert_eq!(report.hit_count, 1);
        assert!(!report.all_clear);
        assert!(report.has_failure());
        let hit = seg.first_hit.as_ref().expect("first hit details");
        assert_eq!(hit.segment_index, 0);
        assert!(hit.s > 0.0 && hit.s <= 0.5, "s={}", hit.s);
        assert_eq!(
            hit.sample_index,
            (hit.s * 16.0).round() as usize,
            "sample_index 必须与 s/等分数对应"
        );
        assert_eq!(hit.obstacle_index, 1, "必须判到第二个障碍（全部 Vec 都判）");
        assert!(
            hit.obstacle_label.starts_with("box@"),
            "{}",
            hit.obstacle_label
        );
        assert!(hit.tcp[0].is_finite() && hit.joints[0].is_finite());
        assert!(hit.detail.contains("障碍 #1"), "{}", hit.detail);
        assert!(
            hit.summary_line().contains("段 0 采样 #"),
            "{}",
            hit.summary_line()
        );

        // 移开障碍后同一输入必须 Clear，且所有采样都判过。
        let far = vec![
            ObstacleModel::box_at([2500.0, 2500.0, 1500.0], 25.0).unwrap(),
            ObstacleModel::box_at([-2500.0, -2500.0, 1500.0], 25.0).unwrap(),
        ];
        let clear = evaluate_path_segments(&model, &rows, &far, 16).expect("clear evaluation");
        assert_eq!(
            clear.segments[0].verdict,
            SegmentVerdict::Clear,
            "{clear:?}"
        );
        assert!(clear.all_clear);
        assert!(!clear.has_failure());
        assert_eq!(clear.segments[0].samples_checked, 17);
        assert_eq!(clear.total_samples, 17);
    }

    #[test]
    fn endpoints_are_sampled_and_second_segment_index_is_reported() {
        let model = synth_model();
        let j0 = [0.0; 6];
        let j1 = [20.0, 10.0, -10.0, 0.0, 20.0, 0.0];
        let j2 = [35.0, 15.0, -20.0, 0.0, 30.0, 0.0];
        let rows = vec![
            row(&model, 0, "START", j0),
            row(&model, 1, "P1", j1),
            row(&model, 2, "P2", j2),
        ];
        let mid_j = lerp_joints(j1, j2, 0.5);
        let mid_tcp = fk::forward(&model, &mid_j).expect("fk mid").tcp_pose();
        let obstacles =
            vec![ObstacleModel::box_at([mid_tcp.x, mid_tcp.y, mid_tcp.z], 30.0).unwrap()];
        let report = evaluate_path_segments(&model, &rows, &obstacles, 8).expect("path evaluation");
        assert_eq!(report.segments.len(), 2);
        assert_eq!(report.segments[0].verdict, SegmentVerdict::Clear);
        assert_eq!(report.segments[1].verdict, SegmentVerdict::Hit);
        let hit = report.segments[1].first_hit.as_ref().unwrap();
        assert_eq!(hit.segment_index, 1);
        assert_eq!(report.segments[1].from_name, "P1");
        assert_eq!(report.segments[1].to_name, "P2");
        assert!(hit.s > 0.0 && hit.s <= 0.5, "s={}", hit.s);
        assert!(hit.sample_index <= 4, "{}", hit.sample_index);

        // 障碍压在段终点（s=1）也必须被端点采样抓出：用 1 等分只留下起止两个采样点，
        // 终点命中必然落在 sample_index=1 / s=1。
        let end_tcp = fk::forward(&model, &j2).expect("fk end").tcp_pose();
        // 障碍盒放到与终点 TCP 标记球表面相交（正是「卡在终点」的形态）。
        let at_end =
            vec![ObstacleModel::box_at([end_tcp.x + 25.0, end_tcp.y, end_tcp.z], 30.0).unwrap()];
        let r2 = evaluate_path_segments(&model, &rows, &at_end, 1).expect("endpoint hit");
        let h2 = r2.segments[1].first_hit.as_ref().expect("endpoint hit");
        assert_eq!(h2.sample_index, 1, "含终点 s=1 采样");
        assert_eq!(h2.s, 1.0);
    }

    #[test]
    fn missing_obstacles_is_incomplete_not_clear_and_bad_subdivisions_errors() {
        let model = synth_model();
        let rows = vec![
            row(&model, 0, "START", [0.0; 6]),
            row(&model, 1, "P1", [20.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ];
        let report = evaluate_path_segments(&model, &rows, &[], 8).expect("missing model report");
        assert_eq!(report.segments[0].verdict, SegmentVerdict::MissingModel);
        assert_eq!(report.missing_model_count, 1);
        assert!(!report.collision_checked);
        assert!(!report.all_clear, "缺障碍模型绝不冒充 Clear");
        assert!(!report.has_failure(), "缺模型是 INCOMPLETE 不是 FAIL");
        assert!(evaluate_path_segments(&model, &rows, &[], 0).is_err());

        // 单点/无段：不虚构段，也没有段间 FAIL。
        let single = evaluate_path_segments(&model, &rows[..1], &[], 8).expect("single point");
        assert!(single.segments.is_empty());
        assert!(!single.all_clear);
    }
}
