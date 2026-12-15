//! `rgx c2 report`：**G2.2 可达性对拍的结果归集器**（协议 `docs/c2-reach-protocol.md` v1.0 §3）。
//!
//! 它做三件事（全是协议里写死的口径，**不许另作解释**）：
//!
//! 1. **逐点三态映射**（§3.0.3 的 9 格矩阵）：把「rgx 四态」×「RG `CHECK_EPOS` 有没有答」
//!    映射成 `match`（`AGREE`/`FP`/`FN`/`EXCLUDED`）+ `tri_state`（`HIT`/`MISS`/`NO_INFO`）。
//!    ⇒ **`EXCLUDED` 必须带 `excluded_reason`**；**「控制器没答」永远不是「不可达」**。
//! 2. **不一致点归因**（§3.2）：每条 `FP`/`FN` 必须落在**四类之一**
//!    （`sample_side` / `model_side` / `boundary_tolerance` / `rg_side_anomaly`），
//!    **禁止「其他/未知」兜底** ⇒ 没归因 = 报告 INVALID。
//!    `boundary_tolerance` 还要过**硬数值门**（贴边量），否则不许归这一类。
//! 3. **过门裁定**（§3.1 的五条）：随机可比面 ≥100 点、**零排除红线**、前提同源、
//!    `agreement_random_pct ≥ 98%` **且** `extreme` 桶 FP=0 **且** 随机桶含非空不可达点、
//!    不一致项 100% 已归因。
//!
//! 另含 §1.4C/D 的**覆盖自检**（`random` 桶解算出的 J 组合分布 + 姿态覆盖）⇒ 不足即 INVALID。

use std::collections::BTreeMap;
use std::process::ExitCode;

/// rgx 侧四态（与 `rgx reach --json` 的 `verdict` 字符串一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RgxVerdict {
    /// `reachable`：有解。
    Reachable,
    /// `outside_limits`：位姿够得着，但解都超限位 ⇒ 不可达。
    OutsideLimits,
    /// `unreachable`：几何/收敛拒收（残差有限）⇒ 不可达。
    Unreachable,
    /// `fk_error`：模型 FK 失败 ⇒ **不是不可达**（无信息）。
    FkError,
}

impl RgxVerdict {
    /// 解析 `verdict` 字符串（**只认代码实际值**，协议 §2.1）。
    pub fn parse(s: &str) -> Option<RgxVerdict> {
        match s {
            "reachable" => Some(RgxVerdict::Reachable),
            "outside_limits" => Some(RgxVerdict::OutsideLimits),
            "unreachable" => Some(RgxVerdict::Unreachable),
            "fk_error" => Some(RgxVerdict::FkError),
            _ => None,
        }
    }

    /// 是否「不可达」（`outside_limits` / `unreachable`）。
    pub fn is_unreachable(self) -> bool {
        matches!(self, RgxVerdict::OutsideLimits | RgxVerdict::Unreachable)
    }

    /// 字符串（写进报告）。
    pub fn as_str(self) -> &'static str {
        match self {
            RgxVerdict::Reachable => "reachable",
            RgxVerdict::OutsideLimits => "outside_limits",
            RgxVerdict::Unreachable => "unreachable",
            RgxVerdict::FkError => "fk_error",
        }
    }
}

/// 逐点结论（`match` 四值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    /// 两侧一致。
    Agree,
    /// RG 不可达 ∧ rgx 可达（假可达，高危）。
    Fp,
    /// RG 可达 ∧ rgx 不可达（误拒）。
    Fn,
    /// 无信息（任一侧没答 / 模型前提不成立）。
    Excluded,
}

impl MatchKind {
    /// 字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            MatchKind::Agree => "AGREE",
            MatchKind::Fp => "FP",
            MatchKind::Fn => "FN",
            MatchKind::Excluded => "EXCLUDED",
        }
    }
}

/// 逐点三态（协议 §3.0.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriState {
    /// 命中（两侧结论一致）。
    Hit,
    /// 未命中（两侧结论相反）。
    Miss,
    /// 无信息（没得到有效判定）。
    NoInfo,
}

impl TriState {
    /// 字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            TriState::Hit => "HIT",
            TriState::Miss => "MISS",
            TriState::NoInfo => "NO_INFO",
        }
    }
}

/// 归因类别（协议 §3.2，**四类，没有兜底**）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    /// 样本/口径侧差异。
    SampleSide,
    /// 模型/限位侧差异（rgx 的真实缺口）。
    ModelSide,
    /// 边界容差差异（两边都对，贴边阈值不同）。
    BoundaryTolerance,
    /// RG 探针/环境异常（整批作废重跑，不作单点豁免）。
    RgSideAnomaly,
}

impl Category {
    /// 解析归因字符串。
    pub fn parse(s: &str) -> Option<Category> {
        match s {
            "sample_side" => Some(Category::SampleSide),
            "model_side" => Some(Category::ModelSide),
            "boundary_tolerance" => Some(Category::BoundaryTolerance),
            "rg_side_anomaly" => Some(Category::RgSideAnomaly),
            _ => None,
        }
    }

    /// 字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Category::SampleSide => "sample_side",
            Category::ModelSide => "model_side",
            Category::BoundaryTolerance => "boundary_tolerance",
            Category::RgSideAnomaly => "rg_side_anomaly",
        }
    }
}

/// 无信息原因（协议 §3.0.2 铁律 2 的枚举）。
pub const EXCLUDED_REASONS: [&str; 6] = [
    "rg_fk_error",
    "rg_no_status",
    "rg_probe_not_executed",
    "rg_output_missing",
    "rg_read_failed",
    "rg_status_parse_failed",
];

/// 归因输入（每条不一致点一份）。
#[derive(Debug, Clone, PartialEq)]
pub struct Attribution {
    /// 归因类别。
    pub category: Category,
    /// 可核验的证据描述（**不许空**）。
    pub evidence: String,
    /// rgx 侧最好残差（mm / deg），用于 `boundary_tolerance` 的硬数值门。
    pub best_pos_mm: Option<f64>,
    /// rgx 侧最好姿态残差（deg）。
    pub best_ori_deg: Option<f64>,
    /// rgx 侧解的关节角（用于「贴限位 ≤0.5°」「|J5| < 1°」的硬数值门）。
    pub joints_deg: Option<Vec<f64>>,
}

