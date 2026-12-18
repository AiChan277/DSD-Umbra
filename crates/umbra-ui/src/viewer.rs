//! Shared Viewer panel state and rendering (`docs/ARCHITECTURE.md` §7,
//! `docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §1.3, `docs/SPEC_COLOR_PAGE.md` §12).
//!
//! Renders the display-transformed GPU texture from the render graph with zoom
//! (`Fit`, `100%`, `200%`, scroll-wheel), pan, alpha checkerboard, SMPTE safe-area
//! guides, working-space / display-transform selectors, and live scene-linear /
//! display-value pixel picker.

use crate::theme::{ScaledMetrics, Theme};
use dear_imgui_rs::{Color, Key, MouseButton, StyleColor, TextureId, Ui};

/// Zoom mode of a Viewer panel (`M1-12`, `SPEC_COLOR` §12.4).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ViewerZoomMode {
    #[default]
    Fit,
    Percent100,
    Percent200,
    Custom(f32),
}

impl ViewerZoomMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fit => "Fit",
            Self::Percent100 => "100%",
            Self::Percent200 => "200%",
            Self::Custom(_) => "Zoom",
        }
    }

    #[must_use]
    pub fn scale(self, well_size: [f32; 2], src_w: u32, src_h: u32) -> f32 {
        let sw = (src_w.max(1)) as f32;
        let sh = (src_h.max(1)) as f32;
        match self {
            Self::Fit => (well_size[0] / sw).min(well_size[1] / sh).max(0.05),
            Self::Percent100 => 1.0,
            Self::Percent200 => 2.0,
            Self::Custom(z) => z.clamp(0.1, 16.0),
        }
    }
}

/// Working grading/pipeline colour space selectable in the Viewer display pipeline (`ARCH 7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WorkingSpaceChoice {
    #[default]
    UwgLinear,
    UmbraIntermediate,
    AcesCct,
}

impl WorkingSpaceChoice {
    pub const ALL: [Self; 3] = [Self::UwgLinear, Self::UmbraIntermediate, Self::AcesCct];

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::UwgLinear => "UWG Lin",
            Self::UmbraIntermediate => "UWG/UI",
            Self::AcesCct => "ACEScct",
        }
    }
}

/// Output display colour space / EOTF (`ARCH 7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OutputDisplayChoice {
    #[default]
    Rec709Gamma24,
    Srgb,
}

impl OutputDisplayChoice {
    pub const ALL: [Self; 2] = [Self::Rec709Gamma24, Self::Srgb];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rec709Gamma24 => "Rec.709 2.4",
            Self::Srgb => "sRGB",
        }
    }
}

/// Scene-linear and display values sampled at a viewer pixel (`M1-12`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PickedPixel {
    pub x: u32,
    pub y: u32,
    pub scene_linear: [f32; 4],
    pub working_code: [f32; 4],
    pub display_f32: [f32; 4],
    pub display_u8: [u8; 4],
}

/// Shared viewer interaction & display transform state (`EMAD 1.3`).
#[derive(Debug, Clone)]
pub struct ViewerState {
    pub zoom_mode: ViewerZoomMode,
    pub pan: [f32; 2],
    pub checkerboard: bool,
    pub safe_area: bool,
    pub picker_enabled: bool,
    pub working_space: WorkingSpaceChoice,
    pub output_display: OutputDisplayChoice,
    pub source_width: u32,
    pub source_height: u32,
    pub picked_coords: [u32; 2],
    pub picked_pinned: bool,
    pub picked: Option<PickedPixel>,
    pub transform_dirty: bool,
    pub notice: Option<String>,
    /// Frames dropped in the current play run (EMAD 10 drop indicator).
    pub dropped_frames: u64,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            zoom_mode: ViewerZoomMode::Fit,
            pan: [0.0, 0.0],
            checkerboard: true,
            safe_area: false,
            picker_enabled: true,
            working_space: WorkingSpaceChoice::UwgLinear,
            output_display: OutputDisplayChoice::Rec709Gamma24,
            source_width: 64,
            source_height: 36,
            picked_coords: [32, 18],
            picked_pinned: false,
            picked: None,
            transform_dirty: true,
            notice: None,
            dropped_frames: 0,
        }
    }
}

