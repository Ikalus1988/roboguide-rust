#!/usr/bin/env python3
"""Moveto 直驱采集：不经过 KAREL 程序/文件系统，直接「设关节→运动→回读」。

背景（2026-11-29 实测）：
- FRRobot COM 有**直接运动 API**：CreateIndependentPosition(1) → ip.Record() 以当前
  位初始化 → ip.Group(1).Formats(9).SetItem(i, v) 写关节 → ip.Moveto()。
  （GroupBitMask 必须=1：传 0 把未初始化的枪组也编进去 ⇒ "Can't encode arguments"）
- 它与 KAREL 路线的唯一共同前置 = 控制器 TEMP 存储区可用（Moveto 内部也要过它）；
  但**不落任何文件** ⇒ 无 -BCKED 堆积、不消耗 MD 文件系统。
- IJoint.SetItem 是 (JointNum:int, value:double)；写未初始化的位置会报
  "Position not reachable" ⇒ 必须先 Record() 初始化。
- 回读口径与 kin_calib_sample 一致：Formats(9)=关节、Formats(2)=XYZWPR
  （数组就是 FANUC 标准序 `[X,Y,Z,W,P,R]`，`selrate` 默认按 `w-p-r` 读；见 rg_pose.py）。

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

sys.path.insert(0, str(Path(__file__).resolve().parent))
import rgx_com  # noqa: E402  COM 入口唯一（ADR-001/ADR-005）

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")

LIMITS = {  # G13W 虚拟控制器真值（g13w_virtual_limits.json）——仅作缺省
    "j1": (-170, 170), "j2": (-100, 145), "j3": (-140.21, 280),
    "j4": (-190, 190), "j5": (-125, 125), "j6": (-360, 360),
}


def load_limits(path: str | None) -> dict:
    """--limits <json>：{"j1": [lo, hi], ...}，缺哪轴补哪轴（缺省=LIMITS）。"""
    out = {k: tuple(v) for k, v in LIMITS.items()}
    if path:
        data = json.loads(Path(path).read_text(encoding="utf-8"))
        for k, v in data.items():
            out[k] = (float(v[0]), float(v[1]))
    return out


def at_target(rb_j: list, target: list, tol: float = 0.005) -> bool:
    """到点判定：J4/J6 **共轴**（同一旋转线，只有 j4+j6 的和有运动学意义）——
    伺服会在和不变的等价类里自由落点（实测 j4 稳定偏 -0.0315°、j6 补偿），
    所以这两轴比「和」，其余轴逐轴比（2026-11-30 G13X 实测口径）。"""
    for i in (0, 1, 2, 4):
        if abs(rb_j[i] - target[i]) > tol:
            return False
    return abs((rb_j[3] + rb_j[5]) - (target[3] + target[5])) <= 0.01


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
    ap.add_argument("--limits", default=None,
                    help="限位 json（{\"j1\":[lo,hi],...}）；不给=内置 G13W 表。"
                         "⚠ 各实例限位不同（G13X=真机 J2[-75,76] J3[-133.7,30]），"
                         "喂错表=控制器 Limit error 拒动（2026-11-30）")
    args = ap.parse_args()
    limits = load_limits(args.limits)

    poses = [json.loads(l) for l in open(args.poses, encoding="utf-8") if l.strip()]
    if args.max is not None:
        poses = poses[: args.max]

    # 限位闸门（越界不发）
    todo = []
    for p in poses:
        j = p["j_deg"]
        bad = [ax for ax, v in zip(limits, j) if not (limits[ax][0] - 1e-6 <= v <= limits[ax][1] + 1e-6)]
        if bad:
            print(f"[skip] {p['id']} 超限位: {bad}", flush=True)
            continue
        todo.append(p)
    print(f"poses: {len(todo)}/{len(poses)} 在限位内", flush=True)

    rgx_com.init()
    try:
        r = rgx_com.connect(require=False)
    except RuntimeError as e:
        rgx_com.fini()
        print(f"COM 未连接：{e}", file=sys.stderr)
        return 2
    if not r.IsConnected:
        rgx_com.fini()
        print(f"COM 未连接：{rgx_com._troubleshoot()}", file=sys.stderr)
        return 1

    out_path = Path(args.out)
    ok = 0
    for p in todo:
        name, target = p["id"], [float(v) for v in p["j_deg"]]
        t0 = time.time()
        try:
            last_err = None
            for attempt in range(4):
                try:
                    # GroupBitMask=1 = 只带 Group 1；传 0 会把未初始化的枪组（Group 2）
                    # 一起编组，服务器报 "Can't encode arguments"（2026-11-30 G13X 实测）
                    ip = r.CreateIndependentPosition(1)
                    ip.Record()                  # 以当前位初始化（必须）
                    fj = ip.Group(1).Formats(9)
                    for i, v in enumerate(target, start=1):
                        fj.SetItem(i, v)
                    ip.Moveto()
                    last_err = None
                    break
                except Exception as e2:  # noqa: BLE001
                    last_err = e2
                    if "Program already exists" in str(e2) and attempt < 3:
                        # Moveto 内部临时程序的清理是异步的：发太快会撞名，等几秒自愈
                        # （2026-11-30 G13X 8 连发实测：2.5s 间隔仍撞，5-7s 自愈）
                        time.sleep(4.0)
                        continue
                    raise
            if last_err is not None:
                raise last_err
        except Exception as e:  # noqa: BLE001
            msg = str(e)
            print(f"[{name}] MOVETO FAIL {msg[:120]}", flush=True)
            if "memory(TEMP)" in msg or "No more available memory" in msg:
                print("TEMP 满：停，别烧轮次", file=sys.stderr)
                rgx_com.fini()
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
            if rb and rb.get("j_deg") and at_target(rb["j_deg"], target):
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
    rgx_com.fini()
    return 0 if ok == len(todo) else 1


if __name__ == "__main__":
    sys.exit(main())
