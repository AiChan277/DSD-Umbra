//! Color page left palettes: Primaries (Wheels / Bars), RGB Mixer, and shared wheel math
//! (`SPEC_COLOR_PAGE.md` §7.1, §7.5; M4-06). Zero literal hex colours (HR-07).

use crate::theme::{Hex, ScaledMetrics, Theme};
use dear_imgui_rs::{Color, MouseButton, Ui};
use umbra_core::color_graph::{Corrector, Primaries, RgbMixer, Rgby};

/// Active mode inside the left Color palettes dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteTab {
    #[default]
    PrimariesWheels,
    PrimariesBars,
    LogWheels,
    HdrWheels,
    Curves,
    RgbMixer,
    Blur,
    Key,
}

/// Apply a balanced wheel-ball drag delta (`dx`, `dy` normalized) where `dR + dG + dB = 0`
/// so the master luminance stays unaffected (`SPEC_COLOR_PAGE.md` §7.1.1).
/// Holding `fine` (Alt/Ctrl) scales sensitivity to 1/10.
#[must_use]
pub fn apply_wheel_ball_drag(base: [f32; 3], dx: f32, dy: f32, fine: bool) -> [f32; 3] {
    let scale = if fine { 0.05 } else { 0.5 };
    let ux = dx * scale;
    let uy = -dy * scale;
    // Map 2D circle onto balanced RGB basis (R = 0 deg, G = 120 deg, B = 240 deg).
    let dr = ux;
    let dg = -0.5 * ux + 0.866_025_4 * uy;
    let db = -0.5 * ux - 0.866_025_4 * uy;
    let mean = (dr + dg + db) / 3.0;
    [base[0] + dr - mean, base[1] + dg - mean, base[2] + db - mean]
}

/// Apply a master ring drag (`dx` in pixels) with `fine` 1/10 modifier.
#[must_use]
pub fn apply_wheel_ring_drag(base_y: f32, dx: f32, min: f32, max: f32, fine: bool) -> f32 {
    let scale = if fine { 0.0005 } else { 0.005 };
    (base_y + dx * scale).clamp(min, max)
}

/// Reset one `Rgby` wheel to its neutral value (`0.0` for Lift/Gamma, `1.0` for Gain).
#[must_use]
pub const fn reset_wheel(neutral: f32) -> Rgby {
    Rgby::splat(neutral)
}

#[inline]
fn col(h: Hex) -> Color {
    Color::from_array(h.to_rgba_f32())
}

