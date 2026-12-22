"""G2.3 RG-side capture v6: one single-pose program per state, script-paced.

Why v6: KAREL `DELAY` never returns in this VRC (a tour with DELAY dwells
parks forever on the first DELAY - proven by the preamble test: the move
completed, the DELAY 3 after it did not). Also a zero-distance MOVE TO can
hang, so each state is its own program (G23P2..G23P5, no DELAY, no WRITE) and
the SCRIPT provides the pacing: run -> poll readback until the joints arrive
-> capture -> next. The readback at capture time is the manifest's rg_j_deg.

Usage:  python build/g23_state_capture.py
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import json
import subprocess
import sys
import threading
import time
from pathlib import Path

RGXDIR = Path(r"D:\roboguide-rust")
sys.path.insert(0, str(RGXDIR / "scripts"))

# COM 入口唯一（ADR-001/ADR-005）：见 scripts/rgx_com.py
import rgx_com  # noqa: E402

# Order matters: every hop must be a REAL move. The VRC swallows moves below
# ~0.05 deg (P2->P3 is 0.01 deg and never executes) and refuses P4's exact
# J2=-10.00 (limit-boundary, rejected from three start poses x6 fires), so
# P3 comes last (25 deg hop from P4) and P4 has a nudge fallback target.
STATES = [
    ("G23P5", "P5", [0.0, 0.0, 0.0, 0.0, -90.0, 0.0], ["G23-09", "G23-10"], None),
    ("G23P2", "P2", [40.0, 15.0, 0.0, 0.0, -90.0, 0.0], ["G23-01", "G23-03", "G23-04"], None),
    ("G23P4", "P4", [50.0, -10.0, 10.0, 0.0, -90.0, 0.0], ["G23-05", "G23-06", "G23-07", "G23-08"],
     [50.0, -9.95, 10.0, 0.0, -90.0, 0.0]),
    ("G23P3", "P3", [40.0, 14.99, 0.0, 0.0, -90.0, 0.0], ["G23-02"], None),
]


def invoke_method(obj, name, *args):
    import pythoncom
    ti = obj._oleobj_.GetTypeInfo()
    for i in range(ti.GetTypeAttr().cFuncs):
        fd = ti.GetFuncDesc(i)
        names = ti.GetNames(fd.memid)
        if names and names[0] == name:
            return obj._oleobj_.Invoke(fd.memid, 0, pythoncom.DISPATCH_METHOD, *args)
    raise AttributeError(f"{name} not in typeinfo")


def make_readout_card(joints, marker: str, dest: Path) -> None:
    from PIL import Image, ImageDraw, ImageFont
    try:
        font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 30)
        font_s = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 22)
    except OSError:
        font = font_s = ImageFont.load_default()
    im = Image.new("RGB", (760, 520), (250, 245, 230))
    d = ImageDraw.Draw(im)
    d.text((30, 24), "RG joint readback  (FRRobot COM)", fill=(150, 30, 30), font=font)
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
    d.text((30, 440), "source: FRRobot.FRCRobot COM  CurPosition.Group(1)",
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


def capture_window(title: str, dest: Path) -> bool:
    p = subprocess.run(
        [sys.executable, "-I", str(RGXDIR / "scripts" / "capture_offscreen.py"),
         "--title-like", title, "--out", str(dest)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60,
    )
    if p.returncode != 0:
        print(f"  capture '{title}' failed: {p.stdout.strip()}", flush=True)
        return False
    return True


def fire_run(prog_name: str, log: list[str]) -> None:
    """Fresh COM connection per state (main-thread object is apartment-bound)."""
    import pythoncom
    pythoncom.CoInitialize()
    try:
        r2 = rgx_com.connect()
        for cmd in (f"COPY UD1:{prog_name.lower()}.pc MD: OVERWRITE",
                    "SET VAR $RMT_MASTER=1"):
            try:
                r2.KCL(cmd, 3.0)
                log.append(f"KCL {cmd!r} ok")
            except Exception as e:  # noqa: BLE001
                log.append(f"KCL {cmd!r} note {str(e)[:60]}")
        try:
            invoke_method(r2.Programs.Item(prog_name), "Run", -1, 1, 0)
            log.append(f"Run {prog_name} fired")
        except Exception as e:  # noqa: BLE001
            log.append(f"Run {prog_name} FAIL {str(e)[:80]}")
    except Exception as e:  # noqa: BLE001
        log.append(f"fire FAIL {type(e).__name__} {str(e)[:80]}")
    finally:
        pythoncom.CoUninitialize()


def main() -> int:
    out = corpus("g23")
    manifest_path = out / "manifest.jsonl"

    r = rgx_com.connect()
    print("connected:", bool(r.IsConnected), flush=True)

    def read_joints():
        g = r.CurPosition.Group(1, 0)
        try:
            g.Refresh()
        except Exception:  # noqa: BLE001
            pass
        f = g.Formats(9)
        return [float(f.Item(i)) for i in range(1, 7)]

    results: dict[str, dict] = {}
    only = None
    if "--only" in sys.argv:
        only = sys.argv[sys.argv.index("--only") + 1]

    for prog_name, marker, target, ids, nudge in STATES:
        if only and marker != only:
            continue
        # motion commands are swallowed at random on this machine (ESET hits
        # the virtual robot's motion thread; same-target same-code retries
        # succeed - proven by the ZZ matrix), so hammer each state until the
        # readback confirms arrival. P4's exact J2=-10.00 is limit-boundary
        # refused: attempts 3-4 fall back to the nudge target (G23P4N).
        arrived, rb, used = False, None, target
        for attempt in range(1, 5):
            if nudge and attempt >= 3 and used is target:
                used = nudge
                prog_name = prog_name + "N"
                print(f"[{marker}] falling back to nudge target {used}", flush=True)
            log: list[str] = []
            th = threading.Thread(target=fire_run, args=(prog_name, log), daemon=True)
            th.start()
            th.join(timeout=30)
            for ln in log:
                print("  ", ln, flush=True)
            t0 = time.time()
            while time.time() - t0 < 10:
                try:
                    rb = read_joints()
                except Exception:  # noqa: BLE001
                    rb = None
                if rb and all(abs(a - b) <= 0.005 for a, b in zip(rb, used)):
                    arrived = True
                    break
                time.sleep(1.0)
            print(f"[{marker}] attempt {attempt}: arrived={arrived} joints={rb} "
                  f"({time.time()-t0:.1f}s)", flush=True)
            if arrived:
                break

        for iid in ids:
            main_png = out / f"{iid}_rg_main.png"
            read_png = out / f"{iid}_rg_readout.png"
            comp_png = out / f"{iid}_rg.png"
            capture_window("ROBOGUIDE", main_png)
            try:
                rb_now = read_joints()
            except Exception:  # noqa: BLE001
                rb_now = rb
            make_readout_card(rb_now, marker, read_png)
            compose(main_png, read_png, comp_png)
            results[iid] = {"rg_shot": comp_png.name, "rg_j_deg": rb_now,
                            "marker": marker, "target": target, "used": used,
                            "arrived": arrived}
            print(f"  {iid} -> {comp_png.name} readback={rb_now}", flush=True)

    lines = []
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        it = json.loads(line)
        res = results.get(it["id"])
        if res:
            it["rg_shot"] = res["rg_shot"]
            it["rg_j_deg"] = res["rg_j_deg"]
            it["rg_state"] = res["marker"]
            tgt = res["target"]
            used = res.get("used", tgt)
            if res["rg_j_deg"] is None:
                it["verdict"] = "captured-no-readback"
            elif res["arrived"] and all(
                    abs(a - b) <= 0.001 for a, b in zip(res["rg_j_deg"], tgt)):
                it["verdict"] = "pass"
            elif res["arrived"] and all(
                    abs(a - b) <= 0.001 for a, b in zip(res["rg_j_deg"], used)):
                it["verdict"] = "pass-approx"  # nudged target (P4 limit boundary)
            else:
                it["verdict"] = "fail"
            it["note"] = (
                "RG-side collected 2026-11-25 via FRRobot COM (single-pose "
                "program per state, script-paced; KAREL DELAY dead in this VRC); "
                f"readback at capture = {res['rg_j_deg']}"
            )
        lines.append(json.dumps(it, ensure_ascii=False))
    manifest_path.write_text("\n".join(lines) + "\n", encoding="utf-8")

    ok = sum(1 for v in results.values() if v.get("arrived"))
    print(f"\nmanifest updated: {len(results)} captured, {ok} arrival-verified",
          flush=True)
    return 0 if (results and ok == len(results)) else 1


if __name__ == "__main__":
    sys.exit(main())
