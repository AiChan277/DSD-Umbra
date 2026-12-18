//! Timeline interchange (EMAD 9, M3-14): OpenTimelineIO JSON, EDL CMX 3600 and FCPXML 1.10.
//!
//! Export writes one timeline of a project; import adds a new timeline to a project and creates
//! pool items for media paths the pool does not hold yet. Both directions list what the format
//! cannot carry in a [`Report`] (import never fails silently).

mod edl;
mod fcpxml;
mod otio;
pub mod reference;

use crate::error::{CoreError, CoreResult};
use crate::ids::{ClipId, MediaId, TimelineId};
use crate::project::{MediaItem, MediaKind, MediaMetadata, Project};
use crate::time::Rational;
use crate::timeline::{Clip, ClipSource, Timeline, Track, TrackKind};
use crate::transition::TrackTransition;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Otio,
    Edl,
    Fcpxml,
}

impl Format {
    pub const ALL: [Self; 3] = [Self::Otio, Self::Edl, Self::Fcpxml];

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Otio => "otio",
            Self::Edl => "edl",
            Self::Fcpxml => "fcpxml",
        }
    }

    /// Format of a file name by its extension.
    #[must_use]
    pub fn for_path(path: &std::path::Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|f| f.extension() == ext)
    }
}

/// Elements the format could not carry, one line each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub unsupported: Vec<String>,
}

impl Report {
    fn add(&mut self, line: impl Into<String>) {
        let line = line.into();
        if !self.unsupported.contains(&line) {
            self.unsupported.push(line);
        }
    }
}

/// Export timeline `tl` of `project`.
pub fn export(project: &Project, tl: TimelineId, format: Format) -> CoreResult<(String, Report)> {
    let timeline =
        project.timeline(tl).ok_or_else(|| CoreError::NotFound(format!("timeline {tl:?}")))?;
    let mut report = Report::default();
    for c in timeline.video_tracks.iter().chain(&timeline.audio_tracks).flat_map(|t| &t.clips) {
        for what in lost_attributes(c) {
            report.add(format!("{what} of clips are not written"));
        }
    }
    if !timeline.subtitle_tracks.is_empty() {
        report.add("subtitle tracks are not written");
    }
    let text = match format {
        Format::Otio => otio::write(project, timeline, &mut report)?,
        Format::Edl => edl::write(project, timeline, &mut report),
        Format::Fcpxml => fcpxml::write(project, timeline, &mut report),
    };
    Ok((text, report))
}

/// Import `text` as a new timeline named `name` (when the file names none) into `project`.
pub fn import(
    project: &mut Project,
    text: &str,
    format: Format,
    name: &str,
) -> CoreResult<(TimelineId, Report)> {
    let mut report = Report::default();
    let mut b = Builder { project, timeline: None, report: &mut report };
    match format {
        Format::Otio => otio::read(&mut b, text, name)?,
        Format::Edl => edl::read(&mut b, text, name)?,
        Format::Fcpxml => fcpxml::read(&mut b, text, name)?,
    }
    let tl = b.timeline.take().ok_or_else(|| CoreError::Parse("no timeline in the file".into()))?;
    let id = tl.id;
    project.timelines.push(tl);
    Ok((id, report))
}

/// File > Import Timeline as one undoable step: the new timeline (made active) and the pool items
/// it created.
#[derive(Debug)]
pub struct ImportTimeline {
    timeline: Timeline,
    media: Vec<MediaItem>,
    previous_active: Option<TimelineId>,
}

impl ImportTimeline {
    /// Parse `text` against `project` without changing it.
    pub fn new(
        project: &Project,
        text: &str,
        format: Format,
        name: &str,
    ) -> CoreResult<(Self, Report)> {
        let mut copy = project.clone();
        let (id, report) = import(&mut copy, text, format, name)?;
        let timeline = copy
            .timelines
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| CoreError::NotFound("imported timeline".into()))?;
        let media = copy.media_pool.items.split_off(project.media_pool.items.len());
        Ok((Self { timeline, media, previous_active: None }, report))
    }
}

