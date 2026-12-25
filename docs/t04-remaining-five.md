# T-04 剩余 5 根：离线台账（只写不练，2026-12-02）

> ## ✅ 已裁定（2026-12-02，主人电话）
> **T-04 就地收在 34/39（终值，不是进度）；`CTVI` 永不注册（幻影）。**
> 「RUKUS 45 条全覆盖」不再是目标；剩 5 根按**归档原因**分类，不补就是结论。
> 本文随之成为该裁定的证据附录（逐根依据 + 若要补的最小改法与风险 + 本机缺的证据）。
>
> **本文不改代码、不改尺子、不写 example。** 目的只有一个：把「剩下 5 根为什么不动」
> 从 handoff 的口头结论变成可核对的台账，供口径裁定（**是否就地收在 34/39**）使用。
> 裁定权不在本文；本文只提供事实与最小改法草案。
>
> 尺子真源：`crates/rgx-fmt/src/motion-option-ruler.json`
> （RUKUS-Robotic-Extensions `tp-syntax-verified.json` 派生件，MIT，`@8ecc0bb`，
> 45 条 motion-option → **39 词根**；verdict 分布：confirmed 32 / setup 4 / respelled 2 / option 7）。

## 一、五根清单（名字 / 现状 / 为什么没就地改）

| 词根 | ruler 里的 `keyword` | verdict | 真存储形 | 有 example？ | 现在的状态 | 为什么没就地改 |
|---|---|---|---|---|---|---|
| **`CTVI`** | `CTVi`（J613 连续转） | confirmed | **`CTV<n>`（与 `CTV` 共用拼写）** | 有（`J P[2] 100% CNT100 CTV100`） | **已覆盖**：`MotionOption::Ctv(i16)` 吃 `CTV50`/`CTV0`/`CTV-50`（含 CTVI 值域） | 注册 `CTVI` 根 = **幻影计数**：解析器见不到字面 token `CTVI`，registry 里会多一个「永远命中不了」的名字 ⇒ 直接违反「禁幻影命中」（夜场口径 #5） |
| **`CRY`** | `CRy (Corner Region)`（R806 ADV-CP） | confirmed | **`CR50` 落在终止位**（运动行第 4 栏），不在选项尾巴 | 有（`L P[1] 2000mm/sec CR50`） | `Termination::Other("CR50")` —— **往返逐字保留**（探针实测，见 §二） | 它不在 `MotionOption` 的「逐项尾巴」契约里，动它要扩 `Termination`（现为 `Fine / Cnt(u8) / Other(String)`），超出 T-04 每根一根词的粒度 |
| **`RAMPTO`** | `RampTo(speed)`（ArcTool Ramping，option code **null**） | **option** | **未知**（无 example 行；单位限 mm/sec｜cm/min｜inch/min） | **无** | 整 token 留 `MotionStmt::rest`（逐字保留） | 不知道字面形态到底是 `RAMPTO200mm/sec` 还是 `RampTo(200mm/sec)` ⇒ 写解析=**发明形态**；写回时可能产出控制器不认的程序（往返破坏） |
| **`SIGNAL`** | `Signal output motion option (DO[]=... on the motion line)` | confirmed | **`DO[i:comment]=ON` 挂在运动行尾**（最多 5 路，行为≈`TB 0.0sec`） | 有（`L P[2] 1000mm/sec CNT100 DO[1:RUN INTRPT ACK]=ON DO[2:RBT AT HOME]=ON`） | 整段留 `rest` —— 往返逐字保留（探针实测） | ①`SIGNAL` 是**描述性名字**，真 token 是 `DO[...]=...`；②值形态（`ON`/`OFF`/`R[i]`）实证不足；③一旦 typed 就**扩大 crosscheck 比较面**（要另做「tpLs oracle 是否吞尾巴」审计，见 `error-bands.md` 可比面纪律）；④`DO[i:0:comment]=v` 的「comment vs 槽位」读法与 `DB … GO[22:0:Para]` 是**同一个未决问题** |
| **`UPDET_OFS`** | `UPDET_OFS`（R725 Spot Program Touchup） | **setup** | 未知（`=R[n]` 只是对 R725 兄弟条目的**类比**） | **无** | 整 token 留 `rest` | 无 example、无语料 ⇒ `=R[n]` 是**推测不是证据** ⇒ 不发明 |

**一句话**：5 根里 **1 根不该做**（`CTVI`，幻影）、**1 根要另一套契约**（`CRY`，终止位）
、**1 根会扩大对拍面**（`SIGNAL`）、**2 根连字面形态都没有**（`RAMPTO`/`UPDET_OFS` 无 example）。

## 二、现状实测（本机，可复跑）

**指标**（非门禁，0% 也 exit 0）：

