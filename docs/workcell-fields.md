# workcell 字段表 v0（G1.3 交付物）

侦察对象：ROBOGUIDE V9.40 工位目录（R558LAB 实证）。原则：**明文可读处直接改，
二进制处先勘定再动**；一切改写在克隆工位做（沙箱口径），活工位不动。

## 1. 工位目录契约

```
<Workcell Name>/
  *.frw              工位主文件（明文 XML！<WorkCell Version="6.4">）
  *.frx              索引缓存（0B 占位，可再生）
  Robot_1/           机器人目录（services.txt/控制器文件；RNPathName=.\Robot_1）
  RobotInit/         冷启动初始化区（楔死排查分层用）
  layout/Workcell N/ *.layout  布局 ASCII（对象/通道/坐标系/WList）
  SavePoints/ PowerData/ ReducerData/ DutyData/ VisionData/ VisionImage/
  MultiSync.bin      多机同步状态（二进制）
```

## 2. 位姿存储定位（R558LAB 实证）

### 2.1 用户坐标系 ⛔映射证伪（2026-11-23 终审）：.frw UserFrames ≠ 控制器帧表

`.frw` 内 `<UserFrames>` 段，每帧一条 XML 属性：

```xml
<UserFrame Name="UFrame5" ID="118" UFrameNum="5"
  FrameX="111.000" FrameY="222.000" FrameZ="333.000"
  FrameW="10.000" FrameP="20.000" FrameR="30.000"/>
```

- 六自由度 = XYZ（mm）+ WPR（deg），字符串小数 3 位。
- 未设置的帧无 FrameX..FrameR 属性（`.frw.save` 版可证：RG 保存时才回写值）。
- ~~`UFrameNum` = 控制器 `$UFRAME[n]` 下标~~ **❌ 2026-11-23 证伪**：`.frw`
  UserFrames 与控制器用户帧表**解耦**——控制器 `$MNUFRAME` 仅 9 槽（帧 10 起
  0x100018 越界）而 `.frw` 有 99 槽；控制器帧 1-9 全零 vs `.frw` UFrame1-4
  有真实坐标，加载零流。`UFrameNum` 只是工位侧编号。`ID` 是工位内部对象 id。
  **用户坐标系真源 = 控制器 `$MNUFRAME[组,帧]`**（读：`Rpc.read_var`
  `$MNUFRAME[1,n]` 回显 Group/Config/XYZ WPR；写：FRUIT .CM `SETVAR
  $MNUFRAME[k].$FIELD`，make_cm.py `user_frame` 段）。功能开关 `$USEUFRAME`
  （本机=TRUE）；`$MNUFRAMENUM` = 当前帧选择器。**控制器侧没有 `$UFRAME`
  这个名字**（840 变量目录在册的是 $MNUFRAME 族；0x100006=未知名）。
- **写方向也解耦（11-23 终审补全）**：KCL `SET VAR $MNUFRAME[1,5].X=111`
  写入实证（`Storage: SHADOW Access: RW : POSITION`，回读 111/222/333/10/20/30
  全中；FRUIT 的 `.POSITION.X` 长成员形态反而不认，短成员 `.X` 是正解），
  随后 RG 保存把 `.frw` **原样重写**（md5 不变）——控制器帧值不进 `.frw`。
  **双向零流定案：`.frw` UserFrames 与控制器帧表完全解耦。** 另证：RG
  序列化器同状态确定性重写（frw_crc E3 需要的同长度可重写性质成立）。
- **改写生效验证（已做，判负）**：外改 XML 破坏 `.frw` 内嵌校验和 → RG 拒绝
  完整加载（弹「工作单元文件的校验与不正确」模态框卡死引导），工位起不来、
  「生效」无从谈起。A/B 实锤与对撞证据见 §4.3。**外改路线的前置 = 破校验和
  （roboguide-mcp frw_crc.py issue #15，算法未破）**，或改走 RG 内部保存通道。

### 2.2 工具坐标系 UTOOL（EOATs 段）

`<EOATs><EOAT Name="Eoat1" ID="103" UToolNum="1" ...>`——UToolNum 对应
`$UTOOL[n]`。位姿属性待勘（EOAT 52KB 段内属性众多，需 diff 法钉位）。

### 2.3 机器人初始位

`<RobotInitialPositions IsInitialized="False">` + `<ControllerGroupInitialPos>`。

### 2.4 对象/布局

`layout/Workcell N/*.layout`（ASCII `Layout V2.1`：Object/Channel/Coordinate
Systems/WList 段）+ `object/` 目录。

## 3. 改写工作流（安全纪律）

