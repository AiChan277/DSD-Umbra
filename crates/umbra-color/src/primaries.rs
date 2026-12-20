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

use crate::gamut::{self, D65, DMat3, DVec3};
use crate::luma::LumaWeights;
use crate::transfer::umbra_intermediate;
use umbra_core::color_graph::{Primaries, RgbMixer};

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Soft S-curve contrast (`SPEC_COLOR_PAGE.md` §7.1.2). No-op for `contrast <= 1.0`.
#[must_use]
pub fn contrast_s_curve(x: f32, contrast: f32, pivot: f32, k: f32) -> f32 {
    if contrast <= 1.0 {
        return (x - pivot) * contrast + pivot;
    }
    let d = x - pivot;
    pivot + d * contrast / (1.0 + d.abs() * (contrast - 1.0) * k)
}

/// White-balance Bradford matrix for `(temp, tint)` (`SPEC_COLOR_PAGE.md` §7.1.4).
#[must_use]
pub fn temp_tint_matrix(temp: f32, tint: f32) -> DMat3 {
    if temp.abs() < 1e-6 && tint.abs() < 1e-6 {
        return DMat3::IDENTITY;
    }
    let base = gamut::cct_to_xy(6500.0);
    let shifted = gamut::cct_to_xy((6500.0 + f64::from(temp)).clamp(1667.0, 25_000.0));
    let mut x = (D65[0] + shifted[0] - base[0]).clamp(0.05, 0.8);
    let mut y = (D65[1] + shifted[1] - base[1]).clamp(0.05, 0.8);
    // Tint moves perpendicular to the daylight locus in CIE 1960 uv (`0.02` at +/-100).
    let denom = (-2.0 * x + 12.0 * y + 3.0).max(1e-6);
    let u = 4.0 * x / denom;
    let v = (6.0 * y / denom + f64::from(tint) / 100.0 * 0.02).clamp(0.05, 0.65);
    let uv_denom = (2.0 * u - 8.0 * v + 4.0).max(1e-6);
    x = 3.0 * u / uv_denom;
    y = 2.0 * v / uv_denom;
    gamut::bradford(D65, [x, y]).inverse()
}

/// Apply Temp/Tint adaptation in scene-linear light (bracketed with Umbra Intermediate).
#[must_use]
pub fn apply_temp_tint(rgb: [f32; 3], mat: DMat3) -> [f32; 3] {
    let lin = DVec3::new(
        umbra_intermediate::decode(f64::from(rgb[0])),
        umbra_intermediate::decode(f64::from(rgb[1])),
        umbra_intermediate::decode(f64::from(rgb[2])),
    );
    let o = mat * lin;
    [
        umbra_intermediate::encode(o.x.max(0.0)) as f32,
        umbra_intermediate::encode(o.y.max(0.0)) as f32,
        umbra_intermediate::encode(o.z.max(0.0)) as f32,
    ]
}

/// Color Boost vibrance operator (`SPEC_COLOR_PAGE.md` §7.1.7).
#[must_use]
pub fn apply_color_boost(rgb: [f32; 3], boost: f32, weights: LumaWeights) -> [f32; 3] {
    if boost.abs() < 1e-6 {
        return rgb;
    }
    let [y, cb, cr] = weights.to_ycbcr(rgb);
    let s = (cb * cb + cr * cr).sqrt();
    let w = 1.0 - smoothstep(0.0, 0.25, s);
    let factor = 1.0 + (boost / 100.0) * w;
    weights.from_ycbcr([y, cb * factor, cr * factor])
}

/// Effective normalized 3x3 RGB Mixer matrix (`SPEC_COLOR_PAGE.md` §7.5).
#[must_use]
pub fn rgb_mixer_matrix(m: &RgbMixer) -> [[f32; 3]; 3] {
    let mut rows = m.rows;
    if m.preserve_luminance {
        for row in &mut rows {
            let sum = row[0] + row[1] + row[2];
            if sum.abs() > 1e-6 {
                row[0] /= sum;
                row[1] /= sum;
                row[2] /= sum;
            }
        }
    }
    if m.monochrome {
        let r0 = rows[0];
        rows = [r0, r0, r0];
    }
    rows
}

/// Apply RGB Mixer matrix to a pixel (`SPEC_COLOR_PAGE.md` §7.5).
#[must_use]
pub fn apply_rgb_mixer(m: &RgbMixer, rgb: [f32; 3]) -> [f32; 3] {
    if m.is_identity() {
        return rgb;
    }
    let r = rgb_mixer_matrix(m);
    [
        r[0][0] * rgb[0] + r[0][1] * rgb[1] + r[0][2] * rgb[2],
        r[1][0] * rgb[0] + r[1][1] * rgb[1] + r[1][2] * rgb[2],
        r[2][0] * rgb[0] + r[2][1] * rgb[1] + r[2][2] * rgb[2],
    ]
}

