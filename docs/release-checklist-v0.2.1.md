# rgx v0.2.1 离线签收清单

> 适用范围：**本地打包产物 / 离线内核**的 v0.2.1 签收。覆盖离线命令行与无头仿真链，
> 不涉及真机、ROBOGUIDE 控制器或厂商私有资产；发布 tag/Release 记录见 `docs/release-notes/v0.2.1.md`。版本单一真源是
> 根 `Cargo.toml` 的 `workspace.package.version`（当前 `0.2.1`）。

## 一、先分清三种「绿」——不许混写

| 口径 | 命令 | 通过长什么样 | 含义 |
|---|---|---|---|
| 本地完整门禁（缺语料真源） | `python3 scripts/gate_core.py`（或 `bash scripts/gate.sh`） | `RELEASE GATE PASSED (PARTIAL) - 6/11 gates ran, 5 SKIPPED` | **6 门固定门绿 + 5 条语料门 SKIP**。SKIP ≠ PASS，**不叫 11/11** |
| 本地调试（跳过 release 构建） | `python3 scripts/gate_core.py --skip-release` | 固定门里 release build 也 SKIP，只跑 5 门 | 仅本地调试用；**不得用于发版/签收**，更不是 6/11 |
| 采集机签收（语料真源齐全） | `python3 scripts/gate_core.py --require-corpus` 或 `pwsh scripts/release-gate.ps1 -RequireCorpus` | `RELEASE GATE PASSED - ok to ship (11/11 gates)` | 固定 6 门 + 语料 5 门全绿；任何 SKIP 都会判 FAIL |
| 无头 3D 自检 | `cargo run -p rgx-viz --bin rgx-studio-selftest` | `13 PASS / 0 FAIL / 1 NOTE`（退出码 0；NOTE 不算失败） | 本机离线无头仿真链（软光栅 + 业务链），**不是**真显示器窗口验收，也**不能替代**语料门 |

固定 6 门（`scripts/gate_core.py` 内固定顺序）：

