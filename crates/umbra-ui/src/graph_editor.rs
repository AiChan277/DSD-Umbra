//! Stage Graph Editor and Dope Sheet panel (`SPEC_STAGE_PAGE.md` §11, §13; M6-08).
//!
//! Zero literal hex colour strings (`HR-07`): every colour comes from [`Theme`].

use std::collections::BTreeMap;

use dear_imgui_rs::{Color, Ui};
use umbra_core::ids::CurveId;
use umbra_core::keyframe::{Curve, Handle, Interp, Key};

use crate::theme::Theme;

/// Ease presets offered by the Graph Editor toolbar (`SPEC_STAGE_PAGE.md` §11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EasePreset {
    Auto,
    Linear,
    Constant,
    EaseIn,
    EaseOut,
    EaseInOut,
}

/// Deferred edit action emitted during Graph Editor rendering.
#[derive(Debug, Clone, PartialEq)]
pub enum GraphEditorAction {
    SetPreset {
        curve: CurveId,
        key_index: usize,
        preset: EasePreset,
    },
    SetKeyHandles {
        curve: CurveId,
        key_index: usize,
        in_handle: Handle,
        out_handle: Handle,
        broken: bool,
    },
    MoveKey {
        curve: CurveId,
        key_index: usize,
        t: f64,
        v: f64,
    },
}

/// Persistent UI state of `Panel::GraphEditor`.
#[derive(Debug, Clone)]
pub struct GraphEditorState {
    pub active_curves: Vec<CurveId>,
    pub selected_key: Option<(CurveId, usize)>,
    pub dope_sheet: bool,
    pub time_min: f64,
    pub time_max: f64,
    pub val_min: f64,
    pub val_max: f64,
    pub pending: Vec<GraphEditorAction>,
}

impl Default for GraphEditorState {
    fn default() -> Self {
        Self {
            active_curves: Vec::new(),
            selected_key: None,
            dope_sheet: false,
            time_min: 0.0,
            time_max: 120.0,
            val_min: -10.0,
            val_max: 110.0,
            pending: Vec::new(),
        }
    }
}

impl GraphEditorState {
    /// Fit time and value view bounds to all active (or all available) curves (`F` shortcut).
    pub fn frame_all(&mut self, curves: &BTreeMap<CurveId, Curve>) {
        let mut t0 = f64::INFINITY;
        let mut t1 = f64::NEG_INFINITY;
        let mut v0 = f64::INFINITY;
        let mut v1 = f64::NEG_INFINITY;
        let use_all = self.active_curves.is_empty();
        for (id, c) in curves {
            if !use_all && !self.active_curves.contains(id) {
                continue;
            }
            for k in &c.keys {
                t0 = t0.min(k.t);
                t1 = t1.max(k.t);
                v0 = v0.min(k.v).min(k.v + k.in_handle.dv).min(k.v + k.out_handle.dv);
                v1 = v1.max(k.v).max(k.v + k.in_handle.dv).max(k.v + k.out_handle.dv);
            }
        }
        if t0.is_finite() && t1.is_finite() {
            let dt = (t1 - t0).max(1.0) * 0.1;
            let dv = (v1 - v0).max(1.0) * 0.15;
            self.time_min = t0 - dt;
            self.time_max = t1 + dt;
            self.val_min = v0 - dv;
            self.val_max = v1 + dv;
        }
    }
}

