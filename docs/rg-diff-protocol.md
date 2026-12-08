# 与 ROBOGUIDE 对拍协议（`rgx diff-rg` / C1–C3）

> **本文定位**：将「与 ROBOGUIDE 一致」（`docs/requirements.md:126-153`）落地为可机器判定的接口协议与验收清单，覆盖 **C1（`.ls` 逐字段体检对拍）** 的现行协议、**C2（可达性对拍）** 与 **C3（轨迹/位姿差分）** 的数据入口草案、对现有实现 `crates/rgx-cli/src/diff_rg.rs` 的口径审计，以及 `rgx check --json` 的 `sections` 数组契约。
>
> **上游真源**：
> - 验收口径 C1–C6：`docs/requirements.md:126-153`（§1.11）、`docs/requirements.md:155-180`（§1.15 R8/R9）
> - RG `.LS` 装载器实测规则：`docs/rg-accept-rules.md:1-119`（2026-12-08 本机 V9.40179 + `M4_R558_TEST` 实测）
> - 装载器兼容判定唯一实现：`crates/rgx-fmt/src/emit.rs:761-843`（`rg_compat_bytes`）
> - 对拍 CLI 实现：`crates/rgx-cli/src/diff_rg.rs:1-687`（含 `d4d367d` 四态退出码与 `rgx_side` 体检字段落地）
> - 离线体检实现：`crates/rgx-cli/src/check.rs:1-786`
> - 现存现场报告样本：`tests/fixtures/rg_reference/RGXOK01.rg.json`、`tests/fixtures/rg_reference/RGXDEMO04.rg.json`
>
> **协议红线**：
> 1. 缺字段 ≠ 一致，未比对项不计入「一致」也不计入「不一致」（`crates/rgx-cli/src/diff_rg.rs:6-22`、`crates/rgx-cli/src/check.rs:7-8`）。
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
| `file` | `string` | 必填（输入定位） | 投递到 `UD1:` 的 `.LS` 文件名（如 `"RGXOK01.LS"`） | 同上；FTP `STOR UD1:<file>` 的实际目标文件名；`diff-rg` 未传 `--ls` 时按此在报告同级目录定位 `.ls` | `RGXOK01.rg.json:9`、`diff_rg.rs:50,525-533` |
| `bytes` | `uint64` | 可选（输入指纹） | 投递到 `UD1:` 的 `.LS` 字节数 | 采集机投递前/投递后对 `.LS` 文件取字节长度；注：属输入文件同一性校验而非装载器语义回执（见 §5 第 2 条） | `RGXOK01.rg.json:10`、`diff_rg.rs:52,258-285` |
| `crlf_only` | `bool` | 可选（待审字段，见 §5） | 上传文件是否纯 CRLF | 采集脚本扫描上传字节得出；**RG 控制器本身不输出此布尔字段**，遇裸 LF 仅在 `COPY` 报 `Error occurred during load`（见 §5 第 1 条） | `RGXOK01.rg.json:11`、`docs/rg-accept-rules.md:40`、`diff_rg.rs:54` |
| `compile` | `object` | 必填（装载器段） | ASCII `.LS` 装载器编译/注册回执对象 | 见下方三个子字段 | `RGXOK01.rg.json:12-16`、`diff_rg.rs:56,62-70` |
| `compile.copy_message` | `string` | 必填（凭证原文） | KCL `COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE` 的回执正文（如 `"Copied UD1:\\RGXOK01.LS to MD:\\RGXOK01.LS"` 或 `"Error occurred during load"`） | 装有 ROBOGUIDE 的 Windows 采集机，经 HTTP KCL 通道执行 `COPY FILE` 抓取原文 | `RGXOK01.rg.json:13`、`RGXDEMO04.rg.json:13`、`docs/rg-accept-rules.md:28-29` |
| `compile.registered` | `bool` | 必填（核心判据） | 程序是否在控制器注册成功（`true` = `SHOW PROG` 报已注册；`false` = 拒收/未注册） | 装有 ROBOGUIDE 的 Windows 采集机，经 HTTP KCL 执行 `SHOW PROG <prog>` 判定 | `RGXOK01.rg.json:14`、`RGXDEMO04.rg.json:14`、`docs/rg-accept-rules.md:30-31` |
| `compile.registered_lines` | `uint64` | 必填（`registered=true` 时 >0；`false` 时 `0`） | `SHOW PROG <prog>` 回报的已注册行数（如 `2`） | 同上，取自 `SHOW PROG <prog>` 的 `Lines: N` 字段 | `RGXOK01.rg.json:15`、`RGXDEMO04.rg.json:15`、`docs/rg-accept-rules.md:31` |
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

## 2. 三态覆盖矩阵

### 2.1 两层模型、四种状态与四态退出码（不许混用）

`rgx diff-rg` 将对拍结果拆成两层（`crates/rgx-cli/src/diff_rg.rs:17-22,158-196`）：

- **第一层 `fields`（两侧均有定义口径的字段）**：每个字段落入三态之一，汇总决定 `verdict`（有任意 `不一致` ⇒ `不一致`；否则有任意 `待对拍` ⇒ `待对拍`；全 `一致` ⇒ `一致`，见 `diff_rg.rs:378-392`）：
  - **`一致`（`same`）**：RG 侧与 rgx 侧均有该字段且值相同。
  - **`不一致`（`differ`）**：RG 侧与 rgx 侧均有该字段但值不同，必须同时列出两边原值。
  - **`待对拍`（`pending`）**：至少一侧缺失该字段（例如 RG 报告未采该字段，或 rgx 侧读不出该字段）。
