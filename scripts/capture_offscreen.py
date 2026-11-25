#!/usr/bin/env python3
"""Offscreen window capture via PrintWindow(PW_RENDERFULLCONTENT=2).

Why not capture_window.ps1: that one brings the target to the foreground and
copies the screen rect — it (a) steals focus from the user's desktop and
(b) silently captures whatever occluder is on top (a Feishu window once
landed in a "ROBOGUIDE" shot). PrintWindow renders the window's own pixels
regardless of occlusion and never touches the z-order.

Known limit (2026-11-25 measured): IE-hosted child panes (the classic
teach pendant inside the RG main window) render as a blank block; the 3D
OCX, tree and plain Win32/WinForms children render fine.

Usage:
  python -I scripts/capture_offscreen.py --title-like "ROBOGUIDE" --out shot.png
  python -I scripts/capture_offscreen.py --hwnd 2228288 --out shot.png
"""

import argparse
import ctypes
import sys
from ctypes import wintypes

user32 = ctypes.windll.user32
gdi32 = ctypes.windll.gdi32

WNDENUMPROC = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)


class BMI(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD), ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG), ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD), ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD), ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG), ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD), ("pad", wintypes.DWORD * 3),
    ]


def enable_dpi() -> None:
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)  # per-monitor v2-ish
    except Exception:
        user32.SetProcessDPIAware()


def find_window(title_like: str) -> int:
    found = []

    def cb(h, _):
        if user32.IsWindowVisible(h):
            n = user32.GetWindowTextLengthW(h)
            b = ctypes.create_unicode_buffer(n + 1)
            user32.GetWindowTextW(h, b, n + 1)
            if title_like and title_like in b.value:
                r = wintypes.RECT()
                user32.GetWindowRect(h, ctypes.byref(r))
                found.append((h, (r.right - r.left) * (r.bottom - r.top)))
        return True

    user32.EnumWindows(WNDENUMPROC(cb), 0)
    if not found:
        return 0
    return max(found, key=lambda t: t[1])[0]


def capture(hwnd: int, out: str) -> tuple[bool, str]:
    r = wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    w, h = r.right - r.left, r.bottom - r.top
    if w <= 0 or h <= 0:
        return False, f"bad rect {w}x{h}"
    hdc = user32.GetDC(0)
    mem = gdi32.CreateCompatibleDC(hdc)
    bmp = gdi32.CreateCompatibleBitmap(hdc, w, h)
    gdi32.SelectObject(mem, bmp)
    rc = user32.PrintWindow(hwnd, mem, 2)
    bmi = BMI()
    bmi.biSize = ctypes.sizeof(BMI)
    bmi.biWidth = w
    bmi.biHeight = -h
    bmi.biPlanes = 1
    bmi.biBitCount = 32
    buf = ctypes.create_string_buffer(w * h * 4)
    gdi32.GetDIBits(mem, bmp, 0, h, buf, ctypes.byref(bmi), 0)
    gdi32.DeleteObject(bmp)
    gdi32.DeleteDC(mem)
    user32.ReleaseDC(0, hdc)
    from PIL import Image
    im = Image.frombytes("RGB", (w, h), bytes(buf), "raw", "BGRX")
    im.save(out)
    return bool(rc), f"{w}x{h}"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--title-like", default="")
    ap.add_argument("--hwnd", type=int, default=0)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    enable_dpi()
    hwnd = a.hwnd or find_window(a.title_like)
    if not hwnd:
        print(f"capture: no visible window matching {a.title_like!r}")
        return 1
    ok, detail = capture(hwnd, a.out)
    print(f"capture: {a.out} {detail} hwnd={hwnd:#x} rc={int(ok)}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
