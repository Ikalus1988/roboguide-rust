# G2.4 自研场景帧表（2026-12-13 场）——**工具链闭 + 三方对齐闭；「独立复建」那半边仍缺几何源**

门原文（`docs/acceptance-gates.md` G2.4）：**自研复建 R558LAB 子工位，位姿互导误差 ≤0.5mm / 0.1°**。

上一场（[g24-frame-interop-2026-12-13.md](g24-frame-interop-2026-12-13.md)）把判定层与抽取层做通了，
但明说「**只缺自研重建场景**」。本场补的就是这一半：**我方自己的场景表示 + 帧表引擎**，
并在**本机唯一有帧表的工位**（`FEW_M7`）上把「自研场景 ⇄ `.frw` 布局层 ⇄ 控制器 `$MNUFRAME`」
三方对齐跑通。

> **诚实边界（先读这段）**
> 本场闭的是 ①**我方场景表示与帧表引擎** ②**换算链与角度口径** ③**三方对齐（7 帧全可比）**。
> **没有**闭的是门原文里的「**独立复建 R558LAB 子工位**」那半边：本机拿不到该工位的
> **CAD/几何真源**（证据见 §6）⇒ 我方场景的**数值是锚在 RG 布局层上的重建**，
> 互导量到的是「重建残差 + 换算链正确性」，**不是 CAD 保真度**。
> 这条边界写在这里，不许在别处被写成「G2.4 已闭」。

---

## 一、我方场景格式（`rgx/scene/v0.1`）

| 项 | 约定 | 为什么 |
|---|---|---|
| 文件 | glTF 2.0（`.gltf`/`.glb`），**只读节点层级与变换** | 仓内已有解析器（`rgx_geom::gltf`），不自造第二套格式 |
| 坐标系 | **FANUC 世界系**（Z 上、右手），**不做 Y-up 转换** | glTF 的 Y-up 只是生态约定；本仓一律 FANUC |
| 帧节点 | 节点名以 **`UF:`** 开头即用户帧，帧名 = 去掉前缀 | 与 RG 侧「帧有名字」对得上（匹配靠名字） |
| 非帧节点 | 装配节点（台面、夹具底座），**不进帧表** | 帧表只放「对外可引用的坐标系」 |
| 变换链 | 本地变换相对父节点（glTF 语义）；世界位姿 = 沿根到叶累积 | 复建工位天然是层级（台面 → 工位 → 夹具） |
| 姿态口径 | FANUC `XYZWPR`，`R = Rz(R)·Ry(P)·Rx(W)`（`W` 绕 X、`R` 绕 Z） | 口径唯一实现 = `rgx_kin::pose`（12-11 已按真机归位） |
| 刚体要求 | 帧节点的累积变换必须刚体（行列式 = 1、行正交） | 带缩放/镜像的节点原点**不是**帧位姿，报错而不放行 |

**为什么要有「我方场景」这一层**：`.frw` 是厂商格式（外改被内嵌校验和判负，`docs/workcell-fields.md` §4.3），
且布局层与控制器帧表**解耦**（G1.3 实测）⇒「我方工位」只能是自己的场景文件；
互导要量的就是「同一套摆放，我方算出来的位姿」与「RG 两层报出来的位姿」差多少。

---

## 二、三段工具链（本仓内）

| 段 | 命令 | 作用 |
|---|---|---|
| ① 我方侧 | `rgx scene frames --scene <scene.gltf> [--out <frames.json>]` | 场景 → 帧表（schema `rgx/g24-frames/v0.1`） |
| ② RG 侧 | `scripts/frw_frames_extract.py <cell.frw> --out layout.json` | `.frw` 布局层抽帧（已有） |
| ②' 两层合并 | `rgx g24 merge --layout <layout.json> --controller <mnuframe.json> --out merged.json` | 两侧都有的分量**必须一致**；只有一侧有的才补；不一致 ⇒ 判 FAIL |
| ③ 判定 | `rgx g24 interop --ours <ours.json> --rg <rg.json> [--gate-mm 0.5] [--gate-deg 0.1]` | 逐帧对拍，三态结论 |

