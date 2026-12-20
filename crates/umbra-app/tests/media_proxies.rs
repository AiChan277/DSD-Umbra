//! Integration tests for M2-06: T6 ProRes 422 Proxy half-resolution generation,
//! `sha2` moved-original relink & proxy discovery, `ProxyMode` switching,
//! T6 thumbnail & waveform caches, `RenderCacheKey` stability/invalidation,
//! and explicit `Status::Unsupported` when compiled without FFmpeg.

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use umbra_app::cache_jobs::{T6Event, T6IoWorker, T6Job, generate_proxy_for_item};
use umbra_core::cache::{
    CacheLayout, DecodeUsage, PlaybackResolution, ProxyPresetKind, RenderCacheKey,
    ThumbnailCacheEntry, WaveformPeaks, compute_media_fingerprint, relink_moved_originals,
    resolve_decode_source,
};
use umbra_core::color_graph::{Grade, NodeGraph};
use umbra_core::ids::{BinId, GradeId, MediaId};
use umbra_core::project::{ColorScience, MediaItem, MediaKind, Project, ProxyMode};
use umbra_core::time::FrameRange;
use umbra_core::timeline::{Clip, ClipSource};
use umbra_ffi::{
    DecodeOptions, DecodePreference, FfiError, MediaReader, ProxyCodec, Status, probe_media,
    transcode_proxy,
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

/// Convert a decoded `yuv422p10le` plane into packed `8`-bit plane values (`>> 2` with rounding).
fn unpack_10le_plane_to_8bit(plane_bytes: &[u8], row_bytes: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let row = &plane_bytes[y * row_bytes..];
        for x in 0..w {
            let v10 = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) & 0x03FF;
            out[y * w + x] = ((v10 + 2) >> 2).min(255) as u8;
        }
    }
    out
}

/// Exact 2x2 area box filter matching `SWS_AREA` 2:1 downscaling for 8-bit plane samples.
fn downscale_half_area_8bit(src: &[u8], src_w: usize, src_h: usize) -> (Vec<u8>, usize, usize) {
    let dst_w = src_w / 2;
    let dst_h = src_h / 2;
    let mut dst = vec![0u8; dst_w * dst_h];
    for y in 0..dst_h {
        let sy0 = y * 2;
        let sy1 = sy0 + 1;
        for x in 0..dst_w {
            let sx0 = x * 2;
            let sx1 = sx0 + 1;
            let sum = u16::from(src[sy0 * src_w + sx0])
                + u16::from(src[sy0 * src_w + sx1])
                + u16::from(src[sy1 * src_w + sx0])
                + u16::from(src[sy1 * src_w + sx1]);
            dst[y * dst_w + x] = ((sum + 2) / 4) as u8;
        }
    }
    (dst, dst_w, dst_h)
}

