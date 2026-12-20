//! Dear ImGui docking shell, per-page workspace switching, tear-off multi-viewport
//! support, top menu/toolbar, and bottom page switcher (`docs/ARCHITECTURE.md` §10,
//! `docs/UI_TOKENS.md` §8).

use crate::commands::{
    COMMAND_SPECS, CommandAvailability, CommandContext, ConflictKind, Keymap, KeymapError,
    KeymapOverlay, KeymapPresetId, capture_pressed_chord, command_spec, fuzzy_match_score,
    normalize_chord, page_command_id, poll_triggered_command,
};
use crate::deliver::{DeliverAdapterProbeSnapshot, DeliverRenderSettings};
use crate::hardware::{
    HardwareApplyRequest, HardwareBackendChoice, HardwareStatusSnapshot, MemoryPanelSnapshot,
    format_bytes, format_usage_bytes,
};
use crate::i18n::LocaleStrings;
use crate::icons;
use crate::menus::{DynamicMenu, MENU_BAR, MenuEntry};
use crate::pages::{Page, Panel};
use crate::panels::{
    PanelChromeAction, PanelObservation, PanelRenderCtx, ShellRenderHandles, hex_color,
    render_panel_body,
};
use crate::preferences::{self as prefs, Preferences, PreferencesDialog, ProjectSettingsDialog};
use crate::project_manager::{PmAction, PmOutcome, ProjectManagerState};
use crate::theme::{Theme, ThemeError};
use crate::viewer::ViewerState;
use crate::workspace::{
    DockNode, MonitorBounds, OsWindow, PageLayout, Split, WorkspacePreset, desktop_rect_to_monitor,
    list_available_presets, resolve_monitor_rect, slugify_preset_name,
};
use dear_imgui_rs::{
    Condition, Context, ContextError, DockLayout, DockLayoutApply, DockNodeFlags, DockSplit,
    FontConfig, FontError, FontId, FontSource, Id, InputTextFlags, ItemHoveredFlags, Key, KeyMods,
    MouseButton, StyleColor, StyleVar, Ui, WindowClass, WindowClassViewportFlags, WindowFlags,
    WindowKey,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use thiserror::Error;
use umbra_core::ids::MediaId;

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("invalid window key or dockspace configuration: {0}")]
    Context(#[from] ContextError),
    #[error("theme error: {0}")]
    Theme(#[from] ThemeError),
    #[error("font error: {0}")]
    Font(#[from] FontError),
    #[error("keymap error: {0}")]
    Keymap(#[from] KeymapError),
}

/// Outcome returned by [`UiShellState::dispatch_command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    Executed(&'static str),
    DisabledUntil {
        id: &'static str,
        task: &'static str,
        reason: &'static str,
    },
    UnhandledActive(&'static str),
    /// The handler ran and reported an error (for example a save that hit an I/O error).
    Failed {
        id: &'static str,
        message: String,
    },
    Unknown(String),
}

/// Media probe callback (`umbra_ffi::probe_media` mapped to `MediaMetadata` in the app).
type ProbeFn =
    dyn Fn(&std::path::Path) -> Result<umbra_core::project::MediaMetadata, String> + Send + Sync;

#[derive(Clone)]
pub struct MediaProbe(pub std::sync::Arc<ProbeFn>);

impl std::fmt::Debug for MediaProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MediaProbe")
    }
}

/// A running audio playback seen from the UI: its master clock (EMAD 10, M3-10).
pub trait AudioClock {
    /// Timeline frame now leaving the speaker.
    fn frame(&self, fps: umbra_core::time::Rational) -> i64;

    /// Consume any asynchronous stream error that occurred after playback started (`R-16`).
    fn take_error(&self) -> Option<String> {
        None
    }
}

/// Starts audio playback of a timeline at a frame with the Audio I/O preferences; the app passes
/// the cpal mixer of `umbra-audio`. `Err` makes playback fall back to the wall clock, shown in the
/// viewer.
pub type AudioStartFn = dyn Fn(
        &umbra_core::project::Project,
        &umbra_core::timeline::Timeline,
        i64,
        &prefs::AudioIo,
    ) -> Result<Box<dyn AudioClock>, String>
    + Send
    + Sync;

#[derive(Clone)]
pub struct AudioOutput(pub std::sync::Arc<AudioStartFn>);

impl std::fmt::Debug for AudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioOutput")
    }
}

/// Record-transport playback state driven by the audio clock.
#[derive(Default)]
struct AudioPlayback {
    output: Option<AudioOutput>,
    running: Option<Box<dyn AudioClock>>,
    /// The start of this play run failed; the wall clock drives it until play stops.
    failed: bool,
    /// Position written by the clock last UI frame (a different position means a seek).
    last: i64,
    /// Frames skipped because the UI frame came late (EMAD 10 drop counter), this play run.
    dropped: u64,
    /// Bumped when another project is opened (record viewer re-render key).
    epoch: u64,
}

impl std::fmt::Debug for AudioPlayback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioPlayback")
            .field("running", &self.running.is_some())
            .field("failed", &self.failed)
            .field("dropped", &self.dropped)
            .finish()
    }
}

impl AudioPlayback {
    /// One UI frame of the record transport after its wall-clock advance (`before` = position
    /// before it): at normal forward speed the audio clock sets the position (EMAD 10), a seek
    /// restarts audio, late UI frames count as dropped. Returns the start error, once per run.
    fn drive(
        &mut self,
        rec: &mut umbra_core::transport::Transport,
        before: i64,
        fps: umbra_core::time::Rational,
        start: impl FnOnce(i64) -> Option<Result<Box<dyn AudioClock>, String>>,
    ) -> Option<String> {
        if (rec.speed - 1.0).abs() >= 1e-9 {
            self.running = None;
            self.failed = false;
            return None;
        }
        let mut notice = None;
        if self.running.is_some() && before != self.last {
            self.running = None;
        }
        if self.running.is_none() && !self.failed {
            match start(rec.position) {
                Some(Ok(c)) => {
                    self.running = Some(c);
                    self.dropped = 0;
                    self.last = rec.position;
                }
                Some(Err(e)) => {
                    self.failed = true;
                    notice = Some(e);
                }
                None => self.failed = true,
            }
        }
        if let Some(c) = &self.running {
            if let Some(err) = c.take_error() {
                self.running = None;
                self.failed = true;
                notice = Some(err);
            } else {
                let end = (rec.duration - 1).max(0);
                let f = c.frame(fps).clamp(0, end);
                self.dropped += (f - self.last - 1).max(0) as u64;
                rec.position = f;
                if f >= end {
                    rec.speed = 0.0;
                }
            }
        }
        self.last = rec.position;
        notice
    }
}

/// Autosave timer and the crash-recovery offer (ARCHITECTURE 5.3, M3-11).
#[derive(Debug, Default)]
struct Autosave {
    /// Seconds since the last autosave (or save, or open).
    since: f64,
    /// Undo revision last written (autosave or save); equal means nothing new to write.
    revision: u64,
    /// The autosave being written on the T6 thread.
    pending: Option<std::thread::JoinHandle<umbra_core::CoreResult<std::path::PathBuf>>>,
    /// Newest autosave found at open: the recovery prompt is up while this is set.
    offer: Option<std::path::PathBuf>,
}

/// Project undo history depth (ARCH 9.2 budget).
const PROJECT_UNDO_LIMIT: usize = 500;

#[derive(Debug, Clone)]
struct TornOffState {
    title: String,
    desktop_pos: [f32; 2],
    size: [f32; 2],
    logical_monitor: u32,
    logical_rect: [i32; 4],
    maximized: bool,
    used_fallback: bool,
    user_moved: bool,
    needs_undock: bool,
}

#[derive(Debug)]
struct CompiledPresetState {
    torn_off: HashMap<(Page, Panel), TornOffState>,
    floating_panels: HashMap<Panel, TornOffState>,
    live_dock_trees: [DockNode; Page::ALL.len()],
    dock_layouts: [DockLayout; Page::ALL.len()],
}

/// EMAD 4.4 commands handled by `run_cut_command` (M3-06).
const CUT_COMMANDS: &[&str] = &[
    "edit.blade",
    "edit.delete",
    "edit.ripple_delete",
    "edit.lift",
    "edit.extract",
    "edit.cut",
    "edit.copy",
    "edit.paste",
    "edit.paste_attributes",
    "edit.select_clips_forward",
    "edit.select_clips_forward_track",
    "edit.link_toggle",
    "clip.enable_toggle",
    "edit.add_transition",
];

/// EMAD 4.3 commands handled by `run_trim_command` (M3-05).
const TRIM_COMMANDS: &[&str] = &[
    "edit.select_mode",
    "edit.trim_mode",
    "edit.blade_mode",
    "edit.slip",
    "edit.slide",
    "edit.roll",
    "edit.ripple_trim_start",
    "edit.ripple_trim_end",
    "edit.dynamic_trim",
    "edit.extend_edit",
    "edit.nudge_left",
    "edit.nudge_right",
];

/// Runtime state of the DSD Umbra GUI shell.
#[derive(Debug)]
pub struct UiShellState {
    active_page: Page,
    preset: WorkspacePreset,
    theme: Theme,
    theme_id: String,
    strings: LocaleStrings,
    handles: ShellRenderHandles,
    dpi_scale: f32,
    show_page_nav: bool,
    show_page_labels: bool,
    about_open: bool,
    memory_open: bool,
    memory_snapshot: MemoryPanelSnapshot,
    preferences_open: bool,
    preferences_tab: usize,
    hardware_status: HardwareStatusSnapshot,
    hardware_selected_backend: HardwareBackendChoice,
    hardware_selected_selector: String,
    pending_hardware_apply: Option<HardwareApplyRequest>,
    deliver_probe: DeliverAdapterProbeSnapshot,
    deliver_settings: DeliverRenderSettings,
    command_palette_open: bool,
    command_palette_focus_input: bool,
    command_palette_query: String,
    command_palette_selection: usize,
    keyboard_dialog_open: bool,
    keyboard_filter: String,
    keyboard_selected_cmd: Option<String>,
    keyboard_capturing: bool,
    keyboard_pending_chord: String,
    keyboard_status_msg: Option<(String, bool)>,
    keyboard_scope_filter: Option<CommandContext>,
    keyboard_mod_ctrl: bool,
    keyboard_mod_alt: bool,
    keyboard_mod_shift: bool,
    save_workspace_open: bool,
    save_workspace_name: String,
    workspace_status_msg: Option<(String, bool)>,
    themes_dir: Option<PathBuf>,
    workspaces_dir: Option<PathBuf>,
    user_workspaces_dir: Option<PathBuf>,
    monitors: Vec<MonitorBounds>,
    main_window_rect: [f32; 4],
    main_window_maximized: bool,
    main_window_user_moved: bool,
    keymap_preset: KeymapPresetId,
    keymap_presets: BTreeMap<KeymapPresetId, Keymap>,
    keymap_overlay: KeymapOverlay,
    keymap_overlay_path: Option<PathBuf>,
    keymap: Keymap,
    last_dispatched_command: Option<String>,
    last_command_status: Option<(String, bool)>,
    project_title: String,
    timeline_title: String,
    viewer: ViewerState,
    window_keys: HashMap<(Page, Panel), WindowKey>,
    floating_keys: HashMap<Panel, WindowKey>,
    live_dock_trees: [DockNode; Page::ALL.len()],
    dock_layouts: [DockLayout; Page::ALL.len()],
    dock_apply: [DockLayoutApply; Page::ALL.len()],
    saved_dock_ids: HashMap<(Page, Panel), Id>,
    torn_off: HashMap<(Page, Panel), TornOffState>,
    floating_panels: HashMap<Panel, TornOffState>,
    last_observations: HashMap<(Page, Panel), PanelObservation>,
    last_floating_observations: HashMap<Panel, PanelObservation>,
    pending_actions: Vec<(Page, PanelChromeAction)>,
    focused_panel: Option<Panel>,
    frame_counter: u64,
    quit_requested: bool,
    /// Local project library (`EMAD 2.5`); `None` in `--gui-smoke` and headless tests.
    project_library: Option<umbra_core::library::ProjectLibrary>,
    project_manager: ProjectManagerState,
    project_manager_open: bool,
    /// Library key and document of the loaded project.
    current_project: Option<(String, umbra_core::project::Project)>,
    /// Preferences dialog draft (`EMAD 2.6`) and its file (`None` in smoke runs and tests).
    prefs_dialog: PreferencesDialog,
    prefs_path: Option<PathBuf>,
    prefs_status: Option<(String, bool)>,
    preferences_category: usize,
    project_settings_open: bool,
    project_settings: Option<ProjectSettingsDialog>,
    project_settings_category: usize,
    project_settings_status: Option<(String, bool)>,
    /// Media Storage / Media Pool view state and toolbar clicks (M3-00d).
    panel_content: crate::panel_content::PanelContentState,
    /// Undo history of the open project (M3-01 pool edits; gesture grouping is M3-11).
    project_undo: umbra_core::command::UndoStack,
    /// Timeline Settings dialog draft: (name, start timecode), M3-03.
    timeline_settings: Option<(String, String)>,
    /// Change Clip Speed dialog draft (M3-15): percent and reverse.
    change_speed: Option<(f32, bool)>,
    /// Media probe for imports (FFmpeg in the app); `None` reports imports as unsupported.
    media_probe: Option<MediaProbe>,
    /// Photo page grade and export callbacks (M3-17), installed by the app.
    photo_backend: Option<crate::photo_page::PhotoBackend>,
    /// One-still project the viewer shows on the Photo page, keyed by (still, revision).
    photo_preview: Option<((MediaId, u64), umbra_core::project::Project)>,
    /// Key of the histogram in `panel_content.photo`.
    photo_hist_key: Option<(MediaId, u64)>,
    /// Timeline audio playback and the dropped-frame counter (M3-10).
    audio: AudioPlayback,
    autosave: Autosave,
    /// Title and lines of the interchange report dialog (M3-14).
    interchange_report: Option<(String, Vec<String>)>,
}

impl UiShellState {
    /// Initialise a shell for `preset`, `theme`, and `strings`.
    pub fn new(
        preset: WorkspacePreset,
        theme: Theme,
        strings: LocaleStrings,
    ) -> Result<Self, ShellError> {
        let mut window_keys = HashMap::new();
        for page in Page::ALL {
            for &panel in Panel::ALL.iter() {
                let stable_id = format!("{}_{}", page.stable_id(), panel.stable_id());
                let title = strings.panel_title(panel).to_owned();
                window_keys.insert((page, panel), WindowKey::new(stable_id, title)?);
            }
        }
        let mut floating_keys = HashMap::new();
        for &panel in Panel::ALL.iter() {
            let stable_id = format!("floating_{}", panel.stable_id());
            let title = strings.panel_title(panel).to_owned();
            floating_keys.insert(panel, WindowKey::new(stable_id, title)?);
        }

        let default_monitors =
            vec![MonitorBounds { index: 0, origin: [0, 0], size: [1920, 1080], is_primary: true }];
        let compiled = Self::compile_preset_state(&preset, &window_keys, &default_monitors)?;
        let torn_off = compiled.torn_off;
        let floating_panels = compiled.floating_panels;
        let live_dock_trees = compiled.live_dock_trees;
        let dock_layouts = compiled.dock_layouts;

        let mut keymap_presets = BTreeMap::new();
        for id in KeymapPresetId::ALL {
            keymap_presets.insert(id, Keymap::builtin(id)?);
        }
        let keymap_preset =
            KeymapPresetId::from_name(&preset.keymap).unwrap_or(KeymapPresetId::Davinci);
        let keymap_overlay = KeymapOverlay::default();
        let keymap = keymap_presets
            .get(&keymap_preset)
            .ok_or_else(|| KeymapError::UnknownPreset(preset.keymap.clone()))?
            .with_overlay(&keymap_overlay)?;

        let main_rect = [
            preset.main.rect[0] as f32,
            preset.main.rect[1] as f32,
            preset.main.rect[2] as f32,
            preset.main.rect[3] as f32,
        ];
        let main_max = preset.main.maximized;

        let theme_id = slugify_preset_name(&theme.name);

        Ok(Self {
            active_page: Page::Edit,
            preset,
            theme,
            theme_id,
            strings,
            handles: ShellRenderHandles::default(),
            dpi_scale: 1.0,
            show_page_nav: true,
            show_page_labels: true,
            about_open: false,
            project_library: None,
            project_manager: ProjectManagerState::default(),
            project_manager_open: false,
            current_project: None,
            prefs_dialog: PreferencesDialog::new(Preferences::default()),
            prefs_path: None,
            prefs_status: None,
            preferences_category: 0,
            project_settings_open: false,
            project_settings: None,
            project_settings_category: 0,
            project_settings_status: None,
            panel_content: crate::panel_content::PanelContentState::default(),
            project_undo: umbra_core::command::UndoStack::new(PROJECT_UNDO_LIMIT),
            media_probe: None,
            photo_backend: None,
            photo_preview: None,
            photo_hist_key: None,
            audio: AudioPlayback::default(),
            autosave: Autosave::default(),
            interchange_report: None,
            change_speed: None,
            timeline_settings: None,
            memory_open: false,
            memory_snapshot: MemoryPanelSnapshot::default(),
            preferences_open: false,
            preferences_tab: 0,
            hardware_status: HardwareStatusSnapshot::default(),
            hardware_selected_backend: HardwareBackendChoice::Auto,
            hardware_selected_selector: "auto".to_owned(),
            pending_hardware_apply: None,
            deliver_probe: DeliverAdapterProbeSnapshot::default(),
            deliver_settings: DeliverRenderSettings::default(),
            command_palette_open: false,
            command_palette_focus_input: false,
            command_palette_query: String::new(),
            command_palette_selection: 0,
            keyboard_dialog_open: false,
            keyboard_filter: String::new(),
            keyboard_selected_cmd: Some("page.color".to_owned()),
            keyboard_capturing: false,
            keyboard_pending_chord: String::new(),
            keyboard_status_msg: None,
            keyboard_scope_filter: None,
            keyboard_mod_ctrl: false,
            keyboard_mod_alt: false,
            keyboard_mod_shift: false,
            save_workspace_open: false,
            save_workspace_name: String::new(),
            workspace_status_msg: None,
            themes_dir: None,
            workspaces_dir: None,
            user_workspaces_dir: None,
            monitors: default_monitors,
            main_window_rect: main_rect,
            main_window_maximized: main_max,
            main_window_user_moved: false,
            keymap_preset,
            keymap_presets,
            keymap_overlay,
            keymap_overlay_path: None,
            keymap,
            last_dispatched_command: None,
            last_command_status: None,
            project_title: "Untitled Project".to_owned(),
            timeline_title: "Timeline 1".to_owned(),
            viewer: ViewerState::default(),
            window_keys,
            floating_keys,
            live_dock_trees,
            dock_layouts,
            dock_apply: [DockLayoutApply::Replace; Page::ALL.len()],
            saved_dock_ids: HashMap::new(),
            torn_off,
            floating_panels,
            last_observations: HashMap::new(),
            last_floating_observations: HashMap::new(),
            pending_actions: Vec::new(),
            focused_panel: None,
            frame_counter: 0,
            quit_requested: false,
        })
    }

    fn compile_preset_state(
        preset: &WorkspacePreset,
        window_keys: &HashMap<(Page, Panel), WindowKey>,
        monitors: &[MonitorBounds],
    ) -> Result<CompiledPresetState, ShellError> {
        let mut floating_panels = HashMap::new();
        for w in &preset.floating {
            let resolved = resolve_monitor_rect(w.monitor, w.rect, w.maximized, monitors);
            for panel in w.dock.panels() {
                floating_panels.insert(
                    panel,
                    TornOffState {
                        title: w.title.clone(),
                        desktop_pos: resolved.desktop_pos,
                        size: resolved.size,
                        logical_monitor: w.monitor,
                        logical_rect: w.rect,
                        maximized: w.maximized,
                        used_fallback: resolved.used_fallback,
                        user_moved: false,
                        needs_undock: true,
                    },
                );
            }
        }

        let mut torn_off = HashMap::new();
        for layout in &preset.pages {
            for w in &layout.windows {
                let resolved = resolve_monitor_rect(w.monitor, w.rect, w.maximized, monitors);
                for panel in w.dock.panels() {
                    torn_off.insert(
                        (layout.page, panel),
                        TornOffState {
                            title: w.title.clone(),
                            desktop_pos: resolved.desktop_pos,
                            size: resolved.size,
                            logical_monitor: w.monitor,
                            logical_rect: w.rect,
                            maximized: w.maximized,
                            used_fallback: resolved.used_fallback,
                            user_moved: false,
                            needs_undock: true,
                        },
                    );
                }
            }
        }

        let mut trees = Vec::with_capacity(6);
        let mut layouts = Vec::with_capacity(6);
        for page in Page::ALL {
            let mut tree = preset
                .layout(page)
                .map(|l| l.dock.clone())
                .unwrap_or_else(|| DockNode::tabs(page.default_panels()));
            for &panel in floating_panels.keys() {
                if let Some(next) = tree.clone().without_panel(panel) {
                    tree = next;
                }
            }
            for &(p, panel) in torn_off.keys() {
                if p == page
                    && let Some(next) = tree.clone().without_panel(panel)
                {
                    tree = next;
                }
            }
            let layout = dock_node_to_layout(&tree, page, window_keys)?;
            layout.validate()?;
            trees.push(tree);
            layouts.push(layout);
        }

        let live_dock_trees: [DockNode; Page::ALL.len()] =
            trees.try_into().map_err(|_| ShellError::Context(ContextError::MissingRootId))?;
        let dock_layouts: [DockLayout; Page::ALL.len()] =
            layouts.try_into().map_err(|_| ShellError::Context(ContextError::MissingRootId))?;
        Ok(CompiledPresetState { torn_off, floating_panels, live_dock_trees, dock_layouts })
    }

    /// Apply theme colours and metrics (`docs/UI_TOKENS.md` §1–§4) onto a Dear ImGui `Context`.
    pub fn apply_theme_to_context(&self, ctx: &mut Context) {
        let m = self.theme.scaled_metrics(self.dpi_scale);
        let c = &self.theme.colors;
        let mut accent_subtle = c.accent.to_rgba_f32();
        accent_subtle[3] = 0.35;
        let mut docking_preview = c.accent.to_rgba_f32();
        docking_preview[3] = 0.65;

        let style = ctx.style_mut();
        style.set_window_padding([m.padding_px, m.padding_px]);
        style.set_frame_padding([m.padding_px, (m.padding_px * 0.5).max(3.0)]);
        style.set_cell_padding([m.padding_px * 0.75, m.padding_px * 0.5]);
        style.set_item_spacing([m.padding_px, m.padding_px * 0.75]);
        style.set_item_inner_spacing([m.padding_px * 0.5, m.padding_px * 0.5]);
        style.set_window_rounding(m.rounding_px);
        style.set_child_rounding(m.rounding_px);
        style.set_frame_rounding(m.rounding_px);
        style.set_popup_rounding(m.rounding_px);
        style.set_scrollbar_rounding(m.rounding_px);
        style.set_grab_rounding(m.rounding_px);
        style.set_tab_rounding(m.rounding_px);
        style.set_window_border_size(m.splitter_px);
        style.set_child_border_size(m.splitter_px);
        style.set_popup_border_size(m.splitter_px);
        style.set_frame_border_size(0.0);
        style.set_tab_border_size(0.0);
        style.set_scrollbar_size((12.0 * m.dpi_scale).round().max(10.0));
        style.set_grab_min_size((10.0 * m.dpi_scale).round().max(8.0));
        style.set_font_size_base(m.font_body_px);

        style.set_color(StyleColor::Text, c.text.to_rgba_f32());
        style.set_color(StyleColor::TextDisabled, c.text_dim.to_rgba_f32());
        style.set_color(StyleColor::WindowBg, c.panel.to_rgba_f32());
        style.set_color(StyleColor::ChildBg, c.panel.to_rgba_f32());
        style.set_color(StyleColor::PopupBg, c.bar.to_rgba_f32());
        style.set_color(StyleColor::Border, c.line.to_rgba_f32());
        style.set_color(StyleColor::BorderShadow, c.well_edge.to_rgba_f32());
        style.set_color(StyleColor::FrameBg, c.well.to_rgba_f32());
        style.set_color(StyleColor::FrameBgHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::FrameBgActive, c.selected.to_rgba_f32());
        style.set_color(StyleColor::TitleBg, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::TitleBgActive, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::TitleBgCollapsed, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::MenuBarBg, c.bar.to_rgba_f32());
        style.set_color(StyleColor::ScrollbarBg, c.well.to_rgba_f32());
        style.set_color(StyleColor::ScrollbarGrab, c.tile.to_rgba_f32());
        style.set_color(StyleColor::ScrollbarGrabHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::ScrollbarGrabActive, c.accent.to_rgba_f32());
        style.set_color(StyleColor::CheckMark, c.accent.to_rgba_f32());
        style.set_color(StyleColor::SliderGrab, c.accent.to_rgba_f32());
        style.set_color(StyleColor::SliderGrabActive, c.text_hi.to_rgba_f32());
        style.set_color(StyleColor::Button, c.tile.to_rgba_f32());
        style.set_color(StyleColor::ButtonHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::ButtonActive, c.selected.to_rgba_f32());
        style.set_color(StyleColor::Header, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::HeaderHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::HeaderActive, c.selected.to_rgba_f32());
        style.set_color(StyleColor::Separator, c.line.to_rgba_f32());
        style.set_color(StyleColor::SeparatorHovered, c.accent.to_rgba_f32());
        style.set_color(StyleColor::SeparatorActive, c.accent.to_rgba_f32());
        style.set_color(StyleColor::ResizeGrip, c.tile.to_rgba_f32());
        style.set_color(StyleColor::ResizeGripHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::ResizeGripActive, c.accent.to_rgba_f32());
        style.set_color(StyleColor::Tab, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::TabHovered, c.hover.to_rgba_f32());
        style.set_color(StyleColor::TabSelected, c.panel.to_rgba_f32());
        style.set_color(StyleColor::TabSelectedOverline, c.accent.to_rgba_f32());
        style.set_color(StyleColor::TabDimmed, c.panel_lo.to_rgba_f32());
        style.set_color(StyleColor::TabDimmedSelected, c.selected.to_rgba_f32());
        style.set_color(StyleColor::TabDimmedSelectedOverline, c.line.to_rgba_f32());
        style.set_color(StyleColor::DockingPreview, docking_preview);
        style.set_color(StyleColor::DockingEmptyBg, c.line.to_rgba_f32());
        style.set_color(StyleColor::TextSelectedBg, accent_subtle);
    }

    /// Load `OpenSans-Regular-tnum`, `OpenSans-SemiBold-tnum`, and `NotoSansJP-Subset` (merged)
    /// into Dear ImGui's font atlas.
    pub fn load_fonts_into_context(
        ctx: &mut Context,
        fonts_dir: &Path,
        theme: &Theme,
    ) -> Result<(FontId, FontId), ShellError> {
        let resolved = theme.resolve_fonts(fonts_dir)?;
        let reg_bytes = std::fs::read(&resolved.ui)
            .map_err(|source| ThemeError::Io { path: resolved.ui.clone(), source })?;
        let semi_bytes = std::fs::read(&resolved.ui_semibold)
            .map_err(|source| ThemeError::Io { path: resolved.ui_semibold.clone(), source })?;
        let cjk_bytes = std::fs::read(&resolved.cjk_fallback)
            .map_err(|source| ThemeError::Io { path: resolved.cjk_fallback.clone(), source })?;

        let font_regular = ctx.font_atlas().try_add_font(&[
            FontSource::ttf_bytes(&reg_bytes)
                .with_config(FontConfig::new().size_pixels(theme.metrics.font_body_px)),
            FontSource::ttf_bytes(&cjk_bytes).with_config(
                FontConfig::new().size_pixels(theme.metrics.font_body_px).merge_mode(true),
            ),
        ])?;
        let font_semibold = ctx.font_atlas().try_add_font(&[
            FontSource::ttf_bytes(&semi_bytes)
                .with_config(FontConfig::new().size_pixels(theme.metrics.font_title_px)),
            FontSource::ttf_bytes(&cjk_bytes).with_config(
                FontConfig::new().size_pixels(theme.metrics.font_title_px).merge_mode(true),
            ),
        ])?;
        Ok((font_regular, font_semibold))
    }

    /// Update external GPU textures and fonts (`icon_atlas_tex`, `viewer_tex`, fonts).
    pub fn set_handles(&mut self, handles: ShellRenderHandles) {
        self.handles = handles;
    }

    /// Update active monitor DPI scale.
    pub fn set_dpi_scale(&mut self, dpi_scale: f32) {
        self.dpi_scale = dpi_scale.clamp(0.5, 4.0);
    }

    #[must_use]
    pub const fn active_page(&self) -> Page {
        self.active_page
    }

    pub fn set_page(&mut self, page: Page) {
        self.active_page = page;
    }

    #[must_use]
    pub const fn show_page_nav(&self) -> bool {
        self.show_page_nav
    }

    pub fn set_show_page_nav(&mut self, show: bool) {
        self.show_page_nav = show;
    }

    #[must_use]
    pub fn quit_requested(&self) -> bool {
        self.quit_requested
    }

    /// Configure disk-backed keymap presets, initial preset override, and optional user overlay
    /// file (`<data>/keymap.toml`, `EMAD 12.4`).
    pub fn configure_keymaps(
        &mut self,
        keymaps_dir: Option<&Path>,
        preset_override: Option<KeymapPresetId>,
        overlay_path: Option<PathBuf>,
    ) -> Result<(), ShellError> {
        let mut presets = BTreeMap::new();
        for id in KeymapPresetId::ALL {
            presets.insert(id, Keymap::load_preset(keymaps_dir, id)?);
        }
        self.keymap_presets = presets;

        if let Some(ref path) = overlay_path {
            self.keymap_overlay = KeymapOverlay::load_optional(path)?;
        } else {
            self.keymap_overlay = KeymapOverlay::default();
        }
        self.keymap_overlay_path = overlay_path;

        let chosen = if let Some(explicit) = preset_override {
            explicit
        } else if let Some(ref overlay_name) = self.keymap_overlay.preset {
            KeymapPresetId::from_name(overlay_name).unwrap_or(self.keymap_preset)
        } else {
            KeymapPresetId::from_name(&self.preset.keymap).unwrap_or(self.keymap_preset)
        };
        self.keymap_preset = chosen;
        self.rebuild_active_keymap()?;
        Ok(())
    }

    fn rebuild_active_keymap(&mut self) -> Result<(), KeymapError> {
        let base = self
            .keymap_presets
            .get(&self.keymap_preset)
            .ok_or_else(|| KeymapError::UnknownPreset(self.keymap_preset.stem().to_owned()))?;
        self.keymap = base.with_overlay(&self.keymap_overlay)?;
        Ok(())
    }

    #[must_use]
    pub const fn keymap_preset(&self) -> KeymapPresetId {
        self.keymap_preset
    }

    /// Switch the active keymap preset at runtime (`EMAD 12.4`).
    pub fn set_keymap_preset(&mut self, id: KeymapPresetId) {
        self.keymap_preset = id;
        self.keymap_overlay.preset = Some(id.stem().to_owned());
        if let Err(err) = self.rebuild_active_keymap() {
            self.keyboard_status_msg = Some((format!("Keymap switch error: {err}"), true));
        } else {
            self.keyboard_status_msg = Some((format!("Keymap: {}", id.display_name()), false));
        }
    }

    #[must_use]
    pub const fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    #[must_use]
    pub fn last_dispatched_command(&self) -> Option<&str> {
        self.last_dispatched_command.as_deref()
    }

    #[must_use]
    pub const fn is_command_palette_open(&self) -> bool {
        self.command_palette_open
    }

    pub fn open_command_palette(&mut self) {
        self.command_palette_open = true;
        self.command_palette_focus_input = true;
        self.command_palette_query.clear();
        self.command_palette_selection = 0;
    }

    #[must_use]
    pub const fn is_keyboard_customization_open(&self) -> bool {
        self.keyboard_dialog_open
    }

    pub fn open_keyboard_customization(&mut self) {
        self.keyboard_dialog_open = true;
        self.keyboard_capturing = false;
    }

    #[must_use]
    pub fn keymap_overlay(&self) -> &KeymapOverlay {
        &self.keymap_overlay
    }

    pub fn add_user_binding(&mut self, cmd_id: &str, chord: &str) -> Result<(), KeymapError> {
        self.keymap_overlay.add_binding(cmd_id, chord)?;
        self.rebuild_active_keymap()
    }

    pub fn remove_user_binding(&mut self, cmd_id: &str, chord: &str) -> Result<(), KeymapError> {
        self.keymap_overlay.remove_binding(cmd_id, chord)?;
        self.rebuild_active_keymap()
    }

