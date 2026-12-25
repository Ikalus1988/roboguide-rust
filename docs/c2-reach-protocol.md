# C2 可达性对拍协议（`rgx reach` ↔ RG KAREL `CHECK_EPOS`）

> **本文定位**：将 **C2（可达性对拍）**（`docs/requirements.md:143`、`docs/acceptance-gates.md:31` G2.2「与 RG reach 检查 ≥100 随机点位，一致率 ≥98%，不一致项裁定归档」）固化为可执行的单一协议真源。
>
> **上游真源与已实证基础**：
> - 验收总纲：`docs/requirements.md:140-154`（§1.11 C2）、`docs/acceptance-gates.md:31`（G2.2）
> - RG 侧非 GUI 取数实证：`docs/rg-check-probe-plan.md:928-1011`（§P1-B 结论，commits `b3401f3` / `b19468c`）与可复跑探针 [`scripts/rg-probe/RGPCHK4.kl`](../scripts/rg-probe/RGPCHK4.kl)
> - FANUC 官方手册真源：**KAREL Reference Manual Ver.6.31（MARAIKLRF06031E REV A）§A.3.7，第 A-50 页**（`CHECK_EPOS Built-In Procedure`）
> - rgx 侧唯一实现：`crates/rgx-kin/src/reach.rs:1-164`、`crates/rgx-kin/src/ik.rs:11-81`、`crates/rgx-kin/src/limits.rs:24-90`、`crates/rgx-cli/src/reach.rs:1-258`、`docs/reach.md:1-72`
> - 上位对拍协议草案：`docs/rg-diff-protocol.md:171-200`（§4.1，本文将其落地为可执行细则）
>
> **协议版本**：**v1.0（2026-12-14 冻结为「可执行细则」）** —— 采样点生成规则、两侧对照口径、
> 一致率阈值、逐点三态判定与失败分层**全部写死**；**执行**（起控制器、采 ≥100 点、跑对拍）
> 待控制器恢复后按本文件直接跑，**不需要再设计**。
>
> **v1.0 相对 2026-12-08 草案的四处实质改动**：
> 1. **§2.1 的 `--json` 状态词表按代码实际值订正**（`reachable` / `outside_limits` / `unreachable` /
>    `fk_error`）—— 草案写的 `"OK"|"LIMIT"|"FAIL"|"ERR"` 是**文本输出标签**，机器侧照草案映射会错；
> 2. **§6 的前置 1/2 标为「已完成」**（代码里早已修好：stdout 污染改 stderr、`verdict` 字段已补）——
>    草案让下一棒去修**已经修好的东西**；
> 3. **新增 §1.4（J 组合与姿态族覆盖口径）** 与 **§3.0（逐点三态判定 + 失败分层）** —— 把
>    「含哪些 J 组合/姿态边界」与「命中/未命中/无信息」写成机器可判的表；
> 4. **§3.1 增写一致率的分子/分母字面定义**（哪一桶、哪一面、无信息点算不算）。
>
> **协议红线**：
> 1. **单项对拍，不冒充 C1 闭合**：C2 只裁定「可达性（`reach`）」，不含本体自碰撞与刀尖/障碍物碰撞（§4）。
> 2. **零剔除凑数**：禁止在点集生成期先用 `rgx` 过滤掉不可达点，禁止事后删除不一致点重算一致率，禁止把模型报错（`ERR`）混作正常不可达点（§1、§3）。
> 3. **快照式结论**：每次对拍只对「RG 版本 × 工位/机型 × rgx 提交 × 冻结的点集哈希」四元组负责，换任一条件必须重跑（§4）。

---

## 1. 点集定义（形状、下限、姿态覆盖与可复现规则）

### 1.1 四桶分层形状与数量下限

单靠均匀随机点容易出现两类失真：① 全部落在工作空间腹地，两侧永远判 `true` 也能刷出 100% 一致率；② 几乎踩不到臂展边界、软限位边界与腕部奇异邻域。因此一份正式 C2 对拍点集必须由以下 **4 个命名桶（`bucket`）** 组成：

| 桶名（`bucket`） | 正式批次下限 | 冒烟批次下限（仅调试） | 构造形状与目的 |
|---|---:|---:|---|
| `random` | **≥100 点**（严格对齐 G2.2 硬门槛，`docs/acceptance-gates.md:31`） | ≥4 点 | 在**外扩 1.35× 额定最大臂展的外接包络**（如球壳/圆柱壳 + 外接盒混合）内按固定 `seed` 伪随机采样，使点集**自然同时包含可达点与不可达点**（经验目标：约 50%–75% 落在理论工作空间内，25%–50% 落在空间外或限位边缘）。**严禁生成期用 `rgx reach` 预过滤**。 |
| `grid` | **≥20 点** | ≥2 点 | 在工作空间前/左/右/高/低方向按确定性网格（如 3 个径向层 × 3 个高度层 × 3 个方位角，以零位 TCP 与机型包络为锚）均匀布点，专门暴露系统性坐标偏移、基座高度差或轴向符号错。 |
| `boundary` | **≥20 点** | ≥2 点 | 刻意贴近四类判别边界的点：① 最大臂展外缘 ±20 mm；② 基座内球盲区边缘；③ 单轴软限位附近（距 `$LOWERLIMS`/`$UPPERLIMS` ≤3°）与 J2/J3 耦合边界（如 G13X 实测 `J2+J3 ∈ [-62°, +66°]` 邻域，`crates/rgx-kin/src/limits.rs:70-83`）；④ 腕部奇异邻域（`|J5| ≤ 3°`）。 |
| `extreme` | **≥10 点** | ≥4 点 | **必含不可达极端哨兵点**（负对照，防「两侧恒返回可达」假通过），必须覆盖全部四类极端：① 远超臂展（如 `x/y/z + 2×max_reach` 或 `+2000~5000 mm`）；② 极端偏航/越界（如本机已实测触发 `15018` 的 `z + 1500 mm`、`15017` 的 `y + 1800 mm` 与 `R + 180°`，`docs/rg-check-probe-plan.md:956-964`）；③ 穿地/极低 `z` 或过顶奇异；④ 单轴硬超限（如 `J1` 或 `J5` 超界反算或超界位姿）。 |
| **合计** | **≥150 点**（其中 `random` 独立 ≥100） | **≥12 点**（**不可作 G2.2 验收依据**） | — |

### 1.2 姿态覆盖规则（`w, p, r`）与帧/构型基线

