# G2.4 帧表互导：工具链验证（2026-12-13）——**门未闭**

门原文（`docs/acceptance-gates.md` G2.4）：**自研复建 R558LAB 子工位，位姿互导误差 ≤0.5mm / 0.1°**。

本页只证明**判定层与抽取层是通的**，并如实说清「自研复建」那半边为什么还没法闭门。

## 1. 工具链（两端都在仓内）

| 端 | 工具 | 作用 |
|---|---|---|
| RG 侧 | `scripts/frw_frames_extract.py <workcell.frw> --out frames.json` | 从 `.frw` 布局层抽 `UserFrame` 记录（Name/UFrameNum/FrameX..FrameR）；半值记录写 `NaN`，不补 0 |
| 判定 | `scripts/g24_interop.py <ours.json> <rg.json> [--gate-mm 0.5] [--gate-deg 0.1]` | 按 Name 匹配，逐帧算位置欧氏差 + 姿态测地角；超门 `FAIL` 并点名，**不平均稀释** |

姿态口径复用 `rg_pose.wpr_to_matrix`（`R = Rz(R)·Ry(P)·Rx(W)`），与 `rgx-kin` 同一套。

## 2. 实测（`FEW_M7` 工位，本机唯一有帧记录的 `.frw`）

`FEW_M7.frw` 抽出 **7** 条：`JIG01_LH/RH`、`JIG02_LH/RH`、`JIG03`、`TipDress1` 的 **P 字段是半值（NaN）**，
`TIPDRESS` 是完整记录（`W179.97 / P−0.04 / R−59.32`）。

| 用例 | 结果 |
|---|---|
| 同一份数据自比（正确性） | `TIPDRESS OK 0.0mm / 0.0°`；6 条 NaN 记 `PARTIAL`；**verdict PASS** |
| 负控：`TIPDRESS.X += 1mm` | `TIPDRESS OVER 1.0mm`；**verdict FAIL** |

⇒ 抽取器会把「半值」与「超门」分开报，判定器对 1mm 的扰动会红（不是只会说 PASS）。

## 3. 为什么门还不能闭

1. **没有可对的自研场景**：G2.4 的实质是「自研复建 R558LAB 子工位」再互导；本仓现在没有这份场景
   （P2 M2 的工作台事项，`docs/p2-workbench-charter.md`），没有它就只能做「同一份数据自比」，
   那**不算互导**。
2. **本机工位大多没有帧表**：`M4_R558_TEST`（R558 试验台）与 `RGXCRX01HandlingPRO1` 的 `.frw`
   里 `UserFrame` 全是空槽（0 条）；运行中那台控制器的 `$MNUFRAME[1,1..3]` 也全是 0
   ⇒ 「布局层 ↔ 控制器层」这条替代对照在本机做不出来。
3. `FEW_M7` 工位当前**没在跑**（`list_workcells` 不可判定/端口不通），要拿控制器侧值得先起工位。

⇒ 下一步（任一）：
- 补一份自研场景（glTF/JSON）的帧表，再跑互导；或
- 起 `FEW_M7`（`open_workcell`，2–4 分钟）读控制器 `$MNUFRAME`，做「控制器层 ↔ 布局层」对照
  （注意两层的语义本来就解耦，对不上要按「阶段不同」记，不按误差记）。