/// 单轴限位（`boundary_tolerance` 的硬数值门要用）。
#[derive(Debug, Clone, PartialEq)]
pub struct AxisLimits {
    /// 每轴 `[lo, hi]`。
    pub joints: [[f64; 2]; 6],
}

/// 快照四元组（协议 §4.3）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    /// RG 版本。
    pub rg_version: String,
    /// 工位名。
    pub workcell: String,
    /// 机型。
    pub robot_model: String,
    /// rgx 提交。
    pub rgx_commit: String,
    /// 模型是否已校准。
    pub rgx_calibrated: bool,
    /// 是否用了同源限位表。
    pub limits_applied: bool,
    /// 限位表出处。
    pub limits_source: String,
    /// 耦合限位是否已接入。
    pub couplings_applied: bool,
    /// `uframe` 六元组。
    pub uframe: [f64; 6],
    /// `utool` 六元组。
    pub utool: [f64; 6],
    /// RG 侧构型口径（`any_standard_config` / `fixed_config`）。
    pub rg_config_mode: String,
}

/// 一个点的输入（rgx 侧）。
#[derive(Debug, Clone, PartialEq)]
pub struct RgxPoint {
    /// 点 id。
    pub id: String,
    /// 所属桶。
    pub bucket: String,
    /// 四态结论。
    pub verdict: RgxVerdict,
    /// 解的关节角（可达时）。
    pub joints_deg: Option<Vec<f64>>,
    /// 最好残差（mm / deg）。
    pub best_pos_mm: Option<f64>,
    /// 最好姿态残差（deg）。
    pub best_ori_deg: Option<f64>,
}

/// 一个点的输入（RG 侧）。
#[derive(Debug, Clone, PartialEq)]
pub struct RgPoint {
    /// 点 id。
    pub id: String,
    /// `CHECK_EPOS` 的状态码（`None` = **没答**）。
    pub status: Option<i64>,
    /// 没答时的原因（`status == None` 时**必填**）。
    pub no_status_reason: Option<String>,
}

/// 逐点结论（报告的一行）。
#[derive(Debug, Clone, PartialEq)]
pub struct PointOutcome {
    /// 点 id。
    pub id: String,
    /// 所属桶。
    pub bucket: String,
    /// `match` 四值。
    pub match_kind: MatchKind,
    /// 三态。
    pub tri_state: TriState,
    /// 无信息原因（`EXCLUDED` 时必填）。
    pub excluded_reason: Option<String>,
    /// RG 状态码。
    pub rg_status: Option<i64>,
    /// rgx 结论字符串。
    pub rgx_verdict: String,
    /// 归因（仅不一致点）。
    pub category: Option<Category>,
}

/// 汇总。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Summary {
    /// 总点数。
    pub total: usize,
    /// 可比点数（`!= EXCLUDED`）。
    pub comparable: usize,
    /// 无信息点数。
    pub excluded: usize,
    /// 随机桶可比点数。
    pub random_comparable: usize,
    /// 随机桶一致点数。
    pub random_agree: usize,
    /// 主一致率（%）。
    pub agreement_random_pct: f64,
    /// 全批一致率（%）。
    pub agreement_all_pct: f64,
    /// 保守一致率（%）。
    pub conservative_all_pct: f64,
    /// 极端桶真阴性召回率（%）。
    pub extreme_tn_recall_pct: f64,
    /// 全批混淆矩阵 `tp/tn/fp/fn`。
    pub confusion_all: [usize; 4],
    /// 随机桶混淆矩阵。
    pub confusion_random: [usize; 4],
    /// 归因分桶计数。
    pub mismatch_breakdown: BTreeMap<String, usize>,
    /// 过门与否。
    pub gate_g22_pass: bool,
    /// 过门失败原因。
    pub gate_fail_reasons: Vec<String>,
    /// 覆盖自检（§1.4C/D）。
    pub coverage_ok: bool,
    pub coverage_notes: Vec<String>,
}

/// 报告。
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// 快照四元组。
    pub snapshot: Snapshot,
    /// 逐点结论。
    pub points: Vec<PointOutcome>,
    /// 汇总。
    pub summary: Summary,
}

/// 输入（归集器的全部原料）。
#[derive(Debug, Clone, PartialEq)]
pub struct RunInputs {
    /// 快照。
    pub snapshot: Snapshot,
    /// rgx 侧结果。
    pub rgx: Vec<RgxPoint>,
    /// RG 侧结果。
    pub rg: Vec<RgPoint>,
    /// 归因。
    pub attributions: BTreeMap<String, Attribution>,
    /// 单轴限位（`boundary_tolerance` 硬数值门）。
    pub limits: Option<AxisLimits>,
}

/// §3.0.3 的 9 格矩阵：逐点映射。
///
/// 返回 `(match, tri_state, excluded_reason)`。
pub fn classify(
    verdict: RgxVerdict,
    status: Option<i64>,
    no_status_reason: Option<&str>,
) -> (MatchKind, TriState, Option<String>) {
    // ① rgx 侧 `fk_error` ⇒ 永远无信息（模型前提不成立，不是不可达）。
    if verdict == RgxVerdict::FkError {
        return (
            MatchKind::Excluded,
            TriState::NoInfo,
            Some("rg_fk_error".to_string()),
        );
    }
    // ② RG 侧没答 ⇒ 无信息（**不是不可达**）。
    let Some(code) = status else {
        let reason = no_status_reason
            .filter(|r| EXCLUDED_REASONS.iter().any(|x| x == r))
            .unwrap_or("rg_no_status")
            .to_string();
        return (MatchKind::Excluded, TriState::NoInfo, Some(reason));
    };
    // ③ 两侧都有有效结论 ⇒ 比一致/不一致。
    let rg_reachable = code == 0;
    match (verdict.is_unreachable(), rg_reachable) {
        (false, true) => (MatchKind::Agree, TriState::Hit, None), // 都可达
        (true, false) => (MatchKind::Agree, TriState::Hit, None), // 都不可达
        (false, false) => (MatchKind::Fp, TriState::Miss, None),  // rgx 说可达、RG 说不可达
        (true, true) => (MatchKind::Fn, TriState::Miss, None),    // rgx 说不可达、RG 说可达
    }
}

