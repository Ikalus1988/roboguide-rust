//! M0 spike：golden 轨迹 → Rerun 回放（时间轴幽灵线）。
//!
//! 口径真源 = `docs/p2-workbench-charter.md` 附录 A，要点：
//! - **M0 幽灵线 = 关节空间轨迹线**（J1/J2/J3 作 XYZ）+ 逐关节时间序列。
//!   TCP 空间幽灵线等 rgx-kin（P3）FK 落地后升级；本 log 接口不变，只换数据源。
//! - 时间轴 = golden 采样 `t_ms`（采集相对时标），timeline 名 `t_ms`（整数毫秒）。
//! - 实体布局：`/traj/{label}/joint_space`（LineStrips3D 全程线）、
//!   `/traj/{label}/cursor`（Points3D 逐时刻游标）、`/joints/{label}/J1..J6`
//!   （Scalars 时间序列）、`/meta`（TextLog 口径与出处）。
//!
//! 双受众：命令行可脚本化（`rgx-replay <out.rrd> <report.json>...`，exit code
//! 契约），产物 `.rrd` 用 Rerun Viewer 打开即回放（人类腿）。

use rgx_drive::golden::GoldenReport;

/// 把一份 golden 报告记录进 Rerun 流。label 用作实体路径段（程序名+run）。
pub fn log_report(
    rec: &rerun::RecordingStream,
    label: &str,
    rep: &GoldenReport,
) -> Result<(), String> {
    if rep.samples.is_empty() {
        return Err(format!("{label}: empty samples"));
    }
    // 幽灵线：关节空间全程线（J1,J2,J3 作 XYZ；FK 落地后此处换 TCP 数据源）
    let pts: Vec<[f64; 3]> = rep
        .samples
        .iter()
        .map(|s| [s.j_deg[0], s.j_deg[1], s.j_deg[2]])
        .collect();
    rec.log_static(
        format!("traj/{label}/joint_space"),
        &rerun::LineStrips3D::new([pts]),
    )
    .map_err(|e| format!("{label}: log track: {e}"))?;

    for s in &rep.samples {
        rec.set_time_sequence("t_ms", s.t_ms as i64);
        let cursor = rerun::Points3D::new([[s.j_deg[0], s.j_deg[1], s.j_deg[2]]])
            .with_radii([0.05])
            .with_colors([rerun::Color::from_rgb(255, 80, 80)]);
        rec.log(format!("traj/{label}/cursor"), &cursor)
            .map_err(|e| format!("{label}: log cursor: {e}"))?;
        for (j, v) in s.j_deg.iter().enumerate() {
            rec.log(
                format!("joints/{label}/J{}", j + 1),
                &rerun::Scalars::new([*v]),
            )
            .map_err(|e| format!("{label}: log scalar: {e}"))?;
        }
    }
    Ok(())
}

/// 记录口径/出处说明到 `/meta`。
pub fn log_meta(rec: &rerun::RecordingStream, msg: &str) -> Result<(), String> {
    rec.log_static("/meta", &rerun::TextLog::new(msg))
        .map_err(|e| format!("log meta: {e}"))
}
