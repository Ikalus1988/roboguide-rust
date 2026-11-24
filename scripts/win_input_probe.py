# Windows input probe for rgx-gui acceptance (keyboard nav / CJK text / IME path).
# Drives a window by title substring with SendInput / IMM32; captures follow via
# scripts/capture_window.ps1. Usage:
#   python scripts/win_input_probe.py pageup|pagedown
#   python scripts/win_input_probe.py unicode "中文测试123"
#   python scripts/win_input_probe.py ime-compose "中文"
#   python scripts/win_input_probe.py ime-pinyin "zhongwen"
# Exit 0 = injected OK (visual verdict is the paired screenshot).

import ctypes
import ctypes.wintypes as wt
import sys
import time

user32 = ctypes.WinDLL("user32", use_last_error=True)
imm32 = ctypes.WinDLL("imm32", use_last_error=True)

INPUT_KEYBOARD = 1
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004
VK_NEXT = 0x22  # PageDown
VK_PRIOR = 0x21  # PageUp
WM_IME_STARTCOMPOSITION = 0x010D
WM_IME_ENDCOMPOSITION = 0x010E
WM_IME_COMPOSITION = 0x010F
SCS_SETSTR = 0x0008
CPS_COMPLETE = 0x0004
GCS_COMPSTR = 0x0008
GCS_RESULTSTR = 0x0800


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wt.WORD),
        ("wScan", wt.WORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


# union members must match Win32 INPUT size on x64 (union = 32 bytes via MOUSEINPUT)
class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wt.LONG),
        ("dy", wt.LONG),
        ("mouseData", wt.DWORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class HARDWAREINPUT(ctypes.Structure):
    _fields_ = [("uMsg", wt.DWORD), ("wLParam", wt.WORD), ("wHParam", wt.WORD)]


class INPUT(ctypes.Structure):
    class _U(ctypes.Union):
        _fields_ = [("ki", KEYBDINPUT), ("mi", MOUSEINPUT), ("hi", HARDWAREINPUT)]

    _anonymous_ = ("u",)
    _fields_ = [("type", wt.DWORD), ("u", _U)]


def find_window(title_like: str) -> int:
    found = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def cb(hwnd, _):
        if user32.IsWindowVisible(hwnd):
            buf = ctypes.create_unicode_buffer(512)
            user32.GetWindowTextW(hwnd, buf, 512)
            if title_like in buf.value:
                found.append(hwnd)
                return False
        return True

    user32.EnumWindows(cb, 0)
    if not found:
        sys.exit(f"no window matching {title_like!r}")
    return found[0]


def focus(hwnd: int) -> None:
    user32.ShowWindow(hwnd, 9)  # SW_RESTORE (in case minimized)
    if user32.GetForegroundWindow() != hwnd:
        # ALT keyup nudge: makes this thread eligible for SetForegroundWindow
        # under the Windows foreground-lock rule.
        send_vk(0x12)  # VK_MENU
        user32.SetForegroundWindow(hwnd)
    for _ in range(10):
        if user32.GetForegroundWindow() == hwnd:
            break
        time.sleep(0.2)
    ok = user32.GetForegroundWindow() == hwnd
    print(f"focus: foreground_ok={ok}")
    time.sleep(0.3)


def _send(inputs: list) -> None:
    arr = (INPUT * len(inputs))(*inputs)
    n = user32.SendInput(len(inputs), arr, ctypes.sizeof(INPUT))
    if n != len(inputs):
        err = ctypes.get_last_error()
        sys.exit(f"SendInput sent {n}/{len(inputs)} err={err}")


def send_vk(vk: int) -> None:
    for flags in (0, KEYEVENTF_KEYUP):
        inp = INPUT()
        inp.type = INPUT_KEYBOARD
        inp.ki = KEYBDINPUT(vk, 0, flags, 0, 0)
        _send([inp])


def send_unicode(text: str) -> None:
    for ch in text:
        pair = []
        for flags in (KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP):
            inp = INPUT()
            inp.type = INPUT_KEYBOARD
            inp.ki = KEYBDINPUT(0, ord(ch), flags, 0, 0)
            pair.append(inp)
        _send(pair)
        time.sleep(0.02)


def ime_compose(hwnd: int, text: str) -> None:
    """Drive the WM_IME_COMPOSITION path directly via IMM32 on the app's context."""
    himc = imm32.ImmGetContext(hwnd)
    if not himc:
        sys.exit("ImmGetContext failed (no IME context on window)")
    data = text.encode("utf-16-le")
    ok = imm32.ImmSetCompositionStringW(
        himc, SCS_SETSTR, data, len(data), None, 0
    )
    print(f"ImmSetCompositionStringW(SETSTR) -> {ok}")
    # complete the composition -> WM_IME_COMPOSITION(GCS_RESULTSTR)
    ok2 = imm32.ImmNotifyIME(himc, CPS_COMPLETE, 0)
    print(f"ImmNotifyIME(CPS_COMPLETE) -> {ok2}")
    imm32.ImmReleaseContext(hwnd, himc)


def ime_pinyin(_hwnd: int, syllables: str) -> None:
    """Type pinyin keystrokes so the active IME (e.g. Microsoft Pinyin) composes.
    ASCII letters must go as VK keys (KEYEVENTF_UNICODE does not reach winit)."""
    for ch in syllables:
        if "a" <= ch <= "z":
            send_vk(ord(ch.upper()))
        elif "A" <= ch <= "Z":
            send_vk(ord(ch))
        time.sleep(0.05)
    time.sleep(0.3)
    send_vk(0x20)  # space = commit first candidate
    time.sleep(0.2)


def post_chars(hwnd: int, text: str) -> None:
    """Post WM_CHAR directly (KEYEVENTF_UNICODE/VK_PACKET does not reach winit;
    WM_CHAR is also the message an IME commit ends up producing)."""
    for ch in text:
        user32.PostMessageW(hwnd, 0x0102, ord(ch), 0)  # WM_CHAR
        time.sleep(0.02)


def main() -> None:
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    cmd = sys.argv[1]
    hwnd = find_window("rgx workbench")
    focus(hwnd)
    if cmd in ("pageup", "pagedown"):
        send_vk(VK_PRIOR if cmd == "pageup" else VK_NEXT)
    elif cmd == "unicode":
        send_unicode(sys.argv[2])
    elif cmd == "postchar":
        post_chars(hwnd, sys.argv[2])
    elif cmd == "ime-compose":
        ime_compose(hwnd, sys.argv[2])
    elif cmd == "ime-pinyin":
        ime_pinyin(hwnd, sys.argv[2])
    else:
        sys.exit(f"unknown cmd {cmd}")
    time.sleep(0.4)
    print(f"{cmd}: injected into hwnd={hwnd}")


if __name__ == "__main__":
    main()
