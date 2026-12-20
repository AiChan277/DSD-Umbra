//! M6-09 Stage clips in the Edit timeline (`multiplane_dolly` GPU vs CPU parity,
//! deterministic render cache key, and `Flat3d`/`Rig2d` explicit `Unsupported` guards).

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use umbra_app::stage_gpu::enqueue_stage_scene_gpu;
use umbra_core::ids::SceneNodeId;
use umbra_core::keyframe::{Curve, Interp, Key};
use umbra_core::scene::{
    Anim, Camera, CameraShake, SceneNode, SceneNodeKind, StageScene, Transform3,
};
use umbra_core::timeline::CompositeMode;
use umbra_gpu::device::{GpuConfig, GpuDevice};
use umbra_gpu::graph::RenderGraph;
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::render_cpu::{render_stage_scene_cpu, stage_cache_key};

fn build_multiplane_dolly_scene() -> (StageScene, BTreeMap<umbra_core::ids::CurveId, Curve>) {
    let mut c_cam_x = Curve::new("cam_x");
    c_cam_x.set_key(Key {
        t: 0.0,
        v: -10.0,
        interp: Interp::Linear,
        in_handle: Default::default(),
        out_handle: Default::default(),
        broken: false,
    });
    c_cam_x.set_key(Key {
        t: 24.0,
        v: 10.0,
        interp: Interp::Linear,
        in_handle: Default::default(),
        out_handle: Default::default(),
        broken: false,
    });
    let cid = c_cam_x.id;
    let mut curves = BTreeMap::new();
    curves.insert(cid, c_cam_x);

    let root = SceneNodeId::new();
    let cam = SceneNodeId::new();
    let bg = SceneNodeId::new();
    let fg = SceneNodeId::new();
    let atm = SceneNodeId::new();

    let scene = StageScene {
        root,
        name: "multiplane_dolly".into(),
        resolution: [128, 72],
        active_camera: Some(cam),
        post: Vec::new(),
        nodes: vec![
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
                name: "camera".into(),
                parent: None,
                transform: Transform3 {
                    position: [
                        Anim { value: 0.0, curve: Some(cid) },
                        Anim::fixed(0.0),
                        Anim::fixed(0.0),
                    ],
                    ..Transform3::default()
                },
                visible: true,
                locked: false,
                kind: SceneNodeKind::Camera(Box::new(Camera {
                    focal_length_mm: Anim::fixed(35.0),
                    sensor_width_mm: 24.89,
                    f_stop: Anim::fixed(4.0),
                    focus_distance_cm: Anim::fixed(150.0),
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
                id: bg,
                name: "bg_hill".into(),
                parent: Some(root),
                transform: Transform3 {
                    position: [Anim::fixed(0.0), Anim::fixed(0.0), Anim::fixed(-400.0)],
                    ..Transform3::default()
                },
                visible: true,
                locked: false,
                kind: SceneNodeKind::Layer {
                    media: None,
                    size_cm: [320.0, 180.0],
                    composite: CompositeMode::Normal,
                    opacity: Anim::fixed(1.0),
                    casts_shadow: false,
                    receives_light: false,
                    mattes: Vec::new(),
                },
            },
            SceneNode {
                id: fg,
                name: "puppet_fg".into(),
                parent: Some(root),
                transform: Transform3 {
                    position: [Anim::fixed(0.0), Anim::fixed(0.0), Anim::fixed(-120.0)],
                    ..Transform3::default()
                },
                visible: true,
                locked: false,
                kind: SceneNodeKind::Layer {
                    media: None,
                    size_cm: [80.0, 80.0],
                    composite: CompositeMode::Normal,
                    opacity: Anim::fixed(1.0),
                    casts_shadow: false,
                    receives_light: false,
                    mattes: Vec::new(),
                },
            },
            SceneNode {
                id: atm,
                name: "haze".into(),
                parent: None,
                transform: Transform3::default(),
                visible: true,
                locked: false,
                kind: SceneNodeKind::Atmosphere {
                    density: Anim::fixed(0.0006),
                    height_falloff: 0.004,
                    color: [0.55, 0.68, 0.90],
                    anisotropy_g: 0.6,
                    god_rays: false,
                },
            },
        ],
    };
    (scene, curves)
}

#[test]
fn stage_timeline_multiplane_dolly_cpu_gpu_parity_and_cache_key() {
    let (scene, curves) = build_multiplane_dolly_scene();
    let k0 = stage_cache_key(&scene, &curves, 0.0, 24.0, 128, 72);
    let k0b = stage_cache_key(&scene, &curves, 0.0, 24.0, 128, 72);
    let k12 = stage_cache_key(&scene, &curves, 12.0, 24.0, 128, 72);
    assert_eq!(k0, k0b);
    assert_ne!(k0, k12);

    let cpu = render_stage_scene_cpu(&scene, &curves, 12.0, 24.0, 128, 72, &|_| None)
        .expect("cpu render");
    let gpu = GpuDevice::new(&GpuConfig::from_env().expect("gpu env")).expect("open gpu");
    let mut pool = TexturePool::new(gpu.default_pool_budget());
    let shaders_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
    let mut shaders = ShaderCache::new(shaders_dir);
    let mut graph = RenderGraph::new();
    let out = enqueue_stage_scene_gpu(
        &gpu,
        &mut graph,
        &scene,
        &curves,
        12.0,
        24.0,
        [128, 72],
        "dolly",
        &|_| None,
    )
    .expect("enqueue gpu");
    let gpu_img =
        graph.execute_and_readback_rgba32f(&gpu, &mut pool, &mut shaders, out).expect("run gpu");

    let mut max_err = 0.0_f32;
    for (a, b) in cpu.iter().zip(gpu_img.iter()) {
        for ch in 0..4 {
            max_err = max_err.max((a[ch] - b[ch]).abs());
        }
    }
    assert!(max_err <= 1.0 / 255.0, "multiplane_dolly GPU vs CPU max err {max_err}");
}
