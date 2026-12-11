//! Project root, settings and media pool.

use crate::color_graph::{Grade, GradeOwner};
use crate::ids::{BinId, MediaId, ProjectId, TimelineId};
use crate::scene::StageScene;
use crate::time::Rational;
use crate::timeline::Timeline;
use serde::{Deserialize, Serialize};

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

/// Content fingerprint used to keep proxies, thumbnails, waveforms, and relinking valid
/// even after originals are moved across folders (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.3, §8).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaFingerprint {
    /// Total byte size (or summed byte size across sequence frames).
    pub byte_len: u64,
    /// File modification timestamp in nanoseconds since the Unix epoch (advisory).
    pub modified_unix_ns: Option<i128>,
    /// Lowercase hex SHA-256 of `(byte_len, first <= 1 MiB, last <= 1 MiB)`.
    pub sha256: String,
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
    /// Proxy generation preset name (`assets/proxies.toml`).
    pub proxy_preset: String,
    /// Active playback proxy selection mode (`M2-06`).
    #[serde(default)]
    pub proxy_mode: ProxyMode,
    /// Optional explicit project cache directory root (`M2-06`).
    #[serde(default)]
    pub cache_root: Option<String>,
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
            proxy_preset: "prores_proxy_half".to_owned(),
            proxy_mode: ProxyMode::Off,
            cache_root: None,
        }
    }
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
}

impl MediaPool {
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
