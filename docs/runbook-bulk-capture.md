# Runbook：批量对拍（Slot 1 判定组 → Slot 2 主体）

> **给谁**：控制器解封后的采集执行人（hp-30 线）。
> **目的**：一次跑完，把 G3.1 的两条子判据（① 1000 点独立对拍 ② 选解一致率）需要的**证据**补齐。
> **为什么是这个顺序**：控制器时段稀缺（每姿 3~10s）⇒ 先跑**判决性**的点（94 姿 ≈ 4~15 分钟），
> 它们一次就能回答「判据能不能立住」；再跑 1000 点主体（分批）。
> 背景与口径见 [kin-model.md](kin-model.md) §3.6、[handoff-2026-11-28.md](handoff-2026-11-28.md) §十四–§十六。

---

## 0. 前置（5 分钟，别跳）

```bash
# ① 工具在位
python scripts/gen_bulk_poses.py --self-test \
    --rgx-bin <rgx 可执行> --model D:/roboguide-rust-data/kin_calib/model_m900ib330l.json
#    期望：SELF-TEST OK（…；交叉核对 OK（Python ↔ Rust：肘角最大差 ~1e-14°、工具 Z 方向最大差 ~1e-16））

# ② 约定文件用「脚本产出的」那份（**不要手改**）
python scripts/config_fit.py \
    --in  D:/roboguide-rust-data/kin_calib/kin_calib_51poses.jsonl \
    --model D:/roboguide-rust-data/kin_calib/model_m900ib330l.json \
    --out  D:/roboguide-rust-data/kin_calib/config_convention.json --allow-partial
#    期望：front = {J5 > 0, deadband ±0.05°} / up = {elbow_angle_deg > 0} / top = null / calibrated=false
```

⚠ **③ 关节限位必须对手册核一眼**（本仓没有手册限位，生成器只按保守幅值采样）：
生成器会打印各轴最大幅值（当前默认：j1≤170°、j2≤150°、j3≤160°、j4≤170°、j5≤120°、j6≤180°）。
若手册给的限位更紧，喂一份限位 JSON 重新生成（越界的点会被夹住并单独点名）：

```bash
python scripts/gen_bulk_poses.py ... --limits D:/roboguide-rust-data/kin_calib/joint_limits.json
# 格式：{"j1": [-180, 180], "j2": [-90, 155], ...}
```

---

## 1. Slot 1：判定组（94 姿 ≈ 4~15 分钟）— 先跑这个

```bash
python scripts/gen_bulk_poses.py --out D:/roboguide-rust-data/kin_calib/bulk_slot1 --count 1000 \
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
python scripts/gen_bulk_poses.py --out D:/roboguide-rust-data/kin_calib/bulk_slot2 --count 1000 \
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
| `ktrans` 报 `Id expected.` | FANUC TP **程序名不允许下划线** ⇒ 用纯字母数字（≤12 字符） |
| `COPY UD1:...` 报 `File not found` | UD1 缺件 ⇒ 先 `--stage-ud1` 把 `.pc` 拷进工位 `Robot_1/UD1` |
| `File not found` / 跑的是别的程序 | 同名 `COPY OVERWRITE` 不一定替换 ⇒ **每站用唯一程序名**（生成器已发 `prog`/`kl` 字段） |
| 旧程序没被替换 | KCL 删程序要用 **`DELETE FILE MD:<x>.pc`**（不是 `DELETE MD:<x>.pc`） |

---

## 4. 别做的事

- **不要手改约定文件**（`config_convention.json`）：它现在是脚本产物 ⇒ 手改会与脚本不一致 ⇒ 各线各写各的。
- **不要用拟合集自证**：51 姿全部参与过拟合 ⇒ 它的 51/51 是**样本内**数字；G3.1 ① 只认独立点。
- **不要覆盖既有数据集**：批量回读一律用 `--out <新文件>`。
- **不要在旧数据上「凑」**：回读没到位的姿态就是没到位，记下来即可（限位/可达性问题另有结论）。
