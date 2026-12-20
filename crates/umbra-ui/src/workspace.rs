//! Workspace presets (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §12.1).
//!
//! A preset stores, for every page, the dock tree of the main window plus any
//! page-specific torn-off OS windows, and a list of *floating* windows that stay
//! open on every page (for example scopes on a second monitor). Presets are TOML
//! files: built-ins live in `assets/workspaces/`, user presets in
//! `<config>/workspaces/`.
//!
//! Invariants (checked by [`WorkspacePreset::validate`]):
//! * I-WS-1: every [`Page`] has exactly one [`PageLayout`].
//! * I-WS-2: on any page, a panel is shown at most once across the main dock,
//!   that page's windows and the floating windows.
//! * I-WS-3: split ratios are in (0, 1) and tab stacks are non-empty with a valid `active` index.

use crate::pages::{Page, Panel};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// `Horizontal`: `a` left, `b` right. `Vertical`: `a` top, `b` bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Split {
    Horizontal,
    Vertical,
}

/// Binary dock tree: a node is either a tab stack or a split; `ratio` is `a`'s share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DockNode {
    Tabs { panels: Vec<Panel>, active: usize },
    Split { dir: Split, ratio: f32, a: Box<DockNode>, b: Box<DockNode> },
}

impl DockNode {
    /// A tab stack showing the first panel.
    #[must_use]
    pub fn tabs(panels: &[Panel]) -> Self {
        Self::Tabs { panels: panels.to_vec(), active: 0 }
    }

    #[must_use]
    pub fn hsplit(ratio: f32, a: Self, b: Self) -> Self {
        Self::Split { dir: Split::Horizontal, ratio, a: Box::new(a), b: Box::new(b) }
    }

    #[must_use]
    pub fn vsplit(ratio: f32, a: Self, b: Self) -> Self {
        Self::Split { dir: Split::Vertical, ratio, a: Box::new(a), b: Box::new(b) }
    }

    /// All panels in this subtree, in tree order.
    #[must_use]
    pub fn panels(&self) -> Vec<Panel> {
        match self {
            Self::Tabs { panels, .. } => panels.clone(),
            Self::Split { a, b, .. } => {
                let mut v = a.panels();
                v.extend(b.panels());
                v
            }
        }
    }

    fn check(&self) -> Result<(), String> {
        match self {
            Self::Tabs { panels, active } => {
                if panels.is_empty() {
                    return Err("empty tab stack".into());
                }
                if *active >= panels.len() {
                    return Err(format!("active tab {active} out of range"));
                }
                Ok(())
            }
            Self::Split { ratio, a, b, .. } => {
                if !(*ratio > 0.0 && *ratio < 1.0) {
                    return Err(format!("split ratio {ratio} not in (0, 1)"));
                }
                a.check()?;
                b.check()
            }
        }
    }

    /// Remove `panel`; collapses splits whose side becomes empty. `None` if nothing is left.
    #[must_use]
    pub fn without_panel(self, panel: Panel) -> Option<Self> {
        self.without(panel)
    }

    fn without(self, panel: Panel) -> Option<Self> {
        match self {
            Self::Tabs { mut panels, active } => {
                panels.retain(|p| *p != panel);
                if panels.is_empty() {
                    return None;
                }
                let active = active.min(panels.len() - 1);
                Some(Self::Tabs { panels, active })
            }
            Self::Split { dir, ratio, a, b } => match (a.without(panel), b.without(panel)) {
                (Some(a), Some(b)) => {
                    Some(Self::Split { dir, ratio, a: Box::new(a), b: Box::new(b) })
                }
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            },
        }
    }

    /// Normalize split ratios to deterministic 4-decimal precision for preset comparison.
    pub fn normalize(&mut self) {
        match self {
            Self::Tabs { panels, active } => {
                if !panels.is_empty() {
                    *active = (*active).min(panels.len() - 1);
                }
            }
            Self::Split { ratio, a, b, .. } => {
                let rounded = (*ratio * 10_000.0).round() / 10_000.0;
                *ratio = rounded.clamp(0.05, 0.95);
                a.normalize();
                b.normalize();
            }
        }
    }
}

