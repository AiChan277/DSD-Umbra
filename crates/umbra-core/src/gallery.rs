//! Gallery stills, albums, PowerGrades, and Memories (`SPEC_COLOR_PAGE.md` §10, M5-07).
//!
//! File layout:
//! - Project stills: `<project>.umbra.gallery/stills/<album>/<id>.{exr,ron}`
//! - Shared PowerGrades: `<data>/powergrades/<id>.{exr,ron}`
//! - Memories: 8 in-project / session slots (Ctrl+1..8 in DaVinci keymap).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::color_edit;
use crate::color_graph::{ColorNode, ColorNodeKind, Edge, Grade, GradeOwner, NodeGraph, Port};
use crate::ids::ColorNodeId;
use crate::project::Project;
use crate::{CoreError, CoreResult};

/// Number of quick-recall Memory grade slots (`SPEC_COLOR_PAGE.md` §10).
pub const MEMORY_SLOT_COUNT: usize = 8;

/// How a still's grade is applied to the target node graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyGradeMode {
    /// Replace the target level's active node graph completely.
    Replace,
    /// Append the still's node graph as a `Compound` node before `Output`.
    Append,
}

/// Complete DRX-like grade snapshot written to `<id>.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GradeSnapshot {
    pub label: String,
    pub source_frame: i64,
    /// Active clip/level graph for single-level Replace/Append.
    pub primary_graph: NodeGraph,
    /// Full project grade list (all levels, all versions) for exact recovery.
    pub all_grades: Vec<(GradeOwner, Grade)>,
}

/// One still entry inside a Gallery album or PowerGrades folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalleryStill {
    pub id: String,
    pub label: String,
    pub album: String,
    pub frame: i64,
    pub exr_path: Option<PathBuf>,
    pub ron_path: Option<PathBuf>,
    pub snapshot: GradeSnapshot,
}

/// In-memory Gallery store backing the Color page Gallery panel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalleryStore {
    pub albums: Vec<String>,
    pub stills: Vec<GalleryStill>,
    pub powergrades: Vec<GalleryStill>,
    pub memories: [Option<GradeSnapshot>; MEMORY_SLOT_COUNT],
}

impl Default for GalleryStore {
    fn default() -> Self {
        Self {
            albums: vec!["Stills 1".to_owned()],
            stills: Vec::new(),
            powergrades: Vec::new(),
            memories: Default::default(),
        }
    }
}

impl GalleryStore {
    /// Capture the active grade(s) from `project` into a [`GradeSnapshot`].
    #[must_use]
    pub fn capture_snapshot(
        project: &Project,
        owner: &GradeOwner,
        frame: i64,
        label: impl Into<String>,
    ) -> GradeSnapshot {
        let primary_graph = color_edit::grade_graph(project, owner)
            .cloned()
            .unwrap_or_else(NodeGraph::default_clip_graph);
        GradeSnapshot {
            label: label.into(),
            source_frame: frame,
            primary_graph,
            all_grades: project.grades.clone(),
        }
    }

    /// Add a grabbed still to `album` (creating the album if absent) and return its index.
    pub fn push_still(&mut self, mut still: GalleryStill) -> usize {
        if still.album.is_empty() {
            still.album = self.albums.first().cloned().unwrap_or_else(|| "Stills 1".to_owned());
        }
        if !self.albums.contains(&still.album) {
            self.albums.push(still.album.clone());
        }
        self.stills.push(still);
        self.stills.len() - 1
    }

    /// Store a snapshot into Memory slot `0..8`.
    pub fn set_memory(&mut self, slot: usize, snap: GradeSnapshot) -> CoreResult<()> {
        let s = self
            .memories
            .get_mut(slot)
            .ok_or_else(|| CoreError::EditRejected(format!("invalid memory slot {slot}")))?;
        *s = Some(snap);
        Ok(())
    }

    /// Recall a snapshot from Memory slot `0..8`.
    #[must_use]
    pub fn get_memory(&self, slot: usize) -> Option<&GradeSnapshot> {
        self.memories.get(slot).and_then(Option::as_ref)
    }