1. **姿态覆盖（禁止单一固定姿态）**：
   - `grid` 与 `random` 不能只测默认零姿态 `(0, 0, 0)` 或固定垂直姿态 `(180, 0, 0)`；
   - `random` 桶姿态必须覆盖连续范围：`w ∈ [-180°, 180°]`、`p ∈ [-85°, 85°]`、`r ∈ [-180°, 180°]`；
   - `grid` 桶至少交替覆写 4 组典型工装朝向（如水平前伸、竖直向下、侧向 90°、大滚转角 `±135°`）；
   - `boundary` 桶单列 ≥2 个接近万向锁的点（`|p| ∈ [87°, 89.9°]`），用于观察 WPR 数值稳定性（不混淆分支翻转与不可达，见 `docs/error-bands.md:12,29`）。
2. **帧基线（`uframe` / `utool`）**：
   - `rgx reach` 已接收 `--frames <file>`（`crates/rgx-cli/src/reach.rs`，与 `rgx check --frames` 共用同一解析器与语义）：帧表支持 `$MNUFRAME`/`$MNUTOOL` 回读文本或 JSON；程序里带非零 `UF/UT` 的笛卡尔点会换算到基座系（用户系 ⇒ 基座系 `p_base = UF ∘ p_user`，工具点 ⇒ 法兰 `p_flange = p_tcp ∘ T⁻¹`，依次作用），并在输出里标明已应用；缺表条目不按零帧顶替，逐条点名。不带 `--frames` 时保持原口径（按原始 XYZWPR 求解，即基座法兰 `UF=0, UT=0`）。
   - 用法：`rgx reach <program.ls> --model <label|def> --frames <frames.va|json> --limits-file <limits.json> --json`（`--poses` 是显式基座系目标，不需要 `--frames`）。
   - **C2 首轮基线仍锁定 `uframe = [0, 0, 0, 0, 0, 0]`、`utool = [0, 0, 0, 0, 0, 0]`**（与 `scripts/rg-probe/RGPCHK4.kl:13-24` 完全一致）；扩展非零 `UF/UT` 批次时，rgx 侧传 `--frames <file>`，RG 侧传同一组六元组/帧变换，并写入报告 `snapshot`。
3. **构型字段（`config`）**：
   - 点集每点显式携带 `config` 字段（如 `"N U T, 0, 0, 0"` 或 `null`），用于记录/对照口径（详见 §2.2 边界 2）；
   - `any_standard_config` 模式下该字段**只是记录/占位**，不决定探针行为（探针对每点固定扫 8 组标准构型；当前 `rgx reach dataset` 对所有点写 `"N U T, 0, 0, 0"`，不得当作该点真实解支）；`fixed_config` 模式才需要真实构型。

### 1.3 点集文件 JSON Schema 与可复现 `seed` 规则

点集文件统一存放在数据目录（如 `D:\roboguide-rust-data\c2-reach\datasets\<dataset_id>.json`，语料不进主仓，只把小规模回归夹具按需入库），Schema 版本 `"rgx-reach-points/v0.1"`：

```json
{
  "schema_version": "rgx-reach-points/v0.1",
  "dataset_id": "c2_r558_20261208_s42",
  "robot_model": "R558",
  "generated_at": "2026-12-08T23:00:00+08:00",
  "generator": {
    "tool": "rgx-c2-gen",
    "version": "0.1.0",
    "prng": "splitmix64",
    "seed": 20261208
  },
  "envelope_mm": {
    "anchor_tcp": [1600.0, 0.0, 1200.0],
    "max_reach_mm": 2500.0,
    "random_scale": 1.35
  },
  "uframe": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "utool": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
  "counts": {
    "random": 100,
    "grid": 24,
    "boundary": 20,
    "extreme": 12,
    "total": 156
  },
  "points_sha256": "<仅对规范化 points[] 数组计算的 SHA-256 十六进制串>",
  "points": [
    {
      "id": "R001",
      "bucket": "random",
      "pose": { "x": 1420.5, "y": -310.2, "z": 980.0, "w": 175.0, "p": -12.5, "r": 40.0 },
      "config": "N U T, 0, 0, 0",
      "sentinel": null
    },
    {
      "id": "E001",
      "bucket": "extreme",
      "pose": { "x": 1600.0, "y": 0.0, "z": 2700.0, "w": 0.0, "p": 0.0, "r": 0.0 },
      "config": "N U T, 0, 0, 0",
      "sentinel": "must_unreachable:z_plus_1500mm"
    }
  ]
}
```

**可复现硬规则（三条）**：
1. **显式锁定 PRNG + `seed`**：`generator.prng` 与 `generator.seed` 为必填字段；若用脚本生成，须固定语言与具体算法（如 Rust `SplitMix64` / `StdRng::seed_from_u64` 或 Python 显式注明版本与 `random.Random(seed)`），确保相同参数重跑产出逐数相同的 `points[]` 与 `points_sha256`。
2. **坐标保留固定小数位**：所有 `x, y, z, w, p, r` 在冻结落盘前统一四舍五入到 **3 位小数**（0.001 mm / 0.001°），避免两侧因 JSON 浮点串 ↔ KAREL `REAL`（32 位单精度浮点，约 7 位有效数字）截断差引发无意义差异。
3. **冻结即不可变**：正式对拍消费的是落盘后的 JSON 文件本身，报告必须记录 `points_sha256`；如需增删或修改任意点位，必须新建 `dataset_id`（不得覆盖旧文件）。

### 1.4 J 组合与姿态族覆盖口径（`boundary` 桶与 `grid` 桶的「必含清单」）

§1.1 只规定了四桶的**数量**；本节规定**必含的 J 组合族与姿态族**——
否则「≥20 个 boundary 点」很容易全部落在同一种边界上，测不出系统性偏差。

**A. `boundary` 桶必含的 J 组合族（每族 ≥2 点，族内落点必须逐点记进点集文件）**

| 族 | 覆盖的组合 | 目的（对应哪类系统偏差） | 落点构造 |
|---|---|---|---|
| `bnd_reach` | 最大臂展外缘 ±20mm | 臂展尺度/基座高度偏差 | 以 `max_reach_mm` 反算 XYZ 方向 ±20mm |
| `bnd_base_blind` | 基座内球盲区边缘 | 肩部近基座不可达区的判定差 | 基座正上方/侧上方盲区边界 |
| `bnd_single_limit` | 单轴软限位附近（距 `$LOWERLIMS/$UPPERLIMS` ≤3°） | 限位表数值差、限位方向差 | 逐轴各取一个（**J1/J4/J6 与 J2/J3 分开取**） |
| `bnd_coupling` | **J2+J3 耦合边界**（本机实测窗口 `J2+J3 ∈ [-61.8°, 65.82°]`，`rgx-kin/src/limits.rs:81-89`） | 耦合限位未接入 `rgx reach` ⇒ 预期 `FP` 高发区 | 沿 `J2+J3` 窗口上下沿各取点（窗口外 1~3°） |
| `bnd_wrist_sing` | **腕部奇异邻域** `|J5| ≤ 3°` | 奇异面附近的 IK 分支/收敛差 | J5 = 0° / ±3°，配不同 J4/J6 |
| `bnd_gimbal` | **万向锁** `|P| ∈ [87°, 89.9°]` | WPR 分支翻转 vs 真不可达的区分 | 姿态取该区间、位置取工作空间腹地 |
| `bnd_j12_same` | J1 与 J2 同向大角 / 反向大角 | 大臂与前臂同向/反向的臂展差异 | `J1 ∈ {±120°}` × `J2 ∈ {±60°}` 四组合各 1 点 |

