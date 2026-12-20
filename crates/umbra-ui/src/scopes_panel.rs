//! Color page Video Scopes panel (`SPEC_COLOR_PAGE.md` §11, M4-10).
//!
//! Renders the 1-up / 2-up / 4-up scope layout, scope-type selectors, Low/High tonal
//! range dividers (`0.30` / `0.70` default), Colorize, Extents, Combine, 2X Zoom,
//! 123-degree skin-tone line, graph/graticule brightness, and 0%/100% reference levels.
//! Zero literal hex colours outside `Theme` (HR-07).

use crate::theme::{Hex, ScaledMetrics, Theme};
use dear_imgui_rs::{Color, Ui};

/// Skin-tone indicator angle counter-clockwise from `+Cb` axis (`SPEC_COLOR 11`).
pub const SKIN_TONE_ANGLE_DEG: f32 = 123.0;

/// UI layout mode for the Scopes panel (`1-up`, `2-up`, `4-up`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeLayout {
    OneUp,
    TwoUp,
    #[default]
    FourUp,
}

impl ScopeLayout {
    #[must_use]
    pub const fn count(self) -> usize {
        match self {
            Self::OneUp => 1,
            Self::TwoUp => 2,
            Self::FourUp => 4,
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OneUp => "1-up",
            Self::TwoUp => "2-up",
            Self::FourUp => "4-up",
        }
    }
}

/// Selectable scope view (mirrors `umbra_color::scopes::ScopeKind` without HR-03 layering dep).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeViewKind {
    #[default]
    Parade,
    Waveform,
    Vectorscope,
    Histogram,
    Cie1931,
}

impl ScopeViewKind {
    pub const ALL: [Self; 5] =
        [Self::Parade, Self::Waveform, Self::Vectorscope, Self::Histogram, Self::Cie1931];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Parade => "Parade",
            Self::Waveform => "Waveform",
            Self::Vectorscope => "Vectorscope",
            Self::Histogram => "Histogram",
            Self::Cie1931 => "CIE 1931 xy",
        }
    }
}

/// Persisted UI state for the Color page Scopes panel.
#[derive(Debug, Clone, PartialEq)]
pub struct ScopesPanelState {
    pub layout: ScopeLayout,
    pub slots: [ScopeViewKind; 4],
    pub colorize: bool,
    pub extents: bool,
    pub combine: bool,
    pub low_range: f32,
    pub high_range: f32,
    pub zoom_2x: bool,
    pub show_skin_line: bool,
    pub graph_brightness: f32,
    pub graticule_brightness: f32,
    pub ref_low: f32,
    pub ref_high: f32,
    /// Optional latest RGB histogram/scope bins fed by the live GPU renderer (future hook).
    pub show_options: bool,
}

impl Default for ScopesPanelState {
    fn default() -> Self {
        Self {
            layout: ScopeLayout::FourUp,
            slots: [
                ScopeViewKind::Parade,
                ScopeViewKind::Waveform,
                ScopeViewKind::Vectorscope,
                ScopeViewKind::Histogram,
            ],
            colorize: true,
            extents: false,
            combine: false,
            low_range: 0.30,
            high_range: 0.70,
            zoom_2x: false,
            show_skin_line: true,
            graph_brightness: 0.5,
            graticule_brightness: 0.5,
            ref_low: 0.0,
            ref_high: 1.0,
            show_options: false,
        }
    }
}

#[inline]
fn col(h: Hex) -> Color {
    Color::from_array(h.to_rgba_f32())
}

#[inline]
fn col_alpha(h: Hex, a: f32) -> Color {
    let mut rgba = h.to_rgba_f32();
    rgba[3] = (rgba[3] * a).clamp(0.0, 1.0);
    Color::from_array(rgba)
}

