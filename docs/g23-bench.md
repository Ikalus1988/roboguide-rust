# G2.3 后半判据：50 万三角形 ≥30fps 测量口径（rgx-bench）

> 判据原文（[acceptance-gates.md](acceptance-gates.md) G2.3）：**50 万三角形 ≥30fps**。
> 挂载点 issue #6；工具 = `rgx-bench`（`crates/rgx-viz/src/bench.rs` + `src/bin/rgx-bench.rs`，
> feature `workbench`，门禁快层不拉 Bevy）。本文是**测量口径真源**——先立口径再优化，
> 防「两机两数」。

## 一、一句话

程序生成 **50 万三角形合成场景**，开窗渲染，**剔除 warmup 后**测稳态段帧时，
按 **fps = 稳态帧数 ÷ 稳态实测时长** 判定 ≥30；报告记录**机型指纹**，两机对数先对指纹。

## 二、测量口径（逐项，缺一即口径漂移）

| 项 | 口径 | 为什么 |
|---|---|---|
| 场景 | 三类（`--scene`）：`heightfield` 平滑高度场（基线）/ `links` 管件链（7 节密铺圆柱，连杆形态合成代理）/ `gltf-arm` **合成臂 glTF 装载**（`synth_arm.glb` 夹具 ×N 实例化，走 Bevy 真 glTF 管线=M2 第一项）。生成均确定性、无 RNG/外部资产 | 合成夹具入仓（数据政策）；两次生成逐位相同，任何机器同场景。真工位 STL 三角汤落地后换第三类，**口径不变** |
| 规模 | `--tris` 目标 500000，实际 = `2·cells²` ≥ 目标（报告记实际数） | 判据是下限不是精确值 |
| warmup | 默认 **3s 剔除**，不计入统计 | 首帧含着色器编译/管线创建，混入=虚低 |
| 稳态窗 | 默认 **10s**，逐帧 delta 全记 | 10s 覆盖几十个呈现周期；逐帧留底可算分位数 |
| fps 定义 | **帧数 ÷ 稳态实测时长**（不是 1000/平均帧时） | 抖动帧的调和/算术差在长尾上会给出不同数 |
| 分位数 | `frame_ms` 的 p50/p95/max（最近秩法）；另记**原始墙钟** `raw_frame_ms_*`/`fps_raw_mean`（v0.2，不被 `Time<Virtual>` 250ms 上限截断） | 平均值掩盖卡顿；p95 是用户体感的主指标；`frame_ms_max=250.00` 时是测量上限不是真值（见 §8.3） |
| 尖刺归因（v0.2） | **逐帧序号**记原始墙钟帧时；>100ms 的帧记 `stall_frames` 及当时窗口 `focused`（Win32 `GetForegroundWindow()==hwnd`）/`occluded`（最小化/不可见/中心+四角内点均被别的顶层窗盖住）；非 Windows 或无 HWND ⇒ `window_state_known=false`（不把 false 当「没遮挡」） | 把「max=250ms 尖刺」从猜测变可判：原始真值 + 帧号 + 当时窗口状态（issue #6 待办 1） |
| vsync | 默认 **开（Fifo）**= 用户实际体验口径；`--no-vsync`（Immediate）= Raw 吞吐口径 | 两种都记进报告；**判据默认按 vsync 开**（工作台就是开箱形态） |
| 分辨率 | 默认 **1200×700**（与 rgx-gui 同款钉死） | G2.3 出图确定性；GPU 负载随像素数变 |
| 相机 | 8°/s 绕场慢旋 | 静止构图会被剔除/缓存美化数字 |
| 判定 | `fps_mean ≥ gate`（默认 gate=30=`TARGET_FPS`）→ PASS | 机器可判，退出码 0/1 |

## 三、机型指纹（报告必带，防两机两数）

- `gpu`：**Bevy `RenderAdapterInfo`——渲染实际在用的适配器**（名字/独显核显/后端）；
  可用 `RGX_BENCH_GPU` 环境变量覆盖/离线标注。⚠️ 不取 WMI 第一块：远程桌面/虚拟显示
  驱动会霸占首位（2026-11-27 实测抓错成 OrayIddDriver，真卡是 RTX A500）
