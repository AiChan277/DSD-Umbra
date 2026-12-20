//! M4-07 acceptance test: GPU `color/log_wheels.wgsl` vs CPU `umbra_color::log_wheels`
//! (`<= 1e-5` across default and custom Low/High Range + Low/High Soft).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::log_wheels;
use umbra_core::color_graph::LogWheels;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LogUniform {
    shadow: [f32; 4],
    midtone: [f32; 4],
    highlight: [f32; 4],
    offset: [f32; 4],
    ranges: [f32; 4],
    soft: [f32; 4],
}

#[test]
fn m4_07_log_wheels_gpu_matches_cpu_parity() {
    const W: u32 = 64;
    const H: u32 = 64;
    let mut seed = 0x1067_0007_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / ((1u32 << 24) as f32)
    };
    let src_rgba: Vec<[f32; 4]> = (0..(W * H))
        .map(|_| [-0.05 + rnd() * 1.15, -0.05 + rnd() * 1.15, -0.05 + rnd() * 1.15, 1.0])
        .collect();

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_07_src"),
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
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
            texture: &src_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&src_rgba),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let mut max_err = 0.0_f32;
    for k in 0..64 {
        let l = LogWheels {
            shadow: [(rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2],
            midtone: [(rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2],
            highlight: [(rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2],
            offset: [(rnd() - 0.5) * 0.1, (rnd() - 0.5) * 0.1, (rnd() - 0.5) * 0.1],
            low_range: 0.15 + rnd() * 0.3,
            high_range: 0.5 + rnd() * 0.35,
            low_soft: if k % 2 == 0 { 0.0 } else { 0.05 + rnd() * 0.25 },
            high_soft: if k % 2 == 0 { 0.0 } else { 0.05 + rnd() * 0.25 },
        };
        let contrast = 0.7 + rnd() * 0.8;
        let pivot = 0.25 + rnd() * 0.5;
        let u = LogUniform {
            shadow: [l.shadow[0], l.shadow[1], l.shadow[2], 0.0],
            midtone: [l.midtone[0], l.midtone[1], l.midtone[2], 0.0],
            highlight: [l.highlight[0], l.highlight[1], l.highlight[2], 0.0],
            offset: [l.offset[0], l.offset[1], l.offset[2], 0.0],
            ranges: [l.low_range, l.high_range, contrast, pivot],
            soft: [l.low_soft, l.high_soft, 0.0, 0.0],
        };
        let mut graph = RenderGraph::new();
        let dst = graph.create_image(ImageDesc::rgba32f(W, H, "m4_07_dst")).expect("dst");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("log_{k}"),
                shader_path: "color/log_wheels.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::ExternalSampledView(Arc::clone(&src_view)),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(dst),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                    },
                ],
            })
            .expect("pass");
        pool.begin_frame();
        let gpu_px = graph
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst)
            .expect("readback");
        pool.end_frame();
        for (i, &g) in gpu_px.iter().enumerate() {
            let cpu = log_wheels::apply(
                &l,
                [src_rgba[i][0], src_rgba[i][1], src_rgba[i][2]],
                contrast,
                pivot,
            );
            for c in 0..3 {
                let err = (g[c] - cpu[c]).abs();
                if err > max_err {
                    max_err = err;
                }
            }
        }
    }
    assert!(max_err <= 1e-5, "M4-07 log_wheels max err {max_err} > 1e-5");
}
