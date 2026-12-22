#!/usr/bin/env python3
"""OS 无关的发版门禁核心（`release-gate.ps1` 与 `gate.sh` 共同调用）。

## 为什么要有这个文件

原先的门禁只写在 `scripts/release-gate.ps1` 里，macOS/WSL 上默认没有 pwsh
⇒ 离线内核明明能跑，却卡在「没有 PowerShell」上。把核心检查抽成 Python，
Windows 侧 `pwsh scripts/release-gate.ps1` 与 macOS 侧 `bash scripts/gate.sh`
都调这里，避免双份脚本逻辑漂移。

## 门禁清单（10 门 = 固定 6 门 + 语料 4 门；与 release-gate.ps1 对齐）

固定 6 门（缺一即 FAIL，不 SKIP；调试参数 --skip-release 只适用于本地调试，发版/签收不得使用）：
  1. cargo fmt --check
  2. cargo clippy -- -D warnings
  3. cargo test --workspace
  4. cargo build --release -p rgx-cli --bin rgx（--workspace 会多编 rerun，产出另一个 rgx.exe）
  5. artifact smoke: rgx --version（与 Cargo.toml 版本对齐）
  6. python budget —— scripts/*.py（非 test_*）行数 ≤ docs/python-debt-budget.json

语料 4 门（真源在 `RGX_CORPUS_DIR`，不在本机时 SKIP，**SKIP ≠ PASS**）：
  7. tpcheck  —— .tp vs tpLs oracle
  8. tpbytes  —— position byte round-trip
  9. crosscheck —— .ls/.tp pairs vs tpLs oracle
 10. golden selfcheck —— G1.5 zero-claim

## 用法

    python3 scripts/gate_core.py                 # 6 固定 + 4 语料（无语料则 SKIP）
    python3 scripts/gate_core.py --require-corpus  # SKIP 判 FAIL（发版/签收机）
    python3 scripts/gate_core.py --skip-release  # 跳过 build --release（调试用）

退出码：0 = 全绿（或 SKIP 且未 --require-corpus）；1 = 有 FAIL。
"""

from __future__ import annotations

import sys as _sys
from pathlib import Path as _Path
_sys.path.insert(0, str(_Path(__file__).resolve().parent))
from rgx_paths import corpus, corpus_dir  # noqa: E402
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
os.chdir(REPO)


def _which_cargo() -> str | None:
    return shutil.which("cargo")


class Gate:
    def __init__(self) -> None:
        self.results: list[dict] = []

    def run(self, name: str, block, *, kind: str = "gate") -> None:
        print(f"---- {name}")
        t0 = time.time()
        ok = False
        try:
            rc = block()
            ok = rc == 0
        except Exception as e:  # noqa: BLE001 — 门禁必须把异常记成 FAIL，不崩
            print(f"    ERROR: {e}")
            ok = False
        sec = round(time.time() - t0, 1)
        self.results.append({"name": name, "ok": ok, "sec": sec, "kind": kind})

    def skip(self, name: str, why: str, *, require_corpus: bool) -> None:
        print(f"---- {name} [SKIP: {why}]")
        self.results.append(
            {
                "name": name,
                "ok": not require_corpus,
                "sec": 0.0,
                "kind": "skip",
            }
        )

    def report(self, *, require_corpus: bool) -> int:
        print()
        print("=" * 52)
        for r in self.results:
            if r["kind"] == "skip":
                tag = "SKIP"
            elif r["ok"]:
                tag = "PASS"
            else:
                tag = "FAIL"
            print(f"{tag}  {r['name']}  {r['sec']}s")
        failed = [r for r in self.results if not r["ok"]]
        skipped = [r for r in self.results if r["kind"] == "skip"]
        passed = [r for r in self.results if r["kind"] == "gate" and r["ok"]]
        total = len(self.results)
        print()
        if failed:
            print(
                f"RELEASE GATE FAILED - DO NOT SHIP "
                f"({len(passed)}/{total} passed, {len(skipped)} skipped)"
            )
            if skipped:
                print(
                    "  skipped = no corpus: set RGX_CORPUS_DIR "
                    "(default D:\\roboguide-rust-data) or drop --require-corpus"
                )
            return 1
        if not skipped:
            print(f"RELEASE GATE PASSED - ok to ship ({total}/{total} gates)")
            return 0
        # 有 SKIP 就不是 10/10：不许把它写进落卷判据当全绿。
        print(
            f"RELEASE GATE PASSED (PARTIAL) - {len(passed)}/{total} gates ran, "
            f"{len(skipped)} SKIPPED"
        )
        for r in skipped:
            print(f"  SKIP reason: {r['name']}")
        print(
            "  落卷时写清「本地 N 门绿 + M 门 SKIP」；语料门全绿需采集机真源，"
            "发版签收跑 --require-corpus。"
        )
        return 0


def _cargo(*args: str) -> int:
    cargo = _which_cargo()
    if not cargo:
        print("    missing cargo (install rustup / rust-toolchain.toml channel)")
        return 1
    # 工具链随仓走：rust-toolchain.toml 钉住 channel。
    return subprocess.call([cargo, *args])


def _rgx_release_bin() -> Path:
    """定位 release 产物：RGX_RELEASE_BIN > CARGO_TARGET_DIR > REPO/target。

    CARGO_TARGET_DIR 必须支持 —— 本仓铁律把产物放仓外（仓内 target 一次全量
    4.3G，C 盘曾只剩 3G）；旧版只拼 REPO/target/release，在正确用法下必然找不到
    ⇒ artifact smoke 门恒 FAIL。找不到时必须 FAIL（见 gate_artifact_smoke 的
    missing 文案），绝不允许静默回落成 PASS。
    """
    exe = "rgx.exe" if os.name == "nt" else "rgx"
    env = os.environ.get("RGX_RELEASE_BIN")
    if env:
        return Path(env)
    target = os.environ.get("CARGO_TARGET_DIR")
    if target:
        return Path(target) / "release" / exe
    return REPO / "target" / "release" / exe


