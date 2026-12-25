# 与 ROBOGUIDE 对拍协议（`rgx diff-rg` / C1–C3）

> **本文定位**：将「与 ROBOGUIDE 一致」（`docs/requirements.md:126-153`）落地为可机器判定的接口协议与验收清单，覆盖 **C1（`.ls` 逐字段体检对拍）** 的现行协议、**C2（可达性对拍）** 与 **C3（轨迹/位姿差分）** 的数据入口草案、对现有实现 `crates/rgx-cli/src/diff_rg.rs` 的口径审计，以及 `rgx check --json` 的 `sections` 数组契约。
>
> **上游真源**：
> - 验收口径 C1–C6：`docs/requirements.md:126-153`（§1.11）、`docs/requirements.md:155-180`（§1.15 R8/R9）
> - RG `.LS` 装载器实测规则：`docs/rg-accept-rules.md:1-149`（2026-12-08 本机 V9.40179 + `M4_R558_TEST` 三轮实测：10 条硬规则 + 99 份真实备份矩阵 0 误判）
> - 装载器兼容判定唯一实现：`crates/rgx-fmt/src/emit.rs`（`rg_compat_bytes` / `rg_compat_bytes_named` + 结构化错因码 `codes[]`，commits `ff4e02a` / `4d69b02` / `a423a64` / `5259d6a` / `b86048b` / `168897c`）
> - 对拍 CLI 实现：`crates/rgx-cli/src/diff_rg.rs:1-1171`（含 `d4d367d` 四态退出码、`e8b9f1b` 体检段解析、`7e431c0` 错因码对接、`1b9a036` 五态与 `Coarse` 排他性判据、`a0cb40a` `registered_lines`、`168897c` 三条新规则凭据）
> - 离线体检实现：`crates/rgx-cli/src/check.rs:1-894`（含 `e0b2f40` `sections[]` 数组契约）
> - 现存现场报告样本：`tests/fixtures/rg_reference/RGXOK01.rg.json`、`tests/fixtures/rg_reference/RGXDEMO04.rg.json`
>
> **协议红线**：
> 1. 缺字段 ≠ 一致，共享凭据的粗粒度吻合 ≠ 已确认同因，未比对项不计入「一致」也不计入「不一致」（`crates/rgx-cli/src/diff_rg.rs:6-22,123-132,265-276`、`crates/rgx-cli/src/check.rs:7-8`）。
> 2. 本文不虚构 ROBOGUIDE 未验证的接口或字段；未实测的能力一律标「待实测确认」并附验证办法。
> 3. 装载器接受 ≠ 程序可执行：ASCII 装载器注册的程序 `RUN` 即 `ABORTED`（F90③，`docs/rg-accept-rules.md:116-117`、`docs/requirements.md:179-180`）。

---

## 1. RG 现场报告最小 Schema（C1 现行兼容版）

### 1.1 设计原则与兼容性约束

1. **向后兼容既有样本**：必须无损兼容仓内两份 2026-12-08 实测样本 `tests/fixtures/rg_reference/RGXOK01.rg.json` 与 `tests/fixtures/rg_reference/RGXDEMO04.rg.json`，不修改任何已有字段名（`crates/rgx-cli/src/diff_rg.rs:38-70,85-112`）。
2. **缺失即 `None`**：解析层不做反序列化默认值填充，任意字段缺失在内存里就是 `Option::None`，进入「待对拍」态（`crates/rgx-cli/src/diff_rg.rs:33-37`）。
3. **只放 RG 侧实测事实**：`RGXOK01.rg.json:17-24` 与 `RGXDEMO04.rg.json:23-32` 中存在的 `_comment`、`rgx_side`、`verdict` 属历史样本附带注释/记录；新采集的 RG 现场报告不写入 `rgx_side` 与 `verdict`，解析器忽略这三个字段（`crates/rgx-cli/src/diff_rg.rs:85-112` 未读取它们），避免样本自带结论与实时比对结果冲突（详见 §5 第 6 条）。

### 1.2 字段规范表

| 字段路径 | JSON 类型 | 必填 / 可选 | 语义 | 采集机器与采集方式（均对应实测链路） | 样本 / 代码证据 |
|---|---|---|---|---|---|
| `rg_version` | `string` | 必填（元信息） | 采集所用 ROBOGUIDE 版本号（如 `"V9.40179"`） | 装有 ROBOGUIDE 的 Windows 采集机；取自 ROBOGUIDE 安装版本或工位启动信息 | `RGXOK01.rg.json:3`、`docs/rg-accept-rules.md:9`、`diff_rg.rs:40` |
| `workcell` | `string` | 必填（元信息） | 工位名称（如 `"M4_R558_TEST"`） | 同上；采集前须以工位磁盘 `services.txt` + `CURPOS.DG` Hostname 双重钉身份（防端口漂移） | `RGXOK01.rg.json:4`、`docs/golden-schema.md:72-75`、`diff_rg.rs:42` |
| `robot_model` | `string` | 必填（元信息） | 机器人型号标签（如 `"R558"` / `"M-900iB/330L"`） | 同上；通过 `roboguide-mcp` 的 `robot_identity()` 读控制器 `$FEATURE` 并与 `.frw` 交叉对账（冲突时以控制器为准） | `RGXOK01.rg.json:5`、`docs/collab-roboguide-mcp.md:83`、`diff_rg.rs:44` |
| `captured_at` | `string` | 必填（元信息） | 采集日期或 ISO-8601 时间戳（如 `"2026-12-08"`） | 采集机写报告时生成 | `RGXOK01.rg.json:6`、`diff_rg.rs:46` |
| `capture_method` | `string` | 可选（推荐填） | 采集通道链路说明（如 `"FTP STOR UD1:<prog>.LS -> KCL COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE -> SHOW PROG <prog>"`） | 采集脚本固定写入本次实测采用的通道序列 | `RGXOK01.rg.json:7`、`docs/rg-accept-rules.md:11-12` |
| `program` | `string` | 必填（对拍键） | RG 侧看到的程序名（大写，不含 `.LS` 扩展名，如 `"RGXOK01"`） | 同上；向 KCL 发 `SHOW PROG <prog>` 确认注册名；被拒时与 `ASBN-008 file '<prog>'` 一致 | `RGXOK01.rg.json:8`、`RGXDEMO04.rg.json:8,20`、`diff_rg.rs:48` |
| `file` | `string` | 必填（输入定位） | 投递到 `UD1:` 的 `.LS` 文件名（如 `"RGXOK01.LS"`） | 同上；FTP `STOR UD1:<file>` 的实际目标文件名；`diff-rg` 未传 `--ls` 时按此在报告同级目录定位 `.ls` | `RGXOK01.rg.json:9`、`diff_rg.rs:50,741-753` |
| `bytes` | `uint64` | 可选（输入指纹） | 投递到 `UD1:` 的 `.LS` 字节数 | 采集机投递前/投递后对 `.LS` 文件取字节长度；注：属输入文件同一性校验而非装载器语义回执（见 §5 第 2 条） | `RGXOK01.rg.json:10`、`diff_rg.rs:52,342-369` |
| `crlf_only` | `bool` | 可选（待审字段，见 §5） | 上传文件是否纯 CRLF | 采集脚本扫描上传字节得出；**RG 控制器本身不输出此布尔字段**，遇裸 LF 仅在 `COPY` 报 `Error occurred during load`（见 §5 第 1 条） | `RGXOK01.rg.json:11`、`docs/rg-accept-rules.md:40`、`diff_rg.rs:54` |
| `compile` | `object` | 必填（装载器段） | ASCII `.LS` 装载器编译/注册回执对象 | 见下方三个子字段 | `RGXOK01.rg.json:12-16`、`diff_rg.rs:56,62-70` |
| `compile.copy_message` | `string` | 必填（凭证原文） | KCL `COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE` 的回执正文（如 `"Copied UD1:\\RGXOK01.LS to MD:\\RGXOK01.LS"` 或 `"Error occurred during load"`）；与 `asbn[]` 共同构成拒收凭据来源（`diff_rg.rs:446-450`） | 装有 ROBOGUIDE 的 Windows 采集机，经 HTTP KCL 通道执行 `COPY FILE` 抓取原文 | `RGXOK01.rg.json:13`、`RGXDEMO04.rg.json:13`、`docs/rg-accept-rules.md:28-29` |
| `compile.registered` | `bool` | 必填（核心判据） | 程序是否在控制器注册成功（`true` = `SHOW PROG` 报已注册；`false` = 拒收/未注册） | 装有 ROBOGUIDE 的 Windows 采集机，经 HTTP KCL 执行 `SHOW PROG <prog>` 判定 | `RGXOK01.rg.json:14`、`RGXDEMO04.rg.json:14`、`docs/rg-accept-rules.md:30-31` |
| `compile.registered_lines` | `uint64` | 必填（`registered=true` 时 >0；`false` 时 `0`） | `SHOW PROG <prog>` 回报的已注册行数（如 `2`）。**2026-12-08 第二轮实测口径：= `/MN` 语句行数，`END ;` 也计入**（2 条运动+`END ;` ⇒ `Lines: 3`；3 条运动 ⇒ `Lines: 3`） | 同上，取自 `SHOW PROG <prog>` 的 `Lines: N` 字段 | `RGXOK01.rg.json:15`；第二轮实测落卷 `docs/handoff-2026-12-08.md` §4.2（`R2LNS01/R2LNS02`） |
| `asbn` | `string[]` | 条件必填（`compile.registered=false` 时非空；成功时可省略或为空数组 `[]`） | 装载器拒收时控制器日志中的 ASBN 报错行原文列表（如 `["ASBN-009 on line 28, column 5", "ASBN-092 Undefined instruction", "ASBN-008 file 'RGXDEMO04'", "ASBN-002 Error occurred during load"]`） | 装有 ROBOGUIDE 的 Windows 采集机，读取工位 `Robot_1/logfile.txt` 中本次 `COPY` 触发的 `ASBN-*` 行 | `RGXDEMO04.rg.json:17-22`、`docs/rg-accept-rules.md:12,42-45`、`diff_rg.rs:58,91-99` |
| `_comment` / `rgx_side` / `verdict` | 任意 | **历史兼容（解析器忽略）** | 仅见于 2026-12-08 首版两份样本的说明与快照；新采集的 RG 现场报告不再写入 | — | `RGXOK01.rg.json:2,17-24`、`RGXDEMO04.rg.json:2,23-32` |

