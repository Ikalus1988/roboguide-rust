#!/usr/bin/env python3
"""`scripts/c2_probe_any_config.py` 离线判据（any_standard_config 探针生成）。

只测纯离线：生成模板逐点用 8 组标准构型字符串（CNV_STR_CONF + POS + CHECK_EPOS），
不含旧 candidate_set_scan pow2 候选；批次/TP 产物形态正确；输入 fail-closed。
"""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import c2_probe_any_config as G  # noqa: E402

for _s in (sys.stdout, sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(errors="replace")


def dataset(n=2):
    return {
        "dataset_id": "synth_ds", "points_sha256": "sha", "robot_model": "SYNTH",
        "points": [
            {"id": f"P{i+1:02d}", "bucket": "random",
             "pose": {"x": (i + 1) * 1.25, "y": -2.0, "z": 3.5,
                      "w": 180.0, "p": 0.0, "r": 45.0}}
            for i in range(n)
        ],
    }


class TestDatasetValidation(unittest.TestCase):
    def test_rejects_duplicate_id(self):
        d = dataset(1)
        d["points"].append(dict(d["points"][0]))
        p = Path(tempfile.mkdtemp()) / "ds.json"
        p.write_text(json.dumps(d), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate"):
            G.load_dataset(p)

    def test_rejects_missing_pose_component(self):
        d = dataset(1)
        del d["points"][0]["pose"]["r"]
        p = Path(tempfile.mkdtemp()) / "ds.json"
        p.write_text(json.dumps(d), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "pose.r"):
            G.load_dataset(p)

    def test_rejects_empty_points(self):
        p = Path(tempfile.mkdtemp()) / "ds.json"
        p.write_text(json.dumps({"points": []}), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "non-empty"):
            G.load_dataset(p)


class TestGeneratedKarel(unittest.TestCase):
    def test_karel_uses_8_standard_config_strings(self):
        kl = G.render_karel(dataset(2)["points"], "C2XXB01")
        self.assertIn("mode= any_standard_config", kl)
        self.assertIn("CNV_STR_CONF(cfgstr[j], cfg[j], cst)", kl)
        self.assertIn("ep = POS(px[i], py[i], pz[i], pw[i], pp[i], pr[i], cfg[j])", kl)
        self.assertIn("CHECK_EPOS(ep, uf, ut, st, 1)", kl)
        self.assertIn("FOR j = 1 TO 8 DO", kl)
        for j, label in enumerate(G.STANDARD_CONFIGS, 1):
            self.assertIn(f"cfgstr[{j}] = '{label}'", kl)
        self.assertNotIn("cfg[1] = base", kl)
        self.assertNotIn("cfg[2] = 256", kl)
        self.assertEqual(len(G.STANDARD_CONFIGS), 8)
        self.assertEqual(len(set(G.STANDARD_CONFIGS)), 8)
        self.assertIn("px[1] = 1.250", kl)
        self.assertIn("px[2] = 2.500", kl)

    def test_write_batches_layout_and_manifest(self):
        out = Path(tempfile.mkdtemp())
        ds = dataset(21)
        batches = G.write_batches(ds, out, 20, "C2XXB", "C2XXT")
        self.assertEqual([(b["no"], b["first_idx"], b["last_idx"]) for b in batches],
                         [(1, 1, 20), (2, 21, 21)])
        self.assertTrue((out / "kl" / "C2XXB01.kl").exists())
        self.assertTrue((out / "tp" / "C2XXT02.LS").exists())
        ls = (out / "tp" / "C2XXT01.LS").read_bytes()
        self.assertIn(b"\r\n", ls)
        self.assertIn(b"CALL C2XXB01", ls)
        manifest = json.loads((out / "batches.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["mode"], "any_standard_config")
        self.assertEqual(manifest["config_labels"], list(G.STANDARD_CONFIGS))
        pdoc = json.loads((out / "c2_points.json").read_text(encoding="utf-8"))
        self.assertEqual(pdoc["rg_config_mode"], "any_standard_config")
        self.assertEqual(pdoc["rg_config_labels"], list(G.STANDARD_CONFIGS))

    def test_cli_writes_batches(self):
        d = Path(tempfile.mkdtemp())
        ds = d / "ds.json"
        ds.write_text(json.dumps(dataset(2)), encoding="utf-8")
        rc = G.main(["--dataset", str(ds), "--out", str(d / "out"),
                     "--prefix", "C2XXB", "--tp-prefix", "C2XXT"])
        self.assertEqual(rc, 0)
        self.assertTrue((d / "out" / "kl" / "C2XXB01.kl").exists())

    def test_cli_bad_input_exit2(self):
        d = Path(tempfile.mkdtemp())
        self.assertEqual(G.main(["--dataset", str(d / "missing.json"),
                                 "--out", str(d / "out")]), 2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
