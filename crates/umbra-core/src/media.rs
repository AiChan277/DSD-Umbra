//! Media Pool operations of the Media page (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 3,
//! task M3-01): import with image-sequence grouping, bins, clip colours, user metadata and relink,
//! each as one undoable [`Command`].

use crate::cache::{CacheLayout, RelinkReport, compute_media_fingerprint, relink_moved_originals};
use crate::command::Command;
use crate::ids::{BinId, MediaId};
use crate::project::{Bin, ClipColor, MediaItem, MediaKind, MediaMetadata, MediaPool, Project};
use crate::sequence::scan_image_sequences;
use crate::time::Rational;
use crate::{CoreError, CoreResult};
use indexmap::IndexMap;
use std::path::{Path, PathBuf};

/// Bin of items that are not in a manual bin (the Master bin is not stored in `bins`).
pub const MASTER_BIN: BinId = BinId::from_u128(0);

/// Media kind for a file extension, `None` for files the Media page does not list (EMAD 7.1).
#[must_use]
pub fn media_kind_for_path(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mov" | "mp4" | "m4v" | "mkv" | "mxf" | "avi" | "webm" => MediaKind::Video,
        // Licence-gated camera formats are listed so the pool can say why they do not play.
        "braw" | "r3d" | "nev" | "crm" => MediaKind::Video,
        "png" | "exr" | "dpx" | "tif" | "tiff" | "jpg" | "jpeg" | "cin" | "ari" => MediaKind::Image,
        "wav" | "aif" | "aiff" | "flac" | "mp3" | "m4a" => MediaKind::Audio,
        "glb" | "gltf" | "fbx" | "vrm" => MediaKind::Model3d,
        "svg" => MediaKind::Vector,
        _ => return None,
    })
}

/// First frame, last frame and frame count of an image sequence.
type SeqRange = (u64, u64, u64);

/// Probe callback: FFmpeg in the app (`umbra_ffi::probe_media`), a fixed table in tests.
pub type Probe<'a> = &'a dyn Fn(&Path) -> Result<MediaMetadata, String>;

/// Outcome of [`plan_import`]: new items and the files that were not imported, with the reason.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportPlan {
    pub items: Vec<MediaItem>,
    pub skipped: Vec<(PathBuf, String)>,
}

/// Build the pool items for `paths` (files or folders, folders recursively) without touching the
/// pool: image sequences become one clip, files already in `pool` and unreadable files are skipped
/// with the reason (EMAD 3.1).
#[must_use]
pub fn plan_import(
    pool: &MediaPool,
    paths: &[PathBuf],
    bin: BinId,
    probe: Probe<'_>,
) -> ImportPlan {
    let mut files = Vec::new();
    for p in paths {
        collect_media_files(p, &mut files);
    }
    // Ordered by first appearance: a sequence takes the place of its first frame.
    let mut entries: IndexMap<PathBuf, (MediaKind, Option<SeqRange>)> = IndexMap::new();
    let mut in_sequence = std::collections::HashSet::new();
    let mut scanned = std::collections::HashSet::new();
    for f in &files {
        let Some(kind) = media_kind_for_path(f) else { continue };
        if kind == MediaKind::Image
            && let Some(dir) = f.parent()
            && scanned.insert(dir.to_path_buf())
        {
            for seq in scan_image_sequences(dir).unwrap_or_default() {
                for frame in &seq.frames {
                    in_sequence.insert(frame.path.clone());
                }
                let range = (seq.start_frame, seq.end_frame, seq.frames.len() as u64);
                entries.insert(seq.printf_path(), (MediaKind::ImageSequence, Some(range)));
            }
        }
        if !in_sequence.contains(f) {
            entries.entry(f.clone()).or_insert((kind, None));
        }
    }
    let mut plan = ImportPlan::default();
    for (path, (kind, frames)) in entries {
        let path_str = path.to_string_lossy().into_owned();
        if pool.items.iter().any(|m| m.path == path_str) {
            plan.skipped.push((path, "already in the media pool".to_owned()));
            continue;
        }
        let probe_path = match kind {
            MediaKind::ImageSequence => {
                files.iter().find(|f| path_matches_sequence(&path, f)).cloned().unwrap_or_default()
            }
            _ => path.clone(),
        };
        let gated = crate::licence_gate::detect(&probe_path);
        let mut metadata = match kind {
            MediaKind::Model3d | MediaKind::Vector => MediaMetadata::default(),
            _ => match probe(&probe_path) {
                Ok(m) => m,
                // A gated clip is imported even when FFmpeg cannot read its container (EMAD 3.6).
                Err(_) if gated.is_some() => MediaMetadata::default(),
                Err(e) => {
                    plan.skipped.push((path, e));
                    continue;
                }
            },
        };
        metadata.licence_required = gated;
        if let Some((_, _, n)) = frames {
            metadata.duration_frames = n as i64;
            metadata.frame_rate.get_or_insert(Rational { num: 24, den: 1 });
        }
        let name = match kind {
            MediaKind::ImageSequence => {
                let (start, end, _) = frames.unwrap_or_default();
                sequence_display_name(&path, start, end)
            }
            _ => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        plan.items.push(MediaItem {
            id: MediaId::new(),
            kind,
            path: path_str,
            name,
            metadata,
            proxy_path: None,
            waveform_cache: None,
            fingerprint: compute_media_fingerprint(&path).ok(),
            bin,
            color: None,
        });
    }
    plan
}

fn collect_media_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut children: Vec<PathBuf> = std::fs::read_dir(path)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        children.sort();
        for c in children {
            let hidden = c.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
            if !hidden {
                collect_media_files(&c, out);
            }
        }
    } else if media_kind_for_path(path).is_some() {
        out.push(path.to_path_buf());
    }
}

