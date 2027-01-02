# rgx（`roboguide-rust`）

**面向 FANUC 机器人工作站的离线、格式层优先 Rust 内核。**

`rgx` 读写 FANUC `.ls` / `.tp` / `.sv` 格式，离线提供运动学与碰撞计算，并通过 CLI、stdio MCP 服务与 Windows 3D 工作台共用同一套 Rust 内核。离线内核运行时不依赖 ROBOGUIDE 许可、COM，也不依赖 `ktrans.exe`。

[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](Cargo.toml) [![Rust](https://img.shields.io/badge/rust-1.98%2B-orange)](rust-toolchain.toml) [![Latest release](https://img.shields.io/github/v/release/Ikalus1988/roboguide-rust)](https://github.com/Ikalus1988/roboguide-rust/releases)

[![40 秒 rgx 概览（动态预览）](docs/assets/rgx-overview.gif)](docs/assets/rgx-overview.mp4)

▶ [观看完整 40 秒 MP4](docs/assets/rgx-overview.mp4)

> **范围说明：** `rgx` 是离线内核，不是完整的 ROBOGUIDE 替代品。在线控制器操作与实时工作站控制归 `roboguide-mcp`；节拍输出一律标明为估算值与误差带，不宣称 FANUC 权威口径。

## 当前能力

- **格式层（`rgx-fmt`）** — `.ls` 读写、`.tp` 解析、`.sv` 系列解析与备份目录契约。往返是硬门禁：输出必须逐字节一致，才允许上层依赖。
- **运动学（`rgx-kin`）** — DH 参数库、FK/IK、可达性、关节限位、插补与节拍估算。未与金标准对拍的机型明确标记 `calibrated=false`。
- **几何与碰撞（`rgx-geom`）** — 连杆网格几何、BVH，以及接触/穷举双模式碰撞。
- **程序体检（`rgx check`）** — 一页结论：`PASS` / `FAIL` / `INCOMPLETE`。缺少输入时返回 `INCOMPLETE`，绝不猜 `PASS`。
- **桌面工作台（`rgx-gui`）** — Windows 优先的 Bevy/egui 线框 3D 工作台：`.ls` 回放、点位编辑与 Undo/Redo、导出前 diff、TCP 拖动快 IK，以及红/黄/绿可达反馈。
- **Agent 入口（`rgx mcp`）** — stdio MCP 服务，提供 15 个离线工具（其中 14 个只读；`emit_ls` 可选写文件）。不联网、不碰控制器。

完整 CLI / MCP / 工作台用法见 [docs/mcp-guide.md](docs/mcp-guide.md)。

## 能力边界

| 能力 | `rgx`（离线） | `roboguide-mcp`（在线，Windows） |
|---|---|---|
| 解析 `.ls` / `.tp` / `.sv`，批扫备份 | 支持 | — |
| FK/IK、可达性、限位、碰撞、金标准差分 | 支持 | — |
| 生成 `.ls`（`rgx emit ls`） | 支持 — 可编译/可注册/可离线校验的文本，不等于可运行程序 | — |
| 程序体检一页结论（`rgx check`） | 支持 | — |
| `.rrd` 回放与线框桌面工作台 | 支持 | — |
| 建工位、灌程序、起停、读状态、TP/DI 信号、录屏 | — | 支持 |

**本开源仓库不包含：** 产线备份语料、FANUC 专有二进制或厂商机器人资产。测试使用合成夹具；真实机型数据须来自用户自己的合法安装。公开发行包可能包含单独授权的厂商组件，以包内 `BUNDLED` 说明为准；离线内核不依赖这些组件。

## 快速开始

### Windows 发行包

> **v0.2.2 发布候选（2027-01-02 已准备发布说明；尚未 tag/发布）：** `main` 已包含
> v0.2.2 的修复与发布准备变更（#275/#277、#318–#328）。详见
> [v0.2.2 发布说明](docs/release-notes/v0.2.2.md) 与
> [v0.2.2 离线签收清单](docs/release-checklist-v0.2.2.md)。下方仍是当前最新已发布的
> v0.2.1 包；在 owner 正式 tag/发布 v0.2.2 前请勿把候选稿当作已发布版本。

从 [v0.2.1 release](https://github.com/Ikalus1988/roboguide-rust/releases/tag/v0.2.1) 下载 `rgx-v0.2.1-win-x64.zip` 与 `SHA256SUMS`，校验后解压，运行 `rgx.exe --help` 或双击 `rgx-gui.exe`。

> **v0.2.1 已知问题：** 发布二进制中的 `rgx compat` 存在回归，会误拒程序名中包含下划线的合法 `.ls`。修复已在 `main`，但尚未进入该 tag。依赖 `rgx compat` 的用户请从 `main` 构建或等待下一版。详见 [v0.2.1 发布说明](docs/release-notes/v0.2.1.md)。

### 从源码构建

需要 Rust 1.98（见 `rust-toolchain.toml`）。

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

常用离线命令：

```bash
rgx --help
rgx scan <backup-dir> --json
rgx fmt roundtrip <program.ls>
rgx check <program.ls> --model <model.def> --robot-mesh <rig.json> --obstacle <mesh.json> --json
```

运行工作台（Windows 优先；`workbench` feature 使用 Bevy + egui）：

```bash
cargo run -p rgx-viz --features workbench --bin rgx-gui -- --help
cargo run -p rgx-viz --bin rgx-studio-selftest
```

`main` 当前版本号为 `0.2.2`；最新已发布的 Windows 包为 `v0.2.1`。

## 仓库结构

本仓库是一个 Cargo workspace：

| Crate | 作用 |
|---|---|
| `rgx-fmt` | `.ls` / `.tp` / `.sv` 格式读写与备份契约 |
| `rgx-kin` | 运动学：DH 模型、FK/IK、可达性、插补、节拍估算 |
| `rgx-geom` | 几何与碰撞：连杆网格、BVH、接触/穷举模式 |
| `rgx-drive` | 金标准数据结构与差分（控制器通信不进入 `rgx`） |
| `rgx-viz` | 线框 3D 工作台、无头 Studio 层、Rerun 回放 |
| `rgx-cli` | CLI 入口、门禁、差分与 stdio MCP 服务 |

设计原则：CLI / MCP / GUI 共用同一套纯 Rust 内核；先证据后结论；缺输入返回明确的 `INCOMPLETE`；格式往返与金标准差分是硬门禁，不是建议。

## 文档

- [架构决策](docs/architecture-decisions.md)
- [验收判据与门禁](docs/acceptance-gates.md)
- [误差带与已知偏差](docs/error-bands.md)
- [CLI / MCP / 工作台指南](docs/mcp-guide.md)
- [v0.2.1 发布说明](docs/release-notes/v0.2.1.md)
- [v0.2.2 发布说明](docs/release-notes/v0.2.2.md)
- [v0.2.2 离线签收清单](docs/release-checklist-v0.2.2.md)
- [概览视频（40 秒，MP4）](docs/assets/rgx-overview.mp4)
- [变更日志](CHANGELOG.md)
- [English README](README.md)

## License

代码采用 **MIT OR Apache-2.0**（见 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)）。FANUC 专有资产与厂商组件仍受各自条款约束。
