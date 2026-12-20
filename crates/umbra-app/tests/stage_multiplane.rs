//! M6-02 Stage multiplane projection, parallax (`VG-STG-006`), and DOF golden parity.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{emit_dof_bokeh, emit_layer_project, upload_rgba32f_view};
use umbra_core::ids::SceneNodeId;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::camera::{
    LayerFilter, apply_dof_cpu, layer_inverse_homography, parallax_px, project_layer_cpu,
};
use umbra_stage::eval::EvaluatedCamera;
use umbra_stage::glam::{Mat4, Vec3};

fn cam_at_x(x: f32) -> EvaluatedCamera {
    let world = Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
    EvaluatedCamera {
        id: SceneNodeId::new(),
        world,
        view: world.inverse(),
        focal_length_mm: 50.0,
        sensor_width_mm: 24.89,
        f_stop: 2.0,
        focus_distance_cm: 100.0,
        dof_enabled: true,
    }
}

fn centroid_x(img: &[[f32; 4]], w: u32, h: u32) -> f32 {
    let mut sx = 0.0_f64;
    let mut sw = 0.0_f64;
    for y in 0..h {
        for x in 0..w {
            let a = f64::from(img[(y * w + x) as usize][3]);
            sx += a * f64::from(x as f32 + 0.5);
            sw += a;
        }
    }
    (sx / sw.max(1e-9)) as f32
}

#[test]
fn stage_vg_stg_006_multiplane_parallax_and_dof_gpu_parity() {
    const W: u32 = 320;
    const H: u32 = 180;
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let src_w = 32u32;
    let src_h = 32u32;
    let src: Vec<[f32; 4]> = (0..(src_w * src_h)).map(|_| [0.9, 0.6, 0.2, 1.0]).collect();
    let src_view = upload_rgba32f_view(&gpu, "stage-src", src_w, src_h, &src);

    let cam0 = cam_at_x(0.0);
    let cam1 = cam_at_x(10.0);

    for z in [100.0_f32, 400.0] {
        let layer_w = Mat4::from_translation(Vec3::new(0.0, 0.0, -z));
        let inv0 = layer_inverse_homography(&cam0, layer_w, [20.0, 20.0], src_w, src_h, W, H)
            .expect("inv0");
        let inv1 = layer_inverse_homography(&cam1, layer_w, [20.0, 20.0], src_w, src_h, W, H)
            .expect("inv1");

        let mut g0 = RenderGraph::new();
        let out0 = emit_layer_project(
            &mut g0,
            "proj0".into(),
            BindingResourceDesc::ExternalSampledView(src_view.clone()),
            [W, H],
            inv0,
            LayerFilter::Bicubic,
        )
        .expect("emit0");
        let img0 =
            g0.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out0).expect("run0");

        let mut g1 = RenderGraph::new();
        let out1 = emit_layer_project(
            &mut g1,
            "proj1".into(),
            BindingResourceDesc::ExternalSampledView(src_view.clone()),
            [W, H],
            inv1,
            LayerFilter::Bicubic,
        )
        .expect("emit1");
        let img1 =
            g1.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out1).expect("run1");

        let measured_dx = centroid_x(&img1, W, H) - centroid_x(&img0, W, H);
        let expected_dx = -parallax_px(50.0, 24.89, W, 10.0, z);
        assert!(
            (measured_dx - expected_dx).abs() <= 0.25,
            "VG-STG-006 z={z}: measured={measured_dx} expected={expected_dx}"
        );

        let cpu0 = project_layer_cpu(&src, src_w, src_h, W, H, inv0, LayerFilter::Bicubic);
        let max_diff = cpu0
            .iter()
            .zip(img0.iter())
            .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
            .fold(0.0_f32, f32::max);
        assert!(max_diff <= 1e-4, "layer_project GPU vs CPU max diff {max_diff}");
    }

    let (dw, dh) = (64u32, 64u32);
    let mut spot = vec![[0.0, 0.0, 0.0, 1.0]; (dw * dh) as usize];
    for y in 28..36 {
        for x in 28..36 {
            spot[(y * dw + x) as usize] = [2.0, 1.0, 0.5, 1.0];
        }
    }
    let spot_view = upload_rgba32f_view(&gpu, "dof-src", dw, dh, &spot);
    let coc_dummy =
        upload_rgba32f_view(&gpu, "dof-coc", dw, dh, &vec![[0.0; 4]; (dw * dh) as usize]);

    let mut gd = RenderGraph::new();
    let odof = emit_dof_bokeh(
        &mut gd,
        "dof".into(),
        BindingResourceDesc::ExternalSampledView(spot_view),
        BindingResourceDesc::ExternalSampledView(coc_dummy),
        [dw, dh],
        6.0,
        64,
        1.0,
        0.0,
        1.0,
        0.2,
    )
    .expect("emit dof");
    let gpu_dof =
        gd.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, odof).expect("run dof");
    let cpu_dof = apply_dof_cpu(&spot, dw, dh, 6.0, None, 64, 1.0, 0.0, 1.0, 0.2);
    let max_dof = cpu_dof
        .iter()
        .zip(gpu_dof.iter())
        .flat_map(|(a, b)| (0..4).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(max_dof <= 1e-4, "dof_bokeh GPU vs CPU max diff {max_dof}");
}
