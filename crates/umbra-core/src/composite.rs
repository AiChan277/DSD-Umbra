//! Composite page node-graph data model (`SPEC_COMPOSITE_PAGE.md`, `ADR-0009`; M6-10, M6-11).
//!
//! Uses Umbra tool names only (`UI_TOKENS 8.3`). 3D nodes are declared with explicit
//! `Unsupported` status until `M7-05`.

use crate::ids::{CompNodeId, SceneNodeId};
use crate::scene::SpillMethod;
use crate::timeline::CompositeMode;
use serde::{Deserialize, Serialize};

/// Category grouping for the add-tool context menu and Effects Library (`SPEC_COMPOSITE_PAGE.md` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CompCategory {
    Io,
    Generator,
    Blur,
    Color,
    Composite,
    Transform,
    Mask,
    Matte,
    Tracking,
    Warp,
    Particles,
    Stage,
    Scene3d,
}

impl CompCategory {
    pub const ALL: [Self; 13] = [
        Self::Io,
        Self::Generator,
        Self::Blur,
        Self::Color,
        Self::Composite,
        Self::Transform,
        Self::Mask,
        Self::Matte,
        Self::Tracking,
        Self::Warp,
        Self::Particles,
        Self::Stage,
        Self::Scene3d,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Io => "I/O",
            Self::Generator => "Generators",
            Self::Blur => "Blur & Glow",
            Self::Color => "Colour",
            Self::Composite => "Composite",
            Self::Transform => "Transform",
            Self::Mask => "Masks",
            Self::Matte => "Matte",
            Self::Tracking => "Tracking",
            Self::Warp => "Warp",
            Self::Particles => "Particles",
            Self::Stage => "Stage",
            Self::Scene3d => "3D (M7-05)",
        }
    }
}

/// Every Composite node kind using Umbra's own names (`ADR-0009`, `UI_TOKENS 8.3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CompNodeKind {
    // I/O
    ClipIn,
    ClipOut,
    // Generators
    Backdrop {
        rgba: [f32; 4],
    },
    NoiseField {
        scale: f32,
        seed: u32,
        contrast: f32,
    },
    Ramp {
        from: [f32; 4],
        to: [f32; 4],
        angle_deg: f32,
    },
    Title {
        text: String,
        size_px: f32,
        rgba: [f32; 4],
    },
    // Blur
    SoftBlur {
        sigma_px: f32,
    },
    Glow {
        threshold: f32,
        intensity: f32,
    },
    MotionTrail {
        length_px: f32,
        angle_deg: f32,
    },
    // Colour
    ToneAdjust {
        gain: [f32; 3],
        gamma: [f32; 3],
        offset: [f32; 3],
        saturation: f32,
    },
    // Composite (all 29 modes)
    LayerMerge {
        mode: CompositeMode,
        opacity: f32,
    },
    // Transform
    PlanarXf {
        translate: [f32; 2],
        scale: [f32; 2],
        rotate_deg: f32,
    },
    CropRect {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    },
    Resample {
        width: u32,
        height: u32,
    },
    // Masks
    MaskRect {
        center: [f32; 2],
        size: [f32; 2],
        feather_px: f32,
    },
    MaskEllipse {
        center: [f32; 2],
        radii: [f32; 2],
        feather_px: f32,
    },
    MaskPolygon {
        points: Vec<[f32; 2]>,
        feather_px: f32,
    },
    MaskBSpline {
        points: Vec<[f32; 2]>,
        feather_px: f32,
    },
    MaskWand {
        seed_uv: [f32; 2],
        tolerance: f32,
    },
    // Matte (shares M6-07 keying)
    ChromaMatte {
        key_rgb: [f32; 3],
        tol_in: f32,
        tol_out: f32,
        spill: f32,
        spill_method: SpillMethod,
    },
    LumaMatte {
        low: f32,
        high: f32,
        soft: f32,
        invert: bool,
    },
    DiffMatte {
        threshold: f32,
        softness: f32,
    },
    // Tracking (shares M5-04)
    PointTrack {
        offset_px: [f32; 2],
    },
    PlanarTrack {
        scale: f32,
        rotate_deg: f32,
        translate_px: [f32; 2],
    },
    // Warp
    GridWarp {
        cols: u32,
        rows: u32,
        strength: f32,
    },
    DisplaceWarp {
        strength_px: f32,
    },
    // Particles
    ParticleEmit {
        count: u32,
        seed: u32,
        size_px: f32,
        color: [f32; 4],
    },
    ParticleForce {
        gravity: [f32; 2],
        wind: [f32; 2],
        drag: f32,
    },
    ParticleRender {
        opacity: f32,
    },
    // Stage node
    StageLayer {
        scene_root: Option<SceneNodeId>,
    },
    // 3D nodes (explicitly Unsupported until M7-05)
    Plane3D,
    Camera3D,
    Light3D,
    Render3D,
}

