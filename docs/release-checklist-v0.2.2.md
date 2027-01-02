# rgx v0.2.2 离线签收清单（发布准备稿）

> 适用范围：**本地打包产物 / 离线内核**的 v0.2.2 候选签收。覆盖离线命令行与无头仿真链，
> 不涉及真机、ROBOGUIDE 控制器或厂商私有资产；发布 tag/Release 记录见 `docs/release-notes/v0.2.2.md`
> （当前仍是发布准备稿，**未 tag / 未发布**，最新已发布仍是 v0.2.1）。版本单一真源是
> 根 `Cargo.toml` 的 `workspace.package.version`（当前 `0.2.2`）。
>
> 本清单为 2027-01-02 发布准备新建，不替代历史 `docs/release-checklist-v0.2.1.md`。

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
4. `cargo build --release -p rgx-cli --bin rgx`
5. artifact smoke（`rgx --version` 与 `Cargo.toml` 版本对齐；另有 Rust 集成冒烟见下节）
6. python budget（`scripts/*.py` 非 `test_*` 行数 ≤ `docs/python-debt-budget.json` 的 `budget.lines`）

固定 6 门后还追加 **离线脚本测试组**（18 个纯离线 `scripts/test_*.py`，逐脚本 PASS/FAIL/SKIP，
任一 FAIL ⇒ 门禁 FAIL，但**不计入原 11 门计数**；完整清单见 `docs/acceptance-gates.md`）。
无原生 `pwsh` 时 `test_package_release_ps.py` 必须显式 SKIP，不假绿。

语料 5 门（真源在 `RGX_CORPUS_DIR`，默认 `D:\roboguide-rust-data\`，不在本机时 SKIP）：

7. tpcheck：`.tp` vs tpLs oracle（`<corpus>/tpcheck_corpus.jsonl`）
8. tpbytes：position byte round-trip（同文件）
9. crosscheck：`.ls`/`.tp` pairs vs tpLs oracle（`<corpus>/ls_pairs_rg_all.jsonl`）
10. golden selfcheck：G1.5 zero-claim（`<corpus>/golden/`）
11. compat 假拒收回归：`rgx compat scan --baseline`（`<corpus>/compat_scan/` +
    `compat_scan_baseline.json`；新增拒收 > 0 即 FAIL）

> 诚实口径：语料文件缺失时（即使根目录存在）语料门只能是 SKIP；`--require-corpus` 下
> **SKIP 判 FAIL**，必须补齐语料/基线后才能签收 11/11，不许把 `PARTIAL` 写成全绿。

### 语料 5 项只读预检（`scripts/corpus_precheck.py`，2027-01-02 任务 P2 加）

在跑正式门禁之前，可先做只读就绪检查（不运行 `rgx`、不写文件、不伪造缺失语料）：

```bash
# 本机/采集机均可；路径口径同 gate_core（RGX_CORPUS_DIR 优先）
RGX_CORPUS_DIR=/path/to/corpus python3 scripts/corpus_precheck.py
# 或显式：
python3 scripts/corpus_precheck.py --corpus-dir /path/to/corpus
```

逐项检查上面 5 项缺口语料：`tpcheck_corpus.jsonl`、`ls_pairs_rg_all.jsonl`（非空且每行合法
JSON 对象）、`golden/`（至少一个非空 `.json`）、`compat_scan/`（递归至少一个 `.ls`/`.LS`）、
`compat_scan_baseline.json`（非空合法 JSON 且 `schema`/`scan_root`/`files` 结构齐全）。
退出码：`0`=5/5 齐备 `PASS`；`3`=语料根未提供/不存在/为空 `SKIP`（列出 5 项缺失，绝不 PASS）；
`1`=根坏/缺任一项/空文件/坏目录/结构不完整 `FAIL`；`2`=用法/环境错误。**预检通过只说明
5 项语料就绪，不等于 11/11**；正式签收仍必须按下节在最终发布 commit 实跑 `--require-corpus`。

## 二、打包产物端到端冒烟（Rust 集成测试）

文件 `crates/rgx-cli/tests/release_artifact_smoke.rs` 直接拉起 `env!("CARGO_BIN_EXE_rgx")`
真子进程，补齐第 5 门 artifact smoke 只验 `rgx --version` 的缺口：

| # | 判据 | 反假绿要点 |
|---|---|---|
| ① | `rgx --version` 含包版本 | 退出码 0、输出以 `rgx ` 开头、含 `env!("CARGO_PKG_VERSION")`（当前 `0.2.2`） |
| ② | `ktrans probe --json` 无 RG 环境优雅降级 | 清空 `RGX_KTRANS_BIN` 后真子进程运行：退出码 0、stdout 合法 JSON、不 panic；无 ktrans 时 `found=false` + `degraded=true` + `status` 含「未发现 ktrans，离线只能交付 .ls」 |
| ③ | 开源网格 `m900ib` 走通 `rgx check --json` 全链 | 用 `examples/m900ib/m900ib_rig_mm.json` + 合成程序/模型/远障碍物：合法 JSON、verdict 非 `ERROR`、三段按序出现且无一 `SKIPPED`、`links_with_mesh` 恰好 7 节；不得崩溃/`ERROR` |
| ④ | `rgx mcp` 协议握手 | 真 stdio 子进程发 `initialize` + `notifications/initialized` + `tools/list`：`serverInfo.name=rgx`、版本与包版本一致、返回 **15 个工具**（名字唯一：`list_models` / `fk` / `ik` / `parse_ls` / `sample_program` / `check_collision` / `diff_golden` / `check_program` / `check_batch` / `scan` / `emit_ls` / `validate_chunk` / `compat_ls` / `diff_rg` / `studio_apply_ops`）；关闭 stdin 后退出码 0、无 panic |

同时由 `crates/rgx-cli/tests/docs_desensitize.rs` 守住文档去敏；`docs_claims.rs` 守住本清单
的 **15 个工具**口径与 README / release notes 声明。

## 三、本地离线验收命令

构建目录放在仓外 target（不要把 target 堆到 C 盘；示例按本机调整）：

```bash
export CARGO_TARGET_DIR=/path/to/rgx-target   # 独立于其他 worktree，避免共享 target 串源

