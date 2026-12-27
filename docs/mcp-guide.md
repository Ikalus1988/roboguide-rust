# rgx 使用与接入指南（人话版）

> 这份文档写给三种人：**第一次用的同事**（双击/拖文件夹就跑）、**要接 MCP 的宿主/Agent**（Claude Code / Cursor / Cindy）、
> **要串两条命令做事的人**（`emit ls` → `check`）。
> 看这两页之前，先知道这件事：**rgx 不是一个大而全的软件，是某个整体产品里的「离线内核」这一块** ——
> 用户到底要什么、这段能力在整体里的位置、每一版怎么变的，见需求真源与变更历史：
> **[docs/requirements.md](requirements.md)**。
> 判据真源仍在 [acceptance-gates.md](acceptance-gates.md) / [program-check.md](program-check.md)；本文只讲「怎么用、什么时候别用它」。

## 0. 先弄清边界：rgx 能做什么、不能做什么

| 你想要的 | 谁来做 | 说明 |
|---|---|---|
| 读 `.ls` / `.tp` / `.sv`、批量扫备份目录 | **rgx** | 纯离线、秒级、不需要 ROBOGUIDE |
| FK/IK、可达性、关节限位、本体/刀尖碰撞 | **rgx** | 结果只在它自己的运动学口径下成立（`calibrated=false` 会明说） |
| 从点/指令 JSON **生成** `.ls` | **rgx**（`emit ls`） | 生成的是「**可编译 + 可注册 + 可离线校验**」的文本，**不是「能跑」**（见 §3 的 note） |
| 程序体检一页结论 | **rgx**（`check`） | 单文件三态 `PASS/FAIL/INCOMPLETE`；批量逐文件 `PASS/FAIL/INCOMPLETE/ERROR` |
| 动作块/VLA lookahead 安全裁判 | **rgx**（`validate-chunk`，随 B 轨落地） | 缺输入项就 `INCOMPLETE`，绝不谎报 `PASS` |
| 建工位、灌程序、起停、读控制器状态、TP 屏、造 DI 信号、录屏 | **[roboguide-mcp](../../roboguide-mcp)** | 需要 Windows + ROBOGUIDE 席位；rgx **永不**碰网络/COM/控制器 |

一句话：**rgx 是离线的「脑子」，roboguide-mcp 是在线的「手」**；两个 MCP 服务同时挂在宿主上，由宿主按需串联。

## 1. 人类腿：双击就能用（不需要命令行基础）

1. **双击 `rgx.exe`**（或 Linux/macOS 下直接跑 `./rgx`）：出现横幅后，把**文件夹或单个文件拖进来 / 粘贴路径再回车**
   ⇒ 一次批扫：逐文件解析 `.ls`/`.tp`，有问题的行会直接打出来，末尾给汇总。
2. 双击形态会在结束时停住等回车（防闪退）；脚本/管道里不会停。
3. 想要**一页结论**（可达 + 本体碰撞 + 刀尖碰撞）：用 `rgx check`（§4）。批扫只做「能不能读、语句/字段是否自洽」。

常用批扫命令：

```bash
rgx scan <目录或文件>              # 批扫（同双击拖入）
rgx fmt roundtrip <目录>           # 语料级「读→逐字节写回」横扫（ROUNDTRIP OK 才算过）
rgx check <program.ls> --model <label|def> [--robot-mesh <rig.json>] [--obstacle <mesh>] [--json]
```

## 2. 生成程序：`rgx emit ls`

```bash
rgx emit ls <moves.json> --name RGXDEMO01 \
    --joint-speed "100%" --config "N U T, 0, 0, 0" \
    --out /path/to/RGXDEMO01.ls [--uf 0] [--ut 1] [--comment "ascii only"] \
    [--strict-name] [--allow-nonstandard-name(deprecated)] [--json]
```

必须知道的三件事：

