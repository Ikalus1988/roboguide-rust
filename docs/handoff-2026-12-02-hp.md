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