/// Draw the Color page left palettes dock for the selected Corrector (`SPEC_COLOR 7.1, 7.5`).
/// Returns `true` when any parameter changed.
pub fn draw_primaries_palette(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    tab: &mut PaletteTab,
    corrector: &mut Corrector,
    auto_balance_requested: &mut bool,
) -> bool {
    let mut changed = false;
    if ui.small_button("Wheels") {
        *tab = PaletteTab::PrimariesWheels;
    }
    ui.same_line();
    if ui.small_button("Bars") {
        *tab = PaletteTab::PrimariesBars;
    }
    ui.same_line();
    if ui.small_button("Log") {
        *tab = PaletteTab::LogWheels;
    }
    ui.same_line();
    if ui.small_button("HDR") {
        *tab = PaletteTab::HdrWheels;
    }
    ui.same_line();
    if ui.small_button("Curves") {
        *tab = PaletteTab::Curves;
    }
    ui.same_line();
    if ui.small_button("RGB Mixer") {
        *tab = PaletteTab::RgbMixer;
    }
    ui.same_line();
    if ui.small_button("Blur") {
        *tab = PaletteTab::Blur;
    }
    ui.same_line();
    if ui.small_button("Key") {
        *tab = PaletteTab::Key;
    }
    ui.same_line();
    if ui.small_button("Auto") {
        *auto_balance_requested = true;
    }
    ui.separator();

    match *tab {
        PaletteTab::PrimariesWheels => {
            changed |= draw_top_row(&mut corrector.primaries, ui);
            ui.separator();
            let fine = ui.io().key_ctrl() || ui.io().key_alt();
            let wheel_r = (metrics.row_h_px * 1.9).max(28.0);
            changed |= draw_wheel_rgby(
                ui,
                theme,
                metrics,
                "Lift",
                &mut corrector.primaries.lift,
                0.0,
                -1.0,
                1.0,
                wheel_r,
                fine,
            );
            ui.same_line();
            changed |= draw_wheel_rgby(
                ui,
                theme,
                metrics,
                "Gamma",
                &mut corrector.primaries.gamma,
                0.0,
                -1.0,
                1.0,
                wheel_r,
                fine,
            );
            ui.same_line();
            changed |= draw_wheel_rgby(
                ui,
                theme,
                metrics,
                "Gain",
                &mut corrector.primaries.gain,
                1.0,
                0.0,
                16.0,
                wheel_r,
                fine,
            );
            ui.same_line();
            changed |= draw_offset_wheel(
                ui,
                theme,
                metrics,
                &mut corrector.primaries.offset,
                wheel_r,
                fine,
            );
            ui.separator();
            changed |= draw_bottom_row(&mut corrector.primaries, ui);
        }
        PaletteTab::PrimariesBars => {
            changed |= draw_top_row(&mut corrector.primaries, ui);
            ui.separator();
            changed |= draw_bars(&mut corrector.primaries, ui);
            ui.separator();
            changed |= draw_bottom_row(&mut corrector.primaries, ui);
        }
        PaletteTab::LogWheels => {
            let l = &mut corrector.log;
            changed |= ui.slider("Low Range", &mut l.low_range, 0.0, 1.0);
            changed |= ui.slider("High Range", &mut l.high_range, 0.0, 1.0);
            changed |= ui.slider("Low Soft", &mut l.low_soft, 0.0, 0.5);
            changed |= ui.slider("High Soft", &mut l.high_soft, 0.0, 0.5);
            ui.separator();
            for (name, arr) in [
                ("Shadow", &mut l.shadow),
                ("Midtone", &mut l.midtone),
                ("Highlight", &mut l.highlight),
                ("Offset", &mut l.offset),
            ] {
                changed |= ui.slider(format!("{name} R"), &mut arr[0], -1.0, 1.0);
                changed |= ui.slider(format!("{name} G"), &mut arr[1], -1.0, 1.0);
                changed |= ui.slider(format!("{name} B"), &mut arr[2], -1.0, 1.0);
            }
        }
        PaletteTab::HdrWheels => {
            let h = &mut corrector.hdr;
            changed |= ui.slider("Zone Pivot", &mut h.zone_pivot_stops, -4.0, 4.0);
            changed |= ui.slider("Black Offset", &mut h.black_offset, -0.1, 0.1);
            ui.separator();
            for (name, z) in [
                ("Black", &mut h.black),
                ("Dark", &mut h.dark),
                ("Shadow", &mut h.shadow),
                ("Light", &mut h.light),
                ("Highlight", &mut h.highlight),
                ("Specular", &mut h.specular),
                ("Global", &mut h.global),
            ] {
                changed |= ui.checkbox(format!("{name} On"), &mut z.enabled);
                changed |= ui.slider(format!("{name} Exp"), &mut z.exposure_stops, -4.0, 4.0);
                changed |= ui.slider(format!("{name} Sat"), &mut z.saturation, 0.0, 2.0);
                if name != "Global" {
                    changed |= ui.slider(format!("{name} Range"), &mut z.range_stops, -8.0, 8.0);
                    changed |= ui.slider(format!("{name} Falloff"), &mut z.falloff, 0.05, 3.0);
                }
            }
        }
        PaletteTab::Curves => {
            let cv = &mut corrector.curves;
            changed |= ui.checkbox("Ganged YRGB", &mut cv.ganged);
            changed |= ui.slider("Intensity R", &mut cv.intensity[0], 0.0, 100.0);
            changed |= ui.slider("Intensity G", &mut cv.intensity[1], 0.0, 100.0);
            changed |= ui.slider("Intensity B", &mut cv.intensity[2], 0.0, 100.0);
            changed |= ui.slider("Intensity Y", &mut cv.intensity[3], 0.0, 100.0);
            changed |= ui.slider("Soft Clip Low", &mut cv.soft_clip_low, 0.0, 0.5);
            changed |= ui.slider("Soft Clip High", &mut cv.soft_clip_high, 0.0, 0.5);
            if ui.button("Reset Curves") {
                *cv = umbra_core::color_graph::Curves::default();
                changed = true;
            }
        }
        PaletteTab::RgbMixer => {
            changed |= draw_rgb_mixer(&mut corrector.rgb_mixer, ui);
        }
        PaletteTab::Blur => {
            let b = &mut corrector.blur;
            for (label, m) in [
                ("Blur", umbra_core::color_graph::BlurMode::Blur),
                ("Sharpen", umbra_core::color_graph::BlurMode::Sharpen),
                ("Mist", umbra_core::color_graph::BlurMode::Mist),
            ] {
                if ui.small_button(label) {
                    b.mode = m;
                    changed = true;
                }
                ui.same_line();
            }
            ui.checkbox("Gang", &mut b.ganged);
            if b.ganged {
                let mut r = b.radius[0];
                if ui.slider("Radius", &mut r, 0.0, 1.0) {
                    b.radius = [r; 3];
                    changed = true;
                }
                let mut hv = b.hv_ratio[0];
                if ui.slider("H/V Ratio", &mut hv, 0.0, 1.0) {
                    b.hv_ratio = [hv; 3];
                    changed = true;
                }
                let mut sc = b.scaling[0];
                if ui.slider("Scaling", &mut sc, 0.0, 1.0) {
                    b.scaling = [sc; 3];
                    changed = true;
                }
            } else {
                for (i, ch) in ["R", "G", "B"].iter().enumerate() {
                    changed |= ui.slider(format!("Radius {ch}"), &mut b.radius[i], 0.0, 1.0);
                    changed |= ui.slider(format!("H/V {ch}"), &mut b.hv_ratio[i], 0.0, 1.0);
                }
            }
            changed |= ui.slider("Coring", &mut b.coring_softness, 0.0, 1.0);
            changed |= ui.slider("Level", &mut b.level, 0.0, 100.0);
            changed |= ui.slider("Mist Mix", &mut b.mix, 0.0, 100.0);
        }
        PaletteTab::Key => {
            let k = &mut corrector.key;
            ui.text("Key Input");
            changed |= ui.slider("In Gain", &mut k.input_gain, 0.0, 2.0);
            changed |= ui.slider("In Offset", &mut k.input_offset, -1.0, 1.0);
            changed |= ui.checkbox("In Invert", &mut k.input_invert);
            changed |= ui.checkbox("In Matte (off=Mask)", &mut k.input_matte);
            ui.separator();
            ui.text("Qualifier / Window");
            changed |= ui.slider("Qual Gain", &mut k.qualifier_gain, 0.0, 2.0);
            changed |= ui.slider("Qual Offset", &mut k.qualifier_offset, -1.0, 1.0);
            changed |= ui.checkbox("Qual Invert", &mut k.qualifier_invert);
            changed |= ui.checkbox("Qual Matte (off=Mask)", &mut k.qualifier_matte);
            ui.separator();
            ui.text("Key Output");
            changed |= ui.slider("Out Gain", &mut k.output_gain, 0.0, 2.0);
            changed |= ui.slider("Out Offset", &mut k.output_offset, -1.0, 1.0);
            changed |= ui.checkbox("Out Invert", &mut k.output_invert);
        }
    }
    changed
}

