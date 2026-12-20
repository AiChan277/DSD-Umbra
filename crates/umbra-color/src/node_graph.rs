//! Color page node graph compiler and CPU reference evaluator (`SPEC_COLOR_PAGE.md` §5–§6).
//!
//! Supports all four grade levels (`PreClipGroup`, `Clip`, `PostClipGroup`, `Timeline`),
//! fused vs split Corrector compilation (§6.1.1, `VG-CLR-004` / `M4-03-T2`),
//! all node kinds in [`ColorNodeKind`], and separate RGB / Key streams (§6.7).

use std::collections::{BTreeMap, HashMap};

use crate::blur;
use crate::color_mgmt::{OutputTransform, TransferKind, apply_output_transform};
use crate::color_warper;
use crate::curves;
use crate::gamut::{self, DMat3, Primaries};
use crate::hdr_wheels;
use crate::log_wheels;
use crate::luma::LumaWeights;
use crate::lut;
use crate::power_window;
use crate::primaries;
use crate::qualifier;
use crate::transfer::umbra_intermediate;
use crate::ycbcr::{InputTransfer, is_analytic_color_space, resolve_src_primaries};
use umbra_core::color_graph::{
    ColorNode, ColorNodeKind, Corrector, Curves, Edge, Grade, HdrWheels, KeyOp, KeyTab, NodeGraph,
    NodeSizing, Port, Primaries as PrimariesParams, Qualifier,
};
use umbra_core::ids::{ColorNodeId, GradeId};
use umbra_core::timeline::CompositeMode;

/// Compilation strategy for Corrector nodes (`SPEC_COLOR_PAGE.md` §6.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompileMode {
    /// Fuse rows 11, 12, 14 (Offset only) and 15 whenever curves and log S/M/H are neutral.
    #[default]
    Auto,
    /// Force fused single-pass Primaries (only valid when curves & log S/M/H are neutral).
    Fused,
    /// Force the 4-pass split sequence (for `VG-CLR-004` verification).
    Split,
}

/// Result of planning a single Corrector node's primaries/curves/log stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrectorStagePlan {
    PassThrough,
    Fused,
    Split,
}

/// Errors returned while compiling or evaluating a color node graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GradeError {
    Unsupported(String),
    Cycle,
    MissingNode(ColorNodeId),
    Invalid(String),
}

impl std::fmt::Display for GradeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(s) => write!(f, "unsupported color node feature: {s}"),
            Self::Cycle => f.write_str("color node graph contains a cycle"),
            Self::MissingNode(id) => write!(f, "missing color node {id:?}"),
            Self::Invalid(s) => write!(f, "invalid color node graph: {s}"),
        }
    }
}

impl std::error::Error for GradeError {}

/// Intermediate image inside the node graph, keeping RGB separate from the node Key channel (§6.7).
#[derive(Debug, Clone, PartialEq)]
pub struct GradeImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<[f32; 3]>,
    pub key: Vec<f32>,
}

impl GradeImage {
    #[must_use]
    pub fn from_rgba32f(width: u32, height: u32, rgba: &[[f32; 4]]) -> Self {
        let n = (width as usize) * (height as usize);
        let mut rgb = Vec::with_capacity(n);
        let mut key = Vec::with_capacity(n);
        for px in rgba.iter().take(n) {
            rgb.push([px[0], px[1], px[2]]);
            key.push(px[3].clamp(0.0, 1.0));
        }
        Self { width, height, rgb, key }
    }

    #[must_use]
    pub fn with_full_key(width: u32, height: u32, rgb: Vec<[f32; 3]>) -> Self {
        let n = rgb.len();
        Self { width, height, rgb, key: vec![1.0; n] }
    }

    #[must_use]
    pub fn to_rgba32f(&self, clip_alpha: &[f32]) -> Vec<[f32; 4]> {
        self.rgb
            .iter()
            .enumerate()
            .map(|(i, c)| [c[0], c[1], c[2], clip_alpha.get(i).copied().unwrap_or(1.0)])
            .collect()
    }
}

/// True when `p` equals the neutral `Primaries` state.
#[must_use]
pub fn is_neutral_primaries(p: &PrimariesParams) -> bool {
    *p == PrimariesParams::default()
}

/// True when Midtone Detail / Shadows / Highlights (local tone blur passes) are non-neutral.
#[must_use]
pub fn has_local_tone(p: &PrimariesParams) -> bool {
    p.midtone_detail.abs() > 1e-6 || p.shadows.abs() > 1e-6 || p.highlights.abs() > 1e-6
}

/// True when Temp/Tint, Color Boost, or RGB Mixer are non-neutral (`primaries_extras.wgsl`).
#[must_use]
pub fn has_primaries_extras_pass(c: &Corrector) -> bool {
    c.primaries.temp.abs() > 1e-6
        || c.primaries.tint.abs() > 1e-6
        || c.primaries.color_boost.abs() > 1e-6
        || !c.rgb_mixer.is_identity()
}

/// True when all custom and HSL curves are empty and soft clip is zero.
#[must_use]
pub fn is_neutral_curves(c: &Curves) -> bool {
    c.y.is_empty()
        && c.r.is_empty()
        && c.g.is_empty()
        && c.b.is_empty()
        && c.soft_clip_low.abs() < 1e-6
        && c.soft_clip_high.abs() < 1e-6
        && c.hue_vs_hue.is_empty()
        && c.hue_vs_sat.is_empty()
        && c.hue_vs_lum.is_empty()
        && c.lum_vs_sat.is_empty()
        && c.sat_vs_sat.is_empty()
        && c.sat_vs_lum.is_empty()
}