impl CompNodeKind {
    #[must_use]
    pub const fn category(&self) -> CompCategory {
        match self {
            Self::ClipIn | Self::ClipOut => CompCategory::Io,
            Self::Backdrop { .. }
            | Self::NoiseField { .. }
            | Self::Ramp { .. }
            | Self::Title { .. } => CompCategory::Generator,
            Self::SoftBlur { .. } | Self::Glow { .. } | Self::MotionTrail { .. } => {
                CompCategory::Blur
            }
            Self::ToneAdjust { .. } => CompCategory::Color,
            Self::LayerMerge { .. } => CompCategory::Composite,
            Self::PlanarXf { .. } | Self::CropRect { .. } | Self::Resample { .. } => {
                CompCategory::Transform
            }
            Self::MaskRect { .. }
            | Self::MaskEllipse { .. }
            | Self::MaskPolygon { .. }
            | Self::MaskBSpline { .. }
            | Self::MaskWand { .. } => CompCategory::Mask,
            Self::ChromaMatte { .. } | Self::LumaMatte { .. } | Self::DiffMatte { .. } => {
                CompCategory::Matte
            }
            Self::PointTrack { .. } | Self::PlanarTrack { .. } => CompCategory::Tracking,
            Self::GridWarp { .. } | Self::DisplaceWarp { .. } => CompCategory::Warp,
            Self::ParticleEmit { .. }
            | Self::ParticleForce { .. }
            | Self::ParticleRender { .. } => CompCategory::Particles,
            Self::StageLayer { .. } => CompCategory::Stage,
            Self::Plane3D | Self::Camera3D | Self::Light3D | Self::Render3D => {
                CompCategory::Scene3d
            }
        }
    }

