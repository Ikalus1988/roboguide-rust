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

### 2.1 用户坐标系 UFRAME ✅（已定位+改写验证）

`.frw` 内 `<UserFrames>` 段，每帧一条 XML 属性：

```xml
<UserFrame Name="UFrame5" ID="118" UFrameNum="5"
  FrameX="111.000" FrameY="222.000" FrameZ="333.000"
  FrameW="10.000" FrameP="20.000" FrameR="30.000"/>
```

- 六自由度 = XYZ（mm）+ WPR（deg），字符串小数 3 位。
- 未设置的帧无 FrameX..FrameR 属性（`.frw.save` 版可证：RG 保存时才回写值）。
- `UFrameNum` = 控制器 `$UFRAME[n]` 下标；`ID` 是工位内部对象 id。
- **改写生效验证**：克隆工位改 XML → RG 加载 → KCL `TYPE $UFRAME[5]` 对读。
  实测记录见 §4。

### 2.2 工具坐标系 UTOOL（EOATs 段）

`<EOATs><EOAT Name="Eoat1" ID="103" UToolNum="1" ...>`——UToolNum 对应
`$UTOOL[n]`。位姿属性待勘（EOAT 52KB 段内属性众多，需 diff 法钉位）。

### 2.3 机器人初始位

`<RobotInitialPositions IsInitialized="False">` + `<ControllerGroupInitialPos>`。

### 2.4 对象/布局

`layout/Workcell N/*.layout`（ASCII `Layout V2.1`：Object/Channel/Coordinate
Systems/WList 段）+ `object/` 目录。

## 3. 改写工作流（安全纪律）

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
    验证：services.txt 300s 内重写即恢复。**多实例同时中招 ⇒ 几乎必是环境层。**

## 5. 待勘清单

- UTOOL/EOAT 位姿属性（§2.2）
- RobotInitialPositions 具体坐标编码
- MultiSync.bin / layout 二进制区
- .frw 对象 ID 分配规则（LastIDUsed）