**为什么加 ②′ 合并**：`.frw` 的 7 条 `UserFrame` 里 **6 条的 `FrameP` 是半值（`NaN`）**
⇒ 旧口径下它们**不可比**（12-13 实测：7 帧里只有 1 帧真能比）。
控制器 `$MNUFRAME[1,1..6]` 恰好把这 6 个 `P` 补齐为 `0.0`，且**其余 30 个分量逐位相同**
（12-13 实测 6/6 逐位相同）⇒ 合并无歧义。合并器**先比后补**：任何一侧对不上就拒绝合并。

**两套独立判定实现（对拍）**：`rgx g24 interop`（Rust）与 `scripts/g24_interop.py`（Python）
是**两份独立实现**，口径各自落在 `rgx-kin::pose` / `rg_pose.wpr_to_matrix` 上。
`scripts/g24_scene_gate.sh` 每次都跑两遍并**要求结论一致**（逐帧 status + 差值，容差 1e-4：
Python 侧把差值四舍五入到 4 位小数）。

一键复跑（仓内合成夹具，不碰任何工位数据）：

```bash
bash scripts/g24_scene_gate.sh --selftest
```

---

## 三、三态判定：把「半值帧」从假绿里挖出来

| 结论 | 含义 | 退出码 |
|---|---|---|
| `PASS` | 全部帧在门内 | 0 |
| `FAIL` | 有帧超门，或有帧只在一侧出现 | 1 |
| `INCOMPLETE` | 没超门，但**有帧不可比**（记录含 `NaN`）或一帧都没比上 | 2 |

⚠ **旧口径的洞**：`g24_interop.py` 原来把 `PARTIAL`（半值帧）当「不参与判定」⇒
「7 帧里只有 1 帧可比、那一帧还在门内」也会报 **PASS**。12-13 的实测正是这个形态。
⇒ 现在半值帧 ⇒ `INCOMPLETE`（不算过）；Rust 侧新增同样口径，两侧对拍。

---

## 四、实测（`FEW_M7`，本机唯一有帧表的工位）

### 4.1 我方场景（`few_m7_subcell.gltf`，12 节点 / 7 帧，3 层层级）

```
BASE
├─ TABLE                       （台面锚点）
│  ├─ JIG01_BASE               ├─ UF:JIG01_LH  ├─ UF:JIG01_RH
│  └─ JIG02_BASE               ├─ UF:JIG02_LH  ├─ UF:JIG02_RH  └─ UF:JIG03
└─ TOOL_BASE                   ├─ UF:TipDress1 └─ UF:TIPDRESS
```

**作者口径（重要）**：场景是**按物理重建**的——台面锚点取两组夹具工位的中点，
每个帧的**局部变换一律取整到 0.1mm / 0.01°**（人手摆工位就是这个精度）。
⇒ 「我方算出来的位姿」与「RG 报出来的位姿」之间会有一个**真实的重建残差**，
那个残差就是门要量的东西（而不是把 RG 的数反解回去凑 0）。

### 4.2 两层合并（布局层 ⇄ 控制器层）

```
merged frames=7 filled=6 overlap_checked=30 worst_delta=0.000000000 tol=0.000001
```

⇒ 6 个半值 `P` 被补齐；两侧重叠的 **30 个分量最大偏差 0.000000000**（逐位相同）。

### 4.3 互导（门 0.5mm / 0.1°）

| 帧 | Δ位置 (mm) | Δ姿态 (°) | 结论 |
|---|---|---|---|
| JIG01_LH | 0.0200 | 0.0000 | OK |
| JIG01_RH | 0.0490 | 0.0000 | OK |
| JIG02_LH | 0.0458 | 0.0000 | OK |
| JIG02_RH | 0.0490 | 0.0000 | OK |
| JIG03 | 0.0424 | 0.0000 | OK |
| TipDress1 | 0.0437 | 0.0000 | OK |
| TIPDRESS | 0.0338 | 0.0000 | OK |

**worst = 0.0490mm / 0.0000° ⇒ PASS**（门 0.5mm / 0.1°，余量 10×）。

- 位置残差来自我方 **0.1mm 取整**（0.02~0.05mm）。
- 姿态残差 **0.0000°**：RG 侧本身就以 0.01° 存角（W/P/R 都是 0.01° 的整数倍）⇒ 取整不引入误差。
- **7 帧全部可比**（12-13 时只有 1 帧可比）—— 这是本场最实在的一步。

