# Issue #51（R558LAB 几何真源，data-gate）数据请求与验收准备

> **当前状态：数据未到，显式 SKIP——不是 PASS、不是已闭。** 本文件是给 owner/数据侧的
> 可执行清单：需要提供什么（文件格式/目录/布局帧表）、我方拿到后怎么跑既定 G2.4 门、
> 以及缺数据/坏数据时如何 fail-closed。校验脚本：
> [`scripts/r558lab_data_gate.sh`](../scripts/r558lab_data_gate.sh)；测试：
> `crates/rgx-cli/tests/acceptance_prep.rs`。

## 1. 缺口一句话

G2.4 门原文（`docs/acceptance-gates.md`）：「自研复建 **R558LAB** 子工位，位姿互导误差
≤0.5mm / 0.1°」。工具链已由 #49 收口（`rgx scene frames` / `rgx g24 merge` /
`rgx g24 interop` / `scripts/g24_scene_gate.sh`）；**仍缺 R558LAB 子工位几何真源与可对拍的
布局/控制器帧表**（本机现有 `M4_R558_TEST` 的 `.frw` `UserFrame` 0 条、控制器 `$MNUFRAME`
全 0，无法形成「另一侧」）。这是 **data-gate**，由 **Issue #51** 跟踪。

## 2. Owner / 数据侧需要提供什么

**责任方**：R558LAB 工位 owner（或拥有同类型带布局帧表子工位的工位/数据 owner；由 #51 owner
指派并在交付单写明姓名/工位名/日期）。**我方（rgx）负责**：收到原始数据后复建 `scene.gltf`
并跑既定门；数据真源归档在仓外数据区（如 `D:\roboguide-rust-data\r558lab-geometry\`），
**不入库**（仓库数据政策）。

### 2.1 三项必需 + 一项可选

| 项 | 提供物 | 格式/验收要求 |
|---|---|---|
| A. 几何真源 | CAD/测量/导出件 | 首选 **glTF 2.0（`.gltf`/`.glb`）**，或 **STL/OBJ**（网格显式 mm；若为米/英寸必须在 manifest 声明并换算到 mm）；STEP/IGES 可作原始 CAD 归档，但进入 `rgx-geom` 前需转成 STL/OBJ/glTF（当前导入器支持 STL/OBJ/glTF/GLB）。若拿不到 CAD：提供关键件/工位坐标系测量表（见下）亦可评估，但必须在交付单说明覆盖范围。 |
| B. 帧/布局真源 | **`.frw` 备份**（含非空 `<UserFrame Name="..." UFrameNum="..." FrameX..FrameR>`）**或**已抽取 `layout_frames.json` | `.frw` 须来自 R558LAB 或同类带布局帧表的子工位；当前 R558LAB 那份 UserFrame 为空，空/0 帧不算交付。`layout_frames.json` schema `rgx/g24-frames/v0.1`（见 §3.2）。 |
| C. 控制器帧表（可选但强烈建议） | `controller_mnuframe.json` | 控制器 `$MNUFRAME[1,1..n]` 回读，JSON 对象 `{"1":{"X":...,"Y":...,"Z":...,"W":...,"P":...,"R":...}}`，六分量齐全有限数字；有它可先用 `rgx g24 merge` 补齐布局半值 `P`。 |
| D. 来源说明（必需文字） | `README.md` / `manifest.json`（随 bundle） | 写明：工位名、采集/导出日期、导出工具/备份来源、单位与原点/坐标系约定（FANUC 世界系 Z 上右手，mm/deg；`R = Rz(R)·Ry(P)·Rx(W)`，W 绕 X、R 绕 Z）、A 项覆盖哪些夹具/关键件、B/C 项是否同一时刻快照。 |

若只有测量表（没有 CAD/glTF），请用表格给每个要验收的帧：`name`、`frame_num`、`X,Y,Z,W,P,R`
（mm/deg，六分量有限；帧名与 B 项一一对应），并附台面/夹具关键点坐标（≥3 个不共线点/件）与
测量基准说明；我方据此构建 `scene.gltf` 并保持可追溯性，不得把 RG 侧数值反解回我方场景凑 0。

### 2.2 交付目录约定（仓外数据区）

```
${RGX_R558LAB_DATA_DIR}/            # 例：D:\roboguide-rust-data\r558lab-geometry\acceptance\
  scene.gltf | scene.glb            # 必需（我方按 A/B 复建后的验收场景）
  layout_frames.json                # 必需二选一：RG 布局层帧表（schema rgx/g24-frames/v0.1）
  layout.frw                        # 必需二选一：原始含帧表 .frw（由既有门用 frw_frames_extract.py 抽）
  controller_mnuframe.json          # 可选：控制器 $MNUFRAME 回读
  README.md                         # 必需 provenance（见 D）
