//! Timeline edit commands (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` section 4, tasks M3-03 to
//! M3-06). Every edit is one undo step: [`TimelineEdit`] stores the active timeline before and
//! after the change.

use crate::command::Command;
use crate::ids::TimelineId;
use crate::project::Project;
use crate::timeline::{Clip, Timeline, Track};
use crate::{CoreError, CoreResult};

/// One undoable change of a timeline: its state before and after.
#[derive(Debug, Clone)]
pub struct TimelineEdit {
    label: String,
    id: TimelineId,
    before: Timeline,
    after: Timeline,
}

impl TimelineEdit {
    /// Record what `edit` does to a copy of the active timeline of `project`.
    pub fn on_active(
        label: impl Into<String>,
        project: &Project,
        edit: impl FnOnce(&mut Timeline) -> CoreResult<()>,
    ) -> CoreResult<Self> {
        let tl = active_timeline(project)?;
        let mut after = tl.clone();
        edit(&mut after)?;
        relink_new_clips(tl, &mut after);
        crate::transition::prune(&mut after);
        Ok(Self { label: label.into(), id: tl.id, before: tl.clone(), after })
    }

    /// Timeline after the edit (tests and previews).
    #[must_use]
    pub const fn after(&self) -> &Timeline {
        &self.after
    }

    fn set(&self, project: &mut Project, tl: &Timeline) -> CoreResult<()> {
        let slot = project
            .timelines
            .iter_mut()
            .find(|t| t.id == self.id)
            .ok_or_else(|| CoreError::NotFound(format!("timeline {:?}", self.id)))?;
        *slot = tl.clone();
        Ok(())
    }
}