- **第二层 `gaps`（`未比对缺口`）**：rgx 侧已有明确结论、但当前 RG 现场报告 schema 尚未提供对应字段的检查项（当前为 `rgx check` 的体检结论及跳过的段，`diff_rg.rs:163-167,354-376`）。只要 `gaps` 非空，`fully_compared` 必须为 `false`，含义为 **C1 尚未闭合**。

> **关于 `fully_compared` 恒为 `false` 的定案**：在 RG 现场报告补齐体检分项之前，`fully_compared` 保持且恒为 `false` 是唯一诚实的实现——C1 确实尚未闭合，绝不因传入 `--check` 就自认闭合；配合 `d4d367d` 落地的退出码 `3`，`verdict: "一致"`（仅说明 `fields` 层的已比对字段一致）与 `fully_compared: false` + `exit_code: 3`（说明 C1 整体未闭合）分工明确，不再自相矛盾。

**四态退出码**（已在 `d4d367d` 与 `rgx check` 对齐，真源 `crates/rgx-cli/src/diff_rg.rs:11-15,393-401`、`crates/rgx-cli/tests/diff_rg_cli.rs:84-210`、`crates/rgx-cli/src/check.rs:11-12,423-427`）：

| 退出码 | 触发条件 | 语义 |
|---|---|---|
| `0` | `differ == 0` **且** `pending == 0` **且** `gaps.is_empty()`（`fully_compared == true`） | **全一致且 C1 真闭合** |
| `1` | `differ > 0`（`verdict == "不一致"`） | **存在明确不一致**（无论 `gaps` 是否为空） |
| `2` | 参数缺失/非法、报告或 `.ls` 读不到、JSON 不合法、体检 JSON 缺 `verdict` | **用法或输入错** |
| `3` | `differ == 0`，但 `pending > 0` **或** `!gaps.is_empty()`（`fully_compared == false`） | **无不一致，但存在待对拍或未比对缺口（C1 未闭合）** |

> **CI 硬规则**：**只看退出码的 CI 不得把 `3` 当成功**。退出码 `3` 明确代表「仍有字段待对拍或仍有 `gaps` 未比对，C1 尚未闭合」；只有退出码 `0` 才代表 C1 闭合通过。

### 2.2 逐项覆盖矩阵

| 对拍口径（`field`） | 层级 | RG 侧来源 | rgx 侧来源 | 两侧都有且相等 | 两侧都有但不等 | RG 侧缺字段 | rgx 侧缺字段 | 证据出处 |
|---|---|---|---|---|---|---|---|---|
| 程序名（`program`） | `fields` | `report.program`（`SHOW PROG` / `ASBN-008`） | `facts.program`（从 `.ls` `/PROG` 行读取） | `一致` | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | `待对拍`（退出码 `3`） | `diff_rg.rs:221-256,415-419` |
| 字节数（`bytes`） | `fields`（待降级为输入指纹，见 §5.2） | `report.bytes` | `facts.bytes`（`bytes.len()`） | `一致` | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | N/A（读取 `.ls` 失败直接退出码 `2`） | `diff_rg.rs:258-285,425,538-544` |
| 纯 CRLF（`crlf_only`） | `fields`（存在自证嫌疑，见 §5.1） | `report.crlf_only` | `facts.crlf_only`（`\n` 数等于 `\r\n` 数且 `>0`） | `一致` | `不一致`（退出码 `1`） | `待对拍`（退出码 `3`） | N/A（同上） | `diff_rg.rs:287-314,420-426` |
| 装载器是否接受（`rg_loadable`） | `fields` | `report.compile.registered`（`SHOW PROG` 注册结果） | `facts.rg_loadable`（`rgx_fmt::emit::rg_compat_bytes().loadable`） | `一致` | `不一致`（退出码 `1`，输出 `registered` 与 `rg_loadable_reasons`） | `待对拍`（退出码 `3`） | N/A（同上） | `diff_rg.rs:316-352,422,427-428`、`emit.rs:761-843` |
| 已注册行数（`registered_lines`） | **未接入**（当前仅透传打印，见 §5.2） | `report.compile.registered_lines`（`SHOW PROG` `Lines: N`） | 现未采集（可取自 `LsFile::parse_bytes` `/MN` 行数，待实测确认 `END ;` 计数口径） | 待接入 | 待接入 | 待接入 | 待接入 | `diff_rg.rs:68-69,619,663-665`、`docs/rg-accept-rules.md:31` |
| 拒收错因码（`asbn`） | **未接入**（当前仅透传打印，见 §5.5） | `report.asbn[]`（`Robot_1/logfile.txt`） | `facts.rg_loadable_reasons[]`（文本原因，尚无结构化错因码） | 待接入 | 待接入 | 待接入 | 待接入 | `diff_rg.rs:58,615,682-684`、`RGXDEMO04.rg.json:17-22` |
| 体检总结论与跳过段（`check_verdict` / `check_skipped`） | `gaps`（未比对缺口；已在 `d4d367d` 暴露至 JSON `rgx_side`） | **RG 报告无对应字段** | `--check <rgx-check.json>` 读取 `verdict` + `skipped_sections` | — | — | `未比对缺口`（`fully_compared=false`，退出码 `3`） | `未比对缺口`（`fully_compared=false`，退出码 `3`，提示未给 `--check`） | `diff_rg.rs:354-376,440-457,630-631`、`check.rs:566-617` |
| 体检分项（`sections[]`：`reach` / `self_collision` / `tool_collision` + `unresolved`） | **未接入**（段级契约见 §6，待 `rg-ds-dev` 接入，见 §3、§5.9） | **RG 报告无对应字段** | `rgx check --json` 的 `sections[]` 数组与 `unresolved[]`（见 §6） | — | — | 归入 `未比对缺口`（退出码 `3`；§3 补齐后升入 `fields`） | 归入 `未比对缺口`（退出码 `3`） | `check.rs:577-613`、`diff_rg.rs:440-457`、本文 §6 |

