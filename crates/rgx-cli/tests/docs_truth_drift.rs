//! 文档真源防漂移门（triage 报告 §4.1 top-1）。
//!
//! 判据：`docs/acceptance-gates.md` / `PROGRESS.md` / `docs/pending-todos.md` /
//! `docs/plan.md` / `docs/handoff-2026-12-27.md` 的已收敛表述不得回退到旧口径：
//!
//! 1. `acceptance-gates.md` G3.1：T-03 已收（v30–v34 / `39336d2` / `113859d` / 真机 27/27），
//!    不再写「仍未闭（条款级）/ FANUC 语义仍未确认」；
//! 2. `PROGRESS.md` 顶部当前任务与时间线 12-10/11/12/13 同步（T-03 收口、K4 已收口、
//!    G3.1① 1226/1226、requirements 不再是 v23、上次更新不是 2026-12-09）；
//! 3. `PROGRESS.md` T-06 / T-03 复选框已勾（与 pending-todos/requirements 一致）；
//! 4. `pending-todos.md` 表头已刷新：列出 #8/#18/#49/#51/#265 状态、不再写旧 2026-12-02
//!    「开放项只剩 T-10/T-11/T-03」；
//! 5. `plan.md` T-03 不再挂账、不再写「真机只支撑 F/N / U/D 不泛化 / T/B 无样本」；
//! 6. `handoff-2026-12-27.md` 标注历史归档 + PR #309–#317 已合入 main + `Refs: #5` 是挂载串号非 #5。
//! 7. `docs/requirements.md` 的变更历史表版本号（`| **vN** |`）必须唯一，禁止撞号（如两行 v101）。
//!
//! **负控（防纸面绿）**：把上述旧句分别注入临时副本，`check_complete` 必须返回 Err；
//! 未注入时临时副本必须 Ok（证明不是「恒红」或「只查不存在的文件」）。

