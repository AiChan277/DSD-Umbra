//! Bottom page switcher (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §1.2). Page shortcuts reuse
//! Resolve's Shift+number slots so muscle memory transfers (Cut's Shift+3 stays free).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Page {
    Media,
    Photo,
    Cut,
    Edit,
    Composite,
    Stage,
    Color,
    Audio,
    Deliver,
}

impl Page {
    pub const ALL: [Self; 9] = [
        Self::Media,
        Self::Photo,
        Self::Cut,
        Self::Edit,
        Self::Composite,
        Self::Stage,
        Self::Color,
        Self::Audio,
        Self::Deliver,
    ];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Photo => "Photo",
            Self::Cut => "Cut",
            Self::Edit => "Edit",
            Self::Composite => "Composite",
            Self::Stage => "Stage",
            Self::Color => "Color",
            Self::Audio => "Audio",
            Self::Deliver => "Deliver",
        }
    }

    /// Stable lowercase identifier for window keys and layout routing.
    #[must_use]
    pub const fn stable_id(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Photo => "photo",
            Self::Cut => "cut",
            Self::Edit => "edit",
            Self::Composite => "composite",
            Self::Stage => "stage",
            Self::Color => "color",
            Self::Audio => "audio",
            Self::Deliver => "deliver",
        }
    }

    /// Stable ImGui dockspace root ID reserved for this page.
    #[must_use]
    pub const fn dockspace_root_id(self) -> u32 {
        match self {
            Self::Media => 0x554D_3001,
            Self::Edit => 0x554D_3002,
            Self::Stage => 0x554D_3003,
            Self::Color => 0x554D_3004,
            Self::Audio => 0x554D_3005,
            Self::Deliver => 0x554D_3006,
            Self::Cut => 0x554D_3007,
            Self::Photo => 0x554D_3008,
            Self::Composite => 0x554D_3009,
        }
    }

    /// Icon file in `docs/design/icons/pages/` (converted to the icon font at build time).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Media => "page-media.svg",
            Self::Photo => "page-photo.svg",
            Self::Cut => "page-cut.svg",
            Self::Edit => "page-edit.svg",
            Self::Composite => "page-composite.svg",
            Self::Stage => "page-stage.svg",
            Self::Color => "page-color.svg",
            Self::Audio => "page-audio.svg",
            Self::Deliver => "page-deliver.svg",
        }
    }

    /// Default command id that switches to this page.
    #[must_use]
    pub const fn command(self) -> &'static str {
        match self {
            Self::Media => "page.media",
            Self::Photo => "page.photo",
            Self::Cut => "page.cut",
            Self::Edit => "page.edit",
            Self::Composite => "page.composite",
            Self::Stage => "page.stage",
            Self::Color => "page.color",
            Self::Audio => "page.audio",
            Self::Deliver => "page.deliver",
        }
    }

    /// Panels that the default workspace of this page docks (all are tear-off capable).
    #[must_use]
    pub const fn default_panels(self) -> &'static [Panel] {
        use Panel::*;
        match self {
            Self::Media => &[MediaStorage, MediaPool, SourceViewer, Metadata, AudioMeters],
            Self::Photo => &[PhotoViewer, PhotoInspector, PhotoAlbum],
            Self::Cut => &[
                MediaPool,
                SyncBin,
                EffectsLibrary,
                Inspector,
                SourceViewer,
                TimelineViewer,
                CutTimeline,
            ],
            Self::Edit => &[
                MediaPool,
                EffectsLibrary,
                SourceViewer,
                TimelineViewer,
                Inspector,
                Timeline,
                AudioMeters,
            ],
            Self::Composite => &[
                EffectsLibrary,
                CompViewerA,
                CompViewerB,
                CompInspector,
                CompNodeEditor,
                GraphEditor,
                Keyframes,
            ],
            Self::Stage => &[
                StageOutliner,
                StageCamera,
                StageTop,
                StageSide,
                Inspector,
                StageTimeline,
                GraphEditor,
                EffectsLibrary,
            ],
            Self::Color => &[
                Gallery,
                ColorViewer,
                NodeGraph,
                LutBrowser,
                ColorPalettes,
                Scopes,
                ClipStrip,
                Keyframes,
            ],
            Self::Audio => &[AudioTimeline, Mixer, AudioMeters, LoudnessMeter, Inspector],
            Self::Deliver => &[RenderSettings, TimelineViewer, RenderQueue, Timeline],
        }
    }
}

