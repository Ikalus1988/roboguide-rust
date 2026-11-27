# 构型（Config）串：解析 / 比较 / 参数化推导 / 按支选解

> 关联 [kin-model.md](kin-model.md)（FK 口径）、[reach.md](reach.md)（可达性）、
> [program-check.md](program-check.md)（程序体检）。代码：`rgx-kin::config`、`rgx kin cfg`、
> `rgx kin ik --config`；拟合脚本：`scripts/config_fit.py`。

## 1. FANUC 的形态

```
"N U T, 0, 0, 0"      三个字母 + J1/J4/J6 的 turn 数
"F D B, -1, 0, 2"
   ↑ ↑ ↑
   │ │ └── T / B ：腕部在上 / 下（top / bottom）
   └──── U / D ：肘部在上 / 下（up / down）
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

F/N·U/D·T/B 背后是「各机型几何约定」，**必须与 ROBOGUIDE 对拍**才能定（S4 的
`xyzwpr_f2_config` 列就是那份监督信号）。所以推导走 `ConfigConvention`——**每一项都是
显式参数**，而且**参数的形状是数据拟合出来的**：

> 每个字母由**某个关节轴的值**决定：`axis > threshold ⇒ 正支`（F/U/T），否则反支
> （N/D/B）。**决定字母的轴不固定**——2026-11-27 用 S4 的 42 姿实测数据反解时发现：
> 那台机器的 **F/N 跟 J5 走**（`J5 > 0 ⇒ F`，42/42 复现），**不是**跟 J1 走。

| 参数 | 含义 |
|---|---|
| `front_axis` / `front_threshold` | F/N 由哪个轴决定、阈值多少（值 > 阈值 ⇒ F） |
| `up_axis` / `up_threshold` | U/D 同理 |
| `top_axis` / `top_threshold` | T/B 同理 |
| `turn_zero_deg` | 各关节的 turn 零点（度） |
| `turn_sign` | turn 的正负方向 |
| `synthetic` | **这套约定是合成值**（true = 未对拍） |

`synthetic_default()` 只服务合成夹具与单测（F/N ← J1>0；U/D ← J3>0；T/B ← J5>0 的**占位**），
**不许当 FANUC 口径**。CLI 输出把参数与「未对拍」一起打印，没法被误读。

### 约定文件（JSON）

```json
{
  "front": {"axis": 5, "threshold": 0.0},
  "up":    {"axis": 3, "threshold": 0.0},
  "top":   {"axis": 5, "threshold": 0.0},
  "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "turn_sign": 1.0,
  "calibrated": false
}
```

- `axis` 是**关节号（1..6）**，不是下标（1 = J1）。
- **缺字段就报错并点名**（不默默用默认值）。
- **缺 `calibrated` 或 `calibrated: false` ⇒ 载入的约定仍标记 synthetic**（未与
  ROBOGUIDE 对拍）。只有显式写 `"calibrated": true` 才解除标记——「已校准」是需要证据
  的断言，不是默认值。

## 4. 与 IK 解支选择联动（G3.1 选解一致率的前半段）

`rgx kin ik <model> --pose x,y,z,w,p,r --config 'N U T, 0, 0, 0' [--convention <json>]`

- 先解出**全部**收敛解，再用**约定**把每个解推成构型，按**解支**（三个字母 F/N·U/D·T/B）
  筛选：命中支里残差最小的那个是首选解。
- **turn 数不参与筛选**：IK 解的关节角已归一化到 (−180,180]，turn 是控制器侧的整圈标签。
- **被滤掉的解一并报出来**（带各自构型）：不藏。
- **该支里没有解 ≠ 不可达**：报 `NO SOLUTION IN REQUESTED BRANCH` 并列出别的支的解，
  退出码 1；可达但不在你要的支，是两件事。
- 约定默认 `synthetic_default`（输出自带「未对拍」标记），`--convention <json>` 可换。

MCP 侧同名能力：`rgx mcp` 的 `ik` 工具多两个可选参数 `config` / `convention`，口径与
CLI 完全一致（同一份 `rgx-kin::config::select_by_branch`）。

## 5. 与 S4 数据的接法：拟合脚本

`scripts/config_fit.py` 把 (j_deg, cfg) 当监督信号反解约定：

```bash
python scripts/config_fit.py --in D:\roboguide-rust-data\kin_calib\kin_calib.jsonl \
    --out D:\roboguide-rust-data\kin_calib\config_convention.json
