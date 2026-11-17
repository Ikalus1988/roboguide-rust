#!/usr/bin/env python3
"""Golden standard collector (G0.2) - assemble rgx-golden/v0.1 reports.

Two-stage design (contract single-source rule):
  stage 1 (harness, ROBOGUIDE live): produce raw dumps -- samples + profiler
  stage 2 (this script): assemble + validate via `rgx golden validate`

Stage 1 driving lives in roboguide-mcp (tp_sm / restart_workcell), not here.
Typical live sequence on R558LAB (calibrate against real cell before first use):

  1. restart_workcell.py R558LAB --relaunch          # if workcell down
  2. tp_sm.py --power-restart                        # controller clean boot
  3. tp_sm.py --cycle --rounds 1 --program <PROG>    # run program once
  4. sampler hook (--sampler-cmd) captures joint series at fixed rate
     (HTTP KCL / CGTP polling of current joint position during the run)
  5. Profiler totals exported from RG Test-Run -> Profiler (GUI step, tp_sm
     extension TODO) into profiler JSON

Raw input formats (stage 1 outputs, synthetic example in --help):
  samples.json : [[t_ms, j1, j2, j3, j4, j5, j6], ...]
  profiler.json: {"total_s": 7.2, "motion_s": 6.8, "io_wait_s": 0.4,
                  "segments": [{"line": 1, "label": "J P[1]", "t_s": 0.8}]}

Usage:
  python -I scripts/collect_golden.py \
      --program UHSCTA --robot-model "M-10iA/12" \
      --samples samples.json --profiler profiler.json \
      --out D:/roboguide-rust-data/golden/UHSCTA__M-10iA-12.json

  # then (validation is single-sourced in Rust):
  rgx golden validate D:/roboguide-rust-data/golden/UHSCTA__M-10iA-12.json

Idempotence rule (G0.3): collect the same program twice, then
  rgx golden diff a.json b.json   must print DIFF CLEAN.
"""

import argparse
import json
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

SCHEMA_VERSION = "rgx-golden/v0.1"


def load_json(path: Path):
    with path.open(encoding="utf-8") as f:
        return json.load(f)


def build_report(args) -> dict:
    raw_samples = load_json(args.samples)
    samples = [
        {"t_ms": int(row[0]), "j_deg": [float(x) for x in row[1:7]]}
        for row in raw_samples
    ]
    samples.sort(key=lambda s: s["t_ms"])
    prof = load_json(args.profiler)
    return {
        "schema_version": SCHEMA_VERSION,
        "program": args.program,
        "robot_model": args.robot_model,
        "source": {
            "tool": "ROBOGUIDE",
            "version": args.rg_version,
            "collected_by": args.collected_by,
        },
        "collected_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "samples": samples,
        "profiler": {
            "total_s": float(prof["total_s"]),
            "motion_s": float(prof["motion_s"]),
            "io_wait_s": float(prof["io_wait_s"]),
            "segments": prof.get("segments", []),
        },
        "meta": {"collector": "collect_golden.py", "program_run": args.program_run},
    }


def main() -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--program", required=True)
    p.add_argument("--robot-model", required=True)
    p.add_argument("--samples", required=True, type=Path, help="raw samples JSON")
    p.add_argument("--profiler", required=True, type=Path, help="raw profiler JSON")
    p.add_argument("--out", required=True, type=Path, help="golden report output path")
    p.add_argument("--rg-version", default="9.40")
    p.add_argument("--collected-by", default="tp_sm+http-kcl")
    p.add_argument("--program-run", default="cycle-1", help="run label for traceability")
    p.add_argument(
        "--skip-validate",
        action="store_true",
        help="do not shell out to `rgx golden validate` after assembly",
    )
    args = p.parse_args()

    report = build_report(args)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"wrote {args.out} ({len(report['samples'])} samples)")

    if not args.skip_validate:
        rgx = Path(__file__).resolve().parent.parent / "target" / "release" / "rgx.exe"
        rgx_bin = str(rgx) if rgx.exists() else "rgx"
        rc = subprocess.run(
            [rgx_bin, "golden", "validate", str(args.out)], check=False
        ).returncode
        if rc != 0:
            print("rgx golden validate FAILED", file=sys.stderr)
            return rc
        print("rgx golden validate OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
