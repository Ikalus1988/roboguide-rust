# rgx ⇄ roboguide-mcp 交接面（跨仓互通）

> 两边共用的**单一事实源在本文**（rgx 侧）。`roboguide-mcp` 侧对应
> `docs/collab-protocol.md` §六的会师回执区。
> 每次跨仓交付后按 §四 的模板补一行；结论带三要素（日期 + 证据级 + 改判道）。

## 一、边界（ADR-001，不是建议）

| 谁 | 管什么 |
|---|---|
| **roboguide-mcp** | 一切**在线**动作：让控制器/虚拟机器人真的动起来、编译 `.tp`、读 `$PR`/`$MNUFRAME`、采 Profiler/L10 遥测、KCL/COM 通道 |
| **rgx** | 一切**离线、确定性、毫秒级**动作：`.ls`/`.tp`/`.sv` 解析、FK/IK、碰撞、轨迹插补、差分对拍、节拍估算 |

⇒ 判据：**能不能在离线机上重跑**（ADR-005 也是按这条分类的）。

## 二、现在卡在边界上的三件事（rgx 侧已就绪，等 mcp 侧的能力）

### 1. `J PR[n]` 的取值 —— **真实产线程序的体检就卡在这**

- **症状**：`PICK_MP01F.LS`（M-900iB/280L，`FE001R01_MX11_PICK`）的 `/MN` 第 16 行是
  `J PR[10:PICK_MP01] 100% FINE`。位置寄存器的值在控制器（`$PR[10]`），`.ls` 里没有数字
  ⇒ 离线**永远**拿不到 ⇒ rgx 只能把它记成 `unresolved` 并如实说「结论只覆盖剩下 12 条」。
- **rgx 侧现状**（2026-11-30 已交付）：`rgx check/plan/selfcheck/kin traj/mcp sample_program`
  都会输出 `unresolved: [{line, raw, reason}]`，**不会**因为这一条就丢掉整份报告。
- **需要 mcp 侧给的**：一个能按工程号取回 `$PR[n]` 的**结构化**返回值（不是 KCL 原文）。
  现有 `read_var` 已经能读，缺的是「形如 `{"pr":10,"xyz":[...],"wpr":[...],"cfg":"N U T, 0, 0, 0"}`」
  这种**已解码**的形态。有了它，rgx 侧可以把 `PR[n]` 当普通 `P[n]` 一样算。
- **验收判据**：拿上面那个程序，`rgx check` 的 `unresolved` 从 1 条降到 0 条、
  且 `reach.ok` 覆盖 13 条（当前 12 条）。

### 2. 采集链的搬迁（ADR-005 的已知违例，**尚未迁**）

- `kin_calib_sample.py`（1743 行）是 G3.1①② 数据的唯一真源，**当前自己在 rgx 侧连 COM**
  （违反 ADR-001）。2026-12-01 已把全仓 **59 处 COM 调用点收口到 1 处**
  （`scripts/rgx_com.py`），但**能力仍在 rgx 侧**。
- **为什么没迁**：`roboguide-mcp` 现有工具面有 `get_position` / `run_program` / `read_var` /
  `read_cf`，但**没有**「批量摆姿 + 到位回读 + 续跑」这套编排；而 `kin_calib_sample.py` 内含
  G13X 实测出来的**六个坑**（静止后取值 / 回零位容差 / 限位跳过 / 续跑 / 机型身份读
  `$FEATURE` / cfg 带三段 turn），每条都对应一个真 bug 的修复 ⇒ 整文件迁移会把六个坑重踩。
- **需要 mcp 侧的状态**：这六个坑是否已被 mcp 侧某个工具覆盖（哪怕分散在几个工具里）。
  如果覆盖了，rgx 侧就只改 `rgx_com.connect()` 一个函数切过去。
- **验收判据**：`grep -c 'Dispatch("FRRobot' scripts/*.py` 从 1 变成 0。

### 3. `Production==.sv`/`$MNUFRAME`/`$MNUTOOL` 帧数据

- **症状**：`.ls` 里位置记录带 `UF:0, UT:1` 时，rgx 现在按**原始 XYZWPR** 采样，
  **未应用**用户/工具帧 ⇒ 输出里明确写 `N 个位置记录了非零 UF/UT ... 需要 $MNUFRAME/$MNUTOOL 数据`。
- **需要 mcp 侧给的**：一次导出 `$MNUFRAME[i]` / `$MNUTOOL[i]` 的矩阵（或让 rgx 能按
  「工位 → 帧表 JSON」直接读）。有了它这条 note 就能消掉、采样精度才真正对得上控制器。
- **验收判据**：`PICK_MP01F.LS` 的 `notes` 里不再出现 `未应用用户/工具帧`。

## 三、rgx 侧已经交付、mcp 侧可以直接用的东西