fn draw_top_row(p: &mut Primaries, ui: &Ui) -> bool {
    let mut c = false;
    c |= ui.slider("Temp", &mut p.temp, -4000.0, 4000.0);
    c |= ui.slider("Tint", &mut p.tint, -100.0, 100.0);
    c |= ui.slider("Contrast", &mut p.contrast, 0.0, 2.0);
    c |= ui.slider("Pivot", &mut p.pivot, 0.0, 1.0);
    c |= ui.slider("Mid/Detail", &mut p.midtone_detail, -100.0, 100.0);
    c
}

fn draw_bottom_row(p: &mut Primaries, ui: &Ui) -> bool {
    let mut c = false;
    c |= ui.slider("Col Boost", &mut p.color_boost, -100.0, 100.0);
    c |= ui.slider("Shadows", &mut p.shadows, -100.0, 100.0);
    c |= ui.slider("Highlights", &mut p.highlights, -100.0, 100.0);
    c |= ui.slider("Sat", &mut p.saturation, 0.0, 100.0);
    c |= ui.slider("Hue", &mut p.hue, 0.0, 100.0);
    c |= ui.slider("Lum Mix", &mut p.lum_mix, 0.0, 100.0);
    c
}

#[allow(clippy::too_many_arguments)]
fn draw_wheel_rgby(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    name: &str,
    val: &mut Rgby,
    neutral: f32,
    min: f32,
    max: f32,
    radius: f32,
    fine: bool,
) -> bool {
    let mut changed = false;
    let diam = radius * 2.0;
    ui.child_window(format!("##wheel_{name}"))
        .size([diam + metrics.padding_px * 2.0, diam + metrics.row_h_px * 2.4])
        .build(|| {
            ui.text(name);
            ui.same_line();
            if ui.small_button("R") {
                *val = reset_wheel(neutral);
                changed = true;
            }
            let pos = ui.cursor_screen_pos();
            let center = [pos[0] + radius, pos[1] + radius];
            ui.invisible_button(format!("##ball_{name}"), [diam, diam]);
            if ui.is_item_active() && ui.is_mouse_dragging(MouseButton::Left) {
                let d = ui.io().mouse_delta();
                let next = apply_wheel_ball_drag(
                    [val.r, val.g, val.b],
                    d[0] / radius,
                    d[1] / radius,
                    fine,
                );
                val.r = next[0].clamp(min, max);
                val.g = next[1].clamp(min, max);
                val.b = next[2].clamp(min, max);
                changed = true;
            }
            if ui.is_item_hovered() && ui.is_mouse_double_clicked(MouseButton::Left) {
                *val = reset_wheel(neutral);
                changed = true;
            }
            // Visual disc + balanced puck position.
            let dr = val.r - neutral;
            let dg = val.g - neutral;
            let db = val.b - neutral;
            let px = center[0] + (dr - 0.5 * (dg + db)) * radius * 0.6;
            let py = center[1] - (0.866_025_4 * (dg - db)) * radius * 0.6;
            ui.with_window_draw_list(|dl| {
                dl.add_circle(center, radius, col(theme.colors.well)).filled(true).build();
                dl.add_circle(center, radius, col(theme.colors.well_edge)).thickness(1.5).build();
                dl.add_circle([px, py], 4.0, col(theme.colors.accent)).filled(true).build();
            });
            // Master ring slider.
            let ring_pos = ui.cursor_screen_pos();
            ui.invisible_button(format!("##ring_{name}"), [diam, metrics.row_h_px * 0.7]);
            if ui.is_item_active() && ui.is_mouse_dragging(MouseButton::Left) {
                let d = ui.io().mouse_delta();
                val.y = apply_wheel_ring_drag(val.y, d[0], min, max, fine);
                changed = true;
            }
            ui.with_window_draw_list(|dl| {
                dl.add_rect(
                    ring_pos,
                    [ring_pos[0] + diam, ring_pos[1] + metrics.row_h_px * 0.5],
                    col(theme.colors.tile),
                )
                .filled(true)
                .build();
            });
            ui.text(format!("{:.2} {:.2} {:.2} {:.2}", val.y, val.r, val.g, val.b));
        });
    changed
}

