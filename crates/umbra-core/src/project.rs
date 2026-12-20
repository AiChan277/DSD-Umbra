//! Project root, settings and media pool.

use crate::color_graph::{Grade, GradeOwner};
use crate::composite::CompGraph;
use crate::ids::{BinId, ClipId, CurveId, MediaId, ProjectId, TimelineId};
use crate::keyframe::Curve;
use crate::scene::StageScene;
use crate::time::Rational;
use crate::timeline::Timeline;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Working color science, mirroring Resolve's "DaVinci YRGB Color Managed"
/// project modes (`SPEC_COLOR_PAGE.md` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorScience {
    /// Scene-referred managed pipeline. Grading space = Umbra Intermediate
    /// encoding over Umbra Wide Gamut primaries (DWG/DI numerically compatible, ADR-0004).
    UmbraManaged,
    /// ACEScct grading space over AP1, ACES 2.0 output transforms via OCIO.
    AcesCct,
    /// Unmanaged: nodes operate directly on the decoded display-referred signal
    /// (Resolve "DaVinci YRGB" non-managed equivalent).
    Unmanaged,
}

/// Output (timeline-to-display) color space, resolved by OCIO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutputSpace {
    Rec709Gamma24,
    Rec709Gamma22,
    Srgb,
    P3D65Pq1000,
    Rec2100Pq1000,
    Rec2100Hlg,
    /// Any OCIO display/view pair.
    Ocio {
        display: String,
        view: String,
    },
}

/// Controls whether playback decodes generated proxies instead of camera originals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProxyMode {
    /// Always decode camera/original media paths (`Playback > Prefer Camera Originals`).
    #[default]
    Off,
    /// Decode generated proxies when available for playback (`Playback > Use Proxy Media`).
    PreferProxies,
}

/// Project Settings > Image Scaling > mismatched resolution files (`EMAD 2.2`, [RM21]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MismatchedResolution {
    /// Scale the whole image to fit inside the timeline frame (letterbox or pillarbox).
    #[default]
    ScaleEntireImageToFit,
    /// Scale to fill the frame and crop the overflow.
    ScaleFullFrameWithCrop,
    /// One source pixel per timeline pixel, centred, cropped or padded.
    CenterCropNoResize,
    /// Stretch the source to all four corners (aspect not preserved).
    StretchToCorners,
}

/// Project Settings > Image Scaling > resize filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResizeFilter {
    /// Catmull-Rom (the `layer_transform.wgsl` kernel).
    #[default]
    Sharper,
    Smoother,
    Bicubic,
    Bilinear,
}

/// Project Settings > Image Scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageScaling {
    pub mismatched_resolution: MismatchedResolution,
    pub resize_filter: ResizeFilter,
}

/// Project Settings > General Options.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralOptions {
    /// Start timecode of new timelines (SMPTE, `01:00:00:00` as in Resolve).
    pub timeline_start_timecode: String,
    /// Use the timecode embedded in the source clip (true) or count from the file start (false).
    pub use_embedded_timecode: bool,
    /// Derive reel names from the source file name or folder (conform, `EMAD 9`).
    pub assist_reel_names: bool,
}

impl Default for GeneralOptions {
    fn default() -> Self {
        Self {
            timeline_start_timecode: "01:00:00:00".to_owned(),
            use_embedded_timecode: true,
            assist_reel_names: false,
        }
    }
}

/// Render cache mode (Playback > Render Cache, mirrored in Project Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RenderCacheMode {
    None,
    #[default]
    Smart,
    User,
}

/// Project Settings > Capture and Playback (playback-related project values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CapturePlayback {
    pub render_cache: RenderCacheMode,
    /// Show every frame during playback (drop to slower than real time instead of skipping).
    pub show_all_frames: bool,
}

/// Content fingerprint used to keep proxies, thumbnails, waveforms, and relinking valid
/// even after originals are moved across folders (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.3, §8).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaFingerprint {
    /// Total byte size (or summed byte size across sequence frames).
    pub byte_len: u64,
    /// File modification timestamp in nanoseconds since the Unix epoch (advisory); i64 because
    /// RON has no i128 (lasts until 2262).
    pub modified_unix_ns: Option<i64>,
    /// Lowercase hex SHA-256 of `(byte_len, first <= 1 MiB, last <= 1 MiB)`.
    pub sha256: String,
}

/// Output display rendering transform (`SPEC_COLOR_PAGE.md` §4.1, §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OutputDrt {
    /// No output tone mapping; working linear maps directly to display transfer (`PAR-COL-DRT-1`).
    #[default]
    None,
    /// Closed-form Umbra Tone Map (`SPEC_COLOR_PAGE.md` §4.3).
    UmbraToneMap,
}