/// Every dockable panel. Each one can be torn off into its own OS window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Panel {
    MediaStorage,
    MediaPool,
    Metadata,
    SourceViewer,
    TimelineViewer,
    Timeline,
    Inspector,
    EffectsLibrary,
    StageOutliner,
    StageCamera,
    StageTop,
    StageSide,
    StageTimeline,
    GraphEditor,
    Gallery,
    ColorViewer,
    NodeGraph,
    LutBrowser,
    ColorPalettes,
    Scopes,
    ClipStrip,
    Keyframes,
    AudioTimeline,
    Mixer,
    AudioMeters,
    LoudnessMeter,
    RenderSettings,
    RenderQueue,
    ScriptConsole,
    /// Cut page dual timeline: whole-programme overview over a detail view (M3-16).
    CutTimeline,
    /// Cut page multicam angles synced by timecode (M3-16).
    SyncBin,
    /// Photo page viewer of the selected still with its toolbar (M3-17).
    PhotoViewer,
    /// Photo page Inspector: Raw, Photo, Effects and File tabs (M3-17).
    PhotoInspector,
    /// Photo page album strip with its filter column (M3-17).
    PhotoAlbum,
    /// Composite page left viewer (M6-10).
    CompViewerA,
    /// Composite page right viewer (M6-10).
    CompViewerB,
    /// Composite page node graph editor (M6-10).
    CompNodeEditor,
    /// Composite page Inspector with Tools and Modifiers tabs (M6-10).
    CompInspector,
}

impl Panel {
    /// All 38 dockable panels in deterministic order.
    pub const ALL: [Self; 38] = [
        Self::MediaStorage,
        Self::MediaPool,
        Self::Metadata,
        Self::SourceViewer,
        Self::TimelineViewer,
        Self::Timeline,
        Self::Inspector,
        Self::EffectsLibrary,
        Self::StageOutliner,
        Self::StageCamera,
        Self::StageTop,
        Self::StageSide,
        Self::StageTimeline,
        Self::GraphEditor,
        Self::Gallery,
        Self::ColorViewer,
        Self::NodeGraph,
        Self::LutBrowser,
        Self::ColorPalettes,
        Self::Scopes,
        Self::ClipStrip,
        Self::Keyframes,
        Self::AudioTimeline,
        Self::Mixer,
        Self::AudioMeters,
        Self::LoudnessMeter,
        Self::RenderSettings,
        Self::RenderQueue,
        Self::ScriptConsole,
        Self::CutTimeline,
        Self::SyncBin,
        Self::PhotoViewer,
        Self::PhotoInspector,
        Self::PhotoAlbum,
        Self::CompViewerA,
        Self::CompViewerB,
        Self::CompNodeEditor,
        Self::CompInspector,
    ];

