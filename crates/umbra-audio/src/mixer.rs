//! Timeline audio mixer (EMAD 10, M3-10): clip gain, clip fades and equal-power transition
//! crossfades, track mute and solo, mixed to interleaved stereo at 48 kHz. `MixPlan::render` is
//! the real-time path: it does not allocate, lock or log (HR-02).

use std::sync::Arc;

use umbra_core::ids::MediaId;
use umbra_core::time::Rational;
use umbra_core::timeline::{ClipSource, Speed, Timeline};

/// Engine sample rate (ARCHITECTURE 4: T4 delivers 48 kHz blocks).
pub const RATE: i64 = 48_000;

/// Decoded source audio: interleaved stereo `f32` at [`RATE`].
pub type Source = Arc<[f32]>;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fade {
    /// Length in samples (0 = none).
    pub len: i64,
    /// Equal-power curve (transitions) instead of linear (clip fades).
    pub equal_power: bool,
}

impl Fade {
    fn gain(self, into: i64) -> f32 {
        if self.len <= 0 || into >= self.len {
            return 1.0;
        }
        let t = (into.max(0) as f32 + 0.5) / self.len as f32;
        if self.equal_power { (t * std::f32::consts::FRAC_PI_2).sin() } else { t }
    }
}

#[derive(Debug, Clone)]
pub struct MixClip {
    pub source: Source,
    /// Timeline samples played, `[start, end)` (extended into handles by transitions).
    pub start: i64,
    pub end: i64,
    /// Source frame (stereo pair index) at `start`.
    pub src_start: i64,
    /// Source frames advanced per timeline sample, as a ratio.
    pub speed: (i64, i64),
    pub gain: f32,
    pub fade_in: Fade,
    pub fade_out: Fade,
    /// Volume keyframes (dB over clip frames, M3-13) and timeline samples per frame; the
    /// curve replaces `gain` when present.
    pub volume: Option<(Arc<umbra_core::keyframe::Curve>, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct MixPlan {
    pub tracks: Vec<Vec<MixClip>>,
}

/// Timeline sample of timeline frame `frame` at `fps`.
#[must_use]
pub fn frame_to_sample(frame: i64, fps: Rational) -> i64 {
    if fps.num == 0 { 0 } else { frame * RATE * fps.den / fps.num }
}

/// Timeline frame shown at timeline sample `sample` (`floor(samples * fps / rate)`, EMAD 10).
#[must_use]
pub fn sample_to_frame(sample: i64, fps: Rational) -> i64 {
    if fps.den == 0 { 0 } else { (sample * fps.num).div_euclid(RATE * fps.den) }
}

impl MixPlan {
    /// Build the plan of `tl`'s audio tracks; `source` returns the decoded audio of a media item
    /// (`None` leaves the clip silent).
    pub fn from_timeline(tl: &Timeline, source: &dyn Fn(MediaId) -> Option<Source>) -> Self {
        let fps = tl.frame_rate;
        let solo = tl.audio_tracks.iter().any(|t| t.solo);
        let s = |f: i64| frame_to_sample(f, fps);
        let mut tracks = Vec::new();
        for t in tl.audio_tracks.iter().filter(|t| t.enabled && !t.muted && (!solo || t.solo)) {
            let mut clips = Vec::new();
            for c in t.clips.iter().filter(|c| c.enabled) {
                let ClipSource::Media(id) = c.source else { continue };
                let Some(src) = source(id) else { continue };
                let speed = match c.speed {
                    Speed::Constant(r) if r.den != 0 => (r.num, r.den),
                    // shortcut: speed-ramped audio is muted, varispeed audio comes with M5 audio.
                    _ => continue,
                };
                let mut m = MixClip {
                    source: src,
                    start: s(c.range.start),
                    end: s(c.range.end()),
                    src_start: frame_to_sample(c.source_in, fps),
                    speed,
                    gain: 10f32.powf(c.gain_db / 20.0),
                    fade_in: Fade { len: s(c.fade_in), equal_power: false },
                    fade_out: Fade { len: s(c.fade_out), equal_power: false },
                    volume: c
                        .keyframes
                        .iter()
                        .find(|k| k.name == "volume" && !k.keys.is_empty())
                        .map(|k| (Arc::new(k.clone()), frame_to_sample(1, fps).max(1) as f64)),
                };
                // Transitions on this track replace the clip fade at their edit with an
                // equal-power crossfade over the transition span.
                for tr in &t.transitions {
                    let Some(span) = umbra_core::transition::span(t, tr) else { continue };
                    let fade = Fade { len: s(span.end()) - s(span.start), equal_power: true };
                    if tr.from == Some(c.id) {
                        m.end = s(span.end());
                        m.fade_out = fade;
                    }
                    if tr.to == Some(c.id) {
                        let lead = m.start - s(span.start);
                        m.start -= lead;
                        m.src_start -= lead * speed.0 / speed.1;
                        m.fade_in = fade;
                    }
                }
                clips.push(m);
            }
            tracks.push(clips);
        }
        Self { tracks }
    }

    /// Mix timeline samples `[pos, pos + out.len() / 2)` into interleaved stereo `out`.
    pub fn render(&self, pos: i64, out: &mut [f32]) {
        out.fill(0.0);
        let n = (out.len() / 2) as i64;
        for track in &self.tracks {
            for c in track {
                let (a, b) = (pos.max(c.start), (pos + n).min(c.end));
                let frames = (c.source.len() / 2) as i64;
                // Volume keyframes: evaluated at the block ends, linear in between.
                let db = |t: i64| match &c.volume {
                    Some((k, spf)) => 10f32.powf(k.eval((t - c.start) as f64 / spf) as f32 / 20.0),
                    None => c.gain,
                };
                let (g0, g1) = (db(a), db(b));
                let span = (b - a).max(1) as f32;
                for t in a..b {
                    let src = c.src_start + (t - c.start) * c.speed.0 / c.speed.1;
                    if src < 0 || src >= frames {
                        continue;
                    }
                    let gain = g0 + (g1 - g0) * (t - a) as f32 / span;
                    let g = gain * c.fade_in.gain(t - c.start) * c.fade_out.gain(c.end - 1 - t);
                    let o = ((t - pos) * 2) as usize;
                    let si = (src * 2) as usize;
                    out[o] += c.source[si] * g;
                    out[o + 1] += c.source[si + 1] * g;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_core::time::FrameRange;
    use umbra_core::timeline::{Clip, Transition};

    fn ones(frames: usize) -> Source {
        vec![1.0_f32; frames * 2].into()
    }

    fn timeline_with(clips: &[(i64, i64)]) -> Timeline {
        let mut tl = Timeline::new("T", Rational::FPS_24);
        for (k, (start, len)) in clips.iter().enumerate() {
            let mut c = Clip::new(
                "a",
                ClipSource::Media(MediaId::from_u128(1)),
                FrameRange::new(*start, *len),
            );
            c.source_in = 24 * k as i64 + 24;
            let _ = tl.audio_tracks[0].insert_clip(c);
        }
        tl
    }

    #[test]
    fn gain_fades_and_mute() {
        let mut tl = timeline_with(&[(0, 24)]);
        tl.audio_tracks[0].clips[0].gain_db = -6.0;
        tl.audio_tracks[0].clips[0].fade_in = 12;
        let plan = MixPlan::from_timeline(&tl, &|_| Some(ones(48_000 * 4)));
        let mut out = vec![0.0; 48_000 * 2];
        plan.render(0, &mut out);
        let g = 10f32.powf(-6.0 / 20.0);
        // Linear fade over 0.5 s: half way at 0.25 s; full gain after.
        assert!((out[2 * 12_000] - g * (12_000.5 / 24_000.0)).abs() < 1e-5);
        assert!((out[2 * 30_000] - g).abs() < 1e-6);
        assert_eq!(out[2 * 47_999 + 1], g);
        tl.audio_tracks[0].muted = true;
        assert!(MixPlan::from_timeline(&tl, &|_| Some(ones(10))).tracks.is_empty());
    }

    #[test]
    fn transition_crossfade_is_minus_3_db_each_at_the_cut() {
        let mut tl = timeline_with(&[(0, 24), (24, 24)]);
        let none: umbra_core::trim::MediaLength<'_> = &|_| None;
        let _ = umbra_core::transition::add_transition(
            &mut tl.audio_tracks[0],
            24,
            12,
            Transition::CrossDissolve,
            none,
        );
        let a: Source = [1.0_f32, 0.0].repeat(48_000 * 4).into();
        let b: Source = [0.0_f32, 1.0].repeat(48_000 * 4).into();
        let plan = MixPlan::from_timeline(&tl, &|_| None);
        assert!(plan.tracks[0].is_empty());
        // Outgoing clip on the left channel, incoming on the right.
        let mut plan = MixPlan::from_timeline(&tl, &|_| Some(ones(1)));
        plan.tracks[0][0].source = a;
        plan.tracks[0][1].source = b;
        let mut out = vec![0.0; 2];
        plan.render(48_000, &mut out);
        let db = |x: f32| 20.0 * x.log10();
        assert!((db(out[0]) + 3.01).abs() < 0.01 && (db(out[1]) + 3.01).abs() < 0.01, "{out:?}");
        // Span 36 000..60 000: before it only the outgoing clip sounds.
        plan.render(35_999, &mut out);
        assert_eq!(out, [1.0, 0.0]);
    }

    #[test]
    fn frame_sample_mapping() {
        let fps = Rational::FPS_24;
        assert_eq!(frame_to_sample(24, fps), 48_000);
        assert_eq!(sample_to_frame(47_999, fps), 23);
        assert_eq!(sample_to_frame(48_000, fps), 24);
    }
}
