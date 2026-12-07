#!/usr/bin/env python3
"""g13x_answer v3：像素签名判题 + 自动对答（无人肉，秒级）。

签名库 prompt_sigs.json（6 题型 × 56×24 网格，来自已知答案截图）：
    FLANGE -> '2\\r'   （$PSSAVE_GRP[1].$FLANGE=2 = Insulated，真机证据）
    FSSB   -> '3\\r'   （G13W 实证链）
    AXIS   -> '37\\r'  （G13W 实证链）
    GUN    -> '4\\r'   （EXIT，G13W 实证链）
    PRESS_ENTER -> '\\r'（GUN 答 EXIT 后的信息屏）
判题 = 文字区二值网格 vs 库的 Hamming 最近邻，阈值 15（实测类间最小 37）。
超阈值不发（截图留证），防乱答。

**判题区 = 窗口相对定位（issue-6026，2026-12-01 修）**：
旧口径是固定屏幕坐标 (1030,355)-(1490,485)——「正在开始」窗逐轮漂移就静默失明
（第 6 轮人工代答的病根）。现口径：文字区/光标区锚在**窗口可见框**上，每轮重取
窗框（漂移即跟随），偏移量按窗宽比例缩放（DPI/尺寸变化免疫）。
基准量取自 `prompt_0008_0.png`（物理像素 1:1 裁剪，窗框 (966,255)-(1592,1112)=627×858）：
    文字区 相对窗框 (64,100)-(524,230)；光标区 (64,45)-(524,335)。
窗框优先取 DWM 扩展框（DWMWA_EXTENDED_FRAME_BOUNDS = 截图口径，无隐藏边框偏差），
回退 GetWindowRect。锚点失配自愈：有光标但判题超阈值时，在窗内重锚扫描
（粗到细），命中即写 answer3_anchor.json 缓存修正量。
"""
import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import ctypes
import ctypes.wintypes
import json
import subprocess
import sys
import time
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

DATA = corpus("kin_calib")
try:
    SIGS = json.load(open(DATA / "prompt_sigs.json", encoding="utf-8"))
except Exception:
    SIGS = {}
SHOTS = DATA / "g13x_shots"
LOGFILE = Path(r"D:\Documents\My Workcells\G13X\Robot_1\logfile.txt")
SERVICES = LOGFILE.parent / "services.txt"
ANCHOR_CACHE = DATA / "answer3_anchor.json"
ANSWERS = {"FLANGE": "2\r", "FSSB": "3\r", "AXIS": "37\r", "AXIS2": "37\r", "GUN": "4\r",
           # 「No axes in group / EQ1 equip_type NOT changed to SERVOGUN / Press ENTER to Continue」
           # ——GUN 答 EXIT 后的信息屏，只需回车（2026-12-01 首见，曾把引导卡到超时）。
           "PRESS_ENTER": "\r"}
THRESH = 15

WM_KEYDOWN, WM_KEYUP, WM_CHAR = 0x0100, 0x0101, 0x0102
u = ctypes.windll.user32
u.SetProcessDPIAware()
gdi = ctypes.windll.gdi32

# ── 窗口相对锚定（issue-6026）────────────────────────────────────────
# 基准窗框 627×858（物理像素），量取自 prompt_0008_0.png 的可见窗框。
REF_W, REF_H = 627, 858
# 文字区 / 光标区（相对窗框左上角，物理像素）
TEXT_REL = (64, 100, 524, 230)
CUR_REL = (64, 45, 524, 335)
GX, GY = 56, 24
STEP = 12


def window_frame(hwnd):
    """窗口可见框（物理像素）→ (x, y, w, h)；拿不到回 None。

    优先 DWM 扩展框：它与截图里量到的可见边框**同口径**（无隐藏边框偏差）；
    GetWindowRect 可能带 Win10/11 的隐形 resize 边 ⇒ 只作回退。
    """
    r = ctypes.wintypes.RECT()
    try:
        dwm = ctypes.windll.dwmapi
        # DWMWA_EXTENDED_FRAME_BOUNDS = 9
        hr = dwm.DwmGetWindowAttribute(hwnd, 9, ctypes.byref(r), ctypes.sizeof(r))
        if hr == 0 and r.right > r.left and r.bottom > r.top:
            return (r.left, r.top, r.right - r.left, r.bottom - r.top)
    except Exception:
        pass
    if u.GetWindowRect(hwnd, ctypes.byref(r)) and r.right > r.left:
        return (r.left, r.top, r.right - r.left, r.bottom - r.top)
    return None


def load_anchor_delta():
    """自愈重锚的修正量 (dx, dy)（缓存在 answer3_anchor.json）。"""
    try:
        d = json.load(open(ANCHOR_CACHE, encoding="utf-8"))
        return int(d.get("dx", 0)), int(d.get("dy", 0))
    except Exception:
        return 0, 0


def save_anchor_delta(dx, dy):
    try:
        ANCHOR_CACHE.write_text(json.dumps({"dx": dx, "dy": dy}), encoding="utf-8")
    except Exception:
        pass


def regions_for_frame(fr, delta=(0, 0)):
    """窗框 → (文字区, 光标区) 屏幕矩形；偏移按窗宽比例缩放（尺寸/DPI 免疫）。"""
    x, y, w, _h = fr
    s = w / REF_W
    dx, dy = delta

    def conv(rel, scale_off=True):
        ox, oy = (dx, dy) if scale_off else (0, 0)
        return (
            x + int(rel[0] * s) + ox,
            y + int(rel[1] * s) + oy,
            x + int(rel[2] * s) + ox,
            y + int(rel[3] * s) + oy,
        )

    return conv(TEXT_REL), conv(CUR_REL)