/// Apply an [`EasePreset`] to key `idx` of `curve` (mutating interpolation and tangent handles).
pub fn apply_ease_preset(curve: &mut Curve, idx: usize, preset: EasePreset) {
    let n = curve.keys.len();
    if idx >= n {
        return;
    }
    let prev_dt = if idx > 0 { (curve.keys[idx].t - curve.keys[idx - 1].t).max(1e-3) } else { 0.0 };
    let next_dt =
        if idx + 1 < n { (curve.keys[idx + 1].t - curve.keys[idx].t).max(1e-3) } else { 0.0 };
    match preset {
        EasePreset::Auto => {
            curve.keys[idx].interp = Interp::Bezier;
            curve.keys[idx].broken = false;
            curve.auto_tangents();
        }
        EasePreset::Linear => {
            curve.keys[idx].interp = Interp::Linear;
            curve.keys[idx].in_handle = Handle::default();
            curve.keys[idx].out_handle = Handle::default();
            curve.keys[idx].broken = false;
        }
        EasePreset::Constant => {
            curve.keys[idx].interp = Interp::Constant;
            curve.keys[idx].in_handle = Handle::default();
            curve.keys[idx].out_handle = Handle::default();
            curve.keys[idx].broken = false;
        }
        EasePreset::EaseIn => {
            curve.keys[idx].interp = Interp::Bezier;
            curve.keys[idx].in_handle = Handle { dt: -prev_dt * 0.42, dv: 0.0 };
            curve.keys[idx].out_handle = Handle { dt: next_dt * 0.33, dv: 0.0 };
            curve.keys[idx].broken = true;
        }
        EasePreset::EaseOut => {
            curve.keys[idx].interp = Interp::Bezier;
            curve.keys[idx].in_handle = Handle { dt: -prev_dt * 0.33, dv: 0.0 };
            curve.keys[idx].out_handle = Handle { dt: next_dt * 0.42, dv: 0.0 };
            curve.keys[idx].broken = true;
        }
        EasePreset::EaseInOut => {
            curve.keys[idx].interp = Interp::Bezier;
            curve.keys[idx].in_handle = Handle { dt: -prev_dt * 0.42, dv: 0.0 };
            curve.keys[idx].out_handle = Handle { dt: next_dt * 0.42, dv: 0.0 };
            curve.keys[idx].broken = false;
        }
    }
}

/// Set tangent handles on key `idx` of `curve`, enforcing non-negative out `dt` and non-positive in `dt`.
pub fn set_key_handles(
    curve: &mut Curve,
    idx: usize,
    in_handle: Handle,
    out_handle: Handle,
    broken: bool,
) -> Result<(), String> {
    let k = curve.keys.get_mut(idx).ok_or_else(|| format!("no key index {idx}"))?;
    k.interp = Interp::Bezier;
    k.in_handle = Handle { dt: in_handle.dt.min(0.0), dv: in_handle.dv };
    k.out_handle = Handle { dt: out_handle.dt.max(0.0), dv: out_handle.dv };
    k.broken = broken;
    Ok(())
}

/// Ensure a curve has keys sorted after an edit, returning the updated key index.
pub fn move_curve_key(curve: &mut Curve, idx: usize, t: f64, v: f64) -> Option<usize> {
    if idx >= curve.keys.len() {
        return None;
    }
    let mut k: Key = curve.keys.remove(idx);
    k.t = t;
    k.v = v;
    curve.set_key(k);
    curve.keys.iter().position(|x| (x.t - t).abs() < 1e-9 && (x.v - v).abs() < 1e-9)
}