    /// Attach the local project library (`<data>/projects`, `EMAD 2.5`). With
    /// `reload_last` off (the default, as in Resolve) the Project Manager opens at boot;
    /// with it on, the most recent project is loaded and the window stays closed.
    pub fn configure_project_library(
        &mut self,
        library: umbra_core::library::ProjectLibrary,
        export_dir: PathBuf,
        reload_last: bool,
    ) {
        self.project_manager.set_export_dir(export_dir);
        self.project_library = Some(library);
        let last = if reload_last {
            self.project_library
                .as_ref()
                .and_then(|lib| lib.recent().first().map(|e| e.key.clone()))
        } else {
            None
        };
        self.project_manager_open = true;
        if let Some(key) = last {
            let _ = self.apply_project_manager_action(PmAction::Open(key));
        }
    }

    /// Load `<data>/preferences.toml` (`EMAD 2.6`); Save in the dialog writes it back. Returns
    /// the loaded preferences so the caller can apply start-up values (reload last project).
    pub fn configure_preferences(
        &mut self,
        path: PathBuf,
    ) -> Result<Preferences, prefs::PreferencesError> {
        let loaded = Preferences::load(&path)?;
        self.prefs_dialog = PreferencesDialog::new(loaded.clone());
        self.prefs_path = Some(path);
        Ok(loaded)
    }

    /// The committed preferences.
    #[must_use]
    pub fn preferences(&self) -> &Preferences {
        self.prefs_dialog.committed()
    }

    /// Mutable access to the Preferences draft (dialog fields and scripting).
    pub fn preferences_draft_mut(&mut self) -> &mut Preferences {
        &mut self.prefs_dialog.draft
    }

    /// Preferences Save: validate, write the file when one is configured, commit, close.
    pub fn save_preferences(&mut self) -> Result<(), prefs::PreferencesError> {
        let result = match self.prefs_path.clone() {
            Some(path) => self.prefs_dialog.save_to(&path),
            None => self.prefs_dialog.draft.validate().map(|()| self.prefs_dialog.mark_saved()),
        };
        match &result {
            Ok(()) => {
                self.prefs_status = None;
                self.preferences_open = false;
            }
            Err(e) => self.prefs_status = Some((e.to_string(), true)),
        }
        result
    }

    /// Preferences Cancel: drop the draft and close; no file is written.
    pub fn cancel_preferences(&mut self) {
        self.prefs_dialog.cancel();
        self.prefs_status = None;
        self.preferences_open = false;
    }

    /// Open Project Settings on a draft of the loaded project's settings.
    pub fn open_project_settings(&mut self) -> bool {
        let Some((_, project)) = self.current_project.as_ref() else {
            return false;
        };
        self.project_settings = Some(ProjectSettingsDialog::new(project.settings.clone()));
        self.project_settings_status = None;
        self.project_settings_open = true;
        true
    }

    /// Mutable access to the Project Settings draft, if the dialog is open.
    pub fn project_settings_draft_mut(
        &mut self,
    ) -> Option<&mut umbra_core::project::ProjectSettings> {
        self.project_settings.as_mut().map(|d| &mut d.draft)
    }

    /// Project Settings Save: validate, apply to the loaded project, save it through the
    /// library, close. On error nothing is applied.
    pub fn save_project_settings(&mut self) -> Result<(), umbra_core::CoreError> {
        let result = (|| {
            let dialog = self
                .project_settings
                .as_ref()
                .ok_or_else(|| umbra_core::CoreError::NotFound("project settings".to_owned()))?;
            dialog.draft.validate()?;
            let (Some(lib), Some((key, project))) =
                (self.project_library.as_mut(), self.current_project.as_mut())
            else {
                return Err(umbra_core::CoreError::NotFound("loaded project".to_owned()));
            };
            let mut updated = project.clone();
            updated.settings = dialog.draft.clone();
            lib.save_project(key, &updated)?;
            *project = updated;
            Ok(())
        })();
        match &result {
            Ok(()) => {
                self.project_settings = None;
                self.project_settings_open = false;
                self.project_settings_status = None;
            }
            Err(e) => self.project_settings_status = Some((e.to_string(), true)),
        }
        result
    }

    /// Project Settings Cancel: drop the draft and close; the project file is not written.
    pub fn cancel_project_settings(&mut self) {
        self.project_settings = None;
        self.project_settings_open = false;
        self.project_settings_status = None;
    }

    /// Whether the Project Manager window is showing.
    #[must_use]
    pub fn project_manager_open(&self) -> bool {
        self.project_manager_open
    }

    /// The loaded project, if any.
    #[must_use]
    pub fn current_project(&self) -> Option<&umbra_core::project::Project> {
        self.current_project.as_ref().map(|(_, p)| p)
    }

    /// Mutate the open project's keyframe curves map (`M6-08` Graph Editor).
    pub fn edit_curves_mut<R>(
        &mut self,
        f: impl FnOnce(
            &mut std::collections::BTreeMap<umbra_core::ids::CurveId, umbra_core::keyframe::Curve>,
        ) -> Result<R, String>,
    ) -> Result<R, String> {
        let (_, proj) = self.current_project.as_mut().ok_or("no project is open")?;
        f(&mut proj.curves)
    }

    /// Apply a queued [`crate::graph_editor::GraphEditorAction`] to the active project.
    pub fn apply_graph_editor_action(
        &mut self,
        action: crate::graph_editor::GraphEditorAction,
    ) -> Result<(), String> {
        self.edit_curves_mut(|curves| match action {
            crate::graph_editor::GraphEditorAction::SetPreset { curve, key_index, preset } => {
                let c = curves.get_mut(&curve).ok_or("curve not found")?;
                crate::graph_editor::apply_ease_preset(c, key_index, preset);
                Ok(())
            }
            crate::graph_editor::GraphEditorAction::SetKeyHandles {
                curve,
                key_index,
                in_handle,
                out_handle,
                broken,
            } => {
                let c = curves.get_mut(&curve).ok_or("curve not found")?;
                crate::graph_editor::set_key_handles(c, key_index, in_handle, out_handle, broken)
            }
            crate::graph_editor::GraphEditorAction::MoveKey { curve, key_index, t, v } => {
                let c = curves.get_mut(&curve).ok_or("curve not found")?;
                let _ = crate::graph_editor::move_curve_key(c, key_index, t, v);
                Ok(())
            }
        })
    }

    /// Install the media probe used by `app.import_media` (the app passes FFmpeg's probe).
    pub fn set_media_probe(&mut self, probe: MediaProbe) {
        self.media_probe = Some(probe);
    }

    /// Install the Photo page grade and Quick Export callbacks (the app passes its renderer).
    pub fn set_photo_backend(&mut self, backend: crate::photo_page::PhotoBackend) {
        self.photo_backend = Some(backend);
    }

    /// Install the audio output that drives record playback (the app passes `umbra-audio`).
    pub fn set_audio_output(&mut self, output: AudioOutput) {
        self.audio.output = Some(output);
    }

    /// Record viewer input (M3-10): the open project, the record playhead, and a key that changes
    /// whenever the project is replaced or edited.
    #[must_use]
    pub fn record_view(&self) -> Option<(&umbra_core::project::Project, i64, (u64, u64))> {
        if self.active_page == Page::Photo {
            let ((id, rev), p) = self.photo_preview.as_ref()?;
            return Some((p, 0, (id.0.0 as u64, *rev)));
        }
        let (_, p) = self.current_project.as_ref()?;
        umbra_core::edit::active_timeline(p).ok()?;
        let key = (self.audio.epoch, self.project_undo.revision());
        Some((p, self.panel_content.record.position, key))
    }

    /// Frames dropped in the current (or last) play run of the record viewer.
    #[must_use]
    pub fn dropped_frames(&self) -> u64 {
        self.audio.dropped
    }

    /// Immutable panel state (used by scripting queries).
    #[must_use]
    pub fn panel_content(&self) -> &crate::panel_content::PanelContentState {
        &self.panel_content
    }

    /// Panel state of Media Storage, Media Pool and Metadata (selection, picks, views).
    pub fn panel_content_mut(&mut self) -> &mut crate::panel_content::PanelContentState {
        &mut self.panel_content
    }

    /// Run one undoable Color page node graph edit (M4-04).
    fn run_color_edit(
        &mut self,
        label: &str,
        f: impl FnOnce(
            &mut umbra_core::color_graph::NodeGraph,
            Option<umbra_core::ids::ColorNodeId>,
        ) -> umbra_core::CoreResult<Option<umbra_core::ids::ColorNodeId>>,
    ) -> Result<String, String> {
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let owner = self
            .panel_content
            .color
            .active_owner(project)
            .ok_or_else(|| "no clip or timeline available to grade".to_owned())?;
        let before = project.grades.clone();
        let before_has_grade: Vec<(umbra_core::ids::ClipId, bool)> = project
            .timelines
            .iter()
            .flat_map(|t| {
                t.video_tracks.iter().flat_map(|tr| tr.clips.iter().map(|c| (c.id, c.has_grade)))
            })
            .collect();
        let mut working = project.clone();
        let graph = umbra_core::color_edit::ensure_grade_graph_mut(&mut working, owner);
        let selected = self.panel_content.color.selected_node;
        let next_sel = f(graph, selected).map_err(|e| e.to_string())?;
        let after = working.grades;
        let after_has_grade: Vec<(umbra_core::ids::ClipId, bool)> = working
            .timelines
            .iter()
            .flat_map(|t| {
                t.video_tracks.iter().flat_map(|tr| tr.clips.iter().map(|c| (c.id, c.has_grade)))
            })
            .collect();
        let cmd = ColorGradeEdit {
            label: label.to_owned(),
            before,
            after,
            before_has_grade,
            after_has_grade,
        };
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        if let Some(sel) = next_sel {
            self.panel_content.color.selected_node = Some(sel);
        }
        Ok(label.to_owned())
    }

    /// Ensure the active clip/timeline has a grade graph and select the grade node with
    /// `label_number == num` (excluding `Source`/`Output`). Used by scripted UI tests (`M4-04`).
    pub fn select_color_node_by_number(&mut self, num: u16) -> Result<(), String> {
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let owner = self
            .panel_content
            .color
            .active_owner(project)
            .ok_or_else(|| "no clip available to grade".to_owned())?;
        let g = umbra_core::color_edit::ensure_grade_graph_mut(project, owner);
        let id = g
            .nodes
            .iter()
            .find(|n| {
                n.label_number == num
                    && !matches!(
                        n.kind,
                        umbra_core::color_graph::ColorNodeKind::Source
                            | umbra_core::color_graph::ColorNodeKind::Output
                    )
            })
            .ok_or_else(|| format!("no node #{num}"))?
            .id;
        self.panel_content.color.selected_node = Some(id);
        Ok(())
    }

    fn run_color_command(&mut self, id: &str) -> Result<String, String> {
        use umbra_core::color_edit as ce;
        use umbra_core::color_graph::{ColorNodeKind, WindowShape};
        match id {
            "color.add_serial" => self.run_color_edit("Add Serial Node", |g, sel| {
                ce::add_serial(g, sel, ColorNodeKind::Corrector(Box::default())).map(Some)
            }),
            "color.add_serial_before" => self.run_color_edit("Add Serial Before", |g, sel| {
                ce::add_serial_before(g, sel).map(Some)
            }),
            "color.append_node" => {
                self.run_color_edit("Append Node", |g, _| ce::append_node(g).map(Some))
            }
            "color.add_parallel" => self.run_color_edit("Add Parallel Node", |g, sel| {
                ce::add_parallel_or_layer(g, sel, false).map(Some)
            }),
            "color.add_layer" => self.run_color_edit("Add Layer Node", |g, sel| {
                ce::add_parallel_or_layer(g, sel, true).map(Some)
            }),
            "color.add_outside" => {
                self.run_color_edit("Add Outside Node", |g, sel| ce::add_outside(g, sel).map(Some))
            }
            "color.add_splitter_combiner" => self
                .run_color_edit("Add Splitter/Combiner", |g, sel| {
                    ce::add_splitter_combiner(g, sel).map(Some)
                }),
            "color.add_serial_cpw" => {
                self.run_color_edit("Add Serial + Circle Window", |g, sel| {
                    ce::add_serial_window(
                        g,
                        sel,
                        WindowShape::Circle {
                            center: [0.5, 0.5],
                            size: [0.25, 0.25],
                            rotate_deg: 0.0,
                            soft_inside: 0.05,
                            soft_outside: 0.05,
                        },
                        "Circle",
                    )
                    .map(Some)
                })
            }
            "color.add_serial_lpw" => {
                self.run_color_edit("Add Serial + Linear Window", |g, sel| {
                    ce::add_serial_window(
                        g,
                        sel,
                        WindowShape::Linear {
                            center: [0.5, 0.5],
                            size: [0.4, 0.4],
                            rotate_deg: 0.0,
                            soft: [0.05; 4],
                        },
                        "Linear",
                    )
                    .map(Some)
                })
            }
            "color.add_serial_ppw" => {
                self.run_color_edit("Add Serial + Polygon Window", |g, sel| {
                    ce::add_serial_window(
                        g,
                        sel,
                        WindowShape::Polygon {
                            points: vec![[0.3, 0.3], [0.7, 0.3], [0.7, 0.7], [0.3, 0.7]],
                            soft_inside: 0.05,
                            soft_outside: 0.05,
                        },
                        "Polygon",
                    )
                    .map(Some)
                })
            }
            "color.add_serial_pcw" => self.run_color_edit("Add Serial + Curve Window", |g, sel| {
                ce::add_serial_window(
                    g,
                    sel,
                    WindowShape::Curve {
                        points: vec![
                            [[0.3, 0.5], [0.3, 0.35], [0.3, 0.65]],
                            [[0.7, 0.5], [0.7, 0.65], [0.7, 0.35]],
                        ],
                        soft_inside: 0.05,
                        soft_outside: 0.05,
                    },
                    "Curve",
                )
                .map(Some)
            }),
            "color.toggle_node" => self.run_color_edit("Toggle Node", |g, sel| {
                let _ = ce::toggle_node(g, sel)?;
                Ok(sel)
            }),
            "color.toggle_all_nodes" => self.run_color_edit("Toggle All Nodes", |g, sel| {
                let _ = ce::toggle_all_nodes(g);
                Ok(sel)
            }),
            "color.reset_node" => self.run_color_edit("Reset Node", |g, sel| {
                ce::reset_node(g, sel)?;
                Ok(sel)
            }),
            "color.prev_node" | "color.next_node" => {
                let delta = if id == "color.prev_node" { -1 } else { 1 };
                let Some(project) = self.current_project() else {
                    return Err("no project is open".to_owned());
                };
                let owner = self
                    .panel_content
                    .color
                    .active_owner(project)
                    .ok_or_else(|| "no clip selected".to_owned())?;
                if let Some(g) = ce::grade_graph(project, &owner) {
                    self.panel_content.color.selected_node =
                        ce::step_selected_node(g, self.panel_content.color.selected_node, delta);
                }
                Ok(id.to_owned())
            }
            "color.bypass_all" => {
                self.panel_content.color.bypass_all = !self.panel_content.color.bypass_all;
                Ok(id.to_owned())
            }
            "color.highlight" => {
                use crate::node_editor::HighlightViewMode;
                let vt = &mut self.panel_content.color.viewer_tools;
                vt.highlight = if vt.highlight == HighlightViewMode::GreyColor {
                    HighlightViewMode::Off
                } else {
                    HighlightViewMode::GreyColor
                };
                Ok(id.to_owned())
            }
            "color.highlight_bw" => {
                use crate::node_editor::HighlightViewMode;
                let vt = &mut self.panel_content.color.viewer_tools;
                vt.highlight = if vt.highlight == HighlightViewMode::BlackWhite {
                    HighlightViewMode::Off
                } else {
                    HighlightViewMode::BlackWhite
                };
                Ok(id.to_owned())
            }
            "color.grab_still" => {
                let Some(proj) = self.current_project() else {
                    return Err("no project open".to_owned());
                };
                let Some(owner) = self.panel_content.color.active_owner(proj) else {
                    return Err("no active clip or timeline to grab still from".to_owned());
                };
                let frame = self.panel_content.record.position;
                let n = self.panel_content.color.gallery.stills.len() + 1;
                let label = format!("Still {n:02}");
                let snap = umbra_core::gallery::GalleryStore::capture_snapshot(
                    proj, &owner, frame, &label,
                );
                let album = self
                    .panel_content
                    .color
                    .gallery
                    .albums
                    .get(self.panel_content.color.gallery_album)
                    .cloned()
                    .unwrap_or_else(|| "Stills 1".to_owned());
                let still = umbra_core::gallery::GalleryStill {
                    id: format!("still_{n:04}"),
                    label,
                    album,
                    frame,
                    exr_path: None,
                    ron_path: None,
                    snapshot: snap,
                };
                let idx = self.panel_content.color.gallery.push_still(still);
                self.panel_content.color.selected_still = Some(idx);
                self.panel_content.color.grab_still_pending = true;
                Ok(id.to_owned())
            }
            "color.split_wipe" => {
                let vt = &mut self.panel_content.color.viewer_tools;
                vt.wipe_enabled = !vt.wipe_enabled;
                Ok(id.to_owned())
            }
            "color.enhanced_viewer" => {
                let vt = &mut self.panel_content.color.viewer_tools;
                vt.enhanced_viewer = !vt.enhanced_viewer;
                Ok(id.to_owned())
            }
            "color.unmix" => {
                let vt = &mut self.panel_content.color.viewer_tools;
                vt.unmix = !vt.unmix;
                Ok(id.to_owned())
            }
            other => Err(format!("color command not implemented: {other}")),
        }
    }

