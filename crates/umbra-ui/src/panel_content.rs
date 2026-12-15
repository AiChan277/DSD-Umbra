//! Panel content: per-panel toolbars, Media Storage and Media Pool views and empty states
//! (`UI_TOKENS.md` 8, survey section 6, task M3-00d).
//!
//! Resolve never shows placeholder text: an empty panel says what belongs there and how to fill
//! it. Toolbar buttons are catalog commands, so a button whose feature is not implemented is drawn
//! disabled with its owning task in the tooltip (`EMAD 12.4`).

use crate::commands::{CommandAvailability, command_spec};
use crate::pages::Panel;
use crate::theme::{ScaledMetrics, Theme};
use dear_imgui_rs::{ItemHoveredFlags, StyleColor, Ui};
use std::path::{Path, PathBuf};
use umbra_core::project::{MediaKind, MediaPool};

/// Thumbnail grid or list with columns (Media Storage and Media Pool).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowseView {
    #[default]
    Thumbnails,
    List,
}

/// Run-time state of the content panels (not saved with the workspace).
#[derive(Debug, Clone, Default)]
pub struct PanelContentState {
    pub storage_view: BrowseView,
    pub storage_selected: Option<PathBuf>,
    pub storage_search: String,
    pub pool_view: BrowseView,
    pub pool_search: String,
    /// Selected manual bin id as a string, `None` = Master.
    pub pool_bin: Option<String>,
    /// Command clicked in a panel toolbar this frame; the shell dispatches it.
    pub pending_command: Option<String>,
    volumes: Option<Vec<PathBuf>>,
}

/// Empty-state headline and hint of a panel, `None` for panels that always draw content.
#[must_use]
pub fn empty_state(panel: Panel) -> Option<(&'static str, &'static str)> {
    Some(match panel {
        Panel::MediaPool => {
            ("No clips in media pool", "Add clips from Media Storage to get started")
        }
        Panel::Metadata | Panel::Inspector => {
            ("Nothing to inspect", "Select a clip to see its properties")
        }
        Panel::Timeline => ("No timeline open", "Create a timeline with File > New Timeline"),
        Panel::AudioMeters | Panel::LoudnessMeter => ("No audio", "Meters move during playback"),
        Panel::EffectsLibrary => {
            ("Effects library", "Transitions arrive with M3-08, titles with M3-12")
        }
        Panel::StageOutliner => ("No Stage scene", "Stage scenes arrive with M6-01"),
        Panel::StageCamera | Panel::StageTop | Panel::StageSide => {
            ("No Stage scene", "Stage views arrive with M6-01")
        }
        Panel::StageTimeline | Panel::GraphEditor | Panel::Keyframes => {
            ("No keyframes", "Select an animated property to edit its curve")
        }
        Panel::Gallery => ("No stills", "Grab a still on the Color page to add it here"),
        Panel::NodeGraph => ("No clip selected", "Node graphs arrive with M4-03"),
        Panel::LutBrowser => ("No LUTs", "LUT browsing arrives with M4-08"),
        Panel::ColorPalettes => ("No clip selected", "Primaries arrive with M4-04"),
        Panel::Scopes => ("No signal", "GPU scopes arrive with M4-11"),
        Panel::ClipStrip => ("No timeline open", "Clips of the current timeline appear here"),
        Panel::AudioTimeline => {
            ("No timeline open", "Audio tracks of the current timeline appear here")
        }
        Panel::Mixer => ("No audio tracks", "The mixer arrives with M7-11"),
        Panel::RenderQueue => ("No jobs in the render queue", "Add a job from Render Settings"),
        Panel::ScriptConsole => ("Script console", "Scripting arrives with M7-17"),
        Panel::MediaStorage
        | Panel::SourceViewer
        | Panel::TimelineViewer
        | Panel::ColorViewer
        | Panel::RenderSettings => return None,
    })
}

/// Toolbar commands of a panel, left to right (Resolve panel toolbars, survey section 3).
#[must_use]
pub fn toolbar_commands(panel: Panel) -> &'static [&'static str] {
    match panel {
        Panel::MediaStorage => &["app.import_media"],
        Panel::MediaPool => &["media.new_bin", "app.import_media", "timeline.new_timeline"],
        Panel::Timeline => &[
            "edit.select_mode",
            "edit.trim_mode",
            "edit.dynamic_trim",
            "edit.blade_mode",
            "edit.insert",
            "edit.overwrite",
            "edit.replace",
            "edit.snapping_toggle",
            "edit.link_toggle",
            "mark.add_marker",
        ],
        Panel::RenderQueue => &["deliver.render_all"],
        _ => &[],
    }
}

