//! CPU reference for Color page Curves (`SPEC_COLOR_PAGE.md` §7.4, M4-09).
//!
//! Mirrors `shaders/color/curves.wgsl` (`1024 x 9` RGBA32F LUT):
//! - Row 0: custom R, G, B, Y (Fritsch-Carlson monotone cubic Hermite, linear end extrapolation)
//! - Row 1: Hue vs Hue (turns offset, neutral 0.0; periodic Catmull-Rom)
//! - Row 2: Hue vs Sat (gain, neutral 1.0; periodic Catmull-Rom)
//! - Row 3: Hue vs Lum (offset, neutral 0.0; periodic Catmull-Rom)
//! - Row 4: Lum vs Sat (gain, neutral 1.0; monotone cubic)
//! - Row 5: Sat vs Sat (gain, neutral 1.0; monotone cubic)
//! - Row 6: Sat vs Lum (offset, neutral 0.0; monotone cubic)

use crate::luma::LumaWeights;
use umbra_core::color_graph::{Curves, SplinePoint};

pub const CURVE_LUT_WIDTH: usize = 1024;
pub const CURVE_LUT_HEIGHT: usize = 9;

fn sort_and_dedup(points: &[SplinePoint]) -> Vec<SplinePoint> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6);
    pts
}

/// Evaluate a monotone cubic Hermite spline (Fritsch-Carlson) with linear end extrapolation.
#[must_use]
pub fn eval_monotone_cubic(points: &[SplinePoint], x: f32) -> f32 {
    if points.is_empty() {
        return x;
    }
    let mut pts = sort_and_dedup(points);
    if pts.first().is_none_or(|p| p[0] > 1e-6) {
        pts.insert(0, [0.0, 0.0]);
    }
    if pts.last().is_none_or(|p| p[0] < 1.0 - 1e-6) {
        pts.push([1.0, 1.0]);
    }
    let n = pts.len();
    if n < 2 {
        return pts[0][1];
    }
    let mut dx = Vec::with_capacity(n - 1);
    let mut m = Vec::with_capacity(n - 1);
    for i in 0..(n - 1) {
        let h = (pts[i + 1][0] - pts[i][0]).max(1e-6);
        dx.push(h);
        m.push((pts[i + 1][1] - pts[i][1]) / h);
    }
    let mut t = vec![0.0_f32; n];
    t[0] = m[0];
    t[n - 1] = m[n - 2];
    for i in 1..(n - 1) {
        if m[i - 1] * m[i] <= 0.0 {
            t[i] = 0.0;
        } else {
            let w1 = 2.0 * dx[i] + dx[i - 1];
            let w2 = dx[i] + 2.0 * dx[i - 1];
            t[i] = (w1 + w2) / (w1 / m[i - 1] + w2 / m[i]);
        }
    }
    if x <= pts[0][0] {
        return pts[0][1] + t[0] * (x - pts[0][0]);
    }
    if x >= pts[n - 1][0] {
        return pts[n - 1][1] + t[n - 1] * (x - pts[n - 1][0]);
    }
    let seg = (0..(n - 1)).find(|&i| x <= pts[i + 1][0]).unwrap_or(n - 2);
    let h = dx[seg];
    let s = (x - pts[seg][0]) / h;
    let s2 = s * s;
    let s3 = s2 * s;
    (2.0 * s3 - 3.0 * s2 + 1.0) * pts[seg][1]
        + (s3 - 2.0 * s2 + s) * h * t[seg]
        + (-2.0 * s3 + 3.0 * s2) * pts[seg + 1][1]
        + (s3 - s2) * h * t[seg + 1]
}

/// Evaluate a non-wrapping flat-neutral curve (`Lum vs Sat`, `Sat vs Sat`, `Sat vs Lum`).
#[must_use]
pub fn eval_flat_curve(points: &[SplinePoint], x: f32, neutral: f32) -> f32 {
    if points.is_empty() {
        return neutral;
    }
    let mut pts = sort_and_dedup(points);
    if pts.first().is_none_or(|p| p[0] > 1e-6) {
        pts.insert(0, [0.0, neutral]);
    }
    if pts.last().is_none_or(|p| p[0] < 1.0 - 1e-6) {
        pts.push([1.0, neutral]);
    }
    eval_monotone_cubic(&pts, x.clamp(0.0, 1.0))
}

