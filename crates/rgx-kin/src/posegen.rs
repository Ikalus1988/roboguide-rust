//! **独立对拍/标定姿态生成器**（`scripts/gen_bulk_poses.py` 的 Rust 下沉，ADR-005）。
//!
//! ## 它解决什么问题（第一性原理）
//!
//! G3.1 的正文是「1000 点对拍 / 选解一致率 ≥95%」。手上那批点**全部参与了拟合**
//! ⇒ 用它们自检是**样本内**的。真正的缺口是**一批没参与拟合的点**。
//! 本模块负责生成它们：排除拟合点、系统覆盖关节空间、可复现（固定种子）、
//! 并顺带生成**构型字母的判定集**（U/D 分歧区、T/B 候选、判别边界、语义锚点）。
//!
//! ## 分组（每组解决一个具体问题）
//!
//! | 组 | 目的 |
//! |---|---|
//! | `axis` | 每根轴单独动，覆盖多个幅值 |
//! | `boundary` | **判别边界**：把点摆在 U/D 判定边界上（随机点几乎不落在边界上） |
//! | `semantic` | **语义锚点**：人眼看着就能判「工具朝上/朝下」，用来钉字母语义 |
//! | `pair` | 两轴组合（拟合集里几乎没有组合姿） |
//! | `ud` | U/D 分歧区：负有效肘角但 `J2+J3 ≥ 90` |
//! | `tb` | T/B 候选：J3 大而腕部姿态各异 |
//! | `j1combo` | J1 的符号缺口：J1 与其它轴**同时**动 |
//! | `bulk` | 主体：关节空间随机点 |
//!
//! ## 采集侧的三条硬约束（都来自实测，不许「优化」掉）
//!
//! 1. **可达性过滤必须在生成时做**：J2/J3 网格会造出「完全伸展」或「贴着奇异」的姿态
//!    ⇒ 控制器**直接拒运动**（`INTP-313`，且**没有别的错误信息**）⇒ 机器人纹丝不动
//!    ⇒ 看着像采集脚本坏了。实测：93 站只有 2 站到位、根因就是这些点。
//! 2. **程序名带序号（团队防御约定）**：同名程序的 `COPY ... OVERWRITE` **不一定替换**
//!    控制器里的旧版本 ⇒ 实测发「零位」却跑到 `J2=51.32`（跑的是别的程序）。
//!    生成器仍沿用历史「去下划线 + 带序号」命名（**不是** FANUC 合法性要求：KTRANS V9.40
//!    实测接受中间下划线 `PROGRAM my_prog`，只拒首字符 `_`；见 issue #276）；保留去下划线
//!    只为向后兼容既有 `prog` 名单，不再把下划线写成拒收依据。
//! 3. **判定组排在前面**：控制器时段是稀缺资源，时段不够时先跑到的是判决性的那些。
//!
//! 另有一条**机型数据**级的约束走 [`crate::limits::CouplingLimit`]：J2/J3 耦合包络
//! （`MOTN-017 (A:2,3)`）。盒子限位表达不了对角边界 ⇒ 在 `--limits` 的 `couplings`
//! 里给窗口，生成时过滤并计数。2026-12-01 G13X 实测：196 点被 `J2+J3 ∈ [-62, +66]`
//! 零误差全分隔（详见 [`crate::limits::CouplingLimit`] 文档）。

use std::collections::HashSet;

use crate::equiv::EquivModel;
use crate::limits::CouplingLimit;

/// 轴名（`j1`..`j6`）。
const AXES: [&str; 6] = ["j1", "j2", "j3", "j4", "j5", "j6"];

/// 保守幅值（未取到手册限位前的默认；用 [`Options::limits`] 收紧）。
const DEFAULT_SPAN: [f64; 6] = [170.0, 120.0, 150.0, 170.0, 120.0, 170.0];

/// 单轴组的幅值档。
const AXIS_STEPS: [f64; 4] = [10.0, 30.0, 60.0, 90.0];

/// 组的优先级：**判定组在前**、bulk 主体在后（控制器时段稀缺）。
fn group_priority(group: &str) -> u8 {
    match group {
        "semantic" => 0,
        "boundary" => 1,
        "ud" => 2,
        "tb" => 3,
        "j1combo" => 4,
        "axis" => 5,
        "pair" => 6,
        _ => 7,
    }
}

/// 一组待生成的点：`(组名, [(id, 关节角)])`。
type GroupItems<'a> = (&'a str, Vec<(String, [f64; 6])>);

/// 生成器选项。
#[derive(Debug, Clone)]
pub struct Options {
    /// `bulk` 随机点数量。
    pub count: usize,
    /// 随机种子（固定 ⇒ 可复现）。
    pub seed: u64,
    /// 关节限位（度）；`None` = 用保守幅值。
    pub limits: Option<[[f64; 2]; 6]>,
    /// 耦合限位（对角窗口，如 J2+J3）；空 = 不做耦合过滤。
    ///
    /// 来自 `--limits` JSON 的 `couplings` 数组（见 [`crate::limits::CouplingLimit`]）。
    pub couplings: Vec<CouplingLimit>,
    /// 等效模型；给了才能算「判别边界」组与**可达性过滤**。
    pub model: Option<EquivModel>,
    /// 边界组带宽（度）：`|有效肘角| ≤ band`。
    pub boundary_band: f64,
    /// 边界组目标点数。
    pub boundary_count: usize,
    /// 只生成这些组（空 = 全给）。
    pub groups: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            count: 1000,
            seed: 20261128,
            limits: None,
            couplings: Vec::new(),
            model: None,
            boundary_band: 3.0,
            boundary_count: 40,
            groups: Vec::new(),
        }
    }
}

