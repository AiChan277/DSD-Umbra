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
    /// Load `<workspaces_dir>/<id>.toml`, falling back to built-in presets by stem or name.
    pub fn load(workspaces_dir: &std::path::Path, id: &str) -> Result<Self, String> {
        let path = workspaces_dir.join(format!("{id}.toml"));
        if path.is_file() {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            return toml::from_str(&text).map_err(|e| e.to_string());
        }
        for (stem, preset) in builtin_presets() {
            if stem == id || preset.name.eq_ignore_ascii_case(id) {
                return Ok(preset);
            }
        }
        Err(format!("unknown workspace preset '{id}'"))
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
        Page::Media => D::vsplit(
            0.6,
            D::hsplit(
                0.22,
                D::tabs(&[MediaStorage]),
                D::hsplit(0.68, D::tabs(&[SourceViewer]), D::tabs(&[Metadata, AudioMeters])),
            ),
            D::tabs(&[MediaPool]),
        ),
        Page::Edit => D::vsplit(
            0.52,
            D::hsplit(
                0.24,
                D::tabs(&[MediaPool, EffectsLibrary]),
                D::hsplit(
                    0.5,
                    D::tabs(&[SourceViewer]),
                    D::hsplit(0.66, D::tabs(&[TimelineViewer]), D::tabs(&[Inspector])),
                ),
            ),
            D::hsplit(0.94, D::tabs(&[Timeline]), D::tabs(&[AudioMeters])),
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
}
