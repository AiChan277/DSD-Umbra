//! CPU reference of the Photo page (EMAD 3.5, M3-17): source transform and crop, then the Color
//! page corrector pieces on a still: Temp/Tint (SPEC_COLOR 7.1.4), the Primaries palette
//! (`primaries::apply`), Midtone Detail (7.1.5) and Shadows/Highlights (7.1.6). The GPU twin is
//! `shaders/color/photo_pre.wgsl`, `photo_blur.wgsl` and `photo_post.wgsl`.

use crate::gamut::{self, DMat3, DVec3};
use crate::luma::LumaWeights;
use umbra_core::color_graph::Primaries;
use umbra_core::project::PhotoSettings;

/// Integer pixel mapping of the source transform and crop: destination `(x, y)` reads source
/// `(a*x + b*y + c, d*x + e*y + f)`; `size` is the destination size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orient {
    pub m: [i32; 6],
    pub size: (u32, u32),
}

/// Mapping for `s` on a `w` x `h` source: quarter turns clockwise, mirror, then crop.
#[must_use]
pub fn orient(s: &PhotoSettings, w: u32, h: u32) -> Orient {
    let (w, h) = (w as i32, h as i32);
    // Destination of the rotation -> source: (x, y) for 0, 90, 180, 270 degrees clockwise.
    let (mut m, rw, rh) = match s.rotate % 4 {
        1 => ([0, 1, 0, -1, 0, h - 1], h, w),
        2 => ([-1, 0, w - 1, 0, -1, h - 1], w, h),
        3 => ([0, -1, w - 1, 1, 0, 0], h, w),
        _ => ([1, 0, 0, 0, 1, 0], w, h),
    };
    // Mirror in rotated space: x -> rw-1-x composes into the first column.
    if s.flip_h {
        m = [-m[0], m[1], m[0] * (rw - 1) + m[2], -m[3], m[4], m[3] * (rw - 1) + m[5]];
    }
    if s.flip_v {
        m = [m[0], -m[1], m[1] * (rh - 1) + m[2], m[3], -m[4], m[4] * (rh - 1) + m[5]];
    }
    let c = s.crop.map(|f| f.clamp(0.0, 0.49));
    let (l, r) = ((c[0] * rw as f32).round() as i32, (c[1] * rw as f32).round() as i32);
    let (t, b) = ((c[2] * rh as f32).round() as i32, (c[3] * rh as f32).round() as i32);
    m[2] += m[0] * l + m[1] * t;
    m[5] += m[3] * l + m[4] * t;
    Orient { m, size: ((rw - l - r).max(1) as u32, (rh - t - b).max(1) as u32) }
}

/// White balance matrix in working RGB (row-major) for Temp and Tint (SPEC_COLOR 7.1.4): the
/// target white moves from D65 by the Planckian shift between 6500 K and `6500 + temp`, then by
/// `tint / 100 * 0.02` along the CIE 1960 uv normal of the locus; Bradford adaptation from that
/// white back to D65. Temp 0 and Tint 0 give the identity.
#[must_use]
pub fn white_balance(temp: f32, tint: f32, working: &gamut::Primaries) -> [[f32; 3]; 3] {
    let t = 6500.0 + f64::from(temp);
    let (a, b) = (gamut::cct_to_xy(6500.0), gamut::cct_to_xy(t));
    let xy = [gamut::D65[0] + b[0] - a[0], gamut::D65[1] + b[1] - a[1]];
    let uv = |p: [f64; 2]| {
        let d = -2.0 * p[0] + 12.0 * p[1] + 3.0;
        [4.0 * p[0] / d, 6.0 * p[1] / d]
    };
    let (u0, u1) = (uv(gamut::cct_to_xy(t - 50.0)), uv(gamut::cct_to_xy(t + 50.0)));
    let dir = [u1[0] - u0[0], u1[1] - u0[1]];
    let len = dir[0].hypot(dir[1]).max(1e-12);
    let k = f64::from(tint) / 100.0 * 0.02 / len;
    let p = uv(xy);
    let q = [p[0] - dir[1] * k, p[1] + dir[0] * k];
    let d = 2.0 * q[0] - 8.0 * q[1] + 4.0;
    let target = [3.0 * q[0] / d, 2.0 * q[1] / d];
    let m: DMat3 = gamut::xyz_to_rgb(working)
        * gamut::bradford(gamut::D65, target).inverse()
        * gamut::rgb_to_xyz(working);
    let row = |i: usize| {
        let r: DVec3 = m.row(i);
        [r.x as f32, r.y as f32, r.z as f32]
    };
    [row(0), row(1), row(2)]
}

