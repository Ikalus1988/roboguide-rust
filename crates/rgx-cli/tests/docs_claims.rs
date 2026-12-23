//! 用户文档声明与代码事实对齐：v0.2.1 签收清单 / MCP 指南 / README 常用命令。
//!
//! 纯 stdlib 读仓内文档；负例只在内存字符串上验证断言有牙，不写任何仓内文件。

use std::path::{Path, PathBuf};

const TOOLS_15: &[&str] = &[
    "list_models",
    "fk",
    "ik",
    "parse_ls",
    "sample_program",
    "check_collision",
    "diff_golden",
    "check_program",
    "check_batch",
    "scan",
    "emit_ls",
    "validate_chunk",
    "compat_ls",
    "diff_rg",
    "studio_apply_ops",
];

const LOCAL_PATH_MARKERS: &[&str] = &[
    "c:/users/",
    "c:\\users\\",
    "/mnt/c/users/",
    "file:///c:/users",
    ".cindy-worktrees",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_doc(name: &str) -> String {
    let path = repo_root().join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn check_checklist(text: &str) -> Result<(), String> {
    if text.contains("14 个工具") {
        return Err("release checklist 仍含旧口径 '14 个工具'".to_string());
    }
    if !text.contains("15 个工具") {
        return Err("release checklist 缺少 '15 个工具'".to_string());
    }
    for tool in TOOLS_15 {
        if !text.contains(tool) {
            return Err(format!("release checklist 工具名单缺少 {tool}"));
        }
    }
    Ok(())
}

fn check_mcp_guide(text: &str) -> Result<(), String> {
    if text.contains("当前 14 个") {
        return Err("mcp-guide 仍含旧口径 '当前 14 个'".to_string());
    }
    if !text.contains("当前 15 个") {
        return Err("mcp-guide 缺少 '当前 15 个'".to_string());
    }
    for tool in TOOLS_15 {
        if !text.contains(tool) {
            return Err(format!("mcp-guide 工具表缺少 {tool}"));
        }
    }
    Ok(())
}

fn check_readme(text: &str) -> Result<(), String> {
    for needle in [
        "rgx compat ls",
        "rgx compat scan",
        "rgx check <dir> --model <M> --compat --json",
        "rgx studio apply",
        "15 个离线 MCP 工具",
        "其中 14 个只读、emit_ls 可选落盘",
    ] {
        if !text.contains(needle) {
            return Err(format!("README 常用命令缺少 '{needle}'"));
        }
    }
    if text.contains("15 个只读") {
        return Err("README 不得把 15 个工具全部描述成只读（emit_ls 可选落盘）".to_string());
    }
    Ok(())
}

fn check_no_local_paths(text: &str) -> Result<(), String> {
    let lower = text.to_ascii_lowercase();
    for marker in LOCAL_PATH_MARKERS {
        if lower.contains(marker) {
            return Err(format!("文档残留本机绝对路径标记 '{marker}'"));
        }
    }
    Ok(())
}

#[test]
fn release_checklist_claims_15_tools() {
    let text = read_doc("docs/release-checklist-v0.2.1.md");
    check_checklist(&text).unwrap_or_else(|e| panic!("{e}"));

    // 负例有牙：旧数字必须被拦下。
    let stale = text.replace("15 个工具", "14 个工具");
    assert!(check_checklist(&stale).is_err());
    // 负例有牙：漏掉任一工具名必须被拦下。
    let missing_tool = text.replace("studio_apply_ops", "studio_removed");
    assert!(check_checklist(&missing_tool).is_err());
}

#[test]
fn mcp_guide_lists_15_tools() {
    let text = read_doc("docs/mcp-guide.md");
    check_mcp_guide(&text).unwrap_or_else(|e| panic!("{e}"));

    // 负例有牙：漏一个工具名 / 旧工具数都必须被拦下。
    let missing_tool = text.replace("studio_apply_ops", "studio_removed");
    assert!(check_mcp_guide(&missing_tool).is_err());
    let stale = text.replace("当前 15 个", "当前 14 个");
    assert!(check_mcp_guide(&stale).is_err());
}

#[test]
fn readme_commands_cover_new_surface() {
    let text = read_doc("README.md");
    check_readme(&text).unwrap_or_else(|e| panic!("{e}"));

    // 负例有牙：缺 --compat 或缺 studio apply 都必须被拦下。
    let missing_compat = text.replace("--compat", "--no-such-flag");
    assert!(check_readme(&missing_compat).is_err());
    let missing_studio = text.replace("rgx studio apply", "rgx studio removed");
    assert!(check_readme(&missing_studio).is_err());
    // 负例有牙：把 15 个工具全说成只读必须被拦下。
    let all_readonly = text.replace("其中 14 个只读、emit_ls 可选落盘", "15 个只读");
    assert!(check_readme(&all_readonly).is_err());
}

#[test]
fn docs_exist_valid_utf8_and_desensitized() {
    for name in [
        "README.md",
        "docs/mcp-guide.md",
        "docs/release-checklist-v0.2.1.md",
    ] {
        let path = repo_root().join(name);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let text =
            std::str::from_utf8(&bytes).unwrap_or_else(|e| panic!("{name} 不是合法 UTF-8: {e}"));
        check_no_local_paths(text).unwrap_or_else(|e| panic!("{name}: {e}"));
    }

    // 负例有牙：本机路径标记必须被拦下。
    assert!(check_no_local_paths("see file:///c:/users/someone/doc.md").is_err());
}
