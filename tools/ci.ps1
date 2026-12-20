<#
.SYNOPSIS
  DSD Umbra local CI. Runs every verification gate in the order AGENTS.md requires.
  Exit code 0 only when all gates pass. Used by agents at the end of every subtask.

.PARAMETER Quick
  Skip the native CMake/CTest build (Rust + shaders + golden only).
.PARAMETER UpdateGolden
  Re-render golden images into tests/golden/expected (requires a human-reviewed commit).
.PARAMETER Full
  Configure the windows-full preset (FFmpeg/OCIO/Assimp/ozz via vcpkg) and test the
  cargo features of umbra-ffi. Requires VCPKG_ROOT.
#>
param(
    [switch]$Quick,
    [switch]$UpdateGolden,
    [switch]$Full
)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

function Invoke-Step {
    param([string]$Title, [scriptblock]$Action)
    Write-Host "`n=== $Title ===" -ForegroundColor Cyan
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $Action
    if ($LASTEXITCODE -ne 0) { throw "Gate failed ($LASTEXITCODE): $Title" }
    Write-Host ("--- ok ({0:n1}s)" -f $sw.Elapsed.TotalSeconds) -ForegroundColor DarkGray
}

function Import-MsvcEnv {
    $savedVcpkg = $env:VCPKG_ROOT
    if (-not (Get-Command cl.exe -ErrorAction SilentlyContinue)) {
        $candidates = @(
            'D:\VS2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat',
            "${env:ProgramFiles}\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat",
            "${env:ProgramFiles}\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat"
        )
        $vcvars = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $vcvars) { throw 'vcvars64.bat not found; install VS 2022 Build Tools (Desktop C++)' }
        $lines = cmd /c "`"$vcvars`" >nul && set"
        foreach ($line in $lines) {
            if ($line -match '^([^=]+)=(.*)$') { [System.Environment]::SetEnvironmentVariable($matches[1], $matches[2]) }
        }
    }
    if ($savedVcpkg) { $env:VCPKG_ROOT = $savedVcpkg }
    $vsCmake = 'D:\VS2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin'
    if (Test-Path $vsCmake) { $env:PATH = "$vsCmake;$env:PATH" }
}

try {
    Import-MsvcEnv
    $vcpkgBin = Join-Path $RepoRoot 'vcpkg_installed\x64-windows\bin'
    if (Test-Path $vcpkgBin) { $env:PATH = "$vcpkgBin;$env:PATH" }
    $app = Join-Path $RepoRoot 'target\debug\umbra-app.exe'

    if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '2' }
    if (-not $env:CARGO_PROFILE_DEV_DEBUG) { $env:CARGO_PROFILE_DEV_DEBUG = 'line-tables-only' }
    if (-not $env:CARGO_PROFILE_TEST_DEBUG) { $env:CARGO_PROFILE_TEST_DEBUG = 'line-tables-only' }
    $jobs = $env:CARGO_BUILD_JOBS
    $prevRequireFull = $env:UMBRA_REQUIRE_FULL_BACKENDS

    Invoke-Step 'G0 static gates (no emoji, task-tagged TODOs, STATUS.md)' {
        python "$RepoRoot\tools\check_gates.py"
    }
    if (Get-Command cargo-deny -ErrorAction SilentlyContinue) {
        Invoke-Step 'G0.5 cargo deny (licenses, bans, sources)' {
            cargo deny check licenses bans sources
        }
    }
    Invoke-Step 'G1 cargo fmt --check' { cargo fmt --all -- --check }
    Invoke-Step 'G2 cargo clippy -D warnings' { cargo clippy -j $jobs --workspace --all-targets -- -D warnings }
    if ($Full) {
        if (-not $env:VCPKG_ROOT) { throw 'VCPKG_ROOT is required for -Full' }
        Invoke-Step 'G9 native full configure' { cmake --preset windows-full }
        Invoke-Step 'G10 native full build' { cmake --build --preset windows-full }
        Invoke-Step 'G11 native full CTest' { ctest --preset windows-full }
        Invoke-Step 'Generate -Full test media fixtures (if missing)' {
            & "$RepoRoot\tools\generate_test_media.ps1"
        }
        $env:UMBRA_REQUIRE_FULL_BACKENDS = '1'
    }
    Invoke-Step 'G3 cargo test --workspace' {
        $jsonLines = cargo test -j $jobs --workspace --no-run --message-format=json
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $exes = @()
        foreach ($line in $jsonLines) {
            if (-not $line.StartsWith('{')) { continue }
            $msg = $line | ConvertFrom-Json
            if ($msg.reason -eq 'compiler-artifact' -and $msg.profile.test -and $msg.executable) {
                $exes += $msg.executable
            }
        }
        if ($exes.Count -eq 0) { throw "G3 found zero compiled test binaries" }
        foreach ($exe in ($exes | Sort-Object -Unique)) {
            $label = Split-Path -Leaf $exe
            $swBin = [System.Diagnostics.Stopwatch]::StartNew()
            $psi = New-Object System.Diagnostics.ProcessStartInfo
            $psi.FileName = $exe
            $psi.Arguments = '--test-threads=1'
            $psi.UseShellExecute = $false
            $p = [System.Diagnostics.Process]::Start($psi)
            if (-not $p.WaitForExit(600000)) {
                cmd /c "taskkill /T /F /PID $($p.Id)" | Out-Null
                throw "Gate timed out (>600s) in G3 test binary $label"
            }
            $p.WaitForExit()
            if ($p.ExitCode -ne 0) { exit $p.ExitCode }
            Write-Host ("  [{0}] ok ({1:n1}s)" -f $label, $swBin.Elapsed.TotalSeconds) -ForegroundColor DarkGray
        }
        $LASTEXITCODE = 0
    }
    Invoke-Step 'G4 WGSL validation (naga)' { & $app --validate-shaders --shaders "$RepoRoot\shaders" }

    if ($UpdateGolden) {
        Invoke-Step 'Update golden images' {
            foreach ($s in 'solid_grey', 'gradient_over_solid', 'three_track_transform', 'compound_nested', 'text_title') {
                & $app --make-test-scene $s --out "$RepoRoot\tests\scenes\$s.umbra"
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
                & $app --render-test "$RepoRoot\tests\scenes\$s.umbra" --frame 0 --out "$RepoRoot\tests\golden\expected\${s}_f0.png"
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            }
            & $app --make-test-scene transitions --out "$RepoRoot\tests\scenes\transitions.umbra"
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            foreach ($f in 18, 24, 30, 42, 48, 54, 66, 72, 78, 90, 96, 102, 114, 120, 126, 138, 144, 150) {
                & $app --render-test "$RepoRoot\tests\scenes\transitions.umbra" --frame $f --out "$RepoRoot\tests\golden\expected\transitions_f$f.png"
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            }
            if (Test-Path "$RepoRoot\target\test-media\prores_hq_10bit.mov") {
                & $app --make-test-scene media_testsrc2 --out "$RepoRoot\tests\scenes\media_testsrc2.umbra"
                if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
                foreach ($f in 0, 47) {
                    & $app --render-test "$RepoRoot\tests\scenes\media_testsrc2.umbra" --frame $f --out "$RepoRoot\tests\golden\expected\media_testsrc2_f${f}.png"
                    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
                }
            }
        }
    }
    Invoke-Step 'G5 headless render-test (CLI)' {
        $tmp = Join-Path $env:TEMP "umbra-ci-$PID.png"
        & $app --render-test "$RepoRoot\tests\scenes\solid_grey.umbra" --frame 0 --out $tmp
        if ($LASTEXITCODE -ne 0) { throw "G5 solid_grey failed ($LASTEXITCODE)" }
        if ($Full) {
            if (-not (Test-Path "$RepoRoot\target\test-media\prores_hq_10bit.mov")) {
                throw 'Missing fixture target\test-media\prores_hq_10bit.mov under -Full'
            }
            $tmpMedia = Join-Path $env:TEMP "umbra-ci-media-$PID.png"
            & $app --render-test "$RepoRoot\tests\scenes\media_testsrc2.umbra" --frame 47 --out $tmpMedia
            if ($LASTEXITCODE -ne 0) { throw "G5 media_testsrc2 failed ($LASTEXITCODE)" }
        }
    }

    if (-not $Quick) {
        Invoke-Step 'G6 native CMake configure (windows-debug)' { cmake --preset windows-debug }
        Invoke-Step 'G7 native build' { cmake --build --preset windows-debug }
        Invoke-Step 'G8 native CTest' { ctest --preset windows-debug }
    }
    if ($Full) {
        Invoke-Step 'G12 cargo test with native backends' { cargo test -j $jobs -p umbra-ffi --features 'ffmpeg ocio assimp ozz' }
    }
    Write-Host "`nALL GATES PASSED" -ForegroundColor Green
}
finally {
    $env:UMBRA_REQUIRE_FULL_BACKENDS = $prevRequireFull
    Pop-Location
}
