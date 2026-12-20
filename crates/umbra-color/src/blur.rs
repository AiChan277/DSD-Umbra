//! CPU reference for Color page Blur / Sharpen / Mist (`SPEC_COLOR_PAGE.md` §8.5, M5-05)
//! and node-graph local tone (`Midtone Detail` / `Shadows` / `Highlights`, §7.1.5–7.1.6).

use umbra_core::color_graph::{BlurMode, BlurTab, Primaries};

use crate::luma::LumaWeights;
use crate::photo;

/// Returns `true` when `BlurTab` is an exact identity.
#[must_use]
pub fn is_neutral(b: &BlurTab) -> bool {
    match b.mode {
        BlurMode::Blur => b.radius.iter().all(|r| (*r - 0.5).abs() <= 1e-6),
        BlurMode::Sharpen => b.radius.iter().all(|r| *r >= 0.5 - 1e-6),
        BlurMode::Mist => b.mix <= 1e-6,
    }
}

/// Map `radius` (neutral 0.50) and `hv_ratio` (neutral 0.50) to separable Gaussian sigmas in px.
#[must_use]
pub fn blur_sigmas_px(b: &BlurTab, height: u32) -> ([f32; 3], [f32; 3]) {
    let h = height.max(1) as f32;
    let mut sx = [0.0_f32; 3];
    let mut sy = [0.0_f32; 3];
    for c in 0..3 {
        let d = b.radius[c] - 0.5;
        let base = match b.mode {
            BlurMode::Blur => {
                if d <= 0.0 {
                    0.0
                } else {
                    (2.0 * d).powi(2) * 0.02 * h
                }
            }
            BlurMode::Sharpen => {
                if d < 0.0 {
                    1.5
                } else {
                    0.0
                }
            }
            BlurMode::Mist => {
                if d.abs() < 1e-4 {
                    0.015 * h
                } else {
                    (2.0 * d).powi(2) * 0.02 * h
                }
            }
        };
        let hv = b.hv_ratio[c].clamp(0.0, 1.0);
        sx[c] = base * 2.0 * hv;
        sy[c] = base * 2.0 * (1.0 - hv);
    }
    (sx, sy)
}

/// Separable 1D clamp-to-edge Gaussian blur matching `shaders/color/blur_sharpen_mist.wgsl`.
#[must_use]
pub fn gaussian_1d_rgb(
    src: &[[f32; 3]],
    w: usize,
    h: usize,
    sigma: f32,
    dir: (isize, isize),
) -> Vec<[f32; 3]> {
    if sigma <= 1e-3 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let r = (3.0 * sigma).ceil() as isize;
    let inv_2s2 = 1.0 / (2.0 * sigma * sigma);
    let mut out = vec![[0.0_f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 3];
            let mut wsum = 0.0_f32;
            for i in -r..=r {
                let px = (x as isize + dir.0 * i).clamp(0, w as isize - 1) as usize;
                let py = (y as isize + dir.1 * i).clamp(0, h as isize - 1) as usize;
                let wt = (-((i * i) as f32) * inv_2s2).exp();
                let s = src[py * w + px];
                acc[0] += wt * s[0];
                acc[1] += wt * s[1];
                acc[2] += wt * s[2];
                wsum += wt;
            }
            out[y * w + x] = [acc[0] / wsum, acc[1] / wsum, acc[2] / wsum];
        }
    }
    out
}

/// Apply `BlurTab` (`Blur`, `Sharpen`, or `Mist`) matching `shaders/color/blur_sharpen_mist.wgsl`.
#[must_use]
pub fn apply_blur_tab(b: &BlurTab, w: u32, h: u32, rgb: &[[f32; 3]]) -> Vec<[f32; 3]> {
    if is_neutral(b) || w == 0 || h == 0 {
        return rgb.to_vec();
    }
    let (sx, sy) = blur_sigmas_px(b, h);
    let same = (sx[0] - sx[1]).abs() < 1e-5
        && (sx[1] - sx[2]).abs() < 1e-5
        && (sy[0] - sy[1]).abs() < 1e-5
        && (sy[1] - sy[2]).abs() < 1e-5;
    let blurred = if same {
        let tmp = gaussian_1d_rgb(rgb, w as usize, h as usize, sx[0], (1, 0));
        gaussian_1d_rgb(&tmp, w as usize, h as usize, sy[0], (0, 1))
    } else {
        let mut res = vec![[0.0_f32; 3]; rgb.len()];
        for c in 0..3 {
            let tmp = gaussian_1d_rgb(rgb, w as usize, h as usize, sx[c], (1, 0));
            let vert = gaussian_1d_rgb(&tmp, w as usize, h as usize, sy[c], (0, 1));
            for i in 0..res.len() {
                res[i][c] = vert[i][c];
            }
        }
        res
    };
    let (amount, mist_mix, coring, level) = combine_params(b);
    let mode = b.mode;
    rgb.iter()
        .zip(&blurred)
        .map(|(&orig, &bl)| match mode {
            BlurMode::Blur => bl,
            BlurMode::Sharpen => {
                let mut o = [0.0_f32; 3];
                for c in 0..3 {
                    let mut detail = orig[c] - bl[c];
                    detail = detail.signum() * (detail.abs() - coring).max(0.0);
                    o[c] = orig[c] + amount[c] * detail;
                }
                o
            }
            BlurMode::Mist => {
                let mut o = [0.0_f32; 3];
                for c in 0..3 {
                    let hi = (bl[c] - level).max(0.0);
                    let mist = orig[c] + hi - orig[c] * hi;
                    o[c] = orig[c] + (mist - orig[c]) * mist_mix;
                }
                o
            }
        })
        .collect()
}

