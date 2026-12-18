//! Edit page Inspector (EMAD 4.5, 4.7, M3-13): Transform, Cropping, Composite, Retime, Audio and
//! Effects sections of the selected clip. Every numeric field drags (Ctrl for a tenth of the
//! speed; double-click the field to type), double-click on its label resets it to the default,
//! and the diamond before it adds or removes a keyframe at the playhead (filled = key here,
//! outlined = animated, no key here). The panel only reports [`InspectorAction`]s; the shell
//! applies them as undoable clip edits.

use dear_imgui_rs::{MouseButton, TreeNodeFlags, Ui};
use umbra_core::ids::ClipId;
use umbra_core::params::{self, Section};
use umbra_core::retime;
use umbra_core::timeline::{Clip, CompositeMode, RetimeInterpolation};

use crate::theme::Theme;

#[derive(Debug, Clone, PartialEq)]
pub enum InspectorAction {
    /// Set a numeric parameter (a key at the playhead when it is animated).
    Set {
        clip: ClipId,
        id: String,
        value: f64,
    },
    /// Back to the parameter's default (removes its keyframes).
    Reset {
        clip: ClipId,
        id: String,
    },
    ToggleKey {
        clip: ClipId,
        id: String,
    },
    Flip {
        clip: ClipId,
        vertical: bool,
        on: bool,
    },
    Composite {
        clip: ClipId,
        mode: CompositeMode,
    },
    Retime {
        clip: ClipId,
        interp: RetimeInterpolation,
    },
    EffectEnabled {
        clip: ClipId,
        index: usize,
        on: bool,
    },
    /// Retime controls (M3-15): a speed point at the playhead, a segment speed in percent, a
    /// ramp at a point, back to 100 %.
    SpeedPoint {
        clip: ClipId,
    },
    SegmentSpeed {
        clip: ClipId,
        index: usize,
        percent: f64,
    },
    Ramp {
        clip: ClipId,
        index: usize,
        on: bool,
    },
    ResetSpeed {
        clip: ClipId,
    },
}

impl InspectorAction {
    #[must_use]
    pub const fn clip(&self) -> ClipId {
        match self {
            Self::Set { clip, .. }
            | Self::Reset { clip, .. }
            | Self::ToggleKey { clip, .. }
            | Self::Flip { clip, .. }
            | Self::Composite { clip, .. }
            | Self::Retime { clip, .. }
            | Self::EffectEnabled { clip, .. }
            | Self::SpeedPoint { clip }
            | Self::SegmentSpeed { clip, .. }
            | Self::Ramp { clip, .. }
            | Self::ResetSpeed { clip } => *clip,
        }
    }
}

/// Apply `action` to a clip at clip frame `t` (the shell wraps it in a `ClipEdit`).
pub fn apply(c: &mut Clip, action: &InspectorAction, t: f64) -> umbra_core::CoreResult<()> {
    match action {
        InspectorAction::Set { id, value, .. } => params::edit(c, id, *value, t),
        InspectorAction::Reset { id, .. } => {
            let d = params::spec(id).map(|s| s.default).ok_or_else(|| {
                umbra_core::CoreError::EditRejected(format!("{id} has no default"))
            })?;
            c.keyframes.retain(|k| k.name != *id);
            params::edit(c, id, d, t)
        }
        InspectorAction::ToggleKey { id, .. } => params::toggle_key(c, id, t),
        InspectorAction::Flip { vertical, on, .. } => {
            if *vertical {
                c.transform.flip_v = *on;
            } else {
                c.transform.flip_h = *on;
            }
            Ok(())
        }
        InspectorAction::Composite { mode, .. } => {
            c.composite = *mode;
            Ok(())
        }
        InspectorAction::Retime { interp, .. } => {
            c.retime = *interp;
            Ok(())
        }
        InspectorAction::SpeedPoint { .. } => retime::add_speed_point(c, t.round() as i64),
        InspectorAction::SegmentSpeed { index, percent, .. } => {
            retime::set_segment_speed(c, *index, percent / 100.0)
        }
        InspectorAction::Ramp { index, on, .. } => retime::set_ramp(c, *index, *on),
        InspectorAction::ResetSpeed { .. } => retime::reset(c),
        InspectorAction::EffectEnabled { index, on, .. } => {
            let e = c
                .effects
                .get_mut(*index)
                .ok_or_else(|| umbra_core::CoreError::NotFound(format!("effect {index}")))?;
            e.enabled = *on;
            Ok(())
        }
    }
}

