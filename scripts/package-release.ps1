# Package release for roboguide-rust (dev-snapshot / versioned zip + hashes).
# Usage: pwsh scripts/package-release.ps1 [-SkipGate]
# Produces in dist/:
#   rgx.exe                    - fixed-name internal deliverable
#   rgx-gui.exe                - workbench GUI (M1, built with feature=workbench)
#   rgx-v{ver}-win-x64.zip     - rgx.exe + rgx-gui.exe + README + licenses
#   SHA256SUMS                 - hashes for zip and both exes
# Non-zero exit = do not ship.

param([switch]$SkipGate)

$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

if (-not $SkipGate) {
    pwsh scripts/release-gate.ps1
    if ($LASTEXITCODE -ne 0) {
        Write-Host "package: release gate failed - aborting"
        exit 1
    }
}

$raw = Get-Content "Cargo.toml" -Raw
$m = [regex]::Match($raw, 'version = "([^"]+)"')
if (-not $m.Success) {
    Write-Host "package: cannot read workspace version from Cargo.toml"
    exit 1
}
$ver = $m.Groups[1].Value
$bin = "target\release\rgx.exe"
if (-not (Test-Path $bin)) {
    Write-Host "package: missing $bin (run release gate / cargo build --release first)"
    exit 1
}

# workbench GUI（M1）：随包分发；在此构建（release-gate 快层不拉 Bevy，章程 CI 预算条款）
$guiBin = "target\release\rgx-gui.exe"
cargo build --release -p rgx-viz --features workbench --bin rgx-gui
if ($LASTEXITCODE -ne 0) {
    Write-Host "package: rgx-gui build failed - aborting"
    exit 1
}
if (-not (Test-Path $guiBin)) {
    Write-Host "package: missing $guiBin after build"
    exit 1
}

$dist = "dist"
$stage = Join-Path $dist "stage"
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null

Copy-Item $bin (Join-Path $dist "rgx.exe")
Copy-Item $bin (Join-Path $stage "rgx.exe")
Copy-Item $guiBin (Join-Path $dist "rgx-gui.exe")
Copy-Item $guiBin (Join-Path $stage "rgx-gui.exe")
Copy-Item "README.md" $stage
Copy-Item "LICENSE-APACHE" $stage
Copy-Item "LICENSE-MIT" $stage

# smoke: fixed-name deliverable must be byte-identical and report the version
$h1 = (Get-FileHash $bin -Algorithm SHA256).Hash
$h2 = (Get-FileHash (Join-Path $dist "rgx.exe") -Algorithm SHA256).Hash
if ($h1 -ne $h2) {
    Write-Host "package: hash mismatch between $bin and staged rgx.exe"
    exit 1
}
$out = & (Join-Path $stage "rgx.exe") --version
Write-Host "smoke: $out"
if ($out -notmatch [regex]::Escape($ver)) {
    Write-Host "package: version mismatch: expected $ver"
    exit 1
}

# capability fingerprint: guard against a version-identical stale binary
# (happened once: an identical version string hid a one-commit-old build).
# every shipped subcommand must appear in the binary's usage line.
$usage = & (Join-Path $stage "rgx.exe") __fingerprint__ 2>&1 | Out-String
foreach ($cap in @("scan", "golden selfcheck", "fmt tpcheck", "fmt tpbytes", "fmt crosscheck", "fmt svcheck", "fmt roundtrip")) {
    if ($usage -notmatch [regex]::Escape($cap)) {
        Write-Host "package: capability missing in binary: '$cap' (stale build?)"
        Write-Host "usage was: $usage"
        exit 1
    }
}
Write-Host "capability fingerprint: OK"

# smoke: rgx-gui 无参必须打用法行并以退出码 2 退出（防错包/防哑火）
$guiOut = & (Join-Path $stage "rgx-gui.exe") 2>&1 | Out-String
if ($LASTEXITCODE -ne 2 -or $guiOut -notmatch "usage: rgx-gui") {
    Write-Host "package: rgx-gui smoke failed (exit=$LASTEXITCODE)"
    Write-Host "output was: $guiOut"
    exit 1
}
Write-Host "rgx-gui smoke: OK"

$zipName = "rgx-v$ver-win-x64.zip"
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath (Join-Path $dist $zipName) -Force

$zipHash = (Get-FileHash (Join-Path $dist $zipName) -Algorithm SHA256).Hash.ToLower()
$exeHash = (Get-FileHash (Join-Path $dist "rgx.exe") -Algorithm SHA256).Hash.ToLower()
$guiHash = (Get-FileHash (Join-Path $dist "rgx-gui.exe") -Algorithm SHA256).Hash.ToLower()
# LF 行尾：SHA256SUMS 要能在 Unix 侧 sha256sum -c 直接校验（CRLF 会噎住）
$sums = "$zipHash  $zipName`n$exeHash  rgx.exe`n$guiHash  rgx-gui.exe`n"
[System.IO.File]::WriteAllText((Join-Path $dist "SHA256SUMS"), $sums, [System.Text.Encoding]::ASCII)

Remove-Item $stage -Recurse -Force

Write-Host ""
Write-Host "PACKAGE OK - dist\$zipName"
Get-ChildItem $dist | ForEach-Object { Write-Host ("  {0}  {1} bytes" -f $_.Name, $_.Length) }
exit 0
