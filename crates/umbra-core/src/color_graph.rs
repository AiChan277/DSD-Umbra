//! Color page node graph **data model** (`SPEC_COLOR_PAGE.md` §5–§8).
//! Evaluation (CPU reference + GPU kernels) lives in `umbra-color`.
//!
//! Every default below is the *neutral* value: a freshly created Corrector
//! node must be a bit-exact identity in the CPU reference (test VG-CLR-001).

use crate::ids::{ClipId, ColorNodeId, GradeId, TimelineId};
use crate::timeline::CompositeMode;
use serde::{Deserialize, Serialize};

/// Where a grade lives in the four-level hierarchy, evaluated in this order:
/// `PreClipGroup -> Clip -> PostClipGroup -> Timeline` (`SPEC_COLOR_PAGE.md` §4.1).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GradeOwner {
    PreClipGroup(String),
    Clip(ClipId),
    PostClipGroup(String),
    Timeline(TimelineId),
}

/// RGB + Y (master) quadruple used by wheels and bars. UI shows Resolve units
/// (see `SPEC_COLOR_PAGE.md` §7.1 for display scaling).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rgby {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub y: f32,
}

impl Rgby {
    #[must_use]
    pub const fn splat(v: f32) -> Self {
        Self { r: v, g: v, b: v, y: v }
    }
}

/// Primaries palette (Color Wheels + Primaries Bars share the same state; the
/// bars are an alternative UI on the same numbers). §7.1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Primaries {
    /// Additive black-level offset per channel, neutral 0.0 (UI 0.00).
    pub lift: Rgby,
    /// Midtone power control, neutral 0.0 (UI 0.00).
    pub gamma: Rgby,
    /// Multiplicative white-level, neutral 1.0 (UI 1.00).
    pub gain: Rgby,
    /// Global additive offset, neutral 0.0 (UI 25.00).
    pub offset: [f32; 3],
    /// White balance in the grading space, neutral 0.0 (UI -4000..4000 / -100..100).
    pub temp: f32,
    pub tint: f32,
    /// Contrast slope around `pivot`, neutral 1.0; pivot default 0.435 (Resolve parity).
    pub contrast: f32,
    pub pivot: f32,
    /// Midtone Detail (local contrast), neutral 0.0, range -100..100.
    pub midtone_detail: f32,
    /// Saturation boost limited to low-saturation pixels, neutral 0.0, range -100..100.
    pub color_boost: f32,
    /// Shadow/highlight recovery, neutral 0.0, range -100..100.
    pub shadows: f32,
    pub highlights: f32,
    /// Saturation, neutral 50.0 (UI), range 0..100.
    pub saturation: f32,
    /// Hue rotation, neutral 50.0 (UI), range 0..100 (= -180..+180 deg).
    pub hue: f32,
    /// How much the YRGB master (Y) adjustments preserve luminance, neutral 100.0.
    pub lum_mix: f32,
}

impl Default for Primaries {
    fn default() -> Self {
        Self {
            lift: Rgby::splat(0.0),
            gamma: Rgby::splat(0.0),
            gain: Rgby::splat(1.0),
            offset: [0.0; 3],
            temp: 0.0,
            tint: 0.0,
            contrast: 1.0,
            pivot: 0.435,
            midtone_detail: 0.0,
            color_boost: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            saturation: 50.0,
            hue: 50.0,
            lum_mix: 100.0,
        }
    }
}

/// Log wheels (§7.2). Range boundaries in grading-space code values.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LogWheels {
    pub shadow: [f32; 3],
    pub midtone: [f32; 3],
    pub highlight: [f32; 3],
    pub offset: [f32; 3],
    pub low_range: f32,
    pub high_range: f32,
    #[serde(default)]
    pub low_soft: f32,
    #[serde(default)]
    pub high_soft: f32,
}

impl Default for LogWheels {
    fn default() -> Self {
        Self {
            shadow: [0.0; 3],
            midtone: [0.0; 3],
            highlight: [0.0; 3],
            offset: [0.0; 3],
            low_range: 0.333,
            high_range: 0.550,
            low_soft: 0.0,
            high_soft: 0.0,
        }
    }
}