def grid_sig(region, gx=GX, gy=GY):
    """对 region=(x0,y0,x1,y1) 采 gx×gy 二值网格（亮<120=1 表示墨迹）。"""
    x0, y0, x1, y1 = region
    dc = u.GetDC(0)
    pts = []
    try:
        for j in range(gy):
            for i in range(gx):
                x = x0 + int(i * (x1 - x0) / (gx - 1))
                y = y0 + int(j * (y1 - y0) / (gy - 1))
                c = gdi.GetPixel(dc, x, y)
                lum = 0.299 * (c & 0xFF) + 0.587 * ((c >> 8) & 0xFF) + 0.114 * ((c >> 16) & 0xFF)
                pts.append(1 if lum < 120 else 0)
        return pts
    finally:
        u.ReleaseDC(0, dc)


def best_match(sig, sigs=None):
    """Hamming 最近邻 → (name, dist)；全空回 (None, inf)。"""
    sigs = SIGS if sigs is None else sigs
    best, bestd = None, 10 ** 9
    for name, ref in sigs.items():
        d = sum(a != b for a, b in zip(sig, ref))
        if d < bestd:
            best, bestd = name, d
    return best, bestd


def cursor_pos(region):
    x0, y0, x1, y1 = region
    dc = u.GetDC(0)
    try:
        for y in range(y0, y1, STEP):
            for x in range(x0, x1, STEP):
                c = gdi.GetPixel(dc, x, y)
                if c not in (0, 0xFFFFFFFF):
                    r, g, b = c & 0xFF, (c >> 8) & 0xFF, (c >> 16) & 0xFF
                    if b > 200 and r < 100 and g < 100:
                        return (x, y)
        return None
    finally:
        u.ReleaseDC(0, dc)


def classify(region):
    sig = grid_sig(region)
    best, bestd = best_match(sig)
    return (best, bestd) if bestd <= THRESH else (None, bestd)


def reanchor(fr, delta):
    """锚点失配自愈：以当前 delta 为中心粗到细扫，找能命中题库的锚。

    只在「有光标（题在屏上）但判题超阈值」时调用——那是锚偏了的签名，
    不是「没有题」。命中回 (新delta, kind, dist)；没命中回 None（别乱答）。
    """
    cand = None  # (dist, dx, dy, kind)：≤THRESH 的最佳命中
    nearest = None  # (dist, dx, dy)：哪怕超阈值的最近落点（细扫用）

    def sweep(cx, cy, rng):
        nonlocal cand, nearest
        for dy in rng:
            for dx in rng:
                ddx, ddy = cx + dx, cy + dy
                region, _ = regions_for_frame(fr, (ddx, ddy))
                kind, dist = classify(region)
                if kind and (cand is None or dist < cand[0]):
                    cand = (dist, ddx, ddy, kind)
                if nearest is None or dist < nearest[0]:
                    nearest = (dist, ddx, ddy)

    sweep(delta[0], delta[1], range(-48, 49, 4))  # 粗：±48px 步 4
    # 细：一律细化到最佳落点（粗扫命中≠像素级精确锚，步 4 会停在 1~2px 邻域）
    anchor = cand[1:3] if cand else (nearest[1], nearest[2]) if nearest else None
    if anchor:
        sweep(anchor[0], anchor[1], range(-3, 4))
    if cand:
        dist, ddx, ddy, kind = cand
        save_anchor_delta(ddx, ddy)
        return (ddx, ddy), kind, dist
    return None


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
    delta = load_anchor_delta()
    answered = 0
    t0 = time.time()
    print(f"[{time.time()-t0:.0f}] answer3 start (anchor delta={delta})", flush=True)
    while time.time() - t0 < 1800:
        if not hwnd or not u.IsWindow(hwnd):
            hwnd = find_coldboot()
        fr = window_frame(hwnd) if hwnd else None
        if not fr:
            # 没窗：看是否完成/断言
            if SERVICES.exists() and SERVICES.stat().st_mtime > svc_base:
                print(f"[{time.time()-t0:.0f}] services.txt ⇒ 完成（answered={answered}）", flush=True)
                return 0
            time.sleep(2)
            continue
        text_region, cur_region = regions_for_frame(fr, delta)
        cur = cursor_pos(cur_region)
        if cur:
            kind, dist = classify(text_region)
            if kind:
                send_seq(hwnd, ANSWERS[kind])
                answered += 1
                print(f"[{time.time()-t0:.0f}] {kind}(d={dist}) -> {ANSWERS[kind]!r} #{answered}"
                      f" (win@{fr[0]},{fr[1]})", flush=True)
                time.sleep(1.5)
                continue
            # 有光标但判题超阈值 ⇒ 先怀疑锚偏了（issue-6026），窗内自愈重锚
            hit = reanchor(fr, delta)
            if hit:
                delta, kind, dist = hit
                send_seq(hwnd, ANSWERS[kind])
                answered += 1
                print(f"[{time.time()-t0:.0f}] reanchor{delta} {kind}(d={dist}) "
                      f"-> {ANSWERS[kind]!r} #{answered}", flush=True)
                time.sleep(1.5)
                continue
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