```
$ rgx fmt syntax-coverage
ruler: crates/rgx-fmt/src/motion-option-ruler.json (embedded)
entries: 45 motion-option rows (confirmed 32, setup 4, respelled 2, option 7)
coverage: 34/39 keyword roots structured by rgx-fmt (87.2%)
recognized (34): ACC, ANTIC, AP_LD, BACKUP, BREAK, CNT, COORD, CTV, DB, EV, FINE, FPLIN,
                 INC, IND.EV, INPOS, MROT, OFFSET, ORNT_BASE, PR_END, PR_STRT, PR_SYNC,
                 PSPDXXX, PTH, RTCP, RT_LD, SEARCH, SKIP, SOFTFLOAT, SPTCH_OFS, SPTCH_RSD,
                 TOOL_OFFSET, VOFFSET, WJNT, WV
missing (5): CRY, CTVI, RAMPTO, SIGNAL, UPDET_OFS
```

**零丢失不受影响**（这是「现在不做也不亏」的硬依据）：把 5 根的真形态放在同一个探针程序里
（`D:/roboguide-rust-data/_t04probe/T04PROBE.LS`，6 行运动，含 `CR50`／两路 `DO[]=ON`／
`CTV50`／`RAMPTO…`／`UPDET_OFS`／`TOOL_OFFSET,PR[2]`），往返**逐字一致**：

```
$ rgx fmt roundtrip _t04probe/T04PROBE.LS
files=1 programs=1 skipped(non-program)=0 motions=6 positions=0
ROUNDTRIP OK
$ rgx scan _t04probe/T04PROBE.LS
  ✓ 程序解析 OK：语句 6 / 运动 6 / 位置 0
```

⇒ 未 typed 的形态由 `Termination::Other(..)` / `MotionStmt::rest` **整段逐字承载**，
`fmt crosscheck` 的 `mismatch=0` 不依赖这 5 根。

**代码位置**（谁在挡）：`crates/rgx-fmt/src/ls.rs`
- `pub enum Termination { Fine, Cnt(u8), Other(String) }`（L33）—— `CRY` 卡在这；
- `fn parse_termination`（L380）—— 非 `FINE`/`CNT<n>` 一律 `Other(raw)`；
- `pub enum MotionOption`（L160）—— 每根一个变体，且每个变体的文档里**逐条写语料/词表证据**
  （例：`Rtcp` 注「产线 14,056 行 / 162 文件真实使用」，`Ctv` 注「词根 CTVI 与 CTV 共用存储拼写」）。
  补词必须维持这个注释标准，否则下一个人分不清「已验证」与「合成 only」。

## 三、「就地收在 34/39」意味着什么（口径变化 + 受影响的消费者）

**口径变化（三句话）**：
1. `34/39` 从**进度**变成**终值**（不是「还差 5 根」）；
2. 剩 5 根按**归档原因**分类（幻影 1 / 另一套契约 1 / 缺证据 2 / 扩大对拍面 1），而不是「待补」；
3. 「RUKUS 45 条全量覆盖」**不再是目标** —— ADR-004③ 原文里「逐条补」的说法要一并裁定。

**受影响消费者（逐条核过）**：

| 消费者 | 影响 | 依据 |
|---|---|---|
| **门禁 / CI** | **无影响**。`syntax-coverage` 不在 `rgx gates`，也不在 `release-gate.ps1` 的 11 门里；测试已钉「空尺子 0/0 仍 exit 0」 | `grep -rn "syntax-coverage" scripts/*.sh scripts/*.ps1` 无命中 |
| **回归测试** | **不需要改**。`syntax_coverage_cli.rs` 只钉 **分母 39**、`分子 ≤ 分母`、`recognized ⊆ 尺子词根`、`NOT a gate`；**没有钉分子 34** | `crates/rgx-cli/tests/syntax_coverage_cli.rs` |
| **ADR-004③ 原文** | **需要一句裁定**。现在写着「非门禁的进度指标 8/41 → 逐条补」+「逐条补 33 项未做」，读者会把 34/39 当未完成 | `docs/architecture-decisions.md` L128 / L163 |
| **`docs/pending-todos.md` T-04** | 需把「剩余 5 根逐根成色」那段改成「已归档，见本文」 | `pending-todos.md` T-04 节 |
| **handoff 表格（12-02）** | 同类措辞（「剩 5 根待补」）会与终值口径冲突 | `handoff-2026-12-02-hp.md` §二 |
| **未来按覆盖率对外沟通** | 若拿 39 当分母宣传，必须注明「其中 1 根是幻影（`CTVI`）＝实际可达分母 38」 | 本文 §一 |
| **`motion-option-ruler.json`** | 不改。分母 39 是尺子的机械去重结果，与「补不补」无关 | 尺子 `keywords` 字段 |

## 四、若要补：最小改法与风险（**只写不练**）

> 共同前提：每根都按既有「五件套」——typed 结构 + 解析 + 回归 + **往返安全** + registry 断言，
> 且**不许 clamp 无据值**、**不许造 example**。共同收益：只增「结构化深度」，
> **不改变任何门禁结论**（`StatementKind::Other` 已保证零丢失）。