impl Command for TimelineEdit {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        self.set(project, &self.after.clone())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        self.set(project, &self.before.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Clips an edit created (split parts, pasted or placed clips) get link groups of their own, so
/// the right half of a cut linked clip is linked to the right half of its partner, not to the left.
fn relink_new_clips(before: &Timeline, after: &mut Timeline) {
    let old: std::collections::HashSet<crate::ids::ClipId> = before
        .video_tracks
        .iter()
        .chain(&before.audio_tracks)
        .flat_map(|t| t.clips.iter().map(|c| c.id))
        .collect();
    let mut next = next_link_group(before).max(next_link_group(after));
    let mut map = std::collections::HashMap::new();
    for c in after
        .video_tracks
        .iter_mut()
        .chain(after.audio_tracks.iter_mut())
        .flat_map(|t| t.clips.iter_mut())
    {
        if let Some(g) = c.link_group
            && !old.contains(&c.id)
        {
            c.link_group = Some(*map.entry(g).or_insert_with(|| {
                next += 1;
                next - 1
            }));
        }
    }
}

/// The active timeline of `project`.
pub fn active_timeline(project: &Project) -> CoreResult<&Timeline> {
    project
        .active_timeline
        .and_then(|id| project.timelines.iter().find(|t| t.id == id))
        .ok_or_else(|| CoreError::EditRejected("no timeline is open".to_owned()))
}

/// `timeline.new_timeline`: a timeline at the project rate with V1 and A1, made active.
#[derive(Debug, Clone)]
pub struct NewTimeline {
    timeline: Timeline,
    previous_active: Option<TimelineId>,
}

impl NewTimeline {
    /// Name it "Timeline N" with the first free N.
    #[must_use]
    pub fn new(project: &Project) -> Self {
        let mut n = project.timelines.len() + 1;
        while project.timelines.iter().any(|t| t.name == format!("Timeline {n}")) {
            n += 1;
        }
        let mut timeline = Timeline::new(format!("Timeline {n}"), project.settings.frame_rate);
        timeline.start_timecode_frame = crate::project::parse_smpte_frames(
            &project.settings.general.timeline_start_timecode,
            project.settings.frame_rate,
        )
        .unwrap_or(0);
        Self { timeline, previous_active: project.active_timeline }
    }
}

impl Command for NewTimeline {
    fn label(&self) -> String {
        format!("New timeline {}", self.timeline.name)
    }
    fn apply(&mut self, project: &mut Project) -> CoreResult<()> {
        project.timelines.push(self.timeline.clone());
        project.active_timeline = Some(self.timeline.id);
        Ok(())
    }
    fn revert(&mut self, project: &mut Project) -> CoreResult<()> {
        project.timelines.retain(|t| t.id != self.timeline.id);
        project.active_timeline = self.previous_active;
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// ---------------------------------------------------------------------------------------------
// M3-04: Insert, Overwrite, Replace, Place on Top, Append, Fit to Fill, Ripple Overwrite.
// ---------------------------------------------------------------------------------------------

/// The four-letter edit set plus the Resolve extras (EMAD 4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Insert,
    Overwrite,
    Replace,
    PlaceOnTop,
    Append,
    FitToFill,
    RippleOverwrite,
    /// Cut page (EMAD 4.9): insert at the edit point nearest the playhead.
    SmartInsert,
    /// Cut page: superimposed over all clips at 150 % zoom, video only.
    CloseUp,
    /// Cut page: superimposed over all clips, aligned by source timecode.
    SourceOverwrite,
}

/// The source side of an edit: what the source viewer has loaded and marked.
#[derive(Debug, Clone, PartialEq)]
pub struct EditSource {
    pub source: crate::timeline::ClipSource,
    pub name: String,
    /// Frames of source media (generators and stills: any length, `None` = unlimited).
    pub media_frames: Option<i64>,
    pub mark_in: Option<i64>,
    /// Inclusive Out frame.
    pub mark_out: Option<i64>,
    pub playhead: i64,
    pub has_video: bool,
    pub has_audio: bool,
    /// Start timecode of the source media in frames (Source Overwrite), 0 for generators.
    pub timecode: i64,
}

/// The timeline side: marks, playhead and source patching (destination tracks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EditTarget {
    pub mark_in: Option<i64>,
    /// Inclusive Out frame.
    pub mark_out: Option<i64>,
    pub playhead: i64,
    /// Destination video track index (V1 = 0); `None` = video not patched.
    pub video_track: Option<usize>,
    /// Destination audio track index (A1 = 0); `None` = audio not patched.
    pub audio_track: Option<usize>,
}

/// Resolved three-point edit: source In, timeline In and duration (and the source duration for
/// Fit to Fill).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreePoint {
    pub source_in: i64,
    pub timeline_in: i64,
    pub duration: i64,
    pub source_duration: i64,
}

/// Three-point rules (EMAD 4.2): any three points define the edit; with all four set the source
/// Out is ignored, except by Fit to Fill which uses both durations. Missing source points default
/// to the clip start and end; a missing timeline In is the playhead, or is back-timed from the
/// timeline Out.
pub fn three_point(src: &EditSource, tgt: &EditTarget, kind: EditKind) -> CoreResult<ThreePoint> {
    let media_end = src.media_frames.map(|n| n - 1);
    let tl_dur = match (tgt.mark_in, tgt.mark_out) {
        (Some(i), Some(o)) if o >= i => Some(o - i + 1),
        _ => None,
    };
    let src_points = (src.mark_in, src.mark_out.or(media_end));
    let src_dur = match src_points {
        (Some(i), Some(o)) => Some(o - i + 1),
        (None, Some(o)) => Some(o + 1),
        _ => None,
    };
    let (source_in, duration) = match (kind, tl_dur) {
        (EditKind::FitToFill, Some(d)) => (src.mark_in.unwrap_or(0), d),
        (EditKind::FitToFill, None) => {
            return Err(CoreError::EditRejected("Fit to Fill needs timeline In and Out".into()));
        }
        (_, Some(d)) if src.mark_in.is_none() && src.mark_out.is_some() => {
            (src.mark_out.unwrap_or(0) - d + 1, d)
        }
        (_, Some(d)) => (src.mark_in.unwrap_or(0), d),
        (_, None) => {
            let i = src.mark_in.unwrap_or(0);
            let d = src_dur
                .map(|sd| if src.mark_in.is_some() { sd } else { sd - i })
                .ok_or_else(|| CoreError::EditRejected("source has no Out and no length".into()))?;
            (i, d)
        }
    };
    let timeline_in = match (tgt.mark_in, tgt.mark_out) {
        (Some(i), _) => i,
        (None, Some(o)) => o - duration + 1,
        (None, None) => tgt.playhead,
    };
    let source_duration = match kind {
        EditKind::FitToFill => {
            src_dur.map_or(duration, |sd| if src.mark_in.is_some() { sd } else { sd - source_in })
        }
        _ => duration,
    };
    if duration <= 0 || source_in < 0 || timeline_in < 0 {
        return Err(CoreError::EditRejected("edit range is empty or before the start".into()));
    }
    if kind != EditKind::FitToFill
        && let Some(end) = media_end
        && source_in + duration - 1 > end
    {
        return Err(CoreError::EditRejected("edit is longer than the source media".into()));
    }
    Ok(ThreePoint { source_in, timeline_in, duration, source_duration })
}

/// Remove `[start, end)` from a track, trimming or splitting clips that cross it.
pub fn clear_range(track: &mut Track, start: i64, end: i64) {
    let mut out = Vec::with_capacity(track.clips.len() + 1);
    for c in track.clips.drain(..) {
        let (cs, ce) = (c.range.start, c.range.end());
        if ce <= start || cs >= end {
            out.push(c);
            continue;
        }
        if cs < start {
            let mut left = c.clone();
            left.range.duration = start - cs;
            out.push(left);
        }
        if ce > end {
            let mut right = c.clone();
            right.id = crate::ids::ClipId::new();
            right.source_in += source_frames(&c, end - cs);
            right.range = crate::time::FrameRange::new(end, ce - end);
            out.push(right);
        }
    }
    track.clips = out;
}

/// Source frames covered by `frames` timeline frames of `clip` (constant speed).
fn source_frames(clip: &Clip, frames: i64) -> i64 {
    match &clip.speed {
        crate::timeline::Speed::Constant(r) if r.den != 0 => frames * r.num / r.den,
        _ => frames,
    }
}

/// Split the clip crossing `frame` into two (blade); no-op on a boundary or gap.
pub fn split_at(track: &mut Track, frame: i64) {
    let Some(i) = track.clips.iter().position(|c| c.range.start < frame && c.range.end() > frame)
    else {
        return;
    };
    let c = track.clips[i].clone();
    let mut right = c.clone();
    right.id = crate::ids::ClipId::new();
    right.source_in += source_frames(&c, frame - c.range.start);
    right.range = crate::time::FrameRange::new(frame, c.range.end() - frame);
    track.clips[i].range.duration = frame - c.range.start;
    track.clips.insert(i + 1, right);
}

/// Move every clip starting at or after `frame` by `delta` frames.
pub fn shift_from(track: &mut Track, frame: i64, delta: i64) {
    for c in track.clips.iter_mut().filter(|c| c.range.start >= frame) {
        c.range.start += delta;
    }
}

/// Tracks that ripple: auto-selected and unlocked.
fn ripple_tracks(tl: &mut Timeline) -> impl Iterator<Item = &mut Track> {
    tl.video_tracks
        .iter_mut()
        .chain(tl.audio_tracks.iter_mut())
        .filter(|t| t.auto_select && !t.locked)
}

fn next_link_group(tl: &Timeline) -> u64 {
    tl.video_tracks
        .iter()
        .chain(&tl.audio_tracks)
        .flat_map(|t| t.clips.iter().filter_map(|c| c.link_group))
        .max()
        .map_or(1, |g| g + 1)
}

fn make_clip(
    src: &EditSource,
    tp: &ThreePoint,
    start: i64,
    kind: EditKind,
    link: Option<u64>,
) -> Clip {
    let mut c = Clip::new(
        src.name.clone(),
        src.source.clone(),
        crate::time::FrameRange::new(start, tp.duration),
    );
    c.source_in = tp.source_in;
    c.link_group = link;
    if kind == EditKind::CloseUp {
        crate::params::set(&mut c, "zoom_x", CLOSE_UP_ZOOM);
        crate::params::set(&mut c, "zoom_y", CLOSE_UP_ZOOM);
    }
    if kind == EditKind::FitToFill && tp.source_duration != tp.duration {
        c.speed = crate::timeline::Speed::Constant(crate::time::Rational {
            num: tp.source_duration,
            den: tp.duration,
        });
    }
    c
}

fn dest<'a>(
    tracks: &'a mut [Track],
    idx: Option<usize>,
    what: &str,
) -> CoreResult<Option<&'a mut Track>> {
    match idx {
        None => Ok(None),
        Some(i) => {
            let t = tracks
                .get_mut(i)
                .ok_or_else(|| CoreError::EditRejected(format!("no {what} track {}", i + 1)))?;
            if t.locked {
                return Err(CoreError::EditRejected(format!("track {} is locked", t.name)));
            }
            Ok(Some(t))
        }
    }
}

