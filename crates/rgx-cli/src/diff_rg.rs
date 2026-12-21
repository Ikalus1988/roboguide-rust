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
    /// RG 侧「吃的是哪份上下文」的指纹（新采集报告才有；缺 = 未提供）。
    pub context: Option<RgContext>,
}

/// RG 侧上下文指纹（与 `rgx check --json` 的 `context` 块同口径）。
#[derive(Debug, Clone, Default)]
pub struct RgContext {
    /// PR 表指纹（FNV-1a 64 的 16 位十六进制）。
    pub pr_table_fnv64: Option<String>,
    /// 帧表（UF/UT）指纹。
    pub frames_fnv64: Option<String>,
    /// 机型标签（双方应一致）。
    pub model: Option<String>,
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
    let context = value.get("context").map(|c| RgContext {
        pr_table_fnv64: c.get("pr_table").and_then(|p| s_of(p, "fnv64")),
        frames_fnv64: c.get("frames").and_then(|f| s_of(f, "fnv64")),
        model: s_of(c, "model"),
    });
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
        context,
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
    /// 两侧对得上，但只能到「粗粒度」的程度。
    ///
    /// 用于「拒收理由」这类本来就不排他的凭据：RG 的 ASBN 码是共享的
    /// （`ASBN-092` 圆弧/头残缺/GP2/一行多 J 都会报），恰好撞上不等于同因。
    /// 这种情形既不能算 `一致`（会让人以为已确认），也不该算 `不一致`（会冤枉 RG）。
    Coarse {
        rg: String,
        rgx: String,
        why: String,
    },
}

