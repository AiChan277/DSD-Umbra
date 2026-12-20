//! M4-05 acceptance test (`VG-CLR-005`): GPU `color/lut3d.wgsl` tetrahedral interpolation
//! vs C++ `CubeLut::apply_tetrahedral` across 17/33/65 cubes (and 1D shaper) on `1_000_000` inputs,
//! max error <= 1e-5.

#![allow(clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use umbra_ffi::CubeLut;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

fn build_synthetic_cube(size_3d: u32, size_1d: u32) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "TITLE \"VG-CLR-005-{size_3d}\"");
    if size_1d >= 2 {
        let _ = writeln!(s, "LUT_1D_SIZE {size_1d}");
        let _ = writeln!(s, "LUT_1D_INPUT_RANGE 0.0 1.0");
    }
    let _ = writeln!(s, "LUT_3D_SIZE {size_3d}");
    let _ = writeln!(s, "LUT_3D_INPUT_RANGE 0.0 1.0");
    if size_1d >= 2 {
        let denom = (size_1d - 1) as f32;
        for i in 0..size_1d {
            let t = i as f32 / denom;
            let r = t.powf(0.85);
            let g = t.powf(0.95);
            let b = t.powf(1.05);
            let _ = writeln!(s, "{r:.7} {g:.7} {b:.7}");
        }
    }
    let denom = (size_3d - 1) as f32;
    for b in 0..size_3d {
        let bf = b as f32 / denom;
        for g in 0..size_3d {
            let gf = g as f32 / denom;
            for r in 0..size_3d {
                let rf = r as f32 / denom;
                // Smooth nonlinear colour warp with cross-channel coupling.
                let ro =
                    (rf * 0.92 + gf * 0.06 + bf * 0.02 + 0.04 * (gf * bf).sin()).clamp(0.0, 1.0);
                let go = (rf * 0.04 + gf * 0.90 + bf * 0.06 + 0.03 * (rf - bf)).clamp(0.0, 1.0);
                let bo = (rf * 0.03 + gf * 0.07 + bf * 0.90 - 0.02 * rf * gf).clamp(0.0, 1.0);
                let _ = writeln!(s, "{ro:.7} {go:.7} {bo:.7}");
            }
        }
    }
    s
}

fn pack_rgba32f(rgb: &[f32]) -> Vec<f32> {
    let n = rgb.len() / 3;
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        out.push(rgb[i * 3]);
        out.push(rgb[i * 3 + 1]);
        out.push(rgb[i * 3 + 2]);
        out.push(1.0);
    }
    out
}

#[test]
fn vg_clr_005_lut_tetrahedral_parity() {
    const W: u32 = 1000;
    const H: u32 = 1000;
    const N: usize = (W as usize) * (H as usize);

    let mut seed = 0x0107_3D65_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        // Include slight out-of-domain samples to exercise clamping identically.
        -0.05 + 1.10 * ((seed >> 8) as f32 / ((1u32 << 24) as f32))
    };
    let mut rgb_in = Vec::with_capacity(N * 3);
    let mut rgba_in = Vec::with_capacity(N * 4);
    for _ in 0..N {
        let (r, g, b) = (rnd(), rnd(), rnd());
        rgb_in.extend_from_slice(&[r, g, b]);
        rgba_in.extend_from_slice(&[r, g, b, 1.0]);
    }

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("vg_clr_005_src"),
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
        bytemuck::cast_slice(&rgba_in),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    for (size_3d, size_1d) in [(17u32, 0u32), (33u32, 0u32), (65u32, 64u32)] {
        let text = build_synthetic_cube(size_3d, size_1d);
        let lut = CubeLut::parse(&text).expect("parse synthetic .cube");
        let data = lut.export_data().expect("export cube data");

        let s3 = data.size_3d;
        let lut3_rgba = pack_rgba32f(&data.table_3d);
        let lut3_tex = gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("vg_clr_005_lut3d"),
                size: wgpu::Extent3d { width: s3, height: s3, depth_or_array_layers: s3 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &lut3_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&lut3_rgba),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(s3 * 16),
                rows_per_image: Some(s3),
            },
            wgpu::Extent3d { width: s3, height: s3, depth_or_array_layers: s3 },
        );
        let lut3_view = Arc::new(lut3_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D3),
            ..Default::default()
        }));

        let s1 = data.size_1d.max(2);
        let lut1_rgba = if data.table_1d.is_empty() {
            vec![0.0_f32, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
        } else {
            pack_rgba32f(&data.table_1d)
        };
        let lut1_tex = gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("vg_clr_005_lut1d"),
                size: wgpu::Extent3d { width: s1, height: 1, depth_or_array_layers: 1 },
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
                texture: &lut1_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&lut1_rgba),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(s1 * 16),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d { width: s1, height: 1, depth_or_array_layers: 1 },
        );
        let lut1_view = Arc::new(lut1_tex.create_view(&wgpu::TextureViewDescriptor::default()));

        let params: [f32; 16] = [
            data.size_3d as f32,
            data.size_1d as f32,
            0.0,
            0.0,
            data.shaper_min,
            data.shaper_max,
            1.0,
            0.0,
            data.domain_min,
            data.domain_min,
            data.domain_min,
            0.0,
            data.domain_max,
            data.domain_max,
            data.domain_max,
            0.0,
        ];
        let mut graph = RenderGraph::new();
        let dst = graph.create_image(ImageDesc::rgba32f(W, H, "vg_clr_005_dst")).expect("dst");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("lut3d_{size_3d}_{size_1d}"),
                shader_path: "color/lut3d.wgsl".to_owned(),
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
                        resource: BindingResourceDesc::Uniform(
                            bytemuck::bytes_of(&params).to_vec(),
                        ),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalSampledView3d(lut3_view),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 2,
                        resource: BindingResourceDesc::ExternalSampledView(lut1_view),
                    },
                ],
            })
            .expect("pass");

        pool.begin_frame();
        let gpu_px = graph
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst)
            .expect("readback");
        pool.end_frame();

        let mut max_err = 0.0_f32;
        for (i, &g) in gpu_px.iter().enumerate() {
            let cpu = lut.apply([rgb_in[i * 3], rgb_in[i * 3 + 1], rgb_in[i * 3 + 2]]);
            for c in 0..3 {
                let err = (g[c] - cpu[c]).abs();
                if err > max_err {
                    max_err = err;
                }
            }
        }
        assert!(
            max_err <= 1e-5,
            "VG-CLR-005 cube={size_3d} shaper={size_1d}: max err {max_err} > 1e-5"
        );
    }
}
