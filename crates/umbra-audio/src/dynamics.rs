//! Dynamics processors (`SPEC_EDIT_MEDIA_AUDIO_DELIVER.md` §5.4). Static gain computer and
//! ballistics follow D. Giannoulis, M. Massberg, J. D. Reiss, "Digital Dynamic Range
//! Compressor Design — A Tutorial and Analysis", JAES 60(6), 2012 (soft-knee, log domain,
//! smooth decoupled peak detector).

/// Static compression curve: output level (dB) for input level `x_db`.
#[must_use]
pub fn compressor_curve(x_db: f32, threshold_db: f32, ratio: f32, knee_db: f32) -> f32 {
    let r = ratio.max(1.0);
    let w = knee_db.max(0.0);
    let d = x_db - threshold_db;
    if 2.0 * d < -w {
        x_db
    } else if 2.0 * d.abs() <= w && w > 0.0 {
        x_db + (1.0 / r - 1.0) * (d + w / 2.0).powi(2) / (2.0 * w)
    } else {
        threshold_db + d / r
    }
}

/// Downward expander / gate static curve: below threshold, attenuate with `ratio` (>= 1),
/// floor at `range_db` (negative).
#[must_use]
pub fn gate_curve(x_db: f32, threshold_db: f32, ratio: f32, range_db: f32) -> f32 {
    if x_db >= threshold_db {
        x_db
    } else {
        let y = threshold_db + (x_db - threshold_db) * ratio.max(1.0);
        y.max(x_db + range_db)
    }
}

/// One-pole smoothing coefficient for a time constant in ms at sample rate `fs`.
#[must_use]
pub fn time_coeff(ms: f32, fs: f32) -> f32 {
    if ms <= 0.0 { 0.0 } else { (-1.0 / (0.001 * ms * fs)).exp() }
}

/// Smooth decoupled peak detector on gain reduction (dB, >= 0).
#[derive(Debug, Clone, Copy, Default)]
pub struct Ballistics {
    y1: f32,
    yl: f32,
}

impl Ballistics {
    #[inline]
    pub fn process(&mut self, gr_db: f32, attack: f32, release: f32) -> f32 {
        self.y1 = gr_db.max(release * self.y1 + (1.0 - release) * gr_db);
        self.yl = attack * self.yl + (1.0 - attack) * self.y1;
        self.yl
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_knee_ratio() {
        assert!((compressor_curve(-30.0, -20.0, 4.0, 0.0) + 30.0).abs() < 1e-6);
        assert!((compressor_curve(-8.0, -20.0, 4.0, 0.0) + 17.0).abs() < 1e-6);
    }

    #[test]
    fn soft_knee_is_continuous() {
        let t = -20.0;
        for w in [6.0f32, 12.0] {
            let lo = compressor_curve(t - w / 2.0 - 1e-3, t, 4.0, w);
            let lo_in = compressor_curve(t - w / 2.0 + 1e-3, t, 4.0, w);
            assert!((lo - lo_in).abs() < 1e-2);
        }
    }

    #[test]
    fn gate_floor() {
        assert!((gate_curve(-80.0, -40.0, 10.0, -30.0) + 110.0).abs() < 1e-6);
        assert!((gate_curve(-30.0, -40.0, 10.0, -30.0) + 30.0).abs() < 1e-6);
    }
}