/// Host monitor work area reported by the windowing backend (`EMAD 12.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorBounds {
    pub index: u32,
    pub origin: [i32; 2],
    pub size: [i32; 2],
    pub is_primary: bool,
}

/// Resolved desktop placement for an `OsWindow` after missing-monitor fallback.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedWindowRect {
    pub monitor_used: u32,
    pub desktop_pos: [f32; 2],
    pub size: [f32; 2],
    pub used_fallback: bool,
}

/// Resolve `[monitor, rect, maximized]` onto actual host monitors, falling back to primary
/// when `monitor` is unavailable so no torn-off or floating window spawns off-screen (`EMAD 12.1`).
#[must_use]
pub fn resolve_monitor_rect(
    monitor: u32,
    rect: [i32; 4],
    maximized: bool,
    monitors: &[MonitorBounds],
) -> ResolvedWindowRect {
    let fallback_default =
        MonitorBounds { index: 0, origin: [0, 0], size: [1920, 1080], is_primary: true };
    let primary = monitors
        .iter()
        .find(|m| m.is_primary)
        .or_else(|| monitors.first())
        .copied()
        .unwrap_or(fallback_default);

    let (target, used_fallback) = match monitors.iter().find(|m| m.index == monitor).copied() {
        Some(m) => (m, false),
        None => (primary, !monitors.is_empty()),
    };

    let mw = target.size[0].max(320);
    let mh = target.size[1].max(240);
    let rw = rect[2].max(320).min(mw);
    let rh = rect[3].max(240).min(mh);

    if maximized && !used_fallback {
        return ResolvedWindowRect {
            monitor_used: target.index,
            desktop_pos: [target.origin[0] as f32, target.origin[1] as f32],
            size: [mw as f32, mh as f32],
            used_fallback,
        };
    }

    let (w, h) = if maximized {
        // Keep floating secondary window manageable when clamped onto primary monitor.
        ((mw as f32 * 0.65).round().max(480.0), (mh as f32 * 0.65).round().max(360.0))
    } else {
        (rw as f32, rh as f32)
    };
    let max_x = (target.origin[0] + mw) as f32 - w;
    let max_y = (target.origin[1] + mh) as f32 - h;
    let rel_x = if used_fallback { (mw as f32 - w) * 0.5 } else { rect[0] as f32 };
    let rel_y = if used_fallback { (mh as f32 - h) * 0.5 } else { rect[1] as f32 };
    let x = (target.origin[0] as f32 + rel_x)
        .clamp(target.origin[0] as f32, max_x.max(target.origin[0] as f32));
    let y = (target.origin[1] as f32 + rel_y)
        .clamp(target.origin[1] as f32, max_y.max(target.origin[1] as f32));

    ResolvedWindowRect {
        monitor_used: target.index,
        desktop_pos: [x, y],
        size: [w, h],
        used_fallback,
    }
}

