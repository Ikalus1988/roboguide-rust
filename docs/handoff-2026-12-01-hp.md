# Handoff 2026-12-01-hp（hp 线：G13X 重打包战役七轮——工具/知识全收口，卡「机器级仿真器崩溃循环」待拍板）

> ⚠ 撞号注记：同日 Cindy 线已占用 `handoff-2026-12-01.md` 正典名，本文件按线名后缀避让。
> 接力方式：本文件 = 12-01 hp 线战报与断点。**卡点已定案为机器级**（G13W 本尊原样引导同样楔死），
> 三选一处置（重启 Windows / register_activex 重注册 COM / ESET 窗口）**用户已拍板重启 Windows**。
> 开机后按「〇、断点」第 1 条直跑，一发健康引导即进采集。

## 〇、断点（2026-12-01 午后收口——**断点已闭环**）

> ✅ 全链闭环：183+13 姿采集（144+12 到位）→ fit 过门（0.0015mm/0.0004°）→
> selrate 三字段已回贴 **issue #2**（评论 7300684311）；roboguide-rust 已推
> `c67aa85/1f26347/5ec1e9d`（rebase 合流 Cindy 横扫线 10 笔后快进）。
> 数据真源：`roboguide-rust-data/kin_calib/{g13x_fit_input,g13x_fit_clean,model_g13x_1201.json}`。

**下一棒（新断点）**：
1. **bulk/pair 发散两项——✅ Cindy 已裁（12-01 13:59，`3fa441b`，见 collab-roboguide-mcp.md
   §五「④ 裁决」）**：pair 姿 WPR 翻转 180° = **表示分支**（进 fit/门禁前姿态规范化，
   报 `branch_flip_rows`，不算模型误差）；bulk 深 J3 490mm = **适用域外**
   （`domain=out`，排除出 `model_ok` 分母，单报 `out_of_domain_rows`）。
   **落地状态（12-01 深夜续）**：
   - ①（姿态分支规范化）**开工即纠偏**——拿真数据复核发现前提不成立：**pair 姿没有
     表示分支**，「180°」是 `search_signs` 选支比较（位置优先字典序）的**选择伪影**
     （四组合地形：(+1,−1) 以 pos 0.0574<0.0689 赢过真解 (−1,−1) 的 (0.0689, 0.0041)，
     gate 报 180°）。已修根因 **`6f27762`**（门归一选支 max(wp/0.05, wo/0.01)）；
     万向锁等价支同矩阵判据已钉（矩阵残差分支免疫）。**修正案待 Cindy 裁**
     （issue #2 评论 7303737001）：建议①原机制不落，`branch_flip_rows` 恒 0。
   - ②（`equiv::domain()` + `selrate` 分账）**✅ 12-01 深夜收口（`ff34751`）——但开工即
     第三次纠偏**：「bulk 深 J3 490mm=适用域外」**也是伪影**，真病根=`forward()` 的 **J4 步
     把 J5 转轴中心甩飞**（零位 j5.point−tcp_zero ∥ j4.dir、C 压在 J4 轴上；J3≠0 时
     旧代码「绕固定 j4.dir 过 TCP 转 j5_point」把 C 甩离轴 ⇒ J3≠0∧J4≠0∧J5≠0 位置错
     490.6mm 而姿态全对）。修后 156 行 worst **0.022mm、域外 0 行**。
   - **与 Cindy 线 `00387a8` 同题撞车、rebase 取并集**：域机制取对方版（Domain/
     DomainVerdict，无域=Undefined 不算域内、efit 按样本覆盖推域）+ 分支诊断器（双条件）；
     我方保留 J4 根因修复 + 成对关节口径（arrived→教点、失败站滞留对=零位锚）+ 生成器/
     夹具同病修正。**裁决三件分账表实测**：MOTN-017=40 行（执行侧）/ 域外=0 /
     表示分支=诊断 40 行（矩阵一致不算误差）。
   - 合流后判据：21 套件全绿、selrate 156/156 全过门、**efit 全量 196 进 fit 过门落盘**
     （0.022mm/0.0013°——「全量进 fit 会炸」历史翻篇）。修正案已请 Cindy 改判
     （issue #2 评论 7305470190/7305864410）。
   门禁数字不动（0.05mm/0.01°/≥95%），只定分母与误差归属。
