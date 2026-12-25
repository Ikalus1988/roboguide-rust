# Runbook：批量对拍（Slot 1 判定组 → Slot 2 主体）

> **给谁**：控制器解封后的采集执行人（hp-30 线）。
> **目的**：一次跑完，把 G3.1 的两条子判据（① 1000 点独立对拍 ② 选解一致率）需要的**证据**补齐。
> **为什么是这个顺序**：控制器时段稀缺（每姿 3~10s）⇒ 先跑**判决性**的点（94 姿 ≈ 4~15 分钟），
> 它们一次就能回答「判据能不能立住」；再跑 1000 点主体（分批）。
> 背景与口径见 [kin-model.md](kin-model.md) §3.6、[handoff-2026-11-28.md](handoff-2026-11-28.md) §十四–§十六。

---

## 0. 前置（5 分钟，别跳）

```bash
# ① 工具在位（生成器已在 Rust 里，无 Python ↔ Rust 交叉核对的需要 —— 只有一份实现）
rgx gen poses --out /tmp/probe --groups semantic --count 0 --dry-run \
#    期望：打印「生成 8 个独立点（分组：semantic=8）」与时段估算，不写文件

# ② 约定文件用「脚本产出的」那份（**不要手改**）
rgx kin cfit \
    --in  D:/roboguide-rust-data/kin_calib/kin_calib_51poses.jsonl \
    --model D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --out  D:/roboguide-rust-data/kin_calib/config_convention.json --allow-partial
#    期望：front = {J5 > 0, deadband ±0.05°} / up = {elbow_angle_deg > 0} / top = null / calibrated=false
```

⚠ **③ 关节限位必须对手册核一眼**（本仓没有手册限位，生成器只按保守幅值采样）：
生成器会打印各轴最大幅值（当前默认：j1≤170°、j2≤150°、j3≤160°、j4≤170°、j5≤120°、j6≤180°）。
若手册给的限位更紧，喂一份限位 JSON 重新生成（越界的点会被夹住并单独点名）：

```bash
rgx gen poses ... --limits D:/roboguide-rust-data/kin_calib/joint_limits.json
# 格式：{"j1": [-180, 180], "j2": [-90, 155], ...}
```

⚠ **④ J2/J3 耦合包络必须进 `--limits`，否则批采命中率恒上不去**（2026-12-01 G13X 实测反哺）：
MOTN-017 `(G:1, A:2,3)` 是耦合限位——J2、J3 各自在轴限位内，组合仍会被拒。
196 点实测（156 到位 / 40 拒）被 **`J2+J3 ∈ [-62, +66]` 零误差全分隔**；
生成期取到位区内收 0.8° 的 **[-61, +65]**（真边界 ∈ (-68.0,-61.8)/(65.8,67.8)，未定界先不采）。
G13X 用 `g13x_limits.json`（已含 `couplings`）即可；换机型要重测，**不许照抄**：

```bash
rgx gen poses ... --limits D:/roboguide-rust-data/kin_calib/g13x_limits.json
# 新增段："couplings": [{"coeffs": {"j2": 1.0, "j3": 1.0}, "min": -61.0, "max": 65.0, "source": "…"}]
# 报告行会打印「耦合包络外被丢弃：N」——N>0 说明过滤在工作，别「优化」掉
```

⚠ **⑤ U/D 判别区在 G13X 上不可采**：`ud` 组设计域是 `J2+J3 ≥ 90`（肘角符号规则与阈值规则
打架的区域），整区落在耦合窗外 ⇒ 本机采不到。U/D 判别实验要另选**窗内**的分歧点
（详见 `g13x_j2j3_envelope_20261201.json` 的 side_effects）。

---

## 1. Slot 1：判定组（94 姿 ≈ 4~15 分钟）— 先跑这个

```bash
rgx gen poses --out D:/roboguide-rust-data/kin_calib/bulk_slot1 --count 1000 \
    --model D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --fit-set D:/roboguide-rust-data/kin_calib/kin_calib_51poses.jsonl \
    --groups semantic,boundary,ud,tb,j1combo

python scripts/kin_calib_sample.py \
    --poses D:/roboguide-rust-data/kin_calib/bulk_slot1/index.jsonl \
    --out   D:/roboguide-rust-data/kin_calib/bulk_slot1.jsonl \
    --gen --compile --run

rgx kin selrate --samples D:/roboguide-rust-data/kin_calib/bulk_slot1.jsonl \
    --equiv D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --convention D:/roboguide-rust-data/kin_calib/config_convention.json --model-only --json
```