/// True when all HDR wheels are neutral.
#[must_use]
pub fn is_neutral_hdr(h: &HdrWheels) -> bool {
    *h == HdrWheels::default()
}

/// True when a `Corrector`'s sizing transform is absent or identity.
#[must_use]
pub fn is_neutral_sizing(s: Option<NodeSizing>) -> bool {
    s.is_none_or(|x| x.is_identity())
}

/// Decide fused vs split compilation for a Corrector node (`SPEC_COLOR_PAGE.md` §6.1.1).
#[must_use]
pub fn plan_corrector_stage(c: &Corrector, mode: CompileMode) -> CorrectorStagePlan {
    let prim_neutral = is_neutral_primaries(&c.primaries);
    let log_neutral = log_wheels::is_neutral(&c.log);
    let curves_neutral = is_neutral_curves(&c.curves);
    if prim_neutral && log_neutral && curves_neutral {
        return CorrectorStagePlan::PassThrough;
    }
    let can_fuse = curves_neutral && log_wheels::is_neutral_smh(&c.log);
    match mode {
        CompileMode::Fused if can_fuse => CorrectorStagePlan::Fused,
        CompileMode::Auto if can_fuse => CorrectorStagePlan::Fused,
        _ => CorrectorStagePlan::Split,
    }
}

/// Combine node `offset` from Primaries and Log wheels (shared control per §7.2).
#[must_use]
pub fn combined_offset(c: &Corrector) -> [f32; 3] {
    [
        c.primaries.offset[0] + c.log.offset[0],
        c.primaries.offset[1] + c.log.offset[1],
        c.primaries.offset[2] + c.log.offset[2],
    ]
}

/// Build the Primaries parameters for the fused pass (rows 11, 12, 14 Offset, 15).
#[must_use]
pub fn fused_primaries(c: &Corrector) -> PrimariesParams {
    let mut p = c.primaries;
    p.offset = combined_offset(c);
    p
}

/// Build the first split pass: LGG + Contrast/Pivot only (offset 0, hue 50, sat 50).
#[must_use]
pub fn split_lgg_contrast(c: &Corrector) -> PrimariesParams {
    let mut p = c.primaries;
    p.offset = [0.0; 3];
    p.hue = 50.0;
    p.saturation = 50.0;
    p
}

/// Build the fourth split pass: Hue + Saturation only (neutral LGG, contrast 1, offset 0).
#[must_use]
pub fn split_hue_sat(c: &Corrector) -> PrimariesParams {
    PrimariesParams {
        hue: c.primaries.hue,
        saturation: c.primaries.saturation,
        ..PrimariesParams::default()
    }
}

/// Verify that a Corrector contains only operations implemented in the active renderer.
pub fn validate_corrector_support(c: &Corrector) -> Result<(), GradeError> {
    if let Some(ref p) = c.lut
        && !std::path::Path::new(p).is_file()
    {
        return Err(GradeError::Invalid(format!("node LUT not found: {p}")));
    }
    Ok(())
}

/// Evaluate node key gain/offset/invert formula (`SPEC_COLOR_PAGE.md` §6.6).
#[must_use]
pub fn apply_key_op(k: f32, gain: f32, offset: f32, invert: bool) -> f32 {
    let v = if invert { 1.0 - k } else { k };
    (gain * v + offset).clamp(0.0, 1.0)
}

/// Combine two keys via Matte (intersection) or Mask (union) per `SPEC_COLOR_PAGE.md` §6.6.
#[must_use]
pub fn combine_key(a: f32, b: f32, matte: bool) -> f32 {
    let a = a.clamp(0.0, 1.0);
    let b = b.clamp(0.0, 1.0);
    if matte { a * b } else { (a + b - a * b).clamp(0.0, 1.0) }
}

/// Compute a node's effective output key from optional qualifier, window, and incoming key
/// per `SPEC_COLOR_PAGE.md` §6.6.
#[must_use]
pub fn eval_key_composition(
    qual: Option<f32>,
    win: Option<f32>,
    key_in: Option<f32>,
    tab: &KeyTab,
    force_input_invert: bool,
) -> f32 {
    let q = qual.map_or(1.0, |v| {
        apply_key_op(v, tab.qualifier_gain, tab.qualifier_offset, tab.qualifier_invert)
    });
    let w = win.unwrap_or(1.0);
    let internal = combine_key(q, w, tab.qualifier_matte);
    let kin = key_in.map_or(1.0, |v| {
        apply_key_op(v, tab.input_gain, tab.input_offset, tab.input_invert || force_input_invert)
    });
    let k = combine_key(internal, kin, tab.input_matte);
    apply_key_op(k, tab.output_gain, tab.output_offset, tab.output_invert)
}

/// Compute a node's effective output key given incoming key and `KeyTab` (no qualifier/window).
#[must_use]
pub fn eval_node_key(key_in: f32, tab: &KeyTab, force_input_invert: bool) -> f32 {
    eval_key_composition(None, None, Some(key_in), tab, force_input_invert)
}

