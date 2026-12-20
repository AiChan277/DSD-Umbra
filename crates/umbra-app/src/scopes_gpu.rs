//! GPU scopes runner and `--scope-bench` (`SPEC_COLOR_PAGE.md` §11, `VG-CLR-008`, M4-10).

use std::path::Path;
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use umbra_color::luma::BT709;
use umbra_color::scopes::{ScopeKind, smpte_bars_75};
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

#[derive(Debug, Clone)]
pub struct ScopeBenchReport {
    pub adapter: String,
    pub backend: String,
    pub is_integrated: bool,
    pub frames: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub used_timestamp_query: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ResolveUniform {
    a: [f32; 4],
    b: [f32; 4],
}

/// Run all five scopes (`cs_clear` + accumulate + `scope_resolve.wgsl`) at `1920x1080` for
/// `seconds` seconds (60 Hz target, `VG-CLR-008 <= 2.0 ms`).
pub fn run_scope_bench(
    seconds: u64,
    gpu_cfg: &GpuConfig,
    shaders_dir: &Path,
) -> anyhow::Result<ScopeBenchReport> {
    const W: u32 = 1920;
    const H: u32 = 1080;
    let gpu = GpuDevice::new(gpu_cfg)?;
    let device = gpu.device();
    let queue = gpu.queue();
    let wgsl =
        shader_lib::preprocess(shaders_dir, &shaders_dir.join("scopes/scope_accumulate.wgsl"))?;
    let resolve_wgsl =
        shader_lib::preprocess(shaders_dir, &shaders_dir.join("scopes/scope_resolve.wgsl"))?;

    let bars = smpte_bars_75(W, H);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("scope-bench-src"),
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
        label: Some("scope-bgl"),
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
        label: Some("scope-pl"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scope-accumulate"),
        source: wgpu::ShaderSource::Wgsl(wgsl.into()),
    });
    let resolve_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("scope-resolve"),
        source: wgpu::ShaderSource::Wgsl(resolve_wgsl.into()),
    });
    let resolve_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scope-resolve-bgl"),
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
    let resolve_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scope-resolve-pl"),
        bind_group_layouts: &[Some(&resolve_bgl)],
        immediate_size: 0,
    });
    let resolve_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("scope-resolve-pipe"),
        layout: Some(&resolve_pl),
        vertex: wgpu::VertexState {
            module: &resolve_module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &resolve_module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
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
    let clear_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_clear"),
        layout: Some(&pl),
        module: &module,
        entry_point: Some("cs_clear"),
        compilation_options: Default::default(),
        cache: None,
    });

    let storage_rw_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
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
        label: Some("scope-extra4-bgl"),
        entries: &[
            storage_rw_entry(0),
            storage_rw_entry(1),
            storage_rw_entry(2),
            storage_rw_entry(3),
        ],
    });
    let all_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("scope-all-pl"),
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
    let accum_all_pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cs_accumulate_all"),
        layout: Some(&all_pl),
        module: &module,
        entry_point: Some("cs_accumulate_all"),
        compilation_options: Default::default(),
        cache: None,
    });

    let mut bin_bufs = Vec::with_capacity(5);
    let mut resolve_bgs = Vec::with_capacity(5);
    let mut resolve_targets = Vec::with_capacity(5);
    let (ww, wh, _) = ScopeKind::Waveform.default_dims();
    let (pw, ph, _) = ScopeKind::Parade.default_dims();
    let (vw, vh, _) = ScopeKind::Vectorscope.default_dims();
    let (hw, _, _) = ScopeKind::Histogram.default_dims();
    let (cw, ch, _) = ScopeKind::Cie1931.default_dims();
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
            label: Some("scope-all-uni"),
            size: std::mem::size_of::<ScopeUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    queue.write_buffer(&all_ubuf, 0, bytemuck::bytes_of(&all_u));

    for kind in ScopeKind::ALL {
        let (bw, bh, planes) = kind.default_dims();
        let words = planes * bw * bh;
        let bytes = u64::from(words) * 4;
        let bins = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some(kind.label()),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let ru = ResolveUniform {
            a: [bw as f32, bh as f32, planes as f32, 1.0],
            b: [(W * H) as f32 / (bw as f32).max(1.0), 1.0, 1.0, 0.0],
        };
        let rubuf = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("scope-res-uni"),
                size: std::mem::size_of::<ResolveUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        queue.write_buffer(&rubuf, 0, bytemuck::bytes_of(&ru));
        let rbg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scope-res-bg"),
            layout: &resolve_bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: bins.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: rubuf.as_entire_binding() },
            ],
        });
        let target_tex = gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("scope-trace-target"),
                size: wgpu::Extent3d { width: bw, height: bh, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
        bin_bufs.push(bins);
        resolve_bgs.push(rbg);
        resolve_targets.push(target_view);
    }
    let all_g0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scope-all-g0"),
        layout: &bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&src_view),
            },
            wgpu::BindGroupEntry { binding: 1, resource: bin_bufs[0].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: all_ubuf.as_entire_binding() },
        ],
    });
    let all_g1 = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scope-all-g1"),
        layout: &bgl_extra4,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: bin_bufs[1].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: bin_bufs[2].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: bin_bufs[3].as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: bin_bufs[4].as_entire_binding() },
        ],
    });
    let _ = clear_pipe;

    let has_ts = gpu.enabled_features().contains(wgpu::Features::TIMESTAMP_QUERY);
    let ts_period_ns = f64::from(queue.get_timestamp_period());
    const TS_COUNT: u32 = 12; // [0..2] clear+accumulate compute, [2+2*i..4+2*i] 5 resolve passes
    let query_set = has_ts.then(|| {
        device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("scope-ts"),
            ty: wgpu::QueryType::Timestamp,
            count: TS_COUNT,
        })
    });
    let ts_bytes = u64::from(TS_COUNT) * 8;
    let ts_resolve = has_ts.then(|| {
        gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("scope-ts-resolve"),
                size: ts_bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            },
        )
    });
    let ts_read = has_ts.then(|| {
        gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("scope-ts-read"),
                size: ts_bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    });

    let deadline = Instant::now() + Duration::from_secs(seconds.max(1));
    let mut samples_ms = Vec::new();
    let dx = W.div_ceil(32);
    let dy = H.div_ceil(512);
    let mut last_accum_ms = 0.0_f64;
    let mut last_resolve_ms = 0.0_f64;
    let mut warmup_frames = 2_usize;

    while warmup_frames > 0 || Instant::now() < deadline {
        let is_warmup = warmup_frames > 0;
        if is_warmup {
            warmup_frames -= 1;
        }
        let frame_start = Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scope-bench-enc"),
        });
        {
            let ts_writes = query_set.as_ref().map(|qs| wgpu::ComputePassTimestampWrites {
                query_set: qs,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            });
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("scopes-clear-and-accumulate"),
                timestamp_writes: ts_writes,
            });
            pass.set_pipeline(&clear_all_pipe);
            pass.set_bind_group(0, &all_g0, &[]);
            pass.set_bind_group(1, &all_g1, &[]);
            pass.dispatch_workgroups(128, 1, 1);
            pass.set_pipeline(&accum_all_pipe);
            pass.set_bind_group(0, &all_g0, &[]);
            pass.set_bind_group(1, &all_g1, &[]);
            pass.dispatch_workgroups(dx, dy, 1);
        }
        for i in 0..5 {
            let base = (2 + i * 2) as u32;
            let ts_writes = query_set.as_ref().map(|qs| wgpu::RenderPassTimestampWrites {
                query_set: qs,
                beginning_of_pass_write_index: Some(base),
                end_of_pass_write_index: Some(base + 1),
            });
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scope-resolve"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &resolve_targets[i],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ts_writes,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&resolve_pipe);
            rpass.set_bind_group(0, &resolve_bgs[i], &[]);
            rpass.draw(0..3, 0..1);
        }
        if let (Some(qs), Some(res), Some(read)) = (&query_set, &ts_resolve, &ts_read) {
            enc.resolve_query_set(qs, 0..TS_COUNT, res, 0);
            enc.copy_buffer_to_buffer(res, 0, read, 0, ts_bytes);
        }
        queue.submit([enc.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        if let Some(read) = &ts_read {
            let slice = read.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            if rx.recv().ok().and_then(Result::ok).is_some() {
                let data = slice.get_mapped_range()?;
                let ticks: &[u64] = bytemuck::cast_slice(&data);
                let accum_ticks = ticks[1].saturating_sub(ticks[0]);
                let mut resolve_ticks = 0_u64;
                for pair in ticks[2..].as_chunks::<2>().0 {
                    resolve_ticks = resolve_ticks.saturating_add(pair[1].saturating_sub(pair[0]));
                }
                if !is_warmup {
                    last_accum_ms = (accum_ticks as f64 * ts_period_ns) / 1_000_000.0;
                    last_resolve_ms = (resolve_ticks as f64 * ts_period_ns) / 1_000_000.0;
                    samples_ms.push(last_accum_ms + last_resolve_ms);
                }
                drop(data);
                read.unmap();
            }
        } else if !is_warmup {
            samples_ms.push(frame_start.elapsed().as_secs_f64() * 1000.0);
        }
        if !is_warmup {
            let target_frame = Duration::from_micros(16_667);
            if let Some(rem) = target_frame.checked_sub(frame_start.elapsed()) {
                std::thread::sleep(rem);
            }
        }
    }

    samples_ms.sort_by(f64::total_cmp);
    eprintln!(
        "scope-bench breakdown (last frame): accum_ms={last_accum_ms:.3} resolve_ms={last_resolve_ms:.3}"
    );
    let n = samples_ms.len().max(1);
    let p50_ms = samples_ms[n / 2];
    let p95_ms = samples_ms[((n as f64 * 0.95).ceil() as usize).min(n - 1)];
    let max_ms = samples_ms[n - 1];
    Ok(ScopeBenchReport {
        adapter: gpu.info().name.clone(),
        backend: gpu.info().backend.to_string(),
        is_integrated: gpu.info().device_type == wgpu::DeviceType::IntegratedGpu,
        frames: samples_ms.len(),
        p50_ms,
        p95_ms,
        max_ms,
        used_timestamp_query: has_ts,
    })
}
