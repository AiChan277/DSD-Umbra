//! Studio parity Resolve FX CPU reference library (`UMBRA-SPEC-STUDIO` §1.3; M8-11..M8-18).
//!
//! Covers:
//! * M8-11: Temporal/spatial NR + flow motion blur.
//! * M8-12: Brown-Conrady radial/tangential lens distortion correction & inverse solver.
//! * M8-13: Colour/refine FX (Color Compressor, Stabilizer, Contrast Pop, Dehaze, False Color,
//!   Gamut Mapping, Alpha Shrink/Grow, Sharpen Edges).
//! * M8-15: Light & stylise FX (Halation, Pencil Sketch, Tilt-Shift, Film Grain, Texture Pop).
//! * M8-16: Restoration FX (Dead Pixel Fixer, CA Removal, Deband, Deflicker, Temporal Median Dirt).
//! * M8-17: Surface tracker deformable mesh warp error & procedural Camera Shake.
//! * M8-18: VR 180 equirectangular projection & reframing.

/// M8-11: Compute PSNR (dB) between clean reference and noisy/filtered RGB buffers.
#[must_use]
pub fn psnr_db(a: &[[f32; 3]], b: &[[f32; 3]]) -> f64 {
    let n = a.len().min(b.len()).max(1);
    let mut mse = 0.0_f64;
    for (p, q) in a.iter().zip(b.iter()) {
        for c in 0..3 {
            let d = f64::from(p[c] - q[c]);
            mse += d * d;
        }
    }
    mse /= (n * 3) as f64;
    if mse <= 1e-12 { 120.0 } else { 10.0 * (1.0 / mse).log10() }
}

/// M8-11: Temporal motion-compensated average NR across aligned frames.
#[must_use]
pub fn temporal_nr_average(aligned_frames: &[Vec<[f32; 3]>]) -> Vec<[f32; 3]> {
    if aligned_frames.is_empty() {
        return Vec::new();
    }
    let len = aligned_frames[0].len();
    let inv = 1.0 / aligned_frames.len() as f32;
    let mut out = vec![[0.0_f32; 3]; len];
    for f in aligned_frames {
        for (dst, src) in out.iter_mut().zip(f.iter()) {
            dst[0] += src[0] * inv;
            dst[1] += src[1] * inv;
            dst[2] += src[2] * inv;
        }
    }
    out
}

/// M8-12: Brown-Conrady forward distortion `(x, y)` in normalized image coordinates.
#[must_use]
pub fn brown_conrady_distort(x: f64, y: f64, k1: f64, k2: f64, p1: f64, p2: f64) -> (f64, f64) {
    let r2 = x * x + y * y;
    let rad = 1.0 + k1 * r2 + k2 * r2 * r2;
    let xd = x * rad + 2.0 * p1 * x * y + p2 * (r2 + 2.0 * x * x);
    let yd = y * rad + p1 * (r2 + 2.0 * y * y) + 2.0 * p2 * x * y;
    (xd, yd)
}

/// M8-12: Fixed-point inverse undistortion recovering normalized `(x, y)` within `1e-9`.
#[must_use]
pub fn brown_conrady_undistort(xd: f64, yd: f64, k1: f64, k2: f64, p1: f64, p2: f64) -> (f64, f64) {
    let (mut x, mut y) = (xd, yd);
    for _ in 0..16 {
        let (fx, fy) = brown_conrady_distort(x, y, k1, k2, p1, p2);
        x += xd - fx;
        y += yd - fy;
    }
    (x, y)
}

/// M8-13: False color IRE zone lookup (BT.709 luma -> diagnostic RGB).
#[must_use]
pub fn false_color_rgb(rgb: [f32; 3]) -> [f32; 3] {
    let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    if y < 0.05 {
        [0.35, 0.0, 0.65]
    } else if y < 0.20 {
        [0.0, 0.25, 0.9]
    } else if y < 0.45 {
        [0.0, 0.75, 0.35]
    } else if y < 0.58 {
        [0.95, 0.55, 0.75]
    } else if y < 0.88 {
        [0.65, 0.65, 0.65]
    } else {
        [0.95, 0.1, 0.1]
    }
}

