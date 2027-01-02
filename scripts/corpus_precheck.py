#!/usr/bin/env python3
"""v0.2.2 发布前 5 项语料真源只读预检（不伪造数据、不改正式 gate 语义）。

对应 `docs/release-checklist-v0.2.2.md` §一/§六列出的 5 项缺口语料（`RGX_CORPUS_DIR`）：
  1. tpcheck_corpus.jsonl        —— tpcheck + tpbytes 共用（非空、每行合法 JSON 对象）
  2. ls_pairs_rg_all.jsonl       —— crosscheck（非空、每行合法 JSON 对象）
  3. golden/                     —— golden selfcheck（目录内至少一个非空 .json）
  4. compat_scan/                —— compat 假拒收回归（递归至少一个 .ls/.LS）
  5. compat_scan_baseline.json   —— compat 基线（非空、结构字段齐全的 JSON 对象）
路径口径与 `scripts/gate_core.py` 一致：`RGX_CORPUS_DIR` 优先（默认
`D:\\roboguide-rust-data`）；`RGX_COMPAT_SCAN_DIR` / `RGX_COMPAT_BASELINE` 可覆盖
第 4/5 项；`--corpus-dir` 可显式指定语料根。

只读就绪预检 ≠ 正式签收：本脚本不运行 `rgx`、不执行 11 门、不伪造缺失数据；
通过后仍须在最终发布 commit 上跑
`RGX_CORPUS_DIR=... python3 scripts/gate_core.py --require-corpus` 取得 11/11。

退出码（与 `r558lab_data_gate.sh` 口径一致，绝不假绿）：
  0 = PASS：5/5 项齐备且通过本预检
  3 = SKIP：语料根未提供/不存在/为空（非 0；列出全部缺失项，绝不报 PASS）
  1 = FAIL：根目录坏/读数错误/缺任一项/空文件/坏目录/结构不完整
  2 = 用法或环境错误
"""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from rgx_paths import corpus_dir  # noqa: E402

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

BASELINE_SCHEMA = "rgx/compat-baseline/v0.1"


def _status_missing(why: str) -> tuple[str, str]:
    return ("MISSING", why)


def _status_bad(why: str) -> tuple[str, str]:
    return ("BAD", why)


def check_jsonl(path: Path) -> tuple[str, str]:
    try:
        if not path.exists():
            return _status_missing("文件不存在")
        if not path.is_file():
            return _status_bad("不是普通文件（需要 .jsonl 文件）")
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as e:
        return _status_bad(f"读取失败: {e}")
    lines = [(i, line) for i, line in enumerate(text.splitlines(), 1) if line.strip()]
    if not lines:
        return ("EMPTY", "空文件（无有效 JSONL 行）")
    bad = 0
    for lineno, line in lines:
        try:
            value = json.loads(line)
        except json.JSONDecodeError as e:
            bad += 1
            if bad == 1:
                first = f"第 {lineno} 行不是合法 JSON: {e.msg}"
            continue
        if not isinstance(value, dict):
            bad += 1
            if bad == 1:
                first = f"第 {lineno} 行不是 JSON 对象"
    if bad:
        return _status_bad(f"{first}（共 {bad} 行坏行）")
    return ("OK", f"{len(lines)} 行合法 JSONL")


def check_golden_dir(path: Path) -> tuple[str, str]:
    try:
        if not path.exists():
            return _status_missing("目录不存在")
        if not path.is_dir():
            return _status_bad("不是目录")
        entries = sorted(path.iterdir())
    except OSError as e:
        return _status_bad(f"读取目录失败: {e}")
    reports = sorted(
        p for p in entries if p.is_file() and p.suffix.lower() == ".json"
    )
    if not reports:
        return ("EMPTY", "目录内无 .json 报告（空目录/无 golden selfcheck 输入）")
    empty = []
    for p in reports:
        try:
            if p.stat().st_size == 0:
                empty.append(p.name)
        except OSError as e:
            return _status_bad(f"读取失败 {p.name}: {e}")
    if empty:
        return _status_bad(f"存在空报告: {', '.join(empty[:5])}")
    return ("OK", f"{len(reports)} 个非空 .json 报告")


def check_compat_scan_dir(path: Path) -> tuple[str, str]:
    try:
        if not path.exists():
            return _status_missing("目录不存在")
        if not path.is_dir():
            return _status_bad("不是目录")
    except OSError as e:
        return _status_bad(f"读取目录失败: {e}")
    found = 0
    walk_error = ""
    for root, _dirs, files in os.walk(path, followlinks=False):
        for name in files:
            p = Path(root) / name
            if p.suffix.lower() != ".ls":
                continue
            try:
                if p.is_file():
                    found += 1
            except OSError as e:
                walk_error = f"读取失败: {e}"
    if walk_error:
        return _status_bad(walk_error)
    if found == 0:
        return ("EMPTY", "目录下无 .ls/.LS 文件（空扫描不算就绪）")
    return ("OK", f"{found} 个 .ls/.LS 文件")