### 2.3 为什么不许把缺字段判成「一致」

这是本仓跨越 `rgx check`、`rgx diff-rg` 与需求文档的统一硬纪律，依据如下：

1. **拿覆盖面冒充一致会直接掩盖真缺陷**：2026-12-08 的实测已证明，离线全绿的 `.ls` 放进 RG 装载器照样因 `/ATTR` 头字段残缺和关节块多 J 同行被拒收（`docs/handoff-2026-12-07.md:499-503`）。若 RG 报告缺失字段时默认判「一致」，空报告 `{}` 也会拿到「一致」，使对拍门禁彻底失效（`crates/rgx-cli/src/diff_rg.rs:9,35-36,165-166`）。
2. **与「没查 ≠ 查过了没事」同源**：`rgx check` 明确规定缺输入项标 `SKIPPED`、整体最多 `INCOMPLETE`（退出码 `3`），绝不因没跑而报 `PASS`（`crates/rgx-cli/src/check.rs:7-8,416-427`、`docs/program-check.md:34-35`）。`rgx diff-rg` 在 `d4d367d` 已与同一退出码语义对齐：`待对拍` 与 `gaps` 非空均返退出码 `3`（`diff_rg.rs:393-401`）。
3. **需求层红线**：`docs/requirements.md:152-153` 明确规定，未排上 RG 现场参照数据时，C1/C2/C3 必须处于「待与 RG 对拍」状态，禁止写成「已验」。因此，**缺 RG 字段 = `待对拍` 或 `未比对缺口`**，不可归并进 `一致`，也不可反过来冤枉 RG 判成 `不一致`（`crates/rgx-cli/src/diff_rg.rs:356-358`）。

---

## 3. C1 闭合清单

`docs/requirements.md:141` 定义的 C1 口径是：**同一 `.ls`，rgx 与 RG 的体检结论逐字段一致（`verdict` + 各分项）**。截至 2026-12-08，C1 仅打通了前半段（`rgx emit ls` 产出 → RG 装载器接受/拒收对拍，`docs/requirements.md:155-180`），`rgx diff-rg` 的 `fully_compared` 仍恒为 `false`（退出码 `3`）。要使 C1 真正闭合，必须逐项补齐以下缺口：

