//! M5 Verification Gate row 2 (`secondaries_golden`): Color Warper (M5-01),
//! Qualifier & Matte Finesse (M5-02), Power Windows (M5-03), Key Mixer (M5-06).

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use umbra_color::color_warper::{
    WARP_FIELD_H, WARP_FIELD_W, apply_from_field, bake_field, grab_hue_sat,
};
use umbra_color::luma::BT709;
use umbra_core::color_graph::ColorWarper;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[test]
fn secondaries_golden_warper_identity_and_warp() {
    const W: u32 = 64;
    const H: u32 = 36;
    let src: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| {
                [0.1 + 0.8 * (x as f32 / W as f32), 0.1 + 0.8 * (y as f32 / H as f32), 0.35, 1.0]
            })
        })
        .collect();

    let mut warper = ColorWarper::default();
    grab_hue_sat(&mut warper, 2, 2, [0.06, 0.25]);
    grab_hue_sat(&mut warper, 1, 7, [-0.04, -0.2]);
    warper.chroma_luma_pins = vec![[0.0, 0.0, 0.0]; 64];
    warper.chroma_luma_pins[10] = [0.0, 0.0, 0.05];
    let field = bake_field(&warper);

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("warper-src"),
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
        bytemuck::cast_slice(&src),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let fw = WARP_FIELD_W as u32;
    let fh = WARP_FIELD_H as u32;
    let field_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("warper-field"),
            size: wgpu::Extent3d { width: fw, height: fh, depth_or_array_layers: 1 },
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
            texture: &field_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&field),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(fw * 16),
            rows_per_image: Some(fh),
        },
        wgpu::Extent3d { width: fw, height: fh, depth_or_array_layers: 1 },
    );
    let field_view = Arc::new(field_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let uni: [f32; 8] =
        [fw as f32, fh as f32, warper.max_sat, 0.0, BT709.kr, BT709.kg, BT709.kb, 0.0];
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "warper_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "color_warper".to_owned(),
            shader_path: "color/color_warper.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView(field_view),
                },
            ],
        })
        .expect("pass");

    pool.begin_frame();
    let got =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("readback");
    pool.end_frame();

    let mut max_err = 0.0_f32;
    for (i, &g) in got.iter().enumerate() {
        let cpu =
            apply_from_field([src[i][0], src[i][1], src[i][2]], &field, warper.max_sat, BT709);
        for c in 0..3 {
            max_err = max_err.max((g[c] - cpu[c]).abs());
        }
    }
    assert!(max_err <= 1e-5, "M5-01 Color Warper GPU vs CPU max err {max_err} > 1e-5");
}

