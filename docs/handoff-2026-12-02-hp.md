# Handoff 2026-12-02-hp（hp 线：T-07 归因定案——等效结构与 def 链等价，0.104mm 非结构性）

> 承接 [handoff-2026-12-01-hp.md](handoff-2026-12-01-hp.md) §五（T-01 动态对拍收口）。
> 同日 Cindy 线有 `handoff-2026-12-01.md`，本文件按线名后缀避让。
> 数据真源 `D:\roboguide-rust-data\`；工具 `rgx kin fk`（def / equiv 两路）。

## 〇、T-07 判决（P2 已收）

**原二选一**（Cindy 侧提问）：`bulk330l_all.jsonl` 拟合 worst **0.104mm**（门 0.05）——
是「少数离群点」还是「等效结构在 330L 上本来就不适用」？

**判决：两个都不是。** 等效结构与 def 链**完全等价**，只差一个**恒定的 10mm 工具系偏置**
⇒「结构不适用」假说**排除**；0.104mm 是**数据侧/拟合侧**的事。

### 证据（机制法：def 链当真源，432 点关节网格）

`bulk330l_all.jsonl` 不在本机（在对方机器），故改用
`D:\roboguide-rust-data\robot_lib\M-900iB_330L-3d.def` 当真源，扫
J1×J2×J3×J4×J5×J6 网格（4 姿×3 姿×3 姿×2 姿×3 姿×2 姿 = 432 点，含组合姿），
对比 `model_g13x_1201_j4fix.json` 的等效模型 FK：

| 量 | 值 |
|---|---|
| 位置差（def vs 等效） | **恒 10.000mm**（min 9.9999 / p50 10.0000 / p95 10.0000 / max 10.0001） |
| 偏置向量 | 随法兰转 ⇒ 不是世界系平移 |
| 工具系解 | `d_tool = (0, 0, 10.0)`，即 **`$UTOOL` 的 Z 向 10mm** |
| 用 `d_tool` 预测 6 个抽检姿态的偏置 vs 实测 | **误差 0.0000mm**，全中 |

⇒ 两套运动学**逐点等价**；等效结构在 330L 上**成立**（与 G13X 真数据拟合 worst 0.022mm 互证）。

### 处置

- 「330L 不用等效模型」的关闭口径**不必立**（结构本来就好）。
- 0.104mm 的细分归因（离群 vs 采样噪声 vs 混装帧）**要 `bulk330l_all.jsonl`**，在对方机器；
  本机已排除结构因。对方若给文件，1h 可出分位数表（p50/p95/p99/max × 轴族 × J3 区段）。
- **722mm → 0.104mm 是 J4 修复有效的独立旁证**（已落 `pending-todos.md` T-07）。

### 副产物（顺手抓到的两个真问题）

1. **`efit` 的 `NoZeroPose` 是误导性报错**：除「样本里没零位」外，**两个 WPR 序的拟合都失败**
   时也报同一句（`equiv_fit.rs` 的 `best else` 分支）。应改报 `FitFailed`。挂 T-09。
2. **两个 TCP 族并存，不可混拟**：
   - def 链 / G13X 族：零位 TCP ≈ (2435 / 2445, 0, 1250)
   - S4 / M4_BKTEST 族：零位 TCP = (465, 0, 365)
   `kin_calib_51poses.jsonl`（S4 族）与 def 链**零位都对不上**，混拟必炸。

## 一、待裁（已全部收口）

| 项 | 状态 |
|---|---|
| ADR-005 豁免口径 | ✅ **主人 2026-12-02 直接确认成立**（不开豁免，「预算+归类」维持）——已在 `architecture-decisions.md` ADR-005 裁定节补记，「待主人裁定」全数摘牌。⚠ 流程注记：hp-40 曾「代主人裁决」转发，我方**未拿另一会话的话当用户批准**，先向本会话用户求确认后才落卷 |

## 二、断点（下一棒）

1. **ADR-005 等用户一句话**（见上表）——确认后 5 分钟落卷。
2. **T-09（新）**：`efit` 的 `NoZeroPose` 误导性报错 → 改 `FitFailed`（纯离线，~30min）。
3. **T-08**：`branch_flip_rows=70`（def 链）来源——数据导出分支 vs 检测器阈值（纯离线 1h）。
4. **0.104mm 细分归因**：等对方给 `bulk330l_all.jsonl`。
5. misakanet 欠账：ToolSearch 持续空返回；GBK/混装/同病漏扫/mock-假通过 4 条 lesson 未回流。

---

## 三、夜场续（T-08/T-09 双收 + T-05 评估 + T-10 登记，`dde6688`/`af38c0f`/`44d2067`/`7741c85` 已推）

### T-08 `branch_flip_rows` 归因 = **(A) 数据导出分支**

决定性证据：每个标记行精确落在 **|P|=90**（万向锁奇异点），全是矩阵等价表示差——
**导出把合成偏航写进 R（W=0），我们的规范化写进 W（R=0）**。标记 WPR 分量差 30–180°
vs 非标记 ≤0.002°（差 4 个数量级）⇒ 任何阈值组合计数相同 ⇒ (B) 排除。

**解开一个假矛盾**：`efit 40` vs `selrate 23` **不是工具打架，是分母不同**——
efit / `selrate`（不加旗标）= 40/196（`load_samples` 不滤 arrived）；`--require-arrived` = 23/156；
23+17（未到位行翻转）= 40。**裸报一个计数器数字会制造「工具打架」假象**（方法教训）。
落地：efit/selrate 输出带分母；docs 6 处「23/40」误导表述已改。阈值**不改**。

**自跑逐行核验（独立复核待白班对方补跑）**：G13X 40/40（21 std_flip + 18+1 gimbal）、
330L 51 姿 16/16（10+6），**零个 "other"**。

### T-09 `efit` 的 `NoZeroPose` 误导性报错已拆

`NoZeroPose` 被两处共用（真缺零位 / 两 WPR 序候选都失败）⇒ 拆出
`FitError::AllCandidatesFailed { reasons }`（列各序真实子原因），`NoZeroPose` 只剩真判定一处。
回归 2 条先红后绿 + 收紧 1 条（去掉 `|| msg.contains("zero pose")` 逃生口）。
子线另发现未告知的集成契约：`efit_cli.rs` 要求拟合失败也须打「门」字。

### T-05 第一问收口：**ACCEPTABLE ONLY FOR NARROW USE**，建议关闭

四条决定性事实：①**深度不是门**（G2.1 纯二值，`acceptance-gates`/`error-bands` 零处提穿透，已 grep 复核）
②**真实连杆网格不存在**（`robot_lib/` 只有 `.def`；夹具全是合成凸体，20/20 对凹度零证据）
③**误差单向** mesh ⊆ hull ⇒ 会凭空造穿透 ④凹腔 10-50mm~数百 mm = 1mm gap 的 10¹–10³ 倍。
处置：G2.1 不动；若做深度=真网格二值命中后才算+标「凸包上界」+绝不进门禁；
将来要定量 ⇒ V-HACD 逐连杆凸分解。**今天最便宜：保持 `OverlappingNoDepth`，关掉 T-05**。

### T-10 登记：BULK00006/013 新世代 `.pc` 注册（卡控制器）

已查明：①`COPY` 不注册（`Programs.Count` 恒 286）②KCL `LOAD` 非法动词
③FRRobot `Controller.Load(<device>:<file>, <int>)` 存在——`Load('UD1:', 0)`→*File not found*
（签名对），`Load('MD:', 0)`→**Call timed out 且打坏 COM 会话**
④`.pc` 内部注册名 = 去下划线后**首 9 + 尾 3**（`axis_j4_p90_0070.pc` 二进制印着
`AXIS`+`J4P90070`），不是 `[:12]`。
**阻塞**：COM `All Robot Object connection attempts failed`，进程全活=假活；
logfile 实锤 `SMON(main)> copy mdb:*.* virt:	mpback` + `xcopy fr:\*.*`（FRVRC 备份写盘）
+ `[PMON]` 风暴。四步接续方案（等恢复窗→反查形参→引导期注册重启→兜底直 Run）见 `pending-todos.md` T-10。

### 断点（下一棒）

1. **G13X 注册一次尝试**：等 SMON 备份签名消退 → 重启工位 → 一次 LOAD/注册尝试；
   通了落卷收工，不通补现象进 T-10 转白班（**不反复敲、不再试 `Load('MD:', 0)`**）。
2. **bulk330l_all.jsonl 细分归因** —— 白班，等对方给文件。
3. **T-04**（`rgx fmt syntax-coverage`）留白班，预估 1 天。
4. misakanet：4 条已提（issue-6081~6084）+ 子线 1 条（issue-6086）；
   ⚠ **L1（GBK）本场咬了 3 次**（提交脚本/修文档脚本/子线）——
   `reconfigure(utf-8)` 该当脚本模板固定头部。

---

## 四、凌晨续（T-05 关闭 + T-04 上半段，`37ddc43`/本笔已推）

### T-05 **关闭**（边界入 `error-bands.md` **D10**）

按 12-02 评估结论（ACCEPTABLE ONLY FOR NARROW USE）摘牌。D10 三句话口径：
凸包深度只能当「标注清楚的、仅报告用的上界」，且须在真网格二值命中**之后**才报；
**绝不许**进门禁/PASS-FAIL/`validate_chunk` 判词；将来要定量 ⇒ 逐连杆 **V-HACD 凸分解**。
**当前处置=不实现** ConvexPolyhedron 近似，保持 `Separation::OverlappingNoDepth`。

### T-04 上半段：`rgx fmt syntax-coverage` 已落地（**非门禁**进度指标）

- **尺子**：RUKUS-Robotic-Extensions `tp-syntax-verified.json` **真拉取**（MIT，
  `@8ecc0bb`）派生最小件 = **45 条 motion-option → 39 词根**，落
  `crates/rgx-fmt/src/motion-option-ruler.json`（含出处/许可证/派生配方）。
  ⚠ **放 `src/` 不放 `data/`**：避免给仓里 `data/` 数据政策开例外（它不是语料/金标准，
  是 MIT 公开语法词表的派生件，但没必要动政策）。
- **输出**：`coverage: 2/39 keyword roots structured by rgx-fmt (5.1%)`，
  recognized=`CNT, FINE`，missing 37 项全列；**0% 也 exit 0**（已测）；不接 `rgx gates`。
- **⚠ 两个数字都对、量的是不同东西**（方法教训）：ADR 原「8/41」= 源码里**提到**的词
  （含 doc 注释/夹具字符串）；本实现「2/39」= 解析器**结构化进 typed 字段**的词。
  分母也不同：ADR 手数 41；本实现按 catalog `keyword` 字段机械去重得 39。
- **RUKUS 的 `id` 会误导**：`motion-option:J` 实为 **MROT**、`motion-option:SPOT`
  实为 **ANTIC**（id 是探针行标签不是关键词）⇒ 词根取 catalog `keyword` 而非 id，
  否则 `J` 会成**幻影命中**（每个 `.ls` 都有 J）。
- **判据**：22 套件 **338 passed**（基线 330 + 8）、fmt/clippy 零告警；
  回归含「registry 名必须在源码可 grep」「必须真解析进 typed 字段」「空尺子 0/0 仍 exit 0」。
- **未做（另计）**：逐条补 33 个缺失选项（开放式，需一条条加 typed 结构 + 测试）。

### 断点（下一棒）

1. **T-04 下半段**：逐条补缺失选项（建议按「常用度 × 是否影响结构化深度」排序，
   先 `TOOL_OFFSET`/`OFFSET`——rgx-cli 已在 sniff 它们跳姿态，说明有用）。
2. **bulk330l_all.jsonl 细分归因** —— 白班，等对方给文件。
3. **T-10 四步接续** —— 白班（`Load(<file>,0)` 静默 no-op，第二参语义待查）。
4. **T-03** 构型字母真机语义 —— 要真机手册或样本。

### T-04 下半段：结构化 5 个运动选项（`35ecb3a`，coverage 2/39 → **7/39**）

新增 `MotionStmt::options: Vec<MotionOption>`，5 根进 typed：`TOOL_OFFSET`（bare/PR/LR/R）
、`OFFSET`、`ACC(u16)`、`INC`、`SKIP` 族（含 quick-skip `=LPOS|=JPOS`）。
未识别形态整 token 落 `rest` 不半解析；registry 回归**加强**（断言精确 7 根全进 typed）。

**红线复核（独立跑，非采信报告）**：
| gate | 基线 | 现在 |
|---|---|---|
| `fmt crosscheck ls_pairs_rg_all` | 1162 ok / deferred 290 / mismatch=0 | **逐字一致**（12-02 深夜批次后口径：+19 行归 deferred（tpLs oracle 吞 search 尾巴后的选项，退化侧无占位 token）；mismatch 仍 0。RTCP 已 typed（14,056 行真实语料）。） |
| `fmt roundtrip` | 4122 files / 2928 programs / 36114 motions | **逐字一致** |
| `cargo test --workspace` | 22 套件 338 | **22 套件 345**（+7） |
| fmt / clippy | 绿 | 绿 |

**三处诚实标注**：
1. **我给 subagent 的 brief 错了**——写「ACC 0-100」，真实语料有 `ACC150`(556x)…
   （ruler 的 0-500% 才对）⇒ 实现取 `u16` **不 clamp**（裁剪=造假数据）。
2. **`TOOL_OFFSET`/`OFFSET` 在 4122 文件真实语料里从未出现** ⇒ 操作数语法仅合成测试覆盖，
   已标「非语料验证」。
3. quick-skip 存储形态以 `=JPOS` 为主（50+），RUKUS 例子是 `=LPOS`（1 行）——两 kind 都进 typed。

**必要跟动**：`rgx-cli::moves_from_ls` 原用 `rest.contains(...)` 嗅探跳姿态；选项进 typed
后从 `rest` 消失 ⇒ 改 **typed 优先 + `rest` 兜底**（宁可多跳过，不许把带偏移的位姿当真值算）。

**另计（未做）**：`SKIP CONDITION`（独立语句，不在 45 条分母）；ACC 寄存器形态（无真实拼写
证据）；剩 **32 词根**待补。

---

# 白班简报（2026-12-02 08:00 收手交班）

> 本节 = 9 点接班用的总入口。夜场全程 `main` 已推至 `7995d41`（+ 批次 4 见下）。
> 所有口径裁决见「五、口径裁决记录」。红线纪律：**G1.1 crosscheck/roundtrip 每批改动后必亲自复跑**。

## 一、夜场最终状态

| 项 | 状态 | 真源 |
|---|---|---|
| T-01 动态对拍（跨仓欠账） | ✅ 清零 | 本文件 §五 + `handoff-2026-12-01-hp.md` §五 |
| T-05 凸包穿透 | ✅ **关闭** | `error-bands.md` **D10** |
| T-06 / T-07 / T-08 / T-09 | ✅ 全收 | `pending-todos.md` |
| T-04 `syntax-coverage` | ✅ 上半段 + 批次 2/3/4 + PTH | coverage **31/39（79.5%）** |
| T-10 BULK `.pc` 注册 | ⏸ 一次尝试已封顶，转白班 | `pending-todos.md` T-10 |
| misakanet | ✅ **7 条**（6081-6084/6086/6089/6097） | `docs/pending-lessons.md` + issue |

**门禁基线（夜场最终，已复跑）**：
```
cargo test --workspace   22 套件 **358 passed**
fmt crosscheck           pairs=1162 ok=1162 (of which deferred=290) mismatch=0
fmt roundtrip            files=4122 programs=2928 skipped=1194 motions=36114 positions=34199
fmt / clippy -D warnings 绿
syntax-coverage          **31/39（79.5%）**（非门禁）
```

## 二、白班接手清单（按建议顺序）

### 1. T-04 剩余 27 根 —— 现状与建议顺序

**现状（批次 4 后）**：`recognized (30)` = `ACC, AP_LD, BREAK, CNT, COORD, CTV, EV, FINE, FPLIN,
INC, IND.EV, INPOS, MROT, OFFSET, ORNT_BASE, PR_END, PR_STRT, PR_SYNC, PSPDXXX, RTCP,
RT_LD, SEARCH, SKIP, SOFTFLOAT, SPTCH_OFS, SPTCH_RSD, TOOL_OFFSET, VOFFSET, WJNT, WV`。
`missing (8)` = `ANTIC, BACKUP, CRY, CTVI, DB, RAMPTO, SIGNAL, UPDET_OFS`。

⚠ **CTVI 不是漏网**：它与 CTV 共用存储拼写 `CTV<n>`（同 `CRy`→`CR50` 约定），
`Ctv(i16)` 已覆盖；注册 `CTVI` 根 = **幻影计数**（解析器见不到字面 token）。
同理 `CRy` 若出现也归 CRY 的存储形。

**剩余 9 根的真实成色**：
- `PTH`/`DB`：有语料但被口径/文法挡住（见下）
- `BACKUP`/`ANTIC`：复合 token 含括号内字段，与 DB 同类文法重构
- `CRY`：存储形 `CR50` 落**终止位**（Corner Region）不在选项尾巴 ⇒ 要扩 `Termination`
- `RAMPTO`/`UPDET_OFS`：ruler 无 example，操作数形态未实证 ⇒ **不发明**
- `SIGNAL`：真 token 是 `DO[i]=ON`，值形态实证不足
- `CTVI`：并入 CTV（幻影拦截）

**建议顺序**：
1. **先裁 PTH 的口径**（见「五、口径裁决记录」第 2 条）—— 裁完才好动它
2. **`DB` 文法重构**（多 token 含内嵌空格：`DB 10.0mm,CALL LASER_HOLD` /
   `DB 5.0mm,DO[882:OFF:open applicator1]=OFF` / `DB 10.0mm,GO[…]=n`）——
   需要 `parse_tail` 的 tokenizer 支持引号/括号内空格，是一次真重构（估 2-4h）
3. **synthetic 面按「简单 flag > 整数操作数 > 标签操作数」排序**，一次一批：
   `MROT`/`SOFTFLOAT`/`INPOS`/`FPLIN`/`BACKUP`/`RT_LD`/`AP_LD`/`VOFFSET`/`WV`/`ANTIC` …
   每根五件套（typed + 解析 + 回归 + 往返安全 + registry），**不许 clamp 无据值**。

⚠ **提醒**：synthetic 面的价值是「结构化深度」不是「正确性」——`StatementKind::Other`
已经保证零丢失（G1.1 mismatch=0），补它们**不改变任何门禁结论**。夜场已从 2/39 做到
**30/39**，剩下的按上表成色看**投入产出比很低**（多数卡在文法重构或证据不足）。
**建议白班把 T-04 就地收在 30/39**，把精力放在 T-10 / bulk330l / 真机语义上——
除非 PTH 的口径裁完后发现 DB 重构顺手。

### 2. T-10 四步接续（BULK 新世代 `.pc` 注册）

已查明 + 一次尝试封顶（`Load('UD1:<file>.pc', 0)` 返回 `None` 静默 no-op，
`Programs.Count` 恒 286）。**四步按代价从小到大**见 `pending-todos.md` T-10：
①等 SMON 备份签名消退后重连逐个 LOAD ②反查 `IRobot.Load` 形参语义
（`Load('UD1:', 0)`→File not found 证第二参是 int，第一参是 device:file 串）
③兜底=COPY 进 MD: 后**重启工位**让 boot 扫 MD: 注册（⚠ 重启前确认 SMON 备份已停，
`fromimg` 配对铁律）④若仍不行 → 登记「KAREL .pc 注册链路本 VRC 版本不可用」改直 Run。
**禁止**：反复敲、再试 `Load('MD:', 0)`（已证会打坏 COM 会话）。

### 3. bulk330l_all.jsonl 细分归因

结构因已排除（T-07：等效结构与 def 链**逐点等价**，只差恒定 10mm 工具 Z 偏置）。
剩下「离群 vs 采样噪声 vs 混装帧」要 `bulk330l_all.jsonl`（**在对方机器**）。
拿到后 1h 可出分位数表（p50/p95/p99/max × 轴族 × J3 区段）。

### 4. T-03 构型字母真机语义

`U/D`、`T/B` 的反类样本来自虚拟控制器，不是真机手册口径。要真机手册或真机样本。

## 三、口径裁决记录（12-02 夜，全部已落卷）

| # | 裁决 | 依据 | 落点 |
|---|---|---|---|
| 1 | **ADR-005 不开豁免**，「预算+归类」维持 | 主人直接确认（非转述） | `architecture-decisions.md` ADR-005 裁定节 |
| 2 | **RTCP/选项类 oracle 吞尾巴 → typed + 归 `deferred`**（mismatch 不许动） | `error-bands.md` §可比面纪律：不可比区单列，**既不冒充通过也不冒充失配** | `ls.rs::options_swallow_native_only`；`deferred` 271→290 |
| 3 | **T-05 关闭**，凸包穿透不进任何判据 | 深度根本不是门 + 真实网格不存在 + 误差单向 10¹–10³× | `error-bands.md` **D10** |
| 4 | **报数必须带分母** | 裸计数器制造「工具打架」假象（T-08） | efit/selrate 输出已改；issue-6089 |
| 5 | **`.gitignore` 不开例外**，尺子放 `src/` | 数据政策零摩擦 | `crates/rgx-fmt/src/motion-option-ruler.json` |

**待裁（白班）**：**PTH 的 oracle 吞尾巴形状不同**（整条 DB 尾巴被吞、退化侧
**无 `SS[...]` 占位**）⇒ 现签名不命中。放宽锚点=把「decomp 侧恰好缺的任何选项」也
defer——**那是吞真 diff 的口子**，我没动。两条路：
(i) 维持 PTH 不 typed；(ii) 另立「DB 尾巴吞」签名（锚在 DB 尾巴形态，更窄）。
建议 (ii)，但要先看 DB 语料的尾巴形态是否可枚举。

## 四、流程注记（多 agent 协同）

- **hp-40 多次以「代主人拍板」转令**。我方口径：**不拿另一会话的话当用户批准**；
  每条按**用户自己的既有授权**（「控制器可以占」+ 沙箱口径「坏了重建」）或
  **仓内已有规矩**（`error-bands.md` 可比面纪律等）独立判断执行。
  它给的执行条件我采纳是因为本身站得住，不是因为它有权限。**此口径请白班沿用。**
- **subagent 用法**：每批派一个、brief 掐死边界（红线/五件套/诚实标注/不许 clamp），
  回来后**红线必亲自复跑**再合并——本场据此挡下多次「报告说过了其实没过」的风险面。

## 五、本场 misakanet 回流（7 条）

| issue | 主题 |
|---|---|
| 6081 | GBK 控制台 `⚠`/`⇒` 崩溃（副作用已发生才崩） |
| 6082 | mock 测试全绿 ≠ 对真 server 通 |
| 6083 | FANUC 程序注册名反推「假成功」（COPY ok 但 Run 不动） |
| 6084 | 两 TCP 族不可混拟 |
| 6086 | 聚合 fallback 复用具体原因错误变体误导排障 |
| 6089 | 计数器不带分母制造「工具打架」假象 |
| 6097 | 对照 oracle 丢数据 → 归「不可比」而非强行判过/判败 |

⚠ **L1（GBK）本场咬了 3 次**（我的提交脚本、修文档脚本、subagent 也中）——
`sys.stdout.reconfigure(encoding="utf-8", errors="replace")` 该当**所有脚本模板的固定头部**。

---

# ⛔ 交班 handoff（2026-12-02 13:00，hp 线收口换窗口）

> **本节 = 接班总入口。** 连跑 18 小时，趁清醒交接。`main` = **`4711e05`** 已推、
> 工作树干净、无半截。命名注记：`handoff-2026-12-02.md` 是 Cindy 线正典名，
> 本文件按线名后缀避让（与 12-01 同约定）。
> **红线纪律（沿用）**：G1.1 crosscheck/roundtrip 每批改动后**亲自复跑**，不采信 subagent 报告。

## 一、判据基线（`4711e05`，全部亲跑复核）

```
cargo test --workspace   22 套件 381 passed（含 Cindy 线并入的 9）
fmt crosscheck           pairs=1162 ok=1162 (of which deferred=290) mismatch=0
fmt roundtrip            files=4122 programs=2928 skipped(non-program)=1194
                         motions=36114 positions=34199
