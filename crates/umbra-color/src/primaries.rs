//! CPU reference for the Primaries palette (`SPEC_COLOR_PAGE.md` §7.1).
//!
//! All operations act on **grading-space code values** (Umbra Intermediate or
//! ACEScct). The order follows the Corrector node order of operations published
//! in the DaVinci Resolve 18 Reference Manual, chapter 141 ([RM18 p.3169]):
//! Lift/Gamma/Gain, then Contrast/Pivot, then Custom Curves, then Log controls
//! (which include Offset, [RM18 p.2935]), then Hue/Saturation. Curves and the
//! Log wheels are separate passes (`curves.rs`, `log_wheels.rs`, M4-07/M4-09);
//! this fused function is exact whenever both are at their identity.
//!
//! 1. Gamma             `x = sgn(x)·|x|^p`, `p = 2^(-2·(gamma_c + gamma_y))`   (pins 0 and ±1)
//! 2. Lift              `x = L + x·(1 - L)`,   `L = lift_c + lift_y`            (pins 1)
//! 3. Gain              `x = x·G`,             `G = gain_c · gain_y`            (pins 0)
//! 4. Contrast / Pivot  `x = (x - pivot)·contrast + pivot`
//! 5. Offset            `x += offset_c` (master already folded in; Lum Mix never applies)
//! 6. Hue rotation      rotate (Cb, Cr) by `(hue - 50)/50 · 180°`
//! 7. Saturation        `x = Y + (sat/50)·(x - Y)`
//!
//! Master (Y) handling: `lum_mix = 100` applies Y wheels equally to R, G, B;
//! `lum_mix = 0` applies them as a luminance-only change (chroma preserved);
//! values between blend linearly. Temp/Tint, Midtone Detail, Color Boost,
//! Shadows and Highlights are specified in §7.1.4–§7.1.7 and implemented in M4.

use crate::luma::LumaWeights;
use umbra_core::color_graph::Primaries;

fn sgn_pow(x: f32, p: f32) -> f32 {
    x.signum() * x.abs().powf(p)
}

/// Apply the per-channel Lift/Gamma/Gain part with explicit master terms.
fn lgg(x: f32, gamma: f32, lift: f32, gain: f32) -> f32 {
    let x = sgn_pow(x, (-2.0 * gamma).exp2());
    let x = lift + x * (1.0 - lift);
    x * gain
}

/// Evaluate the Primaries palette on one pixel (grading-space RGB).
#[must_use]
pub fn apply(p: &Primaries, rgb: [f32; 3], weights: LumaWeights) -> [f32; 3] {
    let ch = [
        (p.lift.r, p.gamma.r, p.gain.r),
        (p.lift.g, p.gamma.g, p.gain.g),
        (p.lift.b, p.gamma.b, p.gain.b),
    ];

    // (a) per-channel with master applied equally (YRGB, lum_mix = 100)
    let equal: [f32; 3] = std::array::from_fn(|c| {
        let (l, g, k) = ch[c];
        lgg(rgb[c], g + p.gamma.y, l + p.lift.y, k * p.gain.y)
    });
    // (b) per-channel without master, master applied to luma only (lum_mix = 0)
    let chroma_only: [f32; 3] = std::array::from_fn(|c| {
        let (l, g, k) = ch[c];
        lgg(rgb[c], g, l, k)
    });
    let y0 = weights.luma(chroma_only);
    let y1 = lgg(y0, p.gamma.y, p.lift.y, p.gain.y);
    let lum_only = chroma_only.map(|v| v + (y1 - y0));
    let mix = (p.lum_mix / 100.0).clamp(0.0, 1.0);
    let mut out: [f32; 3] = std::array::from_fn(|c| lum_only[c] + mix * (equal[c] - lum_only[c]));

    // Contrast / pivot, then Offset (Log stage; per channel, no Lum Mix)
    for (c, v) in out.iter_mut().enumerate() {
        *v = (*v - p.pivot) * p.contrast + p.pivot + p.offset[c];
    }

    // Hue rotation + saturation in Y'CbCr
    let [y, cb, cr] = weights.to_ycbcr(out);
    let angle = ((p.hue - 50.0) / 50.0) * std::f32::consts::PI;
    let (s, c) = angle.sin_cos();
    let sat = p.saturation / 50.0;
    let cb2 = (cb * c - cr * s) * sat;
    let cr2 = (cb * s + cr * c) * sat;
    weights.from_ycbcr([y, cb2, cr2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;
    use umbra_core::color_graph::Rgby;

    fn approx(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= eps)
    }

    #[test]
    fn neutral_is_identity() {
        let p = Primaries::default();
        for rgb in [[0.0, 0.0, 0.0], [0.336, 0.336, 0.336], [0.9, 0.2, 0.05], [-0.02, 1.3, 0.5]] {
            assert!(approx(apply(&p, rgb, BT709), rgb, 1e-5), "{rgb:?}");
        }
    }

    #[test]
    fn lift_pins_white_gain_pins_black_gamma_pins_both() {
        let mut p = Primaries { lift: Rgby::splat(0.0), ..Primaries::default() };
        p.lift.y = 0.1;
        assert!(approx(apply(&p, [1.0; 3], BT709), [1.0; 3], 1e-5));
        p = Primaries::default();
        p.gain.y = 1.5;
        assert!(approx(apply(&p, [0.0; 3], BT709), [0.0; 3], 1e-6));
        p = Primaries::default();
        p.gamma.y = 0.3;
        assert!(approx(apply(&p, [0.0; 3], BT709), [0.0; 3], 1e-6));
        assert!(approx(apply(&p, [1.0; 3], BT709), [1.0; 3], 1e-5));
        assert!(apply(&p, [0.4; 3], BT709)[0] > 0.4); // positive gamma brightens mids
    }

    #[test]
    fn saturation_zero_is_greyscale_with_same_luma() {
        let p = Primaries { saturation: 0.0, ..Primaries::default() };
        let out = apply(&p, [0.8, 0.3, 0.1], BT709);
        assert!((out[0] - out[1]).abs() < 1e-5 && (out[1] - out[2]).abs() < 1e-5);
        assert!((out[0] - BT709.luma([0.8, 0.3, 0.1])).abs() < 1e-5);
    }

    #[test]
    fn contrast_pivots() {
        let p = Primaries { contrast: 2.0, ..Primaries::default() };
        assert!(approx(apply(&p, [0.435; 3], BT709), [0.435; 3], 1e-5));
    }

    #[test]
    fn offset_is_applied_after_gain_and_contrast() {
        // Order check against [RM18 p.3169]: Offset is not scaled by Gain or Contrast.
        let p = Primaries {
            offset: [0.1, 0.1, 0.1],
            contrast: 2.0,
            gain: Rgby { r: 1.0, g: 1.0, b: 1.0, y: 1.5 },
            ..Primaries::default()
        };
        let x = 0.2_f32;
        let expected = ((x * 1.5) - 0.435) * 2.0 + 0.435 + 0.1;
        assert!(approx(apply(&p, [x; 3], BT709), [expected; 3], 1e-5));
    }

    #[test]
    fn lum_mix_zero_preserves_chroma() {
        let mut p = Primaries::default();
        p.gain.y = 1.2;
        p.lum_mix = 0.0;
        let inp = [0.6, 0.3, 0.2];
        let out = apply(&p, inp, BT709);
        let d_in = [inp[0] - inp[1], inp[1] - inp[2]];
        let d_out = [out[0] - out[1], out[1] - out[2]];
        assert!((d_in[0] - d_out[0]).abs() < 1e-5 && (d_in[1] - d_out[1]).abs() < 1e-5);
    }
}
