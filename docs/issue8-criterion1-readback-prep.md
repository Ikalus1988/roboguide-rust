# Issue #8 判据①「真实仿真/控制器摆姿回读」离线验收准备包

> **状态：准备完成，真实回读仍未做（PENDING）。** 本文件给的是可执行的离线 harness、
> 合成 mock 夹具、待跑命令、期望输出与失败判据；它**不启动 ROBOGUIDE/GUI/控制器**，
> 也不把 mock 或离线 FK/IK 回读当成判据①通过证据。上游口径见
> [`docs/rfc-vla-bridge.md`](rfc-vla-bridge.md) 与 `rgx-kin::mimic`；判据①在报告/JSONL
> 中继续标 `pending_real_readback=true` / `criterion_1_simulation_readback=PENDING_REAL_SIM_OR_CONTROLLER`。

## 1. 目标与边界

- **判据①**（issue #8）：`rgx kin augment` 产出的 accepted 变体集，在仿真侧/控制器上执行后
  **真实回读到位**（不是只看离线 `FK(j_deg)` 与 `target_xyzwpr_f2` 的数学闭合）。
- 本轮只做**离线验收准备**：
  1. 固化回归输入 `tests/fixtures/mimic_accepted_synth.jsonl`（合成夹具经 `rgx kin augment`
     产出的 12 行 accepted 契约）；
  2. 固化合成 mock 回读 `tests/fixtures/mimic_readback_synth.jsonl`（12 行，与 accepted 逐 id
     对齐；`source` 显式写 `synthetic-mock (NOT real simulator evidence; ...)`）；
  3. 新增可执行 harness `crates/rgx-cli/tests/issue8_readback_harness.rs`：对「accepted JSONL +
     真实 readback JSONL + 机器人 def」做集合/到位/误差门判定；缺真实数据时显式 `SKIP`。
- **不做**：不调用真机 GUI/控制器、不生成 `.pc`/不登控制器、不把 `pending_real_readback`
  改 `false`，不改现有 `rgx kin augment` 输出契约。

## 2. Readback JSONL 契约（一行一个 accepted 变体）

```json
{
  "variant_id": "AUG_0000_000",
  "arrived": true,
  "j_deg_readback": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "xyzwpr_readback": [600.0, 150.0, 250.0, 0.0, 0.0, 0.0],
  "error": null,
  "source": "robo_guide_sim"
}
```

字段规则（harness 逐条 fail-closed）：

| 字段 | 必须 | 语义/约束 |
|---|---|---|
| `variant_id` | 必填 | 非空字符串；与 accepted `id` 集合**精确相等**（缺/多/重复都 FAIL） |
| `arrived` | 必填 | 布尔 `true`；`false`/缺失/非布尔 ⇒ FAIL（未到位） |
| `j_deg_readback` | 至少给一个回读量 | 6 个有限数字（关节角，度）；经 `rgx_kin::fk::forward(model)` 算 TCP 位姿 |
| `xyzwpr_readback` | 至少给一个回读量 | 6 个有限数字 `[X,Y,Z,W,P,R]`（mm/deg，FANUC `R=Rz(R)·Ry(P)·Rx(W)`） |
| `error` | 可缺省/null | 有非空字符串 ⇒ FAIL；非 string/null ⇒ FAIL |
| `source` | 必填 | 非空字符串；真实跑必须是 `robo_guide_sim` / `controller_readback` 等真实来源，**real gate 显式拒绝包含 `synthetic-mock` / `NOT real` 的 source** |

> 两个回读量都给时 harness 都会与 accepted 的 `target_xyzwpr_f2` 比；只给一个时用那一个。
> `arrived=true` 的定义由执行方控制：程序完成且机器人已停稳/回读稳定（参考 T-11 的
> 静止判据）；程序 ABORT/报错或未停稳不得填 `true`。

## 3. 判据（默认门 = G3.1/mimic 离线同口径）

对每个 accepted 变体 `id`（accepted 取 `rgx kin augment --out` 的行）：

1. readback 中存在且仅存在一行 `variant_id == id`（集合精确相等，无缺/多/重）；
2. `arrived == true` 且 `error` 为空；
3. 至少有一个合法回读量（`j_deg_readback` 或 `xyzwpr_readback`，6 个有限数）；
4. 回读位姿与 accepted 的 `target_xyzwpr_f2` 的偏差：
   - **位置 ≤ 0.05 mm**（欧氏距离）
   - **姿态 ≤ 0.01°**（旋转矩阵测地角 `rotation_angle_deg`，不是 WPR 逐分量比）
5. 全部 accepted 通过 ⇒ `PASS`；任一行违规 ⇒ harness `Err`（非 0 失败）。

≥0.05mm/0.01° 是现有 `GATE_POS_MM`/`GATE_ORI_DEG`（G3.1① 与 mimic 离线 FK/IK 回读门）；
若未来真实控制器读数精度证据表明需要不同门，必须先改 requirements/acceptance-gates 并留证据，
不得在 harness 里私自放宽。

