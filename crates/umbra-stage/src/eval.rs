//! Stage scene graph evaluation at a frame (`SPEC_STAGE_PAGE.md` §2, §11, §12; M6-01).
//!
//! Evaluates animated properties (constant, Bezier keyframe curve, sandboxed Rhai
//! expression), hierarchical parent transforms, light flicker, camera shake,
//! back-to-front layer depth sorting, and the 9-step render-graph pass plan.

use std::collections::{BTreeMap, HashMap};

use glam::{EulerRot, Mat4, Quat, Vec3};
use rhai::{Engine, Scope};
use umbra_core::ids::{CurveId, MediaId, SceneNodeId};
use umbra_core::keyframe::Curve;
use umbra_core::scene::{
    Anim, Camera, Diffuser, Flat3d, Light, Matte, Rig2d, SceneNodeKind, StageScene, Transform3,
};
use umbra_core::timeline::CompositeMode;

use crate::noise;

/// Maximum Rhai expression operations per channel evaluation (`SPEC_STAGE_PAGE.md` §11).
pub const EXPR_MAX_OPS: u64 = 100_000;

/// One evaluated Stage layer ready for camera projection and compositing.
#[derive(Debug, Clone)]
pub struct EvaluatedLayer {
    pub id: SceneNodeId,
    pub name: String,
    pub scene_order: usize,
    pub world: Mat4,
    pub camera_z: f32,
    pub media: Option<MediaId>,
    pub size_cm: [f32; 2],
    pub composite: CompositeMode,
    pub opacity: f32,
    pub casts_shadow: bool,
    pub receives_light: bool,
    pub mattes: Vec<Matte>,
}

/// One evaluated light with flicker intensity multiplier and world-space jittered position.
#[derive(Debug, Clone)]
pub struct EvaluatedLight {
    pub id: SceneNodeId,
    pub name: String,
    pub world: Mat4,
    pub position_cm: Vec3,
    pub radius_cm: f32,
    pub area_size_cm: [f32; 2],
    pub angular_diameter_deg: f32,
    pub temperature_k: f32,
    pub gel_rgb: [f32; 3],
    pub intensity: f32,
    pub spot_inner_deg: f32,
    pub spot_outer_deg: f32,
    pub casts_shadows: bool,
    pub light: Light,
}

/// Evaluated diffuser screen (`SPEC_STAGE_PAGE.md` §4).
#[derive(Debug, Clone)]
pub struct EvaluatedDiffuser {
    pub id: SceneNodeId,
    pub world: Mat4,
    pub size_cm: [f32; 2],
    pub transmittance: f32,
    pub scatter_sigma_cm: f32,
    pub sss_tint: [f32; 3],
    pub weave_strength: f32,
    pub weave_pitch_mm: f32,
    pub wrinkle_cm: f32,
    pub seed: u32,
}

/// Evaluated physical camera with shake already applied after animated transform (`SPEC_STAGE 5.3`).
#[derive(Debug, Clone)]
pub struct EvaluatedCamera {
    pub id: SceneNodeId,
    pub world: Mat4,
    pub view: Mat4,
    pub focal_length_mm: f32,
    pub sensor_width_mm: f32,
    pub f_stop: f32,
    pub focus_distance_cm: f32,
    pub dof_enabled: bool,
}

/// Evaluated atmosphere volume (`SPEC_STAGE_PAGE.md` §6).
#[derive(Debug, Clone)]
pub struct EvaluatedAtmosphere {
    pub id: SceneNodeId,
    pub density: f32,
    pub height_falloff: f32,
    pub color: [f32; 3],
    pub anisotropy_g: f32,
    pub god_rays: bool,
}

/// Render-graph pass order compiled from an [`EvaluatedScene`] (`SPEC_STAGE_PAGE.md` §12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StagePass {
    Flat3d { node: SceneNodeId },
    RigDeform { node: SceneNodeId },
    LightShadow { light: SceneNodeId },
    DiffuserScreen { diffuser: SceneNodeId },
    LayerProject { layer: SceneNodeId },
    Composite,
    GodRays,
    BloomHalation,
    Output,
}