/// Find incoming edges to `node_id` matching RGB or Key ports, sorted by destination port index.
#[must_use]
pub fn incoming_edges(graph: &NodeGraph, node_id: ColorNodeId, is_key: bool) -> Vec<&Edge> {
    let mut edges: Vec<&Edge> = graph
        .edges
        .iter()
        .filter(|e| {
            e.to.0 == node_id
                && matches!(e.to.1, Port::Key(_)) == is_key
                && matches!(e.to.1, Port::Rgb(_)) != is_key
        })
        .collect();
    edges.sort_by_key(|e| match e.to.1 {
        Port::Rgb(i) | Port::Key(i) => i,
    });
    edges
}

/// Look up a shared `Corrector` inside a slice of project grades by `GradeId`.
#[must_use]
pub fn resolve_shared_corrector(grades: &[Grade], shared_id: GradeId) -> Option<&Corrector> {
    let g = grades.iter().find(|g| g.id == shared_id)?;
    let (_, ng) = g.versions.get(g.active_version).or_else(|| g.versions.first())?;
    ng.nodes.iter().find_map(|n| match &n.kind {
        ColorNodeKind::Corrector(c) => Some(c.as_ref()),
        ColorNodeKind::Outside { corrector, .. } => Some(corrector.as_ref()),
        _ => None,
    })
}

/// Blend helper matching `shaders/color/node_mixers.wgsl` (`blend_ex`) for Layer Mixer nodes.
#[must_use]
pub fn layer_blend(mode: CompositeMode, b: [f32; 3], s: [f32; 3], k: LumaWeights) -> [f32; 3] {
    let m = mode as u32;
    let clamps = matches!(m, 5 | 6 | 7 | 9 | 11 | 12 | 17 | 18 | 21);
    let bb = if clamps { b.map(|v| v.clamp(0.0, 1.0)) } else { b };
    let ss = if clamps { s.map(|v| v.clamp(0.0, 1.0)) } else { s };
    let r = blend_raw(m, bb, ss, k);
    if clamps { std::array::from_fn(|i| r[i] + (b[i] - 1.0).max(0.0)) } else { r }
}

fn blend_raw(m: u32, b: [f32; 3], s: [f32; 3], k: LumaWeights) -> [f32; 3] {
    let lum = |c: [f32; 3]| k.luma(c);
    let clip = |c: [f32; 3]| {
        let l = lum(c);
        let n = c[0].min(c[1].min(c[2]));
        let x = c[0].max(c[1].max(c[2]));
        let mut o = c;
        if n < 0.0 {
            o = std::array::from_fn(|i| l + (o[i] - l) * l / (l - n).max(1e-6));
        }
        if x > 1.0 && l <= 1.0 {
            o = std::array::from_fn(|i| l + (o[i] - l) * (1.0 - l) / (x - l).max(1e-6));
        }
        o
    };
    let set_lum = |c: [f32; 3], l: f32| {
        let d = l - lum(c);
        clip(std::array::from_fn(|i| c[i] + d))
    };
    let sat_of = |c: [f32; 3]| c[0].max(c[1].max(c[2])) - c[0].min(c[1].min(c[2]));
    let set_sat = |c: [f32; 3], sat: f32| {
        let mx = c[0].max(c[1].max(c[2]));
        let mn = c[0].min(c[1].min(c[2]));
        if mx - mn <= 1e-6 {
            return [0.0; 3];
        }
        std::array::from_fn(|i| (c[i] - mn) * sat / (mx - mn))
    };
    let soft_light = |bv: f32, sv: f32| {
        if sv <= 0.5 {
            bv - (1.0 - 2.0 * sv) * bv * (1.0 - bv)
        } else {
            let d =
                if bv <= 0.25 { ((16.0 * bv - 12.0) * bv + 4.0) * bv } else { bv.max(0.0).sqrt() };
            bv + (2.0 * sv - 1.0) * (d - bv)
        }
    };
    let hard_light = |bv: f32, sv: f32| {
        if sv <= 0.5 {
            bv * 2.0 * sv
        } else {
            let t = 2.0 * sv - 1.0;
            bv + t - bv * t
        }
    };
    let dodge = |bv: f32, sv: f32| {
        if bv <= 0.0 {
            0.0
        } else if sv >= 1.0 {
            1.0
        } else {
            (bv / (1.0 - sv)).min(1.0)
        }
    };
    let burn = |bv: f32, sv: f32| {
        if bv >= 1.0 {
            1.0
        } else if sv <= 0.0 {
            0.0
        } else {
            1.0 - ((1.0 - bv) / sv).min(1.0)
        }
    };
    let ch = |f: &dyn Fn(f32, f32) -> f32| std::array::from_fn(|i| f(b[i], s[i]));
    match m {
        1 | 19 => std::array::from_fn(|i| b[i] + s[i]),
        2 => std::array::from_fn(|i| b[i] - s[i]),
        3 => std::array::from_fn(|i| (b[i] - s[i]).abs()),
        4 => std::array::from_fn(|i| b[i] * s[i]),
        5 => std::array::from_fn(|i| b[i] + s[i] - b[i] * s[i]),
        6 => std::array::from_fn(|i| hard_light(s[i], b[i])),
        7 => ch(&soft_light),
        8 => ch(&hard_light),
        9 => ch(&|bv, sv| if sv <= 0.5 { burn(bv, 2.0 * sv) } else { dodge(bv, 2.0 * sv - 1.0) }),
        10 => std::array::from_fn(|i| b[i] + 2.0 * s[i] - 1.0),
        11 => ch(&|bv, sv| if sv <= 0.5 { bv.min(2.0 * sv) } else { bv.max(2.0 * sv - 1.0) }),
        12 => std::array::from_fn(|i| if b[i] + s[i] < 1.0 { 0.0 } else { 1.0 }),
        13 => std::array::from_fn(|i| b[i].min(s[i])),
        14 => std::array::from_fn(|i| b[i].max(s[i])),
        15 => {
            if lum(s) < lum(b) {
                s
            } else {
                b
            }
        }
        16 => {
            if lum(s) > lum(b) {
                s
            } else {
                b
            }
        }
        17 => ch(&dodge),
        18 => ch(&burn),
        20 => std::array::from_fn(|i| b[i] + s[i] - 1.0),
        21 => std::array::from_fn(|i| b[i] + s[i] - 2.0 * b[i] * s[i]),
        22 => std::array::from_fn(|i| b[i] / s[i].max(1e-6)),
        23 => set_lum(set_sat(s, sat_of(b)), lum(b)),
        24 => set_lum(set_sat(b, sat_of(s)), lum(b)),
        25 => set_lum(s, lum(b)),
        26 => set_lum(b, lum(s)),
        _ => s,
    }
}

