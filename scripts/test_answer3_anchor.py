#!/usr/bin/env python3
import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")

r"""answer3 判题区「窗口相对定位」的回归测试（issue-6026，2026-12-01）。

## 病根

旧口径把判题区钉在**固定屏幕坐标** (1030,355)-(1490,485)。「正在开始」窗逐轮漂移
⇒ 像素区落在灰底上 ⇒ 判题恒超阈值 ⇒ **静默失明**（第 6 轮人工代答的病根）。

## 判据

| # | 判据 | 钉什么 |
|---|---|---|
| 1 | 基准窗框 (966,255,627,858) + delta(0,0) **逐像素还原**历史屏幕坐标 | 量取的相对偏移没写错 |
| 2 | 窗框平移 (dx,dy) ⇒ 判题区同幅平移 | 漂移跟随（issue-6026 核心） |
| 3 | 窗宽 627→313（半）⇒ 偏移减半 | 尺寸/DPI 免疫 |
| 4 | delta 修正量生效 | 自愈缓存能被用上 |
| 5 | best_match 零距命中/最近邻/空库 | 判题匹配没退化 |
| 6 | reanchor 只在命中≤阈值时改锚 | 失配自愈不许乱答（反向：全噪声时必须回 None） |
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import g13x_answer3 as mod

FAILED = []


def check(name, cond):
    tag = "ok " if cond else "FAIL"
    print(f"  [{tag}] {name}")
    if not cond:
        FAILED.append(name)


def main():
    print("answer3 窗口相对定位判据：")

    # ── 1. 基准窗框必须还原历史屏幕坐标（偏移量取自 prompt_0008_0.png）──
    fr = (966, 255, 627, 858)
    text, cur = mod.regions_for_frame(fr, (0, 0))
    check(f"文字区还原 (1030,355,1490,485)：实际 {text}", text == (1030, 355, 1490, 485))
    check(f"光标区还原 (1030,300,1490,590)：实际 {cur}", cur == (1030, 300, 1490, 590))

    # ── 2. 漂移跟随：窗框平移多少，判题区就平移多少 ──
    text2, _ = mod.regions_for_frame((966 + 37, 255 - 19, 627, 858), (0, 0))
    check(
        f"窗框 (+37,-19) ⇒ 判题区同幅平移：实际 {text2}",
        text2 == (1030 + 37, 355 - 19, 1490 + 37, 485 - 19),
    )

    # ── 3. 尺寸缩放：窗宽减半 ⇒ 偏移减半 ──
    text3, _ = mod.regions_for_frame((0, 0, 313, 429), (0, 0))
    check(
        f"半宽窗 ⇒ 偏移减半：实际 {text3}",
        text3 == (int(64 * 313 / 627), int(100 * 313 / 627), int(524 * 313 / 627), int(230 * 313 / 627)),
    )

    # ── 4. delta 修正量生效 ──
    text4, _ = mod.regions_for_frame(fr, (5, -7))
    check(f"delta (5,-7) 平移生效：实际 {text4}", text4 == (1035, 348, 1495, 478))

    # ── 5. best_match ──
    sigs = {"A": [1, 1, 0, 0], "B": [0, 0, 1, 1]}
    name, d = mod.best_match([1, 1, 0, 1], sigs)
    check(f"最近邻命中 A(d=1)：实际 {name}(d={d})", name == "A" and d == 1)
    name, d = mod.best_match([1, 1, 0, 0], sigs)
    check(f"零距离命中 A：实际 {name}(d={d})", name == "A" and d == 0)
    name, d = mod.best_match([1, 0], {})
    check(f"空库回 (None,inf)：实际 {(name, d)}", name is None and d == float("inf") or d > 1e8)

    # ── 6. reanchor：命中才改锚；全噪声必须回 None（不许乱答）──
    # 屏幕模型：只有在 delta=(7,3) 的锚上采样才像 FLANGE，其余位置全是噪声。
    flange_sig = [1] * 20 + [0] * 20
    noise_sig = [0] * 40
    mod.SIGS = {"FLANGE": flange_sig}
    saved = {}

    def fake_grid_sig(region, gx=mod.GX, gy=mod.GY):
        # 屏幕模型：真锚在 delta=(7,3)；离真锚每偏 1px 就翻 1 位（Hamming 随距离劣化）
        # ⇒ 粗扫只能到邻域，必须靠细扫收敛到精确锚点。
        ddx, ddy = region[0] - 1030, region[1] - 355
        k = abs(ddx - 7) + abs(ddy - 3)
        sig = list(flange_sig)
        for i in range(min(k, len(sig))):
            sig[i] ^= 1
        return sig

    real_grid = mod.grid_sig
    real_save = mod.save_anchor_delta
    mod.grid_sig = fake_grid_sig
    mod.save_anchor_delta = lambda dx, dy: saved.update(dx=dx, dy=dy)
    try:
        hit = mod.reanchor(fr, (0, 0))
        check(f"自愈重锚命中 (7,3)/FLANGE：实际 {hit}", hit is not None and hit[0] == (7, 3) and hit[1] == "FLANGE")
        check(f"命中后写缓存：实际 {saved}", saved.get("dx") == 7 and saved.get("dy") == 3)

        mod.grid_sig = lambda region, gx=mod.GX, gy=mod.GY: list(noise_sig)
        saved.clear()
        hit = mod.reanchor(fr, (0, 0))
        check(f"全噪声必须回 None（不许乱答）：实际 {hit}", hit is None)
        check(f"全噪声不许写缓存：实际 {saved}", not saved)
    finally:
        mod.grid_sig = real_grid
        mod.save_anchor_delta = real_save
        mod.SIGS = {}

    print()
    if FAILED:
        print(f"\033[31mFAIL\033[0m：{len(FAILED)} 条未过 → {FAILED}")
        return 1
    print("\033[32mPASS\033[0m：判题区窗口相对定位（漂移跟随/缩放免疫/自愈不乱答）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