    fn apply_node_editor_action(
        &mut self,
        action: crate::node_editor::NodeEditorAction,
    ) -> Result<(), String> {
        use crate::node_editor::NodeEditorAction;
        use umbra_core::color_edit as ce;
        use umbra_core::color_graph::ColorNodeKind;
        use umbra_core::timeline::CompositeMode;
        match action {
            NodeEditorAction::Command(cmd) => {
                let _ = self.dispatch_command(cmd);
                Ok(())
            }
            NodeEditorAction::ApplyStill { index, append } => {
                let Some(still) = self.panel_content.color.gallery.stills.get(index).cloned()
                else {
                    return Err("still index out of bounds".to_owned());
                };
                let mode = if append {
                    umbra_core::gallery::ApplyGradeMode::Append
                } else {
                    umbra_core::gallery::ApplyGradeMode::Replace
                };
                self.run_color_edit(
                    if append { "Append Still Grade" } else { "Apply Still Grade" },
                    |g, _| umbra_core::gallery::apply_grade_to_graph(g, &still.snapshot, mode),
                )
                .map(|_| ())
            }
            NodeEditorAction::WipeStill(index) => {
                if index >= self.panel_content.color.gallery.stills.len() {
                    return Err("still index out of bounds".to_owned());
                }
                self.panel_content.color.wipe_still_index = Some(index);
                self.panel_content.color.viewer_tools.wipe_enabled = true;
                Ok(())
            }
            NodeEditorAction::SelectClip(cid) => {
                self.panel_content.color.selected_clip = Some(cid);
                Ok(())
            }
            NodeEditorAction::SelectNode(nid) => {
                self.panel_content.color.selected_node = nid;
                Ok(())
            }
            NodeEditorAction::SetLevel(lvl) => {
                self.panel_content.color.level = lvl;
                self.panel_content.color.selected_node = None;
                Ok(())
            }
            NodeEditorAction::MoveNode { id, pos } => {
                if let Some((_, p)) = self.current_project.as_mut()
                    && let Some(owner) = self.panel_content.color.active_owner(p)
                {
                    let g = ce::ensure_grade_graph_mut(p, owner);
                    if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id) {
                        n.position = pos;
                    }
                }
                Ok(())
            }
            NodeEditorAction::Connect { from, to } => self
                .run_color_edit("Connect Nodes", |g, sel| {
                    ce::connect_ports(g, from, to)?;
                    Ok(sel)
                })
                .map(|_| ()),
            NodeEditorAction::DeleteNode(id) => self
                .run_color_edit("Delete Node", |g, _| {
                    ce::delete_node(g, id)?;
                    Ok(None)
                })
                .map(|_| ()),
            NodeEditorAction::SetLabel { id, label } => self
                .run_color_edit("Edit Node Label", |g, sel| {
                    if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id) {
                        n.label = label;
                    }
                    Ok(sel)
                })
                .map(|_| ()),
            NodeEditorAction::CleanupLayout => self
                .run_color_edit("Cleanup Node Graph", |g, sel| {
                    ce::cleanup_layout(g);
                    Ok(sel)
                })
                .map(|_| ()),
            NodeEditorAction::ResetAll => self
                .run_color_edit("Reset All Grades", |g, _| {
                    *g = umbra_core::color_graph::NodeGraph::default_clip_graph();
                    Ok(None)
                })
                .map(|_| ()),
            NodeEditorAction::UpdateCorrector { id, corrector } => self
                .run_color_edit("Adjust Primaries", |g, sel| {
                    if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id) {
                        match &mut n.kind {
                            ColorNodeKind::Corrector(c) => *c = corrector,
                            ColorNodeKind::Outside { corrector: c, .. } => *c = corrector,
                            _ => {}
                        }
                    }
                    Ok(sel)
                })
                .map(|_| ()),
            NodeEditorAction::AutoBalance => {
                let Some(picked) = self.viewer.picked else {
                    return Err(
                        "Auto Balance needs a rendered viewer frame (click a neutral pixel first)"
                            .to_owned(),
                    );
                };
                let [r, g, b, _] = picked.scene_linear;
                let r = r.max(1e-6);
                let g = g.max(1e-6);
                let b = b.max(1e-6);
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let gains =
                    [(y / r).clamp(0.1, 4.0), (y / g).clamp(0.1, 4.0), (y / b).clamp(0.1, 4.0)];
                self.run_color_edit("Auto Balance", |g, sel| {
                    if let Some(n) = g.nodes.iter_mut().find(|n| {
                        sel.is_none_or(|s| n.id == s)
                            && matches!(
                                n.kind,
                                ColorNodeKind::Corrector(_) | ColorNodeKind::Outside { .. }
                            )
                    }) {
                        let gain = match &mut n.kind {
                            ColorNodeKind::Corrector(c) => &mut c.primaries.gain,
                            ColorNodeKind::Outside { corrector, .. } => {
                                &mut corrector.primaries.gain
                            }
                            _ => return Ok(sel),
                        };
                        gain.r = gains[0];
                        gain.g = gains[1];
                        gain.b = gains[2];
                    }
                    Ok(sel)
                })
                .map(|_| ())
            }
            NodeEditorAction::AddNodeKind(kind) => {
                let k = match kind {
                    "parallel" => ColorNodeKind::ParallelMixer { inputs: 2 },
                    "layer" => ColorNodeKind::LayerMixer {
                        modes: vec![CompositeMode::Normal, CompositeMode::Normal],
                    },
                    "key" => ColorNodeKind::KeyMixer { ops: vec![], gains: vec![] },
                    "splitter" => ColorNodeKind::Splitter,
                    "combiner" => ColorNodeKind::Combiner,
                    _ => ColorNodeKind::Corrector(Box::default()),
                };
                self.run_color_edit("Add Node", |g, sel| ce::add_serial(g, sel, k).map(Some))
                    .map(|_| ())
            }
        }
    }

    /// Run one undoable Media Pool edit on the open project.
    fn run_pool_edit(
        &mut self,
        make: impl FnOnce(
            &umbra_core::project::MediaPool,
        ) -> umbra_core::CoreResult<umbra_core::media::PoolEdit>,
    ) -> Result<String, String> {
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let edit = make(&project.media_pool).map_err(|e| e.to_string())?;
        let label = umbra_core::command::Command::label(&edit);
        self.project_undo.execute(project, Box::new(edit)).map_err(|e| e.to_string())?;
        Ok(label)
    }

    /// Apply a Photo page change (M3-17): settings and colour tags are one undoable pool edit
    /// each (a slider drag is one step through the gesture group); Quick Export writes a file
    /// next to the still.
    fn apply_photo_action(
        &mut self,
        action: crate::photo_page::PhotoAction,
    ) -> Result<String, String> {
        use crate::photo_page::PhotoAction;
        match action {
            PhotoAction::Settings(s) => self.run_pool_edit(|pool| {
                umbra_core::media::PoolEdit::new("Photo adjustment", pool, |p| {
                    p.set_photo(s);
                    Ok(())
                })
            }),
            PhotoAction::Color(id, color) => self.run_pool_edit(|pool| {
                umbra_core::media::PoolEdit::new("Photo colour tag", pool, |p| {
                    if let Some(m) = p.items.iter_mut().find(|m| m.id == id) {
                        m.color = color;
                    }
                    Ok(())
                })
            }),
            PhotoAction::Export(id, preset) => {
                let backend =
                    self.photo_backend.clone().ok_or("Quick Export needs the renderer")?;
                let project = self.current_project().ok_or("no project is open")?;
                let item = project.media_pool.item(id).ok_or("still is not in the pool")?;
                let dir = std::path::Path::new(&item.path)
                    .parent()
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_default();
                let out = (backend.export)(project, id, preset, &dir)?;
                Ok(format!("Exported {}", out.display()))
            }
        }
    }

    /// Rebuild the Photo viewer project after a selection or edit, and the histogram once the
    /// mouse is up (the CPU grade of a large still is too slow to run every drag frame).
    fn update_photo_preview(&mut self, mouse_down: bool) {
        let rev = self.project_undo.revision();
        let Some(project) = self.current_project.as_ref().map(|(_, p)| p) else {
            self.photo_preview = None;
            return;
        };
        let Some(id) = self.panel_content.photo.selected else {
            self.photo_preview = None;
            self.panel_content.photo.histogram = None;
            return;
        };
        let key = (id, rev);
        if self.photo_preview.as_ref().map(|(k, _)| *k) != Some(key) {
            self.photo_preview = crate::photo_page::preview_project(project, id).map(|p| (key, p));
        }
        if !mouse_down
            && self.photo_hist_key != Some(key)
            && let Some(b) = &self.photo_backend
        {
            self.photo_hist_key = Some(key);
            self.panel_content.photo.histogram =
                (b.render)(project, id).ok().map(|(_, _, px)| crate::photo_page::histogram(&px));
        }
    }

    /// Apply a pool action from a panel (import, clip colour, metadata field).
    pub fn apply_pool_action(
        &mut self,
        action: crate::panel_content::PoolAction,
    ) -> Result<String, String> {
        use crate::panel_content::PoolAction;
        let bin = self.selected_bin();
        match action {
            PoolAction::Import(paths) => {
                let probe = self
                    .media_probe
                    .clone()
                    .ok_or("media import needs the FFmpeg probe (built without media backend)")?;
                let mut skipped = Vec::new();
                let probe_fn = |p: &std::path::Path| (probe.0)(p);
                let result = self.run_pool_edit(|pool| {
                    let (edit, plan) =
                        umbra_core::media::import_command(pool, &paths, bin, &probe_fn)?;
                    skipped = plan.skipped;
                    Ok(edit)
                });
                result.map(|label| {
                    if skipped.is_empty() {
                        label
                    } else {
                        format!("{label}; {} skipped", skipped.len())
                    }
                })
            }
            PoolAction::SetColor(color) => {
                let ids = self.panel_content.pool_selected.clone();
                self.run_pool_edit(|pool| umbra_core::media::clip_color_command(pool, &ids, color))
            }
            PoolAction::SetMetadata { id, key, value } => self.run_pool_edit(|pool| {
                umbra_core::media::set_user_metadata_command(pool, id, &key, &value)
            }),
        }
    }

    /// Record an undoable marker on the active timeline at `frame` and mirror marker positions to
    /// the record transport so `mark.prev_marker` / `mark.next_marker` stay synchronized.
    fn add_timeline_marker(&mut self, frame: i64) {
        if let Some((_, project)) = self.current_project.as_mut() {
            let already_present = umbra_core::edit::active_timeline(project)
                .ok()
                .is_some_and(|tl| tl.markers.iter().any(|m| m.frame == frame));
            if !already_present {
                let cmd = umbra_core::edit::TimelineEdit::on_active("Add Marker", project, |tl| {
                    let next_num = tl.markers.len() + 1;
                    let idx = tl.markers.partition_point(|m| m.frame < frame);
                    tl.markers.insert(
                        idx,
                        umbra_core::timeline::Marker {
                            frame,
                            duration: 1,
                            name: format!("Marker {next_num}"),
                            note: String::new(),
                            color: umbra_core::timeline::MarkerColor::Blue,
                        },
                    );
                    Ok(())
                });
                match cmd {
                    Ok(edit) => {
                        if let Err(e) = self.project_undo.execute(project, Box::new(edit)) {
                            self.last_command_status = Some((e.to_string(), true));
                        } else {
                            self.last_command_status = Some(("Add Marker".to_owned(), false));
                        }
                    }
                    Err(e) => self.last_command_status = Some((e.to_string(), true)),
                }
            }
            if let Ok(tl) = umbra_core::edit::active_timeline(project) {
                self.panel_content.record.markers = tl.markers.iter().map(|m| m.frame).collect();
            }
        } else {
            self.panel_content.record.add_marker_here();
        }
    }

    fn sync_record_markers_from_timeline(&mut self) {
        if let Some((_, project)) = self.current_project.as_ref()
            && let Ok(tl) = umbra_core::edit::active_timeline(project)
        {
            self.panel_content.record.markers = tl.markers.iter().map(|m| m.frame).collect();
        }
    }

    /// Source viewer transport and mark commands (EMAD 3.4, M3-02).
    fn run_transport_command(&mut self, id: &str) {
        use umbra_core::transport::ShuttleKey;
        let timeline_focus =
            matches!(self.focused_panel, Some(Panel::Timeline | Panel::TimelineViewer));
        if timeline_focus && matches!(id, "mark.prev_marker" | "mark.next_marker") {
            self.sync_record_markers_from_timeline();
        }
        if timeline_focus && id == "mark.add_marker" {
            let pos = self.panel_content.record.position;
            self.add_timeline_marker(pos);
            return;
        }
        let content = &mut self.panel_content;
        let t = if timeline_focus { &mut content.record } else { &mut content.source };
        match id {
            "transport.play_forward" => t.press(ShuttleKey::L),
            "transport.play_reverse" => t.press(ShuttleKey::J),
            "transport.stop" => t.press(ShuttleKey::K),
            "transport.toggle_play" => t.toggle_play(),
            "transport.prev_frame" => t.step(-1),
            "transport.next_frame" => t.step(1),
            "transport.prev_edit" => t.goto_edit(false),
            "transport.next_edit" => t.goto_edit(true),
            "mark.in" => t.mark_in_here(),
            "mark.out" => t.mark_out_here(),
            "mark.clear_in_out" => {
                t.mark_in = None;
                t.mark_out = None;
            }
            "mark.clear_in" => t.mark_in = None,
            "mark.clear_out" => t.mark_out = None,
            "mark.add_marker" => t.add_marker_here(),
            "mark.prev_marker" => {
                t.goto_marker(false);
            }
            "edit.snapping_toggle" => {
                content.timeline.snapping = !content.timeline.snapping;
            }
            "timeline.zoom_in" | "timeline.zoom_out" | "timeline.zoom_fit" => {
                let duration = self
                    .current_project
                    .as_ref()
                    .and_then(|(_, p)| umbra_core::edit::active_timeline(p).ok())
                    .map_or(0, umbra_core::timeline::Timeline::duration);
                let playhead = self.panel_content.record.position;
                self.panel_content.timeline.zoom(id, duration, playhead);
            }
            "mark.next_marker" => {
                t.goto_marker(true);
            }
            _ => {}
        }
        // Timeline marks live in the timeline (saved with the project).
        if timeline_focus
            && id.starts_with("mark.")
            && let Some((_, project)) = self.current_project.as_mut()
            && let Some(tl) = project
                .active_timeline
                .and_then(|a| project.timelines.iter_mut().find(|t| t.id == a))
        {
            tl.in_point = self.panel_content.record.mark_in;
            tl.out_point = self.panel_content.record.mark_out;
        }
    }

    /// Run one EMAD 4.3 trim on `clip` and its linked clips as one undo step.
    fn apply_trim(
        &mut self,
        op: crate::timeline_view::TrimOp,
        clip: umbra_core::ids::ClipId,
        delta: i64,
    ) -> Result<String, String> {
        use crate::timeline_view::TrimOp;
        use umbra_core::trim;
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let pool = &project.media_pool;
        let len = |c: &umbra_core::timeline::Clip| trim::pool_media_length(pool, c);
        let label = format!("{op:?} {delta:+}");
        let linked = self.panel_content.timeline.linked;
        let cmd = umbra_core::edit::TimelineEdit::on_active(label.clone(), project, |tl| {
            let ids = if linked { trim::linked(tl, clip) } else { vec![clip] };
            match op {
                TrimOp::Ripple(side) => trim::ripple_trim(tl, &ids, side, delta, &len),
                TrimOp::Roll => trim::roll(tl, &ids, delta, &len),
                TrimOp::Slip => trim::slip(tl, &ids, delta, &len),
                TrimOp::Slide => trim::slide(tl, &ids, delta, &len),
                TrimOp::Move => trim::nudge(tl, &ids, delta, &len),
            }
        })
        .map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok(label)
    }

    /// Apply one Inspector change (M3-13) to its clip in the active timeline at the record
    /// playhead: one undoable `ClipEdit` (a drag is one step through the M3-11 gesture group).
    pub fn apply_inspector(
        &mut self,
        action: &crate::inspector::InspectorAction,
    ) -> Result<String, String> {
        let clip = action.clip();
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
        let start = tl
            .video_tracks
            .iter()
            .chain(&tl.audio_tracks)
            .flat_map(|t| &t.clips)
            .find(|c| c.id == clip)
            .map(|c| c.range.start)
            .ok_or("the clip is not in the active timeline")?;
        let t = (self.panel_content.record.position - start) as f64;
        let label = crate::inspector::label(action);
        let cmd = umbra_core::params::ClipEdit::new(label.clone(), project, tl.id, clip, |c| {
            crate::inspector::apply(c, action, t)
        })
        .map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok(label)
    }

    /// Blade tool click or `edit.blade`: cut `clip` and its linked clips at `frame`.
    fn apply_blade(&mut self, clip: umbra_core::ids::ClipId, frame: i64) -> Result<String, String> {
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let linked = self.panel_content.timeline.linked;
        let cmd = umbra_core::edit::TimelineEdit::on_active("Blade", project, |tl| {
            let ids = if linked { umbra_core::trim::linked(tl, clip) } else { vec![clip] };
            umbra_core::trim::blade(tl, &ids, frame)
        })
        .map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok("Blade".to_owned())
    }

    /// The selected edit if its clip is still in the active timeline.
    fn selected_edit(&self) -> Option<crate::timeline_view::EditPoint> {
        let e = self.panel_content.timeline.edit_sel?;
        let project = self.current_project.as_ref().map(|(_, p)| p)?;
        let tl = umbra_core::edit::active_timeline(project).ok()?;
        tl.video_tracks
            .iter()
            .chain(&tl.audio_tracks)
            .any(|t| t.clips.iter().any(|c| c.id == e.clip))
            .then_some(e)
    }

    /// U on a selected edit [RM21 p.902]: outgoing half, then incoming half, then the whole edit
    /// (roll, kept on the outgoing clip's tail). An edge with no clip on the other side stays.
    fn cycle_edit_side(
        &self,
        e: crate::timeline_view::EditPoint,
    ) -> crate::timeline_view::EditPoint {
        use crate::timeline_view::EditPoint;
        use umbra_core::trim::TrimSide::{Head, Tail};
        let tl = self
            .current_project
            .as_ref()
            .and_then(|(_, p)| umbra_core::edit::active_timeline(p).ok());
        let Some((t, i)) = tl.and_then(|tl| {
            tl.video_tracks
                .iter()
                .chain(&tl.audio_tracks)
                .find_map(|t| t.clips.iter().position(|c| c.id == e.clip).map(|i| (t, i)))
        }) else {
            return e;
        };
        let c = &t.clips[i];
        let next = t.clips.get(i + 1).filter(|n| n.range.start == c.range.end());
        let prev = i.checked_sub(1).map(|j| &t.clips[j]).filter(|p| p.range.end() == c.range.start);
        match (e.roll, e.side) {
            (true, _) => EditPoint { side: Tail, roll: false, ..e },
            (false, Tail) => next.map_or(e, |n| EditPoint { clip: n.id, side: Head, roll: false }),
            (false, Head) => prev.map_or(e, |p| EditPoint { clip: p.id, side: Tail, roll: true }),
        }
    }

    /// Photo page shortcuts [RM21 p.580]: each tag, rating, transform or reset is one undoable
    /// Photo edit of the selected still; next and previous move through the filtered album.
    fn run_photo_command(&mut self, id: &str) -> Result<String, String> {
        use crate::photo_page::PhotoAction;
        let pool =
            self.current_project().map(|p| p.media_pool.clone()).ok_or("no project is open")?;
        let photo = &mut self.panel_content.photo;
        if matches!(id, "photo.next" | "photo.prev") {
            let album: Vec<_> =
                crate::photo_page::stills(&pool, &photo.filter).iter().map(|m| m.id).collect();
            let at = photo.selected.and_then(|s| album.iter().position(|x| *x == s));
            let to = match at {
                None => album.first(),
                Some(i) if id == "photo.next" => album.get(i + 1).or(album.get(i)),
                Some(i) => album.get(i.saturating_sub(1)),
            };
            photo.selected = to.copied();
            let item = to.and_then(|m| pool.item(*m)).ok_or("the album is empty")?;
            return Ok(item.name.clone());
        }
        let selected = photo.selected.ok_or("select a photo first")?;
        let mut s = pool.photo(selected);
        if let Some(n) = id.strip_prefix("photo.rating_").and_then(|d| d.parse::<u8>().ok()) {
            s.rating = n.min(5);
        }
        match id {
            "photo.good" => {
                s.flagged = !s.flagged;
                s.rejected &= !s.flagged;
            }
            "photo.reject" => {
                s.rejected = !s.rejected;
                s.flagged &= !s.rejected;
            }
            "photo.rotate_left" => s.rotate = (s.rotate + 3) % 4,
            "photo.rotate_right" => s.rotate = (s.rotate + 1) % 4,
            "photo.flip_h" => s.flip_h = !s.flip_h,
            "photo.flip_v" => s.flip_v = !s.flip_v,
            // Photo effects arrive in M6-09, so Remove and Reset All resets the same settings.
            "photo.reset" | "photo.reset_all" => {
                let neutral = umbra_core::project::PhotoSettings::default();
                s.rotate = neutral.rotate;
                s.flip_h = neutral.flip_h;
                s.flip_v = neutral.flip_v;
                s.crop = neutral.crop;
                s.grade = neutral.grade;
            }
            _ => {}
        }
        self.apply_photo_action(PhotoAction::Settings(s))
    }

    /// The selected edit, or the cut nearest the playhead on the patched video (else audio) track.
    fn current_edit(&self) -> Option<crate::timeline_view::EditPoint> {
        if let Some(e) = self.selected_edit() {
            return Some(e);
        }
        let view = &self.panel_content.timeline;
        let project = self.current_project.as_ref().map(|(_, p)| p)?;
        let tl = umbra_core::edit::active_timeline(project).ok()?;
        let track = view
            .patch_video
            .and_then(|i| tl.video_tracks.get(i))
            .or_else(|| view.patch_audio.and_then(|i| tl.audio_tracks.get(i)))?;
        let p = self.panel_content.record.position;
        let c = track.clips.iter().min_by_key(|c| (c.range.end() - p).abs())?;
        Some(crate::timeline_view::EditPoint {
            clip: c.id,
            side: umbra_core::trim::TrimSide::Tail,
            roll: false,
        })
    }

    /// Clip under the playhead on the patched video (else audio) track.
    fn clip_at_playhead(&self) -> Option<(umbra_core::ids::ClipId, umbra_core::time::FrameRange)> {
        let view = &self.panel_content.timeline;
        let project = self.current_project.as_ref().map(|(_, p)| p)?;
        let tl = umbra_core::edit::active_timeline(project).ok()?;
        let p = self.panel_content.record.position;
        let track = view
            .patch_video
            .and_then(|i| tl.video_tracks.get(i))
            .filter(|t| t.clip_at(p).is_some())
            .or_else(|| view.patch_audio.and_then(|i| tl.audio_tracks.get(i)))?;
        track.clip_at(p).map(|c| (c.id, c.range))
    }

    /// EMAD 4.4 blade, delete, lift, extract, clipboard and selection commands (M3-06).
    fn run_cut_command(&mut self, id: &str) -> Result<String, String> {
        use umbra_core::edit as e;
        let edit_sel = self.selected_edit();
        let playhead = self.panel_content.record.position;
        let view = &mut self.panel_content.timeline;
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let tl = e::active_timeline(project).map_err(|e| e.to_string())?;
        // The selection with linked clips (when linked selection is on), still in this timeline.
        let mut ids: Vec<umbra_core::ids::ClipId> = Vec::new();
        for id in &view.selected {
            let group = if view.linked { umbra_core::trim::linked(tl, *id) } else { vec![*id] };
            for g in group {
                if !ids.contains(&g) {
                    ids.push(g);
                }
            }
        }
        ids.retain(|id| {
            tl.video_tracks
                .iter()
                .chain(&tl.audio_tracks)
                .any(|t| t.clips.iter().any(|c| c.id == *id))
        });
        let range = tl.in_point.zip(tl.out_point).map(|(i, o)| (i, o + 1));
        let (label, cmd) = match id {
            "edit.link_toggle" => {
                view.linked = !view.linked;
                return Ok(format!("Linked selection {}", if view.linked { "on" } else { "off" }));
            }
            // The clip under the playhead and every clip to its right, on all tracks (Alt+Y) or on
            // the patched track (Y) [RM21 p.900].
            "edit.select_clips_forward" | "edit.select_clips_forward_track" => {
                let all = id == "edit.select_clips_forward";
                let (pv, pa) = (view.patch_video, view.patch_audio);
                let fwd = |t: &umbra_core::timeline::Track| {
                    t.clips
                        .iter()
                        .filter(|c| c.range.end() > playhead)
                        .map(|c| c.id)
                        .collect::<Vec<_>>()
                };
                let video =
                    tl.video_tracks.iter().enumerate().filter(|(i, _)| all || pv == Some(*i));
                let audio = tl
                    .audio_tracks
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| all || (pv.is_none() && pa == Some(*i)));
                view.selected = video.chain(audio).flat_map(|(_, t)| fwd(t)).collect();
                return Ok(format!("{} clips selected", view.selected.len()));
            }
            // Standard transition at the selected edit (its clip and linked clips), else at the
            // cut nearest the playhead on the auto-selected tracks (EMAD 4.4).
            "edit.add_transition" => {
                let all = || tl.video_tracks.iter().chain(&tl.audio_tracks);
                let (cut, only) = if let Some(ep) = edit_sel
                    && let Some(c) = all().flat_map(|t| &t.clips).find(|c| c.id == ep.clip)
                {
                    let cut = if ep.side == umbra_core::trim::TrimSide::Head {
                        c.range.start
                    } else {
                        c.range.end()
                    };
                    let group =
                        if view.linked { umbra_core::trim::linked(tl, c.id) } else { vec![c.id] };
                    (cut, Some(group))
                } else {
                    let cut = all()
                        .filter(|t| t.auto_select)
                        .flat_map(|t| &t.clips)
                        .flat_map(|c| [c.range.start, c.range.end()])
                        .min_by_key(|b| (b - playhead).abs())
                        .ok_or("no edit point on the timeline")?;
                    (cut, None)
                };
                let d = umbra_core::transition::default_duration(tl);
                let pool = &project.media_pool;
                (
                    "Add Transition",
                    e::TimelineEdit::on_active("Add Transition", project, |t| {
                        let media = |c: &umbra_core::timeline::Clip| {
                            umbra_core::trim::pool_media_length(pool, c)
                        };
                        let mut added = 0;
                        for tr in t.video_tracks.iter_mut().chain(t.audio_tracks.iter_mut()) {
                            let wanted = only.as_ref().map_or(tr.auto_select, |ids| {
                                tr.clips.iter().any(|c| ids.contains(&c.id))
                            });
                            let at_cut = tr
                                .clips
                                .iter()
                                .any(|c| c.range.start == cut || c.range.end() == cut);
                            if wanted && at_cut && !tr.locked {
                                umbra_core::transition::add_transition(
                                    tr,
                                    cut,
                                    d,
                                    umbra_core::timeline::Transition::CrossDissolve,
                                    &media,
                                )?;
                                added += 1;
                            }
                        }
                        if added == 0 {
                            return Err(umbra_core::error::CoreError::EditRejected(
                                "no edit point on the selected tracks".to_owned(),
                            ));
                        }
                        Ok(())
                    }),
                )
            }
            "edit.copy" => {
                view.clipboard = e::copy_clips(tl, &ids);
                return Ok(format!("{} clips copied", view.clipboard.len()));
            }
            "edit.blade" => (
                "Blade",
                e::TimelineEdit::on_active("Blade", project, |t| e::blade_at(t, &ids, playhead)),
            ),
            "edit.paste" => {
                let clips = view.clipboard.clone();
                (
                    "Paste",
                    e::TimelineEdit::on_active("Paste", project, |t| {
                        e::paste_clips(t, &clips, playhead)
                    }),
                )
            }
            "edit.paste_attributes" => {
                // Simplified Paste Attributes (EMAD 4.5): every Inspector attribute of the first
                // copied clip; the attribute-picker dialog is PAR-EDT-4.
                let Some((_, _, src)) = view.clipboard.first().cloned() else {
                    return Err("copy a clip first".to_owned());
                };
                if ids.is_empty() {
                    return Err("select a clip first".to_owned());
                }
                (
                    "Paste Attributes",
                    e::TimelineEdit::on_active("Paste Attributes", project, |t| {
                        for c in t
                            .video_tracks
                            .iter_mut()
                            .chain(t.audio_tracks.iter_mut())
                            .flat_map(|t| t.clips.iter_mut())
                            .filter(|c| ids.contains(&c.id))
                        {
                            c.transform = src.transform;
                            c.opacity = src.opacity;
                            c.composite = src.composite;
                            c.retime = src.retime;
                            c.speed = src.speed.clone();
                            c.gain_db = src.gain_db;
                            c.effects = src.effects.clone();
                            c.keyframes = src.keyframes.clone();
                        }
                        Ok(())
                    }),
                )
            }
            "clip.enable_toggle" => {
                if ids.is_empty() {
                    return Err("select a clip first".to_owned());
                }
                (
                    "Enable Clip",
                    e::TimelineEdit::on_active("Enable Clip", project, |t| {
                        for c in t
                            .video_tracks
                            .iter_mut()
                            .chain(t.audio_tracks.iter_mut())
                            .flat_map(|t| t.clips.iter_mut())
                        {
                            if ids.contains(&c.id) {
                                c.enabled = !c.enabled;
                            }
                        }
                        Ok(())
                    }),
                )
            }
            // Delete, ripple delete and cut act on the selection, else on the marked range.
            "edit.delete" | "edit.ripple_delete" | "edit.cut" if !ids.is_empty() => {
                if id == "edit.cut" {
                    view.clipboard = e::copy_clips(tl, &ids);
                }
                let ripple = id == "edit.ripple_delete";
                view.selected.clear();
                (
                    "Delete",
                    e::TimelineEdit::on_active("Delete", project, |t| {
                        e::delete_clips(t, &ids, ripple)
                    }),
                )
            }
            "edit.lift" | "edit.delete" | "edit.cut" => {
                let (s, o) = range.ok_or("select clips or mark an In and Out range")?;
                ("Lift", e::TimelineEdit::on_active("Lift", project, |t| e::lift_range(t, s, o)))
            }
            "edit.extract" | "edit.ripple_delete" => {
                let (s, o) = range.ok_or("select clips or mark an In and Out range")?;
                (
                    "Extract",
                    e::TimelineEdit::on_active("Extract", project, |t| e::extract_range(t, s, o)),
                )
            }
            _ => return Err(format!("{id} is not a timeline command")),
        };
        let cmd = cmd.map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok(label.to_owned())
    }

    /// EMAD 4.3 tool, trim and nudge commands (M3-05).
    fn run_trim_command(&mut self, id: &str) -> Result<String, String> {
        use crate::timeline_view::{NudgeMode, Tool, TrimOp};
        use umbra_core::trim::TrimSide;
        let view = &mut self.panel_content.timeline;
        match id {
            "edit.select_mode" => view.tool = Tool::Select,
            "edit.trim_mode" => view.tool = Tool::Trim,
            "edit.blade_mode" => view.tool = Tool::Blade,
            "edit.slip" | "edit.slide" => {
                view.tool = Tool::Trim;
                view.nudge_mode =
                    if id == "edit.slip" { NudgeMode::Slip } else { NudgeMode::Slide };
            }
            "edit.dynamic_trim" => {
                view.dynamic = !view.dynamic;
                view.dynamic_from = None;
            }
            "edit.roll" => {
                let e = self.current_edit().ok_or("no edit to select")?;
                self.panel_content.timeline.edit_sel = Some(self.cycle_edit_side(e));
            }
            "edit.nudge_left" | "edit.nudge_right" => {
                let delta = if id == "edit.nudge_left" { -1 } else { 1 };
                if let Some(e) = self.selected_edit() {
                    let op = if e.roll { TrimOp::Roll } else { TrimOp::Ripple(e.side) };
                    return self.apply_trim(op, e.clip, delta);
                }
                let view = &self.panel_content.timeline;
                let clip = *view.selected.first().ok_or("select a clip or an edit")?;
                let op = match view.nudge_mode {
                    NudgeMode::Move => TrimOp::Move,
                    NudgeMode::Slip => TrimOp::Slip,
                    NudgeMode::Slide => TrimOp::Slide,
                };
                return self.apply_trim(op, clip, delta);
            }
            "edit.extend_edit" => {
                let e = self.current_edit().ok_or("no edit to extend")?;
                let project = self.current_project.as_ref().map(|(_, p)| p).ok_or("no project")?;
                let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
                let range = tl
                    .video_tracks
                    .iter()
                    .chain(&tl.audio_tracks)
                    .flat_map(|t| &t.clips)
                    .find(|c| c.id == e.clip)
                    .map(|c| c.range)
                    .ok_or("edit clip is gone")?;
                let at = if e.side == TrimSide::Head { range.start } else { range.end() };
                let delta = self.panel_content.record.position - at;
                let op = if e.roll { TrimOp::Roll } else { TrimOp::Ripple(e.side) };
                return self.apply_trim(op, e.clip, delta);
            }
            "edit.ripple_trim_start" | "edit.ripple_trim_end" => {
                let (clip, range) = self.clip_at_playhead().ok_or("no clip under the playhead")?;
                let p = self.panel_content.record.position;
                return if id == "edit.ripple_trim_start" {
                    let r = self.apply_trim(TrimOp::Ripple(TrimSide::Head), clip, p - range.start);
                    // The clip keeps its start, so the frame that was under the playhead is there now.
                    if r.is_ok() {
                        self.panel_content.record.position = range.start;
                    }
                    r
                } else {
                    self.apply_trim(TrimOp::Ripple(TrimSide::Tail), clip, p - range.end())
                };
            }
            _ => return Err(format!("{id} is not a trim command")),
        }
        Ok(id.to_owned())
    }

    /// Cut page commands and the Titles / Generators library items (M3-16, EMAD 4.9). Edits use
    /// the insert mode to filter the patched tracks and go through `umbra_core::edit`.
    fn run_cut_page_command(&mut self, id: &str) -> Result<String, String> {
        use crate::cut_page::InsertMode;
        use umbra_core::edit::{EditKind, EditSource, EditTarget, TimelineEdit};
        use umbra_core::timeline::{ClipSource, Generator};
        let cut = &mut self.panel_content.cut;
        match id {
            "cut.insert_video_audio" | "cut.insert_video" | "cut.insert_audio" => {
                cut.insert_mode = match id {
                    "cut.insert_video" => InsertMode::Video,
                    "cut.insert_audio" => InsertMode::Audio,
                    _ => InsertMode::VideoAudio,
                };
                return Ok(format!("Insert mode {:?}", cut.insert_mode));
            }
            "cut.multiview" => {
                cut.multiview = !cut.multiview;
                return Ok(format!("Multiview {}", if cut.multiview { "on" } else { "off" }));
            }
            "cut.source_tape" => {
                cut.source_tape = !cut.source_tape;
                let on = cut.source_tape;
                if on {
                    self.load_source_tape_frame()?;
                }
                return Ok(format!("Source Tape {}", if on { "on" } else { "off" }));
            }
            _ => {}
        }
        let rate = self
            .current_project()
            .and_then(|p| umbra_core::edit::active_timeline(p).ok())
            .map_or(24, |t| t.frame_rate.as_f64().round() as i64);
        let generator = match id {
            "edit.add_title" => Some((
                "Text",
                Generator::Text {
                    text: "Title".into(),
                    font: "Open Sans SemiBold".into(),
                    size_px: 72.0,
                    rgba: [1.0; 4],
                    style: umbra_core::timeline::TextStyle::default(),
                },
            )),
            "edit.add_solid" => {
                Some(("Solid Color", Generator::Solid { rgba: [0.5, 0.5, 0.5, 1.0] }))
            }
            _ => None,
        };
        // Library items: five seconds on the track above V1 at the playhead (Resolve default).
        let library = generator.is_some();
        let src = match generator {
            Some((name, g)) => EditSource {
                source: ClipSource::Generator(g),
                name: name.into(),
                media_frames: None,
                mark_in: Some(0),
                mark_out: Some(rate * 5 - 1),
                playhead: 0,
                has_video: true,
                has_audio: false,
                timecode: 0,
            },
            None => self.edit_source()?,
        };
        let view = &self.panel_content.timeline;
        let (v, a) = if library {
            (Some(0), None)
        } else {
            self.panel_content.cut.insert_mode.patch(view.patch_video, view.patch_audio)
        };
        let playhead = self.panel_content.record.position;
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
        let tgt = EditTarget {
            mark_in: tl.in_point.filter(|_| !library),
            mark_out: tl.out_point.filter(|_| !library),
            playhead,
            video_track: v,
            audio_track: a,
        };
        let edit = |kind| umbra_core::edit::edit_command(project, kind, &src, &tgt);
        let cmd = match id {
            "cut.smart_insert" => edit(EditKind::SmartInsert),
            "cut.append" => edit(EditKind::Append),
            "cut.ripple_overwrite" => edit(EditKind::RippleOverwrite),
            "cut.close_up" => edit(EditKind::CloseUp),
            "cut.place_on_top" => {
                let t = umbra_core::edit::cut_place_on_top_target(tl, &tgt);
                umbra_core::edit::edit_command(project, EditKind::PlaceOnTop, &src, &t)
            }
            "cut.source_overwrite" => {
                let pool = &project.media_pool;
                let tc = |s: &ClipSource| match s {
                    ClipSource::Media(m) => pool.item(*m).map(|m| m.metadata.start_timecode_frame),
                    _ => None,
                };
                TimelineEdit::on_active("Source Overwrite", project, |tl| {
                    umbra_core::edit::source_overwrite(tl, &src, &tgt, tc)
                })
            }
            _ => edit(EditKind::PlaceOnTop),
        }
        .map_err(|e| e.to_string())?;
        let label = umbra_core::command::Command::label(&cmd);
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok(label)
    }

    /// Source Tape (RM21 p.696): load the bin clip under the tape position into the source
    /// viewer at the matching frame.
    pub fn load_source_tape_frame(&mut self) -> Result<(), String> {
        let pool =
            self.current_project().map(|p| p.media_pool.clone()).ok_or("no project is open")?;
        let c = &self.panel_content;
        let clips =
            crate::panel_content::visible_clips(&pool, c.pool_bin.as_deref(), &c.pool_search);
        let tape = crate::cut_page::source_tape(&clips);
        let (id, frame) = crate::cut_page::tape_locate(&tape, c.cut.tape_position)
            .ok_or("the bin has no clips for the Source Tape")?;
        self.panel_content.pool_selected = vec![id];
        self.panel_content.sync_source_clip(Some(&pool));
        self.panel_content.source.seek(frame);
        Ok(())
    }

    /// Source side of an edit: the clip loaded in the source viewer with its marks.
    fn edit_source(&self) -> Result<umbra_core::edit::EditSource, String> {
        use umbra_core::project::MediaKind;
        let pool = self.current_project.as_ref().map(|(_, p)| &p.media_pool);
        let id = self.panel_content.source_clip.ok_or("load a clip in the source viewer first")?;
        let m = pool.and_then(|p| p.item(id)).ok_or("source clip is not in the media pool")?;
        let t = &self.panel_content.source;
        let any_length = matches!(m.kind, MediaKind::Image | MediaKind::Vector);
        Ok(umbra_core::edit::EditSource {
            source: umbra_core::timeline::ClipSource::Media(id),
            name: m.name.clone(),
            media_frames: (!any_length).then_some(m.metadata.duration_frames),
            mark_in: t.mark_in,
            mark_out: t.mark_out,
            playhead: t.position,
            has_video: m.kind != MediaKind::Audio,
            has_audio: m.metadata.audio_channels > 0 || m.kind == MediaKind::Audio,
            timecode: m.metadata.start_timecode_frame,
        })
    }

    /// EMAD 4.2 edits, selection and auto-select (M3-04); one undo step per edit.
    fn run_edit_command(&mut self, id: &str) -> Result<String, String> {
        use umbra_core::edit::{EditKind, EditTarget, TimelineEdit};
        let kind = match id {
            "edit.insert" => Some(EditKind::Insert),
            "edit.overwrite" => Some(EditKind::Overwrite),
            "edit.replace" => Some(EditKind::Replace),
            "edit.place_on_top" => Some(EditKind::PlaceOnTop),
            "edit.append" => Some(EditKind::Append),
            "edit.fit_to_fill" => Some(EditKind::FitToFill),
            "edit.ripple_overwrite" => Some(EditKind::RippleOverwrite),
            _ => None,
        };
        let src = if kind.is_some() { Some(self.edit_source()?) } else { None };
        let view = &mut self.panel_content.timeline;
        let playhead = self.panel_content.record.position;
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
        let cmd = match (kind, src) {
            (Some(kind), Some(src)) => {
                let tgt = EditTarget {
                    mark_in: tl.in_point,
                    mark_out: tl.out_point,
                    playhead,
                    video_track: view.patch_video,
                    audio_track: view.patch_audio,
                };
                umbra_core::edit::edit_command(project, kind, &src, &tgt)
            }
            _ if id == "edit.select_all" => {
                view.selected = tl
                    .video_tracks
                    .iter()
                    .chain(&tl.audio_tracks)
                    .flat_map(|t| t.clips.iter().map(|c| c.id))
                    .collect();
                return Ok(format!("{} clips selected", view.selected.len()));
            }
            _ if id == "edit.deselect_all" => {
                view.selected.clear();
                view.edit_sel = None;
                return Ok("Deselect All".to_owned());
            }
            // shortcut: toggles the patched destination tracks only; per-track header buttons
            // come with the M3-16 track header controls.
            _ => {
                let (v, a) = (view.patch_video, view.patch_audio);
                TimelineEdit::on_active("Auto Select", project, |tl| {
                    if let Some(t) = v.and_then(|i| tl.video_tracks.get_mut(i)) {
                        t.auto_select = !t.auto_select;
                    }
                    if let Some(t) = a.and_then(|i| tl.audio_tracks.get_mut(i)) {
                        t.auto_select = !t.auto_select;
                    }
                    Ok(())
                })
            }
        }
        .map_err(|e| e.to_string())?;
        let label = umbra_core::command::Command::label(&cmd);
        self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
        Ok(label)
    }

    /// Handlers of the Media page commands and project undo/redo (M3-01).
    fn run_media_command(&mut self, id: &str) -> Result<String, String> {
        match id {
            "app.import_media" => {
                let targets = self.panel_content.import_targets();
                if targets.is_empty() {
                    return Err("Select files or a folder in Media Storage to import".to_owned());
                }
                self.apply_pool_action(crate::panel_content::PoolAction::Import(targets))
            }
            "media.new_bin" => {
                self.run_pool_edit(|pool| umbra_core::media::new_bin_command(pool, "Bin", None))
            }
            "clip.color" => {
                if self.panel_content.pool_selected.is_empty() {
                    return Err("Select clips in the Media Pool first".to_owned());
                }
                let color =
                    self.panel_content.clip_color.or(Some(umbra_core::project::ClipColor::Orange));
                self.apply_pool_action(crate::panel_content::PoolAction::SetColor(color))
            }
            "media.relink" => {
                let Some(dir) = self.panel_content.storage_selected.clone() else {
                    return Err("Select the folder to search in Media Storage".to_owned());
                };
                let cache = umbra_core::cache::CacheLayout::new(
                    crate::commands::default_user_data_dir().join("cache"),
                );
                let mut report = umbra_core::cache::RelinkReport::default();
                let r = self.run_pool_edit(|pool| {
                    let (edit, rep) =
                        umbra_core::media::relink_command(pool, &[dir.as_path()], &cache)?;
                    report = rep;
                    Ok(edit)
                });
                r.map(|_| {
                    format!(
                        "Relinked {} clip(s), {} still offline",
                        report.relinked_items.len(),
                        report.still_offline.len()
                    )
                })
            }
            "app.import_timeline" => {
                use umbra_core::interchange::{Format, ImportTimeline};
                let file = self.panel_content.storage_selected.clone().filter(|p| p.is_file());
                let Some((file, format)) = file.and_then(|f| Format::for_path(&f).map(|k| (f, k)))
                else {
                    return Err("Select an .otio, .edl or .fcpxml file in Media Storage".to_owned());
                };
                let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                let name = file.file_stem().map_or("Timeline".into(), |s| s.to_string_lossy());
                let Some((_, project)) = self.current_project.as_mut() else {
                    return Err("no project is open".to_owned());
                };
                let (cmd, report) = ImportTimeline::new(project, &text, format, &name)
                    .map_err(|e| e.to_string())?;
                let label = umbra_core::command::Command::label(&cmd);
                self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
                if !report.unsupported.is_empty() {
                    self.interchange_report = Some((label.clone(), report.unsupported));
                }
                Ok(label)
            }
            "app.export_timeline" => {
                use umbra_core::interchange::{Format, export};
                let dir = self.panel_content.storage_selected.clone().map(|p| {
                    if p.is_dir() { p } else { p.parent().map(Path::to_path_buf).unwrap_or(p) }
                });
                let Some(dir) = dir else {
                    return Err("Select the destination folder in Media Storage".to_owned());
                };
                let project =
                    self.current_project.as_ref().map(|(_, p)| p).ok_or("no project is open")?;
                let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
                let mut lost = Vec::new();
                for format in Format::ALL {
                    let (text, report) =
                        export(project, tl.id, format).map_err(|e| e.to_string())?;
                    let file = dir.join(format!("{}.{}", tl.name, format.extension()));
                    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
                    lost.extend(report.unsupported);
                }
                let label = format!("Exported {} as OTIO, EDL and FCPXML", tl.name);
                if !lost.is_empty() {
                    self.interchange_report = Some((label.clone(), lost));
                }
                Ok(label)
            }
            "edit.retime_controls" => {
                let on = !self.panel_content.timeline.retime_controls;
                self.panel_content.timeline.retime_controls = on;
                Ok(format!("Retime controls {}", if on { "on" } else { "off" }))
            }
            "clip.change_speed" => {
                let project =
                    self.current_project.as_ref().map(|(_, p)| p).ok_or("no project is open")?;
                let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
                let first = self.panel_content.timeline.selected.first().and_then(|id| {
                    tl.video_tracks
                        .iter()
                        .chain(&tl.audio_tracks)
                        .flat_map(|t| &t.clips)
                        .find(|c| c.id == *id)
                });
                let Some(c) = first else {
                    return Err("select a clip first".to_owned());
                };
                let speed = umbra_core::retime::segments(c).first().map_or(1.0, |s| s.2);
                self.change_speed = Some(((speed.abs() * 100.0) as f32, speed < 0.0));
                Ok("Change Clip Speed".to_owned())
            }
            "timeline.new_timeline" => {
                let Some((_, project)) = self.current_project.as_mut() else {
                    return Err("no project is open".to_owned());
                };
                let cmd = umbra_core::edit::NewTimeline::new(project);
                let label = umbra_core::command::Command::label(&cmd);
                self.project_undo.execute(project, Box::new(cmd)).map_err(|e| e.to_string())?;
                Ok(label)
            }
            "timeline.settings" => {
                let project =
                    self.current_project.as_ref().map(|(_, p)| p).ok_or("no project is open")?;
                let tl = umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?;
                let tc = umbra_core::time::timecode(tl.start_timecode_frame, tl.frame_rate);
                self.timeline_settings = Some((tl.name.clone(), tc));
                Ok("Timeline Settings".to_owned())
            }
            "app.undo" | "app.redo" => {
                let Some((_, project)) = self.current_project.as_mut() else {
                    return Err("no project is open".to_owned());
                };
                let r = if id == "app.undo" {
                    self.project_undo.undo(project)
                } else {
                    self.project_undo.redo(project)
                };
                r.map(|label| format!("{} {label}", if id == "app.undo" { "Undo" } else { "Redo" }))
                    .map_err(|e| e.to_string())
            }
            _ => Err(format!("{id} has no media handler")),
        }
    }

    /// Bin that new clips go into: the selected manual bin, else Master.
    fn selected_bin(&self) -> umbra_core::ids::BinId {
        let key = self.panel_content.pool_bin.as_deref();
        self.current_project
            .as_ref()
            .and_then(|(_, p)| {
                p.media_pool.bins.iter().find(|b| {
                    b.smart_rules.is_none() && Some(format!("{:?}", b.id).as_str()) == key
                })
            })
            .map_or(umbra_core::media::MASTER_BIN, |b| b.id)
    }

    /// Open a new unsaved project outside the project library (scripts, `EMAD 12.5`).
    pub fn open_unsaved_project(&mut self, name: &str) {
        self.project_title = name.to_owned();
        self.current_project = Some((String::new(), umbra_core::project::Project::new(name)));
        self.project_undo = umbra_core::command::UndoStack::new(PROJECT_UNDO_LIMIT);
        self.audio.epoch += 1;
        self.autosave = Autosave::default();
        self.panel_content.pool_selected.clear();
    }

    /// Undo history labels of the open project, oldest first.
    #[must_use]
    pub fn project_history(&self) -> Vec<String> {
        self.project_undo.history().into_iter().map(str::to_owned).collect()
    }

    /// Text of the last command status line (a result label or an error).
    #[must_use]
    pub fn last_command_status(&self) -> Option<&str> {
        self.last_command_status.as_ref().map(|(s, _)| s.as_str())
    }

    /// Apply one Project Manager gesture (also the scripting entry point, `EMAD 2.5`).
    pub fn apply_project_manager_action(
        &mut self,
        action: PmAction,
    ) -> Result<(), umbra_core::CoreError> {
        let Some(lib) = self.project_library.as_mut() else {
            return Err(umbra_core::CoreError::NotFound("project library".to_owned()));
        };
        if let PmOutcome::Opened { key, project } = self.project_manager.apply(lib, action)? {
            self.project_title.clone_from(&project.name);
            self.current_project = Some((key, *project));
            self.project_undo = umbra_core::command::UndoStack::new(PROJECT_UNDO_LIMIT);
            self.audio.epoch += 1;
            self.autosave = Autosave::default();
            if let Some((key, _)) = &self.current_project
                && let Ok(path) = lib.project_path(key)
            {
                self.autosave.offer = umbra_core::autosave::latest(&path);
            }
            self.panel_content.pool_selected.clear();
            self.project_manager_open = false;
        } else if let Some((key, project)) = self.current_project.as_mut() {
            // Keep the loaded document's name in step with a rename in the library.
            if let Ok(entry) = lib.entry(key)
                && entry.name != project.name
            {
                project.name.clone_from(&entry.name);
                self.project_title.clone_from(&entry.name);
            }
        }
        Ok(())
    }

    fn save_current_project(&mut self) -> Result<(), umbra_core::CoreError> {
        let (Some(lib), Some((key, project))) =
            (self.project_library.as_mut(), self.current_project.as_ref())
        else {
            return Err(umbra_core::CoreError::NotFound("loaded project".to_owned()));
        };
        lib.save_project(key, project)?;
        // Autosaves hold unsaved changes only (umbra_core::autosave): a save clears them.
        self.flush_autosave();
        if let Some(lib) = self.project_library.as_ref()
            && let Some((key, _)) = self.current_project.as_ref()
        {
            umbra_core::autosave::clear(&lib.project_path(key)?)?;
        }
        self.autosave.revision = self.project_undo.revision();
        self.autosave.since = 0.0;
        Ok(())
    }

    /// The project file of the open project.
    fn current_project_file(&self) -> Option<std::path::PathBuf> {
        let lib = self.project_library.as_ref()?;
        lib.project_path(&self.current_project.as_ref()?.0).ok()
    }

    /// One UI frame of the autosave timer (`dt` seconds): every Preferences interval, when the
    /// project changed since the last write, a snapshot is written on a T6 thread (ARCH 5.3).
    pub fn tick_autosave(&mut self, dt: f64) {
        if let Some(h) = self.autosave.pending.take_if(|h| h.is_finished()) {
            match h.join() {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => {
                    self.last_command_status = Some((format!("Autosave failed: {e}"), true))
                }
                Err(_) => self.last_command_status = Some(("Autosave failed".to_owned(), true)),
            }
        }
        let ps = &self.prefs_dialog.committed().user.project_save_load;
        let (enabled, interval, copies) =
            (ps.autosave, f64::from(ps.autosave_interval_min) * 60.0, ps.autosave_copies as usize);
        self.autosave.since += dt;
        if !enabled
            || self.autosave.since < interval
            || self.autosave.pending.is_some()
            || self.autosave.offer.is_some()
            || self.autosave.revision == self.project_undo.revision()
        {
            return;
        }
        let (Some(file), Some((_, project))) =
            (self.current_project_file(), self.current_project.as_ref())
        else {
            return;
        };
        let snapshot = project.clone();
        self.autosave.since = 0.0;
        self.autosave.revision = self.project_undo.revision();
        self.autosave.pending = std::thread::Builder::new()
            .name("umbra-t6-autosave".into())
            .spawn(move || umbra_core::autosave::write(&file, &snapshot, copies))
            .ok();
    }

    /// Wait for an autosave being written (tests, save, exit).
    pub fn flush_autosave(&mut self) {
        if let Some(h) = self.autosave.pending.take() {
            let _ = h.join();
        }
    }

    /// Newest autosave offered for recovery at open, if any.
    #[must_use]
    pub fn recovery_offer(&self) -> Option<&std::path::Path> {
        self.autosave.offer.as_deref()
    }

    /// Answer the recovery prompt: `recover` loads the newest autosave as the open project
    /// (unsaved, so the next save writes it); declining deletes the autosaves.
    pub fn answer_recovery(&mut self, recover: bool) -> Result<(), umbra_core::CoreError> {
        let Some(path) = self.autosave.offer.take() else {
            return Ok(());
        };
        if recover {
            let p = umbra_core::io::load(&path)?;
            if let Some((_, project)) = self.current_project.as_mut() {
                self.project_title.clone_from(&p.name);
                *project = p;
                // A fresh revision makes the recovered state unsaved for the autosave timer.
                self.autosave.revision = u64::MAX;
                self.audio.epoch += 1;
            }
            return Ok(());
        }
        match self.current_project_file() {
            Some(file) => umbra_core::autosave::clear(&file),
            None => Ok(()),
        }
    }

    fn draw_recovery_prompt(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut answer = None;
        ui.window("Recover Project###recover_autosave")
            .size([440.0 * metrics.dpi_scale, 150.0 * metrics.dpi_scale], Condition::Appearing)
            .flags(WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                ui.text_wrapped(
                    "This project has changes that were not saved (the application closed \
                     without saving). Recover the latest autosave?",
                );
                ui.spacing();
                if ui.button("Recover") {
                    answer = Some(true);
                }
                ui.same_line();
                if ui.button("Discard") {
                    answer = Some(false);
                }
            });
        if let Some(a) = answer
            && let Err(e) = self.answer_recovery(a)
        {
            self.last_command_status = Some((format!("Recovery failed: {e}"), true));
        }
    }

    /// What an import or export could not carry (EMAD 9: never silent).
    fn draw_interchange_report(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let Some((title, lines)) = self.interchange_report.as_ref() else { return };
        let mut close = false;
        ui.window(format!("{title}###interchange_report"))
            .size([520.0 * metrics.dpi_scale, 260.0 * metrics.dpi_scale], Condition::Appearing)
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                ui.text_wrapped("Not carried by the format:");
                for l in lines {
                    ui.bullet_text(l);
                }
                ui.spacing();
                close = ui.button("OK");
            });
        if close {
            self.interchange_report = None;
        }
    }

    fn draw_project_manager(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let Some(lib) = self.project_library.as_ref() else {
            self.project_manager_open = false;
            return;
        };
        let can_close = self.current_project.is_some();
        let mut open = true;
        let actions = self.project_manager.draw(ui, lib, metrics.dpi_scale, can_close, &mut open);
        if !open {
            self.project_manager_open = false;
        }
        for action in actions {
            let _ = self.apply_project_manager_action(action);
        }
    }

    /// Configure workspace preset directories and theme directory (`<data>/workspaces/`, `<assets>`).
    pub fn configure_workspaces(
        &mut self,
        workspaces_dir: Option<PathBuf>,
        user_workspaces_dir: Option<PathBuf>,
        themes_dir: Option<PathBuf>,
    ) {
        self.workspaces_dir = workspaces_dir;
        self.user_workspaces_dir = user_workspaces_dir;
        self.themes_dir = themes_dir;
    }

    /// Update the known host monitor layout and re-resolve non-moved OS windows onto primary
    /// when a configured monitor index is absent (`EMAD 12.1`).
    pub fn set_monitors(&mut self, monitors: Vec<MonitorBounds>) {
        if monitors.is_empty() {
            return;
        }
        self.monitors = monitors;
        for state in self.torn_off.values_mut().chain(self.floating_panels.values_mut()) {
            if !state.user_moved {
                let resolved = resolve_monitor_rect(
                    state.logical_monitor,
                    state.logical_rect,
                    state.maximized,
                    &self.monitors,
                );
                state.desktop_pos = resolved.desktop_pos;
                state.size = resolved.size;
                state.used_fallback = resolved.used_fallback;
                state.needs_undock = true;
            }
        }
    }

    /// Record interactive main-window bounds changes from the host window.
    pub fn record_main_window_geometry(&mut self, pos: [f32; 2], size: [f32; 2], maximized: bool) {
        self.main_window_rect = [pos[0], pos[1], size[0], size[1]];
        self.main_window_maximized = maximized;
        self.main_window_user_moved = true;
    }

    #[must_use]
    pub const fn theme(&self) -> &Theme {
        &self.theme
    }

    #[must_use]
    pub const fn viewer(&self) -> &ViewerState {
        &self.viewer
    }

    pub fn viewer_mut(&mut self) -> &mut ViewerState {
        &mut self.viewer
    }

    /// Update hardware diagnostics shown in Preferences > Hardware (`M1-13`, `GV-6..GV-9`).
    pub fn set_hardware_status(&mut self, status: HardwareStatusSnapshot) {
        self.hardware_status = status;
    }

    /// Update the Help > Memory panel (the app refreshes it while [`Self::memory_panel_open`]).
    pub fn set_memory_snapshot(&mut self, snapshot: MemoryPanelSnapshot) {
        self.memory_snapshot = snapshot;
    }

    /// True while Help > Memory is shown.
    #[must_use]
    pub const fn memory_panel_open(&self) -> bool {
        self.memory_open
    }

    /// Open or close Help > Memory (menu item and smoke tests).
    pub fn set_memory_panel_open(&mut self, open: bool) {
        self.memory_open = open;
    }

    /// Synchronise selected backend & adapter selector string (`auto`, `warp`, index, name).
    pub fn set_hardware_selection(
        &mut self,
        backend: HardwareBackendChoice,
        selector: impl Into<String>,
    ) {
        self.hardware_selected_backend = backend;
        self.hardware_selected_selector = selector.into();
    }

    /// Open Preferences directly on the Hardware tab.
    pub fn open_preferences_hardware(&mut self) {
        self.preferences_open = true;
        self.preferences_tab = 0;
        self.preferences_category = 0;
    }

    /// Consume a pending hardware switch request submitted from Preferences > Hardware.
    #[must_use]
    pub fn take_hardware_apply_request(&mut self) -> Option<HardwareApplyRequest> {
        self.pending_hardware_apply.take()
    }

    /// Current active hardware status snapshot.
    #[must_use]
    pub fn hardware_status(&self) -> &HardwareStatusSnapshot {
        &self.hardware_status
    }

    /// Update probed Deliver encoder capabilities for the active GPU adapter (`M2-11`, `EMAD §7.5`).
    pub fn set_deliver_probe_snapshot(&mut self, probe: DeliverAdapterProbeSnapshot) {
        self.deliver_probe = probe;
    }

    /// Current Deliver adapter codec probe snapshot.
    #[must_use]
    pub fn deliver_probe_snapshot(&self) -> &DeliverAdapterProbeSnapshot {
        &self.deliver_probe
    }

    /// Current Deliver Render Settings configuration.
    #[must_use]
    pub fn deliver_settings(&self) -> &DeliverRenderSettings {
        &self.deliver_settings
    }

    /// Mutable access to Deliver Render Settings (for host job submission and tests).
    pub fn deliver_settings_mut(&mut self) -> &mut DeliverRenderSettings {
        &mut self.deliver_settings
    }

    #[must_use]
    pub const fn active_workspace_preset(&self) -> &WorkspacePreset {
        &self.preset
    }

    #[must_use]
    pub fn used_missing_monitor_fallback(&self) -> bool {
        self.torn_off.values().any(|s| s.used_fallback)
            || self.floating_panels.values().any(|s| s.used_fallback)
    }

    #[must_use]
    pub fn monitors(&self) -> &[MonitorBounds] {
        &self.monitors
    }

    /// Apply `preset` to all six dock trees, torn-off page windows, floating windows, keymap,
    /// and theme density (`M1-11`).
    pub fn apply_workspace_preset(&mut self, preset: WorkspacePreset) -> Result<(), ShellError> {
        let compiled = Self::compile_preset_state(&preset, &self.window_keys, &self.monitors)?;
        self.torn_off = compiled.torn_off;
        self.floating_panels = compiled.floating_panels;
        self.live_dock_trees = compiled.live_dock_trees;
        self.dock_layouts = compiled.dock_layouts;
        self.dock_apply = [DockLayoutApply::Replace; Page::ALL.len()];
        self.saved_dock_ids.clear();
        self.last_observations.clear();
        self.last_floating_observations.clear();
        self.main_window_rect = [
            preset.main.rect[0] as f32,
            preset.main.rect[1] as f32,
            preset.main.rect[2] as f32,
            preset.main.rect[3] as f32,
        ];
        self.main_window_maximized = preset.main.maximized;
        self.main_window_user_moved = false;

        if let Ok(km_id) = KeymapPresetId::from_name(&preset.keymap) {
            self.set_keymap_preset(km_id);
        }
        if preset.theme != self.theme_id {
            let loaded_theme = if let Some(ref dir) = self.themes_dir {
                Theme::load(dir, &preset.theme).or_else(|_| Theme::builtin(&preset.theme))
            } else {
                Theme::builtin(&preset.theme)
            };
            if let Ok(t) = loaded_theme {
                self.theme_id = slugify_preset_name(&t.name);
                self.theme = t;
            }
        }
        self.preset = preset;
        Ok(())
    }

    /// Load a workspace preset by id from `<data>/workspaces/`, `<assets>/workspaces/`, or built-ins.
    pub fn load_workspace_by_id(&mut self, id: &str) -> Result<(), String> {
        let (preset, notice) = WorkspacePreset::load_with_user_fallback(
            self.user_workspaces_dir.as_deref(),
            self.workspaces_dir.as_deref(),
            id,
        );
        self.apply_workspace_preset(preset).map_err(|e| e.to_string())?;
        if let Some(msg) = notice {
            self.workspace_status_msg = Some((msg.clone(), true));
            self.last_command_status = Some((msg, true));
        } else {
            self.workspace_status_msg = Some((format!("Workspace: {}", self.preset.name), false));
        }
        Ok(())
    }

    /// Reconstruct a [`WorkspacePreset`] representing live dock splits, torn-off page windows,
    /// and floating OS windows (`M1-11`, `VG-UI-003`).
    pub fn export_workspace_preset(&self, name: &str) -> Result<WorkspacePreset, String> {
        let out_name =
            if name.trim().is_empty() { self.preset.name.clone() } else { name.trim().to_owned() };
        let main = if self.main_window_user_moved {
            let (monitor, rect) = desktop_rect_to_monitor(
                [self.main_window_rect[0], self.main_window_rect[1]],
                [self.main_window_rect[2], self.main_window_rect[3]],
                &self.monitors,
            );
            crate::workspace::MainWindow { monitor, rect, maximized: self.main_window_maximized }
        } else {
            self.preset.main.clone()
        };

        let mut pages = Vec::with_capacity(Page::ALL.len());
        for page in Page::ALL {
            let idx = page_index(page);
            let mut dock = self.live_dock_trees[idx].clone();
            let mut docked_obs: HashMap<Panel, PanelObservation> = HashMap::new();
            for (&(obs_page, panel), &obs) in &self.last_observations {
                if obs_page == page
                    && obs.is_docked
                    && !obs.in_separate_os_window
                    && !self.torn_off.contains_key(&(page, panel))
                    && !self.floating_panels.contains_key(&panel)
                {
                    docked_obs.insert(panel, obs);
                }
            }
            dock = capture_live_dock_tree(&dock, &docked_obs);

            let mut windows = Vec::new();
            for (&(w_page, panel), state) in &self.torn_off {
                if w_page == page {
                    let (monitor, rect, maximized) = if state.user_moved {
                        let (m, r) =
                            desktop_rect_to_monitor(state.desktop_pos, state.size, &self.monitors);
                        (m, r, false)
                    } else {
                        (state.logical_monitor, state.logical_rect, state.maximized)
                    };
                    windows.push(OsWindow {
                        title: state.title.clone(),
                        monitor,
                        rect,
                        maximized,
                        dock: DockNode::tabs(&[panel]),
                    });
                }
            }
            pages.push(PageLayout { page, dock, windows });
        }

        let mut floating = Vec::new();
        for (&panel, state) in &self.floating_panels {
            let (monitor, rect, maximized) = if state.user_moved {
                let (m, r) = desktop_rect_to_monitor(state.desktop_pos, state.size, &self.monitors);
                (m, r, false)
            } else {
                (state.logical_monitor, state.logical_rect, state.maximized)
            };
            floating.push(OsWindow {
                title: state.title.clone(),
                monitor,
                rect,
                maximized,
                dock: DockNode::tabs(&[panel]),
            });
        }

        let mut out = WorkspacePreset {
            name: out_name,
            theme: self.theme_id.clone(),
            keymap: self.keymap_preset.stem().to_owned(),
            main,
            pages,
            floating,
        };
        out.validate()?;
        out.normalize();
        Ok(out)
    }

    /// Save the live layout to `<dir>/<slug>.toml` after validation and normalization.
    pub fn save_workspace_preset_to_dir(
        &mut self,
        name: &str,
        dir: &Path,
    ) -> Result<PathBuf, String> {
        let preset = self.export_workspace_preset(name)?;
        let slug = slugify_preset_name(&preset.name);
        let path = dir.join(format!("{slug}.toml"));
        preset.save(&path)?;
        self.preset = preset;
        self.workspace_status_msg =
            Some((format!("Saved workspace '{}'", self.preset.name), false));
        Ok(path)
    }

    #[must_use]
    pub const fn is_save_workspace_open(&self) -> bool {
        self.save_workspace_open
    }

    /// Unified command dispatcher called by menus, toolbar buttons, page switcher,
    /// shortcuts, and the Command Palette (`EMAD 12.4`).
    pub fn dispatch_command(&mut self, cmd_id: &str) -> CommandOutcome {
        let Some(spec) = command_spec(cmd_id) else {
            self.last_command_status = Some((format!("Unknown command: {cmd_id}"), true));
            return CommandOutcome::Unknown(cmd_id.to_owned());
        };
        self.last_dispatched_command = Some(spec.id.to_owned());
        if let CommandAvailability::DisabledUntil { task, reason } = spec.availability {
            self.last_command_status =
                Some((format!("Disabled until {task}: {} ({reason})", spec.title), true));
            return CommandOutcome::DisabledUntil { id: spec.id, task, reason };
        }

        match spec.id {
            "page.media" => self.set_page(Page::Media),
            "page.edit" => self.set_page(Page::Edit),
            "page.composite" => self.set_page(Page::Composite),
            "page.stage" => self.set_page(Page::Stage),
            "page.color" => self.set_page(Page::Color),
            "page.audio" => self.set_page(Page::Audio),
            "page.deliver" => self.set_page(Page::Deliver),
            "page.photo" => self.set_page(Page::Photo),
            "page.cut" => self.set_page(Page::Cut),
            "app.preferences" => self.preferences_open = true,
            "app.command_palette" => self.open_command_palette(),
            "app.keyboard_customization" => self.open_keyboard_customization(),
            "app.quit" => self.quit_requested = true,
            "app.project_settings" => {
                if !self.open_project_settings() {
                    let message = "Project Settings needs a loaded project".to_owned();
                    self.last_command_status = Some((message.clone(), true));
                    return CommandOutcome::Failed { id: spec.id, message };
                }
            }
            "app.project_manager" => self.project_manager_open = self.project_library.is_some(),
            "app.new_project" => {
                self.project_manager_open = self.project_library.is_some();
                self.project_manager.open_new_project_dialog();
            }
            id if id.starts_with("transport.")
                || id.starts_with("mark.")
                || id == "edit.snapping_toggle"
                || id.starts_with("timeline.zoom_") =>
            {
                self.run_transport_command(id);
            }
            "app.import_media"
            | "edit.retime_controls"
            | "clip.change_speed"
            | "app.import_timeline"
            | "app.export_timeline"
            | "media.new_bin"
            | "clip.color"
            | "media.relink"
            | "app.undo"
            | "app.redo"
            | "timeline.new_timeline"
            | "timeline.settings"
            | "edit.insert"
            | "edit.overwrite"
            | "edit.replace"
            | "edit.place_on_top"
            | "edit.append"
            | "edit.fit_to_fill"
            | "edit.ripple_overwrite"
            | "edit.select_all"
            | "edit.deselect_all"
            | "timeline.auto_select_toggle"
            | "edit.select_mode"
            | "edit.trim_mode"
            | "edit.blade_mode"
            | "edit.slip"
            | "edit.slide"
            | "edit.roll"
            | "edit.ripple_trim_start"
            | "edit.ripple_trim_end"
            | "edit.dynamic_trim"
            | "edit.extend_edit"
            | "edit.nudge_left"
            | "edit.nudge_right"
            | "edit.blade"
            | "edit.delete"
            | "edit.ripple_delete"
            | "edit.lift"
            | "edit.extract"
            | "edit.cut"
            | "edit.copy"
            | "edit.paste"
            | "edit.paste_attributes"
            | "edit.select_clips_forward"
            | "edit.select_clips_forward_track"
            | "edit.link_toggle"
            | "edit.add_transition"
            | "clip.enable_toggle"
            | "cut.smart_insert"
            | "cut.append"
            | "cut.ripple_overwrite"
            | "cut.close_up"
            | "cut.place_on_top"
            | "cut.source_overwrite"
            | "cut.insert_video_audio"
            | "cut.insert_video"
            | "cut.insert_audio"
            | "cut.source_tape"
            | "cut.multiview"
            | "edit.add_title"
            | "edit.add_solid" => {
                let result = if spec.id.starts_with("cut.")
                    || matches!(spec.id, "edit.add_title" | "edit.add_solid")
                {
                    self.run_cut_page_command(spec.id)
                } else if TRIM_COMMANDS.contains(&spec.id) {
                    self.run_trim_command(spec.id)
                } else if CUT_COMMANDS.contains(&spec.id) {
                    self.run_cut_command(spec.id)
                } else if spec.id == "edit.retime_controls" {
                    self.run_media_command(spec.id)
                } else if spec.id.starts_with("edit.") || spec.id == "timeline.auto_select_toggle" {
                    self.run_edit_command(spec.id)
                } else {
                    self.run_media_command(spec.id)
                };
                match result {
                    Ok(label) => {
                        // Keep the handler's message (counts, undo label) instead of the title.
                        self.last_command_status = Some((label, false));
                        return CommandOutcome::Executed(spec.id);
                    }
                    Err(message) => {
                        self.last_command_status = Some((message.clone(), true));
                        return CommandOutcome::Failed { id: spec.id, message };
                    }
                }
            }
            id if id.starts_with("photo.") => match self.run_photo_command(id) {
                Ok(label) => {
                    self.last_command_status = Some((label, false));
                    return CommandOutcome::Executed(spec.id);
                }
                Err(message) => {
                    self.last_command_status = Some((message.clone(), true));
                    return CommandOutcome::Failed { id: spec.id, message };
                }
            },
            id if id.starts_with("color.") => match self.run_color_command(id) {
                Ok(label) => {
                    self.last_command_status = Some((label, false));
                    return CommandOutcome::Executed(spec.id);
                }
                Err(message) => {
                    self.last_command_status = Some((message.clone(), true));
                    return CommandOutcome::Failed { id: spec.id, message };
                }
            },
            "app.save" => {
                if let Err(e) = self.save_current_project() {
                    let message = format!("Save failed: {e}");
                    self.last_command_status = Some((message.clone(), true));
                    return CommandOutcome::Failed { id: spec.id, message };
                }
            }
            "window.tear_off_panel" => {
                let target = self
                    .focused_panel
                    .or_else(|| self.visible_dock_panels(self.active_page).first().copied());
                if let Some(panel) = target {
                    self.pending_actions
                        .push((self.active_page, PanelChromeAction::TearOff(panel)));
                }
            }
            "window.save_workspace" => {
                self.save_workspace_open = true;
                self.save_workspace_name = format!("{} Custom", self.preset.name);
            }
            "window.reset_workspace" => self.reset_page_layout(self.active_page),
            "window.load_workspace_default" => {
                let _ = self.load_workspace_by_id("umbra-default");
            }
            "window.load_workspace_dual" => {
                let _ = self.load_workspace_by_id("dual-monitor-grading");
            }
            "window.load_workspace_stage" => {
                let _ = self.load_workspace_by_id("stage-animator");
            }
            "window.load_workspace_compact" => {
                let _ = self.load_workspace_by_id("compact-laptop");
            }
            "window.keymap_default" => self.set_keymap_preset(KeymapPresetId::Davinci),
            "window.keymap_premiere" => self.set_keymap_preset(KeymapPresetId::Premiere),
            "window.keymap_blender" => self.set_keymap_preset(KeymapPresetId::Blender),
            "view.show_page_navigation" => self.show_page_nav = !self.show_page_nav,
            "view.safe_area" => self.viewer.safe_area = !self.viewer.safe_area,
            "help.memory" => self.memory_open = true,
            "help.about" => self.about_open = true,
            "view.show_page_icons_and_labels" => self.show_page_labels = true,
            "view.show_page_icons_only" => self.show_page_labels = false,
            other => {
                self.last_command_status =
                    Some((format!("Unhandled active command: {other}"), true));
                return CommandOutcome::UnhandledActive(spec.id);
            }
        }

        self.last_command_status = Some((spec.title.to_owned(), false));
        CommandOutcome::Executed(spec.id)
    }

    #[must_use]
    pub fn frame_counter(&self) -> u64 {
        self.frame_counter
    }

    #[must_use]
    pub fn panel_observation(&self, page: Page, panel: Panel) -> Option<PanelObservation> {
        self.floating_panels
            .get(&panel)
            .and_then(|_| self.last_floating_observations.get(&panel).copied())
            .or_else(|| self.last_observations.get(&(page, panel)).copied())
    }

    #[must_use]
    pub fn is_panel_torn_off(&self, page: Page, panel: Panel) -> bool {
        self.torn_off.contains_key(&(page, panel)) || self.floating_panels.contains_key(&panel)
    }

    #[must_use]
    fn visible_dock_panels(&self, page: Page) -> Vec<Panel> {
        let mut out = self.live_dock_trees[page_index(page)].panels();
        for &(w_page, panel) in self.torn_off.keys() {
            if w_page == page && !out.contains(&panel) {
                out.push(panel);
            }
        }
        for &panel in self.floating_panels.keys() {
            if !out.contains(&panel) {
                out.push(panel);
            }
        }
        out
    }

    /// Tear off a docked panel into its own native OS viewport (`UI-M4`).
    pub fn tear_off_panel(&mut self, page: Page, panel: Panel, pos: Option<[f32; 2]>) {
        if self.is_panel_torn_off(page, panel) {
            return;
        }
        let default_pos = pos.unwrap_or([120.0, 120.0]);
        let (monitor, rect) = desktop_rect_to_monitor(default_pos, [480.0, 360.0], &self.monitors);
        let title = self.strings.panel_title(panel).to_owned();
        self.torn_off.insert(
            (page, panel),
            TornOffState {
                title,
                desktop_pos: default_pos,
                size: [480.0, 360.0],
                logical_monitor: monitor,
                logical_rect: rect,
                maximized: false,
                used_fallback: false,
                user_moved: true,
                needs_undock: true,
            },
        );
        let idx = page_index(page);
        if let Some(next) = self.live_dock_trees[idx].clone().without_panel(panel) {
            self.live_dock_trees[idx] = next;
            if let Ok(layout) =
                dock_node_to_layout(&self.live_dock_trees[idx], page, &self.window_keys)
            {
                self.dock_layouts[idx] = layout;
            }
        }
    }

    /// Re-dock a torn-off or floating panel into `page`'s dock tree.
    pub fn redock_panel(&mut self, page: Page, panel: Panel) {
        let was_page = self.torn_off.remove(&(page, panel)).is_some();
        let was_floating = self.floating_panels.remove(&panel).is_some();
        if was_page || was_floating {
            let idx = page_index(page);
            if !self.live_dock_trees[idx].panels().contains(&panel) {
                self.live_dock_trees[idx] = restore_panel_in_dock_tree(
                    &self.live_dock_trees[idx],
                    panel,
                    self.preset.layout(page),
                );
            }
            if let Ok(layout) =
                dock_node_to_layout(&self.live_dock_trees[idx], page, &self.window_keys)
            {
                self.dock_layouts[idx] = layout;
            }
            self.dock_apply[idx] = DockLayoutApply::Replace;
        }
    }

    /// Reset a page's layout to its preset definition.
    pub fn reset_page_layout(&mut self, page: Page) {
        self.torn_off.retain(|(p, _), _| *p != page);
        if let Some(layout) = self.preset.layout(page) {
            for w in &layout.windows {
                let resolved = resolve_monitor_rect(w.monitor, w.rect, w.maximized, &self.monitors);
                for panel in w.dock.panels() {
                    self.torn_off.insert(
                        (page, panel),
                        TornOffState {
                            title: w.title.clone(),
                            desktop_pos: resolved.desktop_pos,
                            size: resolved.size,
                            logical_monitor: w.monitor,
                            logical_rect: w.rect,
                            maximized: w.maximized,
                            used_fallback: resolved.used_fallback,
                            user_moved: false,
                            needs_undock: true,
                        },
                    );
                }
            }
        }
        let idx = page_index(page);
        let mut tree = self
            .preset
            .layout(page)
            .map(|l| l.dock.clone())
            .unwrap_or_else(|| DockNode::tabs(page.default_panels()));
        for &panel in self.floating_panels.keys() {
            if let Some(next) = tree.clone().without_panel(panel) {
                tree = next;
            }
        }
        for &(w_page, panel) in self.torn_off.keys() {
            if w_page == page
                && let Some(next) = tree.clone().without_panel(panel)
            {
                tree = next;
            }
        }
        self.live_dock_trees[idx] = tree;
        if let Ok(dock_layout) =
            dock_node_to_layout(&self.live_dock_trees[idx], page, &self.window_keys)
        {
            self.dock_layouts[idx] = dock_layout;
        }
        self.dock_apply[idx] = DockLayoutApply::Replace;
    }

    /// Render the entire GUI shell for the active frame.
    pub fn draw(&mut self, ui: &Ui) {
        self.frame_counter += 1;
        let metrics = self.theme.scaled_metrics(self.dpi_scale);

        // Apply any queued panel chrome actions before submitting the dockspace (`compile.rs` order).
        let actions = std::mem::take(&mut self.pending_actions);
        for (page, action) in actions {
            match action {
                PanelChromeAction::TearOff(panel) => {
                    let mv_pos = ui.main_viewport().pos();
                    self.tear_off_panel(page, panel, Some([mv_pos[0] + 96.0, mv_pos[1] + 96.0]));
                }
                PanelChromeAction::Redock(panel) => self.redock_panel(page, panel),
            }
        }

        let main_vp = ui.main_viewport();
        let vp_pos = main_vp.pos();
        let vp_size = main_vp.size();

        // 1. Main Menu Bar
        let mut menu_bar_h = 0.0_f32;
        ui.main_menu_bar(|| {
            menu_bar_h = ui.window_height();
            self.draw_main_menus(ui);
        });

        // 2. Top Toolbar strip directly under the menu bar.
        let toolbar_h = metrics.toolbar_h_px;
        let top_chrome_h = menu_bar_h + toolbar_h;
        self.draw_top_toolbar(
            ui,
            [vp_pos[0], vp_pos[1] + menu_bar_h],
            [vp_size[0], toolbar_h],
            &metrics,
        );

        // 3. Bottom Page Switcher bar (`UI-M2`, EMAD 1.2).
        let page_bar_h = if self.show_page_nav { metrics.page_bar_h_px } else { 0.0 };
        if self.show_page_nav {
            let bar_y = vp_pos[1] + vp_size[1] - page_bar_h;
            self.draw_page_switcher(ui, [vp_pos[0], bar_y], [vp_size[0], page_bar_h], &metrics);
        }

        // 4. Dockspace host between top toolbar and bottom page switcher.
        let dock_y = vp_pos[1] + top_chrome_h;
        let dock_h = (vp_size[1] - top_chrome_h - page_bar_h).max(64.0);
        self.draw_active_page_dockspace(ui, [vp_pos[0], dock_y], [vp_size[0], dock_h]);

        // Dispatch global & page-context keyboard shortcuts when not capturing text or rebinding.
        self.process_shortcuts(ui);

        // Pointer gestures are one undo step (M3-11): a press opens a group, the release closes it.
        if ui.is_mouse_clicked(MouseButton::Left) {
            self.project_undo.begin_gesture();
        } else if !ui.is_mouse_down(MouseButton::Left) {
            self.project_undo.end_group();
        }
        self.tick_autosave(f64::from(ui.io().delta_time()));

        // Source viewer clip and playback clock (wall time until the M3-10 audio clock).
        let pool = self.current_project.as_ref().map(|(_, p)| &p.media_pool);
        self.panel_content.sync_source_clip(pool);
        let rate = crate::panel_content::source_rate(pool, self.panel_content.source_clip);
        self.panel_content.source.advance(f64::from(ui.io().delta_time()), rate.as_f64());
        if let Some(tl) = self
            .current_project
            .as_ref()
            .and_then(|(_, p)| umbra_core::edit::active_timeline(p).ok())
        {
            let rec = &mut self.panel_content.record;
            rec.duration = rec.duration.max(tl.duration() + 1);
            rec.mark_in = tl.in_point;
            rec.mark_out = tl.out_point;
            let before = rec.position;
            rec.advance(f64::from(ui.io().delta_time()), tl.frame_rate.as_f64());
            let audio_io = &self.prefs_dialog.committed().system.audio_io;
            let output = self.audio.output.clone();
            let start = |frame| {
                let out = output?;
                let (_, p) = self.current_project.as_ref()?;
                Some((out.0)(p, tl, frame, audio_io))
            };
            if let Some(e) = self.audio.drive(rec, before, tl.frame_rate, start) {
                self.viewer.set_notice(format!("{e}; playing on the system clock"));
            }
            self.viewer.dropped_frames = self.audio.dropped;
            let (pos, playing) = (rec.position, rec.speed != 0.0);
            let view = &mut self.panel_content.timeline;
            view.playhead = pos;
            // Dynamic trim: the playback distance becomes one trim of the selected edit.
            if view.dynamic
                && let Some(e) = view.edit_sel
            {
                if playing && view.dynamic_from.is_none() {
                    view.dynamic_from = Some(pos);
                } else if !playing && let Some(from) = view.dynamic_from.take() {
                    let op = if e.roll {
                        crate::timeline_view::TrimOp::Roll
                    } else {
                        crate::timeline_view::TrimOp::Ripple(e.side)
                    };
                    if pos != from {
                        let status = self.apply_trim(op, e.clip, pos - from);
                        self.last_command_status = Some(match status {
                            Ok(l) => (l, false),
                            Err(m) => (m, true),
                        });
                    }
                }
            }
        }

        // 5. Submit all visible docked, torn-off, and floating panels.
        self.draw_panels(ui, &metrics);

        // Panel toolbar clicks (M3-00d) go through the dispatcher like menus and shortcuts.
        if let Some(cmd) = self.panel_content.pending_command.take() {
            let _ = self.dispatch_command(&cmd);
        }
        for ev in std::mem::take(&mut self.panel_content.pending_timeline) {
            let status = match (ev.trim, ev.blade) {
                (Some((op, clip, delta)), _) => self.apply_trim(op, clip, delta),
                (None, Some((clip, frame))) => self.apply_blade(clip, frame),
                (None, None) => continue,
            };
            self.last_command_status = Some(match status {
                Ok(label) => (label, false),
                Err(e) => (e, true),
            });
        }
        for action in std::mem::take(&mut self.panel_content.pending_inspector) {
            let status = self.apply_inspector(&action);
            if let Err(e) = status {
                self.last_command_status = Some((e, true));
            }
        }
        for action in std::mem::take(&mut self.panel_content.pending_pool) {
            let status = self.apply_pool_action(action);
            self.last_command_status = Some(match status {
                Ok(label) => (label, false),
                Err(e) => (e, true),
            });
        }
        for action in std::mem::take(&mut self.panel_content.photo.pending) {
            let status = self.apply_photo_action(action);
            self.last_command_status = Some(match status {
                Ok(label) => (label, false),
                Err(e) => (e, true),
            });
        }
        for action in std::mem::take(&mut self.panel_content.color.pending) {
            if let Err(e) = self.apply_node_editor_action(action) {
                self.last_command_status = Some((e, true));
            }
        }
        for action in std::mem::take(&mut self.panel_content.graph_editor.pending) {
            if let Err(e) = self.apply_graph_editor_action(action) {
                self.last_command_status = Some((e, true));
            }
        }
        if self.active_page == Page::Photo {
            self.update_photo_preview(ui.is_mouse_down(MouseButton::Left));
        }

        // 6. Command Palette, Keyboard Customization, Preferences, Save Workspace, and About dialogs.
        if self.panel_content.cut.multiview && self.active_page == Page::Cut {
            self.draw_multiview(ui);
        }
        if std::mem::take(&mut self.panel_content.cut.tape_moved)
            && let Err(e) = self.load_source_tape_frame()
        {
            self.last_command_status = Some((e, true));
        }
        if self.change_speed.is_some() {
            self.draw_change_speed(ui, &metrics);
        }
        if self.timeline_settings.is_some() {
            self.draw_timeline_settings(ui, &metrics);
        }
        if self.command_palette_open {
            self.draw_command_palette(ui, &metrics);
        }
        if self.keyboard_dialog_open {
            self.draw_keyboard_customization_dialog(ui, &metrics);
        }
        if self.preferences_open {
            self.draw_preferences_dialog(ui, &metrics);
        }
        if self.save_workspace_open {
            self.draw_save_workspace_dialog(ui, &metrics);
        }
        if self.about_open {
            self.draw_about_dialog(ui, &metrics);
        }
        if self.memory_open {
            self.draw_memory_panel(ui, &metrics);
        }
        if self.project_manager_open {
            self.draw_project_manager(ui, &metrics);
        }
        if self.autosave.offer.is_some() {
            self.draw_recovery_prompt(ui, &metrics);
        }
        if self.interchange_report.is_some() {
            self.draw_interchange_report(ui, &metrics);
        }
        if self.project_settings_open {
            self.draw_project_settings_dialog(ui, &metrics);
        }
    }

    fn draw_timeline_settings(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        if let Some((name, tc)) = self.timeline_settings.as_mut() {
            ui.window("Timeline Settings###umbra_timeline_settings")
                .size([420.0 * metrics.dpi_scale, 160.0 * metrics.dpi_scale], Condition::Appearing)
                .opened(&mut open)
                .flags(WindowFlags::NO_DOCKING | WindowFlags::NO_COLLAPSE)
                .build(|| {
                    ui.input_text("Name", name).build();
                    ui.input_text("Start timecode", tc).build();
                    save = ui.button("Save");
                    ui.same_line();
                    cancel = ui.button("Cancel");
                });
        }
        if save && let Err(e) = self.save_timeline_settings() {
            self.last_command_status = Some((e, true));
            return;
        }
        if save || cancel || !open {
            self.timeline_settings = None;
        }
    }

    /// Full-screen multiview (RM21 p.700): the Sync Bin angles over the whole window; the
    /// Multiview command or the close box leaves it.
    fn draw_multiview(&mut self, ui: &Ui) {
        let mut open = true;
        let Some((_, project)) = self.current_project.as_ref() else {
            return;
        };
        let theme = &self.theme;
        let content = &mut self.panel_content;
        ui.window("Multiview###umbra_multiview")
            .position([0.0, 0.0], Condition::Always)
            .size(ui.io().display_size(), Condition::Always)
            .opened(&mut open)
            .flags(WindowFlags::NO_DOCKING | WindowFlags::NO_COLLAPSE | WindowFlags::NO_MOVE)
            .build(|| crate::cut_page::draw_sync_bin(ui, theme, content, project));
        if !open {
            self.panel_content.cut.multiview = false;
        }
    }

    fn draw_change_speed(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let (mut open, mut ok, mut cancel) = (true, false, false);
        if let Some((pct, reverse)) = self.change_speed.as_mut() {
            ui.window("Change Clip Speed###umbra_change_speed")
                .size([360.0 * metrics.dpi_scale, 140.0 * metrics.dpi_scale], Condition::Appearing)
                .opened(&mut open)
                .flags(WindowFlags::NO_DOCKING | WindowFlags::NO_COLLAPSE)
                .build(|| {
                    ui.input_float("Speed %", pct);
                    ui.checkbox("Reverse speed", reverse);
                    ok = ui.button("Change");
                    ui.same_line();
                    cancel = ui.button("Cancel");
                });
        }
        if ok && let Some((pct, reverse)) = self.change_speed {
            let status = self.apply_change_speed(f64::from(pct), reverse);
            self.last_command_status = Some(match status {
                Ok(l) => (l, false),
                Err(e) => (e, true),
            });
        }
        if ok || cancel || !open {
            self.change_speed = None;
        }
    }

    /// Change Clip Speed on the selected clips as one undo step (constant speed, M3-15). The
    /// clips keep their timeline length (PAR-EDT-7: Resolve can ripple it).
    pub fn apply_change_speed(&mut self, percent: f64, reverse: bool) -> Result<String, String> {
        if percent <= 0.0 {
            return Err("speed must be above 0 %".to_owned());
        }
        let r = umbra_core::params::speed_ratio(if reverse { -percent } else { percent });
        let ids = self.panel_content.timeline.selected.clone();
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let edit = umbra_core::edit::TimelineEdit::on_active("Change Clip Speed", project, |t| {
            for c in t
                .video_tracks
                .iter_mut()
                .chain(t.audio_tracks.iter_mut())
                .flat_map(|t| t.clips.iter_mut())
                .filter(|c| ids.contains(&c.id))
            {
                umbra_core::retime::change_speed(c, r)?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(edit)).map_err(|e| e.to_string())?;
        Ok(format!("Speed {percent}%{}", if reverse { " reverse" } else { "" }))
    }

    /// Apply the Timeline Settings draft as one undo step.
    fn save_timeline_settings(&mut self) -> Result<(), String> {
        let Some((name, tc)) = self.timeline_settings.clone() else {
            return Ok(());
        };
        let Some((_, project)) = self.current_project.as_mut() else {
            return Err("no project is open".to_owned());
        };
        let rate =
            umbra_core::edit::active_timeline(project).map_err(|e| e.to_string())?.frame_rate;
        let start = umbra_core::project::parse_smpte_frames(&tc, rate)
            .ok_or_else(|| format!("{tc} is not an HH:MM:SS:FF timecode"))?;
        if name.trim().is_empty() {
            return Err("timeline name is empty".to_owned());
        }
        let edit = umbra_core::edit::TimelineEdit::on_active("Timeline settings", project, |t| {
            t.name = name.trim().to_owned();
            t.start_timecode_frame = start;
            Ok(())
        })
        .map_err(|e| e.to_string())?;
        self.project_undo.execute(project, Box::new(edit)).map_err(|e| e.to_string())
    }

    fn draw_project_settings_dialog(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut opened = true;
        let mut save = false;
        let mut cancel = false;
        let footer_h = ui.frame_height_with_spacing() * 2.2;
        ui.window("Project Settings###umbra_project_settings")
            .size([760.0 * metrics.dpi_scale, 480.0 * metrics.dpi_scale], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                let mut cat =
                    self.project_settings_category.min(prefs::PROJECT_CATEGORIES.len() - 1);
                ui.child_window("##ps_cats")
                    .size([190.0 * metrics.dpi_scale, -footer_h])
                    .border(true)
                    .build(|| {
                        for (i, name) in prefs::PROJECT_CATEGORIES.iter().enumerate() {
                            if ui.selectable_config(*name).selected(i == cat).build() {
                                cat = i;
                            }
                        }
                    });
                self.project_settings_category = cat;
                ui.same_line();
                ui.child_window("##ps_body").size([0.0, -footer_h]).build(|| {
                    if let Some(d) = self.project_settings.as_mut() {
                        prefs::draw_project_category(ui, &mut d.draft, cat);
                    }
                });
                ui.separator();
                if ui.button("Cancel##ps") {
                    cancel = true;
                }
                ui.same_line();
                if ui.button("Save##ps") {
                    save = true;
                }
                if let Some((text, _)) = &self.project_settings_status {
                    ui.text_colored(self.theme.colors.warning.to_rgba_f32(), text);
                }
            });
        if save {
            let _ = self.save_project_settings();
        } else if cancel || !opened {
            self.cancel_project_settings();
        }
    }

    /// Help > Memory: per-pool GPU usage, peak and budget, process RAM and OS video memory
    /// (`ARCHITECTURE.md` 9.5 ME-10, same data as `umbra-app --mem-report`).
    fn draw_memory_panel(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut opened = self.memory_open;
        let snap = &self.memory_snapshot;
        ui.window("Memory###help_memory")
            .size([560.0 * metrics.dpi_scale, 320.0 * metrics.dpi_scale], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_COLLAPSE)
            .build(|| {
                if let Some(_t) = ui.begin_table("help_memory_pools", 5) {
                    for h in ["Pool", "Live", "Peak", "Budget", "Count"] {
                        ui.table_setup_column(h, dear_imgui_rs::TableColumnFlags::NONE, None);
                    }
                    ui.table_headers_row();
                    for p in &snap.pools {
                        ui.table_next_row();
                        ui.table_next_column();
                        ui.text(&p.name);
                        ui.table_next_column();
                        ui.text(format_usage_bytes(p.live_bytes, true));
                        ui.table_next_column();
                        ui.text(format_usage_bytes(p.peak_bytes, true));
                        ui.table_next_column();
                        ui.text(p.budget_bytes.map_or_else(|| "-".to_owned(), format_bytes));
                        ui.table_next_column();
                        ui.text(p.live_count.to_string());
                    }
                }
                ui.separator();
                let opt = |v: Option<u64>| {
                    v.map_or_else(|| "n/a".to_owned(), |b| format_usage_bytes(b, true))
                };
                ui.text(format!(
                    "GPU allocations (ledger): {}",
                    format_usage_bytes(snap.ledger_total_bytes, true)
                ));
                ui.text(format!("Video memory (OS): {}", opt(snap.vram_os_usage_bytes)));
                ui.text(format!("Process RAM (working set): {}", opt(snap.ram_working_set_bytes)));
                ui.text(format!(
                    "Untracked allocator bytes: {}",
                    opt(snap.allocator_untracked_bytes)
                ));
            });
        self.memory_open = opened;
    }

    fn process_shortcuts(&mut self, ui: &Ui) {
        if self.keyboard_capturing {
            if ui.is_key_pressed_with_repeat(Key::Escape, false) {
                self.keyboard_capturing = false;
                self.keyboard_status_msg = Some(("Shortcut capture cancelled".to_owned(), false));
            } else if let Some(chord) = capture_pressed_chord(ui) {
                self.keyboard_pending_chord = chord;
                self.keyboard_capturing = false;
            }
            return;
        }
        if self.command_palette_open {
            if ui.is_key_pressed_with_repeat(Key::Escape, false) {
                self.command_palette_open = false;
            }
            return;
        }
        if ui.io().want_text_input() {
            return;
        }
        // shortcut: releases are read from the J/K/L keys themselves; read the keymap bindings
        // once a preset rebinds shuttle keys.
        for (key, shuttle) in [
            (Key::J, umbra_core::transport::ShuttleKey::J),
            (Key::K, umbra_core::transport::ShuttleKey::K),
            (Key::L, umbra_core::transport::ShuttleKey::L),
        ] {
            if ui.is_key_released(key) {
                self.panel_content.source.release(shuttle);
            }
        }
        if let Some(cmd_id) = poll_triggered_command(ui, &self.keymap, self.active_page) {
            let cmd = cmd_id.to_owned();
            let _ = self.dispatch_command(&cmd);
        } else {
            // Command Palette shortcut remains available even if a preset omits it.
            let mods = crate::commands::pressed_mods(ui);
            if mods == (KeyMods::CTRL | KeyMods::SHIFT)
                && ui.is_key_pressed_with_repeat(Key::P, false)
            {
                let _ = self.dispatch_command("app.command_palette");
            }
        }
    }

    fn menu_command(&self, ui: &Ui, cmd_id: &str, selected: bool, pending: &mut Option<String>) {
        let Some(spec) = command_spec(cmd_id) else {
            return;
        };
        let enabled = spec.availability.is_active();
        let shortcut = self.keymap.primary_shortcut(cmd_id);
        if ui.menu_item_enabled_selected(spec.title, shortcut, selected, enabled) {
            *pending = Some(spec.id.to_owned());
        }
        if !enabled
            && ui.is_item_hovered_with_flags(ItemHoveredFlags::ALLOW_WHEN_DISABLED)
            && let CommandAvailability::DisabledUntil { task, reason } = spec.availability
        {
            ui.tooltip_text(format!("Disabled until {task}: {reason}"));
        }
    }

    /// Checkmark state of a menu command (toggles and radio-style choices).
    fn menu_checked(&self, cmd_id: &str) -> bool {
        match cmd_id {
            "view.show_page_navigation" => self.show_page_nav,
            "view.show_page_icons_and_labels" => self.show_page_labels,
            "view.show_page_icons_only" => !self.show_page_labels,
            "view.safe_area" => self.viewer.safe_area,
            "window.load_workspace_default" => self.preset.name == "Umbra Default",
            "window.load_workspace_dual" => self.preset.name == "Dual Monitor Grading",
            "window.load_workspace_stage" => self.preset.name == "Stage Animator",
            "window.load_workspace_compact" => self.preset.name == "Compact Laptop",
            "window.keymap_default" => self.keymap_preset == KeymapPresetId::Davinci,
            "window.keymap_premiere" => self.keymap_preset == KeymapPresetId::Premiere,
            "window.keymap_blender" => self.keymap_preset == KeymapPresetId::Blender,
            other => {
                Page::ALL.iter().any(|&p| page_command_id(p) == other && self.active_page == p)
            }
        }
    }

    fn draw_menu_entries(
        &self,
        ui: &Ui,
        entries: &'static [MenuEntry],
        clicked: &mut Option<String>,
        load_custom_ws: &mut Option<String>,
    ) {
        for entry in entries {
            match *entry {
                MenuEntry::Command(id) => {
                    self.menu_command(ui, id, self.menu_checked(id), clicked);
                }
                MenuEntry::Separator => ui.separator(),
                MenuEntry::Submenu(title, inner) => {
                    if let Some(_sub) = ui.begin_menu(title) {
                        self.draw_menu_entries(ui, inner, clicked, load_custom_ws);
                    }
                }
                MenuEntry::Dynamic(DynamicMenu::UserWorkspacePresets) => {
                    let custom = list_available_presets(self.user_workspaces_dir.as_deref());
                    for (stem, name, is_builtin) in custom {
                        if is_builtin {
                            continue;
                        }
                        if ui.menu_item_enabled_selected(
                            &name,
                            None::<&str>,
                            self.preset.name == name,
                            true,
                        ) {
                            *load_custom_ws = Some(stem);
                        }
                    }
                }
            }
        }
    }

    /// Menu bar generated from the command catalog (`EMAD 12.4`, M3-00c).
    fn draw_main_menus(&mut self, ui: &Ui) {
        let mut clicked: Option<String> = None;
        let mut load_custom_ws: Option<String> = None;
        for menu in MENU_BAR {
            if let Some(_m) = ui.begin_menu(self.strings.menu_title(menu.id, menu.title)) {
                self.draw_menu_entries(ui, menu.entries, &mut clicked, &mut load_custom_ws);
            }
        }
        if let Some(stem) = load_custom_ws {
            let _ = self.load_workspace_by_id(&stem);
        }
        if let Some(cmd_id) = clicked {
            let _ = self.dispatch_command(&cmd_id);
        }
    }

    fn draw_top_toolbar(
        &mut self,
        ui: &Ui,
        pos: [f32; 2],
        size: [f32; 2],
        metrics: &crate::theme::ScaledMetrics,
    ) {
        let _bg = ui.push_style_color(StyleColor::WindowBg, self.theme.colors.bar.to_rgba_f32());
        let _pad = ui.push_style_var(StyleVar::WindowPadding([metrics.padding_px, 0.0]));
        let _border = ui.push_style_var(StyleVar::WindowBorderSize(0.0));
        let _round = ui.push_style_var(StyleVar::WindowRounding(0.0));
        let mut clicked: Option<String> = None;

        ui.window("##umbra_top_toolbar")
            .position(pos, Condition::Always)
            .size(size, Condition::Always)
            .flags(
                WindowFlags::NO_TITLE_BAR
                    | WindowFlags::NO_RESIZE
                    | WindowFlags::NO_MOVE
                    | WindowFlags::NO_COLLAPSE
                    | WindowFlags::NO_DOCKING
                    | WindowFlags::NO_SCROLLBAR
                    | WindowFlags::NO_SAVED_SETTINGS
                    | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS,
            )
            .build(|| {
                let win_pos = ui.window_pos();
                let win_size = ui.window_size();
                ui.with_window_draw_list(|dl| {
                    dl.add_line(
                        [win_pos[0], win_pos[1] + win_size[1] - metrics.splitter_px],
                        [win_pos[0] + win_size[0], win_pos[1] + win_size[1] - metrics.splitter_px],
                        hex_color(self.theme.colors.line),
                    )
                    .thickness(metrics.splitter_px)
                    .build();
                });

                let icon_sz = (metrics.toolbar_h_px * 0.44).round().max(16.0);
                let pad = metrics.padding_px;
                let iy = win_pos[1] + (win_size[1] - icon_sz) * 0.5;
                crate::panels::draw_icon(
                    ui,
                    self.handles.icon_atlas_tex,
                    icons::find("tools/lamp"),
                    [win_pos[0] + pad, iy],
                    [win_pos[0] + pad + icon_sz, iy + icon_sz],
                    self.theme.colors.accent,
                );

                let text_x = win_pos[0] + pad * 2.0 + icon_sz;
                let text_y = win_pos[1] + (win_size[1] - metrics.font_title_px) * 0.5;
                let font = self.handles.font_semibold.or(self.handles.font_regular);
                let app_name = self.strings.app.name.clone();
                let proj = format!("  {} / {}", self.project_title, self.timeline_title);
                ui.with_window_draw_list(|dl| {
                    if let Some(f) = font {
                        dl.add_text_with_font(
                            f,
                            metrics.font_title_px,
                            [text_x, text_y],
                            hex_color(self.theme.colors.text_hi),
                            &app_name,
                            0.0,
                            None,
                        );
                    } else {
                        dl.add_text(
                            [text_x, text_y],
                            hex_color(self.theme.colors.text_hi),
                            &app_name,
                        );
                    }
                    let center_x = win_pos[0] + 185.0 * metrics.dpi_scale;
                    let mid_y = win_pos[1] + (win_size[1] - metrics.font_body_px) * 0.5;
                    dl.add_text([center_x, mid_y], hex_color(self.theme.colors.text_mid), &proj);
                });

                // Interactive toolbar action buttons dispatched through the unified command dispatcher.
                let btn_h = (win_size[1] - 8.0 * metrics.dpi_scale).max(20.0);
                let btn_y = (win_size[1] - btn_h) * 0.5;
                let key_label = format!("Keys: {}", self.keymap_preset.display_name());
                let buttons: [(&str, &str, f32); 5] = [
                    ("Undo", "app.undo", 52.0 * metrics.dpi_scale),
                    ("Redo", "app.redo", 52.0 * metrics.dpi_scale),
                    ("Palette", "app.command_palette", 64.0 * metrics.dpi_scale),
                    (&key_label, "app.keyboard_customization", 160.0 * metrics.dpi_scale),
                    ("Reset Layout", "window.reset_workspace", 96.0 * metrics.dpi_scale),
                ];
                let total_btn_w: f32 = buttons.iter().map(|(_, _, w)| *w).sum::<f32>() + pad * 5.0;
                let preset_label = format!("Workspace: {}", self.preset.name);
                let preset_w = 185.0 * metrics.dpi_scale;
                let mut cur_x =
                    (win_size[0] - total_btn_w - preset_w - pad).max(400.0 * metrics.dpi_scale);

                for (label, cmd_id, bw) in buttons {
                    ui.set_cursor_pos([cur_x, btn_y]);
                    let spec = command_spec(cmd_id);
                    let enabled = spec.is_some_and(|s| s.availability.is_active());
                    let _disabled = ui.begin_disabled_with_cond(!enabled);
                    if ui.button_with_size(label, [bw, btn_h]) {
                        clicked = Some(cmd_id.to_owned());
                    }
                    drop(_disabled);
                    if ui.is_item_hovered_with_flags(ItemHoveredFlags::ALLOW_WHEN_DISABLED)
                        && let Some(s) = spec
                    {
                        match s.availability {
                            CommandAvailability::Active => {
                                if let Some(sc) = self.keymap.primary_shortcut(cmd_id) {
                                    ui.tooltip_text(format!("{} ({sc})", s.title));
                                } else {
                                    ui.tooltip_text(s.title);
                                }
                            }
                            CommandAvailability::DisabledUntil { task, reason } => {
                                ui.tooltip_text(format!("Disabled until {task}: {reason}"));
                            }
                        }
                    }
                    cur_x += bw + pad * 0.6;
                }

                let label_y = (win_size[1] - metrics.font_body_px) * 0.5;
                ui.set_cursor_pos([(win_size[0] - preset_w).max(cur_x), label_y]);
                ui.text_colored(self.theme.colors.text.to_rgba_f32(), &preset_label);
            });

        if let Some(cmd_id) = clicked {
            let _ = self.dispatch_command(&cmd_id);
        }
    }

    fn draw_page_switcher(
        &mut self,
        ui: &Ui,
        pos: [f32; 2],
        size: [f32; 2],
        metrics: &crate::theme::ScaledMetrics,
    ) {
        let _bg = ui.push_style_color(StyleColor::WindowBg, self.theme.colors.bar.to_rgba_f32());
        let _pad = ui.push_style_var(StyleVar::WindowPadding([metrics.padding_px, 0.0]));
        let _border = ui.push_style_var(StyleVar::WindowBorderSize(0.0));
        let _round = ui.push_style_var(StyleVar::WindowRounding(0.0));
        ui.window("##umbra_page_switcher")
            .position(pos, Condition::Always)
            .size(size, Condition::Always)
            .flags(
                WindowFlags::NO_TITLE_BAR
                    | WindowFlags::NO_RESIZE
                    | WindowFlags::NO_MOVE
                    | WindowFlags::NO_COLLAPSE
                    | WindowFlags::NO_DOCKING
                    | WindowFlags::NO_SCROLLBAR
                    | WindowFlags::NO_SAVED_SETTINGS
                    | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS,
            )
            .build(|| {
                let win_pos = ui.window_pos();
                let win_size = ui.window_size();
                ui.with_window_draw_list(|dl| {
                    dl.add_line(
                        win_pos,
                        [win_pos[0] + win_size[0], win_pos[1]],
                        hex_color(self.theme.colors.line),
                    )
                    .thickness(metrics.splitter_px)
                    .build();
                });

                // Centered 6 page buttons (Media, Edit, Stage, Color, Audio, Deliver).
                let btn_w = if self.show_page_labels {
                    (96.0 * metrics.dpi_scale).round()
                } else {
                    (46.0 * metrics.dpi_scale).round().max(metrics.min_hit_target_px)
                };
                let btn_h =
                    (win_size[1] - 2.0 * metrics.splitter_px).max(metrics.min_hit_target_px);
                let total_w = btn_w * (Page::ALL.len() as f32);
                let start_x = ((win_size[0] - total_w) * 0.5).max(metrics.padding_px);

                let mut page_cmd: Option<&'static str> = None;
                for (idx, page) in Page::ALL.into_iter().enumerate() {
                    let active = self.active_page == page;
                    let bx = start_x + idx as f32 * btn_w;
                    let by = metrics.splitter_px;
                    ui.set_cursor_pos([bx, by]);
                    let btn_id = format!("##page_btn_{}", page.stable_id());
                    if ui.invisible_button(&btn_id, [btn_w, btn_h]) {
                        page_cmd = Some(page_command_id(page));
                    }
                    let hovered = ui.is_item_hovered();
                    let min_p = [win_pos[0] + bx, win_pos[1] + by];
                    let max_p = [min_p[0] + btn_w, min_p[1] + btn_h];

                    ui.with_window_draw_list(|dl| {
                        if active {
                            dl.add_rect(min_p, max_p, hex_color(self.theme.colors.selected))
                                .filled(true)
                                .build();
                            let bar_h = (2.5 * metrics.dpi_scale).max(2.0);
                            dl.add_rect(
                                [min_p[0], max_p[1] - bar_h],
                                max_p,
                                hex_color(self.theme.colors.accent),
                            )
                            .filled(true)
                            .build();
                        } else if hovered {
                            dl.add_rect(min_p, max_p, hex_color(self.theme.colors.hover))
                                .filled(true)
                                .build();
                        }
                    });

                    let icon_sz = (18.0 * metrics.dpi_scale).round().max(14.0);
                    let icon_tint = if active {
                        self.theme.colors.accent
                    } else if hovered {
                        self.theme.colors.text_hi
                    } else {
                        self.theme.colors.text_mid
                    };
                    if self.show_page_labels {
                        let ix = min_p[0] + metrics.padding_px;
                        let iy = min_p[1] + (btn_h - icon_sz) * 0.5;
                        crate::panels::draw_icon(
                            ui,
                            self.handles.icon_atlas_tex,
                            icons::find(page.icon()),
                            [ix, iy],
                            [ix + icon_sz, iy + icon_sz],
                            icon_tint,
                        );
                        let label = self.strings.page_title(page);
                        let lx = ix + icon_sz + metrics.padding_px * 0.6;
                        let ly = min_p[1] + (btn_h - metrics.font_body_px) * 0.5;
                        let text_col = if active || hovered {
                            self.theme.colors.text_hi
                        } else {
                            self.theme.colors.text
                        };
                        let font = if active {
                            self.handles.font_semibold.or(self.handles.font_regular)
                        } else {
                            self.handles.font_regular
                        };
                        ui.with_window_draw_list(|dl| {
                            if let Some(f) = font {
                                dl.add_text_with_font(
                                    f,
                                    metrics.font_body_px,
                                    [lx, ly],
                                    hex_color(text_col),
                                    label,
                                    0.0,
                                    None,
                                );
                            } else {
                                dl.add_text([lx, ly], hex_color(text_col), label);
                            }
                        });
                    } else {
                        let ix = min_p[0] + (btn_w - icon_sz) * 0.5;
                        let iy = min_p[1] + (btn_h - icon_sz) * 0.5;
                        crate::panels::draw_icon(
                            ui,
                            self.handles.icon_atlas_tex,
                            icons::find(page.icon()),
                            [ix, iy],
                            [ix + icon_sz, iy + icon_sz],
                            icon_tint,
                        );
                        if hovered {
                            ui.tooltip_text(self.strings.page_title(page));
                        }
                    }
                }

                // Right-click context menu on page bar (RM21 p.20: Icons+Labels vs Icons Only).
                if let Some(_popup) = ui.begin_popup_context_window() {
                    let lbl_only = &self.strings.panel_chrome.show_icons_only;
                    let lbl_both = &self.strings.panel_chrome.show_icons_and_labels;
                    if ui.menu_item_enabled_selected(
                        lbl_both,
                        self.keymap.primary_shortcut("view.show_page_icons_and_labels"),
                        self.show_page_labels,
                        true,
                    ) {
                        page_cmd = Some("view.show_page_icons_and_labels");
                    }
                    if ui.menu_item_enabled_selected(
                        lbl_only,
                        self.keymap.primary_shortcut("view.show_page_icons_only"),
                        !self.show_page_labels,
                        true,
                    ) {
                        page_cmd = Some("view.show_page_icons_only");
                    }
                }
                if let Some(cmd) = page_cmd {
                    let _ = self.dispatch_command(cmd);
                }
            });
    }

    fn draw_active_page_dockspace(&mut self, ui: &Ui, pos: [f32; 2], size: [f32; 2]) {
        let _bg = ui.push_style_color(StyleColor::WindowBg, self.theme.colors.line.to_rgba_f32());
        let _pad = ui.push_style_var(StyleVar::WindowPadding([0.0, 0.0]));
        let _border = ui.push_style_var(StyleVar::WindowBorderSize(0.0));
        let _round = ui.push_style_var(StyleVar::WindowRounding(0.0));

        ui.window("##umbra_dockspace_host")
            .position(pos, Condition::Always)
            .size(size, Condition::Always)
            .flags(
                WindowFlags::NO_TITLE_BAR
                    | WindowFlags::NO_RESIZE
                    | WindowFlags::NO_MOVE
                    | WindowFlags::NO_COLLAPSE
                    | WindowFlags::NO_DOCKING
                    | WindowFlags::NO_SCROLLBAR
                    | WindowFlags::NO_SAVED_SETTINGS
                    | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS
                    | WindowFlags::NO_NAV_FOCUS,
            )
            .build(|| {
                let idx = page_index(self.active_page);
                let avail = ui.content_region_avail();
                let dock_size = [avail[0].max(64.0), avail[1].max(64.0)];
                let root_id = Id::from(self.active_page.dockspace_root_id());
                let apply = self.dock_apply[idx];
                let _ = ui
                    .dockspace()
                    .root_id(root_id)
                    .current_window(dock_size)
                    .flags(DockNodeFlags::AUTO_HIDE_TAB_BAR)
                    .layout(&self.dock_layouts[idx], apply)
                    .build();
                self.dock_apply[idx] = DockLayoutApply::IfMissing;
            });
    }

    fn draw_panels(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let floating_class = WindowClass::new(Id::from(0x554D_9001))
            .viewport_flags_override_set(WindowClassViewportFlags::NO_AUTO_MERGE)
            .docking_allow_unclassed(false);

        let page = self.active_page;
        let panels = self.visible_dock_panels(page);
        let title_padding_zero = [metrics.padding_px * 0.5, metrics.padding_px * 0.5];
        let mouse_down = ui.is_mouse_down(MouseButton::Left);

        for panel in panels {
            if self.floating_panels.contains_key(&panel) {
                continue;
            }
            let Some(key) = self.window_keys.get(&(page, panel)).cloned() else {
                continue;
            };
            let title = self.strings.panel_title(panel).to_owned();
            let mut is_torn = false;
            let mut undock_placement: Option<([f32; 2], [f32; 2])> = None;
            let mut just_undocked = false;
            if let Some(torn) = self.torn_off.get_mut(&(page, panel)) {
                is_torn = true;
                ui.set_next_window_class(&floating_class);
                if torn.needs_undock {
                    ui.set_next_window_dock_id(Id::from(0));
                    undock_placement = Some((torn.desktop_pos, torn.size));
                    torn.needs_undock = false;
                    just_undocked = true;
                }
            }

            let _pad = ui.push_style_var(StyleVar::WindowPadding(title_padding_zero));
            // New panels must not steal focus: a focused window becomes the selected tab of its stack.
            let flags = WindowFlags::NO_COLLAPSE | WindowFlags::NO_FOCUS_ON_APPEARING;
            let mut builder = ui.window(key.label(&title)).flags(flags);
            if let Some((pos, sz)) = undock_placement {
                builder = builder.position(pos, Condition::Always).size(sz, Condition::Always);
            }
            let obs = builder.build(|| {
                let pctx = PanelRenderCtx {
                    page,
                    panel,
                    is_torn_off: is_torn,
                    theme: &self.theme,
                    metrics,
                    strings: &self.strings,
                    handles: &self.handles,
                };
                render_panel_body(
                    ui,
                    &pctx,
                    &mut self.viewer,
                    &self.deliver_probe,
                    &mut self.deliver_settings,
                    &mut self.panel_content,
                    self.current_project.as_ref().map(|(_, p)| p),
                )
            });
            if let Some(obs) = obs {
                if obs.is_docked && obs.dock_id.raw() != 0 {
                    self.saved_dock_ids.insert((page, panel), obs.dock_id);
                }
                if obs.is_focused {
                    self.focused_panel = Some(panel);
                }
                if is_torn
                    && !just_undocked
                    && obs.is_focused
                    && mouse_down
                    && let Some(torn) = self.torn_off.get_mut(&(page, panel))
                {
                    torn.desktop_pos = obs.pos;
                    torn.size = obs.size;
                    torn.user_moved = true;
                }
                if let Some(action) = obs.action {
                    self.pending_actions.push((page, action));
                }
                self.last_observations.insert((page, panel), obs);
            }
        }

        // Cross-page floating OS windows (`WorkspacePreset::floating`).
        let floating_list: Vec<(Panel, TornOffState)> =
            self.floating_panels.iter().map(|(&p, s)| (p, s.clone())).collect();
        for (panel, mut torn) in floating_list {
            let Some(key) = self.floating_keys.get(&panel).cloned() else {
                continue;
            };
            let title = self.strings.panel_title(panel).to_owned();
            ui.set_next_window_class(&floating_class);
            let mut placement = None;
            let mut just_undocked = false;
            if torn.needs_undock {
                ui.set_next_window_dock_id(Id::from(0));
                placement = Some((torn.desktop_pos, torn.size));
                torn.needs_undock = false;
                just_undocked = true;
                self.floating_panels.insert(panel, torn.clone());
            }
            let _pad = ui.push_style_var(StyleVar::WindowPadding(title_padding_zero));
            let mut builder = ui.window(key.label(&title)).flags(WindowFlags::NO_COLLAPSE);
            if let Some((pos, sz)) = placement {
                builder = builder.position(pos, Condition::Always).size(sz, Condition::Always);
            }
            let obs = builder.build(|| {
                let pctx = PanelRenderCtx {
                    page,
                    panel,
                    is_torn_off: true,
                    theme: &self.theme,
                    metrics,
                    strings: &self.strings,
                    handles: &self.handles,
                };
                render_panel_body(
                    ui,
                    &pctx,
                    &mut self.viewer,
                    &self.deliver_probe,
                    &mut self.deliver_settings,
                    &mut self.panel_content,
                    self.current_project.as_ref().map(|(_, p)| p),
                )
            });
            if let Some(obs) = obs {
                if obs.is_focused {
                    self.focused_panel = Some(panel);
                }
                if !just_undocked
                    && obs.is_focused
                    && mouse_down
                    && let Some(entry) = self.floating_panels.get_mut(&panel)
                {
                    entry.desktop_pos = obs.pos;
                    entry.size = obs.size;
                    entry.user_moved = true;
                }
                if let Some(action) = obs.action {
                    self.pending_actions.push((page, action));
                }
                self.last_floating_observations.insert(panel, obs);
            }
        }
    }

    fn draw_about_dialog(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let modal_title = format!("About {}###about_umbra", self.strings.app.name);
        let mut opened = self.about_open;
        ui.window(&modal_title)
            .size([420.0 * metrics.dpi_scale, 220.0 * metrics.dpi_scale], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                let win_pos = ui.window_pos();
                crate::panels::draw_icon(
                    ui,
                    self.handles.icon_atlas_tex,
                    icons::find("tools/lamp"),
                    [win_pos[0] + metrics.padding_px * 2.0, win_pos[1] + metrics.padding_px * 4.0],
                    [
                        win_pos[0] + metrics.padding_px * 2.0 + 36.0 * metrics.dpi_scale,
                        win_pos[1] + metrics.padding_px * 4.0 + 36.0 * metrics.dpi_scale,
                    ],
                    self.theme.colors.accent,
                );
                ui.set_cursor_pos([
                    metrics.padding_px * 3.0 + 36.0 * metrics.dpi_scale,
                    metrics.padding_px * 3.0,
                ]);
                ui.text(&self.strings.app.name);
                ui.set_cursor_pos([
                    metrics.padding_px * 3.0 + 36.0 * metrics.dpi_scale,
                    metrics.padding_px * 3.0 + metrics.font_body_px * 1.4,
                ]);
                ui.text(&self.strings.app.tagline);
                ui.spacing();
                ui.separator();
                ui.spacing();
                ui.text(format!(
                    "Project format v{} | Engine RGBA32F",
                    umbra_core::PROJECT_FORMAT_VERSION
                ));
                ui.text(&self.strings.app.about_copyright);
            });
        self.about_open = opened;
    }

    fn draw_command_palette(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut opened = self.command_palette_open;
        let vp = ui.main_viewport();
        let vp_pos = vp.pos();
        let vp_size = vp.size();
        let pal_w = (540.0 * metrics.dpi_scale).min(vp_size[0] - 32.0).max(320.0);
        let pal_h = (380.0 * metrics.dpi_scale).min(vp_size[1] - 64.0).max(240.0);
        let pal_pos =
            [vp_pos[0] + (vp_size[0] - pal_w) * 0.5, vp_pos[1] + 92.0 * metrics.dpi_scale];

        let mut matches: Vec<(i32, &'static crate::commands::CommandSpec)> = COMMAND_SPECS
            .iter()
            .filter_map(|spec| {
                let sc = self.keymap.primary_shortcut(spec.id).unwrap_or("");
                let hay = format!(
                    "{} {} {} {} {}",
                    spec.title,
                    spec.id,
                    spec.category,
                    spec.context.label(),
                    sc
                );
                fuzzy_match_score(&self.command_palette_query, &hay).map(|s| {
                    let active_bonus = if spec.availability.is_active() { 100 } else { 0 };
                    (s + active_bonus, spec)
                })
            })
            .collect();
        matches.sort_by(|(sa, a), (sb, b)| sb.cmp(sa).then_with(|| a.title.cmp(b.title)));
        if matches.is_empty() {
            self.command_palette_selection = 0;
        } else if self.command_palette_selection >= matches.len() {
            self.command_palette_selection = matches.len() - 1;
        }

        let mut execute_cmd: Option<&'static str> = None;
        ui.window("Command Palette###command_palette")
            .position(pal_pos, Condition::Appearing)
            .size([pal_w, pal_h], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                if self.command_palette_focus_input {
                    ui.set_keyboard_focus_here();
                    self.command_palette_focus_input = false;
                }
                let enter_pressed = ui
                    .input_text("##palette_search", &mut self.command_palette_query)
                    .hint("Filter commands, scopes, or shortcuts...")
                    .flags(InputTextFlags::AUTO_SELECT_ALL | InputTextFlags::ENTER_RETURNS_TRUE)
                    .build();

                if !matches.is_empty() {
                    if ui.is_key_pressed_with_repeat(Key::DownArrow, true) {
                        self.command_palette_selection =
                            (self.command_palette_selection + 1) % matches.len();
                    } else if ui.is_key_pressed_with_repeat(Key::UpArrow, true) {
                        self.command_palette_selection = self
                            .command_palette_selection
                            .checked_sub(1)
                            .unwrap_or(matches.len() - 1);
                    }
                    if enter_pressed {
                        execute_cmd = Some(matches[self.command_palette_selection].1.id);
                    }
                }

                ui.separator();
                let list_h = (pal_h - 88.0 * metrics.dpi_scale).max(120.0);
                ui.child_window("##palette_results").size([0.0, list_h]).border(true).build(|| {
                    for (idx, (_, spec)) in matches.iter().enumerate() {
                        let is_sel = idx == self.command_palette_selection;
                        let enabled = spec.availability.is_active();
                        let sc = self.keymap.primary_shortcut(spec.id).unwrap_or("");
                        let tag = match spec.availability {
                            CommandAvailability::Active => sc.to_owned(),
                            CommandAvailability::DisabledUntil { task, .. } => {
                                if sc.is_empty() {
                                    format!("[{task}]")
                                } else {
                                    format!("{sc} [{task}]")
                                }
                            }
                        };
                        let label = format!(
                            "[{}] {}  ({})  {}###pal_{}",
                            spec.context.label(),
                            spec.title,
                            spec.id,
                            tag,
                            spec.id
                        );
                        if !enabled {
                            let _col = ui.push_style_color(
                                StyleColor::Text,
                                self.theme.colors.text_dim.to_rgba_f32(),
                            );
                            if ui.selectable_config(&label).selected(is_sel).build() {
                                self.command_palette_selection = idx;
                                execute_cmd = Some(spec.id);
                            }
                        } else if ui.selectable_config(&label).selected(is_sel).build() {
                            self.command_palette_selection = idx;
                            execute_cmd = Some(spec.id);
                        }
                    }
                });

                if let Some((ref status, is_disabled)) = self.last_command_status {
                    let col = if is_disabled {
                        self.theme.colors.warning.to_rgba_f32()
                    } else {
                        self.theme.colors.accent.to_rgba_f32()
                    };
                    ui.text_colored(col, status);
                }
            });

        self.command_palette_open = opened;
        if let Some(cmd_id) = execute_cmd {
            let outcome = self.dispatch_command(cmd_id);
            if matches!(outcome, CommandOutcome::Executed(_)) {
                self.command_palette_open = false;
            }
        }
    }

    fn draw_keyboard_customization_dialog(
        &mut self,
        ui: &Ui,
        metrics: &crate::theme::ScaledMetrics,
    ) {
        let mut opened = self.keyboard_dialog_open;
        let vp = ui.main_viewport();
        let vp_pos = vp.pos();
        let vp_size = vp.size();
        let dlg_w = (940.0 * metrics.dpi_scale).min(vp_size[0] - 32.0).max(580.0);
        let dlg_h = (640.0 * metrics.dpi_scale).min(vp_size[1] - 48.0).max(400.0);
        let dlg_pos =
            [vp_pos[0] + (vp_size[0] - dlg_w) * 0.5, vp_pos[1] + (vp_size[1] - dlg_h) * 0.5];

        let mut switch_preset: Option<KeymapPresetId> = None;
        let mut save_overlay_clicked = false;
        let mut clear_overlay_clicked = false;
        let mut add_chord_req: Option<(String, String)> = None;
        let mut remove_chord_req: Option<(String, String)> = None;

        ui.window("Keyboard Customization###keyboard_customization")
            .position(dlg_pos, Condition::Appearing)
            .size([dlg_w, dlg_h], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                // Header: runtime preset switching + user overlay actions + conflict count.
                ui.text("Preset:");
                for id in KeymapPresetId::ALL {
                    ui.same_line();
                    let active = self.keymap_preset == id;
                    let col = if active {
                        self.theme.colors.accent.to_rgba_f32()
                    } else {
                        self.theme.colors.tile.to_rgba_f32()
                    };
                    let _btn = ui.push_style_color(StyleColor::Button, col);
                    if ui.button(id.display_name()) {
                        switch_preset = Some(id);
                    }
                }
                ui.same_line();
                if ui.button("Save Overlay") {
                    save_overlay_clicked = true;
                }
                ui.same_line();
                if ui.button("Reset Overlay") {
                    clear_overlay_clicked = true;
                }

                let same_conflicts = self
                    .keymap
                    .conflicts
                    .iter()
                    .filter(|c| c.kind == ConflictKind::SameContext)
                    .count();
                let shadow_conflicts = self.keymap.conflicts.len().saturating_sub(same_conflicts);
                ui.same_line();
                if same_conflicts > 0 {
                    ui.text_colored(
                        self.theme.colors.error.to_rgba_f32(),
                        format!("Conflicts: {same_conflicts} ({shadow_conflicts} shadows)"),
                    );
                } else if shadow_conflicts > 0 {
                    ui.text_colored(
                        self.theme.colors.warning.to_rgba_f32(),
                        format!("0 conflicts ({shadow_conflicts} global shadows)"),
                    );
                } else {
                    ui.text_colored(self.theme.colors.text_mid.to_rgba_f32(), "0 conflicts");
                }

                ui.checkbox("Ctrl", &mut self.keyboard_mod_ctrl);
                ui.same_line();
                ui.checkbox("Alt", &mut self.keyboard_mod_alt);
                ui.same_line();
                ui.checkbox("Shift", &mut self.keyboard_mod_shift);
                ui.same_line();
                let path_text = self.keymap_overlay_path.as_ref().map_or_else(
                    || "Overlay: in-memory (<data>/keymap.toml on save)".to_owned(),
                    |p| format!("Overlay: {}", p.display()),
                );
                ui.text_colored(self.theme.colors.text_dim.to_rgba_f32(), path_text);

                // Visual Keyboard (`EMAD 12.4`).
                let mod_str = {
                    let mut m = String::new();
                    if self.keyboard_mod_ctrl {
                        m.push_str("Ctrl+");
                    }
                    if self.keyboard_mod_alt {
                        m.push_str("Alt+");
                    }
                    if self.keyboard_mod_shift {
                        m.push_str("Shift+");
                    }
                    m.trim_end_matches('+').to_owned()
                };
                self.draw_visual_keyboard(ui, metrics, &mod_str);

                ui.separator();

                // Command List & Inspector.
                let body_h = (dlg_h - 330.0 * metrics.dpi_scale).max(160.0);
                let left_w = (dlg_w * 0.56).max(320.0);
                ui.child_window("##kbd_commands").size([left_w, body_h]).border(true).build(|| {
                    ui.input_text("##kbd_filter", &mut self.keyboard_filter)
                        .hint("Filter command, scope, or shortcut...")
                        .build();

                    let scopes: [Option<CommandContext>; 8] = [
                        None,
                        Some(CommandContext::Global),
                        Some(CommandContext::Page(Page::Media)),
                        Some(CommandContext::Page(Page::Edit)),
                        Some(CommandContext::Page(Page::Stage)),
                        Some(CommandContext::Page(Page::Color)),
                        Some(CommandContext::Page(Page::Audio)),
                        Some(CommandContext::Page(Page::Deliver)),
                    ];
                    for (i, scope) in scopes.into_iter().enumerate() {
                        if i > 0 {
                            ui.same_line();
                        }
                        let lbl = scope.map_or("All", CommandContext::label);
                        let active = self.keyboard_scope_filter == scope;
                        let col = if active {
                            self.theme.colors.accent.to_rgba_f32()
                        } else {
                            self.theme.colors.tile.to_rgba_f32()
                        };
                        let _b = ui.push_style_color(StyleColor::Button, col);
                        if ui.small_button(lbl) {
                            self.keyboard_scope_filter = scope;
                        }
                    }

                    ui.separator();
                    for spec in COMMAND_SPECS {
                        if let Some(scope) = self.keyboard_scope_filter
                            && spec.context != scope
                        {
                            continue;
                        }
                        let chords = self.keymap.chords_for(spec.id);
                        let chord_summary = if chords.is_empty() {
                            "[Unbound]".to_owned()
                        } else {
                            chords.join(", ")
                        };
                        if !self.keyboard_filter.is_empty() {
                            let hay = format!(
                                "{} {} {} {}",
                                spec.title,
                                spec.id,
                                spec.context.label(),
                                chord_summary
                            );
                            if fuzzy_match_score(&self.keyboard_filter, &hay).is_none() {
                                continue;
                            }
                        }
                        let is_sel = self.keyboard_selected_cmd.as_deref() == Some(spec.id);
                        let has_conflict = self.keymap.conflicts.iter().any(|c| {
                            c.kind == ConflictKind::SameContext
                                && (c.existing_command == spec.id
                                    || c.conflicting_command == spec.id)
                        });
                        let status_tag = if has_conflict {
                            " [CONFLICT]".to_owned()
                        } else if let CommandAvailability::DisabledUntil { task, .. } =
                            spec.availability
                        {
                            format!(" [{task}]")
                        } else {
                            String::new()
                        };
                        let row = format!(
                            "[{}] {}  --  {}{status_tag}###kbd_{}",
                            spec.context.label(),
                            spec.title,
                            chord_summary,
                            spec.id
                        );
                        if ui.selectable_config(&row).selected(is_sel).build() {
                            self.keyboard_selected_cmd = Some(spec.id.to_owned());
                        }
                    }
                });

                ui.same_line();
                ui.child_window("##kbd_inspector").size([0.0, body_h]).border(true).build(|| {
                    if let Some(cmd_id) = self.keyboard_selected_cmd.clone()
                        && let Some(spec) = command_spec(&cmd_id)
                    {
                        ui.text_colored(self.theme.colors.text_hi.to_rgba_f32(), spec.title);
                        ui.text_colored(
                            self.theme.colors.text_dim.to_rgba_f32(),
                            format!("{} | Scope: {}", spec.id, spec.context.label()),
                        );
                        match spec.availability {
                            CommandAvailability::Active => {
                                ui.text_colored(
                                    self.theme.colors.accent.to_rgba_f32(),
                                    "Status: Active handler",
                                );
                            }
                            CommandAvailability::DisabledUntil { task, reason } => {
                                ui.text_colored(
                                    self.theme.colors.warning.to_rgba_f32(),
                                    format!("Disabled until {task}: {reason}"),
                                );
                            }
                        }

                        ui.separator();
                        ui.text("Assigned shortcuts:");
                        let existing: Vec<String> = self.keymap.chords_for(&cmd_id).to_vec();
                        if existing.is_empty() {
                            ui.text_colored(self.theme.colors.text_dim.to_rgba_f32(), "(None)");
                        } else {
                            for chord in existing {
                                ui.text(&chord);
                                ui.same_line();
                                if ui.small_button(format!("Remove##rm_{chord}")) {
                                    remove_chord_req = Some((cmd_id.clone(), chord));
                                }
                            }
                        }

                        ui.separator();
                        let cap_lbl = if self.keyboard_capturing {
                            "Press shortcut now (Esc cancels)..."
                        } else {
                            "Capture Key"
                        };
                        if ui.button(cap_lbl) {
                            self.keyboard_capturing = !self.keyboard_capturing;
                        }
                        ui.same_line();
                        ui.input_text("##pending_chord", &mut self.keyboard_pending_chord)
                            .hint("e.g. Ctrl+Shift+K")
                            .build();

                        if !self.keyboard_pending_chord.trim().is_empty() {
                            match normalize_chord(&self.keyboard_pending_chord) {
                                Ok(norm) => {
                                    let preview = self.keymap.preview_conflicts(&cmd_id, &norm);
                                    for c in &preview {
                                        let col = match c.kind {
                                            ConflictKind::SameContext => self.theme.colors.error,
                                            ConflictKind::ShadowsGlobal => {
                                                self.theme.colors.warning
                                            }
                                        };
                                        ui.text_colored(
                                            col.to_rgba_f32(),
                                            format!(
                                                "Conflict ({}): {} already bound to {}",
                                                c.context.label(),
                                                c.chord,
                                                c.existing_command
                                            ),
                                        );
                                    }
                                    if ui.button("Assign Shortcut") {
                                        add_chord_req = Some((cmd_id.clone(), norm));
                                    }
                                }
                                Err(err) => {
                                    ui.text_colored(
                                        self.theme.colors.error.to_rgba_f32(),
                                        format!("Invalid chord: {err}"),
                                    );
                                }
                            }
                        }

                        if !self.keymap.conflicts.is_empty() {
                            ui.separator();
                            ui.text("Active Conflicts & Shadows:");
                            for c in &self.keymap.conflicts {
                                let col = match c.kind {
                                    ConflictKind::SameContext => self.theme.colors.error,
                                    ConflictKind::ShadowsGlobal => self.theme.colors.warning,
                                };
                                ui.text_colored(
                                    col.to_rgba_f32(),
                                    format!(
                                        "[{}] {}: {} vs {}",
                                        c.context.label(),
                                        c.chord,
                                        c.existing_command,
                                        c.conflicting_command
                                    ),
                                );
                            }
                        }
                    }

                    if let Some((ref msg, is_err)) = self.keyboard_status_msg {
                        let col = if is_err {
                            self.theme.colors.error.to_rgba_f32()
                        } else {
                            self.theme.colors.accent.to_rgba_f32()
                        };
                        ui.text_colored(col, msg);
                    }
                });
            });

        self.keyboard_dialog_open = opened;
        if let Some(id) = switch_preset {
            self.set_keymap_preset(id);
        }
        if let Some((cmd, chord)) = remove_chord_req {
            match self.remove_user_binding(&cmd, &chord) {
                Ok(()) => self.keyboard_status_msg = Some((format!("Removed {chord}"), false)),
                Err(e) => self.keyboard_status_msg = Some((format!("{e}"), true)),
            }
        }
        if let Some((cmd, chord)) = add_chord_req {
            match self.add_user_binding(&cmd, &chord) {
                Ok(()) => {
                    self.keyboard_status_msg = Some((format!("Assigned {chord} -> {cmd}"), false));
                    self.keyboard_pending_chord.clear();
                }
                Err(e) => self.keyboard_status_msg = Some((format!("{e}"), true)),
            }
        }
        if clear_overlay_clicked {
            self.keymap_overlay = KeymapOverlay::default();
            if let Err(e) = self.rebuild_active_keymap() {
                self.keyboard_status_msg = Some((format!("{e}"), true));
            } else {
                self.keyboard_status_msg = Some(("Reset user overlay".to_owned(), false));
            }
        }
        if save_overlay_clicked {
            let target = self
                .keymap_overlay_path
                .clone()
                .unwrap_or_else(crate::commands::default_user_overlay_path);
            match self.keymap_overlay.save(&target) {
                Ok(()) => {
                    self.keymap_overlay_path = Some(target.clone());
                    self.keyboard_status_msg =
                        Some((format!("Saved overlay to {}", target.display()), false));
                }
                Err(e) => self.keyboard_status_msg = Some((format!("Save failed: {e}"), true)),
            }
        }
    }

    fn draw_visual_keyboard(
        &mut self,
        ui: &Ui,
        metrics: &crate::theme::ScaledMetrics,
        mod_prefix: &str,
    ) {
        const ROWS: &[&[(&str, &str, f32)]] = &[
            &[
                ("Esc", "Escape", 1.2),
                ("F1", "F1", 1.0),
                ("F2", "F2", 1.0),
                ("F3", "F3", 1.0),
                ("F4", "F4", 1.0),
                ("F5", "F5", 1.0),
                ("F6", "F6", 1.0),
                ("F7", "F7", 1.0),
                ("F8", "F8", 1.0),
                ("F9", "F9", 1.0),
                ("F10", "F10", 1.0),
                ("F11", "F11", 1.0),
                ("F12", "F12", 1.0),
                ("Del", "Delete", 1.3),
            ],
            &[
                ("`", "`", 1.0),
                ("1", "1", 1.0),
                ("2", "2", 1.0),
                ("3", "3", 1.0),
                ("4", "4", 1.0),
                ("5", "5", 1.0),
                ("6", "6", 1.0),
                ("7", "7", 1.0),
                ("8", "8", 1.0),
                ("9", "9", 1.0),
                ("0", "0", 1.0),
                ("-", "-", 1.0),
                ("=", "=", 1.0),
                ("Bksp", "Backspace", 1.8),
            ],
            &[
                ("Tab", "Tab", 1.4),
                ("Q", "Q", 1.0),
                ("W", "W", 1.0),
                ("E", "E", 1.0),
                ("R", "R", 1.0),
                ("T", "T", 1.0),
                ("Y", "Y", 1.0),
                ("U", "U", 1.0),
                ("I", "I", 1.0),
                ("O", "O", 1.0),
                ("P", "P", 1.0),
                ("[", "[", 1.0),
                ("]", "]", 1.0),
                ("\\", "\\", 1.4),
            ],
            &[
                ("Home", "Home", 1.6),
                ("A", "A", 1.0),
                ("S", "S", 1.0),
                ("D", "D", 1.0),
                ("F", "F", 1.0),
                ("G", "G", 1.0),
                ("H", "H", 1.0),
                ("J", "J", 1.0),
                ("K", "K", 1.0),
                ("L", "L", 1.0),
                (";", ";", 1.0),
                ("'", "'", 1.0),
                ("Enter", "Enter", 2.2),
            ],
            &[
                ("End", "End", 1.8),
                ("Z", "Z", 1.0),
                ("X", "X", 1.0),
                ("C", "C", 1.0),
                ("V", "V", 1.0),
                ("B", "B", 1.0),
                ("N", "N", 1.0),
                ("M", "M", 1.0),
                (",", ",", 1.0),
                (".", ".", 1.0),
                ("/", "/", 1.0),
                ("Up", "Up", 1.1),
                ("Space", "Space", 2.4),
            ],
        ];

        let unit = (44.0 * metrics.dpi_scale).max(30.0);
        let key_h = (28.0 * metrics.dpi_scale).max(22.0);
        let _well = ui.push_style_color(StyleColor::ChildBg, self.theme.colors.well.to_rgba_f32());
        let selected_chords: Vec<String> = self
            .keyboard_selected_cmd
            .as_deref()
            .map(|c| self.keymap.chords_for(c).to_vec())
            .unwrap_or_default();

        ui.child_window("##visual_kbd")
            .size([0.0, (ROWS.len() as f32) * (key_h + 6.0) + 16.0])
            .border(true)
            .build(|| {
                for row in ROWS {
                    for (col_idx, (cap, token, span)) in row.iter().enumerate() {
                        if col_idx > 0 {
                            ui.same_line();
                        }
                        let bindings = self.keymap.bindings_for_key_token(token, mod_prefix);
                        let has_same_conflict = self.keymap.conflicts.iter().any(|c| {
                            c.kind == ConflictKind::SameContext
                                && bindings.iter().any(|(ch, _, _)| *ch == c.chord)
                        });
                        let is_selected_key = bindings
                            .iter()
                            .any(|(ch, _, _)| selected_chords.iter().any(|s| s == ch));

                        let bg = if has_same_conflict {
                            self.theme.colors.error
                        } else if is_selected_key {
                            self.theme.colors.accent
                        } else if !bindings.is_empty() {
                            self.theme.colors.selected
                        } else {
                            self.theme.colors.tile
                        };
                        let _col = ui.push_style_color(StyleColor::Button, bg.to_rgba_f32());
                        if ui.button_with_size(format!("{cap}##vk_{token}"), [unit * *span, key_h])
                        {
                            self.keyboard_pending_chord = if mod_prefix.is_empty() {
                                (*token).to_owned()
                            } else {
                                format!("{mod_prefix}+{token}")
                            };
                        }
                        if ui.is_item_hovered() {
                            if bindings.is_empty() {
                                ui.tooltip_text(format!("{token}: unbound"));
                            } else {
                                let lines: Vec<String> = bindings
                                    .iter()
                                    .map(|(ch, ctx, cmd)| {
                                        let title = command_spec(cmd).map_or(*cmd, |s| s.title);
                                        format!("[{}] {ch} -> {title}", ctx.label())
                                    })
                                    .collect();
                                ui.tooltip_text(lines.join("\n"));
                            }
                        }
                    }
                }
            });
    }

    fn draw_preferences_dialog(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut opened = self.preferences_open;
        let mut switch_preset: Option<KeymapPresetId> = None;
        let mut open_kbd = false;
        let mut apply_hw: Option<HardwareApplyRequest> = None;
        let mut save_prefs = false;
        let mut cancel_prefs = false;
        let footer_h = ui.frame_height_with_spacing() * 2.2;

        ui.window("Preferences###umbra_preferences")
            .size([820.0 * metrics.dpi_scale, 520.0 * metrics.dpi_scale], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                let mut tab_idx = self.preferences_tab;
                for (idx, label) in ["System", "User"].into_iter().enumerate() {
                    if idx > 0 {
                        ui.same_line();
                    }
                    let col = if tab_idx == idx {
                        self.theme.colors.accent.to_rgba_f32()
                    } else {
                        self.theme.colors.tile.to_rgba_f32()
                    };
                    let _c = ui.push_style_color(StyleColor::Button, col);
                    if ui.button(format!("{label}##pref_tab_{idx}")) {
                        tab_idx = idx;
                    }
                }
                if self.preferences_tab != tab_idx {
                    self.preferences_category = 0;
                }
                self.preferences_tab = tab_idx;
                ui.separator();
                let cats: &[&str] = if tab_idx == 0 {
                    &prefs::SYSTEM_CATEGORIES
                } else {
                    &prefs::USER_CATEGORIES
                };
                let mut cat = self.preferences_category.min(cats.len() - 1);
                ui.child_window("##pref_cats")
                    .size([190.0 * metrics.dpi_scale, -footer_h])
                    .border(true)
                    .build(|| {
                        for (i, name) in cats.iter().enumerate() {
                            if ui.selectable_config(*name).selected(i == cat).build() {
                                cat = i;
                            }
                        }
                    });
                self.preferences_category = cat;
                ui.same_line();
                ui.child_window("##pref_body").size([0.0, -footer_h]).build(|| {
                if tab_idx == 0 {
                    prefs::draw_system_category(ui, &mut self.prefs_dialog.draft.system, cat);
                } else {
                    prefs::draw_user_category(ui, &mut self.prefs_dialog.draft.user, cat);
                }
                if tab_idx == 1 && cat == 3 {
                    ui.separator();
                    ui.text(format!(
                        "Theme: {} (density {:.2})",
                        self.theme.name, self.theme.metrics.density
                    ));
                    ui.text(format!("Workspace: {}", self.preset.name));
                    ui.separator();
                    ui.text("Keymap Preset:");
                    for id in KeymapPresetId::ALL {
                        ui.same_line();
                        let active = self.keymap_preset == id;
                        let col = if active {
                            self.theme.colors.accent.to_rgba_f32()
                        } else {
                            self.theme.colors.tile.to_rgba_f32()
                        };
                        let _c = ui.push_style_color(StyleColor::Button, col);
                        if ui.button(id.display_name()) {
                            switch_preset = Some(id);
                        }
                    }
                    ui.spacing();
                    if ui.button("Open Keyboard Customization...") {
                        open_kbd = true;
                    }
                } else if tab_idx == 0 && cat == 0 {
                    ui.separator();
                    let st = &self.hardware_status;
                    ui.text(format!(
                        "Active GPU: {} ({}, 0x{:04X}:0x{:04X}, {}, {})",
                        st.active_adapter_name,
                        st.active_vendor_name,
                        st.active_vendor_id,
                        st.active_device_id,
                        st.active_device_type,
                        st.active_backend,
                    ));
                    ui.text(format!(
                        "Driver: {} | Recovery Count: {}",
                        if st.active_driver.is_empty() { "-" } else { &st.active_driver },
                        st.recovery_count
                    ));
                    ui.text(format!(
                        "OS Video Budget: {} (Usage {}) | Render Graph Pool: {}",
                        format_bytes(st.os_budget_bytes),
                        format_usage_bytes(st.os_usage_bytes, st.os_budget_bytes > 0),
                        format_bytes(st.render_graph_budget_bytes),
                    ));
                    let budget_mode = if st.integrated_shared {
                        "Integrated Shared Policy (50% shared cap, 30% graph, proxies >1080p ON)"
                    } else {
                        "Discrete GPU Policy (50% VRAM graph, 20% cache, 25% neural)"
                    };
                    ui.text_colored(self.theme.colors.text_mid.to_rgba_f32(), budget_mode);
                    ui.text(format!(
                        "DXGI Budget Notification: {} (events: {})",
                        if st.budget_watcher_registered { "Registered" } else { "Unavailable" },
                        st.budget_change_events,
                    ));
                    if let Some(ref notice) = st.last_notice {
                        ui.text_colored(self.theme.colors.warning.to_rgba_f32(), notice);
                    }
                    ui.separator();

                    ui.text("Backend:");
                    for b in HardwareBackendChoice::ALL {
                        ui.same_line();
                        let active = self.hardware_selected_backend == b;
                        let col = if active {
                            self.theme.colors.accent.to_rgba_f32()
                        } else {
                            self.theme.colors.tile.to_rgba_f32()
                        };
                        let _c = ui.push_style_color(StyleColor::Button, col);
                        if ui.button(format!("{}##hw_bk_{}", b.label(), b.cli_value())) {
                            self.hardware_selected_backend = b;
                        }
                    }

                    ui.text("Adapter Selector:");
                    for (label, sel) in
                        [("Auto (Prefer Discrete)", "auto"), ("WARP (Software)", "warp")]
                    {
                        ui.same_line();
                        let active = self.hardware_selected_selector.eq_ignore_ascii_case(sel);
                        let col = if active {
                            self.theme.colors.accent.to_rgba_f32()
                        } else {
                            self.theme.colors.tile.to_rgba_f32()
                        };
                        let _c = ui.push_style_color(StyleColor::Button, col);
                        if ui.button(format!("{label}##hw_sel_{sel}")) {
                            self.hardware_selected_selector = sel.to_owned();
                        }
                    }

                    let list_h = (160.0 * metrics.dpi_scale).max(110.0);
                    ui.child_window("##hw_adapters_list").size([0.0, list_h]).border(true).build(
                        || {
                            for ad in &st.adapters {
                                let idx_str = ad.index.to_string();
                                let selected = self.hardware_selected_selector == idx_str
                                    || self.hardware_selected_selector.eq_ignore_ascii_case(&ad.name);
                                let row = format!(
                                    "[{}] {} ({} 0x{:04X}:0x{:04X}, {}, {}) MaxTex={} Budget={} GraphPool={}",
                                    ad.index,
                                    ad.name,
                                    ad.vendor_name,
                                    ad.vendor_id,
                                    ad.device_id,
                                    ad.backend,
                                    ad.device_type,
                                    ad.max_tex_2d,
                                    format_bytes(ad.os_budget_bytes),
                                    format_bytes(ad.render_graph_budget_bytes),
                                );
                                if ui.selectable_config(&row).selected(selected).build() {
                                    self.hardware_selected_selector = idx_str;
                                }
                            }
                        },
                    );

                    ui.spacing();
                    let _c = ui.push_style_color(
                        StyleColor::Button,
                        self.theme.colors.accent.to_rgba_f32(),
                    );
                    if ui.button("Apply Hardware Selection") {
                        apply_hw = Some(HardwareApplyRequest {
                            backend: self.hardware_selected_backend,
                            adapter_selector: self.hardware_selected_selector.clone(),
                        });
                    }
                }
                });
                ui.separator();
                if ui.button("Cancel##prefs") {
                    cancel_prefs = true;
                }
                ui.same_line();
                if ui.button("Save##prefs") {
                    save_prefs = true;
                }
                if let Some((text, _)) = &self.prefs_status {
                    ui.text_colored(self.theme.colors.warning.to_rgba_f32(), text);
                }
            });
        if save_prefs {
            let _ = self.save_preferences();
            opened = self.preferences_open;
        } else if cancel_prefs || !opened {
            self.cancel_preferences();
            opened = false;
        }

        self.preferences_open = opened;
        if let Some(id) = switch_preset {
            self.set_keymap_preset(id);
        }
        if open_kbd {
            self.preferences_open = false;
            self.open_keyboard_customization();
        }
        if let Some(req) = apply_hw {
            self.pending_hardware_apply = Some(req);
        }
    }

    fn draw_save_workspace_dialog(&mut self, ui: &Ui, metrics: &crate::theme::ScaledMetrics) {
        let mut opened = self.save_workspace_open;
        let mut submit = false;
        let mut close_now = false;
        let slug = slugify_preset_name(&self.save_workspace_name);
        let dir = self
            .user_workspaces_dir
            .clone()
            .unwrap_or_else(crate::workspace::default_user_workspaces_dir);
        let dest = dir.join(format!("{slug}.toml"));

        ui.window("Save Workspace Preset###save_workspace_dialog")
            .size([440.0 * metrics.dpi_scale, 180.0 * metrics.dpi_scale], Condition::Appearing)
            .opened(&mut opened)
            .flags(WindowFlags::NO_RESIZE | WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING)
            .build(|| {
                ui.text("Preset Name:");
                if ui
                    .input_text("##save_ws_name", &mut self.save_workspace_name)
                    .flags(InputTextFlags::AUTO_SELECT_ALL | InputTextFlags::ENTER_RETURNS_TRUE)
                    .build()
                {
                    submit = true;
                }
                ui.text_colored(
                    self.theme.colors.text_dim.to_rgba_f32(),
                    format!("Destination: {}", dest.display()),
                );
                ui.separator();
                if ui.button("Save") {
                    submit = true;
                }
                ui.same_line();
                if ui.button("Cancel") {
                    close_now = true;
                }
                if let Some((ref msg, is_err)) = self.workspace_status_msg {
                    let col = if is_err {
                        self.theme.colors.error.to_rgba_f32()
                    } else {
                        self.theme.colors.accent.to_rgba_f32()
                    };
                    ui.text_colored(col, msg);
                }
            });

        self.save_workspace_open = opened && !close_now;
        if submit {
            let name = self.save_workspace_name.clone();
            match self.save_workspace_preset_to_dir(&name, &dir) {
                Ok(_) => {
                    self.save_workspace_open = false;
                }
                Err(err) => {
                    self.workspace_status_msg = Some((err, true));
                }
            }
        }
    }
}

