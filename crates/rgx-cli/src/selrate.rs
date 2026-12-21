//! `rgx kin selrate`：IK 选解一致率（G3.1 的分母）**+ 逐条分诊**。
//!
//! 口径：拿 S4 采到的 **(教点关节角, 教点笛卡尔位姿, 控制器构型串)** 三元组当监督信号：
//!
//! 1. 用**教点笛卡尔位姿**做 IK（解出全部收敛解）；
//! 2. 用**约定**把每个解推成构型，按**解支**筛出控制器那一支 ⇒ 我们的选支结果；
//! 3. 比对两件事：
//!    - **选支一致**：请求的支里有没有解（没有 ⇒ 选错支或不可达）；
//!    - **关节一致**：选中的解与**教点关节角**的差（归一化到 (−180,180] 后逐轴比）。
//!
//! ## 为什么还要分诊（11-28 真机基线分逼出来的）
//!
//! 「一致率 0」本身**不告诉你病在哪**。真机 51 姿基线分（issue #2）曾被归因为
//! 「支内多解择一」，但同一批数据算出来的 **FK 模型误差是米级**——厂商 `-3d.def`
//! 是 CAD 摆放、不是运动学真源（docs/kin-model.md §3.5），FK 落不到教点位姿上，
//! 关节级一致率就必然全灭。**模型不对时，比较关节角是没有意义的**。
//!
//! 所以每条样本额外报三件事：
//!
//! - `model_pos_err_mm` / `model_ori_err_deg`：**教点关节角喂进我们的 FK**，
//!   与教点笛卡尔位姿差多少（模型自检；过不了 ⇒ 关节级比较不成立）；
//! - `oracle_joint_err_deg` / `selected_is_oracle`：支内**离真值最近**的那个解有多远、
//!   我们选的是不是它（择一质量的**上界**，与模型误差无关地可比）；
//! - `diagnosis`：这一行属于哪一类病因（模型 / 约定 / 择一 / 不可达 / ok）。
//!
//! 输出：总体一致率 + 逐条记录 + 分诊汇总；`--json` 给机器读。
//! **未校准的东西自带标记**：约定是合成值或某几个字母未辨识时，输出里点名。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use rgx_kin::config::{ConfigConvention, RobotConfig, TieBreak};
use rgx_kin::equiv_fit::ARRIVAL_GAP_DEG;
use rgx_kin::model::RobotModel;
use rgx_kin::pose::Pose;
use serde_json::Value;

/// 加载的运动学模型：**厂商 def 链**（给法兰）或**等效模型**（直接给 TCP）。
///
/// 厂商 def 是 CAD 摆放、不是运动学真源（docs/kin-model.md §3.5）；M-900iB/330L
/// 上它的 FK 与真机差到米级 ⇒ 关节级判据算不出来。等效模型（docs/kin-model.md
/// §3.6）是用标定采样反解出来的，FK 能复现真机位姿，G3.1 的分母才成立。
pub(crate) enum KinModel {
    Def(RobotModel),
    Equiv(Box<rgx_kin::equiv::EquivModel>),
}

impl KinModel {
    pub(crate) fn name(&self) -> String {
        match self {
            KinModel::Def(m) => m.name.clone(),
            KinModel::Equiv(m) => m.name.clone(),
        }
    }

    /// 模型种类（`robot_def` / `equivalent`）——输出里要能一眼看出用的是哪条路径。
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            KinModel::Def(_) => "robot_def",
            KinModel::Equiv(_) => "equivalent",
        }
    }

    /// 该模型是否已经与真机对拍过（没对拍必须在输出里点名）。
    pub(crate) fn calibrated(&self) -> bool {
        match self {
            KinModel::Def(_) => false,
            KinModel::Equiv(m) => m.calibrated,
        }
    }

    /// 关节角 → TCP 位姿。def 链给的是**法兰**，等效模型直接给 **TCP**。
    fn tcp_pose(&self, joints: &[f64]) -> Result<Pose, String> {
        match self {
            KinModel::Def(m) => rgx_kin::fk::forward(m, joints)
                .map(|c| c.tcp_pose())
                .map_err(|e| e.to_string()),
            KinModel::Equiv(m) => m
                .forward(joints)
                .map(|c| c.tcp_pose())
                .map_err(|e| e.to_string()),
        }
    }

    /// 关节角 → TCP 的**齐次阵**（姿态比较用原始阵）。
    ///
    /// ⚠ 为什么不用 `tcp_pose`：那是 `Mat4 → WPR → Mat4` 的**往返** ⇒
    /// **万向锁（P = ±90°）时失真**（`Pose::from_mat4` 在万向锁强制 R = 0）
    /// ⇒ 姿态残差会假大（本机 330L 实测：位置 1e-4mm 的行报 29°~91°）。
    fn tcp_mat(&self, joints: &[f64]) -> Result<rgx_kin::pose::Mat4, String> {
        match self {
            KinModel::Def(m) => rgx_kin::fk::forward(m, joints)
                .map(|c| c.tcp)
                .map_err(|e| e.to_string()),
            KinModel::Equiv(m) => m.forward(joints).map(|c| c.tcp).map_err(|e| e.to_string()),
        }
    }

    /// 这个关节角落在模型适用域里的哪儿（D-002）。
    ///
    /// - 等效模型带 `domain` ⇒ `In` / `Out{reason}`；
    /// - 等效模型是老 JSON（没域）/ `-3d.def` 链 ⇒ `Undefined`（**不许**当域内）。
    fn domain_verdict(&self, joints: &[f64]) -> rgx_kin::equiv::DomainVerdict {
        match self {
            KinModel::Def(_) => rgx_kin::equiv::DomainVerdict::Undefined,
            KinModel::Equiv(m) => m.domain_verdict(joints),
        }
    }

    /// 位姿分辨不出的关节组（空 = 没有）。
    fn indistinguishable_joint_groups(&self) -> Vec<Vec<usize>> {
        match self {
            // def 链：数值判据自己算（M-900iB 的 J4/J6 共轴 ⇒ [3,5]）
            KinModel::Def(m) => rgx_kin::fk::KinematicModel::indistinguishable_joint_groups(m),
            KinModel::Equiv(m) => m.indistinguishable_joint_groups(),
        }
    }

    /// 给 IK 用的接口（IK 只认 `KinematicModel`，换模型不用改 IK）。
    pub(crate) fn as_dyn(&self) -> &dyn rgx_kin::fk::KinematicModel {
        match self {
            KinModel::Def(m) => m,
            KinModel::Equiv(m) => m.as_ref(),
        }
    }
}

/// 一条样本（JSONL 一行）。
struct Sample {
    id: String,
    joints: [f64; 6],
    target: Option<Pose>,
    config: RobotConfig,
    /// 标签同刻性（T-11）：`max|j_deg − target_j_deg|`（度）。
    /// 仅在 `arrived==true` 且行里同时有 `j_deg` 与 `target_j_deg` 时可判定（否则 0）。
    label_gap_deg: f64,
    /// 本行的标签是否取自 `target_j_deg`（= 同刻性的可判定分母成员）。
    target_labelled: bool,
}

/// 单条样本的结果。
struct Row {
    id: String,
    /// 请求的支里找到解了吗。
    found: bool,
    /// 选中的关节角（没找到就是 None）。
    selected: Option<[f64; 6]>,
    /// 与教点关节角的最大逐轴差（度，归一化后）。
    joint_err_deg: Option<f64>,
    /// 选中解的 FK 与教点笛卡尔位姿的偏差（mm / 度）。
    pos_err_mm: Option<f64>,
    ori_err_deg: Option<f64>,
    /// 该支里一个解都没有的原因（人读）。
    note: Option<String>,
    /// **模型自检**：教点关节角喂进我们的 FK，与教点笛卡尔位姿差多少（mm / 度）。
    /// `None` = 样本没有笛卡尔位姿（无法自检）。
    model_pos_err_mm: Option<f64>,
    model_ori_err_deg: Option<f64>,
    /// **适用域**判定（D-002）：`in` / `out(...)` / `undefined`。
    ///
    /// 为什么每行都要存：`model_ok` 的分母必须能说清"排除了几行、为什么"。
    domain: String,
    /// 域外（**不参与** `model_ok` 分母）。`undefined` 不算域外，也不算域内。
    domain_out: bool,
    /// **表示分支行**（D-001）：矩阵对得上、但 WPR 分量落在另一分支 ⇒ 不是误差。
    branch_alias: bool,
    /// **表示差异的机制**（T-08）：`gimbal_lock` / `wpr_branch` / `None`（不是表示差异）。
    ///
    /// 两种机制**不是一回事**，处置也不同：
    /// - `gimbal_lock`：**P = ±90°**（万向锁）⇒ W 与 R 只通过**和**（或差）被定下，
    ///   两者之间的**分配是任意的** ⇒ 连续自由度，不是「翻了个分支」。
    ///   实测（330L 1226 到位行）：65 行 `branch_alias` **全部**落在 |P| = 90.00°。
    /// - `wpr_branch`：离散等价表示 `(W+180, 180−P, R+180)`（同一矩阵、另一支）。
    ///
    /// ⚠ **不要靠收紧阈值来“消灭”这些行**：它们不是误差
    /// （姿态矩阵一致到 1e-5°），收紧阈值只会把它们误判成真误差。
    alias_kind: Option<&'static str>,
    /// 实测侧 WPR（度，仓库口径 `(W, P, R)`）。
    measured_wpr: Option<[f64; 3]>,
    /// 模型侧 WPR（度，仓库口径 `(W, P, R)`；由矩阵经 `Pose::from_mat4` 提取）。
    model_wpr: Option<[f64; 3]>,
    /// 请求支里的候选解个数（择一的作用域大小）。
    candidates: usize,
    /// **等价类口径**的关节误差（度）：位姿分辨不出的关节组（J4/J6 共轴）按**和**比。
    ///
    /// 这台机器上 J4/J6 共轴 ⇒ 位姿只定下它们的和 ⇒ 逐轴比会把「和一样、拆分不同」
    /// 的解判成不一致（真机 51 姿：11 行）。两个口径都报：严格口径是「IK 复原了
    /// 控制器的关节向量吗」，等价类口径是「IK 复原了位姿能定的那部分吗」。
    joint_err_equiv_deg: Option<f64>,
    /// **等价类口径**的支内最优解误差（度）：位姿分辨不出的关节组（J4/J6 共轴）按和比。
    ///
    /// 用来区分两件事：「IK 没搜到真解」还是「真解就在支里、只是 J4/J6 的拆分不可分辨」。
    oracle_joint_err_equiv_deg: Option<f64>,
    /// 支内**离真值最近**的解与教点关节角的最大逐轴差（度）。
    /// 这是「择一」这件事能达到的**上界**——与模型误差无关。
    oracle_joint_err_deg: Option<f64>,
    /// 我们选中的解是不是支内离真值最近的那个（择一是否挑错）。
    selected_is_oracle: Option<bool>,
    /// **择一损失**：我们选中的解比支内最优解差多少度（0 = 没损失）。
    /// 这是无阈值的择一质量指标：并列（距离相同但解不同）也算 0。
    tiebreak_gain_deg: Option<f64>,
    /// **机器歧义的条数**：支内有多少个候选与选中解**在位姿上不可分辨**（等价类
    /// 口径下等价）、但**关节向量不同**（严格口径下不一致）。
    ///
    /// 这台机器 J4/J6 共轴 ⇒ 位姿只定下两轴的**和** ⇒ 支里混着一整条「拆分流形」
    /// （30/0、15/15、0/30 位姿完全一样）。⇒ 这一行的**严格**关节值不是事实，
    /// 是「老师当时把旋转记在哪根轴上」的约定 ⇒ 别拿它当判据。
    ambiguous_splits: usize,
    /// 这一行的病因分类（人读）。
    diagnosis: &'static str,
}

