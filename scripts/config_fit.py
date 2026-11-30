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

# Windows GBK 控制台打不出报告里的 ⚠/→ 等字符会 UnicodeEncodeError 直接崩
# （2026-11-28 实测在 main() 的警告 print 上炸）⇒ 统一 UTF-8 输出。
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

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
            # cfg 字段两形态都收：selrate 的 schema 是 "cfg"，采集脚本历史产物写
            # "xyzwpr_f2_config"（runbook §0.② 直接喂 kin_calib_51poses.jsonl）。
            cfg_text = obj.get("cfg") if obj.get("cfg") is not None else obj.get("xyzwpr_f2_config")
            if "j_deg" not in obj or cfg_text is None:
                raise SystemExit(f"{path}:{lineno}: needs j_deg and cfg (或 xyzwpr_f2_config)")
            j = obj["j_deg"]
            if not isinstance(j, list) or len(j) != 6:
                raise SystemExit(f"{path}:{lineno}: j_deg must have 6 numbers")
            letters, turns = parse_cfg(cfg_text)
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


def fit_letter(rows, letter_idx, pos_label, neg_label, try_geometry=False):
    """给一个字母找最好的 `axis > threshold ⇒ 正支` 规则。

    返回 (rule or None, report)：
    report 里含 agreement、两类样本数、证据强度（evidence）与不可辨识的原因。
    """
    pos = [r for r in rows if r["letters"][letter_idx]]
    neg = [r for r in rows if not r["letters"][letter_idx]]
    # **机构量优先**（只对 U/D）：本机 J5 轴恒水平 ⇒ FANUC 的「J5 朝上/朝下」是退化的 ⇒
    # U/D 只能来自**臂的折叠方向** ⇒ 试「有效肘角的符号」（阈值 = 结构零 ⇒ 零拟合参数
    # ⇒ 留出天然成立；见 docs/handoff-2026-11-28.md §十四.2）。
    if try_geometry and pos and neg:
        geo_rule = {"quantity": "elbow_angle_deg", "threshold": 0.0}
        agree = 0
        usable = True
        for r in rows:
            v = rule_value(geo_rule, r)
            if v != v:  # NaN ⇒ 模型没给这个量
                usable = False
                break
            agree += 1 if (v > 0) == r["letters"][letter_idx] else 0
        if usable and agree == len(rows):
            minority = min(len(pos), len(neg))
            evidence = "strong" if minority >= 3 else ("weak" if minority >= 2 else "insufficient")
            return geo_rule, {
                "identifiable": True,
                "agreement": f"{agree}/{len(rows)}",
                "agree_count": agree,
                "pos_count": len(pos),
                "neg_count": len(neg),
                "minority_class": neg_label if len(neg) <= len(pos) else pos_label,
                "minority_count": minority,
                "evidence": evidence,
                "degenerate": False,
                "predicted_pos": len(pos),
                "geometry": "elbow_angle_deg（有效肘角的符号；阈值 0 = 结构零 ⇒ 零拟合参数）",
            }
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


def fit_composite(rows, letter_idx):
    """两个轴的带符号和：`g1·jA + g2·jB > threshold ⇒ 正支`。

    单轴规则解释不了时用（实测那台的 U/D 就是这种：j2 与 j3 都要看）。
    返回 (rule or None, report)
    """
    best = None
    for a in range(6):
        for b in range(a + 1, 6):
            for g1 in (1.0, -1.0):
                for g2 in (1.0, -1.0):
                    values = sorted({g1 * r["j"][a] + g2 * r["j"][b] for r in rows})
                    cands = set()
                    for v in values:
                        cands.update({v - 1e-3, v, v + 1e-3})
                    for thr in sorted(cands):
                        agree = 0
                        for r in rows:
                            s = g1 * r["j"][a] + g2 * r["j"][b]
                            agree += 1 if (s > thr) == r["letters"][letter_idx] else 0
                        if best is None or agree > best[0]:
                            best = (agree, a, b, g1, g2, thr)
    agree, a, b, g1, g2, thr = best
    total = len(rows)
    if agree != total:
        return None, {"agreement": f"{agree}/{total}", "agree_count": agree}
    # 可行阈值区间（给「余量」用）
    lo = None
    hi = None
    for r in rows:
        s = g1 * r["j"][a] + g2 * r["j"][b]
        want = r["letters"][letter_idx]
        if want:
            lo = s if lo is None else min(lo, s)
        else:
            hi = s if hi is None else max(hi, s)
    return (
        {"terms": [[a + 1, g1], [b + 1, g2]], "threshold": thr},
        {
            "agreement": f"{agree}/{total}",
            "agree_count": agree,
            "positive_min": lo,
            "negative_max": hi,
            "margin_deg": (lo - hi) if (lo is not None and hi is not None) else None,
            "pos_count": sum(1 for r in rows if r["letters"][letter_idx]),
            "neg_count": sum(1 for r in rows if not r["letters"][letter_idx]),
            "minority_count": min(
                sum(1 for r in rows if r["letters"][letter_idx]),
                sum(1 for r in rows if not r["letters"][letter_idx]),
            ),
            "minority_class": "反类",
            "identifiable": True,
            "degenerate": False,
            "evidence": "strong",
        },
    )