fn restore_panel_in_dock_tree(
    tree: &DockNode,
    panel: Panel,
    preset_page: Option<&PageLayout>,
) -> DockNode {
    if tree.panels().contains(&panel) {
        return tree.clone();
    }
    // Check if the preset explicitly places `panel` in a sibling tab group or split.
    if let Some(pl) = preset_page
        && pl.dock.panels().contains(&panel)
    {
        let mut merged = pl.dock.clone();
        for p in pl.dock.panels() {
            if p != panel
                && !tree.panels().contains(&p)
                && let Some(trimmed) = merged.clone().without_panel(p)
            {
                merged = trimmed;
            }
        }
        return merged;
    }
    DockNode::hsplit(0.75, tree.clone(), DockNode::tabs(&[panel]))
}

fn subtree_bounds(node: &DockNode, obs: &HashMap<Panel, PanelObservation>) -> Option<[f32; 4]> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut found = false;
    for p in node.panels() {
        if let Some(o) = obs.get(&p)
            && o.size[0] > 0.0
            && o.size[1] > 0.0
        {
            min_x = min_x.min(o.pos[0]);
            min_y = min_y.min(o.pos[1]);
            max_x = max_x.max(o.pos[0] + o.size[0]);
            max_y = max_y.max(o.pos[1] + o.size[1]);
            found = true;
        }
    }
    found.then_some([min_x, min_y, max_x, max_y])
}