### 1.3 标准采集链路（装有 ROBOGUIDE 的 Windows 采集机）

实测日期 2026-12-08，已验证于 **ROBOGUIDE V9.40179 + 工位 `M4_R558_TEST`（R558）**（`docs/rg-accept-rules.md:9-12`、`docs/handoff-2026-12-07.md:487-488`）：

1. **投递文件**：将待测 `.LS` 以同名 `<PROG>.LS` 写入 `UD1:`（实测手段：FTP `STOR UD1:<prog>.LS`；若遇 ESET WFP 阻断 FTP 21 端口，走工位磁盘 `Robot_1/UD1/` 直投，见 `docs/golden-schema.md:70-71`、`docs/runbook-bulk-capture.md:152`）。
2. **触发装载器编译**：通过 KCL 执行 `COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE`，原样记录返回文本到 `compile.copy_message`（注：同名 `COPY OVERWRITE` 在历史实测中存在不替换旧程序的风险，见 `docs/runbook-bulk-capture.md:153-154`，重测同一程序前先执行 `DELETE FILE MD:<prog>.tp` 或使用带唯一序号的新程序名）。
3. **核验注册状态与行数**：通过 KCL 执行 `SHOW PROG <prog>`，解析是否注册（`compile.registered`）与 `Lines: N`（`compile.registered_lines`）。
4. **抓取拒收证据**：当 `compile.registered == false` 时，从工位目录 `Robot_1/logfile.txt` 截取本次装载时间戳之后的 `ASBN-*` 行，按出现顺序写入 `asbn[]`。

> **单控制器互斥约束**：本机多工位共用端口 `3002/9099/9000/3080`，同一时刻仅可运行一台虚拟控制器；采集前必须确认 `services.txt` + `CURPOS.DG` Hostname（`docs/golden-schema.md:72-75`）；GUI 崩溃不影响虚拟控制器进程 `frvirtual.exe` 独立提供服务（`docs/runbook-bulk-capture.md:128-131`）。

---

## 2. 五态覆盖矩阵（含凭据排他性）

### 2.1 两层模型、五种状态与四态退出码（不许混用）

自 commit `1b9a036` 起，`rgx diff-rg` 由原三态升级为**五态**（`fields` 层四态 + `gaps` 层一态，真源 `crates/rgx-cli/src/diff_rg.rs:116-155,170-213,547-575`）：

- **第一层 `fields`（两侧均有定义口径的字段，4 态）**：汇总决定 `verdict`（有任意 `不一致` ⇒ `不一致`；否则有任意 `待对拍` **或** `粗粒度吻合` ⇒ `待对拍`；全 `一致` ⇒ `一致`，见 `diff_rg.rs:559-565`）：
  1. **`一致`（`same`）**：两侧都有且值相同；用于 `rg_reject_reason` 时，**仅当全部错因码命中排他凭据**才允许判 `same`（见 §2.4）。
  2. **`不一致`（`differ`）**：两侧都有但值不同，必须同时列出两边原值；用于 `rg_reject_reason` 时，逐码核验中**任意一个**已建映射的错因码在 RG 凭据里找不到对应 token 即判 `differ`。
  3. **`待对拍`（`pending`）**：至少一侧缺失该字段，或 `rg_reject_reason` 中存在尚未建立 RG 凭据映射的错因码（兜底分支 `_ => (&[], false)` 命中时；`cartesian_no_config` 已建映射，不再是此类，`diff_rg.rs:296,489-495`）。
  4. **`粗粒度吻合`（`coarse`）**（`1b9a036` 新增，`diff_rg.rs:123-132,499-506`）：两侧凭据字面上对得上，但只命中了**多因共享**的 ASBN 码（`ASBN-092` / `ASBN-009` / `ASBN-002` / `ASBN-008`）或通用回执正文（`Error occurred during load`）。既不能算 `一致`（会制造已确认同因的假象），也不判 `不一致`（会冤枉 RG）；`--json` 顶层单列 `"coarse"` 计数（`diff_rg.rs:857`），并与 `pending` 共同把整体压到 `verdict == "待对拍"`、退出码 `3`。
- **第二层 `gaps`（1 态）**：
  5. **`未比对缺口`（`gaps` 非空 ⇒ `fully_compared == false`）**：rgx 侧已有明确结论、但当前 RG 现场报告 schema 尚未提供对应字段的检查项（当前为 `rgx check` 的体检结论及逐段明细，`diff_rg.rs:175-179,520-545`）。只要 `gaps` 非空，`fully_compared` 必须为 `false`，含义为 **C1 尚未闭合**。

> **关于 `fully_compared` 恒为 `false` 的定案**：在 RG 现场报告补齐体检分项之前，`fully_compared` 保持且恒为 `false` 是唯一诚实的实现——C1 确实尚未闭合，绝不因传入 `--check` 就自认闭合；配合 `d4d367d` / `1b9a036` 的退出码 `3`，`verdict: "一致"`（仅说明 `fields` 层的已比对字段全一致）与 `fully_compared: false` + `exit_code: 3`（说明 C1 整体未闭合）分工明确，不再自相矛盾。

**四态退出码**（真源 `crates/rgx-cli/src/diff_rg.rs:11-15,182-184,566-574`、`crates/rgx-cli/src/check.rs:11-12,521-525`）：

| 退出码 | 触发条件 | 语义 |
|---|---|---|
| `0` | `differ == 0` **且** `pending == 0` **且** `coarse == 0` **且** `gaps.is_empty()`（`fully_compared == true`） | **全一致且 C1 真闭合** |
| `1` | `differ > 0`（`verdict == "不一致"`） | **存在明确不一致**（无论 `gaps` 是否为空） |
| `2` | 参数缺失/非法、报告或 `.ls` 读不到、JSON 不合法、体检 JSON 缺 `verdict` 或程序名与 RG 报告不匹配（`diff_rg.rs:788-808`） | **用法或输入错** |
| `3` | `differ == 0`，但 `pending > 0` **或** `coarse > 0` **或** `!gaps.is_empty()`（`fully_compared == false`） | **无不一致，但存在待对拍、粗粒度吻合或未比对缺口（C1 未闭合）** |