1. **`--name` 与 `--out` 的文件名必须一致**（`/PROG` 名 ≠ 文件名，控制器直接拒收）。文件名不符会当场报错。
2. **程序名规则分两层**（同一判据源 `rgx_fmt::emit::classify_program_name_with_policy`）：
   - **真机证实的硬合法性**：非空、首字符必须是 ASCII 字母，其余可用 ASCII 字母、数字与**下划线（中间下划线合法）**，
     长度 `1..=36`（>36 硬拒，进 `hard_errors`）；
     `_prog`、`1prog`、`my-prog`、`my prog`、非 ASCII、超 36 一律硬拒（`hard_errors`）。
   - **rgx 团队约定（非 FANUC 合法性，默认不叠加）**：旧约定 `≤12`、`必须含数字`。**#276 起默认已宽**
     （`ProgramNamePolicy::default()` = `max_len:Some(36), require_digit:false`），
     “必须含数字”降为 advisory：`lint_program_name()` 返回 `missing_digit` 提示但**绝不 Err**；
     真实产线名如 `CAP_PRESSURE`/`TIMER_START`/`MOVE_HOME`（含中间下划线、无数字、≤36）**默认即收**。
   - **旧严格约定改为 opt-in**：仍要 `≤12 + 带序号` 的旧团队约定，显式加 `--strict-name`
     （MCP `emit_ls` 对应布尔参数 `strict_name`，默认 false）；`--json` 回 `name_policy:"strict"\|"default"`（默认 `default`）。
`--allow-nonstandard-name`（MCP `allow_nonstandard_name`）**已废弃为 no-op**：默认已宽，该开关不再改变行为，
     `warn[]` 会提示改用 `--strict-name`。
   例：`RGXDEMO01`、`R01_SWH_XX`、`CAP_PRESSURE`、`MI01_TCP_CHECK` 默认均可写；`_prog1`/`1PROG`/非 ASCII/超 36 即使加任何开关仍拒。
3. **`--joint-speed` 不给就不猜**：moves.json 的 J 段只有「整段秒数」，从秒**推不出**百分比 ⇒
   要么显式给 `100%`（或 `200mm/sec`、`0.5sec`），要么工具会报「需要 speed」而不是替你编一个数。

### 状态码与退出码

| 情况 | 退出码 | 提示 |
|---|---|---|
| 生成成功 | 0 | `--out` 时 stdout 打 notes/warn；不带 `--out` 时 **stdout 是纯 `.ls`**，notes 走 stderr |
| 参数/输入错（名字非法、UT=0、笛卡尔点缺 CONFIG、文件不同名…） | 2 | 文案自带自救办法 |
| 这些错误一律不会"降级输出" | — | 要么完整 `.ls`，要么带原因的失败 |

### 生成物的三条固定说明（`notes[]`，文本模式打在 stderr 或 stdout）

1. **ASCII 注册的程序 `RUN` 即 `ABORTED`** ⇒ 只有原生 `.TP` 能跑运动 ⇒ 本工具交付顶格是
   「可编译 + 可注册 + 可离线校验」，**不是「能跑」**。
2. **默认单程**：`END` 收尾 ⇒ 跑完 `ABORTED`，这是控制器语义不是 bug；循环形态（`LBL/JMP`）尚未实现。
3. **笛卡尔点没给姿态角（W/P/R）会按 `0,0,0` 写入**（moves.json 既有解析语义，不是本工具引入）——
   姿态角决定工具朝向；对不上就在 moves.json 里显式写 `w/p/r`。

### `--config` 为什么必填（笛卡尔点）

`CONFIG`（`F/N`·`U/D`·`T/B`）是**解支语义**：同一个 XYZWPR 由不同解支到达，姿态一样、关节解不同。
写面没有运动学 ⇒ 编不出正确支，编错就是「能装载但跑到别的姿态」。所以：

- 笛卡尔点**必须**由 `--config` 给出（或 JSON 里自带），否则报错；
- 关节点**绝不**写 `CONFIG`（关节块带 CONFIG ⇒ `ASBN-082 Syntax error in position data`）。

### `/POS` 装不进去时的逃生口

历史实测里 ASCII 装载器对 `/POS` 段的接受度与版本/选项相关。若你的控制器拒收 `/POS`：

```bash
rgx emit ls m.json --name RGXDEMO01 --joint-speed 100% --config "N U T, 0, 0, 0" \
    --positions-to-pr --pr-table-out RGXDEMO01.va --out RGXDEMO01.ls
```