/// `boundary_tolerance` 的**硬数值门**（协议 §3.2）：三条至少满足一条。
///
/// ① rgx 最好解 `best_pos_mm < 2.0` 且 `best_ori_deg < 0.5`；
/// ② `|J5| < 1.0°`（腕部近奇异）；
/// ③ 最好解的某个轴**距限位 < 0.5°`（需要限位表）。
pub fn boundary_gate_ok(attribution: &Attribution, limits: Option<&AxisLimits>) -> bool {
    if let (Some(p), Some(o)) = (attribution.best_pos_mm, attribution.best_ori_deg)
        && p < 2.0
        && o < 0.5
    {
        return true;
    }
    if let Some(joints) = &attribution.joints_deg
        && joints.len() == 6
        && joints[4].abs() < 1.0
    {
        return true;
    }
    if let (Some(joints), Some(lim)) = (&attribution.joints_deg, limits)
        && joints.len() == 6
    {
        for (i, j) in joints.iter().enumerate() {
            let [lo, hi] = lim.joints[i];
            if (j - lo).abs() < 0.5 || (j - hi).abs() < 0.5 {
                return true;
            }
        }
    }
    false
}

/// 归因校验：不通过 ⇒ 返回原因（**没有兜底类别**）。
pub fn validate_attribution(
    attribution: Option<&Attribution>,
    limits: Option<&AxisLimits>,
) -> Result<(), String> {
    let Some(attr) = attribution else {
        return Err("不一致点缺归因（协议 §3.2：四类之一，禁止「其他/未知」兜底）".into());
    };
    if attr.evidence.trim().is_empty() {
        return Err("不一致点缺可核验证据（evidence 不能为空）".into());
    }
    if attr.category == Category::BoundaryTolerance && !boundary_gate_ok(attr, limits) {
        return Err(
            "boundary_tolerance 归因未过硬数值门（协议 §3.2：best_pos<2.0mm 且 best_ori<0.5°、\
             或 |J5|<1°、或某轴距限位<0.5°，至少一条）"
                .into(),
        );
    }
    Ok(())
}

/// §1.4C/D 的覆盖自检：`random` 桶解算出的 J 组合分布 + 姿态覆盖。
pub fn check_coverage(
    rgx: &[RgxPoint],
    dataset_poses: &BTreeMap<String, [f64; 6]>,
) -> (bool, Vec<String>) {
    let mut notes: Vec<String> = Vec::new();
    let mut ok = true;
    let random: Vec<&RgxPoint> = rgx
        .iter()
        .filter(|p| p.bucket == "random" && p.verdict == RgxVerdict::Reachable)
        .collect();
    if random.is_empty() {
        notes.push("random 桶没有可解点 ⇒ J 组合覆盖无法评估".into());
        return (false, notes);
    }
    // J1 覆盖 ≥80% 的 [-180,180] 区间（按 10° 分箱，36 箱，命中 ≥29 箱）
    let mut j1_bins = [false; 36];
    let mut j2_neg = 0usize;
    let mut j2_pos = 0usize;
    let mut j5_near = 0usize;
    let mut j5_far = 0usize;
    for p in &random {
        let Some(joints) = &p.joints_deg else {
            continue;
        };
        if joints.len() != 6 {
            continue;
        }
        let j1 = joints[0].rem_euclid(360.0);
        // 全圆 36 箱（[-180,180] 每 10° 一箱）：rem_euclid 把负角映到 [180,360]，
        // 若不限 <=180 就能覆盖整个圆（旧实现写 `if j1 <= 180.0` 把半球丢掉，
        // 导致最多 19/36 箱、≥80% 永远过不了）。
        let bin = ((j1 / 10.0) as usize).min(35);
        j1_bins[bin] = true;
        if joints[1] < 0.0 {
            j2_neg += 1;
        } else {
            j2_pos += 1;
        }
        if joints[4].abs() <= 10.0 {
            j5_near += 1;
        }
        if joints[4].abs() >= 60.0 {
            j5_far += 1;
        }
    }
    let j1_hits = j1_bins.iter().filter(|b| **b).count();
    let n = random.len();
    if (j1_hits as f64) / 36.0 < 0.80 {
        ok = false;
        notes.push(format!(
            "J1 覆盖不足：命中 {j1_hits}/36 个 10° 箱（需 ≥80%）"
        ));
    }
    let j2_neg_pct = j2_neg as f64 / n as f64;
    let j2_pos_pct = j2_pos as f64 / n as f64;
    if j2_neg_pct < 0.15 || j2_pos_pct < 0.15 {
        ok = false;
        notes.push(format!(
            "J2 正负覆盖不足：负 {:.1}% / 正 {:.1}%（各需 ≥15%）",
            j2_neg_pct * 100.0,
            j2_pos_pct * 100.0
        ));
    }
    if j5_near == 0 {
        ok = false;
        notes.push("random 桶缺 |J5| ≤ 10° 的点（腕部近零区）".into());
    }
    if j5_far == 0 {
        ok = false;
        notes.push("random 桶缺 |J5| ≥ 60° 的点".into());
    }
    // §1.4D：姿态覆盖统计（|P| > 80°、|R| > 135°、W 四象限）
    let mut p_high = 0usize;
    let mut r_high = 0usize;
    let mut quad = [false; 4];
    for p in &random {
        let Some(pose) = dataset_poses.get(&p.id) else {
            continue;
        };
        if pose[4].abs() > 80.0 {
            p_high += 1;
        }
        if pose[5].abs() > 135.0 {
            r_high += 1;
        }
        let w = pose[3].rem_euclid(360.0);
        let idx = if w < 90.0 {
            0
        } else if w < 180.0 {
            1
        } else if w < 270.0 {
            2
        } else {
            3
        };
        quad[idx] = true;
    }
    if p_high == 0 {
        ok = false;
        notes.push("姿态覆盖不足：缺 |P| > 80° 的点（万向锁近邻）".into());
    }
    if r_high == 0 {
        ok = false;
        notes.push("姿态覆盖不足：缺 |R| > 135° 的点（大切姿态）".into());
    }
    if quad.iter().filter(|b| **b).count() < 4 {
        ok = false;
        notes.push("姿态覆盖不足：W 未覆盖四个象限".into());
    }
    (ok, notes)
}

