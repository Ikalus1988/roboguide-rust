//! 常用机型快捷选机（D2–D3）：按 `Robot Library` 自动扫本地 `*-3d.def`。
//!
//! 四款是用户点名的常见机型：`R2000iC_210F` / `M-900iB_280` / `M-900iB_360` /
//! `M-900iB_400L`。库目录与 `rgx-kin` 同源（`RGX_ROBOT_LIB` 优先，否则
//! `%ProgramData%/FANUC/ROBOGUIDE/Robot Library`）；这里只做文件名匹配，不读 def 内容。

use std::path::{Path, PathBuf};

use rgx_kin::model::robot_library_dir;

/// 一款常用机型的匹配规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickModel {
    /// 界面按钮上的短名：`210F` / `280` / `360` / `400L`
    pub label: &'static str,
    /// ROBOGUIDE 库里的标准文件名主干（`<stem>-3d.def`）。
    pub stem: &'static str,
    /// 备选匹配（标准文件名不在时按子串找，用于不同安装版本的命名差异）。
    pub aliases: &'static [&'static str],
}

/// 用户点名的四款常见机型（固定顺序，界面按钮顺序与之一致）。
pub const QUICK_MODELS: &[QuickModel] = &[
    QuickModel {
        label: "210F",
        stem: "R2000iC_210F",
        aliases: &["R2000iC_210F", "210F"],
    },
    QuickModel {
        label: "280",
        stem: "M-900iB_280",
        aliases: &["M-900iB_280"],
    },
    QuickModel {
        label: "360",
        stem: "M-900iB_360",
        aliases: &["M-900iB_360"],
    },
    QuickModel {
        label: "400L",
        stem: "M-900iB_400L",
        aliases: &["M-900iB_400L"],
    },
];

/// 扫描结果的一行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickModelEntry {
    pub label: &'static str,
    pub stem: &'static str,
    /// 找到的 `*-3d.def` 绝对路径；`None` = 本机 Robot Library 里没有。
    pub path: Option<PathBuf>,
}

/// 扫描本机 Robot Library，返回四款常用机型的可用路径。
pub fn scan_library(dir: &Path) -> Vec<QuickModelEntry> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with("-3d.def"))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    QUICK_MODELS
        .iter()
        .map(|q| QuickModelEntry {
            label: q.label,
            stem: q.stem,
            path: pick_match(&files, q),
        })
        .collect()
}

/// 当前本机 Robot Library 目录（与 `rgx kin` 同源）。
pub fn library_dir() -> PathBuf {
    robot_library_dir()
}

fn pick_match(files: &[PathBuf], q: &QuickModel) -> Option<PathBuf> {
    let exact = format!("{}-3d.def", q.stem.to_ascii_lowercase());
    if let Some(p) = files.iter().find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(&exact))
    }) {
        return Some(p.clone());
    }
    let aliases: Vec<String> = q.aliases.iter().map(|a| a.to_ascii_lowercase()).collect();
    files
        .iter()
        .find(|p| {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                return false;
            };
            let lower = name.to_ascii_lowercase();
            if lower.contains("_tui") || lower.contains("_dress") {
                return false;
            }
            aliases.iter().any(|a| lower.contains(a))
        })
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_name_wins_over_tui_variant() {
        let files = vec![
            PathBuf::from("R2000iC_210F_TUI-3d.def"),
            PathBuf::from("R2000iC_210F-3d.def"),
        ];
        assert_eq!(
            pick_match(&files, &QUICK_MODELS[0]),
            Some(PathBuf::from("R2000iC_210F-3d.def"))
        );
    }

    #[test]
    fn alias_match_falls_back_when_exact_missing() {
        let files = vec![PathBuf::from("R2000iC_210F-3d.def")];
        let q = QuickModel {
            label: "210F",
            stem: "R2000iC_210",
            aliases: &["210F"],
        };
        assert_eq!(
            pick_match(&files, &q),
            Some(PathBuf::from("R2000iC_210F-3d.def"))
        );
        assert_eq!(pick_match(&[], &q), None);
    }

    #[test]
    fn scan_nonexistent_dir_yields_four_unavailable_entries() {
        let entries = scan_library(Path::new("/nonexistent/roboguide-robot-library"));
        assert_eq!(entries.len(), QUICK_MODELS.len());
        assert!(entries.iter().all(|e| e.path.is_none()));
    }

    #[test]
    fn scan_temp_dir_finds_all_four() {
        let base =
            std::env::temp_dir().join(format!("rgx-quick-models-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for q in QUICK_MODELS {
            std::fs::write(base.join(format!("{}-3d.def", q.stem)), "<RobotCadFolder/>").unwrap();
        }
        let entries = scan_library(&base);
        for (entry, q) in entries.iter().zip(QUICK_MODELS) {
            assert_eq!(entry.label, q.label);
            assert_eq!(
                entry.path.as_ref().unwrap().file_name().unwrap().to_str(),
                Some(format!("{}-3d.def", q.stem).as_str())
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
