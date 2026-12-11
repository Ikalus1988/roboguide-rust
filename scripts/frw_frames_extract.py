#!/usr/bin/env python3
"""从 ROBOGUIDE 工位 .frw（XML）抽取布局层位姿记录——G2.4 互导的 RG 侧真值。

背景（docs/handoff-2026-11-22.md §映射终审）：.frw UserFrames 是**工位布局层**，
与控制器 $MNUFRAME 解耦；G2.4「位姿互导」比的正是这一层（我方场景文件 ↔ RG 布局层）。
本工具只抽**位姿数值**（派生数据，可外发）；.frw 本体是厂商/工位数据不入库。

抽什么：所有 <UserFrame> 记录中带 Frame 属性的（Name/UFrameNum/FrameX..FrameR）。
空槽不输出（99 槽里通常只 5-6 个带值）。

用法：
  python scripts/frw_frames_extract.py <workcell.frw> [--out frames.json]
"""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

FRAME_ATTRS = ("FrameX", "FrameY", "FrameZ", "FrameW", "FrameP", "FrameR")


def extract(frw: Path) -> dict:
    text = frw.read_bytes()
    s = text.decode("utf-8", errors="replace")
    frames = []
    # 每条 <UserFrame .../> 独立记录（两套容器按出现序分组）
    group = -1
    for m in re.finditer(r"<(/?)UserFrames\b|<UserFrame\b([^>]*)/?>", s):
        if m.group(1) == "/":
            continue
        if m.group(0).startswith("<UserFrames"):
            group += 1
            continue
        attrs = dict(re.findall(r'(\w+)="([^"]*)"', m.group(2) or ""))
        if not any(k in attrs for k in FRAME_ATTRS):
            continue
        pose = [float(attrs.get(k, "nan")) for k in FRAME_ATTRS]
        frames.append({
            "name": attrs.get("Name"),
            "id": int(attrs.get("ID", -1)),
            "frame_num": int(attrs.get("UFrameNum", -1)),
            "group": group,
            "xyzwpr": pose,
        })
    return {
        "schema": "rgx/g24-frames/v0.1",
        "source_frw": str(frw),
        "source_md5": hashlib.md5(text).hexdigest(),
        "convention": "FANUC XYZWPR，R = Rz(R)·Ry(P)·Rx(W)（W 绕 X、R 绕 Z）；单位 mm/deg",
        "frames": frames,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("frw", help="工位 .frw 路径")
    ap.add_argument("--out", default=None, help="输出 JSON（默认打 stdout）")
    args = ap.parse_args()
    frw = Path(args.frw)
    if not frw.exists():
        print(f"FAIL 文件不存在: {frw}", file=sys.stderr)
        return 2
    doc = extract(frw)
    out = json.dumps(doc, ensure_ascii=False, indent=1)
    if args.out:
        Path(args.out).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out).write_text(out, encoding="utf-8")
        print(f"frames={len(doc['frames'])} -> {args.out}")
    else:
        print(out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
