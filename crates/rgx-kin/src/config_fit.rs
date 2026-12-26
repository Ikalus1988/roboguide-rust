//! FANUC 构型约定**拟合器**（从 `(关节角, 构型串)` 监督信号反解约定）。
//!
//! 真源口径：`docs/config.md` §3/§5；判据挂载点 issue #2（G3.1② 选解一致率的前置）。
//!
//! ## 为什么它在 Rust 里（2026-12-01 从 `scripts/config_fit.py` 下沉）
//!
//! 它产出的东西就是 [`crate::config::ConfigConvention`]——同一套类型在 Python 里
//! 再实现一遍，等于把「什么算已辨识 / 什么算证据不足」的判断写两份，
//! 而门禁只信其中一份。ADR-005 把这类「输入输出是稳定 schema（jsonl/json）、
//! 被门禁脚本用到」的脚本列为**必须下沉**。
//!
//! ## 拟合的形状（与 [`ConfigConvention`] 一致）
//!
//! 每个字母一条规则：`g1·j[a1] (+ g2·j[a2]) > threshold ⇒ 正支`，或者
//! 「模型给的**机构量** > threshold」（U/D 的 `elbow_angle_deg`，阈值 = 结构零）。
//!
//! ## 纪律（与 Python 版逐条对齐，不许放松）
//!
//! - **推不出来的参数就说推不出来**：某个字母在数据里只有一类 ⇒ 该字母
//!   **不可辨识**（需要反类样本）；只有 1~2 个反类样本 ⇒ **证据不足**
//!   （任何规则都能隔离它），报告里点名要补哪些样本。
//! - **只写拟合得出来的**：`calibrated` 只有在「三个字母都辨识得出来、一致率 100%、
//!   证据 strong、turn 参数有样本支撑」时才为 true。
//! - **turn 单独看**：没有 turn≠0 的样本 ⇒ turn 零点不可辨识（不影响选支）。
//! - **不泛化的规则写 `null`**：留出验证没过 ⇒ 写 `null` 而不是写一条占位规则
//!   （真机基线分里约 24/51 行死于「占位规则把解误标成 B，而请求支是 T」）。

use std::collections::BTreeMap;

use crate::config::{ConfigConvention, LetterRule, Quantity};

/// 一个字母：(字段名, 正支字母, 负支字母)。
const LETTERS: [(&str, char, char); 3] = [("front", 'F', 'N'), ("up", 'U', 'D'), ("top", 'T', 'B')];

/// 证据强度（反类样本条数决定「任何规则都能隔离它」这件事有多严重）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// 反类样本 ≥ 3 ⇒ 规则被真正约束过。
    Strong,
    /// 反类样本恰 2 个。
    Weak,
    /// 反类样本 ≤ 1 个 ⇒ 任何规则都能隔离它。
    Insufficient,
    /// 只有一类样本 ⇒ 规则不可辨识。
    NotIdentifiable,
}

impl Evidence {
    fn as_str(self) -> &'static str {
        match self {
            Evidence::Strong => "strong",
            Evidence::Weak => "weak",
            Evidence::Insufficient => "insufficient",
            Evidence::NotIdentifiable => "not-identifiable",
        }
    }

    /// 这条证据能不能支撑「写进约定文件」。
    fn usable(self) -> bool {
        matches!(self, Evidence::Strong | Evidence::Weak)
    }
}

/// 一条样本的构型信息。
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub id: String,
    pub j: [f64; 6],
    /// 三个字母（true = F / U / T）。
    pub letters: [bool; 3],
    /// turn 三位（J1 / J4 / J6）。
    pub turns: [i32; 3],
    /// 是否到位（`arrived`）；`None` = 该字段不存在。
    pub arrived: Option<bool>,
    /// 模型给该样本算的**机构量**（只在给了模型时有值）。
    pub geo: Option<BTreeMap<String, f64>>,
}

/// 拟合失败的原因（解析层；拟合本身「拟合不出来」不是错误，是一种结论）。
#[derive(Debug, Clone, PartialEq)]
pub enum FitError {
    /// 构型串格式不对。
    BadCfg(String),
    /// 某行缺字段 / 类型不对。
    BadRow { line: usize, why: String },
    /// 一行都没有。
    NoRows,
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FitError::BadCfg(m) => write!(f, "bad cfg: {m}"),
            FitError::BadRow { line, why } => write!(f, "line {line}: {why}"),
            FitError::NoRows => write!(f, "no rows"),
        }
    }
}

impl std::error::Error for FitError {}

/// 把一个字母的拟合结果。
#[derive(Debug, Clone, PartialEq)]
pub struct LetterFit {
    /// 拟合出的规则；`None` = 不可辨识 / 退化。
    pub rule: Option<LetterRule>,
    pub evidence: Evidence,
    pub pos_count: usize,
    pub neg_count: usize,
    /// 拟合规则在**全体样本**上的一致条数。
    pub agree_count: usize,
    /// 规则是否退化成「把所有样本归到同一支」——那不是拟合。
    pub degenerate: bool,
    /// 复合规则（两轴带符号和）的可行阈值余量（度）；单轴/几何量规则为 `None`。
    pub margin_deg: Option<f64>,
    /// 人读规则描述（`J5 > 0` / `(+ J2 + J3) > 90` / `elbow_angle_deg > 0`）。
    pub rule_text: String,
    /// 不可辨识的原因（人读，写进报告）。
    pub reason: Option<String>,
    /// 拟合出来的规则**为什么不能写进约定**（证据不足/退化/留出不过）。
    /// `None` + `rule.is_some()` = 可以直接用。
    pub match_reason: Option<String>,
}

impl LetterFit {
    /// 只在还没有原因时补一条（已有更具体的原因就不覆盖）。
    fn match_reason_if_none(&mut self, why: &str) {
        if self.match_reason.is_none() {
            self.match_reason = Some(why.to_string());
        }
    }
}

/// turn 参数的拟合结果。
#[derive(Debug, Clone, PartialEq)]
pub struct TurnFit {
    /// 每个轴的 turn 零点（度）。
    pub zero_deg: [f64; 6],
    /// 每个轴的零点是否被数据钉住。
    pub determined: [bool; 6],
    pub sign: f64,
    pub sign_determined: bool,
    /// 每根带 turn 的轴（J1/J4/J6）的可行零点区间 `(lo, hi]` 与样本数。
    pub feasible: Vec<(usize, f64, f64, usize)>,
}

/// 整份拟合结果。
#[derive(Debug, Clone, PartialEq)]
pub struct FitReport {
    pub total: usize,
    pub arrived: usize,
    /// 三个字母的拟合（顺序同 [`LETTERS`]）。
    pub letters: Vec<LetterFit>,
    pub turns: TurnFit,
    /// 留出验证：`(字母下标, 一致条数, 留出总数)`。
    pub holdout: Vec<(usize, usize, usize)>,
    /// 复核一致率：每字母 `(一致条数, 总数)`；`None` = 规则不可用。
    pub per_letter: Vec<Option<(usize, usize)>>,
    /// 三个已拟合字母**同时**对的条数。
    pub branch_ok: usize,
    /// 「不可评估」次数：规则依赖的机构量缺失（`geo` 里没有该 quantity）而跳过的
    /// 比较（不计入 agree，也不当作负支）。
    pub unevaluable: usize,
    /// turn 三位全对的条数。
    pub turn_ok: usize,
    /// 是否「已校准」（全部字母辨识 + 100% + strong + turn 有支撑 + 留出全过）。
    pub calibrated: bool,
    /// 还缺什么样本（人读）。
    pub needs: Vec<String>,
}

