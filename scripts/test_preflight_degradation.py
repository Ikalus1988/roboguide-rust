#!/usr/bin/env python3
"""`preflight.sh` 的**退化分支**判据（2026-12-01，ADR-005 裁定后「写死」）。

## 这份文件解决什么问题

`preflight` 里每一条判据都有同一个隐患：**它的依据什么时候会失去信息量？**
—— git 连不上、`crates/` 不存在、预算表缺失或写坏、文件没登记、目录是空的……
这些情况下脚本**不许**落进「通过」的默认分支。光靠读代码保证不了，
所以这里把每一种退化都**造出来跑一遍**，断言输出里必须是「无法判定」或「✗」，
而且**不许**出现对应的 ✓。

## 做法（为什么用临时迷你仓）

退化条件大多在**本仓里造不出来**（本仓有 crates/、有预算表、git 是好的）。
⇒ 每个用例现建一个迷你仓（只放 preflight 需要的最小文件集），
把 `scripts/preflight.sh` **复制进去**跑（脚本按自身位置推导 `REPO`），
这样造的退化是**真的**，不是打桩。

跑法::

    python scripts/test_preflight_degradation.py
    python -m pytest scripts/test_preflight_degradation.py -q

⚠ 本文件只读本仓的 `scripts/preflight.sh`，不写本仓；临时仓在系统临时目录，用完即删。
"""
from __future__ import annotations

import sys as _sys
if hasattr(_sys.stdout, "reconfigure"):
    _sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    _sys.stderr.reconfigure(encoding="utf-8", errors="replace")


import datetime
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
PREFLIGHT = REPO / "scripts" / "preflight.sh"
TODAY = datetime.date.today().isoformat()
FAILED: list[str] = []
CHECKS = 0


def find_bash() -> str:
    """Windows 上优先 Git Bash：系统 PATH 里的 bash 可能是 WSL 启动器，解析不了 C:\\ 路径。"""
    if os.name == "nt":
        for cand in (
            os.environ.get("RGX_BASH"),
            r"C:\Program Files\Git\bin\bash.exe",
            r"C:\Program Files\Git\usr\bin\bash.exe",
            r"C:\Program Files (x86)\Git\bin\bash.exe",
        ):
            if cand and Path(cand).is_file():
                return cand
    return shutil.which("bash") or "bash"


BASH = find_bash()


def check(name: str, cond: bool, detail: str = "") -> None:
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"  \033[32m✓\033[0m {name}")
    else:
        FAILED.append(name)
        print(f"  \033[31m✗\033[0m {name}" + (f"  —— {detail}" if detail else ""))


def budget_doc(lines: int, files: list[str], items: list[dict] | None = None) -> dict:
    return {
        "schema_version": 1,
        "budget": {"lines": lines, "measured_at": TODAY},
        "files_at_budget": list(files),
        "items": list(items or []),
    }


MISSING = object()


def build(root: Path, *, budget=MISSING, crates: bool = True,
          handoff: bool = True, product_files=None) -> None:
    """造一个能跑 preflight 的最小仓。`budget` 传 `None` = 不写预算表。"""
    (root / "scripts").mkdir(parents=True)
    shutil.copy2(PREFLIGHT, root / "scripts" / "preflight.sh")
    (root / "CLAUDE.md").write_text("x\n", encoding="utf-8")
    docs = root / "docs"
    docs.mkdir()
    for name in ("plan.md", "acceptance-gates.md", "repo-boundaries.md", "agent-sop.md"):
        (docs / name).write_text("x\n", encoding="utf-8")
    if handoff:
        (docs / f"handoff-{TODAY}.md").write_text("x\n", encoding="utf-8")
    (root / "PROGRESS.md").write_text("x\n", encoding="utf-8")
    (root / "memory").mkdir()
    (root / "memory" / f"{TODAY}.md").write_text("x\n", encoding="utf-8")
    if crates:
        (root / "crates" / "rgx-demo" / "src").mkdir(parents=True)
        (root / "crates" / "rgx-demo" / "src" / "lib.rs").write_text(
            "pub fn f() {}\n" * 10, encoding="utf-8")
    for name, body in (product_files or {"one.py": "x = 1\n"}).items():
        (root / "scripts" / name).parent.mkdir(parents=True, exist_ok=True)
        (root / "scripts" / name).write_text(body, encoding="utf-8")
    if budget is not MISSING and budget is not None:
        (docs / "python-debt-budget.json").write_text(
            json.dumps(budget, ensure_ascii=False, indent=2), encoding="utf-8")
    subprocess.run(["git", "init", "-q"], cwd=str(root), capture_output=True, env=_clean_git_env())


