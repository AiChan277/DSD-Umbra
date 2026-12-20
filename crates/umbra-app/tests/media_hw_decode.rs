//! Gate M2-03: Hardware decode first (HR-13), hardware vs software plane
//! parity within 1 code value per plane, explicit backend preference
//! (D3D12VA, D3D11VA, CUDA, QSV, Vulkan Video), libdav1d software AV1 twin, and
//! seamless software fallback on forced hardware init & mid-stream failures.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;
use umbra_ffi::{
    DecodeOptions, DecodePreference, FfiError, MediaReader, Status, max_plane_code_delta,
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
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

fn verify_hw_sw_parity(path: &str, opts: DecodeOptions, label: &str) {
    let mut sw = MediaReader::open_with_options(
        path,
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() },
    )
    .expect("open software twin");
    assert!(!sw.stats().using_hardware, "{label}: software twin must not report hardware");

    let mut hw = MediaReader::open_with_options(path, opts).expect("open hw reader");
    let hw_stats = hw.stats();
    assert!(hw_stats.using_hardware, "{label}: expected hardware decoder, got stats={hw_stats:?}");
    assert!(hw_stats.decode_notice.starts_with("Decode: hardware ("), "{hw_stats:?}");

    for frame_idx in [0i64, 8, 24, 36, 47] {
        let f_sw = sw.read_frame(frame_idx).expect("decode sw frame");
        let f_hw = hw.read_frame(frame_idx).expect("decode hw frame");
        let deltas = max_plane_code_delta(&f_hw, &f_sw).unwrap_or_else(|e| {
            panic!(
                "{label} frame {frame_idx}: compare {} vs {} failed: {e}",
                f_hw.pixel_format, f_sw.pixel_format
            )
        });
        assert!(
            deltas[0] <= 1 && deltas[1] <= 1 && deltas[2] <= 1,
            "{label} frame {frame_idx}: hw({}) vs sw({}) delta {deltas:?} > 1 code value",
            hw_stats.decode_backend,
            sw.stats().decode_backend
        );
    }
    assert!(hw.stats().hw_frames > 0);
}