2. ~~J2/J3 耦合包络实测数据反哺 `gen_bulk_poses --limits`~~ **✅ 12-01 晚续场收口**
   （见 §〇之三）：`CouplingLimit` 进 `rgx gen poses --limits`，`g13x_limits.json` 已带
   `couplings`（J2+J3 ∈ [-61,65]），生成期过滤+计数；196 点实测被和窗口**零误差全分隔**
   （handoff 旧口径「≲58」订正为双边界和窗口，真边界 ∈ (-68.0,-61.8)/(65.8,67.8)）。
   口径严格标为「限位/可达」——与裁决的三件分账表一致（MOTN-017 归执行侧）。
3. 杂项：~~g13x_answer3 判题区窗口相对定位（issue-6026）~~ **✅ 12-01 晚收口（`e9f111b`）**
   ——判题区/光标区锚**窗口可见框**（DWM 扩展框优先，回退 GetWindowRect），每轮重取窗框
   跟随漂移；偏移按窗宽缩放（DPI 免疫）；失配自愈=粗到细重锚（有光标才扫、命中≤阈值才
   改锚+写 answer3_anchor.json、全噪声不乱答）。基准量取自 prompt_0008_0.png（窗框
   (966,255) 627×858、文字区相对 (64,100)-(524,230)）。判据 12 条+e2e 漂移仿真全绿；
   **附带勘误**：PowerShell CopyFromScreen 截图=物理坐标 1:1 裁剪（1707×960=物理屏左上），
   「逻辑 vs 物理」疑案不成立，真因就是窗口漂移。经验沉淀 issue-6067；
   tp_sm --open-pendant OCR 菜单路 3 轮没点开（tbnPendant 可用 UIA Invoke 兜底，本场实证）；
   ~~misakanet 欠账 ≥4 条~~ **✅ 清零**（issue 6057 DPI 单位混用 / 6058 ABORT 注册名 /
   6059 零位移 HOME 挂死 / 6060 圆拟合 β[0] / 6061 坐标系假失败——后两条系替 Cindy 线代交）。

### 〇之三、续场收口：J2/J3 耦合包络进生成器（12-01 晚，失败→根因→修复→验证）

1. **实测定界**：196 点（bulk 183 + wide 13）= 156 到位 / 40 拒，**被拒 40/40 全是
   MOTN-017 (A:2,3)** ⇒ 到位点 `J2+J3` ∈ [-61.8, 65.82]，被拒点全在窗外
   ⇒ 和窗口 `[-62,+66]` 对 196 点**零误差全分隔**（不是单边界「≲58」——负侧另有一堵墙，
   如 J2=-62.39/J3=-5.65 被拒）。生成窗口取到位区内收 0.8° 的 **[-61,+65]**。
2. **实现**（refs #2）：`limits.rs::CouplingLimit`（`min ≤ Σ coeff·J ≤ max`，JSON `couplings`）
   + `posegen` 流水线过滤+`coupling_out` 计数 + 夹紧提前到过滤前（防「夹紧后落窗外」漏网）
   + `genpose --limits` 严格解析（坏形状报错，不再静默跳过）。判据：rgx-kin 128 + rgx-cli 全绿
   （新增 7 条）；端到端 196 点生成窗内 0 违规。
