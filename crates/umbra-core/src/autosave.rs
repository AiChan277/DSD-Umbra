//! Autosave slots (ARCHITECTURE 5.3, EMAD 2.2, M3-11): `name.umbra.autosave-<n>` with a growing
//! `n`, the last `copies` kept. A save of the project removes its autosaves, so autosaves that
//! exist when a project is opened hold changes that were never saved (crash or exit without
//! saving): the shell offers to recover the newest one.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::CoreResult;
use crate::project::Project;

fn prefix(project_file: &Path) -> Option<String> {
    Some(format!("{}.autosave-", project_file.file_name()?.to_str()?))
}

/// Autosave slots of `project_file`, oldest first.
#[must_use]
pub fn list(project_file: &Path) -> Vec<(u64, PathBuf)> {
    let (Some(dir), Some(pre)) = (project_file.parent(), prefix(project_file)) else {
        return Vec::new();
    };
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let n = name.strip_prefix(&pre)?.parse().ok()?;
            Some((n, e.path()))
        })
        .collect();
    v.sort_unstable_by_key(|s| s.0);
    v
}

/// Newest autosave of `project_file`.
#[must_use]
pub fn latest(project_file: &Path) -> Option<PathBuf> {
    list(project_file).pop().map(|s| s.1)
}

/// Write `project` into the next slot (atomic: temp file, fsync, rename) and delete all but the
/// newest `copies` slots.
pub fn write(project_file: &Path, project: &Project, copies: usize) -> CoreResult<PathBuf> {
    let text = crate::io::to_string(project)?;
    let slots = list(project_file);
    let n = slots.last().map_or(1, |s| s.0 + 1);
    let mut path = project_file.as_os_str().to_owned();
    path.push(format!(".autosave-{n}"));
    let path = PathBuf::from(path);
    let tmp = path.with_extension(format!("autosave-{n}.tmp"));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)?;
    let keep = copies.max(1);
    let all = list(project_file);
    for (_, old) in all.iter().take(all.len().saturating_sub(keep)) {
        std::fs::remove_file(old)?;
    }
    Ok(path)
}

/// Remove every autosave of `project_file` (after a save, or when recovery is declined).
pub fn clear(project_file: &Path) -> CoreResult<()> {
    for (_, p) in list(project_file) {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_keeps_newest_and_clears() -> CoreResult<()> {
        let dir = std::env::temp_dir().join(format!("umbra-autosave-{}", ulid::Ulid::generate()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("project.umbra");
        let mut p = Project::new("A");
        for k in 0..12 {
            p.name = format!("A{k}");
            write(&file, &p, 10)?;
        }
        let slots = list(&file);
        assert_eq!(slots.iter().map(|s| s.0).collect::<Vec<_>>(), (3..=12).collect::<Vec<_>>());
        let newest = latest(&file).ok_or(crate::error::CoreError::NotFound("slot".into()))?;
        assert_eq!(crate::io::load(&newest)?.name, "A11");
        clear(&file)?;
        assert!(list(&file).is_empty());
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