/// Draw the Color page Scopes panel (`SPEC_COLOR_PAGE.md` §11).
pub fn draw_scopes_panel(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut ScopesPanelState,
) {
    // Top toolbar: layout switcher (1-up / 2-up / 4-up) + options toggle.
    for layout in [ScopeLayout::OneUp, ScopeLayout::TwoUp, ScopeLayout::FourUp] {
        let active = state.layout == layout;
        if active {
            let _c = ui.push_style_color(
                dear_imgui_rs::StyleColor::Text,
                theme.colors.accent.to_rgba_f32(),
            );
            if ui.small_button(layout.label()) {
                state.layout = layout;
            }
        } else if ui.small_button(layout.label()) {
            state.layout = layout;
        }
        ui.same_line();
    }
    let opt_lbl = if state.show_options { "Options -" } else { "Options +" };
    if ui.small_button(opt_lbl) {
        state.show_options = !state.show_options;
    }

    if state.show_options {
        ui.separator();
        ui.checkbox("Colorize", &mut state.colorize);
        ui.same_line();
        ui.checkbox("Extents", &mut state.extents);
        ui.same_line();
        ui.checkbox("Combine", &mut state.combine);
        ui.checkbox("2X Zoom", &mut state.zoom_2x);
        ui.same_line();
        ui.checkbox("Skin Line (123 deg)", &mut state.show_skin_line);
        ui.slider("Low Range", &mut state.low_range, 0.0, state.high_range.max(0.01));
        ui.slider("High Range", &mut state.high_range, state.low_range.min(0.99), 1.0);
        ui.slider("Graph", &mut state.graph_brightness, 0.0, 1.0);
        ui.slider("Graticule", &mut state.graticule_brightness, 0.0, 1.0);
        ui.slider("Ref Low", &mut state.ref_low, 0.0, state.ref_high.max(0.01));
        ui.slider("Ref High", &mut state.ref_high, state.ref_low.min(0.99), 1.0);
        if ui.small_button("Reset Ranges") {
            let d = ScopesPanelState::default();
            state.low_range = d.low_range;
            state.high_range = d.high_range;
            state.graph_brightness = d.graph_brightness;
            state.graticule_brightness = d.graticule_brightness;
            state.ref_low = d.ref_low;
            state.ref_high = d.ref_high;
        }
    }

    ui.separator();
    let avail = ui.content_region_avail();
    let gap = metrics.padding_px.max(4.0);
    let (cols, rows) = match state.layout {
        ScopeLayout::OneUp => (1usize, 1usize),
        ScopeLayout::TwoUp => (2, 1),
        ScopeLayout::FourUp => (2, 2),
    };
    let cell_w = ((avail[0] - gap * (cols as f32 - 1.0)) / cols as f32).max(40.0);
    let cell_h = ((avail[1] - gap * (rows as f32 - 1.0)) / rows as f32).max(40.0);

    for r in 0..rows {
        for c in 0..cols {
            let idx = r * cols + c;
            if c > 0 {
                ui.same_line_with_spacing(0.0, gap);
            }
            let kind = state.slots[idx];
            let child_id = format!("##scope_cell_{idx}");
            ui.child_window(&child_id).size([cell_w, cell_h]).build(|| {
                if ui.small_button(format!("{}##kind_{idx}", kind.label())) {
                    let pos = ScopeViewKind::ALL.iter().position(|&k| k == kind).unwrap_or(0);
                    state.slots[idx] = ScopeViewKind::ALL[(pos + 1) % ScopeViewKind::ALL.len()];
                }
                let origin = ui.cursor_screen_pos();
                let rem = ui.content_region_avail();
                let sw = rem[0].max(24.0);
                let sh = rem[1].max(24.0);
                let p1 = [origin[0] + sw, origin[1] + sh];
                ui.with_window_draw_list(|dl| {
                    let _clip = dl.push_clip_rect(origin, p1, true);
                    dl.add_rect(origin, p1, col(theme.colors.scope)).filled(true).build();
                    dl.add_rect(origin, p1, col(theme.colors.well_edge)).build();
                    draw_graticule(dl, theme, origin, sw, sh, kind, state);
                });
                let _ = ui.invisible_button(format!("##scope_canvas_{idx}"), [sw, sh]);
            });
        }
    }
}

