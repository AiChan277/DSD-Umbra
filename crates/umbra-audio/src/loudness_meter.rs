//! Streaming ITU-R BS.1770-5 / EBU R128 loudness meter (`EMAD 5.7`; M7-13).
//!
//! Computes momentary (400 ms), short-term (3 s), gated integrated loudness (-70 LUFS abs,
//! -10 LU rel), LRA (EBU Tech 3342: 10th-95th percentile at -20 LU rel gate), and 4x
//! oversampled true peak (polyphase windowed sinc matching BS.1770 Annex 2).

use crate::biquad::{Coeffs, Tdf2};
use crate::loudness::{
    ABSOLUTE_GATE_LUFS, RELATIVE_GATE_LU, k_weighting, loudness_from_mean_square,
};

/// 4x oversampling polyphase filter (12 taps per phase = 48 total taps, BS.1770-5 Annex 2).
const TP_TAPS_PER_PHASE: usize = 12;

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
    /// True-peak history ring per channel.
    tp_hist: [[f64; TP_TAPS_PER_PHASE]; 6],
    tp_phases: [[f64; TP_TAPS_PER_PHASE]; 4],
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
            tp_hist: [[0.0; TP_TAPS_PER_PHASE]; 6],
            tp_phases: build_true_peak_phases(),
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
                let h = &mut self.tp_hist[c];
                h.rotate_left(1);
                h[TP_TAPS_PER_PHASE - 1] = x;
                for phase in &self.tp_phases {
                    let mut acc = 0.0;
                    for (t, &s) in phase.iter().zip(h.iter()) {
                        acc += t * s;
                    }
                    self.tp_max = self.tp_max.max(acc.abs());
                }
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
}
