#!/usr/bin/env python3
"""Corpus-side FK ground-truth scan (rgx-kin P3, issue #3 mount).

Answers one question, reproducibly: can the existing corpus provide
(joints, taught XYZ-WPR) pairs to validate `rgx kin fk` against taught
positions (G3.1 embryo)?

Three candidate sources are checked and, as of 2026-11-26, all come back
empty or non-informative (see docs and the FK line report for the numbers):

1. Twin pairs (.ls joint form vs tpLs.js render of the .tp twin): the
   render's "XYZ-WPR" is the SAME joint angles expressed in radians
   (known tpLs mislabel, cf. rgx-fmt G1.2 40-byte layout verdict). We
   verify the identity rad(J) == tpXYZ value-by-value; a match means the
   twin pair carries no cartesian information.
2. Same-record-comment pairs in different forms (within one .ls, and
   across programs of one workcell): a comment that appears both on a
   joint-form record and on an XYZ-form record would be a candidate
   same-point pair.
3. Golden-program twins: RGXMOVE* .ls/.tp files anywhere in the corpus
   (golden reports only carry j_deg; a taught-pose twin would close the
   loop).

Usage:
  python -I scripts/kin_gt_scan.py \
      --pairs "D:/roboguide-rust-data/ls_pairs_*.jsonl" \
      --corpus "D:/ROBOGUIDE_重装前备份_20261014" "D:/B2现场程序" \
      --golden-glob "D:/roboguide-rust-data/**/RGXMOVE*"

Exit codes: 0 = scan ran (read-only; findings are printed, never a failure),
2 = bad arguments. Nothing is written outside --json output.
"""

import argparse
import glob as globmod
import json
import math
import os
import re
import sys
from collections import defaultdict

REC_SPLIT = re.compile(r"(?=P\[\d+)")
J_DEG = re.compile(r"J(\d)\s*=\s*(-?[\d.]+)\s*deg")
X_MM = re.compile(r"X\s*=\s*-?[\d.]+\s*mm")
W_DEG = re.compile(r"W\s*=\s*-?[\d.]+\s*deg")
XYZWR = re.compile(r"[XYZWPR]\s*=\s*(-?[\d.]+)\s*(?:mm|deg)")


def pos_records(pos_text):
    out = []
    for chunk in REC_SPLIT.split(pos_text)[1:]:
        m = re.match(r"P\[(\d+)(?::\"([^\"]*)\")?\]", chunk)
        if m:
            out.append((int(m.group(1)), (m.group(2) or "").strip(), chunk))
    return out


def pos_section(text):
    return text.split("/POS")[-1].split("/END")[0] if "/POS" in text else ""


def scan_twins(pattern):
    """Source 1: .ls joint form vs tpLs render of .tp twin (radian identity)."""
    result = {"file_pairs": 0, "record_pairs": 0, "values": 0, "max_abs_err_rad": 0.0}
    for path in sorted(globmod.glob(pattern)):
        with open(path, encoding="utf-8") as f:
            for line in f:
                row = json.loads(line)
                if "FRES_PED_TIPCHANG" not in row.get("ls_path", ""):
                    # cross-form residual is concentrated in this family
                    # (G1.1: "残留 22 对全部归因 FRES_PED_TIPCHANG_GUN1")
                    continue
                result["file_pairs"] += 1
                try:
                    ls_txt = open(
                        row["ls_path"], encoding="gbk", errors="replace"
                    ).read()
                except OSError:
                    continue
                joints = {}
                for idx, _c, chunk in pos_records(pos_section(ls_txt)):
                    m = J_DEG.findall(chunk)
                    if len(m) >= 6:
                        joints[idx] = [float(v) for _k, v in sorted(m)]
                for idx, _c, chunk in pos_records(pos_section(row.get("decompiled_ls", ""))):
                    vals = XYZWR.findall(chunk)
                    if len(vals) == 6 and idx in joints:
                        result["record_pairs"] += 1
                        for j, x in zip(joints[idx], map(float, vals)):
                            err = abs(math.radians(j) - x)
                            result["values"] += 1
                            result["max_abs_err_rad"] = max(result["max_abs_err_rad"], err)
    return result


