//! CPU reference for Color page Qualifier & Matte Finesse (`SPEC_COLOR_PAGE.md` §8.2, M5-02).
//!
//! Mirrors `shaders/color/qualifier.wgsl` for HSL/RGB/Luma/3D keying and scalar Matte Finesse,
//! plus full spatial Matte Finesse ops (pre-filter, morph open/close/shrink/grow, blur with
//! in/out ratio, bilateral denoise).

use crate::luma::LumaWeights;
use crate::primaries::gaussian_blur_luma;
use umbra_core::color_graph::{MatteFinesse, MorphMode, Qualifier, RangeSoft};

const TWO_PI: f32 = std::f32::consts::TAU;

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Soft range evaluation matching `shaders/color/qualifier.wgsl::soft_range`.
#[must_use]
pub fn soft_range(x: f32, r: RangeSoft) -> f32 {
    let lo = smoothstep(r.low - r.low_soft.max(1e-5), r.low, x);
    let hi = 1.0 - smoothstep(r.high, r.high + r.high_soft.max(1e-5), x);
    lo * hi
}

/// Circular soft range evaluation for hue in turns `0..1` (`qualifier.wgsl::soft_range_circ`).
#[must_use]
pub fn soft_range_circ(x: f32, r: RangeSoft) -> f32 {
    soft_range(x, r).max(soft_range(x - 1.0, r)).max(soft_range(x + 1.0, r))
}

/// Convert RGB to `(hue_turns 0..1, sat 0..1, lum)` matching `qualifier.wgsl::hsl`.
#[must_use]
pub fn rgb_to_hsl_q(rgb: [f32; 3], weights: LumaWeights) -> [f32; 3] {
    let [y, cb, cr] = weights.to_ycbcr(rgb);
    let h = (cr.atan2(cb) / TWO_PI + 1.0).rem_euclid(1.0);
    let s = ((cb * cb + cr * cr).sqrt() * 2.0).clamp(0.0, 1.0);
    [h, s, y]
}

/// Evaluate raw qualifier matte in `[0, 1]` for a single pixel before spatial Matte Finesse.
#[must_use]
pub fn eval_raw_pixel(q: &Qualifier, rgb: [f32; 3], weights: LumaWeights) -> f32 {
    match q {
        Qualifier::None => 1.0,
        Qualifier::Hsl { hue, sat, lum, use_hue, use_sat, use_lum } => {
            let [h, s, y] = rgb_to_hsl_q(rgb, weights);
            let mut k = 1.0_f32;
            if *use_hue {
                k *= soft_range_circ(h, *hue);
            }
            if *use_sat {
                k *= soft_range(s, *sat);
            }
            if *use_lum {
                k *= soft_range(y, *lum);
            }
            k
        }
        Qualifier::Rgb { r, g, b } => {
            soft_range(rgb[0], *r) * soft_range(rgb[1], *g) * soft_range(rgb[2], *b)
        }
        Qualifier::Luma { lum } => soft_range(weights.luma(rgb), *lum),
        Qualifier::ThreeD { samples, tolerance, softness, .. } => {
            if samples.is_empty() {
                return 0.0;
            }
            let ycc = weights.to_ycbcr(rgb);
            let tol = tolerance.max(1e-5);
            let soft = softness.max(1e-5);
            let mut best_d = f32::MAX;
            for s in samples {
                let dx = ycc[0] - s[0];
                let dy = ycc[1] - s[1];
                let dz = ycc[2] - s[2];
                best_d = best_d.min((dx * dx + dy * dy + dz * dz).sqrt());
            }
            1.0 - smoothstep(tol, tol + soft, best_d)
        }
    }
}