**Slot 1 的 94 姿分别回答什么**

| 组 | 点数 | 回答什么 | 判读 |
|---|---|---|---|
| `semantic` | 8 | **cfg 三个字母到底是什么语义** | 填 `bulk_slot1/semantic_sheet.md`：操作员看机器人写「工具朝上/朝下/朝前…」+ 抄回读的 cfg 串 ⇒ 与模型预测对不上就圈出来 |
| `boundary` | 40 | **U/D 规则在判别边界上还站不站得住** | 这些点的有效肘角 \|·\| ≤ 3° ⇒ 是判决性样本 ⇒ 模型的 FK 残差必须仍 ≤0.05mm/0.01° |
| `ud` | 8 | 旧阈值规则与几何规则**分歧区**（负肘角但 J2+J3≥90） | 用来分辨两个规则谁对 |
| `tb` | 24 | **T/B 到底跟 J3 还是 J6 有关**（腕部姿态各异 ⇒ 一次分辨） | 若这 24 点的 cfg 第三位随腕部姿态变 ⇒ T/B 与腕部有关；不变 ⇒ 与 J3 有关 |
| `j1combo` | 16 | **J1 的符号**（模型唯一靠先验的地方） | 组合姿里 J1 的符号由别的轴的运动方向决定 ⇒ 独立验证 |

**Slot 1 出数后请交回**（贴 issue #2 或回给软件轴）：

1. `semantic_sheet.md` 填完的那张表（观察 + cfg 串）；
2. `rgx kin selrate … --model-only --json` 的 **`model_ok` / `model_ori_ok` / `model_known`** 三个数；
3. 回读文件里 **没到位（`arrived=false`）的 id 列表**（⇒ 限位或路径问题，Slot 2 要避开）。

---

## 2. Slot 2：主体（1000+ 姿，分批）

```bash
rgx gen poses --out D:/roboguide-rust-data/kin_calib/bulk_slot2 --count 1000 \
    --model D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --fit-set D:/roboguide-rust-data/kin_calib/kin_calib_51poses.jsonl \
    --groups axis,pair,bulk

# 时段不够就分批：--max N 只跑前 N 个（姿态表已按优先级排好，判定组在前）
python scripts/kin_calib_sample.py \
    --poses D:/roboguide-rust-data/kin_calib/bulk_slot2/index.jsonl \
    --out   D:/roboguide-rust-data/kin_calib/bulk_slot2.jsonl \
    --max 400 --gen --compile --run
```

比对（**只算 FK 精度、不跑 IK**：1166 姿约 1 秒）：

```bash
rgx kin selrate --samples D:/roboguide-rust-data/kin_calib/bulk_slot2.jsonl \
    --equiv D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --convention D:/roboguide-rust-data/kin_calib/config_convention.json --model-only --json
```

**G3.1 ① 的判据**：位置过门 = 100%（≤0.05mm）、姿态过门 = 100%（≤0.01°）⇒ 退出码 0。
**这些点与拟合集零重叠** ⇒ 这一趟才是「泛化证据」，不是自证。

---

## 2·五、采集前必须做的两件事（2026-11-29 实测；不做 ⇒ 运动被静默拒绝）

1. **关掉 TP 客户端**：ROBOGUIDE 主窗口里那个**内嵌 IE 面板**（子窗口类名
   `Internet Explorer_Server`）就是 TP 网页客户端 ⇒ 它**持有控制权** ⇒ 外部程序运动被拒
   （logfile/程序回执：`MCTL-001 TP is enabled`）。⇒ 关掉它（`WM_CLOSE`）再采。
   *判据*：采第一站时若机器人**纹丝不动且无报警**，先查这条。