**B. `grid` 桶必含的 4 组典型工装朝向**（与 §1.2 呼应，落到具体值）

| 朝向族 | `W,P,R` | 目的 |
|---|---|---|
| 水平前伸 | `180, 0, 0` | 最常见的工装姿态 |
| 竖直向下 | `180, -90, 0` | 俯冲加工 |
| 侧向 90° | `180, 0, ±90` | 侧向工位（左右各一） |
| 大滚转 | `180, 0, ±135` | 大滚转下的腕部可达 |

**C. `random` 桶的 J 组合覆盖硬要求**

`random` 点是**笛卡尔点**（不是 J 组合），因此它的「J 组合覆盖」= **它解算出来的 J 组合分布**。
判据：跑完后统计 `rgx` 给出解的 **J1/J2/J5 三轴分位**：

- `J1` 必须覆盖 `[-180°, 180°]` 的 ≥80% 区间（不许全落在一侧）；
- `J2` 必须同时出现**正角**与**负角**两组（各 ≥15%）；
- `J5` 必须出现 `|J5| ≤ 10°` 的点（腕部近零区）**且**出现 `|J5| ≥ 60°` 的点。

不满足 ⇒ 该批 `random` **不算 G2.2 的随机桶**（判 `INVALID`，补采重跑）——
理由：J 组合覆盖不足的随机桶会系统性偏向「容易解的位姿」，一致率会虚高。

**D. 姿态覆盖的统计口径**

每批必须报告：`|P| > 80°` 的点数（万向锁近邻）、`R` 的绝对值 > 135° 的点数（大切姿态）、
`W` 落在四个象限的分布。任一为 0 ⇒ 该桶的姿态覆盖不成立（`INVALID`，补采）。

---

## 2. 两侧判定口径

### 2.1 rgx 侧（`rgx reach`）

**代码真源**：`crates/rgx-kin/src/reach.rs:39-164`、`crates/rgx-kin/src/ik.rs:11-81`、`crates/rgx-kin/src/limits.rs:24-90`、`crates/rgx-cli/src/reach.rs:159-258`、`docs/reach.md:19-33`。

1. **底层四态与二值主口径**：

| 内部 `ReachVerdict`（`rgx-kin/src/reach.rs:38-47`） | 文本输出标签（`rgx-cli/src/reach.rs:227-262`） | **现行 `--json` 的 `verdict` 字符串**（`reach.rs:189-213`，机器侧只认这个） | C2 二值判定 |
|---|---|---|---|
| `Reachable { solutions }` | `OK` | `"reachable"`（+ `reachable: true`、`joints: [6 个数]`、`best_pos_mm: 0.0`、`best_ori_deg: 0.0`） | **`REACHABLE`** |
| `OutsideLimits { solutions_found }` | `LIMIT` | `"outside_limits"`（+ `reachable: false`、`joints: null`、两个 `best_*` 为 `null`） | **`UNREACHABLE`**（限位拒收） |
| `Unreachable { best_pos_mm, best_ori_deg }`（有限值） | `FAIL` | `"unreachable"`（+ `reachable: false`、`joints: null`、`best_pos_mm: <有限数>`、`best_ori_deg: <有限数>`） | **`UNREACHABLE`**（几何/收敛拒收） |
| `Unreachable { INFINITY, INFINITY }`（源自 `IkError::Kinematics`，`rgx-kin/src/reach.rs:152-155`） | `ERR` | `"fk_error"`（+ `reachable: false`、`joints: null`、两个 `best_*` 为 `null`） | **`EXCLUDED`（模型 FK 错误，禁止算 `UNREACHABLE`）** |

> ⚠ **机器侧只认 `verdict` 字符串，不要用 `reachable` 布尔反推**：布尔只分「可达/不可达」，
> 而 `outside_limits` 与 `fk_error` 的布尔都是 `false` ⇒ 只看布尔会把**模型 FK 失败**当成
> **正常不可达**（这正是 §3.1 里 $E$ 集合要单独摘出去的那一类）。

2. **不能只看 `reachable` 布尔——必须同时核查四项约束**：
   - **必须启用 `--limits-file`（`limits_applied == true`）**：未传限位表时，`rgx reach` 只把解归一化到 `(-180, 180]`，不查各轴真实上下限（`docs/reach.md:23,32-33`、`crates/rgx-cli/src/reach.rs:206`）。C2 正式对拍**强制传与目标工位同源的 `--limits-file`**（数值取自工位 `$MRR_GRP[1].$LOWERLIMS/$UPPERLIMS`，`docs/rg-check-probe-plan.md:95-105`），若 `limits_applied == false`，整批报告无效。
   - **程序含非零 UF/UT 时必须传 `--frames <file>`**：否则 `rgx reach` 按原始 XYZWPR 求解（把未知帧当成零帧，会让 C2 对拍算错坐标系）；传了帧表后已应用条数会以 `note:` 说明，缺表条目不静默。
   - **IK 收敛容差（写死口径）**：`pos_tol_mm = 1e-4 mm`、`ori_tol_deg = 1e-4°`、`max_iterations = 200`、`max_seeds = 76`、`seed_step_deg = 30.0°`、`seed_levels = 5`、`dedupe_deg = 0.5°`（`crates/rgx-kin/src/ik.rs:67-76`）。
   - **不比最优姿态/关节选解**：`rgx reach` 只回答「是否存在至少 1 个满足容差与限位的解」，不指定目标构型（`crates/rgx-kin/src/ik.rs:24-25`）；多解选哪一支归 **G3.1②**，不混进 C2 / G2.2。
   - **单轴限位 vs J2/J3 耦合限位现状**：现行 `IkOptions::limits`（`crates/rgx-kin/src/ik.rs:57`）只接 6 轴单轴限位 `[[f64; 2]; 6]`，`CouplingLimit`（`crates/rgx-kin/src/limits.rs:70-90`）当前仅接入 `posegen`、**尚未接入 `rgx reach`**。在接入前，单轴合法但 J2/J3 耦合越界的点在 `rgx` 侧会报 `OK`、在 RG 侧会报非 0（`FP`），按 §3.2 归入 `model_side`。