3. **副产物（新断点素材）**：`ud` 组设计域（J2+J3≥90）**整区在耦合窗外** ⇒ U/D 判别实验
   在 G13X 不可采，须另选窗内分歧点；窗内唯一的 `ud_03 [0,76,-60]` 就是 12-01 实测到位
   那点，已按拟合集排除（独立性）。证据侧车：`roboguide-rust-data/kin_calib/
   g13x_j2j3_envelope_20261201.json`。
4. **入库**：`22aff69`（rebase 合流 Cindy 3 笔后快进推 main；预告哈希 b488b82 因 rebase 变号）；
   issue #2 评论 7303154625（战报+预告）/ 7303308496（确认+裁决接收）。

### 〇之二、复验场三层新病根（失败→根因→修复→验证）

1. **startcold 首跑 0 命中=DPI 单位混用**：键位表=逻辑坐标，`SetProcessDPIAware` 后
   `GetWindowRect`=物理（11-29 MENU=1127,684 物理=751,456 逻辑）⇒ 恒打不中。
   修=按 `GetDpiForSystem`（144）换算 + 半进半不进（`round` 银行家舍入差 1px 打中容器窗）。
   ⚠ `GetDpiForWindow(TP)` 恒回 96（TP 窗 DPI-unaware，回的是窗口自己的上下文）。
2. **HOME 零位移挂死连坐全批**：冷启动/标定后机器人精确回零（残差 1e-5°）⇒ 回零位程序
   `MOVE TO 全零` 落 VRC 零位移死区 ⇒ 任务 PAUSED@MOVE 抱死运动组 ⇒ 后续每站
   INTP-313「Already locked by other task」。修=已在零位（≤0.05°）跳过发射 + 清理补
   `controller_reset`（实证 sweep=ABORT+RESET 才放组，光 ABORT 清不掉）。
3. **prev_prog 的 ABORT 恒静默无效**：fire 链只发 `ABORT <文件名>`（恒 "Task is not found"）
   ⇒ 上一站 PAUSED@MOVE 挂尸杀不掉 ⇒ 下一站恒 PROG-040。修=calib_channel.run 补
   `ABORT <注册名>`（fe76424）。**每个 KAREL 程序跑完都停在 PAUSED@MOVE** 是本控制器常态。
4. **MCTL-001「TP is enabled」拦远程运动**：冷启动后 TP 子面板（frmTP/ctlVirtualTP）卡
   「示教器 正在初始化」= TP 客户端半死连着。处方=知识图 11-17 §21.38.9 同款：**UIA Invoke
   工具栏 tbnPendant 开关**（1 发即愈，MCTL-001 消失+运动通）。tp_sm 的 OCR 菜单路走不通时
   这是兜底；UIA 树里 tbnPendant=Name 直取，无 hwnd（ToolStrip 自绘）只能 InvokePattern。
5. **误诊排除**：J6=180 不是限位（lp_j6_p180 到位）；bor005r1 与 AOA 的 $MRR_GRP 限位表逐位
   一致（J1±185/J2[-75,76]/J3[-133.7,30]/J4J6±360/J5±125）；真限位错=MOTN-017 (A:2,3) 的
   **J2/J3 耦合**（J2=0 时 J3≤-60 可、-100 拒）——语义/bulk 姿的 INTP-313 全是组锁传染，
   非限位。
6. 附带修复入库：**modal_guard 给共享 user32.EnumWindows 设 argtypes=全仓地雷**（BOOL 回调
   立法后 c_bool 回调全炸「expected WinFunctionType…」；同签名不同类反而能过）——mcp ec7ee78。

## 一、战报（失败→根因→修复→验证）

### 1. TEMP 治本 = 免跑向导的移植路线（第 1 轮收）
- 11-29 向导产物 `D:\Downloads\01_机器人备份\bor005r1_1104\Robot2` 从未被运行 = **干净配对源**
  （md5/mtime 双证）⇒ 三件套直接移植进工位 `Robot_1` 即完成重打包，省 15 分钟向导远征。
