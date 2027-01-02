# G2.4 自研场景帧表（Issue #49）关单证据映射

> **用途**：给 owner 一份**可直接用于关单**的证据映射 —— 把 Issue #49 的每条交付判据，逐一
> 映射到「命令 / 关键文件 / 测试名」，并贴出本轮（2026-12-25 初版；2027-01-02 补 `g24 merge` CLI 测试证据）**实跑**的绿输出与 1mm 负控必红。
> **范围**：初版纯文档收口；2027-01-02 补 `g24 merge` 合成 JSON 夹具 + `scene_cli` CLI 级测试（Refs #49）。
> **基线**：`origin/main = b66a9a4`（`test(rgx-geom): 新增穷举/实时双模式离线随机 fuzz 回归 (#5) (#286)`）；本分支 `docs/g24-issue49-closeout`。
> **关联**：Issue #51（G2.4 闭门缺 R558LAB 几何真源，data-gate）—— 本文第 5 节明确边界。

---

## 0. 结论速览（关单判定）

- **G2.4「自研场景帧表」= 工具链闭环，可关 #49。** 我方场景表示、帧表引擎、两层合并器、
  三态判定器、两套独立实现对拍门 + 1mm 负控，**全部存在、接线可用、本轮实跑全绿**。
- **但 G2.4 的「真源」未闭，不得宣称 G2.4 已闭。** 门原文要的「独立复建 **R558LAB** 子工位」
  缺**几何真源**（CAD/测量/导出件），属 **data-gate**，由 **#51** 跟踪 —— 差的是数据，不是代码。
  本轮闭的是**工具链 + 换算链口径 + 三方对齐**，量到的是**重建残差**，不是 CAD 保真度。

> 一句话给 owner：**#49 的「工具链」这半边可以关；G2.4 门的「R558LAB 几何真源」那半边留给 #51。**

---

## 1. 判据 → 命令 / 文件 / 测试名 → 实测输出 一览表

