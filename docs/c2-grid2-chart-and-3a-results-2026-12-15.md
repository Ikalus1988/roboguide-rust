# ②b 离线图/分界判读 + ③a 收窄结果（2026-12-15）

> ②b 图：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\grid2\analysis\j2_j3_outcome_map.png`；
> 数据：`...\grid2\analysis\grid2_results.json`、`grid2_matrix.txt`、`boundary_analysis.md`。
> ③a FR：`D:\roboguide-rust-data\rg-probes\2026-12-15\c2_static\grid2\raw\C2DV3C.txt`。
> 本轮只做离线图分析 + ③a 一次 RUN；**未跑 ③b**（阈值未达，直接回传未决）。

## 1. ②b J2×J3 结果图与分界事实

图例：`A`=ACCEPT(`inr=1,s=0`)、`R`=REJECT(`inr=0,s=15017`)、`D`=DIVERGE(`inr=0,s=0`)、`X`=STATUS_15018。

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

- 主 ACCEPT 带不是单一直线：J2≤0 时主要在 J3≈20..160/200；J2=25..50 扩展到 J3≈-60..120；J2≥70 时主带缩到 J3≈60..100，并在 J3=-100..-60 另有一个 ACCEPT 小瓣，J3=-20..20 出现 REJECT 谷。
- 右上高角区：J2=85/100 在 J3=200/244、J2=50/70 在 J3=244 出现 15018（X，未判定边界/高角禁区，不计入通过率）。
- 左端 J3=-139.79：J2=-66/-45 为 DIVERGE（与 R356/R428 同类），J2≥-25 为 REJECT。
- 因此不能只用一个线性 J2+J3 窗拟合；需按 ③a 针对两个 DIVERGE 点局部扫 J3 邻域确认翻转形状。
- 注：J2=-66, J3=244 单点 ACCEPT（相邻 160/200 为 REJECT）是网格中的孤立点，需谨慎，不外推为连续区域。

- **6 个 15018 的定性（按 planner 拍板，2026-12-15）**：既不算 ACCEPT 也不算 REJECT，
  是控制器在 J2 50..100、J3 200/244 处的姿态校验拒绝计算（疑似超限或奇异）⇒ 记为
  **「未判定边界 / 高角禁区」**，**不计入通过率**，待真机或放宽模型复核。
- ②b 两个 DIVERGE 点 `(J2,J3)=(-66,-139.79)`、`(-45,-139.79)` 正好复现 R356/R428 的
  `J_IN_RANGE=0 / CHECK_EPOS(JOINTPOS)=0` 同类分歧。

## 2. ③a 收窄到两个 DIVERGE 点（C2DV3C，一次 RUN，24 点）

- 探针：`C2DV3C/C2DV3CT`；固定 J1=0,J4=0,J5=30,J6=0；J2=-66 与 -45；
  J3 邻域 `[-150,-145,-142,-141,-140.5,-140,-139.79,-139.5,-139,-138,-134,-130]`（每支 12 点，共 24 点）。
- 离线核对 KL：`jp=CURJPOS(0,0,1)` 初始化、`cst_ok=0` 初始化、`CNV_REL_JPOS(ra_t,jp,cst_ok)` 参数与行号、
  `FOR p=1 TO 24` 均通过；开跑前 lease free、ERRACT 空、CURPOS 0。
- FR：`grid2/raw/C2DV3C.txt`；结果：24/24 点 `cnv=0`、`dmax=0`、状态均 `inr=0`；
  - J2=-66：12/12 全部 **DIVERGE**（`s=0`，J3 -150..-130 全程未出现 REJECT 翻转）。
  - J2=-45：J3 -150..-138 共 10 点 **DIVERGE**；J3=-134/-130 共 2 点 **REJECT（s=15017）**。
- 预登记“清晰翻转”判据（`analysis/div3a_criteria.json`）：每支按 J3 升序，需在某一状态迁移两侧
  **各 ≥3 个连续相邻点同状态**，且迁移两点 J3 间隔 >0.1°（噪声带）。
  - J2=-66：无迁移 ⇒ 未达；J2=-45：DIVERGE→REJECT 的 REJECT 侧只有 2 点（<3）⇒ 未达。
  - **结论：threshold_met=false；按 planner 指示不升 ③b，直接回传未决**。

## 3. 每点/批次快照与状态恢复

- 每点：`grid2/snapshots/C2DV3C_points.json`（24 点 `dmax_deg=0`）；
- 批次：`grid2/snapshots/C2DV3C_{pre,post,diff}.json`（`changed_count=0`，pre/post vars+CURPOS 全等）；
- 结果汇总：`grid2/analysis/div3a_results.json`、`div3a_criteria.json`。
- `$RMT_MASTER` 2→1→2 读回、`$KAREL_ENB=1`、review table 恢复、lease `cindy-c2-div3c` guard finally 已释放；
  ERRACT 空、CURPOS `[0,0,0,0,0,0]`、PRGSTATE `C2DV3CT ABORTED`；零运动、未改数据/`$SOFT_LIM`。