fn draw_offset_wheel(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    offset: &mut [f32; 3],
    radius: f32,
    fine: bool,
) -> bool {
    let mut tmp = Rgby { r: offset[0], g: offset[1], b: offset[2], y: 0.0 };
    let changed =
        draw_wheel_rgby(ui, theme, metrics, "Offset", &mut tmp, 0.0, -1.0, 1.0, radius, fine);
    if changed {
        *offset = [tmp.r, tmp.g, tmp.b];
    }
    changed
}

fn draw_bars(p: &mut Primaries, ui: &Ui) -> bool {
    let mut c = false;
    let mut row = |label: &str, v: &mut Rgby, min: f32, max: f32| {
        c |= ui.slider(format!("{label} Y"), &mut v.y, min, max);
        c |= ui.slider(format!("{label} R"), &mut v.r, min, max);
        c |= ui.slider(format!("{label} G"), &mut v.g, min, max);
        c |= ui.slider(format!("{label} B"), &mut v.b, min, max);
    };
    row("Lift", &mut p.lift, -1.0, 1.0);
    row("Gamma", &mut p.gamma, -1.0, 1.0);
    row("Gain", &mut p.gain, 0.0, 16.0);
    c |= ui.slider("Offset R", &mut p.offset[0], -1.0, 1.0);
    c |= ui.slider("Offset G", &mut p.offset[1], -1.0, 1.0);
    c |= ui.slider("Offset B", &mut p.offset[2], -1.0, 1.0);
    c
}

