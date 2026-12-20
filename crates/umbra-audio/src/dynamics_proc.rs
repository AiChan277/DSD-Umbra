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
    cached_thresh_db: f64,
    open_lin: f64,
    cached_att_ms: f64,
    att_c: f64,
    cached_rel_ms: f64,
    rel_c: f64,
}

impl ExpanderGate {
    #[must_use]
    pub fn new(fs: f64, params: GateParams) -> Self {
        let att_c = time_coeff_f64(params.attack_ms, fs);
        let rel_c = time_coeff_f64(params.release_ms, fs);
        let open_lin = 10_f64.powf(params.threshold_db / 20.0);
        Self {
            fs,
            params,
            bal: BallisticsF64::default(),
            is_open: false,
            hold_left: 0,
            cached_thresh_db: params.threshold_db,
            open_lin,
            cached_att_ms: params.attack_ms,
            att_c,
            cached_rel_ms: params.release_ms,
            rel_c,
        }
    }

    #[inline]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        if self.params.threshold_db.to_bits() != self.cached_thresh_db.to_bits() {
            self.cached_thresh_db = self.params.threshold_db;
            self.open_lin = 10_f64.powf(self.cached_thresh_db / 20.0);
        }
        let abs_x = x.abs();
        let target_gr = if abs_x >= self.open_lin {
            self.is_open = true;
            self.hold_left = (self.params.hold_ms * 0.001 * self.fs).round() as u32;
            0.0
        } else {
            let lvl = abs_x.max(1e-12);
            let x_db = 20.0 * lvl.log10();
            let close_th = self.cached_thresh_db - self.params.hysteresis_db.abs();
            if self.is_open && x_db < close_th {
                if self.hold_left > 0 {
                    self.hold_left -= 1;
                } else {
                    self.is_open = false;
                }
            }
            if self.is_open {
                0.0
            } else {
                (x_db - gate_curve_f64(x_db, close_th, self.params.ratio, self.params.range_db))
                    .max(0.0)
            }
        };
        if self.params.attack_ms.to_bits() != self.cached_att_ms.to_bits() {
            self.cached_att_ms = self.params.attack_ms;
            self.att_c = time_coeff_f64(self.cached_att_ms, self.fs);
        }
        if self.params.release_ms.to_bits() != self.cached_rel_ms.to_bits() {
            self.cached_rel_ms = self.params.release_ms;
            self.rel_c = time_coeff_f64(self.cached_rel_ms, self.fs);
        }
        let gr = self.bal.process(target_gr, self.att_c, self.rel_c);
        if gr == 0.0 { x } else { x * 10_f64.powf(-gr / 20.0) }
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
    cached_thresh_db: f64,
    cached_knee_db: f64,
    below_knee_lin: f64,
    cached_att_ms: f64,
    att_c: f64,
    cached_rel_ms: f64,
    rel_c: f64,
}

impl Compressor {
    #[must_use]
    pub fn new(fs: f64, params: CompressorParams) -> Self {
        let att_c = time_coeff_f64(params.attack_ms, fs);
        let rel_c = time_coeff_f64(params.release_ms, fs);
        let below_knee_lin =
            10_f64.powf((params.threshold_db - 0.5 * params.knee_db.max(0.0)) / 20.0);
        Self {
            fs,
            params,
            bal: BallisticsF64::default(),
            cached_thresh_db: params.threshold_db,
            cached_knee_db: params.knee_db,
            below_knee_lin,
            cached_att_ms: params.attack_ms,
            att_c,
            cached_rel_ms: params.release_ms,
            rel_c,
        }
    }

    /// Process sample `x` keyed by `sidechain_key` (pass `x` for self-keyed compression).
    #[inline]
    pub fn process_sample(&mut self, x: f64, sidechain_key: f64) -> f64 {
        if self.params.threshold_db.to_bits() != self.cached_thresh_db.to_bits()
            || self.params.knee_db.to_bits() != self.cached_knee_db.to_bits()
        {
            self.cached_thresh_db = self.params.threshold_db;
            self.cached_knee_db = self.params.knee_db;
            self.below_knee_lin =
                10_f64.powf((self.cached_thresh_db - 0.5 * self.cached_knee_db.max(0.0)) / 20.0);
        }
        let abs_k = sidechain_key.abs();
        let gr_target = if abs_k < self.below_knee_lin {
            0.0
        } else {
            let lvl = abs_k.max(1e-12);
            let k_db = 20.0 * lvl.log10();
            let y_db = compressor_curve_f64(
                k_db,
                self.cached_thresh_db,
                self.params.ratio,
                self.cached_knee_db,
            );
            (k_db - y_db).max(0.0)
        };
        if self.params.attack_ms.to_bits() != self.cached_att_ms.to_bits() {
            self.cached_att_ms = self.params.attack_ms;
            self.att_c = time_coeff_f64(self.cached_att_ms, self.fs);
        }
        if self.params.release_ms.to_bits() != self.cached_rel_ms.to_bits() {
            self.cached_rel_ms = self.params.release_ms;
            self.rel_c = time_coeff_f64(self.cached_rel_ms, self.fs);
        }
        let gr = self.bal.process(gr_target, self.att_c, self.rel_c);
        let diff_db = self.params.makeup_db - gr;
        if diff_db == 0.0 { x } else { x * 10_f64.powf(diff_db / 20.0) }
    }
}

