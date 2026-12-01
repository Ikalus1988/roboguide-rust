#!/usr/bin/env python3
"""G13X：TP `FCTN → 1 START (COLD)` 盲打（受控启动的退出=冷启动进常规模式）。

背景：from-backup/向导重建的虚拟机器人配置链走完后停在 CONTROLLED START
（每屏 `CTRL START` 列，无 SYSTEM 菜单，笛卡尔报「Robot not calibrated」），
唯一疗法=TP FCTN 菜单第 1 项 START (COLD)（handoff-2026-11-30 §一.1）。

键位口径（handoff-2026-11-30 §一.2，**逻辑坐标**=BM_CLICK 目标，勿与截图物理像素混用）：
    FCTN = 919,456   数字 1 = 709,643
用法：
    python g13x_startcold.py            # 找 TP 窗并盲打
    python g13x_startcold.py --dry      # 只截图不点击
判据：点击后 TP 屏头部 `CTRL START` 列消失 / 30s 后 COM 笛卡尔直读成功（调用方验）。
"""
import argparse
import subprocess
import sys
import time
from pathlib import Path

import ctypes
from ctypes import wintypes

u = ctypes.windll.user32
u.SetProcessDPIAware()

TP_TITLE = "正在开始 Robot Controller1:冷启动"
BTN_CLICK = 0x00F5  # BM_CLICK
FCTN_XY = (919, 456)
DIGIT1_XY = (709, 643)
SHOTS = Path(r"D:\roboguide-rust-data\kin_calib\g13x_shots")
CAPTURE = Path(r"D:\roboguide-rust\scripts\capture_offscreen.py")


def find_tp():
    return u.FindWindowW(None, TP_TITLE)


def child_button_at(hwnd, x, y):
    """枚举子窗，返回覆盖 (x,y)（屏幕逻辑坐标）的子窗句柄。"""
    result = []
    WNDENUMPROC = ctypes.WINFUNCTYPE(ctypes.c_bool, wintypes.HWND, wintypes.LPARAM)

    def cb(child, _):
        r = wintypes.RECT()
        if u.GetWindowRect(child, ctypes.byref(r)):
            if r.left <= x <= r.right and r.top <= y <= r.bottom:
                result.append(child)
        return True

    u.EnumChildWindows(hwnd, WNDENUMPROC(cb), 0)
    return result[-1] if result else 0  # 最上层命中的子窗


def click_child(hwnd, xy, tag, dry):
    btn = child_button_at(hwnd, *xy)
    print(f"[{tag}] target=({xy[0]},{xy[1]}) child={btn}", flush=True)
    if dry or not btn:
        return bool(btn)
    r = u.SendMessageW(btn, BTN_CLICK, 0, 0)
    print(f"[{tag}] BM_CLICK -> {r}", flush=True)
    return True


def shot(hwnd, tag):
    out = SHOTS / f"startcold_{tag}.png"
    subprocess.run([sys.executable, str(CAPTURE), "--hwnd", str(hwnd),
                    "--out", str(out)], capture_output=True, timeout=30)
    print(f"[shot] {out}", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dry", action="store_true")
    ap.add_argument("--hwnd", type=int, default=0)
    args = ap.parse_args()

    hwnd = args.hwnd or find_tp()
    if not hwnd:
        print("TP window not found", flush=True)
        return 2
    print(f"tp hwnd = {hwnd}", flush=True)
    shot(hwnd, "00_before")

    if not click_child(hwnd, FCTN_XY, "FCTN", args.dry):
        print("FCTN button not hit", flush=True)
        return 3
    time.sleep(1.5)
    shot(hwnd, "01_fctn_menu")

    if not click_child(hwnd, DIGIT1_XY, "DIGIT1", args.dry):
        print("digit-1 button not hit", flush=True)
        return 4
    time.sleep(2)
    shot(hwnd, "02_after")
    print("START COLD dispatched", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