/// Media file extensions listed in Media Storage (`EMAD 7.1` containers and image formats).
const MEDIA_EXTENSIONS: &[&str] = &[
    "mov", "mp4", "m4v", "mkv", "mxf", "avi", "webm", "png", "exr", "dpx", "tif", "tiff", "jpg",
    "jpeg", "wav", "aif", "aiff", "flac", "mp3", "m4a", "glb", "gltf", "fbx", "vrm",
];

/// Whether `path` has a media extension Media Storage lists.
#[must_use]
pub fn is_media_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(e)))
}

/// Mounted volumes: drive roots `A:\` to `Z:\` that exist on Windows, `/` elsewhere.
#[must_use]
pub fn mounted_volumes() -> Vec<PathBuf> {
    if cfg!(windows) {
        (b'A'..=b'Z')
            .map(|c| PathBuf::from(format!("{}:\\", c as char)))
            .filter(|p| p.exists())
            .collect()
    } else {
        vec![PathBuf::from("/")]
    }
}

/// Sub-folders and media files of `dir`, folders first, each sorted case-insensitively.
#[must_use]
pub fn list_folder(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut folders = Vec::new();
    let mut files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.') || n.starts_with('$'));
            if hidden {
                continue;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => folders.push(path),
                Ok(t) if t.is_file() && is_media_file(&path) => files.push(path),
                _ => {}
            }
        }
    }
    let key = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    folders.sort_by_key(key);
    files.sort_by_key(key);
    (folders, files)
}

fn display_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Draw the toolbar row of `panel`; a click goes to `state.pending_command`.
pub fn draw_toolbar(ui: &Ui, panel: Panel, theme: &Theme, state: &mut PanelContentState) {
    let cmds = toolbar_commands(panel);
    for (i, id) in cmds.iter().enumerate() {
        let Some(spec) = command_spec(id) else {
            continue;
        };
        if i > 0 {
            ui.same_line();
        }
        let enabled = spec.availability.is_active();
        let _disabled = (!enabled).then(|| ui.begin_disabled());
        let _c = ui.push_style_color(StyleColor::Button, theme.colors.tile.to_rgba_f32());
        if ui.small_button(format!("{}##tb_{id}", spec.title)) {
            state.pending_command = Some(spec.id.to_owned());
        }
        if ui.is_item_hovered_with_flags(ItemHoveredFlags::ALLOW_WHEN_DISABLED) {
            match spec.availability {
                CommandAvailability::DisabledUntil { task, reason } => {
                    ui.tooltip_text(format!("{}: disabled until {task} ({reason})", spec.title));
                }
                CommandAvailability::Active => ui.tooltip_text(spec.title),
            }
        }
    }
}

/// Centred two-line empty state in the remaining panel area.
pub fn draw_empty_state(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    headline: &str,
    hint: &str,
) {
    let avail = ui.content_region_avail();
    let origin = ui.cursor_screen_pos();
    let head_sz = ui.calc_text_size(headline);
    let hint_sz = ui.calc_text_size(hint);
    let line = metrics.font_body_px * 1.6;
    let cy = origin[1] + (avail[1] * 0.5 - line).max(0.0);
    ui.with_window_draw_list(|dl| {
        dl.add_text(
            [origin[0] + ((avail[0] - head_sz[0]) * 0.5).max(0.0), cy],
            crate::panels::hex_color(theme.colors.text_mid),
            headline,
        );
        dl.add_text(
            [origin[0] + ((avail[0] - hint_sz[0]) * 0.5).max(0.0), cy + line],
            crate::panels::hex_color(theme.colors.text_dim),
            hint,
        );
    });
    // Submit an item covering the area so the cursor move before it is legal in Dear ImGui.
    ui.dummy([avail[0].max(1.0), avail[1].max(1.0)]);
}

fn view_toggle(ui: &Ui, id: &str, view: &mut BrowseView) {
    if ui.radio_button(format!("Thumbnails##{id}"), *view == BrowseView::Thumbnails) {
        *view = BrowseView::Thumbnails;
    }
    ui.same_line();
    if ui.radio_button(format!("List##{id}"), *view == BrowseView::List) {
        *view = BrowseView::List;
    }
}