/// 命令行选项。
struct Opts {
    samples: Option<String>,
    model: Option<String>,
    /// 等效模型（标定反解出来的机器）路径；与 `--model` 二选一。
    equiv: Option<String>,
    convention: Option<String>,
    joint_tol_deg: f64,
    pos_tol_mm: f64,
    min_rate: f64,
    /// IK 种子预算（0 = 用默认）。
    max_seeds: Option<usize>,
    /// 用不用「按支造的种子」：会改变落到哪个解族（取决于约定是否与机型对齐，未验证）。
    branch_seed: bool,
    /// 同支多解的择一规则。
    ///
    /// 默认 `min-abs`（各轴绝对值之和最小）：真机 51 姿实测它比 `neutral`
    /// （离零位欧氏更近）好——平均损失 1.94° vs 8.15°、命中 46/51 vs 40/51
    /// （docs/handoff-2026-11-28.md §十一）。
    tie_break: TieBreak,
    /// 模型自检门（mm）：教点关节角喂进 FK 与教点笛卡尔位姿的差超过它 ⇒ 这一行算「模型错」。
    model_tol_mm: f64,
    /// 模型自检门（deg）：姿态残差超过它 ⇒ 这一行算「模型错」（姿态也算，位姿都得对上）。
    model_tol_deg: f64,
    /// 工具偏置（法兰系里的刚体变换）：**实测 TCP = FK 法兰 ∘ 工具变换**。
    /// 采样里的 `xyzwpr_f2` 若是工具点而不是法兰，就靠它把两边对到同一坐标系。
    tool: Option<Pose>,
    /// 只做**模型自检**（不跑 IK）：批量对拍（1000+ 点）用。
    ///
    /// 为什么要它：G3.1 的「1000 点对拍」只关心 **FK 精度**（位置 ≤0.05mm、姿态 ≤0.01°）；
    /// IK 与择一是另一件事（选解一致率）⇒ 批量对拍不必为每个点跑一遍 IK
    /// （1000+ 点 × 76 颗种子 ⇒ 慢十几倍，且与判据无关）。
    model_only: bool,
    /// **只算「到位」的采样行**（`arrived` 字段为 true）。
    ///
    /// 为什么需要它（2026-11-30 新增）：采集端会留下**没到位**的行
    /// （`arrived=false`，姿态没到 ⇒ 记录的是**起点**位姿）。
    /// 不过滤 ⇒ 这些行会进「模型自检」的分母 ⇒ **分母被灌水**
    /// （FK 在起点位姿上当然对得上 ⇒ 白送过门）⇒ 门禁就名不副实了。
    /// ⇒ 批量对拍必须带这个开关 ⇒ 门禁分母 = **真正采到的独立点**。
    require_arrived: bool,
    /// 采样 `xyzwpr_f2` 的后三个分量是不是 **(R, P, W)**（首位是绕 Z 的角）。
    ///
    /// **2026-12-12 字母订正后**：回读对象给的是 `[X, Y, Z, R, P, W]`（这是**仓库旧字母**
    /// 的描述，旧字母把 `r` 当绕 X、`w` 当绕 Z）；换成 FANUC 同名字母就是标准的
    /// `[X, Y, Z, W, P, R]` ⇒ **默认按标准序读**（`w_p_r = true` 是反序开关，
    /// 只在真拿到反序文件时用）。当年选反序是因为字母反着用，现在不用了。
    sample_wpr_rpw: bool,
    json: bool,
}

/// 解析非负有限数值参数（容差类）：拒绝非数字、NaN/±inf 与负值。
fn parse_nonneg_finite_flag(flag: &str, raw: &str, unit: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|_| format!("{flag} needs a finite number >= 0{unit}, got '{raw}'"))?;
    if !v.is_finite() {
        return Err(format!(
            "{flag} must be finite (reject NaN/inf), got '{raw}'"
        ));
    }
    if v < 0.0 {
        return Err(format!(
            "{flag} must be in range >= 0 (finite), got '{raw}'"
        ));
    }
    Ok(v)
}

/// 解析比率参数：必须有限且落在 `[0, 1]`。
fn parse_min_rate_flag(flag: &str, raw: &str) -> Result<f64, String> {
    let v: f64 = raw
        .parse()
        .map_err(|_| format!("{flag} needs a finite ratio in [0,1], got '{raw}'"))?;
    if !v.is_finite() {
        return Err(format!(
            "{flag} must be finite (reject NaN/inf) and in [0,1], got '{raw}'"
        ));
    }
    if !(0.0..=1.0).contains(&v) {
        return Err(format!(
            "{flag} must be in range [0,1] (finite), got '{raw}'"
        ));
    }
    Ok(v)
}

