#!/usr/bin/env python3
"""把分节 STL 网格合成 rgx 的 rig.json（多节 triangle_soup）。

用途：rgx 的「连杆网格 / 载入 rig.json」按 link_index 挂网格；本脚本把
ros-industrial 等来源的**分节 STL**（base_link + link_1..6）合成一份
rig.json，供 rgx-gui 载入替换占位几何。

单位换算（关键）：ROS-Industrial 的 STL 是**米**（URDF 惯例），而 rgx 的
def 运动学用**毫米**。默认 `--scale 1000` 把米→毫米；若你的 STL 已是毫米，
传 `--scale 1` 即可。

来源与许可：
  - STL 网格来自 ros-industrial/fanuc（BSD 许可，TU Delft Robotics Institute）。
  - 详见 examples/m900ib/README.md。厂商 .csb（FANUC 私有/版权）不在此列。

用法：
  python scripts/make_rig_from_stl.py \
      --meshes-dir examples/m900ib/meshes \
      --out examples/m900ib/m900ib_rig_mm.json \
      --scale 1000

link_index 约定（rgx-kin 的 model.links 序号）：0=LinkBase，1..6=关节节。
"""
import argparse
import json
import struct
import sys


def parse_binary_stl(path, scale):
    """解析二进制 STL（80B 头 + u32 三角形数 + 每三角 50B），顶点按 scale 缩放。"""
    tris = []
    with open(path, "rb") as f:
        f.read(80)  # header
        count = struct.unpack("<I", f.read(4))[0]
        for _ in range(count):
            data = f.read(50)  # 12 floats (48B) + 2B attribute
            if len(data) < 50:
                break
            floats = struct.unpack("<12f", data[:48])
            v1 = [floats[3] * scale, floats[4] * scale, floats[5] * scale]
            v2 = [floats[6] * scale, floats[7] * scale, floats[8] * scale]
            v3 = [floats[9] * scale, floats[10] * scale, floats[11] * scale]
            tris.append([v1, v2, v3])
    return tris


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--meshes-dir", required=True, help="分节 STL 目录（含 base_link/link_1..6.stl）")
    ap.add_argument("--out", required=True, help="输出 rig.json 路径")
    ap.add_argument("--scale", type=float, default=1000.0,
                    help="顶点缩放倍率（ROS 米→毫米用 1000；已是毫米用 1）")
    ap.add_argument("--links", default="base_link:0,link_1:1,link_2:2,link_3:3,link_4:4,link_5:5,link_6:6",
                    help="name:link_index 逗号表")
    args = ap.parse_args()

    mapping = []
    for pair in args.links.split(","):
        name, idx = pair.split(":")
        mapping.append((name.strip(), int(idx.strip())))

    links = []
    for name, idx in mapping:
        path = f"{args.meshes_dir.rstrip('/')}/{name}.stl"
        try:
            tris = parse_binary_stl(path, args.scale)
        except FileNotFoundError:
            print(f"WARN: {path} not found, skip link_index {idx}", file=sys.stderr)
            continue
        xs = [v[0] for t in tris for v in t] or [0]
        print(f"{name}: {len(tris)} tris, x[{min(xs):.0f},{max(xs):.0f}] -> link_index {idx}")
        links.append({"link_index": idx, "mesh": {"triangle_soup": tris}})

    rig = {
        "_comment": "robot link meshes (ros-industrial/fanuc, BSD), "
                    "scaled by make_rig_from_stl.py; see examples/m900ib/README.md",
        "links": links,
    }
    with open(args.out, "w") as f:
        json.dump(rig, f)
    total = sum(len(l["mesh"]["triangle_soup"]) for l in links)
    print(f"wrote {args.out}: {len(links)} links, {total} triangles")


if __name__ == "__main__":
    main()
