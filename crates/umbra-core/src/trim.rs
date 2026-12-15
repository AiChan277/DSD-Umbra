//! Trimming (`docs/SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` 4.3, task M3-05): ripple, roll, slip and
//! slide with media-handle limits. Every operation works on a copy of the timeline and is
//! rejected when the result breaks I-TL-1 or a handle limit, so a failed trim changes nothing.

use crate::edit::{shift_from, timeline_is_consistent};
use crate::ids::ClipId;
use crate::timeline::{Clip, Speed, Timeline, Track};
use crate::{CoreError, CoreResult};

/// Which side of an edit point a trim acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimSide {
    /// The start of the clip (the incoming side of its edit).
    Head,
    /// The end of the clip (the outgoing side of its edit).
    Tail,
}

/// Length of the source media of a clip in frames; `None` = unlimited (generators, stills).
pub type MediaLength<'a> = &'a dyn Fn(&Clip) -> Option<i64>;

/// Source frames covered by `frames` timeline frames (constant speed, rounded down).
#[must_use]
pub fn source_span(clip: &Clip, frames: i64) -> i64 {
    match &clip.speed {
        Speed::Constant(r) if r.den != 0 => frames * r.num / r.den,
        _ => frames,
    }
}

fn reject(msg: &str) -> CoreError {
    CoreError::EditRejected(msg.to_owned())
}

/// Handle check: the clip uses only frames that exist in its source media.
fn within_handles(clip: &Clip, media: MediaLength<'_>) -> bool {
    if clip.range.duration < 1 || clip.source_in < 0 {
        return false;
    }
    media(clip).is_none_or(|n| clip.source_in + source_span(clip, clip.range.duration) <= n)
}

/// (track kind is video, track index, clip index) of a clip.
fn locate(tl: &Timeline, id: ClipId) -> CoreResult<(bool, usize, usize)> {
    for (video, tracks) in [(true, &tl.video_tracks), (false, &tl.audio_tracks)] {
        for (ti, t) in tracks.iter().enumerate() {
            if let Some(ci) = t.clips.iter().position(|c| c.id == id) {
                return Ok((video, ti, ci));
            }
        }
    }
    Err(CoreError::NotFound(format!("clip {id:?}")))
}

fn track_mut(tl: &mut Timeline, video: bool, ti: usize) -> &mut Track {
    if video { &mut tl.video_tracks[ti] } else { &mut tl.audio_tracks[ti] }
}

/// Clip ids in the same link group as `id` (including `id`), or just `id` when unlinked.
#[must_use]
pub fn linked(tl: &Timeline, id: ClipId) -> Vec<ClipId> {
    let group = tl
        .video_tracks
        .iter()
        .chain(&tl.audio_tracks)
        .flat_map(|t| &t.clips)
        .find(|c| c.id == id)
        .and_then(|c| c.link_group);
    match group {
        None => vec![id],
        Some(g) => tl
            .video_tracks
            .iter()
            .chain(&tl.audio_tracks)
            .flat_map(|t| &t.clips)
            .filter(|c| c.link_group == Some(g))
            .map(|c| c.id)
            .collect(),
    }
}

/// Run `op` on a copy, check I-TL-1 and the handles of every clip in `touched`, then commit.
fn checked(
    tl: &mut Timeline,
    touched: &[ClipId],
    media: MediaLength<'_>,
    op: impl FnOnce(&mut Timeline) -> CoreResult<()>,
) -> CoreResult<()> {
    let mut next = tl.clone();
    op(&mut next)?;
    if !timeline_is_consistent(&next) {
        return Err(reject("trim would overlap another clip"));
    }
    for id in touched {
        let (v, ti, ci) = locate(&next, *id)?;
        let t = if v { &next.video_tracks[ti] } else { &next.audio_tracks[ti] };
        if !within_handles(&t.clips[ci], media) {
            return Err(reject("trim goes past the media handles"));
        }
    }
    *tl = next;
    Ok(())
}

fn ensure_unlocked(tl: &Timeline, ids: &[ClipId]) -> CoreResult<()> {
    for id in ids {
        let (v, ti, _) = locate(tl, *id)?;
        let t = if v { &tl.video_tracks[ti] } else { &tl.audio_tracks[ti] };
        if t.locked {
            return Err(reject(&format!("track {} is locked", t.name)));
        }
    }
    Ok(())
}

