//! Color page Node Editor canvas and Clip Strip (`SPEC_COLOR_PAGE.md` §5, §13; `UI_TOKENS.md` §8).
//!
//! Zero literal hex colours or hardcoded pixel sizes outside `Theme` and `ScaledMetrics` (HR-07).

use crate::theme::{Hex, ScaledMetrics, Theme};
use dear_imgui_rs::{Color, MouseButton, Ui};
use umbra_core::color_graph::{ColorNodeKind, GradeOwner, NodeGraph, Port};
use umbra_core::ids::{ClipId, ColorNodeId};
use umbra_core::project::Project;

#[inline]
fn col(h: Hex) -> Color {
    Color::from_array(h.to_rgba_f32())
}

/// Active grade level edited in the Node Editor (`SPEC_COLOR_PAGE.md` §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradeLevel {
    PreClipGroup,
    #[default]
    Clip,
    PostClipGroup,
    Timeline,
}

impl GradeLevel {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::PreClipGroup => "Pre-Clip",
            Self::Clip => "Clip",
            Self::PostClipGroup => "Post-Clip",
            Self::Timeline => "Timeline",
        }
    }
}

/// Action queued by the Node Editor / Clip Strip this frame and executed by `UiShellState`.
#[derive(Debug, Clone, PartialEq)]
pub enum NodeEditorAction {
    Command(&'static str),
    SelectClip(ClipId),
    SelectNode(Option<ColorNodeId>),
    SetLevel(GradeLevel),
    MoveNode {
        id: ColorNodeId,
        pos: [f32; 2],
    },
    Connect {
        from: (ColorNodeId, Port),
        to: (ColorNodeId, Port),
    },
    DeleteNode(ColorNodeId),
    SetLabel {
        id: ColorNodeId,
        label: String,
    },
    CleanupLayout,
    ResetAll,
    /// Edit the selected Corrector's state from the Color palettes dock (M4-06).
    UpdateCorrector {
        id: ColorNodeId,
        corrector: Box<umbra_core::color_graph::Corrector>,
    },
    AutoBalance,
    AddNodeKind(&'static str),
    ApplyStill {
        index: usize,
        append: bool,
    },
    WipeStill(usize),
}

/// Display-only Highlight mode on the Color viewer (`SPEC_COLOR 12.3`, M4-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HighlightViewMode {
    #[default]
    Off,
    GreyColor,
    BlackWhite,
    Matte,
}

/// Wipe mode on the Color viewer (`SPEC_COLOR 12.2`, M4-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WipeViewMode {
    #[default]
    Horizontal,
    Vertical,
    Mix,
    Box,
    Alpha,
    Difference,
    VenetianBlinds,
}

impl WipeViewMode {
    pub const ALL: [Self; 7] = [
        Self::Horizontal,
        Self::Vertical,
        Self::Mix,
        Self::Box,
        Self::Alpha,
        Self::Difference,
        Self::VenetianBlinds,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "H",
            Self::Vertical => "V",
            Self::Mix => "Mix",
            Self::Box => "Box",
            Self::Alpha => "Alpha",
            Self::Difference => "Diff",
            Self::VenetianBlinds => "Blinds",
        }
    }
}

/// Split-screen comparison mode (`SPEC_COLOR 12.2`, M4-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitScreenViewMode {
    #[default]
    Off,
    SelectedClips,
    Versions,
    BeforeAfter,
    SelectedNodes,
    HighlightFourUp,
}

impl SplitScreenViewMode {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::SelectedClips,
        Self::Versions,
        Self::BeforeAfter,
        Self::SelectedNodes,
        Self::HighlightFourUp,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Split Off",
            Self::SelectedClips => "Clips",
            Self::Versions => "Versions",
            Self::BeforeAfter => "B/A",
            Self::SelectedNodes => "Nodes",
            Self::HighlightFourUp => "HL 4-up",
        }
    }
}

/// Display-only Color viewer tools state (`SPEC_COLOR 12`, M4-11).
#[derive(Debug, Clone, PartialEq)]
pub struct ColorViewerToolsState {
    pub highlight: HighlightViewMode,
    pub wipe_enabled: bool,
    pub wipe_mode: WipeViewMode,
    pub wipe_pos: f32,
    pub wipe_invert: bool,
    pub split_screen: SplitScreenViewMode,
    pub enhanced_viewer: bool,
    pub unmix: bool,
}

