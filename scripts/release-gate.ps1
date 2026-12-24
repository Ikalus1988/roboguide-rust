# Release gate for roboguide-rust — Windows/PowerShell 入口。
#
# Usage: pwsh scripts/release-gate.ps1                 # 6 fixed + 5 corpus gates = 11 (SKIP if no corpus)
#        pwsh scripts/release-gate.ps1 -RequireCorpus  # SKIP becomes FAIL (release host / sign-off)
#
# ## 为什么这层变薄了（2026-12-02 移植 macOS）
#
# 门禁逻辑原先整段写死在本文件里，macOS/WSL 默认没有 pwsh ⇒ 离线内核明明能跑，
# 却卡在「没有 PowerShell」。核心检查抽成 `scripts/gate_core.py`（OS 无关），
# 本文件与 `scripts/gate.sh` 都只做入口，**判据只有一份**，避免双份脚本漂移。
# 判据清单、SKIP ≠ PASS 口径见 gate_core.py 模块 docstring。
#
# 工具链随仓走：rust-toolchain.toml 钉住 channel，cargo 版本低于该 pin 会在依赖解析
# 阶段直接失败（见 issue #1）。本机没有 cargo 时第一道门即 FAIL，不会假绿。

param([switch]$RequireCorpus)

$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")

$py = $null
foreach ($c in @("python", "python3", "py")) {
    $cmd = Get-Command $c -ErrorAction SilentlyContinue
    if ($cmd) { $py = $cmd.Source; break }
}
if (-not $py) {
    Write-Host "FATAL: no python/python3/py on PATH — cannot run gate_core.py"
    exit 1
}

$gateArgs = @()
if ($RequireCorpus) { $gateArgs += "--require-corpus" }

& $py scripts/gate_core.py @gateArgs
exit $LASTEXITCODE