⇒ 运动行改成引用 `PR[n]`、`/POS` 留空，另出一张 `.va` 文本 PR 灌入表（关节块里的角度**就是度**，
可直接被 `rgx-fmt` 的 `.va` 解析器读回；也能作为 `rgx check --pr-table` 的输入）。

## 3. 3D 回放与工作台怎么看（免费、离线）

### Rerun `.rrd`（golden 报告）

当前能力：**golden 报告 JSON → `.rrd` → Rerun Viewer**。⚠ `rgx-replay` 只吃 golden 报告（不吃 `.ls`、不吃 `traj.jsonl`）；
输出同时含 `joint_space`（关节空间对照）与**真实 TCP 轨迹** `tcp_space` / `tcp_cursor`（由 `rgx_kin::fk::forward` 算出，不再只是 J1/J2/J3 伪 3D）。

```bash
# 1) 生成/拿到 golden 报告 JSON（采集链或 golden 工具产出，schema: docs/golden-schema.md）
# 2) 转成 .rrd
rgx-replay out.rrd report.json [more.json ...]
# 3) 用 Rerun Viewer 打开（免费；把 .rrd 拖进 Viewer，或 rerun out.rrd）
```

### 桌面工作台 `rgx-gui`（Studio，另一条腿）

需要 `--features workbench` 构建（Bevy + egui；真显示器手感仍需实机复核）：

```bash
cargo run -p rgx-viz --features workbench --bin rgx-gui -- [--model <def>] [--program <ls|moves.json>] [--traj <jsonl>] [report.json|目录]...
cargo run -p rgx-viz --bin rgx-studio-selftest   # 无头冒烟 13 步（不需要显示器/Bevy）
```

- **教学场景**：三套零依赖内置场景（正常搬运绿 PASS / 碰障碍红 FAIL / 越界黄 WARN+FAIL，黄灯 `INCOMPLETE` 不冒充 PASS）；
- **`.ls` 直读回放**：J/L/C 常见语法进程内由共享 `rgx-fmt` 解析 + `rgx-kin` FK 驱动 3D；PR/偏移/帧表/% 速度等复杂语法会报错并回退 `rgx` CLI 子进程；
- **点位编辑**：Undo/Redo、导出前 `.ls` diff、程序名规范提示与拦截、保存 `.ls`/`moves.json`；
- **实时 TCP 快 IK**：拖动 `X/Y/Z/W/P/R` 得到毫秒级红/黄/绿可达与障碍碰撞反馈（当前关节角就近选支；近奇异/构型变化标黄；缺障碍模型显示黄 `INCOMPLETE` 不算 PASS）。

> `rgx-gui` 当前仍是**占位线框 3D**（不做真模型着色渲染/厂商 CAD）。

## 4. 串起来用：`emit ls` → `fmt roundtrip` → `check`

```bash
rgx emit ls tests/fixtures/moves_synth.json --name RGXDEMO01 \
    --joint-speed 100% --config "N U T, 0, 0, 0" --out /tmp/RGXDEMO01.ls
rgx fmt roundtrip /tmp/RGXDEMO01.ls                      # 期望 ROUNDTRIP OK
rgx check /tmp/RGXDEMO01.ls --model <label|def> --assume-seconds 1.0 --json
```

### ⚠ 为什么 `check` 要加 `--assume-seconds`

`rgx check` 要算运动时长就得知道每段花多久。J 段写的是**百分比速度**（`100% FINE`），
而「100% 到底多快」需要速度包络（G3.3，还没建模）⇒ 它算不出来，会直接报：

```
速度 Percent(100.0) 需要速度包络（G3.3）才能换算成时长；
显示给 --assume-seconds <d> 可按每段固定时长采样（会在输出里标注是假设）
```

⇒ 大白话：**`--assume-seconds 1.0` 就是告诉它「每段按 1 秒算」**，输出里会标明这是假设值。
这**不是**瑕疵被绕过，而是口径：不和 FANUC 争节拍权威性（`CLAUDE.md` 红线），所以宁可用「假设值 + 显式标注」。