use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_file(root: &Path, rel: &str) -> Result<String, String> {
    let path = root.join(rel);
    std::fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn require_all(what: &str, text: &str, needles: &[&str]) -> Result<(), String> {
    for needle in needles {
        if !text.contains(needle) {
            return Err(format!("{what}: 缺少收敛后口径 '{needle}'"));
        }
    }
    Ok(())
}

fn forbid_all(what: &str, text: &str, needles: &[&str]) -> Result<(), String> {
    for needle in needles {
        if text.contains(needle) {
            return Err(format!("{what}: 仍含过时旧句 '{needle}'"));
        }
    }
    Ok(())
}

fn check_acceptance_gate_g31(text: &str) -> Result<(), String> {
    let row = text
        .lines()
        .find(|l| l.starts_with("| G3.1 |"))
        .ok_or_else(|| "acceptance-gates: 找不到 | G3.1 | 行".to_string())?;
    forbid_all(
        "acceptance-gates G3.1",
        row,
        &["仍未闭（条款级）", "FANUC 语义仍未确认"],
    )?;
    require_all(
        "acceptance-gates G3.1",
        row,
        &[
            "T-03 已收",
            "v30–v34",
            "39336d2",
            "113859d",
            "27/27",
            "elbow_angle_deg",
            "wrist_x_mm",
            "rgx kin cfg",
            "derive_with_model",
        ],
    )
}

fn progress_top(text: &str) -> Result<&str, String> {
    let start = text
        .find("## 当前任务")
        .ok_or_else(|| "PROGRESS: 找不到 ## 当前任务".to_string())?;
    let end = text[start..]
        .find("## 里程碑")
        .map(|i| start + i)
        .ok_or_else(|| "PROGRESS: 找不到 ## 里程碑".to_string())?;
    Ok(&text[start..end])
}

fn check_progress(text: &str) -> Result<(), String> {
    let top = progress_top(text)?;
    forbid_all(
        "PROGRESS 顶部",
        top,
        &[
            "K4 仍需工位",
            "G3.1① 金标准差分未复跑",
            "requirements **v23**",
            "上次更新**：2026-12-09",
        ],
    )?;
    require_all(
        "PROGRESS 顶部",
        top,
        &[
            "T-03 构型字母已收口",
            "v30–v34",
            "39336d2",
            "113859d",
            "27/27",
            "1226/1226",
            "K4 CR-14iA/L 真机核 `<ParallelLink>` 已完成",
            "2027-01-02",
        ],
    )?;
    forbid_all("PROGRESS 待办", text, &["- [ ] **T-06", "- [ ] T-03"])?;
    require_all("PROGRESS 待办", text, &["- [x] **T-06", "- [x] **T-03"])
}

fn check_pending_todos(text: &str) -> Result<(), String> {
    let end = text
        .find("## T-01")
        .ok_or_else(|| "pending-todos: 找不到 ## T-01".to_string())?;
    let head = &text[..end];
    forbid_all(
        "pending-todos 表头/总表",
        head,
        &[
            "当前开放项只剩：T-10（控制器）、T-11 第 2/3 件（运动窗口）、T-03（真机手册）",
            "最后更新：2026-12-02 晚",
            "| P3 | T-03 |",
        ],
    )?;
    require_all(
        "pending-todos 表头/总表",
        head,
        &[
            "最后更新：2027-01-02",
            "#8",
            "#18",
            "#49",
            "#51",
            "#265",
            "T-03 已收",
            "~~T-03~~",
            "#318",
            "#319",
            "固定余量",
        ],
    )
}

fn check_plan(text: &str) -> Result<(), String> {
    forbid_all(
        "plan.md",
        text,
        &[
            "构型字母真机语义仍挂账（T-03）",
            "构型映射待 S4",
            "真机只支撑 F/N 一个字母，U/D 留出不泛化、T/B 无样本",
        ],
    )?;
    require_all(
        "plan.md",
        text,
        &[
            "T-03 构型字母已收口",
            "39336d2",
            "113859d",
            "27/27",
            "rgx kin cfg",
        ],
    )
}

fn check_handoff_1227(text: &str) -> Result<(), String> {
    let top = text
        .split("\n## 续节：")
        .next()
        .ok_or_else(|| "handoff-2026-12-27: 无法切出头部".to_string())?;
    require_all(
        "handoff-2026-12-27 头部",
        top,
        &[
            "历史记录",
            "PR **#309–#317 均已合入 main**",
            "5d3374f",
            "87d5e30",
            "Refs: #5",
            "挂载串号",
            "不表示",
            "issue #5",
        ],
    )
}

fn g21_summary_check(what: &str, text: &str, forbidden: &[&str]) -> Result<(), String> {
    forbid_all(what, text, forbidden)?;
    require_all(what, text, &["20 表面用例 20/20", "第21组整体包含"])
}

fn check_g21_architecture(text: &str) -> Result<(), String> {
    g21_summary_check(
        "architecture-decisions G2.1",
        text,
        &[
            "G2.1 已 20/20",
            "G2.1 的 20/20 判据",
            "G2.1 的 20/20 **必须走自研路径**",
            "G2.1 的 20/20 在两种配置",
            "**不受影响**：20/20",
        ],
    )
}

fn check_g21_error_bands(text: &str) -> Result<(), String> {
    g21_summary_check(
        "error-bands G2.1",
        text,
        &[
            "穷举 20/20、实时模式无漏报",
            "G2.1 的 20/20 是构造用例",
            "20/20 对凹度零证据",
        ],
    )
}

fn check_g21_plan(text: &str) -> Result<(), String> {
    g21_summary_check("plan.md G2.1", text, &["内核 v0 已收口（20/20 + 无漏报）"])
}

fn check_g21_requirements(text: &str) -> Result<(), String> {
    g21_summary_check(
        "requirements G2.1",
        text,
        &["碰撞 20/20（G2.1）", "G2.1（20/20 边界用例）"],
    )
}

fn check_requirements_versions(text: &str) -> Result<(), String> {
    use std::collections::BTreeSet;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut duplicates: BTreeSet<String> = BTreeSet::new();
    let mut count = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("| **v") else {
            continue;
        };
        let Some(end) = rest.find("**") else {
            return Err(format!("requirements: 版本号行无法解析：{trimmed}"));
        };
        let digits = &rest[..end];
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!(
                "requirements: 非法版本号 v{digits}（只允许 v+数字）"
            ));
        }
        let ver = format!("v{digits}");
        count += 1;
        if !seen.insert(ver.clone()) {
            duplicates.insert(ver);
        }
    }
    if count == 0 {
        return Err("requirements: 找不到任何 | **vN** | 变更历史版本号".to_string());
    }
    if !duplicates.is_empty() {
        let list: Vec<String> = duplicates.into_iter().collect();
        return Err(format!(
            "requirements: 变更历史版本号重复（撞号）：{}",
            list.join(", ")
        ));
    }
    Ok(())
}

type DocCheck = fn(&str) -> Result<(), String>;

