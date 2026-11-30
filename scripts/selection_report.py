#!/usr/bin/env python3
"""一条命令出「构型约定 + IK 选解一致率」报告（issue #2 / G3.1 分母）。

采集侧手里有：S4 采的样本 jsonl（教点关节角 + 教点位姿 + 控制器构型串）、该机型的
`-3d.def`（留在本机数据目录，不入库）。本脚本把三步串起来：

1. `rgx kin cfit` 从样本反解构型约定（逐字母报证据；证据不足的字母写 `null`
   ⇒ 不参与支比较，绝不写占位规则）——**拟合器已在 Rust 里**（ADR-005：
   它产出的就是 `rgx_kin::config::ConfigConvention`，同一套类型不该写两份）；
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

# Windows GBK 控制台打不出 UTF-8 报告字符会崩（2026-11-28 实测过）。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

HERE = Path(__file__).resolve().parent


def run(cmd):
    # 子进程输出统一按 UTF-8 收（`rgx` 与遗留脚本都按 UTF-8 输出；locale=GBK 时
    # text=True 默认编码会把中文/⚠ 解花）。
    proc = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace")
    return proc.returncode, proc.stdout, proc.stderr


def main():
    ap = argparse.ArgumentParser(description="convention fit + IK selection rate, one page")
    ap.add_argument("--samples", required=True, help="samples JSONL (j_deg + xyzwpr_f2 + cfg)")
    ap.add_argument("--model", default=None, help="robot model: label or path to *-3d.def")
    ap.add_argument(
        "--equiv",
        default=None,
        help="等效模型 JSON（推荐！厂商 def 链在 M-900iB 上不可信：FK 差到米级 ⇒ "
             "用 scripts/fit_equiv_model.py 拟合的等效模型）",
    )
    ap.add_argument("--out-dir", help="where to write the convention file (default: samples dir)")
    ap.add_argument(
        "--convention",
        default=None,
        help="用现成的约定文件（**不给就重新拟合**，会覆盖 out-dir 里的约定文件！）"
             "—— 批量复跑建议显式给 data 目录里脚本产出的那份",
    )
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
    if not args.model and not args.equiv:
        print("需要 --model（厂商 def）或 --equiv（等效模型，推荐）", file=sys.stderr)
        return 2
    out_dir = Path(args.out_dir) if args.out_dir else samples.parent
    out_dir.mkdir(parents=True, exist_ok=True)
    conv_path = out_dir / "config_convention.json"

    print("=" * 72)
    print("step 1/2  拟合构型约定（证据不足的字母写 null，不写占位规则）")
    print("=" * 72)
    if args.convention:
        # 用现成的约定（不重新拟合 ⇒ 不会覆盖数据目录里脚本产出的那份）
        conv_path = Path(args.convention)
        if not conv_path.exists():
            print(f"no convention file: {conv_path}", file=sys.stderr)
            return 2
        print("=" * 72)
        print("step 1/2  用现成的约定文件（不重新拟合）")
        print("=" * 72)
        print(f"约定文件：{conv_path}")
    else:
        # 拟合器在 Rust 里（`rgx kin cfit`）：同一套 `LetterRule` 类型不该有两份实现。
        cmd1 = [
            args.rgx,
            "kin",
            "cfit",
            "--in",
            str(samples),
            "--allow-partial",
            "--out",
            str(conv_path),
        ]
        if args.equiv:
            cmd1 += ["--equiv", args.equiv]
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
    ]
    if args.equiv:
        cmd2 += ["--equiv", args.equiv]
    else:
        cmd2 += ["--model", args.model]
    cmd2 += [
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
    matched_equiv = rep.get("matched_equiv")
    print(f"样本 {n}；支命中 {found}")
    # 按组（id 前缀）拆分：批量对拍时能一眼看出「哪一组不过」
    groups: dict[str, list[dict]] = {}
    for row in rep.get("rows", []):
        gid = str(row.get("id", "?"))
        gname = gid.split("_")[0] if "_" in gid else "other"
        groups.setdefault(gname, []).append(row)
    if len(groups) > 1:
        print("  按组（id 前缀）：")
        for gname, grows in groups.items():
            gok = sum(1 for r in grows if (r.get("model_pos_err_mm") is not None
                    and r["model_pos_err_mm"] <= 0.05 and r.get("model_ori_err_deg") is not None
                    and r["model_ori_err_deg"] <= 0.01))
            gstrict = sum(1 for r in grows if (r.get("joint_err_deg") is not None
                    and r["joint_err_deg"] <= 1.0))
            print(f"     {gname:10} n={len(grows):5}  模型自检过门 {gok:5}  关节一致(严格) {gstrict:5}")
    print(f"解一致（严格口径）{matched}/{n} = {rate * 100:.1f}%")
    if matched_equiv is not None:
        print(f"解一致（**等价类口径**，门禁按此判）{matched_equiv}/{n} = {matched_equiv / n * 100:.1f}%")
    print(f"约定：{rep.get('convention')}")

    print()
    print("=" * 72)
    print("收口判据")
    print("=" * 72)
    # 门禁按**等价类口径**判（owner 2026-11-28 拍板，方案 A）；严格口径与歧义上限同时报出。
    # --model-only：只算了 FK 精度，G3.1 ②（选解一致率）**没算** ⇒ 别拿 0/51 报错。
    if rep.get("model_only"):
        model_ok = rep.get("model_ok", 0)
        model_ori_ok = rep.get("model_ori_ok", 0)
        known = rep.get("model_known", 0)
        print(
            f"（--model-only：本次只算 FK 精度 ⇒ G3.1 ② 的选解一致率**没算**）"
        )
        print(
            f"G3.1 ①（FK 精度）：位置过门 {model_ok}/{known}（≤0.05mm）、"
            f"姿态过门 {model_ori_ok}/{known}（≤0.01°）"
            + ("⇒ **全部过门**" if known and model_ok == known and model_ori_ok == known else "⇒ 未全过")
        )
        print("  ⇒ 要 G3.1 ② 的数，去掉 --model-only 再跑一遍。")
        return 0
    equiv = matched_equiv if matched_equiv is not None else matched
    oracle_max = rep.get("oracle_joint_err_max_deg")
    oracle_equiv_max = rep.get("oracle_joint_err_equiv_max_deg")
    print(
        f"G3.1 ②（IK 选解一致率，门槛 {args.min_rate * 100:.0f}%）："
        f"等价类 {equiv}/{n} = {equiv / n * 100:.1f}%"
        f"｜严格 {matched}/{n} = {rate * 100:.1f}%"
        + (f"｜歧义上限(oracle) 残差最大 {oracle_max:.2f}°" if oracle_max is not None else "")
        + (f"（等价类口径 {oracle_equiv_max:.2f}°）" if oracle_equiv_max is not None else "")
    )
    if equiv < n * args.min_rate:
        gap = n * args.min_rate - equiv
        print(f"  ⇒ 等价类口径差 {gap:.1f} 条未达标。分诊：")
        if found - matched > 0:
            print(
                f"     - 支命中 {found} 但解一致 {matched}：差 {found - matched} 条是**支内多解择一**问题"
                "（约定没问题，是我们在同支里挑错了那个解）"
            )
        print("     - 若支命中本身就低：约定规则或 IK 完备性二选一")
        print("       · 约定 ⇒ 需要更多反类样本（尤其 T/B 的 B 样本；语义锚点实验见 handoff §十四.2）")
        print("       · IK 完备性 ⇒ 加大 --max-seeds 再跑一遍对比（等价类 oracle 可证覆盖是否够）")
    else:
        print(
            "  ⇒ 等价类口径已达门槛。**但 G3.1 ①（1000 点独立对拍）仍未闭合**："
            "现有样本全部参与拟合 ⇒ 自检是样本内的 ⇒ 需要独立点（scripts/gen_bulk_poses.py 已备料）。"
        )
        print("  ⇒ 写进 G3.1 判据表时，请把「严格口径 + 机器歧义上限」一并附上。")
    if unknown:
        print(f"  注意：{unknown} 未辨识 ⇒ 相关结论只在**已知字母**上成立。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