### `rgx check` 的结论与退出码（单文件三态；批量另有逐文件 `ERROR`）

**单文件**（恰好一个非目录文件；`rgx mcp check_program` 同源同契约）：结论仍为三态，**没有**同名 `ERROR` 结论：

| 结论 | 退出码 | 含义 |
|---|---|---|
| `PASS` | 0 | 三项检查（可达/本体碰撞/刀尖碰撞）**都跑过且通过** |
| `FAIL` | 1 | 有检查项没过（不可达/超限/碰撞） |
| `INCOMPLETE` | 3 | 跑了且通过，但**有检查项因缺输入没跑**（缺 `--robot-mesh` / `--obstacle` / 限位表…） |
| （用法/输入错） | 2 | 参数错、文件读不了、`%` 速度没给 `--assume-seconds` 等；**不产生结论** |

**批量**（目录或 `files...`；见 `docs/program-check.md` §2.1、schema `rgx/check-batch/v0.1`）：
- 逐文件结论除 `PASS/FAIL/INCOMPLETE` 外，单份读/解析失败记为 `ERROR`（`report: null` + `error` 文本），不 panic、不中断整批；
- 汇总退出码优先级 **`FAIL/ERROR`（1）> `INCOMPLETE`（3）> `PASS`（0）**（全部 `ERROR` ⇒ 汇总 `FAIL` / exit 1；`INCOMPLETE` 绝不计入 `pass_count`）；无匹配文件、用法错或共享输入错 ⇒ exit 2 且无 stdout；
- `--jobs N|auto` 默认 auto（`--jobs 1` 真单线程，且与 `auto` 的 JSON 输出逐字节一致）；`--pr-table <file>` / `--frames <file>` 提供 PR 表 / 用户工具帧表输入；
- 可选 `--compat`（默认关，仅批量模式；单文件带 `--compat` 以 exit 2 拒绝）：对每份 `.ls` 联跑与 `rgx compat ls` 同源的 RG 装载器兼容判据，结果写入每条 `results[].compat{loadable,exit_code,program,codes,reasons}`（`moves.json` 为 `null`；解析失败记为 `ERROR` 的 `.ls` 同样输出 `compat: null`，且不计入顶层 `compat.checked/loadable/not_loadable`）与顶层 `compat{checked,loadable,not_loadable}`；任一份 `loadable=false` 把批总结论压成 `FAIL`、退出码 `1`，遵循 **`FAIL/ERROR`（1）> `INCOMPLETE`（3）> `PASS`（0）** 联动口径；默认关时旧 JSON 不含 `compat` 键；
- MCP 批量入口：只读工具 `rgx mcp check_batch` 与 CLI `rgx check <dir|files...> --json` **同 schema 逐字段一致**（`rgx/check-batch/v0.1`，逐文件 `PASS/FAIL/INCOMPLETE/ERROR`、`summary`、`notes`；`compat: true` 对应 `--compat`）；`paths` 1..32 项、`jobs` 1..16（默认 1）、`max_files` 1..500（默认 200，超限直接 `isError=true` 不部分体检）；`check_program` 仍只做单文件三态体检；回归对比支持可选 `baseline`（上一次 `rgx/check-batch/v0.1` JSON 文件路径）或 `baseline_json`（内联 JSON 对象或 JSON 字符串），二者**二选一**（同时给、类型错、坏 JSON、错 schema、缺字段、重复 program 等一律 `isError=true` 且不运行当前体检）；传基线时顶层追加与 CLI `rgx check --baseline ... --json` 逐字段一致的 `baseline_diff`，不传基线时输出与旧版完全一致（无 `baseline_diff` 键）。

铁律：**没查 ≠ 没事**。缺输入项一律 `SKIPPED`，总判最高 `INCOMPLETE`（批量汇总同理，除非还有 `FAIL/ERROR`）。想拿 `PASS` 就把它要的输入都给它
（合成夹具示例：`--robot-mesh tests/fixtures/rig_synth_clear.json --obstacle tests/fixtures/obstacle_box_far_synth.json`）。

## 5. 把 `rgx mcp` 挂到宿主（Claude Code / Cursor / Cindy / 其它 MCP 客户端）

