//! `rgx g24 interop`：**位姿互导判定器**（G2.4 的判定层，Rust 侧）。
//!
//! 门原文（`docs/acceptance-gates.md` G2.4）：自研复建工位与 RG 位姿
//! **互导误差 ≤0.5mm / 0.1°**。
//!
//! 本模块吃两份帧表 JSON（schema `rgx/g24-frames/v0.1`）：
//! - **我方**：`rgx scene frames` 从自研场景（glTF）算出来的帧表；
//! - **RG 侧**：`scripts/frw_frames_extract.py` 从 `.frw` 布局层抽的帧表
//!   （或 `scripts/g24_merge_layers.py` 合并控制器 `$MNUFRAME` 后的参考表）。
//!
//! ## 口径
//!
//! - 位置：欧氏距离（mm）；姿态：测地角 `acos((tr(RaᵀRb)-1)/2)`（度）。
//! - 姿态口径 **FANUC `R = Rz(R)·Ry(P)·Rx(W)`**（`W` 绕 X、`R` 绕 Z）——
//!   矩阵来自 `rgx_kin::pose`（口径唯一实现），本文件不自带公式。
//! - 逐帧判定，**不平均稀释**：任一帧超门 ⇒ FAIL。
//!
//! ## 三态判定（不许假绿）
//!
//! | 结论 | 含义 |
//! |---|---|
//! | `PASS` | 全部帧都在门内 |
//! | `FAIL` | 有帧超门，或有帧只在一侧出现（`UNMATCHED`） |
//! | `INCOMPLETE` | 没有超门，但**有帧不可比**（记录含 `NaN` ⇒ `PARTIAL`）或一帧都没比上 |
//!
//! ⚠ 为什么要有 `INCOMPLETE`：RG 侧 `.frw` 的 `UserFrame` 有半值记录（只填了
//! `FrameX..FrameR` 的一部分）。若把 `PARTIAL` 当成「通过」，那么「7 帧里只有 1 帧
//! 可比」也会报 PASS —— 那是假绿（12-13 实测正是这个形态：6 帧半值、1 帧完整）。
//!
//! ## 加固（issue #172）
//!
//! - **`--tol` 必须非负有限**：`NaN`/`±inf` 会让 `delta > tol` 恒假 ⇒ 差异被静默放过
//!   （exit 0 假绿）；负容差没有意义 ⇒ 一律 `exit 3`，且**在读输入之前**就拒。
//!   `merge_layers` 入口同样防御（直接调 API 也拒）。
//! - **布局层帧名唯一**：同名重复帧（以及空名）必须显式报错，不许静默进 `merged.json`。
//! - **原子落盘**：`merge --out` 与 `interop --json` 走「同目录唯一临时文件 → 写入 →
//!   `sync_all` → `rename` 替换」；失败删临时文件并**保留旧目标字节**，目标不是常规
//!   文件（目录等）先拒。成功路径的 JSON 字节、退出码、stdout 文案不变。

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use rgx_kin::pose::{Pose, rotation_angle_deg};

/// 帧表里的一帧（`xyzwpr` 里的 `NaN` = 该分量缺 ⇒ 不可比）。
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// 帧名（两侧按名字配对）。
    pub name: String,
    /// `[X, Y, Z, W, P, R]`（mm / deg）。
    pub xyzwpr: [f64; 6],
}

/// 一份帧表。
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSet {
    /// 帧（按名字排序）。
    pub frames: Vec<Frame>,
    /// 来源说明（文件路径 / 合成夹具名）。
    pub source: String,
}

/// 逐帧结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// 在门内。
    Ok,
    /// 超门。
    Over,
    /// 记录含缺值（`NaN`）⇒ 不可比。
    Partial,
    /// 只在一侧出现。
    Unmatched,
}

impl Status {
    /// 报告里的字符串（与 `scripts/g24_interop.py` 同名，便于两套实现对拍）。
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Over => "OVER",
            Status::Partial => "PARTIAL",
            Status::Unmatched => "UNMATCHED",
        }
    }
}

/// 整体结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 全过。
    Pass,
    /// 有超门 / 有单边帧。
    Fail,
    /// 没超门，但有帧不可比（或一帧都没比上）。
    Incomplete,
}

impl Verdict {
    /// 报告里的字符串。
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::Incomplete => "INCOMPLETE",
        }
    }

    /// 退出码：0 = PASS，1 = FAIL，2 = INCOMPLETE。
    pub fn exit_code(self) -> u8 {
        match self {
            Verdict::Pass => 0,
            Verdict::Fail => 1,
            Verdict::Incomplete => 2,
        }
    }
}

/// 逐帧报告行。
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// 帧名。
    pub name: String,
    /// 结论。
    pub status: Status,
    /// 位置差（mm）；不可比时为 `None`。
    pub d_mm: Option<f64>,
    /// 姿态差（度）；不可比时为 `None`。
    pub d_deg: Option<f64>,
    /// 说明（`PARTIAL` / `UNMATCHED` 时有）。
    pub detail: Option<String>,
}

/// 一份互导报告。
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// 位置门（mm）。
    pub gate_mm: f64,
    /// 姿态门（度）。
    pub gate_deg: f64,
    /// 逐帧行。
    pub rows: Vec<Row>,
    /// 最差位置差（mm）。
    pub worst_mm: f64,
    /// 最差姿态差（度）。
    pub worst_deg: f64,
    /// 整体结论。
    pub verdict: Verdict,
}

