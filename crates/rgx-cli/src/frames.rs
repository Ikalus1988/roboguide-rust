//! 用户/工具坐标系帧表（`$MNUFRAME` / `$MNUTOOL`）→ 位姿换算。
//!
//! 为什么需要（2026-12-01）
//! ----------------------
//! `.ls` 的位置记录带 `UF:n, UT:n`，但 rgx 一直按**原始 XYZWPR** 采样、只打一句
//! 「未应用用户/工具帧」。上一轮把 `$PR[n]` 收端做完后复盘发现同一种病：
//! 交接面写「阻塞在 mcp」，而本仓消费帧表的代码**是 0 行**、输入入口也是 **0 个**。
//!
//! 语义从哪来（**不是猜的，是实测出来的**）
//! --------------------------------------
//! 2026-12-01 用控制器本身做 A/B（写 `$MNUFRAME[1,1]` → 切 `$MNUFRAMENUM=1`
//! → 同一位姿用 `CurPosition.Group(1,0)` 与 `(1,1)` 各读一次）：
//!
//! | UF1 写入 | `Group(1,0)`（基座系） | `Group(1,1)`（用户系） |
//! |---|---|---|
//! | `X:100` | `x=1643.318`（不变） | `x=1543.318`（**减 100**） |
//! | `W:90` | `(1643.318, 0, 1224.677)` | `(1643.318, 1224.677, 0)` |
//! | `P:90` | 同上 | `(-1224.677, 0, 1643.318)` |
//! | `R:90` | 同上 | `(0, -1643.318, 1224.677)` |
//!
//! 三组旋转都**模长守恒**（2049.47）⇒ 纯旋转。逐组反解出轴：
//! `W:90` 对应 `Rx(-90)`、`P:90` 对应 `Ry(-90)`、`R:90` 对应 `Rz(-90)`
//! 作用于基座位姿。⇒ 式子 = **`位姿_用户系 = UF⁻¹ ∘ 位姿_基座系`**，
//! 且 **UF 的旋转 = `Rz(R) · Ry(P) · Rx(W)`** —— 即 **FANUC 的 `W` 就是绕 X 的角、
//! `R` 是绕 Z 的角**（不是「`.va` 字段名反了」）。
//!
//! ⚠ **2026-12-12 归因订正**：本模块当年把这条实测结论写成「`.va` 块的 `W:`/`R:`
//! 前缀名与轴序相反」，于是又给 `.ls` 回读（`[X,Y,Z,R,P,W]`）与 `selrate --sample-wpr`
//! 各补了一层互换 —— 三处补偿其实都是**同一个根因**：`rgx_kin::pose::Pose` 把字段
//! `w` 当成了绕 Z 的角（真机 `SHOW CURPOS` 对拍才发现，见 `crates/rgx-kin/src/pose.rs`
//! 模块文档）。根因修好后控制器侧的 WPR 一律是标准 `(W,P,R)`，**不需要再逐处互换**；
//! 下面三组实测仍然成立（它们是「W 绕 X」的证据），只是不需要补偿层了。
//!
//! 验证强度：位置 3/3 全中（残差 <0.01mm）；姿态 2/3 精确中，
//! `P:90` 那组差 ±180° 是**万向锁的等价位姿**（P=±90 时矩阵逐元素相同）。
//!
//! 工具那半沿用本仓**已被真数据验过**的语义（G3.1① 用它跑到 1226/1226，
//! 定义在 `selrate` 的注释里）：**实测 TCP = 法兰 ∘ 工具变换**。
//!
//! 口径纪律
//! --------
//! - **零帧就是恒等变换**，不特殊对待：UF 全 0 时 `UF⁻¹` 就是单位阵，
//!   所以本模块对「本机帧表全零」这类环境不需要任何分支（也不会假装验过了什么）。
//! - **只应用程序真选中的那一号**：`UFRAME_NUM=0` 是「不应用用户系」的哨兵
//!   （FANUC 语义，实测 0 号恒为世界系），`UTOOL_NUM=0` 同理。名字带 `_NUM=0`
//!   的语句不是帧。
//! - **缺表就说不清**，不许默认按 1 号猜：调用方拿不到对应号 ⇒ 报未应用，
//!   而不是"大概是零帧所以没事"。