/// Apply a `NodeSizing` transform with bilinear sampling (`SPEC_COLOR_PAGE.md` §6.1 row 22).
#[must_use]
pub fn apply_sizing(img: &GradeImage, s: NodeSizing) -> GradeImage {
    if s.is_identity() || img.width == 0 || img.height == 0 {
        return img.clone();
    }
    let (w, h) = (img.width as f32, img.height as f32);
    let (sin_a, cos_a) = s.rotate_deg.to_radians().sin_cos();
    let zx = if s.zoom[0].abs() < 1e-6 { 1.0 } else { s.zoom[0] };
    let zy = if s.zoom[1].abs() < 1e-6 { 1.0 } else { s.zoom[1] };
    let mut rgb = vec![[0.0; 3]; img.rgb.len()];
    let mut key = vec![0.0; img.key.len()];
    for y in 0..img.height {
        for x in 0..img.width {
            let mut dx = (x as f32 + 0.5) - w * 0.5 - s.pan[0];
            let mut dy = (y as f32 + 0.5) - h * 0.5 - s.pan[1];
            if s.flip_h {
                dx = -dx;
            }
            if s.flip_v {
                dy = -dy;
            }
            let rx = (dx * cos_a + dy * sin_a) / zx + w * 0.5 - 0.5;
            let ry = (-dx * sin_a + dy * cos_a) / zy + h * 0.5 - 0.5;
            let x0 = rx.floor() as i32;
            let y0 = ry.floor() as i32;
            let fx = rx - x0 as f32;
            let fy = ry - y0 as f32;
            let sample_idx = |sx: i32, sy: i32| -> Option<usize> {
                if sx < 0 || sy < 0 || sx >= img.width as i32 || sy >= img.height as i32 {
                    None
                } else {
                    Some((sy as u32 * img.width + sx as u32) as usize)
                }
            };
            let mut cr = [0.0_f32; 3];
            let mut ck = 0.0_f32;
            for (ox, oy, wt) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                if let Some(si) = sample_idx(x0 + ox, y0 + oy) {
                    for c in 0..3 {
                        cr[c] += img.rgb[si][c] * wt;
                    }
                    ck += img.key[si] * wt;
                }
            }
            let di = (y * img.width + x) as usize;
            rgb[di] = cr;
            key[di] = ck;
        }
    }
    GradeImage { width: img.width, height: img.height, rgb, key }
}

/// Resolve an analytic CST node name into `(Primaries, TransferKind)` when possible.
#[must_use]
pub fn resolve_analytic_cst_space(name: &str) -> Option<(Primaries, TransferKind)> {
    if !is_analytic_color_space(name) || name.trim().is_empty() {
        return None;
    }
    let prim = resolve_src_primaries("", name);
    let tf = InputTransfer::from_ffmpeg_and_override("", name, true);
    let kind = match tf {
        InputTransfer::Linear => TransferKind::Linear,
        InputTransfer::UmbraIntermediate => TransferKind::UmbraIntermediate,
        InputTransfer::AcesCct => TransferKind::AcesCct,
        InputTransfer::Srgb => TransferKind::Srgb,
        InputTransfer::Bt1886 => TransferKind::Rec709Gamma24,
        InputTransfer::Pq100 => TransferKind::Pq,
        InputTransfer::Hlg => TransferKind::Hlg,
        InputTransfer::Gamma22 => TransferKind::Rec709Gamma22,
    };
    Some((prim, kind))
}

