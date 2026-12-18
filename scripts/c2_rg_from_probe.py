#!/usr/bin/env python3
"""把 C2 探针产物 `c2_rg.json` 转成 `rgx c2 report --rg` 吃的格式。

为什么需要这一步（不是重复造工具）
--------------------------------
`rgx c2 report --rg` 的输入契约是 `{"points":[{"id","status"?,"no_status_reason"?}]}`
（`crates/rgx-cli/src/c2_report.rs::parse_rg_points`），status 语义：`0`=可达、
`!=0`=不可达、**缺省=没答（必须带 `no_status_reason`，枚举见协议 §3.0.2）**。

C2 探针产物（`run_cr14.py` / `c2_run.py` 写的 `c2_rg.json`）是 `per_point[]` 结构；
`any_standard_config`（8 构型）与 `turn_grid_72`（72 构型）口径下每点扫多组构型，
`statuses_by_config=[s1..sN]`、`hit_config`、`ok`。**不能直接把 `status`（=首组 s1）
当结论** —— 语义是「任一构型==0 即可达」（对齐 `rgx reach` 的「存在任一构型可达」）。
本脚本就是这个语义的唯一落点：

- `statuses_by_config` 里**任一 ==0** ⇒ `status = 0`（可达）；
- 有返回但无 0 ⇒ `status` = 代表性非零码（优先 `statuses_by_config[0]`，否则首个非空）；
- **没结果**（`statuses_by_config` 缺失/为空/全 None，或 `note == "no_result"`）
  ⇒ `status` 缺省 + `no_status_reason`（默认 `rg_probe_not_executed`）。

同时支持从「批次清单 + 每批原始 `FR:` 文本」断点汇总探针 JSON：
- `batches.json` + `raw/<karel>.txt`（每批 `begin ...` / `cfg` / `p i c j s st` / `end ...`）；
- 严格校验 begin/end 标记、点数/构型数与 `(i,j)` 全覆盖，缺批或半截批列出待跑清单；
- `--out` 已存在时默认作为检查点续跑（已完整批次可复用），`--allow-partial` 写出不完整检查点。

跑法::

    python scripts/c2_rg_from_probe.py --probe c2_rg.json --out rg.json
    python scripts/c2_rg_from_probe.py --manifest batches.json --raw-dir raw --out c2_rg.json
"""
from __future__ import annotations

import argparse
import json
import re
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
SUPPORTED_CONFIG_COUNTS = (8, 72)

_BEGIN_RE = re.compile(
    r"begin\s+(\S+)\s+mode=\s*(\S+)\s+base=\s*(-?\d+)\s+points=\s*(\d+)"
)
_CFG_RE = re.compile(r"cfg\s+(\d+)\s+cnv=\s*(-?\d+)")
_ROW_RE = re.compile(r"p\s+(\d+)\s+c\s+(\d+)\s+s\s+(-?\d+)")
_END_RE = re.compile(r"end\s+(\S+)")


class IncompleteBatchError(ValueError):
    """批次原始输出缺少 begin/end 或尚未跑完（可续跑）。"""


def _as_int(x) -> int | None:
    """只接受整数（bool 不算），其余返回 None。"""
    if isinstance(x, bool) or not isinstance(x, int):
        return None
    return x


def convert_point(pt: dict, missing_reason: str,
                  expected_count: int | None = None) -> dict:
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

    if expected_count and len(sts) != expected_count:
        raise ValueError(
            f"{pid}: statuses_by_config 长度 {len(sts)} != 期望 {expected_count}"
        )

    # 任意候选 ==0 ⇒ 可达（**不能用主候选 status 代替**）。
    if pt.get("ok") is True or any(s == 0 for s in sts):
        return {"id": pid, "status": 0}

    # 有返回但全非零 ⇒ 不可达，带代表性非零码。
    rep = sts[0] if sts[0] is not None else next((s for s in sts if s is not None), None)
    if rep is None:  # pragma: no cover - all None 已在 no_result 拦掉
        return {"id": pid, "no_status_reason": missing_reason}
    return {"id": pid, "status": rep}


def expected_config_count(doc: dict) -> int | None:
    """从探针 doc 元数据推断每点应有的构型数（旧 8 / 新 72）。"""
    n = _as_int(doc.get("rg_config_count"))
    if n and n > 0:
        return n
    mode = doc.get("rg_config_mode") or doc.get("config_mode") or doc.get("mode")
    if mode == "turn_grid_72":
        return 72
    labels = doc.get("rg_config_labels") or doc.get("config_labels")
    if isinstance(labels, list) and labels:
        return len(labels)
    return None


