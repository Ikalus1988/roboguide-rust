# T-08: branch_flip_rows 来源判别（数据导出分支 A vs 检测器阈值 B）
#
# 对每个被 `is_wpr_branch_alias` 标记的行，比较「实测 WPR」与「模型 FK 规范 WPR」
# （Pose::from_mat4 同口径：P∈[-90,90]，万向锁 R=0 全记到 W），把差值归类成
# 离散变换（标准 180° 翻转 / 万向锁 W-R 劈分 / 角度环绕 / 其他）。
#
# 若标记行的变换是小的离散集合 ⇒ (A) 数据导出给了等价表示；
# 若差值连续分布、与阈值相关 ⇒ (B) 检测器阈值产物。
#
# 用法：
#   PYTHONIOENCODING=utf-8 python scripts/t08_branch_analysis.py \
#       <samples.jsonl> <selrate.json> --rgx <rgx.exe> --model <model.json> [--rpw]
#   （selrate.json = rgx kin selrate --model-only --json 的输出；rows[].branch_alias 标记）
#   不给 --model 时退化为「矩阵规范 = 规范(实测矩阵)」，万向锁边界行会失真。
#   `--rpw`：故意按旧的 `(R,P,W)` 顺序读采样（2026-12-11 前 selrate 的默认读法），
#            只为复现旧结论；现在的默认是标准 `(W,P,R)`，与 `selrate` 一致。
import json
import math
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rg_pose import matrix_to_wpr, wpr_to_matrix  # noqa: E402  口径唯一实现


def norm180(d):
    d = (d + 180.0) % 360.0 - 180.0
    return d if d != -180.0 else 180.0


def wpr_to_mat(w, p, r):
    """`R = Rz(R)·Ry(P)·Rx(W)`（口径唯一实现在 `rg_pose.wpr_to_matrix`）。"""
    return wpr_to_matrix(w, p, r)


def mat_to_wpr(m):
    """`Pose::from_mat4` 同口径（万向锁时 `R = 0`、合并量记到 `W`）。"""
    w, p, r = matrix_to_wpr(m)
    return (norm180(w), p, norm180(r))


def wpr_gap(a, b):
    """wpr_component_gap_deg 同口径。"""
    def wrapped(d):
        m = math.fmod(d, 360.0)
        if m < 0:
            m += 360.0
        return min(m, 360.0 - m)
    return max(wrapped(a[0] - b[0]), wrapped(a[1] - b[1]), wrapped(a[2] - b[2]))


def classify(meas, canon):
    """实测 (w,p,r) 相对规范 (cw,cp,cr) 的变换类别。"""
    w, p, r = meas
    cw, cp, cr = canon
    if wpr_gap(meas, canon) <= 1.0:
        return "identity(gap<=1)"
    # 标准 180° 翻转：(W+180, 180−P, R+180)（180−P 落在另一分支 |P|>90）
    flip = (cw + 180.0, 180.0 - cp, cr + 180.0)
    if wpr_gap(meas, flip) <= 1.0:
        return "std_flip(W+180,180-P,R+180)"
    # 万向锁 W-R 劈分：P 均在 ±90 附近，且 (W±R) 组合相同（矩阵一致的充要条件）
    if abs(abs(p) - 90.0) <= 0.01 and abs(abs(cp) - 90.0) <= 0.01:
        # 口径 R = Rz(R)·Ry(P)·Rx(W)：P=−90 时可观测量是 R+W，P=+90 时是 W−R
        comb_m = norm180(w + r) if p < 0 else norm180(w - r)
        comb_c = norm180(cw + cr) if cp < 0 else norm180(cw - cr)
        if abs(norm180(comb_m - comb_c)) <= 0.01:
            return "gimbal_WR_split(P=-90)" if p < 0 else "gimbal_WR_split(P=+90)"
    return "other"


def parse_args(argv):
    args, opts = [], {}
    it = iter(argv)
    for a in it:
        if a.startswith("--"):
            opts[a] = next(it, True) if a in ("--rgx", "--model") else True
        else:
            args.append(a)
    return args, opts


def main():
    args, opts = parse_args(sys.argv[1:])
    if len(args) != 2:
        print(__doc__)
        sys.exit(2)
    samples_path, selrate_path = args
    use_rpw = "--rpw" in opts  # 2026-12-11 起默认读标准 (W,P,R)；--rpw 复现旧读法
    rgx = opts.get("--rgx")
    model = opts.get("--model")

    rows = json.load(open(selrate_path, encoding="utf-8"))["rows"]
    flagged = [r for r in rows if r.get("branch_alias")]

    src = {}
    for line in open(samples_path, encoding="utf-8"):
        line = line.strip()
        if not line:
            continue
        v = json.loads(line)
        src[v.get("id", "?")] = v

    def joints_of(v):
        # selrate 口径：arrived==true 用 target_j_deg（缺则 j_deg），否则 j_deg
        if v.get("arrived") is True:
            j = v.get("target_j_deg") or v.get("j_deg")
        else:
            j = v.get("j_deg")
        return j

    def fk_wpr(j):
        js = ",".join(str(x) for x in j)
        out = subprocess.run(
            [rgx, "kin", "fk", "--equiv", model, "--j", js, "--json"],
            capture_output=True, text=True, encoding="utf-8", check=True,
        )
        t = json.loads(out.stdout)["tcp"]
        return (t["w"], t["p"], t["r"])

    classes = {}
    print(f"flagged rows: {len(flagged)}  (r-p-w 读法: {use_rpw}, canon 来源: "
          f"{'FK ' + model if model else 'canonical(measured matrix)'})")
    for r in sorted(flagged, key=lambda r: r["id"]):
        rid = r["id"]
        v = src.get(rid)
        if v is None or not v.get("xyzwpr_f2"):
            print(f"  {rid}: no xyzwpr_f2 in samples")
            continue
        n = v["xyzwpr_f2"]
        w, p, r_ = (n[5], n[4], n[3]) if use_rpw else (n[3], n[4], n[5])
        meas = (w, p, r_)
        if model:
            canon = fk_wpr(joints_of(v))
        else:
            canon = mat_to_wpr(wpr_to_mat(w, p, r_))
        cls = classify(meas, canon)
        classes.setdefault(cls, []).append(rid)
        gap = wpr_gap(meas, canon)
        print(f"  {rid:24s} arrived={str(v.get('arrived')):5s} "
              f"meas=({w:9.4f},{p:9.4f},{r_:9.4f}) canon=({canon[0]:9.4f},{canon[1]:9.4f},{canon[2]:9.4f}) "
              f"gap={gap:8.4f} -> {cls}")
    print("\n=== class histogram ===")
    for cls, ids in sorted(classes.items(), key=lambda kv: -len(kv[1])):
        print(f"  {len(ids):4d}  {cls}")


if __name__ == "__main__":
    main()
