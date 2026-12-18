//! Retime (EMAD 4.4, M3-15): where a timeline frame of a clip reads its source.
//!
//! A constant speed reads `source_in + offset * speed` (reverse reads backwards from `source_in`).
//! Speed points turn the clip into a time remap ([`Speed::Remap`]): a curve on the clip named
//! [`REMAP`] from clip frame (offset from the clip start) to source frame (offset from
//! `source_in`). Each segment between two speed points has a constant speed (linear keys); a ramp
//! smooths the speed change at a point (Bezier keys with auto tangents).

use crate::error::{CoreError, CoreResult};
use crate::keyframe::{Curve, Interp, Key};
use crate::time::Rational;
use crate::timeline::{Clip, Speed};

/// Name of the clip's time-remap curve.
pub const REMAP: &str = "retime";

fn remap(c: &Clip) -> Option<&Curve> {
    let Speed::Remap(id) = c.speed else { return None };
    c.keyframes.iter().find(|k| k.id == id)
}

/// Fractional source frame shown at `timeline_frame`.
#[must_use]
pub fn source_position(c: &Clip, timeline_frame: i64) -> f64 {
    let offset = (timeline_frame - c.range.start) as f64;
    let rel = match (&c.speed, remap(c)) {
        (Speed::Constant(r), _) if r.den != 0 => offset * r.num as f64 / r.den as f64,
        (_, Some(k)) => k.eval(offset),
        _ => offset,
    };
    c.source_in as f64 + rel
}

/// Source frame for Nearest: the frame the position has reached, counted from `source_in` in the
/// playing direction (50 % shows every frame twice, forwards and in reverse).
#[must_use]
pub fn source_frame(c: &Clip, timeline_frame: i64) -> i64 {
    let rel = source_position(c, timeline_frame) - c.source_in as f64;
    // The epsilon keeps exact positions (1.0 computed as 0.9999999) on their frame.
    c.source_in + (rel + 1e-9_f64.copysign(rel)).trunc() as i64
}

/// Frame Blend: the two source frames around the position and the weight of the second.
#[must_use]
pub fn blend_frames(c: &Clip, timeline_frame: i64) -> (i64, i64, f32) {
    let p = source_position(c, timeline_frame);
    let a = (p + 1e-9).floor();
    (a as i64, a as i64 + 1, (p - a).clamp(0.0, 1.0) as f32)
}

/// Constant speed `speed` (negative = reverse) over the same source frames: reversing starts
/// from the last frame the clip used.
pub fn change_speed(c: &mut Clip, speed: Rational) -> CoreResult<()> {
    if speed.den <= 0 || speed.num == 0 {
        return Err(CoreError::EditRejected("speed must be a non-zero rational".into()));
    }
    let span = |r: Rational| (c.range.duration - 1).max(0) * r.num.abs() / r.den.max(1);
    // First source frame used, whatever the direction.
    let first = match (&c.speed, remap(c)) {
        (Speed::Constant(r), _) if r.num < 0 => c.source_in - span(*r),
        (_, Some(_)) => c.source_in,
        _ => c.source_in,
    };
    c.keyframes.retain(|k| k.name != REMAP);
    c.source_in = if speed.num < 0 { first + span(speed) } else { first };
    c.speed = Speed::Constant(speed);
    Ok(())
}

/// Speed points (clip frames) of a remapped clip; a constant clip has its two ends.
#[must_use]
pub fn speed_points(c: &Clip) -> Vec<f64> {
    remap(c).map_or_else(
        || vec![0.0, c.range.duration as f64],
        |k| k.keys.iter().map(|k| k.t).collect(),
    )
}

/// Segments between speed points: `(from, to, speed)` with speed as a factor (1.0 = 100 %).
#[must_use]
pub fn segments(c: &Clip) -> Vec<(f64, f64, f64)> {
    match remap(c) {
        Some(k) => k
            .keys
            .windows(2)
            .map(|w| (w[0].t, w[1].t, (w[1].v - w[0].v) / (w[1].t - w[0].t)))
            .collect(),
        None => {
            let s = match c.speed {
                Speed::Constant(r) if r.den != 0 => r.num as f64 / r.den as f64,
                _ => 1.0,
            };
            vec![(0.0, c.range.duration as f64, s)]
        }
    }
}