> ⛔ **2026-11-22 起此工作流不可直接执行**：步骤 2 的外改会破坏 `.frw` 内嵌
> 校验和，步骤 3 的加载必楔死（§4.3）。前置 = frw_crc.py issue #15 破解校验和，
> 或把步骤 2-4 换成「RG 内部通道设值 + RG 保存」。

1. `shutil.copytree` 克隆工位（排 AVIs/SavePoints/ShutdownBackup/tmp）；
2. 只改克隆体 XML 属性值（不改 ID/Name 结构）；
3. RG 加载克隆体 **clean=False**（`kill_leftovers` 会误杀其他会话的 RGCore！
   单控制器时分复用，跨会话先协调）；
4. KCL 读回对值；判据 = 逐值相等；
5. 活工位（hp 线在用的）永不直改。

## 4. 实证记录

- 2026-11-19：UFrame5 改写 111/222/333/10/20/30 → G13TEST 加载 → KCL
  `TYPE $UFRAME[5]` 读回（结果待记）。
- 2026-11-19 冷启动楔死排查（加载层未通过）：
  - 症状：RGCore 存活但标题停裸 'ROBOGUIDE'、CPU≈4s、零 TCP、services.txt
    停克隆时刻、Robot_1/logfile.txt 无新行（虚拟机器人未启）。
  - 文件态层已排除：挂起 RobotInit（→RobotInit_off）重拉仍楔；克隆体 Robot_1
    完整（fromimg/cmosimg/frvirt.dat 齐）。
  - **克隆源警告**：从**活工位**（hp 线 RGCore 正开着的 R558LAB）copytree 拷贝
    有中间态风险；克隆体还与源同名同 ID（Name=B2_FE135R1_0524_MH / ID=1515151744）
    疑触发 RG 加载冲突——已改名 R558LAB_G13TEST / ID=1515159999，仍楔。
  - 环境层嫌疑：全机 Robot Neighborhood COM 宿主（frrobot.exe -Embedding）被
    他线两实例共享（单控制器时分复用），第三实例引导资源待判。
  - **根因（2026-11-19 终判）**：单控制器时分复用下，本会话对照实验的 FRVIRT
    孤儿（Stop-Process 只杀 RGCore，frvirtual 存活）持续占控制器槽 → 后续工位
    虚拟机器人全起不来（bringup 文档「frvirtual 尸体占 910x 端口」同款）。
    清理孤儿（PID 点名+归属证据）后 G13V（M4_BKTEST 可引导源克隆）重验。
    **教训：杀 RGCore 必须连带清 frvirtual/FRVIRT~1，否则实验间互相污染。**
  - **崩溃签名（2026-11-20 终诊）**：`Memory access violation` →
    `Module 'snpx'/'httpd' aborting` → `OS -145 Power off` 循环——虚拟机器人
    引导即崩（通道层物理损坏），FRVIRT 永起不来。修复唯一钥匙 = 重启
    FANUC 服务（Motion Server 从未换血，PID 46708 全程未变）。
  - **2026-11-19 环境层判定**：M4_BKTEST 复测由好转坏（16:49 boot 成功 →
    17:16 失败，同环境同时段）⇒ 环境劣化实锤。嫌疑链：清理孤儿时杀的
    frrobot 50468 疑为 COM 宿主，陪葬后新引导全断（kill_leftovers 文档
    「杀宿主 → 新 RGCore 报无法获取 Robot Neighborhood 本体」同款）。
    现场现存双 frrobot 宿主（48700/4036）+ 他会话双 RGCore，**不宜再动**。
    **钥匙 = 按经验库重启三个 FANUC 服务（需管理员/UAC），待用户执行。**
  - **慢引导假阴性判据（2026-11-20 关键修正）**：本机引导常 5-7 分钟，
    240-300s 窗判 wait_boot 会把慢启动误判「楔死」并误杀——伪造间歇故障
    （restart_workcell.py 文档实录）。正确窗 = 600s，且超时先探 HTTP 再断电。
    本轮此前多次 boot=False 需按此口径重新解读。
  - **两层判别法**（MisakaNet roboguide-cold-start-wedge 课，E0）：
    层1 文件态 = `RobotInit\Robot_1` 恢复集卡引导 → 挂起 RobotInit 即恢复；
    层2 环境 = FANUC 服务链楔死（State=Running 但 0 CPU 不应答）→ 换已知好
    工位对照也卡即锤定，钥匙 = 重启 `FANUC Robotics Motion Server` /
    `MPDataFilesService` / `FANUC_Server_License_Monitor`（需管理员）。
    验证：services.txt 300s 内重写即恢复。**多实例同时中招 ⇒ 几乎必是环境层**——
    ⚠ 2026-11-22 例外实录：G13W+M4_BKTEST 双楔曾据此误判环境层，实际是**两个
    工位都被外改过 .frw**（文件态）；对照组自身必须先验未染病（§4.3）。