/// Evaluate a periodic Catmull-Rom spline over hue domain `[0, 1)`.
#[must_use]
pub fn eval_periodic_catmull_rom(points: &[SplinePoint], x: f32, neutral: f32) -> f32 {
    if points.is_empty() {
        return neutral;
    }
    let mut pts: Vec<SplinePoint> = points.iter().map(|p| [p[0].rem_euclid(1.0), p[1]]).collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6);
    let n = pts.len();
    if n == 1 {
        return pts[0][1];
    }
    let xw = x.rem_euclid(1.0);
    // Find segment i where pts[i].x <= xw < pts[i+1].x (wrapping from n-1 to 0).
    let mut seg = n - 1;
    for i in 0..(n - 1) {
        if xw >= pts[i][0] && xw < pts[i + 1][0] {
            seg = i;
            break;
        }
    }
    let get = |idx: isize| -> SplinePoint {
        let wrap = idx.div_euclid(n as isize);
        let k = idx.rem_euclid(n as isize) as usize;
        [pts[k][0] + wrap as f32, pts[k][1]]
    };
    let p0 = get(seg as isize - 1);
    let p1 = get(seg as isize);
    let p2 = get(seg as isize + 1);
    let p3 = get(seg as isize + 2);
    let xq = if seg == n - 1 && xw < pts[0][0] { xw + 1.0 } else { xw };
    let h = (p2[0] - p1[0]).max(1e-6);
    let t = ((xq - p1[0]) / h).clamp(0.0, 1.0);
    let m1 = (p2[1] - p0[1]) / (p2[0] - p0[0]).max(1e-6) * h;
    let m2 = (p3[1] - p1[1]) / (p3[0] - p1[0]).max(1e-6) * h;
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * p1[1]
        + (t3 - 2.0 * t2 + t) * m1
        + (-2.0 * t3 + 3.0 * t2) * p2[1]
        + (t3 - t2) * m2
}

/// Bake all custom + HSL curves into a `1024 x 9` `RGBA32F` LUT matching `shaders/color/curves.wgsl`.
#[must_use]
pub fn bake_curves_lut(c: &Curves) -> Vec<[f32; 4]> {
    let mut lut = vec![[0.0_f32; 4]; CURVE_LUT_WIDTH * CURVE_LUT_HEIGHT];
    let denom = (CURVE_LUT_WIDTH - 1) as f32;
    for i in 0..CURVE_LUT_WIDTH {
        let x = i as f32 / denom;
        lut[i] = [
            eval_monotone_cubic(&c.r, x),
            eval_monotone_cubic(&c.g, x),
            eval_monotone_cubic(&c.b, x),
            eval_monotone_cubic(&c.y, x),
        ];
        lut[CURVE_LUT_WIDTH + i] =
            [eval_periodic_catmull_rom(&c.hue_vs_hue, x, 0.0), 0.0, 0.0, 0.0];
        lut[2 * CURVE_LUT_WIDTH + i] =
            [eval_periodic_catmull_rom(&c.hue_vs_sat, x, 1.0), 0.0, 0.0, 0.0];
        lut[3 * CURVE_LUT_WIDTH + i] =
            [eval_periodic_catmull_rom(&c.hue_vs_lum, x, 0.0), 0.0, 0.0, 0.0];
        lut[4 * CURVE_LUT_WIDTH + i] = [eval_flat_curve(&c.lum_vs_sat, x, 1.0), 0.0, 0.0, 0.0];
        lut[5 * CURVE_LUT_WIDTH + i] = [eval_flat_curve(&c.sat_vs_sat, x, 1.0), 0.0, 0.0, 0.0];
        lut[6 * CURVE_LUT_WIDTH + i] = [eval_flat_curve(&c.sat_vs_lum, x, 0.0), 0.0, 0.0, 0.0];
    }
    lut
}

fn lut_row(lut: &[[f32; 4]], row: usize, x: f32) -> [f32; 4] {
    let w = CURVE_LUT_WIDTH as f32;
    let base = row * CURVE_LUT_WIDTH;
    // SPEC_COLOR 7.4.1: Custom YRGB curves (row 0) linearly extrapolate outside [0, 1] without clipping.
    if row == 0 {
        if x < 0.0 {
            let a0 = lut[base];
            let a1 = lut[base + 1];
            let dx = x * (w - 1.0);
            return std::array::from_fn(|k| a0[k] + (a1[k] - a0[k]) * dx);
        }
        if x > 1.0 {
            let b0 = lut[base + CURVE_LUT_WIDTH - 2];
            let b1 = lut[base + CURVE_LUT_WIDTH - 1];
            let dx = (x - 1.0) * (w - 1.0);
            return std::array::from_fn(|k| b1[k] + (b1[k] - b0[k]) * dx);
        }
    }
    let p = x.clamp(0.0, 1.0) * (w - 1.0);
    let i = p.floor() as usize;
    let i1 = (i + 1).min(CURVE_LUT_WIDTH - 1);
    let f = p - p.floor();
    let a = lut[base + i];
    let b = lut[base + i1];
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * f)
}

fn hue01(c: [f32; 3]) -> f32 {
    let mx = c[0].max(c[1].max(c[2]));
    let mn = c[0].min(c[1].min(c[2]));
    let d = mx - mn;
    if d <= 1e-6 {
        return 0.0;
    }
    let h = if (mx - c[0]).abs() <= 1e-12 {
        (c[1] - c[2]) / d
    } else if (mx - c[1]).abs() <= 1e-12 {
        2.0 + (c[2] - c[0]) / d
    } else {
        4.0 + (c[0] - c[1]) / d
    };
    (h / 6.0 + 1.0).rem_euclid(1.0)
}