- `cpu`：`PROCESSOR_IDENTIFIER`（Windows）
- `os`：`os-arch`；`width/height/vsync/present_mode` 同录
- 对数顺序：**先比指纹再比 fps**。指纹不同 → 数字不可直接比，先解释差在哪。

## 四、复跑命令与退出码

```bash
# 默认口径（50 万 tris，warmup 3s + 稳态 10s，1200x700，vsync on）
cargo run -p rgx-viz --features workbench --bin rgx-bench -- --json bench.jsonl

# Raw 吞吐口径（不封顶）
cargo run -p rgx-viz --features workbench --bin rgx-bench -- --no-vsync --json bench.jsonl

# 快速烟测（不进门禁，只验工具链活）
cargo run -p rgx-viz --features workbench --bin rgx-bench -- --seconds 3 --json /tmp/smoke.jsonl
```

退出码：**0 = PASS**（fps ≥ gate）· **1 = FAIL**· **2 = 用法/环境错误**（含零帧）。
`--json` 每跑追加一行（JSONL，schema `rgx/viz-bench/v0.1`）；不给 `--json` 只出人读摘要。

## 四之二、独立门禁命令（`rgx-bench-gate`，issue #6 切法 2）

**测量器**（`rgx-bench`）与**判定器**（`rgx-bench-gate`）分开：判定器读 JSONL 报告
→ 判 PASS/FAIL/SKIP → 给两腿输出 + 退出码。判定层**零 Bevy、零 feature 门**
（`crates/rgx-viz/src/bench_gate.rs`）⇒ **门禁快层照旧不拉 Bevy**；被它调起的
`rgx-bench` 是 `workbench` feature ⇒ 本命令属**慢层/独立门**（章程 §六分层）。

```bash
# 一键复跑（自动找同目录 rgx-bench；找不到就 --build 让门禁先构建）
cargo run --release -p rgx-viz --bin rgx-bench-gate -- --json gate.jsonl

# 签收机口径：必须真显卡（无 GPU / 软件渲染 ⇒ 判 FAIL，不许 SKIP 冒充 PASS）
cargo run --release -p rgx-viz --bin rgx-bench-gate -- --require-gpu

# 与基线报告比机型指纹（防「两机两数」；指纹不同 ⇒ 默认 FAIL）
cargo run --release -p rgx-viz --bin rgx-bench-gate -- --baseline baseline.jsonl

# 只重判一份归档报告（不跑 bench；无显示机器上复核历史数字）
cargo run --release -p rgx-viz --bin rgx-bench-gate -- --judge bench.jsonl
```

退出码：**0 = PASS** · **1 = FAIL** · **2 = 用法/环境错** · **3 = SKIP**
（SKIP **≠ PASS**：无显示 / 无 GPU / 软件渲染 ⇒ 本机测不出 GPU 数字 ⇒ 记 SKIP；
签收机用 `--require-gpu` 把 SKIP 变 FAIL）。

判定规则（每条对应本文件的一行口径）：

| 情形 | 判定 | 理由 |
|---|---|---|
| 报告 schema 不认（≠ `rgx/viz-bench/v0.2`，兼容旧 `v0.1`） | FAIL | 口径漂移，不许拿旧报告充数（v0.1 无尖刺字段仍可判；v0.2 缺尖刺字段解析即报错） |
| 零帧 | FAIL | 没测到东西 |
| `fps_mean < 门限`（默认 30）或报告自带 `verdict=FAIL` | FAIL | 判据本体 |
| 报告门限 ≠ 本次门限 | FAIL | 两跑口径不一致，数字不可比 |
| GPU 是软件渲染器（llvmpipe / lavapipe / SwiftShader…） | **SKIP**（`--require-gpu` ⇒ FAIL） | CPU 软光栅不是显卡吞吐 |
| GPU 指纹未知（`unknown`） | **SKIP** | 没法确认是不是显卡渲染 |
| 与基线机型指纹不同 | FAIL（`--allow-fingerprint-mismatch` ⇒ 只告警） | 两机两数 = 假绿来源 |

