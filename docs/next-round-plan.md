# 下一轮工作计划与「能仿真」判据补齐（2026-12-08 收口）

> **本轮已落地基线（截至 2026-12-08 深夜，均已合入 `main`）**：
> 1. 装载器规则 1–10 + 99 份真实备份全量矩阵 0 误判（`tp=50 / tn=49 / fp=0 / fn=0`，快照纪律入 `docs/requirements.md` v12）；
> 2. C1 后半场工具与协议：`rgx diff-rg`（`fields`/`gaps` 两层、五态含 `coarse`、退出码 `0/1/2/3`）、`docs/rg-diff-protocol.md`（§2.4 当前排他凭据为空集）、`rgx check --json` 上下文指纹；
> 3. C2 RG 侧非 GUI `CHECK_EPOS` 全链打通（手册 Ver.6.31 §A.3.7 p. A-50 `status==0` 即可达，`b3401f3`/`b19468c`），165F 160 点真值已采并归档于 `D:\roboguide-rust-data\rg-probes\2026-12-08\c2\`（`status==0` 共 28 点）；因用户拍板「165F 不适配可接受」，165F 对拍暂停、真值留档；
> 4. 机型冒烟门 `scripts/model_smoke.sh`：全库 156 份 `-3d.def` ⇒ **`pass=117 / fail=1 / skip=38`**（2026-12-09 复跑；首测 `116/2/38` 的差额是 `P350iA_45` def 解析缺陷已修）；用户点名四款常见机型（`R2000iC_210F` / `M-900iB_280` / `M-900iB_360` / `M-900iB_400L`）四判据 + `rgx-studio-selftest` 3D 无头自检均 **9/9**；
> 5. `rgx reach --json` 两处机器可读缺陷（stdout 污染与缺显式 `verdict`）已修，`docs/c2-reach-protocol.md` 已落为 C2 协议真源（`docs/requirements.md` v13）。

---

## 1. 下一轮做什么、不做什么（含 B vs D 正面取舍）

### 1.1 正面取舍：**B（≤1h 修 `P350iA_45` 假不可达）优先级严格高于 D（3D 仿真验收）**

**结论：先花 ≤1 小时清掉 B（P0），再全力推进 D 的无头半场（P1）与真屏验收（P3）。**四条工程理由：

1. **正确性红线先于表现层**：按用户拍板的主验收口径（`docs/requirements.md:127-148` §1.11「与 RG 一致」；§1.5 判据 1「双击可开」已降级为非阻塞 UX 验证），内核数值正确性永远排在窗口渲染之前。
2. **B 不是单机型边缘问题，而是数值雅可比的系统性暗雷**：实查 `crates/rgx-kin/src/ik.rs:418-451`，现行 IK 使用固定步长 `h = 0.01°` 的**单边前向差分**与固定阻尼 `λ = 1e-3`（无自适应衰减）。在长臂机型（约 2–3 m 臂展）上，一阶截断误差可达 `1e-4 ~ 5e-4 mm`，导致本应精确收敛的点停在 `4.4e-4 mm`（0.44 µm——比 G3.1① 的 `0.05 mm` 门严 100 倍！）而被 `ik.rs:454-468` 判 `NotConverged`、再被 `crates/rgx-kin/src/reach.rs:139-146` 归为 `Unreachable`。若不先修，后续跑 210F/280/360/400L 的 C2 对拍或批量体检时随时可能造出假 `FN`，污染归因成本。
3. **ROI 与无阻塞性**：B 纯离线 WSL 可在 ≤1 小时内闭环，立刻把全库 156 def 冒烟门的可修失败清零（`fail: 2 → 1`，仅剩已知未支持的 DH-only `P-700iA-15P`）；而 D 的真窗口验收卡在 Windows 真显示器环境、Bevy 关 `audio` 编译验证与真实连杆资产，不能靠干等 D 来拖着内核暗雷不修。
4. **不拖慢 D**：B 用时 ≤1 小时，修完无缝切入 D 的无头仿真门强化（P1），总节奏更快更稳。

---

### 1.2 下一轮要做（按优先级排序）

| 优先级 | 任务 | 具体动作 | 过门判据（全部机器可验） | 预估耗时 | 卡在谁 |
|---|---|---|---|---|---|
| **P0** | **✅ 已完成（2026-12-09，`a1fedbe`）修 `P350iA_45` 假不可达** | ~~检查 `crates/rgx-kin/src/ik.rs:418-451`：将 0.01° 单边前向差分改为中心差分~~ **实测否决了本行假设**：真因是该 def 第一节写自闭合 `<UnitLink ... />`，旧解析器当它不存在，把 `LinkBase` 与 Axis1 的闭合成一对， Axis1 消失 ⇒ FK 实际只有 5 自由度。真实修法在 `crates/rgx-kin/src/model.rs`（识别自闭合节），**IK 求解器与容差零改动** | ① `cargo test -p rgx-kin` 全绿（含新回归）；<br>② `MODELS="P350iA_45" bash scripts/model_smoke.sh` 输出 `PASS`；<br>③ `bash scripts/model_smoke.sh --all` 达 **`pass=117 / fail=1 / skip=38`**；<br>④ 既有 330L/280L 回归零退化 | **0.5–1 小时** | **已完成**：Lead 独立复跑四条判据全过（`cargo test -p rgx-kin` 158 passed；单机型 `PASS`；`--all` `117/1/38`；330L/280 逐项零退化） |
| **P1** | **补齐 D 离线半场：常见机型无头仿真门 + 解锁 WSL 窗口编译 + `rgx-replay` 升 TCP** | ① 扩展 `scripts/model_smoke.sh`（如 `--sim`）：对常见 7 机型（`R2000iC_210F / 270F / 270R / M-900iB_280 / 360 / 400L / 330L`）追加 `rgx-studio-selftest --def <def> --rgx <bin>`（9/9 强制走 `rgx kin traj` 真路，`crates/rgx-viz/src/studio/selftest.rs:175-182`）与 `rgx-replay` 导 `.rrd`；<br>② 改 `crates/rgx-viz/Cargo.toml:31`：`bevy` 改 `default-features = false` + 按需开渲染/窗口 feature（关 `audio` 绕开 ALSA，落实 `docs/requirements.md` §1.8；✅ **feature 组合已实测落地**，清单与逐项理由见 `crates/rgx-viz/Cargo.toml` 注释，升级 Bevy 必重核）；<br>③ 升级 `crates/rgx-viz/src/replay.rs:25-33`（当前仍画关节空间 `J1/J2/J3 as XYZ`），接 `rgx-kin::fk::forward` 补写 `/traj/{label}/tcp_space` 真实 3D TCP 幽灵线 | ① `bash scripts/model_smoke.sh --sim` 对常见 7 机型全部 `PASS`（每机型 FK/IK/REACH/TRAJ + selftest 9/9 + `.rrd` 字节 `>0`）；<br>② WSL 下 `cargo build -p rgx-viz --features workbench --bin rgx-gui` 退出码 `0`（零 ALSA 报错）；<br>③ `rgx-replay` 单测验证 `.rrd` 含 `/traj/*/tcp_space` 且与 `fk::forward` 残差 `<0.01 mm` | **2–4 小时**（拆 3 个独立小 PR） | **无外部阻塞**（WSL 离线；Bevy feature 组合已于 2026-12-09 实编确认：`rgx-gui` 编得过，见 `crates/rgx-viz/Cargo.toml` 注释） |
| **P2** | **常见机型首轮 C2 ≥100 点正式对拍** | 避开已放弃的 `165F`，在 Windows RG 采集机选一台同时具备「常见 6 轴机型 + 有 `-3d.def` + 有运行工位」（如既有 330L `RGX330L_HT` 或 `210F`/`280` 工位，**可用工位清单 `[待实测]`**）：先按 `docs/rg-check-probe-plan.md` §P1-A 采 `$MRR_GRP[1]` 限位表，再按 `docs/c2-reach-protocol.md` 生成冻结集（`random ≥100` + `grid ≥20` + `boundary ≥20` + `extreme ≥10`），跑通 RG `CHECK_EPOS` ↔ `rgx reach --limits-file --json` 并落盘 `rgx-c2-reach-report/v0.1` | ① 产出 `rgx-c2-reach-report/v0.1` JSON，`excluded == 0`、`limits_applied == true`、`random_comparable >= 100`、`extreme_tn_recall_pct == 100%`；<br>② 若 `agreement_random_pct >= 98.0%` ⇒ 该快照四元组 C2/G2.2 过门；若 `<98%` ⇒ `mismatches[]` 100% 归因（暴露如 `CouplingLimit` 未接 `IkOptions` 的真缺陷） | **0.5–1 人日** | **卡在 Windows ROBOGUIDE 常见机型工位窗口** |
| **P3** | **D 的真显示器窗口验收（UX 补证）** | 在带真实显示器的 Windows 机跑 `rgx-gui.exe` 与 Rerun Viewer 打开 `.rrd`，载入常见机型（如 `R2000iC_210F` / `M-900iB_360`）与程序轨迹，走通 §2.2 的真屏 5 项核验（含导出 `.ls` 过 `rgx compat ls`） | ① `rgx-gui.exe` 3 秒内建窗、退出码 `0`；<br>② 留 2 个不同时间点截图证实连杆与轨迹视觉推进无异常；<br>③ 导出 `.ls` 经 `rgx compat ls --require-rg-loadable` 退出码 `0` | **1–2 小时**（依赖 P1 窗口编通） | **卡在 Windows 真显示器实机 + 人类目视确认** |
| **P4** | **C（`P-700iA-15P`）已提前完成，只剩 E（C3/C6）** | ~~C：增 `<DhParameter>` 解析分支~~ **实测否决该假设**：该 def 的 `<DhParameter>` 只是 `KinematicCode` 标记，真几何在第 5 个 `<RobotCadFile>` 里；已改为「取第一个带串联关节链的变体」（`e6a6b56`，`--all` 达 `118/0/38`）；E：<br>② E：升级 ≥20Hz/125Hz Profiler 采样链对接 `rgx-golden/v0.1` 并补速度包络/CNT 混合模型（`docs/error-bands.md` D4/D5） | ① `MODELS="P-700iA-15P" bash scripts/model_smoke.sh` 过门；<br>② `rgx golden diff` 同程序双跑 G0.3 `DIFF CLEAN` 后过 G3.2/G3.3 | C：0.5–1 人日；<br>E：数人日（待采样与建模窗口） | C：无阻塞但收益低；<br>E：**卡在搬运工位 125Hz Profiler 采样链 + 速度包络建模** |

---

### 1.3 下一轮明确不做（止损与防跑偏红线）

1. **不再投入非 GUI 碰撞取数（C1 碰撞两项）**：`frvirtual.exe` 无 3D CAD 网格，碰撞位于 PC 侧 CHUIWorld、`roboguide-mcp` 明确归入 `no_3d_tool`（`docs/rg-check-probe-plan.md:973-975`）。C1 的 `fully_compared` 诚实保持 `false`（退出码 `3`），不编造通道。
2. **不给 `165F` 造假 def 或强行补 165F 对拍**：用户已拍板 `165F` 不适配可接受，已采 160 点真值归档留证即可。
3. **不抢跑 `P-700iA-15P`（DH-only）**：仅覆盖 1/156 台非常见喷涂机型，不抢占 P0–P2 资源。
4. **不自研新 3D 渲染器 / 不手搓中文 IME / 不逆向 `.csb`**：严守 `docs/requirements.md:265-266` 与 ADR-003；真实连杆网格由用户从合法渠道导入开放格式（STL/OBJ/glTF）。
5. **不把无头自检 9/9 或 `model_smoke.sh` 宣称为「与 RG 一致已验」或「真窗口已验」**。

---

## 2. 「基本功能齐全」判据补齐（把「能用、能仿真、能运动」拆到可机器验）

现行 `scripts/model_smoke.sh:8-12` 只盖了 `FK / IK / REACH / TRAJ` 四项。下面把用户原话「常见机型要能用、能仿真、能运动」补齐为**两层 19 条判据**：严格切分「**现在就能无头过门（14 条）**」与「**必须有真显示器才能过门（5 条）**」。

### 2.1 现在就能无头过门的机器判据（WSL / CI 零显示器，全自动退出码 0/1）

| 编号 | 维度 | 具体命令 / 工具入口（仓内已存在） | 机器可验过门条件 | 当前状态 |
|---|---|---|---|---|
| **S1** | 能用 · 模型解析 | `rgx kin models <m>`（`scripts/model_smoke.sh:43-52`） | 首行 `joints=6`（非 6 轴标 `SKIP`，不混入 PASS/FAIL） | 已进 `model_smoke.sh` |
| **S2** | 能用 · FK | `rgx kin fk <m> --j 10,20,30,40,50,60`（`model_smoke.sh:54-62`） | 输出有限 `tcp` 行 | 已进 `model_smoke.sh` |
| **S3** | 能用 · IK | `rgx kin ik <m> --pose <tcp> --json`（`model_smoke.sh:65-73`） | `len(solutions) >= 1` | 已进 `model_smoke.sh`（`P350iA_45` 已于 2026-12-09 修复补全） |
| **S4** | 能用 · 可达 | `rgx reach --model <m> --poses <tcp> --json`（`model_smoke.sh:75-81`） | `points[0].verdict == "reachable"` | 已进 `model_smoke.sh` |
| **S5** | 能运动 · 轨迹采样 | `rgx kin traj moves_synth.json --model <m> --out <traj.jsonl>`（`model_smoke.sh:83-89`） | `samples > 0` 且输出合法 JSONL | 已进 `model_smoke.sh` |
| **S6** | 能仿真 · 连杆装配 | `rgx-studio-selftest --def <def> --rgx <rgx>` 步 1–2/9（`crates/rgx-viz/src/studio/selftest.rs:97-137`） | 6 轴非空连杆网格、总三角面 `> 100`（明确标「占位棱柱，非厂商 CAD」） | **已接入** `model_smoke.sh --sim`（2026-12-10 实测默认 7 机型 7/7） |
| **S7** | 能仿真 · 逐帧连杆驱动 | `rgx-studio-selftest` 步 3–5/9（`selftest.rs:139-253`） | 走 `rgx kin traj` 子进程真路（`samples > 10, dur > 0.5s`）；20 帧全部摆出，首帧 vs 最大差异帧 `≥3` 节世界原点位移 `> 1 mm` | **已接入** `--sim`（走子进程真路；轨迹用脚本生成的纯 J 段程序，见下条说明） |
| **S8** | 能仿真 · TCP 轨迹同源 | `rgx-studio-selftest` 步 6/9（`selftest.rs:12`） | 幽灵线点数 = 有 tcp 采样数；与 `rgx-kin::fk` 偏差 `< 0.01 mm` | **已接入** `--sim`（9 步全绿才算 PASS） |
| **S9** | 能仿真 · 时间轴与导出 | `rgx-studio-selftest` 步 7–8/9（`selftest.rs:13-14`） | 播放 1s 关节变化 `> 1°` 且越尾归零；导出 `moves.json` 段数匹配且可回读 | **已接入** `--sim`（9 步全绿才算 PASS） |
| **S10** | 能仿真 · 离线像素出图 | `rgx-studio-selftest` 步 9/9（`selftest.rs:15-18`） | 480×360 软光栅非背景像素 `> 3000`；首帧 vs 最大差异帧像素不同；写出 PPM | **已接入** `--sim`（9 步全绿才算 PASS） |
| **S11** | 能仿真 · `.rrd` 回放导出 | `rgx-replay <out.rrd> <golden.json>`（`crates/rgx-viz/src/bin/rgx-replay.rs`） | 退出码 `0` 且 `.rrd` 文件字节 `> 0`；TCP 幽灵线已升格：`/traj/{label}/tcp_space` + `tcp_cursor`（`fk::forward`，`6a9a96a`），`.rrd` 不可解码 ⇒ 内容由纯函数单测断言（<0.01mm），实体路径可在字节流里比对 | **已接入** `model_smoke.sh --sim`（2026-12-10 实测默认 7 机型 7/7，`.rrd` 29.8–29.9 KB） |
| **S12** | 能用 · 离线体检不崩 | `rgx check <prog.ls> --model <m> --json` | 退出码 `0` 或 `3`（不崩/非 `2`），`sections[key="reach"].status == "PASS"` | 工具已存在；可选并入 `model_smoke.sh` |
| **S13** | 能用 · `.ls` 装载兼容 | `rgx emit ls ... \| rgx compat ls --require-rg-loadable` | 退出码 `0`（通过 10 条实测装载器规则） | 已在仓内回归门 |
| **S14** | 窗口层可编译不坏 | `cargo build -p rgx-viz --features workbench --bin rgx-gui` | 退出码 `0`（仅证编得过，**不证画得对**） | ✅ **已过门（2026-12-09 实测，P1b）**：`bevy` 改 `default-features = false` + 显式清单，build 退出码 `0`（7m36s，日志零 ALSA / 零 pkg-config）；关的关键两项 = `audio`（→`alsa-sys`）与 `bevy_gilrs`（→`libudev-sys`）。**仅证编得过，不证画得对**（建窗/渲染仍归 §2.2 / P3） |

### 2.1.1 S6–S11 已进冒烟门：怎么跑、怎么读（2026-12-10）

```bash
RGX_ROBOT_LIB="<ROBOGUIDE>/Robot Library" RGX_BIN=/path/to/rgx bash scripts/model_smoke.sh --sim
```

`--sim` 每机型多跑两条（不带 `--sim` 时输出**逐字节不变**，不多跑任何东西）：

- **⑤ 无头 3D（S6–S10）**：`rgx-studio-selftest --def <库>/<m>-3d.def --fixtures <临时> --rgx <rgx>`，
  要 **9 PASS / 0 FAIL**（NOTE 不算失败）。它一次覆盖装配 → 逐帧连杆 → TCP 同源 → 时间轴 → 导出 → 软光栅出图。
- **⑥ `.rrd` 导出（S11）**：`rgx-replay <临时>.rrd tests/fixtures/golden_synth.json`，要退出码 `0` 且字节 `> 0`。

**实测（2026-12-10）**：默认 7 机型 `--sim` 全部 PASS（`9/9`，`.rrd` 29.8–29.9 KB）。

**⑤ 的轨迹程序为什么要换**：仓内 `tests/fixtures/moves_synth.json` 是给 ~0.9 m 级小机造的**笛卡尔**程序，
2.9 m 级的 `M-900iB_400L` 目标点落在近基座不可达区（IK 残差 1977 mm）⇒ 9 步必挂，且
`rgx-replay` 那侧不该为它背锅。脚本因此在临时目录生成一份**纯 J 段**程序（按构造对任何 6 轴机型可达）
喂给 `--fixtures`；4→5→6→7→8→9 的链一条不少。想复现旧口径的 400L 失败，直接用
`rgx-studio-selftest --def …/M-900iB_400L-3d.def`（不带 `--fixtures`）即可。

⚠ **无头口径**：⑤ 是软光栅 + 无窗口业务链，**不等于**真显示器上窗口画对了（见 §2.2 V1–V4）；
⑥ 只证写出合法 `.rrd`，**不等于** Rerun Viewer 真打开能渲染（V5）。

### 2.2 必须有真显示器才能过门的判据（无头替代不了，严禁拿 S6–S14 冒充）

| 编号 | 真屏核验项 | 为什么无头替代不了 | 过门判据（Windows 真机） |
|---|---|---|---|
| **V1** | 真窗口与 GPU Swapchain 启动 | 软光栅不走真显卡驱动、`wgpu` 表面创建与 DWM 合成 | 双击 `rgx-gui.exe` 3 秒内出窗、不黑屏、不闪退、正常退出码 `0` |
| **V2** | 3D 视口相机与渲染正确性 | 无头像素差查不出背面剔除错、视角倒置或深度缓冲错（历史踩过 `view_proj` 序反致 0 像素） | 鼠标旋转/缩放/平移顺滑无裁切，能看清基座到法兰完整 6 轴构型 |
| **V3** | 高 DPI 中文显示与面板布局 | 无头不走系统字体加载与 Windows 125%/150% DPI 缩放 | 中文菜单/状态栏无方块乱码，面板与 3D 视口不互相遮挡 |
| **V4** | 视觉运动连续性与防反轴/穿模 | `≥3` 节位移 `>1 mm` 防不住单节绕错方向转或视觉断节 | 人眼看时间轴拖动 0%→100% 过程中各连杆沿轴平滑联动、TCP 贴合幽灵线 |
| **V5** | Rerun Viewer 真开 `.rrd` | `.rrd` 字节 `>0` 不代表 Viewer 版本/Schema 实际可渲染 | Rerun Viewer 打开 `rgx-replay` 产物正常显示 `t_ms` 时间轴、轨迹线与关节曲线 |

---

## 3. `docs/requirements.md` 是否升 `v14`（判断 + 可粘贴文本）

**判断：必须升 `v14`。**
理由：用户在本轮做出了直接改变范围与验收基线的新拍板（「`165F` 不适配可接受；`210F/270/280/360/400L` 等常见机型必须能用、能仿真、能运动」），且全库 156 def 冒烟快照（`pass=116 / fail=2 / skip=38`）、常见机型 9/9 无头仿真现状、C2 暂停于 165F、以及「占位棱柱 ≠ 厂商 CAD / Bevy 窗口未真屏验 / 已知 2 处 def 失败」均尚未写入需求真源。按 `docs/requirements.md:326` 纪律，必须在同轮落入 `v14`。

### 可粘贴补丁 A：更新 `docs/requirements.md` §1.11 C2 行并补「常见机型基线门」一句（原第 143 行处）

```markdown
| C2 | **可达性对拍**：rgx 判可到的点，RG 也判可到 | `rgx reach` ↔ RG KAREL `CHECK_EPOS`（G2.2 ≥100 随机点 / ≥98% 一致率；协议真源 [`docs/c2-reach-protocol.md`](c2-reach-protocol.md)） | RG 侧非 GUI 零运动通道已实测打通（`b3401f3`/`b19468c`），165F 160 点真值（`status==0` 共 28 点）已归档于 `D:\roboguide-rust-data\rg-probes\2026-12-08\c2\`；因**用户拍板「165F 不适配可接受」**，165F 对拍暂停，待选一台常见机型重启 ≥100 点正式对拍 ⇒ **仍属未过门，不许写成已验** |
```

紧接 §1.11 表格下方追加一段（原第 148 行后）：

```markdown
**常见机型基本功能基线门（2026-12-08 用户定）**：用户原话「165F 不适配可以接受，但 210F/280/270/360/400L 这些常见机型要保证能用、能仿真、能运动」。已落地可复跑冒烟脚本 [`scripts/model_smoke.sh`](../scripts/model_smoke.sh)（全库 156 def 实测 **`pass=116 / fail=2 / skip=38`**；点名四款 210F/280/360/400L 四判据 + `rgx-studio-selftest` 无头 3D 自检均 **9/9**）。「能仿真」的完整机器可验判据与真显示器边界见 [`docs/next-round-plan.md`](next-round-plan.md) §2。
```

### 可粘贴补丁 B：追加到 `docs/requirements.md` §1.12「边界（不许夸大）」末尾

```markdown
- **「无头能仿真（9/9）」≠「真显示器窗口已验」且 ≠「厂商真实 CAD 网格」**：`rgx-studio-selftest`（`crates/rgx-viz/src/studio/selftest.rs`）使用**程序生成的占位棱柱连杆**与 480×360 软光栅出图，仅证明 FK/轨迹/逐帧连杆世界变换/时间轴/导出链路闭环；Bevy 窗口层（`rgx-gui`）因 WSL 侧 ALSA 尚未按 §1.8 关 `audio` 且缺 Windows 真显示器实测，**仍属未在真显示器验证状态**；`rgx-replay` 导出的 `.rrd` 当前仍为关节空间轨迹（`crates/rgx-viz/src/replay.rs:25-33`），待接 FK 升格为真实 TCP 空间；且一套夹具不能通吃所有机型，真实连杆 CAD 仍由用户从合法渠道导入。

- **全库 156 份 def 冒烟门：只剩 1 处失败在账不隐瞒**（2026-12-09 复跑 `pass=117 / fail=1 / skip=38`，`skip=38` 为非 6 轴机型，既不算 PASS 也不算 FAIL）：`P-700iA-15P` 仅含 `<DhParameter>` 无 `<UnitLink>`（解析器拒建空链，属已知未支持形态，需独立 DH 参数化分支）。`P350iA_45` 已修（`a1fedbe`）——原记为「0.44 µm IK 假不可达」是**错的归因**，真因是该 def 自闭合 `<UnitLink />` 使 FK 少一个自由度；原「单边差分雅可比截断误差」假设在本机型上被实测证伪，仅作无证据隐患保留。

- **C3 / C6（轨迹差分与节拍）仍未闭环**：离线轨迹采样缺速度包络与 CNT 混合模型（`docs/error-bands.md` D4/D5），且 RG 侧仍需 ≥20Hz/125Hz Profiler 采样链对拍（`docs/rg-diff-protocol.md` §4.2），不争节拍权威。
```

### 可粘贴补丁 C：追加到 `docs/requirements.md` §二 变更历史表末尾（接在 `v13` 后）

```markdown
| **v14** | 2026-12-08 | **记录用户范围拍板（放弃 165F、保常见机型能用/能仿真/能运动）与全库 156 def 冒烟基线及仿真边界**：① §1.11 更新 C2 行（登记 165F 160 点 RG 真值归档并暂停对拍，待换常见机型重启）并增补常见机型基线门（`scripts/model_smoke.sh` 全库 `pass=116 / fail=2 / skip=38`，点名四款 210F/280/360/400L 四判据 + 3D 无头自检均 9/9）；② §1.12 明确写清三条现存边界：无头 9/9 仅是占位棱柱+软光栅（Bevy 窗口未真屏验、`rgx-replay` 仍为关节空间）、全库已知 2 处失败（`P350iA_45` 0.44 µm 假不可达 + `P-700iA-15P` DH-only def）公开在账、C3/C6 仍待 Profiler 采样与速度包络；③ 关联 [`docs/next-round-plan.md`](next-round-plan.md) 固化下一轮优先级与 14+5 条「能仿真」分级判据 | 用户口头拍板「165F 不适配可接受、常见机型要能用/能仿真/能运动」属正式范围与验收口径变更，必须进需求真源；同时把无头仿真与真屏窗口、占位棱柱与真实 CAD、以及 2 处已知 def 失败全部明账化，防止夸大「已可仿真」 | 用户原话拍板 + Lead 实跑 `scripts/model_smoke.sh` / `rgx-studio-selftest` + Planner 梳理 [`docs/next-round-plan.md`](next-round-plan.md) |
```

---

## 4. 本轮收尾清单（共 5 条：前 3 条今晚必收，后 2 条留下一棒）

1. **【今晚必收】落盘 `docs/requirements.md` v14 与 `docs/next-round-plan.md` 并合入 `main`**
   - 动作：复核 §3 三段补丁与本计划，合入 `main` 并推送，确保用户最新拍板与边界全进仓、不留会话口头账。
2. **【今晚必收】在 `docs/handoff-2026-12-08.md` 补齐本轮终局断点与下棒起点**
   - 动作：末尾追加 1 节「夜场收口」：列齐本轮 5 项已落地成果、165F 160 点真值路径（`D:\roboguide-rust-data\rg-probes\2026-12-08\c2\`）、`model_smoke.sh` 156 def 快照（`116/2/38`），以及「下一棒第一刀 = P0 修 `P350iA_45`（`ik.rs:418-451`）」。
3. **【今晚必收】核对工位与 worktree 卫生（收尾 `git status` 必须干净）**
   - 动作：① 确认 `M4_R558_TEST` 的 `$RMT_MASTER` 已回 `2`、明确记录 `$KAREL_ENB` 当前值（`1` 或归还前已回 `0`，见 `docs/rg-check-probe-plan.md:1005-1009`）；② 清理合并后各 worker worktree 残留未跟踪副本（如 `keen-hawking` 里的旧 `docs/c2-reach-protocol.md` 副本与本计划草稿），保证主仓与活跃分支 `git status` 干净、无未推提交。
4. **【留给下一棒】P0 修 `P350iA_45` 0.44 µm 假不可达 + P1 常见机型无头仿真门与 WSL Bevy 关 `audio` / `rgx-replay` TCP 升格**
   - 理由：涉及修改 `ik.rs` 数值雅可比与 `rgx-viz/Cargo.toml`，须在 WSL 完整跑通 `cargo test --workspace` 与 156 def 全库回归，不适合午夜匆忙改动；下一棒开工首日半天内可全部闭环。
5. **【留给下一棒】P2 常见机型首轮 C2 ≥100 点正式对拍 + P3 Windows 真显示器窗口验收 + P4（`P-700iA-15P` DH-only / C3 / C6）**
   - 理由：依赖独立的 ROBOGUIDE 常见机型工位窗口与真显示器实机时段，按 §1.2 优先级依次排期，不阻塞本轮收口。