/// Undo label of an action.
#[must_use]
pub fn label(action: &InspectorAction) -> String {
    let name = |id: &str| params::spec(id).map_or_else(|| id.to_owned(), |s| s.label.to_owned());
    match action {
        InspectorAction::Set { id, .. } => format!("Change {}", name(id)),
        InspectorAction::Reset { id, .. } => format!("Reset {}", name(id)),
        InspectorAction::ToggleKey { id, .. } => format!("Keyframe {}", name(id)),
        InspectorAction::Flip { vertical: false, .. } => "Flip Horizontal".to_owned(),
        InspectorAction::Flip { vertical: true, .. } => "Flip Vertical".to_owned(),
        InspectorAction::Composite { .. } => "Composite Mode".to_owned(),
        InspectorAction::Retime { .. } => "Retime Process".to_owned(),
        InspectorAction::EffectEnabled { .. } => "Effect Enable".to_owned(),
        InspectorAction::SpeedPoint { .. } => "Add Speed Point".to_owned(),
        InspectorAction::SegmentSpeed { .. } => "Change Segment Speed".to_owned(),
        InspectorAction::Ramp { .. } => "Speed Ramp".to_owned(),
        InspectorAction::ResetSpeed { .. } => "Reset Speed".to_owned(),
    }
}

fn field(ui: &Ui, theme: &Theme, c: &Clip, t: f64, id: &str, out: &mut Vec<InspectorAction>) {
    // Effect parameters (`fx.<index>.<name>`) have no spec: no range, no default, labelled by name.
    let spec = params::spec(id);
    let label = spec.map_or_else(|| id.rsplit('.').next().unwrap_or(id), |s| s.label);
    let clip = c.id;
    let _id = ui.push_id(id);
    let keyframeable = spec.is_none_or(|s| s.keyframeable);
    if keyframeable {
        let glyph = if params::has_key(c, id, t) {
            "<>"
        } else if params::is_animated(c, id) {
            "< >"
        } else {
            " . "
        };
        if ui.small_button(glyph) {
            out.push(InspectorAction::ToggleKey { clip, id: id.to_owned() });
        }
        if ui.is_item_hovered() {
            ui.tooltip_text("Keyframe at the playhead");
        }
        ui.same_line();
    }
    ui.text_colored(theme.colors.text_dim.to_rgba_f32(), label);
    if spec.is_some() && ui.is_item_hovered() && ui.is_mouse_double_clicked(MouseButton::Left) {
        out.push(InspectorAction::Reset { clip, id: id.to_owned() });
    }
    ui.same_line_with_pos(ui.window_size()[0] * 0.45);
    let Some(mut v) = params::value_at(c, id, t) else { return };
    let step = spec.map_or(0.01, |s| s.step);
    let fine = if ui.io().key_ctrl() { 0.1 } else { 1.0 };
    let mut f = v as f32;
    let mut drag = ui.drag_float_config("##v").speed((step * fine) as f32);
    if let Some(s) = spec {
        drag = drag.range(s.min as f32, s.max as f32);
    }
    if drag.build(&mut f) {
        v = f64::from(f);
        out.push(InspectorAction::Set { clip, id: id.to_owned(), value: v });
    }
}