3. **现行 `rgx reach --json` 的两处代码缺陷（自动对拍接入前必知/必修）**：
   - **缺陷 A（stdout 污染 JSON，`crates/rgx-cli/src/reach.rs:163-166`）**：同时传 `--limits-file` 与 `--json` 时，第 165 行向 **stdout** 打印 `limits: 机型 ...`，会破坏 JSON 解析（应改为仅非 `--json` 时打印或输出到 `stderr`）。
   - **缺陷 B（`--json` 缺少显式 `verdict` 字段，`crates/rgx-cli/src/reach.rs:180-200`）**：`OutsideLimits` 用 `f64::NAN`、`ERR`（FK 失败）用 `f64::INFINITY`，两者经 `serde_json` 都变成 `null`，导致机器读取 `--json` 时**无法区分 `LIMIT` 与 `ERR`**。在 `reach.rs` 补齐显式 `"verdict": "OK" | "LIMIT" | "FAIL" | "ERR"` 前，自动对拍器不得盲信 `reachable: false` 全是正常不可达，须同步核对文本输出或确认 `calibrated`/无 FK 错误。

---

### 2.2 RG 侧（KAREL `CHECK_EPOS`）

1. **官方手册原文与页码（权威依据）**：
   - 来源：**FANUC Robotics SYSTEM R-J3iB / R-30iA KAREL Reference Manual Ver.6.31（文档号 `MARAIKLRF06031E REV A`），§A.3.7，第 A-50 页**（原文已归档于 `docs/rg-check-probe-plan.md:979-998`）：
     ```text
     CHECK_EPOS Built-In Procedure
     Purpose: Checks that the specified position is valid and that no motion errors
              will be generated when moving to this position.
     Syntax : CHECK_EPOS (eposn, uframe, utool, status <, group_no>)
     [in]  eposn   : XYZWPREXT
     [in]  uframe  : POSITION
     [in]  utool   : POSITION
     [out] status  : INTEGER
     [in]  group_no: INTEGER
     %ENVIRONMENT Group :PBCORE
     Details: ... status explains the status of the check.
              If the position is reachable, the status will be 0.
     ```
2. **本机实校签名与二值判定口径**（`docs/rg-check-probe-plan.md:944-967,1000-1003`、`scripts/rg-probe/RGPCHK4.kl:6-40`）：
   - `eposn` 声明为 `XYZWPR`（或 `XYZWPREXT` / `JOINTPOS`）；`uframe`、`utool` 声明为 **`XYZWPR`**（直接赋 `.x/.y/.z/.w/.p/.r`，传帧变换本身，不是帧号）；`group_no` 传 `1`；
   - **二值判定**：
     - **`status == 0` ⇒ `REACHABLE`**（手册原文：「该位置有效，且移动到此位置不会产生运动错误」）；
     - **`status != 0` ⇒ `UNREACHABLE`**（同时必须原样保留整数状态码，如 `M4_R558_TEST` 已实测的 `15017`【`y+1800mm` / `R+180°`】与 `15018`【`z+1500mm`】；具体错误字典码名待查控制器错误码表，**不影响二值判定**，`docs/rg-check-probe-plan.md:1010-1011`）。
3. **非 GUI 执行链（已实测跑通，`docs/rg-check-probe-plan.md:932-942`）**：
   - ① `ktrans.exe <src.kl>` 编译（注意 `.pc` 落在当前工作目录而非源文件目录）；
   - ② FTP `STOR MD:<prog>.PC` 上传，经 `SHOW PROG <prog>` 确认注册为 `PC` 程序；
   - ③ KCL 使能：`$KAREL_ENB = 1`（原值 `0`，未开时静默不执行）+ `$RMT_MASTER = 1`（原值 `2`）；
   - ④ 由 ASCII TP 程序（`.LS`）执行 `CALL <KAREL程序>`，再 KCL `RUN <TP程序>`（直接 KCL `RUN <PC>` 无效）；
   - ⑤ KAREL 写结果到 `FR:<out>.TXT`（模式用 `'AP'` 或 `'RW'`，`'w'` 非法，不写 `MD:`），FTP `RETR FR:<out>.TXT` 取回；
   - ⑥ 跑完恢复 `$RMT_MASTER = 2`（`$KAREL_ENB` 现状见 `docs/rg-check-probe-plan.md:1005-1009`，移交工位时置回 `0`）。
4. **RG 侧四条语义边界（对拍前必对齐）**：
   - **边界 ①（`config_data` 构型约束 — 最关键差异）**：KAREL `XYZWPR` 结构体自带 `config_data`（`N/F, U/D, T/B, turn1, turn2, turn3`）。直接从 `CURPOS(0, 1)` 复制改坐标时（如 `RGPCHK4.kl:25`），`CHECK_EPOS` 检查的是「**在当前构型 `config_data` 下**是否可达」，而 `rgx reach` 检查的是「**是否存在任意构型**可达」。为防止构型口径错位，协议定义两种显式模式（写入报告 `snapshot.rg_config_mode`）：
     - `any_standard_config`（**C2 主口径 / 唯一可过门口径**）：对每个笛卡尔点，在 KAREL 循环内对 8 组标准非多圈构型（`{N,F} × {U,D} × {T,B}`, `turns = (0,0,0)`）依次调 `CHECK_EPOS`，任一返回 `0` 即判 `REACHABLE`，并记录命中的首组构型与其余状态码；从而与 `rgx reach` 的「存在任意限位内解即可达」保持语义同构。现行生成器见 `scripts/c2_probe_any_config.py`（模板 `scripts/rg-probe/C2CHK.kl`，用 KAREL `CNV_STR_CONF` + `POS(..., cfg)` 直接构造 8 组标准构型）；
     - `fixed_config`（**对照口径**）：按点集里指定的单一 `config`（或继承 `CURPOS` 构型）单次调用 `CHECK_EPOS`；使用此模式时，若出现 `rgx=REACHABLE` 而 `RG=UNREACHABLE` 且切换构型后 RG 变为 `0`，按 §3.2 归入 `sample_side`（不得冤枉 `rgx`）。
     - **禁用口径 `candidate_set_scan`**：历史上扫 `base,0,256,512,1024,2048,4096,8192` 的产物只有 3 个值曾命中（后 5 个在 559 点里 0 命中），既不是 8 组标准构型，也不能作为 G2.2 过门依据；已有 `snapshot.rg_config_mode=candidate_set_scan` 的报告只算探索读数（见 `docs/c2-fp-triage-2026-12-15.md`）。
   - **边界 ②（不含 3D 碰撞）**：`CHECK_EPOS` 运行于虚拟控制器 `frvirtual.exe`，完全不检查连杆自碰撞或障碍物碰撞（`docs/rg-check-probe-plan.md:973-975`）。
   - **边界 ③（单精度浮点）**：KAREL `REAL` 为 32 位 IEEE-754 单精度（约 7 位有效数字），点集坐标须按 §1.3 控在 3 位小数内，贴近毫米/度级边界的点按 §3.2 归类核验。
   - **边界 ④（分批大小）**：单份 KAREL 程序源码/变量数组受控制器内存与编译限制，≥150 点可拆成多个 50 点子批（如 `C2B01..C2B04`，唯一程序名防 `COPY OVERWRITE` 幽灵缓存，`scripts/kin_calib_sample.py:254-258`）或由 KAREL 读取 `FR:` 点集文本逐行校验后汇总。