### 4.4 负控与对拍

- 负控：把 RG 侧一帧挪 **1mm** ⇒ 判定必须 FAIL（仓内合成夹具上每次跑都做；
  真实工位数据不做扰动）。
- 对拍：Rust 判定与 Python 判定**逐帧 status + 差值一致**，`verdict` 同为 `PASS`。

---

## 五、复跑命令（本机，WSL 里跑 Rust）

```bash
# 仓内合成夹具（本地一键门可复跑；GitHub Actions CI 已按 #95 移除）
bash scripts/g24_scene_gate.sh --selftest

# 真实工位（数据在数据区，不入库）
bash scripts/g24_scene_gate.sh \
  --scene  /mnt/d/roboguide-rust-data/g24-2026-12-13/few_m7_subcell.gltf \
  --frw    "/mnt/c/Users/Eric Jia/OneDrive/Documents/My Workcells/FEW_M7/FEW_M7.frw" \
  --controller /mnt/d/roboguide-rust-data/t03-2026-12-12/few_m7_mnuframe.json \
  --out-dir /mnt/d/roboguide-rust-data/g24-2026-12-13
```

数据区产物（**永不入库**）：`layout_frames.json`（布局层）、`rg_merged.json`（两层合并）、
`few_m7_subcell.gltf`（我方场景）、`author_scene_few_m7.py`（作者工具）、`report_{rust,py}.jsonl`（两份报告）。

---

## 六、还差的那一半（为什么闭不了）

门原文要的是「**自研复建 R558LAB 子工位**」⇒ 需要该工位的**几何真源**（CAD / 测量 / 导出件），
本机没有：

| 证据 | 结论 |
|---|---|
| `FEW_M7.frw` 的 `<Fixtures/>`、`<Parts/>`、`<Obstacles/>` **全为空** | 工位布局文件里**没有几何** |
| `FEW_M7/object/` 空目录；`layout/Workcell 1|2/*.layout` 只有表头（无对象、无坐标系） | RG 侧也没留下可读的几何 |
| `M4_R558_TEST`（R558LAB 本机那份）的 `.frw` 里 `UserFrame` **0 条**、控制器 `$MNUFRAME` **全 0** | R558LAB 这台**连布局层帧表都没有** ⇒ 连「互导」的另一侧都不存在 |

⇒ **闭门需要补的是几何源**（导出件 STL/IGS、或一次带 CAD 的重建），
不是再写代码。补上之后，本场的三段工具链可以直接吃那份几何，不改判据。

---

## 七、这次落卷的东西

| 类型 | 文件 | 说明 |
|---|---|---|
| 产品 | `crates/rgx-geom/src/gltf.rs` | 新增 `import_gltf_nodes_path/bytes`：**只读节点层级**（没网格的场景不再被 `Empty` 判死） |
| 产品 | `crates/rgx-cli/src/scene.rs` | 自研场景 → 帧表（`UF:` 命名、层级合成、刚体校验、FANUC 口径） |
| 产品 | `crates/rgx-cli/src/g24.rs` | 判定器（Rust）+ 两层合并器；三态结论 |
| 夹具 | `tests/fixtures/g24/scene_synthetic.gltf`、`rg_frames_synthetic.json` | 合成场景与 RG 侧参考（离线可跑） |
| 判据 | `crates/rgx-cli/tests/scene_cli.rs` | 层级合成 / 口径 / 门内 PASS / 超门 FAIL / 半值 INCOMPLETE |
| 判据 | `scripts/g24_scene_gate.sh` | 一键门（两套实现对拍 + 负控） |
| 判据 | `scripts/g24_interop.py` | 三态结论 + 口径区分力用例（32.710931°，与 Rust 侧同数） |
| 判据 | `scripts/g24_scene_gate.sh` | 合成夹具自测 `--selftest`（GitHub Actions CI 已按 #95 移除） |

**数据政策**：真实工位坐标、`.frw`、控制器读数一律留在 `D:\roboguide-rust-data\`；
入库的只有**合成夹具**与工具代码。