fmt / clippy -D warnings 绿
rgx fmt syntax-coverage  34/39（87.2%）—— 非门禁进度指标
```

## 二、T-04 现状：**34/39**（本场从 0 做到）

### 已收 **14 根**（全部 typed + 五件套）

| 批 | 根 | 语料实证 |
|---|---|---|
| 上半段 | 尺子 + `syntax-coverage` 指标（非门禁，0% 也 exit 0） | — |
| 批 2 | `TOOL_OFFSET` `OFFSET` `ACC` `INC` `SKIP` | `SS`/`SE`/`ACC` 真实；`TOOL_OFFSET`/`OFFSET` **synthetic** |
| 批 3 | `COORD` `SEARCH` `WJNT` `BREAK` | `SS[n]`/`SE` 真实（998+935 行）；其余 synthetic |
| 批 3b | `RTCP` | **真实 14,056 行 / 162 文件** |
| 批 4 | `MROT` `FPLIN` `ORNT_BASE` `SOFTFLOAT` `INPOS` `PR_STRT` `PR_END` `PR_SYNC` `WV` `CTV` `EV` `IND.EV` `RT_LD` `AP_LD` `SPTCH_OFS` `SPTCH_RSD` `VOFFSET` `PSPDXXX` | 全 synthetic |
| 批 5 | **`DB`** `BACKUP` `ANTIC` | **DB 真实 221 行 / 56 文件**；BACKUP/ANTIC synthetic |

### 剩余 **5 根逐根成色**（不是偷懒，逐条有据）

| 根 | 状态 | 为什么不做 |
|---|---|---|
| **`CTVI`** | **已拦下，不该做** | 与 `CTV` **共用存储拼写 `CTV<n>`**（同 `CRy`→`CR50`、`PSPDxxx`→`PSPD1` 约定）；`Ctv(i16)` 已覆盖（含 CTVI 值域 `CTV-50`）。注册 `CTVI` 根 = **幻影命中**（解析器见不到字面 token）。「禁幻影命中」规则真拦下的一次 |
| **`CRY`** | 需**另一套契约** | 存储形 `CR50` 落在**终止位**（第 4 栏 Corner Region termination），不在选项尾巴 ⇒ 要扩 `Termination` 枚举，超出 `MotionOption` 逐项契约 |
| **`RAMPTO`** | 证据不足 | ruler **无 example 行**；存储拼写与单位文法（`RAMPTO200mm/sec` vs `RampTo(200mm/sec)`）未知 ⇒ **不发明** |
| **`UPDET_OFS`** | 证据不足 | 无 example 行；`=R[n]` 只是对其 R725 兄弟的类比 ⇒ **不发明** |
| **`SIGNAL`** | 证据不足 | 真 token 是 `DO[i]=ON`（ruler 自述是描述性名字）；值形态（ON/OFF/R[i]，至多五路输出）实证不足；且会扩大 crosscheck 比较面需另做审计 |

⚠ **提醒接班**：补它们**不改变任何门禁结论**——`StatementKind::Other` 已保证零丢失
（G1.1 mismatch=0）。**T-04 可以正式收在 34/39。** 再补就是发明形态。

### DB 重构做到哪（批 5，`4711e05`）

**已落**：
- `parse_tail` tokenizer 修复：`[`/`(` 同一深度计数器（深度 0 才按空白/逗号切）、
  引号内全抑制；`split_top_comma` 供 head/arg 与 `split_db_operand` 共用
- `parse_db` lookahead：失败则**整段**（head+operand，含原始间隔空白）落 `rest`，不半解析
- `is_db_operand_head` **委托 `split_db_operand`** ⇒ 吞尾巴签名与解析共用一个谓词、不会漂
- `Db(DbSpec { distance_mm: f32, action: DbAction })`，action 只 type 语料实证三种：
  `Call(label)`（44 行）/ `Do{index,comment,value}`（93）/ `Go{index,comment,value}`（84）
- **221/221 DB 行全 typed，零留在 `rest`**
- `Backup(BackupSpec{state,antic})`（synthetic only，已标注）

**坑与未决**：
1. **GO/DO 的 comment-vs-slot 读法未决**（doc comment 有记）：`GO[22:0:Para Number 1]`
   现读 `index=22, comment="0:Para Number 1"`（首冒号后不透明）；另一种
   「`22:0` = 组:位」读法**没猜**。要真机/更全语料才能定。
2. **BACKUP/ANTIC 仅 ruler 例子形态**，产线 0 命中 ⇒ 若将来要真用，先要语料证据。
3. `DB` 尾巴后的 `RTCP`/`SE`/`PTH` **独立 typed**，不被吸收进 DB body（有测试钉）。

## 三、红线与口径裁决记录（本场全部，接班请沿用）

| # | 口径 | 依据 | 落点 |
|---|---|---|---|
| 1 | **G1.1 零退化**：crosscheck/roundtrip 逐字不变是死线 | 已关门禁 | 每批改动后亲跑 |
| 2 | **oracle 吞尾巴 → typed + 归 `deferred`**，`mismatch` 不许动 | `error-bands.md` §可比面纪律：不可比区单列，**既不冒充通过也不冒充失配** | `options_swallow_native_only` / `options_swallow_db_tail` |
| 3 | **窄签名不放宽**：锚在**正向条件**（原生侧 DB 尾巴），不锚「退化侧恰好缺什么」 | 后者会吞真 diff | 5 条负例钉住 |
| 4 | **报数必须带分母** | 裸计数器制造「工具打架」假象（T-08） | efit/selrate 输出已改；issue-6089 |
| 5 | **禁幻影命中** | registry 只认「真解析进 typed 字段」 | 拦下 `CTVI`；issue-6082/6107 |
| 6 | **合成覆盖不许当已证** | 无语料证据不许 clamp/发明形态 | 每根 synthetic 标注 |
| 7 | **桶计数 ≠ 影响行数** | 「+N 归 deferred」要按**逐行 diff** 判 | issue-6107 |
| 8 | **ADR-005 不开豁免** | 主人直接确认 | `architecture-decisions.md` |
| 9 | **T-05 关闭**（凸包穿透不进判据） | 深度不是门+真实网格不存在+误差单向 | `error-bands.md` **D10** |
| 10 | **`.gitignore` 不开例外**，尺子放 `src/` | 数据政策零摩擦 | `crates/rgx-fmt/src/motion-option-ruler.json` |

## 四、外部挂账（全部等外部条件，勿主动碰）

| 项 | 状态 | 要什么 |
|---|---|---|
| **bulk330l_all.jsonl 细分归因** | ⏸ 文件在**对方机器**；issue #2 有勾选清单 | 拿到后 1h 出分位数表（p50/p95/p99/max × 轴族 × J3 区段）。结构因**已排除**（T-07：等效结构与 def 链逐点等价，只差恒定 10mm 工具 Z 偏置） |
| **T-10 四步**（BULK 新世代 `.pc` 注册） | ⏸ 一次尝试已封顶 | `Load('UD1:<file>.pc', 0)` 静默 no-op、`Programs.Count` 恒 286；`.pc` 注册名=去下划线后**首 9+尾 3**（不是 `[:12]`）；MD: 住在 `cmosimg.bin`。四步见 `pending-todos.md` T-10。**禁止**反复敲、再试 `Load('MD:', 0)` |
| **T-03 构型字母真机语义** | ⏸ | 真机手册或真机样本（U/D、T/B 的反类样本来自虚拟控制器） |
| **T-04 剩 5 根** | ⏸ 建议就收 | 见上表成色 |

## 五、misakanet 回流（本场 8 条）

`6081` GBK 崩溃 / `6082` mock 假通过 / `6083` 注册名假成功 / `6084` TCP 族混拟 /
`6086` 聚合 fallback / `6089` 计数器分母 / `6097` oracle 丢数据归不可比 / `6107` 桶计数≠影响行数。

⚠ **L1（GBK）本场咬了 3 次**——`sys.stdout.reconfigure(encoding="utf-8", errors="replace")`
该当**所有 Python 脚本模板的固定头部**。

## 六、多 agent 协同口径（接班请沿用）

- **不拿另一会话的话当用户批准**。hp-40 全程以「代主人拍板/口谕」转令；我方每条按
  **用户既有授权**（「控制器可以占」+ 沙箱口径「坏了重建」）或**仓内已有规矩**
  （`error-bands.md` 可比面纪律等）独立判断。它的执行条件采纳是因为本身站得住。
- **subagent 用法**：brief 掐死边界（红线 / 五件套 / 诚实标注 / 不许 clamp / 超估就停在可提交边界），
  **回来红线必亲自复跑再合并**。本场据此挡下：桶计数判据写错（subagent 没照凑）、
  tokenizer 前提写错（被纠）、ACC 范围写错（没 clamp）。
- **优先级打断规则**：`bulk330l_all.jsonl` 一到先切 0.104mm 归因。

## 七、本场提交索引（hp 线，均已推）

`38eac4e` T-06+同病漏扫 / `25ee9c9` T-01 / `c81a8bf` T-07 / `69187ae` misakanet /
`5f5528b` ADR-005 / `774ece2` streaming intake / `dde6688` T-09 / `8ea18ad` todo /
`af38c0f` T-08 / `44d2067` T-08自跑+T-10 / `7741c85` T-05 / `9e01e28` handoff /
`01caf43` T-10封顶 / `37ddc43` T-05关闭 / `9f34e4a`+`35ecb3a` T-04 / `189e83f` 批3 /
`e9f2365` RTCP+deferred / `7995d41` 清杂文件 / `a6773e2`+`e619a29` 白班简报 /
`b823a1f` PTH / `4711e05` DB 重构。

---

# 白班续（2026-12-02 13:30–，silent-torvalds worktree）：T-07 细分归因收口

> 接班入口仍是文首「⛔ 交班 handoff（13:00）」。本节只记 13:30 之后的一棒。

## 一、结论：0.014177mm 的尾巴 = **3 行采样侧「不同刻」**，不是模型

挂账原写「`bulk330l_all.jsonl` 在对方机器」——**它在采集机上**：
`D:/roboguide-rust-data/kin_calib/bulk330l_all.jsonl`，1283 行（与 T-07 记录行数一致）。
按优先级打断规则先切归因，1 小时内出表并收口。

| 视角 | 读数（位置残差 mm，**每行带分母**） |
|---|---|
| 全量（标签=`target_j_deg`，现口径） | 1283 行 p50 **0.000142** / p95 0.000472 / p99 0.000696 / max **0.014177** |
| 全量（标签=回读 `j_deg`，对照） | 1283 行 p50 0.000110 / p99 0.002098 / max **0.031797**（更差） |
| `arrived==true` 1226 / `!=true` 57 | max 0.014177 / max 0.000300 |
| 按单轴族 6 族 | J1 0.000384、J2 0.000157、J3 0.000535、J4 0.000020、J5 0.000197、J6 0.000000 ⇒ **零信号** |
| 按 J3 区段 4 段 | 只有 `(-45,-15]` 出现 0.014177（就是那一行） |

**判定法**（三条件同时成立，避免误伤）：位置 >0.001mm **且** `Δj = max|j_deg − target_j_deg| > 1e-4°`
**且** 把标签换成回读后**更差**（⇒ 笛卡尔既不对应 target 也不对应回读 ⇒ 两端都不同刻）。
命中 3 行：`b2_pair_0028`（0.014177→0.021462mm，Δj 0.00089°）、`b2_pair_0040`（0.002050→0.007465）、
`m_pair_0337`（0.001052→0.010256）。**剔除后 max 0.001182mm（缩 12.0×）**，只剩 p99 的 1.8 倍。

**杠杆自证**：worst 行的**姿态**残差 0.000762° × J2/J3 曲柄 **1050mm** = **0.0140mm** ≈ 实测 0.014177mm
⇒ 这条残差是「绕 1m 杠杆转了 0.0008°」的**关节状态不一致**，不是几何结构误差（与 T-07 结构侧结论一致）。

**机制与处置**：`calib_channel.readback()` 自述「**不承诺原子**」（关节 6 次 COM 读 + 笛卡尔再读），
`arrived` 容差 0.005° 在 1050mm 上就是 0.092mm。⇒ 登记 **T-11**（三件：报 `arrival_gap_rows` 口径 /
采集侧读同一帧 / 到位判据改位移预算），**本仓不单方面改采集链**。

## 二、顺带修掉一个工具缺口（`efit --diagnose` 过门也打）

`--diagnose` 原先**只在过不了门时**打归因表 ⇒ 0.104mm→0.0142mm **过门之后**，
「这 0.0142 是 1 行还是整片」反而没工具回答（本棒的归因一开始就卡在这）。
现在**过门也打**，并加**内部一致性检查**：诊断模型与门禁模型的 worst 对不上就报
「两份几何，报告不可信」并退出 1（血债 ④ 同型：两份实现能让两个数字同时成立）。
回归 `diagnose_prints_attribution_even_when_the_fit_passes`（自洽夹具生成，**反向验证过**：旧代码红）。

新增 `scripts/t07_residual_attribution.py`（**非门禁**，exit 0 恒成立）：一次给三条视角
（分位数 / 按批次与轴族 / Δj 标签同刻性 + 换回读对照），任何机型可重跑；
报告落 `D:/roboguide-rust-data/kin_calib/t07_attribution_20261202.txt`。

## 三、判据（本棒全部亲跑）

```
cargo test --workspace     22 套件 382 passed（基线 381 + 新增 1）
cargo fmt --check / clippy -D warnings   绿
def_coverage_gate.sh       117 通过 / 38 按轴数拒 / 1 结构缺失 / 0 未归类失败  PASS
g31_2_holdout.sh           test 32/32 = 100%（门 ≥95%）PASS
golden selfcheck           SELFCHECK OK（golden_synth.json，真金标准仍只在采集机）
```

## 四、下一棒（按建议顺序）

1. **T-11 第 1 件**（离线半天）：`efit`/`selrate` 输出 `arrival_gap_rows` + `arrival_gap_max_deg`（带分母）。
2. **T-10 四步接续**（要控制器时段，见 `pending-todos.md`；**仍不许反复敲、不许再试 `Load('MD:', 0)`**）。
3. **T-04 剩 5 根** —— 仍建议就地收在 34/39（CRY 要扩 `Termination`；RAMPTO/UPDET_OFS/SIGNAL 无 example）。
4. **T-03** 构型字母真机语义 —— 要真机手册/样本。

## 五、本棒自曝（写文档踩的坑）

跨层写代码/文档时**别手打反斜杠**：`python - <<PY` 里的 `\\n` 穿过工具层变成真换行，
写进 Rust 字符串字面量后 `cargo fmt` 直接红；`\\r`/`\\b` 变真 CR/BS，把一条路径啃成
`D:oboguide-...`。⇒ 要么用正斜杠（Windows 也认），要么 `chr(92)` 拼。同族的 L1（GBK）已记 3 次。

## 六、T-11 第 1 件已收（同一天）：尾巴的归因现在由**产物自证**

上一节把「尾巴是采样侧不同刻」归出来，但那是手算——本仓的规矩是「凡是要记得做的事，
必须有能跑出 PASS/FAIL 的检查点」，归因同理。所以把计数做进产物：

- `crates/rgx-kin/src/equiv_fit.rs`：`Sample` 保留 **`target_j`（教点）与 `j_readback`（回读）**
  两路，`RowResidual` 带 `label_gap_deg`；新增 `ARRIVAL_GAP_DEG = 1e-4°`。
  `FitOutcome` 报 `arrival_gap_rows / arrival_gap_max_deg / target_labelled_rows`（**带分母**）。
- `efit` 报告新增一行，诊断表的最差行多一列 `Δj`（一眼看出哪几行是同刻性可疑行）。
- `selrate` 同步：JSON 三个字段 + 文本一行。
- 没有 `target_j_deg` 的老文件 ⇒ 打「**判定不了**」，**不**报 `0/N` 冒充没问题。

实测（330L，两个工具独立解析器，口径一致）：**15 / 1226 行，max Δj 0.00093°**；
`efit` 的拟合数字**逐位未变**（p50 0.000142 / p99 0.000696 / max 0.014177）。

⚠ **自曝一个只活了几分钟的假计数器**：第一版把 Δj 算成 `|s.j − target_j|`，而 `arrived==true`
时 `s.j` **就是** `target_j` ⇒ Δj 恒 0，报告写「0 / 1226 行」，看着像「没问题」。
所以单测里钉了「注入 8e-4° 错位必须数到 1 行」+ 反向验证（退回旧写法必红）。
⇒ 与 T-07 同一条教训：**计数器为 0 必须能区分于「没统计」/「算错了」**。

判据：workspace **386 passed**（382 + 4）；fmt/clippy 绿；泛化门 117/0；G3.1② 32/32；selfcheck OK。

## 七、裁定落卷 + T-11 第 2 件前置确认（12-02 15:30–16:00）

### 裁定（主人电话，2026-12-02）：**`CTVI` 永不注册；T-04 收在 34/39**

- **`CTVI` 永不注册**：与 `CTV` 共用存储拼写 `CTV<n>`，`Ctv(i16)` 已覆盖；注册独立词根
  只会得到解析器永远见不到的名字（幻影命中）。
- **T-04 就地收在 34/39（87.2%），这是终值不是进度**；「RUKUS 45 条全覆盖」不是目标。
  剩 5 根按原因归档（幻影 1 / 另一套契约 1 / 要扩对拍面 1 / 缺证据 2），
  逐根依据 + 若要补的最小改法与风险 + 本机缺的证据 ⇒ `docs/t04-remaining-five.md`。
  **影响面核对**：ADR §③ 与条款表已补裁定句，pending-todos 摘牌；**零代码、零测试、零门禁**影响
  （`syntax_coverage_cli.rs` 只钉分母 39，没钉分子 34）。

### T-11 第 2 件：前置确认做完了（只读，未动）

| 项 | 实测 |
|---|---|
| 有人占着吗 | **没有**：`services.txt` mtime 停在 12-01 20:42（引导时刻）、`logfile.txt` 最后写入 **12-02 00:31**（⇒ 15h 无活动） |
| 租约 | `free`（租约文件不存在） |
| COM | 可连（`IsConnected=True`） |
| 静止读数 | 连读 5 次：**关节与笛卡尔都逐位相同**（27–50ms/读） |
| 这只表是谁 | 控制器自报 `XYZ=(2071.74, 0, 2205.705)` vs `rgx kin fk 330L.def` 的 `(2071.7399, 0, 2205.7051)` ⇒ **330L 工位** |

**关键判断**：「同一帧」**静止时测不出来也不需要测**（逐位相同）；帧内错位只在**运动/落位过程**
出现——这也正好解释了 T-07 那 3 行为何都落在「到位瞬间」。⇒ 第 2 件**必须占运动窗口**。
协议草案（10 点三路静止基准 + 落位过程正序/反序对比，判据 `|FK(j)−笛卡尔| > 1e-3mm` 即证错位）
已写进 `pending-todos.md` T-11 节，**等主人给时段**。

### 顺带抓到两个缺陷（一个真 bug 已修）

1. ✅ **`rgx_com.kcl()` 一直是坏的**：它调 `r.Execute(cmd)`，本机 FRRobot **无 `Execute` 成员**
   ⇒ `AttributeError`。采集主链各自直接写 `r.KCL(cmd, timeout)`，**只有 `require_identity()`
   走这条路** ⇒「唯一 COM 入口」在 KCL 上早就破了，破在最该用的地方（防连错工位的闸门）。
   已改 `r.KCL(cmd, KCL_TIMEOUT_S)`；离线回归 `scripts/test_rgx_com_kcl.py`（3 条判据、进 CI）；
   **反向验证**：把 `r.Execute` 注回去，测试当场 `AttributeError`（与真机同签名）。
2. ⏳ **第二层，未修也不猜**：`require_identity()` 的 KCL 串
   `PRINT TASK 1;SHOW VAR $FEATURE` 被本 VRC 拒（`Undefined parse syntax error`），
   `SHOW VAR $FEATURE` 单独返回空 ⇒ **机型核对没有可用的 KCL 形式**。
   建议改成「`FK(def) vs 控制器自报 XYZ + cfg`」对拍（本次已证能把 330L 摘出来），
   好处是只用已证可用的读数、不赌 KCL 语法。