```

脚本的纪律：**逐字母报「拟合得出来吗 / 证据够吗」**，并**拒绝输出一份半成品约定**
（还有字母不可辨识时不出文件，除非 `--allow-partial`）。

### 2026-11-27 用 S4 的 42 姿实测数据拟合的结果

| 字母 | 拟合结果 | 一致率 | 证据 | 判定 |
|---|---|---|---|---|
| F/N | **J5 > 0 ⇒ F** | **42/42** | 4 个 F / 38 个 N | ✅ **可辨识**（推翻「F/N 跟 J1 走」的旧假设） |
| U/D | 无可用规则 | 41/42（最优解退化） | **只有 1 个 D 样本** | ❌ **证据不足**：任何规则都能隔离那 1 条，需要更多 D 样本 |
| T/B | 不可辨识 | — | 数据里**只有 T**（42/0） | ❌ 需要 B 支样本 |
| turn | 不可拟合 | 42/42（按最近整数） | 没有 \|J\| ≥ 360° 的样本 | ❌ 需要整圈样本（选支不依赖它） |

**同时抓到一个真 bug**：turn 的整圈数原先用 `floor((j - zero)/360)`，关节角归一化到
(−180,180] 后，−30° 会被算成 **−1 圈**，而控制器对 −30° 给的 turn 是 **0**。已改为
**取最近整数**（`round`），42 姿复核 turn 42/42。

### 还需要的样本（给 S4 采集侧）

1. **U/D 的 D 样本**：现有唯一一条是 KC12（j2=+30, j3=+60）。需要更多 D 姿态——
   建议扫 `j2 ∈ {±30, ±60}` × `j3 ∈ {±30, ±60, ±90}`（注意 KC36 同为 j2=30/j3=30 却是 U，
   D 与 U 的分界不像只由 j3 决定，**与 J2×J3 四杆耦合的怀疑一致**——这正是 handoff §六
   提到的机构学问题，需要 hp 线的四杆模型来定）。
2. **T/B 的 B 样本**：现有 42 条全是 T。需要能产生 B 的腕部姿态（先问手册：哪组
   J4/J6 组合会给 B）。
3. **整圈样本**：任一轴 |J| ≥ 360°（turn 标签用；选支不依赖）。
4. **该机型的 `-3d.def`**：有了它才能把「选解一致率」算出来（需要 FK/IK 的真实模型）。

## 6. 现状

| 项 | 状态 |
|---|---|
| 解析 / 规范化 / 比较 | ✅ 有测试（合法/非法各若干） |
| 参数化推导 | ✅ 机制就位，默认约定标记为 synthetic |
| 约定文件载入 | ✅ `ConfigConvention::from_json`（缺字段点名；`calibrated` 需显式） |
| 约定形状 | ✅ **按 42 姿实测数据重塑**（每字母 = 轴 + 阈值；F/N 实测跟 J5 走） |
| turn 整圈数 | ✅ **floor → 最近整数**（数据抓出的真 bug，已修） |
| FANUC 真实约定 | ❌ 未校准：F/N 可辨识，U/D 证据不足（1 个 D 样本），T/B 无样本，turn 无整圈样本 |
| 与 IK 解支选择联动 | ✅ **机制就位**（`select_by_branch` + `rgx kin ik --config` + MCP `ik.config`） |
| 选解一致率（G3.1 分母） | ❌ 未算：需要校准后的约定 + 该机型的 `-3d.def` |
