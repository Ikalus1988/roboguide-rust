# 误差带说明与已知偏差清单（G3.5 草稿）

> G3.5「判据表 + 误差带说明 + 已知偏差清单（选项矩阵/MEMO 边界）」的草稿：判据真源仍是
> [acceptance-gates.md](acceptance-gates.md)，本文只汇总口径、误差带与偏差来源，不新立判据。

## 一、输出 × 误差带

| 量 | 当前带（门禁 / 已实测本底） | 出处（文档 + 判据） | 状态 |
|---|---|---|---|
| 关节角序列 | 逐点 ≤0.1°；管道自检恰好 0（`selfcheck` 5/5，`max_joint_dev=0.000000`）；S4 落点复验 \|Δj\|≤0.005° | golden-schema.md「差分容差」/ G3.2；g15-verdict.md §一 / G1.5；handoff-2026-11-26.md §四.2 | 未校准（管道已校准，模型未校准） |
| TCP 位置 | 轨迹 ≤1mm（G3.2）；FK 单独 ≤0.05mm（G3.1，未验）；另设 CNT 混合段单列误差带 | acceptance-gates.md G3.1/G3.2；golden-schema.md | 未校准 |
| TCP 姿态 | 轨迹层无独立姿态门，暂以 G3.1 姿态 ≤0.01° 代理；比较走旋转矩阵测地角，不吃 WPR 数值差 | acceptance-gates.md G3.1；scripts/g31_diff.py 口径注释 | 未校准（且存在 W/R 分支翻转：P 夹在 [-90,90]，翻转实测在 (J3=-30,J5=30)→(J3=-30,J5=60) 之间，见 handoff-2026-11-26.md §四.2） |
| 节拍（总计） | 逐程序 ≤7%，搬运类目标 ≤3% | acceptance-gates.md G3.3；golden-schema.md | 未建模（速度包络缺，见 D5） |
| 节拍（分段） | 不设门，只记 `max_segment_delta_pct` 供参考 | golden-schema.md「差分容差」 | 未建模（同上） |
| 碰撞间隙 | 1mm 边界三连钉死：0.999mm→碰撞、恰好 1.0mm→不碰撞、1.001mm→不碰撞；穷举 20 表面用例 20/20 + 第21组整体包含（interference）、实时模式无漏报 | acceptance-gates.md G2.1；handoff-2026-11-26.md §六.1 | 已校准（合成用例）；本体网格未建模（见 D6） |
| 解析结果（.ls/.tp 往返） | 语句级 100% 对拍：`crosscheck` 1162/1162 mismatch=0（deferred=290（2026-12-02：+5 行新增 deferred 选项差异（tpLs oracle 整条吞 DB 尾巴，退化侧无任何占位 token；签名锚在原生侧 DB 尾巴形态，见 ls.rs::options_swallow_db_tail）——**5 行本已因跨形态位置差异在 deferred 桶内，桶计数不变 290**，mismatch 仍 0。PTH 已 typed（21 行真实语料）。⚠ 教训：桶计数不等于影响行数——「+N 归 deferred」这类判据要按**逐行 diff** 判，不能按桶数判（issue-6107）。）。2026-12-02：+19 行归 deferred（tpLs oracle 吞 search 尾巴后的选项，退化侧无占位 token）；mismatch 仍 0。RTCP 已 typed（14,056 行真实语料）。）、`tpcheck` 527/527、`tpbytes` 9842 位置 bad=0、`roundtrip` 4122 文件字节往返 OK | acceptance-gates.md G1.1/G1.2；handoff-2026-11-24.md §六.1 | 已校准（可比面）；deferred 属 tpLs 占位/跨形态/吞尾天花板 |
| 时间栅格（对拍口径） | 插值对齐（在 a 的栅格上对 b 线性插值）；b 缺覆盖或空洞 >250ms 记 violation | golden-schema.md；crates/rgx-drive/src/golden.rs 默认 `max_gap_ms=250` | 已校准（管道）；采集本底 ~4–5Hz（200–250ms/点），<200ms 转移带不可分辨（g15-verdict.md §三） |

