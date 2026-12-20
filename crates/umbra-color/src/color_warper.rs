//! CPU reference for the Color Warper (`SPEC_COLOR_PAGE.md` §8.1, M5-01).
//!
//! Solves Hue-Saturation and Chroma-Luma pinned meshes with a thin-plate spline (TPS)
//! and bakes a dense `256 x 64` RGBA32F displacement field `(d_hue_turns, sat_gain, luma_offset, 0)`
//! matching `shaders/color/color_warper.wgsl`.

use crate::luma::LumaWeights;
use umbra_core::color_graph::ColorWarper;

pub const WARP_FIELD_W: usize = 256;
pub const WARP_FIELD_H: usize = 64;

const TWO_PI: f32 = std::f32::consts::TAU;

/// Return `true` when both Hue-Sat and Chroma-Luma meshes have no active displacements.
#[must_use]
pub fn is_identity(w: &ColorWarper) -> bool {
    let hs_zero = w.hue_sat_pins.iter().all(|p| p[0].abs() < 1e-7 && p[1].abs() < 1e-7);
    let cl_zero = w
        .chroma_luma_pins
        .iter()
        .all(|p| p[0].abs() < 1e-7 && p[1].abs() < 1e-7 && p[2].abs() < 1e-7);
    hs_zero && cl_zero
}

/// Clamp Hue-Sat mesh resolution to the documented `6..=16` (`SPEC_COLOR 8.1` / `M5-01`).
#[must_use]
pub fn clamped_mesh_res(res: u8) -> u8 {
    res.clamp(6, 16)
}

/// Pin (lock) vertex `idx` so smoothing keeps it fixed.
pub fn pin_vertex(w: &mut ColorWarper, idx: u32) {
    if !w.locked_pins.contains(&idx) {
        w.locked_pins.push(idx);
    }
}

/// Grab vertex `idx` in the Hue-Saturation mesh and set its displacement `(d_hue_turns, d_sat)`.
pub fn grab_hue_sat(w: &mut ColorWarper, ring: u8, spoke: u8, delta: [f32; 2]) {
    let hp = usize::from(w.hue_points.clamp(6, 36));
    let sr = usize::from(w.sat_rings.clamp(1, 16));
    let need = hp * sr;
    if w.hue_sat_pins.len() < need {
        w.hue_sat_pins.resize(need, [0.0, 0.0]);
    }
    let idx = (usize::from(ring) % sr) * hp + (usize::from(spoke) % hp);
    w.hue_sat_pins[idx] = delta;
}

/// Smooth unlocked Hue-Saturation displacements by one Laplacian iteration.
pub fn smooth_hue_sat(w: &mut ColorWarper, amount: f32) {
    let hp = usize::from(w.hue_points.clamp(6, 36));
    let sr = usize::from(w.sat_rings.clamp(1, 16));
    let need = hp * sr;
    if w.hue_sat_pins.len() < need {
        return;
    }
    let a = amount.clamp(0.0, 1.0);
    let src = w.hue_sat_pins.clone();
    for r in 0..sr {
        for h in 0..hp {
            let idx = r * hp + h;
            if w.locked_pins.contains(&(idx as u32)) {
                continue;
            }
            let left = src[r * hp + (h + hp - 1) % hp];
            let right = src[r * hp + (h + 1) % hp];
            let mut avg = [left[0] + right[0], left[1] + right[1]];
            let mut cnt = 2.0_f32;
            if r > 0 {
                let d = src[(r - 1) * hp + h];
                avg[0] += d[0];
                avg[1] += d[1];
                cnt += 1.0;
            }
            if r + 1 < sr {
                let u = src[(r + 1) * hp + h];
                avg[0] += u[0];
                avg[1] += u[1];
                cnt += 1.0;
            }
            avg[0] /= cnt;
            avg[1] /= cnt;
            w.hue_sat_pins[idx] = [
                src[idx][0] + a * (avg[0] - src[idx][0]),
                src[idx][1] + a * (avg[1] - src[idx][1]),
            ];
        }
    }
}

/// Thin-plate spline radial kernel `r^2 ln(r)` (zero at `r = 0`).
#[inline]
fn tps_phi(r2: f64) -> f64 {
    if r2 <= 1e-18 { 0.0 } else { 0.5 * r2 * r2.ln() }
}

