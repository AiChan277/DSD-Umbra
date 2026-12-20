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
use umbra_core::ids::MediaId;
use umbra_core::media::media_kind_for_path;
use umbra_core::project::{ClipColor, MediaItem, MediaKind, MediaPool};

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
    /// Files picked in Media Storage (click, Ctrl+click adds); import takes these or the folder.
    pub storage_picked: Vec<PathBuf>,
    /// Clips selected in the Media Pool.
    pub pool_selected: Vec<MediaId>,
    /// Colour `clip.color` applies (last one chosen in the clip context menu).
    pub clip_color: Option<ClipColor>,
    /// Pool edits requested by the panels this frame; the shell turns them into undoable commands.
    pub pending_pool: Vec<PoolAction>,
    /// Source viewer transport (JKL, marks, markers) of the clip selected in the pool (M3-02).
    pub source: umbra_core::transport::Transport,
    /// Clip loaded in the source viewer.
    pub source_clip: Option<MediaId>,
    /// Edit page timeline view (zoom, scroll, playhead, selection), M3-03.
    pub timeline: crate::timeline_view::TimelineView,
    /// Finished timeline gestures (trim drags, blade clicks) applied by the shell after drawing.
    pub pending_timeline: Vec<crate::timeline_view::TimelineEvents>,
    /// Cut page state (M3-16): insert mode, Source Tape, multiview, overview timeline.
    pub cut: crate::cut_page::CutState,
    /// Photo page state (M3-17): album filter, selection, Inspector tab, histogram.
    pub photo: crate::photo_page::PhotoState,
    /// Color page Node Editor and Clip Strip state (M4-04).
    pub color: crate::node_editor::ColorEditorState,
    /// Stage Graph Editor state (M6-08).
    pub graph_editor: crate::graph_editor::GraphEditorState,
    /// Composite page node editor and Inspector state (M6-10).
    pub composite: crate::composite_page::CompositeState,
    /// Stage 2D Rig Editor state (M7-04).
    pub rig_editor: crate::rig_editor::RigEditorState,
    /// Inspector changes of this frame (M3-13), applied by the shell.
    pub pending_inspector: Vec<crate::inspector::InspectorAction>,
    /// Timeline (record) transport: playhead, JKL and the timeline In/Out (M3-04).
    pub record: umbra_core::transport::Transport,
    /// Synthetic timeline drawn instead of the project's (`--bench-timeline`).
    pub bench_timeline: Option<umbra_core::timeline::Timeline>,
    /// Metadata panel text fields being edited: (clip, key, text).
    metadata_edit: Option<(MediaId, String, String)>,
    volumes: Option<Vec<PathBuf>>,
}

/// A Media Pool change requested from a panel (EMAD 3.2, 3.3).
#[derive(Debug, Clone, PartialEq)]
pub enum PoolAction {
    Import(Vec<PathBuf>),
    SetColor(Option<ClipColor>),
    SetMetadata { id: MediaId, key: String, value: String },
}

impl PanelContentState {
    /// What `app.import_media` imports: the picked files, else the selected folder.
    #[must_use]
    pub fn import_targets(&self) -> Vec<PathBuf> {
        if self.storage_picked.is_empty() {
            self.storage_selected.iter().cloned().collect()
        } else {
            self.storage_picked.clone()
        }
    }
}

impl PanelContentState {
    /// Load the first selected pool clip into the source viewer when the selection changes.
    pub fn sync_source_clip(&mut self, pool: Option<&MediaPool>) {
        let selected = self.pool_selected.first().copied();
        if selected != self.source_clip {
            self.source_clip = selected;
            let duration = selected
                .and_then(|id| pool.and_then(|p| p.item(id)))
                .map_or(0, |m| m.metadata.duration_frames);
            self.source = umbra_core::transport::Transport::new(duration);
        }
    }
}

/// Frame rate of the source clip, 24 fps when the clip has none (stills).
#[must_use]
pub fn source_rate(pool: Option<&MediaPool>, clip: Option<MediaId>) -> umbra_core::time::Rational {
    clip.and_then(|id| pool.and_then(|p| p.item(id)))
        .and_then(|m| m.metadata.frame_rate)
        .unwrap_or(umbra_core::time::Rational { num: 24, den: 1 })
}