    #[must_use]
    pub const fn tool_name(&self) -> &'static str {
        match self {
            Self::ClipIn => "ClipIn",
            Self::ClipOut => "ClipOut",
            Self::Backdrop { .. } => "Backdrop",
            Self::NoiseField { .. } => "NoiseField",
            Self::Ramp { .. } => "Ramp",
            Self::Title { .. } => "Title",
            Self::SoftBlur { .. } => "SoftBlur",
            Self::Glow { .. } => "Glow",
            Self::MotionTrail { .. } => "MotionTrail",
            Self::ToneAdjust { .. } => "ToneAdjust",
            Self::LayerMerge { .. } => "LayerMerge",
            Self::PlanarXf { .. } => "PlanarXf",
            Self::CropRect { .. } => "CropRect",
            Self::Resample { .. } => "Resample",
            Self::MaskRect { .. } => "MaskRect",
            Self::MaskEllipse { .. } => "MaskEllipse",
            Self::MaskPolygon { .. } => "MaskPolygon",
            Self::MaskBSpline { .. } => "MaskBSpline",
            Self::MaskWand { .. } => "MaskWand",
            Self::ChromaMatte { .. } => "ChromaMatte",
            Self::LumaMatte { .. } => "LumaMatte",
            Self::DiffMatte { .. } => "DiffMatte",
            Self::PointTrack { .. } => "PointTrack",
            Self::PlanarTrack { .. } => "PlanarTrack",
            Self::GridWarp { .. } => "GridWarp",
            Self::DisplaceWarp { .. } => "DisplaceWarp",
            Self::ParticleEmit { .. } => "ParticleEmit",
            Self::ParticleForce { .. } => "ParticleForce",
            Self::ParticleRender { .. } => "ParticleRender",
            Self::StageLayer { .. } => "StageLayer",
            Self::Plane3D => "Plane3D",
            Self::Camera3D => "Camera3D",
            Self::Light3D => "Light3D",
            Self::Render3D => "Render3D",
        }
    }

    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        Some(match name {
            "ClipIn" => Self::ClipIn,
            "ClipOut" => Self::ClipOut,
            "Backdrop" => Self::Backdrop { rgba: [0.1, 0.12, 0.16, 1.0] },
            "NoiseField" => Self::NoiseField { scale: 6.0, seed: 1, contrast: 1.0 },
            "Ramp" => Self::Ramp {
                from: [0.05, 0.08, 0.14, 1.0],
                to: [0.95, 0.62, 0.22, 1.0],
                angle_deg: 0.0,
            },
            "Title" => {
                Self::Title { text: "Umbra".into(), size_px: 28.0, rgba: [1.0, 1.0, 1.0, 1.0] }
            }
            "SoftBlur" => Self::SoftBlur { sigma_px: 2.0 },
            "Glow" => Self::Glow { threshold: 0.8, intensity: 0.25 },
            "MotionTrail" => Self::MotionTrail { length_px: 6.0, angle_deg: 0.0 },
            "ToneAdjust" => Self::ToneAdjust {
                gain: [1.0, 1.0, 1.0],
                gamma: [1.0, 1.0, 1.0],
                offset: [0.0, 0.0, 0.0],
                saturation: 1.0,
            },
            "LayerMerge" => Self::LayerMerge { mode: CompositeMode::Normal, opacity: 1.0 },
            "PlanarXf" => {
                Self::PlanarXf { translate: [0.0, 0.0], scale: [1.0, 1.0], rotate_deg: 0.0 }
            }
            "CropRect" => Self::CropRect { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 },
            "Resample" => Self::Resample { width: 128, height: 72 },
            "MaskRect" => Self::MaskRect { center: [0.5, 0.5], size: [0.5, 0.5], feather_px: 0.0 },
            "MaskEllipse" => {
                Self::MaskEllipse { center: [0.5, 0.5], radii: [0.3, 0.3], feather_px: 0.0 }
            }
            "MaskPolygon" => Self::MaskPolygon {
                points: vec![[0.2, 0.2], [0.8, 0.2], [0.5, 0.8]],
                feather_px: 0.0,
            },
            "MaskBSpline" => Self::MaskBSpline {
                points: vec![[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]],
                feather_px: 0.0,
            },
            "MaskWand" => Self::MaskWand { seed_uv: [0.5, 0.5], tolerance: 0.2 },
            "ChromaMatte" => Self::ChromaMatte {
                key_rgb: [0.05, 0.75, 0.12],
                tol_in: 0.18,
                tol_out: 0.34,
                spill: 0.85,
                spill_method: SpillMethod::Average,
            },
            "LumaMatte" => Self::LumaMatte { low: 0.2, high: 0.9, soft: 0.05, invert: false },
            "DiffMatte" => Self::DiffMatte { threshold: 0.08, softness: 0.1 },
            "PointTrack" => Self::PointTrack { offset_px: [0.0, 0.0] },
            "PlanarTrack" => {
                Self::PlanarTrack { scale: 1.0, rotate_deg: 0.0, translate_px: [0.0, 0.0] }
            }
            "GridWarp" => Self::GridWarp { cols: 4, rows: 4, strength: 0.0 },
            "DisplaceWarp" => Self::DisplaceWarp { strength_px: 0.0 },
            "ParticleEmit" => Self::ParticleEmit {
                count: 16,
                seed: 7,
                size_px: 3.0,
                color: [1.0, 0.72, 0.25, 1.0],
            },
            "ParticleForce" => {
                Self::ParticleForce { gravity: [0.0, 9.8], wind: [0.0, 0.0], drag: 0.05 }
            }
            "ParticleRender" => Self::ParticleRender { opacity: 1.0 },
            "StageLayer" => Self::StageLayer { scene_root: None },
            "Plane3D" => Self::Plane3D,
            "Camera3D" => Self::Camera3D,
            "Light3D" => Self::Light3D,
            "Render3D" => Self::Render3D,
            _ => return None,
        })
    }

    #[must_use]
    pub const fn is_3d_unsupported(&self) -> bool {
        matches!(self, Self::Plane3D | Self::Camera3D | Self::Light3D | Self::Render3D)
    }
}