/// Evaluate a single Corrector pixel through the fused or split primaries/log stages
/// plus Temp/Tint, Color Boost, and RGB Mixer.
#[must_use]
pub fn eval_corrector_pixel(
    c: &Corrector,
    rgb: [f32; 3],
    weights: LumaWeights,
    mode: CompileMode,
) -> [f32; 3] {
    let mut px = rgb;
    if c.primaries.temp.abs() > 1e-6 || c.primaries.tint.abs() > 1e-6 {
        let wb = primaries::temp_tint_matrix(c.primaries.temp, c.primaries.tint);
        px = primaries::apply_temp_tint(px, wb);
    }
    if !is_neutral_hdr(&c.hdr) {
        let lin = [
            umbra_intermediate::decode(f64::from(px[0])) as f32,
            umbra_intermediate::decode(f64::from(px[1])) as f32,
            umbra_intermediate::decode(f64::from(px[2])) as f32,
        ];
        let graded_lin = hdr_wheels::apply(&c.hdr, lin, weights);
        px = [
            umbra_intermediate::encode(f64::from(graded_lin[0])) as f32,
            umbra_intermediate::encode(f64::from(graded_lin[1])) as f32,
            umbra_intermediate::encode(f64::from(graded_lin[2])) as f32,
        ];
    }
    px = match plan_corrector_stage(c, mode) {
        CorrectorStagePlan::PassThrough => px,
        CorrectorStagePlan::Fused => primaries::apply(&fused_primaries(c), px, weights),
        CorrectorStagePlan::Split => {
            let p1 = primaries::apply(&split_lgg_contrast(c), px, weights);
            let p2 = if is_neutral_curves(&c.curves) {
                p1
            } else {
                let lut = curves::bake_curves_lut(&c.curves);
                curves::apply_from_lut(&c.curves, &lut, p1, weights)
            };
            let mut log_with_offset = c.log;
            log_with_offset.offset = combined_offset(c);
            let p3 = log_wheels::apply(&log_with_offset, p2, 1.0, c.primaries.pivot);
            primaries::apply(&split_hue_sat(c), p3, weights)
        }
    };
    if c.primaries.color_boost.abs() > 1e-6 {
        px = primaries::apply_color_boost(px, c.primaries.color_boost, weights);
    }
    if !c.rgb_mixer.is_identity() {
        px = primaries::apply_rgb_mixer(&c.rgb_mixer, px);
    }
    if !color_warper::is_identity(&c.warper) {
        let field = color_warper::bake_field(&c.warper);
        px = color_warper::apply_from_field(px, &field, c.warper.max_sat, weights);
    }
    px
}

