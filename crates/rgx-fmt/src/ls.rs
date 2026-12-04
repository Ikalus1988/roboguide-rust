//! `.ls`（ASCII TP 程序）解析与往返。
//!
//! 双轨设计：**原文逐行保留**（round-trip 按构造逐字节成立）+ **结构化解析**
//! （运动语句/位置记录的字段暴露给上层校验与对比，G1.1 对拍 tpLs.js 用）。
//! 未识别的语句不丢——一律以 [`StatementKind::Other`] 连原文带过。

/// 运动类型（`J`/`L`/`C`/`A`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionType {
    Joint,
    Linear,
    Circle,
    Arc,
}

/// 速度值（运动语句第 3 段）。
#[derive(Debug, Clone, PartialEq)]
pub enum Speed {
    /// `100%` / `33%`
    Percent(f64),
    /// `200mm/sec`
    MmPerSec(f64),
    /// `90deg/sec`
    DegPerSec(f64),
    /// `0.5sec`
    Sec(f64),
    /// 未识别形态，原文保留
    Other(String),
}

/// 终止类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Termination {
    Fine,
    /// `CNT0`–`CNT100`
    Cnt(u8),
    Other(String),
}

/// `Tool_Offset`/`Offset` 的操作数寄存器（`PR[n]` / `LR[n]` / `R[n]`，
/// 点名 `PR[2:Home]` 同 [`PosRef`] 口径：只留数字下标）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegRef {
    /// `PR[n]`
    Pr(u32),
    /// `LR[n]`
    Lr(u32),
    /// `R[n]`
    R(u32),
}

/// skip-motion 操作数（`Skip,LBL[n]`，可带 quick-skip 存点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipSpec {
    /// `LBL[n]`
    pub lbl: u32,
    /// quick-skip 存点（`PR[m]=LPOS|JPOS`）；`None` = 普通 `Skip,LBL[n]`。
    pub store: Option<SkipStore>,
}

/// quick-skip 的停点存储（RUKUS 例 `PR[5]=LPOS`；真实语料实测还有 `=JPOS`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkipStore {
    /// `PR[m]`（点名不参与，同 [`PosRef`] 口径）。
    pub pr: u32,
    pub kind: SkipStoreKind,
}

/// 存点表示。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipStoreKind {
    /// `=LPOS`
    LPos,
    /// `=JPOS`
    JPos,
}

/// SEARCH 家族（词表根 `SEARCH`，J536 Touch Sensing）的操作数形态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchOpt {
    /// `SS[21]` —— SEARCH START，触碰 schedule 号。**真实产线拼写**（B2/M9
    /// 语料 998 行实测）；不裁剪、不猜上下界。
    Start(u32),
    /// `SE` —— SEARCH END。真实产线拼写（语料 935 行实测）。
    End,
    /// `SS[...]` —— **tpLs 渲染哨兵**：search 家族 token 的 kind/schedule 均
    /// 未渲染（实测 tpLs 把 `SS[n]` 的号、乃至 `SE` 都渲染成 `SS[...]`，
    /// ls_pairs_rg_all 1162 对里 176 行）。对拍口径见 [`options_eq`]。
    /// 与 `P[...]` 模板占位同形不同源：MI 模板原生的 `SS[...] ;` 是独立语句，
    /// 不进运动尾段；尾段里的 `SS[...]` 只来自 tpLs 渲染。
    Unrendered,
}

/// `DB <距离>mm,<动作>`（Distance Before：TCP 进入目标点半径 l 的球时触发动作）
/// 的结构化操作数。**真实产线拼写即规格**（`D:/ROBOGUIDE_重装前备份_20261014`
/// 226 行 / 56 文件实测）；词表例 `DB  100.0mm,CALL A` 仅形参考。
/// 多 token 语法：`CALL <标签>` 跨两个 token，动作括号内可含空格
/// （`DO[882:OFF:open applicator1]=OFF`）。
#[derive(Debug, Clone, PartialEq)]
pub struct DbSpec {
    /// `<距离>mm` 的距离值（产线拼写 `10.0mm` / `.5mm` 前导点小数；单位
    /// **只认小写 `mm`**，语料 452/452 全小写，大写不猜）。不设裁剪。
    pub distance_mm: f32,
    pub action: DbAction,
}

/// DB 动作（只收产线实测形态；未知形态整段留 [`MotionStmt::rest`]，不半拆）。
#[derive(Debug, Clone, PartialEq)]
pub enum DbAction {
    /// `CALL <标签>` —— 标签恰好一个 token，形状 `NAME` / `NAME(数字[,数字…])`
    /// （产线实测 `LASER_HOLD` / `LASTER_START(1)` / `A_LAS_CONT(1,1)`）。
    Call(String),
    /// `DO[<下标>:<注释>]=ON|OFF`。注释**不透明**（可含空格/冒号）：产线实测
    /// `DO[882:OFF:open applicator1]=OFF` 的注释是 `OFF:open applicator1`——
    /// 首冒号后整体归注释，不对 `OFF:` 前缀臆断字段语义。
    Do {
        index: u32,
        comment: String,
        value: DbIoState,
    },
    /// `GO[<下标>:<注释>]=<整数>`（产线实测 `GO[22:0:Para Number 1]=4`——
    /// 注释同 [`DbAction::Do`] 口径，`0:Para Number 1` 首冒号后整体归注释）。
    Go {
        index: u32,
        comment: String,
        value: i64,
    },
}

/// `DO[...]=ON|OFF` 的值（产线实测 ON/OFF 两态，不猜其他拼写）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DbIoState {
    On,
    Off,
}

/// `BACKUP=OPEN|CLOSE` / `:BACKUP[B=<状态>,ANTIC=<m>]`（SpotTool+ 备胎开合挂在
/// 运动上）。词表证据两式（例 `J P[4] 100% FINE :BACKUP[B=CLOSE,ANTIC=20]`）；
/// **产线语料 0 命中（synthetic only）**。字段序固定 `B=` 在前、可选 `ANTIC=`
/// 在后；ANTIC 不设裁剪（词表口径 0-1000 ms/mm，无产线证据不设限）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSpec {
    pub state: BackupState,
    /// `ANTIC=<m>` 每点预期开合提前量覆盖（缺省 = 用 SETUP 值）。
    pub antic: Option<u32>,
}

/// 备胎目标状态（词表值域 OPEN/CLOSE）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupState {
    Open,
    Close,
}

/// 运动语句尾段里**已结构化**的 motion-option（T-04 批次起）。
///
/// 口径：只有解析进这里（typed）才算被 `rgx fmt syntax-coverage` 认定；
/// 未识别的选项原文仍留在 [`MotionStmt::rest`]，不算覆盖。
#[derive(Debug, Clone, PartialEq)]
pub enum MotionOption {
    /// `Tool_Offset`（裸形=用 TOOL_OFFSET CONDITION 设定的 PR）/
    /// `Tool_Offset,PR[2]` / `,LR[1]` / `,R[1]`。操作数寄存器值在控制器，
    /// `.ls` 只有下标。
    ToolOffset(Option<RegRef>),
    /// `Offset` / `Offset,PR[1]` —— 同上（OFFSET CONDITION 口径）。
    Offset(Option<RegRef>),
    /// `ACC80` —— 加减速倍率整数。**不设 0-100 裁剪**：真实产线语料实测
    /// `ACC100`~`ACC150`（RUKUS 口径 0-500）；寄存器形态未见实样，不猜。
    Acc(u16),
    /// `INC` —— 增量位置修饰（位置数据当相对当前位的增量）。
    Inc,
    /// `Skip,LBL[3]` / quick-skip `Skip,LBL[999],PR[21:...]=JPOS`。
    Skip(SkipSpec),
    /// `COORD`（协调运动，J619）——裸旗标。词表 2 探针行均为裸形
    /// （`L P[2] 20mm/sec FINE COORD`）；**产线语料 0 命中（synthetic only）**。
    /// `COORD,,UTOOL`/joint/world 之类带操作数形态无语料、无词表例，不猜
    /// ⇒ 整 token 留 `rest`。
    Coord,
    /// SEARCH 家族（词表根 `SEARCH`，J536）——**真实产线拼写**是 `SS[n]`
    /// （SEARCH START）与 `SE`（SEARCH END），另收 tpLs 渲染哨兵 `SS[...]`。
    /// 词表探针的 `Search[dir]` 拼写产线 0 命中，且其 `[DIR]` 操作数语法
    /// 无语料证据 ⇒ 不猜，整 token 留 `rest`（见 [`SearchOpt`]）。
    Search(SearchOpt),
    /// `WJNT`（腕关节运动）——裸旗标。词表例拼写 `Wjnt`（大小写不敏感收）；
    /// **产线语料 0 命中（synthetic only）**。
    Wjnt,
    /// `BREAK`（CNT 运动在 WAIT 前继续向目标行进）——裸旗标（词表例
    /// `L P[1] 2000mm/sec CNT100 BREAK`）；**产线语料 0 命中（synthetic only）**。
    Break,
    /// `RTCP`（Rotated Tool Center Point，刀尖点控制）——裸旗标。词表例
    /// `L P[1] 100mm/sec FINE RTCP`，与产线拼写逐字一致；**产线语料
    /// 14,056 行 / 162 文件真实使用**。tpLs oracle 会吞掉 search 尾巴后的
    /// RTCP（退化侧连占位 token 都没有）⇒ 对拍归 `deferred`，见
    /// [`options_swallow_native_only`]。
    Rtcp,
    /// `PTH`（Pass Through：按可达速度规划短 CNT 段，提速并保路径精度）——
    /// 裸旗标。词表例 `L P[1] 100mm/sec FINE PTH`；**产线拼写** `PTH`（大写，
    /// 语料 42 行 / 21 文件实测），42/42 全部出现在 DB 尾巴尾随位
    /// （`… RTCP DB   10.0mm,GO[22:0:Para Number 1]=n PTH    ;`）。tpLs oracle
    /// 整条吞 DB 尾巴（连 PTH 在内，退化侧无任何占位 token）⇒ 对拍归
    /// `deferred`，见 [`options_swallow_db_tail`]。
    Pth,
    /// `MROT`（最小转角：腕轴取限位内最短关节移动，忽略 turn 数）——裸旗标。
    /// 词表例 `J P[1] 100% FINE MROT`；**产线语料 0 命中（synthetic only）**。
    Mrot,
    /// `FPLIN`（法兰盘中心走直线，缩短偏置 TCP 的行程）——裸旗标。词表例
    /// `L P[1] 100mm/sec FINE FPLIN`；**产线语料 0 命中（synthetic only）**。
    Fplin,
    /// `ORNT_BASE`（C/A 运动刀具姿态的参考方向）——裸旗标。词表例
    /// `L P[1] 100mm/sec FINE ORNT_BASE`；**产线语料 0 命中（synthetic only）**。
    OrntBase,
    /// `SOFTFLOAT[1]`（软浮动按 schedule 的 Exec start ratio 中途生效）——
    /// `SOFTFLOAT[n]` 方括号 schedule 号。**产线语料 0 命中（synthetic only）**；
    /// 裸形/异形内文不猜 ⇒ 整 token 留 [`MotionStmt::rest`]。
    SoftFloat(u32),
    /// `INPOS[1]`（多机握手：主机器人到位等待）——`INPOS[n]` 方括号握手组号。
    /// **产线语料 0 命中（synthetic only）**。
    Inpos(u32),
    /// `PR_STRT[1]`（从机器人等主机器人到位）——`PR_STRT[n]`。
    /// **产线语料 0 命中（synthetic only）**。
    PrStrt(u32),
    /// `PR_END[1]`（从机器人向主机器人报完成）——`PR_END[n]`。
    /// **产线语料 0 命中（synthetic only）**。
    PrEnd(u32),
    /// `PR_SYNC[1]`（等 + 报二合一）——`PR_SYNC[n]`。
    /// **产线语料 0 命中（synthetic only）**。
    PrSync(u32),
    /// `WV[3]`（编织频率/幅值按 weave schedule ramping）——`WV[n]` 方括号
    /// weave schedule 号（词表关键词形 `WV[n]`/`WV[i]`，无探针例）。
    /// **产线语料 0 命中（synthetic only）**。
    Wv(u32),
    /// `CTV50` / `CTV0`（连续转轴 %速度启动；0=停）——`CTV`+整数，**不设裁剪**。
    /// 词根 `CTVI` 与 `CTV` **共用存储拼写** `CTV<n>`（CTVI 词表例即 `CTV100`，
    /// 值域 -100..100 ⇒ 按 i16 收负速形态 `CTV-50`）⇒ 只登记 `CTV`，不给
    /// `CTVI` 幻影计数。**产线语料 0 命中（synthetic only）**。
    Ctv(i16),
    /// `EV50%`（扩展轴与机器人同步的 %速度）——`EV`+整数+`%`（词表例唯一
    /// 形态）；不带 `%` 的形态无证据 ⇒ 整 token 留 [`MotionStmt::rest`]。
    /// **产线语料 0 命中（synthetic only）**。
    Ev(u16),
    /// `Ind.EV50%`（扩展轴独立 %速度，与机器人同时起、独立收）——词根
    /// `IND.EV`，存储拼写 `Ind.EV<n>%`。**产线语料 0 命中（synthetic only）**。
    IndEv(u16),
    /// `RT_LD1`（退让直线距离 mm）——`RT_LD`+整数，**不设裁剪**。
    /// **产线语料 0 命中（synthetic only）**。
    RtLd(u32),
    /// `AP_LD1`（接近直线距离 mm）——`AP_LD`+整数，**不设裁剪**。
    /// **产线语料 0 命中（synthetic only）**。
    ApLd(u32),
    /// `SPTCH_OFS=R[1]`（Spot Program Touchup 逐点位置误差补偿）——只认
    /// `=R[n]` 操作数（词表例唯一形态；点名 `R[1:名]` 同 [`PosRef`] 口径）；
    /// 数值/其他寄存器形态无证据 ⇒ 整 token 留 [`MotionStmt::rest`]。
    /// **产线语料 0 命中（synthetic only）**。
    SptchOfs(u32),
    /// `SPTCH_RSD=R[1]`（Spot Program Touchup 逐点下板检测距离覆盖）——
    /// 操作数口径同 [`MotionOption::SptchOfs`]。
    /// **产线语料 0 命中（synthetic only）**。
    SptchRsd(u32),
    /// `VOFFSET,VR[1]`（iRVision 视觉偏移）——`VOFFSET,VR[n]`，VR 下标同
    /// [`PosRef`] 口径（`VR[1:名]` 只留数字）；裸形/非 VR 操作数不猜 ⇒ 留
    /// [`MotionStmt::rest`]。**产线语料 0 命中（synthetic only）**。
    VOffset(u32),
    /// `PSPD1`（process speed 沿示教路径缩放；100=无选项）——`PSPD`+整数，
    /// **不设裁剪**。词根 `PSPDXXX`（xxx=值占位，同 `CRy`/`CTVi` 口径）。
    /// **产线语料 0 命中（synthetic only）**。
    Pspd(u16),
    /// `DB <距离>mm,<动作>`（Distance Before）——多 token 语法（`CALL <标签>`
    /// 跨 token；动作括号内可含空格），见 [`DbSpec`]。**真实产线拼写**
    /// 226 行 / 56 文件实测；尾随旗标（`PTH`/`RTCP`/`SE`）不进本体、照常独立
    /// typed。未知动作形整段留 [`MotionStmt::rest`]。
    Db(DbSpec),
    /// `BACKUP=OPEN|CLOSE` / `:BACKUP[B=…,ANTIC=…]`——词表形（产线语料
    /// 0 命中，synthetic only），见 [`BackupSpec`]。
    Backup(BackupSpec),
}