/// One HDR zone (§7.3). Exposure in stops, colour as (x,y) chroma offset, saturation multiplier.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HdrZone {
    pub enabled: bool,
    /// Zone centre/limit in stops relative to scene-linear 0.18.
    pub range_stops: f32,
    pub falloff: f32,
    pub exposure_stops: f32,
    pub chroma: [f32; 2],
    pub saturation: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HdrWheels {
    pub black: HdrZone,
    pub dark: HdrZone,
    pub shadow: HdrZone,
    pub light: HdrZone,
    pub highlight: HdrZone,
    pub specular: HdrZone,
    pub global: HdrZone,
    /// Pivot of the zone system in stops (0 = 18% grey).
    pub zone_pivot_stops: f32,
    pub black_offset: f32,
}

const fn zone(range_stops: f32, falloff: f32) -> HdrZone {
    HdrZone {
        enabled: true,
        range_stops,
        falloff,
        exposure_stops: 0.0,
        chroma: [0.0, 0.0],
        saturation: 1.0,
    }
}

impl Default for HdrWheels {
    fn default() -> Self {
        Self {
            black: zone(-6.0, 0.5),
            dark: zone(-4.0, 0.5),
            shadow: zone(-2.0, 0.5),
            light: zone(2.0, 0.5),
            highlight: zone(4.0, 0.5),
            specular: zone(6.0, 0.5),
            global: zone(0.0, 0.0),
            zone_pivot_stops: 0.0,
            black_offset: 0.0,
        }
    }
}

/// Spline control point (x, y) in normalized units.
pub type SplinePoint = [f32; 2];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Curves {
    /// Custom curves; empty = identity. Points include implicit (0,0),(1,1) ends.
    pub y: Vec<SplinePoint>,
    pub r: Vec<SplinePoint>,
    pub g: Vec<SplinePoint>,
    pub b: Vec<SplinePoint>,
    /// When true, edits to Y propagate to R, G, B (Resolve "gang").
    pub ganged: bool,
    pub soft_clip_low: f32,
    pub soft_clip_high: f32,
    /// Intensity of each custom curve (0..100), neutral 100.
    pub intensity: [f32; 4],
    /// Hue/Lum/Sat curves. X domain: hue 0..1 (wrap), lum 0..1, sat 0..1. Y offset, neutral 0 (or 1 for gains).
    pub hue_vs_hue: Vec<SplinePoint>,
    pub hue_vs_sat: Vec<SplinePoint>,
    pub hue_vs_lum: Vec<SplinePoint>,
    pub lum_vs_sat: Vec<SplinePoint>,
    pub sat_vs_sat: Vec<SplinePoint>,
    pub sat_vs_lum: Vec<SplinePoint>,
}

impl Default for Curves {
    fn default() -> Self {
        Self {
            y: Vec::new(),
            r: Vec::new(),
            g: Vec::new(),
            b: Vec::new(),
            ganged: true,
            soft_clip_low: 0.0,
            soft_clip_high: 0.0,
            intensity: [100.0; 4],
            hue_vs_hue: Vec::new(),
            hue_vs_sat: Vec::new(),
            hue_vs_lum: Vec::new(),
            lum_vs_sat: Vec::new(),
            sat_vs_sat: Vec::new(),
            sat_vs_lum: Vec::new(),
        }
    }
}

/// Color Warper (§7.6): a polar Hue-Sat mesh plus a Chroma-Luma mesh. Each pin stores
/// its displaced position; rest positions are implied by the grid resolution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorWarper {
    pub hue_points: u8,
    pub sat_rings: u8,
    /// Displacements (d_hue in turns, d_sat) for each (ring, hue) pin; empty = identity.
    pub hue_sat_pins: Vec<[f32; 2]>,
    pub chroma_luma_res: u8,
    /// Displacements (d_chroma_x, d_chroma_y, d_luma) per pin; empty = identity.
    pub chroma_luma_pins: Vec<[f32; 3]>,
    pub locked_pins: Vec<u32>,
    pub max_sat: f32,
}

impl Default for ColorWarper {
    fn default() -> Self {
        Self {
            hue_points: 12,
            sat_rings: 4,
            hue_sat_pins: Vec::new(),
            chroma_luma_res: 8,
            chroma_luma_pins: Vec::new(),
            locked_pins: Vec::new(),
            max_sat: 1.0,
        }
    }
}

