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
}

#[derive(Debug, Clone)]
pub struct ScopeBenchReport {
    pub adapter: String,
    pub backend: String,
    pub frames: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    pub used_timestamp_query: bool,
}

/// Run all five scopes at `1920x1080` for `seconds` seconds (60 Hz target, `VG-CLR-008 <= 2.0 ms`).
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

    let mut pipelines = Vec::with_capacity(5);
    let mut bin_bufs = Vec::with_capacity(5);
    let mut bind_groups = Vec::with_capacity(5);
    for kind in ScopeKind::ALL {
        let (bw, bh, planes) = kind.default_dims();
        let bytes = (planes * bw * bh * 4) as u64;
        let bins = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some(kind.label()),
                size: bytes,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        let u = ScopeUniform {
            a: [bw as f32, bh as f32, 1.0, 0.0],
            luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        };
        let ubuf = gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("scope-uni"),
                size: std::mem::size_of::<ScopeUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        );
        queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&u));
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scope-bg"),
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
        pipelines.push(pipe);
        bin_bufs.push(bins);
        bind_groups.push(bg);
    }

    let has_ts = gpu.enabled_features().contains(wgpu::Features::TIMESTAMP_QUERY);
    let ts_period_ns = f64::from(queue.get_timestamp_period());
    let query_set = has_ts.then(|| {
        device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("scope-ts"),
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        })
    });
    let ts_resolve = has_ts.then(|| {
        gpu.alloc_buffer(
            MemPool::Staging,
            &wgpu::BufferDescriptor {
                label: Some("scope-ts-resolve"),
                size: 16,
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
                size: 16,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        )
    });

    let deadline = Instant::now() + Duration::from_secs(seconds.max(1));
    let mut samples_ms = Vec::new();
    let dx = W.div_ceil(16);
    let dy = H.div_ceil(16);

    while Instant::now() < deadline {
        let frame_start = Instant::now();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scope-bench-enc"),
        });
        for buf in &bin_bufs {
            enc.clear_buffer(buf, 0, None);
        }
        {
            let ts_writes = query_set.as_ref().map(|qs| wgpu::ComputePassTimestampWrites {
                query_set: qs,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: Some(1),
            });
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("scopes-all-five"),
                timestamp_writes: ts_writes,
            });
            for i in 0..5 {
                pass.set_pipeline(&pipelines[i]);
                pass.set_bind_group(0, &bind_groups[i], &[]);
                pass.dispatch_workgroups(dx, dy, 1);
            }
        }
        if let (Some(qs), Some(res), Some(read)) = (&query_set, &ts_resolve, &ts_read) {
            enc.resolve_query_set(qs, 0..2, res, 0);
            enc.copy_buffer_to_buffer(res, 0, read, 0, 16);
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
                let ns = ticks[1].saturating_sub(ticks[0]) as f64 * ts_period_ns;
                samples_ms.push(ns / 1_000_000.0);
                drop(data);
                read.unmap();
            }
        } else {
            samples_ms.push(frame_start.elapsed().as_secs_f64() * 1000.0);
        }
        let target_frame = Duration::from_micros(16_667);
        if let Some(rem) = target_frame.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(rem);
        }
    }

    samples_ms.sort_by(f64::total_cmp);
    let n = samples_ms.len().max(1);
    let p50_ms = samples_ms[n / 2];
    let p95_ms = samples_ms[((n as f64 * 0.95).ceil() as usize).min(n - 1)];
    let max_ms = samples_ms[n - 1];
    Ok(ScopeBenchReport {
        adapter: gpu.info().name.clone(),
        backend: gpu.info().backend.to_string(),
        frames: samples_ms.len(),
        p50_ms,
        p95_ms,
        max_ms,
        used_timestamp_query: has_ts,
    })
}
