//! Project Manager window (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.5, task M3-00a).
//!
//! Behaviour follows the Resolve 21.1.1 Project Manager; layout and visuals are Umbra's own
//! (`UI_TOKENS.md` UI-M7). Every user gesture becomes a [`PmAction`] applied by
//! [`ProjectManagerState::apply`], so a script of actions drives exactly what the mouse does and
//! the window is testable headless.

use dear_imgui_rs::{Condition, InputTextFlags, Ui, WindowFlags};
use std::path::{Path, PathBuf};
use umbra_core::CoreResult;
use umbra_core::library::{ARCHIVE_EXTENSION, LibraryEntry, ProjectLibrary, SortKey};
use umbra_core::project::Project;

/// Grid of project cards or a list with columns (§2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PmViewMode {
    #[default]
    Grid,
    List,
}

/// One user gesture in the Project Manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PmAction {
    Select(String),
    CreateProject(String),
    Open(String),
    Rename { key: String, name: String },
    SetNotes { key: String, notes: String },
    MoveToTrash(String),
    Restore(String),
    Export { key: String, dest: PathBuf },
    Import(PathBuf),
    SetSearch(String),
    SetSort { key: SortKey, descending: bool },
    SetView(PmViewMode),
    ShowTrash(bool),
}

/// Result of a successful [`PmAction`].
#[derive(Debug, Clone, PartialEq)]
pub enum PmOutcome {
    Done,
    /// A new entry was added (create or import); the key is selected.
    Added(String),
    /// A project was loaded; the shell takes it and closes the window.
    Opened {
        key: String,
        project: Box<Project>,
    },
}

/// Headless state of the Project Manager window.
#[derive(Debug, Clone, Default)]
pub struct ProjectManagerState {
    pub view: PmViewMode,
    pub sort: SortKey,
    pub descending: bool,
    pub search: String,
    pub selected: Option<String>,
    pub show_trash: bool,
    /// Last error or confirmation shown in the status line, `(text, is_error)`.
    pub status: Option<(String, bool)>,
    new_name: String,
    new_dialog_open: bool,
    rename_buffer: String,
    rename_dialog_open: bool,
    import_path: String,
    import_dialog_open: bool,
    export_dir: Option<PathBuf>,
}

impl ProjectManagerState {
    /// Folder used for archive exports when no destination is typed (`<data>/exports`).
    pub fn set_export_dir(&mut self, dir: PathBuf) {
        self.export_dir = Some(dir);
    }

    /// Show the New Project dialog (File > New Project, `app.new_project`).
    pub fn open_new_project_dialog(&mut self) {
        self.new_name.clear();
        self.new_dialog_open = true;
    }

    /// Whether the New Project dialog is showing.
    #[must_use]
    pub fn new_project_dialog_open(&self) -> bool {
        self.new_dialog_open
    }

    /// Default archive path for an entry: `<export dir>/<name>.umbraproj`.
    #[must_use]
    pub fn default_export_path(&self, lib: &ProjectLibrary, entry: &LibraryEntry) -> PathBuf {
        let dir = self.export_dir.clone().unwrap_or_else(|| lib.root().join("exports"));
        let safe: String = entry
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
            .collect();
        dir.join(format!("{safe}.{ARCHIVE_EXTENSION}"))
    }

