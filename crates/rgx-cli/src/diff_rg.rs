//! `rgx diff-rg` —— **与 RG 报告对拍**（验收口径 C1 的工具）。
//!
//! 用途：拿一份 **ROBOGUIDE 侧的现场报告**（JSON）与 **rgx 侧对同一份 `.ls` 的结论**
//! **逐字段**比对，输出「一致 / 不一致 / 待对拍」。
//!
//! 三态的含义（**不许混**）：
//! - `一致`：两侧都有这个字段，且值相同。
//! - `不一致`：两侧都有这个字段，但值不同 ⇒ 差在哪、两边各是什么，都要说出来。
//! - `待对拍`：**RG 侧没有这个字段**（或 rgx 侧算不出来）⇒ **绝不能判成「一致」**。
//!
//! 退出码（与 `rgx check` 的四态口径对齐，**不许只看 0**）：
//! - `0`：`fields` 全一致 **且** `fully_compared == true`（C1 真闭合）
//! - `1`：有 `不一致`
//! - `2`：用法或输入错
//! - `3`：无不一致，但仍有待对拍或缺口头（`fully_compared == false`）⇒ C1 未闭合
//!
//! **两层面口径（不许混）**：
//! - `fields`：**两侧都有对应口径**的字段（程序名 / 字节数 / 纯 CRLF / 装载器接不接受）
//!   ⇒ 它们决定 `verdict` 与退出码。
//! - `gaps`：**rgx 有、RG 报告里没有**的项（当前 = rgx 体检结论与跳过的段）
//!   ⇒ 既不当作一致、也不当作不一致；只要它非空，`fully_compared` 就是 `false`，
//!   意思就是「**C1 还没闭合**」。
//!
//! **判据来源**：rgx 侧的体征**一律来自现成实现**，本模块**不另写一套诊断**：
//! 装载器兼容性来自 `rgx_fmt::emit::rg_compat_bytes()`（唯一实现）；
//! 体检结论来自 `rgx check --json` 的输出（`--check <path>` 传入，本模块只读不重算）。
//!
//! RG 报告的字段与样例见 `docs/rg-accept-rules.md` 与 `tests/fixtures/rg_reference/`。

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// RG 现场报告（只收我们要比对的字段；**缺字段 = 待对拍**，不许默认当成一致）。
///
/// 刻意**不用 serde derive**：rgx-cli 不引新依赖，手工取字段也更直白
/// （缺字段就是 `None` ⇒ 待对拍，不存在"反序列化默认值蒙混过关"）。
#[derive(Debug, Clone, Default)]
pub struct RgReport {
    /// ROBOGUIDE 版本（如 `V9.40179`）。
    pub rg_version: Option<String>,
    /// 工位名。
    pub workcell: Option<String>,
    /// 机器人型号标签。
    pub robot_model: Option<String>,
    /// 采集时间。
    pub captured_at: Option<String>,
    /// 程序名（RG 侧看到的）。
    pub program: Option<String>,
    /// 文件名（RG 侧看到的，如 `RGXOK01.LS`）。
    pub file: Option<String>,
    /// RG 侧看到的字节数。
    pub bytes: Option<u64>,
    /// RG 侧看到的行尾是否纯 CRLF。
    pub crlf_only: Option<bool>,
    /// 装载器编译结果。
    pub compile: Option<Compile>,
    /// 装载器回执里的 ASBN 码（被拒时的证据）。
    pub asbn: Vec<String>,
}

/// 装载器编译结果。
#[derive(Debug, Clone, Default)]
pub struct Compile {
    /// `COPY` 的回执正文。
    pub copy_message: Option<String>,
    /// 是否注册成功。
    pub registered: Option<bool>,
    /// 注册后程序里的行数。
    pub registered_lines: Option<u64>,
}

fn s_of(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(|s| s.to_string())
}

