//! Timeline, tracks and clips (Edit page data model, `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §4).

use crate::ids::{ClipId, CurveId, MediaId, SceneNodeId, TimelineId, TrackId};
use crate::time::{FrameRange, Rational};
use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
    /// Subtitle / caption track (SRT/WebVTT import, burn-in on Deliver).
    Subtitle,
}

/// Composite (blend) modes shared by the Edit inspector, Stage layers and the
/// Color page Layer Mixer. Formulas: `SPEC_COLOR_PAGE.md` §6.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CompositeMode {
    #[default]
    Normal,
    Add,
    Subtract,
    Difference,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Darken,
    Lighten,
    DarkerColor,
    LighterColor,
    ColorDodge,
    ColorBurn,
    LinearDodge,
    LinearBurn,
    Exclusion,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// Alpha of the layer below is replaced by this layer's luminance.
    LumaMatte,
    AlphaMatte,
}

impl CompositeMode {
    /// Every mode in Inspector menu order.
    pub const ALL: [Self; 29] = [
        Self::Normal,
        Self::Add,
        Self::Subtract,
        Self::Difference,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::VividLight,
        Self::LinearLight,
        Self::PinLight,
        Self::HardMix,
        Self::Darken,
        Self::Lighten,
        Self::DarkerColor,
        Self::LighterColor,
        Self::ColorDodge,
        Self::ColorBurn,
        Self::LinearDodge,
        Self::LinearBurn,
        Self::Exclusion,
        Self::Divide,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
        Self::LumaMatte,
        Self::AlphaMatte,
    ];
}

/// Retime specification (constant speed or a speed-ramp curve).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Speed {
    /// Constant speed as rational (`-1/1` = reverse, `1/2` = 50 %).
    Constant(Rational),
    /// Speed-ramp: a keyframe curve mapping output frame -> source frame (time remap).
    Remap(CurveId),
}

impl Default for Speed {
    fn default() -> Self {
        Self::Constant(Rational { num: 1, den: 1 })
    }
}

/// Frame interpolation for retimed clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RetimeInterpolation {
    #[default]
    Nearest,
    FrameBlend,
    /// GPU optical flow (shared with the Color tracker's flow pyramid).
    OpticalFlow,
}

/// 2D transform of a clip in the Edit inspector (Stage clips use the scene graph instead).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipTransform {
    pub position: [f32; 2],
    pub scale: [f32; 2],
    pub rotation_deg: f32,
    pub anchor: [f32; 2],
    pub crop_ltrb: [f32; 4],
    pub flip_h: bool,
    pub flip_v: bool,
    /// Crop softness in source pixels (EMAD 4.5).
    #[serde(default)]
    pub crop_softness: f32,
}

impl Default for ClipTransform {
    fn default() -> Self {
        Self {
            position: [0.0; 2],
            scale: [1.0; 2],
            rotation_deg: 0.0,
            anchor: [0.0; 2],
            crop_ltrb: [0.0; 4],
            flip_h: false,
            flip_v: false,
            crop_softness: 0.0,
        }
    }
}

/// What a clip plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClipSource {
    Media(MediaId),
    /// A nested timeline (compound clip).
    Compound(TimelineId),
    /// A Stage page composition rendered through `umbra-stage`.
    Stage(SceneNodeId),
    Generator(Generator),
    /// Adjustment layer: grades/effects apply to everything below it.
    Adjustment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Generator {
    Solid {
        rgba: [f32; 4],
    },
    Gradient {
        from: [f32; 4],
        to: [f32; 4],
        angle_deg: f32,
    },
    /// Text (EMAD 11): `font` is a family of `assets/fonts` or a TTF/OTF path, `size_px` the em
    /// size in timeline pixels, colours display-referred (sRGB-encoded) RGBA.
    Text {
        text: String,
        font: String,
        size_px: f32,
        rgba: [f32; 4],
        #[serde(default, skip_serializing_if = "TextStyle::is_default")]
        style: TextStyle,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Layout and decoration of a text generator (EMAD 11). Colours are display-referred RGBA; an
/// alpha of 0 turns the decoration off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub align: TextAlign,
    /// Centre of the text block as a fraction of the frame (0,0 top left).
    pub position: [f32; 2],
    /// Line advance as a multiple of the font's line height.
    pub line_spacing: f32,
    /// Extra advance after each glyph, in timeline pixels.
    pub tracking: f32,
    pub kerning: bool,
    pub stroke_px: f32,
    pub stroke_rgba: [f32; 4],
    /// Shadow offset in timeline pixels (+y down) and blur radius.
    pub shadow_offset: [f32; 2],
    pub shadow_softness: f32,
    pub shadow_rgba: [f32; 4],
    /// Background box around the text block, padded by `background_pad` pixels.
    pub background_pad: f32,
    pub background_rgba: [f32; 4],
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            align: TextAlign::Center,
            position: [0.5, 0.5],
            line_spacing: 1.0,
            tracking: 0.0,
            kerning: true,
            stroke_px: 0.0,
            stroke_rgba: [0.0; 4],
            shadow_offset: [0.0; 2],
            shadow_softness: 0.0,
            shadow_rgba: [0.0; 4],
            background_pad: 0.0,
            background_rgba: [0.0; 4],
        }
    }
}

