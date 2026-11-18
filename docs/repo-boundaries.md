# 仓库边界协议（真源唯一）

原则：每条线一个仓库、一个基线、一条门禁，靠接口和对拍协议缝合。
**引用不合并**——两份副本不同步会白跑一轮（既有教训），且 4 条验收基线
（Decompile-pcode 86/86、roboguide-mcp 17/17、checker 对号 5/5、本仓金标准差分）
必须互不污染。

| 资产 | 真源（不动） | 本仓怎么用 |
|---|---|---|
| pc2kl3 + 语料库 887 .pc + 六道门 | github.com/Ikalus1988/Decompile-pcode（+ 本地 Decompile-pcode-tests） | CLI 子进程调用当 KAREL 外挂；86/86 基线不动；Rust 移植为远期可选项 |
| tp_sm.py / restart_workcell / irdg_export | github.com/Ikalus1988/roboguide-mcp | golden oracle harness，subprocess/MCP 调用；不并仓 |
| tpLs.js（src/shared/） | git.n.xiaomi.com/jiahenglong/ai-robot-backup-checker | 对拍 oracle（G1.1/G1.2 对象），不作依赖；`rgx-fmt` 用 Rust 重写解析即 M1 交付物 |
| kconvars.exe（WinOLPC 工具链） | FANUC 官方工具（`ai-robot-backup-checker/bin/` 有副本） | `.sv` 对拍 oracle（G1.6 对象），不作运行时依赖；`rgx-fmt::sv` 纯 Rust 解析即交付物 |
| 批量对比/检查项口径 | ai-robot-backup-checker | M5 对接口径；产品化成果回灌该仓（Tauri/Rust 是天然产品宿主） |
| 质量门方法论（四道/六道门、探针、横扫） | Decompile-pcode 方法论 | 照抄方法论，门禁脚本在本仓独立实现（独立 ground truth 铁律） |
| 金标准/语料数据 | 本地 `D:\roboguide-rust-data\` | 不入库（公网仓库只放代码与合成夹具），门禁脚本从该路径读 |

## 合规红线

- 本仓在公网 GitHub：不提交产线备份、工位二进制、真名程序内容、凭证。
- 格式知识来源 = 公开规范 + 黑盒观察实测；净室纪律照旧。
- 内部使用与对外分发边界分开评估；对外发布前过一次合规复审。

## 自查记录

- 2026-11-17（LICENSE 落地同批）：tracked 22 文件全为代码/文档/CI/脚本；
  凭证类模式扫描零命中；`.pc/.tp/.sv/.wcp/.frw` 数据文件零入库；
  绝对路径仅 `D:\roboguide-rust-data\` 数据根指针（文档指引用途，无敏感内容）。
  结论：**通过**。LICENSE-MIT / LICENSE-APACHE 已随附（MIT OR Apache-2.0）。