| # | 缺失项（C1 缺口） | rgx 侧现成字段（真源：`check.rs` + 本文 §6 `sections[]` / `emit.rs`） | RG 侧需补齐的报告字段（草案键名） | 归属（谁采 / 谁接） | RG 侧采集方式与可行性状态 | 闭合过门条件（采到什么算过） |
|---|---|---|---|---|---|---|
| 1 | **装载器三标尺 + 正负样本回归** | `rg_loadable` + `rg_loadable_reasons` | 现有 §1 schema（`compile.*` + `asbn[]`） | **采集机**（补采 `T3A.LS` / `REFTEST.LS` / `T2MOT.LS` 的 `.rg.json`）+ **`rg-ds-dev`**（补全 `rg_compat_bytes()` 规则，见 §5.4） | **已实测可行**：FTP/UD1 + KCL `COPY FILE` + `SHOW PROG` + `logfile.txt`（`docs/rg-accept-rules.md:11-12,106-112`） | 至少 5 份 `.ls`（`RGXOK01`、`RGXDEMO04`、`T3A`、`REFTEST`、`T2MOT`）跑 `rgx diff-rg`，`rg_loadable` 5/5 `一致`；且 `RGXOK01` 与 `T3A` 的 `registered_lines` 对齐 |
| 2 | **装载器行数与拒收错因对齐** | `/MN` 语句数（`LsFile::parse_bytes`）+ 规则错因分类码（待 `rg-ds-dev` 新增） | `compile.registered_lines`（已有）+ `asbn[]`（已有） | **`rg-ds-dev`**（接入 `diff_rg.rs`）+ **采集机**（核对 `END ;` 是否计入 `Lines`） | `Lines` 口径**待实测确认**：在 `M4_R558_TEST` 上对同一程序增删末尾 `END ;` 执行 `SHOW PROG`，确认 `Lines` 是纯运动行数还是含 `END` | `registered_lines` 进入 `fields` 且正向样本 100% 一致；拒收样本的 `asbn` 主错因（如 `ASBN-082` / `ASBN-092`）与 rgx 错因码一一映射无错配 |
| 3 | **体检分项 ①：可达性与限位（`sections[key="reach"]`）** | `sections[]` 中 `key="reach"` 元素的 `status`、`reason`、`detail.{points, ok, limit, fail, limits_applied, details[]}`（§6） | `check.reach.{status, points, ok, limit, fail, point_results[]}`（逐点 `P[n]` 的可达/超限/不可达状态及报警码如 `MOTN-017`/`MOTN-018`） | **采集机 / `roboguide-mcp`** 采出 RG 侧逐点可达与限位结果 + **`rg-ds-dev`** 接入 `diff_rg.rs` 段级比对 | **部分已实测、纯静态检验待实测确认**：运动探针法（KAREL `MOVE TO` + `read_alarms` 抓 `MOTN-017`）已在 G13X/330L 实测（`docs/runbook-bulk-capture.md:35-38`、`docs/collab-roboguide-mcp.md:62`）；ROBOGUIDE 内置静态 Reach Check 是否存在无 GUI 导出接口**待实测确认**（见 §4.1 验证办法） | 同一 `.ls`（含可达点、超限点、不可达点）且提供同一机型限位表（`--limits-file`）与帧表（`--frames`）后，`key="reach"` 的 `status` 与逐点 `OK/LIMIT/FAIL` 结论对拍一致 |
| 4 | **体检分项 ②：本体自碰撞（`sections[key="self_collision"]`）** | `sections[]` 中 `key="self_collision"` 元素的 `status`、`reason`、`detail.{samples, pairs_checked, hits[], missing_links}`（§6） | `check.self_collision.{status, hits[]}`（是否自干涉 + 干涉连杆对/时刻） | **采集机 / 资产侧**（从合法本地 RG 导出目标机型真实连杆 STL 建 `rig.json`，见 `docs/self-collision.md:67`、`docs/program-check.md:82-84`）+ **采集机** 采 RG 碰撞检测结论 + **`rg-ds-dev`** 接入 `diff_rg.rs` | **待实测确认**：ROBOGUIDE 的 Collision Detection（CAD 碰撞检测）能否通过非 GUI 方式或日志导出「哪两节在何时碰撞」**待实测确认**（验证办法：在 `M4_R558_TEST` 启用 Collision Detection 跑一组已知自撞/安全程序，检查工位目录与 `logfile.txt` 是否落盘碰撞日志，或需 `roboguide-mcp` GUI 读结果） | 真实连杆 `rig.json` 就位后，至少 1 组无自撞 + 1 组有自撞程序，`key="self_collision"` 的 `status`（`PASS`/`FAIL`）与 RG 侧一致且 `missing_links` 为空 |
| 5 | **体检分项 ③：刀尖 / 障碍物碰撞（`sections[key="tool_collision"]`）** | `sections[]` 中 `key="tool_collision"` 元素的 `status`、`reason`、`detail.{samples, violation_count, violations[]}`（§6） | `check.tool_collision.{status, violation_count, hits[]}`（工具/夹具与工位障碍物是否碰撞） | **采集机**（导出工位障碍物网格供 rgx `--obstacle` 使用 + 采 RG 侧碰撞结果）+ **`rg-ds-dev`** 接入 `diff_rg.rs` | **待实测确认**：同第 4 项（RG Collision Detection 的自动化导出路径需在采集机实测验证） | 同一障碍物几何 + 同一工具半径/模型下，至少 1 组清空 + 1 组撞箱程序，`key="tool_collision"` 的 `status` 与 RG 侧一致 |
| 6 | **控制器上下文同步（`unresolved`：PR 与 UF/UT）** | `unresolved[]`、`notes[]`（`check.rs:575-579`）；输入侧已具备 `--pr-table` 与 `--frames`（`check.rs:37-40`） | `context.{pr_table_sha256, frames_sha256, limits_source}`（证明两侧吃的是同一份 `$PR` / `$MNUFRAME` / `$MNUTOOL` / `$PARAM_GROUP`） | **采集机 / `roboguide-mcp`** 用 `read_reg(n,'PR')` 与 `read_var('$MNUFRAME[1,n]')`/`$MNUTOOL[1,n]` 导出文本（`docs/collab-roboguide-mcp.md:34-37,114-120`） | **通道已实测，非零真值待采集机落卷**：`read_reg` / `read_var` 通道已验证，本机 15 工位 `$POSREG` 与帧表全空/全零（`docs/collab-roboguide-mcp.md:42-43,127`） | 含 `PR[n]` 与非零 `UF/UT` 的真实程序，`rgx check --pr-table ... --frames ...` 的 `unresolved` 为空（除真未定义行外），且上下文哈希与 RG 报告一致 |
| 7 | **总体结论与段级覆盖面闭合（`verdict` & `fully_compared`）** | `verdict`（`PASS`/`FAIL`/`INCOMPLETE`）、`sections[]`、`failed_sections`、`skipped_sections`（§6）；四态退出码 `0/1/2/3` 已于 `d4d367d` 落地 | 由 RG 报告补齐第 3–5 项的 `check.{reach, self_collision, tool_collision}` 后，按 §6 映射表逐段升入 `fields` | **`rg-ds-dev`**（升级 `diff_rg.rs` 按 §6 `sections[]` 数组做段级对拍 + 校验 `check.json` 的 `program` 与报告一致，见 §5.9） | 依赖第 3–6 项就位 | 对同一 `.ls` 跑 `rgx diff-rg <rg.json> --ls <prog.ls> --check <chk.json>`：`fields`（含装载器与体检三段）全部 `一致`、`gaps == []`、`fully_compared == true`、退出码由 `3` 转为 `0` |

> **未闭合期间的硬规则**：在第 3–5 项未全部进入 RG 现场报告前，任何 `.ls` 的对拍输出都必须保留 `fully_compared: false`、非空 `gaps` 与退出码 `3`，不得宣称 C1 已闭合（`crates/rgx-cli/src/diff_rg.rs:15,165-166,191-192,395-401`）。

---

## 4. C2 / C3 的数据入口草案