/// Shared combine parameters `(amount_per_ch, mist_mix, coring, level)` for CPU & WGSL.
#[must_use]
pub fn combine_params(b: &BlurTab) -> ([f32; 3], f32, f32, f32) {
    let amount = std::array::from_fn(|c| {
        let d = b.radius[c] - 0.5;
        if d < 0.0 { (-2.0 * d) * 4.0 * (b.scaling[c] / 0.25) } else { 0.0 }
    });
    let mist_mix = (b.mix / 100.0).clamp(0.0, 1.0);
    let coring = b.coring_softness.max(b.level / 100.0).max(0.0);
    let level = 0.5_f32;
    (amount, mist_mix, coring, level)
}

/// Apply node-graph local tone (`Midtone Detail`, `Shadows`, `Highlights`, `SPEC_COLOR 7.1.5–7.1.6`)
/// reusing `umbra_color::photo::detail_tone` and `rescale`.
#[must_use]
pub fn apply_local_tone(
    p: &Primaries,
    w: u32,
    h: u32,
    rgb: &[[f32; 3]],
    weights: LumaWeights,
) -> Vec<[f32; 3]> {
    if p.midtone_detail.abs() < 1e-6 && p.shadows.abs() < 1e-6 && p.highlights.abs() < 1e-6 {
        return rgb.to_vec();
    }
    let (sig_b, sig_m) = (0.01 * h.max(1) as f32, 0.02 * h.max(1) as f32);
    let lumas: Vec<[f32; 3]> =
        rgb.iter().map(|&c| [weights.luma(c), weights.luma(c), 0.0]).collect();
    let hb = gaussian_1d_rgb(&lumas, w as usize, h as usize, sig_b, (1, 0));
    let base_l = gaussian_1d_rgb(&hb, w as usize, h as usize, sig_b, (0, 1));
    let hm = gaussian_1d_rgb(&lumas, w as usize, h as usize, sig_m, (1, 0));
    let mask_l = gaussian_1d_rgb(&hm, w as usize, h as usize, sig_m, (0, 1));
    rgb.iter()
        .enumerate()
        .map(|(i, &c)| {
            let y = lumas[i][0];
            let y2 = photo::detail_tone(p, y, base_l[i][0], mask_l[i][1]);
            photo::rescale(c, y, y2)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_blur_sharpen_mist_are_exact_identity() {
        let img = vec![[0.2, 0.5, 0.8], [0.9, 0.1, 0.3], [0.4, 0.4, 0.4], [0.0, 1.0, 0.5]];
        let b = BlurTab::default();
        assert_eq!(apply_blur_tab(&b, 2, 2, &img), img);
        let s = BlurTab { mode: BlurMode::Sharpen, ..Default::default() };
        assert_eq!(apply_blur_tab(&s, 2, 2, &img), img);
        let m = BlurTab { mode: BlurMode::Mist, mix: 0.0, ..Default::default() };
        assert_eq!(apply_blur_tab(&m, 2, 2, &img), img);
    }

    #[test]
    fn blur_smooths_edge_and_sharpen_boosts_contrast() {
        let (w, h) = (64_u32, 64_u32);
        let mut img = vec![[0.2, 0.2, 0.2]; (w * h) as usize];
        for y in 0..h {
            for x in (w / 2)..w {
                img[(y * w + x) as usize] = [0.8, 0.8, 0.8];
            }
        }
        let bl = apply_blur_tab(
            &BlurTab { mode: BlurMode::Blur, radius: [0.9; 3], ..Default::default() },
            w,
            h,
            &img,
        );
        assert!(bl[(32 * w + 31) as usize][0] > 0.21 && bl[(32 * w + 32) as usize][0] < 0.79);
        let sh = apply_blur_tab(
            &BlurTab { mode: BlurMode::Sharpen, radius: [0.1; 3], ..Default::default() },
            w,
            h,
            &img,
        );
        assert!(sh[(32 * w + 32) as usize][0] > 0.8 && sh[(32 * w + 31) as usize][0] < 0.2);
    }
}
