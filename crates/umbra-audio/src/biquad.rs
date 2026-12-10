//! Biquad design per R. Bristow-Johnson, "Cookbook formulae for audio EQ biquad filter coefficients"
//! (W3C Audio EQ Cookbook). Coefficients are normalized so `a0 = 1`.

/// Normalized biquad coefficients `[b0, b1, b2, a1, a2]` (a0 = 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

/// Filter shapes offered by the Audio page parametric EQ (6 bands + HPF/LPF).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Peaking { gain_db: f64 },
    LowShelf { gain_db: f64 },
    HighShelf { gain_db: f64 },
    LowPass,
    HighPass,
    Notch,
    BandPass,
}

/// Design a biquad at sample rate `fs`, centre/corner `f0` (Hz) and quality `q`.
#[must_use]
pub fn design(shape: Shape, fs: f64, f0: f64, q: f64) -> Coeffs {
    let w0 = std::f64::consts::TAU * (f0 / fs).clamp(1.0e-6, 0.499_9);
    let (sw, cw) = w0.sin_cos();
    let alpha = sw / (2.0 * q.max(1.0e-6));
    let (b0, b1, b2, a0, a1, a2) = match shape {
        Shape::Peaking { gain_db } => {
            let a = 10f64.powf(gain_db / 40.0);
            (
                1.0 + alpha * a,
                -2.0 * cw,
                1.0 - alpha * a,
                1.0 + alpha / a,
                -2.0 * cw,
                1.0 - alpha / a,
            )
        }
        Shape::LowShelf { gain_db } => {
            let a = 10f64.powf(gain_db / 40.0);
            let k = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) - (a - 1.0) * cw + k),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                a * ((a + 1.0) - (a - 1.0) * cw - k),
                (a + 1.0) + (a - 1.0) * cw + k,
                -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                (a + 1.0) + (a - 1.0) * cw - k,
            )
        }
        Shape::HighShelf { gain_db } => {
            let a = 10f64.powf(gain_db / 40.0);
            let k = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) + (a - 1.0) * cw + k),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                a * ((a + 1.0) + (a - 1.0) * cw - k),
                (a + 1.0) - (a - 1.0) * cw + k,
                2.0 * ((a - 1.0) - (a + 1.0) * cw),
                (a + 1.0) - (a - 1.0) * cw - k,
            )
        }
        Shape::LowPass => {
            ((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha)
        }
        Shape::HighPass => {
            ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha)
        }
        Shape::Notch => (1.0, -2.0 * cw, 1.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
        Shape::BandPass => (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
    };
    Coeffs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
}

impl Coeffs {
    /// Magnitude response in dB at frequency `f` (Hz).
    #[must_use]
    pub fn magnitude_db(&self, fs: f64, f: f64) -> f64 {
        let w = std::f64::consts::TAU * f / fs;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
    }
}

/// Transposed direct form II state (one per channel per band). `process` is allocation-free.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tdf2 {
    z1: f64,
    z2: f64,
}

impl Tdf2 {
    #[inline]
    pub fn process(&mut self, c: &Coeffs, x: f64) -> f64 {
        let y = c.b0 * x + self.z1;
        self.z1 = c.b1 * x - c.a1 * y + self.z2;
        self.z2 = c.b2 * x - c.a2 * y;
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaking_hits_gain_at_f0() {
        let c = design(Shape::Peaking { gain_db: 6.0 }, 48_000.0, 1_000.0, 1.0);
        assert!((c.magnitude_db(48_000.0, 1_000.0) - 6.0).abs() < 1e-6);
        assert!(c.magnitude_db(48_000.0, 20.0).abs() < 0.1);
    }

    #[test]
    fn highpass_minus_3db_at_corner_for_butterworth_q() {
        let c = design(Shape::HighPass, 48_000.0, 100.0, std::f64::consts::FRAC_1_SQRT_2);
        assert!((c.magnitude_db(48_000.0, 100.0) + 3.0103).abs() < 0.01);
    }

    #[test]
    fn dc_through_lowpass() {
        let c = design(Shape::LowPass, 48_000.0, 500.0, 0.707);
        let mut s = Tdf2::default();
        let mut y = 0.0;
        for _ in 0..48_000 {
            y = s.process(&c, 1.0);
        }
        assert!((y - 1.0).abs() < 1e-9);
    }
}
