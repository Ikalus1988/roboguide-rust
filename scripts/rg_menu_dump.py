#!/usr/bin/env python3
"""Dump the ROBOGUIDE main window's menu tree via UIA (pywinauto).

Faster and safer than clicking around: lists every top-level menu and its
items as text, so we can find a "Position / POSN / 位置" readout entry
without guessing coordinates. Menu items travel through a UTF-8 file
because the Windows console codepage here is GBK.

Usage:
  python -I scripts/rg_menu_dump.py            # dump full tree
  python -I scripts/rg_menu_dump.py click <x>  # click menu item by exact text
"""

import sys
import time

from pywinauto import Application

try:
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
except Exception:  # noqa: BLE001
    pass


def get_main():
    app = Application(backend="uia").connect(title_re=r"^ROBOGUIDE", timeout=20)
    for w in app.windows(title_re=r"^ROBOGUIDE"):
        if w.rectangle().width() > 600:
            return w
    raise SystemExit("RG main window not found")


def main() -> int:
    w = get_main()
    bars = w.descendants(control_type="MenuBar")
    out = []
    for mb in bars:
        for c in mb.children():
            name = c.window_text() or ""
            out.append(f"== {name}")
            try:
                c.select()
                time.sleep(0.6)
                for sub in c.children():
                    out.append(f"   - {sub.window_text()!r}")
                # close the dropdown
                w.set_focus()
                time.sleep(0.2)
            except Exception as e:  # noqa: BLE001
                out.append(f"   ! {e}")
    txt = "\n".join(out)
    open(r"D:/roboguide-rust-data/g23/_menu_tree.txt", "w", encoding="utf-8").write(txt)
    print(txt[:3000])
    return 0


if __name__ == "__main__":
    sys.exit(main())