/// Apply one edit of the EMAD 4.2 table to `tl`.
pub fn apply_edit(
    tl: &mut Timeline,
    kind: EditKind,
    src: &EditSource,
    tgt: &EditTarget,
) -> CoreResult<()> {
    let tgt = EditTarget {
        video_track: tgt.video_track.filter(|_| src.has_video),
        audio_track: tgt.audio_track.filter(|_| src.has_audio),
        ..*tgt
    };
    if tgt.video_track.is_none() && tgt.audio_track.is_none() {
        return Err(CoreError::EditRejected("no destination track is patched".into()));
    }
    let link =
        (tgt.video_track.is_some() && tgt.audio_track.is_some()).then(|| next_link_group(tl));
    match kind {
        EditKind::Replace => return replace(tl, src, &tgt),
        EditKind::RippleOverwrite => return ripple_overwrite(tl, src, &tgt, link),
        EditKind::SmartInsert => {
            let track = tgt
                .video_track
                .and_then(|i| tl.video_tracks.get(i))
                .or_else(|| tgt.audio_track.and_then(|i| tl.audio_tracks.get(i)));
            let at = track.map_or(0, |t| nearest_edit_point(t, tgt.playhead));
            let tgt = EditTarget { mark_in: Some(at), mark_out: None, ..tgt };
            return apply_edit(tl, EditKind::Insert, src, &tgt);
        }
        EditKind::CloseUp | EditKind::SourceOverwrite => {
            let tgt = EditTarget {
                video_track: tgt.video_track.map(|_| top_track(&tl.video_tracks)),
                audio_track: (kind == EditKind::SourceOverwrite)
                    .then(|| tgt.audio_track.map(|_| top_track(&tl.audio_tracks)))
                    .flatten(),
                ..tgt
            };
            let tp = three_point(src, &tgt, EditKind::Overwrite)?;
            let link = (tgt.video_track.is_some() && tgt.audio_track.is_some())
                .then(|| next_link_group(tl));
            return place_on_top(tl, src, &tgt, &tp, link, kind);
        }
        _ => {}
    }
    let mut tp = three_point(src, &tgt, kind)?;
    match kind {
        EditKind::Append => tp.timeline_in = tl.duration(),
        EditKind::Insert => {
            for t in ripple_tracks(tl) {
                split_at(t, tp.timeline_in);
                shift_from(t, tp.timeline_in, tp.duration);
            }
        }
        EditKind::PlaceOnTop => return place_on_top(tl, src, &tgt, &tp, link, kind),
        _ => {}
    }
    let end = tp.timeline_in + tp.duration;
    if let Some(v) = dest(&mut tl.video_tracks, tgt.video_track, "video")? {
        clear_range(v, tp.timeline_in, end);
        v.insert_clip(make_clip(src, &tp, tp.timeline_in, kind, link))?;
    }
    if let Some(a) = dest(&mut tl.audio_tracks, tgt.audio_track, "audio")? {
        clear_range(a, tp.timeline_in, end);
        a.insert_clip(make_clip(src, &tp, tp.timeline_in, kind, link))?;
    }
    Ok(())
}

/// Place on Top: the first track above the destination with the range free, else a new track.
fn place_on_top(
    tl: &mut Timeline,
    src: &EditSource,
    tgt: &EditTarget,
    tp: &ThreePoint,
    link: Option<u64>,
    kind: EditKind,
) -> CoreResult<()> {
    let range = crate::time::FrameRange::new(tp.timeline_in, tp.duration);
    for (tracks, idx, track_kind, prefix) in [
        (&mut tl.video_tracks, tgt.video_track, crate::timeline::TrackKind::Video, "V"),
        (&mut tl.audio_tracks, tgt.audio_track, crate::timeline::TrackKind::Audio, "A"),
    ] {
        let Some(base) = idx else { continue };
        let free = (base + 1..tracks.len()).find(|&i| {
            !tracks[i].locked && !tracks[i].clips.iter().any(|c| c.range.overlaps(range))
        });
        let i = match free {
            Some(i) => i,
            None => {
                tracks.push(Track::new(track_kind, format!("{prefix}{}", tracks.len() + 1)));
                tracks.len() - 1
            }
        };
        tracks[i].insert_clip(make_clip(src, tp, tp.timeline_in, kind, link))?;
    }
    Ok(())
}

/// Replace: the clip under the playhead takes the source, aligned so the source playhead frame
/// sits at the timeline playhead, keeping the clip's duration and position.
fn replace(tl: &mut Timeline, src: &EditSource, tgt: &EditTarget) -> CoreResult<()> {
    let mut replaced = false;
    for (tracks, idx) in
        [(&mut tl.video_tracks, tgt.video_track), (&mut tl.audio_tracks, tgt.audio_track)]
    {
        let Some(track) = dest(tracks, idx, "destination")? else { continue };
        let Some(i) = track.clips.iter().position(|c| c.range.contains(tgt.playhead)) else {
            continue;
        };
        let c = &mut track.clips[i];
        let source_in = src.playhead - (tgt.playhead - c.range.start);
        if source_in < 0 || src.media_frames.is_some_and(|n| source_in + c.range.duration > n) {
            return Err(CoreError::EditRejected(
                "source has not enough frames around its playhead".into(),
            ));
        }
        c.source = src.source.clone();
        c.name = src.name.clone();
        c.source_in = source_in;
        c.speed = crate::timeline::Speed::default();
        replaced = true;
    }
    if replaced {
        Ok(())
    } else {
        Err(CoreError::EditRejected("no clip under the playhead".into()))
    }
}

/// Ripple Overwrite: the clip under the playhead on the destination track is replaced by the
/// source range and the timeline ripples by the difference in duration.
fn ripple_overwrite(
    tl: &mut Timeline,
    src: &EditSource,
    tgt: &EditTarget,
    link: Option<u64>,
) -> CoreResult<()> {
    let probe = tgt
        .video_track
        .map(|i| (&tl.video_tracks, i))
        .or(tgt.audio_track.map(|i| (&tl.audio_tracks, i)));
    let (tracks, i) =
        probe.ok_or_else(|| CoreError::EditRejected("no destination track".into()))?;
    let target = tracks
        .get(i)
        .and_then(|t| t.clips.iter().find(|c| c.range.contains(tgt.playhead)))
        .map(|c| c.range)
        .ok_or_else(|| CoreError::EditRejected("no clip under the playhead".into()))?;
    let at = EditTarget { mark_in: Some(target.start), mark_out: None, ..*tgt };
    let tp =
        three_point(src, &EditTarget { mark_in: None, mark_out: None, ..at }, EditKind::Overwrite)?;
    let tp = ThreePoint { timeline_in: target.start, ..tp };
    let delta = tp.duration - target.duration;
    for t in ripple_tracks(tl) {
        clear_range(t, target.start, target.end());
        shift_from(t, target.end(), delta);
    }
    let end = tp.timeline_in + tp.duration;
    if let Some(v) = dest(&mut tl.video_tracks, tgt.video_track, "video")? {
        clear_range(v, tp.timeline_in, end);
        v.insert_clip(make_clip(src, &tp, tp.timeline_in, EditKind::RippleOverwrite, link))?;
    }
    if let Some(a) = dest(&mut tl.audio_tracks, tgt.audio_track, "audio")? {
        clear_range(a, tp.timeline_in, end);
        a.insert_clip(make_clip(src, &tp, tp.timeline_in, EditKind::RippleOverwrite, link))?;
    }
    Ok(())
}

/// Close Up zoom (RM21 p.698: "an approximate 150% scaled close up"; the face reframing is
/// PAR-EDT-8).
pub const CLOSE_UP_ZOOM: f64 = 1.5;

/// Cut page Smart Indicator distance: Place On Top snaps to an edit point this close (RM21 p.699).
pub const SMART_SNAP_FRAMES: i64 = 5;