def convert(doc: dict, missing_reason: str = "rg_probe_not_executed") -> dict:
    """探针整份 doc → `--rg` doc。保留 `dataset_id`/`points_sha256` 供报告绑定四元组。"""
    if missing_reason not in EXCLUDED_REASONS:
        raise ValueError(
            "missing_reason 未知：%s（允许：%s）" % (missing_reason, list(EXCLUDED_REASONS))
        )
    per = doc.get("per_point")
    if not isinstance(per, list):
        raise ValueError("探针 JSON 缺 per_point 数组")
    expected = expected_config_count(doc)
    points = [convert_point(pt, missing_reason, expected) for pt in per]
    # 可选元数据：c2 report 只读 points，其余键无害，留着便于追溯。
    out = {"points": points}
    for k in ("dataset_id", "points_sha256", "workcell", "robot_model",
              "rg_config_mode", "rg_config_labels", "rg_config_count",
              "rg_config_values", "rg_config_note"):
        if k in doc:
            out[k] = doc[k]
    return out


def parse_raw_batch(text: str, prog: str | None = None, mode: str | None = None,
                    n_points: int | None = None,
                    n_configs: int | None = None) -> dict:
    """解析单批原始 FR 文本；begin/end 缺失算未完成（IncompleteBatchError）。"""
    begins = list(_BEGIN_RE.finditer(text))
    ends = list(_END_RE.finditer(text))
    if not begins:
        raise IncompleteBatchError("begin marker missing")
    if len(begins) != 1:
        raise ValueError(f"expected 1 begin marker, got {len(begins)}")
    if not ends:
        raise IncompleteBatchError("end marker missing")
    if len(ends) != 1:
        raise ValueError(f"expected 1 end marker, got {len(ends)}")
    bm, em = begins[0], ends[0]
    if em.start() < bm.end():
        raise ValueError("end marker precedes begin marker body")
    b_prog, b_mode, b_base, b_points_s = bm.groups()
    end_prog = em.group(1)
    if end_prog != b_prog:
        raise ValueError(f"end marker program {end_prog!r} != begin {b_prog!r}")
    if prog is not None and b_prog != prog:
        raise ValueError(f"begin program {b_prog!r} != expected {prog!r}")
    if mode is not None and b_mode != mode:
        raise ValueError(f"begin mode {b_mode!r} != expected {mode!r}")
    b_points = int(b_points_s)
    if n_points is not None and b_points != n_points:
        raise ValueError(f"begin points {b_points} != expected {n_points}")

    cfg_rows = [{"j": int(j), "cnv": int(cnv)}
                for j, cnv in _CFG_RE.findall(text)]
    if n_configs is not None:
        got_js = [r["j"] for r in cfg_rows]
        if len(cfg_rows) != n_configs or sorted(got_js) != list(range(1, n_configs + 1)):
            raise ValueError(
                f"cfg rows mismatch: count={len(cfg_rows)} expected={n_configs}"
            )

    rows = [(int(i), int(j), int(s)) for i, j, s in _ROW_RE.findall(text)]
    if n_configs is None:
        raise ValueError("n_configs is required to validate status rows")
    expected_pairs = {(i, j) for i in range(1, b_points + 1)
                      for j in range(1, n_configs + 1)}
    got_pairs = [(i, j) for i, j, _ in rows]
    if len(got_pairs) != len(set(got_pairs)):
        raise ValueError("duplicate (i,j) status rows")
    if set(got_pairs) != expected_pairs:
        missing = len(expected_pairs - set(got_pairs))
        extra = len(set(got_pairs) - expected_pairs)
        raise ValueError(
            f"status rows incomplete: got={len(rows)} expected={len(expected_pairs)} "
            f"missing={missing} extra={extra}"
        )
    statuses = [[None] * n_configs for _ in range(b_points)]
    for i, j, s in rows:
        statuses[i - 1][j - 1] = s
    return {
        "prog": b_prog,
        "mode": b_mode,
        "base": int(b_base),
        "n_points": b_points,
        "n_configs": n_configs,
        "cfg_rows": cfg_rows,
        "statuses_by_point": statuses,
    }


def _point_meta_for_batch(batch: dict, point_meta: list[dict] | None) -> list[dict]:
    ids = batch.get("point_ids")
    lo, hi = batch.get("first_idx"), batch.get("last_idx")
    if point_meta is not None:
        if not (isinstance(lo, int) and isinstance(hi, int)
                and 1 <= lo <= hi <= len(point_meta)):
            raise ValueError(f"batch {batch.get('karel')}: index range invalid")
        chunk = point_meta[lo - 1:hi]
        if ids is not None and [p.get("id") for p in chunk] != ids:
            raise ValueError(f"batch {batch.get('karel')}: point_ids mismatch")
        if ids is None:
            ids = [p.get("id") for p in chunk]
        if any(not isinstance(x, str) or not x for x in ids):
            raise ValueError(f"batch {batch.get('karel')}: missing point id")
        return [dict(meta, id=pid) for meta, pid in zip(chunk, ids)]
    if isinstance(ids, list) and ids and all(isinstance(x, str) and x for x in ids):
        return [{"id": x} for x in ids]
    raise ValueError(f"batch {batch.get('karel')}: no point metadata/ids")


