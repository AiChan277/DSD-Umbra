//! Frame-exact time.
//!
//! Editorial time is **integer frames at the timeline rate**; audio is
//! **integer samples at the project sample rate**. Floating-point seconds are
//! never stored (spec `SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §2.1). Conversions
//! between rates round half-to-even through 128-bit intermediates so that
//! 23.976/29.97/59.94 NTSC rates never drift.

use crate::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

/// A positive rational number, e.g. a frame rate `24000/1001`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rational {
    pub num: i64,
    pub den: i64,
}

impl Rational {
    /// Construct and reduce. `den` must be > 0.
    pub fn new(num: i64, den: i64) -> CoreResult<Self> {
        if den <= 0 {
            return Err(CoreError::InvalidRational { num, den });
        }
        let g = gcd(num.unsigned_abs(), den.unsigned_abs()).max(1);
        // g divides both, so the casts are lossless.
        let g = i64::try_from(g).map_err(|_| CoreError::InvalidRational { num, den })?;
        Ok(Self { num: num / g, den: den / g })
    }

    pub const FPS_23_976: Self = Self { num: 24000, den: 1001 };
    pub const FPS_24: Self = Self { num: 24, den: 1 };
    pub const FPS_25: Self = Self { num: 25, den: 1 };
    pub const FPS_29_97: Self = Self { num: 30000, den: 1001 };
    pub const FPS_30: Self = Self { num: 30, den: 1 };
    pub const FPS_50: Self = Self { num: 50, den: 1 };
    pub const FPS_59_94: Self = Self { num: 60000, den: 1001 };
    pub const FPS_60: Self = Self { num: 60, den: 1 };

    /// Value as `f64` (display only — never store the result).
    #[must_use]
    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }
}

const fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// Rescale `value` units of `from` rate into units of `to` rate, rounding half to even.
/// `units_to = value * (to / from)`.
#[must_use]
pub fn rescale(value: i64, from: Rational, to: Rational) -> i64 {
    // value [from-units] * (to.num/to.den) / (from.num/from.den)
    let n = i128::from(value) * i128::from(to.num) * i128::from(from.den);
    let d = i128::from(to.den) * i128::from(from.num);
    if d == 0 {
        return 0;
    }
    let q = n.div_euclid(d);
    let r = n.rem_euclid(d);
    let twice = 2 * r;
    let rounded = if twice > d || (twice == d && q % 2 != 0) { q + 1 } else { q };
    i64::try_from(rounded).unwrap_or(if rounded > 0 { i64::MAX } else { i64::MIN })
}

/// A frame index at a known rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FrameTime(pub i64);

/// Half-open frame range `[start, start + duration)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FrameRange {
    pub start: i64,
    pub duration: i64,
}

impl FrameRange {
    #[must_use]
    pub const fn new(start: i64, duration: i64) -> Self {
        Self { start, duration }
    }
    #[must_use]
    pub const fn end(self) -> i64 {
        self.start + self.duration
    }
    #[must_use]
    pub const fn contains(self, frame: i64) -> bool {
        frame >= self.start && frame < self.end()
    }
    #[must_use]
    pub const fn overlaps(self, other: Self) -> bool {
        self.start < other.end() && other.start < self.end()
    }
}

/// SMPTE timecode string for a frame at `rate` (non-drop for integer rates,
/// drop-frame `;` separator for 29.97/59.94 per SMPTE ST 12-1).
#[must_use]
pub fn timecode(frame: i64, rate: Rational) -> String {
    let fps_nominal = ((rate.num + rate.den - 1) / rate.den).max(1);
    let drop = rate.den == 1001 && (fps_nominal == 30 || fps_nominal == 60);
    let mut f = frame.max(0);
    if drop {
        let drop_frames = if fps_nominal == 30 { 2 } else { 4 };
        let frames_per_10min = fps_nominal * 600 - drop_frames * 9;
        let frames_per_min = fps_nominal * 60 - drop_frames;
        let d = f / frames_per_10min;
        let m = f % frames_per_10min;
        let adj =
            if m > drop_frames { drop_frames * ((m - drop_frames) / frames_per_min) } else { 0 };
        f += drop_frames * 9 * d + adj;
    }
    let ff = f % fps_nominal;
    let total_s = f / fps_nominal;
    let sep = if drop { ';' } else { ':' };
    format!("{:02}:{:02}:{:02}{}{:02}", total_s / 3600, (total_s / 60) % 60, total_s % 60, sep, ff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rational_reduces() -> CoreResult<()> {
        assert_eq!(Rational::new(48, 2)?, Rational::FPS_24);
        assert!(Rational::new(1, 0).is_err());
        Ok(())
    }

    #[test]
    fn rescale_frames_to_samples_is_exact() {
        // 1 frame at 24000/1001 = 2002 samples at 48 kHz exactly.
        let sr = Rational { num: 48000, den: 1 };
        assert_eq!(rescale(1, Rational::FPS_23_976, sr), 2002);
        assert_eq!(rescale(24, Rational::FPS_24, sr), 48000);
    }

    #[test]
    fn drop_frame_timecode() {
        // Frame 1800 at 29.97 DF is 00:01:00;02 (frames 0 and 1 skipped).
        assert_eq!(timecode(1800, Rational::FPS_29_97), "00:01:00;02");
        assert_eq!(timecode(17982, Rational::FPS_29_97), "00:10:00;00");
        assert_eq!(timecode(25, Rational::FPS_25), "00:00:01:00");
    }

    #[test]
    fn ranges() {
        let a = FrameRange::new(0, 10);
        assert!(a.contains(9) && !a.contains(10));
        assert!(a.overlaps(FrameRange::new(9, 5)));
        assert!(!a.overlaps(FrameRange::new(10, 5)));
    }
}
