# ROBOGUIDE ASCII `.LS` 装载器的接受规则（真机实测）

> **这份文档是「与 RG 一致」判据的真源**：讲 ROBOGUIDE 的 ASCII `.LS` 装载器
> **到底收什么、拒什么**。每条规则都有本机实测证据，不是从文档抄的、也不是猜的。
>
> 判据代码：`crates/rgx-fmt/src/emit.rs::rg_compat_bytes()`（**唯一实现**）。
> 回归测试：`crates/rgx-cli/tests/rg_compat.rs`（离线可跑，不依赖 RG）。
>
> - 实测环境：本机 **ROBOGUIDE V9.40179**，工位 **`M4_R558_TEST`**（R558）。
> - 实测日期：**2026-12-08**（规则 1–10）/ **2026-12-12**（规则 11/12 见 §1.6；规则 13 见 §1.7）。
> - 手段：FTP `STOR UD1:<prog>.LS` → KCL `COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE`
>   → `SHOW PROG <prog>` 看是否注册；被拒时看工位 `Robot_1/logfile.txt` 的 ASBN 码。

---

## 0. 一句话结论

**rgx 生成的 `.ls`，只要不含圆弧（C），就能被本机 ROBOGUIDE 编译并注册。**
含圆弧的 `.ls` **装不进去**（装载器拒收），这是当前 `.ls` 通道的硬边界。

已实测通过的产物：

```
rgx emit ls moves.json --name RGXOK01 --joint-speed 100% --config "N U T, 0, 0, 0" \
    --out RGXOK01.LS --json
→ bytes=1327 positions=4 rg_loadable=true warn=[]

COPY FILE UD1:RGXOK01.LS TO MD:RGXOK01.LS OVERWRITE
→ Copied UD1:\RGXOK01.LS to MD:\RGXOK01.LS
SHOW PROG RGXOK01
→ registered | Lines: 2
```

---

## 1. 必须满足（不满足 ⇒ 装载器拒收）

| # | 规则 | 违反时的现象 | 证据 |
|---|------|--------------|------|
| 1 | **全文 CRLF**（一个裸 LF 都不许） | `Error occurred during load` | LF 版控制器直接拒 |
| 2 | **`/PROG` 名 == 文件名（去掉扩展名）** | `Error occurred during load` | 同一份字节内容，文件名 `RGXREF01.LS` ⇒ 注册；改名 `RGXM11.LS` ⇒ 拒收 |
| 3 | **`/ATTR` 头字段齐全**（见 §2） | `ASBN-009 on line N, column M` + `ASBN-092 Undefined instruction` + `ASBN-002` | 头字段只写 3 个 ⇒ 报在第 10 行；补全后错误行号后移到 `/MN` 里 |
| 4 | **关节位置块里每个 J 独占一行**（不许一行塞多个 J） | `ASBN-092 Undefined instruction` | 一行 `J1 = …, J2 = …` 被读成未定义指令 |
| 5 | **关节位置块不许带 `CONFIG`** | `ASBN-082 Syntax error in position data`（**注意：082 不专属本条**，笛卡尔块缺 `CONFIG` 也报它，见规则 7） | 工位真实程序 `REFTEST.LS`（关节块带 CONFIG）⇒ 拒收 |
| 6 | **圆弧 `C` 指令一律被拒** | `ASBN-009` + `ASBN-092` + `ASBN-002` | 在**实测能编译**的骨架 `T3A.LS` 上加圆弧 ⇒ 仍拒收（两种写法都试过） |
| 7 | **笛卡尔位置块必须带 `CONFIG`**（缺 ⇒ 拒收） | `ASBN-009 on line 53, column 9` + `ASBN-082 Syntax error in position data` + `ASBN-002` | **2026-12-08 第二轮实测**：把已注册程序 `RGXOK01` 的 `P[3]/P[4]` 里 `CONFIG : 'N U T, 0, 0, 0',` 删掉（其余字节不动，`R2NOCFG1.LS`）⇒ 拒收 |
| 8 | **位置块里必须有坐标**（空块 `P[n]{ GP1: };` ⇒ 拒） | `ASBN-009 on line 41, column 2` + `ASBN-082 Syntax error in position data`（报两遍） | **第三轮实测**：把已注册程序的 `P[2]` 挖空（`R3EMPTY1.LS`）⇒ 拒收 |
| 9 | **`END` 不许带参数**（只能写 `END ;`） | `ASBN-009 on line 27, column 12` + `ASBN-092 Undefined instruction` | **第三轮实测**：`END(0) ;`（`R3ENDA01.LS`）⇒ 拒收 |
| 10 | **`/POS` 段里不许出现 `!` 注释行** | `ASBN-009 on line 28, column 2` + `ASBN-082 Syntax error in position data` | **第三轮实测**：`/POS` 里放 `!comment`（`R3CMT01.LS`）⇒ 拒收；注：**空 `/POS` 段**（只有段头）实测**可以**装载（`R3NOPOS1.LS` 注册成功） |
| 11 | **有位置块 `P[n]{` 就必须有 `/POS` 段头**（缺段头 ⇒ 拒收） | `ASBN-009 on line 27, column 2` + **`ASBN-031 Expecting ':'`** | **2026-12-12 实测**：只删 `/POS` 段头一行、块体原样紧跟 `/MN`（`FA_M3.LS`）⇒ 拒收 |
| 12 | **`/MN` 里每条语句都要带 `n:` 行号前缀**（空行、`!` / `//` 注释行不算语句行） | `ASBN-009 on line 27, column 5` + **`ASBN-031 Expecting ':'`** | **2026-12-12 实测**：`/MN` 里加一行不带行号的圆弧行（`FA_M4.LS`）⇒ 拒收 |
| 13 | **`LBL[n]` / `JMP LBL[n]` 语句行必须以 `;` 收尾** | `COPY FILE` 回 `Error occurred during load`（无 ASBN 定位信息，程序不注册） | **2026-12-12 实测**：`emit ls --loop` 首版 `   1:  LBL[1]` / `   4:  JMP LBL[1]`（无 `;`）⇒ 拒收；补成 `LBL[1] ;` / `JMP LBL[1] ;` 后一次装载成功（§1.7） |