/// Grey-world Auto Balance gains normalized to preserve mean luminance.
#[must_use]
pub fn auto_balance_gains(pixels: &[[f32; 3]], weights: LumaWeights) -> [f32; 3] {
    if pixels.is_empty() {
        return [1.0, 1.0, 1.0];
    }
    let mut sum = [0.0_f64; 3];
    for p in pixels {
        sum[0] += f64::from(p[0].max(0.0));
        sum[1] += f64::from(p[1].max(0.0));
        sum[2] += f64::from(p[2].max(0.0));
    }
    let n = pixels.len() as f64;
    let mean = [sum[0] / n, sum[1] / n, sum[2] / n];
    let y = f64::from(weights.kr) * mean[0]
        + f64::from(weights.kg) * mean[1]
        + f64::from(weights.kb) * mean[2];
    if y <= 1e-6 {
        return [1.0, 1.0, 1.0];
    }
    [
        (y / mean[0].max(1e-6)).clamp(0.1, 4.0) as f32,
        (y / mean[1].max(1e-6)).clamp(0.1, 4.0) as f32,
        (y / mean[2].max(1e-6)).clamp(0.1, 4.0) as f32,
    ]
}

/// Separable Gaussian blur of a single-channel luma buffer (`SPEC_COLOR 7.1.5–7.1.6`).
#[must_use]
pub fn gaussian_blur_luma(w: u32, h: u32, src: &[f32], sigma: f32) -> Vec<f32> {
    if sigma <= 1e-3 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let radius = (3.0 * sigma).ceil() as i32;
    let mut kernel = Vec::with_capacity((radius * 2 + 1) as usize);
    let mut sum = 0.0_f32;
    let inv = 1.0 / (2.0 * sigma * sigma);
    for i in -radius..=radius {
        let v = (-(i * i) as f32 * inv).exp();
        kernel.push(v);
        sum += v;
    }
    for v in &mut kernel {
        *v /= sum;
    }
    let mut tmp = vec![0.0_f32; src.len()];
    let mut out = vec![0.0_f32; src.len()];
    let (wi, hi) = (w as i32, h as i32);
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = 0.0;
            for (ki, &kv) in kernel.iter().enumerate() {
                let sx = (x + ki as i32 - radius).clamp(0, wi - 1);
                acc += src[(y * wi + sx) as usize] * kv;
            }
            tmp[(y * wi + x) as usize] = acc;
        }
    }
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = 0.0;
            for (ki, &kv) in kernel.iter().enumerate() {
                let sy = (y + ki as i32 - radius).clamp(0, hi - 1);
                acc += tmp[(sy * wi + x) as usize] * kv;
            }
            out[(y * wi + x) as usize] = acc;
        }
    }
    out
}

/// Apply Midtone Detail (§7.1.5) and Shadows/Highlights (§7.1.6) to a full frame.
#[must_use]
pub fn apply_local_tone(
    w: u32,
    h: u32,
    rgb: &[[f32; 3]],
    md: f32,
    sh: f32,
    hl: f32,
    weights: LumaWeights,
) -> Vec<[f32; 3]> {
    if md.abs() < 1e-6 && sh.abs() < 1e-6 && hl.abs() < 1e-6 {
        return rgb.to_vec();
    }
    let y_buf: Vec<f32> = rgb.iter().map(|&c| weights.luma(c)).collect();
    let base_md = if md.abs() > 1e-6 {
        gaussian_blur_luma(w, h, &y_buf, 0.01 * h as f32)
    } else {
        y_buf.clone()
    };
    let base_sh = if sh.abs() > 1e-6 || hl.abs() > 1e-6 {
        gaussian_blur_luma(w, h, &y_buf, 0.02 * h as f32)
    } else {
        y_buf.clone()
    };
    let mut out = Vec::with_capacity(rgb.len());
    for (i, &c) in rgb.iter().enumerate() {
        let y = y_buf[i];
        let mut dy = 0.0_f32;
        if md.abs() > 1e-6 {
            let detail = y - base_md[i];
            let wt = (-((y - 0.5) / 0.25).powi(2)).exp();
            let e = smoothstep(0.0, 0.05, detail.abs());
            let edge = if md > 0.0 { e } else { 1.0 - e };
            dy += (md / 100.0) * 1.5 * wt * detail * edge;
        }
        if sh.abs() > 1e-6 || hl.abs() > 1e-6 {
            let m = base_sh[i];
            let ws = 1.0 - smoothstep(0.0, 0.4, m);
            let wh = smoothstep(0.6, 1.0, m);
            dy += (sh / 100.0) * 0.25 * ws * (1.0 - y) - (hl / 100.0) * 0.25 * wh * y;
        }
        let scale = if y.abs() > 1e-6 { (y + dy) / y } else { 1.0 };
        out.push([c[0] * scale, c[1] * scale, c[2] * scale]);
    }
    out
}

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
    let lgg_neutral = p.lift == umbra_core::color_graph::Rgby::splat(0.0)
        && p.gamma == umbra_core::color_graph::Rgby::splat(0.0)
        && p.gain == umbra_core::color_graph::Rgby::splat(1.0);
    let mut out = if lgg_neutral {
        rgb
    } else {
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
        std::array::from_fn(|c| lum_only[c] + mix * (equal[c] - lum_only[c]))
    };

    // Contrast / pivot, then Offset (Log stage; per channel, no Lum Mix)
    for (c, v) in out.iter_mut().enumerate() {
        let cv = if p.contrast.to_bits() == 1.0_f32.to_bits() {
            *v
        } else {
            (*v - p.pivot) * p.contrast + p.pivot
        };
        *v = cv + p.offset[c];
    }

    if p.hue.to_bits() == 50.0_f32.to_bits() && p.saturation.to_bits() == 50.0_f32.to_bits() {
        return out;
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