impl Default for ColorViewerToolsState {
    fn default() -> Self {
        Self {
            highlight: HighlightViewMode::Off,
            wipe_enabled: false,
            wipe_mode: WipeViewMode::Horizontal,
            wipe_pos: 0.5,
            wipe_invert: false,
            split_screen: SplitScreenViewMode::Off,
            enhanced_viewer: false,
            unmix: false,
        }
    }
}

/// Draw the Color page LUT Browser panel (folder scan, filter, apply to node; M5-08).
/// Pure `std::fs` scan keeps `umbra-ui` independent of `umbra-color` (HR-03). Zero hex literals (HR-07).
pub fn draw_lut_browser_panel(
    ui: &Ui,
    theme: &Theme,
    state: &mut ColorEditorState,
    project: Option<&Project>,
) {
    ui.input_text("Folder", &mut state.lut_dir).build();
    ui.input_text("Filter", &mut state.lut_search).build();
    ui.separator();
    let dir = std::path::Path::new(state.lut_dir.trim());
    if !dir.is_dir() {
        let _c = ui
            .push_style_color(dear_imgui_rs::StyleColor::Text, theme.colors.text_dim.to_rgba_f32());
        ui.text("Enter a LUT folder to browse .cube / .3dl / .cdl files");
        return;
    }
    let q = state.lut_search.trim().to_ascii_lowercase();
    let mut files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file()
                && let Some(ext) = p.extension().and_then(|s| s.to_str())
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "cube" | "3dl" | "csp" | "clf" | "ctf" | "spi1d" | "spi3d" | "cdl"
                )
            {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
                if q.is_empty() || name.to_ascii_lowercase().contains(&q) {
                    files.push((name, p.to_string_lossy().into_owned()));
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        ui.text("No matching LUTs");
        return;
    }
    for (idx, (name, full)) in files.iter().enumerate() {
        if ui.small_button(format!("{name}##lut_{idx}"))
            && let Some(p) = project
            && let Some(owner) = state.active_owner(p)
            && let Some(g) = umbra_core::color_edit::grade_graph(p, &owner)
            && let Some(node) = state.selected_node.and_then(|id| g.node(id)).or_else(|| {
                g.nodes.iter().find(|n| {
                    matches!(n.kind, ColorNodeKind::Corrector(_) | ColorNodeKind::Outside { .. })
                })
            })
        {
            let mut corr = match &node.kind {
                ColorNodeKind::Corrector(c) => (**c).clone(),
                ColorNodeKind::Outside { corrector, .. } => (**corrector).clone(),
                _ => continue,
            };
            corr.lut = Some(full.clone());
            state
                .pending
                .push(NodeEditorAction::UpdateCorrector { id: node.id, corrector: Box::new(corr) });
        }
    }
}

/// Draw the Color page Gallery panel (Albums, Stills, PowerGrades, Memories, Wipe; M5-07).
/// Zero literal hex colours outside `Theme` (HR-07).
pub fn draw_gallery_panel(
    ui: &Ui,
    theme: &Theme,
    state: &mut ColorEditorState,
    _project: Option<&Project>,
) {
    if ui.small_button("Grab Still") {
        state.pending.push(NodeEditorAction::Command("color.grab_still"));
    }
    ui.same_line();
    if let Some(sel) = state.selected_still
        && sel < state.gallery.stills.len()
    {
        if ui.small_button("Apply") {
            state.pending.push(NodeEditorAction::ApplyStill { index: sel, append: false });
        }
        ui.same_line();
        if ui.small_button("Append") {
            state.pending.push(NodeEditorAction::ApplyStill { index: sel, append: true });
        }
        ui.same_line();
        if ui.small_button("Wipe") {
            state.pending.push(NodeEditorAction::WipeStill(sel));
        }
    }
    ui.separator();
    let album_name = state
        .gallery
        .albums
        .get(state.gallery_album)
        .cloned()
        .unwrap_or_else(|| "Stills 1".to_owned());
    ui.text(format!("Album: {album_name} ({})", state.gallery.stills.len()));
    let stills = state.gallery.stills_in_album(&album_name);
    if stills.is_empty() {
        let _c = ui
            .push_style_color(dear_imgui_rs::StyleColor::Text, theme.colors.text_dim.to_rgba_f32());
        ui.text("No stills grabbed yet (Ctrl+Alt+G)");
    } else {
        for (idx, s) in stills {
            let selected = state.selected_still == Some(idx);
            let bg = if selected { theme.colors.accent } else { theme.colors.tile };
            let _c = ui.push_style_color(dear_imgui_rs::StyleColor::Button, bg.to_rgba_f32());
            if ui.button(format!("{} [f{}]##st_{idx}", s.label, s.frame)) {
                state.selected_still = Some(idx);
            }
        }
    }
    ui.separator();
    ui.text("Memories");
    for (slot, mem) in state.gallery.memories.iter().enumerate() {
        let occ = mem.is_some();
        let bg = if occ { theme.colors.accent } else { theme.colors.well };
        let _c = ui.push_style_color(dear_imgui_rs::StyleColor::Button, bg.to_rgba_f32());
        let _ = ui.small_button(format!("{}##mem_{slot}", slot + 1));
        if slot + 1 < umbra_core::gallery::MEMORY_SLOT_COUNT {
            ui.same_line();
        }
    }
}

