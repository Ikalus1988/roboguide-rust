# W4 prod 发版/CI/文档一致性 — 2026-12-05 战报

> 线：W4 prod | 分支：`w4-prod-24h` | 工作目录：`D:\roboguide-rust-wt-w4`（不碰主 checkout）
> 数据真源：`RGX_CORPUS_DIR=D:\roboguide-rust-data` | 日期：2026-12-05

## 一、release-gate 终账：**9/9**（无 SKIP）

两次独立复跑，均为 `RELEASE GATE PASSED - ok to ship (9/9 gates)`：

| # | 门 | 基线跑（不带 -RequireCorpus） | 严格跑（-RequireCorpus） | 原始结论 |
|---|---|---|---|---|
| 1 | cargo fmt --check | PASS 1s | PASS 0.7s | 零 diff |
| 2 | cargo clippy -D warnings | PASS 65.5s | PASS 2.5s | 零告警 |
| 3 | cargo test --workspace | PASS 159.7s | PASS 78.7s | **386 passed / 0 failed**（逐套件求和） |
| 4 | cargo build --release | PASS 240.1s | PASS 2.3s | 含 rgx-cli 产物 |
| 5 | artifact smoke: rgx --version | PASS 0.5s | PASS 0.1s | `rgx 0.1.0-dev.20261124` = Cargo.toml 单源 |
| 6 | tpcheck: 527 .tp vs tpLs | PASS 12s | PASS 2.7s | `tp-pairs=527 ok=527 deferred=98 mismatch=0` |
| 7 | tpbytes: position byte round-trip | PASS 1s | PASS 0.9s | `tp-files=527 positions=1368 bad=0` |
| 8 | crosscheck: .ls/.tp pairs | PASS 1.8s | PASS 1.8s | `pairs=1162 ok=1162 deferred=290 mismatch=0` |
| 9 | golden selfcheck: G1.5 zero-claim | PASS 0.7s | PASS 0.8s | `reports=5 ok=5 SELFCHECK OK` |

- **无 SKIPPED 门**。本机有真源，故默认模式即 9/9；`-RequireCorpus` 复跑同样 9/9。
- 口径提醒（CLAUDE.md）：无真源机器上「5 绿 + 4 SKIP」**不叫 9/9**——本次不是该形态。
- 原始日志：`D:\roboguide-rust-data\ops\2026-12-05\w4-release-gate-baseline.log` /
  `w4-release-gate-requirecorpus.log`

补充实测（非 gate，文档口径用）：

| 指标 | 实测 | 命令 |
|---|---|---|
| tpbytes 全量（两语料） | 1368 + 8474 = **9842 positions bad=0** | `rgx fmt tpbytes` × 2 |
| syntax-coverage（非门禁） | **34/39（87.2%）** missing 5 = CRY/CTVI/RAMPTO/SIGNAL/UPDET_OFS | `rgx fmt syntax-coverage` |
| svcheck sysvars | oracle=95777 match=**93360** diff=51 missing=738 = **97.5%** | `rgx fmt svcheck` |
| svcheck 其余 5 类 | sysmast/sysservo/sysspot/syspress/dcsioc 全 diff=0 missing=0（100%） | 同上逐类 |

## 二、打包冒烟 + CI 审查

### 打包链

- 脚本：`scripts/package-release.ps1`（gate → rgx.exe 固定名 → rgx-gui workbench 构建 →
  SHA256 比对 → `--version` 冒烟 → capability fingerprint → zip + SHA256SUMS）。
- 版本单源：`workspace.package.version = 0.1.0-dev.20261124`（只在根 Cargo.toml），
  `docs/release-notes/v0.1.0-dev.20261124.md` 文件名一致；bin 走 `env!("CARGO_PKG_VERSION")`。
- 产物落 `dist/`（`.gitignore` 已含 `/dist`），**zip 不入库**。
- **冒烟结果（PASS）**：`PACKAGE OK - distgx-v0.1.0-dev.20261124-win-x64.zip`；
  `smoke: rgx 0.1.0-dev.20261124`；`capability fingerprint: OK`；`rgx-gui smoke: OK`；
  产物 `rgx.exe 2530304B` / `rgx-gui.exe 99752448B` / zip `33530427B` / `SHA256SUMS 254B`（LF）。
  日志：`D:oboguide-rust-data\ops6-12-05\w4-package-release.log`。

### CI 审查（`.github/workflows/ci.yml`）

| 检查项 | 结论 |
|---|---|
| YAML 语法 | 正常（单 job，concurrency 取消进行中） |
| 动作版本 | `actions/checkout@v4`、`actions-rust-lang/setup-rust-toolchain@v1`、`Swatinem/rust-cache@v2`；工具链不重复声明版本，交 `rust-toolchain.toml`（channel 1.98.0）自动读取，与仓内 pin 对齐 |
| 假绿排查 | 无 `|| true`、无 `continue-on-error`、无恒 0 退出；`set +e` 仅用于取 `$?` 后立刻断言 |
| corpus 门 | CI 明确不跑（无数据真源）——诚实省略，不是假绿 |
| 门禁脚本自检 | CI 对 preflight/def_coverage/g31_2 做语法+缺输入必非零+HOME_DIR 回归，并跑 8 个离线 python 判据 |
| 本地等价复跑 | test_channel_iface / test_com_conn_reuse / test_rgx_com_identity / test_path_portability / test_mcp_channel / test_lease / test_channel_lease 全过 |

