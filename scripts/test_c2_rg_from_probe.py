#!/usr/bin/env python3
"""`scripts/c2_rg_from_probe.py` 的离线判据（C2 探针产物 → c2 report --rg）。

只测**映射逻辑**（不碰控制器、不跑 c2 report）：覆盖「任意候选命中即可达」、
代表性非零码、没结果 → no_status_reason、未知状态码透传、缺字段、三态归属，
以及输出是否满足 `parse_rg_points` 的契约（id 必有、status 整数或 null+reason）。

跑法::

    python scripts/test_c2_rg_from_probe.py
    python -m pytest scripts/test_c2_rg_from_probe.py -q
"""
from __future__ import annotations

import sys
import unittest
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")

sys.path.insert(0, str(Path(__file__).resolve().parent))
import c2_rg_from_probe as C  # noqa: E402


def pt(**kw):
    base = {"idx": 1, "id": "R001", "bucket": "random", "target": {},
            "status": None, "ok": None, "statuses_by_config": None,
            "hit_config": None, "note": None}
    base.update(kw)
    return base


class TestPointMapping(unittest.TestCase):
    def test_hit_in_non_primary_standard_config_is_reachable(self):
        # 首组构型 = 15018（不可达），第 2 组标准构型 = 0 ⇒ 必须判可达（any_standard_config 口径）。
        p = pt(status=15018, ok=True,
               statuses_by_config=[15018, 0, None, None, None, None, None, None], hit_config=2)
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "status": 0})

    def test_ok_flag_true_forces_reachable(self):
        p = pt(status=1, ok=True, statuses_by_config=[1, 1, 1, 1, 1, 1, 1, 1])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed")["status"], 0)

    def test_all_nonzero_uses_primary(self):
        p = pt(status=15017, ok=False,
               statuses_by_config=[15017, 15018, 15018, 15018, 15018, 15018, 15018, 15018])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "status": 15017})

    def test_primary_none_falls_back_to_first_non_null(self):
        p = pt(status=None, ok=False,
               statuses_by_config=[None, None, 15018, 15018, 15018, 15018, 15018, 15018])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed")["status"], 15018)

    def test_unknown_status_code_passed_through(self):
        p = pt(status=99999, ok=False, statuses_by_config=[99999, 99999])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed")["status"], 99999)

    def test_missing_ok_computed_from_statuses(self):
        # 没有 ok 字段，靠 statuses_by_config 里有 0 推出可达。
        p = pt(ok=None, status=None, statuses_by_config=[15018, 0])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed")["status"], 0)


class TestNoResultTriState(unittest.TestCase):
    def test_statuses_none_is_no_info(self):
        p = pt(statuses_by_config=None, note="no_result")
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "no_status_reason": "rg_probe_not_executed"})

    def test_statuses_empty_is_no_info(self):
        p = pt(statuses_by_config=[])
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "no_status_reason": "rg_probe_not_executed"})

    def test_statuses_all_none_is_no_info(self):
        p = pt(statuses_by_config=[None] * 8)
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "no_status_reason": "rg_probe_not_executed"})

    def test_note_no_result_overrides(self):
        p = pt(note="no_result", statuses_by_config=[0])  # 矛盾输入也按没结果处理
        self.assertIn("no_status_reason", C.convert_point(p, "rg_probe_not_executed"))

    def test_custom_missing_reason(self):
        p = pt(statuses_by_config=None)
        self.assertEqual(
            C.convert_point(p, "rg_output_missing")["no_status_reason"], "rg_output_missing")


class TestContractAndErrors(unittest.TestCase):
    def test_missing_id_raises(self):
        with self.assertRaises(ValueError):
            C.convert_point({"statuses_by_config": [0]}, "rg_probe_not_executed")

    def test_bad_missing_reason_raises(self):
        with self.assertRaises(ValueError):
            C.convert({"per_point": []}, "not_a_reason")

    def test_missing_per_point_raises(self):
        with self.assertRaises(ValueError):
            C.convert({"points": []}, "rg_probe_not_executed")

    def test_output_satisfies_parse_rg_points_contract(self):
        doc = {"dataset_id": "d1", "points_sha256": "ab",
               "rg_config_mode": "any_standard_config",
               "rg_config_labels": ["N U T, 0, 0, 0"],
               "per_point": [
                   pt(id="R001", statuses_by_config=[0]),
                   pt(id="R002", status=15018, statuses_by_config=[15018]),
                   pt(id="B003", statuses_by_config=None),
               ]}
        out = C.convert(doc, "rg_probe_not_executed")
        self.assertEqual(out["dataset_id"], "d1")
        self.assertEqual(out["rg_config_mode"], "any_standard_config")
        self.assertEqual(out["rg_config_labels"], ["N U T, 0, 0, 0"])
        self.assertEqual(len(out["points"]), 3)
        for p in out["points"]:
            self.assertIsInstance(p["id"], str)
            if "status" in p and p["status"] is not None:
                self.assertIsInstance(p["status"], int)
                self.assertNotIn("no_status_reason", p)
            else:
                self.assertIn(p["no_status_reason"], C.EXCLUDED_REASONS)
        # 三态：0 可达 / 非零不可达 / 缺 status 没答。
        self.assertEqual(out["points"][0]["status"], 0)
        self.assertEqual(out["points"][1]["status"], 15018)
        self.assertNotIn("status", out["points"][2])


