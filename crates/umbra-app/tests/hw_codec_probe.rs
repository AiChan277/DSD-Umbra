//! Gate `VG-HW-001` (`M2-10`, `EMAD §7.6`, `ARCH §9.4`): verifies `umbra-app --info --codecs --json`
//! probes real hardware sessions per adapter, verifies LGPL FFmpeg build configuration, validates
//! per-adapter zero-copy surface types and session limits, verifies driver-keyed disk caching, and
//! asserts clean `EXIT_UNSUPPORTED` (`3`) when `UMBRA_FORCE_NO_NATIVE=1`.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use umbra_app::codec_matrix::CodecProbeReportJson;

const EMAD_76_KEYS: [&str; 16] = [
    "h264_high_8_420",
    "h264_high10_422",
    "hevc_main_8_420",
    "hevc_main10_420",
    "hevc_rext_422_10",
    "hevc_rext_444_8",
    "hevc_rext_444_10",
    "mv_hevc",
    "av1_main_8_420",
    "av1_main_10_420",
    "vp9_profile0_8_420",
    "vp9_profile2_10_420",
    "mpeg2_main",
    "vc1_advanced",
    "prores",
    "dnxhr",
];

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_umbra-app")
}

struct TempCacheDir(PathBuf);

impl TempCacheDir {
    fn new(tag: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("vg-hw-001-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create isolated codec cache dir");
        Self(dir)
    }
}

impl Drop for TempCacheDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn vg_hw_001_info_codecs_json_cache_and_lgpl() {
    let cache_dir = TempCacheDir::new("probe");

    if !umbra_ffi::media_backend_info().ffmpeg_enabled {
        // Native-disabled build (e.g. UMBRA_FORCE_NO_NATIVE=1) must return EXIT_UNSUPPORTED (3).
        let no_native = Command::new(bin())
            .args(["--info", "--codecs", "--json"])
            .env("UMBRA_CODEC_CACHE_DIR", &cache_dir.0)
            .output()
            .expect("spawn umbra-app without FFmpeg");
        assert_eq!(
            no_native.status.code(),
            Some(3),
            "expected EXIT_UNSUPPORTED (3) without FFmpeg, got {:?}",
            no_native.status.code()
        );
        umbra_ffi::skip_unless_full_backends(
            "M2-10 native codec probe checks (UMBRA_WITH_FFMPEG=OFF)",
        );
        return;
    }

    // Cold run: populates cache and emits pure JSON on stdout (no driver console prefix).
    let cold_out = Command::new(bin())
        .args(["--info", "--codecs", "--json"])
        .env("UMBRA_CODEC_CACHE_DIR", &cache_dir.0)
        .output()
        .expect("spawn cold umbra-app --info --codecs --json");
    assert!(
        cold_out.status.success(),
        "cold --info --codecs --json failed: {}",
        String::from_utf8_lossy(&cold_out.stderr)
    );
    let cold_str = String::from_utf8(cold_out.stdout).expect("stdout must be UTF-8");
    assert!(
        cold_str.starts_with('{'),
        "cold JSON stdout had unexpected prefix: {:?}",
        &cold_str[..cold_str.len().min(120)]
    );
    let cold: CodecProbeReportJson =
        serde_json::from_str(&cold_str).expect("parse cold --info --codecs --json");

    // Verify LGPL-only build configuration (ADR-0005, M2-10).
    assert!(cold.ffmpeg_enabled, "ffmpeg must be enabled");
    assert!(cold.gpl_free, "FFmpeg must be LGPL-free of GPL/nonfree options");
    assert!(!cold.ffmpeg_configure.contains("--enable-gpl"));
    assert!(!cold.ffmpeg_configure.contains("--enable-nonfree"));
    assert!(!cold.ffmpeg_configure.contains("--enable-libnpp"));
    for flag in [
        "--enable-d3d12va",
        "--enable-d3d11va",
        "--enable-vulkan",
        "--enable-nvenc",
        "--enable-nvdec",
        "--enable-amf",
        "--enable-libvpl",
        "--enable-libdav1d",
    ] {
        assert!(
            cold.ffmpeg_configure.contains(flag),
            "missing required LGPL configure flag {flag} in {}",
            cold.ffmpeg_configure
        );
    }

