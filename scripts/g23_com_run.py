"""G2.3 RG-side capture v4: FRRobot COM, dynamic dispatch, threaded Run.

v3 findings: gencache early-bound wrappers hide IProgram.Run and the
ICurGroupPosition value accessors (AttributeError 'no attribute Run' although
the type library lists it). Dynamic Dispatch resolves any IDispatch name at
call time - use it. IProgram.Run(StepType, LineNum, Direction) is the program
execution entry; Run may block until completion, so it goes in a thread while
the main thread runs the 30/95/160/225 capture schedule.

KCL COPY already proved itself (G23SEQ registered in Programs.Count=33).
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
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

STOPS = [
    ("P2", 30.0, [40.0, 15.0, 0.0, 0.0, -90.0, 0.0], ["G23-01", "G23-03", "G23-04"]),
    ("P3", 95.0, [40.0, 14.99, 0.0, 0.0, -90.0, 0.0], ["G23-02"]),
    ("P4", 160.0, [50.0, -10.0, 10.0, 0.0, -90.0, 0.0], ["G23-05", "G23-06", "G23-07", "G23-08"]),
    ("P5", 225.0, [0.0, 0.0, 0.0, 0.0, -90.0, 0.0], ["G23-09", "G23-10"]),
]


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


def invoke_method(obj, name, *args):
    """Call a vtable-only dispatch method by memid.

    makepy never generates IProgram.Run and GetIDsOfNames('Run') returns
    DISP_E_UNKNOWNNAME even though the type library lists Run - it is only
    reachable by its memid via IDispatch.Invoke.
    """
    import pythoncom
    ti = obj._oleobj_.GetTypeInfo()
    for i in range(ti.GetTypeAttr().cFuncs):
        fd = ti.GetFuncDesc(i)
        names = ti.GetNames(fd.memid)
        if names and names[0] == name:
            # pythoncom PyIDispatch.Invoke signature is (dispid, lcid,
            # wFlags, *args) - no IID slot (passing one lands a PyIID in the
            # lcid position: 'PyIID' object cannot be interpreted as integer)
            return obj._oleobj_.Invoke(
                fd.memid, 0, pythoncom.DISPATCH_METHOD, *args)
    raise AttributeError(f"{name} not in typeinfo")


def crack_readback(r):
    """() -> [j1..j6] via CurPosition.Group(1,0).Formats(frJoint=9).Item(1..6).

    IJoint is an indexed value container (Item(JointNum) / SetItem / iteration),
    NOT an object with .Joint1/.X properties - that misread cost three probes.
    """
    try:
        g = r.CurPosition.Group(1, 0)  # frJointDisplayType
    except Exception as e:  # noqa: BLE001
        print("Group(1,0) fail:", e, flush=True)
        return lambda: None
    getters = (
        lambda f, i: f.Item(i),
        lambda f, i: f(i),
    )
    for fmt in (9, 0, 1):
        try:
            f = g.Formats(fmt)
        except Exception:  # noqa: BLE001
            continue
        for getter in getters:
            try:
                vals = [float(getter(f, i)) for i in range(1, 7)]
            except Exception:  # noqa: BLE001
                continue
            if any(abs(v) > 360 for v in vals):
                continue  # cartesian mm leaked in; keep looking for joints
            print(f"readback shape: Formats({fmt}).Item(1..6) =", vals, flush=True)

            def read(fmt=fmt, getter=getter):
                gg = r.CurPosition.Group(1, 0)
                ff = gg.Formats(fmt)
                return [float(getter(ff, i)) for i in range(1, 7)]
            return read
    print("readback UNRESOLVED", flush=True)
    return lambda: None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", default=str(corpus("g23/manifest.jsonl")))
    ap.add_argument("--out", default=str(corpus("g23")))
    ap.add_argument("--main-title", default="ROBOGUIDE")
    ap.add_argument("--skip-run", action="store_true")
    args = ap.parse_args()

    out = Path(args.out)
    manifest_path = Path(args.manifest)

    r = rgx_com.connect()
    print("connected:", bool(r.IsConnected), flush=True)
    read_joints = crack_readback(r)
    j0 = read_joints()
    print("pre-run joints =", j0, flush=True)

    t_run = None
    if not args.skip_run:
        def fire():
            global t_run
            import pythoncom
            pythoncom.CoInitialize()  # COM apartment init per thread
            try:
                # the main thread's Dispatch object is apartment-bound and
                # unusable here (RPC_E_DISCONNECTED) - this thread builds its own
                r2 = rgx_com.connect()
                # each KCL is independent: KCL errors raise as com_error
                # ("Task is not found" from ABORT is NORMAL when nothing runs)
                for cmd in ("ABORT G23SEQ",
                            "DELETE MD:g23seq.pc",
                            "COPY UD1:g23seq.pc MD: OVERWRITE",
                            "SET VAR $RMT_MASTER=1"):
                    try:
                        r2.KCL(cmd, 3.0)
                        print(f"  KCL {cmd!r} ok", flush=True)
                    except Exception as e:  # noqa: BLE001
                        print(f"  KCL {cmd!r} note: {str(e)[:90]}", flush=True)
                prog = r2.Programs.Item("G23SEQ")
                t_run = time.time()
                try:
                    # frStepNone=-1 (continuous), line 1, frExecuteFwd=0.
                    # Run(0,0,0) is frStepStatement - executes ONE statement
                    # and pauses (that is why nothing moved before).
                    # Run is vtable-only: memid Invoke, never prog.Run(...).
                    ret = invoke_method(prog, "Run", -1, 1, 0)
                except Exception as e:  # noqa: BLE001
                    print("Run(-1,1,0) fail:", str(e)[:120], "trying (-1,0,0)", flush=True)
                    t_run = time.time()
                    ret = invoke_method(prog, "Run", -1, 0, 0)
                print("Run returned:", ret, "at", time.strftime("%H:%M:%S"), flush=True)
            except Exception as e:  # noqa: BLE001
                print("Run FAIL:", type(e).__name__, str(e)[:200], flush=True)
            finally:
                pythoncom.CoUninitialize()

        th = threading.Thread(target=fire, daemon=True)
        th.start()
        time.sleep(5.0)
        print("t+5s joints =", read_joints(), flush=True)

    if t_run is None:
        t_run = time.time()

    results: dict[str, dict] = {}

    def capture_at(marker: str, ids: list[str]) -> None:
        for iid in ids:
            if iid in results:
                continue
            main_png = out / f"{iid}_rg_main.png"
            read_png = out / f"{iid}_rg_readout.png"
            comp_png = out / f"{iid}_rg.png"
            capture_window(args.main_title, main_png)
            try:
                rb = read_joints()
            except Exception:  # noqa: BLE001
                rb = None
            make_readout_card(rb, marker, read_png)
            compose(main_png, read_png, comp_png)
            results[iid] = {"rg_shot": comp_png.name, "rg_j_deg": rb, "marker": marker}
            print(f"  {iid} -> {comp_png.name} readback={rb}", flush=True)

    for marker, at, target, ids in STOPS:
        wait = t_run + at - time.time()
        if wait > 0:
            time.sleep(wait)
        print(f"[{time.time()-t_run:6.1f}s] capturing {marker}", flush=True)
        capture_at(marker, ids)

    lines = []
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        it = json.loads(line)
        res = results.get(it["id"])
        if res:
            it["rg_shot"] = res["rg_shot"]
            it["rg_j_deg"] = res["rg_j_deg"]
            it["rg_state"] = res["marker"]
            tgt = next(t for _, _, t, ids in STOPS if it["id"] in ids)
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
    print(f"\nmanifest updated: {len(results)} captured", flush=True)
    return 0 if len(results) == 10 else 1


if __name__ == "__main__":
    sys.exit(main())