fn check_complete(root: &Path) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let checks: [(&str, DocCheck); 10] = [
        ("docs/acceptance-gates.md", check_acceptance_gate_g31),
        ("PROGRESS.md", check_progress),
        ("docs/pending-todos.md", check_pending_todos),
        ("docs/plan.md", check_plan),
        ("docs/plan.md", check_g21_plan),
        ("docs/handoff-2026-12-27.md", check_handoff_1227),
        ("docs/architecture-decisions.md", check_g21_architecture),
        ("docs/error-bands.md", check_g21_error_bands),
        ("docs/requirements.md", check_g21_requirements),
        ("docs/requirements.md", check_requirements_versions),
    ];
    for (rel, check) in checks {
        match read_file(root, rel) {
            Ok(text) => {
                if let Err(e) = check(&text) {
                    errors.push(e);
                }
            }
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

const FILES: [&str; 8] = [
    "docs/acceptance-gates.md",
    "PROGRESS.md",
    "docs/pending-todos.md",
    "docs/plan.md",
    "docs/handoff-2026-12-27.md",
    "docs/architecture-decisions.md",
    "docs/error-bands.md",
    "docs/requirements.md",
];

fn temp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "rgx_docs_drift_{tag}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|x| x.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("docs")).expect("create temp docs dir");
    d
}

fn copy_repo_docs(root: &Path, tmp: &Path) {
    for rel in FILES {
        let src = root.join(rel);
        let dst = tmp.join(rel);
        std::fs::copy(&src, &dst)
            .unwrap_or_else(|e| panic!("copy {} -> {}: {e}", src.display(), dst.display()));
    }
}

#[test]
fn docs_truth_sources_are_converged_in_repo() {
    let root = repo_root();
    if let Err(errors) = check_complete(&root) {
        panic!(
            "文档真源防漂移门 FAIL（{} 条）：\n{}",
            errors.len(),
            errors.join("\n")
        );
    }
}

#[test]
fn stale_sentence_injected_into_temp_copy_makes_drift_gate_fail() {
    let root = repo_root();
    let tmp = temp_root("neg");
    copy_repo_docs(&root, &tmp);
    check_complete(&tmp).expect("未注入旧句的临时副本必须通过（证明门不是在空转）");

    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "docs/acceptance-gates.md",
            "**T-03 已收（2026-12-12",
            "**仍未闭（条款级）**：构型字母的 **FANUC 语义仍未确认**（旧句注入）",
            "仍未闭（条款级）",
        ),
        (
            "PROGRESS.md",
            "K4 CR-14iA/L 真机核 `<ParallelLink>` 已完成",
            "K4 仍需工位（旧句注入）",
            "K4 仍需工位",
        ),
        (
            "PROGRESS.md",
            "- [x] **T-06",
            "- [ ] **T-06",
            "- [ ] **T-06",
        ),
        (
            "docs/pending-todos.md",
            "**最后更新：2027-01-02（文档真源收敛场）**。",
            "> 最后更新：2026-12-02 晚（当前开放项只剩：T-10（控制器）、T-11 第 2/3 件（运动窗口）、T-03（真机手册））",
            "当前开放项只剩",
        ),
        (
            "docs/plan.md",
            "**T-03 构型字母已收口（2026-12-12",
            "构型字母真机语义仍挂账（T-03）（旧句注入）",
            "构型字母真机语义仍挂账（T-03）",
        ),
        (
            "docs/handoff-2026-12-27.md",
            "> **历史记录（2026-12-27 场，已归档）**：",
            "> 常规记录（旧版未归档）：",
            "历史记录",
        ),
        (
            "docs/architecture-decisions.md",
            "G2.1 的 20 表面用例 20/20（另第21组整体包含用例已补，见 acceptance-gates）。",
            "G2.1 已 20/20。（旧摘要注入）",
            "G2.1 已 20/20",
        ),
        (
            "docs/error-bands.md",
            "穷举 20 表面用例 20/20 + 第21组整体包含（interference）、实时模式无漏报",
            "穷举 20/20、实时模式无漏报（旧摘要注入）",
            "穷举 20/20、实时模式无漏报",
        ),
        (
            "docs/plan.md",
            "内核 v0 已收口（20 表面用例 20/20 + 无漏报 + 第21组整体包含）",
            "内核 v0 已收口（20/20 + 无漏报）（旧摘要注入）",
            "内核 v0 已收口（20/20 + 无漏报）",
        ),
        (
            "docs/requirements.md",
            "碰撞 20 表面用例 20/20 + 第21组整体包含（G2.1）",
            "碰撞 20/20（G2.1）（旧摘要注入）",
            "碰撞 20/20（G2.1）",
        ),
        (
            "docs/requirements.md",
            "| **v102** | 2027-01-02 | **任务 L",
            "| **v101** | 2027-01-02 | **任务 L",
            "版本号重复（撞号）：v101",
        ),
    ];

    for (rel, from, to, expect) in cases {
        copy_repo_docs(&root, &tmp);
        let path = tmp.join(rel);
        let text = std::fs::read_to_string(&path).expect("read temp copy");
        assert!(text.contains(from), "注入锚点 '{from}' 不在 {rel}");
        std::fs::write(&path, text.replacen(from, to, 1)).expect("write injected copy");
        let errors =
            check_complete(&tmp).expect_err(&format!("注入旧句后门必须红：{rel} -> '{expect}'"));
        assert!(
            errors.iter().any(|e| e.contains(expect)),
            "期望错误含 '{expect}'，实得 {errors:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