> **`UT : 0`（`ASBN-022`）：历史记录，本轮未实测。** 2026-12-03 探针矩阵记录过 `UT : 0`
> 触发 `ASBN-022 Out of range`，但 **2026-12-08 第二轮没有复测**（本轮只测了 `Lines` 口径、
> 笛卡尔缺 `CONFIG`、三份标尺文件）。⇒ 代码里按它硬拒，但**文案不许写成「实测」**；
> 要做成 §1 的正式规则前，先在 `M4_R558_TEST` 投一份 `UT : 0` 的样本拿回执。

## 1.5 第三轮实测：拿**真实备份目录**逐份对拍（99 份，2026-12-08）

手段：把工位 `M4_R558_TEST/Robot_1/UD1` 里**全部 99 份 `.ls`** 逐份 `COPY` + `SHOW PROG`，
与 `rgx compat scan` 的离线判定逐份比对（脚本 `roboguide-mcp/private/scratch/r2_validate.py`）。

| 结果 | 份数 |
|---|---|
| 两边都说「可装载」（tp） | **50** |
| 两边都说「装不进」（tn） | **49** |
| **假接受**（rgx 说可装载、RG 拒收） | **0** |
| **假拒收**（rgx 说装不进、RG 接受） | **0** |

⇒ **99/99 一致**。其中第一轮跑出 3 处**假接受**，逐项做受控实验后定位成下面三条新规则（规则 8/9/10）。

## 1.6 第四轮实测：5 份定向探针，补规则 11/12（2026-12-12）

手段：工位 `M4_R558_TEST`（V9.40179，frvirtual 在跑）上做 5 份探针，
`COPY FILE UD1:X.LS TO MD:X.LS OVERWRITE` + `SHOW PROG` 看是否注册；
探针字节副本入库在 `tests/fixtures/rg_accept/`（合成夹具，无厂商数据；行尾原样保存，
见 `.gitattributes`）。离线判定用改前/改后的 `rgx compat ls`。