```

原始 CAD/测量件建议并存于 `.../raw/`（不入库）；`acceptance/` 是 `scripts/r558lab_data_gate.sh`
直接检查的目录。**`scene.gltf` 是我方产出，不是数据 owner 原始交付**：数据 owner 只需交 A/B/C/D，
我方收到后完成 §4 的复建并跑门。

## 3. 格式细则

### 3.1 验收场景 `scene.gltf` / `scene.glb`（glTF 2.0，`rgx scene frames` 输入）

- 坐标系：**FANUC 世界系**（Z 上、右手），**不做 Y-up 转换**；单位 **mm**；旋转/平移为刚体
  （帧节点累计变换须正交、行列式 = +1，无缩放/错切/镜像，否则 `scene frames` 报错拒绝）。
- 帧节点：节点名以 **`UF:`** 开头，去掉前缀即帧名；同名帧只能有一个；空名拒绝；非 `UF:` 节点是
  装配节点，不进帧表。帧名必须与 RG 侧布局帧表逐字一致（大小写/下划线不可改写）。
- 姿态：FANUC `XYZWPR`，`R = Rz(R)·Ry(P)·Rx(W)`（与 `rgx_kin::pose` 同源）。

### 3.2 `layout_frames.json`（`rgx/g24-frames/v0.1`）

```json
{
  "schema": "rgx/g24-frames/v0.1",
  "convention": "FANUC XYZWPR，R = Rz(R)·Ry(P)·Rx(W)（W 绕 X、R 绕 Z）；单位 mm/deg",
  "frames": [
    {"name": "JIG01_LH", "frame_num": 1, "xyzwpr": [100.0, 200.0, 50.0, 0.0, null, 0.0]}
  ]
}
```

- `frames` 非空；`name` 必填非空且唯一；`xyzwpr` 8 项按 `[X,Y,Z,W,P,R]` 解释，缺值用 `null`，
  **全部帧可比**才算 PASS（半值帧会让 `g24 interop` 判 `INCOMPLETE`，必须先用 controller 层补齐）。
- 从 `.frw` 生成（在 WSL/有 python3 的机器）：
  `python3 scripts/frw_frames_extract.py <R558LAB.frw> --out layout_frames.json`
  （若是 Windows 或仅 `python`，用 `python`；`layout.frw` 也可直接给 `scripts/g24_scene_gate.sh --frw`）。

### 3.3 `controller_mnuframe.json`（可选）

```json
{"1": {"X": 1.0, "Y": 2.0, "Z": 3.0, "W": 0.0, "P": 0.0, "R": 0.0}}
```

键为非负整数帧号；每帧六分量齐全有限数字；空对象/坏帧号/缺分量/非有限/非对象一律被
`rgx g24 merge` 拒绝（先比后补，布局与控制器重叠分量冲突即失败，不静默覆盖）。

## 4. 到手后怎么跑既定门（不新增判据、不改门数字）

```bash
# 0) WSL2 环境（或本机有 cargo/rgx 的 shell）
export PATH="$HOME/.cargo/bin:$PATH"
export RGX_BIN=/mnt/d/rgx-target-happyborg/debug/rgx   # 也可不设，有 cargo 时脚本用 cargo run
export RGX_R558LAB_DATA_DIR=/mnt/d/roboguide-rust-data/r558lab-geometry/acceptance