2. **别删控制器镜像**：镜像（`Robot_1/cmosimg.bin` / `fromimg.bin`）带**机器人专属的伺服/运动
   配置**；删掉让 FRVRC 从媒体基镜像重建 ⇒ 得到**通用控制器** ⇒ logfile 刷
   `cannot find $MOR_GRP[1].$SVOFF` ⇒ **运动被静默拒绝**（程序 ABORT 在 MOVE 那行、无报警），
   **比原来更糟**。⇒ 要恢复就恢复**原镜像**。

★ **GUI 崩 ≠ 不能采**：ROBOGUIDE 的冷启动可能崩在
`Invalid variable name.`（控制器缺 `$UTOOL`/`$UFRAME` 用户坐标系 ⇒ Jog 监视器读不到），
但**控制器是独立进程**（`frvirtual.exe`）⇒ COM + ktrans + UD1 依然全通 ⇒ **照常能采**。
⇒ **判断「能不能采」只看控制器，别看 GUI。**

### 2·六、开工位只能用 GUI（命令行不可行）

`/WC:` 的路径**含空格**时，`ROBOGUIDE.exe` 会**吞掉引号** ⇒ 报「输入了不正确的指令行」。
⇒ 无参启动 ROBOGUIDE → 「最近使用的工作单元」卡片**双击**打开。

---

## 3. 出故障怎么办

| 现象 | 处理 |
|---|---|
| `FAIL ktrans not found` | ktrans 在 `D:\program\roboguide\WinOLPC\bin\ktrans.exe`（脚本里的常量 `KTRANS`）⇒ 路径变了就改它 |
| 控制器连不上 / 反复掉线 | **网络 PAL 层终障**（handoff §十三）⇒ 走那边的三选一条件，本 runbook 不重复 |
| 某些姿态 `arrived=false` | 多半是**超限位或路径不可达** ⇒ 记下 id，从 `index.jsonl` 里去掉它们再续跑（回读是**一姿一写**的，中断不丢已采） |
| 中途控制器死了 | 重新跑同一条命令即可：已采到的会被合并保留（`arrived=true` 的记录优先） |
| `rgx` 报 `INVALID ...config_convention.json` | 约定文件没按 §0.② 生成 ⇒ 重跑那条命令 |
| 机器人**纹丝不动、无报警**、程序 `ABORTED @ Line 22`（MOVE 那行） | ①TP 客户端还连着（`MCTL-001 TP is enabled`）⇒ 关 IE 面板；②起点姿态走不通（伸展/折叠）⇒ 先回零位；③控制器是**通用镜像**（logfile 刷 `cannot find $SVOFF`）⇒ 恢复原镜像 |
| `Program does not exist` | 用**注册名**（程序内部名）而不是 `.pc` 文件名去 Run（两者不同！） |
| `ktrans` 报 `Character found is unexpected. Character: _` | KTRANS 拒**首字符非法**（如 `_prog`）；**中间下划线合法**（V9.40 `PROGRAM my_prog` exit 0，#276）；旧记录「报 `Id expected.` / 不允许下划线」**已证伪** | 首字符用 ASCII 字母，其余字母/数字/下划线（长度 ≤36，默认宽）；旧团队约定 ≤12 与带序号为 `--strict-name` opt-in |
| `COPY UD1:...` 报 `File not found` | UD1 缺件 ⇒ 先 `--stage-ud1` 把 `.pc` 拷进工位 `Robot_1/UD1` |
| `File not found` / 跑的是别的程序 | 同名 `COPY OVERWRITE` 不一定替换 ⇒ **每站用唯一程序名**（生成器已发 `prog`/`kl` 字段） |
| 旧程序没被替换 | KCL 删程序要用 **`DELETE FILE MD:<x>.pc`**（不是 `DELETE MD:<x>.pc`） |

---

## 4. 别做的事

- **不要手改约定文件**（`config_convention.json`）：它现在是脚本产物 ⇒ 手改会与脚本不一致 ⇒ 各线各写各的。
- **不要用拟合集自证**：51 姿全部参与过拟合 ⇒ 它的 51/51 是**样本内**数字；G3.1 ① 只认独立点。
- **不要覆盖既有数据集**：批量回读一律用 `--out <新文件>`。
- **不要在旧数据上「凑」**：回读没到位的姿态就是没到位，记下来即可（限位/可达性问题另有结论）。

---

## 5. 2026-11-30 本机 330L 实测补充（**先读这节再上控制器**）

