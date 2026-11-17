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
| 时间栅格 | **插值对齐**（`diff_aligned` 默认口径）：在 a 的栅格上对 b 线性插值；b 缺覆盖或空洞 >250ms 记 violation | G0.3 幂等前提 |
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

## 现场实测注记（2026-11-17 R558LAB 采集侦察）

- **通道**：控制台 9101 为死壳（登录无回显，四组凭据全试）→ 走 HTTP KCL 兜底
  （`--unprotect` 解锁后 RUN 在 `CMDS[12]`，经验库已记）；RESTORE 会把 RUN 重新锁上，
  采样脚本默认采完恢复、`--no-restore` 连续采集时保持解锁。
- **闸门**：`$RMT_MASTER` 电源重启后复位为 2，必须重设 1（否则 RUN 回
  `NETWORK is the master device`）；采样脚本已内置该闸门。
- **CURPOS.DG 格式**：`Joint   N:      0.00`（V9.40 SpotTool+），解析器已适配。
- **⚠️ 运动数据拦路虎**：R558LAB 是 **SpotTool+** 软件工位——TP 运动位置需要 SPOT
  应用数据（MUAP），搬运模板程序（pushoff/grippart 等 pal_fc 族）RUN 时回
  `No application data` 或零位移；先例（MOVE_HOME 跑到 INTP-311）证明执行通道能动，
  缺的是位置/应用数据。两条解法待下场验证：
  1. **KAREL 运动探针**：KAREL 位置是计算量（CURPOS()+偏移），可能绕开 MUAP 要求；
     注入链走经验库的 UD1+COPY，KTRANS 编译注意出参独立目录。
  2. **搬运软件工位**：从搬运机型真实备份（PR 有数据）建第二工位（from-backup 路线），
     顺带解决"≥2 机型"要求。
- FTP 21 端口是禁区（碰一下控制器就挂，ESET WFP）——列文件用 HTTP `DIRECTORY MD:*.*`
  或 FTP 主动模式短连接，长传一律走 UD1 目录直投。
- **⚠️ 单控制器时分复用**：R558LAB / HandlingPRO1 / B2_FE135R1_0524_MH 的 services.txt
  端口配置完全相同（3002/9099/9000/3080），全机同一时刻只能跑一台控制器；端口身份
  会漂移（Hostname ROBOT vs ROBOT1），**动手前必须用磁盘 services.txt + CURPOS Hostname
  双重钉身份**，多会话并行时先跨会话协调资源（2026-11-17 实录）。
- **SYST-302 PFR 循环拦运动但不拦 RUN**：RUN 照样回「1 RUN」，MOVE 却死在行上
  （实证死在 KAREL 第 18 行 MOVE）；ERRALL 里 `SYST-042 DEADMAN defeated` + `SYST-302
  Please power off` 成对出现即此态。清法=正规电源重启（tp_sm --power-restart）。
- **电源重启后 `$RMT_MASTER` 复位为 2**：必须重设 1，否则 RUN 回 `NETWORK is the master
  device`；引导后 30–45s 内命令全是瞬态（initialized/Protected 均按经验库重试）。
- **KAREL 运动绕开 MUAP**：`CURJPOS(0,0)`→`CNV_JPOS_REL`→改关节数组→`CNV_REL_JPOS`→
  `MOVE TO jp`（JOINTPOS 直接可 MOVE），实测 J1 ±15° 采到满幅；注入链
  UD1 直投→`COPY UD1:X.PC MD: OVERWRITE`（回显 "Copied"）→SHOW PROG 验在册→RUN。
  KTRANS 编译：源码放纯英文目录，产物=源目录小写 .pc；WRITE 的 `:w:d` 格式符不支持 REAL。
