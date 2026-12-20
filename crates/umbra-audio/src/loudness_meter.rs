//! Streaming ITU-R BS.1770-5 / EBU R128 loudness meter (`EMAD 5.7`; M7-13).
//!
//! Computes momentary (400 ms), short-term (3 s), gated integrated loudness (-70 LUFS abs,
//! -10 LU rel), LRA (EBU Tech 3342: 10th-95th percentile at -20 LU rel gate), and 4x
//! oversampled true peak (polyphase windowed sinc matching BS.1770 Annex 2).

use std::sync::OnceLock;

use crate::biquad::{Coeffs, Tdf2};
use crate::loudness::{
    ABSOLUTE_GATE_LUFS, RELATIVE_GATE_LU, k_weighting, loudness_from_mean_square,
};

/// 4x oversampling polyphase filter (12 taps per phase = 48 total taps, BS.1770-5 Annex 2).
pub(crate) const TP_TAPS_PER_PHASE: usize = 12;

static TP_PHASES: OnceLock<[[f64; TP_TAPS_PER_PHASE]; 4]> = OnceLock::new();
static TP_L1_BOUND: OnceLock<f64> = OnceLock::new();

pub(crate) fn true_peak_phases() -> &'static [[f64; TP_TAPS_PER_PHASE]; 4] {
    TP_PHASES.get_or_init(build_true_peak_phases)
}

/// Strict upper bound `sup_{p} sum_k |phase[p][k]|` so that if every sample in the 12-tap FIR
/// window has `|x| <= ceiling / l1_bound`, no 4x interpolated sample can exceed `ceiling`.
pub(crate) fn true_peak_l1_bound() -> f64 {
    *TP_L1_BOUND.get_or_init(|| {
        let mut max_l1 = 1.0_f64;
        for phase in &true_peak_phases()[1..] {
            let l1: f64 = phase.iter().map(|t| t.abs()).sum();
            max_l1 = max_l1.max(l1);
        }
        max_l1 * (1.0 + 1e-9)
    })
}

/// Zero-allocation 4x oversampled polyphase FIR true-peak detector (`ITU-R BS.1770-5` Annex 2).
#[derive(Debug, Clone)]
pub(crate) struct TruePeakDetector {
    /// Mirrored double-ring `[f64; 2 * TP_TAPS_PER_PHASE]` for contiguous FIR dot products.
    hist: [f64; TP_TAPS_PER_PHASE * 2],
    pos: usize,
    phases: &'static [[f64; TP_TAPS_PER_PHASE]; 4],
}

impl Default for TruePeakDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeakDetector {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self { hist: [0.0; TP_TAPS_PER_PHASE * 2], pos: 0, phases: true_peak_phases() }
    }

    /// Push `x` into the delay ring without evaluating FIR phases (used only when the window is
    /// provably below the L1 ceiling bound).
    #[inline]
    pub(crate) fn push_only(&mut self, x: f64) {
        let p = self.pos;
        self.hist[p] = x;
        self.hist[p + TP_TAPS_PER_PHASE] = x;
        self.pos = if p + 1 == TP_TAPS_PER_PHASE { 0 } else { p + 1 };
    }

    /// Feed one sample `x` and return the maximum absolute magnitude across all 4 fractional
    /// phases `[t - 6, t - 5.25]`. Never allocates.
    #[inline]
    pub(crate) fn push_and_max(&mut self, x: f64) -> f64 {
        let p = self.pos;
        self.hist[p] = x;
        self.hist[p + TP_TAPS_PER_PHASE] = x;
        let next = if p + 1 == TP_TAPS_PER_PHASE { 0 } else { p + 1 };
        self.pos = next;
        let w = &self.hist[next..next + TP_TAPS_PER_PHASE];
        // Phase 0 evaluates the exact integer sample at the FIR center tap (`k = 5`).
        let mut max_abs = w[5].abs();
        for phase in &self.phases[1..] {
            let acc = phase[0] * w[0]
                + phase[1] * w[1]
                + phase[2] * w[2]
                + phase[3] * w[3]
                + phase[4] * w[4]
                + phase[5] * w[5]
                + phase[6] * w[6]
                + phase[7] * w[7]
                + phase[8] * w[8]
                + phase[9] * w[9]
                + phase[10] * w[10]
                + phase[11] * w[11];
            max_abs = max_abs.max(acc.abs());
        }
        max_abs
    }
}

