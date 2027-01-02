//! 金标准 schema（`rgx-golden/v0.1`）与差分对拍。
//!
//! 金标准 = ROBOGUIDE（保真裁判）对同一 TP 程序导出的关节角时间序列 + Profiler 分段节拍。
//! 采集入口见 `scripts/collect_golden.py`；判据（G0.2/G0.3/G3.2/G3.3）见
//! `docs/acceptance-gates.md`。校验与差分**只在本模块实现一份**，CLI 与采集脚本共用，
//! 避免契约多副本不同步。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 当前金标准 schema 版本。
pub const GOLDEN_SCHEMA_VERSION: &str = "rgx-golden/v0.1";

/// 单个采样点：`t_ms` 为程序内相对时间，`j_deg` 为 J1–J6 关节角（度）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldenSample {
    pub t_ms: u64,
    pub j_deg: [f64; 6],
}

/// Profiler 汇总（口径对齐 ROBOGUIDE Profiler 弹窗：Total / Motion / I/O Wait）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfilerReport {
    pub total_s: f64,
    pub motion_s: f64,
    pub io_wait_s: f64,
    #[serde(default)]
    pub segments: Vec<ProfilerSegment>,
}

/// 按指令行的分段耗时。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfilerSegment {
    pub line: u32,
    pub label: String,
    pub t_s: f64,
}

/// 数据来源元信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub tool: String,
    pub version: String,
    pub collected_by: String,
}

/// 一份金标准报告。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoldenReport {
    pub schema_version: String,
    pub program: String,
    pub robot_model: String,
    pub source: SourceInfo,
    pub collected_at: String,
    pub samples: Vec<GoldenSample>,
    pub profiler: ProfilerReport,
    #[serde(default)]
    pub meta: BTreeMap<String, String>,
}

/// 解析 JSON 文本为金标准报告（不做业务校验，校验走 [`GoldenReport::validate`]）。
pub fn parse(json: &str) -> Result<GoldenReport, String> {
    serde_json::from_str(json).map_err(|e| format!("parse error: {e}"))
}

impl GoldenReport {
    /// 结构校验：schema 版本、非空、时间栅格严格递增、节拍非负。
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errs = Vec::new();
        if self.schema_version != GOLDEN_SCHEMA_VERSION {
            errs.push(format!(
                "schema_version: expected {GOLDEN_SCHEMA_VERSION}, got {}",
                self.schema_version
            ));
        }
        if self.program.trim().is_empty() {
            errs.push("program: empty".to_string());
        }
        if self.robot_model.trim().is_empty() {
            errs.push("robot_model: empty".to_string());
        }
        if self.samples.is_empty() {
            errs.push("samples: empty".to_string());
        }
        for (i, s) in self.samples.iter().enumerate() {
            for (j, v) in s.j_deg.iter().enumerate() {
                if !v.is_finite() {
                    errs.push(format!("samples[{i}].j_deg[{j}]: non-finite value {v}"));
                }
            }
        }
        for (i, w) in self.samples.windows(2).enumerate() {
            if w[1].t_ms <= w[0].t_ms {
                errs.push(format!(
                    "samples[{}/{}]: t_ms not strictly increasing ({} then {})",
                    i,
                    i + 1,
                    w[0].t_ms,
                    w[1].t_ms
                ));
            }
        }
        if !self.profiler.total_s.is_finite() || self.profiler.total_s <= 0.0 {
            errs.push(format!(
                "profiler.total_s: must be finite and > 0 (got {})",
                self.profiler.total_s
            ));
        }
        if !self.profiler.motion_s.is_finite() || self.profiler.motion_s < 0.0 {
            errs.push(format!(
                "profiler.motion_s: must be finite and >= 0 (got {})",
                self.profiler.motion_s
            ));
        }
        if !self.profiler.io_wait_s.is_finite() || self.profiler.io_wait_s < 0.0 {
            errs.push(format!(
                "profiler.io_wait_s: must be finite and >= 0 (got {})",
                self.profiler.io_wait_s
            ));
        }
        for (i, seg) in self.profiler.segments.iter().enumerate() {
            if !seg.t_s.is_finite() || seg.t_s < 0.0 {
                errs.push(format!(
                    "profiler.segments[{i}].t_s: must be finite and >= 0 (got {})",
                    seg.t_s
                ));
            }
        }
        if errs.is_empty() { Ok(()) } else { Err(errs) }
    }
}

/// 差分容差。默认值即门禁判据：关节角 G3.2（≤0.1°）、节拍 G3.3（≤7%）。
/// `max_gap_ms`：插值对齐差分允许的最大采样空洞（不静默外推）。
#[derive(Debug, Clone, Copy)]
pub struct DiffTolerances {
    pub joint_deg: f64,
    pub cycle_pct: f64,
    pub max_gap_ms: u64,
}

