//! User preferences (`<data>/preferences.toml`) and the Preferences / Project Settings dialog
//! drafts (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.6, task M3-00b).
//!
//! Both dialogs edit a draft copy. Save writes the draft (preferences file, or the project through
//! the library) and Cancel drops it, so a cancelled dialog never touches a file.

use dear_imgui_rs::Ui;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;
use thiserror::Error;
use umbra_core::project::ProjectSettings;

/// Errors of the preferences file.
#[derive(Debug, Error)]
pub enum PreferencesError {
    #[error("preferences i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("preferences file is not valid TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("preferences could not be written: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("invalid preference value: {0}")]
    Invalid(String),
}

/// GPU processing mode (Resolve: System > Memory and GPU > GPU Processing Mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GpuProcessingMode {
    #[default]
    Auto,
    Dx12,
    Vulkan,
}

/// System > Memory and GPU.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryAndGpu {
    /// Upper bound of the RAM frame cache in GiB (0 = automatic, 50 % of physical RAM).
    pub ram_limit_gib: u32,
    pub gpu_processing_mode: GpuProcessingMode,
    /// Empty = automatic selection; otherwise a `--gpu-adapter` selector.
    pub gpu_selection: String,
}

impl Default for MemoryAndGpu {
    fn default() -> Self {
        Self {
            ram_limit_gib: 0,
            gpu_processing_mode: GpuProcessingMode::Auto,
            gpu_selection: String::new(),
        }
    }
}

/// System > Media Storage: cache locations in priority order (empty = beside the project).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaStorage {
    pub cache_locations: Vec<String>,
    /// Show mounted volumes in the Media Storage panel.
    pub show_mounted_volumes: bool,
}

/// System > Decode Options (hardware first, ADR-0007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecodeOptions {
    pub hardware_decode_h264_hevc: bool,
    pub hardware_decode_av1: bool,
    pub gpu_prores_dnx: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self { hardware_decode_h264_hevc: true, hardware_decode_av1: true, gpu_prores_dnx: true }
    }
}

/// System > Audio I/O.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioIo {
    /// Output device name; empty = system default.
    pub output_device: String,
    /// Device buffer in frames (0 = device default).
    pub buffer_frames: u32,
}

/// User > UI Settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: String,
    /// Reopen the most recent project at start instead of showing the Project Manager (§2.5).
    pub reload_last_project: bool,
    pub theme: String,
    pub show_focus_indicators: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: "en".to_owned(),
            reload_last_project: false,
            theme: "umbra-dark".to_owned(),
            show_focus_indicators: true,
        }
    }
}

/// User > Project Save and Load.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSaveLoad {
    pub autosave: bool,
    pub autosave_interval_min: u32,
    pub autosave_copies: u32,
}

impl Default for ProjectSaveLoad {
    fn default() -> Self {
        Self { autosave: true, autosave_interval_min: 2, autosave_copies: 10 }
    }
}

/// Playback performance mode (Resolve: User > Playback Settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PerformanceMode {
    #[default]
    Auto,
    Off,
}

/// User > Playback.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackPrefs {
    pub performance_mode: PerformanceMode,
    pub hide_ui_overlays: bool,
    pub show_all_video_frames: bool,
    pub minimize_interface_updates: bool,
}

/// User > Keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyboardPrefs {
    /// Keymap preset id (`davinci`, `premiere`, `blender`).
    pub preset: String,
}

impl Default for KeyboardPrefs {
    fn default() -> Self {
        Self { preset: "davinci".to_owned() }
    }
}

/// Preferences > System.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemPrefs {
    pub memory_and_gpu: MemoryAndGpu,
    pub media_storage: MediaStorage,
    pub decode_options: DecodeOptions,
    pub audio_io: AudioIo,
}

/// Preferences > User.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPrefs {
    pub ui_settings: UiSettings,
    pub project_save_load: ProjectSaveLoad,
    pub playback: PlaybackPrefs,
    pub keyboard: KeyboardPrefs,
}

