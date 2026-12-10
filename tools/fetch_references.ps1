<#
.SYNOPSIS
  Download the reference documents listed in docs/reference/MANIFEST.toml into
  docs/reference/_external/ (gitignored) and verify their SHA-256 digests.
  Documents are copyrighted; this script never copies them anywhere else.
.PARAMETER Id
  Only fetch the given document ids (default: all).
.PARAMETER Force
  Re-download even if the file exists.
#>
param([string[]]$Id = @(), [switch]$Force)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
$Manifest = Join-Path $RepoRoot 'docs\reference\MANIFEST.toml'
$OutDir = Join-Path $RepoRoot 'docs\reference\_external'
New-Item -ItemType Directory -Force $OutDir | Out-Null

# Minimal TOML reader for the [[doc]] tables of this manifest (key = "string").
$docs = @()
$cur = $null
foreach ($line in Get-Content $Manifest) {
    if ($line -match '^\s*\[\[(\w+)\]\]') {
        if ($cur) { $docs += $cur }
        $cur = if ($matches[1] -eq 'doc') { @{} } else { $null }
        continue
    }
    if ($cur -and $line -match '^\s*(\w+)\s*=\s*"(.*)"\s*$') { $cur[$matches[1]] = $matches[2] }
}
if ($cur) { $docs += $cur }

$failed = 0
foreach ($d in $docs) {
    if ($Id.Count -gt 0 -and $Id -notcontains $d.id) { continue }
    $dest = Join-Path $OutDir $d.file
    if (($Force -or -not (Test-Path $dest)) -and $d.local) {
        $src = $d.local -replace '\\\\', '\'
        if (-not (Test-Path $src)) {
            Write-Warning "$($d.id): local file not found: $src (install DaVinci Resolve there or skip this id)"
            $failed++
            continue
        }
        Write-Host "copy $($d.id): $src"
        Copy-Item -LiteralPath $src -Destination $dest -Force
    }
    if ($Force -or -not (Test-Path $dest)) {
        Write-Host "download $($d.id): $($d.url)"
        try {
            Invoke-WebRequest -Uri $d.url -OutFile $dest -UseBasicParsing -UserAgent 'DSD-Umbra-reference-fetch'
        } catch {
            Write-Warning "$($d.id): download failed: $($_.Exception.Message)"
            $failed++
            continue
        }
    }
    $hash = (Get-FileHash -Algorithm SHA256 $dest).Hash.ToLowerInvariant()
    $size = (Get-Item $dest).Length
    if ([string]::IsNullOrEmpty($d.sha256)) {
        Write-Host ("{0,-7} {1,12:n0} bytes  sha256 = `"{2}`"  (not pinned)" -f $d.id, $size, $hash) -ForegroundColor Yellow
    } elseif ($d.sha256 -ne $hash) {
        Write-Warning "$($d.id): SHA-256 mismatch (expected $($d.sha256), got $hash). Publisher may have updated the file."
        $failed++
    } else {
        Write-Host ("{0,-7} {1,12:n0} bytes  ok" -f $d.id, $size) -ForegroundColor Green
    }
}
exit ([int]($failed -gt 0))