fn path_matches_sequence(printf: &Path, file: &Path) -> bool {
    let (Some(pat), Some(name)) =
        (printf.file_name().and_then(|n| n.to_str()), file.file_name().and_then(|n| n.to_str()))
    else {
        return false;
    };
    crate::sequence::SequencePattern::parse_pattern_name(pat)
        .is_some_and(|p| printf.parent() == file.parent() && p.match_file_name(name).is_some())
}

/// Resolve-style sequence name: `shot_[0001-0024].png`.
fn sequence_display_name(printf: &Path, start: u64, end: u64) -> String {
    let name = printf.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match crate::sequence::SequencePattern::parse_pattern_name(&name) {
        Some(p) => {
            let w = p.pad_width;
            format!("{}[{start:0w$}-{end:0w$}]{}", p.prefix, p.suffix)
        }
        None => name,
    }
}

/// One undoable Media Pool change: the pool before and after (bins, items, colours, metadata).
/// Pools are small (thousands of items), so a snapshot keeps every pool command exact.
#[derive(Debug, Clone)]
pub struct PoolEdit {
    label: String,
    before: MediaPool,
    after: MediaPool,
}

impl PoolEdit {
    /// Record the change `edit` makes to a copy of `pool`; `Err` if the edit rejects it.
    pub fn new(
        label: impl Into<String>,
        pool: &MediaPool,
        edit: impl FnOnce(&mut MediaPool) -> CoreResult<()>,
    ) -> CoreResult<Self> {
        let mut after = pool.clone();
        edit(&mut after)?;
        Ok(Self { label: label.into(), before: pool.clone(), after })
    }
}

