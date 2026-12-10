//! ITU-R BS.1770-5 / EBU R128 loudness constants and K-weighting.
//!
//! K-weighting = stage 1 high-shelf (head model) + stage 2 high-pass (RLB).
//! The bilinear-transform derivation and its parameters are those used by
//! libebur128 (MIT) so the filters are correct at every sample rate; at 48 kHz
//! they reproduce the coefficients printed in BS.1770 Annex 1 (checked in tests).

use crate::biquad::Coeffs;

pub const STAGE1_F0: f64 = 1_681.974_450_955_533;
pub const STAGE1_GAIN_DB: f64 = 3.999_843_853_973_347;
pub const STAGE1_Q: f64 = 0.707_175_236_955_419_6;
pub const STAGE2_F0: f64 = 38.135_470_876_024_44;
pub const STAGE2_Q: f64 = 0.500_327_037_323_877_3;

/// Absolute gate (LUFS) and relative gate (LU) for integrated loudness.
pub const ABSOLUTE_GATE_LUFS: f64 = -70.0;
pub const RELATIVE_GATE_LU: f64 = -10.0;
/// Block sizes: momentary 400 ms (75 % overlap), short-term 3 s.
pub const MOMENTARY_MS: u32 = 400;
pub const SHORT_TERM_MS: u32 = 3_000;
/// Delivery targets offered as presets on the Deliver page.
pub const TARGET_EBU_R128: f64 = -23.0;
pub const TARGET_ATSC_A85: f64 = -24.0;
pub const TARGET_STREAMING: f64 = -14.0;

#[must_use]
pub fn k_weighting(fs: f64) -> (Coeffs, Coeffs) {
    let k = (std::f64::consts::PI * STAGE1_F0 / fs).tan();
    let vh = 10f64.powf(STAGE1_GAIN_DB / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / STAGE1_Q + k * k;
    let s1 = Coeffs {
        b0: (vh + vb * k / STAGE1_Q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / STAGE1_Q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / STAGE1_Q + k * k) / a0,
    };
    let k = (std::f64::consts::PI * STAGE2_F0 / fs).tan();
    let a0 = 1.0 + k / STAGE2_Q + k * k;
    let s2 = Coeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / STAGE2_Q + k * k) / a0,
    };
    (s1, s2)
}

/// Loudness of a mean-square sum (`Σ G_i · z_i`): `L = -0.691 + 10·log10(z)`.
#[must_use]
pub fn loudness_from_mean_square(z: f64) -> f64 {
    if z <= 0.0 { f64::NEG_INFINITY } else { -0.691 + 10.0 * z.log10() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn k_weighting_matches_bs1770_table_at_48k() {
        let (s1, s2) = k_weighting(48_000.0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-7;
        assert!(close(s1.b0, 1.535_124_859_586_97));
        assert!(close(s1.b1, -2.691_696_189_406_38));
        assert!(close(s1.b2, 1.198_392_810_852_85));
        assert!(close(s1.a1, -1.690_659_293_182_41));
        assert!(close(s1.a2, 0.732_480_774_215_85));
        assert!(close(s2.a1, -1.990_047_454_833_98));
        assert!(close(s2.a2, 0.990_072_250_366_21));
    }

    #[test]
    fn unweighted_unit_sine_mean_square() {
        // Mean square of a unit sine is 0.5 -> -0.691 - 3.010 = -3.701 before K-weighting.
        // (After K-weighting, +0.691 dB at 997 Hz yields the BS.1770 calibration of -3.01 LUFS.)
        let z = 0.5;
        assert!((loudness_from_mean_square(z) + 3.701).abs() < 0.01);
    }
}
