# ROBOGUIDE ASCII `.LS` 装载器的接受规则（真机实测）

> **这份文档是「与 RG 一致」判据的真源**：讲 ROBOGUIDE 的 ASCII `.LS` 装载器
> **到底收什么、拒什么**。每条规则都有本机实测证据，不是从文档抄的、也不是猜的。
>
> 判据代码：`crates/rgx-fmt/src/emit.rs::rg_compat_bytes()`（**唯一实现**）。
> 回归测试：`crates/rgx-cli/tests/rg_compat.rs`（离线可跑，不依赖 RG）。
>
> - 实测环境：本机 **ROBOGUIDE V9.40179**，工位 **`M4_R558_TEST`**（R558）。
> - 实测日期：**2026-12-08**。
> - 手段：FTP `STOR UD1:<prog>.LS` → KCL `COPY FILE UD1:<prog>.LS TO MD:<prog>.LS OVERWRITE`
>   → `SHOW PROG <prog>` 看是否注册；被拒时看工位 `Robot_1/logfile.txt` 的 ASBN 码。

---

## 0. 一句话结论

**rgx 生成的 `.ls`，只要不含圆弧（C），就能被本机 ROBOGUIDE 编译并注册。**
含圆弧的 `.ls` **装不进去**（装载器拒收），这是当前 `.ls` 通道的硬边界。

已实测通过的产物：

```
rgx emit ls moves.json --name RGXOK01 --joint-speed 100% --config "N U T, 0, 0, 0" \
    --out RGXOK01.LS --json
→ bytes=1327 positions=4 rg_loadable=true warn=[]

COPY FILE UD1:RGXOK01.LS TO MD:RGXOK01.LS OVERWRITE
→ Copied UD1:\RGXOK01.LS to MD:\RGXOK01.LS
SHOW PROG RGXOK01
→ registered | Lines: 2
```

---

## 1. 必须满足（不满足 ⇒ 装载器拒收）

| # | 规则 | 违反时的现象 | 证据 |
|---|------|--------------|------|
| 1 | **全文 CRLF**（一个裸 LF 都不许） | `Error occurred during load` | LF 版控制器直接拒 |
| 2 | **`/PROG` 名 == 文件名（去掉扩展名）** | `Error occurred during load` | 同一份字节内容，文件名 `RGXREF01.LS` ⇒ 注册；改名 `RGXM11.LS` ⇒ 拒收 |
| 3 | **`/ATTR` 头字段齐全**（见 §2） | `ASBN-009 on line N, column M` + `ASBN-092 Undefined instruction` + `ASBN-002` | 头字段只写 3 个 ⇒ 报在第 10 行；补全后错误行号后移到 `/MN` 里 |
| 4 | **关节位置块里每个 J 独占一行**（不许一行塞多个 J） | `ASBN-092 Undefined instruction` | 一行 `J1 = …, J2 = …` 被读成未定义指令 |
| 5 | **关节位置块不许带 `CONFIG`** | `ASBN-082 Syntax error in position data`（**注意：082 不专属本条**，笛卡尔块缺 `CONFIG` 也报它，见规则 7） | 工位真实程序 `REFTEST.LS`（关节块带 CONFIG）⇒ 拒收 |
| 6 | **圆弧 `C` 指令一律被拒** | `ASBN-009` + `ASBN-092` + `ASBN-002` | 在**实测能编译**的骨架 `T3A.LS` 上加圆弧 ⇒ 仍拒收（两种写法都试过） |
| 7 | **笛卡尔位置块必须带 `CONFIG`**（缺 ⇒ 拒收） | `ASBN-009 on line 53, column 9` + `ASBN-082 Syntax error in position data` + `ASBN-002` | **2026-12-08 第二轮实测**：把已注册程序 `RGXOK01` 的 `P[3]/P[4]` 里 `CONFIG : 'N U T, 0, 0, 0',` 删掉（其余字节不动，`R2NOCFG1.LS`）⇒ 拒收 |
| 8 | **位置块里必须有坐标**（空块 `P[n]{ GP1: };` ⇒ 拒） | `ASBN-009 on line 41, column 2` + `ASBN-082 Syntax error in position data`（报两遍） | **第三轮实测**：把已注册程序的 `P[2]` 挖空（`R3EMPTY1.LS`）⇒ 拒收 |
| 9 | **`END` 不许带参数**（只能写 `END ;`） | `ASBN-009 on line 27, column 12` + `ASBN-092 Undefined instruction` | **第三轮实测**：`END(0) ;`（`R3ENDA01.LS`）⇒ 拒收 |
| 10 | **`/POS` 段里不许出现 `!` 注释行** | `ASBN-009 on line 28, column 2` + `ASBN-082 Syntax error in position data` | **第三轮实测**：`/POS` 里放 `!comment`（`R3CMT01.LS`）⇒ 拒收；注：**空 `/POS` 段**（只有段头）实测**可以**装载（`R3NOPOS1.LS` 注册成功） |

> **`UT : 0`（`ASBN-022`）：历史记录，本轮未实测。** 2026-12-03 探针矩阵记录过 `UT : 0`
> 触发 `ASBN-022 Out of range`，但 **2026-12-08 第二轮没有复测**（本轮只测了 `Lines` 口径、
> 笛卡尔缺 `CONFIG`、三份标尺文件）。⇒ 代码里按它硬拒，但**文案不许写成「实测」**；
> 要做成 §1 的正式规则前，先在 `M4_R558_TEST` 投一份 `UT : 0` 的样本拿回执。