/// 一个生成出来的点。
#[derive(Debug, Clone, PartialEq)]
pub struct Pose {
    pub id: String,
    pub group: String,
    pub j_deg: [f64; 6],
    /// 控制器里用的程序名（历史约定去下划线 + 带序号，见模块文档的约束 2）。
    pub prog: String,
    /// `.KL` 文件名主干。
    pub kl: String,
}

/// 生成报告的计数（**丢掉了多少**必须报，否则「过滤器没在工作」看不出来）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GenStats {
    /// 落在拟合集里被排除的点数。
    pub dup_fit: usize,
    /// 组内重复被去重的点数。
    pub dup_in_group: usize,
    /// 物理不可达被丢弃的点数。
    pub unreachable: usize,
    /// 落在耦合包络窗外被丢弃的点数（如 J2+J3 窗口）。
    pub coupling_out: usize,
    /// 被限位夹紧的点：`(id, 被夹的轴)`。
    pub clamped: Vec<(String, Vec<String>)>,
}

/// 生成结果。
#[derive(Debug, Clone)]
pub struct GenResult {
    pub poses: Vec<Pose>,
    pub stats: GenStats,
    /// 每组生了多少（生成后、过滤前）。
    pub per_group: Vec<(String, usize)>,
}

/// 极简确定性 PRNG（splitmix64）。
///
/// 为什么不用 `rand` crate：生成器要**跨实现逐位一致**（与 Python 版对拍），
/// 而 `rand` 的算法会随版本变；自己拿 splitmix64 就永远可复现、零依赖。
#[derive(Debug, Clone)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `[0, 1)`
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// `[lo, hi)`
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// `[0, n)` 的整数。
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// 姿态的量化键（0.01° 分辨率）⇒ 用来判「已在拟合集里」。
fn key(j: &[f64; 6]) -> [i64; 6] {
    let mut out = [0i64; 6];
    for (i, v) in j.iter().enumerate() {
        out[i] = (v / 0.01).round() as i64;
    }
    out
}

/// 有效幅值（给了限位就收紧到限位）。
fn span_of(limits: Option<&[[f64; 2]; 6]>) -> [f64; 6] {
    let mut span = DEFAULT_SPAN;
    if let Some(l) = limits {
        for i in 0..6 {
            let lo = l[i][0].abs();
            let hi = l[i][1].abs();
            span[i] = span[i].min(lo.max(hi));
        }
    }
    span
}

fn gen_axis_group(span: &[f64; 6]) -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    for i in 0..6 {
        for step in AXIS_STEPS {
            if step > span[i] {
                continue;
            }
            for sign in [1.0f64, -1.0] {
                let mut j = [0.0f64; 6];
                j[i] = sign * step;
                out.push((
                    format!(
                        "axis_{}_{}{}",
                        AXES[i],
                        if sign > 0.0 { 'p' } else { 'm' },
                        step as i64
                    ),
                    j,
                ));
            }
        }
    }
    out
}

fn gen_pair_group(rng: &mut Rng, span: &[f64; 6], n: usize) -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    for k in 0..n {
        let a = rng.below(6);
        let mut b = rng.below(6);
        while b == a {
            b = rng.below(6);
        }
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        let mut j = [0.0f64; 6];
        j[a] = round2(rng.range(-span[a], span[a]));
        j[b] = round2(rng.range(-span[b], span[b]));
        out.push((format!("pair_{}_{}_{k:04}", AXES[a], AXES[b]), j));
    }
    out
}

fn gen_bulk_group(rng: &mut Rng, span: &[f64; 6], n: usize) -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    for k in 0..n {
        let mut j = [0.0f64; 6];
        for i in 0..6 {
            j[i] = round2(rng.range(-span[i], span[i]));
        }
        out.push((format!("bulk_{k:05}"), j));
    }
    out
}

/// U/D 分歧区：**负有效肘角**但 `J2 + J3 ≥ 90`（旧阈值规则与几何规则在这里打架）。
fn gen_ud_group() -> Vec<(String, [f64; 6])> {
    let combos: [([f64; 6], &str); 8] = [
        ([0.0, 120.0, 0.0, 0.0, 0.0, 0.0], "J2 大（肘角负）"),
        ([0.0, 145.0, 0.0, 0.0, 0.0, 0.0], "J2=145"),
        ([0.0, 120.0, 60.0, 0.0, 0.0, 0.0], "J2 大 + J3 正"),
        ([0.0, 120.0, -60.0, 0.0, 0.0, 0.0], "J2 大 + J3 负"),
        ([0.0, 100.0, 30.0, 0.0, 0.0, 0.0], "J2+J3=130"),
        ([0.0, 90.0, 0.0, 0.0, 0.0, 0.0], "J2=90（肘角零附近）"),
        ([0.0, 60.0, 60.0, 0.0, 0.0, 0.0], "KC12 同类"),
        ([0.0, 150.0, 30.0, 0.0, 0.0, 0.0], "J2 大 + J3 中"),
    ];
    combos
        .iter()
        .enumerate()
        .map(|(k, (j, _note))| (format!("ud_{k:02}"), *j))
        .collect()
}