/// Draw the Inspector for `clip` at timeline frame `playhead`; user changes go to `out`.
pub fn draw(
    ui: &Ui,
    theme: &Theme,
    clip: &Clip,
    playhead: i64,
    retime_controls: bool,
    out: &mut Vec<InspectorAction>,
) {
    let t = (playhead - clip.range.start) as f64;
    ui.text(&clip.name);
    ui.separator();
    let sections = [
        (Section::Transform, "Transform"),
        (Section::Cropping, "Cropping"),
        (Section::Composite, "Composite"),
        (Section::Retime, "Retime"),
        (Section::Audio, "Audio"),
    ];
    for (section, title) in sections {
        if !ui.collapsing_header(title, TreeNodeFlags::DEFAULT_OPEN) {
            continue;
        }
        for s in params::CLIP_PARAMS.iter().filter(|s| s.section == section) {
            field(ui, theme, clip, t, s.id, out);
        }
        match section {
            Section::Transform => {
                let (mut h, mut v) = (clip.transform.flip_h, clip.transform.flip_v);
                if ui.checkbox("Flip Horizontal", &mut h) {
                    out.push(InspectorAction::Flip { clip: clip.id, vertical: false, on: h });
                }
                ui.same_line();
                if ui.checkbox("Flip Vertical", &mut v) {
                    out.push(InspectorAction::Flip { clip: clip.id, vertical: true, on: v });
                }
            }
            Section::Composite => {
                let names: Vec<String> =
                    CompositeMode::ALL.iter().map(|m| format!("{m:?}")).collect();
                let mut i =
                    CompositeMode::ALL.iter().position(|m| *m == clip.composite).unwrap_or(0);
                if ui.combo_simple_string("Composite Mode", &mut i, &names) {
                    out.push(InspectorAction::Composite {
                        clip: clip.id,
                        mode: CompositeMode::ALL[i],
                    });
                }
            }
            Section::Retime => {
                let modes = [
                    RetimeInterpolation::Nearest,
                    RetimeInterpolation::FrameBlend,
                    RetimeInterpolation::OpticalFlow,
                ];
                let names = ["Nearest", "Frame Blend", "Optical Flow"];
                let mut i = modes.iter().position(|m| *m == clip.retime).unwrap_or(0);
                if ui.combo_simple_string("Retime Process", &mut i, &names) {
                    out.push(InspectorAction::Retime { clip: clip.id, interp: modes[i] });
                }
                if retime_controls || matches!(clip.speed, umbra_core::timeline::Speed::Remap(_)) {
                    retime_controls_ui(ui, theme, clip, out);
                }
            }
            _ => {}
        }
    }
    if ui.collapsing_header("Effects", TreeNodeFlags::DEFAULT_OPEN) {
        if clip.effects.is_empty() {
            ui.text_disabled("No effects on this clip");
        }
        for (k, e) in clip.effects.iter().enumerate() {
            let _id = ui.push_id(k as i32);
            let mut on = e.enabled;
            if ui.checkbox(&e.effect, &mut on) {
                out.push(InspectorAction::EffectEnabled { clip: clip.id, index: k, on });
            }
            for (name, v) in &e.params {
                if matches!(v, umbra_core::timeline::ParamValue::Float(_)) {
                    field(ui, theme, clip, t, &format!("fx.{k}.{name}"), out);
                }
            }
        }
    }
}

/// Speed points of the clip (Retime controls, Ctrl+R): one speed field per segment, a ramp toggle
/// per inner point. PAR-EDT-6: Resolve edits these on the timeline clip.
fn retime_controls_ui(ui: &Ui, theme: &Theme, clip: &Clip, out: &mut Vec<InspectorAction>) {
    let id = clip.id;
    let _id = ui.push_id("retime_controls");
    ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Speed points");
    let remap = retime::segments(clip);
    let keys = clip.keyframes.iter().find(|k| k.name == retime::REMAP);
    for (i, (a, b, speed)) in remap.iter().enumerate() {
        let _seg = ui.push_id(i as i32);
        ui.text(format!("{a:.0} - {b:.0}"));
        ui.same_line_with_pos(ui.window_size()[0] * 0.45);
        let mut pct = (speed * 100.0) as f32;
        if ui.drag_float_config("##speed").speed(1.0).build(&mut pct) {
            out.push(InspectorAction::SegmentSpeed { clip: id, index: i, percent: f64::from(pct) });
        }
        if i > 0
            && let Some(k) = keys
        {
            let mut on = k.keys[i].interp == umbra_core::keyframe::Interp::Bezier;
            ui.same_line();
            if ui.checkbox("Ramp", &mut on) {
                out.push(InspectorAction::Ramp { clip: id, index: i, on });
            }
        }
    }
    if ui.button("Add Speed Point") {
        out.push(InspectorAction::SpeedPoint { clip: id });
    }
    ui.same_line();
    if ui.button("Reset to 100%") {
        out.push(InspectorAction::ResetSpeed { clip: id });
    }
}