fn b_of(v: &serde_json::Value, key: &str) -> Option<bool> {
    v.get(key).and_then(|x| x.as_bool())
}

fn u_of(v: &serde_json::Value, key: &str) -> Option<u64> {
    v.get(key).and_then(|x| x.as_u64())
}

/// 从 RG 报告的 JSON 里取我们要比对的字段。
pub fn parse_report(value: &serde_json::Value) -> RgReport {
    let compile = value.get("compile").map(|c| Compile {
        copy_message: s_of(c, "copy_message"),
        registered: b_of(c, "registered"),
        registered_lines: u_of(c, "registered_lines"),
    });
    let asbn = value
        .get("asbn")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    RgReport {
        rg_version: s_of(value, "rg_version"),
        workcell: s_of(value, "workcell"),
        robot_model: s_of(value, "robot_model"),
        captured_at: s_of(value, "captured_at"),
        program: s_of(value, "program"),
        file: s_of(value, "file"),
        bytes: u_of(value, "bytes"),
        crlf_only: b_of(value, "crlf_only"),
        compile,
        asbn,
    }
}

/// 一处比对的结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldVerdict {
    /// 两侧都有且相同。
    Same,
    /// 两侧都有但不同。
    Differ { rg: String, rgx: String },
    /// 某一侧缺这个字段 ⇒ **不能算一致**。
    Pending { missing: String },
}

impl FieldVerdict {
    /// 三态的中文标签。
    pub fn label(&self) -> &'static str {
        match self {
            FieldVerdict::Same => "一致",
            FieldVerdict::Differ { .. } => "不一致",
            FieldVerdict::Pending { .. } => "待对拍",
        }
    }

    /// 机器可读的三态标签。
    pub fn code(&self) -> &'static str {
        match self {
            FieldVerdict::Same => "same",
            FieldVerdict::Differ { .. } => "differ",
            FieldVerdict::Pending { .. } => "pending",
        }
    }
}

/// 一处比对的结果。
#[derive(Debug, Clone)]
pub struct FieldDiff {
    /// 字段名（机器可读）。
    pub field: String,
    /// 字段的人读名。
    pub label: String,
    /// 结论。
    pub verdict: FieldVerdict,
}

/// 整体结论。
#[derive(Debug, Clone)]
pub struct DiffReport {
    /// 程序名（rgx 侧从 `.ls` 读的）。
    pub program: String,
    /// 逐字段结论（**只含两侧都有对应口径的字段**）。
    pub fields: Vec<FieldDiff>,
    /// 「rgx 侧有、RG 报告里没有」的项 ⇒ **未比对**。
    ///
    /// 单列出来的理由：C1 要的是「逐字段对齐」，把这些悄悄丢掉就是拿覆盖面冒充一致。
    /// 只要它非空，`fully_compared` 就是 `false`，即 **C1 未闭合**。
    pub gaps: Vec<String>,
    /// 整体：有不一致 ⇒ `不一致`；否则有待对拍 ⇒ `待对拍`；否则 `一致`。
    pub verdict: &'static str,
    /// 退出码：0 全一致且已闭合 / 1 有不一致 / 3 待对拍或缺口（C1 未闭合）。
    /// 用法或输入错不走这里（直接退 2）。
    pub exit_code: u8,
}

impl DiffReport {
    fn count(&self, code: &str) -> usize {
        self.fields
            .iter()
            .filter(|f| f.verdict.code() == code)
            .count()
    }
    /// 不一致的字段数。
    pub fn differ_count(&self) -> usize {
        self.count("differ")
    }
    /// 待对拍的字段数。
    pub fn pending_count(&self) -> usize {
        self.count("pending")
    }
    /// 覆盖面是否完整（＝没有任何「rgx 有、RG 无」的项）。
    ///
    /// **`true` 只表示「两侧都有的字段全对上了」，不表示 C1 已闭合**；
    /// C1 闭合还需要 RG 报告补齐 `gaps` 里那些字段。
    pub fn fully_compared(&self) -> bool {
        self.gaps.is_empty()
    }
}