> 本节是**本机**（M-900iB/330L 虚拟机器人，工位 `RGX330L_HT01`）实测出来的
> ⇒ 口径通用的是**做法**，数值（限位）是那台机器自己的。

### 5.1 采集命令（现在的正确姿势）

```bash
# 采集（可中断、可续跑；已到位的点会被跳过）
python scripts/kin_calib_sample.py \
    --poses <dir>/index.jsonl --out <D>/bulk.jsonl \
    --skip-existing --gen --compile --run --expect-model "M-900iB/330L"

# 限位探针（**每站先回零位并确认** ⇒ 起点确定 ⇒ 失败才能正确归因）
python scripts/kin_calib_sample.py \
    --poses <probe dir>/index.jsonl --out <D>/probe.jsonl \
    --home-each --gen --compile --run --expect-model "M-900iB/330L"

# 判据（**只要到位行** ⇒ 分母不被灌水）
# ⚠ 2026-12-01：这条用的是**等效模型**（已被 def 链取代），跑出非 0 是预期。
#    当前 G3.1① 判据是：
bash scripts/selrate_local330l_def.sh <D>/bulk.jsonl
```

⚠ `--require-arrived` 不是可选项：不过滤的话，`arrived=false` 的行（记录的是**起点**位姿）
会进分母 ⇒ **FK 在起点位姿上白送过门** ⇒ 门禁名不副实。

### 5.2 单站成本（修完 6 个 bug 之后）

| 环节 | 耗时 | 说明 |
|---|---|---|
| 等机器人静止 | ~1.2s | **不能用「PRGSTATE 里没有活跃任务」当判据**（见 5.4） |
| 发射程序（COM 连接 + COPY + 等 3s + Run） | ~5.5s | 固定开销 ⇒ 想再快就**把多个 MOVE 写进一个程序**（下一棒） |
| 到位回读窗口 | ~1.2s | 运动本身 ~1.5s |
| **合计** | **8.1~8.6s/站** | ⇒ 1000 点约 **2.4 小时**（原来 30~60s/站 ⇒ 8~17 小时） |

### 5.3 可达域：**必须用本机实测值**

生成器的几何判据（`reach_ok`，有效肘角 ∈ [3,129]）是从**另一台机器**的经验搬来的 ⇒ **在本机判错**
⇒ 控制器直接拒运动（`MOTN-017 Limit error`）⇒ 白等。
⇒ **先做限位探针**，再按实测限位采样（本机实测见 handoff §二十三 §5）。

### 5.4 五个「看着像控制器坏了」的真相（本机实测）

| 现象 | 真相 | 处置 |
|---|---|---|
| 程序跑完一直 `PAUSED @ 23`（MOVE 那行） | **正常**：虚拟控制器上每个程序都停在 PAUSED、不 END | 按**注册名** `ABORT` 释放运动组；**不要**拿「没有活跃任务」当静止判据 |
| `MCTL-001 TP is enabled` ⇒ 整批远程运动被拒 | 控制器进了 TP 使能态 | **关 IE 面板、杀 ROBOGUIDE GUI 都清不掉** ⇒ 只能 `python tools/restart_workcell.py <工位> --relaunch`（≈3 分钟）⇒ 脚本会**自动停批**（不空烧几小时）⇒ 重启后 `--skip-existing` 续跑 |
| `Program does not exist`（机器人纹丝不动） | `.KL` 的 `PROGRAM` 行写了**文件名** ⇒ 注册名对不上（**ktrans 仍 rc=0**）；#276 订正：根因是注册名/调用名不一致，不是下划线非法 | `PROGRAM` 行用 `prog`（清单唯一注册名；≤12 与带序号为团队约定） |
| `MOTN-017 Limit error (G:1, A:2,3)` | **J2/J3 关联限位**（不是两根轴各自的软限位）⇒ 「J3 单独能到多少」**依赖起点** | 探针必须每站先回零位并确认；生成时按实测限位采样 |
| `INTP-313 Motion statement failed` + `MCTL-001` | 两个采集进程抢运动组 | 单实例锁（`kin_calib.lock`）已加；**别手工再开一个采集进程** |

### 5.5 ⚠ 模型侧的一条硬教训（2026-11-30 抓到）

