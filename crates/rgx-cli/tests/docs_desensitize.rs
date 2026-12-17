//! 历史 `docs/` 去敏防回流：公网仓文档不得再出现本机用户名 / 本机绝对路径 /
//! 本机 worktree 路径（N4 审计 RUST-P3-1 的历史文档清扫）。
//!
//! 判据：递归扫描 `docs/**/*.md`（并带上根 `README.md`、`CLAUDE.md`），任何大小写
//! 变体命中以下任一模式即 FAIL 并打印 `<path>:<line>: <snippet>`：
//! - 本机用户名（`eric jia` / URL 编码 `eric%20jia`）
//! - Windows/macOS 本机用户目录绝对路径（`c:/users/`、`c:\users\`、`/mnt/c/users/`）
//! - 本机 `file:` 用户目录链接（`file:///c:/users`）
//! - Cindy 工作区目录固定路径（`.cindy-worktrees`）
//!
//! 只扫文档，不误伤代码/样例路径；占位词（`<Windows 绝对路径>`、`%USERPROFILE%`、
//! `$HOME`、`<worktree>`）与数据根指针 `D:\roboguide-rust-data\` 不在黑名单。

use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &[
    "eric jia",
    "eric%20jia",
    "c:/users/",
    "c:\\users\\",
    "/mnt/c/users/",
    "file:///c:/users",
    ".cindy-worktrees",
];

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            out.push(path);
        }
    }
}

#[test]
fn docs_have_no_local_username_absolute_paths_or_worktree_dirs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    collect_markdown(&root.join("docs"), &mut files);
    for name in ["README.md", "CLAUDE.md"] {
        let p = root.join(name);
        if p.is_file() {
            files.push(p);
        }
    }
    assert!(
        files.len() >= 90,
        "应扫描至少 90 份 docs markdown（实得 {}，路径解析错会假绿）",
        files.len()
    );

    let mut hits = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file)
            .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        for (lineno, line) in text.lines().enumerate() {
            let lower = line.to_ascii_lowercase();
            for pat in FORBIDDEN {
                if let Some(pos) = lower.find(pat) {
                    let raw_pos = lower[..pos].chars().count();
                    let start = line
                        .char_indices()
                        .nth(raw_pos)
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    let end = line.len().min(start + 160);
                    hits.push(format!(
                        "{}:{}: matched '{}': {}",
                        file.display(),
                        lineno + 1,
                        pat,
                        &line[start..end]
                    ));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "docs 残留本机用户名/绝对路径/worktree 固定路径（{} 处）:\n{}",
        hits.len(),
        hits.join("\n")
    );
}
