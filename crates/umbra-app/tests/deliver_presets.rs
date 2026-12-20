//! M7-15 Deliver page presets & queue snapshot test (`VG-DLV-001`; `EMAD 6`).

#![allow(clippy::expect_used)]

use std::path::PathBuf;

use umbra_app::deliver_queue::{
    JobStatus, RenderQueue, default_presets_dir, expand_tokens, load_presets_from_dir,
    pack_rgba8_to_yuv420p, pack_rgba8_to_yuv422p10le, write_wav_pcm24_atomic,
};
use umbra_ffi::{AudioEncodeCodec, MediaWriter, model3d_backend_info, probe_media};

#[test]
fn deliver_presets_all_ten_load_tokens_queue_and_encode() -> Result<(), String> {
    let dir = default_presets_dir();
    let presets = load_presets_from_dir(&dir).expect("load presets");
    assert_eq!(presets.len(), 10, "expected 10 built-in presets in {}", dir.display());

    for required in [
        "audio-wav",
        "dnxhr-hqx",
        "exr-half-seq",
        "h264-review",
        "png-alpha-seq",
        "prores-422-hq",
        "prores-4444",
        "vimeo-1080p",
        "youtube-1080p",
        "youtube-2160p",
    ] {
        assert!(presets.iter().any(|p| p.id == required), "missing preset {required}");
    }

    assert_eq!(
        expand_tokens("%{Timeline}_%{Date}_%{Version}_%{Clip}", "Main", "2026-12-20", "v1", "A01"),
        "Main_2026-12-20_v1_A01"
    );

    // Queue snapshot immutability + reorder + duplicate + stop.
    let mut q = RenderQueue::default();
    let pr = presets.iter().find(|p| p.id == "prores-422-hq").expect("prores preset").clone();
    let j1 = q.add_snapshot("Main", "(tl: 1)", pr.clone(), PathBuf::from("a.mov"), 24);
    let j2 = q.duplicate(j1).expect("duplicate");
    assert_eq!(q.jobs.len(), 2);
    q.reorder(1, 0);
    assert_eq!(q.jobs[0].id, j2);
    q.stop(j2);
    assert_eq!(q.jobs[0].status, JobStatus::Stopped);
    q.remove(j2);
    assert_eq!(q.jobs.len(), 1);

    // Atomic WAV write verification.
    let tmp = std::env::temp_dir().join("umbra_dlv_test");
    let _ = std::fs::create_dir_all(&tmp);
    let wav_path = tmp.join("tone.wav");
    write_wav_pcm24_atomic(&wav_path, 48_000, 2, &vec![0.1_f32; 480 * 2]).expect("wav write");
    assert!(wav_path.is_file());
    let _ = std::fs::remove_file(&wav_path);

    // Encode check for every muxed video preset when FFmpeg is enabled.
    let _ = model3d_backend_info();
    let rgba = vec![128u8; 320 * 180 * 4];
    for p in &presets {
        if matches!(p.container.as_str(), "exr_seq" | "png_seq" | "wav") {
            continue;
        }
        let ext = &p.container;
        let out = tmp.join(format!("vg_dlv_001_{}.{ext}", p.id));
        let spec = p.to_encode_spec(&out, 320, 180, 24, 1).expect("to_encode_spec");
        let mut writer = match MediaWriter::open(&spec) {
            Ok(w) => w,
            Err(umbra_ffi::FfiError::Native { status: umbra_ffi::Status::Unsupported, .. }) => {
                // Skip gracefully on CI builds without FFmpeg or missing HW encoder.
                continue;
            }
            Err(e) => return Err(format!("MediaWriter::open failed for {}: {e}", p.id)),
        };
        let (pix_fmt, planes, data) = if p.bit_depth >= 10 {
            let (pl, d) = pack_rgba8_to_yuv422p10le(&rgba, 320, 180);
            ("yuv422p10le", pl, d)
        } else {
            let (pl, d) = pack_rgba8_to_yuv420p(&rgba, 320, 180);
            ("yuv420p", pl, d)
        };
        for _ in 0..4 {
            writer.write_video_frame(320, 180, pix_fmt, &planes, &data).expect("write video frame");
        }
        if spec.audio_codec != AudioEncodeCodec::None {
            let _ = writer.write_audio_planar_f32(48_000, 2, 8_000, &vec![0.0_f32; 16_000]);
        }
        let summary = writer.finish().expect("finish mux");
        assert!(summary.frames_encoded >= 4, "preset {} encoded {}", p.id, summary.frames_encoded);
        let probed = probe_media(&out.to_string_lossy()).expect("probe encoded");
        assert_eq!((probed.width, probed.height), (320, 180), "preset {} dims", p.id);
        let _ = std::fs::remove_file(&out);
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}
