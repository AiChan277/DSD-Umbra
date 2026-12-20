//! Keying (chroma, luma, difference), spill suppression (4 methods), Bezier
//! masks, and light wrap CPU twins (`SPEC_STAGE_PAGE.md` §8; M6-07).

use glam::Vec3;
use kurbo::{BezPath, PathEl, Point};
use umbra_core::scene::{MaskMode, SpillMethod};

use crate::shadow::penumbra_blur_1d_cpu;

/// Keyer parameters matching `shaders/compositing/keyer.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyerSettings {
    pub key_rgb: [f32; 3],
    /// `0` chroma, `1` luma.
    pub is_luma: bool,
    pub tol_in: f32,
    pub tol_out: f32,
    pub luma_weight: f32,
    pub spill_method: SpillMethod,
    pub spill_amount: f32,
    pub despill_luma_restore: f32,
    pub clip_black: f32,
    pub clip_white: f32,
    pub luma_k: [f32; 3],
}

impl Default for KeyerSettings {
    fn default() -> Self {
        Self {
            key_rgb: [0.05, 0.75, 0.12],
            is_luma: false,
            tol_in: 0.18,
            tol_out: 0.34,
            luma_weight: 0.5,
            spill_method: SpillMethod::Average,
            spill_amount: 0.85,
            despill_luma_restore: 0.5,
            clip_black: 0.0,
            clip_white: 1.0,
            luma_k: [0.2126, 0.7152, 0.0722],
        }
    }
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn to_ycbcr(c: Vec3, k: Vec3) -> Vec3 {
    let y = c.dot(k);
    Vec3::new(y, (c.z - y) / (2.0 * (1.0 - k.z)), (c.x - y) / (2.0 * (1.0 - k.x)))
}

/// Evaluate chroma matte in `[0, 1]` matching `keyer.wgsl`.
#[must_use]
pub fn chroma_matte(c: [f32; 3], s: &KeyerSettings) -> f32 {
    let k = Vec3::from_array(s.luma_k);
    let a = to_ycbcr(Vec3::from_array(c), k);
    let b = to_ycbcr(Vec3::from_array(s.key_rgb), k);
    let d = Vec3::new((a.x - b.x) * s.luma_weight, a.y - b.y, a.z - b.z).length();
    smoothstep(s.tol_in, s.tol_out.max(s.tol_in + 1e-4), d)
}

/// Evaluate luma matte in `[0, 1]` matching `keyer.wgsl`.
#[must_use]
pub fn luma_matte(c: [f32; 3], s: &KeyerSettings) -> f32 {
    let y = Vec3::from_array(c).dot(Vec3::from_array(s.luma_k));
    smoothstep(s.tol_in, s.tol_out.max(s.tol_in + 1e-4), y)
}

/// Evaluate band luma key with optional invert (`SPEC_STAGE 8.2`).
#[must_use]
pub fn luma_band_matte(
    c: [f32; 3],
    low: f32,
    high: f32,
    soft: f32,
    invert: bool,
    k: [f32; 3],
) -> f32 {
    let y = Vec3::from_array(c).dot(Vec3::from_array(k));
    let m = smoothstep(low - soft, low, y) * (1.0 - smoothstep(high, high + soft, y));
    if invert { 1.0 - m } else { m }
}

/// Evaluate difference key matte against a clean plate (`SPEC_STAGE 8.2`).
#[must_use]
pub fn difference_matte(fg: [f32; 3], clean_plate: [f32; 3], threshold: f32, softness: f32) -> f32 {
    let d = (fg[0] - clean_plate[0])
        .abs()
        .max((fg[1] - clean_plate[1]).abs())
        .max((fg[2] - clean_plate[2]).abs());
    smoothstep(threshold, threshold + softness.max(1e-4), d)
}

/// Despill one linear RGB pixel matching `shaders/compositing/keyer.wgsl`.
#[must_use]
pub fn despill_rgb(c: [f32; 3], s: &KeyerSettings) -> [f32; 3] {
    let key = s.key_rgb;
    let mut ch = 1usize;
    if key[2] > key[1] && key[2] > key[0] {
        ch = 2;
    }
    if key[0] > key[1] && key[0] > key[2] {
        ch = 0;
    }
    let o1 = c[(ch + 1) % 3];
    let o2 = c[(ch + 2) % 3];
    let limit = match s.spill_method {
        SpillMethod::Average => (o1 + o2) * 0.5,
        SpillMethod::DoubleAverage => (2.0 * o1 + o2) / 3.0,
        SpillMethod::Limit => o1.max(o2),
        SpillMethod::Projection3d => {
            let kv = Vec3::from_array(key);
            let cv = Vec3::from_array(c);
            let kd = (kv - Vec3::splat(kv.dot(Vec3::splat(1.0 / 3.0)))).normalize_or_zero();
            let along = (cv - Vec3::splat(cv.dot(Vec3::splat(1.0 / 3.0)))).dot(kd);
            let removed = cv - kd * along.max(0.0) * s.spill_amount;
            let k = Vec3::from_array(s.luma_k);
            let dy = cv.dot(k) - removed.dot(k);
            return (removed + Vec3::splat(dy * s.despill_luma_restore)).to_array();
        }
    };
    let mut out = c;
    let excess = (c[ch] - limit).max(0.0) * s.spill_amount;
    out[ch] -= excess;
    let add = excess * s.despill_luma_restore * s.luma_k[ch];
    [out[0] + add, out[1] + add, out[2] + add]
}

/// CPU twin of `shaders/compositing/keyer.wgsl`.
#[must_use]
pub fn apply_keyer_cpu(src: &[[f32; 4]], s: &KeyerSettings) -> Vec<[f32; 4]> {
    src.iter()
        .map(|px| {
            let denom = px[3].max(1e-6);
            let c = [px[0] / denom, px[1] / denom, px[2] / denom];
            let mut m = if s.is_luma { luma_matte(c, s) } else { chroma_matte(c, s) };
            m = ((m - s.clip_black) / (s.clip_white - s.clip_black).max(1e-4)).clamp(0.0, 1.0);
            let a = px[3] * m;
            let d = despill_rgb(c, s);
            [d[0] * a, d[1] * a, d[2] * a, a]
        })
        .collect()
}

/// Rasterize a closed cubic Bezier mask into `[0, 1]` coverage (`2x2` SSAA) with optional
/// Gaussian feather (`SPEC_STAGE 8.3`).
#[must_use]
pub fn rasterize_bezier_mask(
    points: &[[[f32; 2]; 3]],
    w: u32,
    h: u32,
    feather_px: f32,
    invert: bool,
) -> Vec<f32> {
    if points.len() < 3 {
        return vec![if invert { 1.0 } else { 0.0 }; (w * h) as usize];
    }
    let mut path = BezPath::new();
    let n = points.len();
    path.move_to(Point::new(f64::from(points[0][1][0]), f64::from(points[0][1][1])));
    for i in 0..n {
        let cur = points[i];
        let next = points[(i + 1) % n];
        path.curve_to(
            Point::new(f64::from(cur[2][0]), f64::from(cur[2][1])),
            Point::new(f64::from(next[0][0]), f64::from(next[0][1])),
            Point::new(f64::from(next[1][0]), f64::from(next[1][1])),
        );
    }
    path.close_path();

    let mut poly = Vec::new();
    kurbo::flatten(path.iter(), 0.25, |el| {
        if let PathEl::MoveTo(p) | PathEl::LineTo(p) = el {
            poly.push([p.x as f32, p.y as f32]);
        }
    });

    let mut cov = vec![0.0_f32; (w * h) as usize];
    if poly.len() >= 3 {
        for y in 0..h {
            for x in 0..w {
                let mut hits = 0u32;
                for sy in [0.25_f32, 0.75] {
                    for sx in [0.25_f32, 0.75] {
                        if point_in_poly(x as f32 + sx, y as f32 + sy, &poly) {
                            hits += 1;
                        }
                    }
                }
                cov[(y * w + x) as usize] = hits as f32 * 0.25;
            }
        }
    }
    if feather_px >= 0.3 {
        let rgba: Vec<[f32; 4]> = cov.iter().map(|&v| [v, v, v, 1.0]).collect();
        let bx = penumbra_blur_1d_cpu(&rgba, w, h, feather_px, [1, 0]);
        let by = penumbra_blur_1d_cpu(&bx, w, h, feather_px, [0, 1]);
        for (dst, src) in cov.iter_mut().zip(by.iter()) {
            *dst = src[0].clamp(0.0, 1.0);
        }
    }
    if invert {
        for v in &mut cov {
            *v = 1.0 - *v;
        }
    }
    cov
}

fn point_in_poly(px: f32, py: f32, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let [xi, yi] = poly[i];
        let [xj, yj] = poly[j];
        let hit = (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi;
        if hit {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Combine two masks in list order (`SPEC_STAGE 8.3`).
pub fn combine_mask(acc: &mut [f32], mask: &[f32], mode: MaskMode) {
    for (a, &b) in acc.iter_mut().zip(mask.iter()) {
        *a = match mode {
            MaskMode::Add => (*a + b).clamp(0.0, 1.0),
            MaskMode::Subtract => (*a - b).clamp(0.0, 1.0),
            MaskMode::Intersect => (*a * b).clamp(0.0, 1.0),
            MaskMode::Difference => (*a - b).abs().clamp(0.0, 1.0),
        };
    }
}

/// CPU twin of `shaders/compositing/light_wrap.wgsl`.
#[must_use]
pub fn apply_light_wrap_cpu(
    bg_blurred: &[[f32; 4]],
    fg: &[[f32; 4]],
    fg_alpha_blurred: &[[f32; 4]],
    amount: f32,
) -> Vec<[f32; 4]> {
    let mut out = Vec::with_capacity(fg.len());
    for i in 0..fg.len() {
        let f = fg[i];
        let edge = f[3] * (1.0 - fg_alpha_blurred[i][3]);
        out.push([
            f[0] + bg_blurred[i][0] * edge * amount,
            f[1] + bg_blurred[i][1] * edge * amount,
            f[2] + bg_blurred[i][2] * edge * amount,
            f[3],
        ]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn green_screen_chart_within_analytic_tolerance() {
        let s = KeyerSettings::default();
        // Pure green background -> alpha 0; red foreground -> alpha 1.
        let bg = apply_keyer_cpu(&[[0.05, 0.75, 0.12, 1.0]], &s);
        let fg = apply_keyer_cpu(&[[0.85, 0.15, 0.12, 1.0]], &s);
        assert!(bg[0][3] <= 1.0 / 255.0, "bg alpha {}", bg[0][3]);
        assert!((fg[0][3] - 1.0).abs() <= 1.0 / 255.0, "fg alpha {}", fg[0][3]);

        // Difference key exact zero on clean plate.
        assert!(difference_matte([0.3, 0.4, 0.5], [0.3, 0.4, 0.5], 0.05, 0.1) <= 1e-6);
        assert!(difference_matte([0.9, 0.4, 0.5], [0.3, 0.4, 0.5], 0.05, 0.1) >= 0.999);
    }

    #[test]
    fn bezier_mask_and_modes() {
        let sq = [
            [[8.0, 8.0], [8.0, 8.0], [8.0, 8.0]],
            [[24.0, 8.0], [24.0, 8.0], [24.0, 8.0]],
            [[24.0, 24.0], [24.0, 24.0], [24.0, 24.0]],
            [[8.0, 24.0], [8.0, 24.0], [8.0, 24.0]],
        ];
        let mut m = rasterize_bezier_mask(&sq, 32, 32, 0.0, false);
        assert_eq!(m[16 * 32 + 16], 1.0);
        assert_eq!(m[2 * 32 + 2], 0.0);
        let m2 = m.clone();
        combine_mask(&mut m, &m2, MaskMode::Subtract);
        assert_eq!(m[16 * 32 + 16], 0.0);
    }
}
