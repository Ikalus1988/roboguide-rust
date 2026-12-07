//! 点位表：从轨迹里取出「每段的目标点」，可改，再导出成程序。
//!
//! ## 现状（如实）
//!
//! 工作台的数据源是 **采样后的轨迹**（`traj.jsonl`），不是 `.ls` 的 `/POS` 记录
//! ⇒ 能确定的「点位」只有**每段运动的目标点**（段末采样）。所以：
//!
//! - 点位表 = 每个运动段一行（段末的关节角 + TCP）；
//! - 导出按**关节段**（`J from → to`）写 `moves.json`，**不保留原程序的直线/圆弧语义**
//!   （L/C 需要一个 `Pose→Pose` 的 moves.json 行，而我们的行里只有关节角）。
//!   这条不是"缺陷"，是「数据源决定了能改什么」——要保住 L/C 得让 CLI 顺带吐
//!   `/POS` 的笛卡尔值，那属于 `rgx-cli`（别人的地盘）。
//!
//! ## 导出走谁
//!
//! `rgx emit ls <moves.json> --name <程序名> --out <文件.ls>`（本仓 `docs/prd-2026-12-07.md`
//! 记的调用形态）。`rgx emit` 目前**不在本 worktree 的 `rgx-cli` 里**（在 DS worker 的分支）
//! ⇒ 调用失败时把 CLI 原话报回去，不吞。

use std::path::{Path, PathBuf};
use std::process::Command;

use super::traj::{Traj, rgx_path};

/// 一个可编辑点位。
#[derive(Debug, Clone, PartialEq)]
pub struct PointRow {
    /// 显示名（`M0` / `M1` …，段号）。
    pub name: String,
    /// 来自哪个运动段。
    pub move_index: usize,
    /// 该段结束时刻（秒）。
    pub t_s: f64,
    /// 6 个关节角（度）—— 可直接改。
    pub joints: [f64; 6],
    /// TCP 位置（mm），随关节角由 FK 决定（只读，用来给改动兜底校验）。
    pub tcp: [f64; 3],
    /// 人类备注（做成注释写进导出件）。
    pub comment: String,
}

/// 点位表。
#[derive(Debug, Clone, PartialEq)]
pub struct PointTable {
    pub program_name: String,
    pub rows: Vec<PointRow>,
    pub notes: Vec<String>,
    /// 有人改过（UI 里提示「未导出」）。
    pub dirty: bool,
}

impl PointTable {
    /// 从轨迹的**段末采样**取点位。
    pub fn from_traj(traj: &Traj, program_name: &str) -> Result<PointTable, String> {
        let mut rows: Vec<PointRow> = Vec::new();
        let mut notes = Vec::new();
        // **起始点必须补一行**：每段运动是「起点 + 终点」，而表格的每一行是**一个可编辑的点位**。
        // 少了起始点，导出时 `windows(2)` 会把**第一段整段丢掉**，且程序的起点会变成上一段的终点
        // ⇒ 导出的程序能写出来、能跑，但轨迹是错的。宁可表格多一行，也不要静默丢一段。
        let Some(first) = traj.points.first() else {
            return Err(format!("{} 里没有可用的运动段", traj.source));
        };
        let Some(first_joints) = first.joints else {
            return Err(format!(
                "第 0 段的起点没有关节角（先 complete() 补角再建点位表）"
            ));
        };
        rows.push(PointRow {
            name: "START".to_owned(),
            move_index: 0,
            t_s: first.t_s,
            joints: first_joints,
            tcp: first.tcp.unwrap_or([0.0; 3]),
            comment: String::new(),
        });
        let mut i = 0usize;
        while i < traj.points.len() {
            let move_index = traj.points[i].move_index;
            let mut last = i;
            while last + 1 < traj.points.len() && traj.points[last + 1].move_index == move_index {
                last += 1;
            }
            let p = traj.points[last];
            let Some(j) = p.joints else {
                return Err(format!(
                    "第 {move_index} 段的目标点没有关节角（先 complete() 补角再建点位表）"
                ));
            };
            rows.push(PointRow {
                name: format!("M{move_index}"),
                move_index,
                t_s: p.t_s,
                joints: j,
                tcp: p.tcp.unwrap_or([0.0; 3]),
                comment: String::new(),
            });
            i = last + 1;
        }
        if rows.is_empty() {
            return Err(format!("{} 里没有可用的运动段", traj.source));
        }
        notes.push(
            "点位 = 起始点 + 每段运动的目标点（数据源是采样轨迹，不是 .ls 的 /POS 记录）"
                .to_string(),
        );
        notes.push(
            "导出按关节段写（J from→to）；原程序的直线/圆弧语义不保留 —— 见模块注释".to_string(),
        );
        Ok(PointTable {
            program_name: program_name.to_string(),
            rows,
            notes,
            dirty: false,
        })
    }

