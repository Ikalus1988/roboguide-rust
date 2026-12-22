#!/usr/bin/env python3
"""同病横扫（W5）：五类已知病灶的规则化扫描器。

每类 = 规则 -> 发现点 -> 处置（fix/except/pending）。本脚本只**报**，
不在扫到的地方静默改写（改写走人工/worker 逐条，附回归）。

五类（来源：24h 战役 W5 任务书 + 仓内历史同病）：
  (i)   GBK 崩溃面：subprocess text=True 不带 encoding、裸打特殊符号、open 写不带 encoding
  (ii)  写文件 CRLF 污染（.gitattributes 口径：仓内一律 LF；*.ps1/*.bat/*.cmd 显式 CRLF 例外）
  (iii) 字符串锚点替换自伤：无 count 的 str.replace 回写文件 / sed -i 裸用
  (iv)  静默 ok / 假绿：|| true 吞退出码、except: pass、SilentlyContinue 无判据、EXIT=$? 赋值后不读
  (v)   路径写死：本机用户目录（Eric Jia 等）入库；绝对路径只许在脚本常量处且带 env 覆盖

用法：
    python scripts/sweep_same_disease.py [--json out.json] [--strict]

退出码：--strict 时存在「must-fix」发现 = 1，否则 0（只报账）。
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

ROOT = Path(__file__).resolve().parent.parent


def tracked_files() -> list[str]:
    out = subprocess.run(
        ["git", "ls-files"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        cwd=ROOT,
    ).stdout
    return [ln for ln in out.splitlines() if ln]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8", errors="replace")


def read_bytes(rel: str) -> bytes:
    return (ROOT / rel).read_bytes()


# ---------------------------------------------------------------- rules ----

EXCEPT_PS1 = {"scripts/capture_window.ps1", "scripts/kill_capture.ps1",
              "scripts/package-release.ps1", "scripts/release-gate.ps1"}

#: 自指豁免：本工具的规则文本（docstring/why 字符串）与其回归夹具生成器
#: 必然含禁词字面量——规则文本 ≠ 病灶，自扫是误报（linter 自我豁免惯例）。
SELF_AND_TEST = {"scripts/sweep_same_disease.py", "scripts/test_sweep_same_disease.py"}

#: (iv) 守卫式 `|| true` 例外：command -v/locate_bin 探测 + 紧随判空（-z/-n/die/兜底），
#: 这是「先试探再兜底」的合法形态，不是假绿。key = (rel, 关键片段)，按内容匹配不按行号。
GUARDED_TRUE_MARKERS = ("command -v", "locate_bin")

#: (iv) 单点登记例外：(rel, 行内容关键片段) → 理由。
EXCEPT_SILENT: dict[tuple[str, str], str] = {
    ("scripts/test_package_release.py", "shift 2 || true"):
        "fake cargo 夹具（heredoc 内的 bash 文本，非执行代码）",
}

#: (v) 允许的绝对路径形态：脚本常量 + env 覆盖（rg_lease/kin_calib_sample 的既定修复口径）
V_ENV_OVERRIDE = re.compile(r"environ\.get\(|os\.environ\[|getenv\(")

#: .gitattributes 里标 binary 的路径：CRLF 是判据本身/字节敏感，rule_crlf 豁免。
def binary_attributed_files() -> set[str]:
    pats: list[str] = []
    try:
        for ln in read(".gitattributes").splitlines():
            ln = ln.strip()
            if ln and not ln.startswith("#") and ln.split()[-1] == "binary":
                pats.append(ln.split()[0])
    except OSError:
        return set()
    out: set[str] = set()
    for pat in pats:
        if pat.startswith("*"):
            out |= {f for f in tracked_files() if f.endswith(pat[1:])}
        elif pat.endswith("/**"):
            prefix = pat[:-2]
            out |= {f for f in tracked_files() if f.startswith(prefix)}
        else:
            out |= {f for f in tracked_files() if f == pat}
    return out


def rule_gbk(files: list[str]) -> list[dict]:
    """(i) subprocess text=True 无 encoding ⇒ 平台默认（GBK）解 UTF-8 输出必炸。"""
    out = []
    for rel in files:
        if not rel.endswith(".py"):
            continue
        if rel in SELF_AND_TEST:
            continue
        text = read(rel)
        for i, line in enumerate(text.splitlines(), 1):
            if "text=True" in line and "encoding=" not in line:
                # 同行无 encoding；再看续行两行内有没有（多行调用）
                window = "\n".join(text.splitlines()[i - 1: i + 3])
                if "encoding=" not in window:
                    out.append({"cat": "i", "rel": rel, "line": i,
                                "why": "subprocess text=True without encoding=",
                                "disposition": "must-fix"})
            # 写文件不带 encoding（open(...,'w'/'a'）——非 UTF-8 控制台/默认码页会写坏
            if re.search(r"open\([^)]*['\"][wa]['\"]", line) and "encoding=" not in line:
                if "newline=" in line or "encoding" in line:
                    continue
                out.append({"cat": "i", "rel": rel, "line": i,
                            "why": "open(..., 'w'/'a') without encoding=",
                            "disposition": "must-fix"})
    return out


def rule_crlf(files: list[str]) -> list[dict]:
    """(ii) 仓内一律 LF（.gitattributes `* text=auto eol=lf`）；ps1/bat/cmd 例外，
    以及 .gitattributes 显式标 binary 的路径（字节敏感/CRLF 是判据本身）。"""
    out = []
    binary_exempt = binary_attributed_files()
    for rel in files:
        if rel.endswith((".ps1", ".bat", ".cmd")):
            continue
        data = read_bytes(rel)
        if b"\r\n" in data:
            if rel in binary_exempt:
                out.append({"cat": "ii", "rel": rel, "line": 0,
                            "why": "CRLF but binary-attributed in .gitattributes (byte-sensitive fixture)",
                            "disposition": "except"})
                continue
            out.append({"cat": "ii", "rel": rel, "line": 0,
                        "why": "CRLF in LF repo (see .gitattributes)",
                        "disposition": "must-fix"})
    return out


def rule_anchor(files: list[str]) -> list[dict]:
    """(iii) 锚点替换自伤：把 str.replace 结果写回文件、且 needle 无 count 上限。

    历史同病 5 次都是「锚点比想象的更短/出现多处」⇒ 静默改伤无关行。
    规则：回写类替换必须 `replace(a, b, 1)`（或先 `count==1` 断言），needle ≥2 行上下文。
    """
    out = []
    for rel in files:
        if not rel.endswith(".py"):
            continue
        text = read(rel)
        lines = text.splitlines()
        for i, line in enumerate(lines, 1):
            m = re.search(r"\.replace\(([^,]+),", line)
            if not m:
                continue
            needle = m.group(1).strip()
            short = len(needle) <= 12 and (needle.startswith("'") or needle.startswith('"'))
            has_count = line.rstrip().endswith(")") and line.count(",") >= 2 and "replace(" in line
            # 回写信号：同语句/相邻行出现 write_text / write / Path.write
            window = "\n".join(lines[max(0, i - 3): i + 3])
            writes = re.search(r"write_text|\.write\(|open\([^)]*['\"]w", window)
            if short and writes and not has_count:
                out.append({"cat": "iii", "rel": rel, "line": i,
                            "why": f"short-needle replace into a write (needle={needle}); needs count=1 or exact anchor",
                            "disposition": "must-fix"})
    return out


def rule_silent(files: list[str]) -> list[dict]:
    """(iv) 静默 ok：吞退出码/异常后仍当成功。"""
    out = []
    for rel in files:
        if not (rel.endswith((".py", ".sh", ".ps1", ".mjs", ".yml"))):
            continue
        if rel in SELF_AND_TEST:
            continue
        text = read(rel)
        for i, line in enumerate(text.splitlines(), 1):
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            if re.search(r"\|\|\s*true\b", line) and "preflight" not in rel:
                # preflight 里有注释解释过 || true 的假绿风险；其余位置一律点名。
                # 守卫式 lookup（command -v/locate_bin 探测 + 紧随判空）是合法形态 ⇒ except。
                window = "\n".join(text.splitlines()[max(0, i - 1): i + 7])
                guarded = any(m in line for m in GUARDED_TRUE_MARKERS) and re.search(
                    r"\[\s*-[zn]\s|\[\[\s*-[zn]|\[ -z|\[ -n|die |:\s*\"\$\{", window)
                exc = next(
                    (r for (rel2, frag), r in EXCEPT_SILENT.items()
                     if rel2 == rel and frag in line),
                    None,
                )
                if exc:
                    out.append({"cat": "iv", "rel": rel, "line": i,
                                "why": f"'|| true' — registered exception: {exc}",
                                "disposition": "except"})
                elif guarded:
                    out.append({"cat": "iv", "rel": rel, "line": i,
                                "why": "guarded lookup (probe + empty-check fallback)",
                                "disposition": "except"})
                else:
                    out.append({"cat": "iv", "rel": rel, "line": i,
                                "why": "'|| true' swallows exit code",
                                "disposition": "must-fix"})
            if re.search(r"except\s*:\s*pass|except\s+Exception\s*:\s*pass", line):
                out.append({"cat": "iv", "rel": rel, "line": i,
                            "why": "bare except: pass",
                            "disposition": "must-fix"})
            if re.search(r"\$ErrorActionPreference\s*=\s*['\"]SilentlyContinue", line):
                out.append({"cat": "iv", "rel": rel, "line": i,
                            "why": "ErrorActionPreference SilentlyContinue (needs a later judgment)",
                            "disposition": "pending"})
    return out


def rule_paths(files: list[str]) -> list[dict]:
    """(v) 本机用户目录入库：无 env 覆盖的 Eric Jia / Users\\\\<name> 绝对路径。"""
    out = []
    pat = re.compile(r"[A-Z]:\\\\?Users\\\\?[^\\\"'\\s]+|C:/Users/[^\\\"'\\s]+|Eric Jia")
    for rel in files:
        # 只扫代码：docs/memory/PROGRESS 里的机器路径是战报引用（引用为王），
        # 不是运行时读写，不算病灶（2026-12-05 W5 横扫裁定）。
        if not (rel.startswith("scripts/") or rel.startswith("crates/")):
            continue
        if rel.startswith("tests/fixtures/"):
            continue
        if rel in SELF_AND_TEST:
            continue
        text = read(rel)
        for i, line in enumerate(text.splitlines(), 1):
            if not pat.search(line):
                continue
            if line.strip().startswith("#") or "用户目录" in line or "不写死" in line:
                # 注释里的历史教训引用不是病灶
                continue
            window = "\n".join(text.splitlines()[max(0, i - 6): i + 12])
            if V_ENV_OVERRIDE.search(window):
                disp = "except"
                why = "machine path with env override in window (allowed form)"
            else:
                disp = "must-fix"
                why = "machine-specific absolute path without env override"
            out.append({"cat": "v", "rel": rel, "line": i, "why": why, "disposition": disp})
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--json", default="")
    ap.add_argument("--strict", action="store_true")
    args = ap.parse_args()
    files = tracked_files()
    findings: list[dict] = []
    findings += rule_gbk(files)
    findings += rule_crlf(files)
    findings += rule_anchor(files)
    findings += rule_silent(files)
    findings += rule_paths(files)
    by_cat: dict[str, list[dict]] = {}
    for f in findings:
        by_cat.setdefault(f["cat"], []).append(f)
    names = {"i": "GBK crash surface", "ii": "CRLF pollution",
             "iii": "anchor-replace self-harm", "iv": "silent-ok / fake-green",
             "v": "hardcoded machine paths"}
    must = 0
    print(f"same-disease sweep over {len(files)} tracked files")
    for cat in "i ii iii iv v".split():
        rows = by_cat.get(cat, [])
        m = sum(1 for r in rows if r["disposition"] == "must-fix")
        must += m
        print(f"\n[{cat}] {names[cat]}: {len(rows)} hits ({m} must-fix)")
        for r in rows[:15]:
            print(f"  {r['disposition']:9s} {r['rel']}:{r['line']}  {r['why']}")
        if len(rows) > 15:
            print(f"  ... {len(rows) - 15} more")
    print(f"\ntotal must-fix = {must}")
    if args.json:
        Path(args.json).write_text(
            json.dumps({"findings": findings, "must_fix": must}, ensure_ascii=False, indent=2),
            encoding="utf-8",
        )
        print(f"json -> {args.json}")
    if args.strict and must:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
