//! M4-10 acceptance test (`VG-CLR-007`): GPU `scopes/scope_accumulate.wgsl` vs CPU
//! `umbra_color::scopes::accumulate_cpu` — **bin-exact** on 75% SMPTE bars across all five scopes.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use bytemuck::{Pod, Zeroable};
use umbra_color::luma::BT709;
use umbra_color::scopes::{ScopeKind, accumulate_cpu, smpte_bars_75};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::memory::MemPool;
use umbra_gpu::shader_lib;
use umbra_gpu::wgpu;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScopeUniform {
    a: [f32; 4],
    luma_k: [f32; 4],
}

#[test]
fn vg_clr_007_scopes_smpte_bars_bin_exact() {
    const W: u32 = 640;
    const H: u32 = 360;
    let bars = smpte_bars_75(W, H);

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let device = gpu.device();
    let queue = gpu.queue();
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("vg_clr_007_src"),
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &src_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&bars),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = src_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vg_clr_007_bgl"),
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
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vg_clr_007_pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let wgsl =
        shader_lib::preprocess(&shaders_dir, &shaders_dir.join("scopes/scope_accumulate.wgsl"))
            .expect("load shader");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scope_accumulate"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });

    for (kind, zoom) in [
        (ScopeKind::Waveform, 1.0_f32),
        (ScopeKind::Parade, 1.0),
        (ScopeKind::Vectorscope, 1.0),
        (ScopeKind::Vectorscope, 2.0),
        (ScopeKind::Histogram, 1.0),
        (ScopeKind::Cie1931, 1.0),
    ] {
        let (bw, bh, planes) = kind.default_dims();
        let cpu = accumulate_cpu(kind, (W, H), &bars, (bw, bh), zoom, BT709);
        let bytes = (planes * bw * bh * 4) as u64;
        let bins = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("bins"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let read = gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("read"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let u = ScopeUniform {
            a: [bw as f32, bh as f32, zoom, 0.0],
            luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        };
        let ubuf = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("uni"),
                size: std::mem::size_of::<ScopeUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&u));
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry { binding: 1, resource: bins.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: ubuf.as_entire_binding() },
            ],
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(kind.entry_point()),
            layout: Some(&pl),
            module: &module,
            entry_point: Some(kind.entry_point()),
            compilation_options: Default::default(),
            cache: None,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.clear_buffer(&bins, 0, None);
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(W.div_ceil(16), H.div_ceil(16), 1);
        }
        enc.copy_buffer_to_buffer(&bins, 0, &read, 0, bytes);
        queue.submit([enc.finish()]);
        let slice = read.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("recv").expect("map");
        let data = slice.get_mapped_range().expect("map range");
        let gpu_bins: &[u32] = bytemuck::cast_slice(&data);
        assert_eq!(gpu_bins, cpu.as_slice(), "VG-CLR-007 {kind:?} zoom={zoom} mismatch");
        drop(data);
        read.unmap();
    }
}