---

## 3. 一致率计算、过门判据与不一致点归类

### 3.0 逐点三态判定（命中 / 未命中 / 无信息）与失败分层

> **为什么要三态**：二值「一致/不一致」会把**「控制器没答」**混进「不一致」，
> 分母被通信故障吃掉 ⇒ 一致率既不可信也不可复现。三态把**信息量**显式写进每个点。

#### 3.0.1 三态定义（每个点恰有一个）

| 三态 | 机器字段 | 含义 | 进入一致率分母？ |
|---|---|---|---|
| **命中** | `match = "AGREE"` | 两侧都判**可达**，或两侧都判**不可达** ⇒ 结论一致 | ✅ 进（且计入分子） |
| **未命中** | `match = "FP"` 或 `"FN"` | 两侧结论相反 ⇒ 真不一致，必须归因归档 | ✅ 进（**不进分子**） |
| **无信息** | `match = "EXCLUDED"` | 该点**没有得到有效判定**（任一侧没答/模型前提不成立） | ❌ 不进主一致率分母；但**进**保守一致率分母（§3.1 第 3 式） |

#### 3.0.2 「控制器没答」与「真的不可达」的**硬区分**（本节是防假绿的核心）

| RG 侧（KAREL `CHECK_EPOS`） | 含义 | 三态归属 |
|---|---|---|
| `status == 0` | 控制器答了：**可达** | 正常参与判定 |
| `status != 0`（整数码，如 `15017`/`15018`） | 控制器答了：**不可达**（**这是有效信息**） | 正常参与判定 |
| **没有 status**（探针没执行 / `$KAREL_ENB=0` / `FR:` 输出文件缺失或为空 / 读失败 / 状态码解析失败） | **控制器没答** ⇒ **不是不可达** | ⇒ `EXCLUDED`（无信息） |

| rgx 侧（`rgx reach --json` 的 `verdict`） | 含义 | 三态归属 |
|---|---|---|
| `"reachable"` | 可达（有解） | 正常参与判定 |
| `"outside_limits"` | 位姿够得着但**解都超限位** ⇒ 不可达 | 正常参与判定 |
| `"unreachable"`（残差有限） | 几何/收敛拒收 ⇒ 不可达 | 正常参与判定 |
| `"fk_error"` | **模型 FK 失败**（机型未校准等）⇒ **不是不可达** | ⇒ `EXCLUDED`（无信息） |

⇒ **两条铁律**：
1. **「没答」永远不是「不可达」**：RG 侧没有 status、rgx 侧 `fk_error` ⇒ 一律 `EXCLUDED`，
   **禁止**把它们计入「不可达」或计入分子；
2. **`EXCLUDED` 的来源必须逐点写明**（`excluded_reason` ∈
   `rg_fk_error` / `rg_no_status` / `rg_probe_not_executed` / `rg_output_missing` /
   `rg_read_failed` / `rg_status_parse_failed`），**不允许只报一个总数**。

#### 3.0.3 状态组合矩阵（9 格，每格的处置写死）

| rgx ＼ RG | `status == 0`（可达） | `status != 0`（不可达） | 无 status（没答） |
|---|---|---|---|
| `"reachable"` | **命中**（TP） | **未命中**（FP，**高危**：真机跑不了却放行） | **无信息**（EXCLUDED） |
| `"outside_limits"` / `"unreachable"` | **未命中**（FN，误拒） | **命中**（TN） | **无信息**（EXCLUDED） |
| `"fk_error"` | **无信息**（EXCLUDED） | **无信息**（EXCLUDED） | **无信息**（EXCLUDED） |

#### 3.0.4 失败分层（**自上而下，先命中先归层**；一层只判一次）

| 层 | 判据 | 影响面 | 处置 |
|---|---|---|---|
| ① 通道/环境层 | 任一侧整批「没答」（RG 侧无 status 的点占比 > 0，或 `rgx` 侧整批 `fk_error`） | **整批** | `gate_g22_pass = false`，标 `INVALID_ENV`，**整批作废重跑**；禁止抽点续跑 |
| ② 前提层 | `limits_applied == false` / 两侧 `uframe`/`utool` 不逐位一致 / `rgx_calibrated == false` 且点集依赖该模型 | **整批** | 标 `INVALID_PRECOND`，对齐前提后重跑（§3.1 过门条件 3） |
| ③ 样本层 | 单点差异，原因是构型口径（`fixed_config` 换构型后 RG 变 0）、小数位/单精度截断、帧不一致 | 单点 | 归 `sample_side`（§3.2），修正后重跑该点 |
| ④ 模型层 | 单点差异，原因是 rgx 真实缺口（耦合限位未接入、IK 种子漏支、FK 未校准、限位表数值不符） | 单点 | 归 `model_side`，开缺陷/待办，修后重跑 |
| ⑤ 边界层 | 两边都对但贴边阈值不同（且满足 §3.2 的硬数值门） | 单点 | 归 `boundary_tolerance`，允许 ≤2% 容忍余量内归档豁免，但须记录贴边量 |

> **层序的意义**：① ② 是**整批**问题（重跑前不改任何单点结论），
> ③④⑤ 才是**单点**归因 —— 顺序反了会出现「用单点解释整批故障」的错误结论。

### 3.1 分母口径与 G2.2 过门判据

为杜绝「剔除难解点凑高分」或「拿 10 个极端点稀释随机桶」，报告**必须同时输出三组统计量**，并以明确的分母公式落地：

- 令全批总点数为 $N$，各桶点数为 $N_{\text{random}}, N_{\text{grid}}, N_{\text{boundary}}, N_{\text{extreme}}$；
- **排除点集合 $E$（`excluded`）**：仅限非几何执行故障——`rgx` 侧报 `ERR`（`IkError::Kinematics`，模型 FK 失败）或 RG 侧漏读/通信失败/探针未执行。**禁止把任何正常 `LIMIT`、`FAIL` 或非零 `status` 放进 $E$**；
- **可比点集合 $C = \text{All} \setminus E$**，其中随机桶可比点为 $C_{\text{random}}$；
- **混淆矩阵（以 RG 侧 `CHECK_EPOS` 为参照真值）**：
  - `TP`：RG 可达 ∧ rgx 可达；
  - `TN`：RG 不可达 ∧ rgx 不可达；
  - `FP`（假可达 / 漏拒）：RG 不可达 ∧ rgx 可达（高危：会把真机跑不了的点放行）；
  - `FN`（假不可达 / 误拒）：RG 可达 ∧ rgx 不可达。