/// Output gamut compression mode (`SPEC_COLOR_PAGE.md` §4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GamutMapping {
    #[default]
    None,
    /// ACES S-2021-001 style saturation compression above distance 0.8.
    SaturationCompression,
}

/// Working space in which node LUTs are evaluated (`SPEC_COLOR_PAGE.md` §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LutProcessSpace {
    #[default]
    GradingSpace,
    TimelineLinear,
}

/// Project colour management controls (`SPEC_COLOR_PAGE.md` §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorManagement {
    pub output_drt: OutputDrt,
    pub gamut_mapping: GamutMapping,
    /// Timeline working peak luminance in nits (default `1000.0` = 10.0 normalized).
    pub working_luminance_nits: f32,
    /// Umbra Tone Map adaptation slider (default `9.0`, range `0..=20`).
    pub adaptation: f32,
    pub process_node_luts_in: LutProcessSpace,
}

impl Default for ColorManagement {
    fn default() -> Self {
        Self {
            output_drt: OutputDrt::None,
            gamut_mapping: GamutMapping::None,
            working_luminance_nits: 1000.0,
            adaptation: 9.0,
            process_node_luts_in: LutProcessSpace::GradingSpace,
        }
    }
}

/// Project-wide settings. Values are normative defaults from
/// `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.2.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub timeline_width: u32,
    pub timeline_height: u32,
    pub pixel_aspect: Rational,
    pub frame_rate: Rational,
    pub audio_sample_rate: u32,
    pub color_science: ColorScience,
    pub output_space: OutputSpace,
    /// OCIO config path relative to the project or `builtin://umbra-studio-v1`.
    pub ocio_config: String,
    /// Tone mapping, gamut mapping and working luminance settings (`M4-02`).
    #[serde(default)]
    pub color_management: ColorManagement,
    /// Proxy generation preset name (`assets/proxies.toml`).
    pub proxy_preset: String,
    /// Active playback proxy selection mode (`M2-06`).
    #[serde(default)]
    pub proxy_mode: ProxyMode,
    /// Optional explicit project cache directory root (`M2-06`).
    #[serde(default)]
    pub cache_root: Option<String>,
    /// Image Scaling category (`M3-00b`).
    #[serde(default)]
    pub image_scaling: ImageScaling,
    /// General Options category (`M3-00b`).
    #[serde(default)]
    pub general: GeneralOptions,
    /// Capture and Playback category (`M3-00b`).
    #[serde(default)]
    pub capture_playback: CapturePlayback,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            timeline_width: 3840,
            timeline_height: 2160,
            pixel_aspect: Rational { num: 1, den: 1 },
            frame_rate: Rational::FPS_24,
            audio_sample_rate: 48_000,
            color_science: ColorScience::UmbraManaged,
            output_space: OutputSpace::Rec709Gamma24,
            ocio_config: "builtin://umbra-studio-v1".to_owned(),
            color_management: ColorManagement::default(),
            proxy_preset: "prores_proxy_half".to_owned(),
            proxy_mode: ProxyMode::Off,
            cache_root: None,
            image_scaling: ImageScaling::default(),
            general: GeneralOptions::default(),
            capture_playback: CapturePlayback::default(),
        }
    }
}

impl ProjectSettings {
    /// Range checks of `EMAD 2.6`; the Project Settings dialog refuses to save a failing draft.
    pub fn validate(&self) -> crate::CoreResult<()> {
        let bad = |m: &str| Err(crate::CoreError::EditRejected(m.to_owned()));
        if !(16..=32_768).contains(&self.timeline_width)
            || !(16..=32_768).contains(&self.timeline_height)
        {
            return bad("timeline resolution must be 16 to 32768 pixels per side");
        }
        if self.pixel_aspect.num <= 0 || self.pixel_aspect.den <= 0 {
            return bad("pixel aspect ratio must be positive");
        }
        if self.frame_rate.num <= 0 || self.frame_rate.den <= 0 {
            return bad("frame rate must be positive");
        }
        if !matches!(self.audio_sample_rate, 44_100 | 48_000 | 96_000 | 192_000) {
            return bad("audio sample rate must be 44100, 48000, 96000 or 192000 Hz");
        }
        if !is_smpte_timecode(&self.general.timeline_start_timecode) {
            return bad("timeline start timecode must be HH:MM:SS:FF");
        }
        Ok(())
    }
}

/// Frame number of an `HH:MM:SS:FF` timecode at the nominal integer rate of `rate`; a drop-frame
/// `;` timecode at 29.97 or 59.94 is counted drop-frame (inverse of [`crate::time::timecode`]).
#[must_use]
pub fn parse_smpte_frames(tc: &str, rate: crate::time::Rational) -> Option<i64> {
    if !is_smpte_timecode(tc) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| tc.get(r).and_then(|v| v.parse::<i64>().ok());
    let fps = (rate.num + rate.den - 1) / rate.den.max(1);
    let (h, m, s, f) = (n(0..2)?, n(3..5)?, n(6..8)?, n(9..11)?);
    let mut frames = ((h * 60 + m) * 60 + s) * fps + f;
    if tc.as_bytes()[8] == b';' && rate.den == 1001 && (fps == 30 || fps == 60) {
        let drop = fps / 15;
        let minutes = h * 60 + m;
        frames -= drop * (minutes - minutes / 10);
    }
    Some(frames)
}