fn capture_live_dock_tree(node: &DockNode, obs: &HashMap<Panel, PanelObservation>) -> DockNode {
    match node {
        DockNode::Tabs { panels, active } => {
            DockNode::Tabs { panels: panels.clone(), active: *active }
        }
        DockNode::Split { dir, ratio, a, b } => {
            let next_a = capture_live_dock_tree(a, obs);
            let next_b = capture_live_dock_tree(b, obs);
            let mut live_ratio = *ratio;
            if let (Some(ba), Some(bb)) =
                (subtree_bounds(&next_a, obs), subtree_bounds(&next_b, obs))
            {
                let (span_a, total_span) = match dir {
                    Split::Horizontal => (ba[2] - ba[0], (bb[2].max(ba[2]) - ba[0].min(bb[0]))),
                    Split::Vertical => (ba[3] - ba[1], (bb[3].max(ba[3]) - ba[1].min(bb[1]))),
                };
                if total_span > 32.0 {
                    let measured = (span_a / total_span).clamp(0.05, 0.95);
                    if (measured - *ratio).abs() > 0.025 {
                        live_ratio = (measured * 10_000.0).round() / 10_000.0;
                    }
                }
            }
            DockNode::Split {
                dir: *dir,
                ratio: live_ratio,
                a: Box::new(next_a),
                b: Box::new(next_b),
            }
        }
    }
}