impl Report {
    /// 报告 JSON（schema `rgx/g24-interop/v0.1`，字段名与 `scripts/g24_interop.py` 同款
    /// ⇒ 两套独立实现可以对拍同一份报告）。
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "rgx/g24-interop/v0.1",
            "gate_mm": self.gate_mm,
            "gate_deg": self.gate_deg,
            "frames": self.rows.iter().map(|r| {
                let mut obj = serde_json::Map::new();
                obj.insert("name".into(), serde_json::Value::String(r.name.clone()));
                obj.insert("status".into(), serde_json::Value::String(r.status.as_str().into()));
                if let Some(v) = r.d_mm {
                    obj.insert("d_mm".into(), serde_json::Value::from(v));
                }
                if let Some(v) = r.d_deg {
                    obj.insert("d_deg".into(), serde_json::Value::from(v));
                }
                if let Some(d) = &r.detail {
                    obj.insert("detail".into(), serde_json::Value::String(d.clone()));
                }
                serde_json::Value::Object(obj)
            }).collect::<Vec<_>>(),
            "worst_mm": self.worst_mm,
            "worst_deg": self.worst_deg,
            "verdict": self.verdict.as_str(),
        })
    }
}

/// 把 Python 写出的非标准 JSON 字面量（裸 `NaN` / `Infinity` / `-Infinity` /
/// `+Infinity`）换成 `null`（JSON 标准没有这些字面量，但
/// `scripts/frw_frames_extract.py` 会写出 `NaN` ⇒ 标准 JSON 解析器读不了）。
///
/// - **只处理双引号字符串外**的裸 token：字符串内的 `"UF:NaN-JIG"`、说明文字等
///   必须逐字保留（否则帧名会被静默篡改成 `UF:null-JIG`）。
/// - 只替换**独立 token**（前后不是字母/数字/下划线/点），免得误伤名字里的片段。
/// - 同时识别 `±Infinity`（`-Infinity` 必须整段吃掉，不能留下 `-null`）。
fn sanitize_nan(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                let len = utf8_len(b);
                out.push_str(&text[i..i + len]);
                i += len;
                escaped = false;
                continue;
            }
            match b {
                b'\\' => {
                    out.push('\\');
                    i += 1;
                    escaped = true;
                }
                b'"' => {
                    out.push('"');
                    i += 1;
                    in_string = false;
                }
                _ => {
                    let len = utf8_len(b);
                    out.push_str(&text[i..i + len]);
                    i += len;
                }
            }
            continue;
        }
        if b == b'"' {
            out.push('"');
            i += 1;
            in_string = true;
            continue;
        }
        if let Some(len) = nonfinite_literal_len(bytes, i) {
            out.push_str("null");
            i += len;
            continue;
        }
        // 逐字符推进（UTF-8 多字节按字符长度整体拷贝）。
        let ch_len = utf8_len(bytes[i]);
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out
}

/// 若 `bytes[i..]` 起始是一个独立的非有限字面量 token，返回其字节长度。
fn nonfinite_literal_len(bytes: &[u8], i: usize) -> Option<usize> {
    const TOKENS: [&[u8]; 4] = [b"-Infinity", b"+Infinity", b"Infinity", b"NaN"];
    let before_ok = i == 0 || !is_word_byte(bytes[i - 1]);
    if !before_ok {
        return None;
    }
    for token in TOKENS {
        if bytes[i..].starts_with(token) {
            let after = i + token.len();
            let after_ok = after >= bytes.len() || !is_word_byte(bytes[after]);
            if after_ok {
                return Some(token.len());
            }
        }
    }
    None
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.'
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

/// 读一份帧表 JSON。
pub fn load_frames(path: &Path) -> Result<FrameSet, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("读 {} 失败：{e}", path.display()))?;
    let doc: serde_json::Value = serde_json::from_str(&sanitize_nan(&text))
        .map_err(|e| format!("解析 {} 失败：{e}", path.display()))?;
    let frames_value = doc
        .get("frames")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{} 里没有 frames 数组", path.display()))?;
    let mut frames: Vec<Frame> = Vec::with_capacity(frames_value.len());
    for item in frames_value {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("{} 里有一帧缺 name", path.display()))?
            .to_string();
        let arr = item
            .get("xyzwpr")
            .and_then(|v| v.as_array())
            .ok_or_else(|| format!("{} 里 {name} 缺 xyzwpr", path.display()))?;
        if arr.len() != 6 {
            return Err(format!(
                "{} 里 {name} 的 xyzwpr 有 {} 个数（要 6 个）",
                path.display(),
                arr.len()
            ));
        }
        let mut pose = [f64::NAN; 6];
        for (k, cell) in arr.iter().enumerate() {
            // `null`（= 原 NaN）与非数一律当「缺」⇒ 不可比。
            pose[k] = cell.as_f64().unwrap_or(f64::NAN);
        }
        frames.push(Frame { name, xyzwpr: pose });
    }
    frames.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(FrameSet {
        frames,
        source: path.display().to_string(),
    })
}

