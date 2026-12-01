#!/usr/bin/env python3
"""g13x_answer v3：像素签名判题 + 自动对答（无人肉，秒级）。

签名库 prompt_sigs.json（4 题型 × 56×24 网格，来自已知答案截图）：
    FLANGE -> '2\\r'   （$PSSAVE_GRP[1].$FLANGE=2 = Insulated，真机证据）
    FSSB   -> '3\\r'   （G13W 实证链）
    AXIS   -> '37\\r'  （G13W 实证链）
    GUN    -> '4\\r'   （EXIT，G13W 实证链）
判题 = 文字区（x1030-1490, y355-485）二值网格 vs 库的 Hamming 最近邻，
阈值 15（实测类间最小 37）。超阈值不发（截图留证），防乱答。
"""
import ctypes
import ctypes.wintypes
import json
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

DATA = Path(r"D:\roboguide-rust-data\kin_calib")
SIGS = json.load(open(DATA / "prompt_sigs.json", encoding="utf-8"))
SHOTS = DATA / "g13x_shots"
LOGFILE = Path(r"D:\Documents\My Workcells\G13X\Robot_1\logfile.txt")
SERVICES = LOGFILE.parent / "services.txt"
ANSWERS = {"FLANGE": "2\r", "FSSB": "3\r", "AXIS": "37\r", "AXIS2": "37\r", "GUN": "4\r",
           # 「No axes in group / EQ1 equip_type NOT changed to SERVOGUN / Press ENTER to Continue」
           # ——GUN 答 EXIT 后的信息屏，只需回车（2026-12-01 首见，曾把引导卡到超时）。
           "PRESS_ENTER": "\r"}
THRESH = 15

WM_KEYDOWN, WM_KEYUP, WM_CHAR = 0x0100, 0x0101, 0x0102
u = ctypes.windll.user32
u.SetProcessDPIAware()
gdi = ctypes.windll.gdi32

X0, X1, Y0, Y1 = 1030, 1490, 355, 485
GX, GY = 56, 24
CUR_X0, CUR_X1, CUR_Y0, CUR_Y1 = 1030, 1490, 300, 590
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
    h = found[0] if found else 0
    if h:
        # 提到顶层但不抢焦点（SWP_NOACTIVATE）——GetPixel 才看得见光标，
        # 否则最大化的终端盖住 TP 窗，像素探测全瞎（2026-11-29 实测）。
        HWND_TOP = 0
        SWP_NOSIZE, SWP_NOMOVE, SWP_NOACTIVATE = 0x0001, 0x0002, 0x0010
        u.SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE)
    return h


def cursor_pos():
    dc = u.GetDC(0)
    try:
        for y in range(CUR_Y0, CUR_Y1, STEP):
            for x in range(CUR_X0, CUR_X1, STEP):
                c = gdi.GetPixel(dc, x, y)
                if c not in (0, 0xFFFFFFFF):
                    r, g, b = c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF
                    if b > 200 and r < 100 and g < 100:
                        return (x, y)
        return None
    finally:
        u.ReleaseDC(0, dc)


def region_sig():
    dc = u.GetDC(0)
    pts = []
    try:
        for gy in range(GY):
            for gx in range(GX):
                x = X0 + int(gx * (X1 - X0) / (GX - 1))
                y = Y0 + int(gy * (Y1 - Y0) / (GY - 1))
                c = gdi.GetPixel(dc, x, y)
                lum = 0.299 * (c & 0xFF) + 0.587 * ((c >> 8) & 0xFF) + 0.114 * ((c >> 16) & 0xFF)
                pts.append(1 if lum < 120 else 0)
        return pts
    finally:
        u.ReleaseDC(0, dc)


def classify():
    sig = region_sig()
    best, bestd = None, 10 ** 9
    for name, ref in SIGS.items():
        d = sum(a != b for a, b in zip(sig, ref))
        if d < bestd:
            best, bestd = name, d
    return (best, bestd) if bestd <= THRESH else (None, bestd)


def send_seq(hwnd, seq):
    for ch in seq:
        if ch == "\r":
            u.PostMessageW(hwnd, WM_KEYDOWN, 0x0D, 0)
            u.PostMessageW(hwnd, WM_CHAR, 0x0D, 0)
            u.PostMessageW(hwnd, WM_KEYUP, 0x0D, 0)
        else:
            vk = 0x30 + ord(ch) if ch.isdigit() else ord(ch)
            u.PostMessageW(hwnd, WM_KEYDOWN, vk, 0)
            u.PostMessageW(hwnd, WM_CHAR, ord(ch), 0)
            u.PostMessageW(hwnd, WM_KEYUP, vk, 0)
        time.sleep(0.12)


def shot(tag):
    out = SHOTS / f"v3_{tag}.png"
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


def main():
    try:
        log_base = LOGFILE.stat().st_size
    except Exception:
        log_base = 0
    # services.txt 完成判据必须带 mtime 基线：旧引导残留的 services.txt 会让
    # 「存在即完成」秒退（answered=0 假阳性，2026-11-30 实录）。
    try:
        svc_base = SERVICES.stat().st_mtime
    except Exception:
        svc_base = 0.0
    hwnd = 0
    answered = 0
    t0 = time.time()
    print(f"[{time.time()-t0:.0f}] answer3 start", flush=True)
    while time.time() - t0 < 1800:
        if not hwnd:
            hwnd = find_coldboot()
        cur = cursor_pos() if hwnd else None
        if cur:
            kind, dist = classify()
            if kind:
                send_seq(hwnd, ANSWERS[kind])
                answered += 1
                print(f"[{time.time()-t0:.0f}] {kind}(d={dist}) -> {ANSWERS[kind]!r} #{answered}", flush=True)
                time.sleep(1.5)
                continue
            else:
                p = shot(f"{int(time.time()-t0):04d}_unk_d{dist}")
                print(f"[{time.time()-t0:.0f}] UNKNOWN prompt@{cur} d={dist} shot={p.name}", flush=True)
                time.sleep(4)
                continue
        # 无光标：看是否完成/断言
        try:
            new = LOGFILE.read_bytes()[log_base:].decode("gbk", errors="replace")
            if "Task asserted" in new and answered >= 1:
                print(f"[{time.time()-t0:.0f}] 断言（answered={answered}）", flush=True)
                log_base = LOGFILE.stat().st_size
        except Exception:
            pass
        if SERVICES.exists() and SERVICES.stat().st_mtime > svc_base:
            print(f"[{time.time()-t0:.0f}] services.txt ⇒ 完成（answered={answered}）", flush=True)
            return 0
        time.sleep(2)
    print("timeout", flush=True)
    return 4


if __name__ == "__main__":
    sys.exit(main())
