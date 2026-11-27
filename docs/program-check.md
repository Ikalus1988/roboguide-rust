# `rgx check`：程序体检（一条程序 → 一页结论）

> 口径真源。本文与 `docs/reach.md`（可达性）、`docs/self-collision.md`（本体自碰撞）
> 配套；实现入口 `crates/rgx-cli/src/check.rs`，共享口径 `crates/rgx-cli/src/program.rs`。
> 引入缘由见 `docs/handoff-2026-11-27.md` §7。

## 1. 命令

```
rgx check <program.ls|moves.json> --model <label|def>
        [--robot-mesh <rig.json>]        # 连杆网格 ↔ 关节绑定（本体自碰撞）
        [--obstacle <mesh.json|stl|obj>]  # 工位障碍物网格（刀尖碰撞）
        [--tcp-radius mm] [--gap mm] [--dt ms]
        [--check-adjacent] [--limits-file <json>] [--assume-seconds d] [--json]
```

三个检查项各自对应一条老命令，`check` 只是把它们并到一页：

| 检查项 | 缺什么输入 | 老命令 |
|---|---|---|
| 可达性 | 永远跑（`.ls` 取教出来的点；moves.json 取段端点） | `rgx reach` |
| 本体碰撞 | `--robot-mesh` | `rgx selfcheck` |
| 刀尖碰撞 | `--obstacle` | `rgx plan --obstacle` |

## 2. 结论与退出码

| 退出码 | 结论 | 含义 |
|---|---|---|
| 0 | `PASS` | 三项都跑过且都通过 |
| 1 | `FAIL` | 至少一项没过（不可达/超限、本体干涉、刀尖撞障碍物） |
| 2 | — | 用法错或输入错（模型/程序/网格读不了、采样失败） |
| 3 | `INCOMPLETE` | 跑过的都通过了，但有检查项因缺输入没跑 |

**没查 ≠ 查过了没事**：缺输入的检查项标 `SKIPPED`，整体结论最多 `INCOMPLETE`，
不会因为「没撞」就报 PASS。这是本命令与「跑一次看有没有报错」的根本区别。

## 3. 判定细则

- **可达性**：逐点 IK。`OK` = 收敛；`LIMIT` = 位姿够得着但所有解都超出关节限位
  （真机不可执行，按未通过计）；`FAIL` = 不可达（带最好残差）；`ERR` = FK 失败
  （机型未校准，不是几何问题）。给了 `--limits-file` 就按表内限位筛，机型不在表里
  直接失败，不回落成「不限位」。
- **本体碰撞**：连杆网格按关节绑定，**相邻节默认跳过**（`--check-adjacent` 才查）；
  缺网格的节列在 `missing_links` 里（不算通过也不算失败，只是不查那节）。
- **刀尖碰撞**：TCP 标记（八面体，半径 `--tcp-radius`，默认 20mm）vs 障碍物网格，
  tri-tri 窄相 + 间隙体（`--gap`）。`SURFACE` = 表面相交；`CONTAINED` = 标记被障碍物包住。

## 4. 口径纪律

- **采样口径只有一份**：`crates/rgx-cli/src/program.rs`（步长、IK 补关节、CNT 按 FINE
  处理并标 `blend_ignored`、刀尖碰撞判据）。`plan` / `selfcheck` / `check` 都调它——
  同一程序两条命令跑出两个结论，就是口径分叉造成的。
- **未校准的东西自带标记**：FK 还没与 ROBOGUIDE 校准（issue #2 S4），所以结论只在
  「这套运动学」下成立；`--json` 输出里带 `"calibrated": false`。
- **采样失败即整体失败**：不静默跳过采样点（跳过会悄悄改掉碰撞结论）。
- **限位是筛不是 clamp**：clamp 会在边界造出假解。

## 5. 复跑

```bash
# 三项齐（干净夹具）→ PASS，退出码 0
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def \
  --robot-mesh tests/fixtures/rig_synth_clear.json \
  --obstacle tests/fixtures/obstacle_box_far_synth.json

# 近箱 → 刀尖碰撞 FAIL，退出码 1
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def \
  --obstacle tests/fixtures/obstacle_box_synth.json

# 缺输入 → INCOMPLETE，退出码 3
cargo run -p rgx-cli -- check tests/fixtures/program_synth.ls \
  --model tests/fixtures/synth6-3d.def

# 门禁（退出码断言 + 与 plan 的碰撞数对拍）
cargo test -p rgx-cli --test check_cli
```

## 6. 已知边界

- **G2.1 本体侧仍缺真证据**：连杆网格只有合成盒（`tests/fixtures/rig_synth_*.json`），
  真连杆 STL 要 ROBOGUIDE 导出（等 hp 线）。合成夹具证明的是「绑定与判定链路通」，
  不是「真机无干涉」。
- **G2.2 与 RG 的一致率没有分母**：我方侧可达性结论有了，但与 ROBOGUIDE reach 检查
  的一致率需要 RG 侧数据（≥100 随机点位）才能算。
- **UF/UT 未应用**：程序里带非零 UF/UT 的位置，当前按原始 XYZWPR 采样，输出里会
  带 note 说明；真要用必须先拿 `$MNUFRAME` / `$MNUTOOL`。
- **CNT 未建模**：按 FINE 采样并标 `blend_ignored`。