/// Source viewer header line: clip name, source timecode, shuttle speed, In/Out (EMAD 3.4).
pub fn draw_transport_bar(
    ui: &Ui,
    theme: &Theme,
    state: &PanelContentState,
    pool: Option<&MediaPool>,
) {
    let Some(m) = state.source_clip.and_then(|id| pool.and_then(|p| p.item(id))) else {
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "No clip loaded");
        return;
    };
    let rate = source_rate(pool, state.source_clip);
    let start = m.metadata.start_timecode_frame;
    let t = &state.source;
    let tc = |f: i64| umbra_core::time::timecode(start + f, rate);
    let mut line = format!("{}   {}", m.name, tc(t.position));
    if t.speed != 0.0 {
        line.push_str(&format!("   {:+}x", t.speed));
    }
    if let Some(i) = t.mark_in {
        line.push_str(&format!("   In {}", tc(i)));
    }
    if let Some(o) = t.mark_out {
        line.push_str(&format!("   Out {}", tc(o)));
    }
    ui.text(line);
}

/// Editable user metadata fields of the Metadata panel (EMAD 3.3, Resolve "Shot & Scene").
pub const USER_FIELDS: [&str; 5] = ["Scene", "Shot", "Take", "Keywords", "Comments"];

/// Source frame shown when hovering at `x` (0..`width`) over a clip of `duration` frames
/// (hover scrub, EMAD 3.1).
#[must_use]
pub fn scrub_frame(x: f32, width: f32, duration: i64) -> i64 {
    if duration <= 0 || width <= 0.0 {
        return 0;
    }
    let t = (x / width).clamp(0.0, 1.0);
    ((t * duration as f32) as i64).min(duration - 1)
}

/// Display colour of a clip colour label (sRGB).
#[must_use]
pub const fn clip_color_rgb(c: ClipColor) -> [f32; 4] {
    let (r, g, b) = match c {
        ClipColor::Orange => (235, 110, 1),
        ClipColor::Apricot => (255, 168, 51),
        ClipColor::Yellow => (226, 169, 28),
        ClipColor::Lime => (159, 198, 21),
        ClipColor::Olive => (94, 153, 32),
        ClipColor::Green => (68, 143, 101),
        ClipColor::Teal => (0, 152, 153),
        ClipColor::Navy => (21, 98, 132),
        ClipColor::Blue => (67, 117, 161),
        ClipColor::Purple => (144, 99, 177),
        ClipColor::Violet => (208, 86, 141),
        ClipColor::Pink => (233, 140, 181),
        ClipColor::Tan => (185, 175, 151),
        ClipColor::Beige => (196, 160, 124),
        ClipColor::Brown => (153, 102, 0),
        ClipColor::Chocolate => (140, 90, 63),
        ClipColor::Amber => (232, 163, 60),
    };
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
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
        Panel::EffectsLibrary => ("Effects library", "Open a project to use the libraries"),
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
        Panel::CutTimeline => ("No timeline open", "Create a timeline with File > New Timeline"),
        Panel::SyncBin => ("No project open", "Open a project to sync angles by timecode"),
        Panel::PhotoViewer | Panel::PhotoInspector | Panel::PhotoAlbum => {
            ("No project open", "Open a project, then import stills on the Media page")
        }
        Panel::CompViewerA | Panel::CompViewerB | Panel::CompNodeEditor | Panel::CompInspector => {
            return None;
        }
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

/// Whether `path` is a file Media Storage lists (`umbra_core::media::media_kind_for_path`).
#[must_use]
pub fn is_media_file(path: &Path) -> bool {
    media_kind_for_path(path).is_some()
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
    draw_toolbar_cmds(ui, panel, theme, &mut state.pending_command);
}

/// Toolbar row writing the clicked command into `pending`.
pub fn draw_toolbar_cmds(ui: &Ui, panel: Panel, theme: &Theme, pending: &mut Option<String>) {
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
            *pending = Some(spec.id.to_owned());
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
/// right in thumbnail or list view; click picks a file, Ctrl+click adds, double-click imports
/// (`EMAD 3.1`).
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
        let before = state.storage_selected.clone();
        for v in &volumes {
            draw_folder_node(ui, v, &mut state.storage_selected, 0);
        }
        if state.storage_selected != before {
            state.storage_picked.clear();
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
        let items: Vec<Tile> = files
            .iter()
            .map(|f| Tile {
                name: display_name(f),
                kind: kind_label_for_path(f),
                color: None,
                duration: 0,
                selected: state.storage_picked.contains(f),
            })
            .collect();
        let ev = draw_items(ui, theme, metrics, state.storage_view, &items, "storage");
        if let Some((idx, click)) = ev.clicked
            && let Some(f) = files.get(idx)
        {
            pick(&mut state.storage_picked, f.clone(), click);
        }
        if let Some(idx) = ev.activated
            && let Some(f) = files.get(idx)
        {
            state.pending_pool.push(PoolAction::Import(vec![f.clone()]));
        }
    });
}