- **三个必报一致率**（**分子/分母的字面定义**，机器按此实现，不许另作解释）：
  - **分子** = 该口径下 `match == "AGREE"` 的**点数**（即 `TP + TN`；`FP`/`FN` 一律**不进分子**）；
  - **分母** = 该口径下**可比点**（`match != "EXCLUDED"`）的点数；
  - **无信息点（`EXCLUDED`）不进主一致率与全批一致率的分母**，但**进保守一致率的分母**（第 3 式）；
  1. **G2.2 主一致率（随机桶可比面）**：
     $$\text{agreement\_random\_pct} = \frac{\text{TP}_{\text{random}} + \text{TN}_{\text{random}}}{|C_{\text{random}}|} \times 100\%$$
  2. **全批可比面一致率（四桶合计）**：
     $$\text{agreement\_all\_pct} = \frac{\text{TP} + \text{TN}}{|C|} \times 100\%$$
  3. **全体保守一致率（把 `excluded` 计入分母且视作不一致）**：
     $$\text{conservative\_all\_pct} = \frac{\text{TP} + \text{TN}}{N} \times 100\%$$

**G2.2 正式过门硬判据（五条须同时满足，任一不满足即 `gate_g22_pass = false`）**：

| # | 过门条件 | 阈值 / 要求 | 不满足时的处置 |
|---|---|---|---|
| 1 | 有效随机点规模 | $|C_{\text{random}}| \ge 100$ | 补采重跑，不得以小样本充数 |
| 2 | 零排除点红线 | $|E| = 0$（`rgx` 零 `ERR` 且 RG 探针零漏读） | 整批标 `INVALID`；先修模型 FK 或探针通道，禁止「跳过坏点算 98%」 |
| 3 | 前提一致 | `rgx` 启用同源 `--limits-file`（`limits_applied == true`），双方 `uframe`/`utool` 逐位一致 | 整批标 `INVALID`，对齐前提后重跑 |
| 4 | 主一致率与负对照 | $\text{agreement\_random\_pct} \ge 98.0\%$ **且** `extreme` 桶真阴性召回率 $= 100\%$（`extreme` 桶 `FP = 0`，防退化恒真）**且** 随机桶含非空不可达点（$\text{TN}_{\text{random}} + \text{FP}_{\text{random}} > 0$） | 未过门；逐点归因并开修 |
| 5 | 不一致项全归档 | 全部 `FP + FN` 不一致点 **100% 填入 `mismatches[]` 并完成归类与裁定**（`docs/acceptance-gates.md:31`） | 缺裁定即不予归档通过 |

> **关于 `boundary` 桶**：`boundary` 桶刻意密集贴边，不并入 `agreement_random_pct` 分子分母，但**必须**在 `agreement_all_pct` 与分桶表中完整披露，防止问题被藏在边界里。

### 3.2 不一致点四类归因规范（禁止「其他/未知」兜底）

每条 `rgx(p) != rg(p)` 的不一致点必须归入以下四类之一，并附**可核验的量化证据**：

| 归因类（`category`） | 含义 | 典型触发场景 | 必备核验证据（缺证据不许归入此类） | 处置去向 |
|---|---|---|---|---|
| `sample_side` | **样本 / 口径侧差异**（非算法错，是输入或对照口径未对齐） | ① RG 用 `fixed_config` 单构型拒收，但切换另一标准构型后 `CHECK_EPOS == 0`；② 点集未锁小数位致单精度截断跳变；③ 两侧 `uframe`/`utool` 配置不一致；④ 探针 config_data 候选集漏覆盖标准构型（如旧 `candidate_set_scan` 漏 NDB/FDB） | 给出对比复测记录（例如切换构型后的 `CHECK_EPOS` 状态码或帧快照差分） | 修正采样/口径后重跑；不计为 `rgx` 内核缺陷 |
| `model_side` | **模型 / 限位侧差异**（`rgx` 侧真实缺口或 bug） | ① **`FP`（限位/耦合/包络未建模）**：`rgx` 判可达但控制器因 J2/J3 耦合/关节干扰或包络报非 0；② **FK 偏移**：必须拿真机样本实测 FK 误差，**不得仅凭 `rgx_calibrated=false` 推断**（该字段在 `reach --json` 里是固定写死的）；③ **`FN`（IK 种子漏支）**：RG 判 `0`，`rgx` 76 种子均未收敛；④ 单轴限位表数值与 `$MRR_GRP[1]` 不一致或 config_data 口径错位（后者应归 `sample_side`） | 列出 `rgx` 解的关节角（如 `J2+J3` 值）、`best_pos_mm`/`best_ori_deg`、或与 G3.1① FK 残差对照 | 记入缺陷/待办修复（如把 `CouplingLimit` 接入 `rgx reach`、校准 FK、加密 IK 种子），修后重跑 |
| `boundary_tolerance` | **两边都对但阈值边界差异**（物理贴边 + 数值容差差异） | 点落在臂展极限、单轴/耦合限位紧贴边或奇异面（`J5 ≈ 0°`），两侧因收敛容差（`1e-4 mm / 1e-4°` vs 控制器内部容差）或浮点舍入一松一紧 | **必须满足至少一条硬数值门**：① `rgx` 最好解距任意轴限位 `<0.5°`；② `|J5| < 1.0°`（腕部奇异贴边）；③ 不可达侧 `best_pos_mm < 2.0 mm` 且 `best_ori_deg < 0.5°`；④ 距臂展边界 `<2.0 mm`（不满足硬数值门禁止归入此类） | 允许在 `2%` 容忍余量内归档豁免，但须明确记录贴边量 |
| `rg_side_anomaly` | **RG 探针 / 环境异常** | `$KAREL_ENB` 关闭、输出文件截断、状态码解析失败、工位端口漂移 | 附 `FR:` 文件原文、`logfile.txt` 增量或 `CURPOS.DG` 身份核验日志 | **整批作废重跑**，不允许作为单点豁免 |

---

## 4. 边界声明（不许夸大）

1. **C2 可达性对拍 ≠ C1 闭合**：
   - C1（`docs/requirements.md:142`、`docs/rg-diff-protocol.md` §3）要求同一 `.ls` 的**全分项体检结论**（装载器 + 可达性 + 本体自碰撞 + 刀尖碰撞）与 RG 逐字段一致；
   - 本机实证已确认虚拟控制器 `frvirtual.exe` 无 3D CAD 网格，本体碰撞与刀尖碰撞位于 PC 侧 CHUIWorld、**目前无非 GUI 取数路径**（`docs/rg-check-probe-plan.md:973-975`、`roboguide-mcp/docs/coverage-gaps.md:127-135,162,168`）；
   - 因此，即便 C2 可达性以 ≥98% 过门，**C1 依然未闭合**，`rgx diff-rg` 的 `fully_compared` 仍保持 `false`（退出码 `3`），严禁将 C2 过门写成「C1 已闭合」或「体检全通过」。