/// Position of `page` in [`Page::ALL`].
fn page_index(page: Page) -> usize {
    Page::ALL.iter().position(|p| *p == page).unwrap_or(0)
}

fn dock_node_to_layout(
    node: &DockNode,
    page: Page,
    keys: &HashMap<(Page, Panel), WindowKey>,
) -> Result<DockLayout, ShellError> {
    match node {
        DockNode::Tabs { panels, .. } => {
            let mut ks = Vec::with_capacity(panels.len());
            for p in panels {
                let k = keys
                    .get(&(page, *p))
                    .ok_or(ShellError::Context(ContextError::MissingRootId))?;
                ks.push(k.clone());
            }
            Ok(DockLayout::Tabs(ks))
        }
        DockNode::Split { dir, ratio, a, b } => {
            let split = match dir {
                Split::Horizontal => DockSplit::Left,
                Split::Vertical => DockSplit::Up,
            };
            Ok(DockLayout::split(
                split,
                *ratio,
                dock_node_to_layout(a, page, keys)?,
                dock_node_to_layout(b, page, keys)?,
            ))
        }
    }
}

/// Undoable Color page grade snapshot command (`M4-04`).
#[derive(Debug)]
struct ColorGradeEdit {
    label: String,
    before: Vec<(umbra_core::color_graph::GradeOwner, umbra_core::color_graph::Grade)>,
    after: Vec<(umbra_core::color_graph::GradeOwner, umbra_core::color_graph::Grade)>,
    before_has_grade: Vec<(umbra_core::ids::ClipId, bool)>,
    after_has_grade: Vec<(umbra_core::ids::ClipId, bool)>,
}