def _per_point_entry(idx: int, meta: dict, statuses: list[int]) -> dict:
    hit_configs = [j for j, s in enumerate(statuses, 1) if s == 0]
    ok = bool(hit_configs)
    entry = {
        "idx": idx,
        "id": meta["id"],
        "bucket": meta.get("bucket"),
        "target": meta.get("pose") or meta.get("target"),
        "statuses_by_config": statuses,
        "ok": ok,
        "status": 0 if ok else next((s for s in statuses if s is not None), None),
        "hit_config": hit_configs[0] if hit_configs else None,
        "hit_configs": hit_configs,
        "note": None,
    }
    return entry


def aggregate_batches(manifest: dict, raw_dir: Path,
                      point_meta: list[dict] | None = None,
                      previous: dict | None = None,
                      allow_partial: bool = False) -> dict:
    """从批次清单 + 原始文本汇总 c2_rg.json；支持检查点续跑。"""
    batches = manifest.get("batches")
    if not isinstance(batches, list) or not batches:
        raise ValueError("manifest 缺非空 batches 数组")
    labels = manifest.get("config_labels")
    n_configs = _as_int(manifest.get("config_count"))
    if n_configs is None and isinstance(labels, list) and labels:
        n_configs = len(labels)
    if not n_configs or n_configs <= 0:
        raise ValueError("manifest 缺 config_labels/config_count")
    if n_configs not in SUPPORTED_CONFIG_COUNTS:
        raise ValueError(f"unsupported config count {n_configs}")
    mode = manifest.get("mode") or manifest.get("config_mode")
    prev_map = {}
    if isinstance(previous, dict):
        for p in previous.get("per_point") or []:
            if isinstance(p, dict) and isinstance(p.get("id"), str):
                prev_map[p["id"]] = p

    per_point = []
    completed, pending, pending_details = [], [], []
    for batch in batches:
        karel = batch.get("karel")
        if not isinstance(karel, str) or not karel:
            raise ValueError("batch 缺 karel 程序名")
        metas = _point_meta_for_batch(batch, point_meta)
        ids = [m["id"] for m in metas]
        raw_path = raw_dir / f"{karel}.txt"
        statuses_list = None
        source = None
        if raw_path.exists():
            text = raw_path.read_text(encoding="latin-1")
            try:
                parsed = parse_raw_batch(text, prog=karel, mode=mode,
                                         n_points=len(ids), n_configs=n_configs)
                statuses_list = parsed["statuses_by_point"]
                source = "raw"
            except IncompleteBatchError as e:
                prev_ok = all(
                    id_ in prev_map
                    and isinstance(prev_map[id_].get("statuses_by_config"), list)
                    and len(prev_map[id_]["statuses_by_config"]) == n_configs
                    and all(isinstance(_as_int(s), int) or s is None
                            for s in prev_map[id_]["statuses_by_config"])
                    for id_ in ids
                )
                if prev_ok:
                    statuses_list = [prev_map[id_]["statuses_by_config"] for id_ in ids]
                    source = "checkpoint"
                else:
                    pending.append(karel)
                    pending_details.append({"karel": karel, "reason": str(e)})
        else:
            prev_ok = all(
                id_ in prev_map
                and isinstance(prev_map[id_].get("statuses_by_config"), list)
                and len(prev_map[id_]["statuses_by_config"]) == n_configs
                for id_ in ids
            )
            if prev_ok:
                statuses_list = [prev_map[id_]["statuses_by_config"] for id_ in ids]
                source = "checkpoint"
            else:
                pending.append(karel)
                pending_details.append({"karel": karel, "reason": "raw_missing"})
        if statuses_list is None:
            continue
        lo = batch["first_idx"] if isinstance(batch.get("first_idx"), int) else 1
        for offset, (meta, statuses) in enumerate(zip(metas, statuses_list)):
            per_point.append(_per_point_entry(lo + offset, meta, statuses))
        completed.append({"karel": karel, "source": source})
        for id_, statuses in zip(ids, statuses_list):
            prev_map[id_] = {"id": id_, "statuses_by_config": statuses}

    per_point.sort(key=lambda p: p.get("idx") or 0)
    codes: dict[str, int] = {}
    ok_n = nonzero_n = missing_n = 0
    for p in per_point:
        if p.get("status") is None:
            missing_n += 1
        elif p["ok"]:
            ok_n += 1
        else:
            nonzero_n += 1
        for s in p["statuses_by_config"]:
            if s is None or s == 0:
                continue
            codes[str(s)] = codes.get(str(s), 0) + 1
    doc = {
        "dataset_id": manifest.get("dataset_id"),
        "points_sha256": manifest.get("points_sha256"),
        "robot_model": manifest.get("robot_model"),
        "rg_config_mode": mode,
        "rg_config_labels": list(labels) if isinstance(labels, list) else None,
        "rg_config_count": n_configs,
        "summary": {
            "total": len(per_point),
            "ok": ok_n,
            "non_zero": nonzero_n,
            "missing": missing_n,
            "codes": dict(sorted(codes.items())),
        },
        "per_point": per_point,
        "batch_progress": {
            "manifest_mode": mode,
            "config_count": n_configs,
            "total_batches": len(batches),
            "completed_batches": completed,
            "pending_batches": pending,
            "pending_details": pending_details,
            "complete": not pending,
        },
    }
    if pending and not allow_partial:
        raise IncompleteBatchError(
            f"incomplete batches: {len(pending)} pending "
            f"({', '.join(pending[:8])}{'...' if len(pending) > 8 else ''})"
        )
    return doc


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="c2_rg.json(per_point) → c2 report --rg(points)")
    ap.add_argument("--probe", help="探针产物 c2_rg.json（单文件模式）")
    ap.add_argument("--manifest", help="批次清单 batches.json（断点批次模式）")
    ap.add_argument("--raw-dir", help="每批原始 FR 文本目录（<karel>.txt）")
    ap.add_argument("--points", help="c2_points.json（可选；默认取 manifest 同目录）")
    ap.add_argument("--out", required=True, help="输出 rg.json / c2_rg.json")
    ap.add_argument("--missing-reason", default="rg_probe_not_executed",
                    choices=list(EXCLUDED_REASONS), help="没结果点的 no_status_reason")
    ap.add_argument("--allow-partial", action="store_true",
                    help="允许写出不完整批次检查点（默认待跑批次存在即 exit 2）")
    ap.add_argument("--resume", dest="resume", action="store_true", default=True)
    ap.add_argument("--no-resume", dest="resume", action="store_false")
    a = ap.parse_args(argv)
    try:
        if bool(a.probe) == bool(a.manifest):
            raise ValueError("必须二选一：--probe 或 --manifest (+ --raw-dir)")
        out = Path(a.out)
        if a.probe:
            doc = json.loads(Path(a.probe).read_text(encoding="utf-8"))
            rg = convert(doc, a.missing_reason)
        else:
            if not a.raw_dir:
                raise ValueError("--manifest 需要 --raw-dir")
            manifest = json.loads(Path(a.manifest).read_text(encoding="utf-8"))
            point_meta = None
            pts_path = Path(a.points) if a.points else Path(a.manifest).parent / "c2_points.json"
            if pts_path.exists():
                point_meta = json.loads(pts_path.read_text(encoding="utf-8")).get("points")
            previous = None
            if a.resume and out.exists():
                try:
                    previous = json.loads(out.read_text(encoding="utf-8"))
                except (OSError, json.JSONDecodeError):
                    previous = None
            rg = aggregate_batches(manifest, Path(a.raw_dir), point_meta,
                                   previous, a.allow_partial)
        out.write_text(json.dumps(rg, ensure_ascii=False, indent=1), encoding="utf-8")
    except (OSError, ValueError, json.JSONDecodeError) as e:
        print("INVALID:%s" % e, file=sys.stderr)
        return 2
    if "per_point" in rg:
        s = rg.get("summary", {})
        prog = rg.get("batch_progress", {})
        print("points=%d ok=%d non_zero=%d missing=%d batches=%d/%d complete=%s -> %s"
              % (s.get("total", len(rg.get("per_point", []))), s.get("ok", 0),
                 s.get("non_zero", 0), s.get("missing", 0),
                 len(prog.get("completed_batches", [])), prog.get("total_batches", 0),
                 prog.get("complete"), a.out))
        return 0
    reach = sum(1 for p in rg["points"] if p.get("status") == 0)
    un = sum(1 for p in rg["points"] if p.get("status") not in (None, 0))
    noinfo = sum(1 for p in rg["points"] if p.get("status") is None)
    print("points=%d reachable=%d unreachable=%d no_info=%d -> %s"
          % (len(rg["points"]), reach, un, noinfo, a.out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