    /// Entries the window shows with the current search, sort and trash filter.
    #[must_use]
    pub fn visible<'a>(&self, lib: &'a ProjectLibrary) -> Vec<&'a LibraryEntry> {
        if self.show_trash {
            lib.trashed()
        } else {
            lib.list(&self.search, self.sort, self.descending)
        }
    }

    /// Apply one gesture. Errors leave the library unchanged and are also put in `status`.
    pub fn apply(&mut self, lib: &mut ProjectLibrary, action: PmAction) -> CoreResult<PmOutcome> {
        let result = self.apply_inner(lib, action);
        match &result {
            Ok(PmOutcome::Opened { project, .. }) => {
                self.status = Some((format!("Opened \"{}\"", project.name), false));
            }
            Ok(_) => {}
            Err(e) => self.status = Some((e.to_string(), true)),
        }
        result
    }

    fn apply_inner(&mut self, lib: &mut ProjectLibrary, action: PmAction) -> CoreResult<PmOutcome> {
        match action {
            PmAction::Select(key) => {
                lib.entry(&key)?;
                self.selected = Some(key);
                Ok(PmOutcome::Done)
            }
            PmAction::CreateProject(name) => {
                let key = lib.create(&name)?;
                self.selected = Some(key.clone());
                Ok(PmOutcome::Added(key))
            }
            PmAction::Open(key) => {
                let project = lib.open_project(&key)?;
                self.selected = Some(key.clone());
                Ok(PmOutcome::Opened { key, project: Box::new(project) })
            }
            PmAction::Rename { key, name } => lib.rename(&key, &name).map(|()| PmOutcome::Done),
            PmAction::SetNotes { key, notes } => {
                lib.set_notes(&key, &notes).map(|()| PmOutcome::Done)
            }
            PmAction::MoveToTrash(key) => {
                lib.move_to_trash(&key)?;
                if self.selected.as_deref() == Some(key.as_str()) {
                    self.selected = None;
                }
                Ok(PmOutcome::Done)
            }
            PmAction::Restore(key) => lib.restore(&key).map(|()| PmOutcome::Done),
            PmAction::Export { key, dest } => {
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                lib.export_archive(&key, &dest)?;
                self.status = Some((format!("Exported to {}", dest.display()), false));
                Ok(PmOutcome::Done)
            }
            PmAction::Import(src) => {
                let key = lib.import_archive(&src)?;
                self.selected = Some(key.clone());
                Ok(PmOutcome::Added(key))
            }
            PmAction::SetSearch(s) => {
                self.search = s;
                Ok(PmOutcome::Done)
            }
            PmAction::SetSort { key, descending } => {
                self.sort = key;
                self.descending = descending;
                Ok(PmOutcome::Done)
            }
            PmAction::SetView(v) => {
                self.view = v;
                Ok(PmOutcome::Done)
            }
            PmAction::ShowTrash(on) => {
                self.show_trash = on;
                self.selected = None;
                Ok(PmOutcome::Done)
            }
        }
    }

    /// Draw the window and return the gestures of this frame. `can_close` is false while no
    /// project is loaded (§2.5); `open` is cleared when the user closes the window.
    pub fn draw(
        &mut self,
        ui: &Ui,
        lib: &ProjectLibrary,
        dpi: f32,
        can_close: bool,
        open: &mut bool,
    ) -> Vec<PmAction> {
        let mut actions = Vec::new();
        let display = ui.io().display_size();
        let size = [(display[0] * 0.8).max(640.0 * dpi), (display[1] * 0.8).max(420.0 * dpi)];
        let mut window = ui
            .window("Project Manager###umbra_project_manager")
            .size(size, Condition::Appearing)
            .position(
                [(display[0] - size[0]) * 0.5, (display[1] - size[1]) * 0.5],
                Condition::Appearing,
            )
            .flags(WindowFlags::NO_COLLAPSE | WindowFlags::NO_DOCKING);
        let mut keep = true;
        if can_close {
            window = window.opened(&mut keep);
        }
        window.build(|| {
            self.draw_toolbar(ui, &mut actions);
            ui.separator();
            let entries = self.visible(lib);
            let footer_h = ui.frame_height_with_spacing() * 2.2;
            ui.child_window("##pm_items").size([0.0, -footer_h]).build(|| {
                if entries.is_empty() {
                    ui.text_disabled(if self.show_trash {
                        "The trash is empty."
                    } else if self.search.is_empty() {
                        "No projects yet. Choose New Project to create one."
                    } else {
                        "No project matches the search."
                    });
                }
                match self.view {
                    PmViewMode::Grid => self.draw_grid(ui, &entries, dpi, &mut actions),
                    PmViewMode::List => self.draw_list(ui, &entries, &mut actions),
                }
            });
            ui.separator();
            self.draw_footer(ui, lib, &mut actions);
            self.draw_dialogs(ui, lib, &mut actions);
        });
        if can_close && !keep {
            *open = false;
        }
        actions
    }

    fn draw_toolbar(&mut self, ui: &Ui, actions: &mut Vec<PmAction>) {
        if ui.radio_button("Grid", self.view == PmViewMode::Grid) {
            actions.push(PmAction::SetView(PmViewMode::Grid));
        }
        ui.same_line();
        if ui.radio_button("List", self.view == PmViewMode::List) {
            actions.push(PmAction::SetView(PmViewMode::List));
        }
        ui.same_line();
        ui.text("Sort");
        ui.same_line();
        for (label, key) in [
            ("Name", SortKey::Name),
            ("Modified", SortKey::Modified),
            ("Created", SortKey::Created),
        ] {
            if ui.radio_button(label, self.sort == key) {
                actions.push(PmAction::SetSort { key, descending: self.descending });
            }
            ui.same_line();
        }
        let mut desc = self.descending;
        if ui.checkbox("Descending", &mut desc) {
            actions.push(PmAction::SetSort { key: self.sort, descending: desc });
        }
        ui.same_line();
        let mut trash = self.show_trash;
        if ui.checkbox("Trash", &mut trash) {
            actions.push(PmAction::ShowTrash(trash));
        }
        ui.same_line();
        ui.set_next_item_width(220.0);
        let mut search = self.search.clone();
        if ui.input_text("##pm_search", &mut search).hint("Search projects").build() {
            actions.push(PmAction::SetSearch(search));
        }
    }

    fn draw_grid(&self, ui: &Ui, entries: &[&LibraryEntry], dpi: f32, actions: &mut Vec<PmAction>) {
        let card = [180.0 * dpi, 120.0 * dpi];
        let avail = ui.content_region_avail()[0];
        let spacing = ui.clone_style().item_spacing()[0];
        let per_row = ((avail + spacing) / (card[0] + spacing)).floor().max(1.0) as usize;
        for (i, e) in entries.iter().enumerate() {
            if i % per_row != 0 {
                ui.same_line();
            }
            let selected = self.selected.as_deref() == Some(e.key.as_str());
            let label = format!(
                "{}\n{}x{}  {} fps\n{} timeline(s)##card_{}",
                e.name,
                e.width,
                e.height,
                e.frame_rate_label(),
                e.timeline_count,
                e.key
            );
            if ui.selectable_config(&label).selected(selected).size(card).build() {
                actions.push(PmAction::Select(e.key.clone()));
            }
            if ui.is_item_hovered() && ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left)
            {
                actions.push(if self.show_trash {
                    PmAction::Restore(e.key.clone())
                } else {
                    PmAction::Open(e.key.clone())
                });
            }
        }
    }

    fn draw_list(&self, ui: &Ui, entries: &[&LibraryEntry], actions: &mut Vec<PmAction>) {
        let cols =
            ["Name", "Modified", "Timelines", "Resolution", "Frame rate", "Created", "Notes"];
        if let Some(_t) = ui.begin_table("##pm_list", cols.len()) {
            for h in cols {
                ui.table_setup_column(h, dear_imgui_rs::TableColumnFlags::NONE, None);
            }
            ui.table_headers_row();
            for e in entries {
                ui.table_next_row();
                ui.table_next_column();
                let selected = self.selected.as_deref() == Some(e.key.as_str());
                if ui
                    .selectable_config(format!("{}##row_{}", e.name, e.key))
                    .selected(selected)
                    .build()
                {
                    actions.push(PmAction::Select(e.key.clone()));
                }
                if ui.is_item_hovered()
                    && ui.is_mouse_double_clicked(dear_imgui_rs::MouseButton::Left)
                    && !self.show_trash
                {
                    actions.push(PmAction::Open(e.key.clone()));
                }
                ui.table_next_column();
                ui.text(format_unix_date(e.modified_unix));
                ui.table_next_column();
                ui.text(e.timeline_count.to_string());
                ui.table_next_column();
                ui.text(format!("{}x{}", e.width, e.height));
                ui.table_next_column();
                ui.text(e.frame_rate_label());
                ui.table_next_column();
                ui.text(format_unix_date(e.created_unix));
                ui.table_next_column();
                ui.text(&e.notes);
            }
        }
    }

    fn draw_footer(&mut self, ui: &Ui, lib: &ProjectLibrary, actions: &mut Vec<PmAction>) {
        let sel = self.selected.clone();
        let sel_entry = sel.as_deref().and_then(|k| lib.entry(k).ok());
        if ui.button("Import") {
            self.import_dialog_open = true;
        }
        ui.same_line();
        if ui.button("Export")
            && let Some(e) = sel_entry
        {
            actions.push(PmAction::Export {
                key: e.key.clone(),
                dest: self.default_export_path(lib, e),
            });
        }
        ui.same_line();
        if self.show_trash {
            if ui.button("Restore")
                && let Some(k) = &sel
            {
                actions.push(PmAction::Restore(k.clone()));
            }
        } else {
            if ui.button("Rename")
                && let Some(e) = sel_entry
            {
                self.rename_buffer.clone_from(&e.name);
                self.rename_dialog_open = true;
            }
            ui.same_line();
            if ui.button("Move to Trash")
                && let Some(k) = &sel
            {
                actions.push(PmAction::MoveToTrash(k.clone()));
            }
            ui.same_line();
            if ui.button("New Project") {
                self.open_new_project_dialog();
            }
            ui.same_line();
            if ui.button("Open")
                && let Some(k) = &sel
            {
                actions.push(PmAction::Open(k.clone()));
            }
        }
        if let Some((text, is_err)) = &self.status {
            if *is_err {
                ui.text_colored([0.95, 0.45, 0.4, 1.0], text);
            } else {
                ui.text_disabled(text);
            }
        }
    }

    fn draw_dialogs(&mut self, ui: &Ui, _lib: &ProjectLibrary, actions: &mut Vec<PmAction>) {
        if self.new_dialog_open {
            let mut open = true;
            ui.window("New Project###pm_new")
                .opened(&mut open)
                .flags(WindowFlags::ALWAYS_AUTO_RESIZE | WindowFlags::NO_DOCKING)
                .build(|| {
                    let enter = ui
                        .input_text("Project name", &mut self.new_name)
                        .flags(InputTextFlags::ENTER_RETURNS_TRUE)
                        .build();
                    if ui.button("Create") || enter {
                        actions.push(PmAction::CreateProject(self.new_name.clone()));
                        self.new_dialog_open = false;
                    }
                });
            self.new_dialog_open &= open;
        }
        if self.rename_dialog_open {
            let mut open = true;
            ui.window("Rename Project###pm_rename")
                .opened(&mut open)
                .flags(WindowFlags::ALWAYS_AUTO_RESIZE | WindowFlags::NO_DOCKING)
                .build(|| {
                    let enter = ui
                        .input_text("New name", &mut self.rename_buffer)
                        .flags(InputTextFlags::ENTER_RETURNS_TRUE)
                        .build();
                    if ui.button("Rename") || enter {
                        if let Some(k) = &self.selected {
                            actions.push(PmAction::Rename {
                                key: k.clone(),
                                name: self.rename_buffer.clone(),
                            });
                        }
                        self.rename_dialog_open = false;
                    }
                });
            self.rename_dialog_open &= open;
        }
        if self.import_dialog_open {
            let mut open = true;
            ui.window("Import Project###pm_import")
                .opened(&mut open)
                .flags(WindowFlags::ALWAYS_AUTO_RESIZE | WindowFlags::NO_DOCKING)
                .build(|| {
                    let enter = ui
                        .input_text("Archive path (.umbraproj)", &mut self.import_path)
                        .flags(InputTextFlags::ENTER_RETURNS_TRUE)
                        .build();
                    if ui.button("Import") || enter {
                        actions.push(PmAction::Import(Path::new(self.import_path.trim()).into()));
                        self.import_dialog_open = false;
                    }
                });
            self.import_dialog_open &= open;
        }
    }
}

