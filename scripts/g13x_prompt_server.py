#!/usr/bin/env python3
"""Prompt-server：见光标→截图→等指令文件→发答案，循环。

指令文件 D:/roboguide-rust-data/kin_calib/answer_cmd.txt，行格式：
    <按键序列>          # 例如 "2\\r" 或 "3\\r" 或 "37\\r"（字面发送，\\r=回车）
    skip                # 不发，继续等
    quit                # 退出

截图：D:/roboguide-rust-data/kin_calib/g13x_shots/prompt_<时间>.png
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import ctypes, ctypes.wintypes
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

DATA = corpus("kin_calib")
CMD = DATA / "answer_cmd.txt"
SHOTS = DATA / "g13x_shots"
WM_KEYDOWN, WM_KEYUP, WM_CHAR = 0x0100, 0x0101, 0x0102
u = ctypes.windll.user32
u.SetProcessDPIAware()

X0, X1, Y0, Y1 = 1030, 1490, 300, 590
STEP = 12


def find_coldboot():
    found = []

    @ctypes.WINFUNCTYPE(ctypes.wintypes.BOOL, ctypes.wintypes.HWND, ctypes.wintypes.LPARAM)
    def cb(h, _):
        t = ctypes.create_unicode_buffer(128)
        u.GetWindowTextW(h, t, 128)
        if "正在开始" in t.value and u.IsWindowVisible(h):
            found.append(h)
        return True

    u.EnumWindows(cb, 0)
    return found[0] if found else 0


def cursor_pos():
    getpx = ctypes.windll.gdi32.GetPixel
    dc = u.GetDC(0)
    try:
        hits = []
        for y in range(Y0, Y1, STEP):
            for x in range(X0, X1, STEP):
                c = getpx(dc, x, y)
                if c not in (0, 0xFFFFFFFF):
                    r, g, b = c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF
                    if b > 200 and r < 100 and g < 100:
                        hits.append((x, y))
        return hits[0] if hits else None
    finally:
        u.ReleaseDC(0, dc)


def shot(tag):
    out = SHOTS / f"prompt_{tag}.png"
    ps = (
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;"
        "$b=[System.Windows.Forms.SystemInformation]::VirtualScreen;"
        "$bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height;"
        "$g=[System.Drawing.Graphics]::FromImage($bmp);"
        "$g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size);$g.Dispose();"
        f"$bmp.Save('{out}',[System.Drawing.Imaging.ImageFormat]::Png);$bmp.Dispose()"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, timeout=30)
    return out


def send_seq(hwnd, seq):
    for ch in seq.replace("\\r", "\r"):
        if ch == "\r":
            u.PostMessageW(hwnd, WM_KEYDOWN, 0x0D, 0)
            u.PostMessageW(hwnd, WM_CHAR, 0x0D, 0)
            u.PostMessageW(hwnd, WM_KEYUP, 0x0D, 0)
        elif ch.isdigit():
            vk = 0x30 + ord(ch)
            u.PostMessageW(hwnd, WM_KEYDOWN, vk, 0)
            u.PostMessageW(hwnd, WM_CHAR, ord(ch), 0)
            u.PostMessageW(hwnd, WM_KEYUP, vk, 0)
        time.sleep(0.12)


def main():
    if CMD.exists():
        CMD.unlink()
    hwnd = 0
    answered = 0
    t0 = time.time()
    print(f"[{time.time()-t0:.0f}] prompt-server start", flush=True)
    while time.time() - t0 < 1800:
        if not hwnd:
            hwnd = find_coldboot()
        cur = cursor_pos() if hwnd else None
        if cur:
            tag = f"{int(time.time()-t0):04d}_{answered}"
            p = shot(tag)
            print(f"[{time.time()-t0:.0f}] prompt@{cur} shot={p.name} — 等指令 {CMD}", flush=True)
            # 等指令
            while not CMD.exists():
                time.sleep(1.0)
            raw = CMD.read_text(encoding="utf-8").strip()
            CMD.unlink()
            if raw == "quit":
                print("quit", flush=True)
                return 0
            if raw == "skip":
                print("skipped", flush=True)
                time.sleep(3)
                continue
            send_seq(hwnd, raw)
            answered += 1
            print(f"[{time.time()-t0:.0f}] sent {raw!r} (#{answered})", flush=True)
            time.sleep(1.5)
        else:
            time.sleep(1.5)
    print("server timeout", flush=True)
    return 4


if __name__ == "__main__":
    sys.exit(main())