| 探针 | 构造 | 改前离线判定 | 改后离线判定 | RG 实测 | ASBN 原文 |
|---|---|---|---|---|---|
| `FA_CTRL` | 合法基线 | loadable `codes=[]` | loadable `codes=[]` | **registered**（接受） | — |
| `FA_M1` | `P[1]` 缺 `};` + 块内带 CONFIG | not loadable `joint_config` | 同左（**没变**） | 拒收 | `ASBN-009 line 32 col 10` / `ASBN-082` / `ASBN-008` |
| `FA_M2` | `P[1]` 缺 `};` + 后续块为空块 | not loadable `empty_position_block` | 同左（**没变**） | 拒收 | `ASBN-009 line 33 col 2` / `ASBN-082` / `ASBN-008` |
| `FA_M3` | 删掉 `/POS` 段头、块体紧跟 `/MN` | **loadable `codes=[]`** ← 假接受 | not loadable `pos_section_missing` | 拒收 | `ASBN-009 line 27 col 2` / **`ASBN-031 Expecting ':'`** / `ASBN-008` |
| `FA_M4` | `/MN` 里加圆弧行但不带 `n:` 行号 | **loadable `codes=[]`** ← 假接受 | not loadable `mn_line_without_number` | 拒收 | `ASBN-009 line 27 col 5` / **`ASBN-031`** / `ASBN-008` |

⇒ 真**假接受**是 M3/M4（我们判可装、RG 拒收），所以补规则 11/12；M1/M2 本来就被现有
规则抓住，不算漏洞。

**零假拒收回归（2026-12-12）**：改完后用 `rgx compat scan` 重扫同一目录 **161 份** `.ls`，
与改前基线（`scan_baseline.json`：66 loadable / 95 not）**逐份比对**：161/161 份的
`loadable` 与 `codes[]` **完全不变**（0 份新增拒收、0 份新增可装、0 份码变化）。
⇒ 两条新规则在真实语料上没有误伤。

## 1.7 第五轮（同一天，`--loop` 投递顺带）：`LBL/JMP` 缺尾部分号 ⇒ 拒收（规则 13）

手段：`rgx emit ls --loop` 的**真机投递**（工位 `M4_R558_TEST`，2026-12-12 14:2x；
完整过程见 `docs/k4-cr14-result.md` §十三）。这是**成对观察**，不是单点变异探针：

| 版本 | `/MN` 形态 | RG 结果 | 离线判定（改前） |
|---|---|---|---|
| 首版 | `   1:  LBL[1]` / `   4:  JMP LBL[1]`（**都没有 `;`**） | ❌ `COPY FILE` 回 `Error occurred during load`，程序未注册 | **`loadable=true, codes=[]`** ← 假接受 |
| 补分号 | `   1:  LBL[1] ;` / `   4:  JMP LBL[1] ;` | ✅ 装载成功（RUN 后 `JMP` 生效、连续运行、可中止） | `loadable=true` |

真实控制器程序同形：`workcells_backup/L10SIM_PNS02_20261129/Robot_1/UD1/PLOOP.LS` 写的是
`   1:  LBL[1] ;` / `   3:  JMP LBL[1] ;`。

⇒ 规则 13：`LBL[n]` / `JMP LBL[n]` 语句行必须以 `;` 收尾（错因码 `lbl_jmp_without_semicolon`）。

> **诚实边界（别夸大）**：首版是 LBL 与 JMP **同时**缺分号 ⇒ 只证明「这一对里至少有一条足以拒收」，
> 两者**各自单独**缺分号的单点探针**没做**；离线判据按**保守从严**对两者一起判。
> 夹具 `FA_M5.LS` / `FA_M6.LS` 是从 `FA_CTRL.LS` 改出的**合成副本**（分别只去掉 LBL / JMP 的分号），
> 用来锁住离线行为，**不是**控制器回执的原件。

**零假拒收回归**：161 份真实语料（`My Workcells/M4_R558_TEST/Robot_1`）重扫，与基线
（66 loadable / 95 not）逐份比对，**161/161 不变**（0 新增拒收、0 新增可装、0 码变化）——
见 §1.6 同一口径；本规则只认 `LBL`/`JMP` 语句行，真实语料里这些行本来就带 `;`。