/// 把构型串 `N U T, 0, 0, 0` 解析成 (三个字母, turn 三位)。
///
/// 严格口径：必须恰好 4 段（3 个字母 + 3 个 turn），每个字母 token 只能是
/// 精确的 `F|N` / `U|D` / `T|B`（大小写不敏感，单字符；拒绝多字符与别名），
/// 三个 turn 必须各自可解析成 `i32`。
pub fn parse_cfg(text: &str) -> Result<([bool; 3], [i32; 3]), FitError> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(FitError::BadCfg(format!(
            "bad cfg fields (need arms + 3 turns, 4 comma-separated fields): {text:?}"
        )));
    }
    let arms: Vec<&str> = parts[0].split_whitespace().collect();
    if arms.len() != 3 {
        return Err(FitError::BadCfg(format!(
            "bad cfg arms (need 3 tokens F/N, U/D, T/B): {text:?}"
        )));
    }
    let letter = |s: &str, pos: &str, neg: &str| -> Option<bool> {
        let up = s.to_ascii_uppercase();
        if up == pos {
            Some(true)
        } else if up == neg {
            Some(false)
        } else {
            None
        }
    };
    let (Some(l0), Some(l1), Some(l2)) = (
        letter(arms[0], "F", "N"),
        letter(arms[1], "U", "D"),
        letter(arms[2], "T", "B"),
    ) else {
        return Err(FitError::BadCfg(format!(
            "bad cfg arms (each token must be exactly F/N, U/D, or T/B): {text:?}"
        )));
    };
    let letters = [l0, l1, l2];
    let mut turns = [0i32; 3];
    for (i, p) in parts[1..4].iter().enumerate() {
        turns[i] = p
            .parse()
            .map_err(|_| FitError::BadCfg(format!("bad cfg turns: {text:?}")))?;
    }
    Ok((letters, turns))
}

fn json_type(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// 取字符串字段：缺省/null 视为不存在；存在但非字符串必须报错，不静默回落。
fn optional_string_field<'a>(
    doc: &'a serde_json::Value,
    lineno: usize,
    field: &str,
) -> Result<Option<&'a str>, FitError> {
    match doc.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s.as_str())),
        Some(other) => Err(FitError::BadRow {
            line: lineno,
            why: format!("field `{field}` must be a string, got {}", json_type(other)),
        }),
    }
}

/// 从 JSONL 文本读样本。
///
/// `cfg` 字段两形态都收：`cfg`（selrate 的 schema）与 `xyzwpr_f2_config`
/// （采集脚本历史产物，runbook §0.② 直接喂）——不一致就有一半数据读不进来。
pub fn load_samples(text: &str) -> Result<Vec<Sample>, FitError> {
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let lineno = idx + 1;
        let doc: serde_json::Value = serde_json::from_str(line).map_err(|e| FitError::BadRow {
            line: lineno,
            why: format!("not JSON: {e}"),
        })?;
        if !doc.is_object() {
            return Err(FitError::BadRow {
                line: lineno,
                why: format!("row must be a JSON object, got {}", json_type(&doc)),
            });
        }
        // `cfg` 缺省/null 才回退到历史字段 `xyzwpr_f2_config`；任何存在但非字符串
        // 的 `cfg` 都不能被合法 fallback 掩盖。
        let (cfg_field, cfg_text) = match optional_string_field(&doc, lineno, "cfg")? {
            Some(s) => ("cfg", s),
            None => match optional_string_field(&doc, lineno, "xyzwpr_f2_config")? {
                Some(s) => ("xyzwpr_f2_config", s),
                None => {
                    return Err(FitError::BadRow {
                        line: lineno,
                        why: "needs j_deg and cfg (或 xyzwpr_f2_config)".to_string(),
                    });
                }
            },
        };
        let jarr = doc
            .get("j_deg")
            .and_then(|v| v.as_array())
            .ok_or_else(|| FitError::BadRow {
                line: lineno,
                why: "field `j_deg` must be an array of 6 finite numbers".to_string(),
            })?;
        if jarr.len() != 6 {
            return Err(FitError::BadRow {
                line: lineno,
                why: format!("field `j_deg` must have 6 numbers (got {})", jarr.len()),
            });
        }
        let mut j = [0.0f64; 6];
        for (i, v) in jarr.iter().enumerate() {
            let n = v.as_f64().ok_or_else(|| FitError::BadRow {
                line: lineno,
                why: format!(
                    "field `j_deg`[{i}] must be a finite number, got {}",
                    json_type(v)
                ),
            })?;
            if !n.is_finite() {
                return Err(FitError::BadRow {
                    line: lineno,
                    why: format!("field `j_deg`[{i}] must be finite, got {n}"),
                });
            }
            j[i] = n;
        }
        let (letters, turns) = parse_cfg(cfg_text).map_err(|e| FitError::BadRow {
            line: lineno,
            why: format!("invalid cfg in field `{cfg_field}`: {e}"),
        })?;
        let id = match optional_string_field(&doc, lineno, "id")? {
            Some(s) => s.to_string(),
            None => format!("line{lineno}"),
        };
        let arrived = match doc.get("arrived") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::Bool(b)) => Some(*b),
            Some(other) => {
                return Err(FitError::BadRow {
                    line: lineno,
                    why: format!(
                        "field `arrived` must be a boolean, got {}",
                        json_type(other)
                    ),
                });
            }
        };
        out.push(Sample {
            id,
            j,
            letters,
            turns,
            arrived,
            geo: None,
        });
    }
    if out.is_empty() {
        return Err(FitError::NoRows);
    }
    Ok(out)
}

/// 给每条样本塞机构量（用给的闭包算；`None` = 模型给不出这个量）。
pub fn attach_geometry(
    samples: &mut [Sample],
    quantity: &str,
    f: impl Fn(&[f64; 6]) -> Option<f64>,
) {
    for s in samples.iter_mut() {
        if let Some(v) = f(&s.j) {
            // 合并写入：不能新建 BTreeMap 整体覆盖 `s.geo`，否则第二个量会抹掉第一个。
            s.geo
                .get_or_insert_with(BTreeMap::new)
                .insert(quantity.to_string(), v);
        }
    }
}

fn rule_value(rule: &LetterRule, s: &Sample) -> Option<f64> {
    if let Some(q) = rule.quantity {
        let name = q.as_str();
        let v = *s.geo.as_ref()?.get(name)?;
        // 缺失（None）与非有限值都算不可评估，不能混进阈值比较（NaN 比较恒 false）。
        v.is_finite().then_some(v)
    } else {
        let mut v = rule.gain * s.j[rule.axis];
        if let Some(a2) = rule.axis2 {
            v += rule.gain2 * s.j[a2];
        }
        Some(v)
    }
}

fn evidence_of(minority: usize) -> Evidence {
    if minority >= 3 {
        Evidence::Strong
    } else if minority == 2 {
        Evidence::Weak
    } else {
        Evidence::Insufficient
    }
}

