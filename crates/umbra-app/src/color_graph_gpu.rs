//! GPU render-graph compiler for Color page node graphs (`SPEC_COLOR_PAGE.md` §5–§6, M4-03).
//!
//! Compiles `PreClipGroup`, `Clip`, `PostClipGroup`, and `Timeline` grades into
//! `umbra_gpu::graph::RenderGraph` compute passes (`primaries.wgsl`, `log_wheels.wgsl`,
//! `node_mixers.wgsl`, `csc.wgsl`, `compositing/layer_transform.wgsl`), mirroring
//! `umbra_color::node_graph` exactly.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use umbra_color::gamut::DMat3;
use umbra_color::luma::LumaWeights;
use umbra_color::node_graph::{
    CompileMode, CorrectorStagePlan, GradeError, combined_offset, fused_primaries, incoming_edges,
    plan_corrector_stage, resolve_analytic_cst_space, resolve_shared_corrector, split_hue_sat,
    split_lgg_contrast, validate_corrector_support,
};
use umbra_core::color_graph::{
    ColorNode, ColorNodeKind, Corrector, Edge, Grade, GradeOwner, KeyOp, KeyTab, NodeGraph,
    NodeSizing, Port, Primaries as PrimariesParams,
};
use umbra_core::ids::{ColorNodeId, TimelineId};
use umbra_core::project::{ColorScience, Project};
use umbra_core::timeline::{Clip, CompositeMode};
use umbra_gpu::device::GpuDevice;
use umbra_gpu::graph::{
    BindingResourceDesc, ComputePassDesc, ImageDesc, PassBindingDesc, RenderGraph, VirtualImageId,
};
use umbra_gpu::memory::MemPool;
use umbra_gpu::wgpu;