impl FieldVerdict {
    /// 三态（实为五态）的中文标签。
    pub fn label(&self) -> &'static str {
        match self {
            FieldVerdict::Same => "一致",
            FieldVerdict::Differ { .. } => "不一致",
            FieldVerdict::Pending { .. } => "待对拍",
            FieldVerdict::Coarse { .. } => "粗粒度吻合",
        }
    }

    /// 机器可读的标签。
    pub fn code(&self) -> &'static str {
        match self {
            FieldVerdict::Same => "same",
            FieldVerdict::Differ { .. } => "differ",
            FieldVerdict::Pending { .. } => "pending",
            FieldVerdict::Coarse { .. } => "coarse",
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
    /// 只有粗粒度吻合的字段数（既不是「一致」也不是「不一致」）。
    pub fn coarse_count(&self) -> usize {
        self.count("coarse")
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
    /// 体检用的机型标签。
    pub model: Option<String>,
    /// PR 表指纹（体检那侧吃的上下文）。
    pub pr_table_fnv64: Option<String>,
    /// 帧表指纹。
    pub frames_fnv64: Option<String>,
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
    /// `/MN` 里的语句行数（`SHOW PROG` 的 `Lines` 口径，2026-12-08 实测：**含 `END ;`**）。
    pub mn_statements: Option<u64>,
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
    /// rgx 侧体检用的机型标签。
    pub check_model: Option<String>,
    /// rgx 侧 PR 表指纹。
    pub check_pr_fnv64: Option<String>,
    /// rgx 侧帧表指纹。
    pub check_frames_fnv64: Option<String>,
}

/// rgx 错因码 ↔ RG 现场日志里应有的凭据片段，以及**该凭据是否排他**。
///
/// 为什么要「排他」这层：RG 的 ASBN 码是**共享**的。planner 拿真机样本核过：
/// - `ASBN-008 file '<prog>'` 只是报错堆栈里的**上下文行**，文件名完全匹配的圆弧拒收里也有；
/// - `ASBN-002 Error occurred during load` 是**通用尾行**；
/// - `ASBN-092` 被圆弧 / 头残缺 / GP2 / 一行多 J 四类共享。
///
/// ⇒ 撞上这些只能算「粗粒度吻合」，不许判成同因（否则就是高置信度假象）。
/// 只有真正只指向一类错的凭据才算排他——**当前一条都没有**（见下方第二轮实测结论）。
///
/// 返回 `(tokens, exclusive)`；`tokens` 为空 = **尚未建立凭据映射** ⇒ 调用方必须归 `Pending`，
/// 不许当成「对不上」而去冤枉 RG。
///
/// **2026-12-08 第二轮实测结论：目前一条排他凭据都没有。** `ASBN-082` 同时出现在
/// 「关节块带 CONFIG」（REFTEST）与「笛卡尔块缺 CONFIG」（R2NOCFG1）两种拒收里
/// ⇒ 谁都不能独占 ⇒ 拒收理由当前最多只能到「粗粒度吻合」。机制留着，等以后真有
/// 只指向一类错的凭据再打开。
pub fn evidence_spec(code: &str) -> (&'static [&'static str], bool) {
    match code {
        // 关节块带 CONFIG：ASBN-082 Syntax error in position data
        // （2026-12-08 第二轮实测：REFTEST 拒收，ASBN-082；但笛卡尔缺 CONFIG 也是 ASBN-082 ⇒ 不排他）
        "joint_config" => (&["ASBN-082"], false),
        // `UT : 0`：记录里是 ASBN-022，但**本轮没实测过** ⇒ 先按不排他处理
        "ut_zero" => (&["ASBN-022"], false),
        // 圆弧：ASBN-009/092/002 —— 三者都是共享码
        "arc_c" => (&["ASBN-092", "ASBN-009", "ASBN-002"], false),
        // 头字段残缺：同样落 ASBN-009/092
        "attr_incomplete" => (&["ASBN-009", "ASBN-092", "ASBN-002"], false),
        // 文件名与 `/PROG` 不一致：ASBN-008 是上下文行，不排他（真机反例见 RGXDEMO04）
        "prog_file_mismatch" => (&["ASBN-008"], false),
        // 外部轴 GP2：2026-12-08 第二轮实测 T2MOT 拒收，报的是 ASBN-038 Invalid group number
        // （我们原先猜的 ASBN-092 不对）⇒ 两个都留着
        "gp2_unsupported" => (&["ASBN-038", "ASBN-092"], false),
        // 一行多个 J：ASBN-092
        "joint_multi_per_line" => (&["ASBN-092"], false),
        // 裸 LF：COPY 报通用尾行（不排他）
        "bare_lf" => (&["ASBN-002", "Error occurred during load"], false),
        // 双 CR / 孤立 CR（2026-12-08 探针实踩过的行尾形态）：同样只有通用尾行可循
        "double_cr" | "lone_cr" => (&["ASBN-002", "Error occurred during load"], false),
        // 空位置块：2026-12-08 第三轮实测（R3EMPTY1）ASBN-082
        "empty_position_block" => (&["ASBN-082"], false),
        // `END` 带参数：第三轮实测（R3ENDA01）ASBN-092 Undefined instruction
        "end_with_args" => (&["ASBN-092"], false),
        // `/POS` 段里的 `!` 注释：第三轮实测（R3CMT01）ASBN-082
        "pos_section_comment" => (&["ASBN-082"], false),
        // 笛卡尔块缺 CONFIG：2026-12-08 第二轮实测**确实拒收**（ASBN-082 Syntax error in position data,
        // line 53 column 9）⇒ 硬拒是对的；与 `joint_config` 共享 ASBN-082，故不排他。
        "cartesian_no_config" => (&["ASBN-082"], false),
        _ => (&[], false),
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

    // ④b 两边都判「不接受」时，**理由还得核**。
    //
    //   两个 `false` 相等 ≠ 一致：RG 因关节块带 CONFIG 拒收、而我因笛卡尔缺 CONFIG 判不可装载，
    //   布尔值碰巧一样但背因完全不同（「双假一致」）。
    //   而「有一个凭据撞上」也不等于同因：ASBN 码是多因共享的（见 `evidence_spec`）
    //   ⇒ 只有**排他凭据**才敢判 `一致`，共享凭据只能判「粗粒度吻合」。
    if rg_registered == Some(false) && !facts.rg_loadable {
        // 凭据 = `asbn[]` 原文 + `compile.copy_message`（裸 LF 这类可能只有回执正文、没有 ASBN）。
        let mut evidence = report.asbn.join(" ");
        if let Some(msg) = report.compile.as_ref().and_then(|c| c.copy_message.clone()) {
            evidence.push(' ');
            evidence.push_str(&msg);
        }
        let mut exclusive_hit: Vec<&str> = Vec::new();
        let mut coarse_hit: Vec<&str> = Vec::new();
        let mut unknown: Vec<&str> = Vec::new();
        let mut unmatched: Vec<&str> = Vec::new();
        for code in &facts.rg_loadable_codes {
            let (tokens, exclusive) = evidence_spec(code);
            if tokens.is_empty() {
                unknown.push(code.as_str());
                continue;
            }
            let hit = tokens.iter().any(|t| evidence.contains(t));
            match (hit, exclusive) {
                (true, true) => exclusive_hit.push(code.as_str()),
                (true, false) => coarse_hit.push(code.as_str()),
                (false, _) => unmatched.push(code.as_str()),
            }
        }
        // 同一错因可能在多个位置块上各报一次 ⇒ 展示时去重（判定仍逐块逐一核）。
        let unique_codes: Vec<String> = {
            let mut seen: Vec<String> = Vec::new();
            for c in &facts.rg_loadable_codes {
                if !seen.contains(c) {
                    seen.push(c.clone());
                }
            }
            seen
        };
        let rgx_desc = if unique_codes.is_empty() {
            facts.rg_loadable_reasons.join("；")
        } else {
            unique_codes.join("、")
        };
        let verdict = if facts.rg_loadable_codes.is_empty() {
            FieldVerdict::Pending {
                missing: "rgx 侧没有错因码（旧版本 compat？）⇒ 无法核对拒收理由".into(),
            }
        } else if report.asbn.is_empty() && report.compile.is_none() {
            FieldVerdict::Pending {
                missing: "RG 报告既没有 asbn[] 也没有 compile 回执 ⇒ 无凭据可核".into(),
            }
        } else if !unmatched.is_empty() {
            FieldVerdict::Differ {
                rg: format!("RG 拒收凭据：{evidence}"),
                rgx: format!(
                    "rgx 错因码：{rgx_desc}（其中 {} 在 RG 凭据里找不到 ⇒ 不是同因）",
                    unmatched.join("、")
                ),
            }
        } else if !unknown.is_empty() {
            FieldVerdict::Pending {
                missing: format!(
                    "rgx 错因 {} 尚未建立 RG 凭据映射（待实测）⇒ 既不算同因也不算异因",
                    unknown.join("、")
                ),
            }
        } else if coarse_hit.is_empty() {
            FieldVerdict::Same
        } else {
            FieldVerdict::Coarse {
                rg: format!("RG 拒收凭据：{evidence}"),
                rgx: format!("rgx 错因码：{rgx_desc}"),
                why: format!(
                    "{} 只对上了多因共享的 ASBN（如 ASBN-092/009/002/008）⇒ 只能算粗粒度吻合，不能确认为同因",
                    coarse_hit.join("、")
                ),
            }
        };
        fields.push(FieldDiff {
            field: "rg_reject_reason".into(),
            label: "拒收理由是否同因".into(),
            verdict,
        });
    }

    // ④c 已注册行数：RG 侧 `SHOW PROG` 的 `Lines: N` ↔ rgx 侧 `/MN` 语句数。
    //
    //   2026-12-08 第二轮实测：`Lines` 统计的是 `/MN` 语句行数，**`END ;` 也计入**
    //   （2 条运动 + `END ;` ⇒ `Lines: 3`；3 条运动 ⇒ `Lines: 3`）。
    //   这条能抓到「注册成功但静默漏编了一行」——只比布尔值抓不到。
    if report.compile.as_ref().and_then(|c| c.registered) == Some(true) {
        fields.push(
            match (
                report.compile.as_ref().and_then(|c| c.registered_lines),
                facts.mn_statements,
            ) {
                (Some(rg), Some(rgx)) => {
                    if rg == rgx {
                        FieldDiff {
                            field: "registered_lines".into(),
                            label: "已注册行数".into(),
                            verdict: FieldVerdict::Same,
                        }
                    } else {
                        FieldDiff {
                            field: "registered_lines".into(),
                            label: "已注册行数".into(),
                            verdict: FieldVerdict::Differ {
                                rg: format!("RG 侧 Lines={rg}"),
                                rgx: format!("rgx 侧 /MN 语句数={rgx}（口径：含 `END ;`）"),
                            },
                        }
                    }
                }
                (Some(rg), None) => FieldDiff {
                    field: "registered_lines".into(),
                    label: "已注册行数".into(),
                    verdict: FieldVerdict::Pending {
                        missing: format!("rgx 侧没数出 `/MN` 语句数（RG 侧 Lines={rg}）"),
                    },
                },
                (None, _) => FieldDiff {
                    field: "registered_lines".into(),
                    label: "已注册行数".into(),
                    verdict: FieldVerdict::Pending {
                        missing: "RG 报告没有 compile.registered_lines".into(),
                    },
                },
            },
        );
    }

    // ④d 上下文（PR 表 / 帧表指纹）：两边吃的是不是**同一份前提**。
    //
    //   结论一致但前提不同，等于两个人在算不同的题。指纹来自 `rgx check --json` 的 `context`
    //   与 RG 报告的 `context`（新 schema）；**只比指纹，不比路径**（跨机器路径必然不同）。
    if let Some(rgctx) = &report.context {
        for (field, label, rg, rgx) in [
            (
                "pr_table_fnv64",
                "PR 表指纹",
                rgctx.pr_table_fnv64.clone(),
                facts.check_pr_fnv64.clone(),
            ),
            (
                "frames_fnv64",
                "帧表指纹",
                rgctx.frames_fnv64.clone(),
                facts.check_frames_fnv64.clone(),
            ),
            (
                "context_model",
                "体检用机型",
                rgctx.model.clone(),
                facts.check_model.clone(),
            ),
        ] {
            let verdict = match (rg, rgx) {
                (None, None) => continue,
                (None, Some(_)) => FieldVerdict::Pending {
                    missing: format!("RG 报告没给 {label}"),
                },
                (Some(_), None) => FieldVerdict::Pending {
                    missing: format!("rgx 侧没给 {label}（`--check` 的 context 缺这一项）"),
                },
                (Some(a), Some(b)) => {
                    if a == b {
                        FieldVerdict::Same
                    } else {
                        FieldVerdict::Differ {
                            rg: format!("RG 侧 {a}"),
                            rgx: format!("rgx 侧 {b}"),
                        }
                    }
                }
            };
            fields.push(FieldDiff {
                field: field.into(),
                label: label.into(),
                verdict,
            });
        }
    }

    // ⑤ 未比对项：**rgx 有、RG 报告没有** ⇒ 不当作一致，也不当作不一致，而是单列成缺口。
    //
    //    RG 现在的现场报告只回答「装载器收不收」，不回答「运动学体检结论」。
    //    把它默认为一致 = 用覆盖面冒充一致；把它算成不一致 = 冤枉 RG。
    //    唯一诚实的做法：列出来，并让 `fully_compared` 为 false。
    let mut gaps: Vec<String> = Vec::new();
    if report.context.is_none()
        && (facts.check_pr_fnv64.is_some() || facts.check_frames_fnv64.is_some())
    {
        gaps.push(
            "rgx 侧的上下文指纹（PR 表 / 帧表）RG 报告没有 ⇒ 无法确认两边吃的是同一份前提".into(),
        );
    }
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
    let coarse = fields
        .iter()
        .filter(|f| f.verdict.code() == "coarse")
        .count();
    let verdict = if differ > 0 {
        "不一致"
    } else if pending > 0 || coarse > 0 {
        "待对拍"
    } else {
        "一致"
    };
    // 退出码跟 `rgx check` 对齐：0 只在「真闭全」时给，否则 3（INCOMPLETE）。
    // ⇒ 只查退出码的 CI 脚本不会把「待对拍 / C1 未闭合」当成全一致放行。
    let exit_code = if differ > 0 {
        1
    } else if !gaps.is_empty() || pending > 0 || coarse > 0 {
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
    // `/MN` 段落里的语句行数：`SHOW PROG` 的 `Lines` 口径（实测含 `END ;`）。
    // 行尾可能是 CRLF / LF / 孤立 CR（后者由 compat 单独报），这里只按行首 `序号:` 数。
    let mut mn_statements = 0u64;
    let mut in_mn = false;
    for raw in text.split(['\n', '\r']) {
        let t = raw.trim();
        if t.starts_with("/MN") {
            in_mn = true;
            continue;
        }
        if !in_mn {
            continue;
        }
        if t.starts_with('/') {
            in_mn = false;
            continue;
        }
        let counted = t
            .split_once(':')
            .map(|(no, _)| {
                let no = no.trim();
                !no.is_empty() && no.chars().all(|c| c.is_ascii_digit())
            })
            .unwrap_or(false);
        if counted {
            mn_statements += 1;
        }
    }
    let bare_lf = bytes.iter().filter(|b| **b == b'\n').count();
    let crlf = bytes.windows(2).filter(|w| w == b"\r\n").count();
    // 带上文件名：`/PROG` 名 == 文件名是实测硬规则（ASBN-008），只靠字节查不出来。
    let compat = rgx_fmt::emit::rg_compat_bytes_named(bytes, file_stem);
    RgxFacts {
        program,
        bytes: bytes.len() as u64,
        crlf_only: bare_lf == crlf && bare_lf > 0,
        mn_statements: Some(mn_statements),
        rg_loadable: compat.loadable,
        rg_loadable_reasons: compat.reasons,
        rg_loadable_codes: compat.codes.iter().map(|c| c.to_string()).collect(),
        check_verdict: None,
        check_skipped: Vec::new(),
        check_sections: Vec::new(),
        check_model: None,
        check_pr_fnv64: None,
        check_frames_fnv64: None,
    }
}

const USAGE: &str =
    "usage: rgx diff-rg <rg-report.json> [--ls <program.ls>] [--check <rgx-check.json>] [--json]";

fn json_type_name(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "bool",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// 可选、可为 `null` 的字符串字段：缺省/`null` ⇒ `None`，存在则必须为字符串。
fn optional_json_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    path: &str,
) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(s.clone())),
        Some(other) => Err(format!(
            "{path} 必须是字符串或 null，实际是 {}",
            json_type_name(other)
        )),
    }
}

