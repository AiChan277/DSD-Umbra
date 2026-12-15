//! Local project library behind the Project Manager (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.5).
//!
//! Layout on disk (folder based, one folder per project):
//!
//! ```text
//! <root>/library.ron              index: entries, recent list
//! <root>/<key>/project.umbra      live projects
//! <root>/.trash/<key>/...         projects moved to the trash (restorable)
//! ```
//!
//! `<key>` is a ULID string that never changes for the life of the entry, so renaming a project
//! never moves files. The index is written atomically (`*.tmp` + rename) like `.umbra` files.
//!
//! A project archive (`.umbraproj`) is one RON document holding the exact `.umbra` text plus the
//! library metadata (name, notes, creation time). Importing it writes that text back unchanged, so
//! export followed by import yields an equal project file (RON equality, M3-00a Accept). Media is
//! referenced, not embedded (§2.5).

use crate::project::Project;
use crate::{CoreError, CoreResult, io};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Index file name inside the library root.
pub const INDEX_FILE: &str = "library.ron";
/// Project file name inside each project folder.
pub const PROJECT_FILE: &str = "project.umbra";
/// Trash folder name inside the library root.
pub const TRASH_DIR: &str = ".trash";
/// Project archive file extension (without the dot).
pub const ARCHIVE_EXTENSION: &str = "umbraproj";
/// Number of entries kept in the recent-projects list (§2.5).
pub const RECENT_LIMIT: usize = 10;

const INDEX_MAGIC: &str = "UMBRA-LIBRARY";
const INDEX_VERSION: u32 = 1;
const ARCHIVE_MAGIC: &str = "UMBRA-ARCHIVE";
const ARCHIVE_VERSION: u32 = 1;

/// One project in the library, with the columns of the Project Manager list view (§2.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    /// Stable folder key (ULID string).
    pub key: String,
    pub name: String,
    pub notes: String,
    pub created_unix: u64,
    pub modified_unix: u64,
    pub last_opened_unix: Option<u64>,
    pub timeline_count: u32,
    pub width: u32,
    pub height: u32,
    /// Frame rate as `num/den`.
    pub frame_rate: (i64, i64),
    pub trashed: bool,
}

impl LibraryEntry {
    /// Frame rate for display, for example `23.976` or `25`.
    #[must_use]
    pub fn frame_rate_label(&self) -> String {
        let (num, den) = self.frame_rate;
        if den == 0 {
            return "-".to_owned();
        }
        if num % den == 0 {
            return format!("{}", num / den);
        }
        format!("{:.3}", num as f64 / den as f64)
    }
}

/// Sort keys of the Project Manager toolbar (§2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Created,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct LibraryIndex {
    magic: String,
    format_version: u32,
    entries: Vec<LibraryEntry>,
    /// Entry keys, most recently opened first.
    recent: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProjectArchive {
    magic: String,
    format_version: u32,
    name: String,
    notes: String,
    created_unix: u64,
    /// The exact `.umbra` document text.
    project_text: String,
}

