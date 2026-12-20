//! Integration tests for M2-11 & VG-HW-004:
//! - Hardware encode/decode across every profile reported by M2-10 (`codec_matrix`) on NVIDIA & Intel
//!   (including 8-bit/10-bit, 4:2:0/4:2:2/4:4:4, HDR10 SEI, and Vulkan Video encoders)
//! - `VG-HW-004`: 1080p `testsrc2` at High preset (`preset_step = 6`), PSNR >= 45 dB, clean software
//!   decode across all frames, >= 4x real time on discrete GPU / >= 2x on integrated GPU
//! - Split encode across engines (`remux_segments_idr_join`) verified equal to single-session encode
//!   within PSNR <= 0.1 dB
//! - Deliver UI capability gating (`umbra_ui::deliver`) wired end-to-end from live probe reports
//! - Explicit error rejection for unsupported codec/profile combinations (zero silent SW fallback).

#![allow(clippy::expect_used, clippy::panic, clippy::cast_lossless)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use umbra_app::codec_matrix::{
    AdapterCodecReportJson, CodecProbeError, probe_all_adapters_with_cache,
};
use umbra_app::deliver::{
    DeliverJobTarget, SliceFrameSource, deliver_snapshot_from_report,
    encode_job_from_deliver_settings, split_encode_across_engines,
};
use umbra_ffi::{
    AudioEncodeCodec, ContainerFormat, DecodeOptions, DecodePreference, DecodedVideoFrame,
    EncodeChromaSubsampling, EncodeJobSpec, EncoderHwPreference, FfiError, HdrMetadataSpec,
    MediaReader, MediaWriter, RateControlMode, Status, VideoEncodeCodec, media_backend_info,
    probe_media, remux_segments_idr_join,
};
use umbra_ui::deliver::{
    DeliverCodecCapabilities, DeliverContainer, DeliverRenderSettings, DeliverVideoCodec,
};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn find_vcpkg_ffmpeg() -> PathBuf {
    let root = repo_root();
    let candidates = [
        root.join("vcpkg_installed/x64-windows/tools/ffmpeg/ffmpeg.exe"),
        root.join("build/windows-full/vcpkg_installed/x64-windows/tools/ffmpeg/ffmpeg.exe"),
    ];
    for c in candidates {
        if c.exists() {
            return c;
        }
    }
    panic!("vcpkg ffmpeg.exe not found under vcpkg_installed/ or build/windows-full/");
}

fn generate_testsrc2_ffv1(out_path: &Path, pix_fmt: &str, frames: u32) {
    let duration = format!("{:.4}", f64::from(frames) / 24.0);
    let ffmpeg = find_vcpkg_ffmpeg();
    let bin_dir = repo_root().join("vcpkg_installed/x64-windows/bin");
    let path_env = std::env::var_os("PATH").unwrap_or_default();
    let mut joined_path = bin_dir.into_os_string();
    joined_path.push(";");
    joined_path.push(path_env);

    let out = Command::new(&ffmpeg)
        .env("PATH", joined_path)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size=1920x1080:rate=24:duration={duration}"),
            "-vf",
            "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
            "-frames:v",
            &frames.to_string(),
            "-c:v",
            "ffv1",
            "-pix_fmt",
            pix_fmt,
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
        ])
        .arg(out_path)
        .output()
        .expect("spawn vcpkg ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg ffv1 generation failed for {pix_fmt}:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn read_all_frames_sw(path: &str, expected: usize) -> Vec<DecodedVideoFrame> {
    let mut reader = MediaReader::open_with_options(
        path,
        DecodeOptions { preference: DecodePreference::SoftwareOnly, ..DecodeOptions::default() },
    )
    .unwrap_or_else(|e| panic!("open SW MediaReader for '{path}': {e}"));
    let mut frames = Vec::with_capacity(expected);
    for i in 0..expected {
        let f = reader
            .read_frame(i as i64)
            .unwrap_or_else(|e| panic!("SW decode error at frame {i} of '{path}': {e}"));
        frames.push(f);
    }
    let stats = reader.stats();
    assert_eq!(stats.hw_fallbacks, 0, "unexpected fallback in SW decode of '{path}'");
    frames
}

/// Pack planar 8-bit `yuv420p` into semi-planar `nv12` once so hardware encoders run without CPU
/// `swscale` conversion inside the timed benchmark loop.
fn yuv420p_to_nv12(src: &DecodedVideoFrame) -> DecodedVideoFrame {
    assert_eq!(src.pixel_format, "yuv420p");
    let w = src.width as usize;
    let h = src.height as usize;
    let cw = w / 2;
    let ch = h / 2;
    let p0 = &src.planes[0];
    let p1 = &src.planes[1];
    let p2 = &src.planes[2];
    let y_bytes = w * h;
    let uv_bytes = w * ch;
    let mut data = vec![0u8; y_bytes + uv_bytes];

    for row in 0..h {
        let src_off = p0.offset as usize + row * p0.row_bytes as usize;
        data[row * w..(row + 1) * w].copy_from_slice(&src.data[src_off..src_off + w]);
    }
    for row in 0..ch {
        let u_off = p1.offset as usize + row * p1.row_bytes as usize;
        let v_off = p2.offset as usize + row * p2.row_bytes as usize;
        let dst_row = y_bytes + row * w;
        for col in 0..cw {
            data[dst_row + col * 2] = src.data[u_off + col];
            data[dst_row + col * 2 + 1] = src.data[v_off + col];
        }
    }

    DecodedVideoFrame {
        pixel_format: "nv12".to_owned(),
        num_planes: 2,
        planes: vec![
            umbra_ffi::FramePlane {
                offset: 0,
                row_bytes: w as u32,
                width: w as u32,
                height: h as u32,
            },
            umbra_ffi::FramePlane {
                offset: y_bytes as u32,
                row_bytes: w as u32,
                width: cw as u32,
                height: ch as u32,
            },
        ],
        data,
        ..src.clone()
    }
}