/// The edit point (timeline start, clip start or end) of `track` closest to `frame`; ties go to
/// the earlier point.
#[must_use]
pub fn nearest_edit_point(track: &Track, frame: i64) -> i64 {
    std::iter::once(0)
        .chain(track.clips.iter().flat_map(|c| [c.range.start, c.range.end()]))
        .min_by_key(|&p| ((p - frame).abs(), p))
        .unwrap_or(0)
}

/// Highest track index that holds a clip (0 on an empty timeline): Cut page superimpositions go
/// on the track above it.
fn top_track(tracks: &[Track]) -> usize {
    tracks.iter().rposition(|t| !t.clips.is_empty()).unwrap_or(0)
}

/// Cut page Place On Top (RM21 p.699): above every clip whatever track is selected; without
/// timeline marks the clip snaps to an edit point within [`SMART_SNAP_FRAMES`] of the playhead.
#[must_use]
pub fn cut_place_on_top_target(tl: &Timeline, tgt: &EditTarget) -> EditTarget {
    let mut t = EditTarget {
        video_track: tgt.video_track.map(|_| top_track(&tl.video_tracks)),
        audio_track: tgt.audio_track.map(|_| top_track(&tl.audio_tracks)),
        ..*tgt
    };
    if t.mark_in.is_none() && t.mark_out.is_none() {
        let near = tl
            .video_tracks
            .iter()
            .chain(&tl.audio_tracks)
            .map(|tr| nearest_edit_point(tr, t.playhead))
            .min_by_key(|&p| ((p - t.playhead).abs(), p))
            .filter(|p| (p - t.playhead).abs() <= SMART_SNAP_FRAMES);
        t.mark_in = near;
    }
    t
}

/// Source Overwrite (RM21 p.700) on `tl`: the source range whose timecode matches the timeline
/// In to Out, or the marked source range placed where its timecode falls under the topmost
/// media clip. `media_timecode` gives a media clip's start timecode; no overlap is an error.
pub fn source_overwrite(
    tl: &mut Timeline,
    src: &EditSource,
    tgt: &EditTarget,
    media_timecode: impl Fn(&crate::timeline::ClipSource) -> Option<i64>,
) -> CoreResult<()> {
    let probe = tgt.mark_in.unwrap_or(tgt.playhead);
    // Timeline frame f shows source timecode `origin + f` on the topmost clip under the probe.
    let origin = tl
        .video_tracks
        .iter()
        .rev()
        .chain(&tl.audio_tracks)
        .find_map(|t| t.clips.iter().find(|c| c.range.contains(probe)))
        .and_then(|c| Some(media_timecode(&c.source)? + c.source_in - c.range.start))
        .ok_or_else(|| CoreError::EditRejected("no media clip under the timeline In".into()))?;
    let (src_in, tl_in, dur) = match (tgt.mark_in, tgt.mark_out) {
        (Some(i), Some(o)) if o >= i => (origin + i - src.timecode, i, o - i + 1),
        _ => {
            let i = src.mark_in.unwrap_or(0);
            let o = src.mark_out.or(src.media_frames.map(|n| n - 1)).ok_or_else(|| {
                CoreError::EditRejected("mark the source range for Source Overwrite".into())
            })?;
            (i, src.timecode + i - origin, o - i + 1)
        }
    };
    if src_in < 0 || tl_in < 0 || src.media_frames.is_some_and(|n| src_in + dur > n) {
        return Err(CoreError::EditRejected("source and timeline timecode do not overlap".into()));
    }
    let src = EditSource { mark_in: Some(src_in), mark_out: Some(src_in + dur - 1), ..src.clone() };
    let tgt = EditTarget { mark_in: Some(tl_in), mark_out: None, ..*tgt };
    apply_edit(tl, EditKind::SourceOverwrite, &src, &tgt)
}

/// One undoable edit on the active timeline.
pub fn edit_command(
    project: &Project,
    kind: EditKind,
    src: &EditSource,
    tgt: &EditTarget,
) -> CoreResult<TimelineEdit> {
    TimelineEdit::on_active(format!("{kind:?}"), project, |tl| apply_edit(tl, kind, src, tgt))
}

/// Every track keeps I-TL-1 (sorted, non-overlapping, positive durations).
#[must_use]
pub fn timeline_is_consistent(tl: &Timeline) -> bool {
    tl.video_tracks.iter().chain(&tl.audio_tracks).all(|t| {
        t.is_consistent() && t.clips.iter().all(|c| c.range.duration > 0 && c.range.start >= 0)
    })
}

// ---------------------------------------------------------------------------------------------
// M3-06: blade, delete, ripple delete, lift, extract, clipboard.
// ---------------------------------------------------------------------------------------------

fn all_tracks_mut(tl: &mut Timeline) -> impl Iterator<Item = &mut Track> {
    tl.video_tracks.iter_mut().chain(tl.audio_tracks.iter_mut())
}

fn check(tl: &Timeline) -> CoreResult<()> {
    if timeline_is_consistent(tl) {
        Ok(())
    } else {
        Err(CoreError::EditRejected("the edit would overlap clips on another track".into()))
    }
}

/// Blade at `frame`: cut `ids` when given (a selection), else every auto-selected unlocked track.
pub fn blade_at(tl: &mut Timeline, ids: &[crate::ids::ClipId], frame: i64) -> CoreResult<()> {
    for t in all_tracks_mut(tl).filter(|t| !t.locked) {
        let hit = t.clip_at(frame).map(|c| c.id);
        let cut =
            if ids.is_empty() { t.auto_select } else { hit.is_some_and(|h| ids.contains(&h)) };
        if cut {
            split_at(t, frame);
        }
    }
    Ok(())
}

/// Delete `ids`; with `ripple`, close each gap on the clip's own track and on every
/// auto-selected unlocked track (rejected if that would overlap clips).
pub fn delete_clips(tl: &mut Timeline, ids: &[crate::ids::ClipId], ripple: bool) -> CoreResult<()> {
    let mut removed: Vec<(crate::ids::TrackId, crate::time::FrameRange)> = Vec::new();
    for t in all_tracks_mut(tl) {
        if t.locked && t.clips.iter().any(|c| ids.contains(&c.id)) {
            return Err(CoreError::EditRejected(format!("track {} is locked", t.name)));
        }
        let id = t.id;
        t.clips.retain(|c| {
            let hit = ids.contains(&c.id);
            if hit {
                removed.push((id, c.range));
            }
            !hit
        });
    }
    if removed.is_empty() {
        return Err(CoreError::EditRejected("nothing selected to delete".into()));
    }
    if ripple {
        // Close gaps from the last one backwards so earlier positions stay valid. Linked clips
        // share a range: each distinct range ripples once.
        removed.sort_by_key(|(_, r)| std::cmp::Reverse(r.start));
        removed.dedup_by_key(|(_, r)| *r);
        for (_, r) in &removed {
            for t in all_tracks_mut(tl).filter(|t| t.auto_select && !t.locked) {
                shift_from(t, r.end(), -r.duration);
            }
        }
        check(tl)?;
    }
    Ok(())
}