> **两条硬规则**：
> 1. **只看退出码的 CI 不得把 `3` 当成功**：退出码 `3` 代表仍有字段待对拍、仅有粗粒度吻合或仍有 `gaps` 未比对，只有退出码 `0` 才代表 C1 闭合通过。
> 2. **`coarse` 不许当作已确认**：只命中共享 ASBN 码的 `coarse` 态仅证明「RG 报了兼容这一大类错的通用码」，不证明两侧是同一根因；不得将 `coarse` 折算为 `same`，也不得跳过退出码 `3`。

### 2.2 逐项覆盖矩阵

| 对拍口径（`field`） | 层级 | RG 侧来源 | rgx 侧来源 | 匹配且排他 | 匹配但仅共享凭据 | 两侧冲突 | RG 侧缺 / 无凭据 | rgx 侧缺 / 未建映射 | 证据出处 |
|---|---|---|---|---|---|---|---|---|---|
| 程序名（`program`） | `fields` | `report.program`（`SHOW PROG` / `ASBN-008`） | `facts.program`（从 `.ls` `/PROG` 行读取） | `一致` | — | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | `待对拍`（退出码 `3`） | `diff_rg.rs:305-340,588-592` |
| 字节数（`bytes`） | `fields`（待降级为输入指纹，见 §5.2） | `report.bytes` | `facts.bytes`（`bytes.len()`） | `一致` | — | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | N/A（读 `.ls` 失败退 `2`） | `diff_rg.rs:342-369,599,754-760` |
| 纯 CRLF（`crlf_only`） | `fields`（存在自证嫌疑，见 §5.1） | `report.crlf_only` | `facts.crlf_only`（`\n` 数等于 `\r\n` 数且 `>0`） | `一致` | — | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | N/A（同上） | `diff_rg.rs:371-398,593-600` |
| 装载器是否接受（`rg_loadable`） | `fields` | `report.compile.registered`（`SHOW PROG`） | `facts.rg_loadable`（`rg_compat_bytes_named(bytes, stem).loadable`） | `一致` | — | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | N/A（同上） | `diff_rg.rs:400-436,596,762-769`、`emit.rs:780-1017` |
| 拒收理由是否同因（`rg_reject_reason`，仅双方均为 `false` 时触发） | `fields`（`7e431c0` / `1b9a036` 已接入） | `report.asbn[]` + `report.compile.copy_message` | `facts.rg_loadable_codes[]`（逐码查 `evidence_spec`，见 §2.4） | `一致`（全部命中排他凭据） | **`粗粒度吻合`（`coarse`，退出码 `3`）** | `不一致`（任意已建映射码未命中，退出码 `1`） | `待对拍`（无 `asbn` 且无 `compile`，退出码 `3`） | `待对拍`（无错因码或含未建映射码如 `cartesian_no_config`，退出码 `3`） | `diff_rg.rs:277-299,438-513` |
| 已注册行数（`registered_lines`，仅 `compile.registered=true` 时触发） | `fields`（**已接入 `a0cb40a`**） | `report.compile.registered_lines`（`SHOW PROG` `Lines: N`） | `facts.mn_statements`（`/MN` 语句数，含 `END ;`） | `一致` | — | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | `待对拍`（退出码 `3`） | `diff_rg.rs` 的 `facts_from_ls` + `compare()` ④c；实测见 `docs/handoff-2026-12-08.md` §4.2（`R2LNS01` 3↔3） |
| 体检总结论与逐段明细（`check_verdict` / `check_sections[]`） | `gaps`（未比对缺口；已在 `e8b9f1b` 解析入 `rgx_side.check_sections` 与 `gaps` 逐段点名） | **RG 报告无对应字段** | `--check <rgx-check.json>` 读取 `verdict`、`skipped_sections`、`sections[]`、`program`（程序名不匹配直接退 `2`） | — | — | — | `未比对缺口`（`fully_compared=false`，退出码 `3`） | `未比对缺口`（没给 `--check`，`fully_compared=false`，退出码 `3`） | `diff_rg.rs:520-545,619-673,785-813,883-895`、`check.rs:665-725` |
| 体检分项段级对拍（`reach` / `self_collision` / `tool_collision` + `unresolved`） | **等待 RG 侧数据**（rgx 侧 `sections[]` 已就位，见 §6） | **RG 报告无对应字段** | `rgx check --json` 的 `sections[]` 数组与 `unresolved[]` | — | — | — | 归入 `未比对缺口`（退出码 `3`；§3 补齐后升入 `fields`） | 归入 `未比对缺口`（退出码 `3`） | `check.rs:676-725`、本文 §3 / §6 |

### 2.3 为什么不许把缺字段或粗粒度吻合判成「一致」

这是本仓跨越 `rgx check`、`rgx diff-rg` 与需求文档的统一硬纪律，依据如下：

1. **拿覆盖面冒充一致会直接掩盖真缺陷**：2026-12-08 的实测已证明，离线全绿的 `.ls` 放进 RG 装载器照样因 `/ATTR` 头字段残缺和关节块多 J 同行被拒收（`docs/handoff-2026-12-07.md:499-503`）。若 RG 报告缺失字段时默认判「一致」，空报告 `{}` 也会拿到「一致」，使对拍门禁彻底失效（`crates/rgx-cli/src/diff_rg.rs:9,35-36,177-178`）。
2. **共享 ASBN 码会把异因伪装成同因**：真机样本 `tests/fixtures/rg_reference/RGXDEMO04.rg.json:17-22` 证明，文件名完全匹配、因圆弧被拒的程序，其 `asbn[]` 同时带 `ASBN-008 file 'RGXDEMO04'` 与 `ASBN-002 Error occurred during load`；且 `ASBN-092` 被圆弧/头残缺/GP2/一行多 J 四类共享（`diff_rg.rs:267-272`）。把共享码当同因会制造虚假的高置信度，因此必须单列 `coarse` 并压退出码 `3`。
3. **与「没查 ≠ 查过了没事」同源**：`rgx check` 明确规定缺输入项标 `SKIPPED`、整体最多 `INCOMPLETE`（退出码 `3`），绝不因没跑而报 `PASS`（`crates/rgx-cli/src/check.rs:7-8,514-525`、`docs/program-check.md:34-35`）。`rgx diff-rg` 以同一退出码 `3` 承接 `pending`、`coarse` 与 `gaps` 非空（`diff_rg.rs:566-574`）。
4. **需求层红线**：`docs/requirements.md:152-153` 明确规定，未排上 RG 现场参照数据时，C1/C2/C3 必须处于「待与 RG 对拍」状态，禁止写成「已验」。

### 2.4 凭据排他性（`evidence_spec` 真源表）

当 `compile.registered == false` 且 `rg_loadable == false` 时，`diff-rg` 将 `report.asbn[]` 与 `report.compile.copy_message` 拼合为 RG 凭据文本（`crates/rgx-cli/src/diff_rg.rs:464-468`），对 `facts.rg_loadable_codes` **逐码核验**（不采用「命中一个即全体放行」，`diff_rg.rs:473-535`）。每个错因码的凭据排他性定死如下（代码真源：`crates/rgx-cli/src/diff_rg.rs:284-317`）：

