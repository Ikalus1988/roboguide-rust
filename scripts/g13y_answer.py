"""G13Y 首开配置链**全自动抢答器**（无人肉往返，与 ntpal.c:1549 断言竞速）。

背景（handoff §十三 / 2026-11-29 实测）：
- 链 = GROUP 2 SERVO GUN AXIS SET UP PROGRAM：
  ① Select FSSB line >   答 "3"（FSSB line 3 = auxiliary axis board 1）
  ② Enter hardware start axis (37-60)  答 "37"
  ③ Select ==>（1 Display/2 Add/3 Delete/4 EXIT）  答 "4"
- 输入通道 = PostMessage WM_KEYDOWN/WM_CHAR/WM_KEYUP 直送冷启动顶层窗
  （2026-11-29 实测 0x2f1e90 有效；窗柄随进程换代，启动后重新枚举「正在开始」窗）。
- **断言竞速**：ntpal.c:1549 (Abort task 6) 在引导后数分钟内落下，断言后输入全落空
  ⇒ 不能等人看截图，必须自动探测提示、秒答。
- 「眼睛」= 光标块像素探测：TP 文本区的输入光标是纯蓝色块，出现在哪个 (x,y)
  就是哪道题（0x2f1e90 文本区 1030≤x≤1490、300≤y≤590，避开右上蓝图标与下方键盘）。
  该区域有蓝像素 ⇒ 有题待答；答完蓝块消失再出现 ⇒ 下一题。

判据/退出码：
  0 = services.txt 出现（引导完成，链走通）
  3 = logfile 新增断言签名且链未完成（竞速失败，报告停在第几题）
  4 = 超时（默认 600s）
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import ctypes
import ctypes.wintypes
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

DATA = corpus("kin_calib")
ROBOT = Path(r"D:\Documents\My Workcells\G13Y\Robot_1")
LOGFILE = ROBOT / "logfile.txt"
SERVICES = ROBOT / "services.txt"

WM_KEYDOWN, WM_KEYUP, WM_CHAR = 0x0100, 0x0101, 0x0102
u = ctypes.windll.user32
# 文本区（屏幕物理像素；全屏截图 1704x945 与 GetPixel 同坐标系）
X0, X1, Y0, Y1 = 1030, 1490, 300, 590
STEP = 12  # 采样步长：12px 网格足够撞上 24px 高的光标块

ANSWERS = [
    ("FSSB line", [0x33], "3"),          # 3
    ("hardware start axis", [0x33, 0x37], "37"),  # 37
    ("gun menu EXIT", [0x34], "4"),      # 4
]


def find_coldboot_hwnd() -> int:
    """枚举「正在开始 Robot Controller1:冷启动」顶层窗（进程换代后窗柄必变）。"""
    found = []

    @ctypes.WINFUNCTYPE(ctypes.wintypes.BOOL, ctypes.wintypes.HWND, ctypes.wintypes.LPARAM)
    def cb(hwnd, _):
        b = ctypes.create_unicode_buffer(128)
        u.GetWindowTextW(hwnd, b, 128)
        if "正在开始" in b.value and u.IsWindowVisible(hwnd):
            found.append(hwnd)
        return True

    u.EnumWindows(cb, 0)
    return found[0] if found else 0


def cursor_pos():
    """扫文本区找蓝色光标块，返回 (x, y) 或 None。"""
    getpx = ctypes.windll.gdi32.GetPixel  # GetPixel 在 gdi32，不在 user32
    dc = u.GetDC(0)
    try:
        hits = []
        for y in range(Y0, Y1, STEP):
            for x in range(X0, X1, STEP):
                c = getpx(dc, x, y)
                if c != 0xFFFFFFFF and c != 0:
                    r, g, b = c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF
                    if b > 200 and r < 100 and g < 100:
                        hits.append((x, y))
        return hits[0] if hits else None
    finally:
        u.ReleaseDC(0, dc)


def send(hwnd, vks):
    for vk in vks:
        u.PostMessageW(hwnd, WM_KEYDOWN, vk, 0)
        u.PostMessageW(hwnd, WM_CHAR, vk, 0)  # vk==ASCII 码（数字键）
        u.PostMessageW(hwnd, WM_KEYUP, vk, 0)
        time.sleep(0.1)
    time.sleep(0.2)
    u.PostMessageW(hwnd, WM_KEYDOWN, 0x0D, 0)
    u.PostMessageW(hwnd, WM_CHAR, 0x0D, 0)
    u.PostMessageW(hwnd, WM_KEYUP, 0x0D, 0)


def logfile_asserted(base: int) -> bool:
    try:
        data = LOGFILE.read_bytes()
        new = data[base:].decode("gbk", errors="replace") if len(data) > base else ""
        return "Task asserted" in new or "ntpal.c" in new
    except Exception:
        return False


def main() -> int:
    try:
        log_base = LOGFILE.stat().st_size
    except Exception:
        log_base = 0
    t0 = time.time()
    answered = 0
    hwnd = 0
    print(f"[{time.time()-t0:.1f}] answer race start", flush=True)
    while time.time() - t0 < 600:
        if SERVICES.exists():
            print(f"[{time.time()-t0:.1f}] services.txt 出现 ⇒ 引导完成（已答 {answered}/3）", flush=True)
            return 0
        if not hwnd:
            hwnd = find_coldboot_hwnd()
            if hwnd:
                print(f"[{time.time()-t0:.1f}] coldboot hwnd = {hex(hwnd)}", flush=True)
        if hwnd and answered < 3:
            cur = cursor_pos()
            if cur:
                name, vks, txt = ANSWERS[answered]
                print(f"[{time.time()-t0:.1f}] prompt@{cur} ⇒ #{answered+1} {name} -> '{txt}'", flush=True)
                send(hwnd, vks)
                answered += 1
                time.sleep(1.2)  # 等提示切换（实测 ~1s）
                continue
        if logfile_asserted(log_base) and answered < 3:
            print(f"[{time.time()-t0:.1f}] 断言先到（answered={answered}/3）⇒ 竞速失败", flush=True)
            return 3
        time.sleep(0.5)
    print(f"[{time.time()-t0:.1f}] timeout（answered={answered}/3）", flush=True)
    return 4


if __name__ == "__main__":
    sys.exit(main())