use crate::render_ref::RenderError;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PrimariesUniform {
    lift: [f32; 4],
    gamma: [f32; 4],
    gain: [f32; 4],
    offset: [f32; 4],
    luma_k: [f32; 4],
    cphs: [f32; 4],
    misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PrimariesExtrasUniform {
    wb0: [f32; 4],
    wb1: [f32; 4],
    wb2: [f32; 4],
    mx0: [f32; 4],
    mx1: [f32; 4],
    mx2: [f32; 4],
    luma_k: [f32; 4],
    flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrZoneUniform {
    a: [f32; 4],
    b: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct HdrUniform {
    zones: [HdrZoneUniform; 7],
    pivot: [f32; 4],
    luma_k: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CurveUniform {
    intensity: [f32; 4],
    luma_k: [f32; 4],
    misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LogUniform {
    shadow: [f32; 4],
    midtone: [f32; 4],
    highlight: [f32; 4],
    offset: [f32; 4],
    ranges: [f32; 4],
    soft: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MixUniform {
    a: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CscUniform {
    m0: [f32; 4],
    m1: [f32; 4],
    m2: [f32; 4],
    tf: [f32; 4],
    mode: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct XfUniform {
    rows: [[f32; 4]; 5],
}

/// Luma coefficients for grading (`SPEC_COLOR_PAGE.md` §3.4).
#[must_use]
pub(crate) const fn project_luma_weights(project: &Project) -> LumaWeights {
    match project.settings.output_space {
        umbra_core::project::OutputSpace::Rec2100Pq1000
        | umbra_core::project::OutputSpace::Rec2100Hlg => umbra_color::luma::BT2020,
        _ => umbra_color::luma::BT709,
    }
}

/// Active non-bypassed clip-level grades in evaluation order: Pre-Clip, Clip, Post-Clip.
#[must_use]
pub(crate) fn clip_level_grades<'a>(project: &'a Project, clip: &Clip) -> Vec<&'a Grade> {
    let mut out = Vec::new();
    let find = |owner: GradeOwner| -> Option<&'a Grade> {
        project.grades.iter().find(|(o, g)| *o == owner && !g.bypass).map(|(_, g)| g)
    };
    if !clip.color_group.is_empty()
        && let Some(g) = find(GradeOwner::PreClipGroup(clip.color_group.clone()))
    {
        out.push(g);
    }
    if let Some(g) = find(GradeOwner::Clip(clip.id)) {
        out.push(g);
    }
    if !clip.color_group.is_empty()
        && let Some(g) = find(GradeOwner::PostClipGroup(clip.color_group.clone()))
    {
        out.push(g);
    }
    out
}

/// Active non-bypassed timeline-level grade (after compositing, before output transform).
#[must_use]
pub(crate) fn timeline_level_grade(project: &Project, tl_id: TimelineId) -> Option<&Grade> {
    let owner = GradeOwner::Timeline(tl_id);
    project.grades.iter().find(|(o, g)| *o == owner && !g.bypass).map(|(_, g)| g)
}

/// Active `NodeGraph` of `grade`.
#[must_use]
pub(crate) fn active_graph(grade: &Grade) -> Option<&NodeGraph> {
    grade.versions.get(grade.active_version).or_else(|| grade.versions.first()).map(|(_, g)| g)
}

/// Collect all `Grade` values for shared-node lookup.
#[must_use]
pub(crate) fn all_grades(project: &Project) -> Vec<Grade> {
    project.grades.iter().map(|(_, g)| g.clone()).collect()
}

/// Transfer id of the grading space used to bracket grades (`SPEC_COLOR_PAGE.md` §3.1, §4.1).
#[must_use]
pub(crate) const fn grading_transfer_id(cs: ColorScience) -> i32 {
    match cs {
        ColorScience::UmbraManaged => 1, // Umbra Intermediate
        ColorScience::AcesCct => 2,      // ACEScct
        ColorScience::Unmanaged => 0,    // direct
    }
}

pub(crate) fn map_grade_err(e: GradeError) -> RenderError {
    match e {
        GradeError::Unsupported(s) => RenderError::Unsupported(s),
        other => RenderError::Media(other.to_string()),
    }
}

/// Evaluate a slice of grades on the CPU reference (handles grading-space encode/decode).
pub(crate) fn eval_grades_cpu(
    project: &Project,
    grades: &[&Grade],
    (w, h): (u32, u32),
    rgba: Vec<[f32; 4]>,
    weights: LumaWeights,
) -> Result<Vec<[f32; 4]>, RenderError> {
    if grades.is_empty() {
        return Ok(rgba);
    }
    let cs = project.settings.color_science;
    let tf = grading_transfer_id(cs);
    let enc = |v: f32| match tf {
        1 => umbra_color::transfer::umbra_intermediate::encode(f64::from(v)) as f32,
        2 => umbra_color::transfer::acescct::encode(f64::from(v)) as f32,
        _ => v,
    };
    let dec = |v: f32| match tf {
        1 => umbra_color::transfer::umbra_intermediate::decode(f64::from(v)) as f32,
        2 => umbra_color::transfer::acescct::decode(f64::from(v)) as f32,
        _ => v,
    };
    let shared = all_grades(project);
    let mut cur = rgba;
    for grade in grades {
        let Some(ng) = active_graph(grade) else { continue };
        let clip_alpha: Vec<f32> = cur.iter().map(|p| p[3]).collect();
        let src_rgb: Vec<[f32; 3]> =
            cur.iter().map(|p| [enc(p[0]), enc(p[1]), enc(p[2])]).collect();
        let src = umbra_color::node_graph::GradeImage {
            width: w,
            height: h,
            rgb: src_rgb,
            key: clip_alpha.clone(),
        };
        let out = umbra_color::node_graph::eval_node_graph(
            ng,
            &src,
            &shared,
            weights,
            CompileMode::Auto,
            0,
        )
        .map_err(map_grade_err)?;
        let out_alpha = if output_has_key_edge(ng) { &out.key } else { &clip_alpha };
        cur = out
            .rgb
            .iter()
            .enumerate()
            .map(|(i, c)| [dec(c[0]), dec(c[1]), dec(c[2]), out_alpha[i]])
            .collect();
    }
    Ok(cur)
}

fn output_has_key_edge(ng: &NodeGraph) -> bool {
    ng.nodes.iter().find(|n| matches!(n.kind, ColorNodeKind::Output)).is_some_and(|out| {
        ng.edges.iter().any(|e| e.to.0 == out.id && matches!(e.to.1, Port::Key(_)))
    })
}

/// Enqueue a slice of grades on the GPU `RenderGraph`, bracketing in grading space.
#[allow(clippy::too_many_arguments)]
pub(crate) fn enqueue_grades_gpu(
    gpu: &GpuDevice,
    graph: &mut RenderGraph,
    project: &Project,
    grades: &[&Grade],
    src: VirtualImageId,
    (w, h): (u32, u32),
    weights: LumaWeights,
    tag: &str,
) -> Result<VirtualImageId, RenderError> {
    if grades.is_empty() {
        return Ok(src);
    }
    let cs = project.settings.color_science;
    let tf = grading_transfer_id(cs);
    let shared = all_grades(project);
    let mut cur = src;
    let mut counter = 0usize;
    for (gi, grade) in grades.iter().enumerate() {
        let Some(ng) = active_graph(grade) else { continue };
        let clip_alpha = cur;
        let graded_in = if tf != 0 {
            let enc = graph.create_image(ImageDesc::rgba32f(w, h, format!("{tag}_enc_{gi}")))?;
            add_csc(
                graph,
                cur,
                enc,
                &format!("{tag}_enc_{gi}"),
                DMat3::IDENTITY,
                [0.0, tf as f32, 0.0, 100.0],
                [0.0; 4],
            )?;
            enc
        } else {
            cur
        };
        let mut compiler = GpuGraphCompiler {
            gpu,
            graph,
            shared: &shared,
            weights,
            dims: (w, h),
            tag,
            counter: &mut counter,
        };
        let graded_out = compiler.compile(ng, graded_in, 0)?;
        let out_rgb = if tf != 0 {
            let dec = graph.create_image(ImageDesc::rgba32f(w, h, format!("{tag}_dec_{gi}")))?;
            add_csc(
                graph,
                graded_out,
                dec,
                &format!("{tag}_dec_{gi}"),
                DMat3::IDENTITY,
                [tf as f32, 0.0, 0.0, 100.0],
                [0.0; 4],
            )?;
            dec
        } else {
            graded_out
        };
        if output_has_key_edge(ng) {
            cur = out_rgb;
        } else {
            // Preserve original clip alpha (`SPEC_COLOR 6.7`): force .a=1 then multiply by clip_alpha.a.
            let rgb_a1 = graph.create_image(ImageDesc::rgba32f(w, h, format!("{tag}_a1_{gi}")))?;
            add_mix(
                graph,
                out_rgb,
                out_rgb,
                out_rgb,
                rgb_a1,
                &format!("{tag}_a1_{gi}"),
                [6.0, 0.0, 1.0, 0.0],
            )?;
            let restored =
                graph.create_image(ImageDesc::rgba32f(w, h, format!("{tag}_alpha_{gi}")))?;
            add_mix(
                graph,
                rgb_a1,
                clip_alpha,
                rgb_a1,
                restored,
                &format!("{tag}_alpha_{gi}"),
                [7.0, 1.0, 0.0, 1.0],
            )?;
            cur = restored;
        }
    }
    Ok(cur)
}

struct GpuGraphCompiler<'a, 'g> {
    gpu: &'a GpuDevice,
    graph: &'g mut RenderGraph,
    shared: &'a [Grade],
    weights: LumaWeights,
    dims: (u32, u32),
    tag: &'a str,
    counter: &'a mut usize,
}

impl GpuGraphCompiler<'_, '_> {
    fn next_name(&mut self, prefix: &str) -> String {
        let n = *self.counter;
        *self.counter += 1;
        format!("{}_{prefix}_{n}", self.tag)
    }

    fn new_img(&mut self, prefix: &str) -> Result<VirtualImageId, RenderError> {
        let name = self.next_name(prefix);
        Ok(self.graph.create_image(ImageDesc::rgba32f(self.dims.0, self.dims.1, name))?)
    }

    fn compile(
        &mut self,
        ng: &NodeGraph,
        source: VirtualImageId,
        depth: usize,
    ) -> Result<VirtualImageId, RenderError> {
        if depth > 8 {
            return Err(RenderError::Unsupported("compound color node depth > 8".into()));
        }
        let order =
            ng.topo_order().ok_or_else(|| RenderError::Media("color graph cycle".into()))?;
        let node_map: BTreeMap<ColorNodeId, &ColorNode> =
            ng.nodes.iter().map(|n| (n.id, n)).collect();
        let mut outputs: HashMap<(ColorNodeId, Port), VirtualImageId> = HashMap::new();
        let mut key_outs: HashMap<ColorNodeId, VirtualImageId> = HashMap::new();
        let mut final_out: Option<VirtualImageId> = None;

        for id in order {
            let node = node_map
                .get(&id)
                .copied()
                .ok_or_else(|| RenderError::Media(format!("missing node {id:?}")))?;
            let rgb_ins = incoming_edges(ng, id, false);
            let key_ins = incoming_edges(ng, id, true);
            let get_rgb = |i: usize| -> VirtualImageId {
                rgb_ins.get(i).and_then(|e| outputs.get(&e.from).copied()).unwrap_or(source)
            };
            let get_key = |i: usize| -> Option<VirtualImageId> {
                key_ins.get(i).and_then(|e| {
                    outputs.get(&e.from).copied().or_else(|| key_outs.get(&e.from.0).copied())
                })
            };

            if !node.enabled && !matches!(node.kind, ColorNodeKind::Source | ColorNodeKind::Output)
            {
                let pass = get_rgb(0);
                key_outs.insert(id, pass);
                outputs.insert((id, Port::Rgb(0)), pass);
                outputs.insert((id, Port::Key(0)), pass);
                continue;
            }

            match &node.kind {
                ColorNodeKind::Source => {
                    key_outs.insert(id, source);
                    outputs.insert((id, Port::Rgb(0)), source);
                    outputs.insert((id, Port::Key(0)), source);
                }
                ColorNodeKind::Output => {
                    let rgb = get_rgb(0);
                    final_out = Some(if let Some(k) = get_key(0) {
                        self.combine_rgb_and_key(rgb, k)?
                    } else {
                        rgb
                    });
                }
                ColorNodeKind::Corrector(c) => {
                    let out = self.emit_corrector(c, get_rgb(0), get_key(0), false)?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::Outside { of, corrector } => {
                    let k = get_key(0).or_else(|| key_outs.get(of).copied());
                    let out = self.emit_corrector(corrector, get_rgb(0), k, true)?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::Shared { shared } => {
                    let c = resolve_shared_corrector(self.shared, *shared).ok_or_else(|| {
                        RenderError::Media(format!("shared grade {shared:?} not found"))
                    })?;
                    let out = self.emit_corrector(c, get_rgb(0), get_key(0), false)?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::Compound { graph: sub } => {
                    let out = self.compile(sub, get_rgb(0), depth + 1)?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::ParallelMixer { .. } => {
                    let n = rgb_ins.len().max(1);
                    let base = find_parallel_base_gpu(ng, &rgb_ins, &outputs, source);
                    let w = 1.0 / n as f32;
                    let mut acc = base;
                    for i in 0..rgb_ins.len() {
                        let branch = get_rgb(i);
                        let next = self.new_img("pmix")?;
                        let name = self.next_name("pmix_p");
                        add_mix(self.graph, acc, branch, base, next, &name, [1.0, 0.0, w, 1.0])?;
                        acc = next;
                    }
                    key_outs.insert(id, acc);
                    outputs.insert((id, Port::Rgb(0)), acc);
                    outputs.insert((id, Port::Key(0)), acc);
                }
                ColorNodeKind::LayerMixer { modes } => {
                    let mut acc = get_rgb(0);
                    for i in 1..rgb_ins.len() {
                        let top = get_rgb(i);
                        let m =
                            modes.get(i).copied().unwrap_or(CompositeMode::Normal) as u32 as f32;
                        let next = self.new_img("lmix")?;
                        let name = self.next_name("lmix_p");
                        add_mix(self.graph, acc, top, acc, next, &name, [2.0, m, 0.0, 1.0])?;
                        acc = next;
                    }
                    key_outs.insert(id, acc);
                    outputs.insert((id, Port::Rgb(0)), acc);
                    outputs.insert((id, Port::Key(0)), acc);
                }
                ColorNodeKind::KeyMixer { ops, gains } => {
                    let mut acc_k = if key_ins.is_empty() {
                        self.solid_key(source, 0.0)?
                    } else {
                        let first = get_key(0).unwrap_or(source);
                        let g0 = gains.first().copied().unwrap_or(1.0);
                        let op0 = ops.first().copied().unwrap_or(KeyOp::Add);
                        match op0 {
                            KeyOp::Multiply | KeyOp::Add => self.key_op(first, g0, 0.0, false)?,
                            KeyOp::Subtract => self.solid_key(source, 0.0)?,
                        }
                    };
                    for i in 1..key_ins.len() {
                        let raw_k = get_key(i).unwrap_or(source);
                        let gi = gains.get(i).copied().unwrap_or(1.0);
                        let ki = self.key_op(raw_k, gi, 0.0, false)?;
                        let mode = match ops.get(i).copied().unwrap_or(KeyOp::Add) {
                            KeyOp::Add => 0.0,
                            KeyOp::Subtract => 1.0,
                            KeyOp::Multiply => 2.0,
                        };
                        let next = self.new_img("kmix")?;
                        let name = self.next_name("kmix_p");
                        add_mix(self.graph, acc_k, ki, acc_k, next, &name, [3.0, mode, 0.0, 1.0])?;
                        acc_k = next;
                    }
                    let out = self.combine_rgb_and_key(source, acc_k)?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::Splitter => {
                    let inp = get_rgb(0);
                    for ch in 0..3u8 {
                        let out = self.new_img("split")?;
                        let name = self.next_name("split_p");
                        add_mix(
                            self.graph,
                            inp,
                            inp,
                            inp,
                            out,
                            &name,
                            [4.0, f32::from(ch), 0.0, 1.0],
                        )?;
                        outputs.insert((id, Port::Rgb(ch)), out);
                    }
                    key_outs.insert(id, inp);
                    outputs.insert((id, Port::Key(0)), inp);
                }
                ColorNodeKind::Combiner => {
                    let r = get_rgb(0);
                    let g = get_rgb(1);
                    let b = get_rgb(2);
                    let out = self.new_img("comb")?;
                    let name = self.next_name("comb_p");
                    add_mix(self.graph, r, g, b, out, &name, [5.0, 0.0, 0.0, 1.0])?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::ColorSpaceTransform { from, to, tone_map, gamut_map } => {
                    let (src_p, src_tf) = resolve_analytic_cst_space(from).ok_or_else(|| {
                        RenderError::Unsupported(format!("non-analytic CST source '{from}'"))
                    })?;
                    let (dst_p, dst_tf) = resolve_analytic_cst_space(to).ok_or_else(|| {
                        RenderError::Unsupported(format!("non-analytic CST target '{to}'"))
                    })?;
                    let mat = umbra_color::gamut::conversion(&src_p, &dst_p);
                    let out = self.new_img("cst")?;
                    let name = self.next_name("cst_p");
                    let mode = [
                        if *tone_map { 1.0 } else { 0.0 },
                        if *gamut_map { 1.0 } else { 0.0 },
                        10.0,
                        1.0,
                    ];
                    add_csc(
                        self.graph,
                        get_rgb(0),
                        out,
                        &name,
                        mat,
                        [src_tf.shader_id() as f32, dst_tf.shader_id() as f32, 0.0, 100.0],
                        mode,
                    )?;
                    key_outs.insert(id, out);
                    outputs.insert((id, Port::Rgb(0)), out);
                    outputs.insert((id, Port::Key(0)), out);
                }
                ColorNodeKind::CustomWgsl { name, .. } => {
                    return Err(RenderError::Unsupported(format!(
                        "CustomWgsl node '{name}' (M7-16)"
                    )));
                }
            }
        }
        Ok(final_out.unwrap_or(source))
    }

    fn emit_corrector(
        &mut self,
        c: &Corrector,
        inp: VirtualImageId,
        key_in: Option<VirtualImageId>,
        force_input_invert: bool,
    ) -> Result<VirtualImageId, RenderError> {
        validate_corrector_support(c).map_err(map_grade_err)?;

        // Compute effective node key in `.a` (`SPEC_COLOR 6.6`, M5-06).
        let key_tex = self.emit_node_key(inp, key_in, c, force_input_invert)?;

        let inp = match (&c.lut, c.lut_position) {
            (Some(path), umbra_core::color_graph::LutPosition::Pre) => {
                self.emit_node_lut(inp, path)?
            }
            _ => inp,
        };
        let mut pre = if c.primaries.temp.abs() > 1e-6 || c.primaries.tint.abs() > 1e-6 {
            self.emit_extras(inp, c, true, false)?
        } else {
            inp
        };
        if !umbra_color::node_graph::is_neutral_hdr(&c.hdr) {
            pre = self.emit_hdr_wheels(pre, &c.hdr)?;
        }

        let mut graded = match plan_corrector_stage(c, CompileMode::Auto) {
            CorrectorStagePlan::PassThrough => pre,
            CorrectorStagePlan::Fused => self.emit_primaries(pre, &fused_primaries(c))?,
            CorrectorStagePlan::Split => {
                let p1 = self.emit_primaries(pre, &split_lgg_contrast(c))?;
                let p2 = if umbra_color::node_graph::is_neutral_curves(&c.curves) {
                    p1
                } else {
                    self.emit_curves(p1, &c.curves)?
                };
                let mut log = c.log;
                log.offset = combined_offset(c);
                let p3 = self.emit_log_wheels(p2, &log, c.primaries.pivot)?;
                self.emit_primaries(p3, &split_hue_sat(c))?
            }
        };

        if c.primaries.color_boost.abs() > 1e-6 || !c.rgb_mixer.is_identity() {
            graded = self.emit_extras(graded, c, false, true)?;
        }
        if !umbra_color::color_warper::is_identity(&c.warper) {
            graded = self.emit_warper(graded, &c.warper)?;
        }
        if let Some(ref path) = c.lut
            && c.lut_position == umbra_core::color_graph::LutPosition::Post
        {
            graded = self.emit_node_lut(graded, path)?;
        }
        if umbra_color::node_graph::has_local_tone(&c.primaries) {
            graded = self.emit_local_tone(graded, &c.primaries)?;
        }
        if !umbra_color::blur::is_neutral(&c.blur) {
            graded = self.emit_blur_tab(graded, &c.blur)?;
        }

        // Mix input and graded RGB by node key, preserving effective node key in `.a`.
        let mixed = self.new_img("kmix_node")?;
        let mname = self.next_name("kmix_node_p");
        let graded_with_key = self.combine_rgb_and_key(graded, key_tex)?;
        add_mix(self.graph, inp, graded_with_key, inp, mixed, &mname, [0.0, 0.0, 0.0, 1.0])?;
        let out = self.combine_rgb_and_key(mixed, key_tex)?;
        Ok(match c.sizing {
            Some(s) if !s.is_identity() => self.emit_sizing(out, s)?,
            _ => out,
        })
    }

    fn emit_node_key(
        &mut self,
        inp: VirtualImageId,
        key_in: Option<VirtualImageId>,
        c: &Corrector,
        force_input_invert: bool,
    ) -> Result<VirtualImageId, RenderError> {
        let tab: &KeyTab = &c.key;
        let q = if !matches!(c.qualifier, umbra_core::color_graph::Qualifier::None) {
            let raw_q = self.emit_qualifier(inp, &c.qualifier, &c.matte_finesse)?;
            self.key_op(raw_q, tab.qualifier_gain, tab.qualifier_offset, tab.qualifier_invert)?
        } else {
            self.solid_key(inp, 1.0)?
        };
        let w = if c.windows.iter().any(|win| win.enabled) {
            self.emit_windows(inp, &c.windows)?
        } else {
            self.solid_key(inp, 1.0)?
        };
        let internal = self.new_img("kint")?;
        let iname = self.next_name("kint_p");
        let q_mode = if tab.qualifier_matte { 1.0 } else { 0.0 };
        add_mix(self.graph, q, w, q, internal, &iname, [7.0, q_mode, 0.0, 1.0])?;

        let kin = if let Some(k) = key_in {
            self.key_op(
                k,
                tab.input_gain,
                tab.input_offset,
                tab.input_invert || force_input_invert,
            )?
        } else {
            self.solid_key(inp, 1.0)?
        };
        let combined = self.new_img("kcomb")?;
        let cname = self.next_name("kcomb_p");
        let in_mode = if tab.input_matte { 1.0 } else { 0.0 };
        add_mix(self.graph, internal, kin, internal, combined, &cname, [7.0, in_mode, 0.0, 1.0])?;
        self.key_op(combined, tab.output_gain, tab.output_offset, tab.output_invert)
    }

    fn solid_key(
        &mut self,
        rgb_src: VirtualImageId,
        val: f32,
    ) -> Result<VirtualImageId, RenderError> {
        self.key_op(rgb_src, 0.0, val, false)
    }

    fn key_op(
        &mut self,
        src: VirtualImageId,
        gain: f32,
        offset: f32,
        invert: bool,
    ) -> Result<VirtualImageId, RenderError> {
        let out = self.new_img("keyop")?;
        let name = self.next_name("keyop_p");
        let mode = if invert { 1.0 } else { 0.0 };
        add_mix(self.graph, src, src, src, out, &name, [6.0, mode, offset, gain])?;
        Ok(out)
    }

    fn combine_rgb_and_key(
        &mut self,
        rgb: VirtualImageId,
        key: VirtualImageId,
    ) -> Result<VirtualImageId, RenderError> {
        // Store `key.a` into `rgb.a` without changing `rgb.rgb` via `op = 0`?
        // Actually `op = 7` copies `key.a` (with `acc = rgb` and `top = key`? No, op=7 combines `a` and `b`).
        // With `key_op(key, 1, 0)` we have `key.a`; `op = 7` mode 1 = `acc.a * top.a`.
        // To set `rgb.a = key.a` regardless of `rgb.a`, first force `rgb.a = 1.0` then multiply by `key.a`!
        let rgb_a1 = self.key_op(rgb, 0.0, 1.0, false)?;
        let out = self.new_img("attach_k")?;
        let name = self.next_name("attach_k_p");
        add_mix(self.graph, rgb_a1, key, rgb_a1, out, &name, [7.0, 1.0, 0.0, 1.0])?;
        Ok(out)
    }

    fn emit_primaries(
        &mut self,
        src: VirtualImageId,
        p: &PrimariesParams,
    ) -> Result<VirtualImageId, RenderError> {
        let out = self.new_img("prim")?;
        let name = self.next_name("prim_p");
        let u = PrimariesUniform {
            lift: [p.lift.r, p.lift.g, p.lift.b, p.lift.y],
            gamma: [p.gamma.r, p.gamma.g, p.gamma.b, p.gamma.y],
            gain: [p.gain.r, p.gain.g, p.gain.b, p.gain.y],
            offset: [p.offset[0], p.offset[1], p.offset[2], 0.0],
            luma_k: [self.weights.kr, self.weights.kg, self.weights.kb, 0.0],
            cphs: [p.contrast, p.pivot, p.saturation, p.hue],
            misc: [p.lum_mix, 0.0, 0.0, 0.0],
        };
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/primaries.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_extras(
        &mut self,
        src: VirtualImageId,
        c: &Corrector,
        do_wb: bool,
        do_post: bool,
    ) -> Result<VirtualImageId, RenderError> {
        let out = self.new_img("prim_ex")?;
        let name = self.next_name("prim_ex_p");
        let wb = if do_wb {
            umbra_color::primaries::temp_tint_matrix(c.primaries.temp, c.primaries.tint)
        } else {
            DMat3::IDENTITY
        };
        let do_mixer = do_post && !c.rgb_mixer.is_identity();
        let mx = umbra_color::primaries::rgb_mixer_matrix(&c.rgb_mixer);
        let boost = if do_post { c.primaries.color_boost } else { 0.0 };
        let u = PrimariesExtrasUniform {
            wb0: [wb.row(0).x as f32, wb.row(0).y as f32, wb.row(0).z as f32, 0.0],
            wb1: [wb.row(1).x as f32, wb.row(1).y as f32, wb.row(1).z as f32, 0.0],
            wb2: [wb.row(2).x as f32, wb.row(2).y as f32, wb.row(2).z as f32, 0.0],
            mx0: [mx[0][0], mx[0][1], mx[0][2], 0.0],
            mx1: [mx[1][0], mx[1][1], mx[1][2], 0.0],
            mx2: [mx[2][0], mx[2][1], mx[2][2], 0.0],
            luma_k: [self.weights.kr, self.weights.kg, self.weights.kb, 0.0],
            flags: [boost, if do_wb { 1.0 } else { 0.0 }, if do_mixer { 1.0 } else { 0.0 }, 0.0],
        };
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/primaries_extras.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_hdr_wheels(
        &mut self,
        src: VirtualImageId,
        h: &umbra_core::color_graph::HdrWheels,
    ) -> Result<VirtualImageId, RenderError> {
        // HDR wheels operate in scene-linear (`SPEC_COLOR 7.3`), bracketed with Umbra Intermediate.
        let lin_in = self.new_img("hdr_lin_in")?;
        let n_in = self.next_name("hdr_dec_p");
        add_csc(self.graph, src, lin_in, &n_in, DMat3::IDENTITY, [1.0, 0.0, 0.0, 100.0], [0.0; 4])?;
        let zs = umbra_color::hdr_wheels::zones_array(h);
        let u = HdrUniform {
            zones: std::array::from_fn(|i| HdrZoneUniform {
                a: [
                    if zs[i].enabled { 1.0 } else { 0.0 },
                    zs[i].range_stops,
                    zs[i].falloff,
                    zs[i].exposure_stops,
                ],
                b: [zs[i].chroma[0], zs[i].chroma[1], zs[i].saturation, 0.0],
            }),
            pivot: [h.zone_pivot_stops, h.black_offset, 0.0, 0.0],
            luma_k: [self.weights.kr, self.weights.kg, self.weights.kb, 0.0],
        };
        let lin_out = self.new_img("hdr_lin_out")?;
        let name = self.next_name("hdr_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/hdr_wheels.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(lin_in),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(lin_out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
            ],
        })?;
        let out = self.new_img("hdr_out")?;
        let n_out = self.next_name("hdr_enc_p");
        add_csc(
            self.graph,
            lin_out,
            out,
            &n_out,
            DMat3::IDENTITY,
            [0.0, 1.0, 0.0, 100.0],
            [0.0; 4],
        )?;
        Ok(out)
    }

    fn emit_windows(
        &mut self,
        src: VirtualImageId,
        windows: &[umbra_core::color_graph::PowerWindow],
    ) -> Result<VirtualImageId, RenderError> {
        let aspect = self.dims.0 as f32 / (self.dims.1.max(1) as f32);
        let enabled: Vec<_> = windows.iter().filter(|w| w.enabled).collect();
        let has_add = enabled.iter().any(|w| !w.mask_mode);
        let mut acc = self.solid_key(src, if has_add { 0.0 } else { 1.0 })?;
        for w in enabled {
            let (uni, poly) = umbra_color::power_window::pack_window_gpu(w, aspect);
            let poly_bytes = bytemuck::cast_slice(&poly);
            let pbuf = Arc::new(self.gpu.alloc_buffer(
                MemPool::RenderGraph,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-win-poly"),
                    size: poly_bytes.len().max(16) as u64,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ));
            self.gpu.queue().write_buffer(&pbuf, 0, poly_bytes);
            let win_out = self.new_img("win")?;
            let wname = self.next_name("win_p");
            self.graph.add_compute_pass(ComputePassDesc {
                name: wname,
                shader_path: "color/power_window.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::SampledTexture(src),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(win_out),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 1,
                        resource: BindingResourceDesc::ExternalReadOnlyBuffer(pbuf),
                    },
                ],
            })?;
            let next = self.new_img("win_acc")?;
            let nname = self.next_name("win_acc_p");
            if w.mask_mode {
                let inv_w = self.key_op(win_out, 1.0, 0.0, true)?;
                add_mix(self.graph, acc, inv_w, acc, next, &nname, [7.0, 1.0, 0.0, 1.0])?;
            } else {
                // Union multiple additive windows via `max(acc, win_out)` (`op = 7`, mode `2`).
                add_mix(self.graph, acc, win_out, acc, next, &nname, [7.0, 2.0, 0.0, 1.0])?;
            }
            acc = next;
        }
        Ok(acc)
    }

    fn emit_qualifier(
        &mut self,
        src: VirtualImageId,
        q: &umbra_core::color_graph::Qualifier,
        f: &umbra_core::color_graph::MatteFinesse,
    ) -> Result<VirtualImageId, RenderError> {
        use umbra_core::color_graph::{Qualifier, RangeSoft};
        let spatial = umbra_color::qualifier::has_spatial_finesse(f);
        let packed = if spatial {
            None
        } else {
            match q {
                Qualifier::Hsl { hue, sat, lum, use_hue, use_sat, use_lum } => Some((
                    *hue,
                    *sat,
                    *lum,
                    [f32::from(*use_hue), f32::from(*use_sat), f32::from(*use_lum)],
                )),
                Qualifier::Luma { lum } => {
                    Some((RangeSoft::default(), RangeSoft::default(), *lum, [0.0, 0.0, 1.0]))
                }
                _ => None,
            }
        };
        if let Some((hue, sat, lum, en)) = packed {
            let uni: [f32; 28] = [
                hue.low,
                hue.high,
                hue.low_soft,
                hue.high_soft,
                sat.low,
                sat.high,
                sat.low_soft,
                sat.high_soft,
                lum.low,
                lum.high,
                lum.low_soft,
                lum.high_soft,
                en[0],
                en[1],
                en[2],
                f32::from(f.invert),
                (f.clean_black / 100.0).clamp(0.0, 0.999),
                (f.clean_white / 100.0).clamp(0.0, 0.999),
                (f.black_clip / 100.0).clamp(0.0, 0.999),
                (f.white_clip / 100.0).clamp(0.001, 1.0),
                1.0,
                f.in_out_ratio / 100.0,
                0.0,
                0.0,
                self.weights.kr,
                self.weights.kg,
                self.weights.kb,
                0.0,
            ];
            let out = self.new_img("qual")?;
            let name = self.next_name("qual_p");
            self.graph.add_compute_pass(ComputePassDesc {
                name,
                shader_path: "color/qualifier.wgsl".to_owned(),
                entry_point: "cs_main".to_owned(),
                dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
                bindings: vec![
                    PassBindingDesc {
                        group: 0,
                        binding: 0,
                        resource: BindingResourceDesc::SampledTexture(src),
                    },
                    PassBindingDesc {
                        group: 0,
                        binding: 1,
                        resource: BindingResourceDesc::StorageWriteTexture(out),
                    },
                    PassBindingDesc {
                        group: 1,
                        binding: 0,
                        resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                    },
                ],
            })?;
            return Ok(out);
        }
        Err(RenderError::Unsupported(
            "RGB/3D qualifier or spatial Matte Finesse inside multi-pass GPU node graph (CPU reference ready, M5-02)".into(),
        ))
    }

    fn emit_node_lut(
        &mut self,
        src: VirtualImageId,
        path: &str,
    ) -> Result<VirtualImageId, RenderError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| RenderError::Media(format!("node LUT read '{path}': {e}")))?;
        let cube = umbra_color::lut::parse_cube(&text)
            .map_err(|e| RenderError::Media(format!("node LUT parse '{path}': {e}")))?;
        let n3 = cube.size_3d as u32;
        if n3 < 2 {
            return Err(RenderError::Media(format!("node LUT '{path}' has no 3D table")));
        }
        let rgba3: Vec<[f32; 4]> = cube.lut_3d.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
        let tex3 = self.gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("umbra-node-lut3d"),
                size: wgpu::Extent3d { width: n3, height: n3, depth_or_array_layers: n3 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex3,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&rgba3),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(n3 * 16),
                rows_per_image: Some(n3),
            },
            wgpu::Extent3d { width: n3, height: n3, depth_or_array_layers: n3 },
        );
        let view3 = Arc::new(tex3.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D3),
            ..Default::default()
        }));

        let has_1d = cube.lut_1d.len() >= 2;
        let n1 = if has_1d { cube.lut_1d.len() as u32 } else { 2 };
        let rgba1: Vec<[f32; 4]> = if has_1d {
            cube.lut_1d.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect()
        } else {
            vec![[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]]
        };
        let tex1 = self.gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("umbra-node-lut1d"),
                size: wgpu::Extent3d { width: n1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex1,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&rgba1),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(n1 * 16),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d { width: n1, height: 1, depth_or_array_layers: 1 },
        );
        let view1 = Arc::new(tex1.create_view(&wgpu::TextureViewDescriptor::default()));

        let uni: [f32; 16] = [
            n3 as f32,
            if has_1d { n1 as f32 } else { 0.0 },
            0.0,
            0.0,
            cube.shaper_min,
            cube.shaper_max,
            1.0,
            0.0,
            cube.domain_min[0],
            cube.domain_min[1],
            cube.domain_min[2],
            0.0,
            cube.domain_max[0],
            cube.domain_max[1],
            cube.domain_max[2],
            0.0,
        ];
        let out = self.new_img("lut")?;
        let name = self.next_name("lut_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/lut3d.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView3d(view3),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 2,
                    resource: BindingResourceDesc::ExternalSampledView(view1),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_local_tone(
        &mut self,
        src: VirtualImageId,
        p: &PrimariesParams,
    ) -> Result<VirtualImageId, RenderError> {
        let h_f = self.dims.1.max(1) as f32;
        let (sig_b, sig_m) = (0.01 * h_f, 0.02 * h_f);
        let rb = (3.0 * sig_b).ceil();
        let rm = (3.0 * sig_m).ceil();
        let lk = [self.weights.kr, self.weights.kg, self.weights.kb, 0.0];
        let u_h: [[f32; 4]; 3] = [[1.0, 0.0, 1.0, 0.0], [sig_b, sig_m, rb, rm], lk];
        let u_v: [[f32; 4]; 3] = [[0.0, 1.0, 0.0, 0.0], [sig_b, sig_m, rb, rm], lk];
        let bh = self.new_img("lt_bh")?;
        let bh_n = self.next_name("lt_bh_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name: bh_n,
            shader_path: "color/photo_blur.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(bh),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&u_h).to_vec()),
                },
            ],
        })?;
        let bv = self.new_img("lt_bv")?;
        let bv_n = self.next_name("lt_bv_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name: bv_n,
            shader_path: "color/photo_blur.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(bh),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(bv),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&u_v).to_vec()),
                },
            ],
        })?;
        let u_post: [[f32; 4]; 2] = [[p.midtone_detail, p.shadows, p.highlights, 1.0], lk];
        let out = self.new_img("lt_out")?;
        let o_n = self.next_name("lt_out_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name: o_n,
            shader_path: "color/local_tone.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&u_post).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTextureWhole(bv),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_blur_tab(
        &mut self,
        src: VirtualImageId,
        b: &umbra_core::color_graph::BlurTab,
    ) -> Result<VirtualImageId, RenderError> {
        let (sx, sy) = umbra_color::blur::blur_sigmas_px(b, self.dims.1);
        let (amount, mist_mix, coring, level) = umbra_color::blur::combine_params(b);
        let mode_id = match b.mode {
            umbra_core::color_graph::BlurMode::Blur => 0.0,
            umbra_core::color_graph::BlurMode::Sharpen => 1.0,
            umbra_core::color_graph::BlurMode::Mist => 2.0,
        };
        let blur_pair =
            |me: &mut Self, sig_x: f32, sig_y: f32| -> Result<VirtualImageId, RenderError> {
                let uh: [[f32; 4]; 2] = [[sig_x.max(1e-3), 1.0, 0.0, mode_id], [0.0; 4]];
                let uv: [[f32; 4]; 2] = [[sig_y.max(1e-3), 0.0, 1.0, mode_id], [0.0; 4]];
                let tmp = if sig_x > 1e-3 {
                    let t = me.new_img("blur_h")?;
                    let tn = me.next_name("blur_h_p");
                    me.graph.add_compute_pass(ComputePassDesc {
                        name: tn,
                        shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
                        entry_point: "cs_blur".to_owned(),
                        dispatch: [me.dims.0.div_ceil(8), me.dims.1.div_ceil(8), 1],
                        bindings: vec![
                            PassBindingDesc {
                                group: 0,
                                binding: 0,
                                resource: BindingResourceDesc::SampledTextureWhole(src),
                            },
                            PassBindingDesc {
                                group: 0,
                                binding: 1,
                                resource: BindingResourceDesc::StorageWriteTexture(t),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 0,
                                resource: BindingResourceDesc::Uniform(
                                    bytemuck::cast_slice(&uh).to_vec(),
                                ),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 1,
                                resource: BindingResourceDesc::SampledTextureWhole(src),
                            },
                        ],
                    })?;
                    t
                } else {
                    src
                };
                if sig_y > 1e-3 {
                    let v = me.new_img("blur_v")?;
                    let vn = me.next_name("blur_v_p");
                    me.graph.add_compute_pass(ComputePassDesc {
                        name: vn,
                        shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
                        entry_point: "cs_blur".to_owned(),
                        dispatch: [me.dims.0.div_ceil(8), me.dims.1.div_ceil(8), 1],
                        bindings: vec![
                            PassBindingDesc {
                                group: 0,
                                binding: 0,
                                resource: BindingResourceDesc::SampledTextureWhole(tmp),
                            },
                            PassBindingDesc {
                                group: 0,
                                binding: 1,
                                resource: BindingResourceDesc::StorageWriteTexture(v),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 0,
                                resource: BindingResourceDesc::Uniform(
                                    bytemuck::cast_slice(&uv).to_vec(),
                                ),
                            },
                            PassBindingDesc {
                                group: 1,
                                binding: 1,
                                resource: BindingResourceDesc::SampledTextureWhole(src),
                            },
                        ],
                    })?;
                    Ok(v)
                } else {
                    Ok(tmp)
                }
            };
        let same = (sx[0] - sx[1]).abs() < 1e-5
            && (sx[1] - sx[2]).abs() < 1e-5
            && (sy[0] - sy[1]).abs() < 1e-5
            && (sy[1] - sy[2]).abs() < 1e-5;
        let blurred = if same {
            blur_pair(self, sx[0], sy[0])?
        } else {
            let br = blur_pair(self, sx[0], sy[0])?;
            let bg = blur_pair(self, sx[1], sy[1])?;
            let bb = blur_pair(self, sx[2], sy[2])?;
            let merged = self.new_img("blur_rgb")?;
            let mn = self.next_name("blur_rgb_p");
            add_mix(self.graph, br, bg, bb, merged, &mn, [5.0, 0.0, 0.0, 1.0])?;
            merged
        };
        let u_comb: [[f32; 4]; 2] =
            [[amount[0], amount[1], amount[2], mode_id], [amount[0], mist_mix, coring, level]];
        let out = self.new_img("blur_out")?;
        let on = self.next_name("blur_out_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name: on,
            shader_path: "color/blur_sharpen_mist.wgsl".to_owned(),
            entry_point: "cs_combine".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(blurred),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::cast_slice(&u_comb).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::SampledTextureWhole(src),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_warper(
        &mut self,
        src: VirtualImageId,
        w: &umbra_core::color_graph::ColorWarper,
    ) -> Result<VirtualImageId, RenderError> {
        let field = umbra_color::color_warper::bake_field(w);
        let fw = umbra_color::color_warper::WARP_FIELD_W as u32;
        let fh = umbra_color::color_warper::WARP_FIELD_H as u32;
        let tex = self.gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("umbra-color-warper-field"),
                size: wgpu::Extent3d { width: fw, height: fh, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&field),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(fw * 16),
                rows_per_image: Some(fh),
            },
            wgpu::Extent3d { width: fw, height: fh, depth_or_array_layers: 1 },
        );
        let field_view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let uni: [f32; 8] = [
            fw as f32,
            fh as f32,
            w.max_sat.max(1e-4),
            0.0,
            self.weights.kr,
            self.weights.kg,
            self.weights.kb,
            0.0,
        ];
        let out = self.new_img("warp")?;
        let name = self.next_name("warp_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/color_warper.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&uni).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView(field_view),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_curves(
        &mut self,
        src: VirtualImageId,
        c: &umbra_core::color_graph::Curves,
    ) -> Result<VirtualImageId, RenderError> {
        let lut = umbra_color::curves::bake_curves_lut(c);
        let lw = umbra_color::curves::CURVE_LUT_WIDTH as u32;
        let lh = umbra_color::curves::CURVE_LUT_HEIGHT as u32;
        let tex = self.gpu.alloc_texture(
            MemPool::RenderGraph,
            &wgpu::TextureDescriptor {
                label: Some("umbra-curves-lut"),
                size: wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
        );
        self.gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&lut),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(lw * 16),
                rows_per_image: Some(lh),
            },
            wgpu::Extent3d { width: lw, height: lh, depth_or_array_layers: 1 },
        );
        let lut_view = Arc::new(tex.create_view(&wgpu::TextureViewDescriptor::default()));
        let u = CurveUniform {
            intensity: [
                c.intensity[0] / 100.0,
                c.intensity[1] / 100.0,
                c.intensity[2] / 100.0,
                c.intensity[3] / 100.0,
            ],
            luma_k: [self.weights.kr, self.weights.kg, self.weights.kb, 0.0],
            misc: [c.soft_clip_low, c.soft_clip_high, lw as f32, 0.0],
        };
        let out = self.new_img("curves")?;
        let name = self.next_name("curves_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/curves.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 1,
                    resource: BindingResourceDesc::ExternalSampledView(lut_view),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_log_wheels(
        &mut self,
        src: VirtualImageId,
        l: &umbra_core::color_graph::LogWheels,
        pivot: f32,
    ) -> Result<VirtualImageId, RenderError> {
        let out = self.new_img("log")?;
        let name = self.next_name("log_p");
        let u = LogUniform {
            shadow: [l.shadow[0], l.shadow[1], l.shadow[2], 0.0],
            midtone: [l.midtone[0], l.midtone[1], l.midtone[2], 0.0],
            highlight: [l.highlight[0], l.highlight[1], l.highlight[2], 0.0],
            offset: [l.offset[0], l.offset[1], l.offset[2], 0.0],
            ranges: [l.low_range, l.high_range, 1.0, pivot],
            soft: [l.low_soft, l.high_soft, 0.0, 0.0],
        };
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "color/log_wheels.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTexture(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
            ],
        })?;
        Ok(out)
    }

    fn emit_sizing(
        &mut self,
        src: VirtualImageId,
        s: NodeSizing,
    ) -> Result<VirtualImageId, RenderError> {
        let (w, h) = (self.dims.0 as f32, self.dims.1 as f32);
        let (sin_a, cos_a) = s.rotate_deg.to_radians().sin_cos();
        let zx = if s.zoom[0].abs() < 1e-6 { 1.0 } else { s.zoom[0] };
        let zy = if s.zoom[1].abs() < 1e-6 { 1.0 } else { s.zoom[1] };
        let sx = if s.flip_h { -1.0 } else { 1.0 };
        let sy = if s.flip_v { -1.0 } else { 1.0 };
        let cx = w * 0.5;
        let cy = h * 0.5;
        let ox = -cx - s.pan[0];
        let oy = -cy - s.pan[1];
        let h00 = sx * cos_a / zx;
        let h01 = sy * sin_a / zx;
        let h02 = (ox * sx * cos_a + oy * sy * sin_a) / zx + cx;
        let h10 = -sx * sin_a / zy;
        let h11 = sy * cos_a / zy;
        let h12 = (-ox * sx * sin_a + oy * sy * cos_a) / zy + cy;
        let u = XfUniform {
            rows: [
                [h00, h01, h02, 0.0],
                [h10, h11, h12, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0, 0.0], // bilinear filter = 1.0
                [0.0, 0.0, 0.0, 0.0],
            ],
        };
        let out = self.new_img("sizing")?;
        let name = self.next_name("sizing_p");
        self.graph.add_compute_pass(ComputePassDesc {
            name,
            shader_path: "compositing/layer_transform.wgsl".to_owned(),
            entry_point: "cs_main".to_owned(),
            dispatch: [self.dims.0.div_ceil(8), self.dims.1.div_ceil(8), 1],
            bindings: vec![
                PassBindingDesc {
                    group: 0,
                    binding: 0,
                    resource: BindingResourceDesc::SampledTextureWhole(src),
                },
                PassBindingDesc {
                    group: 0,
                    binding: 1,
                    resource: BindingResourceDesc::StorageWriteTexture(out),
                },
                PassBindingDesc {
                    group: 1,
                    binding: 0,
                    resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
                },
                PassBindingDesc::tile_info(),
            ],
        })?;
        Ok(out)
    }
}

