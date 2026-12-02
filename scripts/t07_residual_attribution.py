#!/usr/bin/env python3
"""T-07 细分归因：等效模型残差的尾巴是「离群点 / 系统性偏差 / 混装帧」中的哪一种。

**非门禁**（exit 0 恒成立）。判据仍是 `docs/acceptance-gates.md`；
本脚本只做归因报告，不参与 PASS/FAIL。

## 为什么要脚本（而不是一次性分析）

2026-12-02 夜场把 330L 的 `efit` worst 从 **0.104mm 修到 0.014177mm** 之后，
「这 0.0142mm 是 1 行撑起来的还是整片尾巴」这个问题只能手算——而**两种处置完全相反**：
少数离群点 ⇒ 记录 outlier 规则；系统性偏差 ⇒ 判「这台机型不用等效模型」。
手算出来的结论没法复核，也没法在 G13X / 280L 上重跑。⇒ 固化成三条视角同时给的报告。

## 三条视角（缺一条都会误判）

1. **分位数**：`p50 vs p99 vs max`。p99 很小而 max 大 20 倍 ⇒ 少数点撑起来的。
2. **按轴族 / 按 J3 区段**：只有某一族差 ⇒ 那根轴的拟合圆有问题（族）或
   结构在该区段不成立（J3），两者都是**模型侧**；全族都干净而尾巴是零散几行 ⇒ **数据侧**。
3. **标签同刻性 `Δj = max|j_deg - target_j_deg|`**（本脚本新增）：
   `efit` 在 `arrived==true` 时拿 `target_j_deg` 当标签。若某行的回读 `j_deg` 与
   `target_j_deg` 差 ≥1e-4°，说明「到位」判据是在伺服还没稳的时候过的 ⇒
   笛卡尔与关节**不是同一刻**。判定方法：把该行的标签换成 `j_deg` 再算一遍，
   **残差反而更大** ⇒ 笛卡尔既不对应 target 也不对应回读 ⇒ 这一行是**采样侧不同源**，
   不是模型误差。⚠ 只换标签会掩盖问题，所以两边都算、并且要求「更差」才算可疑。

## 用法

```bash
python scripts/t07_residual_attribution.py \
    --samples D:/roboguide-rust-data/kin_calib/bulk330l_all.jsonl \
    --rgx /mnt/d/rgx-target/debug/rgx
```

⚠ GBK 控制台（L1）：本脚本固定头部已 `reconfigure(utf-8)`；不改回去会在打印 `⇒`/`⚠` 时崩。
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

for _s in (sys.stdout, sys.stderr):
    try:
        _s.reconfigure(encoding="utf-8", errors="replace")
    except Exception:  # noqa: BLE001
        pass

ROW_RX = re.compile(
    r"^  (?P<id>\S+) pos (?P<pos>[0-9.]+)mm ori (?P<ori>[0-9.]+)° "
    r"ratio (?P<ratio>[0-9.]+) family=(?P<family>\S+) j=\[(?P<j>[^\]]*)\]"
)
# 标签同刻性阈值（度）。1e-4° 在 1050mm 的 J2/J3 曲柄上是 ~1.8µm——
# 比 efit 的 p95（0.0005mm 量级）大一个数量级，足以把「不同刻」与「正常噪声」分开。
DJ_GAP_DEG = 1e-4


def run_efit(rgx: str, samples: Path, top: int) -> tuple[dict[str, tuple[float, float]], str]:
    """跑一次 `rgx kin efit --report-only --diagnose --top <n>`，解析逐行残差。"""
    out = subprocess.run(
        [rgx, "kin", "efit", "--samples", str(samples), "--report-only", "--diagnose", "--top", str(top)],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    blob = (out.stdout or "") + (out.stderr or "")
    if out.returncode != 0:
        raise SystemExit(f"efit 失败（退出码 {out.returncode}）：\n{blob}")
    rows: dict[str, tuple[float, float]] = {}
    for line in blob.splitlines():
        m = ROW_RX.match(line)
        if m:
            rows[m.group("id")] = (float(m.group("pos")), float(m.group("ori")))
    if not rows:
        raise SystemExit(f"没能从 efit 输出解析出逐行残差：\n{blob[:2000]}")
    return rows, blob


def pct(sorted_vals: list[float], p: float) -> float:
    if not sorted_vals:
        return float("nan")
    if len(sorted_vals) == 1:
        return sorted_vals[0]
    idx = p * (len(sorted_vals) - 1)
    lo = int(idx)
    hi = min(lo + 1, len(sorted_vals) - 1)
    t = idx - lo
    return sorted_vals[lo] * (1 - t) + sorted_vals[hi] * t


def quantiles(vals: list[float]) -> str:
    v = sorted(vals)
    return (
        f"n={len(v):4d} p50={pct(v, 0.50):.6f} p95={pct(v, 0.95):.6f} "
        f"p99={pct(v, 0.99):.6f} max={v[-1] if v else float('nan'):.6f}"
    )


def label_gap(row: dict) -> float:
    """`max|j_deg - target_j_deg|`（度）；没有 target 时回读即标签 ⇒ 0。"""
    j = row.get("j_deg") or []
    t = row.get("target_j_deg")
    if not isinstance(t, list) or len(t) != len(j):
        return 0.0
    return max((abs(a - b) for a, b in zip(j, t)), default=0.0)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--samples", required=True, help="采样 JSONL（如 bulk330l_all.jsonl）")
    ap.add_argument("--rgx", default="rgx", help="rgx 可执行文件")
    ap.add_argument("--top", type=int, default=10, help="判决里列几行最差（默认 10）")
    args = ap.parse_args()

    samples = Path(args.samples)
    meta: dict[str, dict] = {}
    for line in samples.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            r = json.loads(line)
        except json.JSONDecodeError:
            continue
        if "id" in r:
            meta[str(r["id"])] = r

    # ① 现口径（arrived==true 用 target_j_deg 当标签）
    a_rows, _ = run_efit(args.rgx, samples, args.top + 2000)

    # ② 对照口径：剥掉 target_j_deg ⇒ load_samples 退回 j_deg（实际回读）
    with tempfile.TemporaryDirectory(prefix="rgx-t07-") as td:
        alt = Path(td) / "no_target.jsonl"
        with alt.open("w", encoding="utf-8", newline="\n") as fh:
            for line in samples.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    r = json.loads(line)
                except json.JSONDecodeError:
                    continue
                r.pop("target_j_deg", None)
                fh.write(json.dumps(r, ensure_ascii=False) + "\n")
        b_rows, _ = run_efit(args.rgx, alt, args.top + 2000)

    ids = [i for i in a_rows if i in b_rows]
    arrived = [i for i in ids if meta.get(i, {}).get("arrived") is True]
    not_arrived = [i for i in ids if i not in set(arrived)]

    print("=== T-07 细分归因（非门禁；判据见 docs/acceptance-gates.md）===")
    print(f"样本：{samples}  行数 {len(ids)}（其中 arrived==true {len(arrived)}）")
    print()
    print("① 分位数（位置残差 mm）")
    print(f"   全量（标签=口径①）           {quantiles([a_rows[i][0] for i in ids])}")
    print(f"   全量（标签=回读 j_deg，对照）  {quantiles([b_rows[i][0] for i in ids])}")
    print(f"   arrived==true                 {quantiles([a_rows[i][0] for i in arrived])}")
    print(f"   arrived!=true                 {quantiles([a_rows[i][0] for i in not_arrived])}")
    print()

    print(f"② 标签同刻性（Δj = max|j_deg - target_j_deg|，阈值 {DJ_GAP_DEG:g}°）")
    bands = ((0.0, 1e-5), (1e-5, DJ_GAP_DEG), (DJ_GAP_DEG, 1e9))
    labels = ("Δj≤1e-5（同刻）", f"1e-5<Δj≤{DJ_GAP_DEG:g}", f"Δj>{DJ_GAP_DEG:g}（不同刻可疑）")
    for (lo, hi), lab in zip(bands, labels):
        ks = [i for i in arrived if lo <= label_gap(meta[i]) <= hi]
        if not ks:
            continue
        # 反向核验：标签换成回读后更差 ⇒ 笛卡尔既不对应 target 也不对应回读
        worse = [i for i in ks if b_rows[i][0] > a_rows[i][0]]
        print(
            f"   {lab:24s} {quantiles([a_rows[i][0] for i in ks])}"
            f" | 换回读后更差 {len(worse)}/{len(ks)}"
        )
    print()

    print("③ 按批次前缀（全部行为；前缀取 id 第一个下划线前）")
    by_prefix: dict[str, list[float]] = {}
    for i in ids:
        by_prefix.setdefault(i.split("_")[0], []).append(a_rows[i][0])
    for k in sorted(by_prefix, key=lambda x: -max(by_prefix[x])):
        print(f"   {k:6s} {quantiles(by_prefix[k])}")
    print()

    # 可疑行 = 高残差 + Δj 超阈 + 换回读后更差（三个条件同时成立才算，避免误伤）
    suspect = [
        i
        for i in arrived
        if a_rows[i][0] > 1e-3 and label_gap(meta[i]) > DJ_GAP_DEG and b_rows[i][0] > a_rows[i][0]
    ]
    clean = [i for i in ids if i not in set(suspect)]

    print(f"④ 判决：可疑行（位置>{1e-3}mm 且 Δj>{DJ_GAP_DEG:g}° 且换回读后更差）{len(suspect)} 行")
    for i in suspect:
        m = meta[i]
        print(
            f"   {i:16s} pos {a_rows[i][0]:.6f}→{b_rows[i][0]:.6f}mm  "
            f"Δj {label_gap(m):.5f}°  J3={m['j_deg'][2]:.2f}  ts={m.get('ts', '?')}"
        )
    print()
    print(f"   剔除后（分母 {len(clean)}）：{quantiles([a_rows[i][0] for i in clean])}")
    if suspect:
        worst = a_rows[suspect[0]][0] if suspect else 0.0
        rest = max(a_rows[i][0] for i in clean) if clean else 0.0
        print(
            f"   ⇒ 尾巴是 {len(suspect)} 行撑起来的：max {worst:.6f}mm vs 剔除后 max {rest:.6f}mm"
            f"（{worst / rest if rest else float('inf'):.1f}×）"
        )
    else:
        print("   ⇒ 无可疑行：尾巴要么已经很小，要么表现为整片系统性偏差（看 ① 的 p50）")

    print("\n最差行：")
    for i in sorted(ids, key=lambda x: -a_rows[x][0])[: max(1, args.top)]:
        print(
            f"   {i:16s} pos {a_rows[i][0]:.6f}mm  Δj {label_gap(meta[i]):.5f}°  "
            f"arrived={meta[i].get('arrived')}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
