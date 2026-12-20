//! Stage page 2.5D scene graph data model (`SPEC_STAGE_PAGE.md` §2).
//!
//! World units are **centimetres**, right-handed, +Y up, camera looking down
//! -Z (the multiplane convention: a layer at larger -Z is further from camera).
//! This crate stores data only; `umbra-stage` evaluates and renders it.

use crate::ids::{CurveId, MediaId, SceneNodeId};
use crate::timeline::CompositeMode;
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// A scalar that may be animated by a keyframe curve.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Anim {
    pub value: f32,
    pub curve: Option<CurveId>,
}

impl Anim {
    #[must_use]
    pub const fn fixed(value: f32) -> Self {
        Self { value, curve: None }
    }
}

/// Transform with pivot/anchor (After Effects semantics: anchor in layer-local units).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform3 {
    pub position: [Anim; 3],
    /// Euler degrees, applied in Z-Y-X order (roll last), matching AE "Orientation + Rotation".
    pub rotation_deg: [Anim; 3],
    pub scale: [Anim; 3],
    pub anchor: [Anim; 3],
}

impl Default for Transform3 {
    fn default() -> Self {
        Self {
            position: [Anim::fixed(0.0); 3],
            rotation_deg: [Anim::fixed(0.0); 3],
            scale: [Anim::fixed(1.0); 3],
            anchor: [Anim::fixed(0.0); 3],
        }
    }
}

impl Transform3 {
    /// Local matrix from the static values: `T(position) * R * S * T(-anchor)`.
    /// (Animated evaluation substitutes curve values first — see `umbra-stage::eval`.)
    #[must_use]
    pub fn static_matrix(&self) -> Mat4 {
        let p = Vec3::new(self.position[0].value, self.position[1].value, self.position[2].value);
        let r = Quat::from_euler(
            EulerRot::ZYX,
            self.rotation_deg[2].value.to_radians(),
            self.rotation_deg[1].value.to_radians(),
            self.rotation_deg[0].value.to_radians(),
        );
        let s = Vec3::new(self.scale[0].value, self.scale[1].value, self.scale[2].value);
        let a = Vec3::new(self.anchor[0].value, self.anchor[1].value, self.anchor[2].value);
        Mat4::from_scale_rotation_translation(s, r, p) * Mat4::from_translation(-a)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightKind {
    Point,
    Spot,
    /// Rectangular emitter (soft box / lantern behind the screen).
    Area,
    /// Sun-like parallel light (penumbra from angular diameter).
    Directional,
}

/// Physical light (`SPEC_STAGE_PAGE.md` §3.4).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Light {
    pub kind: LightKind,
    /// Emitter radius in cm (Point/Spot), or half-extent for Area (x,y). Drives penumbra width.
    pub radius_cm: Anim,
    pub area_size_cm: [Anim; 2],
    /// Angular diameter in degrees (Directional only; the sun is ~0.53 deg).
    pub angular_diameter_deg: Anim,
    /// Correlated colour temperature, Kelvin (1000..40000), converted via CIE daylight / Planck locus.
    pub temperature_k: Anim,
    /// Optional RGB gel multiplier in working space.
    pub gel_rgb: [f32; 3],
    /// Luminous intensity in candela-like relative units; 1.0 = exposure-neutral key.
    pub intensity: Anim,
    pub spot_inner_deg: Anim,
    pub spot_outer_deg: Anim,
    pub flicker: Flicker,
    pub casts_shadows: bool,
}

/// Procedural flicker (oil lamp / candle used in wayang kulit `blencong`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Flicker {
    pub enabled: bool,
    /// 0..1 depth of intensity modulation.
    pub amount: f32,
    /// Base frequency, Hz.
    pub frequency_hz: f32,
    /// Fractal octaves of the 1D noise (1..6).
    pub octaves: u8,
    /// Positional jitter of the emitter in cm (moves the shadows — the signature look).
    pub position_jitter_cm: f32,
    pub seed: u32,
}

impl Default for Flicker {
    fn default() -> Self {
        Self {
            enabled: false,
            amount: 0.15,
            frequency_hz: 7.0,
            octaves: 3,
            position_jitter_cm: 0.4,
            seed: 1,
        }
    }
}

/// Diffuser screen (the `kelir` in wayang kulit) — `SPEC_STAGE_PAGE.md` §4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diffuser {
    pub size_cm: [f32; 2],
    /// Fraction of light transmitted (0..1).
    pub transmittance: Anim,
    /// Gaussian scattering sigma at 1 cm thickness, in cm (spreads every shadow edge).
    pub scatter_sigma_cm: Anim,
    /// Subsurface tint (warm cotton ~ [1.0, 0.92, 0.78]).
    pub sss_tint: [f32; 3],
    /// Procedural weave texture strength 0..1 and thread pitch in mm.
    pub weave_strength: Anim,
    pub weave_pitch_mm: f32,
    /// Fabric wrinkle displacement amplitude (cm) — bends shadows.
    pub wrinkle_cm: Anim,
    pub seed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub focal_length_mm: Anim,
    /// Sensor width in mm (Super 35 = 24.89).
    pub sensor_width_mm: f32,
    pub f_stop: Anim,
    pub focus_distance_cm: Anim,
    pub dof_enabled: bool,
    pub shake: CameraShake,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraShake {
    pub enabled: bool,
    pub amplitude_cm: f32,
    pub rotation_deg: f32,
    pub frequency_hz: f32,
    pub seed: u32,
}