| `rgx` 错因码（`codes[]`） | RG 凭据片段（`tokens`） | 排他性（`exclusive`） | 全部命中时的落态 | 实测依据与反例 |
|---|---|---|---|---|
| `joint_config` | `ASBN-082` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第二轮实测推翻「排他」**：`ASBN-082` 已被四类错共享（`REFTEST.LS` 关节带 `CONFIG`、`R2NOCFG1.LS` 笛卡尔缺 `CONFIG`、`R3EMPTY1.LS` 空位置块、`R3CMT01.LS` `/POS` 注释） |
| `ut_zero` | `ASBN-022` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | 记录里是 `ASBN-022`，但**本轮没实测过 `UT : 0` 的真机拒收**（`crates/rgx-fmt/src/emit.rs:41-42` 只是历史探针）⇒ 先按不排他处理 |
| `arc_c` | `ASBN-092` / `ASBN-009` / `ASBN-002` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | 三码均为多因共享（`RGXDEMO04.rg.json:18-21`、`docs/rg-accept-rules.md:45`） |
| `attr_incomplete` | `ASBN-009` / `ASBN-092` / `ASBN-002` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | 与圆弧等共用 `ASBN-009` + `ASBN-092`（`docs/rg-accept-rules.md:42`） |
| `gp2_unsupported` | `ASBN-038` / `ASBN-092` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第二轮实测**：`T2MOT.LS` 拒收时控制器报 `ASBN-038 Invalid group number`（非先前误记的 `ASBN-092`）⇒ 两个 token 都留 |
| `joint_multi_per_line` | `ASBN-092` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | 与圆弧/头残缺/`END` 带参等共享 `ASBN-092`（`docs/rg-accept-rules.md:43`） |
| `prog_file_mismatch` | `ASBN-008` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **真机反例**：`tests/fixtures/rg_reference/RGXDEMO04.rg.json:8-9,20` 中 `program="RGXDEMO04"` 与 `file="RGXDEMO04.LS"` 完全匹配、实际因圆弧被拒，其 `asbn[]` 第 3 行仍带 `"ASBN-008 file 'RGXDEMO04'"` ⇒ `ASBN-008` 只是报错堆栈的文件上下文行，绝不排他 |
| `bare_lf` | `ASBN-002` / `Error occurred during load` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **真机反例**：`tests/fixtures/rg_reference/RGXDEMO04.rg.json:13,21` 的 `copy_message` 与 `asbn[]` 均含 `"Error occurred during load"`（通用失败尾行）；裸 LF 可能只出 `copy_message` 无 ASBN，故凭据合并了 `compile.copy_message`（`diff_rg.rs:464-468`） |
| `double_cr` / `lone_cr` | `ASBN-002` / `Error occurred during load` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | 2026-12-08 探针实踩双 CR / 孤立 CR（`diff_rg.rs:305`）；同样只有通用尾行可循 |
| `cartesian_no_config` | `ASBN-082` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第二轮实测确认拒收**（`R2NOCFG1.LS`，`ASBN-009 on line 53, column 9` + `ASBN-082`，`docs/rg-accept-rules.md:46`）；与其他三类错共享 `ASBN-082` |
| `empty_position_block` | `ASBN-082` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第三轮受控实验确认拒收**（`R3EMPTY1.LS`，`ASBN-009 on line 41, column 2` + `ASBN-082` 报两遍，`docs/rg-accept-rules.md:47`）；共享 `ASBN-082` |
| `end_with_args` | `ASBN-092` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第三轮受控实验确认拒收**（`R3ENDA01.LS`，`END(0) ;` ⇒ `ASBN-009 on line 27, column 12` + `ASBN-092`，`docs/rg-accept-rules.md:48`）；共享 `ASBN-092` |
| `pos_section_comment` | `ASBN-082` | **不排他（`false`）** | **`粗粒度吻合`（`coarse`，退出码 `3`）** | **第三轮受控实验确认拒收**（`R3CMT01.LS`，`/POS` 内 `!` 注释 ⇒ `ASBN-009 on line 28, column 2` + `ASBN-082`，`docs/rg-accept-rules.md:49`）；注：空 `/POS` 段头（`R3NOPOS1.LS`）实测可装载 |

> **⚠ 2026-12-08 第二/三轮实测结论：在当前「单凭 ASBN 码子串匹配」的判据形态下，「排他凭据」为空集。** `ASBN-082` 现已被四类错共享（`joint_config` / `cartesian_no_config` / `empty_position_block` / `pos_section_comment`），`ASBN-092` 已被五类错共享（含第三轮 `end_with_args`），`ASBN-009/002/008` 本身即多因共享码，`ASBN-022`（UT）与 `ASBN-038`（组号）尚未做反向排他验证。
> ⇒ 拒收理由的实测上限就是「粗粒度吻合」（`coarse`），**绝不许**被读成「同因已确认」。
> **突破该上限的两条路径**（满足其一再把 `exclusive` 打开，不用重写框架）：
> ① 实测确认某个 ASBN 码只由单一错因触发；
> ② 升级为**联合凭据判据**——解析日志里已有的 `ASBN-009 on line N, column M`，把报错行号
> 落回 `.ls` 的段落与位置块类型（`ASBN-082` + 关节块/笛卡尔块/空块/`/POS` 注释行；`ASBN-092` + `/MN` 圆弧行/`END` 带参行/`/ATTR` 段）再定同因。
> 第二/三轮实测恰好均已吐出这种行号（`R2NOCFG1` line 53、`REFTEST` line 38、`T2MOT` line 30、`R3EMPTY1` line 41、`R3ENDA01` line 27、`R3CMT01` line 28）。

**逐码核验裁决优先级**（`crates/rgx-cli/src/diff_rg.rs` 的 `compare()` ④b 段）：
1. rgx 侧无错因码，或 RG 侧既无 `asbn[]` 又无 `compile` ⇒ `Pending`；
2. `unmatched` 非空（任意已建映射码未命中凭据）⇒ `Differ`（退出码 `1`）；
3. `unknown` 非空（存在**尚未建档**的错因码，即 `evidence_spec` 走到兜底分支 `_ => (&[], false)`）⇒ `Pending`（退出码 `3`）；
4. `coarse_hit` 非空（含任意非排他共享码命中）⇒ `Coarse`（退出码 `3`）；
5. 全部错因码均命中排他凭据（`exclusive_hit` 全覆盖）⇒ `Same`。

---

## 3. C1 闭合清单

`docs/requirements.md:141` 定义的 C1 口径是：**同一 `.ls`，rgx 与 RG 的体检结论逐字段一致（`verdict` + 各分项）**。截至 2026-12-08，C1 前半段（装载器接受/拒收）、后半段对拍工具（`rgx diff-rg`）与 `rgx check --json` 段级契约均已落地，但因 RG 报告尚未含体检分项，`fully_compared` 仍恒为 `false`（退出码 `3`）。要使 C1 真正闭合，必须逐项补齐以下缺口：

