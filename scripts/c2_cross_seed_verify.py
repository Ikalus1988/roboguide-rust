#!/usr/bin/env python3
"""C2 独立新 seed 外部复验：acceptance 端点漂移 + RG/rgx 一致率与差异归因（纯离线）。

对照基准：`limits_cr14.json` 的 `acceptance` 块（同批 859 点样本端点）:
- folded 下界 `min_j2_plus_j3`（R147，度，原始 J2+J3）；
- extended 上界 `max_wrist_x_mm`（R193，mm，FK geometry("wrist_x_mm")）。

输入（只读；可用单份样本 JSON，也可分开给 dataset/rg/rgx）:
- `--sample`：points 每点可带 id/bucket/pose、`rg`（或 rg_status）、
  `rgx`（或 rgx_verdict/rgx_joints_deg）、`geometry`（j2_plus_j3/wrist_x_mm）；
- `--dataset` + `--rg` + `--rgx`：按点 id 合并（rg 接受探针 per_point 或 report points；
  rgx 接受 reach 输出或 report input）；缺 wrist_x 且有 joints 时可给 `--rgx-bin --def`
  调离线 `rgx kin fk` 补几何量。

数据输出只允许落到 `D:\\roboguide-rust-data\\c2-reach\\analysis_20261219_issue137\\`
（自动创建），绝不入库；默认不覆写冻结目录。测试可用合成夹具并 monkeypatch
`ALLOWED_OUTPUT_ROOT`。

跑法::

    python scripts/c2_cross_seed_verify.py --sample SAMPLE.json \
      --limits D:/roboguide-rust-data/c2-reach/limits_cr14.json \
      --out D:/roboguide-rust-data/c2-reach/analysis_20261219_issue137/verify.json
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import math
import subprocess
import sys
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

ALLOWED_OUTPUT_ROOT = Path(
    r"D:\roboguide-rust-data\c2-reach\analysis_20261219_issue137"
)
DEFAULT_LIMITS = Path(r"D:\roboguide-rust-data\c2-reach\limits_cr14.json")
TOLERANCE = {"j2_plus_j3_deg": 0.5, "wrist_x_mm": 2.0}
CATEGORIES = ("sample_side", "model_side", "boundary_tolerance", "rg_side_anomaly")


def ensure_output_allowed(path: Path, root: Path | None = None) -> Path:
    """输出必须落在分析目录内；返回 resolved Path。"""
    root_res = Path(root if root is not None else ALLOWED_OUTPUT_ROOT).resolve()
    p_res = Path(path).resolve()
    try:
        p_res.relative_to(root_res)
    except ValueError:
        raise ValueError(
            f"output path not allowed: {path} (must be under {root_res})"
        ) from None
    if p_res == root_res:
        raise ValueError(f"output path is a directory: {path}")
    return p_res


def load_limits(path: Path, model: str | None = None) -> dict:
    doc = json.loads(Path(path).read_text(encoding="utf-8"))
    if not isinstance(doc, dict) or not doc:
        raise ValueError("limits JSON 为空或不是对象")
    if model:
        if model not in doc:
            raise ValueError(f"limits 缺机型 {model!r}（有 {list(doc)}）")
        entry = doc[model]
        chosen = model
    else:
        chosen = next(iter(doc))
        entry = doc[chosen]
    if not isinstance(entry, dict):
        raise ValueError(f"limits[{chosen}] 不是对象")
    acc = entry.get("acceptance")
    if not isinstance(acc, dict):
        raise ValueError(f"limits[{chosen}] 缺 acceptance 块")
    ref = {}
    for key in ("min_j2_plus_j3", "max_wrist_x_mm"):
        if key in acc and acc[key] is not None:
            v = acc[key]
            if isinstance(v, bool) or not isinstance(v, (int, float)) or not math.isfinite(v):
                raise ValueError(f"acceptance.{key} 必须有限数")
            ref[key] = float(v)
    if not ref:
        raise ValueError("acceptance 缺 min_j2_plus_j3 / max_wrist_x_mm")
    return {
        "model": chosen,
        "acceptance": ref,
        "source": acc.get("source"),
        "raw_source": entry.get("source"),
    }


def _parse_statuses(statuses) -> tuple[list[int | None], int | None]:
    if not isinstance(statuses, list):
        return [], None
    vals = [None if isinstance(s, bool) or not isinstance(s, int) else s
            for s in statuses]
    if not vals or all(s is None for s in vals):
        return vals, None
    if any(s == 0 for s in vals):
        return vals, 0
    rep = vals[0] if vals[0] is not None else next((s for s in vals if s is not None), None)
    return vals, rep


def _rg_from_point(p: dict) -> dict:
    obj = p.get("rg") if isinstance(p.get("rg"), dict) else {}
    raw_status = obj.get("status")
    if raw_status is None:
        raw_status = p.get("rg_status", p.get("status"))
    st_src = obj.get("statuses_by_config")
    if st_src is None:
        st_src = p.get("rg_statuses_by_config", p.get("statuses_by_config"))
    statuses, derived = _parse_statuses(st_src)
    reason = obj.get("no_status_reason")
    if reason is None:
        reason = p.get("no_status_reason")
    if p.get("note") == "no_result":
        return {"status": None, "reason": reason or "rg_probe_not_executed",
                "statuses_by_config": statuses}
    if statuses:
        if derived is None:
            return {"status": None, "reason": reason or "rg_probe_not_executed",
                    "statuses_by_config": statuses}
        return {"status": derived, "reason": None, "statuses_by_config": statuses}
    if isinstance(raw_status, int) and not isinstance(raw_status, bool):
        return {"status": raw_status, "reason": None,
                "statuses_by_config": statuses}
    return {"status": None, "reason": reason or "rg_no_status",
            "statuses_by_config": statuses}


def _rgx_from_point(p: dict) -> dict:
    obj = p.get("rgx") if isinstance(p.get("rgx"), dict) else {}
    verdict = obj.get("verdict", p.get("rgx_verdict", p.get("verdict")))
    joints = obj.get("joints_deg", obj.get("joints"))
    if joints is None:
        joints = p.get("rgx_joints_deg", p.get("joints_deg", p.get("joints")))
    if not (isinstance(joints, list) and len(joints) == 6
            and all(isinstance(j, (int, float)) and not isinstance(j, bool)
                    and math.isfinite(j) for j in joints)):
        joints = None
    reachable = obj.get("reachable", p.get("rgx_reachable"))
    if verdict is None and isinstance(reachable, bool):
        verdict = "reachable" if reachable else "unreachable"
    return {"verdict": verdict, "joints_deg": joints,
            "reachable": reachable if isinstance(reachable, bool) else None}


def _geometry_from_point(p: dict) -> dict:
    g = p.get("geometry") if isinstance(p.get("geometry"), dict) else {}
    out = {}
    for key in ("j2_plus_j3", "wrist_x_mm", "elbow_angle_deg"):
        v = g.get(key, p.get(key))
        if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v):
            out[key] = float(v)
    return out


def _load_points_doc(path: Path) -> list[dict]:
    doc = json.loads(Path(path).read_text(encoding="utf-8"))
    if isinstance(doc, list):
        return doc
    if isinstance(doc, dict):
        for key in ("points", "per_point"):
            if isinstance(doc.get(key), list):
                return doc[key]
    raise ValueError(f"{path}: 缺 points/per_point 数组")


def _load_rg_map(path: Path) -> dict[str, dict]:
    out = {}
    for p in _load_points_doc(path):
        if isinstance(p, dict) and isinstance(p.get("id"), str):
            out[p["id"]] = _rg_from_point(p)
    return out


def _load_rgx_map(path: Path) -> dict[str, dict]:
    out = {}
    for p in _load_points_doc(path):
        if isinstance(p, dict) and isinstance(p.get("id"), str):
            out[p["id"]] = _rgx_from_point(p)
    return out


class FkGeometry:
    """可选：用离线 `rgx kin fk` 给 joints 补 wrist_x_mm/elbow_angle_deg。"""

    def __init__(self, bin_path: str | None, model: str | None):
        self.bin = Path(bin_path) if bin_path else None
        self.model = model
        self.cache: dict[tuple[float, ...], dict] = {}
        self.failures = 0

    @property
    def usable(self) -> bool:
        return bool(self.bin and self.bin.exists() and self.model)

    def geometry(self, joints: list[float]) -> dict:
        if not self.usable:
            return {}
        key = tuple(round(float(j), 6) for j in joints)
        if key in self.cache:
            return self.cache[key]
        cmd = [str(self.bin), "kin", "fk", self.model, "--j",
               ",".join(f"{j:.6f}" for j in joints), "--json"]
        try:
            cp = subprocess.run(cmd, capture_output=True, text=True,
                                encoding="utf-8", errors="replace", timeout=30)
            lines = cp.stdout.strip().splitlines()
            doc = json.loads(lines[-1]) if cp.returncode == 0 and lines else {}
        except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
            self.failures += 1
            doc = {}
        geom = doc.get("geometry") if isinstance(doc, dict) else {}
        out = {}
        if isinstance(geom, dict):
            for k in ("wrist_x_mm", "elbow_angle_deg"):
                v = geom.get(k)
                if isinstance(v, (int, float)) and not isinstance(v, bool):
                    out[k] = float(v)
        self.cache[key] = out
        return out


def _normalize_points(points: list[dict], dataset_map: dict[str, dict],
                      rg_map: dict[str, dict], rgx_map: dict[str, dict],
                      fk: FkGeometry | None = None) -> list[dict]:
    out = []
    seen = set()
    for raw in points:
        if not isinstance(raw, dict) or not isinstance(raw.get("id"), str) or not raw["id"]:
            raise ValueError("每个点需要非空字符串 id")
        pid = raw["id"]
        if pid in seen:
            raise ValueError(f"duplicate point id: {pid}")
        seen.add(pid)
        base = dict(dataset_map.get(pid, {}))
        if raw.get("bucket") is not None or base.get("bucket") is None:
            base["bucket"] = raw.get("bucket", base.get("bucket"))
        if raw.get("pose") is not None or base.get("pose") is None:
            base["pose"] = raw.get("pose", base.get("pose"))
        rg = _rg_from_point(raw)
        if pid in rg_map:
            rg = rg_map[pid]
        rgx = _rgx_from_point(raw)
        if pid in rgx_map:
            rgx = rgx_map[pid]
        geom = _geometry_from_point(raw)
        if "j2_plus_j3" not in geom and rgx.get("joints_deg"):
            j = rgx["joints_deg"]
            geom["j2_plus_j3"] = float(j[1]) + float(j[2])
        if "wrist_x_mm" not in geom and rgx.get("joints_deg") and fk:
            geom.update(fk.geometry(rgx["joints_deg"]))
        out.append({"id": pid, "bucket": base.get("bucket"),
                    "pose": base.get("pose"), "rg": rg, "rgx": rgx,
                    "geometry": geom})
    return out


def _in_bounds(geom: dict, ref: dict) -> bool | None:
    checks = []
    if "min_j2_plus_j3" in ref:
        j = geom.get("j2_plus_j3")
        checks.append(None if j is None else j >= ref["min_j2_plus_j3"])
    if "max_wrist_x_mm" in ref:
        w = geom.get("wrist_x_mm")
        checks.append(None if w is None else w <= ref["max_wrist_x_mm"])
    known = [c for c in checks if c is not None]
    return all(known) if known else None


def _near_boundary(geom: dict, ref: dict) -> bool:
    if "min_j2_plus_j3" in ref and geom.get("j2_plus_j3") is not None:
        if abs(geom["j2_plus_j3"] - ref["min_j2_plus_j3"]) <= TOLERANCE["j2_plus_j3_deg"]:
            return True
    if "max_wrist_x_mm" in ref and geom.get("wrist_x_mm") is not None:
        if abs(geom["wrist_x_mm"] - ref["max_wrist_x_mm"]) <= TOLERANCE["wrist_x_mm"]:
            return True
    return False


def _classify_mismatch(pt: dict, kind: str, ref: dict) -> dict:
    geom = pt["geometry"]
    in_bounds = _in_bounds(geom, ref)
    near = _near_boundary(geom, ref)
    hint = pt.get("attribution_hint")
    if hint in CATEGORIES:
        category, reason = hint, "caller_hint"
    elif near:
        category, reason = "boundary_tolerance", "near_reference_endpoint"
    elif kind == "FN" and in_bounds is False:
        category, reason = "model_side", "acceptance_endpoint_drift"
    elif kind == "FP" and in_bounds is False:
        category, reason = "model_side", "outside_acceptance_but_rgx_reachable"
    elif kind == "FN":
        category, reason = "model_side", "rg_accepts_rgx_rejects"
    else:
        category, reason = "model_side", "rgx_accepts_rg_rejects"
    return {"category": category, "reason": reason,
            "in_acceptance_bounds": in_bounds,
            "near_boundary": near,
            "geometry": dict(geom)}


def compare_sample(points: list[dict], limits: dict) -> dict:
    """计算一致率、端点漂移与差异归因（纯函数，输入已归一化）。"""
    ref = limits["acceptance"]
    counts = {"tp": 0, "tn": 0, "fp": 0, "fn": 0}
    by_bucket: dict[str, dict] = {}
    excluded = []
    mismatches = []
    out_points = []
    total = len(points)
    for pt in points:
        rg = pt["rg"]
        rgx = pt["rgx"]
        bucket = pt.get("bucket") or "unknown"
        b = by_bucket.setdefault(bucket, {"total": 0, "comparable": 0, "agree": 0,
                                          "excluded": 0, "tp": 0, "tn": 0,
                                          "fp": 0, "fn": 0})
        b["total"] += 1
        excluded_reason = None
        if rg.get("status") is None:
            excluded_reason = rg.get("reason") or "rg_no_status"
        elif rgx.get("verdict") == "fk_error":
            excluded_reason = "rg_fk_error"
        elif rgx.get("verdict") is None:
            excluded_reason = "rg_status_parse_failed"
        if excluded_reason:
            b["excluded"] += 1
            entry = {"id": pt["id"], "bucket": bucket,
                     "excluded_reason": excluded_reason}
            excluded.append(entry)
            out_points.append({
                "id": pt["id"], "bucket": bucket, "pose": pt.get("pose"),
                "rg_status": rg.get("status"),
                "rgx_verdict": rgx.get("verdict"),
                "rgx_joints_deg": rgx.get("joints_deg"),
                "geometry": pt["geometry"],
                "match": "EXCLUDED", "tri_state": "NO_INFO",
                "excluded_reason": excluded_reason,
            })
            continue
        rg_reach = rg["status"] == 0
        verdict = rgx.get("verdict")
        if verdict == "reachable":
            rgx_reach = True
        elif verdict in ("outside_limits", "unreachable"):
            rgx_reach = False
        elif isinstance(rgx.get("reachable"), bool):
            rgx_reach = rgx["reachable"]
        else:
            b["excluded"] += 1
            excluded.append({"id": pt["id"], "bucket": bucket,
                             "excluded_reason": "rg_status_parse_failed"})
            out_points.append({
                "id": pt["id"], "bucket": bucket, "pose": pt.get("pose"),
                "rg_status": rg.get("status"), "rgx_verdict": verdict,
                "match": "EXCLUDED", "tri_state": "NO_INFO",
                "excluded_reason": "rg_status_parse_failed",
            })
            continue
        b["comparable"] += 1
        if rg_reach and rgx_reach:
            counts["tp"] += 1
            b["tp"] += 1
            match, tri = "AGREE", "HIT"
        elif not rg_reach and not rgx_reach:
            counts["tn"] += 1
            b["tn"] += 1
            match, tri = "AGREE", "HIT"
        elif rgx_reach and not rg_reach:
            counts["fp"] += 1
            b["fp"] += 1
            match, tri = "FP", "MISS"
            mm = {"id": pt["id"], "bucket": bucket, "type": "FP",
                  "rg_status": rg["status"], "rgx_verdict": verdict,
                  "rgx_joints_deg": rgx.get("joints_deg"),
                  **_classify_mismatch(pt, "FP", ref)}
            mismatches.append(mm)
        else:
            counts["fn"] += 1
            b["fn"] += 1
            match, tri = "FN", "MISS"
            mm = {"id": pt["id"], "bucket": bucket, "type": "FN",
                  "rg_status": rg["status"], "rgx_verdict": verdict,
                  "rgx_joints_deg": rgx.get("joints_deg"),
                  **_classify_mismatch(pt, "FN", ref)}
            mismatches.append(mm)
        if match == "AGREE":
            b["agree"] += 1
        out_points.append({
            "id": pt["id"], "bucket": bucket, "pose": pt.get("pose"),
            "rg_status": rg.get("status"),
            "rgx_verdict": verdict,
            "rgx_joints_deg": rgx.get("joints_deg"),
            "geometry": pt["geometry"],
            "match": match, "tri_state": tri,
        })
    comparable = sum(counts.values())
    excluded_n = len(excluded)
    agree_n = counts["tp"] + counts["tn"]
    for b in by_bucket.values():
        b["agreement_pct"] = (round(b["agree"] * 100.0 / b["comparable"], 4)
                              if b["comparable"] else None)
    random_b = by_bucket.get("random", {"comparable": 0, "agree": 0, "agreement_pct": None})

    accepted = [pt for pt in points
                if pt["rg"].get("status") == 0 and pt["geometry"]]
    rejected = [pt for pt in points
                if pt["rg"].get("status") is not None and pt["rg"].get("status") != 0
                and pt["geometry"]]
    with_j2 = [pt for pt in accepted if pt["geometry"].get("j2_plus_j3") is not None]
    with_wx = [pt for pt in accepted if pt["geometry"].get("wrist_x_mm") is not None]
    sample_min_j2 = (min(with_j2, key=lambda p: p["geometry"]["j2_plus_j3"])
                     if with_j2 else None)
    sample_max_wx = (max(with_wx, key=lambda p: p["geometry"]["wrist_x_mm"])
                     if with_wx else None)

    def drift_j2() -> dict | None:
        if "min_j2_plus_j3" not in ref:
            return None
        ref_v = ref["min_j2_plus_j3"]
        if sample_min_j2 is None:
            return {"reference": ref_v, "sample_accepted": None, "delta": None,
                    "tolerance_deg": TOLERANCE["j2_plus_j3_deg"],
                    "violating_ids": [], "holds": None}
        v = sample_min_j2["geometry"]["j2_plus_j3"]
        viol = [pt["id"] for pt in with_j2
                if pt["geometry"]["j2_plus_j3"] < ref_v - TOLERANCE["j2_plus_j3_deg"]]
        return {"reference": ref_v, "sample_accepted": v, "sample_id": sample_min_j2["id"],
                "delta": v - ref_v, "tolerance_deg": TOLERANCE["j2_plus_j3_deg"],
                "violating_ids": viol, "holds": not viol}

    def drift_wx() -> dict | None:
        if "max_wrist_x_mm" not in ref:
            return None
        ref_v = ref["max_wrist_x_mm"]
        if sample_max_wx is None:
            return {"reference": ref_v, "sample_accepted": None, "delta": None,
                    "tolerance_mm": TOLERANCE["wrist_x_mm"],
                    "violating_ids": [], "holds": None}
        v = sample_max_wx["geometry"]["wrist_x_mm"]
        viol = [pt["id"] for pt in with_wx
                if pt["geometry"]["wrist_x_mm"] > ref_v + TOLERANCE["wrist_x_mm"]]
        return {"reference": ref_v, "sample_accepted": v, "sample_id": sample_max_wx["id"],
                "delta": v - ref_v, "tolerance_mm": TOLERANCE["wrist_x_mm"],
                "violating_ids": viol, "holds": not viol}

    j2d, wxd = drift_j2(), drift_wx()
    holds_list = [d["holds"] for d in (j2d, wxd) if d and d["holds"] is not None]
    endpoint_holds = (all(holds_list) if holds_list else None)

    nearest = {}
    if "min_j2_plus_j3" in ref:
        below = [pt for pt in rejected
                 if pt["geometry"].get("j2_plus_j3") is not None
                 and pt["geometry"]["j2_plus_j3"] < ref["min_j2_plus_j3"]]
        near_below = (max(below, key=lambda p: p["geometry"]["j2_plus_j3"])
                      if below else None)
        nearest["j2_plus_j3_below"] = None if near_below is None else {
            "id": near_below["id"],
            "value": near_below["geometry"]["j2_plus_j3"],
            "delta_to_reference": near_below["geometry"]["j2_plus_j3"] - ref["min_j2_plus_j3"],
        }
    if "max_wrist_x_mm" in ref:
        above = [pt for pt in rejected
                 if pt["geometry"].get("wrist_x_mm") is not None
                 and pt["geometry"]["wrist_x_mm"] > ref["max_wrist_x_mm"]]
        near_above = (min(above, key=lambda p: p["geometry"]["wrist_x_mm"])
                      if above else None)
        nearest["wrist_x_mm_above"] = None if near_above is None else {
            "id": near_above["id"],
            "value": near_above["geometry"]["wrist_x_mm"],
            "delta_to_reference": near_above["geometry"]["wrist_x_mm"] - ref["max_wrist_x_mm"],
        }

    breakdown = {c: 0 for c in CATEGORIES}
    for mm in mismatches:
        breakdown[mm["category"]] = breakdown.get(mm["category"], 0) + 1
    return {
        "summary": {
            "total": total,
            "comparable": comparable,
            "excluded": excluded_n,
            "tp": counts["tp"], "tn": counts["tn"],
            "fp": counts["fp"], "fn": counts["fn"],
            "agreement_pct": round(agree_n * 100.0 / comparable, 4) if comparable else None,
            "conservative_all_pct": round(agree_n * 100.0 / total, 4) if total else None,
            "random_comparable": random_b["comparable"],
            "random_agree": random_b["agree"],
            "agreement_random_pct": random_b["agreement_pct"],
            "mismatch_breakdown": breakdown,
        },
        "by_bucket": dict(sorted(by_bucket.items())),
        "mismatches": mismatches,
        "excluded": excluded,
        "points": out_points,
        "endpoints": {
            "reference": dict(ref),
            "drift": {"min_j2_plus_j3": j2d, "max_wrist_x_mm": wxd},
            "endpoint_holds": endpoint_holds,
            "nearest_rejected": nearest,
            "accepted_geometry_counts": {
                "rg_accepted_total": len(accepted),
                "with_j2_plus_j3": len(with_j2),
                "with_wrist_x_mm": len(with_wx),
                "rg_rejected_with_geometry": len(rejected),
            },
        },
    }


def build_verify_report(sample: Path | None = None, dataset: Path | None = None,
                        rg: Path | None = None, rgx: Path | None = None,
                        limits_path: Path = DEFAULT_LIMITS,
                        model: str | None = None,
                        rgx_bin: str | None = None, def_path: str | None = None,
                        inputs_meta: dict | None = None) -> dict:
    limits = load_limits(limits_path, model)
    dataset_map = {}
    if dataset:
        for p in _load_points_doc(dataset):
            if isinstance(p, dict) and isinstance(p.get("id"), str):
                dataset_map[p["id"]] = {
                    "bucket": p.get("bucket"), "pose": p.get("pose")}
    rg_map = _load_rg_map(rg) if rg else {}
    rgx_map = _load_rgx_map(rgx) if rgx else {}
    if sample:
        points = _load_points_doc(sample)
    elif dataset:
        points = _load_points_doc(dataset)
    else:
        raise ValueError("需要 --sample 或 --dataset")
    fk = FkGeometry(rgx_bin, def_path) if (rgx_bin and def_path) else None
    norm = _normalize_points(points, dataset_map, rg_map, rgx_map, fk)
    result = compare_sample(norm, limits)
    report = {
        "schema_version": "rgx-c2-cross-seed-verify/v0.1",
        "generated_at": dt.datetime.now().astimezone().isoformat(timespec="seconds"),
        "inputs": {
            "sample": str(sample) if sample else None,
            "dataset": str(dataset) if dataset else None,
            "rg": str(rg) if rg else None,
            "rgx": str(rgx) if rgx else None,
            "limits": str(limits_path),
            "model": limits["model"],
            "fk_geometry_failures": fk.failures if fk else 0,
        },
        "reference_limits": limits,
        **result,
    }
    if inputs_meta:
        report["inputs"].update(inputs_meta)
    return report


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description="C2 独立 seed 外部复验 + 端点漂移分析")
    ap.add_argument("--sample", help="合并好的样本 JSON（points[]）")
    ap.add_argument("--dataset", help="新 seed 点集 JSON")
    ap.add_argument("--rg", help="RG 探针/truth JSON")
    ap.add_argument("--rgx", help="rgx reach/report input JSON")
    ap.add_argument("--limits", default=str(DEFAULT_LIMITS))
    ap.add_argument("--model", help="limits JSON 里的机型键（默认取第一个）")
    ap.add_argument("--rgx-bin", help="rgx 可执行文件（可选，用于补 wrist_x_mm）")
    ap.add_argument("--def", dest="def_path", help="def 路径（配合 --rgx-bin）")
    ap.add_argument("--out", required=True, help="输出 JSON（必须在分析目录下）")
    a = ap.parse_args(argv)
    if not (a.sample or a.dataset):
        print("INVALID: 需要 --sample 或 --dataset", file=sys.stderr)
        return 2
    if a.sample and a.dataset:
        print("INVALID: --sample 与 --dataset 二选一", file=sys.stderr)
        return 2
    try:
        out = ensure_output_allowed(Path(a.out))
        report = build_verify_report(
            sample=Path(a.sample) if a.sample else None,
            dataset=Path(a.dataset) if a.dataset else None,
            rg=Path(a.rg) if a.rg else None,
            rgx=Path(a.rgx) if a.rgx else None,
            limits_path=Path(a.limits), model=a.model,
            rgx_bin=a.rgx_bin, def_path=a.def_path,
        )
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, ensure_ascii=False, indent=1),
                       encoding="utf-8")
    except (OSError, ValueError, json.JSONDecodeError) as e:
        print(f"INVALID: {e}", file=sys.stderr)
        return 2
    s = report["summary"]
    ep = report["endpoints"]
    print("total=%d comparable=%d excluded=%d agree=%s%% FP=%d FN=%d "
          "endpoint_holds=%s -> %s"
          % (s["total"], s["comparable"], s["excluded"], s["agreement_pct"],
             s["fp"], s["fn"], ep["endpoint_holds"], out))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