/// Click kind on a tile: plain click replaces the selection, Ctrl+click toggles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Replace,
    Toggle,
}

fn pick<T: PartialEq>(sel: &mut Vec<T>, item: T, click: Click) {
    match click {
        Click::Replace => {
            sel.clear();
            sel.push(item);
        }
        Click::Toggle => {
            if let Some(pos) = sel.iter().position(|x| *x == item) {
                sel.remove(pos);
            } else {
                sel.push(item);
            }
        }
    }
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
    media_kind_for_path(p).map_or("File", kind_label)
}

const fn kind_label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Video => "Video",
        MediaKind::Image => "Image",
        MediaKind::ImageSequence => "Sequence",
        MediaKind::Audio => "Audio",
        MediaKind::Model3d => "3D",
        MediaKind::Vector => "Vector",
        MediaKind::Generator => "Generator",
    }
}

/// One tile or list row of Media Storage or the Media Pool.
struct Tile {
    name: String,
    kind: &'static str,
    color: Option<ClipColor>,
    /// Frames, for hover scrub; 0 = no scrub.
    duration: i64,
    selected: bool,
}

#[derive(Default)]
struct ItemEvents {
    clicked: Option<(usize, Click)>,
    activated: Option<usize>,
    context: Option<usize>,
}

/// Item grid (tile with kind badge, colour strip, hover-scrub frame) or list (name, type).
/// Decoded thumbnail images arrive with the M3-10 decode path; tiles show the media kind.
fn draw_items(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    view: BrowseView,
    items: &[Tile],
    id: &str,
) -> ItemEvents {
    let mut ev = ItemEvents::default();
    let ctrl = ui.io().key_ctrl();
    let click = if ctrl { Click::Toggle } else { Click::Replace };
    match view {
        BrowseView::Thumbnails => {
            let tile = [112.0 * metrics.dpi_scale, 63.0 * metrics.dpi_scale];
            let avail = ui.content_region_avail()[0];
            let gap = 8.0 * metrics.dpi_scale;
            let per_row = ((avail + gap) / (tile[0] + gap)).floor().max(1.0) as usize;
            for (i, it) in items.iter().enumerate() {
                if i % per_row != 0 {
                    ui.same_line_with_spacing(0.0, gap);
                }
                ui.group(|| {
                    let p0 = ui.cursor_screen_pos();
                    ui.invisible_button(format!("##{id}_tile{i}"), tile);
                    let hovered = ui.is_item_hovered();
                    if ui.is_item_clicked() {
                        ev.clicked = Some((i, click));
                    }
                    if hovered && ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) {
                        ev.activated = Some(i);
                    }
                    if ui.is_item_clicked_with_button(dear_imgui_rs::MouseButton::Right) {
                        ev.context = Some(i);
                    }
                    let scrub = (hovered && it.duration > 0)
                        .then(|| scrub_frame(ui.io().mouse_pos()[0] - p0[0], tile[0], it.duration));
                    ui.with_window_draw_list(|dl| {
                        let p1 = [p0[0] + tile[0], p0[1] + tile[1]];
                        dl.add_rect(p0, p1, crate::panels::hex_color(theme.colors.tile))
                            .filled(true)
                            .rounding(metrics.rounding_px)
                            .build();
                        if it.selected {
                            dl.add_rect(p0, p1, crate::panels::hex_color(theme.colors.accent))
                                .rounding(metrics.rounding_px)
                                .thickness(2.0)
                                .build();
                        }
                        if let Some(c) = it.color {
                            let strip = [p1[0], p0[1] + 4.0 * metrics.dpi_scale];
                            dl.add_rect(
                                p0,
                                strip,
                                dear_imgui_rs::Color::from_array(clip_color_rgb(c)),
                            )
                            .filled(true)
                            .build();
                        }
                        dl.add_text(
                            [p0[0] + 6.0, p0[1] + 6.0],
                            crate::panels::hex_color(theme.colors.text_dim),
                            it.kind,
                        );
                        if let Some(f) = scrub {
                            let x = p0[0] + tile[0] * (f as f32 + 0.5) / it.duration as f32;
                            dl.add_line(
                                [x, p0[1]],
                                [x, p1[1]],
                                crate::panels::hex_color(theme.colors.playhead),
                            )
                            .build();
                            dl.add_text(
                                [p0[0] + 6.0, p1[1] - metrics.font_body_px - 4.0],
                                crate::panels::hex_color(theme.colors.text_hi),
                                format!("{f}"),
                            );
                        }
                    });
                    let short: String = it.name.chars().take(18).collect();
                    ui.text(short);
                });
            }
        }
        BrowseView::List => {
            if let Some(_t) = ui.begin_table(format!("##{id}_list"), 2) {
                ui.table_setup_column("Clip Name", dear_imgui_rs::TableColumnFlags::NONE, None);
                ui.table_setup_column("Type", dear_imgui_rs::TableColumnFlags::NONE, None);
                ui.table_headers_row();
                for (i, it) in items.iter().enumerate() {
                    ui.table_next_row();
                    ui.table_next_column();
                    if ui
                        .selectable_config(format!("{}##{id}_row{i}", it.name))
                        .selected(it.selected)
                        .allow_double_click(true)
                        .build()
                    {
                        if ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left) {
                            ev.activated = Some(i);
                        } else {
                            ev.clicked = Some((i, click));
                        }
                    }
                    if ui.is_item_clicked_with_button(dear_imgui_rs::MouseButton::Right) {
                        ev.context = Some(i);
                    }
                    ui.table_next_column();
                    ui.text(it.kind);
                }
            }
        }
    }
    ev
}

