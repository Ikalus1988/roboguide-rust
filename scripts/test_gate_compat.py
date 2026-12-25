#!/usr/bin/env python3
"""`gate_core.py` 的 compat 真机语料假拒收回归门 —— 离线正/负控测试（issue #275 P1）。

## 为什么单独一个脚本

#275 的回归面是「真实产线 `.ls` 从 loadable=true 被误判成 false」。旧 10 门门禁全绿却没拦住，
因为没有任何一门碰 `rg_compat` 的 loadable 面。第 11 门 `compat 真机语料假拒收回归`
把比对交给 Rust `rgx compat scan --baseline <json> --json`，gate_core 只负责编排/呈现；
本测试用假 `rgx` 注入扫描 JSON 与退出码，直接驱动 `gate_compat_false_reject`：

- **正控**：基线 == 现状（全 loadable）⇒ 门 PASS；
- **负控**：基线 loadable=true 的文件现在 loadable=false ⇒ 门 FAIL（新增拒收）；
- **反假绿闭环**：红之后恢复可装载必须重新转绿；
- **全缺失 / 无 baseline_diff / exit=2 / 坏 JSON** ⇒ 门 FAIL（不得假绿成 PASS）；
- 语料目录 / 基线缺失 ⇒ **SKIP（≠PASS）**；`--require-corpus` 时 SKIP 判 FAIL。

本测试**不依赖真机/真实语料/cargo**。Rust 侧 `--baseline` 的逐份比对与坏基线校验由
`crates/rgx-cli/tests/compat_cli.rs` 用真二进制覆盖。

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
args = sys.argv[1:]
with open(os.environ["FAKE_ARGV_LOG"], "a", encoding="utf-8") as f:
    f.write(json.dumps(args) + "\\n")
mode = os.environ.get("FAKE_MODE", "auto")
if mode == "rc2":
    sys.stderr.write("no .ls files\\n")
    sys.exit(2)
if mode == "bad_json":
    print("not-json")
    sys.exit(0)
scan = json.load(open(os.environ["FAKE_SCAN_JSON"], encoding="utf-8"))
if "--baseline" not in args:
    print(json.dumps(scan))
    sys.exit(0 if scan.get("not_loadable", 0) == 0 else 1)
if mode == "missing_diff":
    print(json.dumps(scan))
    sys.exit(0)
base = json.load(open(args[args.index("--baseline") + 1], encoding="utf-8"))
scan_dir = args[2]
cur = {}
for it in scan.get("items", []):
    rel = os.path.relpath(it["path"], scan_dir).replace("\\\\", "/")
    cur[rel] = it
files = base.get("files", {})
new_rejects, missing, resolved, changed = [], [], [], []
for rel, rec in files.items():
    it = cur.get(rel)
    if it is None:
        missing.append(rel)
        continue
    if rec.get("loadable") and not it.get("loadable"):
        new_rejects.append({"path": rel, "program": it.get("program", ""), "codes": it.get("codes", [])})
    elif (not rec.get("loadable")) and it.get("loadable"):
        resolved.append({"path": rel, "program": it.get("program", ""), "codes": it.get("codes", [])})
    elif it.get("codes", []) != rec.get("codes", []):
        changed.append({"path": rel, "before_codes": rec.get("codes", []), "after_codes": it.get("codes", [])})
added = sorted(set(cur) - set(files))
all_missing = bool(files) and len(missing) == len(files)
ok = (not all_missing) and (not new_rejects)
diff = {
    "baseline": args[args.index("--baseline") + 1],
    "ok": ok,
    "all_missing": all_missing,
    "baseline_files": len(files),
    "added": added,
    "missing": missing,
    "new_rejects": new_rejects,
    "resolved_rejects": resolved,
    "changed": changed,
    "summary": {
        "baseline_files": len(files),
        "scanned": scan.get("scanned", 0),
        "added": len(added),
        "missing": len(missing),
        "new_rejects": len(new_rejects),
        "resolved_rejects": len(resolved),
        "changed": len(changed),
    },
}
out = dict(scan)
out["baseline_diff"] = diff
print(json.dumps(out))
sys.exit(0 if ok else 1)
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
                "codes": [] if loadable else ["arc_c"],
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
    print("== 0 前提：gate_core 暴露 compat 门与基线生成器")
    ok = all(
        hasattr(gc, n)
        for n in ("gate_compat_false_reject", "write_compat_baseline", "_run_compat_scan")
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
    argv_log = tmp / "argv.log"

    saved_env = {
        k: os.environ.get(k)
        for k in (
            "RGX_COMPAT_SCAN_DIR",
            "RGX_COMPAT_BASELINE",
            "FAKE_SCAN_JSON",
            "FAKE_ARGV_LOG",
            "FAKE_MODE",
        )
    }
    saved_cmd = gc._rgx_cmd
    try:
        gc._rgx_cmd = lambda: [sys.executable, str(fake)]
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(scan_dir)
        os.environ["RGX_COMPAT_BASELINE"] = str(baseline)
        os.environ["FAKE_SCAN_JSON"] = str(scan_json)
        os.environ["FAKE_ARGV_LOG"] = str(argv_log)
        os.environ.pop("FAKE_MODE", None)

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
        check("基线 schema 与 Rust 侧一致", base_doc.get("schema") == gc.COMPAT_BASELINE_SCHEMA)

        print("\n== 2 正控：基线 == 现状（全 loadable）⇒ 门 PASS")
        g = gc.Gate()
        gc.gate_compat_false_reject(g, require_corpus=False)
        r = last(g)
        check("正控门 kind=gate", r["kind"] == "gate", str(r))
        check("正控门 PASS（ok=True）", r["ok"] is True, str(r))
        argv_lines = [json.loads(x) for x in argv_log.read_text(encoding="utf-8").splitlines()]
        gate_call = argv_lines[-1]
        check(
            "门调用 compat scan 时传了 --baseline <json> 与 --json",
            "--baseline" in gate_call
            and gate_call[gate_call.index("--baseline") + 1] == str(baseline)
            and "--json" in gate_call,
            str(gate_call),
        )

        print("\n== 3 负控：基线可装载的 B.LS 现在 loadable=false（新增拒收）⇒ 门 FAIL")
        scan_json.write_text(
            json.dumps(make_scan(scan_dir, {"A.LS": True, "B.LS": False})), encoding="utf-8"
        )
        g2 = gc.Gate()
        gc.gate_compat_false_reject(g2, require_corpus=False)
        r2 = last(g2)
        check("负控门 kind=gate", r2["kind"] == "gate", str(r2))
        check("负控门 FAIL（ok=False）", r2["ok"] is False, str(r2))

        print("\n== 4 反假绿闭环：红之后恢复可装载必须重新转绿")
        scan_json.write_text(
            json.dumps(make_scan(scan_dir, {"A.LS": True, "B.LS": True})), encoding="utf-8"
        )
        g_restore = gc.Gate()
        gc.gate_compat_false_reject(g_restore, require_corpus=False)
        r_restore = last(g_restore)
        check(
            "恢复后门重新 PASS（不是一次红永久红/一次绿永久绿）",
            r_restore["kind"] == "gate" and r_restore["ok"] is True,
            str(r_restore),
        )

        print("\n== 5 全缺失（现状扫描一个都没命中）⇒ 门 FAIL（旧逻辑会假绿成 PASS）")
        scan_json.write_text(json.dumps(make_scan(scan_dir, {})), encoding="utf-8")
        g7 = gc.Gate()
        gc.gate_compat_false_reject(g7, require_corpus=False)
        r7 = last(g7)
        check(
            "过门：全缺失 ⇒ kind=gate 且 FAIL（不是 SKIP/PASS）",
            r7["kind"] == "gate" and r7["ok"] is False,
            str(r7),
        )

        print("\n== 6 compat scan 无结论（exit=2）或坏 JSON 或缺 baseline_diff ⇒ 门 FAIL")
        os.environ["FAKE_MODE"] = "rc2"
        g6 = gc.Gate()
        gc.gate_compat_false_reject(g6, require_corpus=False)
        r6 = last(g6)
        check("scan exit=2 ⇒ kind=gate 且 FAIL", r6["kind"] == "gate" and r6["ok"] is False, str(r6))

        os.environ["FAKE_MODE"] = "bad_json"
        gb = gc.Gate()
        gc.gate_compat_false_reject(gb, require_corpus=False)
        rb = last(gb)
        check("坏 JSON ⇒ kind=gate 且 FAIL", rb["kind"] == "gate" and rb["ok"] is False, str(rb))

        os.environ["FAKE_MODE"] = "missing_diff"
        gm = gc.Gate()
        gc.gate_compat_false_reject(gm, require_corpus=False)
        rm = last(gm)
        check(
            "rc=0 但缺 baseline_diff ⇒ FAIL（不把空结果当 PASS）",
            rm["kind"] == "gate" and rm["ok"] is False,
            str(rm),
        )
        os.environ.pop("FAKE_MODE", None)

        print("\n== 7 语料目录缺失 ⇒ SKIP（≠PASS）；--require-corpus 时判 FAIL")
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

        print("\n== 8 基线文件缺失 ⇒ SKIP（≠PASS）；--require-corpus 时判 FAIL")
        os.environ["RGX_COMPAT_SCAN_DIR"] = str(scan_dir)
        os.environ["RGX_COMPAT_BASELINE"] = str(tmp / "no_baseline.json")
        g5 = gc.Gate()
        gc.gate_compat_false_reject(g5, require_corpus=False)
        r5 = last(g5)
        check("缺基线：kind=skip", r5["kind"] == "skip", str(r5))
        g5b = gc.Gate()
        gc.gate_compat_false_reject(g5b, require_corpus=True)
        r5b = last(g5b)
        check("缺基线 + require ⇒ ok=False", r5b["ok"] is False, str(r5b))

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
