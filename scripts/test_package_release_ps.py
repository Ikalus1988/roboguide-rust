#!/usr/bin/env python3
"""`package-release.ps1` 的 `-RequireCorpus` 透传 —— 离线判据（issue #265/#275 生产防回归）。

## 覆盖

- `scripts/package-release.ps1` 语法解析（`[Parser]::ParseFile`，无错）；
- `-RequireCorpus` **透传到 `release-gate.ps1`**：带该开关时给 release-gate 传 `-RequireCorpus`，
  不带时不传（默认调试行为不破坏）；
- 门禁失败 ⇒ 打包中止（非零退出，不默默放行）。

做法：在临时迷你仓里放真实的 `package-release.ps1` + 一个 **桩** `release-gate.ps1`
（只记录收到的 `-RequireCorpus` 并以 1 退出，避免真的去跑 cargo/门禁）。因此本测试
不需要 cargo、不连真机、不读真语料。

没有 `pwsh` 的机器上打印 SKIP 并返回 0（不阻塞只装了 Python 的机器）。

跑法::

    python scripts/test_package_release_ps.py
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

REPO = Path(__file__).resolve().parent.parent
PS1 = REPO / "scripts" / "package-release.ps1"

FAILED: list[str] = []
CHECKS = 0

GATE_STUB = """param([switch]$RequireCorpus)
if ($env:RGX_PS_GATE_LOG) {
    Set-Content -Path $env:RGX_PS_GATE_LOG -Value ("RequireCorpus=" + $RequireCorpus) -Encoding ascii
}
exit 1
"""


def check(name: str, cond: bool, detail: str = "") -> None:
    global CHECKS
    CHECKS += 1
    if cond:
        print(f"  [PASS] {name}")
    else:
        FAILED.append(name)
        print(f"  [FAIL] {name}" + (f"  —— {detail}" if detail else ""))


def find_pwsh() -> str | None:
    for c in ("pwsh", "pwsh.exe"):
        p = shutil.which(c)
        if p:
            # WSL 里可能通过 Windows PATH 看到 pwsh.exe；它无法访问 /tmp 的 POSIX 路径，
            # 且本测试是 package-release.ps1 的 Windows 侧判据 ⇒ 非 Windows 上只认原生 pwsh。
            if os.name != "nt" and p.lower().endswith(".exe"):
                return None
            return p
    # Windows 上 which 有时找不到 WindowsApps 里的 pwsh；再探 Get-Command 不划算，直接 None
    return None


def parse_ok(pwsh: str) -> tuple[bool, str]:
    cmd = (
        "$e=$null;$t=$null;"
        f"[void][System.Management.Automation.Language.Parser]::ParseFile('{PS1.as_posix()}',"
        "[ref]$t,[ref]$e);"
        "if($e.Count -gt 0){$e|ForEach-Object{$_.Message};exit 1}else{exit 0}"
    )
    r = subprocess.run(
        [pwsh, "-NoProfile", "-Command", cmd],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return r.returncode == 0, (r.stdout + r.stderr).strip()


def run_pkg(pwsh: str, root: Path, args: list[str], log: Path) -> subprocess.CompletedProcess:
    env = os.environ.copy()
    env["RGX_PS_GATE_LOG"] = str(log)
    env.pop("RGX_KTRANS", None)
    return subprocess.run(
        [pwsh, "-NoProfile", "-File", str(root / "scripts" / "package-release.ps1"), *args],
        cwd=str(root),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
    )


def build_repo() -> Path:
    root = Path(tempfile.mkdtemp(prefix="rgx_pkg_ps_"))
    (root / "scripts").mkdir()
    shutil.copy2(PS1, root / "scripts" / "package-release.ps1")
    (root / "scripts" / "release-gate.ps1").write_text(GATE_STUB, encoding="utf-8", newline="\n")
    return root


def main() -> int:
    pwsh = find_pwsh()
    if not pwsh:
        print("SKIP: 本机无 pwsh —— package-release.ps1 的 -RequireCorpus 透传无法在此机器验证")
        return 0

    print(f"== 0 前提：package-release.ps1 语法解析（pwsh={pwsh}）")
    ok, detail = parse_ok(pwsh)
    check("package-release.ps1 语法无错", ok, detail)
    if not ok:
        return 1

    print("\n== 1 带 -RequireCorpus ⇒ 透传给 release-gate 且打包中止（非零）")
    root = build_repo()
    try:
        log = root / "gate-args.log"
        r = run_pkg(pwsh, root, ["-RequireCorpus"], log)
        check("打包退出码非 0（门禁失败即中止）", r.returncode != 0, f"rc={r.returncode}")
        check("release-gate 收到 -RequireCorpus=True", log.is_file() and "RequireCorpus=True" in log.read_text(), log.read_text() if log.is_file() else "<no log>")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("\n== 2 不带 -RequireCorpus ⇒ 不传（默认调试行为不破坏）")
    root = build_repo()
    try:
        log = root / "gate-args.log"
        r = run_pkg(pwsh, root, [], log)
        check("打包退出码非 0（门禁失败即中止）", r.returncode != 0, f"rc={r.returncode}")
        check("release-gate 收到 -RequireCorpus=False", log.is_file() and "RequireCorpus=False" in log.read_text(), log.read_text() if log.is_file() else "<no log>")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print("\n== 3 -SkipGate ⇒ 不调用 release-gate（门禁被显式跳过）")
    root = build_repo()
    try:
        log = root / "gate-args.log"
        run_pkg(pwsh, root, ["-SkipGate", "-RequireCorpus"], log)
        check("-SkipGate 时不写 gate 参数日志（未调用 release-gate）", not log.is_file(), "log 存在说明 -SkipGate 后仍调了门禁")
    finally:
        shutil.rmtree(root, ignore_errors=True)

    print()
    if FAILED:
        print(f"FAIL: {CHECKS - len(FAILED)}/{CHECKS} 通过；未过：{FAILED}")
        return 1
    print(f"PASS: package-release.ps1 -RequireCorpus 透传 {CHECKS}/{CHECKS} 条判据全过")
    return 0


if __name__ == "__main__":
    sys.exit(main())
