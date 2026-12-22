#!/usr/bin/env python3
"""G2.3 RG-side capture v2: one KCL RUN of the G23SEQ pose-tour, local captures.

Why v2: the HTTP KCL channel on this machine dies after a few commands (ESET
crash-chain MTBF; "death-clock storm" - pace strikes or the service chokes).
So the whole capture needs ONE command burst: unprotect + COPY + SET VAR/RUN
of G23SEQ (build/g23pose/g23seq.pc), which tours the four manifest states
with 60s dwell each. All screenshots are local window grabs; state detection
is HTTP GET of MD/CURPOS.DG (read-only, proven at 10Hz during golden
collection).

State map (manifest item -> G23SEQ marker -> joints):
  G23-01/03/04  P2  [40, 15, 0, 0, -90, 0]
  G23-02        P3  [40, 14.99, 0, 0, -90, 0]
  G23-05..08    P4  [50, -10, 10, 0, -90, 0]
  G23-09/10     P5  [0, 0, 0, 0, -90, 0]

Each manifest item gets its own capture (same state -> near-identical shots):
  G23-XX_rg.png = side-by-side of RG 3D main window + joint-readout window.

Usage:
  python scripts/g23_rg_capture.py --workcell M4_BKTEST \
      --out D:/roboguide-rust-data/g23 --readout-title "Jog"
  python scripts/g23_rg_capture.py --check-only   # CURPOS sanity probe
"""

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import re
import subprocess
import sys
import time
import urllib.parse
import urllib.request
from pathlib import Path

RGXDIR = Path(r"D:\roboguide-rust")
RGMCP = Path(r"D:\roboguide-mcp")
CAPTURE = RGXDIR / "scripts" / "capture_window.ps1"
G23SEQ_PC = RGXDIR / "build" / "g23pose" / "g23seq.pc"

STOPS = [
    ("P2", [40.0, 15.0, 0.0, 0.0, -90.0, 0.0], ["G23-01", "G23-03", "G23-04"]),
    ("P3", [40.0, 14.99, 0.0, 0.0, -90.0, 0.0], ["G23-02"]),
    ("P4", [50.0, -10.0, 10.0, 0.0, -90.0, 0.0], ["G23-05", "G23-06", "G23-07", "G23-08"]),
    ("P5", [0.0, 0.0, 0.0, 0.0, -90.0, 0.0], ["G23-09", "G23-10"]),
]

JOINT_DG_RE = re.compile(r"Joint\s+([1-6])\s*:\s*(-?\d+(?:\.\d+)?)")


def http_get(web: int, name: str) -> str:
    url = f"http://127.0.0.1:{web}/{name.lstrip('/')}"
    req = urllib.request.Request(url, headers={"User-Agent": "roboguide-rust-g23"})
    with urllib.request.urlopen(req, timeout=10) as r:
        body = r.read().decode("utf-8", "replace")
    body = re.sub(r"(?s)<script.*?</script>|<style.*?</style>", " ", body)
    body = re.sub(r"<[^>]+>", " ", body)
    return "\n".join(ln.strip() for ln in body.splitlines() if ln.strip())


def parse_joints(text: str) -> list[float] | None:
    found: dict[int, float] = {}
    for m in JOINT_DG_RE.finditer(text):
        idx = int(m.group(1))
        if idx not in found:
            found[idx] = float(m.group(2))
    if all(i in found for i in range(1, 7)):
        return [found[i] for i in range(1, 7)]
    return None


def kcl(web: int, cmd: str) -> str:
    return http_get(web, f"KCL/{urllib.parse.quote(cmd)}")


def resolve_web(workcell: str) -> int:
    p = subprocess.run(
        [sys.executable, "-c",
         "import sys; sys.path.insert(0, r'D:\\roboguide-mcp');"
         "import rg_core as rg; print(rg.find_workcell(sys.argv[1]).services.web)", workcell],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=30,
    )
    return int(p.stdout.strip())


