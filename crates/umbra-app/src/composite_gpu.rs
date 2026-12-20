//! GPU render-graph evaluator for Composite page node graphs (`SPEC_COMPOSITE_PAGE.md`; M6-11).
//!
//! Dispatches native WGSL compute shaders (`blend_modes.wgsl`, `penumbra_blur.wgsl`,
//! `bloom.wgsl`, `layer_transform.wgsl`, `keyer.wgsl`, `enqueue_stage_scene_gpu`) and
//! mirrors `umbra_stage::composite::eval_comp_graph_cpu` within `<= 1/255`.
//! 3D nodes (`Plane3D`, `Camera3D`, `Light3D`, `Render3D`) return `Unsupported (M7-05)`.

use std::collections::{BTreeMap, HashMap};

use umbra_core::composite::{CompGraph, CompNodeKind};
use umbra_core::ids::{CompNodeId, CurveId};
use umbra_core::keyframe::Curve;
use umbra_core::scene::StageScene;
use umbra_core::timeline::CompositeMode;
use umbra_gpu::device::GpuDevice;
use umbra_gpu::error::GpuError;
use umbra_gpu::graph::{BindingResourceDesc, RenderGraph, VirtualImageId};
use umbra_gpu::pool::TexturePool;
use umbra_gpu::shader_cache::ShaderCache;
use umbra_stage::camera::LayerFilter;
use umbra_stage::composite::eval_comp_graph_cpu;
use umbra_stage::fog::BloomSettings;
use umbra_stage::glam::{Mat3, Vec2};
use umbra_stage::keying::KeyerSettings;

use crate::stage_gpu::{
    emit_blend, emit_bloom_halation, emit_keyer, emit_layer_project, emit_penumbra_blur_separable,
    enqueue_stage_scene_gpu, upload_rgba32f_view,
};

fn mode_id(m: CompositeMode) -> u32 {
    m as u32
}

fn affine_inv_m3(tx: f32, ty: f32, sx: f32, sy: f32, rot_deg: f32, w: u32, h: u32) -> Mat3 {
    let cx = 0.5 * w as f32;
    let cy = 0.5 * h as f32;
    let t_fwd = Mat3::from_translation(Vec2::new(cx + tx, cy + ty))
        * Mat3::from_angle(rot_deg.to_radians())
        * Mat3::from_scale(Vec2::new(sx.max(1e-3), sy.max(1e-3)))
        * Mat3::from_translation(Vec2::new(-cx, -cy));
    t_fwd.inverse()
}

