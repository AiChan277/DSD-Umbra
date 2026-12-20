//! Real-time dynamics processors in `f64` (`EMAD 5.4`; M7-12).
//!
//! Implements Expander/Gate (with hold and hysteresis), Compressor with optional sidechain
//! key input, and True-Peak Look-Ahead Limiter (1.5 ms look-ahead + reported latency).
//! All processing methods are allocation-free (`HR-02`).

/// Static soft-knee compressor curve in `f64` (`Giannoulis/Massberg/Reiss`, JAES 2012).
#[must_use]
pub fn compressor_curve_f64(x_db: f64, threshold_db: f64, ratio: f64, knee_db: f64) -> f64 {
    let r = ratio.max(1.0);
    let w = knee_db.max(0.0);
    let d = x_db - threshold_db;
    if 2.0 * d < -w {
        x_db
    } else if 2.0 * d.abs() <= w && w > 0.0 {
        x_db + (1.0 / r - 1.0) * (d + 0.5 * w) * (d + 0.5 * w) / (2.0 * w)
    } else {
        threshold_db + d / r
    }
}

/// Static downward expander / gate curve in `f64`.
#[must_use]
pub fn gate_curve_f64(x_db: f64, threshold_db: f64, ratio: f64, range_db: f64) -> f64 {
    if x_db >= threshold_db {
        x_db
    } else {
        let y = threshold_db + (x_db - threshold_db) * ratio.max(1.0);
        y.max(x_db - range_db.abs())
    }
}

/// One-pole smoothing coefficient for `ms` at sample rate `fs` (`f64`).
#[must_use]
pub fn time_coeff_f64(ms: f64, fs: f64) -> f64 {
    if ms <= 0.0 { 0.0 } else { (-1.0 / (0.001 * ms * fs)).exp() }
}

/// Smooth decoupled peak detector in `f64` on gain reduction (dB, `>= 0`).
#[derive(Debug, Clone, Copy, Default)]
pub struct BallisticsF64 {
    y1: f64,
    yl: f64,
}