| 能力 | 入口 | 说明 |
|---|---|---|
| **`.ls` 体检（离线）** | `rgx check <prog.ls> --model <def>` | 可达性 + 限位 + 碰撞；`verdict` = `PASS`/`FAIL`/`INCOMPLETE`；`unresolved` 逐条列 |
| 轨迹采样 | `rgx plan` / `rgx kin traj` | CNT 默认 `reject`（不猜混合几何） |
| FK/IK | `rgx kin fk` / `rgx kin ik` | IK 不可达会带「最好残差」当证据 |
| 选解一致率 | `rgx kin selrate` | **门禁口径 = 等价类**（`rate_equiv` / `pass`），严格口径单列（`rate` / `pass_strict`） |
| **构型约定拟合** | `rgx kin cfit`（2026-12-01 新） | 原 `scripts/config_fit.py` 已下沉；产出的 JSON 就是 `ConfigConvention` |
| 多机型泛化门 | `scripts/def_coverage_gate.sh` | 156 个 `*-3d.def` 全扫；当前 **114 通过 / 0 未归类失败** |
| MCP 服务 | `rgx mcp`（stdio JSON-RPC） | 7 个工具；`sample_program` 现在也带 `unresolved` |
| **等效模型反解** | `rgx kin efit`（2026-12-01 新） | 原 `scripts/fit_equiv_model.py` 已下沉；**复用 `equiv::forward` 算残差**（此前拟合与门禁是两份几何） |
| **对拍姿态生成** | `rgx gen poses`（2026-12-01 新） | 原 `scripts/gen_bulk_poses.py` 已下沉；含实测采样域过滤（肘角 [3°,129°]、臂展包络） |
| **奇异面分类** | `rgx kin ik` 的失败输出 | 报 `wrist_pole_j5_zero/pi`、`elbow_extended/folded` + 处方（放开哪个 DOF） |
| **parry3d 可选后端** | `--features parry-backend` | 只补「分离时连续最小距离」；**TriMesh×TriMesh 拿不到穿透深度**（单列 `OverlappingNoDepth`） |

## 四、回执模板（每次跨仓交付后补一行）

```
- **[YYYY-MM-DD 会师]** ①收了：<对方提交/结论>；②代改：<我改了什么、为什么>；
  ③还欠：<我方未交付项>；④口径变更：<改判，带三要素>
```

## 五、回执记录

- **2026-12-01（rgx → mcp）**：①收了：`78bbfde`（BB 节点订正：`$UTOOL/$UFRAME` 变量组也建不出来）、
  `88a40e8`（互通面补「关 TP 客户端 / 别删镜像」两条硬前置）——**这两条与 rgx 侧 11-30/12-01
  的实测互相印证**，已作为采集纪律引用；
  ②代改：rgx 侧无改动；
  ③还欠：本文 §二 的三件事（`$PR[n]` 结构化读取 / 采集链双覆盖确认 / 帧表导出）；
  ④口径变更：无（rgx 侧 ADR-001/ADR-005 不变）。

  **证据级 E2**（rgx 侧实测可复现）：
  - `unresolved` 行为：`rgx check PICK_MP01F.LS --model M-900iB_280L-3d.def --assume-seconds 1`
    ⇒ `unresolved` 2 条（`PR[10]` + `P[6]` 不可达）；改点位后 1 条、`reach.ok=13`。
  - COM 收口：`grep -c 'Dispatch("FRRobot' scripts/*.py` ⇒ 只有 `scripts/rgx_com.py:1`。
  - 多机型：`bash scripts/def_coverage_gate.sh` ⇒ `PASS：114 个机型零位 FK 通过、0 个未归类失败`。

  **改判道**：若 mcp 侧证明 `read_var` 已能给出结构化 `$PR` 解析（含 cfg 串），
  本条 ③ 的第 1 项作废、以 mcp 侧实际返回格式为准。

- **2026-12-01（rgx → mcp，本会话收尾）**：
  ①收了：无新增（对方最新仍是 `b36a530`，即本文件对应的那笔）；
  ②代改：rgx 侧无改动；
  ③**还欠（未变）**：§二 的三件事一件没动 —— `$PR[n]` 结构化读取 / 采集链能力双覆盖确认 /
  `$MNUFRAME` 帧表导出。**rgx 侧已把能做的都做完了，剩下全卡在这三条上**；
  ④口径变更：无。

  **本会话 rgx 侧的净成果**（供 mcp 侧判断"值不值得接入"）：
  - G3.1① **1226/1226**（def 链零拟合参数）；G3.1② **独立留出 32/32**（8/8 切分稳定）
  - 多机型泛化：**117/156** 零位 FK 通过、0 未归类失败（`scripts/def_coverage_gate.sh` 可复跑）
  - 减债：Python 占比 29.3% → **21.8%**；仓内 COM 入口 59 → **1**（`scripts/rgx_com.py`）
  - 门禁：282 passed / 21 套件；`--features parry-backend` 再加 4 个测试

  **对 mcp 侧最有用的两条**：
  1. `rgx check <prog.ls> --model <def>` 能在**上机之前**报出哪些点不可达/超限
     —— 真程序 `PICK_MP01F.LS` 实测省掉一轮上机（13 条里有 1 条 `P[6]` 要求 3784mm，
     280L 极限只有 ~3300mm）。
  2. `rgx kin ik` 失败现在会**点名奇异面**（`wrist_pole_j5_zero` 等）+ 处方
     —— 采集时"姿态解不出来"不用再靠猜。

  **证据级 E2**（可复现）：
  - `RGX_BIN=... bash scripts/def_coverage_gate.sh` ⇒ `PASS：117 个机型零位 FK 通过、0 个未归类失败`
  - `RGX_BIN=... bash scripts/g31_2_holdout.sh` ⇒ `PASS：独立留出上等价类 100.0%（门 ≥95%）`
  - `rgx check .../PICK_MP01F.LS --model M-900iB_280L-3d.def --assume-seconds 1`
    ⇒ `unresolved` 含 `PR[10]`（等 mcp 补）与 `P[6]`（不可达）
