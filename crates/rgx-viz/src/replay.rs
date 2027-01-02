//! M0 spike：golden 轨迹 → Rerun 回放（时间轴幽灵线）。
//!
//! 口径真源 = `docs/p2-workbench-charter.md` 附录 A，要点：
//! - **幽灵线两条并存**（便于目视对照）：
//!   - `/traj/{label}/joint_space` = 关节空间基线（J1/J2/J3 作 XYZ，**不是**真实位置）；
//!   - `/traj/{label}/tcp_space` = **真实 TCP 轨迹**（FK 自 golden 的 `robot_model`）；
//!   - `/traj/{label}/tcp_cursor` = 随 `t_ms` 动的 TCP 点。
//! - **同源**：TCP 只走 [`rgx_kin::fk::forward`]，本模块**不**另写一套 FK
//!   （与 CLI / 工作台共用同一份实现）。
//! - 时间轴 = golden 采样 `t_ms`（采集相对时标），timeline 名 `t_ms`（整数毫秒）。
//! - 其余实体：`/joints/{label}/J1..J6`（Scalars 时间序列）、`/meta`（TextLog 口径与出处）。
//!
//! 双受众：命令行可脚本化（`rgx-replay <out.rrd> <report.json>...`，exit code
//! 契约），产物 `.rrd` 用 Rerun Viewer 打开即回放（人类腿）。

use rgx_drive::golden::GoldenReport;
use rgx_kin::fk;
use rgx_kin::model::{self, RobotModel};

/// golden 的 `j_deg` 固定装 J1–J6 ⇒ FK 最多能吃到 6 根轴。
const GOLDEN_JOINTS: usize = 6;

/// 回放时间轴（Rerun `set_time_sequence`）是 i64 毫秒；`t_s` 超出此值会饱和/回绕。
const MAX_REPLAY_T_S: f64 = (i64::MAX / 1000) as f64;

/// 模型名候选序列：golden 的 `robot_model` 是**采集标签**，与库文件名不一定一致。
///
/// 实测（2026-12-09）：golden 写 `M-10iA/12`，`RobotCadFile/@Name` 是 `M-10iA 12`，
/// 而库文件名是 `M10iA_12-3d.def` —— 分隔符被改写、机型里的 `-` 也被去掉了。
/// 顺序 = 越接近原样越优先；逐个试，全部失败才报错（不做静默猜测）。
pub fn model_candidates(label: &str) -> Vec<String> {
    let raw = label.trim();
    let mut out: Vec<String> = Vec::new();
    for cand in [
        raw.to_string(),
        // 分隔符归一：`/`、空格、`.` → `_`（`M-10iA/12` → `M-10iA_12`）
        raw.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect(),
    ] {
        if !cand.is_empty() && !out.contains(&cand) {
            out.push(cand);
        }
    }
    // 库文件名还常把机型里的 `-` 去掉（`M-10iA_12` → `M10iA_12`）
    let stripped = out.iter().map(|c| c.replace('-', "")).collect::<Vec<_>>();
    for cand in stripped {
        if !cand.is_empty() && !out.contains(&cand) {
            out.push(cand);
        }
    }
    out
}

/// 解析 golden 的 `robot_model` → FK 模型（`--model` 可覆盖/回退）。
///
/// 语义：`override_name` 给了就**先按它找**，找不到再退回 golden 的 `robot_model`；
/// 两边都找不到 ⇒ 返回**可操作**的错误（试过哪些名字、库目录在哪、怎么指路），
/// 不 panic、不静默跳过。
pub fn resolve_model(robot_model: &str, override_name: Option<&str>) -> Result<RobotModel, String> {
    let mut tried: Vec<String> = Vec::new();
    let mut first_err: Option<String> = None;
    let labels: Vec<&str> = match override_name {
        Some(o) => vec![o, robot_model],
        None => vec![robot_model],
    };
    for label in labels {
        for cand in model_candidates(label) {
            match model::load_robot_def(&cand) {
                Ok(m) => return Ok(m),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e.to_string());
                    }
                    tried.push(cand);
                }
            }
        }
    }
    if tried.is_empty() {
        return Err(format!(
            "cannot resolve robot model {robot_model:?}: empty model name (golden field robot_model)"
        ));
    }
    let detail = first_err.unwrap_or_else(|| "no library name candidates".to_string());
    Err(format!(
        "cannot resolve robot model {robot_model:?}: tried [{}]; first error: {detail}. \
         Pass --model <robot library name> to name the model explicitly",
        tried.join(", ")
    ))
}