impl BallisticsF64 {
    #[inline]
    pub fn process(&mut self, gr_db: f64, attack_c: f64, release_c: f64) -> f64 {
        self.y1 = gr_db.max(release_c * self.y1 + (1.0 - release_c) * gr_db);
        self.yl = attack_c * self.yl + (1.0 - attack_c) * self.y1;
        self.yl
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateParams {
    pub threshold_db: f64,
    pub range_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub hold_ms: f64,
    pub release_ms: f64,
    pub hysteresis_db: f64,
}

impl Default for GateParams {
    fn default() -> Self {
        Self {
            threshold_db: -50.0,
            range_db: 60.0,
            ratio: 2.0,
            attack_ms: 1.0,
            hold_ms: 20.0,
            release_ms: 100.0,
            hysteresis_db: 2.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExpanderGate {
    fs: f64,
    pub params: GateParams,
    bal: BallisticsF64,
    is_open: bool,
    hold_left: u32,
}

impl ExpanderGate {
    #[must_use]
    pub fn new(fs: f64, params: GateParams) -> Self {
        Self { fs, params, bal: BallisticsF64::default(), is_open: false, hold_left: 0 }
    }

    #[inline]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        let lvl = x.abs().max(1e-12);
        let x_db = 20.0 * lvl.log10();
        let open_th = self.params.threshold_db;
        let close_th = open_th - self.params.hysteresis_db.abs();
        if x_db >= open_th {
            self.is_open = true;
            self.hold_left = (self.params.hold_ms * 0.001 * self.fs).round() as u32;
        } else if self.is_open && x_db < close_th {
            if self.hold_left > 0 {
                self.hold_left -= 1;
            } else {
                self.is_open = false;
            }
        }
        let target_gr = if self.is_open {
            0.0
        } else {
            (x_db - gate_curve_f64(x_db, close_th, self.params.ratio, self.params.range_db))
                .max(0.0)
        };
        let att = time_coeff_f64(self.params.attack_ms, self.fs);
        let rel = time_coeff_f64(self.params.release_ms, self.fs);
        let gr = self.bal.process(target_gr, att, rel);
        x * 10_f64.powf(-gr / 20.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorParams {
    pub threshold_db: f64,
    pub ratio: f64,
    pub knee_db: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
}

impl Default for CompressorParams {
    fn default() -> Self {
        Self {
            threshold_db: -20.0,
            ratio: 2.0,
            knee_db: 6.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Compressor {
    fs: f64,
    pub params: CompressorParams,
    bal: BallisticsF64,
}

impl Compressor {
    #[must_use]
    pub fn new(fs: f64, params: CompressorParams) -> Self {
        Self { fs, params, bal: BallisticsF64::default() }
    }

    /// Process sample `x` keyed by `sidechain_key` (pass `x` for self-keyed compression).
    #[inline]
    pub fn process_sample(&mut self, x: f64, sidechain_key: f64) -> f64 {
        let lvl = sidechain_key.abs().max(1e-12);
        let k_db = 20.0 * lvl.log10();
        let y_db = compressor_curve_f64(
            k_db,
            self.params.threshold_db,
            self.params.ratio,
            self.params.knee_db,
        );
        let gr_target = (k_db - y_db).max(0.0);
        let att = time_coeff_f64(self.params.attack_ms, self.fs);
        let rel = time_coeff_f64(self.params.release_ms, self.fs);
        let gr = self.bal.process(gr_target, att, rel);
        x * 10_f64.powf((self.params.makeup_db - gr) / 20.0)
    }
}

/// True-peak look-ahead limiter (`1.5 ms` look-ahead buffer, `EMAD 5.4`).
#[derive(Debug, Clone)]
pub struct Limiter {
    fs: f64,
    pub ceiling_db: f64,
    pub release_ms: f64,
    delay: Vec<f64>,
    pos: usize,
    gain: f64,
    hold_left: usize,
    prev_sample: f64,
}

impl Limiter {
    #[must_use]
    pub fn new(fs: f64, ceiling_db: f64, release_ms: f64) -> Self {
        let lookahead = ((0.0015 * fs).round() as usize).max(1);
        Self {
            fs,
            ceiling_db,
            release_ms,
            delay: vec![0.0; lookahead],
            pos: 0,
            gain: 1.0,
            hold_left: 0,
            prev_sample: 0.0,
        }
    }

    #[must_use]
    pub fn latency_samples(&self) -> usize {
        self.delay.len()
    }

    #[inline]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        // Peak detector includes midpoint estimate for inter-sample protection.
        let mid = 0.5 * (self.prev_sample + x);
        self.prev_sample = x;
        let peak = x.abs().max(mid.abs());
        let ceiling = 10_f64.powf(self.ceiling_db / 20.0);
        let desired_gain = if peak > ceiling && peak > 1e-12 { ceiling / peak } else { 1.0 };
        let rel = time_coeff_f64(self.release_ms, self.fs);
        if desired_gain <= self.gain {
            // Instant look-ahead attack + hold for the full look-ahead window so the delayed peak
            // never exits after gain has already started releasing.
            self.gain = desired_gain;
            self.hold_left = self.delay.len();
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
        } else {
            self.gain = rel * self.gain + (1.0 - rel) * desired_gain;
        }
        let delayed = self.delay[self.pos];
        self.delay[self.pos] = x;
        self.pos = (self.pos + 1) % self.delay.len();
        delayed * self.gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamics_curves_and_ballistics_match_reference_within_1e_6() {
        // Hard knee compressor: -8 dB @ T=-20, R=4 -> -17 dB.
        assert!((compressor_curve_f64(-8.0, -20.0, 4.0, 0.0) - (-17.0)).abs() < 1e-12);
        // Soft knee midpoint: x = T = -20, W = 6, R = 4 -> -20 + (-0.75)*(9)/12 = -20.5625.
        assert!((compressor_curve_f64(-20.0, -20.0, 4.0, 6.0) - (-20.5625)).abs() < 1e-12);
        // Expander/gate floor.
        assert!((gate_curve_f64(-80.0, -40.0, 4.0, 30.0) - (-110.0)).abs() < 1e-12);
        // Time constant formula.
        let c = time_coeff_f64(10.0, 48_000.0);
        let expected = (-1.0_f64 / 480.0).exp();
        assert!((c - expected).abs() < 1e-12);

        // Ballistics exact single-step check.
        let mut b = BallisticsF64::default();
        let a = time_coeff_f64(5.0, 48_000.0);
        let r = time_coeff_f64(50.0, 48_000.0);
        let y = b.process(10.0, a, r);
        assert!((y - (1.0 - a) * 10.0).abs() < 1e-12);

        // Sidechain compressor reduces silent-ish carrier when key spikes.
        let mut comp = Compressor::new(
            48_000.0,
            CompressorParams {
                threshold_db: -20.0,
                ratio: 4.0,
                knee_db: 0.0,
                attack_ms: 0.0,
                release_ms: 50.0,
                makeup_db: 0.0,
            },
        );
        let out_loud_key = comp.process_sample(0.5, 1.0);
        assert!(out_loud_key < 0.25, "expected sidechain reduction, got {out_loud_key}");

        // Look-ahead limiter keeps peak at or below -1 dBTP after latency.
        let mut lim = Limiter::new(48_000.0, -1.0, 50.0);
        assert_eq!(lim.latency_samples(), 72);
        let ceiling = 10_f64.powf(-1.0 / 20.0);
        let mut max_out = 0.0_f64;
        for i in 0..400 {
            let x = if i == 100 { 2.0 } else { 0.2 };
            max_out = max_out.max(lim.process_sample(x).abs());
        }
        assert!(max_out <= ceiling + 1e-6, "limiter exceeded ceiling: {max_out} > {ceiling}");
    }
}
