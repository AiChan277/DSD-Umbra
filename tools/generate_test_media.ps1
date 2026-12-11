<#
.SYNOPSIS
  Generate deterministic M2 synthetic test media into `target/test-media/` using
  the LGPL FFmpeg CLI built by vcpkg (`testsrc2` and `sine`). Never committed.
#>
param(
    [string]$OutDir = '',
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) {
    $OutDir = Join-Path $RepoRoot 'target\test-media'
}

function Find-VcpkgFfmpeg {
    $candidates = @(
        (Join-Path $RepoRoot 'vcpkg_installed\x64-windows\tools\ffmpeg\ffmpeg.exe'),
        (Join-Path $RepoRoot 'build\windows-full\vcpkg_installed\x64-windows\tools\ffmpeg\ffmpeg.exe')
    )
    if ($env:VCPKG_INSTALLED_DIR) {
        $candidates = @((Join-Path $env:VCPKG_INSTALLED_DIR 'x64-windows\tools\ffmpeg\ffmpeg.exe')) + $candidates
    }
    foreach ($c in $candidates) {
        if (Test-Path $c) { return $c }
    }
    throw "vcpkg ffmpeg.exe not found; run vcpkg install into vcpkg_installed first"
}

$ffmpeg = Find-VcpkgFfmpeg
$binDir = Join-Path (Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $ffmpeg))) 'bin'
if (Test-Path $binDir) {
    $env:PATH = "$binDir;$env:PATH"
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $OutDir 'png_seq') | Out-Null

function Invoke-Ffmpeg {
    param([string[]]$ArgsList)
    & $ffmpeg -hide_banner -loglevel error -y @ArgsList
    if ($LASTEXITCODE -ne 0) {
        throw "ffmpeg failed with exit code ${LASTEXITCODE}: $($ArgsList -join ' ')"
    }
}

$encoders = (& $ffmpeg -hide_banner -encoders) -join "`n"

$colorSetparams = 'setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv'

$h264Out = Join-Path $OutDir 'h264_yuv420p_8bit.mp4'
if ($Force -or -not (Test-Path $h264Out)) {
    $h264Enc = if ($encoders -match 'libopenh264') { 'libopenh264' } else { 'h264_mf' }
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=24:duration=2',
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=48000:duration=2',
        '-vf', $colorSetparams,
        '-c:v', $h264Enc, '-pix_fmt', 'yuv420p',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        '-c:a', 'aac', '-ac', '2', '-ar', '48000',
        $h264Out
    )
}

$hevcOut = Join-Path $OutDir 'hevc_10bit.mov'
if ($Force -or -not (Test-Path $hevcOut)) {
    $hevcArgs = if ($encoders -match 'hevc_nvenc') {
        @('-c:v', 'hevc_nvenc', '-profile:v', 'main10', '-pix_fmt', 'p010le')
    } elseif ($encoders -match 'hevc_qsv') {
        @('-c:v', 'hevc_qsv', '-profile:v', 'main10', '-pix_fmt', 'p010le')
    } elseif ($encoders -match 'hevc_amf') {
        @('-c:v', 'hevc_amf', '-profile:v', 'main10', '-pix_fmt', 'p010le')
    } else {
        @('-c:v', 'hevc_mf', '-pix_fmt', 'yuv420p')
    }
    $allArgs = @(
        '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=24:duration=2',
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=48000:duration=2',
        '-vf', $colorSetparams
    ) + $hevcArgs + @(
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        '-c:a', 'pcm_s16le', '-ac', '2', '-ar', '48000',
        $hevcOut
    )
    Invoke-Ffmpeg $allArgs
}

# 4K UHD HEVC Main10 for the M2 gate rows 4 and 9 (`--decode-bench`, ARCHITECTURE 9.5 targets).
$hevc4kOut = Join-Path $OutDir 'hevc_4k_10bit.mp4'
if ($Force -or -not (Test-Path $hevc4kOut)) {
    $hevc4kArgs = if ($encoders -match 'hevc_nvenc') {
        @('-c:v', 'hevc_nvenc', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '40M')
    } elseif ($encoders -match 'hevc_qsv') {
        @('-c:v', 'hevc_qsv', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '40M')
    } elseif ($encoders -match 'hevc_amf') {
        @('-c:v', 'hevc_amf', '-profile:v', 'main10', '-pix_fmt', 'p010le', '-b:v', '40M')
    } else {
        @('-c:v', 'hevc_mf', '-pix_fmt', 'yuv420p', '-b:v', '40M')
    }
    $allArgs = @(
        '-f', 'lavfi', '-i', 'testsrc2=size=3840x2160:rate=24:duration=5',
        '-vf', $colorSetparams
    ) + $hevc4kArgs + @(
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-tag:v', 'hvc1', '-an',
        $hevc4kOut
    )
    Invoke-Ffmpeg $allArgs
}

$proresOut = Join-Path $OutDir 'prores_hq_10bit.mov'
if ($Force -or -not (Test-Path $proresOut)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=24:duration=2',
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=48000:duration=2',
        '-vf', $colorSetparams,
        '-c:v', 'prores_ks', '-profile:v', '3', '-pix_fmt', 'yuv422p10le',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        '-c:a', 'pcm_s24le', '-ac', '2', '-ar', '48000',
        $proresOut
    )
}