机器腿：`--json <file>` 追加一行（schema `rgx/viz-gate/v0.1`，含 `status`/`exit_code`/
`fps_mean`/`gate_fps`/`gpu`/`cpu`/`os`/`fingerprint_mismatch`/`reasons`/`notes`）；
人腿：终端摘要（口径 + 实测 + 指纹 + verdict）。两腿齐 = 章程双受众不变量。

## 五、两腿（章程双受众不变量）

- **agent 腿**：JSONL 行 + 退出码，可脚本化、可进 CI 消费；
- **人腿**：终端人读摘要（场景/口径/指纹/fps/verdict 五行），无需任何面板操作。

## 六、边界与已知缺口（不隐瞒）

1. **场景是合成的**（高度场/管件链两类），不是工位三角汤——它们是「50 万三角形
   渲染吞吐」的确定性代理；真工位 STL 三角汤（Cindy 侧网格进口已就位）落地后跑
   同口径复测，三组数并排进报告序列。
2. **不进 release-gate 10 门**（**2026-12-20 拍板落地**）：10 门 = 固定 6 门 + 语料 4 门，
   是**引擎/语料面**；Bevy 只能在**慢层/独立门**（章程 §六「CI 分层：gate 快层 / viz 慢层」）
   ⇒ G2.3 后半的机器判据落为**独立门禁命令 `rgx-bench-gate`**（§四之二），
   **不进 10 门计数**（避免把「无 GPU 的 CI 机器」变成 10/10 里的假绿）。
   10 门与 release-gate.ps1/gate.sh **一行未改**。
3. **笔记本独显/核显切换**会让同机两数（GPU 指纹会暴露）；测试机保持插电+高性能电源档。
4. 后台负载（编译/杀软扫描）会拉低 p95；跑分机要安静，报告里 p95 异常时先查负载再查代码。

## 七、报告 schema（`rgx/viz-bench/v0.2`，JSONL 单行）

> v0.2 = v0.1 的 21 个字段 + **14 个尖刺归因字段**（见下）。`rgx-bench-gate` 同时认
> v0.2（当前写出）与 v0.1（旧归档报告，`spike` 为 None）；v0.2 缺任何尖刺字段 ⇒ 严格解析报错。

```json
{"schema":"rgx/viz-bench/v0.2","ts":"2026-11-27T05:00:00Z","scene":"heightfield","tris":500000,"verts":251001,
 "frames":597,"warmup_s":3.0,"measure_s":10.0,"fps_mean":59.85,"frame_ms_p50":16.70,
 "frame_ms_p95":16.92,"frame_ms_max":21.30,"gate_fps":30,"verdict":"PASS",
 "width":1200,"height":700,"vsync":true,"present_mode":"Fifo",
 "gpu":"...","cpu":"...","os":"windows-x86_64",
 "stall_threshold_ms":100.00,"stall_frames":0,"stall_frames_focused":0,"stall_frames_occluded":0,
 "raw_frame_ms_max":21.30,"raw_frame_ms_p50":16.70,"raw_frame_ms_p95":16.92,"fps_raw_mean":59.85,
 "spike_frame_idx":123,"spike_focused":true,"spike_occluded":false,"focused_ratio":1.0000,
 "occluded_frames":0,"window_state_known":true}
```

字段说明（v0.2 追加）：

- `frame_ms_p50/p95/max` = 旧口径，来自 Bevy `Time<Virtual>`（**天然被 `max_delta=250ms` 截断**，兼容性保留）；
- `raw_frame_ms_p50/p95/max`、`fps_raw_mean` = `Time<Real>` 原始墙钟真值（不被截断）；
- `stall_threshold_ms`（默认 100ms）、`stall_frames`、`stall_frames_focused/occluded` = 停顿计数；
- `spike_frame_idx`（原始最大帧的 0 基序号）、`spike_focused`、`spike_occluded` = 尖刺帧当时的窗口状态；
- `focused_ratio`（有焦点帧占比）、`occluded_frames`（被遮挡帧数）、`window_state_known`（窗口状态是否取到真值）；
- 人腿终端摘要同步打印 `尖刺归因` 与 `停顿` 两行。

