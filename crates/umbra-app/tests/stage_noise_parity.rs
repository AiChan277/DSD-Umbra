//! `VG-STG-002` (M6-01): GPU `shaders/common/noise.wgsl` vs CPU `umbra_stage::noise`
//! bit-exact `u32` hash and `f32 <= 1e-7` over 10,000 samples.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::memory::MemPool;
use umbra_gpu::shader_lib;
use umbra_stage::noise;

#[test]
fn stage_vg_stg_002_noise_gpu_matches_cpu_10k_samples() {
    const N: usize = 10_000;
    let shaders_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let noise_path = shaders_root.join("common/noise.wgsl");
    let noise_wgsl = shader_lib::preprocess(&shaders_root, &noise_path).expect("preprocess noise");

    let src = format!(
        r#"{noise_wgsl}

struct OutSample {{
    hash_v: u32,
    vnoise: f32,
    fbm_v: f32,
    pad: f32,
}};

@group(0) @binding(0) var<storage, read_write> out_buf: array<OutSample>;
@group(0) @binding(1) var<storage, read> t_buf: array<f32>;

@compute @workgroup_size(64, 1, 1)
fn cs_main(@builtin(global_invocation_id) id: vec3u) {{
    let i = id.x;
    if (i >= {N}u) {{ return; }}
    let t = t_buf[i];
    out_buf[i] = OutSample(
        hash_u32(i * 17u + 3u),
        value_noise(t, 42u),
        fbm(t, 4u, 7u),
        0.0
    );
}}
"#
    );

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let module = gpu.device().create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("vg-stg-002-noise"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pipeline = gpu.device().create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("vg-stg-002-pipe"),
        layout: None,
        module: &module,
        entry_point: Some("cs_main"),
        compilation_options: Default::default(),
        cache: None,
    });

    let byte_len = (N * 16) as u64;
    let out_buf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("vg-stg-002-out"),
            size: byte_len,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        },
    );
    let read_buf = gpu.alloc_buffer(
        MemPool::Staging,
        &wgpu::BufferDescriptor {
            label: Some("vg-stg-002-read"),
            size: byte_len,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    let t_vals: Vec<f32> = (0..N).map(|i| i as f32 * 0.0371 - 12.5).collect();
    let t_buf = gpu.alloc_buffer(
        MemPool::RenderGraph,
        &wgpu::BufferDescriptor {
            label: Some("vg-stg-002-t"),
            size: (N * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        },
    );
    gpu.queue().write_buffer(&t_buf, 0, bytemuck::cast_slice(&t_vals));
    let bg = gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vg-stg-002-bg"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: out_buf.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: t_buf.as_entire_binding() },
        ],
    });

    let mut enc = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bg, &[]);
        pass.dispatch_workgroups((N as u32).div_ceil(64), 1, 1);
    }
    enc.copy_buffer_to_buffer(&out_buf, 0, &read_buf, 0, byte_len);
    gpu.queue().submit([enc.finish()]);

    let slice = read_buf.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = gpu.device().poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
    rx.recv().expect("map recv").expect("map ok");

    let data = slice.get_mapped_range().expect("map range");
    let words: &[u32] = bytemuck::cast_slice(&data);
    let mut max_vn = 0.0_f32;
    let mut max_fbm = 0.0_f32;
    for i in 0..N {
        let base = i * 4;
        let gpu_h = words[base];
        let gpu_vn = f32::from_bits(words[base + 1]);
        let gpu_fbm = f32::from_bits(words[base + 2]);
        let t = i as f32 * 0.0371 - 12.5;
        let cpu_h = noise::hash_u32(i as u32 * 17 + 3);
        let cpu_vn = noise::value_noise(t, 42);
        let cpu_fbm = noise::fbm(t, 4, 7);
        assert_eq!(gpu_h, cpu_h, "VG-STG-002 hash mismatch at {i}");
        let e_vn = (gpu_vn - cpu_vn).abs();
        if e_vn > 1e-7 {
            panic!(
                "VG-STG-002 value_noise mismatch at i={i} t={t}: gpu={gpu_vn} cpu={cpu_vn} err={e_vn}"
            );
        }
        max_vn = max_vn.max(e_vn);
        max_fbm = max_fbm.max((gpu_fbm - cpu_fbm).abs());
    }
    assert!(max_vn <= 1e-7, "VG-STG-002 value_noise max err {max_vn} > 1e-7");
    assert!(max_fbm <= 1e-7, "VG-STG-002 fbm max err {max_fbm} > 1e-7");
}