def _clean_git_env() -> dict[str, str]:
    """迷你仓里的 git 必须用它自己的 .git：清掉外部 GIT_DIR/GIT_WORK_TREE。"""
    env = dict(__import__("os").environ)
    for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR"):
        env.pop(k, None)
    return env


def run(root: Path) -> tuple[int, str]:
    r = subprocess.run([BASH, "scripts/preflight.sh"], cwd=str(root),
                       capture_output=True, env=_clean_git_env())
    return r.returncode, (r.stdout + r.stderr).decode("utf-8", "replace")


def ok_lines(out: str) -> list[str]:
    return [ln for ln in out.splitlines() if "✓" in ln]


def main() -> int:
    print("== 0 前提：本仓的 preflight 语法 OK（迷你仓直接复制它）")
    r = subprocess.run([BASH, "-n", str(PREFLIGHT)], capture_output=True)
    check("bash -n preflight.sh 通过", r.returncode == 0,
          r.stderr.decode("utf-8", "replace")[:200])
    if r.returncode != 0:
        print("  → 语法坏的话下面全部无意义，先修。")
        return 1

    tmp_root = Path(tempfile.mkdtemp(prefix="rgx_pf_degrade_"))
    try:
        # ---- 基线：一个健康的迷你仓，应该真的通过 ----------------------------
        print("\n== 1 基线：健康迷你仓应当通过（否则下面的用例没有意义）")
        root = tmp_root / "ok"
        build(root, budget=budget_doc(1, ["one.py"]))
        rc, out = run(root)
        check("健康仓 rc=0", rc == 0, f"rc={rc}")
        check("健康仓：预算持平 ⇒ ✓", any("= 预算" in ln for ln in ok_lines(out)),
              next((ln.strip() for ln in out.splitlines() if "预算" in ln), ""))

        # ---- ⑦ 的四种退化 ---------------------------------------------------
        print("\n== 2 ⑦ 退化：任一侧为空 ⇒ 必须「无法判定」，不许报通过")
        root = tmp_root / "no_crates"
        build(root, crates=False, budget=budget_doc(1, ["one.py"]))
        rc, out = run(root)
        check("无 crates/ ⇒ ⑦ 报「无法判定 Python 预算」",
              any("无法判定" in ln and "Python 预算" in ln for ln in out.splitlines()),
              next((ln.strip() for ln in out.splitlines() if "Python 预算" in ln), ""))
        check("无 crates/ ⇒ **没有**任何 ✓ 行说「= 预算」",
              not any("= 预算" in ln for ln in ok_lines(out)))

        root = tmp_root / "no_budget"
        build(root, budget=None)
        rc, out = run(root)
        check("缺预算表 ⇒ ⑦ 报「无法判定」",
              any("无法判定" in ln and "预算表" in ln for ln in out.splitlines()),
              next((ln.strip() for ln in out.splitlines() if "无法判定" in ln), ""))

        root = tmp_root / "bad_budget"
        build(root, budget=MISSING)
        (root / "docs" / "python-debt-budget.json").write_text("{ this is not json", encoding="utf-8")
        rc, out = run(root)
        check("预算表写坏 ⇒ ⑦ 报「无法判定」（不是 0 行通过）",
              any("无法判定" in ln and "读不出或格式坏" in ln for ln in out.splitlines()),
              next((ln.strip() for ln in out.splitlines() if "无法判定" in ln), ""))
        check("预算表写坏 ⇒ **没有**「= 预算」的 ✓",
              not any("= 预算" in ln for ln in ok_lines(out)))

        root = tmp_root / "tight_budget"
        build(root, budget=budget_doc(1, ["one.py"]),
              product_files={"one.py": "x = 1\ny = 2\nz = 3\n"})
        rc, out = run(root)
        check("py_prod > 预算 ⇒ ✗ 且 rc=1",
              rc == 1 and any("> 预算" in ln for ln in out.splitlines()),
              f"rc={rc}")

        root = tmp_root / "loose_budget"
        build(root, budget=budget_doc(99, ["one.py"]))
        rc, out = run(root)
        check("py_prod < 预算 ⇒ 提醒「预算偏松」，不是 ✓",
              any("预算偏松" in ln for ln in out.splitlines())
              and not any("= 预算" in ln for ln in ok_lines(out)),
              next((ln.strip() for ln in out.splitlines() if "预算" in ln), ""))

        # ---- 登记与 duplicate ------------------------------------------------
        print("\n== 3 归类退化：未登记 / duplicate 缺偿还条件 / 悬空 ⇒ 都要红")
        root = tmp_root / "unregistered"
        build(root, budget=budget_doc(2, ["one.py"]),
              product_files={"one.py": "x = 1\n", "two.py": "y = 1\n"})
        rc, out = run(root)
        check("新 product .py 未登记 ⇒ ✗ 且 rc=1",
              rc == 1 and any("未在" in ln and "登记" in ln for ln in out.splitlines()),
              f"rc={rc}")

        root = tmp_root / "dup_no_repaid"
        build(root, budget=budget_doc(1, ["one.py"], [
            {"file": "one.py", "class": "duplicate", "delta": 1,
             "reason": "测试", "repaid_by": ""}]))
        rc, out = run(root)
        check("duplicate 缺 repaid_by ⇒ ✗",
              rc == 1 and any("缺 repaid_by" in ln for ln in out.splitlines()),
              f"rc={rc}")

        root = tmp_root / "dup_missing_file"
        build(root, budget=budget_doc(1, ["one.py"], [
            {"file": "gone.py", "class": "duplicate", "delta": 1,
             "reason": "测试", "repaid_by": "下次下沉"}]))
        rc, out = run(root)
        check("duplicate 指向不存在的文件 ⇒ ✗（不许悬空）",
              rc == 1 and any("文件不存在" in ln for ln in out.splitlines()),
              f"rc={rc}")

        # ---- ② 与 ③ ---------------------------------------------------------
        print("\n== 4 其他依据退化：handoff 不存在 ⇒ 红；git 不可用 ⇒ 无法判定")
        root = tmp_root / "no_handoff"
        build(root, handoff=False, budget=budget_doc(1, ["one.py"]))
        rc, out = run(root)
        check("没有 handoff 文件 ⇒ ✗ 且 rc=1",
              rc == 1 and any("没有 handoff 文件" in ln for ln in out.splitlines()),
              f"rc={rc}")

        root = tmp_root / "no_git"
        build(root, budget=budget_doc(1, ["one.py"]))
        shutil.rmtree(root / ".git")
        bad_git = Path(tempfile.mkdtemp(prefix="rgx_nogit_")) / "git"
        bad_git.write_text("#!/bin/sh\necho 'fatal: not a git repository' >&2\nexit 128\n",
                           encoding="utf-8")
        bad_git.chmod(0o755)
        # Windows 的 Git Bash 会把自带 /ucrt64/bin 放到 PATH 前，PATH 垫片可能被真
        # git.exe 抢先 ⇒ 用 BASH_ENV 定义 git 函数（跨平台确定性制造「git 不可用」）。
        bash_env = bad_git.parent / "fake_git_env.sh"
        bash_env.write_text(
            "git() { echo 'fatal: not a git repository' >&2; return 128; }\n",
            encoding="utf-8", newline="\n",
        )
        env = _clean_git_env()
        env["PATH"] = f"{bad_git.parent}:{env.get('PATH', '')}"
        env["BASH_ENV"] = bash_env.as_posix()
        r = subprocess.run([BASH, "scripts/preflight.sh"], cwd=str(root), capture_output=True,
                           env=env)
        out = (r.stdout + r.stderr).decode("utf-8", "replace")
        check("git 不可用 ⇒ ③ 报「无法判定 工作区…」",
              any("无法判定" in ln and "工作区" in ln for ln in out.splitlines()),
              next((ln.strip() for ln in out.splitlines() if "工作区" in ln), ""))
        check("git 不可用 ⇒ **没有** ✓ 行说「工作区干净」",
              not any("工作区干净" in ln for ln in ok_lines(out)))
        shutil.rmtree(bad_git.parent, ignore_errors=True)
    finally:
        shutil.rmtree(tmp_root, ignore_errors=True)

    print()
    if FAILED:
        print(f"\033[31mFAIL\033[0m：{len(FAILED)}/{CHECKS} 条未过 → {FAILED}")
        return 1
    print(f"\033[32mPASS\033[0m：{CHECKS} 条退化判据全过"
          "（无 crates / 缺预算表 / 预算表坏 / 超预算 / 预算偏松 / 未登记 / duplicate 缺偿还条件 / 悬空 / 无 handoff / git 不可用）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