/// Draw the compact Color viewer tools strip (bypass, highlight, wipe, split, enhanced, unmix).
pub fn draw_color_viewer_toolbar(ui: &Ui, theme: &Theme, state: &mut ColorEditorState) {
    let toggle = |label: &str, active: bool| -> bool {
        let bg = if active { theme.colors.accent } else { theme.colors.tile };
        let _c = ui.push_style_color(dear_imgui_rs::StyleColor::Button, bg.to_rgba_f32());
        ui.small_button(label)
    };
    if toggle("Bypass", state.bypass_all) {
        state.bypass_all = !state.bypass_all;
    }
    ui.same_line();
    if toggle("HL", state.viewer_tools.highlight == HighlightViewMode::GreyColor) {
        state.viewer_tools.highlight =
            if state.viewer_tools.highlight == HighlightViewMode::GreyColor {
                HighlightViewMode::Off
            } else {
                HighlightViewMode::GreyColor
            };
    }
    ui.same_line();
    if toggle("HL B/W", state.viewer_tools.highlight == HighlightViewMode::BlackWhite) {
        state.viewer_tools.highlight =
            if state.viewer_tools.highlight == HighlightViewMode::BlackWhite {
                HighlightViewMode::Off
            } else {
                HighlightViewMode::BlackWhite
            };
    }
    ui.same_line();
    if toggle("Matte", state.viewer_tools.highlight == HighlightViewMode::Matte) {
        state.viewer_tools.highlight = if state.viewer_tools.highlight == HighlightViewMode::Matte {
            HighlightViewMode::Off
        } else {
            HighlightViewMode::Matte
        };
    }
    ui.same_line();
    if toggle("Wipe", state.viewer_tools.wipe_enabled) {
        state.viewer_tools.wipe_enabled = !state.viewer_tools.wipe_enabled;
    }
    if state.viewer_tools.wipe_enabled {
        ui.same_line();
        if ui.small_button(format!("{}##wm", state.viewer_tools.wipe_mode.label())) {
            let idx = WipeViewMode::ALL
                .iter()
                .position(|&m| m == state.viewer_tools.wipe_mode)
                .unwrap_or(0);
            state.viewer_tools.wipe_mode = WipeViewMode::ALL[(idx + 1) % WipeViewMode::ALL.len()];
        }
        ui.same_line();
        if toggle("Inv", state.viewer_tools.wipe_invert) {
            state.viewer_tools.wipe_invert = !state.viewer_tools.wipe_invert;
        }
        ui.same_line();
        ui.set_next_item_width(90.0);
        ui.slider("##wipe_pos", &mut state.viewer_tools.wipe_pos, 0.0, 1.0);
    }
    ui.same_line();
    if ui.small_button(format!("{}##ss", state.viewer_tools.split_screen.label())) {
        let idx = SplitScreenViewMode::ALL
            .iter()
            .position(|&m| m == state.viewer_tools.split_screen)
            .unwrap_or(0);
        state.viewer_tools.split_screen =
            SplitScreenViewMode::ALL[(idx + 1) % SplitScreenViewMode::ALL.len()];
    }
    ui.same_line();
    if toggle("Enh", state.viewer_tools.enhanced_viewer) {
        state.viewer_tools.enhanced_viewer = !state.viewer_tools.enhanced_viewer;
    }
    ui.same_line();
    if toggle("Unmix", state.viewer_tools.unmix) {
        state.viewer_tools.unmix = !state.viewer_tools.unmix;
    }
}