批量对拍第一次跑就抓到**等效模型腕部链**的真 bug：位置链绕**固定**的 `(0,1,0)` 转 J5，
而真机的腕俯仰轴**长在前臂上** ⇒ **J4≠0 ∧ J5≠0** 的姿态位置错到 **88mm~500mm**
（**姿态仍然完全对** ⇒ 极隐蔽）。
⇒ **拟合集过门 ≠ 模型对**：拟合集 27/27、跨实例 8/8 都过门，仍然漏掉这个 bug
⇒ **只有大批量独立点 + 覆盖到复合姿态**才抓得到。
⇒ 采集点的分布要**故意覆盖复合姿态**（单轴姿态永远测不出这一类）。

### 5.6 ⭐ **模型侧：先用厂商 def 链，别急着用等效模型**（2026-11-30 实测）

批量对拍要判的是「**模型能不能复现这台机器**」⇒ 模型本身选错 ⇒ 门禁永远不闭合。
⇒ **先看 def 链**（`C:\ProgramData\FANUC\ROBOGUIDE\Robot Library\<机型>-3d.def`，**本机就有**）。

⚠ def 链要算对，缺两件事（**已在 `crates/rgx-kin` 实现**）：

| 缺什么 | 事实 | 后果（不实现时） |
|---|---|---|
| **平行连杆（四杆）耦合** | M-900iB 系列的 **J2 是平行四边形** ⇒ J2 转 θ 时平台**平移**（曲柄弧）而不是旋转。def 里 `Axis3` 带 `<ParallelLink JointAxisIndex="1"/>`，曲柄长在 `WorkEnvelope/LowerArmOffset`（=1050mm） | def 链在 **J2 族错 2.8m** |
| **基座偏置** | def 原点 = 底座安装面；**控制器基座系把 J1 轴放在原点** ⇒ 差 `(0,0,850)` | 整体差 850mm |

⚠ **姿态比较必须走原始阵**：`Pose::from_mat4` 在**万向锁（P=±90°）**时强制 `R=0`
⇒ `Mat4 → Pose → Mat4` 往返失真 ⇒ 位置 1e-4mm 的行会报 **29°~91°** 的假姿态残差
⇒ 用 `pose::rotation_angle_deg_mat` + `KinModel::tcp_mat`。

⇒ **本机 330L 的实测**：def 链 + 上面两件事 ⇒ 940 个独立点**位置残差中位 0.00007mm**
⇒ **零拟合参数**就过门；等效模型在同样的点上只有 ~86% 过门。
⚠ **但这是逐机器的**：280L 的 def 链仍差 **65mm**（是 CAD）⇒ 280L 继续用等效模型。

### 5.7 可达域（含 **J2/J3 关联限位**）

单轴限位不够：**J2 与 J3 同时为负**会撞肘部干涉（`MOTN-017 Limit error (G:1, A:2,3)`）。
本机实测（1045 点：991 到位 + 54 限位）画出来的边界：

```
J2 ∈ [-62, +62]（实测 ±67）、J3 ∈ [-60, +30]（实测 -65/+30）
**J2 + J3 ≥ -60**（负负象限）      ← 关联限位，单轴限位表里没有
J2 + J3 ≤ +75（正侧边界）
```

⇒ 采样时按这个域取（留 3° 余量），否则 ~5% 的点会白等（每个 ~22s：回零位 + 一次失败尝试）。
⇒ 采集端已支持：**续跑时自动跳过「限位到不了」的点**（数据集里记着 `MOTN-017`）。

### 5.8 采集端的两个「时间黑洞」（都修过了）

| 症状 | 真相 | 现在 |
|---|---|---|
| 每站白等 2×15s | **回零位的容差 0.005° 太严**：这台机器的**零位本身就有 ~0.005° 偏移** ⇒ 永远判不到「已回零」 | 容差放宽到 **0.05°**（回零位是「到已知起点」，不是「精确到 0」） |
| 位置残差偶发 0.05~0.12mm | 一次 `readback()` 里**关节先读、笛卡尔后读** ⇒ 机器人微动时两者不一致（0.003° × 2100mm 半径 = 0.11mm） | 到位后**等静止**（两帧关节差 ≤2e-4°）再取最终读数 |