class TestCli(unittest.TestCase):
    def test_cli_roundtrip(self):
        import json
        import tempfile
        d = Path(tempfile.mkdtemp())
        probe = d / "c2_rg.json"
        out = d / "rg.json"
        probe.write_text(json.dumps({"per_point": [
            pt(id="R001", statuses_by_config=[0]),
            pt(id="E001", statuses_by_config=None),
        ]}), encoding="utf-8")
        rc = C.main(["--probe", str(probe), "--out", str(out)])
        self.assertEqual(rc, 0)
        rg = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual([p["id"] for p in rg["points"]], ["R001", "E001"])
        self.assertEqual(rg["points"][0]["status"], 0)
        self.assertEqual(rg["points"][1]["no_status_reason"], "rg_probe_not_executed")

    def test_cli_bad_input_exit2(self):
        d = Path(__import__("tempfile").mkdtemp())
        probe = d / "bad.json"
        probe.write_text("{not json", encoding="utf-8")
        self.assertEqual(C.main(["--probe", str(probe), "--out", str(d / "o.json")]), 2)


class TestConfig72Compatibility(unittest.TestCase):
    def test_statuses_by_config_length_72_hit_and_representative(self):
        sts = [15018] * 72
        sts[68] = 0
        p = pt(status=15018, ok=True, statuses_by_config=sts, hit_config=69)
        self.assertEqual(C.convert_point(p, "rg_probe_not_executed"),
                         {"id": "R001", "status": 0})
        sts2 = [15018] * 72
        sts2[4] = 15017
        p2 = pt(status=15018, statuses_by_config=sts2)
        self.assertEqual(C.convert_point(p2, "rg_probe_not_executed")["status"], 15018)
        p3 = pt(statuses_by_config=[15017] * 72)
        self.assertEqual(C.convert_point(p3, "rg_probe_not_executed")["status"], 15017)

    def test_turn_doc_expects_72_and_old_8_still_accepted(self):
        turn_doc = {
            "rg_config_mode": "turn_grid_72",
            "rg_config_count": 72,
            "per_point": [pt(id="R001", statuses_by_config=[0] + [15018] * 71)],
        }
        out = C.convert(turn_doc)
        self.assertEqual(out["points"][0]["status"], 0)
        self.assertEqual(out["rg_config_count"], 72)
        bad = {"rg_config_mode": "turn_grid_72", "rg_config_count": 72,
               "per_point": [pt(id="R001", statuses_by_config=[0] * 8)]}
        with self.assertRaisesRegex(ValueError, "长度 8"):
            C.convert(bad)
        old = {"rg_config_mode": "any_standard_config", "rg_config_count": 8,
               "per_point": [pt(id="R001", statuses_by_config=[15018] * 7 + [0])]}
        self.assertEqual(C.convert(old)["points"][0]["status"], 0)


def _raw_batch(prog, point_statuses, n_configs=72, mode="turn_grid_72",
               include_begin=True, include_end=True, drop_row=None):
    out = []
    if include_begin:
        out.append(f"begin {prog} mode= {mode} base= 0 points= {len(point_statuses)}")
    for j in range(1, n_configs + 1):
        out.append(f"cfg {j} cnv= 0 config_data=")
    for i, sts in enumerate(point_statuses, 1):
        for j, s in enumerate(sts, 1):
            if drop_row == (i, j):
                continue
            out.append(f"p {i} c {j} s {s}")
    if include_end:
        out.append(f"end {prog}")
    return "".join(out)