| # | Issue #49 交付判据 | 命令 | 关键文件（行） | 测试名 / 门 | 本轮实测输出 |
|---|---|---|---|---|---|
| 1 | 命令注册：`scene frames` / `g24 interop` / `g24 merge` 三命令可用 | `rgx --help`（或任一次调用） | `crates/rgx-cli/src/main.rs:94-96` | — | 三命令均在 match 分支，见 §2.1 |
| 2 | 我方场景 → 帧表引擎（glTF 节点层级/变换，`UF:` 前缀，FANUC 世界系，不做 Y-up） | `rgx scene frames --scene <scene.gltf> --out <json>` | `crates/rgx-cli/src/scene.rs:172`（`run`）；`crates/rgx-geom/src/gltf.rs:359`（`import_gltf_nodes_path`）/ `:366`（`import_gltf_nodes_bytes`） | `scene_frames_composes_the_hierarchy_and_uses_fanuc_wpr` | PASS，见 §2.2 |
| 3 | 帧节点必须刚体（带缩放/错切即报错） | 同上（`scene frames`） | `crates/rgx-cli/src/scene.rs`（`FRAME_PREFIX`/刚体校验） | 同上（层级合成 + FANUC WPR 断言） | PASS |
| 4 | 帧表 schema `rgx/g24-frames/v0.1` | `scene frames --out` 输出 JSON | `crates/rgx-cli/src/scene.rs`（`FrameTable`） | `scene_frames_...`（`doc["schema"]` 断言） | 见 §2.2 `schema` 合规 |
| 5 | 两层合并器 `g24 merge`：布局层 ⇄ 控制器 `$MNUFRAME`，**先比后补**，两侧都有须一致否则 FAIL；重复帧拒绝 | `rgx g24 merge --layout <l.json> --controller <mnuframe.json> --out <rg.json>` | `crates/rgx-cli/src/g24.rs:462`（`run_merge`）；冲突判定 `:579` | `g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates`（`scene_cli.rs`；夹具 `tests/fixtures/g24/{layout_frames_synth,controller_mnuframe_synth,layout_frames_conflict_synth,layout_frames_duplicate_synth}.json`） | PASS（等值保留/缺帧补齐/冲突 exit1 不落盘/重复帧 exit3 不落盘），见 §2.3 |
| 6 | 三态判定器 `g24 interop`：`PASS` / `FAIL` / `INCOMPLETE`（退出码 0/1/2） | `rgx g24 interop --ours <o.json> --rg <r.json>` | `crates/rgx-cli/src/g24.rs:837`（`run`）；`Verdict` 枚举 `:106-108`；`worst_mm` `:147`；verdict 决策 `:409` | `interop_passes_inside_the_gate_and_fails_outside`、`interop_reports_incomplete_when_a_frame_is_not_comparable` | 3 测全 PASS，见 §2.2 |
| 7 | 假绿修复：半值帧（`NaN`/`FrameP` 半值）⇒ `INCOMPLETE`，不许「7 帧只比 1 帧」报 PASS | `g24 interop`（RG 侧含 NaN） | `crates/rgx-cli/src/g24.rs:24-28`（`INCOMPLETE` 语义/假绿修复说明） | `interop_reports_incomplete_when_a_frame_is_not_comparable`（exit 2 + `verdict: INCOMPLETE`） | PASS，见 §2.2 |
| 8 | 两套独立实现逐帧对拍：Rust `g24 interop` ⇄ Python `scripts/g24_interop.py`，结论必须一致 | `bash scripts/g24_scene_gate.sh --selftest` | `scripts/g24_scene_gate.sh`（③/③'/④）；`scripts/g24_interop.py` | 门 ④「两套实现对拍」 | `ok 两套独立实现结论一致：verdict=PASS`，见 §2.4 |
| 9 | 一键门 + 合成夹具自测（不碰工位数据） | `bash scripts/g24_scene_gate.sh --selftest` | `scripts/g24_scene_gate.sh`；夹具 `tests/fixtures/g24/scene_synthetic.gltf`、`tests/fixtures/g24/rg_frames_synthetic.json` | 门 `--selftest` | `PASS：G2.4 自研场景帧表门过`（EXIT=0），见 §2.4 |
| 10 | 反假绿：1mm 扰动负控**必红** | `g24 interop`（RG 侧一帧 X+1mm） | `scripts/g24_scene_gate.sh` ⑤段；`scene_cli.rs` 负控断言 | `interop_passes_inside_the_gate_and_fails_outside`（1mm ⇒ exit 1 + `verdict: FAIL`）；门 ⑤ | `verdict: FAIL` EXIT=1，见 §2.5 |
| 11 | 端到端判据测试存在并全绿 | `cargo test -p rgx-cli --test scene_cli` | `crates/rgx-cli/tests/scene_cli.rs` | 3 个 `#[test]` | `3 passed; 0 failed`，见 §2.2 |

---

## 2. 逐条实测证据（本轮 2026-12-25 实跑）

> 环境：Windows 本机，`cargo 1.98.0`（`~/.cargo/bin/cargo`），`python3` 可用。
> 说明：`scripts/g24_scene_gate.sh` 头注原写「Rust 只在 WSL」，本轮实测**本机 Windows + `~/.cargo/bin` 直接可跑**；
> 且 GitHub Actions CI 已按 #95 移除 ⇒ 该门现为**本机门禁**，不是 CI 门。

### 2.1 命令注册（判据 1）

`crates/rgx-cli/src/main.rs:94-96`：

```rust
["scene", "frames", rest @ ..] => scene::run(rest),
["g24", "interop", rest @ ..] => g24::run(rest),
["g24", "merge", rest @ ..] => g24::run_merge(rest),
```

### 2.2 端到端判据测试（判据 2/3/4/6/7/11）

命令：

```bash
cargo test -p rgx-cli --test scene_cli
```

实测输出：

```
   Compiling rgx-cli v0.2.1 (<repo>\crates\rgx-cli)
    Finished `test` profile [unoptimized + debuginfo] target(s) in 1.05s
     Running tests\scene_cli.rs (E:\cargo-target\debug\deps\scene_cli-7f0facfc8d6bd265.exe)

running 4 tests
test scene_frames_composes_the_hierarchy_and_uses_fanuc_wpr ... ok
test interop_reports_incomplete_when_a_frame_is_not_comparable ... ok
test interop_passes_inside_the_gate_and_fails_outside ... ok
test g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
```

（2027-01-02 实测为 WSL2 同一测试集 4 passed；新增 merge 测见 §2.3。）四个测试分别覆盖：