`rgx mcp` 是**stdio** JSON-RPC 服务（逐行 JSON；`initialize` / `tools/list` / `tools/call`），
没有网络、没有鉴权、不碰控制器。stdout **只有协议行**，日志走 stderr。

### 原生（Linux / macOS / Windows 直接跑可执行文件）

```json
{
  "mcpServers": {
    "rgx": { "command": "/path/to/rgx", "args": ["mcp"] }
  }
}
```

### Windows 上 Rust 工具链在 WSL（本仓常见形态）

```json
{
  "mcpServers": {
    "rgx": {
      "command": "wsl.exe",
      "args": ["-d", "Ubuntu", "-e", "/mnt/d/rgx-target/release/rgx", "mcp"]
    }
  }
}
```

> 路径按你机器上 `CARGO_TARGET_DIR/release/rgx` 的真实位置改（本仓铁律把产物放仓外，不在 `./target`）。

### 工具面（**当前 15 个**）

| 工具 | 干什么 | 关键输出 |
|---|---|---|
| `list_models` | 列 ROBOGUIDE 机型库 | `models[]` |
| `fk` / `ik` | 正解 / 逆解（含按解支选解） | `tcp` / `solutions[]`，带 `calibrated=false` |
| `parse_ls` | 解析 `.ls`：语句统计 + 运动语句 + 位置记录 | `motions[]`、`positions_lost` |
| `sample_program` | 采样成轨迹摘要（不写文件） | `samples`、`duration_s`、`tcp_bbox` |
| `check_collision` | TCP 标记 vs 障碍物网格窄相碰撞 | `collision.violations`、`verdict` |
| `diff_golden` | 金标准差分（`rgx-golden/v0.1`） | `clean`、`violations` |
| `check_program` | 程序一页体检（可达/本体/刀尖） | `verdict`（`PASS`/`FAIL`/`INCOMPLETE`）、`sections[]`、`context` |
| `check_batch` | 程序批量体检（目录/多文件，与 `rgx check <dir|files...> --json` 同 schema） | `schema`（`rgx/check-batch/v0.1`）、`verdict`（`PASS`/`FAIL`/`INCOMPLETE`）、`summary`、`results[]`（逐文件 `PASS/FAIL/INCOMPLETE/ERROR`）、可选 `compat`、可选 `baseline_diff` |
| `scan` | 备份保真扫描（文件或目录，等价 `rgx scan <file|dir> --json`） | `schema`（`rgx/scan/v0.1`）、`mode`（`file`/`dir`）、`verdict`（`PASS`/`FAIL`）、`exit_code`、`issues`（**全量不截断**；目录零可解析 `.ls` 程序时含 `目录中无可解析 .ls 程序（共 N 个非程序 .ls 被跳过）`）、目录模式 `notes`（环/重复目录跳过说明 + 每个被跳过的非程序 `.ls` 路径 `skipped non-program .ls: <path>`）、`summary`（文件解析/字节验证摘要或目录计数 + `issues_count`） |
| `emit_ls` | 从 moves.json 生成 `.ls`（可选 `out` / `pr_table_out` 落盘；不给则只返回文本；可选布尔 `strict_name` 启用旧严格约定（≤12+含数字，默认 false；`allow_nonstandard_name` 已废弃 no-op）） | 生成的文本 + notes |
| `validate_chunk` | 动作块/VLA lookahead 安全裁判 | `verdict`（缺输入一律 `INCOMPLETE`） |
| `compat_ls` | 判**现成的** `.ls` 能不能被 RG 的 ASCII 装载器接受（等价 `rgx compat ls --json`） | `loadable`、`codes[]`、`reasons[]`、`rules[]`（点名到 `docs/rg-accept-rules.md` 规则号）、`exit_code` + `exit_code_meaning` |
| `diff_rg` | 与 RG 现场报告逐字段对拍（等价 `rgx diff-rg --json`） | `fields[]`（五态）、`gaps`、`fully_compared`、**`overall_verdict` / `success` / `c1_closed` / `exit_code_meaning`** |
| `studio_apply_ops` | 受控 `StudioOp[]` 事务补丁（默认内置合成模型 `SYNTH 6AX`，或输入 `project_json`）；与 CLI `rgx studio apply` 同源 | `project_json`（`StudioProjectV1` JSON 对象）、逐点 `reports[]`（`LiveIkReport`）、`collision_summary`、**段间轨迹 `segment_checks[]` / `segment_summary`**、`overall_verdict`、可选 `ls` 文本 + `ls_meta` 与 `diff[]` |