## 八、实测数据序列（两台机器，指纹不同 ⇒ 数字不可直接比）

> ⚠ **对数顺序：先比指纹再比 fps**（§三）。下表两行**不是同一台机器**，
> 只说明「50 万三角形渲染吞吐与几何形态/装载路径无关」这一条在两台机器上各自成立。

### 8.1 hp 线（RTX A500 Laptop，2026-11-27，issue #6 评论）

| 跑 | 场景 | tris | fps mean | p50 | p95 | verdict |
|---|---|---|---|---|---|---|
| #1/#3 | heightfield | 500,000 | 119.87 / 119.84 | ~8.3ms | ~10.5ms | PASS |
| #4 | links | 500,864 | 120.11 | 8.27ms | 11.38ms | PASS |
| #6 | gltf-arm（合成臂 GLB ×298） | 500,640 | 120.09 | 8.35ms | 10.75ms | PASS |

指纹：NVIDIA RTX A500 Laptop GPU（DiscreteGpu, Vulkan）/ i7-13700H / windows-x86_64。

### 8.2 本机（RTX 4060 Laptop，2026-12-20，`rgx-bench-gate` 落地场）

| 跑 | 场景 | 口径 | tris | fps mean | p50 | p95 | max | verdict |
|---|---|---|---|---|---|---|---|---|
| #1 | heightfield | vsync on (Fifo) | 500,000 | **209.85** | 4.17ms | 4.41ms | 250.00ms | PASS |
| #2 | heightfield | vsync on (Fifo) | 500,000 | **215.98** | 4.16ms | 4.41ms | 250.00ms | PASS |
| #3 | links | vsync on (Fifo) | 500,864 | **191.99** | 4.16ms | 4.41ms | 250.00ms | PASS |
| #4 | heightfield | vsync on (Fifo)（门禁跑的） | 500,000 | **216.42** | 4.16ms | 4.42ms | 250.00ms | PASS |
| #5 | heightfield | **--no-vsync (Immediate)** | 500,000 | **449.56** | 1.65ms | 1.88ms | 250.00ms | PASS |

指纹：**NVIDIA GeForce RTX 4060 Laptop GPU（DiscreteGpu, Vulkan，driver 621.47）** /
Intel64 Family 6 Model 186 Stepping 2（i7-13700H 同代）/ windows-x86_64。

- 判据（≥30fps）在这台机器上余量 **6.4~15 倍**（体验口径 ~200fps / Raw 口径 ~450fps）；
  两台机器都远超门限 ⇒ 50 万三角形吞吐在**普通笔记本独显**上不是瓶颈。
- ⚠ **`max = 250.00ms` 五跑恒定出现**（p50/p95 干净：4.2/4.4ms）⇒ **单帧尖刺**。
  假设：窗口被遮挡/失焦时 Windows 合成器把呈现节流到 ~4Hz（250ms = 4Hz）。
  **已于 2026-12-20 归因（见 §8.3）**：250.00 是 Bevy `Time<Virtual>` 的 `max_delta`
  截断上限；遮挡/失焦节流假设被受控对照否定；原五跑的 >250ms 停顿本身未复现（残余未决）。
- vsync 口径说明：本机 vsync=Fifo 实测 ~200fps ⇒ 面板刷新率高于 200Hz（240Hz 屏）；
  hp 线 ~120fps 对应 120Hz 面板 ⇒ **「vsync 开」不等于「固定 60」**，两机数字不可直接比。

### 8.3 `max=250.00ms` 尖刺归因（2026-12-20，issue #6 待办 1，v0.2 仪器化）

背景：8.2 的 v0.1 五跑都是 `frame_ms_max=250.00`（p50/p95 干净）。本轮在 `rgx-bench`
加尖刺归因（§二/§七 v0.2）：原始墙钟 `Time<Real>`（不被 `Time<Virtual>` 截断）+ `spike_frame_idx`
+ 停顿帧当时窗口焦点/遮挡（Win32 `GetForegroundWindow`、`WindowFromPoint`；非 Windows 标
`window_state_known=false`）。