cargo fmt --all -- --check
cargo clippy -p rgx-cli --all-targets -- -D warnings
cargo test -p rgx-cli --test release_artifact_smoke --test docs_claims --test docs_desensitize
cargo build --release -p rgx-cli -p rgx-viz

# 本地完整离线门禁（含 release 构建；无语料真源时 6/11 PARTIAL + 5 SKIP）
python3 scripts/gate_core.py
```

语料真源到手后的只读预检（先确认 5 项齐备，再跑正式 11 门）：

```bash
RGX_CORPUS_DIR=/path/to/corpus python3 scripts/corpus_precheck.py
# 期望：PASS (corpus precheck): 5/5 语料项齐备（只读预检；正式 11/11 仍以 gate_core 为准）
```

语料真源齐全时在最终发布 commit 上签收（SKIP 判 FAIL）：

```bash
RGX_CORPUS_DIR='D:\roboguide-rust-data' \
  pwsh scripts/release-gate.ps1 -RequireCorpus
# 或 WSL/Linux：
RGX_CORPUS_DIR=/mnt/d/roboguide-rust-data bash scripts/gate.sh --require-corpus
# 期望：RELEASE GATE PASSED - ok to ship (11/11 gates)
```

## 四、产物检查与边界

- `rgx --version` 必须含 `0.2.2`；release 产物路径以 `CARGO_TARGET_DIR/release/` 下
  `rgx`（Windows 为 `rgx.exe`）为准，或由 `RGX_RELEASE_BIN` 显式指定。
- 公网开源包**不带** `ktrans.exe` 等厂商专有二进制：没有 ktrans 时 `rgx ktrans`
  明确降级为「离线只能交付 `.ls`」，不 panic、不绕过许可。
- `examples/m900ib/` 是 BSD-3-Clause 开源视觉网格示例（非 FANUC 私有 `.csb`/`.def`、
  非产线数据/金标准），只作可视化与冒烟夹具，不是门禁真源。
- 无头 `rgx-studio-selftest` 不等于真实 Bevy 窗口视觉验收，也不等于采集机语料 11/11。
- 本清单不碰真实控制器/ROBOGUIDE、不改 `scripts/*.py` 生产门禁判据；release prep 只改
  文档/必要测试。

## 五、发布前 owner 门（不做完不许发）

1. **版本级别确认**：本候选新增公开枚举变体（`GeomError::BvhMeshMismatchHost` 等），
   按 0.x minor=breaking 约定 owner 确认按 v0.2.2 说明标注还是升 0.3.0（见 release notes）。
2. **最终候选提交新鲜 11/11**：必须先 `--require-corpus` 通过 11/11（语料缺项时不得签收）；
   同时固定 6 门 + 离线 18 脚本全绿（`test_package_release_ps.py` 在无 pwsh 环境允许明确 SKIP，
   Windows 发布机上应真跑）。
3. **打包与产物验收**：Windows `pwsh scripts/package-release.ps1 -RequireCorpus`（或 owner
   指定入口）生成 `rgx.exe`/`rgx-gui.exe`/zip/`SHA256SUMS`；核验 `--version`、hash 与
   `BUNDLED.txt`；Unix 入口 `bash scripts/package-release.sh`。
4. **tag/Release**：由 owner 打 `v0.2.2` tag、发布 GitHub Release 并上传资产；发布后从
   Release 页下载复核 hash/`--version`（先验产物再答疑）。
5. **不实口径禁令**：无真机/控制器验证、语料门 SKIP 或仅 PARTIAL 时，不得写「11/11 全绿」
   或「真机验收通过」。

## 六、2027-01-02 发布准备新鲜门禁实跑记录

- **执行环境**：当时 main `60bbe74cde585a16ac9624c9987ccba97bb6b39f`（主工作树；随后 `#328` 以普通 merge 并入本分支，未重跑完整 11 门，语料缺项结论不变），
  WSL/Linux 侧 `bash scripts/gate.sh --require-corpus`（与 Windows `release-gate.ps1 -RequireCorpus`
  共用 `scripts/gate_core.py`，判据同一份）；`RGX_CORPUS_DIR=/mnt/d/roboguide-rust-data`，
  独立 `CARGO_TARGET_DIR=/mnt/e/cargo-target-v022-main`。
- **结果（必须原样落卷）**：

  ```text
  PASS  cargo fmt --check
  PASS  cargo clippy -D warnings
  PASS  cargo test --workspace                         # 309.1s
  PASS  cargo build --release -p rgx-cli --bin rgx
  PASS  artifact smoke: rgx --version                  # rgx 0.2.2 (roboguide-rust, phase P0)
  PASS  python budget (py_prod ≤ budget.lines)         # py_prod=14599 budget=15037 headroom=438
  SKIP  tpcheck: .tp vs tpLs oracle                    # tpcheck_corpus.jsonl not found
  SKIP  tpbytes: position byte round-trip              # tpcheck_corpus.jsonl not found
  SKIP  crosscheck: .ls/.tp pairs vs tpLs oracle       # ls_pairs_rg_all.jsonl not found
  SKIP  golden selfcheck: G1.5 zero-claim              # golden/ not found
  SKIP  compat: 真机语料假拒收回归                     # compat_scan/ not found
  OFFLINE SCRIPT TESTS: 17 passed, 1 skipped, 0 failed
    SKIP reason: scripts/test_package_release_ps.py (rc=0，WSL 无原生 pwsh)
  RELEASE GATE FAILED - DO NOT SHIP (6/11 passed, 5 skipped)
  GATE_EXIT=1
  ```

- **缺项（阻断签收，不是绿）**：`D:/roboguide-rust-data` 根目录存在，但本轮缺以下语料/基线真源：
  `tpcheck_corpus.jsonl`（tpcheck/tpbytes 共用）、`ls_pairs_rg_all.jsonl`（crosscheck）、
  `golden/` 目录（golden selfcheck）、`compat_scan/` 目录与 `compat_scan_baseline.json`
  （compat 假拒收回归）。`--require-corpus` 下任何 SKIP 判 FAIL，所以本轮**只能记
  `6/11 passed + 5 skipped, rc=1`，绝不是 11/11，不能签收/发布**。
- **无原生 pwsh 的 SKIP**：`scripts/test_package_release_ps.py` 在 WSL 明确 SKIP；在 Windows
  发布机上用 `pwsh scripts/release-gate.ps1 -RequireCorpus` 应在有 `pwsh`/cargo 的环境真跑该脚本，
  不得把本次 WSL SKIP 写成通过。
- **发布前补救**：补齐上述 5 项语料/基线真源（或在采集机）在最终发布 commit 上重跑
  `--require-corpus`，取得 `RELEASE GATE PASSED - ok to ship (11/11 gates)` 与离线脚本组
  （Windows 入口应无 `test_package_release_ps.py` SKIP）后方可进入 owner tag/Release。
- **2027-01-02 任务 P2 补记**：上节实跑是当时快照（`py_prod=14599 / budget=15037`）。随后新增
  `scripts/corpus_precheck.py` 后按固定余量公式重算为 `py_prod=14855 / budget=15301`（见
  `docs/python-debt-budget.json`）；§六的 6/11+5 skipped 结论与缺项仍有效，并新增只读预检命令：
  `RGX_CORPUS_DIR=/path/to/corpus python3 scripts/corpus_precheck.py`（缺根/空根 `SKIP` exit3、缺项/坏数据
  `FAIL` exit1、5/5 齐备才 `PASS` exit0，**不替代** `--require-corpus`）。

## 七、回退路径

本轮发布准备只改文档与必要测试（CHANGELOG / release notes / README / checklist /
docs_claims / cli_help）；不改生产逻辑、不改门禁判据、不 tag、不发布。单 PR revert 即可
完整回退。
