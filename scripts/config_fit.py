#!/usr/bin/env python3
"""FANUC 构型约定拟合（issue #2，G3.1「选解一致率」的前置，docs/config.md §3/§5）。

输入 = S4 采到的 **(关节角, 构型串)** 监督信号 JSONL（每行至少要有 `j_deg`[6] 与
`cfg`）。输出 = 一份约定 JSON（`rgx_kin::config::ConfigConvention::from_json` 的格式）
+ 拟合体检报告。

**为什么要有这个脚本**：约定是「每个字母由哪个关节轴的值决定」，而这条轴**不固定**：
有的机器 F/N 跟 J1 走，有的跟 J5 走（2026-11-27 实测那台是 J5）。人眼看 42 行表会
既漏掉「这个轴其实是 J5」，又会把「只有一个 D 样本，任何规则都能拟合它」当成证据。

拟合的形状（与 `ConfigConvention` 一致）：每个字母一条规则 `axis > threshold ⇒ 正支`。

纪律：

- **推不出来的参数就说推不出来**：某个字母在数据里只有一类 ⇒ 该字母的规则**不可辨识**
  （需要反类的样本）；只有 1~2 个反类样本 ⇒ 拟合出来的规则**证据不足**（任何规则都能
  隔离它），报告里点名要补哪些样本。
- **只写拟合得出来的**：输出 JSON 里 `calibrated` 只有在「三个字母都辨识得出来、且
  一致率 100%、且 turn 参数有样本支撑」时才为 true——「已校准」是需要证据的断言。
- **turn 单独看**：没有 |J| ≥ 360° 的样本 ⇒ turn 参数拟合不出来（不影响选支：
  选支只比三个字母）。
- **只读输入、输出写同目录**：语料与拟合产物留在 `D:\\roboguide-rust-data\\`（永不入库）。

Usage:
  python scripts/config_fit.py --in D:\\roboguide-rust-data\\kin_calib\\kin_calib.jsonl \
      --out D:\\roboguide-rust-data\\kin_calib\\config_convention.json
  python scripts/config_fit.py --in <file> --report-only
"""

import argparse
import json
import sys
from pathlib import Path

EPS = 1e-6
LETTERS = (("front", "F", "N"), ("up", "U", "D"), ("top", "T", "B"))


def parse_cfg(text):
    """'N U T, 0, 0, 0' -> ((front, up, top) as bools, (turn_j1, turn_j4, turn_j6))。"""
    parts = [p.strip() for p in text.split(",")]
    arms = parts[0].split()
    if len(arms) != 3:
        raise ValueError(f"bad cfg arms: {text!r}")
    turns = [int(p) for p in parts[1:4]]
    if len(turns) != 3:
        raise ValueError(f"bad cfg turns: {text!r}")
    return (arms[0].upper() == "F", arms[1].upper() == "U", arms[2].upper() == "T"), turns


def load_rows(path):
    rows = []
    with open(path, encoding="utf-8") as fh:
        for lineno, line in enumerate(fh, 1):
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise SystemExit(f"{path}:{lineno}: not JSON: {exc}")
            if "j_deg" not in obj or "cfg" not in obj:
                raise SystemExit(f"{path}:{lineno}: needs j_deg and cfg")
            j = obj["j_deg"]
            if not isinstance(j, list) or len(j) != 6:
                raise SystemExit(f"{path}:{lineno}: j_deg must have 6 numbers")
            letters, turns = parse_cfg(obj["cfg"])
            rows.append(
                {
                    "id": obj.get("id", f"line{lineno}"),
                    "j": [float(v) for v in j],
                    "letters": letters,
                    "turns": turns,
                    "xyzwpr": obj.get("xyzwpr_f2"),
                    "arrived": obj.get("arrived"),
                }
            )
    if not rows:
        raise SystemExit(f"{path}: no rows")
    return rows