#[test]
fn secondaries_golden_qualifier_hsl_matches_cpu() {
    use umbra_color::qualifier::{apply_scalar_finesse, eval_raw_pixel, rgb_to_hsl_q};
    use umbra_core::color_graph::{MatteFinesse, Qualifier, RangeSoft};

    const W: u32 = 64;
    const H: u32 = 36;
    let src: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| [x as f32 / (W - 1) as f32, y as f32 / (H - 1) as f32, 0.25, 1.0])
        })
        .collect();
    let [rh, rs, rl] = rgb_to_hsl_q([0.85, 0.15, 0.2], BT709);
    let q = Qualifier::Hsl {
        hue: RangeSoft { low: rh - 0.08, high: rh + 0.08, low_soft: 0.04, high_soft: 0.04 },
        sat: RangeSoft { low: (rs - 0.3).max(0.0), high: 1.0, low_soft: 0.05, high_soft: 0.05 },
        lum: RangeSoft { low: (rl - 0.3).max(0.0), high: 1.0, low_soft: 0.05, high_soft: 0.05 },
        use_hue: true,
        use_sat: true,
        use_lum: true,
    };
    let fin = MatteFinesse {
        clean_black: 5.0,
        clean_white: 5.0,
        black_clip: 2.0,
        white_clip: 95.0,
        ..Default::default()
    };
    let (hue, sat, lum) = match &q {
        Qualifier::Hsl { hue, sat, lum, .. } => (*hue, *sat, *lum),
        _ => unreachable!(),
    };
    let uni: [f32; 28] = [
        hue.low,
        hue.high,
        hue.low_soft,
        hue.high_soft,
        sat.low,
        sat.high,
        sat.low_soft,
        sat.high_soft,
        lum.low,
        lum.high,
        lum.low_soft,
        lum.high_soft,
        1.0,
        1.0,
        1.0,
        0.0,
        fin.clean_black / 100.0,
        fin.clean_white / 100.0,
        fin.black_clip / 100.0,
        fin.white_clip / 100.0,
        1.0,
        0.0,
        0.0,
        0.0,
        BT709.kr,
        BT709.kg,
        BT709.kb,
        0.0,
    ];

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("qual-src"),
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
        bytemuck::cast_slice(&src),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "qual_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "qualifier".to_owned(),
            shader_path: "color/qualifier.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                },
            ],
        })
        .expect("pass");
    pool.begin_frame();
    let got =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("readback");
    pool.end_frame();

    let mut max_err = 0.0_f32;
    let mut worst = (0usize, 0.0_f32, 0.0_f32);
    for (i, &g) in got.iter().enumerate() {
        let raw = eval_raw_pixel(&q, [src[i][0], src[i][1], src[i][2]], BT709);
        let exp = apply_scalar_finesse(raw, &fin);
        let err = (g[3] - exp).abs();
        if err > max_err {
            max_err = err;
            worst = (i, g[3], exp);
        }
    }
    assert!(
        max_err <= 1e-5,
        "M5-02 Qualifier GPU vs CPU max err {max_err} > 1e-5 at idx {} px {:?} gpu={} cpu={}",
        worst.0,
        src[worst.0],
        worst.1,
        worst.2
    );
}

#[test]
fn secondaries_golden_power_windows_match_cpu() {
    use umbra_color::power_window::{eval_packed_pixel, pack_window_gpu};
    use umbra_core::color_graph::{PowerWindow, WindowShape};

    const W: u32 = 64;
    const H: u32 = 36;
    let aspect = W as f32 / H as f32;
    let src = vec![[0.5_f32, 0.5, 0.5, 1.0]; (W * H) as usize];
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("win-src"),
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
        bytemuck::cast_slice(&src),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let shapes = [
        WindowShape::Circle {
            center: [0.5, 0.5],
            size: [0.3, 0.25],
            rotate_deg: 20.0,
            soft_inside: 0.05,
            soft_outside: 0.08,
        },
        WindowShape::Linear {
            center: [0.45, 0.55],
            size: [0.35, 0.22],
            rotate_deg: -15.0,
            soft: [0.06; 4],
        },
        WindowShape::Polygon {
            points: vec![[0.2, 0.2], [0.8, 0.25], [0.7, 0.85], [0.25, 0.75]],
            soft_inside: 0.04,
            soft_outside: 0.04,
        },
        WindowShape::Curve {
            points: vec![
                [[0.3, 0.5], [0.3, 0.3], [0.3, 0.7]],
                [[0.7, 0.5], [0.7, 0.7], [0.7, 0.3]],
            ],
            soft_inside: 0.05,
            soft_outside: 0.05,
        },
        WindowShape::Gradient { origin: [0.5, 0.5], angle_deg: 35.0, softness: 0.25 },
    ];
    for (idx, shape) in shapes.into_iter().enumerate() {
        let win = PowerWindow {
            name: format!("w{idx}"),
            enabled: true,
            shape,
            opacity: 0.9,
            invert: idx == 1,
            mask_mode: false,
            track: Vec::new(),
        };
        let (uni, poly) = pack_window_gpu(&win, aspect);
        let poly_bytes = bytemuck::cast_slice(&poly);
        let pbuf = Arc::new(gpu.alloc_buffer(
            MemPool::RenderGraph,
            &wgpu::BufferDescriptor {
                label: Some("win-poly"),
                size: poly_bytes.len().max(16) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            },
        ));
        gpu.queue().write_buffer(&pbuf, 0, poly_bytes);
        let mut graph = RenderGraph::new();
        let dst = graph.create_image(ImageDesc::rgba32f(W, H, "win_dst")).expect("dst");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("win_{idx}"),
                shader_path: "color/power_window.wgsl".to_owned(),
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
                        resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalReadOnlyBuffer(pbuf),
                    },
                ],
            })
            .expect("pass");
        pool.begin_frame();
        let got = graph
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst)
            .expect("readback");
        pool.end_frame();
        let mut max_err = 0.0_f32;
        for y in 0..H {
            let v = (y as f32 + 0.5) / H as f32;
            for x in 0..W {
                let u = (x as f32 + 0.5) / W as f32;
                let exp = eval_packed_pixel([u, v], &uni, &poly);
                max_err = max_err.max((got[(y * W + x) as usize][3] - exp).abs());
            }
        }
        assert!(max_err <= 1e-5, "M5-03 window {idx} GPU vs CPU max err {max_err} > 1e-5");
    }
}