/// rgx 侧体检的一段（来自 `rgx check --json` 的 `sections[]`，契约见
/// `docs/rg-diff-protocol.md` §6）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckSection {
    /// 稳定段键：`reach` / `self_collision` / `tool_collision`。
    pub key: String,
    /// 人读段名：可达性 / 本体碰撞 / 刀尖碰撞。
    pub name: String,
    /// `PASS` / `FAIL` / `SKIPPED`（沿用 check 的大写词表，不另起一套）。
    pub status: String,
    /// 跳过或失败的人话原因；通过时为 `None`。
    pub reason: Option<String>,
}

/// `rgx check --json` 里我们用到的那几个字段。
#[derive(Debug, Clone, Default)]
pub struct CheckFacts {
    /// 体检总结论（`PASS` / `FAIL` / `INCOMPLETE`）。
    pub verdict: String,
    /// 跳过的段名（顶层字段，由 `sections[]` 派生）。
    pub skipped: Vec<String>,
    /// 逐段明细（顺序由 check 侧固定）。
    pub sections: Vec<CheckSection>,
    /// 体检那份 JSON 自己声明的程序名（用来防「拿 A 的体检对 B 的报告」）。
    pub program: Option<String>,
}

/// 比对用到的 rgx 侧事实（由调用方从 `.ls` 与体检里取，**本模块不重新诊断**）。
#[derive(Debug, Clone, Default)]
pub struct RgxFacts {
    /// `.ls` 里的 `/PROG` 名。
    pub program: String,
    /// `.ls` 字节数。
    pub bytes: u64,
    /// 行尾是否纯 CRLF。
    pub crlf_only: bool,
    /// rgx 侧判定的「RG 装载器能否接受」。
    pub rg_loadable: bool,
    /// rgx 侧装载器兼容性判定的原因。
    pub rg_loadable_reasons: Vec<String>,
    /// rgx 侧装载器兼容性判定的**结构化错因码**（与 `reasons` 同序同长）。
    pub rg_loadable_codes: Vec<String>,
    /// rgx 侧体检结论（`PASS` / `FAIL` / `INCOMPLETE`）。
    pub check_verdict: Option<String>,
    /// rgx 侧体检跳过的段（与 RG 报告里若有对应字段比对）。
    pub check_skipped: Vec<String>,
    /// rgx 侧体检的逐段明细（`sections[]` 的原样搬入）。
    pub check_sections: Vec<CheckSection>,
}

/// rgx 错因码 ↔ RG 现场日志里应有的凭据片段。
///
/// 为什么要这个：两边都判「不接受」不等于同因（planner 审 #5 的「双假一致」）。
/// RG 因关节块带 `CONFIG` 拒收，而我因笛卡尔缺 `CONFIG` 判不可装载 ⇒ 两个 `false`
/// 理由风牛马不相及，不能因为布尔值相等就算一致。
pub fn expected_rg_evidence(code: &str) -> &'static [&'static str] {
    match code {
        // 圆弧：实测 ASBN-009 + ASBN-092 + ASBN-002
        "arc_c" => &["ASBN-092", "ASBN-009"],
        // 关节块带 CONFIG：实测 ASBN-082
        "joint_config" => &["ASBN-082"],
        // 头字段残缺：实测报在 `/MN` 里、ASBN-009 + ASBN-092
        "attr_incomplete" => &["ASBN-009", "ASBN-092"],
        // 文件名与 `/PROG` 不一致：实测 ASBN-008 file '…'
        "prog_file_mismatch" => &["ASBN-008"],
        // 外部轴 GP2 写法：实测 ASBN-092
        "gp2_unsupported" => &["ASBN-092"],
        // `UT : 0`：实测 ASBN-022
        "ut_zero" => &["ASBN-022"],
        // 一行多个 J：实测 ASBN-092
        "joint_multi_per_line" => &["ASBN-092"],
        // 裸 LF：COPY 直接报 load 失败（不一定带 ASBN）
        "bare_lf" => &["Error occurred during load"],
        // 笛卡尔块缺 CONFIG：尚未实测（按 R9 先硬拒），因此没有凭据可断言
        "cartesian_no_config" => &[],
        _ => &[],
    }
}

