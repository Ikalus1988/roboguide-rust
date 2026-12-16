//! `.ls` 导出后的自动装载器校验：只调 `rgx compat ls <file> --json`（同源 CLI），
//! 读它的 JSON 结论给窗口显示 `rg_loadable` 绿/红与错因码。

use std::path::Path;

use super::traj::{rgx_command, rgx_path};

/// `rgx compat ls --json` 的窗口侧摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct LsCompatReport {
    /// RG 装载器是否接受（`rgx compat` 的 `loadable`）。
    pub loadable: bool,
    /// 错因码（如 `ASBN-009`）；loadable=true 时为空。
    pub codes: Vec<String>,
    /// 人读原因（原样来自判据）。
    pub reasons: Vec<String>,
    /// 校验程序名（文件名 stem 或 --name）。
    pub program: String,
    /// 校验子进程/解析失败时的错误（此时 loadable=false，用于红色提示）。
    pub error: Option<String>,
}

impl LsCompatReport {
    pub fn error(msg: impl Into<String>) -> Self {
        LsCompatReport {
            loadable: false,
            codes: Vec::new(),
            reasons: Vec::new(),
            program: String::new(),
            error: Some(msg.into()),
        }
    }

    /// 解析 `rgx compat ls --json` 的 stdout。
    pub fn parse_json(text: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("compat JSON 解析失败：{e}"))?;
        let loadable = v
            .get("loadable")
            .and_then(|x| x.as_bool())
            .ok_or_else(|| "compat JSON 缺 loadable 字段".to_string())?;
        let strings = |key: &str| -> Vec<String> {
            v.get(key)
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let program = v
            .get("program")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        Ok(LsCompatReport {
            loadable,
            codes: strings("codes"),
            reasons: strings("reasons"),
            program,
            error: None,
        })
    }
}

/// 起 `rgx compat ls <path> --json` 并解析结论（退出码 0/1 都是正常结论，2 是输入错）。
pub fn check_ls_compat(bin: Option<&Path>, path: &Path) -> Result<LsCompatReport, String> {
    let bin = rgx_path(bin);
    let output = rgx_command(&bin)
        .arg("compat")
        .arg("ls")
        .arg(path)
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
            "rgx compat ls 没有输出 JSON（退出码 {:?}）：{}",
            output.status.code(),
            if stderr.is_empty() {
                "stdout/stderr 均为空"
            } else {
                stderr.as_str()
            }
        ));
    }
    LsCompatReport::parse_json(&stdout).map_err(|e| {
        format!(
            "rgx compat ls 输出不可读（退出码 {:?}）：{e}{}",
            output.status.code(),
            if stderr.is_empty() {
                String::new()
            } else {
                format!("\n{stderr}")
            }
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positive_control_loadable_true_has_no_codes() {
        let text = r#"{"path":"RGXDEMO01.ls","program":"RGXDEMO01","bytes":1444,
            "crlf_only":true,"loadable":true,"codes":[],"reasons":[]}"#;
        let rep = LsCompatReport::parse_json(text).expect("正控 JSON 必须可读");
        assert!(rep.loadable);
        assert!(rep.codes.is_empty());
        assert!(rep.reasons.is_empty());
        assert_eq!(rep.program, "RGXDEMO01");
        assert!(rep.error.is_none());
    }

    #[test]
    fn negative_control_loadable_false_keeps_codes_and_reasons() {
        let text = r#"{"path":"BAD01.ls","program":"BAD01","bytes":20,
            "crlf_only":false,"loadable":false,
            "codes":["ASBN-092","ASBN-082"],"reasons":["位置块带 CONFIG","缺 /POS 段头"]}"#;
        let rep = LsCompatReport::parse_json(text).expect("负控 JSON 必须可读");
        assert!(!rep.loadable);
        assert_eq!(rep.codes, vec!["ASBN-092", "ASBN-082"]);
        assert_eq!(rep.reasons.len(), 2);
    }

    #[test]
    fn malformed_json_is_an_error() {
        assert!(LsCompatReport::parse_json("not json").is_err());
        assert!(
            LsCompatReport::parse_json(r#"{"codes":[]}"#)
                .unwrap_err()
                .contains("loadable")
        );
        let err = LsCompatReport::error("boom");
        assert!(!err.loadable);
        assert_eq!(err.error.as_deref(), Some("boom"));
    }
}