/// Turn a constant-speed clip into a remap with keys at both ends.
fn ensure_remap(c: &mut Clip) -> CoreResult<usize> {
    if let Some(i) = remap(c).and_then(|k| c.keyframes.iter().position(|x| x.id == k.id)) {
        return Ok(i);
    }
    let Speed::Constant(r) = c.speed else {
        return Err(CoreError::NotFound("retime curve".into()));
    };
    let s = r.num as f64 / r.den.max(1) as f64;
    let mut k = Curve::new(REMAP);
    let d = c.range.duration as f64;
    k.set_key(Key { interp: Interp::Linear, ..Key::new(0.0, 0.0) });
    k.set_key(Key { interp: Interp::Linear, ..Key::new(d, d * s) });
    c.speed = Speed::Remap(k.id);
    c.keyframes.retain(|x| x.name != REMAP);
    c.keyframes.push(k);
    Ok(c.keyframes.len() - 1)
}

/// Add a speed point at clip frame `t` (whole frames, inside the clip).
pub fn add_speed_point(c: &mut Clip, t: i64) -> CoreResult<()> {
    if t <= 0 || t >= c.range.duration {
        return Err(CoreError::EditRejected("a speed point must be inside the clip".into()));
    }
    let i = ensure_remap(c)?;
    let k = &mut c.keyframes[i];
    let v = k.eval(t as f64);
    k.set_key(Key { interp: Interp::Linear, ..Key::new(t as f64, v) });
    Ok(())
}

/// Set the speed of segment `index` (a factor, negative = reverse); later points keep their
/// segment speeds, so the source frames after it move.
pub fn set_segment_speed(c: &mut Clip, index: usize, speed: f64) -> CoreResult<()> {
    let i = ensure_remap(c)?;
    let k = &mut c.keyframes[i];
    if index + 1 >= k.keys.len() {
        return Err(CoreError::NotFound(format!("retime segment {index}")));
    }
    let old = k.keys[index + 1].v - k.keys[index].v;
    let new = speed * (k.keys[index + 1].t - k.keys[index].t);
    for key in &mut k.keys[index + 1..] {
        key.v += new - old;
    }
    tangents(k);
    Ok(())
}

/// Ramp on or off at speed point `index`: the speed eases from one segment into the next.
pub fn set_ramp(c: &mut Clip, index: usize, on: bool) -> CoreResult<()> {
    let i = ensure_remap(c)?;
    let k = &mut c.keyframes[i];
    let n = k.keys.len();
    if index >= n {
        return Err(CoreError::NotFound(format!("speed point {index}")));
    }
    // A ramp is the Bezier segments on both sides of the point.
    let interp = if on { Interp::Bezier } else { Interp::Linear };
    k.keys[index].interp = interp;
    if index > 0 {
        k.keys[index - 1].interp = interp;
    }
    tangents(k);
    Ok(())
}

/// Handles of the remap keys: a ramp point (Bezier on both sides) takes the mean of its two
/// segment speeds, every other key keeps the speed of its own segments, so a ramp only bends the
/// curve around its point.
fn tangents(k: &mut Curve) {
    let n = k.keys.len();
    let slope = |a: &Key, b: &Key| (b.v - a.v) / (b.t - a.t);
    for j in 0..n {
        let left =
            (j > 0).then(|| (slope(&k.keys[j - 1], &k.keys[j]), k.keys[j].t - k.keys[j - 1].t));
        let right =
            (j + 1 < n).then(|| (slope(&k.keys[j], &k.keys[j + 1]), k.keys[j + 1].t - k.keys[j].t));
        let ramp =
            j > 0 && k.keys[j].interp == Interp::Bezier && k.keys[j - 1].interp == Interp::Bezier;
        let (sl, sr) = match (left, right) {
            (Some((l, _)), Some((r, _))) if ramp => ((l + r) / 2.0, (l + r) / 2.0),
            (Some((l, _)), Some((r, _))) => (l, r),
            (Some((l, _)), None) => (l, l),
            (None, Some((r, _))) => (r, r),
            (None, None) => (0.0, 0.0),
        };
        let (ld, rd) = (left.map_or(0.0, |x| x.1 / 3.0), right.map_or(0.0, |x| x.1 / 3.0));
        k.keys[j].in_handle = crate::keyframe::Handle { dt: -ld, dv: -sl * ld };
        k.keys[j].out_handle = crate::keyframe::Handle { dt: rd, dv: sr * rd };
    }
}

