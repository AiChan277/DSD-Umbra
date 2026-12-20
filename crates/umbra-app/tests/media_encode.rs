//! Integration tests for M2-07: encode & mux across MP4/MOV/MKV/MXF OP1a,
//! H.264/HEVC/AV1 (hardware-first + OpenH264/SVT-AV1 fallbacks), all 6 ProRes profiles
//! (`apco`..`ap4x`), all 5 DNxHR profiles (`dnxhr_lb`..`dnxhr_444`), FFV1, AAC/PCM/FLAC/Opus,
//! colour tags, SMPTE ST 2086 + MaxCLL/MaxFALL HDR metadata, and explicit missing-HW errors.

#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use umbra_ffi::{
    AudioEncodeCodec, AudioReader, ContainerFormat, DecodeOptions, DecodePreference, EncodeJobSpec,
    EncoderHwPreference, FfiError, HdrMetadataSpec, MediaReader, MediaWriter, Status,
    VideoEncodeCodec, probe_media,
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

struct TestSrc2Fixture {
    frames_hd: Vec<umbra_ffi::DecodedVideoFrame>,
    frames_sd: Vec<umbra_ffi::DecodedVideoFrame>,
    audio_sample_rate: u32,
    audio_channels: u16,
    audio_frames: u32,
    audio_planar: Vec<f32>,
}

fn load_48_testsrc2_frames() -> TestSrc2Fixture {
    let media_dir = ensure_test_media_generated();
    let hd_path = media_dir.join("prores_hq_10bit.mov");
    let hd_str = hd_path.to_string_lossy();
    let mut vr_hd = MediaReader::open_with_options(
        &hd_str,
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() },
    )
    .expect("open prores_hq_10bit.mov");
    let mut frames_hd = Vec::with_capacity(48);
    for i in 0..48i64 {
        frames_hd.push(vr_hd.read_frame(i).expect("decode testsrc2 1080p frame"));
    }

    let sd_path = media_dir.join("h264_yuv420p_8bit.mp4");
    let sd_str = sd_path.to_string_lossy();
    let mut vr_sd = MediaReader::open_with_options(
        &sd_str,
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() },
    )
    .expect("open h264_yuv420p_8bit.mp4");
    let mut frames_sd = Vec::with_capacity(48);
    for i in 0..48i64 {
        frames_sd.push(vr_sd.read_frame(i).expect("decode testsrc2 360p frame"));
    }

    let mut ar = AudioReader::open(&hd_str).expect("open prores_hq_10bit audio");
    let ainfo = ar.info();
    let ablk = ar.read_frames(0, 96_000).expect("read 2s audio");
    TestSrc2Fixture {
        frames_hd,
        frames_sd,
        audio_sample_rate: ainfo.sample_rate,
        audio_channels: ainfo.channels,
        audio_frames: ablk.frames,
        audio_planar: ablk.planar_data,
    }
}

fn run_encode_48_frames(
    fixture: &TestSrc2Fixture,
    spec: &EncodeJobSpec,
) -> umbra_ffi::FfiEncodeSummary {
    let mut writer = MediaWriter::open(spec).unwrap_or_else(|e| {
        panic!(
            "MediaWriter::open failed for {} ({:?}/{:?}/{}): {e}",
            spec.output_path, spec.container, spec.video_codec, spec.video_profile
        )
    });
    let frames = if spec.width >= 1280 { &fixture.frames_hd } else { &fixture.frames_sd };
    for f in frames {
        let nplanes = usize::from(f.num_planes).min(f.planes.len());
        writer
            .write_video_frame(f.width, f.height, &f.pixel_format, &f.planes[..nplanes], &f.data)
            .unwrap_or_else(|e| panic!("write_video_frame failed on {}: {e}", spec.output_path));
    }
    if spec.audio_codec != AudioEncodeCodec::None {
        writer
            .write_audio_planar_f32(
                fixture.audio_sample_rate,
                fixture.audio_channels,
                fixture.audio_frames,
                &fixture.audio_planar,
            )
            .unwrap_or_else(|e| {
                panic!("write_audio_planar_f32 failed on {}: {e}", spec.output_path)
            });
    }
    writer.finish().unwrap_or_else(|e| panic!("finish() failed on {}: {e}", spec.output_path))
}

