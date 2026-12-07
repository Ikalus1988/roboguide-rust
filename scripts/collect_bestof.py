#!/usr/bin/env python3
"""Best-of golden collection driver (storm-aware, cumulative).

Storm model: each death-clock strike poisons the controller for a few
minutes; a clean window follows. A round blasts what it can; two EMPTY runs
in a row mean the window closed (stop early, relaunch in the next round).

Data-safety rules (hard-won):
- attempts land in golden_raw/attempt/<slot>.a<k>.<stamp> (never collide
  across invocations), canonical files are never written directly;
- selection is cumulative: existing canonical files seed `best`, a new
  attempt replaces only if strictly better by target-swing match.

Usage:
  python -I scripts/collect_bestof.py <workcell> [--rounds 3] [--skip-relaunch-first]

Targets (deg): RGXMOVE J1=15 | RGXMOVE2 J2=15 | RGXMOVE3 J5=20 |
RGXMOVE4 J1=J2=J3=10 | RGXMOVE5 J1=20. FULL = key joints within 2deg.
"""
from __future__ import annotations

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import shutil
import subprocess
import sys
import time
from pathlib import Path

RGMCP = Path(r"D:\roboguide-mcp")
SAMPLE = Path(r"D:\roboguide-rust") / "scripts" / "sample_cycle.py"
DATA = corpus("golden_raw")
ATTEMPT = DATA / "attempt"

TARGETS: dict[str, dict[int, float]] = {
    "RGXMOVE": {0: 15.0},
    "RGXMOVE2": {1: 15.0},
    "RGXMOVE3": {4: 20.0},
    "RGXMOVE4": {0: 10.0, 1: 10.0, 2: 10.0},
    "RGXMOVE5": {0: 20.0},
}
SLOTS = [(p, r) for p in TARGETS for r in ("r1", "r2")]
FULL_TOL = 2.0


def swing_of(path: Path) -> list[float] | None:
    try:
        s = json.load(open(path, encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    if not s:
        return None
    return [max(x[j + 1] for x in s) - min(x[j + 1] for x in s) for j in range(6)]


def quality(sw: list[float] | None, target: dict[int, float]) -> float:
    if sw is None:
        return 999.0
    return max(abs(sw[j] - t) for j, t in target.items())


def run_slot(workcell: str, prog: str, rnd: str, stamp: str, k: int) -> list[float] | None:
    out = ATTEMPT / f"{prog}.{rnd}.a{k}.{stamp}.samples.json"
    prof = ATTEMPT / f"{prog}.{rnd}.a{k}.{stamp}.profiler.json"
    subprocess.run(
        [
            sys.executable, "-I", str(SAMPLE),
            "--workcell", workcell, "--program", prog,
            "--out", str(out), "--profiler-out", str(prof),
            "--timeout-s", "12", "--no-restore", "--skip-unprotect", "--force",
        ],
        cwd=RGMCP, capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=180,
    )
    return swing_of(out) if out.exists() else None


def relaunch(workcell: str) -> None:
    subprocess.run(
        [sys.executable, "tools/restart_workcell.py", workcell, "--relaunch"],
        cwd=RGMCP, capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=600,
    )
    time.sleep(25)
    subprocess.run(
        [sys.executable, "tools/http_kcl.py", workcell, "--unprotect"],
        cwd=RGMCP, capture_output=True, text=True,
        encoding="utf-8", errors="replace", timeout=60,
    )


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("workcell")
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--skip-relaunch-first", action="store_true")
    args = ap.parse_args()
    ATTEMPT.mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%H%M%S")

    # cumulative seeding: existing canonical files count as candidates
    best: dict[tuple[str, str], tuple[float, Path, list[float] | None]] = {}
    for p, r in SLOTS:
        cand = DATA / f"{p}.{r}.samples.json"
        if cand.exists():
            sw = swing_of(cand)
            best[(p, r)] = (quality(sw, TARGETS[p]), cand, sw)

    for k in range(1, args.rounds + 1):
        need = [
            s for s in SLOTS
            if quality(best.get(s, (999.0, None, None))[2], TARGETS[s[0]]) > FULL_TOL
        ]
        if not need:
            break
        if k > 1 or not args.skip_relaunch_first:
            print(f"[round {k}] relaunch {args.workcell} for {len(need)} slots")
            relaunch(args.workcell)
        empties = 0
        for p, r in need:
            sw = run_slot(args.workcell, p, r, stamp, k)
            q = quality(sw, TARGETS[p])
            if sw is None:
                empties += 1
                if empties >= 2:
                    print(f"  {p}.{r} a{k}: EMPTY (window closed, aborting round)")
                    break
            else:
                empties = 0
            out = ATTEMPT / f"{p}.{r}.a{k}.{stamp}.samples.json"
            if (p, r) not in best or q < best[(p, r)][0]:
                best[(p, r)] = (q, out, sw)
            tag = "FULL" if q <= FULL_TOL else f"q={q:.1f}"
            print(f"  {p}.{r} a{k}: {tag} {[round(v, 1) for v in sw] if sw else 'EMPTY'}")

    full = 0
    for p, r in SLOTS:
        q, src, sw = best.get((p, r), (999.0, None, None))
        if src is None:
            print(f"{p}.{r}: MISSING")
            continue
        tag = "FULL" if q <= FULL_TOL else "PARTIAL"
        if q <= FULL_TOL:
            full += 1
        dst = DATA / f"{p}.{r}.samples.json"
        if src.resolve() != dst.resolve():
            shutil.copy(src, dst)
            prof_src = src.name.replace(".samples.json", ".profiler.json")
            prof_dst = f"{p}.{r}.profiler.json"
            if (src.parent / prof_src).exists():
                shutil.copy(src.parent / prof_src, DATA / prof_dst)
        print(f"{p}.{r}: {tag} <- {src.name}")
    print(f"slots_full={full}/{len(SLOTS)}")
    return 0 if full == len(SLOTS) else 1


if __name__ == "__main__":
    sys.exit(main())