def scan_same_comment(roots):
    """Source 2: same comment on joint-form and XYZ-form records."""
    groups = defaultdict(lambda: {"J": [], "X": []})
    scanned = 0
    for root in roots:
        for dp, _dn, fn in os.walk(root):
            for name in fn:
                if not name.lower().endswith(".ls"):
                    continue
                path = os.path.join(dp, name)
                try:
                    text = open(path, encoding="gbk", errors="replace").read()
                except OSError:
                    continue
                pos = pos_section(text)
                if not pos:
                    continue
                scanned += 1
                rel = os.path.relpath(path, root)
                parts = rel.split(os.sep)
                wc = (
                    parts[1]
                    if len(parts) > 2 and parts[0].lower() == "my workcells"
                    else parts[0]
                )
                for _idx, comment, chunk in pos_records(pos):
                    if not comment:
                        continue
                    is_joint = bool(J_DEG.search(chunk)) and not X_MM.search(chunk)
                    is_xyz = bool(X_MM.search(chunk)) and bool(W_DEG.search(chunk))
                    if is_joint:
                        groups[(wc, comment)]["J"].append(path)
                    if is_xyz:
                        groups[(wc, comment)]["X"].append(path)
    both = {k: v for k, v in groups.items() if v["J"] and v["X"]}
    return {"ls_with_pos": scanned, "comment_groups_both_forms": len(both),
            "examples": [f"{k[0]} | {k[1]}" for k in list(both)[:10]]}


def scan_golden_twin(roots, golden_glob):
    """Source 3: RGXMOVE* program files (.ls/.tp) anywhere near the corpus."""
    hits = []
    patterns = [golden_glob] if golden_glob else []
    for pat in patterns:
        # only FANUC program files count as twins; golden JSON/raw dumps do not
        hits.extend(
            p for p in globmod.glob(pat, recursive=True)
            if p.lower().endswith((".ls", ".tp"))
        )
    for root in roots:
        for dp, _dn, fn in os.walk(root):
            for name in fn:
                if "RGXMOVE" in name.upper() and name.lower().endswith((".ls", ".tp")):
                    hits.append(os.path.join(dp, name))
    return {"rgxmove_program_files_found": len(hits), "paths": hits[:20]}


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--pairs", default=r"D:/roboguide-rust-data/ls_pairs_*.jsonl")
    ap.add_argument("--corpus", nargs="*", default=[
        r"D:\ROBOGUIDE_重装前备份_20261014",
        r"D:\B2现场程序",
    ])
    ap.add_argument("--golden-glob", default=r"D:/roboguide-rust-data/**/RGXMOVE*")
    ap.add_argument("--json", dest="json_out", default="")
    args = ap.parse_args()

    report = {
        "twin_radian_identity": scan_twins(args.pairs),
        "same_comment_pairs": scan_same_comment(args.corpus),
        "golden_twins": scan_golden_twin(args.corpus, args.golden_glob),
    }

    t = report["twin_radian_identity"]
    print(f"[twins] file pairs scanned : {t['file_pairs']}")
    print(f"[twins] record pairs       : {t['record_pairs']}")
    print(f"[twins] values compared    : {t['values']}")
    print(f"[twins] max |rad(J)-tpXYZ| : {t['max_abs_err_rad']:.6f}  "
          f"(~0 => tpLs 'xyz' side is joints-in-radians, NOT taught pose)")
    s = report["same_comment_pairs"]
    print(f"[same-comment] .ls with /POS scanned : {s['ls_with_pos']}")
    print(f"[same-comment] groups with both forms: {s['comment_groups_both_forms']}")
    g = report["golden_twins"]
    print(f"[golden twins] RGXMOVE* program files : {g['rgxmove_program_files_found']}")

    if args.json_out:
        with open(args.json_out, "w", encoding="utf-8") as f:
            json.dump(report, f, ensure_ascii=False, indent=2)
        print(f"wrote {args.json_out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
