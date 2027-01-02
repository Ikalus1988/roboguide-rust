# CHANGELOG — rgx（roboguide-rust）

> 本仓按 [Keep a Changelog](https://keepachangelog.com/) 口径记录变更；
> 版本发布说明另见 `docs/release-notes/`。每条变更尽量附可复跑的验证证据。

## [Unreleased]

### Added

- **v0.2.2 阻断解除准备（任务 P2，只开 PR，纯离线）：requirements 版本撞号修复 + 语料 5 项只读预检**
  - **requirements 撞号修复 + 唯一性门**：`docs/requirements.md` 保留最早 v101（#329 发布准备），
    把后一条重复 v101（任务 L）顺延为 **v102**，同步 CHANGELOG/PROGRESS/memory 引用；新增唯一性断言
    同时发现历史重复 v17，保留最早 v17 并把后一条 P1 无头半场顺延为 **v103**（同步
    `docs/handoff-2026-12-09.md` 引用）。`crates/rgx-cli/tests/docs_truth_drift.rs` 新增
    `check_requirements_versions`（`| **vN** |` 行版本号唯一，checks 9→10）；负控临时副本把 v102 行
    改回 v101 注入重复 ⇒ `check_complete` 必 Err，仓内正控全绿（2 passed）。
  - **语料 5 项只读预检**：新增 `scripts/corpus_precheck.py`（不可写、不跑 `rgx`、不伪造数据）：
    `--corpus-dir` 或 `RGX_CORPUS_DIR`（默认 `D:\roboguide-rust-data`，路径口径同 `rgx_paths.corpus_dir`），
    尊重 `RGX_COMPAT_SCAN_DIR`/`RGX_COMPAT_BASELINE`；逐项检查 5 项语料——
    `tpcheck_corpus.jsonl`、`ls_pairs_rg_all.jsonl`（非空且每行合法 JSON 对象）、
    `golden/`（至少一个非空 `.json`）、`compat_scan/`（递归至少一个 `.ls/.LS`）、
    `compat_scan_baseline.json`（非空合法 JSON 且 `schema`/`scan_root`/`files` 结构齐全）。
    退出码：缺根/空根 → `SKIP` exit3 并列出 5 项缺失（绝不 PASS）；根坏/缺任一项/空文件/坏目录/
    结构不完整 → `FAIL` exit1；5/5 齐备才 `PASS` exit0；不改变正式 gate 语义（正式签收仍以
    `gate_core.py --require-corpus` 11/11 为准）。新增 `crates/rgx-cli/tests/corpus_precheck.rs`
    6 项正/负控（完整合成正控两入口、`RGX_COMPAT_SCAN_DIR`/`RGX_COMPAT_BASELINE` 覆盖语义、缺根/空根 SKIP、逐项缺失、
    空文件/空目录/无 `.ls`、坏 JSONL/非对象行/坏 baseline/缺字段/类型不符均非 0 不假绿）；本机 `D:/roboguide-rust-data` 实测 exit1
    列出 5 项 `MISSING`。
  - **预算/文档同步**：`docs/python-debt-budget.json` 按固定余量公式重算 `py_prod=14855`
    （原 14599 + `corpus_precheck.py` 256 行）⇒ `budget.lines=15301`（余量 446）；同步
    `docs/acceptance-gates.md`、`docs/release-checklist-v0.2.2.md`（§三预检命令/§六补记）、
    `docs/release-notes/v0.2.2.md`、`docs/requirements.md` v104、handoff/memory/PROGRESS；
    不 tag/不发布/不改 main，v0.2.2 仍 6/11 passed + 5 skipped 非 11/11。

- **任务 L 设备/数据验收准备包（纯离线，不启动真机/GUI）**
  - **#8 判据①真实仿真摆姿回读 harness**：新增 `crates/rgx-cli/tests/issue8_readback_harness.rs`
    （独立纯函数 `evaluate_readback` + env 驱动真跑测试）；固化合成契约夹具
    `tests/fixtures/mimic_accepted_synth.jsonl`（12 accepted）与
    `tests/fixtures/mimic_readback_synth.jsonl`（12 行 mock readback，source 显式标 synthetic-mock）。
    判据：accepted/readback `variant_id` 集合精确相等、`arrived=true`、`error` 为空、`source` 必填且真跑拒绝
    mock 来源、至少一个 6 有限数 `j_deg_readback`（FK 算 TCP）或 `xyzwpr_readback`、回读对
    `target_xyzwpr_f2` 位置 ≤0.05mm / 姿态测地角 ≤0.01°（G3.1/mimic 同门）。缺真实数据时 env 测试显式
    `SKIP (issue #8 criterion 1 ...)`（不把 mock 当证据），真实跑命令/期望 PASS 输出/失败判据写在
    `docs/issue8-criterion1-readback-prep.md`。测试：mock 正控 + 14 类坏 readback 负控全过。
  - **#51 R558LAB 几何真源数据请求与验收脚本**：新增 `docs/issue51-r558lab-geometry-data-request.md`
    （owner/数据侧交付清单：几何 CAD/glTF/STL/OBJ 或测量帧表、布局 `.frw`/`layout_frames.json`、
    可选 `controller_mnuframe.json`、provenance；目录约定、格式细则、到手后跑既定 G2.4 门的命令、
    期望输出/退出码/失败判据、收口与证据留档边界，明确当前仍 data-gate 未闭）；新增
    `scripts/r558lab_data_gate.sh`：缺/空 bundle 显式 `SKIP` exit3、部分/畸形/合并冲突/门 FAIL 或
    INCOMPLETE 一律 `FAIL` exit1、完整且既有 `g24_scene_gate.sh`（Rust+Python 对拍）PASS 才 exit0；
    缺数据绝不报 PASS。测试 `crates/rgx-cli/tests/acceptance_prep.rs` 3 项覆盖缺数据/空目录 SKIP、
    部分/坏 JSON/坏 controller FAIL、合成 scene+layout 正控 PASS、FR_A +1mm 负控 FAIL。
  - 同步：`docs/pending-todos.md` #8/#51 入口链接、`docs/requirements.md` v102（任务 L 撞号修复后编号）、
    `docs/handoff-2027-01-02.md` 续节、`memory/2027-01-02.md`、`PROGRESS.md`。

## [v0.2.2] - 2027-01-02（发布准备稿，未 tag/未发布）
> 本段由 2027-01-02 发布准备场将原 `[Unreleased]` 全部条目与 2026-12-26 的 v0.2.2 初稿归并，
> 覆盖 v0.2.1 之后 main 全部已合变更（含 #318–#328）；最终发布日期、打包/tag/Release 由 owner 决定。

### Fixed

- **任务 K 残余风险清扫：G2.1 摘要文档对齐 + mimic golden t_ms u64 严格化 + render_speed tiny 速度**
  - **G2.1 摘要文档与 #323 验收口径对齐**：`docs/architecture-decisions.md`、`docs/error-bands.md`、
    `docs/plan.md`、`docs/requirements.md`（+ `docs/rfc-vla-bridge.md`）里仍只写「20/20」的摘要统一改为
    **「20 表面用例 20/20 + 第21组整体包含」**（保留 20 表面用例仍 20/20 的原义，补第 21 组
    `interference=Containment` 用例；不改 `docs/acceptance-gates.md` 既有正确表述）。`docs_truth_drift.rs`
    扩 4 条防漂移断言（4 份摘要文档各自要求新口径且 forbid 旧句），并在负控注入表新增 4 条旧 20/20 摘要句
    （`G2.1 已 20/20` / `穷举 20/20` / `内核 v0 已收口（20/20 + 无漏报）` / `碰撞 20/20（G2.1）`）⇒ 临时副本注入必红；
    正控仓内 5 文档+新增 4 文档全绿（docs_truth_drift 2 passed）。
  - **#319 mimic golden-samples `t_ms` 严格对齐 `rgx-golden/v0.1` 的 u64**：`parse_kin_calib_jsonl`
    不再用 `as_f64`（会接收负数/小数且在 >2^53 时把相邻 u64 精度塌缩成相等误拒），改为 `as_u64()` +
    `prev_t: Option<u64>` 严格递增；错误点名 `t_ms must be a non-negative integer (u64)`。既有夹具/测试里
    曾有 `t_ms: 0.0/100.0/5.0` 小数写法（不满足 golden schema 的 u64，旧解析器顺带接受）以及 factory writer
    输出 `"t_ms": 0.0`：已全部改为整数 `0/100/5`（factory.jsonl 可回喂仍逐字节契约一致；PR 说明兼容性变化）。
    新增 `golden_samples_u64_t_ms_preserve_precision_and_strict_order`（相邻 >2^53 u64 正控 + 逆序负控）、
    坏契约表新增负数/小数/指数/字符串用例；mimic_cli 新增 decimal/negative `t_ms` CLI 负控。
    **注入破坏必红**：临时退回 `as_f64` 解析块 ⇒ `golden_samples_*` 2 单测 + mimic_cli golden e2e FAILED；还原全绿。
  - **#326 `render_speed` 极端 tiny 正数不再写出 `0%`/`0mm/sec`/`0sec`**：常规仍按原精度
    （Percent 0/1 位小数、其余 3 位小数）输出；仅当正数会被当前精度舍成 0 时提升到 15 位小数
    （如 `0.04%`/`0.0004mm/sec`/`0.0004sec` 可渲染且能被 `parse_speed_spec` 读回非零），15 位后仍为 0
    的极端 tiny 值（如 `1e-300`）显式返回 `BadSpeedSpec`，绝不写假 0 速度。`emit_bounds` 坏速度表加
    `Percent/MmPerSec/DegPerSec/Sec(1e-300)` + 微小正数非零回读正控；**注入破坏必红**：临时退回旧
    `emit.rs` ⇒ 新测试在 `Percent(1e-300)` 返回 `Ok("0%")` 处 FAILED；还原全绿。

- **第四轮离线健壮性审计（rgx-cli golden / replay / rgx-viz replay 公共 API）——参数、时间轴与 plan JSONL fail-closed**
  - **`rgx golden diff` 参数与 TCP 门静默吞错（已修）**
    - 修前：第 3 个及以后位置参数被静默忽略（`golden diff a b 0.1 7 extra` exit 0 CLEAN）；
      `--tcp-gate` 但无 `--model` 时 TCP 门被静默跳过仍输出 `DIFF CLEAN`；开启 `--tcp-gate` 后若
      `tcp_deviation` 返回 Err（如 5 轴 def ⇒ `JointCountMismatch`），旧实现只打印
      `tcp compare skipped:` 后仍 `DIFF CLEAN` exit 0（假绿）。
    - 修后：多余位置参数 exit 2 且 stdout 为空；`--tcp-gate` 无 `--model` exit 2（拒绝静默跳过门）；
      `--tcp-gate` 下 TCP 对比 Err 打印 `TCP VIOLATION tcp compare failed:` 并以 `DIFF DIRTY` exit 1；
      合法 `--model <def> --tcp-gate` 正控仍 `DIFF CLEAN` exit 0。
    - 测试：`crates/rgx-cli/tests/golden_diff_validation.rs` 新增
      `tcp_gate_arguments_and_skipped_compare_are_fail_closed`（extra/无 model 负控 + 合法 def 正控 +
      5 轴 def 触发 TCP 门失败负控）；**注入破坏必红**：临时还原旧参数/跳过分支 ⇒ extra 用例收到
      exit 0 CLEAN FAILED；还原后 5 passed。
  - **`rgx-viz::replay` / `rgx-replay` / `rgx-plan-rrd` 畸形 golden/plan 与时间轴溢出（已修）**
    - 修前：`log_report` 只检查 `samples.is_empty()`，未调用 `GoldenReport::validate()`：坏 schema、
      非严格递增/重复 `t_ms`、NaN 关节、负 profiler 仍写 `.rrd` 返回 Ok（`rgx-replay` exit 0）；
      `s.t_ms as i64` 对 `> i64::MAX` 的 `t_ms` 静默变负；`parse_plan_jsonl` 把畸形 `tcp`（字符串/
      数组/缺 `x,y,z`/错类型/未知键）静默当 `None`，并接受超出 i64 毫秒轴的 `t_s`（1e308）；
      `log_plan` 对手工构造的 NaN/负/超大 `t_s`、非有限 `joints`/`tcp` 也照画。
    - 修后：`log_report` 先 `validate()`（点名字段/错因）并拒绝 `t_ms > i64::MAX`；`parse_plan_jsonl`
      在跳过 `joints:null` 前严格校验 `tcp`（缺键/null 才是无 TCP，其余必须对象、允许键
      `x,y,z,w,p,r`、`x/y/z` 必填、存在字段必须有限数字）且拒绝超 i64 毫秒的 `t_s`；
      `log_plan` 同样校验 `t_s` 有限且在 `[0, MAX]`、`joints`/`tcp` 全有限；坏输入 exit 2/FAIL、
      不产出/清除假 `.rrd`，合法 golden/plan 仍 exit 0 且字节 > 0。
    - 测试：`crates/rgx-viz/src/replay.rs` 新增
      `parse_plan_jsonl_rejects_malformed_tcp_and_unrepresentable_time`、
      `log_report_rejects_invalid_golden_and_unrepresentable_timestamps`、
      `log_plan_rejects_nonfinite_or_out_of_range_samples`；新增
      `crates/rgx-viz/tests/replay_cli_bounds.rs`（`rgx-replay` 坏 schema 不落 .rrd + 合法正控；
      `rgx-plan-rrd` 缺 tcp.z exit2 不落 .rrd + 六键正控）；**注入破坏必红**：临时去掉 validate/时间
      范围/tcp 校验/plan 校验/旧 golden 参数分支 ⇒ 对应单测与两个 CLI 测试全部 FAILED；还原全绿。
  - 审计覆盖与其余面结论：`rgx-cli` `check`/`emit`/`fmt`/`scene`/`g24 interop` 既有 bounds/strict
    测试（`check_numeric_bounds`/`emit_cli`/`emit_bounds`/`scene_bounds`/`g24_bounds`/`malformed_cli`
    等）复核无新增缺口；`rgx-drive::golden` diff/selfcheck/refine 边界经上一轮与
    `golden_diff_validation`/`golden_key_order_bounds`/`selfcheck_bounds` 复核；本轮实际修的两组
    公共 API/CLI 真实漏洞未硬造 PR；不碰真机/GUI/凭据/语料。

- **第三轮离线健壮性审计（rgx-fmt / rgx-golden / rgx-kin）——写面速度与金标准中点溢出 fail-closed**
  - **`rgx-fmt::emit::render_speed` / `render` 速度非有限/非正/越界 fail-open（已修）**
    - 修前：`render_speed` 直接 `format!` 所有 `Speed` 数值，不校验有限性或值域；
      `Speed::Percent(NaN)` 产出 `NaN%`、`Speed::MmPerSec(inf)` 产出 `infmm/sec`、
      `Percent(101)`/`Percent(-1)`/`MmPerSec(0)`/`DegPerSec(-5)`/`Sec(0)` 也会被 `render`
      写进 `.ls`（返回 Ok/rc0，读回自检只比位置块故不拦截）；与 `parse_speed_spec` 的
      `(0,100]`/正有限口径不一致。
    - 修后：`render_speed` 对 `Percent` 要求有限且 `0 < v <= 100`；`MmPerSec`/`DegPerSec`/`Sec`
      要求有限且 `> 0`；坏值返回 `EmitError::BadSpeedSpec`，`render`（J/L/C 全部路径）整体
      拒绝、不产出半截 `.ls`；正常 `100%`/`0.5%`/`0.1mm/sec`/`90deg/sec`/`0.5sec` 字节不变。
    - 测试：`crates/rgx-fmt/tests/emit_bounds.rs` 新增
      `non_finite_or_out_of_range_speed_rejected_by_render_speed_and_render`（19 类坏速度 ×
      `render_speed`+J/L 两种 `render`；正控边界值精确输出）；**注入破坏必红实测**：临时跳过
      `Percent` 校验 ⇒ `render_speed(Percent(NaN))` 返回 `Ok("NaN%")`，新测试直接 FAILED；还原全绿。
  - **`rgx-drive::golden::refine_with_midpoints` 超大/非递增 `t_ms` 溢出 panic（已修）**
    - 修前：中点用 `(a.t_ms + b.t_ms) / 2`，两份合法严格递增样本 `u64::MAX-2`/`u64::MAX`
      即可在 debug 下 `attempt to add with overflow` panic（CLI `golden selfcheck` 校验通过后
      直接调用）；非递增样本 `b.t_ms - a.t_ms` 下溢 panic。
    - 修后：先 `b.t_ms.checked_sub(a.t_ms)`（坏栅格跳过该对中点、端点保留，不 panic），中点用
      `a.t_ms + delta/2`（严格递增且不溢出）；`diff_aligned` 契约与正常中点值不变。
    - 测试：`crates/rgx-drive/src/golden.rs` 新增
      `refine_with_midpoints_handles_huge_and_unsorted_timestamps_without_panic`（`u64::MAX-2..MAX`
      中点 `u64::MAX-1` 精确；差 1 保持端点；乱序 `[0,1000,500]` 不 panic）；**注入破坏必红实测**：
      临时退回旧 `x+y`/`b-a` 实现 ⇒ `attempt to add with overflow` FAILED；还原 21 passed。
  - 审计覆盖与其余面结论：`rgx-kin` 公共 API（`ik`/`fk`/`config`/`limits`/`model`/`equiv`/
    `posegen`/`mimic`/`traj`）复核既有 strict/bounds 测试（`ik_target_bounds`、`config_strict`、
    `limits_strict`、`model_bounds`、`posegen_parse_strict`、`mimic_strict`、`equiv_strict`、
    `fk_bounds`、`traj_bounds` 等）已覆盖 NaN/Inf/溢出/缺字段/坏 JSON/重复变换等；`rgx-fmt`
    读面/`.ls`/`.tp`/`.sv`/`.va` 既有 32 畸形夹具 0-panic 与 `ls_bounds`/`tp_bounds`/`va_bounds`/
    `binary_bounds`/`emit_bounds` 本次未发现新增 panic/静默吞错（除上述速度写面）。本轮实际修的两处
    均属公共 API 真实漏洞，未硬造 PR；不碰真机/GUI/凭据/语料。

- **`g24 merge` 控制器层 JSON 畸形/非有限/缺分量 fail-closed（输入边界审计二轮）**
  - 修前：`merge_layers` 直接把控制器 JSON 的 `ctrl_doc.get(n)` / `as_f64()` 当缺失跳过：
    顶层数组/标量/null、空对象、非数字帧号、非对象条目、缺分量、错类型（`"X":"bad"`）、
    裸 `NaN`/`Infinity`（`sanitize_nan` 洗成 null 后被跳过）、`null`/`1e400` 全部**静默当缺失**，
    exit 0 输出含 `null` 的假成功 merged.json（overlap_checked 少计）。
  - 修后：新增 `validate_controller_layer`（`merge_layers` 入口调用，CLI/直接 API 同源）：顶层必须
    非空对象、键必须非负整数帧号、每帧必须是对象且 `X/Y/Z/W/P/R` 六分量齐全、每个分量必须是有限数字；
    任一不合规 exit 3、stderr 带 `FAIL`，不打印 merged 成功摘要、旧输出文件字节不动、原子落盘无残留。
  - 测试：`crates/rgx-cli/tests/g24_bounds.rs` 新增
    `merge_rejects_malformed_controller_layer_fail_closed`（15 类坏控制器 JSON：空文件/畸形/顶层
    array/scalar/null/空对象/坏帧号/负帧号/非对象条目/缺分量/错类型/NaN/Infinity/null/1e400，全部
    exit 3 且旧输出保留）；既有正控 `scene_cli` 4 passed / `g24_bounds` 8 旧测不回归。
    **注入破坏必红实测**：临时注释掉 `validate_controller_layer(ctrl_doc)?` ⇒ 新测试在
    `top-level-array` 处 exit 0 即 FAILED；还原后 9 passed。
  - 二轮审计覆盖注记：`kin ik`/`kin cfg`/`scene`/`g24 interop`/`golden`/`config`/`check` 既有
    bounds/strict 测试已覆盖 NaN·Inf·溢出·空文件·缺字段·重复帧等（`g24_bounds` / `scene_bounds` /
    `golden_diff_validation` / `check_numeric_bounds` / `config_strict` / `kin_equiv_nonfinite_cli` 等）；
    本轮发现的真实 fail-open 缺口在 `g24 merge` 控制器层，已修 + 正负控。

- **撤销 `rgx compat` 的 `prog_name_underscore` 误拒（#275 / #277，提交 `a6fa6c7`）**
  v0.2.1 的 `rgx compat` 曾把 `/PROG` 名含下划线的 `.ls` 判为不可装载，依据不成立。
  修复提交 `a6fa6c7`（#277）已并入 `main`，移除该规则，`rgx compat ls/scan` 恢复接受含下划线的
  `/PROG` 名（采集机 796 份真实 `.ls` 误拒由此消除）；生成期 `emit ls --name` 程序名规则另见 #276。

- **`kin fk --tool` / `kin traj` JSON 输入 fail-closed 严格化（#324，输入边界审计）**
  - 修前：`parse_tool_transform` 用 `filter_map(n.as_f64())` 静默吞掉非数字元素
    （`{"xyz":[1,2,3,"extra"]}` 被收成 3 个数字接受）；`parse_pose` 对可选 `w/p/r` 用
    `unwrap_or(0.0)`，把**存在但类型错**的字段（如 `"w":"bad"`）也静默当 0；`parse_moves`
    对非字符串 `term` 默认 `FINE`，对非数字 `seconds`/`mm_per_s` 静默当缺失（配合另一合法速度
    字段即可绕过）；`parse_joints` 未显式校验有限数。
  - 修后：`parse_tool_transform` 要求 `xyz`/`wpr` 恰为 3 个有限数字（错长度/非数字/缺字段/畸形
    JSON/NaN·Infinity 字面量/1e400 溢出均失败，rc=2）；`parse_pose` 仅缺省/null 的 `w/p/r` 默认 0，
    存在但非有限/非数字一律报错（点名字段）；`parse_joints` 逐值要求有限数；`parse_moves`
    对 `term` 错类型、`seconds`/`mm_per_s` 错类型/非有限/两者同时或都缺均 fail-closed；
    空文件/畸形 JSON/缺字段/超大有限时长（1e308 秒 ⇒ 采样前 `non-finite trajectory input`）
    全部 exit 非 0、stdout 无成功产物、绝不 panic。
  - 测试：新增 `crates/rgx-cli/tests/input_boundary_audit.rs`（`kin_fk_tool_json_is_strict_fail_closed`
    11 类坏输入 + 合法正控；`kin_traj_moves_json_is_strict_fail_closed` 23 类坏输入 + 合法夹具正控）；
    **注入破坏必红实测**：把 `parse_pose` 可选字段退回 `unwrap_or(0.0)` ⇒ `kin_traj` 测试红；
    把 `parse_tool_transform` 退回 `filter_map` ⇒ `kin fk` 测试红；还原后全绿。
  - 验证：`cargo test -p rgx-cli`（含既有 `kin_traj_bounds` / `plan_numeric_bounds` / `emit_cli` /
    `check_cli` / `check_batch_cli` / `mcp_bounds` / `malformed_cli`）全绿；fmt/clippy rc=0。

- **python budget 门改固定余量口径（#265）**
  - 修前：`docs/python-debt-budget.json` 按「零余量」登记 `budget.lines = 实测 py_prod`
    （14598 = 14598），任何给 `scripts/*.py`（非 `test_*`）加一行非空行都会直接转红（issue #265）。
  - 修后：按 Lead 裁定改为固定余量 `budget.lines = ceil(实测 py_prod × 1.03)`（+3% 向上取整）；
    `budget.lines = 15037`（py_prod=14599，余量 438 行），`metric.fixed_margin_policy` 与 `budget.note`
    写明公式/日期/口径；门禁判据不变（`py_prod > budget ⇒ FAIL`，`≤ budget ⇒ PASS`）。
    `gate_core.py` / `preflight.sh` 同步固定余量文案（不再提示「预算偏松/同步收紧」）；
    `docs/acceptance-gates.md` / `docs/agent-sop.md` / `docs/architecture-decisions.md` 同步口径。
  - 自检：新增 `scripts/test_gate_python_budget.py`（进 `OFFLINE_SCRIPTS`，离线组 17→18）：
    正控 py_prod<budget 与 ==budget PASS、负控 py_prod>budget FAIL、`test_*.py` 不计入、
    预算表缺失/坏 JSON/缺 budget.lines FAIL、真仓按 +3% 公式登记且有余量（14/14 通过）。
    验证：`python scripts/test_gate_python_budget.py` rc=0；
    `python scripts/test_preflight_degradation.py` 全过；`python scripts/gate_core.py --offline-tests-only` 全绿。
  - 附带：`.gitattributes` 补 `*.mp4 binary`（基线 `e1676e3` 新增 `docs/assets/rgx-overview.mp4` 的
    原始字节含 CRLF，未标 binary 时 `test_sweep_same_disease.py` 的 same-disease 门报 must-fix，
    阻塞离线脚本组；纯属字节属性声明，不改视频文件/代码）。

- **发版门禁未执行离线 `test_*.py` + 测试脚本在 Windows GBK 控制台/管道崩溃（C4）**
  - 修前：`scripts/gate_core.py` 固定 6 门只跑 cargo fmt/clippy/test/release build/artifact smoke/python budget，
    仓库 19 个 `scripts/test_*.py` 一个都不跑（含直接覆盖 compat 假拒收回归门行为的 `test_gate_compat.py`）；
    `scripts/test_package_release.py` 的 `check()` 直接打印 Unicode `✓/✗`，Windows 中文 GBK 控制台实测
    `UnicodeEncodeError: 'gbk' codec can't encode character '\u2713'` rc=1（在首个 check 就崩，不是断言失败）；
    `scripts/test_package_release_ps.py:75` 的 `subprocess.run(..., text=True)` 未显式 encoding，
    WSL/非 UTF-8 locale 解 `pwsh` 输出抛 `UnicodeDecodeError`；`package-release.sh` 的 `sha256_of` 用
    `cut -d' ' -f1`，Git Bash 对含反斜杠路径输出前加 `\\` 转义 ⇒ `dist/rgx sha mismatch` 假失败；
    `test_preflight_false_green.py` 的 `git add -N` 临时探针清理不彻底会留下空 index 项污染后续 `git ls-files`；
    `test_extraction_parity.py` 走 `ComChannel.run()` 隐式申请真实控制器运动租约，外部占租约时抛 `LeaseDenied` 假红。
  - 修后：`gate_core.py` 新增**离线脚本测试组** `OFFLINE_SCRIPTS`（17 个纯离线 `scripts/test_*.py`：
    `test_gate_compat/test_package_release/test_package_release_ps/test_sweep_same_disease/test_path_portability/
    test_channel_iface/test_channel_lease/test_com_conn_reuse/test_lease/test_mcp_channel/test_rgx_com_identity/
    test_wpr_convention/test_c2_cross_seed_verify/test_c2_probe_any_config/test_c2_rg_from_probe/
    test_preflight_degradation/test_preflight_false_green`），默认发版门禁在固定 6 门后逐个执行并打印
    完整输出 + `PASS/FAIL/SKIP scripts/<name> rc=<n>` 与末段汇总（任一 FAIL ⇒ 门禁 FAIL；**原固定 6 门 +
    语料 5 门 = 11 门计数与判据不变**）；新增 `--offline-tests-only` 调试入口；无原生 `pwsh` 时
    `test_package_release_ps.py` 明确 `SKIP:` 并在门禁记 SKIP（不假绿）。
  - 编码/可移植：全部 19 个 `test_*.py` 统一 `stdout/stderr.reconfigure(encoding="utf-8", errors="replace")`，
    `test_package_release.py` check 标记改 ASCII `[OK]/[FAIL]`、跨平台路径 `.as_posix()`、Windows 无 POSIX x 位时
    该子项显式 `[SKIP]`；`test_package_release_ps.py` subprocess 显式 UTF-8 且 WSL 下不误用 `pwsh.exe`；
    `test_preflight_degradation.py` 子进程清 `GIT_DIR/GIT_WORK_TREE` 防迷你仓被外部 git 环境劫持；
    `package-release.sh` `sha256_of` 兼容 Git Bash 反斜杠转义；`test_preflight_false_green.py` 清理
    `git update-index --force-remove` 临时探针。
  - `test_extraction_parity.py`：无租约/外部租约占时只读查租约状态（不 take/release、不写真实租约文件），
    只跑 readback/字段/注册名对拍并明确 `SKIP:` 运动段、rc=0；缺语料同样明确 `SKIP:`（rc=0，不假红/不假绿）；
    仅显式设 `RGX_LEASE=off` 才用离线假机器人验证 KCL 序列。不在离线固定门清单（见 `docs/agent-sop.md` §4.1）。
  - 测试/证据：Windows `gate_core.py --offline-tests-only` 17 passed / 0 skipped / 0 failed；WSL 同命令
    16 passed / 1 skipped（test_package_release_ps 无原生 pwsh 明确 SKIP）0 failed；
    `test_package_release.py` 在 `PYTHONIOENCODING=gbk` 管道下 rc=0；`test_sweep_same_disease.py` must-fix=0；
    负控注入 `test_gate_compat.py` 失败时离线门禁 FAIL。
  - 边界：不改原 11 门判据/计数、不申请/释放真实控制器租约、不碰真机/凭据/部署/语料；纯离线脚本/文档改动。

- **`rgx-cli` 目录扫描 / `fmt roundtrip` 把不可解析 `.ls` 静默计为非程序跳过（0 可解析程序目录假 PASS）**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `scan_dir_data`（~:813）遇到 `Err(_)` 只 `ls_skip += 1`，不写
    `notes`/`issues`；`scan_dir` 文本 / `scan_dir_json_value` / MCP `scan` 只按 `issues.is_empty()` 判 PASS，
    目录只有报警日志/垃圾 `.ls`（`ls_programs=0, ls_skipped_non_program=1`）时返回 `PASS`/rc0、MCP
    `isError:false` 载荷也是 `PASS`；混合目录（good.ls + 垃圾 bad.ls）`notes:[]` 无任何说明，
    `fmt roundtrip`（~:1312）只 `skipped += 1` 也不列路径。
  - 修后：被跳过的每个 `.ls` 显式写入 `notes`（`skipped non-program .ls: <path>`，CLI 文本 `note:` / JSON 顶层
    `notes` / MCP 同源可见）；`DirReport::is_pass()`（~:747-756）为目录唯一判定入口（CLI 文本 / `--json` / MCP `scan` 共用），
    `ls_programs == 0 && ls_skipped_non_program > 0` 判 FAIL 并在 `issues` 写明
    `目录中无可解析 .ls 程序（共 N 个非程序 .ls 被跳过）`（与单文件坏 `.ls` 同口径；MCP 仍为
    `isError:false` + `verdict:"FAIL"` 报告）；混合目录仍 PASS 但 `notes` 点名全部 skipped 路径；
    `fmt roundtrip` 同样收集 skipped 路径 note，全 skipped 零程序时 rc≠0 并输出
    `FAIL … 无可解析 .ls 程序（共 N 个非程序 .ls 被跳过）`，混合目录保持 rc0 但打印 `note:`。
  - 测试：新增 `crates/rgx-cli/tests/scan_dir_nonprogram_ls.rs` 4 条：仅垃圾 `.ls`（含嵌套）目录
    `scan --json`/文本/MCP 均 FAIL 且 notes 点名全部路径、issues 说明原因；混合目录 PASS+notes 点名、
    `fmt roundtrip` rc0+note；全 skipped `fmt roundtrip`（目录与单文件）rc1+原因+note；坏 `.tp`/`.sv` 目录仍
    FAIL、干净目录（程序+blank `.tp`）PASS 正控 summary/notes 不变。反假绿负控：基线
    `/mnt/e/cargo-target/debug/rgx` 对仅垃圾 `.ls` 目录 `scan --json` 仍 `PASS` rc0、MCP `isError:false` PASS，
    混合目录 `notes:[]` 且 `fmt roundtrip` 无 skipped note（旧码下新测试必红）。
  - 边界：保留报警日志类非程序 `.ls` 跳过兼容意图；不改 `.ls` 解析器 `/PROG` 判据、不改 `check` 批量体检口径；
    纯离线 crate 改动。

- **`rgx kin fk --equiv` / `kin ik --equiv` 对非有限关节角/seed fail-closed**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `parse_joint_list` 只做 `part.parse::<f64>()`，接受
    `NaN`/`inf`/`1e999`（溢出为 ±Inf）；`kin fk --equiv --j NaN,0,... --json` 返回 rc=0、
    `j_deg:[null,...]`、`tcp` 多数字段 `null` 且仍 `"calibrated":true`（文本模式也输出 `tcp: X=NaN ...`）；
    `kin ik --equiv --seed inf,0,...` 把坏值送进求解，rc=1 但误报
    `residual NaNmm / NaNdeg (no singular face — ill-conditioned model)`。
  - 修后：`parse_finite_number_list`（`main.rs` ~:2126-2162）在解析后逐值检查 `is_finite()`，非有限
    `--j`（`--equiv`）/ `--seed` / `--pose` 统一 exit 2、stdout 为空、stderr 点名参数与 `non-finite`（坏 token
    回显）；def 链保留既有 `FkError::NonFiniteJoint` 口径（`FK FAILED <model>: joint J1 is not finite`, rc=1）。
    库层 `EquivModel::forward`（`crates/rgx-kin/src/equiv.rs` ~:692）在长度检查后逐轴拒绝非有限角并返回
    `FkError::NonFiniteJoint { axis }`；`arm_frame_joints`（~:549）对非有限返回 `None`，`geometry_map`/`geometry`
    不再产出 `Some(NaN)`。
  - 测试：新增 `crates/rgx-cli/tests/kin_equiv_nonfinite_cli.rs` 6 条（8 种非有限 token × 文本/JSON × 轮换轴、
    全 6 轴 NaN、seed 拒绝且不出现 `ill-conditioned`/`residual`、pose 拒绝、def rc=1 与长度非 6 rc=1 保持、
    合法边界与合法 seed/无 seed 正控 JSON 数值有限）；`rgx-kin` 单测新增
    `forward_rejects_non_finite_joints_before_computing` 并扩展 `joint_count_mismatch_is_an_error`（覆盖长度
    0/1/5/7 与含 NaN 的 7 元）；`main.rs` 单测补非有限 token 拒绝断言。
  - 边界：不改等效能模型几何/标定公式与 `calibrated` 含义、不改合法边界（`-0.0`/小数/科学计数/空格/负角）
    行为、不放松既有测试；纯离线 crate 改动。

- **`rgx golden diff` / MCP `diff_golden` 绕过结构校验假绿 + 未排序时间栅格 panic + 容差参数静默回落**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `golden_diff`（~:1036）与 `crates/rgx-cli/src/mcp.rs` 的 `tool_diff_golden`
    （~:1126）只 `load_report`+`parse`、未调用 `GoldenReport::validate()`：坏 `schema_version`、负
    `profiler.io_wait_s` 仍 `DIFF CLEAN` rc=0 / MCP `clean:true`；交换 `golden_synth.json` 的 `samples[1]/[2]`
    （`t_ms: 0,1000,500`）会让 `rebase_to_onset` 的 `s.t_ms - onset_t` 在 u64 下溢 panic（rc=101）；
    `golden diff a b abc` 用 `parse().ok()` 静默回落默认容差（仍 `DIFF CLEAN`）。
  - 修后：CLI/MCP 进入比较前统一对两份 report 调 `validate()`，失败走既有 `INVALID <path>: ...`（CLI 非 0 且不输出
    `DIFF CLEAN`；MCP 返回 `Err` ⇒ `isError:true`、不产生 `clean:true`）；`rgx-drive/src/golden.rs` 新增
    `time_grid_violation`（~:245），`diff_aligned`（~:268）遇任一侧非严格递增 `t_ms` 记明确 violation 并返回
    非 clean，`rebase_to_onset`（~:439）遇坏栅格原样返回并用 `saturating_sub` 杜绝下溢；CLI 位置容差改
    `parse_tol_arg`（~:1023），`abc`/`NaN`/`inf`/`-1` 等统一 exit 2 + stderr 点名 `joint_tol_deg`/`cycle_tol_pct`、
    stdout 无 `DIFF CLEAN`。
  - 测试：新增 `crates/rgx-cli/tests/golden_diff_validation.rs` 4 条（正控自差分输出逐字节不变；未排序/
    坏 schema/负 profiler/空样本 CLI+MCP 双向非 clean；容差非法 token/非有限/负数 exit 2），`golden.rs` 新增
    `diff_aligned_rejects_non_strict_time_grid_without_false_green`（重复 `t_ms` 同值旧实现假绿）与
    `rebase_to_onset_on_unsorted_samples_does_not_panic_or_underflow`（旧实现下溢 panic）2 条单测。
  - 边界：不改 `validate()` 判据/字段口径、diff 算法/默认容差/`golden` schema；合法夹具自差分与既有
    golden/rebase 用例不变；纯离线 crate 改动。

- **`rgx-kin` 姿态夹角 `acos(trace)` 近 0° 放大舍入（`slerp_pose` 半转回归假红）+ 180° 分支轴符号/取轴不稳**
  - 修前：`crates/rgx-kin/src/pose.rs` 的 `rotation_angle_deg_mat`（~:238）用 `acos((tr(RaᵀRb)-1)/2)`；
    cos 在 1 附近的 1 ulp 舍入（~1e-16）被 acos 放大成 sqrt(eps)≈1.5e-8 rad ≈ 8.5e-7°，
    使基线既有测试 `pose::tests::slerp_pose_handles_a_half_turn_relative_rotation` 在 `[0,1,0] 90°` 中点
    （矩阵真实差 ~1e-16）报差 `0.000001°` 假红；`rotate_about_axis`（~:378）同样用 acos 取角，且 180° 退化
    分支仅按 `skew` 逐分量定号，`skew` 只剩 ~1e-16 噪声时 `[1,1,0]` 半转在 `s=0.25` 轴翻号差 90°。
  - 修后：两处改用数学等价的 `atan2(‖skew(R)/2‖, (tr(R)-1)/2)`（`‖skew/2‖=|sinθ|`、
    `cosθ=(tr-1)/2`），0°/180° 两端不再放大舍入；180° 退化分支用对称部最大对角分量与非对角项恢复轴分量
    **相对符号**，全局符号按首个非零分量取正（近 180° 且 sinθ 可辨时用 skew 定向），再归一化；
    `rotation_angle_deg(_mat)` 数学口径与既有调用方行为不变。
  - 测试：原半转回归阈值保持 1e-6°/1e-12 不变，cases 扩到 9 组（0° 同向、X/Y/Z 各 90° 轴交换、X/Z 单轴 180°、
    `[0.6,-0.8]` 179.9° 近对跖与 180° 混号轴半转、`(1,1,1)` 120° 循环轴交换）；新增
    `rotation_angle_deg_is_stable_near_zero_and_half_turn`（1e-9 rad 小角、近 180°、1 ulp 阵差；旧 `acos`
    实现下小角会被报成 0°、1 ulp 差会被报成 ~1.2e-6° 必红）与 `slerp_pose_geodesic_fractions_match_axis_angle`
    （`[1,1,0]` 180° 与 `(1,1,1)` 120° 在 s=0.25/0.5/0.75 的轴角与线性位置）。
  - 反假绿：基线 278f00b 旧码该回归实测红（差 0.000001°）；修复后全绿、阈值未放宽。纯离线 `rgx-kin` crate 改动。

- **`rgx-cli` 目录扫描/`fmt roundtrip` symlink 环重复展开 + 不可读目录静默假绿**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `scan_dir_data`（~:802，现经 `walk_dir_collect`）与 `collect_ls_files`
    （~:1236）用 `p.is_dir()` 跟随 symlink 且无 visited 集合，环会被反复展开直到路径解析上限/资源耗尽
    （实测同一 `.ls` 被重复计 41 份却仍 PASS）；`read_dir` 失败被 `if let Ok(rd)` 静默吞掉，
    子目录不可读时 `rgx scan` / `fmt roundtrip` 仍可能 rc0「假绿」。
  - 修后：抽出共用 `walk_dir_collect`，按 `canonicalize` 后的目录集合防环/防重复，环/重复目录显式写
    `notes`（「skipped cyclic or duplicate directory: …」，`scan --json` 新增顶层 `notes` 数组、文本模式打印
    `note:`）；`canonicalize` / `read_dir` / 目录项读取失败一律写入 `issues`（`fmt roundtrip` 记为 `FAIL`）
    并返回非 0，不再静默跳过；合法目录计数/输出语义不变。
  - 测试：新增 `crates/rgx-cli/tests/fs_walk_robustness.rs` 4 条（unix，权限用例在可绕过 0o000 的环境自动 skip）：
    `scan` 与 `fmt roundtrip` 的 symlink 环各 1 条（断言只计 1 份、PASS/ROUNDTRIP OK 且带环 note、不 panic/不死循环）、
    不可读子目录各 1 条（断言 rc1/FAIL 且 issues 点名 `cannot read dir` + 目录名）。反假绿负控：旧实现对两条
    不可读用例均 rc0 假绿（scan PASS / `ROUNDTRIP OK`），环用例重复计 41 份且无 note（测试红）；修复后 4 条全绿。
  - 边界：仅补环/重复与读取失败处理；无环、可读（含合法子目录）输入的文件集合/计数/顺序不变；纯离线 crate 改动。

- **`rgx-cli` PR 表 JSON 的 `index`/`group`/`uf`/`ut` 用 `as u32` 静默截断（大数回绕覆盖已有条目）**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `load_pr_table`（~:3512）与 `json_key_index` 用 `as u32` 把
    JSON 整数截断；`index=2^32` 回绕成 0 并 `table.insert` 覆盖已有 PR[0]，`group/uf/ut` 大数同样静默变形。
  - 修后：`json_key_index_checked` 与 `pr_json_u32_field` 全部改 `u32::try_from` 严格校验：`index` 越界报
    `INVALID <path>: PR[<raw>] index 超出 u32 范围（最大值 4294967295）`；`group/uf/ut` 越界报
    `INVALID <path>: PR[<index>] <field>=<raw> 超出 u32 范围（…）`，拒绝发生在 `table.insert` 之前，不覆盖已有条目；
    缺失/非法类型沿用旧默认值，`u32::MAX` 合法输入逐位不变。
  - 测试：`main.rs` 新增单元测试 `pr_table_json_rejects_u32_overflow_without_wrapping_or_overwriting`：
    覆盖数组/`prs`/对象键形态的 `index=2^32`（含先有 PR[0] 的覆盖场景）与 `group/uf/ut=2^32` 共 6 负例（断言
    `INVALID` + 点名字段/`PR[...]` + `u32`），另加正控 `index=group=uf=ut=u32::MAX` 完整读回。反假绿负控：
    旧代码不拒绝该 JSON（`rgx check --pr-table` 仍继续出结果，实测 rc3 而非新代码的 rc2/INVALID），单测在旧实现上必红。
  - 边界：仅收紧超出 u32 范围的值；合法 `u32` 范围输入及缺失字段默认口径不变；纯离线 crate 改动。

- **`rgx-cli` 圆弧经由点 `P[via]` 的 `UF/UT` 帧漏换算（轨迹/碰撞几何错 + 缺帧漏报）**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `moves_from_ls_with_prepared` 只对终点 `to_rec` 应用 `--frames` 帧表，
    圆弧 `C/ARC` 的经由点 `via_rec` 直接 `record_of(via_ref)` 后取原始 `xyzwpr` ⇒ 经由点带非零 `UF/UT` 时
    仍留在用户系，圆弧几何与刀尖碰撞算错；`framed_positions`/`frames_applied`/`frames_missing` 也不计经由点，
    缺帧不进轨迹侧 `frames_missing`/note。
  - 修后：抽出 `apply_pos_frames` 公共 helper（`UF=0 && UT=0` 零帧直接 return 不变；关节表示原样保留；
    缺表位姿不动并去重记 `frames_missing`），目标 `to_rec` 与圆弧 `via_rec` 统一调用；既有目标语义不变。
  - 测试：`main.rs` 新增单元测试 `a_circle_via_point_uses_the_same_frame_table_conversion_as_the_target`
    （`UF:1` 平移 X+100 把 via x 200→300、零帧 to 不变；缺 `$MNUFRAME[1]` 时 via 保持 200 且 note 点名
    并含「不当零帧」）、`zero_frames_are_identity_for_circle_via_and_target`；新增合成夹具
    `tests/fixtures/program_circle_via_uf1.ls` 与 `check_frames_cli.rs::check_circle_via_uf1_applies_frame_and_reports_missing_frame`
    （`rgx check --frames --obstacle --json`：无帧表基线 35 采样/10 碰撞；`$MNUFRAME[1] Y+100` 后 87/11 且
    notes 留「已按 --frames 表换算」；缺 UF1 时几何保持基线并有两处 `$MNUFRAME[1]` 缺帧 note）。
  - 边界：仅修正圆弧经由点帧应用与缺帧记账；零帧/非圆弧/既有目标语义不变；纯离线 crate 改动，合成夹具不含厂商数据。

- **`rgx-cli` `kin traj` 的 `--dt` / `--assume-seconds` 缺有限正数前置校验**
  - 修前：`crates/rgx-cli/src/main.rs` 的 `kin_traj` 只做 `str::parse::<f64>()`；`nan`/`inf`/`0`/`-1` 被接受后
    进入采样（`--dt` 可能是 NaN/0/负步长），与 `plan`/`check` 的 `is_finite() && > 0` 口径不一致。
  - 修后：两个 flag 解析后统一加 `!v.is_finite() || v <= 0.0` 前置拒绝，exit 2（usage）、stderr 带 flag 名与
    positive finite 说明、stdout 无报告；`--dt` 为毫秒正有限数、`--assume-seconds` 为秒正有限数，合法值行为不变。
  - 测试：新增 `crates/rgx-cli/tests/kin_traj_bounds.rs`（3 条）：`--dt`/`--assume-seconds` 对
    `nan/NaN/inf/+inf/-inf/-1/0/1e999` 全部 rc=2、stdout 空、stderr 带 flag 名+`finite`、不 panic；
    合法 `--dt 50`、`--assume-seconds 1.5`（moves.json）与 `--dt 50 --assume-seconds 1.0`（.ls+model）
    均 rc=0 且原采样/摘要输出不变。
  - 边界：仅加强非法输入前置拒绝；合法值及既有采样输出不变；纯离线 crate 改动。

- **`rgx-cli` `check --frames` 可达性目标点绕过帧表 + PR 笛卡尔点丢 `UF/UT`**
  - 修前：`crates/rgx-cli/src/check.rs` 的 `run_check_with_resources` 虽已加载 `FrameSet` 并传给轨迹/碰撞，
    但可达性目标点仍调 `program::ls_targets_with_prs`（内部固定 `frames=None`）⇒ 非零 UF/UT 的 `.ls` 在
    `check --frames` 下轨迹/碰撞按基座系、可达性却用原始用户系位姿（漏报帧换算）。同时
    `program::ls_targets_with_prs_and_frames` 的 PR 笛卡尔分支（`e.xyzwpr`）直接 `Pose::new(...)`，
    不按 `e.uf/e.ut` 调 `fs.to_base`、也不出缺表/未应用 note ⇒ PR 点目标位置错误且可能静默按基座系通过。
  - 修后（**只改目标点口径，轨迹/碰撞既有路径不动**）：`run_check_with_resources` 的可达性入口改调
    `program::ls_targets_with_prs_and_frames(spec, model, prs, frames)`，并把 `LsTargets.notes` 合入体检报告
    `notes`（精确去重）；PR `xyzwpr` 分支按 `FrameRefs{uf:e.uf, ut:e.ut}` 调 `fs.to_base`、累积
    已应用/缺帧 note；未给 `--frames` 时对 PR 非零 `UF/UT` 明确写 note 说明「未应用用户/工具帧」（不静默按基座系）。
    缺帧表条目仍保留原始位姿并点名缺哪张表哪一号（不当零帧）。
  - 测试：新增 `crates/rgx-cli/tests/check_frames_cli.rs`（3 条）：① UF:1 程序配大平移帧 → `check --json`
    可达性由 PASS/ok=1 变 FAIL/fail=1 且报告 notes 含「已按 --frames 表换算」，缺帧表条目必出
    `$MNUFRAME[1]`/「不当零帧」note；② 未被运动引用但带非零 UF 的 `/POS` 位置缺帧 note 通过 `LsTargets.notes`
    合入报告；③ PR 表 `UF:1` 与 `UT:1` 两分支在大平移/缺表/无帧表下分别验证可达性变化、缺表 note、
    无帧表「未应用」note。`cargo test -p rgx-cli` 全过（含新 3 条）；`cargo fmt --check`、
    `cargo clippy -p rgx-cli --all-targets -- -D warnings` 全过。
  - 边界：仅修正可达性目标点帧口径与 PR 点帧应用/提示；轨迹与碰撞原路径不变，无 `--frames` 的 `/POS`
    旧行为保持不变（PR 非零 UF/UT 新增诚实 note），纯离线 crate 改动。

- **`rgx-cli` `validate-chunk` `--json` 假承诺「可拿全量结构」修复（新增 `total_failures`）**
  - 修前：`crates/rgx-cli/src/validate_chunk.rs` 先 `notes.push("…用 --json 可拿全量结构")`，随后
    `issues.truncate(MAX_ISSUES=64)`；`report_json` 只输出截断后的 `failures` 且无总数 ⇒ 用户既拿不到全量
    也拿不到总数，note 承诺为假。
  - 修后（**保守、向后兼容**）：`ChunkReport` 新增 `total_failures: usize`（截断前失败总数），
    `report_json` 新增顶层 `"total_failures"` 字段；旧字段（`failures`/`first_failure`/`notes` 等）全部保留且
    默认 CLI 文本截断语义不变（仍只展示前 `MAX_ISSUES` 条）。note 文案改为诚实说明
    「`--json` 也只保留前 64 条，`total_failures` 给总数」。
  - 测试：`crates/rgx-cli/tests/validate_chunk_cli.rs` 新增
    `truncated_failures_json_reports_total_and_honest_note`（70 帧交替跳变 → 69 条违规：断言 JSON
    `failures.len()==64`、`total_failures==69`、note 含 `total_failures`/总数且不再出现「可拿全量」、文本模式
    同样诚实）；`validate_chunk_bounds.rs` 报告字段清单同步 `total_failures` 并断言空报告为 0。
  - 边界：仅新增字段与诚实文案；既有 JSON 字段语义不变，纯离线 crate 改动。

- **`rgx-viz` `rgx-bench` 非有限参数导致测量循环永不结束 / `compute_stats`·`summarize_spike` 排序 panic**
  - 修前：`bench_core.rs` `parse_cli_args` 末尾只判 `cfg.measure_s <= 0.0 || cfg.warmup_s < 0.0`；`NaN` 使
    `<=`/`<` 均 false 而静默通过 ⇒ `cfg.measure_s * 1000.0` 为 NaN ⇒ bench 测量循环
    `measured_ms >= NaN` 恒 false **永不结束**；`--seconds inf` 同理。另 `compute_stats`（~:368）与
    `summarize_spike`（~:301）用 `sort_by(|a,b| a.partial_cmp(b).unwrap())`，输入含 NaN/非有限时 **panic**。
  - 修后（**只收紧非法输入，有限路径数值结果逐字节不变**）：`parse_cli_args` 校验改为
    `cfg.measure_s.is_finite() && cfg.measure_s > 0.0`、`cfg.warmup_s.is_finite() && cfg.warmup_s >= 0.0`、
    `cfg.gate_fps.is_finite()`，NaN/±Inf 返回含 flag 名的明确 `Err`（映射到 `EXIT_USAGE`）；两处
    `sort_by(|a,b| a.partial_cmp(b).unwrap())` 改为 `sort_by(|a,b| a.total_cmp(b))`（NaN 确定性排序，不 panic）。
  - 测试（`bench_core.rs` `#[cfg(test)]`）：`parse_cli_args_rejects_non_finite_seconds_and_warmup`
    （`--seconds NaN/inf/-inf`、`--warmup nan`、`--gate NaN` 均 `Err` 且含 flag 名）、
    `compute_stats_and_summarize_spike_tolerate_nan_without_panic`（`compute_stats(&[1.0, f64::NAN, 2.0])`
    与含 NaN 的 `summarize_spike` 均不 panic）。`cargo test -p rgx-viz` 全过。
  - 边界：仅加固非法/非有限输入；`--seconds 0`/负值仍按原口径 `Err`（0 不合法），有限参数下 stats/报告字段不变。

- **`rgx-fmt` `.sv` `parse_instance` 失败回滚精确化（只丢本次新增叶子，防误删同前缀兄弟叶子）**
  - 修前：失败回滚按 `prefix` 前缀匹配（`out.keys().filter(|k| k.starts_with(prefix))`）删除所有以当前
    实例前缀开头的键。若 `out` 里已有**别的**以此前缀开头的键（如已解析好的兄弟 `$REC_X`，或前缀恰是
    另一键前缀），失败回滚会把**先前已解析好的兄弟叶子一并删掉**；release 下 `debug_assert!` 不触发 ⇒
    **静默少叶**。
  - 修后（**只改失败回滚的删除范围，成功路径逐字节不变**）：函数入口捕获 `out` 已有键快照
    `start_keys: HashSet<String>`；失败时只删除「不在 `start_keys` 里的键」（即本次调用新增的叶子），
    恢复到进入时状态。递归子实例各自持有自己的快照，回滚只删各自新增，组合正确。
  - 测试（`sv.rs` `#[cfg(test)]`）：`parse_instance_rollback_removes_only_added_keys`（新增半截叶子被删、
    既有非前缀键保留、`out.len()` 恢复到进入前）、`parse_instance_rollback_keeps_prefix_sibling`（预置
    同前缀兄弟 `$REC_OTHER`，失败后仍在，旧实现因 `debug_assert` 会在此失败）；`cargo test -p rgx-fmt` 全过
    （lib 121 passed）。
  - 边界：仅改失败回滚删除范围；成功路径键/值/布局逐字节不变，既有断言语义未改。

- **`rgx-geom` 三角形窄相 `triangles_intersect` 对非有限输入 fail-closed（`triangles_intersect_checked`，防 NaN 静默漏报）**
  - 修前：公开窄相 `triangles_intersect(a,b)->bool` / `triangle_distance` 直接吃 `Triangle`；输入含
    NaN/±Inf 时 `strictly_one_side` 的 `d>0` 对 NaN 恒 false（不拒绝），`crossing_interval` 可能得空
    `pts`（`lo=+INF`/`hi=−INF`）⇒ 区间比较恒 false ⇒ **静默返回「不相交」**。间隙/碰撞以「不相交 =
    不碰撞」依赖，构造含 NaN 的 `Triangle` 直接调用会**静默漏报**。（注意：`TriMesh::new` 已拒非有限
    顶点，正常网格路径不受影响；问题在公开 API 直传构造三角形。）
  - 修后（**纯 additive，不改有限输入结果**）：新增
    `pub fn triangles_intersect_checked(a,b)->Result<bool,GeomError>`——先校验 `a`、`b` 全部 6 顶点
    `is_finite()`，任一非有限返回既有 `GeomError::NonFiniteCoordinate`，否则走原求交逻辑返回 `Ok(bool)`；
    `triangles_intersect` 改为 `triangles_intersect_checked(a,b).unwrap_or(false)`（签名/语义不变，文档补
    「非有限按不相交返回 false，需 fail-closed 用 checked 版」）；新增
    `pub fn triangle_distance_checked(a,b)->Result<f64,GeomError>` 同理，`triangle_distance` 保持原样并补
    文档。求交核心抽成内部 `triangles_intersect_impl` 复用，**不新增 enum 变体**（复用 `NonFiniteCoordinate`）。
  - 测试：`tri_tri` 新增 `checked_rejects_nonfinite`（NaN/+Inf/−Inf 注入 a/b/双面均 `Err(NonFiniteCoordinate)`，
    含 `triangle_distance_checked`）、`checked_matches_bool_on_finite`（有限 4 对 `checked==Ok(bool)`、
    `distance_checked==distance`）、`bool_api_nonfinite_returns_false`（旧 bool API 非有限仍 false、不 panic）；
    `cargo test -p rgx-geom` 全过。
  - 边界：有限输入结果逐字节不变；仅新增 checked 入口 + 旧 bool API 对非有限由「随 NaN 抖动」统一收敛为
    `false`（与历史静默漏报结果一致，不改变既有断言语义）。

- **`rgx-geom` `Aabb::from_points` 拒收非有限坐标（防包围盒静默漏点 / 非保守）**
  - 修前：`Aabb::from_points`/`extend_point` 用 `f64::min/max`，而 Rust `f64::min/max` **遇 NaN 返回
    另一操作数**（即忽略 NaN）⇒ 点集里含 NaN/±Inf 的点会被静默丢弃、包围盒漏点；点全为 NaN 时
    `from_points` 仍可能返回某个退化 `Some`。宽相/碰撞依赖 AABB 保守性，漏点 = 潜在漏报。
  - 修后：`from_points` 保留原签名，但内部先整体做 `is_finite` 校验，任一坐标为 NaN/±Inf 即返回
    `None`（保守：调用方据此拒绝/降级，不再拿到漏点的盒）；`extend_point` 加 `debug_assert!`（非
    有限坐标即调试期捕获）+ 文档说明 NaN 会被 `min/max` 忽略；`bvh.rs` 唯一外部调用点补注释
    （`TriMesh::new` 已拒绝非有限顶点，`expect` 仅防御、不会新增 panic）。
  - 测试：`aabb` 新增 `from_points_rejects_non_finite`（NaN/+Inf/−Inf/全 NaN/空集均返回 `None`）、
    `from_points_valid_result_unchanged`（合法点集逐轴 min/max 精确相等且盒包含所有点）；
    `cargo test -p rgx-geom` 全绿。
  - 边界：合法点集数值结果逐字节不变；仅对非有限输入由「静默漏点」改为「返回 `None`」。

- **`rgx-geom` 实时碰撞校验 BVH 与网格指纹，拒绝用错配索引（防越界 panic / 静默错判）**
  - 修前：`Bvh` 不记录任何网格指纹，`PlacedMesh.mesh`/`bvh` 均为 `pub`；`colliding_pairs_realtime`
    直接把 `bvh::candidate_pairs` 返回的三角形序号拿去 `a.mesh.triangle_vertices(i)`（无边界检查）。
    多 mesh 并存时传入**不匹配的 bvh**（例如 meshA + bvhB）会越界 panic，或在不越界时静默取错
    三角形、得出错误碰撞结论。
  - 修后（additive，不改数值路径）：`Bvh` 增 `triangle_count: u32` 指纹字段，`build` 时存
    `mesh.triangle_count()`，新增 `pub fn triangle_count(&self) -> usize`；`GeomError` 加变体
    `BvhMeshMismatch { a_bvh, a_mesh, b_bvh, b_mesh }` + `Display`；`colliding_pairs_realtime` 在
    `validate_gap` 后校验每侧 `bvh.triangle_count()==mesh.triangle_count()`，不等返回
    `Err(GeomError::BvhMeshMismatch{..})` 而非 panic/继续（`colliding_pairs_exhaustive` 不用 bvh，未改）。
  - 测试：`collide` 新增 `realtime_still_works_when_bvh_matches_mesh`（合法路径不误伤）、
    `realtime_rejects_bvh_mesh_triangle_count_mismatch`（a/b 两侧错配均返回 `BvhMeshMismatch`，
    覆盖「越界 panic」与「静默错判」两种旧故障）；`bvh` 的 `build_partitions_all_prims` 增
    `triangle_count()` 断言；`cargo test -p rgx-geom` 全绿。
  - 边界：仅新增校验 + 只读 `triangle_count` getter，合法输入的碰撞结果集逐字节不变。

- **`rgx-kin` `posegen` 程序名在序号 ≥10000 时不再超 12 字符（`rgx gen poses --count` 加显式上限）**
  - 修前：程序名生成用 `stem` 前 8 字符 + `format!("{head}{i:04}")`；`i ≥ 10000` 时序号变 5 位、总长
    13 > 团队约定 ≤12，`--count` 还会静默产出这批非法名。
  - 修后：按序号位数反推 head（`digits = i.to_string().len().max(4)`，`head = stem.take(12 - digits)`），
    任何序号下程序名都 ≤12 字符；`rgx gen poses --count` 在解析处显式限制 `≤ 100_000`，超限报 usage 错误、
    不生成非法名。
  - 测试：`posegen` 新增 `program_names_stay_within_12_chars_past_10000_poses`（`count=12000` 全量断言
    ≤12 字符、唯一、首字符 ASCII 字母并跨过 4 位序号边界）；`genpose_cli` 增加 `--count 100001` 拒绝用例；
    `cargo test -p rgx-kin` / `-p rgx-cli` 全绿。
- **`rgx-kin` `traj` 三点圆弧退化判定改相对容差（mm 级近共线不再算出 ~1e12 半径）**
  - 修前：`Arc::build` 的共线/退化判据是绝对阈值 `1e-9`，对 mm 级坐标过松：near-collinear 三点（如
    `from=(0,0,0) via=(1000,0,0) to=(2000,1e-6,0)`）会被接受并算出荒谬的大半径。
  - 修后：`norm(n) <= 1e-9 * norm(a) * norm(b)`（sin 夹角）、`norm(b_perp) <= 1e-6 * norm(b)`、
    `y2.abs() <= 1e-6 * norm(b)`；`norm(a)`/`norm(b)` 为 0 直接 `DegenerateArc`（零向量保守拒绝）。
  - 测试：`traj` 新增 `nearly_collinear_arc_with_mm_scale_coordinates_is_rejected`；既有
    `circular_move_passes_through_via_at_half_way` / `degenerate_arc_is_rejected` 仍过。
- **`rgx-kin` `config_fit` 机构量合并写入 + 缺量不再被静默当成负支（`rule_value`→`Option`）**
  - 修前：`attach_geometry` 每次新建 `BTreeMap` 整体覆盖 `s.geo`，第二个量会抹掉第一个；`rule_value` 缺
    机构量返回 `f64::NAN`，而 holdout / 逐字母一致率 / `branch_ok` 没守卫 ⇒ NaN 比较恒 false，缺量样本
    会被静默算成「负支」（与负标签比较时甚至记成答对）。
  - 修后：`attach_geometry` 改 `s.geo.get_or_insert_with(BTreeMap::new).insert(...)` 合并写入；`rule_value`
    返回 `Option<f64>`（缺量/非有限 → `None`），三处消费点把 `None` 记「不可评估」（不计入 agree、不当作
    负支），新增 `FitReport.unevaluable` 计数并在报告文本/`needs` 里点名；`fit_letter` 机构量拟合路径同步
    改为 `None` 早退。
  - 测试：`config_fit` 新增 `attach_geometry_merges_multiple_quantities_instead_of_overwriting`、
    `rule_value_reports_missing_geometry_as_none_not_nan`、
    `missing_geometry_sample_is_not_counted_as_negative_branch_in_holdout`（缺 geo 样本不再被算作负支）；
    `cargo test -p rgx-kin` 全绿。

- **`rgx-kin`：`slerp_pose` 在相对旋转 ≈180° 时不再静默退化为「不转」（精确 180° 单轴翻腕现在真的转一半）**
  - 修前：`pose.rs` 的 `rotate_about_axis` 在 `sin_ang.abs() < 1e-12`（相对转角 ≈180°）直接
    `return IDENTITY`（注释「轴不唯一，按不转处理，调用方需避免」），但 **无任何调用方保证** ⇒
    `slerp_pose` 对 `0<s<1` 恒等于 `from`、仅 `s==1` 跳到 `to`，180° 翻腕/翻法兰的 L/C 轨迹中间采样
    **静默失真**。另 `sin_ang` 在 `1e-12~1e-8` 时轴 = `skew/极小值` 且**未归一化**，Rodrigues 出非正交阵
    ⇒ `Pose::from_mat4` 出垃圾 WPR。
  - 修后（不改 `pub` 签名）：退化判据由 `sinθ<1e-12` 放宽到 `sinθ<1e-6 且 ang>π/2`（精确 180° 反算
    `sinθ≈1e-8`，旧的 1e-12 漏判会误入 `skew/(2sinθ)` 拿噪声轴）；退化分支改用**对称部** `S=(m+mᵀ)/2`
    （θ=π 时 `S=2aaᵀ−I`）取轴 `|aᵢ|=sqrt(((Sᵢᵢ+1)/2).max(0))`、符号取 skew 元素、**归一化**后走同一
    Rodrigues（`ang=π`，`th=π·s`）；非退化分支也先对轴 `(ax,ay,az)` **归一化**再用。⇒ 精确 180° 单轴翻腕
    现在真的转一半，中间姿态阵正交。
  - 测试：`pose.rs` 新增 `slerp_pose_handles_a_half_turn_relative_rotation`（相对 0/90/179.9/180°，
    中点矩阵正交 `<1e-9`、端点精确、180° 中点=绕同轴真半转而非 from；180° 用混号轴钉符号）；
    `cargo test -p rgx-kin` 全绿。
- **`rgx-kin` mimic 覆盖直方图 `bin_counts`/`fixed_edges` 空/单边边界不再 panic 或产 NaN（小防御修）**
  - 修前：`bin_counts` 无条件 `edges.len() - 1`，以及 `idx = bins - 1` / `edges[bins]`；`edges` 为空
    （`len()-1` 下溢 panic）或单元素（`bins==0` 时 `bins-1` 下溢 / `edges[0]=edges[1]` 越界）会 panic。
    `fixed_edges(lo, hi, 0)` 因 `0 as f64 / 0 as f64 = NaN` 会造出 `[NaN]`。
  - 修后：`bin_counts` 入口 `if edges.len() < 2 { return Vec::new() }`，`bins = (edges.len()-1).max(1)`；
    `fixed_edges` 对 `bins == 0` 明确返回空 `Vec`（不造 NaN）。既有常量调用（关节/姿态 12 桶、
    TCP 位置自适应 10 桶）行为不变。
  - 测试：`crates/rgx-kin/src/mimic.rs` 新增 `bin_counts_handles_empty_and_single_edge_without_panic`
    （`edges=[]`/`[x]` 返回空不 panic、空输入值给全零计数）与 `fixed_edges_zero_bins_is_empty_and_never_nan`
    （`fixed_edges(...,0)` 为空无 NaN、12/10 桶边数与有限升序不变）；`cargo test -p rgx-kin` 全绿。

- **`rgx plan` 的 `--dt/--tcp-radius/--gap/--assume-seconds` 前置校验（对齐 `rgx check` 口径）**
  - 修前：`plan` 只做 `str::parse::<f64>()`，`NaN`/`Inf`/负数/0 会被填进参数后一直跑到完整
    批次采样才以 `move N: …` / `collision check failed` 报错；与 `check` 的 `validate_gap`（非负有限）
    / `validate_tcp_radius`（正有限）口径不一致。
  - 修后：解析处即前置拒绝（rc=2、stderr 带 flag 名、stdout 无报告、不 panic）：`--dt>0` 有限、
    `--assume-seconds>0` 有限、`--gap` 复用 `validate_gap`、`--tcp-radius` 复用 `validate_tcp_radius`；
    `validate_gap`/`validate_tcp_radius` 提为 `pub(crate)` 单一事实源。
  - 测试：`crates/rgx-cli/tests/plan_numeric_bounds.rs`（nan/inf/负/0 前置拒绝、gap 0 合法）；
    `cargo test -p rgx-cli` 全绿。

### Changed

- **README / release-notes 标注 v0.2.1 已知 #275 回归（#283）**
  README 顶部与 Windows 桌面版两处新增「已知回归提示（v0.2.1 Latest）」：`v0.2.1` tag 二进制
  `rgx compat` 含 #275 回归（`prog_name_underscore` 误拒 796 份真实 `.ls`），修复 `a6fa6c7`（#277）
  仅在 `main`、尚未入 tag；同步更新 v0.2.1 下载资产名/大小/SHA256SUMS/sha256，v0.2.0 降为历史版本，
  `docs/release-notes/v0.2.1.md` 同步回归提示。

- **G2.1 后续：整体包含第 21 组构造用例 + `point_inside` BVH 保守射线候选加速（issue #5 后续）**
  - `crates/rgx-geom/tests/collision_cases.rs` 保留 20 组表面用例与原 `colliding_pairs_*` 表面语义不变，
    新增 `g21_containment_case_21`：嵌套盒→`Interference::Containment`、错位盒→`Surface(非空)`、
    远离→`None`；负控断言旧 `colliding_pairs_exhaustive/realtime` 在嵌套盒仍返回 0 对；1mm 边界三连仍由用例 1/2/3 钉死。
  - `crates/rgx-geom/src/bvh.rs` 新增 `Bvh::ray_candidate_triangles`（slab 粗测 + 相对坐标量级 1e-9 外扩，只剪确定无交/背后节点）；
    `crates/rgx-geom/src/collide.rs` 的 `point_inside` 改为走 BVH 保守候选，仍用同一 `ray_hits_triangle` 判定全部候选；
    新增 `point_inside_checked`/`point_inside_full_scan` 与 `GeomError::BvhMeshMismatchHost`：BVH/网格三角形数错配时
    `point_inside` fail-closed 返回 false、`point_inside_checked`/`interference` 显式 Err，不 panic。
  - 测试（`collide.rs` 单测）：N=512 随机盒/随机位姿/内外部+边界+近表面点的 BVH vs 全量逐点一致；盒外/顶点/棱/面/擦边、
    NaN/Inf 探针、近退化薄片与错配 BVH 负控；7500 三角形细分盒大网格候选/耗时对比（实测 avg_candidates=8.12/7500、
    max=65、fast≈4.36ms vs full≈206ms（speedup≈47x，debug；数字随机器带量级））；`g21_containment_case_21` 负控：临时改反
    包含判定/删包含分支时该用例必红。
  - 文档：`docs/acceptance-gates.md` G2.1 行改为「20 表面 + 1 包含」并同步 BVH 等价性/错配 fail-closed 口径；本 CHANGELOG 与
    `docs/handoff-2027-01-02.md` 续节同步。

- **文档真源收敛 + 防漂移门（docs truth drift）**
  - `docs/acceptance-gates.md` G3.1 收敛为 T-03 已收（2026-12-12，需求 v30–v34；`39336d2`/`113859d`：
    真机 27/27、`rgx kin fk --json` geometry、`rgx kin cfg` 真 cfg、`kin ik --config`/MCP `derive_with_model`），
    删除旧「仍未闭（条款级）/ FANUC 语义仍未确认」挂账。
  - `PROGRESS.md` 顶部当前任务与时间线 12-10/11/12/13 同步（T-03 收口、K4 已收口、G3.1① 1226/1226、
    requirements v92、2027-01-02 更新）；T-06/T-03 复选框同步为 `[x]`（与 `docs/pending-todos.md` 一致）。
  - `docs/pending-todos.md` 表头刷新：列出 issue 级状态 **#8/#18/#49/#51/#265**（#8 离线核心+轨迹输入已入 main、
    判据①待仿真回读；#18 Mac 发版按 Q2=A/v8 暂缓；#49 工具链证据已落、门本体转 #51 几何真源 data-gate；
    #265 已由 #318 改固定余量口径），T-03 摘牌；`docs/plan.md` T-03 挂账同步清零。
  - `docs/handoff-2026-12-27.md` 顶部标注**历史记录**：对应 PR #309–#317 均已合入 main
    （`5d3374f`…#317 `87d5e30`）；提交里的 `Refs: #5` 是当日挂载串号，不表示属于 issue #5。
  - 防漂移门：新增 `crates/rgx-cli/tests/docs_truth_drift.rs`（正控读仓内 5 份文档；负控把 6 类旧句逐条注入
    临时副本，门必须变红；未注入必须通过）。`crates/rgx-cli/tests/docs_claims.rs` 同步当前英文 README 首页
    与 v0.2.1 release notes 契约（旧断言已失效导致基线 `docs_claims` 2 条红）。
  - 验证：`cargo test -p rgx-cli --test docs_claims --test docs_desensitize --test docs_truth_drift` 全绿；
    `cargo fmt --all -- --check` / `cargo clippy -p rgx-cli --all-targets -- -D warnings` rc=0。

- **CLI 帮助文案与实际行为对齐（`rgx --help` / `rgx gen poses` / `rgx mcp`）**
  - `rgx --help` 结尾原称「子命令参数也可用 `rgx <command> --help` 查看」，但实际只有
    `kin cfit`/`kin efit`/`kin augment`/`gen poses`/`fmt syntax-coverage` 实现了 `--help`，其余落到
    unknown flag rc2；改为准确表述（列出支持的子命令，其余指向 `rgx help <topic>`）。
  - `rgx gen poses` 的 `--boundary-band` / `--boundary-count` 已实装但 USAGE 与总帮助均未列，补齐。
  - `rgx mcp` 帮助原称「只读 MCP stdio 服务」，但 `emit_ls` 的 `out`/`pr_table_out` 会落盘且可覆写；
    改为「14 只读，emit_ls 可选落盘会覆写目标」。

- **`rgx kin selrate` 文本 note 的 `model_gate_pass` 与退出码统一为「双门」口径（含姿态门）**
  - 修前：`calibrated()` 分支打印的 `note: 等效模型已与 S4 采样对拍（model_gate_pass={}）`
    只算 `model_known>0 && model_ok==model_known`（位置门），漏了姿态门 `model_ori_ok`；
    而 `--model-only` 退出码门（同函数）与 JSON 字段用的是**三条件**（位置 + 姿态）。
    后果：位置全过、姿态未过时会敲出 `model_gate_pass=true`，但退出码却 FAIL ⇒ 文本与退出码打架。
  - 修后：该行改用同函数已有的 `model_gate_pass`（三条件，与退出码门同口径），不自算单门。
    只改这一处**人类可读文本**；`--json` 的 `model_gate_pass` 字段与退出码语义均未改动。
  - 测试：`cargo test -p rgx-cli` 全绿（无断言依赖该 note 文本，JSON 字段断言不受影响）；`cargo build` OK。

- **`rgx fmt tpbytes` 不再静默跳过坏行（坏 JSON / 缺 `tp_path` / `error` 记录计入 `bad_lines=` 并判失败）**
  - 修前：`fmt_tpbytes` 对解析失败、无 `tp_path`、带 `error` 字段（`crosscheck_tp.mjs` 真实会产出
    `{tp_path,error}`）的记录直接 `continue`，不计数；混合好行 + 坏行时 `files>0` 且 `bad=0` ⇒
    误报 `TPBYTES OK` + exit 0。现照 `fmt_tpcheck` 先 `total+=1`，三类跳过计入 `bad_lines`
    （与 `bad_pos` 分开），摘要行追加 `bad_lines=`，判定改为
    `files==0 || bad_pos>0 || bad_lines>0` ⇒ 失败。
  - 语料核查：本机无 `D:\roboguide-rust-data\tpcheck_corpus.jsonl`（语料门 SKIP）；仓内落卷记录
    `tpcheck` 527/527 `mismatch=0`（`total==ok` ⇒ 语料无 error/坏行）与 `tpbytes` bad=0，故不会把既有语料门由绿变红。
  - 测试：新增 `crates/rgx-cli/tests/tpbytes_bad_lines_cli.rs`（好行通过 / 混合坏 JSON 行失败 /
    混合 `error` 记录失败 / 缺 `tp_path` 计 `bad_lines`）。

- **rgx-viz `replay::parse_plan_jsonl` 不再静默吞坏行（对齐 `studio::traj::Traj::from_jsonl_str` 契约）**
  - 修前 `joints` 用 `as_array()` 取值：字符串/数字/对象等**非数组类型**会被静默并入 `skipped`
    （docstring 却承诺「不是 6 个数 ⇒ 报错」）；`t_s` 缺失或非数值则 `unwrap_or(0.0)` 静默成 0，
    时间轴整体塌成同一时刻。现在：`joints` 缺键/`null` 仍保留 missing 语义（跳过并计数），
    **存在但非数组 / 长度≠6 / 含非数值或非有限值 ⇒ `Err`**；`t_s` 缺失 / `null` / 非数值（含字符串
    `"0"`）/ 负值 / 非有限 ⇒ `Err`。口径直接照 `studio/traj.rs`，不自造第二套。
  - 调用方未变：`bin/rgx-plan-rrd.rs` 只透传 `Err`（`FAIL …` + exit 2）。
    生产端 `rgx plan --out` 每行必写 `t_s` 且 `joints` 为数组或 `null`，不受收紧影响。
  - 测试：`replay.rs` 新增 `parse_plan_jsonl_rejects_non_array_joints_and_bad_t_s`
    （非数组 joints / 缺 t_s / t_s 非数值与负值 三类负例 + `joints:null` 正例），
    原 `parse_plan_jsonl_keeps_good_rows_and_counts_skips` 保留。
  - 验证：`cargo test -p rgx-viz`（174 + 各集成测试全绿）、`cargo build --workspace`、
    `cargo clippy -p rgx-viz --all-targets`、`cargo fmt --check` 均通过。

- **rgx-kin 解析期校验：有关节节但缺 J1 轴（`JointAxisIndex="0"`）的 def 现在报错**
  - `model::build_chain_from_unit` 在既有 `NoJointLinks` 检查之后加一条：串联链里必须存在
    `joint_axis_index == 0` 的关节节，否则返回新变体 `ModelError::NoJ1Joint`（含 `Display`）。
    修前这类畸形 def（历史上真出过丢 `Axis1` 的解析 bug）能一路解析成功，`fk` 找不到 J1 时
    `.unwrap_or([0.0; 3])` 把基座偏置静默归零 ⇒ 算出一份**看似正常但整体平移错**的位姿。
  - **不动 FK 层**：`fk.rs` 的 `unwrap_or([0.0; 3])` 与 `PreparedModel::new` 签名均未改
    （解析期是唯一新增防线；直接手搓 `RobotModel` 的调用方行为不变）。
  - 正常 def 行为逐字不变：仓库全部合成夹具与本机真库 156/156 `-3d.def` 解析率不变
    （`whole_library_parse_rate_is_reported`：parsed=156 failures=0）。
  - **对外 semver 提示**：给 public `ModelError` 加变体属 breaking change
    （下游 exhaustive `match` 需补 arm；内部可控）。工具面/写闸/真机均未触碰。
  - 测试：`model.rs` 单测 `rejects_chain_without_a_j1_axis`（缺 J1 的合成 def 必须
    `Err(NoJ1Joint)`；正常夹具仍解析且 J1 在链里）。

- **rgx-kin 边界校验：blend 负时长 / envelope 轴下标 panic**
  - `blend::blended_transit_seconds` 当 `straight_leg_mm < geo.tangent_mm` 时不再返回 `Ok(负秒)`，
    改为 `Err(BlendError::LegShorterThanTangent { leg_mm, tangent_mm })`（新增变体 + `Display`）；
    `leg == tangent` 与 `leg > tangent` 结果不变。
  - `envelope::SpeedEnvelope::axis_speed_deg_s` 入口校验 `axis < 6`，越界不再下标 panic，
    返回 `Err(EnvelopeError::AxisOutOfRange { axis })`（新增变体 + `Display`）。
  - **对外 semver 提示**：给 public `BlendError` / `EnvelopeError` 加变体属 breaking change
    （下游 exhaustive `match` 需补 arm；内部可控）。CLI/MCP/GUI 工具面与默认口径均未改。
  - 测试：`tests/blend_geometry.rs` 加 `leg < tangent` 负例与 `leg >= tangent` 正例；
    `tests/envelope_bounds.rs` 加 `axis = 6` / `usize::MAX` 负例。

- **程序名校验默认放宽到真机名（#276，API/CLI/MCP/GUI 同源）**
  `rgx-fmt::emit` 新增硬长度上限常量 `MAX_PROG_NAME_HARD_LEN = 36`（保留旧
  `MAX_PROG_NAME_LEN = 12` legacy 值不改）；`ProgramNamePolicy::default()` 改为
  `{ max_len: Some(36), require_digit: false }`（真机 2928 个 `/PROG` 名最长 35、41.8% 不含数字，
  旧「≤12 + 必含数字」默认会拒掉 89.5% 真机名）；新增 `ProgramNamePolicy::strict()`
  （`{ Some(12), true }`，旧团队约定 opt-in）与 `lint_program_name(name) -> Vec<ProgramNameIssue>`
  （把「必须含数字」降为 advisory，绝不 `Err`）。`check_program_name*` 只拦
  `hard_errors ∪ TooLong`，`MissingDigit` 不再 `Err`；超过 36 一律硬拒（进 `hard_errors`）。
  GUI `validate_program_name` 的 `valid` 只由 `hard_errors` 决定（>36 硬拒，`team_warnings` 仅提示）。
  CLI 新增 `--strict-name`（走旧严格），`--allow-nonstandard-name` 变 no-op/deprecated（默认已宽）；
  MCP `emit_ls` 增 `strict_name`、`allow_nonstandard_name` 标废弃；`--json.name_policy` 取值改为
  `default`|`strict`。**这是对 R-RUST-1（v88）默认严格口径的修正**：#276 按真机实测把默认由严格
  改为宽，旧严格约定保留为 `strict()`/`--strict-name` 显式 opt-in。

### Added

- **`rgx kin augment` 支持 golden-samples 示教轨迹输入（#8）**
  `rgx_kin::mimic::parse_kin_calib_jsonl` 在既有 kin_calib JSONL 之外支持 `rgx-golden/v0.1` 形态的
  轨迹行：一行含非空 `samples[{t_ms,j_deg}]`，`t_ms` 必须有限且同一行内严格递增；一行按
  `samples` 顺序展开为多帧（0 基 `frame` 连续，`line` 保留原物理行号；`id` 缺省回落非空
  `program`，再回落 `lineN`），可与普通单帧行混排。`--factory-out` 产出的 `variants.jsonl`（golden
  schema）可直接回喂作 `--samples`。非法 `samples` 形状/空数组/缺 `j_deg`/坏 `t_ms`/非递增/坏
  `program` 均带行号退出 2（fail-closed）。测试：`rgx-kin` 新增 2 条单测（展开+帧/行号、10 类
  坏形态拒绝）、`mimic_cli` 新增 golden 轨迹端到端（2 帧×5 变换=10 尝试/8 接受/2 可达拒绝、
  factory 回喂 10 样本、坏 t_ms 负控 exit 2）。
- **`rgx-kin::traj` 类型加性切片：`Speed::Percent` / `CntPolicy::Blend` 变体（#R1）**
  `traj::Speed` 新增 `Percent(f64)`（J 运动 FANUC `%` 口径，`duration_s` 报
  `TrajError::PercentNeedsEnvelope`，需 opt-in `Move::duration_with_envelope(&SpeedEnvelope)`
  经包络换算）；`traj::CntPolicy` 新增 `Blend`（`sample_with` 报 `TrajError::BlendNeedsModel`，
  真混合采样待模型）。给二者补 `Display`。`Seconds`/`MmPerSec` 的时长/采样逐位不变，`sample_with`
  签名不变。**对外 semver 提示**：给 public `traj::Speed`/`CntPolicy` 加变体属 breaking change
  （下游 exhaustive `match` 需补 arm；内部可控）。
- **`rgx compat scan --baseline` 回归判定 + release-gate 第 11 门（#284）**
  `rgx compat scan` 新增 `--baseline <json>`：与登记基线（schema `rgx/compat-baseline/v0.1`）
  逐份比对，新增拒收（基线 `loadable=true` → 现状 `false`）> 0 即 `exit 1`；`--json` 追加
  `baseline_diff`（`added` / `missing` / `new_rejects` / `resolved_rejects` / `changed` / `summary`）。
  坏基线 / 全缺失不假绿。`scripts/gate_core.py` 第 11 门改调 `rgx compat scan --baseline --json`
  （Python 只编排/呈现，判据在 Rust 侧单一实现），语料/基线缺仍 SKIP（`--require-corpus` 判 FAIL）。
- **`rgx reach --frames`：非零 UF/UT 的 C2 对拍（#285）**
  `rgx reach` 接入 `--frames <file>`，与 `rgx check` 共用同一 `load_frames` 解析器与
  `program::ls_targets_with_prs_and_frames` 取点口径（先 UF 后 UT，再对笛卡尔目标求解）；
  帧表缺失/坏文件按输入错 `exit 2`（fail-closed，不静默按 UF=0 算）；`--json` 时帧表说明走
  stderr，stdout 仍是单个纯 JSON。

### Tests

- **`rgx kin augment` 过滤/输出契约固定 seed 属性回归（#8）**
  - `crates/rgx-kin/src/mimic.rs` 新增固定 seed（SplitMix64 `0x2027_0102_0008_0001`，6 样本 × 6 变换 =
    36 尝试；含 limits/coupling/acceptance/self-collision 闭包）属性测试 + 契约复核器：
    - accepted 逐条独立复核：离线 FK 回读 ≤0.05mm/0.01°、target 变换重算、单轴限位 / 耦合 / 接受面 /
      自碰闭包、IK 可达+过滤复核、`cfg` 重算、JSON 诚实标记（`arrived=true`、`pending_real_readback=true`、
      `verification=offline_fk_ik_roundtrip`，不得带 rejected 层 `criterion`）；
    - rejected 逐条结构化字段（`variant_id`/`frame`/`source_line`/`source_id`/`transform_id`/`criterion`/
      `detail`/`target_xyzwpr_f2`/`candidate_joints`）+ criterion 与候选复核自洽（reachability 候选 FK
      超门或 IK 不可达复核；其余四类与 `candidate_rejection` 一致）；
    - accepted+rejected 的 id 恰好覆盖 attempted 且不重叠；同输入双跑 `AugmentResult` 与
      `accepted_jsonl` 逐字节一致；
    - 负控：accepted 注入 NaN / 越限位 / 必碰闭包 / 重复错层、rejected 清空 id / 越界 frame / 删行，
      契约复核器全部必须报错（测试内断言 Err）。
  - `crates/rgx-cli/tests/mimic_cli.rs` 新增固定 seed CLI 契约测试：生成 samples/transforms 后同路径双跑
    `rgx kin augment --factory-out`，stdout、out、report、`variants.jsonl`、`filter_report.jsonl` 全部逐字节
    一致；复核 report/rejections/factory 交叉映射与排序、`pending_real_readback=true` 与
    `criterion_1_simulation_readback=PENDING_REAL_SIM_OR_CONTROLLER` 诚实口径；负控注入错层 accepted/rejected
    同 id、坏 j_deg 长度、非有限 `xyzwpr_f2`、非法 report/filter criterion、filter 映射缺失/映射错、
    `pending_real_readback=false` ⇒ 复核器必须红。
  - 验证：`cargo test -p rgx-kin --lib mimic` 11 passed、`mimic_strict` 7 passed、
    `cargo test -p rgx-cli --test mimic_cli` 10 passed；fmt/clippy rc=0。

- **`rgx g24 merge` CLI 级合成夹具证据（#49，G2.4 工具链）**
  - 新增合成 JSON 夹具：`tests/fixtures/g24/layout_frames_synth.json`（`JIG01_LH` 的 `P=null` 缺分量、
    `JIG02_RH` 6 分量齐全、`TIPDRESS` 布局层独有）、`controller_mnuframe_synth.json`、
    `layout_frames_conflict_synth.json`（`JIG02_RH.X` 差 8.87mm 冲突）、
    `layout_frames_duplicate_synth.json`（同名 `DUP_FR` 重复帧）。
  - `crates/rgx-cli/tests/scene_cli.rs` 新增
    `g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates`：正控等值保留 + `P` 缺分量补齐 +
    布局层独有帧保留（`merged frames=3 filled=1 overlap_checked=11 worst_delta=0`）；负控冲突
    exit 1（stderr 点名 `JIG02_RH`/`X`/不一致/不合并，不落盘）；重复帧 exit 3（点名 `DUP_FR`/拒绝静默覆写，
    不落盘）；失败路径无残留文件。
  - `docs/g24-issue49-closeout.md` §2.3/§3 判据 5 由 ⚠ 证据指向收口为 ✅ 实跑证据；验证：
    `cargo test -p rgx-cli --test scene_cli` ⇒ 4 passed；`cargo fmt --all -- --check` /
    `cargo clippy -p rgx-cli --all-targets -- -D warnings` rc=0。

- **issue #5（G2.1 碰撞判对 — 穷举 + 实时双模式）：新增离线随机 fuzz 回归**
  `crates/rgx-geom/tests/realtime_fuzz.rs`（仅新增测试，不改生产代码 `collide.rs`）。
  - 固定 seed `0xC0FFEE` 的确定性 splitmix64 生成 **N = 256** 组用例
    （≥ 200）；每组 = 随机小网格对（z=0 平面 2..=3 顶点栅格，2/4/8 个三角形）×
    随机间距 gap（`0.0/0.05/0.2/0.5/1.0/1.5/2.0`）× 随机相对摆位（平移 + 随机轴角旋转）。
  - 每组同时跑 `colliding_pairs_exhaustive` 与 `colliding_pairs_realtime`，断言返回的
    碰撞对集合**完全相等**（realtime 不得漏报、不得多报）。
  - 反空转断言：256 组中实测 **131 组发生碰撞、累计 1499 个碰撞对**（阈值 ≥ 20）。
  - **反假绿负控（红→绿）**：临时把 `bvh::candidate_pairs` 的剪枝条件
    `sep > 0.0 && sep >= gap` 改成 `sep > 0.0`（丢掉 gap 条件 ⇒ 过度剪枝/漏剪），
    新测试立即变红（`case#0: realtime 漏报 (1, 0)（gap=1.5…）`）；还原后全绿。
  - 验证：`cargo test -p rgx-geom`（全部）与
    `cargo test -p rgx-geom --test realtime_fuzz` 全绿；`cargo fmt -p rgx-geom --check`、
    `cargo clippy -p rgx-geom --tests -- -D warnings` 干净。
  - **边界（未变）**：真连杆网格（`.csb` 本体 / 连杆 STL ↔ 关节绑定）仍受 **D6**
    约束（`docs/error-bands.md` D6：owner/data-gate —— 缺真机连杆网格资产），本 fuzz
    只强化**合成夹具**下的双模式一致性，不改变判据口径，也不代表真机本体无干涉。