/// Ripple trim: change one side of `ids` (a clip and its linked clips) by `delta` frames
/// (positive = later) and move everything after the edit on the auto-selected tracks.
pub fn ripple_trim(
    tl: &mut Timeline,
    ids: &[ClipId],
    side: TrimSide,
    delta: i64,
    media: MediaLength<'_>,
) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    let (v, ti, ci) = locate(tl, *ids.first().ok_or_else(|| reject("nothing to trim"))?)?;
    let end = track_mut(tl, v, ti).clips[ci].range.end();
    checked(tl, ids, media, |tl| {
        for id in ids {
            let (v, ti, ci) = locate(tl, *id)?;
            let c = &mut track_mut(tl, v, ti).clips[ci];
            match side {
                // The clip keeps its start; its first frame moves later by `delta`.
                TrimSide::Head => {
                    c.source_in += source_span(c, delta);
                    c.range.duration -= delta;
                }
                TrimSide::Tail => c.range.duration += delta,
            }
        }
        let shift = if side == TrimSide::Head { -delta } else { delta };
        for t in tl.video_tracks.iter_mut().chain(tl.audio_tracks.iter_mut()) {
            if t.auto_select && !t.locked {
                shift_from(t, end, shift);
            }
        }
        Ok(())
    })
}

/// Roll: move the edit point between the clip `ids` ends at and the clip that starts there by
/// `delta`; the total duration is unchanged.
pub fn roll(
    tl: &mut Timeline,
    ids: &[ClipId],
    delta: i64,
    media: MediaLength<'_>,
) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    let mut touched = ids.to_vec();
    let mut pairs = Vec::new();
    for id in ids {
        let (v, ti, ci) = locate(tl, *id)?;
        let t = if v { &tl.video_tracks[ti] } else { &tl.audio_tracks[ti] };
        let end = t.clips[ci].range.end();
        let next = t.clips.get(ci + 1).filter(|n| n.range.start == end).map(|n| n.id);
        if let Some(n) = next {
            touched.push(n);
        }
        pairs.push((*id, next));
    }
    checked(tl, &touched, media, |tl| {
        for (a, b) in pairs {
            let (v, ti, ci) = locate(tl, a)?;
            track_mut(tl, v, ti).clips[ci].range.duration += delta;
            if let Some(b) = b {
                let (v, ti, ci) = locate(tl, b)?;
                let c = &mut track_mut(tl, v, ti).clips[ci];
                c.range.start += delta;
                c.range.duration -= delta;
                c.source_in += source_span(c, delta);
            }
        }
        Ok(())
    })
}

/// Slip: move the source window of `ids` by `delta` source frames; timeline position unchanged.
pub fn slip(
    tl: &mut Timeline,
    ids: &[ClipId],
    delta: i64,
    media: MediaLength<'_>,
) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    checked(tl, ids, media, |tl| {
        for id in ids {
            let (v, ti, ci) = locate(tl, *id)?;
            track_mut(tl, v, ti).clips[ci].source_in += delta;
        }
        Ok(())
    })
}

/// Slide: move `ids` by `delta`, lengthening one neighbour and shortening the other.
pub fn slide(
    tl: &mut Timeline,
    ids: &[ClipId],
    delta: i64,
    media: MediaLength<'_>,
) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    let mut touched = ids.to_vec();
    let mut plan = Vec::new();
    for id in ids {
        let (v, ti, ci) = locate(tl, *id)?;
        let t = if v { &tl.video_tracks[ti] } else { &tl.audio_tracks[ti] };
        let c = &t.clips[ci];
        let prev =
            ci.checked_sub(1).map(|i| &t.clips[i]).filter(|p| p.range.end() == c.range.start);
        let next = t.clips.get(ci + 1).filter(|n| n.range.start == c.range.end());
        touched.extend(prev.map(|p| p.id).into_iter().chain(next.map(|n| n.id)));
        plan.push((*id, prev.map(|p| p.id), next.map(|n| n.id)));
    }
    checked(tl, &touched, media, |tl| {
        for (id, prev, next) in plan {
            let (v, ti, ci) = locate(tl, id)?;
            track_mut(tl, v, ti).clips[ci].range.start += delta;
            if let Some(p) = prev {
                let (v, ti, ci) = locate(tl, p)?;
                track_mut(tl, v, ti).clips[ci].range.duration += delta;
            }
            if let Some(n) = next {
                let (v, ti, ci) = locate(tl, n)?;
                let c = &mut track_mut(tl, v, ti).clips[ci];
                c.range.start += delta;
                c.range.duration -= delta;
                c.source_in += source_span(c, delta);
            }
        }
        Ok(())
    })
}