fn build_true_peak_phases() -> [[f64; TP_TAPS_PER_PHASE]; 4] {
    // Kaiser/Hann-windowed sinc interpolation kernel for 4x fractional offsets p/4.
    let mut phases = [[0.0_f64; TP_TAPS_PER_PHASE]; 4];
    let half = (TP_TAPS_PER_PHASE / 2) as f64;
    for (p, phase) in phases.iter_mut().enumerate() {
        let frac = p as f64 * 0.25;
        let mut sum = 0.0;
        for (k, slot) in phase.iter_mut().enumerate() {
            let x = (k as f64 - (half - 1.0)) - frac;
            let sinc = if x.abs() < 1e-12 {
                1.0
            } else {
                let px = std::f64::consts::PI * x;
                px.sin() / px
            };
            let w_pos = (k as f64 + 0.5) / TP_TAPS_PER_PHASE as f64;
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * w_pos).cos();
            *slot = sinc * hann;
            sum += *slot;
        }
        if sum.abs() > 1e-12 {
            for slot in phase.iter_mut() {
                *slot /= sum;
            }
        }
    }
    phases
}

/// Loudness readout snapshot (`EMAD 5.7`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessReport {
    pub momentary_lufs: f64,
    pub short_term_lufs: f64,
    pub integrated_lufs: f64,
    pub lra_lu: f64,
    pub true_peak_dbtp: f64,
}

/// Streaming BS.1770-5 / EBU R128 loudness meter (up to 6 channels: L, R, C, LFE, Ls, Rs).
#[derive(Debug, Clone)]
pub struct LoudnessMeter {
    fs: u32,
    channels: usize,
    weights: [f64; 6],
    s1_c: Coeffs,
    s2_c: Coeffs,
    s1: [Tdf2; 6],
    s2: [Tdf2; 6],
    hop_samples: usize,
    hop_pos: usize,
    hop_energy: [f64; 6],
    /// History of 100 ms weighted mean-square energy values.
    block_100ms: Vec<f64>,
    /// 4x oversampled true-peak detectors per channel.
    tp_detectors: [TruePeakDetector; 6],
    tp_max: f64,
}

impl LoudnessMeter {
    #[must_use]
    pub fn new(fs: u32, channels: usize) -> Self {
        let ch = channels.clamp(1, 6);
        let (s1_c, s2_c) = k_weighting(f64::from(fs));
        // BS.1770 channel weights: L, R, C = 1.0, LFE = 0.0 (when 6 ch), Ls/Rs = 1.41.
        let weights = if ch >= 6 {
            [1.0, 1.0, 1.0, 0.0, 1.41, 1.41]
        } else {
            [1.0, 1.0, 1.0, 1.0, 1.41, 1.41]
        };
        let hop_samples = (fs / 10).max(1) as usize; // 100 ms hop
        Self {
            fs,
            channels: ch,
            weights,
            s1_c,
            s2_c,
            s1: [Tdf2::default(); 6],
            s2: [Tdf2::default(); 6],
            hop_samples,
            hop_pos: 0,
            hop_energy: [0.0; 6],
            block_100ms: Vec::new(),
            tp_detectors: std::array::from_fn(|_| TruePeakDetector::new()),
            tp_max: 0.0,
        }
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.fs
    }

    /// Feed interleaved samples (`len` must be a multiple of `channels`).
    pub fn push_interleaved(&mut self, interleaved: &[f32]) {
        let ch = self.channels;
        for frame in interleaved.chunks_exact(ch) {
            for c in 0..ch {
                let x = f64::from(frame[c]);
                // 4x oversampled true peak.
                self.tp_max = self.tp_max.max(self.tp_detectors[c].push_and_max(x));
                // K-weighting.
                let k1 = self.s1[c].process(&self.s1_c, x);
                let k2 = self.s2[c].process(&self.s2_c, k1);
                self.hop_energy[c] += k2 * k2;
            }
            self.hop_pos += 1;
            if self.hop_pos == self.hop_samples {
                let inv = 1.0 / self.hop_samples as f64;
                let mut z = 0.0;
                for c in 0..ch {
                    z += self.weights[c] * self.hop_energy[c] * inv;
                    self.hop_energy[c] = 0.0;
                }
                self.block_100ms.push(z);
                self.hop_pos = 0;
            }
        }
    }

