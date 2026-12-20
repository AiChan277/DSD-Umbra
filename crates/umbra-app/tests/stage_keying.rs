//! M6-07 Keying (synthetic green-screen chart within 1/255 interior, 4/255 edges)
//! and light wrap GPU vs CPU parity.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{emit_keyer, emit_light_wrap, upload_rgba32f_view};
use umbra_core::scene::SpillMethod;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::keying::{KeyerSettings, apply_keyer_cpu, apply_light_wrap_cpu};

#[test]
fn stage_keyer_green_screen_chart_and_light_wrap_parity() {
    const W: u32 = 64;
    const H: u32 = 64;
    let mut src = vec![[0.05_f32, 0.75, 0.12, 1.0]; (W * H) as usize];
    // Synthetic subject disc with soft anti-aliased edge.
    let mut analytic_a = vec![0.0_f32; (W * H) as usize];
    for y in 0..H {
        for x in 0..W {
            let d = ((x as f32 - 31.5).hypot(y as f32 - 31.5) - 16.0).clamp(-1.0, 1.0);
            let cov = (0.5 - 0.5 * d).clamp(0.0, 1.0);
            analytic_a[(y * W + x) as usize] = cov;
            src[(y * W + x) as usize] = [
                0.05 * (1.0 - cov) + 0.85 * cov,
                0.75 * (1.0 - cov) + 0.25 * cov,
                0.12 * (1.0 - cov) + 0.15 * cov,
                1.0,
            ];
        }
    }

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let src_view = upload_rgba32f_view(&gpu, "gs-src", W, H, &src);

    // Analytic SPEC_STAGE §8.1 chroma-key distance between pure foreground and key screen:
    // YCbCr projection is linear, so mixed edge pixel `cov * fg + (1-cov) * key` has d = cov * d_fg.
    let ycbcr_w = |c: [f32; 3], k: [f32; 3], lw: f32| -> [f32; 3] {
        let y = c[0] * k[0] + c[1] * k[1] + c[2] * k[2];
        [y * lw, (c[2] - y) / (2.0 * (1.0 - k[2])), (c[0] - y) / (2.0 * (1.0 - k[0]))]
    };
    let smoothstep = |e0: f32, e1: f32, x: f32| -> f32 {
        let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    for spill_method in [
        SpillMethod::Average,
        SpillMethod::DoubleAverage,
        SpillMethod::Limit,
        SpillMethod::Projection3d,
    ] {
        let ks = KeyerSettings { spill_method, ..KeyerSettings::default() };
        let mut g = RenderGraph::new();
        let out = emit_keyer(
            &mut g,
            "key".into(),
            BindingResourceDesc::ExternalSampledView(src_view.clone()),
            [W, H],
            &ks,
        )
        .expect("emit keyer");
        let gpu_img =
            g.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out).expect("run keyer");
        let cpu_img = apply_keyer_cpu(&src, &ks);
        let max_err = cpu_img
            .iter()
            .zip(gpu_img.iter())
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(max_err <= 1e-4, "keyer {spill_method:?} GPU vs CPU max err {max_err}");

        if spill_method == SpillMethod::Average {
            let key_ycc = ycbcr_w(ks.key_rgb, ks.luma_k, ks.luma_weight);
            let fg_ycc = ycbcr_w([0.85, 0.25, 0.15], ks.luma_k, ks.luma_weight);
            let d_fg = ((fg_ycc[0] - key_ycc[0]).powi(2)
                + (fg_ycc[1] - key_ycc[1]).powi(2)
                + (fg_ycc[2] - key_ycc[2]).powi(2))
            .sqrt();
            let mut partial_edges = 0usize;
            for y in 0..H {
                for x in 0..W {
                    let i = (y * W + x) as usize;
                    let cov = analytic_a[i];
                    let expected =
                        smoothstep(ks.tol_in, ks.tol_out.max(ks.tol_in + 1e-4), cov * d_fg);
                    let r = (x as f32 - 31.5).hypot(y as f32 - 31.5);
                    if (r - 16.0).abs() > 2.5 {
                        assert!(
                            (gpu_img[i][3] - expected).abs() <= 1.0 / 255.0,
                            "interior alpha mismatch at ({x},{y})"
                        );
                    } else {
                        if expected > 0.05 && expected < 0.95 {
                            partial_edges += 1;
                        }
                        assert!(
                            (gpu_img[i][3] - expected).abs() <= 4.0 / 255.0,
                            "edge alpha mismatch at ({x},{y}): got {} expected {expected}",
                            gpu_img[i][3]
                        );
                    }
                }
            }
            assert!(partial_edges >= 10, "expected >=10 partial edge pixels, got {partial_edges}");
        }
    }

    // Light wrap GPU vs CPU parity.
    let bg_blur = vec![[1.0_f32, 0.7, 0.3, 1.0]; (W * H) as usize];
    let fg: Vec<[f32; 4]> = analytic_a.iter().map(|&a| [0.2 * a, 0.3 * a, 0.5 * a, a]).collect();
    let fga_blur: Vec<[f32; 4]> = analytic_a.iter().map(|&a| [0.0, 0.0, 0.0, a * 0.6]).collect();
    let bg_v = upload_rgba32f_view(&gpu, "lw-bg", W, H, &bg_blur);
    let fg_v = upload_rgba32f_view(&gpu, "lw-fg", W, H, &fg);
    let fga_v = upload_rgba32f_view(&gpu, "lw-fga", W, H, &fga_blur);
    let mut gl = RenderGraph::new();
    let ol = emit_light_wrap(
        &mut gl,
        "lw".into(),
        BindingResourceDesc::ExternalSampledView(bg_v),
        BindingResourceDesc::ExternalSampledView(fg_v),
        BindingResourceDesc::ExternalSampledView(fga_v),
        [W, H],
        0.35,
    )
    .expect("emit lw");
    let gpu_lw =
        gl.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, ol).expect("run lw");
    let cpu_lw = apply_light_wrap_cpu(&bg_blur, &fg, &fga_blur, 0.35);
    let max_lw = cpu_lw
        .iter()
        .zip(gpu_lw.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(max_lw <= 1e-5, "light_wrap GPU vs CPU max err {max_lw}");
}
