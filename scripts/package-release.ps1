# Package release for roboguide-rust (dev-snapshot / versioned zip + hashes).
# Usage: pwsh scripts/package-release.ps1 [-SkipGate] [-NoKtrans] [-KtransPath <path>]
# Produces in dist/:
#   rgx.exe                    - fixed-name internal deliverable
#   rgx-gui.exe                - workbench GUI (M1, built with feature=workbench)
#   ktrans.exe                 - FANUC WinOLPC tool bundled for internal use (unless -NoKtrans)
#   rgx-v{ver}-win-x64.zip     - rgx.exe + rgx-gui.exe + ktrans.exe + BUNDLED.txt + README + licenses
#   SHA256SUMS                 - hashes for zip, exes and bundled ktrans (LF line endings)
#   BUNDLED.txt                - source/bytes/sha256/license note for bundled components
# Non-zero exit = do not ship.

param(
    [switch]$SkipGate,
    [switch]$NoKtrans,
    [string]$KtransPath = $env:RGX_KTRANS
)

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

# target 目录跟门禁同一个决议：CARGO_TARGET_DIR > 仓内 target
$targetRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path (Get-Location) "target" }
$bin = Join-Path $targetRoot "release\rgx.exe"
$guiBin = Join-Path $targetRoot "release\rgx-gui.exe"

# 显式编两件（incremental；-SkipGate 时也能保证产物是当前树）
cargo build --release -p rgx-cli --bin rgx
if ($LASTEXITCODE -ne 0) {
    Write-Host "package: rgx build failed - aborting"
    exit 1
}
# workbench GUI（M1）：随包分发；在此构建（release-gate 快层不拉 Bevy，章程 CI 预算条款）
cargo build --release -p rgx-viz --features workbench --bin rgx-gui
if ($LASTEXITCODE -ne 0) {
    Write-Host "package: rgx-gui build failed - aborting"
    exit 1
}
if (-not (Test-Path -LiteralPath $bin)) {
    Write-Host "package: missing $bin after build"
    exit 1
}
if (-not (Test-Path -LiteralPath $guiBin)) {
    Write-Host "package: missing $guiBin after build"
    exit 1
}