use rgx_kin::pose::{Pose, compose, inverse};

/// 一张帧表（用户系或工具系），按号索引。
#[derive(Debug, Clone, Default)]
pub struct FrameTable {
    label: &'static str,
    entries: std::collections::BTreeMap<u32, Pose>,
}

impl FrameTable {
    /// `label` 只用来说清是哪张表（`$MNUFRAME` / `$MNUTOOL`）。
    pub fn new(label: &'static str) -> Self {
        FrameTable {
            label,
            entries: std::collections::BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, index: u32, pose: Pose) {
        self.entries.insert(index, pose);
    }

    pub fn get(&self, index: u32) -> Option<Pose> {
        self.entries.get(&index).copied()
    }

    /// 条目数（报告与测试用；生产路径不靠它判断有无表 —— 空表也是"有表"）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn label(&self) -> &'static str {
        self.label
    }
}

/// 一条帧表条目（`.va` 块里的 `X/Y/Z/W/P/R`）→ 位姿。
///
/// ⚠ **`.va` 块的 `W:` / `R:` 前缀名与轴序相反**（实测定案，见模块文档）：
/// `W:` 的数喂给 `Rx`、`R:` 的数喂给 `Rz`，即 `旋转 = Rz(R_field) · Ry(P) · Rx(W_field)`。
///
/// ⚠ **2026-12-12 字母订正后**：`rgx_kin::pose::Pose` 的字段已与 FANUC 同字母
/// （`w` 绕 X、`r` 绕 Z），`Pose::new` 现在做的就正是 `Rz(R)·Ry(P)·Rx(W)`
/// ⇒ 本函数与 `Pose::new` **等价**，保留它只为把 `.va` 块的字段语义钉在测试里
/// （当年直接用旧 `Pose::new` 喂 `.va` 字段，实测残差 2000+mm，因为旧 `Pose`
/// 把 `w`/`r` 当成了绕 Z/绕 X）。
pub fn frame_pose(x: f64, y: f64, z: f64, w_field: f64, p: f64, r_field: f64) -> Pose {
    let rot = rgx_kin::pose::mat4_mul(
        rgx_kin::pose::mat4_mul(
            rgx_kin::pose::rot_z(r_field.to_radians()),
            rgx_kin::pose::rot_y(p.to_radians()),
        ),
        rgx_kin::pose::rot_x(w_field.to_radians()),
    );
    let mut m = rot;
    m[0][3] = x;
    m[1][3] = y;
    m[2][3] = z;
    Pose::from_mat4(&m)
}

/// 一条位置记录实际选中的帧号（`UF:n, UT:n`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameRefs {
    pub uf: u32,
    pub ut: u32,
}

impl FrameRefs {
    /// 有任何一个非零？全零 = 完全不涉及帧（不必进任何统计）。
    pub fn any_nonzero(&self) -> bool {
        self.uf != 0 || self.ut != 0
    }
}

/// 帧表集合（两张表）+ 应用结果。
#[derive(Debug, Clone, Default)]
pub struct FrameSet {
    pub user: FrameTable,
    pub tool: FrameTable,
}

/// 应用帧之后得到什么。
#[derive(Debug, Clone, PartialEq)]
pub enum FrameOutcome {
    /// 原样返回（没选任何帧，或选中了但变换是恒等）。
    Unchanged,
    /// 应用成功，给出基座系位姿。
    Applied(Pose),
    /// 想应用但表里没有这个号 —— **不许当零帧**，交回让调用方报清楚。
    MissingFrame { which: &'static str, index: u32 },
}

impl FrameSet {
    pub fn new() -> Self {
        FrameSet {
            user: FrameTable::new("$MNUFRAME"),
            tool: FrameTable::new("$MNUTOOL"),
        }
    }