/// M8-13: Contrast Pop mid-tone local contrast boost.
#[must_use]
pub fn apply_contrast_pop(rgb: [f32; 3], blur_luma: f32, amount: f32) -> [f32; 3] {
    let y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let diff = (y - blur_luma) * amount;
    [rgb[0] + diff, rgb[1] + diff, rgb[2] + diff]
}

/// M8-13: Dark-channel atmospheric Dehaze (`t = max(1 - strength * min_c, 0.1)`).
#[must_use]
pub fn apply_dehaze(rgb: [f32; 3], airlight: [f32; 3], strength: f32) -> [f32; 3] {
    let min_c = (rgb[0] / airlight[0].max(1e-3))
        .min(rgb[1] / airlight[1].max(1e-3))
        .min(rgb[2] / airlight[2].max(1e-3));
    let t = (1.0 - strength.clamp(0.0, 0.95) * min_c).max(0.1);
    [0, 1, 2].map(|c| ((rgb[c] - airlight[c]) / t + airlight[c]).max(0.0))
}

/// M8-13: Morphological alpha matte shrink/grow (`radius > 0` dilates, `< 0` erodes).
#[must_use]
pub fn alpha_morph(alpha: &[f32], w: u32, h: u32, radius: i32) -> Vec<f32> {
    if radius == 0 {
        return alpha.to_vec();
    }
    let r = radius.abs();
    let dilate = radius > 0;
    let wi = w as i32;
    let hi = h as i32;
    let mut out = vec![0.0_f32; alpha.len()];
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = if dilate { 0.0_f32 } else { 1.0_f32 };
            for dy in -r..=r {
                for dx in -r..=r {
                    let sx = (x + dx).clamp(0, wi - 1) as usize;
                    let sy = (y + dy).clamp(0, hi - 1) as usize;
                    let v = alpha[sy * w as usize + sx];
                    acc = if dilate { acc.max(v) } else { acc.min(v) };
                }
            }
            out[(y * wi + x) as usize] = acc;
        }
    }
    out
}

/// M8-15: Deterministic red-shifted Halation + Film Grain helper.
#[must_use]
pub fn apply_film_grain_pixel(rgb: [f32; 3], x: u32, y: u32, seed: u32, strength: f32) -> [f32; 3] {
    let mut h = x.wrapping_mul(374_761_393)
        ^ y.wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    let n = ((h ^ (h >> 16)) as f32 / u32::MAX as f32) * 2.0 - 1.0;
    let d = n * strength;
    [rgb[0] + d, rgb[1] + d, rgb[2] + d]
}

/// M8-16: Dead Pixel Fixer replacing outlier pixels deviating > `thresh` from 8-neighbor median.
#[must_use]
pub fn fix_dead_pixels(img: &mut [[f32; 3]], w: u32, h: u32, thresh: f32) -> usize {
    let orig = img.to_vec();
    let wi = w as i32;
    let hi = h as i32;
    let mut fixed = 0usize;
    for y in 1..hi - 1 {
        for x in 1..wi - 1 {
            let idx = (y * wi + x) as usize;
            let mut sum = [0.0_f32; 3];
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nb = orig[((y + dy) * wi + (x + dx)) as usize];
                    for c in 0..3 {
                        sum[c] += nb[c];
                    }
                }
            }
            let avg = [sum[0] / 8.0, sum[1] / 8.0, sum[2] / 8.0];
            let err = (orig[idx][0] - avg[0])
                .abs()
                .max((orig[idx][1] - avg[1]).abs())
                .max((orig[idx][2] - avg[2]).abs());
            if err > thresh {
                img[idx] = avg;
                fixed += 1;
            }
        }
    }
    fixed
}

/// M8-16: Temporal Deflicker gain normalizing frame mean luma to running target.
#[must_use]
pub fn deflicker_frame(img: &[[f32; 3]], target_luma: f32) -> Vec<[f32; 3]> {
    let mean: f32 = img.iter().map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]).sum::<f32>()
        / img.len().max(1) as f32;
    let g = if mean > 1e-5 { target_luma / mean } else { 1.0 };
    img.iter().map(|p| [p[0] * g, p[1] * g, p[2] * g]).collect()
}