/// T/B 候选：**J3 大**而**腕部姿态各异**。
///
/// 现有唯一的 B 样本 `J4=J5=J6=0` ⇒ 腕部姿态与所有 T 样本相同 ⇒ 是**退化点**，
/// 说明不了 T/B 跟什么有关。这里让 J3 大而腕部取不同组合：
/// 若 B 只看 J3 ⇒ 这些点都是 B；若与 J6 有关 ⇒ 它们会分家 ⇒ 一次采完就能分辨。
fn gen_tb_group() -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    let mut k = 0usize;
    for j3 in [120.0, 135.0, 150.0, 160.0] {
        for (j4, j6) in [
            (0.0, 0.0),
            (30.0, 0.0),
            (0.0, 30.0),
            (-30.0, 0.0),
            (0.0, -30.0),
            (30.0, 30.0),
        ] {
            out.push((format!("tb_{k:02}"), [0.0, 0.0, j3, j4, 0.0, j6]));
            k += 1;
        }
    }
    out
}

/// **语义探针组**：人眼一看就能判「工具朝上/朝下」的姿态。
///
/// 为什么需要：我们拟合的三个 cfg 标签与 FANUC 标准语义对不上 ⇒ 需要一次
/// 「语义锚点」实验：操作员**看着机器人**说出可观察事实 + 同时读回 cfg 串
/// ⇒ 一次就把「哪个字母对应哪个语义」钉死。
fn gen_semantic_group() -> Vec<(String, [f64; 6])> {
    let plan: [(&str, [f64; 6]); 8] = [
        ("tool_down", [0.0, 20.0, -90.0, 0.0, 0.0, 0.0]),
        ("tool_up", [0.0, 20.0, 90.0, 0.0, 0.0, 0.0]),
        ("tool_horiz", [0.0, 20.0, 0.0, 0.0, 0.0, 0.0]),
        ("tool_roll90", [0.0, 20.0, 0.0, 90.0, 0.0, 0.0]),
        ("tool_rollm90", [0.0, 20.0, 0.0, -90.0, 0.0, 0.0]),
        ("tool_zflip", [0.0, 20.0, 0.0, 0.0, 0.0, 180.0]),
        ("arm_down", [0.0, -40.0, 20.0, 0.0, 0.0, 0.0]),
        ("arm_up", [0.0, 90.0, 20.0, 0.0, 0.0, 0.0]),
    ];
    plan.iter()
        .map(|(name, j)| (format!("sem_{name}"), *j))
        .collect()
}

/// J1 的符号缺口：J1 与**其它轴同时动**（拟合集里 J1 只有单轴姿 ⇒ 符号只能靠先验）。
fn gen_j1_group() -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    let mut k = 0usize;
    for j1 in [-150.0, 150.0, -60.0, 60.0] {
        for (other, val) in [(1usize, 30.0), (1, -30.0), (2, 30.0), (2, -30.0)] {
            let mut j = [0.0f64; 6];
            j[0] = j1;
            j[other] = val;
            out.push((format!("j1combo_{k:02}"), j));
            k += 1;
        }
    }
    out
}

/// **判别边界组**：把采样点摆在 U/D 判定边界上。
///
/// 为什么：一个判据的可辨识性只在**它的判定边界附近**被检验。随机撒点几乎不会落在
/// 边界上（余量 12.92° 的规则，随机点落在 ±3° 内的概率极低）⇒ 边界附近的点才是
/// 「判决性」的样本 ⇒ 采样点应该由**模型反解的边界**决定，而不是由随机数决定。
fn gen_boundary_group(
    model: &EquivModel,
    span: &[f64; 6],
    band: f64,
    want: usize,
    rng: &mut Rng,
) -> Vec<(String, [f64; 6])> {
    let mut out = Vec::new();
    let j2s = [
        -150.0, -120.0, -90.0, -60.0, -30.0, 0.0, 30.0, 60.0, 90.0, 120.0, 150.0,
    ];
    let j3s = j2s;
    let mut tries = 0usize;
    while out.len() < want && tries < want * 400 {
        let j2 = j2s[tries % j2s.len()];
        let j3 = j3s[(tries / j2s.len()) % j3s.len()];
        tries += 1;
        let j1 = round2(rng.range(-span[0], span[0]));
        let j5 = round2(rng.range(-span[4], span[4]));
        let j = [j1, j2, j3, 0.0, j5, 0.0];
        let Some(a) = model.elbow_angle_deg(&j) else {
            continue;
        };
        // ⚠ **必须同时物理可达**：贴着奇异的点控制器直接拒运动 ⇒ 采回来全是「没到」。
        // ⇒ 用「可达集合里最贴近边界」的点：band 内 + 臂展包络内 + 不贴奇异。
        if a.abs() <= band && model.sampleable(&j, false) {
            out.push((format!("boundary_{:03}", out.len()), j));
        }
    }
    out
}

/// 把超限位的轴夹到限位内，返回被夹过的轴名。
fn clamp_to_limits(j: &mut [f64; 6], limits: Option<&[[f64; 2]; 6]>) -> Vec<String> {
    let mut touched = Vec::new();
    let Some(l) = limits else {
        return touched;
    };
    for i in 0..6 {
        let (lo, hi) = (l[i][0], l[i][1]);
        if j[i] < lo {
            j[i] = lo;
            touched.push(AXES[i].to_string());
        } else if j[i] > hi {
            j[i] = hi;
            touched.push(AXES[i].to_string());
        }
    }
    touched
}