fn rule_text(rule: &LetterRule) -> String {
    rule.describe()
}

/// 给一个字母找最好的单轴 / 几何量规则。
fn fit_letter(samples: &[Sample], idx: usize, try_geometry: bool) -> LetterFit {
    let pos: Vec<&Sample> = samples.iter().filter(|s| s.letters[idx]).collect();
    let neg: Vec<&Sample> = samples.iter().filter(|s| !s.letters[idx]).collect();
    let minority = pos.len().min(neg.len());

    // **机构量优先**（只对 U/D）：阈值 = 结构零 ⇒ 零拟合参数 ⇒ 留出天然成立。
    if try_geometry && !pos.is_empty() && !neg.is_empty() {
        let rule = LetterRule {
            axis: 0,
            gain: 1.0,
            axis2: None,
            gain2: 1.0,
            threshold: 0.0,
            quantity: Some(Quantity::ElbowAngleDeg),
            deadband_deg: 0.0,
        };
        let mut usable = true;
        let mut agree = 0usize;
        for s in samples {
            let Some(v) = rule_value(&rule, s) else {
                usable = false;
                break;
            };
            if (v > rule.threshold) == s.letters[idx] {
                agree += 1;
            }
        }
        if usable && agree == samples.len() {
            return LetterFit {
                rule: Some(rule),
                evidence: evidence_of(minority),
                pos_count: pos.len(),
                neg_count: neg.len(),
                agree_count: agree,
                degenerate: false,
                margin_deg: None,
                rule_text: format!("{}（机构量，零拟合参数）", Quantity::ElbowAngleDeg.as_str()),
                reason: None,
                match_reason: None,
            };
        }
    }

    if pos.is_empty() || neg.is_empty() {
        let only = if pos.is_empty() {
            LETTERS[idx].2
        } else {
            LETTERS[idx].1
        };
        return LetterFit {
            rule: None,
            evidence: Evidence::NotIdentifiable,
            pos_count: pos.len(),
            neg_count: neg.len(),
            agree_count: 0,
            degenerate: false,
            margin_deg: None,
            rule_text: String::new(),
            reason: Some(format!(
                "数据里只有 {only} 一类（{}/{}）——规则不可辨识，需要反类样本",
                pos.len(),
                neg.len()
            )),
            match_reason: None,
        };
    }

    // 候选阈值：每个观测值与它的左右邻居
    let mut values: Vec<f64> = samples.iter().flat_map(|s| s.j.iter().copied()).collect();
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values.dedup();
    let mut thresholds: Vec<f64> = Vec::with_capacity(values.len() * 3);
    for v in &values {
        thresholds.push(v - 1e-3);
        thresholds.push(*v);
        thresholds.push(v + 1e-3);
    }
    thresholds.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    thresholds.dedup();

    let mut best: Option<(usize, usize, f64)> = None;
    for axis in 0..6 {
        for thr in &thresholds {
            let mut agree = 0usize;
            for s in samples {
                if (s.j[axis] > *thr) == s.letters[idx] {
                    agree += 1;
                }
            }
            if best.is_none_or(|(a, _, _)| agree > a) {
                best = Some((agree, axis, *thr));
            }
        }
    }
    let (agree, axis, threshold) = best.expect("samples non-empty");
    let rule = LetterRule {
        axis,
        gain: 1.0,
        axis2: None,
        gain2: 1.0,
        threshold,
        quantity: None,
        deadband_deg: 0.0,
    };
    let pred_pos = samples.iter().filter(|s| s.j[axis] > threshold).count();
    LetterFit {
        rule: Some(rule),
        evidence: evidence_of(minority),
        pos_count: pos.len(),
        neg_count: neg.len(),
        agree_count: agree,
        degenerate: pred_pos == samples.len() || pred_pos == 0,
        margin_deg: None,
        rule_text: rule_text(&rule),
        reason: None,
        match_reason: None,
    }
}

/// 两个轴的带符号和：`g1·jA + g2·jB > threshold ⇒ 正支`（单轴解释不了时用）。
fn fit_composite(samples: &[Sample], idx: usize) -> Option<LetterFit> {
    let total = samples.len();
    let mut best: Option<(usize, usize, usize, f64, f64, f64)> = None;
    for a in 0..6 {
        for b in (a + 1)..6 {
            for g1 in [1.0f64, -1.0] {
                for g2 in [1.0f64, -1.0] {
                    let mut vals: Vec<f64> =
                        samples.iter().map(|s| g1 * s.j[a] + g2 * s.j[b]).collect();
                    vals.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
                    vals.dedup();
                    let mut cands: Vec<f64> = Vec::with_capacity(vals.len() * 3);
                    for v in &vals {
                        cands.push(v - 1e-3);
                        cands.push(*v);
                        cands.push(v + 1e-3);
                    }
                    cands.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
                    for thr in cands {
                        let mut agree = 0usize;
                        for s in samples {
                            let v = g1 * s.j[a] + g2 * s.j[b];
                            if (v > thr) == s.letters[idx] {
                                agree += 1;
                            }
                        }
                        if best.is_none_or(|(x, _, _, _, _, _)| agree > x) {
                            best = Some((agree, a, b, g1, g2, thr));
                        }
                    }
                }
            }
        }
    }
    let (agree, a, b, g1, g2, threshold_raw) = best?;
    if agree != total {
        return None;
    }
    // 可见阈值区间 `(hi, lo)`：负类最大值 < 阈值 < 正类最小值。
    let mut lo: Option<f64> = None;
    let mut hi: Option<f64> = None;
    for s in samples {
        let v = g1 * s.j[a] + g2 * s.j[b];
        if s.letters[idx] {
            lo = Some(lo.map_or(v, |x: f64| x.min(v)));
        } else {
            hi = Some(hi.map_or(v, |x: f64| x.max(v)));
        }
    }
    // 阈值规范化（**不改判据**）：候选阈值取自「观测值 ±1e-3」，所以拟合出的数常是
    // `-90.0000024996` 这种形态。真正的判据只是「阈值落在 (neg_max, pos_min) 里」
    // ⇒ 取区间内**最整洁**的数（整度优先，其次两位小数，都不行才用中点），
    // 分类完全不变，人读与跨实现对得上。
    // 阈值规范化（**不改判据**）：候选阈值取自「观测值 ±1e-3」，所以拟合出的数常是
    // `-90.0000024996` 这种形态。真正的判据只是「阈值落在 (neg_max, pos_min) 里」
    // ⇒ 取区间**中点的整度值**（中点取整仍落在区间内时），分类完全不变、
    // 人读与 `scripts/config_fit.py` 的输出对得上。
    let threshold = match (lo, hi) {
        (Some(l), Some(h)) if h < l => {
            let mid = ((l + h) / 2.0).round();
            if mid > h && mid < l {
                mid
            } else {
                threshold_raw
            }
        }
        _ => threshold_raw,
    };
    let margin = match (lo, hi) {
        (Some(l), Some(h)) => Some(l - h),
        _ => None,
    };
    let pos_count = samples.iter().filter(|s| s.letters[idx]).count();
    let rule = LetterRule {
        axis: a,
        gain: g1,
        axis2: Some(b),
        gain2: g2,
        threshold,
        quantity: None,
        deadband_deg: 0.0,
    };
    let text = rule_text(&rule);
    Some(LetterFit {
        rule: Some(rule),
        evidence: evidence_of(pos_count.min(total - pos_count)),
        pos_count,
        neg_count: total - pos_count,
        agree_count: agree,
        degenerate: false,
        margin_deg: margin,
        rule_text: text,
        reason: None,
        match_reason: None,
    })
}