impl crate::command::Command for ImportTimeline {
    fn label(&self) -> String {
        format!("Import Timeline {}", self.timeline.name)
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        self.previous_active = project.active_timeline;
        project.media_pool.items.extend(self.media.iter().cloned());
        project.timelines.push(self.timeline.clone());
        project.active_timeline = Some(self.timeline.id);
        Ok(())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        project.timelines.retain(|t| t.id != self.timeline.id);
        project.media_pool.items.retain(|m| !self.media.iter().any(|n| n.id == m.id));
        project.active_timeline = self.previous_active;
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Clip attributes no interchange format here carries (the formats write constant speed).
fn lost_attributes(c: &Clip) -> Vec<&'static str> {
    let d = Clip::new("", c.source.clone(), c.range);
    let mut out = Vec::new();
    if c.transform != d.transform {
        out.push("transforms and crops");
    }
    if (c.opacity - d.opacity).abs() > f32::EPSILON || c.composite != d.composite {
        out.push("opacity and composite modes");
    }
    if c.gain_db.abs() > f32::EPSILON || c.fade_in != 0 || c.fade_out != 0 {
        out.push("audio gain and fades");
    }
    if !c.effects.is_empty() || !c.keyframes.is_empty() {
        out.push("effects and keyframes");
    }
    if c.link_group.is_some() {
        out.push("A/V links");
    }
    if c.retime != d.retime {
        out.push("retime interpolation");
    }
    out
}

/// Path of a media source, `None` for other sources.
fn media_path(project: &Project, c: &Clip) -> Option<(String, MediaItem)> {
    let ClipSource::Media(id) = c.source else { return None };
    project.media_pool.item(id).map(|m| (m.path.clone(), m.clone()))
}

/// Nominal rate for a floating frame rate as the formats store it.
fn rate_from_f64(fps: f64) -> Rational {
    for r in [Rational::FPS_23_976, Rational::FPS_29_97, Rational::FPS_59_94] {
        if (r.num as f64 / r.den as f64 - fps).abs() < 1e-3 {
            return r;
        }
    }
    Rational { num: fps.round().max(1.0) as i64, den: 1 }
}

fn fps(r: Rational) -> f64 {
    r.num as f64 / r.den.max(1) as f64
}

/// Timeline under construction during an import.
struct Builder<'a> {
    project: &'a mut Project,
    timeline: Option<Timeline>,
    report: &'a mut Report,
}

impl Builder<'_> {
    fn begin(&mut self, name: &str, rate: Rational, start_tc: i64) -> &mut Timeline {
        let mut tl = Timeline::new(name, rate);
        tl.start_timecode_frame = start_tc;
        self.timeline.insert(tl)
    }

    fn tl(&mut self) -> CoreResult<&mut Timeline> {
        self.timeline
            .as_mut()
            .ok_or_else(|| CoreError::Parse("clip before the timeline header".into()))
    }

    /// Track `index` (0-based) of the kind, created with its default name when missing.
    fn track(&mut self, video: bool, index: usize) -> CoreResult<&mut Track> {
        let tl = self.tl()?;
        let (tracks, kind, prefix) = if video {
            (&mut tl.video_tracks, TrackKind::Video, "V")
        } else {
            (&mut tl.audio_tracks, TrackKind::Audio, "A")
        };
        while tracks.len() <= index {
            let n = tracks.len() + 1;
            tracks.push(Track::new(kind, format!("{prefix}{n}")));
        }
        Ok(&mut tracks[index])
    }

    /// Pool item for `path`, created in the Master bin when the pool has none.
    fn media(&mut self, path: &str, name: &str, video: bool) -> MediaId {
        if let Some(m) = self.project.media_pool.items.iter().find(|m| m.path == path) {
            return m.id;
        }
        let kind = crate::media::media_kind_for_path(std::path::Path::new(path))
            .unwrap_or(if video { MediaKind::Video } else { MediaKind::Audio });
        let item = MediaItem {
            id: MediaId::new(),
            kind,
            path: path.to_owned(),
            name: name.to_owned(),
            metadata: MediaMetadata::default(),
            proxy_path: None,
            waveform_cache: None,
            fingerprint: None,
            bin: crate::media::MASTER_BIN,
            color: None,
        };
        let id = item.id;
        self.report.add(format!("media not in the pool was added offline: {path}"));
        self.project.media_pool.items.push(item);
        id
    }

    fn media_start_tc(&self, id: MediaId) -> i64 {
        self.project.media_pool.item(id).map_or(0, |m| m.metadata.start_timecode_frame)
    }

    /// Place `clip` on a track; an overlap is reported, not fatal.
    fn place(&mut self, video: bool, track: usize, clip: Clip) -> CoreResult<Option<ClipId>> {
        let id = clip.id;
        let name = clip.name.clone();
        match self.track(video, track)?.insert_clip(clip) {
            Ok(()) => Ok(Some(id)),
            Err(e) => {
                self.report.add(format!("clip {name} skipped: {e}"));
                Ok(None)
            }
        }
    }

    fn transition(&mut self, video: bool, track: usize, t: TrackTransition) -> CoreResult<()> {
        self.track(video, track)?.transitions.push(t);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
