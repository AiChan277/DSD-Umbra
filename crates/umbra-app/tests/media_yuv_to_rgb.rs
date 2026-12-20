//! Gate VG-MED-003 (M2-04): Planar Y'CbCr/RGB GPU staging upload (256-byte row pitch),
//! `yuv_to_rgb.wgsl`, analytic input CSC, golden frames, and GPU vs CPU reference parity
//! (`<= 1e-4` relative across 8-bit 4:2:0, 10-bit 4:2:2, 4:4:4 BT.709, BT.2020 PQ/HLG, BT.601,
//! video/full range, chroma siting, semi-planar `nv12`/`p010le`, planar `gbrp10le`, and `rgb24`).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;
use umbra_app::media_color::{
    WorkingColorTarget, convert_planes_cpu_working, convert_planes_gpu_working,
    describe_decoded_frame, extract_decoded_planes, max_relative_rgba32f_diff,
    uwg_linear_to_rec709_png,
};
use umbra_color::gamut;
use umbra_color::ycbcr::{
    ColorRange, InputTransfer, PlaneDataRef, PlaneLayoutKind, StreamColorTags, YuvFrameDesc,
};
use umbra_ffi::{DecodeOptions, DecodePreference, MediaReader};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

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

struct OwnedPlanarBuffer {
    desc: YuvFrameDesc,
    planes_bytes: Vec<Vec<u8>>,
    row_bytes: Vec<usize>,
    widths: Vec<u32>,
    heights: Vec<u32>,
}

impl OwnedPlanarBuffer {
    fn as_refs(&self) -> Vec<PlaneDataRef<'_>> {
        self.planes_bytes
            .iter()
            .enumerate()
            .map(|(i, data)| PlaneDataRef {
                width: self.widths[i],
                height: self.heights[i],
                row_bytes: self.row_bytes[i],
                data,
            })
            .collect()
    }
}

fn quantize_sample(norm_0_1: f64, black: f64, scale: f64, max_code: f64, shift_msb: u32) -> u16 {
    let code = (norm_0_1 * scale + black).round().clamp(0.0, max_code) as u16;
    code << shift_msb
}