/// 运动语句中的位置引用：`P[n]` / `P[n:注释]` / `PR[n]` / `PR[n:注释]`。
/// 注释不参与比较（TP 往返会丢注释），只比 `reg` + `index`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PosRef {
    /// true = 位置寄存器 `PR`。
    pub reg: bool,
    pub index: u32,
}

/// 运动语句的结构化字段（类型/位置引用/速度/终止/已拆 motion-option；尾段原文保留）。
#[derive(Debug, Clone, PartialEq)]
pub struct MotionStmt {
    pub motion: MotionType,
    /// 目标位置引用（圆弧/弧焊有第 2 引用）。
    pub pos_refs: Vec<PosRef>,
    pub speed: Speed,
    pub termination: Termination,
    /// 尾段里已结构化的 motion-option（按出现顺序；见 [`MotionOption`]）。
    pub options: Vec<MotionOption>,
    /// 未拆字段的原文尾段残段（未识别选项/`;` 等，含前导空格）。round-trip
    /// 走 [`LsFile::raw`] 字节，这里只做残段可见性，不是回写源。
    pub rest: String,
}

/// 语句种类。
#[derive(Debug, Clone, PartialEq)]
pub enum StatementKind {
    Motion(MotionStmt),
    /// `:` 后为注释文本。
    Comment(String),
    /// 其他语句（UTOOL_NUM/R[]/CALL/逻辑…），原文带过。
    Other,
}

/// `/MN` 段中的一个语句（含原始行文本）。
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub raw: String,
    pub kind: StatementKind,
}

/// `/POS` 段中的一个位置记录（GP1 块字段 + 原文块）。
#[derive(Debug, Clone, PartialEq)]
pub struct PosRecord {
    pub raw: String,
    pub index: u32,
    /// `P[n:"注释"]` 的注释（TP 反编译形态携带）。
    pub comment: Option<String>,
    pub uf: u32,
    pub ut: u32,
    pub config: String,
    /// X Y Z W P R。关节表示形态为 `None`。
    pub xyzwpr: Option<[f64; 6]>,
    /// 关节表示形态的 J1–J6（度）。
    pub joints: Option<[f64; 6]>,
    /// 外部轴 E1（mm）。
    pub e1: Option<f64>,
}

/// 解析后的 `.ls` 文件。`raw` 是**原始字节**（GBK/UTF-8 通吃）；
/// `to_bytes()` 原样回写（逐字节 round-trip）。字段解析用 lossy 解码——
/// 语句字段全是 ASCII，注释乱码不影响。
#[derive(Debug, Clone, PartialEq)]
pub struct LsFile {
    pub raw: Vec<u8>,
    pub program_name: String,
    pub statements: Vec<Statement>,
    pub positions: Vec<PosRecord>,
    /// `/POS` 段中出现的位置块总数（含解析失败的）——seen != parsed 即有静默丢失。
    pub pos_blocks_seen: usize,
}

impl std::fmt::Display for LsFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.raw))
    }
}

fn parse_speed(s: &str) -> Speed {
    let t = s.trim();
    if let Some(v) = t.strip_suffix('%')
        && let Ok(v) = v.parse()
    {
        return Speed::Percent(v);
    }
    if let Some(v) = t.strip_suffix("mm/sec")
        && let Ok(v) = v.parse()
    {
        return Speed::MmPerSec(v);
    }
    if let Some(v) = t.strip_suffix("deg/sec")
        && let Ok(v) = v.parse()
    {
        return Speed::DegPerSec(v);
    }
    if let Some(v) = t.strip_suffix("sec")
        && let Ok(v) = v.parse()
    {
        return Speed::Sec(v);
    }
    Speed::Other(t.to_string())
}

fn parse_termination(s: &str) -> Termination {
    let t = s.trim();
    if t.eq_ignore_ascii_case("FINE") {
        return Termination::Fine;
    }
    if let Some(v) = t.strip_prefix("CNT").or_else(|| t.strip_prefix("cnt"))
        && let Ok(v) = v.trim().parse::<u8>()
    {
        return Termination::Cnt(v);
    }
    Termination::Other(t.to_string())
}

/// 解析一个位置引用（引号感知，注释内可含空格/方括号），返回 (引用, 剩余)。
/// token end: whitespace inside brackets/parens/quotes does not split the token
/// (e.g. `R[306:Master Comm]mm/sec` is one token; `DO[882:OFF:open
/// applicator1]=OFF` is one token; `A_LAS_CONT(1,1)` labels keep their parens).
/// 括号深度单计数器（`[`/`(` 同计，`]`/`)` 同减，saturating 防失衡闭合）。
fn token_end(s: &str) -> usize {
    let mut depth = 0usize;
    let mut in_q: Option<u8> = None;
    for (i, &c) in s.as_bytes().iter().enumerate() {
        match in_q {
            Some(q) => {
                if c == q {
                    in_q = None;
                }
            }
            None => match c {
                b'"' | b'\'' => in_q = Some(c),
                b'[' | b'(' => depth += 1,
                b']' | b')' => depth = depth.saturating_sub(1),
                b' ' | b'\t' if depth == 0 => return i,
                _ => {}
            },
        }
    }
    s.len()
}

/// 首个**顶层**逗号切分（括号/圆括号/引号内的逗号不切）：`Skip,LBL[3],PR[5]=LPOS`
/// 在 `Skip` 后切（后续逗号归 arg，由消费方自拆）；`:BACKUP[B=CLOSE,ANTIC=20]`
/// 的逗号在括号内 ⇒ 不切、整 token 一件。无顶层逗号 = `None`。
fn split_top_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut in_q: Option<u8> = None;
    for (i, &c) in s.as_bytes().iter().enumerate() {
        match in_q {
            Some(q) => {
                if c == q {
                    in_q = None;
                }
            }
            None => match c {
                b'"' | b'\'' => in_q = Some(c),
                b'[' | b'(' => depth += 1,
                b']' | b')' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => return Some((&s[..i], &s[i + 1..])),
                _ => {}
            },
        }
    }
    None
}

fn parse_pos_ref(s: &str) -> Option<(PosRef, &str)> {
    let (reg, s2) = if let Some(r) = s.strip_prefix("PR[") {
        (true, r)
    } else {
        let r = s.strip_prefix("P[")?;
        (false, r)
    };
    let bytes = s2.as_bytes();
    let mut in_q: Option<u8> = None;
    let mut end = None;
    for (i, &c) in bytes.iter().enumerate() {
        match in_q {
            Some(q) => {
                if c == q {
                    in_q = None;
                }
            }
            None => {
                if c == b'"' || c == b'\'' {
                    in_q = Some(c);
                } else if c == b']' {
                    end = Some(i);
                    break;
                }
            }
        }
    }
    let end = end?;
    let inner = &s2[..end];
    // 模板占位形态 `P[...]` / `PR[...]`（MI 模板语料，索引未赋值）：
    // 对拍口径等价 tpLs 渲染的 `P[0]`/`PR[0]`（0 = 未赋值哨兵，控制器侧
    // 寄存器下标从 1 起，不会与真实索引混淆）。
    if inner.starts_with("...") {
        return Some((PosRef { reg, index: 0 }, &s2[end + 1..]));
    }
    let idx_len = inner
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(inner.len());
    if idx_len == 0 {
        return None;
    }
    let index: u32 = inner[..idx_len].parse().ok()?;
    Some((PosRef { reg, index }, &s2[end + 1..]))
}

/// 大小写不敏感的前缀剥离（词表词根如 `Tool_Offset` 在真实语料里混大小写）。
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// `PR[n]` / `LR[n]` / `R[n]`（点名 `PR[2:Home]` 只留数字下标；其余内文不猜）。
fn parse_reg_ref(s: &str) -> Option<RegRef> {
    let (kind, rest) = if let Some(r) = strip_prefix_ci(s, "PR[") {
        (0u8, r)
    } else if let Some(r) = strip_prefix_ci(s, "LR[") {
        (1u8, r)
    } else {
        let r = strip_prefix_ci(s, "R[")?;
        (2u8, r)
    };
    let close = rest.find(']')?;
    if !rest[close + 1..].is_empty() {
        return None;
    }
    let inner = &rest[..close];
    let idx_len = inner
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(inner.len());
    if idx_len == 0 {
        return None;
    }
    let name = &inner[idx_len..];
    if !name.is_empty() && !name.starts_with(':') {
        return None;
    }
    let n: u32 = inner[..idx_len].parse().ok()?;
    Some(match kind {
        0 => RegRef::Pr(n),
        1 => RegRef::Lr(n),
        _ => RegRef::R(n),
    })
}

/// `Tool_Offset`/`Offset` 的操作数：裸形（用 CONDITION 设定的 PR）或 `,寄存器`。
/// 未识别形态返回 `None` ⇒ 整个 token 留在 `rest`，不半拆。
fn parse_opt_reg(arg: Option<&str>) -> Option<Option<RegRef>> {
    match arg {
        None => Some(None),
        Some(a) => parse_reg_ref(a.trim()).map(Some),
    }
}

/// `Skip,LBL[n]` / `Skip,LBL[n],PR[m]=LPOS|JPOS`（quick-skip）。
fn parse_skip(arg: &str) -> Option<MotionOption> {
    let rest = strip_prefix_ci(arg.trim(), "LBL[")?;
    let close = rest.find(']')?;
    let inner = &rest[..close];
    if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let lbl: u32 = inner.parse().ok()?;
    let tail = rest[close + 1..].trim_start();
    let store = if tail.is_empty() {
        None
    } else {
        let t = tail.strip_prefix(',')?;
        // 存点形态 `PR[21:Tip wear down]=JPOS`：点名可含 `=`，从最后一个 `=` 拆
        let (pr_s, kind_s) = t.rsplit_once('=')?;
        let pr = match parse_reg_ref(pr_s.trim())? {
            RegRef::Pr(n) => n,
            _ => return None,
        };
        let kind = if kind_s.trim().eq_ignore_ascii_case("LPOS") {
            SkipStoreKind::LPos
        } else if kind_s.trim().eq_ignore_ascii_case("JPOS") {
            SkipStoreKind::JPos
        } else {
            return None;
        };
        Some(SkipStore { pr, kind })
    };
    Some(MotionOption::Skip(SkipSpec { lbl, store }))
}

/// `NAME[n]` 形操作数（纯数字方括号内文）：空/非数字内文 ⇒ `None`
/// （调用方整 token 留 `rest`，不半拆）。
fn parse_bracket_u32(head: &str, prefix: &str) -> Option<u32> {
    let inner = strip_prefix_ci(head, prefix)?.strip_suffix(']')?;
    if inner.is_empty() || !inner.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    inner.parse::<u32>().ok()
}

/// `VR[n]` / `VR[n:名]`（[`MotionOption::VOffset`] 的视觉寄存器操作数；
/// 点名同 [`PosRef`] 口径：只留数字下标）。
fn parse_vr_ref(s: &str) -> Option<u32> {
    let rest = strip_prefix_ci(s, "VR[")?;
    let close = rest.find(']')?;
    if !rest[close + 1..].is_empty() {
        return None;
    }
    let inner = &rest[..close];
    let idx_len = inner
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(inner.len());
    if idx_len == 0 {
        return None;
    }
    let name = &inner[idx_len..];
    if !name.is_empty() && !name.starts_with(':') {
        return None;
    }
    inner[..idx_len].parse::<u32>().ok()
}

/// 有符号整数操作数（`50` / `0` / `-50`，[`MotionOption::Ctv`] 用）；
/// 其余形态（空/小数/`+`/字母尾巴）⇒ `None`，不猜。
fn parse_opt_i16(v: &str) -> Option<i16> {
    let (neg, digits) = match v.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, v),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i16 = digits.parse().ok()?;
    Some(if neg { -n } else { n })
}

/// 有符号 64 位整数操作数（[`DbAction::Go`] 的值用；形状口径同
/// [`parse_opt_i16`]，不裁剪）。
fn parse_opt_i64(v: &str) -> Option<i64> {
    let (neg, digits) = match v.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, v),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    Some(if neg { -n } else { n })
}