/// 生成全部姿态。
///
/// `fit_set` = 拟合集（这些点会被排除，保证「独立」）。
pub fn generate(opts: &Options, fit_set: &[[f64; 6]]) -> GenResult {
    let mut rng = Rng::new(opts.seed);
    let span = span_of(opts.limits.as_ref());
    let fit_keys: HashSet<[i64; 6]> = fit_set.iter().map(key).collect();

    let mut groups: Vec<GroupItems> = vec![
        ("axis", gen_axis_group(&span)),
        (
            "boundary",
            match &opts.model {
                Some(m) => {
                    gen_boundary_group(m, &span, opts.boundary_band, opts.boundary_count, &mut rng)
                }
                None => Vec::new(),
            },
        ),
        ("semantic", gen_semantic_group()),
        (
            "pair",
            gen_pair_group(&mut rng, &span, (opts.count / 20).max(20)),
        ),
        ("ud", gen_ud_group()),
        ("tb", gen_tb_group()),
        ("j1combo", gen_j1_group()),
        ("bulk", gen_bulk_group(&mut rng, &span, opts.count)),
    ];

    if !opts.groups.is_empty() {
        let want: HashSet<&str> = opts.groups.iter().map(String::as_str).collect();
        groups.retain(|(g, _)| want.contains(g));
    }

    let per_group: Vec<(String, usize)> = groups
        .iter()
        .map(|(g, items)| ((*g).to_string(), items.len()))
        .collect();

    // 流水线：限位夹紧 → 排除拟合集 → 组内去重 → 物理可达过滤 → 耦合包络过滤
    // ⚠ 夹紧必须在过滤**之前**：过滤判据（key/可达/耦合）都该作用在最终值上，
    //   否则「夹紧后落窗外」的点会漏网（2026-12-01 J2/J3 耦合包络实装时订正）。
    let mut stats = GenStats::default();
    let mut seen: HashSet<[i64; 6]> = HashSet::new();
    let mut poses: Vec<Pose> = Vec::new();
    for (group, items) in &groups {
        for (base_id, j) in items {
            let mut j = *j;
            let touched = clamp_to_limits(&mut j, opts.limits.as_ref());
            let k = key(&j);
            if fit_keys.contains(&k) {
                stats.dup_fit += 1;
                continue;
            }
            if !seen.insert(k) {
                stats.dup_in_group += 1;
                continue;
            }
            // ⚠ 可达性过滤：没有模型就**不做**（不猜），并在报告里说明
            if let Some(m) = &opts.model
                && !m.sampleable(&j, *group == "boundary")
            {
                stats.unreachable += 1;
                continue;
            }
            // 耦合包络（如 J2+J3 窗口）：窗外的点控制器直接 MOTN-017 拒运动
            if !opts.couplings.iter().all(|c| c.contains(&j)) {
                stats.coupling_out += 1;
                continue;
            }
            if !touched.is_empty() {
                stats.clamped.push((base_id.clone(), touched));
            }
            poses.push(Pose {
                id: base_id.clone(),
                group: (*group).to_string(),
                j_deg: j,
                prog: String::new(),
                kl: String::new(),
            });
        }
    }

    // 优先级排序：判定组在前、bulk 在后
    poses.sort_by(|a, b| {
        group_priority(&a.group)
            .cmp(&group_priority(&b.group))
            .then_with(|| a.id.cmp(&b.id))
    });

    // **程序名生成**（沿用历史去下划线 + 带序号命名，见模块文档的约束 2）
    for (i, p) in poses.iter_mut().enumerate() {
        let stem: String = p.id.to_uppercase().chars().filter(|c| *c != '_').collect();
        // 程序名 ≤12 字符：head 长度按序号位数反推（i≥10000 时序号 5 位，
        // head 必须让到 7 字符以内，否则 `{head}{i:04}` 会变 13 字符越界）。
        let digits = i.to_string().len().max(4);
        let head: String = stem.chars().take(12 - digits).collect();
        p.prog = format!("{head}{i:04}");
        p.kl = format!("{}_{i:04}", p.id);
    }

    GenResult {
        poses,
        stats,
        per_group,
    }
}

impl GenResult {
    /// 各轴最大幅值（**限位未知时必须对着手册核一眼**）。
    pub fn amplitude_summary(&self) -> String {
        let mut parts = Vec::new();
        for (i, name) in AXES.iter().enumerate() {
            let m = self
                .poses
                .iter()
                .map(|p| p.j_deg[i].abs())
                .fold(0.0f64, f64::max);
            parts.push(format!("{name}≤{m:.0}°"));
        }
        parts.join(" ")
    }

    /// 采集时段估算（单线程控制器，每姿 3~10s）。
    pub fn time_estimate(&self) -> (usize, usize) {
        let n = self.poses.len();
        (n * 3 / 60, n * 10 / 60)
    }

    /// `index.jsonl`（采集链的输入契约）。
    ///
    /// 字段与 Python 版一致：`id / group / j_deg / prog / kl`。
    pub fn index_jsonl(&self) -> String {
        let mut out = String::new();
        for p in &self.poses {
            let row = serde_json::json!({
                "id": p.id,
                "group": p.group,
                "j_deg": p.j_deg,
                "prog": p.prog,
                "kl": p.kl,
            });
            out.push_str(&row.to_string());
            out.push('\n');
        }
        out
    }