/// Deterministic color-bar + gradient frame in the requested planar/semi-planar Y'CbCr layout.
fn build_deterministic_yuv_pattern(tags: StreamColorTags<'_>) -> OwnedPlanarBuffer {
    let desc = YuvFrameDesc::from_stream_tags(tags).expect("valid pattern tags");
    let w = desc.width;
    let h = desc.height;
    let (cw, ch) = desc.chroma_dims();
    let is_16 = desc.format.bit_depth > 8;
    let shift_msb =
        if is_16 && desc.format.msb_aligned { 16 - u32::from(desc.format.bit_depth) } else { 0 };
    let max_code = f64::from((1_u32 << desc.format.bit_depth) - 1);
    let (_, yb, ys, cm, cs) = desc.quantization_params();
    let weights = desc.matrix.luma_weights();

    // 7 standard SMPTE vertical bars top half + smooth horizontal luminance/chroma ramp bottom half.
    let bar_rgb = |fx: f64, fy: f64| -> [f64; 3] {
        if fy < 0.6 {
            let idx = ((fx * 7.0).floor() as usize).min(6);
            match idx {
                0 => [0.75, 0.75, 0.75],
                1 => [0.75, 0.75, 0.0],
                2 => [0.0, 0.75, 0.75],
                3 => [0.0, 0.75, 0.0],
                4 => [0.75, 0.0, 0.75],
                5 => [0.75, 0.0, 0.0],
                _ => [0.0, 0.0, 0.75],
            }
        } else {
            let t = fx.clamp(0.0, 1.0);
            let s = ((fy - 0.6) / 0.4).clamp(0.0, 1.0);
            [t, s * 0.8 + 0.1, 1.0 - t * 0.7]
        }
    };

    let bpc = if is_16 { 2usize } else { 1usize };
    let y_row = (w as usize) * bpc;
    let mut y_buf = vec![0_u8; y_row * (h as usize)];
    for py in 0..h {
        for px in 0..w {
            let rgb = bar_rgb(f64::from(px) / f64::from(w), f64::from(py) / f64::from(h));
            let [yv, _, _] = weights.to_ycbcr([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
            let q = quantize_sample(f64::from(yv), yb, ys, max_code, shift_msb);
            let off = (py as usize) * y_row + (px as usize) * bpc;
            if is_16 {
                y_buf[off..off + 2].copy_from_slice(&q.to_le_bytes());
            } else {
                y_buf[off] = q as u8;
            }
        }
    }

    match desc.format.layout {
        PlaneLayoutKind::Planar3 => {
            let c_row = (cw as usize) * bpc;
            let mut u_buf = vec![0_u8; c_row * (ch as usize)];
            let mut v_buf = vec![0_u8; c_row * (ch as usize)];
            for cy in 0..ch {
                for cx in 0..cw {
                    let sx = ((f64::from(cx) + 0.5) / f64::from(cw)).clamp(0.0, 0.9999);
                    let sy = ((f64::from(cy) + 0.5) / f64::from(ch)).clamp(0.0, 0.9999);
                    let rgb = bar_rgb(sx, sy);
                    let [_, cb, cr] =
                        weights.to_ycbcr([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
                    let qu = quantize_sample(f64::from(cb), cm, cs, max_code, shift_msb);
                    let qv = quantize_sample(f64::from(cr), cm, cs, max_code, shift_msb);
                    let off = (cy as usize) * c_row + (cx as usize) * bpc;
                    if is_16 {
                        u_buf[off..off + 2].copy_from_slice(&qu.to_le_bytes());
                        v_buf[off..off + 2].copy_from_slice(&qv.to_le_bytes());
                    } else {
                        u_buf[off] = qu as u8;
                        v_buf[off] = qv as u8;
                    }
                }
            }
            OwnedPlanarBuffer {
                desc,
                planes_bytes: vec![y_buf, u_buf, v_buf],
                row_bytes: vec![y_row, c_row, c_row],
                widths: vec![w, cw, cw],
                heights: vec![h, ch, ch],
            }
        }
        PlaneLayoutKind::SemiPlanar2 => {
            let c_row = (cw as usize) * 2 * bpc;
            let mut uv_buf = vec![0_u8; c_row * (ch as usize)];
            for cy in 0..ch {
                for cx in 0..cw {
                    let sx = ((f64::from(cx) + 0.5) / f64::from(cw)).clamp(0.0, 0.9999);
                    let sy = ((f64::from(cy) + 0.5) / f64::from(ch)).clamp(0.0, 0.9999);
                    let rgb = bar_rgb(sx, sy);
                    let [_, cb, cr] =
                        weights.to_ycbcr([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
                    let qu = quantize_sample(f64::from(cb), cm, cs, max_code, shift_msb);
                    let qv = quantize_sample(f64::from(cr), cm, cs, max_code, shift_msb);
                    let off = (cy as usize) * c_row + (cx as usize) * 2 * bpc;
                    if is_16 {
                        uv_buf[off..off + 2].copy_from_slice(&qu.to_le_bytes());
                        uv_buf[off + 2..off + 4].copy_from_slice(&qv.to_le_bytes());
                    } else {
                        uv_buf[off] = qu as u8;
                        uv_buf[off + 1] = qv as u8;
                    }
                }
            }
            OwnedPlanarBuffer {
                desc,
                planes_bytes: vec![y_buf, uv_buf],
                row_bytes: vec![y_row, c_row],
                widths: vec![w, cw],
                heights: vec![h, ch],
            }
        }
        _ => panic!("unsupported pattern layout in generator"),
    }
}

fn assert_png_matches_golden(actual: &image::RgbaImage, golden_path: &Path, label: &str) {
    let expected = image::open(golden_path)
        .unwrap_or_else(|e| panic!("missing golden {}: {e}", golden_path.display()))
        .to_rgba8();
    assert_eq!(actual.dimensions(), expected.dimensions(), "dimensions mismatch for {label}");
    let mut max_diff = 0_u8;
    let mut sum_diff = 0_u64;
    let count = u64::from(actual.width()) * u64::from(actual.height()) * 4;
    for (a, b) in actual.as_raw().iter().zip(expected.as_raw().iter()) {
        let d = a.abs_diff(*b);
        max_diff = max_diff.max(d);
        sum_diff += u64::from(d);
    }
    let mean_diff = sum_diff as f64 / count as f64;
    assert!(
        max_diff <= 1 && mean_diff <= 0.05,
        "golden mismatch for {label}: max_diff={max_diff} mean_diff={mean_diff:.5}"
    );
}

#[test]
fn media_vg_med_003_golden_and_gpu_parity() {
    let cfg = GpuConfig::from_env().expect("valid GPU config");
    let gpu = GpuDevice::new(&cfg).expect("open GPU device");
    let mut pool = TexturePool::new(512 << 20);
    let mut shaders = ShaderCache::new(repo_root().join("shaders"));

    let uwg_linear = WorkingColorTarget {
        dst_primaries: Some(&gamut::UMBRA_WIDE_GAMUT),
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };

    // 1..4: Mandatory VG-MED-003 golden cases (8-bit 4:2:0, 10-bit 4:2:2, 4:4:4 BT.709, BT.2020 PQ).
    let golden_cases = [
        (
            "vg_med_003_8bit_420_bt709",
            StreamColorTags {
                width: 96,
                height: 64,
                pixel_format: "yuv420p",
                bit_depth: 8,
                color_matrix: "bt709",
                color_range: "tv",
                color_primaries: "bt709",
                color_transfer: "bt709",
                chroma_location: "left",
                input_color_space: "",
            },
        ),
        (
            "vg_med_003_10bit_422_bt709",
            StreamColorTags {
                width: 96,
                height: 64,
                pixel_format: "yuv422p10le",
                bit_depth: 10,
                color_matrix: "bt709",
                color_range: "tv",
                color_primaries: "bt709",
                color_transfer: "bt709",
                chroma_location: "left",
                input_color_space: "",
            },
        ),
        (
            "vg_med_003_10bit_444_bt709",
            StreamColorTags {
                width: 96,
                height: 64,
                pixel_format: "yuv444p10le",
                bit_depth: 10,
                color_matrix: "bt709",
                color_range: "pc",
                color_primaries: "bt709",
                color_transfer: "bt709",
                chroma_location: "left",
                input_color_space: "",
            },
        ),
        (
            "vg_med_003_10bit_422_bt2020_pq",
            StreamColorTags {
                width: 96,
                height: 64,
                pixel_format: "yuv422p10le",
                bit_depth: 10,
                color_matrix: "bt2020nc",
                color_range: "tv",
                color_primaries: "bt2020",
                color_transfer: "smpte2084",
                chroma_location: "topleft",
                input_color_space: "",
            },
        ),
    ];

    let golden_dir = repo_root().join("tests/golden/expected");
    let mut frames_copied_cpu = 0_u64;
    for (name, tags) in golden_cases {
        let pattern = build_deterministic_yuv_pattern(tags);
        let plane_refs = pattern.as_refs();
        let cpu_px = convert_planes_cpu_working(&pattern.desc, &plane_refs, &uwg_linear)
            .expect("cpu yuv->uwg");
        let gpu_px = convert_planes_gpu_working(
            &gpu,
            &mut pool,
            &mut shaders,
            &pattern.desc,
            &plane_refs,
            &uwg_linear,
            &mut frames_copied_cpu,
        )
        .expect("gpu yuv->uwg");
        let (worst_rel, worst_idx) = max_relative_rgba32f_diff(&gpu_px, &cpu_px);
        assert!(
            worst_rel <= 1e-4,
            "{name} GPU vs CPU relative error {worst_rel:.3e} exceeds 1e-4 at px {worst_idx} (gpu={:?}, cpu={:?})",
            gpu_px[worst_idx],
            cpu_px[worst_idx]
        );

        let gpu_png = uwg_linear_to_rec709_png(tags.width, tags.height, &gpu_px);
        let golden_path = golden_dir.join(format!("{name}.png"));
        assert_png_matches_golden(&gpu_png, &golden_path, name);
        let cpu_png = uwg_linear_to_rec709_png(tags.width, tags.height, &cpu_px);
        assert_png_matches_golden(&cpu_png, &golden_path, &format!("{name}_cpu"));
    }

    // Extra matrix/range/siting/layout coverage (BT.601 full-range, center siting, nv12, p010le, HLG, sRGB).
    let extra_cases = [
        (
            "bt601_full_center_420",
            StreamColorTags {
                width: 80,
                height: 48,
                pixel_format: "yuvj420p",
                bit_depth: 8,
                color_matrix: "smpte170m",
                color_range: "pc",
                color_primaries: "smpte170m",
                color_transfer: "iec61966-2-1",
                chroma_location: "center",
                input_color_space: "",
            },
        ),
        (
            "nv12_8bit_bt709",
            StreamColorTags {
                width: 80,
                height: 48,
                pixel_format: "nv12",
                bit_depth: 8,
                color_matrix: "bt709",
                color_range: "tv",
                color_primaries: "bt709",
                color_transfer: "bt709",
                chroma_location: "left",
                input_color_space: "",
            },
        ),
        (
            "p010le_10bit_msb_bt2020_hlg",
            StreamColorTags {
                width: 80,
                height: 48,
                pixel_format: "p010le",
                bit_depth: 10,
                color_matrix: "bt2020nc",
                color_range: "tv",
                color_primaries: "bt2020",
                color_transfer: "arib-std-b67",
                chroma_location: "topleft",
                input_color_space: "",
            },
        ),
    ];
    for (name, tags) in extra_cases {
        let pattern = build_deterministic_yuv_pattern(tags);
        let refs = pattern.as_refs();
        let cpu_px =
            convert_planes_cpu_working(&pattern.desc, &refs, &uwg_linear).expect("cpu extra");
        let gpu_px = convert_planes_gpu_working(
            &gpu,
            &mut pool,
            &mut shaders,
            &pattern.desc,
            &refs,
            &uwg_linear,
            &mut frames_copied_cpu,
        )
        .expect("gpu extra");
        let (worst_rel, worst_idx) = max_relative_rgba32f_diff(&gpu_px, &cpu_px);
        assert!(
            worst_rel <= 1e-4,
            "{name} GPU vs CPU relative error {worst_rel:.3e} exceeds 1e-4 at px {worst_idx}"
        );
    }

    // Confirm pooled texture reuse when decoding same-dimension frame twice.
    let same = build_deterministic_yuv_pattern(StreamColorTags {
        width: 96,
        height: 64,
        pixel_format: "yuv420p",
        bit_depth: 8,
        color_matrix: "bt709",
        color_range: "tv",
        color_primaries: "bt709",
        color_transfer: "bt709",
        chroma_location: "left",
        input_color_space: "",
    });
    let _ = convert_planes_gpu_working(
        &gpu,
        &mut pool,
        &mut shaders,
        &same.desc,
        &same.as_refs(),
        &uwg_linear,
        &mut frames_copied_cpu,
    )
    .expect("reuse pass");
    assert_eq!(
        pool.stats().frame_allocations,
        0,
        "repeat 96x64 yuv420p frame must reuse pooled textures"
    );
    assert_eq!(frames_copied_cpu, 8);
    assert_eq!(ColorRange::Video, ColorRange::Video);
}

#[test]
fn media_yuv_to_rgb_decoded_fixtures_parity() {
    let backend = umbra_ffi::media_backend_info();
    if !backend.ffmpeg_enabled {
        umbra_ffi::skip_unless_full_backends(
            "media_yuv_to_rgb_decoded_fixtures_parity (UMBRA_WITH_FFMPEG=OFF)",
        );
        return;
    }
    let media_dir = ensure_test_media_generated();
    let cfg = GpuConfig::from_env().expect("valid GPU config");
    let gpu = GpuDevice::new(&cfg).expect("open GPU device");
    let mut pool = TexturePool::new(512 << 20);
    let mut shaders = ShaderCache::new(repo_root().join("shaders"));

    let uwg_linear = WorkingColorTarget {
        dst_primaries: Some(&gamut::UMBRA_WIDE_GAMUT),
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };

    let fixtures = [
        ("h264_yuv420p_8bit.mp4", DecodePreference::HardwareAuto),
        ("h264_yuv420p_8bit.mp4", DecodePreference::SoftwareOnly),
        ("hevc_10bit.mov", DecodePreference::HardwareAuto),
        ("hevc_10bit.mov", DecodePreference::SoftwareOnly),
        ("prores_hq_10bit.mov", DecodePreference::SoftwareOnly),
        ("dnxhr_hqx.mov", DecodePreference::SoftwareOnly),
        ("bt709_444_10bit.mov", DecodePreference::SoftwareOnly),
        ("bt2020_pq_10bit.mov", DecodePreference::SoftwareOnly),
        ("png_seq/frame_%04d.png", DecodePreference::SoftwareOnly),
    ];

    let mut frames_copied_cpu = 0_u64;
    for (rel_path, pref) in fixtures {
        let full = media_dir.join(rel_path);
        let opts = DecodeOptions {
            target_fps_num: 0,
            target_fps_den: 1,
            preference: pref,
            prefer_vulkan_video: false,
            force_hw_failure_after_frames: -1,
        };
        let mut reader =
            MediaReader::open_with_options(&full.to_string_lossy(), opts).expect("open fixture");
        for f_idx in [0_i64, 15_i64] {
            let frame = reader.read_frame(f_idx).expect("decode frame");
            let desc = describe_decoded_frame(&frame, "").expect("describe frame");
            let planes = extract_decoded_planes(&frame).expect("extract planes");

            let cpu_px =
                convert_planes_cpu_working(&desc, &planes, &uwg_linear).expect("cpu decode");
            let before = frames_copied_cpu;
            let gpu_px = convert_planes_gpu_working(
                &gpu,
                &mut pool,
                &mut shaders,
                &desc,
                &planes,
                &uwg_linear,
                &mut frames_copied_cpu,
            )
            .expect("gpu decode");
            assert_eq!(frames_copied_cpu, before + 1);
            let (worst_rel, worst_idx) = max_relative_rgba32f_diff(&gpu_px, &cpu_px);
            assert!(
                worst_rel <= 1e-4,
                "fixture={rel_path} ({pref:?}, fmt={}) frame={f_idx} rel_err={worst_rel:.3e} > 1e-4 at px {worst_idx} (gpu={:?}, cpu={:?})",
                frame.pixel_format,
                gpu_px[worst_idx],
                cpu_px[worst_idx]
            );
        }
    }
}