impl Command for PoolEdit {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        project.media_pool = self.after.clone();
        Ok(())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        project.media_pool = self.before.clone();
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn item_mut(pool: &mut MediaPool, id: MediaId) -> CoreResult<&mut MediaItem> {
    pool.items
        .iter_mut()
        .find(|m| m.id == id)
        .ok_or_else(|| CoreError::NotFound(format!("media item {id:?}")))
}

/// Import `paths` into `bin` (`app.import_media`, Ctrl+I).
pub fn import_command(
    pool: &MediaPool,
    paths: &[PathBuf],
    bin: BinId,
    probe: Probe<'_>,
) -> CoreResult<(PoolEdit, ImportPlan)> {
    let plan = plan_import(pool, paths, bin, probe);
    if plan.items.is_empty() {
        let why = plan
            .skipped
            .first()
            .map_or("no media files".to_owned(), |(p, r)| format!("{}: {r}", p.display()));
        return Err(CoreError::EditRejected(format!("nothing imported ({why})")));
    }
    let items = plan.items.clone();
    let edit = PoolEdit::new(format!("Import {} clip(s)", items.len()), pool, |p| {
        p.items.extend(items);
        Ok(())
    })?;
    Ok((edit, plan))
}

/// New manual bin `name` under `parent` (`media.new_bin`); names are unique among siblings.
pub fn new_bin_command(
    pool: &MediaPool,
    name: &str,
    parent: Option<BinId>,
) -> CoreResult<PoolEdit> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CoreError::EditRejected("bin name is empty".to_owned()));
    }
    let taken = |n: &str| pool.bins.iter().any(|b| b.parent == parent && b.name == n);
    let mut unique = name.to_owned();
    let mut k = 2;
    while taken(&unique) {
        unique = format!("{name} {k}");
        k += 1;
    }
    PoolEdit::new(format!("New bin {unique}"), pool, |p| {
        p.bins.push(Bin { id: BinId::new(), name: unique.clone(), parent, smart_rules: None });
        Ok(())
    })
}

/// Set or clear the clip colour of `ids` (`clip.color`).
pub fn clip_color_command(
    pool: &MediaPool,
    ids: &[MediaId],
    color: Option<ClipColor>,
) -> CoreResult<PoolEdit> {
    PoolEdit::new("Clip color", pool, |p| {
        for id in ids {
            item_mut(p, *id)?.color = color;
        }
        Ok(())
    })
}

/// Set user metadata `key` of `id` to `value`; an empty value removes the field (EMAD 3.3).
pub fn set_user_metadata_command(
    pool: &MediaPool,
    id: MediaId,
    key: &str,
    value: &str,
) -> CoreResult<PoolEdit> {
    PoolEdit::new(format!("Set {key}"), pool, |p| {
        let user = &mut item_mut(p, id)?.metadata.user;
        match user.iter_mut().find(|(k, _)| k == key) {
            Some(entry) if value.is_empty() => {
                let k = entry.0.clone();
                user.retain(|(x, _)| *x != k);
            }
            Some(entry) => entry.1 = value.to_owned(),
            None if value.is_empty() => {}
            None => user.push((key.to_owned(), value.to_owned())),
        }
        Ok(())
    })
}

/// Move `ids` into `bin` (drag in the pool).
pub fn move_to_bin_command(pool: &MediaPool, ids: &[MediaId], bin: BinId) -> CoreResult<PoolEdit> {
    PoolEdit::new("Move to bin", pool, |p| {
        for id in ids {
            item_mut(p, *id)?.bin = bin;
        }
        Ok(())
    })
}

