"""Dense timing probe: settle DELAY semantics and COM readback freshness.

One run, screenshots + joint/cartesian readback (with explicit Refresh) at
dense intervals; the screenshot pixel timeline is the ground truth for motion,
the two readback channels cross-check each other.

Usage:  python build/g23_dense_probe.py
"""
import subprocess
import sys
import threading
import time
from pathlib import Path

RGXDIR = Path(r"D:\roboguide-rust")
OUT = RGXDIR / "build" / "dense"
OUT.mkdir(exist_ok=True)

import win32com.client  # noqa: E402


def invoke_method(obj, name, *args):
    import pythoncom
    ti = obj._oleobj_.GetTypeInfo()
    for i in range(ti.GetTypeAttr().cFuncs):
        fd = ti.GetFuncDesc(i)
        names = ti.GetNames(fd.memid)
        if names and names[0] == name:
            return obj._oleobj_.Invoke(fd.memid, 0, pythoncom.DISPATCH_METHOD, *args)
    raise AttributeError(f"{name} not in typeinfo")


def main() -> int:
    r = win32com.client.Dispatch("FRRobot.FRCRobot")
    r.ConnectEx("localhost", False, 5, 2.0)
    print("connected:", bool(r.IsConnected), flush=True)

    def read(mode):
        g = r.CurPosition.Group(1, 0)
        try:
            g.Refresh()
        except Exception:  # noqa: BLE001
            pass
        if mode == "joint":
            f = g.Formats(9)
            return [round(float(f.Item(i)), 4) for i in range(1, 7)]
        f = g.Formats(2)
        return [round(float(getattr(f, n)), 2) for n in ("X", "Y", "Z", "W", "P", "R")]

    print("t-pre  joint =", read("joint"), flush=True)
    print("t-pre  cart  =", read("cart"), flush=True)

    def fire():
        import pythoncom
        pythoncom.CoInitialize()
        try:
            r2 = win32com.client.Dispatch("FRRobot.FRCRobot")
            r2.ConnectEx("localhost", False, 5, 2.0)
            for cmd in ("ABORT G23SEQ", "COPY UD1:g23seq.pc MD: OVERWRITE",
                        "SET VAR $RMT_MASTER=1"):
                try:
                    r2.KCL(cmd, 3.0)
                except Exception:  # noqa: BLE001
                    pass
            invoke_method(r2.Programs.Item("G23SEQ"), "Run", -1, 1, 0)
            print("Run fired", flush=True)
        except Exception as e:  # noqa: BLE001
            print("fire FAIL:", type(e).__name__, str(e)[:150], flush=True)
        finally:
            pythoncom.CoUninitialize()

    th = threading.Thread(target=fire, daemon=True)
    th.start()
    time.sleep(1.5)
    t0 = time.time()
    marks = [2, 4, 7, 10, 14, 19, 25, 32, 40, 50, 62, 75, 90, 110, 135, 165, 200, 240]
    for m in marks:
        wait = t0 + m - time.time()
        if wait > 0:
            time.sleep(wait)
        tag = f"{m:03d}s"
        p = subprocess.run(
            [sys.executable, "-I", str(RGXDIR / "scripts" / "capture_offscreen.py"),
             "--title-like", "ROBOGUIDE", "--out", str(OUT / f"dense_{tag}.png")],
            capture_output=True, text=True, timeout=30,
        )
        ok = p.returncode == 0
        try:
            j = read("joint")
        except Exception as e:  # noqa: BLE001
            j = f"ERR {type(e).__name__}"
        try:
            c = read("cart")
        except Exception as e:  # noqa: BLE001
            c = f"ERR {type(e).__name__}"
        print(f"[{tag}] shot={'ok' if ok else 'FAIL'} joint={j} cart={c}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