$dnxOut = Join-Path $OutDir 'dnxhr_hqx.mov'
if ($Force -or -not (Test-Path $dnxOut)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=24:duration=2',
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=48000:duration=2',
        '-vf', $colorSetparams,
        '-c:v', 'dnxhd', '-profile:v', 'dnxhr_hqx', '-pix_fmt', 'yuv422p10le',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        '-c:a', 'pcm_s24le', '-ac', '2', '-ar', '48000',
        $dnxOut
    )
}

$pngFirst = Join-Path $OutDir 'png_seq\frame_0001.png'
if ($Force -or -not (Test-Path $pngFirst)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=2',
        '-start_number', '1',
        '-pix_fmt', 'rgb24',
        (Join-Path $OutDir 'png_seq\frame_%04d.png')
    )
}

$wav48 = Join-Path $OutDir 'sine_48k.wav'
if ($Force -or -not (Test-Path $wav48)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=48000:duration=2',
        '-ac', '2', '-c:a', 'pcm_s16le',
        $wav48
    )
}

$wav44 = Join-Path $OutDir 'sine_44k1.wav'
if ($Force -or -not (Test-Path $wav44)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'sine=frequency=1000:sample_rate=44100:duration=2',
        '-ac', '2', '-c:a', 'pcm_s16le',
        $wav44
    )
}

$wav44F32 = Join-Path $OutDir 'sine_44k1_f32.wav'
if ($Force -or -not (Test-Path $wav44F32)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'aevalsrc=exprs=0.5*sin(2*PI*1000*t)|0.5*sin(2*PI*1000*t):sample_rate=44100:duration=3',
        '-c:a', 'pcm_f32le',
        $wav44F32
    )
}

$vfrOut = Join-Path $OutDir 'vfr_h264.mp4'
if ($Force -or -not (Test-Path $vfrOut)) {
    $h264Enc = if ($encoders -match 'libopenh264') { 'libopenh264' } else { 'h264_mf' }
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=25:duration=2',
        '-vf', "settb=expr=1/1000,setpts='(N*0.04+0.015*sin(N*1.1))/TB',$colorSetparams",
        '-fps_mode', 'passthrough',
        '-enc_time_base', '1/1000',
        '-video_track_timescale', '1000',
        '-c:v', $h264Enc, '-pix_fmt', 'yuv420p',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        $vfrOut
    )
}

$av1Out = Join-Path $OutDir 'av1_8bit.mp4'
if ($Force -or -not (Test-Path $av1Out)) {
    if ($encoders -match 'libsvtav1') {
        Invoke-Ffmpeg @(
            '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=2',
            '-vf', $colorSetparams,
            '-c:v', 'libsvtav1', '-preset', '8', '-crf', '28', '-pix_fmt', 'yuv420p',
            '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
            '-movflags', '+write_colr',
            $av1Out
        )
    }
}

$prores444Out = Join-Path $OutDir 'bt709_444_10bit.mov'
if ($Force -or -not (Test-Path $prores444Out)) {
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=1',
        '-vf', $colorSetparams,
        '-c:v', 'prores_ks', '-profile:v', '4', '-pix_fmt', 'yuv444p10le',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        $prores444Out
    )
}

$bt2020Out = Join-Path $OutDir 'bt2020_pq_10bit.mov'
if ($Force -or -not (Test-Path $bt2020Out)) {
    $bt2020Filter = 'setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv'
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=24:duration=1',
        '-vf', $bt2020Filter,
        '-c:v', 'prores_ks', '-profile:v', '3', '-pix_fmt', 'yuv422p10le',
        '-chroma_sample_location', 'topleft',
        '-color_primaries', 'bt2020', '-color_trc', 'smpte2084', '-colorspace', 'bt2020nc', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:00:00:00',
        $bt2020Out
    )
}

$smoothProxySrc = Join-Path $OutDir 'proxy_smooth_hd.mov'
if ($Force -or -not (Test-Path $smoothProxySrc)) {
    $geqFilter = "format=yuv422p,geq=lum='128+80*sin((X+N*12)/80)*cos(Y/70)':cb='128+45*cos((X-N*8)/90)':cr='128+45*sin((Y+N*10)/85)',$colorSetparams"
    Invoke-Ffmpeg @(
        '-f', 'lavfi', '-i', 'color=c=gray:size=1280x720:rate=24:duration=1',
        '-f', 'lavfi', '-i', 'sine=frequency=440:sample_rate=48000:duration=1',
        '-vf', $geqFilter,
        '-c:v', 'prores_ks', '-profile:v', '3', '-pix_fmt', 'yuv422p10le',
        '-color_primaries', 'bt709', '-color_trc', 'bt709', '-colorspace', 'bt709', '-color_range', 'tv',
        '-movflags', '+write_colr',
        '-timecode', '01:02:03:04',
        '-c:a', 'pcm_s24le', '-ac', '2', '-ar', '48000',
        $smoothProxySrc
    )
}

Write-Output "Generated M2 test media cleanly into $OutDir"