    assert!(!cold.adapters.is_empty(), "expected at least one adapter");
    let expected_keys: BTreeSet<&str> = EMAD_76_KEYS.iter().copied().collect();

    for adapter in &cold.adapters {
        assert!(!adapter.cached, "cold run reported cached=true for {}", adapter.name);
        let keys: BTreeSet<&str> = adapter.entries.iter().map(|e| e.codec_key.as_str()).collect();
        assert_eq!(keys, expected_keys, "adapter {} missing EMAD §7.6 rows", adapter.name);

        if adapter.is_warp {
            assert!(
                adapter.entries.iter().all(|e| !e.decode_supported && !e.encode_supported),
                "WARP rasterizer must not claim HW video decode/encode"
            );
            continue;
        }

        // Real hardware adapters (NVIDIA / Intel / AMD) must probe working H.264 & HEVC sessions.
        let h264 = adapter
            .entries
            .iter()
            .find(|e| e.codec_key == "h264_high_8_420")
            .expect("h264_high_8_420 row");
        assert!(h264.decode_supported, "{} should decode H.264 in HW", adapter.name);
        assert!(h264.encode_supported, "{} should encode H.264 in HW", adapter.name);
        assert!(
            h264.encode_max_width >= 3840,
            "{} H.264 max_w={}",
            adapter.name,
            h264.encode_max_width
        );
        assert!(h264.session_limit > 0, "{} H.264 session_limit=0", adapter.name);
        assert!(
            !h264.zero_copy_surface_types.is_empty(),
            "{} H.264 zero_copy_surface_types empty",
            adapter.name
        );

        let hevc = adapter
            .entries
            .iter()
            .find(|e| e.codec_key == "hevc_main10_420")
            .expect("hevc_main10_420 row");
        assert!(
            hevc.decode_supported && hevc.encode_supported,
            "{} HEVC Main 10 missing",
            adapter.name
        );

        if adapter.vendor_id == 0x10DE {
            // NVIDIA GeForce RTX 5060 (Blackwell): CUDA + D3D11 zero-copy surfaces and 10-bit 4:2:2.
            assert!(
                h264.zero_copy_surface_types.iter().any(|s| s == "cuda")
                    && h264.zero_copy_surface_types.iter().any(|s| s == "d3d11"),
                "NVIDIA H.264 missing cuda/d3d11 zero-copy surfaces: {:?}",
                h264.zero_copy_surface_types
            );
        } else if adapter.vendor_id == 0x8086 {
            // Intel Graphics: QSV + D3D12 surfaces and Intel-only HW VP9 encode.
            assert!(
                h264.zero_copy_surface_types.iter().any(|s| s == "qsv"),
                "Intel H.264 missing qsv surface: {:?}",
                h264.zero_copy_surface_types
            );
            let vp9 = adapter
                .entries
                .iter()
                .find(|e| e.codec_key == "vp9_profile0_8_420")
                .expect("vp9_profile0_8_420 row");
            assert!(vp9.encode_supported, "Intel should support vp9_qsv encode");
        }
    }

    // Warm run: must hit adapter+driver disk cache with identical entries.
    let warm_out = Command::new(bin())
        .args(["--info", "--codecs", "--json"])
        .env("UMBRA_CODEC_CACHE_DIR", &cache_dir.0)
        .output()
        .expect("spawn warm umbra-app --info --codecs --json");
    assert!(warm_out.status.success());
    let warm: CodecProbeReportJson =
        serde_json::from_slice(&warm_out.stdout).expect("parse warm --info --codecs --json");
    assert_eq!(warm.adapters.len(), cold.adapters.len());
    for (c, w) in cold.adapters.iter().zip(warm.adapters.iter()) {
        assert!(w.cached, "warm run did not hit cache for {}", w.name);
        assert_eq!(c.entries, w.entries, "cached entries diverged for {}", w.name);
    }

    // Human-readable output smoke check (reads cached matrix).
    let human_out = Command::new(bin())
        .args(["--info", "--codecs"])
        .env("UMBRA_CODEC_CACHE_DIR", &cache_dir.0)
        .output()
        .expect("spawn human --info --codecs");
    assert!(human_out.status.success());
    let human_text = String::from_utf8_lossy(&human_out.stdout);
    assert!(human_text.contains("codec probe cache:"));
    assert!(human_text.contains("H.264 High 8-bit 4:2:0"));
}