`compat_ls` / `diff_rg` 是 2026-12-09 补进来的（三端同源：`rgx check --json` / `rgx compat ls --json` /
`rgx diff-rg --json` 与 MCP 工具逐字段一致，回归见 `crates/rgx-cli/tests/mcp_rg_tools.rs`）。

`check_batch` 是批量体检的只读 MCP 入口：`paths`（1..32 项目录/文件）+ `model` 必需，可选与 `check_program` 相同的几何/数值参数，另有 `compat`（默认 false）、`jobs`（1..16，默认 1）、`max_files`（1..500，默认 200），以及二选一的回归对比输入 `baseline`（上一次 `rgx/check-batch/v0.1` JSON 文件路径）或 `baseline_json`（内联 JSON 对象或 JSON 字符串）；输入错误/空目录/超 `max_files`/资源加载失败/坏基线（同时给、类型错、坏 JSON、错 schema、缺字段、重复 program 等）一律 `isError=true` 且不返回部分报告，坏基线在运行当前体检前即失败。传基线时响应在原有字段外追加与 CLI `rgx check --baseline ... --json` 同 schema 的 `baseline_diff`（`added`/`removed`/`new_failures`/`resolved_failures`/`changed`/`summary`）；不传基线时与旧版逐字段一致（无 `baseline_diff` 键）。

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"check_batch","arguments":{"paths":["/path/to/programs"],"model":"/path/to/model.def","compat":true,"jobs":1}}}
```

回归对比示例（把上一次 `check_batch` 返回的完整报告对象放进 `baseline_json`，或改传 `"baseline":"/path/to/baseline.json"` 二选一）：

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"check_batch","arguments":{"paths":["/path/to/programs"],"model":"/path/to/model.def","baseline_json":{"schema":"rgx/check-batch/v0.1","results":[{"program":"/path/to/programs/a.ls","verdict":"PASS"}]}}}}
```

`scan` 是备份保真扫描的只读 MCP 入口：`path` 为单个 `.ls/.tp/.sv` 文件或目录，返回与 CLI `rgx scan <path> --json` **同 schema 逐字段一致**的 `rgx/scan/v0.1` 报告（全量 `issues` 不截断，`verdict`/`exit_code`/`ok` 同源；目录模式另带 `notes`（symlink 环/重复目录跳过说明 + 每个被跳过的非程序 `.ls` 路径 `skipped non-program .ls: <path>`，不吞错）；目录中没有任何可解析 `.ls` 程序、只有非程序 `.ls` 被跳过时按 FAIL/`exit_code=1` 报告，`issues` 说明 `目录中无可解析 .ls 程序（共 N 个非程序 .ls 被跳过）`；目录含坏项仍返回 `Ok` 载荷且 `verdict="FAIL"`，不是工具错误）；路径不存在、既非文件也非目录、不支持扩展名或文件读取失败一律 `isError=true` 且不产生半份报告。扫描复用 CLI 同一套解析/字节验证口径，只读、不写盘、不联网、不碰控制器。

```json
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scan","arguments":{"path":"/path/to/programs"}}}
```

15 个工具全部纯离线、不联网、不碰控制器；其中 14 个只读，`emit_ls` 在传入 `out` / `pr_table_out` 时会原子落盘（不传则只返回文本）。

`studio_apply_ops` 是 #148 新增的工作台事务入口，并与 #150 新增的 CLI 子命令
`rgx studio apply` **共用同一份执行核**（`crates/rgx-cli/src/studio_cmd.rs`）：全部操作在**单事务**内
`apply_ops`（任一步失败整批回滚，不产生部分写入）；默认**纯内存**返回，不写磁盘、不内嵌网络/LLM 外发。

