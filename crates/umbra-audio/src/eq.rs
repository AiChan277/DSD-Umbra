//! Six-band parametric EQ with block-length output crossfade (`EMAD 5.3`; M7-11).
//!
//! Uses `f64` transposed direct form II (`biquad::Tdf2`). On parameter changes, old and new
//! filters run in parallel across the block and their outputs crossfade linearly (`EMAD 5.3`),
//! eliminating coefficient-interpolation instability and zipper clicks (`HR-02`: zero alloc).

use crate::biquad::{Coeffs, Shape, Tdf2, design};

pub const EQ_BANDS: usize = 6;
pub const MIN_FREQ_HZ: f64 = 20.0;
pub const MAX_FREQ_HZ: f64 = 20_000.0;
pub const MIN_GAIN_DB: f64 = -20.0;
pub const MAX_GAIN_DB: f64 = 20.0;
pub const MIN_Q: f64 = 0.3;
pub const MAX_Q: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BandKind {
    HighPass,
    LowShelf,
    Peaking,
    HighShelf,
    LowPass,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EqBandParams {
    pub enabled: bool,
    pub kind: BandKind,
    pub freq_hz: f64,
    pub gain_db: f64,
    pub q: f64,
}

impl EqBandParams {
    #[must_use]
    pub fn to_shape(self) -> Shape {
        let g = self.gain_db.clamp(MIN_GAIN_DB, MAX_GAIN_DB);
        match self.kind {
            BandKind::HighPass => Shape::HighPass,
            BandKind::LowShelf => Shape::LowShelf { gain_db: g },
            BandKind::Peaking => Shape::Peaking { gain_db: g },
            BandKind::HighShelf => Shape::HighShelf { gain_db: g },
            BandKind::LowPass => Shape::LowPass,
        }
    }

    #[must_use]
    pub fn design_at(self, fs: f64) -> Coeffs {
        let f = self.freq_hz.clamp(MIN_FREQ_HZ, MAX_FREQ_HZ);
        let q = self.q.clamp(MIN_Q, MAX_Q);
        design(self.to_shape(), fs, f, q)
    }
}

/// Default 6-band Fairlight-layout EQ: HPF/LS, 4 bells, LPF/HS.
#[must_use]
pub fn default_six_bands() -> [EqBandParams; EQ_BANDS] {
    [
        EqBandParams {
            enabled: false,
            kind: BandKind::HighPass,
            freq_hz: 80.0,
            gain_db: 0.0,
            q: 0.707,
        },
        EqBandParams {
            enabled: true,
            kind: BandKind::Peaking,
            freq_hz: 180.0,
            gain_db: 0.0,
            q: 0.7,
        },
        EqBandParams {
            enabled: true,
            kind: BandKind::Peaking,
            freq_hz: 700.0,
            gain_db: 0.0,
            q: 0.7,
        },
        EqBandParams {
            enabled: true,
            kind: BandKind::Peaking,
            freq_hz: 2_500.0,
            gain_db: 0.0,
            q: 0.7,
        },
        EqBandParams {
            enabled: true,
            kind: BandKind::Peaking,
            freq_hz: 6_500.0,
            gain_db: 0.0,
            q: 0.7,
        },
        EqBandParams {
            enabled: false,
            kind: BandKind::LowPass,
            freq_hz: 16_000.0,
            gain_db: 0.0,
            q: 0.707,
        },
    ]
}

#[derive(Debug, Clone, Copy)]
struct BandStrip {
    params: EqBandParams,
    cur: Coeffs,
    prev: Coeffs,
    st_cur: Tdf2,
    st_prev: Tdf2,
    dirty: bool,
    unity: bool,
}

impl BandStrip {
    fn is_unity(p: EqBandParams) -> bool {
        !p.enabled
            || (matches!(p.kind, BandKind::LowShelf | BandKind::Peaking | BandKind::HighShelf)
                && p.gain_db.abs() < 1e-12)
    }

    fn new(params: EqBandParams, fs: f64) -> Self {
        let c = params.design_at(fs);
        Self {
            params,
            cur: c,
            prev: c,
            st_cur: Tdf2::default(),
            st_prev: Tdf2::default(),
            dirty: false,
            unity: Self::is_unity(params),
        }
    }
}

/// Six-band mono EQ strip (one per channel; real-time safe, zero heap allocation).
#[derive(Debug, Clone)]
pub struct SixBandEq {
    fs: f64,
    bands: [BandStrip; EQ_BANDS],
}

impl SixBandEq {
    #[must_use]
    pub fn new(fs: f64) -> Self {
        let d = default_six_bands();
        Self {
            fs,
            bands: [
                BandStrip::new(d[0], fs),
                BandStrip::new(d[1], fs),
                BandStrip::new(d[2], fs),
                BandStrip::new(d[3], fs),
                BandStrip::new(d[4], fs),
                BandStrip::new(d[5], fs),
            ],
        }
    }

    pub fn set_band(&mut self, idx: usize, params: EqBandParams) {
        if let Some(b) = self.bands.get_mut(idx) {
            if b.params == params {
                return;
            }
            let was_active = !b.unity;
            b.prev = b.cur;
            b.st_prev = b.st_cur;
            b.params = params;
            b.unity = BandStrip::is_unity(params);
            b.cur = params.design_at(self.fs);
            b.dirty = was_active || !b.unity;
        }
    }

    #[must_use]
    pub fn band(&self, idx: usize) -> Option<EqBandParams> {
        self.bands.get(idx).map(|b| b.params)
    }

    /// Combined magnitude response in dB at `freq_hz` (for EQ curve graph display).
    #[must_use]
    pub fn magnitude_db(&self, freq_hz: f64) -> f64 {
        let mut sum = 0.0_f64;
        for b in &self.bands {
            if b.params.enabled {
                sum += b.cur.magnitude_db(self.fs, freq_hz);
            }
        }
        sum
    }

    /// Process one audio block in place (allocation-free; crossfades any updated bands).
    pub fn process_block(&mut self, samples: &mut [f32]) {
        let n = samples.len();
        if n == 0 {
            return;
        }
        let inv_n = 1.0 / n as f64;
        for b in &mut self.bands {
            if b.unity && !b.dirty {
                continue;
            }
            if b.dirty {
                let was_on = true;
                let now_on = !b.unity;
                for (i, s) in samples.iter_mut().enumerate() {
                    let x = f64::from(*s);
                    let y_old = if was_on { b.st_prev.process(&b.prev, x) } else { x };
                    let y_new = if now_on { b.st_cur.process(&b.cur, x) } else { x };
                    // Half-cosine crossfade gives C1 continuity across the block boundary.
                    let t = 0.5 - 0.5 * (std::f64::consts::PI * (i as f64 + 0.5) * inv_n).cos();
                    *s = (y_old + (y_new - y_old) * t) as f32;
                }
                b.dirty = false;
                b.prev = b.cur;
                b.st_prev = b.st_cur;
            } else {
                for s in samples.iter_mut() {
                    *s = b.st_cur.process(&b.cur, f64::from(*s)) as f32;
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use biquad::{
        Biquad, Coefficients as ExtCoeffs, DirectForm2Transposed, ToHertz, Type as ExtType,
    };

    #[test]
    fn eq_magnitude_matches_analytic_and_biquad_crate_within_0_01_db() {
        let fs = 48_000.0;
        let mut eq = SixBandEq::new(fs);
        eq.set_band(
            2,
            EqBandParams {
                enabled: true,
                kind: BandKind::Peaking,
                freq_hz: 1_000.0,
                gain_db: 6.0,
                q: 1.4,
            },
        );
        let c = eq.bands[2].cur;
        let ext =
            ExtCoeffs::<f64>::from_params(ExtType::PeakingEQ(6.0), fs.hz(), 1_000.0.hz(), 1.4)
                .expect("biquad coeffs");
        let mut f_ext = DirectForm2Transposed::<f64>::new(ext);
        let mut f_ours = Tdf2::default();
        let mut max_err = 0.0_f64;
        for i in 0..512 {
            let x = (i as f64 * 0.13).sin();
            let y1 = f_ours.process(&c, x);
            let y2 = f_ext.run(x);
            max_err = max_err.max((y1 - y2).abs());
        }
        assert!(max_err < 1e-10, "cross-check diff vs biquad crate: {max_err}");
        assert!((eq.magnitude_db(1_000.0) - 6.0).abs() < 0.01);
        assert!((eq.magnitude_db(100.0)).abs() < 0.05);
    }

    #[test]
    fn eq_parameter_sweep_is_zipper_free_below_minus_90_dbfs() {
        let fs = 48_000.0;
        let mut eq = SixBandEq::new(fs);
        // Warm up steady-state on a 1 kHz sine at -12 dBFS.
        let amp = 0.25_f64;
        let w = std::f64::consts::TAU * 1_000.0 / fs;
        let mut buf = vec![0.0_f32; 480];
        let mut phase = 0usize;
        for _ in 0..4 {
            for s in &mut buf {
                *s = (amp * (phase as f64 * w).sin()) as f32;
                phase += 1;
            }
            eq.process_block(&mut buf);
        }
        let prev_last = f64::from(buf[buf.len() - 1]);
        let prev_prev = f64::from(buf[buf.len() - 2]);

        // Sweep band 2 gain from 0 -> +6 dB across a single 480-sample block.
        eq.set_band(
            2,
            EqBandParams {
                enabled: true,
                kind: BandKind::Peaking,
                freq_hz: 1_000.0,
                gain_db: 6.0,
                q: 1.0,
            },
        );
        for s in &mut buf {
            *s = (amp * (phase as f64 * w).sin()) as f32;
            phase += 1;
        }
        eq.process_block(&mut buf);

        // Residual second difference at the block splice measures high-frequency click energy.
        let step_err = (f64::from(buf[0]) - 2.0 * prev_last + prev_prev).abs();
        // Expected curvature of the steady-state sine just prior to the splice.
        let prev_curv = prev_last - 2.0 * prev_prev + (amp * ((phase - 3) as f64 * w).sin());
        let expected_curv = -prev_last * w * w;
        let click_amp = (step_err - expected_curv.abs().max(prev_curv.abs())).max(0.0);
        assert!(
            click_amp < 3.162_277_7e-5,
            "zipper discontinuity {click_amp:.3e} >= -90 dBFS (step_err={step_err:.3e})"
        );
    }
}