| # | 缺失项（C1 缺口） | rgx 侧现成字段（真源：`check.rs` + §6 `sections[]` / `emit.rs`） | RG 侧需补齐的报告字段（草案键名） | 归属（谁采 / 谁接） | RG 侧采集方式与可行性状态 | 闭合过门条件（采到什么算过） |
|---|---|---|---|---|---|---|
| 1 | **装载器真实语料矩阵 + 三标尺回归（✅ 装载器层面已闭合 2026-12-08；⚠ 非 C1 闭合）** | `rg_loadable` + `rg_loadable_codes` + `rg_loadable_reasons`（10 条实测规则 + 3 处误拒修复 + `has_cfg` 收紧 + `compat scan` 全落地：`ff4e02a`/`a423a64`/`5259d6a`/`b86048b`/`a6c0a61`/`168897c`） | 现有 §1 schema（`compile.*` + `asbn[]`）；真实矩阵产物见 `docs/rg-accept-rules.md:56-68` 与 `docs/handoff-2026-12-08.md:150-188` | **Lead**（已跑完 99 份真实备份矩阵 + 三标尺）+ **可选后续**（将 `T3A`/`REFTEST`/`T2MOT` 固化入 `tests/fixtures/rg_reference/*.rg.json`） | **已实测完成（快照边界：V9.40179 / `M4_R558_TEST` / `UD1` 全量 99 份真备份）**：`COPY FILE` + `SHOW PROG` + `logfile.txt` 逐份对拍 `rgx compat scan` | **装载器层面已达标**：**99 份真备份矩阵 `tp=50 / tn=49 / 假接受 0 / 假拒收 0`（99/99 一致，`168897c`）**，含三条受控实验新规则（空位置块/`END` 带参/`/POS` `!` 注释）及反例（`R3NOPOS1` 空 `/POS` 可装载）；**⚠ 此项仅证明装载器接受/拒收一致（R8/R9），不代表 C1 体检对拍已闭合（仍缺第 3–5 项）** |
| 2 | **装载器行数对齐（✅ 已闭合 2026-12-08）** | `/MN` 语句数（`facts.mn_statements`，含 `END ;`）；拒收错因码与排他性核验见 §2.4 | `compile.registered_lines`（`Lines: N`） | **Lead**（已实测 + 已接入 `diff_rg.rs`） | **已实测**：`R2LNS01`（2 运动 + `END ;`）⇒ `Lines: 3`；`R2LNS02`（3 运动）⇒ `Lines: 3` ⇒ **`END ;` 计入** | `registered_lines` 已进 `fields`；`R2LNS01` 实测两侧 3 ↔ 3 一致 |
| 3 | **体检分项 ①：可达性与限位（`sections[key="reach"]`）** | `sections[]` 中 `key="reach"` 元素的 `status`、`reason`、`detail.{points, ok, limit, fail, limits_applied, details[]}`（`e0b2f40` / `e8b9f1b` 已就位，见 §6） | `check.reach.{status, points, ok, limit, fail, point_results[]}`（逐点 `P[n]` 的可达/超限/不可达状态及报警码如 `MOTN-017`/`MOTN-018`） | **采集机 / `roboguide-mcp`** 采出 RG 侧逐点可达与限位结果 + **`rg-ds-dev`** 接入 `diff_rg.rs` 段级比对 | **部分已实测、纯静态检验待实测确认**：运动探针法（KAREL `MOVE TO` + `read_alarms` 抓 `MOTN-017`）已在 G13X/330L 实测（`docs/runbook-bulk-capture.md:35-38`、`docs/collab-roboguide-mcp.md:62`）；ROBOGUIDE 内置静态 Reach Check 是否存在无 GUI 导出接口**待实测确认**（见 §4.1 验证办法） | 同一 `.ls`（含可达点、超限点、不可达点）且提供同一机型限位表（`--limits-file`）与帧表（`--frames`）后，`key="reach"` 的 `status` 与逐点 `OK/LIMIT/FAIL` 结论对拍一致 |
| 4 | **体检分项 ②：本体自碰撞（`sections[key="self_collision"]`）** | `sections[]` 中 `key="self_collision"` 元素的 `status`、`reason`、`detail.{samples, pairs_checked, hits[], missing_links}`（`e0b2f40` / `e8b9f1b` 已就位，见 §6） | `check.self_collision.{status, hits[]}`（是否自干涉 + 干涉连杆对/时刻） | **采集机 / 资产侧**（从合法本地 RG 导出目标机型真实连杆 STL 建 `rig.json`，见 `docs/self-collision.md:67`、`docs/program-check.md:82-84`）+ **采集机** 采 RG 碰撞检测结论 + **`rg-ds-dev`** 接入 `diff_rg.rs` | **待实测确认**：ROBOGUIDE 的 Collision Detection（CAD 碰撞检测）能否通过非 GUI 方式或日志导出「哪两节在何时碰撞」**待实测确认**（验证办法：在 `M4_R558_TEST` 启用 Collision Detection 跑一组已知自撞/安全程序，检查工位目录与 `logfile.txt` 是否落盘碰撞日志，或需 `roboguide-mcp` GUI 读结果） | 真实连杆 `rig.json` 就位后，至少 1 组无自撞 + 1 组有自撞程序，`key="self_collision"` 的 `status`（`PASS`/`FAIL`）与 RG 侧一致且 `missing_links` 为空 |
| 5 | **体检分项 ③：刀尖 / 障碍物碰撞（`sections[key="tool_collision"]`）** | `sections[]` 中 `key="tool_collision"` 元素的 `status`、`reason`、`detail.{samples, violation_count, violations[]}`（`e0b2f40` / `e8b9f1b` 已就位，见 §6） | `check.tool_collision.{status, violation_count, hits[]}`（工具/夹具与工位障碍物是否碰撞） | **采集机**（导出工位障碍物网格供 rgx `--obstacle` 使用 + 采 RG 侧碰撞结果）+ **`rg-ds-dev`** 接入 `diff_rg.rs` | **待实测确认**：同第 4 项（RG Collision Detection 的自动化导出路径需在采集机实测验证） | 同一障碍物几何 + 同一工具半径/模型下，至少 1 组清空 + 1 组撞箱程序，`key="tool_collision"` 的 `status` 与 RG 侧一致 |
| 6 | **控制器上下文同步（`unresolved`：PR 与 UF/UT）** | `unresolved[]`、`notes[]`（`check.rs:674-678`）；输入侧已具备 `--pr-table` 与 `--frames`（`check.rs:37-40`） | `context.{pr_table_sha256, frames_sha256, limits_source}`（证明两侧吃的是同一份 `$PR` / `$MNUFRAME` / `$MNUTOOL` / `$PARAM_GROUP`） | **采集机 / `roboguide-mcp`** 用 `read_reg(n,'PR')` 与 `read_var('$MNUFRAME[1,n]')`/`$MNUTOOL[1,n]` 导出文本（`docs/collab-roboguide-mcp.md:34-37,114-120`） | **通道已实测，非零真值待采集机落卷**：`read_reg` / `read_var` 通道已验证，本机 15 工位 `$POSREG` 与帧表全空/全零（`docs/collab-roboguide-mcp.md:42-43,127`） | 含 `PR[n]` 与非零 `UF/UT` 的真实程序，`rgx check --pr-table ... --frames ...` 的 `unresolved` 为空（除真未定义行外），且上下文哈希与 RG 报告一致 |
| 7 | **总体结论与段级覆盖面闭合（`verdict` & `fully_compared`）** | `verdict`、`sections[]`、`failed_sections`、`skipped_sections`（§6）；四态退出码（`d4d367d`）、`check.json` 程序名校验与 `check_sections` 读取（`e8b9f1b`）均已落地 | 由 RG 报告补齐第 3–5 项的 `check.{reach, self_collision, tool_collision}` 后，按 §6 映射表逐段升入 `fields` | **`rg-ds-dev`**（待 RG 侧第 3–5 项到位后，在 `diff_rg.rs::compare()` 将体检三段从 `gaps` 升入 `fields` 做逐段比对） | 依赖第 3–6 项就位 | 对同一 `.ls` 跑 `rgx diff-rg <rg.json> --ls <prog.ls> --check <chk.json>`：`fields`（含装载器与体检三段）全部 `一致`、`gaps == []`、`fully_compared == true`、退出码由 `3` 转为 `0`；**正向可注册样本的 `coarse == 0`**（负向拒收样本在无排他凭据时 `rg_reject_reason` 顶格为 `coarse`，属正常） |

> **未闭合期间的硬规则**：在第 3–5 项未全部进入 RG 现场报告前，任何 `.ls` 的对拍输出都必须保留 `fully_compared: false`、非空 `gaps` 与退出码 `3`，不得宣称 C1 已闭合（`crates/rgx-cli/src/diff_rg.rs:15,177-178,208-211,568-574`）。

---

## 4. C2 / C3 的数据入口草案

> 本节依据仓内已有判据（`docs/acceptance-gates.md`、`docs/reach.md`、`docs/golden-schema.md`、`docs/g15-verdict.md`、`docs/runbook-bulk-capture.md`、`docs/collab-roboguide-mcp.md`）拟定 C2 与 C3 的 RG 侧数据入口；未在 RG 上实测确认的采集能力均标注「待实测确认」并附验证办法。

### 4.1 C2：可达性对拍（对应 G2.2：`≥100` 随机点位，一致率 `≥98%`，不一致项裁定归档）

- **验收判据真源**：`docs/requirements.md:142`、`docs/acceptance-gates.md:31`、`docs/reach.md:3-4,35-43`。
- **rgx 侧现成入口**：`rgx reach [<program.ls>] [--poses 'x,y,z,w,p,r;...'] --model <def> --limits-file <json> [--frames <file>] --json`（`crates/rgx-cli/src/reach.rs`），每点输出四态之一：`OK`（可达且在限位内）/ `LIMIT`（几何可达但全部解超关节限位）/ `FAIL`（几何不可达，带最好残差）/ `ERR`（FK 失败，模型未校准，`docs/reach.md:19-26`）。

#### 需要 RG 侧提供的数据（入口草案：`rgx-reach-ref/v0.1`）

每批次一份 JSON（或 JSONL），由装有 ROBOGUIDE 的 Windows 采集机产出，字段草案如下：

| 字段 | 类型 | 必填 | 语义与证据来源 |
|---|---|---|---|
| `schema_version` | `string` | 必填 | `"rgx-reach-ref/v0.1"` |
| `rg_version` / `workcell` / `robot_model` / `captured_at` | `string` | 必填 | 与 §1 同源；机型身份由 `robot_identity()` 经 `$FEATURE` 确认（`docs/collab-roboguide-mcp.md:83`） |
| `frames` | `object` | 必填 | 本批测试生效的 `uf`、`ut` 编号及对应 `$MNUFRAME` / `$MNUTOOL` 六元组（`docs/collab-roboguide-mcp.md:114-120`） |
| `limits_snapshot` | `object` | 必填 | 控制器 `$PARAM_GROUP[1]` 的单轴 `$LOWER`/`$UPPER` 及（若适用）已知 J2/J3 耦合限位来源（`docs/reach.md:47-56`、`docs/runbook-bulk-capture.md:35-44`） |
| `probe_method` | `string` | 必填 | 标注采集手段：`controller_move_probe`（已实测）或 `rg_reach_check_tool`（待实测） |
| `points[]` | `array` | 必填（`≥100` 点） | 逐点记录，每条包含：`id`、目标 `xyzwpr`（mm/deg）、可选目标 `config`（如 `"N U T, 0, 0, 0"`）、RG 侧判定 `verdict`（`OK` / `LIMIT` / `FAIL`）、RG 侧证据（成功时的回读 `j_deg` + `cfg`；失败时的控制器报警码如 `MOTN-017` 限位超限 / `MOTN-018` 不可达等） |