/// 逐帧比较两份帧表。
///
/// 校验：`gate_mm`/`gate_deg` 必须是有限非负数；两份帧表里都不得有同名重复帧
/// （重复帧必须显式报错，不能由 `BTreeMap::collect` 静默覆写掉一帧）。
pub fn compare(a: &FrameSet, b: &FrameSet, gate_mm: f64, gate_deg: f64) -> Result<Report, String> {
    if !gate_mm.is_finite() || gate_mm < 0.0 {
        return Err(format!("gate_mm 必须是非负有限数（收到 {gate_mm}）"));
    }
    if !gate_deg.is_finite() || gate_deg < 0.0 {
        return Err(format!("gate_deg 必须是非负有限数（收到 {gate_deg}）"));
    }
    let left = index_unique_frames(a)?;
    let right = index_unique_frames(b)?;
    let mut rows: Vec<Row> = Vec::new();
    let mut worst_mm = 0.0f64;
    let mut worst_deg = 0.0f64;
    for name in left
        .keys()
        .chain(right.keys())
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
    {
        let (Some(fa), Some(fb)) = (left.get(name), right.get(name)) else {
            rows.push(Row {
                name: name.to_string(),
                status: Status::Unmatched,
                d_mm: None,
                d_deg: None,
                detail: Some("只在一侧出现".to_string()),
            });
            continue;
        };
        if fa
            .xyzwpr
            .iter()
            .chain(fb.xyzwpr.iter())
            .any(|v| !v.is_finite())
        {
            rows.push(Row {
                name: name.to_string(),
                status: Status::Partial,
                d_mm: None,
                d_deg: None,
                detail: Some("记录含非有限值（NaN/Inf），不可比".to_string()),
            });
            continue;
        }
        let pa = [fa.xyzwpr[0], fa.xyzwpr[1], fa.xyzwpr[2]];
        let pb = [fb.xyzwpr[0], fb.xyzwpr[1], fb.xyzwpr[2]];
        let d_mm =
            ((pa[0] - pb[0]).powi(2) + (pa[1] - pb[1]).powi(2) + (pa[2] - pb[2]).powi(2)).sqrt();
        let pose_a = Pose::new(
            fa.xyzwpr[0],
            fa.xyzwpr[1],
            fa.xyzwpr[2],
            fa.xyzwpr[3],
            fa.xyzwpr[4],
            fa.xyzwpr[5],
        );
        let pose_b = Pose::new(
            fb.xyzwpr[0],
            fb.xyzwpr[1],
            fb.xyzwpr[2],
            fb.xyzwpr[3],
            fb.xyzwpr[4],
            fb.xyzwpr[5],
        );
        let d_deg = rotation_angle_deg(&pose_a, &pose_b);
        worst_mm = worst_mm.max(d_mm);
        worst_deg = worst_deg.max(d_deg);
        let ok = d_mm <= gate_mm && d_deg <= gate_deg;
        rows.push(Row {
            name: name.to_string(),
            status: if ok { Status::Ok } else { Status::Over },
            d_mm: Some(d_mm),
            d_deg: Some(d_deg),
            detail: None,
        });
    }
    let has_over = rows.iter().any(|r| r.status == Status::Over);
    let has_unmatched = rows.iter().any(|r| r.status == Status::Unmatched);
    let has_partial = rows.iter().any(|r| r.status == Status::Partial);
    let compared = rows
        .iter()
        .filter(|r| r.status == Status::Ok || r.status == Status::Over)
        .count();
    let verdict = if has_over || has_unmatched {
        Verdict::Fail
    } else if has_partial || compared == 0 {
        Verdict::Incomplete
    } else {
        Verdict::Pass
    };
    Ok(Report {
        gate_mm,
        gate_deg,
        rows,
        worst_mm,
        worst_deg,
        verdict,
    })
}

/// 建立按帧名索引的映射；同名重复帧显式报错，不静默覆写。
fn index_unique_frames(set: &FrameSet) -> Result<BTreeMap<&str, &Frame>, String> {
    let mut map: BTreeMap<&str, &Frame> = BTreeMap::new();
    let mut duplicates: Vec<&str> = Vec::new();
    for frame in &set.frames {
        if map.insert(frame.name.as_str(), frame).is_some()
            && !duplicates.contains(&frame.name.as_str())
        {
            duplicates.push(frame.name.as_str());
        }
    }
    if !duplicates.is_empty() {
        duplicates.sort_unstable();
        return Err(format!(
            "帧表 {} 里有同名重复帧：{}（拒绝静默覆写）",
            set.source,
            duplicates.join("、")
        ));
    }
    Ok(map)
}