/// 用 rgx 侧的事实与 RG 报告逐字段比对。
pub fn compare(report: &RgReport, facts: &RgxFacts) -> DiffReport {
    let mut fields: Vec<FieldDiff> = Vec::new();

    // ① 程序名
    fields.push(match (&report.program, facts.program.is_empty()) {
        (None, _) => FieldDiff {
            field: "program".into(),
            label: "程序名".into(),
            verdict: FieldVerdict::Pending {
                missing: "RG 报告没有 program 字段".into(),
            },
        },
        (Some(rg), false) => {
            let rgx = facts.program.clone();
            if *rg == rgx {
                FieldDiff {
                    field: "program".into(),
                    label: "程序名".into(),
                    verdict: FieldVerdict::Same,
                }
            } else {
                FieldDiff {
                    field: "program".into(),
                    label: "程序名".into(),
                    verdict: FieldVerdict::Differ {
                        rg: rg.clone(),
                        rgx: rgx.clone(),
                    },
                }
            }
        }
        (Some(_), true) => FieldDiff {
            field: "program".into(),
            label: "程序名".into(),
            verdict: FieldVerdict::Pending {
                missing: "rgx 侧读不出 .ls 的程序名".into(),
            },
        },
    });

    // ② 字节数
    fields.push(match report.bytes {
        None => FieldDiff {
            field: "bytes".into(),
            label: "字节数".into(),
            verdict: FieldVerdict::Pending {
                missing: "RG 报告没有 bytes 字段".into(),
            },
        },
        Some(rg) => {
            if rg == facts.bytes {
                FieldDiff {
                    field: "bytes".into(),
                    label: "字节数".into(),
                    verdict: FieldVerdict::Same,
                }
            } else {
                FieldDiff {
                    field: "bytes".into(),
                    label: "字节数".into(),
                    verdict: FieldVerdict::Differ {
                        rg: rg.to_string(),
                        rgx: facts.bytes.to_string(),
                    },
                }
            }
        }
    });

    // ③ 行尾
    fields.push(match report.crlf_only {
        None => FieldDiff {
            field: "crlf_only".into(),
            label: "纯 CRLF".into(),
            verdict: FieldVerdict::Pending {
                missing: "RG 报告没有 crlf_only 字段".into(),
            },
        },
        Some(rg) => {
            if rg == facts.crlf_only {
                FieldDiff {
                    field: "crlf_only".into(),
                    label: "纯 CRLF".into(),
                    verdict: FieldVerdict::Same,
                }
            } else {
                FieldDiff {
                    field: "crlf_only".into(),
                    label: "纯 CRLF".into(),
                    verdict: FieldVerdict::Differ {
                        rg: rg.to_string(),
                        rgx: facts.crlf_only.to_string(),
                    },
                }
            }
        }
    });

    // ④ 装载器是否接受（RG 侧的注册结果 vs rgx 侧的装载器兼容性判定）
    let rg_registered = report.compile.as_ref().and_then(|c| c.registered);
    fields.push(match rg_registered {
        None => FieldDiff {
            field: "rg_loadable".into(),
            label: "RG 装载器是否接受".into(),
            verdict: FieldVerdict::Pending {
                missing: "RG 报告没有 compile.registered 字段".into(),
            },
        },
        Some(rg) => {
            if rg == facts.rg_loadable {
                FieldDiff {
                    field: "rg_loadable".into(),
                    label: "RG 装载器是否接受".into(),
                    verdict: FieldVerdict::Same,
                }
            } else {
                FieldDiff {
                    field: "rg_loadable".into(),
                    label: "RG 装载器是否接受".into(),
                    verdict: FieldVerdict::Differ {
                        rg: format!("RG 侧 registered={rg}"),
                        rgx: format!(
                            "rgx 侧判定={}（{}）",
                            facts.rg_loadable,
                            if facts.rg_loadable_reasons.is_empty() {
                                "无异议".to_string()
                            } else {
                                facts.rg_loadable_reasons.join("；")
                            }
                        ),
                    },
                }
            }
        }
    });

    // ④b 两边都判「不接受」时，**理由还得是同因**。
    //
    //   两个 `false` 相等 ≠ 一致：RG 因关节块带 CONFIG 拒收、而我因笛卡尔缺 CONFIG 判不可装载，
    //   布尔值碰巧一样但背因完全不同（planner 审 #5 的「双假一致」）。拿 `asbn[]` 当凭据核。
    if rg_registered == Some(false) && !facts.rg_loadable {
        let evidence = report.asbn.join(" ");
        let matched: Vec<&str> = facts
            .rg_loadable_codes
            .iter()
            .filter(|c| {
                expected_rg_evidence(c)
                    .iter()
                    .any(|tok| evidence.contains(tok))
            })
            .map(|c| c.as_str())
            .collect();
        let rgx_desc = if facts.rg_loadable_codes.is_empty() {
            facts.rg_loadable_reasons.join("；")
        } else {
            facts.rg_loadable_codes.join("、")
        };
        let verdict = if report.asbn.is_empty() {
            FieldVerdict::Pending {
                missing: "RG 报告没有 asbn[] ⇒ 无法核对拒收理由是否同因".into(),
            }
        } else if matched.is_empty() {
            FieldVerdict::Differ {
                rg: format!("RG 拒收凭据：{evidence}"),
                rgx: format!("rgx 错因码：{rgx_desc}（找不到对应凭据 ⇒ 不是同因）"),
            }
        } else {
            FieldVerdict::Same
        };
        fields.push(FieldDiff {
            field: "rg_reject_reason".into(),
            label: "拒收理由是否同因".into(),
            verdict,
        });
    }

    // ⑤ 未比对项：**rgx 有、RG 报告没有** ⇒ 不当作一致，也不当作不一致，而是单列成缺口。
    //
    //    RG 现在的现场报告只回答「装载器收不收」，不回答「运动学体检结论」。
    //    把它默认为一致 = 用覆盖面冒充一致；把它算成不一致 = 冤枉 RG。
    //    唯一诚实的做法：列出来，并让 `fully_compared` 为 false。
    let mut gaps: Vec<String> = Vec::new();
    match &facts.check_verdict {
        Some(v) => {
            // 逐段点名：只说「跳过了 2 段」等于没说是哪两段。
            let mut per_section: Vec<String> = facts
                .check_sections
                .iter()
                .filter(|s| s.status == "SKIPPED" || s.status == "FAIL")
                .map(|s| match &s.reason {
                    Some(r) => format!("{}（{}：{r}）", s.name, s.status),
                    None => format!("{}（{}）", s.name, s.status),
                })
                .collect();
            if per_section.is_empty() && !facts.check_skipped.is_empty() {
                per_section.push(format!("跳过 {}", facts.check_skipped.join("、")));
            }
            if per_section.is_empty() {
                per_section.push("三段都跑过".to_string());
            }
            gaps.push(format!(
                "rgx 体检结论 = {v}，{} ⇒ RG 现场报告没有对应字段，未比对",
                per_section.join("；")
            ));
        }
        None => gaps.push("rgx 侧未提供体检结论（没给 --check）⇒ 未比对".to_string()),
    }

    let differ = fields
        .iter()
        .filter(|f| f.verdict.code() == "differ")
        .count();
    let pending = fields
        .iter()
        .filter(|f| f.verdict.code() == "pending")
        .count();
    let verdict = if differ > 0 {
        "不一致"
    } else if pending > 0 {
        "待对拍"
    } else {
        "一致"
    };
    // 退出码跟 `rgx check` 对齐：0 只在「真闭全」时给，否则 3（INCOMPLETE）。
    // ⇒ 只查退出码的 CI 脚本不会把「待对拍 / C1 未闭合」当成全一致放行。
    let exit_code = if differ > 0 {
        1
    } else if !gaps.is_empty() || pending > 0 {
        3
    } else {
        0
    };

    DiffReport {
        program: facts.program.clone(),
        fields,
        gaps,
        verdict,
        exit_code,
    }
}