/// All tool names registered in the Composite add-tool menu and Effects Library.
pub const COMP_TOOL_NAMES: &[&str] = &[
    "Backdrop",
    "NoiseField",
    "Ramp",
    "Title",
    "SoftBlur",
    "Glow",
    "MotionTrail",
    "ToneAdjust",
    "LayerMerge",
    "PlanarXf",
    "CropRect",
    "Resample",
    "MaskRect",
    "MaskEllipse",
    "MaskPolygon",
    "MaskBSpline",
    "MaskWand",
    "ChromaMatte",
    "LumaMatte",
    "DiffMatte",
    "PointTrack",
    "PlanarTrack",
    "GridWarp",
    "DisplaceWarp",
    "ParticleEmit",
    "ParticleForce",
    "ParticleRender",
    "StageLayer",
    "Plane3D",
    "Camera3D",
    "Light3D",
    "Render3D",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompNode {
    pub id: CompNodeId,
    pub name: String,
    pub pos: [f32; 2],
    pub kind: CompNodeKind,
    pub bypassed: bool,
    pub group: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompEdge {
    pub from: CompNodeId,
    pub to: CompNodeId,
    /// `0` = background / main input, `1` = foreground (Merge), `2` = mask/effect input.
    pub to_port: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CompGraph {
    pub nodes: Vec<CompNode>,
    pub edges: Vec<CompEdge>,
    pub viewer_a: Option<CompNodeId>,
    pub viewer_b: Option<CompNodeId>,
}

impl CompGraph {
    /// Default clip composition: `ClipIn -> ClipOut`.
    #[must_use]
    pub fn default_clip_comp() -> Self {
        let id_in = CompNodeId::new();
        let id_out = CompNodeId::new();
        Self {
            nodes: vec![
                CompNode {
                    id: id_in,
                    name: "ClipIn".into(),
                    pos: [80.0, 120.0],
                    kind: CompNodeKind::ClipIn,
                    bypassed: false,
                    group: None,
                },
                CompNode {
                    id: id_out,
                    name: "ClipOut".into(),
                    pos: [480.0, 120.0],
                    kind: CompNodeKind::ClipOut,
                    bypassed: false,
                    group: None,
                },
            ],
            edges: vec![CompEdge { from: id_in, to: id_out, to_port: 0 }],
            viewer_a: Some(id_in),
            viewer_b: Some(id_out),
        }
    }

    pub fn add_node(
        &mut self,
        kind: CompNodeKind,
        name: impl Into<String>,
        pos: [f32; 2],
    ) -> CompNodeId {
        let id = CompNodeId::new();
        self.nodes.push(CompNode {
            id,
            name: name.into(),
            pos,
            kind,
            bypassed: false,
            group: None,
        });
        id
    }

    pub fn connect(&mut self, from: CompNodeId, to: CompNodeId, to_port: u8) {
        self.edges.retain(|e| !(e.to == to && e.to_port == to_port));
        self.edges.push(CompEdge { from, to, to_port });
    }

    #[must_use]
    pub fn node(&self, id: CompNodeId) -> Option<&CompNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: CompNodeId) -> Option<&mut CompNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    #[must_use]
    pub fn find_by_name(&self, query: &str) -> Vec<CompNodeId> {
        let q = query.to_ascii_lowercase();
        self.nodes
            .iter()
            .filter(|n| {
                n.name.to_ascii_lowercase().contains(&q)
                    || n.kind.tool_name().to_ascii_lowercase().contains(&q)
            })
            .map(|n| n.id)
            .collect()
    }

    /// Auto-arrange nodes cleanly left-to-right by topological column.
    pub fn auto_arrange(&mut self) {
        let order = self.topo_order().unwrap_or_else(|_| self.nodes.iter().map(|n| n.id).collect());
        let mut col = std::collections::HashMap::<CompNodeId, usize>::new();
        let mut row_counts = std::collections::HashMap::<usize, usize>::new();
        for id in order {
            let depth = self
                .edges
                .iter()
                .filter(|e| e.to == id)
                .filter_map(|e| col.get(&e.from).copied())
                .max()
                .map_or(0, |d| d + 1);
            col.insert(id, depth);
            let r = row_counts.entry(depth).or_insert(0);
            if let Some(n) = self.node_mut(id) {
                n.pos = [80.0 + depth as f32 * 170.0, 90.0 + (*r as f32) * 90.0];
            }
            *r += 1;
        }
    }

    /// Compute topological order ending at `ClipOut` (errors on cycles).
    pub fn topo_order(&self) -> Result<Vec<CompNodeId>, String> {
        let mut visiting = Vec::<CompNodeId>::new();
        let mut visited = Vec::<CompNodeId>::new();
        let mut out = Vec::<CompNodeId>::new();
        fn visit(
            g: &CompGraph,
            id: CompNodeId,
            visiting: &mut Vec<CompNodeId>,
            visited: &mut Vec<CompNodeId>,
            out: &mut Vec<CompNodeId>,
        ) -> Result<(), String> {
            if visited.contains(&id) {
                return Ok(());
            }
            if visiting.contains(&id) {
                return Err("cycle detected in Composite node graph".into());
            }
            visiting.push(id);
            let inputs: Vec<CompNodeId> =
                g.edges.iter().filter(|e| e.to == id).map(|e| e.from).collect();
            for inp in inputs {
                visit(g, inp, visiting, visited, out)?;
            }
            visiting.retain(|x| *x != id);
            visited.push(id);
            out.push(id);
            Ok(())
        }
        for n in &self.nodes {
            visit(self, n.id, &mut visiting, &mut visited, &mut out)?;
        }
        Ok(out)
    }

    /// Serialize this graph to pretty RON.
    pub fn to_ron_pretty(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_graph_arranges_and_finds_tools() {
        let mut g = CompGraph::default_clip_comp();
        let in_id = g.nodes[0].id;
        let out_id = g.nodes[1].id;
        let xf = g.add_node(
            CompNodeKind::by_name("PlanarXf").unwrap_or(CompNodeKind::ClipIn),
            "Xf1",
            [0.0, 0.0],
        );
        g.connect(in_id, xf, 0);
        g.connect(xf, out_id, 0);
        g.auto_arrange();
        assert_eq!(g.find_by_name("xf"), vec![xf]);
        assert!(g.topo_order().is_ok());
        assert!(CompNodeKind::Plane3D.is_3d_unsupported());
    }
}
