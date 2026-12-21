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
    ///
    /// 可选数组/程序名缺省仍为空，但**存在**时类型必须正确；错类型显式返回带字段的 `Err`。
    pub fn parse_json(text: &str) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("compat JSON 解析失败：{e}"))?;
        let obj = v
            .as_object()
            .ok_or_else(|| "compat JSON 顶层必须是对象".to_string())?;
        let loadable = match obj.get("loadable") {
            None => return Err("compat JSON 缺 loadable 字段".to_string()),
            Some(serde_json::Value::Bool(b)) => *b,
            Some(_) => return Err("compat JSON 字段 loadable 类型错：应为 bool".to_string()),
        };
        let strings = |field: &str| -> Result<Vec<String>, String> {
            match obj.get(field) {
                None => Ok(Vec::new()),
                Some(serde_json::Value::Array(arr)) => arr
                    .iter()
                    .enumerate()
                    .map(|(i, x)| {
                        x.as_str().map(str::to_string).ok_or_else(|| {
                            format!("compat JSON 字段 {field}[{i}] 类型错：应为字符串")
                        })
                    })
                    .collect(),
                Some(_) => Err(format!("compat JSON 字段 {field} 类型错：应为数组")),
            }
        };
        let program = match obj.get("program") {
            None => String::new(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err("compat JSON 字段 program 类型错：应为字符串".to_string()),
        };
        Ok(LsCompatReport {
            loadable,
            codes: strings("codes")?,
            reasons: strings("reasons")?,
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
    fn rejects_wrong_typed_fields_with_field_path() {
        let cases: &[(&str, &str)] = &[
            ("[]", "顶层"),
            (r#"{"loadable":"true"}"#, "loadable"),
            (r#"{"loadable":1}"#, "loadable"),
            (r#"{"loadable":true,"codes":"ASBN-009"}"#, "codes"),
            (r#"{"loadable":true,"codes":[1,"x"]}"#, "codes[0]"),
            (r#"{"loadable":false,"reasons":{"a":1}}"#, "reasons"),
            (r#"{"loadable":true,"reasons":["ok",false]}"#, "reasons[1]"),
            (r#"{"loadable":true,"program":99}"#, "program"),
        ];
        for (text, needle) in cases {
            let err = LsCompatReport::parse_json(text)
                .expect_err(&format!("错类型 JSON 必须 Err：{text}"));
            assert!(err.contains(needle), "错误消息应含 {needle}：{err}");
        }
    }

    #[test]
    fn optional_fields_default_to_empty() {
        let rep = LsCompatReport::parse_json(r#"{"loadable":true}"#).unwrap();
        assert!(rep.loadable);
        assert!(rep.codes.is_empty());
        assert!(rep.reasons.is_empty());
        assert_eq!(rep.program, "");
        assert!(rep.error.is_none());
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
