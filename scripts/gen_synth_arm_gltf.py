#!/usr/bin/env python3
"""生成合成连杆臂 glTF（GLB）夹具——M2 glTF 管线的入仓合成件（数据政策：自造数值）。

臂 = 7 节单位圆柱（1 mesh × 7 nodes，node.scale 定各节粗细），24 径向 × 4 高度段
+ 双端盖 = 240 三角形/节。bench 端按目标三角形数实例化 N 份到 50 万。

用法：
  python scripts/gen_synth_arm_gltf.py [out.glb]     # 默认 tests/fixtures/synth_arm.glb

输出自检：重读 GLB 校验 chunk 结构 + 打印三角形数。
"""
import json
import math
import struct
import sys
from pathlib import Path

RADIAL = 24
HSEG = 4
LINKS = 7
TRIS_PER_LINK = RADIAL * HSEG * 2 + RADIAL * 2  # 侧 + 双端盖


def unit_cylinder():
    """单位圆柱：Y 轴向，半径 1、高 1（中心在原点）。返回 (pos, nrm, idx)。"""
    pos, nrm, idx = [], [], []
    for i in range(HSEG + 1):
        y = i / HSEG - 0.5
        for j in range(RADIAL + 1):
            th = j / RADIAL * 2.0 * math.pi
            c, s = math.cos(th), math.sin(th)
            pos.append((c, y, s))
            nrm.append((c, 0.0, s))
    stride = RADIAL + 1
    for i in range(HSEG):
        for j in range(RADIAL):
            a = i * stride + j
            idx += [a, a + stride, a + 1, a + 1, a + stride, a + stride + 1]
    for ring_i, ny in ((0, -1.0), (HSEG, 1.0)):
        center = (0.0, ring_i / HSEG - 0.5, 0.0)
        ci = len(pos)
        pos.append(center)
        nrm.append((0.0, ny, 0.0))
        ring = ring_i * stride
        for j in range(RADIAL):
            if ny > 0:
                idx += [ci, ring + j, ring + j + 1]
            else:
                idx += [ci, ring + j + 1, ring + j]
    return pos, nrm, idx


def build_glb(out: Path) -> int:
    pos, nrm, idx = unit_cylinder()
    # BIN：pos(f32×3) + nrm(f32×3) + idx(u16，4 字节对齐)
    pos_b = b"".join(struct.pack("<3f", *p) for p in pos)
    nrm_b = b"".join(struct.pack("<3f", *n) for n in nrm)
    idx_b = b"".join(struct.pack("<H", i) for i in idx)
    if len(idx_b) % 4:
        idx_b += b"\x00" * (4 - len(idx_b) % 4)
    bin_blob = pos_b + nrm_b + idx_b
    off_nrm, off_idx = len(pos_b), len(pos_b) + len(nrm_b)

    mins = [min(p[k] for p in pos) for k in range(3)]
    maxs = [max(p[k] for p in pos) for k in range(3)]

    nodes = []
    for k in range(LINKS):
        # 沿 X 排开的臂节，粗细递变（美学无谓，确定性才有所谓）
        nodes.append({
            "mesh": 0,
            "translation": [1.4 * k, 0.0, 0.0],
            "scale": [0.35 + 0.02 * k, 0.55, 0.35 + 0.02 * k],
        })

    gltf = {
        "asset": {"version": "2.0", "generator": "rgx gen_synth_arm_gltf.py"},
        "scene": 0,
        "scenes": [{"nodes": list(range(LINKS))}],
        "nodes": nodes,
        "meshes": [{"primitives": [{
            "attributes": {"POSITION": 0, "NORMAL": 1},
            "indices": 2,
            "mode": 4,
        }]}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": len(pos),
             "type": "VEC3", "min": mins, "max": maxs},
            {"bufferView": 1, "componentType": 5126, "count": len(nrm), "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": len(idx), "type": "SCALAR"},
        ],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": len(pos_b), "target": 34962},
            {"buffer": 0, "byteOffset": off_nrm, "byteLength": len(nrm_b), "target": 34962},
            {"buffer": 0, "byteOffset": off_idx, "byteLength": len(idx_b), "target": 34963},
        ],
        "buffers": [{"byteLength": len(bin_blob)}],
    }

    json_b = json.dumps(gltf, separators=(",", ":")).encode()
    json_b += b" " * ((4 - len(json_b) % 4) % 4)
    bin_pad = bin_blob + b"\x00" * ((4 - len(bin_blob) % 4) % 4)

    total = 12 + 8 + len(json_b) + 8 + len(bin_pad)
    glb = b"".join([
        struct.pack("<4sII", b"glTF", 2, total),
        struct.pack("<I4s", len(json_b), b"JSON"), json_b,
        struct.pack("<I4s", len(bin_pad), b"BIN\x00"), bin_pad,
    ])
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(glb)

    # 自检：重读头与 chunk 长度
    ver, length = struct.unpack_from("<II", out.read_bytes(), 4)
    assert ver == 2 and length == len(glb), "GLB 头与实际长度不符"
    tris_total = (len(idx) // 3) * LINKS
    print(f"wrote {out} ({len(glb)} bytes) mesh_tris={len(idx) // 3} "
          f"nodes={LINKS} scene_tris={tris_total}")
    return tris_total


if __name__ == "__main__":
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("tests/fixtures/synth_arm.glb")
    build_glb(out)