/// Scalar Matte Finesse matching `shaders/color/qualifier.wgsl::finesse` (`SPEC_COLOR 8.2`:
/// Black Clip then White Clip; Clean Black/White are spatial morphological ops).
#[must_use]
pub fn apply_scalar_finesse(k_in: f32, f: &MatteFinesse) -> f32 {
    let bc = (f.black_clip / 100.0).clamp(0.0, 0.999);
    let wc = (f.white_clip / 100.0).clamp(0.001, 1.0);
    let mut m = ((k_in - bc) / (1.0 - bc).max(1e-4)).clamp(0.0, 1.0);
    m = (m / wc).clamp(0.0, 1.0);
    if f.invert { 1.0 - m } else { m }
}

/// Sample the 5x5 neighbourhood average in RGB (`SPEC_COLOR 8.2`).
#[must_use]
pub fn picker_sample_5x5(rgba: &[[f32; 4]], w: u32, h: u32, cx: u32, cy: u32) -> [f32; 3] {
    let wi = w as i32;
    let hi = h as i32;
    let mut sum = [0.0_f32; 3];
    let mut cnt = 0.0_f32;
    for dy in -2..=2 {
        for dx in -2..=2 {
            let x = (cx as i32 + dx).clamp(0, wi - 1);
            let y = (cy as i32 + dy).clamp(0, hi - 1);
            let p = rgba[(y * wi + x) as usize];
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
            cnt += 1.0;
        }
    }
    [sum[0] / cnt, sum[1] / cnt, sum[2] / cnt]
}

/// Add a picked YCbCr sample to a `ThreeD` qualifier (or initialize one).
pub fn picker_add_3d(q: &mut Qualifier, rgb: [f32; 3], weights: LumaWeights) {
    let ycc = weights.to_ycbcr(rgb);
    match q {
        Qualifier::ThreeD { samples, .. } => samples.push(ycc),
        _ => {
            *q = Qualifier::ThreeD {
                samples: vec![ycc],
                tolerance: 0.08,
                softness: 0.05,
                despill: false,
            };
        }
    }
}

/// Remove the nearest picked sample within `tolerance` from a `ThreeD` qualifier.
pub fn picker_subtract_3d(q: &mut Qualifier, rgb: [f32; 3], weights: LumaWeights) {
    if let Qualifier::ThreeD { samples, tolerance, .. } = q {
        let ycc = weights.to_ycbcr(rgb);
        let t2 = (*tolerance * 2.0).max(0.05).powi(2);
        samples.retain(|s| {
            let d2 = (s[0] - ycc[0]).powi(2) + (s[1] - ycc[1]).powi(2) + (s[2] - ycc[2]).powi(2);
            d2 > t2
        });
    }
}

/// Morphological min (erode/shrink) or max (dilate/grow) pass on a scalar matte.
#[must_use]
pub fn morph_step(src: &[f32], w: u32, h: u32, radius: i32, dilate: bool) -> Vec<f32> {
    if radius <= 0 {
        return src.to_vec();
    }
    let wi = w as i32;
    let hi = h as i32;
    let mut out = vec![0.0_f32; src.len()];
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = if dilate { f32::MIN } else { f32::MAX };
            for dy in -radius..=radius {
                for dx in -radius..=radius {
                    let sx = (x + dx).clamp(0, wi - 1);
                    let sy = (y + dy).clamp(0, hi - 1);
                    let v = src[(sy * wi + sx) as usize];
                    acc = if dilate { acc.max(v) } else { acc.min(v) };
                }
            }
            out[(y * wi + x) as usize] = acc;
        }
    }
    out
}