    /// Promote a still into the shared PowerGrades list.
    pub fn save_to_powergrades(&mut self, still: GalleryStill) {
        self.powergrades.push(still);
    }

    /// Stills belonging to `album`.
    #[must_use]
    pub fn stills_in_album(&self, album: &str) -> Vec<(usize, &GalleryStill)> {
        self.stills.iter().enumerate().filter(|(_, s)| s.album == album).collect()
    }
}

/// Companion gallery directory for a `.umbra` project file (`<project>.umbra.gallery`).
#[must_use]
pub fn gallery_dir(project_path: &Path) -> PathBuf {
    let mut s = project_path.as_os_str().to_os_string();
    s.push(".gallery");
    PathBuf::from(s)
}

/// Directory for a still album: `<gallery>/stills/<album>`.
#[must_use]
pub fn album_dir(gallery_root: &Path, album: &str) -> PathBuf {
    gallery_root.join("stills").join(sanitize_segment(album))
}

/// Shared PowerGrades directory: `<data_dir>/powergrades`.
#[must_use]
pub fn powergrades_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("powergrades")
}

fn sanitize_segment(name: &str) -> String {
    let s: String = name
        .chars()
        .map(
            |c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' },
        )
        .collect();
    let trimmed = s.trim();
    if trimmed.is_empty() { "default".to_owned() } else { trimmed.to_owned() }
}

/// Serialize a [`GradeSnapshot`] to pretty RON at `path` (atomic via `.part`).
pub fn save_snapshot_ron(path: &Path, snapshot: &GradeSnapshot) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = ron::ser::to_string_pretty(
        snapshot,
        ron::ser::PrettyConfig::new().new_line("\n").compact_arrays(true),
    )
    .map_err(|e| CoreError::Serialize(e.to_string()))?;
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".part");
    let tmp_path = PathBuf::from(tmp);
    std::fs::write(&tmp_path, text)?;
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Load a [`GradeSnapshot`] from a RON file at `path`.
pub fn load_snapshot_ron(path: &Path) -> CoreResult<GradeSnapshot> {
    let text = std::fs::read_to_string(path)?;
    ron::from_str(&text).map_err(|e| CoreError::Parse(format!("{}: {e}", path.display())))
}