/// Soft clip mirroring `shaders/color/curves.wgsl:44-57`.
#[must_use]
pub fn soft_clip(x: f32, lo: f32, hi: f32) -> f32 {
    let mut v = x;
    if hi > 0.0 && v > 1.0 - hi {
        let t = v - (1.0 - hi);
        v = (1.0 - hi) + hi * (1.0 - (-t / hi).exp());
    }
    if lo > 0.0 && v < lo {
        let t = lo - v;
        v = lo - lo * (1.0 - (-t / lo).exp());
    }
    v
}

/// Evaluate baked curves on one pixel matching `shaders/color/curves.wgsl` identically.
#[must_use]
pub fn apply_from_lut(
    c: &Curves,
    lut: &[[f32; 4]],
    rgb: [f32; 3],
    weights: LumaWeights,
) -> [f32; 3] {
    let iy = c.intensity[3] / 100.0;
    let yv = [lut_row(lut, 0, rgb[0])[3], lut_row(lut, 0, rgb[1])[3], lut_row(lut, 0, rgb[2])[3]];
    let mut px = [
        rgb[0] + (yv[0] - rgb[0]) * iy,
        rgb[1] + (yv[1] - rgb[1]) * iy,
        rgb[2] + (yv[2] - rgb[2]) * iy,
    ];
    let ir = c.intensity[0] / 100.0;
    let ig = c.intensity[1] / 100.0;
    let ib = c.intensity[2] / 100.0;
    px = [
        px[0] + (lut_row(lut, 0, px[0])[0] - px[0]) * ir,
        px[1] + (lut_row(lut, 0, px[1])[1] - px[1]) * ig,
        px[2] + (lut_row(lut, 0, px[2])[2] - px[2]) * ib,
    ];
    let [y, cb, cr] = weights.to_ycbcr(px);
    let h = hue01(px);
    let chroma = (cb * cb + cr * cr).sqrt();
    let sat_n = (chroma * 2.0).clamp(0.0, 1.0);
    let hue_shift = lut_row(lut, 1, h)[0] * std::f32::consts::TAU;
    let sat_gain = lut_row(lut, 2, h)[0] * lut_row(lut, 4, y)[0] * lut_row(lut, 5, sat_n)[0];
    let lum_off = lut_row(lut, 3, h)[0] + lut_row(lut, 6, sat_n)[0];
    let (s, co) = hue_shift.sin_cos();
    let cb2 = (cb * co - cr * s) * sat_gain;
    let cr2 = (cb * s + cr * co) * sat_gain;
    let out = weights.from_ycbcr([y + lum_off, cb2, cr2]);
    let lo = c.soft_clip_low;
    let hi = c.soft_clip_high;
    [soft_clip(out[0], lo, hi), soft_clip(out[1], lo, hi), soft_clip(out[2], lo, hi)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    #[test]
    fn monotone_cubic_never_overshoots_step() {
        let pts = vec![[0.0, 0.0], [0.4, 0.1], [0.5, 0.9], [1.0, 1.0]];
        let mut prev = eval_monotone_cubic(&pts, 0.0);
        for i in 1..=200 {
            let v = eval_monotone_cubic(&pts, i as f32 / 200.0);
            assert!(v >= prev - 1e-6, "non-monotone at i={i}: {v} < {prev}");
            assert!((0.0..=1.0).contains(&v));
            prev = v;
        }
    }

    #[test]
    fn default_curves_bake_to_identity() {
        let c = Curves::default();
        let lut = bake_curves_lut(&c);
        for px in [[0.0, 0.0, 0.0], [0.35, 0.5, 0.72], [0.9, 0.2, 0.1]] {
            let out = apply_from_lut(&c, &lut, px, BT709);
            for ch in 0..3 {
                assert!((out[ch] - px[ch]).abs() < 1e-5, "{px:?} -> {out:?}");
            }
        }
    }

    #[test]
    fn periodic_catmull_rom_wraps_smoothly() {
        let pts = vec![[0.0, 0.1], [0.25, -0.05], [0.5, 0.0], [0.75, 0.08]];
        let a = eval_periodic_catmull_rom(&pts, 0.0, 0.0);
        let b = eval_periodic_catmull_rom(&pts, 1.0, 0.0);
        let l = eval_periodic_catmull_rom(&pts, 0.9999, 0.0);
        assert!((a - b).abs() < 1e-6);
        assert!((a - l).abs() < 1e-3);
    }

    #[test]
    fn custom_curves_linearly_extrapolate_outside_unit_range() {
        let c = Curves { y: vec![[0.0, 0.1], [1.0, 0.9]], ..Curves::default() };
        let lut = bake_curves_lut(&c);
        let neg = apply_from_lut(&c, &lut, [-0.25, -0.25, -0.25], BT709);
        let hdr = apply_from_lut(&c, &lut, [1.5, 1.5, 1.5], BT709);
        // slope = 0.8 -> at -0.25: 0.1 - 0.2 = -0.1; at 1.5: 0.9 + 0.4 = 1.3 (unclipped).
        assert!((neg[0] - (-0.1)).abs() < 2e-3, "got {neg:?}");
        assert!((hdr[0] - 1.3).abs() < 2e-3, "got {hdr:?}");
    }
}