**发现并已修的平台问题（跨线，§6 已登记）**：

- `scripts/calib_channel.py` / `scripts/rg_lease.py` 在 print/raise 用户可见串里裸打 `⇒`
  => Windows GBK 控制台 `UnicodeEncodeError`（红线「控制台别裸打」同类）。
  `test_mcp_channel.py` 本机红 6 条。已把用户可见串 `⇒`→`=>`（docstring 未改语义），
  修复后 **16/16 OK**。Linux CI（UTF-8）本来就绿 => 这是「CI 看不见的平台坑」，按红线修根因。**Lead 02:55 已追认**。
  进一步横扫：7 个 `test_*.py` 的 `print` 裸打 `✓/✗/⇒` 同样会在 GBK 控制台炸
  （`test_preflight_degradation.py` 实测 UnicodeEncodeError）⇒ 统一加
  `stdout.reconfigure(errors="replace")`（根因=控制台编码，不是改断言）。**Lead 02:55 已追认**。

**本机限制（不判假绿）**：

- `test_preflight_false_green.py` 判据 6（假 rgx `exit 7` 须原样传出）在 Git Bash/Windows
  下 3/14 红（returncode=2 = 走了「找不到 rgx」守卫）。CI 在 ubuntu-latest 上该判据有效；
  本地 WSL 又因 worktree `.git` 绝对路径使 git fatal（PROGRESS 已知坑）。根因不在传码逻辑
  （`selrate_local330l*.sh` 已 `exit "$rc"`），是测试夹具跨平台执行面。

## 三、文档一致性订正清单

对照实测。**acceptance-gates.md 判据数字未改**（真源）。

### 已改（陈述性数字/过时陈述）

| # | 文件 | 原文 | 订正 | 出处 |
|---|---|---|---|---|
| 1 | `PROGRESS.md` | 「真金标准 golden 本机不存在」 | 复测更正：golden/ 在本机（5 报告），selfcheck 5/5 | `rgx golden selfcheck D:\roboguide-rust-data\golden` |
| 2 | `docs/plan.md` | 「IK 未开，FK 待 S4 校准」 | FK/IK 已闭合（G3.1① 1226/1226、G3.1② 32/32） | acceptance-gates G3.1 |
| 3 | `docs/plan.md` | 「sysvars 97.7%」 | **97.5%**（93360/95777；旧文算术误差） | `rgx fmt svcheck` |
| 4 | `docs/release-notes/v0.1.0-dev.20261124.md` | 「sysvars 97.7%」 | 97.5% + 订正注 | 同上 |
| 5 | `docs/release-notes/v0.1.0-dev.20261124.md` | 「还不能做 FK/IK」 | 加 2026-12-05 现状订正框 | 发版后 G3.1/G2.1 已闭合 |
| 6 | `docs/plan-2026-12-05-24h-push.md` §6 | （空） | 登记 calib_channel/rg_lease 跨线修复 | 本报告第二节 |

### 请 Lead 裁定（不动真源）

| # | 位置 | 问题 | 建议 |
|---|---|---|---|
| A | `acceptance-gates.md` G1.6 括注 | 「当前 **97.7%**」与实测 **97.5%**（93360/95777=97.48%）不符；97.7% 自 11-20 起算术即误。判据本体「≥95%」不受影响 | 仅改括注为 97.5%（阈值不动），或加勘误行 |
| B | 同上 G1.1 括注 | 嵌套极长（deferred 290 已实测复核一致） | 可读性整理或维持 |
| C | `test_preflight_false_green` 判据 6 | Windows Git Bash 必红（shebang 假二进制） | 测试夹具改 `.exe` 或标 `platform=posix` |

### 已核对一致（无需改）

- crosscheck **1162 / deferred 290 / mismatch=0** —— 多文档一致
- syntax-coverage **34/39（87.2%）** —— 一致
- tpcheck **527**、tpbytes **9842（1368+8474）** —— G1.2 一致
- 测试 **386 passed** —— 与 PROGRESS 最新时间线条一致
- 版本单源 `0.1.0-dev.20261124` —— 三处一致
- README.md —— 无陈旧数字

## 四、红线自检

| 红线 | 自检 |
|---|---|
| 不 hack 门禁/测试/CI 换绿 | 未改断言阈值；只修 GBK 打印崩溃与文档数字 |
| 不加静默 fallback | 未新增 |
| 报数带分母 | 全部带 |
| 产线数据/金标准/zip 不入库 | dist/ 在 .gitignore；未 add 数据 |
| acceptance-gates 判据数字不改 | 未改；97.7% 括注提请裁定 |
| 禁 push | 只 commit 到 `w4-prod-24h` |
| GBK 陷阱 | 发现并修复 `⇒` 裸打 |
| 遇报错先查 MisakaNet | 本场无工具报错类失败 |

## 五、分支与提交

- 分支：`w4-prod-24h`（worktree `D:\roboguide-rust-wt-w4`）
- 提交与文件清单见 `git log --oneline w4-prod-24h` 与各 commit diff
