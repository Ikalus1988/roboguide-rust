# 金标准 Schema（rgx-golden/v0.1）与差分口径

契约唯一实现在 `crates/rgx-drive/src/golden.rs`（validate/diff 只有这一份）；
采集入口 `scripts/collect_golden.py`；CLI 校验 `rgx golden validate|diff`。

## 文件格式

```json
{
  "schema_version": "rgx-golden/v0.1",
  "program": "UHSCTA",
  "robot_model": "M-10iA/12",
  "source": { "tool": "ROBOGUIDE", "version": "9.40", "collected_by": "tp_sm+http-kcl" },
  "collected_at": "2026-11-17T12:00:00Z",
  "samples": [ { "t_ms": 0, "j_deg": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] } ],
  "profiler": {
    "total_s": 7.2, "motion_s": 6.8, "io_wait_s": 0.4,
    "segments": [ { "line": 1, "label": "J P[1]", "t_s": 0.8 } ]
  },
  "meta": { "collector": "collect_golden.py", "program_run": "cycle-1" }
}
```

校验规则（`validate`）：schema 版本匹配、program/robot_model 非空、samples 非空、
t_ms 严格递增、total_s > 0、motion/io_wait 非负。

## 差分容差（默认值 = 门禁判据）

| 量 | 容差 | 出处 |
|---|---|---|
| 关节角逐点偏差 | ≤ 0.1° | G3.2（CNT 混合段单列误差带，v1 暂不区分） |
| 节拍 total_s 偏差 | ≤ 7%（搬运类目标 3%） | G3.3 |
| 时间栅格 | t_ms 逐点相等（P0 口径） | G0.3 幂等前提 |
| 分段节拍 | 只记 max_segment_delta_pct 供参考，不设门 | — |

## 采集流程（G0.2，需 R558LAB 实测校准）

1. 工位起活：`restart_workcell.py R558LAB --relaunch`（roboguide-mcp）
2. 控制器干净引导：`tp_sm.py --power-restart`（注意 5–7 分钟慢引导，等待窗 ≥600s）
3. 跑程序：`tp_sm.py --cycle --rounds 1 --program <PROG>`
4. 采样钩子：HTTP KCL/CGTP 轮询当前关节角 → samples.json（固定采样率）
5. Profiler 导出：RG Test-Run → Profiler 弹窗 → profiler.json（tp_sm 扩展 TODO）
6. 组装+校验：`python -I scripts/collect_golden.py ...` → `rgx golden validate`

**幂等判据（G0.3）**：同一程序采集两次，`rgx golden diff a.json b.json` 必须 DIFF CLEAN；
不 CLEAN 先修采集管道，不得开工位侧对拍。

## 金标准集要求（G0.2）

≥5 个代表程序 × ≥2 机型（PNS 搬运 / MH / 点焊类各覆盖），存
`D:\roboguide-rust-data\golden\`（不入库）。程序选择随 P0 采集日定稿，命名
`<PROG>__<model-slug>.json`。
