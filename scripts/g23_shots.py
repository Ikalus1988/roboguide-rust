#!/usr/bin/env python3
"""G2.3 our-side capture: golden-set replay screenshots + manifest.

Sampling protocol: docs/g23-sampling.md (10 items = 2 per golden report,
t at exact sample times n/4 and 3n/4). For each item this script launches
rgx-gui paused at that t (fixed 1200x700 window), captures the window via
scripts/capture_window.ps1, closes it, and writes manifest.jsonl.

Usage:
  python scripts/g23_shots.py --gui target/debug/rgx-gui.exe \
      --corpus D:/roboguide-rust-data/golden --out D:/roboguide-rust-data/g23
  python scripts/g23_shots.py --verify --out D:/roboguide-rust-data/g23 \
      --corpus D:/roboguide-rust-data/golden

Exit 0 = 10/10 captured (or verified).
"""

import argparse
import ctypes
import json
import subprocess
import sys
import time
from pathlib import Path

user32 = ctypes.WinDLL("user32", use_last_error=True)
WM_CLOSE = 0x0010


def pick_samples(corpus: Path):
    """2 sample points per report at n/4 and 3n/4 (exact sample t_ms values)."""
    items = []
    reports = []
    for path in sorted(corpus.glob("*.json")):
        if not path.stem:
            print(f"WARN skip dotfile {path.name!r}")
            continue
        try:
            rep = json.loads(path.read_text(encoding="utf-8"))
        except ValueError:
            print(f"WARN skip {path.name}: not JSON")
            continue
        if rep.get("schema_version") != "rgx-golden/v0.1" or not rep.get("samples"):
            print(f"WARN skip {path.name}: not a golden report")
            continue
        reports.append((path, rep))
    for idx, (path, rep) in enumerate(reports):
        samples = rep["samples"]
        if len(samples) < 2:
            print(f"WARN skip {path.name}: {len(samples)} samples")
            continue
        for k in (len(samples) // 4, (3 * len(samples)) // 4):
            s = samples[k]
            items.append(
                {
                    "id": f"G23-{len(items) + 1:02d}",
                    "report": path.name,
                    "track_index": idx,
                    "t_ms": s["t_ms"],
                    "j_deg": s["j_deg"],
                }
            )
    return items


WINDOW_TITLE = "rgx workbench"


def wait_window(pid: int, timeout_s: float = 30.0) -> int:
    """Wait for the *titled* workbench window, not just any visible window.

    Winit puts up an untitled 'Winit Thread Event Target' within ~0.2s while the
    real window only appears after Bevy init (~3-4s cold). Matching the first
    visible window made capture fire at ~1.7s against no main window (race; the
    2026-11-24 first batch only passed because the machine was warm).
    """
    for _ in range(int(timeout_s * 10)):
        proc = subprocess.run(
            ["tasklist", "/FI", f"PID eq {pid}", "/FO", "CSV", "/NH"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if str(pid) not in proc.stdout:
            sys.exit(f"process {pid} died before showing a window")
        hwnd = _find_hwnd(pid, WINDOW_TITLE)
        if hwnd:
            return hwnd
        time.sleep(0.1)
    sys.exit(f"titled window for pid {pid} not found in {timeout_s}s")


def _find_hwnd(pid: int, title_like: str = "") -> int:
    found = []

    @ctypes.WINFUNCTYPE(ctypes.c_bool, ctypes.c_void_p, ctypes.c_long)
    def cb(hwnd, _):
        wpid = ctypes.c_ulong()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value == pid and user32.IsWindowVisible(hwnd):
            if title_like:
                buf = ctypes.create_unicode_buffer(256)
                user32.GetWindowTextW(hwnd, buf, 256)
                if title_like.lower() not in buf.value.lower():
                    return True
            found.append(hwnd)
            return False
        return True

    user32.EnumWindows(cb, 0)
    return found[0] if found else 0


def close_window(hwnd: int) -> None:
    user32.PostMessageW(hwnd, WM_CLOSE, None, None)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--gui", default="target/debug/rgx-gui.exe")
    ap.add_argument("--corpus", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--verify", action="store_true")
    args = ap.parse_args()

    corpus = Path(args.corpus).resolve()
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    manifest_path = out / "manifest.jsonl"
    capture = Path(__file__).parent / "capture_window.ps1"
    gui = Path(args.gui).resolve()
    if not args.verify and not gui.exists():
        sys.exit(f"FAIL rgx-gui binary not found: {gui}")

    if args.verify:
        ok = verify(manifest_path, corpus, out)
        sys.exit(0 if ok else 1)

    items = pick_samples(corpus)
    if len(items) != 10:
        print(f"WARN expected 10 items, got {len(items)} (corpus shape changed?)")

    # preserve RG-side collection fields written by g23_state_capture.py
    # (rg_shot/rg_j_deg/rg_state/verdict/note) - this tool only rewrites our_shot
    prev: dict[str, dict] = {}
    if manifest_path.exists():
        for line in manifest_path.read_text(encoding="utf-8").splitlines():
            e = json.loads(line)
            prev[e["id"]] = e

    for it in items:
        shot = f"{it['id']}_ours.png"
        print(f"[{it['id']}] {it['report']} @ {it['t_ms']}ms -> {shot}")
        proc = subprocess.Popen(
            [str(gui), str(corpus), "--track", str(it["track_index"]), "--t", str(it["t_ms"])],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        hwnd = 0
        try:
            hwnd = wait_window(proc.pid)
            time.sleep(1.5)  # let the first frames render + fonts inject
            # PrintWindow offscreen grab: CopyFromScreen captures whatever
            # window happens to overlap ours (2026-11-25: a terminal covered
            # the viewport in 5/10 shots), PrintWindow renders the window
            # itself regardless of occlusion
            r = subprocess.run(
                [
                    sys.executable, "-I", str(Path(__file__).parent / "capture_offscreen.py"),
                    "--hwnd", str(hwnd), "--out", str(out / shot),
                ],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=60,
            )
            if r.returncode != 0:
                sys.exit(f"capture failed: {r.stdout} {r.stderr}")
            it["our_shot"] = shot
        finally:
            if hwnd:
                close_window(hwnd)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
        time.sleep(0.5)

    for it in items:
        old = prev.get(it["id"], {})
        for k in ("rg_shot", "rg_j_deg", "rg_state", "verdict", "note"):
            if k in old:
                it[k] = old[k]
            elif k == "verdict":
                it[k] = "pending"
            else:
                it[k] = None

    with manifest_path.open("w", encoding="utf-8") as f:
        for it in items:
            f.write(json.dumps(it, ensure_ascii=False) + "\n")
    print(f"manifest: {manifest_path} ({len(items)} items)")


def verify(manifest_path: Path, corpus: Path, out: Path) -> bool:
    if not manifest_path.exists():
        print(f"FAIL no manifest at {manifest_path}")
        return False
    ok = True
    count = 0
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        it = json.loads(line)
        count += 1
        shot = out / it["our_shot"]
        if not shot.exists():
            print(f"FAIL {it['id']}: missing our_shot {shot.name}")
            ok = False
        rep = json.loads((corpus / it["report"]).read_text(encoding="utf-8"))
        golden = next((s for s in rep["samples"] if s["t_ms"] == it["t_ms"]), None)
        if golden is None:
            print(f"FAIL {it['id']}: t_ms {it['t_ms']} not a sample of {it['report']}")
            ok = False
        elif golden["j_deg"] != it["j_deg"]:
            print(f"FAIL {it['id']}: j_deg mismatch vs golden")
            ok = False
        if it["verdict"] != "pending":
            print(f"NOTE {it['id']}: verdict={it['verdict']} rg_shot={it['rg_shot']}")
    print(f"verify: {count} items, {'OK' if ok else 'FAIL'} (rg side pending is expected)")
    return ok


if __name__ == "__main__":
    main()