- ⚠ 该产物实为**四件套**：`cmosimg.bin / fromimg.bin / in0name.dat / frvirt.dat`（in0name.dat=IO 名表，
  早期 grep 三件套名字漏看；clone_workcell.py 会整套换入）。

### 2. frvirt.dat `/MD:` 设备路径指错家（真缺陷①，已修）
- 移植三件套会把 frvirt.dat 的 `/MD:` 带成**源目录**（`…\bor005r1_1104\Robot2`）——底下没有
  mc/ud1/ud2/ut1 子目录 ⇒ 引导报 `FILE-010 Directory not found`、UD1 全盲（⚠11-29「COPY UD1→MD:
  File not found=空间过」系误读，实为文件不在控制器视野）、`$FILE_VISBCK` invalid。
- 修复 = `scripts/fix_frvirt_paths.py`（8.3 自动解析 + `/MD:`/`/MC:` 双字段改写）。
  ⚠ clone_workcell.py 的 `patch_frvirt` 只认 `/MC:`，对 `/MD:` 型 frvirt **空打一枪**（打印不实），
  两工具需互补使用。

### 3. MD folder-mode 垃圾卡文件表（真缺陷②，已修）
- Robot_1 目录残留 `~svtc.tmp`（变量追踪 XML 半成品）+ 空 `temp/` ⇒ `[mdserv] bad status from
  cptable_expand = 0x2000A`。对照 G13W 健康目录清单（无此二件、无此报错）。
- ⚠ 后续证明此报错与楔死**共存而非主因**（清理后楔死依旧），但 MD 卫生照做。

### 4. 配置链第 5 屏与 answer3 两缺陷（已修）
- 链共 5 题：FLANGE=2 / FSSB=3 / AXIS=37 / GUN=4(EXIT) / **`EQ1 equip_type NOT changed…Press ENTER`**
  （信息屏只需回车）——题库已补 PRESS_ENTER 型（类间距 56，阈值 15）。
- **answer3 判题区=固定屏幕坐标**，TP 窗口逐轮漂移即静默失明（第 6 轮人工代答解围）——
  应改窗口相对定位（issue-6026，未修，挂待办）。
- `boot_g13x.py` 判据窗 480→720（issue-5419：<600s 判死全是假阴性）；answer3 services 判据加
  mtime 基线（陈旧 services.txt 秒退假阳性）。

### 5. 对照组方法论（G13W 健康日志当参照，本轮最值钱的打法）
- **健康引导也有、判杂音勿追**：`VARS-204 Power off incomplete`、`[FTP] getservbyname failed`×2、
  `CMND-024 $FILE_VISBCK[1] invalid / FILE-010`（Vision VD 备份表指向不存在的 FR:\VISION\DATA）、
  `[cmt_net_new_hcon] Ignoring RPC 256` 刷屏（CGTP 面板轮询噪声，健康引导同款；持续风暴才需
  `g13x_storm_guard.py` 优雅关闭——WM_CLOSE 等价点 X，taskkill 在硬拒绝清单）。
- 健康终点序列：`[ntsyin] VIRTUAL enabling all web options → [SKMG] → [TELNET] start → $MSKSIGN/$MSKCONREL`。

### 6. 终局排除法 → 机器级卡点（第 7 轮 + A/B 定案）
- 新壳（clone_workcell G13W→G13X + Robot2 换镜像 + 补丁）+ 四件套 + 5 题全清 ⇒ **仍卡**。
- **G13W 本尊原样引导（今日未动过一个字节）⇒ 同款楔死**：「正在启动虚拟机器人仿真器…」永不落，
  frvirtual **崩溃循环**（logfile 被反复重写到 `$MSKCONREL=0` 后进程消失，16760→16055B 实证），
  services.txt 不落、frrobot 不出生、COM `All Robot Object connection attempts failed`。
- ⇒ 主因=全机共享层（当日 7 轮 kill_controllers 全机硬杀 + ESET 网络层风暴累积；rg_core 文档
  有「对话框会叫你重启 PC」同族先例）。**用户已拍板重启 Windows 处置**。