/// Convert live desktop coordinates back to `(monitor_index, relative_rect)` (`EMAD 12.1`).
#[must_use]
pub fn desktop_rect_to_monitor(
    pos: [f32; 2],
    size: [f32; 2],
    monitors: &[MonitorBounds],
) -> (u32, [i32; 4]) {
    let cx = pos[0] + size[0] * 0.5;
    let cy = pos[1] + size[1] * 0.5;
    let chosen = monitors
        .iter()
        .find(|m| {
            let x0 = m.origin[0] as f32;
            let y0 = m.origin[1] as f32;
            let x1 = x0 + m.size[0] as f32;
            let y1 = y0 + m.size[1] as f32;
            cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1
        })
        .or_else(|| monitors.iter().find(|m| m.is_primary))
        .or_else(|| monitors.first());
    let origin = chosen.map_or([0, 0], |m| m.origin);
    let idx = chosen.map_or(0, |m| m.index);
    (
        idx,
        [
            pos[0].round() as i32 - origin[0],
            pos[1].round() as i32 - origin[1],
            size[0].round().max(320.0) as i32,
            size[1].round().max(240.0) as i32,
        ],
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OsWindow {
    pub title: String,
    /// Monitor index and `[x, y, w, h]` in that monitor's logical pixels.
    pub monitor: u32,
    pub rect: [i32; 4],
    pub maximized: bool,
    pub dock: DockNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLayout {
    pub page: Page,
    /// Dock tree inside the main window for this page.
    pub dock: DockNode,
    /// Torn-off windows shown only while this page is active.
    #[serde(default)]
    pub windows: Vec<OsWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MainWindow {
    pub monitor: u32,
    pub rect: [i32; 4],
    pub maximized: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkspacePreset {
    pub name: String,
    /// Theme file stem in `assets/themes/`.
    pub theme: String,
    /// Keymap file stem in `assets/keymaps/`.
    pub keymap: String,
    pub main: MainWindow,
    pub pages: Vec<PageLayout>,
    /// Windows that stay open on every page.
    #[serde(default)]
    pub floating: Vec<OsWindow>,
}

impl WorkspacePreset {
    /// Load `<workspaces_dir>/<id>.toml` and validate `I-WS-1..3`, falling back to built-in
    /// presets by stem or name. Invalid TOML files are rejected explicitly rather than loaded.
    pub fn load(workspaces_dir: &Path, id: &str) -> Result<Self, String> {
        let path = workspaces_dir.join(format!("{id}.toml"));
        if path.is_file() {
            return Self::load_from_path(&path);
        }
        for (stem, preset) in builtin_presets() {
            if stem == id || preset.name.eq_ignore_ascii_case(id) {
                preset.validate()?;
                return Ok(preset);
            }
        }
        Err(format!("unknown workspace preset '{id}'"))
    }

    /// Load and validate a single preset TOML file at `path`.
    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let preset: Self = toml::from_str(&text).map_err(|e| e.to_string())?;
        preset.validate()?;
        Ok(preset)
    }

    /// Load from `<user_dir>/<id>.toml`, `<builtin_dir>/<id>.toml`, or built-ins. If a user preset
    /// violates `I-WS-1..3` or TOML syntax, return `(default_preset, Some(warning_reason))` (`EMAD 12.1`).
    #[must_use]
    pub fn load_with_user_fallback(
        user_dir: Option<&Path>,
        builtin_dir: Option<&Path>,
        id: &str,
    ) -> (Self, Option<String>) {
        if let Some(udir) = user_dir {
            let path = udir.join(format!("{id}.toml"));
            if path.is_file() {
                match Self::load_from_path(&path) {
                    Ok(p) => return (p, None),
                    Err(reason) => {
                        let fallback = base("Umbra Default", "umbra-dark");
                        return (
                            fallback,
                            Some(format!(
                                "Rejected invalid preset '{}': {reason}; fell back to Umbra Default",
                                path.display()
                            )),
                        );
                    }
                }
            }
        }
        if let Some(bdir) = builtin_dir {
            match Self::load(bdir, id) {
                Ok(p) => return (p, None),
                Err(reason) => {
                    return (
                        base("Umbra Default", "umbra-dark"),
                        Some(format!(
                            "Preset '{id}' unavailable ({reason}); fell back to Umbra Default"
                        )),
                    );
                }
            }
        }
        for (stem, preset) in builtin_presets() {
            if stem == id || preset.name.eq_ignore_ascii_case(id) {
                return (preset, None);
            }
        }
        (
            base("Umbra Default", "umbra-dark"),
            Some(format!("Unknown preset '{id}'; fell back to Umbra Default")),
        )
    }

    /// Canonicalize page order, window sorting, and split ratios for deterministic comparison.
    pub fn normalize(&mut self) {
        self.theme = slugify_preset_name(&self.theme);
        self.pages.sort_by_key(|l| page_sort_key(l.page));
        for l in &mut self.pages {
            l.dock.normalize();
            for w in &mut l.windows {
                w.dock.normalize();
            }
            l.windows.sort_by(|a, b| {
                a.title
                    .cmp(&b.title)
                    .then_with(|| a.monitor.cmp(&b.monitor))
                    .then_with(|| a.rect.cmp(&b.rect))
            });
        }
        for w in &mut self.floating {
            w.dock.normalize();
        }
        self.floating.sort_by(|a, b| {
            a.title
                .cmp(&b.title)
                .then_with(|| a.monitor.cmp(&b.monitor))
                .then_with(|| a.rect.cmp(&b.rect))
        });
    }

    /// Return a normalized clone for comparison (`VG-UI-003`).
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut copy = self.clone();
        copy.normalize();
        copy
    }

    /// Serialize `self` cleanly to formatted TOML.
    pub fn to_toml_string(&self) -> Result<String, String> {
        let body = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        Ok(format!("# DSD Umbra workspace preset.\n\n{body}"))
    }

    /// Validate `self` and save as formatted TOML to `path`.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let content = self.to_toml_string()?;
        std::fs::write(path, content).map_err(|e| e.to_string())
    }

    #[must_use]
    pub fn layout(&self, page: Page) -> Option<&PageLayout> {
        self.pages.iter().find(|l| l.page == page)
    }

    /// Panels visible while `page` is active (main dock, page windows, floating windows).
    #[must_use]
    pub fn visible_panels(&self, page: Page) -> Vec<Panel> {
        let mut v = Vec::new();
        if let Some(l) = self.layout(page) {
            v.extend(l.dock.panels());
            for w in &l.windows {
                v.extend(w.dock.panels());
            }
        }
        for w in &self.floating {
            v.extend(w.dock.panels());
        }
        v
    }

    /// Check invariants I-WS-1..3; the error names the first violation.
    pub fn validate(&self) -> Result<(), String> {
        for page in Page::ALL {
            let n = self.pages.iter().filter(|l| l.page == page).count();
            if n != 1 {
                return Err(format!("page {page:?} has {n} layouts (I-WS-1)"));
            }
            let mut seen = Vec::new();
            for p in self.visible_panels(page) {
                if seen.contains(&p) {
                    return Err(format!("panel {p:?} shown twice on page {page:?} (I-WS-2)"));
                }
                seen.push(p);
            }
        }
        for l in &self.pages {
            l.dock.check().map_err(|e| format!("{:?} main dock: {e} (I-WS-3)", l.page))?;
            for w in &l.windows {
                w.dock.check().map_err(|e| format!("window '{}': {e} (I-WS-3)", w.title))?;
            }
        }
        for w in &self.floating {
            w.dock.check().map_err(|e| format!("floating window '{}': {e} (I-WS-3)", w.title))?;
        }
        Ok(())
    }

    /// Tear `panel` off into a new OS window. `page = Some(p)`: the window belongs to
    /// page `p` only. `page = None`: the window floats on every page and the panel is
    /// removed from every page layout. Empty windows left behind are closed. The main
    /// dock of a page always keeps at least one panel.
    pub fn tear_off(&mut self, page: Option<Page>, panel: Panel, rect: [i32; 4], monitor: u32) {
        let window = OsWindow {
            title: format!("{panel:?}"),
            monitor,
            rect,
            maximized: false,
            dock: DockNode::tabs(&[panel]),
        };
        strip(&mut self.floating, panel);
        for l in &mut self.pages {
            if page.is_some_and(|p| p != l.page) {
                continue;
            }
            if let Some(d) = l.dock.clone().without(panel) {
                l.dock = d;
            }
            strip(&mut l.windows, panel);
        }
        match page {
            Some(p) => {
                if let Some(l) = self.pages.iter_mut().find(|l| l.page == p) {
                    l.windows.push(window);
                }
            }
            None => self.floating.push(window),
        }
    }
}

fn strip(windows: &mut Vec<OsWindow>, panel: Panel) {
    let old = std::mem::take(windows);
    *windows = old
        .into_iter()
        .filter_map(|w| {
            let dock = w.dock.clone().without(panel)?;
            Some(OsWindow { dock, ..w })
        })
        .collect();
}

/// Default dock tree per page, modelled on the DaVinci Resolve page layouts.
fn default_dock(page: Page) -> DockNode {
    use DockNode as D;
    use Panel::*;
    match page {
        // Regions measured on Resolve 21.1.1 at 1920x1080 (UI_TOKENS 8.4, M3-00d):
        // storage and viewer share the top half, the pool fills the bottom, metadata takes the
        // full-height right column.
        Page::Media => D::hsplit(
            0.78,
            D::vsplit(
                0.5,
                D::hsplit(0.5, D::tabs(&[MediaStorage]), D::tabs(&[SourceViewer])),
                D::tabs(&[MediaPool]),
            ),
            D::tabs(&[Metadata, AudioMeters]),
        ),
        // Cut page measured on Resolve 21.1.1 (M3-16): pool and viewer share the top half, the
        // dual timeline spans the bottom. Source and timeline viewer are tabs of Resolve's single
        // Cut viewer.
        Page::Cut => D::vsplit(
            0.5,
            D::hsplit(
                0.5,
                D::tabs(&[MediaPool, SyncBin, EffectsLibrary, Inspector]),
                D::tabs(&[SourceViewer, TimelineViewer]),
            ),
            D::tabs(&[CutTimeline]),
        ),
        // Photo page measured on Resolve 21.1.1 (M3-17, `resolve21-detail/c01_photo_default`):
        // viewer and Inspector over the album strip.
        Page::Photo => D::vsplit(
            0.843,
            D::hsplit(0.673, D::tabs(&[PhotoViewer]), D::tabs(&[PhotoInspector])),
            D::tabs(&[PhotoAlbum]),
        ),
        // Media Pool full height on the left, dual viewers over the timeline (Resolve default).
        // Inspector and meters are closed by default in Resolve; Umbra keeps them as tabs.
        Page::Edit => D::hsplit(
            0.24,
            D::tabs(&[MediaPool, EffectsLibrary, Inspector]),
            D::vsplit(
                0.505,
                D::hsplit(0.5, D::tabs(&[SourceViewer]), D::tabs(&[TimelineViewer])),
                D::tabs(&[Timeline, AudioMeters]),
            ),
        ),
        Page::Composite => D::vsplit(
            0.54,
            D::hsplit(
                0.76,
                D::hsplit(0.5, D::tabs(&[CompViewerA]), D::tabs(&[CompViewerB])),
                D::tabs(&[CompInspector]),
            ),
            D::hsplit(
                0.18,
                D::tabs(&[EffectsLibrary]),
                D::tabs(&[CompNodeEditor, GraphEditor, Keyframes]),
            ),
        ),
        Page::Stage => D::vsplit(
            0.64,
            D::hsplit(
                0.18,
                D::tabs(&[StageOutliner]),
                D::hsplit(
                    0.74,
                    D::hsplit(
                        0.62,
                        D::tabs(&[StageCamera]),
                        D::vsplit(0.5, D::tabs(&[StageTop]), D::tabs(&[StageSide])),
                    ),
                    D::tabs(&[Inspector, EffectsLibrary]),
                ),
            ),
            D::tabs(&[StageTimeline, GraphEditor]),
        ),
        Page::Color => D::vsplit(
            0.56,
            D::hsplit(
                0.2,
                D::tabs(&[Gallery, LutBrowser]),
                D::hsplit(0.6, D::tabs(&[ColorViewer]), D::tabs(&[NodeGraph])),
            ),
            D::vsplit(
                0.22,
                D::tabs(&[ClipStrip]),
                D::hsplit(
                    0.72,
                    D::hsplit(0.7, D::tabs(&[ColorPalettes]), D::tabs(&[Keyframes])),
                    D::tabs(&[Scopes]),
                ),
            ),
        ),
        Page::Audio => D::hsplit(
            0.72,
            D::tabs(&[AudioTimeline]),
            D::vsplit(0.7, D::tabs(&[Mixer, Inspector]), D::tabs(&[AudioMeters, LoudnessMeter])),
        ),
        Page::Deliver => D::vsplit(
            0.6,
            D::hsplit(
                0.26,
                D::tabs(&[RenderSettings]),
                D::hsplit(0.72, D::tabs(&[TimelineViewer]), D::tabs(&[RenderQueue])),
            ),
            D::tabs(&[Timeline]),
        ),
    }
}

fn base(name: &str, theme: &str) -> WorkspacePreset {
    WorkspacePreset {
        name: name.into(),
        theme: theme.into(),
        keymap: "davinci".into(),
        main: MainWindow { monitor: 0, rect: [0, 0, 1920, 1080], maximized: true },
        pages: Page::ALL
            .iter()
            .map(|&page| PageLayout { page, dock: default_dock(page), windows: Vec::new() })
            .collect(),
        floating: Vec::new(),
    }
}

/// Default user presets folder `<data>/workspaces/` (`EMAD 12.1`).
#[must_use]
pub fn default_user_workspaces_dir() -> PathBuf {
    crate::commands::default_user_data_dir().join("workspaces")
}

/// Convert a human workspace name into a filesystem-safe stem (`"My Preset"` -> `"my-preset"`).
#[must_use]
pub fn slugify_preset_name(name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() { "custom-workspace".to_owned() } else { trimmed.to_owned() }
}

/// Discover available workspace presets (`(stem, name, is_builtin)`).
#[must_use]
pub fn list_available_presets(user_dir: Option<&Path>) -> Vec<(String, String, bool)> {
    let mut list: Vec<(String, String, bool)> =
        builtin_presets().into_iter().map(|(stem, p)| (stem.to_owned(), p.name, true)).collect();
    if let Some(dir) = user_dir
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        let mut custom = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && !list.iter().any(|(b, _, _)| b == stem)
                && let Ok(preset) = WorkspacePreset::load_from_path(&path)
            {
                custom.push((stem.to_owned(), preset.name, false));
            }
        }
        custom.sort_by(|a, b| a.1.cmp(&b.1));
        list.extend(custom);
    }
    list
}