> 本节依据仓内已有判据（`docs/acceptance-gates.md`、`docs/reach.md`、`docs/golden-schema.md`、`docs/g15-verdict.md`、`docs/runbook-bulk-capture.md`、`docs/collab-roboguide-mcp.md`）拟定 C2 与 C3 的 RG 侧数据入口；未在 RG 上实测确认的采集能力均标注「待实测确认」并附验证办法。

### 4.1 C2：可达性对拍（对应 G2.2：`≥100` 随机点位，一致率 `≥98%`，不一致项裁定归档）

- **验收判据真源**：`docs/requirements.md:142`、`docs/acceptance-gates.md:31`、`docs/reach.md:3-4,35-43`。
- **rgx 侧现成入口**：`rgx reach [<program.ls>] --poses 'x,y,z,w,p,r;...' --model <def> --limits-file <json> --json`（`crates/rgx-cli/src/reach.rs:48-120`），每点输出四态之一：`OK`（可达且在限位内）/ `LIMIT`（几何可达但全部解超关节限位）/ `FAIL`（几何不可达，带最好残差）/ `ERR`（FK 失败，模型未校准，`docs/reach.md:19-26`）。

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

> 状态标口径三选一：`[已实施 d4d367d]` / `[待办 · 交 rg-ds-dev]` / `[待实测]`。以下 10 条均基于 `crates/rgx-cli/src/diff_rg.rs`、`crates/rgx-fmt/src/emit.rs`、`crates/rgx-cli/src/check.rs` 与 `crates/rgx-cli/src/main.rs` 逐行核对。

1. **`[待办 · 交 rg-ds-dev]` `crlf_only` 不是 RG 侧真实回报的字段，存在「拿本地自检跟本地自检对拍」的假一致性风险**
   - **归属**：交 Lead / `rg-ds-dev` 落地。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:53-54,108,287-314,420-426`；`docs/rg-accept-rules.md:11-12,40`。
   - **问题**：RG 的 FTP `STOR` + KCL `COPY FILE` + `SHOW PROG` 链路并不输出 `crlf_only` 布尔值（遇裸 LF 仅在 `COPY` 报 `Error occurred during load`）。现有样本里的 `crlf_only: true` 是采集脚本对上传文件的本地检查结果，`diff-rg` 再算一遍本地 `.ls` 的行尾去跟它比，属于同源复算而非跨引擎对拍。此外，`diff_rg.rs:420-426` 用 `bare_lf == crlf && bare_lf > 0`（变量名 `bare_lf` 实际统计全部 `\n`），遇到 2026-12-08 实际踩过的「双 CR（`\r\r\n`）」（`docs/handoff-2026-12-07.md:507`）仍会判 `crlf_only = true`。
   - **修订方向**：将 `crlf_only` 从跨引擎对拍结论字段降级为输入校验项（或仅在 `bytes` 同级的输入预检段核对），并把双 CR（`\r\r\n`）与孤立 `\r` 纳入行尾异常检测；装载器对 LF 的真实反应已由 `compile.registered` 承载。

2. **`[待实测]` `bytes` 被放在主对拍 `fields` 里决定 `verdict`，而 RG 真正回执的 `compile.registered_lines` 却未参与比对**
   - **归属**：先由采集机实测确认 `SHOW PROG` 的 `Lines` 是否包含末尾 `END ;`；口径定稿后交 `rg-ds-dev` 实现。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:51-52,68-69,258-285,619,663-665`；`crates/rgx-cli/tests/diff_rg_cli.rs:87-91`。
   - **问题**：`bytes` 只是输入 `.ls` 文件的字节数（属于「两边是不是拿了同一份输入文件」的前置指纹校验，单测 `diff_rg_cli.rs:87-91` 甚至需要手工改写 fixture 的 `bytes` 才能跑过）；相反，`SHOW PROG` 真实返回的 `compile.registered_lines`（`RGXOK01.rg.json:15` 的 `2`）只在打印和 JSON `rg_report` 里透传，没有与 rgx 侧 `/MN` 行数对拍——若 RG 注册成功但静默漏编了一行运动语句，`diff-rg` 完全抓不出来。
   - **修订方向**：把 `bytes` 明确区分为「输入文件一致性预检（不匹配时直接提示拿错了 `.ls` 文件）」；在 `M4_R558_TEST` 上对同一程序增删末尾 `END ;` 实测 `SHOW PROG` 的 `Lines` 计数规则后，把 `compile.registered_lines` 升格进 `fields` 与 rgx 读面 `/MN` 行数对拍。

3. **`[已实施 d4d367d]` 「待对拍（`pending > 0`）」与「未闭合（`gaps` 非空）」的退出码均为 `0`，与文件头文档注释及 `rgx check` 退出码纪律冲突**
   - **实施状态**：已于 commit `d4d367d` 由 Lead 落地，四态退出码对齐 `rgx check`（`0` = `fields` 全一致且 `fully_compared == true`；`1` = 有不一致；`2` = 用法/输入错；`3` = 无不一致但有待对拍或缺口）；`crates/rgx-cli/tests/diff_rg_cli.rs:84-210` 测试已同步。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:11-15,393-401,686`；`crates/rgx-cli/tests/diff_rg_cli.rs:84-127,159-210`；`crates/rgx-cli/src/check.rs:11-12,423-427`。
   - **顺带注记**：`crates/rgx-cli/src/diff_rg.rs:170` 的 `DiffReport::exit_code` 字段注释仍残留旧文案 `/// 退出码：0 一致 / 1 不一致。`，可在下一笔改动顺手更新为四态说明。

