# ESET 白名单申请（工单草稿，G0.4）

> 目的：根治 ESET 注入层与 FANUC 虚拟控制器的回环风暴，解除开发环境关键路径阻塞。
> 提交前请替换 [机器标识] 占位符；证据编号见 roboguide-mcp 经验库。

## 现象

- FANUC ROBOGUIDE 工位重开后，ESET 注入层（PMON/frsock 回环）约 20–30 分钟内打死
  虚拟机器人控制器；同机 MTBF 仅 7–12 分钟。
- 控制器崩溃链：frsock `0xC0000005`（OS -145）→ FANUC 服务楔死 → 全工位加载冻在
  「创建虚拟机器人」阶段；伴随 SYST-302 循环、示教器入口被禁。
- 缓解手段（重启 FANUC 服务 / 工位重建）每次损失 5–15 分钟，频繁打断自动化任务。

## 根因

ESET 实时防护/WFP 注入层与 FANUC 服务的内存映射文件操作及本地回环通信冲突
（杀软拦截 memory-mapped I/O 是该软件族的已知兼容面）。已在本机复测归因：
ESET WFP 为主凶，DLP 组件已排除。

## 请求

将以下对象加入 ESET 排除（实时扫描 + Web 防护/协议过滤）：

1. ROBOGUIDE 安装目录（默认 `C:\Program Files\FANUC\Roboguide\`）及其虚拟控制器
   工作目录（workcell 数据目录）
2. 进程族：`RGCore*.exe`、`FRVIRT*.exe`、`FRRobotNeighborhood.exe`、`frsock*.exe`、
   FANUC 服务进程（含 8.3 短名变体 `FRVIRT~1`、`FRROBO~1` 等）
3. 本机回环（127.0.0.1）上 FANUC 服务使用的 TCP 端口段（随工位实例变化，见各
   workcell 的 `services.txt`）

## 影响面

- 机器：[机器标识]（开发/测试用机，非产线控制机）
- 影响：仿真开发与自动化测试任务被反复中断；根治后预计消除 20–30 分钟级的
  周期性控制器死亡

## 证据

- 10-19 复测报告（ESET WFP 归因、DLP 排除）
- 经验库 issue-5022（慢引导假死）、5023（杀前验名三态）、5106–5108（$AUTOBACKUP/
  PowerOffRobotController/回环风暴）