    /// 把「按某帧记录的位姿」换成**基座系**位姿（rgx 全链路的口径）。
    ///
    /// 用户系：`p_base = UF ∘ p_user`（上面 A/B 定案的 `p_user = UF⁻¹ ∘ p_base` 的反解）。
    ///
    /// 工具系：`.ls` 里 `UT:n` 记的是**工具 TCP**；本仓 FK 给的是**法兰**。
    /// 沿用 `selrate` 已验语义：`TCP = 法兰 ∘ T` ⇒ `法兰 = TCP ∘ T⁻¹`。
    /// 两者**依次**作用于同一条记录（先解用户系到基座系，再把工具点退到法兰）。
    pub fn to_base(&self, pose: Pose, refs: FrameRefs) -> FrameOutcome {
        if !refs.any_nonzero() {
            return FrameOutcome::Unchanged;
        }
        let mut out = pose;
        let mut changed = false;
        if refs.uf != 0 {
            let Some(uf) = self.user.get(refs.uf) else {
                return FrameOutcome::MissingFrame {
                    which: self.user.label(),
                    index: refs.uf,
                };
            };
            out = compose(&uf, &out);
            changed = true;
        }
        if refs.ut != 0 {
            let Some(t) = self.tool.get(refs.ut) else {
                return FrameOutcome::MissingFrame {
                    which: self.tool.label(),
                    index: refs.ut,
                };
            };
            out = compose(&out, &inverse(&t));
            changed = true;
        }
        if changed {
            FrameOutcome::Applied(out)
        } else {
            FrameOutcome::Unchanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// 全零帧必须是**恒等**（本机 15 个工位都是这样，不能因此多绕一层）。
    #[test]
    fn a_zero_frame_is_the_identity() {
        let mut set = FrameSet::new();
        set.user.insert(1, Pose::ZERO);
        let p = Pose::new(1643.3185, 0.0, 1224.6772, 0.0, -32.84, -180.0);
        match set.to_base(p, FrameRefs { uf: 1, ut: 0 }) {
            FrameOutcome::Applied(q) => {
                assert!(close(q.x, p.x, 1e-9), "{q:?}");
                assert!(close(q.z, p.z, 1e-9), "{q:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 实测 A/B 定案的式子：UF=`X:100` 时，用户系读数比基座系少 100
    /// ⇒ 从用户系回到基座系要**加回** 100。
    #[test]
    fn a_translated_user_frame_adds_back_the_offset() {
        let mut set = FrameSet::new();
        set.user
            .insert(1, Pose::new(100.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        // 控制器实测：基座 1643.3185 ⇒ 用户系 1543.3185
        let in_user = Pose::new(1543.3185, 0.0, 1224.6772, 0.0, -32.84, -180.0);
        match set.to_base(in_user, FrameRefs { uf: 1, ut: 0 }) {
            FrameOutcome::Applied(q) => {
                assert!(close(q.x, 1643.3185, 1e-3), "回到基座系要加回 100：{q:?}")
            }
            other => panic!("{other:?}"),
        }
    }

    /// 实测 A/B 定案的旋转那半（`R:90` 组）：控制器给出用户系
    /// `(0, -1643.318, 1224.677)`，从它回到基座系必须精确复原。
    #[test]
    fn a_rotated_user_frame_inverts_the_rotation() {
        let mut set = FrameSet::new();
        // 块里写的是 "R: 90" ⇒ 按实测定案要喂给 Rz
        set.user
            .insert(1, frame_pose(0.0, 0.0, 0.0, 0.0, 0.0, 90.0));
        let in_user = Pose::new(0.0, -1643.318, 1224.677, 90.0, -32.84, 0.0);
        match set.to_base(in_user, FrameRefs { uf: 1, ut: 0 }) {
            FrameOutcome::Applied(q) => {
                assert!(close(q.x, 1643.318, 0.01), "回到基座系：{q:?}");
                assert!(close(q.y, 0.0, 0.01), "{q:?}");
                assert!(close(q.z, 1224.677, 0.01), "{q:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 三组实测（`W:90` / `P:90` / `R:90`）都必须能被同一条式子复原 ——
    /// 位置 3/3，残差 <0.01mm。这一条是「`.va` 块的 W/R 与轴序相反」的钉子：
    /// 若把 `frame_pose` 改成标准 `Pose::new` 顺序，本测试立刻红。
    #[test]
    fn the_three_measured_rotation_cases_are_all_reproduced() {
        let base = Pose::new(1643.318, 0.0, 1224.677, 0.0, -32.84, -180.0);
        // (块里写的字段, 控制器给出的用户系位姿)
        let cases = [
            ("W", Pose::new(1643.318, 1224.677, 0.0, 147.16, 0.0, 90.0)),
            ("P", Pose::new(-1224.677, 0.0, 1643.318, 180.0, 57.16, 0.0)),
            ("R", Pose::new(0.0, -1643.318, 1224.677, 90.0, -32.84, 0.0)),
        ];
        for (field, in_user) in cases {
            let mut set = FrameSet::new();
            let uf = match field {
                "W" => frame_pose(0.0, 0.0, 0.0, 90.0, 0.0, 0.0),
                "P" => frame_pose(0.0, 0.0, 0.0, 0.0, 90.0, 0.0),
                _ => frame_pose(0.0, 0.0, 0.0, 0.0, 0.0, 90.0),
            };
            set.user.insert(1, uf);
            match set.to_base(in_user, FrameRefs { uf: 1, ut: 0 }) {
                FrameOutcome::Applied(q) => {
                    let d =
                        ((q.x - base.x).powi(2) + (q.y - base.y).powi(2) + (q.z - base.z).powi(2))
                            .sqrt();
                    assert!(d < 0.01, "{field}:90 复原失败，位置差 {d}mm：{q:?}");
                }
                other => panic!("{field}: {other:?}"),
            }
        }
    }

    /// 工具那半沿用 `selrate` 已验语义：`TCP = 法兰 ∘ T` ⇒ 退工具要乘 `T⁻¹`。
    #[test]
    fn a_tool_frame_is_removed_by_its_inverse() {
        let mut set = FrameSet::new();
        let t = Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        set.tool.insert(1, t);
        let tcp = Pose::new(600.0, 0.0, 500.0, 0.0, 0.0, 0.0);
        match set.to_base(tcp, FrameRefs { uf: 0, ut: 1 }) {
            FrameOutcome::Applied(q) => {
                assert!(close(q.x, 590.0, 1e-9), "法兰 = TCP ∘ T⁻¹：{q:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 用户系与工具系**同时**选中时必须两个都作用（顺序：先用户、再工具）。
    #[test]
    fn both_frames_apply_user_first_then_tool() {
        let mut set = FrameSet::new();
        set.user
            .insert(1, Pose::new(100.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        set.tool.insert(1, Pose::new(10.0, 0.0, 0.0, 0.0, 0.0, 0.0));
        let p = Pose::new(500.0, 0.0, 500.0, 0.0, 0.0, 0.0);
        match set.to_base(p, FrameRefs { uf: 1, ut: 1 }) {
            FrameOutcome::Applied(q) => {
                // 用户系：500 + 100 = 600；工具：600 - 10 = 590
                assert!(close(q.x, 590.0, 1e-9), "{q:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// 全零引用 ⇒ 完全不动（`Unchanged`，让调用方知道没发生变换）。
    #[test]
    fn zero_refs_change_nothing() {
        let set = FrameSet::new();
        let p = Pose::new(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
        assert_eq!(
            set.to_base(p, FrameRefs::default()),
            FrameOutcome::Unchanged
        );
    }

    /// 表里没这个号 ⇒ **明确报缺**，不许当零帧混过去。
    #[test]
    fn a_missing_frame_is_reported_not_silently_treated_as_zero() {
        let set = FrameSet::new();
        let p = Pose::new(1.0, 2.0, 3.0, 0.0, 0.0, 0.0);
        assert_eq!(
            set.to_base(p, FrameRefs { uf: 3, ut: 0 }),
            FrameOutcome::MissingFrame {
                which: "$MNUFRAME",
                index: 3
            }
        );
        assert_eq!(
            set.to_base(p, FrameRefs { uf: 0, ut: 2 }),
            FrameOutcome::MissingFrame {
                which: "$MNUTOOL",
                index: 2
            }
        );
    }
}