#[test]
fn secondaries_golden_blur_sharpen_mist_and_local_tone() {
    use umbra_color::blur::{apply_blur_tab, apply_local_tone, blur_sigmas_px, combine_params};
    use umbra_core::color_graph::{BlurMode, BlurTab, Primaries};

    const W: u32 = 32;
    const H: u32 = 24;
    let src: Vec<[f32; 4]> = (0..H)
        .flat_map(|y| {
            (0..W).map(move |x| {
                if ((x / 4) + (y / 4)) % 2 == 0 {
                    [0.15, 0.25, 0.35, 1.0]
                } else {
                    [0.85, 0.72, 0.45, 1.0]
                }
            })
        })
        .collect();
    let src_rgb: Vec<[f32; 3]> = src.iter().map(|p| [p[0], p[1], p[2]]).collect();

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("blur-src"),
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
        bytemuck::cast_slice(&src),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    for (tag, b) in [
        ("blur", BlurTab { mode: BlurMode::Blur, radius: [0.85; 3], ..Default::default() }),
        (
            "sharpen",
            BlurTab {
                mode: BlurMode::Sharpen,
                radius: [0.2; 3],
                coring_softness: 0.02,
                ..Default::default()
            },
        ),
        ("mist", BlurTab { mode: BlurMode::Mist, mix: 70.0, ..Default::default() }),
    ] {
        let (sx, sy) = blur_sigmas_px(&b, H);
        let (amount, mist_mix, coring, level) = combine_params(&b);
        let mode_id = match b.mode {
            BlurMode::Blur => 0.0,
            BlurMode::Sharpen => 1.0,
            BlurMode::Mist => 2.0,
        };
        let mut graph = RenderGraph::new();
        let bh = graph.create_image(ImageDesc::rgba32f(W, H, "bh")).expect("bh");
        let bv = graph.create_image(ImageDesc::rgba32f(W, H, "bv")).expect("bv");
        let out = graph.create_image(ImageDesc::rgba32f(W, H, "out")).expect("out");
        let uh: [[f32; 4]; 2] = [[sx[0], 1.0, 0.0, mode_id], [0.0; 4]];
        let uv: [[f32; 4]; 2] = [[sy[0], 0.0, 1.0, mode_id], [0.0; 4]];
        let uc: [[f32; 4]; 2] = [[0.0, 0.0, 0.0, mode_id], [amount[0], mist_mix, coring, level]];
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("{tag}_h"),
                shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
                entry_point: "cs_blur".to_owned(),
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
                        resource: BindingResourceDesc::StorageWriteTexture(bh),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&uh).to_vec()),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalSampledView(Arc::clone(&src_view)),
                    },
                ],
            })
            .expect("h");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("{tag}_v"),
                shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
                entry_point: "cs_blur".to_owned(),
                dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::SampledTextureWhole(bh),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(bv),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&uv).to_vec()),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalSampledView(Arc::clone(&src_view)),
                    },
                ],
            })
            .expect("v");
        graph
            .add_compute_pass(ComputePassDesc {
                name: format!("{tag}_c"),
                shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
                entry_point: "cs_combine".to_owned(),
                dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::SampledTextureWhole(bv),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(out),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&uc).to_vec()),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalSampledView(Arc::clone(&src_view)),
                    },
                ],
            })
            .expect("c");
        pool.begin_frame();
        let got =
            graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out).expect("rb");
        pool.end_frame();
        let exp = apply_blur_tab(&b, W, H, &src_rgb);
        let max_err = got
            .iter()
            .zip(&exp)
            .flat_map(|(a, b)| (0..3).map(|c| (a[c] - b[c]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(max_err <= 1e-5, "M5-05 {tag} GPU vs CPU max err {max_err} > 1e-5");
    }

    let p =
        Primaries { midtone_detail: 35.0, shadows: 20.0, highlights: -25.0, ..Default::default() };
    let (sig_b, sig_m) = (0.01 * H as f32, 0.02 * H as f32);
    let rb = (3.0 * sig_b).ceil();
    let rm = (3.0 * sig_m).ceil();
    let lk = [BT709.kr, BT709.kg, BT709.kb, 0.0];
    let uh: [[f32; 4]; 3] = [[1.0, 0.0, 1.0, 0.0], [sig_b, sig_m, rb, rm], lk];
    let uv: [[f32; 4]; 3] = [[0.0, 1.0, 0.0, 0.0], [sig_b, sig_m, rb, rm], lk];
    let up: [[f32; 4]; 2] = [[p.midtone_detail, p.shadows, p.highlights, 1.0], lk];
    let mut graph = RenderGraph::new();
    let bh = graph.create_image(ImageDesc::rgba32f(W, H, "lt_h")).expect("h");
    let bv = graph.create_image(ImageDesc::rgba32f(W, H, "lt_v")).expect("v");
    let out = graph.create_image(ImageDesc::rgba32f(W, H, "lt_o")).expect("o");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "lt_h".to_owned(),
            shader_path: "color/photo_blur.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::StorageWriteTexture(bh),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&uh).to_vec()),
                },
            ],
        })
        .expect("lth");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "lt_v".to_owned(),
            shader_path: "color/photo_blur.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(bh),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(bv),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&uv).to_vec()),
                },
            ],
        })
        .expect("ltv");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "lt_p".to_owned(),
            shader_path: "color/local_tone.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&up).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTextureWhole(bv),
                },
            ],
        })
        .expect("ltp");
    pool.begin_frame();
    let got = graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out).expect("rb");
    pool.end_frame();
    let exp = apply_local_tone(&p, W, H, &src_rgb, BT709);
    let max_err = got
        .iter()
        .zip(&exp)
        .flat_map(|(a, b)| (0..3).map(|c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(max_err <= 1e-5, "M5-05 local_tone GPU vs CPU max err {max_err} > 1e-5");
}

#[test]
fn secondaries_golden_key_mixer() {
    use umbra_color::node_graph::{CompileMode, GradeImage, eval_node_graph};
    use umbra_core::color_graph::{
        ColorNode, ColorNodeKind, Corrector, Edge, KeyOp, NodeGraph, Port,
    };
    use umbra_core::ids::ColorNodeId;

    const W: u32 = 16;
    const H: u32 = 16;
    let src_rgb: Vec<[f32; 3]> = (0..(W * H))
        .map(|i| [((i % W) as f32) / W as f32, ((i / W) as f32) / H as f32, 0.35])
        .collect();
    let src_rgba: Vec<[f32; 4]> = src_rgb.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();

    let mut c1 = Corrector::default();
    c1.key.output_gain = 0.8;
    let mut c2 = Corrector::default();
    c2.key.output_gain = 0.5;
    let mut c_out = Corrector::default();
    c_out.primaries.gain.r = 1.6;
    c_out.key.output_gain = 1.1;

    let ng = NodeGraph {
        nodes: vec![
            ColorNode {
                id: ColorNodeId::from_u128(1),
                label_number: 0,
                label: "S".into(),
                enabled: true,
                position: [0.0, 0.0],
                kind: ColorNodeKind::Source,
            },
            ColorNode {
                id: ColorNodeId::from_u128(2),
                label_number: 1,
                label: "K1".into(),
                enabled: true,
                position: [100.0, 0.0],
                kind: ColorNodeKind::Corrector(Box::new(c1)),
            },
            ColorNode {
                id: ColorNodeId::from_u128(3),
                label_number: 2,
                label: "K2".into(),
                enabled: true,
                position: [100.0, 100.0],
                kind: ColorNodeKind::Corrector(Box::new(c2)),
            },
            ColorNode {
                id: ColorNodeId::from_u128(4),
                label_number: 3,
                label: "KM".into(),
                enabled: true,
                position: [200.0, 50.0],
                kind: ColorNodeKind::KeyMixer {
                    ops: vec![KeyOp::Add, KeyOp::Subtract],
                    gains: vec![0.9, 0.6],
                },
            },
            ColorNode {
                id: ColorNodeId::from_u128(5),
                label_number: 4,
                label: "G".into(),
                enabled: true,
                position: [300.0, 0.0],
                kind: ColorNodeKind::Corrector(Box::new(c_out)),
            },
            ColorNode {
                id: ColorNodeId::from_u128(6),
                label_number: 0,
                label: "O".into(),
                enabled: true,
                position: [400.0, 0.0],
                kind: ColorNodeKind::Output,
            },
        ],
        edges: vec![
            Edge {
                from: (ColorNodeId::from_u128(1), Port::Rgb(0)),
                to: (ColorNodeId::from_u128(2), Port::Rgb(0)),
            },
            Edge {
                from: (ColorNodeId::from_u128(1), Port::Rgb(0)),
                to: (ColorNodeId::from_u128(3), Port::Rgb(0)),
            },
            Edge {
                from: (ColorNodeId::from_u128(2), Port::Key(0)),
                to: (ColorNodeId::from_u128(4), Port::Key(0)),
            },
            Edge {
                from: (ColorNodeId::from_u128(3), Port::Key(0)),
                to: (ColorNodeId::from_u128(4), Port::Key(1)),
            },
            Edge {
                from: (ColorNodeId::from_u128(1), Port::Rgb(0)),
                to: (ColorNodeId::from_u128(5), Port::Rgb(0)),
            },
            Edge {
                from: (ColorNodeId::from_u128(4), Port::Key(0)),
                to: (ColorNodeId::from_u128(5), Port::Key(0)),
            },
            Edge {
                from: (ColorNodeId::from_u128(5), Port::Rgb(0)),
                to: (ColorNodeId::from_u128(6), Port::Rgb(0)),
            },
        ],
    };

    let cpu = eval_node_graph(
        &ng,
        &GradeImage { width: W, height: H, rgb: src_rgb, key: vec![1.0; (W * H) as usize] },
        &[],
        BT709,
        CompileMode::Auto,
        0,
    )
    .expect("cpu eval");
    // Expected key: clamp(clamp(0.8*0.9) - clamp(0.5*0.6)) = 0.42; then * 1.1 = 0.462.
    assert!((cpu.key[0] - 0.462).abs() < 1e-5, "key {}", cpu.key[0]);

    // Cross-check the GPU `node_mixers.wgsl` op=3 (key-mixer) on the exact same pair of keys.
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let upload = |data: &[[f32; 4]]| {
        let tex = gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("km-in"),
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
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(data),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 16),
                rows_per_image: Some(H),
            },
            wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
        );
        Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()))
    };
    let k1: Vec<[f32; 4]> = src_rgba.iter().map(|p| [p[0], p[1], p[2], 0.72]).collect();
    let k2: Vec<[f32; 4]> = src_rgba.iter().map(|p| [p[0], p[1], p[2], 0.30]).collect();
    let v1 = upload(&k1);
    let v2 = upload(&k2);
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "km_dst")).expect("dst");
    let uni_sub: [f32; 4] = [3.0, 1.0, 0.0, 1.0];
    let uni_gain: [f32; 4] = [6.0, 0.0, 0.0, 1.1];
    let tmp = graph.create_image(ImageDesc::rgba32f(W, H, "km_tmp")).expect("tmp");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "km_sub".to_owned(),
            shader_path: "color/node_mixers.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::ExternalSampledView(Arc::clone(&v1)),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(tmp),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni_sub).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView(v2),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 2,
                    resource: BindingResourceDesc::ExternalSampledView(v1),
                },
            ],
        })
        .expect("sub");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "km_gain".to_owned(),
            shader_path: "color/node_mixers.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [W.div_ceil(8), H.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(tmp),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(dst),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni_gain).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTexture(tmp),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 2,
                    resource: BindingResourceDesc::SampledTexture(tmp),
                },
            ],
        })
        .expect("gain");
    pool.begin_frame();
    let got = graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("rb");
    pool.end_frame();
    let max_err = got.iter().zip(&cpu.key).map(|(g, &c)| (g[3] - c).abs()).fold(0.0_f32, f32::max);
    assert!(max_err <= 1e-5, "M5-06 Key Mixer GPU vs CPU max err {max_err} > 1e-5");
}

