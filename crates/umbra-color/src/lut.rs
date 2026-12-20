//! LUT browser data model and node LUT helpers (`SPEC_COLOR_PAGE.md` §6.2, §9, M4-05).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Supported LUT extensions (`SPEC_COLOR_PAGE.md` §9.1).
pub const LUT_EXTENSIONS: &[&str] =
    &["cube", "3dl", "csp", "clf", "ctf", "spi1d", "spi3d", "cdl", "cc", "ccc"];

/// One discovered LUT entry shown in the Color page LUT browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutBrowserEntry {
    pub name: String,
    /// Relative folder group inside its scan root (`""` for root-level files).
    pub folder: String,
    pub path: PathBuf,
    pub extension: String,
    pub favorite: bool,
}

/// Recursive folder-grouped LUT browser state (no thumbnail decode yet; M5-08 adds previews).
#[derive(Debug, Clone, Default)]
pub struct LutBrowserModel {
    pub roots: Vec<PathBuf>,
    pub entries: Vec<LutBrowserEntry>,
    pub favorites: BTreeSet<PathBuf>,
    pub search: String,
}

impl LutBrowserModel {
    #[must_use]
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let mut m = Self { roots, ..Self::default() };
        m.rescan();
        m
    }

    /// Recursively scan configured LUT folders (`SPEC_COLOR 9.2`).
    pub fn rescan(&mut self) {
        self.entries.clear();
        for root in &self.roots.clone() {
            if root.is_dir() {
                scan_dir(root, root, &self.favorites, &mut self.entries);
            }
        }
        self.entries.sort_by(|a, b| a.folder.cmp(&b.folder).then_with(|| a.name.cmp(&b.name)));
    }

    /// Toggle favourite flag for `path`.
    pub fn toggle_favorite(&mut self, path: &Path) -> bool {
        let fav = if self.favorites.remove(path) {
            false
        } else {
            self.favorites.insert(path.to_path_buf());
            true
        };
        for e in &mut self.entries {
            if e.path == path {
                e.favorite = fav;
            }
        }
        fav
    }

    /// Entries filtered by `self.search` and grouped by folder name.
    #[must_use]
    pub fn grouped(&self) -> BTreeMap<String, Vec<&LutBrowserEntry>> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out: BTreeMap<String, Vec<&LutBrowserEntry>> = BTreeMap::new();
        for e in &self.entries {
            if !q.is_empty()
                && !e.name.to_ascii_lowercase().contains(&q)
                && !e.folder.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            out.entry(e.folder.clone()).or_default().push(e);
        }
        out
    }

    /// Returns only favourite entries.
    #[must_use]
    pub fn favorite_entries(&self) -> Vec<&LutBrowserEntry> {
        self.entries.iter().filter(|e| e.favorite).collect()
    }
}

fn scan_dir(
    root: &Path,
    dir: &Path,
    favorites: &BTreeSet<PathBuf>,
    out: &mut Vec<LutBrowserEntry>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_dir(root, &path, favorites, out);
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !LUT_EXTENSIONS.contains(&ext.as_str()) {
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        let folder = path
            .parent()
            .and_then(|p| p.strip_prefix(root).ok())
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let favorite = favorites.contains(&path);
        out.push(LutBrowserEntry { name, folder, path, extension: ext, favorite });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_lut_position_is_post() {
        assert_eq!(
            umbra_core::color_graph::LutPosition::default(),
            umbra_core::color_graph::LutPosition::Post
        );
    }

    #[test]
    fn browser_scans_groups_filters_and_favorites() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("umbra_lut_browser_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Film"))?;
        std::fs::create_dir_all(dir.join("Camera"))?;
        let f1 = dir.join("Film/Warm.cube");
        let f2 = dir.join("Camera/LogTo709.spi3d");
        let f3 = dir.join("readme.txt");
        std::fs::write(&f1, "# stub\n")?;
        std::fs::write(&f2, "# stub\n")?;
        std::fs::write(&f3, "ignored\n")?;

        let mut model = LutBrowserModel::new(vec![dir.clone()]);
        assert_eq!(model.entries.len(), 2);
        let groups = model.grouped();
        assert!(groups.contains_key("Film"));
        assert!(groups.contains_key("Camera"));
        assert!(model.toggle_favorite(&f1));
        assert_eq!(model.favorite_entries().len(), 1);
        model.search = "warm".into();
        assert_eq!(model.grouped().len(), 1);

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
