#!/usr/bin/env python3
"""Open the teach pendant (示教器(T)) inside the RG main window via UIA menu
click — same proven route as roboguide-mcp/tools/tp_remote_ipendant.py but
targeting the in-window TP instead of the remote iPendant.

The classic TP renders as an MDI child of the RG main window (11-16 解剖定案),
so a single capture of the RG main window contains both the 3D view and the
TP POSITION display — exactly what G2.3 judging needs.

Usage:
  python -I scripts/rg_tp_open.py open    # click 机器人(R) -> 示教器(T)
  python -I scripts/rg_tp_open.py close   # click again (menu is a toggle)
"""

import sys
import time

from pywinauto import Application


def click_menu(item: str) -> bool:
    app = Application(backend="uia").connect(title_re=r"^ROBOGUIDE", timeout=20)
    for w in app.windows(title_re=r"^ROBOGUIDE"):
        if w.rectangle().width() < 600:
            continue
        for mb in w.descendants(control_type="MenuBar"):
            for c in mb.children():
                if (c.window_text() or "") != "机器人(R)":
                    continue
                c.select()
                time.sleep(1.2)
                for sub in c.children():
                    if (sub.window_text() or "") != item:
                        continue
                    sub.click_input()
                    print(f"clicked {item}")
                    return True
    print(f"menu item {item} not found")
    return False


def main() -> int:
    mode = sys.argv[1] if len(sys.argv) > 1 else "open"
    ok = click_menu("示教器(T)")
    time.sleep(4.0 if mode == "open" else 1.0)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
