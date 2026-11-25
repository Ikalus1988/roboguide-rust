"""One-shot: clean controller processes, launch G13W, wait for boot.

Boot verdict = services.txt mtime strictly newer than baseline (never !=;
`!=` was a three-times false positive on 2026-11-14). Exit 0 only when boot
is confirmed, so the caller can chain the KCL burst with &&.
"""
import sys
import time
from pathlib import Path

sys.path.insert(0, r"D:\roboguide-mcp")
import rg_core as rg  # noqa: E402

name = "G13W"
wc = rg.find_workcell(name)
print("frw       =", wc.frw, flush=True)
print("robot_dir =", wc.robot_dir, flush=True)
print("web       =", wc.services.web, flush=True)
svc = Path(wc.robot_dir) / "services.txt"
base = svc.stat().st_mtime if svc.exists() else 0.0
print("services baseline =", base, flush=True)

print("killed =", rg.kill_controllers(), flush=True)
time.sleep(2)
pid = rg.launch_workcell(wc.frw, clean=False)
print("launched pid =", pid, flush=True)

t0 = time.time()
ok = rg.wait_boot(Path(wc.robot_dir), since=base, timeout=480)
print("boot =", ok, "elapsed =", round(time.time() - t0, 1), flush=True)
sys.exit(0 if ok else 1)