impl umbra_core::command::Command for ColorGradeEdit {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn apply(&mut self, project: &mut umbra_core::project::Project) -> umbra_core::CoreResult<()> {
        project.grades = self.after.clone();
        for &(cid, flag) in &self.after_has_grade {
            for tl in &mut project.timelines {
                for t in &mut tl.video_tracks {
                    if let Some(c) = t.clips.iter_mut().find(|c| c.id == cid) {
                        c.has_grade = flag;
                    }
                }
            }
        }
        Ok(())
    }

    fn revert(&mut self, project: &mut umbra_core::project::Project) -> umbra_core::CoreResult<()> {
        project.grades = self.before.clone();
        for &(cid, flag) in &self.before_has_grade {
            for tl in &mut project.timelines {
                for t in &mut tl.video_tracks {
                    if let Some(c) = t.clips.iter_mut().find(|c| c.id == cid) {
                        c.has_grade = flag;
                    }
                }
            }
        }
        Ok(())
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::builtin_presets;

    #[test]
    fn all_builtin_presets_translate_to_valid_dock_layouts()
    -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        for (_stem, preset) in builtin_presets() {
            let shell = UiShellState::new(preset, theme.clone(), strings.clone())?;
            for layout in &shell.dock_layouts {
                layout.validate()?;
            }
        }
        Ok(())
    }

    #[test]
    fn dispatcher_handles_pages_keymap_switching_and_disabled_states()
    -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell = UiShellState::new(preset, theme, strings)?;

        assert_eq!(shell.dispatch_command("page.color"), CommandOutcome::Executed("page.color"));
        assert_eq!(shell.active_page(), Page::Color);

        assert_eq!(
            shell.dispatch_command("window.keymap_premiere"),
            CommandOutcome::Executed("window.keymap_premiere")
        );
        assert_eq!(shell.keymap_preset(), KeymapPresetId::Premiere);
        assert_eq!(shell.keymap().resolve(Page::Media, "Alt+Shift+4"), Some("page.color"));