/// 逐 sample 的 TCP 位置（mm）。**纯函数**（不碰 Rerun，可单测）。
///
/// 同源口径：只调用 [`rgx_kin::fk::forward`]（与 CLI / 工作台同一份实现）。
/// 模型关节数少于 6 时只取 golden 的前 n 根轴（`j_deg` 固定装 J1–J6）；多则报错
/// （金标准供不出额外的轴，不猜）。
pub fn tcp_track(rep: &GoldenReport, m: &RobotModel) -> Result<Vec<[f64; 3]>, String> {
    let need = m.joint_count();
    if need == 0 {
        return Err(format!("model {}: no joints parsed", m.name));
    }
    if need > GOLDEN_JOINTS {
        return Err(format!(
            "model {}: needs {need} joints, golden samples only carry {GOLDEN_JOINTS}",
            m.name
        ));
    }
    rep.samples
        .iter()
        .map(|s| {
            fk::forward(m, &s.j_deg[..need])
                .map(|chain| chain.tcp_position())
                .map_err(|e| format!("model {} @t={}ms: fk: {e}", m.name, s.t_ms))
        })
        .collect()
}

/// 把一份 golden 报告记录进 Rerun 流。label 用作实体路径段（程序名+run）。返回
/// 逐 sample 的 TCP 位置（mm；`model = None` 时为空）。
///
/// `model = None` ⇒ 只写关节空间基线与逐关节序列（不给 TCP 时**必须在调用方报错**，
/// 见 `rgx-replay` 的 `--model` 处置，不静默降级）。
pub fn log_report(
    rec: &rerun::RecordingStream,
    label: &str,
    rep: &GoldenReport,
    model: Option<&RobotModel>,
) -> Result<Vec<[f64; 3]>, String> {
    if rep.samples.is_empty() {
        return Err(format!("{label}: empty samples"));
    }
    if let Err(errs) = rep.validate() {
        return Err(format!(
            "{label}: invalid golden report: {}",
            errs.join("; ")
        ));
    }
    if let Some(s) = rep.samples.iter().find(|s| s.t_ms > i64::MAX as u64) {
        return Err(format!(
            "{label}: samples t_ms={} exceeds i64 timeline range (max {})",
            s.t_ms,
            i64::MAX
        ));
    }
    // 对照线：关节空间全程线（J1,J2,J3 作 XYZ，**不是**真实位置）。保留它 = 目视对照。
    let joint_pts: Vec<[f64; 3]> = rep
        .samples
        .iter()
        .map(|s| [s.j_deg[0], s.j_deg[1], s.j_deg[2]])
        .collect();
    rec.log_static(
        format!("traj/{label}/joint_space"),
        &rerun::LineStrips3D::new([joint_pts]),
    )
    .map_err(|e| format!("{label}: log joint track: {e}"))?;

    // 真实 TCP 幽灵线（FK，mm）。
    let tcp = match model {
        Some(m) => {
            let track = tcp_track(rep, m)?;
            rec.log_static(
                format!("traj/{label}/tcp_space"),
                &rerun::LineStrips3D::new([track.clone()])
                    .with_colors([rerun::Color::from_rgb(80, 220, 120)]),
            )
            .map_err(|e| format!("{label}: log tcp track: {e}"))?;
            Some(track)
        }
        None => None,
    };

    for (i, s) in rep.samples.iter().enumerate() {
        rec.set_time_sequence("t_ms", s.t_ms as i64);
        let cursor = rerun::Points3D::new([[s.j_deg[0], s.j_deg[1], s.j_deg[2]]])
            .with_radii([0.05])
            .with_colors([rerun::Color::from_rgb(255, 80, 80)]);
        rec.log(format!("traj/{label}/cursor"), &cursor)
            .map_err(|e| format!("{label}: log cursor: {e}"))?;
        if let Some(track) = &tcp {
            let p = rerun::Points3D::new([track[i]])
                .with_radii([8.0])
                .with_colors([rerun::Color::from_rgb(80, 220, 120)]);
            rec.log(format!("traj/{label}/tcp_cursor"), &p)
                .map_err(|e| format!("{label}: log tcp cursor: {e}"))?;
        }
        for (j, v) in s.j_deg.iter().enumerate() {
            rec.log(
                format!("joints/{label}/J{}", j + 1),
                &rerun::Scalars::new([*v]),
            )
            .map_err(|e| format!("{label}: log scalar: {e}"))?;
        }
    }
    Ok(tcp.unwrap_or_default())
}