impl TextStyle {
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Transition {
    CrossDissolve,
    DipToColor {
        rgba: [f32; 4],
    },
    Wipe {
        angle_deg: f32,
        softness: f32,
    },
    /// Both clips move: the incoming one pushes the outgoing one out of frame.
    Push {
        angle_deg: f32,
    },
    /// The incoming clip slides in over the still outgoing one.
    Slide {
        angle_deg: f32,
    },
    /// A circle opening from the centre.
    Iris {
        softness: f32,
    },
    /// User WGSL transition loaded by the hot-reload FX system.
    CustomWgsl {
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    pub source: ClipSource,
    /// Placement on the timeline (timeline frames).
    pub range: FrameRange,
    /// First source frame used (source frames at the media's own rate).
    pub source_in: i64,
    pub speed: Speed,
    pub retime: RetimeInterpolation,
    pub enabled: bool,
    pub opacity: f32,
    pub composite: CompositeMode,
    pub transform: ClipTransform,
    /// Audio clip gain in dB.
    pub gain_db: f32,
    /// Audio fade-in and fade-out handles in timeline frames (linear, EMAD 10).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out: i64,
    /// Clips sharing a link group move/trim together (A/V sync).
    pub link_group: Option<u64>,
    /// Color page clip grade id (Pre/Post-clip groups resolved via `GradeOwner`).
    pub has_grade: bool,
    /// Optional Color page group name resolving `PreClipGroup` / `PostClipGroup` grades (M4-03).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color_group: String,
    /// Ordered list of OFX-like effect instances by name (Edit/Stage FX library).
    pub effects: Vec<EffectInstance>,
    /// Inspector keyframes (M3-13): one curve per animated parameter, named by its
    /// `params` id, keys in frames from the clip start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keyframes: Vec<crate::keyframe::Curve>,
}

impl Clip {
    #[must_use]
    pub fn new(name: impl Into<String>, source: ClipSource, range: FrameRange) -> Self {
        Self {
            id: ClipId::new(),
            name: name.into(),
            source,
            range,
            source_in: 0,
            speed: Speed::default(),
            retime: RetimeInterpolation::default(),
            enabled: true,
            opacity: 1.0,
            composite: CompositeMode::Normal,
            transform: ClipTransform::default(),
            gain_db: 0.0,
            fade_in: 0,
            fade_out: 0,
            link_group: None,
            has_grade: false,
            color_group: String::new(),
            effects: Vec::new(),
            keyframes: Vec::new(),
        }
    }
}

/// A parametric effect (built-in or user WGSL). Parameter values may be animated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectInstance {
    pub effect: String,
    pub enabled: bool,
    pub params: Vec<(String, ParamValue)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ParamValue {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Color([f32; 4]),
    Bool(bool),
    Int(i32),
    /// Animated: value comes from a keyframe curve.
    Curve(CurveId),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub kind: TrackKind,
    pub name: String,
    pub enabled: bool,
    pub locked: bool,
    /// Audio-only: solo/mute and bus routing (audio graph in `umbra-audio`).
    pub muted: bool,
    pub solo: bool,
    pub output_bus: Option<String>,
    /// Clips sorted by `range.start`, non-overlapping (invariant I-TL-1).
    pub clips: Vec<Clip>,
    /// Auto Track Selector (EMAD 4.2): inserts and ripples move this track.
    #[serde(default = "default_true")]
    pub auto_select: bool,
    /// Transitions at this track's edit points (EMAD 4.4, `crate::transition`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<crate::transition::TrackTransition>,
}

const fn is_zero(v: &i64) -> bool {
    *v == 0
}

const fn default_true() -> bool {
    true
}

impl Track {
    #[must_use]
    pub fn new(kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id: TrackId::new(),
            kind,
            name: name.into(),
            enabled: true,
            locked: false,
            muted: false,
            solo: false,
            output_bus: None,
            clips: Vec::new(),
            auto_select: true,
            transitions: Vec::new(),
        }
    }

    /// Insert keeping invariant I-TL-1 (sorted, no overlap). Overwrite/ripple
    /// semantics are separate commands (M3); this primitive rejects overlap.
    pub fn insert_clip(&mut self, clip: Clip) -> CoreResult<()> {
        if self.locked {
            return Err(CoreError::EditRejected(format!("track {} is locked", self.name)));
        }
        if clip.range.duration <= 0 {
            return Err(CoreError::EditRejected("clip duration must be > 0".to_owned()));
        }
        if let Some(other) = self.clips.iter().find(|c| c.range.overlaps(clip.range)) {
            return Err(CoreError::Overlap { track: self.name.clone(), other: other.name.clone() });
        }
        let idx = self.clips.partition_point(|c| c.range.start < clip.range.start);
        self.clips.insert(idx, clip);
        Ok(())
    }

    /// Remove a clip by id and return it.
    pub fn remove_clip(&mut self, id: ClipId) -> CoreResult<Clip> {
        let idx = self
            .clips
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| CoreError::NotFound(format!("clip {id}")))?;
        Ok(self.clips.remove(idx))
    }