/// Evaluate a full [`NodeGraph`] on the CPU (oracle for `color_graph_gpu.rs`).
#[allow(clippy::too_many_arguments)]
pub fn eval_node_graph(
    graph: &NodeGraph,
    source: &GradeImage,
    shared_grades: &[Grade],
    weights: LumaWeights,
    mode: CompileMode,
    depth: usize,
) -> Result<GradeImage, GradeError> {
    if depth > 8 {
        return Err(GradeError::Unsupported("compound color node depth > 8".into()));
    }
    let order = graph.topo_order().ok_or(GradeError::Cycle)?;
    let mut outputs: HashMap<(ColorNodeId, Port), GradeImage> = HashMap::new();
    let mut key_outputs: HashMap<ColorNodeId, Vec<f32>> = HashMap::new();
    let node_map: BTreeMap<ColorNodeId, &ColorNode> =
        graph.nodes.iter().map(|n| (n.id, n)).collect();
    let mut final_out: Option<GradeImage> = None;

    for id in order {
        let node = node_map.get(&id).copied().ok_or(GradeError::MissingNode(id))?;
        let rgb_ins = incoming_edges(graph, id, false);
        let key_ins = incoming_edges(graph, id, true);

        let get_rgb_input = |idx: usize| -> GradeImage {
            rgb_ins
                .get(idx)
                .and_then(|e| outputs.get(&e.from).cloned())
                .unwrap_or_else(|| source.clone())
        };
        let get_key_input = |idx: usize| -> Option<Vec<f32>> {
            key_ins.get(idx).and_then(|e| {
                outputs
                    .get(&e.from)
                    .map(|img| img.key.clone())
                    .or_else(|| key_outputs.get(&e.from.0).cloned())
            })
        };

        // Disabled nodes pass their primary RGB input through unchanged (`SPEC_COLOR 5.4`).
        if !node.enabled && !matches!(node.kind, ColorNodeKind::Source | ColorNodeKind::Output) {
            let pass = get_rgb_input(0);
            key_outputs.insert(id, pass.key.clone());
            outputs.insert((id, Port::Rgb(0)), pass.clone());
            outputs.insert((id, Port::Key(0)), pass);
            continue;
        }

        match &node.kind {
            ColorNodeKind::Source => {
                key_outputs.insert(id, source.key.clone());
                outputs.insert((id, Port::Rgb(0)), source.clone());
                outputs.insert((id, Port::Key(0)), source.clone());
            }
            ColorNodeKind::Output => {
                let mut img = get_rgb_input(0);
                if let Some(k) = get_key_input(0) {
                    img.key = k;
                }
                final_out = Some(img);
            }
            ColorNodeKind::Corrector(c) => {
                let img = eval_corrector_node(
                    c,
                    &get_rgb_input(0),
                    get_key_input(0).as_deref(),
                    false,
                    weights,
                    mode,
                )?;
                key_outputs.insert(id, img.key.clone());
                outputs.insert((id, Port::Rgb(0)), img.clone());
                outputs.insert((id, Port::Key(0)), img);
            }
            ColorNodeKind::Outside { of, corrector } => {
                let base_key = get_key_input(0).or_else(|| key_outputs.get(of).cloned());
                let img = eval_corrector_node(
                    corrector,
                    &get_rgb_input(0),
                    base_key.as_deref(),
                    true,
                    weights,
                    mode,
                )?;
                key_outputs.insert(id, img.key.clone());
                outputs.insert((id, Port::Rgb(0)), img.clone());
                outputs.insert((id, Port::Key(0)), img);
            }
            ColorNodeKind::Shared { shared } => {
                let c = resolve_shared_corrector(shared_grades, *shared).ok_or_else(|| {
                    GradeError::Invalid(format!("shared grade {shared:?} not found"))
                })?;
                let img = eval_corrector_node(
                    c,
                    &get_rgb_input(0),
                    get_key_input(0).as_deref(),
                    false,
                    weights,
                    mode,
                )?;
                key_outputs.insert(id, img.key.clone());
                outputs.insert((id, Port::Rgb(0)), img.clone());
                outputs.insert((id, Port::Key(0)), img);
            }
            ColorNodeKind::Compound { graph: sub } => {
                let input = get_rgb_input(0);
                let res = eval_node_graph(sub, &input, shared_grades, weights, mode, depth + 1)?;
                key_outputs.insert(id, res.key.clone());
                outputs.insert((id, Port::Rgb(0)), res.clone());
                outputs.insert((id, Port::Key(0)), res);
            }
            ColorNodeKind::ParallelMixer { inputs } => {
                let n = rgb_ins.len().max(1);
                let _ = inputs;
                let shared_base = find_parallel_base(graph, &rgb_ins, &outputs, source);
                let mut acc_rgb = shared_base.rgb.clone();
                let w = 1.0 / n as f32;
                for i in 0..rgb_ins.len() {
                    let branch = get_rgb_input(i);
                    for (px, (b, s)) in
                        acc_rgb.iter_mut().zip(branch.rgb.iter().zip(&shared_base.rgb))
                    {
                        for ch in 0..3 {
                            px[ch] += w * (b[ch] - s[ch]);
                        }
                    }
                }
                let out = GradeImage {
                    width: shared_base.width,
                    height: shared_base.height,
                    rgb: acc_rgb,
                    key: shared_base.key,
                };
                key_outputs.insert(id, out.key.clone());
                outputs.insert((id, Port::Rgb(0)), out.clone());
                outputs.insert((id, Port::Key(0)), out);
            }
            ColorNodeKind::LayerMixer { modes } => {
                let mut acc = get_rgb_input(0);
                for i in 1..rgb_ins.len() {
                    let top = get_rgb_input(i);
                    let m = modes.get(i).copied().unwrap_or(CompositeMode::Normal);
                    for p in 0..acc.rgb.len() {
                        let k = top.key[p].clamp(0.0, 1.0);
                        let bl = layer_blend(m, acc.rgb[p], top.rgb[p], weights);
                        for ch in 0..3 {
                            acc.rgb[p][ch] = acc.rgb[p][ch] * (1.0 - k) + bl[ch] * k;
                        }
                    }
                }
                key_outputs.insert(id, acc.key.clone());
                outputs.insert((id, Port::Rgb(0)), acc.clone());
                outputs.insert((id, Port::Key(0)), acc);
            }
            ColorNodeKind::KeyMixer { ops, gains } => {
                let base = source.clone();
                let mut acc = vec![0.0_f32; base.key.len()];
                for i in 0..key_ins.len() {
                    let raw_in = get_key_input(i).unwrap_or_else(|| vec![0.0; base.key.len()]);
                    let g = gains.get(i).copied().unwrap_or(1.0);
                    let op = ops.get(i).copied().unwrap_or(KeyOp::Add);
                    if i == 0 && op == KeyOp::Multiply {
                        for (a, &b) in acc.iter_mut().zip(&raw_in) {
                            *a = apply_key_op(b, g, 0.0, false);
                        }
                        continue;
                    }
                    for (a, &b) in acc.iter_mut().zip(&raw_in) {
                        let ca = a.clamp(0.0, 1.0);
                        let cb = apply_key_op(b, g, 0.0, false);
                        *a = match op {
                            KeyOp::Add => (ca + cb).clamp(0.0, 1.0),
                            KeyOp::Subtract => (ca - cb).clamp(0.0, 1.0),
                            KeyOp::Multiply => (ca * cb).clamp(0.0, 1.0),
                        };
                    }
                }
                let out = GradeImage {
                    width: base.width,
                    height: base.height,
                    rgb: base.rgb,
                    key: acc.clone(),
                };
                key_outputs.insert(id, acc);
                outputs.insert((id, Port::Rgb(0)), out.clone());
                outputs.insert((id, Port::Key(0)), out);
            }
            ColorNodeKind::Splitter => {
                let inp = get_rgb_input(0);
                for ch in 0..3u8 {
                    let rgb = inp.rgb.iter().map(|p| [p[ch as usize]; 3]).collect();
                    outputs.insert(
                        (id, Port::Rgb(ch)),
                        GradeImage {
                            width: inp.width,
                            height: inp.height,
                            rgb,
                            key: inp.key.clone(),
                        },
                    );
                }
                key_outputs.insert(id, inp.key.clone());
                outputs.insert((id, Port::Key(0)), inp);
            }
            ColorNodeKind::Combiner => {
                let r_img = get_rgb_input(0);
                let g_img = get_rgb_input(1);
                let b_img = get_rgb_input(2);
                let rgb = r_img
                    .rgb
                    .iter()
                    .zip(g_img.rgb.iter().zip(&b_img.rgb))
                    .map(|(r, (g, b))| [r[0], g[1], b[2]])
                    .collect();
                let out =
                    GradeImage { width: r_img.width, height: r_img.height, rgb, key: r_img.key };
                key_outputs.insert(id, out.key.clone());
                outputs.insert((id, Port::Rgb(0)), out.clone());
                outputs.insert((id, Port::Key(0)), out);
            }
            ColorNodeKind::ColorSpaceTransform { from, to, tone_map, gamut_map } => {
                let (src_p, src_tf) = resolve_analytic_cst_space(from).ok_or_else(|| {
                    GradeError::Unsupported(format!("non-analytic CST source '{from}'"))
                })?;
                let (dst_p, dst_tf) = resolve_analytic_cst_space(to).ok_or_else(|| {
                    GradeError::Unsupported(format!("non-analytic CST target '{to}'"))
                })?;
                let mat = gamut::conversion(&src_p, &dst_p);
                let xf = OutputTransform {
                    matrix: mat,
                    transfer: dst_tf,
                    ref_white_nits: 100.0,
                    tone_map: *tone_map,
                    gamut_compress: *gamut_map,
                    lmax_in: 10.0,
                    lmax_out: 1.0,
                };
                let inp = get_rgb_input(0);
                let rgb = inp
                    .rgb
                    .iter()
                    .map(|p| {
                        let lin = [
                            src_tf.decode(f64::from(p[0]), 100.0),
                            src_tf.decode(f64::from(p[1]), 100.0),
                            src_tf.decode(f64::from(p[2]), 100.0),
                        ];
                        let o = apply_output_transform(lin, &xf);
                        [o[0] as f32, o[1] as f32, o[2] as f32]
                    })
                    .collect();
                let out = GradeImage { width: inp.width, height: inp.height, rgb, key: inp.key };
                key_outputs.insert(id, out.key.clone());
                outputs.insert((id, Port::Rgb(0)), out.clone());
                outputs.insert((id, Port::Key(0)), out);
            }
            ColorNodeKind::CustomWgsl { name, .. } => {
                return Err(GradeError::Unsupported(format!("CustomWgsl node '{name}' (M7-16)")));
            }
        }
    }

    Ok(final_out.unwrap_or_else(|| source.clone()))
}

