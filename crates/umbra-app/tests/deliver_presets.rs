//! M7-15 Deliver page presets, CLI render, and VG-DLV-001 verification (`EMAD 6`).

#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use exr::meta::MetaData;
use exr::meta::attribute::SampleType;
use umbra_app::codec::prores::{ChromaFormat, decode_frame};
use umbra_app::deliver_queue::{
    JobStatus, RenderPreset, RenderQueue, default_presets_dir, expand_tokens,
    load_presets_from_dir, write_wav_pcm24_atomic,
};
use umbra_app::image_seq::{ExrChromaticities, PngPixels, read_exr_rgba, read_png};
use umbra_audio::loudness_meter::LoudnessMeter;
use umbra_core::ids::{BinId, MediaId};
use umbra_core::project::{
    ColorScience, MediaItem, MediaKind, MediaMetadata, OutputDrt, OutputSpace, Project,
};
use umbra_core::time::{FrameRange, Rational};
use umbra_core::timeline::{Clip, ClipSource, Generator, Track, TrackKind};
use umbra_ffi::{
    AudioReader, EncodedPacketReader, media_backend_info, model3d_backend_info, probe_media,
};

fn umbra_bin() -> &'static str {
    env!("CARGO_BIN_EXE_umbra-app")
}

fn measure_wav_lufs(interleaved: &[f32], sample_rate: u32) -> f64 {
    let mut meter = LoudnessMeter::new(sample_rate, 2);
    meter.push_interleaved(interleaved);
    meter.report().integrated_lufs
}

fn measure_media_audio_lufs(path: &Path) -> Result<(u32, u16, usize, f64), String> {
    let mut reader = AudioReader::open(&path.to_string_lossy()).map_err(|e| e.to_string())?;
    let info = reader.info();
    let ch = usize::from(info.channels);
    let mut meter = LoudnessMeter::new(info.sample_rate, ch);
    let mut cursor = 0_i64;
    let mut total = 0_usize;
    let mut interleaved = Vec::new();
    loop {
        let block = reader.read_frames(cursor, 8192).map_err(|e| e.to_string())?;
        let n = block.frames as usize;
        if n == 0 {
            break;
        }
        interleaved.clear();
        interleaved.reserve(n * ch);
        for i in 0..n {
            for c in 0..ch {
                interleaved.push(block.planar_data[c * n + i]);
            }
        }
        meter.push_interleaved(&interleaved);
        total += n;
        cursor += i64::from(block.frames);
    }
    Ok((info.sample_rate, info.channels, total, meter.report().integrated_lufs))
}

fn read_pcm24_wav_interleaved(path: &Path) -> Result<(u32, u16, Vec<f32>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read '{}': {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("invalid WAV header".into());
    }
    let ch = u16::from_le_bytes([bytes[22], bytes[23]]);
    let sr = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let bits = u16::from_le_bytes([bytes[34], bytes[35]]);
    if bits != 24 {
        return Err(format!("expected 24-bit WAV, got {bits}"));
    }
    let data = &bytes[44..];
    let mut out = Vec::with_capacity(data.len() / 3);
    for c in data.as_chunks::<3>().0 {
        let raw = i32::from_le_bytes([c[0], c[1], c[2], if c[2] & 0x80 != 0 { 0xFF } else { 0 }]);
        out.push(raw as f32 / 8_388_607.0);
    }
    Ok((sr, ch, out))
}