/// 必填非空字符串字段。
fn require_non_empty_json_string(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    path: &str,
) -> Result<String, String> {
    match obj.get(key) {
        None => Err(format!("{path} 缺失（必须是非空字符串）")),
        Some(serde_json::Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        Some(serde_json::Value::String(_)) => Err(format!("{path} 不能是空字符串")),
        Some(other) => Err(format!(
            "{path} 必须是非空字符串，实际是 {}",
            json_type_name(other)
        )),
    }
}

/// `context.<field>`：缺省/`null` ⇒ `None`；存在必须对象，其 `fnv64` 缺省/`null` ⇒ `None`，
/// 非 null 必须字符串。
fn parse_context_fingerprint(
    ctx: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<Option<String>, String> {
    let path = format!("context.{field}");
    match ctx.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Object(sub)) => {
            optional_json_string(sub, "fnv64", &format!("{path}.fnv64"))
        }
        Some(other) => Err(format!(
            "{path} 必须是对象或 null，实际是 {}",
            json_type_name(other)
        )),
    }
}

/// 从 `rgx check --json` 的输出里取体检结论、逐段明细与程序名。
///
/// **只读它、不重新诊断**：体检口径的唯一实现在 `crate::check`，这里拿的只是它的 JSON。
///
/// `sections[]` 的契约见 `docs/rg-diff-protocol.md` §6；旧的对象形态
/// （`sections.reach.*`）已废弃，但老 JSON 仍然能读（只是没有逐段明细）。
///
/// **严格校验**：顶层必须是对象，`verdict` 必须是非空字符串；`skipped_sections`、
/// `sections[]`、`program`、`context` 及其子字段的类型/数组元素不合格时显式 `Err`
/// （错误带字段路径），不再静默丢段或过滤——否则坏 JSON 会被当成「少几段」的合法体检结论。
pub fn facts_from_check_json(value: &serde_json::Value) -> Result<CheckFacts, String> {
    let obj = match value {
        serde_json::Value::Object(obj) => obj,
        other => {
            return Err(format!(
                "rgx 体检 JSON 顶层必须是对象，实际是 {}（不是 `rgx check --json` 的输出？）",
                json_type_name(other)
            ));
        }
    };

    let verdict = match obj.get("verdict") {
        None => {
            return Err(
                "rgx 体检 JSON 里没有 verdict 字段（不是 `rgx check --json` 的输出？）".to_string(),
            );
        }
        Some(serde_json::Value::String(s)) if !s.is_empty() => s.clone(),
        Some(serde_json::Value::String(_)) => {
            return Err("verdict 必须是非空字符串，实际是空字符串".to_string());
        }
        Some(other) => {
            return Err(format!(
                "verdict 必须是非空字符串，实际是 {}",
                json_type_name(other)
            ));
        }
    };

    let skipped = match obj.get("skipped_sections") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                match item {
                    serde_json::Value::String(s) => out.push(s.clone()),
                    other => {
                        return Err(format!(
                            "skipped_sections[{i}] 必须是字符串，实际是 {}",
                            json_type_name(other)
                        ));
                    }
                }
            }
            out
        }
        Some(other) => {
            return Err(format!(
                "skipped_sections 必须是字符串数组或 null，实际是 {}",
                json_type_name(other)
            ));
        }
    };

    let sections = match obj.get("sections") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        // 旧对象形态（`sections.reach.*`）：兼容读，没有数组明细。
        Some(serde_json::Value::Object(_)) => Vec::new(),
        Some(serde_json::Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                let serde_json::Value::Object(s) = item else {
                    return Err(format!(
                        "sections[{i}] 必须是对象，实际是 {}",
                        json_type_name(item)
                    ));
                };
                let key = require_non_empty_json_string(s, "key", &format!("sections[{i}].key"))?;
                let status =
                    require_non_empty_json_string(s, "status", &format!("sections[{i}].status"))?;
                let name = match s.get("name") {
                    None | Some(serde_json::Value::Null) => key.clone(),
                    Some(serde_json::Value::String(n)) => n.clone(),
                    Some(other) => {
                        return Err(format!(
                            "sections[{i}].name 必须是字符串或 null，实际是 {}",
                            json_type_name(other)
                        ));
                    }
                };
                let reason = match s.get("reason") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(r)) => Some(r.clone()),
                    Some(other) => {
                        return Err(format!(
                            "sections[{i}].reason 必须是字符串或 null，实际是 {}",
                            json_type_name(other)
                        ));
                    }
                };
                out.push(CheckSection {
                    key,
                    name,
                    status,
                    reason,
                });
            }
            out
        }
        Some(other) => {
            return Err(format!(
                "sections 必须是数组、对象（旧形态）或 null，实际是 {}",
                json_type_name(other)
            ));
        }
    };

    let program = optional_json_string(obj, "program", "program")?;

    let (model, pr_table_fnv64, frames_fnv64) = match obj.get("context") {
        None | Some(serde_json::Value::Null) => (None, None, None),
        Some(serde_json::Value::Object(ctx)) => {
            let model = optional_json_string(ctx, "model", "context.model")?;
            let pr_table = parse_context_fingerprint(ctx, "pr_table")?;
            let frames = parse_context_fingerprint(ctx, "frames")?;
            (model, pr_table, frames)
        }
        Some(other) => {
            return Err(format!(
                "context 必须是对象或 null，实际是 {}",
                json_type_name(other)
            ));
        }
    };

    Ok(CheckFacts {
        model,
        pr_table_fnv64,
        frames_fnv64,
        verdict,
        skipped,
        sections,
        program,
    })
}