/// 从 `.ls` 字节里取 rgx 侧的事实（程序名、字节数、行尾、装载器兼容性）。
pub fn facts_from_ls(bytes: &[u8], file_stem: Option<&str>) -> RgxFacts {
    let text = String::from_utf8_lossy(bytes);
    let program = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("/PROG"))
        .map(|rest| rest.trim().to_string())
        .unwrap_or_default();
    let bare_lf = bytes.iter().filter(|b| **b == b'\n').count();
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    // 带上文件名：`/PROG` 名 == 文件名是实测硬规则（ASBN-008），只靠字节查不出来。
    let compat = rgx_fmt::emit::rg_compat_bytes_named(bytes, file_stem);
    RgxFacts {
        program,
        bytes: bytes.len() as u64,
        crlf_only: bare_lf == crlf && bare_lf > 0,
        rg_loadable: compat.loadable,
        rg_loadable_reasons: compat.reasons,
        rg_loadable_codes: compat.codes.iter().map(|c| c.to_string()).collect(),
        check_verdict: None,
        check_skipped: Vec::new(),
        check_sections: Vec::new(),
    }
}

const USAGE: &str =
    "usage: rgx diff-rg <rg-report.json> [--ls <program.ls>] [--check <rgx-check.json>] [--json]";

/// 从 `rgx check --json` 的输出里取体检结论、逐段明细与程序名。
///
/// **只读它、不重新诊断**：体检口径的唯一实现在 `crate::check`，这里拿的只是它的 JSON。
///
/// `sections[]` 的契约见 `docs/rg-diff-protocol.md` §6；旧的对象形态
/// （`sections.reach.*`）已废弃，但老 JSON 仍然能读（只是没有逐段明细）。
pub fn facts_from_check_json(value: &serde_json::Value) -> Result<CheckFacts, String> {
    let verdict = value
        .get("verdict")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            "rgx 体检 JSON 里没有 verdict 字段（不是 `rgx check --json` 的输出？）".to_string()
        })?;
    let names = |key: &str| -> Vec<String> {
        value
            .get(key)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let sections = value
        .get("sections")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| {
                    let key = s.get("key")?.as_str()?.to_string();
                    let name = s
                        .get("name")
                        .and_then(|n| n.as_str())
                        .unwrap_or(key.as_str())
                        .to_string();
                    let status = s.get("status")?.as_str()?.to_string();
                    let reason = s
                        .get("reason")
                        .and_then(|r| r.as_str())
                        .map(|r| r.to_string());
                    Some(CheckSection {
                        key,
                        name,
                        status,
                        reason,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(CheckFacts {
        verdict: verdict.to_string(),
        skipped: names("skipped_sections"),
        sections,
        program: value
            .get("program")
            .and_then(|p| p.as_str())
            .map(|p| p.to_string()),
    })
}

/// `rgx diff-rg <rg-report.json> [--ls <program.ls>] [--check <rgx-check.json>] [--json]`
pub fn run(args: &[&str]) -> ExitCode {
    let mut report_path: Option<PathBuf> = None;
    let mut ls_path: Option<PathBuf> = None;
    let mut check_path: Option<PathBuf> = None;
    let mut json = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--ls" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--ls needs a path");
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                ls_path = Some(PathBuf::from(v));
            }
            "--check" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("--check needs a path（`rgx check ... --json` 的输出）");
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                check_path = Some(PathBuf::from(v));
            }
            "--json" => json = true,
            other if other.starts_with('-') => {
                eprintln!("unknown flag {other}");
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
            other => {
                if report_path.is_some() {
                    eprintln!("多余的参数 {other}（只接受一份 RG 报告）");
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
                report_path = Some(PathBuf::from(other));
            }
        }
        i += 1;
    }
    let Some(report_path) = report_path else {
        eprintln!("缺 RG 报告路径");
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let raw = match std::fs::read(&report_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {}: {e}", report_path.display());
            return ExitCode::from(2);
        }
    };
    let value: serde_json::Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("RG 报告不是合法 JSON（{}）：{e}", report_path.display());
            return ExitCode::from(2);
        }
    };
    let report = parse_report(&value);

    // `.ls` 路径：显式给就用给的；否则按报告里的 `file` 在报告同级目录找。
    let ls_path = ls_path.or_else(|| {
        report.file.as_ref().map(|f| {
            report_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(f)
        })
    });
    let Some(ls_path) = ls_path else {
        eprintln!("RG 报告里没有 file 字段 ⇒ 不知道拿哪份 .ls 对拍；请用 --ls <program.ls> 指定");
        return ExitCode::from(2);
    };
    let bytes = match std::fs::read(&ls_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {}: {e}", ls_path.display());
            return ExitCode::from(2);
        }
    };

    let mut facts = facts_from_ls(
        &bytes,
        ls_path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .as_deref(),
    );
    if let Some(path) = &check_path {
        let raw = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        let value: serde_json::Value = match serde_json::from_slice(&raw) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("体检 JSON 不合法（{}）：{e}", path.display());
                return ExitCode::from(2);
            }
        };
        match facts_from_check_json(&value) {
            Ok(chk) => {
                // 防「拿 A 程序的体检对 B 程序的报告」：对不上就是输入错，直接 2（不许拼接成缺口蒙过去）。
                if let Some(p) = &chk.program {
                    let want = report
                        .program
                        .clone()
                        .or_else(|| report.file.clone())
                        .unwrap_or_default();
                    let stem = |s: &str| {
                        s.rsplit(['/', '\\'])
                            .next()
                            .unwrap_or(s)
                            .trim_end_matches(".LS")
                            .trim_end_matches(".ls")
                            .to_string()
                    };
                    if !want.is_empty() && stem(p) != stem(&want) {
                        eprintln!(
                            "体检 JSON 说的程序是 {}（{}），而这份 RG 报告/`.ls` 是 {} ⇒ 不是同一份程序，拒绝混比",
                            p, chk.verdict, want
                        );
                        return ExitCode::from(2);
                    }
                }
                facts.check_verdict = Some(chk.verdict);
                facts.check_skipped = chk.skipped;
                facts.check_sections = chk.sections;
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    }
    let diff = compare(&report, &facts);

    if json {
        let fields: Vec<serde_json::Value> = diff
            .fields
            .iter()
            .map(|f| {
                let (rg, rgx) = match &f.verdict {
                    FieldVerdict::Same => (serde_json::Value::Null, serde_json::Value::Null),
                    FieldVerdict::Differ { rg, rgx } => (
                        serde_json::Value::String(rg.clone()),
                        serde_json::Value::String(rgx.clone()),
                    ),
                    FieldVerdict::Pending { missing } => (
                        serde_json::Value::String(missing.clone()),
                        serde_json::Value::Null,
                    ),
                };
                serde_json::json!({
                    "field": f.field,
                    "label": f.label,
                    "verdict": f.verdict.code(),
                    "rg": rg,
                    "rgx": rgx,
                })
            })
            .collect();
        let v = serde_json::json!({
            "program": diff.program,
            "verdict": diff.verdict,
            "exit_code": diff.exit_code,
            "differ": diff.differ_count(),
            "pending": diff.pending_count(),
            // 覆盖面：`fully_compared=false` = 还有「rgx 有、RG 无」的项 ⇒ **C1 未闭合**。
            "fully_compared": diff.fully_compared(),
            "gaps": diff.gaps,
            "fields": fields,
            "rg_report": {
                "rg_version": report.rg_version,
                "workcell": report.workcell,
                "robot_model": report.robot_model,
                "captured_at": report.captured_at,
                "asbn": report.asbn,
                // 回执原文与注册行数：证据不许只留在人读输出里。
                "compile": {
                    "registered": report.compile.as_ref().and_then(|c| c.registered),
                    "registered_lines": report.compile.as_ref().and_then(|c| c.registered_lines),
                    "copy_message": report.compile.as_ref().and_then(|c| c.copy_message.clone()),
                },
            },
            "rgx_side": {
                "program": facts.program,
                "bytes": facts.bytes,
                "crlf_only": facts.crlf_only,
                "rg_loadable": facts.rg_loadable,
                "rg_loadable_reasons": facts.rg_loadable_reasons,
                "rg_loadable_codes": facts.rg_loadable_codes,
                // 体检结论要能被机器按字段读，而不是只拼在一句中文 gaps 里。
                "check_verdict": facts.check_verdict,
                "check_skipped": facts.check_skipped,
                // 逐段明细（`sections[]` 原样搬入）：段级对拍的入口。
                "check_sections": facts
                    .check_sections
                    .iter()
                    .map(|s| serde_json::json!({
                        "key": s.key,
                        "name": s.name,
                        "status": s.status,
                        "reason": s.reason,
                    }))
                    .collect::<Vec<_>>(),
            },
        });
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    } else {
        println!("对拍程序：{}", diff.program);
        println!(
            "RG 侧：{}（{} / {}）",
            report.rg_version.as_deref().unwrap_or("未知版本"),
            report.workcell.as_deref().unwrap_or("未知工位"),
            report.robot_model.as_deref().unwrap_or("未知机型")
        );
        println!();
        for f in &diff.fields {
            match &f.verdict {
                // 三态的中文标签只有一处真源（`FieldVerdict::label`），这里不再手写。
                FieldVerdict::Same => println!("  [{}] {}", f.verdict.label(), f.label),
                FieldVerdict::Differ { rg, rgx } => {
                    println!("  [{}] {}", f.verdict.label(), f.label);
                    println!("             RG  侧：{rg}");
                    println!("             rgx 侧：{rgx}");
                }
                FieldVerdict::Pending { missing } => {
                    println!("  [{}] {}：{missing}", f.verdict.label(), f.label);
                }
            }
        }
        // RG 侧的回执原文要露出来：那是「它到底说了什么」的唯一凭证。
        if let Some(c) = &report.compile {
            if let Some(msg) = &c.copy_message {
                println!("  RG 回执：{msg}");
            }
            if let Some(lines) = c.registered_lines {
                println!("  RG 注册行数：{lines}");
            }
        }
        println!();
        println!(
            "整体：{}（不一致 {} 项，待对拍 {} 项）",
            diff.verdict,
            diff.differ_count(),
            diff.pending_count()
        );
        if !diff.gaps.is_empty() {
            println!();
            println!("未比对（RG 报告没有这个字段，不算一致也不算不一致）：");
            for g in &diff.gaps {
                println!("  - {g}");
            }
            println!("⇒ 覆盖面不完整：本次只证明了「两侧都有的字段」一致，C1 尚未闭合。");
        }
        if !report.asbn.is_empty() {
            println!("RG 侧 ASBN：{}", report.asbn.join(" / "));
        }
    }
    ExitCode::from(diff.exit_code)
}