    /// 点位 → `moves.json` 的 JSON（`rgx emit ls` / `rgx kin traj` 都吃这个格式）。
    pub fn to_moves_json(&self, seconds_per_hop: f64) -> serde_json::Value {
        let secs = if seconds_per_hop.is_finite() && seconds_per_hop > 0.0 {
            seconds_per_hop
        } else {
            1.0
        };
        let mut moves = Vec::new();
        for w in self.rows.windows(2) {
            moves.push(serde_json::json!({
                "kind": "J",
                "from": w[0].joints,
                "to": w[1].joints,
                "seconds": secs,
                "term": "FINE",
            }));
        }
        serde_json::json!({
            "program": self.program_name,
            "notes": self.notes,
            "moves": moves,
        })
    }

    /// 同上，序列化成文本（缩进 2，方便人读/diff）。
    pub fn to_moves_json_text(&self, seconds_per_hop: f64) -> String {
        let v = self.to_moves_json(seconds_per_hop);
        serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string())
    }

    /// 写 `moves.json` 到指定路径。
    pub fn export_moves(&self, path: &Path, seconds_per_hop: f64) -> Result<(), String> {
        if self.rows.len() < 2 {
            return Err("点位少于 2 个：一个运动段都构不出来".to_string());
        }
        let text = self.to_moves_json_text(seconds_per_hop);
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("建目录 {} 失败：{e}", dir.display()))?;
        }
        std::fs::write(path, text).map_err(|e| format!("写 {} 失败：{e}", path.display()))
    }

    /// 导出 `.ls`：先写 `moves.json`，再调 `rgx emit ls`。
    ///
    /// 返回 CLI 的 stdout（调用方原样展示，例如「wrote … .ls」）。
    pub fn export_ls_via_cli(
        &self,
        rgx_bin: Option<&Path>,
        out: &Path,
        seconds_per_hop: f64,
    ) -> Result<String, String> {
        if self.program_name.trim().is_empty() {
            return Err("程序名不能为空（FANUC 要求文件名=程序名）".to_string());
        }
        let tmp = temp_moves_path(&self.program_name);
        self.export_moves(&tmp, seconds_per_hop)?;
        let bin = rgx_path(rgx_bin);
        let output = Command::new(&bin)
            .arg("emit")
            .arg("ls")
            .arg(&tmp)
            .arg("--name")
            .arg(&self.program_name)
            .arg("--out")
            .arg(out)
            .output()
            .map_err(|e| {
                format!(
                    "调不起 rgx（{}）：{e}\n把 rgx 放进 PATH，或设 RGX_BIN=/path/to/rgx",
                    bin.display()
                )
            })?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let hint = if stderr.contains("emit") || stderr.contains("unknown") {
                "\n提示：`rgx emit` 目前不在本 worktree 的 rgx-cli 里（在 DS worker 的分支）；\
                 本功能已按该 CLI 契约接好，命令落地即通"
            } else {
                ""
            };
            return Err(format!(
                "rgx emit ls 失败（退出码 {:?}）：{}\n（中间产物留在 {}）{}",
                output.status.code(),
                stderr.trim(),
                tmp.display(),
                hint
            ));
        }
        Ok(stdout)
    }

    /// 一行摘要（UI/冒烟共用）。
    pub fn summary(&self) -> String {
        format!(
            "{}：{} 个点位（{} 段）{}",
            self.program_name,
            self.rows.len(),
            self.rows.len().saturating_sub(1),
            if self.dirty {
                "，有未导出的修改"
            } else {
                ""
            }
        )
    }
}

