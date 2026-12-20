//! M4-08 acceptance test: GPU `color/hdr_wheels.wgsl` vs CPU `umbra_color::hdr_wheels` (`<= 1e-5`).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::hdr_wheels;
use umbra_color::luma::BT709;
use umbra_core::color_graph::HdrWheels;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrZoneUniform {
    a: [f32; 4],
    b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrUniform {
    zones: [HdrZoneUniform; 7],
    pivot: [f32; 4],
    luma_k: [f32; 4],
}

#[test]
fn m4_08_hdr_wheels_gpu_matches_cpu_parity() {
    const W: u32 = 64;
    const H: u32 = 64;
    let mut seed = 0x1048_0008_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / ((1u32 << 24) as f32)
    };
    let src_rgba: Vec<[f32; 4]> = (0..(W * H))
        .map(|_| {
            let e = 0.002 + rnd() * 6.0;
            [e * (0.6 + rnd() * 0.8), e * (0.6 + rnd() * 0.8), e * (0.6 + rnd() * 0.8), 1.0]
        })
        .collect();

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_08_src"),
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

    let mut h = HdrWheels::default();
    h.black.exposure_stops = -0.4;
    h.dark.exposure_stops = 0.25;
    h.shadow.chroma = [0.02, -0.01];
    h.light.exposure_stops = 0.3;
    h.highlight.saturation = 0.85;
    h.specular.exposure_stops = -0.5;
    h.global.exposure_stops = 0.15;
    h.zone_pivot_stops = 0.25;
    h.black_offset = 0.005;

    let zs = hdr_wheels::zones_array(&h);
    let u = HdrUniform {
        zones: std::array::from_fn(|i| HdrZoneUniform {
            a: [
                if zs[i].enabled { 1.0 } else { 0.0 },
                zs[i].range_stops,
                zs[i].falloff,
                zs[i].exposure_stops,
            ],
            b: [zs[i].chroma[0], zs[i].chroma[1], zs[i].saturation, 0.0],
        }),
        pivot: [h.zone_pivot_stops, h.black_offset, 0.0, 0.0],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
    };

    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "m4_08_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "hdr_wheels".to_owned(),
            shader_path: "color/hdr_wheels.wgsl".to_owned(),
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
    let gpu_px =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("readback");
    pool.end_frame();

    let mut max_err = 0.0_f32;
    for (i, &g) in gpu_px.iter().enumerate() {
        let cpu = hdr_wheels::apply(&h, [src_rgba[i][0], src_rgba[i][1], src_rgba[i][2]], BT709);
        for c in 0..3 {
            let err = (g[c] - cpu[c]).abs();
            if err > max_err {
                max_err = err;
            }
        }
    }
    assert!(max_err <= 1e-5, "M4-08 hdr_wheels max err {max_err} > 1e-5");
}