fn build_5s_reference_project(tmp: &Path) -> (PathBuf, f64) {
    // 5 seconds at 24 fps = 120 frames, 48 kHz stereo 1 kHz sine at -15 LUFS range.
    const FPS: i64 = 24;
    const FRAMES: i64 = 120;
    const SR: u32 = 48_000;
    const SAMPLES: usize = 5 * 48_000;
    let mut wav_pcm = Vec::with_capacity(SAMPLES * 2);
    for i in 0..SAMPLES {
        let s = 0.25_f32 * (std::f32::consts::TAU * 1000.0 * i as f32 / SR as f32).sin();
        wav_pcm.push(s);
        wav_pcm.push(s);
    }
    let ref_lufs = measure_wav_lufs(&wav_pcm, SR);
    assert!(ref_lufs.is_finite(), "reference WAV loudness must be finite, got {ref_lufs}");
    let wav_name = "vg_dlv_001_ref_sine.wav";
    let wav_path = tmp.join(wav_name);
    write_wav_pcm24_atomic(&wav_path, SR, 2, &wav_pcm).expect("write reference WAV");

    let fps_r = Rational::new(FPS, 1).expect("24 fps");
    let mut project = Project::new("vg_dlv_001_ref");
    project.settings.timeline_width = 320;
    project.settings.timeline_height = 180;
    project.settings.frame_rate = fps_r;
    project.settings.color_science = ColorScience::UmbraManaged;
    project.settings.output_space = OutputSpace::Rec709Gamma24;
    project.settings.color_management.output_drt = OutputDrt::None;

    let audio_id = MediaId::new();
    let audio_item = MediaItem {
        id: audio_id,
        kind: MediaKind::Audio,
        path: wav_name.to_owned(),
        name: "ref_sine".to_owned(),
        metadata: MediaMetadata::default(),
        proxy_path: None,
        waveform_cache: None,
        fingerprint: None,
        bin: project.media_pool.bins.first().map_or_else(BinId::new, |b| b.id),
        color: None,
    };
    project.media_pool.items.push(audio_item);

    // Main timeline: frames 0..96 opaque 0.18 grey, frames 96..120 cropped solid leaving right 25% transparent.
    let mut main_tl = umbra_core::timeline::Timeline::new("Main", fps_r);

    let mut c_grey = Clip::new(
        "grey_018",
        ClipSource::Generator(Generator::Solid { rgba: [0.18, 0.18, 0.18, 1.0] }),
        FrameRange::new(0, 96),
    );
    c_grey.transform.crop_ltrb = [0.0, 0.0, 0.0, 0.0];

    let mut c_crop = Clip::new(
        "cropped_alpha",
        ClipSource::Generator(Generator::Solid { rgba: [0.5, 0.25, 0.1, 1.0] }),
        FrameRange::new(96, 24),
    );
    // `layers::xf_uniform` reads `crop_ltrb` as `[left, right, top, bottom]` in source px.
    c_crop.transform.crop_ltrb = [0.0, 80.0, 0.0, 0.0];

    let mut v1 = Track::new(TrackKind::Video, "V1");
    v1.clips.push(c_grey);
    v1.clips.push(c_crop);
    main_tl.video_tracks = vec![v1];

    let a_clip = Clip::new("ref_sine", ClipSource::Media(audio_id), FrameRange::new(0, FRAMES));
    let mut a1 = Track::new(TrackKind::Audio, "A1");
    a1.clips.push(a_clip);
    main_tl.audio_tracks = vec![a1];

    // Secondary timeline ("Alt"): 24 frames of vivid green, active_timeline remains Main so --timeline Alt is genuinely tested.
    let mut alt_tl = umbra_core::timeline::Timeline::new("Alt", fps_r);
    let mut alt_v1 = Track::new(TrackKind::Video, "V1");
    alt_v1.clips.push(Clip::new(
        "alt_green",
        ClipSource::Generator(Generator::Solid { rgba: [0.02, 0.4, 0.02, 1.0] }),
        FrameRange::new(0, 24),
    ));
    alt_tl.video_tracks = vec![alt_v1];

    project.active_timeline = Some(main_tl.id);
    project.timelines = vec![main_tl, alt_tl];

    let proj_path = tmp.join("vg_dlv_001.umbra");
    umbra_core::io::save(&project, &proj_path).expect("save reference project");
    (proj_path, ref_lufs)
}

fn assert_no_part_files(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            assert!(
                !s.ends_with(".part"),
                "leftover partial output file: {}",
                entry.path().display()
            );
        }
    }
}