def gate_fmt() -> int:
    return _cargo("fmt", "--all", "--", "--check")


def gate_clippy() -> int:
    return _cargo("clippy", "--workspace", "--all-targets", "--", "-D", "warnings")


def gate_test() -> int:
    return _cargo("test", "--workspace")


def gate_build_release() -> int:
    return _cargo("build", "--release", "-p", "rgx-cli", "--bin", "rgx")  # 同 package-release.ps1


def gate_artifact_smoke() -> int:
    bin_path = _rgx_release_bin()
    if not bin_path.is_file():
        print(f"    missing {bin_path}")
        return 1
    out = subprocess.check_output([str(bin_path), "--version"], text=True)
    print(f"    {out.strip()}")
    raw = (REPO / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'version = "([^"]+)"', raw)
    ver = m.group(1) if m else ""
    if ver and ver in out:
        return 0
    print(f"    version mismatch: expected {ver}, got: {out.strip()}")
    return 1


def gate_python_budget() -> int:
    """scripts/*.py（非 test_*）行数 ≤ docs/python-debt-budget.json 的 budget.lines。

    判据口径与 preflight.sh ⑥ 一致（ADR-005：绝对行数预算，比例只记录）。
    读不出预算表 ⇒ FAIL（不能说「在预算内」）。
    """
    budget_file = REPO / "docs" / "python-debt-budget.json"
    if not budget_file.is_file():
        print(f"    missing {budget_file} — 无法判定，必须 FAIL")
        return 1
    try:
        d = json.loads(budget_file.read_text(encoding="utf-8"))
        budget = int(d["budget"]["lines"])
    except Exception as e:  # noqa: BLE001
        print(f"    cannot read budget: {e}")
        return 1
    py_prod = 0
    for p in sorted((REPO / "scripts").glob("*.py")):
        if p.name.startswith("test_"):
            continue
        py_prod += sum(1 for _ in p.open(encoding="utf-8", errors="replace"))
    print(f"    py_prod={py_prod} budget={budget}")
    if py_prod > budget:
        print(f"    OVER BUDGET by {py_prod - budget} lines")
        return 1
    return 0


def _corpus_dir() -> Path:
    # 与 scripts/rgx_paths.py 同一口径：RGX_CORPUS_DIR 优先。
    return corpus_dir()


def gate_corpus(name: str, rel: str, argv: list[str], g: Gate, require_corpus: bool) -> None:
    # 语料路径跨平台：统一 Path，不用 `\` 硬拼。
    path = _corpus_dir() / rel
    if not path.exists():
        g.skip(name, f"{path} not found", require_corpus=require_corpus)
        return

    def block() -> int:
        return _cargo("run", "-q", "-p", "rgx-cli", "--", *argv)

    g.run(name, block)


def main() -> int:
    ap = argparse.ArgumentParser(description="OS-agnostic rgx release gate")
    ap.add_argument(
        "--require-corpus",
        action="store_true",
        help="SKIP becomes FAIL (release host / sign-off)",
    )
    ap.add_argument(
        "--skip-release",
        action="store_true",
        help="skip cargo build --release (debug only)",
    )
    args = ap.parse_args()
    require_corpus = args.require_corpus

    g = Gate()
    g.run("cargo fmt --check", gate_fmt)
    g.run("cargo clippy -D warnings", gate_clippy)
    g.run("cargo test --workspace", gate_test)
    if args.skip_release:
        g.skip("cargo build --release -p rgx-cli --bin rgx", "--skip-release", require_corpus=False)
    else:
        g.run("cargo build --release -p rgx-cli --bin rgx", gate_build_release)
    g.run("artifact smoke: rgx --version", gate_artifact_smoke)
    g.run("python budget (py_prod ≤ budget.lines)", gate_python_budget)

    corpus_root = _corpus_dir()
    # 语料 4 门：文件/目录不存在 ⇒ SKIP（--require-corpus 时判 FAIL）。
    gate_corpus(
        "tpcheck: .tp vs tpLs oracle",
        "tpcheck_corpus.jsonl",
        ["fmt", "tpcheck", str(corpus_root / "tpcheck_corpus.jsonl")],
        g,
        require_corpus,
    )
    gate_corpus(
        "tpbytes: position byte round-trip",
        "tpcheck_corpus.jsonl",
        ["fmt", "tpbytes", str(corpus_root / "tpcheck_corpus.jsonl")],
        g,
        require_corpus,
    )
    gate_corpus(
        "crosscheck: .ls/.tp pairs vs tpLs oracle",
        "ls_pairs_rg_all.jsonl",
        ["fmt", "crosscheck", str(corpus_root / "ls_pairs_rg_all.jsonl")],
        g,
        require_corpus,
    )
    golden = corpus_root / "golden"
    if not golden.exists():
        g.skip(
            "golden selfcheck: G1.5 zero-claim",
            f"{golden} not found",
            require_corpus=require_corpus,
        )
    else:
        g.run(
            "golden selfcheck: G1.5 zero-claim",
            lambda: _cargo(
                "run", "-q", "-p", "rgx-cli", "--", "golden", "selfcheck", str(golden)
            ),
        )

    return g.report(require_corpus=require_corpus)


if __name__ == "__main__":
    sys.exit(main())