/// `rgx g24 merge --layout <frames.json> --controller <mnuframe.json> --out <merged.json>`
///
/// 把 RG 的**布局层**（`.frw` 的 `UserFrame`）与**控制器层**（`$MNUFRAME`）合成一份
/// 参考帧表：
///
/// - 两侧都有的分量 ⇒ 必须一致（超出容差就报错，**不许合并**）；
/// - 只有一侧有的分量 ⇒ 取那一侧（典型：`.frw` 的 `FrameP` 是半值 `NaN`，控制器侧是 `0.0`）；
/// - 只在布局层有的帧（`.frw` 独有）⇒ 原样保留。
///
/// 输入格式：
/// - `--layout`：`scripts/frw_frames_extract.py` 的输出（`frames[].xyzwpr` 可含 `NaN`）；
/// - `--controller`：`{"1": {"X":…, "Y":…, "Z":…, "W":…, "P":…, "R":…}, …}`（按帧号）。
///
/// 退出码：`0` = 合并成功（且两侧一致），`1` = 两侧不一致，`3` = 输入/用法错误。
pub fn run_merge(args: &[&str]) -> ExitCode {
    let mut layout: Option<&str> = None;
    let mut controller: Option<&str> = None;
    let mut out: Option<&str> = None;
    let mut tol = 1e-6f64;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--layout" => {
                i += 1;
                match args.get(i) {
                    Some(v) => layout = Some(v),
                    None => {
                        eprintln!("--layout needs a frames JSON path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--controller" => {
                i += 1;
                match args.get(i) {
                    Some(v) => controller = Some(v),
                    None => {
                        eprintln!("--controller needs a $MNUFRAME JSON path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--out" => {
                i += 1;
                match args.get(i) {
                    Some(v) => out = Some(v),
                    None => {
                        eprintln!("--out needs a JSON path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--tol" => {
                i += 1;
                let Some(raw) = args.get(i) else {
                    eprintln!("--tol needs a number");
                    return ExitCode::from(3);
                };
                let Ok(v) = raw.parse::<f64>() else {
                    eprintln!("FAIL --tol 必须是一个数字（收到 {raw}）");
                    return ExitCode::from(3);
                };
                // 非负有限：NaN/±inf 会让冲突判定恒假（假绿），负容差无意义。
                if !v.is_finite() || v < 0.0 {
                    eprintln!("FAIL --tol 必须是非负有限数（收到 {raw}）");
                    return ExitCode::from(3);
                }
                tol = v;
            }
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx g24 merge --layout <frames.json> --controller <mnuframe.json> --out <merged.json> [--tol 1e-6]"
                );
                return ExitCode::from(3);
            }
        }
        i += 1;
    }
    let (Some(layout), Some(controller)) = (layout, controller) else {
        eprintln!(
            "usage: rgx g24 merge --layout <frames.json> --controller <mnuframe.json> --out <merged.json> [--tol 1e-6]"
        );
        return ExitCode::from(3);
    };
    let layout_set = match load_frames(Path::new(layout)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    };
    if layout_set.frames.is_empty() {
        eprintln!("FAIL {layout} 里没有帧");
        return ExitCode::from(3);
    }
    let ctrl_text = match std::fs::read_to_string(controller) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("FAIL 读 {controller} 失败：{e}");
            return ExitCode::from(3);
        }
    };
    let ctrl_doc: serde_json::Value = match serde_json::from_str(&sanitize_nan(&ctrl_text)) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL 解析 {controller} 失败：{e}");
            return ExitCode::from(3);
        }
    };
    let Some(layout_raw) = layout_raw_frames(Path::new(layout)) else {
        eprintln!("FAIL {layout} 里没有 frames 数组");
        return ExitCode::from(3);
    };
    // 布局层帧名必须唯一（与 `index_unique_frames` 同口径）：空名/同名重复帧不许进 merged。
    if let Err(e) = check_layout_frame_names(&layout_raw, layout) {
        eprintln!("FAIL {e}");
        return ExitCode::from(3);
    }

    let (merged, stats, conflicts) = match merge_layers(&layout_raw, &ctrl_doc, tol) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    };
    if !conflicts.is_empty() {
        for c in &conflicts {
            eprintln!("FAIL {c}");
        }
        eprintln!("FAIL 布局层与控制器层不一致（{conflicts:?}）⇒ 不合并");
        return ExitCode::from(1);
    }
    let doc = serde_json::json!({
        "schema": "rgx/g24-frames/v0.1",
        "source": format!("merge(layout={layout}, controller={controller})"),
        "convention": "FANUC XYZWPR，R = Rz(R)·Ry(P)·Rx(W)（W 绕 X、R 绕 Z）；单位 mm/deg",
        "frames": merged,
    });
    if let Some(path) = out {
        let text =
            serde_json::to_string_pretty(&doc).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
        if let Err(e) = atomic_write_file(Path::new(path), format!("{text}\n").as_bytes()) {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    }
    println!(
        "merged frames={} filled={} overlap_checked={} worst_delta={:.9} tol={}",
        stats.frames, stats.filled, stats.checked, stats.worst_delta, tol
    );
    ExitCode::SUCCESS
}

/// 合并统计。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MergeStats {
    /// 合并后的帧数。
    pub frames: usize,
    /// 从控制器层补上的分量数。
    pub filled: usize,
    /// 两侧都有值（因而做了逐分量比对）的分量数。
    pub checked: usize,
    /// 两侧一致时的最大偏差。
    pub worst_delta: f64,
}

/// 合并布局层与控制器层。
///
/// - 两侧都有值的分量：必须一致（超容差 ⇒ 记一条冲突，**不许合并**）；
/// - 只有一侧有值的分量：取那一侧；
/// - 布局层独有（控制器层没有该帧号）的帧：原样保留。
///
/// 返回 `(合并后的帧, 统计, 冲突列表)`；冲突非空 ⇒ 调用方必须判 FAIL。
///
/// `tol` 必须是非负有限数：直接调本函数（绕过 CLI 参数校验）时也拒，
/// 否则 `NaN`/`±inf` 会让 `delta > tol` 恒假 ⇒ 差异被静默放过（假绿）。
fn validate_controller_layer(ctrl_doc: &serde_json::Value) -> Result<(), String> {
    let obj = ctrl_doc.as_object().ok_or_else(|| {
        format!(
            "控制器层 JSON 顶层必须是对象（帧号 → {{X,Y,Z,W,P,R}}），实际是 {}",
            frame_json_kind_for_merge(ctrl_doc)
        )
    })?;
    if obj.is_empty() {
        return Err("控制器层 JSON 没有任何帧条目（空对象拒绝静默 no-op）".to_string());
    }
    for (key, val) in obj {
        let frame_no: i64 = key
            .parse()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or_else(|| format!("控制器层键 {key:?} 不是非负整数帧号"))?;
        let entry = val.as_object().ok_or_else(|| {
            format!(
                "控制器帧 {frame_no} 必须是对象 {{X,Y,Z,W,P,R}}，实际是 {}",
                frame_json_kind_for_merge(val)
            )
        })?;
        for field in ["X", "Y", "Z", "W", "P", "R"] {
            let v = entry
                .get(field)
                .ok_or_else(|| format!("控制器帧 {frame_no} 缺分量 {field}（必须六分量齐全）"))?;
            if v.as_f64().is_none_or(|f| !f.is_finite()) {
                return Err(format!(
                    "控制器帧 {frame_no} 分量 {field} 必须是有限数字（实际 {v}）"
                ));
            }
        }
    }
    Ok(())
}

fn frame_json_kind_for_merge(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "布尔",
        serde_json::Value::Number(_) => "数字",
        serde_json::Value::String(_) => "字符串",
        serde_json::Value::Array(_) => "数组",
        serde_json::Value::Object(_) => "对象",
    }
}

pub fn merge_layers(
    layout_raw: &[serde_json::Value],
    ctrl_doc: &serde_json::Value,
    tol: f64,
) -> Result<(Vec<serde_json::Value>, MergeStats, Vec<String>), String> {
    if !tol.is_finite() || tol < 0.0 {
        return Err(format!("tol 必须是非负有限数（收到 {tol}）"));
    }
    validate_controller_layer(ctrl_doc)?;
    let mut merged: Vec<serde_json::Value> = Vec::new();
    let mut conflicts: Vec<String> = Vec::new();
    let mut stats = MergeStats::default();
    for frame in layout_raw {
        let mut obj = frame.clone();
        let name = frame["name"].as_str().unwrap_or("").to_string();
        let frame_num = frame["frame_num"].as_i64();
        let mut pose: Vec<f64> = frame["xyzwpr"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(f64::NAN)).collect())
            .unwrap_or_else(|| vec![f64::NAN; 6]);
        if pose.len() != 6 {
            pose = vec![f64::NAN; 6];
        }
        if let Some(n) = frame_num
            && let Some(ctrl) = ctrl_doc.get(n.to_string())
        {
            let keys = ["X", "Y", "Z", "W", "P", "R"];
            for (k, key) in keys.iter().enumerate() {
                let Some(value) = ctrl.get(*key).and_then(|v| v.as_f64()) else {
                    continue;
                };
                if pose[k].is_nan() {
                    pose[k] = value;
                    stats.filled += 1;
                } else {
                    let delta = (pose[k] - value).abs();
                    stats.worst_delta = stats.worst_delta.max(delta);
                    stats.checked += 1;
                    if delta > tol {
                        conflicts.push(format!(
                            "{name} 分量 {key}: 布局层 {} vs 控制器层 {}（Δ {:.6} > 容差 {tol}）",
                            pose[k], value, delta
                        ));
                    }
                }
            }
        }
        obj["xyzwpr"] =
            serde_json::Value::Array(pose.iter().map(|v| serde_json::Value::from(*v)).collect());
        merged.push(obj);
    }
    stats.frames = merged.len();
    Ok((merged, stats, conflicts))
}