## 二、已知偏差清单

| # | 未建模 / 未校准项 | 仓库内实测事实 | 影响哪个判据 | 后果 → 解锁条件 |
|---|---|---|---|---|
| D1 | FK 与 ROBOGUIDE 未校准 | S4 数据集 42/42 arrival-verified（\|Δj\|≤0.005°，双格式 f2≡f6）；`kin fk --json` / `kin trace` 恒带 `"calibrated": false` + `calibration_note`；`scripts/g31_diff.py` 已就位但全量误差签名未收敛 | G3.1（位置 0.05mm / 姿态 0.01°）、G3.2 的 TCP 分量 | 后果：所有 FK 输出只能当「未校准估算」，不得当 G3.1 证据 → 解锁：M-900iB 组合规则定案后跑 `g31_diff.py` 全量 42 姿 ≤ 门（kin-model.md §4「校准方法（S4）」；handoff-2026-11-26.md §三.1/§四.3） |
| D2 | M-900iB 的 `-3d.def` 不是运动学 | J4/J6 轴都穿过 TCP（`KC15/KC17`、`KC23/KC25` 的 TCP 逐位不变 `(465, 0, 365)`），而 def 里 Axis4 在 `x=470`、Axis5/Axis6 在 `x=2175`，**相距 1705mm**；J5 拟合圆 r=79.96mm、圆心 (385.04, 364.96)；J2 四姿姿态变化恒 0°、TCP 走 r=330.02mm 圆、圆心 (465, 35)；整族拟合残差 J1/J4/J6 = 0.00mm，J3 = 45.6/88.0mm、J5 = 8.8/16.9mm | G3.1、G3.2、G3.4（语料横扫「解析+FK 全通过」）、`rgx plan`/`kin trace` 的 TCP 序列 | 后果：def 给不出该机型运动学，调符号/顺序修不好 → 解锁：按 4-bar 杆件几何建（需 rod 铰点，def 只给 CAD 摆放）或用 S4 反解一台等效模型（`scripts/kin_probe.py` 单轴事实表），见 kin-model.md §3.5、handoff-2026-11-26.md §五 |
| D3 | 平行连杆 J2/J3 耦合未建模 | `ParallelLink` 只在 `Chain::unmodeled` 里点名，未进合成；M-10iA 系列 J3↔J2 耦合；M-900iB 的 J2 实测为平移型（姿态 0、位置走 r=330 圆）；语料侧扫描「ParallelLink 未建模 ×3」 | G3.1/G3.2 的关节→TCP 传递、G3.3（联动段时长） | 后果：耦合段 FK 结构性失配，误差不能算在单轴上 → 解锁：S4 平行连杆标定（J2/J3 联动几只点补耦合项，handoff-2026-11-26.md §三.1②） |
| D4 | CNT 转角混合未建模 | `rgx-kin::traj` 默认 `CntPolicy::Reject` 直接报错（`CntNeedsBlendModel`）；显式 `--cnt stop` 才按 FINE 采样，且每个样本带 `blend_ignored=true`，落卷必须写明 | G3.2 的「CNT 混合段单列误差带」（v1 暂不区分）、G3.3 | 后果：CNT 段轨迹/节拍偏差混进 FINE 口径，误差带不可用 → 解锁：速度包络 + 混合模型；在此之前以 `blend_ignored` / deferred 计数单列，不冒充通过（crates/rgx-kin/src/traj.rs 模块注释；acceptance-gates.md G3.2） |
| D5 | 速度包络未建模 | J 运动是 `%` 速度口径，`rgx-kin::traj` 只接受「秒」；`rgx plan`/`kin traj` 对 `%` 直接报「需要速度包络（G3.3）才能换算成时长」，只能 `--assume-seconds <d>` 按每段固定时长采样并在输出里标注是假设 | G3.3（总计/分段节拍）、G1.5 差分的时间栅格 | 后果：节拍输出只能是假定时长的估算，不能与 Profiler 争权威 → 解锁：速度包络 + ACC/CNT 混合模型（plan.md P3.1；crates/rgx-cli/src/main.rs `moves_from_ls` 错误文案） |
| D6 | TCP 碰撞只查刀尖标记，不查本体网格 | `rgx plan --obstacle` 的碰撞对象是 **TCP 标记八面体**（`--tcp-radius` 默认 20mm），tri-tri 窄相 + `interference` 包含判定；`.csb` 机器人本体未解析、无连杆网格库；G2.1 的 20 表面用例 20/20 + 第21组整体包含是构造用例。**障碍物侧已支持 STL/OBJ 导入**（`rgx-geom::import`，二进制/ASCII STL 自动判别 + 长度交叉校验、OBJ 多边形扇形三角化、退化三角形显式处理） | G2.1（碰撞判对）、G2.2（可达性）、G3.5 选项矩阵 | 后果：只覆盖刀尖路径撞障碍物，覆盖不了本体/推杆/夹具自碰撞 → 解锁：连杆网格**几何**已有进口（从 ROBOGUIDE 导出连杆 STL 即可），缺的是「连杆网格 ↔ 关节」的绑定与 `.csb` 私有格式（可选）；在此之前结论必须标「仅刀尖」 |
| D7 | 姿态分支与旋转轴口径未校准 | `PxyzRxyzIndex=1` 一律 `FkError::UnsupportedRotationIndex`（本机 4 台解析失败里 3 台是它）；`Pose::from_mat4` 现按 \|P\|≤90 分支出 WPR，实测 P 被夹在 [-90,90]，真分支翻转在 (J3=-30,J5=30)→(J3=-30,J5=60) 之间（W/R 翻 180°） | G3.1 姿态、G3.2 TCP | 后果：分支翻转会伪装成大幅姿态错，WPR 数值差不可直接当误差 → 解锁：S4 轴向标定（零位 + 单轴 ±30°/±60°）定符号与分支；对拍已改用旋转矩阵测地角（kin-model.md §4.1/§4.3；handoff-2026-11-26.md §二、§四.2） |
| D8 | 帧上下文（$UTOOL/$MNUFRAME）不可读 | COM 属性无 UToolNum、VMIP_READVA/9000 RPC 全超时，`frame_ctx=null`；FK 暂假定「法兰在基座」（UT=0），靠零位锚点几何反证 | G3.1、G3.2（工具偏置会整体平移 TCP） | 后果：若真实 UT≠0，TCP 误差带整体偏置而非随机散布 → 解锁：FK(零位) 与实测 `(465, 0, 365)` 合则假定成立；不合再追读通道（handoff-2026-11-26.md §四.2 待办 2、§四.3） |
| D9 | 关节限位数据未入库 | 机制已备：`rgx-kin::limits`（JSON 表，机型名归一化、表里没有就报错不回落）+ `rgx reach --limits-file` + `LIMIT` 判定；IK 收敛解已归一化到 (−180,180]，多圈解不再污染输出。**限位数值本身是机型数据（FANUC 手册/`$PARAM_GROUP`），仓库只有合成夹具表** | G3.1（IK 选解一致率）、G2.2（可达性）、`rgx plan`/`selfcheck` 的关节序列 | 后果：未给限位表时 `OK` 只代表「位姿可达」，不代表真机能执行 → 解锁：各机型限位表（手册号写 `source`）+ 构型映射（S4） |
| D10 | 凸包穿透深度（`ConvexPolyhedron` 近似）**不进任何判据** | 2026-12-02 评估（T-05）：**深度根本不是门** —— G2.1 纯二值「碰撞判对」，`acceptance-gates.md`/`error-bands.md` 原零处提穿透；ADR-004①「自研给判据、parry 给连续量」。**真实连杆网格不存在**（`robot_lib/` 只有 `.def`，夹具全是合成凸体）⇒ 20 表面用例 20/20 + 第21组整体包含对凹度零证据。误差**单向**：mesh ⊆ hull ⇒ MTD(hull) ≥ MTD(mesh)，且会**凭空造出**穿透（障碍物合法地待在叉形耳之间）。凹腔 10–50mm（浅槽）到数百 mm（叉/轭）= 1mm gap 容差的 **10¹–10³ 倍** | G2.1 **不受影响**（真网格二值判定不动）；任何「深度/严重度/安全裕度」类输出 | 后果：凸包深度只能当**标注清楚的、仅报告用的上界**，且必须在真网格二值判定已说「碰撞」之后才报；**绝不许**进门禁、PASS/FAIL 或 `validate_chunk` 判词 → 解锁（若将来要定量）：逐连杆 **V-HACD 凸分解**（深度=max over parts，误差降到分解粒度 ~mm 级）。**当前处置=不实现**，保持 `Separation::OverlappingNoDepth`（诚实的「深度不可用」优于错的数字） |