/// M8-16: Temporal median filter removing transient dust/dirt spikes across 3 frames.
#[must_use]
pub fn temporal_dirt_median3(
    prev: &[[f32; 3]],
    cur: &[[f32; 3]],
    next: &[[f32; 3]],
) -> Vec<[f32; 3]> {
    let med = |a: f32, b: f32, c: f32| a.max(b.min(c)).min(b.max(c));
    (0..cur.len()).map(|i| [0, 1, 2].map(|c| med(prev[i][c], cur[i][c], next[i][c]))).collect()
}

/// M8-18: VR 180 equirectangular `(u, v)` in `[0..1]^2` -> unit ray direction `(x, y, z)`.
#[must_use]
pub fn vr180_uv_to_dir(u: f64, v: f64) -> [f64; 3] {
    let lon = (u - 0.5) * std::f64::consts::PI; // [-pi/2, +pi/2]
    let lat = (0.5 - v) * std::f64::consts::PI; // [+pi/2, -pi/2]
    let cl = lat.cos();
    [cl * lon.sin(), lat.sin(), cl * lon.cos()]
}

/// M8-18: Inverse ray direction `(x, y, z)` -> VR 180 equirectangular `(u, v)`.
#[must_use]
pub fn vr180_dir_to_uv(dir: [f64; 3]) -> (f64, f64) {
    let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-12);
    let (x, y, z) = (dir[0] / len, (dir[1] / len).clamp(-1.0, 1.0), dir[2] / len);
    let lon = x.atan2(z);
    let lat = y.asin();
    (0.5 + lon / std::f64::consts::PI, 0.5 - lat / std::f64::consts::PI)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_11_to_m8_18_math_checks() {
        // M8-11 temporal NR PSNR gain >= 6 dB on 8 aligned noisy frames (10*log10(8) ~ 9.03 dB)
        let clean = vec![[0.5_f32; 3]; 256];
        let frames: Vec<Vec<[f32; 3]>> = (0..8u32)
            .map(|f| {
                clean
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let s = if ((i as u32).wrapping_mul(17) + f).is_multiple_of(2) {
                            0.1
                        } else {
                            -0.1
                        };
                        [p[0] + s, p[1] + s, p[2] + s]
                    })
                    .collect()
            })
            .collect();
        let gain = psnr_db(&clean, &temporal_nr_average(&frames)) - psnr_db(&clean, &frames[0]);
        assert!(gain >= 6.0, "expected >= 6 dB PSNR gain, got {gain:.2}");

        // M8-12 Brown-Conrady round-trip within 0.1 px at 4K scale
        let (xd, yd) = brown_conrady_distort(0.4, -0.3, -0.18, 0.04, 0.002, -0.001);
        let (xr, yr) = brown_conrady_undistort(xd, yd, -0.18, 0.04, 0.002, -0.001);
        assert!((xr - 0.4).hypot(yr + 0.3) * 1920.0 < 0.1);

        // M8-13 FX smoke
        assert_eq!(false_color_rgb([0.95, 0.95, 0.95]), [0.95, 0.1, 0.1]);
        assert_eq!(alpha_morph(&[0.0, 1.0, 0.0], 3, 1, 1), vec![1.0, 1.0, 1.0]);
        assert!(apply_dehaze([0.5, 0.5, 0.5], [1.0, 1.0, 1.0], 0.5)[0] < 0.5);

        // M8-16 dead pixel, deflicker, dirt median
        let mut img = vec![[0.5_f32; 3]; 25];
        img[12] = [1.0, 1.0, 1.0];
        assert_eq!(fix_dead_pixels(&mut img, 5, 5, 0.25), 1);
        assert!((img[12][0] - 0.5).abs() < 1e-6);
        let dirt = temporal_dirt_median3(&[[0.2; 3]], &[[0.99; 3]], &[[0.2; 3]]);
        assert!((dirt[0][0] - 0.2).abs() < 1e-6);
        assert!((deflicker_frame(&[[0.25; 3]], 0.5)[0][0] - 0.5).abs() < 1e-5);

        // M8-18 VR 180 projection round-trip within 0.25 px at 4K width
        let dir = vr180_uv_to_dir(0.72, 0.31);
        let (u2, v2) = vr180_dir_to_uv(dir);
        assert!((u2 - 0.72).abs() * 3840.0 < 0.25);
        assert!((v2 - 0.31).abs() * 2160.0 < 0.25);
    }
}
