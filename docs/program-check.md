# `rgx check`：程序体检（一条程序 → 一页结论）

> 口径真源。本文与 `docs/reach.md`（可达性）、`docs/self-collision.md`（本体自碰撞）
> 配套；实现入口 `crates/rgx-cli/src/check.rs`，共享口径 `crates/rgx-cli/src/program.rs`。
> 引入缘由见 `docs/handoff-2026-11-27.md` §7。

## 1. 命令

```
rgx check <program.ls|moves.json|dir|files...> --model <label|def>
        [--robot-mesh <rig.json>]        # 连杆网格 ↔ 关节绑定（本体自碰撞）
        [--obstacle <mesh.json|stl|obj>]  # 工位障碍物网格（刀尖碰撞）
        [--tcp-radius mm] [--gap mm] [--dt ms]
        [--check-adjacent] [--limits-file <json>] [--assume-seconds d]
        [--pr-table <file>] [--frames <file>]
        [--jobs <N|auto>] [--compat] [--baseline <batch.json>] [--json]
```

三个检查项各自对应一条老命令，`check` 只是把它们并到一页；单文件/目录批量两种输入见 §2.1：

| 检查项 | 缺什么输入 | 老命令 |
|---|---|---|
| 可达性 | 永远跑（`.ls` 取教出来的点；moves.json 取段端点） | `rgx reach` |
| 本体碰撞 | `--robot-mesh` | `rgx selfcheck` |
| 刀尖碰撞 | `--obstacle` | `rgx plan --obstacle` |

## 2. 结论与退出码

| 退出码 | 结论 | 含义 |
|---|---|---|
| 0 | `PASS` | 三项都跑过且都通过 |
| 1 | `FAIL` | 至少一项没过（不可达/超限、本体干涉、刀尖撞障碍物） |
| 2 | — | 用法错或输入错（模型/程序/网格读不了、采样失败） |
| 3 | `INCOMPLETE` | 跑过的都通过了，但有检查项因缺输入没跑 |

**没查 ≠ 查过了没事**：缺输入的检查项标 `SKIPPED`，整体结论最多 `INCOMPLETE`，
不会因为「没撞」就报 PASS。这是本命令与「跑一次看有没有报错」的根本区别。

### 2.1 批量入口（PR #100，schema `rgx/check-batch/v0.1`）