/// 布局层帧名唯一性校验（与 `index_unique_frames` 同口径，外加空名）。
///
/// 同名重复帧必须显式报错：它们会静默进入 `merged.json`，违反帧名唯一口径。
fn check_layout_frame_names(layout_raw: &[serde_json::Value], source: &str) -> Result<(), String> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut duplicates: Vec<&str> = Vec::new();
    let mut empty = 0usize;
    for frame in layout_raw {
        let name = frame.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() {
            empty += 1;
            continue;
        }
        if !seen.insert(name) && !duplicates.contains(&name) {
            duplicates.push(name);
        }
    }
    if empty > 0 {
        return Err(format!(
            "{source} 里有 {empty} 个空名帧（拒绝：帧名必须唯一且非空）"
        ));
    }
    if !duplicates.is_empty() {
        duplicates.sort_unstable();
        return Err(format!(
            "{source} 里有同名重复帧：{}（拒绝静默覆写）",
            duplicates.join("、")
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------- 原子落盘

static G24_SIDECAR_NONCE: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件路径（时间戳 + pid + 原子计数器，不覆盖现有文件）。
fn unique_sidecar(dest: &Path, file_name: &str, stamp: u128) -> PathBuf {
    loop {
        let nonce = G24_SIDECAR_NONCE.fetch_add(1, Ordering::Relaxed);
        let candidate = dest.with_file_name(format!(
            ".{file_name}.tmp-{stamp}-{}-{nonce}",
            std::process::id()
        ));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
}

/// 原子写单个文件：同目录唯一临时文件（`create_new` + 写入全量字节 + `sync_all`）
/// → `rename` 替换目标。
///
/// - 目标不是常规文件（目录/符号链接等）⇒ 先拒，不动任何字节；
/// - 写/同步/发布任一步失败 ⇒ 删掉本次临时文件并**保留旧目标字节**。
fn atomic_write_file(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    atomic_write_file_with(dest, bytes, |from, to| std::fs::rename(from, to))
}

/// `atomic_write_file` 的可注入版本（测试用：注入 `rename` 失败）。
fn atomic_write_file_with<R>(dest: &Path, bytes: &[u8], mut rename: R) -> Result<(), String>
where
    R: FnMut(&Path, &Path) -> std::io::Result<()>,
{
    let file_name = dest
        .file_name()
        .ok_or_else(|| format!("写 {} 失败：输出路径没有文件名", dest.display()))?
        .to_string_lossy()
        .into_owned();
    // 预检 ①：父目录必须存在且是目录（不自动创建，与旧行为一致）。
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        match std::fs::metadata(parent) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "写 {} 失败：父路径 {} 不是目录",
                    dest.display(),
                    parent.display()
                ));
            }
            Err(e) => {
                return Err(format!(
                    "写 {} 失败：检查父目录 {} 失败：{e}",
                    dest.display(),
                    parent.display()
                ));
            }
        }
    }
    // 预检 ②：目标要么不存在，要么是常规文件（目录等先拒）。
    match std::fs::symlink_metadata(dest) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => {
            return Err(format!(
                "写 {} 失败：目标路径不是常规文件，拒绝覆盖",
                dest.display()
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!("写 {} 失败：检查目标路径失败：{e}", dest.display()));
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // ① 同目录唯一临时文件（`create_new` 独占 ⇒ 同名绝不覆盖）。
    let mut tmp = unique_sidecar(dest, &file_name, stamp);
    let mut f = loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                tmp = unique_sidecar(dest, &file_name, stamp);
            }
            Err(e) => {
                return Err(format!(
                    "写 {} 失败：创建临时文件 {} 失败：{e}",
                    dest.display(),
                    tmp.display()
                ));
            }
        }
    };
    // ② 写入全量字节并 `sync_all`；失败 ⇒ 删临时文件，旧目标原样保留。
    let write_res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "写 {} 失败：写临时文件 {} 失败：{e}",
            dest.display(),
            tmp.display()
        ));
    }
    // ③ 发布：rename 替换目标；失败 ⇒ 删临时文件，旧目标字节原样保留。
    if let Err(e) = rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("写 {} 失败：发布失败：{e}", dest.display()));
    }
    Ok(())
}

/// 读布局层帧表的**原始 JSON 帧**（保留 `id`/`frame_num`/`group` 等附加字段）。
fn layout_raw_frames(path: &Path) -> Option<Vec<serde_json::Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&sanitize_nan(&text)).ok()?;
    doc.get("frames")?.as_array().cloned()
}