/// Solve `A * x = b` via Gaussian elimination with partial pivoting; returns `None` if singular.
fn solve_linear(mut a: Vec<f64>, mut b: Vec<f64>, n: usize) -> Option<Vec<f64>> {
    for col in 0..n {
        let mut piv = col;
        let mut best = a[col * n + col].abs();
        for row in (col + 1)..n {
            let v = a[row * n + col].abs();
            if v > best {
                best = v;
                piv = row;
            }
        }
        if best < 1e-14 {
            return None;
        }
        if piv != col {
            for j in col..n {
                a.swap(col * n + j, piv * n + j);
            }
            b.swap(col, piv);
        }
        let diag = a[col * n + col];
        for row in (col + 1)..n {
            let f = a[row * n + col] / diag;
            a[row * n + col] = 0.0;
            for j in (col + 1)..n {
                a[row * n + j] -= f * a[col * n + j];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = vec![0.0_f64; n];
    for row in (0..n).rev() {
        let mut sum = b[row];
        for j in (row + 1)..n {
            sum -= a[row * n + j] * x[j];
        }
        x[row] = sum / a[row * n + row];
    }
    Some(x)
}

/// Fit a scalar 2D TPS in polar coordinates `(cos(2pi h) * s, sin(2pi h) * s)` with `lambda = 1e-4`.
fn fit_tps_2d(pts: &[[f64; 2]], vals: &[f64]) -> Option<Vec<f64>> {
    let k = pts.len();
    if k == 0 {
        return None;
    }
    let n = k + 3;
    let mut a = vec![0.0_f64; n * n];
    let mut b = vec![0.0_f64; n];
    for i in 0..k {
        for j in 0..k {
            let dx = pts[i][0] - pts[j][0];
            let dy = pts[i][1] - pts[j][1];
            a[i * n + j] = tps_phi(dx * dx + dy * dy);
        }
        a[i * n + i] += 1e-4;
        a[i * n + k] = 1.0;
        a[i * n + k + 1] = pts[i][0];
        a[i * n + k + 2] = pts[i][1];
        a[k * n + i] = 1.0;
        a[(k + 1) * n + i] = pts[i][0];
        a[(k + 2) * n + i] = pts[i][1];
        b[i] = vals[i];
    }
    solve_linear(a, b, n)
}

fn eval_tps_2d(pts: &[[f64; 2]], coeffs: &[f64], p: [f64; 2]) -> f64 {
    let k = pts.len();
    let mut v = coeffs[k] + coeffs[k + 1] * p[0] + coeffs[k + 2] * p[1];
    for i in 0..k {
        let dx = p[0] - pts[i][0];
        let dy = p[1] - pts[i][1];
        v += coeffs[i] * tps_phi(dx * dx + dy * dy);
    }
    v
}

/// Bake the `256 x 64` RGBA32F displacement field `(d_hue_turns, sat_gain, luma_offset, 0.0)`.
#[must_use]
pub fn bake_field(w: &ColorWarper) -> Vec<[f32; 4]> {
    let mut field = vec![[0.0_f32, 1.0, 0.0, 0.0]; WARP_FIELD_W * WARP_FIELD_H];
    if is_identity(w) {
        return field;
    }

    // 1. Hue-Saturation TPS solve (only when non-neutral pins exist).
    let has_hs = w.hue_sat_pins.iter().any(|p| p[0].abs() >= 1e-7 || p[1].abs() >= 1e-7);
    let hs_solve = if has_hs {
        let hp = usize::from(w.hue_points.clamp(6, 36));
        let sr = usize::from(w.sat_rings.clamp(1, 16));
        let mut pts = Vec::with_capacity(hp * sr + 1);
        let mut dh = Vec::with_capacity(hp * sr + 1);
        let mut ds = Vec::with_capacity(hp * sr + 1);
        // Anchor neutral origin (0, 0) so grey stays neutral.
        pts.push([0.0, 0.0]);
        dh.push(0.0);
        ds.push(0.0);
        for r in 0..sr {
            let s = (r + 1) as f64 / sr as f64;
            for h in 0..hp {
                let ang = (h as f64 / hp as f64) * std::f64::consts::TAU;
                pts.push([ang.cos() * s, ang.sin() * s]);
                let disp = w.hue_sat_pins.get(r * hp + h).copied().unwrap_or([0.0, 0.0]);
                dh.push(f64::from(disp[0]));
                ds.push(f64::from(disp[1]));
            }
        }
        match (fit_tps_2d(&pts, &dh), fit_tps_2d(&pts, &ds)) {
            (Some(ch), Some(cs)) => Some((pts, ch, cs)),
            _ => None,
        }
    } else {
        None
    };

    // 2. Chroma-Luma TPS solve (luma offset interpolated over hue x saturation).
    let has_cl = w
        .chroma_luma_pins
        .iter()
        .any(|p| p[0].abs() >= 1e-7 || p[1].abs() >= 1e-7 || p[2].abs() >= 1e-7);
    let cl_solve = if has_cl {
        let res = usize::from(clamped_mesh_res(w.chroma_luma_res));
        let mut pts = Vec::with_capacity(res * res + 1);
        let mut dl = Vec::with_capacity(res * res + 1);
        pts.push([0.0, 0.0]);
        dl.push(0.0);
        for y in 0..res {
            let s = (y + 1) as f64 / res as f64;
            for x in 0..res {
                let ang = (x as f64 / res as f64) * std::f64::consts::TAU;
                pts.push([ang.cos() * s, ang.sin() * s]);
                let disp = w.chroma_luma_pins.get(y * res + x).copied().unwrap_or([0.0; 3]);
                dl.push(f64::from(disp[2]));
            }
        }
        fit_tps_2d(&pts, &dl).map(|cl| (pts, cl))
    } else {
        None
    };

    for sy in 0..WARP_FIELD_H {
        let s = sy as f64 / (WARP_FIELD_H - 1) as f64;
        for hx in 0..WARP_FIELD_W {
            let h = hx as f64 / WARP_FIELD_W as f64;
            let ang = h * std::f64::consts::TAU;
            let q = [ang.cos() * s, ang.sin() * s];
            let (d_hue, sat_gain) = if let Some((ref pts, ref ch, ref cs)) = hs_solve {
                (eval_tps_2d(pts, ch, q) as f32, (1.0 + eval_tps_2d(pts, cs, q)).max(0.0) as f32)
            } else {
                (0.0, 1.0)
            };
            let d_luma = if let Some((ref pts, ref cl)) = cl_solve {
                eval_tps_2d(pts, cl, q) as f32
            } else {
                0.0
            };
            field[sy * WARP_FIELD_W + hx] = [d_hue, sat_gain, d_luma, 0.0];
        }
    }
    field
}

/// Bilinear wrap-around sample matching `color_warper.wgsl::field_at`.
#[must_use]
pub fn sample_field(field: &[[f32; 4]], h: f32, s: f32) -> [f32; 4] {
    let w = WARP_FIELD_W;
    let hh = WARP_FIELD_H;
    let x = h.rem_euclid(1.0) * w as f32;
    let y = s.clamp(0.0, 1.0) * (hh - 1) as f32;
    let x0 = (x.floor() as usize) % w;
    let x1 = (x0 + 1) % w;
    let y0 = y.floor() as usize;
    let y1 = (y0 + 1).min(hh - 1);
    let fx = x - x.floor();
    let fy = y - y.floor();
    let a = field[y0 * w + x0];
    let b = field[y0 * w + x1];
    let c = field[y1 * w + x0];
    let d = field[y1 * w + x1];
    std::array::from_fn(|i| {
        let top = a[i] + (b[i] - a[i]) * fx;
        let bot = c[i] + (d[i] - c[i]) * fx;
        top + (bot - top) * fy
    })
}

/// Exact CPU twin of `shaders/color/color_warper.wgsl`.
#[must_use]
pub fn apply_from_field(
    rgb: [f32; 3],
    field: &[[f32; 4]],
    max_sat: f32,
    weights: LumaWeights,
) -> [f32; 3] {
    let [y, cb, cr] = weights.to_ycbcr(rgb);
    let chroma = (cb * cb + cr * cr).sqrt();
    let h = (cr.atan2(cb) / TWO_PI + 1.0).rem_euclid(1.0);
    let s = chroma / max_sat.max(1e-4);
    let f = sample_field(field, h, s);
    let nh = (h + f[0]) * TWO_PI;
    let nc = chroma * f[1];
    weights.from_ycbcr([y + f[2], nc * nh.cos(), nc * nh.sin()])
}

/// Apply `ColorWarper` directly (short-circuiting identity meshes to exact `0.0` error).
#[must_use]
pub fn apply(w: &ColorWarper, rgb: [f32; 3], weights: LumaWeights) -> [f32; 3] {
    if is_identity(w) {
        return rgb;
    }
    let field = bake_field(w);
    apply_from_field(rgb, &field, w.max_sat, weights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    #[test]
    fn identity_mesh_is_exact_within_1e_6() {
        let w = ColorWarper::default();
        assert!(is_identity(&w));
        for px in [[0.0, 0.0, 0.0], [0.18, 0.36, 0.72], [0.8, 0.2, 0.4]] {
            let out = apply(&w, px, BT709);
            for c in 0..3 {
                assert!((out[c] - px[c]).abs() <= 1e-6);
            }
        }
    }

    #[test]
    fn pin_grab_smooth_respects_locked_pins() {
        let mut w = ColorWarper { hue_points: 12, sat_rings: 4, ..Default::default() };
        grab_hue_sat(&mut w, 2, 3, [0.08, 0.3]);
        pin_vertex(&mut w, 2 * 12 + 3);
        let before = w.hue_sat_pins[2 * 12 + 3];
        smooth_hue_sat(&mut w, 0.5);
        assert_eq!(w.hue_sat_pins[2 * 12 + 3], before);
        assert!(w.hue_sat_pins[2 * 12 + 2][0].abs() > 0.0);
        // Probe a colour sitting right on grabbed spoke 3 (h = 0.25, +Cr axis, ring 2 s = 0.75).
        let probe = BT709.from_ycbcr([0.5, 0.0, 0.45]);
        let out = apply(&w, probe, BT709);
        assert!(
            (out[0] - probe[0]).abs() > 1e-2
                || (out[1] - probe[1]).abs() > 1e-2
                || (out[2] - probe[2]).abs() > 1e-2,
            "probe {probe:?} -> out {out:?}"
        );
    }
}