/// Runtime state of the Color page Node Editor and Clip Strip.
#[derive(Debug, Clone)]
pub struct ColorEditorState {
    pub level: GradeLevel,
    pub selected_clip: Option<ClipId>,
    pub selected_node: Option<ColorNodeId>,
    pub pan: [f32; 2],
    pub zoom: f32,
    pub dragging_node: Option<(ColorNodeId, [f32; 2])>,
    pub connecting_from: Option<(ColorNodeId, Port)>,
    pub label_edit: Option<(ColorNodeId, String)>,
    pub palette_tab: crate::color_palettes::PaletteTab,
    pub scopes: crate::scopes_panel::ScopesPanelState,
    pub viewer_tools: ColorViewerToolsState,
    pub bypass_all: bool,
    pub gallery: umbra_core::gallery::GalleryStore,
    pub gallery_album: usize,
    pub selected_still: Option<usize>,
    pub wipe_still_index: Option<usize>,
    pub grab_still_pending: bool,
    pub lut_dir: String,
    pub lut_search: String,
    pub pending: Vec<NodeEditorAction>,
}

impl Default for ColorEditorState {
    fn default() -> Self {
        Self {
            level: GradeLevel::Clip,
            selected_clip: None,
            selected_node: None,
            pan: [0.0, 0.0],
            zoom: 1.0,
            dragging_node: None,
            connecting_from: None,
            label_edit: None,
            palette_tab: crate::color_palettes::PaletteTab::default(),
            scopes: crate::scopes_panel::ScopesPanelState::default(),
            viewer_tools: ColorViewerToolsState::default(),
            bypass_all: false,
            gallery: umbra_core::gallery::GalleryStore::default(),
            gallery_album: 0,
            selected_still: None,
            wipe_still_index: None,
            grab_still_pending: false,
            lut_dir: String::new(),
            lut_search: String::new(),
            pending: Vec::new(),
        }
    }
}

impl ColorEditorState {
    /// Resolve the [`GradeOwner`] corresponding to the active clip/timeline and level selector.
    #[must_use]
    pub fn active_owner(&self, project: &Project) -> Option<GradeOwner> {
        let tl_id = project.active_timeline?;
        if self.level == GradeLevel::Timeline {
            return Some(GradeOwner::Timeline(tl_id));
        }
        let tl = project.timeline(tl_id)?;
        let clip = if let Some(cid) = self.selected_clip {
            tl.video_tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == cid)
        } else {
            tl.video_tracks.iter().flat_map(|t| &t.clips).next()
        }?;
        match self.level {
            GradeLevel::PreClipGroup if !clip.color_group.is_empty() => {
                Some(GradeOwner::PreClipGroup(clip.color_group.clone()))
            }
            GradeLevel::PostClipGroup if !clip.color_group.is_empty() => {
                Some(GradeOwner::PostClipGroup(clip.color_group.clone()))
            }
            GradeLevel::Timeline => Some(GradeOwner::Timeline(tl_id)),
            _ => Some(GradeOwner::Clip(clip.id)),
        }
    }
}