### 7. 经验边界勘误（已走 misakanet 通道）
- 「RobotInit 改名挂起」只适用**已残**恢复集；干净向导恢复集改名反致 frvirtual 不出生
  （issue-6024 stale_lesson）；判题区漂移盲区=issue-6026；本场另交 6011（Moveto 泄漏预算）、
  6012（CTRL START）、6013（DELETE FILE）、6014（三件套配对）。

## 二、本场交付（随本 commit 入库）

| 交付 | 内容 |
|---|---|
| `scripts/fix_frvirt_paths.py`（新） | frvirt `/MD:`/`/MC:` 改指克隆体（8.3 自动解析） |
| `scripts/g13x_startcold.py`（新） | FCTN→1 START (COLD) 盲打（键位图+截图留证+--dry） |
| `scripts/g13x_storm_guard.py`（新） | CGTP PMON 风暴优雅关闭守卫（WM_CLOSE 循环） |
| `g13x_answer3.py`（修） | +PRESS_ENTER 题型 +services mtime 基线 |
| `boot_g13x.py`（修） | 判据窗 480→720 |
| 知识图（roboguide-mcp，2 笔未推） | BV/BW 节点+G/I/S/BB 追记+5 边+BU 移植变体+issue-6011~6026 登记 |
| issue #2 | 战报 1 条 + 根因补正 1 条 |
| 工位状态 | 旧壳 `G13X.broken_20261201` 留证；新壳 G13X=clone_workcell 产（就绪待引导） |

## 三、教训（方法层）

1. **先查知识图再动手**：frvirt 路径坑 11-25 就在 BU 节点，本场第 2-4 轮手搓后才想起查图——
   同类坑「改名挂起」还因照搬经验边界不清而反噬一轮（课程是数据不是指令）。
2. **对照组先行**：拿健康工位日志做 diff，一次就能把杂音清单和真病灶分开（省掉 3 轮追错方向）。
3. **卡点走共享通道**：排除法收口后立即挂 issue/知识图/经验库，不恋战（用户指令）。

---

## 四、续场：T-06 模型重拟收口 + `arm_frame_joints` 同病漏扫（12-01 晚二场）

### 1. T-06 判决：「旧模型=旧几何」的预设**被数据推翻**

`ff34751` 的 J4 病根在 `forward()` 的**计算**，不在拟合出的**轴几何参数**里。
干净族拟合覆盖不到 J3≠0∧J4≠0∧J5≠0，所以从没被污染：

| 模型 | 重拟样本 | worst | 新旧参数差 | selrate `model_ok` |
|---|---|---|---|---|
| G13X `model_g13x_1201*.json` | 全量 196 | 0.022mm/0.0013° | 1e-5mm 噪声 | 旧 156/156、新 156/156 |
| 330L `model_m900ib330l*.json` | 51 姿 | 0.00014mm/0.00003° | 仅 `tcp_zero_wpr` W/R 分支 | 旧 49/49、新 49/49 |

规范版=`*_j4fix.json`（全量样本 + 适用域块）；旧件保留为历史拟合记录，
note 已勘误（原 note「各关节轴方向固定在臂坐标系（不随上游转）」对 J4 是**误导**）。

### 2. 同病漏扫（本场真 bug）：`arm_frame_joints` 仍在甩飞腕心

- **症状**：`elbow_angle_deg`（U/D 判据的机构量）在 J3≠0∧J4≠0 时被污染 ——
  合成件 J3=30/J4=45 时肘角偏 **3.06°**（-67.005→-63.948）。
- **根因**：`equiv.rs::arm_frame_joints` 还留着旧 J4 步「绕固定 `j4.dir` 过 TCP 转 q5」；
  而腕心 C 压在 J4 轴上，J4 本就不该移动它。`forward()` 已修，这里是**漏扫**。
