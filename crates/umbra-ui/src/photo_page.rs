//! Photo page (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 3.5, M3-17): album and filters, the
//! still grid, the Raw / Photo / Effects / File Inspector, the histogram and Quick Export. The
//! adjustments are `umbra_core::project::PhotoSettings`, rendered by `umbra_color::photo`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dear_imgui_rs::Ui;
use umbra_core::ids::MediaId;
use umbra_core::project::{ClipColor, MediaItem, MediaKind, MediaPool, PhotoSettings, Project};

use crate::theme::Theme;

/// Quick Export presets (Resolve: Quick Export dialog, survey `c11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickExport {
    Png8,
    ExrHalf,
}

impl QuickExport {
    pub const ALL: [Self; 2] = [Self::Png8, Self::ExrHalf];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Png8 => "PNG 8-bit",
            Self::ExrHalf => "OpenEXR half",
        }
    }
}

/// Graded still of `media` as display-encoded RGBA (width, height, pixels).
pub type PhotoRenderFn =
    dyn Fn(&Project, MediaId) -> Result<(u32, u32, Vec<[f32; 4]>), String> + Send + Sync;
/// Write the graded still of `media` with a preset into a folder; returns the file written.
pub type PhotoExportFn =
    dyn Fn(&Project, MediaId, QuickExport, &Path) -> Result<PathBuf, String> + Send + Sync;

/// Decode, grade and write callbacks installed by the app (the UI has no image codecs).
#[derive(Clone)]
pub struct PhotoBackend {
    pub render: Arc<PhotoRenderFn>,
    pub export: Arc<PhotoExportFn>,
}

impl std::fmt::Debug for PhotoBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhotoBackend")
    }
}

/// Inspector tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhotoTab {
    Raw,
    #[default]
    Photo,
    Effects,
    File,
}

/// Album filters (Resolve's filter column: flagged, rating, colour tag).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhotoFilter {
    pub flagged_only: bool,
    pub min_rating: u8,
    pub color: Option<ClipColor>,
}

/// A Photo page change; the shell turns it into one undoable pool edit.
#[derive(Debug, Clone, PartialEq)]
pub enum PhotoAction {
    Settings(PhotoSettings),
    Color(MediaId, Option<ClipColor>),
    Export(MediaId, QuickExport),
}

/// Photo page view state (not saved with the project).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhotoState {
    pub filter: PhotoFilter,
    pub tab: PhotoTab,
    pub selected: Option<MediaId>,
    /// 64 bins per channel of the graded still (R, G, B).
    pub histogram: Option<[[u32; 64]; 3]>,
    pub pending: Vec<PhotoAction>,
    /// Keyword being typed in the File tab.
    pub keyword_draft: String,
    pub export_preset: usize,
}

/// Viewer toolbar: Quick Export of the selected still with a preset.
pub fn draw_viewer_toolbar(ui: &Ui, state: &mut PhotoState) {
    let names: Vec<&str> = QuickExport::ALL.iter().map(|q| q.name()).collect();
    ui.set_next_item_width(140.0);
    ui.combo_simple_string("##quick_export", &mut state.export_preset, &names);
    ui.same_line();
    let preset = QuickExport::ALL.get(state.export_preset).copied().unwrap_or(QuickExport::Png8);
    if let Some(id) = state.selected
        && ui.button("Quick Export")
    {
        state.pending.push(PhotoAction::Export(id, preset));
    }
}

/// Stills of the pool that pass `f`, in pool order.
#[must_use]
pub fn stills<'a>(pool: &'a MediaPool, f: &PhotoFilter) -> Vec<&'a MediaItem> {
    pool.items
        .iter()
        .filter(|m| matches!(m.kind, MediaKind::Image | MediaKind::Vector))
        .filter(|m| {
            let p = pool.photo(m.id);
            (!f.flagged_only || p.flagged)
                && p.rating >= f.min_rating
                && (f.color.is_none() || m.color == f.color)
        })
        .collect()
}

/// Histogram of display-encoded pixels, 64 bins per channel.
#[must_use]
pub fn histogram(px: &[[f32; 4]]) -> [[u32; 64]; 3] {
    let mut h = [[0u32; 64]; 3];
    for p in px {
        for c in 0..3 {
            let b = (p[c].clamp(0.0, 1.0) * 63.0).round() as usize;
            h[c][b] += 1;
        }
    }
    h
}