/// Draw the Color page Node Editor (`SPEC_COLOR 5.1–5.4`, `g24`, `g25`).
pub fn draw_node_editor(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut ColorEditorState,
    project: &Project,
) {
    let pad = metrics.padding_px;
    let btn_h = metrics.row_h_px;
    let owner = state.active_owner(project);
    let active_clip_group = project
        .active_timeline
        .and_then(|tid| project.timeline(tid))
        .and_then(|tl| {
            let cid = state.selected_clip?;
            tl.video_tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == cid)
        })
        .is_some_and(|c| !c.color_group.is_empty());

    // Toolbar: level dots (2 or 4), level label, Add, Cleanup, Zoom.
    let levels: &[GradeLevel] = if active_clip_group {
        &[
            GradeLevel::PreClipGroup,
            GradeLevel::Clip,
            GradeLevel::PostClipGroup,
            GradeLevel::Timeline,
        ]
    } else {
        &[GradeLevel::Clip, GradeLevel::Timeline]
    };
    for &lvl in levels {
        let is_cur = state.level == lvl;
        let dot_lbl = format!("{}##lvl_{}", if is_cur { "*" } else { "o" }, lvl.label());
        if is_cur {
            let _c = ui.push_style_color(
                dear_imgui_rs::StyleColor::Text,
                theme.colors.accent.to_rgba_f32(),
            );
            if ui.small_button(&dot_lbl) {
                state.pending.push(NodeEditorAction::SetLevel(lvl));
            }
        } else if ui.small_button(&dot_lbl) {
            state.pending.push(NodeEditorAction::SetLevel(lvl));
        }
        if ui.is_item_hovered() {
            ui.tooltip_text(lvl.label());
        }
        ui.same_line();
    }
    ui.text(state.level.label());
    ui.same_line();
    if ui.button("Serial") {
        state.pending.push(NodeEditorAction::Command("color.add_serial"));
    }
    ui.same_line();
    if ui.button("Parallel") {
        state.pending.push(NodeEditorAction::Command("color.add_parallel"));
    }
    ui.same_line();
    if ui.button("Layer") {
        state.pending.push(NodeEditorAction::Command("color.add_layer"));
    }
    ui.same_line();
    if ui.button("Outside") {
        state.pending.push(NodeEditorAction::Command("color.add_outside"));
    }
    ui.same_line();
    if ui.button("Cleanup") {
        state.pending.push(NodeEditorAction::CleanupLayout);
    }
    ui.same_line();
    if ui.button("-") {
        state.zoom = (state.zoom - 0.1).max(0.4);
    }
    ui.same_line();
    if ui.button("+") {
        state.zoom = (state.zoom + 0.1).min(2.0);
    }

    let Some(ref grade_owner) = owner else {
        crate::panel_content::draw_empty_state(
            ui,
            theme,
            metrics,
            "No clip on active timeline",
            "Add a clip on the Edit page to grade its node graph",
        );
        return;
    };

    let default_graph = NodeGraph::default_clip_graph();
    let graph = umbra_core::color_edit::grade_graph(project, grade_owner).unwrap_or(&default_graph);

    let avail = ui.content_region_avail();
    let canvas_size = [avail[0].max(btn_h * 4.0), avail[1].max(btn_h * 4.0)];
    let origin = ui.cursor_screen_pos();
    let canvas_max = [origin[0] + canvas_size[0], origin[1] + canvas_size[1]];

    ui.invisible_button("##node_canvas", canvas_size);
    let canvas_hovered = ui.is_item_hovered();
    let mouse = ui.io().mouse_pos();

    // Middle-drag pan and Ctrl+wheel zoom.
    if canvas_hovered && ui.is_mouse_dragging(MouseButton::Middle) {
        let d = ui.io().mouse_delta();
        state.pan[0] += d[0];
        state.pan[1] += d[1];
    }
    if canvas_hovered && ui.io().key_ctrl() {
        let wheel = ui.io().mouse_wheel();
        if wheel.abs() > 0.0 {
            state.zoom = (state.zoom + wheel * 0.1).clamp(0.4, 2.0);
        }
    }

    let z = state.zoom;
    let node_w = btn_h * 4.5 * z;
    let node_h = btn_h * 2.9 * z;
    let port_r = (pad * 0.65 * z).max(4.0);
    let to_screen = |pos: [f32; 2]| -> [f32; 2] {
        [
            origin[0] + pad * 2.0 + state.pan[0] + pos[0] * z,
            origin[1] + pad * 4.0 + state.pan[1] + pos[1] * z,
        ]
    };

    // Background well and subtle grid lines.
    ui.with_window_draw_list(|dl| {
        dl.add_rect(origin, canvas_max, col(theme.colors.well)).filled(true).build();
        let step = (btn_h * 1.5 * z).max(16.0);
        let mut gx = origin[0] + (state.pan[0] % step);
        while gx < canvas_max[0] {
            dl.add_line([gx, origin[1]], [gx, canvas_max[1]], col(theme.colors.panel_lo)).build();
            gx += step;
        }
        let mut gy = origin[1] + (state.pan[1] % step);
        while gy < canvas_max[1] {
            dl.add_line([origin[0], gy], [canvas_max[0], gy], col(theme.colors.panel_lo)).build();
            gy += step;
        }
        let _clip = dl.push_clip_rect(origin, canvas_max, true);

        // Draw Bezier edges (green RGB, blue Key).
        for e in &graph.edges {
            let (Some(fn_), Some(tn)) = (graph.node(e.from.0), graph.node(e.to.0)) else {
                continue;
            };
            let fp = to_screen(fn_.position);
            let tp = to_screen(tn.position);
            let is_key = matches!(e.from.1, Port::Key(_));
            let fy = if is_key { node_h * 0.72 } else { node_h * 0.35 };
            let ty = if matches!(e.to.1, Port::Key(_)) { node_h * 0.72 } else { node_h * 0.35 };
            let p0 = [fp[0] + node_w, fp[1] + fy];
            let p3 = [tp[0], tp[1] + ty];
            let c_dx = ((p3[0] - p0[0]).abs() * 0.45).max(pad * 2.0);
            let edge_col = col(if is_key { theme.colors.key_port } else { theme.colors.rgb_port });
            dl.add_bezier_curve(p0, [p0[0] + c_dx, p0[1]], [p3[0] - c_dx, p3[1]], p3, edge_col)
                .thickness((1.8 * z).max(1.2))
                .build();
        }

        // Active dragged cable preview.
        if let Some((fid, fp_port)) = state.connecting_from
            && let Some(fn_) = graph.node(fid)
        {
            let fp = to_screen(fn_.position);
            let is_key = matches!(fp_port, Port::Key(_));
            let fy = if is_key { node_h * 0.72 } else { node_h * 0.35 };
            let p0 = [fp[0] + node_w, fp[1] + fy];
            let edge_col = col(if is_key { theme.colors.key_port } else { theme.colors.rgb_port });
            dl.add_line(p0, mouse, edge_col).thickness(2.0).build();
        }

        // Draw nodes with thumbnail box, badge, label, border, and RGB/Key ports.
        for n in &graph.nodes {
            let p = to_screen(n.position);
            let q = [p[0] + node_w, p[1] + node_h];
            let selected = state.selected_node == Some(n.id);
            let is_io = matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output);
            if is_io {
                let cx = p[0] + node_w * 0.5;
                let cy = p[1] + node_h * 0.35;
                dl.add_circle([cx, cy], port_r * 1.15, col(theme.colors.rgb_port))
                    .filled(true)
                    .build();
                dl.add_text(
                    [p[0] + pad * 0.5, p[1] + node_h * 0.65],
                    col(theme.colors.text_mid),
                    &n.label,
                );
                continue;
            }
            let bg = if matches!(
                n.kind,
                ColorNodeKind::ParallelMixer { .. }
                    | ColorNodeKind::LayerMixer { .. }
                    | ColorNodeKind::KeyMixer { .. }
            ) {
                theme.colors.node_mixer
            } else {
                theme.colors.node_corrector
            };
            let fill = if n.enabled { col(bg) } else { col(theme.colors.panel_lo) };
            let border = col(if selected {
                theme.colors.accent
            } else if n.enabled {
                theme.colors.well_edge
            } else {
                theme.colors.line
            });
            dl.add_rect(p, q, fill).rounding(metrics.rounding_px).filled(true).build();
            dl.add_rect(p, q, border)
                .rounding(metrics.rounding_px)
                .thickness(if selected { 2.0 } else { 1.0 })
                .build();

            // Inner thumbnail area.
            let th_min = [p[0] + pad * 0.5, p[1] + pad * 0.5];
            let th_max = [q[0] - pad * 0.5, p[1] + node_h * 0.62];
            dl.add_rect(th_min, th_max, col(theme.colors.tile)).filled(true).build();

            let tag = match &n.kind {
                ColorNodeKind::Corrector(_) => format!("{:02}", n.label_number),
                ColorNodeKind::Outside { .. } => format!("{:02} OUT", n.label_number),
                ColorNodeKind::ParallelMixer { .. } => "PAR".to_owned(),
                ColorNodeKind::LayerMixer { .. } => "LYR".to_owned(),
                ColorNodeKind::KeyMixer { .. } => "KEY".to_owned(),
                ColorNodeKind::Splitter => "SPL".to_owned(),
                ColorNodeKind::Combiner => "CMB".to_owned(),
                ColorNodeKind::Shared { .. } => format!("{:02} SHD", n.label_number),
                ColorNodeKind::Compound { .. } => format!("{:02} CMP", n.label_number),
                ColorNodeKind::ColorSpaceTransform { .. } => "CST".to_owned(),
                ColorNodeKind::CustomWgsl { .. } => "FX".to_owned(),
                _ => String::new(),
            };
            let label_str = if n.label.is_empty() { tag } else { format!("{tag} {}", n.label) };
            let txt_col = col(if n.enabled { theme.colors.text } else { theme.colors.text_dim });
            dl.add_text([p[0] + pad * 0.6, p[1] + node_h * 0.68], txt_col, &label_str);

            // Ports: green RGB squares, blue Key triangles.
            let rgb_in = [p[0], p[1] + node_h * 0.35];
            let rgb_out = [q[0], p[1] + node_h * 0.35];
            let key_in = [p[0], p[1] + node_h * 0.72];
            let key_out = [q[0], p[1] + node_h * 0.72];
            for pt in [rgb_in, rgb_out] {
                dl.add_rect(
                    [pt[0] - port_r, pt[1] - port_r],
                    [pt[0] + port_r, pt[1] + port_r],
                    col(theme.colors.rgb_port),
                )
                .filled(true)
                .build();
            }
            for pt in [key_in, key_out] {
                dl.add_triangle(
                    [pt[0] - port_r, pt[1] - port_r],
                    [pt[0] - port_r, pt[1] + port_r],
                    [pt[0] + port_r, pt[1]],
                    col(theme.colors.key_port),
                )
                .filled(true)
                .build();
            }
        }
    });

    // Hit testing: selection, port drag-to-connect, node drag-to-move.
    if canvas_hovered && ui.is_mouse_clicked(MouseButton::Left) {
        let mut hit = false;
        for n in graph.nodes.iter().rev() {
            let p = to_screen(n.position);
            let q = [p[0] + node_w, p[1] + node_h];
            let rgb_out = [q[0], p[1] + node_h * 0.35];
            let key_out = [q[0], p[1] + node_h * 0.72];
            let dist =
                |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
            if dist(mouse, rgb_out) <= port_r * 1.8 {
                state.connecting_from = Some((n.id, Port::Rgb(0)));
                hit = true;
                break;
            }
            if dist(mouse, key_out) <= port_r * 1.8 {
                state.connecting_from = Some((n.id, Port::Key(0)));
                hit = true;
                break;
            }
            if mouse[0] >= p[0] && mouse[0] <= q[0] && mouse[1] >= p[1] && mouse[1] <= q[1] {
                state.selected_node = Some(n.id);
                state.dragging_node = Some((n.id, [mouse[0] - p[0], mouse[1] - p[1]]));
                state.pending.push(NodeEditorAction::SelectNode(Some(n.id)));
                hit = true;
                break;
            }
        }
        if !hit {
            state.selected_node = None;
            state.pending.push(NodeEditorAction::SelectNode(None));
        }
    }

    if let Some((drag_id, grab)) = state.dragging_node {
        if ui.is_mouse_down(MouseButton::Left) {
            let new_pos = [
                (mouse[0] - grab[0] - origin[0] - pad * 2.0 - state.pan[0]) / z,
                (mouse[1] - grab[1] - origin[1] - pad * 4.0 - state.pan[1]) / z,
            ];
            state.pending.push(NodeEditorAction::MoveNode { id: drag_id, pos: new_pos });
        } else {
            state.dragging_node = None;
        }
    }

    if let Some(from) = state.connecting_from
        && !ui.is_mouse_down(MouseButton::Left)
    {
        for n in &graph.nodes {
            let p = to_screen(n.position);
            let rgb_in = [p[0], p[1] + node_h * 0.35];
            let key_in = [p[0], p[1] + node_h * 0.72];
            let dist =
                |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
            if dist(mouse, rgb_in) <= port_r * 2.2 {
                state.pending.push(NodeEditorAction::Connect { from, to: (n.id, Port::Rgb(0)) });
                break;
            }
            if dist(mouse, key_in) <= port_r * 2.2 {
                state.pending.push(NodeEditorAction::Connect { from, to: (n.id, Port::Key(0)) });
                break;
            }
        }
        state.connecting_from = None;
    }

    // Context menu matching g24/g25.
    if let Some(_tok) = ui.begin_popup_context_item() {
        if let Some(sel) = state.selected_node {
            if ui.menu_item("Reset Node Grade") {
                state.pending.push(NodeEditorAction::Command("color.reset_node"));
            }
            if ui.menu_item("Enable/Disable Node") {
                state.pending.push(NodeEditorAction::Command("color.toggle_node"));
            }
            if ui.menu_item("Edit Node Label") {
                let cur = graph.node(sel).map_or_else(String::new, |n| n.label.clone());
                state.label_edit = Some((sel, cur));
            }
            ui.separator();
            if ui.menu_item("Add Serial (Alt+S)") {
                state.pending.push(NodeEditorAction::Command("color.add_serial"));
            }
            if ui.menu_item("Add Serial Before (Shift+S)") {
                state.pending.push(NodeEditorAction::Command("color.add_serial_before"));
            }
            if ui.menu_item("Add Parallel (Alt+P)") {
                state.pending.push(NodeEditorAction::Command("color.add_parallel"));
            }
            if ui.menu_item("Add Layer (Alt+L)") {
                state.pending.push(NodeEditorAction::Command("color.add_layer"));
            }
            if ui.menu_item("Add Outside (Alt+O)") {
                state.pending.push(NodeEditorAction::Command("color.add_outside"));
            }
            if ui.menu_item("Add Splitter/Combiner (Alt+Y)") {
                state.pending.push(NodeEditorAction::Command("color.add_splitter_combiner"));
            }
            ui.separator();
            if ui.menu_item("Delete Node") {
                state.pending.push(NodeEditorAction::DeleteNode(sel));
            }
        } else {
            if ui.menu_item("Add Corrector") {
                state.pending.push(NodeEditorAction::AddNodeKind("corrector"));
            }
            if ui.menu_item("Add Parallel Mixer") {
                state.pending.push(NodeEditorAction::AddNodeKind("parallel"));
            }
            if ui.menu_item("Add Layer Mixer") {
                state.pending.push(NodeEditorAction::AddNodeKind("layer"));
            }
            if ui.menu_item("Add Key Mixer") {
                state.pending.push(NodeEditorAction::AddNodeKind("key"));
            }
            if ui.menu_item("Add Splitter") {
                state.pending.push(NodeEditorAction::AddNodeKind("splitter"));
            }
            if ui.menu_item("Add Combiner") {
                state.pending.push(NodeEditorAction::AddNodeKind("combiner"));
            }
            ui.separator();
            if ui.menu_item("Cleanup Node Graph") {
                state.pending.push(NodeEditorAction::CleanupLayout);
            }
            if ui.menu_item("Reset All Grades and Nodes") {
                state.pending.push(NodeEditorAction::ResetAll);
            }
        }
    }

    // Inline node label editor dialog when active.
    if let Some((lid, mut buf)) = state.label_edit.take() {
        let mut keep = true;
        ui.separator();
        ui.text("Node Label:");
        ui.same_line();
        ui.input_text("##node_label_input", &mut buf).build();
        ui.same_line();
        if ui.button("Apply") {
            state.pending.push(NodeEditorAction::SetLabel { id: lid, label: buf.clone() });
            keep = false;
        }
        ui.same_line();
        if ui.button("Cancel") {
            keep = false;
        }
        if keep {
            state.label_edit = Some((lid, buf));
        }
    }
}

