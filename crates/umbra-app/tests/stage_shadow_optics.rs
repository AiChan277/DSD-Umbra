//! M6-04 Stage lights, diffuser screen, penumbra (`VG-STG-003`, `004`, `005`),
//! and additive multi-lamp shadow screen GPU vs CPU parity.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use umbra_app::stage_gpu::{
    emit_blend, emit_layer_project, emit_penumbra_blur_separable, emit_penumbra_disk,
    emit_shadow_screen, enqueue_stage_scene_gpu, upload_rgba32f_view,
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

#[test]
fn stage_a6_07_multi_caster_and_unoccluded_light_match_cpu() {
    use std::collections::BTreeMap;
    use umbra_core::ids::{MediaId, SceneNodeId};
    use umbra_core::scene::{
        Anim, Camera, CameraShake, Diffuser, Flicker, Light, LightKind, SceneNode, SceneNodeKind,
        StageScene, Transform3,
    };
    use umbra_core::timeline::CompositeMode;
    use umbra_stage::eval::evaluate_scene;
    use umbra_stage::render_cpu::{MediaResolver, render_diffuser_cpu};

    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);

    let (w, h) = (128u32, 72u32);
    let root = SceneNodeId::from_u128(1);
    let cam = SceneNodeId::from_u128(2);
    let diff = SceneNodeId::from_u128(3);
    let lamp = SceneNodeId::from_u128(4);
    let pup_a = SceneNodeId::from_u128(5);
    let pup_b = SceneNodeId::from_u128(6);
    let m_a = MediaId::from_u128(10);
    let m_b = MediaId::from_u128(11);

    let base_nodes = vec![
        SceneNode {
            id: root,
            name: "root".into(),
            parent: None,
            transform: Transform3::default(),
            visible: true,
            locked: false,
            kind: SceneNodeKind::Group,
        },
        SceneNode {
            id: cam,
            name: "cam".into(),
            parent: Some(root),
            transform: Transform3::default(),
            visible: true,
            locked: false,
            kind: SceneNodeKind::Camera(Box::new(Camera {
                focal_length_mm: Anim::fixed(35.0),
                sensor_width_mm: 24.89,
                f_stop: Anim::fixed(4.0),
                focus_distance_cm: Anim::fixed(100.0),
                dof_enabled: false,
                shake: CameraShake {
                    enabled: false,
                    amplitude_cm: 0.0,
                    rotation_deg: 0.0,
                    frequency_hz: 1.0,
                    seed: 1,
                },
            })),
        },
        SceneNode {
            id: diff,
            name: "diff".into(),
            parent: Some(root),
            transform: Transform3 {
                position: [Anim::fixed(0.0), Anim::fixed(0.0), Anim::fixed(-120.0)],
                ..Transform3::default()
            },
            visible: true,
            locked: false,
            kind: SceneNodeKind::Diffuser(Box::new(Diffuser {
                size_cm: [160.0, 90.0],
                transmittance: Anim::fixed(0.65),
                scatter_sigma_cm: Anim::fixed(0.25),
                sss_tint: [1.0, 0.97, 0.92],
                weave_strength: Anim::fixed(0.03),
                weave_pitch_mm: 0.6,
                wrinkle_cm: Anim::fixed(0.0),
                seed: 3,
            })),
        },
        SceneNode {
            id: lamp,
            name: "lamp".into(),
            parent: Some(root),
            transform: Transform3 {
                position: [Anim::fixed(0.0), Anim::fixed(0.0), Anim::fixed(-260.0)],
                ..Transform3::default()
            },
            visible: true,
            locked: false,
            kind: SceneNodeKind::Light(Box::new(Light {
                kind: LightKind::Point,
                radius_cm: Anim::fixed(1.2),
                area_size_cm: [Anim::fixed(2.4), Anim::fixed(2.4)],
                angular_diameter_deg: Anim::fixed(0.53),
                temperature_k: Anim::fixed(3200.0),
                gel_rgb: [1.0, 0.9, 0.8],
                intensity: Anim::fixed(1.4),
                spot_inner_deg: Anim::fixed(25.0),
                spot_outer_deg: Anim::fixed(40.0),
                flicker: Flicker {
                    enabled: true,
                    amount: 0.25,
                    frequency_hz: 6.0,
                    octaves: 3,
                    position_jitter_cm: 0.0,
                    seed: 5,
                },
                casts_shadows: true,
            })),
        },
    ];

    let empty_resolver: &MediaResolver<'_> = &|_| None;
    let curves = BTreeMap::new();

    // Case 1: unoccluded light with casts_shadows=true and zero casters must light diffuser (not black).
    let unocc_scene = StageScene {
        root,
        name: "unocc".into(),
        resolution: [w, h],
        active_camera: Some(cam),
        post: Vec::new(),
        nodes: base_nodes.clone(),
    };
    let ev_unocc = evaluate_scene(&unocc_scene, &curves, 12.0, 24.0);
    let cpu_unocc = render_diffuser_cpu(&ev_unocc, w, h, empty_resolver).expect("cpu unocc");
    let mut g_u = RenderGraph::new();
    let out_u = enqueue_stage_scene_gpu(
        &gpu,
        &mut g_u,
        &unocc_scene,
        &curves,
        12.0,
        24.0,
        [w, h],
        "unocc",
        empty_resolver,
    )
    .expect("gpu unocc");
    let gpu_unocc =
        g_u.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out_u).expect("rb");
    assert!(
        gpu_unocc[(h / 2 * w + w / 2) as usize][0] > 0.05,
        "unoccluded diffuser must not be black"
    );
    let err_u = cpu_unocc
        .iter()
        .zip(gpu_unocc.iter())
        .flat_map(|(a, b)| (0..3).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0_f32, f32::max);
    assert!(err_u <= 2e-4, "unoccluded GPU vs CPU err {err_u}");

    // Case 2: two overlapping colored shadow casters accumulate both shadows cleanly.
    let mut two_nodes = base_nodes;
    two_nodes.push(SceneNode {
        id: pup_a,
        name: "pup_a".into(),
        parent: Some(root),
        transform: Transform3 {
            position: [Anim::fixed(-12.0), Anim::fixed(0.0), Anim::fixed(-170.0)],
            ..Transform3::default()
        },
        visible: true,
        locked: false,
        kind: SceneNodeKind::Layer {
            media: Some(m_a),
            size_cm: [50.0, 50.0],
            composite: CompositeMode::Normal,
            opacity: Anim::fixed(1.0),
            casts_shadow: true,
            receives_light: false,
            mattes: Vec::new(),
        },
    });
    two_nodes.push(SceneNode {
        id: pup_b,
        name: "pup_b".into(),
        parent: Some(root),
        transform: Transform3 {
            position: [Anim::fixed(12.0), Anim::fixed(0.0), Anim::fixed(-190.0)],
            ..Transform3::default()
        },
        visible: true,
        locked: false,
        kind: SceneNodeKind::Layer {
            media: Some(m_b),
            size_cm: [50.0, 50.0],
            composite: CompositeMode::Normal,
            opacity: Anim::fixed(1.0),
            casts_shadow: true,
            receives_light: false,
            mattes: Vec::new(),
        },
    });
    let multi_scene = StageScene {
        root,
        name: "multi".into(),
        resolution: [w, h],
        active_camera: Some(cam),
        post: Vec::new(),
        nodes: two_nodes,
    };
    let resolver: &MediaResolver<'_> = &|id| {
        if id == m_a {
            Some((32, 32, vec![[0.85, 0.25, 0.25, 0.9]; 32 * 32]))
        } else if id == m_b {
            Some((32, 32, vec![[0.25, 0.80, 0.85, 0.9]; 32 * 32]))
        } else {
            None
        }
    };
    let ev_m = evaluate_scene(&multi_scene, &curves, 12.0, 24.0);
    let cpu_m = render_diffuser_cpu(&ev_m, w, h, resolver).expect("cpu multi");
    let mut g_m = RenderGraph::new();
    let out_m = enqueue_stage_scene_gpu(
        &gpu,
        &mut g_m,
        &multi_scene,
        &curves,
        12.0,
        24.0,
        [w, h],
        "multi",
        resolver,
    )
    .expect("gpu multi");
    let gpu_m = g_m.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out_m).expect("rb");
    let mut err_m = 0.0_f32;
    let mut err_pos = (0u32, 0u32);
    let mut err_vals = ([0.0_f32; 4], [0.0_f32; 4]);
    for idx in 0..cpu_m.len() {
        for c in 0..3 {
            let d = (cpu_m[idx][c] - gpu_m[idx][c]).abs();
            if d > err_m {
                err_m = d;
                err_pos = ((idx as u32) % w, (idx as u32) / w);
                err_vals = (cpu_m[idx], gpu_m[idx]);
            }
        }
    }
    assert!(
        err_m <= 2e-4,
        "multi-caster GPU vs CPU max err {err_m} at {:?}: cpu={:?} gpu={:?}",
        err_pos,
        err_vals.0,
        err_vals.1
    );
}
