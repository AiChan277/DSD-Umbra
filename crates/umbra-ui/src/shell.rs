//! Dear ImGui docking shell, per-page workspace switching, tear-off multi-viewport
//! support, top menu/toolbar, and bottom page switcher (`docs/ARCHITECTURE.md` §10,
//! `docs/UI_TOKENS.md` §8).

use crate::i18n::LocaleStrings;
use crate::icons;
use crate::pages::{Page, Panel};
use crate::panels::{
    PanelChromeAction, PanelObservation, PanelRenderCtx, ShellRenderHandles, hex_color,
    render_panel_body,
};
use crate::theme::{Theme, ThemeError};
use crate::workspace::{DockNode, Split, WorkspacePreset};
use dear_imgui_rs::{
    Condition, Context, ContextError, DockLayout, DockLayoutApply, DockNodeFlags, DockSplit,
    FontConfig, FontError, FontId, FontSource, Id, StyleColor, StyleVar, Ui, WindowClass,
    WindowClassViewportFlags, WindowFlags, WindowKey,
};
use std::collections::HashMap;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("invalid window key or dockspace configuration: {0}")]
    Context(#[from] ContextError),
    #[error("theme error: {0}")]
    Theme(#[from] ThemeError),
    #[error("font error: {0}")]
    Font(#[from] FontError),
}

#[derive(Debug, Clone, Copy)]
struct TornOffState {
    desktop_pos: [f32; 2],
    size: [f32; 2],
    needs_undock: bool,
}

/// Runtime state of the DSD Umbra GUI shell.
#[derive(Debug)]
pub struct UiShellState {
    active_page: Page,
    preset: WorkspacePreset,
    theme: Theme,
    strings: LocaleStrings,
    handles: ShellRenderHandles,
    dpi_scale: f32,
    show_page_nav: bool,
    show_page_labels: bool,
    about_open: bool,
    project_title: String,
    timeline_title: String,
    window_keys: HashMap<(Page, Panel), WindowKey>,
    floating_keys: HashMap<Panel, WindowKey>,
    dock_layouts: [DockLayout; 6],
    dock_apply: [DockLayoutApply; 6],
    saved_dock_ids: HashMap<(Page, Panel), Id>,
    torn_off: HashMap<(Page, Panel), TornOffState>,
    floating_panels: HashMap<Panel, TornOffState>,
    last_observations: HashMap<(Page, Panel), PanelObservation>,
    last_floating_observations: HashMap<Panel, PanelObservation>,
    pending_actions: Vec<(Page, PanelChromeAction)>,
    focused_panel: Option<Panel>,
    frame_counter: u64,
    quit_requested: bool,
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

        let mut floating_panels = HashMap::new();
        for w in &preset.floating {
            for panel in w.dock.panels() {
                floating_panels.insert(
                    panel,
                    TornOffState {
                        desktop_pos: [w.rect[0] as f32 + 64.0, w.rect[1] as f32 + 64.0],
                        size: [(w.rect[2] as f32).max(420.0), (w.rect[3] as f32).max(320.0)],
                        needs_undock: true,
                    },
                );
            }
        }

        let dock_layouts = Self::build_dock_layouts(&preset, &window_keys)?;

        Ok(Self {
            active_page: Page::Edit,
            preset,
            theme,
            strings,
            handles: ShellRenderHandles::default(),
            dpi_scale: 1.0,
            show_page_nav: true,
            show_page_labels: true,
            about_open: false,
            project_title: "Untitled Project".to_owned(),
            timeline_title: "Timeline 1".to_owned(),
            window_keys,
            floating_keys,
            dock_layouts,
            dock_apply: [DockLayoutApply::Replace; 6],
            saved_dock_ids: HashMap::new(),
            torn_off: HashMap::new(),
            floating_panels,
            last_observations: HashMap::new(),
            last_floating_observations: HashMap::new(),
            pending_actions: Vec::new(),
            focused_panel: None,
            frame_counter: 0,
            quit_requested: false,
        })
    }

    fn build_dock_layouts(
        preset: &WorkspacePreset,
        window_keys: &HashMap<(Page, Panel), WindowKey>,
    ) -> Result<[DockLayout; 6], ShellError> {
        let mut out = Vec::with_capacity(6);
        for page in Page::ALL {
            let dock_node = preset
                .layout(page)
                .map(|l| l.dock.clone())
                .unwrap_or_else(|| DockNode::tabs(page.default_panels()));
            let layout = dock_node_to_layout(&dock_node, page, window_keys)?;
            layout.validate()?;
            out.push(layout);
        }
        out.try_into().map_err(|_| ShellError::Context(ContextError::MissingRootId))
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

    /// Tear off a docked panel into its own native OS viewport (`UI-M4`).
    pub fn tear_off_panel(&mut self, page: Page, panel: Panel, pos: Option<[f32; 2]>) {
        if self.is_panel_torn_off(page, panel) {
            return;
        }
        let default_pos = pos.unwrap_or([120.0, 120.0]);
        self.torn_off.insert(
            (page, panel),
            TornOffState { desktop_pos: default_pos, size: [480.0, 360.0], needs_undock: true },
        );
    }

    /// Re-dock a torn-off panel into its page's dock tree.
    pub fn redock_panel(&mut self, page: Page, panel: Panel) {
        let was_page = self.torn_off.remove(&(page, panel)).is_some();
        let was_floating = self.floating_panels.remove(&panel).is_some();
        if was_page || was_floating {
            let page_idx = page_index(page);
            self.dock_apply[page_idx] = DockLayoutApply::Replace;
        }
    }

    /// Reset a page's layout to its preset definition.
    pub fn reset_page_layout(&mut self, page: Page) {
        self.torn_off.retain(|(p, _), _| *p != page);
        self.dock_apply[page_index(page)] = DockLayoutApply::Replace;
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

        // 5. Submit all visible docked, torn-off, and floating panels.
        self.draw_panels(ui, &metrics);

        // 6. Optional About modal (`UI-M5`).
        if self.about_open {
            self.draw_about_dialog(ui, &metrics);
        }
    }

    fn draw_main_menus(&mut self, ui: &Ui) {
        if let Some(_m) = ui.begin_menu(self.strings.menu_title("file", "File")) {
            let _ = ui.menu_item("New Project");
            let _ = ui.menu_item("Save Project");
            ui.separator();
            if ui.menu_item("Exit") {
                self.quit_requested = true;
            }
        }
        if let Some(_m) = ui.begin_menu(self.strings.menu_title("edit", "Edit")) {
            let _ = ui.menu_item("Undo");
            let _ = ui.menu_item("Redo");
        }
        for (id, fallback) in
            [("trim", "Trim"), ("timeline", "Timeline"), ("clip", "Clip"), ("mark", "Mark")]
        {
            if let Some(_m) = ui.begin_menu(self.strings.menu_title(id, fallback)) {
                let _ = ui.menu_item(format!("{fallback} Actions..."));
            }
        }
        if let Some(_m) = ui.begin_menu(self.strings.menu_title("view", "View")) {
            let label = &self.strings.panel_chrome.show_page_navigation;
            if ui.menu_item_enabled_selected(label, None::<&str>, self.show_page_nav, true) {
                self.show_page_nav = !self.show_page_nav;
            }
        }
        for (id, fallback) in
            [("playback", "Playback"), ("stage", "Stage"), ("color", "Color"), ("audio", "Audio")]
        {
            if let Some(_m) = ui.begin_menu(self.strings.menu_title(id, fallback)) {
                let _ = ui.menu_item(format!("{fallback} Settings..."));
            }
        }
        if let Some(_m) = ui.begin_menu(self.strings.menu_title("workspace", "Workspace")) {
            for page in Page::ALL {
                if ui.menu_item_enabled_selected(
                    self.strings.page_title(page),
                    None::<&str>,
                    self.active_page == page,
                    true,
                ) {
                    self.active_page = page;
                }
            }
            ui.separator();
            if ui.menu_item("Reset UI Layout") {
                self.reset_page_layout(self.active_page);
            }
        }
        if let Some(_m) = ui.begin_menu(self.strings.menu_title("help", "Help")) {
            let about_label = format!("About {}", self.strings.app.name);
            if ui.menu_item(about_label) {
                self.about_open = true;
            }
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

                // Wordmark beside lamp icon.
                let text_x = win_pos[0] + pad * 2.0 + icon_sz;
                let text_y = win_pos[1] + (win_size[1] - metrics.font_title_px) * 0.5;
                let font = self.handles.font_semibold.or(self.handles.font_regular);
                let app_name = self.strings.app.name.clone();
                let proj = format!("  {} / {}", self.project_title, self.timeline_title);
                let preset_label = format!("Workspace: {}", self.preset.name);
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
                    let center_x = win_pos[0] + win_size[0] * 0.42;
                    let mid_y = win_pos[1] + (win_size[1] - metrics.font_body_px) * 0.5;
                    dl.add_text([center_x, mid_y], hex_color(self.theme.colors.text_mid), &proj);
                    let right_x = (win_pos[0] + win_size[0] - 210.0 * metrics.dpi_scale)
                        .max(win_pos[0] + pad);
                    dl.add_text([right_x, mid_y], hex_color(self.theme.colors.text), &preset_label);
                });
                ui.dummy([size[0] - pad * 2.0, (size[1] - 4.0).max(1.0)]);
            });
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

                for (idx, page) in Page::ALL.into_iter().enumerate() {
                    let active = self.active_page == page;
                    let bx = start_x + idx as f32 * btn_w;
                    let by = metrics.splitter_px;
                    ui.set_cursor_pos([bx, by]);
                    let btn_id = format!("##page_btn_{}", page.stable_id());
                    if ui.invisible_button(&btn_id, [btn_w, btn_h]) {
                        self.active_page = page;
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
                        None::<&str>,
                        self.show_page_labels,
                        true,
                    ) {
                        self.show_page_labels = true;
                    }
                    if ui.menu_item_enabled_selected(
                        lbl_only,
                        None::<&str>,
                        !self.show_page_labels,
                        true,
                    ) {
                        self.show_page_labels = false;
                    }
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
        let panels = self.preset.visible_panels(page);
        let title_padding_zero = [metrics.padding_px * 0.5, metrics.padding_px * 0.5];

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
            if let Some(torn) = self.torn_off.get_mut(&(page, panel)) {
                is_torn = true;
                ui.set_next_window_class(&floating_class);
                if torn.needs_undock {
                    ui.set_next_window_dock_id(Id::from(0));
                    undock_placement = Some((torn.desktop_pos, torn.size));
                    torn.needs_undock = false;
                }
            }

            let _pad = ui.push_style_var(StyleVar::WindowPadding(title_padding_zero));
            let flags = WindowFlags::NO_COLLAPSE;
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
                render_panel_body(ui, &pctx)
            });
            if let Some(obs) = obs {
                if obs.is_docked && obs.dock_id.raw() != 0 {
                    self.saved_dock_ids.insert((page, panel), obs.dock_id);
                }
                if obs.is_focused {
                    self.focused_panel = Some(panel);
                }
                if let Some(action) = obs.action {
                    self.pending_actions.push((page, action));
                }
                self.last_observations.insert((page, panel), obs);
            }
        }

        // Cross-page floating OS windows (`WorkspacePreset::floating`).
        let floating_list: Vec<(Panel, TornOffState)> =
            self.floating_panels.iter().map(|(&p, &s)| (p, s)).collect();
        for (panel, mut torn) in floating_list {
            let Some(key) = self.floating_keys.get(&panel).cloned() else {
                continue;
            };
            let title = self.strings.panel_title(panel).to_owned();
            ui.set_next_window_class(&floating_class);
            let mut placement = None;
            if torn.needs_undock {
                ui.set_next_window_dock_id(Id::from(0));
                placement = Some((torn.desktop_pos, torn.size));
                torn.needs_undock = false;
                self.floating_panels.insert(panel, torn);
            }
            let _pad = ui.push_style_var(StyleVar::WindowPadding(title_padding_zero));
            let mut builder = ui.window(key.label(&title)).flags(WindowFlags::NO_COLLAPSE);
            if let Some((pos, sz)) = placement {
                builder = builder
                    .position(pos, Condition::FirstUseEver)
                    .size(sz, Condition::FirstUseEver);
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
                render_panel_body(ui, &pctx)
            });
            if let Some(obs) = obs {
                if obs.is_focused {
                    self.focused_panel = Some(panel);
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
}

const fn page_index(page: Page) -> usize {
    match page {
        Page::Media => 0,
        Page::Edit => 1,
        Page::Stage => 2,
        Page::Color => 3,
        Page::Audio => 4,
        Page::Deliver => 5,
    }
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
}