/// 一条**已规划**的采样（`rgx plan --out` 的 JSONL 行里用得着的三个字段）。
#[derive(Debug, Clone, PartialEq)]
pub struct PlanSample {
    /// 相对本段起点的秒数。
    pub t_s: f64,
    /// 6 轴关节角（度）。
    pub joints: [f64; 6],
    /// TCP（mm）；没给模型做 FK 时为 `None`。
    pub tcp: Option<[f64; 3]>,
}

/// 解析 `rgx plan --out` 的 JSONL（一行一个采样）。
///
/// 返回 `(samples, skipped)`：`joints` 缺/null 的行（L 段没给模型时是 `null`）**跳过并计数**，
/// 不静默丢也不整份失败；JSON 坏了 / `joints` 存在但不是 6 个有限数字的数组 / `t_s` 缺失、
/// 非数值（含字符串 `"0"`）或为负 ⇒ 报错（宁可红，不猜）。
/// 口径与 [`crate::studio::traj::Traj::from_jsonl_str`] 一致（见 `tests/studio_traj_contract.rs`）。
pub fn parse_plan_jsonl(text: &str) -> Result<(Vec<PlanSample>, usize), String> {
    let mut samples = Vec::new();
    let mut skipped = 0usize;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("line {}: not JSON: {e}", n + 1))?;
        // `t_s` 先于 joints 校验：缺字段 / 非数值 / 负值一律 Err（时间轴塌成 0 是静默失败）。
        let t_val = v
            .get("t_s")
            .ok_or_else(|| format!("line {}: missing required field t_s", n + 1))?;
        let t_s = t_val
            .as_f64()
            .ok_or_else(|| format!("line {}: t_s must be a number, got {t_val}", n + 1))?;
        if !t_s.is_finite() || t_s < 0.0 {
            return Err(format!(
                "line {}: t_s={t_s} must be a finite non-negative number",
                n + 1
            ));
        }
        if t_s > MAX_REPLAY_T_S {
            return Err(format!(
                "line {}: t_s={t_s} exceeds replay millisecond range (max {MAX_REPLAY_T_S} s)",
                n + 1
            ));
        }

        // `tcp` 显式校验（在 joints 跳过之前）：缺键/null 才是「无 TCP」；
        // 存在但非对象/缺 x,y,z/错类型/未知键/非有限一律 Err，不静默当 None。
        let tcp = match v.get("tcp") {
            None | Some(serde_json::Value::Null) => None,
            Some(t) => {
                let obj = t.as_object().ok_or_else(|| {
                    format!(
                        "line {}: tcp must be null or an object with x,y,z, got {t}",
                        n + 1
                    )
                })?;
                for key in obj.keys() {
                    if !["x", "y", "z", "w", "p", "r"].contains(&key.as_str()) {
                        return Err(format!(
                            "line {}: tcp has unknown key {key:?} (allowed: x,y,z,w,p,r)",
                            n + 1
                        ));
                    }
                }
                for key in ["x", "y", "z", "w", "p", "r"] {
                    if let Some(x) = obj.get(key) {
                        let f = x.as_f64().ok_or_else(|| {
                            format!("line {}: tcp.{key} must be a number, got {x}", n + 1)
                        })?;
                        if !f.is_finite() {
                            return Err(format!("line {}: tcp.{key} is not finite: {f}", n + 1));
                        }
                    }
                }
                let mut vals = [0.0f64; 3];
                for (i, key) in ["x", "y", "z"].iter().enumerate() {
                    let x = obj
                        .get(*key)
                        .ok_or_else(|| format!("line {}: tcp missing required key {key}", n + 1))?;
                    vals[i] = x
                        .as_f64()
                        .ok_or_else(|| format!("line {}: tcp.{key} must be a number", n + 1))?;
                }
                Some(vals)
            }
        };

        // `joints` 缺键或 `null` ⇒ 保留 missing 语义（跳过并计数）；
        // 存在但不是「6 个有限数字的数组」⇒ Err（修前非数组类型被静默并入 skipped）。
        let Some(joints_val) = v.get("joints").filter(|j| !j.is_null()) else {
            skipped += 1;
            continue;
        };
        let joints = joints_val.as_array().ok_or_else(|| {
            format!(
                "line {}: joints must be an array of 6 numbers, got {joints_val}",
                n + 1
            )
        })?;
        if joints.len() != 6 {
            return Err(format!("line {}: joints needs 6 numbers", n + 1));
        }
        let mut j = [0.0f64; 6];
        for (k, slot) in j.iter_mut().enumerate() {
            let x = joints[k]
                .as_f64()
                .ok_or_else(|| format!("line {}: joints[{k}] is not a number", n + 1))?;
            if !x.is_finite() {
                return Err(format!("line {}: joints[{k}] is not finite: {x}", n + 1));
            }
            *slot = x;
        }
        samples.push(PlanSample {
            t_s,
            joints: j,
            tcp,
        });
    }
    Ok((samples, skipped))
}