/// Qualifier (§7.7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum Qualifier {
    #[default]
    None,
    Hsl {
        hue: RangeSoft,
        sat: RangeSoft,
        lum: RangeSoft,
        use_hue: bool,
        use_sat: bool,
        use_lum: bool,
    },
    Rgb {
        r: RangeSoft,
        g: RangeSoft,
        b: RangeSoft,
    },
    Luma {
        lum: RangeSoft,
    },
    /// 3D keyer: sampled colours in YCbCr, each a sphere of radius `tolerance`.
    ThreeD {
        samples: Vec<[f32; 3]>,
        tolerance: f32,
        softness: f32,
        despill: bool,
    },
}

/// Low/high limits with soft edges, Resolve qualifier semantics. For hue: centre/width/soft/symmetry.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct RangeSoft {
    pub low: f32,
    pub high: f32,
    pub low_soft: f32,
    pub high_soft: f32,
}

/// Morphological operation for Matte Finesse (§8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MorphMode {
    #[default]
    ShrinkGrow,
    Open,
    Close,
}

/// Matte Finesse (§7.7.4).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MatteFinesse {
    pub pre_filter: f32,
    pub clean_black: f32,
    pub clean_white: f32,
    pub black_clip: f32,
    pub white_clip: f32,
    pub blur_radius: f32,
    pub in_out_ratio: f32,
    #[serde(default)]
    pub morph_mode: MorphMode,
    /// Morphological radius (+ grow / - shrink) and iterations.
    pub morph_radius: f32,
    pub morph_iterations: u8,
    pub denoise: f32,
    pub invert: bool,
}

impl Default for MatteFinesse {
    fn default() -> Self {
        Self {
            pre_filter: 0.0,
            clean_black: 0.0,
            clean_white: 0.0,
            black_clip: 0.0,
            white_clip: 100.0,
            blur_radius: 0.0,
            in_out_ratio: 0.0,
            morph_mode: MorphMode::ShrinkGrow,
            morph_radius: 0.0,
            morph_iterations: 1,
            denoise: 0.0,
            invert: false,
        }
    }
}

/// Power Window shapes (§7.8). Coordinates are normalized to the frame (0..1, y down).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WindowShape {
    Linear {
        center: [f32; 2],
        size: [f32; 2],
        rotate_deg: f32,
        soft: [f32; 4],
    },
    Circle {
        center: [f32; 2],
        size: [f32; 2],
        rotate_deg: f32,
        soft_inside: f32,
        soft_outside: f32,
    },
    Polygon {
        points: Vec<[f32; 2]>,
        soft_inside: f32,
        soft_outside: f32,
    },
    /// Bezier: (point, in_tangent, out_tangent) triplets.
    Curve {
        points: Vec<[[f32; 2]; 3]>,
        soft_inside: f32,
        soft_outside: f32,
    },
    Gradient {
        origin: [f32; 2],
        angle_deg: f32,
        softness: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PowerWindow {
    pub name: String,
    pub enabled: bool,
    pub shape: WindowShape,
    pub opacity: f32,
    pub invert: bool,
    /// `true` = Mask (subtract) mode instead of Matte (add).
    pub mask_mode: bool,
    /// Tracking data: per-frame 3x3 homography rows (row-major), frame -> matrix.
    pub track: Vec<(i64, [f32; 9])>,
}

/// Blur / Sharpen / Mist (§7.10). Radius neutral 0.50 (< 0.5 sharpens, > 0.5 blurs).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BlurTab {
    pub mode: BlurMode,
    pub radius: [f32; 3],
    pub hv_ratio: [f32; 3],
    pub scaling: [f32; 3],
    pub ganged: bool,
    pub coring_softness: f32,
    pub level: f32,
    pub mix: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlurMode {
    Blur,
    Sharpen,
    Mist,
}

impl Default for BlurTab {
    fn default() -> Self {
        Self {
            mode: BlurMode::Blur,
            radius: [0.5; 3],
            hv_ratio: [0.5; 3],
            scaling: [0.25; 3],
            ganged: true,
            coring_softness: 0.0,
            level: 0.0,
            mix: 100.0,
        }
    }
}

const fn default_true() -> bool {
    true
}

/// Key tab (§6.6): node key input/output controls.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct KeyTab {
    pub input_gain: f32,
    pub input_offset: f32,
    pub input_invert: bool,
    #[serde(default = "default_true")]
    pub input_matte: bool,
    pub qualifier_gain: f32,
    pub qualifier_offset: f32,
    #[serde(default)]
    pub qualifier_invert: bool,
    #[serde(default = "default_true")]
    pub qualifier_matte: bool,
    pub output_gain: f32,
    pub output_offset: f32,
    #[serde(default)]
    pub output_invert: bool,
}

