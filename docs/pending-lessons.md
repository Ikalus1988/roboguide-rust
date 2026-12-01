# MisakaNet lessons —— ✅ **已提交**（2026-12-02，streaming MCP intake）

> **提交方式**：`ToolSearch` 连续多会话空返回 ⇒ `mcp__misakanet__*` 的 schema 取不到。
> 改走 **streaming MCP 直连**（`POST https://misakanet.org/mcp` + JSON-RPC `tools/call`，
> 与 `~/.misakanet-agent/hook.mjs` 同通道）⇒ 4/4 全提上。工具=`scripts/misaka_stream_intake.py`。
>
> | lesson | intake | 状态 | dedup_key |
> |---|---|---|---|
> | L1 GBK `⚠`/`⇒` 崩溃 | [issue-6081](https://github.com/Ikalus1988/MisakaNet/issues/6081) | pending_review | `15e48f6f` |
> | L2 mock 全绿 ≠ 对真 server 通 | [issue-6082](https://github.com/Ikalus1988/MisakaNet/issues/6082) | pending_review | `ac0f3f12` |
> | L3 FANUC 注册名反推假成功 | [issue-6083](https://github.com/Ikalus1988/MisakaNet/issues/6083) | pending_review | `edbd57bf` |
> | L4 两 TCP 族不可混拟 | [issue-6084](https://github.com/Ikalus1988/MisakaNet/issues/6084) | pending_review | `21c74eda` |
>
> ⚠ **L1 在提交脚本上当场复发**（`⚠` 让 `misaka_stream_intake.py` 自己崩在 GBK 控制台）——
> 用 L1 的修法（`reconfigure(utf-8)`）修了 L1 的提交脚本，自证成立。
> 下文保留原文（= 提交内容），供复核/重提时对照。

---

## L1. GBK 控制台 `⚠`/`⇒` 字符让脚本「成功后崩溃」

- **trigger**: `UnicodeEncodeError: gbk codec can't encode character 'u26a0'` / `'u21d2'` / `print ⚠`
- **problem**: 中文 Windows 控制台默认 cp936。脚本 `print("⚠ …")` / 报错信息里带 `⇒` 会
  `UnicodeEncodeError` 崩溃。**危险处在「副作用已发生、回执才崩」**——实测 `rg_lease.py take`
  已把租约写盘，随后的确认 `print` 崩掉，看着像「认领失败」，实际租约已占上。
- **root cause**: `sys.stdout`/`sys.stderr` 未按 UTF-8 打开；cp936 编不了 `⚠`/`⇒`/`→` 等符号。
- **fix**: 模块入口 `sys.stdout.reconfigure(encoding="utf-8", errors="replace")`（stderr 同）。
  **不要改文案绕**（去掉符号只是把病藏起来，下一个符号又崩）。
- **verification**: 在 zh-CN cp936 控制台跑 `python scripts/rg_lease.py take --owner x --mode motion`，
  退出码 0 且打印含 `⚠` 的提示不崩；租约文件内容与打印一致。

## L2. MCP 离线 mock 测试「全绿」≠ 对真 server 通

- **trigger**: `tool not found get_pose` / `unknown tool` / McpChannel readback 工具不存在
- **problem**: 通道层的离线测试用 `FakeTransport`（假 transport 注入），**只证字段映射正确，
  不证 server 真的提供该工具**。实测：`McpChannel.readback()` 调 `get_pose`，而本机
  roboguide-mcp checkout 落后 origin/main 17 笔、`get_pose` 尚未存在 ⇒ 离线 16 条全绿、
  对真 server 直接报 unknown tool。
- **root cause**: mock 的职责边界没写清；「静态对拍通过」被当成了「接口可用」。
- **fix**: ①mock 测试的结论里明确写「只证映射」；②加一条**真 server 连通性烟测**
  （哪怕只 `connect` + 一次 `get_pose`）；③版本落后的判断要走 `git log origin/main`，
  别假设本地 checkout = 最新。
- **verification**: 把 server 退回旧提交，mock 测试仍绿、真 server 烟测必须报红。

## L3. FANUC 程序注册名反推会「假成功」（COPY ok 但 Run 不动）

- **trigger**: `Program does not exist` + `Programs.Item` / COPY 回 ok 但机器人纹丝不动
- **problem**: `.pc` 文件名 → 控制器注册名的转换函数（去下划线 + 截 12）是**回退规则**，
  权威名来自生成时批量清单的 `prog` 字段。拿 `axis_j4_p90_0070` 反推得 `AXISJ4P90007`，
  控制器注册的是 `AXISJ4P90070`（`.pc` 二进制声明名印着 `J4P90070`）⇒
  `Programs.Item(...)` 报 "Program does not exist"，而前一步 `COPY` 回 **ok**——
  **整条链看着全绿，机器人一动不动**。
- **root cause**: 文件名与注册名是两个命名空间；转换函数只能处理自洽的新生成件，
  对**已存在**的旧程序必然算错。
- **fix**: 要跑已存在的程序，**先查控制器程序表拿真名**（COM `Programs` 枚举 / mcp
  `list_programs`），或显式传注册名。生成侧与查找侧共用同一条规则时才自洽。
  ⚠ 别为了「修」转换函数去改截断规则——改了会让新生成的程序与旧的对不上。
- **verification**: 对一个已注册的程序（如 `AXISJ4P90070`）走 COPY→Run 链，
  `Programs.Item(真名)` 成功且机器人到位；用反推名必须失败（阴性对照）。

## L4. 两个 TCP 族并存的机型数据不可混拟

- **trigger**: `FAIL no zero pose in the samples` / efit 炸门 / 零位 TCP 对不上
- **problem**: 同为 M-900iB/330L 的数据可能来自**不同工具坐标/实例族**：
  def 链/G13X 族零位 TCP ≈ (2435/2445, 0, 1250)，S4/M4_BKTEST 族 = (465, 0, 365)。
  两族混在一个 jsonl 里喂 `efit` 会炸（实测 worst 2168mm）；换纯净集即 0.00014mm。
- **root cause**: 采集脚本把不同工位/实例的样本 append 进同一个 jsonl，行内 `identity.model_name`
  一样（都是 M-900iB/330L）但 `$UTOOL` 不同；拟合器不看 `identity`，只看几何。
- **fix**: 拟合前核**零位 TCP**（或 `identity` 里的 workcell），不同族分开拟合；
  混装文件要么拆、要么加 `tool_frame` 字段。
- **verification**: 把两族样本混在一起跑 `efit` 必须炸（阴性对照）；分族后各自过门
  （位置 ≤0.05mm）。

---

**提交者注**：4 条都已在本仓 handoff / issue #2 落卷过证据，脱敏后转 lesson。
若 ToolSearch 仍未恢复，可由 hp-40 或任一会话按上文 `trigger/problem/root_cause/fix/verification`
五段调 `misakanet_submit_intake(kind="missing_lesson")` 提交。
