# 发包流程（借鉴 ai-robot-backup-checker）

来源：本机 ai-robot-backup-checker 的发版纪律（`npm run test:release` 门禁 + 发版检查单 +
固定名交付 + 双轨分发）。按 roboguide-rust 的形态裁剪，保留骨架、替换实现。

## 一、借鉴对照表

| checker 的做法 | roboguide-rust 对应 | 差异说明 |
|---|---|---|
| 版本号**三处**同步 bump（package.json / Cargo.toml / tauri.conf.json） | workspace **单一版本源** `workspace.package.version`，bin 用 `env!("CARGO_PKG_VERSION")` 自动跟随 | Cargo 继承消掉三处同步痛点，只改一处 |
| 发版门禁 = `npm run test:release` **单命令**（单测+引擎冒烟+误报回归+全库横扫+UI冒烟+build+exe-e2e），红了"不可发版" | `pwsh scripts/release-gate.ps1`：fmt + clippy + test + release build + 产物 `--version` 冒烟（含版本号比对）；P1 起追加语料对拍横扫 / 金标准差分回归 | 门禁层随阶段演进：P0=5 步 → P1+=tpLs 对拍 → P3+=节拍回归 |
| 覆盖桌面**固定文件名**交付 + MD5 与 `target/release/` 比对 | 固定名 `rgx.exe` 交付（不累积版本文件名）+ SHA256 与构建产物比对 + `--version` 实测 | 同款防"下载页=旧窗旧代码"坑：先验产物 hash 与版本号，不一致先换 exe 不改码 |
| 交付双轨：桌面 cp 固定名（日常）+ NSIS 留档传 Releases | 固定名 `rgx.exe`（内部日常）+ `rgx-v{X.Y.Z}-win-x64.zip` + `SHA256SUMS` 传 GitHub Release | 纯 CLI 不需要 NSIS，zip 即可 |
| 发版说明模板（FEAT/CFG/issue 引用 + 用户提示尾注） | `docs/release-notes/v{X.Y.Z}.md` 同款结构，Release body 直接贴 | |
| 自更新 `updates/latest.json`（版本/签名/下载 URL） | **初版不做**；远期若做沿用同款清单格式 | checker 的 portable 自更新（FEAT-18 rename 替换）是重活，CLI 手动换 exe 足够 |

## 二、发版检查单（v0.1.0 起执行）

1. 版本号 bump：只改 `workspace.package.version` 一处，新增 `docs/release-notes/v{X.Y.Z}.md`
2. **门禁全绿**——`bash scripts/gate.sh`（Unix/WSL）与 `pwsh scripts/release-gate.ps1`（Windows）
   调的是**同一份** `scripts/gate_core.py`，判据只有一份；红了不可发版。
   ⚠ 无真源语料的机器只能得到 `PASSED (PARTIAL) - N/11 gates ran, M SKIPPED`：**SKIP ≠ PASS**。
   发版/签收必须强制语料门：`bash scripts/gate.sh --require-corpus` /
   `pwsh scripts/release-gate.ps1 -RequireCorpus`；Windows 打包入口
   `pwsh scripts/package-release.ps1 -RequireCorpus` 会把该开关透传给 `release-gate.ps1`
   （无 `RGX_CORPUS_DIR` 时语料门 SKIP 判 FAIL，不会打印 PARTIAL 放行）。
   第 11 门「compat 真机语料假拒收回归」跑 `rgx compat scan <dir> --baseline <json>`：
   新增拒收 > 0 即 FAIL；语料/基线缺仍 SKIP（签收开关下判 FAIL）。
3. 产物交付：固定名 `rgx`（Windows 为 `rgx.exe`）+ SHA256 实测校验 + `--version` 冒烟。
   **产物位置不看写死的 `target/release`**：门禁侧真源是 `gate_core.py::_rgx_release_bin()`
   （`RGX_RELEASE_BIN` > `CARGO_TARGET_DIR/release` > 仓内 `target/release`）；
   `package-release.sh` 用 **`cargo build --message-format=json` 让 cargo 自己报可执行文件路径**
   （cargo 未报时按上述优先级兜底）；`package-release.ps1` 不读 `RGX_RELEASE_BIN`、也不用
   message-format，而是按 `CARGO_TARGET_DIR` > 仓内 `target` 直接拼 `release\rgx.exe` / `release\rgx-gui.exe`。
