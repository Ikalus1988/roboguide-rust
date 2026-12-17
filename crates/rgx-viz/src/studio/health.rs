//! 程序体检（D4–D5）：GUI 的「一键体检」只调 `rgx check --json`，结论口径与 CLI 同源。
//!
//! 不在窗口里另写一套可达/碰撞判据 —— 这里只负责起子进程、解析 CLI 已经产出的 JSON，
//! 并把三态映射成红/黄/绿。

use std::path::Path;

use super::traj::{rgx_command, rgx_path};

/// 体检结论四态（CLI 三态 + GUI 起进程/解析失败时的 Error）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthVerdict {
    Pass,
    Incomplete,
    Fail,
    Error,
}

impl HealthVerdict {
    pub fn from_raw(s: &str) -> Option<Self> {
        match s {
            "PASS" => Some(Self::Pass),
            "INCOMPLETE" => Some(Self::Incomplete),
            "FAIL" => Some(Self::Fail),
            _ => None,
        }
    }

    pub fn raw(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Incomplete => "INCOMPLETE",
            Self::Fail => "FAIL",
            Self::Error => "ERROR",
        }
    }

    /// 红/黄/绿 + 英文状态（颜色同时在 UI 里以 colored_label 呈现）。
    ///
    /// **黄灯不是绿灯**：`INCOMPLETE` 只是「没查全」，文案必须明说不等于 PASS。
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "绿 · PASS",
            Self::Incomplete => "黄 · INCOMPLETE（缺输入项未查，不等于 PASS）",
            Self::Fail => "红 · FAIL",
            Self::Error => "红 · 体检未完成",
        }
    }

    /// 只有真正的 PASS 才算通过；`INCOMPLETE`（黄灯）绝不冒充 PASS。
    pub fn is_pass(self) -> bool {
        matches!(self, Self::Pass)
    }
}

/// 一个体检分项（可达性 / 本体碰撞 / 刀尖碰撞）。
#[derive(Debug, Clone, PartialEq)]
pub struct HealthSection {
    pub key: String,
    pub name: String,
    pub status: String,
    pub reason: Option<String>,
}

/// `rgx check --json` 的窗口侧摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct HealthReport {
    pub verdict: HealthVerdict,
    pub model: String,
    pub program: String,
    pub reach_summary: String,
    pub sections: Vec<HealthSection>,
    pub failed_sections: Vec<String>,
    pub skipped_sections: Vec<String>,
    pub notes: Vec<String>,
    pub error: Option<String>,
}

impl HealthReport {
    pub fn error(msg: impl Into<String>) -> Self {
        HealthReport {
            verdict: HealthVerdict::Error,
            model: String::new(),
            program: String::new(),
            reach_summary: String::new(),
            sections: Vec::new(),
            failed_sections: Vec::new(),
            skipped_sections: Vec::new(),
            notes: Vec::new(),
            error: Some(msg.into()),
        }
    }

    /// 解析 `rgx check --json` 的 stdout。只按字段读，不比 JSON 字节。
    pub fn parse_json(text: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("体检 JSON 解析失败：{e}"))?;
        let raw = v
            .get("verdict")
            .and_then(|x| x.as_str())
            .ok_or_else(|| "体检 JSON 缺 verdict 字段".to_string())?;
        let verdict = HealthVerdict::from_raw(raw)
            .ok_or_else(|| format!("体检 JSON 的 verdict 不认识：{raw}"))?;
        let model = v
            .get("model")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let program = v
            .get("program")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let mut sections = Vec::new();
        let mut reach_summary = String::new();
        if let Some(arr) = v.get("sections").and_then(|x| x.as_array()) {
            for s in arr {
                let key = s
                    .get("key")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let name = s
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or(&key)
                    .to_string();
                let status = s
                    .get("status")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let reason = s
                    .get("reason")
                    .and_then(|x| x.as_str())
                    .filter(|x| !x.is_empty())
                    .map(|x| x.to_string());
                if key == "reach"
                    && let Some(d) = s.get("detail")
                {
                    let points = d.get("points").and_then(|x| x.as_u64()).unwrap_or(0);
                    let ok = d.get("ok").and_then(|x| x.as_u64()).unwrap_or(0);
                    let limit = d.get("limit").and_then(|x| x.as_u64()).unwrap_or(0);
                    let fail = d.get("fail").and_then(|x| x.as_u64()).unwrap_or(0);
                    let mut msg = format!("可达：{ok}/{points} 点");
                    if limit > 0 || fail > 0 {
                        msg.push_str(&format!("（超限 {limit}，不可达 {fail}）"));
                    }
                    reach_summary = msg;
                }
                sections.push(HealthSection {
                    key,
                    name,
                    status,
                    reason,
                });
            }
        }
        let strings = |key: &str| -> Vec<String> {
            v.get(key)
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(HealthReport {
            verdict,
            model,
            program,
            reach_summary,
            sections,
            failed_sections: strings("failed_sections"),
            skipped_sections: strings("skipped_sections"),
            notes: strings("notes"),
            error: None,
        })
    }
}

