//! Dockable panel chrome and per-panel content rendering (`docs/UI_TOKENS.md` §8.2 UI-M4).
//!
//! IMPORTANT (HR-07, checked by `tools/check_gates.py`): zero literal hex colour strings or
//! hardcoded pixel dimensions belong in this file; read every colour and metric from `Theme`
//! and `ScaledMetrics`.

use crate::deliver::{
    DeliverAdapterProbeSnapshot, DeliverRenderSettings, render_deliver_settings_panel,
};
use crate::i18n::LocaleStrings;
use crate::icons::{self, IconEntry};
use crate::pages::{Page, Panel};
use crate::theme::{Hex, ScaledMetrics, Theme};
use crate::viewer::{ViewerState, render_viewer_panel};
use dear_imgui_rs::{Color, StyleColor, TextureId, Ui};

/// Action emitted from a panel's custom header bar (`UI-M4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelChromeAction {
    TearOff(Panel),
    Redock(Panel),
}

/// Draw a colour helper converting a `theme::Hex` to Dear ImGui `Color`.
#[inline]
pub(crate) fn hex_color(h: Hex) -> Color {
    Color::from_array(h.to_rgba_f32())
}

/// Optional GPU texture + font handles supplied by the host renderer.
#[derive(Debug, Clone, Copy, Default)]
pub struct ShellRenderHandles {
    pub icon_atlas_tex: Option<TextureId>,
    pub viewer_tex: Option<TextureId>,
    pub font_regular: Option<dear_imgui_rs::FontId>,
    pub font_semibold: Option<dear_imgui_rs::FontId>,
}

/// Per-panel runtime observation collected during UI submission.
#[derive(Debug, Clone, Copy, Default)]
pub struct PanelObservation {
    pub is_docked: bool,
    pub dock_id: dear_imgui_rs::Id,
    pub is_focused: bool,
    pub in_separate_os_window: bool,
    pub viewport_id: dear_imgui_rs::Id,
    pub pos: [f32; 2],
    pub size: [f32; 2],
    pub action: Option<PanelChromeAction>,
}

/// Draw a packed SDF atlas icon centered inside `[center_min, center_max]` tinted with `tint`.
pub(crate) fn draw_icon(
    ui: &Ui,
    atlas_tex: Option<TextureId>,
    entry: Option<&IconEntry>,
    rect_min: [f32; 2],
    rect_max: [f32; 2],
    tint: Hex,
) {
    ui.with_window_draw_list(|dl| {
        if let (Some(tex), Some(icon)) = (atlas_tex, entry) {
            dl.add_image(tex, rect_min, rect_max, icon.uv_min, icon.uv_max, hex_color(tint));
        } else {
            let inset = ((rect_max[0] - rect_min[0]) * 0.2).max(1.0);
            dl.add_rect(
                [rect_min[0] + inset, rect_min[1] + inset],
                [rect_max[0] - inset, rect_max[1] - inset],
                hex_color(tint),
            )
            .thickness(1.5)
            .build();
        }
    });
}

/// Bundled context passed to [`render_panel_body`] so every panel chrome element uses the
/// same resolved tokens without exceeding parameter limits.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PanelRenderCtx<'a> {
    pub page: Page,
    pub panel: Panel,
    pub is_torn_off: bool,
    pub theme: &'a Theme,
    pub metrics: &'a ScaledMetrics,
    pub strings: &'a LocaleStrings,
    pub handles: &'a ShellRenderHandles,
}