# ktrans.exe（FANUC 闭源 WinOLPC 工具）：内网包默认带上；公网包显式 -NoKtrans
$ktransSrc = $null
if (-not $NoKtrans) {
    $cands = @()
    if ($KtransPath) { $cands += $KtransPath }
    if ($env:RGX_KTRANS) { $cands += $env:RGX_KTRANS }
    $cands += @(
        "D:\program\fanuc roboguide\WinOLPC\bin\ktrans.exe",
        "D:\program\roboguide\WinOLPC\bin\ktrans.exe",
        (Join-Path $env:ProgramFiles "FANUC\ROBOGUIDE\WinOLPC\bin\ktrans.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "FANUC\ROBOGUIDE\WinOLPC\bin\ktrans.exe")
    )
    foreach ($c in ($cands | Where-Object { $_ })) {
        if (Test-Path -LiteralPath $c -PathType Leaf) {
            $ktransSrc = (Resolve-Path -LiteralPath $c).Path
            break
        }
    }
    if (-not $ktransSrc) {
        Write-Host "package: ktrans.exe not found (pass -KtransPath <ktrans.exe>, or -NoKtrans for a public/no-ktrans build)"
        exit 1
    }
}

$dist = "dist"
$stage = Join-Path $dist "stage"
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null

Copy-Item $bin (Join-Path $dist "rgx.exe")
Copy-Item $bin (Join-Path $stage "rgx.exe")
Copy-Item $guiBin (Join-Path $dist "rgx-gui.exe")
Copy-Item $guiBin (Join-Path $stage "rgx-gui.exe")
if ($ktransSrc) {
    Copy-Item $ktransSrc (Join-Path $dist "ktrans.exe")
    Copy-Item $ktransSrc (Join-Path $stage "ktrans.exe")
}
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
foreach ($cap in @(
    "scan",
    "golden selfcheck",
    "fmt tpcheck",
    "fmt tpbytes",
    "fmt crosscheck",
    "fmt svcheck",
    "fmt roundtrip",
    "check",
    "emit ls"
)) {
    if ($usage -notmatch [regex]::Escape($cap)) {
        Write-Host "package: capability missing in binary: '$cap' (stale build?)"
        Write-Host "usage was: $usage"
        exit 1
    }
}
Write-Host "capability fingerprint: OK"

# smoke: rgx-gui --version（GUI 零参数会开窗，不能当无头 smoke；用版本出口验新鲜度）
$guiOut = & (Join-Path $stage "rgx-gui.exe") --version 2>&1 | Out-String
if ($LASTEXITCODE -ne 0 -or $guiOut -notmatch [regex]::Escape($ver) -or $guiOut -notmatch "rgx-gui") {
    Write-Host "package: rgx-gui smoke failed (exit=$LASTEXITCODE)"
    Write-Host "output was: $guiOut"
    exit 1
}
Write-Host "rgx-gui smoke: OK ($($guiOut.Trim()))"

# 打包清单 + BUNDLED.txt（来源/字节/sha256/许可提醒）
$exeBytes = (Get-Item (Join-Path $stage "rgx.exe")).Length
$guiBytes = (Get-Item (Join-Path $stage "rgx-gui.exe")).Length
$exeHash = (Get-FileHash (Join-Path $stage "rgx.exe") -Algorithm SHA256).Hash.ToLower()
$guiHash = (Get-FileHash (Join-Path $stage "rgx-gui.exe") -Algorithm SHA256).Hash.ToLower()
$bundled = @()
$bundled += "roboguide-rust $ver Windows x64 package"
$bundled += ""
$bundled += "rgx.exe      bytes=$exeBytes  sha256=$exeHash  license=MIT OR Apache-2.0"
$bundled += "rgx-gui.exe  bytes=$guiBytes  sha256=$guiHash  license=MIT OR Apache-2.0 (uses Bevy/egui third-party crates)"
$ktransHash = $null
if ($ktransSrc) {
    $ktStage = Join-Path $stage "ktrans.exe"
    $ktransHash = (Get-FileHash $ktStage -Algorithm SHA256).Hash.ToLower()
    $ktBytes = (Get-Item $ktStage).Length
    $bundled += "ktrans.exe   bytes=$ktBytes  sha256=$ktransHash  source=local FANUC ROBOGUIDE WinOLPC installation  license=FANUC proprietary; internal-use package only; do not redistribute publicly"
} else {
    $bundled += "ktrans.exe   NOT BUNDLED (-NoKtrans): public/no-ktrans build"
}
$bundledText = ($bundled -join "`r`n") + "`r`n"
[System.IO.File]::WriteAllText((Join-Path $stage "BUNDLED.txt"), $bundledText, [System.Text.Encoding]::UTF8)
Copy-Item (Join-Path $stage "BUNDLED.txt") (Join-Path $dist "BUNDLED.txt")

$zipName = "rgx-v$ver-win-x64.zip"
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath (Join-Path $dist $zipName) -Force

# zip 内容自检：防「文件在 stage 但没进 zip」
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [System.IO.Compression.ZipFile]::OpenRead((Join-Path $dist $zipName))
try {
    $names = @($zip.Entries | ForEach-Object { $_.FullName })
} finally {
    $zip.Dispose()
}
$required = @("rgx.exe", "rgx-gui.exe", "BUNDLED.txt", "README.md", "LICENSE-APACHE", "LICENSE-MIT")
if ($ktransSrc) { $required += "ktrans.exe" }
foreach ($name in $required) {
    if ($names -notcontains $name) {
        Write-Host "package: zip missing entry '$name' (entries: $($names -join ', '))"
        exit 1
    }
}
Write-Host "zip contents: OK ($($names.Count) entries)"

$zipHash = (Get-FileHash (Join-Path $dist $zipName) -Algorithm SHA256).Hash.ToLower()
# LF 行尾：SHA256SUMS 要能在 Unix 侧 sha256sum -c 直接校验（CRLF 会噎住）
$sumsLines = @(
    "$zipHash  $zipName",
    "$exeHash  rgx.exe",
    "$guiHash  rgx-gui.exe"
)
if ($ktransHash) { $sumsLines += "$ktransHash  ktrans.exe" }
$sums = ($sumsLines -join "`n") + "`n"
[System.IO.File]::WriteAllText((Join-Path $dist "SHA256SUMS"), $sums, [System.Text.Encoding]::ASCII)

Remove-Item $stage -Recurse -Force

Write-Host ""
Write-Host "PACKAGE OK - dist\$zipName"
Get-ChildItem $dist | ForEach-Object { Write-Host ("  {0}  {1} bytes" -f $_.Name, $_.Length) }
exit 0