#### RG 侧采集路径与「待实测确认」项

1. **路径 A（已实测可用的控制器探针法）**：沿用 `scripts/kin_calib_sample.py` / KAREL `MOVE TO` 链路（`docs/runbook-bulk-capture.md:175-184`、`docs/golden-schema.md:81-84`）：
   - 每点先回零位再执行目标笛卡尔运动（`--home-each`），避免上一点姿态污染起点归因（`docs/runbook-bulk-capture.md:180-183`）；
   - 到位则通过 RPC `$MOR_GRP[1].$CURRENT_ANG[n]` 读高精度关节角 + `/MD/CURPOS.DG` 读 `CFG` 与 `Frame#/Tool#`（`docs/collab-roboguide-mcp.md:88-92`），判 `OK`；
   - 未到位则读 `read_alarms` 抓控制器报警码（`docs/collab-roboguide-mcp.md:62`），区分限位拒绝（如 `MOTN-017` ⇒ `LIMIT`）与位置不可达（如 `MOTN-018` 等 ⇒ `FAIL`）。
   - **⚠ 待实测确认 ①**：KAREL 笛卡尔点 `MOVE TO <XYZWPR>` 在目标点几何不可达 vs 单轴超限 vs J2/J3 耦合超限三类情形下，虚拟控制器返回的精确报警码集合与 `arrived` 行为。**验证办法**：在 `M4_R558_TEST` 或 330L 工位上构造 6 个已知点（2 个可达、2 个单轴/耦合超限、2 个超出最大臂展 500mm），执行 KAREL 探针并抓取 `read_alarms` + `ERRALL` 原文建映射表。
2. **路径 B（ROBOGUIDE 内置 Reach Check 工具导出）—— 待实测确认 ②**：
   - ROBOGUIDE GUI 内是否存在 Reach Check 批量校验并将逐点结果导出为文件/COM 对象的能力，**本仓无实测记录，禁止假定存在**。
   - **验证办法**：在装有 ROBOGUIDE V9.40179 的 Windows 机上检查工位菜单/COM 类型库是否存在 Reach Check 接口或结果输出文件；若无无头导出接口，则 C2 统一走路径 A（控制器探针），不阻塞 G2.2。
3. **口径注意**：G2.2 完整语义中「可达 ≠ 无自碰撞」（`docs/reach.md:63-72`），对拍时须明确仅比纯可达+限位，还是把自碰撞单列为独立列，禁止混成单一布尔值。

---

### 4.2 C3：轨迹 / 位姿差分（对应 G1.5 管道可信 + G3.2 关节 ≤0.1° / TCP ≤1mm + G3.3 节拍 ≤7%）

- **验收判据真源**：`docs/requirements.md:143`、`docs/acceptance-gates.md:23,41-42`、`docs/golden-schema.md:1-84`、`docs/g15-verdict.md:1-60`。
- **仓内现成 Schema 与工具**（不另起炉灶，直接复用）：
  - Schema 唯一实现：`crates/rgx-drive/src/golden.rs:13-60`（`rgx-golden/v0.1`），包含 `program`、`robot_model`、`source`、`collected_at`、`samples[{t_ms, j_deg[6]}]`、`profiler{total_s, motion_s, io_wait_s, segments[{line, label, t_s}]}`、`meta`。
  - 组装与校验：`scripts/collect_golden.py` → `rgx golden validate <file>`（`docs/golden-schema.md:3-4,43`）。
  - 差分引擎：`rgx golden diff <a> <b> [joint_tol_deg] [cycle_tol_pct] [--model <def>] [--tcp-gate]`（`crates/rgx-cli/src/main.rs:436-556`），内置运动起始对齐 `rebase_to_onset`、线性插值对齐 `diff_aligned`（空洞 `>250ms` 报 violation），以及可选 FK 转 TCP 位置/姿态差分（门禁 `1.0mm / 0.1°`，`crates/rgx-cli/src/main.rs:516-533`）。

#### 需要 RG 侧提供的数据与硬前置条件

1. **关节角时间序列 `samples[]`**：
   - 现有 `http-kcl` 轮询采样率仅 ~4–5Hz（200–250ms/点），已在 G1.5 实测证伪为转移带不可分辨天花板（`docs/g15-verdict.md:42-48`）。
   - 进入 C3 / G3.2 正式对拍前，RG 侧必须满足两项前置（`docs/g15-verdict.md:49-53`）：① 采样率升级至 **≥20Hz**（或使用 `roboguide-mcp` 的 125Hz Profiler/L10 遥测链路，`docs/requirements.md:77`）；② 整窗覆盖回程/落位不截断，且同程序双跑 `rgx golden diff r1.json r2.json` 先通过 **G0.3 幂等门禁（`DIFF CLEAN`）**。
2. **Profiler 分段节拍 `profiler`**：`total_s`、`motion_s`、`io_wait_s`、`segments[]`（`docs/golden-schema.md:16-19`）。
3. **程序执行载体约束（不可绕过的真机边界）**：
   - ASCII `.LS` 装载器注册的程序 `RUN` 即 `ABORTED`（F90③，`docs/rg-accept-rules.md:116-117`）。
   - 因此，C3 轨迹对拍的 RG 侧输入**不能**直接运行 ASCII `.LS` 注册程序，必须运行等价的 **原生 `.TP` 程序**（已有工位真实备份，或经合法路径生成的 `.TP`）或 **KAREL `.PC` 运动探针**（`docs/golden-schema.md:81-84`）。

#### C3 的「待实测确认」项与验证办法

1. **待实测确认 ①（≥20Hz / 125Hz 采样导出对接 `rgx-golden/v0.1`）**：`roboguide-mcp` 的 125Hz Profiler/L10 遥测导出的时间序列是否同时包含 6 轴关节角（度）与单调递增 `t_ms`，能否无损映射为 `rgx-golden/v0.1` 的 `samples[]` 且通过同程序双跑 G0.3 `DIFF CLEAN`。
   - **验证办法**：在采集机（搬运工位如 `HandlingPRO1`，避开 SpotTool+ 的 MUAP 拦路虎，`docs/golden-schema.md:62-69`）对同一原生 `.TP` 连续采两次，用 `scripts/collect_golden.py` 组装后执行 `rgx golden selfcheck` 与 `rgx golden diff r1.json r2.json 0.1 7.0`，验证两次输出均为 `DIFF CLEAN`。
2. **待实测确认 ②（Profiler 分段节拍自动化导出）**：当前 `scripts/collect_golden.py:16-17` 与 `docs/golden-schema.md:42` 明确记录 Profiler 弹窗导出仍为 GUI 手工步骤（`tp_sm` 扩展 TODO）。
   - **验证办法**：在采集机运行一次 Test-Run → Profiler，确认 ROBOGUIDE 是否在工位目录生成文本/CSV/XML 落盘文件；若有则写纯解析器接入 `collect_golden.py`，若无则明确由 `roboguide-mcp` GUI 自动化接管并记录采集耗时。
3. **待实测确认 ③（`rgx golden diff --tcp-gate` 的时间对齐口径）**：当前 `crates/rgx-cli/src/main.rs:503,514-516` 的 TCP 对比是**按样本下标配对**（`ja[i]` vs `jb[i]`），未做时间插值对齐；当 RG 侧 125Hz 采样栅格与 rgx 侧固定 `--dt` 栅格点数不同时，下标配对会产生虚假 TCP 偏差。
   - **验证办法**：构造两份同轨迹不同采样率（如 50ms vs 8ms）的 `rgx-golden/v0.1` 样本跑 `rgx golden diff --model <def> --tcp-gate`，确认是否误报；若误报，在进入 C3 正式门禁前把 TCP 对比改为共用 `diff_aligned` 插值后的对齐序列。
