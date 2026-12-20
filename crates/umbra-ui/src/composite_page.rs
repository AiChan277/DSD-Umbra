//! Composite page shell, dual viewers, node editor, and Inspector
//! (`SPEC_COMPOSITE_PAGE.md`, `ADR-0009`; M6-10).
//!
//! Zero literal hex colour strings (`HR-07`): every colour comes from [`Theme`].

use dear_imgui_rs::{Color, Ui};
use umbra_core::composite::{COMP_TOOL_NAMES, CompCategory, CompGraph, CompNodeKind};
use umbra_core::ids::CompNodeId;

use crate::theme::Theme;

/// Inspector tab selector matching Resolve's Fusion Inspector (`Tools` / `Modifiers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompInspectorTab {
    #[default]
    Tools,
    Modifiers,
}

/// Persistent UI state of the Composite page (`M6-10`).
#[derive(Debug, Clone)]
pub struct CompositeState {
    pub graph: CompGraph,
    pub selected: Option<CompNodeId>,
    pub find_query: String,
    pub inspector_tab: CompInspectorTab,
    pub add_menu_open: bool,
}

impl Default for CompositeState {
    fn default() -> Self {
        let graph = CompGraph::default_clip_comp();
        let selected = graph.nodes.first().map(|n| n.id);
        Self {
            graph,
            selected,
            find_query: String::new(),
            inspector_tab: CompInspectorTab::Tools,
            add_menu_open: false,
        }
    }
}

/// Draw the Composite node editor panel (`Panel::CompNodeEditor`).
pub fn draw_comp_node_editor(ui: &Ui, theme: &Theme, state: &mut CompositeState) {
    let c_accent = Color::from_array(theme.colors.accent.to_rgba_f32());
    let c_well = Color::from_array(theme.colors.well.to_rgba_f32());
    let c_tile = Color::from_array(theme.colors.tile.to_rgba_f32());
    let c_line = Color::from_array(theme.colors.line.to_rgba_f32());
    let c_text = Color::from_array(theme.colors.text.to_rgba_f32());
    let c_dim = Color::from_array(theme.colors.text_dim.to_rgba_f32());
    let c_warn = Color::from_array(theme.colors.warning.to_rgba_f32());

    if ui.button("Add Tool") {
        state.add_menu_open = !state.add_menu_open;
    }
    ui.same_line();
    if ui.button("Arrange") {
        state.graph.auto_arrange();
    }
    ui.same_line();
    if ui.button("Group Selected")
        && let Some(sel) = state.selected
        && let Some(n) = state.graph.node_mut(sel)
    {
        n.group = Some("Group 1".into());
    }
    ui.same_line();
    ui.set_next_item_width(140.0);
    let _ = ui.input_text("Find", &mut state.find_query).build();

    if state.add_menu_open {
        ui.separator();
        for cat in CompCategory::ALL {
            if cat == CompCategory::Io {
                continue;
            }
            ui.text_colored(c_dim.to_array(), cat.label());
            let mut first = true;
            for &name in COMP_TOOL_NAMES {
                let Some(kind) = CompNodeKind::by_name(name) else { continue };
                if kind.category() != cat {
                    continue;
                }
                if !first {
                    ui.same_line();
                }
                first = false;
                if ui.button(name) {
                    let count = state.graph.nodes.len() as f32;
                    let id = state.graph.add_node(kind, name, [140.0 + count * 40.0, 120.0]);
                    state.selected = Some(id);
                    state.add_menu_open = false;
                }
            }
        }
    }

    let matches = if state.find_query.is_empty() {
        Vec::new()
    } else {
        state.graph.find_by_name(&state.find_query)
    };

    let avail = ui.content_region_avail();
    let w = avail[0].max(120.0);
    let h = avail[1].max(96.0);
    let origin = ui.cursor_screen_pos();
    let nw = 128.0_f32;
    let nh = 44.0_f32;

    ui.with_window_draw_list(|dl| {
        dl.add_rect(origin, [origin[0] + w, origin[1] + h], c_well).filled(true).build();
        // Curved Bezier pipes between nodes.
        for edge in &state.graph.edges {
            let (Some(a), Some(b)) = (state.graph.node(edge.from), state.graph.node(edge.to))
            else {
                continue;
            };
            let p0 = [origin[0] + a.pos[0] + nw, origin[1] + a.pos[1] + nh * 0.5];
            let p3 = [
                origin[0] + b.pos[0],
                origin[1] + b.pos[1] + nh * (0.35 + f32::from(edge.to_port) * 0.2),
            ];
            let dx = ((p3[0] - p0[0]).abs() * 0.5).max(32.0);
            let col = if edge.to_port == 2 { c_warn } else { c_accent };
            dl.add_bezier_curve(p0, [p0[0] + dx, p0[1]], [p3[0] - dx, p3[1]], p3, col)
                .thickness(1.75)
                .build();
        }
        // Node boxes with thumbnail slot and selection border.
        for n in &state.graph.nodes {
            let min = [origin[0] + n.pos[0], origin[1] + n.pos[1]];
            let max = [min[0] + nw, min[1] + nh];
            let is_sel = state.selected == Some(n.id) || matches.contains(&n.id);
            dl.add_rect(min, max, c_tile).filled(true).rounding(4.0).build();
            dl.add_rect(min, max, if is_sel { c_accent } else { c_line })
                .thickness(if is_sel { 2.0 } else { 1.0 })
                .rounding(4.0)
                .build();
            // Mini thumbnail bar inside node.
            dl.add_rect([min[0] + 5.0, min[1] + 5.0], [min[0] + 25.0, max[1] - 5.0], c_well)
                .filled(true)
                .build();
            let title = if let Some(ref grp) = n.group {
                format!("[{grp}] {}", n.name)
            } else {
                n.name.clone()
            };
            dl.add_text([min[0] + 30.0, min[1] + 13.0], c_text, title);
            if n.kind.is_3d_unsupported() {
                dl.add_text([min[0] + 30.0, min[1] + 26.0], c_warn, "M7-05");
            }
        }
    });
    ui.dummy([w, h]);
}

