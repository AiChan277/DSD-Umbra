# DSD Umbra Windows staging & packaging script (M7-18, ADR-0011).
# Produces:
#   dist\latest\                                (runnable staged tree + BUILD-INFO.txt + licenses\)
#   dist\installer\DSD-Umbra-<ver>-win-x64-portable.zip
#   dist\installer\DSD-Umbra-<ver>-win-x64.msi  (when `wix` CLI is installed)
param(
    [string]$Version = "0.0.1",
    [string]$StageDir = "dist\latest",
    [string]$OutDir = "dist\installer",
    [string]$ExePath = "target\release\umbra-app.exe",
    [string]$VcpkgBin = "vcpkg_installed\x64-windows\bin",
    [string]$VcpkgShare = "vcpkg_installed\x64-windows\share"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot

if (-not (Test-Path $ExePath)) {
    throw "Release binary not found: $ExePath (run cargo build --release --features full -p umbra-app)"
}

New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Clear previous staged binaries/assets cleanly while preserving directory handle.
Get-ChildItem -Path $StageDir -Force | Remove-Item -Recurse -Force

Copy-Item $ExePath (Join-Path $StageDir "umbra-app.exe") -Force
Copy-Item "shaders" (Join-Path $StageDir "shaders") -Recurse -Force
Copy-Item "THIRD_PARTY_NOTICES.md" (Join-Path $StageDir "THIRD_PARTY_NOTICES.md") -Force
Copy-Item "LICENSE" (Join-Path $StageDir "LICENSE") -Force

# Copy runtime assets while excluding upstream font downloads (`A-L-09`: `assets/fonts/_upstream`).
$AssetsDst = Join-Path $StageDir "assets"
$AssetsSrcFull = (Resolve-Path "assets").Path
Get-ChildItem -Path $AssetsSrcFull -Recurse -File | Where-Object {
    $_.FullName -notmatch '[\\/]fonts[\\/]_upstream([\\/]|$)'
} | ForEach-Object {
    $rel = $_.FullName.Substring($AssetsSrcFull.Length).TrimStart('\', '/')
    $targetFile = Join-Path $AssetsDst $rel
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $targetFile) | Out-Null
    Copy-Item $_.FullName $targetFile -Force
}

# Copy only vcpkg runtime DLLs reachable in the static PE import tree of umbra-app.exe (`A-L-08`).
$CopiedDlls = @()
if (Test-Path $VcpkgBin) {
    $dllList = python -I (Join-Path $PSScriptRoot "collect_notices.py") runtime-dlls --exe $ExePath --vcpkg-bin $VcpkgBin
    if ($LASTEXITCODE -ne 0) {
        throw "collect_notices.py runtime-dlls failed ($LASTEXITCODE)"
    }
    foreach ($dllPath in $dllList) {
        if (-not [string]::IsNullOrWhiteSpace($dllPath) -and (Test-Path $dllPath)) {
            Copy-Item $dllPath -Destination $StageDir -Force
            $CopiedDlls += (Split-Path -Leaf $dllPath)
        }
    }
}

# Stage FFmpeg LGPL notice, configure line, vcpkg copyrights, and Rust crate notice inventory (`A-L-01..03`).
$StagedExe = Join-Path $StageDir "umbra-app.exe"
$NoticeJsonRaw = python -I (Join-Path $PSScriptRoot "collect_notices.py") stage-licenses --exe $StagedExe --vcpkg-share $VcpkgShare --stage-dir $StageDir --repo-root $RepoRoot
if ($LASTEXITCODE -ne 0) {
    throw "collect_notices.py stage-licenses failed ($LASTEXITCODE)"
}
$NoticeInfo = $NoticeJsonRaw | ConvertFrom-Json

$sha = (git rev-parse --short HEAD 2>$null)
$dllCsv = ($CopiedDlls -join ", ")
$buildInfo = @"
product=DSD Umbra
version=$Version
commit=$sha
built_at=$(Get-Date -Format o)
profile=release-full
models_bundled=false (ADR-0008 on-demand download only)
ffmpeg_linking=dynamic-lgpl (ADR-0005)
ffmpeg_configure=$($NoticeInfo.ffmpeg_configure)
shipped_dlls=$dllCsv
notices_dir=licenses\
"@
Set-Content -Path (Join-Path $StageDir "BUILD-INFO.txt") -Value $buildInfo -Encoding UTF8

# Smoke check staged binary
& $StagedExe --info | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "Staged binary failed --info check (exit $LASTEXITCODE)"
}

# Wait briefly and retry Compress-Archive so Windows Defender/OS can release exclusive scan locks after --info.
$zipPath = Join-Path $OutDir "DSD-Umbra-$Version-win-x64-portable.zip"
$zipDone = $false
for ($attempt = 1; $attempt -le 10; $attempt++) {
    Start-Sleep -Milliseconds (500 * $attempt)
    if (Test-Path $zipPath) { Remove-Item -Force $zipPath -ErrorAction SilentlyContinue }
    try {
        Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $zipPath -CompressionLevel Optimal
        $zipDone = $true
        break
    } catch {
        if ($attempt -eq 10) { throw }
    }
}
if (-not $zipDone) { throw "Compress-Archive did not complete for $zipPath" }
Write-Host "wrote $zipPath"

$wix = Get-Command wix -ErrorAction SilentlyContinue
if ($null -ne $wix) {
    $msiPath = Join-Path $OutDir "DSD-Umbra-$Version-win-x64.msi"
    & $wix.Source build "packaging\windows\dsd-umbra.wxs" -d "StageDir=$((Resolve-Path $StageDir).Path)" -o $msiPath
    if ($LASTEXITCODE -ne 0) {
        throw "wix build failed (exit $LASTEXITCODE)"
    }
    Write-Host "wrote $msiPath"
} else {
    Write-Host "note: wix CLI not installed; portable zip created, MSI skipped (ADR-0011)"
}