    /// 一个姿态的 `.KL` 源码（控制器侧用 `ktrans` 转 `.pc`）。
    ///
    /// **换行必须是 `\r\n`**：FANUC 控制器的 `.ls` / `.KL` 文本契约是 CRLF。
    /// 在 macOS/Linux 上 `writeln!` / `format!("...\n")` 会吐 LF，传回控制器
    /// 会格式报错。这里显式写 `\r\n`，不依赖平台默认换行。
    pub fn kl_source(&self, p: &Pose) -> String {
        format!(
            "/PROG  {name}\r\n/ATTR\r\nOWNER\t\t= MNEDITOR;\r\nCOMMENT\t\t= \"rgx calib\";\r\n\
PROG_SIZE\t= 0;\r\nCREATE\t\t= DATE 26-12-01  TIME 00:00:00;\r\n\
MODIFIED\t= DATE 26-12-01  TIME 00:00:00;\r\nFILE_NAME\t= {name};\r\nVERSION\t\t= 0;\r\n\
LINE_COUNT\t= 0;\r\nMEMORY_SIZE\t= 0;\r\nPROTECT\t\t= READ_WRITE;\r\nTCD:  STACK_SIZE\t= 0,\r\n\
      TASK_PRIORITY\t= 50,\r\n      TIME_SLICE\t= 0,\r\n      BUSY_LAMP_OFF\t= 0,\r\n\
      ABORT_REQUEST\t= 0,\r\n      PAUSE_REQUEST\t= 0;\r\nDEFAULT_GROUP\t= 1,*,*,*,*;\r\n\
CONTROL_CODE\t= 00000000 00000000;\r\n/APPL\r\n/MN\r\n   1:  J P[1] 100% FINE    ;\r\n\
/POS\r\nP[1]{{\r\n   GP1:\r\n\tUF : 0, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',\r\n\
\tX = 0.00 mm,\tY = 0.00 mm,\tZ = 0.00 mm,\r\n\tW = 0.00 deg,\tP = 0.00 deg,\tR = 0.00 deg\r\n}};\r\n/END\r\n",
            name = p.prog,
        )
    }

    /// 语义锚点表（给人「看着机器人填」用）。
    pub fn semantic_sheet(&self, model: Option<&EquivModel>) -> Option<String> {
        let m = model?;
        let sem: Vec<&Pose> = self
            .poses
            .iter()
            .filter(|p| p.group == "semantic")
            .collect();
        if sem.is_empty() {
            return None;
        }
        let mut s = String::new();
        s.push_str("# 语义锚点实验：看着机器人，填「工具朝哪」+ 回读的 cfg 串\n");
        s.push_str("> 每个姿态跑完，把控制器回读的 cfg 串抄到最后一列；「工具朝向」由**你看着机器人**判断。\n");
        s.push_str("> 模型预测只是参考（若与你的观察不一致 ⇒ 模型或语义理解有问题，请圈出来）。\n");
        s.push_str("| id | 关节角 | 模型预测的工具朝向 | 你的观察（工具朝上/朝下/朝前/朝后…） | 回读 cfg 串 |\n");
        s.push_str("|---|---|---|---|---|\n");
        for p in sem {
            let Some(chain) = m.forward(&p.j_deg).ok() else {
                continue;
            };
            // 工具轴向 = TCP 姿态的旋转矩阵列（Z 轴 = 第 3 列）
            let mat = chain.tcp;
            let zdir = [mat[0][2], mat[1][2], mat[2][2]];
            let xdir = [mat[0][0], mat[1][0], mat[2][0]];
            let mut desc = vec![if zdir[2] > 0.3 {
                "朝上"
            } else if zdir[2] < -0.3 {
                "朝下"
            } else {
                "水平"
            }];
            if xdir[0] > 0.3 {
                desc.push("朝前");
            } else if xdir[0] < -0.3 {
                desc.push("朝后");
            }
            let rounded: Vec<String> = p.j_deg.iter().map(|v| format!("{v:.1}")).collect();
            s.push_str(&format!(
                "| {} | [{}] | Z·基座Z={:+.2}, X·基座X={:+.2}（{}） | | |\n",
                p.id,
                rounded.join(", "),
                zdir[2],
                xdir[0],
                desc.join(" ")
            ));
        }
        Some(s)
    }
}

/// `index.jsonl` 的一行（`kin_calib_sample.py` 的读入契约）。
///
/// 严格解析：顶层必须是 object；只允许 `id`/`j_deg`/`group`/`prog`/`kl`。
/// `id` 必须是非空白字符串，`j_deg` 必须是恰好 6 个有限数；
/// 可选字段 `group`/`prog`/`kl` 若存在必须是字符串（`null` 拒绝）。
/// 其他任何形状返回 `None`（不 panic）。
pub fn parse_index_line(line: &str) -> Option<(String, [f64; 6])> {
    const ALLOWED: [&str; 5] = ["id", "j_deg", "group", "prog", "kl"];
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let obj = v.as_object()?;
    for key in obj.keys() {
        if !ALLOWED.contains(&key.as_str()) {
            return None;
        }
    }
    let id = obj.get("id")?.as_str()?;
    if id.trim().is_empty() {
        return None;
    }
    let arr = obj.get("j_deg")?.as_array()?;
    if arr.len() != 6 {
        return None;
    }
    let mut j = [0.0f64; 6];
    for (i, x) in arr.iter().enumerate() {
        let val = x.as_f64().filter(|f| f.is_finite())?;
        j[i] = val;
    }
    for key in ["group", "prog", "kl"] {
        if let Some(v) = obj.get(key)
            && !v.is_string()
        {
            return None;
        }
    }
    Some((id.to_string(), j))
}

/// `rgx gen poses --limits` 的扁平限位 JSON（`kin_calib/g13x_limits.json` 同款）。
///
/// ```json
/// {
///   "j1": [-185, 185], "j2": [-75, 76], "j3": [-133.7, 30],
///   "j4": [-360, 360], "j5": [-125, 125], "j6": [-360, 360],
///   "couplings": [
///     { "coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0, "source": "…" }
///   ]
/// }
/// ```
///
/// 没给的轴保持 `±∞`（沿用保守幅值）；`couplings` 可省略。
#[derive(Debug, Clone, PartialEq)]
pub struct FlatLimits {
    pub joints: [[f64; 2]; 6],
    pub couplings: Vec<CouplingLimit>,
}

