#!/usr/bin/env python3
"""CGTP 风暴守卫：引导期间自动「优雅关闭」ROBOGUIDE 自带的网页 TP（iexplore）。

风暴机理（knowledge-map AV③）：CGTP 面板的 PMON_GET_PKT 轮询打在失效连接上
⇒ logfile `[cmt_net_new_hcon] Ignoring RPC 256` 刷屏 ⇒ 可拖垮 comet/httpd
⇒ services.txt 不落、引导楔死。处方=「重启前后都要清」孤儿面板。
本守卫用 **WM_CLOSE（等价点 X）** 清，不碰 taskkill（硬拒绝清单），无副作用窗口。

用法：python g13x_storm_guard.py [--seconds 600] [--interval 2]
判据：守卫日志出现 CLOSE 行 + logfile 刷屏停止（mtime 冻结）。
"""
import argparse
import ctypes
from ctypes import wintypes
import time

u = ctypes.windll.user32
WM_CLOSE = 0x0010
WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)


def iexplore_pids():
    """枚举 iexplore 进程 PID（Win32_Process，只读）。"""
    import subprocess
    out = subprocess.run(
        ["powershell", "-NoProfile", "-Command",
         "(Get-CimInstance Win32_Process -Filter \"Name='iexplore.exe'\").ProcessId"],
        capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=20).stdout
    pids = set()
    for line in out.split():
        if line.strip().isdigit():
            pids.add(int(line))
    return pids


def close_windows_of(pids):
    hits = []

    def cb(hwnd, _):
        pid = wintypes.DWORD()
        u.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if pid.value in pids:
            cls = ctypes.create_unicode_buffer(64)
            u.GetClassNameW(hwnd, cls, 64)
            if cls.value in ("IEFrame", "Internet Explorer_Hidden", "Alternate Owner"):
                r = u.PostMessageW(hwnd, WM_CLOSE, 0, 0)
                hits.append((hwnd, cls.value, bool(r)))
        return True

    u.EnumWindows(WNDENUMPROC(cb), 0)
    return hits


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--seconds", type=int, default=600)
    ap.add_argument("--interval", type=float, default=2.0)
    args = ap.parse_args()

    t0 = time.time()
    closed_total = 0
    while time.time() - t0 < args.seconds:
        pids = iexplore_pids()
        if pids:
            hits = close_windows_of(pids)
            if hits:
                closed_total += len(hits)
                print(f"[{time.time()-t0:6.0f}] CLOSE {hits}", flush=True)
        time.sleep(args.interval)
    print(f"guard done, closed_total={closed_total}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