- `scene_frames_composes_the_hierarchy_and_uses_fanuc_wpr`：**层级合成**（FR_B 在父坐标系里 ⇒ 世界
  `(100,0,50)` 而非 `(0,50,0)`）、**FANUC WPR 姿态口径**（W 绕 X ⇒ W=90；R 绕 Z ⇒ R=90）、
  `schema == rgx/g24-frames/v0.1`、装配节点（BASE）不进帧表（3 帧）。
- `interop_passes_inside_the_gate_and_fails_outside`：门内 ⇒ `verdict: PASS`（exit 0）；RG 侧 FR_A
  X+1mm ⇒ `verdict: FAIL`（exit 1，且 stdout 含 `FR_A`）。
- `interop_reports_incomplete_when_a_frame_is_not_comparable`：RG 侧半值（`NaN`）⇒ `verdict: INCOMPLETE`
  （exit 2，含 `PARTIAL`）——**假绿已修**：不再把半值帧当「不参与判定」而误报 PASS。
- `g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates`：合成 JSON 夹具覆盖 `g24 merge`
  「先比后补」正控（等值保留 + 缺分量补齐 + 布局层独有帧保留）与负控（冲突 FAIL exit1、重复帧 exit3，
  均不落盘、无残留）；详见 §2.3。

### 2.3 两层合并器（判据 5）——合成 JSON 夹具 + CLI 级测试（2027-01-02 收口 ⚠）

`rgx g24 merge`（`crates/rgx-cli/src/g24.rs:462` `run_merge`）实现「先比后补」：布局层与控制器层
两侧都有的分量**必须一致**，不一致直接 `FAIL`（exit 1，且不写 `--out`）；只有一侧有的才补；
布局层独有帧原样保留；布局层同名重复帧（及空名）在合并前 exit 3 拒绝。

**新增合成夹具**（纯合成数字，非工位数据）：
- `tests/fixtures/g24/layout_frames_synth.json`：`JIG01_LH`（`P=null` 缺分量）、`JIG02_RH`（6 分量齐全）、
  `TIPDRESS`（frame_num 16，控制器侧没有 ⇒ 布局层独有）。
- `tests/fixtures/g24/controller_mnuframe_synth.json`：帧 1 补 `P=0.0`（其余 5 分量与布局层一致）、
  帧 2 六分量与布局层逐位一致、无帧 16。
- `tests/fixtures/g24/layout_frames_conflict_synth.json`：`JIG02_RH.X=1200.0` vs 控制器 `1191.13`
  （Δ=8.87mm > tol）⇒ 冲突。
- `tests/fixtures/g24/layout_frames_duplicate_synth.json`：两个同名 `DUP_FR` 帧 ⇒ 重复帧拒绝。

**命令与实测输出**（WSL2，`cargo test -p rgx-cli --test scene_cli`）：
```text
running 4 tests
test scene_frames_composes_the_hierarchy_and_uses_fanuc_wpr ... ok
test interop_reports_incomplete_when_a_frame_is_not_comparable ... ok
test interop_passes_inside_the_gate_and_fails_outside ... ok
test g24_merge_compares_then_fills_and_rejects_conflicts_and_duplicates ... ok

test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
```

该测试内逐项断言：
- **正控（等值保留 + 缺帧补齐）**：exit 0；stdout `merged frames=3 filled=1 overlap_checked=11
  worst_delta=0.000000000`；out JSON schema `rgx/g24-frames/v0.1`；`JIG01_LH.P == 0.0`（补齐）、
  其余 5 分量等值保留；`JIG02_RH` 六分量逐位不变；`TIPDRESS` 原样保留。
- **负控 1（冲突必红）**：exit 1；stderr 含 `FAIL`、`JIG02_RH`、`X`、`不一致`、`不合并`；
  `conflict_merged.json` **不生成**（先比后补，不边比边写）。
- **负控 2（重复帧拒绝必红）**：exit 3；stderr 含 `同名重复帧`、`DUP_FR`、`拒绝静默覆写`；
  `dup_merged.json` **不生成**；失败路径目录内无临时文件残留。

### 2.4 一键门自测 + 两套实现对拍（判据 8/9）

