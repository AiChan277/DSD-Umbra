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

fn upload_1d_shaper(gpu: &GpuDevice, size: u32, rgb: &[f32]) -> Arc<wgpu::TextureView> {
    let width = size.max(2);
    let rgba: Vec<f32> = if rgb.is_empty() {
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    } else {
        pack_rgba32f(rgb).into_iter().flatten().collect()
    };
    let tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_01_ocio_shaper1d"),
            size: wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 },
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
            rows_per_image: Some(1),
        },
        wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 },
    );
    Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()))
}

#[test]
fn m4_01_ocio_cpu_vs_baked_gpu_1m_samples() {
    if !color_backend_info().ocio_enabled {
        eprintln!("SKIPPED M4-01 OCIO GPU parity (UMBRA_WITH_OCIO=OFF)");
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

    let gpu = GpuDevice::new(&GpuConfig::default()).expect("open GPU device");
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
    let lut1_view = upload_1d_shaper(&gpu, baked.size_1d, &baked.table_1d);

    let params: [f32; 8] = [
        baked.size_3d as f32,
        baked.size_1d as f32,
        baked.domain_min,
        baked.domain_max,
        baked.shaper_min,
        baked.shaper_max,
        1.0,
        baked.shaper_mode as f32,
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
                    resource: BindingResourceDesc::ExternalSampledView(lut3_view),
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
    let mut max_err = 0.0_f32;
    for (i, px) in gpu_px.iter().enumerate() {
        for c in 0..3 {
            let err = (px[c] - cpu_out[i * 3 + c]).abs();
            if err > max_err {
                max_err = err;
            }
        }
    }
    assert!(max_err <= 1e-4, "M4-01 OCIO GPU vs CPU max log-space error {max_err} > 1e-4");
}
