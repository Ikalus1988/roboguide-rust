# ROBOGUIDE 基本操作 — 离线侧增量（单一事实源在 roboguide-mcp）

> 建立 2026-12-26。本文是 `roboguide-rust` 仓的**指针 + 本仓特有增量**，不复制正文。
> **权威源**：RG 在线操作的单一事实源在 **`roboguide-mcp/docs/rg-basics.md`**，
> 知识拓扑在 **`roboguide-mcp/docs/knowledge-map.md`**（211 节点知识图谱），三仓共用。

---

## 一、三仓分工（ADR-001，既定）

| 谁 | 管什么 |
|---|---|
| **roboguide-mcp** | 一切**在线**动作：让控制器/虚拟机器人动起来、编译、读写变量、KCL/COM/RPC/FTP 通道、遥测采集 |
| **roboguide-rust（本仓, rgx）** | 一切**离线、确定性、毫秒级**动作：`.ls`/`.tp`/`.sv` 解析、FK/IK、碰撞、轨迹插补、差分对拍、节拍估算 |
| **Decompile-pcode** | KAREL `.pc` 字节码反编译、KTRANS 编译、质量门、语料库、MH Valves 复刻 |

⇒ 判据：**能不能在离线机上重跑**（ADR-005）。本仓的边界与 mcp 的交接面见 `docs/collab-roboguide-mcp.md`。

## 二、可直接执行的硬化步骤 → skill `roboguide-ops`

已把「已打通且带判据」的 RG 操作序列固化为 **skill `roboguide-ops`**（用户级
`~/.claude/skills/roboguide-ops/`），**三仓任意会话可直接调用**，无需重新摸索。内容含：

1. 开工三步（doctor 体检 / 找 UD1 / KCL probe）
2. KAREL 编译 → 注入 → 注册 → 运行 → 读回（判据链齐全）
3. 读程序源码（`fetch_ls` / `INDEX_TP.HTM`）——确认调用语法的唯一硬证据
4. 读报警历史（★ 新条目在文件开头）
5. 端口 DI/DO 模拟（★ DO 也必须先 `SET_PORT_SIM`；常驻监视器会污染判据）
6. 注册 TP 程序 + 让 TP `CALL` KAREL 垫片
7. KAREL 语言坑表、MI 包/CM 脚本安装（含阻断级卡点）
8. 菜单导航（genlink 免点击）与 ROBOGUIDE GUI 操作
9. **TP 屏控制工作流（娴熟操作 playbook）** → 共享文档 `roboguide-mcp/docs/tp-screen-workflow.md`（知识图节点 `DD`；2027-01-02）

## 三、本仓特有的离线侧增量

| 主题 | 要点 | 落点 |
|---|---|---|
| `.ls`/`.tp`/`.sv` 解析 | `rgx-fmt::va` 把 `.va` 文本转成 `PrTable`，`rgx check --pr-table <file>` 接进运动链 ⇒ `J PR[n]` 与 `P[n]` 等价 | `docs/collab-roboguide-mcp.md` §二.1 |
| 采集链搬迁 | `kin_calib_sample.py` 内含 G13X 实测的**六个坑**，逐条覆盖情况见 `docs/six-pitfalls-coverage.md` | `docs/collab-roboguide-mcp.md` §二.2 |
| 工位字段 / 批量采集 / 可达性 | 本仓 runbook 与协议 | `docs/workcell-fields.md`、`docs/runbook-bulk-capture.md`、`docs/c2-reach-protocol.md` |
| 跨仓接口口径 | 「关节走 RPC（高精度）、cfg/坐标系走 CURPOS.DG」是**跨仓接口口径**，不是实现细节 | `knowledge-map.md` 节点 BX→rgx 采集 |
| 三仓共享 TP 屏控制工作流（离线复用） | 本仓**不直接点 TP 屏**；用共享 playbook `tp-screen-workflow.md` 的屏态签名、键位坐标/模式切换、信号模拟路径、彩屏表单（`DISCTRL_FORM`/`.FVR`/`LOAD FORM`）契约与失败判据，对齐 `.tp/.ls` 解析、夹具与离线回归口径 | `roboguide-mcp/docs/knowledge-map.md` 节点 `DD`/`DB`/`DC`；`roboguide-mcp/docs/tp-screen-workflow.md` |

## 四、三仓共享知识图谱的用法

- 知识拓扑在 `roboguide-mcp/docs/knowledge-map.md`，**三仓共用**；
- 本仓新增的 RG 操作经验按该文件 §5 维护规则回写（加节点行、补关系边）；
- 本仓 `memory/*.md` 按日期存**本仓**经验，`memory/lessons/` 存本仓教训；
- 三仓 `docs/rg-basics.md` 统一作薄指针入口。
- **2027-01-02 同步 pcode 最新推送入图**：节点 `DB`（V9.40 原生彩屏表单 `DISCTRL_FORM`/`.FVR` 热加载与引擎边界，`MI03_GRP_GUI v8.1–v8.4`）、`DC`（`MI03_MHV v9.0`：6 抓手×64 阀组、四层彩屏、`CALL MI03_GRP(...)`、`APSH-100` 报警、`V9.40179 18/18`）、`DD`（`tp-screen-workflow.md` 三仓共享 TP 屏控制工作流）。本仓离线侧只在夹具/解析/回归口径上引用，不在线控制 TP。

## 五、维护规则

1. 每条硬化步骤必须带**可复核判据**；无判据的经验不入。
2. 发现与权威源矛盾：登记矛盾 → 定权威源 → 订正活文档；**不改历史 handoff**。
3. 三仓共享的是操作常识；实现细节留在各仓。