/// Move `ids` by `delta` frames without touching neighbours (selection-mode nudge).
pub fn nudge(
    tl: &mut Timeline,
    ids: &[ClipId],
    delta: i64,
    media: MediaLength<'_>,
) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    checked(tl, ids, media, |tl| {
        for id in ids {
            let (v, ti, ci) = locate(tl, *id)?;
            track_mut(tl, v, ti).clips[ci].range.start += delta;
        }
        // Moving can change the order on a track only by overlapping, which `checked` rejects.
        Ok(())
    })
}

/// Blade: cut `ids` (a clip and its linked clips) at `frame`; a frame on a cut or outside the
/// clip changes nothing for that clip.
pub fn blade(tl: &mut Timeline, ids: &[ClipId], frame: i64) -> CoreResult<()> {
    ensure_unlocked(tl, ids)?;
    for id in ids {
        let (v, ti, _) = locate(tl, *id)?;
        crate::edit::split_at(track_mut(tl, v, ti), frame);
    }
    Ok(())
}

/// Length in frames of the source media of `clip` for handle limits (`None` = unlimited).
#[must_use]
pub fn pool_media_length(pool: &crate::project::MediaPool, clip: &Clip) -> Option<i64> {
    use crate::project::MediaKind;
    match &clip.source {
        crate::timeline::ClipSource::Media(id) => pool
            .item(*id)
            .filter(|m| !matches!(m.kind, MediaKind::Image | MediaKind::Vector))
            .map(|m| m.metadata.duration_frames),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::FrameRange;
    use crate::timeline::{ClipSource, TrackKind};

    const MEDIA: i64 = 100;

    fn media_len(c: &Clip) -> Option<i64> {
        matches!(c.source, ClipSource::Media(_)).then_some(MEDIA)
    }

    /// V1: a [0,10) src 10.., b [10,20) src 10.., c [20,30) src 10..; A1 holds linked copies.
    fn tl3() -> CoreResult<(Timeline, [ClipId; 3])> {
        let mut tl = Timeline::new("t", crate::time::Rational::FPS_24);
        let media = ClipSource::Media(crate::ids::MediaId::new());
        let mut ids = [ClipId::new(); 3];
        for (i, name) in ["a", "b", "c"].into_iter().enumerate() {
            let mut v = Clip::new(name, media.clone(), FrameRange::new(i as i64 * 10, 10));
            v.source_in = 10;
            v.link_group = Some(i as u64 + 1);
            let mut a = v.clone();
            a.id = ClipId::new();
            ids[i] = v.id;
            tl.video_tracks[0].insert_clip(v)?;
            tl.audio_tracks[0].insert_clip(a)?;
        }
        Ok((tl, ids))
    }

    fn spans(t: &Track) -> Vec<(i64, i64, i64)> {
        t.clips.iter().map(|c| (c.range.start, c.range.duration, c.source_in)).collect()
    }

    #[test]
    fn ripple_trim_tail_and_head_move_later_clips() -> CoreResult<()> {
        let (mut tl, [a, b, _]) = tl3()?;
        let ids = linked(&tl, a);
        assert_eq!(ids.len(), 2);
        ripple_trim(&mut tl, &ids, TrimSide::Tail, -3, &media_len)?;
        assert_eq!(spans(&tl.video_tracks[0]), vec![(0, 7, 10), (7, 10, 10), (17, 10, 10)]);
        assert_eq!(spans(&tl.audio_tracks[0]), spans(&tl.video_tracks[0]));
        let ids = linked(&tl, b);
        ripple_trim(&mut tl, &ids, TrimSide::Head, 2, &media_len)?;
        assert_eq!(spans(&tl.video_tracks[0]), vec![(0, 7, 10), (7, 8, 12), (15, 10, 10)]);
        assert!(timeline_is_consistent(&tl));
        Ok(())
    }

    #[test]
    fn ripple_trim_respects_handles_and_locks() -> CoreResult<()> {
        let (mut tl, [a, _, _]) = tl3()?;
        let before = tl.clone();
        // Head extend by 11 needs source frame -1.
        assert!(ripple_trim(&mut tl, &[a], TrimSide::Head, -11, &media_len).is_err());
        // Tail extend past frame 100 of the media.
        assert!(ripple_trim(&mut tl, &[a], TrimSide::Tail, 81, &media_len).is_err());
        ripple_trim(&mut tl, &[a], TrimSide::Head, -10, &media_len)?;
        assert_eq!(tl.video_tracks[0].clips[0].source_in, 0);
        let mut locked = before.clone();
        locked.video_tracks[0].locked = true;
        assert!(ripple_trim(&mut locked, &[a], TrimSide::Tail, 1, &media_len).is_err());
        assert_eq!(locked.video_tracks[0].clips, before.video_tracks[0].clips);
        Ok(())
    }

    #[test]
    fn roll_moves_the_edit_point_and_keeps_duration() -> CoreResult<()> {
        let (mut tl, [a, _, _]) = tl3()?;
        roll(&mut tl, &[a], 4, &media_len)?;
        assert_eq!(spans(&tl.video_tracks[0]), vec![(0, 14, 10), (14, 6, 14), (20, 10, 10)]);
        assert_eq!(tl.duration(), 30);
        // b keeps at least one frame.
        assert!(roll(&mut tl, &[a], 6, &media_len).is_err());
        Ok(())
    }

    #[test]
    fn slip_changes_source_only_within_handles() -> CoreResult<()> {
        let (mut tl, [_, b, _]) = tl3()?;
        slip(&mut tl, &[b], -10, &media_len)?;
        assert_eq!(spans(&tl.video_tracks[0])[1], (10, 10, 0));
        assert!(slip(&mut tl, &[b], -1, &media_len).is_err());
        assert!(slip(&mut tl, &[b], 91, &media_len).is_err());
        Ok(())
    }

    #[test]
    fn slide_moves_the_clip_between_its_neighbours() -> CoreResult<()> {
        let (mut tl, [_, b, _]) = tl3()?;
        slide(&mut tl, &[b], 3, &media_len)?;
        assert_eq!(spans(&tl.video_tracks[0]), vec![(0, 13, 10), (13, 10, 10), (23, 7, 13)]);
        assert_eq!(tl.duration(), 30);
        assert!(slide(&mut tl, &[b], 7, &media_len).is_err(), "c would vanish");
        Ok(())
    }

    /// VG-EDT-001 part 2: random trims keep I-TL-1 and handles, or change nothing.
    #[test]
    fn vg_edt_001_random_trims_keep_invariants() -> CoreResult<()> {
        let mut seed = 0x7e57_7417_u64;
        let mut below = |n: i64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as i64
        };
        for _ in 0..200 {
            let (mut tl, _) = tl3()?;
            for _ in 0..20 {
                let clips: Vec<ClipId> = tl.video_tracks[0].clips.iter().map(|c| c.id).collect();
                if clips.is_empty() {
                    break;
                }
                let ids = linked(&tl, clips[below(clips.len() as i64) as usize]);
                let delta = below(25) - 12;
                let before = tl.clone();
                let r = match below(6) {
                    0 => ripple_trim(&mut tl, &ids, TrimSide::Head, delta, &media_len),
                    1 => ripple_trim(&mut tl, &ids, TrimSide::Tail, delta, &media_len),
                    2 => roll(&mut tl, &ids, delta, &media_len),
                    3 => slip(&mut tl, &ids, delta, &media_len),
                    4 => slide(&mut tl, &ids, delta, &media_len),
                    _ => nudge(&mut tl, &ids, delta, &media_len),
                };
                if r.is_err() {
                    assert_eq!(tl, before, "a rejected trim changed the timeline");
                }
                assert!(timeline_is_consistent(&tl));
                for c in tl.video_tracks.iter().chain(&tl.audio_tracks).flat_map(|t| &t.clips) {
                    assert!(within_handles(c, &media_len));
                }
            }
        }
        Ok(())
    }

    #[test]
    fn generators_have_no_handle_limit_and_nudge_rejects_overlap() -> CoreResult<()> {
        let mut tl = Timeline::new("t", crate::time::Rational::FPS_24);
        tl.video_tracks.push(Track::new(TrackKind::Video, "V2"));
        let g = Clip::new(
            "g",
            ClipSource::Generator(crate::timeline::Generator::Solid { rgba: [1.0; 4] }),
            FrameRange::new(0, 10),
        );
        let id = g.id;
        tl.video_tracks[0].insert_clip(g)?;
        ripple_trim(&mut tl, &[id], TrimSide::Tail, 500, &media_len)?;
        assert_eq!(tl.video_tracks[0].clips[0].range.duration, 510);
        nudge(&mut tl, &[id], 5, &media_len)?;
        assert_eq!(tl.video_tracks[0].clips[0].range.start, 5);
        assert!(nudge(&mut tl, &[id], -6, &media_len).is_err());
        Ok(())
    }
}