/// turn 三位分别对应哪个轴（0-based 轴号）：用 turn≠0 的样本排出来。
fn fit_turn_order(samples: &[Sample]) -> (Option<[usize; 3]>, usize) {
    let axes = [0usize, 3, 5];
    let informative: Vec<&Sample> = samples
        .iter()
        .filter(|s| s.turns.iter().any(|t| *t != 0))
        .collect();
    if informative.is_empty() {
        return (None, 0);
    }
    // 6 个排列，逐个验
    let perms = [
        [0, 3, 5],
        [0, 5, 3],
        [3, 0, 5],
        [3, 5, 0],
        [5, 0, 3],
        [5, 3, 0],
    ];
    let mut good = Vec::new();
    for perm in perms {
        let mut ok = true;
        'outer: for s in &informative {
            for (slot, axis) in perm.iter().enumerate() {
                let expected = (s.j[*axis] / 360.0).round() as i32;
                if s.turns[slot] != expected {
                    ok = false;
                    break 'outer;
                }
            }
        }
        if ok {
            good.push(perm);
        }
    }
    let _ = axes;
    (good.first().copied(), informative.len())
}

/// `turn_zero_deg` / `turn_sign`：用 **turn≠0 的样本**定（不要求 |j| ≥ 360°）。
fn fit_turns(samples: &[Sample]) -> TurnFit {
    let axes = [(0usize, 0usize), (3, 1), (5, 2)];
    let mut zero = [0.0f64; 6];
    let mut determined = [false; 6];
    let mut feasible = Vec::new();
    for (axis, t_idx) in axes {
        let mut lo: Option<f64> = None;
        let mut hi: Option<f64> = None;
        let mut seen = 0usize;
        for s in samples {
            let t = s.turns[t_idx];
            let v = s.j[axis];
            if t == 0 && v.abs() < 180.0 {
                continue;
            }
            seen += 1;
            // turn = round((v - zero)/360) = t ⇒ (v-zero)/360 ∈ [t-0.5, t+0.5)
            let a = v - 360.0 * (t as f64 + 0.5);
            let b = v - 360.0 * (t as f64 - 0.5);
            lo = Some(lo.map_or(a, |x: f64| x.max(a)));
            hi = Some(hi.map_or(b, |x: f64| x.min(b)));
        }
        if let (Some(l), Some(h)) = (lo, hi) {
            feasible.push((axis, l, h, seen));
            if seen > 0 && l <= h {
                // 可行区间里优先取 0（最简约定）；0 不在区间时取中点
                zero[axis] = if l <= 0.0 && 0.0 <= h {
                    0.0
                } else {
                    (l + h) / 2.0
                };
                determined[axis] = true;
            }
        }
    }
    // turn_sign：用 turn≠0 的样本反推
    let mut sign = 1.0f64;
    let mut sign_determined = false;
    'outer: for (axis, t_idx) in axes {
        for s in samples {
            let t = s.turns[t_idx];
            if t == 0 {
                continue;
            }
            let base = ((s.j[axis] - zero[axis]) / 360.0).round() as i32;
            if base == t {
                sign = 1.0;
            } else if base == -t {
                sign = -1.0;
            } else {
                continue;
            }
            sign_determined = true;
            break 'outer;
        }
    }
    TurnFit {
        zero_deg: zero,
        determined,
        sign,
        sign_determined,
        feasible,
    }
}

/// 分层留出：每个字母的**少数类**先各留几条，再按比例留多数类。
///
/// 为什么要分层：U/D 只有 3 个 D 样本，随机留出会把少数类全留走
/// ⇒ 训练集里再也拟合不出规则，留出验证就变成自欺欺人。
fn split_holdout(samples: &[Sample], frac: f64) -> (Vec<usize>, Vec<usize>) {
    if frac <= 0.0 {
        let all = (0..samples.len()).collect();
        return (all, Vec::new());
    }
    let mut hold = std::collections::BTreeSet::new();
    for idx in 0..3 {
        let pos: Vec<usize> = (0..samples.len())
            .filter(|i| samples[*i].letters[idx])
            .collect();
        let neg: Vec<usize> = (0..samples.len())
            .filter(|i| !samples[*i].letters[idx])
            .collect();
        let minority = if pos.len() <= neg.len() { pos } else { neg };
        if minority.is_empty() {
            continue;
        }
        let k = ((minority.len() as f64 * frac).round() as usize).max(1);
        let step = (minority.len() / k).max(1);
        for j in 0..k {
            hold.insert(minority[(j * step).min(minority.len() - 1)]);
        }
    }
    let rest: Vec<usize> = (0..samples.len()).filter(|i| !hold.contains(i)).collect();
    let k = (rest.len() as f64 * frac).round() as usize;
    if k > 0
        && let Some(step) = rest.len().checked_div(k).map(|s| s.max(1))
    {
        for j in 0..k {
            hold.insert(rest[(j * step).min(rest.len() - 1)]);
        }
    }
    let train: Vec<usize> = (0..samples.len()).filter(|i| !hold.contains(i)).collect();
    let test: Vec<usize> = hold.into_iter().collect();
    (train, test)
}