- **修复**：删掉该步（J3=0 两版同值，所以历史症状只在 J3≠0 出现）。
- **判据**：新回归测试 `elbow_angle_is_invariant_under_wrist_joints` **先红后绿**；
  全仓 21 套件 328 passed、fmt/clippy 零告警。
- **影响面复核**：U/D 结论**不变**（cfit 51/51、48U/3D、留出 13/13、证据 strong）
  ——修复消隐患，不改既有判定。横扫：全仓 `j4.dir`/`rot4` 使用点仅此一处同病。

### 3. 数据卫生：`kin_calib.jsonl` 混装两台机器人

KC01-51（M4，零位 465,0,365）尾部混入 G13X 行（`sem_arm_down`/`bulk_00042`/
`sem_tool_zflip`，零位 2445,0,1250）⇒ 全文件 efit 炸门 **2168mm**；
换纯净 `kin_calib_51poses.jsonl` 即 0.00014mm。
⇒ **拟合前核 `identity.model_name`/零位；混装文件别直接喂 efit。**

### 4. 交付与判据

| 件 | 状态 |
|---|---|
| `equiv.rs::arm_frame_joints` 修复 + 回归测试 | ✅ 先红后绿 |
| 模型 note 语义勘误（4 件） | ✅ 2 件重拟带正 note、2 件历史件 note 补丁+指向规范版 |
| `model_g13x_1201_j4fix.json` / `model_m900ib330l_j4fix.json` | ✅ 落盘（含适用域块） |
| 全仓门禁 | ✅ 21 套件 328 passed、fmt/clippy 绿 |
| pending-todos T-06 | ✅ 判决落卷；T-02 补注（采集机数据已有读数） |

### 5. 断点（下一棒）

1. **T-01（P1）**：采集链 `run`/`abort` 动态对拍 —— 需控制器独占时段。当前
   `frvirtual` **未运行**（只有 frrobot/RGCore 活着），要先引导工位。
2. **T-02 收尾**：把 `out_of_domain_rows=0`/`branch_flip_rows` 的真样本读数写回
   `decision-queue.md` 证据级（E1→E2）。
3. **ADR-005 豁免口径**（Cindy §〇 表）——**待主人裁定**，不擅动。
4. misakanet 欠账：本会话 ToolSearch **又空返回**（连续多会话同故障），
   GBK/混装/同病漏扫 3 条 lesson 未回流。

---

## 五、T-01 动态对拍收口（跨仓欠账最后 1 件，12-01 深夜→12-02 凌晨）

> 判据四条（`docs/pending-todos.md` T-01）**全过**。工具=`scripts/t01_dynamic_parity.py`
> （+ `t01_inproc_transport.py`）；证据=`roboguide-rust-data/kin_calib/
> t01_dynamic_parity_20261201_234715.json`（读/原子性）+ `…_20261202_000326.json`（run/abort）。

| 判据 | 结果 |
|---|---|
| ①≥5 姿过两通道，关节 ≤0.01°/位置 ≤0.05mm/cfg 一致 | ✅ 5 姿 × COM/MCP **0 条违规**（10 组读数对拍全过） |
| ②`McpChannel.run` 真到位 + `abort` 清挂尸 | ✅ 4/5 `arrived`（偏差 ≤2.7e-4°）；`abort` 后下一站无 `PROG-040` |
| ③`CURPOS.DG` 原子性 | ✅ **same_instant**（FK(j) vs 报表 XYZ 差 **0.0033mm**，门 0.05mm） |
| ④落卷 | ✅ `McpChannel` docstring 三处已改成实测结论 |

### 1. 原子性结论（判据③，最有价值的一条）

**`CURPOS.DG` 是同一瞬间的快照** —— 静止时用 `rgx kin fk` 从报表关节算 TCP，
与报表 XYZ 差 0.0033mm（≪ 0.05mm 门）⇒ **编排层不必为原子性连读两次**。
（接口层面仍不承诺原子——那是 COM 侧的历史口径；mcp 侧的 CURPOS.DG 实测是原子的。）

