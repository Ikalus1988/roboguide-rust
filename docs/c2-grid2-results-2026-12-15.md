# C2 Probe ②a + ②b 结果（2026-12-15；②b2 触发 15018 后按护栏停手）

> 状态：②a 重跑 `C2G2A2` 完成（45/45 有效，dmax=0）；②b 分两批完成 `C2G2B11`（33 点，PASS）
> 与 `C2G2B21`（66 点，FR 完整但出现 6 点 `15018`，guard 按“状态非 0/15017 即停”判 FAIL）。
> **已在 ②b2 后停手，未跑 ③a/③b、未重试**；等 planner 复核 ② 结果与 15018/divergence 后再定下一步。

## 1. 探针与文件

- ②a：`C2G2A2/C2G2A2T`，FR `grid2/raw/C2G2A2.txt`；②b1：`C2G2B11/C2G2B11T`，FR `grid2/raw/C2G2B11.txt`；
  ②b2：`C2G2B21/C2G2B21T`，FR `grid2/raw/C2G2B21.txt`。
- 每点快照 diff：`grid2/snapshots/<prog>_points.json`（每点 `dmax_deg` 全 0）；
- 批次 pre/post 快照 diff：`grid2/snapshots/<prog>_{pre,post,diff}.json`（三批 `changed_count=0`）。
- 合并结果：`grid2/analysis/grid2_results.json` / `.csv`、`grid2_matrix.txt`。
- 备注：首次 ②a `C2G2A` 因 KL 第 375 行 `jp`/`cst_ok` 未初始化触发 `INTP-311`，无 FR；修复后新程序 `C2G2A2` 一次成功。`C2G2A2` 的 guard 日志末尾 `RESULT: FAIL` 是 guard 的 dmax 正则把 `0.00000E+00end` 末尾 e 也吞了，离线修正正则后重解析原 FR 得 45/45 点、dmax 全 0、状态均 0/15017；**未重跑 ②a**。

## 2. ②a 单轴饱和结果（C2G2A2，45 点）

- 基线 `B0=[0,20,20,0,30,0]`、`B1=[0,0,0,0,0,0]`、`B2=[0,20,20,0,0,0]` 均 `inr=1,s=0`。
- 固定其余轴于 B0：
  - J1 `[-170,-113.3,-56.7,0,56.7,113.3,170]`：7/7 全 ACCEPT；
  - J4 `[-190..190]`、J5 `[-120..120]`、J6 `[-360..360]`：7/7 全 ACCEPT；
  - J2：`[-66,-38.3,-10.7,17,44.7]` ACCEPT，`72.3/100` REJECT ⇒ 阈值在 (44.7,72.3)；
  - J3：`-139.79/-75.84` REJECT，`-11.89/52.07/116.03` ACCEPT，`179.99/244` REJECT ⇒ 下阈值在 (−75.84,−11.89)，上阈值在 (116.03,179.99)。
- 说明隐藏约束不是纯单轴限位，而主要在 J2/J3（即使单轴变化也受基线 J2=20/J3=20 影响）。

## 3. ②b J2×J3 网格（99 点）结果

四类：`ACCEPT`=(inr=1,s=0)，`REJECT`=(inr=0,s=15017)，`DIVERGE`=(inr=0,s=0)，`STATUS_15018`=(inr=0,s=15018)。

```text
J2\J3 -139.79    -100     -60     -20      20      60     100     120     160     200     244
  -66 DIVERGE  REJECT  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT  REJECT  ACCEPT
  -45 DIVERGE  REJECT  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT
  -25  REJECT  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT
    0  REJECT  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT  REJECT
   25  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT  REJECT  REJECT
   50  REJECT  REJECT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  ACCEPT  REJECT  REJECT STATUS_15018
   70  REJECT  ACCEPT  ACCEPT  REJECT  REJECT  ACCEPT  ACCEPT  REJECT  REJECT  REJECT STATUS_15018
   85  REJECT  ACCEPT  ACCEPT  REJECT  REJECT  ACCEPT  REJECT  REJECT  REJECT STATUS_15018 STATUS_15018
  100  REJECT  ACCEPT  ACCEPT  REJECT  REJECT  ACCEPT  REJECT  REJECT  REJECT STATUS_15018 STATUS_15018
```

- 汇总：ACCEPT 85 / REJECT 51 / **DIVERGE 2** / **STATUS_15018 6**（全部 144 点 cnv=0、dmax=0、批次快照 diff=0）。
- DIVERGE 2 点（②b1）：`(J2,J3)=(-66,-139.79)`、`(-45,-139.79)`，都是 `J_IN_RANGE=0` 而 `CHECK_EPOS(JOINTPOS)=0`，与 R356/R428 同类分歧在网格中出现。
- STATUS_15018 6 点（②b2）：`(50,244),(70,244),(85,200),(85,244),(100,200),(100,244)`，全部 `inr=0`。
- **PLANNER 定性（2026-12-15）**：15018 既不算 ACCEPT 也不算 REJECT，记为**未判定边界 / 高角禁区**，**不计入通过率**，待真机或放宽模型复核；离线图见 `grid2/analysis/j2_j3_outcome_map.png` 与 [`docs/c2-grid2-chart-and-3a-results-2026-12-15.md`](c2-grid2-chart-and-3a-results-2026-12-15.md)。
- guard 在 ②b2 因这 6 点状态不在 `{0,15017}` 判 FAIL；按已批计划“状态非 0 或 15017 即停”**停止，未执行 ③a/③b，未重试**。

## 4. 状态恢复

- 三批均恢复 review table、`$RMT_MASTER` 原值 2、`$KAREL_ENB=1` 并读回；lease 自动释放（`cindy-c2-grid2`），
  ERRACT 为空、CURPOS `[0,0,0,0,0,0]`、PRGSTATE 程序 ABORTED；零运动、无 power-cycle、未改数据/`$SOFT_LIM`。