fn draw_rgb_mixer(m: &mut RgbMixer, ui: &Ui) -> bool {
    let mut c = false;
    c |= ui.checkbox("Preserve Luminance", &mut m.preserve_luminance);
    c |= ui.checkbox("Monochrome", &mut m.monochrome);
    let names = ["Red Out", "Green Out", "Blue Out"];
    for (r, name) in names.iter().enumerate() {
        c |= ui.slider(format!("{name} R"), &mut m.rows[r][0], -2.0, 3.0);
        c |= ui.slider(format!("{name} G"), &mut m.rows[r][1], -2.0, 3.0);
        c |= ui.slider(format!("{name} B"), &mut m.rows[r][2], -2.0, 3.0);
    }
    if ui.button("Reset Mixer") {
        *m = RgbMixer::default();
        c = true;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_ball_drag_is_balanced_and_fine_is_one_tenth() {
        let normal = apply_wheel_ball_drag([0.0; 3], 0.2, -0.1, false);
        let fine = apply_wheel_ball_drag([0.0; 3], 0.2, -0.1, true);
        assert!((normal[0] + normal[1] + normal[2]).abs() < 1e-6);
        assert!((fine[0] * 10.0 - normal[0]).abs() < 1e-6);
        assert!((fine[1] * 10.0 - normal[1]).abs() < 1e-6);
        assert!((fine[2] * 10.0 - normal[2]).abs() < 1e-6);
    }

    #[test]
    fn wheel_ring_drag_and_reset() {
        let y = apply_wheel_ring_drag(0.0, 20.0, -1.0, 1.0, false);
        let yf = apply_wheel_ring_drag(0.0, 20.0, -1.0, 1.0, true);
        assert!((y - 0.1).abs() < 1e-6);
        assert!((yf - 0.01).abs() < 1e-6);
        assert_eq!(reset_wheel(1.0), Rgby::splat(1.0));
        assert_eq!(reset_wheel(0.0), Rgby::splat(0.0));
    }
}