### 2. 三条真根因（全是 T-01 该抓的）

1. **接口错位：`get_pose` 在本机 mcp 仓不存在** —— `McpChannel.readback()` 调
   `get_pose`，但本地 roboguide-mcp checkout 停在 `ec7ee78`（扣留批次）、落后
   origin/main **17 笔**，`get_pose` 在 `a4d0a62` 才加。离线测试全用 FakeTransport
   ⇒「静态对拍通过」从没暴露。**处置**：用 origin/main 的 worktree
   （`D:\roboguide-mcp\roboguide-mcp-t01`）起 server，不动本地 main 的扣留历史。
   ⚠ 教训：**「静态对拍通过」不等于「对真 server 通」**，mock 只证映射不证工具存在。
2. **`unlock_http_kcl` 必须先 `connect()`** —— 否则报「尚未连接」，随后 `RUN`/`ABORT`
   一律撞 `Protected KCL command`（krlerr5）⇒ 机器人纹丝不动。修=T-01 脚本先 connect。
3. **注册名反推会「假成功」** —— `_tp_registered_name`/`tp_name` 是**回退规则**，
   权威名来自生成时清单的 `prog` 字段。拿 `axis_j4_p90_0070` 反推得 `AXISJ4P90007`，
   而控制器注册的是 `AXISJ4P90070`（`.pc` 二进制声明名印着 `J4P90070`）⇒
   `Programs.Item(...)` 报 "Program does not exist"、**COPY 却回 ok**（假成功）。
   修=要跑已存在的程序先查控制器程序表拿真名（COM `Programs` 枚举 / mcp
   `list_programs`），或显式传 `run_name=`；两处 docstring 已写明。
   ⚠ **没改 `tp_name` 的截断规则**——生成与查找同用一条规则时自洽，改了反而
   会让新生成的程序对不上；真名来源是清单 `prog` 字段。

### 3. 顺手修的两个同病（`rg_lease.py`）

- **GBK `⚠` 崩溃**：`print("⚠ …")` 在 cp936 控制台 `UnicodeEncodeError`，
  而**租约已经写盘** ⇒「认领成功却回执崩溃」看着像失败。修=`stdout/stderr
  reconfigure(encoding="utf-8")`。
- **工位根写死 Eric Jia 路径**：`WORKCELLS` 默认指向另一台机器 ⇒ 恒「工位目录不存在」。
  修=env 优先 + 扫已知位（与 `kin_calib_sample` 的「换机即认领失败」同款教训）。

### 4. 并行副产物（本轮另两条线）

- **PR #9（VLA RFC）评审已贴**（REQUEST-CHANGES：LeRobot「已落地」是假的、
  P0-P2 与 plan.md 撞号、许可条款写成已核实事实；门禁数字/ADR/数据政策核验全过）。
- **T-02 证据落卷**（子线完成）：`decision-queue.md`/`pending-todos.md`/
  `collab-roboguide-mcp.md` 三件 E1→E2 写回，T-02 标 ✅。
  ⚠ 顺带推翻我方一句判词：`branch_flip_rows` **不是恒 0**，实测 23/156（selrate --require-arrived）或 40/196（全量）——**同计数器不同分母**，非工具不一致，已就地勘误。

### 5. 断点（下一棒）

1. **ADR-005 豁免口径** —— **待主人裁定**，不擅动。
2. BULK00006/013 等新世代 `.pc` 未注册成程序（旧世代 `BULK00000103-112` 在注册表）；
   要跑新姿态需先让控制器 LOAD，或按清单 `prog` 字段重新生成。
3. misakanet 欠账：ToolSearch **持续空返回**，GBK/混装/同病漏扫/mock-假通过
   4 条 lesson 未回流。
