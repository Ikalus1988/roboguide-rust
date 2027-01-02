#!/usr/bin/env python3
"""OS 无关的发版门禁核心（`release-gate.ps1` 与 `gate.sh` 共同调用）。

## 为什么要有这个文件

原先的门禁只写在 `scripts/release-gate.ps1` 里，macOS/WSL 上默认没有 pwsh
⇒ 离线内核明明能跑，却卡在「没有 PowerShell」上。把核心检查抽成 Python，
Windows 侧 `pwsh scripts/release-gate.ps1` 与 macOS 侧 `bash scripts/gate.sh`
都调这里，避免双份脚本逻辑漂移。

## 门禁清单（11 门 = 固定 6 门 + 语料 5 门；与 release-gate.ps1 对齐）

> 原 11 门的名称/判据/计数不变。另在固定 6 门后追加「离线脚本测试组」
> （`OFFLINE_SCRIPTS`：纯离线、无控制器/真机依赖的 `scripts/test_*.py`，
> 发版必跑；逐脚本打印输出与 PASS/FAIL/SKIP；任一 FAIL ⇒ 门禁 FAIL，
> 但不计入原 11 门计数）。需真实语料+运动租约的 `test_extraction_parity.py`
> 不在本组（无租约时明确 SKIP）；Windows 屏幕 API 的 `test_answer3_anchor.py` 属开发自测。
> 清单/口径见 docs/agent-sop.md §4.1。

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
 11. compat 真机语料假拒收回归 —— `rgx compat scan --baseline` vs 登记基线（新增拒收 > 0 即 FAIL；
     语料/基线缺 ⇒ SKIP。见 docs/acceptance-gates.md「compat 假拒收回归门」）

## 用法

    python3 scripts/gate_core.py                 # 6 固定 + 5 语料（无语料则 SKIP）
    python3 scripts/gate_core.py --require-corpus  # SKIP 判 FAIL（发版/签收机）
    python3 scripts/gate_core.py --skip-release  # 跳过 build --release（调试用）
    python3 scripts/gate_core.py --offline-tests-only  # 只跑离线脚本测试组（本地调试，不替代发版 11 门）
    python3 scripts/gate_core.py --write-compat-baseline <out.json>  # 生成 compat 假拒收回归基线

compat 假拒收回归门的语料位置（默认在 RGX_CORPUS_DIR 下，可用环境变量覆盖）：
    RGX_COMPAT_SCAN_DIR   真实 .ls 目录（默认 <corpus>/compat_scan）
    RGX_COMPAT_BASELINE   登记基线 JSON（默认 <corpus>/compat_scan_baseline.json）

退出码：0 = 全绿（或 SKIP 且未 --require-corpus）；1 = 有 FAIL。
"""

from __future__ import annotations

import sys as _sys
for _s in (_sys.stdout, _sys.stderr):
    if hasattr(_s, "reconfigure"):
        _s.reconfigure(encoding="utf-8", errors="replace")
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

# 发版必跑的离线脚本（scripts/test_*.py；文档口径 docs/agent-sop.md §4.1）。
# 不含需真实语料+运动租约的 test_extraction_parity.py 与 Windows 屏幕 API 的 test_answer3_anchor.py。
OFFLINE_SCRIPTS = (
    "test_gate_compat.py",
    "test_gate_python_budget.py",
    "test_package_release.py",
    "test_package_release_ps.py",
    "test_sweep_same_disease.py",
    "test_path_portability.py",
    "test_channel_iface.py",
    "test_channel_lease.py",
    "test_com_conn_reuse.py",
    "test_lease.py",
    "test_mcp_channel.py",
    "test_rgx_com_identity.py",
    "test_wpr_convention.py",
    "test_c2_cross_seed_verify.py",
    "test_c2_probe_any_config.py",
    "test_c2_rg_from_probe.py",
    "test_preflight_degradation.py",
    "test_preflight_false_green.py",
)


def _which_cargo() -> str | None:
    return shutil.which("cargo")