fn find_parallel_base_gpu(
    graph: &NodeGraph,
    rgb_ins: &[&Edge],
    outputs: &HashMap<(ColorNodeId, Port), VirtualImageId>,
    fallback: VirtualImageId,
) -> VirtualImageId {
    if let Some(first) = rgb_ins.first()
        && let Some(parent_edge) = incoming_edges(graph, first.from.0, false).first()
        && let Some(&img) = outputs.get(&parent_edge.from)
    {
        return img;
    }
    fallback
}

fn add_mix(
    graph: &mut RenderGraph,
    acc: VirtualImageId,
    top: VirtualImageId,
    base: VirtualImageId,
    dst: VirtualImageId,
    name: &str,
    a: [f32; 4],
) -> Result<(), RenderError> {
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let u = MixUniform { a };
    graph.add_compute_pass(ComputePassDesc {
        name: name.to_owned(),
        shader_path: "color/node_mixers.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [desc.width.div_ceil(8), desc.height.div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(acc),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
            },
            PassBindingDesc {
                group: 1,
                binding: 1,
                resource: BindingResourceDesc::SampledTexture(top),
            },
            PassBindingDesc {
                group: 1,
                binding: 2,
                resource: BindingResourceDesc::SampledTexture(base),
            },
        ],
    })?;
    Ok(())
}