fn tile_for(m: &MediaItem, selected: bool) -> Tile {
    Tile {
        name: m.name.clone(),
        kind: if m.metadata.licence_required.is_some() {
            "Licence required"
        } else {
            kind_label(m.kind)
        },
        color: m.color,
        duration: m.metadata.duration_frames,
        selected,
    }
}

/// Media Pool: bins (Master, manual bins, Smart Bins) on the left, clips of the selected bin on
/// the right; right-click sets the clip colour (`EMAD 3.2`).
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
                let sel = state.pool_bin.as_deref() == Some(key.as_str());
                if ui.selectable_config(&label).selected(sel).build() {
                    state.pool_bin = Some(key);
                }
            }
        }
        ui.spacing();
        ui.text_disabled("Smart Bins");
        if let Some(pool) = pool {
            for bin in pool.bins.iter().filter(|b| b.smart_rules.is_some()) {
                let key = format!("{:?}", bin.id);
                let label = format!("  {}##sbin_{key}", bin.name);
                let sel = state.pool_bin.as_deref() == Some(key.as_str());
                if ui.selectable_config(&label).selected(sel).build() {
                    state.pool_bin = Some(key);
                }
            }
        }
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "  Keywords");
    });
    ui.same_line();
    ui.child_window("##pool_items").size([0.0, 0.0]).build(|| {
        let Some(pool) = pool else {
            let (head, hint) = empty_state(Panel::MediaPool).unwrap_or(("", ""));
            draw_empty_state(ui, theme, metrics, head, hint);
            return;
        };
        let clips = visible_clips(pool, state.pool_bin.as_deref(), &state.pool_search);
        if clips.is_empty() {
            let (head, hint) = empty_state(Panel::MediaPool).unwrap_or(("", ""));
            draw_empty_state(ui, theme, metrics, head, hint);
            return;
        }
        let tiles: Vec<Tile> =
            clips.iter().map(|m| tile_for(m, state.pool_selected.contains(&m.id))).collect();
        let ev = draw_items(ui, theme, metrics, state.pool_view, &tiles, "pool");
        if let Some((idx, click)) = ev.clicked
            && let Some(m) = clips.get(idx)
        {
            pick(&mut state.pool_selected, m.id, click);
        }
        if let Some(idx) = ev.context
            && let Some(m) = clips.get(idx)
        {
            if !state.pool_selected.contains(&m.id) {
                pick(&mut state.pool_selected, m.id, Click::Replace);
            }
            ui.open_popup("##pool_clip_menu");
        }
        if let Some(_p) = ui.begin_popup("##pool_clip_menu") {
            ui.text_disabled("Clip Color");
            if ui.menu_item("Clear Color") {
                state.pending_pool.push(PoolAction::SetColor(None));
            }
            for c in ClipColor::ALL {
                if ui.menu_item(format!("{c:?}")) {
                    state.clip_color = Some(c);
                    state.pending_pool.push(PoolAction::SetColor(Some(c)));
                }
            }
        }
    });
}