/// 归集：逐点映射 + 归因校验 + 汇总 + 过门裁定。
pub fn build_report(inputs: &RunInputs) -> Report {
    let mut points: Vec<PointOutcome> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    let rg_by_id: BTreeMap<&str, &RgPoint> = inputs.rg.iter().map(|p| (p.id.as_str(), p)).collect();

    for p in &inputs.rgx {
        let rg_point = rg_by_id.get(p.id.as_str()).copied();
        if rg_point.is_none() {
            conflicts.push(format!("RG 侧没有点 {}（漏采 ⇒ 整批作废）", p.id));
        }
        let (match_kind, tri_state, excluded_reason) = match rg_point {
            Some(rp) => classify(p.verdict, rp.status, rp.no_status_reason.as_deref()),
            None => (
                MatchKind::Excluded,
                TriState::NoInfo,
                Some("rg_output_missing".to_string()),
            ),
        };
        let mut category: Option<Category> = None;
        if matches!(match_kind, MatchKind::Fp | MatchKind::Fn) {
            match validate_attribution(inputs.attributions.get(&p.id), inputs.limits.as_ref()) {
                Ok(()) => category = inputs.attributions.get(&p.id).map(|a| a.category),
                Err(e) => conflicts.push(format!("点 {}：{e}", p.id)),
            }
        }
        points.push(PointOutcome {
            id: p.id.clone(),
            bucket: p.bucket.clone(),
            match_kind,
            tri_state,
            excluded_reason,
            rg_status: rg_point.and_then(|rp| rp.status),
            rgx_verdict: p.verdict.as_str().to_string(),
            category,
        });
    }
    points.sort_by(|a, b| a.id.cmp(&b.id));

    // ── 混淆矩阵与三式一致率（协议 §3.1 的字面定义）
    let mut conf_all = [0usize; 4]; // tp, tn, fp, fn
    let mut conf_random = [0usize; 4];
    let mut random_agree = 0usize;
    let mut random_comparable = 0usize;
    let mut excluded = 0usize;
    let mut breakdown: BTreeMap<String, usize> = BTreeMap::new();
    for c in [
        "sample_side",
        "model_side",
        "boundary_tolerance",
        "rg_side_anomaly",
    ] {
        breakdown.insert(c.to_string(), 0);
    }
    for p in &points {
        let idx = match p.match_kind {
            MatchKind::Agree => {
                // 还要区分都可达/都不可达（混淆矩阵），用 RG 状态判。
                if p.rg_status == Some(0) { 0 } else { 1 }
            }
            MatchKind::Fp => 2,
            MatchKind::Fn => 3,
            MatchKind::Excluded => {
                excluded += 1;
                continue;
            }
        };
        conf_all[idx] += 1;
        if p.bucket == "random" {
            conf_random[idx] += 1;
            random_comparable += 1;
            if p.match_kind == MatchKind::Agree {
                random_agree += 1;
            }
        }
        if let Some(cat) = p.category {
            *breakdown.entry(cat.as_str().to_string()).or_insert(0) += 1;
        }
    }
    let comparable = points.len() - excluded;
    let total = points.len();
    let agree_all = conf_all[0] + conf_all[1];
    let agreement_random_pct = if random_comparable == 0 {
        0.0
    } else {
        random_agree as f64 / random_comparable as f64 * 100.0
    };
    let agreement_all_pct = if comparable == 0 {
        0.0
    } else {
        agree_all as f64 / comparable as f64 * 100.0
    };
    let conservative_all_pct = if total == 0 {
        0.0
    } else {
        agree_all as f64 / total as f64 * 100.0
    };
    let extreme_total = points.iter().filter(|p| p.bucket == "extreme").count();
    let extreme_tn = points
        .iter()
        .filter(|p| {
            p.bucket == "extreme" && p.match_kind == MatchKind::Agree && p.rg_status != Some(0)
        })
        .count();
    let extreme_tn_recall_pct = if extreme_total == 0 {
        0.0
    } else {
        extreme_tn as f64 / extreme_total as f64 * 100.0
    };

    // ── 过门五条（协议 §3.1）
    let mut fail_reasons: Vec<String> = Vec::new();
    if random_comparable < 100 {
        fail_reasons.push(format!(
            "随机桶可比面 {random_comparable} < 100（协议 §3.1 条件 1）"
        ));
    }
    if excluded > 0 {
        fail_reasons.push(format!(
            "零排除红线：{excluded} 个无信息点（协议 §3.1 条件 2）⇒ 整批 INVALID"
        ));
    }
    if !inputs.snapshot.limits_applied {
        fail_reasons.push("前提不一致：limits_applied == false（协议 §3.1 条件 3）".into());
    }
    if agreement_random_pct < 98.0 {
        fail_reasons.push(format!(
            "主一致率 {agreement_random_pct:.2}% < 98%（协议 §3.1 条件 4）"
        ));
    }
    let extreme_fp = points
        .iter()
        .filter(|p| p.bucket == "extreme" && p.match_kind == MatchKind::Fp)
        .count();
    if extreme_fp > 0 {
        fail_reasons.push(format!(
            "极端桶假可达 {extreme_fp} 个（须为 0，协议 §3.1 条件 4 的负对照）"
        ));
    }
    let random_unreachable = conf_random[1] + conf_random[2];
    if random_unreachable == 0 {
        fail_reasons.push("随机桶没有不可达点（恒真风险，协议 §3.1 条件 4）".into());
    }
    let unclassified = points
        .iter()
        .filter(|p| matches!(p.match_kind, MatchKind::Fp | MatchKind::Fn) && p.category.is_none())
        .count();
    if unclassified > 0 {
        fail_reasons.push(format!(
            "{unclassified} 条不一致点未归因（协议 §3.1 条件 5：禁止「其他/未知」兜底）"
        ));
    }
    fail_reasons.extend(conflicts.iter().cloned());

    let summary = Summary {
        total,
        comparable,
        excluded,
        random_comparable,
        random_agree,
        agreement_random_pct,
        agreement_all_pct,
        conservative_all_pct,
        extreme_tn_recall_pct,
        confusion_all: conf_all,
        confusion_random: conf_random,
        mismatch_breakdown: breakdown,
        gate_g22_pass: fail_reasons.is_empty(),
        gate_fail_reasons: fail_reasons,
        coverage_ok: true,
        coverage_notes: Vec::new(),
    };
    Report {
        snapshot: inputs.snapshot.clone(),
        points,
        summary,
    }
}

