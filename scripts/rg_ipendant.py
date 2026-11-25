#!/usr/bin/env python3
"""Bring the Remote iPendant (IEFrame) to the foreground and place it in a
clear screen region so window captures are not occluded by the RG main window.

Why: capture_window.ps1 uses CopyFromScreen of the window rect; if another
window covers that rect, the capture shows the occluder instead. This script
uses win32 MoveWindow + SetForegroundWindow to give the pendant its own strip.

Usage:
  python -I scripts/rg_ipendant.py place   # move/resize to left strip + focus
  python -I scripts/rg_ipendant.py show    # focus only
  python -I scripts/rg_ipendant.py info    # print hwnd/rect
"""

import ctypes
import sys

from pywinauto import Desktop

user32 = ctypes.WinDLL("user32", use_last_error=True)


def find_pendant():
    for w in Desktop(backend="uia").windows():
        try:
            if w.element_info.class_name == "IEFrame" and "iPendant" in (w.window_text() or ""):
                return int(w.element_info.handle)
        except Exception:  # noqa: BLE001
            continue
    return 0


def rect_of(hwnd: int) -> tuple[int, int, int, int]:
    r = ctypes.wintypes.RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(r))
    return r.left, r.top, r.right - r.left, r.bottom - r.top


def main() -> int:
    import ctypes.wintypes  # noqa: F401  (used by rect_of)

    hwnd = find_pendant()
    if not hwnd:
        print("no Remote iPendant IEFrame found")
        return 1
    print(f"pendant hwnd={hwnd} rect={rect_of(hwnd)}")
    mode = sys.argv[1] if len(sys.argv) > 1 else "info"
    if mode == "info":
        return 0
    if mode == "place":
        user32.MoveWindow(hwnd, 0, 0, 860, 1300, True)
        user32.ShowWindow(hwnd, 9)  # SW_RESTORE
        user32.SetForegroundWindow(hwnd)
        import time
        time.sleep(0.6)
        print(f"placed rect={rect_of(hwnd)}")
    elif mode == "show":
        user32.ShowWindow(hwnd, 9)
        user32.SetForegroundWindow(hwnd)
        print("focused")
    return 0


if __name__ == "__main__":
    sys.exit(main())
