#!/usr/bin/env python3
"""G2.3 RG-side pose programs: generate + compile KAREL positioning programs.

Each program drives the robot to one manifest j_deg state (absolute joints,
CURJPOS -> CNV_JPOS_REL -> set ra[1..6] -> CNV_REL_JPOS -> MOVE TO), then holds
(DELAY) so the capture step can screenshot the 3D view + joint readout at rest.

States (from roboguide-rust-data/g23/manifest.jsonl, deduped):
  P1 [40, 0, 0, 0, -90, 0]        base pose for RGXMOVE2/4 runs
  P2 [40, 15, 0, 0, -90, 0]       G23-01/03/04 (RGXMOVE2 plateau)
  P3 [40, 14.99, 0, 0, -90, 0]    G23-02 (transient - positioning repro)
  P4 [50, -10, 10, 0, -90, 0]     G23-05..08 (RGXMOVE4 plateau)
  P5 [0, 0, 0, 0, -90, 0]         G23-09/10 (RGXMOVE rest state)

Usage:
  python scripts/g23_pose_gen.py                # generate .kl into build/g23pose/
  python scripts/g23_pose_gen.py --compile      # + ktrans -> .pc
"""

import argparse
import subprocess
import sys
from pathlib import Path

KTRANS = Path(r"D:\program\roboguide\WinOLPC\bin\ktrans.exe")

POSES = {
    "G23P1": [40.0, 0.0, 0.0, 0.0, -90.0, 0.0],
    "G23P2": [40.0, 15.0, 0.0, 0.0, -90.0, 0.0],
    "G23P3": [40.0, 14.99, 0.0, 0.0, -90.0, 0.0],
    "G23P4": [50.0, -10.0, 10.0, 0.0, -90.0, 0.0],
    "G23P5": [0.0, 0.0, 0.0, 0.0, -90.0, 0.0],
}

TEMPLATE = """PROGRAM {name}
%COMMENT = 'G2.3 pose {name} -> [{j1}, {j2}, {j3}, {j4}, {j5}, {j6}]'
%NOBUSYLAMP
%NOLOCKGROUP
%NOPAUSE = COMMAND + TPENABLE + ERROR
%NOABORT = ERROR + COMMAND
%ENVIRONMENT uif
VAR
  jp : JOINTPOS
  ra : ARRAY[9] OF REAL
  st : INTEGER
BEGIN
  jp = CURJPOS(0, 0)
  CNV_JPOS_REL(jp, ra, st)
  ra[1] = {j1}
  ra[2] = {j2}
  ra[3] = {j3}
  ra[4] = {j4}
  ra[5] = {j5}
  ra[6] = {j6}
  CNV_REL_JPOS(ra, jp, st)
  MOVE TO jp
  WRITE('{name}-AT-POSE', CR)
  DELAY 3600
END {name}
"""


def fmt(v: float) -> str:
    return f"{v:.2f}"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--compile", action="store_true", help="run ktrans on generated .kl")
    ap.add_argument("--out", default=r"D:\roboguide-rust\build\g23pose", help="output dir")
    args = ap.parse_args()

    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)

    for name, j in POSES.items():
        src = out / f"{name}.KL"
        src.write_text(
            TEMPLATE.format(
                name=name,
                j1=fmt(j[0]), j2=fmt(j[1]), j3=fmt(j[2]),
                j4=fmt(j[3]), j5=fmt(j[4]), j6=fmt(j[5]),
            ),
            encoding="ascii",
        )
        print(f"wrote {src}")

    if args.compile:
        if not KTRANS.exists():
            print(f"FAIL ktrans not found: {KTRANS}", file=sys.stderr)
            return 1
        # ktrans drops <name>.pc lowercased into the CWD; run it from `out`.
        for name in POSES:
            kl = out / f"{name}.KL"
            r = subprocess.run([str(KTRANS), str(kl)], capture_output=True, text=True,
                               encoding="utf-8", errors="replace", timeout=60, cwd=out)
            pc = out / f"{name.lower()}.pc"
            ok = pc.exists() and r.returncode == 0 and "successful" in r.stdout.lower()
            print(f"ktrans {name}: rc={r.returncode} pc={'OK' if pc.exists() else 'MISSING'}")
            if not ok:
                print(r.stdout[-400:], r.stderr[-400:], file=sys.stderr)
                return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
