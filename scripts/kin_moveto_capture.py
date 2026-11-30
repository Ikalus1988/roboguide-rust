#!/usr/bin/env python3
"""Moveto 直驱采集：不经过 KAREL 程序/文件系统，直接「设关节→运动→回读」。

背景（2026-11-29 实测）：
- FRRobot COM 有**直接运动 API**：CreateIndependentPosition(0) → ip.Record() 以当前
  位初始化 → ip.Group(1).Formats(9).SetItem(i, v) 写关节 → ip.Moveto()。
- 它与 KAREL 路线的唯一共同前置 = 控制器 TEMP 存储区可用（Moveto 内部也要过它）；
  但**不落任何文件** ⇒ 无 -BCKED 堆积、不消耗 MD 文件系统。
- IJoint.SetItem 是 (JointNum:int, value:double)；写未初始化的位置会报
  "Position not reachable" ⇒ 必须先 Record() 初始化。
- 回读口径与 kin_calib_sample 一致：Formats(9)=关节、Formats(2)=XYZWPR
  （数组序 [X,Y,Z,W_attr,P,R_attr]，selrate 按 r-p-w 读；见 rg_pose.py）。

用法:
  python scripts/kin_moveto_capture.py --poses <index.jsonl> --out <jsonl> [--max N] [--settle 2.0]

退出码: 0=全部到点 / 1=有未到点 / 2=环境错（未连接/超限位）/ 3=TEMP 满（Moveto 被拒）
"""
from __future__ import annotations

import argparse
import json
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

LIMITS = {  # G13W 虚拟控制器真值（g13w_virtual_limits.json）
    "j1": (-170, 170), "j2": (-100, 145), "j3": (-140.21, 280),
    "j4": (-190, 190), "j5": (-125, 125), "j6": (-360, 360),
}


def readback(r) -> dict:
    g = r.CurPosition.Group(1, 0)
    try:
        g.Refresh()
    except Exception:  # noqa: BLE001
        pass
    out: dict = {}
    f = g.Formats(9)
    out["j_deg"] = [float(f.Item(i)) for i in range(1, 7)]
    for tag, fid in (("xyzwpr_f2", 2), ("xyzwpr_f6", 6)):
        try:
            c = g.Formats(fid)
            out[tag] = [float(getattr(c, a)) for a in ("X", "Y", "Z", "W", "P", "R")]
            out[tag + "_config"] = str(c.Config)
        except Exception:  # noqa: BLE001
            out[tag] = None
            out[tag + "_config"] = None
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--poses", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--max", type=int, default=None)
    ap.add_argument("--settle", type=float, default=2.0, help="到点判定轮询秒数上限内的静置")
    args = ap.parse_args()

    poses = [json.loads(l) for l in open(args.poses, encoding="utf-8") if l.strip()]
    if args.max is not None:
        poses = poses[: args.max]

    # 限位闸门（越界不发）
    todo = []
    for p in poses:
        j = p["j_deg"]
        bad = [ax for ax, v in zip(LIMITS, j) if not (LIMITS[ax][0] - 1e-6 <= v <= LIMITS[ax][1] + 1e-6)]
        if bad:
            print(f"[skip] {p['id']} 超限位: {bad}", flush=True)
            continue
        todo.append(p)
    print(f"poses: {len(todo)}/{len(poses)} 在限位内", flush=True)

    import pythoncom
    import win32com.client
    pythoncom.CoInitialize()
    r = win32com.client.Dispatch("FRRobot.FRCRobot")
    r.ConnectEx("localhost", False, 5, 2.0)
    if not r.IsConnected:
        print("COM 未连接", file=sys.stderr)
        return 2

    out_path = Path(args.out)
    ok = 0
    for p in todo:
        name, target = p["id"], [float(v) for v in p["j_deg"]]
        t0 = time.time()
        try:
            ip = r.CreateIndependentPosition(0)
            ip.Record()                      # 以当前位初始化（必须）
            fj = ip.Group(1).Formats(9)
            for i, v in enumerate(target, start=1):
                fj.SetItem(i, v)
            ip.Moveto()
        except Exception as e:  # noqa: BLE001
            msg = str(e)
            print(f"[{name}] MOVETO FAIL {msg[:120]}", flush=True)
            if "memory(TEMP)" in msg or "No more available memory" in msg:
                print("TEMP 满：停，别烧轮次", file=sys.stderr)
                return 3
            continue

        arrived = False
        rb = None
        deadline = time.time() + args.settle + 8
        while time.time() < deadline:
            try:
                rb = readback(r)
            except Exception:  # noqa: BLE001
                rb = None
            if rb and rb.get("j_deg") and all(
                    abs(a - b) <= 0.005 for a, b in zip(rb["j_deg"], target)):
                arrived = True
                break
            time.sleep(0.5)
        rec = {
            "id": name,
            "target_j_deg": target,
            "j_deg": rb.get("j_deg") if rb else None,
            "xyzwpr_f2": rb.get("xyzwpr_f2") if rb else None,
            "xyzwpr_f2_config": rb.get("xyzwpr_f2_config") if rb else None,
            "cfg": rb.get("xyzwpr_f2_config") if rb else None,
            "xyzwpr_f6": rb.get("xyzwpr_f6") if rb else None,
            "xyzwpr_f6_config": rb.get("xyzwpr_f6_config") if rb else None,
            "arrived": arrived,
            "ts": datetime.now(timezone.utc).isoformat(timespec="seconds"),
            "source": "FRRobot.FRCRobot IIndPosition.Moveto",
        }
        with open(out_path, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(rec, ensure_ascii=False) + "\n")
        ok += arrived
        print(f"[{name}] arrived={arrived} j={rec['j_deg']} ({time.time()-t0:.1f}s)", flush=True)

    print(f"done: {ok}/{len(todo)} arrived -> {out_path}", flush=True)
    return 0 if ok == len(todo) else 1


if __name__ == "__main__":
    sys.exit(main())