4. **待实测确认 ④（CNT 混合段误差带分离）**：`rgx` 离线采样当前按 `FINE` 处理 CNT 并标 `blend_ignored`（`docs/program-check.md:50-51,89`），而 `crates/rgx-drive/src/golden.rs` 尚未按段区分 `FINE` 与 `CNT` 混合段（`docs/golden-schema.md:31`）。
   - **验证办法**：先用全 `FINE` 程序跑通 C3 首轮 0.1°/1mm 对拍，再用含 `CNT50`/`CNT100` 的程序采出 RG 侧轨迹，量化转角混合偏离并按 G3.2 单列误差带。

---

## 5. 审 `crates/rgx-cli/src/diff_rg.rs` 的口径（可疑点与不足清单）

> 状态追踪口径（同步至 HEAD `9616ab7` / 第三轮 99 份矩阵 `168897c`）：标注已实施 commit、剩余待办或 `[待实测]`。

1. **`[部分实施 4d69b02 · crlf_only 降级待办]` `crlf_only` 不是 RG 侧真实回报的字段，存在「拿本地自检跟本地自检对拍」的假一致性风险**
   - **已落地（`4d69b02` / `9db7fd7`）**：双 CR（`double_cr`）与孤立 CR（`lone_cr`）检出已落入 `rg_compat_bytes_named()`（`crates/rgx-fmt/src/emit.rs:813-865`）并接入 `diff_rg.rs:304-305` 的 `evidence_spec`。
   - **仍待办**：将 `crlf_only` 从 `diff_rg.rs` 跨引擎对拍 `fields` 降级为输入预检（`diff_rg.rs:389-416,696-703` 仍用旧的 `bare_lf == crlf && bare_lf > 0` 且留在 `fields` 里决定 `verdict`），交 Lead / `rg-ds-dev`。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:53-54,108,304-305,389-416,696-703`；`crates/rgx-fmt/src/emit.rs:813-865`；`docs/rg-accept-rules.md:11-12,40`。

2. **`[部分实施 a0cb40a · bytes 降级待办]` `bytes` 仍留在主对拍 `fields` 里决定 `verdict`，`compile.registered_lines` 已接入对拍**
   - **已落地（`a0cb40a`）**：第二轮真机实测确认 `SHOW PROG` 的 `Lines` = `/MN` 语句数且**含 `END ;`**（`R2LNS01/R2LNS02`，`docs/handoff-2026-12-08.md:125`），`registered_lines` 已升格进 `fields`（`diff_rg.rs:251-252,543-588,668-695`）。
   - **仍待办**：把 `bytes` 从 `fields`（`diff_rg.rs:360-387`）降级为「输入指纹预检」（拿错 `.ls` 文件时直接提示，而不参与 `verdict`），并顺带将 `facts.mn_statements` 透出至 JSON `rgx_side`。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:51-52,68-69,251-252,360-387,543-588,668-695,975`；`docs/handoff-2026-12-08.md:125,137,145`。

3. **`[已实施 d4d367d / 37e84fc / 1b9a036]` 「待对拍」「粗粒度吻合」与「未闭合（`gaps` 非空）」的退出码纪律**
   - **当前进展**：已全部落地。`d4d367d` 落地四态退出码 `0/1/2/3`（对齐 `rgx check`），`37e84fc` 补齐 `DiffReport.exit_code` 字段注释，`1b9a036` 将 `coarse > 0` 一并压入 `verdict == "待对拍"` 与退出码 `3`。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:11-15,182-184,634-649`。

4. **`[已实施 ff4e02a / 4d69b02 / a0cb40a / a423a64 / 5259d6a / 9bca041 / b86048b / 168897c]` `rg_compat_bytes()` 10 条实测硬规则、误拒修复与 99 份真备份矩阵 0 误判**
   - **已落地**：
     - `ff4e02a` / `4d69b02`：补齐 `rg_compat_bytes_named(bytes, file_stem)`、`/ATTR` 13 字段 + `DEFAULT_GROUP`、每 J 独占一行、`GP2:`、`UT : 0`、`P[n:"..."]` 编号截取、双 CR/孤立 CR 与结构化错因码 `codes[]`（同序同长）；
     - `a0cb40a` / `a423a64` / `5259d6a` / `9bca041` / `b86048b`：第二轮实测确认规则 7（笛卡尔块必须带 `CONFIG`）、校正 ASBN 归属、修完全部 3 条复核误拒缺陷（`COMMENT` 含 `DEFAULT_GROUP` / `ut_value` 词边界与注释首行 / `has_j` 空白敏感与 `} ;` 块尾）并收紧 `has_cfg` 不被块内注释误触；
     - `a6c0a61` / `168897c`：新增 `rgx compat scan <dir>` 批扫，并在第三轮 99 份真实备份矩阵中定位补齐规则 8/9/10（空位置块 / `END` 带参数 / `/POS` `!` 注释），复测 **99/99（`tp=50 / tn=49 / 0 假接受 / 0 假拒收`）**（`docs/rg-accept-rules.md:47-68`、`docs/handoff-2026-12-08.md:150-188`）。
   - **剩余边界**：仅装载器层面（R8/R9）在 V9.40179 + `M4_R558_TEST` 快照下过门，不等于 C1 闭合；`UT : 0`（`ASBN-022`）保留历史记录口径、仍 `[待实测]`。

5. **`[已实施 7e431c0 / 1b9a036 / a0cb40a / 168897c · UT:0 待实测]` 双方均判拒收时核验错因码与 RG 凭据，并按凭据排他性区分 `Same` / `Coarse` / `Pending` / `Differ`**
   - **已落地**：`7e431c0` 接入 `rg_loadable_codes` 与 `rg_reject_reason`；`1b9a036` 改为逐码核验、引入 `Coarse` 态与 `--json` `coarse` 计数、合并 `compile.copy_message`；`a0cb40a` 与 `168897c` 按第二/三轮实测补全 `evidence_spec` 全部 14 个错因码映射（含 `empty_position_block` / `end_with_args` / `pos_section_comment`），均标不排他（排他凭据为空集）。
   - **仍 `[待实测]`**：`UT : 0` → `ASBN-022` 尚未在 `M4_R558_TEST` 做真机拒收验证（`docs/rg-accept-rules.md:51-54`）。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:123-154,267-317,456-541,630-649,961`。

6. **`[待办 · 交 rg-ds-dev]` 样本 `RGXDEMO04.rg.json` 内嵌的 `"verdict": "不一致"` 与 `diff-rg` 口径相悖，协议须隔离 RG 报告与对拍结论**
   - **当前进展**：协议 §1.1 已定隔离边界（新采集报告严禁写 `rgx_side` 与 `verdict`）；在 `diff-rg` 检测到输入报告内含历史 `verdict` 时输出非阻塞提示仍待办（交 Lead / `rg-ds-dev` 择机补齐）。
   - **证据**：`tests/fixtures/rg_reference/RGXDEMO04.rg.json:14,27,32`；`crates/rgx-cli/src/diff_rg.rs:85-112`。

7. **`[待办 · 交 rg-ds-dev]` JSON 输出 `fields[]` 语义混用且缺失 `Coarse.why`**
   - **当前进展**：尚未实施，交 `rg-ds-dev` 统一。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:351-357,927-954,1024-1030`。
   - **问题**：① `Pending { missing }` 仍将缺失说明（含 rgx 侧缺失说明）塞进 `fields[].rg`；② `Same` 态下 `rg`/`rgx` 均为 `null`，丢失留痕值；③ `1b9a036` 新增的 `Coarse { rg, rgx, why }` 在人读输出（L1028）打印了 `why`，但在 JSON `fields[]`（L941-952）中被丢弃。
   - **修订方向**：将 `fields[]` 统一为 `{"field", "label", "verdict", "rg", "rgx", "missing", "why"}`（或将 `missing`/`why` 合并为结构化 `"note"` 字段），确保机器消费方无信息损失。

8. **`[已实施 d4d367d / e8b9f1b / 1b9a036 / a0cb40a]` `fully_compared` 与顶层 `verdict` 配套语义，以及 JSON `rgx_side` 结构化暴露体检与错因字段**
   - **当前进展**：已落地。`rgx_side` 已暴露 `rg_loadable_codes`、`check_verdict`、`check_skipped`、`check_sections[]`；顶层暴露 `coarse` 计数；`fully_compared` 在 C1 未闭合前恒为 `false` 并与退出码 `3` 配套。（注：可顺手将 `a0cb40a` 新增的 `mn_statements` 补进 `rgx_side`。）
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:206-212,643-649,961-1001`。

