//! M4-09 acceptance test: GPU `color/curves.wgsl` vs CPU `umbra_color::curves` (`<= 1e-5`).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::curves::{CURVE_LUT_HEIGHT, CURVE_LUT_WIDTH, apply_from_lut, bake_curves_lut};
use umbra_color::luma::BT709;
use umbra_core::color_graph::Curves;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CurveUniform {
    intensity: [f32; 4],
    luma_k: [f32; 4],
    misc: [f32; 4],
}

#[test]
fn m4_09_curves_gpu_matches_cpu_parity() {
    const W: u32 = 64;
    const H: u32 = 64;
    let mut seed = 0x1049_0009_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / ((1u32 << 24) as f32)
    };
    let src_rgba: Vec<[f32; 4]> = (0..(W * H))
        .map(|i| {
            if i < 64 {
                // Out-of-range negatives & HDR > 1.0 to verify SPEC_COLOR 7.4.1 extrapolation.
                let v = -0.35 + (i as f32 / 63.0) * 2.10;
                [v, v * 0.9, v * 1.05, 1.0]
            } else {
                [rnd() * 1.1, rnd() * 1.1, rnd() * 1.1, 1.0]
            }
        })
        .collect();

    let curves = Curves {
        y: vec![[0.0, 0.0], [0.25, 0.18], [0.5, 0.56], [0.8, 0.88], [1.0, 1.0]],
        r: vec![[0.0, 0.0], [0.5, 0.54], [1.0, 1.0]],
        g: vec![[0.0, 0.0], [0.5, 0.49], [1.0, 1.0]],
        b: vec![[0.0, 0.0], [0.5, 0.46], [1.0, 1.0]],
        soft_clip_low: 0.08,
        soft_clip_high: 0.12,
        intensity: [90.0, 80.0, 85.0, 100.0],
        hue_vs_hue: vec![[0.0, 0.03], [0.33, -0.02], [0.66, 0.01]],
        hue_vs_sat: vec![[0.0, 1.25], [0.33, 0.85], [0.66, 1.1]],
        hue_vs_lum: vec![[0.0, 0.02], [0.5, -0.02]],
        lum_vs_sat: vec![[0.0, 0.6], [0.5, 1.1], [1.0, 0.7]],
        sat_vs_sat: vec![[0.0, 1.2], [0.5, 1.0], [1.0, 0.9]],
        sat_vs_lum: vec![[0.0, 0.0], [0.5, 0.03], [1.0, -0.02]],
        ..Curves::default()
    };
    let lut = bake_curves_lut(&curves);

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let upload = |label: &str, w: u32, h: u32, data: &[[f32; 4]]| {
        let tex = gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some(label),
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
        Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()))
    };
    let src_view = upload("m4_09_src", W, H, &src_rgba);
    let lut_view = upload("m4_09_lut", CURVE_LUT_WIDTH as u32, CURVE_LUT_HEIGHT as u32, &lut);

    let u = CurveUniform {
        intensity: [
            curves.intensity[0] / 100.0,
            curves.intensity[1] / 100.0,
            curves.intensity[2] / 100.0,
            curves.intensity[3] / 100.0,
        ],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        misc: [curves.soft_clip_low, curves.soft_clip_high, CURVE_LUT_WIDTH as f32, 0.0],
    };
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "m4_09_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "curves".to_owned(),
            shader_path: "color/curves.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::ExternalSampledView(src_view),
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
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView(lut_view),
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
        let cpu =
            apply_from_lut(&curves, &lut, [src_rgba[i][0], src_rgba[i][1], src_rgba[i][2]], BT709);
        for c in 0..3 {
            let err = (g[c] - cpu[c]).abs();
            if err > max_err {
                max_err = err;
            }
        }
    }
    assert!(max_err <= 1e-5, "M4-09 curves max err {max_err} > 1e-5");
}