#[test]
fn secondaries_golden_node_cube_lut_matches_cpu() {
    use umbra_color::lut::{eval_tetrahedral, export_cube_3d, parse_cube};

    let cube_txt = export_cube_3d(17, "NodeLut", [0.0; 3], [1.0; 3], None, &|c| {
        [(c[0] * 1.1).clamp(0.0, 1.0), (c[1] * 0.9 + 0.03).clamp(0.0, 1.0), c[2].powf(0.95)]
    })
    .expect("export cube");
    let cube = parse_cube(&cube_txt).expect("parse cube");
    const W: u32 = 16;
    const H: u32 = 16;
    let src: Vec<[f32; 4]> = (0..(W * H))
        .map(|i| [(i % W) as f32 / (W - 1) as f32, (i / W) as f32 / (H - 1) as f32, 0.4, 1.0])
        .collect();
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("nlut-src"),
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
        bytemuck::cast_slice(&src),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 16),
            rows_per_image: Some(H),
        },
        wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));
    let n3 = cube.size_3d as u32;
    let rgba3: Vec<[f32; 4]> = cube.lut_3d.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
    let tex3 = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("nlut-3d"),
            size: wgpu::Extent3d { width: n3, height: n3, depth_or_array_layers: n3 },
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
            texture: &tex3,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&rgba3),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(n3 * 16),
            rows_per_image: Some(n3),
        },
        wgpu::Extent3d { width: n3, height: n3, depth_or_array_layers: n3 },
    );
    let v3 = Arc::new(tex3.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    }));
    let tex1 = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("nlut-1d"),
            size: wgpu::Extent3d { width: 2, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    );
    let id1: [[f32; 4]; 2] = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]];
    gpu.queue().write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex1,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&id1),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(32), rows_per_image: Some(1) },
        wgpu::Extent3d { width: 2, height: 1, depth_or_array_layers: 1 },
    );
    let v1 = Arc::new(tex1.create_view(&wgpu::TextureViewDescriptor::default()));
    let uni: [f32; 8] = [n3 as f32, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0];
    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "nlut_dst")).expect("dst");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "nlut".to_owned(),
            shader_path: "color/lut3d.wgsl".to_owned(),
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
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView3d(v3),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 2,
                    resource: BindingResourceDesc::ExternalSampledView(v1),
                },
            ],
        })
        .expect("nlut");
    pool.begin_frame();
    let got = graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("rb");
    pool.end_frame();
    let max_err = src
        .iter()
        .zip(&got)
        .flat_map(|(s, g)| {
            let e = eval_tetrahedral(&cube, [s[0], s[1], s[2]]);
            (0..3).map(move |c| (g[c] - e[c]).abs())
        })
        .fold(0.0_f32, f32::max);
    assert!(max_err <= 1e-5, "M5-08 node LUT GPU vs CPU max err {max_err} > 1e-5");
}