impl Default for KeyTab {
    fn default() -> Self {
        Self {
            input_gain: 1.0,
            input_offset: 0.0,
            input_invert: false,
            input_matte: true,
            qualifier_gain: 1.0,
            qualifier_offset: 0.0,
            qualifier_invert: false,
            qualifier_matte: true,
            output_gain: 1.0,
            output_offset: 0.0,
            output_invert: false,
        }
    }
}

/// Node sizing transform applied at row 22 of the Corrector order (`SPEC_COLOR_PAGE.md` §6.1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NodeSizing {
    pub pan: [f32; 2],
    pub zoom: [f32; 2],
    pub rotate_deg: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Default for NodeSizing {
    fn default() -> Self {
        Self { pan: [0.0, 0.0], zoom: [1.0, 1.0], rotate_deg: 0.0, flip_h: false, flip_v: false }
    }
}

impl NodeSizing {
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.pan[0].abs() < 1e-6
            && self.pan[1].abs() < 1e-6
            && (self.zoom[0] - 1.0).abs() < 1e-6
            && (self.zoom[1] - 1.0).abs() < 1e-6
            && self.rotate_deg.abs() < 1e-6
            && !self.flip_h
            && !self.flip_v
    }
}

/// Where a node LUT is applied inside the node (§6.2 — default verified in task M4-PAR-03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LutPosition {
    Pre,
    #[default]
    Post,
}

/// RGB Mixer 3x3 matrix (`SPEC_COLOR_PAGE.md` §7.5, M4-06).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RgbMixer {
    pub rows: [[f32; 3]; 3],
    pub preserve_luminance: bool,
    pub monochrome: bool,
}

impl Default for RgbMixer {
    fn default() -> Self {
        Self {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            preserve_luminance: true,
            monochrome: false,
        }
    }
}

impl RgbMixer {
    #[must_use]
    pub fn is_identity(&self) -> bool {
        !self.monochrome
            && (0..3).all(|r| {
                (0..3).all(|c| (self.rows[r][c] - if r == c { 1.0 } else { 0.0 }).abs() < 1e-6)
            })
    }
}