碰撞口径（#150 起）**逐顶点 + 段间插值轨迹全覆盖**：

- 逐点 `reports[]`：沿用既有 `live_check_tcp_pose`（TCP 标记球 vs 全部障碍）；
- 段间 `segment_checks[]`：对相邻点位 `P[i] → P[i+1]` 的关节运动段按默认 **32 等分（含起止，33 个采样点）**
  采样（复用 `rgx-kin` 关节线性插值与 FK），每个采样点把所有 `Vec<ObstacleModel>` 逐个送
  `rgx-geom::interference` 判定；段项字段：
  `segment_index` / `from_index` / `to_index` / `from_name` / `to_name` / `subdivisions` /
  `samples_total` / `samples_checked` / `verdict`（`clear`/`hit`/`missing_model`/`error`）/
  `first_hit` / `first_error` / `detail`；`first_hit` 给段下标、采样点（`sample_index`、`s`、`joints`、`tcp`）
  与首次干涉详情（`obstacle_index`、`obstacle_label`、`detail`）；`segment_summary` 汇总计数与
  `first_hit` / `hit_segments` / `collision_checked` / `all_clear`。
- **任一顶点或任一段间采样碰障都判 FAIL**：MCP 返回 `isError: true`，失败原因带段下标、采样点与首次干涉详情；
  缺障碍模型时碰撞给 `INCOMPLETE`（`pass=false`），绝不冒充 `PASS`。`emit_ls: true` 时用 `rgx-fmt` 写面纯内存
  生成 `.ls` 并在返回前重解析自检（`ls_meta.rg_loadable` 为 RG 装载器兼容判据，不等于「能跑」）。

CLI 同源入口（`--ops -` 从 stdin 读 `StudioOp[]` JSON；`--json` 输出与 MCP 相同的载荷）：

```bash
rgx studio apply --ops ops.json [--project project.rgxproj.json] \
    --out-project out.rgxproj.json --emit-ls RGXDEMO01.ls [--json]
```

- 退出码：`0` = 全部评估通过；`1` = 评估 `FAIL`（逐点或段间碰障，`--json` 时 stdout 仍给完整报告、
  失败原因走 stderr）；`2` = 用法/输入/事务/导出错（不产生半份结论）。
- `--out-project` / `--emit-ls` **只在全通过后原子写盘**（同目录临时文件 + rename）：任一顶点或段间采样
  碰障时目标文件绝不创建/覆写；生成的 `.ls` 落盘前已由 `rgx-fmt` 读面重解析自检。