/// Position of `page` in [`Page::ALL`].
fn page_sort_key(page: Page) -> usize {
    Page::ALL.iter().position(|p| *p == page).unwrap_or(0)
}

/// Built-in presets shipped in `assets/workspaces/` as `(file stem, preset)`.
#[must_use]
pub fn builtin_presets() -> Vec<(&'static str, WorkspacePreset)> {
    let default = base("Umbra Default", "umbra-dark");

    let mut dual = base("Dual Monitor Grading", "umbra-dark");
    dual.tear_off(None, Panel::Scopes, [0, 0, 1920, 1080], 1);
    for w in &mut dual.floating {
        w.maximized = true;
        w.title = "Scopes".into();
    }

    let mut stage = base("Stage Animator", "umbra-dark");
    stage.tear_off(Some(Page::Stage), Panel::GraphEditor, [0, 0, 1920, 540], 1);
    stage.tear_off(Some(Page::Stage), Panel::StageTop, [0, 540, 1920, 540], 1);

    let mut compact = base("Compact Laptop", "umbra-dark-compact");
    compact.main.rect = [0, 0, 1366, 768];

    vec![
        ("umbra-default", default),
        ("dual-monitor-grading", dual),
        ("stage-animator", stage),
        ("compact-laptop", compact),
    ]
}