    /// Stable lowercase snake_case identifier matching `assets/i18n/en.toml` `[panels]`.
    #[must_use]
    pub const fn stable_id(self) -> &'static str {
        match self {
            Self::MediaStorage => "media_storage",
            Self::MediaPool => "media_pool",
            Self::Metadata => "metadata",
            Self::SourceViewer => "source_viewer",
            Self::TimelineViewer => "timeline_viewer",
            Self::Timeline => "timeline",
            Self::Inspector => "inspector",
            Self::EffectsLibrary => "effects_library",
            Self::StageOutliner => "stage_outliner",
            Self::StageCamera => "stage_camera",
            Self::StageTop => "stage_top",
            Self::StageSide => "stage_side",
            Self::StageTimeline => "stage_timeline",
            Self::GraphEditor => "graph_editor",
            Self::Gallery => "gallery",
            Self::ColorViewer => "color_viewer",
            Self::NodeGraph => "node_graph",
            Self::LutBrowser => "lut_browser",
            Self::ColorPalettes => "color_palettes",
            Self::Scopes => "scopes",
            Self::ClipStrip => "clip_strip",
            Self::Keyframes => "keyframes",
            Self::AudioTimeline => "audio_timeline",
            Self::Mixer => "mixer",
            Self::AudioMeters => "audio_meters",
            Self::LoudnessMeter => "loudness_meter",
            Self::RenderSettings => "render_settings",
            Self::RenderQueue => "render_queue",
            Self::ScriptConsole => "script_console",
            Self::CutTimeline => "cut_timeline",
            Self::SyncBin => "sync_bin",
            Self::PhotoViewer => "photo_viewer",
            Self::PhotoInspector => "photo_inspector",
            Self::PhotoAlbum => "photo_album",
            Self::CompViewerA => "comp_viewer_a",
            Self::CompViewerB => "comp_viewer_b",
            Self::CompNodeEditor => "comp_node_editor",
            Self::CompInspector => "comp_inspector",
        }
    }

    /// Default English panel title.
    #[must_use]
    pub const fn default_title(self) -> &'static str {
        match self {
            Self::MediaStorage => "Media Storage",
            Self::MediaPool => "Media Pool",
            Self::Metadata => "Metadata",
            Self::SourceViewer => "Source Viewer",
            Self::TimelineViewer => "Timeline Viewer",
            Self::Timeline => "Timeline",
            Self::Inspector => "Inspector",
            Self::EffectsLibrary => "Effects",
            Self::StageOutliner => "Outliner",
            Self::StageCamera => "Stage Camera",
            Self::StageTop => "Stage Top",
            Self::StageSide => "Stage Side",
            Self::StageTimeline => "Stage Timeline",
            Self::GraphEditor => "Graph Editor",
            Self::Gallery => "Gallery",
            Self::ColorViewer => "Viewer",
            Self::NodeGraph => "Nodes",
            Self::LutBrowser => "LUTs",
            Self::ColorPalettes => "Color Palettes",
            Self::Scopes => "Scopes",
            Self::ClipStrip => "Clips",
            Self::Keyframes => "Keyframes",
            Self::AudioTimeline => "Audio Timeline",
            Self::Mixer => "Mixer",
            Self::AudioMeters => "Meters",
            Self::LoudnessMeter => "Loudness",
            Self::RenderSettings => "Render Settings",
            Self::RenderQueue => "Render Queue",
            Self::ScriptConsole => "Console",
            Self::CutTimeline => "Cut Timeline",
            Self::SyncBin => "Sync Bin",
            Self::PhotoViewer => "Photo Viewer",
            Self::PhotoInspector => "Photo Inspector",
            Self::PhotoAlbum => "Album",
            Self::CompViewerA => "Viewer A",
            Self::CompViewerB => "Viewer B",
            Self::CompNodeEditor => "Nodes",
            Self::CompInspector => "Inspector",
        }
    }

    /// Icon id inside `umbra_ui::icons` (from `docs/design/icons/**/*.svg`).
    #[must_use]
    pub const fn icon_id(self) -> &'static str {
        match self {
            Self::MediaStorage | Self::MediaPool | Self::ClipStrip => "pages/page-media",
            Self::Metadata | Self::Inspector => "tools/selection",
            Self::SourceViewer | Self::TimelineViewer | Self::ColorViewer => "tools/play",
            Self::Timeline | Self::StageTimeline | Self::AudioTimeline => "pages/page-edit",
            Self::EffectsLibrary | Self::LutBrowser => "tools/lamp",
            Self::StageOutliner
            | Self::StageCamera
            | Self::StageTop
            | Self::StageSide
            | Self::GraphEditor => "tools/camera",
            Self::Gallery => "tools/gallery",
            Self::NodeGraph => "tools/node-serial",
            Self::ColorPalettes => "pages/page-color",
            Self::Scopes => "tools/scopes",
            Self::Keyframes => "tools/keyframe",
            Self::Mixer | Self::AudioMeters | Self::LoudnessMeter => "tools/mixer",
            Self::RenderSettings | Self::RenderQueue => "tools/render",
            Self::ScriptConsole => "tools/marker",
            Self::CutTimeline => "pages/page-cut",
            Self::SyncBin => "tools/sync-bin",
            Self::PhotoViewer | Self::PhotoAlbum => "pages/page-photo",
            Self::PhotoInspector | Self::CompInspector => "tools/selection",
            Self::CompViewerA | Self::CompViewerB => "tools/play",
            Self::CompNodeEditor => "pages/page-composite",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_have_unique_commands() {
        let mut cmds: Vec<_> = Page::ALL.iter().map(|p| p.command()).collect();
        cmds.sort_unstable();
        cmds.dedup();
        assert_eq!(cmds.len(), Page::ALL.len());
        assert!(Page::ALL.iter().all(|p| !p.default_panels().is_empty()));
    }
}
