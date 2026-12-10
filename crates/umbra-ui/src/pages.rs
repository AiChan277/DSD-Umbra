//! Bottom page switcher (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §1.2). Page shortcuts reuse
//! Resolve's Shift+number slots so muscle memory transfers (Cut's Shift+3 stays free).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Page {
    Media,
    Edit,
    Stage,
    Color,
    Audio,
    Deliver,
}

impl Page {
    pub const ALL: [Self; 6] =
        [Self::Media, Self::Edit, Self::Stage, Self::Color, Self::Audio, Self::Deliver];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Media => "Media",
            Self::Edit => "Edit",
            Self::Stage => "Stage",
            Self::Color => "Color",
            Self::Audio => "Audio",
            Self::Deliver => "Deliver",
        }
    }

    /// Icon file in `docs/design/icons/pages/` (converted to the icon font at build time).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Media => "page-media.svg",
            Self::Edit => "page-edit.svg",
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
            Self::Edit => "page.edit",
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
            Self::Edit => &[
                MediaPool,
                EffectsLibrary,
                SourceViewer,
                TimelineViewer,
                Inspector,
                Timeline,
                AudioMeters,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_pages_with_unique_commands() {
        let mut cmds: Vec<_> = Page::ALL.iter().map(|p| p.command()).collect();
        cmds.sort_unstable();
        cmds.dedup();
        assert_eq!(cmds.len(), 6);
        assert!(Page::ALL.iter().all(|p| !p.default_panels().is_empty()));
    }
}