2. **可达 ≠ 安全可执行 / 程序能跑**：
   - `rgx reach` 与 RG `CHECK_EPOS` **均不检查本体自碰撞与障碍物碰撞**（`docs/reach.md:63-72`）；G2.2 完整工程语义中，碰撞仍须独立由 `rgx selfcheck` / `rgx plan --obstacle`（G2.1）保障；
   - 本协议验证的是**点位可达性结论一致**，不改变 F90③ 约束（ASCII `.LS` 装载器注册程序 `RUN` 即 `ABORTED`，`docs/requirements.md:200-201`）。
3. **快照式纪律（四元组绑定，无永久保证）**：
   - 任何一次 C2 对拍产出（含 `agreement_random_pct`、`mismatches[]` 与 `gate_g22_pass`）仅对以下**固定四元组**成立：
     1. **RG 控制器版本**（如 `ROBOGUIDE V9.40179`）；
     2. **工位、机型与参数快照**（如 `M4_R558_TEST` / `R558` + 对应的 `$MRR_GRP[1]` 限位与 `uframe`/`utool`）；
     3. **`rgx` 构建提交与模型状态**（`rgx_commit` + `calibrated` + `limits_source`）；
     4. **冻结的点集文件**（`dataset_id` + `points_sha256`）。
   - 以上四项**任一发生变化**（升级 RG、换机型/工位、修改 `rgx-kin` FK/IK/限位代码、更换或增删点集），旧结果立即降级为历史基线，必须重跑并更新快照日期与分母，**禁止外推为跨版本、跨机型或永久一致保证**（与 `docs/requirements.md:214` 99/99 矩阵快照纪律同源）。

---

## 5. 对拍报告 Schema（JSON + 汇总表模板）

### 5.1 机器可读 JSON Schema（`rgx-c2-reach-report/v0.1`）

每次对拍落盘一份 JSON（如 `D:\roboguide-rust-data\c2-reach\reports\<report_id>.json`），供自动回归、CI 归档与后续工具消费：

```json
{
  "schema_version": "rgx-c2-reach-report/v0.1",
  "report_id": "c2_r558_20261208_run01",
  "captured_at": "2026-12-08T23:30:00+08:00",
  "snapshot": {
    "rg_version": "V9.40179",
    "workcell": "M4_R558_TEST",
    "robot_model": "R558",
    "rgx_commit": "b19468c",
    "rgx_calibrated": false,
    "limits_applied": true,
    "limits_source": "M4_R558_TEST:$MRR_GRP[1]",
    "couplings_applied": false,
    "uframe": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    "utool": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    "rg_config_mode": "any_standard_config"
  },
  "dataset": {
    "dataset_id": "c2_r558_20261208_s42",
    "seed": 20261208,
    "prng": "splitmix64",
    "points_sha256": "<sha256>",
    "counts": { "random": 100, "grid": 24, "boundary": 20, "extreme": 12, "total": 156 }
  },
  "rg_probe": {
    "method": "karel_check_epos",
    "manual_ref": "KAREL Reference Manual Ver.6.31 (MARAIKLRF06031E REV A) §A.3.7, p. A-50",
    "karel_programs": ["RGPCHK4"],
    "karel_enb_during_run": 1,
    "rmt_master_restored": 2
  },
  "summary": {
    "total": 156,
    "comparable": 156,
    "excluded": 0,
    "random_comparable": 100,
    "random_agree": 99,
    "agreement_random_pct": 99.0,
    "agreement_all_pct": 97.44,
    "conservative_all_pct": 97.44,
    "extreme_tn_recall_pct": 100.0,
    "confusion_all": { "tp": 92, "tn": 60, "fp": 3, "fn": 1 },
    "confusion_random": { "tp": 64, "tn": 35, "fp": 1, "fn": 0 },
    "by_bucket": {
      "random":   { "total": 100, "comparable": 100, "agree": 99, "tp": 64, "tn": 35, "fp": 1, "fn": 0, "agreement_pct": 99.0 },
      "grid":     { "total": 24,  "comparable": 24,  "agree": 24, "tp": 18, "tn": 6,  "fp": 0, "fn": 0, "agreement_pct": 100.0 },
      "boundary": { "total": 20,  "comparable": 20,  "agree": 17, "tp": 10, "tn": 7,  "fp": 2, "fn": 1, "agreement_pct": 85.0 },
      "extreme":  { "total": 12,  "comparable": 12,  "agree": 12, "tp": 0,  "tn": 12, "fp": 0, "fn": 0, "agreement_pct": 100.0 }
    },
    "mismatch_breakdown": {
      "sample_side": 0,
      "model_side": 2,
      "boundary_tolerance": 2,
      "rg_side_anomaly": 0
    },
    "gate_g22_pass": true,
    "gate_fail_reasons": []
  },
  "points": [
    {
      "id": "R001",
      "bucket": "random",
      "pose": { "x": 1420.5, "y": -310.2, "z": 980.0, "w": 175.0, "p": -12.5, "r": 40.0 },
      "rg": {
        "reachable": true,
        "status": 0,
        "matched_config": "N U T, 0, 0, 0"
      },
      "rgx": {
        "reachable": true,
        "verdict": "OK",
        "joints_deg": [-12.31, 21.45, -18.02, 4.10, -72.88, 165.20],
        "best_pos_mm": 0.0,
        "best_ori_deg": 0.0
      },
      "match": "AGREE",
      "tri_state": "HIT"
    }
  ],
  "mismatches": [
    {
      "id": "B014",
      "bucket": "boundary",
      "type": "FP",
      "rg_status": 15017,
      "rgx_verdict": "OK",
      "rgx_joints_deg": [0.0, 62.0, 12.0, 0.0, -45.0, 0.0],
      "category": "model_side",
      "evidence": "单轴全在 $MRR_GRP[1] 内，但 J2+J3=74.0° 越过耦合包络；rgx reach 尚未接入 CouplingLimit",
      "disposition": "待补 CouplingLimit 进 IkOptions 后重跑复核"
    }
  ]
}
```

`points[i].match` 严格取四值之一：`"AGREE"` | `"FP"` | `"FN"` | `"EXCLUDED"`。

**新增 `points[i].tri_state`（三态视图，§3.0.1）**，与 `match` 一一对应、不得矛盾：

| `match` | `tri_state` | 附加字段 |
|---|---|---|
| `"AGREE"` | `"HIT"` | — |
| `"FP"` / `"FN"` | `"MISS"` | `mismatches[]` 里同 ID 的 `category` 必填 |
| `"EXCLUDED"` | `"NO_INFO"` | **`excluded_reason` 必填**（枚举见 §3.0.2 铁律 2） |