/// 把 `rgx plan --out` 的采样序列记成 `.rrd`（人腿：Rerun Viewer 打开回放）。
///
/// 实体名与 [`log_report`] **同一套**（`traj/{label}/joint_space` /
/// `tcp_space` / cursor / `joints/{label}/J1..J6`）⇒ 规划回放与 golden 回放在
/// Viewer 里是同一张图的两种来源，不用另学一套口径。
///
/// `tcp` 只在**所有**样本都有时才画幽灵线：缺一截的线会被误读成「这段没走」。
pub fn log_plan(
    rec: &rerun::RecordingStream,
    label: &str,
    samples: &[PlanSample],
) -> Result<(), String> {
    if samples.is_empty() {
        return Err(format!("{label}: empty samples"));
    }
    for (i, s) in samples.iter().enumerate() {
        if !s.t_s.is_finite() || s.t_s < 0.0 || s.t_s > MAX_REPLAY_T_S {
            return Err(format!(
                "{label}: samples[{i}].t_s={} must be finite in [0, {MAX_REPLAY_T_S}]",
                s.t_s
            ));
        }
        if let Some((j, v)) = s.joints.iter().enumerate().find(|(_, v)| !v.is_finite()) {
            return Err(format!(
                "{label}: samples[{i}].joints[{j}] is not finite ({v})"
            ));
        }
        if let Some(tcp) = s.tcp
            && let Some((k, v)) = tcp.iter().enumerate().find(|(_, v)| !v.is_finite())
        {
            return Err(format!(
                "{label}: samples[{i}].tcp[{k}] is not finite ({v})"
            ));
        }
    }
    let joint_pts: Vec<[f64; 3]> = samples
        .iter()
        .map(|s| [s.joints[0], s.joints[1], s.joints[2]])
        .collect();
    rec.log_static(
        format!("traj/{label}/joint_space"),
        &rerun::LineStrips3D::new([joint_pts]),
    )
    .map_err(|e| format!("{label}: log joint track: {e}"))?;

    let tcp: Option<Vec<[f64; 3]>> = samples.iter().map(|s| s.tcp).collect();
    if let Some(track) = &tcp {
        rec.log_static(
            format!("traj/{label}/tcp_space"),
            &rerun::LineStrips3D::new([track.clone()])
                .with_colors([rerun::Color::from_rgb(80, 220, 120)]),
        )
        .map_err(|e| format!("{label}: log tcp track: {e}"))?;
    }

    for (i, s) in samples.iter().enumerate() {
        rec.set_time_sequence("t_ms", (s.t_s * 1000.0).round() as i64);
        rec.log(
            format!("traj/{label}/cursor"),
            &rerun::Points3D::new([[s.joints[0], s.joints[1], s.joints[2]]])
                .with_radii([0.05])
                .with_colors([rerun::Color::from_rgb(255, 80, 80)]),
        )
        .map_err(|e| format!("{label}: log cursor: {e}"))?;
        if let Some(track) = &tcp {
            rec.log(
                format!("traj/{label}/tcp_cursor"),
                &rerun::Points3D::new([track[i]])
                    .with_radii([8.0])
                    .with_colors([rerun::Color::from_rgb(80, 220, 120)]),
            )
            .map_err(|e| format!("{label}: log tcp cursor: {e}"))?;
        }
        for (j, v) in s.joints.iter().enumerate() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_drive::golden::{GoldenReport, GoldenSample, ProfilerReport, SourceInfo};
    use std::collections::BTreeMap;

    /// 最小 6 轴合成 def：**不读本机 ROBOGUIDE 库** ⇒ 任何机器都能跑这些断言。
    ///
    /// 关节轴彼此平行（都绕局部 Z），零位放置带 X 偏移 ⇒ 转 J1 就会让 TCP 动，
    /// 足以暴露「把关节角当 XYZ」这种占位口径。
    const SYNTH_DEF: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<RobotCadFolder>
  <RobotCadFile Name="SYNTH_6AX" CadFileName="synth_6ax-3d.csb">
    <RobotUnit Name="SYNTH_6AX">
      <UnitLink Name="Base" JointAxisIndex="-1" PxyzRxyzIndex="-1">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="0" Py="0" Pz="0" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis1" JointAxisIndex="0" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="0" Py="0" Pz="300" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis2" JointAxisIndex="1" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="0" Py="0" Pz="600" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis3" JointAxisIndex="2" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="400" Py="0" Pz="600" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis4" JointAxisIndex="3" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="800" Py="0" Pz="600" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis5" JointAxisIndex="4" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="800" Py="0" Pz="900" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="Axis6" JointAxisIndex="5" PxyzRxyzIndex="5">
        <PxyzRxyzToZeroMul><PxyzRxyzDegree Px="800" Py="0" Pz="1200" Rx="0" Ry="0" Rz="0"/></PxyzRxyzToZeroMul>
      </UnitLink>
      <UnitLink Name="FacePlate" JointAxisIndex="-1" PxyzRxyzIndex="-1">
        <PxyzRxyzByPostMul><PxyzRxyzDegree Px="800" Py="0" Pz="1250" Rx="0" Ry="0" Rz="0"/></PxyzRxyzByPostMul>
      </UnitLink>
    </RobotUnit>
  </RobotCadFile>
</RobotCadFolder>"#;

    fn synth_model() -> RobotModel {
        model::parse_robot_def(SYNTH_DEF).expect("synthetic def should parse")
    }

    fn report(samples: Vec<[f64; 6]>) -> GoldenReport {
        let samples = samples
            .into_iter()
            .enumerate()
            .map(|(i, j_deg)| GoldenSample {
                t_ms: (i as u64) * 500,
                j_deg,
            })
            .collect();
        GoldenReport {
            schema_version: rgx_drive::golden::GOLDEN_SCHEMA_VERSION.to_string(),
            program: "SYNTH_MOVE".to_string(),
            robot_model: "M-10iA/12".to_string(),
            source: SourceInfo {
                tool: "synthetic".to_string(),
                version: "0.0".to_string(),
                collected_by: "rgx-viz unit test".to_string(),
            },
            collected_at: "2026-12-09T00:00:00Z".to_string(),
            samples,
            profiler: ProfilerReport {
                total_s: 1.0,
                motion_s: 0.9,
                io_wait_s: 0.1,
                segments: Vec::new(),
            },
            meta: BTreeMap::new(),
        }
    }

    fn fixture_report() -> GoldenReport {
        report(vec![
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [30.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [30.0, -20.0, 10.0, 15.0, -25.0, 5.0],
        ])
    }

    /// ① TCP 序列与直接调 `fk::forward` 逐 sample 一致（< 0.01 mm）。
    #[test]
    fn tcp_track_matches_fk_forward_within_0_01mm() {
        let m = synth_model();
        let rep = fixture_report();
        let track = tcp_track(&rep, &m).expect("tcp track");
        assert_eq!(track.len(), rep.samples.len(), "one TCP point per sample");
        for (p, s) in track.iter().zip(&rep.samples) {
            let direct = fk::forward(&m, &s.j_deg)
                .expect("fk forward")
                .tcp_position();
            let d = (0..3)
                .map(|k| (p[k] - direct[k]).abs())
                .fold(0.0f64, f64::max);
            assert!(d < 0.01, "t={}ms: {p:?} vs {direct:?} ({d} mm)", s.t_ms);
        }
    }

    /// TCP 轨迹要么必须真的动、要么必须**不等于**关节空间占位坐标（否则就是没接 FK）。
    #[test]
    fn tcp_track_is_not_the_joint_space_placeholder() {
        let m = synth_model();
        let rep = fixture_report();
        let track = tcp_track(&rep, &m).expect("tcp track");
        for (p, s) in track.iter().zip(&rep.samples) {
            let placeholder = [s.j_deg[0], s.j_deg[1], s.j_deg[2]];
            let d = (0..3)
                .map(|k| (p[k] - placeholder[k]).abs())
                .fold(0.0f64, f64::max);
            assert!(d > 1.0, "t={}ms: tcp {p:?} looks like joint space", s.t_ms);
        }
        assert_ne!(track[0], track[1], "J1 30° must move the TCP");
    }

    /// 模型名规范化：采集标签 → 库文件名候选（实测 `M-10iA/12` → `M10iA_12`）。
    #[test]
    fn model_candidates_cover_library_file_naming() {
        let cands = model_candidates("M-10iA/12");
        assert_eq!(cands.first().map(String::as_str), Some("M-10iA/12"));
        assert!(cands.contains(&"M-10iA_12".to_string()), "{cands:?}");
        assert!(cands.contains(&"M10iA_12".to_string()), "{cands:?}");
        assert!(model_candidates("").is_empty());
    }

    /// ③ 负控：模型名不存在 ⇒ 可读的错误（不 panic、带指路），且不依赖本机库。
    #[test]
    fn resolve_model_reports_actionable_error_for_unknown_label() {
        let err = resolve_model("NO-SUCH_MODEL/999", None).expect_err("must not resolve");
        assert!(err.contains("cannot resolve robot model"), "{err}");
        assert!(err.contains("NO-SUCH_MODEL"), "{err}");
        assert!(err.contains("--model"), "{err}");
        assert!(err.contains("RGX_ROBOT_LIB"), "{err}");
    }

    /// 带模型写 `.rrd`：能落盘且字节 > 0（rrd 不可读 ⇒ 内容由上面的纯函数断言）。
    #[test]
    fn parse_plan_jsonl_keeps_good_rows_and_counts_skips() {
        let text = r#"{"t_s":0.0,"joints":[0,0,0,0,45,0],"tcp":{"x":1,"y":2,"z":3}}
{"t_s":0.05,"joints":null,"tcp":{"x":1,"y":2,"z":3}}
{"t_s":0.1,"joints":[1,2,3,4,5,6]}
"#;
        let (samples, skipped) = parse_plan_jsonl(text).expect("parse");
        assert_eq!(samples.len(), 2);
        assert_eq!(skipped, 1);
        assert_eq!(samples[0].tcp, Some([1.0, 2.0, 3.0]));
        assert_eq!(samples[1].tcp, None);
        // 坏 JSON 与坏 joints 都要报错（不猜）。
        assert!(parse_plan_jsonl("{not json").is_err());
        assert!(parse_plan_jsonl(r#"{"joints":[1,2,3]}"#).is_err());
    }

    /// 严格口径（对齐 `studio::traj::Traj::from_jsonl_str`）：非数组 `joints` 不得再被
    /// 静默并入 skipped；`t_s` 缺失/非数值/负值一律 Err（修前静默成 0.0 ⇒ 时间轴塌）。
    #[test]
    fn parse_plan_jsonl_rejects_non_array_joints_and_bad_t_s() {
        // 非数组 joints（修前全部落进 skipped）。
        for row in [
            r#"{"t_s":0.0,"joints":"1,2,3,4,5,6"}"#,
            r#"{"t_s":0.0,"joints":123}"#,
            r#"{"t_s":0.0,"joints":{"j1":0}}"#,
            r#"{"t_s":0.0,"joints":true}"#,
        ] {
            let err = parse_plan_jsonl(row)
                .err()
                .unwrap_or_else(|| panic!("非数组 joints 必须 Err：{row}"));
            assert!(err.contains("joints"), "错误需指出 joints：{err}");
            assert!(err.contains("line 1"), "错误需带行号：{err}");
        }

        // 缺 t_s / t_s 非数值 / 负值。
        for row in [
            r#"{"joints":[0,0,0,0,0,0]}"#,
            r#"{"t_s":null,"joints":[0,0,0,0,0,0]}"#,
            r#"{"t_s":"0","joints":[0,0,0,0,0,0]}"#,
            r#"{"t_s":-0.001,"joints":[0,0,0,0,0,0]}"#,
            // joints:null 行同样不能躲过 t_s 校验。
            r#"{"joints":null}"#,
        ] {
            let err = parse_plan_jsonl(row)
                .err()
                .unwrap_or_else(|| panic!("坏 t_s 必须 Err：{row}"));
            assert!(err.contains("t_s"), "错误需指出 t_s：{err}");
            assert!(err.contains("line 1"), "错误需带行号：{err}");
        }

        // joints:null 仍保留 missing/跳过语义（不整份失败）。
        let (samples, skipped) =
            parse_plan_jsonl(r#"{"t_s":0.0,"joints":null}"#).expect("joints:null 合法");
        assert!(samples.is_empty());
        assert_eq!(skipped, 1);
    }

    #[test]
    fn log_plan_writes_bytes_and_requires_samples() {
        let out = std::env::temp_dir().join(format!("rgx-viz-plan-{}.rrd", std::process::id()));
        let rec = rerun::RecordingStreamBuilder::new("rgx_plan_test")
            .save(&out)
            .expect("open rrd");
        let samples = [
            PlanSample {
                t_s: 0.0,
                joints: [0.0, 0.0, 0.0, 0.0, 45.0, 0.0],
                tcp: Some([820.0, 0.0, 825.0]),
            },
            PlanSample {
                t_s: 0.5,
                joints: [10.0, 20.0, 20.0, 0.0, 30.0, 0.0],
                tcp: Some([900.0, 0.0, 900.0]),
            },
        ];
        log_plan(&rec, "plan", &samples).expect("log plan");
        // 空采样必须报错（不留「看起来回放成功」的空文件）。
        assert!(log_plan(&rec, "empty", &[]).is_err());
        drop(rec);
        let n = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        assert!(n > 0, "plan .rrd 必须是合法非空文件，实际 {n} 字节");
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn log_report_with_model_writes_bytes() {
        let m = synth_model();
        let rep = fixture_report();
        let out =
            std::env::temp_dir().join(format!("rgx-viz-replay-tcp-{}.rrd", std::process::id()));
        let rec = rerun::RecordingStreamBuilder::new("rgx_viz_test")
            .save(&out)
            .expect("open rrd");
        log_report(&rec, "unit", &rep, Some(&m)).expect("log report with tcp");
        let track = tcp_track(&rep, &m).expect("tcp track");
        let logged = log_report(&rec, "unit2", &rep, Some(&m)).expect("log report with tcp");
        assert_eq!(
            logged, track,
            "log_report 应回传与 tcp_track 同源的 TCP 序列"
        );
        log_meta(&rec, "unit: tcp ghost line = rgx_kin::fk::forward").expect("meta");
        drop(rec);
        let size = std::fs::metadata(&out).map(|md| md.len()).unwrap_or(0);
        assert!(size > 0, "{} bytes", size);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn parse_plan_jsonl_rejects_malformed_tcp_and_unrepresentable_time() {
        let bad: &[(&str, &str)] = &[
            (r#"{"t_s":0.0,"joints":null,"tcp":"bad"}"#, "tcp"),
            (r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":[1,2,3]}"#, "tcp"),
            (
                r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2}}"#,
                "tcp",
            ),
            (
                r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2,"z":"3"}}"#,
                "tcp",
            ),
            (
                r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2,"z":null}}"#,
                "tcp",
            ),
            (
                r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2,"z":3,"w":"bad"}}"#,
                "tcp",
            ),
            (
                r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2,"z":3,"extra":4}}"#,
                "tcp",
            ),
            (r#"{"t_s":1e308,"joints":null}"#, "t_s"),
        ];
        for (row, needle) in bad {
            let err = parse_plan_jsonl(row)
                .err()
                .unwrap_or_else(|| panic!("坏 plan 行必须 Err：{row}"));
            assert!(err.contains("line 1"), "{row}: {err}");
            assert!(err.contains(needle), "{row}: {err}");
        }

        // 正控：六键 tcp / null / 缺全省略语义不变。
        let (samples, skipped) = parse_plan_jsonl(concat!(
            r#"{"t_s":0.0,"joints":[0,0,0,0,0,0],"tcp":{"x":1,"y":2,"z":3,"w":4,"p":5,"r":6}}"#,
            "\n",
            r#"{"t_s":0.1,"joints":null,"tcp":null}"#,
            "\n",
            r#"{"t_s":0.2,"joints":[0,0,0,0,0,0]}"#,
            "\n"
        ))
        .expect("合法 plan 行");
        assert_eq!(samples.len(), 2);
        assert_eq!(skipped, 1);
        assert_eq!(samples[0].tcp, Some([1.0, 2.0, 3.0]));
        assert_eq!(samples[1].tcp, None);
    }

    #[test]
    fn log_report_rejects_invalid_golden_and_unrepresentable_timestamps() {
        let m = synth_model();
        let out =
            std::env::temp_dir().join(format!("rgx-viz-replay-invalid-{}.rrd", std::process::id()));
        let rec = rerun::RecordingStreamBuilder::new("rgx_viz_invalid_test")
            .save(&out)
            .expect("open rrd");
        let mut bad_schema = fixture_report();
        bad_schema.schema_version = "rgx-golden/v9.9".to_string();
        let mut bad_grid = fixture_report();
        bad_grid.samples[1].t_ms = bad_grid.samples[0].t_ms;
        let mut bad_joint = fixture_report();
        bad_joint.samples[0].j_deg[0] = f64::NAN;
        let mut bad_prof = fixture_report();
        bad_prof.profiler.io_wait_s = -1.0;
        let mut huge_t = report(vec![[0.0; 6]]);
        huge_t.samples[0].t_ms = u64::MAX;
        for (name, rep, needle) in [
            ("schema", bad_schema, "schema_version"),
            ("grid", bad_grid, "t_ms"),
            ("joint", bad_joint, "j_deg"),
            ("profiler", bad_prof, "profiler.io_wait_s"),
            ("huge_t", huge_t, "timeline"),
        ] {
            let err = log_report(&rec, "bad", &rep, Some(&m))
                .expect_err("invalid golden must fail replay");
            assert!(err.contains(needle), "{name}: {err}");
        }
        // 空样本仍报 empty samples。
        let empty = report(vec![]);
        let err = log_report(&rec, "empty", &empty, Some(&m)).expect_err("empty");
        assert!(err.contains("empty samples"), "{err}");
        drop(rec);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn log_plan_rejects_nonfinite_or_out_of_range_samples() {
        let out =
            std::env::temp_dir().join(format!("rgx-viz-plan-invalid-{}.rrd", std::process::id()));
        let rec = rerun::RecordingStreamBuilder::new("rgx_viz_plan_invalid")
            .save(&out)
            .expect("open rrd");
        let base = PlanSample {
            t_s: 0.1,
            joints: [0.0; 6],
            tcp: Some([1.0, 2.0, 3.0]),
        };
        for (name, mutate, needle) in [
            (
                "nan_t",
                Box::new(|s: &mut PlanSample| s.t_s = f64::NAN) as Box<dyn Fn(&mut PlanSample)>,
                "t_s",
            ),
            ("neg_t", Box::new(|s: &mut PlanSample| s.t_s = -1.0), "t_s"),
            (
                "huge_t",
                Box::new(|s: &mut PlanSample| s.t_s = 1e308),
                "t_s",
            ),
            (
                "inf_joint",
                Box::new(|s: &mut PlanSample| s.joints[2] = f64::INFINITY),
                "joints",
            ),
            (
                "nan_tcp",
                Box::new(|s: &mut PlanSample| s.tcp = Some([1.0, f64::NAN, 3.0])),
                "tcp",
            ),
        ] {
            let mut s = base.clone();
            mutate(&mut s);
            let err = log_plan(&rec, "bad", std::slice::from_ref(&s))
                .expect_err("bad plan sample must fail");
            assert!(err.contains(needle), "{name}: {err}");
        }
        drop(rec);
        let _ = std::fs::remove_file(&out);
    }
}