/// 尾段 token → typed motion-option。认不出返回 `None`（原文留 `rest`）。
/// 逗号只在**顶层**切（[`split_top_comma`]）：`Skip,LBL[3],…` 在 `Skip` 后切，
/// `:BACKUP[B=CLOSE,ANTIC=20]` 括号内逗号不切。
fn parse_motion_option(tok: &str) -> Option<MotionOption> {
    let (head, arg) = match split_top_comma(tok) {
        Some((h, a)) => (h, Some(a)),
        None => (tok, None),
    };
    if head.eq_ignore_ascii_case("TOOL_OFFSET") {
        return Some(MotionOption::ToolOffset(parse_opt_reg(arg)?));
    }
    if head.eq_ignore_ascii_case("OFFSET") {
        return Some(MotionOption::Offset(parse_opt_reg(arg)?));
    }
    if arg.is_none() && head.eq_ignore_ascii_case("INC") {
        return Some(MotionOption::Inc);
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "ACC")
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u16>()
    {
        return Some(MotionOption::Acc(n));
    }
    if head.eq_ignore_ascii_case("SKIP") {
        return parse_skip(arg?);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("COORD") {
        return Some(MotionOption::Coord);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("WJNT") {
        return Some(MotionOption::Wjnt);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("BREAK") {
        return Some(MotionOption::Break);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("RTCP") {
        return Some(MotionOption::Rtcp);
    }
    // `PTH` 裸旗标（词表例 + 产线拼写一致）；带操作数形态（`PTH,FOO`）无
    // 证据 ⇒ 整 token 留 `rest`（见负例测试）。
    if arg.is_none() && head.eq_ignore_ascii_case("PTH") {
        return Some(MotionOption::Pth);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("SE") {
        return Some(MotionOption::Search(SearchOpt::End));
    }
    if arg.is_none()
        && let Some(inner) = strip_prefix_ci(head, "SS[")
        && let Some(inner) = inner.strip_suffix(']')
    {
        // `SS[21]` 真实产线 schedule 号；`SS[...]` tpLs 渲染哨兵；其余内文
        // （`SS[]`/`SS[SD=1,...]`）不猜 ⇒ 整 token 留 `rest`。
        if inner == "..." {
            return Some(MotionOption::Search(SearchOpt::Unrendered));
        }
        if !inner.is_empty()
            && inner.bytes().all(|b| b.is_ascii_digit())
            && let Ok(n) = inner.parse::<u32>()
        {
            return Some(MotionOption::Search(SearchOpt::Start(n)));
        }
        return None;
    }
    // ---- T-04 batch 4（全部产线语料 0 命中，synthetic only）----
    if arg.is_none() && head.eq_ignore_ascii_case("MROT") {
        return Some(MotionOption::Mrot);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("FPLIN") {
        return Some(MotionOption::Fplin);
    }
    if arg.is_none() && head.eq_ignore_ascii_case("ORNT_BASE") {
        return Some(MotionOption::OrntBase);
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "SOFTFLOAT[")
    {
        return Some(MotionOption::SoftFloat(n));
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "INPOS[")
    {
        return Some(MotionOption::Inpos(n));
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "PR_STRT[")
    {
        return Some(MotionOption::PrStrt(n));
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "PR_END[")
    {
        return Some(MotionOption::PrEnd(n));
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "PR_SYNC[")
    {
        return Some(MotionOption::PrSync(n));
    }
    if arg.is_none()
        && let Some(n) = parse_bracket_u32(head, "WV[")
    {
        return Some(MotionOption::Wv(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "CTV")
        && let Some(n) = parse_opt_i16(v)
    {
        // 词根 CTVI 与 CTV 共用存储拼写 `CTV<n>`（CTVI 词表例即 `CTV100`）；
        // 字面 `CTVI50` 无证据 ⇒ 会落到 rest（见负例测试）。
        return Some(MotionOption::Ctv(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "IND.EV")
        && let Some(v) = v.strip_suffix('%')
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u16>()
    {
        return Some(MotionOption::IndEv(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "EV")
        && let Some(v) = v.strip_suffix('%')
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u16>()
    {
        return Some(MotionOption::Ev(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "RT_LD")
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u32>()
    {
        return Some(MotionOption::RtLd(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "AP_LD")
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u32>()
    {
        return Some(MotionOption::ApLd(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "PSPD")
        && !v.is_empty()
        && v.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = v.parse::<u16>()
    {
        return Some(MotionOption::Pspd(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "SPTCH_OFS=")
        && let Some(RegRef::R(n)) = parse_reg_ref(v.trim())
    {
        return Some(MotionOption::SptchOfs(n));
    }
    if arg.is_none()
        && let Some(v) = strip_prefix_ci(head, "SPTCH_RSD=")
        && let Some(RegRef::R(n)) = parse_reg_ref(v.trim())
    {
        return Some(MotionOption::SptchRsd(n));
    }
    if head.eq_ignore_ascii_case("VOFFSET") {
        return Some(MotionOption::VOffset(parse_vr_ref(arg?.trim())?));
    }
    // `BACKUP=OPEN|CLOSE` / `:BACKUP[B=…,ANTIC=…]`（词表形；synthetic only）。
    // 带顶层逗号多余操作数（arg 非空）不猜 ⇒ 整 token 留 rest。
    if arg.is_none()
        && let Some(o) = parse_backup(tok)
    {
        return Some(o);
    }
    None
}

/// `BACKUP=<状态>`（= 形）与 `:BACKUP[B=<状态>,ANTIC=<m>]`（方括号形，前导 `:`
/// 是 motion-modify 标记，两种拼写同 typed）。字段序固定：`B=` 必须在前、
/// 可选 `ANTIC=` 在后；其余形态（裸 `BACKUP`、`B=` 缺失、多字段、未知值）
/// ⇒ `None`（调用方整 token 留 `rest`，不半拆）。
fn parse_backup(tok: &str) -> Option<MotionOption> {
    let t = tok.strip_prefix(':').unwrap_or(tok);
    if let Some(v) = strip_prefix_ci(t, "BACKUP=") {
        return Some(MotionOption::Backup(BackupSpec {
            state: parse_backup_state(v)?,
            antic: None,
        }));
    }
    let inner = strip_prefix_ci(t, "BACKUP[")?.strip_suffix(']')?;
    let mut fields = inner.split(',');
    let b = fields.next()?;
    let state = parse_backup_state(strip_prefix_ci(b.trim(), "B=")?)?;
    let antic = match fields.next() {
        None => None,
        Some(a) => {
            let v = strip_prefix_ci(a.trim(), "ANTIC=")?;
            if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(v.parse().ok()?)
        }
    };
    if fields.next().is_some() {
        return None;
    }
    Some(MotionOption::Backup(BackupSpec { state, antic }))
}

/// 备胎状态词（词表值域 `OPEN`/`CLOSE`，大小写不敏感收）。
fn parse_backup_state(v: &str) -> Option<BackupState> {
    if v.eq_ignore_ascii_case("OPEN") {
        Some(BackupState::Open)
    } else if v.eq_ignore_ascii_case("CLOSE") {
        Some(BackupState::Close)
    } else {
        None
    }
}

/// 拆运动语句尾段：能结构化的进 [`MotionOption`]，其余（未识别选项/`;` 等）
/// 连原文带前导空白留在 `rest`。不重排、不改写未识别 token。
/// `DB` 是多 token 语法（[`parse_db`]）：尝试失败时 DB 构造**整段**（头 +
/// operand，含 token 间原文空白）留 `rest`，不半拆。
fn parse_tail(tail: &str) -> (Vec<MotionOption>, String) {
    let mut options = Vec::new();
    let mut rest = String::new();
    let spans = tail_token_spans(tail);
    let mut i = 0usize;
    while i < spans.len() {
        let (ws_start, tok_start, tok_end) = spans[i];
        let tok = &tail[tok_start..tok_end];
        if tok.eq_ignore_ascii_case("DB") {
            match parse_db(&spans, tail, i) {
                DbParse::Typed(opt, consumed) => {
                    options.push(opt);
                    i += consumed;
                    continue;
                }
                DbParse::Reject(consumed) => {
                    let last = spans[i + consumed - 1].2;
                    rest.push_str(&tail[ws_start..last]);
                    i += consumed;
                    continue;
                }
                // operand 头不命中 = 不是 DB 构造 ⇒ `DB` 头当普通未识别 token。
                DbParse::NotDb => {}
            }
        }
        match parse_motion_option(tok) {
            Some(o) => options.push(o),
            None => rest.push_str(&tail[ws_start..tok_end]),
        }
        i += 1;
    }
    (options, rest)
}

/// 尾段 token 的 (前导空白起点, token 起点, token 终点) 流（原 token 序；
/// [`token_end`] 同款切分，括号/圆括号/引号内空白不切）。
fn tail_token_spans(tail: &str) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let b = tail.as_bytes();
    let mut i = 0usize;
    while i < tail.len() {
        let ws_start = i;
        while i < tail.len() && (b[i] == b' ' || b[i] == b'\t') {
            i += 1;
        }
        if i >= tail.len() {
            break;
        }
        let end = i + token_end(&tail[i..]);
        out.push((ws_start, i, end));
        i = end;
    }
    out
}

/// [`parse_db`] 的裁决：typed 成功 / DB 构造失败（前 n 个 token 整段留 rest）/
/// 根本不是 DB 构造（只有 `DB` 头 token 落 rest）。
enum DbParse {
    Typed(MotionOption, usize),
    Reject(usize),
    NotDb,
}

/// `DB` 多 token 解析（从 token 流位置 `i` 的 `DB` 头起）：operand = 紧跟的
/// `<距离>mm,<动作>` token（[`split_db_operand`]），`CALL <标签>` 再吞一个
/// 标签 token。失败裁决见 [`DbParse`]——未知动作形整段留 `rest`，不半拆。
fn parse_db(spans: &[(usize, usize, usize)], tail: &str, i: usize) -> DbParse {
    let Some(&(_, op_start, op_end)) = spans.get(i + 1) else {
        return DbParse::NotDb;
    };
    let operand = &tail[op_start..op_end];
    let Some((num, action)) = split_db_operand(operand) else {
        return DbParse::NotDb;
    };
    // 形状已验（纯数字/单点），f32 解析不裁剪不猜上下界。
    let Ok(distance_mm) = num.parse::<f32>() else {
        return DbParse::Reject(2);
    };
    let mk = |a: DbAction| {
        DbParse::Typed(
            MotionOption::Db(DbSpec {
                distance_mm,
                action: a,
            }),
            2,
        )
    };
    if action.eq_ignore_ascii_case("CALL") {
        return match spans.get(i + 2) {
            Some(&(_, ls, le)) if is_call_label(&tail[ls..le]) => DbParse::Typed(
                MotionOption::Db(DbSpec {
                    distance_mm,
                    action: DbAction::Call(tail[ls..le].to_string()),
                }),
                3,
            ),
            // 缺标签/标签异形：DB 头 + operand 整段留 rest，标签 token 不吞
            // （它可能自己是别的选项，交回常规路径）。
            _ => DbParse::Reject(2),
        };
    }
    if let Some((index, comment, value)) = split_db_io(action, "DO") {
        if value.eq_ignore_ascii_case("ON") {
            return mk(DbAction::Do {
                index,
                comment: comment.to_string(),
                value: DbIoState::On,
            });
        }
        if value.eq_ignore_ascii_case("OFF") {
            return mk(DbAction::Do {
                index,
                comment: comment.to_string(),
                value: DbIoState::Off,
            });
        }
        return DbParse::Reject(2);
    }
    if let Some((index, comment, value)) = split_db_io(action, "GO") {
        if let Some(v) = parse_opt_i64(value) {
            return mk(DbAction::Go {
                index,
                comment: comment.to_string(),
                value: v,
            });
        }
        return DbParse::Reject(2);
    }
    DbParse::Reject(2)
}

/// DB operand 切分：首个**顶层**逗号（[`split_top_comma`]）切出 `<距离>mm` 与
/// `<动作>`。单位**只认小写 `mm`**（语料 452/452 全小写；大写不猜）；距离形 =
/// 纯数字/小数点（至多一个点、至少一位数字，同产线 `10.0` / `.5` 前导点拼写）；
/// 动作非空。任一不满足 ⇒ `None`（不构成 DB 构造）。
fn split_db_operand(tok: &str) -> Option<(&str, &str)> {
    let (num_mm, action) = split_top_comma(tok)?;
    let num = num_mm.strip_suffix("mm")?;
    if num.is_empty()
        || !num.bytes().any(|b| b.is_ascii_digit())
        || !num.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || num.matches('.').count() > 1
    {
        return None;
    }
    if action.is_empty() {
        return None;
    }
    Some((num, action))
}

/// `DO[<下标>:<注释>]=<值>` / `GO[<下标>:<注释>]=<值>` 的括号体切分（`kw` =
/// `DO`/`GO`）：首冒号切下标与注释（注释不透明，可含 `:`/空格——
/// `882:OFF:open applicator1` 的注释是 `OFF:open applicator1`）；`]` 后必须
/// `=` 值。异形（空下标/非数字/空注释/无 `]=`）⇒ `None`。
fn split_db_io<'a>(action: &'a str, kw: &str) -> Option<(u32, &'a str, &'a str)> {
    let inner = strip_prefix_ci(action, kw)?.strip_prefix('[')?;
    let (inner, value) = inner.rsplit_once("]=")?;
    let (idx_s, comment) = inner.split_once(':')?;
    if idx_s.is_empty() || !idx_s.bytes().all(|b| b.is_ascii_digit()) || comment.is_empty() {
        return None;
    }
    Some((idx_s.parse().ok()?, comment, value))
}

/// `CALL` 标签形状（产线实测 `LASER_HOLD` / `LASTER_START(1)` / `A_LAS_CONT(1,1)`）：
/// `NAME` 或 `NAME(数字[,数字…])`；空/数字开头/括号内非数字逗号形 ⇒ `false`。
fn is_call_label(s: &str) -> bool {
    let (name, args) = match s.find('(') {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    if name.is_empty()
        || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return false;
    }
    match args {
        None => true,
        Some(a) => match a.strip_suffix(')') {
            Some(inner) => {
                !inner.is_empty()
                    && inner
                        .split(',')
                        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            }
            None => false,
        },
    }
}

/// 解析运动语句内容（`:` 之后的部分），失败返回 `None`。
/// 形态：`J|L|C|A <posref>+ <speed> <term> <tail>`，posref 支持 P/PR 带注释变体。
fn parse_motion(body: &str) -> Option<MotionStmt> {
    let (motion, pos_refs, speed, termination, tail) = split_motion_head(body)?;
    let (options, rest) = parse_tail(tail);
    Some(MotionStmt {
        motion,
        pos_refs,
        speed,
        termination,
        options,
        rest,
    })
}

/// 运动语句的头段切分：类型/位置引用/速度/终止 + **原 token 序的尾段原文**
/// （终止 token 之后的切片，含 `;`）。[`parse_motion`] 与 [`motion_tail`]
/// 共用这一条切分路径——尾段只此一处切，杜绝两套走法漂移。
fn split_motion_head(body: &str) -> Option<(MotionType, Vec<PosRef>, Speed, Termination, &str)> {
    let body = body.trim_start();
    let (motion, after_type) = if let Some(r) = body.strip_prefix("J ") {
        (MotionType::Joint, r)
    } else if let Some(r) = body.strip_prefix("L ") {
        (MotionType::Linear, r)
    } else if let Some(r) = body.strip_prefix("C ") {
        (MotionType::Circle, r)
    } else {
        let r = body.strip_prefix("A ")?;
        (MotionType::Arc, r)
    };
    let mut pos_refs = Vec::new();
    let mut rest = after_type.trim_start();
    while let Some((r, after)) = parse_pos_ref(rest) {
        pos_refs.push(r);
        rest = after.trim_start();
    }
    if pos_refs.is_empty() {
        return None;
    }
    let sp_end = token_end(rest);
    let speed = parse_speed(&rest[..sp_end]);
    rest = rest[sp_end..].trim_start();
    let tm_end = token_end(rest);
    let termination = parse_termination(&rest[..tm_end]);
    Some((motion, pos_refs, speed, termination, &rest[tm_end..]))
}

fn parse_statement(raw: &str) -> Statement {
    let head = strip_line_no(raw);
    // 语句冒号 `: ...`
    let is_stmt_line = head.starts_with(':');
    let body = stmt_body(raw);
    let kind = if body.is_empty() || body == ";" {
        StatementKind::Comment(String::new())
    } else if let Some(m) = parse_motion(body) {
        StatementKind::Motion(m)
    } else if is_stmt_line && !body.starts_with(|c: char| c.is_ascii_uppercase()) {
        StatementKind::Comment(body.to_string())
    } else {
        StatementKind::Other
    };
    Statement {
        raw: raw.to_string(),
        kind,
    }
}

/// 去行号前缀（导出形态 `3: : J ...`；前缀须全数字），返回 `:` 及其后的原文。
fn strip_line_no(raw: &str) -> &str {
    let mut body = raw.trim_start();
    if let Some(i) = body.find(':') {
        let prefix = &body[..i];
        if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) {
            body = body[i + 1..].trim_start();
        }
    }
    body
}

/// 语句原文行 → 语句体（再剥语句冒号，两端 trim）。[`parse_statement`] 与
/// [`motion_tail`] 共用，保证两条路径拿到同一段体。
fn stmt_body(raw: &str) -> &str {
    let body = strip_line_no(raw);
    body.strip_prefix(':').unwrap_or(body).trim()
}

/// 语句原文行 → 运动尾段的**原 token 序**切片（终止 token 之后，含 `;`；
/// 非运动语句 = `None`）。吞 DB 尾巴签名专用：`options`/`rest` 拆分会丢
/// 交错顺序，只有原序才能钉住「`DB` 紧跟 `<距离>mm,`」的尾巴头
/// （见 [`options_swallow_db_tail`]）。
fn motion_tail(raw_line: &str) -> Option<&str> {
    let (_, _, _, _, tail) = split_motion_head(stmt_body(raw_line))?;
    Some(tail)
}

/// 解析带单位后缀的数值（`2414.108  mm` / `-171.348 deg`），取前导数值。
fn parse_leading_f64(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.parse().ok()
}

/// 解析一个 `P[n]{ ... };` 位置块（取 GP1 块字段）。
fn parse_pos_block(raw: &str) -> Option<PosRecord> {
    // 字段提取只在 {} 花括号体内做——头部注释可含 "UF"/"X =" 等字样，会毒化字段查找
    let brace = raw.find('{')?;
    let body = &raw[brace..raw.rfind('}')? + 1];
    // 空体位置记录（P[n] 花括号体为空，2026-12-05 G3.4 横扫：RG 语料 99 文件 153 块）
    // = 未示教/占位记录：计入 positions、字段全 None（与 tpLs 占位同形），
    // **不走**「seen≠parsed 静默丢失」防护——那条防护只留给「有字段却解析不出」的真缺口。
    // 非空体又没有 GP1/UF/CONFIG 的块仍是坏块（见 parses_unit_suffixed 测试的 BROKEN 块）。
    let body_inner_empty = body
        .trim_start_matches('{')
        .trim_end_matches('}')
        .trim()
        .is_empty();
    if !body_inner_empty
        && !(body.contains("GP1") || body.contains("UF") || body.contains("CONFIG"))
    {
        return None; // 坏块交给 seen!=parsed 防护报警
    }
    let head = raw.trim_start();
    let rest = head.strip_prefix('P')?;
    let rest = rest.strip_prefix('[')?;
    let close = rest.find(']')?;
    let idx_part = &rest[..close];
    let (idx_str, comment) = match idx_part.find(':') {
        Some(i) => (
            &idx_part[..i],
            quoted_double(&idx_part[i..]).filter(|s| !s.is_empty()),
        ),
        None => (idx_part, None),
    };
    let index: u32 = idx_str.trim().parse().ok()?;
    if body_inner_empty {
        return Some(PosRecord {
            raw: raw.to_string(),
            index,
            comment,
            uf: 0,
            ut: 0,
            config: String::new(),
            xyzwpr: None,
            joints: None,
            e1: None,
        });
    }
    let uf = field_after(body, "UF")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let ut = field_after(body, "UT")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let config = body
        .find("CONFIG")
        .and_then(|at| quoted(&body[at..]))
        .unwrap_or_default();
    let mut xyzwpr = [0.0; 6];
    let mut has_xyz = true;
    for (i, key) in ["X", "Y", "Z", "W", "P", "R"].iter().enumerate() {
        match field_after(body, key).and_then(parse_leading_f64) {
            Some(v) => xyzwpr[i] = v,
            None => has_xyz = false,
        }
    }
    let mut joints = [0.0; 6];
    let mut has_joints = true;
    for (i, key) in ["J1", "J2", "J3", "J4", "J5", "J6"].iter().enumerate() {
        match field_after(body, key).and_then(parse_leading_f64) {
            Some(v) => joints[i] = v,
            None => has_joints = false,
        }
    }
    let e1 = field_after(body, "E1").and_then(parse_leading_f64);
    Some(PosRecord {
        raw: raw.to_string(),
        index,
        comment,
        uf,
        ut,
        config,
        xyzwpr: if has_xyz { Some(xyzwpr) } else { None },
        joints: if has_joints { Some(joints) } else { None },
        e1,
    })
}

/// 取 `label`（含分隔符）之后、下一个逗号/换行之前的片段。
fn field_after<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let mut search_from = 0;
    while let Some(i) = text[search_from..].find(label) {
        let at = search_from + i + label.len();
        let before_ok = search_from + i == 0
            || !text[..search_from + i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok {
            // tolerate "UF : 0" / "UF: 0" / "J1= 1.0" spacing variants
            let rest = text[at..].trim_start();
            let rest = rest
                .strip_prefix(':')
                .or_else(|| rest.strip_prefix('='))
                .unwrap_or(rest)
                .trim_start();
            let end = rest.find([',', '\n']).unwrap_or(rest.len());
            let frag = rest[..end].trim();
            if !frag.is_empty() {
                return Some(frag);
            }
        }
        search_from = at;
    }
    None
}

fn quoted(s: &str) -> Option<String> {
    let start = s.find('\'')? + 1;
    let end = s[start..].find('\'')? + start;
    Some(s[start..end].to_string())
}

/// 双引号串提取（`P[n:"注释"]` 的注释）。
fn quoted_double(s: &str) -> Option<String> {
    let start = s.find('"')? + 1;
    let end = s[start..].find('"')? + start;
    Some(s[start..end].to_string())
}

impl LsFile {
    /// 解析 `.ls` 原始字节（GBK/UTF-8 通吃）。
    pub fn parse_bytes(raw: &[u8]) -> Result<Self, crate::ParseError> {
        let text = String::from_utf8_lossy(raw);
        let text = text.as_ref();
        let mut out = Self::parse(text)?;
        out.raw = raw.to_vec();
        Ok(out)
    }

    /// 解析 `.ls` 文本（测试便利入口）。
    pub fn parse(text: &str) -> Result<Self, crate::ParseError> {
        // UTF-8 BOM 是编码工件、不是程序形态：只在认头时跳过行首 BOM；
        // `raw` 往返仍保留原始字节（W2 良性怪异口径：BOM 不丢不加）。
        let text_body = text.strip_prefix('\u{feff}').unwrap_or(text);
        let first = text_body.trim_start();
        if !first.starts_with("/PROG") {
            return Err(crate::ParseError::NotLsProgram);
        }
        let program_name = first
            .lines()
            .next()
            .map(|l| {
                l.trim()
                    .strip_prefix("/PROG")
                    .unwrap_or("")
                    .trim()
                    .to_string()
            })
            .unwrap_or_default();
        let mut statements = Vec::new();
        let mut positions = Vec::new();
        let mut pos_blocks_seen = 0usize;
        let mut section = "";
        let mut pos_buf: Option<String> = None;
        for line in text.lines() {
            let t = line.trim_start();
            if t.starts_with("/MN") {
                section = "mn";
                continue;
            }
            if t.starts_with("/POS") {
                section = "pos";
                continue;
            }
            if t.starts_with("/END") {
                break;
            }
            match section {
                "mn" => {
                    if t.trim().is_empty() {
                        continue;
                    }
                    statements.push(parse_statement(line));
                }
                "pos" => {
                    if t.trim().is_empty() {
                        continue;
                    }
                    if let Some(buf) = pos_buf.as_mut() {
                        buf.push_str(line);
                        buf.push('\n');
                        if t.contains('}') {
                            let raw = buf.clone();
                            pos_blocks_seen += 1;
                            if let Some(rec) = parse_pos_block(&raw) {
                                positions.push(rec);
                            }
                            pos_buf = None;
                        }
                    } else if t.starts_with('P') && t.contains('{') {
                        let mut buf = String::new();
                        buf.push_str(line);
                        buf.push('\n');
                        if t.contains('}') {
                            pos_blocks_seen += 1;
                            if let Some(rec) = parse_pos_block(&buf) {
                                positions.push(rec);
                            }
                        } else {
                            pos_buf = Some(buf);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(LsFile {
            raw: text.as_bytes().to_vec(),
            program_name,
            statements,
            positions,
            pos_blocks_seen,
        })
    }

    /// 原样回写（逐字节 round-trip）。
    pub fn to_bytes(&self) -> &[u8] {
        &self.raw
    }
}

/// 位置记录字段对拍（a=裁判侧，b=被检侧），ls 侧与 tp 侧共用口径。
pub fn crosscheck_positions(a: &[PosRecord], b: &[PosRecord]) -> Vec<String> {
    let mut out = Vec::new();
    let mut bmap: std::collections::BTreeMap<u32, &PosRecord> =
        b.iter().map(|p| (p.index, p)).collect();
    for pa in a {
        match bmap.remove(&pa.index) {
            None => out.push(format!("pos[{}] missing in b", pa.index)),
            Some(pb) => {
                let a_ph = pa.xyzwpr.is_none() && pa.joints.is_none() && pa.config.is_empty();
                let b_ph = pb.xyzwpr.is_none() && pb.joints.is_none() && pb.config.is_empty();
                if b_ph && !a_ph {
                    // tpLs 对关节/扩展形态不展开（已知局限），单列 deferred 不算字段失配
                    out.push(format!(
                        "deferred pos[{}] joint/extended form (tpLs placeholder)",
                        pa.index
                    ));
                    continue;
                }
                if pa.uf != pb.uf || pa.ut != pb.ut {
                    out.push(format!(
                        "pos[{}] uf/ut {}:{} vs {}:{}",
                        pa.index, pa.uf, pa.ut, pb.uf, pb.ut
                    ));
                }
                // 跨形态对（一侧关节形、另一侧直角形，含 config 打印差异）：
                // 数值不可比（关节↔直角换算属 FK，P3 内核范围），单列 deferred
                // 不算字段失配；uf/ut 与 E1 仍照常对账（两形态同渲染）。
                let cross_form = (pa.xyzwpr.is_some()
                    && pa.joints.is_none()
                    && pb.xyzwpr.is_none()
                    && pb.joints.is_some())
                    || (pa.xyzwpr.is_none()
                        && pa.joints.is_some()
                        && pb.xyzwpr.is_some()
                        && pb.joints.is_none());
                if !cross_form && pa.config != pb.config {
                    out.push(format!(
                        "pos[{}] config {:?} vs {:?}",
                        pa.index, pa.config, pb.config
                    ));
                }
                if cross_form {
                    out.push(format!(
                        "deferred pos[{}] cross-form joint-vs-xyz (FK not comparable)",
                        pa.index
                    ));
                }
                // tpLs 对带注释记录偏移漂移的共现指纹：注释头丢失（b 是 a 的尾缀）
                // ⇒ 同记录 E1 读位错乱，归同一 oracle 缺陷
                let comment_head_loss = match (&pa.comment, &pb.comment) {
                    (Some(xa), Some(xb)) => xa.len() > xb.len() && xa.ends_with(xb),
                    _ => false,
                };
                if pa.comment != pb.comment {
                    // 注释/别名是 tpLs 口径甲声明的有损区（信号名可能不全），info 级不算字段失配
                    out.push(format!(
                        "info pos[{}] comment {:?} vs {:?}",
                        pa.index, pa.comment, pb.comment
                    ));
                }
                match (pa.xyzwpr, pb.xyzwpr) {
                    (Some(xa), Some(xb)) => {
                        for (j, (va, vb)) in xa.iter().zip(xb.iter()).enumerate() {
                            if (va - vb).abs() > 0.01 {
                                out.push(format!(
                                    "pos[{}].{} {:.3} vs {:.3}",
                                    pa.index,
                                    ["X", "Y", "Z", "W", "P", "R"][j],
                                    va,
                                    vb
                                ));
                            }
                        }
                    }
                    (None, None) => {}
                    (xa, xb) if !cross_form => out.push(format!(
                        "pos[{}] form mismatch {:?} vs {:?}",
                        pa.index,
                        xa.map(|_| "xyz"),
                        xb.map(|_| "xyz")
                    )),
                    _ => {}
                }
                match (pa.joints, pb.joints) {
                    (Some(xa), Some(xb)) => {
                        for (j, (va, vb)) in xa.iter().zip(xb.iter()).enumerate() {
                            if (va - vb).abs() > 0.01 {
                                out.push(format!(
                                    "pos[{}].J{} {:.3} vs {:.3}",
                                    pa.index,
                                    j + 1,
                                    va,
                                    vb
                                ));
                            }
                        }
                    }
                    (None, None) => {}
                    (xa, xb) if !cross_form => out.push(format!(
                        "pos[{}] joints form {:?} vs {:?}",
                        pa.index,
                        xa.map(|_| "j6"),
                        xb.map(|_| "j6")
                    )),
                    _ => {}
                }
                // E1=0 与缺省等价（tpLs 省略零值，原生写 "E1= 0.000"）
                let ea = pa.e1.filter(|v| v.abs() > 0.01);
                let eb = pb.e1.filter(|v| v.abs() > 0.01);
                // tpLs 对带注释记录的字节偏移会漂：E1 读出垃圾浮点（实测 1e9~1e12 mm 量级）
                // ——oracle 侧已知缺陷，归 info 级并跳过 E1 对账
                let garbage =
                    ea.is_some_and(|v| v.abs() > 1e6) || eb.is_some_and(|v| v.abs() > 1e6);
                if garbage {
                    out.push(format!(
                        "info pos[{}] e1-garbage from tpLs offset quirk",
                        pa.index
                    ));
                } else {
                    match (ea, eb) {
                        (Some(va), Some(vb)) => {
                            if (va - vb).abs() > 0.01 {
                                out.push(format!("pos[{}].E1 {:.3} vs {:.3}", pa.index, va, vb));
                            }
                        }
                        (None, None) => {}
                        _ if comment_head_loss => out.push(format!(
                            "info pos[{}] E1 offset-quirk co-occurs with comment head-loss",
                            pa.index
                        )),
                        _ => out.push(format!("pos[{}].E1 present on one side", pa.index)),
                    }
                }
            }
        }
    }
    for (idx, _) in bmap {
        out.push(format!("pos[{idx}] missing in a"));
    }
    out
}

/// 字段级对拍：同一程序的两个独立渲染（控制器原生 .ls vs TP 反编译 .ls′）解析结果比对。
/// 运动语句按序逐条对（类型/位置引用/速度/终止）；位置记录按 P[n] 索引对
/// （UF/UT/CONFIG/XYZWPR±0.01/注释/关节形态）。返回不匹配清单（空 = 全对）。
pub fn crosscheck_fields(a: &LsFile, b: &LsFile) -> Vec<String> {
    let mut out = Vec::new();
    let am: Vec<(&MotionStmt, &str)> = a
        .statements
        .iter()
        .filter_map(|s| match &s.kind {
            StatementKind::Motion(m) => Some((m, s.raw.as_str())),
            _ => None,
        })
        .collect();
    let bm: Vec<(&MotionStmt, &str)> = b
        .statements
        .iter()
        .filter_map(|s| match &s.kind {
            StatementKind::Motion(m) => Some((m, s.raw.as_str())),
            _ => None,
        })
        .collect();
    if am.len() != bm.len() {
        out.push(format!("motion count {} vs {}", am.len(), bm.len()));
    }
    for (i, ((x, xraw), (y, yraw))) in am.iter().zip(bm.iter()).enumerate() {
        if x.motion != y.motion {
            out.push(format!("motion[{i}] type {:?} vs {:?}", x.motion, y.motion));
        }
        if x.pos_refs != y.pos_refs {
            out.push(format!(
                "motion[{i}] pos_refs {:?} vs {:?}",
                x.pos_refs, y.pos_refs
            ));
        }
        if !speed_eq(&x.speed, &y.speed) {
            // 变速度（R[n]mm/sec）是 tpLs 反汇编的已知渲染局限（会渲染成数值百分数），
            // 归 info 级；其余速度失配是真字段差异
            let var_speed = [&x.speed, &y.speed]
                .iter()
                .any(|s| matches!(s, Speed::Other(t) if t.starts_with("R[")));
            let tag = if var_speed { "info" } else { "mismatch" };
            out.push(format!(
                "{tag} motion[{i}] speed {:?} vs {:?}",
                x.speed, y.speed
            ));
        }
        if x.termination != y.termination {
            out.push(format!(
                "motion[{i}] termination {:?} vs {:?}",
                x.termination, y.termination
            ));
        }
        if !options_eq(&x.options, &y.options) {
            // 选项失配先过「tpLs 吞尾签名」（search 占位锚），再过「吞 DB 尾巴
            // 签名」（原生侧 DB 尾巴正向锚）：命中归 deferred（退化侧无 token
            // 可比，逐行记 native-only 供审计），其余照报 mismatch。
            let swallowed = options_swallow_native_only(&x.options, &y.options)
                .map(|no| ("tpLs swallows trailing option after search placeholder", no))
                .or_else(|| {
                    let xt = motion_tail(xraw).unwrap_or("");
                    let yt = motion_tail(yraw).unwrap_or("");
                    options_swallow_db_tail(xt, &x.options, yt, &y.options)
                        .map(|no| ("tpLs swallows DB tail", no))
                });
            match swallowed {
                Some((why, native_only)) => out.push(format!(
                    "deferred motion[{i}] options ({why}); native-only: {native_only:?}"
                )),
                None => out.push(format!(
                    "mismatch motion[{i}] options {:?} vs {:?}",
                    x.options, y.options
                )),
            }
        }
    }
    out.extend(crosscheck_positions(&a.positions, &b.positions));
    out
}

fn speed_eq(a: &Speed, b: &Speed) -> bool {
    match (a, b) {
        (Speed::Percent(x), Speed::Percent(y))
        | (Speed::MmPerSec(x), Speed::MmPerSec(y))
        | (Speed::DegPerSec(x), Speed::DegPerSec(y))
        | (Speed::Sec(x), Speed::Sec(y)) => (x - y).abs() < 1e-3,
        (Speed::Other(x), Speed::Other(y)) => x == y,
        _ => false,
    }
}

/// motion-option 对拍等价（口径同 [`speed_eq`]）：逐位派生相等，外加 SEARCH
/// 家族的 **tpLs 渲染哨兵口径**——任一侧 `Search(Unrendered)`（`SS[...]`）时
/// 等价另一侧同位的任意 search 形态。
///
/// 实测依据（`ls_pairs_rg_all.jsonl` 1162 对）：tpLs 把 `SS[n]` 的 schedule 号、
/// 乃至 `SE` 都渲染成 `SS[...]`（176 行 / 31 对），是渲染损失不是程序差异
/// ——与 `PR[...]`≡`P[0]` 的模板占位口径同类：受损侧**没有可比信息**，等价
/// 而非放过。两侧都具体（如 `SS[21]` vs `SS[5]`）仍按真值报失配；长度不齐
/// （一侧多拆出 token）先按失配看，再过 [`options_swallow_native_only`] 的
/// 吞尾签名。
fn options_eq(a: &[MotionOption], b: &[MotionOption]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| opt_equiv(x, y))
}

/// [`options_eq`] 的逐 token 等价关系：派生相等，或 SEARCH 家族哨兵口径
/// （`Search(Unrendered)` ≡ 同族任意形态）。
fn opt_equiv(x: &MotionOption, y: &MotionOption) -> bool {
    x == y
        || matches!(
            (x, y),
            (
                MotionOption::Search(SearchOpt::Unrendered),
                MotionOption::Search(_)
            ) | (
                MotionOption::Search(_),
                MotionOption::Search(SearchOpt::Unrendered)
            )
        )
}

/// **tpLs 吞尾签名**（2026-12-02 口径裁定，error-bands.md 可比面纪律）：
/// tpLs oracle 吞掉 search 尾巴后的选项——退化侧（`y`，tpLs 渲染）带
/// `Search(Unrendered)` 占位，但被吞选项**连占位 token 都没有**。
/// 这类行从来不在可比面上 ⇒ 归 `deferred`，既不冒充通过（不与哨兵等价）
/// 也不冒充失配（不报 `mismatch`），逐行给 `native-only: [...]` 供审计。
///
/// 命中条件（三条全满足，缺一即 `None` ⇒ 照报 mismatch）：
/// 1. 退化侧含 `Search(Unrendered)` 占位（吞尾缺陷的锚点）；
/// 2. 退化侧每个 token 都能在原生侧（`x`）配到等价 token（[`opt_equiv`]）；
/// 3. 原生侧剩有 y 侧完全没有 token 的选项（= 被吞的 native-only 清单）。
///
/// **不会误伤真差异**：退化侧只要渲染出了对不上原生侧的 token
/// （如 `SS[...] ACC100` vs `SS[5] ACC80`）——条件 2 配对失败 ⇒ 仍报
/// mismatch；两侧都具体且不等（`SS[21]` vs `SS[5]`）没有占位 ⇒ 条件 1
/// 不满足，也仍报。无占位的整尾丢失不属本签名——DB 尾巴整条被吞的形态
/// 见 [`options_swallow_db_tail`]（窄签名二，锚在原生侧 DB 尾巴形态）。
fn options_swallow_native_only(
    x: &[MotionOption],
    y: &[MotionOption],
) -> Option<Vec<MotionOption>> {
    if !y
        .iter()
        .any(|o| matches!(o, MotionOption::Search(SearchOpt::Unrendered)))
    {
        return None;
    }
    let mut used = vec![false; x.len()];
    for yo in y {
        let slot = x
            .iter()
            .zip(used.iter_mut())
            .find(|(xo, u)| !**u && opt_equiv(xo, yo))?;
        *slot.1 = true;
    }
    let native_only: Vec<MotionOption> = x
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(o, _)| (*o).clone())
        .collect();
    (!native_only.is_empty()).then_some(native_only)
}

/// 尾段 token 流（原 token 序；[`token_end`] 同款切分，括号/圆括号/引号内
/// 空白不切）。
fn tail_tokens(tail: &str) -> Vec<&str> {
    tail_token_spans(tail)
        .iter()
        .map(|&(_, s, e)| &tail[s..e])
        .collect()
}

/// DB 尾巴的 operand 头形状（词表 DB 语法 `DB <距离>mm,<动作>` 的第二个
/// token）。形状口径集中在 [`split_db_operand`]（顶层逗号切 + 小写 `mm` +
/// 数字/点距离 + 非空动作）——与 [`parse_db`] 的 typed 入口同源，锚点与
/// typed 判定不许漂移。动作本体不在此猜。
fn is_db_operand_head(tok: &str) -> bool {
    split_db_operand(tok).is_some()
}

/// DB 尾巴区域 token（原 token 序）：从 `DB` 头 token 到第一个 `;` 之前
/// （无 `;` 到尾段末）。找不到头 = `None`（本尾段无 DB 尾巴）。头 = token
/// `DB` **紧跟** `<距离>mm,` 形 operand——顺序按原 token 流判，`DB ACC80
/// 10.0mm,...` 这类假相邻不算（见负例测试）。
fn db_tail_region(tail: &str) -> Option<Vec<&str>> {
    let toks = tail_tokens(tail);
    let head = (0..toks.len()).find(|&i| {
        toks[i].eq_ignore_ascii_case("DB") && toks.get(i + 1).is_some_and(|n| is_db_operand_head(n))
    })?;
    let end = toks[head..]
        .iter()
        .position(|t| *t == ";")
        .map(|p| head + p)
        .unwrap_or(toks.len());
    Some(toks[head..end].to_vec())
}

/// **tpLs 吞 DB 尾巴签名**（2026-12-02 窄口径第二签名；与
/// [`options_swallow_native_only`] 并列，不改其语义）：tpLs oracle 整条吞掉
/// DB 尾巴（`DB <距离>mm,<动作>` 起到 `;` 之前），退化侧连占位 token 都没有
/// （实测 `ls_pairs_rg_all` 5 对：原生 `… RTCP DB   10.0mm,GO[22:0:Para
/// Number 1]=n PTH    ;` → 退化 `… RTCP ;`）。这类行不在可比面 ⇒ 归
/// `deferred`，逐行记 `native-only: [...]`（被吞的 typed token；DB 本体
/// T-04 起已 typed，与尾随旗标一起自动进清单）供审计。
///
/// 命中条件（三条全满足，缺一即 `None` ⇒ 照报 mismatch）：
/// 1. **原生侧**尾段含 DB 尾巴（[`db_tail_region`]：`DB` 紧跟 `<距离>mm,`
///    的词表语法头）——正向锚点，只认原生侧形态；「退化侧恰好少东西」不是
///    锚点；
/// 2. **退化侧**对 DB 尾巴区域的**任何** token 都没有对应物（整条尾巴全丢；
///    退化侧留了区域里任何 token——`DB` 头/动作/尾随旗标——则整条被吞的
///    解释不成立）；
/// 3. 退化侧每个 typed token 都能在原生侧配到不同的等价 token（配对纪律同
///    [`options_swallow_native_only`]），且原生侧剩有 native-only 清单
///    （= 被吞 typed token，逐行 Debug 记名）。
///
/// 顺序锚定走**原 token 序**（[`motion_tail`] 从原文行重取尾段）：typed/
/// `rest` 拆分会丢交错顺序，只有原序才能区分真尾巴头与 `DB ACC80
/// 10.0mm,...` 这类假相邻（负例测试钉住）。
/// 无 DB 尾巴的丢失（词表裸 `PTH` 例、`ACC100` 例）不属本签名 ⇒ 照报
/// mismatch——宽化成「退化侧少了就算不可比」会吞真差异，故锚点必须是
/// 原生侧的正向形态。
fn options_swallow_db_tail(
    x_tail: &str,
    x: &[MotionOption],
    y_tail: &str,
    y: &[MotionOption],
) -> Option<Vec<MotionOption>> {
    let region = db_tail_region(x_tail)?;
    // 条件 2：退化侧 token 流（原 token 序，typed 与否都算）不得含区域里
    // 任何 token 的对应物。
    let y_toks = tail_tokens(y_tail);
    if y_toks
        .iter()
        .any(|yt| region.iter().any(|rt| yt.eq_ignore_ascii_case(rt)))
    {
        return None;
    }
    // 条件 3：贪心配对 + native-only 非空（纪律同 options_swallow_native_only）。
    let mut used = vec![false; x.len()];
    for yo in y {
        let slot = x
            .iter()
            .zip(used.iter_mut())
            .find(|(xo, u)| !**u && opt_equiv(xo, yo))?;
        *slot.1 = true;
    }
    let native_only: Vec<MotionOption> = x
        .iter()
        .zip(&used)
        .filter(|(_, u)| !**u)
        .map(|(o, _)| (*o).clone())
        .collect();
    (!native_only.is_empty()).then_some(native_only)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "/PROG DEMO\n\
/ATTR\n\
COMMENT = \"test prog\";\n\
/MN\n\
:   ;\n\
: UTOOL_NUM=0 ;\n\
: J P[1] 100% FINE ;\n\
: L P[2] 200mm/sec CNT100 ACC20 Tool_Offset,PR[1] ;\n\
: C P[3] P[4] 50mm/sec FINE ;\n\
/POS\n\
P[1]{\n\
   GP1:\n\
   UF : 0, UT : 1, CONFIG : 'N U T, 0, 0, 0',\n\
   X = 465.000, Y = 0.000, Z = 365.000,\n\
   W = 180.000, P = -90.000, R = 0.000\n\
};\n\
P[2]{\n\
   GP1:\n\
   UF : 2, UT : 3, CONFIG : 'F D B, 1, 0, 1',\n\
   X = -1.5, Y = 2.25, Z = 3.0,\n\
   W = 0.0, P = 45.0, R = -180.0\n\
};\n\
/END\n";

    #[test]
    fn parses_program_name_sections_and_counts() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.program_name, "DEMO");
        assert_eq!(f.statements.len(), 5);
        assert_eq!(f.positions.len(), 2);
    }

    #[test]
    fn parses_placeholder_and_named_pos_refs() {
        // MI 模板语料形态：`P[...]` 占位、`PR[1:Home Position]` 带点名。
        let text = "/PROG TPL\n\
/MN\n\
1:J PR[...] 100% FINE    ;\n\
2:L P[...] 1000mm/sec CNT10    ;\n\
3:J PR[1:Home Position] 100% FINE    ;\n\
/END\n";
        let f = LsFile::parse(text).unwrap();
        let motions: Vec<&MotionStmt> = f
            .statements
            .iter()
            .filter_map(|s| match &s.kind {
                StatementKind::Motion(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(motions.len(), 3, "placeholder refs must not drop motions");
        assert_eq!(
            motions[0].pos_refs,
            vec![PosRef {
                reg: true,
                index: 0
            }]
        );
        assert_eq!(
            motions[1].pos_refs,
            vec![PosRef {
                reg: false,
                index: 0
            }]
        );
        assert_eq!(motions[1].speed, Speed::MmPerSec(1000.0));
        assert_eq!(motions[1].termination, Termination::Cnt(10));
        // `PR[1:Home Position]` → 索引取数字前缀，点名忽略
        assert_eq!(
            motions[2].pos_refs,
            vec![PosRef {
                reg: true,
                index: 1
            }]
        );
    }

    #[test]
    fn placeholder_pos_ref_crosschecks_equal_to_zero() {
        // 对拍口径：`PR[...]`（模板占位）≡ tpLs 渲染的 `PR[0]`（未赋值哨兵）。
        let a = LsFile::parse("/PROG A\n/MN\n1:J PR[...] 100% FINE    ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n1:J PR[0] 100% FINE    ;\n/END\n").unwrap();
        assert!(crosscheck_fields(&a, &b).is_empty());
    }

    #[test]
    fn cross_form_positions_defer_not_mismatch() {
        // 跨形态对：一侧关节形、另一侧直角形 → deferred（FK 前无数值可比面）；
        // uf/ut/E1 不同时仍须报失配。
        let a = LsFile::parse(
            "/PROG A\n\
/MN\n\
1:J P[1] 100% FINE    ;\n\
/POS\n\
P[1]{\n\
   GP1:\n\
   UF : 0, UT : 1,\n\
   J1= 130.000 deg, J2= -41.992 deg, J3= 52.135 deg,\n\
   J4= .000 deg, J5= -90.000 deg, J6= 70.000 deg\n\
   GP2:\n\
   UF : 0, UT : 1,\n\
   E1= 139.723 mm\n\
};\n\
/END\n",
        )
        .unwrap();
        let b = LsFile::parse(
            "/PROG A\n\
/MN\n\
1:J P[1] 100% FINE    ;\n\
/POS\n\
P[1]{\n\
   GP1:\n\
   UF : 0, UT : 1, CONFIG : 'F D T, -59, 28, 63',\n\
   X = 2.269 mm, Y = -0.733 mm, Z = 0.910 mm,\n\
   W = 0.000 deg, P = -1.571 deg, R = 1.222 deg\n\
   GP2:\n\
   UF : 0, UT : 1,\n\
   E1= 139.723 mm\n\
};\n\
/END\n",
        )
        .unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs
                .iter()
                .all(|d| d.starts_with("deferred") || d.starts_with("info")),
            "cross-form must defer, got: {diffs:?}"
        );
        assert!(diffs.iter().any(|d| d.contains("cross-form")));

        // E1 不同仍要报（可比面内）
        let c = LsFile::parse(
            "/PROG A\n\
/MN\n\
1:J P[1] 100% FINE    ;\n\
/POS\n\
P[1]{\n\
   GP1:\n\
   UF : 0, UT : 1, CONFIG : 'F D T, -59, 28, 63',\n\
   X = 2.269 mm, Y = -0.733 mm, Z = 0.910 mm,\n\
   W = 0.000 deg, P = -1.571 deg, R = 1.222 deg\n\
   GP2:\n\
   UF : 0, UT : 1,\n\
   E1= 150.000 mm\n\
};\n\
/END\n",
        )
        .unwrap();
        let diffs = crosscheck_fields(&a, &c);
        assert!(
            diffs.iter().any(|d| d.contains("E1")),
            "E1 diff must survive cross-form deferral: {diffs:?}"
        );
    }

    #[test]
    fn parses_motion_fields() {
        let f = LsFile::parse(SAMPLE).unwrap();
        let motions: Vec<&MotionStmt> = f
            .statements
            .iter()
            .filter_map(|s| match &s.kind {
                StatementKind::Motion(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(motions.len(), 3);
        assert_eq!(motions[0].motion, MotionType::Joint);
        assert_eq!(
            motions[0].pos_refs,
            vec![PosRef {
                reg: false,
                index: 1
            }]
        );
        assert_eq!(motions[0].speed, Speed::Percent(100.0));
        assert_eq!(motions[0].termination, Termination::Fine);
        assert_eq!(motions[1].motion, MotionType::Linear);
        assert_eq!(motions[1].speed, Speed::MmPerSec(200.0));
        assert_eq!(motions[1].termination, Termination::Cnt(100));
        // T-04 起 `ACC20`/`Tool_Offset,PR[1]` 是 typed 字段，不再躺 `rest`
        assert_eq!(
            motions[1].options,
            vec![
                MotionOption::Acc(20),
                MotionOption::ToolOffset(Some(RegRef::Pr(1)))
            ]
        );
        assert_eq!(motions[1].rest.trim(), ";");
        assert_eq!(motions[2].motion, MotionType::Circle);
        assert_eq!(
            motions[2].pos_refs,
            vec![
                PosRef {
                    reg: false,
                    index: 3
                },
                PosRef {
                    reg: false,
                    index: 4
                }
            ]
        );
    }

    #[test]
    fn parses_pos_records() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.positions[0].index, 1);
        assert_eq!(f.positions[0].uf, 0);
        assert_eq!(f.positions[0].ut, 1);
        assert_eq!(f.positions[0].config, "N U T, 0, 0, 0");
        assert_eq!(
            f.positions[0].xyzwpr,
            Some([465.0, 0.0, 365.0, 180.0, -90.0, 0.0])
        );
        assert_eq!(f.positions[1].index, 2);
        assert_eq!(f.positions[1].uf, 2);
        assert_eq!(f.positions[1].xyzwpr.unwrap()[0], -1.5);
    }

    #[test]
    fn roundtrip_is_byte_identical() {
        let f = LsFile::parse(SAMPLE).unwrap();
        assert_eq!(f.to_bytes(), SAMPLE.as_bytes());
        // GBK 字节也保 round-trip（字段解析 lossy 不影响原文）
        let mut gbk = b"/PROG G
/MN
"
        .to_vec();
        gbk.extend_from_slice(&[0x3a, 0x20, 0xa1, 0xa1, 0x3b]); // ": " + GBK 字节 + ";"
        let f = LsFile::parse_bytes(&gbk).unwrap();
        assert_eq!(f.to_bytes(), &gbk[..]);
    }

    #[test]
    fn parses_unit_suffixed_values_and_counts_seen() {
        let src = "/PROG U\n/MN\n: J P[1] 100% FINE ;\n/POS\nP[1]{\n   GP1:\n\tUF : 1, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',\n\tX =  2414.108  mm,\tY =  -102.739  mm,\tZ =  1407.045  mm,\n\tW =  -171.348 deg,\tP =    -8.307 deg,\tR =  -161.762 deg\n};\nP[2]{\nBROKEN};\n/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.pos_blocks_seen, 2);
        assert_eq!(f.positions.len(), 1);
        assert_eq!(f.positions[0].xyzwpr.unwrap()[0], 2414.108);
        assert_eq!(f.positions[0].xyzwpr.unwrap()[1], -102.739);
    }

    /// 规则（G3.4 横扫 2026-12-05）：空体位置记录（花括号体为空）= 未示教/占位，
    /// 必须计入 positions（seen==parsed），字段全 None；不许当静默丢失。
    /// 语料证据：RG 备份 99 文件 153 块（Tesla_bl3_hod_020rb01_SSW / bor050r1 的
    /// Touch-fixture / Zero-calib Macro，P[n] 运行时才示教）。
    #[test]
    fn parses_empty_body_pos_block_as_untaught_placeholder() {
        let src = "/PROG U
/MN
: L P[1] 500mm/sec CNT0 ;
/POS
P[1]{
};
P[2]{ };
/END
";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.pos_blocks_seen, 2);
        assert_eq!(
            f.positions.len(),
            2,
            "empty-body blocks must be typed, not dropped (seen!=parsed guard)"
        );
        for p in &f.positions {
            assert!(p.xyzwpr.is_none() && p.joints.is_none() && p.config.is_empty());
            assert_eq!(p.e1, None);
        }
        assert_eq!(f.positions[0].index, 1);
        assert_eq!(f.positions[1].index, 2);
        // 非空体但无字段 = 坏块，仍然不解析（防护报警口径不变）
        let bad = "/PROG U
/MN
/POS
P[2]{
BROKEN};
/END
";
        let g = LsFile::parse(bad).unwrap();
        assert_eq!(g.pos_blocks_seen, 1);
        assert_eq!(
            g.positions.len(),
            0,
            "non-empty field-less block must stay unparsed"
        );
    }

    /// 两侧都是空体占位时 crosscheck 必须无 diff（既不冒充通过的字段差，
    /// 也不把占位判成 mismatch）。
    #[test]
    fn empty_body_pos_blocks_crosscheck_equal() {
        let src = "/PROG U
/MN
: L P[1] 500mm/sec CNT0 ;
/POS
P[1]{
};
/END
";
        let a = LsFile::parse(src).unwrap();
        let b = LsFile::parse(src).unwrap();
        assert!(crosscheck_fields(&a, &b).is_empty());
    }

    #[test]
    fn parses_comment_index_and_joint_form() {
        // TP 反编译形态：P[n:"注释"] + 关节表示短体
        let src = "/PROG U\n/MN\n: J P[1] 100% FINE ;\n/POS\nP[1:\"焊点A\"]{\n   GP1:\n\tUF : 1, UT : 1,\t\tCONFIG : 'N U T, 0, 0, 0',\n\tX =  2414.108  mm,\tY =  1184.003  mm,\tZ =  1407.045  mm,\n\tW =  -171.348 deg,\tP =    -8.307 deg,\tR =  -161.762 deg\n};\nP[2]{\n   GP1:  (关节表示，len=22，未展开)\n};\n/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.pos_blocks_seen, 2);
        assert_eq!(f.positions.len(), 2);
        assert_eq!(f.positions[0].comment.as_deref(), Some("焊点A"));
        assert!(f.positions[0].xyzwpr.is_some());
        assert_eq!(f.positions[1].index, 2);
        assert!(f.positions[1].xyzwpr.is_none()); // 关节表示
    }

    #[test]
    fn crosscheck_matches_self_and_flags_diff() {
        let a = LsFile::parse(SAMPLE).unwrap();
        assert!(crosscheck_fields(&a, &a).is_empty());
        let b = LsFile::parse(&SAMPLE.replace("J P[1] 100% FINE", "J P[1] 50% FINE")).unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(diffs.iter().any(|d| d.contains("speed")));
    }

    #[test]
    fn parses_joint_form_fields_and_defers_against_placeholder() {
        let native = "/PROG X
/MN
:J P[10] 100% CNT60 ;
/POS
P[10]{
   GP1:
	UF : 2, UT : 6,	
	J1=   137.921 deg,	J2=    15.155 deg,	J3=    33.833 deg,
	J4=    23.049 deg,	J5=   -93.565 deg,	J6=   -17.638 deg,
	E1=   800.000  mm
};
/END
";
        let decomp = "/PROG X
/MN
:  J P[10] 100% CNT60 ;
/POS
P[10]{
   GP1:  (joint form, len=40, placeholder)
};
/END
";
        let a = LsFile::parse(native).unwrap();
        assert_eq!(a.positions[0].uf, 2);
        assert_eq!(a.positions[0].joints.unwrap()[0], 137.921);
        assert_eq!(a.positions[0].e1, Some(800.0));
        let b = LsFile::parse(decomp).unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(diffs.iter().all(|d| d.starts_with("deferred")), "{diffs:?}");
    }

    #[test]
    fn parses_bracket_spaced_variable_speed() {
        let m = parse_motion("J P[1] R[306:Master Comm]mm/sec FINE    ;").unwrap();
        assert_eq!(
            m.speed,
            Speed::Other("R[306:Master Comm]mm/sec".to_string())
        );
        assert_eq!(m.termination, Termination::Fine);
    }

    #[test]
    fn rejects_non_program_text() {
        assert!(LsFile::parse("17-NOV-26 ERRALL report\n").is_err());
    }

    // ---- T-04 motion-option 批次：typed 字段逐项回归 ----

    #[test]
    fn parses_tool_offset_option_into_typed_field() {
        // RUKUS 例是裸形；任务/真实写法还有 `,PR[n]` / `,LR[n]`。
        let m = parse_motion("L P[2] 500mm/sec FINE Tool_Offset").unwrap();
        assert_eq!(m.options, vec![MotionOption::ToolOffset(None)]);
        let m = parse_motion("L P[1] 100mm/sec FINE TOOL_OFFSET,LR[1]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::ToolOffset(Some(RegRef::Lr(1)))]
        );
        let m = parse_motion("L P[3] 200mm/sec FINE Tool_Offset,PR[2]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::ToolOffset(Some(RegRef::Pr(2)))]
        );
        // 点名注释不参与（同 PosRef 口径）
        let m = parse_motion("L P[3] 200mm/sec FINE Tool_Offset,PR[2:Wear]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::ToolOffset(Some(RegRef::Pr(2)))]
        );
    }

    #[test]
    fn parses_offset_option_into_typed_field() {
        // RUKUS 例：`J P[1] 50% FINE Offset`（裸形=OFFSET CONDITION 的 PR）
        let m = parse_motion("J P[1] 50% FINE Offset").unwrap();
        assert_eq!(m.options, vec![MotionOption::Offset(None)]);
        let m = parse_motion("J P[1] 50% FINE OFFSET,PR[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::Offset(Some(RegRef::Pr(1)))]);
    }

    #[test]
    fn parses_acc_option_into_typed_field() {
        // RUKUS 例 `ACC80`；真实产线语料实测有 ACC150（>100，不许裁剪）
        let m = parse_motion("J P[1] 50% FINE ACC80").unwrap();
        assert_eq!(m.options, vec![MotionOption::Acc(80)]);
        let m = parse_motion("L P[2] 200mm/sec CNT100 ACC150").unwrap();
        assert_eq!(m.options, vec![MotionOption::Acc(150)]);
    }

    #[test]
    fn parses_inc_option_into_typed_field() {
        // RUKUS 例：`J P[1] 50% FINE INC`
        let m = parse_motion("J P[1] 50% FINE INC").unwrap();
        assert_eq!(m.options, vec![MotionOption::Inc]);
    }

    #[test]
    fn parses_skip_motion_option_family_into_typed_fields() {
        // 普通 skip（RUKUS 例）：`J P[1] 50% FINE Skip,LBL[3]`
        let m = parse_motion("J P[1] 50% FINE Skip,LBL[3]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Skip(SkipSpec {
                lbl: 3,
                store: None
            })]
        );
        // quick-skip（RUKUS 例 =LPOS）
        let m =
            parse_motion("L P[1] 100mm/sec FINE Skip,LBL[10],PR[5:Service Position]=LPOS").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Skip(SkipSpec {
                lbl: 10,
                store: Some(SkipStore {
                    pr: 5,
                    kind: SkipStoreKind::LPos
                })
            })]
        );
        // 真实产线形态（B2 语料）：`=JPOS` + PR 点名带空格 + 与 INC 同行
        let m = parse_motion("L P[2] 30mm/sec CNT0 INC Skip,LBL[999],PR[21:Tip wear down]=JPOS")
            .unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Inc,
                MotionOption::Skip(SkipSpec {
                    lbl: 999,
                    store: Some(SkipStore {
                        pr: 21,
                        kind: SkipStoreKind::JPos
                    })
                })
            ]
        );
    }

    #[test]
    fn parses_coord_and_wjnt_flags_into_typed_field() {
        // RUKUS 例：`L P[2] 20mm/sec FINE COORD` / `L P[1] 50mm/sec FINE Wjnt`
        // （产线语料对 COORD/WJNT 0 命中，synthetic only）
        let m = parse_motion("L P[2] 20mm/sec FINE COORD").unwrap();
        assert_eq!(m.options, vec![MotionOption::Coord]);
        let m = parse_motion("L P[1] 50mm/sec FINE Wjnt").unwrap();
        assert_eq!(m.options, vec![MotionOption::Wjnt]);
        let m = parse_motion("J P[1] 50% FINE WJNT").unwrap();
        assert_eq!(m.options, vec![MotionOption::Wjnt]);
    }

    #[test]
    fn parses_break_flag_into_typed_field() {
        // RUKUS 例：`L P[1] 2000mm/sec CNT100 BREAK`（产线语料 0 命中，synthetic only）
        let m = parse_motion("L P[1] 2000mm/sec CNT100 BREAK").unwrap();
        assert_eq!(m.options, vec![MotionOption::Break]);
    }

    #[test]
    fn parses_search_option_family_into_typed_fields() {
        // 真实产线拼写（词表根 SEARCH）：`SS[n]` = SEARCH START + schedule 号；
        // `SE` = SEARCH END。RUKUS 探针的 `Search[dir]` 拼写产线 0 命中，不猜。
        let m = parse_motion("L P[6] 600mm/sec CNT5 RTCP SS[5]").unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Search(SearchOpt::Start(5))
            ]
        );
        let m = parse_motion("L P[7] 400mm/sec FINE RTCP SS[21]").unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Search(SearchOpt::Start(21))
            ]
        );
        let m = parse_motion("L P[5] 700mm/sec FINE RTCP SE").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Rtcp, MotionOption::Search(SearchOpt::End)]
        );
        let m = parse_motion("L P[3] 500mm/sec CNT10 SE").unwrap();
        assert_eq!(m.options, vec![MotionOption::Search(SearchOpt::End)]);
        // tpLs 渲染哨兵（反编译侧实测形态）
        let m = parse_motion("L P[7] 400mm/sec FINE RTCP SS[...]").unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Search(SearchOpt::Unrendered)
            ]
        );
    }

    #[test]
    fn parses_rtcp_flag_into_typed_field() {
        // RUKUS 例（与产线拼写逐字一致）：`L P[1] 100mm/sec FINE RTCP`
        let m = parse_motion("L P[1] 100mm/sec FINE RTCP").unwrap();
        assert_eq!(m.options, vec![MotionOption::Rtcp]);
        assert!(!m.rest.contains("RTCP"), "{}", m.rest);
        // 产线高频尾序（14,056 行实测）：`CNT20 SE RTCP` —— RTCP 在 search 之后
        let m = parse_motion("L P[46] 600mm/sec CNT20 SE RTCP").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Search(SearchOpt::End), MotionOption::Rtcp]
        );
        // 裸形带操作数无语料/词表证据 ⇒ 不猜，整 token 留 rest
        let m = parse_motion("L P[1] 100mm/sec FINE RTCP,PR[1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("RTCP,PR[1]"), "{}", m.rest);
    }

    #[test]
    fn parses_mrot_fplin_ornt_base_flags_into_typed_field() {
        // 词表例均为裸旗标（产线语料 0 命中，synthetic only）
        let m = parse_motion("J P[1] 100% FINE MROT").unwrap();
        assert_eq!(m.options, vec![MotionOption::Mrot]);
        let m = parse_motion("L P[1] 100mm/sec FINE FPLIN").unwrap();
        assert_eq!(m.options, vec![MotionOption::Fplin]);
        let m = parse_motion("L P[1] 100mm/sec FINE ORNT_BASE").unwrap();
        assert_eq!(m.options, vec![MotionOption::OrntBase]);
    }

    #[test]
    fn parses_bracketed_schedule_options_into_typed_fields() {
        // `NAME[n]` 方括号 schedule/握手组号（词表例 + 关键词形态；synthetic only）
        let m = parse_motion("L P[2] 100mm/sec FINE SOFTFLOAT[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::SoftFloat(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE INPOS[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::Inpos(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE PR_STRT[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::PrStrt(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE PR_END[2]").unwrap();
        assert_eq!(m.options, vec![MotionOption::PrEnd(2)]);
        let m = parse_motion("L P[1] 100mm/sec FINE PR_SYNC[3]").unwrap();
        assert_eq!(m.options, vec![MotionOption::PrSync(3)]);
        let m = parse_motion("L P[1] 100mm/sec FINE WV[4]").unwrap();
        assert_eq!(m.options, vec![MotionOption::Wv(4)]);
    }

    #[test]
    fn parses_ctv_ev_indev_speed_options_into_typed_fields() {
        // CTV（%速度，0=停）：整数不裁剪，负速形态按词根 CTVI 口径收（synthetic only）
        let m = parse_motion("J P[1] 100% FINE CTV50").unwrap();
        assert_eq!(m.options, vec![MotionOption::Ctv(50)]);
        let m = parse_motion("J P[1] 100% FINE CTV0").unwrap();
        assert_eq!(m.options, vec![MotionOption::Ctv(0)]);
        let m = parse_motion("J P[1] 100% FINE CTV-50").unwrap();
        assert_eq!(m.options, vec![MotionOption::Ctv(-50)]);
        // EV / Ind.EV（扩展轴 %速度）：词表例带 `%`
        let m = parse_motion("J P[1] 50% FINE EV50%").unwrap();
        assert_eq!(m.options, vec![MotionOption::Ev(50)]);
        let m = parse_motion("J P[1] 50% FINE Ind.EV50%").unwrap();
        assert_eq!(m.options, vec![MotionOption::IndEv(50)]);
    }

    #[test]
    fn parses_rt_ld_ap_ld_pspd_numeric_options_into_typed_fields() {
        // 退让/接近直线距离（mm）与 process speed 缩放：整数不裁剪（synthetic only）
        let m = parse_motion("L P[1] 100mm/sec FINE RT_LD1").unwrap();
        assert_eq!(m.options, vec![MotionOption::RtLd(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE AP_LD1").unwrap();
        assert_eq!(m.options, vec![MotionOption::ApLd(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE PSPD1").unwrap();
        assert_eq!(m.options, vec![MotionOption::Pspd(1)]);
    }

    #[test]
    fn parses_sptch_and_voffset_register_operands_into_typed_fields() {
        // SPTCH_OFS/SPTCH_RSD 只认 `=R[n]`（词表例唯一形态）；VOFFSET 认 `,VR[n]`
        //（synthetic only）
        let m = parse_motion("L P[1] 100mm/sec FINE SPTCH_OFS=R[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::SptchOfs(1)]);
        let m = parse_motion("L P[1] 100mm/sec FINE SPTCH_RSD=R[2]").unwrap();
        assert_eq!(m.options, vec![MotionOption::SptchRsd(2)]);
        let m = parse_motion("L P[1] 500mm/sec FINE VOFFSET,VR[1]").unwrap();
        assert_eq!(m.options, vec![MotionOption::VOffset(1)]);
        // 点名不参与（同 PosRef 口径）
        let m = parse_motion("L P[1] 500mm/sec FINE VOFFSET,VR[3:Cam]").unwrap();
        assert_eq!(m.options, vec![MotionOption::VOffset(3)]);
    }

    #[test]
    fn unstructured_option_shapes_stay_in_rest_not_phantom_typed() {
        // 未识别操作数不半拆：整 token 留 `rest`，不许变 typed 幻影
        let m = parse_motion("L P[1] 100mm/sec FINE Tool_Offset,ZR[9] ACC99999").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("Tool_Offset,ZR[9]"), "{}", m.rest);
        // ACC 溢出 u16 / 非数字尾巴 → 同样留 rest
        let m = parse_motion("J P[1] 50% FINE ACC").unwrap();
        assert!(m.options.is_empty());
        assert!(m.rest.contains("ACC"), "{}", m.rest);
        // COORD 带操作数形态（任务提到的 `COORD,,UTOOL`）：无语料/词表证据
        // 不猜 ⇒ 整 token 留 rest
        let m = parse_motion("L P[2] 20mm/sec FINE COORD,,UTOOL").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("COORD,,UTOOL"), "{}", m.rest);
        // 词表 `Search[dir]`/`Search,LBL[n]` 拼写：产线 0 命中、操作数语法无
        // 证据 ⇒ 留 rest（不是 SEARCH 家族的产线拼写 SS[n]/SE）
        let m = parse_motion("L P[1] 100mm/sec FINE Search,LBL[9]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("Search,LBL[9]"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE Search[+X]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // SS 空/异形内文同样不猜
        let m = parse_motion("L P[1] 100mm/sec FINE SS[]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE SS[SD=1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // batch-4 新根的未识别形态同样整 token 留 rest，不半拆
        let m = parse_motion("J P[1] 50% FINE MROT,PR[1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("MROT,PR[1]"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE SOFTFLOAT").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("SOFTFLOAT"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE INPOS[X]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("INPOS[X]"), "{}", m.rest);
        let m = parse_motion("J P[1] 50% FINE CTV").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("J P[1] 50% FINE CTVI50").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("CTVI50"), "{}", m.rest);
        let m = parse_motion("J P[1] 50% FINE EV50").unwrap();
        assert!(
            m.options.is_empty(),
            "EV without % is unevidenced: {:?}",
            m.options
        );
        assert!(m.rest.contains("EV50"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE WV").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE RT_LD").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE PSPD").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE SPTCH_OFS=5.0").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("SPTCH_OFS=5.0"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE SPTCH_OFS=PR[1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("SPTCH_OFS=PR[1]"), "{}", m.rest);
        let m = parse_motion("L P[1] 500mm/sec FINE VOFFSET").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("VOFFSET"), "{}", m.rest);
        let m = parse_motion("L P[1] 500mm/sec FINE VOFFSET,PR[1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("VOFFSET,PR[1]"), "{}", m.rest);
    }

    #[test]
    fn search_placeholder_crosschecks_equal_under_tp_rendering() {
        // 对拍口径（ls_pairs_rg_all 实测）：tpLs 把 `SS[n]`/`SE` 渲染成 `SS[...]`
        // ⇒ 受损侧无可比信息，等价不报；两侧都具体仍报真值失配。
        let a =
            LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE RTCP SS[21] ;\n/END\n").unwrap();
        let b =
            LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE RTCP SS[...] ;\n/END\n").unwrap();
        assert!(crosscheck_fields(&a, &b).is_empty());
        // 两侧具体号不一致 = 真值失配，不许被哨兵口径吞掉
        let a = LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE SS[21] ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE SS[5] ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(diffs.iter().any(|d| d.contains("options")), "{diffs:?}");
    }

    #[test]
    fn oracle_swallow_after_search_defers_with_native_only_reason() {
        // tpLs 吞尾实测形态（ls_pairs_rg_all 19 对 21 行）：`SE RTCP` → `SS[...]`、
        // `SS[n] RTCP` → `SS[...]`。退化侧对被吞选项无 token ⇒ 归 deferred
        // 不归 mismatch，且逐行记 native-only 供审计。
        let a = LsFile::parse("/PROG A\n/MN\n: L P[46] 600mm/sec CNT20 SE RTCP ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[46] 600mm/sec CNT20 SS[...] ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs
                .iter()
                .all(|d| d.starts_with("deferred") || d.starts_with("info")),
            "swallow row must defer, got: {diffs:?}"
        );
        assert_eq!(
            diffs,
            vec![
                "deferred motion[0] options (tpLs swallows trailing option after \
                 search placeholder); native-only: [Rtcp]"
                    .to_string()
            ]
        );
        // 另一实测形态：`SS[21] RTCP` → `SS[...]`
        let a =
            LsFile::parse("/PROG A\n/MN\n: L P[54] 500mm/sec CNT10 SS[21] RTCP ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[54] 500mm/sec CNT10 SS[...] ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs
                .iter()
                .all(|d| d.starts_with("deferred") || d.starts_with("info")),
            "swallow row must defer, got: {diffs:?}"
        );
        assert!(
            diffs.iter().any(|d| d.contains("native-only: [Rtcp]")),
            "{diffs:?}"
        );
    }

    #[test]
    fn swallow_signature_does_not_hide_real_option_diffs() {
        // 退化侧渲染出了对不上原生侧的 token ⇒ 真差异，照报 mismatch
        let a =
            LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE SS[5] ACC80 ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[7] 400mm/sec FINE SS[...] ACC100 ;\n/END\n")
            .unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(diffs.iter().any(|d| d.starts_with("mismatch")), "{diffs:?}");
        // 无 DB 尾巴锚点的整尾丢失（单选项形态）不属任何吞尾签名 ⇒ 照报
        // mismatch（DB 尾巴形态的窄签名见 options_swallow_db_tail 负例测试）
        let a = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE RTCP ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(diffs.iter().any(|d| d.starts_with("mismatch")), "{diffs:?}");
    }

    #[test]
    fn parses_pth_flag_into_typed_field() {
        // 词表例裸形（`L P[1] 100mm/sec FINE PTH`）+ 产线拼写（大写 PTH）。
        let m = parse_motion("L P[1] 100mm/sec FINE PTH").unwrap();
        assert_eq!(m.options, vec![MotionOption::Pth]);
        assert!(!m.rest.contains("PTH"), "typed 后不许再留 rest: {}", m.rest);
        // 产线实测形态（42/42 全在 DB 尾巴尾随位）；DB 本体 T-04 起 typed
        // （见 parses_db_motion_option_from_real_corpus_spellings），PTH 照常
        // 尾随独立 typed。
        let m = parse_motion(
            "L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,GO[22:0:Para Number 1]=4 PTH    ;",
        )
        .unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Db(DbSpec {
                    distance_mm: 10.0,
                    action: DbAction::Go {
                        index: 22,
                        comment: "0:Para Number 1".to_string(),
                        value: 4
                    }
                }),
                MotionOption::Pth
            ]
        );
        assert!(!m.rest.contains("DB"), "typed 后不许再留 rest: {}", m.rest);
        // 大小写不敏感收裸形
        let m = parse_motion("L P[1] 100mm/sec FINE pth").unwrap();
        assert_eq!(m.options, vec![MotionOption::Pth]);
        // 带操作数/异形：无证据不猜，整 token 留 rest（裸旗标口径）
        let m = parse_motion("L P[1] 100mm/sec FINE PTH,FOO").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("PTH,FOO"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE PTHX").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("PTHX"), "{}", m.rest);
    }

    #[test]
    fn pth_db_tail_survives_parse_emit_roundtrip() {
        // 回归安全：DB 尾巴 + PTH 拆出 typed 后 parse → emit 仍逐字节不变
        let src = "/PROG PTHRT\n\
/MN\n\
64:L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,GO[22:0:Para Number 1]=4 PTH    ;\n\
/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.to_bytes(), src.as_bytes(), "byte-identical round-trip");
    }

    #[test]
    fn db_tail_swallow_defers_with_per_row_reason() {
        // 5 对实测形态（ls_pairs_rg_all，temp 副本 5 台）：原生整条 DB 尾巴
        // `DB 10.0mm,GO[...]=n PTH` 被 tpLs 吞，退化侧只剩 `RTCP`。
        // 归 deferred 不归 mismatch，逐行 reason 记被吞 typed token（DB 本体
        // T-04 起 typed ⇒ 与 PTH 一起进 native-only 清单）。
        let a = LsFile::parse(
            "/PROG A\n/MN\n\
64:L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,GO[22:0:Para Number 1]=4 PTH    ;\n\
/END\n",
        )
        .unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n64:  L P[10] 500mm/sec CNT10 RTCP ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs
                .iter()
                .all(|d| d.starts_with("deferred") || d.starts_with("info")),
            "swallow row must defer, got: {diffs:?}"
        );
        assert_eq!(
            diffs,
            vec![
                "deferred motion[0] options (tpLs swallows DB tail); native-only: \
                 [Db(DbSpec { distance_mm: 10.0, action: Go { index: 22, \
                 comment: \"0:Para Number 1\", value: 4 } }), Pth]"
                    .to_string()
            ]
        );
    }

    #[test]
    fn db_tail_swallow_does_not_hide_disagreement_elsewhere() {
        // 负例①（Lead 口径）：有 DB 尾巴，但**别处**有真选项分歧（ACC 值不同）
        // ⇒ 照报 mismatch，不许借吞尾溜进 deferred。
        let a = LsFile::parse(
            "/PROG A\n/MN\n\
: L P[10] 500mm/sec CNT10 ACC100 RTCP DB   10.0mm,GO[22:0:Para Number 1]=4 PTH    ;\n\
/END\n",
        )
        .unwrap();
        let b =
            LsFile::parse("/PROG A\n/MN\n: L P[10] 500mm/sec CNT10 ACC80 RTCP ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "value disagreement elsewhere must survive: {diffs:?}"
        );
    }

    #[test]
    fn db_tail_swallow_requires_db_tail_anchor() {
        // 负例②（Lead 口径）：无 DB 尾巴的丢 token ⇒ 照报 mismatch。词表裸
        // `PTH` 例（无 DB）丢 PTH 就是真差异，不属吞尾。
        let a = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE PTH ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "bare PTH loss without DB tail must mismatch: {diffs:?}"
        );
        // 同理：无 DB 尾巴丢 ACC 也是真差异
        let a = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE ACC100 ;\n/END\n").unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[1] 100mm/sec FINE ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "option loss without DB tail must mismatch: {diffs:?}"
        );
    }

    #[test]
    fn db_tail_swallow_requires_wholesale_loss() {
        // 条件②钉死：退化侧只要留了 DB 尾巴区域里的**任何** token（未 typed
        // 的头/动作也算），整条被吞的解释就不成立 ⇒ 照报 mismatch。
        // (a) 退化侧留了未 typed 的尾巴本体（DB + 动作），只丢 PTH
        let a = LsFile::parse(
            "/PROG A\n/MN\n\
: L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,CALL A PTH    ;\n\
/END\n",
        )
        .unwrap();
        let b = LsFile::parse(
            "/PROG A\n/MN\n\
: L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,CALL A ;\n\
/END\n",
        )
        .unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "kept DB blob + lost PTH is partial keep, not swallow: {diffs:?}"
        );
        // (b) 退化侧留了区域尾随旗标（PTH）却丢了别处的 ACC ⇒ 照报 mismatch
        let a = LsFile::parse(
            "/PROG A\n/MN\n\
: L P[10] 500mm/sec CNT10 ACC100 RTCP DB   10.0mm,CALL A PTH    ;\n\
/END\n",
        )
        .unwrap();
        let b =
            LsFile::parse("/PROG A\n/MN\n: L P[10] 500mm/sec CNT10 RTCP PTH ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "kept PTH (region token) + lost ACC elsewhere must mismatch: {diffs:?}"
        );
    }

    #[test]
    fn db_tail_head_needs_operand_adjacency_in_raw_order() {
        // 锚点头 = `DB` **紧跟** `<距离>mm,`（词表 DB 语法头），顺序按原 token
        // 流判：typed/rest 拆分后的 rest 里 `DB` 与 operand 会假相邻，只有原序
        // 能钉住。`DB ACC80 10.0mm,...` 不是 DB 尾巴头 ⇒ 照报 mismatch。
        let a = LsFile::parse(
            "/PROG A\n/MN\n\
: L P[10] 500mm/sec CNT10 RTCP DB ACC80 10.0mm,CALL A PTH    ;\n\
/END\n",
        )
        .unwrap();
        let b = LsFile::parse("/PROG A\n/MN\n: L P[10] 500mm/sec CNT10 RTCP ;\n/END\n").unwrap();
        let diffs = crosscheck_fields(&a, &b);
        assert!(
            diffs.iter().any(|d| d.starts_with("mismatch")),
            "typed token between DB and operand breaks the head: {diffs:?}"
        );
    }

    #[test]
    fn db_tail_head_is_whole_token_not_substring() {
        // `DB` 须是整 token：`DBOX`/`XDB` 之类子串噪声不构成锚点 ⇒ 照报 mismatch
        for noise in ["DBOX", "XDB"] {
            let a = LsFile::parse(&format!(
                "/PROG A\n/MN\n: L P[10] 500mm/sec CNT10 RTCP {noise} 10.0mm,CALL A PTH    ;\n/END\n"
            ))
            .unwrap();
            let b =
                LsFile::parse("/PROG A\n/MN\n: L P[10] 500mm/sec CNT10 RTCP ;\n/END\n").unwrap();
            let diffs = crosscheck_fields(&a, &b);
            assert!(
                diffs.iter().any(|d| d.starts_with("mismatch")),
                "{noise} must not count as a DB tail head: {diffs:?}"
            );
        }
    }

    #[test]
    fn motion_options_survive_parse_emit_roundtrip() {
        // 回归安全：选项拆出 typed 后 parse → emit 仍逐字节不变（G1.1 口径）
        let src = "/PROG OPTS\n\
/MN\n\
:   L P[1] 200mm/sec CNT100 ACC20 Tool_Offset,PR[1] ;\n\
:   J P[2] 50% FINE INC ;\n\
:   L P[3] 30mm/sec CNT0 INC Skip,LBL[999],PR[21:Tip wear down]=JPOS    ;\n\
:   J P[4] 50% FINE Offset ;\n\
:   L P[5] 500mm/sec FINE Tool_Offset ;\n\
:   L P[6] 20mm/sec FINE COORD ;\n\
:   L P[7] 50mm/sec FINE Wjnt ;\n\
:   L P[8] 600mm/sec CNT5 RTCP SS[5]    ;\n\
:   L P[9] 500mm/sec CNT10 SE    ;\n\
:   L P[10] 2000mm/sec CNT100 BREAK ;\n\
:   L P[11] 100mm/sec FINE RTCP ;\n\
/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.to_bytes(), src.as_bytes(), "byte-identical round-trip");
        let motions: Vec<&MotionStmt> = f
            .statements
            .iter()
            .filter_map(|s| match &s.kind {
                StatementKind::Motion(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(motions.len(), 11);
        assert_eq!(
            motions[0].options,
            vec![
                MotionOption::Acc(20),
                MotionOption::ToolOffset(Some(RegRef::Pr(1)))
            ]
        );
        assert_eq!(motions[1].options, vec![MotionOption::Inc]);
        assert_eq!(motions[3].options, vec![MotionOption::Offset(None)]);
        assert_eq!(motions[4].options, vec![MotionOption::ToolOffset(None)]);
        assert_eq!(motions[5].options, vec![MotionOption::Coord]);
        assert_eq!(motions[6].options, vec![MotionOption::Wjnt]);
        assert_eq!(
            motions[7].options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Search(SearchOpt::Start(5))
            ]
        );
        assert_eq!(
            motions[8].options,
            vec![MotionOption::Search(SearchOpt::End)]
        );
        assert_eq!(motions[9].options, vec![MotionOption::Break]);
        assert_eq!(motions[10].options, vec![MotionOption::Rtcp]);
    }

    #[test]
    fn batch4_motion_options_survive_parse_emit_roundtrip() {
        // batch-4（synthetic only）逐形回归安全：parse → emit 仍逐字节不变
        let src = "/PROG OPTS4\n\
/MN\n\
:   J P[1] 100% FINE MROT ;\n\
:   L P[2] 100mm/sec FINE FPLIN ;\n\
:   L P[3] 100mm/sec FINE ORNT_BASE ;\n\
:   L P[4] 100mm/sec FINE SOFTFLOAT[1] ;\n\
:   L P[5] 100mm/sec FINE INPOS[1] ;\n\
:   L P[6] 100mm/sec FINE PR_STRT[1] ;\n\
:   L P[7] 100mm/sec FINE PR_END[2] ;\n\
:   L P[8] 100mm/sec FINE PR_SYNC[3] ;\n\
:   L P[9] 100mm/sec FINE WV[4] ;\n\
:   J P[10] 100% FINE CTV50 ;\n\
:   J P[11] 50% FINE EV50% ;\n\
:   J P[12] 50% FINE Ind.EV50% ;\n\
:   L P[13] 100mm/sec FINE RT_LD1 ;\n\
:   L P[14] 100mm/sec FINE AP_LD1 ;\n\
:   L P[15] 100mm/sec FINE SPTCH_OFS=R[1] ;\n\
:   L P[16] 100mm/sec FINE SPTCH_RSD=R[2] ;\n\
:   L P[17] 500mm/sec FINE VOFFSET,VR[1] ;\n\
:   L P[18] 100mm/sec FINE PSPD1 ;\n\
/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.to_bytes(), src.as_bytes(), "byte-identical round-trip");
        let motions: Vec<&MotionStmt> = f
            .statements
            .iter()
            .filter_map(|s| match &s.kind {
                StatementKind::Motion(m) => Some(m),
                _ => None,
            })
            .collect();
        assert_eq!(
            motions
                .iter()
                .map(|m| m.options.clone())
                .collect::<Vec<_>>(),
            vec![
                vec![MotionOption::Mrot],
                vec![MotionOption::Fplin],
                vec![MotionOption::OrntBase],
                vec![MotionOption::SoftFloat(1)],
                vec![MotionOption::Inpos(1)],
                vec![MotionOption::PrStrt(1)],
                vec![MotionOption::PrEnd(2)],
                vec![MotionOption::PrSync(3)],
                vec![MotionOption::Wv(4)],
                vec![MotionOption::Ctv(50)],
                vec![MotionOption::Ev(50)],
                vec![MotionOption::IndEv(50)],
                vec![MotionOption::RtLd(1)],
                vec![MotionOption::ApLd(1)],
                vec![MotionOption::SptchOfs(1)],
                vec![MotionOption::SptchRsd(2)],
                vec![MotionOption::VOffset(1)],
                vec![MotionOption::Pspd(1)],
            ]
        );
    }

    #[test]
    fn motion_parse_edge_speeds_and_termination() {
        let m = parse_motion("J P[10] 33% CNT0").unwrap();
        assert_eq!(m.speed, Speed::Percent(33.0));
        assert_eq!(m.termination, Termination::Cnt(0));
        let m = parse_motion("L P[2] 25.4mm/sec FINE").unwrap();
        assert_eq!(m.speed, Speed::MmPerSec(25.4));
        let m = parse_motion("A P[7] P[8] 90deg/sec CNT50").unwrap();
        assert_eq!(m.motion, MotionType::Arc);
        assert_eq!(
            m.pos_refs,
            vec![
                PosRef {
                    reg: false,
                    index: 7
                },
                PosRef {
                    reg: false,
                    index: 8
                }
            ]
        );
        assert_eq!(m.speed, Speed::DegPerSec(90.0));
    }

    #[test]
    fn parses_pr_and_commented_refs_and_crosschecks_clean() {
        // 原生形态（带注释/空格/PR）vs 反编译形态（裸引用）——同程序两渲染应 CLEAN
        let native = "/PROG X\n/MN\n:J PR[1:Home Position] 100% FINE    ;\n:L P[7:Check_XYZ1] 500mm/sec FINE    ;\n/POS\n/END\n";
        let decomp =
            "/PROG X\n/MN\n:  J PR[1] 100% FINE ;\n:  L P[7] 500mm/sec FINE ;\n/POS\n/END\n";
        let a = LsFile::parse(native).unwrap();
        let b = LsFile::parse(decomp).unwrap();
        match (&a.statements[0].kind, &b.statements[0].kind) {
            (StatementKind::Motion(x), StatementKind::Motion(y)) => {
                assert_eq!(x.pos_refs, y.pos_refs);
                assert_eq!(x.motion, y.motion);
                assert_eq!(x.speed, y.speed);
                assert_eq!(x.termination, y.termination);
            }
            other => panic!("both should parse as motion, got {other:?}"),
        }
        assert!(
            crosscheck_fields(&a, &b).is_empty(),
            "{:?}",
            crosscheck_fields(&a, &b)
        );
    }

    // ---- T-04 parse_tail tokenizer + DB/BACKUP/ANTIC 批次 ----

    #[test]
    fn tail_tokens_keep_bracket_and_paren_interior_whole() {
        // tokenizer 契约：括号/圆括号/引号内的空格与逗号不切 token——
        // `DO[882:OFF:open applicator1]=OFF` 必须整个到一个 token。
        let toks = tail_tokens(" DB 5.0mm,DO[882:OFF:open applicator1]=OFF    ;");
        assert_eq!(
            toks,
            vec!["DB", "5.0mm,DO[882:OFF:open applicator1]=OFF", ";"]
        );
        // GO 动作的括号内空格（`Para Number 1`）同样不切
        let toks = tail_tokens(" DB 10.0mm,GO[22:0:Para Number 1]=4 PTH    ;");
        assert_eq!(
            toks,
            vec!["DB", "10.0mm,GO[22:0:Para Number 1]=4", "PTH", ";"]
        );
        // 圆括号（CALL 标签实测 `A_LAS_CONT(1,1)`）：括号内空格/逗号不切
        let toks = tail_tokens(" 4.0mm,CALL A_LAS_CONT(1, 1)    ;");
        assert_eq!(toks, vec!["4.0mm,CALL", "A_LAS_CONT(1, 1)", ";"]);
    }

    #[test]
    fn parses_db_motion_option_from_real_corpus_spellings() {
        // 真实产线拼写即规格（D:/ROBOGUIDE_重装前备份_20261014，226 行 / 56 文件；
        // 词表例 `DB  100.0mm,CALL A` 仅形参考）。GO 动作（84 行）：
        let m = parse_motion(
            "L P[10] 500mm/sec CNT10 RTCP DB   10.0mm,GO[22:0:Para Number 1]=4 PTH    ;",
        )
        .unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Db(DbSpec {
                    distance_mm: 10.0,
                    action: DbAction::Go {
                        index: 22,
                        comment: "0:Para Number 1".to_string(),
                        value: 4
                    }
                }),
                MotionOption::Pth
            ]
        );
        let m =
            parse_motion("L P[26] 350mm/sec CNT30 RTCP DB    5.0mm,GO[22:0:Para Number 1]=4    ;")
                .unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Db(DbSpec {
                    distance_mm: 5.0,
                    action: DbAction::Go {
                        index: 22,
                        comment: "0:Para Number 1".to_string(),
                        value: 4
                    }
                })
            ]
        );
        // DO 动作（98 行）：注释可含空格/冒号（首冒号后整体归注释）
        let m = parse_motion(
            "L P[99] 500mm/sec CNT20 RTCP DB   12.0mm,DO[882:OFF:open applicator1]=OFF    ;",
        )
        .unwrap();
        assert_eq!(
            m.options,
            vec![
                MotionOption::Rtcp,
                MotionOption::Db(DbSpec {
                    distance_mm: 12.0,
                    action: DbAction::Do {
                        index: 882,
                        comment: "OFF:open applicator1".to_string(),
                        value: DbIoState::Off
                    }
                })
            ]
        );
        let m = parse_motion("L P[1] 500mm/sec FINE DB    5.0mm,DO[3010:Input9]=ON    ;").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Db(DbSpec {
                distance_mm: 5.0,
                action: DbAction::Do {
                    index: 3010,
                    comment: "Input9".to_string(),
                    value: DbIoState::On
                }
            })]
        );
        // CALL 动作（44 行）：标签跨 token；`.5mm` 前导点小数拼写
        let m = parse_motion("L P[2] 350mm/sec FINE DB     .5mm,CALL LASER_HOLD    ;").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Db(DbSpec {
                distance_mm: 0.5,
                action: DbAction::Call("LASER_HOLD".to_string())
            })]
        );
        let m =
            parse_motion("L P[3] 350mm/sec FINE DB    4.0mm,CALL A_LAS_CONT(1,1)    ;").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Db(DbSpec {
                distance_mm: 4.0,
                action: DbAction::Call("A_LAS_CONT(1,1)".to_string())
            })]
        );
        // 动作后的尾随旗标（实测 RTCP / SE RTCP）照常独立 typed，不进 DB 本体
        let m = parse_motion(
            "L P[4] 350mm/sec FINE DB   20.0mm,DO[1010:open applicator1]=OFF RTCP    ;",
        )
        .unwrap();
        assert!(
            matches!(m.options[0], MotionOption::Db(_)),
            "{:?}",
            m.options
        );
        assert_eq!(m.options[1], MotionOption::Rtcp);
        let m = parse_motion(
            "L P[5] 350mm/sec FINE DB   15.0mm,DO[1010:open applicator1]=OFF SE RTCP    ;",
        )
        .unwrap();
        assert!(
            matches!(m.options[0], MotionOption::Db(_)),
            "{:?}",
            m.options
        );
        assert_eq!(
            &m.options[1..],
            [MotionOption::Search(SearchOpt::End), MotionOption::Rtcp]
        );
    }

    #[test]
    fn db_option_survives_parse_emit_roundtrip() {
        // 回归安全：DO 形 DB 尾巴（含 PTH 尾随）parse → emit 逐字节不变
        let src = "/PROG DBRT\n\
/MN\n\
66:L P[99] 500mm/sec CNT20 RTCP DB   12.0mm,DO[882:OFF:open applicator1]=OFF PTH    ;\n\
/END\n";
        let f = LsFile::parse(src).unwrap();
        assert_eq!(f.to_bytes(), src.as_bytes(), "byte-identical round-trip");
    }

    #[test]
    fn db_negative_shapes_whole_to_rest_not_phantom_typed() {
        // 无 `mm,` 形：只有 DB 头落 rest，不当 typed 幻影
        let m = parse_motion("L P[1] 100mm/sec FINE DB").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("DB"), "{}", m.rest);
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("DB"), "{}", m.rest);
        // 大写 `MM` 不猜（语料 452/452 全小写）
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0MM,CALL X").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("DB"), "{}", m.rest);
        // 空动作
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // 未知动作形：DB 头 + operand 整段留 rest，不半拆
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,FOO[BAR]=ON").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(
            m.rest.contains("DB 10.0mm,FOO[BAR]=ON"),
            "整段留 rest: {}",
            m.rest
        );
        // DO/GO 异形（空注释/非整数值/未知值词）不猜
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,DO[882]=ON").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,GO[22:0:x]=R[1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,DO[882:x]=MAYBE").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // CALL 缺标签 / 标签异形 ⇒ DB 头 + operand 整段留 rest；标签不吞
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,CALL ;").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(
            m.rest.contains("DB 10.0mm,CALL"),
            "CALL 构造段留 rest: {}",
            m.rest
        );
        let m = parse_motion("L P[1] 100mm/sec FINE DB 10.0mm,CALL 1BAD").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("DB 10.0mm,CALL"), "{}", m.rest);
        assert!(m.rest.contains("1BAD"), "{}", m.rest);
    }

    #[test]
    fn parses_backup_and_antic_from_ruler_spellings() {
        // 词表形（产线语料 0 命中，synthetic only）：例 `J P[4] 100% FINE
        // :BACKUP[B=CLOSE,ANTIC=20]` 与关键词 `BACKUP=OPEN/CLOSE`。
        let m = parse_motion("J P[4] 100% FINE :BACKUP[B=CLOSE,ANTIC=20]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Backup(BackupSpec {
                state: BackupState::Close,
                antic: Some(20)
            })]
        );
        let m = parse_motion("J P[5] 100% FINE BACKUP=OPEN").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Backup(BackupSpec {
                state: BackupState::Open,
                antic: None
            })]
        );
        let m = parse_motion("J P[6] 100% FINE BACKUP=CLOSE").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Backup(BackupSpec {
                state: BackupState::Close,
                antic: None
            })]
        );
        let m = parse_motion("J P[7] 100% FINE BACKUP[B=OPEN]").unwrap();
        assert_eq!(
            m.options,
            vec![MotionOption::Backup(BackupSpec {
                state: BackupState::Open,
                antic: None
            })]
        );
    }

    #[test]
    fn backup_negative_shapes_stay_in_rest() {
        // 裸 BACKUP（无操作数形）不猜
        let m = parse_motion("J P[1] 100% FINE BACKUP").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(m.rest.contains("BACKUP"), "{}", m.rest);
        // 词表记法 `OPEN/CLOSE` 不是字面拼写
        let m = parse_motion("J P[1] 100% FINE BACKUP=OPEN/CLOSE").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // 多余字段 / 字段序颠倒 / `B=` 缺失：不猜
        let m = parse_motion("J P[1] 100% FINE BACKUP[B=CLOSE,ANTIC=20,EXTRA=1]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        assert!(
            m.rest.contains("BACKUP[B=CLOSE,ANTIC=20,EXTRA=1]"),
            "{}",
            m.rest
        );
        let m = parse_motion("J P[1] 100% FINE BACKUP[ANTIC=20]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        // 未知状态词 / 空 ANTIC 值
        let m = parse_motion("J P[1] 100% FINE BACKUP[B=MAYBE]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
        let m = parse_motion("J P[1] 100% FINE :BACKUP[B=CLOSE,ANTIC=]").unwrap();
        assert!(m.options.is_empty(), "got {:?}", m.options);
    }
}