impl ViewerState {
    /// Set active timeline dimensions and recenter the initial picker coordinate if unpinned.
    pub fn set_source_dimensions(&mut self, width: u32, height: u32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.source_width != w || self.source_height != h {
            self.source_width = w;
            self.source_height = h;
            if !self.picked_pinned {
                self.picked_coords = [w / 2, h / 2];
            } else {
                self.picked_coords[0] = self.picked_coords[0].min(w - 1);
                self.picked_coords[1] = self.picked_coords[1].min(h - 1);
            }
        }
    }

    /// Pin picker coordinates to `[x, y]` clamped inside the source image.
    pub fn pick_at(&mut self, x: u32, y: u32) {
        self.picked_coords = [
            x.min(self.source_width.saturating_sub(1)),
            y.min(self.source_height.saturating_sub(1)),
        ];
        self.picked_pinned = true;
    }

    /// Reset picker to the exact center pixel `[source_width / 2, source_height / 2]`.
    pub fn pick_center(&mut self) {
        self.picked_coords = [self.source_width / 2, self.source_height / 2];
        self.picked_pinned = true;
    }

    /// Reset zoom to `Fit` and clear any pan offset (`Ctrl+0` PAR).
    pub fn reset_view(&mut self) {
        self.zoom_mode = ViewerZoomMode::Fit;
        self.pan = [0.0, 0.0];
    }

    /// Set a viewer banner notice (e.g. device-loss recovery or memory downgrade, `GV-9`).
    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.notice = Some(msg.into());
    }

    /// Clear any active viewer notice.
    pub fn clear_notice(&mut self) {
        self.notice = None;
    }
}

/// Compute displayed screen rectangle `[x0, y0, x1, y1]` inside `[well_min, well_max]`.
#[must_use]
pub fn compute_image_rect(
    well_min: [f32; 2],
    well_max: [f32; 2],
    src_w: u32,
    src_h: u32,
    zoom_mode: ViewerZoomMode,
    pan: [f32; 2],
) -> [f32; 4] {
    let well_w = (well_max[0] - well_min[0]).max(1.0);
    let well_h = (well_max[1] - well_min[1]).max(1.0);
    let scale = zoom_mode.scale([well_w, well_h], src_w, src_h);
    let disp_w = (src_w.max(1) as f32) * scale;
    let disp_h = (src_h.max(1) as f32) * scale;
    let cx = well_min[0] + well_w * 0.5 + pan[0];
    let cy = well_min[1] + well_h * 0.5 + pan[1];
    [cx - disp_w * 0.5, cy - disp_h * 0.5, cx + disp_w * 0.5, cy + disp_h * 0.5]
}

/// Map a screen cursor position onto integer pixel coordinates inside `image_rect`.
#[must_use]
pub fn screen_to_pixel(
    cursor: [f32; 2],
    image_rect: [f32; 4],
    src_w: u32,
    src_h: u32,
) -> Option<[u32; 2]> {
    let rw = image_rect[2] - image_rect[0];
    let rh = image_rect[3] - image_rect[1];
    if rw <= 0.0 || rh <= 0.0 || src_w == 0 || src_h == 0 {
        return None;
    }
    if cursor[0] < image_rect[0]
        || cursor[0] >= image_rect[2]
        || cursor[1] < image_rect[1]
        || cursor[1] >= image_rect[3]
    {
        return None;
    }
    let u = (cursor[0] - image_rect[0]) / rw;
    let v = (cursor[1] - image_rect[1]) / rh;
    let px = ((u * src_w as f32).floor() as i64).clamp(0, i64::from(src_w) - 1) as u32;
    let py = ((v * src_h as f32).floor() as i64).clamp(0, i64::from(src_h) - 1) as u32;
    Some([px, py])
}

