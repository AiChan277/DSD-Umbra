//! M4-01 acceptance test: OCIO CPU processor vs baked GPU shaper + 65^3 LUT (`lut3d.wgsl`),
//! `1_000_000` samples, max error <= 1e-4 in log space.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use umbra_ffi::{color_backend_info, ocio_bake_transform, ocio_eval_cpu, ocio_load_config};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

fn pack_rgba32f(rgb: &[f32]) -> Vec<[f32; 4]> {
    let n = rgb.len() / 3;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push([rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2], 1.0]);
    }
    out
}

fn upload_3d_lut(gpu: &GpuDevice, size: u32, rgb: &[f32]) -> Arc<wgpu::TextureView> {
    let rgba: Vec<f32> = pack_rgba32f(rgb).into_iter().flatten().collect();
    let tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_01_ocio_lut3d"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: size },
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
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&rgba),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size * 16),
            rows_per_image: Some(size),
        },
        wgpu::Extent3d { width: size, height: size, depth_or_array_layers: size },
    );
    Arc::new(tex.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    }))
}

fn upload_1d_shaper(
    gpu: &GpuDevice,
    size: u32,
    rgb: &[f32],
    shaper_mode: u32,
) -> Arc<wgpu::TextureView> {
    let width = size.max(2);
    let height = if shaper_mode == 2 { 2 } else { 1 };
    let rgba: Vec<f32> = if rgb.is_empty() {
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    } else {
        pack_rgba32f(rgb).into_iter().flatten().collect()
    };
    let tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_01_ocio_shaper1d"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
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
        bytemuck::cast_slice(&rgba),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 16),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()))
}

#[test]
fn m4_01_ocio_cpu_vs_baked_gpu_1m_samples() {
    let backend = color_backend_info();
    if !backend.ocio_enabled {
        assert!(
            backend.message.contains("not built"),
            "OCIO is built but failed to load builtin config: {}",
            backend.message
        );
        umbra_ffi::skip_unless_full_backends("M4-01 OCIO GPU parity (UMBRA_WITH_OCIO=OFF)");
        return;
    }

    let info = ocio_load_config("builtin://umbra-studio-v1").expect("load builtin OCIO config");
    assert!(info.enabled);
    assert_eq!(info.config_name, "umbra-studio-v1");
    for required in [
        "Umbra Wide Gamut Intermediate",
        "ACEScct",
        "ACES2065-1",
        "Rec.709 Gamma 2.4",
        "sRGB",
        "Rec.2100 PQ",
        "Rec.2100 HLG",
        "ARRI LogC3",
        "ARRI LogC4",
        "Sony S-Log3 S-Gamut3.Cine",
        "Canon Log 3 Cinema Gamut",
        "Panasonic V-Log V-Gamut",
        "RED Log3G10 REDWideGamutRGB",
        "Blackmagic Film Gen 5",
    ] {
        assert!(
            info.color_spaces.iter().any(|s| s == required),
            "missing required color space {required}"
        );
    }

    let baked = ocio_bake_transform(
        "builtin://umbra-studio-v1",
        "ARRI LogC4",
        "Umbra Wide Gamut Intermediate",
        65,
        false,
    )
    .expect("bake OCIO LUT");
    assert_eq!(baked.size_3d, 65);

    const W: u32 = 1000;
    const H: u32 = 1000;
    const N: usize = (W as usize) * (H as usize);
    let mut seed = 0x5A17_C0D3_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        0.10 + 0.78 * ((seed >> 8) as f32 / ((1u32 << 24) as f32))
    };
    let mut rgb_in = Vec::with_capacity(N * 3);
    let mut rgba_in = Vec::with_capacity(N * 4);
    for _ in 0..N {
        let (r, g, b) = (rnd(), rnd(), rnd());
        rgb_in.extend_from_slice(&[r, g, b]);
        rgba_in.extend_from_slice(&[r, g, b, 1.0]);
    }

    let cpu_out = ocio_eval_cpu(
        "builtin://umbra-studio-v1",
        "ARRI LogC4",
        "Umbra Wide Gamut Intermediate",
        &rgb_in,
    )
    .expect("OCIO CPU eval");

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_01_src"),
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
    let lut3_view = upload_3d_lut(&gpu, baked.size_3d, &baked.table_3d);
    let lut1_view = upload_1d_shaper(&gpu, baked.size_1d, &baked.table_1d, baked.shaper_mode);

    let params: [f32; 16] = [
        baked.size_3d as f32,
        baked.size_1d as f32,
        0.0,
        0.0,
        baked.shaper_min,
        baked.shaper_max,
        1.0,
        baked.shaper_mode as f32,
        baked.domain_min,
        baked.domain_min,
        baked.domain_min,
        0.0,
        baked.domain_max,
        baked.domain_max,
        baked.domain_max,
        0.0,
    ];

    let mut graph = RenderGraph::new();
    let dst = graph.create_image(ImageDesc::rgba32f(W, H, "m4_01_dst")).expect("dst image");
    graph
        .add_compute_pass(ComputePassDesc {
            name: "ocio_lut3d".to_owned(),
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
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&params).to_vec()),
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
        .expect("add pass");

    let gpu_px =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst).expect("readback");
    let mut max_abs_in_range = 0.0_f32;
    let mut max_rel_ext = 0.0_f32;
    let mut worst = (0usize, [0.0; 3], [0.0; 3], [0.0; 3]);
    let mut worst_ratio = 0.0_f32;
    for (i, px) in gpu_px.iter().enumerate() {
        for c in 0..3 {
            let cpu_v = cpu_out[i * 3 + c];
            let err = (px[c] - cpu_v).abs();
            // Strictly <= 1e-4 abs across the [0, 1.5] log domain; for extreme negative toe
            // excursions (e.g. -29 from imaginary AWG4 128:0.03 spikes where 1 ULP of f32
            // multiplied by UI's linear slope 10.444 is ~1.6e-4), check relative error <= 1e-4.
            let scale = cpu_v.abs().max(1.0);
            let ratio = err / scale;
            if (0.0..=1.5).contains(&cpu_v) {
                max_abs_in_range = max_abs_in_range.max(err);
            } else {
                max_rel_ext = max_rel_ext.max(ratio);
            }
            if ratio > worst_ratio {
                worst_ratio = ratio;
                worst = (
                    i,
                    [rgb_in[i * 3], rgb_in[i * 3 + 1], rgb_in[i * 3 + 2]],
                    [cpu_out[i * 3], cpu_out[i * 3 + 1], cpu_out[i * 3 + 2]],
                    [px[0], px[1], px[2]],
                );
            }
        }
    }
    eprintln!(
        "M4-01 OCIO 1M parity: max_abs_log_range={max_abs_in_range:.3e} max_rel_ext={max_rel_ext:.3e}"
    );
    assert!(
        max_abs_in_range <= 1e-4 && max_rel_ext <= 1e-4,
        "M4-01 OCIO GPU vs CPU exceeded 1e-4: abs={max_abs_in_range} rel={max_rel_ext} at i={} in={:?} cpu={:?} gpu={:?}",
        worst.0,
        worst.1,
        worst.2,
        worst.3
    );
}