/// Edge-preserving bilateral denoise on a scalar matte.
#[must_use]
pub fn bilateral_denoise(src: &[f32], w: u32, h: u32, strength: f32) -> Vec<f32> {
    if strength <= 1e-4 {
        return src.to_vec();
    }
    let wi = w as i32;
    let hi = h as i32;
    let sigma_s = 1.5_f32;
    let sigma_r = (strength / 100.0 * 0.4).max(1e-3);
    let mut out = vec![0.0_f32; src.len()];
    for y in 0..hi {
        for x in 0..wi {
            let center = src[(y * wi + x) as usize];
            let mut acc = 0.0_f32;
            let mut wsum = 0.0_f32;
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let sx = (x + dx).clamp(0, wi - 1);
                    let sy = (y + dy).clamp(0, hi - 1);
                    let v = src[(sy * wi + sx) as usize];
                    let gs = (-((dx * dx + dy * dy) as f32) / (2.0 * sigma_s * sigma_s)).exp();
                    let dr = v - center;
                    let gr = (-(dr * dr) / (2.0 * sigma_r * sigma_r)).exp();
                    let wt = gs * gr;
                    acc += wt * v;
                    wsum += wt;
                }
            }
            out[(y * wi + x) as usize] = acc / wsum.max(1e-6);
        }
    }
    out
}

/// Evaluate a full-frame `Qualifier` + full spatial `MatteFinesse` pipeline (`SPEC_COLOR 8.2`).
#[must_use]
pub fn eval_frame(
    q: &Qualifier,
    f: &MatteFinesse,
    w: u32,
    h: u32,
    rgb: &[[f32; 3]],
    weights: LumaWeights,
) -> Vec<f32> {
    let pre_src: Vec<[f32; 3]> = if f.pre_filter > 1e-4 {
        let sigma = (f.pre_filter / 100.0) * 0.005 * (h as f32).max(1.0);
        let r_ch = gaussian_blur_luma(w, h, &rgb.iter().map(|p| p[0]).collect::<Vec<_>>(), sigma);
        let g_ch = gaussian_blur_luma(w, h, &rgb.iter().map(|p| p[1]).collect::<Vec<_>>(), sigma);
        let b_ch = gaussian_blur_luma(w, h, &rgb.iter().map(|p| p[2]).collect::<Vec<_>>(), sigma);
        (0..rgb.len()).map(|i| [r_ch[i], g_ch[i], b_ch[i]]).collect()
    } else {
        rgb.to_vec()
    };

    let mut key: Vec<f32> = pre_src.iter().map(|&p| eval_raw_pixel(q, p, weights)).collect();
    if f.clean_black > 1e-4 {
        // Morphological open (erode -> dilate) cleaning isolated bright specks on dark regions.
        let rad = (f.clean_black / 25.0).ceil() as i32;
        let strength = (f.clean_black / 100.0).clamp(0.0, 1.0);
        let eroded = morph_step(&key, w, h, rad, false);
        let opened = morph_step(&eroded, w, h, rad, true);
        for (k, &o) in key.iter_mut().zip(&opened) {
            if *k < 0.5 || o < *k {
                *k += (o - *k) * strength;
            }
        }
    }
    if f.clean_white > 1e-4 {
        // Morphological close (dilate -> erode) filling small dark pinholes inside bright regions.
        let rad = (f.clean_white / 25.0).ceil() as i32;
        let strength = (f.clean_white / 100.0).clamp(0.0, 1.0);
        let dilated = morph_step(&key, w, h, rad, true);
        let closed = morph_step(&dilated, w, h, rad, false);
        for (k, &c) in key.iter_mut().zip(&closed) {
            if *k > 0.5 || c > *k {
                *k += (c - *k) * strength;
            }
        }
    }
    for k in &mut key {
        *k = apply_scalar_finesse(*k, &MatteFinesse { invert: false, ..*f });
    }
    if f.blur_radius > 1e-4 {
        // SPEC_COLOR 8.2: sigma = radius * 0.1 % of height.
        let sigma = f.blur_radius * 0.001 * (h as f32).max(1.0);
        let blurred = gaussian_blur_luma(w, h, &key, sigma);
        let ratio = (f.in_out_ratio / 100.0).clamp(-1.0, 1.0);
        for (k, &b) in key.iter_mut().zip(&blurred) {
            *k = if ratio < 0.0 {
                b.min(*k) * (-ratio) + b * (1.0 + ratio)
            } else {
                b.max(*k) * ratio + b * (1.0 - ratio)
            };
        }
    }
    if f.morph_radius.abs() > 1e-4 {
        let rad = (f.morph_radius.abs() / 25.0).ceil() as i32;
        let iters = f.morph_iterations.max(1);
        match f.morph_mode {
            MorphMode::ShrinkGrow => {
                let dilate = f.morph_radius > 0.0;
                for _ in 0..iters {
                    key = morph_step(&key, w, h, rad, dilate);
                }
            }
            MorphMode::Open => {
                for _ in 0..iters {
                    key = morph_step(&key, w, h, rad, false);
                    key = morph_step(&key, w, h, rad, true);
                }
            }
            MorphMode::Close => {
                for _ in 0..iters {
                    key = morph_step(&key, w, h, rad, true);
                    key = morph_step(&key, w, h, rad, false);
                }
            }
        }
    }
    if f.denoise > 1e-4 {
        key = bilateral_denoise(&key, w, h, f.denoise);
    }
    if f.invert {
        for k in &mut key {
            *k = 1.0 - *k;
        }
    }
    key
}