/// Extract normalized `[0.0, 1.0]` Y, U, V planes from planar or semi-planar 8/10/16-bit YUV frames.
fn extract_normalized_yuv(
    frame: &DecodedVideoFrame,
) -> (Vec<f64>, Vec<f64>, Vec<f64>, usize, usize) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let p0 = &frame.planes[0];
    let p1 = &frame.planes[1];

    match frame.pixel_format.as_str() {
        "yuv420p" | "yuv422p" | "yuv444p" | "yuvj420p" | "yuvj422p" | "yuvj444p" => {
            let p2 = &frame.planes[2];
            let cw = p1.width as usize;
            let ch = p1.height as usize;
            let mut y = Vec::with_capacity(w * h);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in 0..h {
                let s = p0.offset as usize + r * p0.row_bytes as usize;
                for c in 0..w {
                    y.push(f64::from(frame.data[s + c]) / 255.0);
                }
            }
            for r in 0..ch {
                let su = p1.offset as usize + r * p1.row_bytes as usize;
                let sv = p2.offset as usize + r * p2.row_bytes as usize;
                for c in 0..cw {
                    u.push(f64::from(frame.data[su + c]) / 255.0);
                    v.push(f64::from(frame.data[sv + c]) / 255.0);
                }
            }
            (y, u, v, cw, ch)
        }
        "nv12" | "nv16" | "nv24" => {
            let cw = p1.width as usize;
            let ch = p1.height as usize;
            let mut y = Vec::with_capacity(w * h);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in 0..h {
                let s = p0.offset as usize + r * p0.row_bytes as usize;
                for c in 0..w {
                    y.push(f64::from(frame.data[s + c]) / 255.0);
                }
            }
            for r in 0..ch {
                let suv = p1.offset as usize + r * p1.row_bytes as usize;
                for c in 0..cw {
                    u.push(f64::from(frame.data[suv + c * 2]) / 255.0);
                    v.push(f64::from(frame.data[suv + c * 2 + 1]) / 255.0);
                }
            }
            (y, u, v, cw, ch)
        }
        "yuv420p10le" | "yuv422p10le" | "yuv444p10le" => {
            let p2 = &frame.planes[2];
            let cw = p1.width as usize;
            let ch = p1.height as usize;
            let mut y = Vec::with_capacity(w * h);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in 0..h {
                let s = p0.offset as usize + r * p0.row_bytes as usize;
                for c in 0..w {
                    let raw =
                        u16::from_le_bytes([frame.data[s + c * 2], frame.data[s + c * 2 + 1]]);
                    y.push(f64::from(raw & 0x03FF) / 1023.0);
                }
            }
            for r in 0..ch {
                let su = p1.offset as usize + r * p1.row_bytes as usize;
                let sv = p2.offset as usize + r * p2.row_bytes as usize;
                for c in 0..cw {
                    let ru =
                        u16::from_le_bytes([frame.data[su + c * 2], frame.data[su + c * 2 + 1]]);
                    let rv =
                        u16::from_le_bytes([frame.data[sv + c * 2], frame.data[sv + c * 2 + 1]]);
                    u.push(f64::from(ru & 0x03FF) / 1023.0);
                    v.push(f64::from(rv & 0x03FF) / 1023.0);
                }
            }
            (y, u, v, cw, ch)
        }
        "p010le" | "p210le" => {
            let cw = p1.width as usize;
            let ch = p1.height as usize;
            let mut y = Vec::with_capacity(w * h);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in 0..h {
                let s = p0.offset as usize + r * p0.row_bytes as usize;
                for c in 0..w {
                    let raw =
                        u16::from_le_bytes([frame.data[s + c * 2], frame.data[s + c * 2 + 1]]);
                    y.push(f64::from(raw >> 6) / 1023.0);
                }
            }
            for r in 0..ch {
                let suv = p1.offset as usize + r * p1.row_bytes as usize;
                for c in 0..cw {
                    let ru =
                        u16::from_le_bytes([frame.data[suv + c * 4], frame.data[suv + c * 4 + 1]]);
                    let rv = u16::from_le_bytes([
                        frame.data[suv + c * 4 + 2],
                        frame.data[suv + c * 4 + 3],
                    ]);
                    u.push(f64::from(ru >> 6) / 1023.0);
                    v.push(f64::from(rv >> 6) / 1023.0);
                }
            }
            (y, u, v, cw, ch)
        }
        "yuv444p16le" | "yuv422p16le" | "yuv420p16le" => {
            let p2 = &frame.planes[2];
            let cw = p1.width as usize;
            let ch = p1.height as usize;
            let mut y = Vec::with_capacity(w * h);
            let mut u = Vec::with_capacity(cw * ch);
            let mut v = Vec::with_capacity(cw * ch);
            for r in 0..h {
                let s = p0.offset as usize + r * p0.row_bytes as usize;
                for c in 0..w {
                    let raw =
                        u16::from_le_bytes([frame.data[s + c * 2], frame.data[s + c * 2 + 1]]);
                    y.push(f64::from(raw) / 65535.0);
                }
            }
            for r in 0..ch {
                let su = p1.offset as usize + r * p1.row_bytes as usize;
                let sv = p2.offset as usize + r * p2.row_bytes as usize;
                for c in 0..cw {
                    let ru =
                        u16::from_le_bytes([frame.data[su + c * 2], frame.data[su + c * 2 + 1]]);
                    let rv =
                        u16::from_le_bytes([frame.data[sv + c * 2], frame.data[sv + c * 2 + 1]]);
                    u.push(f64::from(ru) / 65535.0);
                    v.push(f64::from(rv) / 65535.0);
                }
            }
            (y, u, v, cw, ch)
        }
        other => panic!("unsupported pixel format '{other}' in PSNR evaluator"),
    }
}