fn temp_moves_path(program: &str) -> PathBuf {
    let safe: String = program
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    std::env::temp_dir().join(format!("rgx-studio-{safe}.moves.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::model::StudioModel;
    use crate::studio::traj::{DEFAULT_DT_MS, demo_moves};

    fn synth() -> StudioModel {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/synth6-3d.def");
        StudioModel::from_def(&p).expect("合成 def")
    }

    fn table() -> PointTable {
        let m = synth();
        let mut t = Traj::from_moves(
            Some(&m.model),
            &demo_moves(),
            DEFAULT_DT_MS / 1000.0,
            "demo",
        )
        .expect("演示段采样");
        t.complete(&m.model).expect("补角 + 同源校验");
        PointTable::from_traj(&t, "RGXDEMO01").expect("建点位表")
    }

    #[test]
    fn rows_follow_moves_and_export_moves_json() {
        let t = table();
        // N 段运动 ⇒ N+1 个点位（起始点 + N 个目标点）⇒ 导出 N 段。
        assert_eq!(
            t.rows.len(),
            demo_moves().len() + 1,
            "起始点 + 每段一个目标点"
        );
        assert_eq!(t.rows[0].name, "START");
        assert_eq!(t.rows[1].name, "M0");
        assert!(!t.dirty);
        let v = t.to_moves_json(1.0);
        let moves = v
            .get("moves")
            .and_then(|m| m.as_array())
            .expect("moves 数组");
        assert_eq!(moves.len(), t.rows.len() - 1, "N+1 个点 = N 段");
        assert_eq!(moves.len(), demo_moves().len(), "不能丢掉第一段");
        let first = &moves[0];
        assert_eq!(first.get("kind").and_then(|k| k.as_str()), Some("J"));
        let from = first.get("from").and_then(|x| x.as_array()).expect("from");
        assert_eq!(from.len(), 6);
        assert_eq!(from[0].as_f64(), Some(0.0), "第一段的起点必须是起始点");
        let to = first.get("to").and_then(|x| x.as_array()).expect("to");
        assert_eq!(to[0].as_f64(), Some(35.0), "第一段的终点是 M0");
    }

    #[test]
    fn edit_changes_exported_program() {
        let mut t = table();
        t.rows[1].joints = [10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
        t.dirty = true;
        let v = t.to_moves_json(1.0);
        let moves = v.get("moves").and_then(|m| m.as_array()).unwrap();
        let to = moves[0].get("to").and_then(|x| x.as_array()).unwrap();
        assert_eq!(to[5].as_f64(), Some(60.0), "改过的点位必须出现在导出件里");
        let next_from = moves[1].get("from").and_then(|x| x.as_array()).unwrap();
        assert_eq!(next_from[0].as_f64(), Some(10.0));
        assert!(t.summary().contains("未导出的修改"));
    }

    #[test]
    fn export_moves_writes_parsable_json() {
        let t = table();
        let out = std::env::temp_dir().join("rgx-studio-test-export.moves.json");
        t.export_moves(&out, 1.0).expect("写 moves.json");
        let text = std::fs::read_to_string(&out).expect("读回");
        let v: serde_json::Value = serde_json::from_str(&text).expect("必须是合法 JSON");
        assert!(v.get("moves").is_some());
        let _ = std::fs::remove_file(&out);
    }
}