impl Default for DiffTolerances {
    fn default() -> Self {
        Self {
            joint_deg: 0.1,
            cycle_pct: 7.0,
            max_gap_ms: 250,
        }
    }
}

/// 差分结果。`is_clean()` 为真才允许放行（G0.3 幂等判据：同数据两次采集 diff 必须 clean）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiffReport {
    pub samples_compared: usize,
    pub max_joint_dev_deg: f64,
    pub cycle_delta_pct: f64,
    pub max_segment_delta_pct: f64,
    pub violations: Vec<String>,
}

impl DiffReport {
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

const MAX_VIOLATIONS: usize = 20;

/// 校验差分容差：关节角/节拍容差必须 finite 且非负。
/// 返回 true 表示合法；非法项会写入 `invalid tolerance: ...` violation。
fn validate_tolerance(tol: DiffTolerances, r: &mut DiffReport) -> bool {
    let mut ok = true;
    if !tol.joint_deg.is_finite() || tol.joint_deg < 0.0 {
        r.violations.push(format!(
            "invalid tolerance: joint_deg must be finite and >= 0 (got {})",
            tol.joint_deg
        ));
        ok = false;
    }
    if !tol.cycle_pct.is_finite() || tol.cycle_pct < 0.0 {
        r.violations.push(format!(
            "invalid tolerance: cycle_pct must be finite and >= 0 (got {})",
            tol.cycle_pct
        ));
        ok = false;
    }
    ok
}

/// 逐点对拍 `a`（金标准/裁判）与 `b`（自研输出），要求同一时间栅格（严格口径）。
///
/// 关节角逐点超容差记 violation；节拍按 total_s 百分比判；分段差异只记最大值供参考。
pub fn diff(a: &GoldenReport, b: &GoldenReport, tol: DiffTolerances) -> DiffReport {
    let mut r = DiffReport::default();
    if !validate_tolerance(tol, &mut r) {
        return r;
    }
    if a.samples.len() != b.samples.len() {
        r.violations.push(format!(
            "sample count mismatch: {} vs {}",
            a.samples.len(),
            b.samples.len()
        ));
    }
    let n = a.samples.len().min(b.samples.len());
    r.samples_compared = n;
    for (i, (sa, sb)) in a.samples.iter().zip(b.samples.iter()).take(n).enumerate() {
        if sa.t_ms != sb.t_ms {
            r.violations.push(format!(
                "samples[{i}]: t_ms mismatch {} vs {}",
                sa.t_ms, sb.t_ms
            ));
        }
        for j in 0..6 {
            let dev = (sa.j_deg[j] - sb.j_deg[j]).abs();
            if !dev.is_finite() {
                r.violations.push(format!(
                    "samples[{i}].j_deg[{j}]: non-finite joint deviation (a={}, b={})",
                    sa.j_deg[j], sb.j_deg[j]
                ));
                continue;
            }
            r.max_joint_dev_deg = r.max_joint_dev_deg.max(dev);
            if dev > tol.joint_deg {
                r.violations.push(format!(
                    "samples[{i}].J{}: dev {dev:.4} deg > tol {}",
                    j + 1,
                    tol.joint_deg
                ));
            }
        }
        if r.violations.len() >= MAX_VIOLATIONS {
            break;
        }
    }
    compare_totals(a, b, tol, &mut r);
    truncate_violations(&mut r);
    r
}

/// 时间栅格首个非严格递增问题（无则 None）：`t_ms` 必须严格递增，
/// 否则任何依赖二分/相邻跨度减法的比较都无定义。
fn time_grid_violation(report: &GoldenReport, side: &str) -> Option<String> {
    for (i, w) in report.samples.windows(2).enumerate() {
        if w[1].t_ms <= w[0].t_ms {
            return Some(format!(
                "{side}.samples[{}/{}]: t_ms not strictly increasing ({} then {})",
                i,
                i + 1,
                w[0].t_ms,
                w[1].t_ms
            ));
        }
    }
    None
}

/// 插值对齐差分：在 `a` 的时间栅格上对 `b` 线性插值后逐点对拍（**默认口径**）。
///
/// 轮询采样的时间栅格天然不重合，G0.3 幂等判据用本口径：同一程序采两次，
/// 轨迹在容差内一致即 CLEAN。`b` 覆盖不了 `a` 的时间范围、或查询点落在
/// `> max_gap_ms` 的采样空洞里，记 violation（不静默外推）。
///
/// 防御：双方 `samples` 的 `t_ms` 必须严格递增；坏栅格直接记明确 violation
/// 并返回非 clean 结果（不进二分/跨度减法，绝不 panic）。
pub fn diff_aligned(a: &GoldenReport, b: &GoldenReport, tol: DiffTolerances) -> DiffReport {
    let mut r = DiffReport::default();
    if !validate_tolerance(tol, &mut r) {
        return r;
    }
    if a.samples.is_empty() || b.samples.is_empty() {
        r.violations.push("empty samples on one side".to_string());
        return r;
    }
    let mut grid_bad = false;
    for (side, report) in [("a", a), ("b", b)] {
        if let Some(v) = time_grid_violation(report, side) {
            r.violations.push(v);
            grid_bad = true;
        }
    }
    if grid_bad {
        truncate_violations(&mut r);
        return r;
    }
    r.samples_compared = a.samples.len();
    let b_first = b.samples[0].t_ms;
    let b_last = b.samples[b.samples.len() - 1].t_ms;
    for (i, sa) in a.samples.iter().enumerate() {
        let t = sa.t_ms;
        if t < b_first || t > b_last {
            r.violations.push(format!(
                "samples[{i}]: t_ms {t} outside b range [{b_first}..{b_last}] (no extrapolation)"
            ));
            if r.violations.len() >= MAX_VIOLATIONS {
                break;
            }
            continue;
        }
        let (j_at, gap) = match b.samples.binary_search_by_key(&t, |s| s.t_ms) {
            Ok(k) => (b.samples[k].j_deg, 0u64),
            Err(ins) => {
                // t 在 [b_first, b_last] 内 ⇒ ins 必在 1..len，可安全取 ins-1 / ins。
                let lo = &b.samples[ins - 1];
                let hi = &b.samples[ins];
                let span = hi.t_ms - lo.t_ms;
                let u = (t - lo.t_ms) as f64 / span as f64;
                let mut j = [0.0f64; 6];
                for (c, jc) in j.iter_mut().enumerate() {
                    *jc = lo.j_deg[c] + (hi.j_deg[c] - lo.j_deg[c]) * u;
                }
                (j, span)
            }
        };
        if gap > tol.max_gap_ms {
            r.violations.push(format!(
                "samples[{i}]: t_ms {t} falls in b gap of {gap}ms (> max {})",
                tol.max_gap_ms
            ));
        }
        for (j, jb) in j_at.iter().enumerate() {
            let dev = (sa.j_deg[j] - jb).abs();
            if !dev.is_finite() {
                r.violations.push(format!(
                    "samples[{i}].j_deg[{j}]: non-finite joint deviation (a={}, b={})",
                    sa.j_deg[j], jb
                ));
                continue;
            }
            r.max_joint_dev_deg = r.max_joint_dev_deg.max(dev);
            if dev > tol.joint_deg {
                r.violations.push(format!(
                    "samples[{i}].J{}: dev {dev:.4} deg > tol {}",
                    j + 1,
                    tol.joint_deg
                ));
            }
        }
        if r.violations.len() >= MAX_VIOLATIONS {
            break;
        }
    }
    compare_totals(a, b, tol, &mut r);
    truncate_violations(&mut r);
    r
}

/// 节拍 + 分段对比（两个差分口径共用）。
fn compare_totals(a: &GoldenReport, b: &GoldenReport, tol: DiffTolerances, r: &mut DiffReport) {
    let a_total = a.profiler.total_s;
    let b_total = b.profiler.total_s;
    let mut total_ok = true;
    if !a_total.is_finite() {
        r.violations
            .push(format!("profiler.total_s: non-finite in a (got {a_total})"));
        total_ok = false;
    } else if a_total <= 0.0 {
        r.violations.push(format!(
            "profiler.total_s: non-positive in a (got {a_total})"
        ));
        total_ok = false;
    }
    if !b_total.is_finite() {
        r.violations
            .push(format!("profiler.total_s: non-finite in b (got {b_total})"));
        total_ok = false;
    } else if b_total <= 0.0 {
        r.violations.push(format!(
            "profiler.total_s: non-positive in b (got {b_total})"
        ));
        total_ok = false;
    }
    if total_ok {
        let d = (b_total - a_total).abs() / a_total * 100.0;
        if d.is_finite() {
            r.cycle_delta_pct = d;
            if d > tol.cycle_pct {
                r.violations
                    .push(format!("cycle time delta {d:.2}% > tol {}%", tol.cycle_pct));
            }
        } else {
            r.violations
                .push(format!("cycle time delta: non-finite ({d})"));
        }
    }
    for (side, profiler) in [("a", &a.profiler), ("b", &b.profiler)] {
        if !profiler.motion_s.is_finite() {
            r.violations.push(format!(
                "profiler.motion_s: non-finite in {side} (got {})",
                profiler.motion_s
            ));
        }
        if !profiler.io_wait_s.is_finite() {
            r.violations.push(format!(
                "profiler.io_wait_s: non-finite in {side} (got {})",
                profiler.io_wait_s
            ));
        }
        for (k, seg) in profiler.segments.iter().enumerate() {
            if !seg.t_s.is_finite() {
                r.violations.push(format!(
                    "profiler.segments[{k}].t_s: non-finite in {side} (got {})",
                    seg.t_s
                ));
            }
        }
    }
    if !a.profiler.segments.is_empty() && a.profiler.segments.len() == b.profiler.segments.len() {
        for (sa, sb) in a.profiler.segments.iter().zip(b.profiler.segments.iter()) {
            if sa.t_s.is_finite() && sb.t_s.is_finite() && sa.t_s > 0.0 {
                let d = (sb.t_s - sa.t_s).abs() / sa.t_s * 100.0;
                if d.is_finite() {
                    r.max_segment_delta_pct = r.max_segment_delta_pct.max(d);
                } else {
                    r.violations
                        .push(format!("segment delta: non-finite ({d})"));
                }
            }
        }
    }
}

fn truncate_violations(r: &mut DiffReport) {
    if r.violations.len() > MAX_VIOLATIONS {
        r.violations.truncate(MAX_VIOLATIONS);
        r.violations.push("... (truncated)".to_string());
    }
}

/// 把时间栅格重基到**运动起始**（首个偏离起始位姿 > `eps_deg` 的采样点）为 t=0。
///
/// 轮询采集的 t0 锚点是 RUN 派发时刻，两次运行的启动延迟不同（100–500ms 抖动），
/// 直接对比会把相位差算成轨迹偏差。幂等判据先做运动起始对齐再差分。
///
/// 防御：输入 `t_ms` 非严格递增时不做重基（原样返回），避免 `t_ms - onset_t`
/// 的 u64 下溢 panic；后续 `validate`/`diff_aligned` 会报明确的 `t_ms` 错误。
pub fn rebase_to_onset(report: &GoldenReport, eps_deg: f64) -> GoldenReport {
    let mut out = report.clone();
    if report.samples.is_empty() {
        return out;
    }
    if time_grid_violation(report, "report").is_some() {
        return out;
    }
    let j0 = report.samples[0].j_deg;
    let onset_idx = report.samples.iter().position(|s| {
        s.j_deg
            .iter()
            .zip(j0.iter())
            .any(|(a, b)| (a - b).abs() > eps_deg)
    });
    let onset_t = match onset_idx {
        Some(i) => report.samples[i].t_ms,
        None => report.samples[0].t_ms, // 静止采集：锚到首采样
    };
    out.samples = report.samples[onset_idx.unwrap_or(0)..]
        .iter()
        .map(|s| GoldenSample {
            t_ms: s.t_ms.saturating_sub(onset_t),
            j_deg: s.j_deg,
        })
        .collect();
    out
}

/// 中点加密：在相邻采样对之间插入线性插值中点（G1.5 的 0 宣证通道）。
///
/// 原采样点是加密序列的**结点**，`diff_aligned(orig, refine(orig))` 必须恰好
/// 零偏差——若不为 0，是差分管道自己造偏差（插值/栅格/比较逻辑有 bug），
/// 与采集数据无关。这就是「差分恒等于 0」的机器判据。
pub fn refine_with_midpoints(report: &GoldenReport) -> GoldenReport {
    let mut out = report.clone();
    let mut samples: Vec<GoldenSample> = Vec::with_capacity(report.samples.len() * 2);
    for w in report.samples.windows(2) {
        samples.push(w[0].clone());
        let (a, b) = (&w[0], &w[1]);
        // 防御：大 t_ms 时 `a + b` 会 u64 溢出 panic；非递增栅格时 `b - a` 会下溢 panic。
        // 先做 checked_sub，再按 `a + (b-a)/2` 求中点（严格递增时必然不溢出）。
        let Some(delta) = b.t_ms.checked_sub(a.t_ms) else {
            continue; // 坏栅格：跳过该对中点，仍保留端点，不 panic
        };
        let t = a.t_ms + delta / 2;
        if t == a.t_ms || t == b.t_ms {
            continue; // 整数毫秒放不下中点，跳过（结点对不受影响）
        }
        let span = delta as f64;
        let u = (t - a.t_ms) as f64 / span;
        let mut j = [0.0f64; 6];
        for (c, jc) in j.iter_mut().enumerate() {
            *jc = a.j_deg[c] + (b.j_deg[c] - a.j_deg[c]) * u;
        }
        samples.push(GoldenSample { t_ms: t, j_deg: j });
    }
    if let Some(last) = report.samples.last() {
        samples.push(last.clone());
    }
    out.samples = samples;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(t_ms: u64, j: f64) -> GoldenSample {
        GoldenSample {
            t_ms,
            j_deg: [j; 6],
        }
    }

    fn report_with(samples: Vec<GoldenSample>, total_s: f64) -> GoldenReport {
        GoldenReport {
            schema_version: GOLDEN_SCHEMA_VERSION.to_string(),
            program: "DEMO".to_string(),
            robot_model: "M-10iA/12".to_string(),
            source: SourceInfo {
                tool: "ROBOGUIDE".to_string(),
                version: "9.40".to_string(),
                collected_by: "synthetic".to_string(),
            },
            collected_at: "2026-11-17T00:00:00Z".to_string(),
            samples,
            profiler: ProfilerReport {
                total_s,
                motion_s: total_s * 0.9,
                io_wait_s: total_s * 0.1,
                segments: vec![],
            },
            meta: BTreeMap::new(),
        }
    }

    #[test]
    fn validate_accepts_synthetic() {
        let r = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        assert!(r.validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_schema_grid_and_cycle() {
        let mut r = report_with(vec![sample(100, 0.0), sample(100, 1.0)], 0.0);
        r.schema_version = "rgx-golden/v0.0".to_string();
        let errs = r.validate().unwrap_err();
        assert!(errs.iter().any(|e| e.contains("schema_version")));
        assert!(errs.iter().any(|e| e.contains("t_ms")));
        assert!(errs.iter().any(|e| e.contains("total_s")));
    }

    #[test]
    fn diff_clean_when_identical() {
        let a = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        let r = diff(&a, &a, DiffTolerances::default());
        assert!(r.is_clean());
        assert_eq!(r.samples_compared, 2);
        assert_eq!(r.max_joint_dev_deg, 0.0);
        assert_eq!(r.cycle_delta_pct, 0.0);
    }

    #[test]
    fn diff_flags_joint_and_cycle_deviation() {
        let a = report_with(vec![sample(0, 0.0)], 10.0);
        let b = report_with(vec![sample(0, 0.5)], 11.0);
        let r = diff(&a, &b, DiffTolerances::default());
        assert!(!r.is_clean());
        assert!((r.max_joint_dev_deg - 0.5).abs() < 1e-9);
        assert!((r.cycle_delta_pct - 10.0).abs() < 1e-9);
    }

    #[test]
    fn diff_flags_grid_mismatch() {
        let a = report_with(vec![sample(0, 0.0), sample(100, 0.0)], 7.0);
        let b = report_with(vec![sample(0, 0.0), sample(200, 0.0)], 7.0);
        let r = diff(&a, &b, DiffTolerances::default());
        assert!(!r.is_clean());
        assert!(r.violations.iter().any(|v| v.contains("t_ms mismatch")));
    }

    #[test]
    fn json_roundtrip() {
        let r = report_with(vec![sample(0, 0.0)], 7.0);
        let s = serde_json::to_string(&r).unwrap();
        let back = parse(&s).unwrap();
        assert_eq!(r, back);
    }

    #[test]
    fn parse_gives_error_context() {
        assert!(parse("{not json").unwrap_err().contains("parse error"));
    }

    #[test]
    fn refine_midpoints_keep_knots_exact() {
        // G1.5 0 宣证：原采样是加密序列的结点 ⇒ 对拍必须恰好零偏差。
        let a = report_with(
            vec![
                sample(0, 0.0),
                sample(100, 1.0),
                sample(300, 5.0),
                sample(301, 5.1),
            ],
            7.0,
        );
        let r = refine_with_midpoints(&a);
        // 3 个可插入区间（(0,100) (100,300) (300,301 间隔 1ms 放不下跳过））
        assert_eq!(r.samples.len(), a.samples.len() + 2);
        let d = diff_aligned(&a, &r, DiffTolerances::default());
        assert!(d.is_clean(), "violations: {:?}", d.violations);
        assert_eq!(d.max_joint_dev_deg, 0.0);
    }

    #[test]
    fn rebase_aligns_motion_onset() {
        let a = report_with(
            vec![sample(300, 0.0), sample(400, 5.0), sample(500, 10.0)],
            7.0,
        );
        let r = rebase_to_onset(&a, 0.5);
        assert_eq!(r.samples.len(), 2); // 丢弃运动前采样
        assert_eq!(r.samples[0].t_ms, 0);
        assert_eq!(r.samples[1].t_ms, 100);
    }

    #[test]
    fn rebase_static_run_anchors_at_first() {
        let a = report_with(vec![sample(100, 0.0), sample(200, 0.0)], 7.0);
        let r = rebase_to_onset(&a, 0.5);
        assert_eq!(r.samples[0].t_ms, 0);
        assert_eq!(r.samples[1].t_ms, 100);
    }

    #[test]
    fn aligned_clean_on_same_trajectory_different_grids() {
        let a = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        let b = report_with(vec![sample(0, 0.0), sample(50, 0.5), sample(100, 1.0)], 7.0);
        let r = diff_aligned(&a, &b, DiffTolerances::default());
        assert!(r.is_clean(), "violations: {:?}", r.violations);
        assert_eq!(r.samples_compared, 2);
    }

    #[test]
    fn aligned_interpolates_and_flags_deviation() {
        let a = report_with(vec![sample(0, 0.0), sample(50, 0.5), sample(100, 1.0)], 7.0);
        let b = report_with(vec![sample(0, 0.0), sample(100, 1.2)], 7.0);
        let r = diff_aligned(&a, &b, DiffTolerances::default());
        // t=50 处 b 插值=0.6 vs a=0.5 ⇒ 0.1 不超容差；t=100 处 1.2 vs 1.0 ⇒ 超
        assert!(!r.is_clean());
        assert!((r.max_joint_dev_deg - 0.2).abs() < 1e-9);
    }

    #[test]
    fn aligned_flags_coverage_and_gap() {
        let a = report_with(vec![sample(0, 0.0), sample(300, 0.0)], 7.0);
        // b 不覆盖 t=300；且 [0..300] 空洞 300ms > max_gap 250ms
        let b = report_with(vec![sample(0, 0.0)], 7.0);
        let r = diff_aligned(&a, &b, DiffTolerances::default());
        assert!(!r.is_clean());
        assert!(r.violations.iter().any(|v| v.contains("outside b range")));

        let b2 = report_with(vec![sample(0, 0.0), sample(300, 0.0)], 7.0);
        let a2 = report_with(vec![sample(150, 0.0)], 7.0);
        let r2 = diff_aligned(&a2, &b2, DiffTolerances::default());
        assert!(!r2.is_clean());
        assert!(r2.violations.iter().any(|v| v.contains("gap")));
    }

    fn diff_tol(joint_deg: f64, cycle_pct: f64) -> DiffTolerances {
        DiffTolerances {
            joint_deg,
            cycle_pct,
            max_gap_ms: 250,
        }
    }

    #[test]
    fn validate_rejects_non_finite_joints() {
        let mut r = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        r.samples[1].j_deg[2] = f64::NAN;
        let errs = r.validate().unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("samples[1].j_deg[2]") && e.contains("non-finite")),
            "{errs:?}"
        );

        for bad in [f64::INFINITY, f64::NEG_INFINITY] {
            let mut r = report_with(vec![sample(0, 0.0)], 7.0);
            r.samples[0].j_deg[4] = bad;
            let errs = r.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("samples[0].j_deg[4]")),
                "{errs:?}"
            );
        }
        assert!(
            report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0)
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn validate_rejects_non_finite_or_negative_profiler() {
        for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let mut r = report_with(vec![sample(0, 0.0)], 7.0);
            r.profiler.total_s = bad;
            let errs = r.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("profiler.total_s")),
                "total_s={bad}: {errs:?}"
            );
        }
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            let mut r = report_with(vec![sample(0, 0.0)], 7.0);
            r.profiler.motion_s = bad;
            let errs = r.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("profiler.motion_s")),
                "motion_s={bad}: {errs:?}"
            );
        }
        for bad in [f64::NAN, f64::NEG_INFINITY, -1.0] {
            let mut r = report_with(vec![sample(0, 0.0)], 7.0);
            r.profiler.io_wait_s = bad;
            let errs = r.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("profiler.io_wait_s")),
                "io_wait_s={bad}: {errs:?}"
            );
        }
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            let mut r = report_with(vec![sample(0, 0.0)], 7.0);
            r.profiler.segments = vec![
                ProfilerSegment {
                    line: 1,
                    label: "L1".to_string(),
                    t_s: 0.5,
                },
                ProfilerSegment {
                    line: 2,
                    label: "L2".to_string(),
                    t_s: bad,
                },
            ];
            let errs = r.validate().unwrap_err();
            assert!(
                errs.iter().any(|e| e.contains("profiler.segments[1].t_s")),
                "segment t_s={bad}: {errs:?}"
            );
        }
        let mut ok = report_with(vec![sample(0, 0.0)], 7.0);
        ok.profiler.segments = vec![ProfilerSegment {
            line: 1,
            label: "L1".to_string(),
            t_s: 0.0,
        }];
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn diff_rejects_invalid_tolerances_even_with_real_deviations() {
        let a = report_with(vec![sample(0, 0.0)], 10.0);
        let b = report_with(vec![sample(0, 0.5)], 11.0);
        let cases = [
            diff_tol(f64::NAN, 7.0),
            diff_tol(0.1, f64::NAN),
            diff_tol(-1.0, 7.0),
            diff_tol(0.1, -1.0),
            diff_tol(f64::INFINITY, 7.0),
            diff_tol(0.1, f64::INFINITY),
            diff_tol(f64::NEG_INFINITY, f64::NEG_INFINITY),
        ];
        for tol in cases {
            for r in [diff(&a, &b, tol), diff_aligned(&a, &b, tol)] {
                assert!(!r.is_clean(), "tol {tol:?} must not be clean");
                assert!(
                    r.violations.iter().any(|v| v.contains("tolerance")),
                    "tol {tol:?}: {:?}",
                    r.violations
                );
                assert!(r.max_joint_dev_deg.is_finite(), "tol {tol:?}");
                assert!(!r.max_joint_dev_deg.is_nan(), "tol {tol:?}");
                assert!(r.cycle_delta_pct.is_finite(), "tol {tol:?}");
                assert!(!r.cycle_delta_pct.is_nan(), "tol {tol:?}");
            }
        }
        // 0 是合法容差，不能被误拒。
        let same = diff(&a, &a, diff_tol(0.0, 0.0));
        assert!(same.is_clean(), "{:?}", same.violations);
    }

    #[test]
    fn diff_rejects_non_finite_samples() {
        let good = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut b = good.clone();
            b.samples[1].j_deg[3] = bad;
            for r in [
                diff(&good, &b, DiffTolerances::default()),
                diff(&b, &good, DiffTolerances::default()),
                diff_aligned(&good, &b, DiffTolerances::default()),
                diff_aligned(&b, &good, DiffTolerances::default()),
            ] {
                assert!(
                    !r.is_clean(),
                    "bad {bad} must not be clean: {:?}",
                    r.violations
                );
                assert!(
                    r.violations
                        .iter()
                        .any(|v| v.contains("non-finite") && v.contains("samples[1]")),
                    "bad {bad}: {:?}",
                    r.violations
                );
                assert!(r.max_joint_dev_deg.is_finite());
                assert!(!r.max_joint_dev_deg.is_nan());
            }
        }
        let mut ba = good.clone();
        let mut bb = good.clone();
        ba.samples[0].j_deg[0] = f64::NAN;
        bb.samples[0].j_deg[0] = f64::NAN;
        for r in [
            diff(&ba, &bb, DiffTolerances::default()),
            diff_aligned(&ba, &bb, DiffTolerances::default()),
        ] {
            assert!(!r.is_clean(), "{:?}", r.violations);
            assert!(r.violations.iter().any(|v| v.contains("non-finite")));
        }
    }

    #[test]
    fn diff_rejects_non_finite_profiler() {
        let good = report_with(vec![sample(0, 0.0), sample(100, 1.0)], 7.0);
        let mut a_inf = good.clone();
        a_inf.profiler.total_s = f64::INFINITY;
        let mut a_nan = good.clone();
        a_nan.profiler.total_s = f64::NAN;
        let mut b_inf = good.clone();
        b_inf.profiler.total_s = f64::INFINITY;
        let mut motion_nan = good.clone();
        motion_nan.profiler.motion_s = f64::NAN;
        let mut seg_nan = good.clone();
        seg_nan.profiler.segments = vec![ProfilerSegment {
            line: 1,
            label: "L1".to_string(),
            t_s: f64::NAN,
        }];
        for other in [&a_inf, &a_nan, &b_inf, &motion_nan, &seg_nan] {
            for r in [
                diff(&good, other, DiffTolerances::default()),
                diff_aligned(&good, other, DiffTolerances::default()),
            ] {
                assert!(
                    !r.is_clean(),
                    "non-finite profiler must not be clean: {:?}",
                    r.violations
                );
                assert!(
                    r.violations.iter().any(|v| v.contains("non-finite")),
                    "{:?}",
                    r.violations
                );
                assert!(r.cycle_delta_pct.is_finite());
                assert!(!r.cycle_delta_pct.is_nan());
                assert!(r.max_segment_delta_pct.is_finite());
            }
        }
        let mut zero_total = good.clone();
        zero_total.profiler.total_s = 0.0;
        for r in [
            diff(&good, &zero_total, DiffTolerances::default()),
            diff(&zero_total, &zero_total, DiffTolerances::default()),
            diff_aligned(&good, &zero_total, DiffTolerances::default()),
        ] {
            assert!(!r.is_clean(), "{:?}", r.violations);
        }
    }

    #[test]
    fn diff_aligned_rejects_non_strict_time_grid_without_false_green() {
        let a = report_with(
            vec![sample(0, 0.0), sample(500, 0.5), sample(1000, 1.0)],
            7.0,
        );
        // 重复 t_ms 且关节值相同：旧实现 binary_search 恰好命中同值点 ⇒ 假绿 CLEAN。
        let dup = report_with(
            vec![
                sample(0, 0.0),
                sample(500, 0.5),
                sample(500, 0.5),
                sample(1000, 1.0),
            ],
            7.0,
        );
        let r = diff_aligned(&a, &dup, DiffTolerances::default());
        assert!(
            !r.is_clean(),
            "duplicate t_ms must not be clean: {:?}",
            r.violations
        );
        assert!(
            r.violations
                .iter()
                .any(|v| v.contains("t_ms not strictly increasing")),
            "{:?}",
            r.violations
        );

        // 交换后时间倒退：任一侧坏栅格都必须明确 non-clean，不得进二分/减法。
        let bad = report_with(
            vec![sample(0, 0.0), sample(1000, 1.0), sample(500, 0.5)],
            7.0,
        );
        for r in [
            diff_aligned(&bad, &a, DiffTolerances::default()),
            diff_aligned(&a, &bad, DiffTolerances::default()),
            diff_aligned(&bad, &bad, DiffTolerances::default()),
        ] {
            assert!(
                !r.is_clean(),
                "unsorted grid must not be clean: {:?}",
                r.violations
            );
            assert!(
                r.violations
                    .iter()
                    .any(|v| v.contains("t_ms not strictly increasing")),
                "{:?}",
                r.violations
            );
        }
    }

    #[test]
    fn rebase_to_onset_on_unsorted_samples_does_not_panic_or_underflow() {
        // 旧实现按 onset_idx=1 取 onset_t=1000，随后对 t_ms=500 做 500-1000 ⇒ panic。
        let bad = report_with(
            vec![sample(0, 0.0), sample(1000, 5.0), sample(500, 10.0)],
            7.0,
        );
        let r = rebase_to_onset(&bad, 0.5);
        let times: Vec<u64> = r.samples.iter().map(|s| s.t_ms).collect();
        assert_eq!(times, vec![0, 1000, 500], "坏栅格应原样返回，不下溢不重基");
        let d = diff_aligned(&r, &r, DiffTolerances::default());
        assert!(!d.is_clean(), "{:?}", d.violations);
        assert!(
            d.violations
                .iter()
                .any(|v| v.contains("t_ms not strictly increasing")),
            "{:?}",
            d.violations
        );
    }

    #[test]
    fn refine_with_midpoints_handles_huge_and_unsorted_timestamps_without_panic() {
        // 超大 t_ms：a+b 会 u64 溢出（旧实现 panic）。严格递增且差 2 时中点仍可表示。
        let huge = report_with(vec![sample(u64::MAX - 2, 0.0), sample(u64::MAX, 1.0)], 7.0);
        assert!(huge.validate().is_ok(), "严格递增的极大 t_ms 通过 validate");
        let r = refine_with_midpoints(&huge);
        let times: Vec<u64> = r.samples.iter().map(|s| s.t_ms).collect();
        assert_eq!(
            times,
            vec![u64::MAX - 2, u64::MAX - 1, u64::MAX],
            "中点必须精确且不得溢出"
        );
        assert!(diff_aligned(&r, &r, DiffTolerances::default()).is_clean());

        // 差 1 的相邻采样放不下整数中点：保持结点不变。
        let adjacent = report_with(vec![sample(u64::MAX - 1, 0.0), sample(u64::MAX, 1.0)], 7.0);
        let r = refine_with_midpoints(&adjacent);
        let times: Vec<u64> = r.samples.iter().map(|s| s.t_ms).collect();
        assert_eq!(times, vec![u64::MAX - 1, u64::MAX]);

        // 非递增栅格：旧实现 `b-a` 下溢 panic；新实现跳过坏中点并保留端点。
        let unsorted = report_with(
            vec![sample(0, 0.0), sample(1000, 1.0), sample(500, 2.0)],
            7.0,
        );
        let r = refine_with_midpoints(&unsorted);
        let times: Vec<u64> = r.samples.iter().map(|s| s.t_ms).collect();
        assert_eq!(times, vec![0, 500, 1000, 500], "坏对跳中点但端点保留");
    }
}