/// Media Storage: volume and folder tree on the left, media files of the selected folder on the
/// right in thumbnail or list view (`EMAD 3.1`).
pub fn draw_media_storage(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut PanelContentState,
) {
    draw_toolbar(ui, Panel::MediaStorage, theme, state);
    ui.same_line();
    view_toggle(ui, "storage", &mut state.storage_view);
    ui.same_line();
    ui.set_next_item_width(160.0 * metrics.dpi_scale);
    ui.input_text("##storage_search", &mut state.storage_search).hint("Search").build();
    let volumes = state.volumes.get_or_insert_with(mounted_volumes).clone();
    let tree_w = (ui.content_region_avail()[0] * 0.4).max(120.0);
    ui.child_window("##storage_tree").size([tree_w, 0.0]).build(|| {
        for v in &volumes {
            draw_folder_node(ui, v, &mut state.storage_selected, 0);
        }
    });
    ui.same_line();
    ui.child_window("##storage_files").size([0.0, 0.0]).build(|| {
        let Some(dir) = state.storage_selected.clone() else {
            draw_empty_state(ui, theme, metrics, "No folder selected", "Choose a volume or folder");
            return;
        };
        let (_, files) = list_folder(&dir);
        let needle = state.storage_search.to_lowercase();
        let files: Vec<_> = files
            .into_iter()
            .filter(|f| needle.is_empty() || display_name(f).to_lowercase().contains(&needle))
            .collect();
        if files.is_empty() {
            draw_empty_state(
                ui,
                theme,
                metrics,
                "No media in this folder",
                "Supported media files appear here",
            );
            return;
        }
        let names: Vec<(String, &'static str)> =
            files.iter().map(|f| (display_name(f), kind_label_for_path(f))).collect();
        draw_items(ui, theme, metrics, state.storage_view, &names, "storage");
    });
}

fn draw_folder_node(ui: &Ui, dir: &Path, selected: &mut Option<PathBuf>, depth: u32) {
    let label = if depth == 0 { dir.display().to_string() } else { display_name(dir) };
    let is_sel = selected.as_deref() == Some(dir);
    let node = ui
        .tree_node_config(format!("{label}##{}", dir.display()))
        .selected(is_sel)
        .open_on_arrow(true)
        .push();
    if ui.is_item_clicked() {
        *selected = Some(dir.to_path_buf());
    }
    if let Some(_n) = node
        && depth < 32
    {
        for sub in list_folder(dir).0 {
            draw_folder_node(ui, &sub, selected, depth + 1);
        }
    }
}

fn kind_label_for_path(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("wav" | "aif" | "aiff" | "flac" | "mp3" | "m4a") => "Audio",
        Some("png" | "exr" | "dpx" | "tif" | "tiff" | "jpg" | "jpeg") => "Image",
        Some("glb" | "gltf" | "fbx" | "vrm") => "3D",
        _ => "Video",
    }
}

const fn kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Video => "Video",
        MediaKind::Image => "Image",
        MediaKind::ImageSequence => "Sequence",
        MediaKind::Audio => "Audio",
        _ => "3D",
    }
}

