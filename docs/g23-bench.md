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
| 分位数 | frame_ms 的 p50/p95/max（最近秩法） | 平均值掩盖卡顿；p95 是用户体感的主指标 |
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
| 报告 schema 不认（≠ `rgx/viz-bench/v0.1`） | FAIL | 口径漂移，不许拿旧报告充数 |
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

## 七、报告 schema（`rgx/viz-bench/v0.1`，JSONL 单行）

```json
{"schema":"rgx/viz-bench/v0.1","ts":"2026-11-27T05:00:00Z","tris":500000,"verts":251001,
 "frames":597,"warmup_s":3.0,"measure_s":10.0,"fps_mean":59.85,"frame_ms_p50":16.70,
 "frame_ms_p95":16.92,"frame_ms_max":21.30,"gate_fps":30,"verdict":"PASS",
 "width":1200,"height":700,"vsync":true,"present_mode":"Fifo",
 "gpu":"...","cpu":"...","os":"windows-x86_64"}
```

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
  **未归因**（不写成已解决）：跑分机请让 bench 窗口在前台不遮挡，并以 p95 为稳态指标。
- vsync 口径说明：本机 vsync=Fifo 实测 ~200fps ⇒ 面板刷新率高于 200Hz（240Hz 屏）；
  hp 线 ~120fps 对应 120Hz 面板 ⇒ **「vsync 开」不等于「固定 60」**，两机数字不可直接比。

## 九、环境实测边界（2026-12-20，本机两套环境）

| 环境 | 能否出 GPU fps | 证据 |
|---|---|---|
| **Windows 原生**（本机 RTX 4060） | ✅ 能（本次数据即此路径） | 需 Windows 侧 Rust MSVC 工具链（本机原本**没有**，本次新装 `rustup` 1.98.0-x86_64-pc-windows-msvc + 复用既有 VS2022 BuildTools 14.44）；`cargo build --release -p rgx-viz --features workbench --bin rgx-bench` 退出码 0（8m51s） |
| **WSL2**（本机 Ubuntu 24.04，kernel 6.6.87.2） | ❌ 不能 | ① `ls /dev/dri` ⇒ **不存在**（无 DRI 设备节点）；② `ls /usr/share/vulkan/icd.d` ⇒ 只有 mesa 的 asahi/gfxstream/intel/lvp/nouveau/radeon/virtio，**没有 `nvidia_icd.json`** ⇒ WSL 侧无 NVIDIA Vulkan ICD；③ WSLg X server 未起（`DISPLAY`/`WAYLAND_DISPLAY` 空、`/tmp/.X11-unix` 无 socket）⇒ 无头无窗 |

⇒ **结论**：G2.3 后半的 GPU 数字**必须在 Windows 原生（或带 GPU 的 Linux 桌面）跑**；
WSL 门禁机上跑只会得到「开不出窗口」（bench 退出码 2）⇒ 门禁层把它判 **SKIP**
（`--require-gpu` 时判 FAIL）⇒ **不会**把软件渲染数字写成 PASS。