/// Draw the Composite Inspector panel (`Tools` and `Modifiers` tabs).
pub fn draw_comp_inspector(ui: &Ui, theme: &Theme, state: &mut CompositeState) {
    let c_dim = Color::from_array(theme.colors.text_dim.to_rgba_f32());
    let c_warn = Color::from_array(theme.colors.warning.to_rgba_f32());

    if ui.button("Tools") {
        state.inspector_tab = CompInspectorTab::Tools;
    }
    ui.same_line();
    if ui.button("Modifiers") {
        state.inspector_tab = CompInspectorTab::Modifiers;
    }
    ui.separator();

    let Some(id) = state.selected else {
        ui.text_colored(c_dim.to_array(), "Select a node to inspect its parameters.");
        return;
    };
    let Some(node) = state.graph.node_mut(id) else {
        return;
    };

    match state.inspector_tab {
        CompInspectorTab::Tools => {
            ui.text(format!("{} ({})", node.name, node.kind.tool_name()));
            ui.checkbox("Bypassed", &mut node.bypassed);
            if node.kind.is_3d_unsupported() {
                ui.text_colored(c_warn.to_array(), "3D Composite nodes arrive with M7-05.");
            }
            match &mut node.kind {
                CompNodeKind::LayerMerge { opacity, .. } => {
                    ui.slider("Blend", opacity, 0.0, 1.0);
                }
                CompNodeKind::SoftBlur { sigma_px } => {
                    ui.slider("Blur Sigma (px)", sigma_px, 0.0, 32.0);
                }
                CompNodeKind::Glow { threshold, intensity } => {
                    ui.slider("Threshold", threshold, 0.0, 4.0);
                    ui.slider("Intensity", intensity, 0.0, 2.0);
                }
                CompNodeKind::PlanarXf { translate, scale, rotate_deg } => {
                    ui.slider("Translate X", &mut translate[0], -2000.0, 2000.0);
                    ui.slider("Translate Y", &mut translate[1], -2000.0, 2000.0);
                    ui.slider("Scale X", &mut scale[0], 0.05, 8.0);
                    ui.slider("Scale Y", &mut scale[1], 0.05, 8.0);
                    ui.slider("Rotate (deg)", rotate_deg, -180.0, 180.0);
                }
                CompNodeKind::ToneAdjust { saturation, .. } => {
                    ui.slider("Saturation", saturation, 0.0, 2.0);
                }
                _ => {
                    ui.text_colored(c_dim.to_array(), "Parameters use default values.");
                }
            }
        }
        CompInspectorTab::Modifiers => {
            ui.text_colored(
                c_dim.to_array(),
                "Right-click a parameter to attach a curve or Rhai modifier (Graph Editor).",
            );
        }
    }
}