fn draw_graticule(
    dl: &dear_imgui_rs::DrawListMut<'_>,
    theme: &Theme,
    origin: [f32; 2],
    w: f32,
    h: f32,
    kind: ScopeViewKind,
    state: &ScopesPanelState,
) {
    let grat_alpha = (0.15 + state.graticule_brightness * 0.65).clamp(0.05, 0.9);
    let grat = col_alpha(theme.colors.text_dim, grat_alpha);
    let ref_col =
        col_alpha(theme.colors.accent, (0.25 + state.graticule_brightness * 0.5).clamp(0.1, 0.9));
    let div_col = col_alpha(
        theme.colors.warning,
        (0.20 + state.graticule_brightness * 0.45).clamp(0.1, 0.85),
    );

    match kind {
        ScopeViewKind::Waveform | ScopeViewKind::Parade => {
            for step in 0..=4 {
                let t = step as f32 * 0.25;
                let y = origin[1] + (1.0 - t) * h;
                dl.add_line([origin[0], y], [origin[0] + w, y], grat).build();
            }
            // Reference 0% / 100% levels (adjustable).
            let y_ref_lo = origin[1] + (1.0 - state.ref_low.clamp(0.0, 1.0)) * h;
            let y_ref_hi = origin[1] + (1.0 - state.ref_high.clamp(0.0, 1.0)) * h;
            dl.add_line([origin[0], y_ref_lo], [origin[0] + w, y_ref_lo], ref_col).build();
            dl.add_line([origin[0], y_ref_hi], [origin[0] + w, y_ref_hi], ref_col).build();
            // Low / High range dividers (default 0.30 / 0.70).
            let y_lo = origin[1] + (1.0 - state.low_range.clamp(0.0, 1.0)) * h;
            let y_hi = origin[1] + (1.0 - state.high_range.clamp(0.0, 1.0)) * h;
            dl.add_line([origin[0], y_lo], [origin[0] + w, y_lo], div_col).build();
            dl.add_line([origin[0], y_hi], [origin[0] + w, y_hi], div_col).build();
            if kind == ScopeViewKind::Parade && !state.combine {
                let x1 = origin[0] + w / 3.0;
                let x2 = origin[0] + (2.0 * w) / 3.0;
                dl.add_line([x1, origin[1]], [x1, origin[1] + h], grat).build();
                dl.add_line([x2, origin[1]], [x2, origin[1] + h], grat).build();
            }
        }
        ScopeViewKind::Vectorscope => {
            let cx = origin[0] + w * 0.5;
            let cy = origin[1] + h * 0.5;
            let rad = (w.min(h) * 0.42).max(8.0);
            if let Some(segs) = std::num::NonZeroUsize::new(48) {
                dl.add_circle([cx, cy], rad, grat).num_segments(segs).build();
                dl.add_circle([cx, cy], rad * 0.75, grat).num_segments(segs).build();
            }
            dl.add_line([cx - rad, cy], [cx + rad, cy], grat).build();
            dl.add_line([cx, cy - rad], [cx, cy + rad], grat).build();
            if state.show_skin_line {
                let ang = SKIN_TONE_ANGLE_DEG.to_radians();
                let dx = ang.cos() * rad;
                let dy = -ang.sin() * rad;
                dl.add_line([cx, cy], [cx + dx, cy + dy], div_col).build();
            }
            if state.zoom_2x {
                dl.add_text([origin[0] + 6.0, origin[1] + 4.0], col(theme.colors.accent), "2X");
            }
        }
        ScopeViewKind::Histogram => {
            for step in 1..4 {
                let x = origin[0] + (step as f32 * 0.25) * w;
                dl.add_line([x, origin[1]], [x, origin[1] + h], grat).build();
            }
            let x_lo = origin[0] + state.low_range.clamp(0.0, 1.0) * w;
            let x_hi = origin[0] + state.high_range.clamp(0.0, 1.0) * w;
            dl.add_line([x_lo, origin[1]], [x_lo, origin[1] + h], div_col).build();
            dl.add_line([x_hi, origin[1]], [x_hi, origin[1] + h], div_col).build();
        }
        ScopeViewKind::Cie1931 => {
            // Subtle Rec.709 triangle overlay inside normalized (x in 0..0.8, y in 0..0.9).
            let map =
                |cx: f32, cy: f32| [origin[0] + (cx / 0.8) * w, origin[1] + (1.0 - cy / 0.9) * h];
            let r = map(0.64, 0.33);
            let g = map(0.30, 0.60);
            let b = map(0.15, 0.06);
            let wpt = map(0.3127, 0.3290);
            dl.add_line(r, g, ref_col).build();
            dl.add_line(g, b, ref_col).build();
            dl.add_line(b, r, ref_col).build();
            dl.add_circle(wpt, 3.0, grat).filled(true).build();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec_color_11() {
        let s = ScopesPanelState::default();
        assert_eq!(s.layout, ScopeLayout::FourUp);
        assert_eq!(s.layout.count(), 4);
        assert!((s.low_range - 0.30).abs() < 1e-6);
        assert!((s.high_range - 0.70).abs() < 1e-6);
        assert!((SKIN_TONE_ANGLE_DEG - 123.0).abs() < 1e-6);
        assert!((s.ref_low - 0.0).abs() < 1e-6);
        assert!((s.ref_high - 1.0).abs() < 1e-6);
    }
}