4. **`[待办 · 交 rg-ds-dev]` `rg_loadable` 依赖的 `rg_compat_bytes()` 未覆盖 `docs/rg-accept-rules.md` 全部硬规则，且存在一处真实解析 Bug 与一处假拒风险**
   - **归属**：交 `rg-ds-dev` 落地（其中子项 4.3「笛卡尔缺 `CONFIG` 的 RG 装载行为」需采集机 `[待实测]` 后定档）。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:25,422`；`crates/rgx-fmt/src/emit.rs:483-488,685-690,761-843`；`docs/rg-accept-rules.md:38-45,104-112`。
   - **问题**：
     1. **漏判 4 条已实测拒收规则**：`rg_compat_bytes(bytes: &[u8])` 只查了 CRLF、`/MN` 圆弧 `C`、关节块带 `CONFIG`，**未查**规则 2（`/PROG` 名 == 文件名，函数签名根本没传文件名，`diff_rg.rs` 也没补查）、规则 3（`/ATTR` 13 个必选头字段 + `DEFAULT_GROUP = 1,*,*,*,*`）、规则 4（关节块每个 J 独占一行）、标尺 `T2MOT.LS` 的 `GP2:` 外部轴块，也未查 `UT : 0`（`ASBN-022`）。导致这些被 RG 拒收的 `.ls` 会被 `diff-rg` 的 rgx 侧误判为 `rg_loadable = true`。
     2. **带注释位置块 `P[n:"..."]` 解析漏检 Bug**：`emit.rs:813-814` 用 `t.strip_prefix("P[").and_then(|rest| rest.split(']').next())` 后直接 `num.parse::<u32>().ok()`。当 `.ls` 含带注释的点位（如 `P[1:"HOME"]{`，`emit.rs:688` 自己就会生成该形态）时，`num` 为 `1:"HOME"`，`parse::<u32>()` 返回 `None`，整个位置块直接跳过 `CONFIG` 检查。
     3. **笛卡尔块缺 `CONFIG` 被当成不可装载（潜在假拒，`[待实测]`）**：`emit.rs:829-833` 把「笛卡尔块没有 `CONFIG`」直接推入 `reasons`，令 `loadable = false`；但 `emit.rs:485` 与 `emit.rs:831` 自己说明「控制器装载行为未核实 / RG 会按默认位姿装载」，尚无实测表明 RG 装载器会拒收该形态。将姿态风险告警混入 `loadable` 布尔值，一旦 RG 实测接受缺 `CONFIG` 的笛卡尔块，就会在 `diff-rg` 里触发假不一致。
     4. **混杂裸 LF 时按 `\r\n` 拆行失效**：`emit.rs:775` 用 `text.split("\r\n")` 拆行，遇到裸 LF 文件时多行合并成一个 `&str`，后续 `/MN` 与 `/POS` 逐行检测全部漏报（只剩 CRLF 那一条原因）。
   - **修订方向**：补齐 `rg_compat_bytes` 对 `/ATTR`、每 J 独占一行、`GP2:`、`UT : 0` 及按 `split('\n')` 拆行的检查；修复 `P[n:"..."]` 编号截取（在 `:` 或 `]` 处截断）；在 `diff_rg.rs` 增加 `ls_path` 文件名 stem 与 `/PROG` 名一致性校验；将「笛卡尔缺 `CONFIG`」在 `M4_R558_TEST` 实测后再决定归入 `reasons`（硬拒）还是 `warnings`（告警）。

5. **`[待办 · 交 rg-ds-dev]` 当 `registered == false` 且 `rg_loadable == false` 时，不校验 `asbn` 与 `rg_loadable_reasons` 是否指向同一错因，存在「双假一致」漏洞**
   - **归属**：交 `rg-ds-dev` 落地。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:57-58,326-332,615,682-684`；`tests/fixtures/rg_reference/RGXDEMO04.rg.json:14,17-22,27-30`。
   - **问题**：只要两边都是 `false`，`diff_rg.rs:327` 就直接判 `rg_loadable` 为 `一致`。如果 RG 因 `ASBN-082`（关节块带 CONFIG）拒收，而 rgx 侧因「笛卡尔缺 CONFIG」或误判别的规则返回 `false`，两边理由风马牛不相及，却会拿到 `一致`。
   - **修订方向**：在 `rg_compat_bytes()` 中为每条原因配结构化错因码（如 `arc_c` / `bare_lf` / `joint_config` / `attr_incomplete` / `prog_file_mismatch` / `gp2_unsupported`），在 `diff_rg.rs` 增加「拒收错因码 ↔ `asbn[]`」一致性比对（双方均为 `false` 时启用）。

6. **`[待办 · 交 rg-ds-dev]` 样本 `RGXDEMO04.rg.json` 内嵌的 `"verdict": "不一致"` 与 `diff-rg` 口径相悖，协议须隔离 RG 报告与对拍结论**
   - **归属**：协议 §1.1 已定隔离边界；在 `diff-rg` 中检测报告内含历史 `verdict` 时输出非阻塞提示交 Lead / `rg-ds-dev` 择机补齐。
   - **证据**：`tests/fixtures/rg_reference/RGXDEMO04.rg.json:14,27,32`；`crates/rgx-cli/src/diff_rg.rs:85-112`。
   - **问题**：`RGXDEMO04.rg.json` 中 RG 侧 `compile.registered = false`，rgx 侧 `rg_loadable = false`——两侧对「含圆弧装不进 RG」的判定其实是**一致**的，但样本末尾写着 `"verdict": "不一致"`（把「程序未通过装载」写成了「对拍不一致」）。虽然 `diff_rg.rs` 当前忽略样本里的 `verdict` 与 `rgx_side`，但会误导人工阅读者与后续写采集脚本的开发者。
   - **修订方向**：新采集报告严禁写入 `rgx_side` 与 `verdict`；解析器保持对两份历史样本的忽略兼容，必要时输出非阻塞提示。

