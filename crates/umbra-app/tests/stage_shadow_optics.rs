//! M6-04 Stage lights, diffuser screen, penumbra (`VG-STG-003`, `004`, `005`),
//! and additive multi-lamp shadow screen GPU vs CPU parity.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{
    emit_blend, emit_layer_project, emit_penumbra_blur_separable, emit_penumbra_disk,
    emit_shadow_screen, upload_rgba32f_view,
};
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::camera::LayerFilter;
use umbra_stage::glam::Vec2;
use umbra_stage::optics;
use umbra_stage::shadow::{measure_edge_width_10_90, shadow_inverse_homography, shadow_screen_cpu};

#[test]
fn stage_vg_stg_003_004_005_penumbra_magnification_and_screen() {
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    // VG-STG-003 & VG-STG-005: a = 50, b = 20, D = 4 cm, sigma_d = 0.3 cm.
    let r_p_cm = optics::penumbra_radius(4.0, 50.0, 20.0).expect("rp");
    let sigma_d_cm = 0.3_f32;
    let sigma_eq_cm = optics::equivalent_sigma(r_p_cm, sigma_d_cm);
    let px_per_cm = 20.0_f32;
    let r_p_px = r_p_cm * px_per_cm;
    let sigma_d_px = sigma_d_cm * px_per_cm;
    let sigma_eq_px = sigma_eq_cm * px_per_cm;

    let (w, h) = (256u32, 32u32);
    let mut edge = vec![[0.0, 0.0, 0.0, 1.0]; (w * h) as usize];
    for y in 0..h {
        for x in 128..w {
            edge[(y * w + x) as usize] = [1.0, 1.0, 1.0, 1.0];
        }
    }
    let edge_view = upload_rgba32f_view(&gpu, "edge", w, h, &edge);

    let mut gg = RenderGraph::new();
    let og = emit_penumbra_blur_separable(
        &mut gg,
        "pg".into(),
        BindingResourceDesc::ExternalSampledView(edge_view.clone()),
        [w, h],
        sigma_eq_px,
    )
    .expect("emit gauss");
    let gauss_img =
        gg.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, og).expect("run gauss");
    let row_g: Vec<f32> = (0..w).map(|x| gauss_img[(16 * w + x) as usize][0]).collect();
    let w_g = measure_edge_width_10_90(&row_g);
    let expected = 2.0 * 1.2816 * sigma_eq_px;
    let rel_g = ((w_g - expected) / expected).abs();
    assert!(rel_g <= 0.02, "VG-STG-003 GPU: got {w_g} expected {expected} (rel {rel_g})");

    let mut gd = RenderGraph::new();
    let od = emit_penumbra_disk(
        &mut gd,
        "pd".into(),
        BindingResourceDesc::ExternalSampledView(edge_view),
        [w, h],
        r_p_px,
        sigma_d_px,
        64,
    )
    .expect("emit disk");
    let disk_img =
        gd.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, od).expect("run disk");
    let row_d: Vec<f32> = (0..w).map(|x| disk_img[(16 * w + x) as usize][0]).collect();
    let w_d = measure_edge_width_10_90(&row_d);
    let rel_dg = ((w_d - w_g) / w_g).abs();
    assert!(rel_dg <= 0.05, "VG-STG-005 GPU: disk={w_d} gauss={w_g} (rel {rel_dg})");

    // VG-STG-004: 10 cm puppet projected with M = (50+20)/50 = 1.4 onto 40 cm screen (256 px).
    let (sw, sh) = (256u32, 64u32);
    let pup_src = vec![[1.0, 1.0, 1.0, 1.0]; 64 * 16];
    let pup_view = upload_rgba32f_view(&gpu, "pup10", 64, 16, &pup_src);
    let m = optics::magnification(50.0, 20.0).expect("mag");
    let inv_h = shadow_inverse_homography(
        m,
        Vec2::new(0.5, 0.5),
        Vec2::new(0.5, 0.5),
        [10.0, 10.0],
        [40.0, 10.0],
        [64, 16],
        [sw, sh],
    );
    let mut gm = RenderGraph::new();
    let om = emit_layer_project(
        &mut gm,
        "mag".into(),
        BindingResourceDesc::ExternalSampledView(pup_view),
        [sw, sh],
        inv_h,
        LayerFilter::Bilinear,
    )
    .expect("emit mag");
    let mag_img =
        gm.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, om).expect("run mag");
    let shadow_px: f32 = (0..sw).map(|x| mag_img[(32 * sw + x) as usize][3]).sum();
    let expected_px = (10.0 * m / 40.0) * sw as f32;
    assert!(
        (shadow_px - expected_px).abs() <= 0.5,
        "VG-STG-004: measured={shadow_px} expected={expected_px}"
    );

    // Diffuser screen shader GPU vs CPU parity + additive two lamps.
    let (fw, fh) = (64u32, 36u32);
    let tr = vec![[0.9, 0.4, 0.2, 0.8]; (fw * fh) as usize];
    let tr_view = upload_rgba32f_view(&gpu, "tr", fw, fh, &tr);
    let mut gs = RenderGraph::new();
    let l1 = emit_shadow_screen(
        &mut gs,
        "lamp1".into(),
        BindingResourceDesc::ExternalSampledView(tr_view.clone()),
        [fw, fh],
        [0.35, 0.5],
        1.2,
        1.5,
        [1.0, 0.72, 0.42],
        0.1,
        0.55,
        0.04,
        24.0,
        7,
        1.25,
        5.0,
        3,
    )
    .expect("emit l1");
    let l2 = emit_shadow_screen(
        &mut gs,
        "lamp2".into(),
        BindingResourceDesc::ExternalSampledView(tr_view),
        [fw, fh],
        [0.65, 0.5],
        1.2,
        0.9,
        [0.5, 0.75, 1.0],
        0.0,
        0.55,
        0.04,
        24.0,
        11,
        1.25,
        5.0,
        3,
    )
    .expect("emit l2");
    let summed = emit_blend(
        &mut gs,
        "sum_lamps".into(),
        BindingResourceDesc::SampledTexture(l1),
        BindingResourceDesc::SampledTexture(l2),
        [fw, fh],
        1,
        1.0,
        [0.2126, 0.7152, 0.0722],
    )
    .expect("emit add");
    let gpu_sum =
        gs.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, summed).expect("run sum");
    let c1 = shadow_screen_cpu(
        &tr,
        fw,
        fh,
        [0.35, 0.5],
        1.2,
        1.5,
        [1.0, 0.72, 0.42],
        0.1,
        0.55,
        0.04,
        24.0,
        7,
        1.25,
        5.0,
        3,
    );
    let c2 = shadow_screen_cpu(
        &tr,
        fw,
        fh,
        [0.65, 0.5],
        1.2,
        0.9,
        [0.5, 0.75, 1.0],
        0.0,
        0.55,
        0.04,
        24.0,
        11,
        1.25,
        5.0,
        3,
    );
    let mut max_err = 0.0_f32;
    for i in 0..gpu_sum.len() {
        for ch in 0..3 {
            max_err = max_err.max((gpu_sum[i][ch] - (c1[i][ch] + c2[i][ch])).abs());
        }
    }
    assert!(max_err <= 1e-4, "shadow_screen two-lamp GPU vs CPU max err {max_err}");
}