/// Clips of a bin key (`None` = Master: every clip not in a manual bin), filtered by search.
pub fn visible_clips<'a>(
    pool: &'a MediaPool,
    bin: Option<&str>,
    search: &str,
) -> Vec<&'a MediaItem> {
    let needle = search.to_lowercase();
    let smart = bin.and_then(|k| {
        pool.bins.iter().find(|b| format!("{:?}", b.id) == k).and_then(|b| b.smart_rules.as_ref())
    });
    let smart_ids = smart.map(|r| pool.smart_bin_items(r));
    pool.items
        .iter()
        .filter(|m| match (bin, &smart_ids) {
            (_, Some(ids)) => ids.contains(&m.id),
            (None, None) => !pool.bins.iter().any(|b| b.id == m.bin && b.smart_rules.is_none()),
            (Some(k), None) => format!("{:?}", m.bin) == k,
        })
        .filter(|m| needle.is_empty() || m.name.to_lowercase().contains(&needle))
        .collect()
}

/// Metadata panel: read-only clip properties and the editable user fields of the first selected
/// clip; an edited field is committed when it loses focus (EMAD 3.3).
pub fn draw_metadata(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut PanelContentState,
    pool: Option<&MediaPool>,
) {
    let Some(m) = pool.and_then(|p| state.pool_selected.first().and_then(|id| p.item(*id))) else {
        let (head, hint) = empty_state(Panel::Metadata).unwrap_or(("", ""));
        draw_empty_state(ui, theme, metrics, head, hint);
        return;
    };
    let md = &m.metadata;
    ui.text(&m.name);
    ui.text_disabled(&m.path);
    ui.separator();
    let rate = md
        .frame_rate
        .map_or("-".to_owned(), |r| format!("{:.3}", r.num as f64 / r.den.max(1) as f64));
    for (k, v) in [
        ("Type", kind_label(m.kind).to_owned()),
        ("Resolution", format!("{}x{}", md.width, md.height)),
        ("Frame rate", rate),
        ("Frames", md.duration_frames.to_string()),
        ("Codec", md.codec.clone()),
        ("Audio", format!("{} ch {} Hz", md.audio_channels, md.audio_sample_rate)),
        ("Reel", md.reel.clone()),
    ] {
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), k);
        ui.same_line_with_pos(110.0 * metrics.dpi_scale);
        ui.text(v);
    }
    ui.separator();
    for key in USER_FIELDS {
        let current = md.user.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
        let editing = matches!(&state.metadata_edit, Some((id, k, _)) if *id == m.id && k == key);
        let mut text = match &state.metadata_edit {
            Some((_, _, t)) if editing => t.clone(),
            _ => current.to_owned(),
        };
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), key);
        ui.same_line_with_pos(110.0 * metrics.dpi_scale);
        ui.set_next_item_width(-1.0);
        if ui.input_text(format!("##md_{key}"), &mut text).build() || ui.is_item_active() {
            state.metadata_edit = Some((m.id, key.to_owned(), text.clone()));
        }
        if ui.is_item_deactivated_after_edit() && text != current {
            state.pending_pool.push(PoolAction::SetMetadata {
                id: m.id,
                key: key.to_owned(),
                value: text,
            });
            state.metadata_edit = None;
        }
    }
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
                    | Panel::CompViewerA
                    | Panel::CompViewerB
                    | Panel::CompNodeEditor
                    | Panel::CompInspector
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