7. **`[待办 · 交 rg-ds-dev]` JSON 输出里 `fields[].rg` 字段语义混用：在 `pending` 态下把缺失说明（甚至 rgx 侧缺失说明）塞进了 `rg` 字段**
   - **归属**：交 `rg-ds-dev` 落地。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:249-255,580-597`。
   - **问题**：`diff_rg.rs:586-589` 将 `FieldVerdict::Pending { missing }` 序列化为 `{"rg": "<missing 说明>", "rgx": null}`。一方面 `rg` 在 `differ` 时是 RG 侧值、在 `same` 时是 `null`、在 `pending` 时变成中文说明，类型语义漂移；另一方面，当实际缺失的是 **rgx 侧**（L249–255：`rgx 侧读不出 .ls 的程序名`）时，缺失说明依然被塞进 `"rg"` 字段，机器消费方无法区分究竟哪一侧缺值。此外，`same` 态下 `"rg"` 与 `"rgx"` 都是 `null`，丢失了留痕审计值。
   - **修订方向**：将 `fields[]` 统一为 `{"field", "label", "verdict", "rg", "rgx", "missing"}`——`same` 与 `differ` 时 `rg`/`rgx` 均填真实值、`missing` 为 `null`；`pending` 时缺失侧为 `null`、非缺失侧保留实值、`missing` 填缺失原因。

8. **`[已实施 d4d367d]` `fully_compared` 与顶层 `verdict: "一致"` 的配套语义，以及 `rgx_side` JSON 遗漏 `--check` 结构化体检结果**
   - **实施状态**：已于 commit `d4d367d` 由 Lead 落地：① `--json` 的 `rgx_side` 已补齐 `check_verdict` 与 `check_skipped`（`diff_rg.rs:630-631`）；② `fully_compared` 在 C1 未闭合前保持恒为 `false`，现与退出码 `3` 配套，不再与 `verdict: "一致"` 矛盾（详见 §2.1）。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:189-195,359-376,393-401,623-632`。

9. **`[待办 · 交 rg-ds-dev]` `--check` 输入未校验与 RG 报告指向同一程序，且丢弃了 `rgx check --json` 的分项结构（`sections[]` / `unresolved` / `calibrated`）**
   - **归属**：交 `rg-ds-dev` 按本文 §6 的 `sections[]` 数组契约落地。
   - **证据**：`crates/rgx-cli/src/diff_rg.rs:440-457,547-572`；`crates/rgx-cli/src/check.rs:566-617`。
   - **问题**：`facts_from_check_json()` 只检查顶层有没有 `verdict` 和可选的 `skipped_sections`，**不校验** `check.json` 里的 `program`（或路径 stem）是否与 `rg-report.json` 的 `program` 匹配——把 A 程序的体检 JSON 传给 B 程序的 RG 报告，命令不会报错而是照常拼接进 `gaps`。同时，`check.json` 的分项结构（§6 `sections[]`）、`unresolved`、`calibrated`、`model` 全部被丢弃，无法支撑 C1 要求的逐段对拍。
   - **修订方向**：在 `facts_from_check_json()` 中同时解析 `program`、`model`、`calibrated`、`unresolved` 与 §6 定义的 `sections[]` 数组；若 `check.json` 的程序名与 `.ls` / RG 报告不匹配，返回退出码 `2`（输入错）拒绝混比。

10. **`[待办 · 交 rg-ds-dev]` 程序名提取未复用 `rgx-fmt::ls` 读面、未核对 `--ls` 文件名与 `/PROG` 名，且 CLI 用法帮助曾漏了 `--check`**
    - **子项归属与状态**：
      - **10.1** `[待办 · 交 rg-ds-dev]`（其中小写 `/PROG` 大小写行为 `[待实测]`）：`facts_from_ls()` 在 `diff_rg.rs:415-419` 手工扫描 `strip_prefix("/PROG")` 拿程序名，未复用 `rgx_fmt::ls::LsFile::parse_bytes()`，若 `.ls` 语法破损或注释里含 `/PROG` 可能与读面结论分叉；且 `diff_rg.rs:232` 对程序名做大小写敏感比对（`*rg == rgx`），控制器对小写 `/PROG` 是否自动大写化尚**待实测确认**。
      - **10.2** `[待办 · 交 rg-ds-dev]`：显式传入 `--ls <path>` 时，`diff_rg.rs:525-537` 不检查 `<path>` 的文件名 stem 是否等于 `/PROG` 名或 `report.file`（而 `docs/rg-accept-rules.md:41` 实测证明文件名与 `/PROG` 不一致会直接导致 RG 拒收）。
      - **10.3** `[已实施 d4d367d]`：`crates/rgx-cli/src/main.rs:103` 的总帮助行与 `crates/rgx-cli/src/diff_rg.rs:459` 的 `run()` 文档注释均已补齐 `[--check <rgx-check.json>]`。
    - **证据**：`crates/rgx-cli/src/diff_rg.rs:24,232,415-419,435,459,525-537`；`crates/rgx-cli/src/main.rs:103`。
    - **修订方向**：`facts_from_ls()` 改为优先复用 `rgx_fmt::ls::LsFile::parse_bytes()` 取程序名与 `/MN` 行数（解析失败显式记录原因而非静默空串）；校验 `--ls` 文件名 stem 与 `/PROG` 名的一致性。