> **诚实订正框（关于「未结算位置块」的旧结论）**
>
> 旧结论（`docs/handoff-2026-12-09.md` §3.2 第 3 条，来自**离线变异测试**，当时标为
> 「未修」）：「未结算位置块（缺 `};`）、带 CONFIG / 带空块 ⇒ `codes=[]` 假接受」。
> **本次构造下未复现**：`FA_M1`/`FA_M2` 的离线判定分别是 `joint_config` /
> `empty_position_block`，RG 也确实拒收——两边本来就一致，不构成假接受。
> （同清单里的另两条——「缺 `/POS` 段头时位置块整体不检查」、「`/MN` 无行号前缀的圆弧行」——
> 本轮用真机探针跟到了，就是新增的规则 11/12。）
>
> 差异在缺 `};` 的位置：本轮的 `FA_M1`/`FA_M2` 是**第一个块**缺 `};`、它后面紧跟一个
> 能结算的块；离线实现遇 `P[n]{` 就重开块，判定落到后一个块上（它带 CONFIG / 它是空的）
> ⇒ 仍然报码。如果缺 `};` 的是**最后一个**位置块（后面没有第二个块替它结算），
> 离线仍不会报码 —— 这条盲区本轮**没有投真机探针**，别把 M1/M2 当成
> 「未结算块已被覆盖」。

## 1.8 生成期程序名规则（issue #276，2026-12-24）

> 这一节讲**生成期**（`rgx emit ls --name` / MCP `emit_ls` / GUI 导出，唯一实现
> `crates/rgx-fmt/src/emit.rs::check_program_name`）的约束。**不等同于 §1 的装载器规则**：
> 装载器对 `/PROG` 名只看「与文件名 stem 一致」（规则 2），不因中间下划线拒收。

**真机实测依据（KTRANS V9.40 Build 17 探针，2026-12-23）：**

| KAREL 源 | 结果 |
|---|---|
| `PROGRAM my_prog` | **exit=0，Translation successful**（中间下划线合法） |
| `PROGRAM _prog` | 拒：`Character found is unexpected.  Character: _`（首字符下划线） |
| `PROGRAM 1prog` / `my-prog` / `my prog` | 拒（首字符/字符非法） |

⇒ 旧记录「`ktrans` 报 `Id expected.`、TP 程序名不允许下划线」**已证伪**（`docs/handoff-2026-11-28.md:777`
原文自己也写着那次事故 `ktrans 仍然 rc=0`；真实根因是注册名与调用名不一致）。同结论也适用于
`rg_compat` 面（#275：ROBOGUIDE V9.40179 真机接受 `/PROG FA_CTRL`）。

**现行口径（两类必须分开表述，代码里也分字段输出）：**

| 规则 | 现行行为（#276） | 归类 | 依据/状态 |
|---|---|---|---|
| ASCII + 首字符 ASCII 字母 + 其余字母/数字/下划线 | 硬拒首字符 `_`/数字、拒绝非 ASCII 与空格/连字符等 | **真机证实的硬合法性**（`hard_errors`） | 上表 KTRANS 探针；#275 `FA_CTRL` 真机回执 |
| 长度 `1..=36`（>36 硬拒） | 默认收 ≤36 | **真机证实的硬合法性**（`hard_errors`；超 36 进此层） | 采集机 2928 个真实 `/PROG` 名最长 35（36=35+1 留一格，边界仍待实测） |
| 旧团队约定长度 `≤12` | **默认不叠加**；仅 `ProgramNamePolicy::strict()` / `--strict-name` opt-in 时提示/拒 | **rgx 团队约定，非 FANUC 合法性**（`team_warnings` 中 ≤12 的 `TooLong`） | 无真机 ASBN 回执；42.1% 真机名超 12，故不作默认 |
| 必须含数字（带序号） | **默认不要求（仅 advisory lint，绝不 `Err`）** | **rgx 团队防御约定，非 FANUC 合法性**（`lint_program_name` 的 `missing_digit`） | 同名 `COPY OVERWRITE` 不可靠（`docs/handoff-2026-12-01.md:215`）；真机 41.8% 不含数字 |