# 1) 若手上有 .frw、还没抽 JSON：
python3 scripts/frw_frames_extract.py /path/R558LAB.frw --out "$RGX_R558LAB_DATA_DIR/layout_frames.json"

# 2) 一键校验 + 跑既有 G2.4 门（scene frames → merge（若给 controller）→ g24 interop：
#    Rust + Python 独立实现对拍；数据缺失/畸形/冲突/INCOMPLETE/超门都非 0）
bash scripts/r558lab_data_gate.sh --bundle-dir "$RGX_R558LAB_DATA_DIR"
```

等价的既有直接命令（用于复核）：

```bash
bash scripts/g24_scene_gate.sh \
  --scene "$RGX_R558LAB_DATA_DIR/scene.gltf" \
  --rg    "$RGX_R558LAB_DATA_DIR/layout_frames.json"
# 或：--frw "$RGX_R558LAB_DATA_DIR/layout.frw" [--controller "$RGX_R558LAB_DATA_DIR/controller_mnuframe.json"]
```

**期望输出 / 退出码（不假绿）**：

| 场景 | 输出 | 退出码 |
|---|---|---|
| 数据未设置/目录不存在/为空 | `SKIP (#51 data-gate): ...`，不打印 PASS | **3**（SKIP，绝不 0） |
| 数据目录有洞（缺 `scene.gltf/.glb`、缺 `layout_frames.json`/`layout.frw`、坏 JSON、controller 冲突/坏、门 FAIL 或 INCOMPLETE） | `FAIL (#51 data-gate): ...` + 既有门诊断 | **1** |
| 完整且门过 | 既有门 `verdict: PASS` + `PASS (#51 data-gate): R558LAB 子工位互导门过`，含 `worst: ...mm / ...°` | **0** |

验收判据（原有 G2.4，**不放宽**）：`rgx g24 interop --gate-mm 0.5 --gate-deg 0.1` 全部帧
`OK`、`verdict: PASS`、`worst_mm ≤ 0.5`、`worst_deg ≤ 0.1`；Rust 与 Python 独立实现逐帧结论
一致（`g24_scene_gate.sh` ④ 段）；布局/控制器合并无冲突；`INCOMPLETE`/`FAIL` 均不得记为收口。
1mm 扰动负控由仓内 `scripts/g24_scene_gate.sh --selftest` / `scene_cli` 持续覆盖（真实数据不做扰动）。

**证据留档**：原始 bundle/readback 留在数据区；把 `r558lab_data_gate.sh` 全文输出与
`report_rust.jsonl`/`report_py.jsonl` 归档；仅当真实 bundle 输出 exit 0 + `PASS (#51 data-gate)`
后才更新 `docs/acceptance-gates.md` G2.4 的「门已闭」表述并把 #51 关闭。当前缺数据保持开放；
本轮合成夹具测试只证明脚本/门有牙（见 §5），**不代表 R558LAB 真源已交**。

## 5. 本轮离线证据（仓内合成，非 R558LAB 数据）

- `scripts/r558lab_data_gate.sh`：缺 bundle/空 bundle → `SKIP` exit 3；缺文件/坏 JSON/冲突 →
  `FAIL` exit 1；合成 `scene_synthetic.gltf` + `rg_frames_synthetic.json` → 既有 `g24_scene_gate.sh`
  Rust+Python 对拍 `verdict: PASS` + `PASS (#51 data-gate)` exit 0；把 RG 侧 FR_A X+1mm → `verdict: FAIL`
  exit 1。
- 测试：`cargo test -p rgx-cli --test acceptance_prep -- --nocapture`（3 个测试：缺数据 SKIP、
  部分/坏数据 FAIL、合成正控/1mm 负控；全离线、不触碰任何工位数据）。