## 1.5 第三轮实测：拿**真实备份目录**逐份对拍（99 份，2026-12-08）

手段：把工位 `M4_R558_TEST/Robot_1/UD1` 里**全部 99 份 `.ls`** 逐份 `COPY` + `SHOW PROG`，
与 `rgx compat scan` 的离线判定逐份比对（脚本 `roboguide-mcp/private/scratch/r2_validate.py`）。

| 结果 | 份数 |
|---|---|
| 两边都说「可装载」（tp） | **50** |
| 两边都说「装不进」（tn） | **49** |
| **假接受**（rgx 说可装载、RG 拒收） | **0** |
| **假拒收**（rgx 说装不进、RG 接受） | **0** |

⇒ **99/99 一致**。其中第一轮跑出 3 处**假接受**，逐项做受控实验后定位成下面三条新规则（规则 8/9/10）。

## 2. `/ATTR` 头字段清单（实测被接受的形态）

```
/PROG  <NAME>
/ATTR
OWNER		= MNEDITOR;
COMMENT		= "<任意 ASCII>";
PROG_SIZE	= 0;
CREATE		= DATE 26-12-08  TIME 00:00:00;
MODIFIED	= DATE 26-12-08  TIME 00:00:00;
FILE_NAME	= ;            ← 实测被接受的形态里是**空的**
VERSION		= 0;
LINE_COUNT	= <运动行数>;
MEMORY_SIZE	= 0;
PROTECT		= READ_WRITE;
TCD:  STACK_SIZE	= 0,
      TASK_PRIORITY	= 50,
      TIME_SLICE	= 0,
      BUSY_LAMP_OFF	= 0,
      ABORT_REQUEST	= 0,
      PAUSE_REQUEST	= 0;
DEFAULT_GROUP	= 1,*,*,*,*;   ← 不能写 1,1,*,*,*（F99）
CONTROL_CODE	= 00000000 00000000;
```

## 3. 位置块形态

**关节块**（每个 J 独占一行，**不带 CONFIG**）：

```
P[1]{
   GP1:
	UF : 0, UT : 1,
	J1 =     -3.151 deg,
	J2 =     -3.369 deg,
	…
	J6 =     -1.753 deg
};
```

**笛卡尔块**（**带 CONFIG**）：

```
P[1]{
   GP1:
	UF : 3, UT : 3,		CONFIG : 'N U T, 0, 0, 0',
	X =  1273.189  mm,	Y =   226.210  mm,	Z =   817.309  mm,
	W =   121.512 deg,	P =   -53.435 deg,	R =   156.188 deg
};
```

## 4. **不要**当成问题的（实测别踩坑）

- `/APPL` 段**可有可无**：真实程序 `T3A.LS` 没有 `/APPL` ⇒ 照样注册。
- `/POS` 块后面**要不要空行都行**：真实程序 `T3A.LS` 没有空行；参照文件有空行。
- 运动行 `;` 前面的空格数**无关**（1 个空格和 4 个空格都收）。
- 程序末尾的 `END ;` **可有可无**。
- 外部轴（`GP2` + `J1= 140.000 mm` 这类）写法会被拒 —— 那不是标准形，别照抄。

## 5. 三个标尺文件（工位里的真实程序）

| 文件（`M4_R558_TEST/Robot_1/UD1/`，`FEW_M7` 工位里有同名副本） | 内容 | 实测（2026-12-08 第二轮，R558） |
|------|------|------|
| `T3A.LS` | 笛卡尔 `P[1]` + `J P[1]` + `END ;`，无 `/APPL` | ✅ `Copied` + `Lines: 2`（`END ;` 计入行数） |
| `REFTEST.LS` | **关节块带 `CONFIG`** | ❌ 拒收：`ASBN-009 on line 38, column 10` / `ASBN-082 Syntax error in position data` / `ASBN-008 file 'REFTEST'` / `ASBN-002` |
| `T2MOT.LS` | 含 `GP2` 外部轴块 | ❌ 拒收：`ASBN-009 on line 30, column 8` / **`ASBN-038 Invalid group number`**（先前记的 `ASBN-092` 不对）/ `ASBN-008` / `ASBN-002` |

> **`SHOW PROG` 的 `Lines: N` 口径（2026-12-08 第二轮实测）**：N = `/MN` 里的**语句行数**，
> **`END ;` 也算一行**。实测：2 条运动 + `END ;` ⇒ `Lines: 3`；3 条运动 ⇒ `Lines: 3`。
> ⇒ 与 rgx 侧 `/MN` 语句数可直接对拍（`rgx diff-rg` 的 `registered_lines` 字段）。

## 6. 已知边界（**不许夸大**）

- 上面证的是「**装载器接受**」——**不是**「程序能跑」。
  ASCII 装载器注册的程序 **RUN 即 ABORTED**（F90③，3 次复现）⇒ 真要跑运动得走原生 `.TP`。
- 圆弧被拒是**装载器层面**的事实；`.TP` 能否承载圆弧**尚未验证**（本阶段没有 `.TP` 写入路径）。
- 上表是 **V9.40179 + R558 工位**的实测结论；换控制器版本需要重测。
- **`UT : 0` 尚未实测**（见 §1 前注）：代码按历史记录硬拒，但真拒收回执还没拿到。
- **`Lines: N` 口径 = `/MN` 语句数（含 `END ;`）**：2026-12-08 第二轮实测（2 运动+`END ;` ⇒ 3）。
- 三份标尺文件的原始 ASBN 见 §5；`T2MOT` 是 **`ASBN-038 Invalid group number`**，不是 `ASBN-092`。
