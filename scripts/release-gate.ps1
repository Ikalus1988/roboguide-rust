# Release gate for roboguide-rust (borrowed from ai-robot-backup-checker test:release).
# Usage: pwsh scripts/release-gate.ps1                 # 5 fixed gates + 4 corpus gates (SKIP if no corpus)
#        pwsh scripts/release-gate.ps1 -RequireCorpus  # SKIP becomes FAIL (release host / sign-off)
#
# 工具链随仓走：rust-toolchain.toml 钉住 channel，cargo 版本低于该 pin 会在依赖解析
# 阶段直接失败（见 issue #1）。本机没有 cargo 时第一道门即 FAIL，不会假绿。
#
# Prints a per-step pass/fail table. Non-zero exit + "RELEASE GATE FAILED - DO NOT SHIP"
# means the release layer did not pass: do not ship. "RELEASE GATE PASSED" 只在
# **没有 SKIP** 时才等于「9/9」；有 SKIP 时最后一行为 PASSED x + SKIPPED n，落卷需写明。

param([switch]$RequireCorpus)

$ErrorActionPreference = "Continue"
Set-Location (Join-Path $PSScriptRoot "..")

$script:results = @()

function Invoke-Gate([string]$name, [scriptblock]$block) {
    Write-Host "---- $name"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    # 先清零：命令不存在/抛异常时若沿用上一条的 $LASTEXITCODE 就会假绿。
    $global:LASTEXITCODE = 0
    $err = $null
    try { & $block } catch { $err = $_; Write-Host "    ERROR: $($_.Exception.Message)" }
    $ok = (-not $err) -and ($LASTEXITCODE -eq 0)
    $sw.Stop()
    $script:results += [PSCustomObject]@{ Name = $name; Ok = $ok; Sec = [math]::Round($sw.Elapsed.TotalSeconds, 1); Kind = "gate" }
}

Invoke-Gate "cargo fmt --check" { cargo fmt --all -- --check }
Invoke-Gate "cargo clippy -D warnings" { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Gate "cargo test --workspace" { cargo test --workspace }
Invoke-Gate "cargo build --release" { cargo build --release --workspace }
Invoke-Gate "artifact smoke: rgx --version" {
    # 跨平台：Windows 侧产物带 .exe；可用 RGX_RELEASE_BIN 指向别处的二进制。
    $exe = if ($env:OS -eq "Windows_NT") { "rgx.exe" } else { "rgx" }
    $bin = if ($env:RGX_RELEASE_BIN) { $env:RGX_RELEASE_BIN } else { Join-Path "target/release" $exe }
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
        # SKIP 不等于 PASS：单列成 Kind=skip，-RequireCorpus 时判 FAIL。
        Write-Host "---- $name [SKIP: $file not found]"
        $script:results += [PSCustomObject]@{
            Name = $name
            Ok   = (-not $RequireCorpus)
            Sec  = 0
            Kind = "skip"
        }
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
    $tag = if ($r.Kind -eq "skip") { "SKIP" } elseif ($r.Ok) { "PASS" } else { "FAIL" }
    Write-Host ("{0}  {1}  {2}s" -f $tag, $r.Name, $r.Sec)
}
$failed = @($script:results | Where-Object { -not $_.Ok })
$skipped = @($script:results | Where-Object { $_.Kind -eq "skip" })
$passed = @($script:results | Where-Object { $_.Kind -eq "gate" -and $_.Ok })
$total = $script:results.Count

if ($failed.Count -gt 0) {
    Write-Host ""
    Write-Host ("RELEASE GATE FAILED - DO NOT SHIP ({0}/{1} passed, {2} skipped)" -f $passed.Count, $total, $skipped.Count)
    if ($skipped.Count -gt 0) {
        Write-Host "  skipped = no corpus: set `$env:RGX_CORPUS_DIR (default D:\roboguide-rust-data) or drop -RequireCorpus"
    }
    exit 1
}

Write-Host ""
if ($skipped.Count -eq 0) {
    Write-Host ("RELEASE GATE PASSED - ok to ship ({0}/{0} gates)" -f $total)
} else {
    # 有 SKIP 就不是 9/9：不许把它写进落卷判据当全绿。
    Write-Host ("RELEASE GATE PASSED (PARTIAL) - {0}/{1} gates ran, {2} SKIPPED (no corpus)" -f $passed.Count, $total, $skipped.Count)
    Write-Host "  落卷时写清「本地 5 门绿 + 4 门 SKIP」，全 9 门需采集机/发版机跑 -RequireCorpus。"
}
exit 0