1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`
4. `cargo build --release --workspace`
5. artifact smoke（`rgx --version` 与 `Cargo.toml` 版本对齐；本轮新增的 Rust 集成冒烟见下节）
6. python budget（`scripts/*.py` 非 `test_*` 行数 ≤ `docs/python-debt-budget.json` 的 `budget.lines`）

语料 5 门（真源在 `RGX_CORPUS_DIR`，默认 `D:\roboguide-rust-data\`，不在本机时 SKIP）：

7. tpcheck：`.tp` vs tpLs oracle
8. tpbytes：position byte round-trip
9. crosscheck：`.ls`/`.tp` pairs vs tpLs oracle
10. golden selfcheck：G1.5 zero-claim
11. compat 假拒收回归：`rgx compat scan --baseline`（新增拒收 > 0 即 FAIL；语料/基线缺仍 SKIP）

> 诚实口径：本机无 `D:\roboguide-rust-data\` 语料真源时只能得到
> 「**6 门绿 + 5 条语料门 SKIP = PARTIAL**」。落卷必须写清 6 门 + 5 SKIP；
> 只有采集机 `--require-corpus` 全过才可写 11/11。

## 二、本轮新增：打包产物端到端冒烟（Rust 集成测试，Python 零净增）

新增文件 `crates/rgx-cli/tests/release_artifact_smoke.rs`，直接拉起
`env!("CARGO_BIN_EXE_rgx")` **真子进程**（不 mock 内部函数，不改 `scripts/*.py`），
补齐第 5 门 artifact smoke 只验 `rgx --version` 的缺口：

| # | 判据 | 反假绿要点 |
|---|---|---|
| ① | `rgx --version` 含包版本 | 退出码 0、输出以 `rgx ` 开头、含 `env!("CARGO_PKG_VERSION")`（当前 `0.2.1`） |
| ② | `ktrans probe --json` 无 RG 环境优雅降级 | 清空 `RGX_KTRANS_BIN` 后真子进程运行：退出码 0、stdout 是合法 JSON、不 panic；无 ktrans 时 `found=false` + `degraded=true` + `status` 含「未发现 ktrans，离线只能交付 .ls」；若本机确有 ktrans 则 `found=true` 且 `status` 说明来源 |
| ③ | 开源网格 `m900ib` 走通 `rgx check --json` 全链 | 用 `examples/m900ib/m900ib_rig_mm.json` + 合成程序/模型/远障碍物运行：合法 JSON、verdict 非 `ERROR`、三段（`reach` / `self_collision` / `tool_collision`）按序全部出现且无一被 `SKIPPED`；`links_with_mesh` 必须恰好载入 0..6 共 7 节。合成程序撞上开源网格时本体碰撞可判 `FAIL`（完整结论），但不得是崩溃/`ERROR` |
| ④ | `rgx mcp` 协议握手 | 真 stdio 子进程发 `initialize` + `notifications/initialized` + `tools/list`：`serverInfo.name=rgx`、版本与包版本一致、返回 **15 个工具**（名字唯一且含 `list_models` / `fk` / `ik` / `parse_ls` / `sample_program` / `check_collision` / `diff_golden` / `check_program` / `check_batch` / `scan` / `emit_ls` / `validate_chunk` / `compat_ls` / `diff_rg` / `studio_apply_ops`）；关闭 stdin 后退出码 0、无 panic |

同时由 `crates/rgx-cli/tests/docs_desensitize.rs` 守住文档去敏（本文件不得出现本机用户名、
本机用户目录绝对路径、WSL 用户目录挂载路径、Cindy 工作区固定目录名）。

## 三、本地离线验收命令

构建目录放在 **E 盘仓外 target**（不要把 target 堆到 C 盘；WSL 可用
`/mnt/e/rgx-target-e1`，Windows 可用 `E:/rgx-target-win` 一类独立目录）：

```bash
export CARGO_TARGET_DIR=/mnt/e/rgx-target-e1   # 示例；按本机 E 盘位置调整

cargo fmt --all -- --check
cargo clippy -p rgx-cli --all-targets -- -D warnings
cargo test -p rgx-cli --test release_artifact_smoke --test docs_desensitize
cargo build --release -p rgx-cli -p rgx-viz

# 本地调试器专用（会跳过 release build，不是签收 6/11）
python3 scripts/gate_core.py --skip-release
```

本地完整离线门禁（含 release 构建，仍无语料真源）：

```bash
python3 scripts/gate_core.py
# 期望：RELEASE GATE PASSED (PARTIAL) - 6/11 gates ran, 5 SKIPPED
```

无头 3D 仿真自检（可选；需要本机 Robot Library 中的 `.def` 时才跑机型冒烟）：

```bash
cargo run --release -p rgx-viz --bin rgx-studio-selftest
# 期望：13 PASS / 0 FAIL / 1 NOTE（退出码 0）
```

采集机真 11/11 签收（需 `RGX_CORPUS_DIR` 指向 `tpcheck_corpus.jsonl`、
`ls_pairs_rg_all.jsonl`、`golden/` 与 `compat_scan/` + `compat_scan_baseline.json` 真源目录）：

```bash
python3 scripts/gate_core.py --require-corpus
# 期望：RELEASE GATE PASSED - ok to ship (11/11 gates)
```

## 四、产物检查与边界

- `rgx --version` 必须含 `0.2.1`；release 产物路径以 `CARGO_TARGET_DIR/release/`
  下的 `rgx`（Windows 为 `rgx.exe`）为准，或由 `RGX_RELEASE_BIN` 显式指定。
- 公网开源包**不带** `ktrans.exe` 等厂商专有二进制：没有 ktrans 时 `rgx ktrans`
  明确降级为「离线只能交付 `.ls`」，不 panic、不绕过许可。
- `examples/m900ib/` 是 BSD-3-Clause 开源视觉网格示例（非 FANUC 私有 `.csb`/`.def`、
  非产线数据/金标准），只作可视化与冒烟夹具，不是门禁真源。
- 无头 `rgx-studio-selftest` 13/13 证明的是离线仿真业务链与软光栅无头路径，
  **不等于**真显示器 Bevy 窗口视觉验收，也**不等于**采集机语料 11/11。
- 本轮不碰真实控制器/ROBOGUIDE、不改 `scripts/*.py`、不改
  `crates/rgx-cli/src/ktrans.rs` 与 `examples/m900ib/**`。

## 五、回退路径

本轮只新增 1 个 Rust 集成测试文件与 1 份文档，不改生产代码、不改门禁脚本；
单 PR `git revert` 即可完整回退，零运行时副作用。