class TestBatchManifestResume(unittest.TestCase):
    def _manifest(self, n_points=25, n_configs=72):
        return {
            "mode": "turn_grid_72", "config_mode": "turn_grid_72",
            "batch_size": n_points, "config_count": n_configs,
            "config_labels": [f"cfg-{i}" for i in range(n_configs)],
            "dataset_id": "ds1", "points_sha256": "sha",
            "batches": [
                {"no": 1, "karel": "C2T72B01", "tp": "C2T72T01",
                 "first_idx": 1, "last_idx": n_points,
                 "point_ids": [f"P{i:02d}" for i in range(1, n_points + 1)]},
            ],
        }

    def test_parse_raw_72_and_validate_begin_end_and_coverage(self):
        sts = [[15018] * 72 for _ in range(2)]
        sts[1][71] = 0
        parsed = C.parse_raw_batch(_raw_batch("C2X01", sts), prog="C2X01",
                                   mode="turn_grid_72", n_points=2, n_configs=72)
        self.assertEqual(parsed["statuses_by_point"][0], [15018] * 72)
        self.assertEqual(parsed["statuses_by_point"][1][-1], 0)
        self.assertEqual(len(parsed["cfg_rows"]), 72)
        with self.assertRaises(C.IncompleteBatchError):
            C.parse_raw_batch(_raw_batch("C2X01", sts, include_end=False),
                              prog="C2X01", n_points=2, n_configs=72)
        with self.assertRaises(C.IncompleteBatchError):
            C.parse_raw_batch(_raw_batch("C2X01", sts, include_begin=False),
                              prog="C2X01", n_points=2, n_configs=72)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            C.parse_raw_batch(_raw_batch("C2X01", sts, drop_row=(2, 72)),
                              prog="C2X01", n_points=2, n_configs=72)

    def test_aggregate_25_point_batch_checkpoint_resume(self):
        import json
        import tempfile
        d = Path(tempfile.mkdtemp())
        manifest = self._manifest(25, 72)
        (d / "batches.json").write_text(json.dumps(manifest), encoding="utf-8")
        raw = d / "raw"
        raw.mkdir()
        sts = [[15018] * 72 for _ in range(25)]
        sts[0][0] = 0
        sts[24][71] = 0
        # First run: raw incomplete -> pending, no partial => error.
        (raw / "C2T72B01.txt").write_text(
            _raw_batch("C2T72B01", sts, include_end=False), encoding="latin-1")
        with self.assertRaises(C.IncompleteBatchError):
            C.aggregate_batches(manifest, raw)
        # allow_partial writes checkpoint with 0 points.
        part = C.aggregate_batches(manifest, raw, allow_partial=True)
        self.assertFalse(part["batch_progress"]["complete"])
        self.assertEqual(part["batch_progress"]["pending_batches"], ["C2T72B01"])
        self.assertEqual(len(part["per_point"]), 0)
        # Complete raw -> full aggregation has 25 points / 1800 statuses.
        (raw / "C2T72B01.txt").write_text(
            _raw_batch("C2T72B01", sts), encoding="latin-1")
        full = C.aggregate_batches(manifest, raw, allow_partial=True)
        self.assertTrue(full["batch_progress"]["complete"])
        self.assertEqual(full["summary"]["total"], 25)
        self.assertEqual(full["summary"]["ok"], 2)
        self.assertEqual(len(full["per_point"]), 25)
        self.assertEqual(len(full["per_point"][0]["statuses_by_config"]), 72)
        self.assertEqual(full["per_point"][0]["status"], 0)
        self.assertEqual(full["per_point"][24]["hit_config"], 72)
        # Converted output works with c2_report --rg contract (72-compatible).
        rg = C.convert(full)
        self.assertEqual(len(rg["points"]), 25)
        self.assertEqual(rg["points"][0]["status"], 0)

    def test_resume_reuses_checkpoint_when_raw_removed(self):
        import json
        import tempfile
        d = Path(tempfile.mkdtemp())
        manifest = self._manifest(3, 72)
        raw = d / "raw"
        raw.mkdir()
        sts = [[15018] * 72 for _ in range(3)]
        sts[0][1] = 0
        (raw / "C2T72B01.txt").write_text(
            _raw_batch("C2T72B01", sts), encoding="latin-1")
        full = C.aggregate_batches(manifest, raw)
        (raw / "C2T72B01.txt").unlink()
        resumed = C.aggregate_batches(manifest, raw, previous=full)
        self.assertTrue(resumed["batch_progress"]["complete"])
        self.assertEqual(resumed["batch_progress"]["completed_batches"][0]["source"],
                         "checkpoint")
        self.assertEqual(resumed["per_point"], full["per_point"])

    def test_cli_manifest_writes_and_errors_on_incomplete(self):
        import json
        import tempfile
        d = Path(tempfile.mkdtemp())
        manifest = self._manifest(1, 72)
        (d / "batches.json").write_text(json.dumps(manifest), encoding="utf-8")
        (d / "c2_points.json").write_text(json.dumps({"points": [
            {"id": "P01", "bucket": "random", "pose": {}}]}), encoding="utf-8")
        raw = d / "raw"
        raw.mkdir()
        out = d / "out.json"
        rc = C.main(["--manifest", str(d / "batches.json"),
                     "--raw-dir", str(raw), "--out", str(out)])
        self.assertEqual(rc, 2)
        self.assertFalse(out.exists())
        rc = C.main(["--manifest", str(d / "batches.json"),
                     "--raw-dir", str(raw), "--out", str(out), "--allow-partial"])
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out.read_text(encoding="utf-8"))["summary"]["total"], 0)
        (raw / "C2T72B01.txt").write_text(
            _raw_batch("C2T72B01", [[15018] * 72]), encoding="latin-1")
        rc = C.main(["--manifest", str(d / "batches.json"),
                     "--raw-dir", str(raw), "--out", str(out)])
        self.assertEqual(rc, 0)
        doc = json.loads(out.read_text(encoding="utf-8"))
        self.assertEqual(doc["summary"]["total"], 1)
        self.assertEqual(doc["per_point"][0]["id"], "P01")


if __name__ == "__main__":
    unittest.main(verbosity=2)