**代码分层（issue #276）：** `rgx-fmt::emit` 是唯一判据来源：
`classify_program_name_with_policy(name, &ProgramNamePolicy)` 返回
`ProgramNameClassification { hard_errors, team_warnings }`，每条 issue 带稳定 `code`
（`empty` / `non_ascii` / `leading_underscore` / `first_not_ascii_letter` / `invalid_char` /
`too_long` / `missing_digit`）与人读 `message()`；`check_program_name` /
`check_program_name_with_policy`（CLI `rgx emit ls`、MCP `emit_ls`）与
`rgx-viz::studio::validate_program_name` / `validate_program_name_with_policy`（GUI 实时提示与导出拦截）
都调用同一分类函数，不再各写一份规则。`ProgramNamePolicy` 只配置团队约定
（**默认 `max_len = Some(36)`、`require_digit = false`**；`strict()` = `Some(12)+true` 旧约定 opt-in；
`hard_legality_only()` 不叠加团队约定）。`check_program_name*` 只拦 `hard_errors ∪ TooLong`，
`MissingDigit` 只由 `lint_program_name()` 返回、绝不 `Err`。**#276 起默认入口已宽**（真机名默认通过）。

**真实产线名样本分类记录（证明拒收来源）：**

| 真实 `/PROG` 名 | 长度 | `hard_errors` | `team_warnings`（默认） | 默认入口 | `lint` |
|---|---:|---|---|---|---|
| `CAP_PRESSURE` | 12 | `[]` | `[]` | **收** | `missing_digit` |
| `TIMER_START` | 11 | `[]` | `[]` | **收** | `missing_digit` |
| `MOVE_HOME` | 9 | `[]` | `[]` | **收** | `missing_digit` |

这三个样本含中间下划线（真机已证实合法）且不含数字，分类结果全部是 `hard_errors=[]`、
`team_warnings=[]`（默认不叠加团队约定），`lint_program_name` 仍提示 `missing_digit`。
采集机 2928 个真实 `/PROG` 名中旧版拒收 89.5%：旧版把中间下划线也当硬拒（已由 #275/#276
证伪），同时叠加「≤12」「必须含数字」两条团队约定（42.1% 超 12、41.8% 不含数字）。
#276 起默认放宽到硬上限 36 且不要求数字，所以这类真实产线名默认即收；旧严格约定仅保留为
`ProgramNamePolicy::strict()` / `--strict-name` 的显式 opt-in。

- 错误文案不再统称「不合 FANUC 规则」：通用前缀为「程序名 … 不合规：…」，长度超 36 注明
  「真机最长 35，36 为 +1 边界仍待实测」；缺数字降为 advisory lint（「团队防御约定：同名 COPY OVERWRITE 不可靠」），不再进 `Err`。
- **§1.6/§1.7 的装载器规则不受影响**：`/PROG` 名与文件名相等即可，下划线本身不产生错因码。
- 生成器 `posegen` / 采集脚本仍沿用历史「去下划线 + 带序号」命名（团队约定，向后兼容既有名单），
  不再把它写成 FANUC 合法性依据；权威注册名以清单 `prog` 字段/控制器程序表为准。

**默认口径（#276，2026-12-26 修正 R-RUST-1）：默认已宽，严格约定改为 opt-in。**

`ProgramNamePolicy::default()` = `{ max_len: Some(36), require_digit: false }`，默认入口
（`render(req)` / CLI `rgx emit ls` / MCP `emit_ls` / GUI 导出）对真机名（含中间下划线、无数字、
≤36）**默认通过**；「必须含数字」只由 `lint_program_name()` 提示，绝不 `Err`。

仍要旧团队严格约定（≤12 字符、带序号）的调用方**显式 opt-in**：

| 入口 | 显式开关（opt-in 旧严格） |
|---|---|
| 库层 | `rgx_fmt::emit::render_with_policy(req, &ProgramNamePolicy::strict())` |
| CLI | `rgx emit ls … --strict-name`（`--json.name_policy=="strict"`；默认 `"default"`） |
| MCP | `emit_ls` 布尔参数 `strict_name`（默认 `false`） |

`--allow-nonstandard-name`（MCP `allow_nonstandard_name`）**已废弃为 no-op**：默认已宽，该开关
不再改变行为，仅在 `warn[]` 提示改用 `--strict-name`。**不改** `EmitRequest` 字段、
`MAX_PROG_NAME_LEN`（legacy 值仍 12）与 `rg_compat`/装载器/MCP 工具数（仍 15）。⭐ **本段与 v88
R-RUST-1「默认严格不变」冲突处，一律以 #276 真机实测为准：默认由严格改为宽。**

