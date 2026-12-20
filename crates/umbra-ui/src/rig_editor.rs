//! 2D Rig Editor UI panel (`SPEC_STAGE_PAGE.md` §10.4, §13; M7-04).
//!
//! Zero literal hex colour strings (`HR-07`): every colour comes from [`Theme`].

use dear_imgui_rs::{Color, Ui};
use umbra_core::scene::{Anim, Bone2d, Rig2d};

use crate::theme::Theme;

/// Editing mode of the 2D Rig Editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RigMode {
    #[default]
    Bones,
    Bind,
    WeightPaint,
    Pose,
}

/// Persistent UI state for the Stage 2D Rig Editor (`M7-04`).
#[derive(Debug, Clone)]
pub struct RigEditorState {
    pub rig: Rig2d,
    pub mode: RigMode,
    pub selected_bone: Option<usize>,
    pub bound: bool,
    pub brush_radius_px: f32,
    pub brush_strength: f32,
}

impl Default for RigEditorState {
    fn default() -> Self {
        Self {
            rig: Rig2d::default(),
            mode: RigMode::Bones,
            selected_bone: None,
            bound: false,
            brush_radius_px: 24.0,
            brush_strength: 0.5,
        }
    }
}

impl RigEditorState {
    /// Add a bone to the active rig (`M7-04`).
    pub fn add_bone(
        &mut self,
        name: impl Into<String>,
        parent: Option<u16>,
        rest_pos: [f32; 2],
        length: f32,
    ) -> usize {
        let idx = self.rig.bones.len();
        self.rig.bones.push(Bone2d {
            name: name.into(),
            parent,
            rest_pos,
            rest_angle_deg: 0.0,
            length: length.max(1.0),
            angle: Anim::fixed(0.0),
            stretch: Anim::fixed(1.0),
        });
        self.selected_bone = Some(idx);
        idx
    }

    /// Bind mesh vertices with simple nearest-bone normalized weights (`umbra-core` layer).
    pub fn bind_nearest(&mut self) {
        if self.rig.bones.is_empty() {
            return;
        }
        if self.rig.vertices.is_empty() {
            // Seed a clean quad around the bone chain so binding is immediately testable.
            let mut max_x = 40.0_f32;
            for b in &self.rig.bones {
                max_x = max_x.max(b.rest_pos[0] + b.length);
            }
            self.rig.vertices = vec![
                [0.0, -5.0],
                [max_x * 0.5, -5.0],
                [max_x, -5.0],
                [max_x, 5.0],
                [max_x * 0.5, 5.0],
                [0.0, 5.0],
            ];
            self.rig.triangles = vec![[0, 1, 5], [1, 4, 5], [1, 2, 4], [2, 3, 4]];
            self.rig.uvs = vec![[0.0; 2]; 6];
        }
        self.rig.weights = self
            .rig
            .vertices
            .iter()
            .map(|&v| {
                let mut scores: Vec<(u16, f32)> = self
                    .rig
                    .bones
                    .iter()
                    .enumerate()
                    .map(|(bi, b)| {
                        let d = (v[0] - (b.rest_pos[0] + 0.5 * b.length))
                            .hypot(v[1] - b.rest_pos[1])
                            + 1.0;
                        (bi as u16, 1.0 / (d * d))
                    })
                    .collect();
                scores.sort_by(|a, b| b.1.total_cmp(&a.1));
                let mut out = [(0u16, 0.0_f32); 4];
                let sum: f32 = scores.iter().take(4).map(|&(_, w)| w).sum();
                for (k, &(bi, w)) in scores.iter().take(4).enumerate() {
                    out[k] = (bi, w / sum.max(1e-6));
                }
                out
            })
            .collect();
        self.bound = true;
    }

    /// Set a bone's posed angle in degrees.
    pub fn pose_bone(&mut self, bone_idx: usize, angle_deg: f32) -> Result<(), String> {
        let b = self.rig.bones.get_mut(bone_idx).ok_or_else(|| format!("no bone {bone_idx}"))?;
        b.angle.value = angle_deg;
        Ok(())
    }

    /// Serialize the current rig to pretty RON.
    pub fn to_ron_pretty(&self) -> Result<String, String> {
        self.rig.to_ron_pretty()
    }
}

/// Draw the 2D Rig Editor toolbar and bone viewport (`HR-07`: `Theme` tokens only).
pub fn draw_rig_editor(ui: &Ui, theme: &Theme, state: &mut RigEditorState) {
    let c_accent = Color::from_array(theme.colors.accent.to_rgba_f32());
    let c_well = Color::from_array(theme.colors.well.to_rgba_f32());
    let c_line = Color::from_array(theme.colors.line.to_rgba_f32());
    let c_text = Color::from_array(theme.colors.text.to_rgba_f32());

    for (lbl, mode) in [
        ("Bones", RigMode::Bones),
        ("Bind", RigMode::Bind),
        ("Paint", RigMode::WeightPaint),
        ("Pose", RigMode::Pose),
    ] {
        if ui.button(lbl) {
            state.mode = mode;
        }
        ui.same_line();
    }
    if ui.button("+ Bone") {
        let parent = state.selected_bone.map(|i| i as u16);
        let x = state.rig.bones.len() as f32 * 40.0;
        state.add_bone(format!("bone_{}", state.rig.bones.len()), parent, [x, 0.0], 40.0);
    }
    ui.same_line();
    if ui.button("Bind Mesh") {
        state.bind_nearest();
    }

    if state.mode == RigMode::WeightPaint {
        ui.slider("Brush Radius", &mut state.brush_radius_px, 4.0, 128.0);
        ui.slider("Brush Strength", &mut state.brush_strength, 0.05, 1.0);
    }
    if state.mode == RigMode::Pose
        && let Some(idx) = state.selected_bone
        && let Some(b) = state.rig.bones.get_mut(idx)
    {
        ui.slider("Angle (deg)", &mut b.angle.value, -180.0, 180.0);
    }

    let avail = ui.content_region_avail();
    let w = avail[0].max(120.0);
    let h = avail[1].max(80.0);
    let origin = ui.cursor_screen_pos();
    let cx = origin[0] + w * 0.35;
    let cy = origin[1] + h * 0.5;
    ui.with_window_draw_list(|dl| {
        dl.add_rect(origin, [origin[0] + w, origin[1] + h], c_well).filled(true).build();
        for (i, b) in state.rig.bones.iter().enumerate() {
            let p0 = [cx + b.rest_pos[0], cy + b.rest_pos[1]];
            let th = (b.rest_angle_deg + b.angle.value).to_radians();
            let p1 = [p0[0] + th.cos() * b.length, p0[1] + th.sin() * b.length];
            let sel = state.selected_bone == Some(i);
            dl.add_line(p0, p1, if sel { c_accent } else { c_line }).thickness(3.0).build();
            dl.add_circle(p0, 4.0, c_text).filled(true).build();
            dl.add_text([p0[0] + 6.0, p0[1] - 14.0], c_text, &b.name);
        }
    });
    ui.dummy([w, h]);
}