/// A one-frame project showing `media` on a timeline of its size: the Photo page viewer.
#[must_use]
pub fn preview_project(project: &Project, media: MediaId) -> Option<Project> {
    let m = project.media_pool.item(media)?;
    let mut p = project.clone();
    let o = PhotoSettings { media, ..project.media_pool.photo(media) };
    let (w, h) = (m.metadata.width.max(16), m.metadata.height.max(16));
    let (w, h) = if o.rotate % 2 == 1 { (h, w) } else { (w, h) };
    p.settings.timeline_width = w;
    p.settings.timeline_height = h;
    let mut tl = umbra_core::timeline::Timeline::new("Photo", umbra_core::time::Rational::FPS_24);
    let clip = umbra_core::timeline::Clip::new(
        m.name.clone(),
        umbra_core::timeline::ClipSource::Media(media),
        umbra_core::time::FrameRange::new(0, 1),
    );
    tl.video_tracks[0].insert_clip(clip).ok()?;
    p.active_timeline = Some(tl.id);
    p.timelines = vec![tl];
    Some(p)
}

/// Album filter column.
pub fn draw_filters(ui: &Ui, theme: &Theme, state: &mut PhotoState) {
    ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Filters");
    ui.checkbox("Flagged", &mut state.filter.flagged_only);
    let mut r = i32::from(state.filter.min_rating);
    if ui.slider("Rating", &mut r, 0, 5) {
        state.filter.min_rating = r.clamp(0, 5) as u8;
    }
    let names: Vec<String> = std::iter::once("Any colour".to_owned())
        .chain(ClipColor::ALL.iter().map(|c| format!("{c:?}")))
        .collect();
    let mut i = state
        .filter
        .color
        .and_then(|c| ClipColor::ALL.iter().position(|x| *x == c))
        .map_or(0, |i| i + 1);
    if ui.combo_simple_string("##color_filter", &mut i, &names) {
        state.filter.color = i.checked_sub(1).and_then(|i| ClipColor::ALL.get(i).copied());
    }
}

/// Album strip: the filtered stills; a click selects one for the viewer and the Inspector.
pub fn draw_album(ui: &Ui, theme: &Theme, state: &mut PhotoState, pool: &MediaPool) {
    let list = stills(pool, &state.filter);
    if list.is_empty() {
        ui.text_colored(
            theme.colors.text_dim.to_rgba_f32(),
            "No stills: import images on the Media page, or relax the filters",
        );
        return;
    }
    for (i, m) in list.iter().enumerate() {
        if i > 0 {
            ui.same_line();
        }
        let p = pool.photo(m.id);
        let stars = "*".repeat(usize::from(p.rating.min(5)));
        let flag = match (p.flagged, p.rejected) {
            (true, _) => " F",
            (_, true) => " X",
            _ => "",
        };
        let label = format!("{}\n{stars}{flag}##still{i}", m.name);
        let selected = state.selected == Some(m.id);
        let _c = selected.then(|| {
            ui.push_style_color(
                dear_imgui_rs::StyleColor::Button,
                theme.colors.accent.to_rgba_f32(),
            )
        });
        if ui.button_with_size(label, [120.0, 64.0]) {
            state.selected = Some(m.id);
        }
    }
}

fn adjust(ui: &Ui, label: &str, v: &mut f32, min: f32, max: f32) -> bool {
    ui.slider(label, v, min, max)
}