def fit_letter(rows, letter_idx, pos_label, neg_label):
    """给一个字母找最好的 `axis > threshold ⇒ 正支` 规则。

    返回 (rule or None, report)：
    report 里含 agreement、两类样本数、证据强度（evidence）与不可辨识的原因。
    """
    pos = [r for r in rows if r["letters"][letter_idx]]
    neg = [r for r in rows if not r["letters"][letter_idx]]
    if not pos or not neg:
        return None, {
            "identifiable": False,
            "reason": (
                f"数据里只有 {pos_label if pos else neg_label} 一类"
                f"（{len(pos)}/{len(neg)}）——规则不可辨识，需要反类样本"
            ),
            "pos_count": len(pos),
            "neg_count": len(neg),
        }
    # 候选阈值：每个观测值与它的左右邻居
    values = sorted({r["j"][a] for r in rows for a in range(6)})
    thresholds = set()
    for v in values:
        thresholds.update({v - 1e-3, v, v + 1e-3})
    best = None
    for axis in range(6):
        for thr in sorted(thresholds):
            agree = 0
            for r in rows:
                want = r["letters"][letter_idx]
                got = r["j"][axis] > thr
                agree += 1 if want == got else 0
            if best is None or agree > best[0]:
                best = (agree, axis, thr)
    agree, axis, thr = best
    minority = min(len(pos), len(neg))
    evidence = "strong" if minority >= 3 else ("weak" if minority >= 2 else "insufficient")
    # 一致率与“规则是否把样本分成两类”都要报：把所有样本归到一支的规则不算拟合
    pred_pos = sum(1 for r in rows if r["j"][axis] > thr)
    degenerate = pred_pos == len(rows) or pred_pos == 0
    return {"axis": axis + 1, "threshold": thr}, {
        "identifiable": True,
        "agreement": f"{agree}/{len(rows)}",
        "agree_count": agree,
        "pos_count": len(pos),
        "neg_count": len(neg),
        "minority_class": neg_label if len(neg) <= len(pos) else pos_label,
        "minority_count": minority,
        "evidence": evidence,
        "degenerate": degenerate,
        "predicted_pos": pred_pos,
    }


def fit_turns(rows):
    """turn_zero_deg / turn_sign：只有 |j| ≥ 360° 的样本才定得出来。"""
    axes = {0: 0, 3: 1, 5: 2}  # J1 → turns[0], J4 → turns[1], J6 → turns[2]
    zero = [0.0] * 6
    determined = [False] * 6
    sign = 1.0
    sign_determined = False
    evidence = {}
    for axis, t_idx in axes.items():
        lo = hi = None
        seen = 0
        for r in rows:
            v = r["j"][axis]
            if abs(v) < 360.0 - EPS:
                continue
            seen += 1
            t = r["turns"][t_idx]
            a = v - 360.0 * (t + 1)
            b = v - 360.0 * t
            lo = a if lo is None else max(lo, a)
            hi = b if hi is None else min(hi, b)
        evidence[f"J{axis + 1}"] = {"samples": seen}
        if seen and lo is not None and lo <= hi:
            zero[axis] = (lo + hi) / 2.0
            determined[axis] = True
            sign_determined = True
        elif seen:
            evidence[f"J{axis + 1}"]["conflict"] = "no zero fits all samples"
    for axis, t_idx in axes.items():
        for r in rows:
            v = r["j"][axis]
            if abs(v) < 360.0 - EPS:
                continue
            t = r["turns"][t_idx]
            base = int(round((v - zero[axis]) / 360.0))
            if base == t:
                sign = 1.0
            elif base == -t:
                sign = -1.0
            else:
                continue
            sign_determined = True
            break
        if sign_determined:
            break
    return zero, determined, sign, sign_determined, evidence