---

## 6. `rgx check --json` 的 `sections` 契约（C1 段级对拍真源）

> 本节冻结 `rgx check --json`（及同源 MCP 工具 `check_program`，见 `crates/rgx-cli/src/check.rs:563-566,690-691`）的 `sections` 输出契约，供 `rgx diff-rg --check` 做 C1 段级对拍使用。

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
   - `sections` 形状由旧对象 `{ "reach": { ... }, "self_collision": { ... }, "tool_collision": { ... } }`（原 `crates/rgx-cli/src/check.rs:580-613`）改为有序数组 `sections[]`，固定包含 `reach`、`self_collision`、`tool_collision` 三项，每个元素包含五个顶层键：`key`、`name`、`status`、`reason`、`detail`。
   - **无破坏性消费面复核证据**（2026-12-08 Lead 复核 + 仓内检索证实）：
     - `crates/rgx-cli/src/mcp.rs` 与 `scripts/**` 均不读取 `sections.reach.*` 路径；
     - `crates/rgx-cli/src/validate_chunk.rs:57,338-465` 中的 `sections` 属 `validate-chunk` 独立数据结构，不消费 `check.rs` 的输出；
     - `crates/rgx-cli/tests/check_cli.rs:50-127` 仅按子串检查 `"status":"SKIPPED"`、`"skipped_sections"`、`"violation_count"`、`"hits"`，不依赖 `sections.reach` 对象路径。
   - **消费方索引方式**：按 `sections[i].key` 查表，不依赖数组硬编码下标，也不再读旧路径 `sections.<key>.*`。
2. **状态串沿用大写**：
   - `sections[i].status` 严格取值 `"PASS"` | `"FAIL"` | `"SKIPPED"`，直接复用 `crates/rgx-cli/src/check.rs:71-79` 的 `Status::as_str()`，不引入小写状态串。
   - `sections[i].reason`：当 `status == "SKIPPED"` 时为非空中文原因串（对应原 `skip_reason`）；当 `status == "PASS"` 时为 `null`；当 `status == "FAIL"` 时为 `null` 或一句中文失败摘要（具体错误列表仍在 `detail` 中）。原各段 `detail` 内不再重复输出 `status` 与 `skip_reason`。
3. **段名与 `skipped_sections` / `failed_sections` 的单源派生关系**：
   - 每段的机器键 `key` 与中文名 `name` 固定配对：`("reach", "可达性")`、`("self_collision", "本体碰撞")`、`("tool_collision", "刀尖碰撞")`。
   - 顶层 `skipped_sections` 必须由 `sections[]` 中 `status == "SKIPPED"` 的元素的 `name` 派生；顶层 `failed_sections` 必须由 `sections[]` 中 `status == "FAIL"` 的元素的 `name` 派生（取代 `check.rs:403-415` 单独维护的一份中文名元组）。由此保证 `sections[i].name`、`skipped_sections`、`failed_sections` 与 `diff-rg` 的 `rgx_side.check_skipped` 永远同源不漂移。
4. **C1 段级对拍键映射建议（RG 侧待补字段 ↔ `sections[i].key`）**：

| `rgx check --json` 段键（`sections[i].key`） | 中文段名（`name`） | RG 现场报告建议对应路径 | RG 侧当前可采集状态 | 段级对拍落态规则 |
|---|---|---|---|---|
| `reach` | `可达性` | `check.reach`（`status`: `"PASS"\|"FAIL"`，附 `points`/`ok`/`limit`/`fail`/`point_results[]`） | 部分已实测（KAREL 运动探针 + `MOTN-017`）；静态 Reach Check 导出 **`[待实测]`**（验证办法见 §4.1） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status`（及逐点 `OK/LIMIT/FAIL`）判 `一致`/`不一致`；RG 缺 `check.reach` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（纯关节点程序）⇒ 标 `待对拍`（退出码 `3`） |
| `self_collision` | `本体碰撞` | `check.self_collision`（`status`: `"PASS"\|"FAIL"`，附 `hits[]`） | **`[待实测]`**（验证办法见 §3 第 4 项：Collision Detection 日志/导出检查） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status`（`FAIL` 时再核对碰撞连杆对）判 `一致`/`不一致`；RG 缺 `check.self_collision` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（缺 `--robot-mesh`）⇒ 即使 RG 有结果也标 `待对拍`（退出码 `3`），不判 `一致` |
| `tool_collision` | `刀尖碰撞` | `check.tool_collision`（`status`: `"PASS"\|"FAIL"`，附 `violation_count`/`hits[]`） | **`[待实测]`**（验证办法见 §3 第 5 项：Collision Detection 日志/导出检查） | 双方均有非 `SKIPPED` 状态 ⇒ 比 `status` 判 `一致`/`不一致`；RG 缺 `check.tool_collision` ⇒ 留入 `gaps`（退出码 `3`）；rgx 为 `SKIPPED`（缺 `--obstacle`）⇒ 标 `待对拍`（退出码 `3`），不判 `一致` |

> **段级对拍通用红线**：`sections[i].status == "SKIPPED"` 表示 rgx 侧因缺输入未查该段（`docs/program-check.md:34-35`），在 `diff-rg` 中任何一方缺失或 `SKIPPED` 都归入 `待对拍` 或 `gaps`（触发退出码 `3`），绝不落入 `一致`。