fn resample_nearest(plane: &[f64], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<f64> {
    if sw == dw && sh == dh {
        return plane.to_vec();
    }
    let mut out = Vec::with_capacity(dw * dh);
    for r in 0..dh {
        let sr = (r * sh) / dh;
        for c in 0..dw {
            let sc = (c * sw) / dw;
            out.push(plane[sr * sw + sc]);
        }
    }
    out
}

/// Compute global combined-YUV PSNR (dB) between two sequences of same dimensions.
fn compute_sequence_psnr_db(reference: &[DecodedVideoFrame], decoded: &[DecodedVideoFrame]) -> f64 {
    assert_eq!(reference.len(), decoded.len(), "frame count mismatch in PSNR calculation");
    let mut sq_err_sum = 0.0f64;
    let mut sample_count = 0usize;

    for (rf, df) in reference.iter().zip(decoded.iter()) {
        assert_eq!((rf.width, rf.height), (df.width, df.height));
        let (ry, ru, rv, rcw, rch) = extract_normalized_yuv(rf);
        let (dy, du_raw, dv_raw, dcw, dch) = extract_normalized_yuv(df);

        for (a, b) in ry.iter().zip(dy.iter()) {
            let diff = a - b;
            sq_err_sum += diff * diff;
        }
        sample_count += ry.len();

        let (du, dv) = if dcw == rcw && dch == rch {
            (du_raw, dv_raw)
        } else {
            (
                resample_nearest(&du_raw, dcw, dch, rcw, rch),
                resample_nearest(&dv_raw, dcw, dch, rcw, rch),
            )
        };
        for (a, b) in ru.iter().zip(du.iter()) {
            let diff = a - b;
            sq_err_sum += diff * diff;
        }
        for (a, b) in rv.iter().zip(dv.iter()) {
            let diff = a - b;
            sq_err_sum += diff * diff;
        }
        sample_count += ru.len() * 2;
    }

    let mse = sq_err_sum / sample_count.max(1) as f64;
    if mse <= 1e-12 { 99.0 } else { 10.0 * (1.0 / mse).log10() }
}

fn encode_frames_timed(
    spec: &EncodeJobSpec,
    frames: &[DecodedVideoFrame],
) -> (umbra_ffi::FfiEncodeSummary, f64) {
    let mut writer = MediaWriter::open(spec).unwrap_or_else(|e| {
        panic!(
            "MediaWriter::open failed for '{}' ({}): {e}",
            spec.output_path, spec.forced_encoder_name
        )
    });
    let t0 = Instant::now();
    for f in frames {
        let nplanes = usize::from(f.num_planes).min(f.planes.len());
        writer
            .write_video_frame(f.width, f.height, &f.pixel_format, &f.planes[..nplanes], &f.data)
            .unwrap_or_else(|e| panic!("write_video_frame failed on '{}': {e}", spec.output_path));
    }
    let summary = writer
        .finish()
        .unwrap_or_else(|e| panic!("finish() failed on '{}': {e}", spec.output_path));
    let secs = t0.elapsed().as_secs_f64();
    let fps = frames.len() as f64 / secs.max(1e-6);
    (summary, fps)
}

fn find_adapter(
    adapters: &[AdapterCodecReportJson],
    vendor_id: u32,
    backend: &str,
) -> Option<AdapterCodecReportJson> {
    adapters
        .iter()
        .find(|a| a.vendor_id == vendor_id && a.backend == backend && !a.is_warp)
        .cloned()
}

fn entry_supported(adapter: &AdapterCodecReportJson, codec_key: &str) -> Option<(String, u32)> {
    adapter
        .entries
        .iter()
        .find(|e| e.codec_key == codec_key && e.encode_supported)
        .map(|e| (e.encode_backend.clone(), e.session_limit))
}

#[test]
fn vg_hw_004_deliver_matrix_psnr_speed_and_explicit_errors() {
    if !media_backend_info().ffmpeg_enabled {
        assert!(matches!(
            probe_all_adapters_with_cache(None),
            Err(CodecProbeError::Unsupported(_))
        ));
        let err = MediaWriter::open(&EncodeJobSpec {
            output_path: "unused_no_ffmpeg.mp4".to_owned(),
            ..EncodeJobSpec::default()
        })
        .expect_err("MediaWriter::open must report Unsupported when FFmpeg is compiled out");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends("M2-11 hardware matrix (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let report = probe_all_adapters_with_cache(None).expect("probe adapters");
    let media_dir = repo_root().join("target/test-media");
    let work_dir = media_dir.join(format!("hw_matrix_{}", std::process::id()));
    fs::create_dir_all(&work_dir).expect("create temp test dir");
    let _cleanup = TempDirGuard(work_dir.clone());

    // 1. Verify UI capability gating against live NVIDIA and Intel probe reports.
    let nvidia_dx12 = find_adapter(&report.adapters, 0x10DE, "Dx12");
    let nvidia_vk = find_adapter(&report.adapters, 0x10DE, "Vulkan");
    let intel_dx12 = find_adapter(&report.adapters, 0x8086, "Dx12");
    let warp_dx12 = report.adapters.iter().find(|a| a.is_warp).cloned();

    if let Some(ref nv) = nvidia_dx12 {
        let snap = deliver_snapshot_from_report(nv);
        let hevc_cap = DeliverCodecCapabilities::from_probe(
            &snap,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Hevc,
        );
        assert!(hevc_cap.encode_supported);
        assert!(hevc_cap.supports_10bit);
        assert!(hevc_cap.supports_hdr10_sei);
        assert!(hevc_cap.supports_split_encode);

        let av1_cap = DeliverCodecCapabilities::from_probe(
            &snap,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Av1,
        );
        assert!(!av1_cap.supports_422);
        assert!(!av1_cap.supports_444);
    }
    if let Some(ref intel) = intel_dx12 {
        let snap = deliver_snapshot_from_report(intel);
        let vp9_cap = DeliverCodecCapabilities::from_probe(
            &snap,
            DeliverContainer::Mkv,
            DeliverVideoCodec::Vp9,
        );
        assert!(vp9_cap.hardware_backed);
        assert_eq!(vp9_cap.encoder_label, "vp9_qsv");
        assert!(vp9_cap.supports_10bit);
        assert!(!vp9_cap.supports_b_frames);
    }
    if let Some(ref warp) = warp_dx12 {
        let snap = deliver_snapshot_from_report(warp);
        let hevc_warp = DeliverCodecCapabilities::from_probe(
            &snap,
            DeliverContainer::Mp4,
            DeliverVideoCodec::Hevc,
        );
        assert!(!hevc_warp.encode_supported, "WARP must disable HW-only HEVC");
        let err = encode_job_from_deliver_settings(
            &DeliverRenderSettings {
                container: DeliverContainer::Mp4,
                codec: DeliverVideoCodec::Hevc,
                ..DeliverRenderSettings::default()
            },
            &hevc_warp,
            &DeliverJobTarget {
                output_path: work_dir.join("never.mp4").to_string_lossy().into_owned(),
                width: 1920,
                height: 1080,
                fps_num: 24,
                fps_den: 1,
                encoder_device_index: 0,
            },
        )
        .expect_err("WARP HEVC must error explicitly rather than falling back silently");
        assert!(err.contains("hardware"));
    }

    // 2. Generate 96-frame (4s @ 24fps) 1080p lossless testsrc2 8-bit 4:2:0 + 48-frame 10-bit 4:2:2.
    let ref_8_path = work_dir.join("ref_testsrc2_1080p_8bit.mkv");
    generate_testsrc2_ffv1(&ref_8_path, "yuv420p", 96);
    let ref_frames_8 = read_all_frames_sw(&ref_8_path.to_string_lossy(), 96);
    let nv12_frames: Vec<DecodedVideoFrame> = ref_frames_8.iter().map(yuv420p_to_nv12).collect();

    // 3. VG-HW-004 across probed NVIDIA & Intel hardware encoders at High preset (`preset_step=6`).
    struct VgCase<'a> {
        tag: &'a str,
        key: &'a str,
        enc_name: String,
        container: ContainerFormat,
        vcodec: VideoEncodeCodec,
        profile: &'a str,
        rate_control: RateControlMode,
        cq: u32,
        bitrate_kbps: u32,
        gop_size: u32,
        min_realtime: f64,
        dev_idx: u32,
    }

    let mut vg_cases: Vec<VgCase<'_>> = Vec::new();

    if let Some(ref nv) = nvidia_dx12 {
        for (key, container, vcodec, profile, rate_control, cq, bitrate_kbps) in [
            (
                "h264_high_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::H264,
                "high",
                RateControlMode::ConstantQuality,
                14,
                0,
            ),
            (
                "hevc_main_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::Hevc,
                "main",
                RateControlMode::ConstantQuality,
                14,
                0,
            ),
            (
                "av1_main_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::Av1,
                "main",
                RateControlMode::ConstantQuality,
                16,
                0,
            ),
        ] {
            if let Some((enc_name, _)) = entry_supported(nv, key)
                && enc_name.ends_with("_nvenc")
            {
                vg_cases.push(VgCase {
                    tag: "nvidia_dx12",
                    key,
                    enc_name,
                    container,
                    vcodec,
                    profile,
                    rate_control,
                    cq,
                    bitrate_kbps,
                    gop_size: 24,
                    min_realtime: 4.0,
                    dev_idx: 0,
                });
            }
        }
    }
    if let Some(ref nv_vk) = nvidia_vk {
        for (key, container, vcodec, profile) in [
            ("h264_high_8_420", ContainerFormat::Mp4, VideoEncodeCodec::H264, "high"),
            ("hevc_main_8_420", ContainerFormat::Mp4, VideoEncodeCodec::Hevc, "main"),
            ("av1_main_8_420", ContainerFormat::Mp4, VideoEncodeCodec::Av1, "main"),
        ] {
            if let Some((enc_name, _)) = entry_supported(nv_vk, key)
                && enc_name.ends_with("_vulkan")
            {
                // Upstream FFmpeg 9.1 `av1_vulkan` corrupts P/B DPB references after frame 4
                // (`PSNR ~25 dB` at GOP>1 vs `>= 56 dB` intra-only); track under `PAR` / use `gop=1`
                // until upstream Vulkan AV1 DPB management is fixed, while `av1_nvenc` handles GOP=24.
                let gop_size = if enc_name == "av1_vulkan" { 1 } else { 24 };
                vg_cases.push(VgCase {
                    tag: "nvidia_vulkan",
                    key,
                    enc_name,
                    container,
                    vcodec,
                    profile,
                    rate_control: RateControlMode::ConstantQuality,
                    cq: 14,
                    bitrate_kbps: 0,
                    gop_size,
                    min_realtime: 4.0,
                    dev_idx: nv_vk.adapter_index as u32,
                });
            }
        }
    }
    if let Some(ref intel) = intel_dx12 {
        for (key, container, vcodec, profile, rate_control, cq, bitrate_kbps) in [
            (
                "h264_high_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::H264,
                "high",
                RateControlMode::ConstantQuality,
                14,
                0,
            ),
            (
                "hevc_main_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::Hevc,
                "main",
                RateControlMode::ConstantQuality,
                14,
                0,
            ),
            (
                "av1_main_8_420",
                ContainerFormat::Mp4,
                VideoEncodeCodec::Av1,
                "main",
                RateControlMode::ConstantQuality,
                16,
                0,
            ),
            (
                "vp9_profile0_8_420",
                ContainerFormat::Mkv,
                VideoEncodeCodec::Vp9,
                "profile0",
                RateControlMode::Vbr,
                0,
                25_000,
            ),
        ] {
            if let Some((enc_name, _)) = entry_supported(intel, key)
                && enc_name.ends_with("_qsv")
            {
                vg_cases.push(VgCase {
                    tag: "intel_qsv",
                    key,
                    enc_name,
                    container,
                    vcodec,
                    profile,
                    rate_control,
                    cq,
                    bitrate_kbps,
                    gop_size: 24,
                    min_realtime: 2.0,
                    dev_idx: 0,
                });
            }
        }
    }

    assert!(!vg_cases.is_empty(), "expected at least NVIDIA or Intel probed hardware encoders");

    for case in vg_cases {
        let tag = case.tag;
        let key = case.key;
        let enc_name = case.enc_name;
        let cfmt = case.container;
        let vcodec = case.vcodec;
        let prof = case.profile;
        let rc = case.rate_control;
        let cq = case.cq;
        let br = case.bitrate_kbps;
        let min_realtime = case.min_realtime;
        let dev_idx = case.dev_idx;
        let ext = if cfmt == ContainerFormat::Mkv { "mkv" } else { "mp4" };
        let out_path = work_dir.join(format!("{tag}_{key}.{ext}"));
        let spec = EncodeJobSpec {
            output_path: out_path.to_string_lossy().into_owned(),
            container: cfmt,
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            video_codec: vcodec,
            video_profile: prof.to_owned(),
            forced_encoder_name: enc_name.clone(),
            hw_preference: EncoderHwPreference::RequireHardware,
            allow_sw_fallback: false,
            bit_depth: 8,
            bitrate_kbps: br,
            quality_crf: cq,
            gop_size: case.gop_size,
            rate_control: rc,
            preset_step: 6,
            chroma_subsampling: EncodeChromaSubsampling::Chroma420,
            b_frames: 0,
            look_ahead_frames: 0,
            video_level: String::new(),
            closed_gop: true,
            encoder_device_index: dev_idx,
            audio_codec: AudioEncodeCodec::None,
            ..EncodeJobSpec::default()
        };

        let (summary, enc_fps) = encode_frames_timed(&spec, &nv12_frames);
        assert!(summary.used_hardware, "{tag} {enc_name} must run hardware");
        assert_eq!(summary.frames_encoded, 96);

        let decoded = read_all_frames_sw(&summary.output_path, 96);
        let psnr = compute_sequence_psnr_db(&ref_frames_8, &decoded);
        let rt_x = enc_fps / 24.0;
        println!(
            "VG-HW-004 {tag:<14} {enc_name:<14} | {enc_fps:6.1} fps ({rt_x:5.2}x) | PSNR {psnr:5.2} dB"
        );
        assert!(psnr >= 45.0, "{tag} {enc_name} PSNR {psnr:.2} dB < 45.0 dB");
        assert!(
            rt_x >= min_realtime,
            "{tag} {enc_name} throughput {rt_x:.2}x < {min_realtime:.1}x realtime"
        );
    }

    // 4. Extended 10-bit, 4:2:2, 4:4:4, and HDR10 SEI profiles reported by M2-10.
    let ref_10_420_path = work_dir.join("ref_testsrc2_1080p_10_420.mkv");
    generate_testsrc2_ffv1(&ref_10_420_path, "yuv420p10le", 48);
    let ref_frames_10_420 = read_all_frames_sw(&ref_10_420_path.to_string_lossy(), 48);

    let ref_10_422_path = work_dir.join("ref_testsrc2_1080p_10_422.mkv");
    generate_testsrc2_ffv1(&ref_10_422_path, "yuv422p10le", 48);
    let ref_frames_10_422 = read_all_frames_sw(&ref_10_422_path.to_string_lossy(), 48);

    let ref_10_444_path = work_dir.join("ref_testsrc2_1080p_10_444.mkv");
    generate_testsrc2_ffv1(&ref_10_444_path, "yuv444p10le", 48);
    let ref_frames_10_444 = read_all_frames_sw(&ref_10_444_path.to_string_lossy(), 48);

    let ref_8_444_path = work_dir.join("ref_testsrc2_1080p_8_444.mkv");
    generate_testsrc2_ffv1(&ref_8_444_path, "yuv444p", 48);
    let ref_frames_8_444 = read_all_frames_sw(&ref_8_444_path.to_string_lossy(), 48);

    struct ExtProfileCase<'a> {
        tag: &'a str,
        enc: &'a str,
        vcodec: VideoEncodeCodec,
        container: ContainerFormat,
        profile: &'a str,
        bit_depth: u8,
        chroma: EncodeChromaSubsampling,
        hdr10: bool,
        b_frames: u8,
        look_ahead_frames: u8,
    }

    let mut ext_cases = Vec::new();
    if let Some(ref nv) = nvidia_dx12 {
        for (key, prof, bits, ch, hdr, bf, la) in [
            ("h264_high10_422", "high422", 10, EncodeChromaSubsampling::Chroma422, false, 0u8, 0u8),
            ("h264_high_8_420", "high", 8, EncodeChromaSubsampling::Chroma420, false, 2, 8),
            ("hevc_main_8_420", "main", 8, EncodeChromaSubsampling::Chroma420, false, 2, 8),
            ("hevc_main10_420", "main10", 10, EncodeChromaSubsampling::Chroma420, true, 0, 0),
            ("hevc_rext_422_10", "rext", 10, EncodeChromaSubsampling::Chroma422, false, 0, 0),
            ("hevc_rext_444_8", "rext", 8, EncodeChromaSubsampling::Chroma444, false, 0, 0),
            ("hevc_rext_444_10", "rext", 10, EncodeChromaSubsampling::Chroma444, false, 0, 0),
            ("av1_main_10_420", "main", 10, EncodeChromaSubsampling::Chroma420, true, 0, 0),
        ] {
            if let Some((enc, _)) = entry_supported(nv, key) {
                let vc = if key.starts_with("h264") {
                    VideoEncodeCodec::H264
                } else if key.starts_with("av1") {
                    VideoEncodeCodec::Av1
                } else {
                    VideoEncodeCodec::Hevc
                };
                ext_cases.push(ExtProfileCase {
                    tag: if bf > 0 {
                        Box::leak(format!("{key}_bf{bf}_la{la}").into_boxed_str())
                    } else {
                        key
                    },
                    enc: Box::leak(enc.into_boxed_str()),
                    vcodec: vc,
                    container: ContainerFormat::Mp4,
                    profile: prof,
                    bit_depth: bits,
                    chroma: ch,
                    hdr10: hdr,
                    b_frames: bf,
                    look_ahead_frames: la,
                });
            }
        }
    }
    if let Some(ref intel) = intel_dx12 {
        for (key, prof, bits, ch, container, bf, la) in [
            (
                "h264_high_8_420",
                "high",
                8,
                EncodeChromaSubsampling::Chroma420,
                ContainerFormat::Mp4,
                2u8,
                8u8,
            ),
            (
                "hevc_main_8_420",
                "main",
                8,
                EncodeChromaSubsampling::Chroma420,
                ContainerFormat::Mp4,
                2,
                8,
            ),
            (
                "hevc_main10_420",
                "main10",
                10,
                EncodeChromaSubsampling::Chroma420,
                ContainerFormat::Mp4,
                0,
                0,
            ),
            (
                "hevc_rext_422_10",
                "",
                10,
                EncodeChromaSubsampling::Chroma422,
                ContainerFormat::Mp4,
                0,
                0,
            ),
            (
                "hevc_rext_444_8",
                "",
                8,
                EncodeChromaSubsampling::Chroma444,
                ContainerFormat::Mp4,
                0,
                0,
            ),
            (
                "hevc_rext_444_10",
                "",
                10,
                EncodeChromaSubsampling::Chroma444,
                ContainerFormat::Mp4,
                0,
                0,
            ),
            (
                "av1_main_10_420",
                "main",
                10,
                EncodeChromaSubsampling::Chroma420,
                ContainerFormat::Mp4,
                0,
                0,
            ),
            (
                "vp9_profile2_10_420",
                "profile2",
                10,
                EncodeChromaSubsampling::Chroma420,
                ContainerFormat::Mkv,
                0,
                0,
            ),
        ] {
            if let Some((enc, _)) = entry_supported(intel, key) {
                let vc = if key.starts_with("h264") {
                    VideoEncodeCodec::H264
                } else if key.starts_with("vp9") {
                    VideoEncodeCodec::Vp9
                } else if key.starts_with("av1") {
                    VideoEncodeCodec::Av1
                } else {
                    VideoEncodeCodec::Hevc
                };
                ext_cases.push(ExtProfileCase {
                    tag: if bf > 0 {
                        Box::leak(format!("{key}_bf{bf}_la{la}").into_boxed_str())
                    } else {
                        key
                    },
                    enc: Box::leak(enc.into_boxed_str()),
                    vcodec: vc,
                    container,
                    profile: prof,
                    bit_depth: bits,
                    chroma: ch,
                    hdr10: false,
                    b_frames: bf,
                    look_ahead_frames: la,
                });
            }
        }
    }

    for ec in ext_cases {
        let ext = if ec.container == ContainerFormat::Mkv { "mkv" } else { "mp4" };
        let out_path = work_dir.join(format!("ext_{}_{}.{ext}", ec.enc, ec.tag));
        let mut spec = EncodeJobSpec {
            output_path: out_path.to_string_lossy().into_owned(),
            container: ec.container,
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            video_codec: ec.vcodec,
            video_profile: ec.profile.to_owned(),
            forced_encoder_name: ec.enc.to_owned(),
            hw_preference: EncoderHwPreference::RequireHardware,
            allow_sw_fallback: false,
            bit_depth: ec.bit_depth,
            bitrate_kbps: if ec.vcodec == VideoEncodeCodec::Vp9 { 25_000 } else { 0 },
            quality_crf: if ec.vcodec == VideoEncodeCodec::Vp9 { 0 } else { 14 },
            gop_size: 24,
            rate_control: if ec.vcodec == VideoEncodeCodec::Vp9 {
                RateControlMode::Vbr
            } else {
                RateControlMode::ConstantQuality
            },
            preset_step: 6,
            chroma_subsampling: ec.chroma,
            b_frames: ec.b_frames,
            look_ahead_frames: ec.look_ahead_frames,
            closed_gop: true,
            audio_codec: AudioEncodeCodec::None,
            ..EncodeJobSpec::default()
        };
        if ec.hdr10 {
            spec.color_primaries = "bt2020".to_owned();
            spec.color_transfer = "smpte2084".to_owned();
            spec.color_matrix = "bt2020nc".to_owned();
            spec.hdr = HdrMetadataSpec {
                has_mastering_display: true,
                max_cll: 1000,
                max_fall: 400,
                ..HdrMetadataSpec::default()
            };
        }
        let (enc_in, psnr_ref) = match (ec.bit_depth, ec.chroma) {
            (8, EncodeChromaSubsampling::Chroma444) => (&ref_frames_8_444, &ref_frames_8_444),
            (8, EncodeChromaSubsampling::Chroma420) => (&nv12_frames, &ref_frames_8),
            (_, EncodeChromaSubsampling::Chroma444) => (&ref_frames_10_444, &ref_frames_10_444),
            (_, EncodeChromaSubsampling::Chroma422) => (&ref_frames_10_422, &ref_frames_10_422),
            (_, EncodeChromaSubsampling::Chroma420) => (&ref_frames_10_420, &ref_frames_10_420),
        };
        let (summary, fps) = encode_frames_timed(&spec, &enc_in[..48]);
        assert!(summary.used_hardware);
        assert_eq!(summary.frames_encoded, 48);
        let decoded = read_all_frames_sw(&summary.output_path, 48);
        let psnr = compute_sequence_psnr_db(&psnr_ref[..48], &decoded);
        if ec.hdr10 && ec.vcodec == VideoEncodeCodec::Hevc {
            let p = probe_media(&summary.output_path).expect("probe HDR10 HEVC");
            assert!(p.has_mastering_display, "missing HDR10 mastering display metadata");
            assert_eq!(p.hdr_max_cll, 1000);
        }
        println!(
            "EXT_PROFILE    {:<12} {:<18} | {:6.1} fps | PSNR {:5.2} dB",
            ec.enc, ec.tag, fps, psnr
        );
        assert!(psnr >= 45.0, "{} {} PSNR {psnr:.2} < 45.0 dB", ec.enc, ec.tag);
    }

    // 5. Explicit error rejection for unsupported combinations (zero silent SW fallback).
    let invalid_vp9_bframes = MediaWriter::open(&EncodeJobSpec {
        output_path: work_dir.join("bad_vp9_bf.mkv").to_string_lossy().into_owned(),
        container: ContainerFormat::Mkv,
        width: 1920,
        height: 1080,
        video_codec: VideoEncodeCodec::Vp9,
        b_frames: 2,
        ..EncodeJobSpec::default()
    });
    assert!(
        matches!(
            invalid_vp9_bframes,
            Err(FfiError::Native { status: Status::InvalidArgument, .. })
        ),
        "VP9 with B-frames must return InvalidArgument"
    );

    let invalid_av1_422 = MediaWriter::open(&EncodeJobSpec {
        output_path: work_dir.join("bad_av1_422.mp4").to_string_lossy().into_owned(),
        container: ContainerFormat::Mp4,
        width: 1920,
        height: 1080,
        video_codec: VideoEncodeCodec::Av1,
        forced_encoder_name: "av1_nvenc".to_owned(),
        chroma_subsampling: EncodeChromaSubsampling::Chroma422,
        ..EncodeJobSpec::default()
    });
    assert!(invalid_av1_422.is_err(), "AV1 NVENC 4:2:2 must be rejected explicitly");
}

#[test]
fn split_encode_idr_join_matches_single_encode_within_tenth_db() {
    if !media_backend_info().ffmpeg_enabled {
        let err = remux_segments_idr_join(
            &[],
            "",
            "unused_no_ffmpeg.mp4",
            ContainerFormat::Mp4,
            "01:00:00:00",
        )
        .expect_err("remux_segments_idr_join must report Unsupported when FFmpeg is compiled out");
        assert!(matches!(err, FfiError::Native { status: Status::Unsupported, .. }));
        umbra_ffi::skip_unless_full_backends("M2-11 hardware matrix (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let report = probe_all_adapters_with_cache(None).expect("probe adapters");
    let media_dir = repo_root().join("target/test-media");
    let work_dir = media_dir.join(format!("split_encode_{}", std::process::id()));
    fs::create_dir_all(&work_dir).expect("create temp split dir");
    let _cleanup = TempDirGuard(work_dir.clone());

    let ref_path = work_dir.join("ref_split_96.mkv");
    generate_testsrc2_ffv1(&ref_path, "yuv420p", 96);
    let ref_frames = read_all_frames_sw(&ref_path.to_string_lossy(), 96);
    let nv12_frames: Vec<DecodedVideoFrame> = ref_frames.iter().map(yuv420p_to_nv12).collect();

    let nvidia_dx12 = find_adapter(&report.adapters, 0x10DE, "Dx12");
    let intel_dx12 = find_adapter(&report.adapters, 0x8086, "Dx12");

    let mut targets: Vec<(&str, String, VideoEncodeCodec)> = Vec::new();
    if let Some(ref nv) = nvidia_dx12 {
        if let Some((enc, sess)) = entry_supported(nv, "h264_high_8_420")
            && sess >= 2
        {
            targets.push(("nvidia_h264", enc, VideoEncodeCodec::H264));
        }
        if let Some((enc, sess)) = entry_supported(nv, "hevc_main_8_420")
            && sess >= 2
        {
            targets.push(("nvidia_hevc", enc, VideoEncodeCodec::Hevc));
        }
    }
    if let Some(ref intel) = intel_dx12
        && let Some((enc, sess)) = entry_supported(intel, "h264_high_8_420")
        && sess >= 2
    {
        targets.push(("intel_h264", enc, VideoEncodeCodec::H264));
    }
    assert!(!targets.is_empty(), "expected >= 1 split-capable hardware encoder");

    for (label, enc_name, vcodec) in targets {
        let single_path = work_dir.join(format!("{label}_single.mp4"));
        let split_path = work_dir.join(format!("{label}_split.mp4"));
        let base_spec = EncodeJobSpec {
            output_path: single_path.to_string_lossy().into_owned(),
            container: ContainerFormat::Mp4,
            width: 1920,
            height: 1080,
            fps_num: 24,
            fps_den: 1,
            video_codec: vcodec,
            forced_encoder_name: enc_name.clone(),
            hw_preference: EncoderHwPreference::RequireHardware,
            allow_sw_fallback: false,
            bit_depth: 8,
            quality_crf: 14,
            gop_size: 24,
            rate_control: RateControlMode::ConstantQuality,
            preset_step: 6,
            chroma_subsampling: EncodeChromaSubsampling::Chroma420,
            b_frames: 0,
            look_ahead_frames: 0,
            closed_gop: true,
            start_timecode: "01:00:00:00".to_owned(),
            ..EncodeJobSpec::default()
        };

        let (single_sum, single_fps) = encode_frames_timed(&base_spec, &nv12_frames);
        let single_dec = read_all_frames_sw(&single_sum.output_path, 96);
        let psnr_single = compute_sequence_psnr_db(&ref_frames, &single_dec);

        let mut split_spec = base_spec.clone();
        split_spec.output_path = split_path.to_string_lossy().into_owned();
        let src = SliceFrameSource(&nv12_frames);
        let t0 = Instant::now();
        let split_res = split_encode_across_engines(&split_spec, 96, 2, &src)
            .unwrap_or_else(|e| panic!("split_encode_across_engines failed for {label}: {e}"));
        let split_fps = 96.0 / t0.elapsed().as_secs_f64().max(1e-6);

        assert!(split_res.decode_verified);
        assert_eq!(split_res.segments_joined, 2);
        assert_eq!(split_res.total_frames, 96);

        let split_dec = read_all_frames_sw(&split_res.output_path, 96);
        let psnr_split = compute_sequence_psnr_db(&ref_frames, &split_dec);
        let delta = (psnr_split - psnr_single).abs();
        println!(
            "SPLIT_ENCODE {label:<12} ({enc_name}): single={single_fps:6.1} fps PSNR={psnr_single:5.2} dB | split={split_fps:6.1} fps PSNR={psnr_split:5.2} dB | delta={delta:.4} dB"
        );
        assert!(psnr_split >= 45.0, "{label} split PSNR {psnr_split:.2} dB < 45.0");
        assert!(
            delta <= 0.1,
            "{label} split vs single PSNR delta {delta:.4} dB exceeds 0.1 dB tolerance"
        );
    }
}
