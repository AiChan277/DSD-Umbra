//! Cut page (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 4.9, M3-16): edit buttons, insert mode,
//! Source Tape, Sync Bin and the dual timeline. Every edit goes through `umbra_core::edit`.

use dear_imgui_rs::Ui;
use umbra_core::ids::MediaId;
use umbra_core::project::{MediaItem, MediaKind, Project};
use umbra_core::timeline::{ClipSource, Timeline};

use crate::pages::Panel;
use crate::panel_content::PanelContentState;
use crate::theme::{ScaledMetrics, Theme};
use crate::timeline_view::{TimelineEvents, TimelineView};

/// Edit buttons under the Media Pool, left to right (RM21 p.696).
pub const EDIT_BUTTONS: [&str; 6] = [
    "cut.smart_insert",
    "cut.append",
    "cut.ripple_overwrite",
    "cut.close_up",
    "cut.place_on_top",
    "cut.source_overwrite",
];

/// Which parts of the source clip the Cut page edits (insert mode menu).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InsertMode {
    #[default]
    VideoAudio,
    Video,
    Audio,
}

impl InsertMode {
    /// Destination tracks once this mode filters the patching.
    #[must_use]
    pub fn patch(
        self,
        video: Option<usize>,
        audio: Option<usize>,
    ) -> (Option<usize>, Option<usize>) {
        match self {
            Self::VideoAudio => (video, audio),
            Self::Video => (video, None),
            Self::Audio => (None, audio),
        }
    }
}

/// Cut page view state (not saved with the project).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CutState {
    pub insert_mode: InsertMode,
    /// The source viewer plays the stringout of the current bin.
    pub source_tape: bool,
    /// Source Tape position in frames from the start of the stringout.
    pub tape_position: i64,
    /// The tape slider moved this frame; the shell loads the clip under it.
    pub tape_moved: bool,
    /// Full-screen multiview of the Sync Bin angles.
    pub multiview: bool,
    /// Upper timeline: the whole programme.
    pub overview: TimelineView,
}

/// Source Tape: the clips of the bin back to back as `(clip, tape start, frames)`.
#[must_use]
pub fn source_tape(clips: &[&MediaItem]) -> Vec<(MediaId, i64, i64)> {
    let mut at = 0;
    clips
        .iter()
        .filter(|m| m.kind != MediaKind::Audio || m.metadata.duration_frames > 0)
        .map(|m| {
            let n = m.metadata.duration_frames.max(1);
            let span = (m.id, at, n);
            at += n;
            span
        })
        .collect()
}

/// The clip and its frame under tape position `pos` (clamped to the tape).
#[must_use]
pub fn tape_locate(tape: &[(MediaId, i64, i64)], pos: i64) -> Option<(MediaId, i64)> {
    let last = tape.last()?;
    let pos = pos.clamp(0, last.1 + last.2 - 1);
    tape.iter().find(|(_, s, n)| pos < s + n).map(|&(id, s, _)| (id, pos - s))
}

/// Sync Bin angles (RM21 p.700, up to nine): pool clips whose timecode covers the timecode of the
/// topmost media clip under the playhead, with the frame that matches it.
#[must_use]
pub fn sync_angles(project: &Project, tl: &Timeline, playhead: i64) -> Vec<(MediaId, i64)> {
    let pool = &project.media_pool;
    let tc = tl.video_tracks.iter().rev().chain(&tl.audio_tracks).find_map(|t| {
        let c = t.clips.iter().find(|c| c.range.contains(playhead))?;
        let ClipSource::Media(id) = c.source else { return None };
        let m = pool.item(id)?;
        Some(m.metadata.start_timecode_frame + c.source_in + playhead - c.range.start)
    });
    let Some(tc) = tc else { return Vec::new() };
    pool.items
        .iter()
        .filter(|m| m.kind == MediaKind::Video)
        .filter_map(|m| {
            let f = tc - m.metadata.start_timecode_frame;
            (0..m.metadata.duration_frames).contains(&f).then_some((m.id, f))
        })
        .take(9)
        .collect()
}

/// Columns of the angle grid for `n` angles: 1, 2x2 or 3x3.
#[must_use]
pub const fn grid_columns(n: usize) -> usize {
    match n {
        0 | 1 => 1,
        2..=4 => 2,
        _ => 3,
    }
}

/// Toolbar row of the Cut Timeline: insert mode, edit buttons, Source Tape and multiview.
fn draw_toolbar(ui: &Ui, state: &mut PanelContentState, tape_len: i64) {
    let modes = [InsertMode::VideoAudio, InsertMode::Video, InsertMode::Audio];
    let names = ["Video and Audio", "Video Only", "Audio Only"];
    let mut i = modes.iter().position(|m| *m == state.cut.insert_mode).unwrap_or(0);
    ui.set_next_item_width(150.0);
    if ui.combo_simple_string("##insert_mode", &mut i, &names) {
        state.pending_command =
            Some(["cut.insert_video_audio", "cut.insert_video", "cut.insert_audio"][i].to_owned());
    }
    for id in EDIT_BUTTONS.iter().chain(&["cut.source_tape", "cut.multiview"]) {
        let title = crate::commands::command_spec(id).map_or(*id, |s| s.title);
        ui.same_line();
        if ui.small_button(title) {
            state.pending_command = Some((*id).to_owned());
        }
    }
    if state.cut.source_tape && tape_len > 0 {
        ui.same_line();
        ui.set_next_item_width(220.0);
        let mut pos = state.cut.tape_position;
        if ui.slider("Tape##source_tape", &mut pos, 0, tape_len - 1) {
            state.cut.tape_position = pos;
            state.cut.tape_moved = true;
        }
    }
}