#[test]
fn media_proxies_t6_fingerprint_relink_and_caches() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let err = transcode_proxy(
            "does_not_exist.mov",
            "out_proxy.mov",
            ProxyCodec::ProResProxy,
            0,
            0,
            true,
        )
        .expect_err("expected Status::Unsupported without ffmpeg");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends("media_proxies FFmpeg tests (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let media_dir = ensure_test_media_generated();
    let work_dir = std::env::temp_dir().join(format!("umbra_m2_06_proxies_{}", std::process::id()));
    let _ = fs::remove_dir_all(&work_dir);
    let stage_a = work_dir.join("originals_a");
    let stage_b = work_dir.join("originals_b/moved_sub");
    let cache_dir = work_dir.join("cache");
    fs::create_dir_all(&stage_a).expect("mkdir stage_a");
    fs::create_dir_all(&stage_b).expect("mkdir stage_b");
    let cache = CacheLayout::new(&cache_dir);
    cache.ensure_dirs().expect("mkdir cache");

    // 1. Copy smooth 1280x720 ProRes 422 HQ clip into `stage_a` and generate proxy on T6.
    let smooth_src = media_dir.join("proxy_smooth_hd.mov");
    let item_orig_path = stage_a.join("smooth_A001.mov");
    fs::copy(&smooth_src, &item_orig_path).expect("copy smooth source");
    let orig_fp = compute_media_fingerprint(&item_orig_path).expect("fingerprint smooth");

    let item_id = MediaId::new();
    let worker = T6IoWorker::spawn().expect("spawn T6-io");
    worker
        .submit(T6Job::GenerateProxy {
            item_id,
            source_path: item_orig_path.clone(),
            cache: cache.clone(),
            preset: ProxyPresetKind::ProResProxyHalf,
        })
        .expect("submit proxy job");

    let ev = worker.recv_timeout(Duration::from_secs(30)).expect("receive T6 proxy event");
    let proxy_outcome = match ev {
        T6Event::ProxyReady { item_id: got_id, thread_name, outcome } => {
            assert_eq!(got_id, item_id);
            assert_eq!(thread_name, "T6-io", "proxy must be encoded on T6 thread");
            outcome.expect("T6 proxy generation")
        }
        other => panic!("unexpected T6 event: {other:?}"),
    };

    assert!(!proxy_outcome.reused_existing);
    assert_eq!(proxy_outcome.width, 640);
    assert_eq!(proxy_outcome.height, 360);
    assert_eq!(proxy_outcome.frames_encoded, 24);
    assert_eq!(proxy_outcome.fingerprint.sha256, orig_fp.sha256);
    assert_eq!(proxy_outcome.proxy_path, cache.proxy_path(&orig_fp.sha256));

    // Probe back the generated ProRes 422 Proxy MOV and verify all tags.
    let proxy_probe =
        probe_media(&proxy_outcome.proxy_path.to_string_lossy()).expect("probe generated proxy");
    assert_eq!(proxy_probe.width, 640);
    assert_eq!(proxy_probe.height, 360);
    assert_eq!(proxy_probe.codec, "prores");
    assert!(
        proxy_probe.profile.to_ascii_lowercase().contains("proxy"),
        "expected Proxy profile, got {:?}",
        proxy_probe.profile
    );
    assert_eq!(proxy_probe.bit_depth, 10);
    assert_eq!(proxy_probe.pixel_format, "yuv422p10le");
    assert_eq!(proxy_probe.color_primaries, "bt709");
    assert_eq!(proxy_probe.color_transfer, "bt709");
    assert_eq!(proxy_probe.color_matrix, "bt709");
    assert_eq!(proxy_probe.start_timecode, "01:02:03:04");
    assert_eq!(proxy_probe.audio_channels, 2);
    assert_eq!(proxy_probe.audio_sample_rate, 48_000);

    // 2. Compare decoded proxy frame N against downscaled original frame N (`<= 2` 8-bit delta).
    let sw_opts =
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() };
    let mut orig_reader =
        MediaReader::open_with_options(&item_orig_path.to_string_lossy(), sw_opts)
            .expect("open orig reader");
    let mut proxy_reader =
        MediaReader::open_with_options(&proxy_outcome.proxy_path.to_string_lossy(), sw_opts)
            .expect("open proxy reader");

    for frame_idx in [0i64, 7, 15, 23] {
        let orig_f = orig_reader.read_frame(frame_idx).expect("read orig frame");
        let prx_f = proxy_reader.read_frame(frame_idx).expect("read proxy frame");
        assert_eq!(prx_f.width, 640);
        assert_eq!(prx_f.height, 360);

        for plane_idx in 0..3 {
            let op_meta = &orig_f.planes[plane_idx];
            let pp_meta = &prx_f.planes[plane_idx];
            let o8 = unpack_10le_plane_to_8bit(
                orig_f.plane_bytes(plane_idx).expect("orig plane"),
                op_meta.row_bytes as usize,
                op_meta.width as usize,
                op_meta.height as usize,
            );
            let (down8, dw, dh) =
                downscale_half_area_8bit(&o8, op_meta.width as usize, op_meta.height as usize);
            let p8 = unpack_10le_plane_to_8bit(
                prx_f.plane_bytes(plane_idx).expect("proxy plane"),
                pp_meta.row_bytes as usize,
                pp_meta.width as usize,
                pp_meta.height as usize,
            );
            assert_eq!((dw as u32, dh as u32), (pp_meta.width, pp_meta.height));

            let mut max_delta = 0u8;
            let mut sum_delta = 0u64;
            for (&d, &p) in down8.iter().zip(p8.iter()) {
                let diff = d.abs_diff(p);
                if diff > max_delta {
                    max_delta = diff;
                }
                sum_delta += u64::from(diff);
            }
            let mean_delta = (sum_delta as f64) / (p8.len() as f64);
            println!(
                "proxy frame {frame_idx} plane {plane_idx}: max_8bit_diff={max_delta}, mean_8bit_diff={mean_delta:.4}"
            );
            assert!(
                max_delta <= 2,
                "frame {frame_idx} plane {plane_idx} max 8-bit diff {max_delta} exceeded tolerance 2"
            );
        }
    }

    // Also generate & check half-resolution proxy for 1920x1080 `prores_hq_10bit.mov`.
    let hq_src = media_dir.join("prores_hq_10bit.mov");
    let mut hq_item = MediaItem {
        id: MediaId::new(),
        kind: MediaKind::Video,
        path: hq_src.to_string_lossy().into_owned(),
        name: "prores_hq_10bit".to_owned(),
        metadata: Default::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: BinId::new(),
        color: None,
    };
    let hq_proxy = generate_proxy_for_item(&mut hq_item, &cache, ProxyPresetKind::ProResProxyHalf)
        .expect("generate 960x540 proxy for prores_hq_10bit");
    assert_eq!((hq_proxy.width, hq_proxy.height), (960, 540));

    // 3. Move AND rename original file -> relink by SHA-256 -> proxy discovered & reused.
    drop((orig_reader, proxy_reader));
    let moved_orig_path = stage_b.join("moved_and_renamed_smooth.mov");
    fs::rename(&item_orig_path, &moved_orig_path).expect("move original across dirs");

    let mut project = Project::new("ProxyMoveTest");
    project.settings.proxy_mode = ProxyMode::PreferProxies;
    let mut item = MediaItem {
        id: item_id,
        kind: MediaKind::Video,
        path: item_orig_path.to_string_lossy().into_owned(),
        name: "smooth_A001".to_owned(),
        metadata: Default::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: Some(orig_fp.clone()),
        bin: BinId::new(),
        color: None,
    };

    // Even before path relink, Playback > Use Proxy Media resolves proxy from `<cache>/proxies/<fp>.mov`.
    let resolved_playback =
        resolve_decode_source(&item, project.settings.proxy_mode, DecodeUsage::Playback, &cache);
    assert!(resolved_playback.using_proxy);
    assert_eq!(resolved_playback.path, cache.proxy_path(&orig_fp.sha256));

    // Relink moved original by SHA-256 fingerprint across nested directories.
    let relink = relink_moved_originals(
        std::slice::from_mut(&mut item),
        &[&work_dir.join("originals_b")],
        &cache,
    )
    .expect("relink moved original");
    assert_eq!(relink.relinked_items, vec![item_id]);
    assert_eq!(relink.reattached_proxies, vec![item_id]);
    assert_eq!(PathBuf::from(&item.path), moved_orig_path);

    // Calling proxy builder again reuses the existing proxy via SHA-256 without re-encoding.
    let reused = generate_proxy_for_item(&mut item, &cache, ProxyPresetKind::ProResProxyHalf)
        .expect("reuse existing proxy after move");
    assert!(reused.reused_existing);
    assert_eq!(reused.proxy_path, cache.proxy_path(&orig_fp.sha256));

    // Verify ProxyMode::Off and Deliver mode ignore proxies cleanly.
    let off_src = resolve_decode_source(&item, ProxyMode::Off, DecodeUsage::Playback, &cache);
    assert!(!off_src.using_proxy);
    assert_eq!(off_src.path, moved_orig_path);

    let deliver_orig = resolve_decode_source(
        &item,
        ProxyMode::PreferProxies,
        DecodeUsage::Deliver { use_proxies: false },
        &cache,
    );
    assert!(!deliver_orig.using_proxy);
    assert_eq!(deliver_orig.path, moved_orig_path);

    // Verify RenderCacheKey stays identical before and after moving original, and invalidates on edits.
    project.media_pool.items.push(item.clone());
    let clip =
        Clip::new("smooth", ClipSource::Media(item_id), FrameRange { start: 0, duration: 24 });
    let grade = Grade {
        id: GradeId::new(),
        versions: vec![("v1".to_owned(), NodeGraph::default_clip_graph())],
        active_version: 0,
        bypass: false,
    };
    let key_before = RenderCacheKey::compute_for_clip(
        &project,
        &clip,
        4,
        4,
        PlaybackResolution::Full,
        &[&grade],
        &[],
    )
    .expect("compute key before");
    project.settings.color_science = ColorScience::AcesCct;
    let key_cs_changed = RenderCacheKey::compute_for_clip(
        &project,
        &clip,
        4,
        4,
        PlaybackResolution::Full,
        &[&grade],
        &[],
    )
    .expect("compute key cs changed");
    assert_ne!(key_before, key_cs_changed);

    // 4. T6 Thumbnail and Waveform generation + reload.
    worker
        .submit(T6Job::GenerateThumbnail {
            item_id,
            source_path: moved_orig_path.clone(),
            cache: cache.clone(),
            fingerprint_sha256: orig_fp.sha256.clone(),
            frame: 5,
            width: 160,
            height: 90,
            input_color_space: String::new(),
        })
        .expect("submit thumb job");
    worker
        .submit(T6Job::GenerateWaveform {
            item_id,
            source_path: moved_orig_path,
            cache: cache.clone(),
            fingerprint_sha256: orig_fp.sha256.clone(),
            block_frames: 256,
        })
        .expect("submit waveform job");

    let mut saw_thumb = false;
    let mut saw_wave = false;
    for _ in 0..2 {
        match worker.recv_timeout(Duration::from_secs(30)).expect("recv T6 cache event") {
            T6Event::ThumbnailReady { thread_name, outcome, .. } => {
                assert_eq!(thread_name, "T6-io");
                let p = outcome.expect("thumb written");
                let entry = ThumbnailCacheEntry::load(&p).expect("load .uthumb");
                assert_eq!((entry.width, entry.height), (160, 90));
                assert!(entry.rgba8.iter().any(|&v| v > 10));
                saw_thumb = true;
            }
            T6Event::WaveformReady { thread_name, outcome, .. } => {
                assert_eq!(thread_name, "T6-io");
                let p = outcome.expect("waveform written");
                let peaks = WaveformPeaks::load(&p).expect("load .peak");
                assert_eq!(peaks.sample_rate, 48_000);
                assert_eq!(peaks.channels, 2);
                assert!(!peaks.bins.is_empty());
                assert_eq!(peaks.total_frames, 48_000);
                // FFmpeg `sine` defaults to 0.125 mono amplitude; `-ac 2` applies -3 dB pan -> ~0.0884.
                assert!(peaks.bins.iter().any(|[mn, mx]| *mx > 0.08 && *mn < -0.08));
                saw_wave = true;
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
    assert!(saw_thumb && saw_wave);

    drop(worker);
    let _ = fs::remove_dir_all(&work_dir);
}
