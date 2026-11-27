# 构型（Config）串：解析 / 比较 / 参数化推导

> 关联 [kin-model.md](kin-model.md)（FK 口径）、[reach.md](reach.md)（可达性）。
> 代码：`rgx-kin::config`、`rgx kin cfg`。

## 1. FANUC 的形态

```
"N U T, 0, 0, 0"      三个字母 + J1/J4/J6 的 turn 数
"F D B, -1, 0, 2"
   ↑ ↑ ↑
   │ │ └── T / B ：腕部在上 / 下（top / bottom）
   │ └──── U / D ：肘部在上 / 下（up / down）
   └────── F / N ：J1 在基座前方 / 后方（front / near）
```

`turn` 是**整圈偏移**：同一个位姿，J1 = 370° 与 10° 是同一个姿态、不同 turn。

## 2. 已确定的部分（纯语法，不依赖机型）

```bash
rgx kin cfg "N U T, 0, 0, 0"                         # 解析 + 规范化输出
rgx kin cfg "N U T,0,0,0" --compare "N U T,1,0,0"    # 比较
```

| API | 语义 |
|---|---|
| `RobotConfig::parse` | 大小写不敏感；字母非法 / turn 数量不对 / turn 非整数 → 各自报错并指出第几项 |
| `same_branch` | 只比三个字母（turn 不同仍算同一支） |
| `turn_deltas` | J1/J4/J6 的 turn 差 |
| `same_all` | 字母 + turn 全同 |

## 3. 未确定的部分：推导（**必须显式给约定**）

`F/N U/D T/B` 背后是「各机型几何约定」，**必须与 ROBOGUIDE 对拍**才能定
（S4 数据里的 `xyzwpr_f2_config` 就是那份监督信号）。所以推导走
`ConfigConvention`——**每一项都是显式参数**：

| 参数 | 含义 |
|---|---|
| `front_j1_range` | J1 落在什么区间算 F，补区间算 N |
| `up_j3_sign` | J3 的什么符号算 U |
| `top_j5_sign` | J5 的什么符号算 T |
| `turn_zero_deg` | 各关节的 turn 零点（度） |
| `turn_sign` | turn 的正负方向 |
| `synthetic` | **这套约定是合成值**（true = 未对拍） |

```bash
rgx kin cfg --joints 0,0,10,0,20,0
# joints=[0,0,10,0,20,0]
# config = F U T, 0, 0, 0
# note: 用 ConfigConvention::synthetic_default 推导（…）——这套约定是**合成值，未与 ROBOGUIDE 对拍**
```

`synthetic_default()` 的名字里就写着 synthetic：它只服务合成夹具与单测，
**不许当 FANUC 口径**。CLI 输出把三条参数与「未对拍」一起打印，没法被误读。

## 4. 与 S4 数据的接法（待做）

S4 的 42 姿里每条都带 `Config`。等数据进仓（issue #2 附件/代码块），
把 `(j_deg, config)` 当成**监督信号**反解 `ConfigConvention`：

1. 先按分支聚类：同一支的所有姿态，`front/up/top` 应一致；
2. 用单轴样本定 `up_j3_sign` / `top_j5_sign`（哪个符号翻支）；
3. 用 ±360° 之外的样本定 `turn_zero_deg` 与 `turn_sign`；
4. 集齐后把 `synthetic` 置 false，并在 `docs/error-bands.md` 更新状态。

## 5. 现状

| 项 | 状态 |
|---|---|
| 解析 / 规范化 / 比较 | ✅ 有测试（合法/非法各若干） |
| 参数化推导 | ✅ 机制就位，默认约定标记为 synthetic |
| FANUC 真实约定 | ❌ 未校准（等 S4 的 Config 列） |
| 与 IK 解支选择联动 | ❌ 未做（IK 目前按「离种子最近」选解，不按 Config 选解） |
