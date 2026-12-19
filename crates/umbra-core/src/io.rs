//! `.umbra` project files (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.4).
//!
//! Format: UTF-8 RON document `UmbraFile { magic: "UMBRA", format_version, project }`.
//! RON keeps files diffable in git and readable by the local agent. Writes are
//! atomic (write `*.umbra.tmp`, fsync, rename) so a crash never corrupts a project.

use crate::project::Project;
use crate::{CoreError, CoreResult, PROJECT_FORMAT_VERSION};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

pub const MAGIC: &str = "UMBRA";

#[derive(Debug, Serialize, Deserialize)]
struct UmbraFile {
    magic: String,
    format_version: u32,
    project: Project,
}

/// Serialize a project to a RON string.
pub fn to_string(project: &Project) -> CoreResult<String> {
    let file = UmbraFile {
        magic: MAGIC.to_owned(),
        format_version: PROJECT_FORMAT_VERSION,
        project: project.clone(),
    };
    // LF on every platform: `.umbra` files are byte-identical across OSes (and match the
    // `eol=lf` checkout of the committed test scenes).
    let cfg = ron::ser::PrettyConfig::new().depth_limit(64).struct_names(true).new_line("\n");
    ron::ser::to_string_pretty(&file, cfg).map_err(|e| CoreError::Serialize(e.to_string()))
}

/// Parse a project from a RON string, running format migrations.
pub fn from_str(s: &str) -> CoreResult<Project> {
    let file: UmbraFile = ron::from_str(s).map_err(|e| CoreError::Serialize(e.to_string()))?;
    if file.magic != MAGIC {
        return Err(CoreError::BadMagic);
    }
    if file.format_version > PROJECT_FORMAT_VERSION {
        return Err(CoreError::UnsupportedVersion {
            found: file.format_version,
            supported: PROJECT_FORMAT_VERSION,
        });
    }
    // Migrations from older versions go here (v1 is the first version).
    Ok(file.project)
}

pub fn load(path: &Path) -> CoreResult<Project> {
    from_str(&std::fs::read_to_string(path)?)
}

/// Atomic save.
pub fn save(project: &Project, path: &Path) -> CoreResult<()> {
    let text = to_string(project)?;
    let tmp = path.with_extension("umbra.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_graph::{Grade, GradeOwner, NodeGraph};
    use crate::ids::{ClipId, GradeId};
    use crate::time::{FrameRange, Rational};
    use crate::timeline::{Clip, ClipSource, Generator, Timeline};

    #[test]
    fn roundtrip_preserves_project() -> CoreResult<()> {
        let mut p = Project::new("Roundtrip");
        let mut tl = Timeline::new("Main", Rational::FPS_23_976);
        tl.video_tracks[0].insert_clip(Clip::new(
            "red",
            ClipSource::Generator(Generator::Solid { rgba: [1.0, 0.0, 0.0, 1.0] }),
            FrameRange::new(0, 48),
        ))?;
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        p.grades.push((
            GradeOwner::Clip(ClipId::from_u128(7)),
            Grade {
                id: GradeId::from_u128(9),
                versions: vec![("Version 1".into(), NodeGraph::default_clip_graph())],
                active_version: 0,
                bypass: false,
            },
        ));
        let s = to_string(&p)?;
        assert!(s.contains("UMBRA"));
        let back = from_str(&s)?;
        assert_eq!(back, p);
        Ok(())
    }

    #[test]
    fn rejects_bad_magic_and_future_version() {
        let p = Project::new("x");
        let s = to_string(&p).unwrap_or_default();
        assert!(matches!(
            from_str(&s.replacen("\"UMBRA\"", "\"NOPE\"", 1)),
            Err(CoreError::BadMagic)
        ));
        let future = s.replacen("format_version: 1", "format_version: 999", 1);
        assert!(matches!(from_str(&future), Err(CoreError::UnsupportedVersion { .. })));
    }

    /// M3-17 Accept: Photo page metadata (rating, flag, colour tag, keywords) and adjustments
    /// survive a `.umbra` save and load; a pool without photo settings writes no `photos` key.
    #[test]
    fn photo_metadata_roundtrips() -> CoreResult<()> {
        use crate::project::{ClipColor, MediaItem, MediaKind, MediaMetadata, PhotoSettings};
        let mut p = Project::new("photo");
        let id = crate::ids::MediaId::from_u128(42);
        p.media_pool.items.push(MediaItem {
            id,
            kind: MediaKind::Image,
            path: "still.png".to_owned(),
            name: "still".to_owned(),
            metadata: MediaMetadata::default(),
            proxy_path: None,
            waveform_cache: None,
            fingerprint: None,
            bin: crate::media::MASTER_BIN,
            color: Some(ClipColor::Teal),
        });
        assert!(!to_string(&p)?.contains("photos"));
        let mut s =
            PhotoSettings { media: id, rating: 4, flagged: true, ..PhotoSettings::default() };
        s.keywords = vec!["beach".to_owned(), "sunset".to_owned()];
        s.rotate = 1;
        s.crop = [0.1, 0.0, 0.05, 0.0];
        s.grade.temp = 900.0;
        s.grade.midtone_detail = 35.0;
        p.media_pool.set_photo(s.clone());
        let back = from_str(&to_string(&p)?)?;
        assert_eq!(back.media_pool.photo(id), s);
        assert_eq!(back.media_pool.items[0].color, Some(ClipColor::Teal));
        Ok(())
    }
}