/// Draw the horizontal Color page Clip Strip (`60_color_page.png`, amber active highlight).
pub fn draw_clip_strip(
    ui: &Ui,
    theme: &Theme,
    metrics: &ScaledMetrics,
    state: &mut ColorEditorState,
    project: &Project,
) {
    let Some(tl) = project.active_timeline.and_then(|id| project.timeline(id)) else {
        crate::panel_content::draw_empty_state(
            ui,
            theme,
            metrics,
            "No timeline open",
            "Create or open a timeline on the Edit page",
        );
        return;
    };
    let clips: Vec<_> =
        tl.video_tracks.iter().flat_map(|t| t.clips.iter().map(move |c| (&t.name, c))).collect();
    if clips.is_empty() {
        crate::panel_content::draw_empty_state(
            ui,
            theme,
            metrics,
            "No clips on timeline",
            "Insert clips on the Edit page to see thumbnails here",
        );
        return;
    }
    let pad = metrics.padding_px;
    let card_w = metrics.row_h_px * 4.8;
    let card_h =
        (ui.content_region_avail()[1] - pad).clamp(metrics.row_h_px * 2.2, metrics.row_h_px * 4.2);

    for (i, (track_name, clip)) in clips.iter().enumerate() {
        if i > 0 {
            ui.same_line();
        }
        let pos = ui.cursor_screen_pos();
        let max = [pos[0] + card_w, pos[1] + card_h];
        let active =
            state.selected_clip == Some(clip.id) || (state.selected_clip.is_none() && i == 0);
        if ui.invisible_button(format!("##clip_strip_{i}"), [card_w, card_h]) {
            state.selected_clip = Some(clip.id);
            state.selected_node = None;
            state.pending.push(NodeEditorAction::SelectClip(clip.id));
        }
        ui.with_window_draw_list(|dl| {
            let border = col(if active { theme.colors.accent } else { theme.colors.well_edge });
            dl.add_rect(pos, max, col(theme.colors.tile))
                .rounding(metrics.rounding_px)
                .filled(true)
                .build();
            dl.add_rect(pos, max, border)
                .rounding(metrics.rounding_px)
                .thickness(if active { 2.0 } else { 1.0 })
                .build();
            let header = format!("{:02}  {}", i + 1, track_name);
            dl.add_text(
                [pos[0] + pad * 0.5, pos[1] + pad * 0.3],
                col(theme.colors.text_hi),
                &header,
            );
            dl.add_text(
                [pos[0] + pad * 0.5, max[1] - metrics.font_body_px - pad * 0.3],
                col(theme.colors.text_mid),
                &clip.name,
            );
            if clip.has_grade {
                let badge = [max[0] - pad * 1.4, pos[1] + pad * 0.7];
                dl.add_circle(badge, pad * 0.4, col(theme.colors.accent)).filled(true).build();
            }
        });
    }
}