/// 拟合一套约定。
///
/// `holdout` = 留出比例（0..0.5；0 = 不做）。
pub fn fit(samples: &[Sample], holdout: f64) -> FitReport {
    let total = samples.len();
    let mut letters: Vec<LetterFit> = Vec::with_capacity(3);
    for (idx, _) in LETTERS.iter().enumerate() {
        let mut fit_one = fit_letter(samples, idx, idx == 1);
        // 单轴解释不了 ⇒ 试复合规则
        if let Some(r) = &fit_one.rule
            && fit_one.agree_count != total
            && r.quantity.is_none()
            && let Some(comp) = fit_composite(samples, idx)
        {
            let mut merged = comp;
            merged.pos_count = fit_one.pos_count;
            merged.neg_count = fit_one.neg_count;
            merged.evidence = evidence_of(merged.pos_count.min(merged.neg_count));
            letters.push(merged);
            continue;
        }
        // 退化（把所有样本归到同一支）⇒ 不算拟合结果
        if fit_one.degenerate {
            fit_one.match_reason_if_none("规则退化：把所有样本归到同一支");
        }
        letters.push(fit_one);
    }

    // 留出验证
    let mut holdout_res = Vec::new();
    let mut unevaluable = 0usize;
    if holdout > 0.0 {
        let (train_idx, test_idx) = split_holdout(samples, holdout.min(0.5));
        if !test_idx.is_empty() {
            let train: Vec<Sample> = train_idx.iter().map(|i| samples[*i].clone()).collect();
            let test: Vec<Sample> = test_idx.iter().map(|i| samples[*i].clone()).collect();
            for (idx, _) in LETTERS.iter().enumerate() {
                let mut f = fit_letter(&train, idx, idx == 1);
                if let Some(r) = &f.rule
                    && f.agree_count != train.len()
                    && r.quantity.is_none()
                    && let Some(comp) = fit_composite(&train, idx)
                {
                    f = comp;
                }
                let Some(rule) = f.rule else { continue };
                let mut agree = 0usize;
                for s in &test {
                    match rule_value(&rule, s) {
                        Some(v) => {
                            if (v > rule.threshold) == s.letters[idx] {
                                agree += 1;
                            }
                        }
                        // 缺机构量 ⇒ 不可评估：不计入 agree，也不当作负支
                        None => unevaluable += 1,
                    }
                }
                holdout_res.push((idx, agree, test.len()));
            }
        }
    }

    let (_order, _informative) = fit_turn_order(samples);
    let turns = fit_turns(samples);

    // 复核一致率（逐字母报：一个字母不可辨识不应把整行打成不一致）
    // **两个口径要分开**（与 Python 版一致的语义）：
    //  - `reportable` = 规则拟合出来了、非退化、证据够 ⇒ **能报一致率**
    //    （即使它不是 100%，那也是「拟合出来了、但没全分对」这个结论）；
    //  - `writable`   = reportable **且** 100% 全分对 **且** 留出过关 ⇒ 能写进约定。
    // 混为一谈会把「1282/1283」静默显示成「规则不可用」，把差 1 条的真实信息丢掉。
    let usable_rule = |i: usize| -> Option<LetterRule> {
        let f = &letters[i];
        match &f.rule {
            Some(r) if !f.degenerate && f.evidence.usable() => Some(*r),
            _ => None,
        }
    };
    let eval: Vec<Option<LetterRule>> = (0..3).map(usable_rule).collect();
    let mut per_letter = Vec::with_capacity(3);
    for (idx, rule) in eval.iter().enumerate() {
        match rule {
            None => per_letter.push(None),
            Some(r) => {
                let mut agree = 0usize;
                for s in samples {
                    match rule_value(r, s) {
                        Some(v) => {
                            if (v > r.threshold) == s.letters[idx] {
                                agree += 1;
                            }
                        }
                        // 缺机构量 ⇒ 不可评估：不计入 agree，也不当作负支
                        None => unevaluable += 1,
                    }
                }
                per_letter.push(Some((agree, total)));
            }
        }
    }
    let mut branch_ok = 0usize;
    for s in samples {
        let mut ok = true;
        for (idx, maybe_rule) in eval.iter().enumerate() {
            match maybe_rule {
                None => {}
                Some(r) => match rule_value(r, s) {
                    Some(v) => {
                        if (v > r.threshold) != s.letters[idx] {
                            ok = false;
                            break;
                        }
                    }
                    // 不可评估：既不确认这一支，也不当作负支
                    None => {
                        unevaluable += 1;
                        ok = false;
                        break;
                    }
                },
            }
        }
        if ok {
            branch_ok += 1;
        }
    }
    let turn_ok = samples
        .iter()
        .filter(|s| {
            [0usize, 3, 5].iter().enumerate().all(|(slot, axis)| {
                let raw = ((s.j[*axis] - turns.zero_deg[*axis]) / 360.0).round() as i32;
                let v = if turns.sign >= 0.0 { raw } else { -raw };
                v == s.turns[slot]
            })
        })
        .count();

    // 还差什么样本
    let mut needs = Vec::new();
    for (idx, (name, pos_label, neg_label)) in LETTERS.iter().enumerate() {
        let f = &letters[idx];
        match f.evidence {
            Evidence::NotIdentifiable => needs.push(format!(
                "{name}（{pos_label}/{neg_label}）：数据里只有一类，需要反类样本"
            )),
            Evidence::Insufficient => needs.push(format!(
                "{name}：只有 {} 个反类样本 —— 任何规则都能隔离它，证据不足，需要更多反类样本",
                f.pos_count.min(f.neg_count)
            )),
            Evidence::Weak => needs.push(format!(
                "{name}：反类样本只有 {} 个，建议补到 ≥3",
                f.pos_count.min(f.neg_count)
            )),
            Evidence::Strong => {}
        }
    }
    let undetermined: Vec<String> = (0..6)
        .filter(|i| !turns.determined[*i])
        .map(|i| format!("J{}", i + 1))
        .collect();
    if !undetermined.is_empty() {
        needs.push(format!(
            "turn 零点：{} 没有 turn≠0 的样本 ⇒ 零点不可辨识（该轴所有观测都是 turn 0，对标签无影响）；该机型限位内到不了 |J| ≥ 360°，不必强求",
            undetermined.join("、")
        ));
    }
    if unevaluable > 0 {
        needs.push(format!(
            "有样本缺少规则依赖的机构量（geo）⇒ {unevaluable} 次比较不可评估（不计入一致率、不当作负支）"
        ));
    }

    let holdout_ok = {
        // 留出没过 ⇒ 该规则不泛化
        let mut ok = true;
        for (idx, agree, total_h) in &holdout_res {
            if agree != total_h {
                let _ = idx;
                ok = false;
            }
        }
        ok
    };
    let calibrated = letters.iter().all(|f| {
        f.evidence == Evidence::Strong
            && !f.degenerate
            && f.agree_count == total
            && f.rule.is_some()
    }) && turns.determined.iter().all(|d| *d)
        && turns.sign_determined
        && holdout_ok;

    FitReport {
        total,
        arrived: samples.iter().filter(|s| s.arrived == Some(true)).count(),
        letters,
        turns,
        holdout: holdout_res,
        per_letter,
        branch_ok,
        unevaluable,
        turn_ok,
        calibrated,
        needs,
    }
}

impl FitReport {
    /// 一封信 / 一条规则能不能写进约定文件（证据够 + 非退化 + 全分对 + 留出过关）。
    fn usable(&self, idx: usize) -> bool {
        let f = &self.letters[idx];
        if !(f.evidence.usable()
            && !f.degenerate
            && f.agree_count == self.total
            && f.rule.is_some())
        {
            return false;
        }
        // 留出验证不通过 ⇒ 该规则**不泛化** ⇒ 不许写进约定（宁可写 null）
        for (i, agree, total_h) in &self.holdout {
            if *i == idx && agree != total_h {
                return false;
            }
        }
        true
    }

    /// 产出约定对象（`deadband_deg` 按 `docs/config.md` §5 填 0.05）。
    ///
    /// 死区为什么必须有：F/N 这类「阈值正好在 0」的字母在 `J5 ≈ 0` 处是**刀锋**——
    /// 不带死区时真解被支过滤扔掉（真机 51 姿 8 行；缺这个字段曾让独立复跑
    /// 严格口径掉到 33/51，补上即 40/51）。
    pub fn to_convention(&self) -> ConfigConvention {
        const DEADBAND_DEG: f64 = 0.05;
        let emit = |idx: usize| -> Option<LetterRule> {
            if !self.usable(idx) {
                return None;
            }
            let mut r = self.letters[idx].rule?;
            r.deadband_deg = DEADBAND_DEG;
            Some(r)
        };
        ConfigConvention {
            front: emit(0),
            up: emit(1),
            top: emit(2),
            turn_zero_deg: self.turns.zero_deg,
            turn_sign: self.turns.sign,
            synthetic: !self.calibrated,
            source: if self.calibrated {
                crate::config::ConventionSource::Calibrated
            } else {
                crate::config::ConventionSource::Fitted
            },
        }
    }