fn add_csc(
    graph: &mut RenderGraph,
    src: VirtualImageId,
    dst: VirtualImageId,
    name: &str,
    m: DMat3,
    tf: [f32; 4],
    mode: [f32; 4],
) -> Result<(), RenderError> {
    let desc = graph.image_desc(dst).ok_or(RenderError::InvalidDimensions(0, 0))?;
    let u = CscUniform {
        m0: [m.row(0).x as f32, m.row(0).y as f32, m.row(0).z as f32, 0.0],
        m1: [m.row(1).x as f32, m.row(1).y as f32, m.row(1).z as f32, 0.0],
        m2: [m.row(2).x as f32, m.row(2).y as f32, m.row(2).z as f32, 0.0],
        tf,
        mode,
    };
    graph.add_compute_pass(ComputePassDesc {
        name: name.to_owned(),
        shader_path: "color/csc.wgsl".to_owned(),
        entry_point: "cs_main".to_owned(),
        dispatch: [desc.width.div_ceil(8), desc.height.div_ceil(8), 1],
        bindings: vec![
            PassBindingDesc {
                group: 0,
                binding: 0,
                resource: BindingResourceDesc::SampledTexture(src),
            },
            PassBindingDesc {
                group: 0,
                binding: 1,
                resource: BindingResourceDesc::StorageWriteTexture(dst),
            },
            PassBindingDesc {
                group: 1,
                binding: 0,
                resource: BindingResourceDesc::Uniform(bytemuck::bytes_of(&u).to_vec()),
            },
        ],
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::color_graph::{Corrector, LogWheels, Rgby};
    use umbra_core::ids::{ClipId, ColorNodeId, GradeId};
    use umbra_core::time::{FrameRange, Rational};
    use umbra_core::timeline::{ClipSource, Generator, Timeline};
    use umbra_gpu::device::GpuConfig;

    fn node(id: u128, num: u16, kind: ColorNodeKind) -> ColorNode {
        ColorNode {
            id: ColorNodeId::from_u128(id),
            label_number: num,
            label: String::new(),
            enabled: true,
            position: [num as f32 * 160.0, 0.0],
            kind,
        }
    }

    fn edge(from: u128, fp: Port, to: u128, tp: Port) -> Edge {
        Edge { from: (ColorNodeId::from_u128(from), fp), to: (ColorNodeId::from_u128(to), tp) }
    }

    fn base_project(graph: NodeGraph, shared: Vec<(GradeOwner, Grade)>) -> Project {
        let mut p = Project::new("ng_golden");
        p.settings.timeline_width = 64;
        p.settings.timeline_height = 36;
        let mut tl = Timeline::new("Main", Rational::FPS_24);
        let mut clip = Clip::new(
            "grad",
            ClipSource::Generator(Generator::Gradient {
                from: [0.05, 0.12, 0.35, 1.0],
                to: [0.85, 0.55, 0.18, 1.0],
                angle_deg: 25.0,
            }),
            FrameRange::new(0, 12),
        );
        clip.id = ClipId::from_u128(100);
        clip.has_grade = true;
        clip.color_group = "G1".to_owned();
        let gid = GradeId::from_u128(500);
        p.grades.extend(shared);
        p.grades.push((
            GradeOwner::Clip(clip.id),
            Grade {
                id: gid,
                versions: vec![("v1".into(), graph)],
                active_version: 0,
                bypass: false,
            },
        ));
        let _ = tl.video_tracks[0].insert_clip(clip);
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        p
    }

    /// The 12 reference graphs for `VG-CLR-006` (`SPEC_COLOR_PAGE.md` §14).
    fn twelve_reference_projects() -> Vec<(&'static str, Project)> {
        let rgb0 = Port::Rgb(0);
        let key0 = Port::Key(0);
        let src_out = || (node(1, 0, ColorNodeKind::Source), node(99, 0, ColorNodeKind::Output));
        let corr = |lift: f32, gamma: f32, gain: f32, sat: f32, hue: f32, out_gain: f32| {
            let mut c = Corrector::default();
            c.primaries.lift.y = lift;
            c.primaries.gamma.y = gamma;
            c.primaries.gain.y = gain;
            c.primaries.saturation = sat;
            c.primaries.hue = hue;
            c.key.output_gain = out_gain;
            ColorNodeKind::Corrector(Box::new(c))
        };

        let mut list = Vec::new();
        // 1. Identity
        let (s, o) = src_out();
        list.push((
            "01_identity",
            base_project(
                NodeGraph {
                    nodes: vec![s, node(2, 1, ColorNodeKind::Corrector(Box::default())), o],
                    edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
                },
                vec![],
            ),
        ));
        // 2. Serial two nodes
        let (s, o) = src_out();
        list.push((
            "02_serial_two",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.03, 0.1, 1.1, 55.0, 50.0, 1.0)),
                        node(3, 2, corr(-0.02, -0.05, 1.05, 45.0, 54.0, 1.0)),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(2, rgb0, 3, rgb0),
                        edge(3, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 3. Split compile (Log S/M/H non-zero)
        let (s, o) = src_out();
        let mut c3 = Corrector::default();
        c3.primaries.gain.y = 1.2;
        c3.primaries.contrast = 1.15;
        c3.primaries.saturation = 60.0;
        c3.log = LogWheels {
            shadow: [0.02, -0.01, 0.03],
            midtone: [0.01, 0.02, -0.01],
            highlight: [-0.02, 0.01, 0.0],
            offset: [0.01, 0.0, -0.01],
            low_range: 0.333,
            high_range: 0.550,
            low_soft: 0.0,
            high_soft: 0.0,
        };
        list.push((
            "03_serial_split_log",
            base_project(
                NodeGraph {
                    nodes: vec![s, node(2, 1, ColorNodeKind::Corrector(Box::new(c3))), o],
                    edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
                },
                vec![],
            ),
        ));
        // 4. Disabled middle node
        let (s, o) = src_out();
        let mut off = node(3, 2, corr(0.2, 0.5, 2.0, 0.0, 80.0, 1.0));
        off.enabled = false;
        list.push((
            "04_serial_disabled",
            base_project(
                NodeGraph {
                    nodes: vec![s, node(2, 1, corr(0.02, 0.05, 1.0, 50.0, 50.0, 1.0)), off, o],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(2, rgb0, 3, rgb0),
                        edge(3, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 5. Parallel two branches
        let (s, o) = src_out();
        list.push((
            "05_parallel_two",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.05, 0.1, 1.0, 50.0, 50.0, 1.0)),
                        node(3, 2, corr(-0.02, 0.0, 1.25, 65.0, 45.0, 1.0)),
                        node(4, 3, ColorNodeKind::ParallelMixer { inputs: 2 }),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(1, rgb0, 3, rgb0),
                        edge(2, rgb0, 4, Port::Rgb(0)),
                        edge(3, rgb0, 4, Port::Rgb(1)),
                        edge(4, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 6. Parallel three branches
        let (s, o) = src_out();
        list.push((
            "06_parallel_three",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.02, 0.0, 1.1, 70.0, 50.0, 1.0)),
                        node(3, 2, corr(0.0, 0.15, 0.9, 50.0, 60.0, 1.0)),
                        node(4, 3, corr(-0.01, -0.05, 1.2, 30.0, 40.0, 1.0)),
                        node(5, 4, ColorNodeKind::ParallelMixer { inputs: 3 }),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(1, rgb0, 3, rgb0),
                        edge(1, rgb0, 4, rgb0),
                        edge(2, rgb0, 5, Port::Rgb(0)),
                        edge(3, rgb0, 5, Port::Rgb(1)),
                        edge(4, rgb0, 5, Port::Rgb(2)),
                        edge(5, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 7. Layer Mixer Normal with Key Output Gain 0.5
        let (s, o) = src_out();
        list.push((
            "07_layer_normal_key",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.0, 0.0, 1.1, 50.0, 50.0, 1.0)),
                        node(3, 2, corr(0.1, 0.0, 0.8, 80.0, 65.0, 0.5)),
                        node(
                            4,
                            3,
                            ColorNodeKind::LayerMixer {
                                modes: vec![CompositeMode::Normal, CompositeMode::Normal],
                            },
                        ),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(1, rgb0, 3, rgb0),
                        edge(2, rgb0, 4, Port::Rgb(0)),
                        edge(3, rgb0, 4, Port::Rgb(1)),
                        edge(4, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 8. Layer Mixer Multiply + Screen
        let (s, o) = src_out();
        list.push((
            "08_layer_multiply_screen",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.0, 0.0, 1.0, 50.0, 50.0, 1.0)),
                        node(3, 2, corr(0.0, 0.0, 1.2, 60.0, 50.0, 0.6)),
                        node(4, 3, corr(0.05, 0.0, 0.9, 50.0, 45.0, 0.4)),
                        node(
                            5,
                            4,
                            ColorNodeKind::LayerMixer {
                                modes: vec![
                                    CompositeMode::Normal,
                                    CompositeMode::Multiply,
                                    CompositeMode::Screen,
                                ],
                            },
                        ),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(1, rgb0, 3, rgb0),
                        edge(1, rgb0, 4, rgb0),
                        edge(2, rgb0, 5, Port::Rgb(0)),
                        edge(3, rgb0, 5, Port::Rgb(1)),
                        edge(4, rgb0, 5, Port::Rgb(2)),
                        edge(5, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 9. Outside node
        let (s, o) = src_out();
        let mut co = Corrector::default();
        co.primaries.gain.r = 1.4;
        co.primaries.gain.b = 0.7;
        list.push((
            "09_outside_node",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.0, 0.1, 1.2, 65.0, 50.0, 0.6)),
                        node(
                            3,
                            2,
                            ColorNodeKind::Outside {
                                of: ColorNodeId::from_u128(2),
                                corrector: Box::new(co),
                            },
                        ),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(2, rgb0, 3, rgb0),
                        edge(2, key0, 3, key0),
                        edge(3, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 10. Key Mixer Add & Subtract
        let (s, o) = src_out();
        list.push((
            "10_key_mixer_add_sub",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, corr(0.0, 0.0, 1.0, 50.0, 50.0, 0.8)),
                        node(3, 2, corr(0.0, 0.0, 1.0, 50.0, 50.0, 0.3)),
                        node(
                            4,
                            3,
                            ColorNodeKind::KeyMixer {
                                ops: vec![KeyOp::Add, KeyOp::Subtract],
                                gains: vec![],
                            },
                        ),
                        node(5, 4, corr(0.05, 0.1, 1.3, 70.0, 55.0, 1.0)),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(1, rgb0, 3, rgb0),
                        edge(2, key0, 4, Port::Key(0)),
                        edge(3, key0, 4, Port::Key(1)),
                        edge(1, rgb0, 5, rgb0),
                        edge(4, key0, 5, key0),
                        edge(5, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 11. Splitter / Combiner
        let (s, o) = src_out();
        list.push((
            "11_splitter_combiner",
            base_project(
                NodeGraph {
                    nodes: vec![
                        s,
                        node(2, 1, ColorNodeKind::Splitter),
                        node(3, 2, corr(0.0, 0.0, 1.2, 50.0, 50.0, 1.0)),
                        node(4, 3, corr(0.02, 0.0, 0.9, 50.0, 50.0, 1.0)),
                        node(5, 4, corr(-0.01, 0.1, 1.1, 50.0, 50.0, 1.0)),
                        node(6, 5, ColorNodeKind::Combiner),
                        o,
                    ],
                    edges: vec![
                        edge(1, rgb0, 2, rgb0),
                        edge(2, Port::Rgb(0), 3, rgb0),
                        edge(2, Port::Rgb(1), 4, rgb0),
                        edge(2, Port::Rgb(2), 5, rgb0),
                        edge(3, rgb0, 6, Port::Rgb(0)),
                        edge(4, rgb0, 6, Port::Rgb(1)),
                        edge(5, rgb0, 6, Port::Rgb(2)),
                        edge(6, rgb0, 99, rgb0),
                    ],
                },
                vec![],
            ),
        ));
        // 12. Shared + Compound + Pre/Post/Timeline levels
        let (s, o) = src_out();
        let shared_id = GradeId::from_u128(777);
        let mut sc = Corrector::default();
        sc.primaries.gain = Rgby { r: 1.15, g: 1.0, b: 0.9, y: 1.0 };
        let shared_graph = NodeGraph {
            nodes: vec![
                node(1, 0, ColorNodeKind::Source),
                node(2, 1, ColorNodeKind::Corrector(Box::new(sc))),
                node(99, 0, ColorNodeKind::Output),
            ],
            edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
        };
        let sub_graph = NodeGraph {
            nodes: vec![
                node(1, 0, ColorNodeKind::Source),
                node(2, 1, corr(0.0, 0.05, 1.0, 60.0, 50.0, 1.0)),
                node(99, 0, ColorNodeKind::Output),
            ],
            edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
        };
        let mut pre_g = Grade {
            id: GradeId::from_u128(701),
            versions: vec![(
                "v1".into(),
                NodeGraph {
                    nodes: vec![
                        node(1, 0, ColorNodeKind::Source),
                        node(2, 1, corr(0.01, 0.0, 1.0, 50.0, 50.0, 1.0)),
                        node(99, 0, ColorNodeKind::Output),
                    ],
                    edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
                },
            )],
            active_version: 0,
            bypass: false,
        };
        let post_g = Grade {
            id: GradeId::from_u128(702),
            versions: vec![(
                "v1".into(),
                NodeGraph {
                    nodes: vec![
                        node(1, 0, ColorNodeKind::Source),
                        node(2, 1, corr(0.0, 0.02, 1.02, 52.0, 50.0, 1.0)),
                        node(99, 0, ColorNodeKind::Output),
                    ],
                    edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
                },
            )],
            active_version: 0,
            bypass: false,
        };
        let shared_entry = (
            GradeOwner::PreClipGroup("__shared__".into()),
            Grade {
                id: shared_id,
                versions: vec![("v1".into(), shared_graph)],
                active_version: 0,
                bypass: true,
            },
        );
        pre_g.bypass = false;
        let mut proj = base_project(
            NodeGraph {
                nodes: vec![
                    s,
                    node(2, 1, ColorNodeKind::Shared { shared: shared_id }),
                    node(3, 2, ColorNodeKind::Compound { graph: Box::new(sub_graph) }),
                    o,
                ],
                edges: vec![
                    edge(1, rgb0, 2, rgb0),
                    edge(2, rgb0, 3, rgb0),
                    edge(3, rgb0, 99, rgb0),
                ],
            },
            vec![
                shared_entry,
                (GradeOwner::PreClipGroup("G1".into()), pre_g),
                (GradeOwner::PostClipGroup("G1".into()), post_g),
            ],
        );
        if let Some(tl_id) = proj.active_timeline {
            proj.grades.push((
                GradeOwner::Timeline(tl_id),
                Grade {
                    id: GradeId::from_u128(703),
                    versions: vec![(
                        "v1".into(),
                        NodeGraph {
                            nodes: vec![
                                node(1, 0, ColorNodeKind::Source),
                                node(2, 1, corr(0.0, 0.0, 1.0, 55.0, 50.0, 1.0)),
                                node(99, 0, ColorNodeKind::Output),
                            ],
                            edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
                        },
                    )],
                    active_version: 0,
                    bypass: false,
                },
            ));
        }
        list.push(("12_shared_compound_levels", proj));
        list
    }

    /// `VG-CLR-006`: all 12 reference graphs render identically (GPU vs CPU max diff <= 1).
    #[test]
    fn node_graph_golden_twelve_graphs_match_cpu() -> Result<(), Box<dyn std::error::Error>> {
        let shaders_root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut gpu = crate::render_gpu::GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        for (name, project) in twelve_reference_projects() {
            let cpu = crate::render_ref::render_frame(&project, 0, None)?;
            let gpu_img = gpu.render_frame(&project, 0, None)?;
            assert_eq!(cpu.dimensions(), gpu_img.dimensions(), "{name}");
            let max_diff = cpu
                .pixels()
                .zip(gpu_img.pixels())
                .flat_map(|(a, b)| a.0.iter().zip(b.0.iter()).map(|(x, y)| x.abs_diff(*y)))
                .max()
                .unwrap_or(0);
            assert!(max_diff <= 1, "VG-CLR-006 {name}: GPU vs CPU max diff {max_diff} > 1");
        }
        Ok(())
    }

    #[test]
    fn node_graph_sharpen_unganged_rgb_matches_cpu() -> Result<(), Box<dyn std::error::Error>> {
        let mut c = Corrector::default();
        c.blur.mode = umbra_core::color_graph::BlurMode::Sharpen;
        c.blur.radius = [0.20, 0.35, 0.42];
        c.blur.scaling = [0.40, 0.10, 0.25];
        c.blur.hv_ratio = [0.35, 0.65, 0.50];
        let rgb0 = Port::Rgb(0);
        let project = base_project(
            NodeGraph {
                nodes: vec![
                    node(1, 0, ColorNodeKind::Source),
                    node(2, 1, ColorNodeKind::Corrector(Box::new(c))),
                    node(99, 0, ColorNodeKind::Output),
                ],
                edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
            },
            vec![],
        );
        let shaders_root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut gpu = crate::render_gpu::GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        let cpu = crate::render_ref::render_frame(&project, 0, None)?;
        let gpu_img = gpu.render_frame(&project, 0, None)?;
        let max_diff = cpu
            .pixels()
            .zip(gpu_img.pixels())
            .flat_map(|(a, b)| a.0.iter().zip(b.0.iter()).map(|(x, y)| x.abs_diff(*y)))
            .max()
            .unwrap_or(0);
        assert!(max_diff <= 1, "unganged sharpen GPU vs CPU max diff {max_diff} > 1");
        Ok(())
    }

    #[test]
    fn node_graph_lut_non_uniform_domain_matches_cpu() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = std::env::temp_dir().join("umbra_node_lut_domain_test.cube");
        let mut text = String::from(
            "TITLE \"NonUniformDomain\"\nLUT_3D_SIZE 5\nDOMAIN_MIN 0.0 0.25 -0.10\nDOMAIN_MAX 1.0 0.85 1.15\n",
        );
        for b in 0..5 {
            for g in 0..5 {
                for r in 0..5 {
                    let _ = std::fmt::Write::write_fmt(
                        &mut text,
                        format_args!(
                            "{:.5} {:.5} {:.5}\n",
                            r as f32 / 4.0,
                            g as f32 / 4.0,
                            b as f32 / 4.0
                        ),
                    );
                }
            }
        }
        std::fs::write(&tmp, text)?;
        let lut_corr =
            Corrector { lut: Some(tmp.to_string_lossy().into_owned()), ..Corrector::default() };
        let rgb0 = Port::Rgb(0);
        let project = base_project(
            NodeGraph {
                nodes: vec![
                    node(1, 0, ColorNodeKind::Source),
                    node(2, 1, ColorNodeKind::Corrector(Box::new(lut_corr))),
                    node(99, 0, ColorNodeKind::Output),
                ],
                edges: vec![edge(1, rgb0, 2, rgb0), edge(2, rgb0, 99, rgb0)],
            },
            vec![],
        );
        let shaders_root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let mut gpu = crate::render_gpu::GpuRenderer::new(&GpuConfig::from_env()?, shaders_root)?;
        let cpu = crate::render_ref::render_frame(&project, 0, None)?;
        let gpu_img = gpu.render_frame(&project, 0, None)?;
        let _ = std::fs::remove_file(&tmp);
        let max_diff = cpu
            .pixels()
            .zip(gpu_img.pixels())
            .flat_map(|(a, b)| a.0.iter().zip(b.0.iter()).map(|(x, y)| x.abs_diff(*y)))
            .max()
            .unwrap_or(0);
        assert!(max_diff <= 1, "non-uniform LUT domain GPU vs CPU max diff {max_diff} > 1");
        Ok(())
    }
}