/// True-peak look-ahead limiter (`1.5 ms` look-ahead buffer, 4x polyphase FIR oversampling, `EMAD 5.4`).
#[derive(Debug, Clone)]
pub struct Limiter {
    fs: f64,
    pub ceiling_db: f64,
    pub release_ms: f64,
    delay: Vec<f64>,
    pos: usize,
    gain: f64,
    hold_left: usize,
    tp: crate::loudness_meter::TruePeakDetector,
    tp_quiet: usize,
    safe_peak_lin: f64,
    cached_ceiling_db: f64,
    ceiling_lin: f64,
    cached_rel_ms: f64,
    rel_c: f64,
}

impl Limiter {
    #[must_use]
    pub fn new(fs: f64, ceiling_db: f64, release_ms: f64) -> Self {
        let lookahead = ((0.0015 * fs).round() as usize).max(1);
        let ceiling_lin = 10_f64.powf(ceiling_db / 20.0);
        let rel_c = time_coeff_f64(release_ms, fs);
        let safe_peak_lin = ceiling_lin / crate::loudness_meter::true_peak_l1_bound();
        Self {
            fs,
            ceiling_db,
            release_ms,
            delay: vec![0.0; lookahead],
            pos: 0,
            gain: 1.0,
            hold_left: 0,
            tp: crate::loudness_meter::TruePeakDetector::new(),
            tp_quiet: crate::loudness_meter::TP_TAPS_PER_PHASE,
            safe_peak_lin,
            cached_ceiling_db: ceiling_db,
            ceiling_lin,
            cached_rel_ms: release_ms,
            rel_c,
        }
    }

    #[must_use]
    pub fn latency_samples(&self) -> usize {
        self.delay.len()
    }

    #[inline]
    pub fn process_sample(&mut self, x: f64) -> f64 {
        if self.ceiling_db.to_bits() != self.cached_ceiling_db.to_bits() {
            self.cached_ceiling_db = self.ceiling_db;
            self.ceiling_lin = 10_f64.powf(self.ceiling_db / 20.0);
            self.safe_peak_lin = self.ceiling_lin / crate::loudness_meter::true_peak_l1_bound();
        }
        let ceiling = self.ceiling_lin;
        let abs_x = x.abs();
        let desired_gain = if abs_x <= self.safe_peak_lin {
            self.tp_quiet = self.tp_quiet.saturating_add(1);
            if self.tp_quiet >= crate::loudness_meter::TP_TAPS_PER_PHASE {
                // Proven by triangle inequality on `TP_L1_BOUND`: no 4x FIR phase exceeds ceiling.
                self.tp.push_only(x);
                1.0
            } else {
                let peak = abs_x.max(self.tp.push_and_max(x));
                if peak > ceiling && peak > 1e-12 { ceiling / peak } else { 1.0 }
            }
        } else {
            self.tp_quiet = 0;
            let peak = abs_x.max(self.tp.push_and_max(x));
            if peak > ceiling && peak > 1e-12 { ceiling / peak } else { 1.0 }
        };
        if self.release_ms.to_bits() != self.cached_rel_ms.to_bits() {
            self.cached_rel_ms = self.release_ms;
            self.rel_c = time_coeff_f64(self.cached_rel_ms, self.fs);
        }
        let rel = self.rel_c;
        if desired_gain <= self.gain {
            // Instant look-ahead attack + hold for the full look-ahead window so the delayed peak
            // never exits after gain has already started releasing.
            self.gain = desired_gain;
            self.hold_left = self.delay.len();
        } else if self.hold_left > 0 {
            self.hold_left -= 1;
        } else if self.gain < 1.0 {
            self.gain = rel * self.gain + (1.0 - rel) * desired_gain;
            if self.gain > 1.0 - 1e-12 && desired_gain >= 1.0 - 1e-12 {
                self.gain = 1.0;
            }
        }
        let delayed = self.delay[self.pos];
        self.delay[self.pos] = x;
        self.pos = if self.pos + 1 == self.delay.len() { 0 } else { self.pos + 1 };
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

    #[test]
    fn limiter_suppresses_intersample_true_peak_4x() {
        // Sampled `fs / 4` sine shifted by pi/4: discrete sample amplitudes equal `s = 0.85`
        // (-1.41 dBFS, below -1.0 dBTP), which a naive 2x midpoint measures as 0.85,
        // while the true continuous waveform reaches `0.85 * sqrt(2) ~= 1.202` (+1.60 dBTP).
        let mut lim = Limiter::new(48_000.0, -1.0, 50.0);
        let ceiling = 10_f64.powf(-1.0 / 20.0);
        let s = 0.85_f64;
        let pattern = [s, s, -s, -s];
        let mut detector = crate::loudness_meter::TruePeakDetector::new();
        let mut max_sample_out = 0.0_f64;
        let mut max_tp_out = 0.0_f64;
        for i in 0..1024 {
            let x = if (120..600).contains(&i) { pattern[(i - 120) % pattern.len()] } else { 0.0 };
            let y = lim.process_sample(x);
            let tp = detector.push_and_max(y);
            // Check after filter fill-in.
            if i >= 220 {
                max_sample_out = max_sample_out.max(y.abs());
                max_tp_out = max_tp_out.max(tp);
            }
        }
        assert!(max_sample_out < s, "4x true-peak limiter should attenuate, got {max_sample_out}");
        assert!(
            max_tp_out <= ceiling + 0.05,
            "4x true peak escaped ceiling: {max_tp_out} > {ceiling}"
        );
    }
}
