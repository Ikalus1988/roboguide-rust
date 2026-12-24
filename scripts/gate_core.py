#!/usr/bin/env python3
"""OS 无关的发版门禁核心（`release-gate.ps1` 与 `gate.sh` 共同调用）。

## 为什么要有这个文件

原先的门禁只写在 `scripts/release-gate.ps1` 里，macOS/WSL 上默认没有 pwsh
⇒ 离线内核明明能跑，却卡在「没有 PowerShell」上。把核心检查抽成 Python，
Windows 侧 `pwsh scripts/release-gate.ps1` 与 macOS 侧 `bash scripts/gate.sh`
都调这里，避免双份脚本逻辑漂移。

## 门禁清单（11 门 = 固定 6 门 + 语料 5 门；与 release-gate.ps1 对齐）

固定 6 门（缺一即 FAIL，不 SKIP；调试参数 --skip-release 只适用于本地调试，发版/签收不得使用）：
  1. cargo fmt --check
  2. cargo clippy -- -D warnings
  3. cargo test --workspace
  4. cargo build --release -p rgx-cli --bin rgx（--workspace 会多编 rerun，产出另一个 rgx.exe）
  5. artifact smoke: rgx --version（与 Cargo.toml 版本对齐）
  6. python budget —— scripts/*.py（非 test_*）行数 ≤ docs/python-debt-budget.json

语料 5 门（真源在 `RGX_CORPUS_DIR`，不在本机时 SKIP，**SKIP ≠ PASS**）：
  7. tpcheck  —— .tp vs tpLs oracle
  8. tpbytes  —— position byte round-trip
  9. crosscheck —— .ls/.tp pairs vs tpLs oracle
 10. golden selfcheck —— G1.5 zero-claim
 11. compat 真机语料假拒收回归 —— `rgx compat scan` vs 登记基线（新增拒收 > 0 即 FAIL；
     语料/基线缺 ⇒ SKIP。见 docs/acceptance-gates.md「compat 假拒收回归门」）

## 用法

    python3 scripts/gate_core.py                 # 6 固定 + 5 语料（无语料则 SKIP）
    python3 scripts/gate_core.py --require-corpus  # SKIP 判 FAIL（发版/签收机）
    python3 scripts/gate_core.py --skip-release  # 跳过 build --release（调试用）
    python3 scripts/gate_core.py --write-compat-baseline <out.json>  # 生成 compat 假拒收回归基线

compat 假拒收回归门的语料位置（默认在 RGX_CORPUS_DIR 下，可用环境变量覆盖）：
    RGX_COMPAT_SCAN_DIR   真实 .ls 目录（默认 <corpus>/compat_scan）
    RGX_COMPAT_BASELINE   登记基线 JSON（默认 <corpus>/compat_scan_baseline.json）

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
        # 有 SKIP 就不是全绿：不许把它写进落卷判据当全绿。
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
    **零余量口径（#265）**：budget.lines 应始终等于实测 py_prod（不留余量）。判据仍是
    py_prod > budget ⇒ FAIL；py_prod < budget 只提示偏松、不 FAIL（沿用既有策略，
    不改主人未裁定的预算哲学）。读不出预算表 ⇒ FAIL（不能说「在预算内」）。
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
        print(
            f"    OVER BUDGET by {py_prod - budget} lines"
            "（零余量口径：请同一提交改 budget.lines 并写理由）"
        )
        return 1
    if py_prod < budget:
        print(
            f"    note: py_prod < budget（少 {budget - py_prod} 行）"
            "——零余量口径建议同步收紧 budget.lines"
        )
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


# ─────────────────────────────────────────────────────────────────────────────
# compat 真机语料假拒收回归门（issue #275 P1 下半程）
#
# 为什么是门而不是文档纪律：v0.2.1 的 prog_name_underscore 把 796 份真实产线 .ls
# 从 loadable 判成 not（#275），release-gate 10 门全绿却没拦住——因为 10 门里没有
# 任何一门碰 rg_compat 的 loadable 面。这里补的就是这一门。
#
# 判据不重复实现：装载判定只由 rgx_fmt 的 rg_compat_bytes_named（唯一实现）给，
# 本门只做「基线 vs 现状」的回归记账，和 fmt 语料门一样是编排、不是第二套判据。
# 新增拒收（基线 loadable=true → 现状 false）> 0 即 FAIL；语料/基线缺 ⇒ SKIP（≠PASS）。
# ─────────────────────────────────────────────────────────────────────────────

COMPAT_BASELINE_SCHEMA = "rgx/compat-baseline/v0.1"


def _compat_scan_dir() -> Path:
    env = os.environ.get("RGX_COMPAT_SCAN_DIR")
    return Path(env) if env else _corpus_dir() / "compat_scan"


def _compat_baseline_file() -> Path:
    env = os.environ.get("RGX_COMPAT_BASELINE")
    return Path(env) if env else _corpus_dir() / "compat_scan_baseline.json"


def _rgx_cmd() -> list[str] | None:
    """compat scan 的调用前缀：RGX_BIN > RGX_RELEASE_BIN > 已构建 release 产物 > cargo run。

    优先直接用二进制（快、无需工具链）；都没有才 cargo run 兜底。返回 None ⇒ 无法扫描。
    """
    for env in ("RGX_BIN", "RGX_RELEASE_BIN"):
        v = os.environ.get(env)
        if v:
            return [v]
    binp = _rgx_release_bin()
    if binp.is_file():
        return [str(binp)]
    cargo = _which_cargo()
    if cargo:
        return [cargo, "run", "-q", "-p", "rgx-cli", "--"]
    return None


def run_compat_scan(scan_dir: Path) -> dict | None:
    """`rgx compat scan <dir> --json` → 解析后的 dict；无法出结论返回 None（不假绿）。

    rgx compat scan 退出码：0=全可装载 / 1=有不可装载（两者都带 JSON）/ 2=用法/读错/空扫描。
    ⇒ 只有 2 视为「无结论」；0 和 1 都按 JSON 比对。
    """
    cmd = _rgx_cmd()
    if cmd is None:
        print("    missing rgx binary / cargo — cannot run compat scan")
        return None
    proc = subprocess.run(
        [*cmd, "compat", "scan", str(scan_dir), "--json"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode == 2:
        print(f"    compat scan exit=2（无结论）: {proc.stderr.strip()}")
        return None
    try:
        return json.loads(proc.stdout)
    except Exception as e:  # noqa: BLE001
        print(f"    cannot parse compat scan JSON: {e}")
        return None


def _scan_items_by_rel(current: dict, scan_dir: Path) -> dict[str, dict]:
    """把 rgx compat scan 的 items 按「相对扫描根」的路径建索引（跨机可复跑）。"""
    out: dict[str, dict] = {}
    root = str(scan_dir)
    for it in current.get("items") or []:
        p = it.get("path") or ""
        try:
            rel = os.path.relpath(p, root)
        except Exception:  # noqa: BLE001
            rel = p
        out[rel.replace("\\", "/")] = it
    return out


def _compare_compat_detail(
    baseline: dict, current: dict, scan_dir: Path
) -> tuple[int, int, list[str]]:
    """逐份比对，返回 (新增拒收数, 缺失数, 明细行)。纯函数，便于离线正/负控测试。

    新增拒收 = 基线 loadable=true、现状 loadable=false 的文件（#275 的回归面）。基线有、
    现状扫不到的文件计入「缺失」，不计入新增拒收（避免把语料漂移算成 bug —— 但「全缺失」
    由 `evaluate_compat_baseline` 单独判 FAIL，见那里的说明）。
    """
    base_files = baseline.get("files") or {}
    cur = _scan_items_by_rel(current, scan_dir)
    new_rejects: list[str] = []
    missing = 0
    for rel, rec in base_files.items():
        item = cur.get(rel)
        if item is None:
            missing += 1
            continue
        if bool(rec.get("loadable")) and not bool(item.get("loadable")):
            codes = ",".join(item.get("codes") or [])
            new_rejects.append(f"{rel}  (基线可装载 → 现状拒收; codes={codes})")
    details: list[str] = []
    if new_rejects:
        details.append(f"新增拒收 {len(new_rejects)} 份：")
        details.extend("      - " + x for x in new_rejects)
    if missing:
        details.append(f"（基线有 {missing} 份在现状扫描里找不到，未计入新增拒收）")
    return len(new_rejects), missing, details


def compare_compat_baseline(
    baseline: dict, current: dict, scan_dir: Path
) -> tuple[int, list[str]]:
    """逐份比对，返回 (新增拒收数, 明细行)。纯函数，便于离线正/负控测试。

    新增拒收 = 基线 loadable=true、现状 loadable=false 的文件（#275 的回归面）。基线有、
    现状扫不到的文件单独报「缺失」，不计入新增拒收（避免把语料漂移算成 bug）。

    注意：本函数只数「新增拒收」，**不含**全缺失 / 基线可信度判据；门的完整判定走
    `evaluate_compat_baseline`（它会在此基础上补全缺失与 schema/scan_root 校验）。
    """
    n, _missing, details = _compare_compat_detail(baseline, current, scan_dir)
    return n, details


def _validate_compat_baseline(baseline: dict) -> list[str]:
    """校验基线结构是否可被信任；返回问题列表（空 = 可信任）。

    为什么校验：compat 门的判据完全建立在 basline 的 schema / files / scan_root 上。
    若 schema 漂移（例如格式改成 v0.2 却仍按 v0.1 解析）、files 为空、或 scan_root 缺失，
    比对会退化成「什么都没比」却仍 PASS —— 又是一种假绿。这里把这些「判据自己失灵」
    的情形显式判成 FAIL，而不是静默放过。
    """
    problems: list[str] = []
    schema = baseline.get("schema")
    if schema != COMPAT_BASELINE_SCHEMA:
        problems.append(
            f"baseline schema 不符：期望 {COMPAT_BASELINE_SCHEMA}，实得 {schema!r}"
        )
    files = baseline.get("files")
    if not isinstance(files, dict) or not files:
        problems.append("baseline.files 缺失或为空，无从比对")
        return problems
    scan_root = baseline.get("scan_root")
    if not isinstance(scan_root, str) or not scan_root.strip():
        problems.append("baseline.scan_root 缺失或为空（无法确认基线来源）")
    # write_compat_baseline 保证 loadable + not_loadable == files 总数；不等说明被手改/损坏。
    try:
        declared = int(baseline.get("loadable")) + int(baseline.get("not_loadable"))
        if declared != len(files):
            problems.append(
                f"baseline loadable+not_loadable={declared} 与 files 数 {len(files)} 不符"
            )
    except (TypeError, ValueError):
        problems.append("baseline loadable/not_loadable 非整数或缺失")
    return problems


def evaluate_compat_baseline(
    baseline: dict, current: dict, scan_dir: Path
) -> tuple[bool, int, list[str]]:
    """compat 门的完整判定，返回 (ok, 新增拒收数, 明细行)。ok=False ⇒ 门应 FAIL。

    FAIL 条件（任一）：
      1. 基线不可信（`_validate_compat_baseline` 报问题）——无法确认判据在判什么；
      2. 有新增拒收（基线可装载 → 现状拒收，#275 回归面）；
      3. **全缺失**：基线里的文件一个都没在现状扫描命中（`missing == files 总数`）。
         这不是「语料漂移」而是判据自己失灵 —— 相对路径全不匹配通常意味着 schema/scan_root
         漂移或 `rgx compat scan` 返回空，此时 new_rejects 必为 0，旧逻辑会静默 PASS，
         正是 #275 假绿的同型盲点。

    保留的语义：**部分缺失可容忍**（有命中、只是有几份基线文件在现状里找不到），那是真实
    语料漂移，不判 FAIL；只有「一个都匹配不上」才是崩坏。
    """
    problems = _validate_compat_baseline(baseline)
    if problems:
        details = ["基线不可信（无法确认判据在判什么），FAIL："]
        details.extend("      - " + p for p in problems)
        return False, 0, details
    n, missing, details = _compare_compat_detail(baseline, current, scan_dir)
    total = len(baseline.get("files") or {})
    if total and missing == total:
        details.append(
            f"全缺失：基线 {total} 份在现状扫描里一个都没命中（相对路径全不匹配 ⇒ "
            "schema/scan_root 漂移或 scan 空转），判据自己失灵，FAIL"
        )
        return False, n, details
    if n:
        return False, n, details
    return True, n, details


def write_compat_baseline(scan_dir: Path, out_file: Path) -> int:
    """扫描 scan_dir 并写出登记基线（`--write-compat-baseline`）。返回退出码。"""
    current = run_compat_scan(scan_dir)
    if current is None:
        print("    无法生成基线：compat scan 无结论")
        return 1
    files = {
        rel: {"loadable": bool(it.get("loadable")), "codes": it.get("codes") or []}
        for rel, it in sorted(_scan_items_by_rel(current, scan_dir).items())
    }
    loadable = sum(1 for v in files.values() if v["loadable"])
    doc = {
        "schema": COMPAT_BASELINE_SCHEMA,
        "scan_root": str(scan_dir),
        "generated_at": time.strftime("%Y-%m-%d"),
        "loadable": loadable,
        "not_loadable": len(files) - loadable,
        "files": files,
    }
    out_file.parent.mkdir(parents=True, exist_ok=True)
    out_file.write_text(
        json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(
        f"    wrote compat baseline: {out_file} "
        f"({doc['loadable']} loadable / {doc['not_loadable']} not, {len(files)} files)"
    )
    return 0


def gate_compat_false_reject(g: Gate, require_corpus: bool) -> None:
    """compat 真机语料假拒收回归门（语料/基线缺 ⇒ SKIP，≠PASS）。"""
    scan_dir = _compat_scan_dir()
    baseline_file = _compat_baseline_file()
    if not scan_dir.is_dir():
        g.skip(
            "compat: 真机语料假拒收回归",
            f"{scan_dir} not found",
            require_corpus=require_corpus,
        )
        return
    if not baseline_file.is_file():
        g.skip(
            "compat: 真机语料假拒收回归",
            f"{baseline_file} not found",
            require_corpus=require_corpus,
        )
        return

    def block() -> int:
        current = run_compat_scan(scan_dir)
        if current is None:
            return 1
        try:
            baseline = json.loads(baseline_file.read_text(encoding="utf-8"))
        except Exception as e:  # noqa: BLE001
            print(f"    cannot read baseline {baseline_file}: {e}")
            return 1
        ok, n, details = evaluate_compat_baseline(baseline, current, scan_dir)
        for line in details:
            print(("    " + line) if not line.startswith("      ") else line)
        print(f"    scanned={current.get('scanned')} new_rejects={n}")
        if not ok:
            print("    ⇒ compat 假拒收回归门 FAIL（issue #275 回归面 / 全缺失 / 基线不可信）")
            return 1
        return 0

    g.run("compat: 真机语料假拒收回归", block)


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
    ap.add_argument(
        "--write-compat-baseline",
        metavar="PATH",
        default=None,
        help="仅生成 compat 假拒收回归基线 JSON 后退出（不跑门）",
    )
    args = ap.parse_args()
    if args.write_compat_baseline:
        return write_compat_baseline(_compat_scan_dir(), Path(args.write_compat_baseline))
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

    gate_compat_false_reject(g, require_corpus)

    return g.report(require_corpus=require_corpus)


if __name__ == "__main__":
    sys.exit(main())