/// `rgx kin selrate --samples <jsonl> --model <label|def> [--convention <json>]`
pub fn run(args: &[&str]) -> ExitCode {
    let mut opts = Opts {
        samples: None,
        model: None,
        equiv: None,
        convention: None,
        joint_tol_deg: 1.0,
        pos_tol_mm: 1.0,
        min_rate: 1.0,
        max_seeds: None,
        branch_seed: false,
        tie_break: TieBreak::MinAbsSum,
        model_tol_mm: 0.05,
        model_tol_deg: 0.01,
        tool: None,
        model_only: false,
        require_arrived: false,
        sample_wpr_rpw: false,
        json: false,
    };
    let mut i = 0usize;
    while i < args.len() {
        match args[i] {
            "--samples" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.samples = Some(v.to_string()),
                    None => {
                        eprintln!("--samples needs a JSONL path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model" | "-m" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.model = Some(v.to_string()),
                    None => {
                        eprintln!("--model needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--equiv" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.equiv = Some(v.to_string()),
                    None => {
                        eprintln!("--equiv needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--convention" => {
                i += 1;
                match args.get(i) {
                    Some(v) => opts.convention = Some(v.to_string()),
                    None => {
                        eprintln!("--convention needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--joint-tol" => {
                i += 1;
                match args.get(i) {
                    Some(raw) => match parse_nonneg_finite_flag("--joint-tol", raw, " degrees") {
                        Ok(v) => opts.joint_tol_deg = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--joint-tol needs degrees");
                        return ExitCode::from(2);
                    }
                }
            }
            "--pos-tol" => {
                i += 1;
                match args.get(i) {
                    Some(raw) => match parse_nonneg_finite_flag("--pos-tol", raw, " mm") {
                        Ok(v) => opts.pos_tol_mm = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--pos-tol needs mm");
                        return ExitCode::from(2);
                    }
                }
            }
            "--min-rate" => {
                i += 1;
                match args.get(i) {
                    Some(raw) => match parse_min_rate_flag("--min-rate", raw) {
                        Ok(v) => opts.min_rate = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--min-rate needs a ratio in [0,1]");
                        return ExitCode::from(2);
                    }
                }
            }
            "--max-seeds" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => opts.max_seeds = Some(v.max(1)),
                    None => {
                        eprintln!("--max-seeds needs a positive integer");
                        return ExitCode::from(2);
                    }
                }
            }
            "--branch-seed" => opts.branch_seed = true,
            "--tie-break" => {
                i += 1;
                match args.get(i) {
                    Some(v) => match TieBreak::parse(v) {
                        Some(t) => opts.tie_break = t,
                        None => {
                            eprintln!(
                                "--tie-break needs neutral | min-abs | wrist-single, got '{v}'"
                            );
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--tie-break needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model-tol-mm" => {
                i += 1;
                match args.get(i) {
                    Some(raw) => match parse_nonneg_finite_flag("--model-tol-mm", raw, " mm") {
                        Ok(v) => opts.model_tol_mm = v,
                        Err(e) => {
                            eprintln!("{e}");
                            return ExitCode::from(2);
                        }
                    },
                    None => {
                        eprintln!("--model-tol-mm needs mm");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model-tol-deg" => {
                i += 1;
                match args.get(i) {
                    Some(raw) => {
                        match parse_nonneg_finite_flag("--model-tol-deg", raw, " degrees") {
                            Ok(v) => opts.model_tol_deg = v,
                            Err(e) => {
                                eprintln!("{e}");
                                return ExitCode::from(2);
                            }
                        }
                    }
                    None => {
                        eprintln!("--model-tol-deg needs degrees");
                        return ExitCode::from(2);
                    }
                }
            }
            "--tool" => {
                i += 1;
                match args.get(i) {
                    Some(v) => {
                        let spec = v.to_string();
                        match crate::parse_tool_transform(&spec) {
                            Ok(t) => opts.tool = Some(t),
                            Err(e) => {
                                eprintln!("{e}");
                                return ExitCode::from(2);
                            }
                        }
                    }
                    None => {
                        eprintln!("--tool needs a JSON path");
                        return ExitCode::from(2);
                    }
                }
            }
            "--sample-wpr" => {
                i += 1;
                match args.get(i).map(|s| s.to_string()) {
                    Some(v) if v == "r-p-w" || v == "rpw" => opts.sample_wpr_rpw = true,
                    Some(v) if v == "w-p-r" || v == "wpr" => opts.sample_wpr_rpw = false,
                    Some(v) => {
                        eprintln!("--sample-wpr needs r-p-w | w-p-r, got '{v}'");
                        return ExitCode::from(2);
                    }
                    None => {
                        eprintln!("--sample-wpr needs a value");
                        return ExitCode::from(2);
                    }
                }
            }
            "--model-only" => opts.model_only = true,
            "--require-arrived" => opts.require_arrived = true,
            "--json" => opts.json = true,
            other => {
                eprintln!("unknown flag {other}");
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let (Some(samples_path), _) = (opts.samples.clone(), ()) else {
        eprintln!("{USAGE}");
        eprintln!("rgx kin selrate 需要 --samples 与（--model 或 --equiv）");
        return ExitCode::from(2);
    };
    if opts.model.is_some() && opts.equiv.is_some() {
        eprintln!("--model 与 --equiv 二选一");
        return ExitCode::from(2);
    }

    let model: KinModel = match (opts.equiv.as_deref(), opts.model.as_deref()) {
        (Some(path), None) => {
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {path}: {e}");
                    return ExitCode::from(2);
                }
            };
            match rgx_kin::equiv::EquivModel::from_json(&text) {
                Ok(m) => KinModel::Equiv(Box::new(m)),
                Err(e) => {
                    eprintln!("INVALID {path}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        (None, Some(spec)) => match crate::kin_resolve_model(spec) {
            Ok(m) => KinModel::Def(m),
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        },
        (None, None) => {
            eprintln!("{USAGE}");
            eprintln!("rgx kin selrate 需要 --samples 与（--model 或 --equiv）");
            return ExitCode::from(2);
        }
        (Some(_), Some(_)) => unreachable!("上面已排除"),
    };
    // 等效模型直接给 TCP，工具偏置对它无意义（给了就报错，别默默忽略）。
    if matches!(model, KinModel::Equiv(_)) && opts.tool.is_some() {
        eprintln!("--tool 不适用于 --equiv：等效模型的输出就是 TCP");
        return ExitCode::from(2);
    }
    let (conv, conv_src, conv_note) = match opts.convention.as_deref() {
        Some(p) => {
            let text = match std::fs::read_to_string(p) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("cannot read {p}: {e}");
                    return ExitCode::from(2);
                }
            };
            match ConfigConvention::from_json(&text) {
                Ok(c) => {
                    let note = if c.synthetic {
                        "约定文件未标 calibrated ⇒ 未与 ROBOGUIDE 对拍".to_string()
                    } else {
                        "约定文件标了 calibrated（仍需用采样数据复核）".to_string()
                    };
                    (c, p.to_string(), Some(note))
                }
                Err(e) => {
                    eprintln!("INVALID {p}: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        None => (
            ConfigConvention::synthetic_default(),
            "synthetic_default".to_string(),
            Some("用合成约定（未与 ROBOGUIDE 对拍）⇒ 结论只在本约定下成立".to_string()),
        ),
    };

    let (samples, arrived_skipped, arrived_unknown) = match load_samples(
        Path::new(&samples_path),
        opts.sample_wpr_rpw,
        opts.require_arrived,
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if samples.is_empty() {
        eprintln!(
            "{samples_path}: no samples（未到位行被跳过 {arrived_skipped} 条、缺 arrived 字段 {arrived_unknown} 条）"
        );
        return ExitCode::from(2);
    }

    let rows: Vec<Row> = evaluate_all(&model, &conv, &samples, &opts);
    let found = rows.iter().filter(|r| r.found).count();
    // **机器歧义行**：支里有「位姿不可分辨、关节向量不同」的候选 ⇒ 这一行的
    // 严格关节值是约定、不是事实 ⇒ 拿它当判据就是在测「老师拧的是哪根轴」。
    let ambiguous_rows = rows.iter().filter(|r| r.ambiguous_splits > 0).count();
    let matched = rows
        .iter()
        .filter(|r| {
            r.found
                && r.joint_err_deg
                    .map(|e| e <= opts.joint_tol_deg)
                    .unwrap_or(false)
                && r.pos_err_mm.map(|e| e <= opts.pos_tol_mm).unwrap_or(false)
        })
        .count();
    let total = rows.len();
    let rate = matched as f64 / total as f64;

    // ── 分诊汇总（11-28 加）────────────────────────────────────────────
    // ── 分账（2026-12-01，D-001 / D-002）──────────────────────────────────────
    // 分母里**只放域内可自检的行**；域外单列、表示分支单列。
    // `domain_undefined`（老模型 JSON / def 链）时没法分账 ⇒ 按旧口径全额参评，
    // 但输出里要明确写「域未定义」，不许让人以为分过账。
    let domain_defined = rows.iter().any(|r| r.domain != "undefined");
    let out_of_domain_rows = rows.iter().filter(|r| r.domain_out).count();
    let branch_flip_rows = rows.iter().filter(|r| r.branch_alias).count();
    // T-11：标签同刻性——分母必须一起报，否则「15 行」是没法核对的话。
    let target_labelled_rows = samples.iter().filter(|s| s.target_labelled).count();
    let arrival_gap_rows = samples
        .iter()
        .filter(|s| s.target_labelled && s.label_gap_deg > ARRIVAL_GAP_DEG)
        .count();
    let arrival_gap_max_deg = samples
        .iter()
        .filter(|s| s.target_labelled)
        .map(|s| s.label_gap_deg)
        .fold(0.0f64, f64::max);
    let scorable = |r: &Row| r.model_pos_err_mm.is_some() && !r.domain_out;
    // 模型自检：教点关节角喂进我们的 FK，能不能复现教点的笛卡尔位姿？
    // 不能 ⇒ 关节级比较（一致率）**不可解释**，别把它当成选解能力的分数。
    let model_known = rows.iter().filter(|r| scorable(r)).count();
    let model_ok = rows
        .iter()
        .filter(|r| {
            scorable(r)
                && r.model_pos_err_mm
                    .map(|e| e <= opts.model_tol_mm)
                    .unwrap_or(false)
        })
        .count();
    // 姿态也要对上：位姿两个门都过才算「模型对」。
    let model_ori_ok = rows
        .iter()
        .filter(|r| {
            scorable(r)
                && r.model_ori_err_deg
                    .map(|e| e <= opts.model_tol_deg)
                    .unwrap_or(false)
        })
        .count();
    let model_gate_pass = model_known > 0 && model_ok == model_known && model_ori_ok == model_known;
    // 等价类口径的命中（位姿分辨不出的关节组按和比）。
    let matched_equiv = rows
        .iter()
        .filter(|r| {
            r.found
                && r.joint_err_equiv_deg
                    .map(|e| e <= opts.joint_tol_deg)
                    .unwrap_or(false)
                && r.pos_err_mm.map(|e| e <= opts.pos_tol_mm).unwrap_or(false)
        })
        .count();
    // **门禁口径 = 等价类**（owner 2026-11-28 拍板，见 docs/acceptance-gates.md G3.1 ②）：
    // 位姿分辨不出的关节组（J4/J6 共轴）按**和**比 ⇒ 严格口径的残差是机器自带歧义、
    // 不是我方缺陷。**严格口径照样报出来、不许藏**（`rate` / `pass_strict`）。
    //
    // 为什么 `pass` 必须跟它走（2026-11-30 修）：此前 `pass`/退出码判的是**严格**口径 ⇒
    // M-900iB/280L 上等价类已经 76/76 = 100%（门 ≥95%），`pass` 却报 false
    // ⇒ 门禁两处口径打架（`scripts/selection_report.py` 按等价类判、CLI 按严格判）。
    let rate_gate = if total == 0 {
        0.0
    } else {
        matched_equiv as f64 / total as f64
    };
    // 择一质量：分两层报。
    // - `tiebreak_*`：**模型无关**——支里有解的行里，我们选的是不是离真值最近的那个
    //   （这是择一规则本身的质量，不受 FK 模型对错影响）；
    // - `selection_*`：再叠加「模型自检过门」——这时关节级比较才有意义。
    let tiebreak_total = rows.iter().filter(|r| r.found).count();
    let tiebreak_hits = rows
        .iter()
        .filter(|r| r.found && r.selected_is_oracle == Some(true))
        .count();
    let selection_total = rows
        .iter()
        .filter(|r| {
            r.model_pos_err_mm
                .map(|e| e <= opts.model_tol_mm)
                .unwrap_or(false)
                && r.found
        })
        .count();
    let selection_hits = rows
        .iter()
        .filter(|r| {
            r.model_pos_err_mm
                .map(|e| e <= opts.model_tol_mm)
                .unwrap_or(false)
                && r.found
                && r.selected_is_oracle == Some(true)
        })
        .count();
    let mut diagnosis_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in &rows {
        *diagnosis_counts.entry(r.diagnosis).or_insert(0) += 1;
    }
    // 支内候选解的规模（择一的作用域）：中位数与最大值。
    let mut cand: Vec<usize> = rows
        .iter()
        .map(|r| r.candidates)
        .filter(|c| *c > 0)
        .collect();
    cand.sort_unstable();
    let cand_median = cand.get(cand.len() / 2).copied().unwrap_or(0);
    let cand_max = cand.last().copied().unwrap_or(0);
    // 择一损失（无阈值指标）：我们选中的解比支内最优解差多少度。
    let gains: Vec<f64> = rows.iter().filter_map(|r| r.tiebreak_gain_deg).collect();
    let gain_mean = if gains.is_empty() {
        0.0
    } else {
        gains.iter().sum::<f64>() / gains.len() as f64
    };
    let gain_max = gains.iter().copied().fold(0.0_f64, f64::max);
    // 支内最优解离真值多远（模型好时应该很小；很大 ⇒ 支里根本没有像样的解）。
    let mut oracle_errs: Vec<f64> = rows.iter().filter_map(|r| r.oracle_joint_err_deg).collect();
    oracle_errs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let oracle_min = oracle_errs.first().copied().unwrap_or(0.0);
    let oracle_median = oracle_errs
        .get(oracle_errs.len() / 2)
        .copied()
        .unwrap_or(0.0);
    let oracle_max = oracle_errs.last().copied().unwrap_or(0.0);
    // 等价类口径的支内最优误差（区分「没搜到」与「机器歧义」）
    let mut oracle_equiv_errs: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.oracle_joint_err_equiv_deg)
        .collect();
    oracle_equiv_errs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let oracle_equiv_median = oracle_equiv_errs
        .get(oracle_equiv_errs.len() / 2)
        .copied()
        .unwrap_or(0.0);
    let oracle_equiv_max = oracle_equiv_errs.last().copied().unwrap_or(0.0);

    if opts.json {
        // 逐条记录先单独构造：json! 宏的递归深度有限，行内字段变多后必须拆出来。
        let row_json: Vec<serde_json::Value> = rows
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.id,
                    "found": r.found,
                    "joint_err_deg": r.joint_err_deg,
                    "joint_err_equiv_deg": r.joint_err_equiv_deg,
                    "pos_err_mm": r.pos_err_mm,
                    "ori_err_deg": r.ori_err_deg,
                    "selected_joints": r.selected,
                    "model_pos_err_mm": r.model_pos_err_mm,
                    "model_ori_err_deg": r.model_ori_err_deg,
                    "domain_out": r.domain_out,
                    "branch_alias": r.branch_alias,
                    "alias_kind": r.alias_kind,
                    "measured_wpr": r.measured_wpr,
                    "model_wpr": r.model_wpr,
                    "candidates": r.candidates,
                    "oracle_joint_err_deg": r.oracle_joint_err_deg,
                    "oracle_joint_err_equiv_deg": r.oracle_joint_err_equiv_deg,
                    "selected_is_oracle": r.selected_is_oracle,
                    "tiebreak_gain_deg": r.tiebreak_gain_deg,
                    "ambiguous_splits": r.ambiguous_splits,
                    "diagnosis": r.diagnosis,
                    "note": r.note,
                })
            })
            .collect();
        // `serde_json::json!` 的宏展开有递归上限：字段一多就炸（issue #2 的老坑）。
        // 口径：拆成几块分别构造再合并，别把整个输出塞进一个 json! 调用。
        let mut out = serde_json::json!({
            "samples": total,
            "model": model.name(),
            "model_kind": if matches!(model, KinModel::Equiv(_)) { "equivalent" } else { "robot_def" },
            "model_calibrated": model.calibrated(),
            "sample_wpr_order": if opts.sample_wpr_rpw { "r-p-w" } else { "w-p-r" },
            "model_only": opts.model_only,
            "require_arrived": opts.require_arrived,
            "arrived_skipped": arrived_skipped,
            "arrived_unknown": arrived_unknown,
            "convention_source": conv_src,
            // `synthetic` = 未与 ROBOGUIDE 对拍；`source` = 从哪来（三态）。
            // 两者别混：拟合出来但证据不足的约定是 `synthetic:true` + `fitted_from_samples`。
            "convention_synthetic": conv.synthetic,
            "convention_source_kind": conv.source.as_str(),
            "convention": conv.describe(),
            "joint_tol_deg": opts.joint_tol_deg,
            "pos_tol_mm": opts.pos_tol_mm,
            "model_tol_mm": opts.model_tol_mm,
            "tool": opts.tool.map(|t| serde_json::json!({
                "xyz": [t.x, t.y, t.z],
                "wpr": [t.w, t.p, t.r],
            })),
            "tie_break": opts.tie_break.as_str(),
        });
        merge_json(
            &mut out,
            serde_json::json!({
                "found_in_branch": found,
                "matched": matched,
            "matched_equiv": matched_equiv,
                "ambiguous_rows": ambiguous_rows,
                "strict_identifiable_rows": found.saturating_sub(ambiguous_rows),
                "rate": rate,
                "min_rate": opts.min_rate,
                "branch_seed": opts.branch_seed,
                "max_seeds": opts.max_seeds,
                // 门禁口径（等价类）的一致率与判定；严格口径见 `rate` / `pass_strict`。
                "rate_equiv": rate_gate,
                "pass": rate_gate >= opts.min_rate,
                "pass_strict": rate >= opts.min_rate,
                "model_known": model_known,
                "model_ok": model_ok,
                "model_ori_ok": model_ori_ok,
                // ── 分账（D-001 / D-002）：三个数加起来要能对上总行数 ──
                "domain_defined": domain_defined,
                "out_of_domain_rows": out_of_domain_rows,
                "branch_flip_rows": branch_flip_rows,
                // T-11：尾巴是模型还是采样侧不同刻 —— 产物里自证，不靠事后手算。
                "target_labelled_rows": target_labelled_rows,
                "arrival_gap_rows": arrival_gap_rows,
                "arrival_gap_max_deg": arrival_gap_max_deg,
                // T-08：表示差异按**机制**分账。
                // ⚠ `branch_flip_rows` 是 `branch_alias` 的**旧名**（同一计数器）：
                //   判据是 `pose::is_wpr_branch_alias`（矩阵同 + 分量差 >1°）。
                // 保留旧名是为了不破坏已有消费方；新名 `branch_alias_rows` 是它的正名。
                "branch_alias_rows": branch_flip_rows,
                // 机制分账：`gimbal_lock`（P=±90 万向锁，W/R 分配任意）/
                // `wpr_branch`（离散等价表示）/ `wpr_unclassified`（还没归上类）。
                "alias_kind_counts": {
                    "gimbal_lock": rows.iter().filter(|r| r.alias_kind == Some("gimbal_lock")).count(),
                    "wpr_branch": rows.iter().filter(|r| r.alias_kind == Some("wpr_branch")).count(),
                    "wpr_unclassified": rows.iter().filter(|r| r.alias_kind == Some("wpr_unclassified")).count(),
                },
                "model_tol_deg": opts.model_tol_deg,
                "model_gate_pass": model_gate_pass,
                "tiebreak_total": tiebreak_total,
                "tiebreak_hits": tiebreak_hits,
                "tiebreak_rate": if tiebreak_total == 0 {
                    0.0
                } else {
                    tiebreak_hits as f64 / tiebreak_total as f64
                },
                "tiebreak_gain_mean_deg": gain_mean,
                "tiebreak_gain_max_deg": gain_max,
                "oracle_joint_err_min_deg": oracle_min,
                "oracle_joint_err_median_deg": oracle_median,
                "oracle_joint_err_max_deg": oracle_max,
            "oracle_joint_err_equiv_median_deg": oracle_equiv_median,
            "oracle_joint_err_equiv_max_deg": oracle_equiv_max,
                "selection_total": selection_total,
                "selection_hits": selection_hits,
                "selection_rate": if selection_total == 0 {
                    0.0
                } else {
                    selection_hits as f64 / selection_total as f64
                },
                "candidates_median": cand_median,
                "candidates_max": cand_max,
                "diagnosis_counts": diagnosis_counts,
            }),
        );
        merge_json(
            &mut out,
            serde_json::json!({
                "rows": row_json,
                "notes": [
                    "选支一致 = 请求的支里找到解；关节一致 = 选中解与教点关节角的逐轴差在容差内",
                    "model_pos_err_mm = 教点关节角喂进我们 FK 与教点笛卡尔位姿的差；超过 model_tol_mm ⇒ 这一行算「模型错」，关节级一致率对它不可解释",
                    "oracle_joint_err_deg = 支内离真值最近的解能差多少（择一质量的上界）；selected_is_oracle = 我们有没有挑中它",
                    "tiebreak_rate = 模型无关的择一命中率（支里有解的行里，挑中离真值最近那个的比例）",
                    "tiebreak_gain_deg = 我们选中的解比支内最优解差多少度（0 = 没损失；并列也算 0）——无阈值的择一质量指标",
                    "oracle_joint_err_* = 支内最优解离真值多远；很大 ⇒ 支里根本没有像样的解（先查模型，别怪择一）",
                    "diagnosis 分诊：model=模型错 / branch_miss=支里没解（约定或 IK 完备性）/ selection=择一挑错 / mismatch=模型对但仍不一致 / unreachable=IK 无解 / ok",
                    "ambiguous_splits = 支里与选中解「位姿不可分辨（等价类等价）但关节向量不同」的候选个数；>0 ⇒ 这一行的严格关节值是约定（J4/J6 共轴的拆分流形），不是事实。ambiguous_rows / strict_identifiable_rows 汇总了这个口径",
                    "模型自检（model_pos_err_mm/model_ori_err_deg）不达标 ⇒ 这一行的关节级比较不可解释；厂商 def 链未校准，等效模型已与 S4 采样对拍",
                ],
            }),
        );
        println!("{out}");
    } else {
        println!(
            "selrate: model={} samples={} convention={}",
            model.name(),
            total,
            conv_src
        );
        println!("  约定：{}", conv.describe());
        if opts.require_arrived || arrived_skipped > 0 || arrived_unknown > 0 {
            println!(
                "  到位过滤：{}（未到位行 {} 条已跳过、缺 arrived 字段 {} 条照常计入）⇒ 参与判据的行 = {}",
                if opts.require_arrived { "开" } else { "关" },
                arrived_skipped,
                arrived_unknown,
                total
            );
        }
        if opts.model_only {
            println!(
                "  模型自检（--model-only）：位置过门 {}/{}（≤{}mm）、姿态过门 {}/{}（≤{}°）⇒ {}",
                model_ok,
                model_known,
                opts.model_tol_mm,
                model_ori_ok,
                model_known,
                opts.model_tol_deg,
                if model_known > 0 && model_ok == model_known && model_ori_ok == model_known {
                    "**全部过门**"
                } else {
                    "未全过 ⇒ 见逐行 model_pos_err_mm / model_ori_err_deg"
                }
            );
        }
        println!(
            "  选支命中 {}/{}；关节一致 {}/{}（{:.1}%）；等价类口径 {}/{}（{:.1}%）",
            found,
            total,
            matched,
            total,
            rate * 100.0,
            matched_equiv,
            total,
            matched_equiv as f64 / total as f64 * 100.0
        );
        println!(
            "  择一：命中 {}/{}（{:.1}%，模型无关）；相对支内最优平均损失 {:.4}°、最大 {:.4}°",
            tiebreak_hits,
            tiebreak_total,
            if tiebreak_total == 0 {
                0.0
            } else {
                tiebreak_hits as f64 / tiebreak_total as f64 * 100.0
            },
            gain_mean,
            gain_max
        );
        println!(
            "  支内最优解离真值：最小 {:.2}°、中位 {:.2}°、最大 {:.2}°（很大 ⇒ 支里没像样的解）",
            oracle_min, oracle_median, oracle_max
        );
        println!(
            "  支内最优解离真值（等价类口径，扣掉机器歧义）：中位 {:.4}°、最大 {:.4}°（⇒ 0.00° 表示 IK **搜到了真解**）",
            oracle_equiv_median, oracle_equiv_max
        );
        println!(
            "  分诊：模型自检（**域内**分母）{}/{} 行过位置门（≤{}mm）、{}/{} 行过姿态门（≤{}°）；模型过门后的择一 {}/{}",
            model_ok,
            model_known,
            opts.model_tol_mm,
            model_ori_ok,
            model_known,
            opts.model_tol_deg,
            selection_hits,
            selection_total
        );
        // ── 分账（D-001 / D-002）：分母要能说清"排除了几行、为什么" ──

        // ⚠ 计数器**必须带分母**（T-08 实测教训）：efit 报 40/196、selrate
        // `--require-arrived` 报 23/156 —— 两个数都对，差在分母（含不含 arrived:false）。
        // 裸写一个数会让人误以为工具互相打架。

        let gimbal = rows
            .iter()
            .filter(|r| r.alias_kind == Some("gimbal_lock"))
            .count();
        let discrete = rows
            .iter()
            .filter(|r| r.alias_kind == Some("wpr_branch"))
            .count();
        let unclassified = rows
            .iter()
            .filter(|r| r.alias_kind == Some("wpr_unclassified"))
            .count();

        println!(
            "  适用域：{}；域外 {} 行（**未参评**）；表示分支 {}/{} 行（矩阵一致、仅 WPR 落在另一分支 ⇒ 不算误差；分母=参评行，含 arrived:false）",
            if domain_defined {
                "已定义（来自拟合样本覆盖）"
            } else {
                "**未定义**（老模型 JSON / def 链）⇒ 无法分账"
            },
            out_of_domain_rows,
            branch_flip_rows,
            rows.len()
        );
        if branch_flip_rows > 0 {
            println!(
                "    其中机制分账：万向锁 P=±90°（W/R 分配任意）{} 行；离散等价分支 {} 行；未归类 {} 行",
                gimbal, discrete, unclassified
            );
        }
        if out_of_domain_rows > 0 {
            let sample: Vec<&str> = rows
                .iter()
                .filter(|r| r.domain_out)
                .take(3)
                .map(|r| r.domain.as_str())
                .collect();
            println!("    域外样例：{}", sample.join(" / "));
        }
        // T-11：标签同刻性。分母 = 标签取自 `target_j_deg` 的行；没有该字段就说「判定不了」，
        // 不许报 `0/N` 冒充「没问题」（本仓踩过：计数器 0 被当成证据）。
        if target_labelled_rows > 0 {
            println!(
                "  标签同刻性（arrived==true 且 Δj=max|j_deg-target_j_deg| > {}°）：{} / {} 行，max Δj {:.5}°（这类行关节标签与笛卡尔不是同一刻 ⇒ 残差不该算模型误差）",
                ARRIVAL_GAP_DEG, arrival_gap_rows, target_labelled_rows, arrival_gap_max_deg
            );
        } else {
            println!(
                "  标签同刻性：**判定不了**（样本里没有 target_j_deg/arrived ⇒ 无从比较标签与回读）"
            );
        }
        println!(
            "  病因分布：{}",
            diagnosis_counts
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" / ")
        );
        if model_known > 0 && model_ok < model_known {
            println!(
                "  ⚠ 模型自检没过门：{}/{} 行的 FK 复现不了教点位姿 ⇒ 关节级一致率对这几行**不可解释**（先修模型，别归咎选解）",
                model_known - model_ok,
                model_known
            );
        }
        let bad: Vec<&Row> = rows
            .iter()
            .filter(|r| {
                !r.found
                    || r.joint_err_deg
                        .map(|e| e > opts.joint_tol_deg)
                        .unwrap_or(true)
                    || r.pos_err_mm.map(|e| e > opts.pos_tol_mm).unwrap_or(true)
            })
            .collect();
        for r in bad.iter().take(10) {
            println!(
                "  {}: found={} joint_err={} pos_err={} model_err={} oracle={} [{}] {}",
                r.id,
                r.found,
                r.joint_err_deg
                    .map(|e| format!("{e:.3}°"))
                    .unwrap_or_else(|| "-".into()),
                r.pos_err_mm
                    .map(|e| format!("{e:.3}mm"))
                    .unwrap_or_else(|| "-".into()),
                r.model_pos_err_mm
                    .map(|e| format!("{e:.3}mm"))
                    .unwrap_or_else(|| "-".into()),
                r.oracle_joint_err_deg
                    .map(|e| format!("{e:.3}°"))
                    .unwrap_or_else(|| "-".into()),
                r.diagnosis,
                r.note.as_deref().unwrap_or("")
            );
        }
        if bad.len() > 10 {
            println!("  … 另有 {} 条未通过", bad.len() - 10);
        }
        if let Some(note) = &conv_note {
            println!("note: {note}");
        }
        if model.calibrated() {
            println!(
                "note: 等效模型已与 S4 采样对拍（model_gate_pass={}）",
                model_known > 0 && model_ok == model_known
            );
        } else {
            println!("note: FK 未与 ROBOGUIDE 校准（issue #2 S4）⇒ 偏差只在这套运动学下成立");
        }
    }

    // 退出码：model-only ⇒ 看**模型门**（FK 精度）；否则看一致率门。
    if opts.model_only {
        let gate = model_known > 0 && model_ok == model_known && model_ori_ok == model_known;
        return if gate {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    // 退出码跟门禁口径（等价类）走；严格口径的结果已单列（`rate` / `pass_strict`）。
    if rate_gate >= opts.min_rate {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

const USAGE: &str = "usage: rgx kin selrate --samples <jsonl> (--model <label|def> | --equiv <json>) \
    [--convention <json>] [--joint-tol deg] [--pos-tol mm] [--min-rate ratio]     [--max-seeds n] [--branch-seed] [--tie-break neutral|min-abs|wrist-single]     [--model-tol-mm mm] [--tool <json>] [--model-only] [--require-arrived] [--json]";

/// 把 `extra` 的字段并进 `base`（都是对象）。
fn merge_json(base: &mut serde_json::Value, extra: serde_json::Value) {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        for (k, v) in e {
            b.insert(k.clone(), v.clone());
        }
    }
}

/// 严格解析一个长度为 6 的有限数值数组字段（非数组/错长度/非数字/非有限均报错）。
fn parse_finite_six_field(
    path: &Path,
    lineno: usize,
    field: &str,
    value: &Value,
) -> Result<[f64; 6], String> {
    let a = value.as_array().ok_or_else(|| {
        format!(
            "{}:{}: {field} must be an array of 6 finite numbers (got non-array)",
            path.display(),
            lineno
        )
    })?;
    if a.len() != 6 {
        return Err(format!(
            "{}:{}: {field} must be an array of 6 finite numbers, got {} elements",
            path.display(),
            lineno,
            a.len()
        ));
    }
    let mut out = [0.0f64; 6];
    for (i, item) in a.iter().enumerate() {
        let n = match item.as_f64() {
            Some(n) if n.is_finite() => n,
            Some(_) => {
                return Err(format!(
                    "{}:{}: {field}[{i}] must be a finite number",
                    path.display(),
                    lineno
                ));
            }
            None => {
                return Err(format!(
                    "{}:{}: {field}[{i}] must be a finite number (got non-number)",
                    path.display(),
                    lineno
                ));
            }
        };
        out[i] = n;
    }
    Ok(out)
}

/// 可选字段：缺省或 `null` ⇒ `None`；出现非 null 则按 6 元有限数值数组严格校验。
fn optional_finite_six_field(
    path: &Path,
    lineno: usize,
    field: &str,
    v: &Value,
) -> Result<Option<[f64; 6]>, String> {
    match v.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => parse_finite_six_field(path, lineno, field, x).map(Some),
    }
}

/// 读样本 JSONL：每行至少要有 `j_deg`[6] 与 `cfg`；`xyzwpr_f2` 可选（有它才做笛卡尔 IK）。
///
/// 返回 `(采样, 被跳过的未到位行数, 没有 arrived 字段的行数)`。
/// `require_arrived=true` 时：**`arrived=false` 的行不进评估**（见 `Opts::require_arrived`）。
fn load_samples(
    path: &Path,
    wpr_rpw: bool,
    require_arrived: bool,
) -> Result<(Vec<Sample>, usize, usize), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut out = Vec::new();
    let mut skipped = 0usize;
    let mut unknown = 0usize;
    for (lineno, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line)
            .map_err(|e| format!("{}:{}: not JSON: {e}", path.display(), lineno + 1))?;
        if !v.is_object() {
            return Err(format!(
                "{}:{}: expected JSON object",
                path.display(),
                lineno + 1
            ));
        }
        let lineno = lineno + 1;
        // **到位标记**：采集端写 `arrived`。缺这个字段的旧数据集 ⇒ 不判定，
        // 但要**报出来**（不许悄悄混进分母）。null 同缺省；非 bool 是坏形。
        match v.get("arrived") {
            None | Some(Value::Null) => unknown += 1,
            Some(Value::Bool(false)) => {
                skipped += 1;
                if require_arrived {
                    continue;
                }
            }
            Some(Value::Bool(true)) => {}
            Some(other) => {
                return Err(format!(
                    "{}:{}: arrived must be boolean true/false (or missing/null), got {other}",
                    path.display(),
                    lineno
                ));
            }
        }
        // **关节字段口径（2026-12-01 定）**：
        // - `j_deg` = 与 `xyzwpr_f2` **同刻回读**的关节 ⇒ 成对口径默认用它
        //   （失败站的滞留对 (j≈0, pose@0) 是合法的零位样本，别丢）；
        // - `target_j_deg` = 教点（命令值）⇒ **只在 arrived==true 时**用它当标签：
        //   到位行的笛卡尔≈教点位姿，教点没有伺服抖动。实测差可到 0.047mm
        //   （pair_j2_j5_0017：教点 0.022mm vs 回读 0.069mm，残差向量反向=不同源签名）。
        let arrived_ok = matches!(v.get("arrived"), Some(Value::Bool(true)));
        // 两个字段只要出现非 null 就都严格校验（坏的 optional 字段不静默忽略）。
        let j_deg = optional_finite_six_field(path, lineno, "j_deg", &v)?;
        let target_j_deg = optional_finite_six_field(path, lineno, "target_j_deg", &v)?;
        let j = if arrived_ok {
            match target_j_deg.or(j_deg) {
                Some(j) => j,
                None => {
                    return Err(format!(
                        "{}:{}: needs j_deg or target_j_deg",
                        path.display(),
                        lineno
                    ));
                }
            }
        } else {
            j_deg.ok_or_else(|| format!("{}:{}: needs j_deg", path.display(), lineno))?
        };
        // 标签同刻性（T-11）：教点 vs 回读。**两个都要有**才算可判定——
        // 只留标签就再也算不出 Δj（efit 侧第一版写成拿标签比标签 ⇒ 恒 0）。
        let target_labelled = arrived_ok && j_deg.is_some() && target_j_deg.is_some();
        let label_gap_deg = if target_labelled {
            let (Some(r), Some(t)) = (j_deg, target_j_deg) else {
                unreachable!("target_labelled guarantees both arrays")
            };
            let mut gap = 0.0f64;
            for i in 0..6 {
                let d = (r[i] - t[i]).abs();
                if !d.is_finite() {
                    return Err(format!(
                        "{}:{}: label_gap from j_deg/target_j_deg is not finite",
                        path.display(),
                        lineno
                    ));
                }
                if d > gap {
                    gap = d;
                }
            }
            gap
        } else {
            0.0
        };
        let cfg_text = v
            .get("cfg")
            .and_then(|x| x.as_str())
            .ok_or_else(|| format!("{}:{}: needs cfg", path.display(), lineno))?;
        let config = RobotConfig::parse(cfg_text)
            .map_err(|e| format!("{}:{}: bad cfg '{cfg_text}': {e}", path.display(), lineno))?;
        // `xyzwpr_f2` = `[X, Y, Z, W, P, R]`（标准 FANUC 字母序；旧字母把它写成
        // `[X, Y, Z, R, P, W]`，因为旧字母的 `r` 是绕 X、`w` 是绕 Z）。
        // `Pose` 现在同为 FANUC 字母（`R = Rz(R)·Ry(P)·Rx(W)`）⇒ 标准序直取 3/4/5。
        // 缺省/null ⇒ 无目标（允许；不做笛卡尔自检）；出现则严格校验 6 元有限数值数组。
        let target = match v.get("xyzwpr_f2") {
            None | Some(Value::Null) => None,
            Some(x) => {
                let n = parse_finite_six_field(path, lineno, "xyzwpr_f2", x)?;
                let (w, p, r) = if wpr_rpw {
                    (n[5], n[4], n[3])
                } else {
                    (n[3], n[4], n[5])
                };
                Some(Pose::new(n[0], n[1], n[2], w, p, r))
            }
        };
        let id = match v.get("id") {
            None | Some(Value::Null) => format!("line{lineno}"),
            Some(Value::String(s)) => s.clone(),
            Some(other) => {
                return Err(format!(
                    "{}:{}: id must be a string (or missing/null), got {other}",
                    path.display(),
                    lineno
                ));
            }
        };
        out.push(Sample {
            id,
            joints: j,
            target,
            config,
            label_gap_deg,
            target_labelled,
        });
    }
    Ok((out, skipped, unknown))
}

/// 一条样本的评估。
/// 三账优先级（裁决②）：表示分支 > 域外 > 其余病因。三账互斥，和 = 总行数。
fn triage(base: &'static str, branch_alias: bool, domain_out: bool) -> &'static str {
    if branch_alias {
        "branch_alias"
    } else if domain_out {
        "domain_out"
    } else {
        base
    }
}

/// 测试用：并行 worker 线内自发的 `PreparedModel` 构造数。
///
/// `fk.rs` 的测试计数是 `thread_local`（避免并行单测互相污染），主线程读不到
/// worker 线程的计数 ⇒ 这里由每个 worker 自己汇总「开工前/收工后」的本地差值，
/// 防止并行批次退回逐点重建仍被误判为绿（审计 RUST-P1-4 / W2）。
#[cfg(test)]
static TEST_WORKER_PREPARED_CONSTRUCTIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// 批量评估：样本间无共享状态 ⇒ 按连续分片用 `std::thread::scope` 并行，
/// 再按原顺序拼回（输出顺序/内容与串行逐位一致；#87 P2，不引 rayon）。
fn evaluate_all(
    model: &KinModel,
    conv: &ConfigConvention,
    samples: &[Sample],
    opts: &Opts,
) -> Vec<Row> {
    #[cfg(test)]
    TEST_WORKER_PREPARED_CONSTRUCTIONS.store(0, std::sync::atomic::Ordering::SeqCst);
    // 批量前只构造一次 PreparedModel（A-2）：逐点 ik::solve 每次都会重建并
    // 重跑构造期 FK 探测；`--model-only` 不跑 IK ⇒ 不付这份构造成本。
    let prepared = if opts.model_only {
        None
    } else {
        match model {
            KinModel::Def(m) => Some(rgx_kin::fk::PreparedModel::new(m)),
            KinModel::Equiv(_) => None,
        }
    };
    let prepared = prepared.as_ref();
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(samples.len());
    if workers <= 1 || samples.len() < 8 {
        return samples
            .iter()
            .map(|s| evaluate(model, prepared, conv, s, opts))
            .collect();
    }
    // 动态领任务（原子计数）+ 按原索引归位：负载均衡且输出顺序与串行一致。
    let next = std::sync::atomic::AtomicUsize::new(0);
    let parts: Vec<Vec<(usize, Row)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                scope.spawn(move || {
                    #[cfg(test)]
                    let before = rgx_kin::fk::prepared_model_test_counters().0;
                    let mut local = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= samples.len() {
                            break;
                        }
                        local.push((i, evaluate(model, prepared, conv, &samples[i], opts)));
                    }
                    #[cfg(test)]
                    {
                        let after = rgx_kin::fk::prepared_model_test_counters().0;
                        TEST_WORKER_PREPARED_CONSTRUCTIONS.fetch_add(
                            after.saturating_sub(before),
                            std::sync::atomic::Ordering::SeqCst,
                        );
                    }
                    local
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("selrate worker panicked"))
            .collect()
    });
    let mut all: Vec<(usize, Row)> = parts.into_iter().flatten().collect();
    all.sort_unstable_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, r)| r).collect()
}

fn evaluate(
    model: &KinModel,
    prepared: Option<&rgx_kin::fk::PreparedModel<'_>>,
    conv: &ConfigConvention,
    s: &Sample,
    opts: &Opts,
) -> Row {
    // ── 适用域与表示分支（2026-12-01，待裁决项 D-001 / D-002）─────────────────
    // 两者都**不是模型误差**：
    //   * `domain = out` ⇒ 这个点超出拟合样本覆盖（四杆耦合区），不参与 model_ok 分母；
    //   * `branch_alias` ⇒ 矩阵对得上、只是 WPR 落在另一分支（等价表示），不算误差。
    // ⚠ `undefined`（老模型/def 链）**既不算域内也不算域外** —— 分母里要单独说清。
    let verdict = model.domain_verdict(&s.joints);
    let domain_label = verdict.to_string();
    let domain_out = matches!(verdict, rgx_kin::equiv::DomainVerdict::Out { .. });
    // 表示分支（D-001）在后面才算得出来（要先有模型预测姿态）⇒ 先占位。
    let mut branch_alias_flag = false;
    // T-08：表示差异的**机制**与两侧的 WPR（供人判归因；不是误差就不该被误读成误差）。
    let mut alias_kind: Option<&'static str> = None;
    let mut measured_wpr: Option<[f64; 3]> = None;
    let mut model_wpr: Option<[f64; 3]> = None;
    // 工具偏置：采样里的 `xyzwpr_f2` 是**实测 TCP**，我们的 FK 给的是**法兰**。
    // 带工具变换时：实测 = 法兰 ∘ T ⇒ 法兰 = 实测 ∘ T⁻¹（IK 的目标），自检也拿实测比。
    // 不带工具变换时两者就是同一个点。
    let tool = opts.tool;
    let (target_flange, measured) = match s.target {
        Some(p) => {
            let flange = match tool {
                Some(t) => rgx_kin::pose::compose(&p, &rgx_kin::pose::inverse(&t)),
                None => p,
            };
            (Some(flange), Some(p))
        }
        None => (None, None),
    };
    // 目标位姿（法兰）：优先教点笛卡尔换算；没有就用教点关节角 FK 出来（此时等价于「自身可达」）
    let target = match target_flange {
        Some(p) => p,
        None => match model.tcp_pose(&s.joints) {
            Ok(c) => c,
            Err(e) => {
                return Row {
                    domain: domain_label.clone(),
                    domain_out,
                    branch_alias: branch_alias_flag,
                    alias_kind,
                    measured_wpr,
                    model_wpr,
                    id: s.id.clone(),
                    found: false,
                    selected: None,
                    joint_err_deg: None,
                    pos_err_mm: None,
                    ori_err_deg: None,
                    note: Some(format!("FK failed: {e}")),
                    model_pos_err_mm: None,
                    model_ori_err_deg: None,
                    candidates: 0,
                    joint_err_equiv_deg: None,
                    oracle_joint_err_equiv_deg: None,
                    oracle_joint_err_deg: None,
                    selected_is_oracle: None,
                    tiebreak_gain_deg: None,
                    ambiguous_splits: 0,
                    diagnosis: triage("unreachable", branch_alias_flag, domain_out),
                };
            }
        },
    };
    // **模型自检**：教点关节角喂进我们的 FK，能不能复现教点的笛卡尔位姿？
    // 不能 ⇒ 关节级比较（一致率）在这行上不可解释（先修模型，别归咎选解）。
    let (model_pos_err_mm, model_ori_err_deg) = match (model.tcp_mat(&s.joints), measured) {
        (Ok(flange_mat), Some(meas)) => {
            // 工具变换：法兰 ∘ T（矩阵级）⇒ 位置与姿态都用**原始阵**
            let predicted_mat = match tool {
                Some(t) => rgx_kin::pose::mat4_mul(flange_mat, t.to_mat4()),
                None => flange_mat,
            };
            let p = rgx_kin::pose::translation(&predicted_mat);
            let d = ((p[0] - meas.x).powi(2) + (p[1] - meas.y).powi(2) + (p[2] - meas.z).powi(2))
                .sqrt();
            // 表示分支（D-001）：矩阵对得上、WPR 分量落在另一分支 ⇒ 计数，**不算误差**。
            let predicted_pose = Pose::from_mat4(&predicted_mat);
            branch_alias_flag =
                rgx_kin::pose::is_wpr_branch_alias(&predicted_pose, &meas, 0.01, 1.0);
            if branch_alias_flag {
                // **机制分类（T-08）**：两种「矩阵同、分量不同」不是一回事。
                // ① `gimbal_lock`：|P| = 90°（万向锁）⇒ W 与 R 只通过和（或差）被定下，
                //    分配**任意**（连续自由度）—— 实测 330L 的 65 行**全是**这一类。
                // ② `wpr_branch`：离散等价表示 `(W+180, 180−P, R+180)`。
                // 判据：先看 P 是否落在万向锁附近；不是的话，再验离散等价关系。
                alias_kind =
                    Some(rgx_kin::pose::classify_alias_kind(&predicted_pose, &meas).as_str());
                measured_wpr = Some([meas.w, meas.p, meas.r]);
                model_wpr = Some([predicted_pose.w, predicted_pose.p, predicted_pose.r]);
            }
            (
                Some(d),
                Some(rgx_kin::pose::rotation_angle_deg_mat(
                    &predicted_mat,
                    &meas.to_mat4(),
                )),
            )
        }
        _ => (None, None),
    };
    let model_ok = model_pos_err_mm
        .map(|e| e <= opts.model_tol_mm)
        .unwrap_or(false)
        && model_ori_err_deg
            .map(|e| e <= opts.model_tol_deg)
            .unwrap_or(false);
    // 只做模型自检：不跑 IK（批量对拍用；FK 精度才是那一门要的东西）。
    if opts.model_only {
        return Row {
            domain: domain_label.clone(),
            domain_out,
            branch_alias: branch_alias_flag,
            alias_kind,
            measured_wpr,
            model_wpr,
            id: s.id.clone(),
            found: false,
            selected: None,
            joint_err_deg: None,
            pos_err_mm: None,
            ori_err_deg: None,
            note: Some("model-only：未跑 IK".to_string()),
            model_pos_err_mm,
            model_ori_err_deg,
            candidates: 0,
            joint_err_equiv_deg: None,
            oracle_joint_err_equiv_deg: None,
            oracle_joint_err_deg: None,
            selected_is_oracle: None,
            tiebreak_gain_deg: None,
            ambiguous_splits: 0,
            diagnosis: triage(
                if model_ok { "ok" } else { "model" },
                branch_alias_flag,
                domain_out,
            ),
        };
    }
    let mut ik_opts = rgx_kin::ik::IkOptions::default();
    if let Some(n) = opts.max_seeds {
        ik_opts.max_seeds = n;
    }
    if opts.branch_seed {
        // 按支造一颗种子：网格种子太少时够不到目标支（多解机器的常见病因）。
        // 但它会改变落到哪个解族 ⇒ 显式开关，让采集侧能与默认口径 A/B 对比。
        let (seed, _notes) = conv.seed_for_branch(&s.config);
        ik_opts.extra_seeds = vec![seed];
    }
    let solved = match prepared {
        Some(p) => rgx_kin::ik::solve_with_prepared(model.as_dyn(), p, &target, &ik_opts),
        None => rgx_kin::ik::solve(model.as_dyn(), &target, &ik_opts),
    };
    let sols = match solved {
        Ok(s) => s,
        Err(e) => {
            return Row {
                domain: domain_label.clone(),
                domain_out,
                branch_alias: branch_alias_flag,
                alias_kind,
                measured_wpr,
                model_wpr,
                id: s.id.clone(),
                found: false,
                selected: None,
                joint_err_deg: None,
                pos_err_mm: None,
                ori_err_deg: None,
                note: Some(format!("IK failed: {e}")),
                model_pos_err_mm,
                model_ori_err_deg,
                candidates: 0,
                joint_err_equiv_deg: None,
                oracle_joint_err_equiv_deg: None,
                oracle_joint_err_deg: None,
                selected_is_oracle: None,
                tiebreak_gain_deg: None,
                ambiguous_splits: 0,
                diagnosis: triage(
                    if model_ok { "unreachable" } else { "model" },
                    branch_alias_flag,
                    domain_out,
                ),
            };
        }
    };
    // 带模型：几何量形式的字母规则（U/D 的有效肘角）需要模型给量。
    let sel = rgx_kin::config::select_by_branch_with_model(
        &sols,
        &s.config,
        conv,
        opts.tie_break,
        Some(model.as_dyn()),
    );
    let Some(sol) = sel.selected() else {
        let others: Vec<String> = sel
            .other_branches
            .iter()
            .map(|(_, c)| c.to_string_canonical())
            .collect();
        return Row {
            domain: domain_label.clone(),
            domain_out,
            branch_alias: branch_alias_flag,
            alias_kind,
            measured_wpr,
            model_wpr,
            id: s.id.clone(),
            found: false,
            selected: None,
            joint_err_deg: None,
            pos_err_mm: None,
            ori_err_deg: None,
            note: Some(format!(
                "该支里没有解；解出的支：{}",
                if others.is_empty() {
                    "（无解）".to_string()
                } else {
                    others.join("、")
                }
            )),
            model_pos_err_mm,
            model_ori_err_deg,
            candidates: 0,
            joint_err_equiv_deg: None,
            oracle_joint_err_equiv_deg: None,
            oracle_joint_err_deg: None,
            selected_is_oracle: None,
            tiebreak_gain_deg: None,
            ambiguous_splits: 0,
            diagnosis: triage(
                if model_ok { "branch_miss" } else { "model" },
                branch_alias_flag,
                domain_out,
            ),
        };
    };
    // 关节差：归一化到 (−180,180] 后逐轴比
    let joint_err = max_axis_diff_deg(&sol.joints, &s.joints);
    // 位置/姿态差：选中解的 FK vs 教点笛卡尔位姿
    let (pos_err, ori_err) = match model.tcp_pose(&sol.joints) {
        Ok(tcp) => {
            let d = ((tcp.x - target.x).powi(2)
                + (tcp.y - target.y).powi(2)
                + (tcp.z - target.z).powi(2))
            .sqrt();
            (
                Some(d),
                Some(rgx_kin::pose::rotation_angle_deg(&tcp, &target)),
            )
        }
        Err(_) => (None, None),
    };
    // **oracle**：支内离真值最近的那个解 —— 择一质量的上界（与模型误差无关地可比）。
    // 注意：判「有没有挑中它」要比**关节向量本身**（而不是比到真值的距离）——
    // 两个候选到真值可能一样远（模型错时常见 180°），那种并列不算挑错。
    // 等价类口径：位姿分辨不出的关节组（J4/J6 共轴）按**和**比。
    let groups = model.indistinguishable_joint_groups();
    let joint_err_equiv = max_axis_diff_equiv(&sol.joints, &s.joints, &groups);
    // 等价类口径的支内最优（把「机器自带的歧义」扣掉后的可达上限）：
    // 若它是 0.00° ⇒ IK **搜到了真解**，剩下的差异全是位姿分辨不出的那部分。
    let oracle_equiv = sel
        .in_branch
        .iter()
        .map(|c| max_axis_diff_equiv(&c.joints, &s.joints, &groups))
        .fold(f64::INFINITY, f64::min);
    let oracle = sel
        .in_branch
        .iter()
        .min_by(|a, b| {
            let da = max_axis_diff_deg(&a.joints, &s.joints);
            let db = max_axis_diff_deg(&b.joints, &s.joints);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| (max_axis_diff_deg(&c.joints, &s.joints), c.joints));
    let oracle_joint_err_deg = oracle.as_ref().map(|(e, _)| *e);
    let selected_is_oracle = oracle.map(|(_, oj)| max_axis_diff_deg(&sol.joints, &oj) <= 1e-6);
    // 择一损失：与支内最优解的距离差（0 = 没损失；并列也算 0）。
    let tiebreak_gain_deg = oracle_joint_err_deg.map(|o| (joint_err - o).max(0.0));
    // **机器歧义**：支内与选中解「位姿上不可分辨（等价类等价）、但关节向量不同」
    // 的候选个数 ⇒ 这一行的严格关节值是约定、不是事实（J4/J6 共轴的拆分流形）。
    let ambiguous_splits = sel
        .in_branch
        .iter()
        .filter(|c| {
            max_axis_diff_equiv(&c.joints, &sol.joints, &groups) <= opts.joint_tol_deg
                && max_axis_diff_deg(&c.joints, &sol.joints) > opts.joint_tol_deg
        })
        .count();
    let diagnosis = triage(
        if !model_ok {
            "model"
        } else if selected_is_oracle == Some(false) {
            "selection"
        } else if joint_err > opts.joint_tol_deg {
            "mismatch"
        } else {
            "ok"
        },
        branch_alias_flag,
        domain_out,
    );
    Row {
        domain: domain_label.clone(),
        domain_out,
        branch_alias: branch_alias_flag,
        alias_kind,
        measured_wpr,
        model_wpr,
        id: s.id.clone(),
        found: true,
        selected: Some(sol.joints),
        joint_err_deg: Some(joint_err),
        pos_err_mm: pos_err,
        ori_err_deg: ori_err,
        note: None,
        model_pos_err_mm,
        model_ori_err_deg,
        candidates: sel.in_branch.len(),
        joint_err_equiv_deg: Some(joint_err_equiv),
        oracle_joint_err_equiv_deg: if oracle_equiv.is_finite() {
            Some(oracle_equiv)
        } else {
            None
        },
        oracle_joint_err_deg,
        selected_is_oracle,
        tiebreak_gain_deg,
        ambiguous_splits,
        diagnosis,
    }
}

/// 等价类口径的逐轴差（度）：**位姿分辨不出的关节组按和比**，其余逐根比。
///
/// M-900iB/330L 的 J4/J6 共轴 ⇒ 位姿只定下它们的和 ⇒ 逐轴比会把「和一样、拆分
/// 不同」的解判成不一致（真机 51 姿：11 行）。
fn max_axis_diff_equiv(a: &[f64; 6], b: &[f64; 6], groups: &[Vec<usize>]) -> f64 {
    let mut in_group = [false; 6];
    for g in groups {
        for &i in g {
            if i < 6 {
                in_group[i] = true;
            }
        }
    }
    let mut worst = 0.0_f64;
    for i in 0..6 {
        if in_group[i] {
            continue;
        }
        worst = worst.max((rgx_kin::normalize_deg(a[i]) - rgx_kin::normalize_deg(b[i])).abs());
    }
    for g in groups {
        let sum_a: f64 = g.iter().filter(|&&i| i < 6).map(|&i| a[i]).sum();
        let sum_b: f64 = g.iter().filter(|&&i| i < 6).map(|&i| b[i]).sum();
        worst = worst.max(rgx_kin::normalize_deg(sum_a - sum_b).abs());
    }
    worst
}

/// 逐轴差的最大值（度，归一化到 (−180,180] 后比）。
fn max_axis_diff_deg(a: &[f64; 6], b: &[f64; 6]) -> f64 {
    (0..6)
        .map(|i| (rgx_kin::normalize_deg(a[i]) - rgx_kin::normalize_deg(b[i])).abs())
        .fold(0.0_f64, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgx_kin::fk::PreparedModel;
    use rgx_kin::model::parse_robot_def;

    fn test_opts() -> Opts {
        Opts {
            samples: None,
            model: None,
            equiv: None,
            convention: None,
            joint_tol_deg: 1.0,
            pos_tol_mm: 1.0,
            min_rate: 1.0,
            max_seeds: Some(1),
            branch_seed: false,
            tie_break: TieBreak::MinAbsSum,
            model_tol_mm: 0.05,
            model_tol_deg: 0.01,
            tool: None,
            model_only: false,
            require_arrived: false,
            sample_wpr_rpw: false,
            json: false,
        }
    }

    fn zero_samples(model: &RobotModel, n: usize) -> Vec<Sample> {
        let pose = rgx_kin::fk::forward(model, &[0.0; 6])
            .expect("fk")
            .tcp_pose();
        let config = RobotConfig::parse("N D B, 0, 0, 0").expect("config");
        (0..n)
            .map(|i| Sample {
                id: format!("S{i:02}"),
                joints: [0.0; 6],
                target: Some(pose),
                config,
                label_gap_deg: 0.0,
                target_labelled: false,
            })
            .collect()
    }

    fn assert_one_prepared_construction(model: &KinModel, samples: &[Sample], label: &str) {
        let conv = ConfigConvention::synthetic_default();
        let opts = test_opts();
        rgx_kin::fk::reset_prepared_model_test_counters();
        let rows = evaluate_all(model, &conv, samples, &opts);
        let counts = rgx_kin::fk::prepared_model_test_counters();
        let worker_counts =
            TEST_WORKER_PREPARED_CONSTRUCTIONS.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(rows.len(), samples.len(), "{label}: row count");
        assert_eq!(
            counts.0, 1,
            "{label}: batch must construct PreparedModel exactly once on the caller thread (observed {counts:?})"
        );
        assert_eq!(
            worker_counts, 0,
            "{label}: worker threads must not rebuild PreparedModel (observed {worker_counts})"
        );
    }

    #[test]
    fn batch_evaluates_all_points_with_one_prepared_model_construction() {
        // Audit A-2: evaluate_all previously called ik::solve per point, constructing
        // a fresh PreparedModel (and rerunning its FK probes) for every sample.
        let model = parse_robot_def(include_str!("../../../tests/fixtures/wrist_offset-3d.def"))
            .expect("synthetic offset wrist def");
        let kin = KinModel::Def(model);
        let KinModel::Def(ref m) = kin else {
            unreachable!()
        };
        // Baseline sanity: construction itself is counted.
        rgx_kin::fk::reset_prepared_model_test_counters();
        let _ = PreparedModel::new(m);
        let (one, probe_fk) = rgx_kin::fk::prepared_model_test_counters();
        assert_eq!(one, 1);
        assert!(probe_fk > 0, "PreparedModel::new must run FK probes");
        // 8 samples exercises the parallel batch path (on multi-core hosts) and
        // 2 samples forces the serial path; each batch constructs exactly once.
        assert_one_prepared_construction(&kin, &zero_samples(m, 8), "parallel-batch");
        assert_one_prepared_construction(&kin, &zero_samples(m, 2), "serial-batch");
    }
}