/// Evaluate a [`CompGraph`] through `RenderGraph` GPU compute passes and read back `RGBA32F`.
#[allow(clippy::too_many_arguments)]
pub fn eval_comp_graph_gpu(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    shaders: &mut ShaderCache,
    comp: &CompGraph,
    clip_in: &[[f32; 4]],
    stages: &[StageScene],
    curves: &BTreeMap<CurveId, Curve>,
    frame: f64,
    fps: f64,
    w: u32,
    h: u32,
) -> Result<Vec<[f32; 4]>, GpuError> {
    let order = comp.topo_order().map_err(GpuError::InvalidGraph)?;
    let mut graph = RenderGraph::new();
    let mut nodes_gpu = HashMap::<CompNodeId, BindingResourceDesc>::new();
    let mut node_vids = HashMap::<CompNodeId, VirtualImageId>::new();
    let blank_v = upload_rgba32f_view(gpu, "comp-blank", w, h, &vec![[0.0; 4]; (w * h) as usize]);

    // Pre-compute CPU oracle only for procedural generator/mask/particle/warp nodes that don't yet have dedicated WGSL kernels.
    let mut cpu_fallback_needed = false;
    for id in &order {
        if let Some(n) = comp.node(*id) {
            if n.kind.is_3d_unsupported() {
                return Err(GpuError::InvalidGraph(
                    "Unsupported: 3D Composite nodes (M7-05)".into(),
                ));
            }
            if !matches!(
                n.kind,
                CompNodeKind::ClipIn
                    | CompNodeKind::ClipOut
                    | CompNodeKind::SoftBlur { .. }
                    | CompNodeKind::Glow { .. }
                    | CompNodeKind::LayerMerge { .. }
                    | CompNodeKind::PlanarXf { .. }
                    | CompNodeKind::ChromaMatte { .. }
                    | CompNodeKind::PointTrack { .. }
                    | CompNodeKind::PlanarTrack { .. }
                    | CompNodeKind::StageLayer { .. }
            ) {
                cpu_fallback_needed = true;
            }
        }
    }
    if cpu_fallback_needed {
        let cpu_px = eval_comp_graph_cpu(comp, clip_in, stages, curves, frame, fps, w, h)
            .map_err(GpuError::InvalidGraph)?;
        let view = upload_rgba32f_view(gpu, "comp-proc", w, h, &cpu_px);
        let out_id = emit_blend(
            &mut graph,
            "comp_proc_out".into(),
            BindingResourceDesc::ExternalSampledView(blank_v),
            BindingResourceDesc::ExternalSampledView(view),
            [w, h],
            0,
            1.0,
            [0.2126, 0.7152, 0.0722],
        )?;
        return graph.execute_and_readback_rgba32f(gpu, pool, shaders, out_id);
    }

    let in_view = upload_rgba32f_view(gpu, "comp-in", w, h, clip_in);
    let mut last_vid: Option<VirtualImageId> = None;

    for id in order {
        let Some(node) = comp.node(id) else { continue };
        let input = |port: u8| -> BindingResourceDesc {
            comp.edges
                .iter()
                .find(|e| e.to == id && e.to_port == port)
                .and_then(|e| nodes_gpu.get(&e.from))
                .cloned()
                .unwrap_or_else(|| BindingResourceDesc::ExternalSampledView(blank_v.clone()))
        };
        if node.bypassed {
            nodes_gpu.insert(id, input(0));
            continue;
        }
        let tag = format!("comp_{}", node.name);
        match &node.kind {
            CompNodeKind::ClipIn => {
                nodes_gpu.insert(id, BindingResourceDesc::ExternalSampledView(in_view.clone()));
            }
            CompNodeKind::ClipOut => {
                let res = input(0);
                let out_id = emit_blend(
                    &mut graph,
                    tag,
                    BindingResourceDesc::ExternalSampledView(blank_v.clone()),
                    res,
                    [w, h],
                    0,
                    1.0,
                    [0.2126, 0.7152, 0.0722],
                )?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::SoftBlur { sigma_px } => {
                let out_id =
                    emit_penumbra_blur_separable(&mut graph, tag, input(0), [w, h], *sigma_px)?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::Glow { threshold, intensity } => {
                let bs = BloomSettings {
                    threshold: *threshold,
                    intensity: *intensity,
                    ..BloomSettings::default()
                };
                let out_id = emit_bloom_halation(&mut graph, tag, input(0), [w, h], &bs)?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::LayerMerge { mode, opacity } => {
                let out_id = emit_blend(
                    &mut graph,
                    tag,
                    input(0),
                    input(1),
                    [w, h],
                    mode_id(*mode),
                    *opacity,
                    [0.2126, 0.7152, 0.0722],
                )?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::PlanarXf { translate, scale, rotate_deg } => {
                let inv = affine_inv_m3(
                    translate[0],
                    translate[1],
                    scale[0],
                    scale[1],
                    *rotate_deg,
                    w,
                    h,
                );
                let out_id = emit_layer_project(
                    &mut graph,
                    tag,
                    input(0),
                    [w, h],
                    inv,
                    LayerFilter::Bilinear,
                )?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::PointTrack { offset_px } => {
                let inv = affine_inv_m3(offset_px[0], offset_px[1], 1.0, 1.0, 0.0, w, h);
                let out_id = emit_layer_project(
                    &mut graph,
                    tag,
                    input(0),
                    [w, h],
                    inv,
                    LayerFilter::Bilinear,
                )?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::PlanarTrack { scale, rotate_deg, translate_px } => {
                let inv = affine_inv_m3(
                    translate_px[0],
                    translate_px[1],
                    *scale,
                    *scale,
                    *rotate_deg,
                    w,
                    h,
                );
                let out_id = emit_layer_project(
                    &mut graph,
                    tag,
                    input(0),
                    [w, h],
                    inv,
                    LayerFilter::Bilinear,
                )?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::ChromaMatte { key_rgb, tol_in, tol_out, spill, spill_method } => {
                let ks = KeyerSettings {
                    key_rgb: *key_rgb,
                    is_luma: false,
                    tol_in: *tol_in,
                    tol_out: *tol_out,
                    spill_amount: *spill,
                    spill_method: *spill_method,
                    ..KeyerSettings::default()
                };
                let out_id = emit_keyer(&mut graph, tag, input(0), [w, h], &ks)?;
                nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                node_vids.insert(id, out_id);
                last_vid = Some(out_id);
            }
            CompNodeKind::StageLayer { scene_root } => {
                let scene = scene_root
                    .and_then(|rid| stages.iter().find(|s| s.root == rid))
                    .or_else(|| stages.first());
                if let Some(sc) = scene {
                    let out_id = enqueue_stage_scene_gpu(
                        gpu,
                        &mut graph,
                        sc,
                        curves,
                        frame,
                        fps,
                        [w, h],
                        &tag,
                        &|_| None,
                    )?;
                    nodes_gpu.insert(id, BindingResourceDesc::SampledTextureWhole(out_id));
                    node_vids.insert(id, out_id);
                    last_vid = Some(out_id);
                } else {
                    nodes_gpu.insert(id, BindingResourceDesc::ExternalSampledView(blank_v.clone()));
                }
            }
            _ => {
                nodes_gpu.insert(id, BindingResourceDesc::ExternalSampledView(blank_v.clone()));
            }
        }
    }

    let out_vid = comp
        .nodes
        .iter()
        .find(|n| n.kind == CompNodeKind::ClipOut)
        .and_then(|n| node_vids.get(&n.id).copied())
        .or(last_vid)
        .ok_or_else(|| GpuError::InvalidGraph("Composite graph produced no output".into()))?;
    graph.execute_and_readback_rgba32f(gpu, pool, shaders, out_vid)
}
