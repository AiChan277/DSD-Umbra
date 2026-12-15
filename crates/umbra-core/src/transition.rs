//! Transitions at edit points (EMAD 4.4, M3-08).
//!
//! A transition belongs to a track and names the clips on both sides of a cut, so ripples and
//! moves keep it attached and clips never overlap (I-TL-1). During the transition the outgoing
//! clip plays on past its out point and the incoming clip starts before its in point, both from
//! their media handles.

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};
use crate::ids::ClipId;
use crate::time::FrameRange;
use crate::timeline::{Clip, Timeline, Track, Transition};
use crate::trim::{MediaLength, source_span};

/// Progress curve of a transition (the Inspector's ease presets).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ease {
    #[default]
    Linear,
    In,
    Out,
    InOut,
}

impl Ease {
    #[must_use]
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::In => t * t,
            Self::Out => 1.0 - (1.0 - t) * (1.0 - t),
            Self::InOut => t * t * (3.0 - 2.0 * t),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackTransition {
    pub kind: Transition,
    /// Outgoing clip (ends at the cut); `None` transitions from transparent.
    pub from: Option<ClipId>,
    /// Incoming clip (starts at the cut); `None` transitions to transparent.
    pub to: Option<ClipId>,
    pub duration: i64,
    /// Frames of the transition before the cut (`duration / 2` when centred).
    pub before_cut: i64,
    #[serde(default)]
    pub ease: Ease,
}

/// Default transition length: 1 s at the timeline rate [RM18 p.582].
#[must_use]
pub fn default_duration(tl: &Timeline) -> i64 {
    tl.frame_rate.as_f64().round().max(1.0) as i64
}

fn clip(track: &Track, id: Option<ClipId>) -> Option<&Clip> {
    id.and_then(|id| track.clips.iter().find(|c| c.id == id))
}

/// Timeline frames covered by `tr`, or `None` when its clips no longer meet at a cut.
#[must_use]
pub fn span(track: &Track, tr: &TrackTransition) -> Option<FrameRange> {
    let (a, b) = (clip(track, tr.from), clip(track, tr.to));
    let cut = match (a, b) {
        (Some(a), Some(b)) if a.range.end() == b.range.start => b.range.start,
        (Some(a), None) if tr.to.is_none() => a.range.end(),
        (None, Some(b)) if tr.from.is_none() => b.range.start,
        _ => return None,
    };
    Some(FrameRange::new(cut - tr.before_cut, tr.duration))
}

/// What one track contributes to the frame.
#[derive(Debug, Clone, Copy)]
pub enum Layer<'a> {
    Clip(&'a Clip),
    Transition { from: Option<&'a Clip>, to: Option<&'a Clip>, kind: &'a Transition, progress: f32 },
}

/// Transition progress at `frame`: 0 on the first transition frame, 0.5 in the middle and 1 on
/// the frame after it, shaped by the ease preset.
#[must_use]
pub fn progress(tr: &TrackTransition, span: FrameRange, frame: i64) -> f32 {
    tr.ease.apply((frame - span.start) as f32 / tr.duration.max(1) as f32)
}

/// Layers of the enabled video tracks at `frame`, bottom to top.
#[must_use]
pub fn video_layers_at(tl: &Timeline, frame: i64) -> Vec<Layer<'_>> {
    let mut out = Vec::new();
    for t in tl.video_tracks.iter().filter(|t| t.enabled) {
        let active = t.transitions.iter().find_map(|tr| {
            let s = span(t, tr)?;
            s.contains(frame).then_some((tr, s))
        });
        if let Some((tr, s)) = active {
            let on = |id| clip(t, id).filter(|c| c.enabled);
            out.push(Layer::Transition {
                from: on(tr.from),
                to: on(tr.to),
                kind: &tr.kind,
                progress: progress(tr, s, frame),
            });
        } else if let Some(c) = t.clip_at(frame).filter(|c| c.enabled) {
            out.push(Layer::Clip(c));
        }
    }
    out
}

/// Equal-power audio crossfade gains (outgoing, incoming): -3 dB each at the midpoint.
#[must_use]
pub fn crossfade_gains(progress: f32) -> (f32, f32) {
    let a = progress.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    (a.cos(), a.sin())
}

/// Media frames after the clip's out point (`None` = unlimited, e.g. generators).
fn handle_after(c: &Clip, media: MediaLength<'_>) -> Option<i64> {
    media(c).map(|n| n - c.source_in - source_span(c, c.range.duration))
}

fn handle_before(c: &Clip, media: MediaLength<'_>) -> Option<i64> {
    media(c).map(|_| c.source_in)
}

/// Add `kind` at the cut at `cut` on `track`, centred, replacing a transition already there.
/// Missing handles shorten the transition to the frames available (PAR-EDT-3); returns the
/// duration used.
pub fn add_transition(
    track: &mut Track,
    cut: i64,
    duration: i64,
    kind: Transition,
    media: MediaLength<'_>,
) -> CoreResult<i64> {
    let reject = |m: &str| CoreError::EditRejected(m.to_owned());
    if track.locked {
        return Err(reject("track is locked"));
    }
    let a = track.clips.iter().find(|c| c.range.end() == cut);
    let b = track.clips.iter().find(|c| c.range.start == cut);
    let (before, d) = match (a, b) {
        (None, None) => return Err(reject("no edit point at the playhead")),
        // Clip start or end with nothing beside it: the transition lies inside the clip.
        (None, Some(b)) => (0, duration.min(b.range.duration)),
        (Some(a), None) => {
            let d = duration.min(a.range.duration);
            (d, d)
        }
        (Some(a), Some(b)) => {
            let after_max = handle_after(a, media).unwrap_or(i64::MAX).min(b.range.duration);
            let before_max = handle_before(b, media).unwrap_or(i64::MAX).min(a.range.duration);
            let (want_b, want_a) = (duration / 2, duration - duration / 2);
            if want_b <= before_max && want_a <= after_max {
                (want_b, duration)
            } else {
                let h = want_b.min(before_max).min(after_max);
                (h, 2 * h)
            }
        }
    };
    if d < 1 {
        return Err(reject("insufficient handles for a transition at this edit point"));
    }
    let tr = TrackTransition {
        kind,
        from: a.map(|c| c.id),
        to: b.map(|c| c.id),
        duration: d,
        before_cut: before,
        ease: Ease::Linear,
    };
    track.transitions.retain(|t| t.from != tr.from || t.to != tr.to);
    track.transitions.push(tr);
    prune_track(track);
    Ok(d)
}

/// Drop transitions whose clips no longer meet, that leave their clips' frames, or that overlap
/// an earlier transition on the same track (run after every timeline edit).
pub fn prune_track(track: &mut Track) {
    let mut kept: Vec<(TrackTransition, FrameRange)> = Vec::new();
    for tr in std::mem::take(&mut track.transitions) {
        let Some(s) = span(track, &tr) else { continue };
        let inside = clip(track, tr.from).is_none_or(|c| s.start >= c.range.start)
            && clip(track, tr.to).is_none_or(|c| s.end() <= c.range.end());
        if inside && !kept.iter().any(|(_, k)| k.overlaps(s)) {
            kept.push((tr, s));
        }
    }
    kept.sort_by_key(|(_, s)| s.start);
    track.transitions = kept.into_iter().map(|(t, _)| t).collect();
}

pub fn prune(tl: &mut Timeline) {
    tl.video_tracks.iter_mut().chain(tl.audio_tracks.iter_mut()).for_each(prune_track);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Rational;
    use crate::timeline::{ClipSource, Generator, TrackKind};

    fn solid(start: i64, len: i64) -> Clip {
        Clip::new(
            "s",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            FrameRange::new(start, len),
        )
    }

    fn two_clips() -> Track {
        let mut t = Track::new(TrackKind::Video, "V1");
        let _ = t.insert_clip(solid(0, 48));
        let _ = t.insert_clip(solid(48, 48));
        t
    }

    #[test]
    fn centred_default_and_layers() -> CoreResult<()> {
        let mut tl = Timeline::new("T", Rational::FPS_24);
        tl.video_tracks[0] = two_clips();
        let d = default_duration(&tl);
        assert_eq!(
            add_transition(&mut tl.video_tracks[0], 48, d, Transition::CrossDissolve, &|_| None)?,
            24
        );
        let tr = &tl.video_tracks[0].transitions[0];
        assert_eq!(span(&tl.video_tracks[0], tr), Some(FrameRange::new(36, 24)));
        assert!(matches!(video_layers_at(&tl, 35)[0], Layer::Clip(_)));
        let Layer::Transition { progress, from, to, .. } = video_layers_at(&tl, 48)[0] else {
            return Err(CoreError::EditRejected("expected a transition layer".into()));
        };
        assert!((progress - 0.5).abs() < 1e-6 && from.is_some() && to.is_some());
        assert!(matches!(video_layers_at(&tl, 60)[0], Layer::Clip(_)));
        Ok(())
    }

    #[test]
    fn handles_shorten_or_reject() -> CoreResult<()> {
        let mut t = two_clips();
        // Media of 50 frames: outgoing clip (source 0..48) has 2 handle frames after its out;
        // incoming clip source_in 5 has 5 before its in.
        t.clips[1].source_in = 5;
        let media: MediaLength<'_> = &|_| Some(50);
        assert_eq!(add_transition(&mut t, 48, 24, Transition::CrossDissolve, media)?, 4);
        t.clips[1].source_in = 0;
        assert!(add_transition(&mut t, 48, 24, Transition::CrossDissolve, media).is_err());
        Ok(())
    }

    #[test]
    fn transition_follows_ripple_and_is_pruned_when_clips_part() -> CoreResult<()> {
        let mut t = two_clips();
        add_transition(&mut t, 48, 12, Transition::CrossDissolve, &|_| None)?;
        for c in &mut t.clips {
            c.range.start += 10;
        }
        assert_eq!(span(&t, &t.transitions[0]), Some(FrameRange::new(52, 12)));
        t.clips[1].range.start += 1;
        prune_track(&mut t);
        assert!(t.transitions.is_empty());
        Ok(())
    }

    #[test]
    fn clip_edges_without_neighbour_and_crossfade() -> CoreResult<()> {
        let mut t = two_clips();
        add_transition(&mut t, 0, 24, Transition::CrossDissolve, &|_| None)?;
        assert_eq!(span(&t, &t.transitions[0]), Some(FrameRange::new(0, 24)));
        add_transition(&mut t, 96, 24, Transition::CrossDissolve, &|_| None)?;
        assert_eq!(span(&t, &t.transitions[1]), Some(FrameRange::new(72, 24)));
        let (o, i) = crossfade_gains(0.5);
        assert!((20.0 * o.log10() + 3.0103).abs() < 1e-3 && (o - i).abs() < 1e-6);
        assert_eq!(crossfade_gains(0.0), (1.0, 0.0));
        Ok(())
    }
}