def check_baseline(path: Path) -> tuple[str, str]:
    try:
        if not path.exists():
            return _status_missing("文件不存在")
        if not path.is_file():
            return _status_bad("不是普通文件（需要 JSON 文件）")
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as e:
        return _status_bad(f"读取失败: {e}")
    if not text.strip():
        return ("EMPTY", "空文件")
    try:
        value = json.loads(text)
    except json.JSONDecodeError as e:
        return _status_bad(f"不是合法 JSON: {e.msg}")
    if not isinstance(value, dict):
        return _status_bad("JSON 顶层必须是对象")
    if value.get("schema") != BASELINE_SCHEMA:
        return _status_bad(f"schema 须为 {BASELINE_SCHEMA!r}")
    if not isinstance(value.get("scan_root"), str) or not value["scan_root"].strip():
        return _status_bad("scan_root 缺失或为空")
    files = value.get("files")
    if not isinstance(files, dict) or not files:
        return _status_bad("files 缺失/为空（无从比对）")
    # 仅做结构预检；逐份字段/计数与扫描比对仍由 rgx compat scan --baseline 唯一判定。
    return ("OK", f"schema={BASELINE_SCHEMA} files={len(files)}")


def main() -> int:
    ap = argparse.ArgumentParser(
        description="rgx v0.2.2 5 项语料真源只读预检（不替代正式 gate）"
    )
    ap.add_argument(
        "--corpus-dir",
        default=None,
        help="语料根目录（默认 RGX_CORPUS_DIR 或 D:\\roboguide-rust-data）",
    )
    args = ap.parse_args()

    root = Path(args.corpus_dir) if args.corpus_dir else corpus_dir()
    scan_dir = (
        Path(os.environ["RGX_COMPAT_SCAN_DIR"])
        if os.environ.get("RGX_COMPAT_SCAN_DIR")
        else root / "compat_scan"
    )
    baseline = (
        Path(os.environ["RGX_COMPAT_BASELINE"])
        if os.environ.get("RGX_COMPAT_BASELINE")
        else root / "compat_scan_baseline.json"
    )

    items: list[tuple[str, str, tuple[str, str]]] = []
    skip = False
    root_error = ""
    try:
        if not root.exists():
            skip = True
            why = f"语料根不存在: {root}"
        elif not root.is_dir():
            root_error = f"语料根不是目录: {root}"
            why = root_error
        else:
            entries = list(root.iterdir())
            if not entries:
                skip = True
                why = f"语料根为空: {root}"
            else:
                why = ""
    except OSError as e:
        root_error = f"读取语料根失败: {root}: {e}"
        why = root_error

    specs = [
        ("tpcheck_corpus.jsonl", "tpcheck + tpbytes", lambda: check_jsonl(root / "tpcheck_corpus.jsonl")),
        ("ls_pairs_rg_all.jsonl", "crosscheck", lambda: check_jsonl(root / "ls_pairs_rg_all.jsonl")),
        ("golden/", "golden selfcheck", lambda: check_golden_dir(root / "golden")),
        ("compat_scan/", "compat 假拒收回归", lambda: check_compat_scan_dir(scan_dir)),
        ("compat_scan_baseline.json", "compat 基线", lambda: check_baseline(baseline)),
    ]
    print(f"corpus precheck (readonly; 不替代正式 gate): root={root}")
    print(f"  compat_scan={scan_dir}")
    print(f"  compat_baseline={baseline}")
    for name, desc, fn in specs:
        if skip:
            status, detail = ("MISSING", why)
        elif root_error:
            status, detail = ("BAD", root_error)
        else:
            status, detail = fn()
        items.append((name, desc, (status, detail)))
        print(f"  [{status}] {name} ({desc}): {detail}")

    bad_count = sum(1 for _, _, (st, _) in items if st != "OK")
    if skip:
        print(
            f"SKIP (corpus precheck): 语料根未提供/不存在/为空（缺 {bad_count}/5 项）；"
            "缺数据绝不 PASS，正式签收仍需 gate_core.py --require-corpus 11/11"
        )
        return 3
    if root_error:
        print(f"FAIL (corpus precheck): {root_error}（5 项均未通过）")
        return 1
    if bad_count:
        missing = [
            f"{name}={st}"
            for name, _, (st, _) in items
            if st != "OK"
        ]
        print(
            f"FAIL (corpus precheck): {bad_count}/5 项未通过（{', '.join(missing)}）；"
            "缺/空/坏语料不得写成 11/11"
        )
        return 1
    print(
        "PASS (corpus precheck): 5/5 语料项齐备（只读预检；正式 11/11 仍以 "
        "gate_core.py --require-corpus 在最终发布 commit 实跑为准）"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