/// Render a panel header (`panel_lo`, 2 px amber focus bar on left when active, SDF icon,
/// title, and right-aligned tear-off / re-dock button) plus empty placeholder body (`M1-09`).
pub(crate) fn render_panel_body(
    ui: &Ui,
    ctx: &PanelRenderCtx<'_>,
    viewer: &mut ViewerState,
    deliver_probe: &DeliverAdapterProbeSnapshot,
    deliver_settings: &mut DeliverRenderSettings,
    content: &mut crate::panel_content::PanelContentState,
    project: Option<&umbra_core::project::Project>,
) -> PanelObservation {
    let page = ctx.page;
    let panel = ctx.panel;
    let pool = project.map(|p| &p.media_pool);
    let is_torn_off = ctx.is_torn_off;
    let theme = ctx.theme;
    let metrics = ctx.metrics;
    let strings = ctx.strings;
    let handles = ctx.handles;
    let win_pos = ui.window_pos();
    let win_size = ui.window_size();
    let is_docked = ui.is_window_docked();
    let dock_id = ui.get_window_dock_id();
    let is_focused = ui.is_window_focused();
    let viewport_id = ui.window_viewport().id();
    let in_separate_os_window = viewport_id != ui.main_viewport().id();

    let header_h = metrics.panel_header_h_px;
    let pad = metrics.padding_px;
    let btn_size = metrics.min_hit_target_px;
    let focus_bar_w = (2.0 * metrics.dpi_scale).max(2.0);
    let border_w = metrics.splitter_px;

    let mut action = None;

    // Place the header strip at the top of the panel's client rect (below any dock tab bar).
    let client_origin = ui.cursor_screen_pos();
    let header_top = (client_origin[1] - ui.style().window_padding()[1]).max(win_pos[1]);
    let header_min = [win_pos[0], header_top];
    let header_max = [win_pos[0] + win_size[0], header_top + header_h];
    ui.with_window_draw_list(|dl| {
        dl.add_rect(header_min, header_max, hex_color(theme.colors.panel_lo)).filled(true).build();
        dl.add_line(
            [header_min[0], header_max[1] - border_w],
            [header_max[0], header_max[1] - border_w],
            hex_color(theme.colors.line),
        )
        .thickness(border_w)
        .build();
        if is_focused {
            dl.add_rect(
                header_min,
                [header_min[0] + focus_bar_w, header_max[1]],
                hex_color(theme.colors.accent),
            )
            .filled(true)
            .build();
        }
    });

    // Tear-off / Re-dock button on the right of the header (`min_hit_target_px` >= 24 px).
    let btn_x = (header_min[0] + win_size[0] - pad - btn_size).max(header_min[0] + pad);
    let btn_y = header_min[1] + (header_h - btn_size) * 0.5;

    // Header icon + title on the left.
    let icon_size = (metrics.font_body_px * 1.15).round().max(12.0);
    let icon_x = header_min[0] + pad + focus_bar_w;
    let icon_y = header_min[1] + (header_h - icon_size) * 0.5;
    let title_tint = if is_focused { theme.colors.text_hi } else { theme.colors.text };
    draw_icon(
        ui,
        handles.icon_atlas_tex,
        icons::find(panel.icon_id()),
        [icon_x, icon_y],
        [icon_x + icon_size, icon_y + icon_size],
        if is_focused { theme.colors.accent } else { theme.colors.text_mid },
    );

    let title = strings.panel_title(panel);
    let title_x = icon_x + icon_size + pad * 0.75;
    let title_y = header_min[1] + (header_h - metrics.font_title_px) * 0.5;
    let header_font = handles.font_semibold.or(handles.font_regular);
    ui.with_font_and_size(header_font, metrics.font_title_px, || {
        ui.with_window_draw_list(|dl| {
            let max_text_x = (btn_x - pad * 0.5).max(title_x);
            let clip = [title_x, header_min[1], max_text_x, header_max[1]];
            if let Some(font_id) = header_font {
                dl.add_text_with_font(
                    font_id,
                    metrics.font_title_px,
                    [title_x, title_y],
                    hex_color(title_tint),
                    title,
                    0.0,
                    Some(clip),
                );
            } else {
                dl.add_text([title_x, title_y], hex_color(title_tint), title);
            }
        });
    });

    // Reserve header interactive button and advance cursor below the header strip cleanly.
    ui.set_cursor_screen_pos([btn_x, btn_y]);
    let btn_label = format!("##chrome_toggle_{}_{}", page.stable_id(), panel.stable_id());
    if ui.invisible_button(&btn_label, [btn_size, btn_size]) {
        action = Some(if is_torn_off {
            PanelChromeAction::Redock(panel)
        } else {
            PanelChromeAction::TearOff(panel)
        });
    }
    let hovered = ui.is_item_hovered();
    let btn_min = [btn_x, btn_y];
    let btn_max = [btn_x + btn_size, btn_y + btn_size];
    ui.with_window_draw_list(|dl| {
        if hovered {
            dl.add_rect(btn_min, btn_max, hex_color(theme.colors.hover))
                .rounding(metrics.rounding_px)
                .filled(true)
                .build();
        }
        // Subtle vector tear-off / re-dock glyph inside the button (uses Theme colours cleanly).
        let gly_pad = (btn_size * 0.27).round();
        let gx0 = btn_min[0] + gly_pad;
        let gy0 = btn_min[1] + gly_pad;
        let gx1 = btn_max[0] - gly_pad;
        let gy1 = btn_max[1] - gly_pad;
        let col = hex_color(if is_torn_off {
            theme.colors.accent
        } else if hovered {
            theme.colors.text_hi
        } else {
            theme.colors.text_mid
        });
        dl.add_rect([gx0, gy0 + 2.0], [gx1 - 2.0, gy1], col).thickness(1.25).build();
        if is_torn_off {
            // Arrow pointing inward toward dock frame.
            dl.add_line([gx1, gy0], [gx0 + 3.0, gy1 - 3.0], col).thickness(1.4).build();
        } else {
            // Arrow pointing outward to OS window.
            dl.add_line([gx0 + 3.0, gy1 - 3.0], [gx1, gy0], col).thickness(1.4).build();
            dl.add_line([gx1 - 4.0, gy0], [gx1, gy0], col).thickness(1.4).build();
            dl.add_line([gx1, gy0], [gx1, gy0 + 4.0], col).thickness(1.4).build();
        }
    });
    if hovered {
        let tip =
            if is_torn_off { &strings.panel_chrome.redock } else { &strings.panel_chrome.tear_off };
        ui.tooltip_text(tip);
    }

    // Move cursor cleanly into panel client area below header strip.
    ui.set_cursor_screen_pos([header_min[0] + pad, header_max[1] + pad]);
    let is_viewer = matches!(
        panel,
        Panel::SourceViewer | Panel::TimelineViewer | Panel::ColorViewer | Panel::PhotoViewer
    );
    if is_viewer {
        if panel == Panel::SourceViewer {
            crate::panel_content::draw_transport_bar(ui, theme, content, pool);
        }
        if panel == Panel::PhotoViewer {
            crate::photo_page::draw_viewer_toolbar(ui, &mut content.photo);
        }
        if panel == Panel::ColorViewer {
            crate::node_editor::draw_color_viewer_toolbar(ui, theme, &mut content.color);
        }
        render_viewer_panel(ui, theme, metrics, title, handles.viewer_tex, viewer);
    } else if panel == Panel::RenderSettings {
        render_deliver_settings_panel(ui, theme, metrics, deliver_probe, deliver_settings);
    } else if panel == Panel::MediaStorage {
        crate::panel_content::draw_media_storage(ui, theme, metrics, content);
    } else if panel == Panel::MediaPool {
        crate::panel_content::draw_media_pool(ui, theme, metrics, content, pool);
    } else if panel == Panel::Metadata {
        crate::panel_content::draw_metadata(ui, theme, metrics, content, pool);
    } else if panel == Panel::Inspector
        && let Some(clip) =
            project.and_then(|p| umbra_core::edit::active_timeline(p).ok()).and_then(|tl| {
                let sel = content.timeline.selected.first()?;
                tl.video_tracks
                    .iter()
                    .chain(&tl.audio_tracks)
                    .flat_map(|t| &t.clips)
                    .find(|c| c.id == *sel)
            })
    {
        let playhead = content.record.position;
        let retime = content.timeline.retime_controls;
        crate::inspector::draw(ui, theme, clip, playhead, retime, &mut content.pending_inspector);
    } else if panel == Panel::EffectsLibrary && project.is_some() {
        crate::cut_page::draw_effects_library(ui, theme, &mut content.pending_command);
    } else if panel == Panel::PhotoInspector
        && let Some(p) = project
    {
        crate::photo_page::draw_inspector(ui, theme, &mut content.photo, p);
    } else if panel == Panel::PhotoAlbum
        && let Some(p) = project
    {
        ui.child_window("##photo_filters").size([150.0, 0.0]).build(|| {
            crate::photo_page::draw_filters(ui, theme, &mut content.photo);
        });
        ui.same_line();
        ui.child_window("##photo_album").size([0.0, 0.0]).build(|| {
            crate::photo_page::draw_album(ui, theme, &mut content.photo, &p.media_pool);
        });
    } else if panel == Panel::NodeGraph
        && let Some(p) = project
    {
        crate::node_editor::draw_node_editor(ui, theme, metrics, &mut content.color, p);
    } else if panel == Panel::ClipStrip
        && let Some(p) = project
    {
        crate::node_editor::draw_clip_strip(ui, theme, metrics, &mut content.color, p);
    } else if panel == Panel::Gallery {
        crate::node_editor::draw_gallery_panel(ui, theme, &mut content.color, project);
    } else if panel == Panel::LutBrowser {
        crate::node_editor::draw_lut_browser_panel(ui, theme, &mut content.color, project);
    } else if panel == Panel::Scopes {
        crate::scopes_panel::draw_scopes_panel(ui, theme, metrics, &mut content.color.scopes);
    } else if panel == Panel::GraphEditor
        && let Some(p) = project
    {
        crate::graph_editor::draw_graph_editor_panel(
            ui,
            theme,
            &mut content.graph_editor,
            &p.curves,
        );
    } else if panel == Panel::CompViewerA || panel == Panel::CompViewerB {
        render_viewer_panel(ui, theme, metrics, title, handles.viewer_tex, viewer);
    } else if panel == Panel::CompNodeEditor {
        crate::composite_page::draw_comp_node_editor(ui, theme, &mut content.composite);
    } else if panel == Panel::CompInspector {
        crate::composite_page::draw_comp_inspector(ui, theme, &mut content.composite);
    } else if panel == Panel::ColorPalettes
        && let Some(p) = project
    {
        if let Some(owner) = content.color.active_owner(p) {
            let default_g = umbra_core::color_graph::NodeGraph::default_clip_graph();
            let g = umbra_core::color_edit::grade_graph(p, &owner).unwrap_or(&default_g);
            let target_node = content.color.selected_node.and_then(|id| g.node(id)).or_else(|| {
                g.nodes.iter().find(|n| {
                    matches!(
                        n.kind,
                        umbra_core::color_graph::ColorNodeKind::Corrector(_)
                            | umbra_core::color_graph::ColorNodeKind::Outside { .. }
                    )
                })
            });
            if let Some(n) = target_node {
                let mut corr = match &n.kind {
                    umbra_core::color_graph::ColorNodeKind::Corrector(c) => (**c).clone(),
                    umbra_core::color_graph::ColorNodeKind::Outside { corrector, .. } => {
                        (**corrector).clone()
                    }
                    _ => umbra_core::color_graph::Corrector::default(),
                };
                let mut auto_bal = false;
                if crate::color_palettes::draw_primaries_palette(
                    ui,
                    theme,
                    metrics,
                    &mut content.color.palette_tab,
                    &mut corr,
                    &mut auto_bal,
                ) {
                    content.color.pending.push(
                        crate::node_editor::NodeEditorAction::UpdateCorrector {
                            id: n.id,
                            corrector: Box::new(corr),
                        },
                    );
                }
                if auto_bal {
                    content.color.pending.push(crate::node_editor::NodeEditorAction::AutoBalance);
                }
            }
        } else {
            crate::panel_content::draw_empty_state(
                ui,
                theme,
                metrics,
                "No clip selected",
                "Select a clip on the Color page to adjust Primaries",
            );
        }
    } else if panel == Panel::SyncBin
        && let Some(p) = project
    {
        crate::cut_page::draw_sync_bin(ui, theme, content, p);
    } else if panel == Panel::CutTimeline
        && let Some(tl) = project.and_then(|p| umbra_core::edit::active_timeline(p).ok())
    {
        let tape_len = pool.map_or(0, |p| {
            let clips = crate::panel_content::visible_clips(
                p,
                content.pool_bin.as_deref(),
                &content.pool_search,
            );
            crate::cut_page::source_tape(&clips).last().map_or(0, |t| t.1 + t.2)
        });
        let ev = crate::cut_page::draw_cut_timeline(ui, theme, metrics, content, tl, tape_len);
        if ev.trim.is_some() || ev.blade.is_some() {
            content.pending_timeline.push(ev.clone());
        }
        if let Some(f) = ev.seek {
            content.record.position = f;
            content.record.speed = 0.0;
        }
    } else if panel == Panel::Timeline
        && let Some(tl) = content
            .bench_timeline
            .as_ref()
            .or_else(|| project.and_then(|p| umbra_core::edit::active_timeline(p).ok()))
    {
        crate::panel_content::draw_toolbar_cmds(
            ui,
            Panel::Timeline,
            theme,
            &mut content.pending_command,
        );
        let ev = crate::timeline_view::draw_timeline(ui, theme, metrics, &mut content.timeline, tl);
        if ev.trim.is_some() || ev.blade.is_some() {
            content.pending_timeline.push(ev.clone());
        }
        if let Some(f) = ev.seek {
            // The timeline playhead may sit past the last clip (Resolve), so no clamping here.
            content.record.position = f;
            content.record.speed = 0.0;
        }
    } else {
        if is_torn_off || in_separate_os_window {
            let _text_col =
                ui.push_style_color(StyleColor::Text, theme.colors.text_dim.to_rgba_f32());
            ui.text(&strings.panel_chrome.floating_badge);
        }
        if !crate::panel_content::toolbar_commands(panel).is_empty() {
            crate::panel_content::draw_toolbar(ui, panel, theme, content);
        }
        if let Some((head, hint)) = crate::panel_content::empty_state(panel) {
            crate::panel_content::draw_empty_state(ui, theme, metrics, head, hint);
        }
    }

    PanelObservation {
        is_docked,
        dock_id,
        is_focused,
        in_separate_os_window,
        viewport_id,
        pos: win_pos,
        size: win_size,
        action,
    }
}