/// Dual timeline (RM21 chapter 35): the upper strip fits the whole programme, the lower one
/// keeps the playhead in the middle. Events of both go through the Edit page handlers.
pub fn draw_cut_timeline(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut PanelContentState,
    tl: &Timeline,
    tape_len: i64,
) -> TimelineEvents {
    draw_toolbar(ui, state, tape_len);
    let avail = ui.content_region_avail();
    let upper_h = (avail[1] * 0.3).max(60.0);
    let mut events = TimelineEvents::default();
    let playhead = state.record.position;
    let ov = &mut state.cut.overview;
    ov.zoom("timeline.zoom_fit", tl.duration().max(1));
    ov.px_per_frame = (avail[0] - 120.0 * metrics.dpi_scale).max(1.0) / tl.duration().max(1) as f32;
    ov.playhead = playhead;
    ui.child_window("##cut_overview").size([0.0, upper_h]).build(|| {
        events = crate::timeline_view::draw_timeline(ui, theme, metrics, ov, tl);
    });
    let detail = &mut state.timeline;
    let lane = (avail[0] - 120.0 * metrics.dpi_scale).max(1.0);
    detail.playhead = playhead;
    detail.scroll = (playhead as f64 - f64::from(lane / detail.px_per_frame) * 0.5).max(0.0);
    ui.child_window("##cut_detail").size([0.0, 0.0]).build(|| {
        let ev = crate::timeline_view::draw_timeline(ui, theme, metrics, detail, tl);
        if ev.seek.is_some() || ev.trim.is_some() || ev.blade.is_some() || ev.clicked.is_some() {
            events = ev;
        }
    });
    events
}

/// Sync Bin panel: the synced angles as a grid; a click loads the angle at the synced frame into
/// the source viewer, ready for Source Overwrite.
pub fn draw_sync_bin(ui: &Ui, theme: &Theme, state: &mut PanelContentState, project: &Project) {
    let Ok(tl) = umbra_core::edit::active_timeline(project) else {
        ui.text_disabled("No timeline open");
        return;
    };
    let angles = sync_angles(project, tl, state.record.position);
    if angles.is_empty() {
        ui.text_colored(
            theme.colors.text_dim.to_rgba_f32(),
            "No clip in the pool shares timecode with the playhead",
        );
        return;
    }
    let cols = grid_columns(angles.len());
    let w = ui.content_region_avail()[0] / cols as f32 - 6.0;
    for (i, (id, frame)) in angles.iter().enumerate() {
        if i % cols != 0 {
            ui.same_line();
        }
        let name = project.media_pool.item(*id).map_or("?", |m| m.name.as_str());
        if ui.button_with_size(format!("{} {name}\n{frame}##angle{i}", i + 1), [w.max(40.0), 56.0])
        {
            state.pool_selected = vec![*id];
            state.sync_source_clip(Some(&project.media_pool));
            state.source.seek(*frame);
        }
    }
}

/// Transitions, Titles and Effects libraries (Cut and Edit pages): a click runs the command that
/// adds the item at the playhead. Filter effects render from M6-09 and are listed as such.
pub fn draw_effects_library(ui: &Ui, theme: &Theme, pending: &mut Option<String>) {
    let groups: [(&str, &[(&str, &str)]); 3] = [
        ("Transitions", &[("Cross Dissolve", "edit.add_transition")]),
        ("Titles", &[("Text", "edit.add_title")]),
        ("Generators", &[("Solid Color", "edit.add_solid")]),
    ];
    for (head, items) in groups {
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), head);
        for (name, cmd) in items {
            if ui.selectable(format!("  {name}##lib_{cmd}")) {
                *pending = Some((*cmd).to_owned());
            }
        }
    }
    ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Effects");
    ui.text_disabled("  Filter effects render from M6-09");
}

/// Panels of the Cut page that draw their own content.
#[must_use]
pub const fn draws_content(panel: Panel) -> bool {
    matches!(panel, Panel::CutTimeline | Panel::SyncBin | Panel::EffectsLibrary)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use umbra_core::project::{MediaMetadata, MediaPool};

    pub(crate) fn item(pool: &mut MediaPool, name: &str, frames: i64, tc: i64) -> MediaId {
        let m = MediaItem {
            id: MediaId::new(),
            kind: MediaKind::Video,
            path: format!("{name}.mov"),
            name: name.to_owned(),
            metadata: MediaMetadata {
                duration_frames: frames,
                start_timecode_frame: tc,
                ..MediaMetadata::default()
            },
            proxy_path: None,
            waveform_cache: None,
            fingerprint: None,
            bin: umbra_core::media::MASTER_BIN,
            color: None,
        };
        let id = m.id;
        pool.items.push(m);
        id
    }

    #[test]
    fn source_tape_strings_clips_and_locates_frames() {
        let mut pool = MediaPool::default();
        let a = item(&mut pool, "a", 10, 0);
        let b = item(&mut pool, "b", 5, 0);
        let clips: Vec<&MediaItem> = pool.items.iter().collect();
        let tape = source_tape(&clips);
        assert_eq!(tape, vec![(a, 0, 10), (b, 10, 5)]);
        assert_eq!(tape_locate(&tape, 12), Some((b, 2)));
        assert_eq!(tape_locate(&tape, 99), Some((b, 4)));
        assert_eq!(grid_columns(5), 3);
    }
}