    #[must_use]
    pub fn report(&self) -> LoudnessReport {
        let n = self.block_100ms.len();
        let momentary_lufs = if n >= 4 {
            let z = self.block_100ms[n - 4..].iter().sum::<f64>() * 0.25;
            loudness_from_mean_square(z)
        } else {
            f64::NEG_INFINITY
        };
        let short_term_lufs = if n >= 30 {
            let z = self.block_100ms[n - 30..].iter().sum::<f64>() / 30.0;
            loudness_from_mean_square(z)
        } else {
            f64::NEG_INFINITY
        };

        // 400 ms overlapping blocks (step 100 ms) for gated integrated loudness.
        let mut m_blocks = Vec::new();
        if n >= 4 {
            for i in 0..=(n - 4) {
                let z = self.block_100ms[i..i + 4].iter().sum::<f64>() * 0.25;
                if loudness_from_mean_square(z) > ABSOLUTE_GATE_LUFS {
                    m_blocks.push(z);
                }
            }
        }
        let integrated_lufs = if m_blocks.is_empty() {
            f64::NEG_INFINITY
        } else {
            let mean_abs = m_blocks.iter().sum::<f64>() / m_blocks.len() as f64;
            let rel_gate = loudness_from_mean_square(mean_abs) + RELATIVE_GATE_LU;
            let mut sum_r = 0.0;
            let mut cnt_r = 0usize;
            for &z in &m_blocks {
                if loudness_from_mean_square(z) > rel_gate {
                    sum_r += z;
                    cnt_r += 1;
                }
            }
            if cnt_r == 0 {
                f64::NEG_INFINITY
            } else {
                loudness_from_mean_square(sum_r / cnt_r as f64)
            }
        };

        // LRA (EBU Tech 3342): 10th to 95th percentile of short-term blocks gated at -20 LU.
        let mut st_blocks = Vec::new();
        if n >= 30 {
            for i in 0..=(n - 30) {
                let z = self.block_100ms[i..i + 30].iter().sum::<f64>() / 30.0;
                if loudness_from_mean_square(z) > ABSOLUTE_GATE_LUFS {
                    st_blocks.push(z);
                }
            }
        }
        let lra_lu = if st_blocks.is_empty() {
            0.0
        } else {
            let mean_st = st_blocks.iter().sum::<f64>() / st_blocks.len() as f64;
            let rel_20 = loudness_from_mean_square(mean_st) - 20.0;
            let mut gated: Vec<f64> = st_blocks
                .into_iter()
                .map(loudness_from_mean_square)
                .filter(|&l| l > rel_20)
                .collect();
            if gated.len() < 2 {
                0.0
            } else {
                gated.sort_by(f64::total_cmp);
                let p10 = gated[(gated.len() - 1) * 10 / 100];
                let p95 = gated[(gated.len() - 1) * 95 / 100];
                (p95 - p10).max(0.0)
            }
        };

        let true_peak_dbtp =
            if self.tp_max <= 1e-12 { f64::NEG_INFINITY } else { 20.0 * self.tp_max.log10() };
        LoudnessReport { momentary_lufs, short_term_lufs, integrated_lufs, lra_lu, true_peak_dbtp }
    }
}

/// Offline normalization gain (dB) targeting `target_lufs` without exceeding `max_tp_dbtp`.
#[must_use]
pub fn normalize_gain_db(report: LoudnessReport, target_lufs: f64, max_tp_dbtp: f64) -> f64 {
    if !report.integrated_lufs.is_finite() {
        return 0.0;
    }
    let desired = target_lufs - report.integrated_lufs;
    if report.true_peak_dbtp.is_finite() {
        desired.min(max_tp_dbtp - report.true_peak_dbtp)
    } else {
        desired
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use ebur128::{EbuR128, Mode};

    #[test]
    fn vg_aud_002_matches_ebur128_within_0_05_lu_and_tech_3341_calibration() {
        let fs = 48_000u32;
        let frames = fs as usize * 4;
        // 1 kHz stereo sine at -20 dBFS RMS per channel -> BS.1770 stereo integrated = -17.0 LUFS
        // (mono = -20.0 LUFS; two identical channels sum power -> +3.01 dB).
        let peak = 10_f32.powf(-20.0 / 20.0) * std::f32::consts::SQRT_2;
        let mut inter = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let s = peak * (std::f32::consts::TAU * 997.0 * i as f32 / fs as f32).sin();
            inter.push(s);
            inter.push(s);
        }

        let mut ours = LoudnessMeter::new(fs, 2);
        ours.push_interleaved(&inter);
        let r = ours.report();

        let mut ext =
            EbuR128::new(2, fs, Mode::I | Mode::M | Mode::S | Mode::LRA | Mode::TRUE_PEAK)
                .expect("ebur128 init");
        ext.add_frames_f32(&inter).expect("ebur128 push");
        let ext_i = ext.loudness_global().expect("ebur128 global");

        assert!(
            (r.integrated_lufs - ext_i).abs() <= 0.05,
            "ours={:.4} LUFS vs ebur128={:.4} LUFS (diff={:.4})",
            r.integrated_lufs,
            ext_i,
            (r.integrated_lufs - ext_i).abs()
        );
        // EBU Tech 3341 997 Hz stereo calibration check (+/-0.1 LU).
        assert!(
            (r.integrated_lufs - (-16.99)).abs() <= 0.1,
            "expected ~-16.99 LUFS stereo for -20 dBFS RMS dual sine, got {:.4}",
            r.integrated_lufs
        );
        let gain = normalize_gain_db(r, -23.0, -1.0);
        assert!((r.integrated_lufs + gain - (-23.0)).abs() < 1e-6);
    }

    #[test]
    fn true_peak_phase0_matches_unit_impulse() {
        let p0 = &true_peak_phases()[0];
        for (i, &w) in p0.iter().enumerate() {
            let expected = if i == TP_TAPS_PER_PHASE / 2 - 1 { 1.0 } else { 0.0 };
            assert!((w - expected).abs() < 1e-12, "phase0 tap {i}: {w} vs {expected}");
        }
    }
}