## 1.9 回归基线对比：`rgx compat scan --baseline <json>`（#275，2026-12-25）

**目的**：把「真实语料上有没有新增假拒收」做成可机器判定的回归门，而不是靠人记 99/161 份矩阵。
`rgx compat scan` 新增 `--baseline <json>`：扫描当前目录后与登记基线逐份比对，**基线 `loadable=true`
→ 现状 `loadable=false`（新增拒收）> 0 即 exit 1**；已有拒收（基线本来就 `false`）不判 1。

- **基线 schema**：`rgx/compat-baseline/v0.1`（`scripts/gate_core.py --write-compat-baseline <out.json>`
  生成）：`schema`、`scan_root`、`generated_at`、`loadable`、`not_loadable`、
  `files{相对扫描根路径: {loadable, codes[]}}`。
- **退出码（带 `--baseline`）**：`0`=无新增拒收（含已有拒收/部分缺失/新增文件）；
  `1`=有新增拒收或**全缺失**（基线文件一个都没命中 ⇒ 判据自己失灵）；
  `2`=用法/读文件/坏基线（schema 不符、`scan_root` 空、`files` 空、`loadable+not_loadable` 与
  `files` 数不符）/空扫描（无结论）。**坏基线/全缺失都不许当 PASS**。
- **机器可读输出**：`--json` 顶层追加
  `baseline_diff{baseline, ok, all_missing, baseline_files, added, missing, new_rejects,
  resolved_rejects, changed, summary}`；`new_rejects[]` 每项带 `path` / `program` / `codes`。
  不传 `--baseline` 时旧 JSON 字段不变。
- **门禁接线**：`scripts/gate_core.py` 第 11 门「compat 真机语料假拒收回归」调用
  `rgx compat scan <dir> --baseline <baseline> --json`，只做编排/呈现；语料/基线缺 ⇒ SKIP（≠PASS），
  `--require-corpus`（Windows 打包 `package-release.ps1 -RequireCorpus` 透传）时 SKIP 判 FAIL。
- **正/负控**：`crates/rgx-cli/tests/compat_cli.rs` 覆盖「新增拒收必须红 → 恢复后绿」、
  正控（基线已有拒收不算回归）、全缺失/坏基线不得假绿；`scripts/test_gate_compat.py` 覆盖门禁
  编排层的正控/负控/红后恢复绿/SKIP 语义。

## 2. `/ATTR` 头字段清单（实测被接受的形态）

```
/PROG  <NAME>
/ATTR
OWNER		= MNEDITOR;
COMMENT		= "<任意 ASCII>";
PROG_SIZE	= 0;
CREATE		= DATE 26-12-08  TIME 00:00:00;
MODIFIED	= DATE 26-12-08  TIME 00:00:00;
FILE_NAME	= ;            ← 实测被接受的形态里是**空的**
VERSION		= 0;
LINE_COUNT	= <运动行数>;
MEMORY_SIZE	= 0;
PROTECT		= READ_WRITE;
TCD:  STACK_SIZE	= 0,
      TASK_PRIORITY	= 50,
      TIME_SLICE	= 0,
      BUSY_LAMP_OFF	= 0,
      ABORT_REQUEST	= 0,
      PAUSE_REQUEST	= 0;
DEFAULT_GROUP	= 1,*,*,*,*;   ← 不能写 1,1,*,*,*（F99）
CONTROL_CODE	= 00000000 00000000;
```

## 3. 位置块形态

**关节块**（每个 J 独占一行，**不带 CONFIG**）：

```
P[1]{
   GP1:
	UF : 0, UT : 1,
	J1 =     -3.151 deg,
	J2 =     -3.369 deg,
	…
	J6 =     -1.753 deg
};
```

**笛卡尔块**（**带 CONFIG**）：

```
P[1]{
   GP1:
	UF : 3, UT : 3,		CONFIG : 'N U T, 0, 0, 0',
	X =  1273.189  mm,	Y =   226.210  mm,	Z =   817.309  mm,
	W =   121.512 deg,	P =   -53.435 deg,	R =   156.188 deg
};
```

## 4. **不要**当成问题的（实测别踩坑）