/// Lift: remove `[start, end)` from the auto-selected unlocked tracks, leaving a gap.
pub fn lift_range(tl: &mut Timeline, start: i64, end: i64) -> CoreResult<()> {
    if end <= start {
        return Err(CoreError::EditRejected("mark an In and Out range first".into()));
    }
    for t in all_tracks_mut(tl).filter(|t| t.auto_select && !t.locked) {
        clear_range(t, start, end);
    }
    Ok(())
}

/// Extract: lift `[start, end)` and close the gap on the auto-selected unlocked tracks.
pub fn extract_range(tl: &mut Timeline, start: i64, end: i64) -> CoreResult<()> {
    lift_range(tl, start, end)?;
    for t in all_tracks_mut(tl).filter(|t| t.auto_select && !t.locked) {
        shift_from(t, end, start - end);
    }
    check(tl)
}

/// Copied clips: (video track?, track index, clip) with starts relative to the earliest clip.
pub type Clipboard = Vec<(bool, usize, Clip)>;

/// Copy `ids` with their track positions.
#[must_use]
pub fn copy_clips(tl: &Timeline, ids: &[crate::ids::ClipId]) -> Clipboard {
    let mut out: Clipboard = Vec::new();
    for (video, tracks) in [(true, &tl.video_tracks), (false, &tl.audio_tracks)] {
        for (i, t) in tracks.iter().enumerate() {
            out.extend(
                t.clips.iter().filter(|c| ids.contains(&c.id)).map(|c| (video, i, c.clone())),
            );
        }
    }
    let first = out.iter().map(|(_, _, c)| c.range.start).min().unwrap_or(0);
    for (_, _, c) in &mut out {
        c.range.start -= first;
    }
    out
}