/// Item grid (tile with kind badge and name) or list (name, kind). Image thumbnails are drawn
/// from the thumbnail cache by M3-01; until then tiles show the media kind.
fn draw_items(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    view: BrowseView,
    items: &[(String, &'static str)],
    id: &str,
) {
    match view {
        BrowseView::Thumbnails => {
            let tile = [112.0 * metrics.dpi_scale, 63.0 * metrics.dpi_scale];
            let avail = ui.content_region_avail()[0];
            let gap = 8.0 * metrics.dpi_scale;
            let per_row = ((avail + gap) / (tile[0] + gap)).floor().max(1.0) as usize;
            for (i, (name, kind)) in items.iter().enumerate() {
                if i % per_row != 0 {
                    ui.same_line_with_spacing(0.0, gap);
                }
                ui.group(|| {
                    let p0 = ui.cursor_screen_pos();
                    ui.with_window_draw_list(|dl| {
                        dl.add_rect(
                            p0,
                            [p0[0] + tile[0], p0[1] + tile[1]],
                            crate::panels::hex_color(theme.colors.tile),
                        )
                        .filled(true)
                        .rounding(metrics.rounding_px)
                        .build();
                        dl.add_text(
                            [p0[0] + 6.0, p0[1] + 4.0],
                            crate::panels::hex_color(theme.colors.text_dim),
                            kind,
                        );
                    });
                    ui.dummy(tile);
                    let short: String = name.chars().take(18).collect();
                    ui.text(short);
                });
            }
        }
        BrowseView::List => {
            if let Some(_t) = ui.begin_table(format!("##{id}_list"), 2) {
                ui.table_setup_column("Clip Name", dear_imgui_rs::TableColumnFlags::NONE, None);
                ui.table_setup_column("Type", dear_imgui_rs::TableColumnFlags::NONE, None);
                ui.table_headers_row();
                for (name, kind) in items {
                    ui.table_next_row();
                    ui.table_next_column();
                    ui.text(name);
                    ui.table_next_column();
                    ui.text(kind);
                }
            }
        }
    }
}

/// Media Pool: bins (Master, manual bins, Smart Bins) on the left, clips of the selected bin on
/// the right (`EMAD 3.2`).
pub fn draw_media_pool(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut PanelContentState,
    pool: Option<&MediaPool>,
) {
    draw_toolbar(ui, Panel::MediaPool, theme, state);
    ui.same_line();
    view_toggle(ui, "pool", &mut state.pool_view);
    ui.same_line();
    ui.set_next_item_width(160.0 * metrics.dpi_scale);
    ui.input_text("##pool_search", &mut state.pool_search).hint("Search").build();
    let bins_w = (ui.content_region_avail()[0] * 0.25).clamp(120.0, 260.0 * metrics.dpi_scale);
    ui.child_window("##pool_bins").size([bins_w, 0.0]).build(|| {
        ui.text_disabled("Bins");
        if ui.selectable_config("Master").selected(state.pool_bin.is_none()).build() {
            state.pool_bin = None;
        }
        if let Some(pool) = pool {
            for bin in pool.bins.iter().filter(|b| b.smart_rules.is_none()) {
                let key = format!("{:?}", bin.id);
                let label = format!("  {}##bin_{key}", bin.name);
                if ui
                    .selectable_config(&label)
                    .selected(state.pool_bin.as_deref() == Some(key.as_str()))
                    .build()
                {
                    state.pool_bin = Some(key);
                }
            }
        }
        ui.spacing();
        ui.text_disabled("Smart Bins");
        if let Some(pool) = pool {
            for bin in pool.bins.iter().filter(|b| b.smart_rules.is_some()) {
                ui.text(format!("  {}", bin.name));
            }
        }
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "  Keywords");
    });
    ui.same_line();
    ui.child_window("##pool_items").size([0.0, 0.0]).build(|| {
        let needle = state.pool_search.to_lowercase();
        let items: Vec<(String, &'static str)> = pool
            .map(|p| {
                p.items
                    .iter()
                    .filter(|m| match &state.pool_bin {
                        None => true,
                        Some(k) => &format!("{:?}", m.bin) == k,
                    })
                    .filter(|m| needle.is_empty() || m.name.to_lowercase().contains(&needle))
                    .map(|m| (m.name.clone(), kind_label(m.kind)))
                    .collect()
            })
            .unwrap_or_default();
        if items.is_empty() {
            let (head, hint) = empty_state(Panel::MediaPool).unwrap_or(("", ""));
            draw_empty_state(ui, theme, metrics, head, hint);
        } else {
            draw_items(ui, theme, metrics, state.pool_view, &items, "pool");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_panel_has_content_or_an_empty_state() {
        for p in Panel::ALL {
            let has_view = matches!(
                p,
                Panel::MediaStorage
                    | Panel::SourceViewer
                    | Panel::TimelineViewer
                    | Panel::ColorViewer
                    | Panel::RenderSettings
            );
            match empty_state(p) {
                Some((head, hint)) => {
                    assert!(!has_view, "{p:?} draws content and must not have an empty state");
                    assert!(!head.is_empty() && !hint.is_empty());
                    assert!(!head.contains("Ready") && !hint.contains("Ready"));
                }
                None => assert!(has_view, "{p:?} needs an empty state"),
            }
        }
    }

    #[test]
    fn toolbar_items_are_catalog_commands() {
        for p in Panel::ALL {
            for id in toolbar_commands(p) {
                assert!(command_spec(id).is_some(), "{p:?} toolbar item {id} is not a command");
            }
        }
    }

    #[test]
    fn media_storage_lists_folders_and_media_only() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!(
            "umbra-storage-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()
        ));
        std::fs::create_dir_all(dir.join("Day 2"))?;
        std::fs::create_dir_all(dir.join("day 1"))?;
        std::fs::create_dir_all(dir.join(".hidden"))?;
        for f in ["B.mov", "a.WAV", "notes.txt", "shot_0001.exr"] {
            std::fs::write(dir.join(f), b"x")?;
        }
        let (folders, files) = list_folder(&dir);
        let names = |v: &[PathBuf]| v.iter().map(|p| display_name(p)).collect::<Vec<_>>();
        assert_eq!(names(&folders), ["day 1", "Day 2"]);
        assert_eq!(names(&files), ["a.WAV", "B.mov", "shot_0001.exr"]);
        assert_eq!(kind_label_for_path(Path::new("a.WAV")), "Audio");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
