"""One-shot: clean controller processes, launch G13X (clean clone), wait for boot.

G13X = G13W 的干净克隆（roboguide-mcp clone_workcell.py 产；残集/RobotInit 已排除）。
与 boot_g13w.py 同配方，只换工位名。Boot 判据 = services.txt mtime 严格新于基线
（never !=；`!=` 是 2026-11-14 三连假阳性）。Exit 0 仅当引导确认，供调用方 && 串接。

⚠ 首开配置链（FSSB/轴号/枪组 EXIT）**人工点**（owner 拍板 11-29 走人工 GUI 10 秒）：
   弹窗出来时人手答完，任务活着输入链才有效；任务断言后一切输入落空（handoff §十三补）。
"""
import sys
import time
from pathlib import Path

sys.path.insert(0, r"D:\roboguide-mcp")
import rg_core as rg  # noqa: E402

name = "G13X"
wc = rg.find_workcell(name)
print("frw       =", wc.frw, flush=True)
print("robot_dir =", wc.robot_dir, flush=True)
# 新克隆还没有 services.txt（首次引导才生成）⇒ services 可能是 None，别硬打。
print("web       =", wc.services.web if wc.services else "(none yet - first boot)", flush=True)
svc = Path(wc.robot_dir) / "services.txt"
base = svc.stat().st_mtime if svc.exists() else 0.0
print("services baseline =", base, flush=True)

print("killed =", rg.kill_controllers(), flush=True)
time.sleep(2)
pid = rg.launch_workcell(wc.frw, clean=False)
print("launched pid =", pid, flush=True)

t0 = time.time()
# 判据窗 ≥600s（issue-5419：本机引导 5-7 分钟，<600s 判死全是假阴性）。
ok = rg.wait_boot(Path(wc.robot_dir), since=base, timeout=720)
print("boot =", ok, "elapsed =", round(time.time() - t0, 1), flush=True)
sys.exit(0 if ok else 1)