/// A folder-based local project library.
#[derive(Debug, Clone)]
pub struct ProjectLibrary {
    root: PathBuf,
    index: LibraryIndex,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn write_atomic(path: &Path, text: &str) -> CoreResult<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn validate_name(name: &str) -> CoreResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(CoreError::EditRejected("project name must not be empty".to_owned()));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(CoreError::EditRejected(
            "project name must not contain control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

impl ProjectLibrary {
    /// Open the library at `root`, creating the folder and an empty index when missing.
    pub fn open(root: impl Into<PathBuf>) -> CoreResult<Self> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        let index_path = root.join(INDEX_FILE);
        let index = if index_path.exists() {
            let text = std::fs::read_to_string(&index_path)?;
            let index: LibraryIndex =
                ron::from_str(&text).map_err(|e| CoreError::Serialize(e.to_string()))?;
            if index.magic != INDEX_MAGIC {
                return Err(CoreError::BadMagic);
            }
            if index.format_version > INDEX_VERSION {
                return Err(CoreError::UnsupportedVersion {
                    found: index.format_version,
                    supported: INDEX_VERSION,
                });
            }
            index
        } else {
            LibraryIndex {
                magic: INDEX_MAGIC.to_owned(),
                format_version: INDEX_VERSION,
                ..LibraryIndex::default()
            }
        };
        let lib = Self { root, index };
        if !index_path.exists() {
            lib.write_index()?;
        }
        Ok(lib)
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn write_index(&self) -> CoreResult<()> {
        let cfg = ron::ser::PrettyConfig::new().struct_names(true);
        let text = ron::ser::to_string_pretty(&self.index, cfg)
            .map_err(|e| CoreError::Serialize(e.to_string()))?;
        write_atomic(&self.root.join(INDEX_FILE), &text)
    }

    fn entry_index(&self, key: &str) -> CoreResult<usize> {
        self.index
            .entries
            .iter()
            .position(|e| e.key == key)
            .ok_or_else(|| CoreError::NotFound(format!("project {key}")))
    }

    /// Entry for `key`, live or trashed.
    pub fn entry(&self, key: &str) -> CoreResult<&LibraryEntry> {
        Ok(&self.index.entries[self.entry_index(key)?])
    }

    /// Path of the project file of a live or trashed entry.
    pub fn project_path(&self, key: &str) -> CoreResult<PathBuf> {
        let e = self.entry(key)?;
        Ok(self.folder_for(&e.key, e.trashed).join(PROJECT_FILE))
    }

    fn folder_for(&self, key: &str, trashed: bool) -> PathBuf {
        if trashed { self.root.join(TRASH_DIR).join(key) } else { self.root.join(key) }
    }

    fn name_taken(&self, name: &str, except: Option<&str>) -> bool {
        self.index.entries.iter().any(|e| {
            !e.trashed && Some(e.key.as_str()) != except && e.name.eq_ignore_ascii_case(name)
        })
    }

    /// `name`, or `name 2`, `name 3`, ... when a live project already uses it (§2.5, import).
    fn unique_name(&self, name: &str) -> String {
        if !self.name_taken(name, None) {
            return name.to_owned();
        }
        (2..)
            .map(|n| format!("{name} {n}"))
            .find(|candidate| !self.name_taken(candidate, None))
            .unwrap_or_else(|| name.to_owned())
    }

    fn refresh_columns(entry: &mut LibraryEntry, project: &Project) {
        entry.timeline_count = u32::try_from(project.timelines.len()).unwrap_or(u32::MAX);
        entry.width = project.settings.timeline_width;
        entry.height = project.settings.timeline_height;
        entry.frame_rate = (project.settings.frame_rate.num, project.settings.frame_rate.den);
    }

    fn insert_project_text(
        &mut self,
        name: String,
        notes: String,
        created_unix: u64,
        text: &str,
        project: &Project,
    ) -> CoreResult<String> {
        let key = ulid::Ulid::generate().to_string();
        let folder = self.folder_for(&key, false);
        std::fs::create_dir_all(&folder)?;
        write_atomic(&folder.join(PROJECT_FILE), text)?;
        let mut entry = LibraryEntry {
            key: key.clone(),
            name,
            notes,
            created_unix,
            modified_unix: now_unix(),
            last_opened_unix: None,
            timeline_count: 0,
            width: 0,
            height: 0,
            frame_rate: (0, 1),
            trashed: false,
        };
        Self::refresh_columns(&mut entry, project);
        self.index.entries.push(entry);
        self.write_index()?;
        Ok(key)
    }

    /// Create a new empty project. Names are unique among live projects, case-insensitive
    /// (Resolve refuses a duplicate name in the same library).
    pub fn create(&mut self, name: &str) -> CoreResult<String> {
        let name = validate_name(name)?;
        if self.name_taken(&name, None) {
            return Err(CoreError::EditRejected(format!("a project named \"{name}\" exists")));
        }
        let project = Project::new(name.clone());
        let text = io::to_string(&project)?;
        self.insert_project_text(name, String::new(), now_unix(), &text, &project)
    }

    /// Live entries filtered by a case-insensitive substring of name or notes, then sorted.
    #[must_use]
    pub fn list(&self, search: &str, sort: SortKey, descending: bool) -> Vec<&LibraryEntry> {
        let needle = search.trim().to_lowercase();
        let mut out: Vec<&LibraryEntry> = self
            .index
            .entries
            .iter()
            .filter(|e| !e.trashed)
            .filter(|e| {
                needle.is_empty()
                    || e.name.to_lowercase().contains(&needle)
                    || e.notes.to_lowercase().contains(&needle)
            })
            .collect();
        out.sort_by(|a, b| {
            let ord = match sort {
                SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortKey::Modified => a.modified_unix.cmp(&b.modified_unix),
                SortKey::Created => a.created_unix.cmp(&b.created_unix),
            }
            .then_with(|| a.key.cmp(&b.key));
            if descending { ord.reverse() } else { ord }
        });
        out
    }

    /// Trashed entries, in index order.
    #[must_use]
    pub fn trashed(&self) -> Vec<&LibraryEntry> {
        self.index.entries.iter().filter(|e| e.trashed).collect()
    }

    /// Live entries most recently opened first, at most [`RECENT_LIMIT`].
    #[must_use]
    pub fn recent(&self) -> Vec<&LibraryEntry> {
        self.index
            .recent
            .iter()
            .filter_map(|k| self.index.entries.iter().find(|e| &e.key == k && !e.trashed))
            .take(RECENT_LIMIT)
            .collect()
    }

    /// Load a live project and move it to the front of the recent list.
    pub fn open_project(&mut self, key: &str) -> CoreResult<Project> {
        let i = self.entry_index(key)?;
        if self.index.entries[i].trashed {
            return Err(CoreError::EditRejected("project is in the trash".to_owned()));
        }
        let project = io::load(&self.project_path(key)?)?;
        self.index.entries[i].last_opened_unix = Some(now_unix());
        self.index.recent.retain(|k| k != key);
        self.index.recent.insert(0, key.to_owned());
        self.index.recent.truncate(RECENT_LIMIT);
        self.write_index()?;
        Ok(project)
    }

    /// Save a project into an existing live entry; the entry name follows `project.name`.
    pub fn save_project(&mut self, key: &str, project: &Project) -> CoreResult<()> {
        let i = self.entry_index(key)?;
        if self.index.entries[i].trashed {
            return Err(CoreError::EditRejected("project is in the trash".to_owned()));
        }
        io::save(project, &self.project_path(key)?)?;
        let entry = &mut self.index.entries[i];
        entry.name.clone_from(&project.name);
        entry.modified_unix = now_unix();
        Self::refresh_columns(entry, project);
        self.write_index()
    }

    /// Rename a live project: the index entry and the `name` inside the `.umbra` file.
    pub fn rename(&mut self, key: &str, new_name: &str) -> CoreResult<()> {
        let name = validate_name(new_name)?;
        let i = self.entry_index(key)?;
        if self.index.entries[i].trashed {
            return Err(CoreError::EditRejected("project is in the trash".to_owned()));
        }
        if self.name_taken(&name, Some(key)) {
            return Err(CoreError::EditRejected(format!("a project named \"{name}\" exists")));
        }
        let path = self.project_path(key)?;
        let mut project = io::load(&path)?;
        project.name.clone_from(&name);
        io::save(&project, &path)?;
        let entry = &mut self.index.entries[i];
        entry.name = name;
        entry.modified_unix = now_unix();
        self.write_index()
    }

    /// Edit the notes column of a live or trashed entry.
    pub fn set_notes(&mut self, key: &str, notes: &str) -> CoreResult<()> {
        let i = self.entry_index(key)?;
        notes.clone_into(&mut self.index.entries[i].notes);
        self.write_index()
    }

    /// Move a live project to the library trash (restorable, §2.5).
    pub fn move_to_trash(&mut self, key: &str) -> CoreResult<()> {
        let i = self.entry_index(key)?;
        if self.index.entries[i].trashed {
            return Ok(());
        }
        std::fs::create_dir_all(self.root.join(TRASH_DIR))?;
        std::fs::rename(self.folder_for(key, false), self.folder_for(key, true))?;
        self.index.entries[i].trashed = true;
        self.index.recent.retain(|k| k != key);
        self.write_index()
    }

    /// Restore a trashed project; its name gets a numeric suffix if a live project took it.
    pub fn restore(&mut self, key: &str) -> CoreResult<()> {
        let i = self.entry_index(key)?;
        if !self.index.entries[i].trashed {
            return Ok(());
        }
        std::fs::rename(self.folder_for(key, true), self.folder_for(key, false))?;
        self.index.entries[i].trashed = false;
        let wanted = self.index.entries[i].name.clone();
        self.index.entries[i].trashed = true; // exclude itself from the uniqueness check
        let name = self.unique_name(&wanted);
        self.index.entries[i].trashed = false;
        self.write_index()?;
        if name != wanted {
            self.rename(key, &name)?;
        }
        Ok(())
    }

    /// Write a project archive (`.umbraproj`) of a live or trashed entry.
    pub fn export_archive(&self, key: &str, dest: &Path) -> CoreResult<()> {
        let e = self.entry(key)?;
        let project_text = std::fs::read_to_string(self.project_path(key)?)?;
        let archive = ProjectArchive {
            magic: ARCHIVE_MAGIC.to_owned(),
            format_version: ARCHIVE_VERSION,
            name: e.name.clone(),
            notes: e.notes.clone(),
            created_unix: e.created_unix,
            project_text,
        };
        let cfg = ron::ser::PrettyConfig::new().struct_names(true);
        let text = ron::ser::to_string_pretty(&archive, cfg)
            .map_err(|e| CoreError::Serialize(e.to_string()))?;
        write_atomic(dest, &text)
    }

    /// Import a project archive as a new entry. The `.umbra` text is written unchanged unless a
    /// live project already uses the name, in which case the imported project is renamed with a
    /// numeric suffix (§2.5). Returns the new entry key.
    pub fn import_archive(&mut self, src: &Path) -> CoreResult<String> {
        let text = std::fs::read_to_string(src)?;
        let archive: ProjectArchive =
            ron::from_str(&text).map_err(|e| CoreError::Serialize(e.to_string()))?;
        if archive.magic != ARCHIVE_MAGIC {
            return Err(CoreError::BadMagic);
        }
        if archive.format_version > ARCHIVE_VERSION {
            return Err(CoreError::UnsupportedVersion {
                found: archive.format_version,
                supported: ARCHIVE_VERSION,
            });
        }
        // Parse to validate the project and run migrations before it enters the library.
        let project = io::from_str(&archive.project_text)?;
        let name = self.unique_name(&validate_name(&archive.name)?);
        if name == archive.name {
            self.insert_project_text(
                name,
                archive.notes,
                archive.created_unix,
                &archive.project_text,
                &project,
            )
        } else {
            let mut renamed = project;
            renamed.name.clone_from(&name);
            let text = io::to_string(&renamed)?;
            self.insert_project_text(name, archive.notes, archive.created_unix, &text, &renamed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Rational;
    use crate::timeline::Timeline;

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "umbra-library-{tag}-{}",
            ulid::Ulid::generate().to_string().to_lowercase()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn create_list_rename_trash_restore() -> CoreResult<()> {
        let root = temp_root("crud");
        let mut lib = ProjectLibrary::open(&root)?;
        let a = lib.create("Alpha")?;
        let b = lib.create("bravo")?;
        assert!(lib.create("ALPHA").is_err(), "duplicate names are refused");
        assert!(lib.create("   ").is_err());
        let names: Vec<_> = lib.list("", SortKey::Name, false).iter().map(|e| &e.name).collect();
        assert_eq!(names, ["Alpha", "bravo"]);
        let names: Vec<_> = lib.list("", SortKey::Name, true).iter().map(|e| &e.name).collect();
        assert_eq!(names, ["bravo", "Alpha"]);
        assert_eq!(lib.list("ALP", SortKey::Name, false).len(), 1);

        lib.rename(&a, "Charlie")?;
        assert!(lib.rename(&b, "charlie").is_err());
        assert_eq!(io::load(&lib.project_path(&a)?)?.name, "Charlie");

        lib.move_to_trash(&a)?;
        assert_eq!(lib.list("", SortKey::Name, false).len(), 1);
        assert_eq!(lib.trashed().len(), 1);
        assert!(lib.open_project(&a).is_err());
        lib.create("Charlie")?;
        lib.restore(&a)?;
        assert_eq!(lib.entry(&a)?.name, "Charlie 2");
        assert_eq!(io::load(&lib.project_path(&a)?)?.name, "Charlie 2");

        // The index survives a reopen.
        let lib2 = ProjectLibrary::open(&root)?;
        assert_eq!(lib2.list("", SortKey::Name, false).len(), 3);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn recent_list_is_most_recent_first_and_bounded() -> CoreResult<()> {
        let root = temp_root("recent");
        let mut lib = ProjectLibrary::open(&root)?;
        let keys: Vec<String> =
            (0..12).map(|i| lib.create(&format!("P{i}"))).collect::<CoreResult<_>>()?;
        for k in &keys {
            lib.open_project(k)?;
        }
        lib.open_project(&keys[3])?;
        let recent = lib.recent();
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent[0].name, "P3");
        assert_eq!(recent[1].name, "P11");
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn archive_reimports_to_equal_project_file() -> CoreResult<()> {
        let root_a = temp_root("arch-a");
        let root_b = temp_root("arch-b");
        let mut lib_a = ProjectLibrary::open(&root_a)?;
        let key = lib_a.create("Archived")?;
        let mut project = lib_a.open_project(&key)?;
        project.timelines.push(Timeline::new("Main", Rational::FPS_23_976));
        project.settings.timeline_width = 3840;
        project.settings.timeline_height = 2160;
        lib_a.save_project(&key, &project)?;
        lib_a.set_notes(&key, "client cut")?;
        let entry = lib_a.entry(&key)?.clone();
        assert_eq!(entry.timeline_count, 1);
        assert_eq!((entry.width, entry.height), (3840, 2160));
        assert_eq!(entry.frame_rate_label(), "24");

        let archive = root_a.join(format!("archived.{ARCHIVE_EXTENSION}"));
        lib_a.export_archive(&key, &archive)?;

        let mut lib_b = ProjectLibrary::open(&root_b)?;
        let imported = lib_b.import_archive(&archive)?;
        let original = std::fs::read_to_string(lib_a.project_path(&key)?)?;
        let copy = std::fs::read_to_string(lib_b.project_path(&imported)?)?;
        assert_eq!(original, copy, "archive re-imports to an equal .umbra");
        assert_eq!(io::from_str(&original)?, io::from_str(&copy)?);
        assert_eq!(lib_b.entry(&imported)?.notes, "client cut");
        assert_eq!(lib_b.entry(&imported)?.created_unix, entry.created_unix);

        // Importing into the same library renames the copy.
        let dup = lib_a.import_archive(&archive)?;
        assert_eq!(lib_a.entry(&dup)?.name, "Archived 2");
        assert_eq!(io::load(&lib_a.project_path(&dup)?)?.name, "Archived 2");

        let _ = std::fs::remove_dir_all(&root_a);
        let _ = std::fs::remove_dir_all(&root_b);
        Ok(())
    }

    #[test]
    fn rejects_foreign_files() -> CoreResult<()> {
        let root = temp_root("foreign");
        let mut lib = ProjectLibrary::open(&root)?;
        let bogus = root.join("bogus.umbraproj");
        std::fs::write(
            &bogus,
            "ProjectArchive(magic:\"NOPE\",format_version:1,name:\"x\",notes:\"\",created_unix:0,project_text:\"\")",
        )?;
        assert!(matches!(lib.import_archive(&bogus), Err(CoreError::BadMagic)));
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