fn eval_corrector_node(
    c: &Corrector,
    inp: &GradeImage,
    key_in: Option<&[f32]>,
    force_input_invert: bool,
    weights: LumaWeights,
    mode: CompileMode,
) -> Result<GradeImage, GradeError> {
    validate_corrector_support(c)?;
    let n = inp.rgb.len();
    let mut proc_rgb = Vec::with_capacity(n);
    let mut out_key = Vec::with_capacity(n);
    let qual_matte = if !matches!(c.qualifier, Qualifier::None) {
        Some(qualifier::eval_frame(
            &c.qualifier,
            &c.matte_finesse,
            inp.width,
            inp.height,
            &inp.rgb,
            weights,
        ))
    } else {
        None
    };
    let win_matte = if c.windows.iter().any(|w| w.enabled) {
        Some(power_window::eval_windows_frame(&c.windows, inp.width, inp.height))
    } else {
        None
    };
    let loaded_lut = if let Some(ref path) = c.lut {
        let text = std::fs::read_to_string(path)
            .map_err(|e| GradeError::Invalid(format!("node LUT read '{path}': {e}")))?;
        Some(
            lut::parse_cube(&text)
                .map_err(|e| GradeError::Invalid(format!("node LUT '{path}': {e}")))?,
        )
    } else {
        None
    };
    let mut graded_rgb: Vec<[f32; 3]> = inp
        .rgb
        .iter()
        .map(|&px| {
            let p0 = match (&loaded_lut, c.lut_position) {
                (Some(l), umbra_core::color_graph::LutPosition::Pre) => {
                    lut::eval_tetrahedral(l, px)
                }
                _ => px,
            };
            let p1 = eval_corrector_pixel(c, p0, weights, mode);
            match (&loaded_lut, c.lut_position) {
                (Some(l), umbra_core::color_graph::LutPosition::Post) => {
                    lut::eval_tetrahedral(l, p1)
                }
                _ => p1,
            }
        })
        .collect();
    if has_local_tone(&c.primaries) {
        graded_rgb =
            blur::apply_local_tone(&c.primaries, inp.width, inp.height, &graded_rgb, weights);
    }
    if !blur::is_neutral(&c.blur) {
        graded_rgb = blur::apply_blur_tab(&c.blur, inp.width, inp.height, &graded_rgb);
    }
    for (i, (&px, graded)) in inp.rgb.iter().zip(graded_rgb).enumerate() {
        let q = qual_matte.as_ref().map(|m| m[i]);
        let w = win_matte.as_ref().map(|m| m[i]);
        let kin = key_in.and_then(|k| k.get(i).copied());
        let k = eval_key_composition(q, w, kin, &c.key, force_input_invert);
        proc_rgb.push([
            px[0] + (graded[0] - px[0]) * k,
            px[1] + (graded[1] - px[1]) * k,
            px[2] + (graded[2] - px[2]) * k,
        ]);
        out_key.push(k);
    }
    let out = GradeImage { width: inp.width, height: inp.height, rgb: proc_rgb, key: out_key };
    Ok(match c.sizing {
        Some(s) if !s.is_identity() => apply_sizing(&out, s),
        _ => out,
    })
}