/// Back to 100 % from the first source frame.
pub fn reset(c: &mut Clip) -> CoreResult<()> {
    let first = source_frame(c, c.range.start).min(source_frame(c, c.range.end() - 1));
    c.keyframes.retain(|k| k.name != REMAP);
    c.speed = Speed::Constant(Rational { num: 1, den: 1 });
    c.source_in = first;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::FrameRange;
    use crate::timeline::{ClipSource, Generator};

    fn clip(dur: i64) -> Clip {
        let mut c = Clip::new(
            "c",
            ClipSource::Generator(Generator::Solid { rgba: [1.0; 4] }),
            FrameRange::new(100, dur),
        );
        c.source_in = 10;
        c
    }

    #[test]
    fn half_speed_nearest_shows_each_source_frame_twice() -> CoreResult<()> {
        let mut c = clip(8);
        change_speed(&mut c, Rational { num: 1, den: 2 })?;
        let f: Vec<i64> = (100..108).map(|t| source_frame(&c, t)).collect();
        assert_eq!(f, [10, 10, 11, 11, 12, 12, 13, 13]);
        // Reverse at 50 % over the same source frames: from the last one back, each twice.
        change_speed(&mut c, Rational { num: -1, den: 2 })?;
        let r: Vec<i64> = (100..108).map(|t| source_frame(&c, t)).collect();
        assert_eq!(r, [13, 13, 12, 12, 11, 11, 10, 10]);
        // Back to forward: the same first frame.
        change_speed(&mut c, Rational { num: 1, den: 1 })?;
        assert_eq!(source_frame(&c, 100), 10);
        Ok(())
    }

    #[test]
    fn frame_blend_weights_between_neighbours() -> CoreResult<()> {
        let mut c = clip(8);
        change_speed(&mut c, Rational { num: 1, den: 2 })?;
        assert_eq!(blend_frames(&c, 101), (10, 11, 0.5));
        assert_eq!(blend_frames(&c, 102), (11, 12, 0.0));
        Ok(())
    }

    #[test]
    fn speed_points_segments_and_ramps() -> CoreResult<()> {
        let mut c = clip(40);
        add_speed_point(&mut c, 20)?;
        assert!(matches!(c.speed, Speed::Remap(_)));
        set_segment_speed(&mut c, 1, 2.0)?;
        let s = segments(&c);
        assert_eq!(s.len(), 2);
        assert!((s[0].2 - 1.0).abs() < 1e-9 && (s[1].2 - 2.0).abs() < 1e-9, "{s:?}");
        // 20 frames at 100 %, then 10 frames at 200 %: 20 + 20 source frames.
        assert_eq!(source_frame(&c, 130), 10 + 20 + 20);
        set_ramp(&mut c, 1, true)?;
        // The ramp eases the speed around the point (1.5x there), the clip start stays at 1x.
        let mid = source_position(&c, 120) - 10.0;
        assert!((mid - 20.0).abs() < 1e-6, "{mid}");
        let k =
            c.keyframes.iter().find(|k| k.name == REMAP).ok_or(CoreError::NotFound("k".into()))?;
        assert!(
            (k.speed(20.0) - 1.5).abs() < 1e-3 && (k.speed(0.5) - 1.0).abs() < 0.05,
            "{}",
            k.speed(0.5)
        );
        assert!((source_position(&c, 140) - 10.0 - 60.0).abs() < 1e-6);
        reset(&mut c)?;
        assert_eq!((source_frame(&c, 100), c.keyframes.len()), (10, 0));
        assert!(add_speed_point(&mut c, 0).is_err());
        Ok(())
    }
}