## 4. 离线命令与期望输出

环境：WSL2 + `export PATH="$HOME/.cargo/bin:$PATH"`，`CARGO_TARGET_DIR=/mnt/d/rgx-target-happyborg`（可换）。

### 4.1 生成 accepted（合成夹具 / 真实数据同一命令形状）

```bash
rgx kin augment \
  --samples tests/fixtures/mimic_samples_synth.jsonl \
  --model tests/fixtures/synth6-3d.def \
  --transforms tests/fixtures/mimic_transforms_synth.json \
  --limits-file tests/fixtures/limits_synth6.json \
  --robot-mesh tests/fixtures/rig_synth_clear.json \
  --out /tmp/issue8-accepted.jsonl --json
```

期望：rc=0；stdout `counts.accepted=12` / `rejected=3`（合成夹具）；`/tmp/issue8-accepted.jsonl` 12 行，
每行 `pending_real_readback=true`、`verification="offline_fk_ik_roundtrip"`。
仓库固化的同构正控：`tests/fixtures/mimic_accepted_synth.jsonl` + `tests/fixtures/mimic_readback_synth.jsonl`。

### 4.2 离线 harness 正控 + 负控（mock，不碰真机）

```bash
cargo test -p rgx-cli --test issue8_readback_harness -- --nocapture
```

期望：`3 passed; 0 failed`，其中 `--nocapture` 可见一行：
```
SKIP (issue #8 criterion 1 real-sim readback): 未提供 RGX_ISSUE8_ACCEPTED_JSONL / RGX_ISSUE8_READBACK_JSONL / RGX_ISSUE8_MODEL_DEF；mock/离线 FK 回读不算真实证据，待仿真/控制器时段
```
（该 `SKIP` 只是说明真实数据未配置；同一 test binary 另外两条测试对 mock 夹具与
14 类坏 readback 做正/负控：缺行/多行/重复/`arrived=false`/错类型/空 source/无回读量/
sim error/关节超门/位姿超门/姿态超门/坏长度/坏类型/空 accepted，全部必须 Err。）

### 4.3 真实仿真/控制器回读（待控制器或 ROBOGUIDE 时段跑）

1. 用真实 samples/transforms/model/limits/rig 重跑 4.1，得到 `accepted.jsonl`（保留原始输出）；
2. 在仿真侧/控制器执行每个 accepted 变体的 `j_deg` 目标（按现有控制器执行通道和程序模板，
   本 prep 不包含在线执行代码；执行前须按 SOP 申请控制器时段），停稳后回读 `j_deg`/`xyzwpr`，
   逐 variant 写 readback JSONL（字段见 §2，`source` 写真实来源）；
3. 离线跑 harness：

```bash
RGX_ISSUE8_ACCEPTED_JSONL=/path/issue8-accepted.jsonl \\
RGX_ISSUE8_READBACK_JSONL=/path/robo_guide_sim_readback.jsonl \\
RGX_ISSUE8_MODEL_DEF=tests/fixtures/synth6-3d.def \\
cargo test -p rgx-cli --test issue8_readback_harness real_sim_readback -- --nocapture
```

期望（真实 PASS）：
```
PASS (issue #8 criterion 1 real-sim readback): samples=12 max_pos=0.0123mm max_ori=0.0045deg gates=0.05mm/0.01deg
```
（数字以实际为准，必须 `samples == accepted 行数`、`max_pos ≤ 0.05`、`max_ori ≤ 0.01`，
`test result: ok. 1 passed`；把原始命令输出/readback 文件落数据区留证。）

**失败判据（全部必须非 0 / FAIL，不得假绿）**：

- env 缺任意一个 → 部分配置 panic FAIL；全缺 → 显式 `SKIP`（不是 PASS）；
- readback 缺/多/重复 `variant_id`、或 accepted 为空；
- `arrived=false` / 非 bool / 缺失；`error` 非空；`source` 缺失/空/含 `synthetic-mock`/`NOT real`；
- 两个回读量都没有或类型/长度错/非有限；
- `j_deg_readback` FK 失败；回读 pose/TCP 与 `target_xyzwpr_f2` 位置 >0.05mm 或姿态 >0.01°。

## 5. 收口判定

- 只有 **§4.3 真实数据** 输出 `PASS (... real-sim readback): samples=... max_pos≤... max_ori≤...`
  且原始 readback + harness 输出已归档（数据区/工位回执），才可把 issue #8 判据①记为通过；
- 在此之前：`pending_real_readback=true`、`criterion_1_simulation_readback=PENDING_REAL_SIM_OR_CONTROLLER`
  保持不动，不把 mock harness 绿说成真回读；
- 本 prep 不改变 `rgx kin augment` 函数/JSONL 契约；如未来真跑发现门/字段需扩展，另开需求与测试。
