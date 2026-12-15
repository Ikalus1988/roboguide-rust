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


if __name__ == "__main__":
    unittest.main(verbosity=2)