class Gate:
    def __init__(self) -> None:
        self.results: list[dict] = []
        self.offline: list[dict] = []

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

    def run_offline(self, script: str) -> None:
        """跑一个离线脚本并保留逐脚本执行记录（输出/rc/状态，防假绿）。"""
        path = REPO / "scripts" / script
        print(f"---- offline script: scripts/{script}")
        t0 = time.time()
        if not path.is_file():
            print(f"    ERROR: missing {path}")
            self.offline.append({"name": script, "ok": False, "skip": False, "rc": 127, "sec": 0.0})
            return
        proc = subprocess.run(
            [sys.executable, str(path)],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        out = proc.stdout + (("\n" + proc.stderr) if proc.stderr else "")
        for ln in out.splitlines():
            print(f"    {ln}")
        sec = round(time.time() - t0, 1)
        rc = proc.returncode
        skip = rc == 0 and any(
            ln.strip().startswith(("SKIP:", "SKIP：")) for ln in out.splitlines()
        )
        tag = "SKIP" if skip else ("PASS" if rc == 0 else "FAIL")
        print(f"    => {tag}  scripts/{script}  rc={rc}  {sec}s")
        self.offline.append({
            "name": script, "ok": rc == 0, "skip": skip, "rc": rc, "sec": sec,
        })

    def _report_offline(self) -> int:
        print()
        print("=" * 52)
        print("离线脚本测试组（发版必跑；不计入原 11 门计数）")
        for r in self.offline:
            tag = "SKIP" if r["skip"] else ("PASS" if r["ok"] else "FAIL")
            print(f"{tag}  scripts/{r['name']}  rc={r['rc']}  {r['sec']}s")
        passed = [r for r in self.offline if r["ok"] and not r["skip"]]
        skipped = [r for r in self.offline if r["ok"] and r["skip"]]
        failed = [r for r in self.offline if not r["ok"]]
        print(f"OFFLINE SCRIPT TESTS: {len(passed)} passed, {len(skipped)} skipped, {len(failed)} failed")
        for r in skipped:
            print(f"  SKIP reason: scripts/{r['name']} (rc=0)")
        if failed:
            print("OFFLINE SCRIPT TESTS FAILED - DO NOT SHIP")
            return 1
        return 0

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
        off_failed = self._report_offline()
        print()
        if failed or off_failed:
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
    out = subprocess.check_output(
        [str(bin_path), "--version"], text=True, encoding="utf-8", errors="replace"
    )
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
    **固定余量口径（#265，2027-01-02 落定）**：budget.lines = ceil(实测 py_prod * 1.03)
    （+3% 向上取整）。判据仍是 py_prod > budget ⇒ FAIL；py_prod ≤ budget ⇒ PASS
    （预算内余量属正常，不再提示收紧）。增删行后按同公式重算预算。读不出预算表 ⇒ FAIL。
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
            "（固定余量口径：请按 ceil(py_prod*1.03) 重算 budget.lines 并写理由）"
        )
        return 1
    if py_prod < budget:
        print(
            f"    headroom={budget - py_prod} lines"
            "（固定余量口径 #265：ceil(py_prod*1.03)，预算内余量属正常）"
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
# 从 loadable 判成 not（#275），旧 release-gate 全绿却没拦住——因为旧门里没有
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


def _run_compat_scan(
    scan_dir: Path, baseline: Path | None = None
) -> tuple[int, str, str]:
    """跑 `rgx compat scan`（可带 `--baseline`）并原样返回 (rc, stdout, stderr)。"""
    cmd = _rgx_cmd()
    if cmd is None:
        return 2, "", "missing rgx binary / cargo — cannot run compat scan"
    argv = [*cmd, "compat", "scan", str(scan_dir)]
    if baseline is not None:
        argv += ["--baseline", str(baseline)]
    argv.append("--json")
    proc = subprocess.run(
        argv,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return proc.returncode, proc.stdout, proc.stderr


def run_compat_scan(scan_dir: Path) -> dict | None:
    """`rgx compat scan <dir> --json` → 解析后的 dict；无法出结论返回 None（不假绿）。

    rgx compat scan 退出码：0=全可装载 / 1=有不可装载（两者都带 JSON）/ 2=用法/读错/空扫描。
    ⇒ 只有 2 视为「无结论」；0 和 1 都按 JSON 比对。
    """
    rc, out, err = _run_compat_scan(scan_dir)
    if rc == 2:
        print(f"    compat scan exit=2（无结论）: {err.strip()}")
        return None
    try:
        return json.loads(out)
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
    """compat 真机语料假拒收回归门（语料/基线缺 ⇒ SKIP，≠PASS）。

    比对判据在 Rust 侧（`rgx compat scan --baseline <json> --json`）：基线
    loadable=true → 现状 false（新增拒收）> 0 即 exit 1，全缺失/基线不可信同样非 0。
    本门只做编排与呈现，不重复实现比对逻辑（避免 Python/Rust 双份判据漂移）。
    """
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
        rc, out, err = _run_compat_scan(scan_dir, baseline_file)
        if rc == 2:
            print(f"    compat scan --baseline 无结论（exit=2）: {err.strip()}")
            return 1
        try:
            data = json.loads(out)
        except Exception as e:  # noqa: BLE001
            print(f"    cannot parse compat scan --baseline JSON: {e}")
            return 1
        diff = data.get("baseline_diff")
        if not isinstance(diff, dict):
            print("    compat scan --baseline 未返回 baseline_diff（判据缺失，FAIL）")
            return 1
        summary = diff.get("summary") or {}
        new_rejects = diff.get("new_rejects") or []
        for r in new_rejects:
            codes = ",".join(r.get("codes") or [])
            print(f"      新增拒收: {r.get('path')}  codes={codes}")
        if diff.get("all_missing"):
            print("      全缺失：基线里的文件在现状扫描一个都没命中（判据自己失灵）")
        print(
            f"    scanned={data.get('scanned')} baseline_files={summary.get('baseline_files')} "
            f"new_rejects={summary.get('new_rejects')} missing={summary.get('missing')}"
        )
        ok = rc == 0 and diff.get("ok") is True and not new_rejects
        if not ok:
            print("    ⇒ compat 假拒收回归门 FAIL（新增拒收 / 全缺失 / 基线不可信）")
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
        "--offline-tests-only",
        action="store_true",
        help="仅跑离线脚本测试组（本地调试，不替代发版 11 门）",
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
    if args.offline_tests_only:
        for script in OFFLINE_SCRIPTS:
            g.run_offline(script)
        return g._report_offline()
    g.run("cargo fmt --check", gate_fmt)
    g.run("cargo clippy -D warnings", gate_clippy)
    g.run("cargo test --workspace", gate_test)
    if args.skip_release:
        g.skip("cargo build --release -p rgx-cli --bin rgx", "--skip-release", require_corpus=False)
    else:
        g.run("cargo build --release -p rgx-cli --bin rgx", gate_build_release)
    g.run("artifact smoke: rgx --version", gate_artifact_smoke)
    g.run("python budget (py_prod ≤ budget.lines)", gate_python_budget)
    for script in OFFLINE_SCRIPTS:
        g.run_offline(script)

    corpus_root = _corpus_dir()
    # 语料 5 门：文件/目录不存在 ⇒ SKIP（--require-corpus 时判 FAIL）。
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