/// Draw the Graph Editor / Dope Sheet panel inside `Panel::GraphEditor`.
pub fn draw_graph_editor_panel(
    ui: &Ui,
    theme: &Theme,
    state: &mut GraphEditorState,
    curves: &BTreeMap<CurveId, Curve>,
) {
    let c_accent = Color::from_array(theme.colors.accent.to_rgba_f32());
    let c_grid = Color::from_array(theme.colors.line.to_rgba_f32());
    let c_bg = Color::from_array(theme.colors.well.to_rgba_f32());
    let c_text = Color::from_array(theme.colors.text.to_rgba_f32());
    let c_dim = Color::from_array(theme.colors.text_dim.to_rgba_f32());

    // Toolbar row: ease presets, Frame All (F), and Dope Sheet toggle.
    let mode_lbl = if state.dope_sheet { "Curve View" } else { "Dope Sheet" };
    if ui.button(mode_lbl) {
        state.dope_sheet = !state.dope_sheet;
    }
    ui.same_line();
    if ui.button("Frame All (F)") {
        state.frame_all(curves);
    }
    for (lbl, preset) in [
        ("Auto", EasePreset::Auto),
        ("Lin", EasePreset::Linear),
        ("Hold", EasePreset::Constant),
        ("Ease In", EasePreset::EaseIn),
        ("Ease Out", EasePreset::EaseOut),
        ("Ease IO", EasePreset::EaseInOut),
    ] {
        ui.same_line();
        if ui.button(lbl)
            && let Some((cid, ki)) = state.selected_key
        {
            state.pending.push(GraphEditorAction::SetPreset { curve: cid, key_index: ki, preset });
        }
    }

    if curves.is_empty() {
        ui.separator();
        ui.text_colored(c_dim.to_array(), "No keyframes yet — add a keyframe to edit its curve.");
        return;
    }

    // Channel selector strip (multi-curve toggle).
    ui.separator();
    for (idx, (cid, curve)) in curves.iter().enumerate() {
        let on = state.active_curves.contains(cid) || state.active_curves.is_empty();
        if idx > 0 {
            ui.same_line();
        }
        let tag = if on { format!("[*] {}", curve.name) } else { format!("[ ] {}", curve.name) };
        if ui.button(tag) {
            if let Some(pos) = state.active_curves.iter().position(|x| x == cid) {
                state.active_curves.remove(pos);
            } else {
                state.active_curves.push(*cid);
            }
        }
    }

    let avail = ui.content_region_avail();
    let plot_w = avail[0].max(64.0);
    let plot_h = avail[1].max(64.0);
    let origin = ui.cursor_screen_pos();
    let t_span = (state.time_max - state.time_min).max(1e-3);
    let v_span = (state.val_max - state.val_min).max(1e-3);
    let to_screen = |t: f64, v: f64| -> [f32; 2] {
        let x = origin[0] + ((t - state.time_min) / t_span) as f32 * plot_w;
        let y = origin[1] + plot_h - ((v - state.val_min) / v_span) as f32 * plot_h;
        [x, y]
    };

    let curve_palette = [
        c_accent,
        Color::from_array(theme.colors.text.to_rgba_f32()),
        Color::from_array(theme.colors.track_stage.to_rgba_f32()),
        Color::from_array(theme.colors.warning.to_rgba_f32()),
    ];

    ui.with_window_draw_list(|dl| {
        dl.add_rect(origin, [origin[0] + plot_w, origin[1] + plot_h], c_bg).filled(true).build();
        for g in 0..=4 {
            let f = g as f32 / 4.0;
            let gx = origin[0] + f * plot_w;
            let gy = origin[1] + f * plot_h;
            dl.add_line([gx, origin[1]], [gx, origin[1] + plot_h], c_grid).thickness(1.0).build();
            dl.add_line([origin[0], gy], [origin[0] + plot_w, gy], c_grid).thickness(1.0).build();
        }
        let use_all = state.active_curves.is_empty();
        for (ci, (cid, curve)) in curves.iter().enumerate() {
            if !use_all && !state.active_curves.contains(cid) {
                continue;
            }
            let col = curve_palette[ci % curve_palette.len()];
            if state.dope_sheet {
                let row_y = origin[1] + 20.0 + (ci as f32) * 22.0;
                dl.add_text([origin[0] + 6.0, row_y - 7.0], c_text, &curve.name);
                for k in &curve.keys {
                    let sx = to_screen(k.t, 0.0)[0];
                    let r = 5.0;
                    let segs =
                        std::num::NonZeroUsize::new(4).unwrap_or(std::num::NonZeroUsize::MIN);
                    dl.add_circle([sx, row_y], r, col).num_segments(segs).filled(true).build();
                }
            } else {
                const SAMPLES: usize = 96;
                let mut prev = None;
                for s in 0..=SAMPLES {
                    let t = state.time_min + t_span * (s as f64 / SAMPLES as f64);
                    let pt = to_screen(t, curve.eval(t));
                    if let Some(p0) = prev {
                        dl.add_line(p0, pt, col).thickness(1.75).build();
                    }
                    prev = Some(pt);
                }
                for (ki, k) in curve.keys.iter().enumerate() {
                    let kp = to_screen(k.t, k.v);
                    if k.interp == Interp::Bezier {
                        let hp_in = to_screen(k.t + k.in_handle.dt, k.v + k.in_handle.dv);
                        let hp_out = to_screen(k.t + k.out_handle.dt, k.v + k.out_handle.dv);
                        dl.add_line(kp, hp_in, c_dim).thickness(1.0).build();
                        dl.add_line(kp, hp_out, c_dim).thickness(1.0).build();
                        dl.add_circle(hp_in, 3.0, c_dim).filled(true).build();
                        dl.add_circle(hp_out, 3.0, c_dim).filled(true).build();
                    }
                    let sel = state.selected_key == Some((*cid, ki));
                    let rad = if sel { 5.0 } else { 3.5 };
                    dl.add_circle(kp, rad, if sel { c_text } else { col }).filled(true).build();
                }
            }
        }
    });
    ui.dummy([plot_w, plot_h]);
}