**结构性发现（250.00 是什么）**：Bevy 0.20.1 的 `Time<Virtual>` 默认
`DEFAULT_MAX_DELTA = 250ms`（`bevy_time/src/virt.rs:86`），旧 `rgx-bench` 用
`Res<Time>`（= `Time<Virtual>`）的 `delta_secs_f64()` 记帧时 ⇒ **任何 >250ms 的帧都被
写成恰好 250.00ms**，那是测量上限，不是停顿真值。v0.2 另用 `Time<Real>` 记
`raw_frame_ms_max`（不会被截断）。

**受控对照**（本机 Windows 原生 / RTX 4060 Laptop / driver 621.47 / Vulkan / 1200×700 /
500k tris / warmup 3s + 稳态 10s；v0.2 二进制，`--json` 落盘）：

命令（二进制品在 E 盘 target）：
`rgx-bench [--no-vsync] --json <out.jsonl>`；窗口焦点/遮挡用小 PowerShell 脚本
`SetWindowPos`/`ShowWindow`/鼠标点击 在测窗中切换（脚本只在本地临时目录，不入仓）。

| 条件（稳态段实测） | 报告中的窗口状态 | fps mean | p50 | p95 | raw max | stall(>100ms) | 结果 |
|---|---|---|---|---|---|---|---|
| 全遮挡 + 失焦（默认；6 跑） | focused=false、occluded=true（全帧） | 239.50~239.91 | 4.16~4.17ms | 4.67~4.72ms | 8.90~10.84ms | 0 | 遮挡+失焦不节流（~240fps） |
| 置顶可见 + 失焦（测中 t+5s 置顶） | occluded=false（440/2398 帧仍为 true）；focused=false | 239.72 | 4.16ms | 4.53ms | 7.97ms | 0 | 仅可见仍 ~240fps |
| 置顶+点击聚焦（测中 t+5s） | focused 后 true、focused_ratio=0.7856；occluded_frames=458 | 239.60 | 4.16ms | 4.51ms | 13.83ms | 0 | 聚焦仍 ~240fps |
| 测中 t+5s 最小化（保持最小化） | focused=false、occluded=true（全帧 6613） | **661.27** | 1.30ms | 3.96ms | 14.17ms | 0 | 最小化反而取消 vsync 等待 → 更快，不是 4Hz 节流 |
| `--no-vsync`（全遮挡+失焦） | focused=false、occluded=true | 593.96 | 1.65ms | 2.04ms | 7.98ms | 0 | Raw 口径与旧数据一致 |

- **旧二进制（v0.1）在同样环境复跑 3 次也无 250ms 尖刺**：fps 239.50/239.92/240.00、
  max 13.81/8.49/7.15ms ⇒ 当前时段原五跑的 >250ms 停顿**未复现**。
- **受控 600ms 暂停对照（证明 clamp 与原始墙钟）**：测中 `NtSuspendProcess` 600ms 再恢复：
  v0.1 报 `frame_ms_max=250.00`、`fps=232.72`、frames=1862（p50 4.17）；v0.2 同时报
  `frame_ms_max=250.00`（兼容字段）与 `raw_frame_ms_max=614.93`、`spike_frame_idx=217`、
  `spike_focused=false`、`spike_occluded=true`、`stall_frames=1`。
- **反推原五跑**：旧 #4 报告（`2026-12-20T11:33:43Z`，frames=2165，fps=216.42，
  p50=4.16ms）的 elapsed=10.0037s vs 按 p50 的 9.0064s，多出 0.9973s ≈ **4 帧 ×
  (250−4.16)ms** ⇒ 约 4 个**孤立**的 >250ms 停顿被截到 250.00；若真是持续 ~4Hz
  节流，10s 应有 ~40 个 250ms 帧（p50≈250ms、fps≈4），与 p50=4.16ms / p95=4.42ms 不符。

**判定（2026-12-20）**：

1. **`max=250.00ms` 的原因已归因**：Bevy `Time<Virtual>` 的 250ms `max_delta` 截断上限；
   实控 600ms 暂停在 v0.1 复现 `250.00`、在 v0.2 显示真值 `614.93`（证据链闭合）。