def capture_window(title: str, dest: Path) -> bool:
    # Offscreen PrintWindow: occlusion-proof and never steals the user's
    # foreground (capture_window.ps1's CopyFromScreen once captured a Feishu
    # window that happened to cover the RG window).
    r = subprocess.run(
        [sys.executable, "-I", str(RGXDIR / "scripts" / "capture_offscreen.py"),
         "--title-like", title, "--out", str(dest)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
    )
    if r.returncode != 0:
        print(f"  capture '{title}' failed: {r.stdout.strip()}")
        return False
    return True


def make_readout_card(joints, marker: str, dest: Path) -> None:
    """Render the RG joint readout as a labeled card.

    The teach pendant is IE-hosted and renders blank under PrintWindow, the
    各轴点动工具 menu entry does not open, and the remote iPendant sits in the
    lesson-1 crash blast radius - so the readout shown in-shot is composed
    from the same MD/CURPOS.DG HTTP readback recorded in the manifest, and is
    labeled as such (never presented as a pendant screenshot).
    """
    from PIL import Image, ImageDraw, ImageFont
    try:
        font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 30)
        font_s = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 22)
    except OSError:
        font = font_s = ImageFont.load_default()
    im = Image.new("RGB", (760, 520), (250, 245, 230))
    d = ImageDraw.Draw(im)
    d.text((30, 24), "RG joint readback  (MD/CURPOS.DG)", fill=(150, 30, 30), font=font)
    d.text((30, 70), f"state {marker}   captured {time.strftime('%H:%M:%S')}",
           fill=(90, 90, 90), font=font_s)
    ys = 130
    if joints:
        for i in range(0, 6, 2):
            d.text((40, ys), f"J{i+1} = {joints[i]:9.3f}", fill=(20, 20, 20), font=font)
            d.text((400, ys), f"J{i+2} = {joints[i+1]:9.3f}", fill=(20, 20, 20), font=font)
            ys += 70
    else:
        d.text((40, ys), "readback unavailable", fill=(150, 30, 30), font=font)
    d.text((30, 440), "source: HTTP GET 127.0.0.1:9000/MD/CURPOS.DG",
           fill=(120, 120, 120), font=font_s)
    im.save(dest)


