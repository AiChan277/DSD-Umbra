//! M4-02 acceptance test: GPU `color/csc.wgsl` vs CPU reference `umbra_color::color_mgmt`
//! across all analytic output spaces, `ACEScct` working primaries, Umbra Tone Map,
//! and saturation gamut compression over exposure + out-of-gamut ramps.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::color_mgmt::{OutputTransform, TransferKind, apply_output_transform};
use umbra_color::gamut;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CscUniform {
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    tf: [f32; 4],
    mode: [f32; 4],
}

fn exposure_ramp(width: u32, height: u32) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let t = x as f32 / (width.saturating_sub(1).max(1)) as f32;
            let e = 0.18 * (2.0_f32).powf((t - 0.35) * 10.0); // ~0.016 .. ~16.3
            let px = match y % 4 {
                0 => [e, e, e, 1.0],
                1 => [e * 1.4, e * 0.2, -e * 0.15, 1.0], // out-of-gamut red
                2 => [-e * 0.1, e * 1.3, e * 0.25, 1.0], // out-of-gamut green
                _ => [e * 0.15, -e * 0.12, e * 1.25, 1.0], // out-of-gamut blue
            };
            out.push(px);
        }
    }
    out
}

#[test]
fn m4_02_csc_output_spaces_tone_map_and_gamut_compress_match_cpu() {
    let (w, h) = (128u32, 16u32);
    let src_px = exposure_ramp(w, h);
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open GPU device");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_tex = gpu.alloc_texture(
        MemPool::RenderGraph,
        &wgpu::TextureDescriptor {
            label: Some("m4_02_ramp_src"),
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
            texture: &src_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        bytemuck::cast_slice(&src_px),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(w * 16),
            rows_per_image: Some(h),
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    let src_view = Arc::new(src_tex.create_view(&wgpu::TextureViewDescriptor::default()));

    let cases = [
        (
            "uwg_rec709_g24",
            OutputTransform::new(
                Some(&gamut::UMBRA_WIDE_GAMUT),
                &gamut::REC709,
                TransferKind::Rec709Gamma24,
                10.0,
                1.0,
                false,
                false,
            ),
        ),
        (
            "uwg_rec709_g22_tm_gc",
            OutputTransform::new(
                Some(&gamut::UMBRA_WIDE_GAMUT),
                &gamut::REC709,
                TransferKind::Rec709Gamma22,
                10.0,
                1.0,
                true,
                true,
            ),
        ),
        (
            "uwg_srgb_tm_gc",
            OutputTransform::new(
                Some(&gamut::UMBRA_WIDE_GAMUT),
                &gamut::REC709,
                TransferKind::Srgb,
                10.0,
                1.0,
                true,
                true,
            ),
        ),
        (
            "aces_rec709_g24_tm_gc",
            OutputTransform::new(
                Some(&gamut::ACES_AP1),
                &gamut::REC709,
                TransferKind::Rec709Gamma24,
                10.0,
                1.0,
                true,
                true,
            ),
        ),
        (
            "uwg_p3_pq1000",
            OutputTransform::new(
                Some(&gamut::UMBRA_WIDE_GAMUT),
                &gamut::P3_D65,
                TransferKind::Pq,
                10.0,
                10.0,
                true,
                true,
            ),
        ),
        (
            "uwg_rec2100_pq1000",
            OutputTransform::new(
                Some(&gamut::UMBRA_WIDE_GAMUT),
                &gamut::REC2020,
                TransferKind::Pq,
                10.0,
                10.0,
                false,
                true,
            ),
        ),
        (
            "aces_rec2100_hlg",
            OutputTransform::new(
                Some(&gamut::ACES_AP1),
                &gamut::REC2020,
                TransferKind::Hlg,
                10.0,
                10.0,
                false,
                false,
            ),
        ),
    ];

    for (name, xf) in cases {
        let uni = CscUniform {
            m0: [
                xf.matrix.row(0).x as f32,
                xf.matrix.row(0).y as f32,
                xf.matrix.row(0).z as f32,
                0.0,
            ],
            m1: [
                xf.matrix.row(1).x as f32,
                xf.matrix.row(1).y as f32,
                xf.matrix.row(1).z as f32,
                0.0,
            ],
            m2: [
                xf.matrix.row(2).x as f32,
                xf.matrix.row(2).y as f32,
                xf.matrix.row(2).z as f32,
                0.0,
            ],
            tf: [0.0, xf.transfer.shader_id() as f32, 0.0, xf.ref_white_nits as f32],
            mode: xf.shader_mode(),
        };
        let mut graph = RenderGraph::new();
        let dst = graph.create_image(ImageDesc::rgba32f(w, h, name)).expect("dst");
        graph
            .add_compute_pass(ComputePassDesc {
                name: name.to_owned(),
                shader_path: "color/csc.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch: [w.div_ceil(8), h.div_ceil(8), 1],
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
                ],
            })
            .expect("pass");

        pool.begin_frame();
        let gpu_px = graph
            .execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, dst)
            .expect("readback");
        pool.end_frame();

        let mut max_err = 0.0_f64;
        for (i, &g) in gpu_px.iter().enumerate() {
            let s = src_px[i];
            let cpu =
                apply_output_transform([f64::from(s[0]), f64::from(s[1]), f64::from(s[2])], &xf);
            for c in 0..3 {
                let err = (f64::from(g[c]) - cpu[c]).abs();
                if err > max_err {
                    max_err = err;
                }
            }
        }
        assert!(max_err <= 1e-4, "M4-02 {name}: GPU vs CPU max error {max_err:.6} > 1e-4");
    }
}