2. **「遮挡/失焦 ⇒ Windows 合成器把呈现节流到 ~4Hz（250ms）」假设不成立**：全遮挡+失焦、
   仅可见失焦、聚焦、最小化四种受控状态均无 >100ms 停顿，遮挡/失焦仍 ~240fps；
   最小化甚至变成 unthrottled 661fps（与假设方向相反）。
3. **残余未决（不写成已解决）**：原五跑那 ~4 个 >250ms 停顿本身当前 10+ 跑未复现，
   根因**未归因**（不能归到窗口遮挡/失焦；疑当时外部系统/驱动/后台负载停顿，无证据）。
   v0.2 已把 `raw_frame_ms_max`/`spike_frame_idx`/`stall_frames` 与窗口状态落进报告，
   下次复现直接看真值与当时的焦点/遮挡（不再被 250ms 截断误导）。

## 九、环境实测边界（2026-12-20，本机两套环境）

| 环境 | 能否出 GPU fps | 证据 |
|---|---|---|
| **Windows 原生**（本机 RTX 4060） | ✅ 能（本次数据即此路径） | 需 Windows 侧 Rust MSVC 工具链（本机原本**没有**，本次新装 `rustup` 1.98.0-x86_64-pc-windows-msvc + 复用既有 VS2022 BuildTools 14.44）；`cargo build --release -p rgx-viz --features workbench --bin rgx-bench` 退出码 0（8m51s） |
| **WSL2**（本机 Ubuntu 24.04，kernel 6.6.87.2） | ❌ 不能 | ① `ls /dev/dri` ⇒ **不存在**（无 DRI 设备节点）；② `ls /usr/share/vulkan/icd.d` ⇒ 只有 mesa 的 asahi/gfxstream/intel/lvp/nouveau/radeon/virtio，**没有 `nvidia_icd.json`** ⇒ WSL 侧无 NVIDIA Vulkan ICD；③ WSLg X server 未起（`DISPLAY`/`WAYLAND_DISPLAY` 空、`/tmp/.X11-unix` 无 socket）⇒ 无头无窗 |

⇒ **结论**：G2.3 后半的 GPU 数字**必须在 Windows 原生（或带 GPU 的 Linux 桌面）跑**；
WSL 门禁机上跑只会得到「开不出窗口」（bench 退出码 2）⇒ 门禁层把它判 **SKIP**
（`--require-gpu` 时判 FAIL）⇒ **不会**把软件渲染数字写成 PASS。

**本轮复跑环境记录（2026-12-20，issue #6 待办 1，v0.2 尖刺归因）**：

- 构建/跑分：Windows 原生 `CARGO_TARGET_DIR=E:\cargo-target-rust cargo build --release -p rgx-viz --features workbench --bin rgx-bench --bin rgx-bench-gate` 退出码 **0**（`rgx-viz` 增量 13.7s；全量首建 8m36s，target 全在 E 盘）；`rgx-bench.exe` 在 Windows 桌面会话实测出 §8.3 数据；`raw-window-handle 0.6` 复用 Bevy 依赖树已有版本（Cargo.lock 0.6.2，无新增下载）。
- 门禁/单测：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 在 WSL Ubuntu 24.04（`CARGO_TARGET_DIR=/mnt/e/cargo-target-rust-wsl`）与 Windows 原生分别跑（实测输出见 PR / handoff）；**WSL 读 Windows worktree 的已知环境坑**：worktree `.git` 指针是 Windows 路径（`gitdir: C:/...`），Linux git 拼不出 ⇒ `rgx-fmt` 的 `git_tracks_all_32_malformed_fixtures` 在 WSL 红，**不是代码回归**（Windows 侧复跑为绿）。
- 尖刺探针只在 Windows 上取真值：焦点用 Win32 `GetForegroundWindow()==hwnd`（Bevy `Window::focused` 初值 true、从未获焦时不发事件 ⇒ 会假报 true，实测抓到）；遮挡用 `IsIconic`/`IsWindowVisible`/`WindowFromPoint`+`GetAncestor`；非 Windows 一律 `window_state_known=false`（没有判据就不冒充已观测）。