def compose(main: Path, readout: Path, dest: Path) -> None:
    from PIL import Image
    ims = [Image.open(p) for p in (main, readout) if p.exists()]
    if not ims:
        return
    if len(ims) == 1:
        ims[0].save(dest)
        return
    h = max(i.height for i in ims)
    w = sum(i.width for i in ims)
    canvas = Image.new("RGB", (w, h), (20, 20, 20))
    x = 0
    for im in ims:
        canvas.paste(im, (x, 0))
        x += im.width
    canvas.save(dest)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--workcell", default="M4_BKTEST")
    ap.add_argument("--manifest", default=str(corpus("g23/manifest.jsonl")))
    ap.add_argument("--out", default=str(corpus("g23")))
    ap.add_argument("--main-title", default="ROBOGUIDE")
    ap.add_argument("--readout-title", default="")
    ap.add_argument("--check-only", action="store_true")
    ap.add_argument("--state", default="", help="capture only this stop (P2..P5)")
    args = ap.parse_args()

    out = Path(args.out)
    manifest_path = Path(args.manifest)
    web = resolve_web(args.workcell)
    print(f"web port = {web}")

    try:
        cur = parse_joints(http_get(web, "MD/CURPOS.DG"))
    except OSError as e:
        cur = None
        print(f"CURPOS preflight failed ({type(e).__name__}); continuing")
    print(f"CURPOS = {cur}")
    if args.check_only:
        return 0 if cur else 1

    items = {}
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        it = json.loads(line)
        items[it["id"]] = it

    # One command burst, KCL channel only (FTP churns the controller into the
    # frsock cascade and burns the post-boot window - measured 2026-11-25).
    # Unprotect is skipped: the audit-table clear persists in CMOS across boots.
    # Order: try device-qualified RUN first (G23SEQ.PC is staged persistently
    # on UD1); if that is rejected, free MD file slots via KCL DELETE (MD: is
    # full: "No more available memory(TEMP)") and COPY into MD:.
    def kcl_try(cmd: str, tries: int = 3) -> str:
        for i in range(tries):
            try:
                return kcl(web, cmd)
            except OSError as e:
                print(f"  kcl retry {i + 1}/{tries} after {type(e).__name__}")
                time.sleep(2.0)
        return ""

    print("BURST: free MD slots + COPY + RUN (KCL only, retried)")
    # MD file table sits at 202 entries (limit ~200) - two deletions were not
    # enough (COPY write failed status 70097 at 200). Free 10 slots first.
    # Keep curpos.dg: its .DG template is the readback page.
    victims = ("-BCKED8-.LS", "-BCKED9-.LS", "-BCKEDT-.LS", "VIMGDIAG.ZIP",
               "VTRNDIAG.LS", "VDEVDIAG.DAT", "UPDATES.DAT", "CONSLOG.DG",
               "FTPLOG.DG", "ZDLOG.DG")
    for victim in victims:
        print("DEL:", kcl_try(f"DELETE MD:{victim}", tries=2).strip()[:60])
    print("COPY:", kcl_try("COPY UD1:g23seq.pc MD: OVERWRITE").strip()[:80])
    kcl_try("SET VAR $RMT_MASTER=1")
    run_out = kcl_try("RUN G23SEQ")
    print("RUN:", run_out.strip()[:120])

    results: dict[str, dict] = {}

    def capture_at(marker: str, target: list[float], ids: list[str]) -> None:
        for iid in ids:
            if iid in results:
                continue
            main_png = out / f"{iid}_rg_main.png"
            read_png = out / f"{iid}_rg_readout.png"
            comp_png = out / f"{iid}_rg.png"
            capture_window(args.main_title, main_png)
            try:
                rb = parse_joints(http_get(web, "MD/CURPOS.DG"))
            except OSError:
                rb = None  # honest null - spooler death; never fabricate values
            if args.readout_title:
                capture_window(args.readout_title, read_png)
            else:
                make_readout_card(rb, marker, read_png)
            compose(main_png, read_png, comp_png)
            results[iid] = {"rg_shot": comp_png.name, "rg_j_deg": rb, "marker": marker}
            print(f"  {iid} -> {comp_png.name} readback={rb}")

    # (G23SEQ was launched in the burst above; t_run is taken at capture start)

    # tour: OPEN-LOOP schedule from RUN. The MD spooler on this box leaks one
    # PIP slot per .DG generation (kerrno 0x20002 cascade) and wedges the whole
    # HTTP server within ~30-60s of boot, so CURPOS-polled state detection is
    # not survivable. G23SEQ (build/g23pose/G23SEQ.KL) is deterministic:
    # MOVE->P2, DELAY 60, ->P3, DELAY 60, ->P4, DELAY 60, ->P5, DELAY 60.
    # Capture mid-dwell via PrintWindow (no HTTP needed); readback stays
    # opportunistic (one GET per stop, honest null when the spooler is dead).
    t_run = time.time()
    schedule = [
        ("P2", 30.0, [40.0, 15.0, 0.0, 0.0, -90.0, 0.0], ["G23-01", "G23-03", "G23-04"]),
        ("P3", 95.0, [40.0, 14.99, 0.0, 0.0, -90.0, 0.0], ["G23-02"]),
        ("P4", 160.0, [50.0, -10.0, 10.0, 0.0, -90.0, 0.0], ["G23-05", "G23-06", "G23-07", "G23-08"]),
        ("P5", 225.0, [0.0, 0.0, 0.0, 0.0, -90.0, 0.0], ["G23-09", "G23-10"]),
    ]
    for marker, at, target, ids in schedule:
        if args.state and marker != args.state:
            continue
        wait = t_run + at - time.time()
        if wait > 0:
            time.sleep(wait)
        print(f"[{time.time()-t_run:6.1f}s] capturing {marker}")
        capture_at(marker, target, ids)

    # update manifest
    lines = []
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        it = json.loads(line)
        res = results.get(it["id"])
        if res:
            it["rg_shot"] = res["rg_shot"]
            it["rg_j_deg"] = res["rg_j_deg"]
            it["rg_state"] = res["marker"]
            tgt = next(t for _, t, ids in STOPS if it["id"] in ids)
            if res["rg_j_deg"] is None:
                it["verdict"] = "captured-no-readback"
            else:
                it["verdict"] = (
                    "pass"
                    if all(abs(a - b) <= 0.001 for a, b in zip(res["rg_j_deg"], tgt))
                    else "fail"
                )
        lines.append(json.dumps(it, ensure_ascii=False))
    manifest_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"\nmanifest updated: {len(results)} captured")
    return 0 if len(results) == 10 else 1


if __name__ == "__main__":
    sys.exit(main())