/// Relink offline clips by file name, then fingerprint, under `search_dirs` (`media.relink`).
pub fn relink_command(
    pool: &MediaPool,
    search_dirs: &[&Path],
    cache: &CacheLayout,
) -> CoreResult<(PoolEdit, RelinkReport)> {
    let mut report = RelinkReport::default();
    let edit = PoolEdit::new("Relink clips", pool, |p| {
        report = relink_moved_originals(&mut p.items, search_dirs, cache)?;
        Ok(())
    })?;
    Ok((edit, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::UndoStack;
    use std::fmt::Write as _;

    fn temp_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
        let d = std::env::temp_dir().join(format!(
            "umbra-media-{tag}-{}",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()
        ));
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    /// The EMAD 13 test media set as file names with fixed probe answers (no FFmpeg in unit tests).
    fn fake_probe(path: &Path) -> Result<MediaMetadata, String> {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let (w, h, codec, frames, ch) = match name {
            "h264_8bit.mp4" => (1920, 1080, "h264", 48, 2),
            "hevc_10bit.mov" => (3840, 2160, "hevc", 48, 0),
            "prores_hq.mov" => (1920, 1080, "prores", 48, 2),
            "dnxhr_hqx.mxf" => (1920, 1080, "dnxhd", 48, 0),
            "tone_1k.wav" => (0, 0, "pcm_s24le", 0, 2),
            n if n.starts_with("png_seq_") => (1280, 720, "png", 1, 0),
            _ => return Err("Invalid data found when processing input".to_owned()),
        };
        Ok(MediaMetadata {
            width: w,
            height: h,
            frame_rate: (frames > 0).then_some(Rational { num: 24, den: 1 }),
            duration_frames: frames,
            codec: codec.to_owned(),
            audio_channels: ch,
            audio_sample_rate: if ch > 0 { 48_000 } else { 0 },
            ..MediaMetadata::default()
        })
    }

    fn write_test_media_set(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
        for f in
            ["h264_8bit.mp4", "hevc_10bit.mov", "prores_hq.mov", "dnxhr_hqx.mxf", "tone_1k.wav"]
        {
            std::fs::write(dir.join(f), f.as_bytes())?;
        }
        std::fs::write(dir.join("broken.mov"), b"not media")?;
        std::fs::write(dir.join("readme.txt"), b"ignored")?;
        let seq = dir.join("seq");
        std::fs::create_dir_all(&seq)?;
        for i in 1..=24 {
            std::fs::write(seq.join(format!("png_seq_{i:04}.png")), [i as u8])?;
        }
        Ok(())
    }

    fn pool_table(pool: &MediaPool) -> String {
        let mut s = String::new();
        for m in &pool.items {
            let bin =
                pool.bins.iter().find(|b| b.id == m.bin).map_or("Master", |b| b.name.as_str());
            let _ = writeln!(
                s,
                "{} | {:?} | {} | {}x{} | {} frames | {} ch | color {:?} | user {:?} | fp {}",
                m.name,
                m.kind,
                bin,
                m.metadata.width,
                m.metadata.height,
                m.metadata.duration_frames,
                m.metadata.audio_channels,
                m.color,
                m.metadata.user,
                m.fingerprint.as_ref().map_or("none", |f| &f.sha256[..12]),
            );
        }
        s
    }

    #[test]
    fn gated_clips_import_marked_and_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        use crate::licence_gate::{GatedFormat, tests as fx};
        let dir = temp_dir("gated")?;
        std::fs::write(dir.join("A001_C003.braw"), b"x")?;
        std::fs::write(dir.join("renamed.mov"), fx::quicktime(b"brvo"))?;
        std::fs::write(dir.join("alexa.mxf"), fx::mxf(&[0x7F, 0x22, 0x26]))?;
        std::fs::write(dir.join("dnx.mxf"), fx::mxf(&[0x1E]))?;
        let mut project = Project::new("gated");
        // fake_probe fails on every one of these names, like FFmpeg on an unknown codec.
        let (edit, plan) = import_command(
            &project.media_pool,
            std::slice::from_ref(&dir),
            MASTER_BIN,
            &fake_probe,
        )?;
        UndoStack::new(10).execute(&mut project, Box::new(edit))?;
        let gate = |n: &str| {
            project
                .media_pool
                .items
                .iter()
                .find(|m| m.name == n)
                .map(|m| m.metadata.licence_required)
        };
        assert_eq!(gate("A001_C003.braw"), Some(Some(GatedFormat::BlackmagicRaw)));
        assert_eq!(gate("renamed.mov"), Some(Some(GatedFormat::BlackmagicRaw)));
        assert_eq!(gate("alexa.mxf"), Some(Some(GatedFormat::Arriraw)));
        assert_eq!(gate("dnx.mxf"), None, "an ordinary unreadable MXF stays a skipped import");
        assert_eq!(plan.skipped.len(), 1);
        let back = crate::io::from_str(&crate::io::to_string(&project)?)?;
        assert_eq!(back.media_pool, project.media_pool);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn import_of_test_media_set_snapshot() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp_dir("import")?;
        write_test_media_set(&dir)?;
        let mut project = Project::new("import");
        let mut undo = UndoStack::new(100);
        let (edit, plan) = import_command(
            &project.media_pool,
            std::slice::from_ref(&dir),
            MASTER_BIN,
            &fake_probe,
        )?;
        undo.execute(&mut project, Box::new(edit))?;
        let skipped: Vec<String> = plan
            .skipped
            .iter()
            .map(|(p, r)| format!("{}: {r}", p.file_name().unwrap_or_default().to_string_lossy()))
            .collect();
        insta::assert_snapshot!(format!(
            "{}--- skipped\n{}",
            pool_table(&project.media_pool),
            skipped.join("\n")
        ));

        // Re-import skips everything; bins, colours and metadata are single undo steps.
        assert!(
            import_command(
                &project.media_pool,
                std::slice::from_ref(&dir),
                MASTER_BIN,
                &fake_probe
            )
            .is_err()
        );
        let edit = new_bin_command(&project.media_pool, "Dailies", None)?;
        undo.execute(&mut project, Box::new(edit))?;
        let bin = project.media_pool.bins[0].id;
        let first = project.media_pool.items[0].id;
        let edit = move_to_bin_command(&project.media_pool, &[first], bin)?;
        undo.execute(&mut project, Box::new(edit))?;
        let edit = clip_color_command(&project.media_pool, &[first], Some(ClipColor::Orange))?;
        undo.execute(&mut project, Box::new(edit))?;
        let edit = set_user_metadata_command(&project.media_pool, first, "Scene", "12A")?;
        undo.execute(&mut project, Box::new(edit))?;
        insta::assert_snapshot!("after_edits", pool_table(&project.media_pool));
        let edited = project.media_pool.clone();
        for _ in 0..4 {
            undo.undo(&mut project)?;
        }
        assert!(project.media_pool.bins.is_empty());
        assert!(
            project
                .media_pool
                .items
                .iter()
                .all(|m| m.color.is_none() && m.metadata.user.is_empty())
        );
        for _ in 0..4 {
            undo.redo(&mut project)?;
        }
        assert_eq!(project.media_pool, edited);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn relink_by_name_and_by_fingerprint() -> Result<(), Box<dyn std::error::Error>> {
        let dir = temp_dir("relink")?;
        let a = dir.join("a.mov");
        let b = dir.join("b.mov");
        std::fs::write(&a, b"clip a contents")?;
        std::fs::write(&b, b"clip b contents")?;
        let mut project = Project::new("relink");
        let (edit, _) =
            import_command(&project.media_pool, &[a.clone(), b.clone()], MASTER_BIN, &|_| {
                Ok(MediaMetadata::default())
            })?;
        let mut undo = UndoStack::new(10);
        undo.execute(&mut project, Box::new(edit))?;
        // a.mov moves keeping its name, b.mov moves and is renamed.
        let moved = dir.join("moved");
        std::fs::create_dir_all(&moved)?;
        std::fs::rename(&a, moved.join("a.mov"))?;
        std::fs::rename(&b, moved.join("b_renamed.mov"))?;
        let cache = CacheLayout::new(dir.join("cache"));
        let (edit, report) = relink_command(&project.media_pool, &[moved.as_path()], &cache)?;
        undo.execute(&mut project, Box::new(edit))?;
        assert_eq!(report.relinked_items.len(), 2);
        assert!(report.still_offline.is_empty());
        let paths: Vec<_> = project.media_pool.items.iter().map(|m| m.path.clone()).collect();
        assert!(paths[0].ends_with("a.mov") && paths[0].contains("moved"));
        assert!(paths[1].ends_with("b_renamed.mov"));
        undo.undo(&mut project)?;
        assert_eq!(project.media_pool.items[0].path, a.to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn bin_names_are_unique_and_kinds_follow_extensions() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut pool = MediaPool::default();
        for _ in 0..3 {
            let edit = new_bin_command(&pool, "Bin", None)?;
            pool = edit.after;
        }
        let names: Vec<_> = pool.bins.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Bin", "Bin 2", "Bin 3"]);
        assert!(new_bin_command(&pool, "  ", None).is_err());
        assert_eq!(media_kind_for_path(Path::new("x.WAV")), Some(MediaKind::Audio));
        assert_eq!(media_kind_for_path(Path::new("x.txt")), None);
        Ok(())
    }
}
