# DSD Umbra Windows staging & packaging script (M7-18, ADR-0011).
# Produces:
#   dist\latest\                                (runnable staged tree + BUILD-INFO.txt)
#   dist\installer\DSD-Umbra-<ver>-win-x64-portable.zip
#   dist\installer\DSD-Umbra-<ver>-win-x64.msi  (when `wix` CLI is installed)
param(
    [string]$Version = "0.0.1",
    [string]$StageDir = "dist\latest",
    [string]$OutDir = "dist\installer",
    [string]$ExePath = "target\release\umbra-app.exe",
    [string]$VcpkgBin = "vcpkg_installed\x64-windows\bin"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path $ExePath)) {
    throw "Release binary not found: $ExePath (run cargo build --release --features full -p umbra-app)"
}

New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# Clear previous staged binaries/assets cleanly while preserving directory handle.
Get-ChildItem -Path $StageDir -Force | Remove-Item -Recurse -Force

Copy-Item $ExePath (Join-Path $StageDir "umbra-app.exe") -Force
Copy-Item "assets" (Join-Path $StageDir "assets") -Recurse -Force
Copy-Item "shaders" (Join-Path $StageDir "shaders") -Recurse -Force
Copy-Item "THIRD_PARTY_NOTICES.md" (Join-Path $StageDir "THIRD_PARTY_NOTICES.md") -Force
Copy-Item "LICENSE" (Join-Path $StageDir "LICENSE") -Force

if (Test-Path $VcpkgBin) {
    Get-ChildItem -Path $VcpkgBin -Filter "*.dll" | Copy-Item -Destination $StageDir -Force
}

$sha = (git rev-parse --short HEAD 2>$null)
$buildInfo = @"
product=DSD Umbra
version=$Version
commit=$sha
built_at=$(Get-Date -Format o)
profile=release-full
models_bundled=false (ADR-0008 on-demand download only)
ffmpeg_linking=dynamic-lgpl (ADR-0005)
"@
Set-Content -Path (Join-Path $StageDir "BUILD-INFO.txt") -Value $buildInfo -Encoding UTF8

# Smoke check staged binary
& (Join-Path $StageDir "umbra-app.exe") --info | Out-Null
if ($LASTEXITCODE -ne 0) {
    throw "Staged binary failed --info check (exit $LASTEXITCODE)"
}

# Brief pause lets Windows Defender/OS release the handle after --info before zipping.
Start-Sleep -Milliseconds 500
$zipPath = Join-Path $OutDir "DSD-Umbra-$Version-win-x64-portable.zip"
if (Test-Path $zipPath) { Remove-Item -Force $zipPath }
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $zipPath -CompressionLevel Optimal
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
