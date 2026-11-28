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
| `front` / `up` / `top` | 每个字母一条规则（`LetterRule`）：`gain·j[axis] (+ gain2·j[axis2]) > threshold` ⇒ 正支（F/U/T），否则反支（N/D/B）。**轴可以有两个**（实测那台的 U/D 就是 `J2 + J3` 的复合量） |
| `turn_zero_deg` | 各关节的 turn 零点（度） |
| `turn_sign` | turn 的正负方向 |
| `synthetic` | **这套约定是合成值**（true = 未对拍） |

`synthetic_default()` 只服务合成夹具与单测（F/N ← J1>0；U/D ← J3>0；T/B ← J5>0 的**占位**），
**不许当 FANUC 口径**。CLI 输出把参数与「未对拍」一起打印，没法被误读。

### 约定文件（JSON）

```json
{
  "front": {"axis": 5, "threshold": 0.0},
  "up":    {"terms": [[2, -1], [3, -1]], "threshold": -90.0},
  "top":   {"axis": 5, "threshold": 0.0},
  "turn_zero_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "turn_sign": 1.0,
  "calibrated": false
}
```

- `axis` 是**关节号（1..6）**，不是下标（1 = J1）。
- 两种规则写法：
  - **扁平（单轴）**：`{"axis": 5, "threshold": 0.0}`，可选 `gain` / `axis2` / `gain2`；
  - **复合（两轴带符号和）**：`{"terms": [[2, -1], [3, -1]], "threshold": -90.0}`，
    含义 `-(J2) + -(J3) > -90` ⇔ `J2 + J3 < 90` ⇒ **U**（反过来 ⇒ D）。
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

### 选解一致率一条命令（G3.1 的分母）

```
rgx kin selrate --samples <kin_calib.jsonl> --model <label|def> \
    [--convention <json>] [--joint-tol deg] [--pos-tol mm] [--min-rate ratio] [--json]
```

- 输入 = S4 的 (教点关节角, 教点笛卡尔位姿, 控制器构型串) 三元组 JSONL；每条做一次
  **笛卡尔 IK → 按支筛 → 与教点关节角比对**。
- 输出两个数，**含义不同，不要混**：
  - **选支命中**：请求的支里有没有解（没有 ⇒ 我们选不出控制器那一支，或该支不可达）；
  - **关节一致**：选中的解与教点关节角逐轴差在容差内（这才是「选解一致」的严格口径：
    支相同但解不同（肩肘换边）仍算不一致）。
- 退出码跟随 `--min-rate`（默认 1.0）：一致率达标 0，否则 1；用法/输入错 2。
- **同支多解怎么择一**（确定性的，不看教点）：残差差过容差（1e-4 mm / 1e-4 deg）⇒ 残差小的赢；
  残差在容差内（同族的数值噪声）⇒ **离零位更近的赢**（零位是中立姿态，控制器教的解通常离它更近）；
  还一样 ⇒ 逐轴比关节角。
- **`--branch-seed`**（默认关）：按请求的支造一颗 IK 种子，让求解器从目标支附近起步。
  它会改变落到哪个解族——合成夹具上**没有测出好处**（默认约定下反而更差），所以保持显式开关，
  供真机数据上做 A/B。
- 未校准的东西自带标记：约定是合成值时输出 `convention_synthetic: true`，且逐条列出
  未命中的原因与「解出来的支」。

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

### 2026-11-27 用 S4 的 51 姿实测数据拟合的结果（42 姿 + 采集侧补的 KC43-51）

| 字母 | 拟合结果 | 一致率 | 证据 | 判定 |
|---|---|---|---|---|
| F/N | **J5 > 0 ⇒ F** | **51/51** | 4 F / 47 N | ✅ **可辨识**（推翻「F/N 跟 J1 走」的旧假设；KC43/J1=+150、KC47/J1=−150 仍是 N） |
| U/D | **两轴规则**：`J2 + J3 < 90` ⇒ U（⇔ `≥ 90` ⇒ D） | **51/51**，余量 30° | 3 个 D：KC12(90)、KC45(150)、KC48(145) | ✅ **可辨识**（但**单轴解释不了**：KC48 的 J3=0 却是 D ⇒ U/D 是「有效肘角」的复合量，与 J2×J3 四杆耦合一致） |
| T/B | 只有 1 个 B（KC45） | — | 1 B / 50 T | ❌ 证据不足（任何规则都能隔离单点）；需 ≥3 个组合不同的 B 样本 |
| turn | **轴序 = (J1, J4, J6)**（唯一自洽排列）；零点可行区间 J4 (−10, 350]、J6 (−181, 179]（含 0） | **51/51** | KC44(J6=+359→第三位 1)、KC49(J4=−190→第二位 −1) | ✅ **已钉死**（且独立验证了 round-to-nearest 修复）；该机型限位内到不了 \|J\|≥360°，不必强求 |

**同时抓到一个真 bug**：turn 的整圈数原先用 `floor((j - zero)/360)`，关节角归一化到
(−180,180] 后，−30° 会被算成 **−1 圈**，而控制器对 −30° 给的 turn 是 **0**。已改为
**取最近整数**（`round`），51 姿复核 turn 51/51。

### 还需要的样本（给 S4 采集侧）

1. **T/B 的 B 样本 ≥3 个**，且 (j3, j4, j6) 组合各不相同（建议 j3=+150 邻域取点）。
2. **U/D 已经够了**（3 个 D + 30° 余量）；若要坐实「有效肘角 = f(j2, j3)」的函数形式，
   还需更多 D 样本去拟合（与四杆模型互为验证）。
3. **turn 不需要再采**（限位内到不了 ±360°；KC44/KC49 已把轴序与取整口径钉死）。
4. **该机型的 `-3d.def`**：留在采集侧本地数据目录即可（`D:\roboguide-rust-data\robot_lib\`，
   厂商数据永不入库）；我们只要派生结果（每轴放置参数 + 限位表，或直接跑一条选解一致率
   命令把结果贴回来）。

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
