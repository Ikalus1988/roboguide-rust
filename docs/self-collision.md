# 本体自碰撞（连杆网格 ↔ 关节绑定）

> 关联：[kin-model.md](kin-model.md)（FK 口径）、[error-bands.md](error-bands.md) D6（碰撞覆盖边界）。
> 代码：`rgx-geom::rig`、`rgx-cli selfcheck`。

## 1. 为什么单独一层

- `rgx-geom::import`：网格从哪来（STL/OBJ）。
- `rgx-geom::collide`：两块网格怎么判（tri-tri + 包含）。
- **`rgx-geom::rig`（本文）**：一块网格属于**哪一节**——这是唯一缺口。
  有了它，每次 FK 出的 `Chain.frames` 就能把每块网格摆到世界系，再两两判干涉。

## 2. 绑定口径（唯一的）

```
LinkMesh { link_index, mesh, local }
  世界位姿 = Chain.frames[link_index] · local
```

- `link_index` 就是 `rgx_kin::fk::Chain::frames` 的下标：`0 = LinkBase`、`1..=6 = Axis1..6`、
  `7 = FacePlate`（M-10iA 与 M-900iB 都是 8 节）。**不按名字猜**。
- 相邻节（下标差 1）默认**不判**——关节两端本来就贴着，判了永远红；
  `--check-adjacent` 显式打开用于自查。
- 缺失网格的节进 `missing_links`，「没算」和「没撞」必须能区分；
  帧数组长度不足的次数进 `frames_missing_link`。

## 3. 命令行

```bash
rgx selfcheck <program.ls|moves.json> --model <M> --robot-mesh <rig.json> \
              [--dt ms] [--gap mm] [--check-adjacent] [--json]
```

- 逐段采样；L/C 段的采样没有关节角，**就地用 IK 补**（种子取上一段末端，保证关节连续），
  补了点会打印 `info: move N 的 K 个采样用 IK 补出关节角`。
- 任一点 IK 失败 → 整体失败（不会「跳过那一点」然后给你一个假 CLEAR）。
- 有干涉 → 退出码 1，并逐对列出 `link a ↔ b、撞了几个采样、首次 sample、Surface(n)/Containment`。

## 4. rig.json 格式

```json
{ "links": [
    {"link_index": 1, "mesh": {"file": "axis1.stl"}},
    {"link_index": 2, "mesh": {"file": "axis2.obj"}, "local": {"translate": [10, 0, 0]}},
    {"link_index": 3, "mesh": {"triangle_soup": [[[0,0,0],[1,0,0],[0,1,0]]]}}
] }
```

- `mesh.file` 相对 rig.json 所在目录（STL/OBJ，见 `rgx-geom::import` 的判据）。
- `mesh.triangle_soup` 直接给三角形（合成夹具/快速试）。
- **单位约定**：网格按**毫米**口径。ROS/URDF/ROS-Industrial 的 STL/URDF 惯例是**米**，
  `rgx-gui` 的 STL/OBJ 导入与 rig.json 载入会做单位启发式：仅当包围盒最长边 **< 5
  （mm 口径）** 判疑似米制并自动 ×1000，同时在面板日志给出一条说明 note；正常 mm
  网格零改动。CLI 的 `rig.json` 路径仍按原样读取（需要换算时用 `local.scale`）。
- `local` 支持三种（按 `T · R · S` 复合：先缩放、再翻轴系、最后偏移）：

  | 字段 | 含义 |
  |---|---|
  | `scale` | 等比例（导出件常是米制，`0.001` 转 mm） |
  | `wpr_deg` | FANUC `XYZWPR` 口径旋转 `R = Rz(R)·Ry(P)·Rx(W)`（`W` 绕 X、`R` 绕 Z），导出件的 −90° 轴系翻转直接写 `[0,-90,0]`（只动 `P`，新旧写法同矩阵） |
  | `translate` | 平移（mm） |

## 5. 判据现状

| 项 | 状态 |
|---|---|
| 相邻节跳过 / 显式开启 | ✅ 有测试 |
| 整体包含算干涉 | ✅（复用 `interference`） |
| 缺网格/缺帧必须报告 | ✅ |
| 净空 `gap` | ✅（最小距离 < gap 即干涉） |
| 真实连杆网格 | ❌ 未接入：需从 ROBOGUIDE 导出连杆 STL（现在用合成盒/圆柱立判据） |
| FK 精度 | ❌ 未校准（issue #2 S4）⇒ 结论只能读作「这套运动学下无干涉」 |

## 6. 实测（合成，`tests/fixtures/program_synth.ls` + `synth6-3d.def`）

```
大盒 rig（每节 600mm 立方，相邻 frame 相距 ~300mm）
  → 10 个采样、210 对，逐对报干涉（如 link 1 ↔ 3：10 个采样 Surface(31)），退出码 1
小盒 rig（每节 40mm 立方）
  → CONTINUOUS (本体无干涉)，退出码 0
```

## 7. 下一步

1. 真实连杆网格：从 ROBOGUIDE 导出 Axis1..6 + FacePlate 的 STL，写进 rig.json（不入库），
   跑一次「零位 + 关键姿态」的自碰撞，作为 G2.1 的本体侧证据。
2. `local` 支持旋转/缩放（导出件常带 -90° 轴系翻转）。
3. `G2.2 可达性`：与本体碰撞联动（可达但会撞 = 不可用）。