/// `rgx g24 interop --ours <a.json> --rg <b.json> [--gate-mm 0.5] [--gate-deg 0.1] [--json <out.jsonl>]`
///
/// 退出码：`0` = PASS，`1` = FAIL，`2` = INCOMPLETE，`3` = 输入/用法错误。
pub fn run(args: &[&str]) -> ExitCode {
    let mut ours: Option<&str> = None;
    let mut rg: Option<&str> = None;
    let mut gate_mm = 0.5f64;
    let mut gate_deg = 0.1f64;
    let mut json_out: Option<&str> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--ours" => {
                i += 1;
                match args.get(i) {
                    Some(v) => ours = Some(v),
                    None => {
                        eprintln!("--ours needs a frames JSON path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--rg" => {
                i += 1;
                match args.get(i) {
                    Some(v) => rg = Some(v),
                    None => {
                        eprintln!("--rg needs a frames JSON path");
                        return ExitCode::from(3);
                    }
                }
            }
            "--gate-mm" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => gate_mm = v,
                    None => {
                        eprintln!("--gate-mm needs a number");
                        return ExitCode::from(3);
                    }
                }
            }
            "--gate-deg" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<f64>().ok()) {
                    Some(v) => gate_deg = v,
                    None => {
                        eprintln!("--gate-deg needs a number");
                        return ExitCode::from(3);
                    }
                }
            }
            "--json" => {
                i += 1;
                match args.get(i) {
                    Some(v) => json_out = Some(v),
                    None => {
                        eprintln!("--json needs an output path");
                        return ExitCode::from(3);
                    }
                }
            }
            other => {
                eprintln!("unknown argument {other}");
                eprintln!(
                    "usage: rgx g24 interop --ours <a.json> --rg <b.json> [--gate-mm 0.5] [--gate-deg 0.1] [--json <out.jsonl>]"
                );
                return ExitCode::from(3);
            }
        }
        i += 1;
    }
    let (Some(ours), Some(rg)) = (ours, rg) else {
        eprintln!(
            "usage: rgx g24 interop --ours <a.json> --rg <b.json> [--gate-mm 0.5] [--gate-deg 0.1] [--json <out.jsonl>]"
        );
        return ExitCode::from(3);
    };
    let ours_set = match load_frames(Path::new(ours)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    };
    let rg_set = match load_frames(Path::new(rg)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    };
    let report = match compare(&ours_set, &rg_set, gate_mm, gate_deg) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    };
    for row in &report.rows {
        match (row.d_mm, row.d_deg) {
            (Some(mm), Some(deg)) => println!(
                "  {:<9} {:<24} {:>12.4} mm  {:>10.4} °",
                row.status.as_str(),
                row.name,
                mm,
                deg
            ),
            _ => println!(
                "  {:<9} {:<24} {}",
                row.status.as_str(),
                row.name,
                row.detail.as_deref().unwrap_or("")
            ),
        }
    }
    println!(
        "worst: {:.4}mm / {:.4}°  gate: {}mm / {}°  verdict: {}",
        report.worst_mm,
        report.worst_deg,
        report.gate_mm,
        report.gate_deg,
        report.verdict.as_str()
    );
    if let Some(path) = json_out {
        let line = serde_json::to_string(&report.to_json())
            .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));
        let mut text = line;
        text.push('\n');
        if let Err(e) = atomic_write_file(Path::new(path), text.as_bytes()) {
            eprintln!("FAIL {e}");
            return ExitCode::from(3);
        }
    }
    ExitCode::from(report.verdict.exit_code())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(frames: &[(&str, [f64; 6])]) -> FrameSet {
        FrameSet {
            frames: frames
                .iter()
                .map(|(n, p)| Frame {
                    name: (*n).to_string(),
                    xyzwpr: *p,
                })
                .collect(),
            source: "test".into(),
        }
    }

    #[test]
    fn inside_gate_passes() {
        let a = set(&[("F", [0.4, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        let b = set(&[("F", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
        assert_eq!(r.verdict, Verdict::Pass);
        assert!((r.worst_mm - 0.4).abs() < 1e-12);
    }

    #[test]
    fn position_over_gate_fails() {
        let a = set(&[("F", [0.6, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        let b = set(&[("F", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        assert_eq!(
            compare(&a, &b, 0.5, 0.1).expect("valid compare").verdict,
            Verdict::Fail
        );
    }

    #[test]
    fn angle_over_gate_fails() {
        let a = set(&[("F", [0.0, 0.0, 0.0, 0.0, 0.0, 0.2])]);
        let b = set(&[("F", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        assert_eq!(
            compare(&a, &b, 0.5, 0.1).expect("valid compare").verdict,
            Verdict::Fail
        );
    }

    #[test]
    fn missing_frame_fails() {
        let a = set(&[("A", [0.0; 6])]);
        let b = set(&[("B", [0.0; 6])]);
        let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
        assert_eq!(r.verdict, Verdict::Fail);
        assert_eq!(r.rows.len(), 2);
        assert!(r.rows.iter().all(|row| row.status == Status::Unmatched));
    }

    #[test]
    fn partial_frame_is_incomplete_not_pass() {
        // 假绿回归：7 帧里 6 帧半值、1 帧可比且在门内 ⇒ 旧口径报 PASS（错）。
        let mut frames: Vec<(&str, [f64; 6])> = vec![("GOOD", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0])];
        for i in 0..6 {
            frames.push((Box::leak(format!("P{i}").into_boxed_str()), [f64::NAN; 6]));
        }
        let a = set(&frames);
        let b = set(&frames);
        let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
        assert_eq!(r.verdict, Verdict::Incomplete);
        assert_eq!(
            r.rows
                .iter()
                .filter(|x| x.status == Status::Partial)
                .count(),
            6
        );
    }

    #[test]
    fn no_comparable_frame_is_incomplete() {
        let a = set(&[("F", [f64::NAN; 6])]);
        let b = set(&[("F", [f64::NAN; 6])]);
        assert_eq!(
            compare(&a, &b, 0.5, 0.1).expect("valid compare").verdict,
            Verdict::Incomplete
        );
    }

    #[test]
    fn wpr_letters_are_fanuc_bound() {
        // W=90 绕 X、R=90 绕 Z：两个不同轴的 90° 旋转，测地角是 120°（不是 90°）。
        // 若把 W/R 写反，这两个数会互换 ⇒ 这个断言钉住“字母↔轴”的绑定。
        let a = set(&[("F", [0.0, 0.0, 0.0, 90.0, 0.0, 0.0])]);
        let b = set(&[("F", [0.0, 0.0, 0.0, 0.0, 0.0, 90.0])]);
        let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
        assert_eq!(r.verdict, Verdict::Fail);
        assert!((r.worst_deg - 120.0).abs() < 1e-9, "{}", r.worst_deg);
    }

    #[test]
    fn swapped_wpr_convention_is_detected() {
        // 一侧把 W/R 写反（(30,20,10) vs (10,20,30)）⇒ 两个矩阵差 32.71°
        // ⇒ 必须报 FAIL（这是“口径写反 ⇒ 假绿”的防线）。
        // ⚠ 这个数与 `scripts/g24_interop.py`（独立实现）算出来的一致 ⇒ 两套实现对拍过。
        let a = set(&[("F", [0.0, 0.0, 0.0, 30.0, 20.0, 10.0])]);
        let b = set(&[("F", [0.0, 0.0, 0.0, 10.0, 20.0, 30.0])]);
        let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
        assert_eq!(r.verdict, Verdict::Fail);
        assert!(
            (r.worst_deg - 32.71093106335815).abs() < 1e-9,
            "{}",
            r.worst_deg
        );
    }

    #[test]
    fn merge_fills_missing_components_and_checks_the_overlap() {
        // 布局层：P 是半值；控制器层：P=0，其余分量与布局层逐位相同。
        let layout = vec![serde_json::json!({
            "name": "JIG01_LH", "frame_num": 1,
            "xyzwpr": [-2091.8, -664.58, -75.8, 89.93, f64::NAN, -0.06]
        })];
        let ctrl = serde_json::json!({
            "1": {"X": -2091.8, "Y": -664.58, "Z": -75.8, "W": 89.93, "P": 0.0, "R": -0.06}
        });
        let (merged, stats, conflicts) = merge_layers(&layout, &ctrl, 1e-6).expect("tol 合法");
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert_eq!(stats.filled, 1, "只补 P 一个分量");
        assert_eq!(stats.checked, 5, "其余五个分量两侧都有 ⇒ 都要比");
        assert!(stats.worst_delta <= 1e-9, "{}", stats.worst_delta);
        let pose = merged[0]["xyzwpr"].as_array().expect("pose");
        assert_eq!(pose.len(), 6);
        assert!((pose[4].as_f64().expect("p")).abs() < 1e-12, "P 被补成 0");
    }

    #[test]
    fn merge_refuses_when_the_two_layers_disagree() {
        let layout = vec![serde_json::json!({
            "name": "JIG01_LH", "frame_num": 1,
            "xyzwpr": [-2091.8, -664.58, -75.8, 89.93, 0.0, -0.06]
        })];
        let ctrl = serde_json::json!({
            "1": {"X": -2091.9, "Y": -664.58, "Z": -75.8, "W": 89.93, "P": 0.0, "R": -0.06}
        });
        let (_merged, _stats, conflicts) = merge_layers(&layout, &ctrl, 1e-6).expect("tol 合法");
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert!(conflicts[0].contains('X'), "{}", conflicts[0]);
    }

    #[test]
    fn merge_keeps_layout_only_frames() {
        // 布局层第 7 条（TIPDRESS）只在 `.frw` 里，控制器层没有 ⇒ 原样保留。
        let layout = vec![serde_json::json!({
            "name": "TIPDRESS", "frame_num": 16,
            "xyzwpr": [1191.13, 1248.11, -745.388, 179.97, -0.04, -59.32]
        })];
        let ctrl =
            serde_json::json!({"1": {"X": 0.0, "Y": 0.0, "Z": 0.0, "W": 0.0, "P": 0.0, "R": 0.0}});
        let (merged, stats, conflicts) = merge_layers(&layout, &ctrl, 1e-6).expect("tol 合法");
        assert!(conflicts.is_empty());
        assert_eq!(stats.filled, 0);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["name"], "TIPDRESS");
    }

    #[test]
    fn duplicate_frame_names_are_rejected_not_overwritten() {
        let a = set(&[("DUP", [0.0; 6]), ("DUP", [5.0, 0.0, 0.0, 0.0, 0.0, 0.0])]);
        let b = set(&[("DUP", [0.0; 6])]);
        let err = compare(&a, &b, 0.5, 0.1).expect_err("duplicate frame names must error");
        assert!(err.contains("DUP") && err.contains("重复"), "{err}");
    }

    #[test]
    fn infinite_components_are_partial_not_ok() {
        for bad in [f64::INFINITY, f64::NEG_INFINITY] {
            let mut pose = [0.0; 6];
            pose[2] = bad;
            let a = set(&[("F", pose)]);
            let b = set(&[("F", [0.0; 6])]);
            let r = compare(&a, &b, 0.5, 0.1).expect("valid compare");
            assert_eq!(r.rows[0].status, Status::Partial);
            assert_eq!(r.verdict, Verdict::Incomplete);
        }
    }

    #[test]
    fn non_finite_or_negative_gates_are_rejected() {
        let a = set(&[("F", [0.0; 6])]);
        let b = set(&[("F", [0.0; 6])]);
        for gate in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.5] {
            assert!(compare(&a, &b, gate, 0.1).is_err(), "gate_mm={gate}");
            assert!(compare(&a, &b, 0.5, gate).is_err(), "gate_deg={gate}");
        }
    }

    #[test]
    fn sanitize_preserves_tokens_inside_strings_and_handles_infinities() {
        let raw = r#"{"name":"UF:NaN-JIG","note":"contains NaN Infinity -Infinity","xyzwpr":[0,0,NaN,Infinity,-Infinity,0]}"#;
        let clean = sanitize_nan(raw);
        let doc: serde_json::Value = serde_json::from_str(&clean).expect("sanitized JSON parses");
        assert_eq!(doc["name"], "UF:NaN-JIG");
        assert_eq!(doc["note"], "contains NaN Infinity -Infinity");
        for k in [2, 3, 4] {
            assert!(
                doc["xyzwpr"][k].is_null(),
                "component {k}: {}",
                doc["xyzwpr"]
            );
        }
        // 转义引号之后的字符串状态也必须正确。
        let escaped = r#"{"note":"quote \" NaN still inside","xyzwpr":[NaN,0,0,0,0,0]}"#;
        let clean = sanitize_nan(escaped);
        let doc: serde_json::Value = serde_json::from_str(&clean).expect("escaped sanitized JSON");
        assert_eq!(doc["note"], "quote \" NaN still inside");
        assert!(doc["xyzwpr"][0].is_null());
    }

    #[test]
    fn nan_literals_from_python_are_read_as_missing() {
        let text = r#"{"schema":"rgx/g24-frames/v0.1","frames":[
            {"name":"A","xyzwpr":[1.0,2.0,3.0,0.0,NaN,0.0]},
            {"name":"B","xyzwpr":[1.0,2.0,3.0,0.0,0.0,0.0]}]}"#;
        let dir = std::env::temp_dir().join("rgx_g24_nan_test");
        std::fs::create_dir_all(&dir).expect("tmp");
        let path = dir.join("frames.json");
        std::fs::write(&path, text).expect("write");
        let set = load_frames(&path).expect("load");
        assert!(set.frames[0].xyzwpr[4].is_nan());
        assert!(!set.frames[1].xyzwpr[4].is_nan());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn merge_layers_rejects_non_finite_or_negative_tol() {
        // 直接调 API（绕过 CLI 参数校验）也必须拒：NaN/±inf 会让冲突判定恒假（假绿）。
        let layout = vec![serde_json::json!({
            "name": "JIG01_LH", "frame_num": 1,
            "xyzwpr": [-2091.8, -664.58, -75.8, 89.93, 0.0, -0.06]
        })];
        let ctrl = serde_json::json!({
            "1": {"X": 0.0, "Y": -664.58, "Z": -75.8, "W": 89.93, "P": 0.0, "R": -0.06}
        });
        for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1e-6] {
            let err = merge_layers(&layout, &ctrl, tol).expect_err("tol 必须是非负有限数");
            assert!(err.contains("tol") && err.contains("非负有限"), "{err}");
        }
    }

    #[test]
    fn merge_layers_with_zero_tol_flags_every_difference() {
        // tol=0 合法 ⇒ 任何非零差异都是冲突。
        let layout = vec![serde_json::json!({
            "name": "JIG01_LH", "frame_num": 1,
            "xyzwpr": [-2091.8, -664.58, -75.8, 89.93, 0.0, -0.06]
        })];
        let ctrl = serde_json::json!({
            "1": {"X": -2091.9, "Y": -664.58, "Z": -75.8, "W": 89.93, "P": 0.0, "R": -0.06}
        });
        let (_merged, _stats, conflicts) = merge_layers(&layout, &ctrl, 0.0).expect("tol=0 合法");
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    }

    #[test]
    fn layout_frame_names_must_be_unique_and_non_empty() {
        let dup = vec![
            serde_json::json!({"name": "DUP", "xyzwpr": [0, 0, 0, 0, 0, 0]}),
            serde_json::json!({"name": "DUP", "xyzwpr": [1, 0, 0, 0, 0, 0]}),
        ];
        let err = check_layout_frame_names(&dup, "layout.json").expect_err("重复帧名必须拒");
        assert!(err.contains("DUP") && err.contains("重复"), "{err}");

        let empty = vec![serde_json::json!({"name": "", "xyzwpr": [0, 0, 0, 0, 0, 0]})];
        let err = check_layout_frame_names(&empty, "layout.json").expect_err("空名必须拒");
        assert!(err.contains("空名"), "{err}");

        let ok = vec![
            serde_json::json!({"name": "A", "xyzwpr": [0, 0, 0, 0, 0, 0]}),
            serde_json::json!({"name": "B", "xyzwpr": [0, 0, 0, 0, 0, 0]}),
        ];
        assert!(check_layout_frame_names(&ok, "layout.json").is_ok());
    }

    #[test]
    fn atomic_write_replaces_the_target_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join("rgx_g24_atomic_ok");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("merged.json");
        std::fs::write(&dest, b"old bytes").expect("seed");

        atomic_write_file(&dest, b"new bytes").expect("write must succeed");
        assert_eq!(std::fs::read_to_string(&dest).expect("read"), "new bytes");
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "merged.json")
            .collect();
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_keeps_old_bytes_when_publish_fails() {
        let dir = std::env::temp_dir().join("rgx_g24_atomic_fail");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("merged.json");
        std::fs::write(&dest, b"old bytes").expect("seed");

        let err = atomic_write_file_with(&dest, b"new bytes", |_from, _to| {
            Err(std::io::Error::other("injected publish failure"))
        })
        .expect_err("发布失败必须报错");
        assert!(err.contains("merged.json"), "{err}");
        assert_eq!(
            std::fs::read_to_string(&dest).expect("read"),
            "old bytes",
            "发布失败时旧目标字节必须原样保留"
        );
        let leftovers: Vec<String> = std::fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "merged.json")
            .collect();
        assert!(leftovers.is_empty(), "临时文件残留：{leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_refuses_a_directory_target() {
        let dir = std::env::temp_dir().join("rgx_g24_atomic_dir");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let dest = dir.join("merged.json");
        std::fs::create_dir_all(&dest).expect("mkdir target");

        let err = atomic_write_file(&dest, b"new bytes").expect_err("目录目标必须拒");
        assert!(err.contains("不是常规文件"), "{err}");
        assert!(dest.is_dir(), "目录目标必须原样保留");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