4. GitHub Release：tag `v{X.Y.Z}` → 传 zip + SHA256SUMS + release notes
5. 发版后自检：从 Release 页下载 zip，解压跑 `--version`，核对 hash 与版本号
   （防"下载页=旧窗旧代码"，先验产物再答疑，不一致先换 exe）
6. （仅在决定上 crates.io 时）`cargo publish --dry-run` → publish → `cargo add` 自验

## 三、门禁层演进（与验收门对应）

| 阶段 | release-gate 追加层 | 对应判据 |
|---|---|---|
| P0（当前） | fmt / clippy / test / build / 产物冒烟 | G0.1 |
| P1 | + .ls/.tp 对拍横扫（tpLs.js oracle）+ 语料 ≥200 横扫 + compat 假拒收回归（`rgx compat scan --baseline`） | G1.1/G1.2、#275 |
| P2 | + 碰撞构造用例 + 工位互导抽检 | G2.1/G2.4 |
| P3 | + 金标准差分回归（轨迹 ≤0.1° / 节拍 ≤7%） | G3.2/G3.3 |

## 四、发布形态定案（待拍板项见会话评估）

- v0.1.0 = **纯二进制发布**（GitHub Release），不上 crates.io；外部 Rust 用户需求出现后再议
- 版本纪律：0.x 期间 minor = breaking（Cargo 约定），README 声明
- 分支/提交：单人+AI 流水线，沿用 Decompile-pcode 的 PR squash 制或直接 push main；
  修 bug 按修复批次独立 commit，不攒大提交

## 五、两个发包入口与「已知未对齐」

| 入口 | 平台 | 产物集合 | 门禁 |
|---|---|---|---|
| `pwsh scripts/package-release.ps1` | Windows | `rgx.exe` + **`rgx-gui.exe`** + `ktrans.exe`（默认，`-NoKtrans` 可关）+ `BUNDLED.txt` + `rgx-v<ver>-win-x64.zip` + `SHA256SUMS` | 默认跑 `release-gate.ps1`（同 `gate_core.py`） |
| `bash scripts/package-release.sh` | Linux / macOS / WSL | `rgx` + `rgx-v<ver>-<os>-<arch>.tar.gz` + `SHA256SUMS`（**默认不含 `rgx-gui`**，`--with-gui` 才含） | 默认跑 `gate.sh`（同一份判据） |

**产物集合不一致是已知未对齐，不是 bug**：ps1 侧无条件构建 `rgx-gui`（`--features workbench`，
即 Bevy）；sh 侧默认只打离线内核、**不拉** workbench（Bevy 构建重，需要时显式 `--with-gui`）。
注：早先「无 ALSA 的 Linux 会失败」的理由已过期——`crates/rgx-viz/Cargo.toml` 已显式关闭 Bevy 的
`audio`/`gilrs` feature（`cargo build --features workbench` 在 WSL 零 ALSA 可编），
因此这是一项产物集合约定、而非编译障碍。
要对齐两个入口的产物集合，必须同时动 Windows 发版面（另开一条，不混进本线）。

两边都守同一条铁律：**能力指纹自检不过就不许发**（`rgx --version` 版本号对得上、命令/工具真的在产物里）。
sh 侧的指纹清单是 `emit ls` / `validate-chunk` / `check` + `rgx mcp` 的 `emit_ls` / `check_program` / `validate_chunk`
⇒ 任一缺项时脚本会打 `FINGERPRINT FAILED` 并以非 0 退出（`dist/` 可以生成，但**不许发**）。

`dist/` 已在 `.gitignore`（`/dist`）；打包产物**永不入库**，对外分发走 GitHub Release。