- `/APPL` 段**可有可无**：真实程序 `T3A.LS` 没有 `/APPL` ⇒ 照样注册。
- `/POS` 块后面**要不要空行都行**：真实程序 `T3A.LS` 没有空行；参照文件有空行。
- 运动行 `;` 前面的空格数**无关**（1 个空格和 4 个空格都收）。
- 程序末尾的 `END ;` **可有可无**。
- 外部轴（`GP2` + `J1= 140.000 mm` 这类）写法会被拒 —— 那不是标准形，别照抄。

## 5. 三个标尺文件（工位里的真实程序）

| 文件（`M4_R558_TEST/Robot_1/UD1/`，`FEW_M7` 工位里有同名副本） | 内容 | 实测（2026-12-08 第二轮，R558） |
|------|------|------|
| `T3A.LS` | 笛卡尔 `P[1]` + `J P[1]` + `END ;`，无 `/APPL` | ✅ `Copied` + `Lines: 2`（`END ;` 计入行数） |
| `REFTEST.LS` | **关节块带 `CONFIG`** | ❌ 拒收：`ASBN-009 on line 38, column 10` / `ASBN-082 Syntax error in position data` / `ASBN-008 file 'REFTEST'` / `ASBN-002` |
| `T2MOT.LS` | 含 `GP2` 外部轴块 | ❌ 拒收：`ASBN-009 on line 30, column 8` / **`ASBN-038 Invalid group number`**（先前记的 `ASBN-092` 不对）/ `ASBN-008` / `ASBN-002` |

> **`SHOW PROG` 的 `Lines: N` 口径（2026-12-08 第二轮实测）**：N = `/MN` 里的**语句行数**，
> **`END ;` 也算一行**。实测：2 条运动 + `END ;` ⇒ `Lines: 3`；3 条运动 ⇒ `Lines: 3`。
> ⇒ 与 rgx 侧 `/MN` 语句数可直接对拍（`rgx diff-rg` 的 `registered_lines` 字段）。

## 6. 已知边界（**不许夸大**）

- 上面证的是「**装载器接受**」——**不是**「程序能跑」。
  ASCII 装载器注册的程序 **RUN 即 ABORTED**（F90③，3 次复现）⇒ 真要跑运动得走原生 `.TP`。
- 圆弧被拒是**装载器层面**的事实；`.TP` 能否承载圆弧**尚未验证**（本阶段没有 `.TP` 写入路径）。
- 上表是 **V9.40179 + R558 工位**的实测结论；换控制器版本需要重测。
- **`UT : 0` 尚未实测**（见 §1 前注）：代码按历史记录硬拒，但真拒收回执还没拿到。
- **生成期程序名规则（§1.8）**：长度 `1..=36` 为硬合法（>36 硬拒）；旧团队约定 `≤12` 与
  「必须含数字」（后者仅 advisory，绝不 Err）都不是 FANUC 合法性。#276 起默认放宽度至 36、不要求数字；
  旧版（把中间下划线也当硬拒 + 叠加 ≤12/含数字）在 2928 个真实
  `/PROG` 名中拒收 89.5%；#276 后 `CAP_PRESSURE`/`TIMER_START`/`MOVE_HOME` 等真实产线名
  `hard_errors=[]`、`team_warnings=[]`（仅 `lint` 提示缺数字），默认即收，见 §1.8 分类记录与 issue #276。
- **`Lines: N` 口径 = `/MN` 语句数（含 `END ;`）**：2026-12-08 第二轮实测（2 运动+`END ;` ⇒ 3）。
- **规则 11/12 是 2026-12-12 实测**（5 份定向探针，见 §1.6）；161 份真实语料的
  离线判定在加这两条前后**逐份不变**（66 loadable / 95 not）。
- **规则 13 是 2026-12-12 的成对观察**（`--loop` 首投被拒 / 补分号后通过，见 §1.7）；
  LBL 与 JMP **各自单独**缺分号尚未做单点探针（判据保守从严）；161 份真实语料重扫同样逐份不变。
- **「未结算的最后一个位置块」仍是盲区**：缺 `};` 的块若在 `/POS` 末尾、后面没有块
  替它结算，离线判据仍可能漏（§1.6 订正框）——本轮**没有**投这份探针。
- 三份标尺文件的原始 ASBN 见 §5；`T2MOT` 是 **`ASBN-038 Invalid group number`**，不是 `ASBN-092`。