9. **`[已实施 e8b9f1b]` `--check` 程序名一致性校验与 `sections[]` 数组段级解析**
   - **当前进展**：已于 `e8b9f1b` 落地：`diff_rg.rs:723-778` 按 §6 契约解析 `sections[]`（兼容无 `sections[]` 老 JSON）；`diff_rg.rs:892-913` 校验 `check.json` 程序名与 RG 报告一致，不匹配返回退出码 `2` 拒绝混比；`diff_rg.rs:599-617,990-999` 逐段点名输出到 `gaps` 与 `rgx_side.check_sections`。余下仅等 RG 侧补齐体检三段数据（§3 第 3–5 项）后升入 `fields`。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:215-240,590-620,723-778,889-922,990-999`。

10. **`[部分实施 ff4e02a / d4d367d / 7e431c0 · 10.1 待办交 rg-ds-dev]` 程序名提取、`--ls` 文件名校验与 CLI 用法帮助**
    - **10.1** `[待办 · 交 rg-ds-dev]`（小写 `/PROG` 行为 `[待实测]`）：`facts_from_ls()`（`diff_rg.rs:663-667`）仍手工 `strip_prefix("/PROG")` 拿程序名，未复用 `rgx_fmt::ls::LsFile::parse_bytes()`；控制器对小写 `/PROG` 是否自动大写化尚**待实测确认**。
    - **10.2** `[已实施 ff4e02a / 7e431c0]`：`diff_rg.rs:866-873` 已取 `ls_path.file_stem()` 传入 `rg_compat_bytes_named()`，核验 `--ls` 文件名与 `/PROG` 名一致。
    - **10.3** `[已实施 d4d367d]`：`crates/rgx-cli/src/main.rs:103` 的总帮助行与 `crates/rgx-cli/src/diff_rg.rs:779` 的 `run()` 文档注释均已补齐 `[--check <rgx-check.json>]`。

---

## 6. `rgx check --json` 的 `sections` 契约（C1 段级对拍真源）

> 本节冻结 `rgx check --json`（及同源 MCP 工具 `check_program`，已于 commit `e0b2f40` 落地于 `crates/rgx-cli/src/check.rs:495-541,665-725`）的 `sections` 输出契约，供 `rgx diff-rg --check`（已于 `e8b9f1b` 接入消费）做 C1 段级对拍使用。

### 6.1 目标 JSON 形状（数组形态）

```json
{
  "program": "RGXOK01.LS",
  "model": "M-900iB/330L",
  "dt_ms": 50.0,
  "verdict": "INCOMPLETE",
  "exit_code": 3,
  "calibrated": false,
  "sections": [
    {
      "key": "reach",
      "name": "可达性",
      "status": "PASS",
      "reason": null,
      "detail": {
        "points": 4,
        "ok": 4,
        "limit": 0,
        "fail": 0,
        "limits_applied": true,
        "limits_source": "…",
        "details": ["OK    P[1]         joints=[...]"]
      }
    },
    {
      "key": "self_collision",
      "name": "本体碰撞",
      "status": "SKIPPED",
      "reason": "缺 --robot-mesh（连杆网格 ↔ 关节绑定）",
      "detail": {
        "samples": 0,
        "pairs_checked": 0,
        "links_with_mesh": [],
        "missing_links": [],
        "ik_filled_samples": 0,
        "hits": []
      }
    },
    {
      "key": "tool_collision",
      "name": "刀尖碰撞",
      "status": "SKIPPED",
      "reason": "缺 --obstacle（工位障碍物网格）",
      "detail": {
        "samples": 0,
        "violation_count": 0,
        "violations": []
      }
    }
  ],
  "failed_sections": [],
  "skipped_sections": ["本体碰撞", "刀尖碰撞"]
}
```

### 6.2 四条硬契约

1. **旧对象路径 `sections.reach.status` 已失效（不保留双形态）**：
   - `sections` 形状由旧对象 `{ "reach": { ... }, "self_collision": { ... }, "tool_collision": { ... } }` 改为有序数组 `sections[]`（`crates/rgx-cli/src/check.rs:681-687`），固定包含 `reach`、`self_collision`、`tool_collision` 三项，每个元素包含五个顶层键：`key`、`name`、`status`、`reason`、`detail`。
   - **无破坏性消费面复核证据**（2026-12-08 Lead 复核 + 仓内检索证实）：
     - `crates/rgx-cli/src/mcp.rs` 与 `scripts/**` 均不读取 `sections.reach.*` 路径；
     - `crates/rgx-cli/src/validate_chunk.rs:57,338-465` 中的 `sections` 属 `validate-chunk` 独立数据结构，不消费 `check.rs` 的输出；
     - `crates/rgx-cli/tests/check_cli.rs:50-127` 仅按子串检查 `"status":"SKIPPED"`、`"skipped_sections"`、`"violation_count"`、`"hits"`，不依赖 `sections.reach` 对象路径。
   - **消费方索引方式**：按 `sections[i].key` 查表，不依赖数组硬编码下标，也不再读旧路径 `sections.<key>.*`。
2. **状态串沿用大写**：
   - `sections[i].status` 严格取值 `"PASS"` | `"FAIL"` | `"SKIPPED"`，直接复用 `crates/rgx-cli/src/check.rs:71-79` 的 `Status::as_str()`，不引入小写状态串。
   - `sections[i].reason`：当 `status == "SKIPPED"` 时为非空中文原因串（对应原 `skip_reason`）；当 `status == "PASS"` 时为 `null`；当 `status == "FAIL"` 时为 `null` 或一句中文失败摘要（具体错误列表仍在 `detail` 中）。原各段 `detail` 内不再重复输出 `status` 与 `skip_reason`（`check.rs:694-725`）。
3. **段名与 `skipped_sections` / `failed_sections` 的单源派生关系**：
   - 每段的机器键 `key` 与中文名 `name` 固定配对：`("reach", "可达性")`、`("self_collision", "本体碰撞")`、`("tool_collision", "刀尖碰撞")`。
   - 顶层 `skipped_sections` 与 `failed_sections` 均由 `sections[]` 单源派生（`crates/rgx-cli/src/check.rs:503-513`），保证 `sections[i].name`、`skipped_sections`、`failed_sections` 与 `diff-rg` 的 `rgx_side.check_skipped` / `check_sections` 永远同源不漂移。
4. **C1 段级对拍键映射建议（RG 侧待补字段 ↔ `sections[i].key`）**：

| `rgx check --json` 段键（`sections[i].key`） | 中文段名（`name`） | RG 现场报告建议对应路径 | RG 侧当前可采集状态 | 段级对拍落态规则 |
|---|---|---|---|---|
| `reach` | `可达性` | `check.reach`（`status`: `"PASS"\|"FAIL"`，附 `points`/`ok`/`limit`/`fail`/`point_results[]`） | 部分已实测（KAREL 运动探针 + `MOTN-017`）；静态 Reach Check 导出 **`[待实测]`**（验证办法见 §4.1） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status`（及逐点 `OK/LIMIT/FAIL`）判 `一致`/`不一致`；RG 缺 `check.reach` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（纯关节点程序）⇒ 标 `待对拍`（退出码 `3`） |
| `self_collision` | `本体碰撞` | `check.self_collision`（`status`: `"PASS"\|"FAIL"`，附 `hits[]`） | **`[待实测]`**（验证办法见 §3 第 4 项：Collision Detection 日志/导出检查） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status`（`FAIL` 时再核对碰撞连杆对）判 `一致`/`不一致`；RG 缺 `check.self_collision` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（缺 `--robot-mesh`）⇒ 即使 RG 有结果也标 `待对拍`（退出码 `3`），不判 `一致` |
| `tool_collision` | `刀尖碰撞` | `check.tool_collision`（`status`: `"PASS"\|"FAIL"`，附 `violation_count`/`hits[]`） | **`[待实测]`**（验证办法见 §3 第 5 项：Collision Detection 日志/导出检查） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status` 判 `一致`/`不一致`；RG 缺 `check.tool_collision` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（缺 `--obstacle`）⇒ 标 `待对拍`（退出码 `3`），不判 `一致` |

> **段级对拍通用红线**：`sections[i].status == "SKIPPED"` 表示 rgx 侧因缺输入未查该段（`docs/program-check.md:34-35`），在 `diff-rg` 中任何一方缺失或 `SKIPPED` 都归入 `待对拍` 或 `gaps`（触发退出码 `3`），绝不落入 `一致`。
