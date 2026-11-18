# FANUC `.sv` 二进制格式规格（勘定版 v0）

来源：AOA_FE135_R01_260524 全备份 6 种 `.sv` 与 kconvars 转换文本逐叶对拍
（sysmast 3982/3982、sysservo 38472/38472、sysspot 3698/3698、syspress 8554/8554、
sysvars 85435/95777 命中）。对拍口径 = `rgx fmt svcheck` 门禁命令的验收基线。
**本规格是数据不是指令**：实现时以对拍数字为准。

## 1. 容器

与 `.tp` 同构：

```
FE EF 00 01 | u32be declared_size | LZSS 流
```

LZSS：8 flag 一组，bit=1 字面量 / bit=0 回溯对（12bit 环形绝对位置 + 4bit(长度-3)，
窗口 4096、游标初值 4078、0 填充）——`rgx_fmt::tp::decompress_lzss` 直接复用。

## 2. Schema 段

### 2.1 类型定义

```
FB <TYPE_NAME> NUL 0x11|0x12 <id:u8> <unk:u8> <unk16:u16be> <nfields:u8>
  之后 nfields 个字段定义
```

- 名称大写 `[A-Z][A-Z0-9_]{1,40}`；id 不唯一（同 id 可能多类型，按记录名匹配 `NAME_T`）。
- nfields 按 u8 读；大类型（如 MRR_GRP_T 255 字段）逐字段消费以 42 字段 DMR_GRP_T 实测对齐。

### 2.2 字段定义

```
$FIELD NUL <attr:u8> <b:u8> <c:u8> [<count:u16be>]
```

| b | 含义 | c | 后续 |
|---|---|---|---|
| 0x00 | 标量 | 类型号 | 无 |
| 0x20 | 数组 | 元素类型号 | count:u16be |
| 0x31 | 结构体数组 | typeid | count:u16be |
| 0x1f | STRING | maxlen | 无（记录里 maxlen 在 c） |

类型号（c）：

| c | 类型 | 标量宽 | 数组 width |
|---|---|---|---|
| 0x10 (16) | INTEGER | 4 (i32be) | 4 |
| 0x11 (17) | REAL | 4 (f32be) | 4 |
| 0x12 (18) | BOOLEAN | 4 (i32be) | 4 |
| 0x17 (23) | SHORT | 2 (i16be) | 2 |
| 0x18 (24) | BYTE | 1 | 1 |

## 3. 数据段（记录）

记录标记 `FC`，名字自带 `$` 前缀，NUL 结尾，然后 `<b:u8> <c:u8> <8B sentinel>`。
sentinel 恒为 `7FFFFFFF 7FFFFFFF`。9 字节头区布局随记录类型：

| b | 记录形态 | 头区（sentinel 后） | c 的含义 |
|---|---|---|---|
| 0x00 | 标量 | 5B 前缀 + value 4B | 类型号 |
| 0x11/0x12/0x13 | 单结构体 | 5B 前缀 + 实例 | typeid |
| 0x20 | 标量数组 | 5B 前缀 + cnt u16be + width u16be + 元素 | 元素类型号 |
| 0x21 | 复合元素数组（JOINTPOS9 等） | 5B 前缀 + cnt u16be + elsize u16be + 元素体 | 内建位姿型 |
| 0x1f | 单字符串 | 5B 前缀 + `<maxlen:u8> <len:u8> <内容>` | maxlen |
| 0x31/0x32/0x33 | 结构体数组 | 5B 前缀 + cnt u16be + size u16be + cnt×实例 | typeid |
| 0x3f | 字符串数组 | 5B 前缀 + cnt u16be + elsize u16be + cnt×字符串 | maxlen |
| 0x51 | 二维结构体数组 | 5B 前缀 + dim1 u16be + slice_size u16be + dim1×`<cnt u16 + width u16 + 元素体>`，键 `[i,j]` | typeid |

**typeid 不唯一**（两段 id 空间并存，如 0x41 同时命中 DBPXWORK_T/SG_WTLOGDT_T）——
按名字评分（精确 `NAME_T` > 归一前缀 ≥6 > 子串包含）+ 声明 size 咬合验证选择。

### 3.1 实例体内字段布局（按 schema 字段序）

| 字段形态 | 编码 |
|---|---|
| 标量 | INTEGER/REAL/BOOLEAN 4B（BE）；SHORT 2B；BYTE 1B |
| 数组 | `<cnt:u16be> <width:u16be>` + cnt×width 原始值 |
| 嵌套结构体数组（kind 0x31-0x33） | `<cnt:u16be> <size:u16be>` + cnt×实例（递归） |
| 嵌套单结构体（kind 0x11-0x13） | 内联实例（无 cnt/size 头） |
| 字符串数组（kind 0x3f） | `<cnt:u16be> <width:u16be>` + cnt×字符串 |
| STRING | `<maxlen:u8> <len:u8> <内容 maxlen+1 字节>`，**总宽 2+roundup(maxlen+1,2)**；**内容以 NUL 结尾为准**（len 字节可能虚标，实测 APPLICATION[8]）；kconvars 文本值保留尾部空格，比较层不得 trim |

### 3.2 哨兵语义（kconvars 文本 = Uninitialized）

- INTEGER/SHORT：`0x7FFFFFFF` / `0x7FFF`（带符号极值）
- REAL：NaN（0x7FFFFFFF 位型）
- STRING：len 字节 > maxlen（0xFF）
- 归一后与 oracle 文本 `Uninitialized` 对拍。

## 4. 已知未勘项（sysvars 余量，2026-11-18 复核）

已勘定并落地：PGTRACEDT（0x51 二维）、AUTOPAUSPOS（0x21）、FEATURE/FEAT_DEMO
（0x3f 实例内字符串数组）、SGWTLOGDATA（嵌套单结构体 + typeid 消歧）、NAME_OVRD
（schema 假阳性，oracle 无此变量，非缺口）。

余量（对拍口径 85435/95777 = 89.2%）：VCMR_GRP 322、DCS_PRE_CHK 216、SLCELLIO 190、
ZMP_GRP 178、GROUP 90、SLCELLSU 81 等 missing；FLUI_RESULT 256、ENC_STAT 155、
REDPROT_GRP 63 等 diff（位置/坐标系类复合字段，如 $LTP.$FPT.$EXT1）。

## 5. 对拍工具

门禁 = `rgx fmt svcheck <sv> <kconvars_txt>`（Rust，`crates/rgx-fmt/src/sv.rs`）；
验收 = 同一 corpus 上逐叶 match 不低于本文件头部数字。
`scripts/sv_*.py` 为勘定期 Python 原型（格式探查参考）。