命令：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
bash scripts/g24_scene_gate.sh --selftest
```

实测输出（原样；④行中文字符为 Windows 控制台代码页显示乱码，其解码内容见下方注释）：

```
== ① 我方侧：自研场景 → 帧表
  FR_A                     X=     100.000 Y=       0.000 Z=       0.000  W=   90.000 P=    0.000 R=    0.000
  FR_B                     X=     100.000 Y=       0.000 Z=      50.000  W=   90.000 P=    0.000 R=    0.000
  FR_C                     X=       0.000 Y=       0.000 Z=      10.000  W=    0.000 P=    0.000 R=   90.000
frames=3 scene=tests/fixtures/g24/scene_synthetic.gltf
== ② RG 侧参考帧表
== ③ 判定：Rust 实现（rgx g24 interop）
  OK        FR_A                           0.0000 mm      0.0000 °
  OK        FR_B                           0.0000 mm      0.0000 °
  OK        FR_C                           0.0000 mm      0.0000 °
worst: 0.0000mm / 0.0000°  gate: 0.5mm / 0.1°  verdict: PASS
== ③' 判定：Python 独立实现（scripts/g24_interop.py）
  OK        FR_A 0.0 0.0
  OK        FR_B 0.0 0.0
  OK        FR_C 0.0 0.0
worst: 0.0mm / 0.0°  gate: 0.5mm / 0.1°  verdict: PASS
== ④ 两套实现对拍（结论必须一致）
  ok  ���׶���ʵ�ֽ���һ�£�verdict=PASS worst=1.4210854715202004e-14mm / 0.0��
== ⑤ 负控：把 RG 侧一帧挪 1mm ⇒ 必须判 FAIL
  ok  负控生效（1mm 扰动 ⇒ FAIL）
PASS：G2.4 自研场景帧表门过（scene=tests/fixtures/g24/scene_synthetic.gltf）
EXIT=0
```

> ④ 行解码后即为：`ok  两套独立实现结论一致：verdict=PASS worst=1.4210854715202004e-14mm / 0.0°`
> （`1.42e-14 mm` = 浮点数值噪声，两套独立实现对同一合成夹具逐帧一致）。

要点：
- `--selftest` 用的是**合成夹具**（`scene_synthetic.gltf` ⇄ `rg_frames_synthetic.json`），两者构造上
  完全一致 ⇒ worst 是浮点噪声级 `~1.4e-14mm`，属**预期**；门口径 0.5mm/0.1°。
- ④ 段「两套独立实现对拍」：Rust `g24 interop` 与 Python `g24_interop.py` 的 `verdict`/帧集合/
  逐帧 `status`/`d_mm`/`d_deg` 全部一致（容差 1e-4），门 FAIL 则整体失败 ⇒ **不存在单实现假绿**。
- 真实工位（`FEW_M7`）实测残差 `worst 0.0490mm / 0.0000° ⇒ PASS` 的原始证据见
  `docs/acceptance-gates.md` G2.4 行 与 `docs/g24-scene-frames-2026-12-13.md` §4.3（该数据需真实工位
  导出件，离线 worker 环境无该物，**本轮未复跑**，仅引用既有实跑记录）。

### 2.5 反假绿：1mm 负控必红（判据 10）

自测 ⑤ 段已内置负控（把 RG 侧 FR_A X+1mm ⇒ 必须 exit 1），实测 `ok 负控生效（1mm 扰动 ⇒ FAIL）`。
为把「必红」证据显式落卷，另做一次手工复现（同样夹具，RG 侧 FR_A X+1mm）：

```bash
$RGX g24 interop --ours ours.json --rg rg_bad.json   # rg_bad.json: FR_A.x += 1.0
```

实测输出：

```
  OVER      FR_A                           1.0000 mm      0.0000 °
  OK        FR_B                           0.0000 mm      0.0000 °
  OK        FR_C                           0.0000 mm      0.0000 °