/// 起 `rgx check <program> --model <def> --json` 并解析结论。
pub fn run_check(bin: Option<&Path>, program: &Path, def: &Path) -> Result<HealthReport, String> {
    let bin = rgx_path(bin);
    let output = rgx_command(&bin)
        .arg("check")
        .arg(program)
        .arg("--model")
        .arg(def)
        .arg("--json")
        .output()
        .map_err(|e| {
            format!(
                "调不起 rgx（{}）：{e}\n把 rgx 放进 PATH，或设 RGX_BIN=/path/to/rgx",
                bin.display()
            )
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stdout.is_empty() {
        return Err(format!(
            "rgx check 没有输出 JSON（退出码 {:?}）：{}",
            output.status.code(),
            if stderr.is_empty() {
                "stdout/stderr 均为空"
            } else {
                stderr.as_str()
            }
        ));
    }
    match HealthReport::parse_json(&stdout) {
        Ok(rep) => Ok(rep),
        Err(e) => Err(format!(
            "rgx check 输出不可读（退出码 {:?}）：{e}\n{}",
            output.status.code(),
            if stderr.is_empty() {
                ""
            } else {
                stderr.as_str()
            }
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_incomplete_with_reach_detail() {
        let text = r#"{"verdict":"INCOMPLETE","model":"M","program":"P",
            "sections":[
              {"key":"reach","name":"可达性","status":"PASS","reason":null,"detail":{"points":5,"ok":5,"limit":0,"fail":0}},
              {"key":"self_collision","name":"本体碰撞","status":"SKIPPED","reason":"缺 --robot-mesh","detail":{}},
              {"key":"tool_collision","name":"刀尖碰撞","status":"SKIPPED","reason":"缺 --obstacle","detail":{}}
            ],
            "failed_sections":[],"skipped_sections":["本体碰撞","刀尖碰撞"],"notes":["n1"]}"#;
        let rep = HealthReport::parse_json(text).unwrap();
        assert_eq!(rep.verdict, HealthVerdict::Incomplete);
        assert!(rep.reach_summary.contains("5/5"));
        assert_eq!(rep.sections.len(), 3);
        assert_eq!(rep.sections[1].status, "SKIPPED");
        assert_eq!(rep.skipped_sections.len(), 2);
    }

    #[test]
    fn maps_fail_and_rejects_garbage() {
        let rep =
            HealthReport::parse_json(r#"{"verdict":"FAIL","model":"M","program":"P"}"#).unwrap();
        assert_eq!(rep.verdict, HealthVerdict::Fail);
        assert!(HealthReport::parse_json("not json").is_err());
        assert!(
            HealthReport::parse_json(r#"{"verdict":"WEIRD"}"#)
                .unwrap_err()
                .contains("不认识")
        );
    }

    #[test]
    fn error_report_is_red() {
        let rep = HealthReport::error("boom");
        assert_eq!(rep.verdict, HealthVerdict::Error);
        assert!(rep.verdict.label().starts_with("红"));
        assert_eq!(rep.error.as_deref(), Some("boom"));
    }

    #[test]
    fn incomplete_is_yellow_and_never_counts_as_pass() {
        let v = HealthVerdict::from_raw("INCOMPLETE").expect("known raw");
        assert_eq!(v, HealthVerdict::Incomplete);
        assert!(!v.is_pass(), "INCOMPLETE 是黄灯，绝不等于 PASS");
        let label = v.label();
        assert!(label.starts_with("黄"), "{label}");
        assert!(label.contains("INCOMPLETE"), "{label}");
        assert!(label.contains("不等于 PASS"), "黄灯文案必须明说：{label}");
        assert!(HealthVerdict::Pass.is_pass());
        assert!(!HealthVerdict::Fail.is_pass());
        assert!(!HealthVerdict::Error.is_pass());
    }
}