/// Render the interactive Viewer panel controls, image well, overlays, and pixel readout.
pub fn render_viewer_panel(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    title: &str,
    viewer_tex: Option<TextureId>,
    state: &mut ViewerState,
) {
    let pad = metrics.padding_px;

    // 1. Viewer top control bar (zoom, alpha checkerboard, safe areas, ARCH 7 transform).
    for mode in [ViewerZoomMode::Fit, ViewerZoomMode::Percent100, ViewerZoomMode::Percent200] {
        let active = state.zoom_mode == mode;
        let bg = if active { theme.colors.accent } else { theme.colors.tile };
        let _c = ui.push_style_color(StyleColor::Button, bg.to_rgba_f32());
        if ui.small_button(format!("{}##vz_{title}", mode.label())) {
            state.zoom_mode = mode;
            if matches!(mode, ViewerZoomMode::Fit) {
                state.pan = [0.0, 0.0];
            }
        }
        ui.same_line();
    }
    if let ViewerZoomMode::Custom(z) = state.zoom_mode {
        ui.text_colored(theme.colors.accent.to_rgba_f32(), format!("{:.0}%", z * 100.0));
        ui.same_line();
    }

    for (label, flag) in [("Checker", &mut state.checkerboard), ("Safe", &mut state.safe_area)] {
        let bg = if *flag { theme.colors.selected } else { theme.colors.tile };
        let _c = ui.push_style_color(StyleColor::Button, bg.to_rgba_f32());
        if ui.small_button(format!("{label}##vt_{title}")) {
            *flag = !*flag;
        }
        ui.same_line();
    }

    // Working space selector (`UWG Lin`, `UWG/UI`, `ACEScct`).
    for ws in WorkingSpaceChoice::ALL {
        let active = state.working_space == ws;
        let bg = if active { theme.colors.accent } else { theme.colors.tile };
        let _c = ui.push_style_color(StyleColor::Button, bg.to_rgba_f32());
        if ui.small_button(format!("{}##vws_{title}", ws.short_label())) && !active {
            state.working_space = ws;
            state.transform_dirty = true;
        }
        ui.same_line();
    }

    // Output display selector (`Rec.709 2.4`, `sRGB`).
    for (idx, disp) in OutputDisplayChoice::ALL.into_iter().enumerate() {
        if idx > 0 {
            ui.same_line();
        }
        let active = state.output_display == disp;
        let bg = if active { theme.colors.accent } else { theme.colors.tile };
        let _c = ui.push_style_color(StyleColor::Button, bg.to_rgba_f32());
        if ui.small_button(format!("{}##vod_{title}", disp.label())) && !active {
            state.output_display = disp;
            state.transform_dirty = true;
        }
    }

    if state.dropped_frames > 0 {
        let msg = format!("{} frames dropped", state.dropped_frames);
        ui.text_colored(theme.colors.warning.to_rgba_f32(), msg);
    }

    // Optional viewer notice strip (e.g. GV-9 device-loss recovery or ME-6 memory notice).
    if let Some(notice_text) = state.notice.clone() {
        let mut dismiss = false;
        ui.text_colored(theme.colors.warning.to_rgba_f32(), notice_text);
        ui.same_line();
        if ui.small_button(format!("Dismiss##vn_{title}")) {
            dismiss = true;
        }
        if dismiss {
            state.clear_notice();
        }
    }

    // 2. Canvas well + bottom pixel readout height.
    let avail = ui.content_region_avail();
    let footer_h = (metrics.row_h_px * 1.1).max(24.0);
    let w = (avail[0] - pad).max(48.0);
    let h = (avail[1] - footer_h - pad * 1.5).max(48.0);
    let well_min = ui.cursor_screen_pos();
    let well_max = [well_min[0] + w, well_min[1] + h];

    let _ = ui.invisible_button(format!("##viewer_canvas_{title}"), [w, h]);
    let hovered = ui.is_item_hovered();

    // Handle scroll zoom & middle/Alt-left pan inside the viewer well (`SPEC_COLOR 12.4`).
    if hovered {
        let wheel = ui.io().mouse_wheel();
        if wheel.abs() > 1e-3 {
            let cur = state.zoom_mode.scale([w, h], state.source_width, state.source_height);
            let factor = if wheel > 0.0 { 1.15 } else { 1.0 / 1.15 };
            state.zoom_mode = ViewerZoomMode::Custom((cur * factor).clamp(0.1, 16.0));
        }
        if ui.is_mouse_dragging(MouseButton::Middle)
            || (ui.is_key_down(Key::ModAlt) && ui.is_mouse_dragging(MouseButton::Left))
        {
            let delta = ui.io().mouse_delta();
            state.pan[0] += delta[0];
            state.pan[1] += delta[1];
        }
    }

    let img_rect = compute_image_rect(
        well_min,
        well_max,
        state.source_width,
        state.source_height,
        state.zoom_mode,
        state.pan,
    );

    if hovered
        && state.picker_enabled
        && !ui.is_key_down(Key::ModAlt)
        && let Some([px, py]) =
            screen_to_pixel(ui.io().mouse_pos(), img_rect, state.source_width, state.source_height)
        && (ui.is_mouse_clicked(MouseButton::Left) || ui.is_mouse_down(MouseButton::Left))
    {
        state.pick_at(px, py);
    }

    let col_well = Color::from_array(theme.colors.well.to_rgba_f32());
    let col_edge = Color::from_array(theme.colors.well_edge.to_rgba_f32());
    let col_chk_a = Color::from_array(theme.colors.panel_lo.to_rgba_f32());
    let col_chk_b = Color::from_array(theme.colors.well_edge.to_rgba_f32());
    let col_safe = Color::from_array(theme.colors.text_mid.to_rgba_f32());
    let col_accent = Color::from_array(theme.colors.accent.to_rgba_f32());
    let white_tint = Color::from_array([1.0, 1.0, 1.0, 1.0]);

    ui.with_window_draw_list(|dl| {
        dl.add_rect(well_min, well_max, col_well)
            .rounding(metrics.rounding_px)
            .filled(true)
            .build();
        dl.add_rect(well_min, well_max, col_edge)
            .rounding(metrics.rounding_px)
            .thickness(metrics.splitter_px)
            .build();

        let _clip = dl.push_clip_rect(well_min, well_max, true);
        let rx0 = img_rect[0].max(well_min[0]);
        let ry0 = img_rect[1].max(well_min[1]);
        let rx1 = img_rect[2].min(well_max[0]);
        let ry1 = img_rect[3].min(well_max[1]);

        if state.checkerboard && rx1 > rx0 && ry1 > ry0 {
            let cell = (12.0 * metrics.dpi_scale).max(8.0);
            dl.add_rect([rx0, ry0], [rx1, ry1], col_chk_a).filled(true).build();
            let mut y = ry0;
            let mut row = 0_usize;
            while y < ry1 {
                let yn = (y + cell).min(ry1);
                let mut x = rx0 + if row % 2 == 1 { cell } else { 0.0 };
                while x < rx1 {
                    let xn = (x + cell).min(rx1);
                    dl.add_rect([x, y], [xn, yn], col_chk_b).filled(true).build();
                    x += cell * 2.0;
                }
                y += cell;
                row += 1;
            }
        }

        if let Some(tex) = viewer_tex {
            // White vertex tint ensures Rec.709 / sRGB display values are shown unaltered.
            dl.add_image(
                tex,
                [img_rect[0], img_rect[1]],
                [img_rect[2], img_rect[3]],
                [0.0, 0.0],
                [1.0, 1.0],
                white_tint,
            );
        }

        if state.safe_area {
            let iw = img_rect[2] - img_rect[0];
            let ih = img_rect[3] - img_rect[1];
            for inset in [0.05_f32, 0.10_f32] {
                let mx = iw * inset;
                let my = ih * inset;
                dl.add_rect(
                    [img_rect[0] + mx, img_rect[1] + my],
                    [img_rect[2] - mx, img_rect[3] - my],
                    col_safe,
                )
                .thickness(1.0)
                .build();
            }
            let cx = img_rect[0] + iw * 0.5;
            let cy = img_rect[1] + ih * 0.5;
            dl.add_line([cx - 8.0, cy], [cx + 8.0, cy], col_accent).thickness(1.0).build();
            dl.add_line([cx, cy - 8.0], [cx, cy + 8.0], col_accent).thickness(1.0).build();
        }

        if state.picker_enabled && state.source_width > 0 && state.source_height > 0 {
            let u = (state.picked_coords[0] as f32 + 0.5) / (state.source_width as f32);
            let v = (state.picked_coords[1] as f32 + 0.5) / (state.source_height as f32);
            let px = img_rect[0] + u * (img_rect[2] - img_rect[0]);
            let py = img_rect[1] + v * (img_rect[3] - img_rect[1]);
            dl.add_circle([px, py], 4.5, col_accent).thickness(1.2).build();
        }
    });

    // 3. Pixel picker readout footer (`scene-linear` + `display` 8-bit values).
    if let Some(picked) = state.picked {
        let swatch = Color::from_array([
            f32::from(picked.display_u8[0]) / 255.0,
            f32::from(picked.display_u8[1]) / 255.0,
            f32::from(picked.display_u8[2]) / 255.0,
            1.0,
        ]);
        let sw_min = ui.cursor_screen_pos();
        let sw_sz = (metrics.font_body_px * 1.1).max(12.0);
        ui.with_window_draw_list(|dl| {
            dl.add_rect(sw_min, [sw_min[0] + sw_sz, sw_min[1] + sw_sz], swatch)
                .filled(true)
                .build();
            dl.add_rect(sw_min, [sw_min[0] + sw_sz, sw_min[1] + sw_sz], col_edge)
                .thickness(1.0)
                .build();
        });
        ui.dummy([sw_sz, sw_sz]);
        ui.same_line();
        ui.text(format!(
            "({},{}) | SceneLin [{:.3}, {:.3}, {:.3}] | {} [{:.3}, {:.3}, {:.3}] | Display {} [{}, {}, {}, {}]",
            picked.x,
            picked.y,
            picked.scene_linear[0],
            picked.scene_linear[1],
            picked.scene_linear[2],
            state.working_space.short_label(),
            picked.working_code[0],
            picked.working_code[1],
            picked.working_code[2],
            state.output_display.label(),
            picked.display_u8[0],
            picked.display_u8[1],
            picked.display_u8[2],
            picked.display_u8[3],
        ));
    } else {
        ui.text_colored(
            theme.colors.text_mid.to_rgba_f32(),
            format!("{title} ({}x{})", state.source_width, state.source_height),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_fit_100_200_and_pixel_pick_roundtrip() {
        let well_min = [100.0, 50.0];
        let well_max = [740.0, 410.0]; // 640x360 well
        let fit = compute_image_rect(well_min, well_max, 64, 36, ViewerZoomMode::Fit, [0.0, 0.0]);
        assert!((fit[2] - fit[0] - 640.0).abs() < 1e-3);
        assert!((fit[3] - fit[1] - 360.0).abs() < 1e-3);

        // Exact center screen pixel of Fit rect should pick [32, 18].
        let center_px = screen_to_pixel([420.0 + 1.0, 230.0 + 1.0], fit, 64, 36);
        assert_eq!(center_px, Some([32, 18]));

        let z100 =
            compute_image_rect(well_min, well_max, 64, 36, ViewerZoomMode::Percent100, [0.0, 0.0]);
        assert!((z100[2] - z100[0] - 64.0).abs() < 1e-3);
        let z200 = compute_image_rect(
            well_min,
            well_max,
            64,
            36,
            ViewerZoomMode::Percent200,
            [10.0, -5.0],
        );
        assert!((z200[2] - z200[0] - 128.0).abs() < 1e-3);
        assert!((z200[0] - (420.0 + 10.0 - 64.0)).abs() < 1e-3);
    }
}