/// `HH:MM:SS:FF` or drop-frame `HH:MM:SS;FF`, hours < 24, minutes and seconds < 60.
fn is_smpte_timecode(tc: &str) -> bool {
    let b = tc.as_bytes();
    if b.len() != 11 || b[2] != b':' || b[5] != b':' || !(b[8] == b':' || b[8] == b';') {
        return false;
    }
    let field = |i: usize| -> Option<u32> {
        let (hi, lo) = (b[i], b[i + 1]);
        (hi.is_ascii_digit() && lo.is_ascii_digit())
            .then(|| u32::from(hi - b'0') * 10 + u32::from(lo - b'0'))
    };
    matches!(
        (field(0), field(3), field(6), field(9)),
        (Some(h), Some(m), Some(s), Some(_)) if h < 24 && m < 60 && s < 60
    )
}

/// What kind of media an item references.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Image,
    ImageSequence,
    Audio,
    /// Rigged or static 3D model (`.glb/.gltf/.fbx/.vrm`) used as a Flattened 3D layer.
    Model3d,
    /// Vector art (`.svg`) rasterized at the layer's resolution.
    Vector,
    /// Generated content: solid, gradient, text, adjustment layer.
    Generator,
}

/// Probed technical metadata (filled by `umbra-ffi` media probe, M2).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MediaMetadata {
    pub width: u32,
    pub height: u32,
    pub frame_rate: Option<Rational>,
    pub duration_frames: i64,
    pub codec: String,
    pub pixel_format: String,
    pub bit_depth: u8,
    pub audio_channels: u16,
    pub audio_sample_rate: u32,
    /// Input color space name resolved by OCIO (e.g. `"ARRI LogC4"`), or empty = auto.
    pub input_color_space: String,
    pub start_timecode_frame: i64,
    pub reel: String,
    /// User metadata (scene, shot, take, keywords, comments...).
    pub user: Vec<(String, String)>,
    /// Camera format that needs a licensed SDK to decode (EMAD 3.6); such clips never render.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence_required: Option<crate::licence_gate::GatedFormat>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: MediaId,
    pub kind: MediaKind,
    /// Absolute or project-relative path / URI.
    pub path: String,
    pub name: String,
    pub metadata: MediaMetadata,
    /// Path to the generated proxy, if any.
    pub proxy_path: Option<String>,
    /// Path to the waveform cache (`.peak`), if any.
    pub waveform_cache: Option<String>,
    /// Content fingerprint for moved-media relink and proxy lookup (`M2-06`).
    #[serde(default)]
    pub fingerprint: Option<MediaFingerprint>,
    pub bin: BinId,
    /// Clip colour label (EMAD 3.2), `None` = no colour.
    #[serde(default)]
    pub color: Option<ClipColor>,
}

/// Clip colour labels: the Resolve colours plus Umbra amber (EMAD 3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipColor {
    Orange,
    Apricot,
    Yellow,
    Lime,
    Olive,
    Green,
    Teal,
    Navy,
    Blue,
    Purple,
    Violet,
    Pink,
    Tan,
    Beige,
    Brown,
    Chocolate,
    Amber,
}

impl ClipColor {
    pub const ALL: [Self; 17] = [
        Self::Orange,
        Self::Apricot,
        Self::Yellow,
        Self::Lime,
        Self::Olive,
        Self::Green,
        Self::Teal,
        Self::Navy,
        Self::Blue,
        Self::Purple,
        Self::Violet,
        Self::Pink,
        Self::Tan,
        Self::Beige,
        Self::Brown,
        Self::Chocolate,
        Self::Amber,
    ];
}