/// 报告 JSON（协议 §5.1 的 `rgx-c2-reach-report/v0.1`）。
pub fn report_json(report: &Report) -> serde_json::Value {
    let s = &report.summary;
    serde_json::json!({
        "schema_version": "rgx-c2-reach-report/v0.1",
        "snapshot": {
            "rg_version": report.snapshot.rg_version,
            "workcell": report.snapshot.workcell,
            "robot_model": report.snapshot.robot_model,
            "rgx_commit": report.snapshot.rgx_commit,
            "rgx_calibrated": report.snapshot.rgx_calibrated,
            "limits_applied": report.snapshot.limits_applied,
            "limits_source": report.snapshot.limits_source,
            "couplings_applied": report.snapshot.couplings_applied,
            "uframe": report.snapshot.uframe,
            "utool": report.snapshot.utool,
            "rg_config_mode": report.snapshot.rg_config_mode,
        },
        "summary": {
            "total": s.total,
            "comparable": s.comparable,
            "excluded": s.excluded,
            "random_comparable": s.random_comparable,
            "random_agree": s.random_agree,
            "agreement_random_pct": round3(s.agreement_random_pct),
            "agreement_all_pct": round3(s.agreement_all_pct),
            "conservative_all_pct": round3(s.conservative_all_pct),
            "extreme_tn_recall_pct": round3(s.extreme_tn_recall_pct),
            "confusion_all": {"tp": s.confusion_all[0], "tn": s.confusion_all[1],
                              "fp": s.confusion_all[2], "fn": s.confusion_all[3]},
            "confusion_random": {"tp": s.confusion_random[0], "tn": s.confusion_random[1],
                                 "fp": s.confusion_random[2], "fn": s.confusion_random[3]},
            "mismatch_breakdown": s.mismatch_breakdown,
            "coverage_ok": s.coverage_ok,
            "coverage_notes": s.coverage_notes,
            "gate_g22_pass": s.gate_g22_pass,
            "gate_fail_reasons": s.gate_fail_reasons,
        },
        "points": report.points.iter().map(|p| {
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), serde_json::Value::String(p.id.clone()));
            obj.insert("bucket".into(), serde_json::Value::String(p.bucket.clone()));
            obj.insert("match".into(), serde_json::Value::String(p.match_kind.as_str().into()));
            obj.insert("tri_state".into(), serde_json::Value::String(p.tri_state.as_str().into()));
            if let Some(r) = &p.excluded_reason {
                obj.insert("excluded_reason".into(), serde_json::Value::String(r.clone()));
            }
            if let Some(c) = p.rg_status {
                obj.insert("rg_status".into(), serde_json::Value::from(c));
            }
            obj.insert("rgx_verdict".into(), serde_json::Value::String(p.rgx_verdict.clone()));
            if let Some(cat) = p.category {
                obj.insert("category".into(), serde_json::Value::String(cat.as_str().into()));
            }
            serde_json::Value::Object(obj)
        }).collect::<Vec<_>>(),
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

// ───────────────────────────────────────────────────────────── CLI

/// `rgx c2 report --rgx <rgx.json> --rg <rg.json> [--attrib <attrib.json>] [--limits <limits.json>] --out <report.json>`
pub fn run(args: &[&str]) -> ExitCode {
    let mut rgx_path: Option<&str> = None;
    let mut rg_path: Option<&str> = None;
    let mut attrib_path: Option<&str> = None;
    let mut limits_path: Option<&str> = None;
    let mut out_path: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        let need = |i: usize| -> Option<&str> { args.get(i).copied() };
        match args[i] {
            "--rgx" => {
                i += 1;
                match need(i) {
                    Some(v) => rgx_path = Some(v),
                    None => {
                        eprintln!("--rgx needs a path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--rg" => {
                i += 1;
                match need(i) {
                    Some(v) => rg_path = Some(v),
                    None => {
                        eprintln!("--rg needs a path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--attrib" => {
                i += 1;
                match need(i) {
                    Some(v) => attrib_path = Some(v),
                    None => {
                        eprintln!("--attrib needs a path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--limits" => {
                i += 1;
                match need(i) {
                    Some(v) => limits_path = Some(v),
                    None => {
                        eprintln!("--limits needs a path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--out" => {
                i += 1;
                match need(i) {
                    Some(v) => out_path = Some(v),
                    None => {
                        eprintln!("--out needs a path");
                        return ExitCode::from(3);
                    }
                }
            }
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx c2 report --rgx <rgx.json> --rg <rg.json> [--attrib <attrib.json>] [--limits <limits.json>] --out <report.json>"
                );
                return ExitCode::from(3);
            }
        }
        i += 1;
    }
    let (Some(rgx_path), Some(rg_path), Some(out_path)) = (rgx_path, rg_path, out_path) else {
        eprintln!(
            "usage: rgx c2 report --rgx <rgx.json> --rg <rg.json> [--attrib <attrib.json>] [--limits <limits.json>] --out <report.json>"
        );
        return ExitCode::from(3);
    };
    let rgx_doc = match read_json(rgx_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let rg_doc = match read_json(rg_path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let rgx_points = match parse_rgx_points(&rgx_doc) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let rg_points = match parse_rg_points(&rg_doc) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let attributions = match parse_attributions(attrib_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(3);
        }
    };
    let limits = match limits_path {
        Some(p) => match parse_limits(p) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(3);
            }
        },
        None => None,
    };
    let snapshot = parse_snapshot(&rgx_doc);
    let mut inputs = RunInputs {
        snapshot,
        rgx: rgx_points,
        rg: rg_points,
        attributions,
        limits,
    };
    let mut report = build_report(&inputs);
    // 覆盖自检（§1.4C/D）：需要点集里的姿态 ⇒ 若输入带了 poses 字段就用它
    let poses = parse_dataset_poses(&rgx_doc);
    let (cov_ok, cov_notes) = check_coverage(&inputs.rgx, &poses);
    report.summary.coverage_ok = cov_ok;
    report.summary.coverage_notes = cov_notes;
    if !cov_ok {
        report.summary.gate_g22_pass = false;
        report
            .summary
            .gate_fail_reasons
            .push("覆盖自检不通过（协议 §1.4C/D）".into());
    }
    inputs.limits = None; // 保持借用结束
    let doc = report_json(&report);
    let text =
        serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
    if let Err(e) = std::fs::write(out_path, format!("{text}\n")) {
        eprintln!("FAIL 写 {out_path} 失败：{e}");
        return ExitCode::from(3);
    }
    let s = &report.summary;
    println!(
        "C2 report: gate_g22_pass={} random={:.2}% ({} / {}) 全批={:.2}% 保守={:.2}% excluded={} → {}",
        s.gate_g22_pass,
        s.agreement_random_pct,
        s.random_agree,
        s.random_comparable,
        s.agreement_all_pct,
        s.conservative_all_pct,
        s.excluded,
        out_path
    );
    for r in &s.gate_fail_reasons {
        println!("  gate-fail: {r}");
    }
    if s.gate_g22_pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn read_json(path: &str) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("INVALID {path}: {e}"))
}

fn parse_rgx_points(doc: &serde_json::Value) -> Result<Vec<RgxPoint>, String> {
    let arr = doc
        .get("points")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "rgx 侧 JSON 缺 points 数组".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "rgx 侧有点缺 id".to_string())?
            .to_string();
        let bucket = item
            .get("bucket")
            .and_then(|v| v.as_str())
            .unwrap_or("random")
            .to_string();
        let verdict_str = item
            .get("verdict")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("rgx 侧点 {id} 缺 verdict"))?;
        let verdict = RgxVerdict::parse(verdict_str)
            .ok_or_else(|| format!("rgx 侧点 {id} 的 verdict 未知：{verdict_str}"))?;
        let joints_deg = item
            .get("joints_deg")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<f64>>());
        out.push(RgxPoint {
            id,
            bucket,
            verdict,
            joints_deg,
            best_pos_mm: item.get("best_pos_mm").and_then(|v| v.as_f64()),
            best_ori_deg: item.get("best_ori_deg").and_then(|v| v.as_f64()),
        });
    }
    Ok(out)
}

fn parse_rg_points(doc: &serde_json::Value) -> Result<Vec<RgPoint>, String> {
    let arr = doc
        .get("points")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "RG 侧 JSON 缺 points 数组".to_string())?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let id = item
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "RG 侧有点缺 id".to_string())?
            .to_string();
        let status = item.get("status").and_then(|v| v.as_i64());
        let reason = item
            .get("no_status_reason")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if status.is_none() {
            let Some(reason) = reason.as_deref() else {
                return Err(format!(
                    "RG 侧点 {id} 没有 status ⇒ 必须给 no_status_reason（协议 §3.0.2 铁律 2）"
                ));
            };
            if !EXCLUDED_REASONS.contains(&reason) {
                return Err(format!(
                    "RG 侧点 {id} 的 no_status_reason 未知：{reason}（允许：{EXCLUDED_REASONS:?}）"
                ));
            }
        }
        out.push(RgPoint {
            id,
            status,
            no_status_reason: reason,
        });
    }
    Ok(out)
}

fn parse_attributions(path: Option<&str>) -> Result<BTreeMap<String, Attribution>, String> {
    let Some(path) = path else {
        return Ok(BTreeMap::new());
    };
    let doc = read_json(path)?;
    let obj = doc
        .get("attributions")
        .and_then(|v| v.as_object())
        .ok_or_else(|| format!("{path} 缺 attributions 对象"))?;
    let mut out = BTreeMap::new();
    for (id, item) in obj {
        let cat_str = item
            .get("category")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("{path}: 归因 {id} 缺 category"))?;
        let category = Category::parse(cat_str).ok_or_else(|| {
            format!(
                "{path}: 归因 {id} 的 category 未知：{cat_str}（协议 §3.2 只允许四类，**没有兜底**）"
            )
        })?;
        let evidence = item
            .get("evidence")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.insert(
            id.clone(),
            Attribution {
                category,
                evidence,
                best_pos_mm: item.get("best_pos_mm").and_then(|v| v.as_f64()),
                best_ori_deg: item.get("best_ori_deg").and_then(|v| v.as_f64()),
                joints_deg: item
                    .get("joints_deg")
                    .and_then(|v| v.as_array())
                    .map(|a| a.iter().filter_map(|x| x.as_f64()).collect::<Vec<f64>>()),
            },
        );
    }
    Ok(out)
}

fn parse_limits(path: &str) -> Result<AxisLimits, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let table = rgx_kin::limits::LimitTable::from_json(&text)
        .map_err(|e| format!("INVALID {path}: {e}"))?;
    let model = table.model_names().first().cloned().unwrap_or_default();
    let limits = table.get(model).map_err(|e| format!("{path}: {e}"))?;
    Ok(AxisLimits {
        joints: limits.joints,
    })
}

fn parse_snapshot(doc: &serde_json::Value) -> Snapshot {
    let s = doc
        .get("snapshot")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let six = |key: &str| -> [f64; 6] {
        let mut out = [0.0f64; 6];
        if let Some(arr) = s.get(key).and_then(|v| v.as_array()) {
            for (i, v) in arr.iter().take(6).enumerate() {
                out[i] = v.as_f64().unwrap_or(0.0);
            }
        }
        out
    };
    Snapshot {
        rg_version: s
            .get("rg_version")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        workcell: s
            .get("workcell")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        robot_model: s
            .get("robot_model")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        rgx_commit: s
            .get("rgx_commit")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        rgx_calibrated: s
            .get("rgx_calibrated")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        limits_applied: s
            .get("limits_applied")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        limits_source: s
            .get("limits_source")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        couplings_applied: s
            .get("couplings_applied")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        uframe: six("uframe"),
        utool: six("utool"),
        rg_config_mode: s
            .get("rg_config_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
    }
}

fn parse_dataset_poses(doc: &serde_json::Value) -> BTreeMap<String, [f64; 6]> {
    let mut out = BTreeMap::new();
    let Some(arr) = doc.get("points").and_then(|v| v.as_array()) else {
        return out;
    };
    for item in arr {
        let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let pose = item.get("pose");
        let mut p = [0.0f64; 6];
        let keys = ["x", "y", "z", "w", "p", "r"];
        for (i, k) in keys.iter().enumerate() {
            p[i] = pose
                .and_then(|pp| pp.get(*k))
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
        }
        out.insert(id.to_string(), p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgx(id: &str, bucket: &str, verdict: RgxVerdict) -> RgxPoint {
        RgxPoint {
            id: id.into(),
            bucket: bucket.into(),
            verdict,
            joints_deg: Some(vec![0.0; 6]),
            best_pos_mm: None,
            best_ori_deg: None,
        }
    }

    fn rg(id: &str, status: Option<i64>, reason: Option<&str>) -> RgPoint {
        RgPoint {
            id: id.into(),
            status,
            no_status_reason: reason.map(|s| s.to_string()),
        }
    }

    #[test]
    fn matrix_matches_the_nine_cells() {
        // 都可达 ⇒ AGREE/HIT
        let (m, t, r) = classify(RgxVerdict::Reachable, Some(0), None);
        assert_eq!(
            (m, t, r.as_deref()),
            (MatchKind::Agree, TriState::Hit, None)
        );
        // 都不可达 ⇒ AGREE/HIT
        let (m, t, _) = classify(RgxVerdict::Unreachable, Some(15017), None);
        assert_eq!((m, t), (MatchKind::Agree, TriState::Hit));
        // rgx 可达、RG 不可达 ⇒ FP/MISS
        let (m, t, _) = classify(RgxVerdict::Reachable, Some(15017), None);
        assert_eq!((m, t), (MatchKind::Fp, TriState::Miss));
        // rgx 不可达、RG 可达 ⇒ FN/MISS
        let (m, t, _) = classify(RgxVerdict::OutsideLimits, Some(0), None);
        assert_eq!((m, t), (MatchKind::Fn, TriState::Miss));
        // RG 没答 ⇒ EXCLUDED/NO_INFO（**不是不可达**）
        let (m, t, r) = classify(RgxVerdict::Reachable, None, Some("rg_probe_not_executed"));
        assert_eq!((m, t), (MatchKind::Excluded, TriState::NoInfo));
        assert_eq!(r.as_deref(), Some("rg_probe_not_executed"));
        // rgx fk_error ⇒ 永远 EXCLUDED
        let (m, t, r) = classify(RgxVerdict::FkError, Some(0), None);
        assert_eq!((m, t), (MatchKind::Excluded, TriState::NoInfo));
        assert_eq!(r.as_deref(), Some("rg_fk_error"));
        let (m, t, _) = classify(RgxVerdict::FkError, Some(15017), None);
        assert_eq!((m, t), (MatchKind::Excluded, TriState::NoInfo));
    }

    #[test]
    fn attribution_has_no_fallback_and_boundary_needs_hard_numbers() {
        // 缺归因 ⇒ 报错（不许兜底）
        let err = validate_attribution(None, None).expect_err("缺归因");
        assert!(err.contains("禁止"), "{err}");
        // 空证据 ⇒ 报错
        let attr = Attribution {
            category: Category::ModelSide,
            evidence: "  ".into(),
            best_pos_mm: None,
            best_ori_deg: None,
            joints_deg: None,
        };
        assert!(validate_attribution(Some(&attr), None).is_err());
        // boundary_tolerance 没有硬数值 ⇒ 不许归这一类
        let attr = Attribution {
            category: Category::BoundaryTolerance,
            evidence: "贴边".into(),
            best_pos_mm: Some(50.0),
            best_ori_deg: Some(3.0),
            joints_deg: Some(vec![0.0, 0.0, 0.0, 0.0, 30.0, 0.0]),
        };
        let err = validate_attribution(Some(&attr), None).expect_err("硬数值门");
        assert!(err.contains("硬数值门"), "{err}");
        // 满足 best_pos<2mm 且 best_ori<0.5° ⇒ 允许
        let attr = Attribution {
            category: Category::BoundaryTolerance,
            evidence: "贴边".into(),
            best_pos_mm: Some(0.3),
            best_ori_deg: Some(0.1),
            joints_deg: Some(vec![0.0; 6]),
        };
        assert!(validate_attribution(Some(&attr), None).is_ok());
        // |J5|<1° ⇒ 也允许
        let attr = Attribution {
            category: Category::BoundaryTolerance,
            evidence: "腕奇异".into(),
            best_pos_mm: Some(9.0),
            best_ori_deg: Some(1.2),
            joints_deg: Some(vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.0]),
        };
        assert!(validate_attribution(Some(&attr), None).is_ok());
    }

    fn sample_inputs(n_random: usize) -> RunInputs {
        let mut rgx_points = Vec::new();
        let mut rg_points = Vec::new();
        for i in 0..n_random {
            let id = format!("R{:03}", i + 1);
            // 一半可达一半不可达 ⇒ 随机桶含非空不可达点
            if i % 2 == 0 {
                rgx_points.push(rgx(&id, "random", RgxVerdict::Reachable));
                rg_points.push(rg(&id, Some(0), None));
            } else {
                rgx_points.push(rgx(&id, "random", RgxVerdict::Unreachable));
                rg_points.push(rg(&id, Some(15017), None));
            }
        }
        for i in 0..4 {
            let id = format!("E{:03}", i + 1);
            rgx_points.push(rgx(&id, "extreme", RgxVerdict::Unreachable));
            rg_points.push(rg(&id, Some(15018), None));
        }
        RunInputs {
            snapshot: Snapshot {
                limits_applied: true,
                ..Snapshot::default()
            },
            rgx: rgx_points,
            rg: rg_points,
            attributions: BTreeMap::new(),
            limits: None,
        }
    }

    #[test]
    fn report_passes_when_everything_agrees() {
        let inputs = sample_inputs(120);
        let report = build_report(&inputs);
        assert!(
            report.summary.gate_g22_pass,
            "{:?}",
            report.summary.gate_fail_reasons
        );
        assert_eq!(report.summary.random_comparable, 120);
        assert_eq!(report.summary.agreement_random_pct, 100.0);
        assert_eq!(report.summary.extreme_tn_recall_pct, 100.0);
    }

    #[test]
    fn excluded_point_invalidates_the_batch() {
        let mut inputs = sample_inputs(120);
        inputs.rg[0].status = None;
        inputs.rg[0].no_status_reason = Some("rg_probe_not_executed".into());
        let report = build_report(&inputs);
        assert!(!report.summary.gate_g22_pass);
        assert!(report.summary.excluded == 1);
        assert!(
            report
                .summary
                .gate_fail_reasons
                .iter()
                .any(|r| r.contains("零排除红线")),
            "{:?}",
            report.summary.gate_fail_reasons
        );
        // 无信息点必须带 reason
        let p = report.points.iter().find(|p| p.id == "R001").unwrap();
        assert_eq!(p.match_kind, MatchKind::Excluded);
        assert_eq!(p.excluded_reason.as_deref(), Some("rg_probe_not_executed"));
    }

    #[test]
    fn unclassified_mismatch_blocks_the_gate() {
        let mut inputs = sample_inputs(120);
        // 制造一条不一致：rgx 说可达、RG 说不可达
        inputs.rgx[0].verdict = RgxVerdict::Reachable;
        inputs.rg[0].status = Some(15017);
        let report = build_report(&inputs);
        assert!(!report.summary.gate_g22_pass);
        assert!(
            report
                .summary
                .gate_fail_reasons
                .iter()
                .any(|r| r.contains("未归因")),
            "{:?}",
            report.summary.gate_fail_reasons
        );
        // 给了归因（且证据齐）后才可能过门
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "R001".to_string(),
            Attribution {
                category: Category::ModelSide,
                evidence: "rgx 未接入 J2/J3 耦合限位".into(),
                best_pos_mm: Some(0.0),
                best_ori_deg: Some(0.0),
                joints_deg: Some(vec![0.0; 6]),
            },
        );
        inputs.attributions = attrs;
        let report = build_report(&inputs);
        // 仍有「随机桶不可达点」等条件要看，但归因缺失这条必须消失
        assert!(
            !report
                .summary
                .gate_fail_reasons
                .iter()
                .any(|r| r.contains("未归因")),
            "{:?}",
            report.summary.gate_fail_reasons
        );
        assert_eq!(report.summary.mismatch_breakdown["model_side"], 1);
    }

    #[test]
    fn rates_use_the_protocol_definitions() {
        let inputs = sample_inputs(120);
        let report = build_report(&inputs);
        let s = &report.summary;
        // 分子 = AGREE 数（可达的 60 + 不可达的 60 都算一致）；分母 = 可比点数
        assert_eq!(s.random_agree, 120);
        assert_eq!(s.random_comparable, 120);
        assert!((s.agreement_random_pct - 100.0).abs() < 1e-9);
        // 保守一致率的分母是总点数（含 excluded）
        assert!(
            (s.conservative_all_pct
                - (s.confusion_all[0] + s.confusion_all[1]) as f64 / s.total as f64 * 100.0)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn coverage_check_flags_insufficient_j_distribution() {
        // 全是同一个 J1 ⇒ 覆盖不足
        let mut pts = Vec::new();
        for i in 0..10 {
            let mut p = rgx(&format!("R{i:03}"), "random", RgxVerdict::Reachable);
            p.joints_deg = Some(vec![10.0, 10.0, 0.0, 0.0, 30.0, 0.0]);
            pts.push(p);
        }
        let mut poses = BTreeMap::new();
        for i in 0..10 {
            poses.insert(format!("R{i:03}"), [100.0, 0.0, 100.0, 10.0, 10.0, 10.0]);
        }
        let (ok, notes) = check_coverage(&pts, &poses);
        assert!(!ok);
        assert!(notes.iter().any(|n| n.contains("J1 覆盖不足")), "{notes:?}");
    }

    #[test]
    fn coverage_check_accepts_full_circle_j1_bins() {
        // 36 个 random 可达点、J1 均匀铺满 [-180,180] 的 36 个 10° 箱；
        // J2 正负各半、J5 近零/大角都有、姿态 |P|>80 / |R|>135 / W 四象限齐。
        // 旧实现（`if j1 <= 180` 只分半球）最多命中 18 箱 ⇒ 必挂；新实现应过。
        let mut pts = Vec::new();
        let mut poses = BTreeMap::new();
        for i in 0..36 {
            let j1 = -175.0 + 10.0 * i as f64;
            let j2 = if i % 2 == 0 { 10.0 } else { -10.0 };
            let j5 = if i % 2 == 0 { 5.0 } else { 70.0 };
            let mut p = rgx(&format!("R{i:03}"), "random", RgxVerdict::Reachable);
            p.joints_deg = Some(vec![j1, j2, 0.0, 0.0, j5, 0.0]);
            pts.push(p);
            poses.insert(
                format!("R{i:03}"),
                [100.0, 0.0, 100.0, (i as f64 * 90.0) % 360.0, 85.0, 140.0],
            );
        }
        let (ok, notes) = check_coverage(&pts, &poses);
        assert!(ok, "full-circle coverage should pass, notes={notes:?}");
    }
}