⇒ 机器侧**先读 `tri_state`**（信息量口径），再读 `match`（混淆矩阵口径）；
`tri_state == "NO_INFO"` 的点**不进**主一致率分母（§3.1 分子/分母定义）。

### 5.2 人类审阅 / PR 归档汇总表模板

每次正式对拍完成后，除落盘 JSON 外，在 handoff 或 PR 正文附以下两张摘要表：

```markdown
#### C2 可达性对拍快照（<report_id>）
- 快照四元组：RG `<rg_version>` × 工位 `<workcell>`（`<robot_model>`）× rgx `<rgx_commit>`（`calibrated=<bool>`、`limits_applied=<bool>`）× 点集 `<dataset_id>`（`seed=<seed>`、`sha256=<前12位>`）
- 口径：`uframe=[0..0]` / `utool=[0..0]` / `rg_config_mode=<mode>` / 排除点 `excluded=<n>`
- 结论：**`gate_g22_pass = <PASS|FAIL>`**（`random` 一致率 `<pct>%` = `<agree>/<comparable>`；全批 `<pct>%`；保守全分母 `<pct>%`；`extreme` 真阴性召回 `<pct>%`）

| 桶 | 总数 | 可比 | 一致 | TP | TN | FP | FN | 一致率 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `random`（G2.2 主门） | 100 | 100 | — | — | — | — | — | —% |
| `grid` | 24 | 24 | — | — | — | — | — | —% |
| `boundary` | 20 | 20 | — | — | — | — | — | —% |
| `extreme`（负对照） | 12 | 12 | — | 0 | — | — | 0 | —% |
| **合计** | **156** | **156** | — | — | — | — | — | —% |

| 归因桶 | 条数 | 代表点 ID 与量化证据 | 处置 |
|---|---:|---|---|
| `sample_side` | 0 | — | — |
| `model_side` | 0 | — | — |
| `boundary_tolerance` | 0 | — | — |
| `rg_side_anomaly` | 0 | — | — |
```

---

## 6. 启动首次 ≥100 点正式对拍前的前置清单（**v1.0 已核销**）

| # | 前置 | 状态（2026-12-14 核对） | 证据 / 剩余动作 |
|---|---|---|---|
| 1 | `rgx reach --limits-file --json` 的 **stdout 污染** | ✅ **已修** | `crates/rgx-cli/src/reach.rs:166-171`：`--json` 时 `limits: ...` 走 `stderr`，非 `--json` 才走 `stdout` ⇒ stdout 是合法纯 JSON。**无需再动** |
| 2 | `rgx reach --json` 逐点的**显式 `verdict` 字段** | ✅ **已修** | `crates/rgx-cli/src/reach.rs:189-213`：输出 `"verdict": "reachable" \| "outside_limits" \| "unreachable" \| "fk_error"`（⚠ **不是**草案写的 `"OK"/"LIMIT"/"FAIL"/"ERR"`，见 §2.1）。**无需再动** |
| 3 | 目标工位 `$MRR_GRP[1].$LOWERLIMS/$UPPERLIMS` → `limits.json` | ⏸ **待控制器** | 需在目标工位上读 `$MRR_GRP[1]`（`docs/rg-check-probe-plan.md` §P1-A）⇒ **控制器恢复后第一件事**；J2/J3 耦合限位接入 `IkOptions` 可作为首轮暴露 `FP` 后的定向改进项，不阻塞首轮建基线 |
| 4 | **采集脚本实现 §3.0 的三态映射** | ✅ **已落地**（2026-12-14） | `rgx c2 report`（`crates/rgx-cli/src/c2_report.rs`）：逐点 `match` + `tri_state` + `excluded_reason`（枚举 6 值，**无理由即拒**）、§3.2 四类归因（**无兜底**，`boundary_tolerance` 过三条硬数值门）、§3.1 三式一致率 + 过门五条、§1.4C/D 覆盖自检。单测 7 条 + 端到端 4 条 |
| 5 | **点集生成器**（§1.1–§1.4 的规则可执行） | ✅ **已落地**（2026-12-14） | `rgx reach dataset`（`crates/rgx-cli/src/reach_dataset.rs`）：四桶下限、1.35× 包络、SplitMix64 + `seed`、3 位小数、`points_sha256`（仓内自带 SHA-256，**零新依赖**）、§1.4 七族 J 组合 + 四族姿态 + `--counts` 不足即拒。单测 6 条 + 端到端 4 条 |
| 6 | 在目标工位上按本协议跑一轮（≥100 随机点 + 另三桶） | ⏸ **待控制器** | 前置 3（读 `$MRR_GRP[1]`）恢复后第一件事；随后 `rgx reach` / KAREL 探针 / `rgx c2 report` 三步 |

### 6.1 三步执行手册（工具已就位，2026-12-14）

```bash
# ① 点集：按 §1.1–§1.4 生成（冻结哈希写进文件；同 seed ⇒ 同点集）
rgx reach dataset --out D:/roboguide-rust-data/c2-reach/datasets/c2_<model>_s20261208.json \
  --model <label|.def> --limits <limits.json> --seed 20261208 \
  [--counts 100,27,20,12] [--anchor-tcp 1600,0,1200] [--max-reach-mm 2500]

# ② 两侧跑（rgx 侧 / RG 侧 KAREL 探针）——rgx 侧逐点 verdict 四态
rgx reach --poses '<从点集导出>' --model <label|.def> --limits-file <limits.json> --json
# 若直接对 .ls 程序跑可达（程序含非零 UF/UT 时必须给与控制器同源的帧表）：
rgx reach <program.ls> --model <label|.def> --limits-file <limits.json> --frames <frames.va|json> --json

# ③ 归集：三态 + 归因 + 一致率 + 过门（不一致点必须先在 attributions 里归因）
rgx c2 report --rgx <rgx-out.json> --rg <rg-out.json> \
  --attrib <attributions.json> [--limits <limits.json>] --out <report.json>
```

- 退出码：`0` = 过门；`1` = 未过门（看 `gate_fail_reasons`）；`3` = 输入/用法错误。
- **归因没有兜底**：`category` 只认 `sample_side` / `model_side` / `boundary_tolerance` / `rg_side_anomaly`；
  写别的名字直接 `INVALID`（退出码 3）。
- **`boundary_tolerance` 要过硬数值门**：`best_pos_mm < 2.0` 且 `best_ori_deg < 0.5`、
  或 `|J5| < 1.0°`、或某轴距限位 `< 0.5°` —— 三条至少一条，否则拒收该归因。

> **口径纪律**：本协议 v1.0 冻结的是**规则**（怎么采样、怎么比、怎么算、怎么归因）；
> **数据**（点集、两侧读数、报告）必须等控制器恢复后现场产生 ——
> **禁止**用历史值、模型自证值或手工编的值冒充一次对拍。
