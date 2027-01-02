#!/usr/bin/env python3
"""`gate_core.py` 的 python budget 门 —— 固定余量正/负控离线测试（issue #265）。

判据（#265，2027-01-02 落定固定余量口径）：

- `budget.lines = ceil(实测 py_prod * 1.03)`（+3% 向上取整，`py_prod` 不含 `test_*.py`）；
- 门禁判据仍是 `py_prod > budget.lines ⇒ FAIL`，`py_prod ≤ budget.lines ⇒ PASS`
  （预算内余量属正常，不再要求「同步收紧」）。

本脚本用临时夹具直接驱动 `gate_core.gate_python_budget()`：

- 正控：预算留 +3% 余量（甚至恰好相等）⇒ rc=0；
- 负控：`py_prod > budget.lines` ⇒ rc=1 且打印 `OVER BUDGET`；
- `scripts/test_*.py` 不计入 py_prod（写 100 行也不撑破预算）；
- 预算表缺失 / 坏 JSON ⇒ rc=1（不假绿）；
- 真仓自检：当前预算表存在且 `budget.lines == ceil(py_prod * 1.03)`、实测门 PASS。

跑法::

    python scripts/test_gate_python_budget.py
"""

from __future__ import annotations

import io
import json
import shutil
import sys
import tempfile
from contextlib import redirect_stdout
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))
import gate_core as gc  # noqa: E402

FAILED: list[str] = []
CHECKS = 0


def check(label: str, cond: bool, detail: str = "") -> None:
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"[OK] {label}")
    else:
        print(f"[FAIL] {label} :: {detail}")
        FAILED.append(label)


def ceil_3pct(py_prod: int) -> int:
    return (py_prod * 103 + 99) // 100


def build(root: Path, product_files: dict[str, str], budget_lines: int | None = None,
          raw_budget: str | None = None) -> None:
    (root / "scripts").mkdir(parents=True, exist_ok=True)
    (root / "docs").mkdir(parents=True, exist_ok=True)
    for name, body in product_files.items():
        (root / "scripts" / name).write_text(body, encoding="utf-8")
    if raw_budget is not None:
        (root / "docs" / "python-debt-budget.json").write_text(raw_budget, encoding="utf-8")
    elif budget_lines is not None:
        (root / "docs" / "python-debt-budget.json").write_text(
            json.dumps({"budget": {"lines": budget_lines}}, ensure_ascii=False),
            encoding="utf-8",
        )


def run_budget(root: Path) -> tuple[int, str]:
    saved = gc.REPO
    gc.REPO = root
    buf = io.StringIO()
    try:
        with redirect_stdout(buf):
            rc = gc.gate_python_budget()
    finally:
        gc.REPO = saved
    return rc, buf.getvalue()


def main() -> int:
    tmp = Path(tempfile.mkdtemp(prefix="rgx_budget_"))
    try:
        print("== 1 正控：固定余量预算（ceil(py_prod*1.03)）⇒ PASS")
        r = tmp / "margin"
        build(r, {"one.py": "a = 1\nb = 2\nc = 3\n"}, budget_lines=ceil_3pct(3))
        rc, out = run_budget(r)
        check("py_prod=3 < budget=4 ⇒ rc=0", rc == 0, f"rc={rc} out={out!r}")
        check("打印 headroom=1", "headroom=1" in out, out)

        print("\n== 2 边界：py_prod == budget ⇒ PASS（不超过即通过）")
        r = tmp / "equal"
        build(r, {"one.py": "a = 1\nb = 2\nc = 3\n"}, budget_lines=3)
        rc, out = run_budget(r)
        check("py_prod=3 == budget=3 ⇒ rc=0", rc == 0, f"rc={rc} out={out!r}")
        check("打印 py_prod=3 budget=3", "py_prod=3 budget=3" in out, out)

        print("\n== 3 负控：py_prod > budget ⇒ FAIL（超 1 行也红）")
        r = tmp / "over"
        build(r, {"one.py": "a = 1\nb = 2\nc = 3\nd = 4\n"}, budget_lines=3)
        rc, out = run_budget(r)
        check("py_prod=4 > budget=3 ⇒ rc=1", rc == 1, f"rc={rc} out={out!r}")
        check("打印 OVER BUDGET by 1 lines", "OVER BUDGET by 1 lines" in out, out)

        print("\n== 4 口径：test_*.py 不计入 py_prod")
        r = tmp / "tests_excluded"
        build(r, {
            "one.py": "a = 1\nb = 2\n",
            "test_ignore.py": "x = 1\n" * 100,
        }, budget_lines=ceil_3pct(2))
        rc, out = run_budget(r)
        check("100 行 test_*.py 不撑破预算 ⇒ rc=0", rc == 0, f"rc={rc} out={out!r}")
        check("只计 2 行 product .py", "py_prod=2 budget=3" in out, out)

        print("\n== 5 失败面：预算表缺失 / 坏 JSON ⇒ FAIL（不假绿）")
        r = tmp / "missing"
        build(r, {"one.py": "a = 1\n"})
        rc, out = run_budget(r)
        check("缺预算表 ⇒ rc=1", rc == 1 and "missing" in out, f"rc={rc} out={out!r}")

        r = tmp / "badjson"
        build(r, {"one.py": "a = 1\n"}, raw_budget="{ not json")
        rc, out = run_budget(r)
        check("预算表坏 JSON ⇒ rc=1", rc == 1 and "cannot read budget" in out,
              f"rc={rc} out={out!r}")

        r = tmp / "nolines"
        build(r, {"one.py": "a = 1\n"}, raw_budget='{"budget": {}}')
        rc, out = run_budget(r)
        check("预算表缺 budget.lines ⇒ rc=1", rc == 1 and "cannot read budget" in out,
              f"rc={rc} out={out!r}")

        print("\n== 6 真仓自检：预算表存在、按 +3% 公式登记并有余量、门 PASS")
        saved = gc.REPO
        gc.REPO = REPO
        try:
            actual = 0
            for p in sorted((REPO / "scripts").glob("*.py")):
                if p.name.startswith("test_"):
                    continue
                actual += sum(1 for _ in p.open(encoding="utf-8", errors="replace"))
            doc = json.loads((REPO / "docs" / "python-debt-budget.json").read_text(encoding="utf-8"))
            budget = int(doc["budget"]["lines"])
            buf = io.StringIO()
            with redirect_stdout(buf):
                rc = gc.gate_python_budget()
            out = buf.getvalue()
        finally:
            gc.REPO = saved
        check("真仓 py_prod ≤ budget ⇒ 门 PASS", rc == 0,
              f"py_prod={actual} budget={budget} out={out!r}")
        check("真仓预算 = ceil(py_prod*1.03)（固定余量口径，不零余量）",
              budget == ceil_3pct(actual),
              f"py_prod={actual} 期望预算={ceil_3pct(actual)} 实际={budget}")
        check("真仓预算有余量（budget > py_prod）", budget > actual,
              f"py_prod={actual} budget={budget}")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    print()
    if FAILED:
        print(f"[FAIL] {len(FAILED)}/{CHECKS} 条未过：{FAILED}")
        return 1
    print(f"[OK] python budget 门正/负控 {CHECKS}/{CHECKS} 条全过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
