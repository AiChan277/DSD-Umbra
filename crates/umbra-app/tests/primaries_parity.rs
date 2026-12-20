//! M4-06 acceptance test (`VG-CLR-003`): GPU `color/primaries.wgsl` vs CPU reference
//! over `4096` pixels x `256` random states (`<= 1e-5` abs), plus `color/primaries_extras.wgsl`
//! (Temp/Tint, Color Boost, RGB Mixer).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::luma::BT709;
use umbra_color::primaries;
use umbra_core::color_graph::{Primaries, RgbMixer, Rgby};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PrimariesUniform {
    lift: [f32; 4],
    gamma: [f32; 4],
    gain: [f32; 4],
    offset: [f32; 4],
    luma_k: [f32; 4],
    cphs: [f32; 4],
    misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ExtrasUniform {
    wb0: [f32; 4],
    wb1: [f32; 4],
    wb2: [f32; 4],
    mx0: [f32; 4],
    mx1: [f32; 4],
    mx2: [f32; 4],
    luma_k: [f32; 4],
    flags: [f32; 4],
}

#[test]
fn vg_clr_003_primaries_gpu_matches_cpu_parity() {
    const W: u32 = 64;
    const H: u32 = 64; // 4096 pixels
    const N: usize = (W as usize) * (H as usize);

    let mut seed = 0xC010_0003_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / ((1u32 << 24) as f32)
    };

    let mut src_rgba = Vec::with_capacity(N);
    for _ in 0..N {
        src_rgba.push([0.02 + rnd() * 1.15, 0.02 + rnd() * 1.15, 0.02 + rnd() * 1.15, 1.0]);
    }

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("vg_clr_003_src"),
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
    for state_idx in 0..256 {
        let p = Primaries {
            lift: Rgby {
                r: (rnd() - 0.5) * 0.4,
                g: (rnd() - 0.5) * 0.4,
                b: (rnd() - 0.5) * 0.4,
                y: (rnd() - 0.5) * 0.2,
            },
            gamma: Rgby {
                r: (rnd() - 0.5) * 0.6,
                g: (rnd() - 0.5) * 0.6,
                b: (rnd() - 0.5) * 0.6,
                y: (rnd() - 0.5) * 0.4,
            },
            gain: Rgby {
                r: 0.4 + rnd() * 1.8,
                g: 0.4 + rnd() * 1.8,
                b: 0.4 + rnd() * 1.8,
                y: 0.5 + rnd() * 1.2,
            },
            offset: [(rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2],
            contrast: 0.4 + rnd() * 1.5,
            pivot: 0.15 + rnd() * 0.7,
            saturation: rnd() * 100.0,
            hue: rnd() * 100.0,
            lum_mix: rnd() * 100.0,
            ..Primaries::default()
        };
        let u = PrimariesUniform {
            lift: [p.lift.r, p.lift.g, p.lift.b, p.lift.y],
            gamma: [p.gamma.r, p.gamma.g, p.gamma.b, p.gamma.y],
            gain: [p.gain.r, p.gain.g, p.gain.b, p.gain.y],
            offset: [p.offset[0], p.offset[1], p.offset[2], 0.0],
            luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
            cphs: [p.contrast, p.pivot, p.saturation, p.hue],
            misc: [p.lum_mix, 0.0, 0.0, 0.0],
        };
        let mut graph = RenderGraph::new();
        let dst = graph.create_image(ImageDesc::rgba32f(W, H, "vg_clr_003_dst")).expect("dst");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("prim_{state_idx}"),
                shader_path: "color/primaries.wgsl".to_owned(),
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
            let cpu = primaries::apply(&p, [src_rgba[i][0], src_rgba[i][1], src_rgba[i][2]], BT709);
            for c in 0..3 {
                let err = (g[c] - cpu[c]).abs();
                if err > max_err {
                    max_err = err;
                }
            }
        }
    }
    assert!(max_err <= 1e-5, "VG-CLR-003 primaries max err {max_err} > 1e-5");

    // Verify primaries_extras.wgsl (Temp/Tint, Color Boost, RGB Mixer).
    let wb = primaries::temp_tint_matrix(1200.0, 25.0);
    let mixer = RgbMixer {
        rows: [[0.9, 0.15, -0.05], [0.05, 0.9, 0.05], [-0.05, 0.1, 0.95]],
        preserve_luminance: true,
        monochrome: false,
    };
    let mx = primaries::rgb_mixer_matrix(&mixer);
    let eu = ExtrasUniform {
        wb0: [wb.row(0).x as f32, wb.row(0).y as f32, wb.row(0).z as f32, 0.0],
        wb1: [wb.row(1).x as f32, wb.row(1).y as f32, wb.row(1).z as f32, 0.0],
        wb2: [wb.row(2).x as f32, wb.row(2).y as f32, wb.row(2).z as f32, 0.0],
        mx0: [mx[0][0], mx[0][1], mx[0][2], 0.0],
        mx1: [mx[1][0], mx[1][1], mx[1][2], 0.0],
        mx2: [mx[2][0], mx[2][1], mx[2][2], 0.0],
        luma_k: [BT709.kr, BT709.kg, BT709.kb, 0.0],
        flags: [35.0, 1.0, 1.0, 0.0],
    };
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "extras_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "primaries_extras".to_owned(),
            shader_path: "color/primaries_extras.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&eu).to_vec()),
                },
            ],
        })
        .expect("pass");
    pool.begin_frame();
    let gpu_px =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("readback");
    pool.end_frame();

    let mut ex_err = 0.0_f32;
    for (i, &g) in gpu_px.iter().enumerate() {
        let mut c = [src_rgba[i][0], src_rgba[i][1], src_rgba[i][2]];
        c = primaries::apply_temp_tint(c, wb);
        c = primaries::apply_color_boost(c, 35.0, BT709);
        c = primaries::apply_rgb_mixer(&mixer, c);
        for ch in 0..3 {
            let err = (g[ch] - c[ch]).abs();
            if err > ex_err {
                ex_err = err;
            }
        }
    }
    assert!(ex_err <= 1e-5, "M4-06 primaries_extras max err {ex_err} > 1e-5");
}