/// Smart-bin rule (all rules must match).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SmartRule {
    KindIs(MediaKind),
    NameContains(String),
    MetadataEquals { key: String, value: String },
    CodecIs(String),
    ResolutionAtLeast { width: u32, height: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bin {
    pub id: BinId,
    pub name: String,
    pub parent: Option<BinId>,
    /// `Some` = smart bin evaluated live; `None` = manual bin.
    pub smart_rules: Option<Vec<SmartRule>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MediaPool {
    pub bins: Vec<Bin>,
    pub items: Vec<MediaItem>,
    /// Photo page settings of still images (EMAD 3.5, M3-17); a still without an entry is
    /// neutral.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub photos: Vec<PhotoSettings>,
}

/// Photo page settings of one still (EMAD 3.5): File tab metadata, source transform, crop and the
/// Photo tab adjustments, which are Color page Primaries fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PhotoSettings {
    pub media: MediaId,
    /// Star rating 0..=5.
    pub rating: u8,
    /// Good take (S on the Photo page); exclusive with `rejected`.
    pub flagged: bool,
    /// Rejected take (X on the Photo page, RM21 p.580).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rejected: bool,
    pub keywords: Vec<String>,
    /// Source transform: quarter turns clockwise (0..=3), then mirror.
    pub rotate: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Crop of the transformed image in fractions of its size: left, right, top, bottom.
    pub crop: [f32; 4],
    /// Temp, Tint, Lift, Gamma, Gain, Contrast, Pivot, Midtone Detail, Shadows, Highlights,
    /// Saturation and Hue (the other Primaries fields stay neutral on the Photo page).
    pub grade: crate::color_graph::Primaries,
}

impl Default for PhotoSettings {
    fn default() -> Self {
        Self {
            media: MediaId::from_u128(0),
            rating: 0,
            flagged: false,
            rejected: false,
            keywords: Vec::new(),
            rotate: 0,
            flip_h: false,
            flip_v: false,
            crop: [0.0; 4],
            grade: crate::color_graph::Primaries::default(),
        }
    }
}

impl PhotoSettings {
    /// True when rendering the still is unchanged by these settings.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.rotate.is_multiple_of(4)
            && !self.flip_h
            && !self.flip_v
            && self.crop.iter().all(|c| c.abs() < 1e-6)
            && self.grade == crate::color_graph::Primaries::default()
    }
}

impl MediaPool {
    /// Photo page settings of `id` (neutral when it has none).
    #[must_use]
    pub fn photo(&self, id: MediaId) -> PhotoSettings {
        self.photos
            .iter()
            .find(|p| p.media == id)
            .cloned()
            .unwrap_or(PhotoSettings { media: id, ..PhotoSettings::default() })
    }

    /// Store `p` as the settings of its still.
    pub fn set_photo(&mut self, p: PhotoSettings) {
        match self.photos.iter_mut().find(|x| x.media == p.media) {
            Some(x) => *x = p,
            None => self.photos.push(p),
        }
    }

    #[must_use]
    pub fn item(&self, id: MediaId) -> Option<&MediaItem> {
        self.items.iter().find(|m| m.id == id)
    }

    /// Evaluate a smart bin against the pool.
    #[must_use]
    pub fn smart_bin_items(&self, rules: &[SmartRule]) -> Vec<MediaId> {
        self.items
            .iter()
            .filter(|m| rules.iter().all(|r| rule_matches(r, m)))
            .map(|m| m.id)
            .collect()
    }
}

fn rule_matches(rule: &SmartRule, m: &MediaItem) -> bool {
    match rule {
        SmartRule::KindIs(k) => m.kind == *k,
        SmartRule::NameContains(s) => m.name.to_lowercase().contains(&s.to_lowercase()),
        SmartRule::MetadataEquals { key, value } => {
            m.metadata.user.iter().any(|(k, v)| k == key && v == value)
        }
        SmartRule::CodecIs(c) => m.metadata.codec.eq_ignore_ascii_case(c),
        SmartRule::ResolutionAtLeast { width, height } => {
            m.metadata.width >= *width && m.metadata.height >= *height
        }
    }
}

/// The whole document saved as a `.umbra` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub settings: ProjectSettings,
    pub media_pool: MediaPool,
    pub timelines: Vec<Timeline>,
    pub active_timeline: Option<TimelineId>,
    /// Stage page scenes (a Stage composition is placed on the timeline as a clip).
    pub stage_scenes: Vec<StageScene>,
    /// All Color page grades, keyed by their owner (clip / group / timeline).
    pub grades: Vec<(GradeOwner, Grade)>,
    /// Keyframe curves shared by Stage, Rig, Composite, and Inspector properties (M6-08).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub curves: BTreeMap<CurveId, Curve>,
    /// Composite page node graphs keyed by timeline clip (`SPEC_COMPOSITE_PAGE.md`, M6-10).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composites: Vec<(ClipId, CompGraph)>,
}

impl Project {
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: ProjectId::new(),
            name: name.into(),
            settings: ProjectSettings::default(),
            media_pool: MediaPool::default(),
            timelines: Vec::new(),
            active_timeline: None,
            stage_scenes: Vec::new(),
            grades: Vec::new(),
            curves: BTreeMap::new(),
            composites: Vec::new(),
        }
    }

    #[must_use]
    pub fn timeline(&self, id: TimelineId) -> Option<&Timeline> {
        self.timelines.iter().find(|t| t.id == id)
    }

    pub fn timeline_mut(&mut self, id: TimelineId) -> Option<&mut Timeline> {
        self.timelines.iter_mut().find(|t| t.id == id)
    }
}