/// Gaussian weights `exp(-i^2 / (2 sigma^2))` for `i` in `0..=radius`, unnormalised; the blur
/// divides by the sum over the window it reads (as the shader does).
#[must_use]
pub fn gaussian(sigma: f32) -> Vec<f32> {
    let radius = (3.0 * sigma).ceil().max(0.0) as usize;
    (0..=radius).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp()).collect()
}

fn blur_axis(
    src: &[[f32; 2]],
    (w, h): (usize, usize),
    k: [&[f32]; 2],
    horizontal: bool,
) -> Vec<[f32; 2]> {
    let mut out = vec![[0.0; 2]; src.len()];
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0_f32; 2];
            for (ch, kern) in k.iter().enumerate() {
                let r = kern.len() as i64 - 1;
                let (mut sum, mut wsum) = (0.0_f32, 0.0_f32);
                for i in -r..=r {
                    let wgt = kern[i.unsigned_abs() as usize];
                    let (sx, sy) = if horizontal {
                        ((x as i64 + i).clamp(0, w as i64 - 1) as usize, y)
                    } else {
                        (x, (y as i64 + i).clamp(0, h as i64 - 1) as usize)
                    };
                    sum += src[sy * w + sx][ch] * wgt;
                    wsum += wgt;
                }
                acc[ch] = sum / wsum;
            }
            out[y * w + x] = acc;
        }
    }
    out
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Midtone Detail and Shadows/Highlights on luma `y` with the blurred `base` (sigma 1 % of the
/// height) and `mask` (sigma 2 %): the new luma (SPEC_COLOR 7.1.5, 7.1.6; both terms use the
/// luma before either is applied).
#[must_use]
pub fn detail_tone(p: &Primaries, y: f32, base: f32, mask: f32) -> f32 {
    let detail = y - base;
    let w = (-((y - 0.5) / 0.25).powi(2)).exp();
    let e = smoothstep(0.0, 0.05, detail.abs());
    let edge = if p.midtone_detail >= 0.0 { e } else { 1.0 - e };
    let md = p.midtone_detail / 100.0 * 1.5 * w * detail * edge;
    let ws = 1.0 - smoothstep(0.0, 0.4, mask);
    let wh = smoothstep(0.6, 1.0, mask);
    // SPEC_COLOR 7.1.6: Highlights enters negated, so a negative value darkens the highlights.
    let sh = p.shadows / 100.0 * 0.25 * ws * (1.0 - y) + p.highlights / 100.0 * 0.25 * wh * y;
    y + md + sh
}

/// Scale graded `rgb` from luma `y` to `y2` (additive below 1e-6 luma).
#[must_use]
pub fn rescale(rgb: [f32; 3], y: f32, y2: f32) -> [f32; 3] {
    if y.abs() > 1e-6 { rgb.map(|v| v * (y2 / y)) } else { rgb.map(|v| v + (y2 - y)) }
}

/// Photo grading space: stills are display-referred, so the corrector runs on Rec.709 Gamma 2.4
/// code values (sign-preserving power, PAR-PHO-1).
#[must_use]
pub fn encode(l: f32) -> f32 {
    l.signum() * l.abs().powf(1.0 / 2.4)
}

/// Inverse of [`encode`].
#[must_use]
pub fn decode(v: f32) -> f32 {
    v.signum() * v.abs().powf(2.4)
}

/// Pixel stage before the blurs: straight colour, white balance, Gamma 2.4 encode, Primaries.
/// Returns graded code values and the alpha.
#[must_use]
pub fn pre(p: &Primaries, wb: &[[f32; 3]; 3], k: LumaWeights, px: [f32; 4]) -> [f32; 4] {
    let a = px[3];
    let c = if a > 0.0 { [px[0] / a, px[1] / a, px[2] / a] } else { [px[0], px[1], px[2]] };
    let lin: [f32; 3] =
        std::array::from_fn(|i| wb[i][0] * c[0] + wb[i][1] * c[1] + wb[i][2] * c[2]);
    let code = lin.map(encode);
    let g = crate::primaries::apply(p, code, k);
    [g[0], g[1], g[2], a]
}

/// Pixel stage after the blurs: detail and tone on luma, decode, premultiply.
#[must_use]
pub fn post(p: &Primaries, k: LumaWeights, g: [f32; 4], base: f32, mask: f32) -> [f32; 4] {
    let rgb = [g[0], g[1], g[2]];
    let y = k.luma(rgb);
    let out = rescale(rgb, y, detail_tone(p, y, base, mask)).map(decode);
    let a = g[3];
    if a > 0.0 { [out[0] * a, out[1] * a, out[2] * a, a] } else { [out[0], out[1], out[2], a] }
}

/// Blur sigmas in pixels for an image `h` pixels high: Midtone Detail base, tone mask.
#[must_use]
pub fn sigmas(h: u32) -> [f32; 2] {
    [0.01 * h as f32, 0.02 * h as f32]
}

/// Whether the luma blurs are needed (Midtone Detail, Shadows or Highlights not neutral).
#[must_use]
pub fn needs_blur(p: &Primaries) -> bool {
    p.midtone_detail != 0.0 || p.shadows != 0.0 || p.highlights != 0.0
}

/// GPU uniforms of `photo_pre.wgsl` (12 vec4) for a `w` x `h` source.
#[must_use]
pub fn pre_uniform(
    s: &PhotoSettings,
    working: &gamut::Primaries,
    k: LumaWeights,
    (w, h): (u32, u32),
) -> [f32; 48] {
    let o = orient(s, w, h).m.map(|v| v as f32);
    let wb = white_balance(s.grade.temp, s.grade.tint, working);
    let p = &s.grade;
    let rgby = |c: umbra_core::color_graph::Rgby| [c.r, c.g, c.b, c.y];
    let rows: [[f32; 4]; 12] = [
        [o[0], o[1], o[2], o[3]],
        [o[4], o[5], 0.0, 0.0],
        [wb[0][0], wb[0][1], wb[0][2], 0.0],
        [wb[1][0], wb[1][1], wb[1][2], 0.0],
        [wb[2][0], wb[2][1], wb[2][2], 0.0],
        rgby(p.lift),
        rgby(p.gamma),
        rgby(p.gain),
        [p.offset[0], p.offset[1], p.offset[2], 0.0],
        [k.kr, k.kg, k.kb, 0.0],
        [p.contrast, p.pivot, p.saturation, p.hue],
        [p.lum_mix, 0.0, 0.0, 0.0],
    ];
    let mut out = [0.0; 48];
    for (i, r) in rows.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(r);
    }
    out
}