/// Raw / Photo / Effects / File Inspector of the selected still.
pub fn draw_inspector(ui: &Ui, theme: &Theme, state: &mut PhotoState, project: &Project) {
    let Some(id) = state.selected.filter(|id| project.media_pool.item(*id).is_some()) else {
        ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Nothing to inspect");
        return;
    };
    let pool = &project.media_pool;
    let tabs = [
        (PhotoTab::Raw, "RAW"),
        (PhotoTab::Photo, "Photo"),
        (PhotoTab::Effects, "Effects"),
        (PhotoTab::File, "File"),
    ];
    for (i, (tab, name)) in tabs.iter().enumerate() {
        if i > 0 {
            ui.same_line();
        }
        if ui.selectable_config(*name).selected(state.tab == *tab).size([60.0, 0.0]).build() {
            state.tab = *tab;
        }
    }
    ui.separator();
    let before = pool.photo(id);
    let mut s = before.clone();
    match state.tab {
        PhotoTab::Raw => {
            ui.text_disabled("No camera raw controls for this still (PAR-PHO-2)");
        }
        PhotoTab::Effects => {
            ui.text_disabled("Filter effects render from M6-09");
        }
        PhotoTab::Photo => {
            if let Some(h) = &state.histogram {
                draw_histogram(ui, theme, h);
            }
            ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Source Transform");
            if ui.button("Rotate 90") {
                s.rotate = (s.rotate + 1) % 4;
            }
            ui.same_line();
            ui.checkbox("Flip H", &mut s.flip_h);
            ui.same_line();
            ui.checkbox("Flip V", &mut s.flip_v);
            ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Crop");
            for (i, name) in ["Left", "Right", "Top", "Bottom"].iter().enumerate() {
                adjust(ui, &format!("{name}##crop"), &mut s.crop[i], 0.0, 0.49);
            }
            let g = &mut s.grade;
            ui.text_colored(theme.colors.text_dim.to_rgba_f32(), "Adjustments");
            adjust(ui, "Temp", &mut g.temp, -4000.0, 4000.0);
            adjust(ui, "Tint", &mut g.tint, -100.0, 100.0);
            adjust(ui, "Lift", &mut g.lift.y, -0.5, 0.5);
            adjust(ui, "Gamma", &mut g.gamma.y, -0.5, 0.5);
            adjust(ui, "Gain", &mut g.gain.y, 0.0, 2.0);
            adjust(ui, "Contrast", &mut g.contrast, 0.0, 2.0);
            adjust(ui, "Pivot", &mut g.pivot, 0.0, 1.0);
            adjust(ui, "Midtone Detail", &mut g.midtone_detail, -100.0, 100.0);
            adjust(ui, "Shadows", &mut g.shadows, -100.0, 100.0);
            adjust(ui, "Highlights", &mut g.highlights, -100.0, 100.0);
            adjust(ui, "Saturation", &mut g.saturation, 0.0, 100.0);
            adjust(ui, "Hue", &mut g.hue, 0.0, 100.0);
            if ui.button("Reset Adjustments") {
                s.grade = umbra_core::color_graph::Primaries::default();
            }
        }
        PhotoTab::File => {
            let mut r = i32::from(s.rating);
            if ui.slider("Rating##file", &mut r, 0, 5) {
                s.rating = r.clamp(0, 5) as u8;
            }
            ui.checkbox("Flag", &mut s.flagged);
            let color = pool.item(id).and_then(|m| m.color);
            let names: Vec<String> = std::iter::once("None".to_owned())
                .chain(ClipColor::ALL.iter().map(|c| format!("{c:?}")))
                .collect();
            let mut i = color
                .and_then(|c| ClipColor::ALL.iter().position(|x| *x == c))
                .map_or(0, |i| i + 1);
            if ui.combo_simple_string("Color Tag", &mut i, &names) {
                let c = i.checked_sub(1).and_then(|i| ClipColor::ALL.get(i).copied());
                state.pending.push(PhotoAction::Color(id, c));
            }
            ui.text("Keywords");
            let mut remove = None;
            for (i, k) in s.keywords.iter().enumerate() {
                if ui.small_button(format!("{k} x##kw{i}")) {
                    remove = Some(i);
                }
                ui.same_line();
            }
            ui.new_line();
            if let Some(i) = remove {
                s.keywords.remove(i);
            }
            ui.input_text("##keyword", &mut state.keyword_draft).build();
            ui.same_line();
            let k = state.keyword_draft.trim().to_owned();
            if ui.button("Add") && !k.is_empty() && !s.keywords.contains(&k) {
                s.keywords.push(k);
                state.keyword_draft.clear();
            }
        }
    }
    if s != before {
        state.pending.push(PhotoAction::Settings(s));
    }
}

fn draw_histogram(ui: &Ui, theme: &Theme, h: &[[u32; 64]; 3]) {
    let size = [ui.content_region_avail()[0].max(64.0), 72.0];
    let origin = ui.cursor_screen_pos();
    ui.dummy(size);
    let max = h.iter().flatten().copied().max().unwrap_or(1).max(1) as f32;
    let colors = [[0.9, 0.3, 0.3, 0.7], [0.3, 0.9, 0.3, 0.7], [0.35, 0.5, 1.0, 0.7]];
    ui.with_window_draw_list(|dl| {
        dl.add_rect(
            origin,
            [origin[0] + size[0], origin[1] + size[1]],
            crate::panels::hex_color(theme.colors.well),
        )
        .filled(true)
        .build();
        let bw = size[0] / 64.0;
        for (c, bins) in h.iter().enumerate() {
            for (i, n) in bins.iter().enumerate() {
                let x = origin[0] + i as f32 * bw;
                let top = origin[1] + size[1] * (1.0 - *n as f32 / max);
                dl.add_line([x, origin[1] + size[1]], [x, top], colors[c]).build();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_histogram() {
        let mut pool = MediaPool::default();
        let a = crate::cut_page::tests::item(&mut pool, "a", 1, 0);
        let b = crate::cut_page::tests::item(&mut pool, "b", 1, 0);
        for m in &mut pool.items {
            m.kind = MediaKind::Image;
        }
        pool.set_photo(PhotoSettings {
            media: b,
            rating: 4,
            flagged: true,
            ..PhotoSettings::default()
        });
        let all = PhotoFilter::default();
        assert_eq!(stills(&pool, &all).len(), 2);
        let flagged = PhotoFilter { flagged_only: true, ..all.clone() };
        assert_eq!(stills(&pool, &flagged).iter().map(|m| m.id).collect::<Vec<_>>(), vec![b]);
        let rated = PhotoFilter { min_rating: 5, ..all };
        assert!(stills(&pool, &rated).is_empty());
        let _ = a;
        let h = histogram(&[[0.0, 0.5, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]]);
        assert_eq!((h[0][0], h[0][63], h[1][32], h[2][63]), (1, 1, 1, 2));
    }
}