/// Scan a directory for `*.ron` still/PowerGrade snapshots (pairing optional matching `.exr`).
#[must_use]
pub fn load_stills_from_dir(dir: &Path, album: &str) -> Vec<GalleryStill> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()).is_none_or(|e| !e.eq_ignore_ascii_case("ron")) {
            continue;
        }
        let Ok(snapshot) = load_snapshot_ron(&p) else { continue };
        let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or("still").to_owned();
        let exr = p.with_extension("exr");
        out.push(GalleryStill {
            id,
            label: snapshot.label.clone(),
            album: album.to_owned(),
            frame: snapshot.source_frame,
            exr_path: exr.is_file().then_some(exr),
            ron_path: Some(p),
            snapshot,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Apply `snapshot` to a [`NodeGraph`] directly (`Replace` or `Append` as a `Compound` node).
pub fn apply_grade_to_graph(
    graph: &mut NodeGraph,
    snapshot: &GradeSnapshot,
    mode: ApplyGradeMode,
) -> CoreResult<Option<ColorNodeId>> {
    match mode {
        ApplyGradeMode::Replace => {
            *graph = snapshot.primary_graph.clone();
            Ok(None)
        }
        ApplyGradeMode::Append => {
            let out_id = graph
                .nodes
                .iter()
                .find(|n| matches!(n.kind, ColorNodeKind::Output))
                .map(|n| n.id)
                .ok_or_else(|| CoreError::EditRejected("node graph has no Output node".into()))?;
            let src_id = graph
                .nodes
                .iter()
                .find(|n| matches!(n.kind, ColorNodeKind::Source))
                .map(|n| n.id)
                .ok_or_else(|| CoreError::EditRejected("node graph has no Source node".into()))?;
            let next_num = graph
                .nodes
                .iter()
                .filter(|n| !matches!(n.kind, ColorNodeKind::Source | ColorNodeKind::Output))
                .map(|n| n.label_number)
                .max()
                .unwrap_or(0)
                + 1;
            let out_pos = graph.node(out_id).map_or([400.0, 0.0], |n| n.position);
            let compound = ColorNode {
                id: ColorNodeId::new(),
                label_number: next_num,
                label: snapshot.label.clone(),
                enabled: true,
                position: [out_pos[0] - 160.0, out_pos[1]],
                kind: ColorNodeKind::Compound { graph: Box::new(snapshot.primary_graph.clone()) },
            };
            let cid = compound.id;
            let prev_edge = graph.edges.iter().find(|e| e.to == (out_id, Port::Rgb(0))).copied();
            graph.edges.retain(|e| e.to != (out_id, Port::Rgb(0)));
            graph.nodes.push(compound);
            if let Some(e) = prev_edge {
                graph.edges.push(Edge { from: e.from, to: (cid, Port::Rgb(0)) });
            } else {
                graph.edges.push(Edge { from: (src_id, Port::Rgb(0)), to: (cid, Port::Rgb(0)) });
            }
            graph.edges.push(Edge { from: (cid, Port::Rgb(0)), to: (out_id, Port::Rgb(0)) });
            Ok(Some(cid))
        }
    }
}

/// Apply `snapshot` to `owner`'s active node graph in `project` (`Replace` or `Append` as Compound).
pub fn apply_grade_to_owner(
    project: &mut Project,
    owner: GradeOwner,
    snapshot: &GradeSnapshot,
    mode: ApplyGradeMode,
) -> CoreResult<()> {
    let graph = color_edit::ensure_grade_graph_mut(project, owner);
    apply_grade_to_graph(graph, snapshot, mode).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::ClipId;

    #[test]
    fn gallery_ron_memories_and_apply_modes() -> CoreResult<()> {
        let mut proj = Project::new("gal");
        let owner = GradeOwner::Clip(ClipId::from_u128(42));
        let g = color_edit::ensure_grade_graph_mut(&mut proj, owner.clone());
        if let Some(ColorNodeKind::Corrector(c)) =
            g.nodes.iter_mut().find_map(|n| match &mut n.kind {
                ColorNodeKind::Corrector(_) => Some(&mut n.kind),
                _ => None,
            })
        {
            c.primaries.gain.r = 1.42;
        }
        let mut store = GalleryStore::default();
        let snap = GalleryStore::capture_snapshot(&proj, &owner, 12, "Warm Look");
        store.set_memory(3, snap.clone())?;
        assert_eq!(store.get_memory(3), Some(&snap));
        assert!(store.set_memory(8, snap.clone()).is_err());

        let dir = std::env::temp_dir().join(format!("umbra_gallery_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ron_path = album_dir(&dir, "Stills 1").join("s01.ron");
        save_snapshot_ron(&ron_path, &snap)?;
        let loaded = load_snapshot_ron(&ron_path)?;
        assert_eq!(loaded, snap);
        assert_eq!(load_stills_from_dir(&album_dir(&dir, "Stills 1"), "Stills 1").len(), 1);
        let _ = std::fs::remove_dir_all(&dir);

        let owner2 = GradeOwner::Clip(ClipId::from_u128(99));
        apply_grade_to_owner(&mut proj, owner2.clone(), &loaded, ApplyGradeMode::Replace)?;
        assert_eq!(color_edit::grade_graph(&proj, &owner2), Some(&snap.primary_graph));

        apply_grade_to_owner(&mut proj, owner2.clone(), &loaded, ApplyGradeMode::Append)?;
        let appended = color_edit::grade_graph(&proj, &owner2).is_some_and(|ng| {
            ng.nodes.iter().any(|n| matches!(n.kind, ColorNodeKind::Compound { .. }))
        });
        assert!(appended);
        Ok(())
    }
}