最小调用示例（建两个远处障碍 + 生成矩形路径 + 导出 `.ls`；可直接喂给 stdio `rgx mcp`）：

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"studio_apply_ops","arguments":{"ops":[{"op":"AddBoxObstacle","center":[2500,2500,1500],"half_mm":25},{"op":"AddCylinderObstacle","center":[2500,-2500,1500],"radius_mm":15,"height_mm":40},{"op":"GenRectPath","center":[-300,0,200],"width_mm":100,"height_mm":100}],"emit_ls":true}}}
```

返回载荷的 `project_json` 是更新后的 `StudioProjectV1`（可直接作为下一次调用的 `project_json` 传入），
`reports[]` 逐点给 `verdict`（`PASS`/`WARN`/`INCOMPLETE`/`FAIL`）、`collision`（`clear`/`hit`/
`missing_model`/`not_checked`/`error`）与 FK/IK 残差；`diff[]` 是相对载入基线的逐行导出 diff。
`project_json` 输入同时接受 JSON 字符串或对象；缺省时为内置 `SYNTH 6AX` + 零位起点 `START`。
返回载荷的 `segment_checks[]` 与 `segment_summary` 是 #150 新增的段间轨迹评估口径（逐点 `collision_summary`
字段保持不变；`collision_summary.any_collision` / `all_clear` 也会把段间命中计入）。

常驻 `rgx mcp` 进程内有界 LRU（容量 8，键 `(path, mtime, len)`）缓存 `RobotModel` + `PreparedModel`：
`validate_chunk` / `check_program` 复用同一条目，不再每次重解析 `-3d.def` 或重建预编译链；
文件 mtime/len 变化自动失效重建。回归见 `crates/rgx-cli/tests/mcp_cache.rs`。

⚠ **`diff_rg` 没有退出码可看**：必须读 `overall_verdict` / `c1_closed` / `exit_code`。
**判 C1 是否闭合只看 `overall_verdict` / `c1_closed` / `exit_code`，不许读 `fields` 层的 `verdict`** ——
那个 `verdict` 是 **fields 层口径**（只说「两侧都有口径的字段」对不对得上），未闭合时它也可能是「一致」。
`fully_compared=false`（= C1 未闭合，CLI 退出码 `3`）时 `success` 恒为 `false`、`overall_verdict` **不给「一致」**；
输入错（读不到、JSON 不合法、体检与报告不是同一份程序）直接 `isError=true`，不产生半份结论。

`diff_rg` 的返回体 = 共享序列化函数 `diff_rg::to_json_value`（也是 `rgx diff-rg --json` 的唯一序列化入口）
的输出 + MCP 侧固定追加的键（`overall_verdict` / `c1_closed` / `success` / `exit_code_meaning` / `context`），
两端不会各写一份序列化。

**什么时候别用它们**：需要建工位/灌程序/起停/读控制器/TP/录屏/造 DI 信号 ⇒ 去用 **roboguide-mcp**。
rgx 的工具全部纯离线，它们的结论只在「这套运动学 + 这份输入」下成立（未对拍机型自带 `calibrated=false`）。

## 6. 常见报错自救

| 报错 | 原因 | 怎么改 |
|---|---|---|
| `程序名 "…" 不合规：…` | 硬合法性：首字符非 ASCII 字母 / 出现非法字符 / 非 ASCII / 超 36；团队约定：超 12（仅 `--strict-name`/`strict()` opt-in）/ 缺数字（advisory，不 Err） | 首字符用 ASCII 字母，其余用字母/数字/下划线、长度 ≤36，如 `RGXDEMO01` / `R01_SWH_XX` / `CAP_PRESSURE`；仍要旧严格约定（≤12+含数字）加 `--strict-name`（MCP `strict_name`）；`hard_errors` 与 `team_warnings` 分类见 `rgx-fmt::emit` |
| `文件名 "x" 必须等于程序名 "RGXDEMO01"` | `/PROG` 名 ≠ 文件名 | 让 `--out` 的 basename 与 `--name` 一致 |
| `UT 从 1 起，收到 0；UT:0 会触发 ASBN-022` | `UT : 0` 会 `Out of range` | 用 `--ut 1`（默认就是 1） |
| `笛卡尔点 P[…] 缺 CONFIG` | 解支语义不能在写面代编 | 给 `--config "N U T, 0, 0, 0"`，或该点改成关节表示 |
| `C P[…]` 装载报 `ASBN-082 Syntax error in position data` | 关节块带了 `CONFIG` / `/POS` 段本身不被该版本接受 | 关节块**不要** CONFIG（本工具不会写）；仍被拒 ⇒ 用 `--positions-to-pr` 走 `PR[]` |
| `速度 Percent(100.0) 需要速度包络` | G3.3 未建模 | 给 `--assume-seconds <秒>`（输出会标注是假设） |
| 控制器拒收后 `RUN` 立刻 `ABORTED` | ASCII 注册的程序跑到 `END` 就 ABORT（F90③ 实测） | 这是控制器语义；要连续跑用原生 `.TP`（rgx 不生成 `.TP` 二进制） |

## 7. 判据与真源（别在本文里找数字）

- 验收门：`docs/acceptance-gates.md`（G0–G3）
- 程序体检口径与退出码：`docs/program-check.md`
- 误差带与已知偏差：`docs/error-bands.md`
- 写面口径来源（CRLF / 无 CONFIG / UT≥1 / `DEFAULT_GROUP` / `GP2` / `/PROG` 名=文件名）：见
  `crates/rgx-fmt/src/emit.rs` 模块头的回查清单（每条都指到 `roboguide-mcp` 的实测记录）
- 边界协议（引用不合并）：`docs/repo-boundaries.md`