/// Rendering style of a Flattened 3D layer (`SPEC_STAGE_PAGE.md` §9.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flat3dStyle {
    /// Flat unlit albedo.
    Flat,
    /// N-band cel shading.
    Toon,
    /// Solid black/alpha silhouette (shadow-puppet mode).
    Silhouette,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flat3d {
    pub model: MediaId,
    pub style: Flat3dStyle,
    pub toon_bands: u8,
    pub outline_px: f32,
    pub outline_rgba: [f32; 4],
    /// Offscreen buffer resolution (px); the result is a 2D layer in the scene.
    pub buffer_size: [u32; 2],
    /// Active clip in the model's animation set and its time offset (frames).
    pub animation: Option<String>,
    pub animation_offset: i64,
    /// Bone overrides keyed in the Stage timeline: (bone name, curve ids for rot xyz).
    pub bone_overrides: Vec<(String, [Option<CurveId>; 3])>,
}

/// 2D rig: Delaunay mesh + bone hierarchy (`SPEC_STAGE_PAGE.md` §10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Rig2d {
    pub vertices: Vec<[f32; 2]>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<[u32; 3]>,
    pub bones: Vec<Bone2d>,
    /// Per-vertex up to 4 influences: (bone index, weight); weights sum to 1.
    pub weights: Vec<[(u16, f32); 4]>,
    pub ik_chains: Vec<IkChain2d>,
}

impl Rig2d {
    /// Serialize this rig as pretty-printed RON (`M7-04`).
    pub fn to_ron_pretty(&self) -> Result<String, String> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bone2d {
    pub name: String,
    pub parent: Option<u16>,
    pub rest_pos: [f32; 2],
    pub rest_angle_deg: f32,
    pub length: f32,
    pub angle: Anim,
    pub stretch: Anim,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IkChain2d {
    pub name: String,
    /// Bone indices root -> tip.
    pub bones: Vec<u16>,
    pub target: [Anim; 2],
    /// `true` = bend direction counter-clockwise (2-bone analytic solver).
    pub bend_positive: bool,
    pub fk_ik_blend: Anim,
}

/// Keyers and masks attached to a layer (`SPEC_STAGE_PAGE.md` §8).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Matte {
    Chroma {
        key_rgb: [f32; 3],
        tolerance: f32,
        softness: f32,
        spill: f32,
        spill_method: SpillMethod,
    },
    Luma {
        low: f32,
        high: f32,
        softness: f32,
        invert: bool,
    },
    Difference {
        clean_plate: MediaId,
        threshold: f32,
        softness: f32,
    },
    /// Closed Bezier path: control points with in/out tangents, feather in px.
    Bezier {
        points: Vec<[[f32; 2]; 3]>,
        feather_px: f32,
        invert: bool,
        mode: MaskMode,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpillMethod {
    Average,
    DoubleAverage,
    Limit,
    /// 3D spill suppression: project out the key-colour vector in YCbCr.
    Projection3d,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaskMode {
    Add,
    Subtract,
    Intersect,
    Difference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SceneNodeKind {
    Group,
    /// A 2D plane showing media (image/video/SVG/clip). `size_cm` is the plane size at scale 1.
    Layer {
        media: Option<MediaId>,
        size_cm: [f32; 2],
        composite: CompositeMode,
        opacity: Anim,
        casts_shadow: bool,
        receives_light: bool,
        mattes: Vec<Matte>,
    },
    // Large payloads are boxed so a scene node stays small (clippy::large_enum_variant).
    Light(Box<Light>),
    Diffuser(Box<Diffuser>),
    Camera(Box<Camera>),
    Rig(Box<Rig2d>),
    Flat3d(Box<Flat3d>),
    /// Atmosphere volume (fog / aerial perspective / god rays) — `SPEC_STAGE_PAGE.md` §6.
    Atmosphere {
        density: Anim,
        height_falloff: f32,
        color: [f32; 3],
        anisotropy_g: f32,
        god_rays: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneNode {
    pub id: SceneNodeId,
    pub name: String,
    pub parent: Option<SceneNodeId>,
    pub transform: Transform3,
    pub visible: bool,
    pub locked: bool,
    pub kind: SceneNodeKind,
}

/// A Stage composition. Placed on the Edit timeline as `ClipSource::Stage(root)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageScene {
    pub root: SceneNodeId,
    pub name: String,
    pub resolution: [u32; 2],
    pub active_camera: Option<SceneNodeId>,
    pub nodes: Vec<SceneNode>,
    /// Post stack (bloom/halation, light wrap, lens flare...) applied after compositing.
    pub post: Vec<crate::timeline::EffectInstance>,
}

impl StageScene {
    #[must_use]
    pub fn node(&self, id: SceneNodeId) -> Option<&SceneNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// World matrix by walking parents (static values). Cycles are rejected
    /// by the add-node command, so depth is bounded by `nodes.len()`.
    #[must_use]
    pub fn world_matrix(&self, id: SceneNodeId) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        let mut cur = self.node(id);
        let mut guard = 0usize;
        while let Some(n) = cur {
            m = n.transform.static_matrix() * m;
            cur = n.parent.and_then(|p| self.node(p));
            guard += 1;
            if guard > self.nodes.len() {
                break;
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_rotates_around_pivot() {
        let mut t = Transform3 {
            anchor: [Anim::fixed(10.0), Anim::fixed(0.0), Anim::fixed(0.0)],
            position: [Anim::fixed(10.0), Anim::fixed(0.0), Anim::fixed(0.0)],
            ..Transform3::default()
        };
        t.rotation_deg[2] = Anim::fixed(90.0);
        // The anchor point itself maps to the position.
        let p = t.static_matrix().transform_point3(Vec3::new(10.0, 0.0, 0.0));
        assert!((p - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-4);
        // A point 1 cm right of the anchor rotates to 1 cm above it.
        let q = t.static_matrix().transform_point3(Vec3::new(11.0, 0.0, 0.0));
        assert!((q - Vec3::new(10.0, 1.0, 0.0)).length() < 1e-4);
    }
}