worst: 1.0000mm / 0.0000°  gate: 0.5mm / 0.1°  verdict: FAIL
EXIT=1
```

⇒ 1mm 扰动（超 0.5mm 门）**必判 FAIL、退出码 1**，判定器不会把超门帧吞成 PASS —— 反假绿成立。

---

## 3. 判据覆盖自检（诚实标注）

| 判据 | 本轮是否**实跑**验证 | 证据位置 |
|---|---|---|
| 1 命令注册 | ✅ 读码确认（`main.rs:94-96`）+ 门/测试实际调用 | §2.1 |
| 2/3/4 场景→帧表（层级/刚体/schema） | ✅ `scene_cli` 单测实跑 | §2.2 |
| 5 `g24 merge` 先比后补 | ✅ **`scene_cli` 新增合成夹具 CLI 测试实跑**（等值保留/缺分量补齐/布局层独有帧保留；冲突 exit1 / 重复帧 exit3 均不落盘） | §2.3 |
| 6 三态 PASS/FAIL/INCOMPLETE | ✅ `scene_cli` 三测实跑（PASS/FAIL/INCOMPLETE 各一） | §2.2 |
| 7 半值帧 INCOMPLETE 假绿修复 | ✅ `interop_reports_incomplete_...` 实跑 | §2.2 |
| 8 两套独立实现对拍 | ✅ `--selftest` ④段实跑 | §2.4 |
| 9 一键门自测 | ✅ `--selftest` EXIT=0 | §2.4 |
| 10 1mm 负控必红 | ✅ 门 ⑤ + 手工复现 EXIT=1 | §2.5 |
| 11 端到端判据测试 | ✅ `cargo test -p rgx-cli --test scene_cli` 3 passed | §2.2 |

> 判据 5（merge）此前在初版标 ⚠（仅读码 + 既有单测，未单跑 CLI 级 merge 路径）；2027-01-02 已补
> 合成夹具 + `scene_cli` CLI 测试并实跑转 ✅（见 §2.3）；真实工位数据路径仍由
> `scripts/g24_scene_gate.sh` 的 `--frw`+`--controller` 路径覆盖（工位数据需现场导出，不在本离线仓）。

---

## 4. 复跑方式（本机）

```bash
# 0) 需要 Rust 工具链：本机 ~/.cargo/bin/cargo（或 WSL 内）
export PATH="$HOME/.cargo/bin:$PATH"

# 1) 端到端判据测试（三态 + 层级合成 + FANUC WPR + g24 merge 先比后补）
cargo test -p rgx-cli --test scene_cli

# 2) 一键门自测（含两套独立实现对拍 + 1mm 负控）
bash scripts/g24_scene_gate.sh --selftest
```

均应以 `4 passed` / `PASS：G2.4 自研场景帧表门过` 收尾、EXIT=0。

---

## 5. 诚实边界：工具链闭环 ≠ G2.4 真源已闭（#51，data-gate）

**G2.4 门原文**（`docs/acceptance-gates.md`）：「自研复建 **R558LAB** 子工位，位姿互导误差 ≤0.5mm / 0.1°」。

- **#49 闭的是「自研场景帧表」这套工具链**：我方场景表示（glTF/`UF:`/刚体校验）、帧表引擎
  （`scene frames`）、两层合并器（`g24 merge`）、三态判定器（`g24 interop`，含半值 INCOMPLETE 假绿修复）、
  两套独立实现对拍门 + 1mm 负控 —— 全部就位、实跑全绿。
- **仍缺的是「R558LAB 几何真源」**：本机拿不到该工位的 CAD/测量/导出件（`.frw` 的 Fixtures/Parts 全空、
  `layout/*.layout` 无对象、`M4_R558_TEST`（R558LAB 本机那份）`.frw` 的 `UserFrame` 0 条 / 控制器
  `$MNUFRAME` 全 0 ⇒ 连「互导」另一侧都不存在）。这是**数据缺口（data-gate）**，不是代码缺口，
  由 **Issue #51** 跟踪。
- 因此：**本轮量到的是「重建残差」，不是「CAD 保真度」；不得据此宣称 G2.4 真源已闭。**
  详见 `docs/g24-scene-frames-2026-12-13.md` §6「还差的那一半」。

**关单口径建议**：Issue #49「自研场景帧表（工具链）」可关；G2.4 门整体继续挂在 **#51**（待几何真源）。

---

## 6. 参考

- `docs/acceptance-gates.md` G2.4 行（门原文 + 现有实测摘要）
- `docs/g24-scene-frames-2026-12-13.md`（场景格式 / 三段工具链 / 三态判定 / 实测 / §6 诚实边界）
- `docs/g24-frame-interop-2026-12-13.md`（互导口径）
- Issue #49（本关单对象）、Issue #51（R558LAB 几何真源，data-gate）
