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

退出码：**0 = PASS**（fps ≥ gate）· **1 = FAIL** · **2 = 用法/环境错误**（含零帧）。
`--json` 每跑追加一行（JSONL，schema `rgx/viz-bench/v0.1`）；不给 `--json` 只出人读摘要。

## 五、两腿（章程双受众不变量）

- **agent 腿**：JSONL 行 + 退出码，可脚本化、可进 CI 消费；
- **人腿**：终端人读摘要（场景/口径/指纹/fps/verdict 五行），无需任何面板操作。

## 六、边界与已知缺口（不隐瞒）

1. **场景是合成的**（高度场/管件链两类），不是工位三角汤——它们是「50 万三角形
   渲染吞吐」的确定性代理；真工位 STL 三角汤（Cindy 侧网格进口已就位）落地后跑
   同口径复测，三组数并排进报告序列。
2. **暂不进 release-gate**：先立口径（本文）+ 拿到本机首批数据，再决定进门禁哪一层
   （章程 CI 预算：Bevy 构建隔离在 workbench，gate 快层不拉 Bevy ⇒ 进门禁也只能进
   慢层/独立门，且 windows CI 无 GPU 会是软件渲染数字——这是拍板项，不抢先）。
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