/// Pack `RangeSoft` matching `shaders/color/qualifier.wgsl`.
#[must_use]
pub const fn has_spatial_finesse(f: &MatteFinesse) -> bool {
    f.pre_filter > 1e-4
        || f.clean_black > 1e-4
        || f.clean_white > 1e-4
        || f.blur_radius > 1e-4
        || f.morph_radius.abs() > 1e-4
        || f.denoise > 1e-4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    #[test]
    fn hsl_rgb_luma_and_3d_qualifiers_key_synthetic_chart() {
        let red = [0.8, 0.1, 0.1];
        let green = [0.1, 0.8, 0.1];
        let [rh, rs, rl] = rgb_to_hsl_q(red, BT709);
        let q_hsl = Qualifier::Hsl {
            hue: RangeSoft { low: rh - 0.05, high: rh + 0.05, low_soft: 0.02, high_soft: 0.02 },
            sat: RangeSoft { low: rs - 0.2, high: 1.0, low_soft: 0.05, high_soft: 0.05 },
            lum: RangeSoft { low: rl - 0.2, high: 1.0, low_soft: 0.05, high_soft: 0.05 },
            use_hue: true,
            use_sat: true,
            use_lum: true,
        };
        assert!(eval_raw_pixel(&q_hsl, red, BT709) > 0.99);
        assert!(eval_raw_pixel(&q_hsl, green, BT709) < 0.01);

        let q_rgb = Qualifier::Rgb {
            r: RangeSoft { low: 0.5, high: 1.0, low_soft: 0.05, high_soft: 0.05 },
            g: RangeSoft { low: 0.0, high: 0.3, low_soft: 0.05, high_soft: 0.05 },
            b: RangeSoft { low: 0.0, high: 0.3, low_soft: 0.05, high_soft: 0.05 },
        };
        assert!(eval_raw_pixel(&q_rgb, red, BT709) > 0.99);
        assert!(eval_raw_pixel(&q_rgb, green, BT709) < 0.01);

        let q_lum = Qualifier::Luma {
            lum: RangeSoft { low: 0.4, high: 1.0, low_soft: 0.05, high_soft: 0.05 },
        };
        assert!(eval_raw_pixel(&q_lum, green, BT709) > 0.9);
        assert!(eval_raw_pixel(&q_lum, red, BT709) < 0.1);

        let mut q_3d = Qualifier::None;
        picker_add_3d(&mut q_3d, red, BT709);
        assert!(eval_raw_pixel(&q_3d, red, BT709) > 0.99);
        assert!(eval_raw_pixel(&q_3d, green, BT709) < 0.01);
        picker_subtract_3d(&mut q_3d, red, BT709);
        assert!(eval_raw_pixel(&q_3d, red, BT709) < 0.01);
    }

    #[test]
    fn matte_finesse_ops_behave_as_specified() {
        let mut src = vec![0.0_f32; 9 * 9];
        src[4 * 9 + 4] = 1.0;
        let grown = morph_step(&src, 9, 9, 1, true);
        assert!(grown[4 * 9 + 3] > 0.99 && grown[3 * 9 + 4] > 0.99);
        let shrunk = morph_step(&grown, 9, 9, 1, false);
        assert!(shrunk[4 * 9 + 4] > 0.99 && shrunk[4 * 9 + 2] < 0.01);

        let f_clip = MatteFinesse { black_clip: 20.0, white_clip: 80.0, ..Default::default() };
        assert!((apply_scalar_finesse(0.1, &f_clip)).abs() < 1e-6);
        assert!((apply_scalar_finesse(0.9, &f_clip) - 1.0).abs() < 1e-6);
        // k = (0.5 - 0.2) / 0.8 = 0.375; 0.375 / 0.8 = 0.46875 per SPEC_COLOR 8.2.
        assert!((apply_scalar_finesse(0.5, &f_clip) - 0.46875).abs() < 1e-5);

        let denoised = bilateral_denoise(&grown, 9, 9, 50.0);
        assert!(denoised[4 * 9 + 4] > 0.5 && denoised[0] < 0.1);
    }

    #[test]
    fn eval_frame_follows_spec_color_8_2_order_and_sigma() {
        // Test Clean Black removes an isolated false-positive speck inside dark surround, and
        // Morph Open/Close + Blur (0.1% height per unit) run in SPEC_COLOR 8.2 order.
        let (w, h) = (32_u32, 100_u32);
        let mut rgb = vec![[0.05_f32, 0.05, 0.05]; (w * h) as usize];
        // Isolated bright pixel in dark surround (should be removed by Clean Black).
        rgb[5 * w as usize + 5] = [0.95, 0.95, 0.95];
        // Solid bright block with a single black pinhole in the center (fixed by Clean White).
        for y in 40..60 {
            for x in 10..22 {
                rgb[(y * w + x) as usize] = [0.95, 0.95, 0.95];
            }
        }
        rgb[50 * w as usize + 16] = [0.05, 0.05, 0.05];

        let q = Qualifier::Luma {
            lum: RangeSoft { low: 0.5, high: 1.0, low_soft: 0.02, high_soft: 0.02 },
        };
        let fin_clean =
            MatteFinesse { clean_black: 100.0, clean_white: 100.0, ..Default::default() };
        assert!(has_spatial_finesse(&fin_clean));
        let k_clean = eval_frame(&q, &fin_clean, w, h, &rgb, BT709);
        assert!(k_clean[5 * w as usize + 5] < 0.05, "Clean Black should remove speck");
        assert!(k_clean[50 * w as usize + 16] > 0.95, "Clean White should fill pinhole");

        // Verify Blur sigma = 50 * 0.001 * 100 = 5.0 px spreads significantly farther than 0.5 px.
        let fin_blur = MatteFinesse { blur_radius: 50.0, ..Default::default() };
        let k_blur = eval_frame(&q, &fin_blur, w, h, &rgb, BT709);
        assert!(
            k_blur[35 * w as usize + 16] > 0.05,
            "5 px blur halo expected at 5 px distance, got {}",
            k_blur[35 * w as usize + 16]
        );

        // Verify MorphMode::Open preserves solid interior while discarding thin edge protrusion.
        let fin_open = MatteFinesse {
            morph_mode: MorphMode::Open,
            morph_radius: 25.0,
            morph_iterations: 1,
            ..Default::default()
        };
        let k_open = eval_frame(&q, &fin_open, w, h, &rgb, BT709);
        assert!(k_open[5 * w as usize + 5] < 0.05);
        assert!(k_open[45 * w as usize + 16] > 0.95);
    }
}