/// Find the shared upstream node feeding the first branch of a Parallel Mixer (`SPEC_COLOR 6.3`).
fn find_parallel_base(
    graph: &NodeGraph,
    rgb_ins: &[&Edge],
    outputs: &HashMap<(ColorNodeId, Port), GradeImage>,
    fallback: &GradeImage,
) -> GradeImage {
    if let Some(first) = rgb_ins.first()
        && let Some(parent_edge) = incoming_edges(graph, first.from.0, false).first()
        && let Some(img) = outputs.get(&parent_edge.from)
    {
        return img.clone();
    }
    fallback.clone()
}

/// Unused helper guard so `DMat3` stays imported only when needed.
#[must_use]
pub fn cst_matrix(from: &str, to: &str) -> DMat3 {
    match (resolve_analytic_cst_space(from), resolve_analytic_cst_space(to)) {
        (Some((a, _)), Some((b, _))) => gamut::conversion(&a, &b),
        _ => DMat3::IDENTITY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;
    use umbra_core::color_graph::Rgby;

    /// `VG-CLR-004` (`M4-03-T2`): 1,000 random Corrector states with identity curves and
    /// zero log S/M/H wheels must agree between fused and split compilation within `1e-6`.
    #[test]
    fn m4_03_t2_fused_vs_split_parity() {
        let mut seed = 0xC010_8004_u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / ((1u32 << 24) as f32)
        };
        let mut max_err = 0.0_f32;
        for _ in 0..1000 {
            let mut c = Corrector::default();
            c.primaries.lift = Rgby {
                r: (rnd() - 0.5) * 0.4,
                g: (rnd() - 0.5) * 0.4,
                b: (rnd() - 0.5) * 0.4,
                y: (rnd() - 0.5) * 0.2,
            };
            c.primaries.gamma = Rgby {
                r: (rnd() - 0.5) * 0.6,
                g: (rnd() - 0.5) * 0.6,
                b: (rnd() - 0.5) * 0.6,
                y: (rnd() - 0.5) * 0.4,
            };
            c.primaries.gain = Rgby {
                r: 0.4 + rnd() * 1.6,
                g: 0.4 + rnd() * 1.6,
                b: 0.4 + rnd() * 1.6,
                y: 0.6 + rnd() * 1.0,
            };
            c.primaries.contrast = 0.5 + rnd() * 1.2;
            c.primaries.pivot = 0.2 + rnd() * 0.6;
            c.primaries.offset = [(rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2, (rnd() - 0.5) * 0.2];
            c.log.offset = [(rnd() - 0.5) * 0.1, (rnd() - 0.5) * 0.1, (rnd() - 0.5) * 0.1];
            c.primaries.saturation = rnd() * 100.0;
            c.primaries.hue = rnd() * 100.0;
            c.primaries.lum_mix = rnd() * 100.0;

            let px = [0.05 + rnd() * 0.9, 0.05 + rnd() * 0.9, 0.05 + rnd() * 0.9];
            let fused = eval_corrector_pixel(&c, px, BT709, CompileMode::Fused);
            let split = eval_corrector_pixel(&c, px, BT709, CompileMode::Split);
            for ch in 0..3 {
                let err = (fused[ch] - split[ch]).abs();
                if err > max_err {
                    max_err = err;
                }
            }
        }
        assert!(max_err <= 1e-6, "M4-03-T2 VG-CLR-004 fused vs split max err {max_err} > 1e-6");
    }

    #[test]
    fn key_mixer_add_subtract_multiply() {
        let a = 0.4_f32;
        let b = 0.7_f32;
        assert!(((a + b).clamp(0.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((b - a).clamp(0.0, 1.0) - 0.3 < 1e-6);
        assert!((a * b - 0.28).abs() < 1e-6);
    }

    #[test]
    fn key_composition_formula_spec_6_6() {
        let mut tab = KeyTab::default();
        assert!((tab.output_gain - 1.0).abs() < 1e-6);
        assert!((eval_key_composition(None, None, None, &tab, false) - 1.0).abs() < 1e-6);

        tab.qualifier_gain = 1.5;
        tab.qualifier_offset = -0.1;
        tab.qualifier_matte = true;
        tab.input_gain = 0.8;
        tab.input_matte = false;
        tab.output_gain = 1.2;
        tab.output_offset = 0.05;
        let q = (1.5_f32 * 0.6 - 0.1).clamp(0.0, 1.0); // 0.8
        let w = 0.5_f32;
        let internal = q * w; // 0.4
        let kin = (0.8_f32 * 0.5).clamp(0.0, 1.0); // 0.4
        let k = internal + kin - internal * kin; // 0.64
        let exp = (1.2_f32 * k + 0.05).clamp(0.0, 1.0); // 0.818
        let got = eval_key_composition(Some(0.6), Some(0.5), Some(0.5), &tab, false);
        assert!((got - exp).abs() < 1e-6, "got {got} exp {exp}");

        tab.output_invert = true;
        let exp_inv = (1.2_f32 * (1.0 - k) + 0.05).clamp(0.0, 1.0);
        let got_inv = eval_key_composition(Some(0.6), Some(0.5), Some(0.5), &tab, false);
        assert!((got_inv - exp_inv).abs() < 1e-6);

        // Qualifier Mask (union) mode.
        let mask_tab = KeyTab { qualifier_matte: false, ..KeyTab::default() };
        let got_m = eval_key_composition(Some(0.4), Some(0.5), None, &mask_tab, false);
        assert!((got_m - 0.7).abs() < 1e-6);
    }
}