/// The whole `<data>/preferences.toml` document.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub system: SystemPrefs,
    pub user: UserPrefs,
}

impl Preferences {
    /// Range checks of §2.6; Save refuses a draft that fails them.
    pub fn validate(&self) -> Result<(), PreferencesError> {
        let ps = &self.user.project_save_load;
        if !(1..=60).contains(&ps.autosave_interval_min) {
            return Err(PreferencesError::Invalid("autosave interval must be 1 to 60 min".into()));
        }
        if !(1..=100).contains(&ps.autosave_copies) {
            return Err(PreferencesError::Invalid("autosave copies must be 1 to 100".into()));
        }
        if self.system.memory_and_gpu.ram_limit_gib > 4096 {
            return Err(PreferencesError::Invalid("RAM limit must be at most 4096 GiB".into()));
        }
        if !matches!(self.user.keyboard.preset.as_str(), "davinci" | "premiere" | "blender") {
            return Err(PreferencesError::Invalid(format!(
                "unknown keymap preset {}",
                self.user.keyboard.preset
            )));
        }
        Ok(())
    }

    /// Read `path`; a missing file yields the defaults. Unknown keys are ignored and missing
    /// keys take their defaults, so older and newer files both load.
    pub fn load(path: &Path) -> Result<Self, PreferencesError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(toml::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Validate and write atomically (`*.tmp` + rename).
    pub fn save(&self, path: &Path) -> Result<(), PreferencesError> {
        self.validate()?;
        let text = format!(
            "# DSD Umbra preferences (<data>/preferences.toml, SPEC_EDIT_MEDIA_AUDIO_DELIVER 2.6).\n\n{}",
            toml::to_string_pretty(self)?
        );
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// A dialog editing a draft copy of `T`: Save commits, Cancel discards (§2.6).
#[derive(Debug, Clone)]
pub struct DraftDialog<T: Clone + PartialEq> {
    committed: T,
    pub draft: T,
}

impl<T: Clone + PartialEq> DraftDialog<T> {
    #[must_use]
    pub fn new(committed: T) -> Self {
        Self { draft: committed.clone(), committed }
    }

    /// Whether the draft differs from the committed value.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.draft != self.committed
    }

    /// Drop the draft and return to the committed value.
    pub fn cancel(&mut self) {
        self.draft = self.committed.clone();
    }

    /// The committed value.
    #[must_use]
    pub fn committed(&self) -> &T {
        &self.committed
    }

    /// Make the draft the committed value after the caller persisted it.
    pub fn mark_saved(&mut self) {
        self.committed = self.draft.clone();
    }
}

/// Preferences dialog: save writes `<data>/preferences.toml`.
pub type PreferencesDialog = DraftDialog<Preferences>;
/// Project Settings dialog: save writes the project through the library.
pub type ProjectSettingsDialog = DraftDialog<ProjectSettings>;

impl PreferencesDialog {
    /// Write the draft to `path` and commit it. On error nothing is committed.
    pub fn save_to(&mut self, path: &Path) -> Result<(), PreferencesError> {
        self.draft.save(path)?;
        self.mark_saved();
        Ok(())
    }
}

/// Categories of Preferences > System, in Resolve order (survey section 5).
pub const SYSTEM_CATEGORIES: [&str; 4] =
    ["Memory and GPU", "Media Storage", "Decode Options", "Audio I/O"];
/// Categories of Preferences > User.
pub const USER_CATEGORIES: [&str; 4] =
    ["UI Settings", "Project Save and Load", "Playback", "Keyboard"];
/// Categories of the Project Settings dialog.
pub const PROJECT_CATEGORIES: [&str; 5] = [
    "Master Settings",
    "Image Scaling",
    "Color Management",
    "General Options",
    "Capture and Playback",
];

fn u32_field(ui: &Ui, label: &str, v: &mut u32) {
    let mut i = i32::try_from(*v).unwrap_or(i32::MAX);
    if ui.input_int(label, &mut i) {
        *v = u32::try_from(i.max(0)).unwrap_or(0);
    }
}

fn i64_field(ui: &Ui, label: &str, v: &mut i64) {
    let mut i = i32::try_from(*v).unwrap_or(i32::MAX);
    if ui.input_int(label, &mut i) {
        *v = i64::from(i);
    }
}

fn choice<T: Copy + PartialEq>(ui: &Ui, label: &str, value: &mut T, options: &[(&str, T)]) {
    ui.text(label);
    for (name, opt) in options {
        ui.same_line();
        if ui.radio_button(format!("{name}##{label}"), *value == *opt) {
            *value = *opt;
        }
    }
}

/// Draw one Preferences > System category.
pub fn draw_system_category(ui: &Ui, p: &mut SystemPrefs, category: usize) {
    match category {
        0 => {
            let m = &mut p.memory_and_gpu;
            u32_field(ui, "RAM cache limit (GiB, 0 = automatic)", &mut m.ram_limit_gib);
            choice(
                ui,
                "GPU processing mode",
                &mut m.gpu_processing_mode,
                &[
                    ("Auto", GpuProcessingMode::Auto),
                    ("DX12", GpuProcessingMode::Dx12),
                    ("Vulkan", GpuProcessingMode::Vulkan),
                ],
            );
            ui.input_text("GPU selection (empty = automatic)", &mut m.gpu_selection).build();
        }
        1 => {
            let m = &mut p.media_storage;
            let mut text = m.cache_locations.join("\n");
            if ui
                .input_text_multiline("Cache locations (one per line)", &mut text, [0.0, 80.0])
                .build()
            {
                m.cache_locations = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            ui.checkbox("Show mounted volumes", &mut m.show_mounted_volumes);
        }
        2 => {
            let d = &mut p.decode_options;
            ui.checkbox("Decode H.264 and H.265 with hardware", &mut d.hardware_decode_h264_hevc);
            ui.checkbox("Decode AV1 with hardware", &mut d.hardware_decode_av1);
            ui.checkbox("Use the GPU for ProRes and DNxHR", &mut d.gpu_prores_dnx);
        }
        _ => {
            let a = &mut p.audio_io;
            ui.input_text("Output device (empty = system default)", &mut a.output_device).build();
            u32_field(ui, "Buffer size (frames, 0 = device default)", &mut a.buffer_frames);
        }
    }
}

/// Draw one Preferences > User category.
pub fn draw_user_category(ui: &Ui, p: &mut UserPrefs, category: usize) {
    match category {
        0 => {
            let u = &mut p.ui_settings;
            ui.input_text("Language", &mut u.language).build();
            ui.checkbox("Reload last project at startup", &mut u.reload_last_project);
            ui.input_text("Theme", &mut u.theme).build();
            ui.checkbox("Show focus indicators", &mut u.show_focus_indicators);
        }
        1 => {
            let s = &mut p.project_save_load;
            ui.checkbox("Autosave", &mut s.autosave);
            u32_field(ui, "Autosave interval (min)", &mut s.autosave_interval_min);
            u32_field(ui, "Autosave copies", &mut s.autosave_copies);
        }
        2 => {
            let pb = &mut p.playback;
            choice(
                ui,
                "Performance mode",
                &mut pb.performance_mode,
                &[("Auto", PerformanceMode::Auto), ("Off", PerformanceMode::Off)],
            );
            ui.checkbox("Hide UI overlays", &mut pb.hide_ui_overlays);
            ui.checkbox("Show all video frames", &mut pb.show_all_video_frames);
            ui.checkbox(
                "Minimize interface updates during playback",
                &mut pb.minimize_interface_updates,
            );
        }
        _ => {
            let k = &mut p.keyboard;
            for id in ["davinci", "premiere", "blender"] {
                if ui.radio_button(format!("{id}##kbd_pref"), k.preset == id) {
                    id.clone_into(&mut k.preset);
                }
                ui.same_line();
            }
            ui.new_line();
        }
    }
}

/// Draw one Project Settings category.
pub fn draw_project_category(ui: &Ui, s: &mut ProjectSettings, category: usize) {
    use umbra_core::project::{
        ColorScience, MismatchedResolution, OutputSpace, RenderCacheMode, ResizeFilter,
    };
    match category {
        0 => {
            u32_field(ui, "Timeline width", &mut s.timeline_width);
            u32_field(ui, "Timeline height", &mut s.timeline_height);
            i64_field(ui, "Pixel aspect numerator", &mut s.pixel_aspect.num);
            i64_field(ui, "Pixel aspect denominator", &mut s.pixel_aspect.den);
            i64_field(ui, "Frame rate numerator", &mut s.frame_rate.num);
            i64_field(ui, "Frame rate denominator", &mut s.frame_rate.den);
            u32_field(ui, "Audio sample rate (Hz)", &mut s.audio_sample_rate);
        }
        1 => {
            let m = &mut s.image_scaling;
            choice(
                ui,
                "Mismatched resolution",
                &mut m.mismatched_resolution,
                &[
                    ("Fit", MismatchedResolution::ScaleEntireImageToFit),
                    ("Fill and crop", MismatchedResolution::ScaleFullFrameWithCrop),
                    ("Centre crop", MismatchedResolution::CenterCropNoResize),
                    ("Stretch", MismatchedResolution::StretchToCorners),
                ],
            );
            choice(
                ui,
                "Resize filter",
                &mut m.resize_filter,
                &[
                    ("Sharper", ResizeFilter::Sharper),
                    ("Smoother", ResizeFilter::Smoother),
                    ("Bicubic", ResizeFilter::Bicubic),
                    ("Bilinear", ResizeFilter::Bilinear),
                ],
            );
        }
        2 => {
            choice(
                ui,
                "Colour science",
                &mut s.color_science,
                &[
                    ("Umbra managed", ColorScience::UmbraManaged),
                    ("ACEScct", ColorScience::AcesCct),
                    ("Unmanaged", ColorScience::Unmanaged),
                ],
            );
            ui.text("Output colour space");
            for (name, space) in [
                ("Rec.709 Gamma 2.4", OutputSpace::Rec709Gamma24),
                ("Rec.709 Gamma 2.2", OutputSpace::Rec709Gamma22),
                ("sRGB", OutputSpace::Srgb),
                ("P3-D65 PQ 1000", OutputSpace::P3D65Pq1000),
                ("Rec.2100 PQ 1000", OutputSpace::Rec2100Pq1000),
                ("Rec.2100 HLG", OutputSpace::Rec2100Hlg),
            ] {
                ui.same_line();
                if ui.radio_button(format!("{name}##out_space"), s.output_space == space) {
                    s.output_space = space;
                }
            }
            ui.input_text("OCIO config", &mut s.ocio_config).build();
        }
        3 => {
            let g = &mut s.general;
            ui.input_text("Timeline start timecode", &mut g.timeline_start_timecode).build();
            ui.checkbox("Use timecode embedded in the source clip", &mut g.use_embedded_timecode);
            ui.checkbox("Assist using reel names", &mut g.assist_reel_names);
        }
        _ => {
            let c = &mut s.capture_playback;
            choice(
                ui,
                "Render cache",
                &mut c.render_cache,
                &[
                    ("None", RenderCacheMode::None),
                    ("Smart", RenderCacheMode::Smart),
                    ("User", RenderCacheMode::User),
                ],
            );
            ui.checkbox("Show all frames during playback", &mut c.show_all_frames);
            ui.input_text("Proxy preset", &mut s.proxy_preset).build();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!(
                "umbra-prefs-{tag}-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ))
            .join("preferences.toml")
    }

    /// A value where every field differs from the default.
    fn every_field_changed() -> Preferences {
        Preferences {
            system: SystemPrefs {
                memory_and_gpu: MemoryAndGpu {
                    ram_limit_gib: 24,
                    gpu_processing_mode: GpuProcessingMode::Vulkan,
                    gpu_selection: "nvidia".into(),
                },
                media_storage: MediaStorage {
                    cache_locations: vec!["D:/UmbraCache".into(), "E:/Scratch".into()],
                    show_mounted_volumes: true,
                },
                decode_options: DecodeOptions {
                    hardware_decode_h264_hevc: false,
                    hardware_decode_av1: false,
                    gpu_prores_dnx: false,
                },
                audio_io: AudioIo {
                    output_device: "Speakers (Realtek)".into(),
                    buffer_frames: 512,
                },
            },
            user: UserPrefs {
                ui_settings: UiSettings {
                    language: "ja".into(),
                    reload_last_project: true,
                    theme: "umbra-light".into(),
                    show_focus_indicators: false,
                },
                project_save_load: ProjectSaveLoad {
                    autosave: false,
                    autosave_interval_min: 5,
                    autosave_copies: 20,
                },
                playback: PlaybackPrefs {
                    performance_mode: PerformanceMode::Off,
                    hide_ui_overlays: true,
                    show_all_video_frames: true,
                    minimize_interface_updates: true,
                },
                keyboard: KeyboardPrefs { preset: "blender".into() },
            },
        }
    }

    /// M3-00b Accept (preferences half): every listed field round-trips and Cancel leaves the
    /// file byte-identical.
    #[test]
    fn every_field_round_trips_and_cancel_is_byte_identical()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = temp_file("roundtrip");
        let changed = every_field_changed();
        assert_ne!(toml::to_string(&changed)?, toml::to_string(&Preferences::default())?);

        let mut dialog = PreferencesDialog::new(Preferences::load(&path)?);
        assert_eq!(dialog.committed(), &Preferences::default());
        dialog.save_to(&path)?;
        let before = std::fs::read(&path)?;

        dialog.draft = changed.clone();
        assert!(dialog.is_dirty());
        dialog.cancel();
        assert!(!dialog.is_dirty());
        assert_eq!(std::fs::read(&path)?, before, "Cancel leaves the file byte-identical");

        dialog.draft = changed.clone();
        dialog.save_to(&path)?;
        assert_eq!(Preferences::load(&path)?, changed, "every field round-trips");
        assert_eq!(dialog.committed(), &changed);

        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        Ok(())
    }

    #[test]
    fn invalid_drafts_are_refused_without_writing() -> Result<(), Box<dyn std::error::Error>> {
        let path = temp_file("invalid");
        let mut dialog = PreferencesDialog::new(Preferences::default());
        dialog.draft.user.project_save_load.autosave_interval_min = 0;
        assert!(dialog.save_to(&path).is_err());
        assert!(!path.exists());
        dialog.draft.user.project_save_load.autosave_interval_min = 2;
        dialog.draft.user.keyboard.preset = "vim".into();
        assert!(dialog.save_to(&path).is_err());
        assert!(!path.exists());
        assert_eq!(dialog.committed(), &Preferences::default(), "a refused save commits nothing");
        Ok(())
    }

    #[test]
    fn partial_and_unknown_keys_load_with_defaults() -> Result<(), Box<dyn std::error::Error>> {
        let path = temp_file("partial");
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, "[user.ui_settings]\nreload_last_project = true\nfuture_key = 3\n")?;
        let p = Preferences::load(&path)?;
        assert!(p.user.ui_settings.reload_last_project);
        assert_eq!(p.user.ui_settings.language, "en");
        assert_eq!(p.system, SystemPrefs::default());
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        Ok(())
    }
}
