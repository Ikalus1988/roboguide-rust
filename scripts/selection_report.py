#!/usr/bin/env python3
"""一条命令出「构型约定 + IK 选解一致率」报告（issue #2 / G3.1 分母）。

采集侧手里有：S4 采的样本 jsonl（教点关节角 + 教点位姿 + 控制器构型串）、该机型的
`-3d.def`（留在本机数据目录，不入库）。本脚本把三步串起来：

1. `scripts/config_fit.py` 从样本反解构型约定（逐字母报证据；证据不足的字母写 `null`
   ⇒ 不参与支比较，绝不写占位规则）；
2. `rgx kin selrate` 用该约定跑「笛卡尔 IK → 按支筛 → 与教点关节角比对」；
3. 汇总一页：约定里哪些字母可用、一致率多少、离闭合判据还差多少。

判据（docs/config.md §4）：G3.1 分母 = 真机样本上 `matched / 样本数 ≥ 95%`，
且 `found_in_branch` 与 `matched` 的差距能解释。

Usage:
  python scripts/selection_report.py \
      --samples D:\\roboguide-rust-data\\kin_calib\\kin_calib.jsonl \
      --model "D:\\roboguide-rust-data\\robot_lib\\M-900iB-3d.def" \
      [--out-dir D:\\roboguide-rust-data\\kin_calib] [--min-rate 0.95] [--selrate-arg ...]
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

# Windows GBK 控制台打不出 UTF-8 报告字符会崩（config_fit 同款，2026-11-28）。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

HERE = Path(__file__).resolve().parent
FIT = HERE / "config_fit.py"


def run(cmd):
    # 子进程输出统一按 UTF-8 收（config_fit 侧已强制 UTF-8 输出；locale=GBK 时
    # text=True 默认编码会把中文/⚠ 解花）。
    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    return proc.returncode, proc.stdout, proc.stderr


def main():
    ap = argparse.ArgumentParser(description="convention fit + IK selection rate, one page")
    ap.add_argument("--samples", required=True, help="samples JSONL (j_deg + xyzwpr_f2 + cfg)")
    ap.add_argument("--model", required=True, help="robot model: label or path to *-3d.def")
    ap.add_argument("--out-dir", help="where to write the convention file (default: samples dir)")
    ap.add_argument("--min-rate", type=float, default=0.95, help="closure threshold (default 0.95)")
    ap.add_argument("--rgx", default="rgx", help="rgx binary (default: rgx)")
    ap.add_argument(
        "--selrate-arg",
        action="append",
        default=[],
        help="extra flag for rgx kin selrate (repeatable), e.g. --branch-seed / --max-seeds 56",
    )
    args = ap.parse_args()

    samples = Path(args.samples)
    if not samples.exists():
        print(f"no samples file: {samples}", file=sys.stderr)
        return 2
    out_dir = Path(args.out_dir) if args.out_dir else samples.parent
    out_dir.mkdir(parents=True, exist_ok=True)
    conv_path = out_dir / "config_convention.json"

    print("=" * 72)
    print("step 1/2  拟合构型约定（证据不足的字母写 null，不写占位规则）")
    print("=" * 72)
    cmd1 = [
        sys.executable,
        str(FIT),
        "--in",
        str(samples),
        "--allow-partial",
        "--out",
        str(conv_path),
    ]
    code, out1, err1 = run(cmd1)
    sys.stdout.write(out1)
    if err1.strip():
        sys.stderr.write(err1)
    if code != 0:
        print(f"拟合失败（exit {code}）", file=sys.stderr)
        return code
    conv = json.loads(conv_path.read_text(encoding="utf-8"))
    usable = [k for k in ("front", "up", "top") if conv.get(k) is not None]
    unknown = [k for k in ("front", "up", "top") if conv.get(k) is None]
    print(f"可用字母：{usable or '（无）'}；未辨识（不参与比较）：{unknown or '（无）'}")
    print(f"约定文件：{conv_path}")

    print()
    print("=" * 72)
    print("step 2/2  IK 选解一致率")
    print("=" * 72)
    cmd2 = [
        args.rgx,
        "kin",
        "selrate",
        "--samples",
        str(samples),
        "--model",
        args.model,
        "--convention",
        str(conv_path),
        "--json",
    ] + list(args.selrate_arg)
    code, out2, err2 = run(cmd2)
    if not out2.strip():
        sys.stderr.write(err2)
        print(f"选解一致率失败（exit {code}）", file=sys.stderr)
        return code
    print("命令：" + " ".join(cmd2))
    rep = json.loads(out2)
    n = rep.get("samples", 0)
    found = rep.get("found_in_branch", 0)
    matched = rep.get("matched", 0)
    rate = rep.get("rate", 0.0)
    print(f"样本 {n}；支命中 {found}；解一致 {matched}；一致率 {rate * 100:.1f}%")
    print(f"约定：{rep.get('convention')}")

    print()
    print("=" * 72)
    print("收口判据")
    print("=" * 72)
    print(f"G3.1 分母：解一致 {matched}/{n} = {rate * 100:.1f}%（门槛 {args.min_rate * 100:.0f}%）")
    if matched < n * args.min_rate:
        gap = n * args.min_rate - matched
        print(f"  ⇒ 差 {gap:.1f} 条未达标。分诊：")
        if found - matched > 0:
            print(
                f"     - 支命中 {found} 但解一致 {matched}：差 {found - matched} 条是**支内多解择一**问题"
                "（约定没问题，是我们在同支里挑错了那个解）"
            )
        print("     - 若支命中本身就低：约定规则或 IK 完备性二选一")
        print("       · 约定 ⇒ 需要更多反类样本（尤其 T/B 的 B 样本）")
        print("       · IK 完备性 ⇒ 加大 --max-seeds / --branch-seed 再跑一遍对比")
    else:
        print("  ⇒ 已达门槛：可以把这组数写进 G3.1 判据表（并附约定文件与样本口径）。")
    if unknown:
        print(f"  注意：{unknown} 未辨识 ⇒ 相关结论只在**已知字母**上成立。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