def derive(j, rules):
    letters = tuple(rules[name]["axis_index"] is not None and j[rules[name]["axis_index"]] > rules[name]["threshold"] for name, _, _ in LETTERS)
    turns = []
    for axis in (0, 3, 5):
        raw = int(round((j[axis] - rules["turn_zero_deg"][axis]) / 360.0))
        turns.append(raw if rules["turn_sign"] >= 0 else -raw)
    return letters, turns


def main():
    ap = argparse.ArgumentParser(description="fit a FANUC config convention from (j_deg, cfg) samples")
    ap.add_argument("--in", dest="inp", required=True, help="JSONL with j_deg + cfg")
    ap.add_argument("--out", dest="out", help="convention JSON to write")
    ap.add_argument("--report-only", action="store_true", help="print the report, write nothing")
    ap.add_argument(
        "--allow-partial",
        action="store_true",
        help="即使还有字母不可辨识/证据不足也写出约定文件（带 _evidence 标记，calibrated 仍为 false）",
    )
    args = ap.parse_args()

    rows = load_rows(Path(args.inp))
    total = len(rows)
    print(f"source: {args.inp}")
    print(f"rows: {total}  (arrived={sum(1 for r in rows if r.get('arrived'))}/{total})")

    rules = {}
    reports = {}
    print("\n--- 逐字母拟合（规则形状：axis > threshold ⇒ 正支） ---")
    for idx, (name, pos_label, neg_label) in enumerate(LETTERS):
        rule, rep = fit_letter(rows, idx, pos_label, neg_label)
        rules[name] = rule
        reports[name] = rep
        if rule is None:
            print(f"{name:6} 不可辨识：{rep['reason']}")
        else:
            print(
                f"{name:6} ← J{rule['axis']} > {rule['threshold']:g}   "
                f"一致率 {rep['agreement']}  "
                f"({pos_label} {rep['pos_count']} / {neg_label} {rep['neg_count']})  "
                f"证据={rep['evidence']}"
                + ("  ⚠ 退化成「全归一支」" if rep["degenerate"] else "")
            )

    zero, zero_det, turn_sign, turn_sign_ok, turn_ev = fit_turns(rows)
    print("\n--- turn（整圈标签） ---")
    print(f"turn_zero_deg = {zero}  determined={zero_det}")
    print(f"turn_sign     = {turn_sign}  determined={turn_sign_ok}  {turn_ev}")

    # 一致率：用拟合出的规则复核每条样本（**逐字母**报：一个字母不可辨识不应把整行打成不一致）
    eval_rules = {}
    for name, _, _ in LETTERS:
        r = rules[name]
        eval_rules[name] = (
            {"axis_index": r["axis"] - 1, "threshold": r["threshold"]}
            if (r and not reports[name]["degenerate"])
            else None
        )
    per_letter = {}
    for idx, (name, _, _) in enumerate(LETTERS):
        rule = eval_rules[name]
        if rule is None:
            per_letter[name] = None
            continue
        agree = 0
        for r in rows:
            got = r["j"][rule["axis_index"]] > rule["threshold"]
            agree += 1 if got == r["letters"][idx] else 0
        per_letter[name] = agree
    branch_ok = sum(1 for r in rows if all(
        eval_rules[name] is None
        or (r["j"][eval_rules[name]["axis_index"]] > eval_rules[name]["threshold"]) == r["letters"][idx]
        for idx, (name, _, _) in enumerate(LETTERS)
    ))
    turn_ok = sum(1 for r in rows if r["turns"] == [
        int(round((r["j"][a] - zero[a]) / 360.0)) * (1 if turn_sign >= 0 else -1)
        for a in (0, 3, 5)
    ])
    print("\n--- 一致率（拟合规则 vs 控制器 cfg） ---")
    for name, _, _ in LETTERS:
        v = per_letter[name]
        print(f"{name:6} = {v if v is None else f'{v}/{total}'}"
              + ("（规则不可用：不可辨识或退化）" if v is None else ""))
    print(f"branch(全部已拟合字母) = {branch_ok}/{total}")
    print(f"turn (J1/J4/J6) = {turn_ok}/{total}")
    mismatches = []
    for r in rows:
        derived = []
        for idx, (name, _, _) in enumerate(LETTERS):
            rule = eval_rules[name]
            derived.append(
                "?" if rule is None
                else ("F" if r["j"][rule["axis_index"]] > rule["threshold"] else "N")
            )
        controller = [
            "F" if r["letters"][0] else "N",
            "U" if r["letters"][1] else "D",
            "T" if r["letters"][2] else "B",
        ]
        if "?" not in derived:
            continue
        mismatches.append(
            {
                "id": r["id"],
                "j_deg": [round(v, 3) for v in r["j"]],
                "derived": "".join(derived),
                "controller": "".join(controller),
            }
        )
    if mismatches:
        print(f"含未拟合字母的样本 {len(mismatches)} 条（前 10，仅供参考）：")
        for m in mismatches[:10]:
            print(f"  {m['id']}: derived {m['derived']} vs controller {m['controller']}  j={m['j_deg']}")

    # 结论 + 还要什么样本
    need = []
    for name, pos_label, neg_label in LETTERS:
        rep = reports[name]
        if not rep["identifiable"]:
            need.append(f"{name}（{pos_label}/{neg_label}）：数据里只有一类，需要反类样本")
        elif rep["evidence"] == "insufficient":
            need.append(
                f"{name}：只有 {rep['minority_count']} 个 {rep['minority_class']} 样本 —— "
                f"任何规则都能隔离它，证据不足，需要更多反类样本"
            )
        elif rep["evidence"] == "weak":
            need.append(f"{name}：反类样本只有 {rep['minority_count']} 个，建议补到 ≥3")
    if not all(zero_det):
        need.append("turn_zero_deg / turn_sign：需要 |J| ≥ 360° 的整圈样本（选支不依赖它，但 turn 标签依赖）")

    calibrated = (
        all(reports[n]["identifiable"] for n, _, _ in LETTERS)
        and all(reports[n]["agree_count"] == total for n, _, _ in LETTERS)
        and not any(reports[n]["degenerate"] for n, _, _ in LETTERS)
        and all(reports[n]["evidence"] == "strong" for n, _, _ in LETTERS)
        and all(zero_det)
        and turn_sign_ok
    )

    print("\n--- 结论 ---")
    if calibrated:
        print("calibrated = true：三个字母都辨识得出来、100% 复现控制器 cfg、证据充分。")
    else:
        print("calibrated = false：还有字母不可辨识/证据不足（或缺 turn 样本）——")
        print("约定文件里**不要**写 \"calibrated\": true。")
        print("还差：")
        for n in need:
            print(f"  - {n}")
    if not args.report_only and args.out:
        if not calibrated and not args.allow_partial:
            print("\n不出文件：还有字母不可辨识/证据不足——一份半成品的约定拿去选支会得到"
                  "「看起来像结论」的错误结果（--allow-partial 可强制出一份带标记的探索用文件）。")
            return 0
        payload = {
            "front": rules["front"] or {"axis": 1, "threshold": 0.0},
            "up": rules["up"] or {"axis": 3, "threshold": 0.0},
            "top": rules["top"] or {"axis": 5, "threshold": 0.0},
            "turn_zero_deg": zero,
            "turn_sign": turn_sign,
            "calibrated": calibrated,
            "_evidence": {
                name: {
                    "agreement": reports[name].get("agreement"),
                    "evidence": reports[name].get("evidence"),
                    "identifiable": reports[name]["identifiable"],
                    "degenerate": reports[name].get("degenerate", False),
                }
                for name, _, _ in LETTERS
            },
        }
        out = Path(args.out)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"\nwrote {out}")
    elif not args.report_only:
        print("\n(--out 未给：只出报告，没写文件)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