#[test]
fn m2_03_hw_decode_parity_and_forced_fallback() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let err = MediaReader::open_with_options("missing.mp4", DecodeOptions::default())
            .expect_err("expected Unsupported");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends(
            "M2-03 hardware decode checks (UMBRA_WITH_FFMPEG=OFF)",
        );
        return;
    }

    assert!(!backend.hw_decoders.is_empty(), "expected Windows hw_decoders reported");
    let media_dir = ensure_test_media_generated();
    let h264 = media_dir.join("h264_yuv420p_8bit.mp4").to_string_lossy().into_owned();
    let hevc = media_dir.join("hevc_10bit.mov").to_string_lossy().into_owned();
    let av1 = media_dir.join("av1_8bit.mp4");

    // 1. Default HR-13 HardwareAuto parity on H.264 and HEVC 10-bit (within 1 code value/plane).
    verify_hw_sw_parity(&h264, DecodeOptions::default(), "h264_hw_auto");
    verify_hw_sw_parity(&hevc, DecodeOptions::default(), "hevc_10bit_hw_auto");

    // 2. Vulkan backend preference path (Vulkan Video -> software/fallback safe if profile unsupported).
    let mut vk_reader = MediaReader::open_with_options(
        &h264,
        DecodeOptions { prefer_vulkan_video: true, ..DecodeOptions::default() },
    )
    .expect("open h264 with prefer_vulkan_video");
    assert!(vk_reader.read_frame(0).is_ok());

    // 3. Explicit D3D12VA / D3D11VA / Vulkan / CUDA / QSV checks (assert HW wherever probe reports support).
    let hw_probe = umbra_app::codec_matrix::probe_all_adapters_with_cache(None).ok();
    let probed_has_vendor = |vid: u32| {
        hw_probe.as_ref().is_some_and(|r| {
            r.adapters.iter().any(|a| {
                !a.is_warp
                    && a.vendor_id == vid
                    && a.entries.iter().any(|e| e.codec == "h264" && e.decode_supported)
            })
        })
    };
    let probed_has_backend = |tag: &str| {
        hw_probe.as_ref().is_some_and(|r| {
            r.adapters.iter().any(|a| {
                !a.is_warp
                    && a.entries.iter().any(|e| {
                        e.codec == "h264"
                            && e.decode_supported
                            && e.decode_backend.eq_ignore_ascii_case(tag)
                    })
            })
        })
    };
    for (pref, tag) in [
        (DecodePreference::PreferD3D12VA, "d3d12va"),
        (DecodePreference::PreferD3D11VA, "d3d11va"),
        (DecodePreference::PreferVulkan, "vulkan"),
        (DecodePreference::PreferCuda, "cuda"),
        (DecodePreference::PreferQsv, "qsv"),
    ] {
        let mut sw = MediaReader::open_with_options(
            &h264,
            DecodeOptions {
                preference: DecodePreference::SoftwareOnly,
                ..DecodeOptions::default()
            },
        )
        .expect("sw ref");
        let mut r = MediaReader::open_with_options(
            &h264,
            DecodeOptions { preference: pref, ..DecodeOptions::default() },
        )
        .expect("explicit pref open must never error (fallback allowed)");
        let f_pref = r.read_frame(12).expect("read frame 12");
        let f_sw = sw.read_frame(12).expect("read sw frame 12");
        let delta = max_plane_code_delta(&f_pref, &f_sw).expect("delta");
        let stats = r.stats();
        eprintln!(
            "M2-03 backend probe [{tag}]: {} (hw={}, delta={delta:?})",
            stats.decode_notice, stats.using_hardware
        );
        assert!(delta.iter().all(|&d| d <= 1), "{tag}: delta {delta:?} > 1");
        let must_hw = probed_has_backend(tag)
            || (matches!(tag, "d3d11va" | "cuda") && probed_has_vendor(0x10DE))
            || (matches!(tag, "d3d11va" | "qsv") && probed_has_vendor(0x8086));
        if must_hw {
            assert!(
                stats.using_hardware,
                "{tag}: probe reports H.264 HW decode support, but reader used {}",
                stats.decode_notice
            );
        }
    }

    // 4. AV1 libdav1d software path + auto hardware parity when generated.
    if av1.is_file() {
        let av1_str = av1.to_string_lossy();
        let mut av1_sw = MediaReader::open_with_options(
            &av1_str,
            DecodeOptions {
                preference: DecodePreference::SoftwareOnly,
                ..DecodeOptions::default()
            },
        )
        .expect("open libdav1d software av1");
        assert_eq!(av1_sw.stats().decode_backend, "libdav1d");
        let f_sw = av1_sw.read_frame(10).expect("decode av1 sw");

        let mut av1_auto = MediaReader::open_with_options(&av1_str, DecodeOptions::default())
            .expect("open av1 auto");
        let f_auto = av1_auto.read_frame(10).expect("decode av1 auto");
        let delta = max_plane_code_delta(&f_auto, &f_sw).expect("av1 delta");
        assert!(delta.iter().all(|&d| d <= 1), "av1 delta {delta:?} > 1");
        let av1_hw_probed = hw_probe.as_ref().is_some_and(|r| {
            r.adapters.iter().any(|a| {
                !a.is_warp && a.entries.iter().any(|e| e.codec == "av1" && e.decode_supported)
            })
        });
        if av1_hw_probed {
            assert!(
                av1_auto.stats().using_hardware,
                "AV1 HW decode probed supported, yet auto fell back to {}",
                av1_auto.stats().decode_notice
            );
        }
    } else {
        umbra_ffi::skip_unless_full_backends("M2-03 AV1 decode parity (av1_bt709.mkv missing)");
    }

    // 5. Forced hardware init failure falls back without error with clear notice.
    let mut init_fail = MediaReader::open_with_options(
        &h264,
        DecodeOptions { force_hw_failure_after_frames: 0, ..DecodeOptions::default() },
    )
    .expect("forced hw init failure must fall back cleanly");
    let init_stats = init_fail.stats();
    assert!(!init_stats.using_hardware);
    assert!(init_stats.hw_fallbacks >= 1, "{init_stats:?}");
    assert!(init_stats.decode_notice.starts_with("Decode: software ("), "{init_stats:?}");
    assert!(init_fail.read_frame(15).is_ok());

    // 6. Forced mid-stream hardware failure (after 2 HW frames) falls back cleanly and matches SW.
    let mut mid_fail = MediaReader::open_with_options(
        &hevc,
        DecodeOptions { force_hw_failure_after_frames: 2, ..DecodeOptions::default() },
    )
    .expect("open hevc for mid-stream fallback test");
    assert!(mid_fail.stats().using_hardware);
    let _ = mid_fail.read_frame(0).expect("hw frame 0");
    let _ = mid_fail.read_frame(1).expect("hw frame 1");
    let after_fallback = mid_fail.read_frame(20).expect("mid-stream fallback must succeed");
    let mid_stats = mid_fail.stats();
    assert!(!mid_stats.using_hardware, "{mid_stats:?}");
    assert!(mid_stats.hw_fallbacks >= 1, "{mid_stats:?}");
    assert!(mid_stats.hw_frames >= 1 && mid_stats.sw_frames >= 1, "{mid_stats:?}");
    assert!(mid_stats.decode_notice.starts_with("Decode: software ("), "{mid_stats:?}");

    let mut hevc_sw = MediaReader::open_with_options(
        &hevc,
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() },
    )
    .expect("sw ref");
    let sw_20 = hevc_sw.read_frame(20).expect("sw frame 20");
    let delta_mid = max_plane_code_delta(&after_fallback, &sw_20).expect("delta after fallback");
    assert!(delta_mid.iter().all(|&d| d <= 1), "mid-fallback delta {delta_mid:?} > 1");
}