/// Full state of a Corrector node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Corrector {
    pub primaries: Primaries,
    #[serde(default)]
    pub rgb_mixer: RgbMixer,
    pub log: LogWheels,
    pub hdr: HdrWheels,
    pub curves: Curves,
    pub warper: ColorWarper,
    pub qualifier: Qualifier,
    pub matte_finesse: MatteFinesse,
    pub windows: Vec<PowerWindow>,
    pub blur: BlurTab,
    pub key: KeyTab,
    pub lut: Option<String>,
    pub lut_position: LutPosition,
    /// Node-level colour space (Resolve "Node Color Space"/"Gamma" override). `None` = timeline grading space.
    pub node_color_space: Option<String>,
    /// Optional Node Sizing transform (row 22, `SPEC_COLOR_PAGE.md` §6.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizing: Option<NodeSizing>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ColorNodeKind {
    /// Graph input (source image RGB + its alpha as key).
    Source,
    /// Graph output.
    Output,
    Corrector(Box<Corrector>),
    /// Output key = 1 - key of `of` (Alt+O).
    Outside {
        of: ColorNodeId,
        corrector: Box<Corrector>,
    },
    /// Delta-sum mixing of N parallel branches (Alt+P).
    ParallelMixer {
        inputs: u8,
    },
    /// Priority compositing, bottom input wins (Alt+L). One composite mode per input.
    LayerMixer {
        modes: Vec<CompositeMode>,
    },
    /// Combine keys (add/subtract/multiply) with optional per-input gains — §6.5.
    KeyMixer {
        ops: Vec<KeyOp>,
        #[serde(default)]
        gains: Vec<f32>,
    },
    /// RGB -> three single-channel streams (Alt+Y creates the Splitter/Combiner pair).
    Splitter,
    Combiner,
    /// Instance of a project-wide shared node (all instances share one Corrector).
    Shared {
        shared: GradeId,
    },
    /// Collapsed sub-graph.
    Compound {
        graph: Box<NodeGraph>,
    },
    /// Explicit color space transform (CST) through OCIO.
    ColorSpaceTransform {
        from: String,
        to: String,
        tone_map: bool,
        gamut_map: bool,
    },
    /// User hot-reload WGSL effect as a node (§12).
    CustomWgsl {
        name: String,
        params: Vec<(String, f32)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyOp {
    Add,
    Subtract,
    Multiply,
}

/// Port type on a node. Every node has RGB in/out; keyed nodes also expose Key (alpha) ports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Port {
    Rgb(u8),
    Key(u8),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorNode {
    pub id: ColorNodeId,
    /// Display number in the node editor (01, 02, ...).
    pub label_number: u16,
    pub label: String,
    pub enabled: bool,
    pub position: [f32; 2],
    pub kind: ColorNodeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Edge {
    pub from: (ColorNodeId, Port),
    pub to: (ColorNodeId, Port),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NodeGraph {
    pub nodes: Vec<ColorNode>,
    pub edges: Vec<Edge>,
}

/// One grade = one node graph with versions (Resolve "local versions").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grade {
    pub id: GradeId,
    pub versions: Vec<(String, NodeGraph)>,
    pub active_version: usize,
    pub bypass: bool,
}

impl NodeGraph {
    /// A graph with Source -> Corrector 01 -> Output (what Resolve creates for a new clip).
    #[must_use]
    pub fn default_clip_graph() -> Self {
        let src = ColorNode {
            id: ColorNodeId::new(),
            label_number: 0,
            label: "Source".into(),
            enabled: true,
            position: [0.0, 0.0],
            kind: ColorNodeKind::Source,
        };
        let n1 = ColorNode {
            id: ColorNodeId::new(),
            label_number: 1,
            label: String::new(),
            enabled: true,
            position: [200.0, 0.0],
            kind: ColorNodeKind::Corrector(Box::default()),
        };
        let out = ColorNode {
            id: ColorNodeId::new(),
            label_number: 0,
            label: "Output".into(),
            enabled: true,
            position: [400.0, 0.0],
            kind: ColorNodeKind::Output,
        };
        let edges = vec![
            Edge { from: (src.id, Port::Rgb(0)), to: (n1.id, Port::Rgb(0)) },
            Edge { from: (n1.id, Port::Rgb(0)), to: (out.id, Port::Rgb(0)) },
        ];
        Self { nodes: vec![src, n1, out], edges }
    }

    #[must_use]
    pub fn node(&self, id: ColorNodeId) -> Option<&ColorNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Kahn topological order; `None` if the graph has a cycle (rejected at edit time).
    #[must_use]
    pub fn topo_order(&self) -> Option<Vec<ColorNodeId>> {
        let mut indeg: Vec<(ColorNodeId, usize)> = self.nodes.iter().map(|n| (n.id, 0)).collect();
        for e in &self.edges {
            if let Some(entry) = indeg.iter_mut().find(|(id, _)| *id == e.to.0) {
                entry.1 += 1;
            }
        }
        let mut ready: Vec<ColorNodeId> =
            indeg.iter().filter(|(_, d)| *d == 0).map(|(id, _)| *id).collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.pop() {
            order.push(id);
            for e in self.edges.iter().filter(|e| e.from.0 == id) {
                if let Some(entry) = indeg.iter_mut().find(|(nid, _)| *nid == e.to.0) {
                    entry.1 -= 1;
                    if entry.1 == 0 {
                        ready.push(entry.0);
                    }
                }
            }
        }
        (order.len() == self.nodes.len()).then_some(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_graph_is_acyclic_source_first() {
        let g = NodeGraph::default_clip_graph();
        let order = g.topo_order();
        assert!(order.is_some());
        let order = order.unwrap_or_default();
        assert_eq!(order.first().copied(), Some(g.nodes[0].id));
        assert_eq!(order.last().copied(), Some(g.nodes[2].id));
    }

    #[test]
    fn cycle_detected() {
        let mut g = NodeGraph::default_clip_graph();
        let (a, b) = (g.nodes[1].id, g.nodes[0].id);
        g.edges.push(Edge { from: (a, Port::Rgb(1)), to: (b, Port::Rgb(0)) });
        assert!(g.topo_order().is_none());
    }
}