#[test]
fn media_encode_and_mux_all_codecs_profiles_and_errors() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        let err = MediaWriter::open(&EncodeJobSpec {
            output_path: "unused_no_ffmpeg.mov".to_owned(),
            ..EncodeJobSpec::default()
        })
        .expect_err("expected Status::Unsupported when FFmpeg is off");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends("media_encode FFmpeg tests (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let fixture = load_48_testsrc2_frames();
    let out_dir = std::env::temp_dir().join(format!("umbra_m2_07_encode_{}", std::process::id()));
    let _ = fs::remove_dir_all(&out_dir);
    fs::create_dir_all(&out_dir).expect("mkdir encode out_dir");

    // 1. All 6 ProRes profiles in MOV (`apco`, `apcs`, `apcn`, `apch`, `ap4h`, `ap4x`).
    for (fourcc, expected_pix_fmt, expected_bits, audio_codec, w, h) in [
        ("apco", "yuv422p10le", 10u8, AudioEncodeCodec::Pcm16, 640u32, 360u32),
        ("apcs", "yuv422p10le", 10, AudioEncodeCodec::Pcm24, 640, 360),
        ("apcn", "yuv422p10le", 10, AudioEncodeCodec::Pcm24, 640, 360),
        ("apch", "yuv422p10le", 10, AudioEncodeCodec::Pcm24, 1920, 1080),
        ("ap4h", "yuv444p12le", 12, AudioEncodeCodec::Aac, 640, 360),
        ("ap4x", "yuv444p12le", 12, AudioEncodeCodec::Pcm24, 640, 360),
    ] {
        let path = out_dir.join(format!("prores_{fourcc}.mov"));
        let spec = EncodeJobSpec {
            output_path: path.to_string_lossy().into_owned(),
            container: ContainerFormat::Mov,
            width: w,
            height: h,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::ProRes,
            video_profile: fourcc.to_owned(),
            bit_depth: 10,
            start_timecode: "01:00:00:00".to_owned(),
            audio_codec,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            ..EncodeJobSpec::default()
        };
        let summary = run_encode_48_frames(&fixture, &spec);
        assert_eq!(summary.frames_encoded, 48);
        assert_eq!(summary.video_encoder, "prores_ks");
        assert_eq!(summary.profile_fourcc, fourcc);

        let probe = probe_media(&spec.output_path).expect("probe ProRes output");
        assert_eq!(probe.codec, "prores");
        assert_eq!(probe.profile_fourcc, fourcc, "FourCC mismatch for {fourcc}");
        assert_eq!((probe.width, probe.height), (w, h));
        assert_eq!((probe.fps_num, probe.fps_den), (24, 1));
        assert_eq!(probe.duration_frames, 48);
        assert_eq!(probe.pixel_format, expected_pix_fmt);
        assert_eq!(probe.bit_depth, expected_bits);
        assert_eq!(probe.color_primaries, "bt709");
        assert_eq!(probe.color_transfer, "bt709");
        assert_eq!(probe.color_matrix, "bt709");
        assert_eq!(probe.color_range, "tv");
        assert_eq!(probe.start_timecode, "01:00:00:00");
        assert_eq!(probe.audio_channels, 2);
        assert_eq!(probe.audio_sample_rate, 48_000);
        println!(
            "ProRes {fourcc}: probed ok ({}x{}, {})",
            probe.width, probe.height, probe.profile_fourcc
        );
    }

    // 2. All 5 DNxHR profiles in MOV + DNxHR HQX in MXF OP1a.
    for (prof_opt, expected_prof, expected_fmt, expected_bits) in [
        ("dnxhr_lb", "DNXHR LB", "yuv422p", 8u8),
        ("dnxhr_sq", "DNXHR SQ", "yuv422p", 8),
        ("dnxhr_hq", "DNXHR HQ", "yuv422p", 8),
        ("dnxhr_hqx", "DNXHR HQX", "yuv422p10le", 10),
        ("dnxhr_444", "DNXHR 444", "yuv444p10le", 10),
    ] {
        let path = out_dir.join(format!("{prof_opt}.mov"));
        let spec = EncodeJobSpec {
            output_path: path.to_string_lossy().into_owned(),
            container: ContainerFormat::Mov,
            width: 640,
            height: 360,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::Dnxhr,
            video_profile: prof_opt.to_owned(),
            bit_depth: expected_bits,
            audio_codec: AudioEncodeCodec::Pcm24,
            ..EncodeJobSpec::default()
        };
        let summary = run_encode_48_frames(&fixture, &spec);
        assert_eq!(summary.frames_encoded, 48);
        assert_eq!(summary.video_encoder, "dnxhd");

        let probe = probe_media(&spec.output_path).expect("probe DNxHR MOV");
        assert_eq!(probe.codec, "dnxhd");
        assert_eq!(probe.profile, expected_prof);
        assert_eq!((probe.width, probe.height), (640, 360));
        assert_eq!((probe.fps_num, probe.fps_den), (24, 1));
        assert_eq!(probe.duration_frames, 48);
        assert_eq!(probe.pixel_format, expected_fmt);
        assert_eq!(probe.bit_depth, expected_bits);
        assert_eq!(probe.color_primaries, "bt709");
        assert_eq!(probe.color_transfer, "bt709");
        assert_eq!(probe.color_matrix, "bt709");
        assert_eq!(probe.color_range, "tv");
        assert_eq!(probe.audio_channels, 2);
        assert_eq!(probe.audio_sample_rate, 48_000);
    }

    // MXF OP1a DNxHR HQX + 24-bit PCM @ 48 kHz.
    {
        let path = out_dir.join("master_dnxhr_hqx.mxf");
        let spec = EncodeJobSpec {
            output_path: path.to_string_lossy().into_owned(),
            container: ContainerFormat::Mxf,
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::Dnxhr,
            video_profile: "dnxhr_hqx".to_owned(),
            bit_depth: 10,
            start_timecode: "01:00:00:00".to_owned(),
            audio_codec: AudioEncodeCodec::Pcm24,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            ..EncodeJobSpec::default()
        };
        let summary = run_encode_48_frames(&fixture, &spec);
        assert_eq!(summary.frames_encoded, 48);
        let probe = probe_media(&spec.output_path).expect("probe MXF OP1a");
        assert_eq!(probe.codec, "dnxhd");
        assert_eq!(probe.profile, "DNXHR HQX");
        assert_eq!((probe.width, probe.height), (1920, 1080));
        assert_eq!(probe.duration_frames, 48);
        assert_eq!(probe.bit_depth, 10);
        assert_eq!(probe.audio_channels, 2);
        assert_eq!(probe.audio_sample_rate, 48_000);
        println!("MXF OP1a DNxHR HQX: probed ok");
    }

    // 3. MP4: H.264 HW, OpenH264 SW twin, HEVC HW 10-bit + BT.2020 PQ HDR metadata, AV1 HW/SVT-AV1.
    {
        let h264_hw = out_dir.join("h264_hw.mp4");
        let sum_hw = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: h264_hw.to_string_lossy().into_owned(),
                container: ContainerFormat::Mp4,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::H264,
                video_profile: "high".to_owned(),
                hw_preference: EncoderHwPreference::AutoHardwareFirst,
                allow_sw_fallback: true,
                bit_depth: 8,
                audio_codec: AudioEncodeCodec::Aac,
                ..EncodeJobSpec::default()
            },
        );
        let p = probe_media(&sum_hw.output_path).expect("probe H.264 MP4");
        assert_eq!(p.codec, "h264");
        assert_eq!((p.width, p.height), (640, 360));
        assert_eq!(p.duration_frames, 48);
        assert_eq!(p.color_primaries, "bt709");
        assert_eq!(p.color_transfer, "bt709");
        assert_eq!(p.color_matrix, "bt709");
        assert_eq!(p.audio_channels, 2);
        println!("MP4 H.264 ({}): hw={} probed ok", sum_hw.video_encoder, sum_hw.used_hardware);

        // OpenH264 software twin verification.
        let h264_sw = out_dir.join("h264_openh264.mp4");
        let sum_sw = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: h264_sw.to_string_lossy().into_owned(),
                container: ContainerFormat::Mp4,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::H264,
                video_profile: "high".to_owned(),
                hw_preference: EncoderHwPreference::SoftwareOnly,
                bit_depth: 8,
                audio_codec: AudioEncodeCodec::Aac,
                ..EncodeJobSpec::default()
            },
        );
        assert_eq!(sum_sw.video_encoder, "libopenh264");
        assert!(!sum_sw.used_hardware);
        let p_sw = probe_media(&sum_sw.output_path).expect("probe OpenH264 MP4");
        assert_eq!(p_sw.codec, "h264");
        assert_eq!(p_sw.duration_frames, 48);
    }

    {
        // HEVC Hardware 10-bit PQ with ST 2086 + MaxCLL/MaxFALL HDR metadata.
        let hevc_hdr = out_dir.join("hevc_hdr10.mp4");
        let spec_hdr = EncodeJobSpec {
            output_path: hevc_hdr.to_string_lossy().into_owned(),
            container: ContainerFormat::Mp4,
            width: 640,
            height: 360,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::Hevc,
            video_profile: "main10".to_owned(),
            hw_preference: EncoderHwPreference::AutoHardwareFirst,
            allow_sw_fallback: false,
            bit_depth: 10,
            color_range: "tv".to_owned(),
            color_primaries: "bt2020".to_owned(),
            color_transfer: "smpte2084".to_owned(),
            color_matrix: "bt2020nc".to_owned(),
            hdr: HdrMetadataSpec {
                has_mastering_display: true,
                display_primaries_xy: [0.708, 0.292, 0.170, 0.797, 0.131, 0.046],
                white_point_xy: [0.3127, 0.3290],
                max_luminance: 1000.0,
                min_luminance: 0.0001,
                max_cll: 1000,
                max_fall: 400,
            },
            audio_codec: AudioEncodeCodec::Aac,
            ..EncodeJobSpec::default()
        };
        let sum_hdr = run_encode_48_frames(&fixture, &spec_hdr);
        assert!(sum_hdr.used_hardware);
        let p_hdr = probe_media(&sum_hdr.output_path).expect("probe HEVC HDR10 MP4");
        assert_eq!(p_hdr.codec, "hevc");
        assert_eq!(p_hdr.profile_fourcc, "hvc1");
        assert_eq!(p_hdr.bit_depth, 10);
        assert_eq!(p_hdr.duration_frames, 48);
        assert_eq!(p_hdr.color_primaries, "bt2020");
        assert_eq!(p_hdr.color_transfer, "smpte2084");
        assert_eq!(p_hdr.color_matrix, "bt2020nc");
        assert!(p_hdr.has_mastering_display, "expected HDR10 mastering display metadata");
        assert!((p_hdr.hdr_max_luminance - 1000.0).abs() < 1.0);
        assert_eq!(p_hdr.hdr_max_cll, 1000);
        assert_eq!(p_hdr.hdr_max_fall, 400);
        println!("MP4 HEVC HDR10 ({}): probed ok", sum_hdr.video_encoder);
    }

    {
        // AV1 auto hardware + explicit SVT-AV1 software twin.
        let av1_hw = out_dir.join("av1_auto.mp4");
        let sum_av1 = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: av1_hw.to_string_lossy().into_owned(),
                container: ContainerFormat::Mp4,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::Av1,
                hw_preference: EncoderHwPreference::AutoHardwareFirst,
                allow_sw_fallback: true,
                bit_depth: 8,
                audio_codec: AudioEncodeCodec::Aac,
                ..EncodeJobSpec::default()
            },
        );
        let p_av1 = probe_media(&sum_av1.output_path).expect("probe AV1 MP4");
        assert_eq!(p_av1.codec, "av1");
        assert_eq!(p_av1.duration_frames, 48);
        assert_eq!(p_av1.color_primaries, "bt709");

        let av1_svt = out_dir.join("av1_svt.mp4");
        let sum_svt = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: av1_svt.to_string_lossy().into_owned(),
                container: ContainerFormat::Mp4,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::Av1,
                hw_preference: EncoderHwPreference::SoftwareOnly,
                bit_depth: 8,
                audio_codec: AudioEncodeCodec::Aac,
                ..EncodeJobSpec::default()
            },
        );
        assert_eq!(sum_svt.video_encoder, "libsvtav1");
        assert!(!sum_svt.used_hardware);
        let p_svt = probe_media(&sum_svt.output_path).expect("probe SVT-AV1 MP4");
        assert_eq!(p_svt.codec, "av1");
        assert_eq!(p_svt.duration_frames, 48);
        println!("MP4 AV1 ({} & {}): probed ok", sum_av1.video_encoder, sum_svt.video_encoder);
    }

    // 4. MKV containers: FFV1 lossless + FLAC, and H.264 + Opus.
    {
        let mkv_ffv1 = out_dir.join("archival_ffv1.mkv");
        let sum_ffv1 = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: mkv_ffv1.to_string_lossy().into_owned(),
                container: ContainerFormat::Mkv,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::Ffv1,
                bit_depth: 10,
                audio_codec: AudioEncodeCodec::Flac,
                ..EncodeJobSpec::default()
            },
        );
        assert_eq!(sum_ffv1.video_encoder, "ffv1");
        assert_eq!(sum_ffv1.audio_encoder, "flac");
        let p_mkv = probe_media(&sum_ffv1.output_path).expect("probe MKV FFV1+FLAC");
        assert_eq!(p_mkv.codec, "ffv1");
        assert_eq!(p_mkv.bit_depth, 10);
        assert_eq!(p_mkv.audio_channels, 2);
        assert_eq!(p_mkv.audio_sample_rate, 48_000);

        let mkv_opus = out_dir.join("h264_opus.mkv");
        let sum_opus = run_encode_48_frames(
            &fixture,
            &EncodeJobSpec {
                output_path: mkv_opus.to_string_lossy().into_owned(),
                container: ContainerFormat::Mkv,
                width: 640,
                height: 360,
                fps_num: 24,
                fps_den: 1,
                video_codec: VideoEncodeCodec::H264,
                bit_depth: 8,
                audio_codec: AudioEncodeCodec::Opus,
                ..EncodeJobSpec::default()
            },
        );
        assert_eq!(sum_opus.audio_encoder, "libopus");
        let p_opus = probe_media(&sum_opus.output_path).expect("probe MKV H264+Opus");
        assert_eq!(p_opus.codec, "h264");
        assert_eq!(p_opus.audio_channels, 2);
        assert_eq!(p_opus.audio_sample_rate, 48_000);
        println!("MKV FFV1+FLAC & H.264+Opus: probed ok");
    }

    // 5. Explicit error paths (never silent codec downgrade/fallback).
    {
        let err_hevc_sw = MediaWriter::open(&EncodeJobSpec {
            output_path: out_dir
                .join("should_not_exist_sw_hevc.mp4")
                .to_string_lossy()
                .into_owned(),
            container: ContainerFormat::Mp4,
            video_codec: VideoEncodeCodec::Hevc,
            hw_preference: EncoderHwPreference::SoftwareOnly,
            ..EncodeJobSpec::default()
        })
        .expect_err("HEVC must refuse software fallback");
        assert!(matches!(err_hevc_sw, FfiError::Native { status: Status::Unsupported, .. }));

        let missing_path = out_dir.join("should_not_exist_missing_hw.mp4");
        let err_missing_hw = MediaWriter::open(&EncodeJobSpec {
            output_path: missing_path.to_string_lossy().into_owned(),
            container: ContainerFormat::Mp4,
            video_codec: VideoEncodeCodec::Hevc,
            forced_encoder_name: "nonexistent_hevc_hw".to_owned(),
            ..EncodeJobSpec::default()
        })
        .expect_err("missing HW encoder must fail explicitly");
        assert!(matches!(err_missing_hw, FfiError::Native { status: Status::Unsupported, .. }));
        assert!(!missing_path.exists());
        assert!(!PathBuf::from(format!("{}.part", missing_path.display())).exists());

        let err_mp4_pcm = MediaWriter::open(&EncodeJobSpec {
            output_path: out_dir.join("invalid_mp4_pcm.mp4").to_string_lossy().into_owned(),
            container: ContainerFormat::Mp4,
            video_codec: VideoEncodeCodec::H264,
            audio_codec: AudioEncodeCodec::Pcm24,
            ..EncodeJobSpec::default()
        })
        .expect_err("MP4 must reject PCM audio");
        assert!(matches!(err_mp4_pcm, FfiError::Native { status: Status::InvalidArgument, .. }));
    }

    let _ = fs::remove_dir_all(&out_dir);
}
