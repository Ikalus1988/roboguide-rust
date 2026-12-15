# 数据补丁：`limits_cr14.json` 加 `acceptance`（2026-12-15，**已 APPLIED & VERIFIED**）

> 状态：**APPLIED & VERIFIED（2026-12-15，经批准后 apply；见 `docs/c2-apply-verify-plan-a-e2a-2026-12-15.md`）**。
> `D:\roboguide-rust-data\c2-reach\limits_cr14.json` **已 APPLIED**：sha256 `a5e83ee8a416679e482c6fcfc09361ca0a6e3eaf6d5835e8051b57ca5144c23b` → **`3ea2a806a32b06fc48dc26141d7025ea48fdd785411b8c582297d6b9f9561009`**（备份 `review/pre_acceptance/limits_cr14.json`；verify `review/limits_cr14.acceptance_apply_verify.json`）。
> apply 后 559 点重验已通过：25 条 FP 转 outside_limits、101 TP（及 E553/R151/R288）保持可达；详见 `docs/c2-apply-verify-plan-a-e2a-2026-12-15.md`。

## 1. 补丁 diff（精确，历史记录）

外部文件（数据目录，未入库）：
- `analysis_20261215\review\limits_cr14.add_acceptance.diff`
- `analysis_20261215\review\limits_cr14.proposed_with_acceptance.json`
- 原文件备份：`analysis_20261215\review\pre_acceptance\limits_cr14.json`

```diff
--- limits_cr14.json
+++ limits_cr14.proposed_with_acceptance.json
@@ -26,6 +26,11 @@
         360.0003
       ]
     ],
-    "source": "RGXCRX01HandlingPRO1:$MRR_GRP[1].$LOWERLIMS/$UPPERLIMS (rad->deg, read 2026-12-14)"
+    "source": "RGXCRX01HandlingPRO1:$MRR_GRP[1].$LOWERLIMS/$UPPERLIMS (rad->deg, read 2026-12-14)",
+    "acceptance": {
+      "min_j2_plus_j3": -45.527401036153265,
+      "max_wrist_x_mm": 817.3631132126839,
+      "source": "CR-14iA/L measured accepted-surface endpoints 2026-12-15: folded min R147 J2+J3=-45.527401deg (elbow -130.763759deg); extended max R193 wrist_x=817.363113mm; no calibration/threshold change"
+    }
   }
 }
```

端点来源：
- folded 下界 = 已测接受端点 **R147** `J2+J3=-45.527401036153265°`（elbow −130.763759°）；
- extended 上界 = 已测接受端点 **R193** `wrist_x=817.3631132126839mm`；
- **不动标定、不动单轴限位/旧耦合逻辑、不改其他字段**。

## 2. 用临时副本已做的 559 点预验证（不改实际文件）

- 临时副本：`analysis_20261215\limits_cr14_with_acceptance.json`（内容同 proposed）；
  验证记录：`analysis_20261215\review\limits_cr14.acceptance_verify.json`。
- `rgx reach` 559 点：reachable 129→**104**；新增 `outside_limits` **25 条**（17 条旧残留 FP 全部 + Probe①10 中 8 条：
  B530,B531,B533,B534,B538,R018,R203,R441）；**101 个 TP 全保持 reachable**。
- 对应报告 `report_with_acceptance.json`：TP101/FP3(E553,R151,R288)/FN2(R356,R428)/TN453；
  random 496/500=99.20%；gate 仍 false（extreme FP=1 E553；J1 覆盖 27/36<80%，覆盖口径复核另案）。

## 3. apply 后要做的事（等批准）

1. 备份/比对原文件 sha256，应用 `proposed_with_acceptance.json`；
2. 确认实际 `limits_cr14.json` 只多了 `acceptance` 块；
3. 重跑 559 点并确认 reachable 104、25 条转 outside_limits、101 TP 保持；
4. 归档更新后的验证记录；在批准前不动实际文件。