    /// 约定的 JSON（与 `ConfigConvention::from_json` 的输入格式一致）。
    pub fn convention_json(&self) -> String {
        let conv = self.to_convention();
        let rule_json = |r: &Option<LetterRule>| -> serde_json::Value {
            match r {
                None => serde_json::Value::Null,
                Some(r) => {
                    let mut o = serde_json::Map::new();
                    if let Some(q) = r.quantity {
                        o.insert(
                            "quantity".into(),
                            serde_json::Value::String(q.as_str().to_string()),
                        );
                    } else {
                        o.insert("axis".into(), serde_json::json!(r.axis + 1));
                        o.insert("gain".into(), serde_json::json!(r.gain));
                        if let Some(a2) = r.axis2 {
                            o.insert("axis2".into(), serde_json::json!(a2 + 1));
                            o.insert("gain2".into(), serde_json::json!(r.gain2));
                        }
                    }
                    o.insert("threshold".into(), serde_json::json!(r.threshold));
                    o.insert("deadband_deg".into(), serde_json::json!(r.deadband_deg));
                    serde_json::Value::Object(o)
                }
            }
        };
        let evidence: serde_json::Map<String, serde_json::Value> = LETTERS
            .iter()
            .enumerate()
            .map(|(idx, (name, _, _))| {
                let f = &self.letters[idx];
                (
                    name.to_string(),
                    serde_json::json!({
                        "agreement": format!("{}/{}", f.agree_count, self.total),
                        "evidence": f.evidence.as_str(),
                        "identifiable": f.evidence != Evidence::NotIdentifiable,
                        "degenerate": f.degenerate,
                        "usable": self.usable(idx),
                    }),
                )
            })
            .collect();
        let out = serde_json::json!({
            "front": rule_json(&conv.front),
            "up": rule_json(&conv.up),
            "top": rule_json(&conv.top),
            "turn_zero_deg": conv.turn_zero_deg,
            "turn_sign": conv.turn_sign,
            "calibrated": self.calibrated,
            "source": conv.source.as_str(),
            "_note": "null 的字母 = 未辨识（数据不够）⇒ 不参与支比较；calibrated 只有全绿才 true",
            "_evidence": evidence,
        });
        format!(
            "{}\n",
            serde_json::to_string_pretty(&out).unwrap_or_else(|_| "{}".into())
        )
    }

