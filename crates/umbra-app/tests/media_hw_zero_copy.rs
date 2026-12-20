//! Gate M2-12: Zero-copy hardware video decode (`Path A`: `d3d12va` / `vulkan` -> `yuv_to_rgb.wgsl`
//! -> `Rgba32Float`), zero-copy GPU encode (`rgb_to_yuv.wgsl` -> `Dx12SharedEncodeSurface` /
//! `AVVkFrame`), `frames_copied_cpu == 0`, and clean software fallback (`VG-HW-002`, `VG-HW-003`, `VG-HW-005`).

#![allow(clippy::expect_used, clippy::panic, clippy::cast_lossless)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use umbra_app::media_color::{
    GpuYuvEncodeConfig, GpuYuvEncodeSession, WorkingColorTarget, convert_gpu_frame_working,
    convert_planes_gpu_working, create_shared_hw_device, describe_decoded_frame,
    enqueue_gpu_frame_to_working_rgb, extract_decoded_planes, max_relative_rgba32f_diff,
};
use umbra_color::gamut;
use umbra_color::ycbcr::{ColorRange, InputTransfer, YuvMatrix};
use umbra_ffi::{
    AudioEncodeCodec, ContainerFormat, DecodeOptions, DecodePreference, EncodeChromaSubsampling,
    EncodeJobSpec, EncoderHwPreference, FfiError, MediaReader, MediaWriter, RateControlMode,
    Status, VideoEncodeCodec, max_plane_code_delta, media_backend_info,
};
use umbra_gpu::device::{
    AdapterSelector, GpuBackend, GpuConfig, GpuDevice, VENDOR_INTEL, VENDOR_NVIDIA,
    enumerate_adapters,
};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn shaders_root() -> PathBuf {
    repo_root().join("shaders")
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

fn run_ffmpeg(args: &[&str]) {
    let ffmpeg = find_vcpkg_ffmpeg();
    let bin_dir = repo_root().join("vcpkg_installed/x64-windows/bin");
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut path_env = bin_dir.into_os_string();
    path_env.push(";");
    path_env.push(existing);

    let out = Command::new(&ffmpeg)
        .env("PATH", path_env)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .expect("spawn vcpkg ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg failed: {}\nstderr: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn available_ffmpeg_encoders() -> String {
    let ffmpeg = find_vcpkg_ffmpeg();
    let bin_dir = repo_root().join("vcpkg_installed/x64-windows/bin");
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut path_env = bin_dir.into_os_string();
    path_env.push(";");
    path_env.push(existing);
    let out = Command::new(&ffmpeg)
        .env("PATH", path_env)
        .args(["-hide_banner", "-encoders"])
        .output()
        .expect("query ffmpeg encoders");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn generate_300f_clip(out_path: &Path, encoder_args: &[&str]) {
    let out_str = out_path.to_string_lossy();
    let mut args = vec![
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=24:duration=12.5",
        "-vf",
        "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        "-frames:v",
        "300",
    ];
    args.extend_from_slice(encoder_args);
    args.extend_from_slice(&[
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-colorspace",
        "bt709",
        "-color_range",
        "tv",
        "-movflags",
        "+write_colr",
        &out_str,
    ]);
    run_ffmpeg(&args);
}

fn try_open_vendor_gpu(
    backend: GpuBackend,
    vendor_id: Option<u32>,
    warp: bool,
) -> Option<GpuDevice> {
    let selector = if warp {
        AdapterSelector::Warp
    } else if let Some(vid) = vendor_id {
        let found =
            enumerate_adapters(backend).into_iter().find(|a| a.vendor == vid && !a.is_warp)?;
        AdapterSelector::Name(found.name)
    } else {
        AdapterSelector::Auto
    };
    Some(GpuDevice::new(&GpuConfig { backend, selector }).unwrap_or_else(|e| {
        panic!("open enumerated adapter ({backend:?}, vendor={vendor_id:?}, warp={warp}): {e}")
    }))
}

fn render_gradient_into_pool(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    shaders: &mut ShaderCache,
    w: u32,
    h: u32,
    t: f32,
) -> umbra_gpu::pool::TextureHandle {
    let mut graph = RenderGraph::new();
    let img = graph.create_image(ImageDesc::rgba32f(w, h, "enc_grad")).expect("create_image");
    let params: [f32; 12] = [
        0.1 + 0.4 * t,
        0.2,
        0.7 - 0.3 * t,
        1.0,
        0.8 - 0.3 * t,
        0.65,
        0.15 + 0.4 * t,
        1.0,
        1.0,
        1.0,
        0.0,
        0.0,
    ];
    graph
        .add_compute_pass(ComputePassDesc {
            name: "gen_enc".to_owned(),
            shader_path: "compositing/generator.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::StorageWriteTexture(img),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
                },
                PassBindingDesc::tile_info(),
            ],
        })
        .expect("add gradient pass");
    graph.execute(gpu, pool, shaders, img).expect("execute gradient graph")
}

#[test]
fn m2_12_vg_hw_002_zero_copy_decode_parity_all_adapters() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    let backend_info = media_backend_info();
    let warp_gpu = try_open_vendor_gpu(GpuBackend::Dx12, None, true).expect("open WARP DX12 GPU");
    assert!(
        create_shared_hw_device(&warp_gpu).is_err(),
        "WARP has no shared HW video interop backend"
    );

    if !backend_info.ffmpeg_enabled {
        umbra_ffi::skip_unless_full_backends("M2-12 native checks (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let tmp_dir = repo_root().join(format!("target/test-media/zc_002_{}", std::process::id()));
    fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let _guard = TempDirGuard(tmp_dir.clone());

    let encs = available_ffmpeg_encoders();
    let h264_path = tmp_dir.join("h264_8bit.mp4");
    let hevc_path = tmp_dir.join("hevc_10bit.mov");
    let av1_path = tmp_dir.join("av1_8bit.mp4");

    let h264_enc = if encs.contains("libopenh264") { "libopenh264" } else { "h264_mf" };
    run_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=24:duration=1.5",
        "-vf",
        "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        "-c:v",
        h264_enc,
        "-pix_fmt",
        "yuv420p",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-colorspace",
        "bt709",
        "-color_range",
        "tv",
        "-movflags",
        "+write_colr",
        &h264_path.to_string_lossy(),
    ]);

    let hevc_args: Vec<&str> = if encs.contains("hevc_nvenc") {
        vec!["-c:v", "hevc_nvenc", "-profile:v", "main10", "-pix_fmt", "p010le"]
    } else if encs.contains("hevc_qsv") {
        vec!["-c:v", "hevc_qsv", "-profile:v", "main10", "-pix_fmt", "p010le"]
    } else {
        vec!["-c:v", "hevc_mf", "-pix_fmt", "yuv420p"]
    };
    {
        let out_s = hevc_path.to_string_lossy().into_owned();
        let mut a = vec![
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=24:duration=1.5",
            "-vf",
            "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        ];
        a.extend_from_slice(&hevc_args);
        a.extend_from_slice(&[
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
            "-movflags",
            "+write_colr",
            &out_s,
        ]);
        run_ffmpeg(&a);
    }

    let av1_args: Vec<&str> = if encs.contains("av1_nvenc") {
        vec!["-c:v", "av1_nvenc", "-pix_fmt", "nv12"]
    } else if encs.contains("av1_qsv") {
        vec!["-c:v", "av1_qsv", "-pix_fmt", "nv12"]
    } else {
        vec!["-c:v", "libsvtav1", "-preset", "10", "-crf", "28", "-pix_fmt", "yuv420p"]
    };
    {
        let out_s = av1_path.to_string_lossy().into_owned();
        let mut a = vec![
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=24:duration=1.5",
            "-vf",
            "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        ];
        a.extend_from_slice(&av1_args);
        a.extend_from_slice(&[
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
            "-color_range",
            "tv",
            "-movflags",
            "+write_colr",
            &out_s,
        ]);
        run_ffmpeg(&a);
    }

    let matrix = [
        (GpuBackend::Dx12, VENDOR_NVIDIA, "nvidia_dx12"),
        (GpuBackend::Vulkan, VENDOR_NVIDIA, "nvidia_vulkan"),
        (GpuBackend::Dx12, VENDOR_INTEL, "intel_dx12"),
        (GpuBackend::Vulkan, VENDOR_INTEL, "intel_vulkan"),
    ];

    let mut path_a_dx12_adapters = 0usize;
    for (backend, vid, label) in matrix {
        let Some(gpu) = try_open_vendor_gpu(backend, Some(vid), false) else {
            eprintln!("SKIPPED adapter {label} (not present)");
            continue;
        };
        let shared = create_shared_hw_device(&gpu)
            .unwrap_or_else(|e| panic!("{label}: create_shared_hw_device failed: {e}"));
        let mut pool = TexturePool::new(gpu.default_pool_budget());
        let mut shaders = ShaderCache::new(shaders_root());
        let target = WorkingColorTarget {
            dst_primaries: Some(&gamut::UMBRA_WIDE_GAMUT),
            out_transfer: InputTransfer::Linear,
            ref_white_nits: 100.0,
        };

        for (codec_name, clip_path) in
            [("h264", &h264_path), ("hevc", &hevc_path), ("av1", &av1_path)]
        {
            let clip_s = clip_path.to_string_lossy();
            let mut sw = MediaReader::open_with_options(
                &clip_s,
                DecodeOptions {
                    preference: DecodePreference::SoftwareOnly,
                    ..DecodeOptions::default()
                },
            )
            .expect("open sw");
            let mut hw =
                MediaReader::open_with_shared_device(&clip_s, DecodeOptions::default(), &shared)
                    .unwrap_or_else(|e| {
                        panic!("{label} {codec_name}: open_with_shared_device: {e}")
                    });

            // Compare Path A (`read_frame_gpu` -> `yuv_to_rgb.wgsl`), Path B (`hw.read_frame`),
            // and the software twin (`sw.read_frame`) across `[0, 8, 24]`.
            let mut path_a_frames = 0usize;
            for f in [0i64, 8, 24] {
                let gf = hw
                    .read_frame_gpu(f)
                    .unwrap_or_else(|e| panic!("{label} {codec_name} f={f}: read_frame_gpu: {e}"));
                let desc =
                    describe_decoded_frame(&gf.cpu_frame, "").expect("describe_decoded_frame");

                let mut copied_a = 0u64;
                let px_a = convert_gpu_frame_working(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &desc,
                    &gf,
                    &target,
                    &mut copied_a,
                )
                .unwrap_or_else(|e| panic!("{label} {codec_name} f={f}: Path A convert: {e}"));

                let hw_cpu = hw.read_frame(f).expect("read_frame hw cpu twin");
                let sw_cpu = sw.read_frame(f).expect("read_frame sw twin");
                let sw_desc = describe_decoded_frame(&sw_cpu, "").expect("describe sw");
                let planes_sw = extract_decoded_planes(&sw_cpu).expect("extract sw planes");
                let mut unused_sw = 0u64;
                let px_sw = convert_planes_gpu_working(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &sw_desc,
                    &planes_sw,
                    &target,
                    &mut unused_sw,
                )
                .expect("SW convert");
                let (sw_rel_err, sw_worst) = max_relative_rgba32f_diff(&px_a, &px_sw);

                let delta = max_plane_code_delta(&hw_cpu, &sw_cpu).expect("max_plane_code_delta");
                let planes_b = extract_decoded_planes(&hw_cpu).expect("extract hw_cpu planes");
                let mut copied_b = 0u64;
                let px_b = convert_planes_gpu_working(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    &desc,
                    &planes_b,
                    &target,
                    &mut copied_b,
                )
                .expect("Path B convert");
                assert_eq!(copied_b, 1);

                let (rel_err, worst_idx) = max_relative_rgba32f_diff(&px_a, &px_b);
                eprintln!(
                    "VG-HW-002 [{label} / {codec_name} f={f}]: is_gpu_surface={} copied_cpu={copied_a} backend={} rel_diff={rel_err:.2e} sw_rel={sw_rel_err:.2e} plane_delta={delta:?}",
                    gf.is_gpu_surface,
                    hw.stats().decode_backend
                );
                assert!(
                    delta.iter().all(|&d| d <= 1),
                    "{label} {codec_name} f={f}: HW vs SW plane delta {delta:?} > 1 (sw_rel={sw_rel_err:.3e}, sw_px_err_at={sw_worst}, path_a_vs_b={rel_err:.3e})"
                );
                assert!(
                    rel_err <= 1e-6,
                    "{label} {codec_name} f={f}: Path A vs Path B Rgba32Float rel diff {rel_err} > 1e-6 at px {worst_idx} (x={}, y={}, a={:?}, b={:?})",
                    worst_idx as u32 % desc.width,
                    worst_idx as u32 / desc.width,
                    px_a[worst_idx],
                    px_b[worst_idx],
                );
                if gf.is_gpu_surface {
                    assert_eq!(
                        copied_a, 0,
                        "{label} {codec_name}: Path A must have frames_copied_cpu == 0"
                    );
                    path_a_frames += 1;
                }
            }
            if backend == GpuBackend::Dx12 {
                assert_eq!(
                    path_a_frames, 3,
                    "{label} {codec_name}: expected Path A zero-copy GPU surfaces on DX12"
                );
            }
        }
        if backend == GpuBackend::Dx12 {
            path_a_dx12_adapters += 1;
        }
    }
    let expected_dx12 = enumerate_adapters(GpuBackend::Dx12)
        .into_iter()
        .filter(|a| !a.is_warp && (a.vendor == VENDOR_NVIDIA || a.vendor == VENDOR_INTEL))
        .count();
    assert!(
        expected_dx12 >= 1 && path_a_dx12_adapters == expected_dx12,
        "expected all {expected_dx12} hardware DX12 adapters tested, got {path_a_dx12_adapters}"
    );
}

#[test]
fn m2_12_vg_hw_003_300_frames_zero_copy_decode_and_encode() {
    if !media_backend_info().ffmpeg_enabled {
        umbra_ffi::skip_unless_full_backends("M2-12 VG-HW-003 (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let tmp_dir = repo_root().join(format!("target/test-media/zc_003_{}", std::process::id()));
    fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let _guard = TempDirGuard(tmp_dir.clone());

    let encs = available_ffmpeg_encoders();
    let h264_300 = tmp_dir.join("h264_300.mp4");
    let hevc_300 = tmp_dir.join("hevc_300.mp4");
    let av1_300 = tmp_dir.join("av1_300.mp4");

    let h264_args: Vec<&str> = if encs.contains("h264_nvenc") {
        vec!["-c:v", "h264_nvenc", "-preset", "p1", "-pix_fmt", "nv12"]
    } else if encs.contains("h264_qsv") {
        vec!["-c:v", "h264_qsv", "-preset", "veryfast", "-pix_fmt", "nv12"]
    } else {
        vec!["-c:v", "libopenh264", "-pix_fmt", "yuv420p"]
    };
    let hevc_args: Vec<&str> = if encs.contains("hevc_nvenc") {
        vec!["-c:v", "hevc_nvenc", "-preset", "p1", "-pix_fmt", "nv12"]
    } else if encs.contains("hevc_qsv") {
        vec!["-c:v", "hevc_qsv", "-preset", "veryfast", "-pix_fmt", "nv12"]
    } else {
        vec!["-c:v", "hevc_mf", "-pix_fmt", "nv12"]
    };
    let av1_args: Vec<&str> = if encs.contains("av1_nvenc") {
        vec!["-c:v", "av1_nvenc", "-preset", "p1", "-pix_fmt", "nv12"]
    } else if encs.contains("av1_qsv") {
        vec!["-c:v", "av1_qsv", "-preset", "veryfast", "-pix_fmt", "nv12"]
    } else {
        vec!["-c:v", "libsvtav1", "-preset", "11", "-pix_fmt", "yuv420p"]
    };

    generate_300f_clip(&h264_300, &h264_args);
    generate_300f_clip(&hevc_300, &hevc_args);
    generate_300f_clip(&av1_300, &av1_args);

    let matrix = [
        (GpuBackend::Dx12, VENDOR_NVIDIA, "nvidia_dx12"),
        (GpuBackend::Vulkan, VENDOR_NVIDIA, "nvidia_vulkan"),
        (GpuBackend::Dx12, VENDOR_INTEL, "intel_dx12"),
        (GpuBackend::Vulkan, VENDOR_INTEL, "intel_vulkan"),
    ];

    let mut tested_encode = 0usize;
    for (backend, vid, label) in matrix {
        let Some(gpu) = try_open_vendor_gpu(backend, Some(vid), false) else {
            continue;
        };
        let shared = create_shared_hw_device(&gpu).expect("create shared hw");
        let mut pool = TexturePool::new(gpu.default_pool_budget());
        let mut shaders = ShaderCache::new(shaders_root());
        let target = WorkingColorTarget {
            dst_primaries: Some(&gamut::UMBRA_WIDE_GAMUT),
            out_transfer: InputTransfer::Linear,
            ref_white_nits: 100.0,
        };

        // 1. 300 frames each of H.264, HEVC, AV1 decode.
        for (codec_name, path) in [("h264", &h264_300), ("hevc", &hevc_300), ("av1", &av1_300)] {
            let path_s = path.to_string_lossy();
            let mut reader =
                MediaReader::open_with_shared_device(&path_s, DecodeOptions::default(), &shared)
                    .unwrap_or_else(|e| panic!("{label} {codec_name}: open failed: {e}"));
            let mut copied_cpu = 0u64;
            let mut gpu_surfaces = 0u32;
            for f in 0i64..300 {
                let gf = reader
                    .read_frame_gpu(f)
                    .unwrap_or_else(|e| panic!("{label} {codec_name} f={f}: {e}"));
                if gf.is_gpu_surface {
                    gpu_surfaces += 1;
                }
                let desc = describe_decoded_frame(&gf.cpu_frame, "").expect("describe");
                let mut graph = RenderGraph::new();
                pool.begin_frame();
                let out_id = enqueue_gpu_frame_to_working_rgb(
                    &gpu,
                    &mut pool,
                    &mut graph,
                    &desc,
                    &gf,
                    &target,
                    &mut copied_cpu,
                )
                .expect("enqueue_gpu_frame_to_working_rgb");
                let h = graph.execute(&gpu, &mut pool, &mut shaders, out_id).expect("execute");
                pool.release(h);
                pool.end_frame();
            }
            eprintln!(
                "VG-HW-003 decode [{label} / {codec_name}]: gpu_surfaces={gpu_surfaces}/300 copied_cpu={copied_cpu} backend={}",
                reader.stats().decode_backend
            );
            if gpu_surfaces == 300 || backend == GpuBackend::Dx12 {
                assert_eq!(
                    gpu_surfaces, 300,
                    "{label} {codec_name}: expected all 300 Path A GPU frames"
                );
                assert_eq!(copied_cpu, 0, "{label} {codec_name}: frames_copied_cpu must be 0");
            }
        }

        // 2. Zero-copy GPU encode (`rgb_to_yuv.wgsl` -> `Dx12SharedEncodeSurface` or `AVVkFrame`).
        let enc_out = tmp_dir.join(format!("zc_enc_{label}.mp4"));
        let forced_enc = if backend == GpuBackend::Dx12 {
            if vid == VENDOR_NVIDIA { "h264_nvenc" } else { "h264_qsv" }
        } else {
            ""
        };
        let enc_spec = EncodeJobSpec {
            output_path: enc_out.to_string_lossy().into_owned(),
            container: ContainerFormat::Mp4,
            width: 640,
            height: 360,
            fps_num: 24,
            fps_den: 1,
            video_codec: VideoEncodeCodec::H264,
            video_profile: "High".to_owned(),
            forced_encoder_name: forced_enc.to_owned(),
            hw_preference: EncoderHwPreference::RequireHardware,
            allow_sw_fallback: false,
            bit_depth: 8,
            bitrate_kbps: 8000,
            quality_crf: 0,
            gop_size: 24,
            rate_control: RateControlMode::Cbr,
            preset_step: 4,
            chroma_subsampling: EncodeChromaSubsampling::Chroma420,
            b_frames: 0,
            look_ahead_frames: 0,
            video_level: String::new(),
            closed_gop: false,
            encoder_device_index: 0,
            color_range: "tv".to_owned(),
            color_primaries: "bt709".to_owned(),
            color_transfer: "bt709".to_owned(),
            color_matrix: "bt709".to_owned(),
            start_timecode: String::new(),
            hdr: Default::default(),
            audio_codec: AudioEncodeCodec::None,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            audio_bitrate_kbps: 192,
        };
        let open_writer = MediaWriter::open_with_shared_device(&enc_spec, &shared);
        let writer_opt = if backend == GpuBackend::Dx12 {
            let w = open_writer.unwrap_or_else(|e| {
                panic!("{label}: zero-copy GPU encode open failed on DX12: {e}")
            });
            assert!(
                w.accepts_gpu_encode_surfaces(),
                "{label}: DX12 writer must accept GPU encode surfaces"
            );
            Some(w)
        } else {
            open_writer.ok().filter(MediaWriter::accepts_gpu_encode_surfaces)
        };
        if let Some(mut writer) = writer_opt {
            let mut enc_session = GpuYuvEncodeSession::new(
                &gpu,
                Some(&shared),
                &mut shaders,
                &GpuYuvEncodeConfig {
                    width: 640,
                    height: 360,
                    bit_depth: 8,
                    yuv_matrix: YuvMatrix::Bt709,
                    color_range: ColorRange::Video,
                    src_primaries: Some(&gamut::REC709),
                    dst_primaries: Some(&gamut::REC709),
                    in_transfer: InputTransfer::Linear,
                    out_transfer: InputTransfer::Bt1886,
                    ref_white_nits: 100.0,
                },
            )
            .expect("init GpuYuvEncodeSession");

            let mut enc_copied_cpu = 0u64;
            for f in 0..24u32 {
                pool.begin_frame();
                let tex_h = render_gradient_into_pool(
                    &gpu,
                    &mut pool,
                    &mut shaders,
                    640,
                    360,
                    f as f32 / 24.0,
                );
                let view = &pool.get(tex_h).expect("get pooled handle").view;
                enc_session
                    .encode_view(&gpu, view, &mut writer, false, &mut enc_copied_cpu)
                    .unwrap_or_else(|e| panic!("{label}: zero-copy GPU encode f={f} failed: {e}"));
                pool.release(tex_h);
                pool.end_frame();
            }
            assert_eq!(enc_copied_cpu, 0, "{label}: GPU encode must have frames_copied_cpu == 0");
            let summary = writer.finish().expect("finish zero-copy encode");
            assert!(summary.used_hardware, "{label}: {summary:?}");
            assert_eq!(summary.frames_encoded, 24);
            eprintln!(
                "VG-HW-003 GPU encode [{label}]: encoder={} copied_cpu={enc_copied_cpu} frames={}",
                summary.video_encoder, summary.frames_encoded
            );

            // Verify SW decoder reads back all 24 frames cleanly without error.
            let mut check_reader = MediaReader::open_with_options(
                &enc_out.to_string_lossy(),
                DecodeOptions {
                    preference: DecodePreference::SoftwareOnly,
                    ..DecodeOptions::default()
                },
            )
            .expect("open encoded file in SW reader");
            for f in [0i64, 12, 23] {
                assert!(check_reader.read_frame(f).is_ok());
            }
            tested_encode += 1;
        }
    }
    let expected_dx12_enc = enumerate_adapters(GpuBackend::Dx12)
        .into_iter()
        .filter(|a| !a.is_warp && (a.vendor == VENDOR_NVIDIA || a.vendor == VENDOR_INTEL))
        .count();
    assert!(
        expected_dx12_enc >= 1 && tested_encode >= expected_dx12_enc,
        "expected at least {expected_dx12_enc} DX12 adapters to verify zero-copy GPU encode, got {tested_encode}"
    );
}

#[test]
fn m2_12_vg_hw_005_forced_failure_and_explicit_errors() {
    if !media_backend_info().ffmpeg_enabled {
        umbra_ffi::skip_unless_full_backends("M2-12 VG-HW-005 (UMBRA_WITH_FFMPEG=OFF)");
        return;
    }

    let tmp_dir = repo_root().join(format!("target/test-media/zc_005_{}", std::process::id()));
    fs::create_dir_all(&tmp_dir).expect("create temp dir");
    let _guard = TempDirGuard(tmp_dir.clone());

    let clip = tmp_dir.join("h264_fb.mp4");
    let encs = available_ffmpeg_encoders();
    let enc = if encs.contains("libopenh264") { "libopenh264" } else { "h264_mf" };
    run_ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=24:duration=1.5",
        "-vf",
        "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv",
        "-c:v",
        enc,
        "-pix_fmt",
        "yuv420p",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-colorspace",
        "bt709",
        "-color_range",
        "tv",
        "-movflags",
        "+write_colr",
        &clip.to_string_lossy(),
    ]);
    let clip_s = clip.to_string_lossy();

    let gpu = try_open_vendor_gpu(GpuBackend::Dx12, Some(VENDOR_NVIDIA), false)
        .or_else(|| try_open_vendor_gpu(GpuBackend::Dx12, Some(VENDOR_INTEL), false))
        .expect("require at least one DX12 HW GPU");
    let shared = create_shared_hw_device(&gpu).expect("create shared hw");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let mut shaders = ShaderCache::new(shaders_root());
    let target = WorkingColorTarget {
        dst_primaries: Some(&gamut::UMBRA_WIDE_GAMUT),
        out_transfer: InputTransfer::Linear,
        ref_white_nits: 100.0,
    };

    // 1. Forced init failure (`force_hw_failure_after_frames = 0`) falls back cleanly with visible notice.
    let mut init_fail = MediaReader::open_with_shared_device(
        &clip_s,
        DecodeOptions { force_hw_failure_after_frames: 0, ..DecodeOptions::default() },
        &shared,
    )
    .expect("forced init fallback must open cleanly");
    assert_eq!(init_fail.info().codec, "h264");
    assert!(!init_fail.stats().using_hardware);
    assert!(init_fail.stats().hw_fallbacks >= 1);
    assert!(init_fail.stats().decode_notice.starts_with("Decode: software ("));
    let f0 = init_fail.read_frame_gpu(0).expect("read fallback frame 0");
    assert!(!f0.is_gpu_surface);
    let mut copied = 0u64;
    let desc0 = describe_decoded_frame(&f0.cpu_frame, "").expect("desc0");
    let _ =
        convert_gpu_frame_working(&gpu, &mut pool, &mut shaders, &desc0, &f0, &target, &mut copied)
            .expect("Path B fallback render");
    assert_eq!(copied, 1);

    // 2. Forced mid-stream failure (`force_hw_failure_after_frames = 3`) switches seamlessly from Path A -> Path B.
    let mut mid_fail = MediaReader::open_with_shared_device(
        &clip_s,
        DecodeOptions { force_hw_failure_after_frames: 3, ..DecodeOptions::default() },
        &shared,
    )
    .expect("open mid-stream failure reader");
    assert!(mid_fail.stats().using_hardware);
    let mut path_a_copied = 0u64;
    for f in 0i64..3 {
        let gf = mid_fail.read_frame_gpu(f).expect("read hw frame");
        assert!(gf.is_gpu_surface, "expected Path A before forced failure on frame {f}");
        let desc = describe_decoded_frame(&gf.cpu_frame, "").expect("desc");
        let _ = convert_gpu_frame_working(
            &gpu,
            &mut pool,
            &mut shaders,
            &desc,
            &gf,
            &target,
            &mut path_a_copied,
        )
        .expect("Path A render");
    }
    assert_eq!(path_a_copied, 0);

    let f_after = mid_fail.read_frame_gpu(16).expect("fallback frame after forced failure");
    assert!(!f_after.is_gpu_surface);
    assert!(!mid_fail.stats().using_hardware);
    assert!(mid_fail.stats().hw_fallbacks >= 1);
    assert!(mid_fail.stats().decode_notice.starts_with("Decode: software ("));

    // 3. Explicit SW-only encoder rejects zero-copy-only mode without silent SW fallback.
    let sw_out = tmp_dir.join("sw_reject.mp4");
    let sw_spec = EncodeJobSpec {
        output_path: sw_out.to_string_lossy().into_owned(),
        container: ContainerFormat::Mp4,
        width: 64,
        height: 64,
        fps_num: 24,
        fps_den: 1,
        video_codec: VideoEncodeCodec::H264,
        video_profile: "Main".to_owned(),
        forced_encoder_name: String::new(),
        hw_preference: EncoderHwPreference::SoftwareOnly,
        allow_sw_fallback: true,
        bit_depth: 8,
        bitrate_kbps: 2000,
        quality_crf: 0,
        gop_size: 24,
        rate_control: RateControlMode::Cbr,
        preset_step: 1,
        chroma_subsampling: EncodeChromaSubsampling::Chroma420,
        b_frames: 0,
        look_ahead_frames: 0,
        video_level: String::new(),
        closed_gop: false,
        encoder_device_index: 0,
        color_range: "tv".to_owned(),
        color_primaries: "bt709".to_owned(),
        color_transfer: "bt709".to_owned(),
        color_matrix: "bt709".to_owned(),
        start_timecode: String::new(),
        hdr: Default::default(),
        audio_codec: AudioEncodeCodec::None,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        audio_bitrate_kbps: 192,
    };
    let mut sw_writer = MediaWriter::open(&sw_spec).expect("open SW writer");
    assert!(!sw_writer.accepts_gpu_encode_surfaces());
    let mut enc_session = GpuYuvEncodeSession::new(
        &gpu,
        Some(&shared),
        &mut shaders,
        &GpuYuvEncodeConfig {
            width: 64,
            height: 64,
            bit_depth: 8,
            yuv_matrix: YuvMatrix::Bt709,
            color_range: ColorRange::Video,
            src_primaries: Some(&gamut::REC709),
            dst_primaries: Some(&gamut::REC709),
            in_transfer: InputTransfer::Linear,
            out_transfer: InputTransfer::Bt1886,
            ref_white_nits: 100.0,
        },
    )
    .expect("session");
    pool.begin_frame();
    let tex_h = render_gradient_into_pool(&gpu, &mut pool, &mut shaders, 64, 64, 0.5);
    let view = &pool.get(tex_h).expect("pooled").view;
    let mut unused = 0u64;
    let err = enc_session
        .encode_view(&gpu, view, &mut sw_writer, false, &mut unused)
        .expect_err("zero-copy-only must fail explicitly when writer requires CPU frames");
    assert!(err.to_string().contains("CPU"), "{err}");
    pool.release(tex_h);
    pool.end_frame();
    drop(sw_writer);

    // Unused helper import check: also verify missing hw encoder returns Status::Unsupported cleanly.
    let err_missing = MediaWriter::open(&EncodeJobSpec {
        forced_encoder_name: "h264_missing_hw_test".to_owned(),
        allow_sw_fallback: false,
        ..sw_spec
    })
    .expect_err("expected Unsupported");
    assert!(matches!(err_missing, FfiError::Native { status: Status::Unsupported, .. }));
}