## 三、引用纪律

- **任何估算输出必须带误差带与口径标注**：节拍、轨迹、碰撞结论落卷时写明量、带、出处与
  假设（例：`--assume-seconds` 采样的节拍必须写「假定时长」；`--cnt stop` 必须写
  `blend_ignored`；`plan` 碰撞必须写「仅刀尖标记」）。
- **不与 FANUC 争 cycle time 权威性**：节拍输出一律标注估算口径与误差带（README.md 定位句；
  CLAUDE.md「命名与口径」同款），ROBOGUIDE/Profiler 在验收期是裁判（golden oracle）。
- **门禁判据只认 `DiffTolerances` 默认值**（关节 0.1°、节拍 7%、空洞 250ms，
  `crates/rgx-drive/src/golden.rs`）；CLI 可临时传容差，但那只算调试口径，不算判据。
- **可比面纪律**：不可比区（CNT 转移带、tpLs 占位、跨形态 joint-vs-xyz、采集空窗、
  tpLs 吞 search 尾巴后的选项——退化侧对被吞选项连占位 token 都没有）一律
  deferred 单列计数，既不冒充通过也不冒充失配（g15-verdict.md §三、acceptance-gates.md
  G1.1/G1.2）。吞尾行须逐行记 `native-only: [...]` 供审计
  （`ls.rs::options_swallow_native_only`，2026-12-02 裁定）。