- **单文件兼容门**：恰好一个非目录路径仍走旧单文件入口（报告结构与退出码 0/1/2/3 不变，与 `rgx mcp check_program` 同源）。
- **MCP 批量入口**：只读工具 `rgx mcp check_batch` 复用同一批量发现/体检/序列化路径，输出与 `rgx check <dir|files...> --json` 同 schema 逐字段一致；支持 `compat` / `jobs`（1..16）/ `max_files`（1..500，超限直接报错不部分体检），以及可选的 `baseline`（文件路径）/ `baseline_json`（内联对象或 JSON 字符串）二选一做回归对比，`baseline_diff` 与 CLI `--baseline` 同 schema 逐字段一致；不传基线时输出与旧版完全一致（无 `baseline_diff`）；坏基线一律 `isError=true` 且不运行当前体检。
- **批量形态**：目录或 `files...` 走批量入口，递归发现目录内 `.ls` / `moves.json`（非候选/大写扩展名按候选规则处理并去重），按规范化路径字典序固定索引与输出顺序。
- **共享选项/资源预检**：模型、PR 表（`--pr-table`）、帧表（`--frames`）、限位文件、rig、障碍+BVH、`--dt` / `--assume-seconds` 在启动 worker 前预校验并只加载一次；共享选项错误沿用单文件契约 **exit 2 且无 stdout**，不再被逐文件吞成 `ERROR`。
- **逐文件错误隔离**：单份程序读/解析失败只把该条记为 `ERROR`（`report: null` + `error` 文本），不 panic、不中断整批；全部 `ERROR` 的批次汇总结论为 `FAIL`、退出码 1。
- **并发**：`--jobs N|auto`（默认 auto）只控制外层 worker；内层可达检查按 `max_threads=1` 串行（避免嵌套线程爆炸），`--jobs 1` 真单线程；结果按 `program` 排序且 JSON 不含并发度/耗时字段，故 `--jobs 1` 与 `--jobs auto` 输出逐字节一致。
- **汇总退出码优先级**：`FAIL`（含 `ERROR` / `--compat` 装载兼容不通过）→ `1` > `INCOMPLETE` → `3` > `PASS` → `0`；`INCOMPLETE` 绝不计入 `pass_count`；无匹配/用法或共享输入错 → `2`。
- **JSON schema**：`schema: "rgx/check-batch/v0.1"`；顶层含 `model` / `dt_ms` / `verdict` / `exit_code` / `summary{total,pass_count,incomplete_count,fail_count,error_count}` / `notes` / `results[]`；每条 `results[]` 含 `program` / `verdict` / `exit_code` / `error` / `failed_sections` / `skipped_sections` / `report`（成功条目的 `report` 与单文件报告同一契约；路径字段统一 `/`）。
- **可选 `--compat`（默认关，仅批量模式）**：对目录/多文件里的每份 `.ls` 联跑与 `rgx compat ls` 同源的 RG 装载器兼容性判据（`rgx_fmt::emit::rg_compat_bytes_named`，程序名取文件名 stem）；不改单文件契约，单文件带 `--compat` 以 exit 2 拒绝。开启后每条 `results[]` 追加 `compat{loadable,exit_code,program,codes,reasons}`（`moves.json` 为 `null`；解析失败记为 `ERROR` 的 `.ls` 同样输出 `compat: null`，且不计入顶层 `compat.checked/loadable/not_loadable`），顶层追加 `compat{checked,loadable,not_loadable}`；任一份 `loadable=false` 会把批总结论压成 `FAIL`、退出码 `1`（高过 `INCOMPLETE=3`），输出仍按路径排序、`--jobs 1` 与 `auto` 逐字节一致。默认不开时旧 JSON 逐字段不变（不含 `compat` 键）。
- **输入扩展**：`--pr-table <file>` 支持 `.va` 文本或 JSON（让 `J PR[n]` 可解算）；`--frames <file>` 应用用户/工具帧表（非零 `UF/UT` 才生效）；未提供时沿用原有 note/跳过口径。
- **可选 `--baseline <batch.json>`（默认关，仅批量模式）**：只读加载上一次的 `rgx/check-batch/v0.1` 报告，严格校验文件存在/UTF-8/JSON 对象/`schema == "rgx/check-batch/v0.1"`/`results` 为数组/每项 `program` 非空字符串且 `verdict` 为 `PASS|FAIL|INCOMPLETE|ERROR`；baseline 自身若带 `baseline_diff` 会被忽略，重复 `program`（`\`→`/` 归一后）视为非法。任何不符 ⇒ stderr 可读错误 + exit 2 且无 stdout，不运行当前体检也不输出半份报告；单文件带 `--baseline` 同样 exit 2 拒绝。当前与 baseline 的 `results[].program` 统一 `\`→`/` 后按路径对齐（不做 basename 模糊匹配；不同工作目录会如实产生 added/removed），在 `--json` 顶层追加 `baseline_diff{added,removed,new_failures,resolved_failures,changed,summary}`：`bad = verdict in FAIL|ERROR`（`--compat` 压出的 `compat.loadable=false` 也计为 bad 并参与 new/resolved，但不改变 results 旧字段）；`added`/`removed` 为新增/删除路径（排序），`new_failures` = 当前 bad 且 baseline 无或非 bad，`resolved_failures` = baseline bad 且当前无或非 bad，`changed` = 两侧都有且 verdict 不同（元素 `{program,before,after}` 按 program 排序），`summary` 含 `added/removed/new_failures/resolved_failures/changed/total_baseline/total_current` 计数。不传 `--baseline` 时旧 JSON/人读输出逐字节不变（不含 `baseline_diff` 键）；人读模式在批量摘要后追加 `baseline` 对比段；退出码仍以当前批次结论为准（0/1/2/3 优先级不变）。MCP `check_batch` 的 `baseline`/`baseline_json` 复用同一 `parse_baseline` / `current_verdict_map` / `baseline_diff_json` 实现（两字段二选一；同时给/类型错/坏 JSON/错 schema/缺字段/重复 program 等 fail-fast 返回 `isError=true` 且不运行当前体检；输出与 CLI `--baseline --json` 深度相等，不传基线时无 `baseline_diff` 键）。

## 3. 判定细则

- **可达性**：逐点 IK。`OK` = 收敛；`LIMIT` = 位姿够得着但所有解都超出关节限位
  （真机不可执行，按未通过计）；`FAIL` = 不可达（带最好残差）；`ERR` = FK 失败
  （机型未校准，不是几何问题）。给了 `--limits-file` 就按表内限位筛，机型不在表里
  直接失败，不回落成「不限位」。
- **本体碰撞**：连杆网格按关节绑定，**相邻节默认跳过**（`--check-adjacent` 才查）；
  缺网格的节列在 `missing_links` 里（不算通过也不算失败，只是不查那节）。
- **刀尖碰撞**：TCP 标记（八面体，半径 `--tcp-radius`，默认 20mm）vs 障碍物网格，
  tri-tri 窄相 + 间隙体（`--gap`）。`SURFACE` = 表面相交；`CONTAINED` = 标记被障碍物包住。

## 4. 口径纪律

- **采样口径只有一份**：`crates/rgx-cli/src/program.rs`（步长、IK 补关节、CNT 按 FINE
  处理并标 `blend_ignored`、刀尖碰撞判据）。`plan` / `selfcheck` / `check` 都调它——
  同一程序两条命令跑出两个结论，就是口径分叉造成的。
- **未校准的东西自带标记**：FK 还没与 ROBOGUIDE 校准（issue #2 S4），所以结论只在
  「这套运动学」下成立；`--json` 输出里带 `"calibrated": false`。
- **采样失败即整体失败**：不静默跳过采样点（跳过会悄悄改掉碰撞结论）。
- **限位是筛不是 clamp**：clamp 会在边界造出假解。

## 5. 复跑

```bash
# 三项齐（干净夹具）→ PASS，退出码 0
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def \
  --robot-mesh tests/fixtures/rig_synth_clear.json \
  --obstacle tests/fixtures/obstacle_box_far_synth.json