/// Full result of evaluating a [`StageScene`] at a single frame.
#[derive(Debug, Clone)]
pub struct EvaluatedScene {
    pub frame: f64,
    pub seconds: f32,
    pub resolution: [u32; 2],
    pub camera: Option<EvaluatedCamera>,
    pub layers: Vec<EvaluatedLayer>,
    pub lights: Vec<EvaluatedLight>,
    pub diffuser: Option<EvaluatedDiffuser>,
    pub atmosphere: Vec<EvaluatedAtmosphere>,
    pub rigs: Vec<(SceneNodeId, Mat4, Rig2d)>,
    pub flat3d: Vec<(SceneNodeId, Mat4, Flat3d)>,
    /// Expression diagnostics (channel falls back to its keyed value on error).
    pub diagnostics: Vec<String>,
    pub pass_plan: Vec<StagePass>,
}

fn make_expr_engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_max_operations(EXPR_MAX_OPS);
    engine.set_max_expr_depths(32, 32);
    engine.set_max_string_size(4096);
    engine
}

fn eval_anim(
    anim: Anim,
    curves: &BTreeMap<CurveId, Curve>,
    engine: &Engine,
    frame: f64,
    seconds: f32,
    diagnostics: &mut Vec<String>,
) -> f32 {
    let Some(cid) = anim.curve else { return anim.value };
    let Some(curve) = curves.get(&cid) else { return anim.value };
    let keyed = curve.eval(frame) as f32;
    let Some(ref expr) = curve.expression else { return keyed };
    let mut scope = Scope::new();
    scope.push("value", f64::from(keyed));
    scope.push("time", f64::from(seconds));
    scope.push("frame", frame);
    match engine.eval_with_scope::<f64>(&mut scope, expr) {
        Ok(v) if v.is_finite() => v as f32,
        Ok(_) => {
            diagnostics
                .push(format!("curve '{}': expression produced non-finite value", curve.name));
            keyed
        }
        Err(e) => {
            diagnostics.push(format!("curve '{}': expression error: {e}", curve.name));
            keyed
        }
    }
}

fn eval_transform(
    tf: &Transform3,
    curves: &BTreeMap<CurveId, Curve>,
    engine: &Engine,
    frame: f64,
    seconds: f32,
    diagnostics: &mut Vec<String>,
) -> Mat4 {
    let mut ev = |a: Anim| eval_anim(a, curves, engine, frame, seconds, diagnostics);
    let p = Vec3::new(ev(tf.position[0]), ev(tf.position[1]), ev(tf.position[2]));
    let rx = ev(tf.rotation_deg[0]).to_radians();
    let ry = ev(tf.rotation_deg[1]).to_radians();
    let rz = ev(tf.rotation_deg[2]).to_radians();
    let r = Quat::from_euler(EulerRot::ZYX, rz, ry, rx);
    let s = Vec3::new(ev(tf.scale[0]), ev(tf.scale[1]), ev(tf.scale[2]));
    let a = Vec3::new(ev(tf.anchor[0]), ev(tf.anchor[1]), ev(tf.anchor[2]));
    Mat4::from_scale_rotation_translation(s, r, p) * Mat4::from_translation(-a)
}

fn compute_world(
    id: SceneNodeId,
    parents: &HashMap<SceneNodeId, Option<SceneNodeId>>,
    locals: &HashMap<SceneNodeId, Mat4>,
    cache: &mut HashMap<SceneNodeId, Mat4>,
    depth: usize,
) -> Mat4 {
    if let Some(&m) = cache.get(&id) {
        return m;
    }
    let local = locals.get(&id).copied().unwrap_or(Mat4::IDENTITY);
    let world = if depth > parents.len() {
        local
    } else if let Some(Some(pid)) = parents.get(&id) {
        compute_world(*pid, parents, locals, cache, depth + 1) * local
    } else {
        local
    };
    cache.insert(id, world);
    world
}