fn expected_codec_and_fourcc(
    preset: &RenderPreset,
) -> Result<(&'static str, Option<&'static str>), String> {
    match preset.video_codec.as_str() {
        "prores" => match preset.profile.as_str() {
            "4444" => Ok(("prores", Some("ap4h"))),
            _ => Ok(("prores", Some("apch"))),
        },
        "dnxhr" => Ok(("dnxhd", Some("AVdh"))),
        "h264" => Ok(("h264", Some("avc1"))),
        "hevc" => Ok(("hevc", None)),
        other => Err(format!("unexpected video codec in preset {}: {other}", preset.id)),
    }
}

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

    let _ = model3d_backend_info();
    let tmp = std::env::temp_dir().join(format!("umbra_dlv_vg001_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("create temp dir");

    let (proj_path, ref_lufs) = build_5s_reference_project(&tmp);

    // 1. Unknown --timeline must fail loudly rather than rendering active_timeline (`A7-02`).
    let bad_tl_dir = tmp.join("bad_tl_out");
    let bad_out = Command::new(umbra_bin())
        .args([
            "--render",
            &proj_path.to_string_lossy(),
            "--timeline",
            "NoSuchTimeline",
            "--preset",
            "audio-wav",
            "--out",
            &tmp.join("bad.wav").to_string_lossy(),
        ])
        .output()
        .expect("spawn umbra-app");
    assert!(
        !bad_out.status.success(),
        "unknown --timeline must exit non-zero, got {:?}",
        bad_out.status
    );
    let _ = std::fs::remove_dir_all(&bad_tl_dir);

    // 2. Explicit `--timeline Alt` must select Alt instead of falling back to Main (`A7-02`).
    let alt_png_dir = tmp.join("alt_png_seq");
    let alt_res = Command::new(umbra_bin())
        .args([
            "--render",
            &proj_path.to_string_lossy(),
            "--timeline",
            "Alt",
            "--preset",
            "png-alpha-seq",
            "--out",
            &alt_png_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn umbra-app --timeline Alt");
    assert!(
        alt_res.status.success(),
        "Alt deliver failed: {}",
        String::from_utf8_lossy(&alt_res.stderr)
    );
    assert!(alt_png_dir.join("frame_0023.png").is_file(), "Alt must write 24 frames");
    assert!(!alt_png_dir.join("frame_0024.png").exists(), "Alt must stop at 24 frames");
    let alt_img = read_png(&alt_png_dir.join("frame_0000.png")).expect("read Alt png");
    let PngPixels::Rgba8(ref alt_px) = alt_img.pixels else {
        return Err("expected Rgba8 PNG for Alt".to_owned());
    };
    let center =
        ((alt_img.height as usize / 2) * alt_img.width as usize + (alt_img.width as usize / 2)) * 4;
    assert!(
        alt_px[center + 1] > 150 && alt_px[center] < 90,
        "Alt timeline pixel should be green, got {:?}",
        &alt_px[center..center + 4]
    );
    let _ = std::fs::remove_dir_all(&alt_png_dir);

    let ffmpeg_enabled = media_backend_info().ffmpeg_enabled;
    let mut skipped_presets: Vec<String> = Vec::new();

    // 3. Render and verify EVERY one of the 10 built-in presets against the 5 s reference timeline.
    for p in &presets {
        let out_path = match p.container.as_str() {
            "wav" => tmp.join(format!("vg_dlv_001_{}.wav", p.id)),
            "exr_seq" | "png_seq" => tmp.join(format!("vg_dlv_001_{}", p.id)),
            ext => tmp.join(format!("vg_dlv_001_{}.{ext}", p.id)),
        };
        let status = Command::new(umbra_bin())
            .args([
                "--render",
                &proj_path.to_string_lossy(),
                "--timeline",
                "Main",
                "--preset",
                &p.id,
                "--out",
                &out_path.to_string_lossy(),
            ])
            .output()
            .map_err(|e| format!("spawn deliver for {}: {e}", p.id))?;

        if !ffmpeg_enabled && !matches!(p.container.as_str(), "exr_seq" | "png_seq") {
            assert_eq!(status.status.code(), Some(3), "preset {} without FFmpeg", p.id);
            skipped_presets.push(p.id.clone());
            continue;
        }
        assert!(
            status.status.success(),
            "Deliver preset {} failed ({:?}):\nstdout: {}\nstderr: {}",
            p.id,
            status.status,
            String::from_utf8_lossy(&status.stdout),
            String::from_utf8_lossy(&status.stderr)
        );
        assert_no_part_files(&tmp);

        match p.container.as_str() {
            "wav" => {
                let (sr, ch, pcm) = read_pcm24_wav_interleaved(&out_path)?;
                assert_eq!((sr, ch), (48_000, 2), "audio-wav rate/channels");
                assert_eq!(pcm.len() / 2, 5 * 48_000, "audio-wav sample count");
                let out_lufs = measure_wav_lufs(&pcm, sr);
                assert!(
                    (out_lufs - ref_lufs).abs() <= 0.1,
                    "audio-wav loudness {out_lufs:.3} LUFS vs timeline {ref_lufs:.3} LUFS (> 0.1 LU)"
                );
            }
            "exr_seq" => {
                assert_no_part_files(&out_path);
                let f0 = out_path.join("frame_0000.exr");
                let f100 = out_path.join("frame_0100.exr");
                let f119 = out_path.join("frame_0119.exr");
                assert!(f0.is_file() && f100.is_file() && f119.is_file(), "120 EXR frames");
                let meta = MetaData::read_from_file(&f0, false).expect("read EXR header");
                assert!(
                    meta.headers[0].channels.list.iter().all(|c| c.sample_type == SampleType::F16),
                    "EXR must store half-float F16 samples"
                );
                let to_f32_px = |p: umbra_app::image_seq::ExrPixels| -> Vec<f32> {
                    match p {
                        umbra_app::image_seq::ExrPixels::Half(v) => {
                            v.into_iter().map(half::f16::to_f32).collect()
                        }
                        umbra_app::image_seq::ExrPixels::Float(v) => v,
                    }
                };
                let exr0 = read_exr_rgba(&f0).expect("read frame 0 EXR");
                assert_eq!((exr0.width, exr0.height), (1920, 1080));
                let chrom = exr0.chromaticities.expect("UWG chromaticities in EXR header");
                assert!(chrom.approx_eq(&ExrChromaticities::uwg(), 1e-4), "UWG chromaticities");
                assert!(
                    matches!(exr0.pixels, umbra_app::image_seq::ExrPixels::Half(_)),
                    "exr-half-seq must store ExrPixels::Half"
                );
                let px0 = to_f32_px(exr0.pixels);
                let c_idx = (540 * 1920 + 960) * 4;
                assert!(
                    (px0[c_idx] - 0.18).abs() < 0.01 && (px0[c_idx + 3] - 1.0).abs() < 0.01,
                    "EXR frame 0 must store scene-linear 0.18 grey, got {:?}",
                    &px0[c_idx..c_idx + 4]
                );
                let exr100 = read_exr_rgba(&f100).expect("read frame 100 EXR");
                let px100 = to_f32_px(exr100.pixels);
                let left_a = px100[(540 * 1920 + 200) * 4 + 3];
                let right_a = px100[(540 * 1920 + 1800) * 4 + 3];
                assert!(left_a > 0.99 && right_a < 0.01, "EXR alpha left={left_a} right={right_a}");
            }
            "png_seq" => {
                assert_no_part_files(&out_path);
                let f0 = out_path.join("frame_0000.png");
                let f100 = out_path.join("frame_0100.png");
                let f119 = out_path.join("frame_0119.png");
                assert!(f0.is_file() && f100.is_file() && f119.is_file(), "120 PNG frames");
                let png0 = read_png(&f0).expect("read frame 0 PNG");
                assert_eq!((png0.width, png0.height), (1920, 1080));
                let PngPixels::Rgba8(ref px0) = png0.pixels else {
                    return Err("png-alpha-seq must produce Rgba8".to_owned());
                };
                let ci = (540 * 1920 + 960) * 4;
                assert!(
                    px0[ci].abs_diff(125) <= 2 && px0[ci + 3] == 255,
                    "PNG frame 0 center expected ~[125,125,125,255], got {:?}",
                    &px0[ci..ci + 4]
                );
                let png100 = read_png(&f100).expect("read frame 100 PNG");
                let PngPixels::Rgba8(ref px100) = png100.pixels else {
                    return Err("png-alpha-seq must produce Rgba8".to_owned());
                };
                let left_a = px100[(540 * 1920 + 200) * 4 + 3];
                let right_a = px100[(540 * 1920 + 1800) * 4 + 3];
                assert!(
                    left_a == 255 && right_a == 0,
                    "PNG real alpha left={left_a} right={right_a}"
                );
            }
            _ => {
                let out_str = out_path.to_string_lossy();
                let probed = probe_media(&out_str).expect("probe movie");
                let (exp_codec, exp_fourcc) = expected_codec_and_fourcc(p)?;
                assert_eq!(probed.codec, exp_codec, "preset {} codec", p.id);
                if let Some(fc) = exp_fourcc
                    && (p.video_codec == "prores" || !probed.profile_fourcc.is_empty())
                {
                    assert!(
                        probed.profile_fourcc.eq_ignore_ascii_case(fc),
                        "preset {} fourcc '{}', expected '{fc}'",
                        p.id,
                        probed.profile_fourcc
                    );
                }
                assert_eq!(
                    (probed.width, probed.height),
                    (p.width, p.height),
                    "preset {} dims",
                    p.id
                );
                assert_eq!((probed.fps_num, probed.fps_den), (24, 1), "preset {} rate", p.id);
                assert_eq!(probed.duration_frames, 120, "preset {} duration", p.id);
                assert!(
                    !probed.color_primaries.is_empty()
                        && !probed.color_transfer.is_empty()
                        && !probed.color_matrix.is_empty(),
                    "preset {} missing color tags",
                    p.id
                );
                assert_eq!(probed.audio_channels, 2, "preset {} audio channels", p.id);
                assert_eq!(probed.audio_sample_rate, 48_000, "preset {} audio rate", p.id);
                let (asr, ach, _samples, out_lufs) = measure_media_audio_lufs(&out_path)?;
                assert_eq!((asr, ach), (48_000, 2), "preset {} decoded audio format", p.id);
                assert!(
                    (out_lufs - ref_lufs).abs() <= 0.1,
                    "preset {} audio loudness {out_lufs:.3} LUFS vs timeline {ref_lufs:.3} LUFS (> 0.1 LU)",
                    p.id
                );
                if p.id == "prores-422-hq" {
                    let mut pkt_r =
                        EncodedPacketReader::open(&out_str).expect("open prores-422-hq pkts");
                    let pkt0 = pkt_r.read_next_packet().expect("read prores-422-hq pkt 0");
                    assert!(!pkt0.eof);
                    let decoded = decode_frame(&pkt0.data).expect("decode prores-422-hq pkt 0");
                    assert_eq!(decoded.chroma, ChromaFormat::Yuv422, "prores-422-hq must be 4:2:2");
                    let y_mid = decoded.y[540 * 1920 + 960];
                    let expected_y = (64.0_f64 + 876.0 * (125.0 / 255.0)).round() as u16;
                    assert!(
                        y_mid.abs_diff(expected_y) <= 4,
                        "prores-422-hq GPU-packed luma y={y_mid} vs expected ~{expected_y}"
                    );
                }
                if p.id == "prores-4444" {
                    let mut pkt_r =
                        EncodedPacketReader::open(&out_str).expect("open prores-4444 pkts");
                    let mut pkt100 = None;
                    for idx in 0..=100 {
                        let pkt = pkt_r.read_next_packet().expect("read prores-4444 pkt");
                        assert!(!pkt.eof);
                        if idx == 100 {
                            pkt100 = Some(pkt.data);
                        }
                    }
                    let decoded = decode_frame(&pkt100.expect("frame 100 pkt"))
                        .expect("decode prores-4444 packet");
                    assert_eq!(decoded.chroma, ChromaFormat::Yuv444, "prores-4444 must be 4:4:4");
                    let alpha = decoded.alpha.as_ref().expect("prores-4444 must carry alpha plane");
                    let la = alpha[540 * 1920 + 200];
                    let ra = alpha[540 * 1920 + 1800];
                    assert!(la > 900 && ra < 100, "prores-4444 alpha left={la} right={ra}");
                }
            }
        }
    }

    if !skipped_presets.is_empty() {
        umbra_ffi::skip_unless_full_backends(&format!(
            "VG-DLV-001 FFmpeg audio/muxed presets [{}] skipped (UMBRA_WITH_FFMPEG=OFF; verified tokens, RenderQueue, --timeline error/Alt, exr-half-seq, png-alpha-seq)",
            skipped_presets.join(", ")
        ));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(())
}