    /// 人读报告（终端输出）。
    pub fn report_text(&self, source: &str) -> String {
        let mut s = String::new();
        s.push_str(&format!("source: {source}\n"));
        s.push_str(&format!(
            "rows: {}  (arrived={}/{})\n",
            self.total, self.arrived, self.total
        ));
        s.push_str(
            "\n--- 逐字母拟合（规则：单轴 axis > threshold；解释不了就试两轴带符号和） ---\n",
        );
        for (idx, (name, pos_label, neg_label)) in LETTERS.iter().enumerate() {
            let f = &self.letters[idx];
            if f.rule.is_none() {
                s.push_str(&format!(
                    "{name:6} 不可辨识：{}\n",
                    f.reason.as_deref().unwrap_or("-")
                ));
                continue;
            }
            // 警告只针对「**规则本身**有问题」（退化 / 证据不足）；
            // 「拟合出来但没全分对」不叫不可用——那是数据里的真实分歧，
            // 必须如实显示成 `1282/1283`（静默成「不可用」会把差 1 条的信息丢掉）。
            let warn = if f.degenerate {
                "  ⚠ 退化：把所有样本归到同一支 ⇒ 这条规则**不可用**"
            } else if !f.evidence.usable() {
                "  ⚠ 证据不足 ⇒ 这条规则**不可用**"
            } else {
                ""
            };
            let extra = match f.margin_deg {
                Some(m) => format!("  余量={m:.1}°"),
                None => String::new(),
            };
            s.push_str(&format!(
                "{name:6} ← {}   一致率 {}/{}  ({pos_label} {} / {neg_label} {})  证据={}{}{}\n",
                f.rule_text,
                f.agree_count,
                self.total,
                f.pos_count,
                f.neg_count,
                f.evidence.as_str(),
                extra,
                warn
            ));
        }
        if !self.holdout.is_empty() {
            s.push_str("\n--- 留出验证 ---\n");
            for (idx, agree, total) in &self.holdout {
                let name = LETTERS[*idx].0;
                s.push_str(&format!("{name:6} 留出一致率 {agree}/{total}\n"));
            }
        }
        s.push_str("\n--- turn（整圈标签） ---\n");
        s.push_str(&format!(
            "turn_zero_deg = {:?}  determined={:?}\n",
            self.turns.zero_deg, self.turns.determined
        ));
        for (axis, lo, hi, seen) in &self.turns.feasible {
            s.push_str(&format!(
                "  J{}: 可行零点区间 ({lo:.1}, {hi:.1}]（{seen} 个样本）\n",
                axis + 1
            ));
        }
        s.push_str(&format!(
            "turn_sign     = {}  determined={}\n",
            self.turns.sign, self.turns.sign_determined
        ));
        s.push_str("\n--- 一致率（拟合规则 vs 控制器 cfg） ---\n");
        for (idx, (name, _, _)) in LETTERS.iter().enumerate() {
            match self.per_letter[idx] {
                None => s.push_str(&format!("{name:6} = 规则不可用（不可辨识或退化）\n")),
                Some((a, t)) => s.push_str(&format!("{name:6} = {a}/{t}\n")),
            }
        }
        s.push_str(&format!(
            "branch(全部已拟合字母) = {}/{}\n",
            self.branch_ok, self.total
        ));
        if self.unevaluable > 0 {
            s.push_str(&format!(
                "⚠ 不可评估：{} 次比较因缺机构量（geo）被跳过（不计入一致率，也不当作负支）\n",
                self.unevaluable
            ));
        }
        s.push_str(&format!(
            "turn (J1/J4/J6) = {}/{}\n",
            self.turn_ok, self.total
        ));
        s.push_str("\n--- 结论 ---\n");
        if self.calibrated {
            s.push_str(
                "calibrated = true：三个字母都辨识得出来、100% 复现控制器 cfg、证据充分。\n",
            );
        } else {
            s.push_str("calibrated = false：还有字母不可辨识/证据不足（或缺 turn 样本）——\n");
            s.push_str("约定文件里**不要**写 \"calibrated\": true。\n还差：\n");
            for n in &self.needs {
                s.push_str(&format!("  - {n}\n"));
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth(cfg_rows: &[([f64; 6], &str)]) -> Vec<Sample> {
        cfg_rows
            .iter()
            .enumerate()
            .map(|(i, (j, cfg))| {
                let (letters, turns) = parse_cfg(cfg).expect("cfg");
                Sample {
                    id: format!("s{i}"),
                    j: *j,
                    letters,
                    turns,
                    arrived: Some(true),
                    geo: None,
                }
            })
            .collect()
    }

    #[test]
    fn parses_cfg_with_turns() {
        let (l, t) = parse_cfg("N U T, 0, 1, -1").expect("cfg");
        assert_eq!(l, [false, true, true]);
        assert_eq!(t, [0, 1, -1]);
        let (l2, _) = parse_cfg("F D B, 0, 0, 0").expect("cfg");
        assert_eq!(l2, [true, false, false]);
        assert!(parse_cfg("N U, 0, 0, 0").is_err());
    }

    #[test]
    fn a_single_class_letter_is_not_identifiable_not_guessed() {
        // 全是 N ⇒ front 不可辨识（不许编一条规则出来）
        let rows = synth(&[
            ([0.0; 6], "N U T, 0, 0, 0"),
            ([10.0, 0.0, 0.0, 0.0, 0.0, 0.0], "N U T, 0, 0, 0"),
        ]);
        let rep = fit(&rows, 0.0);
        assert_eq!(rep.letters[0].evidence, Evidence::NotIdentifiable);
        assert!(rep.letters[0].rule.is_none());
        assert!(!rep.calibrated);
        // 写出来的约定里 front 必须是 null（不许占位规则）
        assert!(rep.to_convention().front.is_none());
    }

    #[test]
    fn a_letter_that_follows_one_axis_is_fitted_to_that_axis() {
        // F/N 跟 J5 走（真机 330L 实测就是这个）
        let mut rows = Vec::new();
        for (j5, cfg) in [(-30.0, "N U T, 0, 0, 0"), (30.0, "F U T, 0, 0, 0")] {
            for j1 in [0.0, 45.0, -45.0] {
                let mut j = [0.0f64; 6];
                j[0] = j1;
                j[4] = j5;
                rows.push((j, cfg));
            }
        }
        let samples = synth(&rows.iter().map(|(j, c)| (*j, *c)).collect::<Vec<_>>());
        let rep = fit(&samples, 0.0);
        let r = rep.letters[0].rule.expect("front rule");
        assert_eq!(r.axis, 4, "F/N 应该拟合到 J5（轴下标 4），而不是 J1");
        assert_eq!(rep.letters[0].evidence, Evidence::Strong);
    }

    #[test]
    fn one_minority_sample_is_insufficient_not_calibrated() {
        // 只有 1 个反类样本 ⇒ 任何规则都能隔离它 ⇒ 证据不足、不许标 calibrated
        let mut rows = Vec::new();
        for j5 in [-30.0, 10.0, 20.0] {
            let mut j = [0.0f64; 6];
            j[4] = j5;
            rows.push((j, "N U T, 0, 0, 0"));
        }
        let mut j = [0.0f64; 6];
        j[4] = 60.0;
        rows.push((j, "F U T, 0, 0, 0"));
        let samples = synth(&rows.iter().map(|(j, c)| (*j, *c)).collect::<Vec<_>>());
        let rep = fit(&samples, 0.0);
        assert_eq!(rep.letters[0].evidence, Evidence::Insufficient);
        assert!(!rep.calibrated, "证据不足不许标 calibrated");
        // 证据不足的字母**不写进约定**（与 Python 版 usable() 一致）：
        // 写一条占位规则会让「请求支 T / 解被标成 B」这类误伤重演。
        // `--allow-partial` 放行的是「还能不能落文件」，不是「要不要写这条规则」。
        assert!(
            rep.to_convention().front.is_none(),
            "证据不足的字母必须写 null，不许占位"
        );
        // 但报告里必须点名缺什么（不许静默）
        assert!(
            rep.needs.iter().any(|n| n.contains("front")),
            "报告要点名需要补 {:?}",
            rep.needs
        );
    }

    #[test]
    fn deadband_is_emitted_so_the_knife_edge_letter_does_not_drop_true_solutions() {
        // docs/config.md §5：F/N 这类阈值正好在 0 的字母必须带死区
        let mut rows = Vec::new();
        for j5 in [-30.0, -10.0, 20.0, 40.0] {
            let mut j = [0.0f64; 6];
            j[4] = j5;
            let cfg = if j5 > 0.0 {
                "F U T, 0, 0, 0"
            } else {
                "N U T, 0, 0, 0"
            };
            rows.push((j, cfg));
        }
        let samples = synth(&rows.iter().map(|(j, c)| (*j, *c)).collect::<Vec<_>>());
        let rep = fit(&samples, 0.0);
        let conv = rep.to_convention();
        let r = conv.front.expect("front");
        assert!(
            (r.deadband_deg - 0.05).abs() < 1e-12,
            "死区必须是 0.05：{}",
            r.deadband_deg
        );
    }

    #[test]
    fn the_emitted_json_round_trips_through_from_json() {
        let mut rows = Vec::new();
        for (j5, cfg) in [
            (-30.0, "N U T, 0, 0, 0"),
            (30.0, "F U T, 0, 0, 0"),
            (-20.0, "N U T, 0, 0, 0"),
            (40.0, "F U T, 0, 0, 0"),
        ] {
            let mut j = [0.0f64; 6];
            j[4] = j5;
            rows.push((j, cfg));
        }
        let samples = synth(&rows.iter().map(|(j, c)| (*j, *c)).collect::<Vec<_>>());
        let rep = fit(&samples, 0.0);
        let json = rep.convention_json();
        let back = ConfigConvention::from_json(&json).expect("emitted json must parse back");
        assert_eq!(back.front.map(|r| r.axis), Some(4));
        assert_eq!(back.front.map(|r| r.deadband_deg), Some(0.05));
    }

    /// turn 零点：可行区间**含 0 时选 0**（最简约定），不含 0 时取中点。
    ///
    /// 这张表是「turn = round((j - zero)/360)」的逆推，两条都是可验证的：
    ///   · j=190, turn=1 ⇒ zero ∈ (-350, 10]  ⇒ **含 0** ⇒ 选 0
    ///   · j=190, turn=0 ⇒ zero ∈ (10, 370]   ⇒ 不含 0 ⇒ 取中点 190
    /// 第二条不是「缺点」，是数据本身说的：zero=0 时 190° 的 turn 就该是 1。
    #[test]
    fn turn_zero_prefers_zero_when_the_feasible_interval_contains_it() {
        let mut j = [0.0f64; 6];
        j[0] = 190.0;
        // 含 0 的区间 ⇒ 选 0
        let rows = synth(&[(j, "N U T, 1, 0, 0")]);
        let rep = fit(&rows, 0.0);
        assert_eq!(rep.turns.zero_deg[0], 0.0);
        assert!(rep.turns.determined[0]);

        // 不含 0 的区间 ⇒ 取中点（不许硬凑成 0）
        let rows = synth(&[(j, "N U T, 0, 0, 0")]);
        let rep = fit(&rows, 0.0);
        assert_eq!(rep.turns.zero_deg[0], 190.0);
        assert!(rep.turns.determined[0]);
    }

    /// 复合规则的阈值可以落在可行域**任何位置**，分类必须完全一致。
    ///
    /// 这条钉的是「阈值规范化不改判据」（2026-12-01）：原来的阈值取「观测值 ±1e-3」
    /// ⇒ 报出 `-90.0000024996` 这种数；规范化成区间中点整度后仍必须 100% 分对。
    /// 两个实现（Rust / `scripts/config_fit.py`）选的阈值可以不同（都在可行域里），
    /// **判据是分类结果一致，不是阈值数值一致**。
    #[test]
    fn composite_threshold_can_move_within_the_margin_without_changing_classification() {
        // U/D 由 (- J2 - J3) > thr 决定：构造一个宽余量的夹具
        let mut rows = Vec::new();
        // 关键：J2 与 J3 **各自**都分不开 U/D（最好只有 5/6），
        // 只有「+J2+J3」能 6/6 分开 ⇒ 逼出复合规则分支（否则单轴会先匹配上）。
        // 这正是真机 280L 的形状：U/D = `(- J2 - J3) > -90` 的复合规则。
        for (j2, j3, cfg) in [
            (30.0, -50.0, "N D T, 0, 0, 0"),
            (50.0, -90.0, "N D T, 0, 0, 0"),
            (-70.0, 90.0, "N U T, 0, 0, 0"),
            (-70.0, 30.0, "N D T, 0, 0, 0"),
            (-90.0, 90.0, "N D T, 0, 0, 0"),
            (-30.0, -90.0, "N D T, 0, 0, 0"),
        ] {
            let mut j = [0.0f64; 6];
            j[1] = j2;
            j[2] = j3;
            rows.push((j, cfg));
        }
        let samples = synth(&rows.iter().map(|(j, c)| (*j, *c)).collect::<Vec<_>>());
        let rep = fit(&samples, 0.0);
        let f = &rep.letters[1];
        let rule = f.rule.expect("up rule");
        // 必须是**复合**规则（两个轴都在用），否则说明单轴就分开了、夹具没逼出这条分支
        assert!(rule.axis2.is_some(), "夹具必须逼出复合规则，实际：{rule:?}");
        assert_eq!(f.agree_count, samples.len(), "必须 100% 分对");
        assert!(f.margin_deg.unwrap_or(-1.0) > 0.0, "余量必须为正");
        // 无论选了哪两个轴，阈值都必须落在**它自己那条规则的**可行域里
        let a2 = rule.axis2.unwrap();
        let val = |s: &Sample| rule.gain * s.j[rule.axis] + rule.gain2 * s.j[a2];
        let neg_max = samples
            .iter()
            .filter(|s| !s.letters[1])
            .map(&val)
            .fold(f64::NEG_INFINITY, f64::max);
        let pos_min = samples
            .iter()
            .filter(|s| s.letters[1])
            .map(&val)
            .fold(f64::INFINITY, f64::min);
        assert!(
            rule.threshold > neg_max && rule.threshold < pos_min,
            "阈值 {} 必须落在 ({neg_max}, {pos_min}) 内",
            rule.threshold
        );
        // 关键断言：阈值**挪到区间任意位置**，分类都不变（这就是「规范化不改判据」）
        for probe in [neg_max + 1e-6, (neg_max + pos_min) / 2.0, pos_min - 1e-6] {
            let agree = samples
                .iter()
                .filter(|s| (val(s) > probe) == s.letters[1])
                .count();
            assert_eq!(agree, samples.len(), "阈值挪到 {probe} 后分类必须不变");
        }
    }

    #[test]
    fn geometry_rule_is_preferred_for_up_down_when_the_model_gives_it() {
        // U/D 用机构量（elbow_angle_deg）⇒ 阈值是结构零 ⇒ 零拟合参数
        let mut rows = Vec::new();
        for (elbow, cfg) in [(-40.0, "N D T, 0, 0, 0"), (40.0, "N U T, 0, 0, 0")] {
            for j1 in [0.0, 30.0, -30.0] {
                let mut j = [0.0f64; 6];
                j[0] = j1;
                rows.push((j, cfg, elbow));
            }
        }
        let mut samples = synth(&rows.iter().map(|(j, c, _)| (*j, *c)).collect::<Vec<_>>());
        // 手工塞 geo（等价于 attach_geometry 用模型算）
        for (s, (_, _, elbow)) in samples.iter_mut().zip(rows.iter()) {
            let mut m = BTreeMap::new();
            m.insert("elbow_angle_deg".to_string(), *elbow);
            s.geo = Some(m);
        }
        let rep = fit(&samples, 0.0);
        let r = rep.letters[1].rule.expect("up rule");
        assert_eq!(r.quantity, Some(Quantity::ElbowAngleDeg));
        assert_eq!(r.threshold, 0.0, "机构量规则的阈值必须是结构零");
    }

    #[test]
    fn attach_geometry_merges_multiple_quantities_instead_of_overwriting() {
        let mut samples = synth(&[([0.0; 6], "N U T, 0, 0, 0")]);
        attach_geometry(&mut samples, "elbow_angle_deg", |_| Some(12.5));
        attach_geometry(&mut samples, "reach_mm", |_| Some(345.0));
        let geo = samples[0].geo.as_ref().expect("geo attached");
        assert_eq!(geo.get("elbow_angle_deg"), Some(&12.5));
        assert_eq!(geo.get("reach_mm"), Some(&345.0));
    }

    #[test]
    fn rule_value_reports_missing_geometry_as_none_not_nan() {
        let mut samples = synth(&[([0.0; 6], "N U T, 0, 0, 0")]);
        let rule = LetterRule {
            axis: 0,
            gain: 1.0,
            axis2: None,
            gain2: 1.0,
            threshold: 0.0,
            quantity: Some(Quantity::ElbowAngleDeg),
            deadband_deg: 0.0,
        };
        assert_eq!(rule_value(&rule, &samples[0]), None);
        attach_geometry(&mut samples, "elbow_angle_deg", |_| Some(5.0));
        assert_eq!(rule_value(&rule, &samples[0]), Some(5.0));
    }

    #[test]
    fn missing_geometry_sample_is_not_counted_as_negative_branch_in_holdout() {
        // 前 3 条是 D，后 9 条是 U；index0（D）缺机构量。
        // holdout=0.1 的少数类分层会把 index0 留到 test，而 train 全有 geo
        // ⇒ train 拟出机构量规则（quantity=ElbowAngleDeg），test 里的 index0 不可评估。
        let mut rows: Vec<([f64; 6], &str)> = Vec::new();
        for _ in 0..3 {
            rows.push(([0.0; 6], "N D T, 0, 0, 0"));
        }
        for _ in 0..9 {
            rows.push(([0.0; 6], "N U T, 0, 0, 0"));
        }
        let mut samples = synth(&rows);
        for (i, s) in samples.iter_mut().enumerate() {
            let elbow = match i {
                0 => None,
                1 | 2 => Some(-40.0),
                _ => Some(40.0),
            };
            if let Some(v) = elbow {
                attach_geometry(std::slice::from_mut(s), "elbow_angle_deg", |_| Some(v));
            }
        }
        let rep = fit(&samples, 0.1);
        let up = rep
            .holdout
            .iter()
            .find(|(idx, _, _)| *idx == 1)
            .expect("up holdout");
        // index0 缺 geo ⇒ 不可评估：既不算 agree（旧 NaN 会因 false==false 被算成答对），
        // 也不算负支；只有 index1 可评估且答对。
        assert_eq!(*up, (1, 1, 2), "缺 geo 样本不得被计入 agree/负支");
        assert!(rep.unevaluable >= 1, "不可评估必须被计数");
        assert!(
            rep.report_text("t").contains("不可评估"),
            "报告必须点名不可评估：\n{}",
            rep.report_text("t")
        );
    }
}