        // Undo needs an open project.
        let undo = shell.dispatch_command("app.undo");
        assert!(matches!(undo, CommandOutcome::Failed { id: "app.undo", .. }));
        Ok(())
    }

    #[test]
    fn workspace_load_missing_monitor_and_export_roundtrip()
    -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        let default_preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell = UiShellState::new(default_preset, theme, strings)?;

        // Single monitor laptop loading `dual-monitor-grading` (Monitor 1 missing -> primary).
        shell.set_monitors(vec![MonitorBounds {
            index: 0,
            origin: [0, 0],
            size: [1920, 1080],
            is_primary: true,
        }]);
        assert_eq!(
            shell.dispatch_command("window.load_workspace_dual"),
            CommandOutcome::Executed("window.load_workspace_dual")
        );
        assert!(shell.used_missing_monitor_fallback());
        assert!(shell.is_panel_torn_off(Page::Color, Panel::Scopes));

        // Save exported preset to temp dir, reload, and confirm normalized equality (`VG-UI-003`).
        let tmp_dir = std::env::temp_dir().join("umbra_test_shell_ws_export");
        let saved_path = shell.save_workspace_preset_to_dir("Dual Monitor Grading", &tmp_dir)?;
        let reloaded = WorkspacePreset::load_from_path(&saved_path)?.normalized();
        let loaded = builtin_presets()
            .into_iter()
            .find(|(s, _)| *s == "dual-monitor-grading")
            .ok_or("missing preset")?
            .1
            .normalized();
        assert_eq!(reloaded.to_toml_string()?, loaded.to_toml_string()?);

        // Switching to compact-laptop switches theme density too.
        assert_eq!(
            shell.dispatch_command("window.load_workspace_compact"),
            CommandOutcome::Executed("window.load_workspace_compact")
        );
        assert_eq!(shell.theme.name, "Umbra Dark Compact");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        Ok(())
    }

    #[test]
    fn preferences_hardware_state_roundtrip() -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        let default_preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell = UiShellState::new(default_preset, theme, strings)?;
        shell.open_preferences_hardware();
        shell.set_hardware_selection(HardwareBackendChoice::Vulkan, "intel");
        shell.viewer_mut().set_notice("GPU device recovered after device loss");
        assert!(shell.viewer().notice.is_some());
        shell.viewer_mut().clear_notice();
        assert!(shell.viewer().notice.is_none());
        assert_eq!(shell.hardware_selected_backend, HardwareBackendChoice::Vulkan);
        assert_eq!(shell.hardware_selected_selector, "intel");
        Ok(())
    }

    /// M3-00b Accept (Project Settings half): every listed field round-trips through the
    /// `.umbra` file and Cancel leaves it byte-identical.
    #[test]
    fn project_settings_round_trip_and_cancel_is_byte_identical()
    -> Result<(), Box<dyn std::error::Error>> {
        use umbra_core::project::{
            ColorScience, MismatchedResolution, OutputSpace, RenderCacheMode, ResizeFilter,
        };
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        let default_preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell = UiShellState::new(default_preset, theme, strings)?;
        assert!(!shell.open_project_settings(), "needs a loaded project");
        let root = std::env::temp_dir().join(format!(
            "umbra-shell-ps-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()
        ));
        shell.configure_project_library(
            umbra_core::library::ProjectLibrary::open(&root)?,
            root.join("exports"),
            false,
        );
        shell.apply_project_manager_action(PmAction::CreateProject("Settings".into()))?;
        let key = shell.project_manager.selected.clone().ok_or("selected")?;
        shell.apply_project_manager_action(PmAction::Open(key.clone()))?;
        let file = shell.project_library.as_ref().ok_or("library")?.project_path(&key)?;
        let before = std::fs::read(&file)?;

        assert!(shell.open_project_settings());
        let draft = shell.project_settings_draft_mut().ok_or("draft")?;
        draft.timeline_width = 1920;
        draft.timeline_height = 1080;
        draft.pixel_aspect = umbra_core::time::Rational { num: 2, den: 1 };
        draft.frame_rate = umbra_core::time::Rational::FPS_29_97;
        draft.audio_sample_rate = 96_000;
        draft.image_scaling.mismatched_resolution = MismatchedResolution::CenterCropNoResize;
        draft.image_scaling.resize_filter = ResizeFilter::Bilinear;
        draft.color_science = ColorScience::AcesCct;
        draft.output_space = OutputSpace::Rec2100Hlg;
        draft.ocio_config = "configs/show.ocio".into();
        draft.general.timeline_start_timecode = "00:59:50;00".into();
        draft.general.use_embedded_timecode = false;
        draft.general.assist_reel_names = true;
        draft.capture_playback.render_cache = RenderCacheMode::User;
        draft.capture_playback.show_all_frames = true;
        draft.proxy_preset = "dnxhr_lb_quarter".into();
        let expected = draft.clone();
        shell.cancel_project_settings();
        assert_eq!(std::fs::read(&file)?, before, "Cancel leaves the project byte-identical");

        assert!(shell.open_project_settings());
        *shell.project_settings_draft_mut().ok_or("draft")? = expected.clone();
        shell.project_settings_draft_mut().ok_or("draft")?.general.timeline_start_timecode =
            "25:00:00:00".into();
        assert!(shell.save_project_settings().is_err(), "invalid draft is refused");
        assert_eq!(std::fs::read(&file)?, before);
        *shell.project_settings_draft_mut().ok_or("draft")? = expected.clone();
        shell.save_project_settings()?;
        assert!(!shell.project_settings_open);
        assert_eq!(umbra_core::io::load(&file)?.settings, expected, "every field round-trips");
        assert_eq!(shell.current_project().map(|p| &p.settings), Some(&expected));

        // Preferences dialog: Cancel does not write, Save does.
        let prefs_path = root.join("preferences.toml");
        shell.configure_preferences(prefs_path.clone())?;
        shell.preferences_draft_mut().user.ui_settings.reload_last_project = true;
        shell.cancel_preferences();
        assert!(!prefs_path.exists());
        assert!(!shell.preferences().user.ui_settings.reload_last_project);
        shell.preferences_draft_mut().user.ui_settings.reload_last_project = true;
        shell.save_preferences()?;
        assert!(Preferences::load(&prefs_path)?.user.ui_settings.reload_last_project);

        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn audio_clock_drives_record_playback_and_counts_drops() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicI64, Ordering};
        struct Fake(Arc<AtomicI64>);
        impl AudioClock for Fake {
            fn frame(&self, _: umbra_core::time::Rational) -> i64 {
                self.0.load(Ordering::Relaxed)
            }
        }
        let fps = umbra_core::time::Rational::FPS_24;
        let now = Arc::new(AtomicI64::new(10));
        let mut a = AudioPlayback::default();
        let mut rec = umbra_core::transport::Transport::new(100);
        rec.seek(10);
        rec.toggle_play();
        let starts = std::cell::Cell::new(0);
        let start = |f: i64| {
            starts.set(starts.get() + 1);
            assert_eq!(f, now.load(Ordering::Relaxed));
            Some(Ok(Box::new(Fake(Arc::clone(&now))) as Box<dyn AudioClock>))
        };
        assert!(a.drive(&mut rec, 10, fps, start).is_none());
        now.store(11, Ordering::Relaxed);
        a.drive(&mut rec, 10, fps, start);
        now.store(14, Ordering::Relaxed); // a late UI frame: 12 and 13 never shown
        a.drive(&mut rec, 11, fps, start);
        assert_eq!((rec.position, a.dropped, starts.get()), (14, 2, 1));
        // A seek while playing restarts audio at the new frame.
        rec.position = 50;
        now.store(50, Ordering::Relaxed);
        a.drive(&mut rec, 50, fps, start);
        assert_eq!((rec.position, a.dropped, starts.get()), (50, 0, 2));
        // The end stops playback; stopping drops the clock.
        now.store(500, Ordering::Relaxed);
        a.drive(&mut rec, 50, fps, start);
        assert_eq!((rec.position, rec.speed), (99, 0.0));
        a.drive(&mut rec, 99, fps, start);
        assert!(a.running.is_none());
        // A failed start reports once and leaves the wall clock in charge for the run.
        rec.seek(0);
        rec.toggle_play();
        let fail = |_| Some(Err::<Box<dyn AudioClock>, _>("no device".to_owned()));
        assert_eq!(a.drive(&mut rec, 0, fps, fail).as_deref(), Some("no device"));
        rec.position = 3;
        assert!(a.drive(&mut rec, 0, fps, fail).is_none());
        assert_eq!(rec.position, 3);
    }

    /// Project with clips "a" (timecode 1000) and "b" (timecode 990) of 100 frames with audio,
    /// and an empty 24 fps timeline.
    fn cut_fixture()
    -> Result<(UiShellState, [umbra_core::ids::MediaId; 2]), Box<dyn std::error::Error>> {
        let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell =
            UiShellState::new(preset, Theme::builtin("umbra-dark")?, LocaleStrings::builtin_en()?)?;
        let mut p = umbra_core::project::Project::new("Cut");
        let mut ids = Vec::new();
        for (name, tc) in [("a", 1000), ("b", 990)] {
            let id = crate::cut_page::tests::item(&mut p.media_pool, name, 100, tc);
            if let Some(m) = p.media_pool.items.iter_mut().find(|m| m.id == id) {
                m.metadata.audio_channels = 2;
            }
            ids.push(id);
        }
        let tl = umbra_core::timeline::Timeline::new("T", umbra_core::time::Rational::FPS_24);
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        shell.current_project = Some(("k".into(), p));
        Ok((shell, [ids[0], ids[1]]))
    }

    /// Load `clip` in the source viewer with marks, put the playhead and the timeline marks.
    fn cue(
        s: &mut UiShellState,
        clip: umbra_core::ids::MediaId,
        src: (i64, i64),
        playhead: i64,
        tl_marks: (Option<i64>, Option<i64>),
    ) {
        let pool = s.current_project().map(|p| p.media_pool.clone());
        s.panel_content.pool_selected = vec![clip];
        s.panel_content.sync_source_clip(pool.as_ref());
        s.panel_content.source.mark_in = Some(src.0);
        s.panel_content.source.mark_out = Some(src.1);
        s.panel_content.record.position = playhead;
        if let Some((_, p)) = s.current_project.as_mut() {
            p.timelines[0].in_point = tl_marks.0;
            p.timelines[0].out_point = tl_marks.1;
        }
    }

    type Summary = Vec<(String, Vec<(String, i64, i64, i64, f64)>)>;
    /// Command, source clip, source marks, playhead, timeline marks.
    type Step =
        (&'static str, umbra_core::ids::MediaId, (i64, i64), i64, (Option<i64>, Option<i64>));

    /// Tracks and clips without ids: name, start, duration, source In, zoom.
    fn summary(s: &UiShellState) -> Summary {
        let Some(tl) = s.current_project().map(|p| &p.timelines[0]) else { return Vec::new() };
        tl.video_tracks
            .iter()
            .chain(&tl.audio_tracks)
            .map(|t| {
                let clips = t.clips.iter().map(|c| {
                    let zoom = umbra_core::params::get(c, "zoom_x").unwrap_or(1.0);
                    (c.name.clone(), c.range.start, c.range.duration, c.source_in, zoom)
                });
                (t.name.clone(), clips.collect())
            })
            .collect()
    }

    /// M3-PAR [RM21 p.900, p.902]: Select Clips Forward includes the clip under the playhead (Y on
    /// the patched track, Alt+Y on all tracks); U cycles outgoing half, incoming half, whole edit.
    #[test]
    fn select_forward_and_edit_side_cycle_follow_resolve() -> Result<(), Box<dyn std::error::Error>>
    {
        let (mut s, [a, b]) = cut_fixture()?;
        for (clip, playhead) in [(a, 0), (b, 48)] {
            cue(&mut s, clip, (0, 47), playhead, (None, None));
            assert_eq!(s.dispatch_command("edit.insert"), CommandOutcome::Executed("edit.insert"));
        }
        let ids: Vec<_> = s.current_project().map_or(Vec::new(), |p| {
            p.timelines[0].video_tracks[0].clips.iter().map(|c| c.id).collect()
        });
        assert_eq!(ids.len(), 2);
        s.panel_content.record.position = 10;
        let _ = s.dispatch_command("edit.select_clips_forward_track");
        assert_eq!(s.panel_content.timeline.selected, ids, "Y: the clip under the playhead and on");
        let _ = s.dispatch_command("edit.select_clips_forward");
        assert_eq!(s.panel_content.timeline.selected.len(), 4, "Alt+Y adds the audio clips");

        use crate::timeline_view::EditPoint;
        use umbra_core::trim::TrimSide::{Head, Tail};
        s.panel_content.timeline.edit_sel =
            Some(EditPoint { clip: ids[0], side: Tail, roll: false });
        let mut seen = Vec::new();
        for _ in 0..3 {
            let _ = s.dispatch_command("edit.roll");
            seen.push(s.panel_content.timeline.edit_sel.map(|e| (e.clip, e.side, e.roll)));
        }
        assert_eq!(
            seen,
            [Some((ids[1], Head, false)), Some((ids[0], Tail, true)), Some((ids[0], Tail, false))]
        );
        Ok(())
    }

    /// M3-16 acceptance: one edit of each Cut button kind gives the timeline that the Edit page
    /// commands give (`tests/ui/cut_edits.ron`), each in one undo step.
    #[test]
    fn cut_page_buttons_match_edit_page_reference() -> Result<(), Box<dyn std::error::Error>> {
        let (mut cut, [a, b]) = cut_fixture()?;
        let steps: [Step; 7] = [
            ("cut.append", a, (0, 47), 0, (None, None)),
            ("cut.append", b, (0, 23), 0, (None, None)),
            ("cut.smart_insert", a, (10, 19), 45, (None, None)),
            ("cut.ripple_overwrite", a, (0, 4), 60, (None, None)),
            ("cut.close_up", b, (20, 31), 5, (None, None)),
            ("cut.place_on_top", a, (30, 35), 47, (None, None)),
            ("cut.source_overwrite", b, (0, 99), 0, (Some(20), Some(29))),
        ];
        for (i, (id, clip, src, playhead, marks)) in steps.into_iter().enumerate() {
            cue(&mut cut, clip, src, playhead, marks);
            assert_eq!(
                cut.dispatch_command(id),
                CommandOutcome::Executed(id),
                "{id}: {:?}",
                cut.last_command_status
            );
            assert_eq!(cut.project_undo.history().len(), i + 1, "{id} is one undo step");
        }

        // The same edits with Edit page commands, marks and patching set by hand.
        let (mut edit, [a2, b2]) = cut_fixture()?;
        let (a, b, a1, b1) = (a2, b2, a, b);
        let patch = |s: &mut UiShellState, v: Option<usize>, a: Option<usize>| {
            s.panel_content.timeline.patch_video = v;
            s.panel_content.timeline.patch_audio = a;
        };
        let run = |s: &mut UiShellState, id: &'static str| {
            assert_eq!(
                s.dispatch_command(id),
                CommandOutcome::Executed(id),
                "{id}: {:?}",
                s.last_command_status
            );
        };
        cue(&mut edit, a, (0, 47), 0, (None, None));
        run(&mut edit, "edit.append");
        cue(&mut edit, b, (0, 23), 0, (None, None));
        run(&mut edit, "edit.append");
        cue(&mut edit, a, (10, 19), 45, (Some(48), None));
        run(&mut edit, "edit.insert");
        cue(&mut edit, a, (0, 4), 60, (None, None));
        run(&mut edit, "edit.ripple_overwrite");
        cue(&mut edit, b, (20, 31), 5, (None, None));
        patch(&mut edit, Some(0), None);
        run(&mut edit, "edit.place_on_top");
        let close_up = edit
            .current_project()
            .and_then(|p| p.timelines[0].video_tracks[1].clips.first().map(|c| c.id))
            .ok_or("close-up clip")?;
        for id in ["zoom_x", "zoom_y"] {
            edit.apply_inspector(&crate::inspector::InspectorAction::Set {
                clip: close_up,
                id: id.into(),
                value: 1.5,
            })?;
        }
        cue(&mut edit, a, (30, 35), 47, (Some(48), None));
        patch(&mut edit, Some(1), Some(0));
        run(&mut edit, "edit.place_on_top");
        cue(&mut edit, b, (30, 39), 0, (Some(20), Some(29)));
        patch(&mut edit, Some(2), Some(1));
        run(&mut edit, "edit.place_on_top");

        let _ = b1;
        let got = summary(&cut);
        assert_eq!(got, summary(&edit), "Cut page and Edit page timelines differ");
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ui/cut_edits.ron");
        let pretty = ron::ser::PrettyConfig::default();
        if std::env::var_os("UMBRA_BLESS").is_some() {
            std::fs::write(&path, ron::ser::to_string_pretty(&got, pretty)? + "\n")?;
        }
        let reference: Summary = ron::from_str(&std::fs::read_to_string(&path)?)?;
        assert_eq!(got, reference, "{} is the Edit page reference", path.display());

        // Insert mode Video Only edits no audio track.
        cue(&mut cut, a1, (0, 4), 0, (None, None));
        assert_eq!(
            cut.dispatch_command("cut.insert_video"),
            CommandOutcome::Executed("cut.insert_video")
        );
        let audio_before = cut.current_project().map(|p| p.timelines[0].audio_tracks.clone());
        assert_eq!(cut.dispatch_command("cut.append"), CommandOutcome::Executed("cut.append"));
        assert_eq!(
            cut.current_project().map(|p| p.timelines[0].audio_tracks.clone()),
            audio_before
        );
        Ok(())
    }

    /// M3-17: Photo adjustments and colour tags are undoable pool edits; the Photo page viewer
    /// shows a one-still project that follows the edits.
    #[test]
    fn photo_page_edits_are_undoable_and_drive_the_viewer() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::photo_page::PhotoAction;
        let (mut shell, [a, _]) = cut_fixture()?;
        shell.set_page(Page::Photo);
        assert!(shell.record_view().is_none(), "no still selected");
        shell.panel_content.photo.selected = Some(a);
        shell.update_photo_preview(false);
        let rev0 = shell.record_view().map(|(_, _, k)| k).ok_or("photo preview")?;
        let mut s =
            umbra_core::project::PhotoSettings { media: a, rating: 3, ..Default::default() };
        s.grade.temp = 700.0;
        shell.apply_photo_action(PhotoAction::Settings(s.clone()))?;
        shell.apply_photo_action(PhotoAction::Color(
            a,
            Some(umbra_core::project::ClipColor::Pink),
        ))?;
        shell.update_photo_preview(false);
        let (p, _, rev1) = shell.record_view().ok_or("photo preview")?;
        assert_ne!(rev0, rev1);
        assert_eq!(p.media_pool.photo(a), s);
        assert_eq!(p.timelines.len(), 1);
        assert!(matches!(
            shell.apply_photo_action(PhotoAction::Export(a, crate::photo_page::QuickExport::Png8)),
            Err(e) if e.contains("renderer")
        ));
        assert_eq!(shell.dispatch_command("app.undo"), CommandOutcome::Executed("app.undo"));
        assert_eq!(shell.dispatch_command("app.undo"), CommandOutcome::Executed("app.undo"));
        let pool = &shell.current_project().ok_or("project")?.media_pool;
        assert_eq!(pool.photo(a).rating, 0);
        assert_eq!(pool.item(a).and_then(|m| m.color), None);
        Ok(())
    }

    /// M3-15: Change Clip Speed and the retime controls each edit in one undo step.
    #[test]
    fn retime_change_speed_and_speed_points_are_undoable() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::inspector::InspectorAction as A;
        use umbra_core::timeline::{ClipSource, Generator, Speed};
        let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell =
            UiShellState::new(preset, Theme::builtin("umbra-dark")?, LocaleStrings::builtin_en()?)?;
        let mut p = umbra_core::project::Project::new("Retime");
        let mut tl = umbra_core::timeline::Timeline::new("T", umbra_core::time::Rational::FPS_24);
        let mut c = umbra_core::timeline::Clip::new(
            "c",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            umbra_core::time::FrameRange::new(0, 40),
        );
        c.source_in = 5;
        let clip = c.id;
        tl.video_tracks[0].insert_clip(c)?;
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        shell.current_project = Some(("k".into(), p));
        shell.panel_content.timeline.selected = vec![clip];
        let get = |s: &UiShellState| {
            s.current_project().and_then(|p| p.timelines[0].video_tracks[0].clips.first().cloned())
        };

        assert_eq!(
            shell.dispatch_command("clip.change_speed"),
            CommandOutcome::Executed("clip.change_speed")
        );
        assert_eq!(shell.change_speed, Some((100.0, false)));
        shell.apply_change_speed(50.0, true)?;
        let c = get(&shell).ok_or("clip")?;
        assert_eq!(c.speed, Speed::Constant(umbra_core::time::Rational { num: -1, den: 2 }));
        assert_eq!(umbra_core::retime::source_frame(&c, 39), 5, "reverse ends on the first frame");

        shell.panel_content.record.position = 20;
        let steps = shell.project_undo.history().len();
        for a in [
            A::SpeedPoint { clip },
            A::SegmentSpeed { clip, index: 1, percent: 200.0 },
            A::Ramp { clip, index: 1, on: true },
        ] {
            shell.apply_inspector(&a)?;
        }
        assert_eq!(shell.project_undo.history().len(), steps + 3);
        let c = get(&shell).ok_or("clip")?;
        assert!(matches!(c.speed, Speed::Remap(_)));
        let seg = umbra_core::retime::segments(&c);
        assert!((seg[0].2 + 0.5).abs() < 1e-9 && (seg[1].2 - 2.0).abs() < 1e-9, "{seg:?}");
        // The ramped clip saves and loads unchanged.
        let back = umbra_core::io::from_str(&umbra_core::io::to_string(
            shell.current_project().ok_or("p")?,
        )?)?;
        assert_eq!(back.timelines[0].video_tracks[0].clips[0], c);
        shell.apply_inspector(&A::ResetSpeed { clip })?;
        assert_eq!(
            get(&shell).ok_or("clip")?.speed,
            Speed::Constant(umbra_core::time::Rational { num: 1, den: 1 })
        );
        Ok(())
    }

    /// M3-13 acceptance: changing each Inspector field is exactly one undo step and the value
    /// (static, keyed, flags, modes) round-trips through `.umbra`.
    #[test]
    fn inspector_each_field_one_undo_step_and_roundtrip() -> Result<(), Box<dyn std::error::Error>>
    {
        use crate::inspector::InspectorAction as A;
        use umbra_core::timeline::{
            ClipSource, CompositeMode, EffectInstance, Generator, ParamValue, RetimeInterpolation,
        };
        let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell =
            UiShellState::new(preset, Theme::builtin("umbra-dark")?, LocaleStrings::builtin_en()?)?;
        let mut p = umbra_core::project::Project::new("Insp");
        let mut tl = umbra_core::timeline::Timeline::new("T", umbra_core::time::Rational::FPS_24);
        let mut c = umbra_core::timeline::Clip::new(
            "c",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            umbra_core::time::FrameRange::new(10, 48),
        );
        c.effects.push(EffectInstance {
            effect: "Gaussian Blur".into(),
            enabled: true,
            params: vec![("radius".into(), ParamValue::Float(1.0))],
        });
        let clip = c.id;
        tl.video_tracks[0].insert_clip(c)?;
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        shell.current_project = Some(("k".into(), p));
        shell.panel_content.record.position = 20;

        fn stepped_param_value(s: &umbra_core::params::ParamSpec) -> f64 {
            if s.default + 3.0 <= s.max { s.default + 3.0 } else { (s.default - 25.0).max(s.min) }
        }

        let mut actions: Vec<A> = umbra_core::params::CLIP_PARAMS
            .iter()
            .map(|s| A::Set { clip, id: s.id.into(), value: stepped_param_value(s) })
            .collect();
        actions.extend([
            A::Set { clip, id: "fx.0.radius".into(), value: 4.5 },
            A::ToggleKey { clip, id: "position_x".into() },
            A::Flip { clip, vertical: true, on: true },
            A::Composite { clip, mode: CompositeMode::Screen },
            A::Retime { clip, interp: RetimeInterpolation::FrameBlend },
            A::EffectEnabled { clip, index: 0, on: false },
        ]);
        for (n, a) in actions.iter().enumerate() {
            shell.apply_inspector(a)?;
            assert_eq!(shell.project_undo.history().len(), n + 1, "{a:?} is one undo step");
        }
        // A second key 10 frames later animates Position X.
        shell.panel_content.record.position = 30;
        shell.apply_inspector(&A::Set { clip, id: "position_x".into(), value: 13.0 })?;
        let project = shell.current_project().ok_or("project")?;
        let back = umbra_core::io::from_str(&umbra_core::io::to_string(project)?)?;
        let find = |p: &umbra_core::project::Project| {
            p.timelines[0].video_tracks[0].clips.iter().find(|c| c.id == clip).cloned()
        };
        let (a, b) = (find(project).ok_or("clip")?, find(&back).ok_or("clip back")?);
        assert_eq!(a, b, "clip round-trips through .umbra");
        for s in umbra_core::params::CLIP_PARAMS.iter().filter(|s| s.id != "position_x") {
            let want = stepped_param_value(s);
            assert!((want - s.default).abs() > 1e-3, "{} test value equals default {}", s.id, want);
            let got = umbra_core::params::get(&b, s.id).ok_or("value")?;
            assert!((got - want).abs() < 1e-3, "{}: {got} vs {want}", s.id);
        }
        assert!(
            (umbra_core::params::value_at(&b, "position_x", 15.0).ok_or("x")? - 8.0).abs() < 1e-9
        );
        assert!(
            b.transform.flip_v && b.composite == CompositeMode::Screen && !b.effects[0].enabled
        );
        // Undo walks back one field at a time.
        shell.dispatch_command("app.undo");
        assert_eq!(shell.project_undo.history().len(), actions.len());
        // Paste Attributes copies the Inspector attributes onto another clip in one step.
        let mut other = umbra_core::timeline::Clip::new(
            "d",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            umbra_core::time::FrameRange::new(60, 80),
        );
        other.speed = a.speed.clone();
        let other_id = other.id;
        if let Some((_, p)) = shell.current_project.as_mut() {
            p.timelines[0].video_tracks[0].insert_clip(other)?;
        }
        shell.panel_content.timeline.selected = vec![clip];
        shell.dispatch_command("edit.copy");
        shell.panel_content.timeline.selected = vec![other_id];
        shell.dispatch_command("edit.paste_attributes");
        let p = shell.current_project().ok_or("project")?;
        let d =
            p.timelines[0].video_tracks[0].clips.iter().find(|c| c.id == other_id).ok_or("d")?;
        assert!(
            d.transform.flip_v && d.composite == CompositeMode::Screen && !d.keyframes.is_empty()
        );
        Ok(())
    }

    /// M3-11 acceptance: a session that autosaved an edit and was then killed (abort, no save)
    /// is recovered at the next open from the newest autosave.
    #[test]
    fn kill_and_recover_restores_the_last_autosave() -> Result<(), Box<dyn std::error::Error>> {
        const CHILD: &str = "UMBRA_AUTOSAVE_CHILD_LIBRARY";
        let new_shell = || -> Result<UiShellState, Box<dyn std::error::Error>> {
            let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
            Ok(UiShellState::new(
                preset,
                Theme::builtin("umbra-dark")?,
                LocaleStrings::builtin_en()?,
            )?)
        };
        let open = |shell: &mut UiShellState,
                    root: &std::path::Path|
         -> Result<(), Box<dyn std::error::Error>> {
            let library = umbra_core::library::ProjectLibrary::open(root)?;
            let key = library
                .list("", umbra_core::library::SortKey::Name, false)
                .first()
                .map(|e| e.key.clone());
            shell.configure_project_library(library, root.join("exports"), false);
            let key = match key {
                Some(k) => k,
                None => {
                    shell.apply_project_manager_action(PmAction::CreateProject("Crash".into()))?;
                    shell.project_manager.selected.clone().ok_or("selected")?
                }
            };
            shell.apply_project_manager_action(PmAction::Open(key))?;
            Ok(())
        };
        if let Ok(root) = std::env::var(CHILD) {
            // The session to kill: save, edit, autosave twice, abort.
            let mut shell = new_shell()?;
            open(&mut shell, std::path::Path::new(&root))?;
            shell.save_current_project()?;
            for (n, name) in [(1, "Edit one"), (2, "Edit two")] {
                shell.dispatch_command("timeline.new_timeline");
                if let Some((_, p)) = shell.current_project.as_mut() {
                    let last = p.timelines.len() - 1;
                    p.timelines[last].name = name.into();
                }
                shell.tick_autosave(121.0);
                shell.flush_autosave();
                assert_eq!(
                    umbra_core::autosave::list(&shell.current_project_file().ok_or("file")?).len(),
                    n
                );
            }
            std::process::abort();
        }
        let root = std::env::temp_dir().join(format!("umbra-kill-recover-{}", ulid_like()));
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "shell::tests::kill_and_recover_restores_the_last_autosave",
                "--test-threads",
                "1",
            ])
            .env(CHILD, &root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        assert!(!status.success(), "the child session must die without a clean exit");
        let mut shell = new_shell()?;
        open(&mut shell, &root)?;
        assert!(shell.recovery_offer().is_some(), "autosave offered at open");
        assert_eq!(shell.current_project().map(|p| p.timelines.len()), Some(0));
        shell.answer_recovery(true)?;
        let names: Vec<_> = shell
            .current_project()
            .ok_or("project")?
            .timelines
            .iter()
            .map(|t| t.name.clone())
            .collect();
        assert_eq!(names.last().map(String::as_str), Some("Edit two"));
        // Saving clears the autosaves.
        shell.save_current_project()?;
        assert!(
            umbra_core::autosave::list(&shell.current_project_file().ok_or("file")?).is_empty()
        );
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }

    fn ulid_like() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    }

    #[test]
    fn every_active_command_has_real_handler_arm() -> Result<(), Box<dyn std::error::Error>> {
        let theme = Theme::builtin("umbra-dark")?;
        let strings = LocaleStrings::builtin_en()?;
        let default_preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell = UiShellState::new(default_preset, theme, strings)?;
        assert!(matches!(shell.dispatch_command("app.save"), CommandOutcome::Failed { .. }));
        let library_root = std::env::temp_dir().join(format!(
            "umbra-shell-cmds-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()
        ));
        let library = umbra_core::library::ProjectLibrary::open(&library_root)?;
        shell.configure_project_library(library, library_root.join("exports"), false);
        assert!(shell.project_manager_open());
        shell.apply_project_manager_action(PmAction::CreateProject("Cmd Test".into()))?;
        let key = shell.project_manager.selected.clone().ok_or("created project is selected")?;
        shell.apply_project_manager_action(PmAction::Open(key))?;
        assert!(!shell.project_manager_open());
        assert_eq!(shell.current_project().map(|p| p.name.as_str()), Some("Cmd Test"));

        // Media page setup (M3-01): one clip imported, a second one waiting in the folder.
        let media_dir = library_root.join("media");
        std::fs::create_dir_all(&media_dir)?;
        std::fs::write(media_dir.join("a.mov"), b"clip a")?;
        std::fs::write(media_dir.join("b.mov"), b"clip b")?;
        shell.set_media_probe(MediaProbe(std::sync::Arc::new(|_| {
            Ok(umbra_core::project::MediaMetadata {
                duration_frames: 100,
                ..umbra_core::project::MediaMetadata::default()
            })
        })));
        shell.apply_pool_action(crate::panel_content::PoolAction::Import(vec![
            media_dir.join("a.mov"),
        ]))?;
        let first = shell.current_project().ok_or("project")?.media_pool.items[0].id;
        shell.panel_content.pool_selected = vec![first];
        shell.panel_content.storage_selected = Some(media_dir.clone());
        let pool_now = shell.current_project.as_ref().map(|(_, p)| p.media_pool.clone());
        shell.panel_content.sync_source_clip(pool_now.as_ref());
        shell.panel_content.source.seek(50);
        assert_eq!(
            shell.dispatch_command("timeline.new_timeline"),
            CommandOutcome::Executed("timeline.new_timeline")
        );
        let timeline = |s: &UiShellState| {
            s.current_project().and_then(|p| umbra_core::edit::active_timeline(p).ok().cloned())
        };
        let pool = |s: &UiShellState| s.current_project().map(|p| p.media_pool.clone());
        let status_starts = |s: &UiShellState, p: &str| matches!(&s.last_command_status, Some((m, false)) if m.starts_with(p));

        assert!(matches!(
            shell.dispatch_command("nonexistent.command"),
            CommandOutcome::Unknown(_)
        ));

        let mut active_count = 0usize;
        for spec in COMMAND_SPECS {
            match spec.availability {
                CommandAvailability::Active => {
                    active_count += 1;
                    let nav_before = shell.show_page_nav;
                    let reset_torn_panel = if spec.id == "window.reset_workspace" {
                        let page = shell.active_page();
                        let panel = shell.visible_dock_panels(page)[0];
                        shell.tear_off_panel(page, panel, None);
                        assert!(shell.is_panel_torn_off(page, panel));
                        Some((page, panel))
                    } else {
                        None
                    };
                    let source_pos = shell.panel_content.source.position;
                    if spec.id == "edit.replace" {
                        shell.panel_content.source.seek(0);
                        shell.panel_content.record.position = 0;
                        // Same clip at the same alignment: mark the target so the change shows.
                        if let Some((_, p)) = shell.current_project.as_mut() {
                            p.timelines[0].video_tracks[0].clips[0].name = "target".into();
                        }
                    }
                    // Fit to Fill replaced the clip the roll selection pointed at.
                    if spec.id == "edit.nudge_left"
                        && let Some(c) =
                            timeline(&shell).and_then(|t| t.video_tracks[0].clips.last().cloned())
                    {
                        shell.panel_content.timeline.edit_sel =
                            Some(crate::timeline_view::EditPoint {
                                clip: c.id,
                                side: umbra_core::trim::TrimSide::Tail,
                                roll: false,
                            });
                    }
                    // Extend the tail of the longest V1 clip back by one frame.
                    if spec.id == "edit.extend_edit"
                        && let Some(c) = timeline(&shell).and_then(|t| {
                            t.video_tracks[0].clips.iter().max_by_key(|c| c.range.duration).cloned()
                        })
                    {
                        shell.panel_content.timeline.edit_sel =
                            Some(crate::timeline_view::EditPoint {
                                clip: c.id,
                                side: umbra_core::trim::TrimSide::Tail,
                                roll: false,
                            });
                        shell.panel_content.record.position = c.range.end() - 1;
                    }
                    if spec.id.starts_with("edit.select_clips_forward") {
                        shell.panel_content.record.position = 0;
                    }
                    // Photo shortcuts act on a selected still; the resets start from flipped.
                    if spec.id.starts_with("photo.")
                        && let Some((_, p)) = shell.current_project.as_mut()
                    {
                        let id = p.media_pool.items[0].id;
                        p.media_pool.items[0].kind = umbra_core::project::MediaKind::Image;
                        if spec.id.starts_with("photo.reset") {
                            let mut s = p.media_pool.photo(id);
                            s.flip_h = true;
                            p.media_pool.set_photo(s);
                        }
                        shell.panel_content.photo.selected = Some(id);
                    }
                    if spec.id == "edit.blade" {
                        shell.panel_content.record.position = 3;
                    }
                    // Interchange (M3-14): import an export of the active timeline.
                    shell.panel_content.storage_selected = Some(media_dir.clone());
                    if spec.id == "app.import_timeline"
                        && let Some(p) = shell.current_project()
                        && let Ok(tl) = umbra_core::edit::active_timeline(p)
                    {
                        let otio = umbra_core::interchange::Format::Otio;
                        let (text, _) = umbra_core::interchange::export(p, tl.id, otio)?;
                        std::fs::write(media_dir.join("roundtrip.otio"), text)?;
                        shell.panel_content.storage_selected =
                            Some(media_dir.join("roundtrip.otio"));
                    }
                    // The earlier deletes may have emptied the timeline: give cut and copy a clip.
                    if (spec.id == "edit.cut"
                        || spec.id == "edit.copy"
                        || spec.id == "edit.add_transition")
                        && timeline(&shell).is_some_and(|t| t.duration() == 0)
                    {
                        let _ = shell.dispatch_command("edit.overwrite");
                    }
                    // Selection and marked range for the EMAD 4.4 commands.
                    if [
                        "edit.delete",
                        "edit.ripple_delete",
                        "edit.cut",
                        "edit.copy",
                        "edit.paste_attributes",
                        "clip.change_speed",
                        "clip.enable_toggle",
                        "edit.lift",
                        "edit.extract",
                    ]
                    .contains(&spec.id)
                        && let Some((_, p)) = shell.current_project.as_mut()
                        && let Ok(tl) = umbra_core::edit::active_timeline(p).cloned()
                    {
                        // The first clip of every track, so a ripple has no clip left in its gap.
                        shell.panel_content.timeline.selected = tl
                            .video_tracks
                            .iter()
                            .chain(&tl.audio_tracks)
                            .filter_map(|t| t.clips.first().map(|c| c.id))
                            .collect();
                        if let Some(t) = p.timelines.iter_mut().find(|t| t.id == tl.id) {
                            t.in_point = Some(0);
                            t.out_point = Some(1);
                        }
                        if spec.id.ends_with("lift") || spec.id.ends_with("extract") {
                            shell.panel_content.timeline.selected.clear();
                        }
                    }
                    // Inside the longest V1 clip so both ripple trims have room.
                    if spec.id.starts_with("edit.ripple_trim_")
                        && let Some(c) = timeline(&shell).and_then(|t| {
                            t.video_tracks[0].clips.iter().max_by_key(|c| c.range.duration).cloned()
                        })
                    {
                        shell.panel_content.record.position = c.range.start + c.range.duration / 2;
                    }
                    // timeline.new_timeline ran in between; select in the edited timeline.
                    if spec.id == "edit.select_all"
                        && let Some((_, p)) = shell.current_project.as_mut()
                    {
                        p.active_timeline = Some(p.timelines[0].id);
                    }
                    if spec.id == "edit.fit_to_fill"
                        && let Some((_, p)) = shell.current_project.as_mut()
                    {
                        p.timelines[0].in_point = Some(0);
                        p.timelines[0].out_point = Some(9);
                    }
                    let grades_before =
                        shell.current_project().map(|p| p.grades.clone()).unwrap_or_default();
                    let color_bypass_before = shell.panel_content.color.bypass_all;
                    let color_vt_before = shell.panel_content.color.viewer_tools.clone();
                    let color_sel_before = shell.panel_content.color.selected_node;
                    let tl_before = timeline(&shell);
                    let outcome = shell.dispatch_command(spec.id);
                    if spec.id == "edit.replace" {
                        shell.panel_content.source.seek(source_pos);
                    }
                    assert_eq!(
                        outcome,
                        CommandOutcome::Executed(spec.id),
                        "active command {} must have a real handler arm in dispatch_command",
                        spec.id
                    );
                    let effect_ok = match spec.id {
                        "page.media" => shell.active_page() == Page::Media,
                        "page.edit" => shell.active_page() == Page::Edit,
                        "page.stage" => shell.active_page() == Page::Stage,
                        "page.color" => shell.active_page() == Page::Color,
                        "page.audio" => shell.active_page() == Page::Audio,
                        "page.deliver" => shell.active_page() == Page::Deliver,
                        "page.photo" => shell.active_page() == Page::Photo,
                        "page.composite" => shell.active_page() == Page::Composite,
                        "page.cut" => shell.active_page() == Page::Cut,
                        "app.preferences" => shell.preferences_open,
                        "app.command_palette" => shell.command_palette_open,
                        "app.keyboard_customization" => shell.keyboard_dialog_open,
                        "app.quit" => shell.quit_requested(),
                        "app.save" => matches!(shell.last_command_status, Some((_, false))),
                        "app.project_manager" => shell.project_manager_open(),
                        "app.project_settings" => shell.project_settings_open,
                        "app.new_project" => {
                            shell.project_manager_open()
                                && shell.project_manager.new_project_dialog_open()
                        }
                        "window.tear_off_panel" => !shell.pending_actions.is_empty(),
                        "window.save_workspace" => shell.save_workspace_open,
                        "window.reset_workspace" => {
                            if let Some((page, panel)) = reset_torn_panel {
                                !shell.is_panel_torn_off(page, panel)
                            } else {
                                false
                            }
                        }
                        "window.load_workspace_default" => shell.preset.name == "Umbra Default",
                        "window.load_workspace_dual" => shell.preset.name == "Dual Monitor Grading",
                        "window.load_workspace_stage" => shell.preset.name == "Stage Animator",
                        "window.load_workspace_compact" => shell.preset.name == "Compact Laptop",
                        "window.keymap_default" => shell.keymap_preset() == KeymapPresetId::Davinci,
                        "window.keymap_premiere" => {
                            shell.keymap_preset() == KeymapPresetId::Premiere
                        }
                        "window.keymap_blender" => shell.keymap_preset() == KeymapPresetId::Blender,
                        "view.show_page_navigation" => shell.show_page_nav != nav_before,
                        "view.safe_area" => shell.viewer.safe_area,
                        "help.memory" => shell.memory_open,
                        "app.undo" => status_starts(&shell, "Undo"),
                        "timeline.new_timeline" => shell
                            .current_project()
                            .is_some_and(|p| umbra_core::edit::active_timeline(p).is_ok()),
                        "timeline.settings" => shell.timeline_settings.is_some(),
                        "edit.insert"
                        | "edit.overwrite"
                        | "edit.replace"
                        | "edit.place_on_top"
                        | "edit.append"
                        | "edit.fit_to_fill"
                        | "edit.ripple_overwrite"
                        | "timeline.auto_select_toggle" => timeline(&shell) != tl_before,
                        "edit.select_all" => !shell.panel_content.timeline.selected.is_empty(),
                        "edit.select_mode" => {
                            shell.panel_content.timeline.tool == crate::timeline_view::Tool::Select
                        }
                        "edit.trim_mode" => {
                            shell.panel_content.timeline.tool == crate::timeline_view::Tool::Trim
                        }
                        "edit.blade_mode" => {
                            shell.panel_content.timeline.tool == crate::timeline_view::Tool::Blade
                        }
                        "edit.slip" => {
                            shell.panel_content.timeline.nudge_mode
                                == crate::timeline_view::NudgeMode::Slip
                        }
                        "edit.slide" => {
                            shell.panel_content.timeline.nudge_mode
                                == crate::timeline_view::NudgeMode::Slide
                        }
                        "edit.roll" => shell.panel_content.timeline.edit_sel.is_some(),
                        "edit.dynamic_trim" => shell.panel_content.timeline.dynamic,
                        "edit.blade" | "edit.delete" | "edit.ripple_delete" | "edit.lift"
                        | "edit.extract" | "edit.cut" | "edit.paste" | "clip.enable_toggle" => {
                            timeline(&shell) != tl_before
                        }
                        "edit.copy" => !shell.panel_content.timeline.clipboard.is_empty(),
                        "edit.paste_attributes" => status_starts(&shell, "Paste Attributes"),
                        "app.import_timeline" => status_starts(&shell, "Import Timeline"),
                        "edit.retime_controls" => shell.panel_content.timeline.retime_controls,
                        "clip.change_speed" => shell.change_speed.is_some(),
                        "app.export_timeline" => media_dir
                            .read_dir()?
                            .flatten()
                            .any(|e| e.path().extension().is_some_and(|x| x == "fcpxml")),
                        "edit.add_transition" => timeline(&shell).is_some_and(|t| {
                            t.video_tracks.iter().any(|tr| !tr.transitions.is_empty())
                        }),
                        "edit.select_clips_forward" | "edit.select_clips_forward_track" => {
                            !shell.panel_content.timeline.selected.is_empty()
                        }
                        id if id.starts_with("photo.") => {
                            let first = pool(&shell).map(|p| p.photo(p.items[0].id));
                            first.is_some_and(|s| match id {
                                "photo.good" => s.flagged && !s.rejected,
                                "photo.reject" => s.rejected && !s.flagged,
                                "photo.rotate_left" => s.rotate == 3,
                                "photo.rotate_right" => s.rotate == 0,
                                "photo.flip_h" => s.flip_h,
                                "photo.flip_v" => s.flip_v,
                                "photo.reset" | "photo.reset_all" => !s.flip_h && !s.flip_v,
                                "photo.next" | "photo.prev" => {
                                    shell.panel_content.photo.selected.is_some()
                                }
                                _ => {
                                    id.strip_prefix("photo.rating_") == Some(&s.rating.to_string())
                                }
                            })
                        }
                        "edit.link_toggle" => !shell.panel_content.timeline.linked,
                        "cut.smart_insert"
                        | "cut.append"
                        | "cut.ripple_overwrite"
                        | "cut.close_up"
                        | "cut.place_on_top"
                        | "cut.source_overwrite"
                        | "edit.add_title"
                        | "edit.add_solid" => timeline(&shell) != tl_before,
                        "cut.insert_video_audio" => {
                            shell.panel_content.cut.insert_mode
                                == crate::cut_page::InsertMode::VideoAudio
                        }
                        "cut.insert_video" => {
                            shell.panel_content.cut.insert_mode
                                == crate::cut_page::InsertMode::Video
                        }
                        "cut.insert_audio" => {
                            shell.panel_content.cut.insert_mode
                                == crate::cut_page::InsertMode::Audio
                        }
                        "cut.source_tape" => shell.panel_content.cut.source_tape,
                        "cut.multiview" => shell.panel_content.cut.multiview,
                        "edit.ripple_trim_start"
                        | "edit.ripple_trim_end"
                        | "edit.extend_edit"
                        | "edit.nudge_left"
                        | "edit.nudge_right" => timeline(&shell) != tl_before,
                        "edit.deselect_all" => shell.panel_content.timeline.selected.is_empty(),
                        "edit.snapping_toggle" => !shell.panel_content.timeline.snapping,
                        "timeline.zoom_in" => shell.panel_content.timeline.px_per_frame > 4.0,
                        "timeline.zoom_out" => shell.panel_content.timeline.px_per_frame < 5.0,
                        "timeline.zoom_fit" => shell.panel_content.timeline.scroll == 0.0,
                        "transport.play_forward" => shell.panel_content.source.speed > 0.0,
                        "transport.play_reverse" => shell.panel_content.source.speed < 0.0,
                        "transport.stop" => {
                            shell
                                .panel_content
                                .source
                                .release(umbra_core::transport::ShuttleKey::K);
                            shell.panel_content.source.speed == 0.0
                        }
                        "transport.toggle_play" => shell.panel_content.source.speed > 0.5,
                        "transport.prev_frame" => shell.panel_content.source.position == 49,
                        "transport.next_frame" => shell.panel_content.source.position == 50,
                        "transport.prev_edit" => shell.panel_content.source.position == 0,
                        "transport.next_edit" => shell.panel_content.source.position == 99,
                        "mark.in" => shell.panel_content.source.mark_in == Some(99),
                        "mark.out" => shell.panel_content.source.mark_out == Some(99),
                        "mark.clear_in_out" => {
                            shell.panel_content.source.mark_in.is_none()
                                && shell.panel_content.source.mark_out.is_none()
                        }
                        "mark.add_marker" => shell.panel_content.source.markers == [99],
                        "mark.clear_in" => shell.panel_content.source.mark_in.is_none(),
                        "mark.clear_out" => shell.panel_content.source.mark_out.is_none(),
                        "mark.prev_marker" | "mark.next_marker" => {
                            shell.panel_content.source.position == 99
                        }
                        "app.redo" => status_starts(&shell, "Redo"),
                        "app.import_media" => pool(&shell).is_some_and(|p| p.items.len() == 2),
                        "media.new_bin" => pool(&shell).is_some_and(|p| !p.bins.is_empty()),
                        "clip.color" => pool(&shell).is_some_and(|p| p.items[0].color.is_some()),
                        "media.relink" => status_starts(&shell, "Relinked"),
                        "help.about" => shell.about_open,
                        "view.show_page_icons_and_labels" => shell.show_page_labels,
                        "view.show_page_icons_only" => !shell.show_page_labels,
                        "color.add_serial"
                        | "color.add_serial_before"
                        | "color.add_parallel"
                        | "color.add_layer"
                        | "color.add_outside"
                        | "color.add_splitter_combiner"
                        | "color.append_node"
                        | "color.add_serial_cpw"
                        | "color.add_serial_lpw"
                        | "color.add_serial_ppw"
                        | "color.add_serial_pcw"
                        | "color.toggle_node"
                        | "color.toggle_all_nodes"
                        | "color.reset_node" => {
                            shell.current_project().is_some_and(|p| p.grades != grades_before)
                        }
                        "color.prev_node" | "color.next_node" => {
                            shell.panel_content.color.selected_node != color_sel_before
                                || shell.panel_content.color.selected_node.is_some()
                        }
                        "color.bypass_all" => {
                            shell.panel_content.color.bypass_all != color_bypass_before
                        }
                        "color.grab_still" => !shell.panel_content.color.gallery.stills.is_empty(),
                        "color.highlight"
                        | "color.highlight_bw"
                        | "color.split_wipe"
                        | "color.enhanced_viewer"
                        | "color.unmix" => {
                            shell.panel_content.color.viewer_tools != color_vt_before
                        }
                        _ => false,
                    };
                    assert!(
                        effect_ok,
                        "active command {} had no observable handler effect",
                        spec.id
                    );
                }
                CommandAvailability::DisabledUntil { task, reason } => {
                    let outcome = shell.dispatch_command(spec.id);
                    assert_eq!(
                        outcome,
                        CommandOutcome::DisabledUntil { id: spec.id, task, reason }
                    );
                }
            }
        }
        assert!(active_count >= 23);
        let _ = std::fs::remove_dir_all(&library_root);
        Ok(())
    }

    #[test]
    fn timeline_add_marker_is_undoable_and_persisted() -> Result<(), Box<dyn std::error::Error>> {
        let preset = builtin_presets().into_iter().next().ok_or("no presets")?.1;
        let mut shell =
            UiShellState::new(preset, Theme::builtin("umbra-dark")?, LocaleStrings::builtin_en()?)?;
        let mut p = umbra_core::project::Project::new("Markers");
        let tl = umbra_core::timeline::Timeline::new("T", umbra_core::time::Rational::FPS_24);
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        shell.current_project = Some(("k".into(), p));
        shell.focused_panel = Some(Panel::Timeline);
        shell.panel_content.record.position = 42;

        shell.dispatch_command("mark.add_marker");
        {
            let tl = umbra_core::edit::active_timeline(shell.current_project().ok_or("proj")?)?;
            assert_eq!(tl.markers.len(), 1);
            assert_eq!(tl.markers[0].frame, 42);
        }
        assert_eq!(shell.panel_content.record.markers, vec![42]);

        shell.dispatch_command("app.undo");
        assert!(
            umbra_core::edit::active_timeline(shell.current_project().ok_or("proj")?)?
                .markers
                .is_empty()
        );

        shell.dispatch_command("app.redo");
        let proj = shell.current_project().ok_or("proj")?;
        assert_eq!(umbra_core::edit::active_timeline(proj)?.markers.len(), 1);
        let back = umbra_core::io::from_str(&umbra_core::io::to_string(proj)?)?;
        assert_eq!(back.timelines[0].markers[0].frame, 42);
        Ok(())
    }

    #[test]
    fn audio_playback_reports_midstream_device_error_once() {
        use std::sync::{Arc, Mutex};
        struct ErrClock(Arc<Mutex<Option<String>>>);
        impl AudioClock for ErrClock {
            fn frame(&self, _: umbra_core::time::Rational) -> i64 {
                5
            }

            fn take_error(&self) -> Option<String> {
                self.0.lock().ok().and_then(|mut g| g.take())
            }
        }
        let err_slot = Arc::new(Mutex::new(None));
        let slot_start = Arc::clone(&err_slot);
        let fps = umbra_core::time::Rational::FPS_24;
        let mut a = AudioPlayback::default();
        let mut rec = umbra_core::transport::Transport::new(100);
        rec.toggle_play();
        assert!(
            a.drive(&mut rec, 0, fps, |_| {
                Some(Ok(Box::new(ErrClock(Arc::clone(&slot_start))) as Box<dyn AudioClock>))
            })
            .is_none()
        );
        if let Ok(mut g) = err_slot.lock() {
            *g = Some("device disconnected".to_owned());
        }
        let notice = a.drive(&mut rec, 5, fps, |_| None);
        assert_eq!(notice.as_deref(), Some("device disconnected"));
        assert!(a.running.is_none() && a.failed);
    }
}