/// Panel rectangles of a dock tree laid out in `rect` (`[x0, y0, x1, y1]`), ignoring splitter
/// widths. Used by the layout PAR test (UI_TOKENS 8.4); tab stacks report their first panel.
#[must_use]
pub fn dock_regions(node: &DockNode, rect: [f32; 4]) -> Vec<(Panel, [f32; 4])> {
    match node {
        DockNode::Tabs { panels, active } => panels
            .get(*active)
            .or_else(|| panels.first())
            .map(|p| vec![(*p, rect)])
            .unwrap_or_default(),
        DockNode::Split { dir, ratio, a, b } => {
            let [x0, y0, x1, y1] = rect;
            let (ra, rb) = match dir {
                Split::Horizontal => {
                    let xm = x0 + (x1 - x0) * ratio;
                    ([x0, y0, xm, y1], [xm, y0, x1, y1])
                }
                Split::Vertical => {
                    let ym = y0 + (y1 - y0) * ratio;
                    ([x0, y0, x1, ym], [x0, ym, x1, y1])
                }
            };
            let mut v = dock_regions(a, ra);
            v.extend(dock_regions(b, rb));
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_are_valid_and_cover_default_panels() {
        for (stem, p) in builtin_presets() {
            assert_eq!(p.validate(), Ok(()), "{stem}");
            for page in Page::ALL {
                let visible = p.visible_panels(page);
                for want in page.default_panels() {
                    assert!(visible.contains(want), "{stem}: {page:?} is missing {want:?}");
                }
            }
        }
    }

    #[test]
    fn tear_off_to_floating_removes_from_every_page() {
        let mut p = base("t", "umbra-dark");
        p.tear_off(None, Panel::Inspector, [0, 0, 800, 600], 1);
        assert_eq!(p.validate(), Ok(()));
        for l in &p.pages {
            assert!(!l.dock.panels().contains(&Panel::Inspector));
        }
        assert_eq!(p.floating.len(), 1);
        // Re-tearing the same panel moves it, never duplicates it.
        p.tear_off(Some(Page::Edit), Panel::Inspector, [0, 0, 800, 600], 0);
        assert!(p.floating.is_empty());
        assert_eq!(p.validate(), Ok(()));
    }

    #[test]
    fn duplicate_panel_is_rejected() {
        let mut p = base("t", "umbra-dark");
        p.floating.push(OsWindow {
            title: "dup".into(),
            monitor: 1,
            rect: [0, 0, 100, 100],
            maximized: false,
            dock: DockNode::tabs(&[Panel::Timeline]),
        });
        assert!(p.validate().is_err_and(|e| e.contains("I-WS-2")));
    }

    /// Gate VG-UI-002: `assets/workspaces/*.toml` must equal `builtin_presets()`.
    /// Regenerate with `UMBRA_BLESS=1 cargo test -p umbra-ui`.
    #[test]
    fn asset_files_match_builtins() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/workspaces");
        let bless = std::env::var_os("UMBRA_BLESS").is_some();
        for (stem, preset) in builtin_presets() {
            let path = dir.join(format!("{stem}.toml"));
            if bless {
                let body = toml::to_string_pretty(&preset)?;
                let header = "# DSD Umbra built-in workspace preset. Generated from\n\
                              # crates/umbra-ui/src/workspace.rs (builtin_presets); do not edit by hand.\n\n";
                std::fs::write(&path, format!("{header}{body}"))?;
            }
            let text = std::fs::read_to_string(&path)?;
            let parsed: WorkspacePreset = toml::from_str(&text)?;
            assert_eq!(parsed, preset, "{} is stale; run with UMBRA_BLESS=1", path.display());
        }
        Ok(())
    }

    #[test]
    fn missing_monitor_falls_back_to_primary_inside_bounds() {
        let single =
            [MonitorBounds { index: 0, origin: [0, 0], size: [1920, 1080], is_primary: true }];
        let resolved = resolve_monitor_rect(1, [0, 0, 1920, 1080], true, &single);
        assert!(resolved.used_fallback);
        assert_eq!(resolved.monitor_used, 0);
        assert!(resolved.desktop_pos[0] >= 0.0 && resolved.desktop_pos[1] >= 0.0);
        assert!(resolved.desktop_pos[0] + resolved.size[0] <= 1920.0);
        assert!(resolved.desktop_pos[1] + resolved.size[1] <= 1080.0);
    }

    #[test]
    fn invalid_user_preset_is_rejected_with_invariant_and_falls_back()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp_dir = std::env::temp_dir().join("umbra_test_ws_fallback");
        std::fs::create_dir_all(&tmp_dir)?;
        let mut bad = base("Broken", "umbra-dark");
        bad.floating.push(OsWindow {
            title: "Dup".into(),
            monitor: 0,
            rect: [0, 0, 640, 480],
            maximized: false,
            dock: DockNode::tabs(&[Panel::Timeline]),
        });
        std::fs::write(tmp_dir.join("broken.toml"), toml::to_string_pretty(&bad)?)?;

        let (loaded, err_msg) =
            WorkspacePreset::load_with_user_fallback(Some(&tmp_dir), None, "broken");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        assert_eq!(loaded.name, "Umbra Default");
        assert!(err_msg.is_some_and(|m| m.contains("I-WS-2")));
        Ok(())
    }

    #[test]
    fn normalize_and_save_reload_roundtrip_all_builtins() -> Result<(), Box<dyn std::error::Error>>
    {
        let tmp = std::env::temp_dir().join("umbra_test_ws_roundtrip.toml");
        for (_stem, preset) in builtin_presets() {
            let expected = preset.normalized();
            expected.save(&tmp)?;
            let reloaded = WorkspacePreset::load_from_path(&tmp)?.normalized();
            assert_eq!(expected.to_toml_string()?, reloaded.to_toml_string()?);
            assert_eq!(expected, reloaded);
        }
        let _ = std::fs::remove_file(&tmp);
        Ok(())
    }

    /// M3-00d Accept: layout PAR of the Media and Edit pages within 5 % of the window
    /// (UI_TOKENS 8.4). Resolve rectangles were measured on Resolve 21.1.1 screenshots
    /// (`resolve21-survey/10_media_page_empty.png`, `40_edit_page.png`, 1920x1032 client area:
    /// dock area y 66..985); Umbra's dock area at 1920x1080 is y 70..1030 (menu, toolbar and page
    /// bar heights of the umbra-dark theme). Values are fractions of the window.
    #[test]
    fn layout_par_media_edit_and_cut_within_five_percent() {
        let resolve: &[(Page, Panel, [f32; 4])] = &[
            (Page::Media, Panel::MediaStorage, [0.0, 66.0, 750.0, 525.0]),
            (Page::Media, Panel::SourceViewer, [750.0, 66.0, 1500.0, 525.0]),
            (Page::Media, Panel::MediaPool, [0.0, 527.0, 1500.0, 985.0]),
            (Page::Media, Panel::Metadata, [1500.0, 66.0, 1920.0, 985.0]),
            (Page::Edit, Panel::MediaPool, [0.0, 66.0, 460.0, 985.0]),
            (Page::Edit, Panel::SourceViewer, [460.0, 66.0, 1190.0, 530.0]),
            (Page::Edit, Panel::TimelineViewer, [1190.0, 66.0, 1920.0, 530.0]),
            (Page::Edit, Panel::Timeline, [460.0, 530.0, 1920.0, 985.0]),
            // Cut page, screenshot 30_cut_page (M3-16).
            (Page::Cut, Panel::MediaPool, [0.0, 66.0, 960.0, 525.0]),
            (Page::Cut, Panel::SourceViewer, [962.0, 66.0, 1920.0, 525.0]),
            (Page::Cut, Panel::CutTimeline, [0.0, 525.0, 1920.0, 985.0]),
        ];
        // Photo page, `resolve21-detail/c01_photo_default.png` (2560x1504, scaled to 1920x1032).
        let photo: Vec<(Page, Panel, [f32; 4])> = [
            (Panel::PhotoViewer, [8.0, 127.0, 1724.0, 1224.0]),
            (Panel::PhotoInspector, [1724.0, 127.0, 2560.0, 1224.0]),
            (Panel::PhotoAlbum, [8.0, 1224.0, 2560.0, 1443.0]),
        ]
        .into_iter()
        .map(|(p, r)| {
            (
                Page::Photo,
                p,
                [r[0] * 0.75, r[1] * 1032.0 / 1504.0, r[2] * 0.75, r[3] * 1032.0 / 1504.0],
            )
        })
        .collect();
        let (rw, rh) = (1920.0_f32, 1032.0_f32);
        let (uw, uh) = (1920.0_f32, 1080.0_f32);
        for &(page, panel, r) in resolve.iter().chain(&photo) {
            let regions = dock_regions(&default_dock(page), [0.0, 70.0, uw, 1030.0]);
            let u = regions
                .iter()
                .find(|(p, _)| *p == panel)
                .map(|(_, rect)| *rect)
                .unwrap_or([f32::NAN; 4]);
            let diffs = [
                (u[0] / uw - r[0] / rw).abs(),
                (u[1] / uh - r[1] / rh).abs(),
                (u[2] / uw - r[2] / rw).abs(),
                (u[3] / uh - r[3] / rh).abs(),
            ];
            let worst = diffs.iter().copied().fold(0.0_f32, f32::max);
            assert!(
                worst <= 0.05,
                "{page:?} {panel:?}: Umbra {u:?} vs Resolve {r:?}, worst edge {:.1} %",
                worst * 100.0
            );
        }
    }
}