    /// Clip active at `frame`, if any.
    #[must_use]
    pub fn clip_at(&self, frame: i64) -> Option<&Clip> {
        let idx = self.clips.partition_point(|c| c.range.end() <= frame);
        self.clips.get(idx).filter(|c| c.range.contains(frame))
    }

    /// Check invariant I-TL-1.
    #[must_use]
    pub fn is_consistent(&self) -> bool {
        self.clips.windows(2).all(|w| w[0].range.end() <= w[1].range.start)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub frame: i64,
    pub duration: i64,
    pub name: String,
    pub note: String,
    pub color: MarkerColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkerColor {
    Blue,
    Cyan,
    Green,
    Yellow,
    Red,
    Pink,
    Purple,
    Fuchsia,
    Rose,
    Lavender,
    Sky,
    Mint,
    Lemon,
    Sand,
    Cocoa,
    Cream,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub id: TimelineId,
    pub name: String,
    pub frame_rate: Rational,
    pub start_timecode_frame: i64,
    /// Video tracks bottom (V1) to top. Higher index composites over lower.
    pub video_tracks: Vec<Track>,
    /// Audio tracks A1..An.
    pub audio_tracks: Vec<Track>,
    pub subtitle_tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub in_point: Option<i64>,
    pub out_point: Option<i64>,
}

impl Timeline {
    #[must_use]
    pub fn new(name: impl Into<String>, frame_rate: Rational) -> Self {
        Self {
            id: TimelineId::new(),
            name: name.into(),
            frame_rate,
            start_timecode_frame: 0,
            video_tracks: vec![Track::new(TrackKind::Video, "V1")],
            audio_tracks: vec![Track::new(TrackKind::Audio, "A1")],
            subtitle_tracks: Vec::new(),
            markers: Vec::new(),
            in_point: None,
            out_point: None,
        }
    }

    pub fn track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        self.video_tracks
            .iter_mut()
            .chain(self.audio_tracks.iter_mut())
            .chain(self.subtitle_tracks.iter_mut())
            .find(|t| t.id == id)
    }

    /// Timeline duration = end of the last clip on any track.
    #[must_use]
    pub fn duration(&self) -> i64 {
        self.video_tracks
            .iter()
            .chain(self.audio_tracks.iter())
            .chain(self.subtitle_tracks.iter())
            .filter_map(|t| t.clips.last())
            .map(|c| c.range.end())
            .max()
            .unwrap_or(0)
    }

    /// Video layers visible at `frame`, bottom to top (compositing order).
    #[must_use]
    pub fn video_stack_at(&self, frame: i64) -> Vec<&Clip> {
        self.video_tracks
            .iter()
            .filter(|t| t.enabled)
            .filter_map(|t| t.clip_at(frame))
            .filter(|c| c.enabled)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(range: FrameRange) -> Clip {
        Clip::new("s", ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }), range)
    }

    #[test]
    fn insert_keeps_order_and_rejects_overlap() -> CoreResult<()> {
        let mut t = Track::new(TrackKind::Video, "V1");
        t.insert_clip(solid(FrameRange::new(20, 10)))?;
        t.insert_clip(solid(FrameRange::new(0, 10)))?;
        assert!(t.insert_clip(solid(FrameRange::new(5, 10))).is_err());
        assert!(t.is_consistent());
        assert_eq!(t.clips[0].range.start, 0);
        assert!(t.clip_at(25).is_some());
        assert!(t.clip_at(15).is_none());
        Ok(())
    }

    #[test]
    fn stack_order_is_bottom_to_top() -> CoreResult<()> {
        let mut tl = Timeline::new("t", Rational::FPS_24);
        tl.video_tracks.push(Track::new(TrackKind::Video, "V2"));
        let mut a = solid(FrameRange::new(0, 10));
        a.name = "bottom".into();
        let mut b = solid(FrameRange::new(0, 10));
        b.name = "top".into();
        tl.video_tracks[0].insert_clip(a)?;
        tl.video_tracks[1].insert_clip(b)?;
        let stack = tl.video_stack_at(3);
        assert_eq!(stack.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["bottom", "top"]);
        assert_eq!(tl.duration(), 10);
        Ok(())
    }
}
