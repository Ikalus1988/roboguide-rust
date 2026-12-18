#!/usr/bin/env python3
"""`scripts/c2_cross_seed_verify.py` 离线单测（合成夹具，不碰控制器/冻结数据）。"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import c2_cross_seed_verify as V  # noqa: E402

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

REF = {"min_j2_plus_j3": -45.527401036153265,
       "max_wrist_x_mm": 817.3631132126839}
LIMITS_DOC = {
    "CR-14iA/L": {
        "joints": [[-170, 170]],
        "source": "synthetic",
        "acceptance": {**REF, "source": "R147/R193 synthetic"},
    }
}


def _limits_file(d: Path) -> Path:
    p = d / "limits.json"
    p.write_text(json.dumps(LIMITS_DOC), encoding="utf-8")
    return p


def _sample(points: list[dict]) -> dict:
    return {"schema_version": "synthetic", "points": points}


def _pt(pid, rg_status, rgx_verdict, j2=None, wx=None, bucket="random", **extra):
    geom = {}
    if j2 is not None:
        geom["j2_plus_j3"] = j2
    if wx is not None:
        geom["wrist_x_mm"] = wx
    p = {"id": pid, "bucket": bucket, "pose": {"x": 1.0},
         "rg": {"status": rg_status}, "rgx": {"verdict": rgx_verdict},
         "geometry": geom}
    p.update(extra)
    return p


class TestCompareAndAttribution(unittest.TestCase):
    def test_confusion_rates_attribution_and_drift(self):
        pts = [
            _pt("P1", 0, "reachable", j2=-50.0, wx=400.0),      # TP, folded violation
            _pt("P2", 15017, "outside_limits", j2=-40.0, wx=900.0),  # TN, rejected
            _pt("P3", 0, "unreachable", j2=-46.0, wx=800.0),    # FN near folded bound
            _pt("P4", 15017, "reachable", j2=-40.0, wx=810.0),  # FP inside bounds
            _pt("P5", None, "reachable"),                        # excluded
            _pt("P6", 0, "reachable", j2=-47.0, wx=810.0, bucket="boundary"),
        ]
        limits = {"model": "CR-14iA/L", "acceptance": dict(REF)}
        norm = V._normalize_points(pts, {}, {}, {})
        r = V.compare_sample(norm, limits)
        s = r["summary"]
        self.assertEqual(s["total"], 6)
        self.assertEqual(s["comparable"], 5)
        self.assertEqual(s["excluded"], 1)
        self.assertEqual((s["tp"], s["tn"], s["fp"], s["fn"]), (2, 1, 1, 1))
        self.assertEqual(s["agreement_pct"], 60.0)
        self.assertEqual(s["conservative_all_pct"], 50.0)
        self.assertEqual(s["random_comparable"], 4)
        self.assertEqual(s["random_agree"], 2)
        self.assertEqual(s["agreement_random_pct"], 50.0)
        self.assertEqual(s["mismatch_breakdown"]["boundary_tolerance"], 1)
        self.assertEqual(s["mismatch_breakdown"]["model_side"], 1)
        mm = {m["id"]: m for m in r["mismatches"]}
        self.assertEqual(mm["P3"]["type"], "FN")
        self.assertEqual(mm["P3"]["category"], "boundary_tolerance")
        self.assertEqual(mm["P4"]["type"], "FP")
        self.assertEqual(mm["P4"]["category"], "model_side")
        self.assertTrue(mm["P4"]["in_acceptance_bounds"])
        self.assertEqual(r["excluded"][0]["excluded_reason"], "rg_no_status")
        # Endpoint drift: P1/P6 accepted below old folded bound.
        j2d = r["endpoints"]["drift"]["min_j2_plus_j3"]
        self.assertEqual(j2d["sample_accepted"], -50.0)
        self.assertEqual(j2d["sample_id"], "P1")
        self.assertAlmostEqual(j2d["delta"], -50.0 - REF["min_j2_plus_j3"], places=9)
        self.assertEqual(set(j2d["violating_ids"]), {"P1", "P6"})
        self.assertFalse(j2d["holds"])
        wxd = r["endpoints"]["drift"]["max_wrist_x_mm"]
        self.assertEqual(wxd["sample_accepted"], 810.0)
        self.assertTrue(wxd["holds"])
        self.assertEqual(wxd["violating_ids"], [])
        self.assertFalse(r["endpoints"]["endpoint_holds"])
        self.assertEqual(r["endpoints"]["nearest_rejected"]["wrist_x_mm_above"]["id"], "P2")
        self.assertAlmostEqual(
            r["endpoints"]["nearest_rejected"]["wrist_x_mm_above"]["delta_to_reference"],
            900.0 - REF["max_wrist_x_mm"], places=9)

    def test_endpoint_holds_when_all_accepted_inside(self):
        pts = [
            _pt("A1", 0, "reachable", j2=-45.0, wx=700.0),
            _pt("B1", 15017, "outside_limits", j2=-47.0, wx=830.0),
        ]
        limits = {"model": "m", "acceptance": dict(REF)}
        r = V.compare_sample(V._normalize_points(pts, {}, {}, {}), limits)
        ep = r["endpoints"]
        self.assertTrue(ep["drift"]["min_j2_plus_j3"]["holds"])
        self.assertTrue(ep["drift"]["max_wrist_x_mm"]["holds"])
        self.assertTrue(ep["endpoint_holds"])
        self.assertEqual(ep["nearest_rejected"]["j2_plus_j3_below"]["id"], "B1")
        self.assertEqual(ep["nearest_rejected"]["wrist_x_mm_above"]["id"], "B1")

    def test_fk_error_excluded_and_missing_geometry_not_holds(self):
        pts = [_pt("X1", 0, "fk_error")]
        limits = {"model": "m", "acceptance": dict(REF)}
        r = V.compare_sample(V._normalize_points(pts, {}, {}, {}), limits)
        self.assertEqual(r["summary"]["excluded"], 1)
        self.assertEqual(r["excluded"][0]["excluded_reason"], "rg_fk_error")
        self.assertIsNone(r["endpoints"]["endpoint_holds"])
        self.assertIsNone(r["endpoints"]["drift"]["min_j2_plus_j3"]["holds"])

    def test_j2_derived_from_joints_when_geometry_missing(self):
        p = {"id": "J1", "bucket": "random",
             "rg": {"status": 0}, "rgx": {"verdict": "reachable",
                                          "joints_deg": [0.0, 10.0, -60.0, 0.0, 5.0, 0.0]}}
        r = V.compare_sample(V._normalize_points([p], {}, {}, {}),
                             {"model": "m", "acceptance": dict(REF)})
        self.assertAlmostEqual(r["points"][0]["geometry"]["j2_plus_j3"], -50.0)


class TestInputsAndOutputGuard(unittest.TestCase):
    def test_separate_dataset_rg_rgx_join_and_72_statuses(self):
        d = Path(tempfile.mkdtemp())
        dataset = d / "ds.json"
        dataset.write_text(json.dumps({"points": [
            {"id": "R001", "bucket": "random", "pose": {"x": 1}},
            {"id": "R002", "bucket": "grid", "pose": {"x": 2}},
        ]}), encoding="utf-8")
        rg = d / "rg.json"
        rg.write_text(json.dumps({"rg_config_mode": "turn_grid_72",
                                  "rg_config_count": 72,
                                  "per_point": [
                                      {"id": "R001", "statuses_by_config": [15018] * 71 + [0]},
                                      {"id": "R002", "statuses_by_config": [15017] * 72},
                                  ]}), encoding="utf-8")
        rgx = d / "rgx.json"
        rgx.write_text(json.dumps({"points": [
            {"id": "R001", "verdict": "reachable",
             "joints_deg": [0, 10, -60, 0, 5, 0]},
            {"id": "R002", "verdict": "outside_limits", "joints_deg": None},
        ]}), encoding="utf-8")
        report = V.build_verify_report(
            dataset=dataset, rg=rg, rgx=rgx, limits_path=_limits_file(d))
        s = report["summary"]
        self.assertEqual((s["total"], s["comparable"], s["tp"], s["tn"]), (2, 2, 1, 1))
        self.assertEqual(report["points"][0]["geometry"]["j2_plus_j3"], -50.0)

    def test_output_guard_rejects_outside_allowed_root(self):
        d = Path(tempfile.mkdtemp())
        with self.assertRaisesRegex(ValueError, "not allowed"):
            V.ensure_output_allowed(d / "verify.json")
        with self.assertRaisesRegex(ValueError, "directory"):
            V.ensure_output_allowed(d, root=d)

    def test_cli_writes_inside_patched_root(self):
        d = Path(tempfile.mkdtemp())
        sample = d / "sample.json"
        sample.write_text(json.dumps(_sample([
            _pt("P1", 0, "reachable", j2=-50.0, wx=400.0),
            _pt("P2", 15017, "outside_limits", j2=-40.0, wx=900.0),
        ])), encoding="utf-8")
        root = d / "analysis"
        out = root / "sub" / "verify.json"
        with mock.patch.object(V, "ALLOWED_OUTPUT_ROOT", root):
            rc = V.main(["--sample", str(sample), "--limits", str(_limits_file(d)),
                         "--out", str(out)])
        self.assertEqual(rc, 0)
        doc = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(doc["schema_version"], "rgx-c2-cross-seed-verify/v0.1")
        self.assertEqual(doc["summary"]["comparable"], 2)
        self.assertFalse(doc["endpoints"]["endpoint_holds"])

    def test_cli_rejects_outside_root_and_bad_inputs(self):
        d = Path(tempfile.mkdtemp())
        sample = d / "sample.json"
        sample.write_text(json.dumps(_sample([_pt("P1", 0, "reachable")])),
                          encoding="utf-8")
        rc = V.main(["--sample", str(sample), "--limits", str(_limits_file(d)),
                     "--out", str(d / "outside.json")])
        self.assertEqual(rc, 2)
        self.assertFalse((d / "outside.json").exists())
        with mock.patch.object(V, "ALLOWED_OUTPUT_ROOT", d):
            self.assertEqual(V.main(["--limits", str(_limits_file(d)),
                                     "--out", str(d / "x.json")]), 2)

    def test_loads_reference_limits_readonly_when_available(self):
        if not V.DEFAULT_LIMITS.exists():
            self.skipTest("local limits_cr14.json not present")
        lim = V.load_limits(V.DEFAULT_LIMITS, "CR-14iA/L")
        self.assertAlmostEqual(lim["acceptance"]["min_j2_plus_j3"],
                               -45.527401036153265, places=12)
        self.assertAlmostEqual(lim["acceptance"]["max_wrist_x_mm"],
                               817.3631132126839, places=9)


if __name__ == "__main__":
    unittest.main(verbosity=2)
