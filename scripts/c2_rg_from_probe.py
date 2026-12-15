#!/usr/bin/env python3
"""把 C2 探针产物 `c2_rg.json` 转成 `rgx c2 report --rg` 吃的格式。

为什么需要这一步（不是重复造工具）
--------------------------------
`rgx c2 report --rg` 的输入契约是 `{"points":[{"id","status"?,"no_status_reason"?}]}`
（`crates/rgx-cli/src/c2_report.rs::parse_rg_points`），status 语义：`0`=可达、
`!=0`=不可达、**缺省=没答（必须带 `no_status_reason`，枚举见协议 §3.0.2）**。

C2 探针产物（`run_cr14.py` / `c2_run.py` 写的 `c2_rg.json`）是 `per_point[]` 结构；
`any_standard_config` 口径下每点扫 8 组标准构型，`statuses_by_config=[s1..s8]`、
`hit_config`、`ok`（旧 `candidate_set_scan` 产物结构相同，但只能算探索读数，不能当
G2.2 过门依据）。**不能直接把 `status`（=首组 s1）当结论** —— 语义是「任一构型
==0 即可达」（对齐 `rgx reach` 的「存在任一构型可达」）。本脚本就是这个语义的唯一落点：

- `statuses_by_config` 里**任一 ==0** ⇒ `status = 0`（可达）；
- 有返回但无 0 ⇒ `status` = 代表性非零码（优先 `statuses_by_config[0]`，否则首个非空）；
- **没结果**（`statuses_by_config` 缺失/为空/全 None，或 `note == "no_result"`）
  ⇒ `status` 缺省 + `no_status_reason`（默认 `rg_probe_not_executed`）。

跑法::

    python scripts/c2_rg_from_probe.py --probe c2_rg.json --out rg.json
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

# 协议 §3.0.2 铁律 2 的枚举（与 crates/rgx-cli/src/c2_report.rs::EXCLUDED_REASONS 同步）。
EXCLUDED_REASONS = (
    "rg_fk_error",
    "rg_no_status",
    "rg_probe_not_executed",
    "rg_output_missing",
    "rg_read_failed",
    "rg_status_parse_failed",
)


def _as_int(x) -> int | None:
    """只接受整数（bool 不算），其余返回 None。"""
    if isinstance(x, bool) or not isinstance(x, int):
        return None
    return x


def convert_point(pt: dict, missing_reason: str) -> dict:
    """单个探针点 → `--rg` 点。见模块 docstring 的三条映射规则。"""
    if not isinstance(pt, dict):
        raise ValueError("per_point 元素必须是对象")
    pid = pt.get("id")
    if not isinstance(pid, str) or not pid:
        raise ValueError("per_point 元素缺 id")

    sts = pt.get("statuses_by_config")
    sts = [_as_int(s) for s in sts] if isinstance(sts, list) else []

    # 「没结果」：无返回 / 空 / 全 None / 明确标 no_result。
    no_result = (
        pt.get("note") == "no_result"
        or not sts
        or all(s is None for s in sts)
    )
    if no_result:
        return {"id": pid, "no_status_reason": missing_reason}

    # 任意候选 ==0 ⇒ 可达（**不能用主候选 status 代替**）。
    if pt.get("ok") is True or any(s == 0 for s in sts):
        return {"id": pid, "status": 0}

    # 有返回但全非零 ⇒ 不可达，带代表性非零码。
    rep = sts[0] if sts[0] is not None else next((s for s in sts if s is not None), None)
    if rep is None:  # pragma: no cover - all None 已在 no_result 拦掉
        return {"id": pid, "no_status_reason": missing_reason}
    return {"id": pid, "status": rep}


def convert(doc: dict, missing_reason: str = "rg_probe_not_executed") -> dict:
    """探针整份 doc → `--rg` doc。保留 `dataset_id`/`points_sha256` 供报告绑定四元组。"""
    if missing_reason not in EXCLUDED_REASONS:
        raise ValueError(
            "missing_reason 未知：%s（允许：%s）" % (missing_reason, list(EXCLUDED_REASONS))
        )
    per = doc.get("per_point")
    if not isinstance(per, list):
        raise ValueError("探针 JSON 缺 per_point 数组")
    points = [convert_point(pt, missing_reason) for pt in per]
    # 可选元数据：c2 report 只读 points，其余键无害，留着便于追溯。
    out = {"points": points}
    for k in ("dataset_id", "points_sha256", "workcell", "robot_model",
              "rg_config_mode", "rg_config_labels", "rg_config_values", "rg_config_note"):
        if k in doc:
            out[k] = doc[k]
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="c2_rg.json(per_point) → c2 report --rg(points)")
    ap.add_argument("--probe", required=True, help="探针产物 c2_rg.json")
    ap.add_argument("--out", required=True, help="输出 rg.json")
    ap.add_argument("--missing-reason", default="rg_probe_not_executed",
                    choices=list(EXCLUDED_REASONS), help="没结果点的 no_status_reason")
    a = ap.parse_args(argv)
    try:
        doc = json.loads(Path(a.probe).read_text(encoding="utf-8"))
        rg = convert(doc, a.missing_reason)
    except (OSError, ValueError, json.JSONDecodeError) as e:
        print("INVALID:%s" % e, file=sys.stderr)
        return 2
    Path(a.out).write_text(json.dumps(rg, ensure_ascii=False, indent=1), encoding="utf-8")
    reach = sum(1 for p in rg["points"] if p.get("status") == 0)
    un = sum(1 for p in rg["points"] if p.get("status") not in (None, 0))
    noinfo = sum(1 for p in rg["points"] if p.get("status") is None)
    print("points=%d reachable=%d unreachable=%d no_info=%d -> %s"
          % (len(rg["points"]), reach, un, noinfo, a.out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
