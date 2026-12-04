#!/usr/bin/env python3
"""同病横扫器（`sweep_same_disease.py`）的回归判据。

拦什么（2026-12-05 W5）：
1. **扫到器本身坏掉**——每类规则拿合成病灶喂它，必须报出来（否则横扫=假绿）。
2. **仓里真回归**——全仓 must-fix 必须为 0（谁把 GBK 站点 / CRLF 文件 /
   机器路径写回来，这条就红）。

跑法：`python3 scripts/test_sweep_same_disease.py`（退出码 0 = 全过）
"""
from __future__ import annotations

import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sweep_same_disease as sw  # noqa: E402

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")


def _files_from_tmp(tmp: Path, name: str, text: str) -> list[str]:
    """把合成病灶写进一个临时 git 风格的相对路径（扫描器按 ROOT/rel 读）。"""
    rel = f"scripts/{name}"
    p = sw.ROOT / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text, encoding="utf-8", newline="\n")
    return [rel]


def test_gbk_rule_catches_text_without_encoding() -> None:
    rel = "scripts/_w5_synth_gbk.py"
    (sw.ROOT / rel).write_text(
        "import subprocess\n"
        "out = subprocess.run(['tasklist'], capture_output=True, text=True, timeout=5)\n",
        encoding="utf-8", newline="\n",
    )
    try:
        hits = [h for h in sw.rule_gbk([rel]) if h["rel"] == rel]
        assert hits, "text=True without encoding= must be flagged"
        assert all(h["disposition"] == "must-fix" for h in hits), hits
    finally:
        (sw.ROOT / rel).unlink(missing_ok=True)


def test_gbk_rule_accepts_encoding_pair() -> None:
    rel = "scripts/_w5_synth_gbk_ok.py"
    (sw.ROOT / rel).write_text(
        "import subprocess\n"
        "out = subprocess.run(['tasklist'], capture_output=True, text=True,"
        " encoding='utf-8', errors='replace', timeout=5)\n",
        encoding="utf-8", newline="\n",
    )
    try:
        hits = sw.rule_gbk([rel])
        assert hits == [], f"encoded call must be clean, got {hits}"
    finally:
        (sw.ROOT / rel).unlink(missing_ok=True)


def test_crlf_rule_catches_crlf() -> None:
    rel = "docs/_w5_synth_crlf.md"
    (sw.ROOT / rel).write_bytes(b"line1\r\nline2\r\n")
    try:
        hits = sw.rule_crlf([rel])
        assert len(hits) == 1 and hits[0]["cat"] == "ii", hits
    finally:
        (sw.ROOT / rel).unlink(missing_ok=True)


def test_paths_rule_catches_bare_machine_path() -> None:
    rel = "scripts/_w5_synth_path.py"
    (sw.ROOT / rel).write_text(
        "import sys\n"
        'sys.path.insert(0, r"C:/Users/SomeUser/roboguide-mcp")\n',
        encoding="utf-8", newline="\n",
    )
    try:
        hits = sw.rule_paths([rel])
        assert hits and any(h["disposition"] == "must-fix" for h in hits), hits
    finally:
        (sw.ROOT / rel).unlink(missing_ok=True)


def test_paths_rule_allows_env_override_form() -> None:
    rel = "scripts/_w5_synth_path_env.py"
    (sw.ROOT / rel).write_text(
        "import os\n"
        "from pathlib import Path\n"
        "def find():\n"
        '    env = os.environ.get("RGX_MCP_REPO")\n'
        "    if env:\n"
        "        return Path(env)\n"
        '    return Path(r"C:/Users/SomeUser/roboguide-mcp")\n',
        encoding="utf-8", newline="\n",
    )
    try:
        hits = sw.rule_paths([rel])
        assert all(h["disposition"] == "except" for h in hits), hits
    finally:
        (sw.ROOT / rel).unlink(missing_ok=True)


def test_repo_has_zero_must_fix() -> None:
    """真回归门：五类 must-fix 必须全零（本仓基线 2026-12-05）。"""
    files = sw.tracked_files()
    findings: list[dict] = []
    findings += sw.rule_gbk(files)
    findings += sw.rule_crlf(files)
    findings += sw.rule_anchor(files)
    findings += sw.rule_silent(files)
    findings += sw.rule_paths(files)
    bad = [f for f in findings if f["disposition"] == "must-fix"]
    assert bad == [], f"same-disease must-fix regressions: {bad[:10]}"


def main() -> int:
    tests = [
        test_gbk_rule_catches_text_without_encoding,
        test_gbk_rule_accepts_encoding_pair,
        test_crlf_rule_catches_crlf,
        test_paths_rule_catches_bare_machine_path,
        test_paths_rule_allows_env_override_form,
        test_repo_has_zero_must_fix,
    ]
    failed = 0
    for t in tests:
        try:
            t()
            print(f"  ok  {t.__name__}")
        except AssertionError as e:
            failed += 1
            print(f"  FAIL {t.__name__}: {e}")
    print(f"{len(tests) - failed}/{len(tests)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