/// `YYYY-MM-DD HH:MM` in UTC from Unix seconds (civil-from-days, proleptic Gregorian).
#[must_use]
pub fn format_unix_date(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::io;

    fn temp_root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "umbra-pm-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    fn added(outcome: PmOutcome) -> Result<String, String> {
        match outcome {
            PmOutcome::Added(k) => Ok(k),
            other => Err(format!("expected Added, got {other:?}")),
        }
    }

    /// M3-00a Accept: a UI script creates, renames, reopens and archives a project, and the
    /// archive re-imports to an equal `.umbra` (RON equality).
    #[test]
    fn ui_script_create_rename_reopen_archive() -> Result<(), Box<dyn std::error::Error>> {
        let root = temp_root("script");
        let other = temp_root("script-other");
        let mut lib = ProjectLibrary::open(&root)?;
        let mut pm = ProjectManagerState::default();
        pm.set_export_dir(root.join("exports"));

        let key = added(pm.apply(&mut lib, PmAction::CreateProject("Short Film".into()))?)?;
        assert_eq!(pm.selected.as_deref(), Some(key.as_str()));
        pm.apply(&mut lib, PmAction::Rename { key: key.clone(), name: "Short Film v2".into() })?;
        assert_eq!(pm.visible(&lib)[0].name, "Short Film v2");

        let PmOutcome::Opened { project, .. } = pm.apply(&mut lib, PmAction::Open(key.clone()))?
        else {
            return Err("open must load the project".into());
        };
        assert_eq!(project.name, "Short Film v2");
        assert_eq!(lib.recent()[0].key, key);

        let dest = pm.default_export_path(&lib, lib.entry(&key)?);
        pm.apply(&mut lib, PmAction::Export { key: key.clone(), dest: dest.clone() })?;
        assert!(dest.exists());

        let mut lib2 = ProjectLibrary::open(&other)?;
        let mut pm2 = ProjectManagerState::default();
        let imported = added(pm2.apply(&mut lib2, PmAction::Import(dest))?)?;
        let a = std::fs::read_to_string(lib.project_path(&key)?)?;
        let b = std::fs::read_to_string(lib2.project_path(&imported)?)?;
        assert_eq!(a, b);
        assert_eq!(io::from_str(&a)?, io::from_str(&b)?);

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
        Ok(())
    }

    #[test]
    fn errors_reach_the_status_line_and_trash_view_filters()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = temp_root("status");
        let mut lib = ProjectLibrary::open(&root)?;
        let mut pm = ProjectManagerState::default();
        let k = added(pm.apply(&mut lib, PmAction::CreateProject("One".into()))?)?;
        assert!(pm.apply(&mut lib, PmAction::CreateProject("one".into())).is_err());
        assert!(matches!(pm.status, Some((_, true))));

        pm.apply(&mut lib, PmAction::MoveToTrash(k.clone()))?;
        assert!(pm.selected.is_none());
        assert!(pm.visible(&lib).is_empty());
        pm.apply(&mut lib, PmAction::ShowTrash(true))?;
        assert_eq!(pm.visible(&lib).len(), 1);
        pm.apply(&mut lib, PmAction::Restore(k))?;
        pm.apply(&mut lib, PmAction::ShowTrash(false))?;
        assert_eq!(pm.visible(&lib).len(), 1);

        pm.apply(&mut lib, PmAction::SetSearch("zzz".into()))?;
        assert!(pm.visible(&lib).is_empty());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn unix_date_formatting() {
        assert_eq!(format_unix_date(0), "1970-01-01 00:00");
        assert_eq!(format_unix_date(951_782_400), "2000-02-29 00:00");
        assert_eq!(format_unix_date(1_797_336_000), "2026-12-15 12:00");
    }
}
