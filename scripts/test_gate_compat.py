#!/usr/bin/env python3
"""`gate_core.py` 的 compat 真机语料假拒收回归门 —— 离线正/负控测试（issue #275 P1）。

## 为什么单独一个脚本

#275 的回归面是「真实产线 `.ls` 从 loadable=false 被误判」。旧 10 门门禁全绿却没拦住，
因为没有任何一门碰 `rg_compat` 的 loadable 面。新增的第 11 门 `compat 真机语料假拒收回归`
必须自己先能被证明会红/会绿，否则又是一条「看着在、其实不判」的假绿。

本测试**不依赖真机/真实语料/cargo**：用一个假的 `rgx`（`python fake.py ...`）注入
`rgx compat scan --json` 的输出，直接驱动 `gate_compat_false_reject`：

- **正控**：基线 == 现状（全 loadable）⇒ 门 PASS；
- **负控**：基线 loadable=true 的文件现在 loadable=false ⇒ 门 FAIL（新增拒收 1 份）；
- 语料目录 / 基线缺失 ⇒ **SKIP（≠PASS）**；`--require-corpus` 时 SKIP 判 FAIL。

跑法::

    python scripts/test_gate_compat.py
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "scripts"))
import gate_core as gc  # noqa: E402

FAILED: list[str] = []
CHECKS = 0

FAKE_RGX = '''#!/usr/bin/env python3
import json, os, sys
# argv: compat scan <dir> --json  —— 只回放 FAKE_SCAN_JSON，验证门逻辑而非 rgx 判据。
data = json.load(open(os.environ["FAKE_SCAN_JSON"], encoding="utf-8"))
print(json.dumps(data))
items = data.get("items", [])
sys.exit(0 if all(i.get("loadable") for i in items) else 1)
'''


def check(name: str, cond: bool, detail: str = "") -> None:
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"  [PASS] {name}")
    else:
        FAILED.append(name)
        print(f"  [FAIL] {name}" + (f"  —— {detail}" if detail else ""))


def make_scan(scan_dir: Path, loadable_flags: dict[str, bool]) -> dict:
    items = []
    for rel, loadable in loadable_flags.items():
        items.append(
            {
                "path": str(scan_dir / rel),
                "program": Path(rel).stem,
                "loadable": loadable,
                "codes": [] if loadable else ["prog_name_underscore"],
            }
        )
    n = sum(1 for v in loadable_flags.values() if v)
    return {
        "scanned": len(items),
        "loadable": n,
        "not_loadable": len(items) - n,
        "items": items,
    }


def last(g: "gc.Gate") -> dict:
    return g.results[-1]


def main() -> int:
    print("== 0 前提：gate_core 可导入且含 compat 门")
    ok = all(
        hasattr(gc, n)
        for n in ("gate_compat_false_reject", "compare_compat_baseline", "write_compat_baseline")
    )
    check("gate_core 暴露 compat 门函数", ok)

    tmp = Path(tempfile.mkdtemp(prefix="rgx_gate_compat_"))
    fake = tmp / "fake_rgx.py"
    fake.write_text(FAKE_RGX, encoding="utf-8", newline="\n")
    scan_dir = tmp / "compat_scan"
    scan_dir.mkdir()
    # 让文件真的存在（fake 只回放 JSON，但门会检查 scan_dir 存在；文件内容无关）
    (scan_dir / "A.LS").write_text("/PROG A\n", encoding="utf-8")
    (scan_dir / "B.LS").write_text("/PROG B\n", encoding="utf-8")
    baseline = tmp / "compat_scan_baseline.json"
    scan_json = tmp / "scan.json"

    saved_env = {k: os.environ.get(k) for k in
                 ("RGX_COMPAT_SCAN_DIR", "RGX_COMPAT_BASELINE", "FAKE_SCAN_JSON")}
    saved_cmd = gc._rgx_cmd
    try:
        gc._rgx_cmd = lambda: [sys.executable, str(fake)]
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(scan_dir)
        os.environ["RGX_COMPAT_BASELINE"] = str(baseline)
        os.environ["FAKE_SCAN_JSON"] = str(scan_json)

        print("\n== 1 生成基线：2 份全 loadable ⇒ 基线 2 files / 2 loadable")
        scan_json.write_text(
            json.dumps(make_scan(scan_dir, {"A.LS": True, "B.LS": True})), encoding="utf-8"
        )
        rc = gc.write_compat_baseline(scan_dir, baseline)
        check("write_compat_baseline 返回 0", rc == 0, f"rc={rc}")
        base_doc = json.loads(baseline.read_text(encoding="utf-8"))
        check("基线含 2 files", len(base_doc.get("files", {})) == 2, str(base_doc.get("files")))
        check("基线 2 loadable", base_doc.get("loadable") == 2, str(base_doc.get("loadable")))
        check(
            "基线键为相对路径（A.LS/B.LS，非绝对）",
            set(base_doc.get("files", {})) == {"A.LS", "B.LS"},
            str(list(base_doc.get("files", {}))),
        )

        print("\n== 2 正控：基线 == 现状（全 loadable）⇒ 门 PASS")
        g = gc.Gate()
        gc.gate_compat_false_reject(g, require_corpus=False)
        r = last(g)
        check("正控门 kind=gate", r["kind"] == "gate", str(r))
        check("正控门 PASS（ok=True）", r["ok"] is True, str(r))

        print("\n== 3 负控：基线可装载的 B.LS 现在 loadable=false（新增拒收）⇒ 门 FAIL")
        scan_json.write_text(
            json.dumps(make_scan(scan_dir, {"A.LS": True, "B.LS": False})), encoding="utf-8"
        )
        g2 = gc.Gate()
        gc.gate_compat_false_reject(g2, require_corpus=False)
        r2 = last(g2)
        check("负控门 kind=gate", r2["kind"] == "gate", str(r2))
        check("负控门 FAIL（ok=False）", r2["ok"] is False, str(r2))

        print("\n== 4 纯函数 compare：新增拒收逐份计数正确")
        base = {"files": {"A.LS": {"loadable": True}, "B.LS": {"loadable": True}}}
        cur_neg = make_scan(scan_dir, {"A.LS": True, "B.LS": False})
        n, details = gc.compare_compat_baseline(base, cur_neg, scan_dir)
        check("纯函数：新增拒收 = 1", n == 1, f"n={n}")
        check("纯函数：明细点出 B.LS", any("B.LS" in d for d in details), str(details))
        cur_pos = make_scan(scan_dir, {"A.LS": True, "B.LS": True})
        n2, _ = gc.compare_compat_baseline(base, cur_pos, scan_dir)
        check("纯函数：全 loadable ⇒ 0", n2 == 0, f"n={n2}")
        # 基线 loadable=false 的文件现状变 false 不算新增拒收（本来就被拒）
        base2 = {"files": {"A.LS": {"loadable": False}}}
        n3, _ = gc.compare_compat_baseline(base2, make_scan(scan_dir, {"A.LS": False}), scan_dir)
        check("纯函数：基线本就拒收 ⇒ 0", n3 == 0, f"n={n3}")

        print("\n== 5 语料目录缺失 ⇒ SKIP（≠PASS）；--require-corpus 时判 FAIL")
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(tmp / "no_such_dir")
        g3 = gc.Gate()
        gc.gate_compat_false_reject(g3, require_corpus=False)
        r3 = last(g3)
        check("缺语料：kind=skip", r3["kind"] == "skip", str(r3))
        check("缺语料：未 require ⇒ ok=True（明确 SKIP，不假绿成 gate）", r3["ok"] is True, str(r3))
        g4 = gc.Gate()
        gc.gate_compat_false_reject(g4, require_corpus=True)
        r4 = last(g4)
        check("缺语料 + require ⇒ ok=False（SKIP 判 FAIL）", r4["ok"] is False, str(r4))

        print("\n== 6 基线文件缺失 ⇒ SKIP（≠PASS）")
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(scan_dir)
        os.environ["RGX_COMPAT_BASELINE"] = str(tmp / "no_baseline.json")
        g5 = gc.Gate()
        gc.gate_compat_false_reject(g5, require_corpus=False)
        r5 = last(g5)
        check("缺基线：kind=skip", r5["kind"] == "skip", str(r5))

        print("\n== 7 compat scan 无结论（exit=2）⇒ 门 FAIL 而不是假绿")
        bad = tmp / "bad_rgx.py"
        bad.write_text(
            "import sys\nsys.stderr.write('no .ls files\\n')\nsys.exit(2)\n",
            encoding="utf-8",
            newline="\n",
        )
        gc._rgx_cmd = lambda: [sys.executable, str(bad)]
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(scan_dir)
        os.environ["RGX_COMPAT_BASELINE"] = str(baseline)
        g6 = gc.Gate()
        gc.gate_compat_false_reject(g6, require_corpus=False)
        r6 = last(g6)
        check("scan 无结论 ⇒ kind=gate 且 FAIL", r6["kind"] == "gate" and r6["ok"] is False, str(r6))

    finally:
        gc._rgx_cmd = saved_cmd
        for k, v in saved_env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        import shutil

        shutil.rmtree(tmp, ignore_errors=True)

    print()
    if FAILED:
        print(f"FAIL: {CHECKS - len(FAILED)}/{CHECKS} 通过；未过：{FAILED}")
        return 1
    print(f"PASS: compat 假拒收回归门 {CHECKS}/{CHECKS} 条正/负控判据全过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
