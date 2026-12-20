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
    dims0: [u32; 4],
    dims1: [u32; 4],
    dims2: [u32; 4],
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
            dims0: [0; 4],
            dims1: [0; 4],
            dims2: [0; 4],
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
            pass.dispatch_workgroups(W.div_ceil(64), H.div_ceil(256), 1);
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

    // Exercise workgroup cache collisions across all five scopes (bin-exact): build a 1024-color
    // palette whose bin coordinates stay away from integer boundaries so `1 ULP` FMA/rcp differences
    // never straddle a floor edge, then permute across adjacent pixels inside each 16x16 workgroup.
    let mut palette: Vec<[f32; 4]> = Vec::with_capacity(1024);
    let near_int = |v: f32| {
        let f = v.fract().abs();
        f < 0.02 || f > 0.98
    };
    let mut rng = 0x9E37_79B9_u32;
    while palette.len() < 1024 {
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            0.03 + 0.94 * ((rng >> 8) as f32 / ((1u32 << 24) as f32))
        };
        let rgb = [next(), next(), next()];
        let [_, cb, cr] = BT709.to_ycbcr(rgb);
        let vx = (cb + 0.5) * 511.0;
        let vy = (0.5 - cr) * 511.0;
        let x_xyz = 0.412_390_8 * rgb[0] + 0.357_584_3 * rgb[1] + 0.180_480_8 * rgb[2];
        let y_xyz = 0.212_639 * rgb[0] + 0.715_168_7 * rgb[1] + 0.072_192_3 * rgb[2];
        let z_xyz = 0.019_330_8 * rgb[0] + 0.119_194_8 * rgb[1] + 0.950_532_2 * rgb[2];
        let s = x_xyz + y_xyz + z_xyz;
        let cx = (x_xyz / s) / 0.8 * 511.0;
        let cy = (1.0 - (y_xyz / s) / 0.9) * 511.0;
        let yv = BT709.luma(rgb);
        if near_int(vx)
            || near_int(vy)
            || near_int(cx)
            || near_int(cy)
            || near_int((1.0 - rgb[0]) * 511.0)
            || near_int((1.0 - rgb[1]) * 511.0)
            || near_int((1.0 - rgb[2]) * 511.0)
            || near_int((1.0 - yv) * 511.0)
            || near_int(rgb[0] * 1023.0)
            || near_int(rgb[1] * 1023.0)
            || near_int(rgb[2] * 1023.0)
            || near_int(yv * 1023.0)
        {
            continue;
        }
        palette.push([rgb[0], rgb[1], rgb[2], 1.0]);
    }
    let noisy: Vec<[f32; 4]> = (0..(W * H))
        .map(|i| {
            let x = i % W;
            let y = i / W;
            let idx = ((x.wrapping_mul(131) ^ y.wrapping_mul(97))
                .wrapping_add((x & 15) * 31 + (y & 15) * 19)) as usize
                % palette.len();
            palette[idx]
        })
        .collect();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &src_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&noisy),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let clear_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_clear"),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("cs_clear"),
        compilation_options: Default::default(),
        cache: None,
    });
    for kind in ScopeKind::ALL {
        let (bw, bh, planes) = kind.default_dims();
        let cpu = accumulate_cpu(kind, (W, H), &noisy, (bw, bh), 1.0, BT709);
        let words = planes * bw * bh;
        let bytes = u64::from(words) * 4;
        let bins = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("bins-noisy"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            },
        );
        let read = gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("read-noisy"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let u = ScopeUniform {
            a: [bw as f32, bh as f32, 1.0, 0.0],
            luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
            dims0: [0; 4],
            dims1: [0; 4],
            dims2: [0; 4],
        };
        let ubuf = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("uni-noisy"),
                size: std::mem::size_of::<ScopeUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&u));
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg-noisy"),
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
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&clear_pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(words.div_ceil(256), 1, 1);
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(W.div_ceil(64), H.div_ceil(256), 1);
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
        if gpu_bins != cpu.as_slice() {
            let gpu_sum: u64 = gpu_bins.iter().map(|&v| u64::from(v)).sum();
            let cpu_sum: u64 = cpu.iter().map(|&v| u64::from(v)).sum();
            let mut diffs = Vec::new();
            for (i, (&g, &c)) in gpu_bins.iter().zip(cpu.iter()).enumerate() {
                if g != c && diffs.len() < 12 {
                    diffs.push((i % bw as usize, i / bw as usize, g, c));
                }
            }
            panic!(
                "VG-CLR-007 noisy {kind:?} mismatch: gpu_sum={gpu_sum} cpu_sum={cpu_sum} sample_diffs={diffs:?}"
            );
        }
        drop(data);
        read.unmap();
    }

    // Verify fused `cs_spatial` (Waveform + Parade) and `cs_color` (Vectorscope + Histogram + CIE)
    // match CPU bin-exact across all five scopes on the collision image.
    let mut split_bufs = Vec::with_capacity(5);
    let mut split_reads = Vec::with_capacity(5);
    let mut split_words = Vec::with_capacity(5);
    let mut split_bgs = Vec::with_capacity(5);
    let (ww, wh, _) = ScopeKind::Waveform.default_dims();
    let (pw, ph, _) = ScopeKind::Parade.default_dims();
    let (vw, vh, _) = ScopeKind::Vectorscope.default_dims();
    let (hw, _, _) = ScopeKind::Histogram.default_dims();
    let (cw, ch, _) = ScopeKind::Cie1931.default_dims();
    let spatial_u = ScopeUniform {
        a: [ww as f32, wh as f32, 1.0, 0.0],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        dims0: [ww, wh, pw, ph],
        dims1: [0; 4],
        dims2: [0; 4],
    };
    let color_u = ScopeUniform {
        a: [vw as f32, vh as f32, 1.0, 0.0],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        dims0: [vw, vh, hw, cw],
        dims1: [ch, 0, 0, 0],
        dims2: [0; 4],
    };
    let spatial_ubuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("uni-spatial"),
            size: std::mem::size_of::<ScopeUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&spatial_ubuf, 0, bytemuck::bytes_of(&spatial_u));
    let color_ubuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("uni-color"),
            size: std::mem::size_of::<ScopeUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&color_ubuf, 0, bytemuck::bytes_of(&color_u));

    for kind in ScopeKind::ALL {
        let (bw, bh, planes) = kind.default_dims();
        let words = planes * bw * bh;
        let bytes = u64::from(words) * 4;
        let buf = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("bins-fused"),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            },
        );
        let rbuf = gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("read-fused"),
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let uref = match kind {
            ScopeKind::Waveform | ScopeKind::Parade => &spatial_ubuf,
            _ => &color_ubuf,
        };
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg-fused"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                },
                wgpu::BindGroupEntry { binding: 1, resource: buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: uref.as_entire_binding() },
            ],
        });
        split_bufs.push(buf);
        split_reads.push(rbuf);
        split_words.push(words);
        split_bgs.push(bg);
    }

    let bgl_extra1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("extra1-bgl"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });
    let bgl_extra2 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("extra2-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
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
        ],
    });
    let spatial_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("spatial-pl"),
        bind_group_layouts: &[Some(&bgl), Some(&bgl_extra1)],
        immediate_size: 0,
    });
    let color_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("color-pl"),
        bind_group_layouts: &[Some(&bgl), Some(&bgl_extra2)],
        immediate_size: 0,
    });
    let spatial_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_spatial"),
        layout: Some(&spatial_pl),
        module: &module,
        entry_point: Some("cs_spatial"),
        compilation_options: Default::default(),
        cache: None,
    });
    let color_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_color"),
        layout: Some(&color_pl),
        module: &module,
        entry_point: Some("cs_color"),
        compilation_options: Default::default(),
        cache: None,
    });
    let spatial_g1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("spatial-g1"),
        layout: &bgl_extra1,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: split_bufs[1].as_entire_binding(),
        }],
    });
    let color_g1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("color-g1"),
        layout: &bgl_extra2,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: split_bufs[3].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: split_bufs[4].as_entire_binding() },
        ],
    });

    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&clear_pipe);
        for i in 0..5 {
            pass.set_bind_group(0, &split_bgs[i], &[]);
            pass.dispatch_workgroups(split_words[i].div_ceil(256).min(128), 1, 1);
        }
    }
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&spatial_pipe);
        pass.set_bind_group(0, &split_bgs[0], &[]);
        pass.set_bind_group(1, &spatial_g1, &[]);
        pass.dispatch_workgroups(W.div_ceil(64), H.div_ceil(256), 1);
        pass.set_pipeline(&color_pipe);
        pass.set_bind_group(0, &split_bgs[2], &[]);
        pass.set_bind_group(1, &color_g1, &[]);
        pass.dispatch_workgroups(W.div_ceil(64), H.div_ceil(256), 1);
    }
    for i in 0..5 {
        enc.copy_buffer_to_buffer(
            &split_bufs[i],
            0,
            &split_reads[i],
            0,
            u64::from(split_words[i]) * 4,
        );
    }
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    for (idx, kind) in ScopeKind::ALL.iter().enumerate() {
        let (bw, bh, _) = kind.default_dims();
        let cpu = accumulate_cpu(*kind, (W, H), &noisy, (bw, bh), 1.0, BT709);
        let slice = split_reads[idx].slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("recv").expect("map");
        let data = slice.get_mapped_range().expect("map range");
        let gpu_bins: &[u32] = bytemuck::cast_slice(&data);
        if gpu_bins != cpu.as_slice() {
            let gpu_sum: u64 = gpu_bins.iter().map(|&v| u64::from(v)).sum();
            let cpu_sum: u64 = cpu.iter().map(|&v| u64::from(v)).sum();
            let mut diffs = Vec::new();
            for (i, (&g, &c)) in gpu_bins.iter().zip(cpu.iter()).enumerate() {
                if g != c && diffs.len() < 12 {
                    diffs.push((i, g, c));
                }
            }
            panic!(
                "VG-CLR-007 fused {kind:?} mismatch: gpu_sum={gpu_sum} cpu_sum={cpu_sum} sample_diffs={diffs:?}"
            );
        }
        drop(data);
        split_reads[idx].unmap();
    }

    // Verify `cs_clear_5` + `cs_accumulate_all` (single read pass across 5 buffers) is bin-exact.
    let bgl_rw = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let bgl_extra4 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("extra4-bgl"),
        entries: &[bgl_rw(0), bgl_rw(1), bgl_rw(2), bgl_rw(3)],
    });
    let all_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("all-pl"),
        bind_group_layouts: &[Some(&bgl), Some(&bgl_extra4)],
        immediate_size: 0,
    });
    let clear_all_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_clear_5"),
        layout: Some(&all_pl),
        module: &module,
        entry_point: Some("cs_clear_5"),
        compilation_options: Default::default(),
        cache: None,
    });
    let all_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_accumulate_all"),
        layout: Some(&all_pl),
        module: &module,
        entry_point: Some("cs_accumulate_all"),
        compilation_options: Default::default(),
        cache: None,
    });
    let all_u = ScopeUniform {
        a: [ww as f32, wh as f32, 1.0, 0.0],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        dims0: [ww, wh, pw, ph],
        dims1: [vw, vh, hw, cw],
        dims2: [ch, 0, 0, 0],
    };
    let all_ubuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("uni-all-5"),
            size: std::mem::size_of::<ScopeUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&all_ubuf, 0, bytemuck::bytes_of(&all_u));
    let all_g0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("all-g0"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&src_view),
            },
            wgpu::BindGroupEntry { binding: 1, resource: split_bufs[0].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: all_ubuf.as_entire_binding() },
        ],
    });
    let all_g1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("all-g1"),
        layout: &bgl_extra4,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: split_bufs[1].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: split_bufs[2].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: split_bufs[3].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: split_bufs[4].as_entire_binding() },
        ],
    });
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&clear_all_pipe);
        pass.set_bind_group(0, &all_g0, &[]);
        pass.set_bind_group(1, &all_g1, &[]);
        pass.dispatch_workgroups(128, 1, 1);
    }
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&all_pipe);
        pass.set_bind_group(0, &all_g0, &[]);
        pass.set_bind_group(1, &all_g1, &[]);
        pass.dispatch_workgroups(W.div_ceil(64), H.div_ceil(256), 1);
    }
    for i in 0..5 {
        enc.copy_buffer_to_buffer(
            &split_bufs[i],
            0,
            &split_reads[i],
            0,
            u64::from(split_words[i]) * 4,
        );
    }
    queue.submit([enc.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    for (idx, kind) in ScopeKind::ALL.iter().enumerate() {
        let (bw, bh, _) = kind.default_dims();
        let cpu = accumulate_cpu(*kind, (W, H), &noisy, (bw, bh), 1.0, BT709);
        let slice = split_reads[idx].slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().expect("recv").expect("map");
        let data = slice.get_mapped_range().expect("map range");
        let gpu_bins: &[u32] = bytemuck::cast_slice(&data);
        assert_eq!(gpu_bins, cpu.as_slice(), "VG-CLR-007 cs_accumulate_all {kind:?} mismatch");
        drop(data);
        split_reads[idx].unmap();
    }
}

#[test]
fn vg_clr_007_scope_resolve_matches_phosphor_curve() {
    #[repr(C)]
    #[derive(Clone, Copy, Pod, Zeroable)]
    struct ResolveUniform {
        a: [f32; 4],
        b: [f32; 4],
    }
    const W: u32 = 8;
    const H: u32 = 8;
    let mut counts = vec![0u32; (4 * W * H) as usize];
    // Put known bin hits across 4 planes at (2, 3).
    counts[(3 * W + 2) as usize] = 40;
    counts[(W * H + 3 * W + 2) as usize] = 10;
    let max_exp = 100.0_f32;
    let gain = 1.5_f32;
    let bright = 1.0_f32;

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let device = gpu.device();
    let queue = gpu.queue();
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let wgsl = shader_lib::preprocess(&shaders_dir, &shaders_dir.join("scopes/scope_resolve.wgsl"))
        .expect("load resolve shader");
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scope_resolve"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("res-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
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
        label: Some("res-pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("res-pipe"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    let cbuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("res-counts"),
            size: (counts.len() * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&cbuf, 0, bytemuck::cast_slice(&counts));
    let u = ResolveUniform { a: [W as f32, H as f32, 4.0, gain], b: [max_exp, 1.0, bright, 0.0] };
    let ubuf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("res-uni"),
            size: std::mem::size_of::<ResolveUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&u));
    let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("res-bg"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: cbuf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: ubuf.as_entire_binding() },
        ],
    });
    let target = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("res-dst"),
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        },
    );
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let read_row_bytes = 256u32;
    let read = gpu.alloc_buffer(
        MemPool::Staging,
        &wgpu::BufferDescriptor {
            label: Some("res-read"),
            size: u64::from(read_row_bytes * H),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("res-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&pipe);
        rpass.set_bind_group(0, &bg, &[]);
        rpass.draw(0..3, 0..1);
    }
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(read_row_bytes),
                rows_per_image: Some(H),
            },
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    queue.submit([enc.finish()]);
    let slice = read.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().expect("recv").expect("map");
    let data = slice.get_mapped_range().expect("map range");
    let off = (3 * read_row_bytes as usize) + (2 * 16);
    let px: &[f32] = bytemuck::cast_slice(&data[off..off + 16]);
    let i0 = umbra_color::scopes::phosphor_intensity(40, gain, max_exp);
    let i1 = umbra_color::scopes::phosphor_intensity(10, gain, max_exp);
    let expected = [
        (i0 * 1.0 + i1 * 0.3).clamp(0.0, 1.0),
        (i0 * 0.25 + i1 * 1.0).clamp(0.0, 1.0),
        (i0 * 0.2 + i1 * 0.3).clamp(0.0, 1.0),
    ];
    for c in 0..3 {
        assert!(
            (px[c] - expected[c]).abs() <= 1e-5,
            "resolve ch={c}: {} vs {}",
            px[c],
            expected[c]
        );
    }
    drop(data);
    read.unmap();
}
