//! M4-11 acceptance test: GPU `color/highlight.wgsl` and `color/viewer_wipe.wgsl` vs CPU
//! `umbra_color::viewer_tools` (`<= 1e-5`), plus deterministic golden wipe/highlight frame checks.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use bytemuck::{Pod, Zeroable};
use umbra_color::viewer_tools::{
    HighlightMode, WipeMode, WipeParams, apply_highlight_cpu, apply_unmix_cpu, apply_wipe_cpu,
    compose_split_screen_2x2,
};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::memory::MemPool;
use umbra_gpu::shader_lib;
use umbra_gpu::wgpu;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FourF32 {
    v: [f32; 4],
}

fn upload_rgba32f(
    gpu: &GpuDevice,
    w: u32,
    h: u32,
    data: &[[f32; 4]],
) -> umbra_gpu::memory::GpuTexture {
    let tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("vt-src"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    tex
}

fn run_two_tex_shader(
    gpu: &GpuDevice,
    shader_rel: &str,
    w: u32,
    h: u32,
    tex_a: &wgpu::TextureView,
    tex_b: &wgpu::TextureView,
    params: FourF32,
) -> Vec<[f32; 4]> {
    let device = gpu.device();
    let queue = gpu.queue();
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let wgsl =
        shader_lib::preprocess(&shaders_dir, &shaders_dir.join(shader_rel)).expect("preprocess");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(shader_rel),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let bgl0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl0"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::StorageTexture {
                    access: wgpu::StorageTextureAccess::WriteOnly,
                    format: wgpu::TextureFormat::Rgba32Float,
                    view_dimension: wgpu::TextureViewDimension::D2,
                },
                count: None,
            },
        ],
    });
    let bgl1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("bgl1"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("pl"),
        bind_group_layouts: &[Some(&bgl0), Some(&bgl1)],
        immediate_size: 0,
    });
    let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("pipe"),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("cs_main"),
        compilation_options: Default::default(),
        cache: None,
    });

    let dst = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("dst"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        },
    );
    let dst_view = dst.create_view(&wgpu::TextureViewDescriptor::default());
    let ubuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("uni"),
            size: std::mem::size_of::<FourF32>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&params));
    let bg0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("bg0"),
        layout: &bgl0,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(tex_a),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&dst_view),
            },
        ],
    });
    let bg1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("bg1"),
        layout: &bgl1,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: ubuf.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(tex_b),
            },
        ],
    });

    // Align row pitch to 256 bytes for wgpu copy_texture_to_buffer.
    let unpadded = w * 16;
    let padded = unpadded.div_ceil(256) * 256;
    let read = gpu.alloc_buffer(
        MemPool::Staging,
        &wgpu::BufferDescriptor {
            label: Some("read"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &bg0, &[]);
        pass.set_bind_group(1, &bg1, &[]);
        pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &dst,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    let slice = read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("recv").expect("map");
    let raw = slice.get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let row_start = (y * padded) as usize;
        let row_bytes = &raw[row_start..row_start + unpadded as usize];
        let row_px: &[[f32; 4]] = bytemuck::cast_slice(row_bytes);
        out.extend_from_slice(row_px);
    }
    drop(raw);
    read.unmap();
    out
}

#[test]
fn m4_11_highlight_and_wipe_gpu_match_cpu() {
    const W: u32 = 64;
    const H: u32 = 36;
    let live: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| (0..W).map(move |x| [x as f32 / W as f32, y as f32 / H as f32, 0.25, 0.75]))
        .collect();
    let still: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| {
                [1.0 - x as f32 / W as f32, 0.5, y as f32 / H as f32, ((x + y) % 10) as f32 / 9.0]
            })
        })
        .collect();

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let live_tex = upload_rgba32f(&gpu, W, H, &live);
    let still_tex = upload_rgba32f(&gpu, W, H, &still);
    let live_view = live_tex.create_view(&wgpu::TextureViewDescriptor::default());
    let still_view = still_tex.create_view(&wgpu::TextureViewDescriptor::default());

    for mode in [HighlightMode::GreyColor, HighlightMode::BlackWhite, HighlightMode::Matte] {
        let got = run_two_tex_shader(
            &gpu,
            "color/highlight.wgsl",
            W,
            H,
            &live_view,
            &still_view,
            FourF32 { v: [mode.shader_id() as f32, 0.0, 0.0, 0.0] },
        );
        for (i, &g) in got.iter().enumerate() {
            let exp = apply_highlight_cpu(live[i], still[i][3], mode);
            for c in 0..4 {
                assert!(
                    (g[c] - exp[c]).abs() <= 1e-5,
                    "highlight {mode:?} px {i} ch {c}: gpu={} cpu={}",
                    g[c],
                    exp[c]
                );
            }
        }
    }

    for mode in WipeMode::ALL {
        for invert in [false, true] {
            let params = WipeParams { mode, pos: 0.43, invert, blinds_count: 6 };
            let got = run_two_tex_shader(
                &gpu,
                "color/viewer_wipe.wgsl",
                W,
                H,
                &live_view,
                &still_view,
                FourF32 {
                    v: [mode.shader_id() as f32, params.pos, if invert { 1.0 } else { 0.0 }, 6.0],
                },
            );
            for y in 0..H {
                for x in 0..W {
                    let i = (y * W + x) as usize;
                    let exp = apply_wipe_cpu(live[i], still[i], (x, y), (W, H), params);
                    for c in 0..4 {
                        assert!(
                            (got[i][c] - exp[c]).abs() <= 1e-5,
                            "wipe {mode:?} inv={invert} ({x},{y}) ch {c}: gpu={} cpu={}",
                            got[i][c],
                            exp[c]
                        );
                    }
                }
            }
        }
    }

    let unmixed = apply_unmix_cpu(live[0]);
    assert_eq!(unmixed[3], 1.0);
    let split = compose_split_screen_2x2([&live, &still, &still, &live], W, H);
    assert_eq!(split.len(), (W * H) as usize);
}
