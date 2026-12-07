"""G13X 抢答战役的「眼睛」：窗口文本变迁 + 定期截图 + 判据退出。

背景（handoff §十三补）：首开配置链的启动任务会 ntpal.c:1549 断言（网络 PAL 层），
任务活着时输入链有效、断言后一切输入落空 ⇒ 必须**看见问题就抢答**。
本脚本只负责「看」：每 2s 枚举 RGCore/frvirtual 窗口文本，变化即写日志；
每 20s 全屏截图一张（旧的滚掉）。退出条件（exit code）：
  0 = services.txt 出现（引导完成）
  3 = logfile 出现断言签名（任务已死，输入无效）
  4 = 超时（默认 900s）

日志：D:/roboguide-rust-data/kin_calib/g13x_watch.log
截图：D:/roboguide-rust-data/kin_calib/g13x_shots/shot_<ts>.png
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import ctypes
import ctypes.wintypes as wt
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

DATA = corpus("kin_calib")
LOG = DATA / "g13x_watch.log"
SHOTS = DATA / "g13x_shots"
ROBOT = Path(r"D:\Documents\My Workcells\G13X\Robot_1")
LOGFILE = ROBOT / "logfile.txt"
SERVICES = ROBOT / "services.txt"
TIMEOUT = 900.0

u = ctypes.windll.user32


def wtext(hwnd):
    n = u.GetWindowTextLengthW(hwnd)
    b = ctypes.create_unicode_buffer(n + 2)
    u.GetWindowTextW(hwnd, b, n + 1)
    return b.value


def snapshot():
    rows = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, _):
        pid = wt.DWORD()
        u.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if u.IsWindowVisible(hwnd):
            b = ctypes.create_unicode_buffer(128)
            u.GetClassNameW(hwnd, b, 128)
            t = wtext(hwnd)
            if t:
                rows.append(f"{pid.value}|{b.value[:28]}|{t[:120]}")
        return True

    u.EnumWindows(cb, 0)
    return rows


LOG_BASE = 0  # main() 启动时记下 logfile 当前大小：断言签名只认「本次启动后新增」


def logfile_assert():
    try:
        data = LOGFILE.read_bytes()
        new = data[LOG_BASE:].decode("gbk", errors="replace") if len(data) > LOG_BASE else ""
        return "Task asserted" in new or "ntpal.c" in new
    except Exception:
        return False


def shot():
    SHOTS.mkdir(parents=True, exist_ok=True)
    out = SHOTS / f"shot_{time.strftime('%H%M%S')}.png"
    ps = (
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
        "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen;"
        "$bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height;"
        "$g=[System.Drawing.Graphics]::FromImage($bmp);"
        "$g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size);$g.Dispose();"
        f"$bmp.Save('{out}',[System.Drawing.Imaging.ImageFormat]::Png);$bmp.Dispose()"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, timeout=30)
    # 只留最近 12 张
    shots = sorted(SHOTS.glob("shot_*.png"))
    for old in shots[:-12]:
        old.unlink(missing_ok=True)
    return out


def main():
    global LOG_BASE
    SHOTS.mkdir(parents=True, exist_ok=True)
    try:
        LOG_BASE = LOGFILE.stat().st_size
    except Exception:
        LOG_BASE = 0
    t0 = time.time()
    seen = set()
    last_shot = 0.0
    with open(LOG, "a", encoding="utf-8") as fh:
        fh.write(f"\n==== watch start {time.strftime('%H:%M:%S')} ====\n")
        while time.time() - t0 < TIMEOUT:
            for row in snapshot():
                if row not in seen:
                    seen.add(row)
                    fh.write(f"+{time.time()-t0:7.1f}s {row}\n")
                    fh.flush()
            if SERVICES.exists():
                fh.write(f"[{time.time()-t0:.1f}] services.txt 出现 ⇒ 引导完成\n")
                return 0
            if logfile_assert():
                fh.write(f"[{time.time()-t0:.1f}] logfile 断言签名 ⇒ 任务已死\n")
                return 3
            if time.time() - last_shot > 20:
                last_shot = time.time()
                p = shot()
                fh.write(f"[{time.time()-t0:.1f}] shot {p.name}\n")
                fh.flush()
            time.sleep(2)
        fh.write("[timeout]\n")
        return 4


if __name__ == "__main__":
    sys.exit(main())