/// Paste `clips` at `frame` as an overwrite on their original tracks (created if missing), with
/// new clip ids and new link groups.
pub fn paste_clips(tl: &mut Timeline, clips: &Clipboard, frame: i64) -> CoreResult<()> {
    if clips.is_empty() {
        return Err(CoreError::EditRejected("the clipboard is empty".into()));
    }
    let base = next_link_group(tl);
    for (video, index, clip) in clips {
        let (tracks, kind, prefix) = if *video {
            (&mut tl.video_tracks, crate::timeline::TrackKind::Video, "V")
        } else {
            (&mut tl.audio_tracks, crate::timeline::TrackKind::Audio, "A")
        };
        while tracks.len() <= *index {
            let name = format!("{prefix}{}", tracks.len() + 1);
            tracks.push(Track::new(kind, name));
        }
        let t = &mut tracks[*index];
        if t.locked {
            return Err(CoreError::EditRejected(format!("track {} is locked", t.name)));
        }
        let mut c = clip.clone();
        c.id = crate::ids::ClipId::new();
        c.link_group = c.link_group.map(|g| base + g);
        c.range.start += frame;
        clear_range(t, c.range.start, c.range.end());
        t.insert_clip(c)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::UndoStack;

    use crate::time::FrameRange;
    use crate::timeline::{ClipSource, Generator, Speed};

    fn solid_src(frames: i64) -> EditSource {
        EditSource {
            source: ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            name: "src".into(),
            media_frames: Some(frames),
            mark_in: None,
            mark_out: None,
            playhead: 0,
            has_video: true,
            has_audio: true,
            timecode: 0,
        }
    }

    /// V1 and A1 each hold clips "a" [0,10) and "b" [10,20).
    fn two_clip_timeline() -> CoreResult<Timeline> {
        let mut tl = Timeline::new("t", crate::time::Rational::FPS_24);
        for t in [&mut tl.video_tracks[0], &mut tl.audio_tracks[0]] {
            for (name, start) in [("a", 0), ("b", 10)] {
                let mut c = Clip::new(
                    name,
                    ClipSource::Generator(Generator::Solid { rgba: [0.0; 4] }),
                    FrameRange::new(start, 10),
                );
                c.name = name.into();
                t.insert_clip(c)?;
            }
        }
        Ok(tl)
    }

    fn layout(t: &Track) -> Vec<(String, i64, i64)> {
        t.clips.iter().map(|c| (c.name.clone(), c.range.start, c.range.duration)).collect()
    }

    fn patched() -> EditTarget {
        EditTarget { video_track: Some(0), audio_track: Some(0), ..EditTarget::default() }
    }

    fn row(s: &str, a: i64, b: i64) -> (String, i64, i64) {
        (s.to_owned(), a, b)
    }

    #[test]
    fn three_point_rules() -> CoreResult<()> {
        let mut src = solid_src(100);
        src.mark_in = Some(10);
        src.mark_out = Some(19);
        // Source In/Out + playhead.
        let tp = three_point(&src, &EditTarget { playhead: 5, ..patched() }, EditKind::Overwrite)?;
        assert_eq!((tp.source_in, tp.timeline_in, tp.duration), (10, 5, 10));
        // Four points: source Out ignored, timeline range wins.
        let tgt = EditTarget { mark_in: Some(30), mark_out: Some(34), ..patched() };
        let tp = three_point(&src, &tgt, EditKind::Overwrite)?;
        assert_eq!((tp.source_in, tp.timeline_in, tp.duration), (10, 30, 5));
        // Timeline Out only: back-timed.
        let tgt = EditTarget { mark_out: Some(39), ..patched() };
        let tp = three_point(&src, &tgt, EditKind::Overwrite)?;
        assert_eq!((tp.timeline_in, tp.duration), (30, 10));
        // Source Out only with timeline In/Out: back-timed source.
        src.mark_in = None;
        let tgt = EditTarget { mark_in: Some(0), mark_out: Some(4), ..patched() };
        assert_eq!(three_point(&src, &tgt, EditKind::Overwrite)?.source_in, 15);
        // No marks: whole source.
        let tp = three_point(&solid_src(48), &patched(), EditKind::Overwrite)?;
        assert_eq!(tp.duration, 48);
        Ok(())
    }

    #[test]
    fn insert_splits_and_ripples_auto_selected_tracks() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.mark_out = Some(4);
        apply_edit(&mut tl, EditKind::Insert, &src, &EditTarget { playhead: 5, ..patched() })?;
        let want = vec![row("a", 0, 5), row("src", 5, 5), row("a", 10, 5), row("b", 15, 10)];
        assert_eq!(layout(&tl.video_tracks[0]), want);
        assert_eq!(layout(&tl.audio_tracks[0]), want);
        // The right half continues the source of "a".
        assert_eq!(tl.video_tracks[0].clips[2].source_in, 5);
        // A track without auto-select does not move.
        let mut tl = two_clip_timeline()?;
        tl.audio_tracks[0].auto_select = false;
        let tgt = EditTarget { playhead: 5, audio_track: None, ..patched() };
        apply_edit(&mut tl, EditKind::Insert, &src, &tgt)?;
        assert_eq!(layout(&tl.audio_tracks[0]), vec![row("a", 0, 10), row("b", 10, 10)]);
        assert!(timeline_is_consistent(&tl));
        Ok(())
    }

    #[test]
    fn overwrite_replaces_the_range_and_nothing_moves() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.mark_out = Some(5);
        apply_edit(&mut tl, EditKind::Overwrite, &src, &EditTarget { playhead: 7, ..patched() })?;
        let want = vec![row("a", 0, 7), row("src", 7, 6), row("b", 13, 7)];
        assert_eq!(layout(&tl.video_tracks[0]), want);
        assert_eq!(tl.duration(), 20);
        Ok(())
    }

    #[test]
    fn replace_aligns_playheads_and_keeps_duration() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.playhead = 50;
        apply_edit(&mut tl, EditKind::Replace, &src, &EditTarget { playhead: 13, ..patched() })?;
        let c = &tl.video_tracks[0].clips[1];
        assert_eq!((c.name.as_str(), c.range, c.source_in), ("src", FrameRange::new(10, 10), 47));
        // Not enough source frames before the source playhead.
        src.playhead = 1;
        let r =
            apply_edit(&mut tl, EditKind::Replace, &src, &EditTarget { playhead: 13, ..patched() });
        assert!(r.is_err());
        Ok(())
    }

    #[test]
    fn place_on_top_uses_the_first_free_track_or_creates_one() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.has_audio = false;
        src.mark_out = Some(4);
        let tgt = EditTarget { playhead: 2, ..patched() };
        apply_edit(&mut tl, EditKind::PlaceOnTop, &src, &tgt)?;
        assert_eq!(tl.video_tracks.len(), 2);
        assert_eq!(tl.video_tracks[1].name, "V2");
        // V2 is busy at 2..7, so the next one goes to a new V3; at 12 V2 is free.
        apply_edit(&mut tl, EditKind::PlaceOnTop, &src, &tgt)?;
        assert_eq!(tl.video_tracks.len(), 3);
        apply_edit(&mut tl, EditKind::PlaceOnTop, &src, &EditTarget { playhead: 12, ..patched() })?;
        assert_eq!(tl.video_tracks.len(), 3);
        assert_eq!(layout(&tl.video_tracks[1]), vec![row("src", 2, 5), row("src", 12, 5)]);
        assert_eq!(layout(&tl.video_tracks[0]), vec![row("a", 0, 10), row("b", 10, 10)]);
        Ok(())
    }

    #[test]
    fn append_goes_after_the_last_clip() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.mark_out = Some(23);
        apply_edit(&mut tl, EditKind::Append, &src, &EditTarget { playhead: 3, ..patched() })?;
        assert_eq!(tl.video_tracks[0].clips[2].range, FrameRange::new(20, 24));
        assert_eq!(tl.duration(), 44);
        Ok(())
    }

    #[test]
    fn fit_to_fill_retimes_the_source_range() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.mark_in = Some(0);
        src.mark_out = Some(19);
        let tgt = EditTarget { mark_in: Some(0), mark_out: Some(9), ..patched() };
        apply_edit(&mut tl, EditKind::FitToFill, &src, &tgt)?;
        let c = &tl.video_tracks[0].clips[0];
        assert_eq!(c.range, FrameRange::new(0, 10));
        assert_eq!(c.speed, Speed::Constant(crate::time::Rational { num: 20, den: 10 }));
        assert!(apply_edit(&mut tl, EditKind::FitToFill, &src, &patched()).is_err());
        Ok(())
    }

    #[test]
    fn ripple_overwrite_ripples_the_duration_difference() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut src = solid_src(100);
        src.mark_out = Some(3);
        apply_edit(
            &mut tl,
            EditKind::RippleOverwrite,
            &src,
            &EditTarget { playhead: 2, ..patched() },
        )?;
        assert_eq!(layout(&tl.video_tracks[0]), vec![row("src", 0, 4), row("b", 4, 10)]);
        assert_eq!(layout(&tl.audio_tracks[0]), vec![row("src", 0, 4), row("b", 4, 10)]);
        assert_eq!(tl.video_tracks[0].clips[0].link_group, tl.audio_tracks[0].clips[0].link_group);
        Ok(())
    }

    #[test]
    fn locked_destination_rejects_and_patching_follows_source_channels() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        tl.video_tracks[0].locked = true;
        let src = solid_src(5);
        assert!(apply_edit(&mut tl, EditKind::Overwrite, &src, &patched()).is_err());
        let mut tl = two_clip_timeline()?;
        let mut video_only = solid_src(5);
        video_only.has_audio = false;
        apply_edit(&mut tl, EditKind::Overwrite, &video_only, &patched())?;
        assert_eq!(tl.audio_tracks[0].clips[0].name, "a");
        assert_eq!(tl.video_tracks[0].clips[0].name, "src");
        Ok(())
    }

    /// Deterministic xorshift for the property tests (no `rand` dependency).
    pub(crate) struct Rng(pub u64);
    impl Rng {
        pub(crate) fn below(&mut self, n: i64) -> i64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as i64
        }
    }

    /// VG-EDT-001 part 1: random edits keep I-TL-1 and undo restores the prior timeline.
    #[test]
    fn vg_edt_001_random_edits_keep_invariants() -> CoreResult<()> {
        const KINDS: [EditKind; 7] = [
            EditKind::Insert,
            EditKind::Overwrite,
            EditKind::Replace,
            EditKind::PlaceOnTop,
            EditKind::Append,
            EditKind::FitToFill,
            EditKind::RippleOverwrite,
        ];
        let mut rng = Rng(0x5eed_1234);
        let mut p = Project::new("p");
        let mut undo = UndoStack::new(100_000);
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        for _ in 0..2_000 {
            let kind = KINDS[rng.below(7) as usize];
            let mut src = solid_src(50 + rng.below(200));
            src.mark_in = (rng.below(2) == 0).then(|| rng.below(40));
            src.mark_out = (rng.below(2) == 0).then(|| 40 + rng.below(9));
            src.playhead = rng.below(50);
            src.has_audio = rng.below(3) != 0;
            let tl_in = rng.below(400);
            let tgt = EditTarget {
                mark_in: (rng.below(2) == 0).then_some(tl_in),
                mark_out: (rng.below(2) == 0).then(|| tl_in + rng.below(30)),
                playhead: rng.below(400),
                video_track: Some(0),
                audio_track: Some(0),
            };
            let before = active_timeline(&p)?.clone();
            if let Ok(cmd) = edit_command(&p, kind, &src, &tgt) {
                undo.execute(&mut p, Box::new(cmd))?;
                assert!(timeline_is_consistent(active_timeline(&p)?), "{kind:?} broke I-TL-1");
                if rng.below(10) == 0 {
                    undo.undo(&mut p)?;
                    let a = ron::to_string(active_timeline(&p)?)
                        .map_err(|e| CoreError::Serialize(e.to_string()))?;
                    let b =
                        ron::to_string(&before).map_err(|e| CoreError::Serialize(e.to_string()))?;
                    assert_eq!(a, b, "undo of {kind:?} is not exact");
                }
            } else {
                assert_eq!(active_timeline(&p)?, &before, "a rejected edit changed the timeline");
            }
        }
        Ok(())
    }

    #[test]
    fn blade_cuts_auto_selected_tracks_or_the_selection() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        blade_at(&mut tl, &[], 5)?;
        assert_eq!(
            layout(&tl.video_tracks[0]),
            vec![row("a", 0, 5), row("a", 5, 5), row("b", 10, 10)]
        );
        assert_eq!(tl.audio_tracks[0].clips.len(), 3);
        let mut tl = two_clip_timeline()?;
        let b = tl.video_tracks[0].clips[1].id;
        blade_at(&mut tl, &[b], 15)?;
        assert_eq!(tl.video_tracks[0].clips.len(), 3);
        assert_eq!(tl.audio_tracks[0].clips.len(), 2, "unselected audio is not cut");
        Ok(())
    }

    #[test]
    fn delete_lifts_and_ripple_delete_closes_the_gap() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let a = [tl.video_tracks[0].clips[0].id, tl.audio_tracks[0].clips[0].id];
        let mut lifted = tl.clone();
        delete_clips(&mut lifted, &a, false)?;
        assert_eq!(layout(&lifted.video_tracks[0]), vec![row("b", 10, 10)]);
        delete_clips(&mut tl, &a, true)?;
        assert_eq!(layout(&tl.video_tracks[0]), vec![row("b", 0, 10)]);
        assert_eq!(layout(&tl.audio_tracks[0]), vec![row("b", 0, 10)]);
        assert!(delete_clips(&mut tl, &a, true).is_err(), "nothing left to delete");
        Ok(())
    }

    #[test]
    fn lift_and_extract_a_marked_range() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let mut extracted = tl.clone();
        lift_range(&mut tl, 5, 15)?;
        assert_eq!(layout(&tl.video_tracks[0]), vec![row("a", 0, 5), row("b", 15, 5)]);
        extract_range(&mut extracted, 5, 15)?;
        assert_eq!(layout(&extracted.video_tracks[0]), vec![row("a", 0, 5), row("b", 5, 5)]);
        assert_eq!(extracted.video_tracks[0].clips[1].source_in, 5);
        assert!(lift_range(&mut tl, 5, 5).is_err());
        Ok(())
    }

    #[test]
    fn copy_paste_overwrites_at_the_playhead_with_new_ids() -> CoreResult<()> {
        let mut tl = two_clip_timeline()?;
        let a = tl.video_tracks[0].clips[0].id;
        let clip = copy_clips(&tl, &[a]);
        paste_clips(&mut tl, &clip, 15)?;
        assert_eq!(
            layout(&tl.video_tracks[0]),
            vec![row("a", 0, 10), row("b", 10, 5), row("a", 15, 10)]
        );
        assert_ne!(tl.video_tracks[0].clips[2].id, a);
        assert!(paste_clips(&mut tl, &Vec::new(), 0).is_err());
        Ok(())
    }

    /// VG-EDT-001 complete: 10 000 random command sequences over edits, trims, blade, delete,
    /// lift and extract keep I-TL-1, and undo restores the exact prior timeline (RON equality).
    #[test]
    fn vg_edt_001_random_command_sequences() -> CoreResult<()> {
        use crate::trim::{self, TrimSide};
        const KINDS: [EditKind; 7] = [
            EditKind::Insert,
            EditKind::Overwrite,
            EditKind::Replace,
            EditKind::PlaceOnTop,
            EditKind::Append,
            EditKind::FitToFill,
            EditKind::RippleOverwrite,
        ];
        let ron_of =
            |tl: &Timeline| ron::to_string(tl).map_err(|e| CoreError::Serialize(e.to_string()));
        let len = |c: &Clip| match c.source {
            ClipSource::Media(_) => Some(300),
            _ => None,
        };
        let mut rng = Rng(0x0ed1_7001);
        let media = ClipSource::Media(crate::ids::MediaId::new());
        for _ in 0..10_000 {
            let mut p = Project::new("p");
            let mut undo = UndoStack::new(64);
            let c = NewTimeline::new(&p);
            undo.execute(&mut p, Box::new(c))?;
            for _ in 0..8 {
                let before = active_timeline(&p)?.clone();
                let clips: Vec<crate::ids::ClipId> = before
                    .video_tracks
                    .iter()
                    .chain(&before.audio_tracks)
                    .flat_map(|t| t.clips.iter().map(|c| c.id))
                    .collect();
                let pick =
                    |rng: &mut Rng| clips.get(rng.below(clips.len() as i64) as usize).copied();
                let at = rng.below(200);
                let d = rng.below(21) - 10;
                let op = rng.below(9);
                let cmd = match op {
                    0..=2 => {
                        let mut src = solid_src(300);
                        src.source = media.clone();
                        src.mark_in = (rng.below(2) == 0).then(|| rng.below(100));
                        src.mark_out = (rng.below(2) == 0).then(|| 100 + rng.below(50));
                        src.playhead = rng.below(300);
                        src.has_audio = rng.below(3) != 0;
                        let tgt = EditTarget {
                            mark_in: (rng.below(2) == 0).then_some(at),
                            mark_out: (rng.below(2) == 0).then(|| at + rng.below(40)),
                            playhead: at,
                            video_track: Some(0),
                            audio_track: Some(0),
                        };
                        edit_command(&p, KINDS[rng.below(7) as usize], &src, &tgt)
                    }
                    3 => match pick(&mut rng) {
                        Some(id) => TimelineEdit::on_active("trim", &p, |tl| {
                            let ids = trim::linked(tl, id);
                            match rng.below(5) {
                                0 => trim::ripple_trim(tl, &ids, TrimSide::Head, d, &len),
                                1 => trim::ripple_trim(tl, &ids, TrimSide::Tail, d, &len),
                                2 => trim::roll(tl, &ids, d, &len),
                                3 => trim::slip(tl, &ids, d, &len),
                                _ => trim::slide(tl, &ids, d, &len),
                            }
                        }),
                        None => continue,
                    },
                    4 => TimelineEdit::on_active("blade", &p, |tl| blade_at(tl, &[], at)),
                    5 | 6 => match pick(&mut rng) {
                        Some(id) => TimelineEdit::on_active("delete", &p, |tl| {
                            let ids = trim::linked(tl, id);
                            delete_clips(tl, &ids, op == 6)
                        }),
                        None => continue,
                    },
                    7 => TimelineEdit::on_active("lift", &p, |tl| {
                        lift_range(tl, at, at + 1 + rng.below(30))
                    }),
                    _ => TimelineEdit::on_active("extract", &p, |tl| {
                        extract_range(tl, at, at + 1 + rng.below(30))
                    }),
                };
                let Ok(cmd) = cmd else {
                    assert_eq!(
                        active_timeline(&p)?,
                        &before,
                        "a rejected command changed the timeline"
                    );
                    continue;
                };
                undo.execute(&mut p, Box::new(cmd))?;
                let after = active_timeline(&p)?.clone();
                assert!(timeline_is_consistent(&after), "command {op} broke I-TL-1");
                undo.undo(&mut p)?;
                assert_eq!(
                    ron_of(active_timeline(&p)?)?,
                    ron_of(&before)?,
                    "undo of {op} is not exact"
                );
                undo.redo(&mut p)?;
                assert_eq!(active_timeline(&p)?, &after);
            }
        }
        Ok(())
    }

    #[test]
    fn new_timeline_uses_project_rate_and_start_timecode_and_undoes() -> CoreResult<()> {
        let mut p = Project::new("p");
        let mut undo = UndoStack::new(10);
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let tl = active_timeline(&p)?;
        assert_eq!(tl.name, "Timeline 2");
        assert_eq!(tl.frame_rate, p.settings.frame_rate);
        // 01:00:00:00 at the default project rate.
        let fps = p.settings.frame_rate.num / p.settings.frame_rate.den;
        assert_eq!(tl.start_timecode_frame, 3600 * fps);
        undo.undo(&mut p)?;
        assert_eq!(active_timeline(&p)?.name, "Timeline 1");
        Ok(())
    }

    #[test]
    fn timeline_edit_round_trips() -> CoreResult<()> {
        let mut p = Project::new("p");
        let mut undo = UndoStack::new(10);
        let c = NewTimeline::new(&p);
        undo.execute(&mut p, Box::new(c))?;
        let before = active_timeline(&p)?.clone();
        let edit = TimelineEdit::on_active("Rename", &p, |t| {
            t.name = "Cut".into();
            Ok(())
        })?;
        undo.execute(&mut p, Box::new(edit))?;
        assert_eq!(active_timeline(&p)?.name, "Cut");
        undo.undo(&mut p)?;
        assert_eq!(active_timeline(&p)?, &before);
        Ok(())
    }

    /// M3-11 acceptance: a drag of 500 clips is one undo step and its undo takes <= 5 ms; a
    /// pointer gesture groups every command until the release.
    #[test]
    fn drag_of_500_clips_undoes_in_one_step_within_5_ms() -> CoreResult<()> {
        let mut tl = Timeline::new("t", crate::time::Rational::FPS_24);
        let mut ids = Vec::new();
        for k in 0..500 {
            let c = Clip::new(
                format!("c{k}"),
                ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] }),
                FrameRange::new(k * 10, 10),
            );
            ids.push(c.id);
            tl.video_tracks[0].insert_clip(c)?;
        }
        let mut p = Project::new("p");
        p.active_timeline = Some(tl.id);
        p.timelines.push(tl);
        let before = p.timelines[0].clone();
        let none: crate::trim::MediaLength<'_> = &|_| None;
        let mut undo = UndoStack::new(500);
        undo.begin_gesture();
        for _ in 0..3 {
            let cmd =
                TimelineEdit::on_active("Move", &p, |tl| crate::trim::nudge(tl, &ids, 4, none))?;
            undo.execute(&mut p, Box::new(cmd))?;
        }
        undo.end_group();
        assert_eq!(undo.history(), ["Move"]);
        assert_eq!(p.timelines[0].video_tracks[0].clips[0].range.start, 12);
        let t = std::time::Instant::now();
        undo.undo(&mut p)?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert!(ms <= 5.0, "undo took {ms} ms");
        assert_eq!(p.timelines[0], before);
        Ok(())
    }

    fn spans(t: &Track) -> Vec<(String, i64, i64, i64)> {
        t.clips
            .iter()
            .map(|c| (c.name.clone(), c.range.start, c.range.duration, c.source_in))
            .collect()
    }

    /// M3-16: Smart Insert snaps to the nearest edit point, Place On Top (Cut) goes above every
    /// clip and snaps within five frames, Close Up is video only at 150 %.
    #[test]
    fn cut_page_edits_follow_the_smart_indicator() -> CoreResult<()> {
        let tgt = EditTarget {
            playhead: 13,
            video_track: Some(0),
            audio_track: Some(0),
            ..Default::default()
        };
        let mut tl = two_clip_timeline()?;
        apply_edit(&mut tl, EditKind::SmartInsert, &solid_src(4), &tgt)?;
        let v1 = spans(&tl.video_tracks[0]);
        assert_eq!(v1[1], ("src".into(), 10, 4, 0), "{v1:?}");
        assert_eq!(v1[2].1, 14);
        assert_eq!(nearest_edit_point(&tl.video_tracks[0], 2), 0);

        let mut tl = two_clip_timeline()?;
        let far = EditTarget {
            playhead: 30,
            video_track: Some(0),
            audio_track: Some(0),
            ..Default::default()
        };
        let near = cut_place_on_top_target(&tl, &EditTarget { playhead: 12, ..far });
        assert_eq!((near.mark_in, near.video_track), (Some(10), Some(0)));
        assert_eq!(cut_place_on_top_target(&tl, &far).mark_in, None);
        apply_edit(&mut tl, EditKind::PlaceOnTop, &solid_src(3), &near)?;
        apply_edit(&mut tl, EditKind::CloseUp, &solid_src(3), &far)?;
        assert_eq!(spans(&tl.video_tracks[1]), vec![("src".into(), 10, 3, 0)]);
        let up = &tl.video_tracks[2].clips[0];
        assert_eq!((up.range.start, up.range.duration), (30, 3));
        assert!(crate::params::get(up, "zoom_x").is_some_and(|z| (z - CLOSE_UP_ZOOM).abs() < 1e-6));
        assert_eq!(tl.audio_tracks.len(), 2, "Close Up adds no audio");
        Ok(())
    }

    /// M3-16: Source Overwrite places the range whose timecode matches, either from timeline
    /// marks or from source marks.
    #[test]
    fn source_overwrite_aligns_by_timecode() -> CoreResult<()> {
        // Timeline clip "a" shows source timecode 1000 + source_in(0) at frame 0.
        let tc = |s: &ClipSource| {
            matches!(s, ClipSource::Generator(Generator::Solid { rgba }) if rgba[0] == 0.0)
                .then_some(1000)
        };
        let mut src = solid_src(100);
        src.source = ClipSource::Generator(Generator::Solid { rgba: [0.5; 4] });
        src.timecode = 995;
        let base = EditTarget { video_track: Some(0), audio_track: None, ..Default::default() };
        let mut tl = two_clip_timeline()?;
        let marked = EditTarget { mark_in: Some(2), mark_out: Some(5), ..base };
        source_overwrite(&mut tl, &src, &marked, tc)?;
        assert_eq!(spans(&tl.video_tracks[1]), vec![("src".into(), 2, 4, 7)]);

        let mut tl = two_clip_timeline()?;
        let src2 = EditSource { mark_in: Some(10), mark_out: Some(11), ..src.clone() };
        source_overwrite(&mut tl, &src2, &EditTarget { playhead: 3, ..base }, tc)?;
        assert_eq!(spans(&tl.video_tracks[1]), vec![("src".into(), 5, 2, 10)]);

        let early = EditSource { timecode: 2000, ..src };
        assert!(source_overwrite(&mut tl, &early, &marked, tc).is_err());
        Ok(())
    }
}