# 近箱 → 刀尖碰撞 FAIL，退出码 1
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def \
  --obstacle tests/fixtures/obstacle_box_synth.json

# 缺输入 → INCOMPLETE，退出码 3
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def

# 目录/多文件批量（确定性 JSON；--jobs 1 与 auto 逐字节一致）
cargo run -p rgx-cli -- check <dir|files...> --model <label|def> \
  --robot-mesh <rig.json> --obstacle <mesh.json> --jobs auto --json

# 回归对比：先存一次批量 JSON 作基线，改完程序/点位后用 --baseline 对比
cargo run -p rgx-cli -- check <dir> --model <label|def> \
  --robot-mesh <rig.json> --obstacle <mesh.json> --json > baseline.json
# （修改程序/点位/增删文件后）
cargo run -p rgx-cli -- check <dir> --model <label|def> \
  --robot-mesh <rig.json> --obstacle <mesh.json> \
  --baseline baseline.json --json

# 门禁（退出码断言 + 与 plan 的碰撞数对拍 + 批量入口）
cargo test -p rgx-cli --test check_cli
cargo test -p rgx-cli --test check_batch_cli
```

## 6. 已知边界

- **G2.1 本体侧仍缺真证据**：连杆网格只有合成盒（`tests/fixtures/rig_synth_*.json`），
  真连杆 STL 要 ROBOGUIDE 导出（等 hp 线）。合成夹具证明的是「绑定与判定链路通」，
  不是「真机无干涉」。
- **G2.2 与 RG 的一致率没有分母**：我方侧可达性结论有了，但与 ROBOGUIDE reach 检查
  的一致率需要 RG 侧数据（≥100 随机点位）才能算。
- **UF/UT 帧变换**：未给 `--frames` 时，程序里带非零 UF/UT 的位置按原始 XYZWPR
  采样，输出带 note 说明（需先拿 `$MNUFRAME` / `$MNUTOOL` 回读成帧表）；给了
  `--frames` 时按帧表应用（用户系 ⇒ 基座系 `p_base = UF ∘ p_user`；工具点 ⇒
  法兰 `p_tcp ∘ T⁻¹`）；表里缺失的帧仍按原始 XYZWPR 采样并显式标 **未应用**。
- **CNT 未建模**：按 FINE 采样并标 `blend_ignored`。