def fit_turn_order(rows):
    """turn 三位数分别对应哪个轴？用 turn≠0 的样本排出来。

    返回 (order or None, evidence)：order = (axis_for_slot1, axis_for_slot2, axis_for_slot3)
    （0-based）。样本只含 turn=0 时无信息 ⇒ None。
    """
    axes = (0, 3, 5)  # J1 / J4 / J6 是仅有的三个带 turn 的轴
    informative = [
        r
        for r in rows
        if any(r["turns"][i] != 0 for i in range(3))
    ]
    if not informative:
        return None, {"informative_samples": 0}
    results = []
    import itertools

    for perm in itertools.permutations(axes):
        ok = True
        for r in informative:
            for slot, axis in enumerate(perm):
                expected = int(round(r["j"][axis] / 360.0))
                if r["turns"][slot] != expected:
                    ok = False
                    break
            if not ok:
                break
        results.append((ok, perm))
    good = [p for ok, p in results if ok]
    detail = {
        "informative_samples": len(informative),
        "candidates": {
            "J1/J4/J6".replace("/", ","): [a + 1 for a in p] for ok, p in results
        },
    }
    if not good:
        return None, detail
    if len(good) > 1:
        detail["ambiguous"] = [[a + 1 for a in p] for p in good]
    return good[0], detail


def fit_turns(rows):
    """turn_zero_deg / turn_sign：用 **turn≠0 的样本**定（不要求 |j| ≥ 360°）。

    该机型限位内到不了 |J| ≥ 360°（虚拟 J4=±190 / J6=±360），所以 turn 标签只能靠
    这些「小于一圈但 turn 非零」的观测钉住：turn = round((j - zero)/360) ⇒ zero 落在一个
    可行区间里（报区间，不报单点）。
    """
    axes = {0: 0, 3: 1, 5: 2}  # J1 → turns[0], J4 → turns[1], J6 → turns[2]
    zero = [0.0] * 6
    feasible = {}
    determined = [False] * 6
    sign = 1.0
    sign_determined = False
    for axis, t_idx in axes.items():
        lo = hi = None
        seen = 0
        for r in rows:
            t = r["turns"][t_idx]
            v = r["j"][axis]
            if t == 0 and abs(v) < 180.0:
                continue  # 不提供约束
            seen += 1
            # turn = round((v - zero)/360) = t ⇒ (v-zero)/360 ∈ [t-0.5, t+0.5)
            a = v - 360.0 * (t + 0.5)
            b = v - 360.0 * (t - 0.5)
            lo = a if lo is None else max(lo, a)
            hi = b if hi is None else min(hi, b)
        feasible[axis] = (lo, hi, seen)
        if seen and lo is not None and lo <= hi:
            # 可行区间里优先取 0（最简约定）；0 不在区间时取中点，并如实报区间
            zero[axis] = 0.0 if lo < 0.0 <= hi else (lo + hi) / 2.0
            determined[axis] = True
    # turn_sign：用 turn≠0 的样本反推
    for axis, t_idx in axes.items():
        for r in rows:
            t = r["turns"][t_idx]
            v = r["j"][axis]
            if t == 0:
                continue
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
    return zero, determined, sign, sign_determined, feasible


