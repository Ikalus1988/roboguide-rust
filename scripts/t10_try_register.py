#!/usr/bin/env python3
"""T-10 一次尝试：让新世代 `.pc` 在控制器上注册（**只跑一次，不通即转白班**）。

前置：G13X 已引导、COM 可连（`boot_g13x.py` 之后）、运动租约在手。
约定（2026-12-02 夜）：**不再试 `Load('MD:', 0)`** —— 它已证明会把 COM 会话打坏（Call timed out）。
本脚本只走 `Load('UD1:<file>.pc', 0)`（签名已由 `Load('UD1:', 0)→File not found` 证实）。

判定：
  - `Programs.Count` 增量 > 0 **且** `Programs.Item(<注册名>)` 命中 ⇒ 成功，落卷收工
  - 否则把现象补进 `docs/pending-todos.md` T-10，转白班（**不重试**）

注册名口径：`.pc` 文件名去下划线后**首 9 + 尾 3**（`axis_j4_p90_0070` → `AXISJ4P90070`，
二进制声明名印证）。⚠ 不是 `[:12]` 截断。
"""
from __future__ import annotations

import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass

import rgx_com  # noqa: E402

# 要注册的新世代件（UD1 文件名 → 期望注册名）
TARGETS = [
    ("bulk_00006_0109.pc", "BULK00006109"),
    ("bulk_00013_0116.pc", "BULK00013116"),
]


def reg_name(fname: str) -> str:
    s = Path(fname).stem.upper().replace("_", "")
    return s if len(s) <= 12 else s[:9] + s[-3:]


def main() -> int:
    print(f"targets: {TARGETS}", flush=True)
    rgx_com.init()
    r = rgx_com.connect()
    before = r.Programs.Count
    print(f"Programs.Count before = {before}", flush=True)

    log = []
    for fname, expect in TARGETS:
        # 先核对内部名推算是否与期望一致（口径自检）
        calc = reg_name(fname)
        note = "" if calc == expect else f"  ⚠ 推算={calc} 与期望不符"
        spec = f"UD1:{fname}"
        print(f"Load({spec!r}, 0) …{note}", flush=True)
        t0 = time.time()
        try:
            out = r.Load(spec, 0)
            print(f"  -> {out!r}  ({time.time()-t0:.1f}s)", flush=True)
            log.append((fname, "ok", repr(out)[:60]))
        except Exception as e:  # noqa: BLE001
            msg = str(e)
            short = msg[msg.find("FRRobot"):] if "FRRobot" in msg else msg[:110]
            print(f"  -> FAIL {short[:110]}  ({time.time()-t0:.1f}s)", flush=True)
            log.append((fname, "fail", short[:110]))
        time.sleep(0.5)

    after = r.Programs.Count
    print(f"Programs.Count after = {after}  (delta {after-before})", flush=True)

    hits = []
    for fname, expect in TARGETS:
        try:
            r.Programs.Item(expect)
            hits.append(expect)
            print(f"  HIT  Programs.Item({expect!r})", flush=True)
        except Exception:  # noqa: BLE001
            print(f"  miss Programs.Item({expect!r})", flush=True)

    ok = (after > before) and bool(hits)
    print("\n=== 判定 ===", flush=True)
    if ok:
        print(f"✅ 注册成功：delta={after-before}，命中 {hits}", flush=True)
        return 0
    print("❌ 注册未生效 ⇒ 按约定**不重试**，现象补进 T-10 转白班", flush=True)
    for f, st, m in log:
        print(f"  {f}: {st} {m}", flush=True)
    return 1


if __name__ == "__main__":
    sys.exit(main())