/// 解析扁平限位 JSON。报错带字段名，**不静默回落**。
pub fn parse_limits_json(text: &str) -> Result<FlatLimits, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("not JSON: {e}"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| "limits JSON must be an object".to_string())?;
    // 未知顶层键明确报错：静默忽略会让拼错的轴保持 ±∞ ⇒ 走宽默认限位。
    for key in obj.keys() {
        if key != "couplings" && !AXES.contains(&key.as_str()) {
            return Err(format!(
                "unknown limits key '{key}' (allowed: j1..j6, couplings)"
            ));
        }
    }
    let mut joints = [[f64::NEG_INFINITY, f64::INFINITY]; 6];
    for (i, name) in AXES.iter().enumerate() {
        match obj.get(*name) {
            None => {}
            Some(arr) => {
                let arr = arr
                    .as_array()
                    .ok_or_else(|| format!("{name} must be [lo, hi]"))?;
                if arr.len() != 2 {
                    return Err(format!("{name} must be [lo, hi], got {} values", arr.len()));
                }
                let lo = arr[0]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("{name} lo must be a finite number, got {}", arr[0]))?;
                let hi = arr[1]
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| format!("{name} hi must be a finite number, got {}", arr[1]))?;
                if lo > hi {
                    return Err(format!("{name} lo {lo} > hi {hi}"));
                }
                joints[i] = [lo, hi];
            }
        }
    }
    let mut couplings = Vec::new();
    if let Some(list) = obj.get("couplings") {
        let list = list
            .as_array()
            .ok_or_else(|| "couplings must be an array".to_string())?;
        for (k, entry) in list.iter().enumerate() {
            let c = crate::limits::CouplingLimit::from_json_value(entry)
                .map_err(|e| format!("couplings[{k}]: {e}"))?;
            couplings.push(c);
        }
    }
    Ok(FlatLimits { joints, couplings })
}