- **未校准输出带机器可读标记**：`calibrated: false` + `calibration_note`；S4 差分脚本据此
  拒绝把输出当 G3.1 证据（kin-model.md §5）。

## 四、v0 模型误差带 / 免责（R1 首切片，2026-12-26）

> 本节只描述**新增离线模块**（`rgx-kin::envelope` / `rgx-kin::blend`）的 v0 口径与免责，
> 不改动任何门禁判据，也不把这里的数字当通过证据。

- **速度包络 = 恒速下界（标 `assumed`）**：`SpeedEnvelope::joint_move_seconds` 按
  `max_i |Δj_i| / (pct/100 · vmax_i)` 算的是一段 J 运动的**恒速**时长；真实控制器有加/减速
  （梯形速度曲线），**实际时长 ≥ 此下界**。所以该输出一律按 `assumed`（下界假设）标注，
  不能当真实节拍。速度值 `vmax_i` 属机型数据（手册/参数），仓库只做机制、不内置猜值。
- **CNT 半径 = 未校准占位（标 `uncalibrated: true`）**：`blend::LinearCntBlend` 的半径
  `radius = max_radius_mm · cnt/100` 只是占位曲线，`is_calibrated() == false`；真实需逐机型
  标定，落卷时报**区间**而非点值，并把 `uncalibrated: true` 写进输出。
- **禁写进 G3.3 / G3.2 通过计数**：本片（envelope 下界时长、blend 恒速几何时长）产出的
  任何数字都**不得**计入 G3.3（节拍）或 G3.2（轨迹）的通过数；它们是后续「速度包络 + ACC/
  CNT 混合模型」标定前的占位/下界，只能单列并标 `assumed` / `uncalibrated`。
- **只用合成常量**：本片单测与示例全部是合成常量，产线真源（厂商 def / 采样语料）不入库。

本文状态：草稿（2026-11-26），随 S4 校准数据更新
