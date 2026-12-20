//! Gate VG-MED-002 (M2-02): Frame-accurate decode & seek, 8-frame look-ahead,
//! VFR PTS conform, and bounded reader pool (`max 4 concurrent readers per item`).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;
use umbra_ffi::{DecodedVideoFrame, FfiError, MediaReader, MediaReaderPool, Status};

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

fn assert_frames_bit_equal(label: &str, seq: &DecodedVideoFrame, random: &DecodedVideoFrame) {
    assert_eq!(seq.width, random.width, "{label}: width mismatch");
    assert_eq!(seq.height, random.height, "{label}: height mismatch");
    assert_eq!(seq.pixel_format, random.pixel_format, "{label}: pixel_format mismatch");
    assert_eq!(seq.bit_depth, random.bit_depth, "{label}: bit_depth mismatch");
    assert_eq!(seq.source_pts, random.source_pts, "{label}: source_pts mismatch");
    assert_eq!(seq.planes, random.planes, "{label}: plane layout mismatch");
    assert_eq!(seq.data, random.data, "{label}: pixel data mismatch (not bit-exact)");
}

fn verify_200_random_seeks(path: &str, target_fps_num: i64, target_fps_den: i64, label: &str) {
    let mut seq_reader =
        MediaReader::open(path, target_fps_num, target_fps_den).expect("open sequential reader");
    let duration = seq_reader.stats().duration_frames;
    assert!(duration >= 24, "{label}: expected >= 24 frames, got {duration}");

    let mut sequential = Vec::with_capacity(usize::try_from(duration).expect("duration usize"));
    for f in 0..duration {
        let decoded = seq_reader.read_frame(f).expect("sequential decode");
        assert!(decoded.num_planes >= 1);
        assert!(decoded.plane_bytes(0).is_some());
        sequential.push(decoded);
    }
    assert_eq!(seq_reader.stats().seeks, 0, "{label}: sequential pass should perform 0 seeks");
    assert_ne!(
        sequential[0].data,
        sequential[sequential.len() / 2].data,
        "{label}: frame 0 and middle frame should differ (animated testsrc2)"
    );

    let mut rand_reader =
        MediaReader::open(path, target_fps_num, target_fps_den).expect("open seek reader");
    let dur_u64 = u64::try_from(duration).expect("positive duration");
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15 ^ dur_u64;
    for step in 0..200u32 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let idx_u64 = if step % 2 == 0 {
            (state % (dur_u64 / 2)).min(dur_u64 - 1)
        } else {
            ((dur_u64 / 2) + (state % (dur_u64 - dur_u64 / 2))).min(dur_u64 - 1)
        };
        let target_frame = i64::try_from(idx_u64).expect("frame idx");
        let seq_idx = usize::try_from(idx_u64).expect("frame usize");
        let got = rand_reader.read_frame(target_frame).expect("random seek decode");
        assert_frames_bit_equal(
            &format!(
                "{label} step={step} frame={target_frame} (seq_backend={} rand_backend={})",
                seq_reader.stats().decode_backend,
                rand_reader.stats().decode_backend
            ),
            &sequential[seq_idx],
            &got,
        );
    }
    let stats = rand_reader.stats();
    assert!(
        stats.seeks > 50,
        "{label}: expected real seeks during random jumps, got {}",
        stats.seeks
    );
}

#[test]
fn vg_med_002_seek_lookahead_vfr_and_pool() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let err = MediaReader::open("does-not-exist.mov", 0, 1).expect_err("expected Unsupported");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        let pool = MediaReaderPool::new(4, 8);
        let err_pool = pool
            .try_acquire("does-not-exist.mov", 0, 1, 0)
            .expect_err("expected Unsupported from pool");
        assert!(matches!(err_pool, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends(
            "VG-MED-002 native decode/seek checks (UMBRA_WITH_FFMPEG=OFF)",
        );
        return;
    }

    let media_dir = ensure_test_media_generated();
    let cases = [
        ("prores_hq_10bit.mov", 0, 1, false, "prores_hq_10bit"),
        ("dnxhr_hqx.mov", 0, 1, false, "dnxhr_hqx"),
        ("h264_yuv420p_8bit.mp4", 0, 1, false, "h264_8bit"),
        ("hevc_10bit.mov", 0, 1, false, "hevc_10bit"),
        ("png_seq/frame_%04d.png", 0, 1, false, "png_seq"),
        ("vfr_h264.mp4", 24, 1, true, "vfr_conform_24fps"),
        ("vfr_h264.mp4", 30, 1, true, "vfr_conform_30fps"),
    ];

    for (rel, fps_n, fps_d, expect_vfr, label) in cases {
        let full = media_dir.join(rel);
        let path_str = full.to_string_lossy();
        let probe = umbra_ffi::probe_media(&path_str).expect("probe before decode test");
        assert_eq!(probe.vfr, expect_vfr, "{label}: unexpected vfr flag in {probe:?}");
        verify_200_random_seeks(&path_str, fps_n, fps_d, label);
    }

    // 8-frame look-ahead prefetch check (EMAD §7.1).
    let prores_path = media_dir.join("prores_hq_10bit.mov").to_string_lossy().into_owned();
    let mut lookahead_reader =
        MediaReader::open(&prores_path, 0, 1).expect("open lookahead reader");
    lookahead_reader.prefetch(10, 8).expect("prefetch 8 frames");
    let before = lookahead_reader.stats();
    assert_eq!(before.cache_capacity, 8);
    assert_eq!(before.cache_len, 8);
    for f in 10..18i64 {
        let _ = lookahead_reader.read_frame(f).expect("read prefetched frame");
    }
    let after = lookahead_reader.stats();
    assert_eq!(after.cache_hits - before.cache_hits, 8, "all 8 prefetched frames must hit cache");
    assert_eq!(after.cache_misses, before.cache_misses, "prefetched window must have 0 misses");
    assert_eq!(after.seeks, before.seeks, "prefetched reads must issue 0 seeks");

    // ReaderPool bound & LRU reuse check (`max 4 concurrent readers per media item`, EMAD §7.1).
    let pool = MediaReaderPool::new(4, 8);
    let r1 = pool.try_acquire(&prores_path, 0, 1, 0).expect("lease 1");
    let mut r2 = pool.try_acquire(&prores_path, 0, 1, 15).expect("lease 2");
    let _ = r2.read_frame(15).expect("read lease 2");
    let r3 = pool.try_acquire(&prores_path, 0, 1, 30).expect("lease 3");
    let r4 = pool.try_acquire(&prores_path, 0, 1, 40).expect("lease 4");
    assert_eq!(pool.stats().active_leases, 4);

    let fifth = pool.try_acquire(&prores_path, 0, 1, 5);
    assert!(
        matches!(fifth, Err(FfiError::Native { status: Status::OutOfMemory, .. })),
        "5th concurrent lease must be rejected when max_per_item=4"
    );

    drop(r2);
    assert_eq!(pool.stats().active_leases, 3);
    assert_eq!(pool.stats().idle_readers, 1);

    let mut r5 = pool.try_acquire(&prores_path, 0, 1, 16).expect("reuse returned reader");
    let frame16 = r5.read_frame(16).expect("decode from reused reader");
    assert_eq!(frame16.timeline_frame, 16);
    let ps = pool.stats();
    assert_eq!(ps.active_leases, 4);
    assert_eq!(ps.idle_readers, 0);
    assert_eq!(ps.reused_leases, 1);
    assert_eq!(ps.total_opens, 4);
    drop((r1, r3, r4, r5));
    assert_eq!(pool.stats().active_leases, 0);
    assert_eq!(pool.stats().idle_readers, 4);
}