def derive(j, rules):
    letters = tuple(rules[name]["axis_index"] is not None and j[rules[name]["axis_index"]] > rules[name]["threshold"] for name, _, _ in LETTERS)
    turns = []
    for axis in (0, 3, 5):
        raw = int(round((j[axis] - rules["turn_zero_deg"][axis]) / 360.0))
        turns.append(raw if rules["turn_sign"] >= 0 else -raw)
    return letters, turns


def split_holdout(rows, frac):
    """分层留出：每个字母的少数类先各留若干条，再按比例留多数类。

    为什么要分层：U/D 只有 3 个 D 样本，随机留出会把少数类全留走 ⇒ 训练集里再也拟合不出
    规则，留出验证就变成自欺欺人。
    """
    if frac <= 0:
        return rows, []
    hold = set()
    for idx in range(3):
        pos = [i for i, r in enumerate(rows) if r["letters"][idx]]
        neg = [i for i, r in enumerate(rows) if not r["letters"][idx]]
        minority = pos if len(pos) <= len(neg) else neg
        if not minority:
            continue
        k = max(1, round(len(minority) * frac))
        step = max(1, len(minority) // k)
        for j in range(k):
            hold.add(minority[min(j * step, len(minority) - 1)])
    rest = [i for i in range(len(rows)) if i not in hold]
    k = max(0, round(len(rest) * frac))
    if k:
        step = max(1, len(rest) // k)
        for j in range(k):
            hold.add(rest[min(j * step, len(rest) - 1)])
    train = [rows[i] for i in range(len(rows)) if i not in hold]
    test = [rows[i] for i in sorted(hold)]
    return train, test


def rule_value(rule, row):
    """规则的左端值。

    - 单轴 = j[axis]；复合 = Σ gain·j[axis]；
    - **几何量**（`quantity`）= 模型给该样本算的机构量（如 `elbow_angle_deg`）。

    `row` 是样本字典（要带 `j`，几何量形式还要带 `geo`）。
    """
    if "quantity" in rule:
        geo = row.get("geo") or {}
        return float(geo.get(rule["quantity"], float("nan")))
    j = row["j"]
    if "terms" in rule:
        return sum(g * j[a - 1] for a, g in rule["terms"])
    return j[rule["axis"] - 1]


def rule_text(rule):
    if "quantity" in rule:
        return f"{rule['quantity']} > {rule['threshold']:g}（机构量，零拟合参数）"
    if "terms" in rule:
        parts = " + ".join(f"{'+' if g > 0 else '-'} J{a}" for a, g in rule["terms"])
        return f"({parts}) > {rule['threshold']:g}"
    return f"J{rule['axis']} > {rule['threshold']:g}"


def main():
    ap = argparse.ArgumentParser(description="fit a FANUC config convention from (j_deg, cfg) samples")
    ap.add_argument("--in", dest="inp", required=True, help="JSONL with j_deg + cfg")
    ap.add_argument("--out", dest="out", help="convention JSON to write")
    ap.add_argument("--report-only", action="store_true", help="print the report, write nothing")
    ap.add_argument(
        "--model",
        default=None,
        help="等效模型 JSON（给了才试「机构量」形式的规则：U/D = 有效肘角的符号 ⇒ 零拟合参数 ⇒ 留出天然成立）",
    )
    ap.add_argument(
        "--holdout",
        type=float,
        default=0.2,
        help="留出验证比例（0..0.5；0 = 不做）；分层留出，见 split_holdout",
    )
    ap.add_argument(
        "--allow-partial",
        action="store_true",
        help="即使还有字母不可辨识/证据不足也写出约定文件（带 _evidence 标记，calibrated 仍为 false）",
    )
    args = ap.parse_args()
    holdout_frac = max(0.0, min(0.5, args.holdout))

    rows = load_rows(Path(args.inp))
    # 机构量（若给了模型）：给每行算一次有效肘角 ⇒ U/D 可以用「几何量规则」而不是拟合阈值。
    if args.model:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import gen_bulk_poses as gbp

        gm = gbp.Equiv(json.loads(Path(args.model).read_text(encoding="utf-8")))
        for r in rows:
            r["geo"] = {"elbow_angle_deg": gm.elbow_angle_deg(r["j"])}
        print(f"机构量：已按 {args.model} 算好（elbow_angle_deg）")
    total = len(rows)
    print(f"source: {args.inp}")
    print(f"rows: {total}  (arrived={sum(1 for r in rows if r.get('arrived'))}/{total})")

    rules = {}
    reports = {}
    print("\n--- 逐字母拟合（规则：单轴 axis > threshold；解释不了就试两轴带符号和） ---")
    for idx, (name, pos_label, neg_label) in enumerate(LETTERS):
        rule, rep = fit_letter(rows, idx, pos_label, neg_label, try_geometry=(idx == 1))
        if rule is not None and rep["agree_count"] != len(rows):
            # 单轴解释不了 ⇒ 试复合规则（j2 与 j3 都要看的那种）
            comp, crep = fit_composite(rows, idx)
            if comp is not None:
                srep = rep
                rule = comp
                rep = dict(crep)
                for key in ("pos_count", "neg_count", "evidence", "identifiable"):
                    if key in srep:
                        rep[key] = srep[key]
                # 证据强度：反类样本少 ⇒ 不算 strong（单靠 1 个反类样本谁都能拟合）
                minority = min(rep["pos_count"], rep["neg_count"])
                rep["minority_count"] = minority
                rep["evidence"] = "strong" if minority >= 3 else ("weak" if minority == 2 else "insufficient")
                rep["kind"] = "composite"
            else:
                rep["kind"] = "single-axis"
        elif rule is not None:
            rep["kind"] = "single-axis"
        rules[name] = rule
        reports[name] = rep
        if rule is None:
            print(f"{name:6} 不可辨识：{rep.get('reason')}")
        else:
            extra = ""
            if rep.get("margin_deg") is not None:
                extra = f"  余量={rep['margin_deg']:.1f}°"
            usable = rep.get("evidence") in ("strong", "weak") and not rep.get("degenerate")
            print(
                f"{name:6} ← {rule_text(rule)}   "
                f"一致率 {rep['agreement']}  "
                f"({pos_label} {rep['pos_count']} / {neg_label} {rep['neg_count']})  "
                f"证据={rep['evidence']}"
                + extra
                + ("" if usable else "  ⚠ 证据不足/退化 ⇒ 这条规则**不可用**")
            )

    # ---- 留出验证：训练集拟合 ⇒ 留出集评估（防过拟合）----
    holdout = {}
    if holdout_frac > 0:
        train, test = split_holdout(rows, holdout_frac)
        if test:
            print(f"--- 留出验证（train {len(train)} / test {len(test)}）---")
            for idx, (name, _pos, _neg) in enumerate(LETTERS):
                rule, rep = fit_letter(train, idx, _pos, _neg, try_geometry=(idx == 1))
                if rule is not None and rep["agree_count"] != len(train):
                    comp, _crep = fit_composite(train, idx)
                    if comp is not None:
                        rule = comp
                if rule is None:
                    print(f"{name:6} 留出：训练集就没拟合出来（不可辨识）")
                    continue
                agree = sum(
                    1
                    for r in test
                    if (rule_value(rule, r) > rule["threshold"]) == r["letters"][idx]
                )
                minority = min(
                    sum(1 for r in test if r["letters"][idx]),
                    sum(1 for r in test if not r["letters"][idx]),
                )
                caveat = "  ⚠ 留出集里少数类只有 %d 条 ⇒ 置信度很低" % minority if minority < 3 else ""
                print(f"{name:6} 留出一致率 {agree}/{len(test)}  规则 {rule_text(rule)}{caveat}")
                holdout[name] = (agree, len(test))

    order, order_ev = fit_turn_order(rows)
    zero, zero_det, turn_sign, turn_sign_ok, turn_feasible = fit_turns(rows)
    print("\n--- turn（整圈标签） ---")
    if order is None:
        print(f"轴序：定不了（{order_ev.get('informative_samples')} 个 turn≠0 的样本）")
    else:
        print(f"轴序：turn 三位 ← " + " / ".join(f"J{a + 1}" for a in order) + "（唯一自洽排列）")
    print(f"turn_zero_deg = {zero}  determined={zero_det}")
    for axis, (lo, hi, seen) in turn_feasible.items():
        if lo is not None:
            print(f"  J{axis + 1}: 可行零点区间 ({lo:.1f}, {hi:.1f}]（{seen} 个样本）")
    print(f"turn_sign     = {turn_sign}  determined={turn_sign_ok}")

    # 一致率：用拟合出的规则复核每条样本（**逐字母**报：一个字母不可辨识不应把整行打成不一致）
    eval_rules = {}
    for name, _, _ in LETTERS:
        r = rules[name]
        eval_rules[name] = r if (r and not reports[name].get("degenerate")) else None
    per_letter = {}
    for idx, (name, _, _) in enumerate(LETTERS):
        rule = eval_rules[name]
        if rule is None:
            per_letter[name] = None
            continue
        agree = 0
        for r in rows:
            got = rule_value(rule, r) > rule["threshold"]
            agree += 1 if got == r["letters"][idx] else 0
        per_letter[name] = agree
    branch_ok = sum(
        1
        for r in rows
        if all(
            eval_rules[name] is None
            or (rule_value(eval_rules[name], r) > eval_rules[name]["threshold"])
            == r["letters"][idx]
            for idx, (name, _, _) in enumerate(LETTERS)
        )
    )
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
                "?" if rule is None else ("F" if rule_value(rule, r) > rule["threshold"] else "N")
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
        elif rep.get("evidence") == "insufficient":
            need.append(
                f"{name}：只有 {rep['minority_count']} 个 {rep['minority_class']} 样本 —— "
                f"任何规则都能隔离它，证据不足，需要更多反类样本"
            )
        elif rep.get("evidence") == "weak":
            need.append(f"{name}：反类样本只有 {rep['minority_count']} 个，建议补到 ≥3")
    if not all(zero_det):
        undetermined_axes = [f"J{i + 1}" for i, d in enumerate(zero_det) if not d]
        need.append(
            "turn 零点："
            + "、".join(undetermined_axes)
            + " 没有 turn≠0 的样本 ⇒ 零点不可辨识（该轴所有观测都是 turn 0，对标签无影响）；"
            "该机型限位内到不了 |J| ≥ 360°，不必强求"
        )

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
        # **证据不足的字母写 null**（未辨识 ⇒ 不参与支比较），不写占位规则：
        # 真机基线分里约 24/51 行就死于「占位规则把解误标成 B，而请求支是 T」。
        def usable(name):
            rep = reports[name]
            if not (
                rep.get("identifiable")
                and rep.get("evidence") in ("strong", "weak")
                and not rep.get("degenerate")
                and rep.get("agree_count") == len(rows)
            ):
                return False
            # 留出验证不通过 ⇒ 该规则**不泛化** ⇒ 不许写进约定（宁可写 null）
            ho = holdout.get(name)
            if ho is not None and ho[0] != ho[1]:
                print(f"  ! {name}：留出 {ho[0]}/{ho[1]} ⇒ 规则不泛化 ⇒ 约定里写 null")
                return False
            return True

        # 死区半宽（docs/config.md §5）：F/N 这类「阈值正好在 0」的字母在
        # J5 ≈ 0 处是刀锋——不带死区时真解被支过滤扔掉（真机 51 姿 8 行；
        # 缺这个字段曾让独立复跑严格口径掉到 33/51，补上即 40/51）。
        DEADBAND_DEG = 0.05

        def emit(name):
            r = rules[name] if usable(name) else None
            if r is not None:
                r = dict(r)
                r["deadband_deg"] = DEADBAND_DEG
            return r

        payload = {
            "front": emit("front"),
            "up": emit("up"),
            "top": emit("top"),
            "turn_zero_deg": zero,
            "turn_sign": turn_sign,
            "calibrated": calibrated,
            "_note": "null 的字母 = 未辨识（数据不够）⇒ 不参与支比较；calibrated 只有全绿才 true",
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