| 词根 | 最小改法 | 风险 / 必须同时做的事 |
|---|---|---|
| `CTVI` | **不改解析器**。在尺子派生侧加「同存储形别名」（`CTVI → CTV`），并在 coverage 计算时把别名并入已覆盖；`keywords`/分母口径同步说明 | ①口径从「词根本身可解析」变成「词根或其别名可解析」，必须在 ADR 记一句；②别名表要有回归（别名目标必须存在）；③**不许**为它建 `MotionOption` 变体 |
| `CRY` | `Termination` 加 `CornerRegion(u16)`（0..1000mm，**不 clamp** 无据上界）+ `parse_termination` 识别 `CR<n>` + 往返测试；`coverage` 的 registry 把 `CRY` 指向该字段 | ①`Termination` 是 `Copy`，加 `u16` 变体无 ABI 顾虑，但**所有 `Termination::Other` 的消费方要复查**（`rgx-cli::moves_from_ls` 的 typed 优先 + rest 兜底模式要跟动）；②**本机无语料** ⇒ 只有合成证据，必须标「非语料验证」；③要确认 `CR` 与 `CNT` 确实同栏（RUKUS example 显示在终止位，但真机编译未验） |
| `RAMPTO` | **先取证**：一条真语料行，或一次控制器探针（写 TP→`.ls` 导出看真实拼写与单位）。取证后才谈解析 | ①无 example ⇒ 任何实现都是发明；②ArcTool 选项（option code null）在未装该选项的控制器上可能不被接受 ⇒ 写回可能产出跑不了的程序；③单位是「移动自身单位」，结构化要存**数值+单位**而不是裸数 |
| `SIGNAL` | 把运动行尾的 `DO[i…]=v` 结构化（`SignalSet { index, comment?, value }`，最多 5 路）；值先只收 `ON`/`OFF`（有 example 的两个），`R[i]` 等留 `rest` | ①**扩大 crosscheck 比较面**：必须先做「tpLs oracle 是否吞 DO 尾巴」审计（`error-bands.md` 可比面纪律：不可比区单列，不许冒充通过/失配）；②`DO[i:0:Para]` 的 comment-vs-槽位读法与 `DB` 的 `GO[22:0:…]` 同一未决问题，要先定口径；③「最多五路」的界不许用来**截断**（超界应留 `rest`，不许丢） |
| `UPDET_OFS` | **先取证**（同 RAMPTO：要一条语料或探针），先只认裸 token | ①`=R[n]` 若是类比而非事实 ⇒ 存 `Option<RegRef>` 就等于把猜测写进数据；②setup 类（R725）常与触摸修正流程绑定，`.ls` 里可能根本不出现存储形（**可能是个「永远测不到」的根**）⇒ 允许结论是「归档为不可测」 |

## 五、本机缺的证据（不是「无法判定」，是「缺这个量、这么测」）

**缺什么**：这 5 根在**真实产线语料**里的出现次数与真实拼写。本机**没有语料**：
`release-gate.ps1` 默认 `D:/roboguide-rust-data/ls_pairs_rg_all.jsonl` **不存在**
（所以本机 4 条 corpus 门只能 SKIP，`D:/roboguide-rust-data` 下只有 32 个系统 `.ls`，
在 `workcells_backup/L10SIM_PNS02_20261129/RobotInit/Robot_1/MC/err*.ls`）。

**怎么测**（在有语料的机器上，两条都要）：

```bash
# ① 逐根计数（含命中行样例，注意 .LS 大小写都可能）
for t in 'CR[0-9]+' 'CTV[A-Z0-9-]*' 'RAMPTO[A-Z0-9/. ]*' 'UPDET_OFS' 'DO\[[0-9]+[^]]*\]=[A-Z]+'; do
  printf '%-22s %s\n' "$t" "$(grep -rhoE "$t" --include=*.LS --include=*.ls "$CORPUS" | wc -l)"
done

# ② 语料级零丢失复核（改任何一根前后都要跑，逐字一致是死线）
rgx fmt crosscheck "$CORPUS/ls_pairs_rg_all.jsonl"      # 期望 mismatch=0
rgx fmt roundtrip  "$CORPUS"                            # 期望 ROUNDTRIP OK
```

**判据（怎么读这张表）**：
- 某根**语料 0 命中** ⇒ 维持现状，并把变体注释标成 `synthetic only`（现有惯例）；
- 某根**语料有命中** ⇒ 才有资格谈 typed；且仍要过 ② 的两道门；
- `RAMPTO`/`UPDET_OFS` 即使语料 0 命中，**也不等于不存在**（可能只是本批次没用到）⇒
  结论写「本机/本批未观测」，不写「不存在」。

## 六、建议（**不代替裁定**）

1. **`CTVI` 先定成「幻影，永不注册」**——这条与「收不收口」无关，它本身就不该进 registry。
2. `CRY`/`SIGNAL` 属「要另一套契约」，`RAMPTO`/`UPDET_OFS` 属「缺证据」——
   两类归档原因不同，若裁定收口，建议在 ADR 里分开写，别合成一句「没做」。
3. 若裁定**收在 34/39**：改动面只有三处文字（ADR §③、pending-todos T-04、handoff 表格），
   **零代码、零测试、零门禁**影响（本文 §三 已逐条核过）。
4. 若将来真要补，`CRY` 性价比最高（有 example、有存储形、只差一个终止位变体），
   但必须先把「`Termination` 的所有消费方」列出来再动。