/// The Photo page result of a premultiplied scene-linear still `px` (`w` x `h`, row-major):
/// new size and pixels.
#[must_use]
pub fn apply(
    s: &PhotoSettings,
    working: &gamut::Primaries,
    k: LumaWeights,
    (w, h): (u32, u32),
    px: &[[f32; 4]],
) -> (u32, u32, Vec<[f32; 4]>) {
    let o = orient(s, w, h);
    let (dw, dh) = o.size;
    let m = o.m;
    let wb = white_balance(s.grade.temp, s.grade.tint, working);
    let graded: Vec<[f32; 4]> = (0..dh as i32)
        .flat_map(|y| (0..dw as i32).map(move |x| (x, y)))
        .map(|(x, y)| {
            let sx = (m[0] * x + m[1] * y + m[2]).clamp(0, w as i32 - 1) as usize;
            let sy = (m[3] * x + m[4] * y + m[5]).clamp(0, h as i32 - 1) as usize;
            pre(&s.grade, &wb, k, px[sy * w as usize + sx])
        })
        .collect();
    let blurred: Vec<[f32; 2]> = if needs_blur(&s.grade) {
        let luma: Vec<[f32; 2]> = graded.iter().map(|g| [k.luma([g[0], g[1], g[2]]); 2]).collect();
        let [k0, k1] = sigmas(dh).map(gaussian);
        let size = (dw as usize, dh as usize);
        let hpass = blur_axis(&luma, size, [&k0, &k1], true);
        blur_axis(&hpass, size, [&k0, &k1], false)
    } else {
        graded.iter().map(|g| [k.luma([g[0], g[1], g[2]]); 2]).collect()
    };
    let out = graded.iter().zip(&blurred).map(|(g, b)| post(&s.grade, k, *g, b[0], b[1])).collect();
    (dw, dh, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::luma::BT709;

    fn ramp(w: u32, h: u32) -> Vec<[f32; 4]> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                [0.02 + 0.9 * x, 0.05 + 0.5 * y, 0.3 * x * y + 0.01, 1.0]
            })
            .collect()
    }

    #[test]
    fn neutral_settings_are_identity() {
        let s = PhotoSettings::default();
        let px = ramp(8, 4);
        let (w, h, out) = apply(&s, &gamut::UMBRA_WIDE_GAMUT, BT709, (8, 4), &px);
        assert_eq!((w, h), (8, 4));
        for (a, b) in px.iter().zip(&out) {
            assert!((0..4).all(|i| (a[i] - b[i]).abs() < 1e-4), "{a:?} {b:?}");
        }
        let wb = white_balance(0.0, 0.0, &gamut::UMBRA_WIDE_GAMUT);
        assert!(
            (0..3).all(|i| (0..3).all(|j| (wb[i][j] - f32::from(u8::from(i == j))).abs() < 1e-6))
        );
    }

    #[test]
    fn orientation_and_crop_map_pixels() {
        let px: Vec<[f32; 4]> = (0..6).map(|i| [i as f32, 0.0, 0.0, 1.0]).collect();
        // 3 x 2 source: 0 1 2 / 3 4 5. A quarter turn clockwise gives 3 0 / 4 1 / 5 2.
        let at = |s: &PhotoSettings| {
            let o = orient(s, 3, 2);
            let (w, h) = o.size;
            let mut v = Vec::new();
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let m = o.m;
                    v.push(
                        px[((m[3] * x + m[4] * y + m[5]) * 3 + m[0] * x + m[1] * y + m[2]) as usize]
                            [0] as i32,
                    );
                }
            }
            (o.size, v)
        };
        let s = |rotate, flip_h, crop| PhotoSettings {
            rotate,
            flip_h,
            crop,
            ..PhotoSettings::default()
        };
        assert_eq!(at(&s(1, false, [0.0; 4])), ((2, 3), vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(at(&s(2, false, [0.0; 4])), ((3, 2), vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(at(&s(3, false, [0.0; 4])), ((2, 3), vec![2, 5, 1, 4, 0, 3]));
        assert_eq!(at(&s(0, true, [0.0; 4])), ((3, 2), vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(at(&s(0, false, [0.34, 0.0, 0.5, 0.0])), ((2, 1), vec![4, 5]));
    }

    #[test]
    fn adjustments_move_in_the_documented_direction() {
        let px = ramp(32, 16);
        let run = |f: &dyn Fn(&mut Primaries)| {
            let mut s = PhotoSettings::default();
            f(&mut s.grade);
            apply(&s, &gamut::UMBRA_WIDE_GAMUT, BT709, (32, 16), &px).2
        };
        let mid = 16 * 8 + 16;
        let mut warm = PhotoSettings::default();
        warm.grade.temp = 1000.0;
        let grey =
            apply(&warm, &gamut::UMBRA_WIDE_GAMUT, BT709, (1, 1), &[[0.18, 0.18, 0.18, 1.0]]).2;
        assert!(grey[0][0] > 0.18 && grey[0][2] < 0.18, "positive Temp warms grey: {grey:?}");
        let one = |f: &dyn Fn(&mut Primaries), v: f32| {
            let mut s = PhotoSettings::default();
            f(&mut s.grade);
            apply(&s, &gamut::UMBRA_WIDE_GAMUT, BT709, (1, 1), &[[v, v, v, 1.0]]).2[0][1]
        };
        assert!(one(&|p| p.shadows = 100.0, 0.01) > 0.01, "positive Shadows lightens dark areas");
        assert!(
            one(&|p| p.highlights = -100.0, 0.8) < 0.8,
            "negative Highlights darkens bright areas"
        );
        let sat = run(&|p| p.saturation = 0.0);
        assert!((sat[mid][0] - sat[mid][1]).abs() < 1e-4);
    }
}