/// `rgx diff-rg --json` 的**唯一序列化入口**（三端同源 / ADR-002）。
///
/// 为什么抽出来：CLI 的 `--json` 打印路径与 `rgx mcp` 的 `diff_rg` 工具必须给**同一份**
/// 结构化结果；此前 MCP 侧逐字段复刻了一份序列化，两份迟早漂移。现在两端都只调这一个函数
/// （MCP 侧只往上面**加**自己的键，不改任何一个已有键的值）。
///
/// ⚠ 这里只做「把 [`DiffReport`] / [`RgReport`] / [`RgxFacts`] 摊成 JSON」，**不参与判定**：
/// 五态、`fields`/`gaps` 的口径全部在 [`compare`] 里，本函数不许改它们。
///
/// 消费方按字段读，不比字节（`serde_json` 的 `preserve_order` 会随构建形态变化）。
pub fn to_json_value(diff: &DiffReport, report: &RgReport, facts: &RgxFacts) -> serde_json::Value {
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
                FieldVerdict::Coarse { rg, rgx, .. } => (
                    serde_json::Value::String(rg.clone()),
                    serde_json::Value::String(rgx.clone()),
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
    serde_json::json!({
        "program": diff.program,
        "verdict": diff.verdict,
        "exit_code": diff.exit_code,
        "differ": diff.differ_count(),
        "pending": diff.pending_count(),
        "coarse": diff.coarse_count(),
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
                facts.check_model = chk.model;
                facts.check_pr_fnv64 = chk.pr_table_fnv64;
                facts.check_frames_fnv64 = chk.frames_fnv64;
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    }
    let diff = compare(&report, &facts);

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&to_json_value(&diff, &report, &facts))
                .unwrap_or_default()
        );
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
                FieldVerdict::Coarse { rg, rgx, why } => {
                    println!("  [{}] {}", f.verdict.label(), f.label);
                    println!("             RG  侧：{rg}");
                    println!("             rgx 侧：{rgx}");
                    println!("             原因：{why}");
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
            "整体：{}（不一致 {} 项，待对拍 {} 项，粗粒度吻合 {} 项）",
            diff.verdict,
            diff.differ_count(),
            diff.pending_count(),
            diff.coarse_count()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(codes: &[&str]) -> RgxFacts {
        RgxFacts {
            program: "P1".into(),
            bytes: 10,
            crlf_only: true,
            mn_statements: Some(1),
            rg_loadable: false,
            rg_loadable_reasons: codes.iter().map(|c| format!("reason:{c}")).collect(),
            rg_loadable_codes: codes.iter().map(|c| c.to_string()).collect(),
            check_verdict: None,
            check_skipped: Vec::new(),
            check_sections: Vec::new(),
            check_model: None,
            check_pr_fnv64: None,
            check_frames_fnv64: None,
        }
    }

    fn report(asbn: &[&str]) -> RgReport {
        RgReport {
            program: Some("P1".into()),
            bytes: Some(10),
            crlf_only: Some(true),
            compile: Some(Compile {
                copy_message: Some("Error occurred during load".into()),
                registered: Some(false),
                registered_lines: Some(0),
            }),
            asbn: asbn.iter().map(|a| a.to_string()).collect(),
            context: None,
            ..Default::default()
        }
    }

    fn reject_verdict(r: &RgReport, f: &RgxFacts) -> FieldVerdict {
        compare(r, f)
            .fields
            .into_iter()
            .find(|f| f.field == "rg_reject_reason")
            .map(|f| f.verdict)
            .expect("两边都拒收时必须产出「拒收理由」字段")
    }

    #[test]
    fn 排他凭据目前是空集_共享凭据只给粗粒度() {
        // 2026-12-08 第二轮实测：ASBN-082 同时是「关节块带 CONFIG」与「笛卡尔缺 CONFIG」
        // 的拒收理由 ⇒ 不排他 ⇒ 最多判粗粒度吻合（不许判同因）。
        let v = reject_verdict(
            &report(&["ASBN-082 Syntax error"]),
            &facts(&["joint_config"]),
        );
        assert!(matches!(v, FieldVerdict::Coarse { .. }), "{v:?}");
    }

    #[test]
    fn 共享_asbn_只算粗粒度吻合() {
        // ASBN-092 被四类错共享 ⇒ 撞上不算同因
        let v = reject_verdict(
            &report(&["ASBN-092 Undefined instruction"]),
            &facts(&["arc_c"]),
        );
        assert!(matches!(v, FieldVerdict::Coarse { .. }), "{v:?}");
    }

    #[test]
    fn 凭据对不上判不一致() {
        let v = reject_verdict(&report(&["ASBN-082 Syntax error"]), &facts(&["arc_c"]));
        assert!(matches!(v, FieldVerdict::Differ { .. }), "{v:?}");
    }

    #[test]
    fn 笛卡尔缺_config_有实测凭据_只到粗粒度() {
        // 第二轮实测确实拒收（ASBN-082）⇒ 不再是无凭据；但 082 被两类共享 ⇒ 粗粒度
        let v = reject_verdict(
            &report(&["ASBN-082 Syntax error"]),
            &facts(&["cartesian_no_config"]),
        );
        assert!(matches!(v, FieldVerdict::Coarse { .. }), "{v:?}");
    }

    #[test]
    fn 完全没建立凭据映射的错因归待对拍() {
        // 编一个还没建档的错因码：没有凭据可断言 ⇒ 待对拍（不许判同因也不许判异因）
        let v = reject_verdict(
            &report(&["ASBN-082 Syntax error"]),
            &facts(&["no_such_code"]),
        );
        assert!(matches!(v, FieldVerdict::Pending { .. }), "{v:?}");
    }

    #[test]
    fn 多错因里有一个对不上就判不一致() {
        // 存在一个命中就全体放行 = 高置信度假象 ⇒ 必须逐码核，有对不上就是不一致
        let v = reject_verdict(
            &report(&["ASBN-082 Syntax error"]),
            &facts(&["joint_config", "arc_c"]),
        );
        assert!(matches!(v, FieldVerdict::Differ { .. }), "{v:?}");
    }

    #[test]
    fn 裸_lf_可以靠回执正文当凭据() {
        let mut r = report(&[]);
        r.asbn.clear();
        let v = reject_verdict(&r, &facts(&["bare_lf"]));
        assert!(matches!(v, FieldVerdict::Coarse { .. }), "{v:?}");
    }

    fn check_err(v: serde_json::Value, needle: &str) -> String {
        let e = facts_from_check_json(&v).expect_err("坏形 check JSON 必须 Err");
        assert!(
            e.contains(needle),
            "错误信息应包含字段路径 {needle:?}，实际：{e}"
        );
        e
    }

    fn check_ok(v: serde_json::Value) -> CheckFacts {
        facts_from_check_json(&v).expect("合法 check JSON 必须 Ok")
    }

    #[test]
    fn check_json_顶层必须是对象() {
        for bad in [
            serde_json::json!([]),
            serde_json::json!(123),
            serde_json::json!("x"),
            serde_json::json!(null),
        ] {
            check_err(bad, "顶层");
        }
    }

    #[test]
    fn check_json_verdict_必须是非空字符串() {
        for bad in [
            serde_json::json!({"verdict": null}),
            serde_json::json!({"verdict": 123}),
            serde_json::json!({"verdict": ""}),
        ] {
            check_err(bad, "verdict");
        }
        let e = facts_from_check_json(&serde_json::json!({"foo": 1})).expect_err("缺 verdict");
        assert!(e.contains("没有 verdict"), "保留『没有 verdict』语义：{e}");
    }

    #[test]
    fn check_json_skipped_sections_严格校验() {
        check_err(
            serde_json::json!({"verdict":"PASS","skipped_sections":"x"}),
            "skipped_sections",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","skipped_sections":["ok", 7]}),
            "skipped_sections[1]",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","skipped_sections":[null]}),
            "skipped_sections[0]",
        );
        assert!(
            check_ok(serde_json::json!({"verdict":"INCOMPLETE"}))
                .skipped
                .is_empty()
        );
        assert!(
            check_ok(serde_json::json!({"verdict":"INCOMPLETE","skipped_sections":null}))
                .skipped
                .is_empty()
        );
        assert_eq!(
            check_ok(serde_json::json!({"verdict":"INCOMPLETE","skipped_sections":["本体碰撞"]}))
                .skipped,
            vec!["本体碰撞".to_string()]
        );
    }

    #[test]
    fn check_json_sections_严格校验() {
        check_err(
            serde_json::json!({"verdict":"PASS","sections":"x"}),
            "sections",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":123}),
            "sections",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[null]}),
            "sections[0]",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[42]}),
            "sections[0]",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"status":"PASS"}]}),
            "sections[0].key",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"reach"}]}),
            "sections[0].status",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":123,"status":"PASS"}]}),
            "sections[0].key",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"reach","status":false}]}),
            "sections[0].status",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"reach","status":"PASS","name":42}]}),
            "sections[0].name",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"reach","status":"PASS","reason":[]}]}),
            "sections[0].reason",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"","status":"PASS"}]}),
            "sections[0].key",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","sections":[{"key":"reach","status":""}]}),
            "sections[0].status",
        );

        let ok = check_ok(serde_json::json!({
            "verdict":"PASS",
            "sections":[{"key":"reach","status":"PASS"}]
        }));
        assert_eq!(ok.sections.len(), 1);
        assert_eq!(
            ok.sections[0],
            CheckSection {
                key: "reach".into(),
                name: "reach".into(),
                status: "PASS".into(),
                reason: None,
            },
            "name 缺省默认 key"
        );
        let ok = check_ok(serde_json::json!({
            "verdict":"PASS",
            "sections":[{"key":"reach","name":null,"status":"PASS","reason":null}]
        }));
        assert_eq!(ok.sections[0].name, "reach");
        assert_eq!(ok.sections[0].reason, None);
        let ok = check_ok(serde_json::json!({
            "verdict":"PASS",
            "sections":{"reach":{"status":"PASS"}},
            "skipped_sections":[],
            "context":{"frames":null}
        }));
        assert!(ok.sections.is_empty(), "旧对象形态兼容为无数组明细");
        assert!(
            check_ok(serde_json::json!({"verdict":"PASS","sections":null}))
                .sections
                .is_empty()
        );
        assert!(
            check_ok(serde_json::json!({"verdict":"PASS","sections":[]}))
                .sections
                .is_empty()
        );
    }

    #[test]
    fn check_json_program_严格校验() {
        check_err(
            serde_json::json!({"verdict":"PASS","program":123}),
            "program",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","program":[]}),
            "program",
        );
        assert_eq!(
            check_ok(serde_json::json!({"verdict":"PASS","program":null})).program,
            None
        );
        assert_eq!(
            check_ok(serde_json::json!({"verdict":"PASS"})).program,
            None
        );
        assert_eq!(
            check_ok(serde_json::json!({"verdict":"PASS","program":"P1"})).program,
            Some("P1".to_string())
        );
    }

    #[test]
    fn check_json_context_严格校验() {
        check_err(
            serde_json::json!({"verdict":"PASS","context":"x"}),
            "context",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":[]}),
            "context",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":{"model":123}}),
            "context.model",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":{"pr_table":"x"}}),
            "context.pr_table",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":{"pr_table":{"fnv64":123}}}),
            "context.pr_table.fnv64",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":{"frames":[]}}),
            "context.frames",
        );
        check_err(
            serde_json::json!({"verdict":"PASS","context":{"frames":{"fnv64":123}}}),
            "context.frames.fnv64",
        );

        let ok = check_ok(serde_json::json!({"verdict":"PASS","context":null}));
        assert_eq!(ok.model, None);
        assert_eq!(ok.pr_table_fnv64, None);
        assert_eq!(ok.frames_fnv64, None);
        let ok = check_ok(serde_json::json!({
            "verdict":"PASS",
            "context":{"model":null,"pr_table":null,"frames":null}
        }));
        assert_eq!(ok.model, None);
        assert_eq!(ok.pr_table_fnv64, None);
        assert_eq!(ok.frames_fnv64, None);
        let ok = check_ok(serde_json::json!({
            "verdict":"PASS",
            "program":"P1",
            "skipped_sections":[],
            "sections":[{"key":"reach","name":"可达性","status":"PASS","reason":null}],
            "context":{
                "model":"R558",
                "pr_table":{"fnv64":"aaaaaaaaaaaaaaaa"},
                "frames":null
            }
        }));
        assert_eq!(ok.verdict, "PASS");
        assert_eq!(ok.model.as_deref(), Some("R558"));
        assert_eq!(ok.pr_table_fnv64.as_deref(), Some("aaaaaaaaaaaaaaaa"));
        assert_eq!(ok.frames_fnv64, None);
        assert_eq!(ok.program.as_deref(), Some("P1"));
        assert_eq!(ok.sections[0].name, "可达性");
    }
}
