//! Gate VG-MED-001 (M2-01): FFmpeg media backend probe and `--probe` JSON output.
//!
//! When built without FFmpeg (`UMBRA_WITH_FFMPEG=OFF`, as on hosted CI runners),
//! verifies the documented exit code 3 (unsupported) and skips native file generation.
//! When FFmpeg is enabled (with `vcpkg` binaries in `vcpkg_installed/`), generates the
//! deterministic `target/test-media/` fixture set via `tools/generate_test_media.ps1` and
//! verifies `MediaInfo` (codec, profile, dimensions, frame rate, frame count, pixel format,
//! colour tags, audio parameters, start timecode) and `umbra-app --probe` JSON output.

#![allow(clippy::expect_used, clippy::panic)]

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_umbra-app")
}

fn ensure_test_media_generated() -> PathBuf {
    let root = repo_root();
    let media_dir = root.join("target/test-media");
    let script = root.join("tools/generate_test_media.ps1");
    let out = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-OutDir")
        .arg(&media_dir)
        .output()
        .expect("spawn generate_test_media.ps1");
    assert!(
        out.status.success(),
        "generate_test_media.ps1 failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    media_dir
}

fn run_cli_probe(target: &str) -> Value {
    let out = Command::new(bin()).args(["--probe", target]).output().expect("spawn umbra-app");
    assert!(
        out.status.success(),
        "umbra-app --probe {target} failed ({}): {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON from --probe {target}: {e}\nstdout={}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

#[test]
fn vg_med_001_probe_test_media_and_cli_json() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let out = Command::new(bin())
            .args(["--probe", "does-not-exist.mov"])
            .output()
            .expect("spawn umbra-app");
        assert_eq!(out.status.code(), Some(3), "expected exit code 3 when FFmpeg is off");
        umbra_ffi::skip_unless_full_backends(
            "VG-MED-001 native media checks (UMBRA_WITH_FFMPEG=OFF)",
        );
        return;
    }

    assert!(
        !backend.ffmpeg_configure.is_empty(),
        "FFmpeg configure line must be exposed by backend_info"
    );
    assert!(
        !backend.ffmpeg_configure.contains("--enable-gpl")
            && !backend.ffmpeg_configure.contains("--enable-nonfree"),
        "ADR-0005 violation in configure line: {}",
        backend.ffmpeg_configure
    );

    let media_dir = ensure_test_media_generated();

    // 1. ProRes 422 HQ 10-bit MOV (M2 Gate #2 target)
    let prores = media_dir.join("prores_hq_10bit.mov");
    let json = run_cli_probe(&prores.to_string_lossy());
    assert_eq!(json["codec"], "prores", "{json}");
    assert_eq!(json["profile"], "HQ", "{json}");
    assert_eq!(json["width"], 1920);
    assert_eq!(json["height"], 1080);
    assert_eq!(json["fps_num"], 24);
    assert_eq!(json["fps_den"], 1);
    assert_eq!(json["duration_frames"], 48);
    assert_eq!(json["bit_depth"], 10);
    assert_eq!(json["pixel_format"], "yuv422p10le");
    assert_eq!(json["color_primaries"], "bt709");
    assert_eq!(json["color_transfer"], "bt709");
    assert_eq!(json["color_matrix"], "bt709");
    assert_eq!(json["audio_channels"], 2);
    assert_eq!(json["audio_sample_rate"], 48000);
    assert_eq!(json["start_timecode"], "01:00:00:00");
    assert_eq!(json["start_timecode_frame"], 86400);

    // 2. H.264 8-bit 4:2:0 MP4
    let h264 = media_dir.join("h264_yuv420p_8bit.mp4");
    let json = run_cli_probe(&h264.to_string_lossy());
    assert_eq!(json["codec"], "h264", "{json}");
    assert_eq!(json["width"], 1920);
    assert_eq!(json["height"], 1080);
    assert_eq!(json["fps_num"], 24);
    assert_eq!(json["fps_den"], 1);
    assert_eq!(json["duration_frames"], 48);
    assert_eq!(json["bit_depth"], 8);
    assert_eq!(json["pixel_format"], "yuv420p");
    assert_eq!(json["color_primaries"], "bt709");
    assert_eq!(json["audio_channels"], 2);
    assert_eq!(json["audio_sample_rate"], 48000);
    assert_eq!(json["start_timecode"], "01:00:00:00");
    assert_eq!(json["start_timecode_frame"], 86400);

    // 3. HEVC MOV
    let hevc = media_dir.join("hevc_10bit.mov");
    let json = run_cli_probe(&hevc.to_string_lossy());
    assert_eq!(json["codec"], "hevc", "{json}");
    assert_eq!(json["width"], 1920);
    assert_eq!(json["height"], 1080);
    assert_eq!(json["duration_frames"], 48);
    assert_eq!(json["color_primaries"], "bt709");
    assert_eq!(json["audio_channels"], 2);
    assert_eq!(json["audio_sample_rate"], 48000);

    // 4. DNxHR HQX MOV
    let dnx = media_dir.join("dnxhr_hqx.mov");
    let json = run_cli_probe(&dnx.to_string_lossy());
    assert_eq!(json["codec"], "dnxhd", "{json}");
    assert!(
        json["profile"].as_str().unwrap_or("").contains("HQX"),
        "expected HQX profile in {json}"
    );
    assert_eq!(json["width"], 1920);
    assert_eq!(json["height"], 1080);
    assert_eq!(json["duration_frames"], 48);
    assert_eq!(json["bit_depth"], 10);
    assert_eq!(json["start_timecode"], "01:00:00:00");
    assert_eq!(json["start_timecode_frame"], 86400);

    // 5. PNG image sequence (`image2`)
    let png_seq = media_dir.join("png_seq/frame_%04d.png");
    let json = run_cli_probe(&png_seq.to_string_lossy());
    assert_eq!(json["codec"], "png", "{json}");
    assert_eq!(json["width"], 640);
    assert_eq!(json["height"], 360);
    assert_eq!(json["duration_frames"], 48);
    assert_eq!(json["bit_depth"], 8);

    // 6. WAV 48 kHz and 44.1 kHz stereo
    let wav = media_dir.join("sine_48k.wav");
    let json = run_cli_probe(&wav.to_string_lossy());
    assert_eq!(json["codec"], "pcm_s16le", "{json}");
    assert_eq!(json["width"], 0);
    assert_eq!(json["height"], 0);
    assert_eq!(json["bit_depth"], 16);
    assert_eq!(json["audio_channels"], 2);
    assert_eq!(json["audio_sample_rate"], 48000);
    assert!(json["audio_duration_samples"].as_u64().unwrap_or(0) >= 95_000, "{json}");

    let wav44 = media_dir.join("sine_44k1.wav");
    let json = run_cli_probe(&wav44.to_string_lossy());
    assert_eq!(json["codec"], "pcm_s16le", "{json}");
    assert_eq!(json["bit_depth"], 16);
    assert_eq!(json["audio_channels"], 2);
    assert_eq!(json["audio_sample_rate"], 44100);
    assert!(json["audio_duration_samples"].as_u64().unwrap_or(0) >= 88_000, "{json}");

    // 7. VFR H.264 MP4
    let vfr = media_dir.join("vfr_h264.mp4");
    let json = run_cli_probe(&vfr.to_string_lossy());
    assert_eq!(json["codec"], "h264", "{json}");
    assert_eq!(json["vfr"], true, "{json}");
}