### 4.3 校验和判决（2026-11-22，G1.3 生效验证终判）

- **弹窗证词**（卡死引导的元凶）：「工作单元文件的校验与不正确。在ROBOGUIDE的
  外部编辑文件时发生。请尝试从工作单元目录内的备份重新加载。」——模态框卡住
  加载线程 = frmSplash 冻结/CPU≈0/services.txt 不重写/logfile 无新写入，
  症状与授权过期、服务链楔死、ESET 环境劣化高度相似（全机工位同死），极易误判。
- **A/B 单变量实锤**（G13W）：`.frw` 外改版（137142B，11-19 17:09 哨兵写入）必楔；
  还原 `.frw.pocbak` 原件（137057B）后 `RELAUNCH-OK HTTP-READY port=9000` 全绿。
  同工位同环境唯一变量 = 外改。M4_BKTEST 同款（外改 11-20 02:03 → 此后全楔，
  02:03 前的 01:47 引导正常）。
- **弹窗非致命但不足以致活**：WM_CLOSE/真鼠标关掉弹窗后加载只走半步
  （splash 关闭 +10MB）仍僵死——坏校验和的工位走不完加载链，必须还原文件。
- **`.frw` UserFrames ↔ 控制器 `$UFRAME` 映射：未证实**。磁盘四路对撞
  （Robot_1 *.SV/*.VR + cmosimg.bin + fromimg.bin，f32+f64 位型）对 UFrame1-4/25
  坐标**零命中** → 强烈提示 UserFrames 是 ROBOGUIDE 布局层字段、不入控制器
  存储（待破 CRC 后做「外改→加载→读回」正向实验终审）。
- **读通道教训**：HttpKcl `show var` 只解析 `[PROG]VAR` 限定名（系统变量全报
  not defined，`$SHELL_ID` 也一样——别被吓成「控制器没这变量」）；`TYPE`
  走 HTTP GET 会挂死（超时+连接拒绝）。TCP 探针有致崩前科
  （fanuc-rgcore-diagnostic-probe-triggers-controller-crash 课），ESET
  崩溃链 MTBF 仍在（proxy/snpx/httpd → C0000005，2026-11-22 logfile 复现）。
- **修复路径**：① 还原件 = 把工位目录内 `*.frw.pocbak`（或原始副本）拷回
  `*.frw`，即愈；② 外改路线前置 = 破校验和（frw_crc.py issue #15）；
  ③ 备选 = RG 内部通道设值 + RG 自保存（校验和由 RG 自己维护）。
- **E1 单字节对照·腿判定（2026-11-23 实测）**：弹窗序列全录（dlg_watch 2s 轮询）
  ——外改加载出的**只有**「校验和不正确…从备份重载」单钮信息框（确定，无
  「是否忽略」询问框，`mChecksumBypassed` 忽略腿在此加载路径不暴露）；后续
  `IRobot2.get_SysVariables RPC 0x800706BA` / `RGCRobotControllers.
  ChildSignalsEvent_OnChange` 均为机器人未起的下游噪声。⇒ **挡路 = 校验和腿
  的「不可忽略形态」**（frw-crc.md §8 E1 分支①的变体：有校验和消息、无忽略询问）。
- **读通道盲区表（别信阴性）**：`Rpc.read_var`(VMIP_READVA) 只认自己目录里的
  标量/运动系变量（`$MOR_GRP[1].$CURRENT_ANG[1]`、`$SCR_GRP[1].$MCH_POS_X` ✅；
  `$SHELL_ID`/`$UTOOL`/`$UFRAME` 全形态 ❌0x100006——含万年常量，**阴性不等于
  不存在**）；`HttpKcl 'show var'` 是 KAREL 作用域（`$` 前缀必报 not defined）；
  `Rpc.kcl`(CPKCL) 永远假成功 0x0（rg_rpc 文档明示）；KCL `TYPE` 走 HTTP GET
  挂死、控制台多为死壳。$UFRAME 映射终审需 KAREL 注入或 TP GUI 通道。

## 5. 待勘清单

- **`.frw` 校验和算法**（frw_crc.py issue #15）——外改路线的关键路径（§4.3）
- ~~UserFrames↔$UFRAME 映射终审~~ **已终审（11-23）：读方向证伪**（§2.1）。
  尚存小尾巴：写方向（`$MNUFRAME` SETVAR → RG 保存 → diff .frw，验证是否
  完全解耦）+ frw_crc E2 校验和槽位定位（RG 保存 diff 一并出）
- UTOOL/EOAT 位姿属性（§2.2）
- RobotInitialPositions 具体坐标编码
- MultiSync.bin / layout 二进制区
- .frw 对象 ID 分配规则（LastIDUsed）