/// 分组统计（人读）。
pub fn format_groups(per_group: &[(String, usize)]) -> String {
    per_group
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(g, n)| format!("{g}={n}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 重导出给 CLI 用：按组名过滤（空集合 = 全给）。
pub fn known_groups() -> Vec<&'static str> {
    vec![
        "axis", "boundary", "semantic", "pair", "ud", "tb", "j1combo", "bulk",
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTH: &str = r#"{
      "name": "SYNTH planar arm",
      "calibrated": false,
      "tcp_zero": [100.0, 0.0, 50.0],
      "tcp_zero_wpr": [0.0, -90.0, 0.0],
      "j1": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 0.0, 1.0], "sign": 1.0},
      "j2": {"crank": [0.0, 0.0, 30.0], "dir": [0.0, 1.0, 0.0], "sign": 1.0},
      "j3": {"point": [0.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
      "j4": {"dir": [1.0, 0.0, 0.0], "sign": -1.0},
      "j5": {"point": [80.0, 0.0, 50.0], "dir": [0.0, 1.0, 0.0], "sign": -1.0},
      "j6": {"dir": [1.0, 0.0, 0.0], "sign": -1.0}
    }"#;

    fn model() -> EquivModel {
        EquivModel::from_json(SYNTH).expect("synthetic model")
    }

    #[test]
    fn the_same_seed_gives_the_same_poses() {
        // 可复现是硬要求：控制器上重跑一批点必须和上次一模一样
        let o = Options {
            count: 20,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let a = generate(&o, &[]);
        let b = generate(&o, &[]);
        assert_eq!(a.poses.len(), 20);
        assert_eq!(a.poses, b.poses);
    }

    #[test]
    fn kl_source_is_crlf_and_ut_one_for_the_controller() {
        // FANUC 控制器只认 CRLF。macOS/Linux 上若误用 `\n`，传回控制器会格式报错
        // （2026-12-02 移植 macOS 时抓到的真隐患：原先 format!("...\n")）。
        // PRD A2 最小止损：`UT : 0` 会被控制器判 ASBN-022 ⇒ 生成模板必须写 `UT : 1`。
        let o = Options {
            count: 1,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        let src = r.kl_source(&r.poses[0]);
        assert!(src.contains("\r\n"), "must contain CRLF line endings");
        assert!(
            !src.split("\r\n").any(|line| line.contains('\n')),
            "no bare LF allowed alongside CRLF"
        );
        assert!(src.starts_with("/PROG  "), "keeps the FANUC header");
        assert!(src.ends_with("/END\r\n"), "keeps the FANUC trailer");
        assert!(
            src.contains("UF : 0, UT : 1,"),
            "UT 必须从 1 起（UT : 0 会被控制器判 ASBN-022）：{}",
            src.lines()
                .find(|l| l.contains("UT :"))
                .unwrap_or("<missing UT>")
        );
        assert!(
            !src.contains("UT : 0"),
            "不得写 UT : 0（PRD A2 / ASBN-022）：{}",
            src.lines()
                .find(|l| l.contains("UT :"))
                .unwrap_or("<missing UT>")
        );
    }

    #[test]
    fn a_different_seed_gives_different_poses() {
        let mk = |seed: u64| Options {
            count: 20,
            seed,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let a = generate(&mk(1), &[]);
        let b = generate(&mk(2), &[]);
        assert_ne!(a.poses, b.poses, "换种子必须换点，否则种子没生效");
    }

    #[test]
    fn points_in_the_fit_set_are_excluded() {
        // 「独立」的定义：不许出现在拟合集里
        let o = Options {
            count: 50,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let first = generate(&o, &[]);
        // 拿前 10 个当「拟合集」
        let fit: Vec<[f64; 6]> = first.poses.iter().take(10).map(|p| p.j_deg).collect();
        let second = generate(&o, &fit);
        assert_eq!(
            second.stats.dup_fit, 10,
            "拟合集里的 10 个点必须被排除并计数"
        );
        let keys: HashSet<[i64; 6]> = fit.iter().map(key).collect();
        for p in &second.poses {
            assert!(
                !keys.contains(&key(&p.j_deg)),
                "独立点不许落在拟合集里：{} {:?}",
                p.id,
                p.j_deg
            );
        }
    }

    #[test]
    fn program_names_are_legal_and_carry_an_index() {
        // 分两层校验，不混写依据：
        // - 硬合法性（真机证实，#276）：ASCII、首字符 ASCII 字母、其余字母/数字/下划线；
        //   中间下划线合法（ktrans 接受 `PROGRAM my_prog`），不再断言「不许下划线」；
        // - 团队约定（非 FANUC 合法性）：≤12 字符、带序号（防同名 COPY OVERWRITE 不可靠）。
        // 生成器仍沿用历史去下划线命名（向后兼容既有名单），不是合法性要求。
        let o = Options {
            count: 10,
            groups: vec!["bulk".into(), "semantic".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        let mut seen = HashSet::new();
        for p in &r.poses {
            let first = p.prog.chars().next().expect("程序名非空");
            assert!(
                first.is_ascii_alphabetic(),
                "硬合法性：首字符必须是 ASCII 字母：{}",
                p.prog
            );
            assert!(
                p.prog
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "硬合法性：只能是 ASCII 字母/数字/下划线：{}",
                p.prog
            );
            assert!(
                p.prog.chars().count() <= 12,
                "团队约定：程序名 ≤12 字符（默认策略保留）：{}",
                p.prog
            );
            assert!(
                p.prog.chars().any(|c| c.is_ascii_digit()),
                "团队约定：程序名必须带序号（默认策略保留）：{}",
                p.prog
            );
            assert!(seen.insert(p.prog.clone()), "程序名必须唯一：{}", p.prog);
        }
    }

    #[test]
    fn program_names_stay_within_12_chars_past_10000_poses() {
        // i≥10000 时 `{i:04}` 变成 5 位；head 若固定取 8 字符会变 13 字符越界。
        let o = Options {
            count: 12000,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert_eq!(r.poses.len(), 12000);
        let mut seen = HashSet::new();
        for p in &r.poses {
            let first = p.prog.chars().next().expect("程序名非空");
            assert!(
                first.is_ascii_alphabetic(),
                "首字符必须是 ASCII 字母：{}",
                p.prog
            );
            assert!(
                p.prog.chars().count() <= 12,
                "程序名必须 ≤12 字符：{}（{} 字符）",
                p.prog,
                p.prog.chars().count()
            );
            assert!(seen.insert(p.prog.clone()), "程序名必须唯一：{}", p.prog);
        }
        // 确认真的跨过了 4 位序号边界
        assert!(
            r.poses[10000].prog.ends_with("10000"),
            "第 10000 个程序名应带 5 位序号：{}",
            r.poses[10000].prog
        );
    }

    #[test]
    fn judgement_groups_come_before_the_bulk_body() {
        // 控制器时段稀缺 ⇒ 判定组必须排在前面
        let o = Options {
            count: 200,
            groups: vec![
                "bulk".into(),
                "semantic".into(),
                "boundary".into(),
                "ud".into(),
            ],
            model: Some(model()),
            ..Default::default()
        };
        let r = generate(&o, &[]);
        let first_bulk = r.poses.iter().position(|p| p.group == "bulk");
        let first_sem = r.poses.iter().position(|p| p.group == "semantic");
        if let (Some(b), Some(s)) = (first_bulk, first_sem) {
            assert!(s < b, "semantic 组必须排在 bulk 之前");
        }
    }

    #[test]
    fn unreachable_poses_are_dropped_and_counted() {
        // 实测：93 站只有 2 站到位，根因就是「贴着奇异/完全伸展」的点被控制器直接拒。
        // ⇒ 有模型时必须在**生成时**就过滤掉，并计数。
        let o = Options {
            count: 300,
            groups: vec!["bulk".into()],
            model: Some(model()),
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert!(
            r.stats.unreachable > 0,
            "随机点里必然有不可采的（肘角贴奇异/超臂展），必须被过滤并计数"
        );
        assert!(
            r.poses.len() < 300,
            "过滤后应当少于 300 个点，实际 {}",
            r.poses.len()
        );
        // 留下的必须都过 sampleable
        let m = model();
        for p in &r.poses {
            assert!(
                m.sampleable(&p.j_deg, false),
                "留下的点必须可采：{} {:?}",
                p.id,
                p.j_deg
            );
        }
    }

    #[test]
    fn without_a_model_no_reachability_filtering_happens() {
        // 没模型 ⇒ **不猜**（不做可达过滤），也不能假装过滤了
        let o = Options {
            count: 100,
            groups: vec!["bulk".into()],
            model: None,
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert_eq!(r.stats.unreachable, 0, "没模型时不该有可达性过滤计数");
        assert_eq!(r.poses.len(), 100);
    }

    #[test]
    fn limits_are_clamped_and_reported() {
        let mut limits = [[-1e9, 1e9]; 6];
        limits[0] = [-30.0, 30.0];
        let o = Options {
            count: 50,
            groups: vec!["bulk".into()],
            limits: Some(limits),
            ..Default::default()
        };
        let r = generate(&o, &[]);
        for p in &r.poses {
            assert!(
                p.j_deg[0] >= -30.0 - 1e-9 && p.j_deg[0] <= 30.0 + 1e-9,
                "J1 必须被夹到 ±30 内：{:?}",
                p.j_deg
            );
        }
    }

    #[test]
    fn the_index_jsonl_round_trips() {
        let o = Options {
            count: 20,
            groups: vec!["semantic".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        let text = r.index_jsonl();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), r.poses.len());
        for (line, p) in lines.iter().zip(r.poses.iter()) {
            let (id, j) = parse_index_line(line).expect("index line must parse");
            assert_eq!(id, p.id);
            assert_eq!(j, p.j_deg);
        }
    }

    #[test]
    fn the_semantic_sheet_lists_the_semantic_group_only() {
        let o = Options {
            count: 5,
            groups: vec!["semantic".into(), "bulk".into()],
            model: Some(model()),
            ..Default::default()
        };
        let r = generate(&o, &[]);
        let m = model();
        let sheet = r.semantic_sheet(Some(&m)).expect("sheet");
        assert!(sheet.contains("sem_"), "表里要列语义组的 id");
        assert!(!sheet.contains("bulk_"), "表里不该有 bulk 组的点");
        // 没有模型 ⇒ 不出表（不猜朝向）
        assert!(r.semantic_sheet(None).is_none());
    }

    #[test]
    fn per_group_counts_survive_filtering_as_a_separate_number() {
        // 「生成多少」与「留下多少」必须分开报，否则过滤器没在工作也看不出来
        let o = Options {
            count: 100,
            groups: vec!["semantic".into(), "ud".into(), "tb".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert_eq!(r.per_group.len(), 3);
        let total_gen: usize = r.per_group.iter().map(|(_, n)| n).sum();
        // 每个生成点要么留下、要么进某一个丢弃桶——总数必须守恒
        assert_eq!(
            total_gen,
            r.poses.len()
                + r.stats.dup_fit
                + r.stats.dup_in_group
                + r.stats.unreachable
                + r.stats.coupling_out
        );
    }

    // ── 耦合包络（J2/J3 窗口，2026-12-01 G13X 实测反哺）─────────────

    /// 实测窗口：`J2+J3 ∈ [-61, 65]`（到位区内收 0.8°）。
    fn j2j3_window() -> CouplingLimit {
        CouplingLimit {
            coeffs: [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
            min: Some(-61.0),
            max: Some(65.0),
            source: "G13X 实测 2026-12-01".to_string(),
        }
    }

    #[test]
    fn coupling_limits_drop_and_count_out_of_window_points() {
        // 实测血债：窗外点控制器直接 MOTN-017 拒运动 ⇒ 生成时就该丢，且必须计数
        let o = Options {
            count: 400,
            seed: 7,
            groups: vec!["bulk".into(), "ud".into()],
            couplings: vec![j2j3_window()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert!(
            r.stats.coupling_out > 0,
            "随机点里必有窗外的（ud 组整组就在窗外），必须被过滤并计数"
        );
        for p in &r.poses {
            let sum = p.j_deg[1] + p.j_deg[2];
            assert!(
                (-61.0..=65.0).contains(&sum),
                "留下的点必须在 J2+J3 窗口内：{} sum={sum}",
                p.id
            );
        }
    }

    #[test]
    fn without_couplings_nothing_is_dropped_by_the_window() {
        // 没给耦合限位 ⇒ **不猜**（与可达性过滤同一条「不猜」纪律）
        let o = Options {
            count: 50,
            groups: vec!["bulk".into()],
            ..Default::default()
        };
        let r = generate(&o, &[]);
        assert_eq!(r.stats.coupling_out, 0, "没给耦合限位不该有窗外计数");
        assert_eq!(r.poses.len(), 50);
    }

    #[test]
    fn the_measured_window_accepts_the_ok_side_and_rejects_the_motn017_side() {
        // 边界判据钉死在实测点上（196 点零误差全分隔的两侧代表）
        let c = j2j3_window();
        let mut ok = [0.0; 6];
        ok[1] = 76.0;
        ok[2] = -60.0; // sum=16：实测到位（handoff「J2=76 时 J3=-60 可」）
        assert!(c.contains(&ok));
        let mut bad = [0.0; 6];
        bad[1] = 76.0;
        bad[2] = 0.0; // sum=76：实测 MOTN-017（ud_00）
        assert!(!c.contains(&bad));
        let mut bad2 = [0.0; 6];
        bad2[1] = 0.0;
        bad2[2] = -70.0; // sum=-70：实测 MOTN-017（waxis_j3_m070）
        assert!(!c.contains(&bad2));
    }

    #[test]
    fn flat_limits_json_parses_boxes_and_couplings() {
        let text = r#"{
          "j1": [-185, 185], "j2": [-75, 76], "j3": [-133.7, 30],
          "couplings": [
            {"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0, "source": "x"}
          ]
        }"#;
        let l = parse_limits_json(text).expect("parse");
        assert_eq!(l.joints[1], [-75.0, 76.0]);
        assert_eq!(l.couplings.len(), 1);
        assert_eq!(l.couplings[0].describe(), "J2+J3 ∈ [-61, 65]");
        // 没给的轴保持 ±∞
        assert_eq!(l.joints[5][0], f64::NEG_INFINITY);

        // 缺 couplings 也合法
        let bare = parse_limits_json(r#"{"j1": [-10, 10]}"#).expect("bare");
        assert!(bare.couplings.is_empty());

        // 坏形状必须报错，不静默回落
        assert!(parse_limits_json(r#"{"j2": [10, -10]}"#).is_err());
        assert!(parse_limits_json(r#"{"couplings": {"j2": 1}}"#).is_err());
    }
}
