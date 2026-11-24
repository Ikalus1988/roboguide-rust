# Release gate for roboguide-rust (borrowed from ai-robot-backup-checker test:release).
# Usage: pwsh scripts/release-gate.ps1
# Prints a per-step pass/fail table. Non-zero exit + "RELEASE GATE FAILED - DO NOT SHIP"
# means the release layer did not pass: do not ship.

$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")

$script:results = @()

function Invoke-Gate([string]$name, [scriptblock]$block) {
    Write-Host "---- $name"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $block
    $ok = ($LASTEXITCODE -eq 0)
    $sw.Stop()
    $script:results += [PSCustomObject]@{ Name = $name; Ok = $ok; Sec = [math]::Round($sw.Elapsed.TotalSeconds, 1) }
}

Invoke-Gate "cargo fmt --check" { cargo fmt --all -- --check }
Invoke-Gate "cargo clippy -D warnings" { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Gate "cargo test --workspace" { cargo test --workspace }
Invoke-Gate "cargo build --release" { cargo build --release --workspace }
Invoke-Gate "artifact smoke: rgx --version" {
    $bin = "target\release\rgx.exe"
    if (-not (Test-Path $bin)) {
        Write-Host "missing $bin"
        $global:LASTEXITCODE = 1
        return
    }
    $out = & $bin --version
    Write-Host $out
    $raw = Get-Content "Cargo.toml" -Raw
    $m = [regex]::Match($raw, 'version = "([^"]+)"')
    $ver = $m.Groups[1].Value
    if ($ver -and $out -match [regex]::Escape($ver)) {
        $global:LASTEXITCODE = 0
    } else {
        Write-Host "version mismatch: expected $ver, got: $out"
        $global:LASTEXITCODE = 1
    }
}

# P1 layer: corpus sweep against tpLs.js oracle (comparable surface) + byte
# second-verification. Corpora live outside the repo (data policy); when the
# JSONL is absent the layer reports SKIP and does not block (e.g. CI without
# data). Regenerate JSONLs with scripts/crosscheck_tp.mjs / crosscheck_tpls.mjs.
$corpusDir = if ($env:RGX_CORPUS_DIR) { $env:RGX_CORPUS_DIR } else { "D:\roboguide-rust-data" }

function Invoke-Gate-Corpus([string]$name, [string]$file, [scriptblock]$block) {
    if (-not (Test-Path $file)) {
        Write-Host "---- $name [SKIP: $file not found]"
        $script:results += [PSCustomObject]@{ Name = "$name [SKIP no corpus]"; Ok = $true; Sec = 0 }
        return
    }
    Invoke-Gate $name $block
}

Invoke-Gate-Corpus "tpcheck: 527 .tp vs tpLs oracle" "$corpusDir\tpcheck_corpus.jsonl" {
    cargo run -q -p rgx-cli -- fmt tpcheck "$corpusDir\tpcheck_corpus.jsonl"
}
Invoke-Gate-Corpus "tpbytes: position byte round-trip" "$corpusDir\tpcheck_corpus.jsonl" {
    cargo run -q -p rgx-cli -- fmt tpbytes "$corpusDir\tpcheck_corpus.jsonl"
}
Invoke-Gate-Corpus "crosscheck: .ls/.tp pairs vs tpLs oracle" "$corpusDir\ls_pairs_rg_all.jsonl" {
    cargo run -q -p rgx-cli -- fmt crosscheck "$corpusDir\ls_pairs_rg_all.jsonl"
}
Invoke-Gate-Corpus "golden selfcheck: G1.5 zero-claim" "$corpusDir\golden" {
    cargo run -q -p rgx-cli -- golden selfcheck "$corpusDir\golden"
}

# P2+ layers land here: golden diff regression.

Write-Host ""
Write-Host "===================================================="
foreach ($r in $script:results) {
    $tag = if ($r.Ok) { "PASS" } else { "FAIL" }
    Write-Host ("{0}  {1}  {2}s" -f $tag, $r.Name, $r.Sec)
}
$failed = @($script:results | Where-Object { -not $_.Ok })
if ($failed.Count -gt 0) {
    Write-Host ""
    Write-Host "RELEASE GATE FAILED - DO NOT SHIP"
    exit 1
}
Write-Host ""
Write-Host "RELEASE GATE PASSED - ok to ship"
exit 0