/// Evaluate `scene` at `frame` (`fps > 0`), deterministically and independently of frame order.
#[must_use]
pub fn evaluate_scene(
    scene: &StageScene,
    curves: &BTreeMap<CurveId, Curve>,
    frame: f64,
    fps: f64,
) -> EvaluatedScene {
    let fps = fps.max(1e-6);
    let seconds = (frame / fps) as f32;
    let engine = make_expr_engine();
    let mut diagnostics = Vec::new();

    let mut parents: HashMap<SceneNodeId, Option<SceneNodeId>> = HashMap::new();
    let mut locals: HashMap<SceneNodeId, Mat4> = HashMap::new();
    for node in &scene.nodes {
        parents.insert(node.id, node.parent);
        locals.insert(
            node.id,
            eval_transform(&node.transform, curves, &engine, frame, seconds, &mut diagnostics),
        );
    }
    let mut world_cache: HashMap<SceneNodeId, Mat4> = HashMap::new();
    for node in &scene.nodes {
        let _ = compute_world(node.id, &parents, &locals, &mut world_cache, 0);
    }

    // Active camera (with deterministic camera shake applied post-animation, `SPEC_STAGE 5.3`).
    let cam_node = scene
        .active_camera
        .and_then(|cid| scene.node(cid))
        .or_else(|| scene.nodes.iter().find(|n| matches!(n.kind, SceneNodeKind::Camera(_))));
    let camera = cam_node.and_then(|node| {
        let SceneNodeKind::Camera(ref c) = node.kind else { return None };
        let mut world = world_cache.get(&node.id).copied().unwrap_or(Mat4::IDENTITY);
        if c.shake.enabled {
            let t = seconds * c.shake.frequency_hz;
            let s = c.shake.seed;
            let dx = c.shake.amplitude_cm * noise::fbm(t, 3, s);
            let dy = c.shake.amplitude_cm * noise::fbm(t, 3, s.wrapping_add(1));
            let rz = c.shake.rotation_deg * noise::fbm(t, 3, s.wrapping_add(2));
            let shake_m = Mat4::from_rotation_translation(
                Quat::from_rotation_z(rz.to_radians()),
                Vec3::new(dx, dy, 0.0),
            );
            world *= shake_m;
        }
        let view = world.inverse();
        let cam: &Camera = c;
        Some(EvaluatedCamera {
            id: node.id,
            world,
            view,
            focal_length_mm: eval_anim(
                cam.focal_length_mm,
                curves,
                &engine,
                frame,
                seconds,
                &mut diagnostics,
            ),
            sensor_width_mm: cam.sensor_width_mm,
            f_stop: eval_anim(cam.f_stop, curves, &engine, frame, seconds, &mut diagnostics),
            focus_distance_cm: eval_anim(
                cam.focus_distance_cm,
                curves,
                &engine,
                frame,
                seconds,
                &mut diagnostics,
            ),
            dof_enabled: cam.dof_enabled,
        })
    });

    let view_m = camera.as_ref().map_or(Mat4::IDENTITY, |c| c.view);
    let mut layers = Vec::new();
    let mut lights = Vec::new();
    let mut diffuser = None;
    let mut atmosphere = Vec::new();
    let mut rigs = Vec::new();
    let mut flat3d = Vec::new();

    for (order, node) in scene.nodes.iter().enumerate() {
        if !node.visible {
            continue;
        }
        let world = world_cache.get(&node.id).copied().unwrap_or(Mat4::IDENTITY);
        match &node.kind {
            SceneNodeKind::Group | SceneNodeKind::Camera(_) => {}
            SceneNodeKind::Layer {
                media,
                size_cm,
                composite,
                opacity,
                casts_shadow,
                receives_light,
                mattes,
            } => {
                let center_cam = view_m.transform_point3(world.transform_point3(Vec3::ZERO));
                layers.push(EvaluatedLayer {
                    id: node.id,
                    name: node.name.clone(),
                    scene_order: order,
                    world,
                    camera_z: center_cam.z,
                    media: *media,
                    size_cm: *size_cm,
                    composite: *composite,
                    opacity: eval_anim(*opacity, curves, &engine, frame, seconds, &mut diagnostics),
                    casts_shadow: *casts_shadow,
                    receives_light: *receives_light,
                    mattes: mattes.clone(),
                });
            }
            SceneNodeKind::Light(l) => {
                let mut pos = world.transform_point3(Vec3::ZERO);
                let mut intensity =
                    eval_anim(l.intensity, curves, &engine, frame, seconds, &mut diagnostics);
                if l.flicker.enabled {
                    let gain = noise::flicker(
                        seconds,
                        l.flicker.amount,
                        l.flicker.frequency_hz,
                        l.flicker.octaves,
                        l.flicker.seed,
                    );
                    intensity *= gain;
                    let ft = seconds * l.flicker.frequency_hz;
                    let jx = l.flicker.position_jitter_cm
                        * noise::fbm(ft, l.flicker.octaves, l.flicker.seed.wrapping_add(1));
                    let jy = l.flicker.position_jitter_cm
                        * noise::fbm(ft, l.flicker.octaves, l.flicker.seed.wrapping_add(2));
                    pos.x += jx;
                    pos.y += jy;
                }
                lights.push(EvaluatedLight {
                    id: node.id,
                    name: node.name.clone(),
                    world,
                    position_cm: pos,
                    radius_cm: eval_anim(
                        l.radius_cm,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    area_size_cm: [
                        eval_anim(
                            l.area_size_cm[0],
                            curves,
                            &engine,
                            frame,
                            seconds,
                            &mut diagnostics,
                        ),
                        eval_anim(
                            l.area_size_cm[1],
                            curves,
                            &engine,
                            frame,
                            seconds,
                            &mut diagnostics,
                        ),
                    ],
                    angular_diameter_deg: eval_anim(
                        l.angular_diameter_deg,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    temperature_k: eval_anim(
                        l.temperature_k,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    gel_rgb: l.gel_rgb,
                    intensity,
                    spot_inner_deg: eval_anim(
                        l.spot_inner_deg,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    spot_outer_deg: eval_anim(
                        l.spot_outer_deg,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    casts_shadows: l.casts_shadows,
                    light: (**l).clone(),
                });
            }
            SceneNodeKind::Diffuser(d) => {
                let df: &Diffuser = d;
                diffuser = Some(EvaluatedDiffuser {
                    id: node.id,
                    world,
                    size_cm: df.size_cm,
                    transmittance: eval_anim(
                        df.transmittance,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    scatter_sigma_cm: eval_anim(
                        df.scatter_sigma_cm,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    sss_tint: df.sss_tint,
                    weave_strength: eval_anim(
                        df.weave_strength,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    weave_pitch_mm: df.weave_pitch_mm,
                    wrinkle_cm: eval_anim(
                        df.wrinkle_cm,
                        curves,
                        &engine,
                        frame,
                        seconds,
                        &mut diagnostics,
                    ),
                    seed: df.seed,
                });
            }
            SceneNodeKind::Atmosphere {
                density,
                height_falloff,
                color,
                anisotropy_g,
                god_rays,
            } => {
                atmosphere.push(EvaluatedAtmosphere {
                    id: node.id,
                    density: eval_anim(*density, curves, &engine, frame, seconds, &mut diagnostics),
                    height_falloff: *height_falloff,
                    color: *color,
                    anisotropy_g: *anisotropy_g,
                    god_rays: *god_rays,
                });
            }
            SceneNodeKind::Rig(r) => rigs.push((node.id, world, (**r).clone())),
            SceneNodeKind::Flat3d(f) => flat3d.push((node.id, world, (**f).clone())),
        }
    }

    // Back-to-front sort: camera looks down -Z, so more-negative Z renders first.
    layers.sort_by(|a, b| {
        a.camera_z.total_cmp(&b.camera_z).then_with(|| a.scene_order.cmp(&b.scene_order))
    });

    let mut pass_plan = Vec::new();
    for (nid, _, _) in &flat3d {
        pass_plan.push(StagePass::Flat3d { node: *nid });
    }
    for (nid, _, _) in &rigs {
        pass_plan.push(StagePass::RigDeform { node: *nid });
    }
    if let Some(ref df) = diffuser {
        for l in &lights {
            if l.casts_shadows {
                pass_plan.push(StagePass::LightShadow { light: l.id });
            }
        }
        pass_plan.push(StagePass::DiffuserScreen { diffuser: df.id });
    }
    for layer in &layers {
        pass_plan.push(StagePass::LayerProject { layer: layer.id });
    }
    pass_plan.push(StagePass::Composite);
    if atmosphere.iter().any(|a| a.god_rays) {
        pass_plan.push(StagePass::GodRays);
    }
    if !scene.post.is_empty() {
        pass_plan.push(StagePass::BloomHalation);
    }
    pass_plan.push(StagePass::Output);

    EvaluatedScene {
        frame,
        seconds,
        resolution: scene.resolution,
        camera,
        layers,
        lights,
        diffuser,
        atmosphere,
        rigs,
        flat3d,
        diagnostics,
        pass_plan,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::keyframe::{Extrapolation, Interp, Key};
    use umbra_core::scene::{CameraShake, LightKind, SceneNode};

    #[test]
    fn eval_keyframes_parenting_expressions_and_pass_plan() {
        let mut c_x = Curve::new("parent_x");
        c_x.set_key(Key {
            t: 0.0,
            v: 0.0,
            interp: Interp::Linear,
            in_handle: Default::default(),
            out_handle: Default::default(),
            broken: false,
        });
        c_x.set_key(Key {
            t: 24.0,
            v: 100.0,
            interp: Interp::Linear,
            in_handle: Default::default(),
            out_handle: Default::default(),
            broken: false,
        });
        c_x.expression = Some("value + 5.0".to_owned());
        c_x.pre = Extrapolation::Hold;
        c_x.post = Extrapolation::Hold;
        let cid = c_x.id;

        let mut c_bad = Curve::new("bad");
        c_bad.expression = Some("this is not valid rhai !!!".to_owned());
        let bad_id = c_bad.id;

        let mut curves = BTreeMap::new();
        curves.insert(cid, c_x);
        curves.insert(bad_id, c_bad);

        let root_id = SceneNodeId::new();
        let child_far = SceneNodeId::new();
        let child_near = SceneNodeId::new();
        let cam_id = SceneNodeId::new();
        let light_id = SceneNodeId::new();
        let diff_id = SceneNodeId::new();

        let scene = StageScene {
            root: root_id,
            name: "test".into(),
            resolution: [1920, 1080],
            active_camera: Some(cam_id),
            post: Vec::new(),
            nodes: vec![
                SceneNode {
                    id: root_id,
                    name: "root".into(),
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
                    kind: SceneNodeKind::Group,
                },
                SceneNode {
                    id: child_near,
                    name: "near".into(),
                    parent: Some(root_id),
                    transform: Transform3 {
                        position: [Anim::fixed(0.0), Anim::fixed(0.0), Anim::fixed(-100.0)],
                        ..Transform3::default()
                    },
                    visible: true,
                    locked: false,
                    kind: SceneNodeKind::Layer {
                        media: None,
                        size_cm: [50.0, 50.0],
                        composite: CompositeMode::Normal,
                        opacity: Anim { value: 0.8, curve: Some(bad_id) },
                        casts_shadow: true,
                        receives_light: false,
                        mattes: Vec::new(),
                    },
                },
                SceneNode {
                    id: child_far,
                    name: "far".into(),
                    parent: Some(root_id),
                    transform: Transform3 {
                        position: [Anim::fixed(10.0), Anim::fixed(0.0), Anim::fixed(-400.0)],
                        ..Transform3::default()
                    },
                    visible: true,
                    locked: false,
                    kind: SceneNodeKind::Layer {
                        media: None,
                        size_cm: [80.0, 50.0],
                        composite: CompositeMode::Normal,
                        opacity: Anim::fixed(1.0),
                        casts_shadow: false,
                        receives_light: true,
                        mattes: Vec::new(),
                    },
                },
                SceneNode {
                    id: cam_id,
                    name: "cam".into(),
                    parent: None,
                    transform: Transform3::default(),
                    visible: true,
                    locked: false,
                    kind: SceneNodeKind::Camera(Box::new(Camera {
                        focal_length_mm: Anim::fixed(50.0),
                        sensor_width_mm: 24.89,
                        f_stop: Anim::fixed(2.8),
                        focus_distance_cm: Anim::fixed(200.0),
                        dof_enabled: false,
                        shake: CameraShake {
                            enabled: true,
                            amplitude_cm: 1.0,
                            rotation_deg: 0.5,
                            frequency_hz: 4.0,
                            seed: 9,
                        },
                    })),
                },
                SceneNode {
                    id: light_id,
                    name: "lamp".into(),
                    parent: None,
                    transform: Transform3::default(),
                    visible: true,
                    locked: false,
                    kind: SceneNodeKind::Light(Box::new(Light {
                        kind: LightKind::Point,
                        radius_cm: Anim::fixed(2.0),
                        area_size_cm: [Anim::fixed(4.0), Anim::fixed(4.0)],
                        angular_diameter_deg: Anim::fixed(0.53),
                        temperature_k: Anim::fixed(3200.0),
                        gel_rgb: [1.0, 1.0, 1.0],
                        intensity: Anim::fixed(1.0),
                        spot_inner_deg: Anim::fixed(25.0),
                        spot_outer_deg: Anim::fixed(40.0),
                        flicker: Default::default(),
                        casts_shadows: true,
                    })),
                },
                SceneNode {
                    id: diff_id,
                    name: "screen".into(),
                    parent: None,
                    transform: Transform3::default(),
                    visible: true,
                    locked: false,
                    kind: SceneNodeKind::Diffuser(Box::new(Diffuser {
                        size_cm: [200.0, 120.0],
                        transmittance: Anim::fixed(0.55),
                        scatter_sigma_cm: Anim::fixed(0.3),
                        sss_tint: [1.0, 0.97, 0.92],
                        weave_strength: Anim::fixed(0.04),
                        weave_pitch_mm: 0.6,
                        wrinkle_cm: Anim::fixed(0.0),
                        seed: 1,
                    })),
                },
            ],
        };

        let ev = evaluate_scene(&scene, &curves, 12.0, 24.0);
        // At frame 12: key = 50.0 + expression 5.0 = 55.0; far child adds +10 = 65.0.
        assert_eq!(ev.layers.len(), 2);
        assert_eq!(ev.layers[0].name, "far", "back-to-front order puts -400 before -100");
        assert!((ev.layers[0].world.w_axis.x - 65.0).abs() < 1e-4);
        assert!((ev.layers[1].world.w_axis.x - 55.0).abs() < 1e-4);
        // Invalid Rhai expression recorded a diagnostic and fell back cleanly.
        assert_eq!(ev.diagnostics.len(), 1);
        assert!(ev.pass_plan.contains(&StagePass::LightShadow { light: light_id }));
        assert!(ev.pass_plan.contains(&StagePass::DiffuserScreen { diffuser: diff_id }));
        assert_eq!(ev.pass_plan.last(), Some(&StagePass::Output));
    }
}
